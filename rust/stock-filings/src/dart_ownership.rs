//! `stock-filings dart-ownership` (RPT-N5 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): the OpenDART ownership filings of the KR instruments in scope
//! ([`crate::scope`]: the runner's interest and the requested ones), into the analysis lake's
//! provider cache (`source=dart`) for `stock-analysis ownership --market KR`.
//!
//! * `elestock_<corp>` (임원·주요주주 특정증권등 소유상황보고) and `majorstock_<corp>` (주식등의
//!   대량보유상황보고): each the company's whole history in one answer (`request` + `payload`
//!   verbatim), replaced at each read; a company is read once a day (Seoul) — one read today
//!   waits. No data (`013`) is kept as an empty `list`, so the day's read is known.
//! * `largest_<corp>_<year>_<reprt>` (최대주주 현황, `hyslrSttus`): of every periodic report whose
//!   statutory deadline passed within the last [`stock_analysis::ownership::HISTORY_DAYS`] — a
//!   company entering the scope gets that history in its first run — the reports the cache does
//!   not hold, newest deadline first. An answer is kept only when it is the report asked (each
//!   row's 결산기준일 `stlm_dt`, where stated, is the report's period end); no data or another
//!   report leaves `asked_largest_<corp>_<year>_<reprt>` with the dart-statements rule (asked
//!   again after its retry days, settled once asked a year after the deadline).
//! * The client is dart-statements' (timeout, retries, spacing; status `020` and `800` stop the
//!   run; the key's daily limit shared).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::fiscal_calendar::period_end;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};
use stock_analysis::statements::kr::ReportKind;

use crate::dart_statements::{
    ANNUAL_DUE_DAYS, Answer, DAILY_LIMIT, QUARTER_DUE_DAYS, SPACING, ask, asked_key, asked_stands,
    report_code,
};

/// The insiders' reports' endpoint.
pub const ELESTOCK_URL: &str = "https://opendart.fss.or.kr/api/elestock.json";
/// The 5 % holders' reports' endpoint.
pub const MAJORSTOCK_URL: &str = "https://opendart.fss.or.kr/api/majorstock.json";
/// The largest shareholder's endpoint.
pub const LARGEST_URL: &str = "https://opendart.fss.or.kr/api/hyslrSttus.json";
/// The cache entries written per commit (a large company's history runs to megabytes).
pub const FLUSH: usize = 20;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_dart_ownership";

/// The whole-history kinds (module doc).
pub const HISTORY_KINDS: [&str; 2] = ["elestock", "majorstock"];

/// The largest shareholder's key of a report.
pub fn largest_key(corp: &str, year: i32, kind: ReportKind) -> String {
    format!("largest_{corp}_{year}_{}", report_code(kind))
}

/// What the cache holds.
#[derive(Clone, Debug, Default)]
pub struct Held {
    /// The whole-history entries and when each was written (UTC ns).
    pub history: HashMap<String, i64>,
    /// The largest shareholder's reports held.
    pub largest: HashSet<(String, i32, ReportKind)>,
    /// The asked entries and when they were asked (UTC ns).
    pub asked: HashMap<String, i64>,
}

/// Every key of a cache kind and when it was written.
fn written(lake: &Path, kind: &str) -> Result<Vec<(String, i64)>, String> {
    let mut out = Vec::new();
    for bucket in 0..buckets_of(kind) {
        let partition = format!("source=dart/kind={kind}/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        out.extend(
            rows.into_iter()
                .map(|row| (row.cache_key, row.written_at_ns)),
        );
    }
    Ok(out)
}

/// What the cache holds (the whole-history, largest and asked partitions read once).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<Held, String> {
    let mut held = Held::default();
    for kind in HISTORY_KINDS {
        held.history.extend(written(lake, kind)?);
    }
    for (key, _) in written(lake, "largest")? {
        let mut parts = key.split('_').skip(1);
        if let (Some(corp), Some(year), Some(kind)) = (
            parts.next(),
            parts.next().and_then(|y| y.parse::<i32>().ok()),
            parts.next().and_then(ReportKind::of),
        ) {
            held.largest.insert((corp.to_owned(), year, kind));
        }
    }
    held.asked.extend(
        written(lake, "asked")?
            .into_iter()
            .filter(|(key, _)| key.starts_with("asked_largest_")),
    );
    Ok(held)
}

/// One request to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// A company's whole history of one kind (`elestock` | `majorstock`).
    History {
        /// The corp code.
        corp: String,
        /// The kind.
        kind: &'static str,
    },
    /// One periodic report's largest shareholder.
    Largest {
        /// The report's statutory deadline.
        due: NaiveDate,
        /// The corp code.
        corp: String,
        /// The business year.
        year: i32,
        /// The report.
        kind: ReportKind,
        /// The report's period end (its rows' 결산기준일).
        end: NaiveDate,
    },
}

/// The requests (module doc) for `corps` (corp code → fiscal month) on `today` (Seoul): every
/// company's whole histories not read today, then the reports due within the floor and not
/// held, newest deadline first.
pub fn plan(corps: &BTreeMap<String, u32>, held: &Held, today: NaiveDate) -> Vec<Ask> {
    let seoul_day = |ns: i64| {
        chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
            .with_timezone(&chrono_tz::Asia::Seoul)
            .date_naive()
    };
    let mut out = Vec::new();
    for corp in corps.keys() {
        for kind in HISTORY_KINDS {
            let read_today = held
                .history
                .get(&format!("{kind}_{corp}"))
                .is_some_and(|at| seoul_day(*at) >= today);
            if !read_today {
                out.push(Ask::History {
                    corp: corp.clone(),
                    kind,
                });
            }
        }
    }
    let floor = today - chrono::Duration::days(stock_analysis::ownership::HISTORY_DAYS);
    let mut reports: Vec<(NaiveDate, &String, i32, ReportKind, NaiveDate)> = Vec::new();
    for (corp, fiscal_month) in corps {
        for year in (floor.year() - 1)..=today.year() {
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
                if due > today || due < floor {
                    continue;
                }
                if held.largest.contains(&(corp.clone(), year, kind))
                    || asked_stands(
                        held.asked
                            .get(&asked_key("largest", corp, year, kind))
                            .copied(),
                        due,
                        today,
                    )
                {
                    continue;
                }
                reports.push((due, corp, year, kind, end));
            }
        }
    }
    reports.sort_by(|a, b| {
        (std::cmp::Reverse(a.0), a.1, a.2, a.3).cmp(&(std::cmp::Reverse(b.0), b.1, b.2, b.3))
    });
    out.extend(
        reports
            .into_iter()
            .map(|(due, corp, year, kind, end)| Ask::Largest {
                due,
                corp: corp.clone(),
                year,
                kind,
                end,
            }),
    );
    out
}

/// Whether a largest-shareholder answer is the report ending `end`: every row stating its
/// 결산기준일 states that day.
pub fn is_report(payload: &Value, end: NaiveDate) -> bool {
    let day = end.format("%Y-%m-%d").to_string();
    payload["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["stlm_dt"].as_str().map(str::trim))
        .filter(|stated| !stated.is_empty() && *stated != "-")
        .all(|stated| stated == day)
}

/// What one run did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Requests planned.
    pub planned: usize,
    /// Requests made.
    pub calls: usize,
    /// Whole histories kept, by kind (no data included, as an empty list).
    pub history: BTreeMap<&'static str, usize>,
    /// Largest-shareholder reports kept.
    pub largest: usize,
    /// Reports asked without their answer (no data, another report).
    pub asked: usize,
    /// Requests that failed, by why.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early.
    pub stopped: Option<String>,
    /// Requests not reached.
    pub left: usize,
    /// Cache entries written.
    pub written: usize,
}

/// Makes `asks` with `key` (at most `max_calls` requests), writing each answer into the cache of
/// `lake` (module doc); `now_ns` stamps each entry.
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
    for one in asks {
        if run.calls >= max_calls {
            break;
        }
        reached += 1;
        if run.calls > 0 {
            tokio::time::sleep(SPACING).await;
        }
        run.calls += 1;
        match one {
            Ask::History { corp, kind } => {
                let url = if *kind == "elestock" {
                    ELESTOCK_URL
                } else {
                    MAJORSTOCK_URL
                };
                let query = [("crtfc_key", key), ("corp_code", corp.as_str())];
                let payload = match ask(client, url, &query, None).await {
                    Answer::Rows(payload) => payload,
                    Answer::NoData | Answer::Mismatch => json!({"status": "013", "list": []}),
                    Answer::Stop(why) => {
                        run.stopped = Some(why);
                        break;
                    }
                    Answer::Failed(why) => {
                        *run.failed.entry(why).or_default() += 1;
                        continue;
                    }
                };
                pending.push(record(
                    &format!("{kind}_{corp}"),
                    json!({"request": {"corp_code": corp}, "payload": payload}),
                    now_ns(),
                )?);
                *run.history.entry(kind).or_default() += 1;
            }
            Ask::Largest {
                corp,
                year,
                kind,
                end,
                ..
            } => {
                let business_year = year.to_string();
                let reprt = report_code(*kind);
                let query = [
                    ("crtfc_key", key),
                    ("corp_code", corp.as_str()),
                    ("bsns_year", business_year.as_str()),
                    ("reprt_code", reprt),
                ];
                let answer = match ask(client, LARGEST_URL, &query, None).await {
                    Answer::Rows(payload) if !is_report(&payload, *end) => Answer::Mismatch,
                    other => other,
                };
                match answer {
                    Answer::Rows(payload) => {
                        pending.push(record(
                            &largest_key(corp, *year, *kind),
                            json!({"request": {"corp_code": corp, "business_year": year,
                                "report_code": reprt}, "payload": payload}),
                            now_ns(),
                        )?);
                        run.largest += 1;
                    }
                    Answer::NoData | Answer::Mismatch => {
                        pending.push(record(
                            &asked_key("largest", corp, *year, *kind),
                            json!({"what": "largest", "answer": "no_data_or_other_report"}),
                            now_ns(),
                        )?);
                        run.asked += 1;
                    }
                    Answer::Stop(why) => {
                        run.stopped = Some(why);
                        break;
                    }
                    Answer::Failed(why) => *run.failed.entry(why).or_default() += 1,
                }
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
    use serde_json::json;
    use stock_analysis::statements::kr::ReportKind;

    use super::{Ask, Held, is_report, plan};
    use crate::dart_statements::asked_key;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("a date")
    }

    fn noon(at: NaiveDate) -> i64 {
        at.and_hms_opt(3, 0, 0)
            .expect("noon in Seoul")
            .and_utc()
            .timestamp_nanos_opt()
            .expect("ns")
    }

    /// The histories not read today first; then the reports due within the two-year floor and
    /// not held or recently asked, newest deadline first.
    #[test]
    fn the_plan_reads_histories_daily_and_reports_back_to_the_floor() {
        let today = day(2026, 10, 14);
        let corps = BTreeMap::from([("00126380".to_owned(), 12_u32)]);
        let mut held = Held::default();
        held.history
            .insert("elestock_00126380".to_owned(), noon(today));
        held.history
            .insert("majorstock_00126380".to_owned(), noon(day(2026, 10, 13)));
        held.largest
            .insert(("00126380".to_owned(), 2026, ReportKind::Half));
        held.asked.insert(
            asked_key("largest", "00126380", 2026, ReportKind::Q1),
            noon(day(2026, 10, 1)),
        );
        let asks = plan(&corps, &held, today);
        assert_eq!(
            asks[0],
            Ask::History {
                corp: "00126380".to_owned(),
                kind: "majorstock"
            }
        );
        let reports: Vec<(i32, ReportKind, NaiveDate)> = asks
            .iter()
            .filter_map(|ask| match ask {
                Ask::Largest {
                    year, kind, due, ..
                } => Some((*year, *kind, *due)),
                Ask::History { .. } => None,
            })
            .collect();
        // Due from 2024-10-14 on: 2024 Q3 (11-14) … 2025 annual (2026-03-31); 2026 H1 held,
        // 2026 Q1 asked 13 days ago; 2026 Q3 not due.
        assert_eq!(reports[0], (2025, ReportKind::Annual, day(2026, 3, 31)));
        assert_eq!(
            reports.last().copied(),
            Some((2024, ReportKind::Q3, day(2024, 11, 14)))
        );
        assert_eq!(reports.len(), 6, "{reports:?}");
        assert!(
            !reports
                .iter()
                .any(|(y, k, _)| (*y, *k) == (2026, ReportKind::Half)
                    || (*y, *k) == (2026, ReportKind::Q1))
        );
    }

    /// An answer is the report asked when every stated 결산기준일 is its period end.
    #[test]
    fn a_largest_answer_states_its_report_period() {
        let end = day(2026, 3, 31);
        assert!(is_report(
            &json!({"list": [{"stlm_dt": "2026-03-31"}, {"stlm_dt": "-"}]}),
            end
        ));
        assert!(!is_report(
            &json!({"list": [{"stlm_dt": "2025-12-31"}]}),
            end
        ));
    }
}
