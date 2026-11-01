//! `stock-filings dart-business` (RPT-N8 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the latest 사업보고서 of **every** KR company with a DART corp code — the
//! relation map's input is market-wide by design (lead 2026-10-15) — cut into the pieces the
//! producers read, into the analysis lake's provider cache (`source=dart`).
//!
//! * Discovery: OpenDART `list.json` without a corp code (a window of at most three months):
//!   `pblntf_ty=A`, `pblntf_detail_ty=A001` (사업보고서), final reports only, each listed class
//!   (`corp_cls` Y · K · N), every page, per calendar quarter of the
//!   [`stock_analysis::risk_factors::ANNUAL_DAYS`] back. A quarter that ended more than
//!   [`SETTLED_DAYS`] ago is kept (`bizlist_<YYYY>Q<n>_<cls>`) and not asked again; the others
//!   are asked each run.
//! * Each company's latest 사업보고서 in that window (by receipt — a correction is a later one),
//!   newest receipts first, when the cache holds no `bizdoc_<rcept_no>`: its `document.xml` (the IR
//!   notices' fetch, archive and decoding), cut ([`cut`]) and kept as `bizdoc_<rcept_no>` —
//!   `rcept_no`, `report_nm`, `rcept_dt`, `corp_code`, the cover (`corp_name`, `form_code`,
//!   `period_from`, `period_to`), `business` (II. 사업의 내용 2–4,
//!   `stock_analysis::relations_kr::business_sections`), `overview` (II-1 사업의 개요,
//!   `stock_analysis::relations_kr::business_overview` — the company analysis's business facts,
//!   T4.1-KR; `--refetch-overview` fetches the kept reports written before this cut again, once),
//!   `segment_tables` (every file's tagged
//!   segment table groups, `stock_analysis::segments_kr::segment_tables`, with the file's name),
//!   `decoded`, `document_sha256`, `bytes`; and what it had, small, as `bizcorp_<corp_code>`
//!   (`stock_analysis::relations_kr::Kept` — what the report says of a company without segment
//!   or relation rows). Its 위험관리 및 파생거래 is also kept as
//!   `riskdoc_<rcept_no>` (the record `stock-filings dart-risk` writes), so that fetcher never
//!   downloads the same document again.
//! * A report whose `document.xml` DART answers "no document" (`013` · `014`,
//!   [`crate::dart_no_document`]) is counted `no_document` — not a failure, not a non-zero exit —
//!   and marked (`nodoc_<rcept_no>`): not asked again for a week (`no_document_held`). Nothing is
//!   kept under `bizdoc_` or `bizcorp_` for it.
//! * The DART corp registry (`corpCode.xml`, every company listed or not) once every
//!   [`REGISTRY_DAYS`] → `corpcode_latest`: `corps` = `[[corp_code, corp_name, stock_code | null],
//!   …]` (the counterparties' names).
//! * Caps per run: `max_calls` requests and `max_bytes` received; a company not reached waits for
//!   the next run — the first pass spreads over days inside the key's shared daily limit.
//! * The client is dart-statements' (timeout, retries, spacing; status `020` and `800` stop the
//!   run).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};
use stock_analysis::relations_kr::{Kept, business_overview, business_sections, cover, kept_key};
use stock_analysis::risk_factors::{
    ANNUAL_DAYS, RISK_MANAGEMENT_TITLE, SECTION_RISK_MANAGEMENT, kr_section,
};
use stock_analysis::segments_kr::segment_tables;

use crate::dart_no_document::{self as no_document, Document};
use crate::dart_risk::is_annual;
use crate::dart_statements::{Answer, DAILY_LIMIT, SPACING, ask};
use crate::ir_notices::{document_sha256, fetch_document, read_archive};

/// The filings' list.
pub const LIST_URL: &str = "https://opendart.fss.or.kr/api/list.json";
/// The corp registry.
pub const CORP_CODE_URL: &str = "https://opendart.fss.or.kr/api/corpCode.xml";
/// The listed classes asked (KOSPI, KOSDAQ, KONEX).
pub const CLASSES: [&str; 3] = ["Y", "K", "N"];
/// A quarter this many days past its end is settled (its list kept, not asked again).
pub const SETTLED_DAYS: i64 = 7;
/// The registry is read again after this many days.
pub const REGISTRY_DAYS: i64 = 7;
/// The list's rows per page (OpenDART's limit).
pub const PAGE_COUNT: &str = "100";
/// The cache entries written per commit.
pub const FLUSH: usize = 20;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_dart_business";

/// The cache key of a kept document.
pub fn key(receipt: &str) -> String {
    format!("bizdoc_{receipt}")
}

/// The cache key of a settled quarter's list of one class.
pub fn list_key(quarter: &str, class: &str) -> String {
    format!("bizlist_{quarter}_{class}")
}

/// A calendar quarter: its label (`2025Q3`), first and last day.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quarter {
    /// `YYYYQn`.
    pub label: String,
    /// Its first day.
    pub start: NaiveDate,
    /// Its last day.
    pub end: NaiveDate,
}

/// The calendar quarters overlapping `from ..= today`, oldest first.
pub fn quarters(from: NaiveDate, today: NaiveDate) -> Vec<Quarter> {
    let mut out = Vec::new();
    let (mut year, mut q) = (from.year(), (from.month() - 1) / 3);
    while let Some(start) = NaiveDate::from_ymd_opt(year, q * 3 + 1, 1) {
        if start > today {
            break;
        }
        let next = if q == 3 {
            NaiveDate::from_ymd_opt(year + 1, 1, 1)
        } else {
            NaiveDate::from_ymd_opt(year, q * 3 + 4, 1)
        };
        let Some(end) = next.and_then(|n| n.pred_opt()) else {
            break;
        };
        out.push(Quarter {
            label: format!("{year}Q{}", q + 1),
            start,
            end,
        });
        if q == 3 {
            year += 1;
            q = 0;
        } else {
            q += 1;
        }
    }
    out
}

/// One listed 사업보고서: (rcept_no, corp_code, report_nm, rcept_dt).
pub type Listed = (String, String, String, String);

/// The 사업보고서 rows of one list page, and the page count.
pub fn listed(payload: &Value) -> (Vec<Listed>, u32) {
    let pages = payload["total_page"]
        .as_u64()
        .or_else(|| payload["total_page"].as_str().and_then(|t| t.parse().ok()))
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let rows = payload["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let text = |name: &str| item[name].as_str().map(str::trim).unwrap_or_default();
            let (receipt, corp, name, day) = (
                text("rcept_no"),
                text("corp_code"),
                text("report_nm"),
                text("rcept_dt"),
            );
            (!receipt.is_empty() && !corp.is_empty() && is_annual(name)).then(|| {
                (
                    receipt.to_owned(),
                    corp.to_owned(),
                    name.to_owned(),
                    day.to_owned(),
                )
            })
        })
        .collect();
    (rows, pages)
}

/// Each company's latest listed 사업보고서 received on or after `from` (`YYYYMMDD`), newest
/// receipts first.
pub fn latest_per_company(rows: &[Listed], corps: &HashSet<String>, from: &str) -> Vec<Listed> {
    let mut best: HashMap<&str, &Listed> = HashMap::new();
    for row in rows {
        if !corps.contains(&row.1) || row.3.as_str() < from {
            continue;
        }
        if best.get(row.1.as_str()).is_none_or(|held| row.0 > held.0) {
            best.insert(&row.1, row);
        }
    }
    let mut out: Vec<Listed> = best.into_values().cloned().collect();
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out
}

/// The corp registry's rows of a `corpCode.xml` (each `<list>`'s code, name and stock code).
pub fn registry_rows(xml: &str) -> Vec<Value> {
    let field = |block: &str, name: &str| {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let at = block.find(&open)? + open.len();
        let end = block[at..].find(&close)? + at;
        Some(block[at..end].trim().to_owned())
    };
    xml.split("<list>")
        .skip(1)
        .filter_map(|block| {
            let code = field(block, "corp_code")?;
            let name = field(block, "corp_name")?;
            let stock = field(block, "stock_code")
                .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_digit()));
            (code.len() == 8 && code.bytes().all(|b| b.is_ascii_digit()) && !name.is_empty())
                .then(|| json!([code, name, stock]))
        })
        .collect()
}

/// A kept document's pieces (module doc), from the archive's `files` (name, text): the first file
/// with II. 사업의 내용 is the report; every file's tagged segment groups.
pub struct Cut {
    /// The report's cover.
    pub cover: Option<stock_analysis::relations_kr::Cover>,
    /// II. 사업의 내용 2–4.
    pub business: Option<String>,
    /// II. 사업의 내용 1. 사업의 개요 (the company analysis's business facts).
    pub overview: Option<String>,
    /// The tagged segment groups: (file, markup).
    pub segment_tables: Vec<(String, String)>,
    /// The 위험관리 및 파생거래 section.
    pub risk_management: Option<String>,
}

/// The pieces of one archive (module doc).
pub fn cut(files: &[(String, String)]) -> Cut {
    let main = files
        .iter()
        .find(|(_, text)| business_sections(text).is_some())
        .or_else(|| files.first());
    Cut {
        cover: main.and_then(|(_, text)| cover(text)),
        business: main.and_then(|(_, text)| business_sections(text)),
        overview: main.and_then(|(_, text)| business_overview(text)),
        segment_tables: files
            .iter()
            .flat_map(|(name, text)| {
                segment_tables(text)
                    .into_iter()
                    .map(move |table| (name.clone(), table.to_owned()))
            })
            .collect(),
        risk_management: main
            .and_then(|(_, text)| kr_section(text, RISK_MANAGEMENT_TITLE))
            .map(str::to_owned),
    }
}

/// What the cache holds.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// The kept documents' and risk sections' keys.
    pub keys: HashSet<String>,
    /// The settled quarters' lists: key → record.
    pub lists: HashMap<String, String>,
    /// When the registry was written, if it was.
    pub registry_written_ns: Option<i64>,
    /// Kept documents written before the `overview` cut (their record has no `overview` key) —
    /// read only for `--refetch-overview` ([`held_with`]); each is fetched again and recut.
    pub without_overview: HashSet<String>,
    /// The receipts DART answered "no document" for: receipt → when marked
    /// ([`crate::dart_no_document::held`]).
    pub no_document: HashMap<String, i64>,
}

fn rows(lake: &Path, kind: &str) -> Result<Vec<CacheRow>, String> {
    let mut out = Vec::new();
    for bucket in 0..buckets_of(kind) {
        let partition = format!("source=dart/kind={kind}/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        out.extend(rows);
    }
    Ok(out)
}

/// What the cache holds (module doc).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<Held, String> {
    held_with(lake, false)
}

/// [`held`], and with `overview_check` the kept documents whose record predates the `overview`
/// cut (one pass over the documents, a bucket at a time — the one-off re-fetch's plan).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held_with(lake: &Path, overview_check: bool) -> Result<Held, String> {
    let mut held = Held::default();
    // Keys only, a bucket at a time: the documents themselves are hundreds of megabytes.
    for kind in ["bizdoc", "riskdoc"] {
        for row in stock_analysis::provider_cache::entries(lake, "dart", kind) {
            let row = row.map_err(|e| format!("provider_cache {kind}: {e}"))?;
            if overview_check
                && kind == "bizdoc"
                && serde_json::from_str::<Value>(&row.record)
                    .ok()
                    .is_some_and(|record| record.get("overview").is_none())
            {
                held.without_overview.insert(row.cache_key.clone());
            }
            held.keys.insert(row.cache_key);
        }
    }
    for row in rows(lake, "bizlist")? {
        held.lists.insert(row.cache_key, row.record);
    }
    held.registry_written_ns = rows(lake, "corpcode")?
        .into_iter()
        .find(|row| row.cache_key == "corpcode_latest")
        .map(|row| row.written_at_ns);
    held.no_document = no_document::held(lake)?;
    Ok(held)
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Companies with a DART corp code.
    pub companies: usize,
    /// Requests made.
    pub calls: usize,
    /// Bytes received (documents and the registry).
    pub bytes: u64,
    /// Whether the registry was read this run.
    pub registry: bool,
    /// List pages read.
    pub pages: usize,
    /// Companies with a 사업보고서 in the window.
    pub listed: usize,
    /// Of them, already kept.
    pub held: usize,
    /// Documents kept this run.
    pub kept: usize,
    /// Kept documents without II. 사업의 내용 2–4.
    pub no_business: usize,
    /// Kept documents with tagged segment tables.
    pub tagged: usize,
    /// Reports DART answered "no document" for this run (marked; not failures).
    pub no_document: usize,
    /// Reports not asked: DART answered "no document" within the week.
    pub no_document_held: usize,
    /// Failures, by why.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early (a status, or a cap).
    pub stopped: Option<String>,
    /// Companies listed but not reached.
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

impl Run {
    /// Whether the run exits 0: no failure, and no stop but a cap (a planned stop, the next run
    /// continues). DART's "no document" answers are counted, not failures.
    pub fn succeeded(&self) -> bool {
        let capped = matches!(self.stopped.as_deref(), Some("MAX_CALLS" | "MAX_BYTES"));
        self.failed.is_empty() && (self.stopped.is_none() || capped)
    }
}

/// The run (module doc) for `corps` on `today` (Seoul), within `max_calls` and `max_bytes`;
/// `now_ns` stamps each entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    corps: &HashSet<String>,
    held: &Held,
    max_calls: usize,
    max_bytes: u64,
    today: NaiveDate,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let max_calls = max_calls.min(DAILY_LIMIT);
    let mut run = Run {
        companies: corps.len(),
        ..Run::default()
    };
    let mut pending: Vec<CacheRow> = Vec::new();
    let flush = |pending: &mut Vec<CacheRow>, run: &mut Run| -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(pending);
        run.written += rows.len();
        put(lake, rows, now_ns())
            .map(|_| ())
            .map_err(|e| format!("provider_cache put: {e}"))
    };
    let record = |key: &str, value: &Value| -> Result<CacheRow, String> {
        entry("dart", key, value.to_string(), WRITER, now_ns()).map_err(|e| e.to_string())
    };
    // 1. The registry, when it is older than a week.
    let registry_due = held.registry_written_ns.is_none_or(|at| {
        let age_days = (now_ns() - at) / 86_400_000_000_000;
        age_days >= REGISTRY_DAYS
    });
    if registry_due && run.calls < max_calls {
        run.calls += 1;
        let answer = client
            .get(CORP_CODE_URL)
            .query(&[("crtfc_key", key)])
            .send()
            .await;
        match answer {
            Ok(response) if response.status().is_success() => match response.bytes().await {
                Ok(bytes) => {
                    run.bytes += bytes.len() as u64;
                    match read_archive(&bytes) {
                        Ok(files) => {
                            let corps: Vec<Value> = files
                                .iter()
                                .flat_map(|file| registry_rows(&file.text))
                                .collect();
                            if corps.is_empty() {
                                *run.failed.entry("CORPCODE_EMPTY".to_owned()).or_default() += 1;
                            } else {
                                pending.push(record(
                                    "corpcode_latest",
                                    &json!({"fetched": today.format("%Y%m%d").to_string(),
                                        "corps": corps}),
                                )?);
                                run.registry = true;
                            }
                        }
                        Err(why) => *run.failed.entry(why).or_default() += 1,
                    }
                }
                Err(error) => {
                    crate::transport::log("CORPCODE_TRANSPORT", error);
                    *run.failed
                        .entry("CORPCODE_TRANSPORT".to_owned())
                        .or_default() += 1;
                }
            },
            Ok(response) => {
                *run.failed
                    .entry(format!("CORPCODE_HTTP_{}", response.status().as_u16()))
                    .or_default() += 1;
            }
            Err(error) => {
                crate::transport::log("CORPCODE_TRANSPORT", error);
                *run.failed
                    .entry("CORPCODE_TRANSPORT".to_owned())
                    .or_default() += 1;
            }
        }
        flush(&mut pending, &mut run)?;
    }
    // 2. The window's 사업보고서, quarter by quarter.
    let floor = today - chrono::Duration::days(i64::from(ANNUAL_DAYS));
    let settled_before = today - chrono::Duration::days(SETTLED_DAYS);
    let mut all: Vec<Listed> = Vec::new();
    'quarters: for quarter in quarters(floor, today) {
        let settled = quarter.end < settled_before;
        for class in CLASSES {
            let cache_key = list_key(&quarter.label, class);
            if settled
                && let Some(kept) = held
                    .lists
                    .get(&cache_key)
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
            {
                all.extend(
                    kept["rows"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|row| {
                            let cell = |i: usize| row[i].as_str().map(str::to_owned);
                            Some((cell(0)?, cell(1)?, cell(2)?, cell(3)?))
                        }),
                );
                continue;
            }
            let begin = quarter.start.format("%Y%m%d").to_string();
            let end = quarter.end.min(today).format("%Y%m%d").to_string();
            let mut found: Vec<Listed> = Vec::new();
            let mut page: u32 = 1;
            let mut complete = true;
            loop {
                if run.calls >= max_calls {
                    run.stopped = Some("MAX_CALLS".to_owned());
                    break 'quarters;
                }
                if run.calls > 0 {
                    tokio::time::sleep(SPACING).await;
                }
                run.calls += 1;
                run.pages += 1;
                let page_no = page.to_string();
                let query = [
                    ("crtfc_key", key),
                    ("bgn_de", begin.as_str()),
                    ("end_de", end.as_str()),
                    ("pblntf_ty", "A"),
                    ("pblntf_detail_ty", "A001"),
                    ("corp_cls", class),
                    ("last_reprt_at", "Y"),
                    ("page_no", page_no.as_str()),
                    ("page_count", PAGE_COUNT),
                ];
                match ask(client, LIST_URL, &query, None).await {
                    Answer::Rows(payload) => {
                        let (rows, pages) = listed(&payload);
                        found.extend(rows);
                        if page >= pages {
                            break;
                        }
                        page += 1;
                    }
                    Answer::NoData | Answer::Mismatch => break,
                    Answer::Stop(why) => {
                        run.stopped = Some(why);
                        break 'quarters;
                    }
                    Answer::Failed(why) => {
                        *run.failed.entry(why).or_default() += 1;
                        complete = false;
                        break;
                    }
                }
            }
            if settled && complete {
                let rows: Vec<Value> = found
                    .iter()
                    .map(|(r, c, n, d)| json!([r, c, n, d]))
                    .collect();
                pending.push(record(
                    &cache_key,
                    &json!({"quarter": quarter.label, "corp_cls": class, "rows": rows}),
                )?);
            }
            all.extend(found);
        }
    }
    flush(&mut pending, &mut run)?;
    // 3. Each company's latest, newest first.
    let wanted = latest_per_company(&all, corps, &floor.format("%Y%m%d").to_string());
    run.listed = wanted.len();
    let mut reached = 0;
    for (receipt, corp, name, day) in &wanted {
        let doc_key = self::key(receipt);
        if held.keys.contains(&doc_key) && !held.without_overview.contains(&doc_key) {
            run.held += 1;
            reached += 1;
            continue;
        }
        if no_document::fresh(&held.no_document, receipt, now_ns()) {
            run.no_document_held += 1;
            reached += 1;
            continue;
        }
        if run.calls >= max_calls {
            run.stopped.get_or_insert_with(|| "MAX_CALLS".to_owned());
            break;
        }
        if run.bytes >= max_bytes {
            run.stopped.get_or_insert_with(|| "MAX_BYTES".to_owned());
            break;
        }
        reached += 1;
        tokio::time::sleep(SPACING).await;
        run.calls += 1;
        let bytes = match fetch_document(client, key, receipt).await {
            Ok(bytes) => bytes,
            Err(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue;
            }
        };
        run.bytes += bytes.len() as u64;
        let files = match no_document::read(&bytes) {
            Document::Files(files) => files,
            Document::Missing(status) => {
                run.no_document += 1;
                pending.push(no_document::marker(
                    receipt,
                    corp,
                    name,
                    day,
                    status,
                    WRITER,
                    now_ns(),
                )?);
                continue;
            }
            Document::Failed(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue;
            }
        };
        let decoded = files.first().map_or("UTF-8", |f| f.decoded.code());
        let texts: Vec<(String, String)> = files
            .into_iter()
            .map(|file| (file.name, file.text))
            .collect();
        let pieces = cut(&texts);
        run.no_business += usize::from(pieces.business.is_none());
        run.tagged += usize::from(!pieces.segment_tables.is_empty());
        let cover = pieces.cover.as_ref();
        let sha = document_sha256(&bytes);
        pending.push(record(
            &self::key(receipt),
            &json!({
                "rcept_no": receipt, "report_nm": name, "rcept_dt": day, "corp_code": corp,
                "corp_name": cover.map(|c| c.corp_name.clone()),
                "form_code": cover.map(|c| c.form_code.clone()),
                "period_from": cover.and_then(|c| c.period_from.clone()),
                "period_to": cover.map(|c| c.period_to.clone()),
                "business": pieces.business,
                "overview": pieces.overview,
                "segment_tables": pieces.segment_tables.iter()
                    .map(|(file, table)| json!({"file": file, "table": table}))
                    .collect::<Vec<_>>(),
                "decoded": decoded, "document_sha256": sha, "bytes": bytes.len(),
            }),
        )?);
        let kept = Kept {
            rcept_no: receipt.clone(),
            rcept_dt: day.clone(),
            report_nm: name.clone(),
            business: pieces.business.is_some(),
            segment_tables: pieces.segment_tables.len(),
        };
        pending.push(record(&kept_key(corp), &kept.record())?);
        let risk_key = format!("riskdoc_{receipt}");
        if let Some(region) = pieces.risk_management
            && !held.keys.contains(&risk_key)
        {
            pending.push(record(
                &risk_key,
                &json!({"rcept_no": receipt, "report_nm": name, "rcept_dt": day,
                    "corp_code": corp, "section": SECTION_RISK_MANAGEMENT, "region": region,
                    "decoded": decoded, "document_sha256": sha}),
            )?);
        }
        run.kept += 1;
        if pending.len() >= FLUSH {
            flush(&mut pending, &mut run)?;
        }
    }
    flush(&mut pending, &mut run)?;
    run.left = wanted.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::NaiveDate;
    use serde_json::json;

    use super::{Run, cut, latest_per_company, listed, quarters, registry_rows};

    /// The exit (11-01: 53 reports DART has no file of made every run exit 2, the job 3): "no
    /// document" answers are counted and the run succeeds; a cap is a planned stop; a failure or
    /// DART's limit is not.
    #[test]
    fn no_document_answers_are_counted_and_the_run_succeeds() {
        let only_missing = Run {
            listed: 2_609,
            held: 2_556,
            no_document: 53,
            written: 53,
            ..Run::default()
        };
        assert!(only_missing.succeeded());
        let capped = Run {
            no_document: 3,
            stopped: Some("MAX_CALLS".to_owned()),
            ..Run::default()
        };
        assert!(capped.succeeded());
        let mut failed = only_missing.clone();
        failed
            .failed
            .insert("DISCLOSURE_DART_DOCUMENT_ZIP".to_owned(), 1);
        assert!(!failed.succeeded());
        let limited = Run {
            stopped: Some("DISCLOSURE_DART_LIMIT".to_owned()),
            ..Run::default()
        };
        assert!(!limited.succeeded());
    }

    /// The cut keeps II-1 사업의 개요 apart from sections 2–4 (the company analysis reads the
    /// overview first).
    #[test]
    fn the_overview_is_cut_beside_the_business_sections() {
        let document = "<SECTION-1><TITLE>II. 사업의 내용</TITLE>\
            <SECTION-2><TITLE>1. 사업의 개요</TITLE><P>당사는 반도체를 만듭니다.</P></SECTION-2>\
            <SECTION-2><TITLE>2. 주요 제품 및 서비스</TITLE><P>메모리</P></SECTION-2>\
            </SECTION-1><SECTION-1><TITLE>III. 재무에 관한 사항</TITLE></SECTION-1>";
        let pieces = cut(&[("main.xml".to_string(), document.to_string())]);
        let overview = pieces.overview.expect("overview");
        assert!(overview.contains("당사는 반도체를 만듭니다.") && !overview.contains("메모리"));
        assert!(pieces.business.expect("business").contains("메모리"));
    }

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The quarters overlapping the window, oldest first, the current one included.
    #[test]
    fn the_window_is_cut_into_calendar_quarters() {
        let got: Vec<(String, NaiveDate, NaiveDate)> =
            quarters(day("2025-07-16"), day("2026-10-15"))
                .into_iter()
                .map(|q| (q.label, q.start, q.end))
                .collect();
        assert_eq!(
            got.first(),
            Some(&("2025Q3".to_owned(), day("2025-07-01"), day("2025-09-30")))
        );
        assert_eq!(
            got.last(),
            Some(&("2026Q4".to_owned(), day("2026-10-01"), day("2026-12-31")))
        );
        assert_eq!(got.len(), 6);
    }

    /// A list page's 사업보고서 rows (a correction included, another form not); each company's
    /// latest receipt within the window, newest first; companies outside the set dropped.
    #[test]
    fn each_companys_latest_annual_report() {
        let page = json!({"status": "000", "total_page": 2, "list": [
            {"rcept_no": "20260311000100", "corp_code": "00126380", "report_nm": "사업보고서 (2025.12)", "rcept_dt": "20260311"},
            {"rcept_no": "20260520000200", "corp_code": "00126380", "report_nm": "[기재정정]사업보고서 (2025.12)", "rcept_dt": "20260520"},
            {"rcept_no": "20260515000300", "corp_code": "00126380", "report_nm": "분기보고서 (2026.03)", "rcept_dt": "20260515"},
            {"rcept_no": "20260320000400", "corp_code": "00164779", "report_nm": "사업보고서 (2025.12)", "rcept_dt": "20260320"},
            {"rcept_no": "20250320000500", "corp_code": "00164742", "report_nm": "사업보고서 (2024.12)", "rcept_dt": "20250320"},
            {"rcept_no": "20260330000600", "corp_code": "99999999", "report_nm": "사업보고서 (2025.12)", "rcept_dt": "20260330"}
        ]});
        let (rows, pages) = listed(&page);
        assert_eq!(pages, 2);
        assert_eq!(rows.len(), 5);
        let corps: HashSet<String> = ["00126380", "00164779", "00164742"]
            .iter()
            .map(|c| (*c).to_owned())
            .collect();
        let latest = latest_per_company(&rows, &corps, "20250716");
        assert_eq!(
            latest.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
            ["20260520000200", "20260320000400"]
        );
    }

    /// The registry's rows: code, name, a six-digit stock code or none.
    #[test]
    fn the_corp_registry_reads_each_company() {
        let xml = "<result><list><corp_code>00126380</corp_code><corp_name>삼성전자</corp_name>\
                   <stock_code>005930</stock_code><modify_date>20260101</modify_date></list>\
                   <list><corp_code>00434003</corp_code><corp_name>다코</corp_name>\
                   <stock_code> </stock_code></list><list><corp_code>bad</corp_code>\
                   <corp_name>x</corp_name></list></result>";
        assert_eq!(
            registry_rows(xml),
            [
                json!(["00126380", "삼성전자", "005930"]),
                json!(["00434003", "다코", null])
            ]
        );
    }
}
