//! `stock-filings sec-10k` (RPT-N6 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the latest 10-K's Item 1A of each US instrument in scope ([`crate::scope`]: the
//! runner's interest and the requested ones), into the analysis lake's provider cache
//! (`source=sec`, `tenk_<cik>_<accession>`) for `stock-analysis risk-factors --market US`.
//! Keyless: SEC asks only a User-Agent naming a contact (`SEC_USER_AGENT`, read by name from the
//! env file, never printed).
//!
//! * Per filer (each instrument's CIK; two share classes are one filer): its submissions (one
//!   request a run) — the 10-K and 10-K/A filings of the [`TENK_DAYS`] back in `filings.recent`,
//!   and the older pages whose span reaches the floor when `recent` names none.
//! * Latest first: a filing the cache holds ends the filer; otherwise its primary document (under
//!   the filing's folder) is read and its Item 1A cut (`stock_analysis::risk_factors::item_1a`) —
//!   kept as `cik`, `accepted` (`acceptanceDateTime`), `accession`, `form`, `filed`,
//!   `primary_document`, `region`, and the document's segment, product and geography XBRL facts
//!   (`segment_facts`, `stock_analysis::segments_us::ixbrl_facts`) — RPT-N8's US segments, read
//!   from the same download. A document without Item 1A (a 10-K/A of Part III only) passes
//!   to the next filing, at most [`MAX_DOCUMENTS`] read.
//! * A filer of 20-F or 40-F (a foreign private issuer) files no 10-K: none is listed.
//! * Pace: the shared [`crate::sec_facts::Throttle`]; a 403 or 429 stops the run.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::provider_cache::{CacheRow, entry, put};
use stock_analysis::risk_factors::{TENK_DAYS, item_1a};
use stock_analysis::segments_us::{PARSER_REVISION as SEGMENT_FACTS_PARSER, ixbrl_facts};

use crate::sec_facts::{Throttle, get};
use crate::sec_form4::{ARCHIVE_URL, Listed, SUBMISSIONS_URL, listed_forms, older_pages};

/// The forms read.
pub const FORMS: [&str; 2] = ["10-K", "10-K/A"];
/// The documents read per filer at most (the latest filings first).
pub const MAX_DOCUMENTS: usize = 3;
/// The cache entries written per commit.
pub const FLUSH: usize = 20;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_sec_10k";

/// The cache key of a kept Item 1A.
pub fn key(cik: i64, accession: &str) -> String {
    format!("tenk_{cik}_{accession}")
}

/// The keys the cache holds.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashSet<String>, String> {
    let mut out = HashSet::new();
    // Keys only, a bucket at a time.
    for row in stock_analysis::provider_cache::entries(lake, "sec", "tenk") {
        out.insert(
            row.map_err(|e| format!("provider_cache tenk: {e}"))?
                .cache_key,
        );
    }
    Ok(out)
}

/// The 10-K filings of a column-array block filed on or after `floor`, latest first, and the
/// earliest filing day the block lists.
pub fn latest_first(block: &Value, floor: NaiveDate) -> (Vec<Listed>, Option<NaiveDate>) {
    let (mut filings, earliest) = listed_forms(block, floor, &FORMS);
    filings.sort_by(|a, b| {
        b.filed
            .cmp(&a.filed)
            .then_with(|| b.accession.cmp(&a.accession))
    });
    (filings, earliest)
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Filers planned.
    pub filers: usize,
    /// Requests made.
    pub calls: usize,
    /// Filers with no 10-K in the window.
    pub none: usize,
    /// Filers whose latest Item 1A the cache already held.
    pub held: usize,
    /// Item 1A sections kept.
    pub kept: usize,
    /// Documents without Item 1A.
    pub no_item_1a: usize,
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
/// its latest Item 1A not `held` (module doc); `now_ns` stamps each entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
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
    let floor = today - chrono::Duration::days(i64::from(TENK_DAYS));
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
            Ok((403 | 429, _)) => {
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
        let (mut filings, earliest) = latest_first(&submissions["filings"]["recent"], floor);
        if filings.is_empty() && earliest.is_some_and(|day| day > floor) {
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
                        Ok(value) => filings.extend(latest_first(&value, floor).0),
                        Err(_) => *run.failed.entry("page_json").or_default() += 1,
                    },
                    Ok((403 | 429, _)) => {
                        run.stopped = Some("SEC_RATE_REFUSED");
                        break 'filers;
                    }
                    Ok(_) => *run.failed.entry("page_status").or_default() += 1,
                    Err(why) => *run.failed.entry(why).or_default() += 1,
                }
                if !filings.is_empty() {
                    break;
                }
            }
        }
        if filings.is_empty() {
            run.none += 1;
            continue;
        }
        for filing in filings.into_iter().take(MAX_DOCUMENTS) {
            if held.contains(&key(*cik, &filing.accession)) {
                run.held += 1;
                break;
            }
            if run.calls >= max_calls {
                break 'filers;
            }
            run.calls += 1;
            let folder = filing.accession.replace('-', "");
            let url = format!("{ARCHIVE_URL}{cik}/{folder}/{}", filing.document);
            let text = match get(client, &url, user_agent, throttle).await {
                Ok((200, body)) => String::from_utf8_lossy(&body).into_owned(),
                Ok((403 | 429, _)) => {
                    run.stopped = Some("SEC_RATE_REFUSED");
                    break 'filers;
                }
                Ok(_) => {
                    *run.failed.entry("document_status").or_default() += 1;
                    break;
                }
                Err(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    break;
                }
            };
            let region = item_1a(&text);
            let segment_facts = ixbrl_facts(&text);
            if region.is_none() {
                run.no_item_1a += 1;
                // A 10-K/A of Part III only states neither: the next filing. A smaller reporting
                // company's 10-K may omit Item 1A and still state its segments.
                if segment_facts.is_empty() {
                    continue;
                }
            }
            let record = json!({"cik": cik, "accession": filing.accession, "form": filing.form,
                "filed": filing.filed.format("%Y-%m-%d").to_string(), "accepted": filing.accepted,
                "primary_document": filing.document, "region": region,
                "segment_facts": segment_facts,
                "segment_facts_parser": SEGMENT_FACTS_PARSER});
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
            break;
        }
        if pending.len() >= FLUSH {
            let rows = std::mem::take(&mut pending);
            run.written += rows.len();
            put(lake, rows, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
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

    use super::latest_first;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The 10-K and 10-K/A filings within the floor, latest first; other forms and older
    /// filings not listed; the block's earliest day.
    #[test]
    fn the_submissions_list_the_10k_filings_latest_first() {
        let recent = json!({
            "accessionNumber": ["0000320193-26-000010", "0000320193-25-000079",
                "0000320193-25-000071", "0000320193-24-000123", "0000320193-23-000106"],
            "form": ["4", "10-K", "10-Q", "10-K/A", "10-K"],
            "filingDate": ["2026-01-30", "2025-10-31", "2025-08-01", "2024-11-15", "2023-11-03"],
            "acceptanceDateTime": ["", "2025-10-31T06:01:26.000Z", "", "", ""],
            "primaryDocument": ["xslF345X05/wk-form4.xml", "aapl-20250927.htm", "q.htm",
                "aapl-a.htm", "aapl-20230930.htm"]
        });
        let (filings, earliest) = latest_first(&recent, day("2024-04-30"));
        assert_eq!(
            filings
                .iter()
                .map(|f| (f.accession.as_str(), f.form.as_str(), f.document.as_str()))
                .collect::<Vec<_>>(),
            [
                ("0000320193-25-000079", "10-K", "aapl-20250927.htm"),
                ("0000320193-24-000123", "10-K/A", "aapl-a.htm"),
            ]
        );
        assert_eq!(
            filings[0].accepted.as_deref(),
            Some("2025-10-31T06:01:26.000Z")
        );
        assert_eq!(earliest, Some(day("2023-11-03")));
    }
}
