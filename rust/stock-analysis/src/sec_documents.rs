//! The US filings' own files the company analysis reads (`sec_documents.v1`, FINAL-FORM T4.1 —
//! `docs/research/2026-10-15-company-analysis-v1-contract-map.md` §2.4–§2.6): of each US filer in
//! scope, the files of its latest filings that `stock-filings sec-documents` reads from SEC's
//! archive once — what the Python producer requested on every analysis
//! (`SecCompanyFilingClient.fetch_disclosures`: 12 primary documents of the 20 latest disclosures
//! and ≤ 2 EX-99 of each 8-K/6-K; `build_equity_supply_component`: 18 offering and proposed-sale
//! notices; `build_segment_component`: 4 periodic reports; `SecSchedule13Client`: 40 Schedule
//! 13D/G).
//!
//! * Selection ([`select`], [`latest`]): a filer's `sec_filings.v1` rows that state an SEC
//!   acceptance and a primary document, latest accepted first (the Python `parse_sec_filings`
//!   rule): the latest [`DISCLOSURE_DOCUMENTS`] of the [`DISCLOSURE_FORMS`], the latest
//!   [`SUPPLY_DOCUMENTS`] of the [`SUPPLY_FORMS`], the latest [`PERIODIC_DOCUMENTS`] of the
//!   [`PERIODIC_FORMS`], the latest [`SCHEDULE13_DOCUMENTS`] of the [`SCHEDULE13_FORMS`]. A filing of
//!   several sets is read once.
//! * Files ([`Role`]): the primary document ([`primary_name`]: the stated name's last segment — an
//!   XML form's rendering folder dropped, `xsl144X01/primary_doc.xml` → `primary_doc.xml`, the
//!   Python `rsplit("/", 1)[-1]`); for an 8-K or 6-K ([`reads_exhibits`]) its index page
//!   (`<accession>-index.html`) and the first [`EXHIBITS_PER_FILING`] `EX-99` exhibits the page
//!   declares ([`exhibit_names`], the Python `sec_filing_index.exhibit_urls`), an exhibit cut to its
//!   first [`EXHIBIT_CHARS`] characters (the Python `attachment[:200_000]`).
//! * Content: the bytes read as UTF-8 with an invalid sequence replaced ([`decode`]) — what every
//!   Python reader of these files parsed (`decode("utf-8", "replace")`); `source_sha256` = the
//!   bytes' sha256 (the inline-XBRL evidence's document hash, taken before the decode).
//! * Rows: one per file, appended once ([`put`] — `docstore::append`, key CIK · accession ·
//!   document; a filing's files never change); a filer's documents of one filing year in one
//!   partition `market=US/bucket=<NNNN>/year=<YYYY>` ([`partition`]: CIK mod [`BUCKETS`], the
//!   filing day's year) — a store that only grows rewrites one year of one filer per write, and the
//!   analysis of a filer reads the years its latest filings span ([`read_filer_years`]).
//! * Point in time: a file is public from its filing's acceptance (`available_at_ns`); a reader at
//!   a cutoff takes the filings accepted by it ([`filings_as_of`]). A file fetched after the cutoff
//!   is still the file that was public then (immutable), so the fetch instant is not a filter.
//! * What the latest filings lack — the filer's list not read, a file not read yet, a read that
//!   failed, a file over [`MAX_DOCUMENT_BYTES`] — is the fetcher's per-filer record
//!   ([`FilerRecord`], provider cache `source=sec` `secdoc_<cik>`, replaced each read), never a row:
//!   [`filings_as_of`] names each missing file with its cause.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use arrow::array::{BooleanArray, Date32Array, Int64Array, RecordBatch, StringArray};
use regex::Regex;
use serde::{Deserialize, Serialize};
use stock_lake::analysis_schema::{
    SEC_DOCUMENTS_DATASET, SEC_DOCUMENTS_V1, sec_documents_schema_v1,
};

use crate::docstore::{self, AppendOutcome, DocRow, DocSpec, sha256_hex};
use crate::error::{Result, invalid};
use crate::sec_filings::{self, FilerRow, FilingRow, WindowRead};
use crate::table::{Cell, Table, column, opt_str};

/// The market.
pub const MARKET: &str = "US";
/// The partitions (CIK mod this).
pub const BUCKETS: u32 = 1024;
/// The source of every row.
pub const SOURCE_ID: &str = "sec_archives";
/// The selection and storage rule (module doc).
pub const RULE_VERSION: &str = "sec_documents.2026-10-18.1";
/// SEC's filing archive (`<cik>/<accession without dashes>/<document>` appended).
pub const ARCHIVE_URL: &str = "https://www.sec.gov/Archives/edgar/data/";
/// The disclosure forms (`sec_company_filing._DISCLOSURE_FORMS`).
pub const DISCLOSURE_FORMS: [&str; 11] = [
    "8-K", "8-K/A", "10-Q", "10-Q/A", "10-K", "10-K/A", "20-F", "20-F/A", "6-K", "6-K/A", "DEF 14A",
];
/// The disclosures the analysis lists (`fetch_disclosures(limit=20)`): the ones past
/// [`DISCLOSURE_DOCUMENTS`] are listed without their documents (`NOT_REQUESTED`).
pub const DISCLOSURE_LIST: usize = 20;
/// The disclosures whose files are read (`max_document_fetches=12`).
pub const DISCLOSURE_DOCUMENTS: usize = 12;
/// The offering and proposed-sale forms (`sec_research._SUPPLY_FORMS`).
pub const SUPPLY_FORMS: [&str; 8] = [
    "S-1", "S-1/A", "S-3", "S-3/A", "424B3", "424B5", "144", "144/A",
];
/// The offering and proposed-sale notices read (`build_equity_supply_component(limit=18)`).
pub const SUPPLY_DOCUMENTS: usize = 18;
/// The periodic reports the segment facts read (`build_segment_component`).
pub const PERIODIC_FORMS: [&str; 4] = ["10-K", "10-K/A", "10-Q", "10-Q/A"];
/// The periodic reports read (`filing_limit=4`).
pub const PERIODIC_DOCUMENTS: usize = 4;
/// The structured Schedule 13D/G forms (`sec_schedule13._FORMS`; the older `SC 13D` / `SC 13G`
/// filings carry no XML and are not read).
pub const SCHEDULE13_FORMS: [&str; 4] = [
    "SCHEDULE 13D",
    "SCHEDULE 13D/A",
    "SCHEDULE 13G",
    "SCHEDULE 13G/A",
];
/// The Schedule 13D/G filings read (`fetch_major_holders(max_filings=40)`).
pub const SCHEDULE13_DOCUMENTS: usize = 40;
/// The `EX-99` exhibits read per 8-K or 6-K (`max_attachments_per_filing=2`).
pub const EXHIBITS_PER_FILING: usize = 2;
/// The characters of an exhibit kept (`attachment[:200_000]`).
pub const EXHIBIT_CHARS: usize = 200_000;
/// A file larger than this is not kept (its cause [`CAUSE_TOO_LARGE`]): a guard on the fetcher's
/// memory, far above any primary document the analysis reads (the largest 10-K inline documents
/// run to tens of megabytes).
pub const MAX_DOCUMENT_BYTES: u64 = 96 * 1024 * 1024;
/// The days back a reader expects the filer's list to be held when its window is not full (the
/// list `sec-filings` keeps, 24 months).
pub const LIST_WINDOW_DAYS: i32 = 730;
/// The provider-cache source of the fetcher's record.
pub const RECORD_SOURCE: &str = "sec";

/// No read of the file is recorded (not reached yet, or the filing was not among the latest when
/// the fetcher last read the filer).
pub const CAUSE_NOT_FETCHED: &str = "SEC_DOCUMENT_NOT_FETCHED";
/// The file is larger than [`MAX_DOCUMENT_BYTES`].
pub const CAUSE_TOO_LARGE: &str = "SEC_DOCUMENT_TOO_LARGE";
/// The archive answered another status (the record names it: `SEC_DOCUMENT_HTTP_<status>`).
pub const CAUSE_HTTP_PREFIX: &str = "SEC_DOCUMENT_HTTP_";
/// The request did not complete (transport, timeout, body).
pub const CAUSE_TRANSPORT: &str = "SEC_DOCUMENT_TRANSPORT";
/// The filing's index page is not held, so which exhibits it declares is unknown.
pub const CAUSE_INDEX_NOT_HELD: &str = "SEC_INDEX_NOT_HELD";
/// The documents' partition (or the fetcher's record) could not be read (the reader names the lake
/// error after it).
pub const CAUSE_UNREADABLE: &str = "SEC_DOCUMENTS_UNREADABLE";
/// The filing's day is not `YYYY-MM-DD`, so its partition is unknown.
pub const CAUSE_FILING_DATE: &str = "SEC_FILING_DATE_UNREADABLE";

/// The documents' table as the append path sees it.
pub const SPEC: DocSpec = DocSpec {
    dataset: SEC_DOCUMENTS_DATASET,
    version: SEC_DOCUMENTS_V1,
    key_columns: &["cik", "accession", "document"],
};

/// What a file is to its filing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// The filing's primary document.
    Primary,
    /// An 8-K's or 6-K's index page (`<accession>-index.html`).
    Index,
    /// An `EX-99` exhibit the index page declares.
    Exhibit,
}

impl Role {
    /// Its `role` code.
    pub fn code(self) -> &'static str {
        match self {
            Role::Primary => "PRIMARY",
            Role::Index => "INDEX",
            Role::Exhibit => "EXHIBIT",
        }
    }

    /// The role of a `role` code.
    pub fn from_code(code: &str) -> Option<Role> {
        [Role::Primary, Role::Index, Role::Exhibit]
            .into_iter()
            .find(|role| role.code() == code)
    }
}

/// One `sec_documents.v1` row (the schema's doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecDocument {
    /// The filer whose list names the filing.
    pub cik: i64,
    /// The accession number.
    pub accession: String,
    /// The file's name in the filing's folder.
    pub document: String,
    /// What the file is.
    pub role: Role,
    /// The form (a primary), the declared type (an exhibit, `EX-99.1`); `None` for an index.
    pub doc_type: Option<String>,
    /// The filing's form.
    pub form: String,
    /// The filing day (Date32).
    pub filing_date: i32,
    /// The filing's SEC acceptance, UTC ns.
    pub available_at_ns: i64,
    /// Where it was read.
    pub url: String,
    /// The text ([`decode`]; an exhibit's first [`EXHIBIT_CHARS`] characters).
    pub content: String,
    /// The file's size in bytes.
    pub bytes: i64,
    /// The characters of the whole decoded text.
    pub chars: i64,
    /// `content` is a cut of the text.
    pub truncated: bool,
    /// sha256 of the file's bytes.
    pub source_sha256: String,
    /// When it was read, UTC ns.
    pub fetched_at_ns: i64,
    /// [`RULE_VERSION`] of the read.
    pub rule_version: String,
}

impl DocRow for SecDocument {
    fn key(&self) -> String {
        format!(
            "{}\u{1f}{}\u{1f}{}",
            self.cik, self.accession, self.document
        )
    }

    fn order(&self) -> (String, i64) {
        (
            format!(
                "{:010}\u{1f}{}\u{1f}{}",
                self.cik, self.accession, self.document
            ),
            0,
        )
    }

    fn batch(rows: &[Self]) -> Result<RecordBatch> {
        let table = Table::new(sec_documents_schema_v1());
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let mut c = table.row();
            let s = |v: &str| Cell::Str(v.to_string());
            table.set(&mut c, "market", s(MARKET))?;
            table.set(&mut c, "cik", Cell::I64(r.cik))?;
            table.set(&mut c, "accession", s(&r.accession))?;
            table.set(&mut c, "document", s(&r.document))?;
            table.set(&mut c, "role", s(r.role.code()))?;
            table.set(&mut c, "doc_type", Cell::opt_str(r.doc_type.clone()))?;
            table.set(&mut c, "form", s(&r.form))?;
            table.set(&mut c, "filing_date", Cell::Date(r.filing_date))?;
            table.set(&mut c, "available_at_ns", Cell::I64(r.available_at_ns))?;
            table.set(&mut c, "url", s(&r.url))?;
            table.set(&mut c, "content", s(&r.content))?;
            table.set(&mut c, "bytes", Cell::I64(r.bytes))?;
            table.set(&mut c, "chars", Cell::I64(r.chars))?;
            table.set(&mut c, "truncated", Cell::Bool(r.truncated))?;
            table.set(&mut c, "source_sha256", s(&r.source_sha256))?;
            table.set(&mut c, "fetched_at_ns", Cell::I64(r.fetched_at_ns))?;
            table.set(&mut c, "source_id", s(SOURCE_ID))?;
            table.set(&mut c, "rule_version", s(&r.rule_version))?;
            out.push(c);
        }
        table.batch(&out)
    }

    fn rows(batch: &RecordBatch) -> Result<Vec<Self>> {
        let s = |name: &str| column::<StringArray>(batch, name);
        let i = |name: &str| column::<Int64Array>(batch, name);
        let (accession, document, roles, doc_type, form) = (
            s("accession")?,
            s("document")?,
            s("role")?,
            s("doc_type")?,
            s("form")?,
        );
        let (url, content, sha, rule) = (
            s("url")?,
            s("content")?,
            s("source_sha256")?,
            s("rule_version")?,
        );
        let (cik, available, bytes, chars, fetched) = (
            i("cik")?,
            i("available_at_ns")?,
            i("bytes")?,
            i("chars")?,
            i("fetched_at_ns")?,
        );
        let filed = column::<Date32Array>(batch, "filing_date")?;
        let truncated = column::<BooleanArray>(batch, "truncated")?;
        let mut out = Vec::with_capacity(batch.num_rows());
        for k in 0..batch.num_rows() {
            let role = Role::from_code(roles.value(k)).ok_or_else(|| {
                invalid(format!("sec_documents: unknown role {:?}", roles.value(k)))
            })?;
            out.push(SecDocument {
                cik: cik.value(k),
                accession: accession.value(k).to_owned(),
                document: document.value(k).to_owned(),
                role,
                doc_type: opt_str(doc_type, k).map(str::to_owned),
                form: form.value(k).to_owned(),
                filing_date: filed.value(k),
                available_at_ns: available.value(k),
                url: url.value(k).to_owned(),
                content: content.value(k).to_owned(),
                bytes: bytes.value(k),
                chars: chars.value(k),
                truncated: truncated.value(k),
                source_sha256: sha.value(k).to_owned(),
                fetched_at_ns: fetched.value(k),
                rule_version: rule.value(k).to_owned(),
            });
        }
        Ok(out)
    }
}

/// The bucket of a filer.
pub fn bucket_of(cik: i64) -> u32 {
    u32::try_from(cik.rem_euclid(i64::from(BUCKETS))).unwrap_or(0)
}

/// `market=US/bucket=<NNNN>` — a filer's partitions are the years below it.
pub fn filer_prefix(cik: i64) -> String {
    format!("market={MARKET}/bucket={:04}", bucket_of(cik))
}

/// The year of a filing day (Date32).
pub fn year_of(filing_date: i32) -> i32 {
    use chrono::Datelike;
    crate::time::date_of(filing_date).map_or(1970, |day| day.year())
}

/// `market=US/bucket=<NNNN>/year=<YYYY>` of a filer's filings of one year.
pub fn partition(cik: i64, year: i32) -> String {
    format!("{}/year={year:04}", filer_prefix(cik))
}

/// The primary document's file name of a stated `primaryDocument`: its last segment (module doc).
pub fn primary_name(stated: &str) -> &str {
    let stated = stated.trim();
    stated.rsplit('/').next().unwrap_or(stated)
}

/// The filing's folder in the archive (`/Archives/edgar/data/<cik>/<accession without dashes>`).
pub fn folder_path(cik: i64, accession: &str) -> String {
    format!("/Archives/edgar/data/{cik}/{}", accession.replace('-', ""))
}

/// A file's archive URL.
pub fn archive_url(cik: i64, accession: &str, document: &str) -> String {
    format!(
        "{ARCHIVE_URL}{cik}/{}/{document}",
        accession.replace('-', "")
    )
}

/// The index page's file name of a filing.
pub fn index_name(accession: &str) -> String {
    format!("{accession}-index.html")
}

/// Whether a filing's exhibits are read: an 8-K or 6-K and their amendments (the Python
/// `form.startswith(("8-K", "6-K"))`).
pub fn reads_exhibits(form: &str) -> bool {
    form.starts_with("8-K") || form.starts_with("6-K")
}

/// The bytes as text: UTF-8 with each invalid sequence replaced by U+FFFD (module doc).
pub fn decode(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The row of one file of `filing` read at `fetched_at_ns` (`bytes` as received): `None` when the
/// filing states no acceptance (it is never selected then).
pub fn document_row(
    filing: &FilingRow,
    role: Role,
    document: &str,
    doc_type: Option<&str>,
    bytes: &[u8],
    fetched_at_ns: i64,
) -> Option<SecDocument> {
    let available_at_ns = filing.accepted_at_ns?;
    let text = decode(bytes);
    let chars = text.chars().count();
    let (content, truncated) = if role == Role::Exhibit && chars > EXHIBIT_CHARS {
        (text.chars().take(EXHIBIT_CHARS).collect::<String>(), true)
    } else {
        (text, false)
    };
    let to_i64 = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    Some(SecDocument {
        cik: filing.cik,
        accession: filing.accession.clone(),
        document: document.to_owned(),
        role,
        doc_type: doc_type.map(str::to_owned),
        form: filing.form.clone(),
        filing_date: filing.filing_date,
        available_at_ns,
        url: archive_url(filing.cik, &filing.accession, document),
        content,
        bytes: to_i64(bytes.len()),
        chars: to_i64(chars),
        truncated,
        source_sha256: sha256_hex(bytes),
        fetched_at_ns,
        rule_version: RULE_VERSION.to_owned(),
    })
}

// ── the index page's exhibits (`sec_filing_index.exhibit_urls`) ─────────────

static TABLE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?is)<table[^>]*class=["']?tableFile["']?[^>]*>(.*?)</table>"#)
        .unwrap_or_else(|e| panic!("sec_documents table regex: {e}"))
});
static ROW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<tr[^>]*>(.*?)</tr>")
        .unwrap_or_else(|e| panic!("sec_documents row regex: {e}"))
});
static CELL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?is)<td[^>]*>(.*?)</td>")
        .unwrap_or_else(|e| panic!("sec_documents cell regex: {e}"))
});
static HREF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)href=["']([^"']+)["']"#)
        .unwrap_or_else(|e| panic!("sec_documents href regex: {e}"))
});
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"<[^>]+>").unwrap_or_else(|e| panic!("sec_documents tag regex: {e}"))
});

/// The declared exhibit types read (`EXHIBIT_TYPE_PREFIXES`).
pub const EXHIBIT_TYPE_PREFIX: &str = "EX-99";

/// A cell's text: the tags dropped, the references resolved, trimmed (`_text`).
fn cell_text(cell: &str) -> String {
    crate::business_us::unescape(&TAG.replace_all(cell, ""))
        .trim()
        .to_string()
}

/// `%XX` decoded, `+` a space (`parse_qs`'s value decoding); an invalid escape kept as written.
fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(byte) => {
                        out.push(byte);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The path an index link names (`_document_path`): the URL's path — the scheme and host dropped,
/// the query and fragment cut — or, for an inline-XBRL viewer link (`/ix?doc=…`), the document it
/// names.
fn document_path(href: &str) -> String {
    let href = crate::business_us::unescape(href);
    let without_fragment = href.split('#').next().unwrap_or_default();
    let (before_query, query) = match without_fragment.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (without_fragment, None),
    };
    let path = match before_query.find("://") {
        Some(at)
            if before_query[..at]
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            let after = &before_query[at + 3..];
            after.find('/').map_or("", |slash| &after[slash..])
        }
        _ => match before_query.strip_prefix("//") {
            Some(after) => after.find('/').map_or("", |slash| &after[slash..]),
            None => before_query,
        },
    };
    if path == "/ix" {
        return query
            .into_iter()
            .flat_map(|q| q.split('&'))
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, value)| percent_decode(key) == "doc" && !value.is_empty())
            .map(|(_, value)| percent_decode(value))
            .unwrap_or_default();
    }
    path.to_string()
}

/// One exhibit an index page declares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exhibit {
    /// Its file name in the filing's folder.
    pub name: String,
    /// The type the filer declared (`EX-99.1`), upper case.
    pub declared: String,
}

/// The first `limit` exhibits of type `EX-99*` the index page `index_html` of `cik`'s filing
/// `accession` declares (`sec_filing_index.exhibit_urls`): its `tableFile` tables in order, a row
/// of four cells or more, the declared type (fourth cell) starting `EX-99`, the link (third cell)
/// a file of the filing's own folder — not the primary document `primary`, an `.htm`, `.html` or
/// `.txt` — each once.
pub fn exhibit_names(
    index_html: &str,
    cik: i64,
    accession: &str,
    primary: &str,
    limit: usize,
) -> Vec<Exhibit> {
    let mut out: Vec<Exhibit> = Vec::new();
    if index_html.is_empty() || limit == 0 {
        return out;
    }
    let folder = folder_path(cik, accession);
    for table in TABLE.captures_iter(index_html) {
        for row in ROW.captures_iter(&table[1]) {
            let cells: Vec<&str> = CELL
                .captures_iter(&row[1])
                .filter_map(|c| c.get(1).map(|m| m.as_str()))
                .collect();
            if cells.len() < 4 {
                continue;
            }
            let declared = cell_text(cells[3]).to_uppercase();
            if !declared.starts_with(EXHIBIT_TYPE_PREFIX) {
                continue;
            }
            let Some(href) = HREF.captures(cells[2]).and_then(|c| c.get(1)) else {
                continue;
            };
            let mut path = document_path(href.as_str());
            if !path.contains('/') {
                path = format!("{folder}/{path}");
            }
            let (parent, name) = path.rsplit_once('/').unwrap_or(("", path.as_str()));
            let lower = name.to_lowercase();
            if parent != folder
                || name == primary
                || !(lower.ends_with(".htm") || lower.ends_with(".html") || lower.ends_with(".txt"))
            {
                continue;
            }
            if !out.iter().any(|held| held.name == name) {
                out.push(Exhibit {
                    name: name.to_owned(),
                    declared: declared.clone(),
                });
            }
            if out.len() >= limit {
                return out;
            }
        }
    }
    out
}

// ── selection ───────────────────────────────────────────────────────────────

/// Whether a filing may be read at `cutoff_ns`: it states an acceptance by then and a primary
/// document (the Python `parse_sec_filings` gate).
pub fn eligible(row: &FilingRow, cutoff_ns: i64) -> bool {
    row.accepted_at_ns.is_some_and(|at| at <= cutoff_ns)
        && row
            .primary_document
            .as_deref()
            .is_some_and(|d| !primary_name(d).is_empty())
}

/// The latest `limit` filings of `forms` among `rows` of `cik` accepted by `cutoff_ns`, latest
/// accepted first (ties: the later accession first).
pub fn latest<'a>(
    rows: &'a [FilingRow],
    cik: i64,
    forms: &[&str],
    cutoff_ns: i64,
    limit: usize,
) -> Vec<&'a FilingRow> {
    let mut out: Vec<&FilingRow> = rows
        .iter()
        .filter(|row| {
            row.cik == cik && forms.contains(&row.form.as_str()) && eligible(row, cutoff_ns)
        })
        .collect();
    out.sort_by(|a, b| {
        b.accepted_at_ns
            .cmp(&a.accepted_at_ns)
            .then_with(|| b.accession.cmp(&a.accession))
    });
    out.truncate(limit);
    out
}

/// Which readers want a filing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sets {
    /// Among the latest [`DISCLOSURE_DOCUMENTS`] disclosures.
    pub disclosure: bool,
    /// Among the latest [`SUPPLY_DOCUMENTS`] offering and proposed-sale notices.
    pub supply: bool,
    /// Among the latest [`PERIODIC_DOCUMENTS`] periodic reports.
    pub periodic: bool,
    /// Among the latest [`SCHEDULE13_DOCUMENTS`] Schedule 13D/G.
    pub schedule13: bool,
}

/// The filings of `cik` among `rows` whose files are wanted at `cutoff_ns` (module doc), latest
/// accepted first, each once with the sets that want it.
pub fn select(rows: &[FilingRow], cik: i64, cutoff_ns: i64) -> Vec<(FilingRow, Sets)> {
    type Wanted = BTreeMap<String, (FilingRow, Sets)>;
    fn sets_of<'a>(wanted: &'a mut Wanted, row: &FilingRow) -> &'a mut Sets {
        &mut wanted
            .entry(row.accession.clone())
            .or_insert_with(|| (row.clone(), Sets::default()))
            .1
    }
    let mut wanted: Wanted = BTreeMap::new();
    for row in latest(
        rows,
        cik,
        &DISCLOSURE_FORMS,
        cutoff_ns,
        DISCLOSURE_DOCUMENTS,
    ) {
        sets_of(&mut wanted, row).disclosure = true;
    }
    for row in latest(rows, cik, &SUPPLY_FORMS, cutoff_ns, SUPPLY_DOCUMENTS) {
        sets_of(&mut wanted, row).supply = true;
    }
    for row in latest(rows, cik, &PERIODIC_FORMS, cutoff_ns, PERIODIC_DOCUMENTS) {
        sets_of(&mut wanted, row).periodic = true;
    }
    for row in latest(
        rows,
        cik,
        &SCHEDULE13_FORMS,
        cutoff_ns,
        SCHEDULE13_DOCUMENTS,
    ) {
        sets_of(&mut wanted, row).schedule13 = true;
    }
    let mut out: Vec<(FilingRow, Sets)> = wanted.into_values().collect();
    out.sort_by(|(a, _), (b, _)| {
        b.accepted_at_ns
            .cmp(&a.accepted_at_ns)
            .then_with(|| b.accession.cmp(&a.accession))
    });
    out
}

// ── the fetcher's record ────────────────────────────────────────────────────

/// What the fetcher holds of one filing (module doc).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilingRecord {
    /// The filing's form.
    pub form: String,
    /// The files kept (rows of the dataset).
    pub kept: Vec<String>,
    /// An 8-K's or 6-K's `EX-99` exhibits its index page declares (≤ [`EXHIBITS_PER_FILING`]),
    /// once the page is read; `None` before, or for another form.
    #[serde(default)]
    pub exhibits: Option<Vec<Exhibit>>,
    /// The files the last read did not keep, with the cause ([`CAUSE_TOO_LARGE`],
    /// `SEC_DOCUMENT_HTTP_<status>`, [`CAUSE_TRANSPORT`]).
    #[serde(default)]
    pub missing: BTreeMap<String, String>,
    /// A Schedule 13D/G's `sec_schedule13.v1` row: the parser revision it was written under
    /// (`None` = not written; another revision = to parse again from the kept XML).
    #[serde(default)]
    pub parsed: Option<String>,
}

impl FilingRecord {
    /// Whether `name` is kept.
    pub fn keeps(&self, name: &str) -> bool {
        self.kept.iter().any(|k| k == name)
    }

    /// Whether every file the filing wants is kept (an exhibit form: its index read and each
    /// declared exhibit kept).
    pub fn complete(&self, primary: &str, form: &str) -> bool {
        if !self.keeps(primary) {
            return false;
        }
        if !reads_exhibits(form) {
            return true;
        }
        self.exhibits
            .as_ref()
            .is_some_and(|declared| declared.iter().all(|e| self.keeps(&e.name)))
    }
}

/// The fetcher's record of a filer (`secdoc_<cik>`, replaced each read of the filer): its latest
/// filings' state — what a reader reports for a file the dataset lacks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilerRecord {
    /// The filer.
    pub cik: i64,
    /// The read, UTC ns.
    pub read_at_ns: i64,
    /// [`RULE_VERSION`] of the read.
    pub rule_version: String,
    /// `COMPLETE` (every wanted file kept), `PARTIAL` (a file missing or a cap reached) or
    /// `LIST_NOT_READ` (`sec_filings.v1` holds no read of the filer).
    pub outcome: String,
    /// The wanted filings by accession.
    #[serde(default)]
    pub filings: BTreeMap<String, FilingRecord>,
}

/// The record's provider-cache key.
pub fn record_key(cik: i64) -> String {
    format!("secdoc_{cik}")
}

/// The fetcher's records of `ciks` (absent = never read), each provider-cache partition read once.
///
/// # Errors
///
/// A partition that cannot be read, or a record that is not one.
pub fn read_records(lake: &Path, ciks: &[i64]) -> Result<HashMap<i64, FilerRecord>> {
    let keys: Vec<String> = ciks.iter().map(|cik| record_key(*cik)).collect();
    let mut out = HashMap::new();
    for (key, row) in crate::provider_cache::get(lake, RECORD_SOURCE, &keys)? {
        let record: FilerRecord = serde_json::from_str(&row.record)
            .map_err(|e| invalid(format!("sec_documents record {key}: {e}")))?;
        out.insert(record.cik, record);
    }
    Ok(out)
}

// ── writing and reading ─────────────────────────────────────────────────────

/// What one [`put`] did.
#[derive(Clone, Debug, Default)]
pub struct PutReport {
    /// Rows added.
    pub added: usize,
    /// Rows already stored (same key).
    pub unchanged: usize,
    /// Each touched partition.
    pub partitions: Vec<AppendOutcome>,
}

/// Appends documents (one commit per touched partition, a filer's rows together).
///
/// # Errors
///
/// A row without its accession or document, or the lake refused a commit (what was committed
/// stays).
pub fn put(lake: &Path, rows: Vec<SecDocument>, now_ns: i64) -> Result<PutReport> {
    let mut grouped: BTreeMap<String, Vec<SecDocument>> = BTreeMap::new();
    for row in rows {
        if row.accession.is_empty() || row.document.is_empty() {
            return Err(invalid(
                "sec_documents: a row without accession or document",
            ));
        }
        grouped
            .entry(partition(row.cik, year_of(row.filing_date)))
            .or_default()
            .push(row);
    }
    let mut report = PutReport::default();
    for (partition, rows) in grouped {
        let outcome = docstore::append(lake, &SPEC, &partition, rows, now_ns)?;
        report.added += outcome.added;
        report.unchanged += outcome.unchanged;
        report.partitions.push(outcome);
    }
    Ok(report)
}

/// The documents of `cik` filed in `years` (each year's partition read once; a year with nothing
/// committed is empty).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn read_filer_years(
    lake: &Path,
    cik: i64,
    years: impl IntoIterator<Item = i32>,
) -> Result<Vec<SecDocument>> {
    let years: std::collections::BTreeSet<i32> = years.into_iter().collect();
    let mut out = Vec::new();
    for year in years {
        let (_, rows) = docstore::read::<SecDocument>(lake, &SPEC, &partition(cik, year))?;
        out.extend(rows.into_iter().filter(|row| row.cik == cik));
    }
    Ok(out)
}

/// Every document of `cik` (every year partition of its bucket read once).
///
/// # Errors
///
/// A partition that cannot be read or did not verify.
pub fn read_filer(lake: &Path, cik: i64) -> Result<Vec<SecDocument>> {
    let mut out = Vec::new();
    for partition in docstore::child_partitions(lake, &SPEC, &filer_prefix(cik))? {
        let (_, rows) = docstore::read::<SecDocument>(lake, &SPEC, &partition)?;
        out.extend(rows.into_iter().filter(|row| row.cik == cik));
    }
    Ok(out)
}

/// A file a filing should have that the dataset lacks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    /// Its file name (an exhibit's as its index declares it).
    pub document: String,
    /// What it is.
    pub role: Role,
    /// Why ([`CAUSE_NOT_FETCHED`], [`CAUSE_INDEX_NOT_HELD`], or the record's cause).
    pub cause: String,
}

/// One filing at a cutoff and its files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilingDocuments {
    /// The filing as `sec_filings.v1` lists it.
    pub filing: FilingRow,
    /// Its primary document's file name ([`primary_name`]).
    pub primary_name: String,
    /// Its primary document, when held.
    pub primary: Option<SecDocument>,
    /// Its index page (an 8-K or 6-K), when held.
    pub index: Option<SecDocument>,
    /// The `EX-99` exhibits the index declares that are held, in the page's order.
    pub exhibits: Vec<SecDocument>,
    /// The files it should have that are not held, with the cause.
    pub missing: Vec<Missing>,
}

impl FilingDocuments {
    /// Every file the filing should have is held.
    pub fn complete(&self) -> bool {
        self.primary.is_some() && self.missing.is_empty()
    }

    /// The text the Python disclosures read (`fetch_disclosures`): the primary's text, then each
    /// held exhibit with text as `<h6>[EXHIBIT <name>]</h6>\n<its first 200,000 characters>`,
    /// joined by a newline, the empty parts dropped, trimmed; `None` when the primary is not held
    /// or the joined text is empty (the Python `FETCH_FAILED`). An exhibit the dataset lacks is
    /// left out as the Python left out one whose request failed — [`FilingDocuments::missing`]
    /// names it.
    pub fn combined(&self) -> Option<String> {
        let primary = self.primary.as_ref()?;
        let mut parts: Vec<String> = Vec::with_capacity(1 + self.exhibits.len());
        if !primary.content.is_empty() {
            parts.push(primary.content.clone());
        }
        for exhibit in &self.exhibits {
            if exhibit.content.trim().is_empty() {
                continue;
            }
            parts.push(format!(
                "<h6>[EXHIBIT {}]</h6>\n{}",
                exhibit.document, exhibit.content
            ));
        }
        let joined = parts.join("\n");
        let text = joined.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

/// The filings of one filer at a cutoff ([`filings_as_of`]).
#[derive(Clone, Debug, PartialEq)]
pub struct FilingsRead {
    /// The filings, latest accepted first.
    pub filings: Vec<FilingDocuments>,
    /// Whether the filer's list is held over the window the filings span
    /// ([`sec_filings::window_read`]; from the oldest filing when the window is full, else
    /// [`LIST_WINDOW_DAYS`] before the cutoff) — a short or stale list may hide a later filing.
    pub list: WindowRead,
    /// The fetcher's record of the filer (`None` = never read by `sec-documents`).
    pub record: Option<FilerRecord>,
}

/// The cause of a file the dataset lacks: the record's, else [`CAUSE_NOT_FETCHED`].
fn cause_of(record: Option<&FilingRecord>, document: &str) -> String {
    record
        .and_then(|r| r.missing.get(document))
        .cloned()
        .unwrap_or_else(|| CAUSE_NOT_FETCHED.to_owned())
}

/// One filing's files among `held` (the filer's documents).
pub fn filing_documents(
    filing: &FilingRow,
    held: &[SecDocument],
    record: Option<&FilerRecord>,
) -> FilingDocuments {
    let primary_name = filing
        .primary_document
        .as_deref()
        .map(primary_name)
        .unwrap_or_default()
        .to_owned();
    let find = |name: &str, role: Role| {
        held.iter()
            .find(|d| {
                d.cik == filing.cik
                    && d.accession == filing.accession
                    && d.document == name
                    && d.role == role
            })
            .cloned()
    };
    let filing_record = record.and_then(|r| r.filings.get(&filing.accession));
    let mut missing = Vec::new();
    let primary = find(&primary_name, Role::Primary);
    if primary.is_none() {
        missing.push(Missing {
            document: primary_name.clone(),
            role: Role::Primary,
            cause: cause_of(filing_record, &primary_name),
        });
    }
    let (mut index, mut exhibits) = (None, Vec::new());
    if reads_exhibits(&filing.form) {
        let name = index_name(&filing.accession);
        index = find(&name, Role::Index);
        match &index {
            Some(page) => {
                for exhibit in exhibit_names(
                    &page.content,
                    filing.cik,
                    &filing.accession,
                    &primary_name,
                    EXHIBITS_PER_FILING,
                ) {
                    match find(&exhibit.name, Role::Exhibit) {
                        Some(held) => exhibits.push(held),
                        None => missing.push(Missing {
                            cause: cause_of(filing_record, &exhibit.name),
                            document: exhibit.name,
                            role: Role::Exhibit,
                        }),
                    }
                }
            }
            None => {
                let cause = filing_record
                    .and_then(|r| r.missing.get(&name))
                    .cloned()
                    .unwrap_or_else(|| CAUSE_INDEX_NOT_HELD.to_owned());
                missing.push(Missing {
                    document: name,
                    role: Role::Index,
                    cause,
                });
            }
        }
    }
    FilingDocuments {
        filing: filing.clone(),
        primary_name,
        primary,
        index,
        exhibits,
        missing,
    }
}

/// Whether `cik`'s list is held over the window `chosen` spans at `cutoff_ns` (module doc).
pub fn list_read(
    filers: &[FilerRow],
    cik: i64,
    chosen: &[&FilingRow],
    limit: usize,
    cutoff_ns: i64,
) -> WindowRead {
    let from_day = match chosen.last() {
        Some(oldest) if chosen.len() >= limit => oldest.filing_date,
        _ => {
            let day = crate::time::session_date(chrono_tz::America::New_York, cutoff_ns)
                .map_or(i32::MIN, crate::time::date32);
            day.saturating_sub(LIST_WINDOW_DAYS)
        }
    };
    sec_filings::window_read(
        filers,
        cik,
        from_day,
        cutoff_ns,
        sec_filings::MAX_READ_LAG_NS,
    )
}

/// The latest `limit` filings of `forms` of `cik` accepted by `cutoff_ns` ([`latest`]) with their
/// files: `sec_filings.v1` and `sec_filers.v1` of the filer's bucket, its documents' partitions of
/// the years the filings span and the fetcher's record, each read once. The disclosures: `forms` =
/// [`DISCLOSURE_FORMS`], `limit`
/// = [`DISCLOSURE_LIST`] — the Python read the files of the first [`DISCLOSURE_DOCUMENTS`] only
/// and listed the rest `NOT_REQUESTED` (a later filing's files may be held: the reader applies
/// that rule, not the dataset).
///
/// # Errors
///
/// A partition that cannot be read, or a record that is not one.
pub fn filings_as_of(
    lake: &Path,
    cik: i64,
    forms: &[&str],
    cutoff_ns: i64,
    limit: usize,
) -> Result<FilingsRead> {
    let bucket = sec_filings::bucket_of(cik);
    let listed = sec_filings::read_filings(lake, bucket)?;
    let filers = sec_filings::read_filers(lake, bucket)?;
    let chosen = latest(&listed, cik, forms, cutoff_ns, limit);
    let list = list_read(&filers, cik, &chosen, limit, cutoff_ns);
    let held = read_filer_years(lake, cik, chosen.iter().map(|f| year_of(f.filing_date)))?;
    let record = read_records(lake, &[cik])?.remove(&cik);
    let filings = chosen
        .iter()
        .map(|filing| filing_documents(filing, &held, record.as_ref()))
        .collect();
    Ok(FilingsRead {
        filings,
        list,
        record,
    })
}

// ── the primary-document reader of one assembly ─────────────────────────────

/// A primary document asked for that the dataset does not hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missed {
    /// The filer.
    pub cik: i64,
    /// The filing.
    pub accession: String,
    /// The primary document's file name.
    pub document: String,
    /// Why ([`CAUSE_NOT_FETCHED`], the fetcher's recorded cause, [`CAUSE_UNREADABLE`],
    /// [`CAUSE_FILING_DATE`]).
    pub cause: String,
}

/// The primary documents of listed filings for one assembly: each filer's year partition and its
/// fetcher record read once, kept while the reader lives. A primary is whole (never cut — the
/// exhibit cap is for `EX-99` only), its `content` the bytes decoded with `String::from_utf8_lossy`
/// and its `source_sha256` the sha256 of the bytes SEC served. A document not held is `None` and
/// its cause is kept in [`PrimaryReader::missing`].
#[derive(Debug)]
pub struct PrimaryReader<'a> {
    lake: &'a Path,
    documents: HashMap<(i64, i32), Vec<SecDocument>>,
    records: HashMap<i64, Option<FilerRecord>>,
    /// The documents asked for and not held, in the order asked.
    pub missing: Vec<Missed>,
}

impl<'a> PrimaryReader<'a> {
    /// A reader of the analysis lake `lake`.
    pub fn new(lake: &'a Path) -> PrimaryReader<'a> {
        PrimaryReader {
            lake,
            documents: HashMap::new(),
            records: HashMap::new(),
            missing: Vec::new(),
        }
    }

    /// The fetcher's cause for `cik`'s file `document` of `accession` (its record read once).
    fn cause(&mut self, cik: i64, accession: &str, document: &str) -> String {
        if !self.records.contains_key(&cik) {
            match read_records(self.lake, &[cik]) {
                Ok(mut records) => {
                    self.records.insert(cik, records.remove(&cik));
                }
                Err(error) => return format!("{CAUSE_UNREADABLE}: {error}"),
            }
        }
        self.records
            .get(&cik)
            .and_then(Option::as_ref)
            .and_then(|record| record.filings.get(accession))
            .and_then(|filing| filing.missing.get(document))
            .cloned()
            .unwrap_or_else(|| CAUSE_NOT_FETCHED.to_owned())
    }

    fn miss(&mut self, cik: i64, accession: &str, document: &str, cause: String) {
        self.missing.push(Missed {
            cik,
            accession: accession.to_owned(),
            document: document.to_owned(),
            cause,
        });
    }

    /// The primary document `document` of `cik`'s filing `accession` filed in `year`; `None` when
    /// not held (the cause in [`PrimaryReader::missing`]).
    pub fn primary(
        &mut self,
        cik: i64,
        accession: &str,
        document: &str,
        year: i32,
    ) -> Option<&SecDocument> {
        let key = (cik, year);
        if !self.documents.contains_key(&key) {
            match read_filer_years(self.lake, cik, [year]) {
                Ok(docs) => {
                    self.documents.insert(key, docs);
                }
                Err(error) => {
                    self.miss(
                        cik,
                        accession,
                        document,
                        format!("{CAUSE_UNREADABLE}: {error}"),
                    );
                    return None;
                }
            }
        }
        let at = self.documents.get(&key).and_then(|docs| {
            docs.iter().position(|d| {
                d.accession == accession && d.document == document && d.role == Role::Primary
            })
        });
        match at {
            Some(i) => self.documents.get(&key).map(|docs| &docs[i]),
            None => {
                let cause = self.cause(cik, accession, document);
                self.miss(cik, accession, document, cause);
                None
            }
        }
    }

    /// The reader `company_us::segment_facts::load_with` takes (T4.1-C): `(cik, filing)` → the
    /// filing's primary document (the archive URL's last segment, the partition of its filing
    /// day's year) as its text and the sha256 of the bytes SEC served; `None` = not held, the
    /// cause in [`PrimaryReader::missing`] — the Python's failed fetch.
    pub fn segment_document(
        &mut self,
        cik: i64,
        filing: &crate::company_us::segment_facts::Filing,
    ) -> Option<crate::company_us::segment_facts::Document> {
        let document = filing.archive_url.rsplit('/').next().unwrap_or_default();
        let Some(year) = filing
            .filed_date
            .get(..4)
            .and_then(|y| y.parse::<i32>().ok())
        else {
            self.miss(
                cik,
                &filing.accession,
                document,
                CAUSE_FILING_DATE.to_owned(),
            );
            return None;
        };
        let held = self.primary(cik, &filing.accession, document, year)?;
        Some(crate::company_us::segment_facts::Document {
            text: held.content.clone(),
            sha256: held.source_sha256.clone(),
        })
    }
}

#[cfg(test)]
mod tests;
