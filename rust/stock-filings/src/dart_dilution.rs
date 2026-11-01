//! `stock-filings dart-dilution` (RPT-N4 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the bond filings of the KR instruments in scope ([`crate::scope`]: the runner's
//! interest and the requested ones), into the analysis lake's provider cache (`source=dart`) for
//! `stock-analysis dilution`.
//!
//! * Decisions: DS005 `cvbdIsDecsn`, `bdwtIsDecsn`, `exbdIsDecsn` of each company from 2015
//!   (DS005's first year) to today, one request each, read once a (Seoul) day —
//!   `governance_<corp>_<endpoint>_20150101_latest`, `request` + `payload` (the Python governance
//!   loader's shape; no data kept as an empty `list`).
//! * Live series: a decision whose maturity is not more than [`LIVE_SLACK_DAYS`] past, or not
//!   stated. A company without one asks nothing more.
//! * Exchange filings: OpenDART `list.json` (`pblntf_ty=I`, every page) from the earliest live
//!   series' decision to today — a series' last adjustment or claims filing can be years old, so
//!   no shorter window. Each filing `stock_analysis::dilution::documents::is_read` names, not held:
//!   its `document.xml` (the IR notices' fetch, archive and decoding), kept as
//!   `dilutiondoc_<rcept_no>` — `rcept_no`, `report_nm`, `rcept_dt`, `corp_code`, `document` (the
//!   form's file, as decoded), `decoded`, `document_sha256` (of the bytes received). A filing never
//!   changes (a correction is its own receipt). A filing whose `document.xml` DART answers "no
//!   document" (`013` · `014`, [`crate::dart_no_document`]) is counted `no_document` (not a
//!   failure, not a non-zero exit) and marked `nodoc_<rcept_no>`: not asked again for a week
//!   (`no_document_held`); nothing is kept under `dilutiondoc_` for it.
//! * The client is dart-statements' (timeout, retries, spacing; status `020` and `800` stop the
//!   run; the key's daily limit shared).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::dilution::{decisions, documents};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};

use crate::dart_no_document::{self as no_document, Document};
use crate::dart_statements::{Answer, DAILY_LIMIT, SPACING, ask};
use crate::ir_notices::{document_sha256, fetch_document};

/// DS005's endpoints' base (`<endpoint>.json` appended).
pub const DS005_URL: &str = "https://opendart.fss.or.kr/api/";
/// The filings' list.
pub const LIST_URL: &str = "https://opendart.fss.or.kr/api/list.json";
/// The decisions' first day asked.
pub const FIRST_DAY: &str = "20150101";
/// A series this many days past its maturity is still read (a late filing).
pub const LIVE_SLACK_DAYS: i32 = 30;
/// The list's rows per page (OpenDART's limit).
pub const PAGE_COUNT: &str = "100";
/// The cache entries written per commit.
pub const FLUSH: usize = 50;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_dart_dilution";

/// The cache key of a company's decisions of one endpoint.
pub fn decisions_key(corp: &str, endpoint: &str) -> String {
    format!("governance_{corp}_{endpoint}_{FIRST_DAY}_latest")
}

/// The cache key of a kept exchange filing.
pub fn document_key(receipt: &str) -> String {
    format!("dilutiondoc_{receipt}")
}

/// What the cache holds for the companies in scope.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// The whole-history decision entries: key → (written, record).
    pub decisions: HashMap<String, (i64, String)>,
    /// The kept filings' keys.
    pub documents: HashSet<String>,
    /// The receipts DART answered "no document" for: receipt → when marked
    /// ([`crate::dart_no_document::held`]).
    pub no_document: HashMap<String, i64>,
}

/// Every row of a cache kind.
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

/// What the cache holds for `corps` (the decisions' and the filings' partitions read once).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path, corps: &[String]) -> Result<Held, String> {
    let wanted: HashSet<String> = corps
        .iter()
        .flat_map(|corp| {
            decisions::ENDPOINTS
                .iter()
                .map(move |(endpoint, _)| decisions_key(corp, endpoint))
        })
        .collect();
    let mut held = Held::default();
    for row in rows(lake, "governance")? {
        if wanted.contains(&row.cache_key) {
            held.decisions
                .insert(row.cache_key, (row.written_at_ns, row.record));
        }
    }
    held.documents.extend(
        rows(lake, "dilutiondoc")?
            .into_iter()
            .map(|row| row.cache_key),
    );
    held.no_document = no_document::held(lake)?;
    Ok(held)
}

/// The Seoul day of an instant.
fn seoul_day(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive()
}

/// The earliest decision day of a company's live series (module doc) among `payloads`
/// (endpoint → the answer's `payload`) on `today`; `None` without a live series.
pub fn live_from(payloads: &[(&str, Value)], today: NaiveDate) -> Option<NaiveDate> {
    let today = stock_analysis::time::date32(today);
    payloads
        .iter()
        .flat_map(|(endpoint, payload)| decisions::rows(endpoint, payload, "", "", 0))
        .filter(|row| {
            row.matures_on
                .is_none_or(|matures| matures >= today - LIVE_SLACK_DAYS)
        })
        .map(|row| row.event_date.unwrap_or(row.filed_on))
        .min()
        .and_then(|day| NaiveDate::from_num_days_from_ce_opt(day + 719_163))
}

/// The filings of one `list.json` page this fetcher keeps and does not hold: (receipt, name,
/// receipt day); and the page count.
pub fn wanted(payload: &Value, held: &HashSet<String>) -> (Vec<(String, String, String)>, u32) {
    let pages = payload["total_page"]
        .as_u64()
        .or_else(|| payload["total_page"].as_str().and_then(|t| t.parse().ok()))
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let mut out = Vec::new();
    for item in payload["list"].as_array().into_iter().flatten() {
        let text = |name: &str| item[name].as_str().map(str::trim).unwrap_or_default();
        let (receipt, name) = (text("rcept_no"), text("report_nm"));
        if receipt.is_empty() || !documents::is_read(name) || held.contains(&document_key(receipt))
        {
            continue;
        }
        out.push((
            receipt.to_owned(),
            name.to_owned(),
            text("rcept_dt").to_owned(),
        ));
    }
    (out, pages)
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Companies in scope.
    pub companies: usize,
    /// Requests made.
    pub calls: usize,
    /// Decision answers kept (no data included).
    pub decisions: usize,
    /// Companies with a live series.
    pub live: usize,
    /// Filings listed to fetch.
    pub listed: usize,
    /// Filings kept.
    pub documents: usize,
    /// Filings DART answered "no document" for this run (marked; not failures).
    pub no_document: usize,
    /// Filings not asked: DART answered "no document" within the week.
    pub no_document_held: usize,
    /// Failures, by why.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early.
    pub stopped: Option<String>,
    /// Companies not reached.
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

impl Run {
    /// Whether the run exits 0: no failure and no stop. DART's "no document" answers are
    /// counted, not failures.
    pub fn succeeded(&self) -> bool {
        self.failed.is_empty() && self.stopped.is_none()
    }
}

/// Reads `corps` with `key` on `today` (Seoul), at most `max_calls` requests (module doc); `now_ns`
/// stamps each entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    corps: &[String],
    held: &Held,
    max_calls: usize,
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
    let record = |key: &str, value: Value| -> Result<CacheRow, String> {
        entry("dart", key, value.to_string(), WRITER, now_ns()).map_err(|e| e.to_string())
    };
    let end = today.format("%Y%m%d").to_string();
    let mut reached = 0;
    'corps: for corp in corps {
        if run.calls >= max_calls {
            break;
        }
        reached += 1;
        // 1. The decisions.
        let mut payloads: Vec<(&str, Value)> = Vec::new();
        for (endpoint, _) in decisions::ENDPOINTS {
            let cache_key = decisions_key(corp, endpoint);
            let kept = held.decisions.get(&cache_key);
            if let Some((at, text)) = kept
                && seoul_day(*at) >= today
            {
                if let Ok(value) = serde_json::from_str::<Value>(text) {
                    payloads.push((endpoint, value["payload"].clone()));
                }
                continue;
            }
            if run.calls >= max_calls {
                break 'corps;
            }
            if run.calls > 0 {
                tokio::time::sleep(SPACING).await;
            }
            run.calls += 1;
            let url = format!("{DS005_URL}{endpoint}.json");
            let query = [
                ("crtfc_key", key),
                ("corp_code", corp.as_str()),
                ("bgn_de", FIRST_DAY),
                ("end_de", end.as_str()),
            ];
            let payload = match ask(client, &url, &query, None).await {
                Answer::Rows(payload) => payload,
                Answer::NoData | Answer::Mismatch => json!({"status": "013", "list": []}),
                Answer::Stop(why) => {
                    run.stopped = Some(why);
                    break 'corps;
                }
                Answer::Failed(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    // The last kept answer still says which series are live.
                    if let Some(value) =
                        kept.and_then(|(_, text)| serde_json::from_str::<Value>(text).ok())
                    {
                        payloads.push((endpoint, value["payload"].clone()));
                    }
                    continue;
                }
            };
            pending.push(record(
                &cache_key,
                json!({"request": {"endpoint": endpoint, "corp_code": corp,
                    "bgn_de": FIRST_DAY, "end_de": end}, "payload": payload}),
            )?);
            run.decisions += 1;
            payloads.push((endpoint, payload));
        }
        // 2. The live series' window.
        let Some(from) = live_from(&payloads, today) else {
            continue;
        };
        run.live += 1;
        // 3. The exchange filings to fetch.
        let begin = from.format("%Y%m%d").to_string();
        let mut filings: Vec<(String, String, String)> = Vec::new();
        let mut page: u32 = 1;
        loop {
            if run.calls >= max_calls {
                break 'corps;
            }
            tokio::time::sleep(SPACING).await;
            run.calls += 1;
            let page_no = page.to_string();
            let query = [
                ("crtfc_key", key),
                ("corp_code", corp.as_str()),
                ("bgn_de", begin.as_str()),
                ("end_de", end.as_str()),
                ("pblntf_ty", "I"),
                ("page_no", page_no.as_str()),
                ("page_count", PAGE_COUNT),
            ];
            match ask(client, LIST_URL, &query, None).await {
                Answer::Rows(payload) => {
                    let (found, pages) = wanted(&payload, &held.documents);
                    filings.extend(found);
                    if page >= pages {
                        break;
                    }
                    page += 1;
                }
                Answer::NoData | Answer::Mismatch => break,
                Answer::Stop(why) => {
                    run.stopped = Some(why);
                    break 'corps;
                }
                Answer::Failed(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    break;
                }
            }
        }
        let before = filings.len();
        filings.retain(|(receipt, _, _)| !no_document::fresh(&held.no_document, receipt, now_ns()));
        run.no_document_held += before - filings.len();
        run.listed += filings.len();
        // 4. Their documents.
        for (receipt, name, day) in filings {
            if run.calls >= max_calls {
                break 'corps;
            }
            tokio::time::sleep(SPACING).await;
            run.calls += 1;
            let bytes = match fetch_document(client, key, &receipt).await {
                Ok(bytes) => bytes,
                Err(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    continue;
                }
            };
            let files = match no_document::read(&bytes) {
                Document::Files(files) => files,
                Document::Missing(status) => {
                    run.no_document += 1;
                    pending.push(no_document::marker(
                        &receipt,
                        corp,
                        &name,
                        &day,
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
            let Some(file) = files.first() else {
                *run.failed
                    .entry("DISCLOSURE_DOCUMENT_EMPTY".to_owned())
                    .or_default() += 1;
                continue;
            };
            pending.push(record(
                &document_key(&receipt),
                json!({"rcept_no": receipt, "report_nm": name, "rcept_dt": day,
                    "corp_code": corp, "document": file.text, "decoded": file.decoded.code(),
                    "document_sha256": document_sha256(&bytes)}),
            )?);
            run.documents += 1;
            if pending.len() >= FLUSH {
                flush(&mut pending, &mut run)?;
            }
        }
        if pending.len() >= FLUSH {
            flush(&mut pending, &mut run)?;
        }
    }
    flush(&mut pending, &mut run)?;
    run.left = corps.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::NaiveDate;
    use serde_json::json;

    use super::{Run, document_key, live_from, wanted};

    /// The exit (11-01: 1 filing DART has no file of made the run exit 2): "no document"
    /// answers are counted and the run succeeds; a failure or a stop is not.
    #[test]
    fn no_document_answers_are_counted_and_the_run_succeeds() {
        let only_missing = Run {
            companies: 40,
            decisions: 120,
            live: 3,
            listed: 5,
            documents: 4,
            no_document: 1,
            ..Run::default()
        };
        assert!(only_missing.succeeded());
        let mut failed = only_missing.clone();
        failed
            .failed
            .insert("DISCLOSURE_DOCUMENT_EMPTY".to_owned(), 1);
        assert!(!failed.succeeded());
        let limited = Run {
            stopped: Some("DISCLOSURE_DART_MAINTENANCE".to_owned()),
            ..Run::default()
        };
        assert!(!limited.succeeded());
    }

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// The live window starts at the earliest decision of a series not matured (30 days' slack)
    /// or of unstated maturity; a company with only matured series asks nothing more.
    #[test]
    fn the_live_window_starts_at_the_earliest_live_decision() {
        let cb = json!({"list": [
            {"rcept_no": "20210310000001", "bd_tm": "3", "bddd": "2021년 03월 10일",
             "bd_mtd": "2024년 03월 10일"},
            {"rcept_no": "20230505000001", "bd_tm": "5", "bddd": "2023년 05월 05일",
             "bd_mtd": "2028년 05월 05일"},
            {"rcept_no": "20251101000001", "bd_tm": "6", "bddd": "2025년 11월 01일",
             "bd_mtd": "2030년 11월 01일"}
        ]});
        let bw = json!({"list": [
            {"rcept_no": "20220202000001", "bd_tm": "1", "bddd": "2022년 02월 02일",
             "bd_mtd": "2026년 09월 20일"}
        ]});
        let today = day("2026-10-14");
        assert_eq!(
            live_from(&[("cvbdIsDecsn", cb.clone()), ("bdwtIsDecsn", bw)], today),
            Some(day("2022-02-02")),
            "BW 1 matured 24 days ago: within the slack"
        );
        assert_eq!(
            live_from(&[("cvbdIsDecsn", cb)], today),
            Some(day("2023-05-05"))
        );
        let matured = json!({"list": [{"rcept_no": "20190101000001", "bd_tm": "1",
            "bddd": "2019년 01월 01일", "bd_mtd": "2022년 01월 01일"}]});
        assert_eq!(live_from(&[("cvbdIsDecsn", matured)], today), None);
    }

    /// A list page: the adjustment and claims filings not held; the page count as a number or
    /// text.
    #[test]
    fn a_list_page_names_the_filings_to_fetch() {
        let payload = json!({"status": "000", "total_page": "3", "list": [
            {"rcept_no": "20260728900584", "report_nm": "전환가액의조정", "rcept_dt": "20260728"},
            {"rcept_no": "20260811900863", "report_nm": "전환청구권행사", "rcept_dt": "20260811"},
            {"rcept_no": "20260811900999", "report_nm": "단일판매ㆍ공급계약체결", "rcept_dt": "20260811"},
            {"rcept_no": "20260901900690", "report_nm": "전환주식의전환청구권행사(전환우선주)", "rcept_dt": "20260901"}
        ]});
        let held: HashSet<String> = [document_key("20260728900584")].into();
        let (found, pages) = wanted(&payload, &held);
        assert_eq!(pages, 3);
        assert_eq!(
            found,
            [(
                "20260811900863".to_owned(),
                "전환청구권행사".to_owned(),
                "20260811".to_owned()
            )]
        );
    }
}
