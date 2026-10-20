//! The KR filings list the company analysis reads (`dart_filings.v1`, company_analysis KR port —
//! lead 6e 2026-10-15, `docs/research/2026-10-15-company-analysis-v1-contract-map-kr.md` §2.4):
//! every OpenDART `list.json` filing of the listed companies (classes [`CLASSES`]), all filing
//! types, originals and corrections alike (no `pblntf_ty`, `last_reprt_at` unset — the retired
//! Python per-company query's rule), read market-wide a receipt day at a time by `stock-filings
//! dart-filings`, so the disclosures section reads the lake instead of asking DART per company.
//!
//! * `FILING` rows: one per receipt (`row_key` = `rcept_no`, DART's own id — a correction is
//!   another receipt), the list's fields as DART states them: `corp_code`, `corp_name`,
//!   `stock_code` (absent when blank), `corp_cls`, `report_nm`, `flr_nm`, `rcept_dt`, `rm`. An entry
//!   without a 14-digit receipt, an 8-digit corp code, an 8-digit receipt day or a title is no row.
//! * `READ` rows: one per receipt day and class (`row_key` = `read|<YYYY-MM-DD>|<class>`): `status`
//!   [`OK`] (every page read, as many rows as DART's `total_count`) · [`EMPTY`] (DART: no data) ·
//!   [`INCOMPLETE`] (fewer rows than DART counted — the list moved under the pages, or a page failed
//!   after the first) · `FAILED:<code>` (the first page failed); `items` the rows listed, `total`
//!   DART's count. A complete read (`OK` · `EMPTY`) is never replaced by a later incomplete one; of
//!   two complete reads the row keeps the first's instant (`available_at_ns`) and the latest's
//!   instant and counts (`last_seen_ns`, `items`, `total`). A reader tells "no filing that day" from
//!   "not read" ([`complete_days`]).
//! * PIT: a filing's `available_at_ns` = the first read that listed it (kept on merge),
//!   `last_seen_ns` the latest; a later read's different fields are not taken (a back-dated cutoff
//!   sees what was listed then). The first run's backfill is first seen at that run: a document
//!   assembled at a cutoff before it sees none of those filings (the US `sec_filings` rule).
//! * Partition `market=KR/month=<YYYY-MM of rcept_dt>` (a read row's month = its day's); rows
//!   ordered by corp code, then key (the read rows, without a company, first). A commit merges the
//!   fresh rows into each month it touches and writes it whole.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use arrow::array::{Date32Array, Int64Array, RecordBatch, StringArray};
use chrono::NaiveDate;
use serde_json::Value;
use stock_lake::analysis_schema::{DART_FILINGS_DATASET, DART_FILINGS_V1, dart_filings_schema_v1};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_i64, opt_str};

/// The market.
pub const MARKET: &str = "KR";
/// The listed classes read (KOSPI, KOSDAQ, KONEX).
pub const CLASSES: [&str; 3] = ["Y", "K", "N"];
/// The endpoint the rows came from.
pub const SOURCE_REVISION: &str = "opendart:/api/list.json";
/// A filing row.
pub const FILING: &str = "FILING";
/// A read row.
pub const READ: &str = "READ";
/// A read of every page, as many rows as DART counted.
pub const OK: &str = "OK";
/// A read DART answered with no data.
pub const EMPTY: &str = "EMPTY";
/// A read with fewer rows than DART counted.
pub const INCOMPLETE: &str = "INCOMPLETE";
/// The lake key.
pub const KEY_COLUMNS: [&str; 1] = ["row_key"];

/// One `dart_filings.v1` row (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct FilingRow {
    /// `KR`.
    pub market: String,
    /// [`FILING`] · [`READ`].
    pub row_kind: String,
    /// `rcept_no` · `read|<YYYY-MM-DD>|<class>`.
    pub row_key: String,
    /// DART's receipt number (a filing).
    pub rcept_no: Option<String>,
    /// DART's company code (a filing).
    pub corp_code: Option<String>,
    /// The company name DART lists (a filing).
    pub corp_name: Option<String>,
    /// The listed stock code (a filing; absent when DART leaves it blank).
    pub stock_code: Option<String>,
    /// The listed class: the filing's, or the class a read asked.
    pub corp_cls: String,
    /// The report title (a filing).
    pub report_nm: Option<String>,
    /// The filer (a filing).
    pub flr_nm: Option<String>,
    /// The receipt day (a filing's; a read's day), Date32.
    pub rcept_dt: i32,
    /// DART's remark marks (a filing).
    pub rm: Option<String>,
    /// A read's status.
    pub status: Option<String>,
    /// A read's rows listed.
    pub items: Option<i64>,
    /// A read's `total_count`.
    pub total: Option<i64>,
    /// The first read that listed it (a read: its first complete instant), UTC ns.
    pub available_at_ns: i64,
    /// The latest read that listed it, UTC ns.
    pub last_seen_ns: i64,
    /// [`SOURCE_REVISION`].
    pub source_revision: String,
    /// The run that collected it, UTC ns.
    pub collected_at_ns: i64,
}

impl FilingRow {
    /// A read row.
    pub fn is_read(&self) -> bool {
        self.row_kind == READ
    }

    /// A read that saw the whole day's list ([`OK`] · [`EMPTY`]).
    pub fn is_complete(&self) -> bool {
        self.is_read() && matches!(self.status.as_deref(), Some(OK | EMPTY))
    }

    /// The row's partition month (`YYYY-MM` of its receipt day).
    ///
    /// # Errors
    ///
    /// A day out of the calendar.
    pub fn month(&self) -> Result<String> {
        let day = crate::time::date_of(self.rcept_dt)
            .ok_or_else(|| invalid(format!("dart_filings: {} day out of range", self.row_key)))?;
        Ok(day.format("%Y-%m").to_string())
    }

    fn order(&self) -> (&str, &str) {
        (self.corp_code.as_deref().unwrap_or_default(), &self.row_key)
    }
}

/// `market=KR/month=<YYYY-MM>`.
pub fn partition(month: &str) -> String {
    format!("market={MARKET}/month={month}")
}

/// A read row's key.
pub fn read_key(day: NaiveDate, class: &str) -> String {
    format!("read|{}|{class}", day.format("%Y-%m-%d"))
}

fn text(entry: &Value, name: &str) -> Option<String> {
    let value = entry[name].as_str()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn digits(value: &str, width: usize) -> bool {
    value.len() == width && value.bytes().all(|b| b.is_ascii_digit())
}

/// The filing row of one `list.json` entry received at `received_ns` by the run of
/// `collected_ns`; `None` when the entry lacks a receipt, a company code, a receipt day or a title
/// (module doc).
pub fn filing(entry: &Value, received_ns: i64, collected_ns: i64) -> Option<FilingRow> {
    let rcept_no = text(entry, "rcept_no").filter(|v| digits(v, 14))?;
    let corp_code = text(entry, "corp_code").filter(|v| digits(v, 8))?;
    let day = text(entry, "rcept_dt")
        .filter(|v| digits(v, 8))
        .and_then(|v| NaiveDate::parse_from_str(&v, "%Y%m%d").ok())?;
    let report_nm = text(entry, "report_nm")?;
    Some(FilingRow {
        market: MARKET.to_owned(),
        row_kind: FILING.to_owned(),
        row_key: rcept_no.clone(),
        rcept_no: Some(rcept_no),
        corp_code: Some(corp_code),
        corp_name: text(entry, "corp_name"),
        stock_code: text(entry, "stock_code"),
        corp_cls: text(entry, "corp_cls").unwrap_or_default(),
        report_nm: Some(report_nm),
        flr_nm: text(entry, "flr_nm"),
        rcept_dt: crate::time::date32(day),
        rm: text(entry, "rm"),
        status: None,
        items: None,
        total: None,
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_revision: SOURCE_REVISION.to_owned(),
        collected_at_ns: collected_ns,
    })
}

/// The read row of `class`'s list on receipt day `day` (module doc).
pub fn read_row(
    day: NaiveDate,
    class: &str,
    status: &str,
    items: Option<i64>,
    total: Option<i64>,
    received_ns: i64,
    collected_ns: i64,
) -> FilingRow {
    FilingRow {
        market: MARKET.to_owned(),
        row_kind: READ.to_owned(),
        row_key: read_key(day, class),
        rcept_no: None,
        corp_code: None,
        corp_name: None,
        stock_code: None,
        corp_cls: class.to_owned(),
        report_nm: None,
        flr_nm: None,
        rcept_dt: crate::time::date32(day),
        rm: None,
        status: Some(status.to_owned()),
        items,
        total,
        available_at_ns: received_ns,
        last_seen_ns: received_ns,
        source_revision: SOURCE_REVISION.to_owned(),
        collected_at_ns: collected_ns,
    }
}

/// The batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(rows: &[FilingRow]) -> Result<RecordBatch> {
    let table = Table::new(dart_filings_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "market", s(&r.market))?;
        table.set(&mut c, "row_kind", s(&r.row_kind))?;
        table.set(&mut c, "row_key", s(&r.row_key))?;
        table.set(&mut c, "rcept_no", Cell::opt_str(r.rcept_no.clone()))?;
        table.set(&mut c, "corp_code", Cell::opt_str(r.corp_code.clone()))?;
        table.set(&mut c, "corp_name", Cell::opt_str(r.corp_name.clone()))?;
        table.set(&mut c, "stock_code", Cell::opt_str(r.stock_code.clone()))?;
        table.set(&mut c, "corp_cls", s(&r.corp_cls))?;
        table.set(&mut c, "report_nm", Cell::opt_str(r.report_nm.clone()))?;
        table.set(&mut c, "flr_nm", Cell::opt_str(r.flr_nm.clone()))?;
        table.set(&mut c, "rcept_dt", Cell::Date(r.rcept_dt))?;
        table.set(&mut c, "rm", Cell::opt_str(r.rm.clone()))?;
        table.set(&mut c, "status", Cell::opt_str(r.status.clone()))?;
        table.set(&mut c, "items", Cell::opt_i64(r.items))?;
        table.set(&mut c, "total", Cell::opt_i64(r.total))?;
        table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
        table.set(&mut c, "last_seen_ns", Cell::I64(r.last_seen_ns))?;
        table.set(&mut c, "source_revision", s(&r.source_revision))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(r.collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<FilingRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let i = |name: &str| column::<Int64Array>(batch, name);
    let (market, kind, key, rcept_no, corp_code, corp_name, stock_code) = (
        s("market")?,
        s("row_kind")?,
        s("row_key")?,
        s("rcept_no")?,
        s("corp_code")?,
        s("corp_name")?,
        s("stock_code")?,
    );
    let (corp_cls, report_nm, flr_nm, rm, status, revision) = (
        s("corp_cls")?,
        s("report_nm")?,
        s("flr_nm")?,
        s("rm")?,
        s("status")?,
        s("source_revision")?,
    );
    let day = column::<Date32Array>(batch, "rcept_dt")?;
    let (items, total, available, last_seen, collected) = (
        i("items")?,
        i("total")?,
        i("available_at_ns")?,
        i("last_seen_ns")?,
        i("collected_at_ns")?,
    );
    let owned = |array: &StringArray, k: usize| opt_str(array, k).map(str::to_owned);
    Ok((0..batch.num_rows())
        .map(|k| FilingRow {
            market: market.value(k).to_owned(),
            row_kind: kind.value(k).to_owned(),
            row_key: key.value(k).to_owned(),
            rcept_no: owned(rcept_no, k),
            corp_code: owned(corp_code, k),
            corp_name: owned(corp_name, k),
            stock_code: owned(stock_code, k),
            corp_cls: corp_cls.value(k).to_owned(),
            report_nm: owned(report_nm, k),
            flr_nm: owned(flr_nm, k),
            rcept_dt: day.value(k),
            rm: owned(rm, k),
            status: owned(status, k),
            items: opt_i64(items, k),
            total: opt_i64(total, k),
            available_at_ns: available.value(k),
            last_seen_ns: last_seen.value(k),
            source_revision: revision.value(k).to_owned(),
            collected_at_ns: collected.value(k),
        })
        .collect())
}

/// Every row of one month's partition (empty when nothing is committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_month(lake: &Path, month: &str) -> Result<Vec<FilingRow>> {
    Ok(read_month_held(lake, month)?.1)
}

/// One month's rows with the generation they were read at (`(None, [])` = nothing committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_month_held(lake: &Path, month: &str) -> Result<(Option<u64>, Vec<FilingRow>)> {
    let Some((generation, batches)) =
        read_committed(lake, DART_FILINGS_DATASET, &partition(month))?
    else {
        return Ok((None, Vec::new()));
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok((Some(generation), out))
}

/// The generation `CURRENT` names for one month (`None` = nothing committed).
///
/// # Errors
///
/// `CURRENT` cannot be read.
pub fn month_generation(lake: &Path, month: &str) -> Result<Option<u64>> {
    crate::ingest::committed_generation(lake, DART_FILINGS_DATASET, &partition(month))
}

/// `held` with `fresh` merged in (module doc): a filing already held keeps its first read and
/// fields and takes the later `last_seen_ns`; a read follows the module doc's rule; the rest is
/// added. Ordered by corp code, then key.
pub fn merge(held: Vec<FilingRow>, fresh: Vec<FilingRow>) -> Vec<FilingRow> {
    let mut rows: BTreeMap<String, FilingRow> = BTreeMap::new();
    for row in held.into_iter().chain(fresh) {
        match rows.entry(row.row_key.clone()) {
            Entry::Vacant(slot) => {
                slot.insert(row);
            }
            Entry::Occupied(mut slot) => {
                let kept = slot.get_mut();
                if !kept.is_read() {
                    kept.last_seen_ns = kept.last_seen_ns.max(row.last_seen_ns);
                } else if row.is_complete() && kept.is_complete() {
                    let first = kept.available_at_ns.min(row.available_at_ns);
                    if row.last_seen_ns >= kept.last_seen_ns {
                        *kept = row;
                    }
                    kept.available_at_ns = first;
                } else if row.is_complete()
                    || (!kept.is_complete() && row.last_seen_ns >= kept.last_seen_ns)
                {
                    *kept = row;
                }
            }
        }
    }
    let mut out: Vec<FilingRow> = rows.into_values().collect();
    out.sort_by(|a, b| a.order().cmp(&b.order()));
    out
}

/// Merges `fresh` into each month partition it touches ([`merge`]) and commits them (a partition
/// whose content did not change writes nothing).
///
/// # Errors
///
/// A day out of the calendar; a partition that cannot be read; a row the contract refuses; the
/// lake refused a commit (the months before it stay committed).
pub fn commit(lake: &Path, fresh: Vec<FilingRow>) -> Result<Vec<CommitReport>> {
    let mut by_month: BTreeMap<String, Vec<FilingRow>> = BTreeMap::new();
    for row in fresh {
        by_month.entry(row.month()?).or_default().push(row);
    }
    let mut out = Vec::new();
    for (month, rows) in by_month {
        let merged = merge(read_month(lake, &month)?, rows);
        out.push(commit_one(
            lake,
            DART_FILINGS_DATASET,
            DART_FILINGS_V1,
            &partition(&month),
            batch(&merged)?,
            &KEY_COLUMNS,
            &[format!("source:{SOURCE_REVISION}")],
        )?);
    }
    Ok(out)
}

/// The `YYYY-MM` labels of the months `from ..= to`.
pub fn months(from: NaiveDate, to: NaiveDate) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut day = from;
    while day <= to {
        let label = day.format("%Y-%m").to_string();
        if out.last() != Some(&label) {
            out.push(label);
        }
        day = match day.succ_opt() {
            Some(next) => next,
            None => break,
        };
    }
    out
}

/// The read rows of `months`' partitions, by (receipt day, class).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn reads(lake: &Path, months: &[String]) -> Result<HashMap<(NaiveDate, String), FilingRow>> {
    let mut out = HashMap::new();
    for month in months {
        for row in read_month(lake, month)? {
            if !row.is_read() {
                continue;
            }
            let Some(day) = crate::time::date_of(row.rcept_dt) else {
                continue;
            };
            out.insert((day, row.corp_cls.clone()), row);
        }
    }
    Ok(out)
}

/// The receipt days of `months` whose every class had a complete read at or before `cutoff_ns`
/// (module doc) — the days on which "no filing" is a fact.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn complete_days(
    lake: &Path,
    months: &[String],
    cutoff_ns: i64,
) -> Result<BTreeSet<NaiveDate>> {
    let held = reads(lake, months)?;
    let mut days: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for ((day, _), row) in &held {
        if row.is_complete() && row.available_at_ns <= cutoff_ns {
            *days.entry(*day).or_default() += 1;
        }
    }
    Ok(days
        .into_iter()
        .filter(|(_, classes)| *classes == CLASSES.len())
        .map(|(day, _)| day)
        .collect())
}

/// The filings of company `corp_code` received `from ..= to` and listed at or before `cutoff_ns`,
/// newest receipt first.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn of_company(
    lake: &Path,
    corp_code: &str,
    from: NaiveDate,
    to: NaiveDate,
    cutoff_ns: i64,
) -> Result<Vec<FilingRow>> {
    let (low, high) = (crate::time::date32(from), crate::time::date32(to));
    let mut out = Vec::new();
    for month in months(from, to) {
        out.extend(read_month(lake, &month)?.into_iter().filter(|row| {
            !row.is_read()
                && row.corp_code.as_deref() == Some(corp_code)
                && (low..=high).contains(&row.rcept_dt)
                && row.available_at_ns <= cutoff_ns
        }));
    }
    out.sort_by(|a, b| b.row_key.cmp(&a.row_key));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    fn entry(rcept_no: &str, corp: &str, title: &str, rcept_dt: &str) -> Value {
        json!({"corp_code": corp, "corp_name": "삼성전자", "stock_code": "005930", "corp_cls": "Y",
               "report_nm": title, "rcept_no": rcept_no, "flr_nm": "삼성전자", "rcept_dt": rcept_dt,
               "rm": "유"})
    }

    /// An entry becomes a row as DART states it; one without a 14-digit receipt, an 8-digit corp
    /// code, a receipt day or a title is no row; a blank stock code is absent.
    #[test]
    fn entries_become_filings() {
        let row = filing(
            &entry(
                "20261015000123",
                "00126380",
                "주요사항보고서(자기주식취득결정)",
                "20261015",
            ),
            5,
            9,
        )
        .expect("a filing");
        assert_eq!(row.row_key, "20261015000123");
        assert_eq!(row.corp_code.as_deref(), Some("00126380"));
        assert_eq!(row.rcept_dt, crate::time::date32(day("2026-10-15")));
        assert_eq!(row.rm.as_deref(), Some("유"));
        assert_eq!((row.available_at_ns, row.collected_at_ns), (5, 9));
        assert_eq!(row.month().expect("a month"), "2026-10");
        assert!(filing(&entry("2026101500012", "00126380", "x", "20261015"), 5, 9).is_none());
        assert!(filing(&entry("20261015000123", "126380", "x", "20261015"), 5, 9).is_none());
        assert!(filing(&entry("20261015000123", "00126380", " ", "20261015"), 5, 9).is_none());
        assert!(
            filing(
                &entry("20261015000123", "00126380", "x", "2026-10-15"),
                5,
                9
            )
            .is_none()
        );
        let mut unlisted = entry("20261015000124", "00999999", "x", "20261015");
        unlisted["stock_code"] = json!(" ");
        assert_eq!(filing(&unlisted, 5, 9).expect("a filing").stock_code, None);
    }

    /// A filing keeps its first read and fields; a complete read keeps its first instant and takes
    /// the latest counts, and is not replaced by a later incomplete one; an incomplete read is
    /// replaced by a later read.
    #[test]
    fn merge_keeps_first_receipts_and_complete_reads() {
        let first = filing(
            &entry("20261015000123", "00126380", "원래 제목", "20261015"),
            10,
            10,
        )
        .unwrap();
        let mut later = filing(
            &entry("20261015000123", "00126380", "바뀐 제목", "20261015"),
            20,
            20,
        )
        .unwrap();
        later.rm = Some("정".to_owned());
        let d = day("2026-10-15");
        let ok1 = read_row(d, "Y", OK, Some(150), Some(150), 10, 10);
        let ok2 = read_row(d, "Y", OK, Some(152), Some(152), 30, 30);
        let partial = read_row(d, "Y", INCOMPLETE, Some(90), Some(152), 40, 40);
        let k_partial = read_row(d, "K", INCOMPLETE, Some(10), Some(120), 10, 10);
        let k_ok = read_row(d, "K", OK, Some(120), Some(120), 20, 20);
        let rows = merge(vec![first, ok1, k_partial], vec![later, ok2, partial, k_ok]);
        let by_key: HashMap<&str, &FilingRow> =
            rows.iter().map(|r| (r.row_key.as_str(), r)).collect();
        let filing = by_key["20261015000123"];
        assert_eq!(filing.report_nm.as_deref(), Some("원래 제목"));
        assert_eq!((filing.available_at_ns, filing.last_seen_ns), (10, 20));
        let y = by_key[read_key(d, "Y").as_str()];
        assert_eq!(
            (
                y.status.as_deref(),
                y.items,
                y.available_at_ns,
                y.last_seen_ns
            ),
            (Some(OK), Some(152), 10, 30)
        );
        let k = by_key[read_key(d, "K").as_str()];
        assert_eq!((k.status.as_deref(), k.available_at_ns), (Some(OK), 20));
        // Reads (no company) first, then by corp code.
        assert!(rows[0].is_read() && !rows.last().unwrap().is_read());
    }

    /// The months of a span, each once, in order.
    #[test]
    fn months_span_the_range() {
        assert_eq!(
            months(day("2026-09-29"), day("2026-11-02")),
            ["2026-09", "2026-10", "2026-11"]
        );
        assert_eq!(months(day("2026-10-15"), day("2026-10-15")), ["2026-10"]);
    }
}
