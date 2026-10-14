//! `nport_contributions.v1` — what one SEC N-PORT filing reports for one issuer ticker, and an
//! index row per filing (lead 6e 2026-10-15, decision (ii)).
//!
//! The holdings aggregate of a stock for a report date (funds holding it, shares, value) used to
//! be a `features.v1` row per data set: a report date's filings spread over several quarterly
//! data sets, the first data set's partial sum kept the key and the others' filers were dropped
//! (2025-09-30: only the 2026q2 filers). Here each filing's own part is a row, so the aggregate
//! as of any instant is a reader's sum — over each fund (series, else filer) the latest filing
//! for that report date known at the instant (`stock_analysis::nport`) — and no row ever has to
//! judge whether a report date is "complete".
//!
//! # Two kinds of row
//!
//! * `FILING` — one per winning filing of a data set (`contribution_id` = the accession): the
//!   holder it speaks for (`holder_key` = the series id, else `cik:<cik>` — the data set's winner
//!   key) and its name (series name, else the registrant's), the fund's own instrument id when
//!   its class ticker resolved, its net assets (exact, as printed), its report and filing dates,
//!   its holding rows. The reader picks each holder's latest
//!   filing from these, so a later filing that no longer holds a stock removes that stock's part.
//! * `ISSUER` — one per (filing, holding ticker) (`contribution_id` = `<accession>:<ticker>`):
//!   the holding rows of that ticker, the exact sum of their `BALANCE` in shares (`UNIT` = `NS`)
//!   and of their `CURRENCY_VALUE` (N-PORT reports values in U.S. dollars), each with how many
//!   rows were numbers; `instrument_id` = the ticker resolved through the symbol master when the
//!   row was written.
//!
//! # Never restated
//!
//! A filing is what it is: its rows are written once (`contribution_id` = the logical key,
//! revision 0); a data set re-published with other numbers for the same filing is a conflict
//! the writer counts, not a revision.
//!
//! # Partitioned by filing quarter
//!
//! `source=<source_id>/period=<YYYYqN>` (`crate::lake::nport_contributions_segment`), as
//! `relations.v1` partitions `sec_nport`: a data set writes one fresh partition. The row's
//! filing date, when it reads, is in that quarter; its report date is not after the quarter.

use std::sync::Arc;

use arrow::array::{ArrayRef, Date32Array, Int64Array, RecordBatch, StringArray, UInt8Array};

use super::{
    Lineage, at_row, batch, column, date32, date32_to_iso, i64, invalid, number, opt_date32,
    opt_number, opt_text, opt_u8, opt_utf8, require_instrument_id, require_optional_text,
    require_rows, require_text, text, utf8, validate_scaled_value,
};
use crate::arrow_schema::nport_contributions_schema;
use crate::error::DomainError;

/// Dataset name of `nport_contributions.v1`.
pub const NPORT_CONTRIBUTIONS_DATASET: &str = "nport_contributions";
/// The row kinds (module doc).
pub const NPORT_ROW_KINDS: [&str; 2] = ["FILING", "ISSUER"];

/// One row (`nport_contributions.v1`, [`NPORT_CONTRIBUTIONS_DATASET`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NportContributionRow<'a> {
    /// `FILING`: the accession; `ISSUER`: `<accession>:<ticker>` ([`nport_contribution_id`]).
    pub contribution_id: &'a str,
    /// One of [`NPORT_ROW_KINDS`].
    pub row_kind: &'a str,
    /// Provider id (`sec_nport`, the partition's `source=`).
    pub source_id: &'a str,
    /// The filing's accession number.
    pub accession: &'a str,
    /// Whom the filing speaks for: the series id, else `cik:<cik>`.
    pub holder_key: &'a str,
    /// The series id, when the filing has one.
    pub series_id: Option<&'a str>,
    /// `FILING`: the series name, else the registrant's name.
    pub holder_name: Option<&'a str>,
    /// `FILING`: the fund's symbol-master id (its class ticker resolved at the write).
    pub fund_instrument_id: Option<&'a str>,
    /// `FILING`: `NET_ASSETS`, exact, as printed.
    pub net_assets_raw: Option<i64>,
    /// Scale of `net_assets_raw`.
    pub net_assets_scale: Option<u8>,
    /// `REPORT_DATE` (`Date32`).
    pub report_date: i32,
    /// `FILING_DATE` (`Date32`), when it reads.
    pub filing_date: Option<i32>,
    /// `ISSUER`: the holdings' ticker (the data set's identifier, upper-cased and trimmed).
    pub ticker: Option<&'a str>,
    /// `ISSUER`: the ticker's symbol-master id when it resolved at the write.
    pub instrument_id: Option<&'a str>,
    /// Holding rows (`FILING`: the filing's; `ISSUER`: the ticker's).
    pub holdings_n: i64,
    /// `ISSUER`: the exact sum of `BALANCE` over the rows with `UNIT` = `NS`.
    pub shares_raw: Option<i64>,
    /// Scale of `shares_raw`.
    pub shares_scale: Option<u8>,
    /// Rows whose share balance was a number.
    pub shares_n: i64,
    /// `ISSUER`: the exact sum of `CURRENCY_VALUE` (U.S. dollars).
    pub value_raw: Option<i64>,
    /// Scale of `value_raw`.
    pub value_scale: Option<u8>,
    /// Rows whose value was a number.
    pub value_n: i64,
    /// When the data set became knowable (its `Last-Modified`, else the receipt).
    pub available_at_ns: i64,
    /// The receipt.
    pub ingested_at_ns: i64,
}

/// The `contribution_id` of a row: the accession for a `FILING` row, `<accession>:<ticker>` for
/// an `ISSUER` row.
pub fn nport_contribution_id(accession: &str, ticker: Option<&str>) -> String {
    match ticker {
        Some(ticker) => format!("{accession}:{ticker}"),
        None => accession.to_string(),
    }
}

fn no_control(field: &str, value: &str) -> Result<(), DomainError> {
    if value.chars().any(char::is_control) {
        return Err(invalid(field, format!("{value:?} has a control character")));
    }
    Ok(())
}

/// Validates one `nport_contributions.v1` row.
pub fn validate_nport_contribution_row(row: &NportContributionRow<'_>) -> Result<(), DomainError> {
    if !NPORT_ROW_KINDS.contains(&row.row_kind) {
        return Err(invalid(
            "row_kind",
            format!("{:?} is not one of {NPORT_ROW_KINDS:?}", row.row_kind),
        ));
    }
    require_text("source_id", row.source_id)?;
    if !crate::lake::is_feature_set(row.source_id) {
        return Err(invalid(
            "source_id",
            format!("{:?} is not [a-z0-9]+(_[a-z0-9]+)*", row.source_id),
        ));
    }
    require_text("accession", row.accession)?;
    no_control("accession", row.accession)?;
    require_text("holder_key", row.holder_key)?;
    no_control("holder_key", row.holder_key)?;
    require_optional_text("series_id", row.series_id)?;
    require_optional_text("holder_name", row.holder_name)?;
    if let Some(name) = row.holder_name {
        no_control("holder_name", name)?;
    }
    if let Some(id) = row.fund_instrument_id {
        require_instrument_id("fund_instrument_id", id)?;
    }
    validate_scaled_value(
        "net_assets_raw",
        "net_assets_scale",
        row.net_assets_raw,
        row.net_assets_scale,
    )?;
    date32_to_iso(row.report_date).map_err(|_| invalid("report_date", "not a calendar date"))?;
    if let Some(filed) = row.filing_date {
        date32_to_iso(filed).map_err(|_| invalid("filing_date", "not a calendar date"))?;
    }
    if row.holdings_n < 0 || row.shares_n < 0 || row.value_n < 0 {
        return Err(invalid("holdings_n", "a negative count"));
    }
    validate_scaled_value(
        "shares_raw",
        "shares_scale",
        row.shares_raw,
        row.shares_scale,
    )?;
    validate_scaled_value("value_raw", "value_scale", row.value_raw, row.value_scale)?;
    let ticker = match row.row_kind {
        "FILING" => {
            if row.ticker.is_some()
                || row.instrument_id.is_some()
                || row.shares_raw.is_some()
                || row.value_raw.is_some()
                || row.shares_n != 0
                || row.value_n != 0
            {
                return Err(invalid(
                    "row_kind",
                    "a FILING row names no ticker, no instrument and no sums",
                ));
            }
            None
        }
        _ => {
            if row.holder_name.is_some()
                || row.fund_instrument_id.is_some()
                || row.net_assets_raw.is_some()
            {
                return Err(invalid(
                    "row_kind",
                    "an ISSUER row leaves the fund's name, id and size to its FILING row",
                ));
            }
            let ticker = row
                .ticker
                .ok_or_else(|| invalid("ticker", "an ISSUER row names its ticker"))?;
            require_text("ticker", ticker)?;
            no_control("ticker", ticker)?;
            if let Some(id) = row.instrument_id {
                require_instrument_id("instrument_id", id)?;
            }
            if row.holdings_n < 1 {
                return Err(invalid(
                    "holdings_n",
                    "an ISSUER row is at least one holding",
                ));
            }
            if row.shares_n > row.holdings_n || row.value_n > row.holdings_n {
                return Err(invalid("shares_n", "more numbers than holding rows"));
            }
            Some(ticker)
        }
    };
    if row.available_at_ns <= 0 {
        return Err(invalid("available_at_ns", "not an instant"));
    }
    if row.ingested_at_ns < row.available_at_ns {
        return Err(invalid("ingested_at_ns", "ingested before it was knowable"));
    }
    let expected = nport_contribution_id(row.accession, ticker);
    if row.contribution_id != expected {
        return Err(invalid(
            "contribution_id",
            format!(
                "{:?} — the row's own fields make {expected:?}",
                row.contribution_id
            ),
        ));
    }
    Ok(())
}

pub(super) struct NportContributionColumns<'a> {
    contribution_id: &'a StringArray,
    row_kind: &'a StringArray,
    source_id: &'a StringArray,
    accession: &'a StringArray,
    holder_key: &'a StringArray,
    series_id: &'a StringArray,
    holder_name: &'a StringArray,
    fund_instrument_id: &'a StringArray,
    net_assets_raw: &'a Int64Array,
    net_assets_scale: &'a UInt8Array,
    report_date: &'a Date32Array,
    filing_date: &'a Date32Array,
    ticker: &'a StringArray,
    instrument_id: &'a StringArray,
    holdings_n: &'a Int64Array,
    shares_raw: &'a Int64Array,
    shares_scale: &'a UInt8Array,
    shares_n: &'a Int64Array,
    value_raw: &'a Int64Array,
    value_scale: &'a UInt8Array,
    value_n: &'a Int64Array,
    available_at_ns: &'a Int64Array,
    ingested_at_ns: &'a Int64Array,
}

impl<'a> NportContributionColumns<'a> {
    pub(super) fn new(batch: &'a RecordBatch) -> Result<Self, DomainError> {
        Ok(NportContributionColumns {
            contribution_id: column(batch, "contribution_id")?,
            row_kind: column(batch, "row_kind")?,
            source_id: column(batch, "source_id")?,
            accession: column(batch, "accession")?,
            holder_key: column(batch, "holder_key")?,
            series_id: column(batch, "series_id")?,
            holder_name: column(batch, "holder_name")?,
            fund_instrument_id: column(batch, "fund_instrument_id")?,
            net_assets_raw: column(batch, "net_assets_raw")?,
            net_assets_scale: column(batch, "net_assets_scale")?,
            report_date: column(batch, "report_date")?,
            filing_date: column(batch, "filing_date")?,
            ticker: column(batch, "ticker")?,
            instrument_id: column(batch, "instrument_id")?,
            holdings_n: column(batch, "holdings_n")?,
            shares_raw: column(batch, "shares_raw")?,
            shares_scale: column(batch, "shares_scale")?,
            shares_n: column(batch, "shares_n")?,
            value_raw: column(batch, "value_raw")?,
            value_scale: column(batch, "value_scale")?,
            value_n: column(batch, "value_n")?,
            available_at_ns: column(batch, "available_at_ns")?,
            ingested_at_ns: column(batch, "ingested_at_ns")?,
        })
    }

    pub(super) fn row(&self, index: usize) -> Result<NportContributionRow<'a>, DomainError> {
        Ok(NportContributionRow {
            contribution_id: text(self.contribution_id, index, "contribution_id")?,
            row_kind: text(self.row_kind, index, "row_kind")?,
            source_id: text(self.source_id, index, "source_id")?,
            accession: text(self.accession, index, "accession")?,
            holder_key: text(self.holder_key, index, "holder_key")?,
            series_id: opt_text(self.series_id, index),
            holder_name: opt_text(self.holder_name, index),
            fund_instrument_id: opt_text(self.fund_instrument_id, index),
            net_assets_raw: opt_number(self.net_assets_raw, index),
            net_assets_scale: opt_number(self.net_assets_scale, index),
            report_date: number(self.report_date, index, "report_date")?,
            filing_date: opt_number(self.filing_date, index),
            ticker: opt_text(self.ticker, index),
            instrument_id: opt_text(self.instrument_id, index),
            holdings_n: number(self.holdings_n, index, "holdings_n")?,
            shares_raw: opt_number(self.shares_raw, index),
            shares_scale: opt_number(self.shares_scale, index),
            shares_n: number(self.shares_n, index, "shares_n")?,
            value_raw: opt_number(self.value_raw, index),
            value_scale: opt_number(self.value_scale, index),
            value_n: number(self.value_n, index, "value_n")?,
            available_at_ns: number(self.available_at_ns, index, "available_at_ns")?,
            ingested_at_ns: number(self.ingested_at_ns, index, "ingested_at_ns")?,
        })
    }
}

/// Hands every row of a committed batch to `visit`, after the same per-row validation a commit
/// runs.
pub fn visit_nport_contribution_rows(
    batch: &RecordBatch,
    mut visit: impl FnMut(&NportContributionRow<'_>) -> Result<(), DomainError>,
) -> Result<(), DomainError> {
    let columns = NportContributionColumns::new(batch)?;
    for position in 0..batch.num_rows() {
        let row = columns.row(position).map_err(|err| at_row(position, err))?;
        validate_nport_contribution_row(&row).map_err(|err| at_row(position, err))?;
        visit(&row)?;
    }
    Ok(())
}

/// Validates every row of every batch of one commit request, plus one row per
/// `contribution_id` (never restated).
pub fn validate_nport_contributions_batches(batches: &[RecordBatch]) -> Result<(), DomainError> {
    let mut lineage = Lineage::new();
    let mut index = 0;
    for batch in batches {
        let columns = NportContributionColumns::new(batch)?;
        for position in 0..batch.num_rows() {
            let row = columns.row(position).map_err(|err| at_row(index, err))?;
            validate_nport_contribution_row(&row).map_err(|err| at_row(index, err))?;
            lineage.observe(
                index,
                row.contribution_id,
                row.contribution_id.to_owned(),
                0,
                None,
                true,
            )?;
            index += 1;
        }
    }
    lineage.resolve("contribution_id")
}

/// Encodes `nport_contributions.v1` rows (validated first, then as a batch).
pub fn nport_contributions_batch(
    rows: &[NportContributionRow<'_>],
) -> Result<RecordBatch, DomainError> {
    require_rows(rows.len())?;
    for (index, row) in rows.iter().enumerate() {
        validate_nport_contribution_row(row).map_err(|err| at_row(index, err))?;
    }
    let columns: Vec<ArrayRef> = vec![
        utf8(rows.iter().map(|row| row.contribution_id)),
        utf8(rows.iter().map(|row| row.row_kind)),
        utf8(rows.iter().map(|row| row.source_id)),
        utf8(rows.iter().map(|row| row.accession)),
        utf8(rows.iter().map(|row| row.holder_key)),
        opt_utf8(rows.iter().map(|row| row.series_id)),
        opt_utf8(rows.iter().map(|row| row.holder_name)),
        opt_utf8(rows.iter().map(|row| row.fund_instrument_id)),
        Arc::new(Int64Array::from_iter(
            rows.iter().map(|row| row.net_assets_raw),
        )),
        opt_u8(rows.iter().map(|row| row.net_assets_scale)),
        date32(rows.iter().map(|row| row.report_date)),
        opt_date32(rows.iter().map(|row| row.filing_date)),
        opt_utf8(rows.iter().map(|row| row.ticker)),
        opt_utf8(rows.iter().map(|row| row.instrument_id)),
        i64(rows.iter().map(|row| row.holdings_n)),
        Arc::new(Int64Array::from_iter(rows.iter().map(|row| row.shares_raw))),
        opt_u8(rows.iter().map(|row| row.shares_scale)),
        i64(rows.iter().map(|row| row.shares_n)),
        Arc::new(Int64Array::from_iter(rows.iter().map(|row| row.value_raw))),
        opt_u8(rows.iter().map(|row| row.value_scale)),
        i64(rows.iter().map(|row| row.value_n)),
        i64(rows.iter().map(|row| row.available_at_ns)),
        i64(rows.iter().map(|row| row.ingested_at_ns)),
    ];
    let encoded = batch(nport_contributions_schema(), columns)?;
    validate_nport_contributions_batches(std::slice::from_ref(&encoded))?;
    Ok(encoded)
}

/// A row's partition check: `source=<source_id>/period=<YYYYqN>`; the filing date, when it
/// reads, inside that quarter; the report date not after it.
pub(super) fn check_nport_contribution_partition(
    partition: &str,
    row: &NportContributionRow<'_>,
) -> Result<(), DomainError> {
    let quarter = partition
        .strip_prefix(&format!("source={}/period=", row.source_id))
        .and_then(crate::lake::RelationsPeriod::parse);
    let Some(crate::lake::RelationsPeriod::Quarter { year, quarter }) = quarter else {
        return Err(invalid(
            "filing_date",
            format!(
                "a row belongs in source={}/period=YYYYqN, not {partition:?}",
                row.source_id
            ),
        ));
    };
    let quarter_of = |days: i32| -> Result<(i32, u8), DomainError> {
        let iso = date32_to_iso(days).map_err(|_| invalid("filing_date", "not a calendar date"))?;
        let y: i32 = iso[..4]
            .parse()
            .map_err(|_| invalid("filing_date", "not a date"))?;
        let m: u8 = iso[5..7]
            .parse()
            .map_err(|_| invalid("filing_date", "not a date"))?;
        Ok((y, (m - 1) / 3 + 1))
    };
    if let Some(filed) = row.filing_date
        && quarter_of(filed)? != (year, quarter)
    {
        return Err(invalid(
            "filing_date",
            format!("filed outside {year}q{quarter}, the partition {partition:?}"),
        ));
    }
    if quarter_of(row.report_date)? > (year, quarter) {
        return Err(invalid(
            "report_date",
            format!("reported after {year}q{quarter}, the partition {partition:?}"),
        ));
    }
    Ok(())
}
