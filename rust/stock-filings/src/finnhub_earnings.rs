//! `stock-filings finnhub-earnings` (RPT-N3 — `docs/research/2026-10-14-report-gaps-design.md`
//! "RPT-N3–N8"): Finnhub's `/stock/earnings` of the US instruments — each fiscal quarter's EPS as
//! reported against the consensus estimate and the surprise (the free plan's latest four
//! quarters) — kept verbatim in the analysis provider cache (`source=finnhub`, kind `earnings`,
//! key `earnings_<ticker>_<YYYYMMDD>` — one entry per read day, so the reads stay as history) for
//! `stock-analysis consensus --market US`.
//!
//! * The instruments: the US instruments with a CIK (`stock_analysis::statements::us::ciks`).
//! * What is asked ([`plan`]): an instrument never read, then the longest unread one — each read
//!   again once [`FRESH_DAYS`] passed.
//! * Pace: a request start every [`SPACING`] — the free plan's 60 calls a minute is shared with
//!   `finnhub-pass`, the desk's watchlist news and the US market brief
//!   ([`crate::finnhub_pass::SPACING`]). A 401 or 403 (the key refused), a 429 or the deadline
//!   (`--deadline-ns`, the Finnhub job's: no analysis-lake writes in the KR session) stops the run.
//! * The key (`FINNHUB_API_KEY`, read by name from the env file) rides in the query only: no
//!   error line carries the URL.

use std::collections::{BTreeMap, HashMap};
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
/// An instrument read this many days ago is read again.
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

/// What to read (module doc): never read first, then the longest unread past [`FRESH_DAYS`].
pub fn plan(
    instruments: &[String],
    held: &HashMap<String, NaiveDate>,
    today: NaiveDate,
) -> Vec<String> {
    let mut out: Vec<(Option<NaiveDate>, &String)> = instruments
        .iter()
        .filter_map(|ticker| match held.get(ticker) {
            None => Some((None, ticker)),
            Some(day) if (today - *day).num_days() >= FRESH_DAYS => Some((Some(*day), ticker)),
            Some(_) => None,
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, ticker)| ticker.clone()).collect()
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

    use super::{key, key_parts, plan};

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

    /// Never read first, then the longest unread past the week; one read this week waits.
    #[test]
    fn the_plan_reads_the_unread_first() {
        let tickers: Vec<String> = ["AAPL", "MSFT", "NEW", "OLD"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let held = HashMap::from([
            ("AAPL".to_owned(), day("2026-10-10")),
            ("MSFT".to_owned(), day("2026-10-01")),
            ("OLD".to_owned(), day("2026-09-01")),
        ]);
        assert_eq!(
            plan(&tickers, &held, day("2026-10-14")),
            ["NEW", "OLD", "MSFT"]
        );
    }
}
