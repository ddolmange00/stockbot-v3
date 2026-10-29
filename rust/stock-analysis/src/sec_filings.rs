//! The US filings list (`sec_filings.v1`) and the filer reads (`sec_filers.v1`) — FINAL-FORM
//! T4.3 / T4.10: the junk filter's US inputs (FLOW-1018 §1-1 J3 · J4 · J5 · J6 · J8), the US
//! offering forms (§1-5) and the company analysis's disclosures (company_analysis US port
//! 2026-10-15). What SEC's submissions answer (`data.sec.gov/submissions/CIK##########.json`: its
//! `filings.recent` block and the older pages `filings.files` names) lists for each US filer, read
//! by `stock-filings sec-filings`. The US twin of [`crate::dart_filings`].
//!
//! * `sec_filings` rows ([`FilingRow`]): one per CIK × accession, every form, as SEC states it
//!   ([`listed`]). A later listing replaces the stated fields and moves `last_seen_ns`; the first
//!   sighting (`first_seen_ns`) is kept ([`merge_filings`]) — a filing never leaves.
//! * `sec_filers` rows ([`FilerRow`]): one per submissions read — the filer as the answer states
//!   it then (name, SIC code and description, entity type, filer category, fiscal year end,
//!   tickers, exchanges; [`filer`]) and the coverage of its list after the read ([`Coverage`],
//!   [`coverage`]): from which filing day every filing SEC listed by the read is held, and whether
//!   no older page is left unread. A read is never replaced.
//! * Partition `market=US/bucket=<NN>` = [`bucket_of`] (CIK mod [`BUCKETS`]) for both; a run
//!   merges a bucket's fresh rows into it and writes it whole ([`commit`]), then collects the
//!   generations before the one it superseded (that one stays for a reader holding it) — a bucket
//!   is rewritten every day.
//! * Two clocks, both kept: SEC publishes a filing at its acceptance ([`FilingRow::knowable_at_ns`]
//!   — `acceptanceDateTime`, else the first sighting when SEC states none), and this system first
//!   held it at `first_seen_ns`. A reader that follows the screen-input rule (inputs "filed by the
//!   as-of **and** ingested by the cutoff") takes both. The filer's identity is known from its read
//!   ([`filer_as_of`]); before a filer's first read nothing is known of it.
//! * A count over a window is a count only when the filer's list was read back to the window's
//!   start, by a read near enough the cutoff ([`window_read`]); otherwise it is unknown with its
//!   cause ([`WindowRead::cause`]) — never 0.
//! * Titles: [`FilingRow::form_items`] spells a filing as the SEC events and the disclosure kernel
//!   do (`8-K:2.02,9.01`, `424B5:`) — `stock_strategy::disclosure::{classify, categories_8k,
//!   sec_offering}` read it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use arrow::array::{Array, BooleanArray, Date32Array, Int64Array, ListArray, StringArray};
use arrow::record_batch::RecordBatch;
use chrono::NaiveDate;
use serde_json::Value;
use stock_lake::analysis_schema::{
    SEC_FILERS_DATASET, SEC_FILERS_V1, SEC_FILINGS_DATASET, SEC_FILINGS_V1, sec_filers_schema_v1,
    sec_filings_schema_v1,
};
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc};

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_bool, opt_date, opt_i64, opt_str, str_list};

/// The market.
pub const MARKET: &str = "US";
/// The partitions of each dataset (CIK mod this).
pub const BUCKETS: u32 = 64;
/// The source of every row.
pub const SOURCE_ID: &str = "sec_submissions";
/// The SEC industry code of blank-check companies (SPACs — FLOW-1018 §1-1 J8).
pub const SIC_BLANK_CHECK: &str = "6770";
/// `stock-filings sec-filings` reads a filer again once its last read is this many days old — the
/// list job's own rule (its `STALE_DAYS` is this constant) and the root of [`MAX_READ_LAG_NS`].
pub const REREAD_DAYS: i64 = 7;
/// A filer whose latest read by the cutoff is older than this is stale for a window
/// ([`window_read`]) `[U]`: the list job reads every filer again after [`REREAD_DAYS`] and the next
/// day after a new filing, runs once a day, so a read older than [`REREAD_DAYS`] and one more day
/// is a missed read. Measured from the reader's cutoff (the latest read made by it), never from the
/// wall clock: a past cutoff is judged by what was known then.
pub const MAX_READ_LAG_NS: i64 = (REREAD_DAYS + 1) * 86_400 * 1_000_000_000;
/// No read of the filer by the cutoff (`sec_filers`).
pub const CAUSE_NOT_READ: &str = "SEC_FILER_NOT_READ";
/// The filer's list was not read back to the window's start.
pub const CAUSE_WINDOW_SHORT: &str = "SEC_LIST_WINDOW_SHORT";
/// The filer's latest read by the cutoff is older than [`MAX_READ_LAG_NS`].
pub const CAUSE_READ_STALE: &str = "SEC_FILER_READ_STALE";

/// The commit key of a filing.
const FILING_KEY: [&str; 2] = ["cik", "accession"];
/// The commit key of a read.
const FILER_KEY: [&str; 2] = ["cik", "read_at_ns"];
/// How long a quarantined writer's output is kept (the docstore's).
const QUARANTINE_GRACE_NS: i64 = 7 * 24 * 3_600 * 1_000_000_000;

/// The bucket of a filer.
pub fn bucket_of(cik: i64) -> u32 {
    u32::try_from(cik.rem_euclid(i64::from(BUCKETS))).unwrap_or(0)
}

/// `market=US/bucket=<NN>`.
pub fn partition(bucket: u32) -> String {
    format!("market={MARKET}/bucket={bucket:02}")
}

/// One `sec_filings.v1` row (the schema's doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilingRow {
    /// The filer.
    pub cik: i64,
    /// The accession number (`0000320193-26-000010`).
    pub accession: String,
    /// The form, trimmed, upper case (`8-K`, `424B5`, `SC 13D/A`).
    pub form: String,
    /// The filing day (Date32).
    pub filing_date: i32,
    /// The report's period day, when SEC states one (Date32).
    pub report_date: Option<i32>,
    /// `acceptanceDateTime` read as UTC, ns.
    pub accepted_at_ns: Option<i64>,
    /// The primary document, as stated (a rendering folder included).
    pub primary_document: Option<String>,
    /// Its description, as stated.
    pub primary_doc_description: Option<String>,
    /// The 8-K items, as stated (`2.02,9.01`).
    pub items: Option<String>,
    /// The filing's size in bytes.
    pub size: Option<i64>,
    /// SEC's XBRL flag.
    pub is_xbrl: Option<bool>,
    /// SEC's inline-XBRL flag.
    pub is_inline_xbrl: Option<bool>,
    /// The first read that listed it, UTC ns.
    pub first_seen_ns: i64,
    /// The latest read that listed it, UTC ns.
    pub last_seen_ns: i64,
    /// The run that last wrote it, UTC ns.
    pub collected_at_ns: i64,
}

impl FilingRow {
    /// When the filing was public: its acceptance, else (SEC stated none) its first sighting.
    pub fn knowable_at_ns(&self) -> i64 {
        self.accepted_at_ns.unwrap_or(self.first_seen_ns)
    }

    /// The form and its items as the SEC events spell them (`8-K:2.02,9.01`, `10-Q:`) — what
    /// `stock_strategy::disclosure` reads.
    pub fn form_items(&self) -> String {
        format!("{}:{}", self.form, self.items.as_deref().unwrap_or(""))
    }
}

/// One `sec_filers.v1` row (the schema's doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilerRow {
    /// The filer.
    pub cik: i64,
    /// When the submissions answer was received, UTC ns.
    pub read_at_ns: i64,
    /// The filer's name, as stated.
    pub name: Option<String>,
    /// The SEC Standard Industrial Classification code, as stated ([`SIC_BLANK_CHECK`]).
    pub sic: Option<String>,
    /// Its description, as stated.
    pub sic_description: Option<String>,
    /// `entityType` (`operating` …), as stated.
    pub entity_type: Option<String>,
    /// The filer status (`category`), as stated.
    pub category: Option<String>,
    /// `fiscalYearEnd` (`MMDD`), as stated.
    pub fiscal_year_end: Option<String>,
    /// `stateOfIncorporation`, as stated.
    pub state_of_incorporation: Option<String>,
    /// The tickers SEC lists, blanks dropped.
    pub tickers: Vec<String>,
    /// The exchanges SEC lists, blanks dropped.
    pub exchanges: Vec<String>,
    /// Filings in the answer's `filings.recent`.
    pub recent_count: i64,
    /// Older pages the answer names (`filings.files`).
    pub pages: i64,
    /// Of them, read by this read.
    pub pages_read: i64,
    /// The earliest filing day from which every filing listed by the read is held (Date32);
    /// `None` = no coverage established.
    pub covered_from: Option<i32>,
    /// No older page is left unread: the filer's whole list is held.
    pub history_complete: bool,
    /// The run, UTC ns.
    pub collected_at_ns: i64,
}

impl FilerRow {
    /// A blank-check company (SIC [`SIC_BLANK_CHECK`]); `None` when SEC stated no code.
    pub fn is_blank_check(&self) -> Option<bool> {
        self.sic.as_deref().map(|sic| sic == SIC_BLANK_CHECK)
    }
}

/// What [`listed`] read of one column block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listing {
    /// Entries the block lists (its `accessionNumber` column).
    pub entries: usize,
    /// Entries kept as rows.
    pub rows: usize,
    /// Entries left out, by the field SEC did not state well.
    pub malformed: BTreeMap<&'static str, usize>,
    /// The earliest filing day of the rows (Date32).
    pub earliest: Option<i32>,
}

fn text_at(values: &[Value], i: usize) -> Option<String> {
    let value = values.get(i)?.as_str()?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn flag_at(values: &[Value], i: usize) -> Option<bool> {
    match values.get(i)? {
        Value::Bool(flag) => Some(*flag),
        Value::Number(n) => n.as_i64().map(|n| n != 0),
        _ => None,
    }
}

fn day_of(text: &str) -> Option<i32> {
    NaiveDate::parse_from_str(text.get(..10).unwrap_or(text), "%Y-%m-%d")
        .ok()
        .map(crate::time::date32)
}

/// `acceptanceDateTime` (`2026-10-06T16:05:09.000Z`) as UTC ns — read as stated, the way the
/// Python readers (`poll_adverse_disclosures.accepted_ns`) read it.
pub fn accepted_ns(text: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(text.trim())
        .ok()
        .and_then(|moment| moment.timestamp_nanos_opt())
}

/// An accession number as SEC writes it: ten digits, two, six, dash-separated.
pub fn is_accession(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 20
        && bytes.iter().enumerate().all(|(i, b)| match i {
            10 | 13 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// The rows of one column block (`filings.recent`, or an older page — the same columns) of
/// `cik`'s answer read at `seen_ns` by the run of `collected_ns`: every form; an entry without a
/// well-formed accession, a form or a filing day is no row and is counted (module doc).
pub fn listed(
    block: &Value,
    cik: i64,
    seen_ns: i64,
    collected_ns: i64,
) -> (Vec<FilingRow>, Listing) {
    let values = |name: &str| block[name].as_array().cloned().unwrap_or_default();
    let accessions = values("accessionNumber");
    let (forms, filed, reported, accepted) = (
        values("form"),
        values("filingDate"),
        values("reportDate"),
        values("acceptanceDateTime"),
    );
    let (documents, descriptions, items, sizes) = (
        values("primaryDocument"),
        values("primaryDocDescription"),
        values("items"),
        values("size"),
    );
    let (xbrl, inline) = (values("isXBRL"), values("isInlineXBRL"));
    let mut listing = Listing {
        entries: accessions.len(),
        ..Listing::default()
    };
    let mut out = Vec::with_capacity(accessions.len());
    for i in 0..accessions.len() {
        let Some(accession) = text_at(&accessions, i).filter(|a| is_accession(a)) else {
            *listing.malformed.entry("accession").or_default() += 1;
            continue;
        };
        let Some(form) = text_at(&forms, i) else {
            *listing.malformed.entry("form").or_default() += 1;
            continue;
        };
        let Some(filing_date) = text_at(&filed, i).and_then(|d| day_of(&d)) else {
            *listing.malformed.entry("filing_date").or_default() += 1;
            continue;
        };
        listing.earliest = Some(listing.earliest.map_or(filing_date, |e| e.min(filing_date)));
        out.push(FilingRow {
            cik,
            accession,
            form: form.to_ascii_uppercase(),
            filing_date,
            report_date: text_at(&reported, i).and_then(|d| day_of(&d)),
            accepted_at_ns: text_at(&accepted, i).and_then(|t| accepted_ns(&t)),
            primary_document: text_at(&documents, i),
            primary_doc_description: text_at(&descriptions, i),
            items: text_at(&items, i),
            size: sizes.get(i).and_then(Value::as_i64),
            is_xbrl: flag_at(&xbrl, i),
            is_inline_xbrl: flag_at(&inline, i),
            first_seen_ns: seen_ns,
            last_seen_ns: seen_ns,
            collected_at_ns: collected_ns,
        });
    }
    listing.rows = out.len();
    (out, listing)
}

/// One older page a submissions answer names (`filings.files`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// Its file name (`CIK0000320193-submissions-001.json`).
    pub name: String,
    /// The first filing day it holds, as stated (Date32).
    pub filing_from: Option<i32>,
    /// The last filing day it holds, as stated (Date32).
    pub filing_to: Option<i32>,
}

/// The older pages a submissions answer names, newest first (by `filingTo`; a page without one
/// last).
pub fn pages(submissions: &Value) -> Vec<Page> {
    let mut out: Vec<Page> = submissions["filings"]["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|page| {
            let name = page["name"]
                .as_str()
                .map(str::trim)
                .filter(|n| !n.is_empty())?;
            Some(Page {
                name: name.to_owned(),
                filing_from: page["filingFrom"].as_str().and_then(day_of),
                filing_to: page["filingTo"].as_str().and_then(day_of),
            })
        })
        .collect();
    out.sort_by(|a, b| b.filing_to.cmp(&a.filing_to).then(a.name.cmp(&b.name)));
    out
}

/// What a filer's read holds of its list ([`coverage`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Coverage {
    /// The earliest filing day from which every filing listed by the read is held (Date32);
    /// `None` = none established.
    pub covered_from: Option<i32>,
    /// No older page is left unread.
    pub history_complete: bool,
}

/// One page of a read, for its coverage: the page, and the earliest filing day of its rows when
/// it was read (`None` = not read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRead {
    /// The page.
    pub page: Page,
    /// Read, and the earliest filing day of its rows (`Some(None)`: read, no row).
    pub read: Option<Option<i32>>,
}

/// The coverage of a read (module doc): the recent block's span (`recent_earliest`, `None` when it
/// lists nothing), widened by each older page read newest first while they meet (a page left
/// unread ends it), then joined to the previous read's coverage when this read reaches back to
/// that read's day (`previous` = its coverage and its New York read day). A read with an entry it
/// could not keep (`malformed`) establishes none.
pub fn coverage(
    recent_earliest: Option<i32>,
    pages: &[PageRead],
    malformed: bool,
    previous: Option<(Coverage, i32)>,
) -> Coverage {
    if malformed {
        return Coverage {
            covered_from: None,
            history_complete: false,
        };
    }
    let mut from = recent_earliest;
    let mut complete = true;
    for page in pages {
        match &page.read {
            Some(earliest) => {
                let start = page.page.filing_from.or(*earliest);
                if let Some(start) = start {
                    from = Some(from.map_or(start, |f| f.min(start)));
                }
            }
            None => {
                complete = false;
                break;
            }
        }
    }
    if from.is_none() && complete {
        // Nothing listed and nothing left: the filer has no filing.
        return Coverage {
            covered_from: None,
            history_complete: true,
        };
    }
    if let (Some(start), Some((held, read_day))) = (from, previous)
        && start <= read_day
    {
        if held.history_complete {
            complete = true;
        }
        if let Some(held_from) = held.covered_from {
            from = Some(start.min(held_from));
        }
    }
    Coverage {
        covered_from: from,
        history_complete: complete,
    }
}

/// The older pages a read of a filer must read so its list reaches `floor` (module doc): none
/// when the recent block and the previous read's coverage already reach it (or hold the whole
/// list); else every page whose span reaches the floor, newest first.
pub fn pages_needed(
    pages: &[Page],
    recent_earliest: Option<i32>,
    previous: Option<(Coverage, i32)>,
    floor: i32,
) -> Vec<Page> {
    let unread: Vec<PageRead> = pages
        .iter()
        .map(|page| PageRead {
            page: page.clone(),
            read: None,
        })
        .collect();
    let joined = coverage(recent_earliest, &unread, false, previous);
    if pages.is_empty()
        || joined.history_complete
        || joined.covered_from.is_some_and(|from| from <= floor)
    {
        return Vec::new();
    }
    pages
        .iter()
        .filter(|page| page.filing_to.is_none_or(|to| to >= floor))
        .cloned()
        .collect()
}

/// The filer row of `cik`'s submissions answer read at `read_at_ns` (identity as stated; the
/// counts and the coverage as the read made them).
///
/// # Errors
///
/// A body that is not `cik`'s submissions answer (`cik_mismatch`).
pub fn filer(
    submissions: &Value,
    cik: i64,
    read_at_ns: i64,
    counts: (i64, i64, i64),
    coverage: Coverage,
    collected_ns: i64,
) -> std::result::Result<FilerRow, &'static str> {
    let stated = match &submissions["cik"] {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    };
    if stated != Some(cik) {
        return Err("cik_mismatch");
    }
    let text = |name: &str| match &submissions[name] {
        Value::String(s) => Some(s.trim().to_owned()).filter(|s| !s.is_empty()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let list = |name: &str| -> Vec<String> {
        submissions[name]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
            .map(str::to_owned)
            .collect()
    };
    let (recent_count, pages, pages_read) = counts;
    Ok(FilerRow {
        cik,
        read_at_ns,
        name: text("name"),
        sic: text("sic"),
        sic_description: text("sicDescription"),
        entity_type: text("entityType"),
        category: text("category"),
        fiscal_year_end: text("fiscalYearEnd"),
        state_of_incorporation: text("stateOfIncorporation"),
        tickers: list("tickers"),
        exchanges: list("exchanges"),
        recent_count,
        pages,
        pages_read,
        covered_from: coverage.covered_from,
        history_complete: coverage.history_complete,
        collected_at_ns: collected_ns,
    })
}

/// The `sec_filings` batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn filings_batch(rows: &[FilingRow]) -> Result<RecordBatch> {
    let table = Table::new(sec_filings_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        table.set(&mut c, "market", s(MARKET))?;
        table.set(&mut c, "cik", Cell::I64(r.cik))?;
        table.set(&mut c, "accession", s(&r.accession))?;
        table.set(&mut c, "form", s(&r.form))?;
        table.set(&mut c, "filing_date", Cell::Date(r.filing_date))?;
        table.set(&mut c, "report_date", Cell::opt_date(r.report_date))?;
        table.set(&mut c, "accepted_at_ns", Cell::opt_i64(r.accepted_at_ns))?;
        table.set(
            &mut c,
            "primary_document",
            Cell::opt_str(r.primary_document.clone()),
        )?;
        table.set(
            &mut c,
            "primary_doc_description",
            Cell::opt_str(r.primary_doc_description.clone()),
        )?;
        table.set(&mut c, "items", Cell::opt_str(r.items.clone()))?;
        table.set(&mut c, "size", Cell::opt_i64(r.size))?;
        table.set(&mut c, "is_xbrl", Cell::opt_bool(r.is_xbrl))?;
        table.set(&mut c, "is_inline_xbrl", Cell::opt_bool(r.is_inline_xbrl))?;
        table.set(&mut c, "first_seen_ns", Cell::I64(r.first_seen_ns))?;
        table.set(&mut c, "last_seen_ns", Cell::I64(r.last_seen_ns))?;
        table.set(&mut c, "source_id", s(SOURCE_ID))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(r.collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The `sec_filings` rows of one batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn filing_rows_of(batch: &RecordBatch) -> Result<Vec<FilingRow>> {
    filing_rows_where(batch, |_| true)
}

/// The `sec_filings` rows of one batch whose knowable instant ([`FilingRow::knowable_at_ns`]:
/// `accepted_at_ns`, else `first_seen_ns`) `keep` admits — [`filing_rows_of`] without building
/// the rows a window reader drops at once (a bucket holds every filing since each filer's first,
/// a 45-day reader keeps a few percent of them).
///
/// # Errors
///
/// A column the contract does not have.
pub fn filing_rows_where(
    batch: &RecordBatch,
    mut keep: impl FnMut(i64) -> bool,
) -> Result<Vec<FilingRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let i = |name: &str| column::<Int64Array>(batch, name);
    let (accession, form, document, description, items) = (
        s("accession")?,
        s("form")?,
        s("primary_document")?,
        s("primary_doc_description")?,
        s("items")?,
    );
    let (cik, accepted, size, first, last, collected) = (
        i("cik")?,
        i("accepted_at_ns")?,
        i("size")?,
        i("first_seen_ns")?,
        i("last_seen_ns")?,
        i("collected_at_ns")?,
    );
    let filed = column::<Date32Array>(batch, "filing_date")?;
    let reported = column::<Date32Array>(batch, "report_date")?;
    let xbrl = column::<BooleanArray>(batch, "is_xbrl")?;
    let inline = column::<BooleanArray>(batch, "is_inline_xbrl")?;
    let owned = |array: &StringArray, k: usize| opt_str(array, k).map(str::to_owned);
    Ok((0..batch.num_rows())
        .filter(|&k| keep(opt_i64(accepted, k).unwrap_or_else(|| first.value(k))))
        .map(|k| FilingRow {
            cik: cik.value(k),
            accession: accession.value(k).to_owned(),
            form: form.value(k).to_owned(),
            filing_date: filed.value(k),
            report_date: opt_date(reported, k),
            accepted_at_ns: opt_i64(accepted, k),
            primary_document: owned(document, k),
            primary_doc_description: owned(description, k),
            items: owned(items, k),
            size: opt_i64(size, k),
            is_xbrl: opt_bool(xbrl, k),
            is_inline_xbrl: opt_bool(inline, k),
            first_seen_ns: first.value(k),
            last_seen_ns: last.value(k),
            collected_at_ns: collected.value(k),
        })
        .collect())
}

/// The `sec_filers` batch of `rows` (in the order given).
///
/// # Errors
///
/// A row the contract refuses.
pub fn filers_batch(rows: &[FilerRow]) -> Result<RecordBatch> {
    let table = Table::new(sec_filers_schema_v1());
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let mut c = table.row();
        let s = |v: &str| Cell::Str(v.to_string());
        let o = |v: &Option<String>| Cell::opt_str(v.clone());
        table.set(&mut c, "market", s(MARKET))?;
        table.set(&mut c, "cik", Cell::I64(r.cik))?;
        table.set(&mut c, "read_at_ns", Cell::I64(r.read_at_ns))?;
        table.set(&mut c, "name", o(&r.name))?;
        table.set(&mut c, "sic", o(&r.sic))?;
        table.set(&mut c, "sic_description", o(&r.sic_description))?;
        table.set(&mut c, "entity_type", o(&r.entity_type))?;
        table.set(&mut c, "category", o(&r.category))?;
        table.set(&mut c, "fiscal_year_end", o(&r.fiscal_year_end))?;
        table.set(
            &mut c,
            "state_of_incorporation",
            o(&r.state_of_incorporation),
        )?;
        table.set(&mut c, "tickers", Cell::StrList(r.tickers.clone()))?;
        table.set(&mut c, "exchanges", Cell::StrList(r.exchanges.clone()))?;
        table.set(&mut c, "recent_count", Cell::I64(r.recent_count))?;
        table.set(&mut c, "pages", Cell::I64(r.pages))?;
        table.set(&mut c, "pages_read", Cell::I64(r.pages_read))?;
        table.set(&mut c, "covered_from", Cell::opt_date(r.covered_from))?;
        table.set(&mut c, "history_complete", Cell::Bool(r.history_complete))?;
        table.set(&mut c, "source_id", s(SOURCE_ID))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(r.collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The `sec_filers` rows of one batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn filer_rows_of(batch: &RecordBatch) -> Result<Vec<FilerRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let i = |name: &str| column::<Int64Array>(batch, name);
    let (name, sic, sic_description, entity_type) = (
        s("name")?,
        s("sic")?,
        s("sic_description")?,
        s("entity_type")?,
    );
    let (category, fiscal_year_end, state) = (
        s("category")?,
        s("fiscal_year_end")?,
        s("state_of_incorporation")?,
    );
    let (cik, read_at, recent, pages, pages_read, collected) = (
        i("cik")?,
        i("read_at_ns")?,
        i("recent_count")?,
        i("pages")?,
        i("pages_read")?,
        i("collected_at_ns")?,
    );
    let tickers = column::<ListArray>(batch, "tickers")?;
    let exchanges = column::<ListArray>(batch, "exchanges")?;
    let covered = column::<Date32Array>(batch, "covered_from")?;
    let complete = column::<BooleanArray>(batch, "history_complete")?;
    let owned = |array: &StringArray, k: usize| opt_str(array, k).map(str::to_owned);
    Ok((0..batch.num_rows())
        .map(|k| FilerRow {
            cik: cik.value(k),
            read_at_ns: read_at.value(k),
            name: owned(name, k),
            sic: owned(sic, k),
            sic_description: owned(sic_description, k),
            entity_type: owned(entity_type, k),
            category: owned(category, k),
            fiscal_year_end: owned(fiscal_year_end, k),
            state_of_incorporation: owned(state, k),
            tickers: str_list(tickers, k),
            exchanges: str_list(exchanges, k),
            recent_count: recent.value(k),
            pages: pages.value(k),
            pages_read: pages_read.value(k),
            covered_from: opt_date(covered, k),
            history_complete: !complete.is_null(k) && complete.value(k),
            collected_at_ns: collected.value(k),
        })
        .collect())
}

/// Every filing of one bucket (empty when nothing is committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_filings(lake: &Path, bucket: u32) -> Result<Vec<FilingRow>> {
    Ok(held_filings(lake, bucket, |_| true)?.1)
}

/// The generation `CURRENT` names for one bucket's filings (`None` = nothing committed).
///
/// # Errors
///
/// `CURRENT` cannot be read.
pub fn filings_generation(lake: &Path, bucket: u32) -> Result<Option<u64>> {
    crate::ingest::committed_generation(lake, SEC_FILINGS_DATASET, &partition(bucket))
}

/// The generation `CURRENT` names for one bucket's filer reads (`None` = nothing committed).
///
/// # Errors
///
/// `CURRENT` cannot be read.
pub fn filers_generation(lake: &Path, bucket: u32) -> Result<Option<u64>> {
    crate::ingest::committed_generation(lake, SEC_FILERS_DATASET, &partition(bucket))
}

/// One bucket's filings with the generation they were read at (`(None, [])` = nothing committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_filings_held(lake: &Path, bucket: u32) -> Result<(Option<u64>, Vec<FilingRow>)> {
    held_filings(lake, bucket, |_| true)
}

/// [`read_filings_held`] of the filings whose knowable instant `keep` admits
/// ([`filing_rows_where`]).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_filings_held_where(
    lake: &Path,
    bucket: u32,
    keep: impl FnMut(i64) -> bool,
) -> Result<(Option<u64>, Vec<FilingRow>)> {
    held_filings(lake, bucket, keep)
}

/// One bucket's filer reads with the generation they were read at.
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_filers_held(lake: &Path, bucket: u32) -> Result<(Option<u64>, Vec<FilerRow>)> {
    held_filers(lake, bucket)
}

/// The current generation of one bucket's filings and its rows `keep` admits.
fn held_filings(
    lake: &Path,
    bucket: u32,
    mut keep: impl FnMut(i64) -> bool,
) -> Result<(Option<u64>, Vec<FilingRow>)> {
    let Some((generation, batches)) =
        read_committed(lake, SEC_FILINGS_DATASET, &partition(bucket))?
    else {
        return Ok((None, Vec::new()));
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(filing_rows_where(batch, &mut keep)?);
    }
    Ok((Some(generation), out))
}

/// Every read of one bucket (empty when nothing is committed).
///
/// # Errors
///
/// The partition cannot be read or did not verify.
pub fn read_filers(lake: &Path, bucket: u32) -> Result<Vec<FilerRow>> {
    Ok(held_filers(lake, bucket)?.1)
}

/// The current generation of one bucket's reads and its rows.
fn held_filers(lake: &Path, bucket: u32) -> Result<(Option<u64>, Vec<FilerRow>)> {
    let Some((generation, batches)) = read_committed(lake, SEC_FILERS_DATASET, &partition(bucket))?
    else {
        return Ok((None, Vec::new()));
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(filer_rows_of(batch)?);
    }
    Ok((Some(generation), out))
}

/// Collects one bucket's generations before `superseded` (kept for a reader that holds it) once
/// past the lake's grace. A failed collection leaves files, never rows: the next commit collects
/// them.
fn collect(lake: &Path, dataset: &str, bucket: u32, superseded: Option<u64>, now_ns: i64) {
    let partition = partition(bucket);
    let pinned: Vec<u64> = superseded.into_iter().collect();
    let _ = gc(&GcRequest {
        root: lake,
        dataset,
        partition: &partition,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: QUARANTINE_GRACE_NS,
        now_ns,
        pinned: &pinned,
    });
}

/// The latest read of every filer, every bucket read once (what `stock-filings sec-filings`
/// plans by).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn latest_reads(lake: &Path) -> Result<HashMap<i64, FilerRow>> {
    let mut out: HashMap<i64, FilerRow> = HashMap::new();
    for bucket in 0..BUCKETS {
        for row in read_filers(lake, bucket)? {
            let newer = out
                .get(&row.cik)
                .is_none_or(|held| held.read_at_ns < row.read_at_ns);
            if newer {
                out.insert(row.cik, row);
            }
        }
    }
    Ok(out)
}

/// `held` with `fresh` merged in (module doc): a filing held keeps its first sighting and takes
/// the later listing's stated fields and `last_seen_ns`; the rest is added. Ordered by CIK, then
/// [`FilingRow::knowable_at_ns`], then accession.
pub fn merge_filings(held: Vec<FilingRow>, fresh: Vec<FilingRow>) -> Vec<FilingRow> {
    let mut rows: BTreeMap<(i64, String), FilingRow> = BTreeMap::new();
    for row in held.into_iter().chain(fresh) {
        match rows.entry((row.cik, row.accession.clone())) {
            Entry::Vacant(slot) => {
                slot.insert(row);
            }
            Entry::Occupied(mut slot) => {
                let kept = slot.get_mut();
                let first = kept.first_seen_ns.min(row.first_seen_ns);
                let last = kept.last_seen_ns.max(row.last_seen_ns);
                if row.last_seen_ns >= kept.last_seen_ns {
                    *kept = row;
                }
                kept.first_seen_ns = first;
                kept.last_seen_ns = last;
            }
        }
    }
    let mut out: Vec<FilingRow> = rows.into_values().collect();
    out.sort_by(|a, b| {
        (a.cik, a.knowable_at_ns(), &a.accession).cmp(&(b.cik, b.knowable_at_ns(), &b.accession))
    });
    out
}

/// `held` with `fresh` reads added (a read is never replaced). Ordered by CIK, then read.
pub fn merge_filers(held: Vec<FilerRow>, fresh: Vec<FilerRow>) -> Vec<FilerRow> {
    let mut rows: BTreeMap<(i64, i64), FilerRow> = BTreeMap::new();
    for row in held.into_iter().chain(fresh) {
        rows.entry((row.cik, row.read_at_ns)).or_insert(row);
    }
    rows.into_values().collect()
}

/// Merges one bucket's fresh filings and reads into what it holds ([`merge_filings`],
/// [`merge_filers`]) and commits each dataset that has fresh rows (a partition whose content did
/// not change writes nothing), then collects the generations a write left behind (module doc;
/// `now_ns` the clock of the grace): `(filings, filers)` reports.
///
/// # Errors
///
/// A row of another bucket; a partition that cannot be read; a row the contract refuses; the lake
/// refused a commit (the filings committed before the reads stay).
pub fn commit(
    lake: &Path,
    bucket: u32,
    filings: Vec<FilingRow>,
    filers: Vec<FilerRow>,
    now_ns: i64,
) -> Result<(Option<CommitReport>, Option<CommitReport>)> {
    if let Some(cik) = filings
        .iter()
        .map(|r| r.cik)
        .chain(filers.iter().map(|r| r.cik))
        .find(|cik| bucket_of(*cik) != bucket)
    {
        return Err(invalid(format!(
            "sec_filings: CIK {cik} is not of bucket {bucket}"
        )));
    }
    let revisions = [format!("source:{SOURCE_ID}")];
    let filed = if filings.is_empty() {
        None
    } else {
        let (superseded, held) = held_filings(lake, bucket, |_| true)?;
        let report = commit_one(
            lake,
            SEC_FILINGS_DATASET,
            SEC_FILINGS_V1,
            &partition(bucket),
            filings_batch(&merge_filings(held, filings))?,
            &FILING_KEY,
            &revisions,
        )?;
        if report.written {
            collect(lake, SEC_FILINGS_DATASET, bucket, superseded, now_ns);
        }
        Some(report)
    };
    let read = if filers.is_empty() {
        None
    } else {
        let (superseded, held) = held_filers(lake, bucket)?;
        let report = commit_one(
            lake,
            SEC_FILERS_DATASET,
            SEC_FILERS_V1,
            &partition(bucket),
            filers_batch(&merge_filers(held, filers))?,
            &FILER_KEY,
            &revisions,
        )?;
        if report.written {
            collect(lake, SEC_FILERS_DATASET, bucket, superseded, now_ns);
        }
        Some(report)
    };
    Ok((filed, read))
}

/// The latest read of `cik` among `rows` made by `cutoff_ns` — the filer as known then.
pub fn filer_as_of(rows: &[FilerRow], cik: i64, cutoff_ns: i64) -> Option<&FilerRow> {
    rows.iter()
        .filter(|row| row.cik == cik && row.read_at_ns <= cutoff_ns)
        .max_by_key(|row| row.read_at_ns)
}

/// Whether a filer's list is held over a window ([`window_read`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowRead {
    /// Every filing from the window's start listed by the read is held, and the read is within
    /// [`MAX_READ_LAG_NS`] of the cutoff.
    Read {
        /// The read that covers it, UTC ns.
        read_at_ns: i64,
    },
    /// No read of the filer by the cutoff ([`CAUSE_NOT_READ`]).
    NotRead,
    /// The latest read by the cutoff does not reach back to the window's start
    /// ([`CAUSE_WINDOW_SHORT`]).
    Short {
        /// Its coverage start (Date32; `None` = none established).
        covered_from: Option<i32>,
    },
    /// The latest read by the cutoff is older than [`MAX_READ_LAG_NS`] ([`CAUSE_READ_STALE`]).
    Stale {
        /// That read, UTC ns.
        read_at_ns: i64,
    },
}

impl WindowRead {
    /// The cause code of a window that cannot be counted; `None` when it can.
    pub fn cause(&self) -> Option<&'static str> {
        match self {
            WindowRead::Read { .. } => None,
            WindowRead::NotRead => Some(CAUSE_NOT_READ),
            WindowRead::Short { .. } => Some(CAUSE_WINDOW_SHORT),
            WindowRead::Stale { .. } => Some(CAUSE_READ_STALE),
        }
    }
}

/// Whether `cik`'s filings of the window from filing day `from_day` (Date32) through `cutoff_ns`
/// can be counted from `sec_filings` (module doc): its latest read by the cutoff covers back to
/// `from_day` (or holds the whole list) and is within `max_lag_ns` of the cutoff
/// ([`MAX_READ_LAG_NS`] the default).
pub fn window_read(
    rows: &[FilerRow],
    cik: i64,
    from_day: i32,
    cutoff_ns: i64,
    max_lag_ns: i64,
) -> WindowRead {
    let Some(read) = filer_as_of(rows, cik, cutoff_ns) else {
        return WindowRead::NotRead;
    };
    let reaches = read.history_complete || read.covered_from.is_some_and(|from| from <= from_day);
    if !reaches {
        return WindowRead::Short {
            covered_from: read.covered_from,
        };
    }
    if cutoff_ns - read.read_at_ns > max_lag_ns {
        return WindowRead::Stale {
            read_at_ns: read.read_at_ns,
        };
    }
    WindowRead::Read {
        read_at_ns: read.read_at_ns,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn d(text: &str) -> i32 {
        crate::time::parse_date(text).expect("a date")
    }

    fn block() -> Value {
        json!({
            "accessionNumber": ["0000320193-26-000102", "0000320193-26-000101", "bad", "0000320193-26-000099"],
            "filingDate": ["2026-10-13", "2026-10-10", "2026-10-09", "2025-11-01"],
            "reportDate": ["2026-10-13", "", "", "2025-09-27"],
            "acceptanceDateTime": ["2026-10-13T16:30:12.000Z", "", "", "2025-11-01T06:01:36.000Z"],
            "form": ["8-K", "424b5", "4", "10-K"],
            "items": ["5.01,9.01", "", "", ""],
            "primaryDocument": ["form8-k.htm", "d1.htm", "x.xml", "aapl-20250927.htm"],
            "primaryDocDescription": ["8-K", "424B5", "", "10-K"],
            "size": [12345, 678, 1, 999999],
            "isXBRL": [0, 0, 0, 1],
            "isInlineXBRL": [0, 0, 0, 1]
        })
    }

    /// A block's entries become rows as SEC states them — the form upper case, a blank stated
    /// field absent, the acceptance as UTC ns — and an entry without a well-formed accession is
    /// counted, not kept.
    #[test]
    fn a_block_lists_every_form_as_stated() {
        let (rows, listing) = listed(&block(), 320_193, 7, 9);
        assert_eq!((listing.entries, listing.rows), (4, 3));
        assert_eq!(listing.malformed.get("accession"), Some(&1));
        assert_eq!(listing.earliest, Some(d("2025-11-01")));
        let eight_k = &rows[0];
        assert_eq!(eight_k.form_items(), "8-K:5.01,9.01");
        assert_eq!(
            eight_k.accepted_at_ns,
            Some(1_791_909_012_000_000_000),
            "2026-10-13T16:30:12Z"
        );
        assert_eq!(eight_k.knowable_at_ns(), 1_791_909_012_000_000_000);
        assert_eq!((eight_k.is_xbrl, eight_k.size), (Some(false), Some(12_345)));
        let offering = &rows[1];
        assert_eq!(offering.form_items(), "424B5:");
        assert_eq!(
            (offering.report_date, offering.accepted_at_ns),
            (None, None)
        );
        assert_eq!(
            offering.knowable_at_ns(),
            7,
            "no acceptance: the first sighting"
        );
        assert_eq!((offering.first_seen_ns, offering.collected_at_ns), (7, 9));
        assert_eq!(rows[2].report_date, Some(d("2025-09-27")));
        assert!(is_accession("0000320193-26-000102"));
        assert!(!is_accession("0000320193-26-00010"));
        assert_eq!(bucket_of(320_193), 1);
        assert_eq!(partition(1), "market=US/bucket=01");
    }

    /// The answer's identity as stated (blanks absent, null exchanges dropped); another filer's
    /// answer is refused.
    #[test]
    fn a_filer_row_states_the_identity_and_the_read() {
        let answer = json!({
            "cik": "0001234567", "name": "Blank Check Acquisition Corp", "sic": "6770",
            "sicDescription": "Blank Checks", "entityType": "operating",
            "category": "Non-accelerated filer<br>Smaller reporting company",
            "fiscalYearEnd": "1231", "stateOfIncorporation": "",
            "tickers": ["BCAC", "BCACW"], "exchanges": ["Nasdaq", null]
        });
        let cover = Coverage {
            covered_from: Some(d("2024-10-01")),
            history_complete: true,
        };
        let row = filer(&answer, 1_234_567, 50, (12, 0, 0), cover, 60).expect("a filer");
        assert_eq!(row.sic.as_deref(), Some("6770"));
        assert_eq!(row.is_blank_check(), Some(true));
        assert_eq!(row.state_of_incorporation, None);
        assert_eq!(row.tickers, ["BCAC", "BCACW"]);
        assert_eq!(row.exchanges, ["Nasdaq"]);
        assert_eq!((row.recent_count, row.read_at_ns), (12, 50));
        assert_eq!(
            filer(&answer, 7_654_321, 50, (0, 0, 0), cover, 60),
            Err("cik_mismatch")
        );
        let unstated = filer(&json!({"cik": 5}), 5, 1, (0, 0, 0), cover, 1).expect("a filer");
        assert_eq!(unstated.is_blank_check(), None);
    }

    fn page(name: &str, from: &str, to: &str) -> Page {
        Page {
            name: name.to_owned(),
            filing_from: Some(d(from)),
            filing_to: Some(d(to)),
        }
    }

    /// The pages newest first; a read reaches back through the pages read while they meet; an
    /// unread page ends it; a malformed entry establishes nothing; the previous read's coverage
    /// joins when this read reaches its day.
    #[test]
    fn coverage_follows_what_was_read() {
        let answer = json!({"filings": {"files": [
            {"name": "p-002.json", "filingFrom": "2019-01-01", "filingTo": "2022-12-31"},
            {"name": "p-001.json", "filingFrom": "2023-01-01", "filingTo": "2025-06-30"}
        ]}});
        let listed_pages = pages(&answer);
        assert_eq!(listed_pages[0].name, "p-001.json");
        let recent = Some(d("2025-07-01"));
        let read = |p: &Page, earliest: Option<&str>| PageRead {
            page: p.clone(),
            read: Some(earliest.map(d)),
        };
        let unread = |p: &Page| PageRead {
            page: p.clone(),
            read: None,
        };
        assert_eq!(
            coverage(
                recent,
                &[
                    read(&listed_pages[0], Some("2023-01-05")),
                    unread(&listed_pages[1])
                ],
                false,
                None
            ),
            Coverage {
                covered_from: Some(d("2023-01-01")),
                history_complete: false
            }
        );
        assert_eq!(
            coverage(
                recent,
                &[read(&listed_pages[0], None), read(&listed_pages[1], None)],
                false,
                None
            ),
            Coverage {
                covered_from: Some(d("2019-01-01")),
                history_complete: true
            }
        );
        assert_eq!(
            coverage(recent, &[], true, None),
            Coverage {
                covered_from: None,
                history_complete: false
            }
        );
        assert_eq!(
            coverage(None, &[], false, None),
            Coverage {
                covered_from: None,
                history_complete: true
            },
            "no filing at all"
        );
        // The previous read (covering 2023-01-01.., read on 2026-10-10) joins this read, whose
        // recent block reaches back to 2025-07-01.
        let held = Coverage {
            covered_from: Some(d("2023-01-01")),
            history_complete: false,
        };
        let joined = coverage(
            recent,
            &[unread(&listed_pages[0])],
            false,
            Some((held, d("2026-10-10"))),
        );
        assert_eq!(joined.covered_from, Some(d("2023-01-01")));
        // A previous read older than this read's reach does not join.
        let apart = coverage(
            recent,
            &[unread(&listed_pages[0])],
            false,
            Some((held, d("2025-01-01"))),
        );
        assert_eq!(apart.covered_from, recent);
    }

    /// Pages are read only when the window is not yet held: every page whose span reaches the
    /// floor, newest first; none when the recent block or the joined previous read reaches it.
    #[test]
    fn pages_are_read_down_to_the_floor_once() {
        let listed_pages = vec![
            page("p-001.json", "2023-01-01", "2025-06-30"),
            page("p-002.json", "2019-01-01", "2022-12-31"),
        ];
        let recent = Some(d("2025-07-01"));
        let floor = d("2024-10-18");
        let needed = pages_needed(&listed_pages, recent, None, floor);
        assert_eq!(
            needed.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["p-001.json"]
        );
        let held = Coverage {
            covered_from: Some(d("2023-01-01")),
            history_complete: false,
        };
        assert!(
            pages_needed(&listed_pages, recent, Some((held, d("2026-10-17"))), floor).is_empty()
        );
        assert!(pages_needed(&listed_pages, Some(d("2024-01-01")), None, floor).is_empty());
        assert!(pages_needed(&[], recent, None, floor).is_empty());
    }

    fn filing(accession: &str, accepted: i64, seen: i64, items: &str) -> FilingRow {
        FilingRow {
            cik: 65,
            accession: accession.to_owned(),
            form: "8-K".to_owned(),
            filing_date: d("2026-10-13"),
            report_date: None,
            accepted_at_ns: Some(accepted),
            primary_document: None,
            primary_doc_description: None,
            items: Some(items.to_owned()),
            size: None,
            is_xbrl: None,
            is_inline_xbrl: None,
            first_seen_ns: seen,
            last_seen_ns: seen,
            collected_at_ns: seen,
        }
    }

    /// A filing held keeps its first sighting and takes the later listing's stated fields; rows
    /// are ordered by acceptance.
    #[test]
    fn merge_keeps_the_first_sighting() {
        let held = vec![filing("0000000065-26-000002", 20, 100, "8.01")];
        let fresh = vec![
            filing("0000000065-26-000002", 20, 200, "8.01,9.01"),
            filing("0000000065-26-000001", 10, 200, "5.01"),
        ];
        let rows = merge_filings(held, fresh);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].accession, "0000000065-26-000001");
        let kept = &rows[1];
        assert_eq!(kept.items.as_deref(), Some("8.01,9.01"));
        assert_eq!((kept.first_seen_ns, kept.last_seen_ns), (100, 200));
    }

    fn read_row(read_at: i64, covered: Option<&str>, complete: bool) -> FilerRow {
        FilerRow {
            cik: 65,
            read_at_ns: read_at,
            name: None,
            sic: None,
            sic_description: None,
            entity_type: None,
            category: None,
            fiscal_year_end: None,
            state_of_incorporation: None,
            tickers: Vec::new(),
            exchanges: Vec::new(),
            recent_count: 0,
            pages: 0,
            pages_read: 0,
            covered_from: covered.map(d),
            history_complete: complete,
            collected_at_ns: read_at,
        }
    }

    /// A window is countable only from a read by the cutoff that reaches its start and is recent
    /// enough; otherwise it names its cause.
    #[test]
    fn a_window_is_counted_only_when_read() {
        const DAY: i64 = 86_400 * 1_000_000_000;
        let rows = vec![
            read_row(10 * DAY, Some("2025-01-01"), false),
            read_row(20 * DAY, Some("2024-10-01"), false),
        ];
        let from = d("2024-10-18");
        assert_eq!(
            window_read(&rows, 65, from, 5 * DAY, MAX_READ_LAG_NS).cause(),
            Some(CAUSE_NOT_READ)
        );
        assert_eq!(
            window_read(&rows, 65, from, 12 * DAY, MAX_READ_LAG_NS),
            WindowRead::Short {
                covered_from: Some(d("2025-01-01"))
            }
        );
        assert_eq!(
            window_read(&rows, 65, from, 21 * DAY, MAX_READ_LAG_NS),
            WindowRead::Read {
                read_at_ns: 20 * DAY
            }
        );
        assert_eq!(
            window_read(&rows, 65, from, 40 * DAY, MAX_READ_LAG_NS).cause(),
            Some(CAUSE_READ_STALE)
        );
        let whole = vec![read_row(20 * DAY, Some("2026-01-01"), true)];
        assert!(
            window_read(&whole, 65, from, 21 * DAY, MAX_READ_LAG_NS)
                .cause()
                .is_none()
        );
        assert_eq!(
            window_read(&rows, 66, from, 21 * DAY, MAX_READ_LAG_NS),
            WindowRead::NotRead
        );
    }

    struct TempDir(std::path::PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A bucket commits both datasets and reads them back; a second listing merges in; a row of
    /// another bucket is refused.
    #[test]
    fn a_bucket_commits_and_reads_back() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let tmp = TempDir(
            std::env::temp_dir().join(format!("sa-sec-filings-{}-{nanos}", std::process::id())),
        );
        std::fs::create_dir_all(&tmp.0).expect("temp dir");
        let bucket = bucket_of(65);
        let mut reader = read_row(300, Some("2024-01-01"), false);
        reader.sic = Some("6770".to_owned());
        reader.tickers = vec!["ABC".to_owned()];
        let (filed, read) = commit(
            &tmp.0,
            bucket,
            vec![filing("0000000065-26-000002", 20, 100, "5.01")],
            vec![reader.clone()],
            1,
        )
        .expect("commit");
        assert!(filed.is_some_and(|r| r.written) && read.is_some_and(|r| r.written));
        commit(
            &tmp.0,
            bucket,
            vec![
                filing("0000000065-26-000002", 20, 200, "5.01"),
                filing("0000000065-26-000003", 30, 200, "3.02"),
            ],
            Vec::new(),
            2,
        )
        .expect("second commit");
        let back = read_filings(&tmp.0, bucket).expect("read");
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].first_seen_ns, back[0].last_seen_ns), (100, 200));
        assert_eq!(read_filers(&tmp.0, bucket).expect("read"), [reader.clone()]);
        assert_eq!(latest_reads(&tmp.0).expect("latest")[&65], reader);
        let mut stray = filing("0000000066-26-000001", 1, 1, "");
        stray.cik = 66;
        assert!(commit(&tmp.0, bucket, vec![stray], Vec::new(), 3).is_err());
    }
}
