//! One filer's SEC record as the company analysis reads it, read **once** per document for every SEC
//! section (disclosures, equity supply, governance's Form 4 and 13D/G, the 13F CUSIP link):
//! `sec_filings.v1` and `sec_filers.v1` of the filer's bucket ([`crate::sec_filings`]), the filing
//! files of `sec_documents.v1` of the years the wanted filings span and the fetcher's per-filer
//! record (`secdoc_<cik>`, [`crate::sec_documents`]), the filer's `sec_schedule13.v1` rows
//! ([`crate::sec_schedule13`]) — instead of the submissions answer and the documents every Python
//! loader fetched (`SecSubmissionsClient.fetch_filings`, `parse_sec_filings`, `parse_form4_filings`).
//!
//! * The selection is T4.1-A's ([`crate::sec_documents::latest`]: accepted by the cutoff with a
//!   primary document, latest accepted first; [`crate::sec_documents::list_read`]: whether the list
//!   is held over the window the filings span), each set's own limit.
//! * The Python's per-filing fields ([`Filing`], `SecFiling`): the accession, the form, the filing
//!   day, the acceptance as `isoformat()`, the report day, the primary document's base name, the
//!   8-K items normalized ([`normalize_8k_items`]), the archive URL.
//! * A list not held over its window ([`list_note`]) — never read, read short of the window, read
//!   too long ago — is stated with its cause; a file the dataset lacks is named with the fetcher's
//!   cause by the readers.

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::py_compat::isoformat_utc;
use crate::sec_documents::{
    DISCLOSURE_DOCUMENTS, DISCLOSURE_FORMS, FilerRecord, FilingDocuments, SCHEDULE13_DOCUMENTS,
    SCHEDULE13_FORMS, SUPPLY_DOCUMENTS, SUPPLY_FORMS, SecDocument, filing_documents, latest,
    list_read, read_filer_years, read_records, year_of,
};
use crate::sec_filings::{FilerRow, FilingRow, WindowRead, bucket_of, read_filers, read_filings};
use crate::sec_schedule13::{HoldersRead, Schedule13Row, chain};
use crate::time::date_label;

/// The SEC archive.
pub const ARCHIVE: &str = "https://www.sec.gov/Archives/edgar/data";

/// One filing (the Python's `SecFiling`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filing {
    /// `accession_number`.
    pub accession: String,
    /// `form` (trimmed, upper case).
    pub form: String,
    /// `filed_date` (`YYYY-MM-DD`).
    pub filed_date: String,
    /// The filing day (Date32).
    pub filing_day: i32,
    /// The acceptance, UTC ns.
    pub accepted_ns: i64,
    /// `accepted_at` (`isoformat()`).
    pub accepted_at: String,
    /// `report_date`.
    pub report_date: Option<String>,
    /// `primary_document` (its base name).
    pub primary_document: String,
    /// `items` (8-K items normalized).
    pub items: Vec<String>,
    /// `archive_url`.
    pub archive_url: String,
}

static ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:item\s*)?([0-9]+)\.([0-9]{1,2})$")
        .unwrap_or_else(|e| panic!("sec_list item regex: {e}"))
});

/// `normalize_8k_item(value)`: `Item 2.2` → `2.02`; `None` when not an item code.
pub fn normalize_8k_item(value: &str) -> Option<String> {
    let text = crate::py_compat::py_strip(value).trim_end_matches('.');
    let caps = ITEM.captures(text)?;
    let major: u64 = caps[1].parse().ok()?;
    let minor: u64 = caps[2].parse().ok()?;
    Some(format!("{major}.{minor:02}"))
}

/// `normalize_8k_items(value)`: the codes split on `,` / `;`, each normalized (else kept as
/// stated), the empty and the repeated dropped.
pub fn normalize_8k_items(value: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in value.split([',', ';']) {
        let raw = crate::py_compat::py_strip(part);
        let kept = normalize_8k_item(raw).unwrap_or_else(|| raw.to_string());
        if !kept.is_empty() && !out.contains(&kept) {
            out.push(kept);
        }
    }
    out
}

/// The filing of a stored row of `cik`; `None` when the Python left it out (no acceptance, no
/// primary document).
pub fn filing_of(cik: i64, row: &FilingRow) -> Option<Filing> {
    let accepted_ns = row.accepted_at_ns?;
    let document = row
        .primary_document
        .as_deref()
        .map(str::trim)
        .and_then(|d| d.rsplit('/').next())
        .filter(|d| !d.is_empty())?;
    let accession = row.accession.trim();
    let form = row.form.trim().to_uppercase();
    if accession.is_empty() || form.is_empty() {
        return None;
    }
    Some(Filing {
        accession: accession.to_string(),
        filed_date: date_label(row.filing_date),
        filing_day: row.filing_date,
        accepted_ns,
        accepted_at: isoformat_utc(accepted_ns),
        report_date: row.report_date.map(date_label),
        primary_document: document.to_string(),
        items: normalize_8k_items(row.items.as_deref().unwrap_or_default()),
        archive_url: format!("{ARCHIVE}/{cik}/{}/{document}", accession.replace('-', "")),
        form,
    })
}

/// The words of a list not held over its window (`None` when it is): the cause code
/// ([`WindowRead::cause`]) and what it means for the filings shown.
pub fn list_note(list: &WindowRead) -> Option<String> {
    let cause = list.cause()?;
    let what = match list {
        WindowRead::NotRead => "이 회사의 SEC 제출 목록을 이 시점까지 읽은 적 없음".to_string(),
        WindowRead::Short { covered_from } => format!(
            "SEC 제출 목록이 창 시작까지 닿지 않음({}) — 더 오래된 제출이 빠질 수 있음",
            covered_from.map_or_else(
                || "마지막 목록 읽기가 보유 시작일을 정하지 못함 — sec_filers.v1 covered_from 없음"
                    .to_string(),
                |day| format!("보유 시작 {}", date_label(day))
            )
        ),
        WindowRead::Stale { read_at_ns } => format!(
            "SEC 제출 목록 마지막 읽기 {} — 그 뒤 접수분은 목록에 없음",
            &isoformat_utc(*read_at_ns)[..10]
        ),
        WindowRead::Read { .. } => return None,
    };
    Some(format!(
        "{cause}: {what} (sec_filers.v1 — stock-filings sec-filings)"
    ))
}

/// A list read but not over its whole window or too long ago (the section is STALE).
pub fn list_stale(list: &WindowRead) -> bool {
    matches!(list, WindowRead::Short { .. } | WindowRead::Stale { .. })
}

/// One filer's SEC record at a cutoff (module doc).
#[derive(Clone, Debug, Default)]
pub struct FilerView {
    /// The filer.
    pub cik: i64,
    /// The cutoff, UTC ns.
    pub cutoff_ns: i64,
    /// The filer's `sec_filings.v1` rows.
    pub rows: Vec<FilingRow>,
    /// Its bucket's `sec_filers.v1` reads.
    pub reads: Vec<FilerRow>,
    /// Its `sec_documents.v1` files of the years the wanted filings span.
    pub documents: Vec<SecDocument>,
    /// The fetcher's record (`None` = never read by `stock-filings sec-documents`).
    pub record: Option<FilerRecord>,
    /// Its `sec_schedule13.v1` rows.
    pub schedule13: Vec<Schedule13Row>,
}

impl FilerView {
    /// The latest `limit` filings of `forms` accepted by the cutoff
    /// ([`crate::sec_documents::latest`]).
    pub fn latest(&self, forms: &[&str], limit: usize) -> Vec<&FilingRow> {
        latest(&self.rows, self.cik, forms, self.cutoff_ns, limit)
    }

    /// Whether the list is held over the window of `chosen` ([`crate::sec_documents::list_read`]).
    pub fn list(&self, chosen: &[&FilingRow], limit: usize) -> WindowRead {
        list_read(&self.reads, self.cik, chosen, limit, self.cutoff_ns)
    }

    /// A filing's files and what it lacks ([`crate::sec_documents::filing_documents`]).
    pub fn documents_of(&self, row: &FilingRow) -> FilingDocuments {
        filing_documents(row, &self.documents, self.record.as_ref())
    }

    /// The 13D/G at the cutoff: the window (the latest [`SCHEDULE13_DOCUMENTS`]), its list state
    /// and the amendment chain over it ([`crate::sec_schedule13::chain`] — the Python
    /// `fetch_major_holders`; what [`crate::sec_schedule13::holders_as_of`] reads, from this view).
    pub fn holders(&self) -> HoldersRead {
        let window = self.latest(&SCHEDULE13_FORMS, SCHEDULE13_DOCUMENTS);
        HoldersRead {
            list: self.list(&window, SCHEDULE13_DOCUMENTS),
            chained: chain(self.cik, &window, &self.schedule13),
            window: window.iter().map(|f| f.accession.clone()).collect(),
        }
    }

    /// The fetcher's cause of a filing it has no row for (`None` when the record says nothing).
    pub fn record_causes(&self, accession: &str) -> Vec<String> {
        self.record
            .as_ref()
            .and_then(|r| r.filings.get(accession))
            .map(|f| f.missing.values().cloned().collect())
            .unwrap_or_default()
    }
}

/// `cik`'s view at `cutoff_ns` from the analysis lake: the bucket's filings and reads once, the
/// files of the years the disclosures' and the supply filings' document sets span, the fetcher's
/// record, the 13D/G rows (module doc).
///
/// # Errors
///
/// A partition that cannot be read, or a record that is not one.
pub fn read(
    analysis: &std::path::Path,
    cik: i64,
    cutoff_ns: i64,
) -> crate::error::Result<FilerView> {
    let bucket = bucket_of(cik);
    let rows: Vec<FilingRow> = read_filings(analysis, bucket)?
        .into_iter()
        .filter(|r| r.cik == cik)
        .collect();
    let reads = read_filers(analysis, bucket)?;
    let mut view = FilerView {
        cik,
        cutoff_ns,
        rows,
        reads,
        ..FilerView::default()
    };
    let years: BTreeSet<i32> = view
        .latest(&DISCLOSURE_FORMS, DISCLOSURE_DOCUMENTS)
        .into_iter()
        .chain(view.latest(&SUPPLY_FORMS, SUPPLY_DOCUMENTS))
        .map(|r| year_of(r.filing_date))
        .collect();
    if !years.is_empty() {
        view.documents = read_filer_years(analysis, cik, years)?;
    }
    view.record = read_records(analysis, &[cik])?.remove(&cik);
    if !view.latest(&SCHEDULE13_FORMS, 1).is_empty() {
        view.schedule13 = crate::sec_schedule13::read_filer(analysis, cik)?;
    }
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(accession: &str, form: &str, filed: &str, accepted: Option<i64>) -> FilingRow {
        FilingRow {
            cik: 320_193,
            accession: accession.into(),
            form: form.into(),
            filing_date: crate::time::parse_date(filed).expect("a date"),
            report_date: None,
            accepted_at_ns: accepted,
            primary_document: Some("xslF345X05/form4.xml".into()),
            primary_doc_description: None,
            items: Some("2.2, Item 9.01 ;2.02".into()),
            size: None,
            is_xbrl: None,
            is_inline_xbrl: None,
            first_seen_ns: 1,
            last_seen_ns: 1,
            collected_at_ns: 1,
        }
    }

    /// The Python's item spelling and per-filing fields; the list states its cause.
    #[test]
    fn filings_are_the_pythons() {
        assert_eq!(normalize_8k_items("2.2, Item 9.01 ;2.02"), ["2.02", "9.01"]);
        assert_eq!(normalize_8k_item("Item 5.7."), Some("5.07".into()));
        assert_eq!(normalize_8k_item("x"), None);
        let filing = filing_of(
            320_193,
            &row("0000320193-26-000002", "4/a", "2026-02-02", Some(30)),
        )
        .expect("a filing");
        assert_eq!(filing.form, "4/A");
        assert_eq!(
            filing.archive_url,
            "https://www.sec.gov/Archives/edgar/data/320193/000032019326000002/form4.xml"
        );
        assert!(
            filing_of(
                320_193,
                &row("0000320193-26-000003", "4", "2026-02-03", None)
            )
            .is_none()
        );
        let view = FilerView {
            cik: 320_193,
            cutoff_ns: 50,
            rows: vec![
                row("0000320193-26-000001", "4", "2026-01-30", Some(10)),
                row("0000320193-26-000004", "4", "2026-02-04", Some(100)),
            ],
            ..FilerView::default()
        };
        let latest: Vec<&str> = view
            .latest(&["4"], 20)
            .iter()
            .map(|r| r.accession.as_str())
            .collect();
        assert_eq!(
            latest,
            ["0000320193-26-000001"],
            "accepted after the cutoff: not yet public"
        );
        let note = list_note(&WindowRead::NotRead).expect("a note");
        assert!(note.starts_with(crate::sec_filings::CAUSE_NOT_READ));
        assert!(list_note(&WindowRead::Read { read_at_ns: 1 }).is_none());
    }
}
