//! `stock-filings dart-company` (company_analysis KR port, T4.1-KR — KR map §2.1/§3): the OpenDART
//! company profile (`company.json`: 대표·법인구분·주소·설립일·홈페이지·IR·업종코드·결산월) of the KR
//! instruments in scope ([`crate::scope`]: the runner's interest, the requested ones and the stored
//! analyses — the ownership job's scope file), into the analysis lake's provider cache
//! (`source=dart`, `company_<corp_code>`), for `stock-analysis company-kr`'s identity and
//! `stock-surface kr-company-news`'s search name.
//!
//! * The record is the retired Python producer's (`load_company_profile_cached`): `{"cache_date":
//!   YYYYMMDD (Seoul), "corp_code", "payload": <the answer verbatim>}` — the readers already parse
//!   that shape. A profile changes rarely: a company is asked when it has no entry or its entry was
//!   written more than [`REFRESH_DAYS`] days ago, never-asked first, then the oldest
//!   ([`plan`]) — so the daily job asks about a thirtieth of the scope.
//! * Status `000` = the profile; `013` (no data) is kept too (`payload.status = "013"`), so the
//!   month's ask is known and not repeated; `020` (the key's limit) and `800` (maintenance) stop the
//!   run; any other failure is counted and not written.
//! * The client is dart-statements' (timeout, retries, spacing; the key's daily limit shared).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use serde_json::{Value, json};
use stock_analysis::provider_cache::{CacheRow, entries, entry, put};

use crate::dart_statements::{Answer, DAILY_LIMIT, RETRIES, RETRY_PAUSE, SPACING};

/// The endpoint.
pub const URL: &str = "https://opendart.fss.or.kr/api/company.json";
/// An entry older than this many days is asked again.
pub const REFRESH_DAYS: i64 = 30;
/// The cache entries written per put.
pub const FLUSH: usize = 200;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_dart_company";

const DAY_NS: i64 = 86_400_000_000_000;

/// The cache key of a company's profile.
pub fn key(corp: &str) -> String {
    format!("company_{corp}")
}

/// The held profiles: key → when written (UTC ns).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashMap<String, i64>, String> {
    let mut out = HashMap::new();
    for row in entries(lake, "dart", "company") {
        let row = row.map_err(|e| format!("provider_cache company: {e}"))?;
        out.insert(row.cache_key, row.written_at_ns);
    }
    Ok(out)
}

/// The companies to ask at `now_ns` (module doc): never asked first, then the oldest entry.
pub fn plan(corps: &BTreeSet<String>, held: &HashMap<String, i64>, now_ns: i64) -> Vec<String> {
    let mut due: Vec<(Option<i64>, &String)> = corps
        .iter()
        .filter_map(|corp| match held.get(&key(corp)) {
            None => Some((None, corp)),
            Some(at) if now_ns - *at > REFRESH_DAYS * DAY_NS => Some((Some(*at), corp)),
            Some(_) => None,
        })
        .collect();
    due.sort();
    due.into_iter().map(|(_, corp)| corp.clone()).collect()
}

/// What an answer's body says (the profile has no `list`, so dart-statements' reader does not fit).
pub fn read_company(body: &str) -> Answer {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return Answer::Failed("DISCLOSURE_DART_COMPANY_JSON".to_owned());
    };
    match value["status"].as_str() {
        Some("000") => Answer::Rows(value),
        Some("013") => Answer::NoData,
        Some("020") => Answer::Stop("DISCLOSURE_DART_LIMIT".to_owned()),
        Some("800") => Answer::Stop("DISCLOSURE_DART_MAINTENANCE".to_owned()),
        Some(status) => Answer::Failed(format!("DISCLOSURE_DART_STATUS{{status={status}}}")),
        None => Answer::Failed("DISCLOSURE_DART_COMPANY_JSON".to_owned()),
    }
}

async fn fetch(client: &reqwest::Client, key: &str, corp: &str) -> Answer {
    let query = [("crtfc_key", key), ("corp_code", corp)];
    let mut last = String::new();
    for attempt in 0..=RETRIES {
        if attempt > 0 {
            tokio::time::sleep(RETRY_PAUSE * attempt).await;
        }
        let response = match client.get(URL).query(&query).send().await {
            Ok(response) => response,
            Err(error) => {
                last = "DISCLOSURE_DART_COMPANY_TRANSPORT".to_owned();
                crate::transport::log(&last, error);
                continue;
            }
        };
        let status = response.status();
        if status.is_server_error() {
            last = format!("DISCLOSURE_DART_COMPANY_HTTP{{status={}}}", status.as_u16());
            continue;
        }
        if !status.is_success() {
            return Answer::Failed(format!(
                "DISCLOSURE_DART_COMPANY_HTTP{{status={}}}",
                status.as_u16()
            ));
        }
        match response.text().await {
            Ok(body) => return read_company(&body),
            Err(error) => {
                last = "DISCLOSURE_DART_COMPANY_TRANSPORT".to_owned();
                crate::transport::log(&last, error);
            }
        }
    }
    Answer::Failed(last)
}

/// The Seoul day of `ns` as `YYYYMMDD` (`cache_date`).
pub fn cache_date(ns: i64) -> String {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .format("%Y%m%d")
        .to_string()
}

/// The cache record of `corp`'s answer `payload` (module doc).
pub fn record(corp: &str, payload: Value, at_ns: i64) -> Value {
    json!({"cache_date": cache_date(at_ns), "corp_code": corp, "payload": payload})
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Companies planned.
    pub planned: usize,
    /// Requests made.
    pub calls: usize,
    /// Profiles kept.
    pub profiles: usize,
    /// No-data answers kept.
    pub no_data: usize,
    /// Requests that failed, by why.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early (the limit, maintenance).
    pub stopped: Option<String>,
    /// Companies not reached (the call budget, a stop).
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

/// Asks `corps` in order, at most `max_calls`, writing every [`FLUSH`] entries.
///
/// # Errors
///
/// The lake refused a put.
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    corps: &[String],
    max_calls: usize,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let max_calls = max_calls.min(DAILY_LIMIT);
    let mut run = Run {
        planned: corps.len(),
        ..Run::default()
    };
    let mut pending: Vec<CacheRow> = Vec::new();
    let flush = |pending: &mut Vec<CacheRow>, run: &mut Run| -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        let rows = std::mem::take(pending);
        let count = rows.len();
        put(lake, rows, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
        run.written += count;
        Ok(())
    };
    let mut reached = 0;
    for corp in corps {
        if run.calls >= max_calls {
            break;
        }
        reached += 1;
        if run.calls > 0 {
            tokio::time::sleep(SPACING).await;
        }
        run.calls += 1;
        let payload = match fetch(client, key, corp).await {
            Answer::Rows(payload) => {
                run.profiles += 1;
                payload
            }
            Answer::NoData | Answer::Mismatch => {
                run.no_data += 1;
                json!({"status": "013", "message": "조회된 데이타가 없습니다."})
            }
            Answer::Stop(why) => {
                run.stopped = Some(why);
                break;
            }
            Answer::Failed(why) => {
                *run.failed.entry(why).or_default() += 1;
                continue;
            }
        };
        let at = now_ns();
        let row = entry(
            "dart",
            &self::key(corp),
            record(corp, payload, at).to_string(),
            WRITER,
            at,
        )
        .map_err(|e| e.to_string())?;
        pending.push(row);
        if pending.len() >= FLUSH {
            flush(&mut pending, &mut run)?;
        }
    }
    flush(&mut pending, &mut run)?;
    run.left = corps.len() - reached + usize::from(run.stopped.is_some());
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_asks_the_never_asked_then_the_oldest_past_the_month() {
        let now = 1_792_000_000_000_000_000;
        let corps: BTreeSet<String> = ["00000001", "00000002", "00000003", "00000004"]
            .into_iter()
            .map(String::from)
            .collect();
        let held: HashMap<String, i64> = [
            (key("00000001"), now - 40 * DAY_NS),
            (key("00000002"), now - 5 * DAY_NS),
            (key("00000004"), now - 31 * DAY_NS),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            plan(&corps, &held, now),
            vec![
                "00000003".to_string(),
                "00000001".to_string(),
                "00000004".to_string()
            ]
        );
    }

    #[test]
    fn the_answer_and_the_record_keep_the_python_shape() {
        assert!(matches!(
            read_company(r#"{"status":"000","stock_name":"삼성전자"}"#),
            Answer::Rows(_)
        ));
        assert_eq!(read_company(r#"{"status":"013"}"#), Answer::NoData);
        assert!(matches!(
            read_company(r#"{"status":"020"}"#),
            Answer::Stop(_)
        ));
        assert!(matches!(read_company("<html>"), Answer::Failed(_)));
        // 2026-10-15T16:00:00Z = 2026-10-16 01:00 KST.
        let rec = record(
            "00126380",
            json!({"status": "000"}),
            1_792_080_000_000_000_000,
        );
        assert_eq!(rec["cache_date"], "20261016");
        assert_eq!(rec["corp_code"], "00126380");
        assert_eq!(rec["payload"]["status"], "000");
    }
}
