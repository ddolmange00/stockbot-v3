//! `stock-filings dart-risk` (RPT-N6 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the risk section of each KR instrument in scope ([`crate::scope`]: the runner's
//! interest and the requested ones), into the analysis lake's provider cache (`source=dart`,
//! `riskdoc_<rcept_no>`) for `stock-analysis risk-factors --market KR`.
//!
//! * Per company, OpenDART `list.json` (final reports only, newest first, page after page until
//!   found): the issue filings (`pblntf_ty=C`) of the [`REGISTRATION_DAYS`] back — the latest
//!   증권신고서(지분증권) or 증권신고서(채무증권), a correction being its own, later receipt. When
//!   none (or its document has no 투자위험요소), the periodic filings (`pblntf_ty=A`) of the
//!   [`ANNUAL_DAYS`] back — the latest 사업보고서.
//! * The chosen filing, when the cache does not hold it: its `document.xml` (the IR notices'
//!   fetch, archive and decoding); the section cut from the first file that has it
//!   (`stock_analysis::risk_factors::kr_section` — 투자위험요소, 위험관리및파생거래), kept alone
//!   as `riskdoc_<rcept_no>`: `rcept_no`, `report_nm`, `rcept_dt`, `corp_code`, `section`,
//!   `region`, `decoded`, `document_sha256` (of the bytes received). A filing never changes.
//! * The lists are asked every run (a filing can come any day); a held filing is not fetched
//!   again.
//! * A chosen filing whose `document.xml` DART answers "no document" (`013` · `014`,
//!   [`crate::dart_no_document`]) has no section to read, as one without the section: counted
//!   `no_document` (not a failure, not a non-zero exit), marked `nodoc_<rcept_no>` (not asked
//!   again for a week — `no_document_held`), and the next place is read (a 증권신고서 without a
//!   file falls to the 사업보고서).
//! * The client is dart-statements' (timeout, retries, spacing; status `020` and `800` stop the
//!   run; the key's daily limit shared).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};
use stock_analysis::risk_factors::{
    ANNUAL_DAYS, INVESTMENT_RISKS_TITLE, REGISTRATION_DAYS, RISK_MANAGEMENT_TITLE,
    SECTION_INVESTMENT_RISKS, SECTION_RISK_MANAGEMENT, kr_section,
};

use crate::dart_no_document::{self as no_document, Document};
use crate::dart_statements::{Answer, DAILY_LIMIT, SPACING, ask};
use crate::ir_notices::{document_sha256, fetch_document};

/// The filings' list.
pub const LIST_URL: &str = "https://opendart.fss.or.kr/api/list.json";
/// The list's rows per page (OpenDART's limit).
pub const PAGE_COUNT: &str = "100";
/// The pages read per list (a securities firm files hundreds of derivative-linked
/// 증권신고서 a year; its own equity or debt filing is past them, newest first).
pub const MAX_PAGES: u32 = 20;
/// The cache entries written per commit.
pub const FLUSH: usize = 20;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_dart_risk";

/// The cache key of a kept section.
pub fn key(receipt: &str) -> String {
    format!("riskdoc_{receipt}")
}

/// What the cache holds.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// The kept sections' keys.
    pub sections: HashSet<String>,
    /// The receipts DART answered "no document" for: receipt → when marked
    /// ([`crate::dart_no_document::held`]).
    pub no_document: HashMap<String, i64>,
}

/// What the cache holds.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<Held, String> {
    let mut out = Held::default();
    for bucket in 0..buckets_of("riskdoc") {
        let partition = format!("source=dart/kind=riskdoc/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        out.sections
            .extend(rows.into_iter().map(|row| row.cache_key));
    }
    out.no_document = no_document::held(lake)?;
    Ok(out)
}

/// A filing's listed name without its bracketed tags (`[기재정정]증권신고서(지분증권)` →
/// `증권신고서(지분증권)`).
pub fn bare_name(name: &str) -> &str {
    let mut rest = name.trim();
    while let Some(after) = rest.strip_prefix('[') {
        let Some(close) = after.find(']') else {
            break;
        };
        rest = after[close + 1..].trim_start();
    }
    rest
}

/// Whether a listed name is a 증권신고서 of equity or debt (not a derivative-linked one, a merger,
/// or a notice about one).
pub fn is_registration(name: &str) -> bool {
    let bare = bare_name(name);
    (bare.starts_with("증권신고서(지분증권)") || bare.starts_with("증권신고서(채무증권)"))
        && !["효력", "요구", "철회"]
            .iter()
            .any(|word| bare.contains(word))
}

/// Whether a listed name is a 사업보고서.
pub fn is_annual(name: &str) -> bool {
    bare_name(name).starts_with("사업보고서")
}

/// One filing a list names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// `rcept_no`.
    pub receipt: String,
    /// `report_nm`, as listed.
    pub name: String,
    /// `rcept_dt` (YYYYMMDD).
    pub day: String,
}

/// The latest filing (by receipt) of one list page that `wanted` names, and the page count.
pub fn latest(payload: &Value, wanted: fn(&str) -> bool) -> (Option<Listed>, u32) {
    let pages = payload["total_page"]
        .as_u64()
        .or_else(|| payload["total_page"].as_str().and_then(|t| t.parse().ok()))
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(1);
    let found = payload["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let text = |name: &str| item[name].as_str().map(str::trim).unwrap_or_default();
            let (receipt, name) = (text("rcept_no"), text("report_nm"));
            (!receipt.is_empty() && wanted(name)).then(|| Listed {
                receipt: receipt.to_owned(),
                name: name.to_owned(),
                day: text("rcept_dt").to_owned(),
            })
        })
        .max_by(|a, b| a.receipt.cmp(&b.receipt));
    (found, pages)
}

/// A place a company's risks are read from: (the DART filing kind, the days back, the filings it
/// reads, the section title, the section name).
type Step = (
    &'static str,
    i32,
    fn(&str) -> bool,
    &'static str,
    &'static str,
);

/// The two places a company's risks are read from, in order.
const STEPS: [Step; 2] = [
    (
        "C",
        REGISTRATION_DAYS,
        is_registration,
        INVESTMENT_RISKS_TITLE,
        SECTION_INVESTMENT_RISKS,
    ),
    (
        "A",
        ANNUAL_DAYS,
        is_annual,
        RISK_MANAGEMENT_TITLE,
        SECTION_RISK_MANAGEMENT,
    ),
];

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Companies in scope.
    pub companies: usize,
    /// Requests made.
    pub calls: usize,
    /// Companies whose section the cache already held.
    pub held: usize,
    /// Sections kept.
    pub kept: usize,
    /// Documents without the section looked for.
    pub no_section: usize,
    /// Filings DART answered "no document" for this run (marked; not failures).
    pub no_document: usize,
    /// Filings not asked: DART answered "no document" within the week.
    pub no_document_held: usize,
    /// Companies with neither filing in its window.
    pub none: usize,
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
    let end = today.format("%Y%m%d").to_string();
    let mut reached = 0;
    'corps: for corp in corps {
        if run.calls >= max_calls {
            break;
        }
        reached += 1;
        let mut found_any = false;
        'steps: for (kind, days, wanted, title, section) in STEPS {
            // 1. The latest filing of the step's window.
            let begin = (today - chrono::Duration::days(i64::from(days)))
                .format("%Y%m%d")
                .to_string();
            let mut chosen: Option<Listed> = None;
            let mut page: u32 = 1;
            loop {
                if run.calls >= max_calls {
                    break 'corps;
                }
                if run.calls > 0 {
                    tokio::time::sleep(SPACING).await;
                }
                run.calls += 1;
                let page_no = page.to_string();
                let query = [
                    ("crtfc_key", key),
                    ("corp_code", corp.as_str()),
                    ("bgn_de", begin.as_str()),
                    ("end_de", end.as_str()),
                    ("pblntf_ty", kind),
                    ("last_reprt_at", "Y"),
                    ("sort", "date"),
                    ("sort_mth", "desc"),
                    ("page_no", page_no.as_str()),
                    ("page_count", PAGE_COUNT),
                ];
                match ask(client, LIST_URL, &query, None).await {
                    Answer::Rows(payload) => {
                        let (found, pages) = latest(&payload, wanted);
                        if found.is_some() {
                            chosen = found;
                            break;
                        }
                        if page >= pages.min(MAX_PAGES) {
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
                        // Not knowing the newest filing, an older section is not read either.
                        continue 'corps;
                    }
                }
            }
            let Some(filing) = chosen else {
                continue 'steps;
            };
            found_any = true;
            if held.sections.contains(&self::key(&filing.receipt)) {
                run.held += 1;
                break 'steps;
            }
            if no_document::fresh(&held.no_document, &filing.receipt, now_ns()) {
                run.no_document_held += 1;
                continue 'steps;
            }
            // 2. Its document, the section cut.
            if run.calls >= max_calls {
                break 'corps;
            }
            tokio::time::sleep(SPACING).await;
            run.calls += 1;
            let bytes = match fetch_document(client, key, &filing.receipt).await {
                Ok(bytes) => bytes,
                Err(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    continue 'corps;
                }
            };
            let files = match no_document::read(&bytes) {
                Document::Files(files) => files,
                Document::Missing(status) => {
                    run.no_document += 1;
                    pending.push(no_document::marker(
                        &filing.receipt,
                        corp,
                        &filing.name,
                        &filing.day,
                        status,
                        WRITER,
                        now_ns(),
                    )?);
                    continue 'steps;
                }
                Document::Failed(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    continue 'corps;
                }
            };
            let Some((region, decoded)) = files.iter().find_map(|file| {
                kr_section(&file.text, title).map(|region| (region.to_owned(), file.decoded))
            }) else {
                run.no_section += 1;
                continue 'steps;
            };
            pending.push(
                entry(
                    "dart",
                    &self::key(&filing.receipt),
                    json!({"rcept_no": filing.receipt, "report_nm": filing.name,
                        "rcept_dt": filing.day, "corp_code": corp, "section": section,
                        "region": region, "decoded": decoded.code(),
                        "document_sha256": document_sha256(&bytes)})
                    .to_string(),
                    WRITER,
                    now_ns(),
                )
                .map_err(|e| e.to_string())?,
            );
            run.kept += 1;
            if pending.len() >= FLUSH {
                let rows = std::mem::take(&mut pending);
                run.written += rows.len();
                put(lake, rows, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
            }
            break 'steps;
        }
        run.none += usize::from(!found_any);
    }
    if !pending.is_empty() {
        run.written += pending.len();
        put(lake, pending, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    run.left = corps.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{Listed, Run, bare_name, is_annual, is_registration, latest};

    /// The exit (11-01: 4 filings DART has no file of made the run exit 2): "no document"
    /// answers are counted and the run succeeds; a failure or a stop is not.
    #[test]
    fn no_document_answers_are_counted_and_the_run_succeeds() {
        let only_missing = Run {
            companies: 40,
            held: 30,
            kept: 6,
            no_document: 4,
            ..Run::default()
        };
        assert!(only_missing.succeeded());
        let mut failed = only_missing.clone();
        failed
            .failed
            .insert("DISCLOSURE_DART_DOCUMENT_TRANSPORT".to_owned(), 1);
        assert!(!failed.succeeded());
        let limited = Run {
            stopped: Some("DISCLOSURE_DART_LIMIT".to_owned()),
            ..Run::default()
        };
        assert!(!limited.succeeded());
    }

    /// A filing's name: bracketed tags removed; a registration is equity or debt, not a
    /// derivative-linked one or a notice; an annual report is a 사업보고서 only.
    #[test]
    fn the_filings_read_are_named() {
        assert_eq!(
            bare_name("[기재정정][첨부추가]증권신고서(지분증권)"),
            "증권신고서(지분증권)"
        );
        assert_eq!(bare_name("사업보고서 (2025.12)"), "사업보고서 (2025.12)");
        assert!(is_registration("증권신고서(채무증권)"));
        assert!(is_registration("[발행조건확정]증권신고서(지분증권)"));
        assert!(!is_registration("증권신고서(파생결합증권)"));
        assert!(!is_registration("증권신고서(합병)"));
        assert!(!is_registration("정정신고서제출요구"));
        assert!(!is_registration("투자설명서(지분증권)"));
        assert!(is_annual("[기재정정]사업보고서 (2025.12)"));
        assert!(!is_annual("반기보고서 (2026.06)"));
    }

    /// A list page names the latest wanted filing by receipt (corrections are later receipts);
    /// the page count as a number or text.
    #[test]
    fn a_list_page_names_the_latest_wanted_filing() {
        let payload = json!({"status": "000", "total_page": "2", "list": [
            {"rcept_no": "20260818000282", "report_nm": "[기재정정]증권신고서(지분증권)", "rcept_dt": "20260818"},
            {"rcept_no": "20260820000100", "report_nm": "증권신고서(파생결합증권)", "rcept_dt": "20260820"},
            {"rcept_no": "20260801000017", "report_nm": "증권신고서(지분증권)", "rcept_dt": "20260801"}
        ]});
        let (found, pages) = latest(&payload, is_registration);
        assert_eq!(pages, 2);
        assert_eq!(
            found,
            Some(Listed {
                receipt: "20260818000282".to_owned(),
                name: "[기재정정]증권신고서(지분증권)".to_owned(),
                day: "20260818".to_owned(),
            })
        );
        assert_eq!(latest(&payload, is_annual), (None, 2));
    }
}
