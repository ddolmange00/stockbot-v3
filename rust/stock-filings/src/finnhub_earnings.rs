//! `stock-filings finnhub-earnings` (RPT-N3 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): Finnhub's `/stock/earnings` of the US instruments — each fiscal quarter's EPS as
//! reported against the consensus estimate and the surprise (the free plan's latest four
//! quarters) — kept verbatim in the analysis provider cache (`source=finnhub`, kind `earnings`,
//! key `earnings_<ticker>_<YYYYMMDD>` — one entry per read day, so the reads stay as history) for
//! `stock-analysis consensus --market US`.
//!
//! * The instruments: the US instruments with a CIK (`stock_analysis::statements::us::ciks`).
//! * When one is due ([`due`], lead 2026-10-29 ③): never read; else after its earnings date —
//!   the schedule `finnhub-pass` already stores (its latest `/calendar/earnings` read,
//!   [`crate::finnhub_pass::calendars`]): an event dated on or after the last read and on or
//!   before today. The job runs about 18:00 New York time, so the event day's own read is read
//!   once more the next run (an after-close report may not be posted yet); then it waits for
//!   the next event. An instrument with no stored schedule (outside `finnhub-pass`'s coverage)
//!   is read again once [`FRESH_DAYS`] passed. Read today: not due.
//! * The order ([`plan`], ②): the priority names first — `--priority-file`, the runner's held
//!   names and its candidates at the scenario stage (`stock-surface interest-symbols
//!   --priority-out`), in that file's order —, then the rest, the oldest read first (never read
//!   first). Before 2026-10-29 the plan was the never-read alphabetically, then the oldest, every
//!   name each week: 5,214 of 6,212 planned on 10-29 and 0–360 reads a day — the candidates'
//!   surprise was `NO_SURPRISE_ROW` for 87.5 % of them.
//! * Pace: a request start every [`SPACING`] — the free plan's 60 calls a minute is shared with
//!   `finnhub-pass`, the desk's watchlist news and the US market brief
//!   ([`crate::finnhub_pass::SPACING`]). A 401 or 403 (the key refused), a 429 or the deadline
//!   (`--deadline-ns`, the Finnhub job's: no analysis-lake writes in the KR session) stops the run.
//! * The key (`FINNHUB_API_KEY`, read by name from the env file) rides in the query only: no
//!   error line carries the URL.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};

/// The endpoint.
pub const URL: &str = "https://finnhub.io/api/v1/stock/earnings";
/// One request start per this — the shared Finnhub pace (48 a minute).
pub const SPACING: Duration = crate::finnhub_pass::SPACING;
/// An instrument with no stored earnings schedule read this many days ago is read again ([`due`]).
pub const FRESH_DAYS: i64 = 7;
/// One response's limit.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// Entries written per cache put.
pub const FLUSH: usize = 100;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_finnhub_earnings";

/// The cache key of a read of `ticker` on `day`.
pub fn key(ticker: &str, day: NaiveDate) -> String {
    format!("earnings_{ticker}_{}", day.format("%Y%m%d"))
}

/// The ticker and day of a cache key.
pub fn key_parts(key: &str) -> Option<(&str, NaiveDate)> {
    let (ticker, day) = key.strip_prefix("earnings_")?.rsplit_once('_')?;
    Some((ticker, NaiveDate::parse_from_str(day, "%Y%m%d").ok()?))
}

/// Each instrument's last read day (the `source=finnhub` earnings partitions read once, the
/// records dropped as read).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path) -> Result<HashMap<String, NaiveDate>, String> {
    let mut out: HashMap<String, NaiveDate> = HashMap::new();
    for bucket in 0..buckets_of("earnings") {
        let partition = format!("source=finnhub/kind=earnings/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        for row in rows {
            if let Some((ticker, day)) = key_parts(&row.cache_key) {
                let last = out.entry(ticker.to_owned()).or_insert(day);
                *last = (*last).max(day);
            }
        }
    }
    Ok(out)
}

/// Whether an instrument last read on `last`, whose stored schedule lists `events` (ascending;
/// `None` = no schedule stored), is due `today` (module doc): never read; else not read today, and
/// an event on or after the last read and on or before today — or, with no schedule,
/// [`FRESH_DAYS`] passed.
pub fn due(last: Option<NaiveDate>, events: Option<&[NaiveDate]>, today: NaiveDate) -> bool {
    let Some(last) = last else {
        return true;
    };
    if last >= today {
        return false;
    }
    match events {
        Some(events) => events.iter().any(|event| last <= *event && *event <= today),
        None => (today - last).num_days() >= FRESH_DAYS,
    }
}

/// What to read, in order (module doc): of `instruments`, the due ones ([`due`] on `held`, their
/// last reads, and `schedules`, the stored event dates) — `priority`'s first, in its order, each
/// once; then the rest, never read first, then the oldest read, then by ticker.
pub fn plan(
    instruments: &[String],
    held: &HashMap<String, NaiveDate>,
    schedules: &HashMap<String, Vec<NaiveDate>>,
    priority: &[String],
    today: NaiveDate,
) -> Vec<String> {
    let is_due = |ticker: &String| {
        due(
            held.get(ticker).copied(),
            schedules.get(ticker).map(Vec::as_slice),
            today,
        )
    };
    let known: HashSet<&String> = instruments.iter().collect();
    let mut first: Vec<String> = Vec::new();
    for ticker in priority {
        if known.contains(ticker) && !first.contains(ticker) && is_due(ticker) {
            first.push(ticker.clone());
        }
    }
    let mut rest: Vec<(Option<NaiveDate>, &String)> = instruments
        .iter()
        .filter(|ticker| !first.contains(ticker) && is_due(ticker))
        .map(|ticker| (held.get(ticker).copied(), ticker))
        .collect();
    rest.sort();
    first
        .into_iter()
        .chain(rest.into_iter().map(|(_, ticker)| ticker.clone()))
        .collect()
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Instruments planned.
    pub planned: usize,
    /// Requests made.
    pub calls: usize,
    /// Responses kept.
    pub kept: usize,
    /// Responses with no quarter (an empty list — kept too: the read happened).
    pub empty: usize,
    /// Reads that failed, by why.
    pub failed: BTreeMap<&'static str, usize>,
    /// Why the run stopped early.
    pub stopped: Option<&'static str>,
    /// Instruments left for the next run.
    pub left: usize,
}

/// Reads `tickers` (at most `max_calls`, none started past `deadline_ns`) with `token`, keeping
/// each response under `today`'s key.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    token: &str,
    tickers: &[String],
    max_calls: usize,
    deadline_ns: Option<i64>,
    today: NaiveDate,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let mut run = Run {
        planned: tickers.len(),
        ..Run::default()
    };
    let mut pending: Vec<CacheRow> = Vec::new();
    let mut reached = 0;
    for ticker in tickers.iter().take(max_calls) {
        let spacing = if run.calls > 0 {
            SPACING
        } else {
            Duration::ZERO
        };
        let start_at = now_ns().saturating_add(i64::try_from(spacing.as_nanos()).unwrap_or(0));
        if deadline_ns.is_some_and(|deadline| start_at >= deadline) {
            run.stopped = Some("DEADLINE");
            break;
        }
        tokio::time::sleep(spacing).await;
        reached += 1;
        run.calls += 1;
        let response = client
            .get(URL)
            .query(&[("symbol", ticker.as_str()), ("token", token)])
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(e) => {
                *run.failed
                    .entry(if e.is_timeout() {
                        "timeout"
                    } else {
                        "transport"
                    })
                    .or_default() += 1;
                continue;
            }
        };
        match response.status().as_u16() {
            200 => {}
            401 | 403 => {
                run.stopped = Some("FINNHUB_KEY_REFUSED");
                break;
            }
            429 => {
                run.stopped = Some("FINNHUB_RATE_LIMITED");
                break;
            }
            _ => {
                *run.failed.entry("status").or_default() += 1;
                continue;
            }
        }
        let Ok(payload) = response.json::<Value>().await else {
            *run.failed.entry("json").or_default() += 1;
            continue;
        };
        let Some(quarters) = payload.as_array() else {
            *run.failed.entry("not_a_list").or_default() += 1;
            continue;
        };
        run.empty += usize::from(quarters.is_empty());
        let record = json!({"request": {"symbol": ticker}, "payload": payload});
        pending.push(
            entry(
                "finnhub",
                &key(ticker, today),
                record.to_string(),
                WRITER,
                now_ns(),
            )
            .map_err(|e| e.to_string())?,
        );
        run.kept += 1;
        if pending.len() >= FLUSH {
            put(lake, std::mem::take(&mut pending), now_ns())
                .map_err(|e| format!("provider_cache put: {e}"))?;
        }
    }
    if !pending.is_empty() {
        put(lake, pending, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    run.left = tickers.len() - reached;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chrono::NaiveDate;

    use super::{due, key, key_parts, plan};

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// A key names its ticker (a class share's dot too) and day.
    #[test]
    fn a_key_names_the_ticker_and_day() {
        let k = key("BRK.B", day("2026-10-14"));
        assert_eq!(k, "earnings_BRK.B_20261014");
        assert_eq!(key_parts(&k), Some(("BRK.B", day("2026-10-14"))));
        assert_eq!(key_parts("asked_x"), None);
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    /// Lead 2026-10-29 ③: re-read after the earnings date the stored schedule states — the event
    /// day's evening read and the next run's, then nothing until the next event; read before an
    /// event that has not come, not due however old; never read, due; read today, not due; no
    /// schedule stored, the week.
    #[test]
    fn a_surprise_is_read_again_after_its_earnings_date() {
        let events = [day("2026-07-29"), day("2026-10-28"), day("2027-01-27")];
        let events = Some(&events[..]);
        // Read before the event, the event today (the evening run): due.
        assert!(due(Some(day("2026-10-20")), events, day("2026-10-28")));
        // Read on the event day: due once more the next day, then not.
        assert!(due(Some(day("2026-10-28")), events, day("2026-10-29")));
        assert!(!due(Some(day("2026-10-29")), events, day("2026-10-30")));
        assert!(!due(Some(day("2026-10-29")), events, day("2027-01-26")));
        assert!(due(Some(day("2026-10-29")), events, day("2027-01-27")));
        // Read after July's event, October's not come: not due though 80 days old.
        assert!(!due(Some(day("2026-08-01")), events, day("2026-10-20")));
        // Never read: due; read today: not.
        assert!(due(None, events, day("2026-10-20")));
        assert!(!due(Some(day("2026-10-28")), events, day("2026-10-28")));
        // No schedule stored: the week.
        assert!(!due(Some(day("2026-10-22")), None, day("2026-10-28")));
        assert!(due(Some(day("2026-10-21")), None, day("2026-10-28")));
    }

    /// Lead 2026-10-29 ②: the priority names that are due first, in the priority file's order
    /// (held, then the scenario-stage candidates) — one not due or without a CIK is not read —,
    /// then the rest, never read first, then the oldest read.
    #[test]
    fn the_plan_reads_the_priority_names_first_then_the_oldest() {
        let today = day("2026-10-28");
        let tickers = names(&["AAPL", "HELD", "MSFT", "NEW", "OLD", "READY", "WAIT"]);
        let held = HashMap::from([
            ("AAPL".to_owned(), day("2026-10-10")),
            ("HELD".to_owned(), day("2026-10-27")),
            ("MSFT".to_owned(), day("2026-10-01")),
            ("OLD".to_owned(), day("2026-09-01")),
            ("READY".to_owned(), day("2026-10-20")),
            ("WAIT".to_owned(), day("2026-10-27")),
        ]);
        // HELD and READY reported yesterday; WAIT reports in January; the others have no
        // schedule stored (AAPL, MSFT and OLD past the week, NEW never read).
        let schedules = HashMap::from([
            ("HELD".to_owned(), vec![day("2026-10-27")]),
            ("READY".to_owned(), vec![day("2026-10-27")]),
            ("WAIT".to_owned(), vec![day("2026-07-25"), day("2027-01-25")]),
        ]);
        let priority = names(&["HELD", "WAIT", "NOCIK", "READY", "HELD"]);
        assert_eq!(
            plan(&tickers, &held, &schedules, &priority, today),
            ["HELD", "READY", "NEW", "OLD", "MSFT", "AAPL"]
        );
        // No priority file: the oldest first, as before.
        assert_eq!(
            plan(&tickers, &held, &schedules, &[], today),
            ["NEW", "OLD", "MSFT", "AAPL", "READY", "HELD"]
        );
    }
}
