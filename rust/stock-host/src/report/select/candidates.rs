//! The session's candidates the AI reviews: the runner's `candidate_day` rows of one market and
//! session (`runtime.sqlite` of each `--runtime-state`, opened read-only), still A/B
//! (`last_grade` NULL) with a scenario, on a stock graded S or A — the names the package's
//! stock-grade gate admits (정민님 2026-10-28) and the only ones the AI may make final candidates
//! (정민님 2026-11-01 "s,a등급 종목들 최종 ai검수").
//!
//! The stock grade is the row's own (`stock_grade`, runtime generation 32 — the planner's
//! `entry_grade`, written with the row); a row written before it (`NULL`, or a file of an older
//! generation) takes the name's newest grade-fill record of the last [`RECORD_DAYS`] local days
//! (`data/state/grade_inputs`, the record the planner prefers), else it is not reviewed
//! (`UNGRADED`) — never a grade made up.
//!
//! One review per `(symbol, setup)`: the strategies sharing a setup on a name are one review (the
//! highest-scored row stands for them), a name's other setups are reviews of their own.
//!
//! The desk's insight reads one name the same way ([`of_symbol`], [`record_grade`] for a name
//! without a row), and the desk checks a stored insight against the name's current rows with
//! [`keys_of_symbol`] (no grades read).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::Value;
use stock_domain::market::MarketId;

use crate::surface_http::runtime::RuntimeConfig;

/// The grades the AI reviews.
pub const REVIEWED_GRADES: [&str; 2] = ["S", "A"];

/// The grades the AI reviews in `market`: the ones a new entry admits there (KR adds B beside S·A,
/// 정민님 2026-11-01 — `stock_strategy::playbook::profile::admitted_in_market`).
#[must_use]
pub fn reviewed_grades(market: MarketId) -> &'static [&'static str] {
    match market {
        MarketId::Kr => &["S", "A", "B"],
        _ => &REVIEWED_GRADES,
    }
}

/// Local days of grade-fill records a row without its own grade reads back.
pub const RECORD_DAYS: u64 = 5;

/// One `(symbol, setup)` of the session.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    /// `KR` · `US`.
    pub market: MarketId,
    /// The session.
    pub session: NaiveDate,
    /// The runner's instrument id.
    pub symbol: String,
    /// The playbook code (`PB_PULL`).
    pub setup: String,
    /// The strategies (`ID@VERSION`) of the rows, the standing one first.
    pub strategies: Vec<String>,
    /// The card grade (`A` · `B`).
    pub card_grade: String,
    /// The card score C, ppm.
    pub score_ppm: i64,
    /// Story S, playbook P, story weight w (ppm), when the card has a story.
    pub s_ppm: Option<i64>,
    /// See [`Candidate::s_ppm`].
    pub p_ppm: Option<i64>,
    /// See [`Candidate::s_ppm`].
    pub w_ppm: Option<i64>,
    /// The card's per-indicator array.
    pub indicators: Value,
    /// The scenario document (`coordinates` …).
    pub scenario: Value,
    /// `S` · `A` · `B` · `C` · `UNGRADED`.
    pub stock_grade: String,
    /// Where the stock grade came from (`ROW` · `RECORD <day>`) and its basis, when known.
    pub stock_grade_basis: Value,
    /// The planner's gate preview, when it previewed the row.
    pub gate_verdict: Option<String>,
    /// Its codes.
    pub gate_codes: Option<String>,
}

impl Candidate {
    /// The scenario's id and revision, the review's reuse key with the market, symbol and setup.
    #[must_use]
    pub fn scenario_key(&self) -> (String, i64) {
        (
            self.scenario["scenario_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            self.scenario["revision"].as_i64().unwrap_or(0),
        )
    }

    /// Whether the AI reviews it ([`reviewed_grades`] of its market).
    #[must_use]
    pub fn reviewed(&self) -> bool {
        reviewed_grades(self.market).contains(&self.stock_grade.as_str())
    }
}

/// When a market's session date is over, market-local `(hour, minute)`: KR 15:40 (the closing
/// call done), US 16:30 (the deploy's shut windows). The batch runs before the open or in the
/// evening, never inside a session's last minutes.
pub const SESSION_OVER_LOCAL: [(MarketId, u32, u32); 2] =
    [(MarketId::Kr, 15, 40), (MarketId::Us, 16, 30)];

/// The first session date not over at `now_us` (UTC µs): the market's local date, or the day after
/// once its session is over ([`SESSION_OVER_LOCAL`]) — the runner's rule (`session_of`: today's
/// until it is over, else the next trading day's), here without the calendar: [`next_session`]
/// then takes the earliest date from it that has candidate rows, so a weekend or a holiday falls
/// through to the next trading day's rows.
#[must_use]
pub fn session_floor(market: MarketId, now_us: i64) -> NaiveDate {
    use chrono::Timelike;
    let local = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(now_us)
        .unwrap_or_default()
        .with_timezone(&stock_data::calendar::market_tz(market));
    let (hour, minute) = SESSION_OVER_LOCAL
        .iter()
        .find(|(m, _, _)| *m == market)
        .map_or((24, 0), |(_, h, m)| (*h, *m));
    let date = local.date_naive();
    if (local.hour(), local.minute()) >= (hour, minute) {
        date.succ_opt().unwrap_or(date)
    } else {
        date
    }
}

/// The session the batch asks about when none is named: the earliest session at or after `today`
/// (give it [`session_floor`]) that has candidate rows.
///
/// # Errors
///
/// No runtime database reads, or none holds a session from `today` on.
pub fn next_session(
    runtime: &RuntimeConfig,
    market: MarketId,
    today: NaiveDate,
) -> Result<NaiveDate, String> {
    let mut found: Option<NaiveDate> = None;
    for path in databases(runtime) {
        let conn = open(&path)?;
        let session: Option<String> = conn
            .query_row(
                "SELECT MIN(session) FROM candidate_day WHERE market = ?1 AND session >= ?2",
                params![market.code(), today.format("%Y-%m-%d").to_string()],
                |row| row.get(0),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(day) = session.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()) {
            found = Some(found.map_or(day, |held| held.min(day)));
        }
    }
    found.ok_or_else(|| {
        format!(
            "AI_NO_SESSION: {} 후보 행이 {today} 이후 세션에 없음",
            market.code()
        )
    })
}

/// The newest session before `before` that has candidate rows (`None` = none) — the desk's
/// fallback when no session from its day on has rows (`surface_http::runtime::ai_selection`); the
/// batch never asks it.
///
/// # Errors
///
/// A runtime database that does not open or read.
pub fn latest_session_before(
    runtime: &RuntimeConfig,
    market: MarketId,
    before: NaiveDate,
) -> Result<Option<NaiveDate>, String> {
    let mut found: Option<NaiveDate> = None;
    for path in databases(runtime) {
        let conn = open(&path)?;
        let session: Option<String> = conn
            .query_row(
                "SELECT MAX(session) FROM candidate_day WHERE market = ?1 AND session < ?2",
                params![market.code(), before.format("%Y-%m-%d").to_string()],
                |row| row.get(0),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(day) = session.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()) {
            found = Some(found.map_or(day, |held| held.max(day)));
        }
    }
    Ok(found)
}

/// Every `(symbol, setup)` of `market`'s `session` ([`Candidate`]), the reviewed first: stock grade
/// S before A, then the score, high first; the others after, in the same order.
///
/// # Errors
///
/// A runtime database that does not open or read.
pub fn read(
    runtime: &RuntimeConfig,
    data_state: &Path,
    market: MarketId,
    session: NaiveDate,
) -> Result<Vec<Candidate>, String> {
    let records = grade_records(data_state, market, session);
    let mut by_key: BTreeMap<(String, String), Candidate> = BTreeMap::new();
    for path in databases(runtime) {
        let conn = open(&path)?;
        let has_grade = conn
            .prepare("SELECT stock_grade, stock_grade_json FROM candidate_day LIMIT 0")
            .is_ok();
        let sql = format!(
            "SELECT symbol, strategy, setup, grade, score_ppm, s_ppm, p_ppm, w_ppm, \
             indicators_json, scenario_json, gate_verdict, gate_codes, {}, updated_ns \
             FROM candidate_day WHERE market = ?1 AND session = ?2 \
             AND last_grade IS NULL AND scenario_json IS NOT NULL",
            if has_grade {
                "stock_grade, stock_grade_json"
            } else {
                "NULL, NULL"
            }
        );
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let rows = stmt
            .query_map(
                params![market.code(), session.format("%Y-%m-%d").to_string()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, Option<i64>>(5)?,
                        row.get::<_, Option<i64>>(6)?,
                        row.get::<_, Option<i64>>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, Option<String>>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, Option<String>>(13)?,
                        row.get::<_, i64>(14)?,
                    ))
                },
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        for row in rows {
            let (
                symbol,
                strategy,
                setup,
                card_grade,
                score_ppm,
                s_ppm,
                p_ppm,
                w_ppm,
                indicators,
                scenario,
                gate_verdict,
                gate_codes,
                stock_grade,
                stock_grade_json,
                updated_ns,
            ) = row.map_err(|e| format!("{}: {e}", path.display()))?;
            // A grade-fill record judged after the row was written decides (the planner prefers
            // the record too — `plan.rs` `deciding_record`): the morning fill lands after the
            // evening rows, and a waiting row is not rewritten for it.
            let newer = records
                .get(&symbol)
                .is_some_and(|(_, record)| record.as_of_ns > updated_ns);
            let stock_grade = if newer { None } else { stock_grade };
            let (stock_grade, basis) = match stock_grade {
                Some(grade) => (
                    grade,
                    serde_json::json!({
                        "from": "ROW",
                        "basis": stock_grade_json
                            .as_deref()
                            .and_then(|text| serde_json::from_str::<Value>(text).ok())
                    }),
                ),
                None => match records.get(&symbol) {
                    Some((day, record)) => (
                        record
                            .grade
                            .clone()
                            .unwrap_or_else(|| "UNGRADED".to_owned()),
                        serde_json::json!({
                            "from": format!("RECORD {day}"),
                            "newer_than_row": newer,
                            "story_ppm": record.story_ppm,
                            "coverage_ppm": record.coverage_ppm,
                            "ungraded": record.ungraded,
                            "items": record.items,
                        }),
                    ),
                    None => (
                        "UNGRADED".to_owned(),
                        serde_json::json!({"from": "NONE", "cause": "NO_ROW_GRADE_NO_RECORD"}),
                    ),
                },
            };
            let candidate = Candidate {
                market,
                session,
                symbol: symbol.clone(),
                setup: setup.clone(),
                strategies: vec![strategy.clone()],
                card_grade,
                score_ppm,
                s_ppm,
                p_ppm,
                w_ppm,
                indicators: serde_json::from_str(&indicators).unwrap_or(Value::Null),
                scenario: serde_json::from_str(&scenario).unwrap_or(Value::Null),
                stock_grade,
                stock_grade_basis: basis,
                gate_verdict,
                gate_codes,
            };
            match by_key.get_mut(&(symbol.clone(), setup.clone())) {
                Some(held) if held.score_ppm >= candidate.score_ppm => {
                    if !held.strategies.contains(&strategy) {
                        held.strategies.push(strategy);
                    }
                }
                Some(held) => {
                    let mut strategies = vec![strategy];
                    for s in held.strategies.drain(..) {
                        if !strategies.contains(&s) {
                            strategies.push(s);
                        }
                    }
                    *held = Candidate {
                        strategies,
                        ..candidate
                    };
                }
                None => {
                    by_key.insert((symbol, setup), candidate);
                }
            }
        }
    }
    let mut out: Vec<Candidate> = by_key.into_values().collect();
    out.sort_by_key(order_key);
    Ok(out)
}

/// One name's rows as the desk's insight reads them.
#[derive(Clone, Debug, PartialEq)]
pub enum OfSymbol {
    /// The market's next session with candidate rows and the name's rows in it (the reviewed
    /// first — [`read`]'s order); empty = not a candidate that session.
    Session(NaiveDate, Vec<Candidate>),
    /// No session from today on has candidate rows for the market.
    NoSession,
    /// The rows could not be read (no runtime state given, or a database that does not open).
    Unread(String),
}

/// `market:symbol`'s rows of the session the batch would ask about at `now_us`
/// ([`session_floor`] → [`next_session`]), graded as [`read`] grades them.
#[must_use]
pub fn of_symbol(
    runtime: &RuntimeConfig,
    data_state: &Path,
    market: MarketId,
    symbol: &str,
    now_us: i64,
) -> OfSymbol {
    if databases(runtime).is_empty() {
        return OfSymbol::Unread(
            "러너 상태 폴더(--runtime-state)가 주어지지 않았거나 runtime.sqlite 가 없음".to_owned(),
        );
    }
    let session = match next_session(runtime, market, session_floor(market, now_us)) {
        Ok(session) => session,
        Err(why) if why.starts_with("AI_NO_SESSION") => return OfSymbol::NoSession,
        Err(why) => return OfSymbol::Unread(why),
    };
    match read(runtime, data_state, market, session) {
        Ok(rows) => OfSymbol::Session(
            session,
            rows.into_iter().filter(|c| c.symbol == symbol).collect(),
        ),
        Err(why) => OfSymbol::Unread(why),
    }
}

/// `symbol`'s newest grade-fill record of the session's last [`RECORD_DAYS`] days: its grade
/// (`UNGRADED` when the record grades none) and the day it was read from.
#[must_use]
pub fn record_grade(
    data_state: &Path,
    market: MarketId,
    session: NaiveDate,
    symbol: &str,
) -> Option<(String, String)> {
    grade_records(data_state, market, session)
        .remove(symbol)
        .map(|(day, record)| (record.grade.unwrap_or_else(|| "UNGRADED".to_owned()), day))
}

/// A session and the `(setup, scenario id)` of one name's rows in it ([`keys_of_symbol`]).
pub type SymbolKeys = (NaiveDate, Vec<(String, String)>);

/// The `(setup, scenario id)` of `market:symbol`'s rows in the market's next session from `floor`
/// (the rows [`read`] reads, without their grades — the desk's cheap check that a stored insight
/// still stands), `None` when no session ahead has rows.
///
/// # Errors
///
/// A runtime database that does not open or read.
pub fn keys_of_symbol(
    runtime: &RuntimeConfig,
    market: MarketId,
    floor: NaiveDate,
    symbol: &str,
) -> Result<Option<SymbolKeys>, String> {
    let session = match next_session(runtime, market, floor) {
        Ok(session) => session,
        Err(why) if why.starts_with("AI_NO_SESSION") => return Ok(None),
        Err(why) => return Err(why),
    };
    let mut keys: Vec<(String, String)> = Vec::new();
    for path in databases(runtime) {
        let conn = open(&path)?;
        let mut stmt = conn
            .prepare(
                "SELECT setup, scenario_json FROM candidate_day WHERE market = ?1 AND session = ?2 \
                 AND symbol = ?3 AND last_grade IS NULL AND scenario_json IS NOT NULL",
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let rows = stmt
            .query_map(
                params![
                    market.code(),
                    session.format("%Y-%m-%d").to_string(),
                    symbol
                ],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
        for row in rows {
            let (setup, scenario) = row.map_err(|e| format!("{}: {e}", path.display()))?;
            let id = serde_json::from_str::<Value>(&scenario)
                .ok()
                .and_then(|s| s["scenario_id"].as_str().map(str::to_owned))
                .unwrap_or_default();
            if !keys.contains(&(setup.clone(), id.clone())) {
                keys.push((setup, id));
            }
        }
    }
    Ok(Some((session, keys)))
}

fn order_key(c: &Candidate) -> (u8, u8, i64, String, String) {
    let reviewed = u8::from(!c.reviewed());
    let grade = match c.stock_grade.as_str() {
        "S" => 0,
        "A" => 1,
        "B" => 2,
        "C" => 3,
        _ => 4,
    };
    (
        reviewed,
        grade,
        -c.score_ppm,
        c.symbol.clone(),
        c.setup.clone(),
    )
}

/// The runtime databases of the deployment, each once.
fn databases(runtime: &RuntimeConfig) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for dir in &runtime.state_dirs {
        let path = dir.join("runtime.sqlite");
        if path.is_file() && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn open(path: &Path) -> Result<Connection, String> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("{}: 열지 못함 — {e}", path.display()))?;
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(conn)
}

/// The newest grade-fill record of each name over the session's last [`RECORD_DAYS`] local days
/// (the session day included), with the day it was read from — also the candidate ledger's grade
/// of a runner candidate with no card row (`surface_http::runtime::ai_selection`).
pub(crate) fn grade_records(
    data_state: &Path,
    market: MarketId,
    session: NaiveDate,
) -> BTreeMap<String, (String, stock_analysis::grade_inputs::GradeRecord)> {
    let mut out: BTreeMap<String, (String, stock_analysis::grade_inputs::GradeRecord)> =
        BTreeMap::new();
    for back in 0..=RECORD_DAYS {
        let Some(day) = session.checked_sub_days(chrono::Days::new(back)) else {
            continue;
        };
        let day = day.format("%Y-%m-%d").to_string();
        let path = stock_analysis::grade_inputs::records_path(data_state, market, &day);
        let Ok(Some(records)) = stock_analysis::grade_inputs::read_records(&path) else {
            continue;
        };
        for (symbol, record) in records.records {
            // The runner's records only: a desk request never moves a grade the runner admits by
            // (정민님 2026-11-03).
            if record.trigger != stock_analysis::grade_inputs::TRIGGER_BATCH {
                continue;
            }
            // A record of another grade table than the market's current one (a US record before
            // `stock-grade.2026-11-03.1`) is not the grade.
            if !stock_analysis::grade_inputs::record_is_current(&record, market) {
                continue;
            }
            let newer = out
                .get(&symbol)
                .is_none_or(|(_, held)| held.as_of_ns < record.as_of_ns);
            if newer {
                out.insert(symbol, (day.clone(), record));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DDL_31: &str = "CREATE TABLE candidate_day (session TEXT, market TEXT, symbol TEXT, \
        strategy TEXT, setup TEXT, grade TEXT, score_ppm INTEGER, s_ppm INTEGER, p_ppm INTEGER, \
        w_ppm INTEGER, indicators_json TEXT, scenario_json TEXT, first_seen_ns INTEGER, \
        updated_ns INTEGER, last_grade TEXT, downgraded_ns INTEGER, gate_verdict TEXT, \
        gate_codes TEXT, gate_detail_json TEXT, gate_at_ns INTEGER)";

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aisel-cand-{name}-{}-{}",
            std::process::id(),
            crate::report::worker::now_us()
        ));
        std::fs::create_dir_all(&dir).expect("dir");
        dir
    }

    fn insert(conn: &Connection, symbol: &str, strategy: &str, setup: &str, score: i64) {
        conn.execute(
            "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, score_ppm, \
             indicators_json, scenario_json, first_seen_ns, updated_ns) VALUES \
             ('2026-11-02', 'KR', ?1, ?2, ?3, 'A', ?4, '[]', \
             '{\"scenario_id\":\"SCN:x\",\"revision\":2,\"coordinates\":{}}', 1, 1)",
            params![symbol, strategy, setup, score],
        )
        .expect("insert");
    }

    #[test]
    fn rows_group_by_symbol_and_setup_and_an_old_file_reads_the_grade_records() {
        let state = temp("state");
        let data_state = temp("data");
        let conn = Connection::open(state.join("runtime.sqlite")).expect("db");
        conn.execute_batch(DDL_31).expect("ddl");
        insert(&conn, "005930", "S06@1.6.0", "PB_PULL", 600_000);
        insert(&conn, "005930", "S12@1.6.0", "PB_PULL", 700_000);
        insert(&conn, "005930", "S04@1.14.0", "PB_BRK", 650_000);
        insert(&conn, "000660", "S06@1.6.0", "PB_PULL", 800_000);
        // A fallen row is not read.
        conn.execute(
            "UPDATE candidate_day SET last_grade = 'C', downgraded_ns = 2 WHERE symbol = '000660'",
            [],
        )
        .expect("fall");
        drop(conn);
        let day_dir = data_state.join("grade_inputs");
        std::fs::create_dir_all(&day_dir).expect("dir");
        std::fs::write(
            day_dir.join("KR-2026-11-01.records.json"),
            serde_json::json!({
                "schema": stock_analysis::grade_inputs::RECORD_SCHEMA,
                "market": "KR", "day": "2026-11-01",
                "records": {"005930": {
                    "market": "KR", "symbol": "005930", "as_of_ns": 5,
                    "rule": "r", "grade_table": "GRADE", "sources": [], "trigger": "batch",
                    "grade": "S", "story_ppm": 810000, "coverage_ppm": 900000, "items": []
                }}
            })
            .to_string(),
        )
        .expect("records");
        let runtime = RuntimeConfig {
            state_dirs: vec![state.clone()],
            ..RuntimeConfig::default()
        };
        let session = NaiveDate::from_ymd_opt(2026, 11, 2).expect("d");
        let rows = read(&runtime, &data_state, MarketId::Kr, session).expect("read");
        assert_eq!(rows.len(), 2, "{rows:#?}");
        let pull = rows.iter().find(|c| c.setup == "PB_PULL").expect("pull");
        assert_eq!(pull.strategies, vec!["S12@1.6.0", "S06@1.6.0"]);
        assert_eq!(pull.score_ppm, 700_000);
        assert_eq!(pull.stock_grade, "S");
        assert_eq!(pull.stock_grade_basis["from"], "RECORD 2026-11-01");
        assert_eq!(pull.scenario_key(), ("SCN:x".to_owned(), 2));
        assert!(pull.reviewed());
        // The higher score of the two setups first.
        assert_eq!(rows[0].setup, "PB_PULL");
        assert_eq!(
            next_session(
                &runtime,
                MarketId::Kr,
                NaiveDate::from_ymd_opt(2026, 11, 1).expect("d")
            )
            .expect("next"),
            session
        );
        assert!(
            next_session(
                &runtime,
                MarketId::Kr,
                NaiveDate::from_ymd_opt(2026, 11, 3).expect("d")
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&data_state);
    }

    #[test]
    fn a_session_over_gives_way_to_the_next_date() {
        let at = |rfc: &str| {
            chrono::DateTime::parse_from_rfc3339(rfc)
                .expect("t")
                .timestamp_micros()
        };
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 11, d).expect("d");
        // KR: the 08:14 refresh asks today's session, the 21:30 run the next one.
        assert_eq!(
            session_floor(MarketId::Kr, at("2026-11-02T08:14:00+09:00")),
            day(2)
        );
        assert_eq!(
            session_floor(MarketId::Kr, at("2026-11-02T15:39:00+09:00")),
            day(2)
        );
        assert_eq!(
            session_floor(MarketId::Kr, at("2026-11-02T21:30:00+09:00")),
            day(3)
        );
        // US: 07:58 ET asks that day's session; after the close the next one.
        assert_eq!(
            session_floor(MarketId::Us, at("2026-11-02T07:58:00-05:00")),
            day(2)
        );
        assert_eq!(
            session_floor(MarketId::Us, at("2026-11-02T20:00:00-05:00")),
            day(3)
        );
    }

    #[test]
    fn the_rows_grade_stands_unless_a_record_is_newer_than_the_row() {
        let state = temp("state32");
        let data_state = temp("data32");
        let conn = Connection::open(state.join("runtime.sqlite")).expect("db");
        conn.execute_batch(DDL_31).expect("ddl");
        conn.execute_batch(
            "ALTER TABLE candidate_day ADD COLUMN stock_grade TEXT; \
             ALTER TABLE candidate_day ADD COLUMN stock_grade_json TEXT;",
        )
        .expect("generation 32");
        insert(&conn, "005930", "S06@1.6.0", "PB_PULL", 600_000);
        conn.execute(
            "UPDATE candidate_day SET stock_grade = 'B', stock_grade_json = '{}', updated_ns = 10",
            [],
        )
        .expect("grade");
        drop(conn);
        let write_record = |as_of: i64| {
            let dir = data_state.join("grade_inputs");
            std::fs::create_dir_all(&dir).expect("dir");
            std::fs::write(
                dir.join("KR-2026-11-02.records.json"),
                serde_json::json!({
                    "schema": stock_analysis::grade_inputs::RECORD_SCHEMA,
                    "market": "KR", "day": "2026-11-02",
                    "records": {"005930": {
                        "market": "KR", "symbol": "005930", "as_of_ns": as_of,
                        "rule": "r", "grade_table": "GRADE", "sources": [], "trigger": "batch",
                        "grade": "S", "items": []
                    }}
                })
                .to_string(),
            )
            .expect("records");
        };
        let runtime = RuntimeConfig {
            state_dirs: vec![state.clone()],
            ..RuntimeConfig::default()
        };
        let session = NaiveDate::from_ymd_opt(2026, 11, 2).expect("d");
        // A record older than the row: the row's B stands — reviewed in KR (S·A·B since 11-01), not in
        // US.
        write_record(5);
        let rows = read(&runtime, &data_state, MarketId::Kr, session).expect("read");
        assert_eq!(rows[0].stock_grade, "B");
        assert_eq!(rows[0].stock_grade_basis["from"], "ROW");
        assert!(rows[0].reviewed());
        assert!(!reviewed_grades(MarketId::Us).contains(&rows[0].stock_grade.as_str()));
        // A record judged after the row: its S decides.
        write_record(20);
        let rows = read(&runtime, &data_state, MarketId::Kr, session).expect("read");
        assert_eq!(rows[0].stock_grade, "S");
        assert_eq!(rows[0].stock_grade_basis["newer_than_row"], true);
        assert!(rows[0].reviewed());
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&data_state);
    }

    #[test]
    fn one_names_rows_its_keys_and_a_name_without_rows() {
        let state = temp("one");
        let data_state = temp("one-data");
        let conn = Connection::open(state.join("runtime.sqlite")).expect("db");
        conn.execute_batch(DDL_31).expect("ddl");
        insert(&conn, "005930", "S06@1.6.0", "PB_PULL", 600_000);
        insert(&conn, "005930", "S04@1.14.0", "PB_BRK", 650_000);
        insert(&conn, "000660", "S06@1.6.0", "PB_PULL", 800_000);
        drop(conn);
        let runtime = RuntimeConfig {
            state_dirs: vec![state.clone()],
            ..RuntimeConfig::default()
        };
        // 2026-11-01 12:00 KST: the next session with rows is 11-02.
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-01T12:00:00+09:00")
            .expect("t")
            .timestamp_micros();
        let session = NaiveDate::from_ymd_opt(2026, 11, 2).expect("d");
        match of_symbol(&runtime, &data_state, MarketId::Kr, "005930", now) {
            OfSymbol::Session(day, rows) => {
                assert_eq!(day, session);
                assert_eq!(rows.len(), 2, "{rows:?}");
                assert!(rows.iter().all(|c| c.symbol == "005930"));
            }
            other => panic!("{other:?}"),
        }
        match of_symbol(&runtime, &data_state, MarketId::Kr, "035720", now) {
            OfSymbol::Session(day, rows) => {
                assert_eq!(day, session);
                assert!(rows.is_empty());
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            of_symbol(
                &RuntimeConfig::default(),
                &data_state,
                MarketId::Kr,
                "005930",
                now
            ),
            OfSymbol::Unread(_)
        ));
        let floor = NaiveDate::from_ymd_opt(2026, 11, 1).expect("d");
        let (day, keys) = keys_of_symbol(&runtime, MarketId::Kr, floor, "005930")
            .expect("read")
            .expect("a session");
        assert_eq!(day, session);
        assert_eq!(keys.len(), 2);
        assert!(keys.iter().all(|(_, id)| id == "SCN:x"));
        let later = NaiveDate::from_ymd_opt(2026, 11, 3).expect("d");
        assert_eq!(
            keys_of_symbol(&runtime, MarketId::Kr, later, "005930").expect("read"),
            None
        );
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&data_state);
    }
}
