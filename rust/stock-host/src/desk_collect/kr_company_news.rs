//! `stock-surface kr-company-news` (company_analysis KR port — lead 6e 2026-10-15,
//! `docs/research/2026-10-15-company-analysis-v1-contract-map-kr.md` §2.8): the KR coverage's
//! Naver news searches into analysis `company_news.v1` (`market=KR`,
//! `stock_analysis::company_news`), so the KR company analysis (`stock_analysis::company_kr::news`
//! — the headlines' tone counts in `news_activity`, never the articles) reads the lake instead of
//! searching Naver at every analysis.
//!
//! * The coverage: the stored KR analyses (`stock_analysis::deep::index`) and the interest symbols
//!   (`--symbols-file`), each read once a Seoul day — never read first, then the longest unread
//!   ([`plan`]). `--grade-fill <file>` instead: the file's names alone, no stored analysis — the
//!   stock grade's input fill (`stock_analysis::grade_inputs`, 정민님 2026-10-28: the names that
//!   need a grade, only what they lack), on the same once-a-day rule.
//! * The query: the OpenDART company profile's `stock_name` (the name the retired Python producer
//!   searched, kept so the relevance rule tuned on it holds), read
//!   from the analysis lake's provider cache (`source=dart`, `company_<corp code>`, the profile the
//!   company analysis keeps; the corp code from `instrument_reference` `opendart_corp_code`,
//!   `stock_analysis::statements::kr::corp_codes`). A ticker without either is a `FAILED:NO_NAME`
//!   read and Naver is not asked — never another name: the relevance rule is tuned on that name. A
//!   preferred share has no corp code of its own until the issuer link (KR map §0) is ported.
//! * The search: [`fetch_naver_page`] (`display=100`, newest first — the desk's Naver read; the
//!   keys by name from `--producer-env-file`, no value printed), paged (`start` 1, 101, … at most
//!   [`MAX_PAGES`]) until an item is older than the days the read covers (the
//!   `stock_analysis::story_inputs::NEWS_MAX_GAP_DAYS` days before the read day) or a page comes
//!   back short (G2-T4 2026-10-19 MED 3: one page of 100 left a large company's earlier days
//!   under-counted, read as covered). A search stopped before that (`--max-calls`, the deadline,
//!   the pages, a later page failing) states what it covered: the read's `window_from` = the day
//!   after its oldest listed item — a day partly listed is never counted. Every item with a dated
//!   `pubDate` is kept raw; the relevance and date rules are the readers'.
//! * The ticker resolves through the KR symbol master at the read; an unresolved one is a
//!   `FAILED:UNRESOLVED` read and Naver is not asked.
//! * One request every [`SPACING`]; none past `--deadline-ns` or past `--max-calls`; a commit every
//!   [`FLUSH`] tickers read (what was read stays committed).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::Value;
use stock_analysis::company_news::{
    self as news, EMPTY, KR, NO_NAME, NewsRow, OK, UNRESOLVED, naver_item, naver_read_row,
};
use stock_analysis::compute::CommitReport;
use stock_stream::public_http::PublicHttp;

use super::PublicJson;
use super::kr_market_news::{fetch_naver_page, item_date, item_url, text_of};
use super::producer::ProducerKeys;

/// Items asked per search (`fetch_naver_news(display=100)`).
pub const DISPLAY: usize = 100;
/// Pages of one search at most (Naver's `start` ≤ 1000 at [`DISPLAY`]).
pub const MAX_PAGES: usize = 10;
/// One request start per this.
pub const SPACING: Duration = Duration::from_millis(120);
/// Tickers read between commits.
pub const FLUSH: usize = 100;
/// Requests a run makes at most, by default.
pub const DEFAULT_MAX_CALLS: usize = 2_000;

const USAGE: &str = "stock-surface kr-company-news --data-root <data> --producer-env-file <env> \
                     [--symbols-file <file> | --grade-fill <file>] [--max-calls 2000] \
                     [--deadline-ns N] [--dry-run]";

/// The coverage tickers due (module doc): never read first, then the longest unread; a ticker read
/// on `today` waits.
pub fn plan(
    tickers: &[String],
    held: &HashMap<String, NaiveDate>,
    today: NaiveDate,
) -> Vec<String> {
    let mut out: Vec<(Option<NaiveDate>, &String)> = tickers
        .iter()
        .filter_map(|ticker| match held.get(ticker) {
            None => Some((None, ticker)),
            Some(day) if *day < today => Some((Some(*day), ticker)),
            Some(_) => None,
        })
        .collect();
    out.sort();
    out.into_iter().map(|(_, ticker)| ticker.clone()).collect()
}

/// The stored OpenDART profile's `stock_name` (`{"cache_date", "corp_code", "payload": <company.json>}`).
pub fn profile_name(record: &str) -> Option<String> {
    let value: Value = serde_json::from_str(record).ok()?;
    let name = value["payload"]["stock_name"].as_str()?.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Each of `tickers`' search name (module doc).
///
/// # Errors
///
/// The analysis lake cannot be read.
pub fn names(
    lake: &Path,
    tickers: &[String],
    now_ns: i64,
) -> Result<HashMap<String, String>, String> {
    let corps =
        stock_analysis::statements::kr::corp_codes(lake, now_ns).map_err(|e| e.to_string())?;
    let keys: Vec<String> = tickers
        .iter()
        .filter_map(|ticker| corps.get(ticker))
        .map(|corp| format!("company_{corp}"))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let rows =
        stock_analysis::provider_cache::get(lake, "dart", &keys).map_err(|e| e.to_string())?;
    Ok(tickers
        .iter()
        .filter_map(|ticker| {
            let corp = corps.get(ticker)?;
            let row = rows.get(&format!("company_{corp}"))?;
            Some((ticker.clone(), profile_name(&row.record)?))
        })
        .collect())
}

/// The status of a failed search: `FAILED:` + the exception name the fetch states.
fn failed_status(why: &str) -> String {
    let code = why.split(':').next().unwrap_or_default().trim();
    format!("FAILED:{}", if code.is_empty() { "NAVER" } else { code })
}

/// What [`run`] did.
#[derive(Clone, Debug, Default)]
pub struct Run {
    /// Tickers planned.
    pub planned: usize,
    /// Searches made.
    pub calls: usize,
    /// Items kept.
    pub items: usize,
    /// Reads `OK`.
    pub ok: usize,
    /// Reads `EMPTY`.
    pub empty: usize,
    /// Tickers without a name (Naver not asked).
    pub no_name: usize,
    /// Tickers the symbol master did not resolve (Naver not asked).
    pub unresolved: usize,
    /// Failed searches, by status.
    pub failed: BTreeMap<String, usize>,
    /// Why the run stopped early (`MAX_CALLS` · `DEADLINE`).
    pub stopped: Option<&'static str>,
    /// Tickers left for the next run.
    pub left: usize,
    /// The commits.
    pub commits: Vec<CommitReport>,
}

/// Searches `plan` (module doc), committing every [`FLUSH`] tickers and at the end.
///
/// # Errors
///
/// The lake refused a commit (what was committed stays).
#[allow(clippy::too_many_arguments)]
pub async fn run<H: PublicJson>(
    http: &H,
    lake: &Path,
    keys: (&str, &str),
    plan: &[String],
    names: &HashMap<String, String>,
    resolve: impl Fn(&str, i64) -> Result<String, String>,
    max_calls: usize,
    deadline_ns: Option<i64>,
    today: NaiveDate,
    collected_ns: i64,
    now_ns: impl Fn() -> i64,
) -> Result<Run, String> {
    let mut run = Run {
        planned: plan.len(),
        ..Run::default()
    };
    let mut pending: Vec<NewsRow> = Vec::new();
    let mut pending_tickers = 0;
    let mut reached = 0;
    for ticker in plan {
        if run.calls >= max_calls {
            run.stopped = Some("MAX_CALLS");
            break;
        }
        if deadline_ns.is_some_and(|deadline| now_ns() >= deadline) {
            run.stopped = Some("DEADLINE");
            break;
        }
        reached += 1;
        pending_tickers += 1;
        let at = now_ns();
        let name = names.get(ticker).map(String::as_str);
        let instrument = match resolve(ticker, at) {
            Ok(instrument) => instrument,
            Err(_) => {
                run.unresolved += 1;
                pending.push(naver_read_row(
                    ticker,
                    None,
                    name,
                    today,
                    None,
                    UNRESOLVED,
                    at,
                    collected_ns,
                ));
                continue;
            }
        };
        let Some(name) = name else {
            run.no_name += 1;
            pending.push(naver_read_row(
                ticker,
                Some(&instrument),
                None,
                today,
                None,
                NO_NAME,
                at,
                collected_ns,
            ));
            continue;
        };
        // The first day the read covers (module doc), Seoul midnight.
        let window_ns = seoul_midnight_ns(
            today
                - chrono::Duration::days(i64::from(
                    stock_analysis::story_inputs::NEWS_MAX_GAP_DAYS,
                )),
        );
        let mut items: Vec<serde_json::Map<String, Value>> = Vec::new();
        let mut complete = false;
        let mut first_failure: Option<String> = None;
        let mut later_failure: Option<String> = None;
        for page in 0..MAX_PAGES {
            if page > 0 && (run.calls >= max_calls || deadline_ns.is_some_and(|d| now_ns() >= d)) {
                break;
            }
            if run.calls > 0 {
                tokio::time::sleep(SPACING).await;
            }
            run.calls += 1;
            match fetch_naver_page(http, name, keys, DISPLAY, 1 + page * DISPLAY).await {
                Ok(listed) => {
                    let short = listed.len() < DISPLAY;
                    let oldest = listed.iter().filter_map(item_ns).min();
                    items.extend(listed);
                    if short || oldest.is_some_and(|ns| ns < window_ns) {
                        complete = true;
                        break;
                    }
                }
                Err(why) if page == 0 => {
                    first_failure = Some(why);
                    break;
                }
                Err(why) => {
                    later_failure = Some(why);
                    break;
                }
            }
        }
        let received = now_ns();
        if let Some(why) = &later_failure {
            *run.failed.entry(failed_status(why)).or_default() += 1;
        }
        let answer = match first_failure {
            Some(why) => Err(why),
            None => Ok(items),
        };
        match answer {
            Ok(items) => {
                let mut kept = 0_i64;
                let mut keys_seen: BTreeSet<String> = BTreeSet::new();
                let mut oldest_ns: Option<i64> = None;
                for item in &items {
                    let Some(published_ns) = item_ns(item) else {
                        continue;
                    };
                    let row = naver_item(
                        ticker,
                        &instrument,
                        name,
                        &text_of(item, "pubDate"),
                        published_ns,
                        &text_of(item, "title"),
                        &text_of(item, "description"),
                        &item_url(item),
                        received,
                        collected_ns,
                    );
                    oldest_ns = Some(oldest_ns.map_or(published_ns, |o| o.min(published_ns)));
                    if keys_seen.insert(row.item_key.clone()) {
                        kept += 1;
                    }
                    pending.push(row);
                }
                run.items += usize::try_from(kept).unwrap_or_default();
                let status = if kept > 0 { OK } else { EMPTY };
                if kept > 0 {
                    run.ok += 1;
                } else {
                    run.empty += 1;
                }
                let mut read = naver_read_row(
                    ticker,
                    Some(&instrument),
                    Some(name),
                    today,
                    Some(kept),
                    status,
                    received,
                    collected_ns,
                );
                if !complete {
                    // What the stopped search covered: the days after its oldest listed item.
                    let from =
                        oldest_ns.map_or(today, |ns| seoul_day(ns) + chrono::Duration::days(1));
                    read.window_from = Some(stock_analysis::time::date32(from.min(today)));
                }
                pending.push(read);
            }
            Err(why) => {
                let status = failed_status(&why);
                *run.failed.entry(status.clone()).or_default() += 1;
                pending.push(naver_read_row(
                    ticker,
                    Some(&instrument),
                    Some(name),
                    today,
                    None,
                    &status,
                    received,
                    collected_ns,
                ));
            }
        }
        if pending_tickers >= FLUSH {
            let reports =
                news::commit(lake, std::mem::take(&mut pending)).map_err(|e| e.to_string())?;
            run.commits.extend(reports);
            pending_tickers = 0;
        }
    }
    if !pending.is_empty() {
        let reports = news::commit(lake, pending).map_err(|e| e.to_string())?;
        run.commits.extend(reports);
    }
    run.left = plan.len() - reached;
    Ok(run)
}

/// The symbols of a symbols file: one a line, each once; blanks, `#` comments and a BOM skipped
/// (`stock_filings::scope::symbols`' rule).
fn symbols_of(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let symbol = line.trim().trim_start_matches('\u{feff}');
        if symbol.is_empty() || symbol.starts_with('#') || out.iter().any(|s| s == symbol) {
            continue;
        }
        out.push(symbol.to_owned());
    }
    out
}

fn now_ns() -> i64 {
    chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX)
}

/// Seoul's offset (+09:00 without daylight saving since 1988).
fn seoul() -> chrono::FixedOffset {
    chrono::FixedOffset::east_opt(9 * 3600).expect("+09:00 is a valid offset")
}

/// The Seoul day of the UTC instant `ns`.
fn seoul_day(ns: i64) -> NaiveDate {
    chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(ns)
        .with_timezone(&seoul())
        .date_naive()
}

/// Seoul midnight of `day`, UTC ns.
fn seoul_midnight_ns(day: NaiveDate) -> i64 {
    day.and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(seoul()).single())
        .and_then(|t| t.timestamp_nanos_opt())
        .unwrap_or(i64::MIN)
}

/// An item's publication instant (UTC ns) when its `pubDate` is dated ([`item_date`]).
fn item_ns(item: &serde_json::Map<String, Value>) -> Option<i64> {
    item_date(item)?.utc_micros().checked_mul(1_000)
}

/// `stock-surface kr-company-news` (module doc): exit 0 = done (a `--max-calls` or deadline stop
/// included — the rest is the next run's) · 2 = a search failed, or no Naver keys · 3 = the lake ·
/// 1 = usage.
#[allow(clippy::too_many_lines)]
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let (mut data_root, mut env_file, mut symbols_file) =
        (None::<PathBuf>, None::<PathBuf>, None::<PathBuf>);
    let mut grade_fill = None::<PathBuf>;
    let (mut max_calls, mut deadline_ns, mut dry_run) = (DEFAULT_MAX_CALLS, None::<i64>, false);
    let mut args = args.into_iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--data-root" => data_root = args.next().map(PathBuf::from),
            "--producer-env-file" => env_file = args.next().map(PathBuf::from),
            "--symbols-file" => symbols_file = args.next().map(PathBuf::from),
            "--grade-fill" => grade_fill = args.next().map(PathBuf::from),
            "--max-calls" => match args.next().and_then(|v| v.parse::<usize>().ok()) {
                Some(value) if value > 0 => max_calls = value,
                _ => {
                    eprintln!("--max-calls needs a positive count; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--deadline-ns" => match args.next().and_then(|v| v.parse::<i64>().ok()) {
                Some(value) if value > 0 => deadline_ns = Some(value),
                _ => {
                    eprintln!("--deadline-ns needs a positive instant; {USAGE}");
                    return ExitCode::from(1);
                }
            },
            "--dry-run" => dry_run = true,
            other => {
                eprintln!("unknown flag {other}; {USAGE}");
                return ExitCode::from(1);
            }
        }
    }
    let Some(data_root) = data_root else {
        eprintln!("--data-root required; {USAGE}");
        return ExitCode::from(1);
    };
    let lake = data_root.join("lake").join("analysis");
    let canonical = data_root.join("lake").join("canonical");
    let lake_error = |why: String| {
        println!(
            "{}",
            serde_json::json!({"producer": "kr-company-news", "lake_error": why})
        );
        ExitCode::from(3)
    };
    if grade_fill.is_some() && symbols_file.is_some() {
        eprintln!("--grade-fill reads its file's names alone, not beside --symbols-file; {USAGE}");
        return ExitCode::from(1);
    }
    // The grade fill (module doc): the file's names alone — never the stored analyses' coverage.
    let analysed: Vec<String> = if grade_fill.is_some() {
        Vec::new()
    } else {
        match stock_analysis::deep::index(&lake, KR) {
            Ok(index) => index.into_iter().map(|identity| identity.symbol).collect(),
            Err(e) => return lake_error(format!("analysis_deep KR: {e}")),
        }
    };
    let interest = match grade_fill.as_ref().or(symbols_file.as_ref()) {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(text) => symbols_of(&text),
            Err(why) => {
                eprintln!(
                    "--symbols-file / --grade-fill unreadable: {}: {why}",
                    path.display()
                );
                return ExitCode::from(1);
            }
        },
        None => Vec::new(),
    };
    let mut seen = BTreeSet::new();
    let tickers: Vec<String> = analysed
        .into_iter()
        .chain(interest)
        .map(|ticker| ticker.trim().to_owned())
        .filter(|ticker| !ticker.is_empty() && seen.insert(ticker.clone()))
        .collect();
    let started = now_ns();
    // Seoul has kept +09:00 without daylight saving since 1988.
    let seoul = chrono::FixedOffset::east_opt(9 * 3600).expect("+09:00 is a valid offset");
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(started)
        .with_timezone(&seoul)
        .date_naive();
    let last_month = chrono::Datelike::with_day(&today, 1)
        .and_then(|first| first.pred_opt())
        .unwrap_or(today);
    let months = [
        last_month.format("%Y-%m").to_string(),
        today.format("%Y-%m").to_string(),
    ];
    let held = match news::read_days(&lake, KR, &months) {
        Ok(held) => held,
        Err(e) => return lake_error(format!("company_news KR: {e}")),
    };
    let planned = plan(&tickers, &held, today);
    let named = match names(&lake, &planned, started) {
        Ok(named) => named,
        Err(why) => return lake_error(format!("names: {why}")),
    };
    if dry_run || planned.is_empty() {
        println!(
            "{}",
            serde_json::json!({
                "producer": "kr-company-news", "coverage": tickers.len(),
                "planned": planned.len(), "named": named.len(), "dry_run": dry_run,
            })
        );
        return ExitCode::SUCCESS;
    }
    let source_error = |why: &str| {
        println!(
            "{}",
            serde_json::json!({"producer": "kr-company-news", "error": why})
        );
        ExitCode::from(2)
    };
    // The keys are read by name (the producer file's two Naver names only) and go into the
    // request headers only — no line carries them.
    let keys = match &env_file {
        Some(path) => ProducerKeys::read(path),
        None => ProducerKeys::absent("--producer-env-file not given"),
    };
    let (Some(client_id), Some(client_secret)) =
        (keys.get("NAVER_CLIENT_ID"), keys.get("NAVER_CLIENT_SECRET"))
    else {
        return source_error("NAVER_KEYS_MISSING");
    };
    let master = match stock_symbol::arrow_io::load_committed(
        &canonical,
        stock_domain::market::MarketId::Kr,
    ) {
        Ok(master) => master,
        Err(e) => return lake_error(format!("KR symbol master: {e}")),
    };
    let resolve = |ticker: &str, at_ns: i64| {
        use stock_symbol::{Resolution, ResolveQuery, Resolver};
        match master.resolve(&ResolveQuery::any_venue("kis", ticker, at_ns)) {
            Resolution::Resolved { instrument, .. } => Ok(instrument.as_str().to_owned()),
            other => Err(other.code().to_owned()),
        }
    };
    let http = match PublicHttp::new("stock-surface kr-company-news") {
        Ok(http) => http,
        Err(_) => return source_error("HTTP_CLIENT"),
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(_) => return source_error("RUNTIME"),
    };
    let outcome = runtime.block_on(run(
        &http,
        &lake,
        (client_id, client_secret),
        &planned,
        &named,
        resolve,
        max_calls,
        deadline_ns,
        today,
        started,
        now_ns,
    ));
    match outcome {
        Ok(done) => {
            println!(
                "{}",
                serde_json::json!({
                    "producer": "kr-company-news", "coverage": tickers.len(),
                    "planned": done.planned, "named": named.len(), "calls": done.calls,
                    "items": done.items, "ok": done.ok, "empty": done.empty,
                    "no_name": done.no_name, "unresolved": done.unresolved,
                    "failed": done.failed, "stopped": done.stopped, "left": done.left,
                    "commits": done.commits.iter().map(|c| serde_json::json!({
                        "partition": c.partition, "generation": c.generation, "written": c.written,
                    })).collect::<Vec<_>>(),
                })
            );
            if done.failed.is_empty() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(2)
            }
        }
        Err(why) => lake_error(why),
    }
}

#[cfg(test)]
mod tests {
    use super::super::kr_market_news::NAVER_NEWS_URL;
    use super::super::testing::{FakeHttp, scratch_dir};
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("a date")
    }

    /// Never read first, then the longest unread; a ticker read today waits.
    #[test]
    fn the_plan_reads_each_ticker_once_a_day() {
        let tickers: Vec<String> = ["005930", "000660", "035720"].map(str::to_owned).to_vec();
        let held = HashMap::from([
            ("005930".to_owned(), day("2026-10-14")),
            ("000660".to_owned(), day("2026-10-15")),
        ]);
        assert_eq!(
            plan(&tickers, &held, day("2026-10-15")),
            ["035720", "005930"]
        );
    }

    /// The name is the stored profile's `stock_name`, trimmed; a blank or absent one is no name.
    #[test]
    fn the_name_is_the_stored_profiles() {
        let record = r#"{"cache_date": "20261015", "corp_code": "00126380",
            "payload": {"status": "000", "stock_name": " 삼성전자 ", "corp_name": "삼성전자(주)"}}"#;
        assert_eq!(profile_name(record).as_deref(), Some("삼성전자"));
        assert_eq!(profile_name(r#"{"payload": {"stock_name": " "}}"#), None);
        assert_eq!(profile_name("{}"), None);
        assert_eq!(
            failed_status("NaverNewsError: HTTP 429"),
            "FAILED:NaverNewsError"
        );
    }

    /// A search keeps every dated item raw, the read says how many; an unresolved ticker and a
    /// ticker without a name are reads, not searches.
    #[tokio::test]
    async fn a_run_keeps_the_raw_items_and_states_every_read() {
        let lake = scratch_dir("kr-company-news");
        let mut http = FakeHttp::default();
        http.by_query.insert(
            format!("{NAVER_NEWS_URL}?query=삼성전자"),
            Ok(serde_json::json!({"items": [
                {"title": "<b>삼성전자</b> 실적", "description": "d", "originallink": "https://a.example/1",
                 "link": "https://n.example/1", "pubDate": "Thu, 15 Oct 2026 09:10:00 +0900"},
                {"title": "no date", "description": "", "link": "https://n.example/2", "pubDate": ""}
            ]})),
        );
        let names = HashMap::from([("005930".to_owned(), "삼성전자".to_owned())]);
        let plan: Vec<String> = ["005930", "000660", "999999"].map(str::to_owned).to_vec();
        let resolve = |ticker: &str, _at: i64| match ticker {
            "999999" => Err("UNKNOWN".to_owned()),
            other => Ok(format!("KR-{other}")),
        };
        let done = run(
            &http,
            &lake,
            ("id", "secret"),
            &plan,
            &names,
            resolve,
            10,
            None,
            day("2026-10-15"),
            7,
            || 1_792_030_000_000_000_000,
        )
        .await
        .expect("a run");
        assert_eq!((done.calls, done.items, done.ok), (1, 1, 1));
        assert_eq!((done.no_name, done.unresolved, done.left), (1, 1, 0));
        let months = ["2026-10".to_owned()];
        let rows = news::read_instrument(&lake, KR, "005930", &months).expect("rows");
        let item = rows.iter().find(|r| !r.is_read()).expect("an item");
        assert_eq!(item.headline.as_deref(), Some("<b>삼성전자</b> 실적"));
        assert_eq!(item.url.as_deref(), Some("https://a.example/1"));
        assert_eq!(item.published_at_ns, Some(1_792_023_000_000_000_000));
        let read = rows.iter().find(|r| r.is_read()).expect("a read");
        assert_eq!((read.status.as_deref(), read.items), (Some(OK), Some(1)));
        let other = news::read_instrument(&lake, KR, "000660", &months).expect("rows");
        assert_eq!(other[0].status.as_deref(), Some(NO_NAME));
        let unknown = news::read_instrument(&lake, KR, "999999", &months).expect("rows");
        assert_eq!(
            (
                unknown[0].status.as_deref(),
                unknown[0].instrument_id.as_deref()
            ),
            (Some(UNRESOLVED), None)
        );
    }

    /// One page of `n` items of `day` (`"Wed, 14 Oct 2026"`), each its own link.
    fn page(day: &str, n: usize, tag: &str) -> Value {
        let items: Vec<Value> = (0..n)
            .map(|k| {
                serde_json::json!({
                    "title": format!("삼성전자 {tag}{k}"),
                    "description": "",
                    "link": format!("https://n.example/{tag}{k}"),
                    "pubDate": format!("{day} {:02}:{:02}:00 +0900", 23 - k / 60, 59 - k % 60),
                })
            })
            .collect();
        serde_json::json!({ "items": items })
    }

    /// A large company's search pages until an item is older than the days the read covers (the
    /// three before it); stopped before that (`--max-calls`), the read states what it covered —
    /// the days after its oldest listed item (G2-T4 MED 3).
    #[tokio::test]
    async fn a_search_pages_until_it_reaches_before_the_days_it_covers() {
        let mut http = FakeHttp::default();
        http.by_query.insert(
            format!("{NAVER_NEWS_URL}?query=삼성전자"),
            Ok(page("Wed, 14 Oct 2026", DISPLAY, "a")),
        );
        http.by_query.insert(
            format!("{NAVER_NEWS_URL}?start=101"),
            Ok(page("Tue, 13 Oct 2026", DISPLAY, "b")),
        );
        http.by_query.insert(
            format!("{NAVER_NEWS_URL}?start=201"),
            Ok(page("Sun, 11 Oct 2026", DISPLAY, "c")),
        );
        let names = HashMap::from([("005930".to_owned(), "삼성전자".to_owned())]);
        let plan: Vec<String> = vec!["005930".to_owned()];
        let resolve = |ticker: &str, _at: i64| Ok::<_, String>(format!("KR-{ticker}"));
        let months = ["2026-10".to_owned()];
        let read_of = |lake: &Path| {
            news::read_instrument(lake, KR, "005930", &months)
                .expect("rows")
                .into_iter()
                .find(|r| r.is_read())
                .expect("a read")
        };

        let whole = scratch_dir("kr-company-news-pages");
        let done = run(
            &http,
            &whole,
            ("id", "secret"),
            &plan,
            &names,
            resolve,
            10,
            None,
            day("2026-10-15"),
            7,
            || 1_792_030_000_000_000_000,
        )
        .await
        .expect("a run");
        assert_eq!((done.calls, done.items), (3, 3 * DISPLAY));
        let read = read_of(&whole);
        assert_eq!(read.items, Some(i64::try_from(3 * DISPLAY).expect("count")));
        assert_eq!(read.window_from, None, "the three days are listed whole");

        let stopped = scratch_dir("kr-company-news-stopped");
        let done = run(
            &http,
            &stopped,
            ("id", "secret"),
            &plan,
            &names,
            resolve,
            2,
            None,
            day("2026-10-15"),
            7,
            || 1_792_030_000_000_000_000,
        )
        .await
        .expect("a run");
        assert_eq!(done.calls, 2);
        let read = read_of(&stopped);
        assert_eq!(
            read.window_from,
            Some(stock_analysis::time::date32(day("2026-10-14"))),
            "the 13th is partly listed: only the 14th is covered"
        );
        let calls = http.calls.lock().expect("calls").clone();
        assert!(
            calls
                .iter()
                .any(|c| c.contains("?start&query&display&sort")),
            "{calls:?}"
        );
    }
}
