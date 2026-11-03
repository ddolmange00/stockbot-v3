//! What the AI final selection's verdicts were worth (`plan/DESK-1101.md` §4-9,
//! `plan/impl/DESK-1101-RUN.md` P1-9; 정민님 2026-11-01: "AI FINAL vs WATCH·REJECT(S/A) 3·5·10세션
//! 초과수익·손절률·MFE, AI 시나리오 vs 원래 시나리오 반사실") — **measurement only**: no trading path
//! reads it; it is the number the owner judges stage 2 (applying the AI's scenario picks) by.
//!
//! # Input (all read-only)
//!
//! * the runner's AI selection files `<state>/ai_selection/<M>-<session>.json`
//!   (`stock_strategy::playbook::ai_selection`, [`AiSelectionFile::parse`]);
//! * the batch's store `<state>/ai_selection.sqlite` (schema [`STORE_SCHEMA`]): each review's
//!   `adjust_check` — the scenario's own coordinates (`before`) and the AI's picks (`after`) as the
//!   batch's checker resolved them;
//! * the canonical lake's D1 bars, through [`crate::tag_edge::load_tape`]: a bar is read only when its
//!   `pit_available_at_ns ≤ as-of`, a date is a session when at least
//!   [`crate::tag_edge::MIN_SESSION_INSTRUMENTS`] instruments hold a knowable bar on it (a session not
//!   yet ingested is not one — its windows stay `PENDING`).
//!
//! # One observation
//!
//! Per market-session `S` with a file and per `(symbol, setup)` the file names: the verdict in
//! force at `S`'s regular open (KR 09:00 Seoul, US 09:30 New York — `stock_data::calendar`) read by
//! the file's own point-in-time rule ([`AiSelectionFile::reading`]: the latest review decided at or
//! before the instant, the PM pass's demotions included). A key without a review at the open is not
//! measured: with a missing row by then the rule traded it (the runner's `admission`) — counted by
//! the row's cause in [`Head::not_reviewed`], whatever came later; with nothing by then its review
//! came after the open (not knowable before it) — counted in [`Head::decided_after_open`].
//!
//! Each observation is measured over `h` ∈ [`HORIZONS`] sessions **including `S`**: the window is
//! `S, S+1, …, S+h−1` of the tape, the reference `R` the session before `S`.
//!
//! | variant | what | basis |
//! |---|---|---|
//! | `OPEN` | `ret = close[S+h−1] ÷ open[S] − 1`, the benchmark's the same way ([`benchmark_of`]: KOSPI · SPY), `excess = ret − bench`; `MFE = max high ÷ open[S] − 1`, `MAE = min low ÷ open[S] − 1` over the window; `cost` = the round trip [`CostBasis`] charges on `R`'s bar (the same measurement cost `tag_edge` uses) | %, before costs (`cost_pct` beside it) |
//! | `SCENARIO_BEFORE` | the scenario's own `E` · `H` · first target `T1` played on the window ([`play`]) | R = `E − H` |
//! | `SCENARIO_AFTER` | the same with the AI's picks — only when the picks moved a coordinate **and** passed the checker (`changed` non-empty, `valid`): a refused adjustment is not a counterfactual. Played under the scenario's own exit rule ([`StoredAdjust::after_on_scenario_exit`], 11-02 audit): a scenario without a target plays the picks without one too (their targets not measured), so the two rows never compare two exit rules | R = `E − H` of the picks |
//!
//! Status (every variant): `COMPLETE`; `PENDING` (the window's last session is not knowable yet —
//! never a miss); `NO_SESSION` (the file's session is not a session of the tape, though later ones
//! are); `BAR_MISSING` (the instrument has no bar on `R` or a window session — a halt or an ingest
//! gap); `PRICE_BREAK` (a move no session can make, `is_series_break`, between `R` and the window's
//! end — a corporate action: the raw comparison is not a return). Scenario variants also:
//! `NO_REVIEW` (the store does not hold the review or its check) and `NO_SCENARIO` (no usable
//! `E > H`). The benchmark's own state is `bench_status`; without it `excess` is absent, `ret` stays.
//!
//! # The scenario play ([`play`])
//!
//! A measurement convention on daily bars, not the runner's order mechanics:
//!
//! * **Entry.** `E` at or below `R`'s close is a pullback (a resting buy limit): filled at the open
//!   when the open is at or below `E`, else at `E` on the first bar whose low reaches it. `E` above
//!   it is a breakout (a buy stop): at the open when the open is at or above `E`, else at `E` on the
//!   first bar whose high reaches it. A pullback that opens at or below `H` (`GAP_THROUGH_STOP`) or a
//!   breakout that opens at or above `T1` (`GAP_THROUGH_TARGET`) is not entered. No touch in the
//!   window = `NOT_FILLED`.
//! * **Exit.** After the fill the first of `H` (stop) and `T1` (target). On a later bar an open
//!   beyond either exits at the open; else a low at or under `H` exits at `H`, a high at or over `T1`
//!   at `T1`. On the fill bar itself (unless filled at the open, when the whole bar follows the fill)
//!   the bar does not tell the order: the stop counts when the low reaches `H`, the target only when
//!   the path guarantees it came after the fill (a breakout — the high was made after crossing `E`).
//!   **Both touched on one bar = `AMBIGUOUS`, counted as a stop** (exit at `H`). Neither by the
//!   window's end = `OPEN`, marked at the last close.
//! * **R.** `exit_r = (exit − fill) ÷ (E − H)`; `mfe_r` / `mae_r` = the best and worst price after
//!   the fill over the same unit (the fill bar contributes its close and its low unless filled at the
//!   open; the exit bar only its exit price).
//! * **Stop rate** = (`STOP` + `AMBIGUOUS`) ÷ filled ([`ScenarioStats`]).
//!
//! # Output
//!
//! `ai_selection_outcome.v1` in the analysis lake, partition `market=<M>`, replaced whole per run
//! (every session re-measured on the bars as now known — a corrected bar corrects its rows): one
//! `HEAD` row ([`Head`] as JSON) and one `OBS` row per observation × horizon × variant. The desk
//! reads it ([`read_run`]) and summarises it ([`summarize`]) — the same function the CLI logs with.
//!
//! The KR benchmark is KOSPI for every KR name (the desk's market benchmark), KOSDAQ names
//! included.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use arrow::array::{Date32Array, Float64Array, Int32Array, Int64Array, RecordBatch, StringArray};
use chrono::{NaiveDate, TimeZone};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use stock_data::edge::segments::is_series_break;
use stock_lake::analysis_schema::{
    AI_SELECTION_OUTCOME_DATASET, AI_SELECTION_OUTCOME_V1, ai_selection_outcome_schema_v1,
};
use stock_lake::layout;
use stock_strategy::playbook::ai_selection::{AiSelectionFile, DIR as SELECTION_DIR};

use crate::capture::ticker_of;
use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_date, opt_f64, opt_i32, opt_i64, opt_str};
use crate::tag_edge::{CostBasis, DayBar, MonthFailure, Tape, load_tape_with};
use crate::time::{date_label, date_of, date32, market_tz};

/// The rules above (bump with any change of a window, a status, the play or a statistic).
pub const AI_MEASURE_RULE: &str = "ai-measure.2026-11-01.1";
/// The horizons, in sessions including the session itself.
pub const HORIZONS: [u32; 3] = [3, 5, 10];
/// The KR benchmark lane (`python/stockbot_io/universe/benchmarks.v1.json`).
pub const BENCHMARK_KR: &str = "KOSPI";
/// The US benchmark lane (the same file).
pub const BENCHMARK_US: &str = "SPY";
/// The selection batch's store below the data root's `state` (`stock-host`
/// `report::select::store::DB_FILE`).
pub const STORE_FILE: &str = "ai_selection.sqlite";
/// Its schema (`stock-host` `report::select::store::STORE_SCHEMA`).
pub const STORE_SCHEMA: &str = "ai_selection_store.v1";
/// A cell with fewer measured observations is a small sample (정민님: "표본 적음" under about 30).
pub const SMALL_SAMPLE_N: usize = 30;
/// … or with them from fewer sessions than this (one session's names share one market day).
pub const SMALL_SAMPLE_SESSIONS: usize = 5;
/// The verdict groups, in the order the desk shows them.
pub const GROUPS: [&str; 3] = ["FINAL", "WATCH", "REJECT"];

/// The variants of an observation (module doc).
pub const VARIANT_OPEN: &str = "OPEN";
/// See [`VARIANT_OPEN`].
pub const VARIANT_BEFORE: &str = "SCENARIO_BEFORE";
/// See [`VARIANT_OPEN`].
pub const VARIANT_AFTER: &str = "SCENARIO_AFTER";

/// The window was measured.
pub const COMPLETE: &str = "COMPLETE";
/// The window's last session is not knowable yet.
pub const PENDING: &str = "PENDING";
/// The file's session is not a session of the tape.
pub const NO_SESSION: &str = "NO_SESSION";
/// A bar of `R` or of the window is missing.
pub const BAR_MISSING: &str = "BAR_MISSING";
/// A corporate action sits in the window.
pub const PRICE_BREAK: &str = "PRICE_BREAK";
/// The store does not hold the review's check.
pub const NO_REVIEW: &str = "NO_REVIEW";
/// No usable `E > H`.
pub const NO_SCENARIO: &str = "NO_SCENARIO";

/// The benchmark lane of `market`.
#[must_use]
pub fn benchmark_of(market: &str) -> &'static str {
    if market == "US" {
        BENCHMARK_US
    } else {
        BENCHMARK_KR
    }
}

// ── the inputs ───────────────────────────────────────────────────────────────

/// A scenario's coordinates as the batch's checker stored them (`adjust_check.before` / `.after`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Coordinates {
    /// `E`.
    #[serde(default)]
    pub entry: Option<f64>,
    /// `X`.
    #[serde(default)]
    pub invalidation: Option<f64>,
    /// `H`.
    #[serde(default)]
    pub stop: Option<f64>,
    /// Targets, nearest first.
    #[serde(default)]
    pub targets: Vec<f64>,
}

/// The review's `adjust_check` (`stock-host` `report::select::adjust::AdjustCheck`), the fields
/// read here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StoredAdjust {
    /// The scenario's own.
    pub before: Coordinates,
    /// After the AI's picks.
    pub after: Coordinates,
    /// The coordinates the picks moved.
    #[serde(default)]
    pub changed: Vec<String>,
    /// The picks passed the checker.
    #[serde(default)]
    pub valid: bool,
}

impl StoredAdjust {
    /// Parses a stored `adjust_check` document.
    ///
    /// # Errors
    ///
    /// Not the checker's shape.
    pub fn parse(text: &str) -> Result<StoredAdjust> {
        serde_json::from_str(text).map_err(|e| invalid(format!("adjust_check: {e}")))
    }

    /// Whether the AI's picks are a counterfactual (moved a coordinate and passed the checker).
    #[must_use]
    pub fn counterfactual(&self) -> bool {
        self.valid && !self.changed.is_empty()
    }

    /// The AI's picks as `SCENARIO_AFTER` plays them (module doc): under the scenario's own exit
    /// rule (11-02 audit) — a scenario without a target is played without one, the picks' targets
    /// not measured (the runner trails it, and a T1 only one side has would make the two rows two
    /// exit rules); a scenario with one plays the picks' first target, or its own when the picks
    /// resolved none (the checker's `KEEP`).
    #[must_use]
    pub fn after_on_scenario_exit(&self) -> Coordinates {
        let mut after = self.after.clone();
        if self.before.targets.is_empty() {
            after.targets.clear();
        } else if after.targets.is_empty() {
            after.targets.clone_from(&self.before.targets);
        }
        after
    }
}

/// One verdict in force at a session's open.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    /// The session (`Date32`).
    pub session: i32,
    /// The runner's instrument id.
    pub symbol: String,
    /// The lake lane ([`ticker_of`]).
    pub instrument_id: String,
    /// The playbook code.
    pub setup: String,
    /// `FINAL` · `WATCH` · `REJECT`.
    pub grade: String,
    /// The rank among the final candidates.
    pub rank: Option<u32>,
    /// `HIGH` · `MEDIUM` · `LOW`.
    pub confidence: String,
    /// The review.
    pub review_id: String,
    /// When it was decided (UTC ns).
    pub decided_at_ns: i64,
    /// Its stored check, when the store holds it.
    pub adjust: Option<StoredAdjust>,
    /// OVERHAUL-1103 O-17: the review's earnings view of an event in the window, in words
    /// (`expect=… reaction=… conf=…`), when it gave one — the verdicts measured apart
    /// ([`Head::earnings_in_window`]).
    pub earnings_view: Option<String>,
}

/// What a run read and left out — the `HEAD` row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Head {
    /// [`AI_MEASURE_RULE`].
    pub rule: String,
    /// `KR` · `US`.
    pub market: String,
    /// The benchmark lane.
    pub benchmark: String,
    /// The round trip in words ([`CostBasis::describe`]).
    pub cost_basis: String,
    /// The tape's last session (`YYYY-MM-DD`) — how far the bars reach.
    pub last_session: Option<String>,
    /// The sessions whose files were read, ascending.
    pub sessions: Vec<String>,
    /// Files that did not read (`name: why`).
    pub files_unreadable: Vec<String>,
    /// The store's state: `OK`, `MISSING` or `UNREADABLE: why`.
    pub store: String,
    /// Verdicts measured.
    pub verdicts: usize,
    /// Keys with neither a review nor a missing row by the session's open (all came after it).
    pub decided_after_open: usize,
    /// Keys without a review but with a missing row by the open (the rule traded them), by its cause.
    pub not_reviewed: BTreeMap<String, usize>,
    /// Verdicts whose review or check the store does not hold.
    pub reviews_unread: usize,
    /// The D1 months of the window not on the tape, with why
    /// ([`crate::tag_edge::Tape::d1_months_short`] under `MonthFailure::Report`: a month that does
    /// not read whole is left off and named, its windows `BAR_MISSING`, never the market refused);
    /// absent from the row when none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub d1_months_short: BTreeMap<String, String>,
    /// Verdicts in force the batch wrote lower than the AI's own, by the review's `demotion`
    /// cause (D8 `AI_ADJUST_INVALID`: a FINAL on an adjustment the checker refused, measured as
    /// the WATCH it went to the runner as). Absent in a head written before it.
    #[serde(default)]
    pub demoted: BTreeMap<String, usize>,
    /// OVERHAUL-1103 O-17: verdicts whose review judged an earnings event in the window, by
    /// `<grade> <view words>` — counted apart so their skill is measured on its own. Absent in a
    /// head written before it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub earnings_in_window: BTreeMap<String, usize>,
}

/// Every verdict file of `market` below `state` and what the store holds of them, at the regular
/// open of each file's session ([`collect_at`]).
///
/// # Errors
///
/// A directory that does not list (a missing one is no files).
pub fn collect(state: &Path, market: &str, head: &mut Head) -> Result<Vec<Verdict>> {
    let dir = state.join(SELECTION_DIR);
    let mut files: Vec<(i32, PathBuf)> = Vec::new();
    match std::fs::read_dir(&dir) {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                let Some(day) = name
                    .strip_prefix(&format!("{market}-"))
                    .and_then(|rest| rest.strip_suffix(".json"))
                    .and_then(|day| NaiveDate::parse_from_str(day, "%Y-%m-%d").ok())
                else {
                    continue;
                };
                files.push((date32(day), entry.path()));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(invalid(format!("{}: {e}", dir.display()))),
    }
    files.sort();
    let store = open_store(&state.join(STORE_FILE), head);
    let mut verdicts = Vec::new();
    for (day, path) in files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let file = match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| AiSelectionFile::parse(&text))
        {
            Ok(file) if file.market == market && file.session == date_label(day) => file,
            Ok(file) => {
                head.files_unreadable.push(format!(
                    "{name}: 파일 안의 시장·세션 {} {} 이 이름과 다름",
                    file.market, file.session
                ));
                continue;
            }
            Err(why) => {
                head.files_unreadable.push(format!("{name}: {why}"));
                continue;
            }
        };
        head.sessions.push(date_label(day));
        let open_ns = regular_open_ns(market, day)?;
        for mut verdict in collect_at(&file, day, open_ns, head) {
            verdict.adjust = store
                .as_ref()
                .and_then(|conn| read_adjust(conn, &verdict.review_id).ok().flatten());
            if verdict.adjust.is_none() {
                head.reviews_unread += 1;
            }
            if let Some(cause) = store
                .as_ref()
                .and_then(|conn| read_demotion(conn, &verdict.review_id).ok().flatten())
            {
                *head.demoted.entry(cause).or_default() += 1;
            }
            verdicts.push(verdict);
        }
    }
    head.verdicts = verdicts.len();
    Ok(verdicts)
}

/// The verdicts of one file in force at `open_ns` (module doc, "One observation"), each key once,
/// without the store's check; what is left out is counted in `head`.
#[must_use]
pub fn collect_at(file: &AiSelectionFile, day: i32, open_ns: i64, head: &mut Head) -> Vec<Verdict> {
    let keys: BTreeSet<(&str, &str)> = file
        .rows
        .iter()
        .map(|r| (r.symbol.as_str(), r.setup.as_str()))
        .chain(
            file.missing
                .iter()
                .map(|m| (m.symbol.as_str(), m.setup.as_str())),
        )
        .collect();
    let mut out = Vec::new();
    for (symbol, setup) in keys {
        let reading = file.reading(symbol, open_ns);
        if let Some(row) = reading.reviews.get(setup) {
            let earnings_view = row.earnings_view.as_ref().map(|view| view.words());
            if let Some(words) = &earnings_view {
                *head
                    .earnings_in_window
                    .entry(format!("{} {words}", row.final_grade.code()))
                    .or_default() += 1;
            }
            out.push(Verdict {
                session: day,
                symbol: symbol.to_owned(),
                instrument_id: ticker_of(symbol),
                setup: setup.to_owned(),
                grade: row.final_grade.code().to_owned(),
                rank: row.rank,
                confidence: row.confidence.code().to_owned(),
                review_id: row.review_id.clone(),
                decided_at_ns: row.decided_at_ns,
                adjust: None,
                earnings_view,
            });
            continue;
        }
        // No review at the open: a failure by then = the rule traded it with that cause (the
        // runner's `admission`), whatever came later; nothing by then = decided after the open.
        if let Some(failure) = reading.failures.get(setup) {
            *head
                .not_reviewed
                .entry(failure.cause.code().to_owned())
                .or_default() += 1;
        } else {
            head.decided_after_open += 1;
        }
    }
    out
}

/// The regular open of `market`'s session `day` (UTC ns): KR 09:00 Seoul, US 09:30 New York.
///
/// # Errors
///
/// An unknown market or a day the zone cannot place.
pub fn regular_open_ns(market: &str, day: i32) -> Result<i64> {
    use stock_data::calendar::session::{KR_CONTINUOUS_OPEN, US_REGULAR_OPEN};
    let tz = market_tz(market)?;
    let open = if market == "US" {
        US_REGULAR_OPEN
    } else {
        KR_CONTINUOUS_OPEN
    };
    let date = date_of(day).ok_or_else(|| invalid(format!("day {day} is not a date")))?;
    let local = date
        .and_hms_opt(u32::from(open.hour()), u32::from(open.minute()), 0)
        .ok_or_else(|| invalid("open time"))?;
    tz.from_local_datetime(&local)
        .single()
        .and_then(|t| t.timestamp_nanos_opt())
        .ok_or_else(|| {
            invalid(format!(
                "{market} {}: no single open instant",
                date_label(day)
            ))
        })
}

fn open_store(path: &Path, head: &mut Head) -> Option<Connection> {
    if !path.is_file() {
        head.store = "MISSING".to_owned();
        return None;
    }
    let opened = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| e.to_string())
    .and_then(|conn| {
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(|e| e.to_string())?;
        let schema: Option<String> = conn
            .query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| {
                r.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?;
        match schema.as_deref() {
            Some(STORE_SCHEMA) => Ok(conn),
            other => Err(format!(
                "schema {} ≠ {STORE_SCHEMA}",
                other.unwrap_or("(없음)")
            )),
        }
    });
    match opened {
        Ok(conn) => {
            head.store = "OK".to_owned();
            Some(conn)
        }
        Err(why) => {
            head.store = format!("UNREADABLE: {why}");
            None
        }
    }
}

fn read_adjust(conn: &Connection, review_id: &str) -> Result<Option<StoredAdjust>> {
    let text: Option<Option<String>> = conn
        .query_row(
            "SELECT json_extract(answer_json, '$.adjust_check') FROM reviews WHERE review_id = ?1",
            params![review_id],
            |r| r.get(0),
        )
        .optional()?;
    match text.flatten() {
        Some(text) => StoredAdjust::parse(&text).map(Some),
        None => Ok(None),
    }
}

/// The review's demotion cause (`answer_json.demotion.cause`, `stock-host`
/// `report::select::adjust::Demotion`), when the batch wrote one.
fn read_demotion(conn: &Connection, review_id: &str) -> Result<Option<String>> {
    let cause: Option<Option<String>> = conn
        .query_row(
            "SELECT json_extract(answer_json, '$.demotion.cause') FROM reviews WHERE review_id = ?1",
            params![review_id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(cause.flatten())
}

// ── one observation ─────────────────────────────────────────────────────────

/// One measured row: an observation × horizon × variant.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measured {
    /// The session (`Date32`).
    pub session: i32,
    /// The runner's instrument id.
    pub symbol: String,
    /// The lake lane.
    pub instrument_id: String,
    /// The playbook code.
    pub setup: String,
    /// `FINAL` · `WATCH` · `REJECT`.
    pub grade: String,
    /// The rank among the final candidates.
    pub rank: Option<u32>,
    /// `HIGH` · `MEDIUM` · `LOW`.
    pub confidence: String,
    /// The review.
    pub review_id: String,
    /// When it was decided (UTC ns).
    pub decided_at_ns: i64,
    /// Sessions in the window.
    pub horizon: u32,
    /// [`VARIANT_OPEN`] · [`VARIANT_BEFORE`] · [`VARIANT_AFTER`].
    pub variant: String,
    /// [`COMPLETE`] or why not (module doc).
    pub status: String,
    /// The window's last session.
    pub end_session: Option<i32>,
    /// `open[S]`.
    pub open_price: Option<f64>,
    /// `close[S+h−1]`.
    pub end_close: Option<f64>,
    /// `OPEN`: the return, %.
    pub ret_pct: Option<f64>,
    /// `OPEN`: the benchmark's, %.
    pub bench_ret_pct: Option<f64>,
    /// `OPEN`: `ret − bench`, %.
    pub excess_pct: Option<f64>,
    /// `OPEN`: the benchmark window's status.
    pub bench_status: Option<String>,
    /// `OPEN`: best high over the window from the open, %.
    pub mfe_pct: Option<f64>,
    /// `OPEN`: worst low over the window from the open, %.
    pub mae_pct: Option<f64>,
    /// `OPEN`: the round trip on `R`'s bar, %.
    pub cost_pct: Option<f64>,
    /// Scenario: `E`.
    pub entry: Option<f64>,
    /// Scenario: `H`.
    pub stop: Option<f64>,
    /// Scenario: `T1`.
    pub target: Option<f64>,
    /// Scenario: `FILLED_AT_OPEN` · `FILLED_AT_ENTRY` · `NOT_FILLED` · `GAP_THROUGH_STOP` · `GAP_THROUGH_TARGET`.
    pub fill: Option<String>,
    /// Scenario: the fill's session.
    pub fill_session: Option<i32>,
    /// Scenario: the fill price.
    pub fill_price: Option<f64>,
    /// Scenario: `STOP` · `TARGET` · `AMBIGUOUS` · `OPEN` (filled only).
    pub exit: Option<String>,
    /// Scenario: the exit's session (`OPEN`: none).
    pub exit_session: Option<i32>,
    /// Scenario: the exit price (`OPEN`: the last close).
    pub exit_price: Option<f64>,
    /// Scenario: `(exit − fill) ÷ (E − H)`.
    pub exit_r: Option<f64>,
    /// Scenario: best after the fill, R.
    pub mfe_r: Option<f64>,
    /// Scenario: worst after the fill, R.
    pub mae_r: Option<f64>,
}

impl Measured {
    fn of(v: &Verdict, horizon: u32, variant: &str, status: &str) -> Measured {
        Measured {
            session: v.session,
            symbol: v.symbol.clone(),
            instrument_id: v.instrument_id.clone(),
            setup: v.setup.clone(),
            grade: v.grade.clone(),
            rank: v.rank,
            confidence: v.confidence.clone(),
            review_id: v.review_id.clone(),
            decided_at_ns: v.decided_at_ns,
            horizon,
            variant: variant.to_owned(),
            status: status.to_owned(),
            ..Measured::default()
        }
    }

    /// Whether this row is measured.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.status == COMPLETE
    }
}

/// What a window of the tape holds for one instrument.
enum Window<'a> {
    /// `R`'s bar and the `h` window bars, with each window session's open instant.
    Bars(&'a DayBar, Vec<(i32, i64, &'a DayBar)>),
    /// Why not.
    Not(&'static str),
}

fn window<'a>(tape: &'a Tape, id: &str, start: usize, h: usize, kr: bool) -> Window<'a> {
    // A month left off the tape between `R` and the window's end: its sessions are not on the
    // tape, so the window would run over them — its bars are missing, not measured (P1-9).
    if let (Some(from), Some(to)) = (
        start.checked_sub(1).and_then(|i| tape.sessions.get(i)),
        tape.sessions.get(start + h - 1),
    ) && tape.spans_short_month(from.day, to.day)
    {
        return Window::Not(BAR_MISSING);
    }
    let Some(lane) = tape.bars.get(id) else {
        return Window::Not(BAR_MISSING);
    };
    let Some(reference) = start
        .checked_sub(1)
        .and_then(|i| tape.sessions.get(i))
        .and_then(|s| lane.get(&s.day))
    else {
        return Window::Not(BAR_MISSING);
    };
    let mut bars = Vec::with_capacity(h);
    let mut prev = reference.close;
    for session in &tape.sessions[start..start + h] {
        let Some(bar) = lane.get(&session.day) else {
            return Window::Not(BAR_MISSING);
        };
        if !(bar.open > 0.0 && bar.high >= bar.low && bar.low > 0.0)
            || is_series_break(kr, session.open_ns, prev, bar.high, false)
            || is_series_break(kr, session.open_ns, prev, bar.low, false)
        {
            return Window::Not(PRICE_BREAK);
        }
        prev = bar.close;
        bars.push((session.day, session.open_ns, bar));
    }
    Window::Bars(reference, bars)
}

/// The rows of one verdict (module doc): every horizon × the variants that apply.
///
/// # Errors
///
/// The cost kernel's refusals.
pub fn measure(v: &Verdict, tape: &Tape, market: &str, cost: &CostBasis) -> Result<Vec<Measured>> {
    let kr = market == "KR";
    let after = v
        .adjust
        .as_ref()
        .filter(|a| a.counterfactual())
        .map(StoredAdjust::after_on_scenario_exit);
    let variants: Vec<(&str, Option<&Coordinates>)> = {
        let mut list = vec![
            (VARIANT_OPEN, None),
            (VARIANT_BEFORE, v.adjust.as_ref().map(|a| &a.before)),
        ];
        if let Some(after) = &after {
            list.push((VARIANT_AFTER, Some(after)));
        }
        list
    };
    let start = tape.sessions.iter().position(|s| s.day == v.session);
    let mut out = Vec::new();
    for h in HORIZONS {
        let n = h as usize;
        let whole = |status: &str, out: &mut Vec<Measured>| {
            for (variant, _) in &variants {
                out.push(Measured::of(v, h, variant, status));
            }
        };
        let Some(start) = start else {
            // The session's own month left off the tape: its bars are missing (P1-9).
            let status = if tape.spans_short_month(v.session, v.session) {
                BAR_MISSING
            } else if tape.last_day().is_some_and(|last| last > v.session) {
                NO_SESSION
            } else {
                PENDING
            };
            whole(status, &mut out);
            continue;
        };
        if start + n > tape.sessions.len() {
            whole(PENDING, &mut out);
            continue;
        }
        let end = tape.sessions[start + n - 1].day;
        let (reference, bars) = match window(tape, &v.instrument_id, start, n, kr) {
            Window::Bars(reference, bars) => (reference, bars),
            Window::Not(status) => {
                for (variant, _) in &variants {
                    let mut row = Measured::of(v, h, variant, status);
                    row.end_session = Some(end);
                    out.push(row);
                }
                continue;
            }
        };
        for (variant, coordinates) in &variants {
            let mut row = Measured::of(v, h, variant, COMPLETE);
            row.end_session = Some(end);
            row.open_price = Some(bars[0].2.open);
            row.end_close = Some(bars[n - 1].2.close);
            if *variant == VARIANT_OPEN {
                open_variant(&mut row, tape, &bars, reference, market, cost, start, n, kr)?;
            } else {
                match coordinates {
                    None => row.status = NO_REVIEW.to_owned(),
                    Some(c) => scenario_variant(&mut row, c, reference, &bars),
                }
            }
            out.push(row);
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn open_variant(
    row: &mut Measured,
    tape: &Tape,
    bars: &[(i32, i64, &DayBar)],
    reference: &DayBar,
    market: &str,
    cost: &CostBasis,
    start: usize,
    n: usize,
    kr: bool,
) -> Result<()> {
    let p0 = bars[0].2.open;
    let pct = |price: f64| (price / p0 - 1.0) * 100.0;
    let ret = pct(bars[n - 1].2.close);
    let high = bars.iter().map(|b| b.2.high).fold(f64::MIN, f64::max);
    let low = bars.iter().map(|b| b.2.low).fold(f64::MAX, f64::min);
    row.ret_pct = Some(ret);
    row.mfe_pct = Some(pct(high));
    row.mae_pct = Some(pct(low));
    row.cost_pct = Some(cost.round_trip_pct(reference)?);
    match window(tape, benchmark_of(market), start, n, kr) {
        Window::Bars(_, bench) => {
            let b0 = bench[0].2.open;
            let bench_ret = (bench[n - 1].2.close / b0 - 1.0) * 100.0;
            row.bench_ret_pct = Some(bench_ret);
            row.excess_pct = Some(ret - bench_ret);
            row.bench_status = Some(COMPLETE.to_owned());
        }
        Window::Not(status) => row.bench_status = Some(status.to_owned()),
    }
    Ok(())
}

fn scenario_variant(
    row: &mut Measured,
    c: &Coordinates,
    reference: &DayBar,
    bars: &[(i32, i64, &DayBar)],
) {
    let target = c.targets.first().copied();
    let usable = |x: Option<f64>| x.filter(|v| v.is_finite() && *v > 0.0);
    let (Some(entry), Some(stop)) = (usable(c.entry), usable(c.stop)) else {
        row.status = NO_SCENARIO.to_owned();
        return;
    };
    if stop >= entry || target.is_some_and(|t| !(t.is_finite() && t > entry)) {
        row.status = NO_SCENARIO.to_owned();
        return;
    }
    row.entry = Some(entry);
    row.stop = Some(stop);
    row.target = target;
    let daily: Vec<(i32, DayBar)> = bars.iter().map(|(d, _, b)| (*d, **b)).collect();
    let played = play(entry, stop, target, reference.close, &daily);
    row.fill = Some(played.fill.to_owned());
    row.fill_session = played.fill_session;
    row.fill_price = played.fill_price;
    row.exit = played.exit.map(str::to_owned);
    row.exit_session = played.exit_session;
    row.exit_price = played.exit_price;
    row.exit_r = played.exit_r;
    row.mfe_r = played.mfe_r;
    row.mae_r = played.mae_r;
}

/// The outcome of a scenario on a window ([`play`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Played {
    /// `FILLED_AT_OPEN` · `FILLED_AT_ENTRY` · `NOT_FILLED` · `GAP_THROUGH_STOP` · `GAP_THROUGH_TARGET`.
    pub fill: &'static str,
    /// The fill's session.
    pub fill_session: Option<i32>,
    /// The fill price.
    pub fill_price: Option<f64>,
    /// `STOP` · `TARGET` · `AMBIGUOUS` · `OPEN` (filled only).
    pub exit: Option<&'static str>,
    /// The exit's session (`OPEN`: none).
    pub exit_session: Option<i32>,
    /// The exit price (`OPEN`: the last close).
    pub exit_price: Option<f64>,
    /// `(exit − fill) ÷ (E − H)`.
    pub exit_r: Option<f64>,
    /// Best after the fill, R.
    pub mfe_r: Option<f64>,
    /// Worst after the fill, R.
    pub mae_r: Option<f64>,
}

impl Played {
    fn unfilled(fill: &'static str) -> Played {
        Played {
            fill,
            fill_session: None,
            fill_price: None,
            exit: None,
            exit_session: None,
            exit_price: None,
            exit_r: None,
            mfe_r: None,
            mae_r: None,
        }
    }

    /// Whether the entry filled.
    #[must_use]
    pub fn filled(&self) -> bool {
        self.fill_price.is_some()
    }
}

/// `E` · `H` · `T1` played on `bars` (each `(session, bar)`, oldest first) after a reference close
/// `reference_close` (module doc, "The scenario play"). `stop < entry < target` is the caller's.
#[must_use]
pub fn play(
    entry: f64,
    stop: f64,
    target: Option<f64>,
    reference_close: f64,
    bars: &[(i32, DayBar)],
) -> Played {
    let pullback = entry <= reference_close;
    let unit = entry - stop;
    // The fill.
    let mut filled: Option<(usize, f64, bool)> = None;
    for (k, (_, bar)) in bars.iter().enumerate() {
        if pullback {
            if bar.open <= entry {
                if bar.open <= stop {
                    return Played::unfilled("GAP_THROUGH_STOP");
                }
                filled = Some((k, bar.open, true));
            } else if bar.low <= entry {
                filled = Some((k, entry, false));
            }
        } else if bar.open >= entry {
            if target.is_some_and(|t| bar.open >= t) {
                return Played::unfilled("GAP_THROUGH_TARGET");
            }
            filled = Some((k, bar.open, true));
        } else if bar.high >= entry {
            filled = Some((k, entry, false));
        }
        if filled.is_some() {
            break;
        }
    }
    let Some((k, fill, at_open)) = filled else {
        return Played::unfilled("NOT_FILLED");
    };
    let mut best = fill;
    let mut worst = fill;
    let mut exit: Option<(&'static str, usize, f64)> = None;
    for (j, (_, bar)) in bars.iter().enumerate().skip(k) {
        let stop_hit = bar.low <= stop;
        let target_hit = target.is_some_and(|t| bar.high >= t);
        if j == k {
            // The fill bar: its order against the fill is known only from the open on.
            let target_counts = target_hit && (at_open || !pullback);
            let found = match (stop_hit, target_counts, target_hit) {
                (true, _, true) => Some(("AMBIGUOUS", stop)),
                (true, _, false) => Some(("STOP", stop)),
                (false, true, _) => target.map(|t| ("TARGET", t)),
                _ => None,
            };
            if let Some((code, price)) = found {
                exit = Some((code, j, price));
                best = best.max(price);
                worst = worst.min(price);
                break;
            }
            if at_open {
                best = best.max(bar.high);
                worst = worst.min(bar.low);
            } else {
                best = best.max(bar.close);
                worst = worst.min(bar.low);
            }
            continue;
        }
        let found = if bar.open <= stop {
            Some(("STOP", bar.open))
        } else if let Some(t) = target.filter(|t| bar.open >= *t) {
            Some(("TARGET", t.max(bar.open)))
        } else {
            match (stop_hit, target_hit) {
                (true, true) => Some(("AMBIGUOUS", stop)),
                (true, false) => Some(("STOP", stop)),
                (false, true) => target.map(|t| ("TARGET", t)),
                (false, false) => None,
            }
        };
        if let Some((code, price)) = found {
            exit = Some((code, j, price));
            best = best.max(price);
            worst = worst.min(price);
            break;
        }
        best = best.max(bar.high);
        worst = worst.min(bar.low);
    }
    let r = |price: f64| (price - fill) / unit;
    let (code, session, price) = match exit {
        Some((code, j, price)) => (code, Some(bars[j].0), price),
        None => ("OPEN", None, bars[bars.len() - 1].1.close),
    };
    Played {
        fill: if at_open {
            "FILLED_AT_OPEN"
        } else {
            "FILLED_AT_ENTRY"
        },
        fill_session: Some(bars[k].0),
        fill_price: Some(fill),
        exit: Some(code),
        exit_session: session,
        exit_price: Some(price),
        exit_r: Some(r(price)),
        mfe_r: Some(r(best)),
        mae_r: Some(r(worst)),
    }
}

// ── a run ────────────────────────────────────────────────────────────────────

/// One market's run.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeasureRun {
    /// What was read and left out.
    pub head: Head,
    /// The rows.
    pub rows: Vec<Measured>,
}

/// Measures every verdict of `market` (module doc): the files and the store below `state`, the bars
/// of the canonical lake `canonical` knowable at `as_of_ns`.
///
/// # Errors
///
/// A directory or a lake read that fails, or the cost kernel's refusals.
pub fn run(state: &Path, canonical: &Path, market: &str, as_of_ns: i64) -> Result<MeasureRun> {
    let cost = CostBasis::of(market)?;
    let mut head = Head {
        rule: AI_MEASURE_RULE.to_owned(),
        market: market.to_owned(),
        benchmark: benchmark_of(market).to_owned(),
        cost_basis: cost.describe(),
        ..Head::default()
    };
    let verdicts = collect(state, market, &mut head)?;
    let Some(first) = verdicts.iter().map(|v| v.session).min() else {
        return Ok(MeasureRun {
            head,
            rows: Vec::new(),
        });
    };
    let mut instruments: BTreeSet<String> =
        verdicts.iter().map(|v| v.instrument_id.clone()).collect();
    instruments.insert(benchmark_of(market).to_owned());
    // The reference session before the first one is in the month before at the latest.
    let tape = load_tape_with(
        canonical,
        market,
        first,
        &instruments,
        as_of_ns,
        MonthFailure::Report,
    )?;
    head.last_session = tape.last_day().map(date_label);
    head.d1_months_short.clone_from(&tape.d1_months_short);
    let mut rows = Vec::new();
    for v in &verdicts {
        rows.extend(measure(v, &tape, market, &cost)?);
    }
    Ok(MeasureRun { head, rows })
}

// ── the summary ──────────────────────────────────────────────────────────────

/// A sample's state for the desk.
fn sample_of(n: usize, sessions: usize) -> &'static str {
    if n == 0 {
        "NONE"
    } else if n < SMALL_SAMPLE_N || sessions < SMALL_SAMPLE_SESSIONS {
        "SMALL"
    } else {
        "OK"
    }
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let mid = sorted.len() / 2;
    Some(if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    })
}

/// The scenario's statistics over a set of `COMPLETE` scenario rows.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ScenarioStats {
    /// Rows measured.
    pub n: usize,
    /// Entries that filled.
    pub filled: usize,
    /// `filled ÷ n`.
    pub fill_rate: Option<f64>,
    /// `STOP` + `AMBIGUOUS`.
    pub stops: usize,
    /// Of those, `AMBIGUOUS`.
    pub ambiguous: usize,
    /// `TARGET`.
    pub targets: usize,
    /// Still open at the window's end.
    pub open: usize,
    /// `stops ÷ filled`.
    pub stop_rate: Option<f64>,
    /// `targets ÷ filled`.
    pub target_rate: Option<f64>,
    /// Mean `exit_r` of the filled.
    pub exit_r_mean: Option<f64>,
    /// Mean `mfe_r` of the filled.
    pub mfe_r_mean: Option<f64>,
    /// Mean `mae_r` of the filled.
    pub mae_r_mean: Option<f64>,
}

impl ScenarioStats {
    fn of<'a>(rows: impl Iterator<Item = &'a Measured>) -> ScenarioStats {
        let mut s = ScenarioStats::default();
        let (mut exit, mut mfe, mut mae) = (Vec::new(), Vec::new(), Vec::new());
        for row in rows {
            s.n += 1;
            if row.fill_price.is_none() {
                continue;
            }
            s.filled += 1;
            match row.exit.as_deref() {
                Some("STOP") => s.stops += 1,
                Some("AMBIGUOUS") => {
                    s.stops += 1;
                    s.ambiguous += 1;
                }
                Some("TARGET") => s.targets += 1,
                _ => s.open += 1,
            }
            exit.extend(row.exit_r);
            mfe.extend(row.mfe_r);
            mae.extend(row.mae_r);
        }
        let rate = |k: usize, of: usize| (of > 0).then(|| k as f64 / of as f64);
        s.fill_rate = rate(s.filled, s.n);
        s.stop_rate = rate(s.stops, s.filled);
        s.target_rate = rate(s.targets, s.filled);
        s.exit_r_mean = mean(&exit);
        s.mfe_r_mean = mean(&mfe);
        s.mae_r_mean = mean(&mae);
        s
    }
}

/// One group at one horizon.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct GroupCell {
    /// `FINAL` · `WATCH` · `REJECT`.
    pub group: String,
    /// Observations measured (`OPEN` rows `COMPLETE`).
    pub n: usize,
    /// Distinct sessions among them.
    pub sessions: usize,
    /// Distinct instruments among them.
    pub symbols: usize,
    /// `NONE` · `SMALL` · `OK` ([`SMALL_SAMPLE_N`], [`SMALL_SAMPLE_SESSIONS`]).
    pub sample: String,
    /// Observations not measured, by status (`PENDING` included).
    pub not_measured: BTreeMap<String, usize>,
    /// Of the measured, those with a benchmark window.
    pub excess_n: usize,
    /// Mean excess return, % (before costs).
    pub excess_mean: Option<f64>,
    /// Median excess return, %.
    pub excess_median: Option<f64>,
    /// Mean return, %.
    pub ret_mean: Option<f64>,
    /// Mean benchmark return over the same windows, %.
    pub bench_mean: Option<f64>,
    /// Mean round trip, %.
    pub cost_mean: Option<f64>,
    /// Mean MFE from the open, %.
    pub mfe_pct_mean: Option<f64>,
    /// Mean MAE from the open, %.
    pub mae_pct_mean: Option<f64>,
    /// The scenario's own coordinates played.
    pub scenario: ScenarioStats,
    /// Scenario rows not measured, by status.
    pub scenario_not_measured: BTreeMap<String, usize>,
}

/// The counterfactual at one horizon: the same observations with the scenario's own coordinates and
/// with the AI's checked picks.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Counterfactual {
    /// Observations with both variants `COMPLETE`.
    pub n: usize,
    /// Distinct sessions among them.
    pub sessions: usize,
    /// `NONE` · `SMALL` · `OK`.
    pub sample: String,
    /// The scenario's own.
    pub before: ScenarioStats,
    /// The AI's picks.
    pub after: ScenarioStats,
    /// Of those, the groups (`FINAL` …) → n.
    pub groups: BTreeMap<String, usize>,
}

/// One horizon.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HorizonSummary {
    /// Sessions in the window.
    pub horizon: u32,
    /// [`GROUPS`] in order.
    pub groups: Vec<GroupCell>,
    /// `FINAL`'s mean excess − that of `WATCH` and `REJECT` together, %p (both measured).
    pub final_minus_rest: Option<f64>,
    /// The AI's picks against the scenario's own.
    pub counterfactual: Counterfactual,
}

/// The measurement summarised for the desk ([`summarize`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Summary {
    /// [`AI_MEASURE_RULE`].
    pub rule: String,
    /// [`SMALL_SAMPLE_N`].
    pub small_sample_n: usize,
    /// [`SMALL_SAMPLE_SESSIONS`].
    pub small_sample_sessions: usize,
    /// Per horizon, [`HORIZONS`] in order.
    pub horizons: Vec<HorizonSummary>,
}

/// Summarises `rows` (module doc): per horizon × group, and the counterfactual.
#[must_use]
pub fn summarize(rows: &[Measured]) -> Summary {
    let mut horizons = Vec::new();
    for h in HORIZONS {
        let at: Vec<&Measured> = rows.iter().filter(|r| r.horizon == h).collect();
        let mut groups = Vec::new();
        let mut excess_by_group: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
        for group in GROUPS {
            let open: Vec<&Measured> = at
                .iter()
                .copied()
                .filter(|r| r.grade == group && r.variant == VARIANT_OPEN)
                .collect();
            let measured: Vec<&Measured> = open.iter().copied().filter(|r| r.complete()).collect();
            let mut not_measured: BTreeMap<String, usize> = BTreeMap::new();
            for r in open.iter().filter(|r| !r.complete()) {
                *not_measured.entry(r.status.clone()).or_default() += 1;
            }
            let values = |f: fn(&Measured) -> Option<f64>| -> Vec<f64> {
                measured.iter().filter_map(|r| f(r)).collect()
            };
            let excess = values(|r| r.excess_pct);
            excess_by_group.insert(group, excess.clone());
            let sessions = measured
                .iter()
                .map(|r| r.session)
                .collect::<HashSet<_>>()
                .len();
            let symbols = measured
                .iter()
                .map(|r| r.instrument_id.as_str())
                .collect::<HashSet<_>>()
                .len();
            let before: Vec<&Measured> = at
                .iter()
                .copied()
                .filter(|r| r.grade == group && r.variant == VARIANT_BEFORE)
                .collect();
            let mut scenario_not_measured: BTreeMap<String, usize> = BTreeMap::new();
            for r in before.iter().filter(|r| !r.complete()) {
                *scenario_not_measured.entry(r.status.clone()).or_default() += 1;
            }
            groups.push(GroupCell {
                group: group.to_owned(),
                n: measured.len(),
                sessions,
                symbols,
                sample: sample_of(measured.len(), sessions).to_owned(),
                not_measured,
                excess_n: excess.len(),
                excess_mean: mean(&excess),
                excess_median: median(&excess),
                ret_mean: mean(&values(|r| r.ret_pct)),
                bench_mean: mean(&values(|r| r.bench_ret_pct)),
                cost_mean: mean(&values(|r| r.cost_pct)),
                mfe_pct_mean: mean(&values(|r| r.mfe_pct)),
                mae_pct_mean: mean(&values(|r| r.mae_pct)),
                scenario: ScenarioStats::of(before.iter().copied().filter(|r| r.complete())),
                scenario_not_measured,
            });
        }
        let rest: Vec<f64> = ["WATCH", "REJECT"]
            .iter()
            .flat_map(|g| excess_by_group.get(g).cloned().unwrap_or_default())
            .collect();
        let final_minus_rest = match (
            mean(excess_by_group.get("FINAL").map_or(&[][..], Vec::as_slice)),
            mean(&rest),
        ) {
            (Some(a), Some(b)) => Some(a - b),
            _ => None,
        };
        // The counterfactual: observations whose before and after rows are both measured.
        let key = |r: &Measured| (r.session, r.symbol.clone(), r.setup.clone());
        let after: BTreeMap<_, &Measured> = at
            .iter()
            .copied()
            .filter(|r| r.variant == VARIANT_AFTER && r.complete())
            .map(|r| (key(r), r))
            .collect();
        let pairs: Vec<(&Measured, &Measured)> = at
            .iter()
            .copied()
            .filter(|r| r.variant == VARIANT_BEFORE && r.complete())
            .filter_map(|b| after.get(&key(b)).map(|a| (b, *a)))
            .collect();
        let mut cf_groups: BTreeMap<String, usize> = BTreeMap::new();
        for (b, _) in &pairs {
            *cf_groups.entry(b.grade.clone()).or_default() += 1;
        }
        let cf_sessions = pairs
            .iter()
            .map(|(b, _)| b.session)
            .collect::<HashSet<_>>()
            .len();
        horizons.push(HorizonSummary {
            horizon: h,
            groups,
            final_minus_rest,
            counterfactual: Counterfactual {
                n: pairs.len(),
                sessions: cf_sessions,
                sample: sample_of(pairs.len(), cf_sessions).to_owned(),
                before: ScenarioStats::of(pairs.iter().map(|(b, _)| *b)),
                after: ScenarioStats::of(pairs.iter().map(|(_, a)| *a)),
                groups: cf_groups,
            },
        });
    }
    Summary {
        rule: AI_MEASURE_RULE.to_owned(),
        small_sample_n: SMALL_SAMPLE_N,
        small_sample_sessions: SMALL_SAMPLE_SESSIONS,
        horizons,
    }
}

// ── the lake ─────────────────────────────────────────────────────────────────

fn partition(market: &str) -> String {
    format!("market={market}")
}

fn str_cell(text: &str) -> Cell {
    Cell::Str(text.to_owned())
}

/// The run as one batch of `ai_selection_outcome.v1`.
///
/// # Errors
///
/// A row the contract refuses.
pub fn batch(run: &MeasureRun, computed_at_ns: i64) -> Result<RecordBatch> {
    let table = Table::new(ai_selection_outcome_schema_v1());
    let market = run.head.market.as_str();
    let mut rows = Vec::with_capacity(run.rows.len() + 1);
    let mut head = table.row();
    let head_json =
        serde_json::to_string(&run.head).map_err(|e| invalid(format!("head json: {e}")))?;
    for (name, cell) in [
        ("row_key", str_cell("HEAD")),
        ("layer", str_cell("HEAD")),
        ("market", str_cell(market)),
        ("head_json", Cell::Str(head_json)),
        ("measure_rule", str_cell(AI_MEASURE_RULE)),
        ("computed_at_ns", Cell::I64(computed_at_ns)),
    ] {
        table.set(&mut head, name, cell)?;
    }
    rows.push(head);
    for m in &run.rows {
        let mut row = table.row();
        let key = format!(
            "{}|{}|{}|{}|{}",
            date_label(m.session),
            m.symbol,
            m.setup,
            m.horizon,
            m.variant
        );
        let cells = [
            ("row_key", Cell::Str(key)),
            ("layer", str_cell("OBS")),
            ("market", str_cell(market)),
            ("session", Cell::Date(m.session)),
            ("symbol", str_cell(&m.symbol)),
            ("instrument_id", str_cell(&m.instrument_id)),
            ("setup", str_cell(&m.setup)),
            ("grade", str_cell(&m.grade)),
            (
                "rank",
                Cell::opt_i32(m.rank.and_then(|r| i32::try_from(r).ok())),
            ),
            ("confidence", str_cell(&m.confidence)),
            ("review_id", str_cell(&m.review_id)),
            ("decided_at_ns", Cell::I64(m.decided_at_ns)),
            (
                "horizon",
                Cell::I32(i32::try_from(m.horizon).unwrap_or(i32::MAX)),
            ),
            ("variant", str_cell(&m.variant)),
            ("status", str_cell(&m.status)),
            ("end_session", Cell::opt_date(m.end_session)),
            ("open_price", Cell::opt_f64(m.open_price)),
            ("end_close", Cell::opt_f64(m.end_close)),
            ("ret_pct", Cell::opt_f64(m.ret_pct)),
            ("bench_ret_pct", Cell::opt_f64(m.bench_ret_pct)),
            ("excess_pct", Cell::opt_f64(m.excess_pct)),
            ("bench_status", Cell::opt_str(m.bench_status.clone())),
            ("mfe_pct", Cell::opt_f64(m.mfe_pct)),
            ("mae_pct", Cell::opt_f64(m.mae_pct)),
            ("cost_pct", Cell::opt_f64(m.cost_pct)),
            ("entry", Cell::opt_f64(m.entry)),
            ("stop", Cell::opt_f64(m.stop)),
            ("target", Cell::opt_f64(m.target)),
            ("fill", Cell::opt_str(m.fill.clone())),
            ("fill_session", Cell::opt_date(m.fill_session)),
            ("fill_price", Cell::opt_f64(m.fill_price)),
            ("exit", Cell::opt_str(m.exit.clone())),
            ("exit_session", Cell::opt_date(m.exit_session)),
            ("exit_price", Cell::opt_f64(m.exit_price)),
            ("exit_r", Cell::opt_f64(m.exit_r)),
            ("mfe_r", Cell::opt_f64(m.mfe_r)),
            ("mae_r", Cell::opt_f64(m.mae_r)),
            ("measure_rule", str_cell(AI_MEASURE_RULE)),
            ("computed_at_ns", Cell::I64(computed_at_ns)),
        ];
        for (name, cell) in cells {
            table.set(&mut row, name, cell)?;
        }
        rows.push(row);
    }
    table.batch(&rows)
}

/// Commits `run` to `market=<M>` of the analysis lake `lake`, replacing the partition (an unchanged
/// run writes no generation).
///
/// # Errors
///
/// The lake's refusals.
pub fn commit(lake: &Path, run: &MeasureRun, computed_at_ns: i64) -> Result<CommitReport> {
    commit_one(
        lake,
        AI_SELECTION_OUTCOME_DATASET,
        AI_SELECTION_OUTCOME_V1,
        &partition(&run.head.market),
        batch(run, computed_at_ns)?,
        &["row_key"],
        &[format!("rule:{AI_MEASURE_RULE}")],
    )
}

/// The committed run of one market as the desk reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredRun {
    /// The partition's generation.
    pub generation: u64,
    /// When it was computed (UTC ns).
    pub computed_at_ns: i64,
    /// The run's rule.
    pub rule: String,
    /// What it read and left out.
    pub head: Head,
    /// Its rows.
    pub rows: Vec<Measured>,
}

/// The current generation of `market`'s partition (`None` = never committed).
///
/// # Errors
///
/// A lake read that fails.
pub fn current_generation(lake: &Path, market: &str) -> Result<Option<u64>> {
    let dir = layout::partition_dir(lake, AI_SELECTION_OUTCOME_DATASET, &partition(market))?;
    Ok(layout::read_current(&dir)?)
}

/// Reads the committed run of `market` under the analysis lake `lake` (`None` when never
/// committed).
///
/// # Errors
///
/// A lake read that fails, or a partition without its head row.
pub fn read_run(lake: &Path, market: &str) -> Result<Option<StoredRun>> {
    let Some((generation, batches)) =
        read_committed(lake, AI_SELECTION_OUTCOME_DATASET, &partition(market))?
    else {
        return Ok(None);
    };
    let mut head: Option<(Head, i64, String)> = None;
    let mut rows = Vec::new();
    for batch in &batches {
        let s = |name: &str| column::<StringArray>(batch, name);
        let f = |name: &str| column::<Float64Array>(batch, name);
        let d = |name: &str| column::<Date32Array>(batch, name);
        let (layer, rule, head_json) = (s("layer")?, s("measure_rule")?, s("head_json")?);
        let computed = column::<Int64Array>(batch, "computed_at_ns")?;
        let (symbol, instrument, setup, grade) =
            (s("symbol")?, s("instrument_id")?, s("setup")?, s("grade")?);
        let (confidence, review, variant, status, bench_status, fill, exit) = (
            s("confidence")?,
            s("review_id")?,
            s("variant")?,
            s("status")?,
            s("bench_status")?,
            s("fill")?,
            s("exit")?,
        );
        let (session, end_session, fill_session, exit_session) = (
            d("session")?,
            d("end_session")?,
            d("fill_session")?,
            d("exit_session")?,
        );
        let rank = column::<Int32Array>(batch, "rank")?;
        let horizon = column::<Int32Array>(batch, "horizon")?;
        let decided = column::<Int64Array>(batch, "decided_at_ns")?;
        let floats = [
            "open_price",
            "end_close",
            "ret_pct",
            "bench_ret_pct",
            "excess_pct",
            "mfe_pct",
            "mae_pct",
            "cost_pct",
            "entry",
            "stop",
            "target",
            "fill_price",
            "exit_price",
            "exit_r",
            "mfe_r",
            "mae_r",
        ]
        .map(f);
        let mut fl: Vec<&Float64Array> = Vec::with_capacity(floats.len());
        for array in floats {
            fl.push(array?);
        }
        let text = |a: &StringArray, i: usize| opt_str(a, i).unwrap_or_default().to_owned();
        let owned = |a: &StringArray, i: usize| opt_str(a, i).map(str::to_owned);
        for i in 0..batch.num_rows() {
            if layer.value(i) == "HEAD" {
                let doc = opt_str(head_json, i)
                    .ok_or_else(|| invalid("ai_selection_outcome: HEAD without head_json"))?;
                let parsed: Head = serde_json::from_str(doc)
                    .map_err(|e| invalid(format!("ai_selection_outcome head_json: {e}")))?;
                head = Some((parsed, computed.value(i), rule.value(i).to_owned()));
                continue;
            }
            rows.push(Measured {
                session: opt_date(session, i).unwrap_or_default(),
                symbol: text(symbol, i),
                instrument_id: text(instrument, i),
                setup: text(setup, i),
                grade: text(grade, i),
                rank: opt_i32(rank, i).and_then(|r| u32::try_from(r).ok()),
                confidence: text(confidence, i),
                review_id: text(review, i),
                decided_at_ns: opt_i64(decided, i).unwrap_or_default(),
                horizon: opt_i32(horizon, i)
                    .and_then(|h| u32::try_from(h).ok())
                    .unwrap_or_default(),
                variant: text(variant, i),
                status: text(status, i),
                end_session: opt_date(end_session, i),
                open_price: opt_f64(fl[0], i),
                end_close: opt_f64(fl[1], i),
                ret_pct: opt_f64(fl[2], i),
                bench_ret_pct: opt_f64(fl[3], i),
                excess_pct: opt_f64(fl[4], i),
                bench_status: owned(bench_status, i),
                mfe_pct: opt_f64(fl[5], i),
                mae_pct: opt_f64(fl[6], i),
                cost_pct: opt_f64(fl[7], i),
                entry: opt_f64(fl[8], i),
                stop: opt_f64(fl[9], i),
                target: opt_f64(fl[10], i),
                fill: owned(fill, i),
                fill_session: opt_date(fill_session, i),
                fill_price: opt_f64(fl[11], i),
                exit: owned(exit, i),
                exit_session: opt_date(exit_session, i),
                exit_price: opt_f64(fl[12], i),
                exit_r: opt_f64(fl[13], i),
                mfe_r: opt_f64(fl[14], i),
                mae_r: opt_f64(fl[15], i),
            });
        }
    }
    let (head, computed_at_ns, rule) =
        head.ok_or_else(|| invalid("ai_selection_outcome: no HEAD row"))?;
    rows.sort_by(|a, b| {
        (a.session, &a.symbol, &a.setup, a.horizon, &a.variant)
            .cmp(&(b.session, &b.symbol, &b.setup, b.horizon, &b.variant))
    });
    Ok(Some(StoredRun {
        generation,
        computed_at_ns,
        rule,
        head,
        rows,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tag_edge::Session;
    use stock_strategy::playbook::ai_selection::{
        AiConfidence, AiFinalGrade, AiMissingCause, AiMissingRow, AiRunStatus, AiSelectionRow,
        SCHEMA,
    };

    fn bar(open: f64, high: f64, low: f64, close: f64) -> DayBar {
        DayBar {
            open,
            high,
            low,
            close,
            volume: 1_000_000.0,
            turnover: Some(50_000_000_000.0),
            close_raw: close as i64,
            scale: 0,
        }
    }

    fn day(n: u32) -> i32 {
        date32(NaiveDate::from_ymd_opt(2026, 11, n).expect("day"))
    }

    /// Sessions 2–6 and 9–13 November and their opens (09:00 KST).
    fn sessions() -> Vec<Session> {
        [2, 3, 4, 5, 6, 9, 10, 11, 12, 13]
            .into_iter()
            .map(|n| Session {
                day: day(n),
                open_ns: regular_open_ns("KR", day(n)).expect("open"),
            })
            .collect()
    }

    fn verdict(grade: &str, adjust: Option<StoredAdjust>) -> Verdict {
        Verdict {
            session: day(3),
            symbol: "KRX:005930".into(),
            instrument_id: "005930".into(),
            setup: "PB_PULL".into(),
            grade: grade.into(),
            rank: (grade == "FINAL").then_some(1),
            confidence: "HIGH".into(),
            review_id: "r1".into(),
            decided_at_ns: 1,
            adjust,
            earnings_view: None,
        }
    }

    fn coords(entry: f64, stop: f64, target: Option<f64>) -> Coordinates {
        Coordinates {
            entry: Some(entry),
            invalidation: None,
            stop: Some(stop),
            targets: target.into_iter().collect(),
        }
    }

    #[test]
    fn the_open_variant_is_open_to_close_against_the_benchmark() {
        let s = sessions();
        let mut tape = Tape {
            sessions: s.clone(),
            ..Tape::default()
        };
        // 005930: reference 2 Nov close 100; window from 3 Nov.
        let stock = [
            bar(100.0, 101.0, 99.0, 100.0),
            bar(102.0, 106.0, 101.0, 105.0),
            bar(105.0, 110.0, 103.0, 108.0),
            bar(108.0, 109.0, 96.0, 99.0),
            bar(99.0, 104.0, 98.0, 103.0),
            bar(103.0, 105.0, 102.0, 104.0),
            bar(104.0, 106.0, 103.0, 105.0),
        ];
        let bench = [
            bar(2_000.0, 2_010.0, 1_990.0, 2_000.0),
            bar(2_000.0, 2_030.0, 1_990.0, 2_020.0),
            bar(2_020.0, 2_050.0, 2_010.0, 2_040.0),
            bar(2_040.0, 2_045.0, 2_000.0, 2_010.0),
            bar(2_010.0, 2_050.0, 2_000.0, 2_040.0),
            bar(2_040.0, 2_060.0, 2_030.0, 2_050.0),
            bar(2_050.0, 2_070.0, 2_040.0, 2_060.0),
        ];
        tape.bars.insert(
            "005930".into(),
            s.iter().zip(stock).map(|(s, b)| (s.day, b)).collect(),
        );
        tape.bars.insert(
            "KOSPI".into(),
            s.iter().zip(bench).map(|(s, b)| (s.day, b)).collect(),
        );
        let cost = CostBasis::of("KR").expect("cost");
        let rows = measure(&verdict("FINAL", None), &tape, "KR", &cost).expect("measure");
        let open3 = rows
            .iter()
            .find(|r| r.horizon == 3 && r.variant == VARIANT_OPEN)
            .expect("open 3");
        assert_eq!(open3.status, COMPLETE);
        assert_eq!(open3.end_session, Some(day(5)));
        // ret = 99 / 102 − 1; bench = 2010 / 2000 − 1.
        let ret = (99.0 / 102.0 - 1.0) * 100.0;
        let bench = (2_010.0 / 2_000.0 - 1.0) * 100.0;
        assert!((open3.ret_pct.expect("ret") - ret).abs() < 1e-9);
        assert!((open3.excess_pct.expect("excess") - (ret - bench)).abs() < 1e-9);
        assert!((open3.mfe_pct.expect("mfe") - (110.0 / 102.0 - 1.0) * 100.0).abs() < 1e-9);
        assert!((open3.mae_pct.expect("mae") - (96.0 / 102.0 - 1.0) * 100.0).abs() < 1e-9);
        assert!(open3.cost_pct.is_some_and(|c| c > 0.0));
        // No store check: the scenario variant says so, no after variant.
        let before3 = rows
            .iter()
            .find(|r| r.horizon == 3 && r.variant == VARIANT_BEFORE)
            .expect("before 3");
        assert_eq!(before3.status, NO_REVIEW);
        assert!(!rows.iter().any(|r| r.variant == VARIANT_AFTER));
        // 5 sessions reach 9 Nov (known); 10 sessions from 3 Nov reach past the tape → PENDING.
        let open5 = rows
            .iter()
            .find(|r| r.horizon == 5 && r.variant == VARIANT_OPEN)
            .expect("open 5");
        assert_eq!(open5.status, COMPLETE);
        assert_eq!(open5.end_session, Some(day(9)));
        let open10 = rows
            .iter()
            .find(|r| r.horizon == 10 && r.variant == VARIANT_OPEN)
            .expect("open 10");
        assert_eq!(open10.status, PENDING);
        // The benchmark missing a window bar: the return stays, the excess goes.
        tape.bars.get_mut("KOSPI").expect("k").remove(&day(4));
        let rows = measure(&verdict("FINAL", None), &tape, "KR", &cost).expect("measure");
        let open3 = rows
            .iter()
            .find(|r| r.horizon == 3 && r.variant == VARIANT_OPEN)
            .expect("open 3");
        assert_eq!(open3.status, COMPLETE);
        assert!(open3.ret_pct.is_some());
        assert_eq!(open3.excess_pct, None);
        assert_eq!(open3.bench_status.as_deref(), Some(BAR_MISSING));
    }

    #[test]
    fn a_session_off_the_tape_is_pending_or_no_session_and_a_split_is_a_break() {
        let s = sessions();
        let mut tape = Tape {
            sessions: s.clone(),
            ..Tape::default()
        };
        let cost = CostBasis::of("KR").expect("cost");
        // 7 Nov (a Saturday) before the tape's last session: NO_SESSION.
        let mut v = verdict("WATCH", None);
        v.session = date32(NaiveDate::from_ymd_opt(2026, 11, 7).expect("d"));
        let rows = measure(&v, &tape, "KR", &cost).expect("m");
        assert!(rows.iter().all(|r| r.status == NO_SESSION), "{rows:?}");
        // A session after the tape: PENDING.
        v.session = date32(NaiveDate::from_ymd_opt(2026, 11, 16).expect("d"));
        let rows = measure(&v, &tape, "KR", &cost).expect("m");
        assert!(rows.iter().all(|r| r.status == PENDING));
        // A 2:1 split inside the window: PRICE_BREAK.
        let lane: BTreeMap<i32, DayBar> = s
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let p = if i < 3 { 50_000.0 } else { 25_000.0 };
                (s.day, bar(p, p * 1.01, p * 0.99, p))
            })
            .collect();
        tape.bars.insert("005930".into(), lane);
        let rows = measure(&verdict("WATCH", None), &tape, "KR", &cost).expect("m");
        let open3 = rows
            .iter()
            .find(|r| r.horizon == 3 && r.variant == VARIANT_OPEN)
            .expect("o");
        assert_eq!(open3.status, PRICE_BREAK);
    }

    fn daily(bars: &[(f64, f64, f64, f64)]) -> Vec<(i32, DayBar)> {
        bars.iter()
            .enumerate()
            .map(|(i, (o, h, l, c))| (i32::try_from(i).expect("i"), bar(*o, *h, *l, *c)))
            .collect()
    }

    #[test]
    fn the_play_fills_then_takes_the_first_of_stop_and_target() {
        // Pullback E 100 (≤ reference 104), H 95, T1 110.
        // Day 0 never reaches E; day 1 dips to 99 (fill at E), closes 102; day 2 high 111 → TARGET.
        let p = play(
            100.0,
            95.0,
            Some(110.0),
            104.0,
            &daily(&[
                (104.0, 106.0, 101.0, 105.0),
                (104.0, 105.0, 99.0, 102.0),
                (102.0, 111.0, 101.0, 109.0),
            ]),
        );
        assert_eq!(p.fill, "FILLED_AT_ENTRY");
        assert_eq!(p.fill_session, Some(1));
        assert_eq!(p.exit, Some("TARGET"));
        assert_eq!(p.exit_session, Some(2));
        assert!((p.exit_r.expect("r") - 2.0).abs() < 1e-12);
        // Best = the target (the exit bar's exit price only); worst = the fill bar's low 99.
        assert!((p.mfe_r.expect("mfe") - 2.0).abs() < 1e-12);
        assert!((p.mae_r.expect("mae") - (-0.2)).abs() < 1e-12);

        // Stop first: the bar after the fill opens 96 and trades to 94 → STOP at H, −1 R.
        let p = play(
            100.0,
            95.0,
            Some(110.0),
            104.0,
            &daily(&[(101.0, 102.0, 99.5, 100.5), (96.0, 97.0, 94.0, 95.5)]),
        );
        assert_eq!(p.exit, Some("STOP"));
        assert!((p.exit_r.expect("r") + 1.0).abs() < 1e-12);
        // A gap under H after the fill: out at the open, past −1 R.
        let p = play(
            100.0,
            95.0,
            Some(110.0),
            104.0,
            &daily(&[(101.0, 102.0, 99.5, 100.5), (93.0, 94.0, 92.0, 93.5)]),
        );
        assert_eq!(p.exit, Some("STOP"));
        assert!((p.exit_r.expect("r") + 1.4).abs() < 1e-12);
        // Both on one bar after the fill: AMBIGUOUS, at H.
        let p = play(
            100.0,
            95.0,
            Some(110.0),
            104.0,
            &daily(&[(101.0, 102.0, 99.5, 100.5), (100.0, 111.0, 94.0, 100.0)]),
        );
        assert_eq!(p.exit, Some("AMBIGUOUS"));
        assert!((p.exit_r.expect("r") + 1.0).abs() < 1e-12);
        // On a pullback's fill bar the target does not count (its order against the fill is not
        // knowable); the stop does.
        let p = play(
            100.0,
            95.0,
            Some(110.0),
            104.0,
            &daily(&[(105.0, 111.0, 99.0, 104.0), (104.0, 105.0, 103.0, 104.0)]),
        );
        assert_eq!(p.exit, Some("OPEN"));
        assert!((p.exit_r.expect("r") - 0.8).abs() < 1e-12);
        let p = play(
            100.0,
            95.0,
            Some(110.0),
            104.0,
            &daily(&[(105.0, 106.0, 94.0, 96.0)]),
        );
        assert_eq!(p.exit, Some("STOP"));
        // A gap at or under E fills at the open; under H it is not entered.
        let p = play(
            100.0,
            95.0,
            None,
            104.0,
            &daily(&[(98.0, 101.0, 97.0, 100.0)]),
        );
        assert_eq!(p.fill, "FILLED_AT_OPEN");
        assert_eq!(p.fill_price, Some(98.0));
        assert_eq!(p.exit, Some("OPEN"));
        // Filled at the open: the whole bar follows, best 101, worst 97.
        assert!((p.mfe_r.expect("mfe") - 0.6).abs() < 1e-12);
        assert!((p.mae_r.expect("mae") + 0.2).abs() < 1e-12);
        let p = play(
            100.0,
            95.0,
            None,
            104.0,
            &daily(&[(94.0, 96.0, 93.0, 95.0)]),
        );
        assert_eq!(p.fill, "GAP_THROUGH_STOP");
        assert!(!p.filled());
        // Never reached: NOT_FILLED.
        let p = play(
            100.0,
            95.0,
            None,
            104.0,
            &daily(&[(104.0, 106.0, 101.0, 105.0)]),
        );
        assert_eq!(p.fill, "NOT_FILLED");
        assert_eq!(p.exit, None);
    }

    #[test]
    fn a_breakout_fills_on_the_way_up_and_its_fill_bar_target_counts() {
        // Breakout E 110 (> reference 104), H 104, T1 120: day 0 crosses 110, high 121 → TARGET.
        let p = play(
            110.0,
            104.0,
            Some(120.0),
            104.0,
            &daily(&[(105.0, 121.0, 104.5, 119.0)]),
        );
        assert_eq!(p.fill, "FILLED_AT_ENTRY");
        assert_eq!(p.exit, Some("TARGET"));
        assert!((p.exit_r.expect("r") - 10.0 / 6.0).abs() < 1e-12);
        // Its low under H on the same bar: both → AMBIGUOUS.
        let p = play(
            110.0,
            104.0,
            Some(120.0),
            104.0,
            &daily(&[(105.0, 121.0, 103.0, 119.0)]),
        );
        assert_eq!(p.exit, Some("AMBIGUOUS"));
        // Opening over T1: not entered.
        let p = play(
            110.0,
            104.0,
            Some(120.0),
            104.0,
            &daily(&[(121.0, 125.0, 119.0, 124.0)]),
        );
        assert_eq!(p.fill, "GAP_THROUGH_TARGET");
    }

    #[test]
    fn the_counterfactual_plays_the_checked_picks_only() {
        let s = sessions();
        let mut tape = Tape {
            sessions: s.clone(),
            ..Tape::default()
        };
        // Reference 104; then dips to 99 (fill at 100), a low of 94.5 on 4 Nov, then a run to 112.
        let stock = [
            bar(104.0, 105.0, 103.0, 104.0),
            bar(103.0, 104.0, 99.0, 101.0),
            bar(101.0, 102.0, 94.5, 97.0),
            bar(97.0, 112.0, 96.0, 111.0),
            bar(111.0, 113.0, 110.0, 112.0),
            bar(112.0, 113.0, 111.0, 112.0),
        ];
        tape.bars.insert(
            "005930".into(),
            s.iter().zip(stock).map(|(s, b)| (s.day, b)).collect(),
        );
        let adjust = StoredAdjust {
            before: coords(100.0, 95.0, Some(110.0)),
            after: coords(100.0, 93.0, Some(110.0)),
            changed: vec!["stop".into()],
            valid: true,
        };
        let cost = CostBasis::of("KR").expect("cost");
        let rows =
            measure(&verdict("FINAL", Some(adjust.clone())), &tape, "KR", &cost).expect("measure");
        let at = |variant: &str| {
            rows.iter()
                .find(|r| r.horizon == 3 && r.variant == variant)
                .expect("row")
        };
        // The scenario's own H 95 is hit on 4 Nov; the AI's H 93 holds and T1 110 is taken 5 Nov.
        assert_eq!(at(VARIANT_BEFORE).exit.as_deref(), Some("STOP"));
        assert_eq!(at(VARIANT_AFTER).exit.as_deref(), Some("TARGET"));
        assert!((at(VARIANT_AFTER).exit_r.expect("r") - 10.0 / 7.0).abs() < 1e-12);
        // No benchmark lane: the excess is absent with why.
        assert_eq!(at(VARIANT_OPEN).bench_status.as_deref(), Some(BAR_MISSING));
        // A refused adjustment is not a counterfactual.
        let mut refused = adjust;
        refused.valid = false;
        let rows = measure(&verdict("FINAL", Some(refused)), &tape, "KR", &cost).expect("m");
        assert!(!rows.iter().any(|r| r.variant == VARIANT_AFTER));
        // The summary pairs them.
        let rows = measure(
            &verdict(
                "FINAL",
                Some(StoredAdjust {
                    before: coords(100.0, 95.0, Some(110.0)),
                    after: coords(100.0, 93.0, Some(110.0)),
                    changed: vec!["stop".into()],
                    valid: true,
                }),
            ),
            &tape,
            "KR",
            &cost,
        )
        .expect("m");
        let summary = summarize(&rows);
        let h3 = &summary.horizons[0];
        assert_eq!(h3.horizon, 3);
        assert_eq!(h3.counterfactual.n, 1);
        assert_eq!(h3.counterfactual.sample, "SMALL");
        assert_eq!(h3.counterfactual.before.stops, 1);
        assert_eq!(h3.counterfactual.after.targets, 1);
        assert_eq!(h3.groups[0].group, "FINAL");
        assert_eq!(h3.groups[0].n, 1);
        assert_eq!(h3.groups[0].excess_n, 0);
        assert_eq!(h3.groups[0].excess_mean, None);
        assert_eq!(h3.groups[0].scenario.stop_rate, Some(1.0));
        assert_eq!(h3.groups[1].sample, "NONE");
        assert_eq!(h3.final_minus_rest, None);

        // 11-02 audit: the AI's targets on a scenario without one are played under the
        // scenario's own exit rule — no target, marked at the window's last close — never against
        // a T1 only the picks have; a scenario with a target keeps its own when the picks resolved
        // none.
        let played = |before: Option<f64>, after: Option<f64>| {
            let rows = measure(
                &verdict(
                    "FINAL",
                    Some(StoredAdjust {
                        before: coords(100.0, 95.0, before),
                        after: coords(100.0, 93.0, after),
                        changed: vec!["stop".into(), "targets".into()],
                        valid: true,
                    }),
                ),
                &tape,
                "KR",
                &cost,
            )
            .expect("m");
            let row = |variant: &str| {
                rows.iter()
                    .find(|r| r.horizon == 3 && r.variant == variant)
                    .cloned()
                    .expect("row")
            };
            (row(VARIANT_BEFORE), row(VARIANT_AFTER))
        };
        let (before, after) = played(None, Some(110.0));
        assert_eq!(before.target, None);
        assert_eq!(before.exit.as_deref(), Some("STOP"));
        assert_eq!(after.target, None);
        assert_eq!(after.exit.as_deref(), Some("OPEN"));
        assert_eq!(after.exit_price, Some(111.0));
        let (_, after) = played(Some(110.0), None);
        assert_eq!(after.target, Some(110.0));
        assert_eq!(after.exit.as_deref(), Some("TARGET"));
        let (_, after) = played(Some(110.0), Some(112.5));
        assert_eq!(after.target, Some(112.5), "the picks' own target");
    }

    #[test]
    fn the_summary_states_small_samples_and_the_final_contrast() {
        let mut rows = Vec::new();
        for i in 0..40u32 {
            for (group, excess) in [("FINAL", 2.0), ("WATCH", 0.5), ("REJECT", -0.5)] {
                if group == "REJECT" && i >= 10 {
                    continue;
                }
                rows.push(Measured {
                    session: day(2) + i32::try_from(i % 8).expect("i"),
                    symbol: format!("S{i}"),
                    instrument_id: format!("S{i}"),
                    setup: "PB_PULL".into(),
                    grade: group.into(),
                    horizon: 3,
                    variant: VARIANT_OPEN.into(),
                    status: COMPLETE.into(),
                    ret_pct: Some(excess + 1.0),
                    bench_ret_pct: Some(1.0),
                    excess_pct: Some(excess),
                    ..Measured::default()
                });
            }
        }
        rows.push(Measured {
            grade: "FINAL".into(),
            horizon: 3,
            variant: VARIANT_OPEN.into(),
            status: PENDING.into(),
            ..Measured::default()
        });
        let s = summarize(&rows);
        let h3 = &s.horizons[0];
        let cell = |g: &str| h3.groups.iter().find(|c| c.group == g).expect("cell");
        assert_eq!(cell("FINAL").n, 40);
        assert_eq!(cell("FINAL").sessions, 8);
        assert_eq!(cell("FINAL").sample, "OK");
        assert_eq!(cell("FINAL").not_measured.get(PENDING), Some(&1));
        assert_eq!(cell("REJECT").n, 10);
        assert_eq!(cell("REJECT").sample, "SMALL");
        assert_eq!(cell("FINAL").excess_median, Some(2.0));
        // FINAL 2.0 against the 50 others: (40 × 0.5 + 10 × −0.5) ÷ 50 = 0.3.
        assert!((h3.final_minus_rest.expect("diff") - 1.7).abs() < 1e-12);
        // 5 and 10 sessions: nothing.
        assert_eq!(s.horizons[1].groups[0].sample, "NONE");
    }

    fn file(rows: Vec<AiSelectionRow>, missing: Vec<AiMissingRow>) -> AiSelectionFile {
        AiSelectionFile {
            schema: SCHEMA.into(),
            market: "KR".into(),
            session: "2026-11-03".into(),
            run_id: "run".into(),
            produced_at_ns: 1,
            model: "claude-opus-5-5".into(),
            prompt_revision: "p".into(),
            status: AiRunStatus::Partial,
            rows,
            missing,
        }
    }

    fn row(symbol: &str, setup: &str, grade: AiFinalGrade, at: i64) -> AiSelectionRow {
        AiSelectionRow {
            symbol: symbol.into(),
            setup: setup.into(),
            strategies: vec!["S06@1.6.0".into()],
            final_grade: grade,
            rank: (grade == AiFinalGrade::Final).then_some(1),
            confidence: AiConfidence::Medium,
            decided_at_ns: at,
            review_id: format!("r-{symbol}-{at}"),
            bundle_hash: "h".into(),
            earnings_view: None,
        }
    }

    #[test]
    fn the_verdict_is_the_one_in_force_at_the_open() {
        let open = regular_open_ns("KR", day(3)).expect("open");
        let f = file(
            vec![
                // Decided the evening before, demoted by the morning run: WATCH at the open.
                row(
                    "005930",
                    "PB_PULL",
                    AiFinalGrade::Final,
                    open - 12 * 3_600 * 1_000_000_000,
                ),
                row(
                    "005930",
                    "PB_PULL",
                    AiFinalGrade::Watch,
                    open - 3_600 * 1_000_000_000,
                ),
                // Decided after the open only: left out, counted.
                row("000660", "PB_BRK", AiFinalGrade::Final, open + 1),
                // A later re-review after the open does not replace the one in force.
                row("035420", "PB_PULL", AiFinalGrade::Reject, open - 10),
                row("035420", "PB_PULL", AiFinalGrade::Final, open + 10),
            ],
            vec![
                AiMissingRow {
                    symbol: "051910".into(),
                    setup: "PB_PULL".into(),
                    cause: AiMissingCause::AiTimeout,
                    detail: "d".into(),
                    at_ns: open - 5,
                },
                // Failed before the open, reviewed after it: the rule traded it at the open.
                AiMissingRow {
                    symbol: "066570".into(),
                    setup: "PB_PULL".into(),
                    cause: AiMissingCause::AiBudgetExhausted,
                    detail: "d".into(),
                    at_ns: open - 5,
                },
            ],
        );
        let mut f = f;
        f.rows
            .push(row("066570", "PB_PULL", AiFinalGrade::Final, open + 20));
        let mut head = Head::default();
        let got = collect_at(&f, day(3), open, &mut head);
        let grades: Vec<(&str, &str)> = got
            .iter()
            .map(|v| (v.symbol.as_str(), v.grade.as_str()))
            .collect();
        assert_eq!(grades, vec![("005930", "WATCH"), ("035420", "REJECT")]);
        assert_eq!(head.decided_after_open, 1);
        assert_eq!(head.not_reviewed.get("AI_TIMEOUT"), Some(&1));
        assert_eq!(head.not_reviewed.get("AI_BUDGET_EXHAUSTED"), Some(&1));
        assert!(head.earnings_in_window.is_empty());
        // OVERHAUL-1103 O-17: a review with an earnings view is counted apart, its words kept.
        let mut viewed = row("000660", "PB_PULL", AiFinalGrade::Final, open - 1);
        viewed.earnings_view = Some(stock_strategy::playbook::earnings::EarningsView {
            expect: stock_strategy::playbook::earnings::EarningsExpect::Beat,
            reaction: stock_strategy::playbook::earnings::EarningsReaction::Up,
            confidence: stock_strategy::playbook::earnings::EarningsConfidence::Mid,
            reasons: vec!["ERN-NEXT".into()],
            event_date: None,
        });
        let one = file(vec![viewed], Vec::new());
        let mut head = Head::default();
        let got = collect_at(&one, day(3), open, &mut head);
        assert_eq!(
            got[0].earnings_view.as_deref(),
            Some("expect=BEAT reaction=UP conf=MID")
        );
        assert_eq!(
            head.earnings_in_window
                .get("FINAL expect=BEAT reaction=UP conf=MID"),
            Some(&1)
        );
    }

    #[test]
    fn the_stored_check_parses_and_the_regular_opens_are_the_exchanges() {
        let doc = serde_json::json!({
            "rule": "ai-adjust-check.2026-11-01.1",
            "before": {"entry": 100.0, "invalidation": 97.0, "stop": 95.0, "targets": []},
            "after": {"entry": 100.0, "invalidation": 97.0, "stop": 93.0, "targets": [104.0, 110.0]},
            "changed": ["stop", "targets"], "failures": [], "valid": true,
            "risk_pct": 7.0, "rr1": 0.57, "x_room_atr": 1.5
        });
        let a = StoredAdjust::parse(&doc.to_string()).expect("parse");
        assert_eq!(a.after.stop, Some(93.0));
        assert_eq!(a.after.targets, vec![104.0, 110.0]);
        assert!(a.counterfactual());
        // 09:00 KST = 00:00 UTC; 09:30 New York in November (EST) = 14:30 UTC.
        let kr = regular_open_ns("KR", day(3)).expect("kr");
        assert_eq!(kr % (86_400 * 1_000_000_000), 0);
        let us = regular_open_ns("US", day(3)).expect("us");
        assert_eq!(
            us % (86_400 * 1_000_000_000),
            (14 * 3_600 + 1_800) * 1_000_000_000
        );
    }

    #[test]
    fn the_benchmarks_are_the_universe_files() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../python/stockbot_io/universe/benchmarks.v1.json");
        let doc: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("benchmarks"))
                .expect("json");
        let of = |market: &str| {
            doc["benchmarks"]
                .as_array()
                .expect("list")
                .iter()
                .find(|b| b["market"] == market)
                .and_then(|b| b["instrument_id"].as_str())
                .map(str::to_owned)
        };
        assert_eq!(of("KR").as_deref(), Some(BENCHMARK_KR));
        assert_eq!(of("US").as_deref(), Some(BENCHMARK_US));
    }
}
