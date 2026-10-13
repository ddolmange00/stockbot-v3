//! `dart_list_receipts.v1` — one complete read of a KST day's DART filing list (lead 6e
//! 2026-10-14; the reader is the runner's `catalyst_today`, `composition/disclosure.rs`).
//!
//! The KR poll (`poll_adverse_disclosures`) reads DART `list.json` for the day — the filing
//! types it names (`I` 거래소공시, `B` 주요사항보고), every page, all companies — and keeps every
//! listed company's filings in `events.v1`. A company that filed nothing leaves no row, so
//! without a receipt "no filing today" and "not read" look the same. A receipt says the list of
//! `list_date` was read whole: as DART published it when the read began (`fetched_at_ns`, the
//! first page's response — a filing published while the pages were read can shift a page
//! boundary, so the read covers only through its start), every page of every type in
//! `list_types`, `rows_read` equal to DART's own `total_count`. A read short of DART's count
//! writes no receipt: not read.
//!
//! It states nothing about filing types it did not read (대량보유 `D` among them) nor about
//! DART's own publication lag: complete as DART published it, not every filing DART received.
//!
//! # Clocks
//!
//! `fetched_at_ns` = the first page's response; `completed_at_ns` = the last page's;
//! `available_at_ns` = the last (the read is this system's own observation, whole only then);
//! `ingested_at_ns` = our commit. The runner reads a receipt from its commit.
//!
//! # Partitioned by day
//!
//! `market=KR/period=<YYYY-MM-DD of fetched_at, KST>` (`crate::lake::dart_list_receipts_partition`):
//! the poll commits every 300 s and a commit rewrites its partition. One receipt per read, never
//! restated (`receipt_id` = list date and fetch instant).

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray};

use super::{
    Lineage, at_row, batch, column, date32, date32_to_iso, i64, invalid, local_day_of_instant,
    number, require_rows, require_text, text, utf8,
};
use crate::arrow_schema::dart_list_receipts_schema;
use crate::error::DomainError;
use crate::market::MarketId;

/// Dataset name of `dart_list_receipts.v1`.
pub const DART_LIST_RECEIPTS_DATASET: &str = "dart_list_receipts";
/// Which run read the list: the 300 s poll or a backfill.
pub const DART_LIST_SOURCES: [&str; 2] = ["poll", "backfill"];
/// The DART `pblntf_ty` codes a receipt may name (`A` 정기공시 … `J` 공정위공시).
pub const DART_LIST_TYPES: [&str; 10] = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"];

/// One receipt (`dart_list_receipts.v1`, [`DART_LIST_RECEIPTS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DartListReceiptRow<'a> {
    /// Immutable identity ([`dart_list_receipt_id`]).
    pub receipt_id: &'a str,
    /// `KR` (DART lists KR filings only).
    pub market: &'a str,
    /// The KST day whose list was read (`Date32`).
    pub list_date: i32,
    /// The filing types read, comma-separated in DART's order (`I,B`): each of
    /// [`DART_LIST_TYPES`], once.
    pub list_types: &'a str,
    /// Pages read over every type.
    pub pages: i64,
    /// Filings the pages held.
    pub rows_read: i64,
    /// DART's own `total_count` over every type — equal to `rows_read` (a read short of it
    /// writes no receipt).
    pub total_count: i64,
    /// The first page's response: what the read covers through.
    pub fetched_at_ns: i64,
    /// The last page's response.
    pub completed_at_ns: i64,
    /// One of [`DART_LIST_SOURCES`].
    pub source: &'a str,
    /// Provider id (`dart_list_poll`).
    pub source_id: &'a str,
    /// When the receipt became knowable (the read completed).
    pub available_at_ns: i64,
    /// Our commit.
    pub ingested_at_ns: i64,
}

/// The `receipt_id` of a row: market, list date (ISO) and fetch instant.
pub fn dart_list_receipt_id(market: &str, list_date_iso: &str, fetched_at_ns: i64) -> String {
    format!("{market}:{list_date_iso}:{fetched_at_ns}")
}

/// Validates one `dart_list_receipts.v1` row.
pub fn validate_dart_list_receipt_row(row: &DartListReceiptRow<'_>) -> Result<(), DomainError> {
    if row.market != MarketId::Kr.code() {
        return Err(invalid(
            "market",
            format!("{:?} — a DART list is KR's", row.market),
        ));
    }
    let list_iso =
        date32_to_iso(row.list_date).map_err(|_| invalid("list_date", "not a calendar date"))?;
    let mut seen: Vec<&str> = Vec::new();
    for code in row.list_types.split(',') {
        if !DART_LIST_TYPES.contains(&code) || seen.contains(&code) {
            return Err(invalid(
                "list_types",
                format!(
                    "{:?} is not distinct DART pblntf_ty codes, comma-separated",
                    row.list_types
                ),
            ));
        }
        seen.push(code);
    }
    if row.pages < 1 {
        return Err(invalid("pages", "a read opens at least one page"));
    }
    if row.rows_read < 0 || row.total_count < 0 {
        return Err(invalid("rows_read", "negative"));
    }
    if row.rows_read != row.total_count {
        return Err(invalid(
            "rows_read",
            format!(
                "{} read of DART's {} — a short read writes no receipt",
                row.rows_read, row.total_count
            ),
        ));
    }
    if row.fetched_at_ns <= 0 {
        return Err(invalid("fetched_at_ns", "not an instant"));
    }
    if row.completed_at_ns < row.fetched_at_ns {
        return Err(invalid("completed_at_ns", "before the first page"));
    }
    let fetch_day = local_day_of_instant(MarketId::Kr, row.fetched_at_ns);
    if i64::from(row.list_date) > fetch_day {
        return Err(invalid(
            "list_date",
            format!("{list_iso} is after the fetch's KST day"),
        ));
    }
    if !DART_LIST_SOURCES.contains(&row.source) {
        return Err(invalid(
            "source",
            format!("{:?} is not one of {DART_LIST_SOURCES:?}", row.source),
        ));
    }
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    if row.available_at_ns < row.completed_at_ns {
        return Err(invalid(
            "available_at_ns",
            "knowable before the read completed",
        ));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    let expected = dart_list_receipt_id(row.market, &list_iso, row.fetched_at_ns);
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

/// The KST day (`Date32`) of a receipt's fetch: its partition.
pub fn dart_list_receipt_day(row: &DartListReceiptRow<'_>) -> Result<i32, DomainError> {
    i32::try_from(local_day_of_instant(MarketId::Kr, row.fetched_at_ns))
        .map_err(|_| invalid("fetched_at_ns", "out of the date range"))
}

pub(super) struct DartListReceiptColumns<'a> {
    receipt_id: &'a StringArray,
    market: &'a StringArray,
    list_date: &'a Date32Array,
    list_types: &'a StringArray,
    pages: &'a Int64Array,
    rows_read: &'a Int64Array,
    total_count: &'a Int64Array,
    fetched_at_ns: &'a Int64Array,
    completed_at_ns: &'a Int64Array,
    source: &'a StringArray,
    source_id: &'a StringArray,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
}

impl<'a> DartListReceiptColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(DartListReceiptColumns {
            receipt_id: column(batch, "receipt_id")?,
            market: column(batch, "market")?,
            list_date: column(batch, "list_date")?,
            list_types: column(batch, "list_types")?,
            pages: column(batch, "pages")?,
            rows_read: column(batch, "rows_read")?,
            total_count: column(batch, "total_count")?,
            fetched_at_ns: column(batch, "fetched_at_ns")?,
            completed_at_ns: column(batch, "completed_at_ns")?,
            source: column(batch, "source")?,
            source_id: column(batch, "source_id")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
        })
    }

    pub(super) fn row(&self, index: usize) -> Result<DartListReceiptRow<'a>, DomainError> {
        Ok(DartListReceiptRow {
            receipt_id: text(self.receipt_id, index, "receipt_id")?,
            market: text(self.market, index, "market")?,
            list_date: number(self.list_date, index, "list_date")?,
            list_types: text(self.list_types, index, "list_types")?,
            pages: number(self.pages, index, "pages")?,
            rows_read: number(self.rows_read, index, "rows_read")?,
            total_count: number(self.total_count, index, "total_count")?,
            fetched_at_ns: number(self.fetched_at_ns, index, "fetched_at_ns")?,
            completed_at_ns: number(self.completed_at_ns, index, "completed_at_ns")?,
            source: text(self.source, index, "source")?,
            source_id: text(self.source_id, index, "source_id")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
        })
    }
}

/// Hands every row of a committed batch to `visit`, after the same per-row validation a commit
/// runs (a row that no longer validates is an error).
pub fn visit_dart_list_receipt_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&DartListReceiptRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = DartListReceiptColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_dart_list_receipt_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of every batch of one commit request, plus one row per `receipt_id` (a
/// receipt is never restated).
pub fn validate_dart_list_receipts_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = DartListReceiptColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_dart_list_receipt_row(&row).map_err(|err| at_row(index, err))?;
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

/// Encodes `dart_list_receipts.v1` rows (validated first, then as a batch).
pub fn dart_list_receipts_batch(
    rows: &[DartListReceiptRow<'_>],
) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_dart_list_receipt_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns = vec![
        utf8(rows.iter().map(|row| row.receipt_id)),
        utf8(rows.iter().map(|row| row.market)),
        date32(rows.iter().map(|row| row.list_date)),
        utf8(rows.iter().map(|row| row.list_types)),
        i64(rows.iter().map(|row| row.pages)),
        i64(rows.iter().map(|row| row.rows_read)),
        i64(rows.iter().map(|row| row.total_count)),
        i64(rows.iter().map(|row| row.fetched_at_ns)),
        i64(rows.iter().map(|row| row.completed_at_ns)),
        utf8(rows.iter().map(|row| row.source)),
        utf8(rows.iter().map(|row| row.source_id)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
    ];
    let encoded = batch(dart_list_receipts_schema(), columns)?;
    validate_dart_list_receipts_batches(std::slice::from_ref(&encoded))?;
    Ok(encoded)
}
