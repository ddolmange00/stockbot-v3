//! `stock-filings sec-13f` — the SEC Form 13F data sets into the analysis lake (lead 6e
//! 2026-10-15; the contract and the reader: `stock_analysis::sec_13f`). It replaces the manual
//! `scripts/ingest_sec_13f.py` and its SQLite index (`data/observe/sec_13f`, two windows read on
//! 2026-08-13 and frozen since): the parse rules are the Python index's.
//!
//! * Which data sets: the SEC's list (`form-13f-data-sets`), newest filing window first, the
//!   [`WINDOWS`] newest; a window whose filings partition is committed is not read again
//!   (`--refresh` reads it and rewrites it when the zip changed). `--zip` reads a held copy
//!   (the window from its file name).
//! * The zip (~95 MB) streams to `<state>/open_data/sec_13f/` with its sha256 (the release
//!   `sec_13f:<window>:<sha 16>`); it is removed when the window ends (`--keep-cache` keeps it;
//!   a `--zip` file is never removed).
//! * Reports: `SUBMISSION.tsv` rows of form `13F-HR` / `13F-HR/A` with a readable filing date and
//!   period, an accession and a positive CIK (a later row of the same accession wins), named from
//!   `COVERPAGE.tsv` (`FILINGMANAGER_NAME`, `CIK <n>` when blank; `AMENDMENTTYPE`).
//! * Positions: `INFOTABLE.tsv` (~3.5 M lines) streams line by line into [`BUCKETS`] scratch files
//!   by CUSIP — a line of an unknown report, a CUSIP not nine letters or digits, a non-share
//!   amount (`SSHPRNAMTTYPE` ≠ `SH`), an option (`PUTCALL`) or an amount not a non-negative number
//!   is counted and left out. Each bucket is then read alone, ordered by (CUSIP, accession) with
//!   a stable sort and the lines of a report naming the same CUSIP summed exactly (in file order,
//!   the Python `ON CONFLICT … shares + excluded.shares`): the run holds one bucket (~80 k
//!   positions), never the window (~2.5 M).
//! * Commit: every bucket with rows, then the filings partition last (its lineage names the
//!   release and the buckets). A bucket already holding the release is not written again (a run
//!   that stopped resumes).
//! * Exit: 0 = done (nothing to do included) · 2 = the source refused or did not read (the next
//!   window is still read) · 3 = the lake refused (the run stops) · 1 = usage.

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write as _};
use std::path::{Path, PathBuf};

use regex::Regex;
use stock_analysis::nport::{DecimalSum, exact_decimal};
use stock_analysis::py_compat::py_strip;
use stock_analysis::sec_13f::{
    BUCKETS, FORMS, FilingRow, HoldingRow, Window, bucket_holds, bucket_of, canonical_cusip,
    commit_filings, commit_holdings, release_revision, window_release,
};
use stock_analysis::time::date32;

use crate::nport_run::{Fetched, download, get, sha256_file};
use crate::sec_facts::Throttle;
use crate::sec_nport::{Tsv, day_of, field, member_index};

/// The SEC's list of the data sets.
pub const LISTING_URL: &str =
    "https://www.sec.gov/data-research/sec-markets-data/form-13f-data-sets";
/// Windows a run keeps current: the newest listed (a year; the snapshot compares two quarters).
pub const WINDOWS: usize = 4;
/// The source's state and scratch directory below `<data>/state/open_data`.
pub const SOURCE_DIR: &str = "sec_13f";

/// A data set the SEC lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// Its filing window.
    pub window: Window,
    /// Its URL.
    pub url: String,
}

/// The data sets an SEC list page links, newest window first, each once — only `https` links to
/// `www.sec.gov` (or the site's own paths) whose path ends in
/// `structureddata/data/form-13f-data-sets/<ddmonyyyy>-<ddmonyyyy>_form13f.zip` (the Python
/// `_ARCHIVE_RE`; a file name is never predicted).
pub fn listed(html: &str) -> Vec<Listed> {
    let (Ok(href), Ok(archive)) = (
        Regex::new(r#"(?i)href\s*=\s*["']([^"']+)["']"#),
        Regex::new(
            r"(?i)/(?:files/)?structureddata/data/form-13f-data-sets/(\d{2}[a-z]{3}\d{4}-\d{2}[a-z]{3}\d{4}_form13f\.zip)$",
        ),
    ) else {
        return Vec::new();
    };
    let mut out: Vec<Listed> = Vec::new();
    for found in href.captures_iter(html) {
        let link = found[1].trim();
        let path = if let Some(rest) = link.strip_prefix("https://www.sec.gov/") {
            format!("/{rest}")
        } else if link.starts_with('/') && !link.starts_with("//") {
            link.to_string()
        } else {
            continue;
        };
        let Some(name) = archive.captures(&path).map(|c| c[1].to_string()) else {
            continue;
        };
        let Some(window) = Window::of_file_name(&name) else {
            continue;
        };
        if out.iter().any(|l| l.window == window) {
            continue;
        }
        out.push(Listed {
            window,
            url: format!("https://www.sec.gov{path}"),
        });
    }
    out.sort_by_key(|l| std::cmp::Reverse((l.window.end, l.window.start)));
    out
}

/// The lines left out, by reason (the Python index's `reject_counts`, plus the CIK and the
/// exact sum).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rejected {
    /// A report without a positive integer CIK.
    pub invalid_cik: usize,
    /// A position line of a report not read.
    pub unknown_accession: usize,
    /// A CUSIP not nine letters or digits.
    pub invalid_cusip: usize,
    /// `SSHPRNAMTTYPE` other than `SH` (a principal amount).
    pub non_share: usize,
    /// A `PUTCALL` line.
    pub put_call: usize,
    /// Shares or value not a non-negative number in the exact range.
    pub invalid_amount: usize,
    /// A report's summed position that left the exact range.
    pub sum_out_of_range: usize,
}

/// What [`stage`] read.
#[derive(Debug, Default)]
pub struct Staged {
    /// The reports, ordered by accession.
    pub filings: Vec<FilingRow>,
    /// Each bucket's scratch file (`None` = no line).
    pub buckets: Vec<Option<PathBuf>>,
    /// `INFOTABLE` lines read.
    pub lines: usize,
    /// Lines staged.
    pub staged: usize,
    /// What was left out.
    pub rejected: Rejected,
}

fn column<R: BufRead>(tsv: &Tsv<R>, name: &str) -> Option<usize> {
    tsv.index(name)
        .or_else(|| tsv.index(&format!("\u{feff}{name}")))
}

fn table<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
    mut each: impl FnMut(&Tsv<BufReader<zip::read::ZipFile<'_, R>>>, &[String]) -> Result<(), String>,
) -> Result<(), String> {
    let index = member_index(archive, name)?;
    let file = archive
        .by_index(index)
        .map_err(|e| format!("{name}: {e}"))?;
    let mut tsv = Tsv::new(BufReader::with_capacity(1 << 20, file))?;
    while let Some(record) = tsv.next_record()? {
        each(&tsv, &record)?;
    }
    Ok(())
}

fn amount(text: &str) -> Option<(i64, u8)> {
    exact_decimal(text).filter(|(raw, _)| *raw >= 0)
}

/// The data set's reports, and its position lines into one scratch file per bucket below
/// `scratch` (module doc).
///
/// # Errors
///
/// A table missing from the zip or unreadable; a scratch file that cannot be written; no report.
pub fn stage<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    scratch: &Path,
) -> Result<Staged, String> {
    let mut staged = Staged {
        buckets: vec![None; BUCKETS as usize],
        ..Staged::default()
    };
    let mut covers: HashMap<String, (String, String)> = HashMap::new();
    let mut cover_columns = None;
    table(archive, "coverpage.tsv", |tsv, record| {
        let &mut (acc, name, kind) = cover_columns.get_or_insert_with(|| {
            (
                column(tsv, "accession_number"),
                column(tsv, "filingmanager_name"),
                column(tsv, "amendmenttype"),
            )
        });
        covers.insert(
            py_strip(field(record, acc)).to_string(),
            (
                py_strip(field(record, name)).to_string(),
                py_strip(field(record, kind)).to_uppercase(),
            ),
        );
        Ok(())
    })?;
    // (accession → the latest row's report, or `None` when its CIK is not a positive integer).
    let mut reports: HashMap<String, Option<FilingRow>> = HashMap::new();
    let mut submission_columns = None;
    table(archive, "submission.tsv", |tsv, record| {
        let &mut [acc, kind, filing, report, cik] = submission_columns.get_or_insert_with(|| {
            [
                "accession_number",
                "submissiontype",
                "filing_date",
                "periodofreport",
                "cik",
            ]
            .map(|name| column(tsv, name))
        });
        let accession = py_strip(field(record, acc)).to_string();
        let form = py_strip(field(record, kind)).to_uppercase();
        let filed = day_of(field(record, filing));
        let period = day_of(field(record, report));
        let (Some(filed), Some(period)) = (filed, period) else {
            return Ok(());
        };
        if accession.is_empty() || !FORMS.contains(&form.as_str()) {
            return Ok(());
        }
        let cik = py_strip(field(record, cik))
            .parse::<i64>()
            .ok()
            .filter(|c| *c > 0);
        let row = cik.map(|cik| {
            let (name, kind) = covers.get(&accession).cloned().unwrap_or_default();
            FilingRow {
                accession: accession.clone(),
                manager_cik: cik,
                manager_name: if name.is_empty() {
                    format!("CIK {cik}")
                } else {
                    name
                },
                form_type: form.clone(),
                amendment_type: (!kind.is_empty()).then_some(kind),
                report_period: date32(period),
                filing_date: date32(filed),
            }
        });
        reports.insert(accession, row);
        Ok(())
    })?;
    drop(covers);
    let mut filings = Vec::with_capacity(reports.len());
    for row in reports.into_values() {
        match row {
            Some(row) => filings.push(row),
            None => staged.rejected.invalid_cik += 1,
        }
    }
    filings.sort_by(|a, b| a.accession.cmp(&b.accession));
    if filings.is_empty() {
        return Err("SUBMISSION.tsv 에 13F 보유 보고가 없다".to_string());
    }
    let known: std::collections::HashSet<&str> =
        filings.iter().map(|f| f.accession.as_str()).collect();
    std::fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let mut writers: Vec<Option<BufWriter<File>>> = (0..BUCKETS).map(|_| None).collect();
    let mut failed: Option<String> = None;
    let (mut lines, mut kept) = (0_usize, 0_usize);
    let mut rejected = staged.rejected;
    let mut info_columns = None;
    table(archive, "infotable.tsv", |tsv, record| {
        lines += 1;
        let &mut [
            acc,
            cusip_at,
            kind,
            putcall,
            sshprnamt,
            value_at,
            issuer,
            title,
        ] = info_columns.get_or_insert_with(|| {
            [
                "accession_number",
                "cusip",
                "sshprnamttype",
                "putcall",
                "sshprnamt",
                "value",
                "nameofissuer",
                "titleofclass",
            ]
            .map(|name| column(tsv, name))
        });
        let at = |index: Option<usize>| field(record, index);
        let accession = py_strip(at(acc));
        if !known.contains(accession) {
            rejected.unknown_accession += 1;
            return Ok(());
        }
        let Some(cusip) = canonical_cusip(at(cusip_at)) else {
            rejected.invalid_cusip += 1;
            return Ok(());
        };
        if py_strip(at(kind)).to_uppercase() != "SH" {
            rejected.non_share += 1;
            return Ok(());
        }
        if !py_strip(at(putcall)).is_empty() {
            rejected.put_call += 1;
            return Ok(());
        }
        let (Some(shares), Some(value)) = (amount(at(sshprnamt)), amount(at(value_at))) else {
            rejected.invalid_amount += 1;
            return Ok(());
        };
        let bucket = bucket_of(&cusip) as usize;
        if writers[bucket].is_none() {
            let path = scratch.join(format!("bucket-{bucket:02}.tsv"));
            let file = File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            writers[bucket] = Some(BufWriter::with_capacity(1 << 16, file));
            staged.buckets[bucket] = Some(path);
        }
        let clean = |text: &str| py_strip(text).replace(['\t', '\r', '\n'], " ");
        if let Some(writer) = writers[bucket].as_mut()
            && let Err(e) = writeln!(
                writer,
                "{cusip}\t{accession}\t{}\t{}\t{}\t{}\t{}\t{}",
                clean(at(issuer)),
                clean(at(title)),
                shares.0,
                shares.1,
                value.0,
                value.1
            )
        {
            failed.get_or_insert(e.to_string());
        }
        kept += 1;
        Ok(())
    })?;
    for writer in writers.iter_mut().flatten() {
        if let Err(e) = writer.flush() {
            failed.get_or_insert(e.to_string());
        }
    }
    if let Some(why) = failed {
        return Err(format!("{}: {why}", scratch.display()));
    }
    drop(known);
    staged.filings = filings;
    staged.lines = lines;
    staged.staged = kept;
    staged.rejected = rejected;
    Ok(staged)
}

/// One bucket's scratch file as positions: ordered by (CUSIP, accession), the lines of a report
/// naming the same CUSIP summed in file order (module doc). Returns the positions and how many
/// sums left the exact range (left out).
///
/// # Errors
///
/// The file cannot be read, or a line is not one [`stage`] wrote.
pub fn bucket_rows(path: &Path) -> Result<(Vec<HoldingRow>, usize), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    struct Line<'a> {
        cusip: &'a str,
        accession: &'a str,
        issuer: &'a str,
        title: &'a str,
        shares: (i64, u8),
        value: (i64, u8),
    }
    let mut lines = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        let number = |i: usize| parts.get(i).and_then(|p| p.parse::<i64>().ok());
        let scale = |i: usize| parts.get(i).and_then(|p| p.parse::<u8>().ok());
        let (Some(shares), Some(shares_scale), Some(value), Some(value_scale)) =
            (number(4), scale(5), number(6), scale(7))
        else {
            return Err(format!(
                "{}: a line not staged by stage(): {line:?}",
                path.display()
            ));
        };
        lines.push(Line {
            cusip: parts[0],
            accession: parts[1],
            issuer: parts[2],
            title: parts[3],
            shares: (shares, shares_scale),
            value: (value, value_scale),
        });
    }
    // Stable: a report's lines of one CUSIP stay in file order (the sum's order).
    lines.sort_by(|a, b| (a.cusip, a.accession).cmp(&(b.cusip, b.accession)));
    let mut out = Vec::new();
    let mut out_of_range = 0;
    let mut i = 0;
    while i < lines.len() {
        let first = &lines[i];
        let (mut shares, mut value) = (DecimalSum::default(), DecimalSum::default());
        let mut count = 0_i64;
        while i < lines.len()
            && lines[i].cusip == first.cusip
            && lines[i].accession == first.accession
        {
            shares.add_exact(lines[i].shares, 1);
            value.add_exact(lines[i].value, 1);
            count += 1;
            i += 1;
        }
        let exact = |sum: &DecimalSum| sum.exact().or_else(|| sum.rounded(6));
        match (exact(&shares), exact(&value)) {
            (Some(shares), Some(value)) => out.push(HoldingRow {
                cusip: first.cusip.to_string(),
                accession: first.accession.to_string(),
                issuer_name: (!first.issuer.is_empty()).then(|| first.issuer.to_string()),
                title_class: (!first.title.is_empty()).then(|| first.title.to_string()),
                shares,
                value,
                lines: count,
            }),
            _ => out_of_range += 1,
        }
    }
    Ok((out, out_of_range))
}

/// One window's commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowWrite {
    /// Positions made.
    pub holdings: usize,
    /// Buckets with positions.
    pub buckets: usize,
    /// Buckets written now.
    pub written: usize,
    /// Buckets that already held the release.
    pub held: usize,
    /// The filings partition's generation.
    pub filings_generation: Option<u64>,
}

/// Commits a staged window (module doc) — or, `dry_run`, only makes its positions.
///
/// # Errors
///
/// A scratch file that cannot be read (2); the lake refused (3).
pub fn commit_window(
    analysis: &Path,
    window: Window,
    revision: &str,
    collected_at_ns: i64,
    staged: &mut Staged,
    dry_run: bool,
) -> Result<WindowWrite, (u8, String)> {
    let mut write = WindowWrite::default();
    let mut buckets = BTreeSet::new();
    for bucket in 0..BUCKETS {
        let Some(path) = staged.buckets[bucket as usize].take() else {
            continue;
        };
        let (rows, out_of_range) = bucket_rows(&path).map_err(|why| (2, why))?;
        staged.rejected.sum_out_of_range += out_of_range;
        let _ = std::fs::remove_file(&path);
        if rows.is_empty() {
            continue;
        }
        buckets.insert(bucket);
        write.holdings += rows.len();
        if dry_run {
            continue;
        }
        if bucket_holds(analysis, window, bucket, revision).map_err(|e| (3, e.to_string()))? {
            write.held += 1;
            continue;
        }
        commit_holdings(analysis, window, bucket, revision, &rows)
            .map_err(|e| (3, e.to_string()))?;
        write.written += 1;
    }
    write.buckets = buckets.len();
    if !dry_run {
        let report = commit_filings(
            analysis,
            window,
            revision,
            collected_at_ns,
            &buckets,
            &staged.filings,
        )
        .map_err(|e| (3, e.to_string()))?;
        write.filings_generation = Some(report.generation);
    }
    Ok(write)
}

/// What a run is asked.
#[derive(Clone, Debug)]
pub struct RunOptions {
    /// `<data>`: the analysis lake (`lake/analysis`) and the state (`state`).
    pub data_root: PathBuf,
    /// A held copy of one data set (its window from its file name): no list, no download.
    pub zip: Option<PathBuf>,
    /// The newest listed windows kept current.
    pub windows: usize,
    /// Read a committed window again (rewritten when its zip changed).
    pub refresh: bool,
    /// Keep the downloaded zip.
    pub keep_cache: bool,
    /// Read and count; no commit.
    pub dry_run: bool,
}

/// One window's run.
#[derive(Clone, Debug, Default)]
pub struct WindowRun {
    /// [`Window::label`].
    pub window: String,
    /// Where it was read from.
    pub url: Option<String>,
    /// `sec_13f:<window>:<sha 16>`.
    pub revision: Option<String>,
    /// The committed release named it already (nothing written).
    pub known_release: bool,
    /// Reports read.
    pub filings: usize,
    /// `INFOTABLE` lines read.
    pub lines: usize,
    /// Lines staged.
    pub staged: usize,
    /// What was left out.
    pub rejected: Rejected,
    /// The commit.
    pub write: WindowWrite,
    /// 0 · 2 · 3.
    pub exit: u8,
    /// Why it failed.
    pub error: Option<String>,
}

/// The run.
#[derive(Clone, Debug, Default)]
pub struct RunReport {
    /// The plan's reasons.
    pub notes: Vec<String>,
    /// Each window read.
    pub windows: Vec<WindowRun>,
    /// The worst exit.
    pub exit: u8,
    /// A refusal before any window.
    pub error: Option<String>,
}

/// The run (module doc).
pub async fn run(
    options: &RunOptions,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    now_ns: impl Fn() -> i64,
) -> RunReport {
    let mut report = RunReport::default();
    let analysis = options.data_root.join("lake").join("analysis");
    let cache = options
        .data_root
        .join("state")
        .join("open_data")
        .join(SOURCE_DIR);
    let todo: Vec<(Window, Option<String>)> = if let Some(zip) = &options.zip {
        let name = zip.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        match Window::of_file_name(name) {
            Some(window) => vec![(window, None)],
            None => {
                report.exit = 1;
                report.error = Some(format!(
                    "{name}: not an SEC 13F data set name (<ddmonyyyy>-<ddmonyyyy>_form13f.zip)"
                ));
                return report;
            }
        }
    } else {
        let page = match get(client, LISTING_URL, user_agent, throttle).await {
            Ok(page) => page,
            Err(why) => {
                report.exit = 2;
                report.error = Some(why);
                return report;
            }
        };
        let listed = listed(&String::from_utf8_lossy(&page));
        if listed.is_empty() {
            report.exit = 2;
            report.error = Some("SEC 13F list: no data set link".to_string());
            return report;
        }
        let mut todo = Vec::new();
        for one in listed.into_iter().take(options.windows) {
            match window_release(&analysis, one.window) {
                Ok(Some(release)) if !options.refresh => report
                    .notes
                    .push(format!("{}: held ({release})", one.window.label())),
                Ok(_) => todo.push((one.window, Some(one.url))),
                Err(e) => {
                    report.exit = 3;
                    report.error = Some(e.to_string());
                    return report;
                }
            }
        }
        todo
    };
    for (window, url) in todo {
        let mut one = WindowRun {
            window: window.label(),
            url: url.clone(),
            ..WindowRun::default()
        };
        if let Err((exit, why)) = run_window(
            options, client, user_agent, throttle, &analysis, &cache, window, url, &now_ns,
            &mut one,
        )
        .await
        {
            one.exit = exit;
            one.error = Some(why);
        }
        report.exit = report.exit.max(one.exit);
        let stop = one.exit == 3;
        report.windows.push(one);
        if stop {
            break;
        }
    }
    report
}

#[allow(clippy::too_many_arguments)]
async fn run_window(
    options: &RunOptions,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    analysis: &Path,
    cache: &Path,
    window: Window,
    url: Option<String>,
    now_ns: &impl Fn() -> i64,
    one: &mut WindowRun,
) -> Result<(), (u8, String)> {
    let (zip_path, owned, fetched) = match (&options.zip, &url) {
        (Some(path), _) => {
            let sha256 = sha256_file(path).map_err(|why| (2, why))?;
            (
                path.clone(),
                false,
                Fetched {
                    received_ns: now_ns(),
                    sha256,
                    last_modified_ns: None,
                },
            )
        }
        (None, Some(url)) => {
            let name = url.rsplit('/').next().unwrap_or("form13f.zip");
            let dest = cache.join(name);
            let fetched = download(client, url, user_agent, throttle, &dest, now_ns)
                .await
                .map_err(|why| {
                    let _ = std::fs::remove_file(&dest);
                    (2, why)
                })?;
            (dest, !options.keep_cache, fetched)
        }
        (None, None) => return Err((1, "no zip and no URL".to_string())),
    };
    let revision = release_revision(window, &fetched.sha256);
    one.revision = Some(revision.clone());
    let scratch = cache.join(window.label());
    let result = (|| -> Result<(), (u8, String)> {
        if window_release(analysis, window)
            .map_err(|e| (3, e.to_string()))?
            .as_deref()
            == Some(revision.as_str())
        {
            one.known_release = true;
            return Ok(());
        }
        let file =
            File::open(&zip_path).map_err(|e| (2, format!("{}: {e}", zip_path.display())))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|_| (2, format!("{}: not a zip", zip_path.display())))?;
        let mut staged = stage(&mut archive, &scratch).map_err(|why| (2, why))?;
        drop(archive);
        one.filings = staged.filings.len();
        one.lines = staged.lines;
        one.staged = staged.staged;
        let write = commit_window(
            analysis,
            window,
            &revision,
            fetched.received_ns,
            &mut staged,
            options.dry_run,
        );
        one.rejected = staged.rejected;
        one.write = write?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&scratch);
    if owned {
        let _ = std::fs::remove_file(&zip_path);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_yields_only_published_sec_archives_newest_first() {
        let html = r#"
        <a href="/files/structureddata/data/form-13f-data-sets/01dec2025-28feb2026_form13f.zip">prior</a>
        <a href="/files/structureddata/data/form-13f-data-sets/01mar2026-31may2026_form13f.zip">latest</a>
        <a href="/files/structureddata/data/form-13f-data-sets/01jun2026-31aug2026_form13f.csv">not zip</a>
        <a href="https://evil.example/structureddata/data/form-13f-data-sets/01jun2026-31aug2026_form13f.zip">foreign host</a>
        <a href="https://www.sec.gov/files/structureddata/data/form-13f-data-sets/01mar2026-31may2026_form13f.zip">again</a>
        "#;
        let urls: Vec<String> = listed(html).into_iter().map(|l| l.url).collect();
        assert_eq!(
            urls,
            vec![
                "https://www.sec.gov/files/structureddata/data/form-13f-data-sets/01mar2026-31may2026_form13f.zip",
                "https://www.sec.gov/files/structureddata/data/form-13f-data-sets/01dec2025-28feb2026_form13f.zip",
            ]
        );
    }
}
