//! What the collector's realtime socket covered — the `stream_coverage`
//! dataset (`stream_coverage.v1`, SB-47, owner principle "모르는 값이 없게").
//!
//! The pipeline writes only traded seconds to `bars` (`crate::pipeline`, "Which
//! bars are written"): an S1 second with no row is either a second nobody
//! traded, an instrument the socket was not carrying, or a feed that was not
//! proven alive. The pipeline tells these apart in memory and counts them; the
//! lake did not, so a reader could not. This dataset states it.
//!
//! # A row
//!
//! One interval during which one instrument was subscribed on one trade TR
//! (`H0STCNT0` KR, `HDFSCNT0` US …), keyed by (`instrument_id`, `tr`,
//! `subscribed_from_ns`, `revision`):
//!
//! * `subscribed_from_ns` — the subscription's acceptance; `subscribed_to_ns`
//!   its end (an unsubscribe, an eviction, the end of **its own** socket),
//!   `None` while open. An interval that ends and opens again is **two rows**
//!   — a gap is never covered over ([`CoverageTracker`]). With two keys'
//!   sessions (SB-42) an interval belongs to the session whose
//!   acknowledgement opened it: one session's socket ending closes its own
//!   intervals only, and an instrument moving between sessions may show two
//!   overlapping rows.
//! * `feed_alive_through_ns` — the latest market event time of **the same TR
//!   on the same session** received while the interval was open (any
//!   instrument's print on it: the pipeline's own liveness rule,
//!   [`crate::pipeline`] "heartbeat"), capped at the interval's end. The other
//!   session's prints prove nothing about this socket. It means "a print of this instrument on this TR up
//!   to here would have been received". Only the same TR proves it: another
//!   TR, a quote, a `PINGPONG` keepalive or the market's clock never do.
//!   `None` = nothing proven yet in this interval. `[U]`: KIS dropping one
//!   instrument's subscription while the socket and the TR keep flowing is not
//!   observable here (never seen).
//! * `pit_available_at_ns` / `ingested_at_ns` — the generation's commit, the
//!   instant of the `bars` generation it is committed beside. A reader at
//!   decision time `t` reads the generation committed at or before `t`; a row
//!   written after `t` is never evidence for a decision at `t`.
//!
//! # Reading it
//!
//! [`absent_coverage`] first: an instrument whose partition is not committed
//! has no coverage to read, and gets a cause — `PRE_SB47_SESSION`,
//! `COVERAGE_WRITER_FAILED` or `COVERAGE_PARTITION_ABSENT`, each with the day.
//! Then [`classify_empty_second`]: for an S1 second with no `bars` row, `NO_TRADE`
//! (covered and the TR proven alive through the second's end),
//! `NOT_WS_SUBSCRIBED` (no interval covers it — with the last covered end, if
//! any) or `FEED_MISSING` (covered, the TR not proven alive through it — with
//! how far short).
//!
//! # Layout
//!
//! The quotes' segments ([`crate::quotes::quotes_partition`]):
//! `stream_coverage/market=<M>/tf=S1/date=<D>/bucket=<NN>` — an instrument's
//! bars, book, VI state and coverage sit in same-named partitions.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::{Deserialize, Serialize};
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::stream_coverage_schema_v1;
pub use stock_lake::schema::{STREAM_COVERAGE_DATASET, STREAM_COVERAGE_V1};

use crate::error::StreamError;

/// `source_id` of every row this collector writes.
pub const COVERAGE_SOURCE_ID: &str = "stock-stream-ws";

const SECOND_NS: i64 = 1_000_000_000;

/// One committed coverage row, in the column order of `stream_coverage.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageRow {
    /// The subscribed instrument.
    pub instrument_id: String,
    /// Its market code (`KR` / `US`).
    pub market: String,
    /// The websocket TR the interval is for.
    pub tr: String,
    /// When the subscription was acknowledged.
    pub subscribed_from_ns: i64,
    /// When it ended; `None` while it is still open.
    pub subscribed_to_ns: Option<i64>,
    /// The latest instant this TR was proven alive (a frame of the same TR,
    /// any instrument); `None` = not yet.
    pub feed_alive_through_ns: Option<i64>,
    /// When a reader may first see this row (its commit).
    pub pit_available_at_ns: i64,
    /// When the row was written.
    pub ingested_at_ns: i64,
    /// [`COVERAGE_SOURCE_ID`].
    pub source_id: String,
    /// The interval's revision: each commit of the same interval is the next.
    pub revision: u32,
}

impl CoverageRow {
    /// Whether the interval covers the whole of `[start_ns, end_ns)`.
    fn covers(&self, start_ns: i64, end_ns: i64) -> bool {
        self.subscribed_from_ns <= start_ns && self.subscribed_to_ns.is_none_or(|to| to >= end_ns)
    }
}

/// What an S1 second with no `bars` row was (module doc, "Reading it").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EmptySecond {
    /// Subscribed and the TR proven alive through the second: nobody traded.
    NoTrade,
    /// No interval covers the second; `last_subscribed_to_ns` = the latest
    /// end of an interval before it, if any.
    NotWsSubscribed {
        /// The latest end of an interval before the second.
        last_subscribed_to_ns: Option<i64>,
    },
    /// Covered, but the TR was proven alive only to `alive_through_ns`
    /// (`None` = not at all), `short_ns` short of the second's end.
    FeedMissing {
        /// How far the TR was proven alive.
        alive_through_ns: Option<i64>,
        /// How far short of the second's end.
        short_ns: i64,
    },
}

impl EmptySecond {
    /// The stable code (`NO_TRADE`, `NOT_WS_SUBSCRIBED`, `FEED_MISSING`).
    pub const fn code(self) -> &'static str {
        match self {
            EmptySecond::NoTrade => "NO_TRADE",
            EmptySecond::NotWsSubscribed { .. } => "NOT_WS_SUBSCRIBED",
            EmptySecond::FeedMissing { .. } => "FEED_MISSING",
        }
    }
}

/// The cause of an empty S1 second `[second_start_ns, +1 s)` of `instrument`
/// on `tr`, from the coverage rows a reader may use (those committed at or
/// before its decision time — the caller's PIT filter).
///
/// Only for an instrument whose partition is committed: a partition that is
/// not is no evidence of anything, and calling this with an empty set would
/// read as `NOT_WS_SUBSCRIBED`. The caller asks [`absent_coverage`] instead,
/// which names why there is none (owner "모르는 값 금지": a cause, never
/// "unknown").
pub fn classify_empty_second(
    rows: &[CoverageRow],
    instrument: &str,
    tr: &str,
    second_start_ns: i64,
) -> EmptySecond {
    let end = second_start_ns.saturating_add(SECOND_NS);
    let mine = rows
        .iter()
        .filter(|row| row.instrument_id == instrument && row.tr == tr);
    let mut last_to = None;
    // Two sessions may both carry the instrument for a moment (module doc):
    // the second is proven by whichever covering row proves the most.
    let mut covered: Option<(Option<i64>, i64)> = None;
    for row in mine {
        if row.covers(second_start_ns, end) {
            let short =
                end.saturating_sub(row.feed_alive_through_ns.unwrap_or(row.subscribed_from_ns));
            if covered.is_none_or(|(_, best)| short < best) {
                covered = Some((row.feed_alive_through_ns, short));
            }
            continue;
        }
        if let Some(to) = row.subscribed_to_ns
            && to <= second_start_ns
        {
            last_to = Some(last_to.map_or(to, |last: i64| last.max(to)));
        }
    }
    match covered {
        Some((Some(alive), _)) if alive >= end => EmptySecond::NoTrade,
        Some((alive_through_ns, short_ns)) => EmptySecond::FeedMissing {
            alive_through_ns,
            short_ns,
        },
        None => EmptySecond::NotWsSubscribed {
            last_subscribed_to_ns: last_to,
        },
    }
}

/// Why an instrument's coverage partition for a day is not committed — a
/// cause with the day (`yyyymmdd`), never "unknown".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AbsentCoverage {
    /// The market has no coverage that day nor on any earlier day: a session
    /// before the collector wrote `stream_coverage` (SB-47).
    PreSb47Session {
        /// The day, `yyyymmdd`.
        date: u32,
    },
    /// The market has coverage on an earlier day but none that day: the
    /// collector or its coverage writer did not write it (the day's collector
    /// log holds why).
    CoverageWriterFailed {
        /// The day, `yyyymmdd`.
        date: u32,
    },
    /// The day was written for the market, but not this instrument's bucket:
    /// none of its instruments was ever covered, or the writer stopped before
    /// one was — the rows cannot tell which.
    CoveragePartitionAbsent {
        /// The day, `yyyymmdd`.
        date: u32,
    },
}

impl AbsentCoverage {
    /// The stable code.
    pub const fn code(self) -> &'static str {
        match self {
            AbsentCoverage::PreSb47Session { .. } => "PRE_SB47_SESSION",
            AbsentCoverage::CoverageWriterFailed { .. } => "COVERAGE_WRITER_FAILED",
            AbsentCoverage::CoveragePartitionAbsent { .. } => "COVERAGE_PARTITION_ABSENT",
        }
    }
}

/// The committed coverage days of `market` (`YYYY-MM-DD`, ascending): days
/// with at least one bucket holding a committed generation.
fn committed_days(root: &Path, market: MarketId) -> Result<Vec<String>, StreamError> {
    let base = root
        .join(STREAM_COVERAGE_DATASET)
        .join(format!("market={}", market.code()))
        .join("tf=S1");
    let Ok(dates) = std::fs::read_dir(&base) else {
        return Ok(Vec::new());
    };
    let mut days = Vec::new();
    for date in dates.flatten() {
        let name = date.file_name().to_string_lossy().to_string();
        let Some(day) = name.strip_prefix("date=") else {
            continue;
        };
        let Ok(buckets) = std::fs::read_dir(date.path()) else {
            continue;
        };
        let mut committed = false;
        for bucket in buckets.flatten() {
            if layout::read_current(&bucket.path())?.is_some() {
                committed = true;
                break;
            }
        }
        if committed {
            days.push(day.to_owned());
        }
    }
    days.sort();
    Ok(days)
}

/// Why `instrument_id`'s coverage partition of `date_iso` on `market` is not
/// committed ([`AbsentCoverage`]); `Ok(None)` when it is (read it).
///
/// # Errors
///
/// A lake directory that does not read, a malformed day.
pub fn absent_coverage(
    root: &Path,
    market: MarketId,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<Option<AbsentCoverage>, StreamError> {
    let partition = coverage_partition(market, date_iso, instrument_id, buckets)?;
    let dir = layout::partition_dir(root, STREAM_COVERAGE_DATASET, &partition)?;
    if layout::read_current(&dir)?.is_some() {
        return Ok(None);
    }
    let date: u32 = date_iso
        .replace('-', "")
        .parse()
        .map_err(|_| StreamError::CoverageRow {
            reason: format!("{date_iso:?} is not YYYY-MM-DD"),
        })?;
    let days = committed_days(root, market)?;
    Ok(Some(if days.iter().any(|day| day == date_iso) {
        AbsentCoverage::CoveragePartitionAbsent { date }
    } else if days.iter().any(|day| day.as_str() < date_iso) {
        AbsentCoverage::CoverageWriterFailed { date }
    } else {
        AbsentCoverage::PreSb47Session { date }
    }))
}

/// An interval being built.
#[derive(Clone, Copy, Debug)]
struct Open {
    from_ns: i64,
}

/// Turns the sockets' subscription and liveness events into rows (module doc,
/// "A row"). Pure: the collector hands it what happened, on which session
/// (the key's index, SB-42) and when.
#[derive(Clone, Debug, Default)]
pub struct CoverageTracker {
    market: String,
    /// Open intervals by (instrument, TR, session).
    open: BTreeMap<(String, String, usize), Open>,
    closed: Vec<(String, String, i64, i64, Option<i64>)>,
    /// The latest market event time seen on each (session, TR).
    alive: BTreeMap<(usize, String), i64>,
}

impl CoverageTracker {
    /// A tracker for `market`'s session.
    pub fn new(market: &str) -> CoverageTracker {
        CoverageTracker {
            market: market.to_owned(),
            ..CoverageTracker::default()
        }
    }

    /// `session` accepted `instrument` on `tr` at `at_ns`. Already open on
    /// that session: nothing.
    pub fn subscribed(&mut self, session: usize, instrument: &str, tr: &str, at_ns: i64) {
        self.open
            .entry((instrument.to_owned(), tr.to_owned(), session))
            .or_insert(Open { from_ns: at_ns });
    }

    /// `instrument` left `tr` on `session` at `at_ns`: that interval closes —
    /// a later subscribe opens a new one.
    pub fn unsubscribed(&mut self, session: usize, instrument: &str, tr: &str, at_ns: i64) {
        if let Some(open) = self
            .open
            .remove(&(instrument.to_owned(), tr.to_owned(), session))
        {
            let alive = self.alive_within(session, tr, open.from_ns, at_ns);
            self.closed.push((
                instrument.to_owned(),
                tr.to_owned(),
                open.from_ns,
                at_ns,
                alive,
            ));
        }
    }

    /// `session`'s socket ended at `at_ns`: its open intervals close — the
    /// other session's stay open.
    pub fn socket_ended(&mut self, session: usize, at_ns: i64) {
        let open: Vec<(String, String)> = self
            .open
            .keys()
            .filter(|(_, _, owner)| *owner == session)
            .map(|(instrument, tr, _)| (instrument.clone(), tr.clone()))
            .collect();
        for (instrument, tr) in open {
            self.unsubscribed(session, &instrument, &tr, at_ns);
        }
    }

    /// The window ended at `at_ns`: every session's open intervals close.
    pub fn all_ended(&mut self, at_ns: i64) {
        let sessions: Vec<usize> = self.open.keys().map(|(_, _, session)| *session).collect();
        for session in sessions {
            self.socket_ended(session, at_ns);
        }
    }

    /// A print on `tr`, received on `session`, carried market time
    /// `event_ns`: that session's TR is proven alive to there (any
    /// instrument's print — the pipeline's heartbeat).
    pub fn print_seen(&mut self, session: usize, tr: &str, event_ns: i64) {
        let alive = self
            .alive
            .entry((session, tr.to_owned()))
            .or_insert(event_ns);
        *alive = (*alive).max(event_ns);
    }

    /// How far `tr` on `session` is proven alive within `[from_ns, to_ns]`.
    fn alive_within(&self, session: usize, tr: &str, from_ns: i64, to_ns: i64) -> Option<i64> {
        self.alive
            .get(&(session, tr.to_owned()))
            .copied()
            .filter(|alive| *alive >= from_ns)
            .map(|alive| alive.min(to_ns))
    }

    /// Every row of the session so far, stamped with the generation's commit
    /// `committed_at_ns` (closed intervals, then the open ones), in key order.
    pub fn rows(&self, committed_at_ns: i64) -> Vec<CoverageRow> {
        let row = |instrument: &str, tr: &str, from: i64, to: Option<i64>, alive: Option<i64>| {
            CoverageRow {
                instrument_id: instrument.to_owned(),
                market: self.market.clone(),
                tr: tr.to_owned(),
                subscribed_from_ns: from,
                subscribed_to_ns: to,
                feed_alive_through_ns: alive,
                pit_available_at_ns: committed_at_ns,
                ingested_at_ns: committed_at_ns,
                source_id: COVERAGE_SOURCE_ID.to_owned(),
                revision: 0,
            }
        };
        let mut rows: Vec<CoverageRow> = self
            .closed
            .iter()
            .map(|(instrument, tr, from, to, alive)| row(instrument, tr, *from, Some(*to), *alive))
            .chain(self.open.iter().map(|((instrument, tr, session), open)| {
                let alive = self.alive_within(*session, tr, open.from_ns, i64::MAX);
                row(instrument, tr, open.from_ns, None, alive)
            }))
            .collect();
        rows.sort_by(|a, b| {
            (&a.instrument_id, &a.tr, a.subscribed_from_ns).cmp(&(
                &b.instrument_id,
                &b.tr,
                b.subscribed_from_ns,
            ))
        });
        rows
    }
}

// ── the writer and the reader ───────────────────────────────────────────────

/// Commit key of `stream_coverage.v1`.
pub const COVERAGE_COMMIT_KEY: [&str; 4] =
    ["instrument_id", "tr", "subscribed_from_ns", "revision"];

/// The least time between two coverage commits while nothing closed (an
/// interval's end commits at once): an open interval's proof advances with
/// every print, and a commit per bars batch (≤ 5 s) per bucket would rewrite
/// the partitions for nothing a minute-scale reader needs.
pub const COVERAGE_COMMIT_EVERY_NS: i64 = 15 * SECOND_NS;

impl CoverageRow {
    /// The interval's identity (the commit key without the revision).
    fn interval(&self) -> (String, String, i64) {
        (
            self.instrument_id.clone(),
            self.tr.clone(),
            self.subscribed_from_ns,
        )
    }

    /// Everything but the delivery stamps and the revision.
    fn same_statement(&self, other: &CoverageRow) -> bool {
        self.instrument_id == other.instrument_id
            && self.market == other.market
            && self.tr == other.tr
            && self.subscribed_from_ns == other.subscribed_from_ns
            && self.subscribed_to_ns == other.subscribed_to_ns
            && self.feed_alive_through_ns == other.feed_alive_through_ns
    }

    /// The row contract.
    fn check(&self) -> Result<(), StreamError> {
        let bad = |reason: &str| StreamError::CoverageRow {
            reason: format!(
                "{}/{} from {}: {reason}",
                self.instrument_id, self.tr, self.subscribed_from_ns
            ),
        };
        if self.instrument_id.trim().is_empty() || self.tr.trim().is_empty() {
            return Err(bad("blank instrument or TR"));
        }
        if self
            .subscribed_to_ns
            .is_some_and(|to| to < self.subscribed_from_ns)
        {
            return Err(bad("ends before it starts"));
        }
        if self.feed_alive_through_ns.is_some_and(|alive| {
            alive < self.subscribed_from_ns || self.subscribed_to_ns.is_some_and(|to| alive > to)
        }) {
            return Err(bad("proven alive outside its interval"));
        }
        Ok(())
    }
}

/// What a reader at `decision_ns` may use (module doc, "A row"): per interval,
/// its latest revision committed at or before `decision_ns`.
pub fn rows_as_of(rows: &[CoverageRow], decision_ns: i64) -> Vec<CoverageRow> {
    let mut latest: BTreeMap<(String, String, i64), &CoverageRow> = BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.pit_available_at_ns <= decision_ns)
    {
        match latest.get(&row.interval()) {
            Some(held) if held.revision >= row.revision => {}
            _ => {
                latest.insert(row.interval(), row);
            }
        }
    }
    latest.into_values().cloned().collect()
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a CoverageRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut instrument = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut tr = Vec::with_capacity(count);
    let mut from = Vec::with_capacity(count);
    let mut to = Vec::with_capacity(count);
    let mut alive = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        instrument.push(row.instrument_id.clone());
        market.push(row.market.clone());
        tr.push(row.tr.clone());
        from.push(row.subscribed_from_ns);
        to.push(row.subscribed_to_ns);
        alive.push(row.feed_alive_through_ns);
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(instrument)),
        Arc::new(StringArray::from(market)),
        Arc::new(StringArray::from(tr)),
        Arc::new(Int64Array::from(from)),
        Arc::new(Int64Array::from(to)),
        Arc::new(Int64Array::from(alive)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(stream_coverage_schema_v1()),
        columns,
    )?)
}

fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<CoverageRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::CoverageRow {
                reason: format!("committed batch has no usable column {name:?}"),
            })
    }
    let opt =
        |array: &Int64Array, index: usize| (!array.is_null(index)).then(|| array.value(index));
    let instrument = column::<StringArray>(batch, "instrument_id")?;
    let market = column::<StringArray>(batch, "market")?;
    let tr = column::<StringArray>(batch, "tr")?;
    let from = column::<Int64Array>(batch, "subscribed_from_ns")?;
    let to = column::<Int64Array>(batch, "subscribed_to_ns")?;
    let alive = column::<Int64Array>(batch, "feed_alive_through_ns")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
    let source = column::<StringArray>(batch, "source_id")?;
    let revision = column::<UInt32Array>(batch, "revision")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = CoverageRow {
            instrument_id: instrument.value(index).to_string(),
            market: market.value(index).to_string(),
            tr: tr.value(index).to_string(),
            subscribed_from_ns: from.value(index),
            subscribed_to_ns: opt(to, index),
            feed_alive_through_ns: opt(alive, index),
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source.value(index).to_string(),
            revision: revision.value(index),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// Reads the committed generation of a `stream_coverage` partition (every
/// revision; [`rows_as_of`] picks what a decision may use). `Ok(None)` =
/// nothing committed there.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract, a file
/// that did not verify.
pub fn read_committed_coverage(
    root: &Path,
    partition: &str,
) -> Result<Option<(u64, Vec<CoverageRow>)>, StreamError> {
    let partition_dir = layout::partition_dir(root, STREAM_COVERAGE_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, STREAM_COVERAGE_DATASET, partition, Verify::Sha256)?;
    if !outcome.quarantined.is_empty() {
        return Err(StreamError::CoverageRow {
            reason: format!(
                "partition {partition} generation {} has {} unreadable file(s)",
                outcome.generation,
                outcome.quarantined.len()
            ),
        });
    }
    let manifest = read_manifest_at(root, STREAM_COVERAGE_DATASET, partition, outcome.generation)?;
    if manifest.schema_version() != STREAM_COVERAGE_V1 {
        return Err(StreamError::CoverageRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {STREAM_COVERAGE_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some((outcome.generation, rows)))
}

/// The partition of `instrument_id`'s coverage on `market` for `date_iso`: the
/// quotes' segments (module doc, "Layout").
///
/// # Errors
///
/// As [`crate::quotes::quotes_partition`].
pub fn coverage_partition(
    market: MarketId,
    date_iso: &str,
    instrument_id: &str,
    buckets: u16,
) -> Result<String, StreamError> {
    crate::quotes::quotes_partition(market, date_iso, instrument_id, buckets)
}

#[derive(Debug, Default)]
struct CoveragePartition {
    generation: u64,
    rows: BTreeMap<(String, String, i64, u32), CoverageRow>,
}

/// Commits the session's coverage, partition by partition (the `ViWriter`
/// rules: a generation is a snapshot seeded from the committed one on first
/// touch; a published revision is never overwritten — the same statement
/// again is nothing, a changed one is the next revision, stamped with this
/// commit). An interval a previous process left open is closed at its last
/// proof on first touch: that process is gone, and nothing it did not prove
/// is claimed. Synchronous `std::fs`: the caller keeps it off the reactor.
#[derive(Debug)]
pub struct CoverageWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, CoveragePartition>,
    last_commit_ns: Option<i64>,
}

impl CoverageWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> CoverageWriter {
        CoverageWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
            last_commit_ns: None,
        }
    }

    /// Whether a commit is due at `now_ns`: `force` (an interval closed, the
    /// session ends) or [`COVERAGE_COMMIT_EVERY_NS`] since the last.
    pub fn due(&self, now_ns: i64, force: bool) -> bool {
        force
            || self
                .last_commit_ns
                .is_none_or(|last| now_ns.saturating_sub(last) >= COVERAGE_COMMIT_EVERY_NS)
    }

    /// Commits `rows` (the tracker's, stamped at `now_ns`) into their
    /// partitions; a partition whose statements did not change is not
    /// rewritten. Returns the rows appended.
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a committed generation that does not
    /// read, a lake failure.
    pub fn commit(
        &mut self,
        market: MarketId,
        date_iso: &str,
        buckets: u16,
        rows: &[CoverageRow],
        now_ns: i64,
    ) -> Result<u64, StreamError> {
        let mut by_partition: BTreeMap<String, Vec<&CoverageRow>> = BTreeMap::new();
        for row in rows {
            let partition = coverage_partition(market, date_iso, &row.instrument_id, buckets)?;
            by_partition.entry(partition).or_default().push(row);
        }
        let mut appended = 0_u64;
        for (partition, rows) in by_partition {
            self.load(&partition)?;
            let Some(state) = self.partitions.get_mut(&partition) else {
                return Err(StreamError::CoverageRow {
                    reason: format!("partition {partition} vanished after load"),
                });
            };
            let mut changed = false;
            for row in rows {
                row.check()?;
                let (instrument, tr, from) = row.interval();
                let latest = state
                    .rows
                    .range(
                        (instrument.clone(), tr.clone(), from, 0)
                            ..=(instrument.clone(), tr.clone(), from, u32::MAX),
                    )
                    .next_back()
                    .map(|(_, held)| held.clone());
                let revision = match latest {
                    Some(held) if held.same_statement(row) => continue,
                    Some(held) => held.revision.saturating_add(1),
                    None => 0,
                };
                let stamped = CoverageRow {
                    revision,
                    pit_available_at_ns: now_ns,
                    ingested_at_ns: now_ns,
                    ..row.clone()
                };
                state.rows.insert((instrument, tr, from, revision), stamped);
                appended += 1;
                changed = true;
            }
            if !changed {
                continue;
            }
            let batches = [rows_to_batch(state.rows.values())?];
            let manifest = commit_partition_recovering(&CommitRequest {
                root: &self.root,
                dataset: STREAM_COVERAGE_DATASET,
                partition: &partition,
                batches: &batches,
                schema_version: STREAM_COVERAGE_V1,
                key_columns: &COVERAGE_COMMIT_KEY,
                expected_prev: state.generation,
                writer_id: &self.writer_id,
                source_revisions: &[],
                heartbeat_rows: None,
            })?;
            state.generation = manifest.generation();
        }
        self.last_commit_ns = Some(now_ns);
        Ok(appended)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = CoveragePartition::default();
        if let Some((generation, rows)) = read_committed_coverage(&self.root, partition)? {
            state.generation = generation;
            // Latest revision per interval: one another process left open is
            // closed at its last proof (or its start), as the next revision.
            let mut latest: BTreeMap<(String, String, i64), CoverageRow> = BTreeMap::new();
            for row in rows {
                state.rows.insert(
                    (
                        row.instrument_id.clone(),
                        row.tr.clone(),
                        row.subscribed_from_ns,
                        row.revision,
                    ),
                    row.clone(),
                );
                match latest.get(&row.interval()) {
                    Some(held) if held.revision >= row.revision => {}
                    _ => {
                        latest.insert(row.interval(), row);
                    }
                }
            }
            for row in latest
                .into_values()
                .filter(|row| row.subscribed_to_ns.is_none())
            {
                let end = row.feed_alive_through_ns.unwrap_or(row.subscribed_from_ns);
                let closed = CoverageRow {
                    subscribed_to_ns: Some(end),
                    revision: row.revision.saturating_add(1),
                    ..row.clone()
                };
                state.rows.insert(
                    (
                        closed.instrument_id.clone(),
                        closed.tr.clone(),
                        closed.subscribed_from_ns,
                        closed.revision,
                    ),
                    closed,
                );
            }
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = SECOND_NS;
    const TR: &str = "HDFSCNT0";

    #[test]
    fn an_interval_that_ends_and_opens_again_is_two_rows() {
        let mut tracker = CoverageTracker::new("US");
        tracker.subscribed(0, "AAPL", TR, 10 * S);
        tracker.print_seen(0, TR, 15 * S);
        tracker.unsubscribed(0, "AAPL", TR, 20 * S);
        tracker.subscribed(0, "AAPL", TR, 30 * S);
        tracker.print_seen(0, TR, 35 * S);
        let rows = tracker.rows(40 * S);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(
            (
                rows[0].subscribed_from_ns,
                rows[0].subscribed_to_ns,
                rows[0].feed_alive_through_ns
            ),
            (10 * S, Some(20 * S), Some(15 * S))
        );
        assert_eq!(
            (
                rows[1].subscribed_from_ns,
                rows[1].subscribed_to_ns,
                rows[1].feed_alive_through_ns
            ),
            (30 * S, None, Some(35 * S))
        );
        assert!(rows.iter().all(|row| row.pit_available_at_ns == 40 * S));
    }

    #[test]
    fn an_empty_second_is_no_trade_not_subscribed_or_feed_missing() {
        let mut tracker = CoverageTracker::new("US");
        tracker.subscribed(0, "AAPL", TR, 10 * S);
        tracker.print_seen(0, TR, 25 * S);
        tracker.unsubscribed(0, "AAPL", TR, 30 * S);
        tracker.subscribed(0, "AAPL", TR, 40 * S);
        let rows = tracker.rows(50 * S);
        // Subscribed, the TR alive past the second's end.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 20 * S),
            EmptySecond::NoTrade
        );
        // Between the two intervals: not carried, last end 30 s.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 33 * S),
            EmptySecond::NotWsSubscribed {
                last_subscribed_to_ns: Some(30 * S)
            }
        );
        // Subscribed again, but nothing on the TR since: not proven alive.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 45 * S),
            EmptySecond::FeedMissing {
                alive_through_ns: None,
                short_ns: 6 * S
            }
        );
        // Covered, the TR alive only to 25 s: the second ending at 28 s is 3 s short.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 27 * S),
            EmptySecond::FeedMissing {
                alive_through_ns: Some(25 * S),
                short_ns: 3 * S
            }
        );
        // Another TR's prints prove nothing about this one.
        let mut other = CoverageTracker::new("US");
        other.subscribed(0, "AAPL", TR, 0);
        other.print_seen(0, "HDFSASP0", 100 * S);
        assert_eq!(
            classify_empty_second(&other.rows(100 * S), "AAPL", TR, 5 * S).code(),
            "FEED_MISSING"
        );
    }

    /// Two keys' sessions (SB-42): one socket ending closes its own intervals
    /// only, and one session's prints prove nothing about the other's socket.
    #[test]
    fn one_sessions_socket_ending_closes_only_its_own_intervals() {
        let mut tracker = CoverageTracker::new("US");
        tracker.subscribed(0, "AAPL", TR, 10 * S);
        tracker.subscribed(1, "MSFT", TR, 10 * S);
        tracker.print_seen(1, TR, 18 * S);
        tracker.socket_ended(0, 20 * S);
        let rows = tracker.rows(30 * S);
        let of = |instrument: &str| {
            rows.iter()
                .find(|row| row.instrument_id == instrument)
                .map(|row| (row.subscribed_to_ns, row.feed_alive_through_ns))
        };
        assert_eq!(of("AAPL"), Some((Some(20 * S), None)), "{rows:?}");
        assert_eq!(of("MSFT"), Some((None, Some(18 * S))), "{rows:?}");
        assert_eq!(
            classify_empty_second(&rows, "MSFT", TR, 15 * S),
            EmptySecond::NoTrade
        );
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 15 * S).code(),
            "FEED_MISSING"
        );

        // Moving between sessions: the second interval proves what the first
        // does not.
        tracker.subscribed(1, "AAPL", TR, 22 * S);
        tracker.print_seen(1, TR, 28 * S);
        tracker.all_ended(30 * S);
        let rows = tracker.rows(30 * S);
        assert_eq!(
            rows.iter()
                .filter(|row| row.subscribed_to_ns.is_none())
                .count(),
            0
        );
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 25 * S),
            EmptySecond::NoTrade
        );
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 21 * S),
            EmptySecond::NotWsSubscribed {
                last_subscribed_to_ns: Some(20 * S)
            }
        );
    }
}
