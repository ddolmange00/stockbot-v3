//! The day's `S1` bars as the collector commits them: [`LakeTailSource`], the
//! [`MarketSource`] a runtime follows a trading day with.
//!
//! [`LakeReplaySource`](super::LakeReplaySource) decodes the generation
//! `CURRENT` names when it is opened and nothing after it, so a runtime booted
//! before the open never sees the day: the streaming process
//! (`stock_stream::pipeline::LakeWriter`) commits a new generation of every
//! bucket partition that took a bar, every few seconds while the market
//! trades. A tail reads them as they come.
//!
//! # What it reads
//!
//! The bucket partitions of `bars/market=<M>/tf=S1/date=<D>` below the lake
//! root — every `bucket=…` directory of the date, whatever bucket count the
//! writer uses (`stock_domain::lake::bars_partition_bucketed`) — where `D` is
//! the market-local date of the session the instant belongs to on the boot
//! calendar: today's session until it is over, else the next trading day's
//! (the runner's own session rule). [`LakeTailSource::refresh`] probes every
//! partition's `CURRENT` at most once per [`TAIL_PROBE_NS`] of the engine
//! clock and decodes the ones whose generation moved; [`MarketSource::next`]
//! only hands out what was read. A date without a directory and a partition
//! without `CURRENT` hold a day that has not started: nothing to read, not an
//! error.
//!
//! When the session is over the tail reads its date's partitions one last
//! time and moves to the next session's date; it never goes back to a date it
//! left. A row the collector commits to the old date after that is not read:
//! the session is over minutes after its last regular bar, well past the
//! collector's commit interval. The first probe starts on the date today's
//! midnight belongs to, so a runtime started after its session reads what the
//! collector committed that day — the uninterrupted tail's last read of it —
//! before it moves on; a runtime started on a later day starts on that day.
//!
//! # What it emits
//!
//! Every row of the date once, as the fact `NormalizedFact::from_bar` makes of
//! it with the row's own receipt clock (`bars.v2` `ingested_at_ns`), in the
//! replay source's delivery order (`source.rs`, "Delivery order") — the
//! receipt instant, then availability, then the row's identity
//! `(instrument, second, revision)` — each once its ingest instant is at or
//! before `upto`. The queue is ordered by receipt, so a row received late
//! never holds back one received before it; the head waits only for its own
//! instant. A generation is a snapshot (the writer rewrites the day's
//! rows at every commit), so a re-read finds every row again: an identity
//! already taken is not queued again, and never emitted twice. A correction is
//! a new identity (`revision + 1`, `IMP-50-DATA.md` §9) and is emitted when it
//! becomes knowable, whatever second it corrects — what a replay of the
//! partition emits, and what common truth takes: its bar lanes revise the
//! interval, and truth keeps the latest sample. A row committed after rows of
//! a later receipt were emitted (another bucket's commit landing later) is
//! emitted when it is read: late, never dropped — the one place the tail's
//! order departs from a replay of the day's final generations.
//!
//! # Restart
//!
//! A tail keeps no position of its own, and no journal keeps one for it
//! (runtime generation 29): a booting runner reads its tails at the boot instant and takes
//! every row received by then before its first tick (`runner.rs` `Runner::seed_today`) — the
//! lanes' tape whole, the other tape's newest row per instrument — so the first tick emits
//! only rows received after the boot. [`LakeTailSource::resume`] marks one fact taken without
//! emitting it.
//!
//! # The minute tape
//!
//! [`LakeTailSource::open_tape`] with [`TailTape::RestMinutes`] follows the
//! collector's REST minute tape the same way: the bucket partitions of
//! `bars_rest/market=<M>/tf=M1/date=<D>` (`stock_stream::tape`), each row an
//! `OHLCV.M1` fact whose event instant is its minute's end. Nothing else
//! changes — the same probe, order, restart and refusal rules — and the two
//! tails of a market are two sources to the runner (`tail:<M>` and
//! `tail:<M>:M1`), whose provenances name their own dataset and timeframe.
//!
//! # Errors
//!
//! A partition generation that cannot be read — a lake failure, a file that
//! did not verify, a schema other than `bars.v1`/`bars.v2`, a `bars.v1`
//! generation (it recorded no receipt clock), a row without its receipt
//! clock — is refused whole: none of its rows is queued, the error names it
//! ([`SourceError::Unread`]), and it is not read again until its `CURRENT`
//! moves (the writer's next generation rewrites every file). The other
//! partitions are read regardless.
//!
//! A row that cannot become a fact — a price scale finer than the market's
//! and the lake's finest (`source.rs`, "One price scale per market"), a fact
//! the PIT order refuses — is its instrument's, not the bucket's (every
//! generation rewrites the day, so a bucket refused for it would stay
//! refused all day): the instrument is refused for the rest of the date —
//! none of its rows not emitted yet is queued or emitted, so its series of
//! the date ends at its last emitted second and never resumes past a hole —
//! said once ([`SourceError::Unread`], naming the instrument, the second and
//! why), and every other row of the generation is read. Its lanes then age
//! like those of an instrument that stopped printing.
//!
//! # Bounds
//!
//! A probe lists one directory, reads one `CURRENT` per bucket, and decodes
//! only the partitions whose generation moved — the whole day so far of each,
//! since a generation is a snapshot. The tail holds the identities it took on
//! the current date (one per traded second and revision of an instrument,
//! dropped when the date moves on) and the rows read and not yet emitted.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::NaiveDate;
use stock_data::calendar::MarketCalendar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition;
use stock_domain::market::MarketId;
use stock_lake::layout;
use stock_provider::orchestrator::registry::ProviderId;
use stock_runtime::lake_pins::LakeGenerationRef;
use stock_stream::facts::NormalizedFact;
use stock_stream::pipeline::{BARS_DATASET, BARS_V2, BarRow, read_committed_bars_in};
use stock_stream::tape::TAPE_DATASET;

use super::runner::{day_start, session_of};
use super::source::{at_market_scale, readable};
use super::{IngestClock, MarketSource, RuntimeInput, SourceError, SourceProvenance, interval_ns};
use crate::service::Time;

/// How often a tail probes its partitions for a newer generation, on the
/// engine clock.
///
/// `[U]` prior: the collector commits a generation every
/// `stock_stream::pipeline::DEFAULT_BATCH_INTERVAL_NS` (5 s) or 512 rows,
/// whichever comes first. Probing five times per interval adds at most a
/// second to a bar's delivery and keeps the lake reads — one listing and one
/// `CURRENT` per bucket — off the runner's other ticks.
pub const TAIL_PROBE_NS: i64 = 1_000_000_000;

/// `SourceProvenance::kind` of a tail.
pub const LAKE_TAIL: &str = "LAKE_TAIL";

/// The name of a bucket partition's directory below its date
/// (`stock_domain::lake::bars_partition_bucketed`: `…/date=<D>/bucket=<NN>`).
const BUCKET_SEGMENT: &str = "bucket=";

/// A partition generation a tail read, pinned for the rows taken from it: a
/// generation is a snapshot of its partition's day, so the newest one read
/// holds every row taken from the partition. Its lake address is checked when
/// the generation is read, so a pin always has one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TailPin {
    dataset: String,
    partition: String,
    id: String,
}

impl TailPin {
    /// The pin of `partition`'s `generation`, refused when the address is not
    /// one a trial can record.
    fn new(dataset: &str, partition: &str, generation: u64) -> Result<TailPin, SourceError> {
        let id = LakeGenerationRef::new(dataset, partition, generation)
            .and_then(|reference| reference.generation_id())
            .map_err(|error| SourceError::Contract(format!("no lake address: {error}")))?;
        Ok(TailPin {
            dataset: dataset.to_owned(),
            partition: partition.to_owned(),
            id,
        })
    }

    /// Partition below the tape's dataset.
    pub fn partition(&self) -> &str {
        &self.partition
    }

    /// `<dataset>/<partition>`: the partition's address across the tapes.
    pub fn address(&self) -> String {
        format!("{}/{}", self.dataset, self.partition)
    }

    /// The generation's lake address (`LakeGenerationRef::generation_id`), as
    /// a trial records it.
    pub fn generation_id(&self) -> &str {
        &self.id
    }
}

/// What was read of one bucket partition.
#[derive(Debug, Default)]
struct Partition {
    /// The generation whose rows were queued.
    read: Option<u64>,
    /// A generation that could not be read; not read again until `CURRENT`
    /// names another.
    refused: Option<u64>,
}

/// A row read and not emitted yet, with the generation it was read from.
struct Queued {
    fact: NormalizedFact,
    pin: TailPin,
}

/// The queue order (module doc, "What it emits"): the receipt instant, then
/// availability, then the row's identity — instrument, second (the fact's
/// event instant, its interval end) and revision.
type Order = (i64, i64, String, i64, u32);

/// Which of the collector's tapes a tail follows (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailTape {
    /// The socket's `S1` prints: `bars/market=<M>/tf=S1`.
    Prints,
    /// The REST minute tape's `M1` bars: `bars_rest/market=<M>/tf=M1`.
    RestMinutes,
}

impl TailTape {
    /// The dataset and the timeframe of the tape's rows.
    pub const fn layout(self) -> (&'static str, Timeframe) {
        match self {
            TailTape::Prints => (BARS_DATASET, Timeframe::S1),
            TailTape::RestMinutes => (TAPE_DATASET, Timeframe::M1),
        }
    }

    /// The tape of `timeframe`'s rows: `S1` prints, `M1` REST minutes.
    pub fn of(timeframe: Timeframe) -> Option<TailTape> {
        match timeframe {
            Timeframe::S1 => Some(TailTape::Prints),
            Timeframe::M1 => Some(TailTape::RestMinutes),
            _ => None,
        }
    }
}

/// The day's `S1` partitions of one market as the collector commits them
/// (module doc).
pub struct LakeTailSource {
    root: PathBuf,
    /// Dataset below the root.
    dataset: &'static str,
    /// The rows' timeframe.
    timeframe: Timeframe,
    market: MarketId,
    route: String,
    provider: ProviderId,
    calendar: Arc<dyn MarketCalendar + Send + Sync>,
    /// The session date whose partitions are read; `None` before the first
    /// probe.
    date: Option<NaiveDate>,
    /// The date's bucket partitions.
    partitions: BTreeMap<String, Partition>,
    /// Engine instant of the last probe.
    probed_ns: Option<i64>,
    /// Per instrument, the identities `(event instant, revision)` taken on
    /// the date — emitted, or marked taken ([`LakeTailSource::resume`]).
    taken: BTreeMap<String, BTreeSet<(i64, u32)>>,
    /// Rows read and not emitted.
    queue: BTreeMap<Order, Queued>,
    /// The generation the input `next` returned last was read from.
    last: Option<TailPin>,
    /// Instruments refused for the rest of the date (module doc, "Errors"),
    /// with why.
    refused: BTreeMap<String, String>,
}

impl LakeTailSource {
    /// A tail of `market`'s `S1` partitions below the lake `root`, placing
    /// sessions by `calendar` (the boot calendar of the market) and entering
    /// its facts on `route` under `provider` — both checked by the composition
    /// against its own registry when a fact is applied. Nothing is read here.
    pub fn open(
        root: &Path,
        market: MarketId,
        route: &str,
        provider: ProviderId,
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
    ) -> Result<Self, SourceError> {
        Self::open_tape(root, market, route, provider, calendar, TailTape::Prints)
    }

    /// [`LakeTailSource::open`] of either tape (module doc, "The minute tape").
    pub fn open_tape(
        root: &Path,
        market: MarketId,
        route: &str,
        provider: ProviderId,
        calendar: Arc<dyn MarketCalendar + Send + Sync>,
        tape: TailTape,
    ) -> Result<Self, SourceError> {
        let (dataset, timeframe) = tape.layout();
        if route.trim().is_empty() {
            return Err(SourceError::Contract("a tail names its route".into()));
        }
        if calendar.market() != market {
            return Err(SourceError::Contract(format!(
                "a {} calendar cannot place {market} sessions",
                calendar.market()
            )));
        }
        Ok(Self {
            root: root.to_path_buf(),
            dataset,
            timeframe,
            market,
            route: route.to_owned(),
            provider,
            calendar,
            date: None,
            partitions: BTreeMap::new(),
            probed_ns: None,
            taken: BTreeMap::new(),
            queue: BTreeMap::new(),
            last: None,
            refused: BTreeMap::new(),
        })
    }

    /// The market followed.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// The tape followed: `S1` (the prints) or `M1` (the REST minutes).
    pub const fn timeframe(&self) -> Timeframe {
        self.timeframe
    }

    /// The session date whose partitions are read; `None` before the first
    /// probe.
    pub const fn date(&self) -> Option<NaiveDate> {
        self.date
    }

    /// Rows read and not emitted yet.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// The generation the input [`MarketSource::next`] returned last was read
    /// from.
    pub fn last_pin(&self) -> Option<&TailPin> {
        self.last.as_ref()
    }

    /// Marks a fact as taken from this tail without emitting it: its
    /// identity is never queued or emitted again (module doc, "Restart").
    pub fn resume(&mut self, fact: &NormalizedFact) {
        self.taken
            .entry(fact.instrument.clone())
            .or_default()
            .insert((fact.occurred_at_ns, fact.revision));
    }

    /// Reads what was committed since the last probe, at most once per
    /// [`TAIL_PROBE_NS`] of `now`'s engine clock: the partitions of the date
    /// of the session `now` belongs to, the date before first when that
    /// session has ended since (module doc, "What it reads").
    ///
    /// # Errors
    ///
    /// [`SourceError::Unread`] naming every partition generation that could
    /// not be read (module doc, "Errors") — every other partition was read;
    /// [`SourceError::Contract`] when the calendar places no session near
    /// `now`, and nothing was read.
    pub fn refresh(&mut self, now: Time) -> Result<(), SourceError> {
        if self
            .probed_ns
            .is_some_and(|at| now.monotonic_ns.saturating_sub(at) < TAIL_PROBE_NS)
        {
            return Ok(());
        }
        self.probed_ns = Some(now.monotonic_ns);
        let target = self.session_date(now.unix_ns)?;
        let mut date = match self.date {
            Some(date) => date,
            // The first probe starts on the date today's midnight belongs
            // to: a runtime started after its session reads what the
            // collector committed that day — the uninterrupted tail's last
            // read of it — before it moves on.
            None => {
                let midnight = day_start(self.market, now.unix_ns)
                    .map_err(|error| SourceError::Contract(error.to_string()))?;
                self.session_date(midnight)?
            }
        };
        let mut unread = Vec::new();
        if date < target {
            // The session is over: its last reads, then the next one's date.
            self.read_date(date, &mut unread);
            self.partitions.clear();
            self.taken.clear();
            self.refused.clear();
            date = target;
        }
        // A clock that went back leaves the date: a tail never returns to a
        // date it left.
        self.date = Some(date);
        self.read_date(date, &mut unread);
        if unread.is_empty() {
            Ok(())
        } else {
            Err(SourceError::Unread(unread))
        }
    }

    /// The market-local date of the session `at_ns` belongs to (`runner.rs`
    /// `session_of`: today's until it is over, else the next trading day's).
    fn session_date(&self, at_ns: i64) -> Result<NaiveDate, SourceError> {
        session_of(self.calendar.as_ref(), at_ns)
            .map(|session| session.date)
            .map_err(|error| SourceError::Contract(error.to_string()))
    }

    /// Reads every bucket partition of `date` whose generation moved.
    fn read_date(&mut self, date: NaiveDate, unread: &mut Vec<String>) {
        let day = match self.day_partition(date) {
            Ok(day) => day,
            Err(error) => {
                unread.push(error.to_string());
                return;
            }
        };
        let buckets = layout::partition_dir(&self.root, self.dataset, &day)
            .and_then(|dir| layout::list_dir(&dir));
        let buckets = match buckets {
            Ok(entries) => entries,
            Err(error) => {
                unread.push(format!("{day}: {error}"));
                return;
            }
        };
        for (name, is_dir) in buckets {
            if !is_dir || !name.starts_with(BUCKET_SEGMENT) {
                continue;
            }
            let partition = format!("{day}/{name}");
            match self.read_partition(&partition) {
                Ok(refused) => {
                    unread.extend(
                        refused
                            .into_iter()
                            .map(|refused| format!("{partition}: {refused}")),
                    );
                }
                Err(reason) => unread.push(format!("{partition}: {reason}")),
            }
        }
    }

    /// `market=<M>/tf=<TF>/date=<D>` below the tape's dataset.
    fn day_partition(&self, date: NaiveDate) -> Result<String, SourceError> {
        let domain = bars_partition(self.market, self.timeframe, &date.to_string())
            .map_err(|error| SourceError::Contract(error.to_string()))?;
        layout::from_domain_partition(BARS_DATASET, &domain)
            .map_err(|error| SourceError::Contract(error.to_string()))
    }

    /// Queues the rows of `partition`'s committed generation not taken or
    /// queued yet, when `CURRENT` names a generation neither read nor
    /// refused. A partition with no `CURRENT` has nothing yet. `Ok` holds the
    /// instruments the read refused for the rest of the date (module doc,
    /// "Errors"), one line each.
    fn read_partition(&mut self, partition: &str) -> Result<Vec<String>, String> {
        let current = layout::partition_dir(&self.root, self.dataset, partition)
            .and_then(|dir| layout::read_current(&dir))
            .map_err(|error| error.to_string())?;
        let Some(current) = current else {
            return Ok(Vec::new());
        };
        let state = self.partitions.entry(partition.to_owned()).or_default();
        if state.read == Some(current) || state.refused == Some(current) {
            return Ok(Vec::new());
        }
        match self.queue_generation(partition) {
            Ok((generation, refused)) => {
                let state = self.partitions.entry(partition.to_owned()).or_default();
                state.read = generation.or(state.read);
                state.refused = None;
                Ok(refused)
            }
            Err(error) => {
                self.partitions
                    .entry(partition.to_owned())
                    .or_default()
                    .refused = Some(current);
                Err(format!("generation {current}: {error}"))
            }
        }
    }

    /// Decodes `partition`'s committed generation and queues its new rows —
    /// all of them or, when the generation cannot be read, none; a row that
    /// cannot become a fact refuses its instrument for the rest of the date
    /// instead (module doc, "Errors"). Returns the generation read — `None`
    /// when `CURRENT` vanished since it was probed — and the instruments it
    /// refused, one line each.
    fn queue_generation(
        &mut self,
        partition: &str,
    ) -> Result<(Option<u64>, Vec<String>), SourceError> {
        let Some(committed) =
            read_committed_bars_in(&self.root, self.dataset, partition, u64::MAX)?
        else {
            return Ok((None, Vec::new()));
        };
        readable(&committed, IngestClock::Row)?;
        if !committed.quarantined.is_empty() {
            return Err(SourceError::Contract(format!(
                "files that did not verify: {}",
                committed.quarantined.join("; ")
            )));
        }
        let pin = TailPin::new(self.dataset, partition, committed.generation)?;
        let width = interval_ns(self.timeframe).ok_or_else(|| {
            SourceError::Contract(format!("{} has no fixed width", self.timeframe.code()))
        })?;
        let mut fresh: Vec<(Order, NormalizedFact)> = Vec::new();
        let mut refused: BTreeMap<String, String> = BTreeMap::new();
        for row in &committed.rows {
            if self.refused.contains_key(&row.instrument_id)
                || refused.contains_key(&row.instrument_id)
            {
                continue;
            }
            let identity = identity(row, width)?;
            if self
                .taken
                .get(&row.instrument_id)
                .is_some_and(|taken| taken.contains(&identity))
            {
                continue;
            }
            let ingested_at_ns = row.ingested_at_ns.ok_or_else(|| {
                SourceError::ProvenanceMissing(format!(
                    "{} at {} revision {} carries no receipt instant",
                    row.instrument_id, row.ts_ns, row.revision
                ))
            })?;
            let order = (
                ingested_at_ns,
                row.pit_available_at_ns,
                row.instrument_id.clone(),
                identity.0,
                identity.1,
            );
            if self.queue.contains_key(&order) {
                continue;
            }
            // At the market's one price scale (`source.rs`, "One price scale
            // per market"); a row that cannot become a fact is its
            // instrument's (module doc, "Errors").
            let mut scaled = row.clone();
            let fact = at_market_scale(&mut scaled).and_then(|()| {
                NormalizedFact::from_bar_of(
                    &scaled,
                    width,
                    self.provider.clone(),
                    self.route.clone(),
                    ingested_at_ns,
                )
                .map_err(SourceError::Row)
            });
            match fact {
                Ok(fact) => fresh.push((order, fact)),
                Err(error) => {
                    refused.insert(
                        row.instrument_id.clone(),
                        format!(
                            "{} refused for the rest of {}: its row at {} revision {}: {error}",
                            row.instrument_id,
                            self.date.map_or_else(String::new, |date| date.to_string()),
                            row.ts_ns,
                            row.revision
                        ),
                    );
                }
            }
        }
        // Nothing of a refused instrument is emitted after its refusal: not
        // this generation's rows, not the ones queued before.
        fresh.retain(|(order, _)| !refused.contains_key(&order.2));
        self.queue
            .retain(|order, _| !refused.contains_key(&order.2));
        let said: Vec<String> = refused.values().cloned().collect();
        self.refused.extend(refused);
        for (order, fact) in fresh {
            self.queue.insert(
                order,
                Queued {
                    fact,
                    pin: pin.clone(),
                },
            );
        }
        Ok((Some(committed.generation), said))
    }
}

/// A row's identity as its fact carries it: the event instant
/// (`NormalizedFact::from_bar_of`: the interval end) and the revision.
fn identity(row: &BarRow, width: i64) -> Result<(i64, u32), SourceError> {
    row.ts_ns
        .checked_add(width)
        .map(|end| (end, row.revision))
        .ok_or_else(|| {
            SourceError::Row(format!(
                "{} at {}: the second's end leaves i64",
                row.instrument_id, row.ts_ns
            ))
        })
}

impl MarketSource for LakeTailSource {
    fn next(&mut self, upto: Time) -> Result<Option<RuntimeInput>, SourceError> {
        loop {
            let Some(head) = self.queue.first_entry() else {
                return Ok(None);
            };
            // The head is the earliest receipt read; it waits for its own
            // ingest instant, and `upto` is never moved onto it.
            if head.get().fact.ingested_at_ns > upto.unix_ns {
                return Ok(None);
            }
            let Queued { fact, pin } = head.remove();
            let fresh = self
                .taken
                .entry(fact.instrument.clone())
                .or_default()
                .insert((fact.occurred_at_ns, fact.revision));
            if fresh {
                self.last = Some(pin);
                return Ok(Some(RuntimeInput::Fact { fact }));
            }
        }
    }

    /// What the tail follows — never the bytes of one generation, which move
    /// every few seconds: the market's `S1` partitions, the route and the
    /// provider, under the row clock. Two tails of one description are one
    /// source to the runner.
    fn provenance(&self) -> SourceProvenance {
        SourceProvenance {
            kind: LAKE_TAIL,
            dataset: self.dataset.to_string(),
            partition: format!("market={}/tf={}", self.market.code(), self.timeframe.code()),
            generation: 0,
            schema_version: BARS_V2.to_string(),
            committed_at_ns: 0,
            ingest_clock: IngestClock::Row,
            route: self.route.clone(),
            provider: self.provider.clone(),
            rows: 0,
            quarantined: Vec::new(),
            universe: None,
        }
    }
}
