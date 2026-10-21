//! `stock-filings sec-form4` (RPT-N5 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the SEC Form 4 and 4/A filings of the US instruments in scope
//! ([`crate::scope`]: the runner's interest and the requested ones), into the analysis lake's
//! provider cache (`source=sec`, `form4_<cik>_<accession>`) for `stock-analysis ownership
//! --market US`. Keyless: SEC asks only a User-Agent naming a contact (`SEC_USER_AGENT`, read by
//! name from the env file, never printed).
//!
//! * Per filer (each instrument's CIK, `stock_analysis::statements::us::ciks`; two share classes
//!   are one filer): its submissions (one request a run) — the recent filings and, when they do
//!   not reach back [`stock_analysis::ownership::HISTORY_DAYS`], the older pages
//!   (`filings.files`) whose span reaches it.
//! * Each Form 4 / 4/A filed within the floor that the cache does not hold (a filing never
//!   changes — an amendment is its own accession): its XML, the `primaryDocument` without the
//!   `xsl…/` rendering folder (the Python provider's rule), under the filing's folder. Kept as
//!   `accession`, `form`, `filed`, `accepted` (`acceptanceDateTime`), `primary_document`, `xml`.
//! * Pace: the shared [`crate::sec_facts::Throttle`]; a refusal ([`crate::sec_facts::refused`]) stops the run.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};

use crate::sec_facts::{Throttle, get, refused};

/// The submissions endpoint (`CIK##########.json` appended).
pub const SUBMISSIONS_URL: &str = "https://data.sec.gov/submissions/";
/// The filings' archive.
pub const ARCHIVE_URL: &str = "https://www.sec.gov/Archives/edgar/data/";
/// The forms read.
pub const FORMS: [&str; 2] = ["4", "4/A"];
/// The cache entries written per commit.
pub const FLUSH: usize = 200;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_sec_form4";

/// The cache key of a filing.
pub fn key(cik: i64, accession: &str) -> String {
    format!("form4_{cik}_{accession}")
}

/// The accessions the cache holds.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashSet<String>, String> {
    let mut out = HashSet::new();
    for bucket in 0..buckets_of("form4") {
        let partition = format!("source=sec/kind=form4/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        out.extend(rows.into_iter().map(|row| row.cache_key));
    }
    Ok(out)
}

/// One filing listed in a submissions answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The accession number.
    pub accession: String,
    /// The form.
    pub form: String,
    /// The filing day.
    pub filed: NaiveDate,
    /// `acceptanceDateTime`, as stated.
    pub accepted: Option<String>,
    /// The XML document's name (the rendering folder removed).
    pub document: String,
}

/// `xslF345X05/doc.xml` → `doc.xml` (the rendering folder of the display copy).
pub fn raw_document(primary: &str) -> &str {
    match primary.split_once('/') {
        Some((head, tail)) if !tail.is_empty() && head.to_ascii_lowercase().starts_with("xsl") => {
            tail
        }
        _ => primary,
    }
}

/// The Form 4 / 4/A filings of one column-array block (`filings.recent`, or an older page)
/// filed on or after `floor`, and the earliest filing day it lists.
pub fn listed(block: &Value, floor: NaiveDate) -> (Vec<Listed>, Option<NaiveDate>) {
    listed_forms(block, floor, &FORMS)
}

/// The filings of `forms` of one column-array block filed on or after `floor`, and the earliest
/// filing day it lists (`sec-10k` reads the 10-K filings this way).
pub fn listed_forms(
    block: &Value,
    floor: NaiveDate,
    forms: &[&str],
) -> (Vec<Listed>, Option<NaiveDate>) {
    let column = |name: &str| block[name].as_array().cloned().unwrap_or_default();
    let (accessions, form_column, filed, accepted, primary) = (
        column("accessionNumber"),
        column("form"),
        column("filingDate"),
        column("acceptanceDateTime"),
        column("primaryDocument"),
    );
    let mut earliest: Option<NaiveDate> = None;
    let mut out = Vec::new();
    for (i, accession) in accessions.iter().enumerate() {
        let Some(day) = filed
            .get(i)
            .and_then(Value::as_str)
            .and_then(|d| NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d").ok())
        else {
            continue;
        };
        earliest = Some(earliest.map_or(day, |e| e.min(day)));
        let (Some(accession), Some(form), Some(document)) = (
            accession.as_str(),
            form_column.get(i).and_then(Value::as_str),
            primary.get(i).and_then(Value::as_str),
        ) else {
            continue;
        };
        if !forms.contains(&form) || day < floor || document.is_empty() {
            continue;
        }
        out.push(Listed {
            accession: accession.to_owned(),
            form: form.to_owned(),
            filed: day,
            accepted: accepted
                .get(i)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            document: raw_document(document).to_owned(),
        });
    }
    (out, earliest)
}

/// The older pages of a submissions answer whose span reaches `floor` (`filings.files`).
pub fn older_pages(submissions: &Value, floor: NaiveDate) -> Vec<String> {
    submissions["filings"]["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|page| {
            page["filingTo"]
                .as_str()
                .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                .is_some_and(|to| to >= floor)
        })
        .filter_map(|page| page["name"].as_str().map(str::to_owned))
        .collect()
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Filers planned.
    pub filers: usize,
    /// Requests made.
    pub calls: usize,
    /// Filings listed within the floor.
    pub listed: usize,
    /// Filings fetched and kept.
    pub kept: usize,
    /// Failures, by why.
    pub failed: BTreeMap<&'static str, usize>,
    /// Why the run stopped early.
    pub stopped: Option<&'static str>,
    /// Filers not reached.
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

/// Reads `ciks` (at most `max_calls` requests) on `today` (New York): each filer's listing, then
/// the filings not `held` (module doc); `now_ns` stamps each entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    user_agent: &str,
    throttle: &Throttle,
    ciks: &[i64],
    held: &HashSet<String>,
    max_calls: usize,
    today: NaiveDate,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let floor = today - chrono::Duration::days(stock_analysis::ownership::HISTORY_DAYS);
    let mut run = Run {
        filers: ciks.len(),
        ..Run::default()
    };
    let mut pending: Vec<CacheRow> = Vec::new();
    let mut reached = 0;
    'filers: for cik in ciks {
        if run.calls >= max_calls {
            break;
        }
        reached += 1;
        run.calls += 1;
        let submissions = match get(
            client,
            &format!("{SUBMISSIONS_URL}CIK{cik:010}.json"),
            user_agent,
            throttle,
        )
        .await
        {
            Ok((200, body)) => match serde_json::from_slice::<Value>(&body) {
                Ok(value) => value,
                Err(_) => {
                    *run.failed.entry("submissions_json").or_default() += 1;
                    continue;
                }
            },
            Ok((status, ref body)) if refused(status, body) => {
                run.stopped = Some("SEC_RATE_REFUSED");
                break;
            }
            Ok(_) => {
                *run.failed.entry("submissions_status").or_default() += 1;
                continue;
            }
            Err(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue;
            }
        };
        let (mut filings, earliest) = listed(&submissions["filings"]["recent"], floor);
        if earliest.is_some_and(|day| day > floor) {
            for page in older_pages(&submissions, floor) {
                if run.calls >= max_calls {
                    break 'filers;
                }
                run.calls += 1;
                match get(
                    client,
                    &format!("{SUBMISSIONS_URL}{page}"),
                    user_agent,
                    throttle,
                )
                .await
                {
                    Ok((200, body)) => match serde_json::from_slice::<Value>(&body) {
                        Ok(value) => filings.extend(listed(&value, floor).0),
                        Err(_) => *run.failed.entry("page_json").or_default() += 1,
                    },
                    Ok((status, ref body)) if refused(status, body) => {
                        run.stopped = Some("SEC_RATE_REFUSED");
                        break 'filers;
                    }
                    Ok(_) => *run.failed.entry("page_status").or_default() += 1,
                    Err(why) => *run.failed.entry(why).or_default() += 1,
                }
            }
        }
        run.listed += filings.len();
        filings.retain(|filing| !held.contains(&key(*cik, &filing.accession)));
        filings.sort_by(|a, b| b.filed.cmp(&a.filed).then(a.accession.cmp(&b.accession)));
        for filing in filings {
            if run.calls >= max_calls {
                break 'filers;
            }
            run.calls += 1;
            let folder = filing.accession.replace('-', "");
            let url = format!("{ARCHIVE_URL}{cik}/{folder}/{}", filing.document);
            match get(client, &url, user_agent, throttle).await {
                Ok((200, body)) => {
                    let xml = String::from_utf8_lossy(&body).into_owned();
                    if !xml.contains("ownershipDocument") {
                        *run.failed.entry("not_an_ownership_document").or_default() += 1;
                        continue;
                    }
                    let record = json!({"cik": cik, "accession": filing.accession,
                        "form": filing.form, "filed": filing.filed.format("%Y-%m-%d").to_string(),
                        "accepted": filing.accepted, "primary_document": filing.document,
                        "xml": xml});
                    pending.push(
                        entry(
                            "sec",
                            &key(*cik, &filing.accession),
                            record.to_string(),
                            WRITER,
                            now_ns(),
                        )
                        .map_err(|e| e.to_string())?,
                    );
                    run.kept += 1;
                }
                Ok((status, ref body)) if refused(status, body) => {
                    run.stopped = Some("SEC_RATE_REFUSED");
                    break 'filers;
                }
                Ok(_) => *run.failed.entry("document_status").or_default() += 1,
                Err(why) => *run.failed.entry(why).or_default() += 1,
            }
            if pending.len() >= FLUSH {
                let rows = std::mem::take(&mut pending);
                run.written += rows.len();
                put(lake, rows, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
            }
        }
    }
    if !pending.is_empty() {
        run.written += pending.len();
        put(lake, pending, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    run.left = ciks.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;
    use serde_json::json;

    use super::{Listed, listed, older_pages, raw_document};

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The repository's submissions fixture: the Form 4 filings within the floor, the rendering
    /// folder removed; another form not listed; the earliest day of the block.
    #[test]
    fn the_submissions_list_the_form_4_filings_within_the_floor() {
        let submissions: serde_json::Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/sec_submissions_aapl_form4.json"
        ))
        .expect("json");
        let (filings, earliest) = listed(&submissions["filings"]["recent"], day("2026-01-29"));
        assert_eq!(
            filings,
            [
                Listed {
                    accession: "0000320193-26-000010".to_owned(),
                    form: "4".to_owned(),
                    filed: day("2026-01-30"),
                    accepted: None,
                    document: "ownership.xml".to_owned(),
                },
                Listed {
                    accession: "0000320193-26-000009".to_owned(),
                    form: "4".to_owned(),
                    filed: day("2026-01-29"),
                    accepted: None,
                    document: "older.xml".to_owned(),
                }
            ]
        );
        assert_eq!(earliest, Some(day("2026-01-28")));
        assert_eq!(raw_document("xslF345X05/wk-form4_1.xml"), "wk-form4_1.xml");
        assert_eq!(raw_document("doc4.xml"), "doc4.xml");
        let paged = json!({"filings": {"files": [
            {"name": "CIK0000320193-submissions-001.json", "filingFrom": "2023-01-01", "filingTo": "2025-06-30"},
            {"name": "CIK0000320193-submissions-002.json", "filingFrom": "2015-01-01", "filingTo": "2022-12-31"}
        ]}});
        assert_eq!(
            older_pages(&paged, day("2024-10-14")),
            ["CIK0000320193-submissions-001.json"]
        );
    }
}
