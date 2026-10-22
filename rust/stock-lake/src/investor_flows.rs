//! The point-in-time reader of `investor_flows.v1`
//! (`stock_domain::canonical::INVESTOR_FLOWS_DATASET`, `plan/DAT.md` DAT-29):
//! a window of KR sessions by investor type for the tickers a consumer asks,
//! read from the month partitions the window spans — never a year held whole
//! (a KR year is ~675k wide rows).
//!
//! # Point in time
//!
//! A row is read at a knowledge instant (`cutoff_ns`) when it was knowable by
//! then, and of a session's revisions the highest so knowable:
//!
//! * [`FlowReadMode::Live`] — every row from its `ingested_at_ns` plus
//!   [`INVESTOR_FLOW_ADMISSION_DELAY_NS`] (the `daily_values` grace): what a
//!   live host or a replay of the instant held. A `BACKFILL` row is knowable
//!   from when it was imported, never from its session.
//! * [`FlowReadMode::Research`] — a `BACKFILL` row (fetched years later) is
//!   placed at its session's settlement, `occurred_at_ns` plus
//!   [`INVESTOR_FLOW_SETTLEMENT_NS`]; a `DAILY` row as in `Live`. Every
//!   session read so carries `backfill_placed` — a result built on it says so.
//!   Never the mode of a runner path.
//!
//! # A session with no row
//!
//! The dataset writes no row for a ticker that did not trade (a suspension,
//! before listing, after delisting) — but also none for a ticker its collector
//! never asked: the `BACKFILL` asked a fixed list of commons, the `DAILY` job
//! asks each session's traded board (preferreds and funds too). So a missing
//! row means "did not trade" only where the acquisition that wrote the session
//! also tracked the ticker.
//!
//! Per acquisition: a session the window asks is **covered** by it when at
//! least [`MIN_COVERED_TICKERS`] tickers have a row of it from that
//! acquisition knowable at the cutoff (the board rule `scan_setups` uses); a
//! ticker is **attested** by it in a month partition when it has a row from
//! that acquisition in the partition knowable at the cutoff (any session of
//! the month). A ticker without a row of a session is [`FlowCell::NoTrade`]
//! when some acquisition both covers the session and attests the ticker in
//! the session's partition; otherwise [`FlowCell::Unknown`] — not ingested
//! yet, or never asked, never 0. (A preferred missing from the commons
//! backfill is `Unknown` on the backfill's sessions even after the daily job
//! wrote it later in the same month.)

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::{Datelike, NaiveDate};
use stock_domain::canonical::{
    FlowGroup, INVESTOR_FLOW_GROUPS, INVESTOR_FLOWS_DATASET, visit_investor_flow_rows,
};
use stock_domain::lake::canonical_partition_segment;

use crate::layout;
use crate::reader::{ReadOutcome, Verify, read_partition};

/// Generations kept by [`generation_read`] (a live window reads two or three months).
const KEPT_GENERATIONS: usize = 4;

/// A month generation read whole, by `(partition directory, generation)`, oldest kept first.
type KeptReads = std::sync::Mutex<Vec<((PathBuf, u64), std::sync::Arc<ReadOutcome>)>>;

/// The verified read of `partition` at its `CURRENT` generation `current` (dir `dir`): a
/// [`FlowReadMode::Live`] read keeps the newest [`KEPT_GENERATIONS`] generations it read whole
/// and answers them again while `CURRENT` names them — a committed generation never changes, and
/// the desk read and SHA-256 verified the same two or three months on every KR instrument request
/// (2026-10-22: `extras_with_scores` 1.4–4.5 s a request). A research read is not kept.
fn generation_read(
    root: &Path,
    partition: &str,
    dir: &Path,
    current: u64,
    mode: FlowReadMode,
) -> Result<std::sync::Arc<ReadOutcome>, crate::error::LakeError> {
    static KEPT: std::sync::OnceLock<KeptReads> = std::sync::OnceLock::new();
    let kept = KEPT.get_or_init(|| std::sync::Mutex::new(Vec::new()));
    let key = (dir.to_path_buf(), current);
    // A retired partition is refused whether or not its generation is kept.
    crate::retire::refuse_if_retired(dir)?;
    if mode == FlowReadMode::Live
        && let Some((_, held)) = kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .find(|(held, _)| *held == key)
    {
        return Ok(std::sync::Arc::clone(held));
    }
    let outcome = std::sync::Arc::new(read_partition(
        root,
        INVESTOR_FLOWS_DATASET,
        partition,
        Verify::Sha256,
    )?);
    if mode == FlowReadMode::Live && outcome.quarantined.is_empty() && outcome.generation == current
    {
        let mut kept = kept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.retain(|(held, _)| held.0 != key.0);
        kept.push((key, std::sync::Arc::clone(&outcome)));
        let over = kept.len().saturating_sub(KEPT_GENERATIONS);
        kept.drain(..over);
    }
    Ok(outcome)
}

/// A `LIVE` row is knowable from `ingested_at_ns` plus this (`daily_values`'
/// grace, fifteen minutes).
pub const INVESTOR_FLOW_ADMISSION_DELAY_NS: i64 = 15 * 60 * 1_000_000_000;
/// A `RESEARCH` read places a `BACKFILL` row at its session's close plus this:
/// the KRX by-investor figures settle 150 minutes after the close
/// (`scripts/ops/ingest_investor_flows.py --settle-minutes`).
pub const INVESTOR_FLOW_SETTLEMENT_NS: i64 = 150 * 60 * 1_000_000_000;
/// Tickers a session needs rows of to be covered (module doc, "A session
/// with no row").
pub const MIN_COVERED_TICKERS: usize = 100;

/// How rows become knowable (module doc, "Point in time").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowReadMode {
    /// Every row from `ingested_at_ns` plus the admission delay: a host or a replay.
    Live,
    /// A `BACKFILL` row placed at its session's settlement: research only.
    Research,
}

/// One ticker's session as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowCell {
    /// The row knowable at the cutoff.
    Flow(Box<FlowSession>),
    /// An acquisition that covers the session tracked this ticker in the
    /// session's month and wrote no row of it: it did not trade.
    NoTrade,
    /// Not ingested yet at the cutoff, or no acquisition covering the session
    /// tracked this ticker (module doc, "A session with no row").
    Unknown,
}

/// A row as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowSession {
    /// The groups, in [`INVESTOR_FLOW_GROUPS`] order.
    pub groups: [FlowGroup; 15],
    /// The row's revision (0 = first observed).
    pub revision: u32,
    /// `DAILY` · `BACKFILL`.
    pub acquisition: String,
    /// The row's key (`kis:KR:<ticker>:<session>:<revision>`).
    pub flow_id: String,
    /// When this read held it knowable.
    pub knowable_ns: i64,
    /// A `RESEARCH` read placed this `BACKFILL` row at its settlement.
    pub backfill_placed: bool,
    /// The generation of the partition it was read from.
    pub generation: u64,
}

impl FlowSession {
    /// The group named `name` (one of [`INVESTOR_FLOW_GROUPS`]).
    pub fn group(&self, name: &str) -> Option<&FlowGroup> {
        INVESTOR_FLOW_GROUPS
            .iter()
            .position(|g| *g == name)
            .map(|i| &self.groups[i])
    }
}

/// The window read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowWindow {
    /// The sessions asked, ascending.
    pub sessions: Vec<NaiveDate>,
    /// Per session: covered at the cutoff by some acquisition.
    pub covered: Vec<bool>,
    /// Ticker → one cell per session.
    pub cells: BTreeMap<String, Vec<FlowCell>>,
    /// The partitions read, with their generations.
    pub partitions: Vec<(String, u64)>,
    /// Any cell is a `RESEARCH`-placed backfill row.
    pub backfill_placed: bool,
}

impl FlowWindow {
    /// The newest covered session, if any.
    pub fn complete_through(&self) -> Option<NaiveDate> {
        self.sessions
            .iter()
            .zip(&self.covered)
            .rev()
            .find(|(_, c)| **c)
            .map(|(d, _)| *d)
    }
}

/// `market=KR/period=<YYYY-MM>` of `session`.
fn partition_of(session: NaiveDate) -> String {
    canonical_partition_segment(
        "KR",
        &format!("{:04}-{:02}", session.year(), session.month()),
    )
}

/// One row read (before the window picks a revision).
struct Held {
    session: NaiveDate,
    revision: u32,
    flow: FlowSession,
}

/// Reads the `sessions` (ascending, market-local) of `tickers` (`None` = every
/// ticker of the read partitions) at `cutoff_ns` from the canonical lake
/// `root` (module doc). `Err` names what could not be read.
pub fn read_window(
    root: &Path,
    tickers: Option<&[&str]>,
    sessions: &[NaiveDate],
    cutoff_ns: i64,
    mode: FlowReadMode,
) -> Result<FlowWindow, String> {
    if sessions.windows(2).any(|w| w[0] >= w[1]) {
        return Err("sessions must be strictly ascending".to_owned());
    }
    let wanted: HashSet<NaiveDate> = sessions.iter().copied().collect();
    let only: Option<HashSet<&str>> = tickers.map(|t| t.iter().copied().collect());
    let partitions: BTreeSet<String> = sessions.iter().map(|s| partition_of(*s)).collect();
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
    let mut read = Vec::new();
    // Ticker → session → revisions knowable at the cutoff.
    let mut held: HashMap<String, Vec<Held>> = HashMap::new();
    // Session → acquisition → tickers with a row knowable at the cutoff (coverage).
    let mut seen: HashMap<NaiveDate, HashMap<String, HashSet<String>>> = HashMap::new();
    // (partition, ticker) → acquisitions with a row of the ticker in it knowable
    // at the cutoff, any session of the month (attestation).
    let mut attested: HashMap<(String, String), HashSet<String>> = HashMap::new();
    for partition in &partitions {
        let what = |error: String| format!("{INVESTOR_FLOWS_DATASET}/{partition}: {error}");
        let dir = layout::partition_dir(root, INVESTOR_FLOWS_DATASET, partition)
            .map_err(|e| what(e.to_string()))?;
        let Some(current) = layout::read_current(&dir).map_err(|e| what(e.to_string()))? else {
            continue;
        };
        let outcome = generation_read(root, partition, &dir, current, mode)
            .map_err(|e| what(e.to_string()))?;
        if let Some(first) = outcome.quarantined.first() {
            return Err(what(format!(
                "{} quarantined file(s) in generation {} — {} ({})",
                outcome.quarantined.len(),
                outcome.generation,
                first.path,
                first.reason
            )));
        }
        if outcome.generation != current {
            return Err(what(format!(
                "CURRENT moved from {current} to {} while read",
                outcome.generation
            )));
        }
        read.push((partition.clone(), outcome.generation));
        for batch in &outcome.batches {
            visit_investor_flow_rows(batch, |row| {
                let Some(session) = u64::try_from(row.session_date)
                    .ok()
                    .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
                else {
                    return Ok(());
                };
                let placed = mode == FlowReadMode::Research && row.acquisition == "BACKFILL";
                let knowable_ns = if placed {
                    row.occurred_at_ns
                        .saturating_add(INVESTOR_FLOW_SETTLEMENT_NS)
                } else {
                    row.ingested_at_ns
                        .saturating_add(INVESTOR_FLOW_ADMISSION_DELAY_NS)
                };
                if knowable_ns > cutoff_ns {
                    return Ok(());
                }
                let asked = only.as_ref().is_none_or(|o| o.contains(row.instrument_id));
                if asked {
                    attested
                        .entry((partition.clone(), row.instrument_id.to_owned()))
                        .or_default()
                        .insert(row.acquisition.to_owned());
                }
                if !wanted.contains(&session) {
                    return Ok(());
                }
                seen.entry(session)
                    .or_default()
                    .entry(row.acquisition.to_owned())
                    .or_default()
                    .insert(row.instrument_id.to_owned());
                if !asked {
                    return Ok(());
                }
                held.entry(row.instrument_id.to_owned())
                    .or_default()
                    .push(Held {
                        session,
                        revision: row.revision,
                        flow: FlowSession {
                            groups: row.groups,
                            revision: row.revision,
                            acquisition: row.acquisition.to_owned(),
                            flow_id: row.flow_id.to_owned(),
                            knowable_ns,
                            backfill_placed: placed,
                            generation: outcome.generation,
                        },
                    });
                Ok(())
            })
            .map_err(|e| what(e.to_string()))?;
        }
    }
    // Per session: the acquisitions that cover it.
    let covering: Vec<HashSet<&str>> = sessions
        .iter()
        .map(|s| {
            seen.get(s)
                .map(|by| {
                    by.iter()
                        .filter(|(_, t)| t.len() >= MIN_COVERED_TICKERS)
                        .map(|(a, _)| a.as_str())
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();
    let covered: Vec<bool> = covering.iter().map(|c| !c.is_empty()).collect();
    let session_partitions: Vec<String> = sessions.iter().map(|s| partition_of(*s)).collect();
    let names: Vec<String> = match tickers {
        Some(list) => list.iter().map(|t| (*t).to_owned()).collect(),
        None => {
            let mut all: Vec<String> = held.keys().cloned().collect();
            all.sort();
            all
        }
    };
    let index: HashMap<NaiveDate, usize> =
        sessions.iter().enumerate().map(|(i, s)| (*s, i)).collect();
    let mut cells = BTreeMap::new();
    let mut any_placed = false;
    for name in names {
        let mut row: Vec<FlowCell> = covering
            .iter()
            .zip(&session_partitions)
            .map(|(by, partition)| {
                let tracked = attested
                    .get(&(partition.clone(), name.clone()))
                    .is_some_and(|a| by.iter().any(|c| a.contains(*c)));
                if tracked {
                    FlowCell::NoTrade
                } else {
                    FlowCell::Unknown
                }
            })
            .collect();
        let mut best: HashMap<NaiveDate, (u32, FlowSession)> = HashMap::new();
        for h in held.remove(&name).unwrap_or_default() {
            if best.get(&h.session).is_none_or(|(r, _)| h.revision > *r) {
                best.insert(h.session, (h.revision, h.flow));
            }
        }
        for (session, (_, flow)) in best {
            any_placed |= flow.backfill_placed;
            row[index[&session]] = FlowCell::Flow(Box::new(flow));
        }
        cells.insert(name, row);
    }
    Ok(FlowWindow {
        sessions: sessions.to_vec(),
        covered,
        cells,
        partitions: read,
        backfill_placed: any_placed,
    })
}

/// The newest `n` sessions covered at `cutoff_ns` (by any acquisition) of
/// `ticker`, oldest first — for a surface without a session calendar of its
/// own. Sessions come from the dataset: the month partitions on disk at or
/// before the cutoff's month (KST), newest first, until `n` covered sessions
/// are found. A session no acquisition covered (a holiday, or one not yet
/// ingested) is simply not a session here; [`FlowWindow::complete_through`]
/// says how far the dataset reached. `Ok` with no sessions when nothing is
/// covered.
pub fn read_recent(
    root: &Path,
    ticker: &str,
    n: usize,
    cutoff_ns: i64,
    mode: FlowReadMode,
) -> Result<FlowWindow, String> {
    let empty = || FlowWindow {
        sessions: Vec::new(),
        covered: Vec::new(),
        cells: BTreeMap::from([(ticker.to_owned(), Vec::new())]),
        partitions: Vec::new(),
        backfill_placed: false,
    };
    let market = root.join(INVESTOR_FLOWS_DATASET).join("market=KR");
    let cutoff_month = chrono::DateTime::from_timestamp_nanos(cutoff_ns)
        .with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).ok_or("KST")?)
        .date_naive()
        .with_day(1)
        .ok_or("month start")?;
    let mut months: Vec<NaiveDate> = match std::fs::read_dir(&market) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                let ym = name.strip_prefix("period=")?;
                NaiveDate::parse_from_str(&format!("{ym}-01"), "%Y-%m-%d").ok()
            })
            .filter(|m| *m <= cutoff_month)
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(empty()),
        Err(e) => return Err(format!("{}: {e}", market.display())),
    };
    months.sort_unstable_by(|a, b| b.cmp(a));
    // Two months hold ~40 sessions; widen one month at a time while short.
    let mut take = 2.min(months.len());
    loop {
        if take == 0 {
            return Ok(empty());
        }
        let mut days: Vec<NaiveDate> = Vec::new();
        for month in months[..take].iter().rev() {
            let mut day = *month;
            while day.month() == month.month() {
                days.push(day);
                day = day.succ_opt().ok_or("calendar end")?;
            }
        }
        let window = read_window(root, Some(&[ticker]), &days, cutoff_ns, mode)?;
        let covered = window.covered.iter().filter(|c| **c).count();
        if covered >= n || take == months.len() {
            let keep: Vec<usize> = window
                .covered
                .iter()
                .enumerate()
                .filter(|(_, c)| **c)
                .map(|(i, _)| i)
                .collect();
            let keep = &keep[keep.len().saturating_sub(n)..];
            let mut cells = window.cells;
            for row in cells.values_mut() {
                let old = std::mem::take(row);
                *row = keep.iter().map(|i| old[*i].clone()).collect();
            }
            let backfill_placed = cells
                .values()
                .flatten()
                .any(|c| matches!(c, FlowCell::Flow(f) if f.backfill_placed));
            return Ok(FlowWindow {
                sessions: keep.iter().map(|i| window.sessions[*i]).collect(),
                covered: vec![true; keep.len()],
                cells,
                partitions: window.partitions,
                backfill_placed,
            });
        }
        take += 1;
    }
}

/// The canonical lake root a host reads from, kept for symmetry with
/// `daily_values` callers that hold a path.
#[derive(Clone, Debug, Default)]
pub struct InvestorFlowLake {
    /// The canonical lake root; `None` = no lake (every session `Unknown`).
    pub root: Option<PathBuf>,
}

impl InvestorFlowLake {
    /// [`read_window`] on this lake; `None` root reads nothing (every session
    /// `Unknown`).
    pub fn window(
        &self,
        tickers: Option<&[&str]>,
        sessions: &[NaiveDate],
        cutoff_ns: i64,
        mode: FlowReadMode,
    ) -> Result<FlowWindow, String> {
        match &self.root {
            Some(root) => read_window(root, tickers, sessions, cutoff_ns, mode),
            None => Ok(FlowWindow {
                sessions: sessions.to_vec(),
                covered: vec![false; sessions.len()],
                cells: tickers
                    .unwrap_or_default()
                    .iter()
                    .map(|t| ((*t).to_owned(), vec![FlowCell::Unknown; sessions.len()]))
                    .collect(),
                partitions: Vec::new(),
                backfill_placed: false,
            }),
        }
    }
}
