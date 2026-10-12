//! `sec_fetch_receipts.v1` — one SEC `submissions` read of one filer, per
//! instrument the filer covers (SB-54, lead 46 2026-10-13; the reader is the
//! runner's US 8-K no-news window, c2).
//!
//! An 8-K-free filer leaves no `events.v1` row, so without a receipt "no
//! filing" and "not read" look the same. A receipt says the system read the
//! filer's `filings.recent` at `fetched_at_ns` and how far back that list
//! reached (`recent_from_ns`, the oldest `acceptanceDateTime` in it — the
//! unit the runner places an 8-K in its window by), and whether older filings
//! sit in pages the read did not open (`recent_truncated`). A filer the read
//! failed for has no receipt: not read.
//!
//! # Keyed by the permanent id
//!
//! `instrument_id` is the symbol master's permanent id the filer's CIK window
//! (else its ticker) resolved to at the fetch, as `events.v1` keys a filing;
//! `ticker` keeps the polled spelling. A filer with two share classes gives
//! one receipt per class. One receipt per (instrument, fetch): no revisions.
//!
//! # Clocks
//!
//! `fetched_at_ns` = the response's receipt; `available_at_ns` = the same (a
//! receipt is this system's own observation); `ingested_at_ns` = our commit.
//! The runner reads a receipt from its commit (`ingested_at_ns`).
//!
//! # Partitioned by day
//!
//! `market=<M>/period=<YYYY-MM-DD of fetched_at, market-local>`
//! (`crate::lake::sec_fetch_receipts_partition`): the poll commits every 300 s
//! and a commit rewrites its whole partition, so a day — not a month — bounds
//! what each commit writes.

use std::sync::Arc;

use arrow::array::{
    Array, ArrayRef, BooleanArray, Date32Array, Int64Array, RecordBatch, StringArray,
};

use super::{
    Lineage, at_row, batch, column, date32, date32_to_iso, i64, invalid, local_day_of_instant,
    market_id_of, number, require_instrument_id, require_rows, require_text, require_ticker, text,
    utf8,
};
use crate::arrow_schema::sec_fetch_receipts_schema;
use crate::error::DomainError;
use crate::market::MarketId;

/// Dataset name of `sec_fetch_receipts.v1`.
pub const SEC_FETCH_RECEIPTS_DATASET: &str = "sec_fetch_receipts";
/// Which run read the filer: the 300 s poll or a universe/backfill run.
pub const SEC_FETCH_SOURCES: [&str; 2] = ["poll", "backfill"];

/// One receipt (`sec_fetch_receipts.v1`, [`SEC_FETCH_RECEIPTS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecFetchReceiptRow<'a> {
    /// Immutable identity ([`sec_fetch_receipt_id`]).
    pub receipt_id: &'a str,
    /// `KR` · `US`.
    pub market: &'a str,
    /// Permanent id of the instrument the filer covers.
    pub instrument_id: &'a str,
    /// The ticker as polled.
    pub ticker: &'a str,
    /// The filer's SEC CIK.
    pub cik: i64,
    /// When the `submissions` response was received.
    pub fetched_at_ns: i64,
    /// The oldest `acceptanceDateTime` in `filings.recent`; `None` when the
    /// list is empty.
    pub recent_from_ns: Option<i64>,
    /// Filings in `filings.recent`.
    pub recent_count: i64,
    /// Older filings sit in `filings.files` pages the read did not open.
    pub recent_truncated: bool,
    /// The window start the run asked for (market-local date).
    pub since_date: i32,
    /// One of [`SEC_FETCH_SOURCES`].
    pub source: &'a str,
    /// Provider id (`sec_edgar`).
    pub source_id: &'a str,
    /// When the receipt became knowable (the fetch).
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
}

/// The `receipt_id` of a row: market, instrument and fetch instant.
pub fn sec_fetch_receipt_id(market: &str, instrument_id: &str, fetched_at_ns: i64) -> String {
    format!("{market}:{instrument_id}:{fetched_at_ns}")
}

/// Validates one `sec_fetch_receipts.v1` row.
pub fn validate_sec_fetch_receipt_row(row: &SecFetchReceiptRow<'_>) -> Result<(), DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    require_instrument_id("instrument_id", row.instrument_id)?;
    if market_id_of(row.instrument_id)? != market {
        return Err(invalid(
            "instrument_id",
            format!(
                "{:?} is not an id of market {}",
                row.instrument_id, row.market
            ),
        ));
    }
    require_ticker("ticker", row.ticker)?;
    if row.cik <= 0 {
        return Err(invalid("cik", format!("{} is not a CIK", row.cik)));
    }
    if row.fetched_at_ns <= 0 {
        return Err(invalid("fetched_at_ns", "not an instant"));
    }
    match row.recent_from_ns {
        Some(from) if from <= 0 || from > row.fetched_at_ns => {
            return Err(invalid(
                "recent_from_ns",
                "not an instant at or before the fetch",
            ));
        }
        None if row.recent_count != 0 => {
            return Err(invalid(
                "recent_from_ns",
                "missing while filings.recent holds filings",
            ));
        }
        Some(_) if row.recent_count <= 0 => {
            return Err(invalid("recent_count", "an oldest filing of an empty list"));
        }
        _ => {}
    }
    if row.recent_count < 0 {
        return Err(invalid("recent_count", "negative"));
    }
    date32_to_iso(row.since_date).map_err(|_| invalid("since_date", "not a calendar date"))?;
    if !SEC_FETCH_SOURCES.contains(&row.source) {
        return Err(invalid(
            "source",
            format!("{:?} is not one of {SEC_FETCH_SOURCES:?}", row.source),
        ));
    }
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    if row.available_at_ns < row.fetched_at_ns {
        return Err(invalid("available_at_ns", "knowable before the fetch"));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    let expected = sec_fetch_receipt_id(row.market, row.instrument_id, row.fetched_at_ns);
    if row.receipt_id != expected {
        return Err(invalid(
            "receipt_id",
            format!(
                "{:?} — the row's own fields make {expected:?}",
                row.receipt_id
            ),
        ));
    }
    Ok(())
}

/// The market-local day (`Date32`) of a receipt's fetch: its partition.
pub fn sec_fetch_receipt_day(row: &SecFetchReceiptRow<'_>) -> Result<i32, DomainError> {
    let market = MarketId::from_code(row.market)
        .map_err(|_| invalid("market", format!("{:?} is not KR or US", row.market)))?;
    i32::try_from(local_day_of_instant(market, row.fetched_at_ns))
        .map_err(|_| invalid("fetched_at_ns", "out of the date range"))
}

pub(super) struct SecFetchReceiptColumns<'a> {
    receipt_id: &'a StringArray,
    market: &'a StringArray,
    instrument_id: &'a StringArray,
    ticker: &'a StringArray,
    cik: &'a Int64Array,
    fetched_at_ns: &'a Int64Array,
    recent_from_ns: &'a Int64Array,
    recent_count: &'a Int64Array,
    recent_truncated: &'a BooleanArray,
    since_date: &'a Date32Array,
    source: &'a StringArray,
    source_id: &'a StringArray,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
}

impl<'a> SecFetchReceiptColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(SecFetchReceiptColumns {
            receipt_id: column(batch, "receipt_id")?,
            market: column(batch, "market")?,
            instrument_id: column(batch, "instrument_id")?,
            ticker: column(batch, "ticker")?,
            cik: column(batch, "cik")?,
            fetched_at_ns: column(batch, "fetched_at_ns")?,
            recent_from_ns: column(batch, "recent_from_ns")?,
            recent_count: column(batch, "recent_count")?,
            recent_truncated: column(batch, "recent_truncated")?,
            since_date: column(batch, "since_date")?,
            source: column(batch, "source")?,
            source_id: column(batch, "source_id")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
        })
    }

    pub(super) fn row(&self, index: usize) -> Result<SecFetchReceiptRow<'a>, DomainError> {
        if self.recent_truncated.is_null(index) {
            return Err(invalid("recent_truncated", "NULL in a non-nullable column"));
        }
        Ok(SecFetchReceiptRow {
            receipt_id: text(self.receipt_id, index, "receipt_id")?,
            market: text(self.market, index, "market")?,
            instrument_id: text(self.instrument_id, index, "instrument_id")?,
            ticker: text(self.ticker, index, "ticker")?,
            cik: number(self.cik, index, "cik")?,
            fetched_at_ns: number(self.fetched_at_ns, index, "fetched_at_ns")?,
            recent_from_ns: (!self.recent_from_ns.is_null(index))
                .then(|| self.recent_from_ns.value(index)),
            recent_count: number(self.recent_count, index, "recent_count")?,
            recent_truncated: self.recent_truncated.value(index),
            since_date: number(self.since_date, index, "since_date")?,
            source: text(self.source, index, "source")?,
            source_id: text(self.source_id, index, "source_id")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
        })
    }
}

/// Hands every row of a committed batch to `visit`, after the same per-row
/// validation a commit runs (a row that no longer validates is an error).
pub fn visit_sec_fetch_receipt_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&SecFetchReceiptRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = SecFetchReceiptColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_sec_fetch_receipt_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of every batch of one commit request, plus one row per
/// `receipt_id` (a receipt is never restated).
pub fn validate_sec_fetch_receipts_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = SecFetchReceiptColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_sec_fetch_receipt_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.receipt_id,
                row.receipt_id.to_owned(),
                0,
                None,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("receipt_id")
}

/// Encodes `sec_fetch_receipts.v1` rows (validated first, then as a batch).
pub fn sec_fetch_receipts_batch(
    rows: &[SecFetchReceiptRow<'_>],
) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_sec_fetch_receipt_row(row).map_err(|err| at_row(index, err))?;
    }
    let recent_from: ArrayRef = Arc::new(Int64Array::from_iter(
        rows.iter().map(|row| row.recent_from_ns),
    ));
    let truncated: ArrayRef = Arc::new(BooleanArray::from_iter(
        rows.iter().map(|row| Some(row.recent_truncated)),
    ));
    let columns = vec![
        utf8(rows.iter().map(|row| row.receipt_id)),
        utf8(rows.iter().map(|row| row.market)),
        utf8(rows.iter().map(|row| row.instrument_id)),
        utf8(rows.iter().map(|row| row.ticker)),
        i64(rows.iter().map(|row| row.cik)),
        i64(rows.iter().map(|row| row.fetched_at_ns)),
        recent_from,
        i64(rows.iter().map(|row| row.recent_count)),
        truncated,
        date32(rows.iter().map(|row| row.since_date)),
        utf8(rows.iter().map(|row| row.source)),
        utf8(rows.iter().map(|row| row.source_id)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
    ];
    let encoded = batch(sec_fetch_receipts_schema(), columns)?;
    validate_sec_fetch_receipts_batches(std::slice::from_ref(&encoded))?;
    Ok(encoded)
}
