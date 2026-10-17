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

/// One (day, class) read: its rows (filings, then the read row) — `None` when the run must stop
/// before page 1 (the caller's limits) or DART stopped it at page 1.
#[allow(clippy::too_many_arguments)]
pub async fn read_day(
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
        match ask(client, LIST_URL, &query, None).await {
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

/// Reads `plan` ([`due`]) through `client`, committing every [`FLUSH_DAYS`] days and at the end.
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
}
