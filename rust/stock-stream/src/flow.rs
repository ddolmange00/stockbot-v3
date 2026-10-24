//! Per-second trade flow in the lake — the `trade_flow` dataset (`trade_flow.v1`, SB-64, af
//! 2026-10-13): what the runner's `SESSION.FLOW` reading (buy/sell-initiated volume, 체결강도
//! CTTR) reads.
//!
//! ```text
//!  Trade frame ─▶ (the bar path, unchanged) ─▶ FlowSeconds: one open second per instrument
//!                                                     │ closes (as quotes::QuoteSeconds)
//!                                                     ▼
//!             FlowCommitUnit ─▶ FlowWriter ─▶ stock_lake::commit_partition_recovering
//!                  lake/canonical/trade_flow/market=KR/tf=S1/date=…/bucket=NN
//! ```
//!
//! # One row per instrument per second with a print
//!
//! The row of second `S` sums the prints received in `S`: their volume by aggressor side —
//! `buy_volume` (buy-initiated), `sell_volume` (sell-initiated), `other_volume` (no side: the KR
//! pre-open single price, a US print whose side could not be read) — the print count, and the
//! last print's 체결강도 (`cttr`, scale 2, the feed's own figure; `NULL` when it stated none).
//! `side_source` says how the side was read: `CCLD_DVSN` (KRX `H0STCNT0`, the print's own aggressor
//! code), `BIVL_ASVL_DELTA` (US `HDFSCNT0`: the step of the feed's buy/sell cumulative volumes from
//! the instrument's previous print, `[U]` — a step that does not fit the print is `other_volume`).
//! A second without a print writes nothing. The close rule, the late rule, the snapshot writer and
//! the revision rule are the `quotes` dataset's (`crate::quotes`), on the same partitions.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use stock_domain::market::MarketId;
use stock_feed::IdScheme;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{Verify, read_manifest_at, read_partition};
use stock_lake::schema::trade_flow_schema_v1;
pub use stock_lake::schema::{TRADE_FLOW_DATASET, TRADE_FLOW_V1};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::pipeline::SOURCE_ID;
use crate::quotes::quotes_partition;

const SECOND_NS: i64 = 1_000_000_000;

/// `side_source` of a KRX print: its own aggressor code.
pub const SIDE_CCLD_DVSN: &str = "CCLD_DVSN";
/// `side_source` of a US print: the step of the feed's cumulative buy/sell volumes.
pub const SIDE_BIVL_ASVL_DELTA: &str = "BIVL_ASVL_DELTA";

/// The commit key of a `trade_flow` row.
pub const FLOW_COMMIT_KEY: [&str; 3] = ["instrument_id", "ts_ns", "revision"];

/// One print's contribution (the caller read the side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlowPrint {
    /// The print's event time.
    pub occurred_at_ns: i64,
    /// Its size.
    pub volume: i64,
    /// Buy-initiated (`Some(true)`), sell-initiated (`Some(false)`) or no side (`None`).
    pub buy: Option<bool>,
    /// The feed's 체결강도 at this print, scale 2.
    pub cttr: Option<i64>,
    /// When it became knowable to us.
    pub available_at_ns: i64,
    /// When this process received it.
    pub ingested_at_ns: i64,
}

/// One committed flow row (module doc).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FlowRow {
    /// Instrument identity, in the pipeline's id scheme.
    pub instrument_id: String,
    /// Market code.
    pub market: String,
    /// The second's start.
    pub ts_ns: i64,
    /// Buy-initiated volume.
    pub buy_volume: i64,
    /// Sell-initiated volume.
    pub sell_volume: i64,
    /// Volume without a side.
    pub other_volume: i64,
    /// Prints in the second.
    pub trades: u32,
    /// The last print's 체결강도, scale 2.
    pub cttr: Option<i64>,
    /// [`SIDE_CCLD_DVSN`] or [`SIDE_BIVL_ASVL_DELTA`].
    pub side_source: String,
    /// The last print's receipt.
    pub pit_available_at_ns: i64,
    /// The last print's ingest.
    pub ingested_at_ns: i64,
    /// Always the pipeline's `SOURCE_ID`.
    pub source_id: String,
    /// `0` on first close, `+1` per correction appended over a published row.
    pub revision: u32,
}

impl FlowRow {
    /// The commit key.
    pub fn key(&self) -> (String, i64, u32) {
        (self.instrument_id.clone(), self.ts_ns, self.revision)
    }

    /// The row contract: named identity, a whole second, non-negative volumes, at least one print,
    /// a known side source, `available <= ingested`.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: &str| {
            Err(StreamError::QuoteRow {
                reason: format!(
                    "flow {} at {} revision {}: {reason}",
                    self.instrument_id, self.ts_ns, self.revision
                ),
            })
        };
        if self.instrument_id.trim().is_empty() || MarketId::from_code(&self.market).is_err() {
            return refuse("instrument and market must be named");
        }
        if self.ts_ns.rem_euclid(SECOND_NS) != 0 {
            return refuse("ts_ns is a whole second");
        }
        if self.buy_volume < 0 || self.sell_volume < 0 || self.other_volume < 0 || self.trades == 0
        {
            return refuse("volumes are non-negative and a row holds a print");
        }
        if ![SIDE_CCLD_DVSN, SIDE_BIVL_ASVL_DELTA].contains(&self.side_source.as_str()) {
            return refuse("unknown side source");
        }
        if self.pit_available_at_ns > self.ingested_at_ns || self.pit_available_at_ns < self.ts_ns {
            return refuse("ts <= available <= ingested");
        }
        Ok(())
    }

    fn same_flow(&self, other: &FlowRow) -> bool {
        (
            &self.instrument_id,
            &self.market,
            self.ts_ns,
            self.buy_volume,
            self.sell_volume,
            self.other_volume,
            self.trades,
            self.cttr,
            &self.side_source,
            &self.source_id,
            self.revision,
        ) == (
            &other.instrument_id,
            &other.market,
            other.ts_ns,
            other.buy_volume,
            other.sell_volume,
            other.other_volume,
            other.trades,
            other.cttr,
            &other.side_source,
            &other.source_id,
            other.revision,
        )
    }
}

/// A decimal text at `scale` places as raw (`"102.35"`, 2 → `10235`); `None` unless it reads.
pub fn decimal_raw(text: &str, scale: u32) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, frac) = digits.split_once('.').unwrap_or((digits, ""));
    if whole.is_empty() && frac.is_empty()
        || !whole.chars().all(|c| c.is_ascii_digit())
        || !frac.chars().all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let mut frac: String = frac.chars().take(scale as usize).collect();
    while frac.len() < scale as usize {
        frac.push('0');
    }
    let raw: i64 = format!("{}{frac}", if whole.is_empty() { "0" } else { whole })
        .parse()
        .ok()?;
    Some(if negative { -raw } else { raw })
}

/// The seconds of every instrument's flow: one open second each and the closed rows waiting for a
/// commit (the `quotes` close rule).
#[derive(Debug, Default)]
pub(crate) struct FlowSeconds {
    open: BTreeMap<String, FlowRow>,
    closed_through: BTreeMap<String, i64>,
    pending: Vec<FlowRow>,
    pending_since_ns: Option<i64>,
    /// US: the instrument's last cumulative buy/sell volumes.
    cumulative: HashMap<String, (i64, i64)>,
    /// Prints that came after their second had closed.
    pub(crate) late: u64,
}

impl FlowSeconds {
    /// The side of a US print from the feed's cumulative buy/sell volumes (module doc): the step
    /// from the instrument's previous print, when exactly one side moved by the print's size.
    pub(crate) fn us_side(
        &mut self,
        instrument: &str,
        bivl: Option<i64>,
        asvl: Option<i64>,
        volume: i64,
    ) -> Option<bool> {
        let (Some(buy), Some(sell)) = (bivl, asvl) else {
            return None;
        };
        let previous = self.cumulative.insert(instrument.to_owned(), (buy, sell));
        let (pb, ps) = previous?;
        match (buy - pb, sell - ps) {
            (b, 0) if b == volume && b > 0 => Some(true),
            (0, s) if s == volume && s > 0 => Some(false),
            _ => None,
        }
    }

    /// Adds one print of `instrument` on `market` to its open second.
    pub(crate) fn observe(
        &mut self,
        instrument: &str,
        market: MarketId,
        side_source: &str,
        print: FlowPrint,
        now_ns: i64,
    ) {
        let ts = print.occurred_at_ns - print.occurred_at_ns.rem_euclid(SECOND_NS);
        if self
            .closed_through
            .get(instrument)
            .is_some_and(|closed| ts <= *closed)
        {
            self.late = self.late.saturating_add(1);
            return;
        }
        if let Some(open) = self.open.get(instrument)
            && open.ts_ns < ts
            && let Some(closed) = self.open.remove(instrument)
        {
            self.close(closed, now_ns);
        }
        if self
            .open
            .get(instrument)
            .is_some_and(|open| ts < open.ts_ns)
        {
            self.late = self.late.saturating_add(1);
            return;
        }
        let row = self
            .open
            .entry(instrument.to_owned())
            .or_insert_with(|| FlowRow {
                instrument_id: instrument.to_owned(),
                market: market.code().to_owned(),
                ts_ns: ts,
                buy_volume: 0,
                sell_volume: 0,
                other_volume: 0,
                trades: 0,
                cttr: None,
                side_source: side_source.to_owned(),
                pit_available_at_ns: print.available_at_ns,
                ingested_at_ns: print.ingested_at_ns,
                source_id: SOURCE_ID.to_owned(),
                revision: 0,
            });
        let volume = print.volume.max(0);
        match print.buy {
            Some(true) => row.buy_volume = row.buy_volume.saturating_add(volume),
            Some(false) => row.sell_volume = row.sell_volume.saturating_add(volume),
            None => row.other_volume = row.other_volume.saturating_add(volume),
        }
        row.trades = row.trades.saturating_add(1);
        if print.cttr.is_some() {
            row.cttr = print.cttr;
        }
        row.pit_available_at_ns = row.pit_available_at_ns.max(print.available_at_ns);
        row.ingested_at_ns = row.ingested_at_ns.max(print.ingested_at_ns);
    }

    /// Closes every open second ended `grace_ns` before `now_ns`, or all when `force`.
    pub(crate) fn close_due(&mut self, now_ns: i64, grace_ns: i64, force: bool) -> usize {
        let due: Vec<String> = self
            .open
            .iter()
            .filter(|(_, row)| {
                force || row.ts_ns.saturating_add(SECOND_NS).saturating_add(grace_ns) <= now_ns
            })
            .map(|(instrument, _)| instrument.clone())
            .collect();
        for instrument in &due {
            if let Some(row) = self.open.remove(instrument) {
                self.close(row, now_ns);
            }
        }
        due.len()
    }

    fn close(&mut self, row: FlowRow, now_ns: i64) {
        self.closed_through
            .insert(row.instrument_id.clone(), row.ts_ns);
        if self.pending_since_ns.is_none() {
            self.pending_since_ns = Some(now_ns);
        }
        self.pending.push(row);
    }

    pub(crate) fn pending(&self) -> usize {
        self.pending.len()
    }

    pub(crate) const fn pending_since_ns(&self) -> Option<i64> {
        self.pending_since_ns
    }

    pub(crate) fn take(&mut self) -> Vec<FlowRow> {
        self.pending_since_ns = None;
        std::mem::take(&mut self.pending)
    }
}

/// One partition's worth of closed flow rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowCommitUnit {
    /// Partition relative to the dataset (the `quotes` partition rule).
    pub partition: String,
    /// New rows, sorted by the commit key.
    pub rows: Vec<FlowRow>,
    /// Upstream provenance.
    pub source_revisions: Vec<String>,
}

/// Groups closed rows into one unit per partition of `session`.
pub(crate) fn flow_commit_units(
    rows: Vec<FlowRow>,
    session: &SessionSpec,
    buckets: u16,
    id_scheme: IdScheme,
    trade_tr: &str,
) -> Result<Vec<FlowCommitUnit>, StreamError> {
    let date = session.date_iso();
    let mut groups: BTreeMap<String, Vec<FlowRow>> = BTreeMap::new();
    for row in rows {
        let partition = quotes_partition(session.market(), date, &row.instrument_id, buckets)?;
        groups.entry(partition).or_default().push(row);
    }
    let mut source_revisions = vec![
        format!("{SOURCE_ID}:{trade_tr}:{date}"),
        stock_symbol::id_scheme_marker(id_scheme.code()),
    ];
    source_revisions.sort();
    Ok(groups
        .into_iter()
        .map(|(partition, mut rows)| {
            rows.sort_by_key(FlowRow::key);
            FlowCommitUnit {
                partition,
                rows,
                source_revisions: source_revisions.clone(),
            }
        })
        .collect())
}

fn rows_to_batch<'a>(rows: impl Iterator<Item = &'a FlowRow>) -> Result<RecordBatch, StreamError> {
    let rows: Vec<&FlowRow> = rows.collect();
    for row in &rows {
        row.check()?;
    }
    let s = |f: fn(&FlowRow) -> String| -> ArrayRef {
        Arc::new(StringArray::from(
            rows.iter().map(|r| f(r)).collect::<Vec<_>>(),
        ))
    };
    let i = |f: fn(&FlowRow) -> i64| -> ArrayRef {
        Arc::new(Int64Array::from(
            rows.iter().map(|r| f(r)).collect::<Vec<_>>(),
        ))
    };
    let columns: Vec<ArrayRef> = vec![
        s(|r| r.instrument_id.clone()),
        s(|r| r.market.clone()),
        i(|r| r.ts_ns),
        i(|r| r.buy_volume),
        i(|r| r.sell_volume),
        i(|r| r.other_volume),
        Arc::new(UInt32Array::from(
            rows.iter().map(|r| r.trades).collect::<Vec<_>>(),
        )),
        Arc::new(Int64Array::from(
            rows.iter().map(|r| r.cttr).collect::<Vec<_>>(),
        )),
        s(|r| r.side_source.clone()),
        i(|r| r.pit_available_at_ns),
        i(|r| r.ingested_at_ns),
        s(|r| r.source_id.clone()),
        Arc::new(UInt32Array::from(
            rows.iter().map(|r| r.revision).collect::<Vec<_>>(),
        )),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(trade_flow_schema_v1()),
        columns,
    )?)
}

fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<FlowRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::QuoteRow {
                reason: format!("committed flow batch has no column {name:?} of its type"),
            })
    }
    let instrument = column::<StringArray>(batch, "instrument_id")?;
    let market = column::<StringArray>(batch, "market")?;
    let ts = column::<Int64Array>(batch, "ts_ns")?;
    let buy = column::<Int64Array>(batch, "buy_volume")?;
    let sell = column::<Int64Array>(batch, "sell_volume")?;
    let other = column::<Int64Array>(batch, "other_volume")?;
    let trades = column::<UInt32Array>(batch, "trades")?;
    let cttr = column::<Int64Array>(batch, "cttr")?;
    let side = column::<StringArray>(batch, "side_source")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns")?;
    let source = column::<StringArray>(batch, "source_id")?;
    let revision = column::<UInt32Array>(batch, "revision")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for k in 0..batch.num_rows() {
        let row = FlowRow {
            instrument_id: instrument.value(k).to_owned(),
            market: market.value(k).to_owned(),
            ts_ns: ts.value(k),
            buy_volume: buy.value(k),
            sell_volume: sell.value(k),
            other_volume: other.value(k),
            trades: trades.value(k),
            cttr: (!cttr.is_null(k)).then(|| cttr.value(k)),
            side_source: side.value(k).to_owned(),
            pit_available_at_ns: available.value(k),
            ingested_at_ns: ingested.value(k),
            source_id: source.value(k).to_owned(),
            revision: revision.value(k),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of a flow partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedFlow {
    /// Generation read.
    pub generation: u64,
    /// Instant its manifest was committed.
    pub committed_at_ns: i64,
    /// Rows of every file that verified.
    pub rows: Vec<FlowRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a `trade_flow` partition; `Ok(None)` without `CURRENT`.
pub fn read_committed_flow(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedFlow>, StreamError> {
    let dir = layout::partition_dir(root, TRADE_FLOW_DATASET, partition)?;
    if layout::read_current(&dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, TRADE_FLOW_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(root, TRADE_FLOW_DATASET, partition, outcome.generation)?;
    if manifest.schema_version() != TRADE_FLOW_V1 {
        return Err(StreamError::QuoteRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads {TRADE_FLOW_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedFlow {
        generation: outcome.generation,
        committed_at_ns: manifest.committed_at_ns(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

#[derive(Debug, Default)]
struct FlowPartition {
    generation: u64,
    rows: BTreeMap<(String, i64, u32), FlowRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`FlowCommitUnit`]s, holding each partition's whole session content (the `quotes`
/// writer's snapshot and revision rules).
#[derive(Debug)]
pub struct FlowWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, FlowPartition>,
}

impl FlowWriter {
    /// Binds a writer identity to a lake root.
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> FlowWriter {
        FlowWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
        }
    }

    /// Merges a unit into its partition and commits the whole partition.
    pub fn commit(&mut self, unit: &FlowCommitUnit) -> Result<GenerationManifest, StreamError> {
        if !self.partitions.contains_key(&unit.partition) {
            let mut state = FlowPartition::default();
            if let Some(committed) = read_committed_flow(&self.root, &unit.partition)? {
                if !committed.quarantined.is_empty() {
                    return Err(StreamError::QuoteRow {
                        reason: format!(
                            "flow partition {} has files that did not verify: {}",
                            unit.partition,
                            committed.quarantined.join("; ")
                        ),
                    });
                }
                state.generation = committed.generation;
                for row in committed.rows {
                    state.rows.insert(row.key(), row);
                }
            }
            self.partitions.insert(unit.partition.clone(), state);
        }
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::QuoteRow {
                reason: format!("flow partition {} vanished after load", unit.partition),
            });
        };
        for row in &unit.rows {
            row.check()?;
            match state.rows.get(&row.key()) {
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                Some(existing) if existing.same_flow(row) => {}
                Some(_) => {
                    let next = state
                        .rows
                        .range(
                            (row.instrument_id.clone(), row.ts_ns, 0)
                                ..=(row.instrument_id.clone(), row.ts_ns, u32::MAX),
                        )
                        .map(|((_, _, revision), _)| *revision)
                        .next_back()
                        .map_or(row.revision, |top| top.saturating_add(1));
                    let mut promoted = row.clone();
                    promoted.revision = next;
                    state.rows.insert(promoted.key(), promoted);
                }
            }
        }
        for revision in &unit.source_revisions {
            state.source_revisions.insert(revision.clone());
        }
        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: TRADE_FLOW_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: TRADE_FLOW_V1,
            key_columns: &FLOW_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = 1_789_344_000_000_000_000; // 2026-09-14 09:00 KST, a whole second

    /// `session_deltas.v1` restates the side codes (stock-domain cannot read this crate): they
    /// must stay these.
    #[test]
    fn the_session_deltas_side_codes_are_the_feeds() {
        assert_eq!(
            stock_domain::canonical::SESSION_DELTA_FLOW_SIDE_SOURCES,
            [SIDE_CCLD_DVSN, SIDE_BIVL_ASVL_DELTA]
        );
    }

    fn print(offset_ms: i64, volume: i64, buy: Option<bool>, cttr: Option<i64>) -> FlowPrint {
        let at = S + offset_ms * 1_000_000;
        FlowPrint {
            occurred_at_ns: at,
            volume,
            buy,
            cttr,
            available_at_ns: at + 1_000_000,
            ingested_at_ns: at + 2_000_000,
        }
    }

    #[test]
    fn decimal_text_reads_at_its_scale() {
        assert_eq!(decimal_raw("102.35", 2), Some(10_235));
        assert_eq!(decimal_raw("  99.5 ", 2), Some(9_950));
        assert_eq!(decimal_raw("-1.234", 2), Some(-123));
        assert_eq!(decimal_raw("7", 0), Some(7));
        assert_eq!(decimal_raw("", 2), None);
        assert_eq!(decimal_raw("1.2.3", 2), None);
    }

    /// A second sums its prints by side and keeps the last 체결강도; the next second's print
    /// closes it; a print of a closed second is late, not written.
    #[test]
    fn a_second_sums_its_prints_by_side() {
        let mut seconds = FlowSeconds::default();
        seconds.observe(
            "005930",
            MarketId::Kr,
            SIDE_CCLD_DVSN,
            print(100, 10, Some(true), Some(10_100)),
            S,
        );
        seconds.observe(
            "005930",
            MarketId::Kr,
            SIDE_CCLD_DVSN,
            print(400, 4, Some(false), None),
            S,
        );
        seconds.observe(
            "005930",
            MarketId::Kr,
            SIDE_CCLD_DVSN,
            print(900, 3, None, Some(10_250)),
            S,
        );
        assert_eq!(seconds.pending(), 0);
        seconds.observe(
            "005930",
            MarketId::Kr,
            SIDE_CCLD_DVSN,
            print(1_200, 5, Some(true), None),
            S,
        );
        assert_eq!(seconds.pending(), 1);
        seconds.observe(
            "005930",
            MarketId::Kr,
            SIDE_CCLD_DVSN,
            print(500, 1, Some(true), None),
            S,
        );
        assert_eq!(seconds.late, 1);
        let rows = seconds.take();
        let row = &rows[0];
        assert_eq!(
            (
                row.ts_ns,
                row.buy_volume,
                row.sell_volume,
                row.other_volume,
                row.trades,
                row.cttr
            ),
            (S, 10, 4, 3, 3, Some(10_250))
        );
        row.check().expect("the row contract");
        assert_eq!(seconds.close_due(S, 0, true), 1);
        assert_eq!(seconds.take()[0].buy_volume, 5);
    }

    /// A US print's side is the cumulative volume that moved by its size; the first print, or a
    /// step that does not fit, has none.
    #[test]
    fn a_us_side_is_the_cumulative_step_of_the_print() {
        let mut seconds = FlowSeconds::default();
        assert_eq!(seconds.us_side("AAPL", Some(1_000), Some(800), 100), None);
        assert_eq!(
            seconds.us_side("AAPL", Some(1_100), Some(800), 100),
            Some(true)
        );
        assert_eq!(
            seconds.us_side("AAPL", Some(1_100), Some(850), 50),
            Some(false)
        );
        assert_eq!(seconds.us_side("AAPL", Some(1_200), Some(900), 100), None);
        assert_eq!(seconds.us_side("AAPL", None, Some(900), 100), None);
    }

    /// Committed rows read back; the same second committed again with another flow becomes the
    /// next revision.
    #[test]
    fn the_writer_commits_a_snapshot_and_reads_it_back() {
        let root =
            std::env::temp_dir().join(format!("stock-stream-flow-{}-{}", std::process::id(), S));
        let session =
            SessionSpec::resolve(MarketId::Kr, "2026-09-14", true, false).expect("session");
        let mut seconds = FlowSeconds::default();
        seconds.observe(
            "005930",
            MarketId::Kr,
            SIDE_CCLD_DVSN,
            print(100, 10, Some(true), Some(10_100)),
            S,
        );
        seconds.close_due(S, 0, true);
        let units = flow_commit_units(seconds.take(), &session, 16, IdScheme::Raw, "H0STCNT0")
            .expect("units");
        let mut writer = FlowWriter::new(&root, "test");
        writer.commit(&units[0]).expect("commit");
        let mut restated = units[0].clone();
        restated.rows[0].buy_volume = 11;
        writer.commit(&restated).expect("commit");
        let read = read_committed_flow(&root, &units[0].partition)
            .expect("read")
            .expect("committed");
        let revisions: Vec<(u32, i64)> = read
            .rows
            .iter()
            .map(|r| (r.revision, r.buy_volume))
            .collect();
        assert_eq!(revisions, vec![(0, 10), (1, 11)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
