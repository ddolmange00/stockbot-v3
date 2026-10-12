//! One `D1` bar per instrument and session — the read-side identity of a daily
//! bar (DAT-6 · DAT-13, lead decision 2026-10-04).
//!
//! A `bars` row is keyed `(instrument_id, ts_ns, revision)`, and a daily row's
//! `ts_ns` is its session's regular open. Two writers that disagree on the
//! open put **two labels on one session**: the migrated legacy history
//! labelled every KR session 09:00, while the KRX board backfill labels a
//! delayed-open session (the first session of a year, 10:00) at the calendar's
//! open — and its existence check, keyed on the label, did not see the
//! migrated row. The lake keeps both rows (rows are never rewritten); a reader
//! that took the label for the session read the day twice.
//!
//! The identity of a daily bar is therefore `(instrument_id, session date)` —
//! the market-local date of `ts_ns` (`stock_domain::canonical::local_day_of_instant`,
//! Asia/Seoul · America/New_York) — and every reader of a `D1` partition reads
//! it through [`normalize`] (or [`read_d1_partition`], which reads the lineage
//! only when a split session or a possible rule 7 gap is there to resolve, and
//! the generation's `MISSING` markers only when a chain mixes sources).
//!
//! # The rule ([`D1_SESSION_RULE`])
//!
//! A **chain** is the rows of one `(instrument_id, ts_ns)` — its revisions.
//! A chain is *visible* at the read instant when one of its rows is
//! (`pit_available_at_ns <= as_of`; every chain when no instant is given); its
//! value is its highest visible revision. Of a session with more than one
//! chain:
//!
//! 1. A chain not visible at the read instant is dropped (counted
//!    [`SessionReport::later_dropped`]): what the session was at that instant
//!    is decided by what was known then, never by a row received later.
//! 2. Each visible chain's source is classified by the partition's migration
//!    lineage (`crate::price_basis`): a raw print, migrated provider history,
//!    or unknown (the lineage could not be read).
//! 3. The candidates are the raw prints and the unknown chains; when there are
//!    none, the migrated chains. A migrated chain beside a candidate is dropped
//!    ([`SessionReport::migrated_dropped`]) — the exchange's own print of the
//!    session is canonical.
//! 4. Candidates that all hold the same value (`open` `high` `low` `close` as
//!    decimals, `volume`) are one fact seen twice: the one known first
//!    (lowest first `pit_available_at_ns`, then lowest `ts_ns`) is kept, the
//!    others dropped ([`SessionReport::agreeing_dropped`]).
//! 5. Candidates that disagree are **unknown**: no chain of the session is
//!    kept and the session is listed in [`SessionReport::unknown`]. No winner
//!    is picked between two prints of one session.
//!
//! 6. **No trade** (`d1-session.2026-10-07.1`, lead decision 2026-10-07): a
//!    kept chain whose value — its highest revision visible at the read
//!    instant — has `volume == 0` is a session nothing traded in. Zero shares
//!    traded make no price, so its prices (KIS fills a halted, delisting or
//!    simply untraded session with the previous close, O=H=L=C, volume 0 —
//!    12,045 such US rows on 2026-10-07) are not a bar: the whole chain leaves
//!    the view, and the session is listed in [`SessionReport::no_trade`] — a
//!    known session fact (the ingest's `bar-status:D1:<date>:NO_TRADE:<id>`
//!    marker read from the row), not a gap. A later revision that traded wins
//!    as usual (the value is the top visible revision). `volume` is
//!    non-nullable; an unknown volume is refused at ingest, never written as 0.
//!
//! 7. **A migrated session the raw backfill left missing**
//!    (`d1-session.2026-10-12.2`, C0 — SB-18(1), lead decision 2026-10-12):
//!    where a raw source corrected an instrument's migrated provider history in
//!    this partition — a chain whose top visible revision is a raw print over a
//!    visible migrated row (the Tiingo backfill's revision 1 over the yfinance
//!    row) — a session of that instrument whose one kept chain is migrated at
//!    its top visible revision, and which the partition's lineage states
//!    missing (`bar-status:D1:<date>:MISSING:<id>`: a writer's listed scope
//!    covered the session and held no row), is not a bar. The migrated row is
//!    on the provider's adjustment basis, which need not be the ledger's, so
//!    read between the lane's raw prints it can be a step of any size (the
//!    2026-10-12 desk check: 166 such steps in seven lanes). The chain leaves
//!    the view and the session is listed in [`SessionReport::superseded_gaps`]
//!    — unknown, never a guessed bar. A session the raw source re-observed at
//!    the migrated value carries no marker and stays; a lane no raw source
//!    corrected is untouched; a read before the correction was received reads
//!    the migrated history whole. Rule 7 runs before rule 6, so such a session
//!    is a gap, not a no-trade session.
//!
//! A session with one chain and a traded value is untouched unless rule 7
//! removes it, so a partition without split sessions, no-trade rows or mixed
//! chains reads exactly as it did — the same batches, not a copy. A kept chain keeps **all** its revisions: which
//! revision a reader takes (and when it was known) stays the reader's own
//! rule.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use arrow::array::{
    Array, BooleanArray, Int64Array, RecordBatch, StringArray, UInt8Array, UInt32Array,
};
use arrow::compute::filter_record_batch;
use stock_domain::canonical::{date32_from_iso, local_day_of_instant};
use stock_domain::market::MarketId;

use crate::error::LakeError;
use crate::price_basis::migration_lineage;
use crate::reader::{ReadOutcome, Verify, read_manifest_at, read_partition};

/// Name and version of the rule (module doc). A reader that records what it
/// read records this beside the generations.
pub const D1_SESSION_RULE: &str = "d1-session.2026-10-12.2";

/// A source classifier: what the lineage says about one `source_id`.
pub type Classify = Box<dyn Fn(&str) -> SourceBasis>;

/// The chains of one instrument-session: label (`ts_ns`) → row indices.
type Chains = BTreeMap<i64, Vec<usize>>;

/// What the migration lineage says about a chain's source.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum SourceBasis {
    /// An exchange print the ingest wrote (KRX board, KIS raw, Tiingo raw …).
    Raw,
    /// Provider history the legacy migration imported.
    Migrated,
    /// The lineage could not be read, so the source cannot be told.
    Unknown,
}

impl SourceBasis {
    /// From `MigrationLineage::is_migrated`'s answer.
    pub fn of(migrated: Option<bool>) -> SourceBasis {
        match migrated {
            Some(true) => SourceBasis::Migrated,
            Some(false) => SourceBasis::Raw,
            None => SourceBasis::Unknown,
        }
    }
}

/// The columns the rule reads from one `bars` row.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SessionRow<'a> {
    /// `instrument_id`.
    pub instrument_id: &'a str,
    /// `ts_ns` — the label.
    pub ts_ns: i64,
    /// `revision`.
    pub revision: u32,
    /// `pit_available_at_ns`.
    pub available_ns: i64,
    /// `source_id`.
    pub source_id: &'a str,
    /// `open` ticks.
    pub open: i64,
    /// `high` ticks.
    pub high: i64,
    /// `low` ticks.
    pub low: i64,
    /// `close` ticks.
    pub close: i64,
    /// `price_scale`.
    pub price_scale: u8,
    /// `volume`.
    pub volume: i64,
}

/// One chain of a session no row was kept for (rule 5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownSession {
    /// `instrument_id`.
    pub instrument_id: String,
    /// The session: days since 1970-01-01 in the market's zone.
    pub day: i64,
    /// `(ts_ns, source_id)` of every chain the session held, by label.
    pub labels: Vec<(i64, String)>,
    /// Why no chain was kept.
    pub reason: String,
}

/// A session nothing traded in — rule 6.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NoTradeSession {
    /// `instrument_id`.
    pub instrument_id: String,
    /// The session: days since 1970-01-01 in the market's zone.
    pub day: i64,
}

/// A session the raw backfill left missing in a lane it corrected — rule 7.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SupersededGap {
    /// `instrument_id`.
    pub instrument_id: String,
    /// The session: days since 1970-01-01 in the market's zone.
    pub day: i64,
}

/// A partition's `bar-status:D1:<YYYY-MM-DD>:MISSING:<instrument_id>` lineage
/// entries — the sessions a writer's listed scope covered and held no row for
/// (rule 7).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MissingSessions(HashSet<(String, i64)>);

impl MissingSessions {
    /// The `MISSING` markers among a manifest's `source_revisions` (every other
    /// entry is ignored).
    pub fn from_lineage(entries: &[String]) -> MissingSessions {
        let mut sessions = HashSet::new();
        for entry in entries {
            let mut parts = entry.splitn(5, ':');
            if let (Some("bar-status"), Some("D1"), Some(day), Some("MISSING"), Some(instrument)) = (
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
                parts.next(),
            ) && let Ok(day) = date32_from_iso(day)
            {
                sessions.insert((instrument.to_string(), i64::from(day)));
            }
        }
        MissingSessions(sessions)
    }

    /// Whether `instrument_id`'s session `day` (days since 1970-01-01) is
    /// stated missing.
    pub fn contains(&self, instrument_id: &str, day: i64) -> bool {
        self.0.contains(&(instrument_id.to_string(), day))
    }
}

/// What the rule did to one read. All zero / empty = no session had two labels
/// and none was a no-trade session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionReport {
    /// Instrument-sessions that held more than one chain.
    pub split_sessions: usize,
    /// Migrated chains dropped beside a raw (or unknown) candidate — rule 3.
    pub migrated_dropped: usize,
    /// Candidate chains dropped because the kept one holds the same value — rule 4.
    pub agreeing_dropped: usize,
    /// Chains of a split session not visible at the read instant — rule 1.
    pub later_dropped: usize,
    /// Sessions with no row kept — rule 5.
    pub unknown: Vec<UnknownSession>,
    /// Rows removed from the view (every revision of every dropped chain).
    pub rows_dropped: usize,
    /// Session day → instrument-sessions that were split on it.
    pub by_day: BTreeMap<i64, usize>,
    /// `"<dropped source> -> <kept source>"` → chains, for the migrated and agreeing drops.
    pub by_sources: BTreeMap<String, usize>,
    /// Sessions whose kept value traded nothing — rule 6 (known, not gaps).
    pub no_trade: Vec<NoTradeSession>,
    /// Rows removed by rule 6 (every revision of each no-trade chain).
    pub no_trade_rows: usize,
    /// Sessions of a corrected lane left with only a migrated row the lineage
    /// states missing — rule 7 (unknown, not bars).
    pub superseded_gaps: Vec<SupersededGap>,
    /// Rows removed by rule 7 (every revision of each such chain).
    pub superseded_gap_rows: usize,
}

impl SessionReport {
    /// Whether no session was split (rule 6's no-trade sessions are facts, not defects).
    pub fn is_clean(&self) -> bool {
        self.split_sessions == 0
    }

    /// Adds another read's report (several partitions read for one view).
    pub fn absorb(&mut self, other: SessionReport) {
        self.split_sessions += other.split_sessions;
        self.migrated_dropped += other.migrated_dropped;
        self.agreeing_dropped += other.agreeing_dropped;
        self.later_dropped += other.later_dropped;
        self.unknown.extend(other.unknown);
        self.rows_dropped += other.rows_dropped;
        for (day, n) in other.by_day {
            *self.by_day.entry(day).or_insert(0) += n;
        }
        for (pair, n) in other.by_sources {
            *self.by_sources.entry(pair).or_insert(0) += n;
        }
        self.no_trade.extend(other.no_trade);
        self.no_trade_rows += other.no_trade_rows;
        self.superseded_gaps.extend(other.superseded_gaps);
        self.superseded_gap_rows += other.superseded_gap_rows;
    }

    /// One line for a log: counts, the days and the source pairs.
    pub fn summary(&self) -> String {
        let days: Vec<String> = self
            .by_day
            .iter()
            .map(|(day, n)| format!("{}={n}", day_label(*day)))
            .collect();
        let pairs: Vec<String> = self
            .by_sources
            .iter()
            .map(|(pair, n)| format!("{pair}={n}"))
            .collect();
        format!(
            "{D1_SESSION_RULE}: split sessions {} (days [{}]) · migrated dropped {} · agreeing dropped {} \
             · later dropped {} · unknown {} · rows dropped {} · [{}] · no-trade sessions {} ({} rows) \
             · superseded gaps {} ({} rows)",
            self.split_sessions,
            days.join(", "),
            self.migrated_dropped,
            self.agreeing_dropped,
            self.later_dropped,
            self.unknown.len(),
            self.rows_dropped,
            pairs.join(", "),
            self.no_trade.len(),
            self.no_trade_rows,
            self.superseded_gaps.len(),
            self.superseded_gap_rows
        )
    }
}

/// `YYYY-MM-DD` of a day count (for reports).
pub fn day_label(day: i64) -> String {
    i32::try_from(day)
        .ok()
        .and_then(|d| stock_domain::canonical::date32_to_iso(d).ok())
        .unwrap_or_else(|| format!("day {day}"))
}

/// The rule's answer for a slice of rows: which rows stay, and the report.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    /// One flag per input row; `false` = the row leaves the view.
    pub keep: Vec<bool>,
    /// What was done.
    pub report: SessionReport,
}

impl Selection {
    /// Whether every row stays.
    pub fn keeps_all(&self) -> bool {
        self.report.rows_dropped == 0
            && self.report.no_trade_rows == 0
            && self.report.superseded_gap_rows == 0
    }
}

/// The session days of a market's `ts_ns` labels, cached by label (a month
/// partition carries a few dozen distinct labels and millions of rows, read
/// mostly in label runs — the last label is checked first).
struct DayOf {
    market: MarketId,
    cache: Vec<(i64, i64)>,
    last: Option<(i64, i64)>,
}

impl DayOf {
    fn new(market: MarketId) -> DayOf {
        DayOf {
            market,
            cache: Vec::new(),
            last: None,
        }
    }

    fn day(&mut self, ts_ns: i64) -> i64 {
        if let Some((ts, day)) = self.last
            && ts == ts_ns
        {
            return day;
        }
        let day = match self.cache.iter().find(|(ts, _)| *ts == ts_ns) {
            Some(&(_, day)) => day,
            None => {
                let day = local_day_of_instant(self.market, ts_ns);
                self.cache.push((ts_ns, day));
                day
            }
        };
        self.last = Some((ts_ns, day));
        day
    }
}

/// The instrument-sessions that hold more than one label. A partition is
/// written sorted by `(instrument_id, ts_ns, revision)`, so the rows of one
/// instrument-session are adjacent and one pass of comparisons finds them; a
/// read out of that order is grouped by hash instead.
fn split_keys<'a>(rows: &[SessionRow<'a>], days: &[i64]) -> HashSet<(&'a str, i64)> {
    let mut split = HashSet::new();
    let sorted = rows
        .windows(2)
        .all(|w| (w[0].instrument_id, w[0].ts_ns) <= (w[1].instrument_id, w[1].ts_ns));
    if sorted {
        for i in 1..rows.len() {
            let (a, b) = (&rows[i - 1], &rows[i]);
            if a.ts_ns != b.ts_ns && days[i - 1] == days[i] && a.instrument_id == b.instrument_id {
                split.insert((b.instrument_id, days[i]));
            }
        }
    } else {
        let mut first: HashMap<(&'a str, i64), i64> = HashMap::with_capacity(rows.len());
        for (row, &day) in rows.iter().zip(days) {
            let label = *first.entry((row.instrument_id, day)).or_insert(row.ts_ns);
            if label != row.ts_ns {
                split.insert((row.instrument_id, day));
            }
        }
    }
    split
}

/// The chains of every instrument-session that holds more than one label.
struct Sessions<'r, 'a> {
    rows: &'r [SessionRow<'a>],
    /// `(instrument, day)` → chain keys `ts_ns` → row indices, split sessions only.
    groups: HashMap<(&'a str, i64), Chains>,
}

impl<'r, 'a> Sessions<'r, 'a> {
    fn build(market: MarketId, rows: &'r [SessionRow<'a>]) -> Sessions<'r, 'a> {
        let mut of = DayOf::new(market);
        let days: Vec<i64> = rows.iter().map(|row| of.day(row.ts_ns)).collect();
        let split = split_keys(rows, &days);
        let mut groups: HashMap<(&'a str, i64), Chains> = HashMap::new();
        if !split.is_empty() {
            for (index, (row, &day)) in rows.iter().zip(&days).enumerate() {
                let key = (row.instrument_id, day);
                if split.contains(&key) {
                    groups
                        .entry(key)
                        .or_default()
                        .entry(row.ts_ns)
                        .or_default()
                        .push(index);
                }
            }
        }
        Sessions { rows, groups }
    }

    fn has_splits(&self) -> bool {
        !self.groups.is_empty()
    }
}

/// The rule (module doc) over `rows` of one market with no `MISSING` marker
/// known, so rule 7 never removes a chain ([`select_marked`] with an empty
/// set).
pub fn select(
    market: MarketId,
    rows: &[SessionRow<'_>],
    basis: &dyn Fn(&str) -> SourceBasis,
    as_of: Option<i64>,
) -> Selection {
    select_marked(market, rows, basis, &MissingSessions::default(), as_of)
}

/// The rule (module doc) over `rows` of one market. `basis` classifies a
/// source; it is asked only about sources of split sessions and of a partition
/// that may hold a rule 7 gap.
/// `missing` = the partition's `MISSING` markers (rule 7). `as_of` = the read
/// instant (`None` = every committed row is known).
pub fn select_marked(
    market: MarketId,
    rows: &[SessionRow<'_>],
    basis: &dyn Fn(&str) -> SourceBasis,
    missing: &MissingSessions,
    as_of: Option<i64>,
) -> Selection {
    let sessions = Sessions::build(market, rows);
    let mut selection = select_in(&sessions, basis, as_of);
    let mixed = mixed_instruments(rows);
    if may_hold_gap(market, rows, &mixed, missing) {
        let candidates = superseded_candidates(market, rows, basis, as_of, &selection);
        drop_superseded(candidates, missing, &mut selection);
    }
    mark_no_trade(market, rows, as_of, &mut selection);
    selection
}

/// The instruments with a `(instrument_id, ts_ns)` chain that holds rows of
/// more than one source — rule 7's correction (a raw print over a migrated row)
/// is such a chain, so a lane without one is never rule 7's.
fn mixed_instruments<'a>(rows: &[SessionRow<'a>]) -> HashSet<&'a str> {
    let mut mixed = HashSet::new();
    let sorted = rows
        .windows(2)
        .all(|w| (w[0].instrument_id, w[0].ts_ns) <= (w[1].instrument_id, w[1].ts_ns));
    if sorted {
        for w in rows.windows(2) {
            if w[0].instrument_id == w[1].instrument_id
                && w[0].ts_ns == w[1].ts_ns
                && w[0].source_id != w[1].source_id
            {
                mixed.insert(w[1].instrument_id);
            }
        }
    } else {
        let mut first: HashMap<(&str, i64), &str> = HashMap::with_capacity(rows.len());
        for row in rows {
            if *first
                .entry((row.instrument_id, row.ts_ns))
                .or_insert(row.source_id)
                != row.source_id
            {
                mixed.insert(row.instrument_id);
            }
        }
    }
    mixed
}

/// Rule 7's necessary condition, read without the lineage (SB-31): some
/// session of a mixed-chain instrument is stated missing by the markers. Every
/// gap rule 7 lists is one (a corrected lane has a mixed chain; a gap carries
/// its marker), so a partition without one skips the lineage read and reads
/// the same.
fn may_hold_gap(
    market: MarketId,
    rows: &[SessionRow<'_>],
    mixed: &HashSet<&str>,
    missing: &MissingSessions,
) -> bool {
    if mixed.is_empty() || missing.0.is_empty() {
        return false;
    }
    let mut of = DayOf::new(market);
    rows.iter().any(|row| {
        mixed.contains(row.instrument_id) && missing.contains(row.instrument_id, of.day(row.ts_ns))
    })
}

/// A chain rule 7 may remove: its instrument, its session day, its kept rows.
type GapCandidate<'a> = (&'a str, i64, Vec<usize>);

/// Rule 7's candidates over the rows still kept: in each lane with a visible
/// correction (a chain whose top visible row is raw, over a visible migrated
/// row), the chains whose top visible row is migrated and that are their
/// session's one kept chain. Whether the lineage states the session missing is
/// [`drop_superseded`]'s question.
fn superseded_candidates<'a>(
    market: MarketId,
    rows: &[SessionRow<'a>],
    basis: &dyn Fn(&str) -> SourceBasis,
    as_of: Option<i64>,
    selection: &Selection,
) -> Vec<GapCandidate<'a>> {
    let visible = |index: usize| as_of.is_none_or(|at| rows[index].available_ns <= at);
    // (instrument, ts_ns) → (top visible revision's row, the chain's kept rows).
    let mut chains: BTreeMap<(&'a str, i64), ChainTop> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if !selection.keep[index] {
            continue;
        }
        let chain = chains
            .entry((row.instrument_id, row.ts_ns))
            .or_insert((None, Vec::new()));
        chain.1.push(index);
        if visible(index) && chain.0.is_none_or(|top| rows[top].revision < row.revision) {
            chain.0 = Some(index);
        }
    }
    let corrected: HashSet<&'a str> = chains
        .iter()
        .filter_map(|(&(instrument, _), (top, members))| {
            let top = (*top)?;
            let over_migrated = basis(rows[top].source_id) == SourceBasis::Raw
                && members.iter().any(|&index| {
                    index != top
                        && visible(index)
                        && rows[index].revision < rows[top].revision
                        && basis(rows[index].source_id) == SourceBasis::Migrated
                });
            over_migrated.then_some(instrument)
        })
        .collect();
    if corrected.is_empty() {
        return Vec::new();
    }
    let mut of = DayOf::new(market);
    let mut per_session: HashMap<(&'a str, i64), usize> = HashMap::new();
    let mut lane = Vec::new();
    for (&(instrument, ts_ns), (top, members)) in &chains {
        if !corrected.contains(instrument) {
            continue;
        }
        let Some(top) = *top else { continue };
        let day = of.day(ts_ns);
        *per_session.entry((instrument, day)).or_insert(0) += 1;
        lane.push((instrument, day, top, members));
    }
    lane.into_iter()
        .filter(|(instrument, day, top, _)| {
            per_session[&(*instrument, *day)] == 1
                && basis(rows[*top].source_id) == SourceBasis::Migrated
        })
        .map(|(instrument, day, _, members)| (instrument, day, members.clone()))
        .collect()
}

/// Rule 7: each candidate whose session the lineage states missing leaves the
/// view and is listed.
fn drop_superseded(
    candidates: Vec<GapCandidate<'_>>,
    missing: &MissingSessions,
    selection: &mut Selection,
) {
    for (instrument, day, members) in candidates {
        if !missing.contains(instrument, day) {
            continue;
        }
        for &index in &members {
            selection.keep[index] = false;
        }
        selection.report.superseded_gap_rows += members.len();
        selection.report.superseded_gaps.push(SupersededGap {
            instrument_id: instrument.to_string(),
            day,
        });
    }
}

/// One chain for rule 6: its top visible revision's row, and its kept rows.
type ChainTop = (Option<usize>, Vec<usize>);

/// Rule 6 over the rows still kept: each `(instrument_id, ts_ns)` chain whose
/// highest visible revision has `volume == 0` leaves the view.
fn mark_no_trade(
    market: MarketId,
    rows: &[SessionRow<'_>],
    as_of: Option<i64>,
    selection: &mut Selection,
) {
    if !rows.iter().any(|row| row.volume == 0) {
        return; // the common partition: nothing to group
    }
    // (instrument, ts_ns) → (top visible revision's row, the chain's kept rows).
    let mut chains: BTreeMap<(&str, i64), ChainTop> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        if !selection.keep[index] {
            continue;
        }
        let chain = chains
            .entry((row.instrument_id, row.ts_ns))
            .or_insert((None, Vec::new()));
        chain.1.push(index);
        let visible = as_of.is_none_or(|at| row.available_ns <= at);
        if visible && chain.0.is_none_or(|top| rows[top].revision < row.revision) {
            chain.0 = Some(index);
        }
    }
    let mut of = DayOf::new(market);
    for ((instrument, ts_ns), (top, members)) in chains {
        let Some(top) = top else { continue };
        if rows[top].volume != 0 {
            continue;
        }
        for &index in &members {
            selection.keep[index] = false;
        }
        selection.report.no_trade_rows += members.len();
        selection.report.no_trade.push(NoTradeSession {
            instrument_id: instrument.to_string(),
            day: of.day(ts_ns),
        });
    }
}

/// One chain's facts at the read instant.
struct Chain {
    ts_ns: i64,
    rows: Vec<usize>,
    /// Highest visible revision's row, `None` = not visible.
    top: Option<usize>,
    /// Lowest `pit_available_at_ns` of its visible rows.
    first_known: i64,
}

fn same_value(a: &SessionRow<'_>, b: &SessionRow<'_>) -> bool {
    // Decimal compare across scales: 7150@0 == 71500@1.
    let scale = a.price_scale.max(b.price_scale);
    let up = |raw: i64, from: u8| -> Option<i128> {
        10i128
            .checked_pow(u32::from(scale - from))
            .and_then(|f| i128::from(raw).checked_mul(f))
    };
    let price = |x: i64, xs: u8, y: i64, ys: u8| match (up(x, xs), up(y, ys)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    };
    price(a.open, a.price_scale, b.open, b.price_scale)
        && price(a.high, a.price_scale, b.high, b.price_scale)
        && price(a.low, a.price_scale, b.low, b.price_scale)
        && price(a.close, a.price_scale, b.close, b.price_scale)
        && a.volume == b.volume
}

fn select_in(
    sessions: &Sessions<'_, '_>,
    basis: &dyn Fn(&str) -> SourceBasis,
    as_of: Option<i64>,
) -> Selection {
    let rows = sessions.rows;
    let mut keep = vec![true; rows.len()];
    let mut report = SessionReport::default();
    let mut split: Vec<(&(&str, i64), &Chains)> = sessions
        .groups
        .iter()
        .filter(|(_, chains)| chains.len() > 1)
        .collect();
    // Deterministic report order whatever the hash order.
    split.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let visible = |index: usize| as_of.is_none_or(|at| rows[index].available_ns <= at);
    fn drop_chain(chain: &Chain, keep: &mut [bool], report: &mut SessionReport) {
        for &index in &chain.rows {
            keep[index] = false;
        }
        report.rows_dropped += chain.rows.len();
    }
    for (&(instrument, day), by_label) in split {
        report.split_sessions += 1;
        *report.by_day.entry(day).or_insert(0) += 1;
        let chains: Vec<Chain> = by_label
            .iter()
            .map(|(&ts_ns, indices)| {
                let mut top: Option<usize> = None;
                let mut first_known = i64::MAX;
                for &index in indices {
                    if !visible(index) {
                        continue;
                    }
                    first_known = first_known.min(rows[index].available_ns);
                    if top.is_none_or(|held| rows[index].revision > rows[held].revision) {
                        top = Some(index);
                    }
                }
                Chain {
                    ts_ns,
                    rows: indices.clone(),
                    top,
                    first_known,
                }
            })
            .collect();
        // Rule 1.
        let mut live: Vec<(&Chain, usize, SourceBasis)> = Vec::new();
        for chain in &chains {
            match chain.top {
                Some(top) => live.push((chain, top, basis(rows[top].source_id))),
                None => {
                    report.later_dropped += 1;
                    drop_chain(chain, &mut keep, &mut report);
                }
            }
        }
        if live.len() <= 1 {
            continue;
        }
        // Rules 2–3.
        let has_candidate = live
            .iter()
            .any(|(_, _, b)| matches!(b, SourceBasis::Raw | SourceBasis::Unknown));
        let (candidates, migrated): (Vec<_>, Vec<_>) = live.into_iter().partition(|(_, _, b)| {
            !has_candidate || matches!(b, SourceBasis::Raw | SourceBasis::Unknown)
        });
        // Rules 4–5.
        let first = candidates[0].1;
        let agree = candidates
            .iter()
            .all(|(_, top, _)| same_value(&rows[first], &rows[*top]));
        if !agree {
            let mut labels: Vec<(i64, String)> = chains
                .iter()
                .map(|chain| {
                    let shown = chain.top.unwrap_or(chain.rows[0]);
                    (chain.ts_ns, rows[shown].source_id.to_string())
                })
                .collect();
            labels.sort();
            let kinds: Vec<String> = candidates
                .iter()
                .map(|(chain, top, b)| {
                    format!(
                        "{}@{} ({b:?}, close {}@{})",
                        rows[*top].source_id, chain.ts_ns, rows[*top].close, rows[*top].price_scale
                    )
                })
                .collect();
            report.unknown.push(UnknownSession {
                instrument_id: instrument.to_string(),
                day,
                labels,
                reason: format!(
                    "{} prints of one session disagree: {}",
                    candidates.len(),
                    kinds.join(" vs ")
                ),
            });
            for chain in candidates
                .iter()
                .map(|(c, _, _)| *c)
                .chain(migrated.iter().map(|(c, _, _)| *c))
            {
                drop_chain(chain, &mut keep, &mut report);
            }
            continue;
        }
        let (kept, kept_top, _) = *candidates
            .iter()
            .min_by_key(|(chain, _, _)| (chain.first_known, chain.ts_ns))
            .unwrap_or(&candidates[0]);
        let kept_source = rows[kept_top].source_id;
        for (chain, top, _) in &candidates {
            if chain.ts_ns == kept.ts_ns {
                continue;
            }
            report.agreeing_dropped += 1;
            *report
                .by_sources
                .entry(format!("{} -> {kept_source}", rows[*top].source_id))
                .or_insert(0) += 1;
            drop_chain(chain, &mut keep, &mut report);
        }
        for (chain, top, _) in &migrated {
            report.migrated_dropped += 1;
            *report
                .by_sources
                .entry(format!("{} -> {kept_source}", rows[*top].source_id))
                .or_insert(0) += 1;
            drop_chain(chain, &mut keep, &mut report);
        }
    }
    Selection { keep, report }
}

fn column<'b, T: 'static>(batch: &'b RecordBatch, name: &str) -> Result<&'b T, LakeError> {
    batch
        .column_by_name(name)
        .and_then(|array| array.as_any().downcast_ref::<T>())
        .ok_or_else(|| LakeError::SchemaMismatch {
            reason: format!("a D1 bars batch has no {name} column of the bars type"),
        })
}

/// The rows of `batches` as the rule reads them.
fn session_rows(batches: &[RecordBatch]) -> Result<Vec<SessionRow<'_>>, LakeError> {
    let total: usize = batches.iter().map(RecordBatch::num_rows).sum();
    let mut out = Vec::with_capacity(total);
    for batch in batches {
        let ids = column::<StringArray>(batch, "instrument_id")?;
        let ts = column::<Int64Array>(batch, "ts_ns")?;
        let revision = column::<UInt32Array>(batch, "revision")?;
        let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
        let source = column::<StringArray>(batch, "source_id")?;
        let open = column::<Int64Array>(batch, "open")?;
        let high = column::<Int64Array>(batch, "high")?;
        let low = column::<Int64Array>(batch, "low")?;
        let close = column::<Int64Array>(batch, "close")?;
        let scale = column::<UInt8Array>(batch, "price_scale")?;
        let volume = column::<Int64Array>(batch, "volume")?;
        for i in 0..batch.num_rows() {
            out.push(SessionRow {
                instrument_id: ids.value(i),
                ts_ns: ts.value(i),
                revision: revision.value(i),
                available_ns: available.value(i),
                source_id: source.value(i),
                open: open.value(i),
                high: high.value(i),
                low: low.value(i),
                close: close.value(i),
                price_scale: scale.value(i),
                volume: volume.value(i),
            });
        }
    }
    Ok(out)
}

/// The market a `bars` partition path names (`market=KR/tf=D1/period=…`).
pub fn market_of_partition(partition: &str) -> Result<MarketId, LakeError> {
    partition
        .split('/')
        .find_map(|segment| segment.strip_prefix("market="))
        .ok_or_else(|| LakeError::InvalidArgument {
            field: "partition".to_string(),
            reason: format!("{partition:?} names no market= segment"),
        })
        .and_then(|code| {
            MarketId::from_code(code).map_err(|error| LakeError::InvalidArgument {
                field: "partition".to_string(),
                reason: format!("{partition:?}: {error}"),
            })
        })
}

/// Whether a `bars` partition path is a daily one (`…/tf=D1/…`).
pub fn is_d1_partition(partition: &str) -> bool {
    partition.split('/').any(|segment| segment == "tf=D1")
}

/// [`select_marked`] over decoded `bars` batches of one market; the batches
/// come back filtered. `missing` (the generation's manifest, one small read) is
/// called (once) only when a mixed chain exists; `basis` (the lineage walk,
/// which reads earlier generations) only when a split session exists or a
/// mixed-chain instrument has a session the markers state missing (SB-31) — a
/// clean partition pays neither.
pub fn normalize(
    market: MarketId,
    batches: Vec<RecordBatch>,
    basis: &mut dyn FnMut() -> Result<Classify, LakeError>,
    missing: &mut dyn FnMut() -> Result<MissingSessions, LakeError>,
    as_of: Option<i64>,
) -> Result<(Vec<RecordBatch>, SessionReport), LakeError> {
    let selection = {
        let rows = session_rows(&batches)?;
        let sessions = Sessions::build(market, &rows);
        let mixed = mixed_instruments(&rows);
        let marked = if mixed.is_empty() {
            None
        } else {
            let marked = missing()?;
            may_hold_gap(market, &rows, &mixed, &marked).then_some(marked)
        };
        let classify = if sessions.has_splits() || marked.is_some() {
            Some(basis()?)
        } else {
            None
        };
        let mut selection = match &classify {
            Some(classify) if sessions.has_splits() => {
                select_in(&sessions, classify.as_ref(), as_of)
            }
            _ => Selection {
                keep: vec![true; rows.len()],
                report: SessionReport::default(),
            },
        };
        if let (Some(classify), Some(marked)) = (&classify, &marked) {
            let candidates =
                superseded_candidates(market, &rows, classify.as_ref(), as_of, &selection);
            drop_superseded(candidates, marked, &mut selection);
        }
        mark_no_trade(market, &rows, as_of, &mut selection);
        selection
    };
    if selection.keeps_all() {
        return Ok((batches, selection.report));
    }
    let mut out = Vec::with_capacity(batches.len());
    let mut offset = 0usize;
    for batch in batches {
        let n = batch.num_rows();
        let mask = &selection.keep[offset..offset + n];
        offset += n;
        if mask.iter().all(|&k| k) {
            out.push(batch);
            continue;
        }
        let filter = BooleanArray::from(mask.to_vec());
        out.push(filter_record_batch(&batch, &filter)?);
    }
    Ok((out, selection.report))
}

/// The classification of a `bars` partition's sources from its migration
/// lineage (`crate::price_basis::migration_lineage`).
pub fn lineage_basis(root: &Path, dataset: &str, partition: &str) -> Result<Classify, LakeError> {
    let lineage = migration_lineage(root, dataset, partition)?;
    Ok(Box::new(move |source: &str| {
        SourceBasis::of(lineage.is_migrated(source))
    }))
}

/// The `MISSING` markers of generation `generation` of a `bars` partition (its
/// manifest's `source_revisions` — the generation read, not a later one).
pub fn missing_sessions(
    root: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
) -> Result<MissingSessions, LakeError> {
    let manifest = read_manifest_at(root, dataset, partition, generation)?;
    Ok(MissingSessions::from_lineage(manifest.source_revisions()))
}

/// A `D1` partition read through the rule.
#[derive(Clone, Debug)]
pub struct D1Read {
    /// The committed generation, its batches filtered (quarantines as read).
    pub outcome: ReadOutcome,
    /// What the rule did.
    pub sessions: SessionReport,
}

/// [`read_partition`] of a `D1` partition of `dataset` (`bars`), one bar per
/// instrument-session (module doc) as of `as_of`. The markers are read only
/// when a chain mixes sources, the lineage only when a split session or a
/// possible rule 7 gap needs it ([`normalize`]).
pub fn read_d1_partition(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
    as_of: Option<i64>,
) -> Result<D1Read, LakeError> {
    let outcome = read_partition(root, dataset, partition, verify)?;
    normalize_outcome(root, dataset, partition, outcome, as_of)
}

/// The rule over an outcome already read (a reader that checks the generation
/// before it decodes).
pub fn normalize_outcome(
    root: &Path,
    dataset: &str,
    partition: &str,
    outcome: ReadOutcome,
    as_of: Option<i64>,
) -> Result<D1Read, LakeError> {
    let market = market_of_partition(partition)?;
    let ReadOutcome {
        generation,
        batches,
        quarantined,
    } = outcome;
    let (batches, sessions) = normalize(
        market,
        batches,
        &mut || lineage_basis(root, dataset, partition),
        &mut || missing_sessions(root, dataset, partition, generation),
        as_of,
    )?;
    Ok(D1Read {
        outcome: ReadOutcome {
            generation,
            batches,
            quarantined,
        },
        sessions,
    })
}
