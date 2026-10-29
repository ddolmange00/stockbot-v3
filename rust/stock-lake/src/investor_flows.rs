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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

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

/// The session of a row's `session_date` (days since `epoch`); `None` = not a date (the row is
/// skipped).
fn session_at(epoch: NaiveDate, session_date: i32) -> Option<NaiveDate> {
    u64::try_from(session_date)
        .ok()
        .and_then(|days| epoch.checked_add_days(chrono::Days::new(days)))
}

/// When `mode` holds a row knowable (module doc, "Point in time"), and whether it placed a
/// `BACKFILL` row at its settlement.
fn knowable_at(
    mode: FlowReadMode,
    acquisition: &str,
    occurred_at_ns: i64,
    ingested_at_ns: i64,
) -> (i64, bool) {
    let placed = mode == FlowReadMode::Research && acquisition == "BACKFILL";
    let knowable_ns = if placed {
        occurred_at_ns.saturating_add(INVESTOR_FLOW_SETTLEMENT_NS)
    } else {
        ingested_at_ns.saturating_add(INVESTOR_FLOW_ADMISSION_DELAY_NS)
    };
    (knowable_ns, placed)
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
                let Some(session) = session_at(epoch, row.session_date) else {
                    return Ok(());
                };
                let (knowable_ns, placed) = knowable_at(
                    mode,
                    row.acquisition,
                    row.occurred_at_ns,
                    row.ingested_at_ns,
                );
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
    Ok(assemble(
        sessions, tickers, &covering, &attested, held, read,
    ))
}

/// The window of `sessions` from what its partitions held at the cutoff (module doc, "A session
/// with no row"): `covering` = per session the acquisitions that cover it, `attested` =
/// `(partition, ticker)` → the acquisitions with a row of the ticker in the partition, `held` =
/// ticker → its rows of the asked sessions (partitions ascending, each in batch order), `read` =
/// the partitions read. Shared by [`read_window`] and [`FlowCache::window`].
fn assemble(
    sessions: &[NaiveDate],
    tickers: Option<&[&str]>,
    covering: &[HashSet<&str>],
    attested: &HashMap<(String, String), HashSet<String>>,
    mut held: HashMap<String, Vec<Held>>,
    read: Vec<(String, u64)>,
) -> FlowWindow {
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
    FlowWindow {
        sessions: sessions.to_vec(),
        covered,
        cells,
        partitions: read,
        backfill_placed: any_placed,
    }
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
    recent_with(root, ticker, n, cutoff_ns, |days| {
        read_window(root, Some(&[ticker]), days, cutoff_ns, mode)
    })
}

/// [`read_recent`] with `read` reading the window of the days it is handed (`ticker` at
/// `cutoff_ns`) — [`read_window`], or [`FlowCache::window`] for the desk.
fn recent_with(
    root: &Path,
    ticker: &str,
    n: usize,
    cutoff_ns: i64,
    mut read: impl FnMut(&[NaiveDate]) -> Result<FlowWindow, String>,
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
        let window = read(&days)?;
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

// ── the cached read of a host that asks again and again ─────────────────────

/// Fields of a row's groups: the five of each of [`INVESTOR_FLOW_GROUPS`].
const GROUP_FIELDS: usize = 5 * INVESTOR_FLOW_GROUPS.len();

/// The fields of `group`, in declaration order.
fn group_fields(group: &FlowGroup) -> [Option<i64>; 5] {
    [
        group.buy_qty,
        group.sell_qty,
        group.buy_value,
        group.sell_value,
        group.net_value,
    ]
}

/// Appends `value` as an LEB128 varint.
fn put_varint(mut value: u128, out: &mut Vec<u8>) {
    while value >= 0x80 {
        out.push((value & 0x7f) as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// The LEB128 varint at `bytes[*at..]`; `*at` moves past it.
fn take_varint(bytes: &[u8], at: &mut usize) -> u128 {
    let mut value = 0u128;
    let mut shift = 0;
    loop {
        let byte = bytes[*at];
        *at += 1;
        value |= u128::from(byte & 0x7f) << shift;
        if byte < 0x80 {
            return value;
        }
        shift += 7;
    }
}

/// Appends `groups`: the mask of absent fields, then each present field zigzag-encoded, varints
/// both — every value kept exactly, ~150 bytes a row of the 2026-10 month against 600 as `i64`s.
fn pack_groups(groups: &[FlowGroup; 15], out: &mut Vec<u8>) {
    let fields = groups.iter().flat_map(group_fields);
    let absent = fields
        .clone()
        .enumerate()
        .filter(|(_, f)| f.is_none())
        .fold(0u128, |mask, (i, _)| mask | (1u128 << i));
    put_varint(absent, out);
    for value in fields.flatten() {
        let zigzag = ((value as u64) << 1) ^ ((value >> 63) as u64);
        put_varint(u128::from(zigzag), out);
    }
}

/// The groups [`pack_groups`] appended at `bytes[at..]`.
fn unpack_groups(bytes: &[u8], mut at: usize) -> [FlowGroup; 15] {
    let absent = take_varint(bytes, &mut at);
    let mut fields = [None; GROUP_FIELDS];
    for (i, field) in fields.iter_mut().enumerate() {
        if absent & (1u128 << i) == 0 {
            let zigzag = take_varint(bytes, &mut at) as u64;
            *field = Some(((zigzag >> 1) as i64) ^ -((zigzag & 1) as i64));
        }
    }
    let mut groups = [FlowGroup::default(); 15];
    for (group, f) in groups.iter_mut().zip(fields.chunks_exact(5)) {
        *group = FlowGroup {
            buy_qty: f[0],
            sell_qty: f[1],
            buy_value: f[2],
            sell_value: f[3],
            net_value: f[4],
        };
    }
    groups
}

/// One row of a [`MonthIndex`].
struct MonthRow {
    session: NaiveDate,
    revision: u32,
    /// `ingested_at_ns` plus the admission delay ([`FlowReadMode::Live`]).
    knowable_ns: i64,
    /// Into [`MonthIndex::acquisitions`].
    acquisition: usize,
    /// Where its groups start in [`MonthIndex::packed`].
    packed_at: usize,
    /// Where its `flow_id` starts in [`MonthIndex::flow_ids`] (it ends where the next row's does).
    flow_id_at: usize,
}

/// One committed month generation of `investor_flows` as a [`FlowReadMode::Live`] read sees it,
/// indexed for any ticker at any cutoff ([`FlowCache`]): every row with a session, in batch
/// order, and per session and acquisition the earliest instant each ticker had a row of it.
struct MonthIndex {
    generation: u64,
    rows: Vec<MonthRow>,
    /// The rows' groups ([`pack_groups`]).
    packed: Vec<u8>,
    /// The rows' `flow_id`s, end to end.
    flow_ids: String,
    acquisitions: Vec<Box<str>>,
    /// Ticker → its id (into `ticker_names` and `ticker_rows`).
    tickers: HashMap<Box<str>, usize>,
    ticker_names: Vec<Box<str>>,
    /// Per ticker id: its rows, in batch order.
    ticker_rows: Vec<Vec<usize>>,
    /// Session → who has a row of it.
    coverage: HashMap<NaiveDate, SessionCoverage>,
}

/// One session in a [`MonthIndex`]: per acquisition, `(earliest knowable, ticker id)` of every
/// ticker with a row of the session from it, ascending — the tickers covering it at a cutoff are
/// those at or before.
type SessionCoverage = Vec<(usize, Vec<(i64, usize)>)>;

impl MonthIndex {
    /// Reads `partition` at its `CURRENT` generation `current` whole (each file SHA-256 verified,
    /// every row validated) and indexes it. `Err` = what [`read_window`] says of the partition,
    /// without its `dataset/partition: ` prefix.
    fn read(root: &Path, partition: &str, current: u64) -> Result<Self, String> {
        let outcome = read_partition(root, INVESTOR_FLOWS_DATASET, partition, Verify::Sha256)
            .map_err(|e| e.to_string())?;
        if let Some(first) = outcome.quarantined.first() {
            return Err(format!(
                "{} quarantined file(s) in generation {} — {} ({})",
                outcome.quarantined.len(),
                outcome.generation,
                first.path,
                first.reason
            ));
        }
        if outcome.generation != current {
            return Err(format!(
                "CURRENT moved from {current} to {} while read",
                outcome.generation
            ));
        }
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).ok_or("the epoch")?;
        let mut index = MonthIndex {
            generation: outcome.generation,
            rows: Vec::with_capacity(outcome.num_rows()),
            packed: Vec::new(),
            flow_ids: String::new(),
            acquisitions: Vec::new(),
            tickers: HashMap::new(),
            ticker_names: Vec::new(),
            ticker_rows: Vec::new(),
            coverage: HashMap::new(),
        };
        // (session, acquisition, ticker) → its earliest knowable row.
        let mut earliest: HashMap<(NaiveDate, usize, usize), i64> = HashMap::new();
        for batch in &outcome.batches {
            visit_investor_flow_rows(batch, |row| {
                let Some(session) = session_at(epoch, row.session_date) else {
                    return Ok(());
                };
                let (knowable_ns, _) = knowable_at(
                    FlowReadMode::Live,
                    row.acquisition,
                    row.occurred_at_ns,
                    row.ingested_at_ns,
                );
                let acquisition = match index
                    .acquisitions
                    .iter()
                    .position(|a| **a == *row.acquisition)
                {
                    Some(at) => at,
                    None => {
                        index.acquisitions.push(row.acquisition.into());
                        index.acquisitions.len() - 1
                    }
                };
                let ticker = match index.tickers.get(row.instrument_id) {
                    Some(id) => *id,
                    None => {
                        let id = index.ticker_names.len();
                        index.tickers.insert(row.instrument_id.into(), id);
                        index.ticker_names.push(row.instrument_id.into());
                        index.ticker_rows.push(Vec::new());
                        id
                    }
                };
                earliest
                    .entry((session, acquisition, ticker))
                    .and_modify(|k| *k = (*k).min(knowable_ns))
                    .or_insert(knowable_ns);
                index.ticker_rows[ticker].push(index.rows.len());
                index.rows.push(MonthRow {
                    session,
                    revision: row.revision,
                    knowable_ns,
                    acquisition,
                    packed_at: index.packed.len(),
                    flow_id_at: index.flow_ids.len(),
                });
                pack_groups(&row.groups, &mut index.packed);
                index.flow_ids.push_str(row.flow_id);
                Ok(())
            })
            .map_err(|e| e.to_string())?;
        }
        for ((session, acquisition, ticker), knowable_ns) in earliest {
            let by = index.coverage.entry(session).or_default();
            match by.iter_mut().find(|(a, _)| *a == acquisition) {
                Some((_, list)) => list.push((knowable_ns, ticker)),
                None => by.push((acquisition, vec![(knowable_ns, ticker)])),
            }
        }
        for list in index.coverage.values_mut().flatten() {
            list.1.sort_unstable();
            list.1.shrink_to_fit();
        }
        index.rows.shrink_to_fit();
        index.packed.shrink_to_fit();
        index.flow_ids.shrink_to_fit();
        index.ticker_rows.iter_mut().for_each(Vec::shrink_to_fit);
        Ok(index)
    }

    /// The `flow_id` of row `at`.
    fn flow_id_of(&self, at: usize) -> &str {
        let end = self
            .rows
            .get(at + 1)
            .map_or(self.flow_ids.len(), |r| r.flow_id_at);
        &self.flow_ids[self.rows[at].flow_id_at..end]
    }
}

/// The acquisitions covering `session` at `cutoff_ns` over the months read, as [`read_window`]
/// counts them: the distinct tickers with a row of the session from it knowable by then.
fn covering_at(
    months: &[(String, Arc<MonthIndex>)],
    session: NaiveDate,
    cutoff_ns: i64,
) -> HashSet<&str> {
    let carrying: Vec<(&MonthIndex, &SessionCoverage)> = months
        .iter()
        .filter_map(|(_, m)| m.coverage.get(&session).map(|by| (&**m, by)))
        .collect();
    if let &[(month, by)] = carrying.as_slice() {
        // One month holds the session: each ticker is in it once, a count.
        return by
            .iter()
            .filter(|(_, earliest)| {
                earliest.partition_point(|(k, _)| *k <= cutoff_ns) >= MIN_COVERED_TICKERS
            })
            .map(|(a, _)| &*month.acquisitions[*a])
            .collect();
    }
    // The session's rows straddle months: a ticker in two counts once.
    let mut seen: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (month, by) in carrying {
        for (a, earliest) in by {
            seen.entry(&*month.acquisitions[*a]).or_default().extend(
                earliest
                    .iter()
                    .take_while(|(k, _)| *k <= cutoff_ns)
                    .map(|(_, t)| &*month.ticker_names[*t]),
            );
        }
    }
    seen.into_iter()
        .filter(|(_, t)| t.len() >= MIN_COVERED_TICKERS)
        .map(|(a, _)| a)
        .collect()
}

/// A month generation's place in a [`FlowCache`]: empty until its first reader indexed it.
type MonthCell = Arc<Mutex<Option<Arc<MonthIndex>>>>;

/// [`read_window`] and [`read_recent`] ([`FlowReadMode::Live`], named tickers) for a host that
/// asks window after window: each committed month generation is read and indexed once, and
/// every later window — any ticker, any cutoff — is answered from the index with the answer
/// the scan gives (`tests/golden_investor_flow_reader.rs`). A committed generation never
/// changes; a `CURRENT` naming another is read anew, a retired partition is refused every time.
///
/// 2026-10-29, the desk: a KR instrument page's head and each of its section requests scanned
/// two, then three, then four whole-market months as `read_recent` widened to 60 sessions
/// (~560k rows validated a request) — 1.1–1.4 s a request warm, 4.2 s cold, 9.7–10.3 s under
/// a page's parallel sections. On a lake of that scale (Mac, release) a warm window took
/// 175 ms by the scan and 0.3–0.4 ms here; a month's first read costs what the scan's does.
///
/// Holds at most `capacity` month generations, least recently asked dropped first (and a
/// month's older generation once a newer one is read); a month of ~82k rows indexes in about
/// 20 MB (2026-10's groups pack to ~150 bytes a row). Concurrent first readers of a generation
/// wait for one read; no lock is held across a read of another generation.
pub struct FlowCache {
    capacity: usize,
    /// `(partition directory, generation)` and its cell, least recently asked first.
    slots: Mutex<Vec<((PathBuf, u64), MonthCell)>>,
    /// Partition reads begun.
    reads: AtomicUsize,
}

impl FlowCache {
    /// A cache of at most `capacity` month generations.
    pub const fn new(capacity: usize) -> Self {
        Self {
            capacity,
            slots: Mutex::new(Vec::new()),
            reads: AtomicUsize::new(0),
        }
    }

    /// The partition reads this cache began.
    pub fn partition_reads(&self) -> usize {
        self.reads.load(Ordering::Relaxed)
    }

    /// [`read_window`] of `tickers` at `cutoff_ns`, [`FlowReadMode::Live`].
    pub fn window(
        &self,
        root: &Path,
        tickers: &[&str],
        sessions: &[NaiveDate],
        cutoff_ns: i64,
    ) -> Result<FlowWindow, String> {
        if sessions.windows(2).any(|w| w[0] >= w[1]) {
            return Err("sessions must be strictly ascending".to_owned());
        }
        let wanted: HashSet<NaiveDate> = sessions.iter().copied().collect();
        let only: HashSet<&str> = tickers.iter().copied().collect();
        let partitions: BTreeSet<String> = sessions.iter().map(|s| partition_of(*s)).collect();
        let mut months: Vec<(String, Arc<MonthIndex>)> = Vec::new();
        for partition in partitions {
            let what = |error: String| format!("{INVESTOR_FLOWS_DATASET}/{partition}: {error}");
            let dir = layout::partition_dir(root, INVESTOR_FLOWS_DATASET, &partition)
                .map_err(|e| what(e.to_string()))?;
            let Some(current) = layout::read_current(&dir).map_err(|e| what(e.to_string()))? else {
                continue;
            };
            // A retired partition is refused whether or not its generation is held.
            crate::retire::refuse_if_retired(&dir).map_err(|e| what(e.to_string()))?;
            let month = self.month(root, &partition, &dir, current).map_err(what)?;
            months.push((partition, month));
        }
        let read: Vec<(String, u64)> = months
            .iter()
            .map(|(p, m)| (p.clone(), m.generation))
            .collect();
        let covering: Vec<HashSet<&str>> = sessions
            .iter()
            .map(|s| covering_at(&months, *s, cutoff_ns))
            .collect();
        let mut attested: HashMap<(String, String), HashSet<String>> = HashMap::new();
        let mut held: HashMap<String, Vec<Held>> = HashMap::new();
        for (partition, month) in &months {
            for ticker in &only {
                let Some(&id) = month.tickers.get(*ticker) else {
                    continue;
                };
                for &at in &month.ticker_rows[id] {
                    let row = &month.rows[at];
                    if row.knowable_ns > cutoff_ns {
                        continue;
                    }
                    let acquisition = &month.acquisitions[row.acquisition];
                    attested
                        .entry((partition.clone(), (*ticker).to_owned()))
                        .or_default()
                        .insert(acquisition.to_string());
                    if !wanted.contains(&row.session) {
                        continue;
                    }
                    held.entry((*ticker).to_owned()).or_default().push(Held {
                        session: row.session,
                        revision: row.revision,
                        flow: FlowSession {
                            groups: unpack_groups(&month.packed, row.packed_at),
                            revision: row.revision,
                            acquisition: acquisition.to_string(),
                            flow_id: month.flow_id_of(at).to_owned(),
                            knowable_ns: row.knowable_ns,
                            backfill_placed: false,
                            generation: month.generation,
                        },
                    });
                }
            }
        }
        Ok(assemble(
            sessions,
            Some(tickers),
            &covering,
            &attested,
            held,
            read,
        ))
    }

    /// [`read_recent`] of `ticker` at `cutoff_ns`, [`FlowReadMode::Live`].
    pub fn recent(
        &self,
        root: &Path,
        ticker: &str,
        n: usize,
        cutoff_ns: i64,
    ) -> Result<FlowWindow, String> {
        recent_with(root, ticker, n, cutoff_ns, |days| {
            self.window(root, &[ticker], days, cutoff_ns)
        })
    }

    /// The index of `partition` (directory `dir`) at generation `current`: held, or read now —
    /// once, however many ask together. A failed read is not held (the next asker reads again).
    fn month(
        &self,
        root: &Path,
        partition: &str,
        dir: &Path,
        current: u64,
    ) -> Result<Arc<MonthIndex>, String> {
        let key = (dir.to_path_buf(), current);
        let cell = {
            let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
            match slots.iter().position(|(held, _)| *held == key) {
                Some(at) => {
                    let slot = slots.remove(at);
                    let cell = Arc::clone(&slot.1);
                    slots.push(slot);
                    cell
                }
                None => {
                    slots.retain(|((held, generation), _)| *held != key.0 || *generation > current);
                    let cell = MonthCell::default();
                    slots.push((key, Arc::clone(&cell)));
                    let over = slots.len().saturating_sub(self.capacity);
                    slots.drain(..over);
                    cell
                }
            }
        };
        let mut kept = cell.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = kept.as_ref() {
            return Ok(Arc::clone(index));
        }
        self.reads.fetch_add(1, Ordering::Relaxed);
        let index = Arc::new(MonthIndex::read(root, partition, current)?);
        *kept = Some(Arc::clone(&index));
        Ok(index)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_groups_read_back_exactly() {
        let values = [i64::MIN, i64::MAX, 0, -1, 1, 63, 64, -65, 1_000_000_000_000];
        let mut groups = [FlowGroup::default(); 15];
        for (i, group) in groups.iter_mut().enumerate() {
            // Index `values.len()` = absent: every value and the blank turn up across the fields.
            let field = |k: usize| values.get((i * 5 + k) % (values.len() + 1)).copied();
            *group = FlowGroup {
                buy_qty: field(0),
                sell_qty: field(1),
                buy_value: field(2),
                sell_value: field(3),
                net_value: field(4),
            };
        }
        // Rows follow one another in one buffer.
        let mut packed = vec![0xff];
        pack_groups(&groups, &mut packed);
        let blank_at = packed.len();
        pack_groups(&[FlowGroup::default(); 15], &mut packed);
        assert_eq!(unpack_groups(&packed, 1), groups);
        assert_eq!(unpack_groups(&packed, blank_at), [FlowGroup::default(); 15]);
        // All 75 absent: the mask alone, eleven 7-bit bytes.
        assert_eq!(packed.len(), blank_at + 11);
    }
}
