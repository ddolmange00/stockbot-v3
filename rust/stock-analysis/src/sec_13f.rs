//! SEC Form 13F holdings — `sec_13f_filings.v1` and `sec_13f_holdings.v1` (lead 6e 2026-10-15; they
//! replace the manual SQLite index `data/observe/sec_13f`, last built 2026-08-13 from two filing
//! windows and frozen since): the rows, their contract batches and partitions, the commits the
//! producer (`stock-filings sec-13f`) makes, and the reader the company analysis's
//! `institutional_ownership` section is built from ([`ownership`], the rules of the Python
//! `build_institutional_ownership`).
//!
//! * One SEC data set = one filing window (`01mar2026-31may2026_form13f.zip` →
//!   `2026-03-01_2026-05-31`). Its reports ([`FilingRow`]) are one partition; its share positions
//!   ([`HoldingRow`], one per report × CUSIP) are [`BUCKETS`] partitions by CUSIP ([`bucket_of`]),
//!   ordered by CUSIP — a reader of one security decodes one row group of one bucket per window.
//! * The producer commits the holdings buckets first and the filings partition last; the filings
//!   partition's lineage names the release (`sec_13f:<window>:<zip sha 16>`) and the buckets that
//!   hold rows (`sec_13f_buckets:<mask>`). A window is read only through its filings partition, and
//!   a bucket whose rows carry another release is refused (a re-release half written is never
//!   mixed with the old one).
//! * PIT: the bulk data states a filing date, no acceptance time — a report is usable from 00:00
//!   UTC of the next day (`available_at_ns`), so a same-day amendment never reaches an intraday
//!   cutoff.
//! * Snapshot ([`build`]): as of a cutoff, each manager's state per report period — the reports
//!   replayed in (period, filing date, accession) order, a `13F-HR/A` of type `NEW HOLDINGS`
//!   adding to the manager's state, any other report (an original, a `RESTATEMENT`) replacing it;
//!   a manager who filed but does not hold the security has a zero state. A period counts once
//!   [`ELIGIBLE_AFTER_DAYS`] have passed since its end **and** the lake's windows cover every day
//!   of its filing deadline (period end + 1 … + [`FILING_DEADLINE_DAYS`]) — a period known only
//!   from the late filings and amendments a later window carries is not a quarter's holdings (the
//!   Python index read whatever two zips it was given; such a period could become the "previous"
//!   quarter). The latest two counted periods are compared over the managers who filed both. A
//!   period that would have been one of those two had its deadline been covered is **withheld**
//!   and named (`withheld_periods`, on the snapshot and on the answer) — the document and the
//!   report state why a quarter is missing instead of leaving it blank.
//! * Ties: the top holders keep the replay's first-seen order (Python's stable sort); the
//!   increases and decreases are taken over the comparable managers in CIK order (Python iterated
//!   a set).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use arrow::array::{Date32Array, Int32Array, Int64Array, RecordBatch, StringArray};
use chrono::NaiveDate;
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_lake::analysis_schema::{
    SEC_13F_FILINGS_DATASET, SEC_13F_FILINGS_V1, SEC_13F_HOLDINGS_DATASET, SEC_13F_HOLDINGS_V1,
    sec_13f_filings_schema_v1, sec_13f_holdings_schema_v1,
};
use stock_lake::layout;
use stock_lake::reader::{
    StringEq, Verify, read_manifest_at, read_partition, read_partition_where,
};
use stock_lake::retire::is_retired;

use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::nport::DecimalSum;
use crate::py_compat::py_strip;
use crate::table::{Cell, Table, column, opt_str};
use crate::time::{date_label, date32};

/// `source_id` of every filing row; the release revisions' prefix.
pub const SOURCE_ID: &str = "sec_13f";
/// CUSIP buckets a window's holdings are partitioned into.
pub const BUCKETS: u32 = 32;
/// The lineage entry naming the buckets a window's holdings occupy (`<prefix><mask, 8 hex>`).
pub const BUCKETS_PREFIX: &str = "sec_13f_buckets:";
/// Days after a period's end its reports are due (Form 13F).
pub const FILING_DEADLINE_DAYS: i32 = 45;
/// Days after a period's end before it counts: the deadline plus a weekend/holiday grace (an
/// early filer must not make every manager not yet filed look absent).
pub const ELIGIBLE_AFTER_DAYS: i32 = 48;
/// Managers listed: the largest holders, increases and decreases.
pub const TOP: usize = 20;
/// The original 13F holdings report and its amendment — the only forms read.
pub const FORMS: [&str; 2] = ["13F-HR", "13F-HR/A"];
/// The amendment type that adds positions to the manager's report instead of restating it.
pub const NEW_HOLDINGS: &str = "NEW HOLDINGS";
/// The snapshot's quality note (the Python builder's, verbatim).
pub const QUALITY_NOTE: &str = concat!(
    "SEC Form 13F as-filed quarterly holdings; amendments replayed. ",
    "Quarter-over-quarter changes use only managers that filed both report periods. ",
    "Bulk filing-date PIT is conservative: same-day filings become usable next UTC day. ",
    "Reported value can contain filer errors and is not a trade-flow measure."
);

const DAY_NS: i64 = 86_400 * 1_000_000_000;

// ── windows, partitions, keys ───────────────────────────────────────────────────────────────

/// A data set's filing window (`Date32` days, both ends included).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Window {
    /// First filing day.
    pub start: i32,
    /// Last filing day.
    pub end: i32,
}

impl Window {
    /// `YYYY-MM-DD_YYYY-MM-DD`.
    pub fn label(&self) -> String {
        format!("{}_{}", date_label(self.start), date_label(self.end))
    }

    /// The window of a [`Window::label`].
    pub fn parse(label: &str) -> Option<Window> {
        let (a, b) = label.split_once('_')?;
        let day = |text: &str| NaiveDate::parse_from_str(text, "%Y-%m-%d").ok().map(date32);
        let (start, end) = (day(a)?, day(b)?);
        (start <= end).then_some(Window { start, end })
    }

    /// The window an SEC data set's file name states (`01mar2026-31may2026_form13f.zip`, any
    /// case), else `None`.
    pub fn of_file_name(name: &str) -> Option<Window> {
        let lower = name.to_ascii_lowercase();
        let stem = lower.strip_suffix("_form13f.zip")?;
        let (a, b) = stem.split_once('-')?;
        let day = |text: &str| {
            let bytes = text.as_bytes();
            let shaped = bytes.len() == 9
                && bytes[..2].iter().all(u8::is_ascii_digit)
                && bytes[2..5].iter().all(u8::is_ascii_lowercase)
                && bytes[5..].iter().all(u8::is_ascii_digit);
            if !shaped {
                return None;
            }
            NaiveDate::parse_from_str(text, "%d%b%Y").ok().map(date32)
        };
        let (start, end) = (day(a)?, day(b)?);
        (start <= end).then_some(Window { start, end })
    }

    /// Whether `day` is a filing day of the window.
    pub fn contains(&self, day: i32) -> bool {
        self.start <= day && day <= self.end
    }
}

/// The filings partition of `window`: `market=US/window=<label>`.
pub fn filings_partition(window: Window) -> String {
    format!("market=US/window={}", window.label())
}

/// The holdings partition of `window`'s `bucket`: `market=US/window=<label>/bucket=<NN>`.
pub fn holdings_partition(window: Window, bucket: u32) -> String {
    format!("market=US/window={}/bucket={bucket:02}", window.label())
}

/// Bucket of a CUSIP: FNV-1a (32 bit) of its upper-case bytes, modulo [`BUCKETS`].
pub fn bucket_of(cusip: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in cusip.bytes() {
        hash ^= u32::from(byte.to_ascii_uppercase());
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash % BUCKETS
}

/// `sec_13f:<window>:<zip sha256, first 16>` — a window's release.
pub fn release_revision(window: Window, zip_sha256_hex: &str) -> String {
    let short: String = zip_sha256_hex.chars().take(16).collect();
    format!("{SOURCE_ID}:{}:{short}", window.label())
}

/// The lineage entry of the buckets that hold rows.
pub fn buckets_marker(buckets: &BTreeSet<u32>) -> String {
    let mask = buckets
        .iter()
        .filter(|b| **b < BUCKETS)
        .fold(0_u32, |mask, b| mask | (1 << b));
    format!("{BUCKETS_PREFIX}{mask:08x}")
}

fn buckets_of_marker(entry: &str) -> Option<u32> {
    u32::from_str_radix(entry.strip_prefix(BUCKETS_PREFIX)?, 16).ok()
}

/// 00:00 UTC of the day after `filing_date` (`Date32`), in ns.
pub fn available_at_ns(filing_date: i32) -> i64 {
    (i64::from(filing_date) + 1) * DAY_NS
}

/// The UTC day (`Date32`) of an instant.
pub fn utc_day(ns: i64) -> i32 {
    i32::try_from(ns.div_euclid(DAY_NS)).unwrap_or(if ns < 0 { i32::MIN } else { i32::MAX })
}

/// A CUSIP as the index keys it (Python `_canonical_cusip`): stripped, upper-cased, exactly nine
/// ASCII letters or digits — else `None`.
pub fn canonical_cusip(text: &str) -> Option<String> {
    let cusip = py_strip(text).to_uppercase();
    (cusip.len() == 9
        && cusip
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()))
    .then_some(cusip)
}

// ── rows ────────────────────────────────────────────────────────────────────────────────────

/// One holdings report (`sec_13f_filings.v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FilingRow {
    /// The accession number.
    pub accession: String,
    /// The filing manager's CIK (positive).
    pub manager_cik: i64,
    /// The cover page's manager name, `CIK <n>` when blank.
    pub manager_name: String,
    /// `13F-HR` · `13F-HR/A`.
    pub form_type: String,
    /// The cover page's amendment type, upper-cased (`RESTATEMENT`, `NEW HOLDINGS`).
    pub amendment_type: Option<String>,
    /// `Date32` of the period of report.
    pub report_period: i32,
    /// `Date32` of the filing date.
    pub filing_date: i32,
}

/// One report's position in one security (`sec_13f_holdings.v1`): its share lines summed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldingRow {
    /// The security's CUSIP ([`canonical_cusip`]).
    pub cusip: String,
    /// The report's accession number.
    pub accession: String,
    /// `NAMEOFISSUER` of the first line.
    pub issuer_name: Option<String>,
    /// `TITLEOFCLASS` of the first line.
    pub title_class: Option<String>,
    /// Shares, exact.
    pub shares: (i64, u8),
    /// Value in US dollars as filed, exact.
    pub value: (i64, u8),
    /// The lines summed.
    pub lines: i64,
}

/// The filings of a window as one batch (ordered by accession).
///
/// # Errors
///
/// A row the contract refuses (an unknown form, a non-positive CIK).
pub fn filings_batch(
    window: Window,
    revision: &str,
    collected_at_ns: i64,
    rows: &[FilingRow],
) -> Result<RecordBatch> {
    let table = Table::new(sec_13f_filings_schema_v1());
    let mut sorted: Vec<&FilingRow> = rows.iter().collect();
    sorted.sort_by(|a, b| a.accession.cmp(&b.accession));
    let label = window.label();
    let mut out = Vec::with_capacity(sorted.len());
    for r in sorted {
        if !FORMS.contains(&r.form_type.as_str()) || r.manager_cik <= 0 {
            return Err(invalid(format!(
                "sec_13f_filings: {} is not a 13F holdings report of a positive CIK ({} · {})",
                r.accession, r.form_type, r.manager_cik
            )));
        }
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str("US".to_string()))?;
        table.set(&mut c, "window", Cell::Str(label.clone()))?;
        table.set(&mut c, "accession", Cell::Str(r.accession.clone()))?;
        table.set(&mut c, "manager_cik", Cell::I64(r.manager_cik))?;
        table.set(&mut c, "manager_name", Cell::Str(r.manager_name.clone()))?;
        table.set(&mut c, "form_type", Cell::Str(r.form_type.clone()))?;
        table.set(
            &mut c,
            "amendment_type",
            Cell::opt_str(r.amendment_type.clone()),
        )?;
        table.set(&mut c, "report_period", Cell::Date(r.report_period))?;
        table.set(&mut c, "filing_date", Cell::Date(r.filing_date))?;
        table.set(
            &mut c,
            "available_at_ns",
            Cell::I64(available_at_ns(r.filing_date)),
        )?;
        table.set(&mut c, "source_id", Cell::Str(SOURCE_ID.to_string()))?;
        table.set(&mut c, "source_revision", Cell::Str(revision.to_string()))?;
        table.set(&mut c, "collected_at_ns", Cell::I64(collected_at_ns))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The filings of a batch.
///
/// # Errors
///
/// A column the contract does not have.
pub fn filing_rows_of(batch: &RecordBatch) -> Result<Vec<FilingRow>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let (accession, name, form, amendment) = (
        text("accession")?,
        text("manager_name")?,
        text("form_type")?,
        text("amendment_type")?,
    );
    let cik = column::<Int64Array>(batch, "manager_cik")?;
    let period = column::<Date32Array>(batch, "report_period")?;
    let filed = column::<Date32Array>(batch, "filing_date")?;
    Ok((0..batch.num_rows())
        .map(|i| FilingRow {
            accession: accession.value(i).to_string(),
            manager_cik: cik.value(i),
            manager_name: name.value(i).to_string(),
            form_type: form.value(i).to_string(),
            amendment_type: opt_str(amendment, i).map(str::to_string),
            report_period: period.value(i),
            filing_date: filed.value(i),
        })
        .collect())
}

/// One bucket's holdings as one batch (ordered by CUSIP, then accession).
///
/// # Errors
///
/// A row the contract refuses.
pub fn holdings_batch(window: Window, revision: &str, rows: &[HoldingRow]) -> Result<RecordBatch> {
    let table = Table::new(sec_13f_holdings_schema_v1());
    let mut sorted: Vec<&HoldingRow> = rows.iter().collect();
    sorted.sort_by(|a, b| (&a.cusip, &a.accession).cmp(&(&b.cusip, &b.accession)));
    let label = window.label();
    let mut out = Vec::with_capacity(sorted.len());
    for r in sorted {
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str("US".to_string()))?;
        table.set(&mut c, "window", Cell::Str(label.clone()))?;
        table.set(&mut c, "cusip", Cell::Str(r.cusip.clone()))?;
        table.set(&mut c, "accession", Cell::Str(r.accession.clone()))?;
        table.set(&mut c, "issuer_name", Cell::opt_str(r.issuer_name.clone()))?;
        table.set(&mut c, "title_class", Cell::opt_str(r.title_class.clone()))?;
        table.set(&mut c, "shares_raw", Cell::I64(r.shares.0))?;
        table.set(&mut c, "shares_scale", Cell::I32(i32::from(r.shares.1)))?;
        table.set(&mut c, "value_raw", Cell::I64(r.value.0))?;
        table.set(&mut c, "value_scale", Cell::I32(i32::from(r.value.1)))?;
        table.set(&mut c, "lines", Cell::I64(r.lines))?;
        table.set(&mut c, "source_revision", Cell::Str(revision.to_string()))?;
        out.push(c);
    }
    table.batch(&out)
}

/// The holdings of a batch, each with the release it was written by.
///
/// # Errors
///
/// A column the contract does not have; a scale outside `u8`.
pub fn holding_rows_of(batch: &RecordBatch) -> Result<Vec<(HoldingRow, String)>> {
    let text = |name: &str| column::<StringArray>(batch, name);
    let (cusip, accession, issuer, title, revision) = (
        text("cusip")?,
        text("accession")?,
        text("issuer_name")?,
        text("title_class")?,
        text("source_revision")?,
    );
    let int = |name: &str| column::<Int64Array>(batch, name);
    let scale = |name: &str| column::<Int32Array>(batch, name);
    let (shares, shares_scale, value, value_scale, lines) = (
        int("shares_raw")?,
        scale("shares_scale")?,
        int("value_raw")?,
        scale("value_scale")?,
        int("lines")?,
    );
    let to_u8 = |s: i32| {
        u8::try_from(s).map_err(|_| invalid(format!("sec_13f_holdings: scale {s} out of range")))
    };
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push((
            HoldingRow {
                cusip: cusip.value(i).to_string(),
                accession: accession.value(i).to_string(),
                issuer_name: opt_str(issuer, i).map(str::to_string),
                title_class: opt_str(title, i).map(str::to_string),
                shares: (shares.value(i), to_u8(shares_scale.value(i))?),
                value: (value.value(i), to_u8(value_scale.value(i))?),
                lines: lines.value(i),
            },
            revision.value(i).to_string(),
        ));
    }
    Ok(out)
}

// ── commits ─────────────────────────────────────────────────────────────────────────────────

/// The lineage of `partition`'s committed generation (`None` = not committed).
///
/// # Errors
///
/// The partition's `CURRENT` or manifest cannot be read.
pub fn lineage(analysis: &Path, dataset: &str, partition: &str) -> Result<Option<Vec<String>>> {
    let dir = layout::partition_dir(analysis, dataset, partition)?;
    let Some(generation) = layout::read_current(&dir)? else {
        return Ok(None);
    };
    let manifest = read_manifest_at(analysis, dataset, partition, generation)?;
    Ok(Some(manifest.source_revisions().to_vec()))
}

/// The release `window`'s filings partition was committed from (`None` = not committed).
///
/// # Errors
///
/// As [`lineage`].
pub fn window_release(analysis: &Path, window: Window) -> Result<Option<String>> {
    Ok(lineage(
        analysis,
        SEC_13F_FILINGS_DATASET,
        &filings_partition(window),
    )?
    .and_then(|entries| {
        entries
            .into_iter()
            .find(|e| e.starts_with(&format!("{SOURCE_ID}:")))
    }))
}

/// Whether `bucket` of `window` already holds `revision`'s rows (a resumed run skips it).
///
/// # Errors
///
/// As [`lineage`].
pub fn bucket_holds(analysis: &Path, window: Window, bucket: u32, revision: &str) -> Result<bool> {
    Ok(lineage(
        analysis,
        SEC_13F_HOLDINGS_DATASET,
        &holdings_partition(window, bucket),
    )?
    .is_some_and(|entries| entries.iter().any(|e| e == revision)))
}

/// Commits one bucket of `window`'s holdings (replacing the partition; the same content writes
/// nothing).
///
/// # Errors
///
/// No row, or a row of another bucket; a row the contract refuses; the lake refused the commit.
pub fn commit_holdings(
    analysis: &Path,
    window: Window,
    bucket: u32,
    revision: &str,
    rows: &[HoldingRow],
) -> Result<CommitReport> {
    if rows.is_empty() {
        return Err(invalid(format!(
            "sec_13f_holdings: bucket {bucket:02} of {} has no row to commit",
            window.label()
        )));
    }
    if let Some(other) = rows.iter().find(|r| bucket_of(&r.cusip) != bucket) {
        return Err(invalid(format!(
            "sec_13f_holdings: CUSIP {} is not of bucket {bucket:02}",
            other.cusip
        )));
    }
    commit_one(
        analysis,
        SEC_13F_HOLDINGS_DATASET,
        SEC_13F_HOLDINGS_V1,
        &holdings_partition(window, bucket),
        holdings_batch(window, revision, rows)?,
        &["cusip", "accession"],
        &[revision.to_string()],
    )
}

/// Commits `window`'s filings — last, after every bucket in `buckets` holds `revision`'s rows.
///
/// # Errors
///
/// No row; a row the contract refuses; the lake refused the commit.
pub fn commit_filings(
    analysis: &Path,
    window: Window,
    revision: &str,
    collected_at_ns: i64,
    buckets: &BTreeSet<u32>,
    rows: &[FilingRow],
) -> Result<CommitReport> {
    if rows.is_empty() {
        return Err(invalid(format!(
            "sec_13f_filings: {} has no report to commit",
            window.label()
        )));
    }
    commit_one(
        analysis,
        SEC_13F_FILINGS_DATASET,
        SEC_13F_FILINGS_V1,
        &filings_partition(window),
        filings_batch(window, revision, collected_at_ns, rows)?,
        &["accession"],
        &[revision.to_string(), buckets_marker(buckets)],
    )
}

// ── reading ─────────────────────────────────────────────────────────────────────────────────

/// The windows whose filings partition is committed, oldest first (a retired one skipped).
///
/// # Errors
///
/// The dataset's directory cannot be listed.
pub fn windows(analysis: &Path) -> Result<Vec<Window>> {
    let dir = analysis.join(SEC_13F_FILINGS_DATASET).join("market=US");
    let mut out = Vec::new();
    for (name, is_dir) in layout::list_dir(&dir)? {
        let Some(window) = name.strip_prefix("window=").and_then(Window::parse) else {
            continue;
        };
        let path = dir.join(&name);
        if !is_dir || is_retired(&path) || layout::read_current(&path)?.is_none() {
            continue;
        }
        out.push(window);
    }
    out.sort();
    Ok(out)
}

/// One window as a reader of one security sees it.
#[derive(Clone, Debug, Default)]
pub struct WindowRead {
    /// The window's release.
    pub revision: String,
    /// Every report of the window.
    pub filings: Vec<FilingRow>,
    /// The security's positions in the window.
    pub holdings: Vec<HoldingRow>,
}

/// `window`'s reports and `cusip`'s positions in it.
///
/// # Errors
///
/// A partition that cannot be read or did not verify; a filings lineage without its release or
/// buckets; a bucket the lineage names that is not committed, or whose rows carry another release.
pub fn read_window(analysis: &Path, window: Window, cusip: &str) -> Result<WindowRead> {
    let partition = filings_partition(window);
    let outcome = read_partition(
        analysis,
        SEC_13F_FILINGS_DATASET,
        &partition,
        Verify::Sha256,
    )?;
    if let Some(q) = outcome.quarantined.first() {
        return Err(invalid(format!(
            "{SEC_13F_FILINGS_DATASET}/{partition}: {} did not verify ({})",
            q.path, q.reason
        )));
    }
    let manifest = read_manifest_at(
        analysis,
        SEC_13F_FILINGS_DATASET,
        &partition,
        outcome.generation,
    )?;
    let entries = manifest.source_revisions();
    let revision = entries
        .iter()
        .find(|e| e.starts_with(&format!("{SOURCE_ID}:")))
        .cloned()
        .ok_or_else(|| invalid(format!("{partition}: the lineage names no 13F release")))?;
    let mask = entries
        .iter()
        .find_map(|e| buckets_of_marker(e))
        .ok_or_else(|| {
            invalid(format!(
                "{partition}: the lineage names no holdings buckets"
            ))
        })?;
    let mut filings = Vec::new();
    for batch in &outcome.batches {
        filings.extend(filing_rows_of(batch)?);
    }
    let bucket = bucket_of(cusip);
    let mut holdings = Vec::new();
    if mask & (1 << bucket) != 0 {
        let held = holdings_partition(window, bucket);
        let read = read_partition_where(
            analysis,
            SEC_13F_HOLDINGS_DATASET,
            &held,
            Verify::Sha256,
            StringEq {
                column: "cusip",
                value: cusip,
            },
        )?;
        if let Some(q) = read.quarantined.first() {
            return Err(invalid(format!(
                "{SEC_13F_HOLDINGS_DATASET}/{held}: {} did not verify ({})",
                q.path, q.reason
            )));
        }
        for batch in &read.batches {
            for (row, of) in holding_rows_of(batch)? {
                if of != revision {
                    return Err(invalid(format!(
                        "{held}: rows of release {of} beside the window's {revision} — the window \
                         is being rewritten"
                    )));
                }
                holdings.push(row);
            }
        }
    }
    Ok(WindowRead {
        revision,
        filings,
        holdings,
    })
}

/// A window and the release read from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WindowRelease {
    /// [`Window::label`].
    pub window: String,
    /// Its release.
    pub revision: String,
}

/// One manager's position in the report period (`InstitutionalManagerHolding`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ManagerHolding {
    /// The manager's CIK.
    pub manager_cik: i64,
    /// Its name as its latest report of the period states it.
    pub manager_name: String,
    /// Shares reported.
    pub reported_shares: f64,
    /// Value reported (US dollars as filed).
    pub reported_value_usd: Option<f64>,
}

/// One comparable manager's change between the two periods (`InstitutionalManagerChange`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ManagerChange {
    /// The manager's CIK.
    pub manager_cik: i64,
    /// Its name.
    pub manager_name: String,
    /// Shares in the report period.
    pub current_shares: f64,
    /// Shares in the previous period.
    pub previous_shares: f64,
    /// `current_shares - previous_shares`.
    pub shares_change: f64,
    /// Against the previous shares, in percent; `None` for a new position.
    pub shares_change_pct: Option<f64>,
    /// `NEW` · `EXITED` · `INCREASED` · `REDUCED`.
    pub status: &'static str,
}

/// The security's reported institutional ownership (`InstitutionalOwnershipSnapshot.to_dict()`,
/// field for field).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snapshot {
    /// The latest counted period (`YYYY-MM-DD`).
    pub report_period: String,
    /// 00:00 UTC of the day after its latest report.
    pub published_through: String,
    /// The security.
    pub cusip: String,
    /// The windows read.
    pub source_revision: String,
    /// Managers holding it.
    pub manager_count: usize,
    /// Their shares.
    pub reported_shares: f64,
    /// Their value.
    pub reported_value_usd: Option<f64>,
    /// The [`TOP`] largest, shares first.
    pub top_managers: Vec<ManagerHolding>,
    /// [`QUALITY_NOTE`].
    pub quality_note: Option<String>,
    /// `QUARTERLY`.
    pub cadence: &'static str,
    /// The counted period before it.
    pub previous_report_period: Option<String>,
    /// 00:00 UTC of the day after that period's latest report.
    pub previous_published_through: Option<String>,
    /// Managers holding it then.
    pub previous_manager_count: Option<usize>,
    /// Managers that filed both periods.
    pub comparison_manager_count: Option<usize>,
    /// Those against every manager that filed the previous period, in percent.
    pub comparison_coverage_pct: Option<f64>,
    /// Their shares now.
    pub comparable_current_shares: Option<f64>,
    /// Their shares then.
    pub comparable_previous_shares: Option<f64>,
    /// The difference.
    pub comparable_shares_change: Option<f64>,
    /// Against then, in percent.
    pub comparable_shares_change_pct: Option<f64>,
    /// The [`TOP`] largest increases, largest first.
    pub top_increases: Vec<ManagerChange>,
    /// The [`TOP`] largest decreases, largest first.
    pub top_decreases: Vec<ManagerChange>,
    /// Periods that would be the report or the previous period had the windows read covered their
    /// filing deadline — not counted (`YYYY-MM-DD`, oldest first).
    pub withheld_periods: Vec<String>,
}

/// What the reader answers for one security ([`ownership`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ownership {
    /// The snapshot; `None` when no report a counted period holds names the security.
    pub snapshot: Option<Snapshot>,
    /// The windows read (filed before the cutoff), oldest first.
    pub windows: Vec<WindowRelease>,
    /// The withheld periods ([`Snapshot::withheld_periods`]) — stated also when no period is
    /// counted and there is no snapshot.
    pub withheld_periods: Vec<String>,
}

/// `cusip`'s reported institutional ownership as of `cutoff_ns`, from every window of the analysis
/// lake `analysis` that starts before the cutoff's UTC day.
///
/// # Errors
///
/// A CUSIP that is not nine letters or digits (`invalid`); a window that cannot be read
/// ([`read_window`]); an accession two windows both hold.
pub fn ownership(analysis: &Path, cusip: &str, cutoff_ns: i64) -> Result<Ownership> {
    let target = canonical_cusip(cusip).ok_or_else(|| {
        invalid(format!(
            "CUSIP must be exactly 9 alphanumeric characters, got {cusip:?}"
        ))
    })?;
    let cutoff_day = utc_day(cutoff_ns);
    let mut filings = Vec::new();
    let mut holdings = Vec::new();
    let mut read = Vec::new();
    let mut seen: HashMap<String, Window> = HashMap::new();
    for window in windows(analysis)? {
        if window.start >= cutoff_day {
            continue;
        }
        let one = read_window(analysis, window, &target)?;
        for filing in &one.filings {
            if let Some(first) = seen.insert(filing.accession.clone(), window) {
                return Err(invalid(format!(
                    "sec_13f: accession {} is in windows {} and {}",
                    filing.accession,
                    first.label(),
                    window.label()
                )));
            }
        }
        filings.extend(one.filings);
        holdings.extend(one.holdings);
        read.push((window, one.revision));
    }
    let source_revision = {
        let joined = read
            .iter()
            .map(|(_, revision)| revision.as_str())
            .collect::<Vec<_>>()
            .join("|");
        let digest = hex::encode(Sha256::digest(joined.as_bytes()));
        format!("{SOURCE_ID}:{}", &digest[..24])
    };
    let covered = |period: i32| {
        (period + 1..=period + FILING_DEADLINE_DAYS)
            .all(|day| read.iter().any(|(window, _)| window.contains(day)))
    };
    let (snapshot, withheld) = build(
        &filings,
        &holdings,
        &target,
        cutoff_ns,
        &covered,
        &source_revision,
    )?;
    Ok(Ownership {
        snapshot,
        windows: read
            .into_iter()
            .map(|(window, revision)| WindowRelease {
                window: window.label(),
                revision,
            })
            .collect(),
        withheld_periods: withheld.into_iter().map(date_label).collect(),
    })
}

#[derive(Clone, Debug)]
struct ManagerState {
    name: String,
    shares: DecimalSum,
    value: DecimalSum,
}

#[derive(Debug)]
struct PeriodState {
    /// CIKs in first-seen order (Python's dict order).
    order: Vec<i64>,
    by_cik: HashMap<i64, ManagerState>,
    last_filed: i32,
}

impl Default for PeriodState {
    fn default() -> Self {
        PeriodState {
            order: Vec::new(),
            by_cik: HashMap::new(),
            last_filed: i32::MIN,
        }
    }
}

fn amount(sum: &DecimalSum) -> Result<f64> {
    if sum.count == 0 {
        return Ok(0.0);
    }
    let (raw, scale) = sum
        .exact()
        .or_else(|| sum.rounded(6))
        .ok_or_else(|| invalid("sec_13f: a manager's summed position leaves the i64 range"))?;
    Ok(if scale == 0 {
        raw as f64
    } else {
        raw as f64 / 10_f64.powi(i32::from(scale))
    })
}

fn published(last_filed: i32) -> String {
    format!("{}T00:00:00+00:00", date_label(last_filed + 1))
}

/// The snapshot of `cusip` as of `cutoff_ns` from a lake's `filings` (every report of the windows
/// read) and the security's `holdings` — the Python `build_institutional_ownership` over the
/// index's `filing_date <= cutoff day` rows (module doc). `covered` says whether the windows read
/// cover a period's filing deadline. Returns the snapshot (`None` where the Python returned
/// `None`: no position filed by the cutoff day, no report before it, no counted period) and the
/// withheld periods: of the two latest periods past the eligibility delay, those `covered` refuses
/// (an older uncovered period — the late filings an early window carries — is not named).
///
/// # Errors
///
/// A manager's summed position outside the exact range.
pub fn build(
    filings: &[FilingRow],
    holdings: &[HoldingRow],
    cusip: &str,
    cutoff_ns: i64,
    covered: &dyn Fn(i32) -> bool,
    source_revision: &str,
) -> Result<(Option<Snapshot>, Vec<i32>)> {
    let cutoff_day = utc_day(cutoff_ns);
    let filed: HashMap<&str, i32> = filings
        .iter()
        .map(|f| (f.accession.as_str(), f.filing_date))
        .collect();
    // The index's join: a position counts when its report was filed by the cutoff day.
    let mut positions: HashMap<&str, (DecimalSum, DecimalSum)> = HashMap::new();
    for h in holdings {
        if h.cusip != cusip
            || !filed
                .get(h.accession.as_str())
                .is_some_and(|d| *d <= cutoff_day)
        {
            continue;
        }
        let entry = positions.entry(h.accession.as_str()).or_default();
        entry.0.add_exact(h.shares, 1);
        entry.1.add_exact(h.value, 1);
    }
    if positions.is_empty() {
        return Ok((None, Vec::new()));
    }
    let mut reports: Vec<&FilingRow> = filings
        .iter()
        .filter(|f| f.filing_date < cutoff_day && FORMS.contains(&f.form_type.as_str()))
        .collect();
    if reports.is_empty() {
        return Ok((None, Vec::new()));
    }
    reports.sort_by(|a, b| {
        (a.report_period, a.filing_date, &a.accession).cmp(&(
            b.report_period,
            b.filing_date,
            &b.accession,
        ))
    });
    let mut states: BTreeMap<i32, PeriodState> = BTreeMap::new();
    for r in reports {
        let (shares, value) = positions
            .get(r.accession.as_str())
            .copied()
            .unwrap_or_default();
        let state = states.entry(r.report_period).or_default();
        state.last_filed = state.last_filed.max(r.filing_date);
        let adds = r.form_type == "13F-HR/A" && r.amendment_type.as_deref() == Some(NEW_HOLDINGS);
        let next = match (adds, state.by_cik.get(&r.manager_cik)) {
            (true, Some(old)) => {
                let (mut s, mut v) = (old.shares, old.value);
                s.add_sum(&shares);
                v.add_sum(&value);
                ManagerState {
                    name: r.manager_name.clone(),
                    shares: s,
                    value: v,
                }
            }
            _ => ManagerState {
                name: r.manager_name.clone(),
                shares,
                value,
            },
        };
        if !state.by_cik.contains_key(&r.manager_cik) {
            state.order.push(r.manager_cik);
        }
        state.by_cik.insert(r.manager_cik, next);
    }
    let eligible: Vec<i32> = states
        .keys()
        .copied()
        .filter(|period| cutoff_day >= period + ELIGIBLE_AFTER_DAYS)
        .collect();
    let counted: Vec<i32> = eligible.iter().copied().filter(|p| covered(*p)).collect();
    let withheld: Vec<i32> = eligible
        .iter()
        .rev()
        .take(2)
        .rev()
        .copied()
        .filter(|p| !covered(*p))
        .collect();
    let Some(&report_period) = counted.last() else {
        return Ok((None, withheld));
    };
    let previous_period = counted.len().checked_sub(2).map(|i| counted[i]);
    let current = &states[&report_period];
    let mut managers = Vec::new();
    for cik in &current.order {
        let state = &current.by_cik[cik];
        let shares = amount(&state.shares)?;
        if shares > 0.0 {
            managers.push(ManagerHolding {
                manager_cik: *cik,
                manager_name: state.name.clone(),
                reported_shares: shares,
                reported_value_usd: Some(amount(&state.value)?),
            });
        }
    }
    // Stable: equal shares keep the replay's first-seen order (Python's reverse sort is stable).
    managers.sort_by(|a, b| {
        b.reported_shares
            .partial_cmp(&a.reported_shares)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let empty = PeriodState::default();
    let previous = previous_period.map_or(&empty, |p| &states[&p]);
    let mut previous_holders = 0_usize;
    for state in previous.by_cik.values() {
        if amount(&state.shares)? > 0.0 {
            previous_holders += 1;
        }
    }
    let comparable: BTreeSet<i64> = current
        .by_cik
        .keys()
        .filter(|cik| previous.by_cik.contains_key(*cik))
        .copied()
        .collect();
    let mut changes = Vec::new();
    let (mut comparable_current, mut comparable_previous) = (0.0_f64, 0.0_f64);
    for cik in &comparable {
        let (now, then) = (&current.by_cik[cik], &previous.by_cik[cik]);
        let (current_shares, previous_shares) = (amount(&now.shares)?, amount(&then.shares)?);
        comparable_current += current_shares;
        comparable_previous += previous_shares;
        let change = current_shares - previous_shares;
        if change.abs() <= 1e-9 {
            continue;
        }
        let status = if previous_shares == 0.0 && current_shares > 0.0 {
            "NEW"
        } else if previous_shares > 0.0 && current_shares == 0.0 {
            "EXITED"
        } else if change > 0.0 {
            "INCREASED"
        } else {
            "REDUCED"
        };
        changes.push(ManagerChange {
            manager_cik: *cik,
            manager_name: if now.name.is_empty() {
                then.name.clone()
            } else {
                now.name.clone()
            },
            current_shares,
            previous_shares,
            shares_change: change,
            shares_change_pct: (previous_shares > 0.0).then(|| change / previous_shares * 100.0),
            status,
        });
    }
    let mut increases: Vec<ManagerChange> = changes
        .iter()
        .filter(|c| c.shares_change > 0.0)
        .cloned()
        .collect();
    increases.sort_by(|a, b| {
        b.shares_change
            .partial_cmp(&a.shares_change)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    increases.truncate(TOP);
    let mut decreases: Vec<ManagerChange> = changes
        .into_iter()
        .filter(|c| c.shares_change < 0.0)
        .collect();
    decreases.sort_by(|a, b| {
        a.shares_change
            .partial_cmp(&b.shares_change)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    decreases.truncate(TOP);
    let has_previous = previous_period.is_some();
    let comparable_change = comparable_current - comparable_previous;
    let reported_shares: f64 = managers.iter().map(|m| m.reported_shares).sum();
    let reported_value: f64 = managers
        .iter()
        .map(|m| m.reported_value_usd.unwrap_or(0.0))
        .sum();
    let manager_count = managers.len();
    managers.truncate(TOP);
    Ok((
        Some(Snapshot {
            report_period: date_label(report_period),
            published_through: published(current.last_filed),
            cusip: cusip.to_string(),
            source_revision: source_revision.to_string(),
            manager_count,
            reported_shares,
            reported_value_usd: Some(reported_value),
            top_managers: managers,
            quality_note: Some(QUALITY_NOTE.to_string()),
            cadence: "QUARTERLY",
            previous_report_period: previous_period.map(date_label),
            previous_published_through: previous_period.map(|p| published(states[&p].last_filed)),
            previous_manager_count: has_previous.then_some(previous_holders),
            comparison_manager_count: has_previous.then_some(comparable.len()),
            comparison_coverage_pct: (!previous.by_cik.is_empty())
                .then(|| comparable.len() as f64 / previous.by_cik.len() as f64 * 100.0),
            comparable_current_shares: has_previous.then_some(comparable_current),
            comparable_previous_shares: has_previous.then_some(comparable_previous),
            comparable_shares_change: has_previous.then_some(comparable_change),
            comparable_shares_change_pct: (has_previous && comparable_previous > 0.0)
                .then(|| comparable_change / comparable_previous * 100.0),
            top_increases: increases,
            top_decreases: decreases,
            withheld_periods: withheld.iter().copied().map(date_label).collect(),
        }),
        withheld,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> i32 {
        crate::time::parse_date(text).expect("date")
    }

    fn filing(acc: &str, cik: i64, period: &str, filed: &str, form: &str, kind: &str) -> FilingRow {
        FilingRow {
            accession: acc.to_string(),
            manager_cik: cik,
            manager_name: format!("Manager {cik}"),
            form_type: form.to_string(),
            amendment_type: (!kind.is_empty()).then(|| kind.to_string()),
            report_period: day(period),
            filing_date: day(filed),
        }
    }

    fn holding(acc: &str, shares: i64) -> HoldingRow {
        HoldingRow {
            cusip: "037833100".to_string(),
            accession: acc.to_string(),
            issuer_name: Some("APPLE INC".to_string()),
            title_class: None,
            shares: (shares, 0),
            value: (shares * 200, 0),
            lines: 1,
        }
    }

    fn cutoff(iso: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(iso)
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns")
    }

    #[test]
    fn windows_parse_from_the_sec_file_name_and_their_label() {
        let window = Window::of_file_name("01MAR2026-31may2026_form13f.zip").expect("window");
        assert_eq!(window.label(), "2026-03-01_2026-05-31");
        assert_eq!(Window::parse(&window.label()), Some(window));
        assert_eq!(Window::of_file_name("2023q4_form13f.zip"), None);
        assert_eq!(
            Window::of_file_name("01jun2026-31aug2026_form13f.csv"),
            None
        );
        assert_eq!(
            filings_partition(window),
            "market=US/window=2026-03-01_2026-05-31"
        );
        assert_eq!(
            release_revision(window, "05f4da8f526cd471a387af45661a8cb3"),
            "sec_13f:2026-03-01_2026-05-31:05f4da8f526cd471"
        );
        assert_eq!(
            available_at_ns(day("2026-05-15")),
            cutoff("2026-05-16T00:00:00Z")
        );
    }

    #[test]
    fn bucket_markers_round_trip() {
        let buckets: BTreeSet<u32> = [0, 5, 31].into_iter().collect();
        let marker = buckets_marker(&buckets);
        assert_eq!(marker, "sec_13f_buckets:80000021");
        assert_eq!(buckets_of_marker(&marker), Some(0x8000_0021));
        assert!(bucket_of("037833100") < BUCKETS);
        assert_eq!(
            bucket_of("037833100"),
            bucket_of("037833100".to_lowercase().as_str())
        );
    }

    #[test]
    fn canonical_cusips_are_nine_letters_or_digits() {
        assert_eq!(canonical_cusip(" 037833100 ").as_deref(), Some("037833100"));
        assert_eq!(canonical_cusip("g0176j109").as_deref(), Some("G0176J109"));
        assert_eq!(canonical_cusip("AAPL"), None);
        assert_eq!(canonical_cusip("03783310-"), None);
    }

    #[test]
    fn rows_round_trip_through_the_contracts() {
        let window = Window::parse("2026-03-01_2026-05-31").expect("window");
        let filings = vec![
            filing(
                "B",
                2,
                "2026-03-31",
                "2026-05-14",
                "13F-HR/A",
                "NEW HOLDINGS",
            ),
            filing("A", 1, "2026-03-31", "2026-05-15", "13F-HR", ""),
        ];
        let back =
            filing_rows_of(&filings_batch(window, "r", 7, &filings).expect("batch")).expect("rows");
        assert_eq!(back, vec![filings[1].clone(), filings[0].clone()]);
        let rows = vec![holding("B", 5), holding("A", 7)];
        let back =
            holding_rows_of(&holdings_batch(window, "r", &rows).expect("batch")).expect("rows");
        assert_eq!(
            back,
            vec![
                (rows[1].clone(), "r".to_string()),
                (rows[0].clone(), "r".to_string())
            ]
        );
        let bad = filing("C", 0, "2026-03-31", "2026-05-15", "13F-HR", "");
        assert!(filings_batch(window, "r", 7, &[bad]).is_err());
    }

    /// The Python fixture `tests/fixtures/sec_13f_*.tsv`: an amendment that restates (B), one that
    /// adds (E), a late filer (F), a put line and another CUSIP the producer leaves out.
    fn fixture() -> (Vec<FilingRow>, Vec<HoldingRow>) {
        let filings = vec![
            filing("A", 1, "2026-03-31", "2026-05-15", "13F-HR", ""),
            filing(
                "B",
                1,
                "2026-03-31",
                "2026-05-20",
                "13F-HR/A",
                "RESTATEMENT",
            ),
            filing("C", 2, "2026-03-31", "2026-05-16", "13F-HR", ""),
            filing("D", 3, "2026-03-31", "2026-05-14", "13F-HR", ""),
            filing(
                "E",
                3,
                "2026-03-31",
                "2026-05-21",
                "13F-HR/A",
                "NEW HOLDINGS",
            ),
            filing("F", 4, "2026-03-31", "2026-06-01", "13F-HR", ""),
        ];
        let holdings = vec![
            holding("A", 100),
            holding("B", 120),
            holding("C", 50),
            holding("D", 100),
            holding("E", 20),
            HoldingRow {
                value: (999_999, 0),
                ..holding("F", 999)
            },
        ];
        (filings, holdings)
    }

    #[test]
    fn the_python_fixture_replays_amendments_and_is_pit_aware() {
        let (filings, holdings) = fixture();
        let all = |_: i32| true;
        let (snapshot, _) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-05-31T23:59:59Z"),
            &all,
            "fixture",
        )
        .expect("build");
        let snapshot = snapshot.expect("snapshot");
        assert_eq!(snapshot.report_period, "2026-03-31");
        assert_eq!(snapshot.manager_count, 3);
        assert_eq!(snapshot.reported_shares, 290.0);
        assert_eq!(snapshot.reported_value_usd, Some(58_000.0));
        assert_eq!(
            snapshot
                .top_managers
                .iter()
                .map(|m| m.reported_shares)
                .collect::<Vec<_>>(),
            vec![120.0, 120.0, 50.0]
        );
        // Equal shares keep the first-seen order: manager 3 (D, filed 05-14) before manager 1.
        assert_eq!(snapshot.top_managers[0].manager_cik, 3);
        assert_eq!(snapshot.published_through, "2026-05-22T00:00:00+00:00");
        assert_eq!(snapshot.cadence, "QUARTERLY");
        assert_eq!(snapshot.previous_report_period, None);
        assert_eq!(snapshot.comparison_coverage_pct, None);
        let (before, _) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-05-19T23:59:59Z"),
            &all,
            "fixture",
        )
        .expect("build");
        // A + C + D; the restatement B and the addition E were not filed yet.
        assert_eq!(before.expect("snapshot").reported_shares, 250.0);
    }

    fn qoq() -> (Vec<FilingRow>, Vec<HoldingRow>) {
        let mut filings = Vec::new();
        let mut holdings = Vec::new();
        for (period, filed, positions) in [
            (
                "2025-12-31",
                "2026-02-15",
                vec![(1, 100), (2, 50), (3, 0), (4, 40)],
            ),
            (
                "2026-03-31",
                "2026-05-15",
                vec![(1, 150), (2, 0), (3, 20), (5, 30)],
            ),
        ] {
            for (cik, shares) in positions {
                let acc = format!("{cik:010}-{}", period.replace('-', ""));
                filings.push(filing(&acc, cik, period, filed, "13F-HR", ""));
                if shares > 0 {
                    holdings.push(holding(&acc, shares));
                }
            }
        }
        (filings, holdings)
    }

    #[test]
    fn quarter_over_quarter_compares_only_managers_who_filed_both_periods() {
        let (filings, holdings) = qoq();
        let (snapshot, withheld) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-05-31T23:59:59Z"),
            &|_| true,
            "qoq",
        )
        .expect("build");
        let s = snapshot.expect("snapshot");
        assert!(withheld.is_empty());
        assert!(s.withheld_periods.is_empty());
        assert_eq!(s.report_period, "2026-03-31");
        assert_eq!(s.previous_report_period.as_deref(), Some("2025-12-31"));
        assert_eq!(s.manager_count, 3);
        assert_eq!(s.previous_manager_count, Some(3));
        assert_eq!(s.comparison_manager_count, Some(3));
        assert_eq!(s.comparison_coverage_pct, Some(75.0));
        assert_eq!(s.comparable_current_shares, Some(170.0));
        assert_eq!(s.comparable_previous_shares, Some(150.0));
        assert_eq!(s.comparable_shares_change, Some(20.0));
        assert_eq!(s.comparable_shares_change_pct, Some(20.0 / 150.0 * 100.0));
        let summary = |rows: &[ManagerChange]| {
            rows.iter()
                .map(|c| (c.manager_cik, c.status, c.shares_change))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            summary(&s.top_increases),
            vec![(1, "INCREASED", 50.0), (3, "NEW", 20.0)]
        );
        assert_eq!(summary(&s.top_decreases), vec![(2, "EXITED", -50.0)]);
        assert_eq!(s.top_increases[1].shares_change_pct, None);
        assert_eq!(
            s.previous_published_through.as_deref(),
            Some("2026-02-16T00:00:00+00:00")
        );
    }

    #[test]
    fn an_incomplete_new_quarter_is_not_promoted() {
        let (mut filings, mut holdings) = qoq();
        filings.push(filing(
            "0000000001-20260630",
            1,
            "2026-06-30",
            "2026-08-01",
            "13F-HR",
            "",
        ));
        holdings.push(holding("0000000001-20260630", 999));
        let (snapshot, _) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-08-01T23:59:59Z"),
            &|_| true,
            "partial",
        )
        .expect("build");
        let s = snapshot.expect("snapshot");
        assert_eq!(s.report_period, "2026-03-31");
        assert_eq!(s.previous_report_period.as_deref(), Some("2025-12-31"));
    }

    #[test]
    fn a_same_day_restatement_is_not_visible() {
        let (mut filings, mut holdings) = qoq();
        filings.push(filing(
            "0000000001-restatement",
            1,
            "2026-03-31",
            "2026-06-01",
            "13F-HR/A",
            "RESTATEMENT",
        ));
        holdings.push(holding("0000000001-restatement", 999));
        let (snapshot, _) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-06-01T23:59:59Z"),
            &|_| true,
            "same-day",
        )
        .expect("build");
        let s = snapshot.expect("snapshot");
        let one = s
            .top_managers
            .iter()
            .find(|m| m.manager_cik == 1)
            .expect("manager 1");
        assert_eq!(one.reported_shares, 150.0);
        assert_eq!(s.published_through, "2026-05-16T00:00:00+00:00");
    }

    #[test]
    fn a_period_whose_deadline_no_window_covers_is_not_the_previous_quarter() {
        let (filings, holdings) = qoq();
        // Only the March–May window: the December quarter's deadline (Jan 1 – Feb 14) is not held.
        let window = Window::parse("2026-03-01_2026-05-31").expect("window");
        let covered =
            |period: i32| (period + 1..=period + FILING_DEADLINE_DAYS).all(|d| window.contains(d));
        let (snapshot, withheld) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-05-31T23:59:59Z"),
            &covered,
            "one-window",
        )
        .expect("build");
        let s = snapshot.expect("snapshot");
        assert_eq!(s.report_period, "2026-03-31");
        assert_eq!(s.previous_report_period, None);
        assert_eq!(s.comparison_manager_count, None);
        assert_eq!(withheld, vec![day("2025-12-31")]);
        assert_eq!(s.withheld_periods, vec!["2025-12-31".to_string()]);
        // Neither quarter covered: no snapshot, both named.
        let (none, withheld) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-05-31T23:59:59Z"),
            &|_| false,
            "no-window",
        )
        .expect("build");
        assert_eq!(none, None);
        assert_eq!(withheld, vec![day("2025-12-31"), day("2026-03-31")]);
    }

    #[test]
    fn no_position_or_no_counted_period_is_no_snapshot() {
        let (filings, holdings) = qoq();
        let (none, _) = build(
            &filings,
            &holdings,
            "594918104",
            cutoff("2026-05-31T23:59:59Z"),
            &|_| true,
            "x",
        )
        .expect("build");
        assert_eq!(none, None);
        let (early, _) = build(
            &filings,
            &holdings,
            "037833100",
            cutoff("2026-02-16T12:00:00Z"),
            &|_| true,
            "x",
        )
        .expect("build");
        // The December quarter is filed (02-15) but 48 days have not passed since its end (02-17).
        assert_eq!(early, None);
    }
}
