//! `stock-filings dart-documents` (T4.1-KR): what the KR company analysis reads of each company in
//! scope ([`crate::scope`]) beside its DART list — the originals of its riskiest filings and the
//! audit opinion of its latest annual report — so `stock-analysis company-kr` reads the lakes and
//! no analysis calls DART (the retired Python producer fetched both on every analysis:
//! `load_document_html_cached`, `load_dart_structured_risk`).
//!
//! * Which: from the company's `dart_filings.v1` rows (`stock-filings dart-filings`, read once for
//!   every company — `stock_analysis::company_kr::disclosures::read_lists`), the receipts the
//!   section reads ([`document_receipts`] over the last [`LOOKBACK_DAYS`] — one rule, the
//!   assembler's), and the audit request of the latest annual report, else the latest periodic
//!   one ([`audit_report`] over `disclosures::HISTORY_DAYS`), at today's Seoul day.
//! * An original not held (`filing_documents.v1` KR of [`PARSER_REVISION`]): its `document.xml`
//!   (the IR notices' fetch, archive and decoding), at most [`MAX_FILES`] files and
//!   [`MAX_UNCOMPRESSED_BYTES`] of text, no absolute or `..` name; the filing's file
//!   ([`primary_document`] — the receipt-named one first) kept with the sha256 of the bytes
//!   received. DART's "no document" (`013` · `014`) is kept as an empty original, as the Python
//!   kept it (the analysis says `FETCH_FAILED`), so it is not asked again; a failure is counted
//!   and asked again next run.
//! * An audit answer not held (provider cache `source=dart`, the Python's key
//!   [`audit_cache_key`]): `accnutAdtorNmNdAdtOpinion.json` for the company, year and report,
//!   kept as `{"endpoint", "request", "payload"}` — the Python's record; DART's `013` (or an empty
//!   list) kept as `{"status": "013"}` (the analysis says `NO_DATA`). An answer never changes.
//! * The client is dart-statements' (timeout, retries, spacing; `020` and `800` stop the run; the
//!   key's daily limit shared); at most `--max-calls` requests a run, originals first.

use std::collections::{BTreeSet, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::company_kr::dart_metrics::{
    MAX_FILES, MAX_UNCOMPRESSED_BYTES, NO_DATA_STATUSES, PARSER_REVISION, primary_document,
};
use stock_analysis::company_kr::disclosures::{
    AUDIT_ENDPOINT, LOOKBACK_DAYS, Lists, Record, audit_cache_key, audit_report, document_receipts,
    record_of,
};
use stock_analysis::filings::{FilingDocument, document_row, put_documents};
use stock_analysis::provider_cache::{CacheRow, entry, put};
use stock_analysis::py_compat::{Dumps, PyValue};

use crate::dart_statements::{Answer, DAILY_LIMIT, SPACING, ask};
use crate::ir_notices::{ArchiveFile, document_sha256, fetch_document, read_archive};

/// The audit endpoint.
pub const AUDIT_URL: &str = "https://opendart.fss.or.kr/api/accnutAdtorNmNdAdtOpinion.json";
/// Entries written per commit.
pub const FLUSH: usize = 20;
/// The writer recorded on the kept rows.
pub const WRITER: &str = "stock_filings_dart_documents";

/// One company's wants (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Want {
    /// The corp code.
    pub corp: String,
    /// The receipts whose originals the section reads.
    pub receipts: Vec<String>,
    /// The audit request: its cache key and `(business year, report code)`; `None` = no periodic
    /// report in the history.
    pub audit: Option<(String, String, String)>,
}

/// Each company's wants from the batch's lists at `day` (Seoul, `Date32`), in `corps`' order.
pub fn wants(lists: &Lists, corps: &[String], day: i32) -> Vec<Want> {
    let as_of = stock_analysis::time::date_of(day)
        .map_or_else(String::new, |d| d.format("%Y%m%d").to_string());
    corps
        .iter()
        .map(|corp| {
            let rows = lists
                .by_corp
                .get(corp)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let history: Vec<Record> = rows.iter().filter_map(record_of).collect();
            let recent: Vec<Record> = rows
                .iter()
                .filter(|row| row.rcept_dt >= day - LOOKBACK_DAYS && row.rcept_dt <= day)
                .filter_map(record_of)
                .collect();
            let refs: Vec<&Record> = history.iter().collect();
            let audit = audit_report(&refs, &as_of).map(|report| {
                let (key, _) = audit_cache_key(corp, &report);
                (key, report.business_year, report.report_code)
            });
            Want {
                corp: corp.clone(),
                receipts: document_receipts(&recent),
                audit,
            }
        })
        .collect()
}

/// What the lakes already hold of `wants`: the receipts with an original of [`PARSER_REVISION`]
/// and the audit keys answered.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path, wants: &[Want]) -> Result<(HashSet<String>, HashSet<String>), String> {
    let receipts: Vec<String> = wants.iter().flat_map(|w| w.receipts.clone()).collect();
    let documents =
        stock_analysis::filings::get_documents(lake, "KR", &receipts, Some(PARSER_REVISION))
            .map_err(|e| format!("filing_documents: {e}"))?;
    let keys: Vec<String> = wants
        .iter()
        .filter_map(|w| w.audit.as_ref().map(|(key, _, _)| key.clone()))
        .collect();
    let answers = stock_analysis::provider_cache::get(lake, "dart", &keys)
        .map_err(|e| format!("provider_cache: {e}"))?;
    Ok((
        documents.into_keys().collect(),
        answers.into_keys().collect(),
    ))
}

/// The original of `receipt` in an archive's `files` (module doc), or why it is refused.
pub fn original(files: &[ArchiveFile], receipt: &str) -> Result<String, String> {
    if files.len() > MAX_FILES {
        return Err("DISCLOSURE_DART_DOCUMENT_TOO_MANY_FILES".to_owned());
    }
    if files.iter().map(|f| f.text.len()).sum::<usize>() > MAX_UNCOMPRESSED_BYTES {
        return Err("DISCLOSURE_DART_DOCUMENT_TOO_LARGE".to_owned());
    }
    if files.iter().any(|f| {
        f.name.starts_with('/')
            || f.name.starts_with('\\')
            || f.name.split(['/', '\\']).any(|part| part == "..")
    }) {
        return Err("DISCLOSURE_DART_DOCUMENT_UNSAFE_PATH".to_owned());
    }
    let pairs: Vec<(String, String)> = files
        .iter()
        .map(|f| (f.name.clone(), f.text.clone()))
        .collect();
    Ok(primary_document(&pairs, receipt)
        .unwrap_or_default()
        .to_owned())
}

/// Whether a `read_archive` refusal is DART's "no document" (module doc).
pub fn no_document(why: &str) -> bool {
    NO_DATA_STATUSES
        .iter()
        .any(|status| why.contains(&format!("status={status}")))
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Companies in scope.
    pub companies: usize,
    /// Originals wanted and not held.
    pub documents_wanted: usize,
    /// Audit answers wanted and not held.
    pub audits_wanted: usize,
    /// Requests made.
    pub calls: usize,
    /// Originals kept (the empty ones among them: [`Run::empty`]).
    pub documents: usize,
    /// DART had no document (kept empty).
    pub empty: usize,
    /// Audit answers kept (the `013` ones among them: [`Run::audit_no_data`]).
    pub audits: usize,
    /// DART had no audit row.
    pub audit_no_data: usize,
    /// Failures, by why.
    pub failed: std::collections::BTreeMap<String, usize>,
    /// Why the run stopped early.
    pub stopped: Option<String>,
    /// Wants not reached (the call budget, a stop).
    pub left: usize,
}

fn flush_documents(
    lake: &Path,
    pending: &mut Vec<FilingDocument>,
    now_ns: i64,
) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    put_documents(lake, std::mem::take(pending), now_ns)
        .map(|_| ())
        .map_err(|e| format!("filing_documents put: {e}"))
}

fn flush_cache(lake: &Path, pending: &mut Vec<CacheRow>, now_ns: i64) -> Result<(), String> {
    if pending.is_empty() {
        return Ok(());
    }
    put(lake, std::mem::take(pending), now_ns)
        .map(|_| ())
        .map_err(|e| format!("provider_cache put: {e}"))
}

/// Fetches what `wants` lacks (`held`) with `key`, at most `max_calls` requests (module doc);
/// `now_ns` stamps each row.
///
/// # Errors
///
/// A lake refused a write (what was written stays).
#[allow(clippy::too_many_lines)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    wants: &[Want],
    held: &(HashSet<String>, HashSet<String>),
    max_calls: usize,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let max_calls = max_calls.min(DAILY_LIMIT);
    let (held_documents, held_audits) = held;
    let documents: Vec<(&str, &str)> = {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        wants
            .iter()
            .flat_map(|w| {
                w.receipts
                    .iter()
                    .map(move |r| (w.corp.as_str(), r.as_str()))
            })
            .filter(|(_, r)| !held_documents.contains(*r) && seen.insert(*r))
            .collect()
    };
    let audits: Vec<(&str, &(String, String, String))> = wants
        .iter()
        .filter_map(|w| w.audit.as_ref().map(|a| (w.corp.as_str(), a)))
        .filter(|(_, (k, _, _))| !held_audits.contains(k))
        .collect();
    let mut run = Run {
        companies: wants.len(),
        documents_wanted: documents.len(),
        audits_wanted: audits.len(),
        ..Run::default()
    };
    let mut pending_docs: Vec<FilingDocument> = Vec::new();
    let mut pending_cache: Vec<CacheRow> = Vec::new();
    let mut reached = 0_usize;
    'documents: for (_, receipt) in &documents {
        if run.calls >= max_calls || run.stopped.is_some() {
            break;
        }
        reached += 1;
        if run.calls > 0 {
            tokio::time::sleep(SPACING).await;
        }
        run.calls += 1;
        let bytes = match fetch_document(client, key, receipt).await {
            Ok(bytes) => bytes,
            Err(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue 'documents;
            }
        };
        let text = match read_archive(&bytes) {
            Ok(files) => match original(&files, receipt) {
                Ok(text) => text,
                Err(why) => {
                    *run.failed.entry(why).or_default() += 1;
                    continue 'documents;
                }
            },
            Err(why) if no_document(&why) => {
                run.empty += 1;
                String::new()
            }
            Err(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue 'documents;
            }
        };
        let row = document_row(
            "KR",
            receipt,
            PARSER_REVISION,
            Some(document_sha256(&bytes)),
            text,
            WRITER,
            now_ns(),
        )
        .map_err(|e| e.to_string())?;
        pending_docs.push(row);
        run.documents += 1;
        if pending_docs.len() >= FLUSH {
            flush_documents(lake, &mut pending_docs, now_ns())?;
        }
    }
    flush_documents(lake, &mut pending_docs, now_ns())?;
    'audits: for (corp, (cache_key, year, code)) in &audits {
        if run.calls >= max_calls || run.stopped.is_some() {
            break;
        }
        reached += 1;
        if run.calls > 0 {
            tokio::time::sleep(SPACING).await;
        }
        run.calls += 1;
        let query = [
            ("crtfc_key", key),
            ("corp_code", *corp),
            ("bsns_year", year.as_str()),
            ("reprt_code", code.as_str()),
        ];
        let payload = match ask(client, AUDIT_URL, &query, None).await {
            Answer::Rows(value) => value,
            Answer::NoData | Answer::Mismatch => {
                run.audit_no_data += 1;
                json!({"status": "013"})
            }
            Answer::Stop(why) => {
                run.stopped = Some(why);
                break 'audits;
            }
            Answer::Failed(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue 'audits;
            }
        };
        // The request as the Python kept it beside the payload (the key's input).
        let request = {
            let mut d = stock_analysis::py_compat::PyDict::new();
            d.set("bsns_year", year.as_str());
            d.set("corp_code", *corp);
            d.set("reprt_code", code.as_str());
            let text = Dumps::WRITE_JSON.text(&PyValue::Dict(d));
            serde_json::from_str::<Value>(&text).unwrap_or(Value::Null)
        };
        let record = json!({"endpoint": AUDIT_ENDPOINT, "request": request, "payload": payload});
        pending_cache.push(
            entry("dart", cache_key, record.to_string(), WRITER, now_ns())
                .map_err(|e| e.to_string())?,
        );
        run.audits += 1;
        if pending_cache.len() >= FLUSH {
            flush_cache(lake, &mut pending_cache, now_ns())?;
        }
    }
    flush_cache(lake, &mut pending_cache, now_ns())?;
    run.left = documents.len() + audits.len() - reached;
    Ok(run)
}

/// Today's Seoul day of `now_ns` (`Date32`).
pub fn seoul_day(now_ns: i64) -> i32 {
    let day: NaiveDate = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(now_ns)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive();
    stock_analysis::time::date32(day)
}

#[cfg(test)]
mod tests {
    use stock_analysis::dart_filings::{FILING, FilingRow};

    use super::*;

    fn filing(receipt: &str, corp: &str, title: &str, day: i32) -> FilingRow {
        FilingRow {
            market: "KR".into(),
            row_kind: FILING.into(),
            row_key: receipt.into(),
            rcept_no: Some(receipt.into()),
            corp_code: Some(corp.into()),
            corp_name: None,
            stock_code: None,
            corp_cls: "Y".into(),
            report_nm: Some(title.into()),
            flr_nm: None,
            rcept_dt: day,
            rm: None,
            status: None,
            items: None,
            total: None,
            available_at_ns: 0,
            last_seen_ns: 0,
            source_revision: "opendart:/api/list.json".into(),
            collected_at_ns: 0,
        }
    }

    fn day(text: &str) -> i32 {
        stock_analysis::time::parse_date(text).expect("a date")
    }

    /// The wants are the assembler's: the window's riskiest receipts and the latest annual
    /// report's audit key; an older filing is out of the window but finds the annual report.
    #[test]
    fn the_wants_are_the_assemblers() {
        let today = day("2026-08-20");
        let mut lists = Lists::default();
        lists.by_corp.insert(
            "00126380".into(),
            vec![
                filing(
                    "20260810000010",
                    "00126380",
                    "주권매매거래정지",
                    day("2026-08-10"),
                ),
                filing(
                    "20260812000012",
                    "00126380",
                    "단일판매ㆍ공급계약체결",
                    day("2026-08-12"),
                ),
                filing(
                    "20260310000784",
                    "00126380",
                    "사업보고서 (2025.12)",
                    day("2026-03-10"),
                ),
            ],
        );
        let corps = vec!["00126380".to_string(), "00999999".to_string()];
        let w = wants(&lists, &corps, today);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].receipts, ["20260810000010", "20260812000012"]);
        let (key, year, code) = w[0].audit.clone().expect("an audit want");
        assert!(key.starts_with("structured_accnutAdtorNmNdAdtOpinion_"));
        assert_eq!((year.as_str(), code.as_str()), ("2025", "11011"));
        assert!(w[1].receipts.is_empty() && w[1].audit.is_none());
    }

    /// The archive rules: the receipt's file, the caps, unsafe names refused; DART's no-document
    /// statuses known.
    #[test]
    fn the_archive_rules() {
        let file = |name: &str, text: &str| ArchiveFile {
            name: name.into(),
            text: text.into(),
            decoded: crate::ir_notices::Decoded::Utf8,
        };
        let files = vec![
            file("20260810000010.xml", "본문"),
            file("attachment.xml", &"첨부".repeat(100)),
        ];
        assert_eq!(original(&files, "20260810000010").as_deref(), Ok("본문"));
        assert_eq!(
            original(&[file("../x.xml", "x")], "20260810000010"),
            Err("DISCLOSURE_DART_DOCUMENT_UNSAFE_PATH".to_owned())
        );
        let many: Vec<ArchiveFile> = (0..31).map(|i| file(&format!("{i}.xml"), "x")).collect();
        assert!(original(&many, "20260810000010").is_err());
        assert_eq!(
            original(&[file("a.jpg", "x")], "20260810000010").as_deref(),
            Ok("")
        );
        assert!(no_document("DISCLOSURE_DART_DOCUMENT_STATUS{status=013}"));
        assert!(!no_document("DISCLOSURE_DART_DOCUMENT_STATUS{status=020}"));
    }
}
