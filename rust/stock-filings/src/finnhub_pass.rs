//! `stock-filings finnhub-pass` (company_analysis US port, 8f handover 2026-10-15): one Finnhub
//! pass over the US company-analysis coverage — the stored US analyses
//! (`stock_analysis::deep::index`) and the interest symbols (`--symbols-file`) — reading per ticker
//! what is due, so the analysis reads the lake instead of calling Finnhub live:
//!
//! * `/stock/recommendation` every [`RECOMMENDATION_DAYS`] days → analysis `provider_cache.v1`
//!   `source=finnhub` `recommendation_<ticker>_<YYYYMMDD>` (the response verbatim) —
//!   `stock-analysis consensus --market US` maps it to `consensus.v1` `RECOMMENDATION` rows;
//! * `/stock/profile2` every [`PROFILE_DAYS`] days → `profile_<ticker>_<YYYYMMDD>` — the business
//!   facts' fallback when SEC has no 10-K Item 1 (an empty object = a symbol Finnhub does not know,
//!   kept: the read happened).
//!
//! * Due ([`due`]): a ticker read before is read again once its period has passed; a ticker never
//!   read is first read on the day its hash falls on (the day number modulo the period), so a
//!   coverage of about 1,100 names never asks all of them on one day.
//! * Order ([`plan`]): the ticker whose due read is the oldest first, never read first — a pass
//!   the deadline stopped is resumed by the next one.
//! * Pace: one request start every [`SPACING`] (48 a minute): the key's 60 a minute is shared with
//!   the desk's watchlist news and the US market brief. A 401 or 403 (the key refused) or a 429
//!   stops the pass; so does `--deadline-ns` (the job's: the analysis lake takes no writes in the
//!   KR session) — what was read is written, the rest waits for the next pass.
//! * The key (`FINNHUB_API_KEY`, read by name from the env file) rides in the query only: no line
//!   carries the URL.
//! * The day of a key = the New York day of the read.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Duration;

use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use stock_analysis::docstore;
use stock_analysis::provider_cache::{CACHE_SPEC, CacheRow, buckets_of, entry, put};

/// The API's base.
pub const BASE: &str = "https://finnhub.io/api/v1";
/// One request start per this (48 a minute — the key is shared).
pub const SPACING: Duration = Duration::from_millis(1_250);
/// One response's limit.
pub const TIMEOUT: Duration = Duration::from_secs(30);
/// Entries written per cache put.
pub const FLUSH: usize = 100;
/// The provider-cache writer.
pub const WRITER: &str = "stock_filings_finnhub_pass";
/// A recommendation read is read again after this many days.
pub const RECOMMENDATION_DAYS: i64 = 7;
/// A profile read is read again after this many days.
pub const PROFILE_DAYS: i64 = 30;

/// One kind of read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Read {
    /// `/stock/recommendation`.
    Recommendation,
    /// `/stock/profile2`.
    Profile,
}

impl Read {
    /// Every kind, in a ticker's read order.
    pub const ALL: [Read; 2] = [Read::Recommendation, Read::Profile];

    /// The provider-cache kind (the key's first word).
    pub fn kind(self) -> &'static str {
        match self {
            Read::Recommendation => "recommendation",
            Read::Profile => "profile",
        }
    }

    /// The endpoint below [`BASE`].
    pub fn path(self) -> &'static str {
        match self {
            Read::Recommendation => "/stock/recommendation",
            Read::Profile => "/stock/profile2",
        }
    }

    /// Days before a read is due again.
    pub fn every(self) -> i64 {
        match self {
            Read::Recommendation => RECOMMENDATION_DAYS,
            Read::Profile => PROFILE_DAYS,
        }
    }

    /// The cache key of a read of `ticker` on `day`.
    pub fn key(self, ticker: &str, day: NaiveDate) -> String {
        format!("{}_{ticker}_{}", self.kind(), day.format("%Y%m%d"))
    }

    /// Whether `payload` has the endpoint's shape (a list of months · an object).
    pub fn accepts(self, payload: &Value) -> bool {
        match self {
            Read::Recommendation => payload.is_array(),
            Read::Profile => payload.is_object(),
        }
    }
}

/// The ticker and day of a cache key of `read`.
pub fn key_parts(read: Read, key: &str) -> Option<(&str, NaiveDate)> {
    let (ticker, day) = key
        .strip_prefix(read.kind())?
        .strip_prefix('_')?
        .rsplit_once('_')?;
    Some((ticker, NaiveDate::parse_from_str(day, "%Y%m%d").ok()?))
}

/// Each ticker's last read day of `read` (the `source=finnhub` partitions of its kind read once,
/// the records dropped as read).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn held(lake: &Path, read: Read) -> Result<HashMap<String, NaiveDate>, String> {
    let mut out: HashMap<String, NaiveDate> = HashMap::new();
    for bucket in 0..buckets_of(read.kind()) {
        let partition = format!("source=finnhub/kind={}/bucket={bucket:04}", read.kind());
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        for row in rows {
            if let Some((ticker, day)) = key_parts(read, &row.cache_key) {
                let last = out.entry(ticker.to_owned()).or_insert(day);
                *last = (*last).max(day);
            }
        }
    }
    Ok(out)
}

/// A ticker's place in a period (FNV-1a, stable across runs and machines).
fn spread(ticker: &str) -> i64 {
    i64::from(docstore::fnv1a32(ticker.bytes()))
}

/// Whether a read of `ticker` last made on `last` is due `today` (module doc).
pub fn due(ticker: &str, last: Option<NaiveDate>, today: NaiveDate, every: i64) -> bool {
    match last {
        Some(day) => (today - day).num_days() >= every,
        None => {
            i64::from(today.num_days_from_ce()).rem_euclid(every)
                == spread(ticker).rem_euclid(every)
        }
    }
}

/// The tickers with a due read and their due reads, the oldest due read first (never read first),
/// then by ticker.
pub fn plan(
    tickers: &[String],
    held: &BTreeMap<Read, HashMap<String, NaiveDate>>,
    today: NaiveDate,
) -> Vec<(String, Vec<Read>)> {
    let mut out: Vec<(Option<NaiveDate>, String, Vec<Read>)> = Vec::new();
    for ticker in tickers {
        let mut reads = Vec::new();
        let mut oldest: Option<Option<NaiveDate>> = None;
        for read in Read::ALL {
            let last = held.get(&read).and_then(|days| days.get(ticker)).copied();
            if due(ticker, last, today, read.every()) {
                reads.push(read);
                oldest = Some(match oldest {
                    None => last,
                    Some(earlier) => earlier.min(last),
                });
            }
        }
        if let Some(oldest) = oldest {
            out.push((oldest, ticker.clone(), reads));
        }
    }
    out.sort();
    out.into_iter()
        .map(|(_, ticker, reads)| (ticker, reads))
        .collect()
}

/// The coverage: the stored analyses' symbols, then the interest symbols, each once.
pub fn coverage(analysed: Vec<String>, interest: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for ticker in analysed.into_iter().chain(interest) {
        let ticker = ticker.trim().to_owned();
        if !ticker.is_empty() && seen.insert(ticker.clone()) {
            out.push(ticker);
        }
    }
    out
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Tickers planned.
    pub planned: usize,
    /// Reads planned.
    pub reads: usize,
    /// Requests made.
    pub calls: usize,
    /// Responses kept, by kind.
    pub kept: BTreeMap<&'static str, usize>,
    /// Kept responses with nothing in them (an empty list · object).
    pub empty: usize,
    /// Reads that failed, by why.
    pub failed: BTreeMap<&'static str, usize>,
    /// Why the pass stopped early (`FINNHUB_KEY_REFUSED` · `FINNHUB_RATE_LIMITED` · `DEADLINE` ·
    /// `MAX_CALLS`).
    pub stopped: Option<&'static str>,
    /// Reads left for the next pass.
    pub left: usize,
}

/// Reads `plan` (at most `max_calls` requests, none started past `deadline_ns`) with `token`,
/// keeping each response under `today`'s key.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_arguments)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    token: &str,
    plan: &[(String, Vec<Read>)],
    max_calls: usize,
    deadline_ns: Option<i64>,
    today: NaiveDate,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let mut run = Run {
        planned: plan.len(),
        reads: plan.iter().map(|(_, reads)| reads.len()).sum(),
        ..Run::default()
    };
    let mut pending: Vec<CacheRow> = Vec::new();
    let mut attempted = 0;
    'pass: for (ticker, reads) in plan {
        for read in reads {
            if run.calls >= max_calls {
                run.stopped = Some("MAX_CALLS");
                break 'pass;
            }
            let spacing = if run.calls > 0 {
                SPACING
            } else {
                Duration::ZERO
            };
            let start_at = now_ns().saturating_add(i64::try_from(spacing.as_nanos()).unwrap_or(0));
            if deadline_ns.is_some_and(|deadline| start_at >= deadline) {
                run.stopped = Some("DEADLINE");
                break 'pass;
            }
            tokio::time::sleep(spacing).await;
            attempted += 1;
            run.calls += 1;
            let response = client
                .get(format!("{BASE}{}", read.path()))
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
                    break 'pass;
                }
                429 => {
                    run.stopped = Some("FINNHUB_RATE_LIMITED");
                    break 'pass;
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
            if !read.accepts(&payload) {
                *run.failed.entry("shape").or_default() += 1;
                continue;
            }
            run.empty += usize::from(
                payload.as_array().is_some_and(Vec::is_empty)
                    || payload.as_object().is_some_and(serde_json::Map::is_empty),
            );
            let record = json!({"request": {"symbol": ticker}, "payload": payload});
            pending.push(
                entry(
                    "finnhub",
                    &read.key(ticker, today),
                    record.to_string(),
                    WRITER,
                    now_ns(),
                )
                .map_err(|e| e.to_string())?,
            );
            *run.kept.entry(read.kind()).or_default() += 1;
            if pending.len() >= FLUSH {
                put(lake, std::mem::take(&mut pending), now_ns())
                    .map_err(|e| format!("provider_cache put: {e}"))?;
            }
        }
    }
    if !pending.is_empty() {
        put(lake, pending, now_ns()).map_err(|e| format!("provider_cache put: {e}"))?;
    }
    run.left = run.reads - attempted;
    Ok(run)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};

    use chrono::NaiveDate;

    use super::{Read, coverage, due, key_parts, plan};

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// A key names its kind, ticker (a class share's dot too) and day.
    #[test]
    fn a_key_names_the_kind_ticker_and_day() {
        let key = Read::Recommendation.key("BRK.B", day("2026-10-15"));
        assert_eq!(key, "recommendation_BRK.B_20261015");
        assert_eq!(
            key_parts(Read::Recommendation, &key),
            Some(("BRK.B", day("2026-10-15")))
        );
        assert_eq!(key_parts(Read::Profile, &key), None);
        assert_eq!(
            key_parts(Read::Profile, "profile_AAPL_20261015"),
            Some(("AAPL", day("2026-10-15")))
        );
    }

    /// A read is due again once its period passed; never-read tickers fall on one day of the
    /// period each — over the period every one of them, each once.
    #[test]
    fn never_read_tickers_spread_over_the_period() {
        assert!(due("AAPL", Some(day("2026-10-08")), day("2026-10-15"), 7));
        assert!(!due("AAPL", Some(day("2026-10-09")), day("2026-10-15"), 7));
        let tickers: Vec<String> = (0..200).map(|i| format!("T{i}")).collect();
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for offset in 0..7 {
            let today = day("2026-10-15") + chrono::Duration::days(offset);
            for ticker in &tickers {
                if due(ticker, None, today, 7) {
                    *seen.entry(ticker.as_str()).or_default() += 1;
                }
            }
        }
        assert_eq!(seen.len(), tickers.len());
        assert!(seen.values().all(|&n| n == 1));
    }

    /// The oldest due read first, never read first; a ticker with nothing due is not planned.
    #[test]
    fn the_plan_reads_the_oldest_first() {
        let today = day("2026-10-15");
        let tickers: Vec<String> = ["FRESH", "OLD", "OLDER"].map(str::to_owned).to_vec();
        let recommendation = HashMap::from([
            ("FRESH".to_owned(), day("2026-10-14")),
            ("OLD".to_owned(), day("2026-10-01")),
            ("OLDER".to_owned(), day("2026-09-01")),
        ]);
        let profile = HashMap::from([
            ("FRESH".to_owned(), day("2026-10-14")),
            ("OLD".to_owned(), day("2026-10-01")),
            ("OLDER".to_owned(), day("2026-10-10")),
        ]);
        let held = BTreeMap::from([
            (Read::Recommendation, recommendation),
            (Read::Profile, profile),
        ]);
        assert_eq!(
            plan(&tickers, &held, today),
            [
                ("OLDER".to_owned(), vec![Read::Recommendation]),
                ("OLD".to_owned(), vec![Read::Recommendation]),
            ]
        );
    }

    /// The stored analyses first, then the interest symbols, each once.
    #[test]
    fn the_coverage_is_the_union_in_order() {
        assert_eq!(
            coverage(
                vec!["AAPL".into(), "MSFT".into()],
                vec!["MSFT".into(), " NVDA ".into(), String::new()]
            ),
            ["AAPL", "MSFT", "NVDA"]
        );
    }
}
