//! The OpenDART reports the full statements read (RPT-N1, `stock-analysis statements --market KR`):
//! `fnlttSinglAcntAll` (단일회사 전체 재무제표) and `tesstkAcqsDspsSttus` (자기주식 취득 및 처분 현황)
//! of the reports the analysis lake's provider cache lacks, into that cache (`provider_cache.v1`
//! `source=dart`) under the keys the statements producer reads — `financial_<corp>_<year>_<reprt>_
//! <CFS|OFS>` (the Python loader's, `request` + `payload` verbatim) and
//! `treasury_<corp>_<year>_<reprt>`.
//!
//! * What is asked ([`plan`]): every KR filer with an instrument (`opendart_corp_code` reference
//!   rows) and every report of the business years from [`FIRST_YEAR`] whose statutory deadline
//!   passed (a quarter's end + 45 days, the year's + 90 — 자본시장법 §159·§160, by the filer's
//!   fiscal month), newest deadline first — the recent quarters (the TTM, the YoY) before the
//!   history. A report the cache holds is not asked again.
//! * A financial report: consolidated (`CFS`) first, separate (`OFS`) when DART has no
//!   consolidated one. An answer is kept only when it is the report asked — every row's
//!   `reprt_code` and `bsns_year` (DART may answer another report for one not filed; the Python
//!   loader's rule) — and holds rows.
//! * No data (`013`), or another report: nothing goes under the report's key (the Python loader
//!   would read it as the report); an `asked_<financial|treasury>_<corp>_<year>_<reprt>` entry
//!   (kind `asked`) records the ask so the next run does not ask it again for
//!   [`RETRY_NO_DATA_DAYS`] — and never again once it was asked more than a year after the
//!   deadline (settled absence: an OFS-only filer's CFS, a year before a listing).
//! * A treasury report's answer is kept as it is, a table of `-` included (the producer reads it
//!   as not stated).
//! * The source: [`TIMEOUT`] per request (a large filer's answer took over 60 s, lead 6e
//!   2026-10-14), [`RETRIES`] retries of a transport failure, [`SPACING`] between requests, at most
//!   [`DAILY_LIMIT`] requests a run; status `020` (the limit) and `800` (maintenance) stop the run
//!   — what was read is kept.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::fiscal_calendar::period_end;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};
use stock_analysis::statements::kr::{ReportKind, key_parts, treasury_key};

/// The full statements' endpoint.
pub const FS_URL: &str = "https://opendart.fss.or.kr/api/fnlttSinglAcntAll.json";
/// The treasury-stock report's endpoint.
pub const TREASURY_URL: &str = "https://opendart.fss.or.kr/api/tesstkAcqsDspsSttus.json";
/// OpenDART's request limit per key and day — the guide's status `020` ("요청 제한을
/// 초과하였습니다. 일반적으로는 20,000건 이상의 요청에 대하여 이 에러 메시지가 발생", read
/// 2026-10-14 on the `fnlttSinglAcntAll` guide): a run asks at most this many (the key's other
/// users — the DART poll, the IR notices — share it: the schedule's `--max-calls` leaves them room).
pub const DAILY_LIMIT: usize = 20_000;
/// One request's timeout.
pub const TIMEOUT: Duration = Duration::from_secs(240);
/// Retries of a transport failure or a server error, the n-th after `n ×` [`RETRY_PAUSE`].
pub const RETRIES: u32 = 2;
/// The pause before a retry.
pub const RETRY_PAUSE: Duration = Duration::from_secs(10);
/// The pause between requests.
pub const SPACING: Duration = Duration::from_millis(150);
/// The first business year asked (the cache's annual history starts there).
pub const FIRST_YEAR: i32 = 2019;
/// A quarter's statutory deadline after its end, days.
pub const QUARTER_DUE_DAYS: i64 = 45;
/// The year's statutory deadline after its end, days.
pub const ANNUAL_DUE_DAYS: i64 = 90;
/// A report asked without an answer is asked again after this many days.
pub const RETRY_NO_DATA_DAYS: i64 = 30;
/// An ask this long after the deadline without an answer settles the absence.
pub const SETTLED_AFTER_DAYS: i64 = 365;
/// The cache entries written per commit.
pub const FLUSH: usize = 200;
/// The writer recorded on the cache entries.
pub const WRITER: &str = "stock_filings_dart_statements";

/// A report's code.
pub fn report_code(kind: ReportKind) -> &'static str {
    match kind {
        ReportKind::Q1 => "11013",
        ReportKind::Half => "11012",
        ReportKind::Q3 => "11014",
        ReportKind::Annual => "11011",
    }
}

/// The asked entry's key of a report (`financial` | `treasury`).
pub fn asked_key(what: &str, corp: &str, year: i32, kind: ReportKind) -> String {
    format!("asked_{what}_{corp}_{year}_{}", report_code(kind))
}

/// What the cache holds.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// The financial reports held (either scope).
    pub financial: HashSet<(String, i32, ReportKind)>,
    /// The treasury reports held.
    pub treasury: HashSet<(String, i32, ReportKind)>,
    /// The asked entries and when they were asked (UTC ns).
    pub asked: HashMap<String, i64>,
}

/// The keys of every partition of a cache kind.
fn keys_of(lake: &Path, kind: &str) -> Result<Vec<CacheRow>, String> {
    let mut out = Vec::new();
    for bucket in 0..buckets_of(kind) {
        let partition = format!("source=dart/kind={kind}/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        out.extend(rows.into_iter().map(|mut row| {
            row.record = String::new();
            row
        }));
    }
    Ok(out)
}

/// What the cache holds (every financial, treasury and asked partition read once, the records
/// dropped as read).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<Held, String> {
    let mut held = Held::default();
    for row in keys_of(lake, "financial")? {
        if let Some((corp, year, kind, _)) = key_parts(&row.cache_key) {
            held.financial.insert((corp, year, kind));
        }
    }
    for row in keys_of(lake, "treasury")? {
        let mut parts = row.cache_key.split('_').skip(1);
        if let (Some(corp), Some(year), Some(kind)) = (
            parts.next(),
            parts.next().and_then(|y| y.parse::<i32>().ok()),
            parts.next().and_then(ReportKind::of),
        ) {
            held.treasury.insert((corp.to_owned(), year, kind));
        }
    }
    for row in keys_of(lake, "asked")? {
        held.asked.insert(row.cache_key, row.written_at_ns);
    }
    Ok(held)
}

/// One report to ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// Its statutory deadline.
    pub due: NaiveDate,
    /// The corp code.
    pub corp: String,
    /// The business year.
    pub year: i32,
    /// The report.
    pub kind: ReportKind,
    /// Its full statements are to be asked.
    pub statements: bool,
    /// Its treasury report is to be asked.
    pub treasury: bool,
}

/// Whether an asked entry still stands (module doc).
pub(crate) fn asked_stands(asked_at_ns: Option<i64>, due: NaiveDate, today: NaiveDate) -> bool {
    let Some(at) = asked_at_ns else {
        return false;
    };
    let asked = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(at).date_naive();
    (today - asked).num_days() < RETRY_NO_DATA_DAYS || (asked - due).num_days() > SETTLED_AFTER_DAYS
}

/// The reports to ask (module doc): of `filers` (corp code → fiscal month), newest deadline first.
pub fn plan(filers: &BTreeMap<String, u32>, held: &Held, today: NaiveDate) -> Vec<Ask> {
    let mut out = Vec::new();
    for (corp, fiscal_month) in filers {
        for year in FIRST_YEAR..=today.year() {
            for kind in [
                ReportKind::Q1,
                ReportKind::Half,
                ReportKind::Q3,
                ReportKind::Annual,
            ] {
                let Some(end) = period_end("KR", year, kind.quarter(), *fiscal_month) else {
                    continue;
                };
                let days = if kind == ReportKind::Annual {
                    ANNUAL_DUE_DAYS
                } else {
                    QUARTER_DUE_DAYS
                };
                let due = end + chrono::Duration::days(days);
                if due > today {
                    continue;
                }
                let report = (corp.clone(), year, kind);
                let statements = !held.financial.contains(&report)
                    && !asked_stands(
                        held.asked
                            .get(&asked_key("financial", corp, year, kind))
                            .copied(),
                        due,
                        today,
                    );
                let treasury = !held.treasury.contains(&report)
                    && !asked_stands(
                        held.asked
                            .get(&asked_key("treasury", corp, year, kind))
                            .copied(),
                        due,
                        today,
                    );
                if statements || treasury {
                    out.push(Ask {
                        due,
                        corp: corp.clone(),
                        year,
                        kind,
                        statements,
                        treasury,
                    });
                }
            }
        }
    }
    out.sort_by(|a, b| {
        (std::cmp::Reverse(a.due), &a.corp, a.year, a.kind).cmp(&(
            std::cmp::Reverse(b.due),
            &b.corp,
            b.year,
            b.kind,
        ))
    });
    out
}

/// One answer of OpenDART.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The report asked, with rows: the response verbatim.
    Rows(Value),
    /// No data (`013`).
    NoData,
    /// Rows of another report than the one asked.
    Mismatch,
    /// The request limit (`020`) or maintenance (`800`): the run stops.
    Stop(String),
    /// Anything else, with why.
    Failed(String),
}

/// What an answer's body says, for a request of `year`/`reprt` (`None` = no report check).
pub fn read_answer(body: &str, report: Option<(i32, &str)>) -> Answer {
    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return Answer::Failed("DISCLOSURE_DART_STATEMENTS_JSON".to_owned());
    };
    match value["status"].as_str() {
        Some("000") => {}
        Some("013") => return Answer::NoData,
        Some("020") => return Answer::Stop("DISCLOSURE_DART_LIMIT".to_owned()),
        Some("800") => return Answer::Stop("DISCLOSURE_DART_MAINTENANCE".to_owned()),
        Some(status) => {
            return Answer::Failed(format!("DISCLOSURE_DART_STATUS{{status={status}}}"));
        }
        None => return Answer::Failed("DISCLOSURE_DART_STATEMENTS_JSON".to_owned()),
    }
    let Some(rows) = value["list"].as_array().filter(|rows| !rows.is_empty()) else {
        return Answer::NoData;
    };
    if let Some((year, reprt)) = report {
        let other = rows.iter().any(|row| {
            row["reprt_code"].as_str().is_some_and(|code| code != reprt)
                || row["bsns_year"]
                    .as_str()
                    .is_some_and(|y| y != year.to_string())
        });
        if other {
            return Answer::Mismatch;
        }
    }
    Answer::Rows(value)
}

/// Asks one endpoint (module doc's retries); `report` = the financial report check.
pub(crate) async fn ask(
    client: &reqwest::Client,
    url: &str,
    query: &[(&str, &str)],
    report: Option<(i32, &str)>,
) -> Answer {
    let mut last = String::new();
    for attempt in 0..=RETRIES {
        if attempt > 0 {
            tokio::time::sleep(RETRY_PAUSE * attempt).await;
        }
        let response = match client.get(url).query(query).send().await {
            Ok(response) => response,
            Err(error) => {
                last = "DISCLOSURE_DART_STATEMENTS_TRANSPORT".to_owned();
                crate::transport::log(&last, error);
                continue;
            }
        };
        let status = response.status();
        if status.is_server_error() {
            last = format!(
                "DISCLOSURE_DART_STATEMENTS_HTTP{{status={}}}",
                status.as_u16()
            );
            continue;
        }
        if !status.is_success() {
            return Answer::Failed(format!(
                "DISCLOSURE_DART_STATEMENTS_HTTP{{status={}}}",
                status.as_u16()
            ));
        }
        match response.text().await {
            Ok(body) => return read_answer(&body, report),
            Err(error) => {
                last = "DISCLOSURE_DART_STATEMENTS_TRANSPORT".to_owned();
                crate::transport::log(&last, error);
            }
        }
    }
    Answer::Failed(last)
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Reports planned.
    pub planned: usize,
    /// Requests made.
    pub calls: usize,
    /// Financial reports kept, by scope.
    pub financial: BTreeMap<&'static str, usize>,
    /// Treasury reports kept.
    pub treasury: usize,
    /// Asks recorded without an answer (`013` both scopes, or another report), by what.
    pub asked: BTreeMap<&'static str, usize>,
    /// Requests that failed, by why.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early (the limit, maintenance).
    pub stopped: Option<String>,
    /// Reports not reached (the call budget, a stop).
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

/// Asks `asks` with `key` (at most `max_calls` requests, no report started at or past
/// `deadline_ns` — `DEADLINE`), writing each answer into the cache of `lake` (module doc). `now_ns`
/// stamps each entry.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    asks: &[Ask],
    max_calls: usize,
    deadline_ns: Option<i64>,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let max_calls = max_calls.min(DAILY_LIMIT);
    let mut run = Run {
        planned: asks.len(),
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
    let record = |key: &str, value: Value, at: i64| -> Result<CacheRow, String> {
        entry("dart", key, value.to_string(), WRITER, at).map_err(|e| e.to_string())
    };
    let mut reached = 0;
    'asks: for ask_one in asks {
        // The worst case: CFS without data, then OFS, then the treasury report.
        let needed = 2 * usize::from(ask_one.statements) + usize::from(ask_one.treasury);
        if run.calls + needed > max_calls {
            break;
        }
        if deadline_ns.is_some_and(|deadline| now_ns() >= deadline) {
            run.stopped = Some("DEADLINE".to_owned());
            break;
        }
        reached += 1;
        let year = ask_one.year.to_string();
        let reprt = report_code(ask_one.kind);
        if ask_one.statements {
            let mut kept = false;
            let mut how = "no_data";
            for scope in ["CFS", "OFS"] {
                if run.calls > 0 {
                    tokio::time::sleep(SPACING).await;
                }
                run.calls += 1;
                let query = [
                    ("crtfc_key", key),
                    ("corp_code", ask_one.corp.as_str()),
                    ("bsns_year", year.as_str()),
                    ("reprt_code", reprt),
                    ("fs_div", scope),
                ];
                match ask(client, FS_URL, &query, Some((ask_one.year, reprt))).await {
                    Answer::Rows(payload) => {
                        let request = json!({"corp_code": ask_one.corp, "business_year": ask_one.year,
                            "report_code": reprt, "fs_div": scope});
                        let cache_key = format!(
                            "financial_{}_{}_{reprt}_{scope}",
                            ask_one.corp, ask_one.year
                        );
                        pending.push(record(
                            &cache_key,
                            json!({"request": request, "payload": payload}),
                            now_ns(),
                        )?);
                        *run.financial
                            .entry(if scope == "CFS" { "CFS" } else { "OFS" })
                            .or_default() += 1;
                        kept = true;
                        break;
                    }
                    Answer::NoData => {}
                    Answer::Mismatch => how = "other_report",
                    Answer::Stop(why) => {
                        run.stopped = Some(why);
                        break 'asks;
                    }
                    Answer::Failed(why) => {
                        *run.failed.entry(why).or_default() += 1;
                        how = "failed";
                        break;
                    }
                }
            }
            if !kept && how != "failed" {
                let asked = asked_key("financial", &ask_one.corp, ask_one.year, ask_one.kind);
                pending.push(record(
                    &asked,
                    json!({"what": "financial", "scopes": ["CFS", "OFS"], "answer": how}),
                    now_ns(),
                )?);
                *run.asked.entry("financial").or_default() += 1;
            }
        }
        if ask_one.treasury {
            if run.calls > 0 {
                tokio::time::sleep(SPACING).await;
            }
            run.calls += 1;
            let query = [
                ("crtfc_key", key),
                ("corp_code", ask_one.corp.as_str()),
                ("bsns_year", year.as_str()),
                ("reprt_code", reprt),
            ];
            match ask(client, TREASURY_URL, &query, None).await {
                Answer::Rows(payload) => {
                    let request = json!({"corp_code": ask_one.corp, "business_year": ask_one.year,
                        "report_code": reprt});
                    pending.push(record(
                        &treasury_key(&ask_one.corp, ask_one.year, ask_one.kind),
                        json!({"request": request, "payload": payload}),
                        now_ns(),
                    )?);
                    run.treasury += 1;
                }
                Answer::NoData | Answer::Mismatch => {
                    pending.push(record(
                        &asked_key("treasury", &ask_one.corp, ask_one.year, ask_one.kind),
                        json!({"what": "treasury", "answer": "no_data"}),
                        now_ns(),
                    )?);
                    *run.asked.entry("treasury").or_default() += 1;
                }
                Answer::Stop(why) => {
                    run.stopped = Some(why);
                    break 'asks;
                }
                Answer::Failed(why) => *run.failed.entry(why).or_default() += 1,
            }
        }
        if pending.len() >= FLUSH {
            flush(&mut pending, &mut run)?;
        }
    }
    flush(&mut pending, &mut run)?;
    run.left = asks.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use chrono::NaiveDate;

    use super::{Answer, Held, RETRY_NO_DATA_DAYS, asked_key, plan, read_answer};
    use stock_analysis::statements::kr::ReportKind;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("a date")
    }

    fn ns(at: NaiveDate) -> i64 {
        at.and_hms_opt(12, 0, 0)
            .expect("noon")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns")
    }

    /// The reports whose deadline passed, newest deadline first; a held report or treasury is not
    /// asked; a recent no-data ask stands for 30 days, one made over a year after the deadline for
    /// good.
    #[test]
    fn the_plan_asks_what_is_due_and_not_held_newest_first() {
        let today = day(2026, 10, 14);
        let filers = BTreeMap::from([("00000001".to_owned(), 12_u32)]);
        let mut held = Held::default();
        let asks = plan(&filers, &held, today);
        // 2026 Q2 (due 2026-08-14) is the newest due; 2026 Q3 (due 2026-11-14) is not due.
        assert_eq!(
            (asks[0].year, asks[0].kind, asks[0].due),
            (2026, ReportKind::Half, day(2026, 8, 14))
        );
        assert!(
            !asks
                .iter()
                .any(|a| (a.year, a.kind) == (2026, ReportKind::Q3))
        );
        assert_eq!(
            asks.len(),
            7 * 4 + 2,
            "2019-2025 every report, 2026 Q1 and H1"
        );
        held.financial
            .insert(("00000001".to_owned(), 2026, ReportKind::Half));
        held.treasury
            .insert(("00000001".to_owned(), 2026, ReportKind::Half));
        held.asked.insert(
            asked_key("financial", "00000001", 2026, ReportKind::Q1),
            ns(today - chrono::Duration::days(RETRY_NO_DATA_DAYS - 1)),
        );
        held.asked.insert(
            asked_key("financial", "00000001", 2019, ReportKind::Q1),
            ns(day(2020, 9, 1)),
        );
        let asks = plan(&filers, &held, today);
        assert!(
            !asks
                .iter()
                .any(|a| (a.year, a.kind) == (2026, ReportKind::Half))
        );
        let q1 = asks
            .iter()
            .find(|a| (a.year, a.kind) == (2026, ReportKind::Q1))
            .expect("its treasury");
        assert!(!q1.statements && q1.treasury);
        let old = asks
            .iter()
            .find(|a| (a.year, a.kind) == (2019, ReportKind::Q1))
            .expect("its treasury");
        assert!(
            !old.statements,
            "asked over a year after its deadline: settled"
        );
    }

    /// An answer: rows of the report asked are kept; another report's rows are a mismatch; 013 no
    /// data; 020 and 800 stop the run.
    #[test]
    fn an_answer_is_the_report_asked_or_says_what_it_is() {
        let rows = r#"{"status":"000","message":"정상","list":[{"reprt_code":"11014","bsns_year":"2025","account_id":"x"}]}"#;
        assert!(matches!(
            read_answer(rows, Some((2025, "11014"))),
            Answer::Rows(_)
        ));
        assert_eq!(read_answer(rows, Some((2025, "11011"))), Answer::Mismatch);
        assert_eq!(
            read_answer(
                r#"{"status":"013","message":"조회된 데이타가 없습니다."}"#,
                None
            ),
            Answer::NoData
        );
        assert_eq!(
            read_answer(r#"{"status":"020"}"#, None),
            Answer::Stop("DISCLOSURE_DART_LIMIT".to_owned())
        );
        assert_eq!(
            read_answer(r#"{"status":"800"}"#, None),
            Answer::Stop("DISCLOSURE_DART_MAINTENANCE".to_owned())
        );
        assert_eq!(
            read_answer(r#"{"status":"100"}"#, None),
            Answer::Failed("DISCLOSURE_DART_STATUS{status=100}".to_owned())
        );
    }
}
