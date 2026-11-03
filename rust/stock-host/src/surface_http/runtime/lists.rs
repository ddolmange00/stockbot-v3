//! `ui.lists.v1` — `GET /api/v1/lists?market=KR|US` (`plan/impl/DESK-1018.md` §3.7, contract C9;
//! f1 2026-10-18): the desk's three lists in one read — the owner's interest list on top, then the
//! runner's watch list and today's candidate list, and today's moves between them. Read on
//! request through the §16 read-only opener, one deferred read per database, every Shadow
//! deployment of the market.
//!
//! | block | source |
//! |---|---|
//! | `interest` | the owner's interest list — the desk's own ledger (`data/state/desk_interest.sqlite`, [`interest_list::read`], C10), in the owner's order; `ledger.status` `OK` · `MISSING` (nothing ever added) · `UNREADABLE` (its items `null` with why — never an empty list) |
//! | `watch` · `candidate` | the runner's own list rule ([`candidate_lists::place`], FLOW-1018 §1-3) over its open candidates as `runtime.sqlite` keeps them (`candidate_record` `SCENARIO_READY`, each restored by the registry's own reader): watch = entry `WATCH`, or `ARMED` in an earlier session; candidate = `TRIGGERED` · `ORDER_PENDING`, or `ARMED` in today's session (`sector_context::today_bounds` on the deployment's calendar). Generation 29 keeps no list table (`runner_candidate_lists` dropped, FIX-1025 B7): the lists are this rule applied on the read, the rule the runner published by |
//! | a row's card | the runner's day record of the candidate (`candidate_day` of the market's latest session, keyed `(instrument, ID@VERSION)` — the runner's own restart rule): setup, grade `A`/`B` (its latest — a fall to C or D, `last_grade`, or a grade outside the runner's entry grades `runner.entry_grades` is `null` with why: no candidate grade shown), `C` · `P` · `S` · `w` in ppm, the session and when it was last written (`card_session`, `card_updated_at`; `score_basis = CANDIDATE_DAY`). A C/D card is no row of that table — the row says so (C/D grades are not shown on the desk, owner 2026-10-25) |
//! | a row's coordinates | the candidate record's scenario (entry `E`, structure floor `X`, stop `H`, expiry) and their distance to the desk's mark in bp ([`super::display::Display::distance`]: the collector's live quote, the sweep, the dated daily close) |
//! | `first_filter` | the junk filter's verdict on the row's instrument now ([`junk_screen`]: the runner's judge on the latest completed session's daily bar, read by [`candidate_lists::first_filter`]) — `PASS` (rules not judged counted), `UNJUDGED` with why; a rule holding takes the row off both lists (display only — the candidate keeps its life) |
//! | `since` · `last_step_at` | the record keeps its last entry step only, and a wait that stays steps it too (the scan's every evaluation), so `since` is read off the instants that do not drift: a watch entry = its scenario's readiness, where the entry begins at `WATCH` (`SCENARIO_READY` — a candidate back on watch after a refused or unfilled entry keeps it: the return is not kept); an arm moved back = the close of the session it was last judged in (`SESSION_CLOSE`, [`demoted_at`] — `null` with why when that judgement was outside a session); a candidate-list row = the runner's arm instant when that arm was judged inside today's session (`CANDIDATE_ARMED` — `alert_event`, FIX-1025 E10: by the list rule the promotion is that instant, [`promoted_at`]), else `null` with why (an arm judged outside the session went on at its first evaluation in it, which nothing keeps). `last_step_at` = the record's last entry step (a trigger or an order is a real move; a watch or an arm, its latest evaluation) |
//! | `moves` | today's moves (from the market-local midnight on, [`Day::moves_from`]), derived from those instants, never stored ([`moves_onto`]): `WATCH_ADDED` (a scenario ready today), `PROMOTED` (an arm judged in today's session, at the arm — `CANDIDATE_ARMED`), `DEMOTED` (an arm judged in a session that closed today, at the close), `DROPPED` (closed today — `LISTS_CANDIDATE_CLOSED{terminal=…}` at the close; or the entry filled today — `LISTS_LOT_OPENED`, at the fill's step), each with `at_basis`; newest first, every one: the answer carries `moves: []` and `moves_paged {total, snapshot}`, and `GET /api/v1/lists/moves` serves them in pages ([`take_moves`], [`moves_page`]; 2026-10-27 — they were cut at 200) |
//! | `on` of an interest item | which of the lists hold the symbol and whether a lot holds shares of it (`position_state` not `CLOSED` with a quantity — `position_row`'s held rule), in `WATCH` · `CANDIDATE` · `HELD` order |
//! | `latest_alert` | the alert centre's own feed as it last served it ([`super::alert_feed::feed_as_served`] — the kept `ui.alert_feed.v1` answer, else built once): the symbol's group with the newest `last_at` — its kind, tier and instant |
//! | `flags` (KR) | the runner's designation reader ([`crate::composition::runner_inputs::LakeInputs::designation`] over the `LakeInputs` the 종합 tab already holds — `analysis::observed_tags::designations`), fresh from the latest completed KR session as the universe gate reads it ([`crate::composition::universe_gate::completed_session`]); US: not applicable by market |
//! | `quote` | the map sweep's KIS quote (`live_sweep.v1.sqlite`, [`intraday::read_for`]) — price and KIS's change rate against the previous close, judged for today's session and the sweep's staleness by the portfolio panel's own rule ([`portfolio_risk::Live::today`]); a symbol the sweep does not cover falls back to the desk's mark ([`super::display::Book::mark_of_symbol`]: the collector's live quote, else the last completed daily close — a real, dated price, its date in the source), its change blank with why |
//! | `latest_news` | the newest filing the alert centre's rules read for the symbol in its window (KR DART list `title_kept`, US SEC `sec_kept` or adverse — [`super::alert_feed::newest_filings`]); symbol news has no batch source (`gaps`) |
//! | `next_event` | the published `ui.calendar.v1` — the symbol's earliest `EARNINGS` row dated today or later (KR the periodic-report pattern, US the earnings calendar) |
//!
//! Order: watch and candidate rows by `since` newest first, then the candidate id; interest in the
//! owner's order; one row per candidate (two packages may list one instrument — the desk groups).
//! The candidate list carries the rows near their line in full and counts the rest
//! ([`super::focus`]).
//!
//! Every list reason is an owner `lists` code of the reason registry
//! (`rust/stock-reasons/registry/lists.toml`), spelled as the runner's list rule states it; a blank
//! cell carries a `blank::*` reason whose `text` is the registry's sentence and whose `cause` is the
//! code itself, and a move's `reason` (and a row's `list_reason`) is `{code, text, args}`. A code the
//! registry does not hold is said so and counted in `row_defects`.
//!
//! Nothing here is a judgement: no score, grade or rank of its own — the grades and scores are the
//! runner's day record, the lists its rule, the alerts the feed's, the flags the runner's reader's.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_data::calendar::MarketCalendar;
use stock_data::kr_status::{Block, Designation, Notice};
use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::{self, StoredCandidateDay};
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry};

use super::display::{Book, Display};
use super::portfolio_risk::{self, Live};
use super::read::{self, Defect, InstrumentMap};
use super::{
    Answer, NANOS_PER_MICRO, Opened, Refused, RuntimeConfig, at_ns, check_market, local_date,
    named, open_all, sql_refused,
};
use crate::composition::candidate_lists::{self, FirstFilter, List};
use crate::composition::plan::EntryGrades;
use crate::composition::runner_inputs::DesignationReading;
use crate::surface_http::atlas::intraday::{self, SweepSnapshot};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::interest_list::{self, Ledger};
use crate::surface_http::materializer::{Model, Store};

/// `ui.lists.v1`.
pub const LISTS_MODEL: &str = "ui.lists.v1";
/// `ui.lists_moves.v1` — one page of a market's list moves ([`moves_page`]).
pub const LISTS_MOVES: &str = "ui.lists_moves.v1";
/// The lists an interest item can be on, in the order `on` states them.
pub const ON_ORDER: [&str; 3] = ["WATCH", "CANDIDATE", "HELD"];

// ── reasons ─────────────────────────────────────────────────────────────────

/// The registry's words of a junk-filter code a first-filter reason names (`why=JUNK_RUN_NOT_READ`,
/// `rule=JUNK_AUDIT` — owner `junk`); `ALL_RULES_UNJUDGED` is the filter's own (every rule
/// unjudged, no run cause).
pub(crate) fn junk_words(code: &str) -> String {
    if code == "ALL_RULES_UNJUDGED" {
        return "여덟 규칙 모두 판정하지 못함".to_string();
    }
    stock_reasons::Owner::from_id("junk")
        .and_then(|owner| stock_reasons::Reason::parse(owner, code))
        .map_or_else(
            || format!("잡주 거르개 사유 {code} — 사유 사전에 이 사유의 말이 없음"),
            |reason| {
                let ko = reason.ko();
                ko.strip_prefix("잡주 거르개 — ").unwrap_or(ko).to_string()
            },
        )
}

/// The registry owners a closed candidate's terminal reason is looked up under, in order.
const TERMINAL_OWNERS: [&str; 4] = ["candidate", "entry", "no_trade", "scenario"];

/// The registry's words of a candidate-machine terminal reason (`THESIS_INVALIDATED` …).
fn terminal_words(code: &str) -> String {
    TERMINAL_OWNERS
        .iter()
        .find_map(|owner| {
            stock_reasons::Owner::from_id(owner)
                .and_then(|owner| stock_reasons::Reason::parse(owner, code))
        })
        .map_or_else(
            || format!("종결 사유 {code} — 사유 사전에 이 종결 사유의 말이 없음"),
            |reason| reason.ko().to_string(),
        )
}

/// A lists reason in its text form (`CODE` or `CODE{arg=…}`, as the runner's list rule states it,
/// [`candidate_lists`]) read against the registry: the reason and its sentence with its arguments
/// in words — a closed candidate's terminal reason (`terminal=`), the first filter's cause
/// (`why=`), the rule that held (`rule=`) and how many rules went unjudged (`unjudged=`). `Err` =
/// the sentence saying the code is not registered.
pub fn lists_reason(text: &str) -> Result<(stock_reasons::ReasonRef, String), String> {
    let owner = stock_reasons::Owner::from_id(candidate_lists::REASON_OWNER)
        .ok_or_else(|| "사유 사전에 워치 · 후보 목록 사유 묶음(lists)이 없음".to_string())?;
    let reason = stock_reasons::ReasonRef::parse_text(owner, text)
        .ok_or_else(|| format!("사유 사전에 없는 목록 사유 {text}"))?;
    let mut words = reason.reason.ko().to_string();
    let arg = |name: &str| {
        reason.args.get(name).and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
    };
    if let Some(terminal) = arg("terminal") {
        words = format!("{words} — {}", terminal_words(&terminal));
    }
    if let Some(why) = arg("why") {
        words = format!("{words} — {}", junk_words(&why));
    }
    if let Some(rule) = arg("rule") {
        words = format!("{words} — {}", junk_words(&rule));
    }
    if let Some(n) = arg("unjudged") {
        words = format!("{words} — 판정 못 한 규칙 {n}개");
    }
    Ok((reason, words))
}

/// The `blank::*` reason of a cell blank for the lists code `text`: the kind follows the registry
/// row (a data gap or a rule not judged is `NOT_READY`, a contract fault `UNJUDGEABLE`, anything
/// else `NOT_APPLICABLE`), its `text` is the registry's sentence and its `cause` the code
/// (`{owner, code, args}`). A code the registry does not hold is `UNJUDGEABLE` saying so, and a
/// [`Defect`] of `key`.
pub fn reason_blank(text: &str, key: &str, defects: &mut Vec<Defect>) -> Value {
    match lists_reason(text) {
        Ok((reason, words)) => {
            let code = reason.reason.code();
            let mut out = match reason.reason.kind() {
                stock_reasons::Kind::DataGap | stock_reasons::Kind::Unjudged => {
                    blank::not_ready(words, None, None, "")
                }
                stock_reasons::Kind::Fault => {
                    blank::unjudgeable(words, "candidate_record", "계약 위반")
                }
                _ => blank::not_applicable(words),
            };
            if let Value::Object(map) = &mut out {
                map.insert(
                    "cause".into(),
                    serde_json::to_value(&reason)
                        .unwrap_or_else(|_| json!({"owner": "lists", "code": code})),
                );
            }
            out
        }
        Err(why) => {
            defects.push(Defect {
                table: "candidate_record",
                key: key.to_string(),
                reason: why.clone(),
            });
            let mut out = blank::unjudgeable(why, "stock-reasons lists", "미등록 코드");
            if let Value::Object(map) = &mut out {
                map.insert(
                    "cause".into(),
                    json!({"owner": "lists", "code": text, "args": {}}),
                );
            }
            out
        }
    }
}

/// A move's (or a row's list) `reason`: `{code, text, args}` from the registry, or the code with
/// the sentence that it is not registered (and a [`Defect`]).
fn move_reason(text: &str, key: &str, defects: &mut Vec<Defect>) -> Value {
    match lists_reason(text) {
        Ok((reason, words)) => {
            json!({"code": reason.reason.code(), "text": words, "args": reason.args})
        }
        Err(why) => {
            defects.push(Defect {
                table: "candidate_record",
                key: key.to_string(),
                reason: why.clone(),
            });
            json!({"code": text, "text": why, "args": {}})
        }
    }
}

// ── the runner's lists ───────────────────────────────────────────────────────

/// One watch or candidate row before the per-symbol columns are put on it.
#[derive(Clone, Debug)]
pub struct ListRow {
    /// `WATCH` or `CANDIDATE`.
    pub list: &'static str,
    /// Its place in the list, newest first: `since` (module doc, "since"), else the record's last
    /// entry step, else its scenario's readiness.
    pub order_ns: i64,
    /// The candidate.
    pub candidate_id: String,
    /// Its venue symbol, when the deployment names it in the row's market.
    pub symbol: Option<String>,
    /// The row's cells.
    pub row: Map<String, Value>,
}

/// One list move of today (module doc, "moves"): `(at, candidate, kind, json)`.
pub type Move = (i64, String, String, Value);

/// What the deployments' runner stores gave for one market.
#[derive(Debug, Default)]
pub struct Runner {
    /// The watch and candidate rows, `since` newest first.
    pub rows: Vec<ListRow>,
    /// Today's moves, newest first.
    pub moves: Vec<Move>,
    /// Whether today's start was told (`false` = no move could be chosen).
    pub moves_known: bool,
    /// Venue symbols a lot holds shares of.
    pub held: BTreeSet<String>,
    /// The newest instant the rows' steps and the day records were written at.
    pub newest_ns: Option<i64>,
    /// Rows that did not read, and codes the registry does not hold.
    pub defects: Vec<Defect>,
}

impl Runner {
    /// The venue symbols on `list`.
    pub fn symbols_on(&self, list: &str) -> BTreeSet<String> {
        self.rows
            .iter()
            .filter(|r| r.list == list)
            .filter_map(|r| r.symbol.clone())
            .collect()
    }
}

/// Which lists hold `symbol` (`ON_ORDER`): the runner's watch and candidate lists by their venue
/// symbols, `HELD` when a lot holds shares of it.
pub fn on_lists(
    symbol: &str,
    watch: &BTreeSet<String>,
    candidate: &BTreeSet<String>,
    held: &BTreeSet<String>,
) -> Vec<&'static str> {
    ON_ORDER
        .iter()
        .zip([watch, candidate, held])
        .filter(|(_, set)| set.contains(symbol))
        .map(|(code, _)| *code)
        .collect()
}

/// The session facts a placement reads (module doc, "watch · candidate").
#[derive(Clone)]
pub struct Day {
    /// The read's instant.
    pub now_ns: i64,
    /// Today's regular session `(open, close)` on the deployment's calendar
    /// (`sector_context::today_bounds`, the runner's own bounds; `None` = none today, or the
    /// calendar does not read).
    pub session: Option<(i64, i64)>,
    /// Moves from this instant on are read (`None` = it could not be told): the lists read
    /// today's, from the market-local midnight; the alert feed its window's ([`Day::moving_from`]).
    pub moves_from: Option<i64>,
    market: MarketId,
    calendar: Option<Arc<dyn MarketCalendar + Send + Sync>>,
}

impl Day {
    /// The regular session `(open, close)` of the market-local day of `at_ns` on the deployment's
    /// calendar, by the runner's own bounds (`None` = no session that day, or no calendar).
    pub fn session_of(&self, at_ns: i64) -> Option<(i64, i64)> {
        let calendar = self.calendar.as_deref()?;
        stock_features::sector_context::today_bounds(calendar, self.market, at_ns)
    }

    /// The deployment's calendar the day was read on (`None` = it does not read): what a value
    /// read through [`Day::session_of`] was read on (the alert feed's kept moves).
    pub(crate) fn calendar(&self) -> Option<&Arc<dyn MarketCalendar + Send + Sync>> {
        self.calendar.as_ref()
    }

    /// The same day with its moves read from `from` on (the alert feed's window).
    #[must_use]
    pub fn moving_from(mut self, from: i64) -> Day {
        self.moves_from = Some(from);
        self
    }

    /// Whether the runner's rule had an `ARMED` record whose last step is `step` on the candidate
    /// list at `at_ns` ([`candidate_lists::place`]: `at_ns` before its day's close, the step at or
    /// after that day's open).
    fn armed_listed(&self, step: Option<i64>, at_ns: i64) -> bool {
        self.session_of(at_ns)
            .is_some_and(|(open, close)| at_ns < close && step.is_some_and(|s| s >= open))
    }
}

/// The session facts of `market` at `now_ns` from the deployment's calendar (`config`), and why
/// the calendar does not read when it does not.
pub fn day_of(config: &RuntimeConfig, market: &str, now_ns: i64) -> (Day, Option<String>) {
    let id = market_id(market);
    let moves_from = local_date(market, now_ns)
        .and_then(|day| NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok())
        .and_then(|day| portfolio_risk::midnight_ns(day, id));
    let calendar = crate::surface_http::outlook::shadow(config).and_then(|(shadow, _)| {
        shadow
            .market_calendar(id)
            .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))
    });
    let (session, why) = match &calendar {
        Ok(calendar) => (
            stock_features::sector_context::today_bounds(calendar.as_ref(), id, now_ns),
            None,
        ),
        Err(why) => (None, Some(why.clone())),
    };
    (
        Day {
            now_ns,
            session,
            moves_from,
            market: id,
            calendar: calendar.ok(),
        },
        why,
    )
}

fn market_id(market: &str) -> MarketId {
    if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    }
}

/// Where an open candidate record is, by the runner's own list rule ([`candidate_lists::place`])
/// over the record the registry's own reader restores from its row (`Err` = it does not restore).
pub fn place_wire(
    wire: &CandidateRecordWire,
    session: Option<(i64, i64)>,
    now_ns: i64,
) -> Result<Result<(List, &'static str), String>, String> {
    place_restored(&restore_wire(wire)?, wire, session, now_ns)
}

/// The registry's own reader of `wire` — what [`place_wire`] places (a reader that keeps the
/// record restores it once: the alert feed).
pub(crate) fn restore_wire(wire: &CandidateRecordWire) -> Result<CandidateRegistry, String> {
    CandidateRegistry::restore(vec![wire.clone()])
        .map_err(|error| format!("후보 기록을 후보 기계로 다시 세우지 못함 — {error}"))
}

/// [`place_wire`] of `wire` as [`restore_wire`] restored it into `registry`.
pub(crate) fn place_restored(
    registry: &CandidateRegistry,
    wire: &CandidateRecordWire,
    session: Option<(i64, i64)>,
    now_ns: i64,
) -> Result<Result<(List, &'static str), String>, String> {
    let record = registry
        .get(&wire.id)
        .ok_or_else(|| "다시 세운 후보 기계에 이 후보가 없음".to_string())?;
    Ok(candidate_lists::place(record, session, now_ns))
}

/// The list a candidate was on when it left both at `at_ns` (closed, or its lot opened), by the
/// same rule over its last entry state: `TRIGGERED` · `ORDER_PENDING` · `ACTIVE` (the order
/// filled) and an arm judged in the session of `at_ns` = the candidate list, else the watch list.
/// `None` = never listed (no entry state: it closed before its scenario was ready).
pub(crate) fn left_from(wire: &CandidateRecordWire, day: &Day, at_ns: i64) -> Option<&'static str> {
    use stock_domain::entry::EntryState;
    match wire.entry? {
        EntryState::Triggered | EntryState::OrderPending | EntryState::Active => {
            Some(List::Candidate.code())
        }
        EntryState::Armed => Some(if day.armed_listed(wire.last_step_at_ns, at_ns) {
            List::Candidate.code()
        } else {
            List::Watch.code()
        }),
        EntryState::Watch => Some(List::Watch.code()),
    }
}

/// One list move: `(at, kind, (from, to), at_basis)`.
pub(crate) type Moved = (
    i64,
    &'static str,
    (&'static str, &'static str),
    &'static str,
);

/// When a candidate-list row went onto today's list (module doc, "since"): the runner's arm
/// instant `armed_at` (`alert_event` `CANDIDATE_ARMED`, FIX-1025 E10) when that arm was judged
/// inside today's session — the list rule places such an arm on the candidate list from that
/// instant ([`candidate_lists::place`]). `None` for an arm judged outside the session (it went on
/// at its first evaluation in the session, which nothing keeps), no arm written, or no session.
fn promoted_at(list: List, day: &Day, armed_at: Option<i64>) -> Option<i64> {
    let (open, close) = day.session?;
    armed_at.filter(|at| list == List::Candidate && *at >= open && *at < close)
}

/// The moves onto and between the lists a placed candidate made from `day.moves_from` on, from
/// the record's instants that do not drift (module doc, "moves"): the record keeps its last entry
/// step only, and a wait that stays steps it too (the scan's every evaluation). What is kept: the
/// scenario's readiness, where the entry begins at `WATCH` (`WATCH_ADDED`, `SCENARIO_READY`), the
/// runner's arm judged in today's session (`PROMOTED`, `CANDIDATE_ARMED` — [`promoted_at`] over
/// `armed_at`, the runner's written arm instant), and the close of the session an arm was last
/// judged in, when that session has closed (`DEMOTED`, `SESSION_CLOSE` — [`demoted_at`]).
pub(crate) fn moves_onto(
    wire: &CandidateRecordWire,
    (list, why): (List, &'static str),
    day: &Day,
    armed_at: Option<i64>,
) -> Vec<Moved> {
    let Some(from) = day.moves_from else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(at) = wire.ready_at_ns.filter(|at| *at >= from) {
        out.push((
            at,
            "WATCH_ADDED",
            ("NONE", List::Watch.code()),
            "SCENARIO_READY",
        ));
    }
    if let Some(at) = promoted_at(list, day, armed_at).filter(|at| *at >= from) {
        out.push((
            at,
            "PROMOTED",
            (List::Watch.code(), List::Candidate.code()),
            "CANDIDATE_ARMED",
        ));
    }
    if (list, why) == (List::Watch, "LISTS_SESSION_PASSED")
        && let Some(at) = demoted_at(wire, day).filter(|at| *at >= from)
    {
        out.push((
            at,
            "DEMOTED",
            (List::Candidate.code(), List::Watch.code()),
            "SESSION_CLOSE",
        ));
    }
    out
}

/// When an arm the runner's rule now places on the watch list left the candidate list: the close
/// of the session its last step was judged in, when that step was inside the session (an `ARMED`
/// record judged in a session is on the candidate list until its close,
/// [`candidate_lists::place`]) and that close has passed. `None` = its last step was outside a
/// session (since that step it was never on the candidate list), or no calendar.
fn demoted_at(wire: &CandidateRecordWire, day: &Day) -> Option<i64> {
    let step = wire.last_step_at_ns?;
    let (open, close) = day.session_of(step)?;
    (step >= open && step < close && close <= day.now_ns).then_some(close)
}

/// One `candidate_day` row keyed as the runner writes it: `(instrument id, ID@VERSION)`.
type DayKey = (String, String);

fn day_key(wire: &CandidateRecordWire, instrument_id: &str) -> DayKey {
    (
        instrument_id.to_string(),
        format!("{}@{}", wire.id.strategy_id(), wire.id.strategy_version()),
    )
}

/// One list row (module doc): the candidate's record, its scenario's levels and their distance to
/// the mark ([`Book`]), the day record's grade and scores, its first-filter screen.
#[allow(clippy::too_many_arguments)]
fn list_row(
    candidate: &read::Candidate,
    (list, why): (List, &'static str),
    screen: &FirstFilter,
    day_row: Option<&StoredCandidateDay>,
    (day, market, card_session, armed_at): (&Day, &str, Option<&str>, Option<i64>),
    marks: Display<'_>,
    (instruments, admitted): (&InstrumentMap, &EntryGrades),
    names: &NameIndex,
    defects: &mut Vec<Defect>,
) -> ListRow {
    let wire = &candidate.record;
    let key = wire.id.as_str().to_string();
    let symbol = instruments
        .symbol(&candidate.instrument_id)
        .filter(|_| instruments.market(&candidate.instrument_id) == Some(market))
        .map(str::to_string);
    let (name, name_reason) = named(names, Some(market), symbol.as_deref());
    let record_row = super::candidate_row(candidate, instruments, None, names);
    let distance = marks.distance(&record_row);
    let scenario = &record_row["scenario"];
    // Since when it is on this list, from the instants that do not drift (module doc, "since"):
    // the scenario's readiness for a watch entry, the close of the session an arm was last judged
    // in for an arm moved back, the runner's arm judged in today's session for a candidate row.
    let (since_ns, since_basis) = match (list, why) {
        (List::Watch, "LISTS_SESSION_PASSED") => (demoted_at(wire, day), "SESSION_CLOSE"),
        (List::Watch, _) => (wire.ready_at_ns, "SCENARIO_READY"),
        (List::Candidate, _) => (promoted_at(list, day, armed_at), "CANDIDATE_ARMED"),
    };
    let card = day_row.map(|d| &d.row);
    // Its latest grade (a fall to C or D after the A/B row is `last_grade`), shown only inside the
    // runner's entry grades: a grade outside them is no candidate grade (2026-10-26).
    let latest_grade = day_row.map(|d| d.last_grade.clone().unwrap_or_else(|| d.row.grade.clone()));
    let shown_grade = latest_grade
        .clone()
        .filter(|grade| admitted.admits_code(grade));
    let mut row = json!({
        "candidate_id": key,
        "instrument_id": candidate.instrument_id,
        "symbol": symbol,
        "name": name,
        "strategy_id": wire.id.strategy_id(),
        "list": list.code(),
        "list_reason": move_reason(why, &key, defects),
        "entry_state": wire.entry.map(candidate_lists::entry_code),
        "score_basis": SCORE_BASIS,
        "card_session": card.map(|c| c.session.clone()),
        "card_updated_at": day_row.and_then(|d| at_ns(d.updated_ns)),
        "first_filter": screen.code(),
        "scenario_id": scenario["scenario_id"],
        "scenario_revision": scenario["revision"],
        "playbook": card.map(|c| c.setup.clone()),
        "grade": shown_grade,
        // The stock's own grade the entry gate judged it on (S · A · B · C · UNGRADED, runtime
        // generation 32 — DESK-1101 P1-1), as the day row states it.
        "stock_grade": card.and_then(|c| c.stock_grade.clone()),
        "c_ppm": card.map(|c| c.score_ppm),
        "p_ppm": card.and_then(|c| c.p_ppm),
        "s_ppm": card.and_then(|c| c.s_ppm),
        "w_ppm": card.and_then(|c| c.w_ppm),
        "entry": scenario["entry"],
        "structure_floor": scenario["structure_floor"],
        "stop": scenario["stop"],
        "entry_distance_bp": distance["entry"]["distance_bp"],
        "stop_distance_bp": distance["stop"]["distance_bp"],
        "expires_at": scenario["expiry_at"],
        "since": since_ns.and_then(at_ns),
        "since_basis": since_basis,
        "last_step_at": wire.last_step_at_ns.and_then(at_ns),
    });
    if let (Some(why), Value::Object(map)) = (screen.reason(), &mut row) {
        map.insert(
            "first_filter_blank_reason".into(),
            reason_blank(&why, &key, defects),
        );
    }
    let distance_why = |leg: &str| {
        distance[leg]["blank_reason"]
            .as_str()
            .or_else(|| distance["blank_reason"].as_str())
            .map(str::to_string)
    };
    let no_card = || match card_session {
        Some(session) => blank::not_applicable(format!(
            "러너 일일 후보 기록({session})에 이 종목 · 패키지의 A·B 카드 행이 없음 — 러너는 A·B 카드만 행으로 남기고 C·D 는 이름만 남김"
        )),
        None => blank::not_ready(
            "러너 일일 후보 기록에 이 시장의 행이 아직 없음 — 그날 첫 카드를 매기기 전",
            None,
            None,
            "",
        ),
    };
    let stop_set = scenario["stop"].is_string();
    blank::reason_nulls(&mut row, |field: &str| match field {
        "symbol" => blank::unjudgeable(
            "배포 설정 종목 지도에 이 종목의 시장 기호가 없음",
            "shadow_config instruments",
            "기호 없음",
        ),
        "name" => blank::unjudgeable(
            name_reason
                .clone()
                .unwrap_or_else(|| "종목명 사전에서 이름을 찾지 못함".to_string()),
            "종목명 사전",
            "이름 없음",
        ),
        "card_session" | "card_updated_at" | "playbook" | "grade" | "stock_grade" | "c_ppm"
        | "p_ppm" | "s_ppm" | "w_ppm"
            if card.is_none() =>
        {
            no_card()
        }
        "grade" if latest_grade.is_some() => blank::not_applicable(format!(
            "카드 등급이 러너 진입 등급({}) 밖 — 진입 후보 등급이 아니라 싣지 않음",
            admitted.spelled()
        )),
        "stock_grade" => blank::not_applicable(
            "이 카드 행은 종목 등급을 함께 적기 전(runtime 세대 32 이전)에 쓰임 — 러너가 이 카드를 다시 매기면 채움",
        ),
        "p_ppm" => blank::not_applicable("카드에 플레이북 점수 P 가 없음"),
        "s_ppm" | "w_ppm" => {
            blank::not_applicable("카드에 스토리 점수가 없음 — 스토리 없이 매긴 카드")
        }
        "structure_floor" => blank::not_applicable("이 시나리오는 구조 무효선 X 를 얼리지 않음"),
        "stop" => blank::not_applicable("시나리오에 손절가 없음"),
        "stop_distance_bp" if !stop_set => blank::not_applicable("시나리오에 손절가 없음"),
        "expires_at" => blank::not_applicable("시나리오에 만료 시각 없음"),
        "entry_distance_bp" => blank::unjudgeable(
            distance_why("entry").unwrap_or_else(|| "기준가로 이 거리를 잴 수 없음".into()),
            "기준가",
            "값 없음",
        ),
        "stop_distance_bp" => blank::unjudgeable(
            distance_why("stop").unwrap_or_else(|| "기준가로 이 거리를 잴 수 없음".into()),
            "기준가",
            "값 없음",
        ),
        "entry" | "scenario_id" | "scenario_revision" => blank::unjudgeable(
            "목록에 오른 후보의 기록에 준비된 시나리오가 없음 — 후보 기록의 계약 위반",
            "candidate_record",
            "값 없음",
        ),
        "entry_state" => blank::unjudgeable(
            "목록에 오른 후보의 기록에 진입 상태가 없음 — 후보 기록의 계약 위반",
            "candidate_record",
            "값 없음",
        ),
        "since" if list == List::Candidate => blank::not_ready(
            "후보 목록에 오른 시각 — 오늘 세션 안에서 무장한 기록이 없음(장전 · 지난 세션에 무장하면 오늘 장중 첫 평가에 오르는데 그 시각은 기록되지 않음 · 마지막 평가 시각은 last_step_at)",
            None,
            None,
            "",
        ),
        "since" if why == "LISTS_SESSION_PASSED" => blank::not_ready(
            "워치로 돌아온 시각 — 이 무장의 마지막 평가가 세션 밖이라 그 전 어느 세션 마감에 내려왔는지 기록으로 정하지 못함",
            None,
            None,
            "",
        ),
        "since" => blank::not_applicable("러너 후보 기록에 시나리오 준비 시각이 없음"),
        "last_step_at" => blank::not_applicable("러너 후보 기록에 진입 단계 시각이 없음"),
        _ => blank::unjudgeable(
            "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "candidate_record",
            "범위 밖",
        ),
    });
    let Value::Object(row) = row else {
        unreachable!("a json! object")
    };
    ListRow {
        list: list.code(),
        order_ns: since_ns
            .or(wire.last_step_at_ns)
            .or(wire.ready_at_ns)
            .unwrap_or(0),
        candidate_id: key,
        symbol,
        row,
    }
}

/// One move as `moves[]` carries it (module doc, "moves").
fn move_json(
    candidate: &read::Candidate,
    (at, kind, (from, to), at_basis): (i64, &str, (&str, &str), &str),
    why: &str,
    market: &str,
    instruments: &InstrumentMap,
    names: &NameIndex,
    defects: &mut Vec<Defect>,
) -> Move {
    let id = candidate.record.id.as_str().to_string();
    let symbol = instruments
        .symbol(&candidate.instrument_id)
        .filter(|_| instruments.market(&candidate.instrument_id) == Some(market));
    let (name, name_reason) = named(names, Some(market), symbol);
    let key = format!("{id}@{at}#{kind}");
    let mut out = json!({
        "at": at_ns(at),
        "at_basis": at_basis,
        "candidate_id": id,
        "instrument_id": candidate.instrument_id,
        "symbol": symbol,
        "name": name,
        "kind": kind,
        "from_list": from,
        "to_list": to,
        "reason": move_reason(why, &key, defects),
    });
    blank::reason_nulls(&mut out, |field: &str| match field {
        "symbol" => blank::unjudgeable(
            "배포 설정 종목 지도에 이 종목의 시장 기호가 없음",
            "shadow_config instruments",
            "기호 없음",
        ),
        "name" => blank::unjudgeable(
            name_reason
                .clone()
                .unwrap_or_else(|| "종목명 사전에서 이름을 찾지 못함".to_string()),
            "종목명 사전",
            "이름 없음",
        ),
        _ => blank::unjudgeable(
            "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "candidate_record",
            "범위 밖",
        ),
    });
    (at, id, kind.to_string(), out)
}

fn day_refused(error: stock_domain::error::DomainError) -> Refused {
    Refused::Unavailable(format!("러너 일일 후보 기록을 읽지 못함 — {error}"))
}

/// The first-filter screens of `instruments` (runner instrument ids of `market`): the junk
/// filter's verdict on each, through the lists' own rule ([`candidate_lists::first_filter`]) — a
/// rule holding is `Err` (off both lists); the verdicts' refresh problem beside them.
pub type Screen<'a> = &'a mut dyn FnMut(&[String]) -> Screened;

/// One screen's answer: each instrument's first filter (or why it is not judged) and the screen's
/// own problem, if any.
pub type Screened = (
    BTreeMap<String, Result<FirstFilter, String>>,
    Option<String>,
);

/// The lists' members by market, `(watch, candidate)` venue symbols, or why the runner's records
/// are not read (the calendar's `WATCH` · `CANDIDATE` members).
pub type Members = Result<BTreeMap<&'static str, (Vec<String>, Vec<String>)>, String>;

/// The runner's lists of `market` in every deployment `opened` read (module doc): the open
/// candidates placed by the runner's rule, scored by the latest session's day records, screened
/// by `screen`, today's moves from the records' own instants, the held symbols and the latest
/// session's C/D names — one deferred read transaction per `runtime.sqlite`. A deployment whose
/// database did not open is skipped (its reason is the opener's file line).
///
/// # Errors
///
/// [`Refused::Unavailable`] for a read that failed now (a lock, a vanished file).
#[allow(clippy::too_many_lines)]
pub(crate) fn read_runner(
    opened: &Opened,
    names: &NameIndex,
    (market, day, admitted): (&str, &Day, &EntryGrades),
    marks: Display<'_>,
    screen: Screen<'_>,
) -> Result<(Runner, Option<String>), Refused> {
    let mut out = Runner {
        moves_known: day.moves_from.is_some(),
        ..Runner::default()
    };
    let mut screen_problem = None;
    let instruments = &opened.instruments;
    let newer = |kept: Option<i64>, at: i64| Some(kept.map_or(at, |k| k.max(at)));
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let tx = conn.unchecked_transaction().map_err(sql_refused)?;
        let ours = |c: &read::Candidate| instruments.market(&c.instrument_id) == Some(market);
        let ready: Vec<read::Candidate> =
            read::lane_rows(&tx, "SCENARIO_READY", None, &mut out.defects)
                .map_err(sql_refused)?
                .into_iter()
                .filter(ours)
                .collect();
        // Today's closes, newest first: their rowids off the closes this market's lists keep
        // (`read::closed_since` — `state = 'CLOSED' AND ended_at_ns >= ?` is served by no index:
        // until 2026-11-04 each lists read scanned every row, `lists.read` `runner` p50
        // 0.9-2.8 s on 11-03), each row then read by its rowid.
        let closed: Vec<read::Candidate> = match day.moves_from {
            Some(start) => {
                let mut rows = Vec::new();
                let reader = format!("lists:{market}");
                for rowid in read::closed_since(&tx, &reader, start).map_err(sql_refused)? {
                    rows.extend(
                        read::candidate_rows(
                            &tx,
                            "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
                             WHERE rowid = ?1",
                            &[&rowid],
                            &mut out.defects,
                        )
                        .map_err(sql_refused)?,
                    );
                }
                rows.into_iter().filter(ours).collect()
            }
            None => Vec::new(),
        };
        // The day records of the market's latest session — the runner's own restart rule
        // (`service::durable::runner`: what the file holds for each market's latest session).
        let latest = |table: &str| -> Result<Option<String>, Refused> {
            tx.query_row(
                &format!("SELECT max(session) FROM {table} WHERE market = ?1"),
                [market],
                |r| r.get(0),
            )
            .map_err(sql_refused)
        };
        let card_session = latest("candidate_day")?;
        let days: BTreeMap<DayKey, StoredCandidateDay> = match &card_session {
            Some(session) => day_records::candidate_days(&tx, session, market)
                .map_err(day_refused)?
                .into_iter()
                .map(|d| ((d.row.symbol.clone(), d.row.strategy.clone()), d))
                .collect(),
            None => BTreeMap::new(),
        };
        // The runner's arm instants inside today's session (`alert_event`, FIX-1025 E10): a
        // candidate-list row's `since` and its `PROMOTED` move; the newest arm of each candidate.
        let armed: BTreeMap<String, i64> = match day.session {
            Some((open, _)) => day_records::alert_events_of(&tx, market, "CANDIDATE_ARMED", open)
                .map_err(day_refused)?
                .into_iter()
                .map(|event| (event.subject, event.at_ns))
                .collect(),
            None => BTreeMap::new(),
        };
        let positions = read::position_rows(
            &tx,
            &format!(
                "SELECT {} FROM position_state WHERE json_extract(state_json, '$.phase') IS NOT 'CLOSED' ORDER BY updated_at_ns DESC, position_id",
                read::POSITION_COLUMNS
            ),
            &[],
            &mut out.defects,
        )
        .map_err(sql_refused)?;
        tx.finish().map_err(sql_refused)?;
        for p in positions {
            // `position_row`'s held rule: shares held, not an entry still waiting.
            if p.state.qty().raw() > 0
                && instruments.market(&p.instrument_id) == Some(market)
                && let Some(symbol) = instruments.symbol(&p.instrument_id)
            {
                out.held.insert(symbol.to_string());
            }
        }
        for d in days.values() {
            out.newest_ns = newer(out.newest_ns, d.updated_ns);
        }
        let mut placed = Vec::new();
        for c in &ready {
            match place_wire(&c.record, day.session, day.now_ns) {
                Ok(place) => placed.push((c, place)),
                Err(why) => out.defects.push(Defect {
                    table: "candidate_record",
                    key: c.record.id.as_str().to_string(),
                    reason: why,
                }),
            }
        }
        let listed: Vec<String> = placed
            .iter()
            .filter(|(_, place)| place.is_ok())
            .map(|(c, _)| c.instrument_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (screens, problem) = screen(&listed);
        if problem.is_some() {
            screen_problem = problem;
        }
        for (c, place) in &placed {
            match place {
                Ok(at) => {
                    let screened = screens
                        .get(&c.instrument_id)
                        .cloned()
                        .unwrap_or_else(|| Ok(candidate_lists::first_filter_unplaced()));
                    // FLOW-1018 §1-3: a junk rule holding takes the row off both lists — display
                    // only, the candidate keeps its life.
                    let Ok(screened) = screened else { continue };
                    let armed_at = armed.get(c.record.id.as_str()).copied();
                    let row = list_row(
                        c,
                        *at,
                        &screened,
                        days.get(&day_key(&c.record, &c.instrument_id)),
                        (day, market, card_session.as_deref(), armed_at),
                        marks,
                        (instruments, admitted),
                        names,
                        &mut out.defects,
                    );
                    out.newest_ns = newer(out.newest_ns, row.order_ns);
                    for moved in moves_onto(&c.record, *at, day, armed_at) {
                        out.moves.push(move_json(
                            c,
                            moved,
                            at.1,
                            market,
                            instruments,
                            names,
                            &mut out.defects,
                        ));
                    }
                    out.rows.push(row);
                }
                // Off both lists because its entry filled today: the lists' drop.
                Err(why) if why.as_str() == "LISTS_LOT_OPENED" => {
                    let today = c
                        .record
                        .last_step_at_ns
                        .filter(|at| day.moves_from.is_some_and(|start| *at >= start));
                    if let Some((at, from)) =
                        today.and_then(|at| Some((at, left_from(&c.record, day, at)?)))
                    {
                        out.moves.push(move_json(
                            c,
                            (at, "DROPPED", (from, "NONE"), "ENTRY_STEP"),
                            why,
                            market,
                            instruments,
                            names,
                            &mut out.defects,
                        ));
                    }
                }
                Err(_) => {}
            }
        }
        for c in &closed {
            let Some(at) = c.record.terminal.as_ref().map(|t| t.at_ns) else {
                continue;
            };
            let Some(from) = left_from(&c.record, day, at) else {
                continue;
            };
            match place_wire(&c.record, day.session, day.now_ns) {
                Ok(Err(why)) => out.moves.push(move_json(
                    c,
                    (at, "DROPPED", (from, "NONE"), "CANDIDATE_CLOSED"),
                    &why,
                    market,
                    instruments,
                    names,
                    &mut out.defects,
                )),
                Ok(Ok(_)) => {}
                Err(why) => out.defects.push(Defect {
                    table: "candidate_record",
                    key: c.record.id.as_str().to_string(),
                    reason: why,
                }),
            }
        }
    }
    out.rows.sort_by(|a, b| {
        b.order_ns
            .cmp(&a.order_ns)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });
    out.moves.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    Ok((out, screen_problem))
}

/// The lists' first-filter screen over the junk filter (module doc, "first_filter"): the runner's
/// judge ([`crate::composition::junk_filter::judge_at`], through
/// `analysis::observed_tags::junk_verdicts`) on the daily bar of the latest completed session
/// (`universe_gate::completed_session`, the session the runner's screen reads), each verdict read
/// by the lists' own rule; no calendar or no completed session = every screen not judged
/// (`SESSION_NOT_PLACED`).
pub fn junk_screen(
    root: &Path,
    config: &RuntimeConfig,
    market: &str,
    now_ns: i64,
) -> impl FnMut(&[String]) -> Screened {
    let id = market_id(market);
    let root = root.to_path_buf();
    let calendar = crate::surface_http::outlook::shadow(config).and_then(|(shadow, _)| {
        shadow
            .market_calendar(id)
            .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))
    });
    move |instruments: &[String]| {
        let unplaced = |why: String| {
            (
                instruments
                    .iter()
                    .map(|i| (i.clone(), Ok(candidate_lists::first_filter_unplaced())))
                    .collect(),
                Some(why),
            )
        };
        let calendar = match &calendar {
            Ok(calendar) => calendar,
            Err(why) => return unplaced(format!("1차 거르개 기준 세션 — {why}")),
        };
        let Some(session) =
            crate::composition::universe_gate::completed_session(calendar.as_ref(), now_ns)
        else {
            return unplaced("1차 거르개 기준 세션 — 거래소 달력에 완료된 세션 없음".into());
        };
        let (verdicts, problem) = crate::surface_http::analysis::observed_tags::junk_verdicts(
            &root,
            id,
            instruments,
            (session, calendar.as_ref()),
            now_ns,
        );
        (
            verdicts
                .into_iter()
                .map(|(instrument, verdict)| (instrument, candidate_lists::first_filter(&verdict)))
                .collect(),
            problem,
        )
    }
}

/// The runner's lists of `market` at `now_ns` as [`read`] places them (the same records, rule,
/// day records and screen — `reads` gives the marks and the junk filter's lake; without it the
/// marks have no daily close and every screen is not judged), without the per-symbol columns: the
/// calendar's list membership ([`crate::surface_http::calendar_lists::Members::of`]) and the
/// tests read this. `Err` = why the runner's records are not read.
pub fn runner_lists(
    config: &RuntimeConfig,
    names: &NameIndex,
    market: &str,
    now_ns: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Result<Runner, String> {
    if !config.configured() {
        return Err("러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".into());
    }
    let opened = open_all(config);
    if let Some(why) = super::not_ready(&opened.files) {
        return Err(why);
    }
    let (day, _) = day_of(config, market, now_ns);
    let (admitted, _) = crate::surface_http::analysis::bot::entry_grades(config);
    let book = Book::new(config, &opened.instruments, reads, now_ns);
    let unplaced = |instruments: &[String]| {
        (
            instruments
                .iter()
                .map(|i| (i.clone(), Ok(candidate_lists::first_filter_unplaced())))
                .collect(),
            Some("1차 거르개 — 이 조회는 lake 를 읽지 않음".to_string()),
        )
    };
    let read = |screen: Screen<'_>| {
        read_runner(
            &opened,
            names,
            (market, &day, &admitted),
            book.display(),
            screen,
        )
        .map(|(runner, _)| runner)
        .map_err(|refused| match refused {
            Refused::Invalid(_, m) | Refused::NotFound(m) | Refused::Unavailable(m) => m,
        })
    };
    match reads {
        Some(reads) => read(&mut junk_screen(reads.root(), config, market, now_ns)),
        None => read(&mut { unplaced }),
    }
}

/// The runner's list members of both markets at `now_ns` — `(watch, candidate)` venue symbols by
/// market, what [`runner_lists`]' rows' `list` and `symbol` say — read for membership alone: the
/// same open candidates (`candidate_record` `SCENARIO_READY`, one deferred read per
/// `runtime.sqlite` for both markets), the same list rule ([`place_wire`]) and the same
/// first-filter screen ([`junk_screen`] with `reads`, every screen not judged without), and none
/// of the per-row columns the calendar does not read (the day records' cards, the arms, the marks,
/// today's moves over the closed candidates, the lots). 2026-11-03: the importer tick built both
/// markets' whole lists for these sets — a mark and a card per row (459 KR rows), the closed
/// candidates and the open ones each read off a whole-table scan of `candidate_record` — p50 0.86 s
/// and p95 8.2 s of a tick over 11-01..11-03 (`calendar_lists`). `Err` = why the runner's records
/// are not read; a read of the columns left out no longer fails it.
pub fn runner_members(
    config: &RuntimeConfig,
    now_ns: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Members {
    if !config.configured() {
        return Err("러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".into());
    }
    let opened = open_all(config);
    if let Some(why) = super::not_ready(&opened.files) {
        return Err(why);
    }
    let said = |error: rusqlite::Error| match sql_refused(error) {
        Refused::Invalid(_, m) | Refused::NotFound(m) | Refused::Unavailable(m) => m,
    };
    // Each deployment's open candidates, read once for both markets.
    let mut ready: Vec<Vec<read::Candidate>> = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let tx = conn.unchecked_transaction().map_err(said)?;
        // A row that does not restore is a defect of the lists read, never a member.
        let rows = read::lane_rows(&tx, "SCENARIO_READY", None, &mut Vec::new()).map_err(said)?;
        tx.finish().map_err(said)?;
        ready.push(rows);
    }
    let mut out = BTreeMap::new();
    for market in ["KR", "US"] {
        let (day, _) = day_of(config, market, now_ns);
        let (watch, candidate) = match reads {
            Some(reads) => members_of(
                &ready,
                &opened.instruments,
                market,
                &day,
                &mut junk_screen(reads.root(), config, market, now_ns),
            ),
            None => members_of(
                &ready,
                &opened.instruments,
                market,
                &day,
                &mut |instruments: &[String]| -> Screened {
                    (
                        instruments
                            .iter()
                            .map(|i| (i.clone(), Ok(candidate_lists::first_filter_unplaced())))
                            .collect(),
                        Some("1차 거르개 — 이 조회는 lake 를 읽지 않음".to_string()),
                    )
                },
            ),
        };
        out.insert(
            market,
            (watch.into_iter().collect(), candidate.into_iter().collect()),
        );
    }
    Ok(out)
}

/// The watch and candidate members of `market` over each deployment's open candidates `ready`, by
/// venue symbol — [`read_runner`]'s rows of `market` without their columns: a candidate of the
/// market the list rule places, then screened (`screen` once per deployment, over the instruments
/// placed, as there); a rule holding takes it off both lists.
fn members_of(
    ready: &[Vec<read::Candidate>],
    instruments: &InstrumentMap,
    market: &str,
    day: &Day,
    screen: Screen<'_>,
) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut watch, mut candidate) = (BTreeSet::new(), BTreeSet::new());
    for rows in ready {
        let placed: Vec<(&read::Candidate, List)> = rows
            .iter()
            .filter(|c| instruments.market(&c.instrument_id) == Some(market))
            .filter_map(|c| match place_wire(&c.record, day.session, day.now_ns) {
                Ok(Ok((list, _))) => Some((c, list)),
                _ => None,
            })
            .collect();
        let listed: Vec<String> = placed
            .iter()
            .map(|(c, _)| c.instrument_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let (screens, _) = screen(&listed);
        for (c, list) in placed {
            let passed = screens
                .get(&c.instrument_id)
                .is_none_or(std::result::Result::is_ok);
            let Some(symbol) = instruments.symbol(&c.instrument_id).filter(|_| passed) else {
                continue;
            };
            let members = match list {
                List::Watch => &mut watch,
                List::Candidate => &mut candidate,
            };
            members.insert(symbol.to_string());
        }
    }
    (watch, candidate)
}

/// What a lists row's card is (`score_basis`): the runner's day record of the candidate's card
/// (`candidate_day` — the list preview's card, or the planner's when the candidate formed and
/// triggered in one tick, `composition::day_book`), as it last wrote it in the latest session.
pub const SCORE_BASIS: &str = "CANDIDATE_DAY";

// ── the per-symbol columns ─────────────────────────────────────────────────────

/// One per-symbol column of the rows: each symbol's cell or why it has none, and the reason of a
/// symbol the column holds no entry for.
#[derive(Clone, Debug)]
pub struct Column {
    /// Symbol → its cell, or why it has none.
    pub cells: BTreeMap<String, Result<Value, Value>>,
    /// Why a symbol not in `cells` has none.
    pub otherwise: Value,
}

impl Column {
    /// A column with no cell: every symbol's is blank for `why`.
    pub fn blank(why: Value) -> Column {
        Column {
            cells: BTreeMap::new(),
            otherwise: why,
        }
    }

    /// Puts `symbol`'s cell under `key` in `row` (or `null` and `<key>_blank_reason`).
    pub(crate) fn put(&self, row: &mut Map<String, Value>, key: &str, symbol: Option<&str>) {
        let cell = match symbol {
            None => Err(blank::unjudgeable(
                "종목 기호가 없어 이 칸을 찾지 못함",
                "shadow_config instruments",
                "기호 없음",
            )),
            Some(symbol) => match self.cells.get(symbol) {
                Some(cell) => cell.clone(),
                None => Err(self.otherwise.clone()),
            },
        };
        match cell {
            Ok(value) => {
                row.insert(key.to_string(), value);
            }
            Err(why) => {
                row.insert(key.to_string(), Value::Null);
                row.insert(format!("{key}_blank_reason"), why);
            }
        }
    }
}

/// The five per-symbol columns.
#[derive(Clone, Debug)]
pub struct Columns {
    /// `latest_alert`.
    pub alert: Column,
    /// `flags`.
    pub flags: Column,
    /// `quote`.
    pub quote: Column,
    /// `latest_news`.
    pub news: Column,
    /// `next_event`.
    pub event: Column,
}

impl Columns {
    /// Every column blank for `why` (a test, or a read that gave nothing).
    pub fn blank(why: &Value) -> Columns {
        Columns {
            alert: Column::blank(why.clone()),
            flags: Column::blank(why.clone()),
            quote: Column::blank(why.clone()),
            news: Column::blank(why.clone()),
            event: Column::blank(why.clone()),
        }
    }

    fn put(&self, row: &mut Map<String, Value>, symbol: Option<&str>) {
        self.alert.put(row, "latest_alert", symbol);
        self.flags.put(row, "flags", symbol);
        self.quote.put(row, "quote", symbol);
        self.news.put(row, "latest_news", symbol);
        self.event.put(row, "next_event", symbol);
    }
}

/// `latest_alert` from the alert centre's feed (`ui.alert_feed.v1` data): per symbol the group
/// with the newest `last_at` — `{kind, tier, tier_code, at}`, the feed's own values.
pub fn alert_column(feed: Result<&Value, Value>) -> Column {
    let feed = match feed {
        Ok(feed) => feed,
        Err(why) => return Column::blank(why),
    };
    let mut newest: BTreeMap<String, &Value> = BTreeMap::new();
    for group in feed["groups"].as_array().into_iter().flatten() {
        let (Some(symbol), Some(at)) = (group["symbol"].as_str(), group["last_at"].as_str()) else {
            continue;
        };
        let newer = newest
            .get(symbol)
            .is_none_or(|held| held["last_at"].as_str().is_some_and(|known| known < at));
        if newer {
            newest.insert(symbol.to_string(), group);
        }
    }
    Column {
        cells: newest
            .into_iter()
            .map(|(symbol, group)| {
                (
                    symbol,
                    Ok(json!({
                        "kind": group["kind"],
                        "tier": group["tier"],
                        "tier_code": group["tier_code"],
                        "at": group["last_at"],
                        "muted": group["muted"],
                    })),
                )
            })
            .collect(),
        otherwise: blank::not_applicable(format!(
            "최근 {}일 알림 센터에 이 종목의 알림 없음",
            super::alert_feed::WINDOW_NS / (86_400 * 1_000_000_000)
        )),
    }
}

/// A KRX designation category's words (`stock_data::kr_status`).
fn block_words(block: Block) -> &'static str {
    match block {
        Block::Management => "관리종목",
        Block::InvestRisk => "투자위험",
        Block::InvestWarning => "투자경고",
        Block::TradingHalt => "거래정지",
        Block::Liquidation => "정리매매",
    }
}

/// A non-blocking notice's code and words.
fn notice_of(notice: Notice) -> (&'static str, &'static str) {
    match notice {
        Notice::InvestCaution => ("INVEST_CAUTION", "투자주의"),
        Notice::Overheat => ("OVERHEAT", "단기과열"),
    }
}

/// `flags` of KR symbols from the runner's designation readings: a blocking category
/// (`blocks: true`) or a notice (`blocks: false`), each `{code, text, blocks, observed_at}`; an
/// undecidable observation or none is `null` with why — never an empty list that reads as clear.
/// `problem` = the reader's last refresh problem (what was read stays), said beside a missing one.
pub fn flag_column(readings: Vec<(String, DesignationReading)>, problem: Option<String>) -> Column {
    let suffix = problem
        .map(|p| format!(" · 지정 원천 새로 읽기 문제: {p}"))
        .unwrap_or_default();
    let cells = readings
        .into_iter()
        .map(|(symbol, reading)| {
            let cell = match reading {
                DesignationReading::Decided {
                    designation,
                    observed_ns,
                } => {
                    let at = at_ns(observed_ns);
                    let flag = |code: &str, text: &str, blocks: bool| {
                        let mut f = json!({"code": code, "text": text, "blocks": blocks, "observed_at": at});
                        blank::reason_nulls(&mut f, |_| {
                            blank::unjudgeable(
                                "관측 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                "features kr_status",
                                "범위 밖",
                            )
                        });
                        f
                    };
                    match designation {
                        Designation::Blocked { blocks, notices } => Ok(Value::Array(
                            blocks
                                .iter()
                                .map(|b| flag(b.code(), block_words(*b), true))
                                .chain(notices.iter().map(|n| {
                                    let (code, text) = notice_of(*n);
                                    flag(code, text, false)
                                }))
                                .collect(),
                        )),
                        Designation::Clear { notices } => Ok(Value::Array(
                            notices
                                .iter()
                                .map(|n| {
                                    let (code, text) = notice_of(*n);
                                    flag(code, text, false)
                                })
                                .collect(),
                        )),
                        Designation::Unknown {
                            missing,
                            unknown_codes,
                        } => {
                            let mut why = blank::unjudgeable(
                                format!(
                                    "거래소 지정 관측({})에 빈 칸 {} · 표 밖 코드 {} — 지정 여부를 정하지 못함{suffix}",
                                    at.as_deref().unwrap_or("시각 범위 밖"),
                                    missing.join(","),
                                    unknown_codes.join(",")
                                ),
                                "features kr_status",
                                "칸 없음",
                            );
                            if let Value::Object(map) = &mut why {
                                map.insert("detail".into(), json!({"missing": missing, "unknown_codes": unknown_codes}));
                            }
                            Err(why)
                        }
                    }
                }
                DesignationReading::Unknown(detail) => {
                    let mut why = blank::unjudgeable(
                        format!("최근 완료 세션 뒤 이 종목의 거래소 지정 관측이 없음 — 지정 여부를 정하지 못함{suffix}"),
                        "features kr_status",
                        "관측 없음",
                    );
                    if let Value::Object(map) = &mut why {
                        map.insert("detail".into(), json!(detail));
                    }
                    Err(why)
                }
            };
            (symbol, cell)
        })
        .collect();
    Column {
        cells,
        otherwise: blank::unjudgeable(
            "이 종목의 거래소 지정을 읽지 않음",
            "features kr_status",
            "읽지 않음",
        ),
    }
}

/// `quote` of `symbol`: the sweep's KIS quote — `price`, `change_pct` (KIS's rate against the
/// previous close, judged for today's session and the sweep's staleness by [`Live::today`]),
/// `as_of`, `source` — else the desk's mark `mark` (module doc, "quote"), else why not.
pub fn quote_cell(
    symbol: &str,
    market: &str,
    live: &Live<'_>,
    mark: Option<Result<super::display::Mark, String>>,
) -> Result<Value, Value> {
    if let Some(stock) = live.rows.stocks.get(symbol)
        && live.store_blank.is_none()
    {
        let price = stock
            .quote
            .price
            .map(|p| read::decimal(p, i64::from(stock.quote.price_scale)));
        let mut cell = json!({
            "price": price,
            "change_pct": null,
            "as_of": at_ns(stock.received_ns),
            "source": {"code": "KIS_SWEEP", "text": "KIS 종목 시세 스윕(지도 시세 수집)"},
        });
        match live.today(intraday::stock_reading(live.rows, market, symbol), symbol) {
            Ok((pct, _)) => cell["change_pct"] = json!(pct),
            Err(why) => cell["change_pct_blank_reason"] = why,
        }
        blank::reason_nulls(&mut cell, |field| match field {
            "price" => blank::unjudgeable(
                format!("KIS 시세 응답에 {symbol} 의 현재가 칸이 없거나 숫자가 아님"),
                "종목 스윕",
                "칸 없음",
            ),
            _ => blank::unjudgeable(
                "수신 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "live_sweep",
                "범위 밖",
            ),
        });
        return Ok(cell);
    }
    let swept_why = live.store_blank.clone().unwrap_or_else(|| {
        blank::not_ready(
            format!(
                "시세 스윕에 {symbol} 행이 없음 — 스윕 대상(국장 지도 종목 · 미장 시총 상위 {}) 밖이거나 첫 주기 전",
                intraday::US_TOP_N
            ),
            None,
            None,
            "",
        )
    });
    let swept_text = swept_why["text"].as_str().unwrap_or_default().to_string();
    match mark {
        Some(Ok(mark)) => {
            let source = super::display::source_text(&mark);
            let mut cell = json!({
                "price": read::decimal(mark.price.raw(), i64::from(mark.price.scale())),
                "change_pct": null,
                "change_pct_blank_reason": blank::unjudgeable(
                    format!("{source} 에는 KIS 의 전일 대비가 없음 — {swept_text}"),
                    "기준가",
                    "전일 대비 없음",
                ),
                "as_of": at_ns(mark.as_of_ns),
                "source": {"code": mark.source, "text": source, "status": if mark.stale { "STALE" } else { "LIVE" }},
            });
            blank::reason_nulls(&mut cell, |_| {
                blank::unjudgeable("기준가의 시각이 범위 밖", "기준가", "범위 밖")
            });
            Ok(cell)
        }
        Some(Err(why)) => {
            let mut out = swept_why;
            if let Some(text) = out.get_mut("text") {
                *text = json!(format!("{swept_text} · {why}"));
            }
            Err(out)
        }
        None => Err(swept_why),
    }
}

/// `latest_news` from [`super::alert_feed::newest_filings`]: `{kind: DISCLOSURE, at, title, id}`;
/// none in the window, a symbol not read and a list not read each say why.
pub(crate) fn news_column(
    read: Result<BTreeMap<String, Result<Option<super::alert_feed::Filed>, String>>, Value>,
) -> Column {
    let window_days = super::alert_feed::WINDOW_NS / (86_400 * 1_000_000_000);
    let none = blank::not_applicable(format!(
        "최근 {window_days}일 안에 규칙이 읽는 이 종목의 공시 없음 — 종목 뉴스 줄은 이 표가 아직 읽지 않음(gaps)"
    ));
    match read {
        Err(why) => Column::blank(why),
        Ok(by) => Column {
            cells: by
                .into_iter()
                .map(|(symbol, found)| {
                    let cell = match found {
                        Ok(Some(filed)) => {
                            let mut cell = json!({
                                "kind": "DISCLOSURE",
                                "at": at_ns(filed.at_ns),
                                "title": filed.title,
                                "id": filed.id,
                            });
                            blank::reason_nulls(&mut cell, |_| {
                                blank::unjudgeable(
                                    "공시 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                    "공시 목록",
                                    "범위 밖",
                                )
                            });
                            Ok(cell)
                        }
                        Ok(None) => Err(none.clone()),
                        Err(why) => Err(blank::unjudgeable(why, "공시 목록", "읽지 못함")),
                    };
                    (symbol, cell)
                })
                .collect(),
            otherwise: none,
        },
    }
}

/// `next_event` from the published `ui.calendar.v1` data: per symbol of `market` the earliest
/// `EARNINGS` row dated `today` or later — `{date, kind, title, basis, estimated}`.
pub fn event_column(calendar: Result<&Value, Value>, market: &str, today: Option<&str>) -> Column {
    let data = match calendar {
        Ok(data) => data,
        Err(why) => return Column::blank(why),
    };
    let Some(today) = today else {
        return Column::blank(blank::unjudgeable(
            "오늘 날짜를 정하지 못해 다음 일정을 고르지 못함",
            "시장 시간대",
            "값 없음",
        ));
    };
    let mut first: BTreeMap<String, &Value> = BTreeMap::new();
    for row in data["rows"].as_array().into_iter().flatten() {
        let (Some("EARNINGS"), Some(m), Some(code), Some(date)) = (
            row["kind"].as_str(),
            row["market"].as_str(),
            row["code"].as_str(),
            row["date"].as_str(),
        ) else {
            continue;
        };
        if m != market || date < today {
            continue;
        }
        let sooner = first
            .get(code)
            .is_none_or(|held| held["date"].as_str().is_some_and(|known| date < known));
        if sooner {
            first.insert(code.to_string(), row);
        }
    }
    let title = if market == "KR" {
        "정기보고 · 실적 발표 예정일"
    } else {
        "실적 발표 예정일"
    };
    Column {
        cells: first
            .into_iter()
            .map(|(code, row)| {
                let mut cell = json!({
                    "date": row["date"],
                    "kind": "EARNINGS",
                    "title": title,
                    "basis": row["earnings"]["basis"],
                    "estimated": row["earnings"]["estimated"],
                });
                blank::reason_nulls(&mut cell, |field| {
                    blank::not_applicable(format!("달력 행에 실적 일정의 {field} 없음"))
                });
                (code, Ok(cell))
            })
            .collect(),
        otherwise: blank::not_applicable(
            "달력에 이 종목의 다가오는 실적 일정이 없음 — 배당락일은 보유 종목만(보유 일정, gaps)",
        ),
    }
}

// ── assembly ───────────────────────────────────────────────────────────────

/// What the lists do not carry yet, and who owes it.
fn gaps(market: &str) -> Vec<Value> {
    let gap = |field: &str, code: &str, reason: &str| json!({"field": field, "code": code, "reason": reason});
    let mut out = vec![
        gap(
            "latest_news",
            "SYMBOL_NEWS_BATCH",
            "종목 뉴스 줄 — 종목별 뉴스는 종목 분석 문서에만 있어 목록 전체를 한 번에 읽는 원천이 없음(최근 공시만 실음)",
        ),
        gap(
            "next_event",
            "EX_DIVIDEND_HELD_ONLY",
            "다음 일정의 배당락일 — 달력이 배당락을 싣지 않고 보유 종목만 보유 일정에서 읽음(실적 일정만 실음)",
        ),
    ];
    if market == "US" {
        out.push(gap(
            "flags",
            "US_DESIGNATION_SOURCE",
            "미장 거래 정지 · 지정 표지 — KRX 종목 지정은 국장 제도이고 미장의 거래 정지 원천은 아직 없음",
        ));
    }
    out
}

/// Which of the bot's lists (and held lots) hold a symbol (`on[]`).
type OnLists<'a> = &'a dyn Fn(&str) -> Vec<&'static str>;

/// The interest block over `ledger` (the owner's order), each item's `on` and columns.
fn interest_json(
    ledger: &Ledger,
    market: &str,
    names: &NameIndex,
    on: Option<OnLists<'_>>,
    on_why: &Value,
    columns: &Columns,
    defects: &mut Vec<Defect>,
) -> Value {
    let (status, reason) = match ledger {
        Ledger::Missing => ("MISSING", Some("관심 종목 없음".to_string())),
        Ledger::Read { .. } => ("OK", None),
        Ledger::Unreadable(why) => ("UNREADABLE", Some(why.clone())),
    };
    let items = match ledger {
        Ledger::Missing => json!([]),
        Ledger::Unreadable(_) => Value::Null,
        Ledger::Read {
            active,
            defects: skipped,
        } => {
            for d in skipped {
                defects.push(Defect {
                    table: "interest_rows",
                    key: d.seq.to_string(),
                    reason: format!("{} — 관심 목록은 읽은 줄로 정함", d.reason),
                });
            }
            Value::Array(
                active
                    .iter()
                    .filter(|e| e.market == market)
                    .map(|e| {
                        let (name, name_reason) =
                            named(names, Some(market), Some(e.symbol.as_str()));
                        let mut row = json!({
                            "symbol": e.symbol,
                            "name": name,
                            "rank": e.rank,
                            "note": e.note,
                            "added_at": e.added_at_ns.and_then(at_ns),
                            "changed_at": at_ns(e.changed_at_ns),
                            "on": on.map_or(Value::Null, |on| json!(on(&e.symbol))),
                            "row_defects": e.row_defects,
                        });
                        let added_unread = e.added_at_ns.is_none();
                        blank::reason_nulls(&mut row, |key| match key {
                            "name" => blank::unjudgeable(
                                name_reason.clone().unwrap_or_else(|| {
                                    "종목명 사전에서 이름을 찾지 못함".to_string()
                                }),
                                "종목명 사전",
                                "이름 없음",
                            ),
                            "note" => blank::not_applicable("메모 없음"),
                            "on" => on_why.clone(),
                            "added_at" if added_unread => blank::unjudgeable(
                                "넣은 줄(ADD)을 읽지 못함 — 읽은 고치기 줄로 목록에 둠",
                                "interest_rows",
                                "줄 결함",
                            ),
                            _ => blank::unjudgeable(
                                "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                "at_ns",
                                "범위 밖",
                            ),
                        });
                        if let Value::Object(map) = &mut row {
                            columns.put(map, Some(&e.symbol));
                        }
                        row
                    })
                    .collect(),
            )
        }
    };
    let mut block = json!({
        "ledger": {"status": status, "blank_reason": reason},
        "items": items,
    });
    if let (Some(why), Value::Object(map)) = (&reason, &mut block)
        && items_null(map)
    {
        map.insert(
            "items_blank_reason".into(),
            blank::error(
                format!("관심 목록 기록을 읽지 못함 — {why}"),
                interest_list::DB_FILE,
                why,
                None,
            ),
        );
    }
    block
}

fn items_null(map: &Map<String, Value>) -> bool {
    map.get("items").is_some_and(Value::is_null)
}

/// `ui.lists.v1`'s data from what was read (module doc): `runner_blank` = why the runner's
/// records are not read (`NOT_READY` — the lists and the held list unknown).
pub fn assemble(
    market: &str,
    runner: Runner,
    runner_blank: Option<String>,
    ledger: &Ledger,
    names: &NameIndex,
    columns: &Columns,
    sources: Vec<Value>,
) -> Value {
    let mut defects = runner.defects;
    let watch_symbols = runner
        .rows
        .iter()
        .filter(|r| r.list == List::Watch.code())
        .filter_map(|r| r.symbol.clone())
        .collect::<BTreeSet<_>>();
    let candidate_symbols = runner
        .rows
        .iter()
        .filter(|r| r.list == List::Candidate.code())
        .filter_map(|r| r.symbol.clone())
        .collect::<BTreeSet<_>>();
    let held = runner.held;
    let on = |symbol: &str| on_lists(symbol, &watch_symbols, &candidate_symbols, &held);
    let on_ref: OnLists<'_> = &on;
    let not_ready = runner_blank
        .as_ref()
        .map(|why| blank::not_ready(why.clone(), None, None, ""));
    let on_why = not_ready
        .clone()
        .unwrap_or_else(|| blank::not_applicable("값 없음"));
    let interest = interest_json(
        ledger,
        market,
        names,
        if not_ready.is_some() {
            None
        } else {
            Some(on_ref)
        },
        &on_why,
        columns,
        &mut defects,
    );
    let mut watch = Vec::new();
    let mut candidate = Vec::new();
    for mut row in runner.rows {
        columns.put(&mut row.row, row.symbol.as_deref());
        if row.list == List::Watch.code() {
            watch.push(Value::Object(row.row));
        } else {
            candidate.push(Value::Object(row.row));
        }
    }
    let list_block = |items: Vec<Value>| match &runner_blank {
        Some(why) => json!({"items": null, "count": null, "blank_reason": why}),
        None => json!({"count": items.len(), "items": items, "blank_reason": null}),
    };
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert("as_of".into(), json!(runner.newest_ns.and_then(at_ns)));
    data.insert("interest".into(), interest);
    data.insert("watch".into(), list_block(watch));
    data.insert("candidate".into(), list_block(candidate));
    match (&runner_blank, runner.moves_known) {
        (None, true) => {
            data.insert(
                "moves".into(),
                Value::Array(runner.moves.into_iter().map(|(_, _, _, m)| m).collect()),
            );
        }
        (Some(why), _) => {
            data.insert("moves".into(), Value::Null);
            data.insert(
                "moves_blank_reason".into(),
                blank::not_ready(why.clone(), None, None, ""),
            );
        }
        (None, false) => {
            data.insert("moves".into(), Value::Null);
            data.insert(
                "moves_blank_reason".into(),
                blank::unjudgeable(
                    "이 시장의 오늘 자정 시각을 세지 못해 오늘 이동을 고르지 못함",
                    "시장 시간대",
                    "값 없음",
                ),
            );
        }
    }
    data.insert(
        "order".into(),
        json!(
            "관심 = 정민님 순서 · 워치 · 후보 = 오른 시각(없으면 마지막 진입 단계 시각) 최근 순(같으면 후보 id) · 이동 = 최근 순"
        ),
    );
    data.insert("sources".into(), Value::Array(sources));
    data.insert("gaps".into(), Value::Array(gaps(market)));
    data.insert(
        "row_defects".into(),
        Value::Array(
            defects
                .iter()
                .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
                .collect(),
        ),
    );
    let mut data = Value::Object(data);
    let unread = runner_blank.clone();
    blank::reason_nulls(&mut data, |key| match (key, &unread) {
        ("as_of", Some(why)) => blank::not_ready(why.clone(), None, None, ""),
        ("as_of", None) => blank::not_applicable(
            "워치 · 후보 목록이 비어 있고 러너 일일 후보 기록도 없음 — 기준 시각이 없음",
        ),
        _ => blank::not_applicable("값 없음"),
    });
    data
}

/// One `sources` line.
pub(crate) fn source_line(name: &str, status: &str, reason: Option<String>) -> Value {
    json!({"name": name, "status": status, "blank_reason": reason})
}

/// The `text` of a `blank::*` reason (or the sentence itself).
fn text_of(why: &Value) -> Option<String> {
    why.as_str()
        .or_else(|| why["text"].as_str())
        .map(str::to_string)
}

/// The quote column of `symbols` (module doc): one sweep read and one session judgement per
/// request, the portfolio panel's own; a symbol the sweep does not cover falls back to `marks`
/// (the desk's mark, dated). The setups screen reads its rows' prices through this too
/// (`setup_screen`, FIX-1021 B4).
pub(crate) fn quotes(
    store: &Store,
    (market, marks): (&str, Option<&Book<'_>>),
    symbols: &BTreeSet<String>,
    now_ns: i64,
    files: &mut Vec<SourceFile>,
    sources: &mut Vec<Value>,
) -> Column {
    let config = store.runtime_config();
    let id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let sweep = match config.state_dirs.first() {
        Some(dir) => intraday::read_for(dir, id, now_ns),
        None => SweepSnapshot {
            blank: Some(
                "배포 설정에 러너 상태 폴더(state_dirs)가 없음 — 스윕 저장소를 찾지 못함".into(),
            ),
            ..SweepSnapshot::default()
        },
    };
    files.extend(sweep.file.clone());
    let day = crate::surface_http::outlook::shadow(config)
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(id)
                .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))
        })
        .and_then(|calendar| portfolio_risk::sessions_at(calendar.as_ref(), id, now_ns))
        .map(|(day, _)| day);
    let (session_doc, _) = crate::surface_http::market_session::read(config, now_ns);
    let session_state = session_doc["markets"]
        .as_array()
        .and_then(|markets| markets.iter().find(|m| m["market"] == market))
        .and_then(|m| m["state"].as_str())
        .map(str::to_string);
    let (status, why) = intraday::status(&sweep, market, session_state.as_deref(), now_ns);
    sources.push(source_line("live_sweep", status, why));
    let live = Live {
        rows: sweep.rows(market),
        store_blank: portfolio_risk::store_blank(&sweep),
        day,
        in_session: intraday::in_session(session_state.as_deref()),
        cycle_ns: intraday::cycle_ns(market),
        market: id,
        now_ns,
    };
    Column {
        cells: symbols
            .iter()
            .map(|symbol| {
                let swept = live.store_blank.is_none() && live.rows.stocks.contains_key(symbol);
                let mark = marks
                    .filter(|_| !swept)
                    .map(|book| book.mark_of_symbol(market, symbol));
                (symbol.clone(), quote_cell(symbol, market, &live, mark))
            })
            .collect(),
        otherwise: blank::unjudgeable("이 종목의 시세를 읽지 않음", "live_sweep", "읽지 않음"),
    }
}

/// The flags column of `symbols` in `market` (module doc).
fn flags(
    root: &Path,
    store: &Store,
    market: &str,
    symbols: &BTreeSet<String>,
    now_ns: i64,
    sources: &mut Vec<Value>,
) -> Column {
    if market == "US" {
        sources.push(source_line(
            "kr_status",
            "NOT_APPLICABLE",
            Some("미장 — KRX 종목 지정은 국장 제도".into()),
        ));
        return Column::blank(blank::not_applicable(
            "미장 종목 — KRX 종목 지정(관리종목 · 투자경고 · 투자위험 · 거래정지 · 정리매매)은 국장 제도이고 미장의 거래 정지 원천은 아직 없음(gaps)",
        ));
    }
    let session = crate::surface_http::outlook::shadow(store.runtime_config())
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(MarketId::Kr)
                .ok_or_else(|| "배포 설정(--shadow-config)에 KR 거래소 달력 없음".to_string())
        })
        .and_then(|calendar| {
            crate::composition::universe_gate::completed_session(calendar.as_ref(), now_ns)
                .ok_or_else(|| "거래소 달력에 완료된 KR 세션 없음".to_string())
        });
    let fresh_from = match session {
        Ok(day) => day,
        Err(why) => {
            sources.push(source_line("kr_status", "NOT_READY", Some(why.clone())));
            return Column::blank(blank::unjudgeable(
                format!("지정 관측의 기준 세션을 정하지 못함 — {why}"),
                "거래소 달력",
                "값 없음",
            ));
        }
    };
    let tickers: Vec<String> = symbols.iter().cloned().collect();
    let (readings, problem) = crate::surface_http::analysis::observed_tags::designations(
        root, &tickers, now_ns, fresh_from,
    );
    sources.push(match &problem {
        None => source_line("kr_status", "OK", None),
        Some(p) => source_line("kr_status", "PARTIAL", Some(p.clone())),
    });
    flag_column(readings, problem)
}

/// The published calendar's data, or why it does not read.
fn calendar_data(store: &Store) -> Result<Value, Value> {
    let published = store.model(Model::Calendar);
    let envelope: Value = serde_json::from_slice(&published.body).map_err(|e| {
        blank::error(
            format!("게시된 달력을 다시 읽지 못함 — {e}"),
            "ui.calendar.v1",
            &e.to_string(),
            None,
        )
    })?;
    match envelope.get("data") {
        Some(data) if data.is_object() => Ok(data.clone()),
        _ => Err(blank::not_ready(
            "달력이 아직 게시되지 않음 — 첫 달력 빌드 뒤",
            None,
            None,
            "",
        )),
    }
}

/// `ui.lists.v1` of `market` at `now_us` (module doc).
pub fn read(store: &Store, market: Option<&str>, now_us: i64) -> Answer {
    let market = check_market(market)?;
    // Where a slow computation's time went (`blocking::Parts`: observation only).
    let mut parts = crate::surface_http::blocking::Parts::new("lists.read", market.to_string());
    let names = store.names();
    let config = store.runtime_config();
    let root = store.instrument().root();
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let opened = open_all(config);
    let mut files = opened.files.clone();
    let mut sources = Vec::new();
    let (day, calendar_why) = day_of(config, market, now_ns);
    let book = Book::new(
        config,
        &opened.instruments,
        Some(store.instrument()),
        now_ns,
    );
    parts.mark("open");
    let mut screen = junk_screen(root, config, market, now_ns);
    let (admitted, _) = crate::surface_http::analysis::bot::entry_grades(config);
    let (runner, screen_problem) = read_runner(
        &opened,
        &names,
        (market, &day, &admitted),
        book.display(),
        &mut screen,
    )?;
    parts.mark("runner");
    parts.note("rows", json!(runner.rows.len()));
    sources.push(match (&calendar_why, day.session) {
        (Some(why), _) => source_line("calendar_session", "NOT_READY", Some(why.clone())),
        (None, None) => source_line(
            "calendar_session",
            "OK",
            Some("오늘은 이 시장의 정규 세션이 없음 — 오늘 무장한 진입이 없음".into()),
        ),
        (None, Some(_)) => source_line("calendar_session", "OK", None),
    });
    sources.push(match &screen_problem {
        None => source_line("junk_filter", "OK", None),
        Some(problem) => source_line("junk_filter", "PARTIAL", Some(problem.clone())),
    });
    let runner_blank = if !config.configured() {
        Some("러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string())
    } else {
        super::not_ready(&opened.files)
    };
    sources.push(match (&runner_blank, opened.instruments.configured()) {
        (Some(why), _) => source_line("runtime_records", "NOT_READY", Some(why.clone())),
        (None, false) => source_line(
            "runtime_records",
            "PARTIAL",
            Some("배포 설정(--shadow-config)이 없어 목록 행의 종목 기호를 정할 수 없음".into()),
        ),
        (None, true) => source_line("runtime_records", "OK", None),
    });
    let ledger = interest_list::read(root);
    files.push(SourceFile {
        name: "desk_interest",
        path: interest_list::DB_FILE.to_string(),
        mtime: None,
        status: match &ledger {
            Ledger::Read { .. } => crate::legacy_import::SourceStatus::Ok,
            Ledger::Missing => crate::legacy_import::SourceStatus::Missing,
            Ledger::Unreadable(_) => crate::legacy_import::SourceStatus::Unreadable,
        },
        blank_reason: match &ledger {
            Ledger::Unreadable(why) => Some(why.clone()),
            _ => None,
        },
    });
    let mut symbols: BTreeSet<String> = runner
        .rows
        .iter()
        .filter_map(|r| r.symbol.clone())
        .collect();
    symbols.extend(ledger.symbols(market));

    // The alert centre's feed as it last served it (`alert_feed::feed_as_served`), else built once.
    let feed = super::alert_feed::feed_as_served(store, market, now_us);
    parts.mark("alert_feed");
    let alert = match &feed {
        Ok((data, _)) => {
            sources.push(source_line("alert_feed", "OK", None));
            alert_column(Ok(data))
        }
        Err(refused) => {
            let why = match refused {
                Refused::Invalid(_, m) | Refused::NotFound(m) | Refused::Unavailable(m) => {
                    m.clone()
                }
            };
            sources.push(source_line("alert_feed", "UNREADABLE", Some(why.clone())));
            alert_column(Err(blank::error(
                format!("알림 센터를 읽지 못함 — {why}"),
                super::alert_feed::ALERT_FEED,
                &why,
                None,
            )))
        }
    };
    let flags = flags(root, store, market, &symbols, now_ns, &mut sources);
    parts.mark("flags");
    let quote = quotes(
        store,
        (market, Some(&book)),
        &symbols,
        now_ns,
        &mut files,
        &mut sources,
    );
    parts.mark("quotes");
    let news = news_column(super::alert_feed::newest_filings(
        root,
        market,
        &symbols,
        now_ns.saturating_sub(super::alert_feed::WINDOW_NS),
        now_ns,
    ));
    parts.mark("filings");
    sources.push(match &news.otherwise {
        why if why["code"] == "NOT_APPLICABLE" => source_line("filings", "OK", None),
        why => source_line("filings", "NOT_READY", text_of(why)),
    });
    let today = local_date(market, now_ns);
    let calendar = calendar_data(store);
    sources.push(match &calendar {
        Ok(_) => source_line("calendar", "OK", None),
        Err(why) => source_line("calendar", "NOT_READY", text_of(why)),
    });
    let event = event_column(
        calendar.as_ref().map_err(Clone::clone),
        market,
        today.as_deref(),
    );
    let columns = Columns {
        alert,
        flags,
        quote,
        news,
        event,
    };
    let mut data = assemble(
        market,
        runner,
        runner_blank,
        &ledger,
        &names,
        &columns,
        sources,
    );
    focus_candidates(
        &mut data,
        &super::focus::Focus::read(&config.state_dirs, now_ns),
    );
    if let Some(moves) = take_moves(&mut data, format!("lists-{market}-{now_us}")) {
        store.keep_lists_moves(market, moves);
    }
    Ok((data, files))
}

/// Today's list moves of one `ui.lists.v1` computation, every one, newest first (2026-10-27: the
/// answer cut them at 200 with `moves_truncated`). The answer carries none — `moves` is `[]` and
/// `moves_paged` says how many and under which `snapshot` — and `GET /api/v1/lists/moves` serves
/// them in pages ([`moves_page`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptMoves {
    pub snapshot: String,
    pub moves: Vec<Value>,
}

/// Moves the `moves` of a computed `ui.lists.v1` data out (`None` when the answer has no move list
/// — `moves` null with why, which stays as it is). `snapshot` names this computation.
pub fn take_moves(data: &mut Value, snapshot: String) -> Option<KeptMoves> {
    let map = data.as_object_mut()?;
    if !map.get("moves").is_some_and(Value::is_array) {
        return None;
    }
    let moves = match map.insert("moves".into(), Value::Array(Vec::new())) {
        Some(Value::Array(moves)) => moves,
        _ => Vec::new(),
    };
    map.insert(
        "moves_paged".into(),
        json!({"total": moves.len(), "snapshot": snapshot}),
    );
    Some(KeptMoves { snapshot, moves })
}

/// `ui.lists_moves.v1` data: the page of `market`'s kept moves at `offset` (whole moves, under the
/// page budget, newest first). No computation kept yet (the server just started) = no move and
/// that said: `snapshot` null with why.
pub fn moves_page(kept: Option<&KeptMoves>, market: &str, offset: usize) -> Value {
    use crate::surface_http::envelope::{PAGE_BUDGET, page_block, page_span};
    let Some(kept) = kept else {
        let mut page = page_block(0, 0, 0, "");
        page["snapshot"] = Value::Null;
        page["snapshot_blank_reason"] = blank::not_ready(
            "이 시장의 세 목록을 서버가 아직 한 번도 계산하지 않음 — 목록을 먼저 읽어야 이동이 있음".to_string(),
            None,
            None,
            "",
        );
        return json!({"market": market, "moves": [], "page": page});
    };
    let (start, end) = page_span(&kept.moves, offset, PAGE_BUDGET);
    json!({
        "market": market,
        "moves": kept.moves[start..end].to_vec(),
        "page": page_block(start, end, kept.moves.len(), &kept.snapshot),
    })
}

/// 정민님 2026-10-22: the candidate list carries the rows near their line (or working) in full and
/// counts the rest by why (`candidate.focus`, [`super::focus`]) — the US list held 921 rows and
/// the envelope cut it to none, its `count` still 921. `count` stays the list's size; a list the
/// runner did not read (`items` null) is left as it is.
fn focus_candidates(data: &mut Value, focus: &super::focus::Focus) {
    let Some(block) = data.get_mut("candidate").and_then(Value::as_object_mut) else {
        return;
    };
    let Some(Value::Array(items)) = block.get_mut("items") else {
        return;
    };
    let (shown, why) = focus.split(std::mem::take(items));
    block.insert("items".into(), Value::Array(shown));
    block.insert("focus".into(), why);
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::sqlite::{self, LeasePolicy, WriterId};

    /// 2026-10-16T01:00:00Z — 10:00 KST on a Friday.
    const NOW_NS: i64 = 1_792_112_400_000_000_000;
    const HOUR_NS: i64 = 3_600_000_000_000;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "host-lists-{tag}-{}-{}",
            std::process::id(),
            NOW_NS
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shadow_config(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("shadow_config.json");
        let doc = json!({
            "schema": "shadow_config.v1",
            "instruments": [
                {"instrument_id": "KR:005930", "venue_symbol": {"market": "KR", "symbol": "005930"}},
                {"instrument_id": "KR:000660", "venue_symbol": {"market": "KR", "symbol": "000660"}},
                {"instrument_id": "US:MSFT", "venue_symbol": {"market": "US", "symbol": "MSFT"}},
            ],
        });
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        path
    }

    /// A current-generation `runtime.sqlite` in `dir` (the runtime's own bootstrap), empty.
    fn runtime_db(dir: &Path) {
        let path = dir.join(read::RUNTIME_DB);
        sqlite::open_with_wal_at(
            &path,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            NOW_NS - HOUR_NS,
            LeasePolicy::DEFAULT,
        )
        .and_then(|mut db| db.release_lease())
        .unwrap();
    }

    fn config(dir: &Path) -> super::super::RuntimeConfig {
        super::super::RuntimeConfig {
            state_dirs: vec![dir.to_path_buf()],
            shadow_configs: vec![shadow_config(dir)],
        }
    }

    fn assembled(dir: &Path, ledger: &Ledger) -> Value {
        let config = config(dir);
        let opened = open_all(&config);
        let names = NameIndex::default();
        let (day, _) = day_of(&config, "KR", NOW_NS);
        let book = Book::new(&config, &opened.instruments, None, NOW_NS);
        let mut screen = |instruments: &[String]| {
            (
                instruments
                    .iter()
                    .map(|i| (i.clone(), Ok(candidate_lists::first_filter_unplaced())))
                    .collect(),
                None,
            )
        };
        let admitted = crate::composition::plan::EntryGrades::default();
        let (runner, _) = read_runner(
            &opened,
            &names,
            ("KR", &day, &admitted),
            book.display(),
            &mut screen,
        )
        .unwrap();
        let blank_why = super::super::not_ready(&opened.files);
        let columns = Columns::blank(&blank::not_ready("시험 — 칸 원천 없음", None, None, ""));
        assemble(
            "KR",
            runner,
            blank_why,
            ledger,
            &names,
            &columns,
            Vec::new(),
        )
    }

    /// One candidate of `instrument` under strategy `strategy` as the registry records it:
    /// discovered at `at`; observing at `at + 1` and its scenario ready (entry `WATCH`) at `at + 2`
    /// with `ready`; armed at `armed`; closed at `closed`.
    fn wire_of(
        instrument: &str,
        strategy: &str,
        at: i64,
        ready: bool,
        armed: Option<i64>,
        closed: Option<i64>,
    ) -> CandidateRecordWire {
        use stock_domain::entry::EntryState;
        use stock_domain::numeric::Price;
        use stock_domain::scenario::{
            Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
        };
        let signal = stock_strategy::lifecycle::DiscoverySignal::new(
            stock_domain::instrument::InstrumentId::new(instrument).unwrap(),
            "base-1",
            Horizon::Days,
            stock_domain::time::Pit4::new(at, at, at, at).unwrap(),
        )
        .unwrap();
        let mut registry = CandidateRegistry::new();
        let id = registry
            .discover(
                &signal,
                &stock_strategy::ir::RawIdentity {
                    strategy_id: strategy.into(),
                    version: "1.0.0".into(),
                },
                stock_domain::discovery::DiscoveryAxis::Structural,
            )
            .unwrap()
            .candidate_id;
        if ready {
            registry
                .advance(
                    &id,
                    stock_domain::candidate::CandidateState::Observing,
                    at + 1,
                )
                .unwrap();
            let scenario = ScenarioEnvelope::new(
                format!("scn-{}", id.as_str()),
                1,
                id.clone(),
                Horizon::Days,
                "돌파 뒤 눌림 확인".into(),
                vec!["BREAKOUT_RETEST".into()],
                ScenarioCoordinates::new(
                    Price::new(23_150, 0).unwrap(),
                    Some(Price::new(22_400, 0).unwrap()),
                    Some(Price::new(24_800, 0).unwrap()),
                    "M15 종가 돌파".into(),
                    at + 30 * 24 * HOUR_NS,
                )
                .unwrap(),
                vec![Invalidation {
                    kind: InvalidationKind::PriceStop,
                    spec: "close < 22400".into(),
                }],
                "S04.pm.v1".into(),
                vec![],
            )
            .unwrap();
            registry.attach_scenario(&id, scenario, at + 2).unwrap();
        }
        if let Some(armed) = armed {
            registry
                .apply_entry_move(&id, EntryState::Watch, EntryState::Armed, armed)
                .unwrap();
        }
        if let Some(closed) = closed {
            registry
                .close(
                    &id,
                    stock_domain::candidate::CandidateTerminalReason::HorizonExpired,
                    closed,
                )
                .unwrap();
        }
        registry
            .records()
            .into_iter()
            .find(|record| record.id == id)
            .unwrap()
    }

    /// `wire` as the runner inserts it (`service::durable::tick`).
    fn insert_wire(conn: &rusqlite::Connection, wire: &CandidateRecordWire) {
        let id = &wire.id;
        conn.execute(
            "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id, \
             strategy_version, structural_scope, horizon, discovery_epoch, state, \
             entry_state, discovery_axis, created_at_ns, revision, row_version, \
             terminal_reason, ended_at_ns, record_json) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,1,?13,?14,?15)",
            rusqlite::params![
                id.as_str(),
                id.instrument_id(),
                id.strategy_id(),
                id.strategy_version(),
                id.structural_scope(),
                id.horizon().code(),
                id.discovery_epoch(),
                wire.state.code(),
                wire.entry.map(|state| state.code()),
                wire.discovery_axis.code(),
                wire.created.decision_at_ns(),
                wire.revision,
                wire.terminal.as_ref().map(|t| t.reason.code()),
                wire.terminal.as_ref().map(|t| t.at_ns),
                serde_json::to_string(wire).unwrap(),
            ],
        )
        .unwrap();
    }

    /// A deployment of `kr` KR and `us` US instruments whose `runtime.sqlite` holds, per instrument
    /// and each of `strategies` strategies, one candidate: closed (most — the latest ones in the
    /// timeline's window), discovered, observing, or ready on watch or armed (in the session, or
    /// before it). The shape of the runner's store: 2026-11-03 it held 45,683 rows, most closed.
    fn populated(tag: &str, kr: usize, us: usize, strategies: usize) -> std::path::PathBuf {
        let dir = scratch(tag);
        runtime_db(&dir);
        let mut instruments = Vec::new();
        for (market, count) in [("KR", kr), ("US", us)] {
            for n in 0..count {
                let symbol = if market == "KR" {
                    format!("{:06}", 100_000 + n)
                } else {
                    format!("U{n:04}")
                };
                instruments.push(json!({
                    "instrument_id": format!("{market}:{symbol}"),
                    "venue_symbol": {"market": market, "symbol": symbol},
                }));
            }
        }
        let doc = json!({"schema": "shadow_config.v1", "instruments": instruments});
        std::fs::write(
            dir.join("shadow_config.json"),
            serde_json::to_vec(&doc).unwrap(),
        )
        .unwrap();
        let mut conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        let tx = conn.transaction().unwrap();
        let mut n: i64 = 0;
        for item in &instruments {
            let instrument = item["instrument_id"].as_str().unwrap();
            for s in 0..strategies {
                n += 1;
                let strategy = format!("W{s:02}");
                // Spread over the last ninety days, the newest in the last hours.
                let at = NOW_NS - 90 * 24 * HOUR_NS + n * 997_000_000_000 % (89 * 24 * HOUR_NS);
                let wire = match n % 40 {
                    0 => wire_of(instrument, &strategy, at, false, None, None),
                    1 => wire_of(instrument, &strategy, at, true, None, None),
                    2 => wire_of(
                        instrument,
                        &strategy,
                        at,
                        true,
                        Some(NOW_NS - HOUR_NS),
                        None,
                    ),
                    3 => wire_of(
                        instrument,
                        &strategy,
                        at,
                        true,
                        Some(NOW_NS - 20 * HOUR_NS),
                        None,
                    ),
                    4 => wire_of(
                        instrument,
                        &strategy,
                        at,
                        true,
                        None,
                        Some(NOW_NS - HOUR_NS),
                    ),
                    _ => wire_of(
                        instrument,
                        &strategy,
                        at,
                        n % 3 == 0,
                        None,
                        Some((at + 3 * HOUR_NS).min(NOW_NS - 1)),
                    ),
                };
                insert_wire(&tx, &wire);
            }
        }
        tx.commit().unwrap();
        dir
    }

    fn populated_config(dir: &Path) -> super::super::RuntimeConfig {
        super::super::RuntimeConfig {
            state_dirs: vec![dir.to_path_buf()],
            shadow_configs: vec![dir.join("shadow_config.json")],
        }
    }

    /// The members as [`runner_lists`] states them: its rows' list and symbol.
    fn members_of_lists(config: &super::super::RuntimeConfig, now_ns: i64) -> Members {
        let mut out = BTreeMap::new();
        for market in ["KR", "US"] {
            let runner = runner_lists(config, &NameIndex::default(), market, now_ns, None)?;
            out.insert(
                market,
                (
                    runner.symbols_on("WATCH").into_iter().collect(),
                    runner.symbols_on("CANDIDATE").into_iter().collect(),
                ),
            );
        }
        Ok(out)
    }

    /// The calendar's members read alone are the members the whole lists state — the same
    /// candidates, list rule and screen — and a screen holding a rule takes the instrument off
    /// both, as on the lists.
    #[test]
    fn the_members_read_alone_are_the_lists_rows() {
        let dir = populated("members", 30, 30, 6);
        let config = populated_config(&dir);
        let members = runner_members(&config, NOW_NS, None).unwrap();
        assert_eq!(Ok(members.clone()), members_of_lists(&config, NOW_NS));
        let (watch, candidate) = (&members["KR"].0, &members["KR"].1);
        assert!(
            !watch.is_empty() && !members["US"].0.is_empty(),
            "{members:?}"
        );
        // Another instant: the members follow the clock as the lists do.
        let later = NOW_NS + 30 * 24 * HOUR_NS;
        assert_eq!(
            runner_members(&config, later, None),
            members_of_lists(&config, later)
        );
        // A screen that holds a rule on every other instrument.
        let opened = open_all(&config);
        let holding = |instruments: &[String]| -> Screened {
            (
                instruments
                    .iter()
                    .enumerate()
                    .map(|(i, id)| {
                        let verdict = if i % 2 == 0 {
                            Err("JUNK_RULE_HOLDS".to_string())
                        } else {
                            Ok(candidate_lists::first_filter_unplaced())
                        };
                        (id.clone(), verdict)
                    })
                    .collect(),
                None,
            )
        };
        let (day, _) = day_of(&config, "KR", NOW_NS);
        let book = Book::new(&config, &opened.instruments, None, NOW_NS);
        let (runner, _) = read_runner(
            &opened,
            &NameIndex::default(),
            (
                "KR",
                &day,
                &crate::composition::plan::EntryGrades::default(),
            ),
            book.display(),
            &mut { holding },
        )
        .unwrap();
        let mut ready = Vec::new();
        for (_, runtime, _) in &opened.deployments {
            let conn = runtime.as_ref().unwrap();
            ready.push(read::lane_rows(conn, "SCENARIO_READY", None, &mut Vec::new()).unwrap());
        }
        let screened = members_of(&ready, &opened.instruments, "KR", &day, &mut { holding });
        assert_eq!(
            screened,
            (runner.symbols_on("WATCH"), runner.symbols_on("CANDIDATE"))
        );
        assert!(screened.0.len() < watch.len(), "{screened:?} {watch:?}");
        assert!(screened.1.len() <= candidate.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A candidate armed inside today's session is a candidate-list member, a watch entry a watch
    /// member — the list rule's two branches over a real NYSE session, as the lists' rows place
    /// them.
    #[test]
    fn an_arm_in_the_session_is_a_candidate_member_as_on_the_lists() {
        use chrono::TimeZone;
        let utc = |day: u32, h: u32, m: u32| {
            chrono::Utc
                .with_ymd_and_hms(2026, 10, day, h, m, 0)
                .unwrap()
                .timestamp_nanos_opt()
                .unwrap()
        };
        let calendar: Arc<dyn MarketCalendar + Send + Sync> =
            Arc::new(stock_data::calendar::us_rules::UsRuleCalendar::nyse("test").unwrap());
        // Wednesday 2026-10-21, 16:00Z — in the NYSE session.
        let now = utc(21, 16, 0);
        let day = Day {
            now_ns: now,
            session: stock_features::sector_context::today_bounds(
                calendar.as_ref(),
                MarketId::Us,
                now,
            ),
            moves_from: Some(utc(21, 4, 0)),
            market: MarketId::Us,
            calendar: Some(calendar.clone()),
        };
        let dir = scratch("armed-member");
        runtime_db(&dir);
        let shadow = dir.join("shadow_config.json");
        let doc = json!({
            "schema": "shadow_config.v1",
            "instruments": [
                {"instrument_id": "US:AAPL", "venue_symbol": {"market": "US", "symbol": "AAPL"}},
                {"instrument_id": "US:MSFT", "venue_symbol": {"market": "US", "symbol": "MSFT"}},
            ],
        });
        std::fs::write(&shadow, serde_json::to_vec(&doc).unwrap()).unwrap();
        let conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        insert_wire(&conn, &armed_wire(utc(21, 12, 0), utc(21, 15, 0)));
        insert_wire(
            &conn,
            &wire_of("US:MSFT", "W02", utc(20, 12, 0), true, None, None),
        );
        let config = super::super::RuntimeConfig {
            state_dirs: vec![dir.clone()],
            shadow_configs: vec![shadow],
        };
        let opened = open_all(&config);
        let ready = vec![read::lane_rows(&conn, "SCENARIO_READY", None, &mut Vec::new()).unwrap()];
        let mut pass = |instruments: &[String]| -> Screened {
            (
                instruments
                    .iter()
                    .map(|i| (i.clone(), Ok(candidate_lists::first_filter_unplaced())))
                    .collect(),
                None,
            )
        };
        let members = members_of(&ready, &opened.instruments, "US", &day, &mut pass);
        assert_eq!(members.1, BTreeSet::from(["AAPL".to_string()]));
        assert_eq!(members.0, BTreeSet::from(["MSFT".to_string()]));
        let book = Book::new(&config, &opened.instruments, None, now);
        let (runner, _) = read_runner(
            &opened,
            &NameIndex::default(),
            ("US", &day, &EntryGrades::default()),
            book.display(),
            &mut pass,
        )
        .unwrap();
        assert_eq!(
            members,
            (runner.symbols_on("WATCH"), runner.symbols_on("CANDIDATE"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `wire` written over its row (`row_version` one more), as the runner updates it.
    fn update_wire(conn: &rusqlite::Connection, wire: &CandidateRecordWire, version: i64) {
        let id = &wire.id;
        let changed = conn
            .execute(
                "UPDATE candidate_record SET state=?2, entry_state=?3, revision=?4, \
                 row_version=?5, terminal_reason=?6, ended_at_ns=?7, record_json=?8 \
                 WHERE candidate_id=?1 AND row_version=?9",
                rusqlite::params![
                    id.as_str(),
                    wire.state.code(),
                    wire.entry.map(|state| state.code()),
                    wire.revision,
                    version + 1,
                    wire.terminal.as_ref().map(|t| t.reason.code()),
                    wire.terminal.as_ref().map(|t| t.at_ns),
                    serde_json::to_string(wire).unwrap(),
                    version,
                ],
            )
            .unwrap();
        assert_eq!(changed, 1);
    }

    /// The closed candidates read off what the last read of the file kept and the closes since
    /// are what the whole table states, step by step: rows written closed, rows written open,
    /// open rows closed, an open row moved, a read in an older snapshot than the kept one, and
    /// another file put in the same place.
    #[test]
    fn the_kept_closed_candidates_follow_the_table() {
        let dir = scratch("closed-kept");
        let path = dir.join(read::RUNTIME_DB);
        let since = NOW_NS - read::TIMELINE_WINDOW_NS;
        let check = |conn: &rusqlite::Connection, step: &str| -> i64 {
            let (mut kept_defects, mut whole_defects) = (Vec::new(), Vec::new());
            let kept = read::closed_candidates(conn, since, &mut kept_defects).unwrap();
            let whole = read::closed_candidates_whole(conn, since, &mut whole_defects).unwrap();
            let ids = |rows: &[read::Candidate]| -> Vec<String> {
                rows.iter()
                    .map(|c| c.record.id.as_str().to_string())
                    .collect()
            };
            assert_eq!(ids(&kept.recent), ids(&whole.recent), "{step}");
            assert_eq!(kept.counts, whole.counts, "{step}");
            assert_eq!(kept_defects.len(), whole_defects.len(), "{step}");
            kept.counts.iter().map(|(_, _, n)| n).sum()
        };
        let instrument = |n: i64| format!("KR:{:06}", 100_000 + n);
        let at = |n: i64| NOW_NS - 10 * 24 * HOUR_NS + n * HOUR_NS;
        let fill = |conn: &rusqlite::Connection, strategy: &str| {
            for n in 0..20 {
                let closed = wire_of(
                    &instrument(n),
                    strategy,
                    at(n),
                    n % 2 == 0,
                    None,
                    Some(at(n) + 3 * HOUR_NS),
                );
                insert_wire(conn, &closed);
            }
            for n in 20..30 {
                let closed = wire_of(
                    &instrument(n),
                    strategy,
                    at(n),
                    true,
                    None,
                    Some(NOW_NS - 5 * HOUR_NS + n),
                );
                insert_wire(conn, &closed);
            }
            for n in 30..40 {
                insert_wire(
                    conn,
                    &wire_of(&instrument(n), strategy, at(n), true, None, None),
                );
            }
        };
        runtime_db(&dir);
        let conn = rusqlite::Connection::open(&path).unwrap();
        fill(&conn, "W01");
        assert_eq!(check(&conn, "first read"), 30);
        assert_eq!(check(&conn, "nothing since"), 30);
        // Rows written closed.
        for n in 40..45 {
            let closed = wire_of(
                &instrument(n),
                "W01",
                at(n),
                true,
                None,
                Some(NOW_NS - 2 * HOUR_NS + n),
            );
            insert_wire(&conn, &closed);
        }
        assert_eq!(check(&conn, "written closed"), 35);
        // Open rows closed.
        for n in 30..34 {
            let closed = wire_of(
                &instrument(n),
                "W01",
                at(n),
                true,
                None,
                Some(NOW_NS - HOUR_NS + n),
            );
            update_wire(&conn, &closed, 1);
        }
        assert_eq!(check(&conn, "closed since"), 39);
        // An open row moved (armed) and rows written open: no close.
        let armed = wire_of(
            &instrument(34),
            "W01",
            at(34),
            true,
            Some(NOW_NS - HOUR_NS),
            None,
        );
        update_wire(&conn, &armed, 1);
        for n in 45..48 {
            insert_wire(
                &conn,
                &wire_of(&instrument(n), "W01", at(n), true, None, None),
            );
        }
        assert_eq!(check(&conn, "moved, written open"), 39);
        // A read in an older snapshot than the kept one.
        let older = rusqlite::Connection::open(&path).unwrap();
        let snapshot = older.unchecked_transaction().unwrap();
        assert_eq!(check(&snapshot, "older, before"), 39);
        for n in 35..37 {
            let closed = wire_of(
                &instrument(n),
                "W01",
                at(n),
                true,
                None,
                Some(NOW_NS - HOUR_NS + n),
            );
            update_wire(&conn, &closed, 1);
        }
        assert_eq!(check(&conn, "newer"), 41);
        assert_eq!(check(&snapshot, "older, after"), 39);
        assert_eq!(check(&conn, "newer again"), 41);
        snapshot.finish().unwrap();
        drop((older, conn));
        // Another file in the same place, with more rows than the kept one saw.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        runtime_db(&dir);
        let conn = rusqlite::Connection::open(&path).unwrap();
        fill(&conn, "X01");
        fill(&conn, "X02");
        assert_eq!(check(&conn, "another file"), 60);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// SQLite's plan of every open-candidate read: off the open rows' partial index
    /// (`ix_candidate_record_open_identity`), never a scan of the whole table — the closed rows
    /// are most of it.
    #[test]
    fn the_open_candidates_are_read_off_the_open_index() {
        let dir = populated("plan", 4, 4, 5);
        let conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        let plan = |sql: &str, arg: Option<&str>| -> String {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let args: Vec<&dyn rusqlite::ToSql> =
                arg.iter().map(|a| a as &dyn rusqlite::ToSql).collect();
            let steps: Vec<String> = stmt
                .query_map(args.as_slice(), |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            steps.join(" | ")
        };
        for (state, detail) in [
            ("SCENARIO_READY", None),
            ("SCENARIO_READY", Some("ARMED")),
            ("OBSERVING", None),
            ("DISCOVERED", None),
        ] {
            let (sql, arg) = read::lane_sql(state, detail);
            let plan = plan(&sql, Some(&arg));
            assert!(
                plan.contains("ix_candidate_record_open_identity"),
                "{state} {detail:?}: {plan}"
            );
        }
        let open = plan(read::OPEN_CANDIDATES, None);
        assert!(open.contains("ix_candidate_record_open_identity"), "{open}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The runner's change markers (`read::change_marks`, read up to once a second while the desk
    /// is read) visit the rows that can move, not the tables: SQLite's step count over a store of
    /// 1,500 closed candidates and 1,500 old day records is a few hundred (the markers before
    /// 2026-11-04 — every row's version, every day record's update and gate instant — took tens
    /// of thousands); and they still move on every candidate write — an open row rewritten, a row
    /// written closed — and on a day record of the recent sessions, and stand when nothing moved.
    #[test]
    fn the_change_marks_scan_no_table_and_move_on_every_write() {
        use rusqlite::StatementStatus;
        let dir = scratch("marks");
        runtime_db(&dir);
        let path = dir.join(read::RUNTIME_DB);
        let conn = rusqlite::Connection::open(&path).unwrap();
        let at = NOW_NS - 40 * 24 * HOUR_NS;
        for n in 0..1_500_i64 {
            let wire = wire_of(
                &format!("KR:{:06}", 100_000 + n),
                "W00",
                at + n,
                n % 2 == 0,
                None,
                Some(at + n + HOUR_NS),
            );
            insert_wire(&conn, &wire);
        }
        let mut open = Vec::new();
        for n in 0..3_i64 {
            let wire = wire_of(
                &format!("US:U{n:04}"),
                "W01",
                NOW_NS - HOUR_NS,
                true,
                None,
                None,
            );
            insert_wire(&conn, &wire);
            open.push(wire.id.as_str().to_string());
        }
        let day = |session: &str, symbol: &str, at: i64, gate: Option<i64>| {
            conn.execute(
                "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, \
                 score_ppm, indicators_json, first_seen_ns, updated_ns, gate_verdict, gate_codes, \
                 gate_detail_json, gate_at_ns) VALUES (?1, 'KR', ?2, 'W00@1.0.0', 'PB', 'A', \
                 500000, '[]', ?3, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    session,
                    symbol,
                    at,
                    gate.map(|_| "PASS"),
                    gate.map(|_| "PASS"),
                    gate.map(|_| "{}"),
                    gate,
                ],
            )
            .unwrap();
        };
        for n in 0..1_500 {
            day("2026-09-01", &format!("{:06}", 100_000 + n), 1 + n, None);
        }
        day("2026-10-15", "005930", 2_000, None);
        let floor = "2026-10-08";
        let steps = |sql: &str, args: &[&dyn rusqlite::ToSql]| -> i32 {
            let mut stmt = conn.prepare(sql).unwrap();
            let _: i64 = stmt
                .query_row(args, |r| r.get::<_, Option<i64>>(0))
                .unwrap()
                .unwrap_or(0);
            stmt.get_status(StatementStatus::VmStep)
        };
        let now = steps(read::RUNTIME_MARKS, &[&floor]);
        let before = steps(
            "SELECT (SELECT max(issued) FROM engine_sequence), \
             (SELECT count(*) FROM candidate_record), \
             (SELECT sum(row_version) FROM candidate_record), \
             (SELECT max(updated_ns) FROM candidate_day), \
             (SELECT max(gate_at_ns) FROM candidate_day)",
            &[],
        );
        assert!(now < 600, "the markers took {now} steps");
        assert!(before > 10_000, "the markers before took {before} steps");

        let dirs = [dir.clone()];
        let marks = || read::change_marks_from(&dirs, floor);
        let first = marks();
        assert_eq!(marks(), first, "nothing moved");
        // An open row rewritten (its version moves by one, `lifecycle.sql`).
        conn.execute(
            "UPDATE candidate_record SET row_version = row_version + 1 WHERE candidate_id = ?1",
            [&open[0]],
        )
        .unwrap();
        let rewritten = marks();
        assert_ne!(rewritten, first, "an open row rewritten");
        // A row written closed.
        let wire = wire_of("KR:900001", "W02", at, false, None, Some(at + HOUR_NS));
        insert_wire(&conn, &wire);
        let inserted = marks();
        assert_ne!(inserted, rewritten, "a row written closed");
        // A day record of a recent session written, then its gate verdict.
        day("2026-10-16", "000660", 3_000, None);
        let day_written = marks();
        assert_ne!(day_written, inserted, "a recent day record");
        conn.execute(
            "UPDATE candidate_day SET gate_verdict = 'PASS', gate_codes = 'PASS', \
             gate_detail_json = '{}', gate_at_ns = 3001 WHERE symbol = '000660'",
            [],
        )
        .unwrap();
        assert_ne!(marks(), day_written, "a recent gate verdict");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The day's closes the lists read off their kept closes (`read::closed_since`) are the rows of
    /// the scan they replaced, in its order — after new closes, and for a reader whose snapshot
    /// is older than the kept state (a transaction begun before a close another reader took):
    /// its own snapshot's rows.
    #[test]
    fn the_closes_since_are_the_scans_rows_on_every_snapshot() {
        let dir = scratch("closed-since");
        runtime_db(&dir);
        let path = dir.join(read::RUNTIME_DB);
        let writer = rusqlite::Connection::open(&path).unwrap();
        let older = rusqlite::Connection::open(&path).unwrap();
        let scan = |conn: &rusqlite::Connection, from: i64| -> Vec<i64> {
            let mut stmt = conn
                .prepare(
                    "SELECT rowid FROM candidate_record WHERE state = 'CLOSED' \
                     AND ended_at_ns >= ?1 ORDER BY ended_at_ns DESC, candidate_id",
                )
                .unwrap();
            stmt.query_map([from], |r| r.get(0))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        let at = NOW_NS - 20 * 24 * HOUR_NS;
        let close = |n: i64, ended: i64| {
            let instrument = format!("KR:{:06}", 200_000 + n);
            let wire = wire_of(&instrument, "W00", at, n % 3 == 0, None, Some(ended));
            insert_wire(&writer, &wire);
        };
        for n in 0..60_i64 {
            // Pairs closed at one instant: the id decides their order.
            close(n, at + (3 + n / 2) * HOUR_NS);
        }
        let froms = [at, at + 13 * HOUR_NS, at + 32 * HOUR_NS, NOW_NS];
        for from in froms {
            assert_eq!(
                read::closed_since(&writer, "test", from).unwrap(),
                scan(&writer, from)
            );
        }
        // A reader's snapshot taken, then two more closes another reader takes first.
        older.execute_batch("BEGIN").unwrap();
        let before = scan(&older, at);
        close(60, at + 43 * HOUR_NS);
        close(61, at + 43 * HOUR_NS);
        assert_eq!(
            read::closed_since(&writer, "test", at).unwrap(),
            scan(&writer, at)
        );
        assert_eq!(read::closed_since(&older, "test", at).unwrap(), before);
        older.execute_batch("COMMIT").unwrap();
        for from in froms {
            assert_eq!(
                read::closed_since(&writer, "test", from).unwrap(),
                scan(&writer, from),
                "after the older read"
            );
        }
        drop((writer, older));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// DESK-1101-RUN P0-9 method (2026-11-03, `importer.tick` parts 11-01..11-03: `calendar_lists`
    /// p50 0.86 s · p95 8.2 s, `runtime_read` p50 0.53 s): a store of the runner's shape — 50,000
    /// candidates, 1 in 10 open — read the old way and the new, warm, ten times each; the answers
    /// are the same. `cargo test --release -p stock-host --lib members_bench -- --ignored
    /// --nocapture`.
    #[test]
    #[ignore = "benchmark: run by hand in release"]
    fn members_bench() {
        let dir = populated("bench", 1_000, 1_000, 25);
        let config = populated_config(&dir);
        let conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM candidate_record", [], |r| r.get(0))
            .unwrap();
        let open: i64 = conn
            .query_row(
                "SELECT count(*) FROM candidate_record WHERE state <> 'CLOSED'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let bytes = std::fs::metadata(dir.join(read::RUNTIME_DB)).unwrap().len();
        println!(
            "candidate_record rows {rows} open {open} file {} MB",
            bytes >> 20
        );
        let time = |label: &str, run: &mut dyn FnMut()| {
            run();
            let mut took: Vec<f64> = (0..10)
                .map(|_| {
                    let started = std::time::Instant::now();
                    run();
                    started.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            took.sort_by(f64::total_cmp);
            println!("{label:44} p50 {:8.1} ms  max {:8.1} ms", took[5], took[9]);
        };
        let (old, new) = (
            members_of_lists(&config, NOW_NS),
            runner_members(&config, NOW_NS, None),
        );
        assert_eq!(old, new);
        let (watch, candidate) = new.as_ref().map_or((0, 0), |m| {
            (
                m["KR"].0.len() + m["US"].0.len(),
                m["KR"].1.len() + m["US"].1.len(),
            )
        });
        println!("members watch {watch} candidate {candidate}");
        time("calendar_lists old (runner_lists KR + US)", &mut || {
            let _ = members_of_lists(&config, NOW_NS);
        });
        time("calendar_lists new (runner_members)", &mut || {
            let _ = runner_members(&config, NOW_NS, None);
        });
        let ready_old = "SELECT candidate_id, instrument_id, record_json FROM candidate_record \
                         WHERE state = ?1 ORDER BY created_at_ns DESC, candidate_id";
        let (ready_new, _) = read::lane_sql("SCENARIO_READY", None);
        time("lane SCENARIO_READY old (state = ?1)", &mut || {
            let _ = read::candidate_rows(&conn, ready_old, &[&"SCENARIO_READY"], &mut Vec::new());
        });
        time("lane SCENARIO_READY new (open index)", &mut || {
            let _ = read::candidate_rows(&conn, &ready_new, &[&"SCENARIO_READY"], &mut Vec::new());
        });
        let since = NOW_NS - read::TIMELINE_WINDOW_NS;
        let old_closed = |conn: &rusqlite::Connection| {
            let mut defects = Vec::new();
            let recent = read::candidate_rows(
                conn,
                &format!(
                    "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE state = 'CLOSED' AND ended_at_ns >= ?1 ORDER BY ended_at_ns DESC, candidate_id LIMIT {}",
                    read::ROW_CAP
                ),
                &[&since],
                &mut defects,
            )
            .unwrap();
            let mut stmt = conn
                .prepare("SELECT instrument_id, terminal_reason, count(*) FROM candidate_record WHERE state = 'CLOSED' GROUP BY instrument_id, terminal_reason")
                .unwrap();
            let counts: Vec<(String, String, i64)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            (recent, counts, defects)
        };
        let (recent, counts, _) = old_closed(&conn);
        let closed = read::closed_candidates(&conn, since, &mut Vec::new()).unwrap();
        let ids = |rows: &[read::Candidate]| -> Vec<String> {
            rows.iter()
                .map(|c| c.record.id.as_str().to_string())
                .collect()
        };
        assert_eq!(ids(&closed.recent), ids(&recent));
        assert_eq!(closed.counts, counts);
        println!("closed recent {} counts {}", recent.len(), counts.len());
        time("closed old (window + counts, two scans)", &mut || {
            let _ = old_closed(&conn);
        });
        time("closed new, whole (one pass)", &mut || {
            let _ = read::closed_candidates_whole(&conn, since, &mut Vec::new());
        });
        time("closed new, kept (nothing closed since)", &mut || {
            let _ = read::closed_candidates(&conn, since, &mut Vec::new());
        });
        time("runtime_facts (new, whole)", &mut || {
            let _ = read::runtime_facts(&conn, NOW_NS);
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One US candidate made ready at `ready` and armed at `armed`, as the registry records it.
    fn armed_wire(ready: i64, armed: i64) -> CandidateRecordWire {
        use stock_domain::entry::EntryState;
        use stock_domain::numeric::Price;
        use stock_domain::scenario::{
            Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
        };
        let signal = stock_strategy::lifecycle::DiscoverySignal::new(
            stock_domain::instrument::InstrumentId::new("US:AAPL").unwrap(),
            "base-1",
            Horizon::Days,
            stock_domain::time::Pit4::new(ready - 2, ready - 2, ready - 2, ready - 2).unwrap(),
        )
        .unwrap();
        let mut registry = CandidateRegistry::new();
        let id = registry
            .discover(
                &signal,
                &stock_strategy::ir::RawIdentity {
                    strategy_id: "W01".into(),
                    version: "1.0.0".into(),
                },
                stock_domain::discovery::DiscoveryAxis::Structural,
            )
            .unwrap()
            .candidate_id;
        registry
            .advance(
                &id,
                stock_domain::candidate::CandidateState::Observing,
                ready - 1,
            )
            .unwrap();
        let scenario = ScenarioEnvelope::new(
            "scn-us".into(),
            1,
            id.clone(),
            Horizon::Days,
            "돌파 뒤 눌림 확인".into(),
            vec!["BREAKOUT_RETEST".into()],
            ScenarioCoordinates::new(
                Price::new(23_150, 0).unwrap(),
                Some(Price::new(22_400, 0).unwrap()),
                Some(Price::new(24_800, 0).unwrap()),
                "M15 종가 돌파".into(),
                ready + 30 * 24 * HOUR_NS,
            )
            .unwrap(),
            vec![Invalidation {
                kind: InvalidationKind::PriceStop,
                spec: "close < 22400".into(),
            }],
            "S04.pm.v1".into(),
            vec![],
        )
        .unwrap();
        registry.attach_scenario(&id, scenario, ready).unwrap();
        registry
            .apply_entry_move(&id, EntryState::Watch, EntryState::Armed, armed)
            .unwrap();
        registry
            .records()
            .into_iter()
            .find(|record| record.id == id)
            .unwrap()
    }

    /// The record keeps its last entry step only and a wait steps it too, so the moves come from
    /// the instants that do not drift: a scenario ready in the window is `WATCH_ADDED` at its
    /// readiness; an arm last judged inside a session that has since closed went back to watch at
    /// that close (`DEMOTED`, `SESSION_CLOSE`, also the row's `since`); an arm last judged before
    /// the open (premarket) was never on the candidate list since — no demotion, `since` unknown.
    #[test]
    fn list_moves_come_from_the_instants_that_do_not_drift() {
        use chrono::TimeZone;
        let utc = |day: u32, h: u32, m: u32| {
            chrono::Utc
                .with_ymd_and_hms(2026, 10, day, h, m, 0)
                .unwrap()
                .timestamp_nanos_opt()
                .unwrap()
        };
        let calendar: Arc<dyn MarketCalendar + Send + Sync> =
            Arc::new(stock_data::calendar::us_rules::UsRuleCalendar::nyse("test").unwrap());
        let day_at = |now: i64| Day {
            now_ns: now,
            session: stock_features::sector_context::today_bounds(
                calendar.as_ref(),
                MarketId::Us,
                now,
            ),
            moves_from: Some(utc(19, 0, 0)),
            market: MarketId::Us,
            calendar: Some(calendar.clone()),
        };
        // Wednesday 2026-10-21: ready 12:00Z, judged armed at 15:00Z (in the session); read the
        // next morning before the open.
        let (ready, armed) = (utc(21, 12, 0), utc(21, 15, 0));
        let day = day_at(utc(22, 12, 0));
        let (open, close) = day.session_of(armed).unwrap();
        assert!(open <= armed && armed < close && close <= day.now_ns);
        let wire = armed_wire(ready, armed);
        let placed = place_wire(&wire, day.session, day.now_ns).unwrap().unwrap();
        assert_eq!(placed, (List::Watch, "LISTS_SESSION_PASSED"));
        let moves = moves_onto(&wire, placed, &day, Some(armed));
        assert_eq!(
            moves,
            [
                (ready, "WATCH_ADDED", ("NONE", "WATCH"), "SCENARIO_READY"),
                (close, "DEMOTED", ("CANDIDATE", "WATCH"), "SESSION_CLOSE"),
            ]
        );
        assert_eq!(demoted_at(&wire, &day), Some(close));
        // Judged armed before Wednesday's open, read at 13:00Z (still before it): it was never on
        // the candidate list since that judgement.
        let premarket = armed_wire(ready, utc(21, 12, 30));
        let day = day_at(utc(21, 13, 0));
        let placed = place_wire(&premarket, day.session, day.now_ns)
            .unwrap()
            .unwrap();
        assert_eq!(placed, (List::Watch, "LISTS_SESSION_PASSED"));
        assert_eq!(demoted_at(&premarket, &day), None);
        assert_eq!(
            moves_onto(&premarket, placed, &day, Some(utc(21, 12, 30))),
            [(ready, "WATCH_ADDED", ("NONE", "WATCH"), "SCENARIO_READY")]
        );
        // In the session it is on the candidate list, and the left-from rule says so at a close
        // inside it.
        let day = day_at(utc(21, 16, 0));
        assert_eq!(
            place_wire(&wire, day.session, day.now_ns).unwrap().unwrap(),
            (List::Candidate, "LISTS_ARMED_IN_SESSION")
        );
        assert_eq!(left_from(&wire, &day, utc(21, 16, 0)), Some("CANDIDATE"));
        assert_eq!(left_from(&wire, &day, utc(22, 16, 0)), Some("WATCH"));
        // FIX-1025 E10: the runner's written arm inside the session is the promotion — the
        // row's `since` and a `PROMOTED` move at it; an arm judged before the open is neither,
        // and no written arm is no move.
        let placed = (List::Candidate, "LISTS_ARMED_IN_SESSION");
        assert_eq!(promoted_at(List::Candidate, &day, Some(armed)), Some(armed));
        assert_eq!(
            moves_onto(&wire, placed, &day, Some(armed)),
            [
                (ready, "WATCH_ADDED", ("NONE", "WATCH"), "SCENARIO_READY"),
                (armed, "PROMOTED", ("WATCH", "CANDIDATE"), "CANDIDATE_ARMED"),
            ]
        );
        assert_eq!(
            promoted_at(List::Candidate, &day, Some(utc(21, 12, 30))),
            None
        );
        assert_eq!(promoted_at(List::Watch, &day, Some(armed)), None);
        assert_eq!(moves_onto(&wire, placed, &day, None).len(), 1);
    }

    /// Every move reaches the desk: the answer keeps none (`moves: []`, `moves_paged` says how many
    /// and under which snapshot), the pages joined are every move in order, each page under the
    /// envelope cap; a `null` move list stays `null`; no kept computation is said.
    #[test]
    fn moves_leave_the_answer_and_come_back_in_pages() {
        let moves: Vec<Value> = (0..5_000)
            .map(|i| json!({"candidate_id": format!("c-{i:05}"), "kind": "WATCH_ADDED", "pad": "x".repeat(300)}))
            .collect();
        let mut data = json!({"market": "KR", "moves": moves.clone()});
        let kept = take_moves(&mut data, "lists-KR-1".into()).expect("a move list");
        assert_eq!(data["moves"], json!([]));
        assert_eq!(
            data["moves_paged"],
            json!({"total": 5_000, "snapshot": "lists-KR-1"})
        );
        let (mut offset, mut seen, mut pages) = (0usize, Vec::new(), 0);
        loop {
            let page = moves_page(Some(&kept), "KR", offset);
            assert!(page.to_string().len() < crate::surface_http::envelope::MAX_BODY_BYTES);
            assert_eq!(page["page"]["snapshot"], "lists-KR-1");
            assert_eq!(page["page"]["total"], 5_000);
            seen.extend(page["moves"].as_array().unwrap().iter().cloned());
            pages += 1;
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = usize::try_from(next).unwrap(),
                None => break,
            }
        }
        assert!(pages >= 2, "{pages}");
        assert_eq!(seen, moves);
        let mut blank_moves = json!({"moves": null, "moves_blank_reason": {"code": "NOT_READY"}});
        assert!(take_moves(&mut blank_moves, "s".into()).is_none());
        assert!(blank_moves["moves"].is_null() && blank_moves.get("moves_paged").is_none());
        let none = moves_page(None, "US", 0);
        assert_eq!(none["moves"], json!([]));
        assert!(none["page"]["snapshot"].is_null());
        assert_eq!(none["page"]["snapshot_blank_reason"]["code"], "NOT_READY");
        assert!(blank::reasonless_nulls(&none).is_empty(), "{none}");
    }

    /// A runtime with no open candidate: both lists read and empty (a count of 0, not `null`), no
    /// move today; no `null` without its reason.
    #[test]
    fn an_empty_runtime_has_empty_lists_not_unknown_ones() {
        let dir = scratch("lists");
        runtime_db(&dir);
        let data = assembled(&dir, &Ledger::Missing);
        assert_eq!(data["market"], "KR");
        for block in ["watch", "candidate"] {
            assert_eq!(data[block]["items"], json!([]), "{block}");
            assert_eq!(data[block]["count"], 0, "{block}");
        }
        assert_eq!(data["moves"], json!([]));
        assert!(data["row_defects"].as_array().unwrap().is_empty());
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An older `runtime.sqlite` (generation 27, no list tables) is no list — `NOT_READY` with the
    /// opener's reason, never an empty list.
    #[test]
    fn an_old_runtime_db_is_not_ready_not_empty() {
        let dir = scratch("old");
        let conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        conn.pragma_update(None, "user_version", 27).unwrap();
        drop(conn);
        let data = assembled(&dir, &Ledger::Missing);
        assert!(data["watch"]["items"].is_null());
        assert!(data["candidate"]["items"].is_null());
        assert!(
            data["watch"]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("세대 27")
        );
        assert!(data["moves"].is_null());
        assert_eq!(data["moves_blank_reason"]["code"], "NOT_READY");
        assert!(blank::reasonless_nulls(&data).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The interest ledger's three states: none (nothing ever added — an empty list), read (the
    /// owner's order, each item's `on`), unreadable (`null` with why — never an empty list).
    #[test]
    fn the_interest_ledger_states_are_said() {
        let dir = scratch("interest");
        runtime_db(&dir);
        let missing = assembled(&dir, &Ledger::Missing);
        assert_eq!(missing["interest"]["ledger"]["status"], "MISSING");
        assert_eq!(missing["interest"]["items"], json!([]));
        for (symbol, at) in [("035720", 1), ("005930", 2)] {
            interest_list::record(
                &dir,
                &interest_list::Command::Add {
                    market: "KR".into(),
                    symbol: symbol.into(),
                    note: None,
                },
                "operator",
                NOW_NS - 10 * HOUR_NS + at,
            )
            .unwrap();
        }
        let read = assembled(&dir, &interest_list::read(&dir));
        assert_eq!(read["interest"]["ledger"]["status"], "OK");
        let items = read["interest"]["items"].as_array().unwrap();
        assert_eq!(items[0]["symbol"], "035720");
        assert_eq!(items[0]["on"], json!([]));
        assert_eq!(items[1]["symbol"], "005930");
        // On no list (no open candidate) and no lot holds it.
        assert_eq!(items[1]["on"], json!([]));
        assert!(
            blank::reasonless_nulls(&read).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&read)
        );
        let broken = assembled(
            &dir,
            &Ledger::Unreadable("시험 — 데이터베이스가 아님".into()),
        );
        assert_eq!(broken["interest"]["ledger"]["status"], "UNREADABLE");
        assert!(broken["interest"]["items"].is_null());
        assert_eq!(broken["interest"]["items_blank_reason"]["code"], "ERROR");
        assert!(blank::reasonless_nulls(&broken).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `on`: the runner's lists by venue symbol, then a held lot, in that order.
    #[test]
    fn on_states_the_lists_and_a_held_lot_in_order() {
        let set = |s: &[&str]| {
            s.iter()
                .map(|x| (*x).to_string())
                .collect::<BTreeSet<String>>()
        };
        let (watch, candidate, held) = (
            set(&["005930"]),
            set(&["000660"]),
            set(&["005930", "035720"]),
        );
        assert_eq!(
            on_lists("005930", &watch, &candidate, &held),
            ["WATCH", "HELD"]
        );
        assert_eq!(on_lists("000660", &watch, &candidate, &held), ["CANDIDATE"]);
        assert_eq!(on_lists("035720", &watch, &candidate, &held), ["HELD"]);
        assert!(on_lists("373220", &watch, &candidate, &held).is_empty());
    }

    /// The alert column keeps each symbol's newest group, the feed's own values.
    #[test]
    fn the_latest_alert_is_the_newest_group_of_the_symbol() {
        let feed = json!({"groups": [
            {"symbol": "005930", "kind": "FILING", "tier": 4, "tier_code": "INTEREST", "last_at": "2026-10-16T00:10:00.000000Z", "muted": false},
            {"symbol": "005930", "kind": "CANDIDATE_ARMED", "tier": 3, "tier_code": "CANDIDATE", "last_at": "2026-10-16T00:40:00.000000Z", "muted": false},
        ]});
        let column = alert_column(Ok(&feed));
        let cell = column.cells["005930"].as_ref().unwrap();
        assert_eq!(cell["kind"], "CANDIDATE_ARMED");
        assert_eq!(cell["tier"], 3);
        assert_eq!(column.otherwise["code"], "NOT_APPLICABLE");
    }

    /// The next event is the symbol's earliest earnings row dated today or later.
    #[test]
    fn the_next_event_is_the_earliest_earnings_row_from_today() {
        let calendar = json!({"rows": [
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-10", "earnings": {"basis": "pattern", "estimated": true}},
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-30", "earnings": {"basis": "pattern", "estimated": true}},
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-20", "earnings": {"basis": "deadline", "estimated": false}},
            {"kind": "MACRO", "market": "KR", "code": "BOK", "date": "2026-10-17"},
        ]});
        let column = event_column(Ok(&calendar), "KR", Some("2026-10-16"));
        let cell = column.cells["005930"].as_ref().unwrap();
        assert_eq!(cell["date"], "2026-10-20");
        assert_eq!(cell["basis"], "deadline");
        assert!(!column.cells.contains_key("BOK"));
    }
}
