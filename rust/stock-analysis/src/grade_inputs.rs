//! The stock grade's input fill (정민님 2026-10-28 15:4x: "없으면 호출을 해. 그 위 필터에서 거르고 걸러서
//! 나온 애들 등급 정하면 되잖아"; 16:0x: "모든 종목 전부를 한 번에 하라는 게 아니라 종목분석할 때 나오는
//! 종목만 가지고 그때그때 필요한 거만 호출해서 … 자동매매에 필요한 종목은 미리 해두고"): for the names that need
//! a stock grade, which of its inputs each lacks now, why, and which existing producer can fetch it
//! for that name — the plan the `grade_inputs` data job runs (`scripts/ops/data_jobs/grade_inputs.py`);
//! run again after the fetch, the grade of each name with what arrived, stored as one small record
//! per name ([`GradeRecord`], a file a market-day — [`records_path`]) that the planner reads for the
//! funnel's survivors and the desk for the instrument it opens. `stock-analysis grade-inputs`.
//!
//! # The names — never the universe
//!
//! * The funnel's survivors: the A/B rows of the market's newest `candidate_day` session that did not
//!   fall to C or D later in it (`last_grade` NULL) — the names the planner can enter, each
//!   `--runtime-state` directory's `runtime.sqlite` read-only (FIX-1025 B6's day records, the same
//!   reader as [`crate::capture`]); with the market's held names (`open_positions` with a quantity —
//!   a held lot's grade decides its profile and promotion, `stock-host` `manage::profile`).
//! * Or the names of a symbols file alone (`--symbols-file`: the desk's 종목분석 request, one name).
//!
//! # The items — the grade's own table, as the runner reads it
//!
//! The stock grade's items are its table's ([`grade_table`]), each judged on the name's
//! `scrin_story` columns **as the story run would compute them now**
//! ([`crate::screen_inputs::story_rows_for`] over the stores, the market-wide ranks over every lane,
//! nothing written) and read by the runner's own reader ([`story::readings`] on
//! [`crate::story_inputs::run_value`]); KR's news from the held `company_news.v1` KR items counted at
//! the instant ([`crate::story_inputs::kr_news_tone`], [`crate::story_inputs::kr_news_columns`] — the
//! KR run writes no `ns_*` row, the runner counts at the decision). The grade and its coverage are
//! the strategy's functions' answer on those readings ([`grade_card`] — the one place this module
//! calls into the grade), read, never decided here.
//!
//! # What can be fetched for one name ([`fetch_of`])
//!
//! | item | missing because | fetched by (each its own pace, deadline and due rule) |
//! |---|---|---|
//! | `earn_surprise` (US) | `NO_SURPRISE_ROW` · `SURPRISE_STALE` · `SOURCE_NOT_ACTIVE` · `ROW_ABSENT` | `stock-filings finnhub-earnings --grade-fill`, then `stock-analysis consensus --market US` |
//! | `news_tone` (US) | a read missing, stale or short ([`NEWS_FETCH_CAUSES`]) | `stock-filings finnhub-pass --grade-fill` (the company news alone) |
//! | `news_tone` (KR) | the same | `stock-surface kr-company-news --grade-fill` (Naver, outside the KR session) |
//! | `earn_growth` (KR) | `NO_STATEMENT` · `PERIOD_BASE_MISSING` (a report the cache lacks) | `stock-filings dart-statements --grade-fill` (OpenDART `fnlttSinglAcntAll` of the name's missing reports) — it reaches `fundamental_periods` at the next `analysis_universe KR` (the morning chain's step 5) |
//! | every other item, or another cause | — | none: `NO_NAME_PRODUCER` (the US statements' missing tags, the filings feeds, the flows and the KR estimates are scheduled market passes; the theme baskets and the 13F are market-wide sources) or `CAUSE_NOT_A_MISSING_READ` (the read exists and says so — `ESTIMATE_ZERO`, `BASE_NOT_POSITIVE`, `INPUT_MISSING` …) |
//!
//! A name the symbol master does not resolve, or without a D1 lane, has no story columns: every item
//! `NO_STORY_ROWS`, nothing fetched (no read would give it a grade).
//!
//! # The plan document ([`Plan::to_json`], schema [`SCHEMA`])
//!
//! Per name: its sources, the story session judged, each grade item (`known`, or its `cause`, and
//! the `fetch` asked or why `not_fetched`), the card's `coverage_ppm` and `grade` (or the ungraded
//! cause); per producer the names asked. A cause is never 0 and never blank.
//!
//! # The grade record ([`GradeRecord`], schema [`RECORD_SCHEMA`])
//!
//! `<data>/state/grade_inputs/<M>-<YYYY-MM-DD>.records.json` ([`records_path`], the market's local
//! date of the judgement): one JSON object, `records` by symbol, each the newest judgement of that
//! name that day — market, symbol, as-of, the story session, the grade (or the ungraded cause) and
//! coverage, and per grade item `PRESENT` · `FETCHED_NOW` (missing at the plan, known after the
//! fetch) · `MISSING` with its cause, the producer asked and its outcome, or why none was. Written
//! whole through a temporary file and a rename ([`write_records`]); the job holds one lock a market
//! around it. Nothing in the lakes is written: a story generation rewrites a month partition, a
//! record rewrites one small file.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_strategy::playbook::score::Indicator;
use stock_strategy::playbook::story::{self, NEWS_TONE, StoryContext, StoryReadings};

use crate::error::{Result, invalid};
use crate::feature_commit::OwnedFeature;
use crate::screen_inputs::{Clock, Roots, story_rows_for};
use crate::story_inputs::{
    self as si, STORY_FIELDS, cause_field, held_news, kr_news_columns, kr_news_tone, run_value,
};

/// Rule version of the plan (names, items, the fetch table, the record). `2026-11-03.1`: each
/// market's own grade table (`stock-grade.2026-11-03.1` — the US record's `grade_table` is
/// `GRADE_US`, its items' weights the US table's).
pub const GRADE_INPUTS_RULE: &str = "grade-inputs.2026-11-03.1";
/// The plan document's schema.
pub const SCHEMA: &str = "grade_inputs.v1";
/// The grade record file's schema.
pub const RECORD_SCHEMA: &str = "grade_records.v1";
/// [`GradeRecord::trigger`] of the scheduled fill (the runner's names); a desk request is
/// `request`. Only a batch record decides a runner's admission (정민님 2026-11-03: a desk
/// 종목분석 request re-graded PLTR A -> B mid-session on its news tone and moved the gate).
pub const TRIGGER_BATCH: &str = "batch";

// ── the strategy's grade: the one place this module calls into it ──────────────────────────────

/// The stock grade's items of `market`, in table order (`StoryContext::grade`: KR `GRADE`, the US
/// `GRADE_US` since `stock-grade.2026-11-03.1`).
pub fn grade_table(market: MarketId) -> &'static [Indicator] {
    StoryContext::grade(market).table()
}

/// The grade card's code of `market` (the record's `grade_table`).
pub fn grade_table_code(market: MarketId) -> &'static str {
    StoryContext::grade(market).code()
}

/// Whether `record` was cut on `market`'s current grade table ([`grade_table_code`]): a record of
/// another table (a US record before `stock-grade.2026-11-03.1`, `GRADE`) decides nothing — its
/// readers fall to the runner's own card on the current table.
pub fn record_is_current(record: &GradeRecord, market: MarketId) -> bool {
    record.grade_table == grade_table_code(market)
}

/// A grade: its code (`S` · `A` · `B` · `C`) and the story score it was cut from (ppm), or why there
/// is none.
pub type Grade = std::result::Result<(&'static str, u32), String>;

/// What the strategy's grade says of one name ([`grade_card`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GradeCard {
    /// The card's coverage, ppm.
    pub coverage_ppm: u32,
    /// The [`grade_table`] items the card knows.
    pub known: BTreeSet<&'static str>,
    /// The grade, or the ungraded cause.
    pub grade: Grade,
}

/// The grade of one name's `readings` in `market`: the card (`story::grade_story`, the runner's
/// own function) and its grade (`profile::grade_of`).
pub fn grade_card(market: MarketId, readings: &StoryReadings) -> GradeCard {
    use stock_strategy::playbook::profile::{Graded, grade_of};
    let card = story::grade_story(market, &readings.inputs, &readings.states);
    let grade = match grade_of(&card, &readings.causes) {
        Graded::Grade {
            grade, story_ppm, ..
        } => Ok((grade.code(), story_ppm)),
        Graded::Ungraded { cause } => Err(cause),
    };
    GradeCard {
        coverage_ppm: card.coverage_ppm,
        known: grade_table(market)
            .iter()
            .filter(|row| card.known(row.id))
            .map(|row| row.id)
            .collect(),
        grade,
    }
}

// ── the grade's news, as the AI bundle reads it ───────────────────────────────────────────────

/// Headlines [`us_grade_news`] lists at most, newest first.
pub const NEWS_HEADLINES_MAX: usize = 15;

/// One headline of the grade's recent news window ([`us_grade_news`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewsHeadline {
    /// Publication instant (UTC ns).
    pub published_ns: i64,
    /// Its New York publication day (days since 1970-01-01).
    pub day: i32,
    /// The headline as Finnhub sent it.
    pub title: String,
    /// The publisher Finnhub names.
    pub source: Option<String>,
    /// The article URL.
    pub url: Option<String>,
    /// Its tone under the word list (`crate::news_tone`, the count's own rule).
    pub tone: crate::news_tone::Tone,
    /// The terms that decided the tone.
    pub terms: Vec<&'static str>,
}

/// What the US grade's news item reads of one name at one instant ([`us_grade_news`]).
#[derive(Clone, Debug, PartialEq)]
pub struct GradeNews {
    /// The windows' counts — the grade item reads `recent` (`ns_good_3d` · `ns_bad_3d`).
    pub tone: si::NewsTone,
    /// The recent window's headlines, newest first, at most [`NEWS_HEADLINES_MAX`].
    pub headlines: Vec<NewsHeadline>,
    /// The recent window's headlines in all.
    pub in_window: usize,
    /// The name's `company_news.v1` rows read (items and reads).
    pub rows: usize,
}

/// The US grade's news item of `ticker` at `now_ns` (2026-11-03, 정민님: the AI reads the news the
/// grade reads): the name's `company_news.v1` rows (Finnhub) counted by the story run's own rule —
/// the market date of `now_ns` as the as-of, the reads and items received by it
/// ([`crate::screen_sources::news_entry`], [`si::covered_days`],
/// [`crate::screen_inputs::news_days`], [`si::news_tone`]) — with the headlines of the recent window
/// (the [`si::NEWS_RECENT_DAYS`] days before the newest complete read), each with its tone. US only:
/// a KR (Naver) item may not be an AI input (terms K1 §2.3).
///
/// # Errors
///
/// A partition that cannot be read.
pub fn us_grade_news(analysis: &Path, ticker: &str, now_ns: i64) -> Result<GradeNews> {
    use crate::company_news::{US, read_instrument};
    use crate::news_tone::{Lang, classify};
    use crate::screen_sources::{NewsEntry, TickerNews, news_entry};
    let clock = Clock::new(US, None, now_ns)?;
    let tz = crate::time::market_tz(US)?;
    // The story run's months (`screen_sources::read_news`).
    let from = clock.as_of - si::NEWS_RECENT_DAYS - si::NEWS_BASE_DAYS - si::NEWS_MAX_GAP_DAYS - 2;
    let mut months = BTreeSet::new();
    for day in from..=clock.as_of + 1 {
        if let Some(ns) = crate::time::day_start_ns(tz, day) {
            months.insert(crate::feature_commit::month_of(ns)?);
        }
    }
    let months: Vec<String> = months.into_iter().collect();
    let rows = read_instrument(analysis, US, ticker, &months)?;
    let mut own = TickerNews::default();
    let mut items = Vec::new();
    for row in &rows {
        let Some(entry) = news_entry(row, tz, Lang::En, clock.cutoff_ns, None) else {
            continue;
        };
        if let NewsEntry::Item { day, .. } = entry {
            items.push((day, row));
        }
        own.push(entry);
    }
    let newest = own
        .reads
        .iter()
        .map(|(day, _)| *day)
        .filter(|day| *day <= clock.as_of)
        .max();
    let covered = si::covered_days(&own.reads, clock.as_of);
    let (_, tones) = crate::screen_inputs::news_days(&own, &covered, None);
    let tone = si::news_tone(&tones, newest, clock.as_of);
    let mut headlines: Vec<NewsHeadline> = match tone.as_of {
        Some(newest) => {
            let window = newest - si::NEWS_RECENT_DAYS..newest;
            let mut seen = BTreeSet::new();
            items
                .into_iter()
                .filter(|(day, row)| window.contains(day) && seen.insert(row.item_key.as_str()))
                .filter_map(|(day, row)| {
                    let title = row.headline.as_deref()?.trim();
                    if title.is_empty() {
                        return None;
                    }
                    let verdict = classify(Lang::En, title);
                    Some(NewsHeadline {
                        published_ns: row.published_at_ns?,
                        day,
                        title: title.to_owned(),
                        source: row.source.clone(),
                        url: row.url.clone(),
                        tone: verdict.tone,
                        terms: verdict.terms(),
                    })
                })
                .collect()
        }
        None => Vec::new(),
    };
    headlines.sort_by(|a, b| {
        b.published_ns
            .cmp(&a.published_ns)
            .then_with(|| a.title.cmp(&b.title))
    });
    let in_window = headlines.len();
    headlines.truncate(NEWS_HEADLINES_MAX);
    Ok(GradeNews {
        tone,
        headlines,
        in_window,
        rows: rows.len(),
    })
}

// ── what can be fetched for one name ──────────────────────────────────────────────────────────

/// The news causes a read fixes: no read, a stale or partial one, a window the reads start inside.
pub const NEWS_FETCH_CAUSES: [&str; 7] = [
    "READ_STALE",
    "READ_GAP",
    "NOT_IN_COVERAGE",
    "WINDOW_SHORT",
    "NEWS_COUNT_HISTORY_SHORT",
    "SOURCE_NOT_ACTIVE",
    "ROW_ABSENT",
];

/// The surprise causes a read (and the consensus produce) fixes.
pub const SURPRISE_FETCH_CAUSES: [&str; 4] = [
    "NO_SURPRISE_ROW",
    "SURPRISE_STALE",
    "SOURCE_NOT_ACTIVE",
    "ROW_ABSENT",
];

/// The KR earnings-growth causes a report the cache lacks explains (`stock-filings dart-statements`
/// asks a name's missing reports; `INPUT_MISSING` — a value the filed statement lacks — no read fixes).
pub const STATEMENT_FETCH_CAUSES: [&str; 2] = ["NO_STATEMENT", "PERIOD_BASE_MISSING"];

/// An existing producer that reads one name's input ([`fetch_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fetch {
    /// `stock-filings finnhub-earnings --grade-fill` + `stock-analysis consensus --market US`.
    FinnhubEarnings,
    /// `stock-filings finnhub-pass --grade-fill` (the company news alone).
    FinnhubNews,
    /// `stock-surface kr-company-news --grade-fill`.
    NaverNews,
    /// `stock-filings dart-statements --grade-fill`.
    DartStatements,
}

impl Fetch {
    /// Every producer, in the order the job runs them.
    pub const ALL: [Fetch; 4] = [
        Fetch::FinnhubEarnings,
        Fetch::FinnhubNews,
        Fetch::NaverNews,
        Fetch::DartStatements,
    ];

    /// Stable code (the record's and the symbols file's name).
    pub const fn code(self) -> &'static str {
        match self {
            Fetch::FinnhubEarnings => "FINNHUB_EARNINGS",
            Fetch::FinnhubNews => "FINNHUB_NEWS",
            Fetch::NaverNews => "NAVER_NEWS",
            Fetch::DartStatements => "DART_STATEMENTS",
        }
    }
}

/// Why a missing item is not fetched for one name ([`fetch_of`]).
pub const NO_NAME_PRODUCER: &str = "NO_NAME_PRODUCER";
/// See [`NO_NAME_PRODUCER`].
pub const CAUSE_NOT_A_MISSING_READ: &str = "CAUSE_NOT_A_MISSING_READ";
/// A name without story columns (unresolved, or no D1 lane).
pub const NO_STORY_ROWS: &str = "NO_STORY_ROWS";

/// The producer that can read `item` of one name in `market` missing for `cause`, or why none
/// (module doc, "What can be fetched for one name").
pub fn fetch_of(
    market: MarketId,
    item: &str,
    cause: &str,
) -> std::result::Result<Fetch, &'static str> {
    let only = |causes: &[&str], fetch: Fetch| {
        causes
            .contains(&cause)
            .then_some(fetch)
            .ok_or(CAUSE_NOT_A_MISSING_READ)
    };
    match (market, item) {
        (MarketId::Us, story::EARN_SURPRISE) => {
            only(&SURPRISE_FETCH_CAUSES, Fetch::FinnhubEarnings)
        }
        (MarketId::Us, NEWS_TONE) => only(&NEWS_FETCH_CAUSES, Fetch::FinnhubNews),
        (MarketId::Kr, NEWS_TONE) => only(&NEWS_FETCH_CAUSES, Fetch::NaverNews),
        (MarketId::Kr, story::EARN_GROWTH) => only(&STATEMENT_FETCH_CAUSES, Fetch::DartStatements),
        _ => Err(NO_NAME_PRODUCER),
    }
}

// ── the names ─────────────────────────────────────────────────────────────────────────────────

/// Where a name comes from (module doc, "The names").
pub const CANDIDATE_DAY: &str = "CANDIDATE_DAY";
/// See [`CANDIDATE_DAY`].
pub const HELD: &str = "HELD";
/// See [`CANDIDATE_DAY`].
pub const REQUESTED: &str = "REQUESTED";

/// The runner's names in one market (module doc, "The names").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RuntimeNames {
    /// The newest `candidate_day` session read (`YYYY-MM-DD`), when one holds the market.
    pub session: Option<String>,
    /// Ticker → its sources.
    pub names: BTreeMap<String, BTreeSet<&'static str>>,
    /// Each directory's status (`OK`, `MISSING`, `NOT_READY (…)`, `UNREADABLE …`).
    pub status: Vec<String>,
}

/// The runner's names of `market` from every `dirs`' `runtime.sqlite` (read-only).
///
/// # Errors
///
/// No directory read: the names cannot be told (never an empty list in their place).
pub fn runtime_names(dirs: &[PathBuf], market: &str) -> std::result::Result<RuntimeNames, String> {
    let mut out = RuntimeNames::default();
    let mut read = 0;
    for dir in dirs {
        let db = dir.join("runtime.sqlite");
        if !db.is_file() {
            out.status.push(format!("{}: MISSING", dir.display()));
            continue;
        }
        match read_one(&db, market, &mut out) {
            Ok(()) => {
                read += 1;
                out.status.push(format!("{}: OK", dir.display()));
            }
            Err(why) => out.status.push(format!("{}: {why}", dir.display())),
        }
    }
    if read == 0 {
        return Err(format!(
            "no runtime.sqlite read — {}",
            if out.status.is_empty() {
                "no --runtime-state".to_owned()
            } else {
                out.status.join("; ")
            }
        ));
    }
    Ok(out)
}

fn read_one(db: &Path, market: &str, out: &mut RuntimeNames) -> std::result::Result<(), String> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("UNREADABLE {e}"))?;
    let sql = |e: rusqlite::Error| format!("UNREADABLE {e}");
    conn.busy_timeout(std::time::Duration::from_millis(500))
        .map_err(sql)?;
    for table in ["candidate_day", "open_positions"] {
        let found: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |row| row.get(0),
            )
            .map_err(sql)?;
        if found == 0 {
            return Err(format!("NOT_READY (no {table})"));
        }
    }
    let session: Option<String> = conn
        .query_row(
            "SELECT MAX(session) FROM candidate_day WHERE market = ?1",
            params![market],
            |row| row.get(0),
        )
        .map_err(sql)?;
    if let Some(session) = &session {
        let mut stmt = conn
            .prepare(
                "SELECT DISTINCT symbol FROM candidate_day \
                 WHERE market = ?1 AND session = ?2 AND last_grade IS NULL",
            )
            .map_err(sql)?;
        let rows = stmt
            .query_map(params![market, session], |row| row.get::<_, String>(0))
            .map_err(sql)?;
        for symbol in rows {
            let ticker = crate::capture::ticker_of(&symbol.map_err(sql)?);
            out.names.entry(ticker).or_default().insert(CANDIDATE_DAY);
        }
        if out.session.as_ref().is_none_or(|held| held < session) {
            out.session = Some(session.clone());
        }
    }
    let mut stmt = conn
        .prepare(
            "SELECT DISTINCT instrument_id FROM open_positions WHERE market = ?1 AND qty_raw > 0",
        )
        .map_err(sql)?;
    let rows = stmt
        .query_map(params![market], |row| row.get::<_, String>(0))
        .map_err(sql)?;
    for id in rows {
        let ticker = crate::capture::ticker_of(&id.map_err(sql)?);
        out.names.entry(ticker).or_default().insert(HELD);
    }
    Ok(())
}

// ── one name judged ───────────────────────────────────────────────────────────────────────────

/// One grade item of one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemState {
    /// The item ([`grade_table`]'s row id).
    pub item: &'static str,
    /// Its weight in the grade's table, ppm.
    pub weight_ppm: u32,
    /// Known now.
    pub known: bool,
    /// Why not, when not known.
    pub cause: Option<String>,
    /// The producer asked, when one can read it.
    pub fetch: Option<Fetch>,
    /// Why nothing is asked, when it is missing and none can.
    pub not_fetched: Option<&'static str>,
}

/// One name judged.
#[derive(Clone, Debug, PartialEq)]
pub struct NameState {
    /// The lake ticker.
    pub symbol: String,
    /// Where it came from ([`CANDIDATE_DAY`], [`HELD`], [`REQUESTED`]).
    pub sources: BTreeSet<&'static str>,
    /// The canonical id, when the master resolves it.
    pub instrument_id: Option<String>,
    /// The session its story columns judge (`YYYYMMDD`), when it has them.
    pub story_session: Option<i64>,
    /// The grade's items, in table order.
    pub items: Vec<ItemState>,
    /// The grade card's coverage, ppm (`None` without story columns).
    pub coverage_ppm: Option<u32>,
    /// The grade, or the ungraded cause.
    pub grade: Grade,
}

/// The `scrin_story` columns of one instrument's `rows` — `scrin_story__<field>` → the value, or why
/// it has none ([`run_value`], the runner's reading of a run's rows).
pub fn story_columns(rows: &[&OwnedFeature]) -> BTreeMap<String, std::result::Result<f64, String>> {
    let of = |field: &str| -> Option<Option<f64>> {
        let id = format!("{}__{field}", si::SET_STORY);
        rows.iter().find(|row| row.feature_id == id).map(|row| {
            if row.quality == "MISSING" {
                None
            } else {
                row.value.or_else(|| {
                    row.value_raw
                        .map(|raw| raw as f64 / 10f64.powi(i32::from(row.value_scale.unwrap_or(0))))
                })
            }
        })
    };
    STORY_FIELDS
        .iter()
        .filter_map(|field| {
            let cause = cause_field(field)?;
            Some((
                (*field).to_owned(),
                run_value(of(field), of(cause).flatten()),
            ))
        })
        .collect()
}

/// One name's judgement on its story `columns`: the grade items, the card's coverage and the grade.
pub type Judged = (Vec<ItemState>, u32, Grade);

/// One name's grade items on its story `columns` (module doc, "The items").
pub fn judge(
    market: MarketId,
    columns: &BTreeMap<String, std::result::Result<f64, String>>,
) -> Judged {
    let readings = story::readings(market, |field| {
        columns
            .get(field)
            .cloned()
            .unwrap_or_else(|| Err("ROW_ABSENT".to_owned()))
    });
    let card = grade_card(market, &readings);
    let items = grade_table(market)
        .iter()
        .map(|row| {
            if card.known.contains(row.id) {
                return ItemState {
                    item: row.id,
                    weight_ppm: row.weight_ppm,
                    known: true,
                    cause: None,
                    fetch: None,
                    not_fetched: None,
                };
            }
            let cause = readings
                .causes
                .iter()
                .find(|(id, _)| *id == row.id)
                .map_or_else(|| "NON_FINITE".to_owned(), |(_, cause)| cause.clone());
            let (fetch, not_fetched) = match fetch_of(market, row.id, &cause) {
                Ok(fetch) => (Some(fetch), None),
                Err(why) => (None, Some(why)),
            };
            ItemState {
                item: row.id,
                weight_ppm: row.weight_ppm,
                known: false,
                cause: Some(cause),
                fetch,
                not_fetched,
            }
        })
        .collect();
    (items, card.coverage_ppm, card.grade)
}

/// Every grade item of a name with no story columns ([`NO_STORY_ROWS`] with `why`).
fn no_rows(market: MarketId, why: &str) -> Vec<ItemState> {
    grade_table(market)
        .iter()
        .map(|row| ItemState {
            item: row.id,
            weight_ppm: row.weight_ppm,
            known: false,
            cause: Some(why.to_owned()),
            fetch: None,
            not_fetched: Some(NO_STORY_ROWS),
        })
        .collect()
}

/// The plan (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The market.
    pub market: MarketId,
    /// The instant judged at (the story columns' cutoff).
    pub at_ns: i64,
    /// The names judged, by ticker.
    pub names: Vec<NameState>,
    /// What the inputs said about themselves.
    pub notes: Vec<String>,
}

impl Plan {
    /// The names each producer is asked for, in name order, each once.
    pub fn fetch_lists(&self) -> BTreeMap<Fetch, Vec<String>> {
        let mut out: BTreeMap<Fetch, Vec<String>> = BTreeMap::new();
        for name in &self.names {
            let asked: BTreeSet<Fetch> = name.items.iter().filter_map(|item| item.fetch).collect();
            for fetch in asked {
                out.entry(fetch).or_default().push(name.symbol.clone());
            }
        }
        out
    }

    /// The plan document (module doc, "The plan document").
    pub fn to_json(&self, header: &Value) -> Value {
        let names: Vec<Value> = self
            .names
            .iter()
            .map(|name| {
                let items: Vec<Value> = name
                    .items
                    .iter()
                    .map(|item| {
                        json!({
                            "item": item.item, "weight_ppm": item.weight_ppm, "known": item.known,
                            "cause": item.cause, "fetch": item.fetch.map(Fetch::code),
                            "not_fetched": item.not_fetched,
                        })
                    })
                    .collect();
                let (grade, story_ppm, ungraded) = match &name.grade {
                    Ok((grade, ppm)) => (Some(*grade), Some(*ppm), None),
                    Err(cause) => (None, None, Some(cause.clone())),
                };
                json!({
                    "symbol": name.symbol, "sources": name.sources,
                    "instrument_id": name.instrument_id, "story_session": name.story_session,
                    "coverage_ppm": name.coverage_ppm, "grade": grade, "story_ppm": story_ppm,
                    "ungraded": ungraded, "items": items,
                })
            })
            .collect();
        let fetch: serde_json::Map<String, Value> = self
            .fetch_lists()
            .into_iter()
            .map(|(fetch, symbols)| (fetch.code().to_owned(), json!(symbols)))
            .collect();
        let mut doc = json!({
            "schema": SCHEMA, "rule": GRADE_INPUTS_RULE, "story_rule": si::STORY_RULE,
            "grade_table": grade_table_code(self.market), "market": self.market.code(),
            "at_ns": self.at_ns, "names": names, "fetch": fetch, "notes": self.notes,
        });
        if let (Some(doc), Some(header)) = (doc.as_object_mut(), header.as_object()) {
            for (key, value) in header {
                doc.insert(key.clone(), value.clone());
            }
        }
        doc
    }
}

/// One name's KR news columns (`story_inputs::kr_news_columns`).
type NewsColumns = Vec<(String, std::result::Result<f64, String>)>;

/// The KR news columns of every name in `tickers` at the clock (module doc, "The items"): the held
/// `company_news.v1` KR items of the days the runner holds, about the company searched, counted as
/// the runner counts them at a decision.
fn kr_news(
    roots: &Roots,
    clock: Clock,
    tickers: &BTreeSet<String>,
) -> Result<HashMap<String, NewsColumns>> {
    use crate::company_news::{KR, read_market_month};
    let day = clock.as_of;
    let references = crate::compute::read_references(
        &roots.analysis,
        "KR",
        &crate::compute::reference_months(day, day),
    )?;
    let names = crate::news_relevance::ListedNames::from_references(&references, clock.now_ns);
    let back = i64::from(crate::screen_sources::NAVER_ITEM_DAYS + si::NEWS_MAX_GAP_DAYS + 2);
    let day_ns = 86_400_000_000_000_i64;
    let mut months: BTreeSet<String> = BTreeSet::new();
    let mut at = clock.now_ns - back * day_ns;
    while at <= clock.now_ns + day_ns {
        months.insert(
            chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(at)
                .format("%Y-%m")
                .to_string(),
        );
        at += day_ns;
    }
    let mut rows = Vec::new();
    for month in &months {
        rows.extend(read_market_month(&roots.analysis, KR, month)?);
    }
    let held = held_news(&rows, &names);
    Ok(tickers
        .iter()
        .map(|ticker| {
            let mine = held.get(ticker).map(Vec::as_slice).unwrap_or(&[]);
            let tone = kr_news_tone(mine, clock.cutoff_ns, clock.now_ns);
            (ticker.clone(), kr_news_columns(&tone))
        })
        .collect())
}

/// Judges `names` of `market` at `clock` (module doc) — nothing written.
///
/// # Errors
///
/// An unreadable input.
pub fn plan(
    market: &str,
    roots: &Roots,
    clock: Clock,
    names: &BTreeMap<String, BTreeSet<&'static str>>,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
) -> Result<Plan> {
    let market_id = MarketId::from_code(market).map_err(|e| invalid(e.to_string()))?;
    let tickers: BTreeSet<String> = names.keys().cloned().collect();
    let (report, rows) = story_rows_for(market, roots, clock, &tickers, resolve)?;
    let news = if market_id == MarketId::Kr {
        kr_news(roots, clock, &tickers)?
    } else {
        HashMap::new()
    };
    let mut by_id: HashMap<&str, Vec<&OwnedFeature>> = HashMap::new();
    for row in &rows {
        by_id
            .entry(row.instrument_id.as_str())
            .or_default()
            .push(row);
    }
    let session_id = format!("{}__session", si::SET_STORY);
    let judged = names
        .iter()
        .map(|(ticker, sources)| {
            let id = resolve(ticker, clock.cutoff_ns);
            let mine = id.as_deref().and_then(|id| by_id.get(id));
            let base = NameState {
                symbol: ticker.clone(),
                sources: sources.clone(),
                instrument_id: id.clone(),
                story_session: None,
                items: Vec::new(),
                coverage_ppm: None,
                grade: Err(NO_STORY_ROWS.to_owned()),
            };
            let Some(mine) = mine else {
                let why = if id.is_none() {
                    "SYMBOL_UNRESOLVED"
                } else {
                    "NO_D1_LANE"
                };
                return NameState {
                    items: no_rows(market_id, why),
                    grade: Err(why.to_owned()),
                    ..base
                };
            };
            let mut columns = story_columns(mine);
            if let Some(extra) = news.get(ticker) {
                columns.extend(extra.iter().cloned());
            }
            let (items, coverage, grade) = judge(market_id, &columns);
            NameState {
                story_session: mine
                    .iter()
                    .find(|row| row.feature_id == session_id)
                    .and_then(|row| row.value_raw),
                items,
                coverage_ppm: Some(coverage),
                grade,
                ..base
            }
        })
        .collect();
    Ok(Plan {
        market: market_id,
        at_ns: clock.cutoff_ns,
        names: judged,
        notes: report.notes,
    })
}

// ── the grade record ──────────────────────────────────────────────────────────────────────────

/// An item present at the plan (module doc, "The grade record").
pub const PRESENT: &str = "PRESENT";
/// An item missing at the plan and known after the fetch.
pub const FETCHED_NOW: &str = "FETCHED_NOW";
/// An item missing after the fetch.
pub const MISSING: &str = "MISSING";

/// One grade item of a [`GradeRecord`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordItem {
    /// The item ([`grade_table`]'s row id).
    pub item: String,
    /// Its weight in the grade's table, ppm.
    pub weight_ppm: u32,
    /// [`PRESENT`] · [`FETCHED_NOW`] · [`MISSING`].
    pub state: String,
    /// Why it is missing ([`MISSING`] only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cause: Option<String>,
    /// The producer asked for it at the plan ([`Fetch::code`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<String>,
    /// That producer's outcome as the job states it (`EXIT_0`, `EXIT_2:<stop>`, `NOT_RUN:<why>`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// Why no producer was asked ([`NO_NAME_PRODUCER`] …), when it is missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_fetched: Option<String>,
}

/// One name's grade with what arrived (module doc, "The grade record").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GradeRecord {
    /// `KR` · `US`.
    pub market: String,
    /// The lake ticker.
    pub symbol: String,
    /// The canonical id, when the master resolves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    /// The judgement's instant (UTC ns).
    pub as_of_ns: i64,
    /// The session its story columns judge (`YYYYMMDD`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_session: Option<i64>,
    /// [`GRADE_INPUTS_RULE`].
    pub rule: String,
    /// [`grade_table_code`].
    pub grade_table: String,
    /// Where the name came from ([`CANDIDATE_DAY`], [`HELD`], [`REQUESTED`]).
    pub sources: Vec<String>,
    /// `batch` (the runner's names) or `request` (the desk's).
    pub trigger: String,
    /// The grade (`S` · `A` · `B` · `C`), when graded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade: Option<String>,
    /// The story score the grade was cut from, ppm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_ppm: Option<u32>,
    /// Why there is no grade, when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ungraded: Option<String>,
    /// The grade card's coverage, ppm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage_ppm: Option<u32>,
    /// The grade's items, in table order.
    pub items: Vec<RecordItem>,
}

/// One market-day's records ([`records_path`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordDay {
    /// [`RECORD_SCHEMA`].
    pub schema: String,
    /// `KR` · `US`.
    pub market: String,
    /// The market's local date, `YYYY-MM-DD`.
    pub day: String,
    /// Symbol → its newest record of the day.
    pub records: BTreeMap<String, GradeRecord>,
}

/// The record file of `market`'s local `day` (`YYYY-MM-DD`) under `<data>/state`.
pub fn records_path(state: &Path, market: MarketId, day: &str) -> PathBuf {
    state
        .join("grade_inputs")
        .join(format!("{}-{day}.records.json", market.code()))
}

/// The market's local date of `at_ns` (`YYYY-MM-DD`).
///
/// # Errors
///
/// An instant out of range.
pub fn market_day(market: MarketId, at_ns: i64) -> Result<String> {
    let tz = crate::time::market_tz(market.code())?;
    crate::time::session_date(tz, at_ns)
        .map(|day| day.format("%Y-%m-%d").to_string())
        .ok_or_else(|| invalid("an instant out of range"))
}

/// The record file at `path`, `None` when there is none.
///
/// # Errors
///
/// A file that does not read, or not of [`RECORD_SCHEMA`].
pub fn read_records(path: &Path) -> Result<Option<RecordDay>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(invalid(format!("{}: {e}", path.display()))),
    };
    let day: RecordDay =
        serde_json::from_slice(&bytes).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    if day.schema != RECORD_SCHEMA {
        return Err(invalid(format!(
            "{}: schema {} is not {RECORD_SCHEMA}",
            path.display(),
            day.schema
        )));
    }
    Ok(Some(day))
}

/// Puts `records` into the record file of `market`'s `day` at `path` — each replacing that symbol's
/// earlier record of the day — written whole through a temporary file and a rename; the file's size
/// in bytes back. The caller holds the market's record lock.
///
/// # Errors
///
/// An existing file that does not read, or a write that fails.
pub fn write_records(
    path: &Path,
    market: MarketId,
    day: &str,
    records: Vec<GradeRecord>,
) -> Result<u64> {
    let mut file = read_records(path)?.unwrap_or_else(|| RecordDay {
        schema: RECORD_SCHEMA.to_owned(),
        market: market.code().to_owned(),
        day: day.to_owned(),
        records: BTreeMap::new(),
    });
    for record in records {
        // A desk request never replaces the day's batch record of the name: the batch one is the
        // runner's ([`TRIGGER_BATCH`]); the request's answer goes back to the desk as it did.
        let keeps_batch = record.trigger != TRIGGER_BATCH
            && file
                .records
                .get(&record.symbol)
                .is_some_and(|held| held.trigger == TRIGGER_BATCH);
        if !keeps_batch {
            file.records.insert(record.symbol.clone(), record);
        }
    }
    let bytes = serde_json::to_vec(&file).map_err(|e| invalid(e.to_string()))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| invalid(format!("{}: {e}", dir.display())))?;
    }
    let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, &bytes).map_err(|e| invalid(format!("{}: {e}", tmp.display())))?;
    std::fs::rename(&tmp, path).map_err(|e| invalid(format!("{}: {e}", path.display())))?;
    Ok(bytes.len() as u64)
}

/// What the plan asked of one name (the plan document read back): item → (known at the plan, the
/// producer asked).
pub type Asked = BTreeMap<String, BTreeMap<String, (bool, Option<String>)>>;

/// The plan document's `names` read back as [`Asked`] ([`Plan::to_json`]'s own shape).
pub fn asked_of(doc: &Value) -> Asked {
    let mut out = Asked::new();
    for name in doc["names"].as_array().into_iter().flatten() {
        let Some(symbol) = name["symbol"].as_str() else {
            continue;
        };
        let items = out.entry(symbol.to_owned()).or_default();
        for item in name["items"].as_array().into_iter().flatten() {
            if let Some(id) = item["item"].as_str() {
                items.insert(
                    id.to_owned(),
                    (
                        item["known"].as_bool().unwrap_or(false),
                        item["fetch"].as_str().map(str::to_owned),
                    ),
                );
            }
        }
    }
    out
}

impl Plan {
    /// The grade records of the names judged (module doc, "The grade record"): against what the plan
    /// `asked` (`None` — no plan before: every known item [`PRESENT`]) and each producer's `outcomes`
    /// (code → the job's outcome word).
    pub fn records(
        &self,
        asked: Option<&Asked>,
        outcomes: &BTreeMap<String, String>,
        trigger: &str,
    ) -> Vec<GradeRecord> {
        self.names
            .iter()
            .map(|name| {
                let before = asked.and_then(|asked| asked.get(&name.symbol));
                let items = name
                    .items
                    .iter()
                    .map(|item| {
                        let (known_before, asked_code) = before
                            .and_then(|items| items.get(item.item))
                            .cloned()
                            .unwrap_or((item.known, None));
                        let state = match (item.known, known_before) {
                            (true, false) => FETCHED_NOW,
                            (true, true) => PRESENT,
                            (false, _) => MISSING,
                        };
                        let outcome = asked_code.as_ref().map(|code| {
                            outcomes
                                .get(code)
                                .cloned()
                                .unwrap_or_else(|| "NOT_RUN:NO_OUTCOME_STATED".to_owned())
                        });
                        RecordItem {
                            item: item.item.to_owned(),
                            weight_ppm: item.weight_ppm,
                            state: state.to_owned(),
                            cause: item.cause.clone(),
                            asked: asked_code,
                            outcome,
                            not_fetched: item.not_fetched.map(str::to_owned),
                        }
                    })
                    .collect();
                let (grade, story_ppm, ungraded) = match &name.grade {
                    Ok((grade, ppm)) => (Some((*grade).to_owned()), Some(*ppm), None),
                    Err(cause) => (None, None, Some(cause.clone())),
                };
                GradeRecord {
                    market: self.market.code().to_owned(),
                    symbol: name.symbol.clone(),
                    instrument_id: name.instrument_id.clone(),
                    as_of_ns: self.at_ns,
                    story_session: name.story_session,
                    rule: GRADE_INPUTS_RULE.to_owned(),
                    grade_table: grade_table_code(self.market).to_owned(),
                    sources: name.sources.iter().map(|s| (*s).to_owned()).collect(),
                    trigger: trigger.to_owned(),
                    grade,
                    story_ppm,
                    ungraded,
                    coverage_ppm: name.coverage_ppm,
                    items,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::market::MarketId;
    use stock_strategy::playbook::story;

    use super::{
        CAUSE_NOT_A_MISSING_READ, FETCHED_NOW, Fetch, ItemState, MISSING, NO_NAME_PRODUCER,
        NameState, PRESENT, Plan, RECORD_SCHEMA, RuntimeNames, asked_of, fetch_of, judge,
        read_records, records_path, runtime_names, write_records,
    };

    /// The fetch table: the US surprise, both markets' news and the KR statements a report explains
    /// are read for one name; the theme, the 13F and the US statements are not (market-wide or
    /// scheduled sources); a read that says what it says is not read again.
    #[test]
    fn only_a_missing_read_of_a_name_producer_is_fetched() {
        use MarketId::{Kr, Us};
        assert_eq!(
            fetch_of(Us, story::EARN_SURPRISE, "NO_SURPRISE_ROW"),
            Ok(Fetch::FinnhubEarnings)
        );
        assert_eq!(
            fetch_of(Us, story::EARN_SURPRISE, "ESTIMATE_ZERO"),
            Err(CAUSE_NOT_A_MISSING_READ)
        );
        assert_eq!(
            fetch_of(Kr, story::EARN_SURPRISE, "ESTIMATE_HISTORY_SHORT"),
            Err(NO_NAME_PRODUCER)
        );
        assert_eq!(
            fetch_of(Us, story::NEWS_TONE, "READ_STALE"),
            Ok(Fetch::FinnhubNews)
        );
        assert_eq!(
            fetch_of(Kr, story::NEWS_TONE, "NOT_IN_COVERAGE"),
            Ok(Fetch::NaverNews)
        );
        assert_eq!(
            fetch_of(Kr, story::NEWS_TONE, "NEWS_ITEMS_PAST_TERMS_WINDOW"),
            Err(CAUSE_NOT_A_MISSING_READ)
        );
        assert_eq!(
            fetch_of(Kr, story::EARN_GROWTH, "PERIOD_BASE_MISSING"),
            Ok(Fetch::DartStatements)
        );
        assert_eq!(
            fetch_of(Kr, story::EARN_GROWTH, "INPUT_MISSING"),
            Err(CAUSE_NOT_A_MISSING_READ)
        );
        assert_eq!(
            fetch_of(Us, story::EARN_GROWTH, "INPUT_MISSING"),
            Err(NO_NAME_PRODUCER)
        );
        assert_eq!(
            fetch_of(Us, story::THEME_LEAD, "SOURCE_NOT_ACTIVE"),
            Err(NO_NAME_PRODUCER)
        );
        assert_eq!(
            fetch_of(Us, story::SMART_MONEY_NET, "SOURCE_NOT_ACTIVE"),
            Err(NO_NAME_PRODUCER)
        );
    }

    /// A US name whose story columns know its earnings and filings but not its surprise or its news:
    /// both are asked, each of its own producer, with the cause kept; the theme and the 13F are
    /// missing with their cause and nothing asked; known items carry no cause.
    #[test]
    fn a_missing_surprise_and_news_are_asked_with_their_causes() {
        let mut columns: BTreeMap<String, Result<f64, String>> = BTreeMap::new();
        let mut set = |field: &str, value: Result<f64, &str>| {
            columns.insert(field.to_owned(), value.map_err(str::to_owned));
        };
        set("eg_oi_yoy_pct", Ok(30.0));
        set("eg_rev_yoy_pct", Ok(10.0));
        set("eg_turnaround", Ok(0.0));
        set("es_surprise_pct", Err("NO_SURPRISE_ROW"));
        set("cf_count", Ok(0.0));
        set("ns_tone_rule", Err("READ_STALE"));
        set("tl_themes", Err("SOURCE_NOT_ACTIVE"));
        set("tl_top_pct", Err("SOURCE_NOT_ACTIVE"));
        set("sm_ud_ratio50", Ok(1.2));
        set("sm_13f_change_pct", Err("SOURCE_NOT_ACTIVE"));
        let (items, coverage, grade) = judge(MarketId::Us, &columns);
        let item = |id: &str| items.iter().find(|i| i.item == id).expect("an item");
        assert!(item(story::EARN_GROWTH).known);
        assert_eq!(item(story::EARN_GROWTH).cause, None);
        let surprise = item(story::EARN_SURPRISE);
        assert_eq!(
            (surprise.cause.as_deref(), surprise.fetch),
            (Some("NO_SURPRISE_ROW"), Some(Fetch::FinnhubEarnings))
        );
        let news = item(story::NEWS_TONE);
        assert_eq!(
            (news.cause.as_deref(), news.fetch),
            (Some("READ_STALE"), Some(Fetch::FinnhubNews))
        );
        let theme = item(story::THEME_LEAD);
        assert_eq!(
            (theme.cause.as_deref(), theme.fetch, theme.not_fetched),
            (Some("SOURCE_NOT_ACTIVE"), None, Some(NO_NAME_PRODUCER))
        );
        // earnings 8/33 + filings 6/33 known on the US table (`stock-grade.2026-11-03.1`;
        // 242,424 + 181,818): the card's coverage (the up/down volume is no grade item since
        // `stock-grade.2026-10-29.2`, known or not). The grade is the strategy's rule on that
        // card (`grade_card`), read as it answers — a grade, or an ungraded cause that is never
        // blank.
        assert_eq!(coverage, 424_242);
        assert_eq!(item(story::NEWS_TONE).weight_ppm, 90_910);
        if let Err(cause) = &grade {
            assert!(!cause.is_empty());
        }
    }

    fn item(id: &'static str, known: bool, fetch: Option<Fetch>) -> ItemState {
        ItemState {
            item: id,
            weight_ppm: 150_000,
            known,
            cause: (!known).then(|| "READ_STALE".to_owned()),
            fetch,
            not_fetched: None,
        }
    }

    /// The record: an item known at the plan is PRESENT, one missing at the plan and known after
    /// the fetch FETCHED_NOW, one still missing MISSING with its cause, the producer asked and its
    /// outcome; the file holds each symbol's newest record of the day and is small (about 1 KB a
    /// name).
    #[test]
    fn the_record_states_present_fetched_now_and_missing() {
        let before = Plan {
            market: MarketId::Us,
            at_ns: 1,
            names: vec![NameState {
                symbol: "AAPL".to_owned(),
                sources: ["CANDIDATE_DAY"].into_iter().collect(),
                instrument_id: Some("US-1".to_owned()),
                story_session: Some(20_261_027),
                items: vec![
                    item(story::EARN_GROWTH, true, None),
                    item(story::EARN_SURPRISE, false, Some(Fetch::FinnhubEarnings)),
                    item(story::NEWS_TONE, false, Some(Fetch::FinnhubNews)),
                ],
                coverage_ppm: Some(450_000),
                grade: Err("STORY_COVERAGE_LOW".to_owned()),
            }],
            notes: Vec::new(),
        };
        let asked = asked_of(&before.to_json(&serde_json::json!({})));
        let mut after = before.clone();
        after.at_ns = 2;
        after.names[0].items[1] = item(story::EARN_SURPRISE, true, None);
        after.names[0].items[2] = item(story::NEWS_TONE, false, Some(Fetch::FinnhubNews));
        after.names[0].grade = Ok(("A", 600_000));
        let outcomes: BTreeMap<String, String> = [
            ("FINNHUB_EARNINGS".to_owned(), "EXIT_0".to_owned()),
            (
                "FINNHUB_NEWS".to_owned(),
                "EXIT_2:FINNHUB_RATE_LIMITED".to_owned(),
            ),
        ]
        .into();
        let records = after.records(Some(&asked), &outcomes, "batch");
        let record = &records[0];
        assert_eq!(
            (record.grade.as_deref(), record.ungraded.as_deref()),
            (Some("A"), None)
        );
        let states: Vec<(&str, &str)> = record
            .items
            .iter()
            .map(|i| (i.item.as_str(), i.state.as_str()))
            .collect();
        assert_eq!(
            states,
            [
                (story::EARN_GROWTH, PRESENT),
                (story::EARN_SURPRISE, FETCHED_NOW),
                (story::NEWS_TONE, MISSING)
            ]
        );
        let news = &record.items[2];
        assert_eq!(
            (
                news.cause.as_deref(),
                news.asked.as_deref(),
                news.outcome.as_deref()
            ),
            (
                Some("READ_STALE"),
                Some("FINNHUB_NEWS"),
                Some("EXIT_2:FINNHUB_RATE_LIMITED")
            )
        );
        assert_eq!(record.items[1].outcome.as_deref(), Some("EXIT_0"));
        // The file: one record a symbol, the newest wins; read back as written.
        let dir = std::env::temp_dir().join(format!("grade-records-{}", std::process::id()));
        let path = records_path(&dir, MarketId::Us, "2026-10-28");
        let size =
            write_records(&path, MarketId::Us, "2026-10-28", records.clone()).expect("write");
        let mut later = records[0].clone();
        later.as_of_ns = 3;
        let size_again =
            write_records(&path, MarketId::Us, "2026-10-28", vec![later.clone()]).expect("rewrite");
        let read = read_records(&path).expect("read").expect("a file");
        assert_eq!(read.schema, RECORD_SCHEMA);
        assert_eq!(read.records.len(), 1);
        assert_eq!(read.records["AAPL"], later);
        // A desk request of the name the same day: the batch record stays.
        let mut asked = later.clone();
        asked.as_of_ns = 4;
        asked.trigger = "request".to_owned();
        asked.grade = Some("C".to_owned());
        write_records(&path, MarketId::Us, "2026-10-28", vec![asked.clone()]).expect("request");
        let read = read_records(&path).expect("read").expect("a file");
        assert_eq!(read.records["AAPL"], later, "the batch record stays");
        // A request of a name with no batch record that day is written.
        let mut other = asked.clone();
        other.symbol = "MSFT".to_owned();
        write_records(&path, MarketId::Us, "2026-10-28", vec![other.clone()]).expect("other");
        let read = read_records(&path).expect("read").expect("a file");
        assert_eq!(read.records["MSFT"], other);
        assert!(size < 1_500 && size_again < 1_500, "{size} {size_again}");
        eprintln!("grade record file with one name: {size_again} bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The runtime reader: no directory read is an error, never an empty list.
    #[test]
    fn no_runtime_read_is_an_error() {
        let missing = std::env::temp_dir().join("grade-inputs-no-such-state-dir");
        let err = runtime_names(&[missing], "KR").expect_err("nothing read");
        assert!(err.contains("MISSING"), "{err}");
        assert_eq!(RuntimeNames::default().names.len(), 0);
    }

    /// `stock-grade.2026-11-03.1`: a record decides only on its market's current table — a US
    /// record cut on `GRADE` (before the US table) is skipped by both readers; KR's `GRADE` stays.
    #[test]
    fn only_a_record_of_the_current_table_is_current() {
        use super::{GradeRecord, grade_table_code, record_is_current};
        let record = |table: &str| -> GradeRecord {
            serde_json::from_value(serde_json::json!({
                "market": "US", "symbol": "PLTR", "as_of_ns": 1, "rule": "r",
                "grade_table": table, "sources": [], "trigger": "batch", "items": []
            }))
            .expect("a record")
        };
        assert_eq!(grade_table_code(MarketId::Kr), "GRADE");
        assert_eq!(grade_table_code(MarketId::Us), "GRADE_US");
        assert!(record_is_current(&record("GRADE"), MarketId::Kr));
        assert!(!record_is_current(&record("GRADE"), MarketId::Us));
        assert!(record_is_current(&record("GRADE_US"), MarketId::Us));
        assert!(!record_is_current(&record("GRADE_US"), MarketId::Kr));
    }

    /// The AI bundle's news (2026-11-03): the US grade's own count at the instant — the recent
    /// window's headlines, newest first, at most 15, each toned by the count's rule — and nothing
    /// received after the instant or published before the window.
    #[test]
    fn the_grade_news_lists_the_headlines_the_count_reads() {
        use super::{NEWS_HEADLINES_MAX, us_grade_news};
        use crate::{company_news, news_tone};
        let dir = std::env::temp_dir().join(format!("grade-news-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lake = dir.join("analysis");
        std::fs::create_dir_all(&lake).expect("a temp lake");
        let at = |d: u32, h: u32, m: u32| {
            chrono::NaiveDate::from_ymd_opt(2026, 10, d)
                .and_then(|day| day.and_hms_opt(h, m, 0))
                .expect("a time")
                .and_utc()
                .timestamp()
        };
        let ns = |s: i64| s * 1_000_000_000;
        // 10:00 New York, Friday 2026-10-30.
        let now = ns(at(30, 14, 0));
        let received = ns(at(30, 12, 0));
        let item = |title: &str, published: i64, received: i64| {
            company_news::item(
                &serde_json::json!({
                    "headline": title, "datetime": published, "source": "Reuters",
                    "url": format!("https://news.example/{published}"),
                }),
                "PLTR",
                "US:PLTR",
                received,
                received,
            )
            .expect("an item")
        };
        let mut rows = vec![
            company_news::read_row(
                "PLTR",
                Some("US:PLTR"),
                chrono::NaiveDate::from_ymd_opt(2026, 10, 30).expect("a day"),
                None,
                Some(24),
                company_news::OK,
                received,
                received,
            ),
            item(
                "Palantir beats estimates and raises guidance",
                at(28, 15, 0),
                received,
            ),
            item(
                "Palantir faces lawsuit over contract",
                at(29, 18, 0),
                received,
            ),
            item(
                "Palantir to present at a conference",
                at(27, 13, 0),
                received,
            ),
            // Before the window.
            item("Palantir old news", at(25, 13, 0), received),
            // Received after the instant.
            item("Palantir late receipt", at(29, 19, 0), now + 1),
        ];
        for minute in 0..17 {
            rows.push(item(
                &format!("Palantir note {minute:02}"),
                at(28, 10, minute),
                received,
            ));
        }
        company_news::commit(&lake, rows).expect("commit");
        let news = us_grade_news(&lake, "PLTR", now).expect("read");
        let counts = news.tone.recent.expect("the recent window is counted");
        assert_eq!(news.in_window, 20);
        assert_eq!(counts.total(), 20, "the list is the count's window");
        assert_eq!(news.headlines.len(), NEWS_HEADLINES_MAX);
        assert_eq!(
            news.headlines[0].title,
            "Palantir faces lawsuit over contract"
        );
        assert!(
            news.headlines
                .windows(2)
                .all(|pair| pair[0].published_ns >= pair[1].published_ns),
            "newest first"
        );
        assert!(
            news.headlines
                .iter()
                .all(|h| !h.title.contains("late") && !h.title.contains("old"))
        );
        // Each headline's tone is the count's rule.
        for h in &news.headlines {
            assert_eq!(
                h.tone,
                news_tone::tone(news_tone::Lang::En, &h.title),
                "{}",
                h.title
            );
        }
        // A name without a row: no window — never a count of 0.
        let none = us_grade_news(&lake, "MSFT", now).expect("read");
        assert_eq!(none.rows, 0);
        assert!(none.tone.recent.is_err() && none.headlines.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
