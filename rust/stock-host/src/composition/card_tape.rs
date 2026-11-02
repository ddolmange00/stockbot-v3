//! `card_day` (정민님 2026-11-03): every card the runner grades — A to D — with its score
//! breakdown, kept as one Parquet partition per market and session in the analysis lake
//! (`market=<M>/date=<session>`, `stock_lake::analysis_schema::card_day_schema_v1`). The day
//! records keep only the A/B cards (`day_book.rs`, `candidate_day`); a C/D card's rows were lost,
//! so why a strong mover graded C or D could not be read back. This file is research only: no
//! decision reads it, and the runtime database is not touched.
//!
//! **Which cards.** The two places the runner grades a card: the list preview
//! (`Runner::refresh_list_previews`, `plan::preview_card` — no intraday lane, source `PREVIEW`)
//! and the card the planner judged a trigger on (`PlanBatch::cards`, source `PLANNED`). Each is
//! noted before the day records filter it, whatever its grade, with what the supply said of its
//! unknown rows (`plan::CardCauses`) and the stock grade the entry gate judges it on.
//!
//! **One row per card × component.** The card's own columns repeat on each of its rows: the
//! playbook rows (`part` `P`) and the story items (`S`), each with its weight, raw value, `f`,
//! status and — for one without `f` — its cause, the same mapping the capital link and the day
//! records state (`plan::CardCauses`, `day_book::status_of`).
//!
//! **When a card is written.** On its first sight per candidate and source of a session, and
//! again only when its grade, setup or score moved; the same card computed again adds nothing.
//! Two cards of one candidate and source at one instant keep the later one.
//!
//! **Whose cards.** The live runner's only: the tape is dormant at boot and the serve path starts
//! it (`Runner::keep_card_day`). A readiness probe or a deploy rehearsal boots a runner on the same
//! deployed config — the live analysis lake — and replays; its cards stay out of the file.
//!
//! **When the file is written.** Never inside the tick's commit and never on the tick's thread:
//! at most every [`COMMIT_EVERY_NS`] of engine time while new cards wait, on the tape's own
//! thread, and at the end (the tape's drop). Each commit is the committed partition plus the new
//! rows, so a restarted runner loses nothing; the first card of a partition reads what the file
//! already holds, so the same cards after a restart add nothing. A refused commit is said on
//! stderr and its cards wait for the next one — the tick never fails for it. Without an
//! analysis lake nothing is kept, said once.
//!
//! **Disk.** A commit is a whole-partition generation; the superseded ones are collected after
//! the commit once their successor is [`SUPERSEDED_GRACE_NS`] old (`stock_lake::gc_plan`, no
//! pin — nothing replays this dataset), so a partition keeps about two generations, not one per
//! commit.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;

use arrow::array::{
    ArrayRef, BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, RecordBatch,
    StringArray,
};
use arrow::compute::concat_batches;
use chrono::{Datelike, NaiveDate};
use stock_domain::candidate::CandidateId;
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::{CARD_DAY_DATASET, CARD_DAY_V1, card_day_schema_v1};
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::{DEFAULT_MIN_GRACE_NS, GcLimits, GcRequest, gc_plan, tombstone_planned};
use stock_strategy::playbook::profile::Graded;
use stock_strategy::playbook::score::{IndicatorReading, ScoreCard};

use super::day_book::{status_of, stock_grade_code};
use super::plan::{CardCauses, EntryStockGrade};

/// Engine time between two commits while new cards wait (module doc, "When the file is
/// written").
const COMMIT_EVERY_NS: i64 = 15 * 60 * 1_000_000_000;

/// How old a superseded generation's successor must be before it is collected (module doc,
/// "Disk"): a reader that resolved it keeps it this long.
const SUPERSEDED_GRACE_NS: i64 = 15 * 60 * 1_000_000_000;

/// The commit key: one row per card sight × component.
const KEY: [&str; 5] = [
    "candidate_id",
    "source",
    "computed_at_ns",
    "part",
    "ordinal",
];

/// The writer the lake records (lock body, temp directory prefix).
const WRITER_ID: &str = "runner-card-day";

/// `NaiveDate::num_days_from_ce` of 1970-01-01: Date32 counts days from it.
const EPOCH_DAYS_FROM_CE: i32 = 719_163;

/// Where a card was graded (module doc, "Which cards").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Source {
    /// The list preview (`plan::preview_card`): no intraday lane.
    Preview,
    /// The card the planner judged a trigger on (`PlanBatch::cards`).
    Planned,
}

impl Source {
    const fn code(self) -> &'static str {
        match self {
            Source::Preview => "PREVIEW",
            Source::Planned => "PLANNED",
        }
    }

    fn of_code(code: &str) -> Option<Source> {
        match code {
            "PREVIEW" => Some(Source::Preview),
            "PLANNED" => Some(Source::Planned),
            _ => None,
        }
    }
}

/// One playbook row (`P`) or story item (`S`) of a card.
#[derive(Clone, Debug, PartialEq)]
struct Component {
    part: &'static str,
    ordinal: i32,
    group: &'static str,
    id: &'static str,
    weight_ppm: u32,
    raw: Option<f64>,
    f_ppm: Option<u32>,
    status: &'static str,
    status_code: Option<&'static str>,
    /// Why a row without `f` is not known, and its number (a story item's has none).
    cause: Option<(String, Option<i64>)>,
}

impl Component {
    fn of(
        part: &'static str,
        ordinal: usize,
        reading: &IndicatorReading,
        cause: Option<(String, Option<i64>)>,
    ) -> Component {
        let (status, status_code) = status_of(reading.status);
        Component {
            part,
            ordinal: i32::try_from(ordinal).unwrap_or(i32::MAX),
            group: reading.group,
            id: reading.id,
            weight_ppm: reading.weight_ppm,
            raw: reading.raw,
            f_ppm: reading.f_ppm,
            status,
            status_code,
            cause,
        }
    }
}

/// One card as the runner graded it at an instant: its columns and its components.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct CardSight {
    market: MarketId,
    session: NaiveDate,
    computed_at_ns: i64,
    source: Source,
    candidate_id: String,
    instrument_id: String,
    strategy_id: String,
    strategy_version: String,
    setup: &'static str,
    score_rule: &'static str,
    story_rule: Option<&'static str>,
    story_context: Option<&'static str>,
    regime: Result<&'static str, (&'static str, i64)>,
    grade: &'static str,
    score_ppm: Option<u32>,
    p_ppm: Option<u32>,
    s_ppm: Option<u32>,
    w_ppm: Option<u32>,
    coverage_ppm: u32,
    coverage_low: bool,
    story_coverage_ppm: Option<u32>,
    story_in_force: Option<bool>,
    risk_tier_ppm: u32,
    stock_grade: &'static str,
    stock_grade_cause: Option<String>,
    stock_grade_record: &'static str,
    components: Vec<Component>,
}

impl CardSight {
    /// `card` of `candidate`, graded from `source` on `market`'s `session` at `computed_at_ns`,
    /// with the stock grade the gate judges it on and what the supply said of its rows.
    pub(super) fn of(
        source: Source,
        (market, session): (MarketId, NaiveDate),
        candidate: &CandidateId,
        (card, stock, causes): (&ScoreCard, &EntryStockGrade, &CardCauses),
        computed_at_ns: i64,
    ) -> CardSight {
        let story = card.story.as_ref();
        let mut components =
            Vec::with_capacity(card.per_indicator.len() + story.map_or(0, |s| s.per_item.len()));
        for (ordinal, reading) in card.per_indicator.iter().enumerate() {
            let cause = if reading.f_ppm.is_some() {
                None
            } else {
                causes
                    .row(reading)
                    .map(|(code, number)| (code.to_owned(), Some(number)))
            };
            components.push(Component::of("P", ordinal, reading, cause));
        }
        if let Some(story) = story {
            for (ordinal, item) in story.per_item.iter().enumerate() {
                let cause = item
                    .f_ppm
                    .is_none()
                    .then(|| (causes.story_item(item).to_owned(), None));
                components.push(Component::of("S", ordinal, item, cause));
            }
        }
        CardSight {
            market,
            session,
            computed_at_ns,
            source,
            candidate_id: candidate.as_str().to_owned(),
            instrument_id: candidate.instrument_id().to_owned(),
            strategy_id: candidate.strategy_id().to_owned(),
            strategy_version: candidate.strategy_version().to_owned(),
            setup: card.playbook.code(),
            score_rule: card.rule,
            story_rule: story.map(|story| story.rule),
            story_context: story.map(|story| story.context.code()),
            regime: causes.regime,
            grade: card.grade.code(),
            score_ppm: card.score_ppm,
            p_ppm: card.playbook_score_ppm,
            s_ppm: story.and_then(|story| story.score_ppm),
            w_ppm: story.map(|story| story.w_ppm),
            coverage_ppm: card.coverage_ppm,
            coverage_low: card.coverage_low,
            story_coverage_ppm: story.map(|story| story.coverage_ppm),
            story_in_force: story.map(stock_strategy::playbook::story::StoryCard::in_force),
            risk_tier_ppm: card.risk_tier_ppm,
            stock_grade: stock_grade_code(&stock.graded),
            stock_grade_cause: match &stock.graded {
                Graded::Ungraded { cause } => Some(cause.clone()),
                Graded::Grade { .. } => None,
            },
            stock_grade_record: stock.record,
            components,
        }
    }

    fn partition(&self) -> PartitionKey {
        (self.market.code(), self.session)
    }
}

/// `(market code, session)`: one partition.
type PartitionKey = (&'static str, NaiveDate);

/// The cards of each partition a commit takes.
type Jobs = BTreeMap<PartitionKey, Vec<CardSight>>;

/// What a card last said, per candidate and source (module doc, "When a card is written").
#[derive(Clone, Debug, PartialEq, Eq)]
struct Seen {
    grade: String,
    setup: String,
    score_ppm: Option<i64>,
    at_ns: i64,
}

impl Seen {
    fn of(sight: &CardSight) -> Seen {
        Seen {
            grade: sight.grade.to_owned(),
            setup: sight.setup.to_owned(),
            score_ppm: sight.score_ppm.map(i64::from),
            at_ns: sight.computed_at_ns,
        }
    }

    fn says(&self, sight: &CardSight) -> bool {
        self.grade == sight.grade
            && self.setup == sight.setup
            && self.score_ppm == sight.score_ppm.map(i64::from)
    }
}

/// The tape's commit thread: jobs in, refused cards back.
struct Worker {
    jobs: Sender<Jobs>,
    refused: Receiver<Jobs>,
    handle: JoinHandle<()>,
    busy: bool,
}

/// The cards graded and not yet in the file, and what the file says of each candidate (module
/// doc).
pub(super) struct CardTape {
    lake: Option<PathBuf>,
    /// Started by the live runner (module doc, "Whose cards"); a dormant tape keeps nothing.
    live: bool,
    off_said: bool,
    seen: BTreeMap<PartitionKey, HashMap<(String, Source), Seen>>,
    pending: Jobs,
    /// When the oldest pending card was noted (engine time).
    pending_since_ns: Option<i64>,
    worker: Option<Worker>,
}

impl CardTape {
    /// A dormant tape of the analysis lake at `lake` ([`CardTape::start`]).
    pub(super) fn new(lake: Option<PathBuf>) -> CardTape {
        CardTape {
            lake,
            live: false,
            off_said: false,
            seen: BTreeMap::new(),
            pending: BTreeMap::new(),
            pending_since_ns: None,
            worker: None,
        }
    }

    /// Starts keeping the cards (module doc, "Whose cards"); without a lake nothing is kept, said
    /// at the first card.
    pub(super) fn start(&mut self) {
        self.live = true;
    }

    /// Takes one graded card (module doc, "When a card is written").
    pub(super) fn note(&mut self, sight: CardSight) {
        if !self.live {
            return;
        }
        let Some(root) = self.lake.as_deref() else {
            if !self.off_said {
                self.off_said = true;
                say(&serde_json::json!({
                    "event": "CARD_DAY_OFF",
                    "cause": "NO_ANALYSIS_LAKE",
                }));
            }
            return;
        };
        let partition = sight.partition();
        if !self.seen.contains_key(&partition) {
            // A new session of the market: the earlier sessions are done.
            self.seen
                .retain(|(market, session), _| *market != partition.0 || *session > partition.1);
            let held = seen_in_file(root, partition);
            self.seen.insert(partition, held);
        }
        let Some(seen) = self.seen.get_mut(&partition) else {
            return;
        };
        let key = (sight.candidate_id.clone(), sight.source);
        if let Some(held) = seen.get(&key) {
            if held.says(&sight) {
                return;
            }
            if held.at_ns == sight.computed_at_ns {
                // Two cards of one candidate and source at one instant: the later stands, unless
                // the first is in the file already.
                let Some(waiting) = self.pending.get_mut(&partition) else {
                    return;
                };
                let before = waiting.len();
                waiting.retain(|held| {
                    (held.candidate_id.as_str(), held.source, held.computed_at_ns)
                        != (
                            sight.candidate_id.as_str(),
                            sight.source,
                            sight.computed_at_ns,
                        )
                });
                if waiting.len() == before {
                    return;
                }
            }
        }
        seen.insert(key, Seen::of(&sight));
        self.pending_since_ns.get_or_insert(sight.computed_at_ns);
        self.pending.entry(partition).or_default().push(sight);
    }

    /// The cards waiting for the file.
    #[cfg(test)]
    fn pending_cards(&self) -> usize {
        self.pending.values().map(Vec::len).sum()
    }

    /// Hands the waiting cards to the commit thread when [`COMMIT_EVERY_NS`] of engine time
    /// passed since the oldest of them and no commit is running; takes back what a finished
    /// commit refused. Never blocks on the lake.
    pub(super) fn flush_due(&mut self, now_ns: i64) {
        if !self.live || self.lake.is_none() {
            return;
        }
        self.take_back(false, now_ns);
        if self.pending.is_empty()
            || self.worker.as_ref().is_some_and(|worker| worker.busy)
            || self
                .pending_since_ns
                .is_some_and(|since| now_ns.saturating_sub(since) < COMMIT_EVERY_NS)
        {
            return;
        }
        let Some(root) = self.lake.clone() else {
            return;
        };
        let jobs = std::mem::take(&mut self.pending);
        self.pending_since_ns = None;
        if self.worker.is_none() {
            self.worker = Worker::start(root.clone());
        }
        let sent = match self.worker.as_mut() {
            Some(worker) => match worker.jobs.send(jobs) {
                Ok(()) => {
                    worker.busy = true;
                    None
                }
                Err(returned) => Some(returned.0),
            },
            None => Some(jobs),
        };
        if let Some(jobs) = sent {
            // No commit thread: the commit runs here, once (module doc).
            self.worker = None;
            say(&serde_json::json!({
                "event": "CARD_DAY_WRITER_INLINE",
                "cause": "NO_COMMIT_THREAD",
            }));
            let refused = write(&root, jobs);
            self.requeue(refused, now_ns);
        }
    }

    /// Takes back what a finished commit refused, to wait again from `now_ns`; `wait` waits for
    /// a running one.
    fn take_back(&mut self, wait: bool, now_ns: i64) {
        let Some(worker) = self.worker.as_mut() else {
            return;
        };
        if !worker.busy {
            return;
        }
        let refused = if wait {
            worker.refused.recv().ok()
        } else {
            worker.refused.try_recv().ok()
        };
        let Some(refused) = refused else {
            if worker.handle.is_finished() {
                // The thread is gone (a panic): its cards are lost, said once.
                say(&serde_json::json!({
                    "event": "CARD_DAY_WRITER_GONE",
                }));
                self.worker = None;
            }
            return;
        };
        worker.busy = false;
        self.requeue(refused, now_ns);
    }

    /// Puts refused cards back in front of the waiting ones; they wait from `since_ns`.
    fn requeue(&mut self, refused: Jobs, since_ns: i64) {
        if refused.is_empty() {
            return;
        }
        for (partition, mut cards) in refused {
            let waiting = self.pending.entry(partition).or_default();
            cards.append(waiting);
            *waiting = cards;
        }
        let since = self
            .pending_since_ns
            .map_or(since_ns, |held| held.min(since_ns));
        self.pending_since_ns = Some(since);
    }

    #[cfg(test)]
    fn settle(&mut self, now_ns: i64) {
        self.take_back(true, now_ns);
    }
}

impl Drop for CardTape {
    /// The end: the running commit is waited for, and what is left is committed here.
    fn drop(&mut self) {
        let Some(root) = self.lake.clone().filter(|_| self.live) else {
            return;
        };
        if let Some(worker) = self.worker.take() {
            let Worker {
                jobs,
                refused,
                handle,
                busy,
            } = worker;
            drop(jobs);
            if busy && let Ok(back) = refused.recv() {
                self.requeue(back, 0);
            }
            let _joined = handle.join();
        }
        let left = std::mem::take(&mut self.pending);
        if left.is_empty() {
            return;
        }
        for (partition, cards) in write(&root, left) {
            say(&serde_json::json!({
                "event": "CARD_DAY_LOST",
                "market": partition.0,
                "session": partition.1.to_string(),
                "cards": cards.len(),
            }));
        }
    }
}

impl Worker {
    /// The commit thread for `root`; `None` when no thread starts.
    fn start(root: PathBuf) -> Option<Worker> {
        let (jobs, inbox) = std::sync::mpsc::channel::<Jobs>();
        let (outbox, refused) = std::sync::mpsc::channel::<Jobs>();
        let handle = std::thread::Builder::new()
            .name("card-day-commit".into())
            .spawn(move || {
                for jobs in inbox {
                    if outbox.send(write(&root, jobs)).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Worker {
            jobs,
            refused,
            handle,
            busy: false,
        })
    }
}

/// Commits each partition's cards onto what the file holds; returns the cards of the partitions
/// it could not commit, each said on stderr.
fn write(root: &Path, jobs: Jobs) -> Jobs {
    let mut refused = BTreeMap::new();
    for (partition, cards) in jobs {
        let started = std::time::Instant::now();
        match write_partition(root, partition, &cards) {
            Ok((generation, rows, collected)) => say(&serde_json::json!({
                "event": "CARD_DAY_COMMITTED",
                "market": partition.0,
                "session": partition.1.to_string(),
                "cards": cards.len(),
                "rows": rows,
                "generation": generation,
                // The superseded generations collected, or why none could be (the commit stands).
                "collected": match collected {
                    Ok(count) => serde_json::json!(count),
                    Err(error) => serde_json::json!({ "error": error }),
                },
                "wall_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            })),
            Err(error) => {
                say(&serde_json::json!({
                    "event": "CARD_DAY_COMMIT_REFUSED",
                    "market": partition.0,
                    "session": partition.1.to_string(),
                    "cards": cards.len(),
                    "error": error,
                }));
                refused.insert(partition, cards);
            }
        }
    }
    refused
}

/// `market=<M>/date=<session>`.
fn partition_path((market, session): PartitionKey) -> String {
    format!("market={market}/date={}", session.format("%Y-%m-%d"))
}

/// One partition's commit: the committed rows and `cards`' rows as the next generation, then the
/// superseded generations collected. `(generation, rows added, collected or the gc's error)`.
fn write_partition(
    root: &Path,
    partition: PartitionKey,
    cards: &[CardSight],
) -> Result<(u64, usize, Result<usize, String>), String> {
    let path = partition_path(partition);
    let added = to_batch(cards)?;
    if added.num_rows() == 0 {
        return Err("NO_ROWS: the cards have no component".to_owned());
    }
    let committed = stock_analysis::ingest::read_committed(root, CARD_DAY_DATASET, &path)
        .map_err(|error| format!("READ_COMMITTED: {error}"))?;
    let (prev, mut batches) = committed.unwrap_or_default();
    let rows = added.num_rows();
    batches.push(added);
    let schema = Arc::new(card_day_schema_v1());
    let merged = concat_batches(&schema, &batches).map_err(|error| format!("MERGE: {error}"))?;
    let manifest = commit_partition_recovering(&CommitRequest {
        root,
        dataset: CARD_DAY_DATASET,
        partition: &path,
        batches: &[merged],
        schema_version: CARD_DAY_V1,
        key_columns: &KEY,
        expected_prev: prev,
        writer_id: WRITER_ID,
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .map_err(|error| format!("COMMIT: {error}"))?;
    Ok((manifest.generation(), rows, collect_superseded(root, &path)))
}

/// Collects the partition's superseded generations past their grace (module doc, "Disk").
fn collect_superseded(root: &Path, partition: &str) -> Result<usize, String> {
    let now_ns = stock_lake::layout::now_ns().map_err(|error| error.to_string())?;
    let request = GcRequest {
        root,
        dataset: CARD_DAY_DATASET,
        partition,
        grace_ns: SUPERSEDED_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        // A quarantined writer's output is evidence: never collected here.
        quarantine_grace_ns: i64::MAX,
        now_ns,
        pinned: &[],
    };
    let plan = gc_plan(
        &request,
        GcLimits {
            superseded_grace_ns: SUPERSEDED_GRACE_NS,
        },
    )
    .map_err(|error| error.to_string())?;
    if plan.collected.is_empty() {
        return Ok(0);
    }
    let report = tombstone_planned(&request, &plan.collected)
        .and_then(stock_lake::DeferredSweep::finish_removing_tombstones)
        .map_err(|error| error.to_string())?;
    Ok(report.collected.len())
}

/// What the file holds of `partition`: each candidate and source's latest card (module doc).
/// An unreadable file is said and read as empty — its commit is refused the same way, so
/// nothing overwrites it.
fn seen_in_file(root: &Path, partition: PartitionKey) -> HashMap<(String, Source), Seen> {
    match read_seen(root, &partition_path(partition)) {
        Ok(seen) => seen,
        Err(error) => {
            say(&serde_json::json!({
                "event": "CARD_DAY_READ_REFUSED",
                "market": partition.0,
                "session": partition.1.to_string(),
                "error": error,
            }));
            HashMap::new()
        }
    }
}

fn read_seen(root: &Path, partition: &str) -> Result<HashMap<(String, Source), Seen>, String> {
    let mut seen: HashMap<(String, Source), Seen> = HashMap::new();
    let Some((_, batches)) =
        stock_analysis::ingest::read_committed(root, CARD_DAY_DATASET, partition)
            .map_err(|error| error.to_string())?
    else {
        return Ok(seen);
    };
    for batch in &batches {
        let candidate = text_column(batch, "candidate_id")?;
        let source = text_column(batch, "source")?;
        let grade = text_column(batch, "card_grade")?;
        let setup = text_column(batch, "setup")?;
        let at = int_column(batch, "computed_at_ns")?;
        let score = int_column(batch, "score_ppm")?;
        for row in 0..batch.num_rows() {
            let Some(source) = Source::of_code(source.value(row)) else {
                continue;
            };
            let at_ns = at.value(row);
            let key = (candidate.value(row).to_owned(), source);
            if seen.get(&key).is_some_and(|held| held.at_ns >= at_ns) {
                continue;
            }
            seen.insert(
                key,
                Seen {
                    grade: grade.value(row).to_owned(),
                    setup: setup.value(row).to_owned(),
                    score_ppm: arrow::array::Array::is_valid(score, row).then(|| score.value(row)),
                    at_ns,
                },
            );
        }
    }
    Ok(seen)
}

fn text_column<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a StringArray, String> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<StringArray>())
        .ok_or_else(|| format!("column {name} is not text"))
}

fn int_column<'a>(batch: &'a RecordBatch, name: &str) -> Result<&'a Int64Array, String> {
    batch
        .column_by_name(name)
        .and_then(|column| column.as_any().downcast_ref::<Int64Array>())
        .ok_or_else(|| format!("column {name} is not an integer"))
}

/// One row: a card and one of its components.
type Row<'a> = (&'a CardSight, &'a Component);

fn text<'a>(rows: &[Row<'a>], value: impl Fn(Row<'a>) -> Option<&'a str>) -> ArrayRef {
    Arc::new(rows.iter().map(|row| value(*row)).collect::<StringArray>())
}

fn int<'a>(rows: &[Row<'a>], value: impl Fn(Row<'a>) -> Option<i64>) -> ArrayRef {
    Arc::new(rows.iter().map(|row| value(*row)).collect::<Int64Array>())
}

fn flag<'a>(rows: &[Row<'a>], value: impl Fn(Row<'a>) -> Option<bool>) -> ArrayRef {
    Arc::new(rows.iter().map(|row| value(*row)).collect::<BooleanArray>())
}

/// `cards` as `card_day.v1` rows (`card_day_schema_v1`'s order).
fn to_batch(cards: &[CardSight]) -> Result<RecordBatch, String> {
    let rows: Vec<Row<'_>> = cards
        .iter()
        .flat_map(|card| card.components.iter().map(move |part| (card, part)))
        .collect();
    let ppm = |value: Option<u32>| value.map(i64::from);
    let columns: Vec<ArrayRef> = vec![
        text(&rows, |(card, _)| Some(card.market.code())),
        Arc::new(
            rows.iter()
                .map(|(card, _)| Some(card.session.num_days_from_ce() - EPOCH_DAYS_FROM_CE))
                .collect::<Date32Array>(),
        ),
        int(&rows, |(card, _)| Some(card.computed_at_ns)),
        text(&rows, |(card, _)| Some(card.source.code())),
        text(&rows, |(card, _)| Some(card.candidate_id.as_str())),
        text(&rows, |(card, _)| Some(card.instrument_id.as_str())),
        text(&rows, |(card, _)| Some(card.strategy_id.as_str())),
        text(&rows, |(card, _)| Some(card.strategy_version.as_str())),
        text(&rows, |(card, _)| Some(card.setup)),
        text(&rows, |(card, _)| Some(card.score_rule)),
        text(&rows, |(card, _)| card.story_rule),
        text(&rows, |(card, _)| card.story_context),
        text(&rows, |(card, _)| card.regime.ok()),
        text(&rows, |(card, _)| card.regime.err().map(|(cause, _)| cause)),
        int(&rows, |(card, _)| {
            card.regime.err().map(|(_, number)| number)
        }),
        text(&rows, |(card, _)| Some(card.grade)),
        int(&rows, |(card, _)| ppm(card.score_ppm)),
        int(&rows, |(card, _)| ppm(card.p_ppm)),
        int(&rows, |(card, _)| ppm(card.s_ppm)),
        int(&rows, |(card, _)| ppm(card.w_ppm)),
        int(&rows, |(card, _)| ppm(Some(card.coverage_ppm))),
        flag(&rows, |(card, _)| Some(card.coverage_low)),
        int(&rows, |(card, _)| ppm(card.story_coverage_ppm)),
        flag(&rows, |(card, _)| card.story_in_force),
        int(&rows, |(card, _)| ppm(Some(card.risk_tier_ppm))),
        text(&rows, |(card, _)| Some(card.stock_grade)),
        text(&rows, |(card, _)| card.stock_grade_cause.as_deref()),
        text(&rows, |(card, _)| Some(card.stock_grade_record)),
        text(&rows, |(_, part)| Some(part.part)),
        Arc::new(
            rows.iter()
                .map(|(_, part)| Some(part.ordinal))
                .collect::<Int32Array>(),
        ),
        text(&rows, |(_, part)| Some(part.group)),
        text(&rows, |(_, part)| Some(part.id)),
        int(&rows, |(_, part)| ppm(Some(part.weight_ppm))),
        Arc::new(
            rows.iter()
                .map(|(_, part)| part.raw)
                .collect::<Float64Array>(),
        ),
        int(&rows, |(_, part)| ppm(part.f_ppm)),
        text(&rows, |(_, part)| Some(part.status)),
        text(&rows, |(_, part)| part.status_code),
        text(&rows, |(_, part)| {
            part.cause.as_ref().map(|(cause, _)| cause.as_str())
        }),
        int(&rows, |(_, part)| {
            part.cause.as_ref().and_then(|(_, number)| *number)
        }),
    ];
    RecordBatch::try_new(Arc::new(card_day_schema_v1()), columns)
        .map_err(|error| format!("BATCH: {error}"))
}

fn say(event: &serde_json::Value) {
    eprintln!("{event}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_strategy::playbook::profile::StockGrade;
    use stock_strategy::playbook::score::{Grade, IndicatorStatus};

    /// 2026-11-03T01:00:00Z — 10:00 KST.
    const NOW_NS: i64 = 1_793_667_600_000_000_000;
    const MINUTE_NS: i64 = 60_000_000_000;

    /// A started tape of `lake`.
    fn live(lake: Option<PathBuf>) -> CardTape {
        let mut tape = CardTape::new(lake);
        tape.start();
        tape
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "host-card-tape-{tag}-{}-{}",
            std::process::id(),
            NOW_NS
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch");
        dir
    }

    fn session() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 3).expect("date")
    }

    /// A discovered candidate of `instrument`.
    fn candidate(instrument: &str) -> CandidateId {
        use stock_domain::discovery::DiscoveryAxis;
        use stock_domain::instrument::InstrumentId;
        use stock_domain::scenario::Horizon;
        use stock_domain::time::Pit4;
        use stock_strategy::ir::RawIdentity;
        use stock_strategy::lifecycle::{CandidateRegistry, DiscoverySignal};

        let mut registry = CandidateRegistry::new();
        let signal = DiscoverySignal::new(
            InstrumentId::new(instrument).expect("instrument"),
            "base-1",
            Horizon::Days,
            Pit4::new(100, 100, 100, 100).expect("pit"),
        )
        .expect("signal");
        let identity = RawIdentity {
            strategy_id: "S04_SWING_BREAKOUT".into(),
            version: "1.5.0".into(),
        };
        registry
            .discover(&signal, &identity, DiscoveryAxis::Structural)
            .expect("discovered")
            .candidate_id
    }

    fn reading(id: &'static str, f_ppm: Option<u32>, status: IndicatorStatus) -> IndicatorReading {
        IndicatorReading {
            group: "TREND",
            id,
            raw: f_ppm.map(|f| f64::from(f) / 1e6),
            f_ppm,
            f: f_ppm.map(|f| f64::from(f) / 1e6),
            weight_ppm: 500_000,
            status,
        }
    }

    /// A card graded `grade` at `score_ppm`: one known row and one unknown, or both unknown
    /// without a score (an unscored D).
    fn card(grade: Grade, score_ppm: Option<u32>) -> ScoreCard {
        let known = match score_ppm {
            Some(score) => reading("trend_d1_hh_hl", Some(score), IndicatorStatus::Known),
            None => reading("trend_d1_hh_hl", None, IndicatorStatus::NotSupplied),
        };
        ScoreCard {
            rule: "test",
            playbook: stock_strategy::playbook::Playbook::Brk,
            per_indicator: vec![
                known,
                reading("high52w_nearness", None, IndicatorStatus::Unknown),
            ],
            score_ppm,
            score: score_ppm.map(|score| f64::from(score) / 1e6),
            coverage_ppm: if score_ppm.is_some() { 500_000 } else { 0 },
            coverage: if score_ppm.is_some() { 0.5 } else { 0.0 },
            grade,
            coverage_low: score_ppm.is_none(),
            risk_tier_ppm: 0,
            unrecognized: Vec::new(),
            playbook_score_ppm: score_ppm,
            story: None,
            grade_story: None,
        }
    }

    fn causes() -> CardCauses {
        CardCauses {
            rows: vec![("high52w_nearness", ("D1_HISTORY_SHORT", 37))],
            story: Vec::new(),
            regime: Err(("NO_REGIME_BASIS", 1)),
        }
    }

    fn stock() -> EntryStockGrade {
        EntryStockGrade {
            graded: Graded::Ungraded {
                cause: "STORY_NOT_SUPPLIED".to_owned(),
            },
            record: "STORY_RUN",
            story_session: None,
            as_of_ns: None,
        }
    }

    fn sight(instrument: &str, card: &ScoreCard, at_ns: i64) -> CardSight {
        CardSight::of(
            Source::Preview,
            (MarketId::Kr, session()),
            &candidate(instrument),
            (card, &stock(), &causes()),
            at_ns,
        )
    }

    /// The committed partition, each file's columns checked against the contract
    /// (`stock_lake::schema::expected_schema`): names, types and nullability.
    fn read(root: &Path) -> (u64, RecordBatch) {
        let path = partition_path(("KR", session()));
        let (generation, batches) =
            stock_analysis::ingest::read_committed(root, CARD_DAY_DATASET, &path)
                .expect("readable")
                .expect("committed");
        let manifest =
            stock_lake::reader::read_manifest_at(root, CARD_DAY_DATASET, &path, generation)
                .expect("manifest");
        assert_eq!(manifest.schema_version(), CARD_DAY_V1);
        let expected =
            stock_lake::schema::expected_schema(CARD_DAY_DATASET, CARD_DAY_V1).expect("known");
        let shape = |fields: &arrow::datatypes::Fields| {
            fields
                .iter()
                .map(|field| {
                    (
                        field.name().clone(),
                        field.data_type().clone(),
                        field.is_nullable(),
                    )
                })
                .collect::<Vec<_>>()
        };
        for batch in &batches {
            assert_eq!(shape(batch.schema().fields()), shape(expected.fields()));
        }
        let schema = Arc::new(card_day_schema_v1());
        (
            generation,
            concat_batches(&schema, &batches).expect("one batch"),
        )
    }

    /// A C card, a scored D and an unscored D each make their rows, every component with its
    /// status; the unknown row carries its cause and number, the unscored D's not-supplied row
    /// `NO_PRODUCER`.
    #[test]
    fn c_d_and_unscored_d_cards_make_rows_with_their_causes() {
        let lake = scratch("cd");
        let mut tape = live(Some(lake.clone()));
        tape.note(sight("KRX:005930", &card(Grade::C, Some(450_000)), NOW_NS));
        tape.note(sight("KRX:000660", &card(Grade::D, Some(200_000)), NOW_NS));
        tape.note(sight("KRX:035420", &card(Grade::D, None), NOW_NS));
        assert_eq!(tape.pending_cards(), 3);
        let cards = tape.pending.values().flatten().collect::<Vec<_>>();
        assert_eq!(
            cards.iter().map(|card| card.grade).collect::<Vec<_>>(),
            ["C", "D", "D"]
        );
        let unknown = &cards[0].components[1];
        assert_eq!(
            (unknown.id, unknown.status, unknown.cause.clone()),
            (
                "high52w_nearness",
                "UNKNOWN",
                Some(("D1_HISTORY_SHORT".to_owned(), Some(37)))
            )
        );
        assert_eq!(cards[0].components[0].cause, None, "a known row has none");
        let unscored = &cards[2];
        assert_eq!(unscored.score_ppm, None);
        assert_eq!(
            unscored.components[0].cause,
            Some(("NO_PRODUCER".to_owned(), Some(1)))
        );
        let batch =
            to_batch(&tape.pending.values().flatten().cloned().collect::<Vec<_>>()).expect("rows");
        assert_eq!(batch.num_rows(), 6, "two components a card");
        drop(tape);
        let _ = std::fs::remove_dir_all(&lake);
    }

    /// The same card computed again adds nothing; a grade change adds a row; two cards of one
    /// candidate at one instant keep the later; a card of another source is its own.
    #[test]
    fn the_same_card_adds_nothing_and_a_move_adds_a_row() {
        let lake = scratch("same");
        let mut tape = live(Some(lake.clone()));
        tape.note(sight("KRX:005930", &card(Grade::C, Some(450_000)), NOW_NS));
        tape.note(sight(
            "KRX:005930",
            &card(Grade::C, Some(450_000)),
            NOW_NS + MINUTE_NS,
        ));
        assert_eq!(tape.pending_cards(), 1, "the same card again");
        tape.note(sight(
            "KRX:005930",
            &card(Grade::B, Some(620_000)),
            NOW_NS + 2 * MINUTE_NS,
        ));
        assert_eq!(tape.pending_cards(), 2, "a grade change");
        tape.note(sight(
            "KRX:005930",
            &card(Grade::B, Some(640_000)),
            NOW_NS + 2 * MINUTE_NS,
        ));
        assert_eq!(tape.pending_cards(), 2, "the later card of one instant");
        let last = tape.pending.values().flatten().last().expect("a card");
        assert_eq!(last.score_ppm, Some(640_000));
        let planned = CardSight {
            source: Source::Planned,
            ..sight(
                "KRX:005930",
                &card(Grade::B, Some(640_000)),
                NOW_NS + 2 * MINUTE_NS,
            )
        };
        tape.note(planned);
        assert_eq!(tape.pending_cards(), 3, "the planner's card is its own");
        drop(tape);
        let _ = std::fs::remove_dir_all(&lake);
    }

    /// Nothing is handed to the file before 15 minutes of engine time; then the commit (on its
    /// thread) reads back as `card_day.v1`, the cause on its row.
    #[test]
    fn a_commit_waits_its_cadence_and_reads_back_as_the_contract() {
        let lake = scratch("commit");
        let mut tape = live(Some(lake.clone()));
        tape.note(sight("KRX:005930", &card(Grade::D, Some(200_000)), NOW_NS));
        tape.flush_due(NOW_NS + 14 * MINUTE_NS);
        assert_eq!(tape.pending_cards(), 1, "not yet");
        assert!(tape.worker.is_none());
        tape.flush_due(NOW_NS + 15 * MINUTE_NS);
        assert_eq!(tape.pending_cards(), 0, "handed to the thread");
        tape.settle(NOW_NS + 15 * MINUTE_NS);
        assert_eq!(tape.pending_cards(), 0, "nothing refused");
        let (generation, batch) = read(&lake);
        assert_eq!(generation, 1);
        assert_eq!(batch.num_rows(), 2);
        let cause = text_column(&batch, "cause_code").expect("column");
        let item = text_column(&batch, "item_id").expect("column");
        let number = int_column(&batch, "cause_number").expect("column");
        assert_eq!(item.value(1), "high52w_nearness");
        assert_eq!(cause.value(1), "D1_HISTORY_SHORT");
        assert_eq!(number.value(1), 37);
        assert!(arrow::array::Array::is_null(cause, 0), "the known row");
        assert_eq!(
            text_column(&batch, "regime_cause")
                .expect("column")
                .value(0),
            "NO_REGIME_BASIS"
        );
        assert_eq!(
            text_column(&batch, "stock_grade").expect("column").value(0),
            "UNGRADED"
        );
        drop(tape);
        let _ = std::fs::remove_dir_all(&lake);
    }

    /// A restarted tape keeps the earlier rows (each commit is the file plus the new rows), and
    /// the same card after the restart adds nothing.
    #[test]
    fn a_restart_keeps_the_earlier_rows_and_adds_nothing_again() {
        let lake = scratch("restart");
        let mut first = live(Some(lake.clone()));
        first.note(sight("KRX:005930", &card(Grade::C, Some(450_000)), NOW_NS));
        drop(first);
        let (_, batch) = read(&lake);
        assert_eq!(batch.num_rows(), 2, "the end commits what is left");

        let mut second = live(Some(lake.clone()));
        second.note(sight(
            "KRX:005930",
            &card(Grade::C, Some(450_000)),
            NOW_NS + 30 * MINUTE_NS,
        ));
        assert_eq!(second.pending_cards(), 0, "the file says it already");
        second.note(sight(
            "KRX:000660",
            &card(Grade::D, None),
            NOW_NS + 30 * MINUTE_NS,
        ));
        drop(second);
        let (generation, batch) = read(&lake);
        assert_eq!(generation, 2);
        assert_eq!(batch.num_rows(), 4, "the earlier rows and the new card's");
        let instruments = text_column(&batch, "instrument_id").expect("column");
        assert_eq!(
            (instruments.value(0), instruments.value(3)),
            ("KRX:005930", "KRX:000660")
        );
        let _ = std::fs::remove_dir_all(&lake);
    }

    /// A refused commit fails nothing: its cards come back and wait; no lake keeps nothing, said
    /// once; a dormant tape keeps and writes nothing.
    #[test]
    fn a_refused_commit_keeps_its_cards_and_no_lake_keeps_nothing() {
        let dir = scratch("refused");
        // A file where the lake root should be: every commit is refused.
        let root = dir.join("not-a-dir");
        std::fs::write(&root, b"x").expect("file");
        let mut tape = live(Some(root));
        tape.note(sight("KRX:005930", &card(Grade::C, Some(450_000)), NOW_NS));
        tape.flush_due(NOW_NS + 15 * MINUTE_NS);
        tape.settle(NOW_NS + 15 * MINUTE_NS);
        assert_eq!(tape.pending_cards(), 1, "back, waiting for the next commit");
        // It waits its cadence again from the refusal: no commit every tick.
        tape.flush_due(NOW_NS + 16 * MINUTE_NS);
        assert_eq!(tape.pending_cards(), 1);
        assert!(tape.worker.as_ref().is_some_and(|worker| !worker.busy));
        drop(tape);

        let mut off = live(None);
        off.note(sight("KRX:005930", &card(Grade::C, Some(450_000)), NOW_NS));
        off.flush_due(NOW_NS + 15 * MINUTE_NS);
        assert_eq!(off.pending_cards(), 0);
        assert!(off.off_said);

        // A dormant tape (a probe's runner on the live lake) keeps nothing and says nothing.
        let lake = scratch("dormant");
        let mut dormant = CardTape::new(Some(lake.clone()));
        dormant.note(sight("KRX:005930", &card(Grade::C, Some(450_000)), NOW_NS));
        assert_eq!(dormant.pending_cards(), 0);
        assert!(!dormant.off_said);
        drop(dormant);
        assert!(!lake.join(CARD_DAY_DATASET).exists(), "nothing written");
        let _ = std::fs::remove_dir_all(&lake);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stock grade that is a grade states its code and no cause.
    #[test]
    fn a_graded_stock_states_its_code() {
        let graded = EntryStockGrade {
            graded: Graded::Grade {
                grade: StockGrade::A,
                story_ppm: 640_000,
                basis: stock_strategy::playbook::profile::GradeBasis {
                    used: vec!["eps_growth"],
                    missing: Vec::new(),
                    weight_used_ppm: 800_000,
                },
            },
            record: "FILL",
            story_session: None,
            as_of_ns: None,
        };
        let card = card(Grade::A, Some(800_000));
        let sight = CardSight::of(
            Source::Planned,
            (MarketId::Us, session()),
            &candidate("KRX:005930"),
            (&card, &graded, &causes()),
            NOW_NS,
        );
        assert_eq!(sight.partition(), ("US", session()));
        assert_eq!(
            (
                sight.stock_grade,
                sight.stock_grade_cause,
                sight.stock_grade_record
            ),
            ("A", None, "FILL")
        );
    }
}
