//! `stock-filings sec-ftd` — the SEC fails-to-deliver files into the analysis lake (lead 6e
//! 2026-10-15; the contract and the reader: `stock_analysis::sec_ftd`). It replaces the manual
//! `scripts/ingest_sec_ftd.py` and its SQLite index (`data/observe/sec_ftd`, last file
//! `cnsfails202608b` read by hand on 2026-09-16): the parse rules are the Python index's.
//!
//! * Which files: the SEC's list (`fails-deliver-data`), the [`HALVES`] newest half months
//!   (`cnsfails<YYYYMM><a|b>.zip`, a year); a half whose partition is committed is not read again
//!   (`--refresh` reads it and rewrites it when the zip changed). `--zip` reads a held copy (the
//!   half from its file name; available from its receipt).
//! * Each zip (~1.3 MB) is read in memory: every member in name order, Latin-1, `|`-separated
//!   with the header `SETTLEMENT DATE|CUSIP|SYMBOL|QUANTITY (FAILS)|DESCRIPTION|PRICE`. A line
//!   without a `YYYYMMDD` settlement day, a symbol, a CUSIP or a non-negative quantity is left out
//!   (the trailer lines included); the quantity is its integer part, the price exact (absent when
//!   blank, not a number or negative). A repeated (day, CUSIP, symbol) keeps the later line.
//! * Availability: the zip's `Last-Modified` when not after the receipt, else the receipt.
//! * Exit: 0 = done (nothing to do included) · 2 = the source refused or did not read (the next
//!   half is still read) · 3 = the lake refused (the run stops) · 1 = usage.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use regex::Regex;
use stock_analysis::nport::exact_decimal;
use stock_analysis::py_compat::py_strip;
use stock_analysis::sec_ftd::{BalanceRow, Half, commit_half, half_release, release_revision};
use stock_analysis::time::date32;

use crate::nport_run::{Fetched, get, sha256_file};
use crate::sec_facts::Throttle;
use crate::sec_nport::Stamps;

/// The SEC's list of the files.
pub const LISTING_URL: &str =
    "https://www.sec.gov/data-research/sec-markets-data/fails-deliver-data";
/// Half months a run keeps current: the newest listed (a year, the Python's `--limit 24`).
pub const HALVES: usize = 24;

/// A file the SEC lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// Its half month.
    pub half: Half,
    /// Its URL.
    pub url: String,
}

/// The files an SEC list page links, newest half first, each once — only links to
/// `https://www.sec.gov/files/data/fails-deliver-data/cnsfails<YYYYMM><a|b>.zip` (or that path on
/// the site; the Python `_ARCHIVE`).
pub fn listed(html: &str) -> Vec<Listed> {
    let (Ok(href), Ok(archive)) = (
        Regex::new(r#"(?i)href\s*=\s*["']([^"']+)["']"#),
        Regex::new(r"(?i)^/files/data/fails-deliver-data/(cnsfails\d{6}[ab]\.zip)$"),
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
        let Some(half) = archive
            .captures(&path)
            .and_then(|c| Half::of_file_name(&c[1]))
        else {
            continue;
        };
        if out.iter().any(|l| l.half == half) {
            continue;
        }
        out.push(Listed {
            half,
            url: format!("https://www.sec.gov{path}"),
        });
    }
    out.sort_by_key(|l| std::cmp::Reverse(l.half));
    out
}

/// What [`parse`] read.
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    /// The rows (duplicates still in; the commit keeps the later line).
    pub rows: Vec<BalanceRow>,
    /// Members read.
    pub members: usize,
    /// Lines read (the headers not counted).
    pub lines: usize,
    /// Lines left out.
    pub skipped: usize,
}

/// `YYYYMMDD` → `Date32`.
fn settlement(text: &str) -> Option<i32> {
    let text = py_strip(text);
    (text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| chrono::NaiveDate::parse_from_str(text, "%Y%m%d").ok())
        .flatten()
        .map(date32)
}

/// The integer part of a non-negative number (the Python `int(float(text))`).
fn quantity(text: &str) -> Option<i64> {
    let (raw, scale) = exact_decimal(text)?;
    if raw < 0 {
        return None;
    }
    Some(raw / 10_i64.checked_pow(u32::from(scale))?)
}

/// One member's text (Latin-1) as rows into `parsed`.
pub fn parse_member(name: &str, bytes: &[u8], parsed: &mut Parsed) {
    let text: String = bytes.iter().map(|b| char::from(*b)).collect();
    let mut lines = text.split(['\n', '\r']).filter(|line| !line.is_empty());
    let Some(header) = lines.next() else {
        return;
    };
    let names: Vec<&str> = header.split('|').collect();
    let at = |name: &str| names.iter().rposition(|n| *n == name);
    let (day, cusip, symbol, fails, description, price) = (
        at("SETTLEMENT DATE"),
        at("CUSIP"),
        at("SYMBOL"),
        at("QUANTITY (FAILS)"),
        at("DESCRIPTION"),
        at("PRICE"),
    );
    parsed.members += 1;
    for line in lines {
        parsed.lines += 1;
        let fields: Vec<&str> = line.split('|').collect();
        let get = |index: Option<usize>| index.and_then(|i| fields.get(i)).copied().unwrap_or("");
        let row_symbol = py_strip(get(symbol)).to_uppercase();
        let row_cusip = py_strip(get(cusip)).to_uppercase();
        let (Some(settled), Some(count)) = (settlement(get(day)), quantity(get(fails))) else {
            parsed.skipped += 1;
            continue;
        };
        if row_symbol.is_empty() || row_cusip.is_empty() {
            parsed.skipped += 1;
            continue;
        }
        let described = py_strip(get(description));
        parsed.rows.push(BalanceRow {
            symbol: row_symbol,
            cusip: row_cusip,
            settlement_date: settled,
            quantity: count,
            description: (!described.is_empty()).then(|| described.to_string()),
            price: exact_decimal(get(price)).filter(|(raw, _)| *raw >= 0),
            source_member: name.to_string(),
        });
    }
}

/// Every member of a file's zip, in name order.
///
/// # Errors
///
/// Not a zip, or a member that cannot be read.
pub fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    let mut archive =
        zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "not a zip".to_string())?;
    let mut names: Vec<(String, usize)> = (0..archive.len())
        .filter_map(|i| {
            let name = archive.name_for_index(i)?.to_string();
            (!name.ends_with('/')).then_some((name, i))
        })
        .collect();
    names.sort();
    let mut parsed = Parsed::default();
    for (name, index) in names {
        let mut member = archive
            .by_index(index)
            .map_err(|e| format!("{name}: {e}"))?;
        let mut bytes = Vec::new();
        member
            .read_to_end(&mut bytes)
            .map_err(|e| format!("{name}: {e}"))?;
        parse_member(&name, &bytes, &mut parsed);
    }
    Ok(parsed)
}

/// What a run is asked.
#[derive(Clone, Debug)]
pub struct RunOptions {
    /// `<data>`: the analysis lake (`lake/analysis`).
    pub data_root: PathBuf,
    /// A held copy of one file (its half from its file name): no list, no download.
    pub zip: Option<PathBuf>,
    /// The newest listed halves kept current.
    pub halves: usize,
    /// Read a committed half again (rewritten when its zip changed).
    pub refresh: bool,
    /// Read and count; no commit.
    pub dry_run: bool,
}

/// One half's run.
#[derive(Clone, Debug, Default)]
pub struct HalfRun {
    /// [`Half::label`].
    pub half: String,
    /// `sec_ftd:<half>:<sha 16>`.
    pub revision: Option<String>,
    /// The availability's basis: `last_modified` or `receipt`.
    pub available_basis: Option<&'static str>,
    /// The committed release named it already (nothing written).
    pub known_release: bool,
    /// Members, lines, rows and lines left out.
    pub members: usize,
    /// Lines read.
    pub lines: usize,
    /// Rows made (before the repeated keys).
    pub rows: usize,
    /// Lines left out.
    pub skipped: usize,
    /// The partition's generation.
    pub generation: Option<u64>,
    /// A new generation was written.
    pub written: bool,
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
    /// Each half read.
    pub halves: Vec<HalfRun>,
    /// The worst exit.
    pub exit: u8,
    /// A refusal before any half.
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
    let todo: Vec<(Half, Option<String>)> = if let Some(zip) = &options.zip {
        let name = zip.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        match Half::of_file_name(name) {
            Some(half) => vec![(half, None)],
            None => {
                report.exit = 1;
                report.error = Some(format!(
                    "{name}: not an SEC fails-to-deliver file name (cnsfails<YYYYMM><a|b>.zip)"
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
            report.error = Some("SEC fails-to-deliver list: no file link".to_string());
            return report;
        }
        let mut todo = Vec::new();
        let mut held = Vec::new();
        for one in listed.into_iter().take(options.halves) {
            match half_release(&analysis, one.half) {
                Ok(Some(_)) if !options.refresh => held.push(one.half.label()),
                Ok(_) => todo.push((one.half, Some(one.url))),
                Err(e) => {
                    report.exit = 3;
                    report.error = Some(e.to_string());
                    return report;
                }
            }
        }
        if !held.is_empty() {
            report.notes.push(format!("held: {}", held.join(", ")));
        }
        todo
    };
    for (half, url) in todo {
        let mut one = HalfRun {
            half: half.label(),
            ..HalfRun::default()
        };
        if let Err((exit, why)) = run_half(
            options, client, user_agent, throttle, &analysis, half, url, &now_ns, &mut one,
        )
        .await
        {
            one.exit = exit;
            one.error = Some(why);
        }
        report.exit = report.exit.max(one.exit);
        let stop = one.exit == 3;
        report.halves.push(one);
        if stop {
            break;
        }
    }
    report
}

/// One GET whose body and `Last-Modified` are kept (a file of ~1.3 MB, held in memory).
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    user_agent: &str,
    throttle: &Throttle,
    now_ns: &impl Fn() -> i64,
) -> Result<(Vec<u8>, Fetched), String> {
    use sha2::{Digest, Sha256};

    throttle.wait().map_err(|e| format!("throttle: {e}"))?;
    let response = client
        .get(url)
        .header("User-Agent", user_agent)
        .send()
        .await
        .map_err(|e| {
            format!(
                "{url}: {}",
                if e.is_timeout() {
                    "timeout"
                } else {
                    "transport"
                }
            )
        })?;
    let status = response.status().as_u16();
    if status != 200 {
        return Err(format!("{url}: HTTP {status}"));
    }
    let last_modified_ns = response
        .headers()
        .get("last-modified")
        .and_then(|v| v.to_str().ok())
        .and_then(|text| chrono::DateTime::parse_from_rfc2822(text).ok())
        .and_then(|at| at.timestamp_nanos_opt());
    let body = response
        .bytes()
        .await
        .map_err(|_| format!("{url}: body"))?
        .to_vec();
    let fetched = Fetched {
        received_ns: now_ns(),
        sha256: hex::encode(Sha256::digest(&body)),
        last_modified_ns,
    };
    Ok((body, fetched))
}

#[allow(clippy::too_many_arguments)]
async fn run_half(
    options: &RunOptions,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    analysis: &Path,
    half: Half,
    url: Option<String>,
    now_ns: &impl Fn() -> i64,
    one: &mut HalfRun,
) -> Result<(), (u8, String)> {
    let (bytes, fetched) = match (&options.zip, &url) {
        (Some(path), _) => {
            let bytes = std::fs::read(path).map_err(|e| (2, format!("{}: {e}", path.display())))?;
            let sha256 = sha256_file(path).map_err(|why| (2, why))?;
            (
                bytes,
                Fetched {
                    received_ns: now_ns(),
                    sha256,
                    last_modified_ns: None,
                },
            )
        }
        (None, Some(url)) => fetch(client, url, user_agent, throttle, now_ns)
            .await
            .map_err(|why| (2, why))?,
        (None, None) => return Err((1, "no zip and no URL".to_string())),
    };
    let revision = release_revision(half, &fetched.sha256);
    one.revision = Some(revision.clone());
    let (stamps, from_last_modified) = Stamps::of(fetched.received_ns, fetched.last_modified_ns);
    one.available_basis = Some(if from_last_modified {
        "last_modified"
    } else {
        "receipt"
    });
    if half_release(analysis, half)
        .map_err(|e| (3, e.to_string()))?
        .is_some_and(|(release, _)| release == revision)
    {
        one.known_release = true;
        return Ok(());
    }
    let parsed = parse(&bytes).map_err(|why| (2, format!("{}: {why}", half.label())))?;
    drop(bytes);
    one.members = parsed.members;
    one.lines = parsed.lines;
    one.rows = parsed.rows.len();
    one.skipped = parsed.skipped;
    if parsed.rows.is_empty() {
        return Err((2, format!("{}: no balance line", half.label())));
    }
    if options.dry_run {
        return Ok(());
    }
    let report = commit_half(
        analysis,
        half,
        &revision,
        stamps.available_at_ns,
        fetched.received_ns,
        parsed.rows,
    )
    .map_err(|e| (3, e.to_string()))?;
    one.generation = Some(report.generation);
    one.written = report.written;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_yields_only_published_sec_files_newest_first() {
        let html = r#"
        <a href="/files/data/fails-deliver-data/cnsfails202608a.zip">Aug a</a>
        <a href="https://www.sec.gov/files/data/fails-deliver-data/cnsfails202609b.zip">Sep b</a>
        <a href="/files/data/fails-deliver-data/cnsfails202609a.zip">Sep a</a>
        <a href="https://evil.example/files/data/fails-deliver-data/cnsfails202610a.zip">foreign</a>
        <a href="/files/data/fails-deliver-data/cnsfails202609.zip">no half</a>
        "#;
        let labels: Vec<String> = listed(html).iter().map(|l| l.half.label()).collect();
        assert_eq!(labels, vec!["202609b", "202609a", "202608a"]);
    }

    #[test]
    fn lines_parse_as_the_python_index_read_them() {
        let text = "SETTLEMENT DATE|CUSIP|SYMBOL|QUANTITY (FAILS)|DESCRIPTION|PRICE\r\n\
                    20260701|037833100|aapl|1200|APPLE INC|210.50\r\n\
                    20260702|037833100|AAPL|12.9|APPLE INC|\r\n\
                    20260703|037833100|AAPL|-1|APPLE INC|1\r\n\
                    2026070|037833100|AAPL|5|APPLE INC|1\r\n\
                    20260706||AAPL|5|APPLE INC|1\r\n\
                    Trailer record count 6\r\n";
        let mut parsed = Parsed::default();
        parse_member("cnsfails202607a.txt", text.as_bytes(), &mut parsed);
        assert_eq!(parsed.lines, 6);
        assert_eq!(parsed.skipped, 4);
        assert_eq!(parsed.rows.len(), 2);
        assert_eq!(parsed.rows[0].symbol, "AAPL");
        // Exact as printed, trailing zeros dropped (`exact_decimal` = Python `Decimal.normalize`).
        assert_eq!(parsed.rows[0].price, Some((2_105, 1)));
        assert_eq!(parsed.rows[1].quantity, 12);
        assert_eq!(parsed.rows[1].price, None);
    }
}
