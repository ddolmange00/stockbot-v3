//! Large prints off the realtime socket — the `trade_prints_large` dataset
//! (`trade_prints_large.v1`, `plan/impl/DESK-1018.md` §5.2, f1 2026-10-18): the desk's intraday
//! flow panel (대량체결 tape and the buy − sell count) reads it.
//!
//! ```text
//!  Trade frame ─▶ (the bar path and crate::flow, unchanged) ─▶ LargePrints::observe
//!                                                                   │ amount ≥ the rule
//!                                                                   ▼
//!             LargePrintCommitUnit ─▶ LargePrintWriter (beside crate::flow's, in QuoteWriter)
//!                  lake/canonical/trade_prints_large/market=KR/tf=S1/date=…/bucket=NN
//! ```
//!
//! `trade_flow.v1` (`crate::flow`) sums a second's prints and so cannot say which one was large;
//! this keeps the print itself, only when it is large:
//!
//! # The rule (`[U]`, DESK-1018 §6.1)
//!
//! A print's amount = its price × its size, exact (no float). It is large when
//!
//! * `FLOOR` — the amount is at least [`floor_of`] its market: KR ₩100,000,000, US $200,000; or
//! * `RELATIVE` — the instrument has [`RELATIVE_MIN_PRINTS`] or more prints this session in this
//!   process, and the amount is at least [`RELATIVE_MULTIPLE`] × their mean amount so far (every
//!   print before it counts in the mean, the ones that were not large too).
//!
//! The relative half is a session-so-far mean, not the 20-session mean DESK-1018 §5.2 first named:
//! the socket keeps no print history across sessions (`trade_flow` is not yet in the installed
//! lake, 10-18), so the mean a print is judged against is what this process saw today — every row
//! states it (`session_prints`, `session_mean_amount`), so a reader can apply a stricter rule. A
//! fixed floor alone would make every print of a large cap large and none of a small cap (Moomoo's
//! OpenAPI uses the same 10× shape on the prior month's mean; Kiwoom 0190 a fixed per-print floor).
//!
//! # A row
//!
//! Key (`instrument_id`, `ts_ns`, `price`, `qty`, `revision`): `ts_ns` = the print's event time;
//! `price` and `amount` decimal strings at the frame's own price scale; `qty` shares; `side`
//! `BUY` · `SELL` · `NONE` with `side_source` (`CCLD_DVSN` — KRX `H0STCNT0`'s own aggressor code;
//! `BIVL_ASVL_DELTA` — US `HDFSCNT0`'s cumulative step, `[U]`, `crate::flow`); `rule` `FLOOR` or
//! `RELATIVE` (the floor wins when both hold); the PIT clocks of the frame. Two identical prints at
//! the same instant are one row (the socket's dedup already dropped resends). Only instruments the
//! socket carries (the HOT set) have rows — a REST-polled instrument has none, and the desk names
//! that as `NOT_STREAMED`, never as "no large print".
//!
//! # Layout
//!
//! The `quotes` partitions (`market=<M>/tf=S1/date=<D>/bucket=<NN>`, the instrument's bucket), a
//! snapshot generation per commit, a published row never overwritten — the `crate::flow` rules.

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
use stock_lake::schema::trade_prints_large_schema_v1;
pub use stock_lake::schema::{TRADE_PRINTS_LARGE_DATASET, TRADE_PRINTS_LARGE_V1};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::pipeline::SOURCE_ID;
use crate::quotes::quotes_partition;

/// The commit key of a `trade_prints_large` row.
pub const LARGE_PRINT_COMMIT_KEY: [&str; 5] =
    ["instrument_id", "ts_ns", "price", "qty", "revision"];
/// Prints of the session before the relative rule applies (`[U]`).
pub const RELATIVE_MIN_PRINTS: u64 = 200;
/// The relative rule's multiple of the session's mean amount (`[U]`).
pub const RELATIVE_MULTIPLE: i128 = 10;

/// The floor of `market` in whole currency units (`[U]`): KR ₩100,000,000, US $200,000.
pub const fn floor_of(market: MarketId) -> i128 {
    match market {
        MarketId::Kr => 100_000_000,
        MarketId::Us => 200_000,
    }
}

/// One print as the pipeline read it (the caller read the side).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Print {
    /// The print's event time.
    pub occurred_at_ns: i64,
    /// Its price, raw at `price_scale`.
    pub price_raw: i64,
    /// The price's scale (the frame's own).
    pub price_scale: u8,
    /// Its size in shares.
    pub qty: i64,
    /// Buy-initiated (`Some(true)`), sell-initiated (`Some(false)`) or no side (`None`).
    pub buy: Option<bool>,
    /// When it became knowable to us.
    pub available_at_ns: i64,
    /// When this process received it.
    pub ingested_at_ns: i64,
}

/// One large print (module doc, "A row").
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LargePrintRow {
    /// Instrument identity, in the pipeline's id scheme.
    pub instrument_id: String,
    /// Market code.
    pub market: String,
    /// The print's event time.
    pub ts_ns: i64,
    /// Price, a decimal string at the frame's price scale.
    pub price: String,
    /// Size in shares.
    pub qty: i64,
    /// Price × size, a decimal string at the price scale.
    pub amount: String,
    /// `BUY` · `SELL` · `NONE`.
    pub side: String,
    /// How the side was read (`crate::flow::SIDE_CCLD_DVSN` / `SIDE_BIVL_ASVL_DELTA`).
    pub side_source: String,
    /// `FLOOR` or `RELATIVE`.
    pub rule: String,
    /// The instrument's prints this session in this process, this one included.
    pub session_prints: i64,
    /// Their mean amount before this print, a decimal string at the price scale; `None` for the
    /// first print.
    pub session_mean_amount: Option<String>,
    /// When it became knowable.
    pub pit_available_at_ns: i64,
    /// When this process received it.
    pub ingested_at_ns: i64,
    /// The pipeline's source id.
    pub source_id: String,
    /// `0` on first commit, `+1` per correction appended over a published row.
    pub revision: u32,
}

/// The commit key of a row.
pub type LargePrintKey = (String, i64, String, i64, u32);

impl LargePrintRow {
    /// The commit key.
    pub fn key(&self) -> LargePrintKey {
        (
            self.instrument_id.clone(),
            self.ts_ns,
            self.price.clone(),
            self.qty,
            self.revision,
        )
    }

    /// The row contract: a known market, a positive size, decimal price and amount, a known side,
    /// side source and rule, a named source, the PIT order `ts <= available <= ingested`.
    ///
    /// # Errors
    ///
    /// [`StreamError::LargePrintRow`] naming the broken rule.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::LargePrintRow {
                reason: format!(
                    "{} at {} revision {}: {reason}",
                    self.instrument_id, self.ts_ns, self.revision
                ),
            })
        };
        if MarketId::from_code(&self.market).is_err() {
            return refuse(format!("{:?} is not a market", self.market));
        }
        if self.instrument_id.trim().is_empty() {
            return refuse("the instrument must be named".to_string());
        }
        if self.qty <= 0 {
            return refuse(format!("size {} is not positive", self.qty));
        }
        for (name, value) in [("price", &self.price), ("amount", &self.amount)] {
            if !is_decimal(value) {
                return refuse(format!("{name} {value:?} is not a decimal"));
            }
        }
        if let Some(mean) = &self.session_mean_amount
            && !is_decimal(mean)
        {
            return refuse(format!("mean {mean:?} is not a decimal"));
        }
        if !["BUY", "SELL", "NONE"].contains(&self.side.as_str()) {
            return refuse(format!("side {:?}", self.side));
        }
        if ![
            crate::flow::SIDE_CCLD_DVSN,
            crate::flow::SIDE_BIVL_ASVL_DELTA,
        ]
        .contains(&self.side_source.as_str())
        {
            return refuse(format!("side source {:?}", self.side_source));
        }
        if !["FLOOR", "RELATIVE"].contains(&self.rule.as_str()) {
            return refuse(format!("rule {:?}", self.rule));
        }
        if self.session_prints <= 0 {
            return refuse("a large print is one of the session's prints".to_string());
        }
        if self.source_id.trim().is_empty() {
            return refuse("the source must be named".to_string());
        }
        if self.ts_ns > self.pit_available_at_ns || self.pit_available_at_ns > self.ingested_at_ns {
            return refuse(format!(
                "clocks {} / {} / {} break ts <= available <= ingested",
                self.ts_ns, self.pit_available_at_ns, self.ingested_at_ns
            ));
        }
        Ok(())
    }

    /// Whether two rows state the same print: everything but the delivery clocks and the
    /// revision. Destructured so a column added later fails to compile here.
    pub fn same_observation(&self, other: &LargePrintRow) -> bool {
        let Self {
            instrument_id,
            market,
            ts_ns,
            price,
            qty,
            amount,
            side,
            side_source,
            rule,
            session_prints,
            session_mean_amount,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision: _,
        } = self;
        instrument_id == &other.instrument_id
            && market == &other.market
            && ts_ns == &other.ts_ns
            && price == &other.price
            && qty == &other.qty
            && amount == &other.amount
            && side == &other.side
            && side_source == &other.side_source
            && rule == &other.rule
            && session_prints == &other.session_prints
            && session_mean_amount == &other.session_mean_amount
            && source_id == &other.source_id
    }
}

fn is_decimal(text: &str) -> bool {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    !whole.is_empty()
        && whole.bytes().all(|b| b.is_ascii_digit())
        && (text.find('.').is_none()
            || (!frac.is_empty() && frac.bytes().all(|b| b.is_ascii_digit())))
}

/// `raw` at `scale` as a decimal string (`12345`, 2 → `123.45`); `raw` is never negative here.
pub fn decimal(raw: i128, scale: u8) -> String {
    let digits = raw.max(0).to_string();
    if scale == 0 {
        return digits;
    }
    let scale = usize::from(scale);
    let padded = format!("{digits:0>width$}", width = scale + 1);
    let (whole, frac) = padded.split_at(padded.len() - scale);
    format!("{whole}.{frac}")
}

/// Per instrument, the session's print count and amount sum (raw at the instrument's price scale).
#[derive(Debug, Default, Clone, Copy)]
struct Tally {
    prints: u64,
    amount_sum: i128,
    scale: u8,
}

/// The session's large prints, waiting for a commit (the flow batch rule).
#[derive(Debug, Default)]
pub(crate) struct LargePrints {
    tallies: HashMap<String, Tally>,
    pending: Vec<LargePrintRow>,
    pending_since_ns: Option<i64>,
    /// Prints whose price scale changed within the session (the tally restarts).
    pub(crate) rescaled: u64,
}

impl LargePrints {
    /// Adds one print of `instrument` on `market`; a large one waits for the next commit.
    pub(crate) fn observe(
        &mut self,
        instrument: &str,
        market: MarketId,
        side_source: &str,
        print: Print,
        now_ns: i64,
    ) {
        if print.qty <= 0 || print.price_raw <= 0 {
            return;
        }
        let amount = i128::from(print.price_raw) * i128::from(print.qty);
        let tally = self.tallies.entry(instrument.to_owned()).or_insert(Tally {
            prints: 0,
            amount_sum: 0,
            scale: print.price_scale,
        });
        if tally.scale != print.price_scale {
            *tally = Tally {
                prints: 0,
                amount_sum: 0,
                scale: print.price_scale,
            };
            self.rescaled = self.rescaled.saturating_add(1);
        }
        let mean_before = (tally.prints > 0).then(|| tally.amount_sum / i128::from(tally.prints));
        let unit = 10_i128.pow(u32::from(print.price_scale));
        let floor = floor_of(market) * unit;
        let relative = tally.prints >= RELATIVE_MIN_PRINTS
            && mean_before.is_some_and(|mean| mean > 0 && amount >= mean * RELATIVE_MULTIPLE);
        tally.prints += 1;
        tally.amount_sum = tally.amount_sum.saturating_add(amount);
        let rule = if amount >= floor {
            "FLOOR"
        } else if relative {
            "RELATIVE"
        } else {
            return;
        };
        let side = match print.buy {
            Some(true) => "BUY",
            Some(false) => "SELL",
            None => "NONE",
        };
        let row = LargePrintRow {
            instrument_id: instrument.to_owned(),
            market: market.code().to_owned(),
            ts_ns: print.occurred_at_ns,
            price: decimal(i128::from(print.price_raw), print.price_scale),
            qty: print.qty,
            amount: decimal(amount, print.price_scale),
            side: side.to_owned(),
            side_source: side_source.to_owned(),
            rule: rule.to_owned(),
            session_prints: i64::try_from(tally.prints).unwrap_or(i64::MAX),
            session_mean_amount: mean_before.map(|mean| decimal(mean, print.price_scale)),
            pit_available_at_ns: print.available_at_ns,
            ingested_at_ns: print.ingested_at_ns,
            source_id: SOURCE_ID.to_owned(),
            revision: 0,
        };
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

    pub(crate) fn take(&mut self) -> Vec<LargePrintRow> {
        self.pending_since_ns = None;
        std::mem::take(&mut self.pending)
    }
}

/// One partition's worth of large prints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LargePrintCommitUnit {
    /// Partition relative to the dataset (the `quotes` partition rule).
    pub partition: String,
    /// New rows, sorted by the commit key.
    pub rows: Vec<LargePrintRow>,
    /// Upstream provenance.
    pub source_revisions: Vec<String>,
}

/// Groups rows into one unit per partition of `session`.
///
/// # Errors
///
/// A partition that cannot be placed.
pub fn large_print_commit_units(
    rows: Vec<LargePrintRow>,
    session: &SessionSpec,
    buckets: u16,
    id_scheme: IdScheme,
    trade_tr: &str,
) -> Result<Vec<LargePrintCommitUnit>, StreamError> {
    let date = session.date_iso();
    let mut groups: BTreeMap<String, Vec<LargePrintRow>> = BTreeMap::new();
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
            rows.sort_by_key(LargePrintRow::key);
            LargePrintCommitUnit {
                partition,
                rows,
                source_revisions: source_revisions.clone(),
            }
        })
        .collect())
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a LargePrintRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut id = Vec::with_capacity(count);
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut price = Vec::with_capacity(count);
    let mut qty = Vec::with_capacity(count);
    let mut amount = Vec::with_capacity(count);
    let mut side = Vec::with_capacity(count);
    let mut side_source = Vec::with_capacity(count);
    let mut rule = Vec::with_capacity(count);
    let mut prints = Vec::with_capacity(count);
    let mut mean = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        id.push(row.instrument_id.clone());
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        price.push(row.price.clone());
        qty.push(row.qty);
        amount.push(row.amount.clone());
        side.push(row.side.clone());
        side_source.push(row.side_source.clone());
        rule.push(row.rule.clone());
        prints.push(row.session_prints);
        mean.push(row.session_mean_amount.clone());
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(id)),
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(StringArray::from(price)),
        Arc::new(Int64Array::from(qty)),
        Arc::new(StringArray::from(amount)),
        Arc::new(StringArray::from(side)),
        Arc::new(StringArray::from(side_source)),
        Arc::new(StringArray::from(rule)),
        Arc::new(Int64Array::from(prints)),
        Arc::new(StringArray::from(mean)),
        Arc::new(Int64Array::from(available)),
        Arc::new(Int64Array::from(ingested)),
        Arc::new(StringArray::from(source)),
        Arc::new(UInt32Array::from(revision)),
    ];
    Ok(RecordBatch::try_new(
        Arc::new(trade_prints_large_schema_v1()),
        columns,
    )?)
}

/// The rows of a committed batch, each checked against the row contract.
///
/// # Errors
///
/// A missing column or a row that breaks the contract.
pub fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<LargePrintRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::LargePrintRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let id = column::<StringArray>(batch, "instrument_id", "Utf8")?;
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let price = column::<StringArray>(batch, "price", "Utf8")?;
    let qty = column::<Int64Array>(batch, "qty", "Int64")?;
    let amount = column::<StringArray>(batch, "amount", "Utf8")?;
    let side = column::<StringArray>(batch, "side", "Utf8")?;
    let side_source = column::<StringArray>(batch, "side_source", "Utf8")?;
    let rule = column::<StringArray>(batch, "rule", "Utf8")?;
    let prints = column::<Int64Array>(batch, "session_prints", "Int64")?;
    let mean = column::<StringArray>(batch, "session_mean_amount", "Utf8")?;
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let row = LargePrintRow {
            instrument_id: id.value(index).to_string(),
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            price: price.value(index).to_string(),
            qty: qty.value(index),
            amount: amount.value(index).to_string(),
            side: side.value(index).to_string(),
            side_source: side_source.value(index).to_string(),
            rule: rule.value(index).to_string(),
            session_prints: prints.value(index),
            session_mean_amount: (!mean.is_null(index)).then(|| mean.value(index).to_string()),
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

/// One committed generation of a `trade_prints_large` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedLargePrints {
    /// Generation that was read.
    pub generation: u64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<LargePrintRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of a `trade_prints_large` partition; `Ok(None)` without
/// `CURRENT`.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_large_prints(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedLargePrints>, StreamError> {
    let dir = layout::partition_dir(root, TRADE_PRINTS_LARGE_DATASET, partition)?;
    if layout::read_current(&dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, TRADE_PRINTS_LARGE_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(
        root,
        TRADE_PRINTS_LARGE_DATASET,
        partition,
        outcome.generation,
    )?;
    if manifest.schema_version() != TRADE_PRINTS_LARGE_V1 {
        return Err(StreamError::LargePrintRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads \
                 {TRADE_PRINTS_LARGE_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedLargePrints {
        generation: outcome.generation,
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

#[derive(Debug, Default)]
struct LargePartition {
    generation: u64,
    rows: BTreeMap<LargePrintKey, LargePrintRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`LargePrintCommitUnit`]s, holding each touched partition (the `crate::flow` writer's
/// rules: a snapshot generation seeded from the committed one, a published row never overwritten).
#[derive(Debug)]
pub struct LargePrintWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, LargePartition>,
    promotions: u64,
}

impl LargePrintWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> LargePrintWriter {
        LargePrintWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
            promotions: 0,
        }
    }

    /// Rows appended as a new revision instead of overwriting a published one.
    pub const fn promotions(&self) -> u64 {
        self.promotions
    }

    /// Merges a unit into its partition and commits the whole partition.
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a partially readable committed generation, a lake failure.
    pub fn commit(
        &mut self,
        unit: &LargePrintCommitUnit,
    ) -> Result<GenerationManifest, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::LargePrintRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        for row in &unit.rows {
            row.check()?;
            let (id, ts, price, qty, _) = row.key();
            let top = state
                .rows
                .range((id.clone(), ts, price.clone(), qty, 0)..=(id, ts, price, qty, u32::MAX))
                .next_back()
                .map(|(_, held)| held);
            match top {
                None => {
                    state.rows.insert(row.key(), row.clone());
                }
                Some(held) if held.same_observation(row) => {}
                Some(held) => {
                    let next = LargePrintRow {
                        revision: held.revision.saturating_add(1),
                        ..row.clone()
                    };
                    self.promotions = self.promotions.saturating_add(1);
                    state.rows.insert(next.key(), next);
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
            dataset: TRADE_PRINTS_LARGE_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: TRADE_PRINTS_LARGE_V1,
            key_columns: &LARGE_PRINT_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(manifest)
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = LargePartition::default();
        if let Some(committed) = read_committed_large_prints(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::LargePrintRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); recover \
                         it before writing into it",
                        committed.generation,
                        committed.quarantined.len()
                    ),
                });
            }
            state.generation = committed.generation;
            state
                .source_revisions
                .extend(committed.source_revisions.iter().cloned());
            for row in committed.rows {
                state.rows.insert(row.key(), row);
            }
        }
        self.partitions.insert(partition.to_string(), state);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(price_raw: i64, qty: i64, at: i64) -> Print {
        Print {
            occurred_at_ns: at,
            price_raw,
            price_scale: 0,
            qty,
            buy: Some(true),
            available_at_ns: at,
            ingested_at_ns: at,
        }
    }

    #[test]
    fn the_floor_is_exact_and_market_specific() {
        let mut large = LargePrints::default();
        // ₩71,200 × 1,404 = ₩99,964,800 < ₩100,000,000; × 1,405 = ₩100,036,000.
        large.observe(
            "005930",
            MarketId::Kr,
            crate::flow::SIDE_CCLD_DVSN,
            print(71_200, 1_404, 1),
            1,
        );
        assert_eq!(large.pending(), 0);
        large.observe(
            "005930",
            MarketId::Kr,
            crate::flow::SIDE_CCLD_DVSN,
            print(71_200, 1_405, 2),
            2,
        );
        let rows = large.take();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            (rows[0].amount.as_str(), rows[0].rule.as_str()),
            ("100036000", "FLOOR")
        );
        assert_eq!(rows[0].session_prints, 2);
        assert_eq!(rows[0].session_mean_amount.as_deref(), Some("99964800"));
        assert!(rows[0].check().is_ok());
        // US $250.10 × 800 = $200,080 at scale 2.
        let us = Print {
            price_scale: 2,
            ..print(25_010, 800, 3)
        };
        large.observe(
            "NVDA",
            MarketId::Us,
            crate::flow::SIDE_BIVL_ASVL_DELTA,
            us,
            3,
        );
        let rows = large.take();
        assert_eq!(rows[0].amount, "200080.00");
        assert_eq!(rows[0].price, "250.10");
    }

    #[test]
    fn the_relative_rule_needs_the_minimum_prints_and_ten_times_the_mean() {
        let mut large = LargePrints::default();
        for at in 0..RELATIVE_MIN_PRINTS as i64 {
            // ₩1,000 × 10 = ₩10,000 each.
            large.observe(
                "123456",
                MarketId::Kr,
                crate::flow::SIDE_CCLD_DVSN,
                print(1_000, 10, at),
                at,
            );
        }
        assert_eq!(large.pending(), 0);
        // ₩99,000 < 10 × the mean ₩10,000: not large — and it joins the mean (now ₩10,442 over 201).
        large.observe(
            "123456",
            MarketId::Kr,
            crate::flow::SIDE_CCLD_DVSN,
            print(1_000, 99, 900),
            900,
        );
        assert_eq!(large.pending(), 0);
        large.observe(
            "123456",
            MarketId::Kr,
            crate::flow::SIDE_CCLD_DVSN,
            print(1_000, 104, 901),
            901,
        );
        // ₩104,000 < 10 × ₩10,442 = ₩104,420: the sub-threshold print raised the bar.
        assert_eq!(large.pending(), 0);
        large.observe(
            "123456",
            MarketId::Kr,
            crate::flow::SIDE_CCLD_DVSN,
            print(1_000, 120, 902),
            902,
        );
        // Mean now ₩2,203,000 / 202 = ₩10,905 → bar ₩109,050; ₩120,000 clears it.
        let rows = large.take();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].rule, "RELATIVE");
        assert_eq!(rows[0].session_prints, 203);
    }

    #[test]
    fn decimals_and_the_row_contract() {
        assert_eq!(decimal(5, 2), "0.05");
        assert_eq!(decimal(12_345, 2), "123.45");
        assert_eq!(decimal(7, 0), "7");
        assert!(is_decimal("0.05") && is_decimal("7") && !is_decimal("1.") && !is_decimal("-1"));
        let mut large = LargePrints::default();
        large.observe(
            "005930",
            MarketId::Kr,
            crate::flow::SIDE_CCLD_DVSN,
            print(200_000, 600, 5),
            5,
        );
        let row = large.take().remove(0);
        assert!(
            LargePrintRow {
                side: "UP".into(),
                ..row.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            LargePrintRow {
                qty: 0,
                ..row.clone()
            }
            .check()
            .is_err()
        );
        assert!(
            LargePrintRow {
                ingested_at_ns: 4,
                ..row
            }
            .check()
            .is_err()
        );
    }
}
