//! KR intraday investor flow of the instruments the REST tape follows — the `investor_intraday`
//! dataset (`investor_intraday.v1`, `plan/impl/DESK-1018.md` §5.1, f1 2026-10-18): the desk's
//! intraday flow panel and the story score's flow inputs read it.
//!
//! ```text
//!  investor_intraday::run ── every INVESTOR_POLL_PERIOD ── per target, three KIS TRs
//!     │  (the ranking poll's client: one pacer)               (the ranking poll's key)
//!     ▼
//!  lake/canonical/investor_intraday/market=KR/tf=S1/date=…/bucket=00 ◀── InvestorIntradayWriter
//! ```
//!
//! # What is asked (KIS official examples, `koreainvestment/open-trading-api` `examples_llm/
//! domestic_stock`, read 2026-10-18)
//!
//! KIS has **no per-stock "investor type by time slice" TR** (the 334-API catalogue, read
//! 2026-10-18). What it has intraday, per stock, and what this poll asks:
//!
//! | source | TR | path | answer rows | kept |
//! |---|---|---|---|---|
//! | [`InvestorSource::Estimate`] | `HHPTJ04160200` 종목별 외인기관 추정가집계 | `/quotations/investor-trend-estimate` (`MKSC_SHRN_ISCD`) | one per input slot `bsop_hour_gb` (the brokers' intraday input, four or five a day — provisional, not the exchange's final count) | `frgn_fake_ntby_qty` → investor `FOREIGN`, `orgn_fake_ntby_qty` → `INSTITUTION`, `sum_fake_ntby_qty` → `SUM`: net shares |
//! | [`InvestorSource::ForeignMember`] | `FHKST644400C0` 종목별 외국계 순매수추이 | `/quotations/frgnmem-pchs-trend` (`FID_COND_MRKT_DIV_CODE=J`, `FID_INPUT_ISCD`, `FID_INPUT_ISCD_2=99999`) | one per `bsop_hour` | investor `FOREIGN_MEMBER`: `frgn_seln_vol` sell, `frgn_shnu_vol` buy, `glob_ntby_qty` net, `frgn_ntby_qty_icdc` net change — shares through foreign brokers, not the exchange's foreign-investor count |
//! | [`InvestorSource::Program`] | `FHPPG04650101` 종목별 프로그램매매추이(체결) | `/quotations/program-trade-by-stock` (`FID_COND_MRKT_DIV_CODE=J`, `FID_INPUT_ISCD`) | one per `bsop_hour` | investor `PROGRAM`: `whol_smtn_seln_vol`/`_shnu_vol`/`_ntby_qty`, `whol_smtn_seln_tr_pbmn`/`_shnu_tr_pbmn`/`_ntby_tr_pbmn`, `whol_ntby_vol_icdc`, `whol_ntby_tr_pbmn_icdc` |
//!
//! Every row also keeps the answer's `stck_prpr` and `acml_vol` of its slot when it carries them.
//! The values are kept **verbatim** (trimmed, `NULL` when absent or blank — never a `0`). The
//! examples do not state the amounts' unit; the stored rows show it is 원 (KRW): on the
//! 2026-10-23 session's 108,010 program rows with over 1,000 shares bought, amount ÷ shares ÷ the
//! row's `stck_prpr` has median 0.999, all within 0.8–1.25 (measured 2026-10-25 — the desk's
//! `surface_http::analysis::flow_intraday` serves them as won). The market-level
//! `FHPTJ04030000` (시장별 투자자 by time) is not polled yet: its market and sector codes are only
//! the example's `999`/`S001`, unverified.
//!
//! # Targets and pace
//!
//! The REST tape's KR targets in its own order (the runner's held lots, working orders and
//! candidates nearest their trigger first — `crate::collector::tape_targets`), at most
//! [`MAX_TARGETS`] (`[U]`, DESK-1018 §6.1): three calls a target a sweep, a sweep every
//! [`INVESTOR_POLL_PERIOD`] (`[U]` 5 min) of the regular session — 60 targets = 0.6 calls a second
//! of the ranking key. US: no source exists (DESK-1018 §2.4 parity table), so no US poll.
//!
//! # What a row says
//!
//! Key `(instrument_id, source, slot, investor, revision)`. `slot` = the answer's `bsop_hour`
//! (`HHMMSS`) or, for the estimate, its input code `bsop_hour_gb`. `ts_ns` = the session date's
//! exchange-local midnight + `bsop_hour` (never after the receipt — a slot stamped later than its
//! receipt is a clock skew and is set to the receipt); for the estimate, whose slot is no clock,
//! the receipt. `pit_available_at_ns` = `ingested_at_ns` = the receipt. The same slot answered
//! again with the same values is no new row; with other values (the current slot still filling,
//! a broker correcting its input) it is the next revision with its own receipt, so a reader at
//! decision time `t` takes, per key, the highest revision received by `t`.
//!
//! # Layout
//!
//! One partition per KR session, `market=KR/tf=S1/date=<D>/bucket=00` (the ranking and index
//! polls' shape — the collector's lake GC keeps its generations bounded), each commit the whole day
//! so far (a snapshot generation, a published row never overwritten).

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arrow::array::{Array, ArrayRef, Int64Array, RecordBatch, StringArray, UInt32Array};
use serde::Serialize;
use serde_json::Value;
use stock_domain::market::MarketId;
use stock_lake::commit::{CommitRequest, commit_partition_recovering};
use stock_lake::layout;
use stock_lake::manifest::GenerationManifest;
use stock_lake::reader::{
    GenerationFiles, StringEq, Verify, read_files_where, read_manifest_at, read_partition,
};
use stock_lake::schema::investor_intraday_schema_v1;
pub use stock_lake::schema::{INVESTOR_INTRADAY_DATASET, INVESTOR_INTRADAY_V1};
use tokio::sync::{mpsc, watch};

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::quotes::quotes_partition;
use crate::tape::{QuoteApi, TAPE_SOURCE_ID, TapeClass, TapeEvent, TapeTarget, regular_hours};

/// The commit key of `investor_intraday.v1`.
pub const INVESTOR_INTRADAY_COMMIT_KEY: [&str; 5] =
    ["instrument_id", "source", "slot", "investor", "revision"];
/// Source of every row: the collector's REST.
pub const INVESTOR_SOURCE_ID: &str = TAPE_SOURCE_ID;
/// The interval between sweep starts (`[U]`, DESK-1018 §6.1).
pub const INVESTOR_POLL_PERIOD: Duration = Duration::from_secs(300);
/// The most targets a sweep asks (`[U]`, DESK-1018 §6.1): the tape's head.
pub const MAX_TARGETS: usize = 60;
/// `HHPTJ04160200` 종목별 외인기관 추정가집계.
pub const ESTIMATE_ENDPOINT: (&str, &str) = (
    "/uapi/domestic-stock/v1/quotations/investor-trend-estimate",
    "HHPTJ04160200",
);
/// `FHKST644400C0` 종목별 외국계 순매수추이.
pub const FOREIGN_MEMBER_ENDPOINT: (&str, &str) = (
    "/uapi/domestic-stock/v1/quotations/frgnmem-pchs-trend",
    "FHKST644400C0",
);
/// `FHPPG04650101` 종목별 프로그램매매추이(체결).
pub const PROGRAM_ENDPOINT: (&str, &str) = (
    "/uapi/domestic-stock/v1/quotations/program-trade-by-stock",
    "FHPPG04650101",
);
/// The single bucket of the day's partition.
const BUCKETS: u16 = 1;
/// The key the day's partition is placed by (one partition a day).
const PARTITION_KEY: &str = "INVESTOR_INTRADAY";
const SECOND_NS: i64 = 1_000_000_000;

/// Which TR a row came from (module doc, "What is asked").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum InvestorSource {
    /// `HHPTJ04160200`: the brokers' provisional foreign / institution input.
    Estimate,
    /// `FHKST644400C0`: shares through foreign brokers.
    ForeignMember,
    /// `FHPPG04650101`: program trading.
    Program,
}

impl InvestorSource {
    /// The column value.
    pub const fn code(self) -> &'static str {
        match self {
            InvestorSource::Estimate => "ESTIMATE",
            InvestorSource::ForeignMember => "FOREIGN_MEMBER",
            InvestorSource::Program => "PROGRAM",
        }
    }

    /// The source of a column value.
    pub fn from_code(code: &str) -> Option<InvestorSource> {
        [
            InvestorSource::Estimate,
            InvestorSource::ForeignMember,
            InvestorSource::Program,
        ]
        .into_iter()
        .find(|source| source.code() == code)
    }

    /// The investor values a row of this source may name.
    pub const fn investors(self) -> &'static [&'static str] {
        match self {
            InvestorSource::Estimate => &["FOREIGN", "INSTITUTION", "SUM"],
            InvestorSource::ForeignMember => &["FOREIGN_MEMBER"],
            InvestorSource::Program => &["PROGRAM"],
        }
    }

    /// The TR asked.
    pub const fn endpoint(self) -> (&'static str, &'static str) {
        match self {
            InvestorSource::Estimate => ESTIMATE_ENDPOINT,
            InvestorSource::ForeignMember => FOREIGN_MEMBER_ENDPOINT,
            InvestorSource::Program => PROGRAM_ENDPOINT,
        }
    }
}

/// One slot of one investor of one instrument (module doc, "What a row says").
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InvestorIntradayRow {
    /// Market code (`KR`).
    pub market: String,
    /// The slot's instant (module doc).
    pub ts_ns: i64,
    /// The six-digit KR code.
    pub instrument_id: String,
    /// [`InvestorSource::code`].
    pub source: String,
    /// `bsop_hour` (`HHMMSS`) or the estimate's `bsop_hour_gb`.
    pub slot: String,
    /// One of [`InvestorSource::investors`].
    pub investor: String,
    /// `stck_prpr` of the slot, verbatim.
    pub price: Option<String>,
    /// `acml_vol` of the slot, verbatim.
    pub cumulative_volume: Option<String>,
    /// Shares sold, verbatim.
    pub sell_qty: Option<String>,
    /// Shares bought, verbatim.
    pub buy_qty: Option<String>,
    /// Net shares bought, verbatim.
    pub net_qty: Option<String>,
    /// Net shares' change from the slot before, verbatim.
    pub net_qty_change: Option<String>,
    /// Amount sold, verbatim (원 — measured, module doc).
    pub sell_amount: Option<String>,
    /// Amount bought, verbatim.
    pub buy_amount: Option<String>,
    /// Net amount bought, verbatim.
    pub net_amount: Option<String>,
    /// Net amount's change from the slot before, verbatim.
    pub net_amount_change: Option<String>,
    /// When the value became knowable: the receipt.
    pub pit_available_at_ns: i64,
    /// When this process received the answer.
    pub ingested_at_ns: i64,
    /// Always [`INVESTOR_SOURCE_ID`] here.
    pub source_id: String,
    /// `0` on first commit, `+1` per changed answer of the same key.
    pub revision: u32,
}

/// The commit key of a row.
pub type InvestorKey = (String, String, String, String, u32);

impl InvestorIntradayRow {
    /// The commit key: `(instrument_id, source, slot, investor, revision)`.
    pub fn key(&self) -> InvestorKey {
        (
            self.instrument_id.clone(),
            self.source.clone(),
            self.slot.clone(),
            self.investor.clone(),
            self.revision,
        )
    }

    /// The `investor_intraday.v1` row contract: KR, a six-digit code, a known source and one of
    /// its investors, a non-blank slot (`HHMMSS` for a timed source), a named source id, the PIT
    /// order `ts <= available <= ingested`, every value absent or a non-blank trimmed string, and
    /// at least one of the net values present.
    ///
    /// # Errors
    ///
    /// [`StreamError::InvestorIntradayRow`] naming the broken rule.
    pub fn check(&self) -> Result<(), StreamError> {
        let refuse = |reason: String| -> Result<(), StreamError> {
            Err(StreamError::InvestorIntradayRow {
                reason: format!(
                    "{} {} {} {} revision {}: {reason}",
                    self.instrument_id, self.source, self.slot, self.investor, self.revision
                ),
            })
        };
        if MarketId::from_code(&self.market).ok() != Some(MarketId::Kr) {
            return refuse(format!("{:?} is not KR — no US source exists", self.market));
        }
        if self.instrument_id.len() != 6
            || !self
                .instrument_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric())
        {
            return refuse(format!("{:?} is not a KR code", self.instrument_id));
        }
        let Some(source) = InvestorSource::from_code(&self.source) else {
            return refuse(format!("{:?} is not a source", self.source));
        };
        if !source.investors().contains(&self.investor.as_str()) {
            return refuse(format!(
                "{} names {}, not {:?}",
                self.source,
                source.investors().join("/"),
                self.investor
            ));
        }
        if self.slot.trim() != self.slot || self.slot.is_empty() {
            return refuse("the slot must be named".to_string());
        }
        if source != InvestorSource::Estimate && slot_seconds(&self.slot).is_none() {
            return refuse(format!("{:?} is not HHMMSS", self.slot));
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
        for value in self.values().into_iter().flatten() {
            if value.trim() != value || value.is_empty() {
                return refuse(format!("value {value:?} is not trimmed and non-blank"));
            }
        }
        if self.net_qty.is_none() && self.net_amount.is_none() {
            return refuse("a row without a net value says nothing".to_string());
        }
        Ok(())
    }

    fn values(&self) -> [&Option<String>; 10] {
        [
            &self.price,
            &self.cumulative_volume,
            &self.sell_qty,
            &self.buy_qty,
            &self.net_qty,
            &self.net_qty_change,
            &self.sell_amount,
            &self.buy_amount,
            &self.net_amount,
            &self.net_amount_change,
        ]
    }

    /// Whether two rows state the same answer: everything but the delivery clocks and the
    /// revision (`ts_ns` of a timed source follows its slot; the estimate's is its receipt).
    /// Destructured so a column added later fails to compile here.
    pub fn same_observation(&self, other: &InvestorIntradayRow) -> bool {
        let Self {
            market,
            ts_ns: _,
            instrument_id,
            source,
            slot,
            investor,
            price,
            cumulative_volume,
            sell_qty,
            buy_qty,
            net_qty,
            net_qty_change,
            sell_amount,
            buy_amount,
            net_amount,
            net_amount_change,
            pit_available_at_ns: _,
            ingested_at_ns: _,
            source_id,
            revision: _,
        } = self;
        market == &other.market
            && instrument_id == &other.instrument_id
            && source == &other.source
            && slot == &other.slot
            && investor == &other.investor
            && price == &other.price
            && cumulative_volume == &other.cumulative_volume
            && sell_qty == &other.sell_qty
            && buy_qty == &other.buy_qty
            && net_qty == &other.net_qty
            && net_qty_change == &other.net_qty_change
            && sell_amount == &other.sell_amount
            && buy_amount == &other.buy_amount
            && net_amount == &other.net_amount
            && net_amount_change == &other.net_amount_change
            && source_id == &other.source_id
    }
}

/// Seconds since midnight of an `HHMMSS` slot; `None` for anything else.
pub fn slot_seconds(slot: &str) -> Option<i64> {
    if slot.len() != 6 || !slot.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m, s) = (&slot[0..2], &slot[2..4], &slot[4..6]);
    let (h, m, s): (i64, i64, i64) = (h.parse().ok()?, m.parse().ok()?, s.parse().ok()?);
    (h < 24 && m < 60 && s < 60).then_some(h * 3_600 + m * 60 + s)
}

/// The trimmed non-blank text of `key` in `line` (a string or a number answered as one).
fn text_of(line: &Value, key: &str) -> Option<String> {
    let text = match line.get(key)? {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!text.is_empty()).then_some(text)
}

/// The answer's lines: `output` (or `output2`, where a TR splits a summary and a table) as an
/// array, or a single object as one line.
fn lines_of(body: &Value) -> Vec<&Value> {
    for key in ["output", "output2"] {
        match body.get(key) {
            Some(Value::Array(lines)) if !lines.is_empty() => {
                return lines.iter().filter(|line| line.is_object()).collect();
            }
            Some(line @ Value::Object(_)) => return vec![line],
            _ => {}
        }
    }
    Vec::new()
}

/// The rows of one answer of `source` for `code` received at `received_ns` in `session` (module
/// doc, "What a row says"). A line without a slot or without any net value is skipped (counted by
/// the caller as answered without values); no line is no row.
///
/// # Errors
///
/// A row that breaks the contract.
pub fn parse_answer(
    source: InvestorSource,
    body: &Value,
    code: &str,
    session: &SessionSpec,
    received_ns: i64,
) -> Result<Vec<InvestorIntradayRow>, StreamError> {
    let mut rows = Vec::new();
    for line in lines_of(body) {
        let slot_key = match source {
            InvestorSource::Estimate => "bsop_hour_gb",
            InvestorSource::ForeignMember | InvestorSource::Program => "bsop_hour",
        };
        let Some(slot) = text_of(line, slot_key) else {
            continue;
        };
        let ts_ns = match source {
            InvestorSource::Estimate => received_ns,
            InvestorSource::ForeignMember | InvestorSource::Program => match slot_seconds(&slot) {
                Some(seconds) => (session.midnight_ns() + seconds * SECOND_NS).min(received_ns),
                None => continue,
            },
        };
        let base = |investor: &str| InvestorIntradayRow {
            market: MarketId::Kr.code().to_string(),
            ts_ns,
            instrument_id: code.to_string(),
            source: source.code().to_string(),
            slot: slot.clone(),
            investor: investor.to_string(),
            price: text_of(line, "stck_prpr"),
            cumulative_volume: text_of(line, "acml_vol"),
            sell_qty: None,
            buy_qty: None,
            net_qty: None,
            net_qty_change: None,
            sell_amount: None,
            buy_amount: None,
            net_amount: None,
            net_amount_change: None,
            pit_available_at_ns: received_ns,
            ingested_at_ns: received_ns,
            source_id: INVESTOR_SOURCE_ID.to_string(),
            revision: 0,
        };
        let candidates = match source {
            InvestorSource::Estimate => vec![
                InvestorIntradayRow {
                    net_qty: text_of(line, "frgn_fake_ntby_qty"),
                    ..base("FOREIGN")
                },
                InvestorIntradayRow {
                    net_qty: text_of(line, "orgn_fake_ntby_qty"),
                    ..base("INSTITUTION")
                },
                InvestorIntradayRow {
                    net_qty: text_of(line, "sum_fake_ntby_qty"),
                    ..base("SUM")
                },
            ],
            InvestorSource::ForeignMember => vec![InvestorIntradayRow {
                sell_qty: text_of(line, "frgn_seln_vol"),
                buy_qty: text_of(line, "frgn_shnu_vol"),
                net_qty: text_of(line, "glob_ntby_qty"),
                net_qty_change: text_of(line, "frgn_ntby_qty_icdc"),
                ..base("FOREIGN_MEMBER")
            }],
            InvestorSource::Program => vec![InvestorIntradayRow {
                sell_qty: text_of(line, "whol_smtn_seln_vol"),
                buy_qty: text_of(line, "whol_smtn_shnu_vol"),
                net_qty: text_of(line, "whol_smtn_ntby_qty"),
                net_qty_change: text_of(line, "whol_ntby_vol_icdc"),
                sell_amount: text_of(line, "whol_smtn_seln_tr_pbmn"),
                buy_amount: text_of(line, "whol_smtn_shnu_tr_pbmn"),
                net_amount: text_of(line, "whol_smtn_ntby_tr_pbmn"),
                net_amount_change: text_of(line, "whol_ntby_tr_pbmn_icdc"),
                ..base("PROGRAM")
            }],
        };
        for row in candidates {
            if row.net_qty.is_none() && row.net_amount.is_none() {
                continue;
            }
            row.check()?;
            rows.push(row);
        }
    }
    Ok(rows)
}

/// The day's partition below the `investor_intraday` dataset (module doc, "Layout").
///
/// # Errors
///
/// As [`quotes_partition`].
pub fn investor_partition(market: MarketId, date_iso: &str) -> Result<String, StreamError> {
    quotes_partition(market, date_iso, PARTITION_KEY, BUCKETS)
}

/// One partition's worth of rows, ready for [`InvestorIntradayWriter::commit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvestorCommitUnit {
    /// Partition relative to the dataset ([`investor_partition`]).
    pub partition: String,
    /// New rows, sorted by the commit key.
    pub rows: Vec<InvestorIntradayRow>,
    /// Upstream provenance: the TRs and the session date.
    pub source_revisions: Vec<String>,
}

/// The sweep's rows as the day's unit (one partition a day).
///
/// # Errors
///
/// A partition that cannot be placed.
pub fn investor_commit_units(
    mut rows: Vec<InvestorIntradayRow>,
    session: &SessionSpec,
) -> Result<Vec<InvestorCommitUnit>, StreamError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let date = session.date_iso();
    let mut source_revisions: Vec<String> = [
        InvestorSource::Estimate,
        InvestorSource::ForeignMember,
        InvestorSource::Program,
    ]
    .into_iter()
    .map(|source| format!("{INVESTOR_SOURCE_ID}:{}:{date}", source.endpoint().1))
    .collect();
    source_revisions.push(stock_symbol::id_scheme_marker(
        stock_feed::IdScheme::Raw.code(),
    ));
    source_revisions.sort();
    rows.sort_by_key(InvestorIntradayRow::key);
    Ok(vec![InvestorCommitUnit {
        partition: investor_partition(session.market(), date)?,
        rows,
        source_revisions,
    }])
}

fn rows_to_batch<'a>(
    rows: impl ExactSizeIterator<Item = &'a InvestorIntradayRow>,
) -> Result<RecordBatch, StreamError> {
    let count = rows.len();
    let mut text: [Vec<Option<String>>; 10] = Default::default();
    let mut market = Vec::with_capacity(count);
    let mut ts = Vec::with_capacity(count);
    let mut id = Vec::with_capacity(count);
    let mut source = Vec::with_capacity(count);
    let mut slot = Vec::with_capacity(count);
    let mut investor = Vec::with_capacity(count);
    let mut available = Vec::with_capacity(count);
    let mut ingested = Vec::with_capacity(count);
    let mut source_id = Vec::with_capacity(count);
    let mut revision = Vec::with_capacity(count);
    for row in rows {
        row.check()?;
        market.push(row.market.clone());
        ts.push(row.ts_ns);
        id.push(row.instrument_id.clone());
        source.push(row.source.clone());
        slot.push(row.slot.clone());
        investor.push(row.investor.clone());
        for (column, value) in text.iter_mut().zip(row.values()) {
            column.push(value.clone());
        }
        available.push(row.pit_available_at_ns);
        ingested.push(row.ingested_at_ns);
        source_id.push(row.source_id.clone());
        revision.push(row.revision);
    }
    let mut columns: Vec<ArrayRef> = vec![
        Arc::new(StringArray::from(market)),
        Arc::new(Int64Array::from(ts)),
        Arc::new(StringArray::from(id)),
        Arc::new(StringArray::from(source)),
        Arc::new(StringArray::from(slot)),
        Arc::new(StringArray::from(investor)),
    ];
    for column in text {
        columns.push(Arc::new(StringArray::from(column)));
    }
    columns.push(Arc::new(Int64Array::from(available)));
    columns.push(Arc::new(Int64Array::from(ingested)));
    columns.push(Arc::new(StringArray::from(source_id)));
    columns.push(Arc::new(UInt32Array::from(revision)));
    Ok(RecordBatch::try_new(
        Arc::new(investor_intraday_schema_v1()),
        columns,
    )?)
}

/// The value columns, in [`InvestorIntradayRow::values`] order (the schema's order).
const VALUE_COLUMNS: [&str; 10] = [
    "price",
    "cumulative_volume",
    "sell_qty",
    "buy_qty",
    "net_qty",
    "net_qty_change",
    "sell_amount",
    "buy_amount",
    "net_amount",
    "net_amount_change",
];

/// The rows of a committed batch, each checked against the row contract.
///
/// # Errors
///
/// A missing column or a row that breaks the contract.
pub fn batch_to_rows(batch: &RecordBatch) -> Result<Vec<InvestorIntradayRow>, StreamError> {
    fn column<'a, T: Array + 'static>(
        batch: &'a RecordBatch,
        name: &str,
        kind: &str,
    ) -> Result<&'a T, StreamError> {
        batch
            .column_by_name(name)
            .and_then(|column| column.as_any().downcast_ref::<T>())
            .ok_or_else(|| StreamError::InvestorIntradayRow {
                reason: format!("committed batch has no {kind} column {name:?}"),
            })
    }
    let text = |array: &StringArray, index: usize| {
        (!array.is_null(index)).then(|| array.value(index).to_string())
    };
    let market = column::<StringArray>(batch, "market", "Utf8")?;
    let ts = column::<Int64Array>(batch, "ts_ns", "Int64")?;
    let id = column::<StringArray>(batch, "instrument_id", "Utf8")?;
    let source = column::<StringArray>(batch, "source", "Utf8")?;
    let slot = column::<StringArray>(batch, "slot", "Utf8")?;
    let investor = column::<StringArray>(batch, "investor", "Utf8")?;
    let mut values = Vec::with_capacity(VALUE_COLUMNS.len());
    for name in VALUE_COLUMNS {
        values.push(column::<StringArray>(batch, name, "Utf8")?);
    }
    let available = column::<Int64Array>(batch, "pit_available_at_ns", "Int64")?;
    let ingested = column::<Int64Array>(batch, "ingested_at_ns", "Int64")?;
    let source_id = column::<StringArray>(batch, "source_id", "Utf8")?;
    let revision = column::<UInt32Array>(batch, "revision", "UInt32")?;
    let mut rows = Vec::with_capacity(batch.num_rows());
    for index in 0..batch.num_rows() {
        let value = |at: usize| text(values[at], index);
        let row = InvestorIntradayRow {
            market: market.value(index).to_string(),
            ts_ns: ts.value(index),
            instrument_id: id.value(index).to_string(),
            source: source.value(index).to_string(),
            slot: slot.value(index).to_string(),
            investor: investor.value(index).to_string(),
            price: value(0),
            cumulative_volume: value(1),
            sell_qty: value(2),
            buy_qty: value(3),
            net_qty: value(4),
            net_qty_change: value(5),
            sell_amount: value(6),
            buy_amount: value(7),
            net_amount: value(8),
            net_amount_change: value(9),
            pit_available_at_ns: available.value(index),
            ingested_at_ns: ingested.value(index),
            source_id: source_id.value(index).to_string(),
            revision: revision.value(index),
        };
        row.check()?;
        rows.push(row);
    }
    Ok(rows)
}

/// One committed generation of an `investor_intraday` partition, decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedInvestorIntraday {
    /// Generation that was read.
    pub generation: u64,
    /// Upstream provenance recorded in the manifest.
    pub source_revisions: Vec<String>,
    /// Rows of every file that verified, in manifest order.
    pub rows: Vec<InvestorIntradayRow>,
    /// `path: reason` of every file that did not verify.
    pub quarantined: Vec<String>,
}

/// Reads the committed generation of an `investor_intraday` partition. `Ok(None)` = nothing
/// committed.
///
/// # Errors
///
/// A lake failure, another schema, a row that breaks the contract.
pub fn read_committed_investor_intraday(
    root: &Path,
    partition: &str,
) -> Result<Option<CommittedInvestorIntraday>, StreamError> {
    let partition_dir = layout::partition_dir(root, INVESTOR_INTRADAY_DATASET, partition)?;
    if layout::read_current(&partition_dir)?.is_none() {
        return Ok(None);
    }
    let outcome = read_partition(root, INVESTOR_INTRADAY_DATASET, partition, Verify::Sha256)?;
    let manifest = read_manifest_at(
        root,
        INVESTOR_INTRADAY_DATASET,
        partition,
        outcome.generation,
    )?;
    if manifest.schema_version() != INVESTOR_INTRADAY_V1 {
        return Err(StreamError::InvestorIntradayRow {
            reason: format!(
                "partition {partition} generation {} is {}; this decoder reads \
                 {INVESTOR_INTRADAY_V1}",
                outcome.generation,
                manifest.schema_version()
            ),
        });
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedInvestorIntraday {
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

/// [`read_committed_investor_intraday`] of **one** instrument: the generation `CURRENT` names, its
/// manifest read once, its files verified as the whole read verifies them (`read_files_where`) and
/// only the instrument's rows decoded — the rows of `instrument` the whole read holds, in the same
/// order. 2026-10-30: the desk's flow panel decoded the whole session (273 k rows of every polled
/// instrument, ten text fields each) to keep one name's.
///
/// # Errors
///
/// As [`read_committed_investor_intraday`].
pub fn read_committed_investor_intraday_of(
    root: &Path,
    partition: &str,
    instrument: &str,
) -> Result<Option<CommittedInvestorIntraday>, StreamError> {
    let partition_dir = layout::partition_dir(root, INVESTOR_INTRADAY_DATASET, partition)?;
    let Some(generation) = layout::read_current(&partition_dir)? else {
        return Ok(None);
    };
    let manifest = read_manifest_at(root, INVESTOR_INTRADAY_DATASET, partition, generation)?;
    if manifest.schema_version() != INVESTOR_INTRADAY_V1 {
        return Err(StreamError::InvestorIntradayRow {
            reason: format!(
                "partition {partition} generation {generation} is {}; this decoder reads \
                 {INVESTOR_INTRADAY_V1}",
                manifest.schema_version()
            ),
        });
    }
    let outcome = read_files_where(
        root,
        &GenerationFiles::of(&manifest),
        Verify::Sha256,
        StringEq {
            column: "instrument_id",
            value: instrument,
        },
    )?;
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.append(&mut batch_to_rows(batch)?);
    }
    Ok(Some(CommittedInvestorIntraday {
        generation,
        source_revisions: manifest.source_revisions().to_vec(),
        rows,
        quarantined: outcome
            .quarantined
            .iter()
            .map(|file| format!("{}: {}", file.path, file.reason))
            .collect(),
    }))
}

/// Rows `as of` decision time `t`: per key without its revision, the highest revision received by
/// `t` (module doc, "What a row says").
pub fn rows_as_of(rows: &[InvestorIntradayRow], decision_ns: i64) -> Vec<InvestorIntradayRow> {
    let mut latest: BTreeMap<(String, String, String, String), &InvestorIntradayRow> =
        BTreeMap::new();
    for row in rows
        .iter()
        .filter(|row| row.pit_available_at_ns <= decision_ns)
    {
        let key = (
            row.instrument_id.clone(),
            row.source.clone(),
            row.slot.clone(),
            row.investor.clone(),
        );
        match latest.get(&key) {
            Some(held) if held.revision >= row.revision => {}
            _ => {
                latest.insert(key, row);
            }
        }
    }
    latest.into_values().cloned().collect()
}

#[derive(Debug, Default)]
struct InvestorPartition {
    generation: u64,
    rows: BTreeMap<InvestorKey, InvestorIntradayRow>,
    source_revisions: BTreeSet<String>,
}

/// Commits [`InvestorCommitUnit`]s, holding the day's partition (the index writer's rules: a
/// snapshot generation seeded from the committed one; a published row never overwritten — the
/// same answer again is a no-op, a changed one under its key is appended as the next revision).
#[derive(Debug)]
pub struct InvestorIntradayWriter {
    root: PathBuf,
    writer_id: String,
    partitions: BTreeMap<String, InvestorPartition>,
    revisions: u64,
}

impl InvestorIntradayWriter {
    /// Binds a writer identity to a lake root (`data/lake/canonical`).
    pub fn new(root: impl Into<PathBuf>, writer_id: impl Into<String>) -> InvestorIntradayWriter {
        InvestorIntradayWriter {
            root: root.into(),
            writer_id: writer_id.into(),
            partitions: BTreeMap::new(),
            revisions: 0,
        }
    }

    /// Rows appended as a later revision of a key.
    pub const fn revisions(&self) -> u64 {
        self.revisions
    }

    /// Merges a unit into its partition and commits the whole partition; nothing new is no
    /// commit (`Ok(None)`).
    ///
    /// # Errors
    ///
    /// A row that breaks the contract, a partially readable committed generation, a lake failure.
    pub fn commit(
        &mut self,
        unit: &InvestorCommitUnit,
    ) -> Result<Option<GenerationManifest>, StreamError> {
        self.load(&unit.partition)?;
        let Some(state) = self.partitions.get_mut(&unit.partition) else {
            return Err(StreamError::InvestorIntradayRow {
                reason: format!("partition {} vanished after load", unit.partition),
            });
        };
        let mut added = false;
        for row in &unit.rows {
            row.check()?;
            let (id, source, slot, investor, _) = row.key();
            let top = state
                .rows
                .range(
                    (
                        id.clone(),
                        source.clone(),
                        slot.clone(),
                        investor.clone(),
                        0,
                    )..=(id, source, slot, investor, u32::MAX),
                )
                .next_back()
                .map(|(_, held)| held);
            match top {
                Some(held) if held.same_observation(row) => {}
                Some(held) => {
                    let next = InvestorIntradayRow {
                        revision: held.revision.saturating_add(1),
                        ..row.clone()
                    };
                    self.revisions = self.revisions.saturating_add(1);
                    state.rows.insert(next.key(), next);
                    added = true;
                }
                None => {
                    state.rows.insert(row.key(), row.clone());
                    added = true;
                }
            }
        }
        for revision in &unit.source_revisions {
            added |= state.source_revisions.insert(revision.clone());
        }
        if !added {
            return Ok(None);
        }
        let batches = [rows_to_batch(state.rows.values())?];
        let revisions: Vec<String> = state.source_revisions.iter().cloned().collect();
        let manifest = commit_partition_recovering(&CommitRequest {
            root: &self.root,
            dataset: INVESTOR_INTRADAY_DATASET,
            partition: &unit.partition,
            batches: &batches,
            schema_version: INVESTOR_INTRADAY_V1,
            key_columns: &INVESTOR_INTRADAY_COMMIT_KEY,
            expected_prev: state.generation,
            writer_id: &self.writer_id,
            source_revisions: &revisions,
            heartbeat_rows: None,
        })?;
        state.generation = manifest.generation();
        Ok(Some(manifest))
    }

    fn load(&mut self, partition: &str) -> Result<(), StreamError> {
        if self.partitions.contains_key(partition) {
            return Ok(());
        }
        let mut state = InvestorPartition::default();
        if let Some(committed) = read_committed_investor_intraday(&self.root, partition)? {
            if !committed.quarantined.is_empty() {
                return Err(StreamError::InvestorIntradayRow {
                    reason: format!(
                        "partition {partition} generation {} has {} unreadable file(s); recover \
                         it before polling into it",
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

// ── the targets with the owner's interest list ─────────────────────────────

/// The investor poll's targets once the owner's interest list (C10) joins the tape's, and what the
/// cap left out — every cut counted, never a silent drop ([`targets_with_interest`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InvestorTargets {
    /// At most the cap: the runner's claims, then the interest list, then the observed-only names.
    pub targets: Vec<String>,
    /// Interest symbols that were not already a runner claim (each once).
    pub interest_asked: usize,
    /// Interest symbols the cap left out, in the owner's order (the lowest ranks).
    pub interest_cut: Vec<String>,
    /// Runner claims (held lots, working orders, entries, candidates) past the cap.
    pub runner_left_out: usize,
    /// Observed-only tape targets (an `OBSERVING` candidate, a desk claim) past the cap.
    pub observed_left_out: usize,
}

impl InvestorTargets {
    /// Interest symbols named in [`InvestorTargets::cut_reason`] at most.
    pub const NAMED_MAX: usize = 10;

    /// What the cap left out as one sentence — `None` when nothing was.
    pub fn cut_reason(&self, cap: usize) -> Option<String> {
        let mut parts = Vec::new();
        if !self.interest_cut.is_empty() {
            let named: Vec<&str> = self
                .interest_cut
                .iter()
                .take(Self::NAMED_MAX)
                .map(String::as_str)
                .collect();
            let more = self.interest_cut.len().saturating_sub(Self::NAMED_MAX);
            parts.push(format!(
                "관심 종목 {}개는 상한 {cap}종목 밖 — 관심 순서 뒤쪽부터 뺌: {}{}",
                self.interest_cut.len(),
                named.join(", "),
                if more > 0 {
                    format!(" 외 {more}개")
                } else {
                    String::new()
                }
            ));
        }
        if self.runner_left_out > 0 {
            parts.push(format!(
                "러너 대상(보유 · 주문 · 후보) {}개가 상한 {cap}종목 밖",
                self.runner_left_out
            ));
        }
        if self.observed_left_out > 0 {
            parts.push(format!(
                "관측만 하는 종목(관측 후보 · 화면 요청) {}개가 상한 {cap}종목 밖",
                self.observed_left_out
            ));
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }
}

/// The investor poll's targets from the tape's KR targets and the owner's interest list in its
/// rank order (`interest`, KR six-character codes — the tape's KR `instrument_id`), at most `cap`
/// ([`MAX_TARGETS`]):
///
/// 1. the tape's runner claims ([`TapeClass::Held`], [`TapeClass::Candidate`]) in the tape's
///    order;
/// 2. the interest symbols not among them, in the owner's order;
/// 3. the tape's observed-only targets ([`TapeClass::Observed`]) not among the above.
///
/// Each instrument once. Past the cap the later groups go first, the interest list from its lowest
/// rank; every left-out name is counted ([`InvestorTargets::cut_reason`]).
///
/// The collector passes the KR list of the desk's copy in the runtime state directory
/// (`crate::live::interest`, lead decision 2026-10-18) and publishes what joined and what the cap
/// left out ([`InvestorInterestView`]).
pub fn targets_with_interest(
    tape: &[TapeTarget],
    interest: &[String],
    cap: usize,
) -> InvestorTargets {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let runner: Vec<&str> = tape
        .iter()
        .filter(|t| TapeClass::of(t) != TapeClass::Observed)
        .map(|t| t.instrument_id.as_str())
        .filter(|id| seen.insert(*id))
        .collect();
    let listed: Vec<&str> = interest
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty() && seen.insert(*s))
        .collect();
    let observed: Vec<&str> = tape
        .iter()
        .filter(|t| TapeClass::of(t) == TapeClass::Observed)
        .map(|t| t.instrument_id.as_str())
        .filter(|id| seen.insert(*id))
        .collect();
    let mut targets: Vec<String> = runner.iter().take(cap).map(|s| (*s).to_string()).collect();
    let runner_left_out = runner.len().saturating_sub(cap);
    let room = cap.saturating_sub(targets.len());
    targets.extend(listed.iter().take(room).map(|s| (*s).to_string()));
    let interest_cut: Vec<String> = listed.iter().skip(room).map(|s| (*s).to_string()).collect();
    let room = cap.saturating_sub(targets.len());
    targets.extend(observed.iter().take(room).map(|s| (*s).to_string()));
    InvestorTargets {
        targets,
        interest_asked: listed.len(),
        interest_cut,
        runner_left_out,
        observed_left_out: observed.len().saturating_sub(room),
    }
}

/// The owner's interest list as the investor poll takes it (the collector's health).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct InvestorInterestView {
    /// `READ` (the desk's copy read) · `ABSENT` (the desk has not written one — no list) ·
    /// `UNREADABLE` (the last readable list is followed, `error` says why).
    pub copy: &'static str,
    /// When the desk wrote the copy read.
    pub produced_at_ns: Option<i64>,
    /// KR symbols on the list.
    pub listed: u64,
    /// Of them, the ones that were not already a runner claim (the last plan).
    pub asked: u64,
    /// What the cap left out, as one sentence ([`InvestorTargets::cut_reason`]); `None` = nothing.
    pub cut: Option<String>,
    /// Why the copy did not read.
    pub error: Option<String>,
}

// ── the poll ─────────────────────────────────────────────────────────────────

/// The investor poll's health, as the collector publishes it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct InvestorIntradayView {
    /// Sweeps run.
    pub sweeps: u64,
    /// Targets the last sweep asked (at most [`MAX_TARGETS`]).
    pub last_targets: u64,
    /// Targets the tape followed that the last sweep left out (beyond [`MAX_TARGETS`]).
    pub last_left_out: u64,
    /// Calls answered, this session.
    pub calls: u64,
    /// Calls that failed (no row written), this session.
    pub failed: u64,
    /// Answers without a line carrying a slot and a net value, this session.
    pub empty: u64,
    /// Rows the last sweep produced (before the writer's de-duplication).
    pub last_rows: u64,
    /// Duration of the last sweep, ms.
    pub last_sweep_ms: u64,
    /// Up to five `code/source` whose last call failed, with the error.
    pub errors: Vec<String>,
}

/// One KR session's investor poll (module doc).
#[derive(Debug)]
pub struct InvestorIntradayPoll {
    session: SessionSpec,
    view: InvestorIntradayView,
    /// Per `code/source`, the last call's error.
    last: BTreeMap<String, Option<String>>,
}

impl InvestorIntradayPoll {
    /// A poll of `session` (KR).
    pub fn new(session: SessionSpec) -> InvestorIntradayPoll {
        InvestorIntradayPoll {
            session,
            view: InvestorIntradayView::default(),
            last: BTreeMap::new(),
        }
    }

    /// The session.
    pub const fn session(&self) -> &SessionSpec {
        &self.session
    }

    /// Health so far.
    pub fn view(&self) -> &InvestorIntradayView {
        &self.view
    }

    /// One sweep over `targets` (the tape's KR targets, in its order): the first [`MAX_TARGETS`],
    /// each source once. A failed call is counted, no row, and the sweep goes on.
    ///
    /// # Errors
    ///
    /// A clock that cannot be read or a row that breaks the contract.
    pub async fn sweep<A: QuoteApi>(
        &mut self,
        api: &mut A,
        targets: &[String],
    ) -> Result<Vec<InvestorCommitUnit>, StreamError> {
        let started = api.now_ns()?;
        let mut asked: Vec<&String> = Vec::new();
        for code in targets {
            if !asked.contains(&code) {
                asked.push(code);
            }
        }
        let left_out = asked.len().saturating_sub(MAX_TARGETS);
        asked.truncate(MAX_TARGETS);
        let mut rows = Vec::new();
        for code in asked.iter().copied() {
            for source in [
                InvestorSource::Estimate,
                InvestorSource::ForeignMember,
                InvestorSource::Program,
            ] {
                let (path, tr) = source.endpoint();
                let answered = match source {
                    InvestorSource::Estimate => {
                        api.get(path, tr, &[("MKSC_SHRN_ISCD", code.as_str())])
                            .await
                    }
                    InvestorSource::ForeignMember => {
                        let params = [
                            ("FID_COND_MRKT_DIV_CODE", "J"),
                            ("FID_INPUT_ISCD", code.as_str()),
                            ("FID_INPUT_ISCD_2", "99999"),
                        ];
                        api.get(path, tr, &params).await
                    }
                    InvestorSource::Program => {
                        let params = [
                            ("FID_COND_MRKT_DIV_CODE", "J"),
                            ("FID_INPUT_ISCD", code.as_str()),
                        ];
                        api.get(path, tr, &params).await
                    }
                };
                let at = format!("{code}/{}", source.code());
                match answered {
                    Ok(body) => {
                        let received = api.now_ns()?;
                        self.view.calls += 1;
                        let parsed = parse_answer(source, &body, code, &self.session, received)?;
                        if parsed.is_empty() {
                            self.view.empty += 1;
                        }
                        rows.extend(parsed);
                        self.last.insert(at, None);
                    }
                    Err(error) => {
                        self.view.failed += 1;
                        self.last.insert(at, Some(error.to_string()));
                    }
                }
            }
        }
        let ended = api.now_ns()?;
        self.view.sweeps += 1;
        self.view.last_targets = asked.len() as u64;
        self.view.last_left_out = left_out as u64;
        self.view.last_rows = rows.len() as u64;
        self.view.last_sweep_ms =
            u64::try_from(ended.saturating_sub(started) / 1_000_000).unwrap_or(u64::MAX);
        self.view.errors = self
            .last
            .iter()
            .filter_map(|(at, last)| last.as_ref().map(|error| format!("{at}: {error}")))
            .take(5)
            .collect();
        investor_commit_units(rows, &self.session)
    }
}

/// Runs the investor poll of `poll`'s (KR) session until `shutdown` turns true or the regular
/// session is over: a sweep every [`INVESTOR_POLL_PERIOD`] from the open over the targets `plan`
/// holds at the sweep's start, its rows and its health sent on `events`. No target, no call.
///
/// # Errors
///
/// A clock that cannot be read, a row that breaks the contract, or the collector gone; a failed
/// call is never fatal.
pub async fn run<A: QuoteApi + Send>(
    mut api: A,
    mut poll: InvestorIntradayPoll,
    plan: watch::Receiver<Vec<String>>,
    events: mpsc::Sender<TapeEvent>,
    mut shutdown: watch::Receiver<bool>,
) -> Result<(), StreamError> {
    let (open_ns, close_ns) = regular_hours(poll.session());
    loop {
        let now = api.now_ns()?;
        if now >= close_ns {
            return Ok(());
        }
        let started = tokio::time::Instant::now();
        let targets = plan.borrow().clone();
        if now >= open_ns && !targets.is_empty() {
            let units = {
                let sweep = poll.sweep(&mut api, &targets);
                tokio::pin!(sweep);
                tokio::select! {
                    units = &mut sweep => units?,
                    changed = shutdown.changed() => {
                        if changed.is_err() || *shutdown.borrow() {
                            return Ok(());
                        }
                        sweep.await?
                    }
                }
            };
            if !units.is_empty() {
                events
                    .send(TapeEvent::InvestorIntraday(units))
                    .await
                    .map_err(|_| StreamError::EventChannelClosed)?;
            }
            events
                .send(TapeEvent::InvestorIntradayView(poll.view().clone()))
                .await
                .map_err(|_| StreamError::EventChannelClosed)?;
        }
        let wait = if now < open_ns {
            Duration::from_nanos(u64::try_from(open_ns - now).unwrap_or(0))
        } else {
            INVESTOR_POLL_PERIOD.saturating_sub(started.elapsed())
        };
        tokio::select! {
            () = tokio::time::sleep(wait) => {}
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session() -> SessionSpec {
        SessionSpec::resolve(MarketId::Kr, "2026-10-19", true, false).expect("session")
    }

    #[test]
    fn a_program_answer_is_one_row_per_timed_line_values_verbatim() {
        let s = session();
        let body = json!({"rt_cd": "0", "output": [
            {"bsop_hour": "101500", "stck_prpr": "71200", "acml_vol": "5000000",
             "whol_smtn_seln_vol": "120000", "whol_smtn_shnu_vol": "150000",
             "whol_smtn_ntby_qty": " 30000 ", "whol_smtn_ntby_tr_pbmn": "2136",
             "whol_ntby_vol_icdc": "", "whol_ntby_tr_pbmn_icdc": "15"},
            {"bsop_hour": "101400", "whol_smtn_ntby_qty": "29000"},
            {"bsop_hour": "", "whol_smtn_ntby_qty": "1"},
            {"bsop_hour": "101300"}
        ]});
        let received = s.midnight_ns() + 10 * 3_600 * SECOND_NS + 16 * 60 * SECOND_NS;
        let rows = parse_answer(InvestorSource::Program, &body, "005930", &s, received).unwrap();
        assert_eq!(
            rows.len(),
            2,
            "a line without a slot or a net value is no row"
        );
        let first = &rows[0];
        assert_eq!(
            (first.source.as_str(), first.investor.as_str()),
            ("PROGRAM", "PROGRAM")
        );
        assert_eq!(
            first.ts_ns,
            s.midnight_ns() + (10 * 3_600 + 15 * 60) * SECOND_NS
        );
        assert_eq!(first.net_qty.as_deref(), Some("30000"));
        assert_eq!(first.net_qty_change, None, "a blank field is None, never 0");
        assert_eq!(first.net_amount.as_deref(), Some("2136"));
        assert_eq!(first.pit_available_at_ns, received);
    }

    #[test]
    fn an_estimate_slot_is_three_investors_at_the_receipt() {
        let s = session();
        let body = json!({"output2": [
            {"bsop_hour_gb": "2", "frgn_fake_ntby_qty": "-12000", "orgn_fake_ntby_qty": "8000",
             "sum_fake_ntby_qty": "-4000"}
        ]});
        let rows = parse_answer(InvestorSource::Estimate, &body, "005930", &s, 77).unwrap();
        let investors: Vec<&str> = rows.iter().map(|row| row.investor.as_str()).collect();
        assert_eq!(investors, ["FOREIGN", "INSTITUTION", "SUM"]);
        assert!(rows.iter().all(|row| row.ts_ns == 77 && row.slot == "2"));
    }

    #[test]
    fn a_slot_stamped_after_its_receipt_is_set_to_the_receipt() {
        let s = session();
        let body = json!({"output": [{"bsop_hour": "153000", "glob_ntby_qty": "5"}]});
        let received = s.midnight_ns() + 15 * 3_600 * SECOND_NS;
        let rows =
            parse_answer(InvestorSource::ForeignMember, &body, "005930", &s, received).unwrap();
        assert_eq!(rows[0].ts_ns, received);
    }

    #[test]
    fn the_row_contract_refuses_what_a_reader_would_misread() {
        let s = session();
        let body = json!({"output": [{"bsop_hour": "101500", "glob_ntby_qty": "5"}]});
        let good = parse_answer(
            InvestorSource::ForeignMember,
            &body,
            "005930",
            &s,
            i64::MAX / 2,
        )
        .unwrap()
        .remove(0);
        assert!(good.check().is_ok());
        let us = InvestorIntradayRow {
            market: "US".to_string(),
            ..good.clone()
        };
        assert!(us.check().is_err());
        let wrong_investor = InvestorIntradayRow {
            investor: "PROGRAM".to_string(),
            ..good.clone()
        };
        assert!(wrong_investor.check().is_err());
        let bad_slot = InvestorIntradayRow {
            slot: "10:15".to_string(),
            ..good.clone()
        };
        assert!(bad_slot.check().is_err());
        let late = InvestorIntradayRow {
            ingested_at_ns: 0,
            ..good.clone()
        };
        assert!(late.check().is_err());
        let empty = InvestorIntradayRow {
            net_qty: None,
            ..good
        };
        assert!(empty.check().is_err());
    }

    #[test]
    fn as_of_takes_the_highest_revision_received_by_then() {
        let s = session();
        let body = json!({"output": [{"bsop_hour": "101500", "glob_ntby_qty": "5"}]});
        let at = s.midnight_ns() + 11 * 3_600 * SECOND_NS;
        let first = parse_answer(InvestorSource::ForeignMember, &body, "005930", &s, at)
            .unwrap()
            .remove(0);
        let second = InvestorIntradayRow {
            net_qty: Some("9".to_string()),
            revision: 1,
            pit_available_at_ns: at + 300 * SECOND_NS,
            ingested_at_ns: at + 300 * SECOND_NS,
            ..first.clone()
        };
        assert!(!first.same_observation(&second));
        let rows = vec![first.clone(), second.clone()];
        assert_eq!(rows_as_of(&rows, at), vec![first]);
        assert_eq!(rows_as_of(&rows, at + 300 * SECOND_NS), vec![second]);
    }

    #[test]
    fn slots_read_only_as_clock_times() {
        assert_eq!(slot_seconds("090000"), Some(9 * 3_600));
        assert_eq!(slot_seconds("246000"), None);
        assert_eq!(slot_seconds("9000"), None);
        assert_eq!(
            InvestorSource::from_code("PROGRAM"),
            Some(InvestorSource::Program)
        );
    }

    fn target(code: &str, held: bool, observed: bool) -> TapeTarget {
        TapeTarget {
            instrument_id: code.to_string(),
            us_venue: None,
            ws_held: false,
            book_due: !observed,
            held_due: held,
            exit_due: false,
            pre_open_due: false,
        }
    }

    fn codes(range: std::ops::Range<usize>) -> Vec<String> {
        range.map(|i| format!("{i:06}")).collect()
    }

    #[test]
    fn interest_fills_the_room_after_the_runner_and_is_cut_from_its_lowest_rank() {
        // 50 runner claims (one held), 5 observed-only, 15 interest symbols of which one is
        // already a runner claim and one is observed (it moves up into the interest group).
        let mut tape: Vec<TapeTarget> = codes(0..50)
            .iter()
            .enumerate()
            .map(|(i, c)| target(c, i == 0, false))
            .collect();
        tape.extend(codes(100..105).iter().map(|c| target(c, false, true)));
        let mut interest = vec!["000007".to_string(), "000100".to_string()];
        interest.extend(codes(200..213));
        let picked = targets_with_interest(&tape, &interest, MAX_TARGETS);
        assert_eq!(picked.targets.len(), MAX_TARGETS);
        assert_eq!(picked.targets[..50], codes(0..50)[..]);
        // The room of 10: 000100 (observed, now interest) and the first nine interest-only codes.
        assert_eq!(picked.targets[50], "000100");
        assert_eq!(picked.targets[51..], codes(200..209)[..]);
        assert_eq!(picked.interest_asked, 14);
        assert_eq!(picked.interest_cut, codes(209..213));
        assert_eq!(picked.runner_left_out, 0);
        // 000101..000104: observed-only, no room left.
        assert_eq!(picked.observed_left_out, 4);
        let why = picked.cut_reason(MAX_TARGETS).expect("a cut is stated");
        assert!(why.contains("관심 종목 4개"), "{why}");
        assert!(why.contains("000209, 000210, 000211, 000212"), "{why}");
        assert!(why.contains("관측만 하는 종목"), "{why}");
    }

    #[test]
    fn under_the_cap_nothing_is_cut_and_the_runner_is_never_pushed_out() {
        let tape: Vec<TapeTarget> = codes(0..3)
            .iter()
            .map(|c| target(c, false, false))
            .collect();
        let picked = targets_with_interest(&tape, &codes(10..12), MAX_TARGETS);
        assert_eq!(picked.targets, [codes(0..3), codes(10..12)].concat());
        assert_eq!(picked.cut_reason(MAX_TARGETS), None);
        // A full tape of runner claims: every interest symbol is cut, and said so.
        let full: Vec<TapeTarget> = codes(0..70)
            .iter()
            .map(|c| target(c, false, false))
            .collect();
        let picked = targets_with_interest(&full, &codes(100..103), MAX_TARGETS);
        assert_eq!(picked.targets, codes(0..60));
        assert_eq!(picked.runner_left_out, 10);
        assert_eq!(picked.interest_cut, codes(100..103));
        let why = picked.cut_reason(MAX_TARGETS).expect("stated");
        assert!(
            why.contains("러너 대상") && why.contains("관심 종목 3개"),
            "{why}"
        );
    }
}
