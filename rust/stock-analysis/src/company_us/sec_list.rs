//! A filer's SEC filings as the company analysis reads them — `sec_filings.v1` and its reads
//! `sec_filers.v1` ([`crate::sec_filings`], `stock-filings sec-filings`) instead of the submissions
//! answer every Python loader fetched (`SecSubmissionsClient.fetch_filings`, `parse_sec_filings`,
//! `parse_form4_filings`).
//!
//! * A filing is public at its SEC acceptance: the filings accepted by the cutoff are the ones the
//!   Python's submissions answer listed then (a filing without an acceptance instant is left out,
//!   as the Python left it out).
//! * The Python's per-filing fields: the accession, the form upper case, the filing day, the
//!   acceptance as `isoformat()`, the report day, the primary document's base name (a rendering
//!   folder dropped), the 8-K items normalized ([`normalize_8k_items`]), the archive URL.
//! * The list is as complete as the filer's latest read ([`ListState`]): no read at all —
//!   [`crate::sec_filings::CAUSE_NOT_READ`]; the latest read more than
//!   [`crate::sec_filings::MAX_READ_LAG_NS`] before the cutoff — stale
//!   ([`crate::sec_filings::CAUSE_READ_STALE`]), filings accepted after it unseen.

use std::sync::LazyLock;

use regex::Regex;

use crate::py_compat::isoformat_utc;
use crate::sec_filings::{
    CAUSE_NOT_READ, CAUSE_READ_STALE, FilingRow, MAX_READ_LAG_NS, bucket_of, read_filers,
    read_filings,
};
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

/// How complete the filer's list is at the cutoff (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListState {
    /// Read within [`MAX_READ_LAG_NS`] of the cutoff (or after it).
    Fresh,
    /// The latest read is older than [`MAX_READ_LAG_NS`] before the cutoff.
    Stale {
        /// That read, UTC ns.
        read_at_ns: i64,
    },
    /// Never read.
    NotRead,
}

impl ListState {
    /// The cause code of a list that is not fresh.
    pub fn cause(&self) -> Option<&'static str> {
        match self {
            ListState::Fresh => None,
            ListState::Stale { .. } => Some(CAUSE_READ_STALE),
            ListState::NotRead => Some(CAUSE_NOT_READ),
        }
    }

    /// The words of a list that is not fresh (`None` when fresh).
    pub fn note(&self) -> Option<String> {
        match self {
            ListState::Fresh => None,
            ListState::Stale { read_at_ns } => Some(format!(
                "{CAUSE_READ_STALE}: SEC 제출 목록 마지막 읽기 {} — 그 뒤 접수분은 목록에 없음 \
                 (sec_filers.v1 — stock-filings sec-filings)",
                &isoformat_utc(*read_at_ns)[..10]
            )),
            ListState::NotRead => Some(format!(
                "{CAUSE_NOT_READ}: 이 회사의 SEC 제출 목록을 읽은 적 없음 (sec_filers.v1 — stock-filings \
                 sec-filings)"
            )),
        }
    }
}

/// A filer's list (module doc).
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// The filer.
    pub cik: i64,
    /// Every filing accepted by the cutoff, newest acceptance first.
    pub filings: Vec<Filing>,
    /// How complete it is.
    pub state: Option<ListState>,
}

impl Listing {
    /// The list's state ([`ListState::NotRead`] when unknown).
    pub fn state(&self) -> ListState {
        self.state.clone().unwrap_or(ListState::NotRead)
    }

    /// The filings of `forms`, newest acceptance first, at most `limit` (`parse_sec_filings`).
    pub fn of_forms(&self, forms: &[&str], limit: usize) -> Vec<&Filing> {
        self.filings
            .iter()
            .filter(|f| forms.contains(&f.form.as_str()))
            .take(limit)
            .collect()
    }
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

/// The listing of `cik` at `cutoff_ns` from its stored rows `filings` and reads `reads` (module
/// doc).
pub fn listing_of(
    cik: i64,
    cutoff_ns: i64,
    filings: &[FilingRow],
    reads: &[crate::sec_filings::FilerRow],
) -> Listing {
    let mut out: Vec<Filing> = filings
        .iter()
        .filter(|r| r.cik == cik)
        .filter_map(|r| filing_of(cik, r))
        .filter(|f| f.accepted_ns <= cutoff_ns)
        .collect();
    // Newest acceptance first; one accession once.
    out.sort_by(|a, b| (b.accepted_ns, &b.accession).cmp(&(a.accepted_ns, &a.accession)));
    out.dedup_by(|a, b| a.accession == b.accession);
    let latest = reads
        .iter()
        .filter(|r| r.cik == cik)
        .map(|r| r.read_at_ns)
        .max();
    let state = match latest {
        None => ListState::NotRead,
        Some(at) if cutoff_ns - at > MAX_READ_LAG_NS => ListState::Stale { read_at_ns: at },
        Some(_) => ListState::Fresh,
    };
    Listing {
        cik,
        filings: out,
        state: Some(state),
    }
}

/// The listing of `cik` at `cutoff_ns` from the analysis lake.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn read(analysis: &std::path::Path, cik: i64, cutoff_ns: i64) -> crate::error::Result<Listing> {
    let bucket = bucket_of(cik);
    let filings = read_filings(analysis, bucket)?;
    let reads = read_filers(analysis, bucket)?;
    Ok(listing_of(cik, cutoff_ns, &filings, &reads))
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

    /// The Python's item spelling, the accepted-by-cutoff filings newest first, the base name in
    /// the archive URL, and the read states.
    #[test]
    fn a_listing_is_the_pythons_filings() {
        assert_eq!(normalize_8k_items("2.2, Item 9.01 ;2.02"), ["2.02", "9.01"]);
        assert_eq!(normalize_8k_item("Item 5.7."), Some("5.07".into()));
        assert_eq!(normalize_8k_item("x"), None);
        let rows = vec![
            row("0000320193-26-000001", "4", "2026-01-30", Some(10)),
            row("0000320193-26-000002", "4/a", "2026-02-02", Some(30)),
            row("0000320193-26-000003", "4", "2026-02-03", None),
            row("0000320193-26-000004", "4", "2026-02-04", Some(100)),
        ];
        let listing = listing_of(320_193, 50, &rows, &[]);
        let ids: Vec<&str> = listing
            .filings
            .iter()
            .map(|f| f.accession.as_str())
            .collect();
        assert_eq!(ids, ["0000320193-26-000002", "0000320193-26-000001"]);
        assert_eq!(listing.filings[0].form, "4/A");
        assert_eq!(
            listing.filings[0].archive_url,
            "https://www.sec.gov/Archives/edgar/data/320193/000032019326000002/form4.xml"
        );
        assert_eq!(listing.state(), ListState::NotRead);
        assert_eq!(listing.of_forms(&["4"], 20).len(), 1);
    }
}
