//! The stock grade's input fill (정민님 2026-10-28 15:4x: "없으면 호출을 해. 그 위 필터에서 거르고 걸러서
//! 나온 애들 등급 정하면 되잖아"; 16:0x: "모든 종목 전부를 한 번에 하라는 게 아니라 종목분석할 때 나오는
//! 종목만 가지고 그때그때 필요한 거만 호출해서 … 자동매매에 필요한 종목은 미리 해두고"): for the names that need
//! a stock grade, which of its inputs each lacks now, why, and which existing producer can fetch it
//! for that name — the plan the `grade_inputs` data job runs (`scripts/ops/data_jobs/grade_inputs.py`),
//! and, run again after the fetch, the record of what arrived. `stock-analysis grade-inputs`.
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
//! The stock grade's items are its table's ([`StoryContext::Grade`], `stock_strategy::playbook::
//! story`), each judged on the name's `scrin_story` rows **as the story run would write them now**
//! ([`crate::screen_inputs::story_rows_for`] over the stores, the market-wide ranks over every lane)
//! and read by the runner's own reader ([`story::readings`] on [`crate::story_inputs::run_value`]);
//! KR's news from the held `company_news.v1` KR items counted at the instant
//! ([`crate::story_inputs::kr_news_tone`], [`crate::story_inputs::kr_news_columns`] — the KR run
//! writes no `ns_*` row, the runner counts at the decision). The grade the card gives
//! ([`grade_of`]) and its coverage are recorded beside the items — the strategy's rule, read, never
//! decided here.
//!
//! # What can be fetched for one name ([`fetch_of`])
//!
//! | item | missing because | fetched by (each its own pace, deadline and due rule) |
//! |---|---|---|
//! | `earn_surprise` (US) | `NO_SURPRISE_ROW` · `SURPRISE_STALE` · `SOURCE_NOT_ACTIVE` · `ROW_ABSENT` | `stock-filings finnhub-earnings --grade-fill`, then `stock-analysis consensus --market US` |
//! | `news_tone` (US) | a read missing, stale or short ([`NEWS_FETCH_CAUSES`]) | `stock-filings finnhub-pass --grade-fill` (the company news alone) |
//! | `news_tone` (KR) | the same | `stock-surface kr-company-news --grade-fill` (Naver, outside the KR session) |
//! | every other item, or another cause | — | none: `NO_NAME_PRODUCER` (the statements, the filings feeds, the flows and the KR estimates are scheduled market passes; the theme baskets and the 13F are market-wide sources) or `CAUSE_NOT_A_MISSING_READ` (the read exists and says so — `ESTIMATE_ZERO`, `BASE_NOT_POSITIVE` …) |
//!
//! A name the symbol master does not resolve, or without a D1 lane, has no story rows: every item
//! `NO_STORY_ROWS`, nothing fetched (no read would give it a grade).
//!
//! # The record ([`Plan::to_json`], schema [`SCHEMA`])
//!
//! Per name: its sources, the story session judged, each grade item (`known`, or its `cause`, and
//! the `fetch` asked or why `not_fetched`), the card's `coverage_ppm` and `grade` (or the ungraded
//! cause); per producer the names asked. A cause is never 0 and never blank.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_strategy::playbook::profile::{Graded, grade_of};
use stock_strategy::playbook::story::{self, NEWS_TONE, StoryContext};

use crate::error::{Result, invalid};
use crate::feature_commit::{OwnedFeature, PartitionWrite};
use crate::screen_inputs::{Clock, Roots, STORY_FULL_RUN_PENDING, story_rows_for};
use crate::story_inputs::{
    self as si, STORY_FIELDS, cause_field, held_news, kr_news_columns, kr_news_tone, run_value,
};

/// Rule version of the plan (names, items, the fetch table).
pub const GRADE_INPUTS_RULE: &str = "grade-inputs.2026-10-28.1";
/// The document's schema.
pub const SCHEMA: &str = "grade_inputs.v1";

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

/// An existing producer that reads one name's input ([`fetch_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Fetch {
    /// `stock-filings finnhub-earnings --grade-fill` + `stock-analysis consensus --market US`.
    FinnhubEarnings,
    /// `stock-filings finnhub-pass --grade-fill` (the company news alone).
    FinnhubNews,
    /// `stock-surface kr-company-news --grade-fill`.
    NaverNews,
}

impl Fetch {
    /// Every producer, in the order the job runs them.
    pub const ALL: [Fetch; 3] = [Fetch::FinnhubEarnings, Fetch::FinnhubNews, Fetch::NaverNews];

    /// Stable code (the record's and the symbols file's name).
    pub const fn code(self) -> &'static str {
        match self {
            Fetch::FinnhubEarnings => "FINNHUB_EARNINGS",
            Fetch::FinnhubNews => "FINNHUB_NEWS",
            Fetch::NaverNews => "NAVER_NEWS",
        }
    }
}

/// Why a missing item is not fetched for one name ([`fetch_of`]).
pub const NO_NAME_PRODUCER: &str = "NO_NAME_PRODUCER";
/// See [`NO_NAME_PRODUCER`].
pub const CAUSE_NOT_A_MISSING_READ: &str = "CAUSE_NOT_A_MISSING_READ";
/// A name without story rows (unresolved, or no D1 lane).
pub const NO_STORY_ROWS: &str = "NO_STORY_ROWS";

/// The producer that can read `item` of one name in `market` missing for `cause`, or why none
/// (module doc, "What can be fetched for one name").
pub fn fetch_of(
    market: MarketId,
    item: &str,
    cause: &str,
) -> std::result::Result<Fetch, &'static str> {
    match (market, item) {
        (MarketId::Us, story::EARN_SURPRISE) => SURPRISE_FETCH_CAUSES
            .contains(&cause)
            .then_some(Fetch::FinnhubEarnings)
            .ok_or(CAUSE_NOT_A_MISSING_READ),
        (_, NEWS_TONE) => NEWS_FETCH_CAUSES
            .contains(&cause)
            .then_some(match market {
                MarketId::Us => Fetch::FinnhubNews,
                MarketId::Kr => Fetch::NaverNews,
            })
            .ok_or(CAUSE_NOT_A_MISSING_READ),
        _ => Err(NO_NAME_PRODUCER),
    }
}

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

/// One grade item of one name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemState {
    /// The item ([`StoryContext::Grade`]'s row id).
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
    /// The session its story rows judge (`YYYYMMDD`), when it has rows.
    pub story_session: Option<i64>,
    /// The grade's items, in table order.
    pub items: Vec<ItemState>,
    /// The grade card's coverage, ppm (`None` without rows).
    pub coverage_ppm: Option<u32>,
    /// The grade, or the ungraded cause.
    pub grade: std::result::Result<(&'static str, u32), String>,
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

/// One name's grade items on its story `columns` (module doc, "The items").
pub fn judge(
    market: MarketId,
    columns: &BTreeMap<String, std::result::Result<f64, String>>,
) -> (
    Vec<ItemState>,
    u32,
    std::result::Result<(&'static str, u32), String>,
) {
    let readings = story::readings(market, |field| {
        columns
            .get(field)
            .cloned()
            .unwrap_or_else(|| Err("ROW_ABSENT".to_owned()))
    });
    let card = story::grade_story(&readings.inputs, &readings.states);
    let grade = match grade_of(&card, &readings.causes) {
        Graded::Grade { grade, story_ppm } => Ok((grade.code(), story_ppm)),
        Graded::Ungraded { cause } => Err(cause),
    };
    let items = StoryContext::Grade
        .table()
        .iter()
        .map(|row| {
            if card.known(row.id) {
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
    (items, card.coverage_ppm, grade)
}

/// Every grade item of a name with no story rows ([`NO_STORY_ROWS`] with `why`).
fn no_rows(why: &str) -> Vec<ItemState> {
    StoryContext::Grade
        .table()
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
    /// The instant judged at (the story rows' cutoff).
    pub at_ns: i64,
    /// The names judged, by ticker.
    pub names: Vec<NameState>,
    /// The story rows were committed (a restate), and their writes.
    pub writes: Vec<PartitionWrite>,
    /// Why a restate asked for was not committed.
    pub restate_refused: Option<String>,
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

    /// The record (module doc, "The record").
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
        let writes: Vec<Value> = self
            .writes
            .iter()
            .map(|w| {
                json!({
                    "partition": w.partition, "offered": w.offered, "added": w.added,
                    "reobserved": w.reobserved, "conflicts": w.conflicts, "generation": w.generation,
                })
            })
            .collect();
        let mut doc = json!({
            "schema": SCHEMA, "rule": GRADE_INPUTS_RULE, "story_rule": si::STORY_RULE,
            "grade_table": StoryContext::Grade.code(), "market": self.market.code(),
            "at_ns": self.at_ns, "names": names, "fetch": fetch,
            "restated": !self.writes.is_empty(), "writes": writes,
            "restate_refused": self.restate_refused, "notes": self.notes,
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

/// Judges `names` of `market` at `clock` (module doc) — committing their story rows when `restate`
/// (refused before a whole-market run of the session, [`STORY_FULL_RUN_PENDING`]: judged without
/// the commit, the refusal recorded).
///
/// # Errors
///
/// An unreadable input or a refused commit other than [`STORY_FULL_RUN_PENDING`].
pub fn plan(
    market: &str,
    roots: &Roots,
    clock: Clock,
    names: &BTreeMap<String, BTreeSet<&'static str>>,
    resolve: &dyn Fn(&str, i64) -> Option<String>,
    restate: bool,
) -> Result<Plan> {
    let market_id = MarketId::from_code(market).map_err(|e| invalid(e.to_string()))?;
    let tickers: BTreeSet<String> = names.keys().cloned().collect();
    let mut restate_refused = None;
    let (report, rows) = match story_rows_for(market, roots, clock, &tickers, resolve, !restate) {
        Ok(done) => done,
        Err(e) if restate && e.to_string().contains(STORY_FULL_RUN_PENDING) => {
            restate_refused = Some(e.to_string());
            story_rows_for(market, roots, clock, &tickers, resolve, true)?
        }
        Err(e) => return Err(e),
    };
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
                    items: no_rows(why),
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
        writes: if restate_refused.is_some() {
            Vec::new()
        } else {
            report.writes
        },
        restate_refused,
        notes: report.notes,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::market::MarketId;
    use stock_strategy::playbook::story;

    use super::{
        CAUSE_NOT_A_MISSING_READ, Fetch, NO_NAME_PRODUCER, RuntimeNames, fetch_of, judge,
        runtime_names,
    };

    /// The fetch table: the US surprise and both markets' news are read for one name; the theme,
    /// the 13F and the statements are not (market-wide or scheduled sources); a read that says
    /// what it says is not read again.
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
            fetch_of(Us, story::THEME_LEAD, "SOURCE_NOT_ACTIVE"),
            Err(NO_NAME_PRODUCER)
        );
        assert_eq!(
            fetch_of(Us, story::SMART_MONEY_NET, "SOURCE_NOT_ACTIVE"),
            Err(NO_NAME_PRODUCER)
        );
        assert_eq!(
            fetch_of(Kr, story::EARN_GROWTH, "NO_STATEMENT"),
            Err(NO_NAME_PRODUCER)
        );
    }

    /// A US name whose story run knows its earnings and filings but not its surprise or its news:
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
        // earnings 0.20 + filings 0.15 + up/down 0.10 known: the card's coverage. The grade is the
        // strategy's rule on that card (`profile::grade_of`), read as it answers — a grade, or an
        // ungraded cause that is never blank.
        assert_eq!(coverage, 450_000);
        if let Err(cause) = &grade {
            assert!(!cause.is_empty());
        }
    }

    /// The runtime reader: no directory read is an error, never an empty list.
    #[test]
    fn no_runtime_read_is_an_error() {
        let missing = std::env::temp_dir().join("grade-inputs-no-such-state-dir");
        let err = runtime_names(&[missing], "KR").expect_err("nothing read");
        assert!(err.contains("MISSING"), "{err}");
        assert_eq!(RuntimeNames::default().names.len(), 0);
    }
}
