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
//!   kept: the read happened);
//! * `/company-news` of the read day − [`NEWS_DAYS`] … the read day, daily → `company_news.v1`
//!   (`stock_analysis::company_news`: the items and the read — `OK` · `EMPTY` · `FAILED:<code>`;
//!   the ticker resolved through the US symbol master at the read, an unresolved one not asked),
//!   committed once per touched month at the end of the pass;
//! * `/calendar/earnings` of the read day − [`CALENDAR_BACK_DAYS`] … + [`CALENDAR_AHEAD_DAYS`] (one
//!   call for the history and the upcoming event) → `calendar_<ticker>_<YYYYMMDD>`
//!   (`{"request": {"symbol", "from", "to"}, "payload"}`) — the report's upcoming earnings and its
//!   earnings history. Due ([`calendar_due`]): never read, or daily while the last read's next
//!   event is at most [`CALENDAR_NEAR_DAYS`] away (or has passed), else every
//!   [`CALENDAR_DAYS`] days.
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
use stock_analysis::company_news;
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
/// The news window: the read day and the days before it (the Python's cutoff − 30 days).
pub const NEWS_DAYS: i64 = 30;
/// A recommendation read is read again after this many days.
pub const RECOMMENDATION_DAYS: i64 = 7;
/// A profile read is read again after this many days.
pub const PROFILE_DAYS: i64 = 30;
/// A calendar read far from an event is read again after this many days.
pub const CALENDAR_DAYS: i64 = 7;
/// A calendar read whose next event is this close is read again daily.
pub const CALENDAR_NEAR_DAYS: i64 = 14;
/// The calendar read's window before the read day (the earnings history, ~6 quarters).
pub const CALENDAR_BACK_DAYS: i64 = 550;
/// The calendar read's window after the read day (the upcoming event).
pub const CALENDAR_AHEAD_DAYS: i64 = 120;

/// One kind of read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Read {
    /// `/stock/recommendation`.
    Recommendation,
    /// `/stock/profile2`.
    Profile,
    /// `/calendar/earnings`.
    Calendar,
    /// `/company-news` (into `company_news.v1`, not the cache).
    News,
}

impl Read {
    /// Every kind, in a ticker's read order.
    pub const ALL: [Read; 4] = [
        Read::News,
        Read::Calendar,
        Read::Recommendation,
        Read::Profile,
    ];

    /// The provider-cache kind (the key's first word).
    pub fn kind(self) -> &'static str {
        match self {
            Read::Recommendation => "recommendation",
            Read::Profile => "profile",
            Read::Calendar => "calendar",
            Read::News => "news",
        }
    }

    /// The endpoint below [`BASE`].
    pub fn path(self) -> &'static str {
        match self {
            Read::Recommendation => "/stock/recommendation",
            Read::Profile => "/stock/profile2",
            Read::Calendar => "/calendar/earnings",
            Read::News => "/company-news",
        }
    }

    /// Days before a read is due again.
    pub fn every(self) -> i64 {
        match self {
            Read::Recommendation => RECOMMENDATION_DAYS,
            Read::Profile => PROFILE_DAYS,
            Read::Calendar => CALENDAR_DAYS,
            Read::News => 1,
        }
    }

    /// The cache key of a read of `ticker` on `day`.
    pub fn key(self, ticker: &str, day: NaiveDate) -> String {
        format!("{}_{ticker}_{}", self.kind(), day.format("%Y%m%d"))
    }

    /// Whether `payload` has the endpoint's shape (a list of months · an object · an object with
    /// the `earningsCalendar` list).
    pub fn accepts(self, payload: &Value) -> bool {
        match self {
            Read::Recommendation | Read::News => payload.is_array(),
            Read::Profile => payload.is_object(),
            Read::Calendar => payload["earningsCalendar"].is_array(),
        }
    }

    /// The read's window on `today` (the calendar's, the news').
    pub fn window_days(self, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
        match self {
            Read::Calendar => Some((
                today - chrono::Duration::days(CALENDAR_BACK_DAYS),
                today + chrono::Duration::days(CALENDAR_AHEAD_DAYS),
            )),
            Read::News => Some((today - chrono::Duration::days(NEWS_DAYS), today)),
            Read::Recommendation | Read::Profile => None,
        }
    }

    /// The query's `from`/`to` beside `symbol` and `token` for a read on `today`.
    pub fn window(self, today: NaiveDate) -> Option<(String, String)> {
        self.window_days(today).map(|(from, to)| {
            (
                from.format("%Y-%m-%d").to_string(),
                to.format("%Y-%m-%d").to_string(),
            )
        })
    }

    /// Whether a kept payload states nothing (an empty list · object · calendar).
    pub fn is_empty(self, payload: &Value) -> bool {
        match self {
            Read::Calendar => payload["earningsCalendar"]
                .as_array()
                .is_none_or(Vec::is_empty),
            Read::Recommendation | Read::Profile | Read::News => {
                payload.as_array().is_some_and(Vec::is_empty)
                    || payload.as_object().is_some_and(serde_json::Map::is_empty)
            }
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

/// Each ticker's next earnings event as its latest calendar read states it: the first `date` on
/// or after the read's day (none when that read lists none). The `calendar` partitions read once.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn next_events(lake: &Path) -> Result<HashMap<String, NaiveDate>, String> {
    Ok(calendars(lake)?
        .into_iter()
        .filter_map(|(ticker, (day, dates))| {
            dates
                .into_iter()
                .find(|date| *date >= day)
                .map(|next| (ticker, next))
        })
        .collect())
}

/// Each ticker's latest calendar read: its day and every event `date` it lists, ascending (the
/// earnings history back [`CALENDAR_BACK_DAYS`] and the upcoming event) — the schedule
/// `finnhub-earnings` re-reads a surprise by (`crate::finnhub_earnings::plan`). A read listing no
/// event is absent. The `calendar` partitions read once.
///
/// # Errors
///
/// A partition that cannot be read.
pub fn calendars(lake: &Path) -> Result<HashMap<String, (NaiveDate, Vec<NaiveDate>)>, String> {
    let mut latest: HashMap<String, (NaiveDate, String)> = HashMap::new();
    for bucket in 0..buckets_of(Read::Calendar.kind()) {
        let partition = format!("source=finnhub/kind=calendar/bucket={bucket:04}");
        let (_, rows) = docstore::read::<CacheRow>(lake, &CACHE_SPEC, &partition)
            .map_err(|e| format!("provider_cache {partition}: {e}"))?;
        for row in rows {
            let Some((ticker, day)) = key_parts(Read::Calendar, &row.cache_key) else {
                continue;
            };
            if latest.get(ticker).is_none_or(|(held, _)| day > *held) {
                latest.insert(ticker.to_owned(), (day, row.record));
            }
        }
    }
    let mut out = HashMap::new();
    for (ticker, (day, record)) in latest {
        let Ok(record) = serde_json::from_str::<Value>(&record) else {
            continue;
        };
        let mut dates: Vec<NaiveDate> = record["payload"]["earningsCalendar"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|event| event["date"].as_str())
            .filter_map(|date| NaiveDate::parse_from_str(date, "%Y-%m-%d").ok())
            .collect();
        dates.sort_unstable();
        dates.dedup();
        if !dates.is_empty() {
            out.insert(ticker, (day, dates));
        }
    }
    Ok(out)
}

/// Whether a calendar read last made on `last`, whose next event was `next`, is due `today`
/// (module doc): never read; else not the same day, and a week passed, or the event is at most
/// [`CALENDAR_NEAR_DAYS`] away or already passed.
pub fn calendar_due(last: Option<NaiveDate>, next: Option<NaiveDate>, today: NaiveDate) -> bool {
    let Some(last) = last else {
        return true;
    };
    if last >= today {
        return false;
    }
    if (today - last).num_days() >= CALENDAR_DAYS {
        return true;
    }
    next.is_some_and(|event| (event - today).num_days() <= CALENDAR_NEAR_DAYS)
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
/// then by ticker. `next` = each ticker's next earnings event ([`next_events`]).
pub fn plan(
    tickers: &[String],
    held: &BTreeMap<Read, HashMap<String, NaiveDate>>,
    next: &HashMap<String, NaiveDate>,
    today: NaiveDate,
) -> Vec<(String, Vec<Read>)> {
    let mut out: Vec<(Option<NaiveDate>, String, Vec<Read>)> = Vec::new();
    for ticker in tickers {
        let mut reads = Vec::new();
        let mut oldest: Option<Option<NaiveDate>> = None;
        for read in Read::ALL {
            let last = held.get(&read).and_then(|days| days.get(ticker)).copied();
            let is_due = match read {
                Read::Calendar => calendar_due(last, next.get(ticker).copied(), today),
                Read::News => last.is_none_or(|day| day < today),
                Read::Recommendation | Read::Profile => due(ticker, last, today, read.every()),
            };
            if is_due {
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

/// The grade fill's reads (`--grade-fill`, `stock_analysis::grade_inputs`, 정민님 2026-10-28: the
/// names that need a grade, only what they lack): of `planned`, the company news alone — the read
/// the stock grade's `news_tone` needs —, a ticker with no news due dropped (read today already).
pub fn news_only(planned: Vec<(String, Vec<Read>)>) -> Vec<(String, Vec<Read>)> {
    planned
        .into_iter()
        .filter(|(_, reads)| reads.contains(&Read::News))
        .map(|(ticker, _)| (ticker, vec![Read::News]))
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
    /// The news rows read (`company_news.v1`, items and reads) for the caller's commit.
    pub news: Vec<company_news::NewsRow>,
    /// News entries without a headline or a publication instant (no item).
    pub news_dropped: usize,
}

/// One response's outcome: the payload, or why there is none (`stop` = the pass stops).
enum Answer {
    Payload(Value),
    Failed(&'static str, String),
    Stop(&'static str),
}

async fn ask(
    client: &reqwest::Client,
    read: Read,
    ticker: &str,
    token: &str,
    window: Option<&(String, String)>,
) -> Answer {
    let mut query: Vec<(&str, &str)> = vec![("symbol", ticker), ("token", token)];
    if let Some((from, to)) = window {
        query.push(("from", from.as_str()));
        query.push(("to", to.as_str()));
    }
    let response = match client
        .get(format!("{BASE}{}", read.path()))
        .query(&query)
        .send()
        .await
    {
        Ok(response) => response,
        Err(e) if e.is_timeout() => return Answer::Failed("timeout", "FAILED:TIMEOUT".into()),
        Err(_) => return Answer::Failed("transport", "FAILED:TRANSPORT".into()),
    };
    match response.status().as_u16() {
        200 => {}
        401 | 403 => return Answer::Stop("FINNHUB_KEY_REFUSED"),
        429 => return Answer::Stop("FINNHUB_RATE_LIMITED"),
        status => return Answer::Failed("status", format!("FAILED:HTTP_{status}")),
    }
    let Ok(payload) = response.json::<Value>().await else {
        return Answer::Failed("json", "FAILED:JSON".into());
    };
    if !read.accepts(&payload) {
        return Answer::Failed("shape", "FAILED:SHAPE".into());
    }
    Answer::Payload(payload)
}

/// Reads `plan` (at most `max_calls` requests, none started past `deadline_ns`) with `token`:
/// the cached kinds kept under `today`'s key in the provider cache; the news resolved by `resolve`
/// (`(ticker, instant) → permanent id`, or the status) at the read and returned as
/// `company_news.v1` rows ([`Run::news`]) for the caller's commit — a read that failed (or a
/// ticker the master did not resolve: Finnhub not asked) is a `FAILED:<code>` read row, so a
/// reader tells "not read" from "no news". `collected_ns` = the pass's start.
///
/// # Errors
///
/// The cache refused a write (what was written stays).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub async fn run(
    lake: &Path,
    client: &reqwest::Client,
    token: &str,
    plan: &[(String, Vec<Read>)],
    max_calls: usize,
    deadline_ns: Option<i64>,
    today: NaiveDate,
    collected_ns: i64,
    resolve: impl Fn(&str, i64) -> Result<String, String>,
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
        for &read in reads {
            // A ticker the master does not resolve: its news read row says so; nothing is asked.
            let instrument = if read == Read::News {
                match resolve(ticker, now_ns()) {
                    Ok(id) => Some(id),
                    Err(_) => {
                        attempted += 1;
                        run.news.push(company_news::read_row(
                            ticker,
                            None,
                            today,
                            read.window_days(today),
                            None,
                            company_news::UNRESOLVED,
                            now_ns(),
                            collected_ns,
                        ));
                        *run.failed.entry("unresolved").or_default() += 1;
                        continue;
                    }
                }
            } else {
                None
            };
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
            let window = read.window(today);
            let answer = ask(client, read, ticker, token, window.as_ref()).await;
            let received = now_ns();
            let payload = match answer {
                Answer::Payload(payload) => payload,
                Answer::Stop(why) => {
                    run.stopped = Some(why);
                    break 'pass;
                }
                Answer::Failed(why, status) => {
                    *run.failed.entry(why).or_default() += 1;
                    if read == Read::News {
                        run.news.push(company_news::read_row(
                            ticker,
                            instrument.as_deref(),
                            today,
                            read.window_days(today),
                            None,
                            &status,
                            received,
                            collected_ns,
                        ));
                    }
                    continue;
                }
            };
            run.empty += usize::from(read.is_empty(&payload));
            *run.kept.entry(read.kind()).or_default() += 1;
            if let (Read::News, Some(instrument)) = (read, instrument.as_deref()) {
                let before = run.news.len();
                for entry in payload.as_array().into_iter().flatten() {
                    match company_news::item(entry, ticker, instrument, received, collected_ns) {
                        Some(item) => run.news.push(item),
                        None => run.news_dropped += 1,
                    }
                }
                let items = run.news.len() - before;
                run.news.push(company_news::read_row(
                    ticker,
                    Some(instrument),
                    today,
                    read.window_days(today),
                    Some(i64::try_from(items).unwrap_or(i64::MAX)),
                    if items > 0 {
                        company_news::OK
                    } else {
                        company_news::EMPTY
                    },
                    received,
                    collected_ns,
                ));
                continue;
            }
            let request = match &window {
                Some((from, to)) => json!({"symbol": ticker, "from": from, "to": to}),
                None => json!({"symbol": ticker}),
            };
            let record = json!({"request": request, "payload": payload});
            pending.push(
                entry(
                    "finnhub",
                    &read.key(ticker, today),
                    record.to_string(),
                    WRITER,
                    received,
                )
                .map_err(|e| e.to_string())?,
            );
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

    use super::{Read, calendar_due, coverage, due, key_parts, plan};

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
        let calendar = HashMap::from([
            ("FRESH".to_owned(), day("2026-10-14")),
            ("OLD".to_owned(), day("2026-10-14")),
            ("OLDER".to_owned(), day("2026-10-14")),
        ]);
        let news = HashMap::from([
            ("FRESH".to_owned(), today),
            ("OLD".to_owned(), today),
            ("OLDER".to_owned(), today),
        ]);
        let held = BTreeMap::from([
            (Read::Recommendation, recommendation),
            (Read::Profile, profile),
            (Read::Calendar, calendar),
            (Read::News, news),
        ]);
        assert_eq!(
            plan(&tickers, &held, &HashMap::new(), today),
            [
                ("OLDER".to_owned(), vec![Read::Recommendation]),
                ("OLD".to_owned(), vec![Read::Recommendation]),
            ]
        );
    }

    /// The calendar: never read = due; read today = not; a week old = due; nearer than two weeks
    /// to the next event (or past it) = daily; else weekly. The window brackets the read day.
    #[test]
    fn the_calendar_is_read_daily_near_an_event() {
        let today = day("2026-10-15");
        assert!(calendar_due(None, None, today));
        assert!(!calendar_due(Some(today), Some(day("2026-10-16")), today));
        assert!(calendar_due(Some(day("2026-10-08")), None, today));
        assert!(calendar_due(
            Some(day("2026-10-14")),
            Some(day("2026-10-29")),
            today
        ));
        assert!(calendar_due(
            Some(day("2026-10-14")),
            Some(day("2026-10-13")),
            today
        ));
        assert!(!calendar_due(
            Some(day("2026-10-14")),
            Some(day("2026-11-30")),
            today
        ));
        assert!(!calendar_due(Some(day("2026-10-14")), None, today));
        assert_eq!(
            Read::Calendar.window(today),
            Some(("2025-04-13".to_owned(), "2027-02-12".to_owned()))
        );
        assert_eq!(Read::Profile.window(today), None);
        assert_eq!(
            Read::News.window(today),
            Some(("2026-09-15".to_owned(), "2026-10-15".to_owned()))
        );
        assert!(Read::Calendar.accepts(&serde_json::json!({"earningsCalendar": []})));
        assert!(Read::Calendar.is_empty(&serde_json::json!({"earningsCalendar": []})));
        assert!(!Read::Calendar.accepts(&serde_json::json!([])));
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

    /// The grade fill reads the company news alone: a ticker's other due reads are left for the
    /// daily pass, a ticker whose news was read today is not asked.
    #[test]
    fn the_grade_fill_reads_the_news_alone() {
        let planned = vec![
            ("AAPL".to_owned(), vec![Read::News, Read::Calendar]),
            ("MSFT".to_owned(), vec![Read::Recommendation]),
            ("NVDA".to_owned(), vec![Read::News]),
        ];
        assert_eq!(
            super::news_only(planned),
            [
                ("AAPL".to_owned(), vec![Read::News]),
                ("NVDA".to_owned(), vec![Read::News])
            ]
        );
    }
}
