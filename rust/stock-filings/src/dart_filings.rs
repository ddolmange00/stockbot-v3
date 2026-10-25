//! `stock-filings dart-filings` (company_analysis KR port — lead 6e 2026-10-15,
//! `docs/research/2026-10-15-company-analysis-v1-contract-map-kr.md` §2.4 · §5-4): the KR filings
//! list into analysis `dart_filings.v1` (`stock_analysis::dart_filings`), read market-wide a
//! receipt day at a time, so the KR company analysis's disclosures read the lake instead of asking
//! DART per company.
//!
//! * The query: OpenDART `list.json` without a company code — `bgn_de` = `end_de` = the day, one
//!   listed class (`corp_cls` of [`CLASSES`]), every page of [`PAGE_COUNT`], no `pblntf_ty`,
//!   `last_reprt_at` unset: originals and corrections alike, the retired Python per-company query's
//!   rule (`stockbot/markets/kr/sources/dart_client.py` `fetch_disclosure_list`, which read one
//!   100-row page of a company's 450 days — this reads every filing).
//! * The window ([`due`]): the receipt days `today − days + 1 ..= today` (Seoul), newest first. A
//!   (day, class) is done when its read row is complete (`OK` · `EMPTY`) and its latest complete
//!   read came at least [`SETTLE_DAYS`] after the day; every other is asked. So the first run is the
//!   backfill, a daily run reads the last days and whatever a stopped run left, and a day a run did
//!   not finish is never taken as read.
//! * A read ([`read_day`]): page 1 states DART's `total_count` and `total_page`; every page is
//!   asked; the distinct receipts listed against DART's count give the read row's status
//!   ([`status_of`]): `OK` (every page, as many as counted) · `EMPTY` (DART: no data) · `INCOMPLETE`
//!   (fewer — the list moved under the pages, or a later page failed or the run stopped mid-day) ·
//!   `FAILED:<code>` (page 1 failed).
//! * Commits every [`FLUSH_DAYS`] days read and at the end: a stopped run keeps what it read.
//! * The client is dart-statements' (timeout, retries, [`SPACING`] between requests); status `020`
//!   (the key's daily limit) and `800` (maintenance) stop the run; no request starts at or past the
//!   deadline. The key (`DART_API_KEY`) goes into the request only.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;
use serde_json::Value;
use stock_analysis::compute::CommitReport;
use stock_analysis::dart_filings::{
    self as filings, CLASSES, EMPTY, FilingRow, INCOMPLETE, OK, commit, filing, read_row,
};

use crate::dart_statements::{Answer, SPACING, ask};

/// The filings' list.
pub const LIST_URL: &str = "https://opendart.fss.or.kr/api/list.json";
/// The list's rows per page (OpenDART's limit).
pub const PAGE_COUNT: &str = "100";
/// The receipt days a run covers (the retired Python's disclosure-state window).
pub const DAYS: i64 = 450;
/// A day is done once a complete read came this many days after it.
pub const SETTLE_DAYS: i64 = 3;
/// The days read between commits.
pub const FLUSH_DAYS: usize = 20;

fn seoul_day(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .with_timezone(&chrono_tz::Asia::Seoul)
        .date_naive()
}

/// The (day, class) reads due (module doc), newest day first, classes in [`CLASSES`] order.
pub fn due(
    reads: &HashMap<(NaiveDate, String), FilingRow>,
    from: NaiveDate,
    today: NaiveDate,
) -> Vec<(NaiveDate, &'static str)> {
    let mut out = Vec::new();
    let mut day = today;
    while day >= from {
        for class in CLASSES {
            let done = reads.get(&(day, class.to_owned())).is_some_and(|row| {
                row.is_complete()
                    && seoul_day(row.last_seen_ns) >= day + chrono::Duration::days(SETTLE_DAYS)
            });
            if !done {
                out.push((day, class));
            }
        }
        day = match day.pred_opt() {
            Some(previous) => previous,
            None => break,
        };
    }
    out
}

/// A count a list page states (`total_count`, `total_page`), as a number or its text.
pub fn count(payload: &Value, name: &str) -> Option<i64> {
    payload[name]
        .as_i64()
        .or_else(|| payload[name].as_str().and_then(|t| t.trim().parse().ok()))
}

/// A read's status (module doc): `all_pages` = every page answered; `listed` the distinct receipts
/// kept; `total` DART's count.
pub fn status_of(all_pages: bool, listed: usize, total: Option<i64>) -> &'static str {
    let enough = total.is_some_and(|t| i64::try_from(listed).is_ok_and(|n| n >= t));
    if all_pages && enough { OK } else { INCOMPLETE }
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// (day, class) reads planned.
    pub planned: usize,
    /// Requests made.
    pub calls: usize,
    /// Pages answered with rows.
    pub pages: usize,
    /// Reads `OK` · `EMPTY`.
    pub complete: usize,
    /// Reads `INCOMPLETE` · `FAILED`.
    pub incomplete: usize,
    /// Filing rows listed.
    pub filings: usize,
    /// Entries refused (module doc of `stock_analysis::dart_filings`).
    pub refused: usize,
    /// Failed answers, by code.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early (`MAX_CALLS` · `DEADLINE` · DART's stop).
    pub stopped: Option<String>,
    /// Reads left for the next run.
    pub left: usize,
    /// The month commits.
    pub commits: Vec<CommitReport>,
}

/// One (day, class) read of `list_url` (the job: [`LIST_URL`]): its rows (filings, then the read
/// row) — `None` when the run must stop before page 1 (the caller's limits) or DART stopped it at
/// page 1.
#[allow(clippy::too_many_arguments)]
pub async fn read_day(
    list_url: &str,
    client: &reqwest::Client,
    key: &str,
    day: NaiveDate,
    class: &str,
    run: &mut Run,
    max_calls: usize,
    deadline_ns: Option<i64>,
    collected_ns: i64,
    now_ns: &impl Fn() -> i64,
) -> Option<Vec<FilingRow>> {
    let date = day.format("%Y%m%d").to_string();
    let mut rows: Vec<FilingRow> = Vec::new();
    let mut listed: HashSet<String> = HashSet::new();
    let mut total: Option<i64> = None;
    let mut page: i64 = 1;
    let mut all_pages = false;
    let mut first_failed: Option<String> = None;
    loop {
        let limit = if run.calls >= max_calls {
            Some("MAX_CALLS")
        } else if deadline_ns.is_some_and(|deadline| now_ns() >= deadline) {
            Some("DEADLINE")
        } else {
            None
        };
        if let Some(why) = limit {
            run.stopped.get_or_insert_with(|| why.to_owned());
            if page == 1 {
                return None;
            }
            break;
        }
        if run.calls > 0 {
            tokio::time::sleep(SPACING).await;
        }
        run.calls += 1;
        let page_no = page.to_string();
        let query = [
            ("crtfc_key", key),
            ("bgn_de", date.as_str()),
            ("end_de", date.as_str()),
            ("corp_cls", class),
            ("page_no", page_no.as_str()),
            ("page_count", PAGE_COUNT),
        ];
        match ask(client, list_url, &query, None).await {
            Answer::Rows(payload) => {
                run.pages += 1;
                let received = now_ns();
                if page == 1 {
                    total = count(&payload, "total_count");
                }
                for entry in payload["list"].as_array().into_iter().flatten() {
                    match filing(entry, received, collected_ns) {
                        Some(row) => {
                            if listed.insert(row.row_key.clone()) {
                                rows.push(row);
                            }
                        }
                        None => run.refused += 1,
                    }
                }
                if page >= count(&payload, "total_page").unwrap_or(1) {
                    all_pages = true;
                    break;
                }
                page += 1;
            }
            Answer::NoData => {
                if page == 1 {
                    total = Some(0);
                }
                all_pages = true;
                break;
            }
            Answer::Mismatch => {
                *run.failed
                    .entry("DART_LIST_MISMATCH".to_owned())
                    .or_default() += 1;
                if page == 1 {
                    first_failed = Some("DART_LIST_MISMATCH".to_owned());
                }
                break;
            }
            Answer::Stop(why) => {
                run.stopped.get_or_insert(why);
                if page == 1 {
                    return None;
                }
                break;
            }
            Answer::Failed(why) => {
                *run.failed.entry(why.clone()).or_default() += 1;
                if page == 1 {
                    first_failed = Some(why);
                }
                break;
            }
        }
    }
    let status = match (&first_failed, total) {
        (Some(why), _) => format!("FAILED:{why}"),
        (None, Some(0)) if all_pages && listed.is_empty() => EMPTY.to_owned(),
        (None, _) => status_of(all_pages, listed.len(), total).to_owned(),
    };
    if status == OK || status == EMPTY {
        run.complete += 1;
    } else {
        run.incomplete += 1;
    }
    run.filings += rows.len();
    let items = i64::try_from(listed.len()).ok();
    rows.push(read_row(
        day,
        class,
        &status,
        items,
        total,
        now_ns(),
        collected_ns,
    ));
    Some(rows)
}

/// Reads `plan` ([`due`]) through `client` from OpenDART's [`LIST_URL`], committing every
/// [`FLUSH_DAYS`] days and at the end ([`run_at`]).
///
/// # Errors
///
/// The lake refused a commit (what was committed stays).
#[allow(clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    plan: &[(NaiveDate, &str)],
    max_calls: usize,
    deadline_ns: Option<i64>,
    collected_ns: i64,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    run_at(
        LIST_URL,
        lake,
        client,
        key,
        plan,
        max_calls,
        deadline_ns,
        collected_ns,
        now_ns,
    )
    .await
}

/// [`run`] against `list_url` — the tests' local OpenDART stand-in; the job reads [`LIST_URL`].
///
/// # Errors
///
/// The lake refused a commit (what was committed stays).
#[allow(clippy::too_many_arguments)]
pub async fn run_at(
    list_url: &str,
    lake: &Path,
    client: &reqwest::Client,
    key: &str,
    plan: &[(NaiveDate, &str)],
    max_calls: usize,
    deadline_ns: Option<i64>,
    collected_ns: i64,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let mut run = Run {
        planned: plan.len(),
        ..Run::default()
    };
    let mut pending: Vec<FilingRow> = Vec::new();
    let mut pending_days: BTreeSet<NaiveDate> = BTreeSet::new();
    let mut reached = 0;
    let flush = |pending: &mut Vec<FilingRow>, run: &mut Run| -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        let reports = commit(lake, std::mem::take(pending)).map_err(|e| e.to_string())?;
        run.commits.extend(reports);
        Ok(())
    };
    for (day, class) in plan {
        if run.stopped.is_some() {
            break;
        }
        let Some(rows) = read_day(
            list_url,
            client,
            key,
            *day,
            class,
            &mut run,
            max_calls,
            deadline_ns,
            collected_ns,
            &now_ns,
        )
        .await
        else {
            break;
        };
        reached += 1;
        pending.extend(rows);
        pending_days.insert(*day);
        if pending_days.len() > FLUSH_DAYS {
            flush(&mut pending, &mut run)?;
            pending_days.clear();
        }
    }
    flush(&mut pending, &mut run)?;
    run.left = plan.len() - reached;
    Ok(run)
}

/// The reads the lake holds for the window `from ..= today` (`stock_analysis::dart_filings::reads`).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(
    lake: &Path,
    from: NaiveDate,
    today: NaiveDate,
) -> Result<HashMap<(NaiveDate, String), FilingRow>, String> {
    filings::reads(lake, &filings::months(from, today)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    fn at(text: &str) -> i64 {
        // 03:00 UTC = 12:00 Seoul, the same day.
        day(text)
            .and_hms_opt(3, 0, 0)
            .expect("a time")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("in range")
    }

    /// A day is done once a complete read came three days after it; an incomplete or early read,
    /// or none, is asked; newest day first, classes in order.
    #[test]
    fn the_plan_asks_until_a_day_settles() {
        let mut reads = HashMap::new();
        // 10-10: Y settled (read 10-13), K complete but read the same day, N incomplete.
        reads.insert(
            (day("2026-10-10"), "Y".to_owned()),
            read_row(
                day("2026-10-10"),
                "Y",
                OK,
                Some(3),
                Some(3),
                at("2026-10-13"),
                0,
            ),
        );
        reads.insert(
            (day("2026-10-10"), "K".to_owned()),
            read_row(
                day("2026-10-10"),
                "K",
                OK,
                Some(2),
                Some(2),
                at("2026-10-10"),
                0,
            ),
        );
        reads.insert(
            (day("2026-10-10"), "N".to_owned()),
            read_row(
                day("2026-10-10"),
                "N",
                INCOMPLETE,
                Some(1),
                Some(2),
                at("2026-10-14"),
                0,
            ),
        );
        // 10-09: all settled (EMPTY counts as complete).
        for class in CLASSES {
            reads.insert(
                (day("2026-10-09"), class.to_owned()),
                read_row(
                    day("2026-10-09"),
                    class,
                    EMPTY,
                    Some(0),
                    Some(0),
                    at("2026-10-15"),
                    0,
                ),
            );
        }
        let plan = due(&reads, day("2026-10-09"), day("2026-10-11"));
        assert_eq!(
            plan,
            [
                (day("2026-10-11"), "Y"),
                (day("2026-10-11"), "K"),
                (day("2026-10-11"), "N"),
                (day("2026-10-10"), "K"),
                (day("2026-10-10"), "N"),
            ]
        );
    }

    /// The counts DART states as numbers or text; a read is OK only with every page and as many
    /// receipts as counted.
    #[test]
    fn counts_and_statuses() {
        assert_eq!(
            count(&json!({"total_count": 152}), "total_count"),
            Some(152)
        );
        assert_eq!(count(&json!({"total_page": "2"}), "total_page"), Some(2));
        assert_eq!(count(&json!({}), "total_page"), None);
        assert_eq!(status_of(true, 152, Some(152)), OK);
        assert_eq!(status_of(true, 151, Some(152)), INCOMPLETE);
        assert_eq!(status_of(false, 152, Some(152)), INCOMPLETE);
        assert_eq!(status_of(true, 3, None), INCOMPLETE);
    }

    /// One page of `list.json` as OpenDART answers it (two filings of 2026-10-23, KOSPI): an
    /// earnings flash and a major-matters report — the brief's two kinds.
    const LIST_PAGE: &str = r#"{"status":"000","message":"정상","page_no":1,"page_count":100,"total_count":2,"total_page":1,"list":[{"corp_code":"00126380","corp_name":"삼성전자","stock_code":"005930","corp_cls":"Y","report_nm":"연결재무제표기준영업(잠정)실적(공정공시)","rcept_no":"20261023800123","flr_nm":"삼성전자","rcept_dt":"20261023","rm":"유"},{"corp_code":"00164779","corp_name":"SK하이닉스","stock_code":"000660","corp_cls":"Y","report_nm":"주요사항보고서(자기주식취득결정)","rcept_no":"20261023000456","flr_nm":"SK하이닉스","rcept_dt":"20261023","rm":""}]}"#;

    /// What the stand-in saw of one request: its request line and its `User-Agent`, if any.
    type Request = (String, Option<String>);

    /// The requests the stand-in saw, in order.
    type Seen = std::sync::Arc<std::sync::Mutex<Vec<Request>>>;

    /// A local stand-in for OpenDART's `list.json` as measured 2026-10-25: a request without a
    /// `User-Agent` is answered `302 Location: /error1.html` (and so is that page — the loop every
    /// Rust DART job hit from 10-20), a request with one gets `body`. Returns the list's URL and
    /// what the server saw; the thread serves until the test process ends.
    fn opendart_stand_in(body: &'static str) -> (String, Seen) {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let seen: Seen = Seen::default();
        let log = std::sync::Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut head = Vec::new();
                let mut buf = [0_u8; 2048];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => head.extend_from_slice(&buf[..n]),
                    }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                let line = head.lines().next().unwrap_or_default().to_owned();
                let agent = head.lines().find_map(|header| {
                    let (name, value) = header.split_once(':')?;
                    name.trim()
                        .eq_ignore_ascii_case("user-agent")
                        .then(|| value.trim().to_owned())
                });
                let answer = if agent.is_some() {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json;charset=UTF-8\r\n\
                         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    "HTTP/1.1 302 Found\r\nLocation: /error1.html\r\nContent-Length: 0\r\n\
                     Connection: close\r\n\r\n"
                        .to_owned()
                };
                log.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((line, agent));
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        (format!("http://127.0.0.1:{port}/api/list.json"), seen)
    }

    /// An empty lake directory of its own under the system temp directory.
    fn scratch_lake(tag: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!(
            "sf-dart-filings-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&root).expect("scratch lake");
        root
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime")
    }

    /// Reads 2026-10-23 class `Y` through `client` from the stand-in into a scratch lake; returns
    /// the run, the month's stored rows and what the stand-in saw.
    fn read_through(client: &reqwest::Client, tag: &str) -> (Run, Vec<FilingRow>, Vec<Request>) {
        let (url, seen) = opendart_stand_in(LIST_PAGE);
        let lake = scratch_lake(tag);
        let received = at("2026-10-26");
        let run = runtime()
            .block_on(run_at(
                &url,
                &lake,
                client,
                "TESTKEY",
                &[(day("2026-10-23"), "Y")],
                10,
                None,
                received,
                || received,
            ))
            .expect("the lake takes the commit");
        let rows = filings::read_month(&lake, "2026-10").expect("the stored month");
        let _ = std::fs::remove_dir_all(&lake);
        let seen = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        (run, rows, seen)
    }

    /// The jobs' DART client ([`crate::transport::dart_client`]) names itself, so the stand-in
    /// answers the list: the stored read row is `OK` with DART's count and the two filings are
    /// stored beside it. The request carries the day, the class and the page as the module doc
    /// states.
    #[test]
    fn the_dart_client_stores_the_listed_filings_beside_an_ok_read() {
        let client = crate::transport::dart_client(std::time::Duration::from_secs(10))
            .expect("the DART client");
        let (run, rows, seen) = read_through(&client, "ok");
        assert_eq!(
            (
                run.calls,
                run.pages,
                run.complete,
                run.incomplete,
                run.filings,
                run.refused
            ),
            (1, 1, 1, 0, 2, 0),
            "{run:?}"
        );
        assert!(run.failed.is_empty() && run.stopped.is_none(), "{run:?}");
        let read: Vec<&FilingRow> = rows.iter().filter(|row| row.is_read()).collect();
        let [read] = read.as_slice() else {
            panic!("one read row: {rows:?}")
        };
        assert_eq!(read.row_key, "read|2026-10-23|Y");
        assert_eq!(read.status.as_deref(), Some(OK));
        assert_eq!((read.items, read.total), (Some(2), Some(2)));
        let mut listed: Vec<(String, String)> = rows
            .iter()
            .filter(|row| !row.is_read())
            .map(|row| {
                (
                    row.rcept_no.clone().unwrap_or_default(),
                    row.report_nm.clone().unwrap_or_default(),
                )
            })
            .collect();
        listed.sort();
        assert_eq!(
            listed,
            [
                (
                    "20261023000456".to_owned(),
                    "주요사항보고서(자기주식취득결정)".to_owned()
                ),
                (
                    "20261023800123".to_owned(),
                    "연결재무제표기준영업(잠정)실적(공정공시)".to_owned()
                ),
            ]
        );
        let [(line, agent)] = seen.as_slice() else {
            panic!("one request: {seen:?}")
        };
        assert!(
            agent
                .as_deref()
                .is_some_and(|agent| agent == crate::transport::DART_USER_AGENT),
            "{agent:?}"
        );
        for part in [
            "GET /api/list.json?",
            "bgn_de=20261023",
            "end_de=20261023",
            "corp_cls=Y",
            "page_no=1",
            "page_count=100",
        ] {
            assert!(line.contains(part), "{part} in {line}");
        }
    }

    /// The installed binary's client before F9 (no `User-Agent`, the default redirect rule)
    /// against the same stand-in: every request is looped into `/error1.html`, and the lake keeps
    /// only the read row `FAILED:DISCLOSURE_DART_STATEMENTS_TRANSPORT` — the rows every daily
    /// run stored 10-19..10-24. (The retries' pauses make this test take about 30 s.)
    #[test]
    fn a_client_without_a_user_agent_stores_only_the_transport_failure() {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("a bare client");
        let (run, rows, seen) = read_through(&client, "loop");
        assert_eq!(
            (run.complete, run.incomplete, run.filings),
            (0, 1, 0),
            "{run:?}"
        );
        assert_eq!(
            run.failed.get("DISCLOSURE_DART_STATEMENTS_TRANSPORT"),
            Some(&1),
            "{run:?}"
        );
        let [read] = rows.as_slice() else {
            panic!("only the read row: {rows:?}")
        };
        assert_eq!(
            read.status.as_deref(),
            Some("FAILED:DISCLOSURE_DART_STATEMENTS_TRANSPORT")
        );
        assert_eq!((read.items, read.total), (Some(0), None));
        assert!(seen.len() > 3, "{seen:?}");
        assert!(seen.iter().all(|(_, agent)| agent.is_none()), "{seen:?}");
        assert!(
            seen.iter()
                .any(|(line, _)| line.starts_with("GET /error1.html")),
            "{seen:?}"
        );
    }
}
