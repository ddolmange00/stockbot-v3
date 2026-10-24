//! The missed-movers producer (`stock-analysis capture`, TRADING-PIPELINE §16 B; lead 46
//! 2026-10-13, the contract agreed with the measurement screen's owner 2026-10-14): for every
//! instrument whose session close rose at least the market's threshold over the previous
//! session's, how far the runner got with it that session and, short of an entry, why.
//!
//! # The movers
//!
//! The lake's D1 lanes on the back-adjusted view (`daily_view::view_series`, as known now): change
//! = session close ÷ previous session close − 1. Thresholds [`KR_THRESHOLD_PCT`] /
//! [`US_THRESHOLD_PCT`] `[U]`. Left out, counted in [`CaptureRun::excluded`]: a session that
//! follows a cut of the view (`CUT_BEFORE_SESSION`: an unexplained price break — no comparable
//! previous close; the KR view cuts a change beyond the ±30 % daily limit itself), and, as a
//! backstop, a KR change over [`KR_LIMIT_PCT`] the view did not cut (`KR_BEYOND_LIMIT`).
//!
//! # The stages
//!
//! `NONE` < `CANDIDATE` < `WATCH` < `ENTRY` < `HELD`, the deepest the runner got with the
//! instrument in the session (its market-local date `S`), read from the day's records of each
//! `--runtime-state` directory's `runtime.sqlite` (generation 29, read-only; FIX-1025 B6 — the
//! candidate registry keeps only the live day, so the permanent records are the ones read):
//!
//! | stage | rule |
//! |---|---|
//! | `CANDIDATE` | a C or D name of `S` (`candidate_day_names`), or an A/B row of `S` without a scenario |
//! | `WATCH` | an A/B row of `S` (`candidate_day`) with its scenario — watched for its trigger |
//! | `ENTRY` | a lot entered inside `S`: an `ENTRY` `lot_note`, or a `position_state` lot whose id's entry instant (`…@<ns>#<account>`) is inside `S` |
//! | `HELD` | a lot entered before `S`'s start and not closed before it: an `ENTRY` note without an `EXIT` note before the start, or a `position_state` lot still `OPEN` |
//!
//! # The cause (below `ENTRY` only)
//!
//! | `cause_source` | when | `cause_code` |
//! |---|---|---|
//! | `DAY_RECORD` | a C/D name | `GRADE_NOT_ADMITTED:<grade>` — only A and B are traded |
//! | `DAY_RECORD` | an A/B row that fell to C/D later in `S` | `GRADE_DROPPED:<grade>` |
//! | `DAY_RECORD` | an A/B row that stayed A/B | `AB_NOT_ENTERED` — why it did not enter is not recorded (no refusal ledger since generation 29) |
//! | `SETUP_SCAN` | not a candidate of `S` | the setup verdict on the bars before `S` (below) |
//! | `RUNNER_NOT_RUNNING` | the runner left no record of the market in `S` (no candidate row or name, no entry note) | — the session is out of the capture rate's denominator |
//! | `RUNTIME_UNREADABLE` | no `runtime.sqlite` could be read (or one without the day's records: `NOT_READY`) | its status |
//!
//! # The setup verdict (point in time)
//!
//! The lane's back-adjusted bars through the session before `S` (`edge::instrument_view`, the
//! kernels' regular-session volume), the window the lake mirror judges (`scan_setups::judge_window`
//! — at least 60 bars after the last cut), then `setups::scan`: a pair that stood =
//! `SETUP_STOOD_NOT_DISCOVERED` (a runner defect signal, not a setup fact); none =
//! `setups::scan_explain` and the desk pattern's nearest rule (`desk_pattern::nearest_setup`): the
//! miss whose close is nearest its entry line in ATR = `NO_SETUP:NEAREST_MISS`, no structure =
//! `NO_SETUP:NO_STRUCTURE`; an unjudgeable window = `SETUPS_UNJUDGED:<why>`.
//!
//! # Instruments
//!
//! The lake's raw ticker (`005930`, `AAPL`); the runner's ids carry a venue (`KRX:005930`,
//! `XNAS:AAPL`) — matched on the part after the venue, `/` read as `.` (KIS class shares).
//!
//! The rows are a measurement, never a runner input.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{
    BooleanArray, Date32Array, Float64Array, Int64Array, RecordBatch, StringArray,
};
use chrono::{Duration, NaiveDate, TimeZone};
use chrono_tz::Tz;
use rusqlite::{Connection, OpenFlags, params};
use stock_data::screen::setups::{self, SetupMiss};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_lake::analysis_schema::{
    MOVER_CAPTURE_DATASET, MOVER_CAPTURE_V1, mover_capture_schema_v1,
};
use stock_lake::error::LakeError;
use stock_lake::reader::Verify;

use crate::bars::{BARS_DATASET, apply_regular_volume, load_d1_of};
use crate::compute::{CommitReport, commit_one};
use crate::daily_view::{read_daily_panel, view_series};
use crate::edge::{MarketBasis, instrument_view};
use crate::error::{Result, invalid};
use crate::scan_setups::{judge_window, setup_money_floor};
use crate::table::{Cell, Table, column, opt_f64, opt_i64, opt_str};
use crate::time::{date_label, date_of, date32, market_tz, session_date};

/// The producer's rule (bump with any change of a threshold, a stage or a cause rule).
pub const CAPTURE_RULE: &str = "mover-capture.2026-10-25.1";
/// A KR mover: the close at least this much over the previous session's, % `[U]`.
pub const KR_THRESHOLD_PCT: f64 = 15.0;
/// A US mover, % `[U]`.
pub const US_THRESHOLD_PCT: f64 = 20.0;
/// A KR change beyond this is not a move but an unexplained corporate action (±30 % limit).
pub const KR_LIMIT_PCT: f64 = 30.5;
/// D1 months read for the setup verdict (the kernels' 310-bar window and its margin).
const SCAN_MONTHS: usize = 16;
/// Calendar days of D1 read before the session for its previous close (holidays included).
const PREVIOUS_CLOSE_DAYS: i64 = 21;
/// The runner's tables this reads: the day's records and the lots.
const RUNTIME_TABLES: [&str; 4] = [
    "candidate_day",
    "candidate_day_names",
    "lot_note",
    "position_state",
];

/// How far the runner got with a mover in its session (module doc, "The stages").
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// No candidate.
    None,
    /// A candidate alive in the session.
    Candidate,
    /// Its scenario ready (watched for its trigger).
    Watch,
    /// Entered in the session.
    Entry,
    /// Held when the session opened.
    Held,
}

impl Stage {
    /// The stable code.
    pub const fn code(self) -> &'static str {
        match self {
            Stage::None => "NONE",
            Stage::Candidate => "CANDIDATE",
            Stage::Watch => "WATCH",
            Stage::Entry => "ENTRY",
            Stage::Held => "HELD",
        }
    }

    /// The stage of a code.
    pub fn from_code(code: &str) -> Option<Stage> {
        [
            Stage::None,
            Stage::Candidate,
            Stage::Watch,
            Stage::Entry,
            Stage::Held,
        ]
        .into_iter()
        .find(|stage| stage.code() == code)
    }
}

/// One `mover_capture.v1` row (`stock_lake::analysis_schema::mover_capture_schema_v1`).
#[derive(Clone, Debug, PartialEq)]
pub struct CaptureRow {
    /// `KR` | `US`.
    pub market: String,
    /// The session (market-local date, `Date32`).
    pub session: i32,
    /// The lake's raw ticker.
    pub instrument_id: String,
    /// The runner's id of it, when the runner held one.
    pub runner_instrument: Option<String>,
    /// The previous session's close (back-adjusted view).
    pub prev_close: f64,
    /// The session's close.
    pub close: f64,
    /// Close over previous close − 1, %.
    pub change_pct: f64,
    /// The market's threshold, % `[U]`.
    pub threshold_pct: f64,
    /// The session bar's source.
    pub bar_source: String,
    /// The session bar's revision.
    pub bar_revision: i64,
    /// The first instant it stood on an intraday ranking list that session (`rank_snap`).
    pub first_ranked_at_ns: Option<i64>,
    /// That list.
    pub first_rank_list: Option<String>,
    /// The deepest stage.
    pub stage: Stage,
    /// The A/B row that went deepest, `<runner instrument>:<strategy>` (none for a C/D name).
    pub candidate_id: Option<String>,
    /// Its first write in the session (the batch's).
    pub candidate_at_ns: Option<i64>,
    /// Its scenario's first write in the session.
    pub watch_at_ns: Option<i64>,
    /// The entry in the session.
    pub entry_at_ns: Option<i64>,
    /// That entry's lot.
    pub entry_intent: Option<String>,
    /// The lot held when the session opened.
    pub held_lot: Option<String>,
    /// Its entry decision.
    pub held_since_ns: Option<i64>,
    /// Why no further (below `ENTRY` only).
    pub cause_code: Option<String>,
    /// The cause's detail.
    pub cause_detail: Option<String>,
    /// Where the cause was read (module doc, "The cause").
    pub cause_source: Option<String>,
    /// `SETUP_STOOD` | `NEAREST_MISS` | `NO_STRUCTURE` | `SETUPS_UNJUDGED` (judged only without a
    /// candidate).
    pub setup_verdict: Option<String>,
    /// The nearest (or the standing) setup.
    pub nearest_setup: Option<String>,
    /// Its timing.
    pub nearest_timing: Option<String>,
    /// Its close's distance from its entry line, ATR.
    pub nearest_distance_atr: Option<f64>,
    /// The guard it missed (`CLOSE_BELOW_X`, `LOW_AT_H`, `BEYOND_CHASE_CAP`).
    pub nearest_missed: Option<String>,
    /// The runner left a trace in the session.
    pub runner_seen: bool,
    /// The runtime directories' read status.
    pub runtime_status: String,
    /// [`CAPTURE_RULE`].
    pub capture_rule: String,
    /// When the row was computed.
    pub computed_at_ns: i64,
}

/// One run's rows and what it left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureRun {
    /// One row per mover, by instrument.
    pub rows: Vec<CaptureRow>,
    /// Instruments not judged, with why (`CUT_BEFORE_SESSION`, `KR_BEYOND_LIMIT:<pct>`).
    pub excluded: Vec<(String, String)>,
    /// Lanes with a bar in the session.
    pub lanes: usize,
    /// The runtime directories' status (`<dir>: OK|MISSING|NOT_READY|UNREADABLE …`).
    pub runtime_status: Vec<String>,
}

// ── the session ─────────────────────────────────────────────────────────────

/// `[start, end)` of the market-local date `day`, UTC ns.
fn session_window(tz: Tz, day: NaiveDate) -> std::result::Result<(i64, i64), String> {
    let start = |date: NaiveDate| -> std::result::Result<i64, String> {
        let midnight = date
            .and_hms_opt(0, 0, 0)
            .ok_or_else(|| format!("{date}: no midnight"))?;
        tz.from_local_datetime(&midnight)
            .earliest()
            .and_then(|t| t.timestamp_nanos_opt())
            .ok_or_else(|| format!("{date}: not a local instant"))
    };
    Ok((start(day)?, start(day + Duration::days(1))?))
}

/// The lake's raw ticker of a runner (or rank) id: the part after the venue, `/` as `.`.
pub fn ticker_of(id: &str) -> String {
    id.rsplit_once(':')
        .map_or(id, |(_, ticker)| ticker)
        .replace('/', ".")
}

// ── the movers ──────────────────────────────────────────────────────────────

struct Mover {
    prev_close: f64,
    close: f64,
    change_pct: f64,
    source: String,
    revision: i64,
}

fn movers(
    canonical: &Path,
    market: MarketId,
    session: NaiveDate,
    now_ns: i64,
    threshold: f64,
    run: &mut CaptureRun,
) -> Result<BTreeMap<String, Mover>> {
    let read = read_daily_panel(
        canonical,
        market,
        session - Duration::days(PREVIOUS_CLOSE_DAYS),
        session,
        None,
        Some(now_ns),
    )?;
    let (series, _refused) = view_series(canonical, market, &read, now_ns)?;
    let mut out = BTreeMap::new();
    for (id, view) in &series {
        let Some(t) = view.days.iter().position(|day| *day == session) else {
            continue;
        };
        run.lanes += 1;
        let Some(prev) = t.checked_sub(1) else {
            continue;
        };
        if view.cuts.contains(&session) {
            run.excluded
                .push((id.clone(), "CUT_BEFORE_SESSION".to_owned()));
            continue;
        }
        let (prev_close, close) = (view.close[prev], view.close[t]);
        if !(prev_close.is_finite() && prev_close > 0.0 && close.is_finite()) {
            continue;
        }
        let change_pct = (close / prev_close - 1.0) * 100.0;
        if change_pct < threshold {
            continue;
        }
        if market == MarketId::Kr && change_pct > KR_LIMIT_PCT {
            run.excluded
                .push((id.clone(), format!("KR_BEYOND_LIMIT:{change_pct:.1}")));
            continue;
        }
        let Some(bar) = read
            .panel
            .bars
            .get(id)
            .and_then(|bars| bars.iter().find(|bar| bar.day == session))
        else {
            continue;
        };
        out.insert(
            id.clone(),
            Mover {
                prev_close,
                close,
                change_pct,
                source: read
                    .panel
                    .sources
                    .get(bar.source)
                    .cloned()
                    .unwrap_or_default(),
                revision: bar.revision,
            },
        );
    }
    Ok(out)
}

// ── the rankings ────────────────────────────────────────────────────────────

/// Each instrument's first instant on an intraday ranking list in the session (`state = OK`).
fn first_ranked(
    canonical: &Path,
    market: MarketId,
    session: NaiveDate,
) -> Result<BTreeMap<String, (i64, String)>> {
    let domain = stock_domain::lake::bars_partition_bucketed(
        market,
        Timeframe::S1,
        &session.format("%Y-%m-%d").to_string(),
        "RANKS",
        1,
    )
    .map_err(|e| invalid(format!("rank_snap partition: {e}")))?;
    let partition = stock_lake::layout::from_domain_partition(BARS_DATASET, &domain)?;
    let outcome =
        match stock_lake::read_partition(canonical, "rank_snap", &partition, Verify::Sha256) {
            Ok(outcome) => outcome,
            Err(LakeError::NotCommitted { .. }) => return Ok(BTreeMap::new()),
            Err(e) => return Err(e.into()),
        };
    let mut out: BTreeMap<String, (i64, String)> = BTreeMap::new();
    for batch in &outcome.batches {
        let ids = column::<StringArray>(batch, "instrument_id")?;
        let lists = column::<StringArray>(batch, "list")?;
        let ts = column::<Int64Array>(batch, "ts_ns")?;
        let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
        let states = column::<StringArray>(batch, "state")?;
        for i in 0..batch.num_rows() {
            if states.value(i) != "OK" {
                continue;
            }
            let at = ts.value(i).max(available.value(i));
            let ticker = ticker_of(ids.value(i));
            if out.get(&ticker).is_none_or(|(held, _)| at < *held) {
                out.insert(ticker, (at, lists.value(i).to_owned()));
            }
        }
    }
    Ok(out)
}

// ── the runtime ─────────────────────────────────────────────────────────────

/// One A/B row of the session (`candidate_day`).
#[derive(Clone, Debug)]
struct CandidateFact {
    /// `<runner instrument>:<strategy>`.
    candidate_id: String,
    runner_instrument: String,
    first_seen_ns: i64,
    /// The row carries a scenario.
    scenario: bool,
    /// The grade it fell to later in the session, if it did.
    dropped_to: Option<String>,
}

/// One lot entered: its id, its entry instant, and when it closed (if it did).
#[derive(Clone, Debug)]
struct LotFact {
    lot_id: String,
    runner_instrument: String,
    entered_at_ns: i64,
    /// The lot is still open (`position_state` OPEN) — open at any session after its entry.
    open_now: bool,
    /// Its EXIT note, if any.
    closed_at_ns: Option<i64>,
}

#[derive(Default)]
struct RuntimeFacts {
    /// Ticker → its A/B rows of the session.
    candidates: HashMap<String, Vec<CandidateFact>>,
    /// Ticker → its C/D grade of the session (the lower one when it is in both lists).
    names: HashMap<String, String>,
    /// Ticker → its lots.
    lots: HashMap<String, Vec<LotFact>>,
    /// A candidate row or name of the market for the session, or an entry note inside it.
    seen: bool,
    status: Vec<String>,
    read: usize,
}

/// The entry instant a runner lot id carries: `lot:…@<ns>#<account>` (`lot:starter:…` alike).
fn entry_of_lot(lot_id: &str) -> Option<i64> {
    let head = lot_id.split_once('#').map_or(lot_id, |(head, _)| head);
    let (_, tail) = head.rsplit_once('@')?;
    tail.parse().ok()
}

fn read_runtime(
    dirs: &[PathBuf],
    market: &str,
    session: &str,
    movers: &BTreeSet<String>,
    window: (i64, i64),
) -> RuntimeFacts {
    let mut facts = RuntimeFacts::default();
    for dir in dirs {
        let db = dir.join("runtime.sqlite");
        if !db.is_file() {
            facts.status.push(format!("{}: MISSING", dir.display()));
            continue;
        }
        match read_one(&db, market, session, movers, window, &mut facts) {
            Ok(()) => {
                facts.read += 1;
                facts.status.push(format!("{}: OK", dir.display()));
            }
            Err(why) => facts.status.push(format!("{}: {why}", dir.display())),
        }
    }
    facts
}

fn read_one(
    db: &Path,
    market: &str,
    session: &str,
    movers: &BTreeSet<String>,
    (start, end): (i64, i64),
    facts: &mut RuntimeFacts,
) -> std::result::Result<(), String> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| format!("UNREADABLE {e}"))?;
    conn.busy_timeout(std::time::Duration::from_millis(500))
        .map_err(|e| format!("UNREADABLE {e}"))?;
    for table in RUNTIME_TABLES {
        let found: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                params![table],
                |row| row.get(0),
            )
            .map_err(|e| format!("UNREADABLE {e}"))?;
        if found == 0 {
            return Err(format!("NOT_READY (no {table})"));
        }
    }
    let sql = |e: rusqlite::Error| format!("UNREADABLE {e}");
    // The session's A/B rows.
    let mut stmt = conn
        .prepare(
            "SELECT symbol, strategy, first_seen_ns, scenario_json IS NOT NULL, last_grade \
             FROM candidate_day WHERE market = ?1 AND session = ?2",
        )
        .map_err(sql)?;
    let rows = stmt
        .query_map(params![market, session], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, bool>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })
        .map_err(sql)?;
    for row in rows {
        let (symbol, strategy, first_seen_ns, scenario, dropped_to) = row.map_err(sql)?;
        facts.seen = true;
        let ticker = ticker_of(&symbol);
        if !movers.contains(&ticker) {
            continue;
        }
        facts
            .candidates
            .entry(ticker)
            .or_default()
            .push(CandidateFact {
                candidate_id: format!("{symbol}:{strategy}"),
                runner_instrument: symbol,
                first_seen_ns,
                scenario,
                dropped_to,
            });
    }
    // The session's C/D names (D read after C, so a name in both keeps the lower grade).
    let mut stmt = conn
        .prepare(
            "SELECT names.grade, symbol.value FROM candidate_day_names AS names \
             JOIN json_each(names.symbols_json) AS symbol \
             WHERE names.market = ?1 AND names.session = ?2 ORDER BY names.grade",
        )
        .map_err(sql)?;
    let rows = stmt
        .query_map(params![market, session], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(sql)?;
    for row in rows {
        let (grade, symbol) = row.map_err(sql)?;
        facts.seen = true;
        let ticker = ticker_of(&symbol);
        if movers.contains(&ticker) {
            facts.names.insert(ticker, grade);
        }
    }
    // The lots: entry and exit notes of the market, then the lot rows (lots entered before the
    // notes existed, and whether a lot is open now).
    let mut stmt = conn
        .prepare(
            "SELECT lot_id, symbol, kind, at_ns FROM lot_note \
             WHERE market = ?1 AND kind IN ('ENTRY', 'EXIT') ORDER BY at_ns",
        )
        .map_err(sql)?;
    let rows = stmt
        .query_map(params![market], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })
        .map_err(sql)?;
    let mut lots: BTreeMap<String, LotFact> = BTreeMap::new();
    for row in rows {
        let (lot_id, symbol, kind, at_ns) = row.map_err(sql)?;
        if kind == "ENTRY" && (start..end).contains(&at_ns) {
            facts.seen = true;
        }
        let lot = lots.entry(lot_id.clone()).or_insert_with(|| LotFact {
            lot_id,
            runner_instrument: symbol,
            entered_at_ns: at_ns,
            open_now: false,
            closed_at_ns: None,
        });
        match kind.as_str() {
            "ENTRY" => lot.entered_at_ns = lot.entered_at_ns.min(at_ns),
            _ => lot.closed_at_ns = Some(lot.closed_at_ns.map_or(at_ns, |c| c.min(at_ns))),
        }
    }
    let mut stmt = conn
        .prepare(
            "SELECT lot_id, instrument_id, json_extract(state_json, '$.phase') = 'OPEN' \
             FROM position_state",
        )
        .map_err(sql)?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<bool>>(2)?,
            ))
        })
        .map_err(sql)?;
    for row in rows {
        let (lot_id, instrument, open) = row.map_err(sql)?;
        // A lot row names no market; the movers of this market are the filter (a KR code and a
        // US ticker never coincide).
        if !movers.contains(&ticker_of(&instrument)) {
            continue;
        }
        let open = open.unwrap_or(false);
        if let Some(lot) = lots.get_mut(&lot_id) {
            lot.open_now = open;
            continue;
        }
        let Some(entered_at_ns) = entry_of_lot(&lot_id) else {
            continue;
        };
        lots.insert(
            lot_id.clone(),
            LotFact {
                lot_id,
                runner_instrument: instrument,
                entered_at_ns,
                open_now: open,
                closed_at_ns: None,
            },
        );
    }
    for lot in lots.into_values() {
        let ticker = ticker_of(&lot.runner_instrument);
        if movers.contains(&ticker) {
            facts.lots.entry(ticker).or_default().push(lot);
        }
    }
    Ok(())
}

// ── the setup verdict ───────────────────────────────────────────────────────

/// The setup verdict of a lane on the bars before `session` (module doc).
#[derive(Clone, Debug, PartialEq)]
struct SetupVerdict {
    verdict: &'static str,
    cause: String,
    detail: Option<String>,
    setup: Option<String>,
    timing: Option<String>,
    distance_atr: Option<f64>,
    missed: Option<String>,
}

impl SetupVerdict {
    fn unjudged(why: impl Into<String>) -> SetupVerdict {
        let why = why.into();
        SetupVerdict {
            verdict: "SETUPS_UNJUDGED",
            cause: format!("SETUPS_UNJUDGED:{why}"),
            detail: None,
            setup: None,
            timing: None,
            distance_atr: None,
            missed: None,
        }
    }
}

/// The desk pattern's nearest rule (`desk_pattern::nearest_setup`): the miss with a finite ATR
/// whose close is nearest its entry line.
fn nearest(misses: &[SetupMiss]) -> Option<&SetupMiss> {
    misses
        .iter()
        .filter(|miss| miss.atr.is_finite() && miss.atr > 0.0)
        .min_by(|a, b| a.distance_atr().abs().total_cmp(&b.distance_atr().abs()))
}

fn setup_verdicts(
    canonical: &Path,
    market: MarketId,
    session: i32,
    ids: &BTreeSet<String>,
    now_ns: i64,
) -> Result<BTreeMap<String, SetupVerdict>> {
    let code = market.code();
    let tz = market_tz(code)?;
    let mut bars = load_d1_of(canonical, code, SCAN_MONTHS, Some(ids))?;
    if market == MarketId::Kr {
        apply_regular_volume(&mut bars, canonical, code)?;
    }
    let basis = MarketBasis::load(canonical, market, &bars, now_ns)?;
    let floor = setup_money_floor(code);
    let mut out = BTreeMap::new();
    for id in ids {
        let Some(raw) = bars.series.get(id) else {
            out.insert(id.clone(), SetupVerdict::unjudged("NO_LAKE_D1"));
            continue;
        };
        let (view, days) = match instrument_view(id, tz, raw, &bars.sources, &basis) {
            Ok(view) => view,
            Err(why) => {
                let mut verdict = SetupVerdict::unjudged("VIEW_ERROR");
                verdict.detail = Some(why);
                out.insert(id.clone(), verdict);
                continue;
            }
        };
        let Some(t) = days.iter().rposition(|day| *day < session) else {
            out.insert(id.clone(), SetupVerdict::unjudged("NO_BAR_BEFORE_SESSION"));
            continue;
        };
        let kernel = view.kernel_bars();
        let segments = view.segments(stock_data::edge::segments::DEFAULT_GAP_DAYS);
        let from = match judge_window(&segments, t, 0, kernel.len()) {
            Ok(from) => from,
            Err(why) => {
                out.insert(id.clone(), SetupVerdict::unjudged(why.code()));
                continue;
            }
        };
        let unknown: BTreeSet<i32> = bars
            .volume_unknown
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|ts| session_date(tz, *ts).map(date32))
            .collect();
        if days[from..=t].iter().any(|day| unknown.contains(day)) {
            out.insert(id.clone(), SetupVerdict::unjudged("REGULAR_VOLUME_UNKNOWN"));
            continue;
        }
        let window = &kernel[from..=t];
        let window_days = &days[from..=t];
        let hits = setups::scan(window, window_days, floor);
        let verdict = if let Some(hit) = hits.first() {
            SetupVerdict {
                verdict: "SETUP_STOOD",
                cause: "SETUP_STOOD_NOT_DISCOVERED".to_owned(),
                detail: Some(
                    hits.iter()
                        .map(|hit| format!("{}:{}", hit.setup, hit.timing.code()))
                        .collect::<Vec<_>>()
                        .join(","),
                ),
                setup: Some(hit.setup.to_owned()),
                timing: Some(hit.timing.code().to_owned()),
                distance_atr: None,
                missed: None,
            }
        } else {
            let (misses, absent) = setups::scan_explain(window, window_days, floor);
            match nearest(&misses) {
                Some(miss) => SetupVerdict {
                    verdict: "NEAREST_MISS",
                    cause: "NO_SETUP:NEAREST_MISS".to_owned(),
                    detail: Some(format!(
                        "판정 {} — {}·{} 진입선까지 {:.2} ATR, {}",
                        date_label(window_days[window_days.len() - 1]),
                        miss.setup,
                        miss.timing.code(),
                        miss.distance_atr(),
                        miss.reason
                    )),
                    setup: Some(miss.setup.to_owned()),
                    timing: Some(miss.timing.code().to_owned()),
                    distance_atr: Some((miss.distance_atr() * 100.0).round() / 100.0),
                    missed: Some(miss.reason.to_owned()),
                },
                None => SetupVerdict {
                    verdict: "NO_STRUCTURE",
                    cause: "NO_SETUP:NO_STRUCTURE".to_owned(),
                    detail: Some(format!(
                        "판정 {} — 어느 쌍의 구조(베이스·박스·피벗·존)도 서지 않음, 구조 없는 셋업 {}개",
                        date_label(window_days[window_days.len() - 1]),
                        absent.len()
                    )),
                    setup: None,
                    timing: None,
                    distance_atr: None,
                    missed: None,
                },
            }
        };
        out.insert(id.clone(), verdict);
    }
    Ok(out)
}

// ── the run ─────────────────────────────────────────────────────────────────

/// The rows of `market`'s `session` (`Date32`) as of `now_ns`: movers from the canonical lake,
/// stages and causes from `state_dirs` (module doc).
///
/// # Errors
///
/// An unreadable lake partition (bars, corporate-action basis, rankings).
pub fn run(
    canonical: &Path,
    market: MarketId,
    session: i32,
    state_dirs: &[PathBuf],
    now_ns: i64,
) -> Result<CaptureRun> {
    let code = market.code();
    let tz = market_tz(code)?;
    let day = date_of(session).ok_or_else(|| invalid(format!("session {session}")))?;
    let window = session_window(tz, day).map_err(invalid)?;
    let threshold = match market {
        MarketId::Kr => KR_THRESHOLD_PCT,
        MarketId::Us => US_THRESHOLD_PCT,
    };
    let mut run = CaptureRun::default();
    let movers = movers(canonical, market, day, now_ns, threshold, &mut run)?;
    let ids: BTreeSet<String> = movers.keys().cloned().collect();
    let ranked = first_ranked(canonical, market, day)?;
    let facts = read_runtime(state_dirs, code, &date_label(session), &ids, window);
    run.runtime_status.clone_from(&facts.status);
    let runner_seen = facts.seen;
    let runtime_status = if facts.status.is_empty() {
        "NO_RUNTIME_STATE_GIVEN".to_owned()
    } else {
        facts.status.join("; ")
    };
    let (start, end) = window;
    // Pass 1: each mover's row and deepest stage.
    let mut rows: Vec<CaptureRow> = Vec::with_capacity(movers.len());
    for (id, mover) in &movers {
        let mut row = CaptureRow {
            market: code.to_owned(),
            session,
            instrument_id: id.clone(),
            runner_instrument: None,
            prev_close: mover.prev_close,
            close: mover.close,
            change_pct: (mover.change_pct * 100.0).round() / 100.0,
            threshold_pct: threshold,
            bar_source: mover.source.clone(),
            bar_revision: mover.revision,
            first_ranked_at_ns: ranked.get(id).map(|(at, _)| *at),
            first_rank_list: ranked.get(id).map(|(_, list)| list.clone()),
            stage: Stage::None,
            candidate_id: None,
            candidate_at_ns: None,
            watch_at_ns: None,
            entry_at_ns: None,
            entry_intent: None,
            held_lot: None,
            held_since_ns: None,
            cause_code: None,
            cause_detail: None,
            cause_source: None,
            setup_verdict: None,
            nearest_setup: None,
            nearest_timing: None,
            nearest_distance_atr: None,
            nearest_missed: None,
            runner_seen,
            runtime_status: runtime_status.clone(),
            capture_rule: CAPTURE_RULE.to_owned(),
            computed_at_ns: now_ns,
        };
        let lots = facts.lots.get(id).map_or(&[][..], Vec::as_slice);
        let held = lots
            .iter()
            .filter(|lot| {
                lot.entered_at_ns < start
                    && (lot.open_now || lot.closed_at_ns.is_some_and(|closed| closed >= start))
            })
            .min_by_key(|lot| lot.entered_at_ns);
        let entered = lots
            .iter()
            .filter(|lot| (start..end).contains(&lot.entered_at_ns))
            .min_by_key(|lot| lot.entered_at_ns);
        // The A/B row that went deepest: one with a scenario before one without.
        let candidate = facts
            .candidates
            .get(id)
            .and_then(|rows| rows.iter().max_by_key(|c| (c.scenario, -c.first_seen_ns)));
        if let Some(lot) = held {
            row.stage = Stage::Held;
            row.runner_instrument = Some(lot.runner_instrument.clone());
            row.held_lot = Some(lot.lot_id.clone());
            row.held_since_ns = Some(lot.entered_at_ns);
        } else if let Some(lot) = entered {
            row.stage = Stage::Entry;
            row.runner_instrument = Some(lot.runner_instrument.clone());
            row.entry_at_ns = Some(lot.entered_at_ns);
            row.entry_intent = Some(lot.lot_id.clone());
        } else if let Some(candidate) = candidate {
            row.stage = if candidate.scenario {
                Stage::Watch
            } else {
                Stage::Candidate
            };
        } else if facts.names.contains_key(id) {
            row.stage = Stage::Candidate;
        }
        if let Some(candidate) = candidate {
            if row.runner_instrument.is_none() {
                row.runner_instrument = Some(candidate.runner_instrument.clone());
            }
            row.candidate_id = Some(candidate.candidate_id.clone());
            row.candidate_at_ns = Some(candidate.first_seen_ns);
            row.watch_at_ns = candidate.scenario.then_some(candidate.first_seen_ns);
        }
        rows.push(row);
    }
    // The setup verdict for every mover the runner had no candidate of in the session.
    let without: BTreeSet<String> = rows
        .iter()
        .filter(|row| row.stage == Stage::None)
        .map(|row| row.instrument_id.clone())
        .collect();
    let verdicts = if without.is_empty() {
        BTreeMap::new()
    } else {
        setup_verdicts(canonical, market, session, &without, now_ns)?
    };
    // Pass 2: the cause below an entry.
    for mut row in rows {
        let id = row.instrument_id.clone();
        if row.stage >= Stage::Entry {
            run.rows.push(row);
            continue;
        }
        let candidate = facts
            .candidates
            .get(&id)
            .and_then(|rows| rows.iter().max_by_key(|c| (c.scenario, -c.first_seen_ns)));
        if facts.read == 0 {
            row.cause_source = Some("RUNTIME_UNREADABLE".to_owned());
            row.cause_code = Some("RUNTIME_UNREADABLE".to_owned());
            row.cause_detail = Some(runtime_status.clone());
        } else if !runner_seen {
            row.cause_source = Some("RUNNER_NOT_RUNNING".to_owned());
            row.cause_code = Some("RUNNER_NOT_RUNNING".to_owned());
            row.cause_detail = Some(format!(
                "{} 에 그 시장의 후보·진입 기록이 없음",
                date_label(session)
            ));
        } else if let Some(candidate) = candidate {
            row.cause_source = Some("DAY_RECORD".to_owned());
            match &candidate.dropped_to {
                Some(grade) => {
                    row.cause_code = Some(format!("GRADE_DROPPED:{grade}"));
                    row.cause_detail = Some(format!("A·B 후보였다가 그날 {grade} 등급으로 내려감"));
                }
                None => {
                    row.cause_code = Some("AB_NOT_ENTERED".to_owned());
                    row.cause_detail = Some(
                        "A·B 후보였지만 그날 진입 없음(진입하지 않은 이유는 기록하지 않음)"
                            .to_owned(),
                    );
                }
            }
        } else if let Some(grade) = facts.names.get(&id) {
            row.cause_source = Some("DAY_RECORD".to_owned());
            row.cause_code = Some(format!("GRADE_NOT_ADMITTED:{grade}"));
            row.cause_detail = Some(format!("{grade} 등급 후보 — A·B 만 매매"));
        }
        // The setup verdict without a candidate (also beside a not-running cause).
        if row.stage == Stage::None
            && let Some(verdict) = verdicts.get(&id)
        {
            row.setup_verdict = Some(verdict.verdict.to_owned());
            row.nearest_setup.clone_from(&verdict.setup);
            row.nearest_timing.clone_from(&verdict.timing);
            row.nearest_distance_atr = verdict.distance_atr;
            row.nearest_missed.clone_from(&verdict.missed);
            if row.cause_source.is_none() {
                row.cause_source = Some("SETUP_SCAN".to_owned());
                row.cause_code = Some(verdict.cause.clone());
                row.cause_detail.clone_from(&verdict.detail);
            }
        }
        run.rows.push(row);
    }
    Ok(run)
}

// ── the lake ────────────────────────────────────────────────────────────────

/// `market=<M>/date=<session>`.
pub fn partition(market: &str, session: i32) -> String {
    format!("market={market}/date={}", date_label(session))
}

/// The run's rows as one `mover_capture.v1` batch.
///
/// # Errors
///
/// A row the schema refuses.
pub fn batch(run: &CaptureRun) -> Result<RecordBatch> {
    let table = Table::new(mover_capture_schema_v1());
    let mut rows = Vec::with_capacity(run.rows.len());
    for r in &run.rows {
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str(r.market.clone()))?;
        table.set(&mut c, "session", Cell::Date(r.session))?;
        table.set(&mut c, "instrument_id", Cell::Str(r.instrument_id.clone()))?;
        table.set(
            &mut c,
            "runner_instrument",
            Cell::opt_str(r.runner_instrument.clone()),
        )?;
        table.set(&mut c, "prev_close", Cell::F64(r.prev_close))?;
        table.set(&mut c, "close", Cell::F64(r.close))?;
        table.set(&mut c, "change_pct", Cell::F64(r.change_pct))?;
        table.set(&mut c, "threshold_pct", Cell::F64(r.threshold_pct))?;
        table.set(&mut c, "bar_source", Cell::Str(r.bar_source.clone()))?;
        table.set(&mut c, "bar_revision", Cell::I64(r.bar_revision))?;
        table.set(
            &mut c,
            "first_ranked_at_ns",
            Cell::opt_i64(r.first_ranked_at_ns),
        )?;
        table.set(
            &mut c,
            "first_rank_list",
            Cell::opt_str(r.first_rank_list.clone()),
        )?;
        table.set(&mut c, "stage", Cell::Str(r.stage.code().to_owned()))?;
        table.set(
            &mut c,
            "candidate_id",
            Cell::opt_str(r.candidate_id.clone()),
        )?;
        table.set(&mut c, "candidate_at_ns", Cell::opt_i64(r.candidate_at_ns))?;
        table.set(&mut c, "watch_at_ns", Cell::opt_i64(r.watch_at_ns))?;
        table.set(&mut c, "entry_at_ns", Cell::opt_i64(r.entry_at_ns))?;
        table.set(
            &mut c,
            "entry_intent",
            Cell::opt_str(r.entry_intent.clone()),
        )?;
        table.set(&mut c, "held_lot", Cell::opt_str(r.held_lot.clone()))?;
        table.set(&mut c, "held_since_ns", Cell::opt_i64(r.held_since_ns))?;
        table.set(&mut c, "cause_code", Cell::opt_str(r.cause_code.clone()))?;
        table.set(
            &mut c,
            "cause_detail",
            Cell::opt_str(r.cause_detail.clone()),
        )?;
        table.set(
            &mut c,
            "cause_source",
            Cell::opt_str(r.cause_source.clone()),
        )?;
        table.set(
            &mut c,
            "setup_verdict",
            Cell::opt_str(r.setup_verdict.clone()),
        )?;
        table.set(
            &mut c,
            "nearest_setup",
            Cell::opt_str(r.nearest_setup.clone()),
        )?;
        table.set(
            &mut c,
            "nearest_timing",
            Cell::opt_str(r.nearest_timing.clone()),
        )?;
        table.set(
            &mut c,
            "nearest_distance_atr",
            Cell::opt_f64(r.nearest_distance_atr),
        )?;
        table.set(
            &mut c,
            "nearest_missed",
            Cell::opt_str(r.nearest_missed.clone()),
        )?;
        table.set(&mut c, "runner_seen", Cell::Bool(r.runner_seen))?;
        table.set(
            &mut c,
            "runtime_status",
            Cell::Str(r.runtime_status.clone()),
        )?;
        table.set(&mut c, "capture_rule", Cell::Str(r.capture_rule.clone()))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(r.computed_at_ns))?;
        rows.push(c);
    }
    table.batch(&rows)
}

/// Commits the run to `market=<M>/date=<session>` of the analysis lake (unchanged content, clock
/// aside, writes nothing).
///
/// # Errors
///
/// The lake refused the commit.
pub fn commit(lake: &Path, market: &str, session: i32, run: &CaptureRun) -> Result<CommitReport> {
    let mut revisions: Vec<String> = run
        .runtime_status
        .iter()
        .map(|status| format!("runtime:{status}"))
        .collect();
    revisions.push(format!("rule:{CAPTURE_RULE}"));
    commit_one(
        lake,
        MOVER_CAPTURE_DATASET,
        MOVER_CAPTURE_V1,
        &partition(market, session),
        batch(run)?,
        &["instrument_id"],
        &revisions,
    )
}

/// The rows of one batch.
///
/// # Errors
///
/// A column the contract does not have, or a stage code it does not know.
pub fn rows_of(batch: &RecordBatch) -> Result<Vec<CaptureRow>> {
    let s = |name: &str| column::<StringArray>(batch, name);
    let i64s = |name: &str| column::<Int64Array>(batch, name);
    let f64s = |name: &str| column::<Float64Array>(batch, name);
    let (market, instrument, runner, source, list) = (
        s("market")?,
        s("instrument_id")?,
        s("runner_instrument")?,
        s("bar_source")?,
        s("first_rank_list")?,
    );
    let (stage, candidate, intent, lot) = (
        s("stage")?,
        s("candidate_id")?,
        s("entry_intent")?,
        s("held_lot")?,
    );
    let (cause, detail, cause_source, verdict) = (
        s("cause_code")?,
        s("cause_detail")?,
        s("cause_source")?,
        s("setup_verdict")?,
    );
    let (near_setup, near_timing, near_missed, status, rule) = (
        s("nearest_setup")?,
        s("nearest_timing")?,
        s("nearest_missed")?,
        s("runtime_status")?,
        s("capture_rule")?,
    );
    let session = column::<Date32Array>(batch, "session")?;
    let (prev, close, change, threshold, distance) = (
        f64s("prev_close")?,
        f64s("close")?,
        f64s("change_pct")?,
        f64s("threshold_pct")?,
        f64s("nearest_distance_atr")?,
    );
    let (revision, ranked, candidate_at, watch_at, entry_at, held_since, computed) = (
        i64s("bar_revision")?,
        i64s("first_ranked_at_ns")?,
        i64s("candidate_at_ns")?,
        i64s("watch_at_ns")?,
        i64s("entry_at_ns")?,
        i64s("held_since_ns")?,
        i64s("computed_at_ns")?,
    );
    let seen = column::<BooleanArray>(batch, "runner_seen")?;
    let text = |array: &StringArray, i: usize| opt_str(array, i).map(str::to_owned);
    let mut out = Vec::with_capacity(batch.num_rows());
    for i in 0..batch.num_rows() {
        out.push(CaptureRow {
            market: market.value(i).to_owned(),
            session: session.value(i),
            instrument_id: instrument.value(i).to_owned(),
            runner_instrument: text(runner, i),
            prev_close: prev.value(i),
            close: close.value(i),
            change_pct: change.value(i),
            threshold_pct: threshold.value(i),
            bar_source: source.value(i).to_owned(),
            bar_revision: revision.value(i),
            first_ranked_at_ns: opt_i64(ranked, i),
            first_rank_list: text(list, i),
            stage: Stage::from_code(stage.value(i))
                .ok_or_else(|| invalid(format!("mover_capture stage {:?}", stage.value(i))))?,
            candidate_id: text(candidate, i),
            candidate_at_ns: opt_i64(candidate_at, i),
            watch_at_ns: opt_i64(watch_at, i),
            entry_at_ns: opt_i64(entry_at, i),
            entry_intent: text(intent, i),
            held_lot: text(lot, i),
            held_since_ns: opt_i64(held_since, i),
            cause_code: text(cause, i),
            cause_detail: text(detail, i),
            cause_source: text(cause_source, i),
            setup_verdict: text(verdict, i),
            nearest_setup: text(near_setup, i),
            nearest_timing: text(near_timing, i),
            nearest_distance_atr: opt_f64(distance, i),
            nearest_missed: text(near_missed, i),
            runner_seen: seen.value(i),
            runtime_status: status.value(i).to_owned(),
            capture_rule: rule.value(i).to_owned(),
            computed_at_ns: computed.value(i),
        });
    }
    Ok(out)
}

/// The committed rows of `market`'s `session`, or `None` when the session was never captured.
///
/// # Errors
///
/// An unreadable partition or a row off the contract.
pub fn read_session(lake: &Path, market: &str, session: i32) -> Result<Option<Vec<CaptureRow>>> {
    let Some((_, batches)) =
        crate::ingest::read_committed(lake, MOVER_CAPTURE_DATASET, &partition(market, session))?
    else {
        return Ok(None);
    };
    let mut out = Vec::new();
    for batch in &batches {
        out.extend(rows_of(batch)?);
    }
    Ok(Some(out))
}

/// The committed sessions of `market` from `from` through `to` (`Date32`), each with its rows; a
/// session never captured is left out.
///
/// # Errors
///
/// As [`read_session`].
pub fn read_range(
    lake: &Path,
    market: &str,
    from: i32,
    to: i32,
) -> Result<Vec<(NaiveDate, Vec<CaptureRow>)>> {
    let dir = lake
        .join(MOVER_CAPTURE_DATASET)
        .join(format!("market={market}"));
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut days: Vec<i32> = entries
        .filter_map(std::result::Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name();
            let date = name.to_str()?.strip_prefix("date=")?;
            crate::time::parse_date(date).ok()
        })
        .filter(|day| (from..=to).contains(day))
        .collect();
    days.sort_unstable();
    let mut out = Vec::new();
    for day in days {
        if let Some(rows) = read_session(lake, market, day)?
            && let Some(date) = date_of(day)
        {
            out.push((date, rows));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_are_ordered_and_coded() {
        assert!(Stage::None < Stage::Candidate);
        assert!(Stage::Candidate < Stage::Watch);
        assert!(Stage::Watch < Stage::Entry);
        assert!(Stage::Entry < Stage::Held);
        for stage in [
            Stage::None,
            Stage::Candidate,
            Stage::Watch,
            Stage::Entry,
            Stage::Held,
        ] {
            assert_eq!(Stage::from_code(stage.code()), Some(stage));
        }
    }

    #[test]
    fn runner_ids_and_lot_ids_read_back_to_the_lake_ticker_and_the_entry() {
        assert_eq!(ticker_of("KRX:005930"), "005930");
        assert_eq!(ticker_of("XNYS:BRK/B"), "BRK.B");
        assert_eq!(ticker_of("AAPL"), "AAPL");
        assert_eq!(
            entry_of_lot(
                "lot:starter:TNL:S04_SWING_BREAKOUT@1.8.0:D1_SETUP_A6_DONCHIAN_20_T2:DAYS:1@1792604428795396900#US-PAPER-1"
            ),
            Some(1_792_604_428_795_396_900)
        );
        assert_eq!(
            entry_of_lot("lot:068270:HUMAN_MANUAL@1.0.0:CMD-adopt_1:DAYS:1@1792554168000000000"),
            Some(1_792_554_168_000_000_000)
        );
        assert_eq!(entry_of_lot("lot:no-instant#KR-PAPER-1"), None);
    }

    #[test]
    fn a_batch_reads_back_row_for_row() {
        let row = CaptureRow {
            market: "KR".into(),
            session: 20_374,
            instrument_id: "001210".into(),
            runner_instrument: Some("KRX:001210".into()),
            prev_close: 8_520.0,
            close: 11_070.0,
            change_pct: 29.93,
            threshold_pct: KR_THRESHOLD_PCT,
            bar_source: "krx_openapi".into(),
            bar_revision: 1,
            first_ranked_at_ns: Some(1),
            first_rank_list: Some("FLUCT".into()),
            stage: Stage::Watch,
            candidate_id: Some("KRX:001210:S03S@1.2.0:B2:DAYS:1".into()),
            candidate_at_ns: Some(10),
            watch_at_ns: Some(20),
            entry_at_ns: None,
            entry_intent: None,
            held_lot: None,
            held_since_ns: None,
            cause_code: Some("AB_NOT_ENTERED".into()),
            cause_detail: Some("x".into()),
            cause_source: Some("DAY_RECORD".into()),
            setup_verdict: None,
            nearest_setup: None,
            nearest_timing: None,
            nearest_distance_atr: None,
            nearest_missed: None,
            runner_seen: true,
            runtime_status: "x: OK".into(),
            capture_rule: CAPTURE_RULE.into(),
            computed_at_ns: 99,
        };
        let run = CaptureRun {
            rows: vec![row.clone()],
            ..CaptureRun::default()
        };
        assert_eq!(rows_of(&batch(&run).unwrap()).unwrap(), vec![row]);
    }

    #[test]
    fn a_session_is_its_market_local_day() {
        let tz = market_tz("KR").unwrap();
        let day = NaiveDate::from_ymd_opt(2026, 10, 13).unwrap();
        let (start, end) = session_window(tz, day).unwrap();
        assert_eq!(end - start, 86_400_000_000_000);
        // 2026-10-13 00:00 KST = 2026-10-12 15:00 UTC.
        assert_eq!(start, 1_791_817_200_000_000_000);
    }
}
