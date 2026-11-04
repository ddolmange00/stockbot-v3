//! `ui.alert_feed.v1` — the desk alert centre's feed (`plan/impl/DESK-1018.md` §3.4, contract
//! C4; f1 2026-10-18): `GET /api/v1/runtime/alert-feed?market=KR|US`, read on request
//! (`source.kind = RUNTIME`) and polled by the desk shell with `If-None-Match`.
//!
//! No `/ws/v1` topic: only the importer-tick models are invalidated over the socket
//! (`hub::TOPICS`); the request-time runner models this sits beside —
//! `ui.runtime_holding_events.v1`, `ui.portfolio_risk.v1`, `ui.scenario_board.v1` — have none,
//! and so has this one. The body depends only on the sources (no request clock in it), so an
//! unchanged source state answers `304`.
//!
//! # Rows are state transitions, derived — never stored
//!
//! A row is one transition of `(symbol, kind, state)`: the same state continuing raises nothing,
//! because each row *is* one timestamped source fact (an order, a fill, a decision link, a
//! candidate close, a filing). The feed is derived from those facts inside [`WINDOW_NS`] on every
//! read, so a desk restart replays exactly the same rows and never fires one twice; there is no
//! alert store. Two rows with one key are one transition (the earliest kept).
//!
//! | tier | kind | source |
//! |---|---|---|
//! | ① `HOLDING_PROTECTION` | `LIVE_APPROVAL_CHANGED` | `runtime.sqlite` `alert_event` rows of kind `LIVE_APPROVAL_CHANGED` — a live account's ON or OFF the runtime accepted, written in the transaction of its receipt (`service::durable::control`, F25 LIVE-5): the account, `ON` / `OFF` at the receipt's instant (`RUNTIME_RECEIPT`), and its provenance — the command id, the operator SID the OS stated, the request's sha256 — as the row's `detail` |
//! | ① `HOLDING_PROTECTION` | `NEAR_STOP` · `NEAR_STOP_CLEARED` | the sell-slot read model `ui.sell_slot.v1` (`analysis::sell_slot::read`, the route's own function): each stop line's `near_stop` (stop + T2.5's `NEAR_STOP_DISARM` × entry D1 ATR14 — the model's value, never a copy) against the slot's `bid`, at or under = near (the model's own rule, `TpWindow::near`) — a live state, "Near the stop line" below |
//! | | `TP1_HALF_STOP_FILLED` | a fill of the `TP1_GUARD_STOP` sell — the guarded half's protective sale (G2-T3 M1: ① like every protective fill; its placement is a `PROTECTIVE_SELL_PLACED`) |
//! | | `PROTECTIVE_SELL_PLACED` · `PROTECTIVE_SELL_FILLED` | `execution.sqlite` `orders` (`submitted_at_ns`) / `fills` (`occurred_at_ns`) of a PM sell (`pm:<lot>:<cause>:<ns>`) whose plan's purpose is `PROTECTIVE_EXIT` (`runtime.sqlite` `execution_intents.request_json` `$.plan.purpose`, the runner's own stamp — a sell whose purpose does not read is shown here too and says so) |
//! | | `EXIT_REJECTED` | `execution.sqlite` `execution_events` `PreflightDenied` (execd's checks — the order never left) or `Rejected` (the venue's answer, its code and message) of a PM `SELL` whose `orders` row ended `REJECTED`, whatever its plan's purpose: one row per exit — the lot's PM cause — and trading day, at its first refusal (`ORDER_REFUSED`), its text the count, the first and last instants and the last refusal's refuser, code and words, its `detail` the count per code (FIX-1029, `exit_rejected_rows`) |
//! | ② `HOLDING_EVENT` | `TP1_HALF_STOP_SET` | `runtime.sqlite` `manage_hold_record` rows of reason `PM_TP1_GUARD_SET` — management's record of the TP1 touch that drew the guarded half's stop (FLOW-1018 §1-7, `ManageOutput::Recorded`), at the tick that decided it |
//! | | `BREAKEVEN_MOVE` | `runtime.sqlite` `lot_note` `STOP_RAISE` notes of rule `BREAKEVEN_ARM` · `STRUCTURE_BREAKEVEN` — management's stop raise to break-even, its `from` → `level` (`values_json`), at the note's instant |
//! | | `PYRAMID_ADD` | `execution.sqlite` `orders` BUY of a PM intent of cause `PYRAMID` (⑥.5 불타기) · `HUMAN_ADD` (a person's add), at the decision instant its id carries (`PM_DECISION`) — an add that was held (cash, cap) placed no order and is not here |
//! | | `ADVERSE_ACTION` | `execution.sqlite` `orders` SELL of a PM intent of cause `ADVERSE_DISCLOSURE` (all of it) · `ADVERSE_REDUCE` (a third) — the runner acting on a filing, at its decision instant; a protective one is also its ① `PROTECTIVE_SELL_PLACED` (the order), as before |
//! | | `ADVERSE_FILING` | a held symbol's filing the F4 judge counts as adverse (`stock_strategy::disclosure` `classify` · `classify_offering` `reduces()` — the rule `scan_setups::adverse_feeds` reads), from the lake's DART list (`dart_filings`) / SEC list (`sec_filings`) |
//! | | `HELD_NEWS_TONE` | a held symbol's news verdict moving — the same verdict and rule as ④ `NEWS_TONE` ("News tone" below), shown for information only: the runner neither reads it nor orders on it (its adverse-filing response is `ADVERSE_ACTION`, the filing judge) |
//! | | `EARNINGS_D1` | the earnings axis as `ui.runtime_holding_events.v1` joins it — the KR calendar's `basis = pattern` rows (a statutory deadline is not a date) and every market's announced rows of `earnings_events.v1` (OVERHAUL-1103 O-17): the day before and the day itself |
//! | | `LOT_REBASED` | `execution_lot_actions` (a capital action applied to the lot book, LIVE-12) |
//! | | `SELL_FILLED` | a fill of a PM sell that is not protective (take-profit, reduce, discretionary exit) |
//! | ③ `CANDIDATE` | `CANDIDATE_DROPPED` | `candidate_record` closed for `THESIS_INVALIDATED` · `STRUCTURE_LOST` · `HORIZON_EXPIRED` · `EVIDENCE_STALE` · `GRADE_DEMOTED` (`LOT_CLOSED` and `SUPERSEDED` are not drops) |
//! | | `CANDIDATE_ARMED` | `runtime.sqlite` `alert_event` rows of kind `CANDIDATE_ARMED` — the runner's arm (`ScanOutput::Armed`, `composition/runner.rs`), written once at the tick that armed it (FIX-1025 E10: the candidate record keeps its last entry step only, which every wait evaluation steps); an arm judged inside the session is also its promotion onto today's candidate list (`LIST_PROMOTED`), so that move is this row's `detail`, not a second row |
//! | | `SCENARIO_REVISED` | `runtime.sqlite` `alert_event` rows of kind `SCENARIO_REVISED` — the runner's scenario revision (its playbook code, `detail_json` `revision` and the factory's words), written at the tick that attached it (`candidate_scenario_history` keeps no instant) |
//! | | `LIST_WATCH_ADDED` · `LIST_DEMOTED` · `LIST_DROPPED` | the lists' own moves over `candidate_record` in the window ([`super::lists::moves_onto`] · [`super::lists::left_from`] — the runner's list rule over the instants the record keeps that do not drift: a scenario ready, the close of the session an arm was last judged in, a close) — "List moves" below |
//! | ④ `INTEREST` | `FILING` | a rule-read filing (`title_kept` · `sec_kept`) of an open candidate's symbol, one the owner asked about in the analysis / report queues' window (`analysis_request::WINDOW_HOURS`, the `interest-symbols` rule) or one in the owner's interest list (C10, [`super::super::interest_list`]), not held |
//! | | `NEWS_TONE` | the news verdict of the same symbols moving (호재 · 악재 · 중립 — the headlines' tone counts of the recent days, `stock_analysis::news_tone`, its rule `news_tone::RULE`), from the lake's news list (`company_news.v1`) — "News tone" below |
//!
//! The owner's interest list (C10, the desk's own ledger) adds its symbols to ④; a ledger that
//! does not read adds none and says so in the `interest_list` source line.
//!
//! # Written rows (`alert_event`, FIX-1025 E10)
//!
//! Every row above is derived from a fact the runner and execd keep for their own work, except
//! the instants no such fact holds: the arm, the scenario revision and the junk census. Those the
//! runner writes itself, inside its tick's own commit and only when they move
//! (`stock_domain::sqlite::day_records::write_alert_event`, pruned after seven days), and the
//! feed reads those rows only ([`alert_event_rows`], the `runner_alerts` source line). A row of
//! `LIST_PROMOTED` is not raised: the promotion is the arm's own instant, its row's `detail`.
//!
//! # List moves (③)
//!
//! The moves are the lists' own ([`super::lists`], module doc "moves") read over the window: a
//! scenario ready (`LIST_WATCH_ADDED`, `SCENARIO_READY`), an arm last judged inside a session
//! that has closed (`LIST_DEMOTED` at that close, `SESSION_CLOSE` — read only where the
//! deployment's exchange calendar reads, else the `candidate_lists` line says so), a close
//! (`LIST_DROPPED`, `CANDIDATE_CLOSED`). A drop that *is* a candidate close already shown
//! ([`candidate_rows`], the same candidate within [`FOLD_WINDOW_NS`]) is no second alert: it is
//! folded into that row's `detail` and counted in the `candidate_lists` line. A drop because the
//! lot opened is no alert (the position's own alerts follow it). The lists' first-filter screen
//! (display only, `ui.lists.v1`) is not read here: a move of a candidate it hides is still a row.
//!
//! # News tone (②④, 정민님 2026-10-18 ② — news by content, not by count)
//!
//! A held or ④ symbol's news verdict is the company analysis' own (`news_activity.tone`, the news tab's
//! line): its headlines read by `stock_analysis::news_tone` (its rule `news_tone::RULE`; the
//! word lists are a first edition, their precision on labelled headlines not measured `[U]`),
//! counted over the [`NEWS_RECENT_DAYS`] completed days before the newest complete news read
//! (`story_inputs::news_tone`'s recent window, its coverage rule — a day no read covered leaves
//! the verdict unread, never neutral), more 호재 than 악재 = 호재, more 악재 = 악재, else 중립. The
//! verdict can only move when a read arrives (the collectors read a symbol's news daily), so a row
//! is one move of it at the read that made it ([`tone_moves`], `at_basis = NEWS_READ`): the
//! verdict before → after and the window's counts. The rows read back far enough to know the
//! verdict at the window's start; a verdict that stays raises nothing, and a symbol's first known
//! verdict raises a row only when it is not 중립. A held symbol's moves are ② `HELD_NEWS_TONE`
//! (lead 2026-10-18), a ④ symbol's `NEWS_TONE`; a held symbol is never also ④ (one row). The ②
//! row is information, not a judgement: the runner reads filings through its filing judge, never
//! headlines, and its sentence says so. Nothing of an article is kept: the row carries counts and
//! days, no headline (KR Naver terms K1).
//!
//! # Reading the runner's stores
//!
//! The window's `alert_event` rows and the candidates the ③ rows are made of are read through what
//! the feed keeps of them between reads (`Kept`, per deployment and market): each read lists the
//! window's alert rows by `(at_ns, rowid)` (one index) and the candidates' rows by
//! `(rowid, row_version)`, drops what left and reads only what came — a poll of an unchanged
//! store reads no record. The rows are the same as a read from nothing kept (`forget_kept`).
//! The window's arms (`CANDIDATE_ARMED`, ~156,000 US rows on 2026-10-30) are each their own
//! transition: of them only the newest a tier can keep become rows (`newest_arms`), counted
//! whole in the tier's cap.
//!
//! # Fold, tiers, order
//!
//! The same `(symbol, kind)` again inside [`FOLD_WINDOW_NS`] of a group's first row joins that
//! group (`count`, `first_at`, `last_at`, the member rows newest first). Groups go by tier (①
//! first), then the newest `last_at` first. Each tier keeps its newest [`TIER_ROW_CAP`] rows and
//! says how many it left out.
//!
//! # Near the stop line — the one live state
//!
//! The bid is not a stored fact, so the near-stop state lives in this process ([`NearMemory`]):
//! the market's first reading after the process starts seeds every line silently (no alert on the
//! boot snapshot); after it a line seen for the first time — a TP1 half's stop drawn while the
//! price already sits near it — raises `NEAR_STOP` at once when it is near (G2-T3 M1), and a
//! reading that differs raises one row (`NEAR_STOP` entering, `NEAR_STOP_CLEARED`
//! leaving) at the bid's own instant, with the bid's `estimate` and age in its `detail`; a bid that
//! does not read changes nothing and is the `sell_slots` source line's cause (never "not near").
//! Readings happen when the feed is read (the desk polls every 15 s), so an enter-and-leave between
//! two reads is not seen; a restart forgets the rows (they are not derivable).
//!
//! # Mutes (C11)
//!
//! The desk's own mute ledger ([`super::super::alert_mute`]): a ③④ group whose (market, symbol,
//! tier) is muted is still served, `muted: true`, and counted per tier (`counts.<tier>.muted`). A
//! ledger that does not read mutes nothing and says so in the `alert_mutes` source line.
//!
//! # Not here, by dependency (`gaps`)
//!
//! * ④ price levels on completed bars (no level contract for an interest symbol yet — the list
//!   exists, its levels do not).
//! * US earnings D-1 — no US earnings calendar producer (the holding-events axis' own cause).
//!
//! Each gap is `{field, code, reason, owed_by}`: `reason` is the owner's sentence (what is missing
//! and what turns it on, no track names), `owed_by` the development reference for the tooltip.
//!
//! The owner requests (`owner_requests.v1`) and the system annunciator are not rows here: the desk
//! draws them from `ui.safety.v1`, their one reader.
//!
//! Every source is stated in `sources` (`OK`, or why not — never an empty feed that looks calm),
//! every `null` carries its reason ([`blank::reason_nulls`]).
//!
//! # The junk filter's health (`junk_filter` line)
//!
//! The runner's daily census of its junk filter (`runtime.sqlite` `alert_event` `JUNK_HEALTH`, one
//! row per market and session rewritten when its counts move — `composition/junk_filter.rs`
//! `JunkHealth`, G2 strategy audit M11) is no alert row — it is the
//! state of a gate, not an event of a symbol: the newest census of the market in the window is the
//! `junk_filter` source line — `OK`, `WARN` with its sentence when half the verdicts judged no rule
//! (the filter's run missing, stale or of another rule version: discoveries pass it unjudged),
//! `MISSING` when no census was written. The data health model reads the same census
//! ([`junk_health_block`]).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use chrono::{Days, NaiveDate, TimeZone};
use rusqlite::{Connection, ErrorCode, OptionalExtension, params};
use serde_json::{Map, Value, json};
use stock_analysis::news_tone::{Tone, ToneCounts};

use super::super::analysis::overview::disclosure_tone;
use stock_analysis::screen_sources::NewsEntry;
use stock_analysis::story_inputs::{NEWS_MAX_GAP_DAYS, NEWS_RECENT_DAYS};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::sqlite::day_records;
use stock_strategy::lifecycle::{CandidateRecordWire, CandidateRegistry};

use super::display::HEARTBEAT_STALE_AFTER_NS;
use super::read::{self, InstrumentMap};
use super::{
    Answer, NANOS_PER_MICRO, RuntimeConfig, at_ns, check_market, local_date, market_id, named,
    open_all,
};
use crate::composition::manage;
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::Store;

/// `ui.alert_feed.v1`.
pub const ALERT_FEED: &str = "ui.alert_feed.v1";

const SECOND_NS: i64 = 1_000_000_000;
const DAY_NS: i64 = 86_400 * SECOND_NS;

/// How far back the rows are derived: seven days — a full trading week with its weekend, so
/// Monday's centre still holds Friday's protective fills and the week's candidate moves. Longer is
/// the review pages' (the timeline keeps 3 days, the no-trade list 32).
pub const WINDOW_NS: i64 = 7 * DAY_NS;
/// The ×N fold window (`[U]`, DESK-1018 §6.1 "알림 ×N 접기 창 10분"): the same `(symbol, kind)`
/// again within ten minutes of a group's first row is one line.
pub const FOLD_WINDOW_NS: i64 = 10 * 60 * SECOND_NS;
/// Rows a tier keeps, newest first (a bound, not a tuned figure): past it the oldest go and the
/// tier's `cut` says how many.
pub const TIER_ROW_CAP: usize = 100;

/// The four tiers (§3.4 "우선순위 4단"), in priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// ① holding protection.
    HoldingProtection,
    /// ② holding events.
    HoldingEvent,
    /// ③ candidates and watch.
    Candidate,
    /// ④ interest symbols.
    Interest,
}

impl Tier {
    /// Every tier, in priority order.
    pub const ALL: [Tier; 4] = [
        Tier::HoldingProtection,
        Tier::HoldingEvent,
        Tier::Candidate,
        Tier::Interest,
    ];

    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Tier::HoldingProtection => "HOLDING_PROTECTION",
            Tier::HoldingEvent => "HOLDING_EVENT",
            Tier::Candidate => "CANDIDATE",
            Tier::Interest => "INTEREST",
        }
    }

    /// 1–4.
    pub const fn rank(self) -> u8 {
        match self {
            Tier::HoldingProtection => 1,
            Tier::HoldingEvent => 2,
            Tier::Candidate => 3,
            Tier::Interest => 4,
        }
    }
}

/// What a row reports (module doc table).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A live account's ON or OFF the runtime accepted (F25 LIVE-5).
    LiveApprovalChanged,
    /// The bid came to or under a stop line's near-stop price (`ui.sell_slot.v1`).
    NearStop,
    /// The bid left the near-stop zone again.
    NearStopCleared,
    /// A protective sell submitted.
    ProtectiveSellPlaced,
    /// A protective sell filled (each fill).
    ProtectiveSellFilled,
    /// A PM sell refused — by execd's preflight or by the venue — one row per exit and trading
    /// day, its count and the refuser's words (FIX-1029).
    ExitRejected,
    /// TP1 touched: the half's stop is drawn.
    Tp1HalfStopSet,
    /// The TP1 half's stop sold.
    Tp1HalfStopFilled,
    /// The stop moved to break-even.
    BreakevenMove,
    /// A pyramid add decided.
    PyramidAdd,
    /// The runner reduced or left on an adverse filing.
    AdverseAction,
    /// An adverse filing of a held symbol.
    AdverseFiling,
    /// A held symbol's news verdict moved (information only — no runner decision reads it).
    HeldNewsTone,
    /// A held symbol's earnings date is tomorrow (or today).
    EarningsD1,
    /// A capital action re-based the lot book.
    LotRebased,
    /// A sell that is not protective filled.
    SellFilled,
    /// A candidate armed: the trigger is next.
    CandidateArmed,
    /// A candidate closed before an entry.
    CandidateDropped,
    /// A waiting candidate's scenario was revised.
    ScenarioRevised,
    /// The runner put a candidate on its watch list.
    ListWatchAdded,
    /// The runner promoted a candidate to today's candidate list.
    ListPromoted,
    /// The runner moved a candidate back to the watch list.
    ListDemoted,
    /// The runner took a candidate off both lists (not a lot opened).
    ListDropped,
    /// A rule-read filing of an interest symbol.
    Filing,
    /// An interest symbol's news verdict (호재 · 악재 · 중립) moved.
    NewsTone,
}

impl Kind {
    /// Every kind, in tier order.
    pub const ALL: [Kind; 25] = [
        Kind::LiveApprovalChanged,
        Kind::NearStop,
        Kind::NearStopCleared,
        Kind::ProtectiveSellPlaced,
        Kind::ProtectiveSellFilled,
        Kind::ExitRejected,
        Kind::Tp1HalfStopSet,
        Kind::Tp1HalfStopFilled,
        Kind::BreakevenMove,
        Kind::PyramidAdd,
        Kind::AdverseAction,
        Kind::AdverseFiling,
        Kind::HeldNewsTone,
        Kind::EarningsD1,
        Kind::LotRebased,
        Kind::SellFilled,
        Kind::CandidateArmed,
        Kind::CandidateDropped,
        Kind::ScenarioRevised,
        Kind::ListWatchAdded,
        Kind::ListPromoted,
        Kind::ListDemoted,
        Kind::ListDropped,
        Kind::Filing,
        Kind::NewsTone,
    ];

    /// Contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Kind::LiveApprovalChanged => "LIVE_APPROVAL_CHANGED",
            Kind::NearStop => "NEAR_STOP",
            Kind::NearStopCleared => "NEAR_STOP_CLEARED",
            Kind::ProtectiveSellPlaced => "PROTECTIVE_SELL_PLACED",
            Kind::ProtectiveSellFilled => "PROTECTIVE_SELL_FILLED",
            Kind::ExitRejected => "EXIT_REJECTED",
            Kind::Tp1HalfStopSet => "TP1_HALF_STOP_SET",
            Kind::Tp1HalfStopFilled => "TP1_HALF_STOP_FILLED",
            Kind::BreakevenMove => "BREAKEVEN_MOVE",
            Kind::PyramidAdd => "PYRAMID_ADD",
            Kind::AdverseAction => "ADVERSE_ACTION",
            Kind::AdverseFiling => "ADVERSE_FILING",
            Kind::HeldNewsTone => "HELD_NEWS_TONE",
            Kind::EarningsD1 => "EARNINGS_D1",
            Kind::LotRebased => "LOT_REBASED",
            Kind::SellFilled => "SELL_FILLED",
            Kind::CandidateArmed => "CANDIDATE_ARMED",
            Kind::CandidateDropped => "CANDIDATE_DROPPED",
            Kind::ScenarioRevised => "SCENARIO_REVISED",
            Kind::ListWatchAdded => "LIST_WATCH_ADDED",
            Kind::ListPromoted => "LIST_PROMOTED",
            Kind::ListDemoted => "LIST_DEMOTED",
            Kind::ListDropped => "LIST_DROPPED",
            Kind::Filing => "FILING",
            Kind::NewsTone => "NEWS_TONE",
        }
    }

    /// The tier it is shown in.
    pub const fn tier(self) -> Tier {
        match self {
            Kind::LiveApprovalChanged
            | Kind::NearStop
            | Kind::NearStopCleared
            | Kind::ProtectiveSellPlaced
            | Kind::ProtectiveSellFilled
            | Kind::ExitRejected
            | Kind::Tp1HalfStopFilled => Tier::HoldingProtection,
            Kind::Tp1HalfStopSet
            | Kind::BreakevenMove
            | Kind::PyramidAdd
            | Kind::AdverseAction
            | Kind::AdverseFiling
            | Kind::HeldNewsTone
            | Kind::EarningsD1
            | Kind::LotRebased
            | Kind::SellFilled => Tier::HoldingEvent,
            Kind::CandidateArmed
            | Kind::CandidateDropped
            | Kind::ScenarioRevised
            | Kind::ListWatchAdded
            | Kind::ListPromoted
            | Kind::ListDemoted
            | Kind::ListDropped => Tier::Candidate,
            Kind::Filing | Kind::NewsTone => Tier::Interest,
        }
    }
}

/// The runtime's receipt of the command (a live account's ON / OFF).
pub const AT_RUNTIME_RECEIPT: &str = "RUNTIME_RECEIPT";
/// `at_basis` — what a row's `at` is.
pub const AT_ORDER_SUBMITTED: &str = "ORDER_SUBMITTED";
/// The broker's fill instant.
pub const AT_FILL: &str = "FILL_OCCURRED";
/// The first refusal of the exit that trading day (execd's `PreflightDenied` / `Rejected` event).
pub const AT_ORDER_REFUSED: &str = "ORDER_REFUSED";
/// The runner's decision instant (the PM item id's `<ns>`).
pub const AT_PM_DECISION: &str = "PM_DECISION";
/// The candidate's scenario became ready — its entry began on the watch list.
pub const AT_SCENARIO_READY: &str = "SCENARIO_READY";
/// The close of the session an arm was last judged in — it left the candidate list then.
pub const AT_SESSION_CLOSE: &str = "SESSION_CLOSE";
/// When management wrote the lot note.
pub const AT_LOT_NOTE: &str = "LOT_NOTE";
/// The candidate record's close instant.
pub const AT_CANDIDATE_CLOSED: &str = "CANDIDATE_CLOSED";
/// The runner tick that recorded the observation.
pub const AT_RUNNER_TICK: &str = "RUNNER_TICK";
/// When the capital action was applied to the lot book.
pub const AT_LOT_ACTION: &str = "LOT_ACTION_APPLIED";
/// The first collection that listed the DART filing (the list states the receipt day only).
pub const AT_FILING_LISTED: &str = "FILING_LISTED";
/// The collector's bid instant the near-stop state was judged on (`ui.sell_slot.v1` `bid`).
pub const AT_BID_OBSERVED: &str = "BID_OBSERVED";
/// The feed's read instant — the bid's own instant did not read (G2-T3 L8).
pub const AT_FEED_READ: &str = "FEED_READ";
/// SEC's acceptance (its first sighting when SEC stated none).
pub const AT_FILING_ACCEPTED: &str = "FILING_ACCEPTED";
/// The start of the day before the scheduled date (market-local).
pub const AT_SCHEDULE_DAY: &str = "SCHEDULE_DAY";
/// The symbol's news read (a complete collection of its news list) whose arrival made the verdict.
pub const AT_NEWS_READ: &str = "NEWS_READ";

/// Where a row's drawer is on the desk.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Link {
    /// The P-03 position drawer (`position_state.position_id`).
    Position(String),
    /// The P-02 candidate drawer (`candidate_record.candidate_id`).
    Candidate(String),
    /// The P-01 symbol drawer of the row's symbol.
    Symbol,
}

/// One transition.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    kind: Kind,
    /// The key's state: the one fact the row is (an order, a fill, a link, a filing, a date).
    state: String,
    instrument_id: Option<String>,
    symbol: Option<String>,
    account_id: Option<String>,
    at_ns: i64,
    at_basis: &'static str,
    /// When our side recorded it, if the source keeps that apart from `at_ns`.
    observed_ns: Option<i64>,
    text: String,
    cause: Option<String>,
    source: &'static str,
    source_id: String,
    link: Link,
    /// The runner strategy a candidate row is about (the desk names it).
    strategy: Option<String>,
    /// The runner's own words kept beside the sentence (shown as evidence, not as the line).
    detail: Option<String>,
    /// A filing's 호재 · 악재 · 중립 (`GOOD` · `BAD` · `NEUTRAL`): the runner's disclosure kernel's
    /// severity sign on it ([`super::super::analysis::overview::disclosure_tone`], the instrument
    /// page's `tone`) — `FILING` · `ADVERSE_FILING` rows only (FIX-1021 B6 (b)).
    tone: Option<&'static str>,
}

impl Row {
    /// The fold subject: the symbol, else the runner's instrument id, else the state.
    fn subject(&self) -> &str {
        self.symbol
            .as_deref()
            .or(self.instrument_id.as_deref())
            .unwrap_or(&self.state)
    }
}

/// One source line of `sources`.
fn source_line(name: &str, status: &str, reason: Option<String>) -> Value {
    json!({"name": name, "status": status, "blank_reason": reason})
}

/// A store that cannot be read at all (not a transient lock).
fn unreadable(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// `raw / 10^scale` without trailing zeros (a quantity or a price in a sentence).
fn plain(raw: i64, scale: i64) -> String {
    let text = read::decimal(raw, scale);
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    }
}

/// A price for reading: the desk server's price text (`outlook::px_text` — separators, its
/// decimals) with the market's unit, as the plan sentences write it (`symbol_plan::money`).
fn money(market: &str, text: &str) -> String {
    let text = super::super::outlook::px_text(text);
    if market == "US" {
        format!("${text}")
    } else {
        format!("{text}원")
    }
}

/// `pm:<lot>:<cause>:<decision_at_ns>` → `(lot, cause, ns)`; the lot id may hold `:` (and a
/// paper mirror's `#<account>`), the cause and the instant never do.
fn pm_id(id: &str) -> Option<(&str, &str, i64)> {
    let rest = id.strip_prefix("pm:")?;
    let (rest, at) = rest.rsplit_once(':')?;
    let (lot, cause) = rest.rsplit_once(':')?;
    if lot.is_empty() || cause.is_empty() {
        return None;
    }
    Some((lot, cause, at.parse().ok()?))
}

/// A paper mirror's lot (`<lot>#<account>`) → the lot it mirrors.
fn base_lot(lot: &str) -> &str {
    lot.split_once('#').map_or(lot, |(lot, _)| lot)
}

// ── the runner's stores ────────────────────────────────────────────────────────

/// `(account_id, lot_id) → (position_id, instrument_id)` of every `position_state` row (a closed
/// one keeps its row).
type Positions = HashMap<(String, String), (String, String)>;

fn positions(conn: &Connection) -> rusqlite::Result<Positions> {
    let mut stmt =
        conn.prepare("SELECT account_id, lot_id, position_id, instrument_id FROM position_state")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            (r.get::<_, String>(0)?, r.get::<_, String>(1)?),
            (r.get::<_, String>(2)?, r.get::<_, String>(3)?),
        ))
    })?;
    rows.collect()
}

/// One PM order of the market in the window.
struct PmOrder {
    order_id: String,
    intent_id: String,
    account_id: String,
    instrument_id: String,
    side: String,
    qty: String,
    limit: Option<String>,
    submitted_at_ns: Option<i64>,
}

fn pm_orders(conn: &Connection, market: &str, since: i64) -> rusqlite::Result<Vec<PmOrder>> {
    let mut stmt = conn.prepare(
        "SELECT order_id, intent_id, account_id, instrument_id, side, qty_raw, qty_scale, \
         limit_price_raw, price_scale, submitted_at_ns FROM orders \
         WHERE market = ?1 AND substr(intent_id, 1, 3) = 'pm:' AND updated_at_ns >= ?2",
    )?;
    let rows = stmt.query_map(params![market, since], |r| {
        let scale: i64 = r.get(8)?;
        Ok(PmOrder {
            order_id: r.get(0)?,
            intent_id: r.get(1)?,
            account_id: r.get(2)?,
            instrument_id: r.get(3)?,
            side: r.get(4)?,
            qty: plain(r.get(5)?, r.get(6)?),
            limit: r.get::<_, Option<i64>>(7)?.map(|raw| plain(raw, scale)),
            submitted_at_ns: r.get(9)?,
        })
    })?;
    rows.collect()
}

/// One fill of a PM order in the window: `(fill_id, order_id, qty, price, occurred, ingested)`.
type PmFill = (String, String, String, String, i64, i64);

fn pm_fills(conn: &Connection, market: &str, since: i64) -> rusqlite::Result<Vec<PmFill>> {
    let mut stmt = conn.prepare(
        "SELECT f.fill_id, f.order_id, f.qty_raw, f.qty_scale, f.price_raw, f.price_scale, \
         f.occurred_at_ns, f.ingested_at_ns FROM fills f JOIN orders o ON o.order_id = f.order_id \
         WHERE o.market = ?1 AND substr(o.intent_id, 1, 3) = 'pm:' AND f.occurred_at_ns >= ?2",
    )?;
    let rows = stmt.query_map(params![market, since], |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            plain(r.get(2)?, r.get(3)?),
            plain(r.get(4)?, r.get(5)?),
            r.get(6)?,
            r.get(7)?,
        ))
    })?;
    rows.collect()
}

/// Who refused a PM sell (`execution_events`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refuser {
    /// execd's preflight (`PreflightDenied`): the order never left.
    Preflight,
    /// The venue's answer (`Rejected`, `service::durable::chain::broker_rejection`).
    Venue,
}

/// One refusal of a PM sell in the window: `(order_id, refused_at_ns, refuser, refusal)` — the
/// refusal is execd's record as it wrote it (the deny's or the venue's JSON), read by the
/// runner's own readers ([`crate::composition::manage::refusal_code`] ·
/// [`crate::composition::manage::refusal_words`]).
type PmRefusal = (String, i64, Refuser, String);

/// Every refusal of a PM `SELL` of the market whose order ended `REJECTED` in the window, oldest
/// first: the intent's `PreflightDenied` or `Rejected` event (`ix_execution_events_intent`).
fn pm_refusals(conn: &Connection, market: &str, since: i64) -> rusqlite::Result<Vec<PmRefusal>> {
    let mut stmt = conn.prepare(
        "SELECT o.order_id, e.event_json, e.occurred_at_ns FROM orders o \
         JOIN execution_events e ON e.intent_id = o.intent_id \
         WHERE o.market = ?1 AND o.state = 'REJECTED' AND o.side = 'SELL' \
         AND substr(o.intent_id, 1, 3) = 'pm:' AND o.updated_at_ns >= ?2 \
         ORDER BY e.occurred_at_ns, e.causal_seq",
    )?;
    let rows = stmt.query_map(params![market, since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (order_id, event, at) = row?;
        let Ok(event) = serde_json::from_str::<Value>(&event) else {
            continue;
        };
        let refusal = |key: &str| {
            event
                .get("event")
                .and_then(|event| event.get(key))
                .and_then(|refused| refused.get("reason"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        if let Some(reason) = refusal("PreflightDenied") {
            out.push((order_id, at, Refuser::Preflight, reason));
        } else if let Some(reason) = refusal("Rejected") {
            out.push((order_id, at, Refuser::Venue, reason));
        }
    }
    Ok(out)
}

/// What one deployment's runner stores gave for one market.
#[derive(Default)]
struct RunnerRead {
    /// Every row but the arms.
    rows: Vec<Row>,
    /// The window's arms (`CANDIDATE_ARMED`, [`Kept::arms`]) — rows only when the feed needs them
    /// ([`newest_arms`]); `None` when the alert rows did not read.
    arms: Option<Arc<Arms>>,
    /// Venue symbols held (a lot with a quantity).
    held: BTreeSet<String>,
    /// Venue symbols of open candidates.
    candidates: BTreeSet<String>,
    defects: Vec<read::Defect>,
    /// `sources` lines.
    lines: Vec<Value>,
    /// The market's newest junk census in the window (`alert_event` `JUNK_HEALTH`).
    census: Option<day_records::AlertEvent>,
    /// Whether the alert rows read (a census not there is then `MISSING`, not unknown).
    census_read: bool,
    /// Where the read's time went, step by step (the serve log's `SLOW_PARTS` note `runner_ms`).
    steps: Steps,
}

/// The milliseconds of a read's steps, in order (observation only).
struct Steps {
    at: std::time::Instant,
    done: Vec<(&'static str, u64)>,
}

impl Default for Steps {
    fn default() -> Steps {
        Steps {
            at: std::time::Instant::now(),
            done: Vec::new(),
        }
    }
}

impl Steps {
    /// The step `name` ends now.
    fn mark(&mut self, name: &'static str) {
        let now = std::time::Instant::now();
        let ms = u64::try_from(now.duration_since(self.at).as_millis()).unwrap_or(u64::MAX);
        self.done.push((name, ms));
        self.at = now;
    }

    fn json(&self) -> Value {
        Value::Object(
            self.done
                .iter()
                .map(|(name, ms)| ((*name).to_string(), json!(ms)))
                .collect(),
        )
    }
}

/// The venue symbol of `instrument_id` when the deployment names it in `market`.
fn symbol_in<'m>(
    instruments: &'m InstrumentMap,
    market: &str,
    instrument_id: &str,
) -> Option<&'m str> {
    instruments
        .symbol(instrument_id)
        .filter(|_| instruments.market(instrument_id) == Some(market))
}

/// The runner rows of one deployment ([`RunnerRead`]) — its stores in the folder `dir`, the
/// window's candidates and alert rows read through what the feed keeps of them ([`Kept`]); `Err`
/// only for a transient read failure (the request is retried), a damaged store is a `sources`
/// line.
fn runner_rows(
    (dir, runtime, execution): (&Path, &Connection, Option<&Connection>),
    instruments: &InstrumentMap,
    (market, day, calendar_why): (&str, &super::lists::Day, Option<&str>),
    since: i64,
    now_ns: i64,
) -> rusqlite::Result<RunnerRead> {
    let mut out = RunnerRead::default();
    let kept = Kept::of(dir, market);
    let mut kept = kept.lock().unwrap_or_else(PoisonError::into_inner);
    out.steps.mark("kept_wait");
    let tx = runtime.unchecked_transaction()?;
    kept.hold(&tx, &dir.join(read::RUNTIME_DB))?;
    let heartbeat = read::heartbeat(&tx)?;
    let serving = match &heartbeat {
        None => Some(
            "러너 가동 신호가 없음 — 이 폴더에서 러너가 기동된 적 없음 · 새 사건이 생기지 않음"
                .to_string(),
        ),
        Some(h) if now_ns.saturating_sub(h.sent_at_ns) > HEARTBEAT_STALE_AFTER_NS => Some(format!(
            "러너 가동 신호가 {} 이후 멈춤 — 러너 미가동, 그 뒤로 새 사건이 생기지 않음(지난 사건은 아래에 그대로)",
            super::at_text(h.sent_at_ns)
        )),
        Some(h) if h.phase == "STOPPED" => {
            Some("러너가 정지 단계를 알림 — 러너 미가동, 새 사건이 생기지 않음".to_string())
        }
        Some(_) => None,
    };
    out.lines.push(source_line(
        "runner_heartbeat",
        if serving.is_some() {
            "NOT_SERVING"
        } else {
            "OK"
        },
        serving,
    ));
    let positions = positions(&tx)?;
    let position_of = |account: &str, lot: &str| {
        positions
            .get(&(account.to_string(), lot.to_string()))
            .or_else(|| positions.get(&(account.to_string(), base_lot(lot).to_string())))
    };
    // Held and candidate symbols: who an adverse filing (②) and an interest filing (④) are for.
    {
        let mut stmt = tx.prepare(
            "SELECT DISTINCT instrument_id FROM open_positions WHERE market = ?1 AND qty_raw > 0",
        )?;
        for id in stmt.query_map([market], |r| r.get::<_, String>(0))? {
            if let Some(symbol) = symbol_in(instruments, market, &id?) {
                out.held.insert(symbol.to_string());
            }
        }
        let mut stmt = tx.prepare(
            "SELECT DISTINCT instrument_id FROM candidate_record WHERE state <> 'CLOSED'",
        )?;
        for id in stmt.query_map([], |r| r.get::<_, String>(0))? {
            if let Some(symbol) = symbol_in(instruments, market, &id?) {
                out.candidates.insert(symbol.to_string());
            }
        }
    }

    out.steps.mark("open");
    // ①② orders and fills (broker truth), each order's plan purpose from the runner's request.
    match execution {
        None => out.lines.push(source_line(
            "execution_orders",
            "UNREADABLE",
            Some(format!(
                "주문 · 체결 원장({})을 열지 못함 — 보호 매도 · 체결 알림 없음",
                read::EXECUTION_DB
            )),
        )),
        Some(exec) => {
            let etx = exec.unchecked_transaction()?;
            let orders = pm_orders(&etx, market, since)?;
            let fills = pm_fills(&etx, market, since)?;
            let refusals = pm_refusals(&etx, market, since)?;
            etx.finish()?;
            // Every SELL's plan purpose in one query (`read::plan_purposes`).
            let purposes = read::plan_purposes(
                &tx,
                orders
                    .iter()
                    .filter(|order| order.side == "SELL")
                    .map(|order| order.intent_id.as_str()),
            )?;
            let mut by_id: HashMap<&str, (&PmOrder, &str, Option<String>)> = HashMap::new();
            for order in &orders {
                let Some((_, cause, _)) = pm_id(&order.intent_id) else {
                    out.defects.push(read::Defect {
                        table: "orders",
                        key: order.order_id.clone(),
                        reason: format!(
                            "PM 의도 id {} 를 읽지 못함 — 알림에서 뺌",
                            order.intent_id
                        ),
                    });
                    continue;
                };
                let purpose = if order.side == "SELL" {
                    purposes
                        .get(&order.intent_id)
                        .and_then(|plan| plan.purpose.clone())
                } else {
                    None
                };
                by_id.insert(order.order_id.as_str(), (order, cause, purpose));
            }
            for order in &orders {
                let Some((_, cause, purpose)) = by_id.get(order.order_id.as_str()) else {
                    continue;
                };
                // ② the PM decisions an order carries: an add, an action on a filing.
                if let Some(row) =
                    decision_row(order, cause, (instruments, market), since).map(|mut row| {
                        let (lot, _, _) = pm_id(&order.intent_id).unwrap_or(("", "", 0));
                        row.link = position_of(&order.account_id, lot)
                            .map_or(Link::Symbol, |(id, _)| Link::Position(id.clone()));
                        row
                    })
                {
                    out.rows.push(row);
                }
                if order.side != "SELL" {
                    continue;
                }
                // The guarded half's stop (`TP1_GUARD_STOP`) is a protective sale (G2-T3 M1).
                let guard = *cause == "TP1_GUARD_STOP";
                let protective = guard || purpose.as_deref().is_none_or(|p| p == "PROTECTIVE_EXIT");
                let Some(at) = order.submitted_at_ns.filter(|at| *at >= since) else {
                    continue;
                };
                if !protective {
                    continue;
                }
                let (lot, _, _) = pm_id(&order.intent_id).unwrap_or(("", "", 0));
                let price = order.limit.as_ref().map_or("시장가".to_string(), |p| {
                    format!("지정가 {}", money(market, p))
                });
                let unread = if purpose.is_none() && !guard {
                    " · 매도 목적 기록을 읽지 못해 보호 단계로 올림"
                } else {
                    ""
                };
                let what = if guard {
                    "TP1 절반 손절 매도 제출"
                } else {
                    "보호 매도 제출"
                };
                out.rows.push(Row {
                    kind: Kind::ProtectiveSellPlaced,
                    state: order.order_id.clone(),
                    instrument_id: Some(order.instrument_id.clone()),
                    symbol: symbol_in(instruments, market, &order.instrument_id)
                        .map(str::to_string),
                    account_id: Some(order.account_id.clone()),
                    at_ns: at,
                    at_basis: AT_ORDER_SUBMITTED,
                    observed_ns: None,
                    text: format!("{what} · {}주 · {price}{unread}", order.qty),
                    cause: Some((*cause).to_string()),
                    source: "execution.sqlite orders",
                    source_id: order.order_id.clone(),
                    link: position_of(&order.account_id, lot)
                        .map_or(Link::Symbol, |(id, _)| Link::Position(id.clone())),
                    strategy: None,
                    tone: None,
                    detail: None,
                });
            }
            for (fill_id, order_id, qty, price, occurred, ingested) in &fills {
                let Some((order, cause, purpose)) = by_id.get(order_id.as_str()) else {
                    continue;
                };
                if order.side != "SELL" {
                    continue;
                }
                let (lot, _, _) = pm_id(&order.intent_id).unwrap_or(("", "", 0));
                let (kind, text) = if *cause == "TP1_GUARD_STOP" {
                    (
                        Kind::Tp1HalfStopFilled,
                        format!("TP1 절반 손절 체결 · {qty}주 @ {}", money(market, price)),
                    )
                } else if purpose.as_deref().is_none_or(|p| p == "PROTECTIVE_EXIT") {
                    let unread = if purpose.is_none() {
                        " · 매도 목적 기록을 읽지 못해 보호 단계로 올림"
                    } else {
                        ""
                    };
                    (
                        Kind::ProtectiveSellFilled,
                        format!(
                            "보호 매도 체결 · {qty}주 @ {}{unread}",
                            money(market, price)
                        ),
                    )
                } else {
                    (
                        Kind::SellFilled,
                        format!("매도 체결 · {qty}주 @ {}", money(market, price)),
                    )
                };
                out.rows.push(Row {
                    kind,
                    state: fill_id.clone(),
                    instrument_id: Some(order.instrument_id.clone()),
                    symbol: symbol_in(instruments, market, &order.instrument_id)
                        .map(str::to_string),
                    account_id: Some(order.account_id.clone()),
                    at_ns: *occurred,
                    at_basis: AT_FILL,
                    observed_ns: Some(*ingested),
                    text,
                    cause: Some((*cause).to_string()),
                    source: "execution.sqlite fills",
                    source_id: fill_id.clone(),
                    link: position_of(&order.account_id, lot)
                        .map_or(Link::Symbol, |(id, _)| Link::Position(id.clone())),
                    strategy: None,
                    tone: None,
                    detail: None,
                });
            }
            // ① a refused sell, one row per exit and trading day (FIX-1029).
            for (mut row, (account, lot)) in
                exit_rejected_rows(&refusals, &by_id, (instruments, market))
            {
                row.link = position_of(&account, &lot)
                    .map_or(Link::Symbol, |(id, _)| Link::Position(id.clone()));
                out.rows.push(row);
            }
            out.lines.push(source_line("execution_orders", "OK", None));
        }
    }

    out.steps.mark("exec");
    // ② management's records with no order of their own: the TP1 guard drawn, a stop raised to
    // break-even. A table that does not read is its own line (the other rows stand).
    let line = match tp1_guard_rows(&tx, instruments, market, since) {
        Ok(rows) => {
            out.rows.extend(rows);
            source_line("manage_records", "OK", None)
        }
        Err(error) => source_line(
            "manage_records",
            "UNREADABLE",
            Some(format!(
                "러너 관리 기록(manage_hold_record)을 읽지 못함 — TP1 절반 손절선 알림 없음: {error}"
            )),
        ),
    };
    out.lines.push(line);
    let line = match breakeven_rows(&tx, instruments, market, since) {
        Ok(rows) => {
            for (mut row, (account, lot)) in rows {
                row.link = position_of(&account, &lot)
                    .map_or(Link::Symbol, |(id, _)| Link::Position(id.clone()));
                out.rows.push(row);
            }
            source_line("lot_notes", "OK", None)
        }
        Err(error) => source_line(
            "lot_notes",
            "UNREADABLE",
            Some(format!(
                "러너 로트 메모(lot_note)를 읽지 못함 — 본절 손절 이동 알림 없음: {error}"
            )),
        ),
    };
    out.lines.push(line);

    // ② capital actions applied to the lot book.
    {
        let mut stmt = tx.prepare(
            "SELECT account_id, instrument_id, action_id, revision, ex_date, qty_num, qty_den, \
             applied_at_ns FROM execution_lot_actions WHERE applied_at_ns >= ?1",
        )?;
        let actions = stmt.query_map([since], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })?;
        for action in actions {
            let (account, instrument_id, action_id, revision, ex_date, num, den, applied) = action?;
            if instruments.market(&instrument_id) != Some(market) {
                continue;
            }
            out.rows.push(Row {
                kind: Kind::LotRebased,
                state: format!("{action_id}#{revision}"),
                symbol: symbol_in(instruments, market, &instrument_id).map(str::to_string),
                instrument_id: Some(instrument_id),
                account_id: Some(account),
                at_ns: applied,
                at_basis: AT_LOT_ACTION,
                observed_ns: None,
                text: format!("자본 변동 반영 · 주식 수 ×{num}/{den} · 새 기준 첫 세션 {ex_date}"),
                cause: None,
                source: "runtime.sqlite execution_lot_actions",
                source_id: format!("{action_id}#{revision}"),
                link: Link::Symbol,
                strategy: None,
                tone: None,
                detail: None,
            });
        }
    }

    out.steps.mark("manage");
    // A candidate of the other market is kept unread (its rows are never this market's); one of
    // no known market is read, so its defects are said.
    let wanted = |instrument: &str| instruments.market(instrument).is_none_or(|m| m == market);
    kept.sync_candidates(
        &tx,
        since.min(day.moves_from.unwrap_or(since)),
        day,
        &wanted,
    )?;
    out.steps.mark("candidates");
    candidate_rows(&kept, instruments, market, since, &mut out);
    list_move_rows(&kept, instruments, (market, day, calendar_why), &mut out);
    out.steps.mark("moves");
    alert_event_rows(&tx, &mut kept, instruments, market, since, &mut out);
    out.steps.mark("events");
    tx.finish()?;
    out.lines.push(source_line("runtime_records", "OK", None));
    Ok(out)
}

/// The ② decision row a PM order carries ([`pm_id`] cause): an add (`PYRAMID` · `HUMAN_ADD`
/// BUY), an action on an adverse filing (`ADVERSE_DISCLOSURE` · `ADVERSE_REDUCE` SELL), at the
/// decision instant its id carries — `None` for any other order, or a decision before `since`.
/// Its `link` is the caller's (the lot's position).
fn decision_row(
    order: &PmOrder,
    cause: &str,
    (instruments, market): (&InstrumentMap, &str),
    since: i64,
) -> Option<Row> {
    let (_, _, decided) = pm_id(&order.intent_id)?;
    if decided < since {
        return None;
    }
    let price = order.limit.as_ref().map_or("시장가".to_string(), |p| {
        format!("지정가 {}", money(market, p))
    });
    let qty = &order.qty;
    let (kind, text) = match (cause, order.side.as_str()) {
        ("PYRAMID", "BUY") => (
            Kind::PyramidAdd,
            format!("불타기 추가 매수 주문 · {qty}주 · {price}"),
        ),
        ("HUMAN_ADD", "BUY") => (
            Kind::PyramidAdd,
            format!("사람 명령 추가 매수 주문 · {qty}주 · {price}"),
        ),
        ("ADVERSE_DISCLOSURE", "SELL") => (
            Kind::AdverseAction,
            format!("악재 공시 — 러너가 전량 보호 매도를 결정 · {qty}주 · {price}"),
        ),
        ("ADVERSE_REDUCE", "SELL") => (
            Kind::AdverseAction,
            format!("축소 범주 악재 공시 — 러너가 로트 3분의 1 매도를 결정 · {qty}주 · {price}"),
        ),
        _ => return None,
    };
    Some(Row {
        kind,
        state: order.intent_id.clone(),
        instrument_id: Some(order.instrument_id.clone()),
        symbol: symbol_in(instruments, market, &order.instrument_id).map(str::to_string),
        account_id: Some(order.account_id.clone()),
        at_ns: decided,
        at_basis: AT_PM_DECISION,
        observed_ns: order.submitted_at_ns,
        text,
        cause: Some(cause.to_string()),
        source: "execution.sqlite orders",
        source_id: order.order_id.clone(),
        link: Link::Symbol,
        strategy: None,
        tone: None,
        detail: None,
    })
}

/// The source of an `EXIT_REJECTED` row: execd's refusal events.
const EXIT_REJECTED_SOURCE: &str = "execution.sqlite execution_events";

/// ① `EXIT_REJECTED` (FIX-1029; KR-PAPER-1 006280 · 000080, 10-26–28: 239 refusals of their
/// stop-loss sells, none of them on the desk — a refused order has no `submitted_at_ns`, so it
/// was never a `PROTECTIVE_SELL_PLACED`). The refusals of one exit — a lot's PM cause on one
/// trading day of the market — are one row: a refusal repeated each minute is the same state
/// continuing (module doc), not a hundred rows that push the tier's other rows past its cap. The
/// row is at the first refusal ([`AT_ORDER_REFUSED`]) and keyed by its order; its text is what
/// was refused, how often and when, and the last refusal — who refused (execd's preflight, or
/// the venue named in its record), the code as the runner reads it
/// ([`manage::refusal_code`]) and the refuser's own words ([`manage::refusal_words`], an age in
/// nanoseconds shown in seconds); its detail the count per code and those words as recorded.
/// Every refused PM sell counts, whatever its plan's purpose: the stop-loss refused here was a
/// discretionary `EXIT`. Each row comes with its account and lot, for the caller's link.
fn exit_rejected_rows(
    refusals: &[PmRefusal],
    by_id: &HashMap<&str, (&PmOrder, &str, Option<String>)>,
    (instruments, market): (&InstrumentMap, &str),
) -> Vec<(Row, (String, String))> {
    struct Episode<'a> {
        /// The last refused order (its quantity and price are the row's).
        order: &'a PmOrder,
        cause: &'a str,
        purpose: Option<&'a str>,
        first: (&'a str, i64),
        last: (i64, Refuser, &'a str),
        count: usize,
        codes: BTreeMap<String, usize>,
    }
    let Some(tz) = market_id(market).map(market_tz) else {
        return Vec::new();
    };
    let mut episodes: BTreeMap<(&str, &str, &str, NaiveDate), Episode<'_>> = BTreeMap::new();
    for (order_id, at, by, refusal) in refusals {
        let Some(&(order, cause, ref purpose)) = by_id.get(order_id.as_str()) else {
            continue;
        };
        let Some((lot, _, _)) = pm_id(&order.intent_id) else {
            continue;
        };
        let date = local_datetime(*at, tz).date_naive();
        let episode = episodes
            .entry((order.account_id.as_str(), lot, cause, date))
            .or_insert_with(|| Episode {
                order,
                cause,
                purpose: purpose.as_deref(),
                first: (order_id.as_str(), *at),
                last: (*at, *by, refusal.as_str()),
                count: 0,
                codes: BTreeMap::new(),
            });
        episode.count += 1;
        *episode
            .codes
            .entry(manage::refusal_code(refusal))
            .or_default() += 1;
        if *at >= episode.last.0 {
            episode.last = (*at, *by, refusal.as_str());
            episode.order = order;
            episode.purpose = purpose.as_deref();
        }
    }
    let clock = |ns: i64| local_datetime(ns, tz).format("%H:%M:%S").to_string();
    episodes
        .into_iter()
        .map(|((account, lot, _, _), episode)| {
            let (last_at, by, refusal) = episode.last;
            let what = match (episode.cause, episode.purpose) {
                ("TP1_GUARD_STOP", _) => "TP1 절반 손절 매도",
                (_, Some("PROTECTIVE_EXIT")) => "보호 매도",
                (_, Some("EXIT")) => "청산 매도",
                (_, Some("REDUCE")) => "일부 매도",
                (_, None) => "매도(매도 목적 기록을 읽지 못함)",
                (_, Some(_)) => "매도",
            };
            let span = if episode.count == 1 {
                clock(episode.first.1)
            } else {
                format!("{}–{}", clock(episode.first.1), clock(last_at))
            };
            let refuser = match by {
                Refuser::Preflight => "주문 전 점검(집행기)".to_string(),
                Refuser::Venue => serde_json::from_str::<Value>(refusal)
                    .ok()
                    .and_then(|record| record.get("venue")?.as_str().map(str::to_string))
                    .map_or_else(|| "증권사".to_string(), |venue| format!("증권사({venue})")),
            };
            let words = manage::refusal_words(refusal);
            let said = words
                .as_deref()
                .map_or_else(String::new, |words| format!(" — {}", ns_as_seconds(words)));
            let order = episode.order;
            let price = order.limit.as_ref().map_or("시장가".to_string(), |p| {
                format!("지정가 {}", money(market, p))
            });
            let codes = episode
                .codes
                .iter()
                .map(|(code, n)| format!("{code} {n}"))
                .collect::<Vec<_>>()
                .join(" · ");
            let row = Row {
                kind: Kind::ExitRejected,
                state: episode.first.0.to_string(),
                instrument_id: Some(order.instrument_id.clone()),
                symbol: symbol_in(instruments, market, &order.instrument_id).map(str::to_string),
                account_id: Some(account.to_string()),
                at_ns: episode.first.1,
                at_basis: AT_ORDER_REFUSED,
                observed_ns: None,
                text: format!(
                    "{what} 거부 {}회 · {span} · 마지막 거부: {refuser} {}{said} · {}주 · {price}",
                    episode.count,
                    manage::refusal_code(refusal),
                    order.qty
                ),
                cause: Some(episode.cause.to_string()),
                source: EXIT_REJECTED_SOURCE,
                source_id: episode.first.0.to_string(),
                link: Link::Symbol,
                strategy: None,
                tone: None,
                detail: Some(match words {
                    Some(words) => format!("거부 사유별 {codes} · 마지막 거부 원문: {words}"),
                    None => format!("거부 사유별 {codes}"),
                }),
            };
            (row, (account.to_string(), lot.to_string()))
        })
        .collect()
}

/// `<digits>ns` → seconds to a tenth (`62236101300ns` → `62.2s`, `30000000000ns` → `30s`): the
/// ages preflight states in nanoseconds, read at a glance; every other text is kept.
fn ns_as_seconds(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit()) {
        out.push_str(&rest[..start]);
        let digits = &rest[start..];
        let len = digits
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(digits.len());
        let (digits, after) = digits.split_at(len);
        let tail = after
            .strip_prefix("ns")
            .filter(|tail| !tail.starts_with(|c: char| c.is_ascii_alphanumeric()));
        match (tail, digits.parse::<i64>()) {
            (Some(tail), Ok(ns)) => {
                let tenths = ns / 100_000_000;
                if tenths % 10 == 0 {
                    out.push_str(&format!("{}s", tenths / 10));
                } else {
                    out.push_str(&format!("{}.{}s", tenths / 10, tenths % 10));
                }
                rest = tail;
            }
            _ => {
                out.push_str(digits);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// ② the TP1 touches that drew the guarded half's stop: management's `PM_TP1_GUARD_SET` records
/// (`manage_hold_record`, the tick that decided it), the lot's position their link.
fn tp1_guard_rows(
    tx: &Connection,
    instruments: &InstrumentMap,
    market: &str,
    since: i64,
) -> rusqlite::Result<Vec<Row>> {
    let mut stmt = tx.prepare(
        "SELECT position_id, account_id, instrument_id, decided_at_ns, ordinal \
         FROM manage_hold_record WHERE reason = 'PM_TP1_GUARD_SET' AND decided_at_ns >= ?1",
    )?;
    let rows = stmt.query_map([since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (position_id, account_id, instrument_id, decided, ordinal) = row?;
        if instruments.market(&instrument_id) != Some(market) {
            continue;
        }
        let key = format!("{position_id}@{decided}#{ordinal}");
        out.push(Row {
            kind: Kind::Tp1HalfStopSet,
            state: key.clone(),
            symbol: symbol_in(instruments, market, &instrument_id).map(str::to_string),
            instrument_id: Some(instrument_id),
            account_id: Some(account_id),
            at_ns: decided,
            at_basis: AT_PM_DECISION,
            observed_ns: None,
            text: "TP1 도달 — 절반 수량의 손절선이 TP1 아래에 생김(닿아도 팔지 않음)".to_string(),
            cause: Some("PM_TP1_GUARD_SET".to_string()),
            source: "runtime.sqlite manage_hold_record",
            source_id: key,
            link: Link::Position(position_id),
            strategy: None,
            tone: None,
            detail: None,
        });
    }
    Ok(out)
}

/// ② the stop raises to break-even: management's `STOP_RAISE` notes of rule `BREAKEVEN_ARM` ·
/// `STRUCTURE_BREAKEVEN` (`lot_note`, append-only — its `symbol` column holds the instrument id,
/// `values_json` the decimal `from` · `level`), each with its `(account, lot)` — the caller links
/// the lot's position.
fn breakeven_rows(
    tx: &Connection,
    instruments: &InstrumentMap,
    market: &str,
    since: i64,
) -> rusqlite::Result<Vec<(Row, (String, String))>> {
    let mut stmt = tx.prepare(
        "SELECT lot_id, account_id, symbol, at_ns, rule, \
         json_extract(values_json, '$.from'), json_extract(values_json, '$.level') \
         FROM lot_note WHERE market = ?1 AND kind = 'STOP_RAISE' AND at_ns >= ?2 \
           AND rule IN ('BREAKEVEN_ARM', 'STRUCTURE_BREAKEVEN')",
    )?;
    let rows = stmt.query_map(params![market, since], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<String>>(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (lot, account, instrument_id, at, rule, from, level) = row?;
        let text = match (from, level) {
            (Some(from), Some(level)) => format!(
                "손절선 본절 이동 {} → {}",
                money(market, &from),
                money(market, &level)
            ),
            (None, Some(level)) => format!("손절선 본절 이동 → {}", money(market, &level)),
            _ => "손절선 본절 이동(메모에 가격 없음)".to_string(),
        };
        let row = Row {
            kind: Kind::BreakevenMove,
            state: format!("{lot}@{at}"),
            symbol: symbol_in(instruments, market, &instrument_id).map(str::to_string),
            instrument_id: Some(instrument_id),
            account_id: Some(account.clone()),
            at_ns: at,
            at_basis: AT_LOT_NOTE,
            observed_ns: None,
            text,
            cause: Some(rule),
            source: "runtime.sqlite lot_note",
            source_id: format!("{lot}@{at}"),
            link: Link::Symbol,
            strategy: None,
            tone: None,
            detail: None,
        };
        out.push((row, (account, lot)));
    }
    Ok(out)
}

/// A list code in the owner's words.
fn list_word(code: &str) -> &'static str {
    match code {
        "WATCH" => "워치",
        "CANDIDATE" => "오늘 후보",
        _ => "목록 밖",
    }
}

/// The candidate close rows of `rows` ([`candidate_rows`]) by candidate id: their indices in row
/// order. Built once per read so that folding a list drop into its close row is one lookup —
/// 2026-10-29 the fold searched every row for every drop and built a `Link` (a `String` copy) per
/// row compared: US 8,875 drops × 14,733 close rows in the window ≈ 10⁸ copies, `runner_rows` up
/// to 44 s; KR 2,442 × 4,937, 3–6 s.
fn close_rows(rows: &[Row]) -> HashMap<String, Vec<usize>> {
    let mut out: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if row.kind == Kind::CandidateDropped
            && let Link::Candidate(candidate) = &row.link
        {
            out.entry(candidate.clone()).or_default().push(index);
        }
    }
    out
}

/// The first close row of `candidate` in `rows` within [`FOLD_WINDOW_NS`] of `at` — what a
/// search of `rows` in order finds — through `closes`, [`close_rows`] of the same `rows` (rows
/// pushed after it are list moves, never closes).
fn close_row_of(
    closes: &HashMap<String, Vec<usize>>,
    rows: &[Row],
    candidate: &str,
    at: i64,
) -> Option<usize> {
    closes
        .get(candidate)?
        .iter()
        .copied()
        .find(|&index| (at - rows[index].at_ns).abs() < FOLD_WINDOW_NS)
}

/// ③'s list moves in the window (module doc, "List moves"): each candidate's moves by the lists'
/// own rule, its reason in the registry's words; a drop that is a close row already
/// ([`candidate_rows`], the same candidate within [`FOLD_WINDOW_NS`]) is folded into that row.
/// The candidates are the ones `kept` holds ([`Kept::sync_candidates`]): every ready one, placed
/// again at this read, and the ones closed from `day.moves_from` on, whose move does not change
/// once read. A record that does not read, or does not restore, is a defect in the order its
/// read and its placing found it.
fn list_move_rows(
    kept: &Kept,
    instruments: &InstrumentMap,
    (market, day, calendar_why): (&str, &super::lists::Day, Option<&str>),
    out: &mut RunnerRead,
) {
    let Some(from) = day.moves_from else {
        return;
    };
    let ours = |c: &HeldCandidate| instruments.market(&c.instrument_id) == Some(market);
    // The read's orders: the ready by their creation, the closed by their close, newest first.
    let mut ready: Vec<&HeldCandidate> = kept.candidates.values().filter(|c| c.ready).collect();
    ready.sort_by(|a, b| {
        b.created_at_ns
            .cmp(&a.created_at_ns)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });
    let mut closed: Vec<&HeldCandidate> = kept
        .candidates
        .values()
        .filter(|c| !c.ready && c.ended_at_ns.is_some_and(|ended| ended >= from))
        .collect();
    closed.sort_by(|a, b| {
        b.ended_at_ns
            .cmp(&a.ended_at_ns)
            .then_with(|| a.candidate_id.cmp(&b.candidate_id))
    });
    for c in ready.iter().chain(closed.iter()) {
        if let Some(Err(reason)) = &c.read {
            out.defects.push(read::Defect {
                table: "candidate_record",
                key: c.candidate_id.clone(),
                reason: reason.clone(),
            });
        }
    }
    let mut moves: Vec<ListMove<'_>> = Vec::new();
    for c in ready.iter().filter(|c| ours(c)) {
        let Some(Ok(HeldRecord::Ready(held))) = &c.read else {
            continue;
        };
        let (wire, restored) = held.as_ref();
        let placed = restored
            .as_ref()
            .map_err(String::clone)
            .and_then(|registry| {
                super::lists::place_restored(registry, wire, day.session, day.now_ns)
            });
        match placed {
            Ok(Ok(placed)) => {
                // The promotion is the arm's own row (`CANDIDATE_ARMED`, its `detail`).
                for moved in super::lists::moves_onto(wire, placed, day, None) {
                    let who = (
                        wire.id.as_str(),
                        c.instrument_id.as_str(),
                        wire.id.strategy_id(),
                    );
                    moves.push((who, moved, reason_words(placed.1)));
                }
            }
            Ok(Err(_)) => {}
            Err(why) => out.defects.push(read::Defect {
                table: "candidate_record",
                key: wire.id.as_str().to_string(),
                reason: why,
            }),
        }
    }
    for c in closed.iter().filter(|c| ours(c)) {
        let Some(Ok(HeldRecord::Closed(Some(drop)))) = &c.read else {
            continue;
        };
        match &drop.placed {
            Ok(Some(words)) => {
                let who = (
                    drop.candidate.as_str(),
                    c.instrument_id.as_str(),
                    drop.strategy.as_str(),
                );
                let moved = (drop.at, "DROPPED", (drop.left, "NONE"), AT_CANDIDATE_CLOSED);
                moves.push((who, moved, words.clone()));
            }
            Ok(None) => {}
            Err(why) => out.defects.push(read::Defect {
                table: "candidate_record",
                key: drop.candidate.clone(),
                reason: why.clone(),
            }),
        }
    }
    let closes = close_rows(&out.rows);
    let mut folded = 0usize;
    for ((candidate, instrument_id, strategy), (at, code, (from_list, to_list), basis), words) in
        moves
    {
        let kind = match code {
            "WATCH_ADDED" => Kind::ListWatchAdded,
            "DEMOTED" => Kind::ListDemoted,
            _ => Kind::ListDropped,
        };
        let candidate = candidate.to_string();
        let words = match words {
            Ok(words) => words,
            Err(problem) => {
                out.defects.push(read::Defect {
                    table: "candidate_record",
                    key: format!("{candidate}@{at}"),
                    reason: problem.clone(),
                });
                problem
            }
        };
        let note = format!(
            "목록 {} → {} · {words}",
            list_word(from_list),
            list_word(to_list)
        );
        if kind == Kind::ListDropped
            && let Some(index) = close_row_of(&closes, &out.rows, &candidate, at)
        {
            let close = &mut out.rows[index];
            close.detail = Some(match close.detail.take() {
                Some(before) => format!("{before} · {note}"),
                None => note,
            });
            folded += 1;
            continue;
        }
        let verb = match kind {
            Kind::ListWatchAdded => "워치에 오름",
            Kind::ListDemoted => "워치로 돌아감",
            _ => "목록에서 빠짐",
        };
        let at_basis = match basis {
            "SCENARIO_READY" => AT_SCENARIO_READY,
            "SESSION_CLOSE" => AT_SESSION_CLOSE,
            _ => AT_CANDIDATE_CLOSED,
        };
        out.rows.push(Row {
            kind,
            state: format!("{candidate}:{code}@{at}"),
            symbol: symbol_in(instruments, market, instrument_id).map(str::to_string),
            instrument_id: Some(instrument_id.to_string()),
            account_id: None,
            at_ns: at,
            at_basis,
            observed_ns: None,
            text: format!("{verb} — {words}"),
            cause: None,
            source: "runtime.sqlite candidate_record",
            source_id: format!("{candidate}@{at}"),
            link: Link::Candidate(candidate),
            strategy: Some(strategy.to_string()),
            tone: None,
            detail: Some(note),
        });
    }
    let mut notes = Vec::new();
    if let Some(why) = calendar_why {
        notes.push(format!(
            "거래소 달력을 읽지 못해 세션 마감에 워치로 돌아간 이동은 읽지 못함 — {why}"
        ));
    }
    if folded > 0 {
        notes.push(format!(
            "후보 탈락 알림과 같은 목록 이동 {folded}건은 그 알림에 접음(중복 알림 없음)"
        ));
    }
    out.lines.push(source_line(
        "candidate_lists",
        if calendar_why.is_some() {
            "PARTIAL"
        } else {
            "OK"
        },
        (!notes.is_empty()).then(|| notes.join(" · ")),
    ));
}

/// One list move ([`list_move_rows`]): `(candidate, instrument, strategy)`, the move, and its
/// reason in the registry's words (`Err` = why the reason does not read).
type ListMove<'a> = (
    (&'a str, &'a str, &'a str),
    super::lists::Moved,
    Result<String, String>,
);

/// A list reason (`candidate_lists::place`'s code) in the registry's words, or why it does not
/// read ([`super::lists::lists_reason`]).
fn reason_words(why: &str) -> Result<String, String> {
    super::lists::lists_reason(why).map(|(_, words)| words)
}

/// ③'s decision rows: the runner's candidate closes, at their instants — the candidates `kept`
/// holds closed from `since` on for one of the reasons below, in the store's row order.
fn candidate_rows(
    kept: &Kept,
    instruments: &InstrumentMap,
    market: &str,
    since: i64,
    out: &mut RunnerRead,
) {
    const DROPS: [&str; 5] = [
        "THESIS_INVALIDATED",
        "STRUCTURE_LOST",
        "HORIZON_EXPIRED",
        "EVIDENCE_STALE",
        "GRADE_DEMOTED",
    ];
    for c in kept.candidates.values() {
        let (Some(reason), Some(ended)) = (&c.terminal_reason, c.ended_at_ns) else {
            continue;
        };
        if c.ready
            || ended < since
            || !DROPS.contains(&reason.as_str())
            || instruments.market(&c.instrument_id) != Some(market)
        {
            continue;
        }
        let candidate = c.candidate_id.clone();
        out.rows.push(Row {
            kind: Kind::CandidateDropped,
            state: format!("{candidate}@{ended}"),
            symbol: symbol_in(instruments, market, &c.instrument_id).map(str::to_string),
            instrument_id: Some(c.instrument_id.clone()),
            account_id: None,
            at_ns: ended,
            at_basis: AT_CANDIDATE_CLOSED,
            observed_ns: None,
            text: "후보 탈락".to_string(),
            cause: Some(reason.clone()),
            source: "runtime.sqlite candidate_record",
            source_id: candidate.clone(),
            link: Link::Candidate(candidate),
            strategy: Some(c.strategy_id.clone()),
            tone: None,
            detail: None,
        });
    }
}

// ── the runner's alert instants (FIX-1025 E10) ─────────────────────────────────

/// The source of the runner's written alert instants.
const ALERT_EVENT_SOURCE: &str = "runtime.sqlite alert_event";

/// The digits of a revision's `revision` (the runner's `revision=<n>` word).
fn revision_digits(detail: &Value) -> Option<String> {
    let text = match &detail["revision"] {
        Value::String(text) => text.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

/// ③'s arms and scenario revisions — the runner's written instants (`alert_event`: the instants
/// no other kept fact holds, read through `kept` — [`Kept::sync_events`]) — and the market's
/// newest junk census (the `junk_filter` line, kept in [`RunnerRead::census`]). The arms stay in
/// `kept` ([`RunnerRead::arms`]; their rows are [`armed_row`]'s); every other row is read in the
/// store's order (`at_ns`, `kind`, `subject`). A table that does not read is the `runner_alerts`
/// line (the other rows stand).
fn alert_event_rows(
    tx: &Connection,
    kept: &mut Kept,
    instruments: &InstrumentMap,
    market: &str,
    since: i64,
    out: &mut RunnerRead,
) {
    if let Err(error) = kept.sync_events(tx, market, since) {
        out.lines.push(source_line(
            "runner_alerts",
            "UNREADABLE",
            Some(format!(
                "러너 알림 기록을 읽지 못함 — 진입 대기 · 시나리오 개정 알림과 거르개 판정 건강 없음: {error}"
            )),
        ));
        return;
    }
    out.census_read = true;
    out.arms = Some(Arc::clone(&kept.arms));
    let mut events: Vec<&day_records::AlertEvent> = kept.others.values().collect();
    events.sort_by(|a, b| (a.at_ns, &a.kind, &a.subject).cmp(&(b.at_ns, &b.kind, &b.subject)));
    for event in events {
        let detail: Value = serde_json::from_str(&event.detail_json).unwrap_or(Value::Null);
        let symbol = event
            .symbol
            .as_deref()
            .and_then(|id| symbol_in(instruments, market, id))
            .map(str::to_string);
        let candidate = event.subject.clone();
        match event.kind.as_str() {
            "SCENARIO_REVISED" => {
                let Some(revision) = revision_digits(&detail) else {
                    out.defects.push(read::Defect {
                        table: "alert_event",
                        key: format!("{candidate}@{}", event.at_ns),
                        reason: "시나리오 개정 기록에 판 번호(revision)가 없음 — 알림에서 뺌"
                            .to_string(),
                    });
                    continue;
                };
                let state = format!("{candidate}#{revision}");
                // The strategy the candidate id names (the desk names it, as on the arm's row).
                let strategy = stock_domain::candidate::CandidateId::parse(&candidate)
                    .ok()
                    .map(|id| id.strategy_id().to_string());
                out.rows.push(Row {
                    kind: Kind::ScenarioRevised,
                    state: state.clone(),
                    symbol,
                    instrument_id: event.symbol.clone(),
                    account_id: None,
                    at_ns: event.at_ns,
                    at_basis: AT_RUNNER_TICK,
                    observed_ns: None,
                    text: format!("시나리오 개정 — {revision}번째 판"),
                    // The playbook code and the factory's own words: evidence, not the line.
                    cause: Some(event.code.clone()),
                    source: ALERT_EVENT_SOURCE,
                    source_id: state,
                    link: Link::Candidate(candidate),
                    strategy,
                    tone: None,
                    detail: detail["words"].as_str().map(str::to_string),
                });
            }
            // F25 LIVE-5: a live account's ON or OFF, with the provenance its receipt stated.
            day_records::ALERT_LIVE_APPROVAL_KIND => {
                let on = event.code == "ON";
                let account = event.subject.clone();
                let field = |key: &str| detail[key].as_str().unwrap_or("(기록 없음)").to_string();
                let command = field("command_id");
                let digest = field("request_sha256");
                let state = format!("{account}:{}@{}", event.code, event.at_ns);
                out.rows.push(Row {
                    kind: Kind::LiveApprovalChanged,
                    state: state.clone(),
                    symbol: None,
                    instrument_id: None,
                    account_id: Some(account.clone()),
                    at_ns: event.at_ns,
                    at_basis: AT_RUNTIME_RECEIPT,
                    observed_ns: None,
                    text: if on {
                        format!("실거래 자동매매 켜짐 — 계좌 {account}")
                    } else {
                        format!("실거래 자동매매 꺼짐 — 계좌 {account}")
                    },
                    cause: None,
                    source: ALERT_EVENT_SOURCE,
                    source_id: format!("{account}:{command}"),
                    link: Link::Symbol,
                    strategy: None,
                    tone: None,
                    detail: Some(format!(
                        "명령 {command} · 운영자 {} · 요청 지문 {}",
                        field("operator_sid"),
                        digest.get(..16).unwrap_or(&digest)
                    )),
                });
            }
            day_records::ALERT_CENSUS_KIND => {
                let newer = out
                    .census
                    .as_ref()
                    .is_none_or(|held| (&event.session, event.at_ns) > (&held.session, held.at_ns));
                if newer {
                    out.census = Some(event.clone());
                }
            }
            _ => {}
        }
    }
    out.lines.push(source_line("runner_alerts", "OK", None));
}

/// The ③ row of the arm `arm` written at `at_ns` (FIX-1025 E10): the arm's promotion onto today's
/// candidate list is the same instant when it was judged inside the session (the lists' rule,
/// `candidate_lists::place`) — one row.
fn armed_row(
    at_ns: i64,
    arm: &Arm,
    instruments: &InstrumentMap,
    (market, day): (&str, &super::lists::Day),
) -> Row {
    let (text, note) = match day.session_of(at_ns) {
        Some((open, close)) if at_ns >= open && at_ns < close => (
            "진입 대기 걸림 — 진입 신호 기다림 · 오늘 후보로 오름",
            "목록 워치 → 오늘 후보",
        ),
        Some(_) => (
            "진입 대기 걸림 — 진입 신호 기다림",
            "세션 밖에서 진입 대기 걸림 — 오늘 후보 목록에는 장중 첫 평가에 오름",
        ),
        None => (
            "진입 대기 걸림 — 진입 신호 기다림",
            "그날 세션을 거래소 달력으로 정하지 못함(휴장 또는 달력 없음) — 오늘 후보 승급 여부는 말하지 못함",
        ),
    };
    let candidate = arm.subject.to_string();
    let state = format!("{candidate}@{at_ns}");
    Row {
        kind: Kind::CandidateArmed,
        state: state.clone(),
        symbol: arm
            .symbol
            .as_deref()
            .and_then(|id| symbol_in(instruments, market, id))
            .map(str::to_string),
        instrument_id: arm.symbol.as_deref().map(str::to_string),
        account_id: None,
        at_ns,
        at_basis: AT_RUNNER_TICK,
        observed_ns: None,
        text: text.to_string(),
        cause: None,
        source: ALERT_EVENT_SOURCE,
        source_id: state,
        link: Link::Candidate(candidate),
        strategy: Some(arm.code.to_string()),
        tone: None,
        detail: Some(note.to_string()),
    }
}

/// The arms of `arms` ③'s cap can keep, as rows ([`armed_row`]) — the newest [`TIER_ROW_CAP`]
/// and every other arm of the last one's instant — and how many arms there are. Each arm is its
/// own transition (its key holds its instant), and every arm left out is older than
/// [`TIER_ROW_CAP`] arms, so the cap never keeps it ([`capped`]).
fn newest_arms(
    arms: &Arms,
    instruments: &InstrumentMap,
    (market, day): (&str, &super::lists::Day),
) -> (Vec<Row>, usize) {
    let mut rows = Vec::new();
    let mut last = None;
    for ((at, _), arm) in arms.iter().rev() {
        if rows.len() >= TIER_ROW_CAP && last != Some(*at) {
            break;
        }
        rows.push(armed_row(*at, arm, instruments, (market, day)));
        if rows.len() == TIER_ROW_CAP {
            last = Some(*at);
        }
    }
    (rows, arms.len())
}

// ── what the feed keeps of the runner's stores between reads ─────────────────────

/// An arm (`alert_event` `CANDIDATE_ARMED`) as the feed keeps it: what its row is made of
/// ([`armed_row`]) — its session and detail are never read. Its texts are shared with every other
/// arm that names them ([`Kept::names`]: 11-03 the US window held 383,939 arms of a few thousand
/// candidates, each with its three texts of its own).
#[derive(Clone, Debug)]
struct Arm {
    /// The candidate id (`subject`).
    subject: Arc<str>,
    /// The runner's instrument id (`symbol`).
    symbol: Option<Arc<str>>,
    /// The strategy (`code`).
    code: Arc<str>,
}

/// The texts the kept arms share ([`Arm`]); rebuilt from the arms when it outgrows them.
#[derive(Default)]
struct Names(std::collections::HashSet<Arc<str>>);

/// [`Names`] past this many texts is rebuilt from the arms kept (texts of arms gone dropped).
const NAMES_REBUILT_PAST: usize = 65_536;

impl Names {
    /// `text`, shared.
    fn of(&mut self, text: String) -> Arc<str> {
        if let Some(shared) = self.0.get(text.as_str()) {
            return Arc::clone(shared);
        }
        let shared: Arc<str> = Arc::from(text);
        self.0.insert(Arc::clone(&shared));
        shared
    }

    /// Keeps only the texts `arms` name, when it holds more than [`NAMES_REBUILT_PAST`].
    fn trim(&mut self, arms: &Arms) {
        if self.0.len() <= NAMES_REBUILT_PAST {
            return;
        }
        self.0.clear();
        for arm in arms.values() {
            self.0.insert(Arc::clone(&arm.subject));
            self.0.insert(Arc::clone(&arm.code));
            if let Some(symbol) = &arm.symbol {
                self.0.insert(Arc::clone(symbol));
            }
        }
    }
}

/// The window's arms by `(at_ns, rowid)`, the newest last.
type Arms = BTreeMap<(i64, i64), Arm>;

/// A candidate the feed reads ([`Kept::sync_candidates`]) at its `row_version`: its row's columns
/// and what its record says.
struct HeldCandidate {
    row_version: i64,
    candidate_id: String,
    instrument_id: String,
    strategy_id: String,
    /// `SCENARIO_READY`; else closed.
    ready: bool,
    terminal_reason: Option<String>,
    ended_at_ns: Option<i64>,
    created_at_ns: i64,
    /// What its record says, or why it does not read (`CandidateRecordWire`, a defect); `None` =
    /// a candidate of the other market, its record not read (its rows are never this market's).
    read: Option<Result<HeldRecord, String>>,
    /// The length of the record read (`record_json`, bytes; 0 when not read) — the census' measure
    /// of what the parse holds.
    record_bytes: usize,
}

/// What a candidate's record says for the list moves ([`list_move_rows`]).
enum HeldRecord {
    /// A ready candidate's record and the registry's reading of it (`lists::restore_wire`, `Err` =
    /// why it does not restore), placed on the lists again at each read
    /// (`lists::place_restored`).
    Ready(Box<(CandidateRecordWire, Result<CandidateRegistry, String>)>),
    /// A closed one's move off the lists (`None` = it has no close instant, or was never listed),
    /// read once: a closed record's place does not move with the clock (`candidate_lists::place`).
    Closed(Option<HeldDrop>),
}

/// A closed candidate's move off the lists, as its record says it.
struct HeldDrop {
    candidate: String,
    strategy: String,
    /// Its close instant.
    at: i64,
    /// The list it left (`lists::left_from`).
    left: &'static str,
    /// Why it is on neither list, in the registry's words (`Err` = why the reason does not
    /// read); `Ok(None)` = the record places it on a list (no move); `Err` = why the record does
    /// not restore (a defect).
    placed: Result<Option<Result<String, String>>, String>,
}

/// What the feed keeps of one deployment's `runtime.sqlite` for one market between reads (module
/// doc, "Reading the runner's stores"): the window's alert rows and the candidates its rows are
/// made of, each brought to the store on every read — a row the store no longer holds in the
/// window dropped, a row it holds that is not kept read. The runner writes an `alert_event` row
/// once (the census is deleted and written again at its new instant) and moves a
/// `candidate_record` row's `row_version` with every write, so `(at_ns, rowid)` names an alert row
/// and `(rowid, row_version)` a candidate's record for good; a store whose schema or file is
/// another is read anew. 2026-10-30: each 30-second poll read the US window whole — ~156,000 arms
/// with their detail, ~33,000 candidate records parsed and placed again — 1.5–2.8 s of
/// `runner_rows`, and kept ~400 rows of it.
///
/// 2026-11-03 (after the install, ≥ 1 s reads only): `runner_rows` p50 1.1–1.3 s, p95 6–7 s
/// still — each read listed the window's ~384,000 US arm keys (~150,000 KR) to diff them, and
/// listed the candidates by `state = 'SCENARIO_READY' OR (state = 'CLOSED' AND ended_at_ns >= ?)`,
/// which no index serves (a scan of every row of `candidate_record`, documents in the pages); and
/// each market kept and parsed both markets' 31,540 candidates. Now: the arms written since are
/// the rows above the last one kept ([`Kept::sync_events`]), the ready rows come off the open
/// rows' index, the window's closes off what the market's reads keep of the store's closes
/// (`read::Closes`), and a candidate of the other market is kept unread.
#[derive(Default)]
struct Kept {
    /// The store the rows were read from: its `PRAGMA schema_version` and its file's creation
    /// instant.
    store: Option<(i64, Option<std::time::SystemTime>)>,
    /// The window's arms, shared with the read that serves them.
    arms: Arc<Arms>,
    /// The newest arm kept (by rowid): its rowid, instant and candidate — the arms written since
    /// are the rows above it, while that row is still this arm ([`Kept::sync_events`]).
    last_arm: Option<(i64, i64, Arc<str>)>,
    /// The texts the arms share ([`Arm`]).
    names: Names,
    /// The window start the arms were last brought to (a window that moved back is read whole).
    arms_since: i64,
    /// Every other alert row of the window by `(at_ns, rowid)`, whole.
    others: BTreeMap<(i64, i64), day_records::AlertEvent>,
    /// The ready candidates and the ones closed in the window, by `rowid`.
    candidates: BTreeMap<i64, HeldCandidate>,
    /// The store's closes as this market's reads keep them (`read::Closes`): the window's closed
    /// rows without a scan of the table.
    closes: read::Closes,
    /// The calendar the closed candidates' moves were read on (`lists::Day::calendar`).
    calendar: Option<Arc<dyn MarketCalendar + Send + Sync>>,
}

/// [`Kept`] by deployment folder and market.
type KeptMap = HashMap<(PathBuf, String), Arc<Mutex<Kept>>>;

fn kept_map() -> &'static Mutex<KeptMap> {
    static KEPT: OnceLock<Mutex<KeptMap>> = OnceLock::new();
    KEPT.get_or_init(Default::default)
}

/// Drops what the feed keeps of the runner's stores ([`Kept`]): the next read of each market
/// reads its window whole, as the first read after a start does.
pub fn forget_kept() {
    kept_map()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clear();
}

/// What the feed keeps between reads (the desk's `OPEN_CENSUS`, DESK-1101-RUN P3-3): per
/// deployment and market the runner rows kept ([`Kept`]; one a read is holding right now says so
/// instead of waiting for it), the lake lists decoded (DART months, SEC filers and filings
/// buckets, news partitions) and the near-stop memory — rows by count and their shallow bytes
/// (`size_of` of a row: the strings a row owns are not walked).
pub fn held_census() -> Value {
    fn listed<K, G, T>(
        cache: &Mutex<HashMap<K, Held<G, T>>>,
        rows: impl Fn(&T) -> usize,
        row_size: usize,
    ) -> Value {
        let held = cache.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut failed, mut count) = (0_usize, 0_usize);
        for (_, value) in held.values() {
            match value {
                Ok(value) => count += rows(&**value),
                Err(_) => failed += 1,
            }
        }
        json!({
            "entries": held.len(),
            "failed": failed,
            "rows": count,
            "shallow_bytes": count * row_size,
        })
    }
    let kept: Vec<_> = kept_map()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(key, kept)| (key.clone(), Arc::clone(kept)))
        .collect();
    let runner: Vec<Value> = kept
        .iter()
        .map(|((dir, market), kept)| {
            let place = json!({ "dir": dir.display().to_string(), "market": market });
            let counted = |kept: &Kept| {
                let read = kept.candidates.values().filter(|c| c.read.is_some());
                json!({
                    "arms": kept.arms.len(),
                    "others": kept.others.len(),
                    "candidates": kept.candidates.len(),
                    "records_read": read.clone().count(),
                    "closes": kept.closes.count(),
                    "record_bytes": read.map(|c| c.record_bytes).sum::<usize>(),
                })
            };
            let counts = match kept.try_lock() {
                Ok(kept) => counted(&kept),
                Err(std::sync::TryLockError::Poisoned(kept)) => counted(&kept.into_inner()),
                Err(std::sync::TryLockError::WouldBlock) => {
                    json!({ "unavailable": "a read holds it now" })
                }
            };
            json!({ "at": place, "kept": counts })
        })
        .collect();
    let near = near_memory()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .rows
        .len();
    json!({
        "runner": runner,
        "kr_dart_months": listed(kr_cache(), |(_, rows)| rows.len(), size_of::<KrFiling>()),
        "us_filers": listed(us_filer_cache(), Vec::len, size_of::<(i64, i64, Vec<String>)>()),
        "us_filings_buckets": listed(us_bucket_cache(), Vec::len, size_of::<UsFiling>()),
        "news_partitions": listed(
            news_cache(),
            |partition| partition.values().map(Vec::len).sum(),
            size_of::<(i64, Option<i64>, NewsEntry)>(),
        ),
        "near_rows": near,
    })
}

/// The window's other alert rows — the revisions, the census, a live account's ON or OFF: every
/// kind but the arm, read off the table's key (`kind` leads it), whole at each read (a few hundred
/// a week; the census is deleted and written again, so one kept could be gone). `+` keeps SQLite
/// off the market's instants index, whose window is every arm of the market.
const OTHER_ROWS: &str = "SELECT rowid, market, kind, subject, symbol, session, at_ns, code, \
     detail_json FROM alert_event WHERE kind IN ('SCENARIO_REVISED', 'JUNK_HEALTH', \
     'LIVE_APPROVAL_CHANGED') AND +market = ?1 AND +at_ns >= ?2";

/// The arm columns a row is made of ([`Arm`]) — the detail is never read.
const ARM_COLUMNS: &str = "SELECT rowid, at_ns, subject, symbol, code FROM alert_event";

/// The window's arms of a market, every one (a first read, or a store whose newest kept arm
/// moved).
const ARMS_OF_WINDOW: &str = "WHERE market = ?1 AND at_ns >= ?2 AND kind = 'CANDIDATE_ARMED'";

/// The market's arms above a rowid, off the rowid alone (`+` keeps SQLite off the key and the
/// instants index).
const ARMS_ABOVE: &str = "WHERE rowid > ?3 AND +kind = 'CANDIDATE_ARMED' AND +market = ?1 \
     AND +at_ns >= ?2";

/// The ready candidates and their versions, off the open rows' index (`read::OPEN_ROWS`: a ready
/// row is open).
const READY_ROWS: &str = "SELECT rowid, row_version FROM candidate_record \
     WHERE state <> 'CLOSED' AND state = 'SCENARIO_READY'";

/// A candidate's columns by rowid (its record apart: [`RECORD_AT`]).
const CANDIDATE_AT: &str = "SELECT row_version, candidate_id, instrument_id, strategy_id, state, \
     terminal_reason, ended_at_ns, created_at_ns FROM candidate_record WHERE rowid = ?1";

/// A candidate's record by rowid.
const RECORD_AT: &str = "SELECT record_json FROM candidate_record WHERE rowid = ?1";

impl Kept {
    /// The kept reads of the deployment in `dir` for `market` (the lock is held only to find
    /// them).
    fn of(dir: &Path, market: &str) -> Arc<Mutex<Kept>> {
        let mut map = kept_map().lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(
            map.entry((dir.to_path_buf(), market.to_string()))
                .or_default(),
        )
    }

    /// Starts a read of the store at `path` through `tx`: what was kept of another store — a
    /// schema that moved, a file replaced — is dropped.
    fn hold(&mut self, tx: &Connection, path: &Path) -> rusqlite::Result<()> {
        let schema: i64 = tx.query_row("PRAGMA schema_version", [], |r| r.get(0))?;
        let created = std::fs::metadata(path).ok().and_then(|m| m.created().ok());
        let store = Some((schema, created));
        if self.store != store {
            *self = Kept {
                store,
                ..Kept::default()
            };
        }
        Ok(())
    }

    /// Brings the kept alert rows of `market` to the window from `since` as `tx` reads it. The
    /// arms before the window leave; the arms written since are the market's arm rows above the
    /// newest one kept — an arm is written once and deleted only when a week old (the prune at a
    /// market's close, outside the window), and a new row takes a rowid above every row there
    /// (SQLite's rule), so above that arm while it is there — read off the rowid ([`ARMS_ABOVE`]);
    /// when that row is no longer that arm (pruned, the file rewritten) or the window starts
    /// before the last one's start, the window's arms are read again whole. The other rows are
    /// read whole ([`OTHER_ROWS`]). An arm's detail is not read.
    fn sync_events(&mut self, tx: &Connection, market: &str, since: i64) -> rusqlite::Result<()> {
        let mut others = BTreeMap::new();
        {
            let mut stmt = tx.prepare_cached(OTHER_ROWS)?;
            let mut rows = stmt.query(params![market, since])?;
            while let Some(row) = rows.next()? {
                let rowid: i64 = row.get(0)?;
                let event = day_records::AlertEvent {
                    market: row.get(1)?,
                    kind: row.get(2)?,
                    subject: row.get(3)?,
                    symbol: row.get(4)?,
                    session: row.get(5)?,
                    at_ns: row.get(6)?,
                    code: row.get(7)?,
                    detail_json: row.get(8)?,
                };
                others.insert((event.at_ns, rowid), event);
            }
        }
        self.others = others;
        let last_stands = match &self.last_arm {
            Some((rowid, at_ns, subject)) => {
                let there: Option<(String, i64, String)> = tx
                    .query_row(
                        "SELECT kind, at_ns, subject FROM alert_event WHERE rowid = ?1",
                        [rowid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                there.is_some_and(|(kind, at, there)| {
                    kind == "CANDIDATE_ARMED" && at == *at_ns && *there == **subject
                })
            }
            None => false,
        } && since >= self.arms_since;
        self.arms_since = since;
        let above = self.last_arm.as_ref().map_or(0, |(rowid, _, _)| *rowid);
        let arms = Arc::make_mut(&mut self.arms);
        if last_stands {
            *arms = arms.split_off(&(since, i64::MIN));
        } else {
            arms.clear();
            self.last_arm = None;
        }
        let filter = if last_stands {
            ARMS_ABOVE
        } else {
            ARMS_OF_WINDOW
        };
        let mut stmt = tx.prepare_cached(&format!("{ARM_COLUMNS} {filter}"))?;
        let mut rows = if last_stands {
            stmt.query(params![market, since, above])?
        } else {
            stmt.query(params![market, since])?
        };
        while let Some(row) = rows.next()? {
            let rowid: i64 = row.get(0)?;
            let at_ns: i64 = row.get(1)?;
            let subject = self.names.of(row.get::<_, String>(2)?);
            if self
                .last_arm
                .as_ref()
                .is_none_or(|(last, _, _)| rowid > *last)
            {
                self.last_arm = Some((rowid, at_ns, Arc::clone(&subject)));
            }
            let symbol = row
                .get::<_, Option<String>>(3)?
                .map(|symbol| self.names.of(symbol));
            let code = self.names.of(row.get::<_, String>(4)?);
            arms.insert(
                (at_ns, rowid),
                Arm {
                    subject,
                    symbol,
                    code,
                },
            );
        }
        self.names.trim(arms);
        Ok(())
    }

    /// Brings the kept candidates to the ones `tx` reads now — every ready one and every one
    /// closed from `from` on — without a scan of the table: the ready rows and their versions off
    /// the open rows' index ([`READY_ROWS`]), the window's closes off what this market's reads keep
    /// of the store's closes (`read::Closes` — a closed row never changes, so a kept one stands). A
    /// candidate gone or written since is dropped; the others are read by their rowid, the record
    /// parsed by its owner (`CandidateRecordWire`) when `wanted` takes its instrument (this
    /// market's, or one of no known market) and, for a closed one, its move off the lists read
    /// once on `day`'s calendar. Kept moves read on another calendar are read again.
    fn sync_candidates(
        &mut self,
        tx: &Connection,
        from: i64,
        day: &super::lists::Day,
        wanted: &dyn Fn(&str) -> bool,
    ) -> rusqlite::Result<()> {
        let calendar = day.calendar().cloned();
        let same = match (&self.calendar, &calendar) {
            (None, None) => true,
            (Some(held), Some(now)) => Arc::ptr_eq(held, now),
            _ => false,
        };
        if !same {
            self.candidates.clear();
            self.calendar = calendar;
        }
        let ready: HashMap<i64, i64> = {
            let mut stmt = tx.prepare_cached(READY_ROWS)?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let closed: Vec<i64> = self.closes.from(tx, from)?;
        let closed_set: HashSet<i64> = closed.iter().copied().collect();
        self.candidates.retain(|rowid, held| {
            let listed = if held.ready {
                ready.get(rowid) == Some(&held.row_version)
            } else {
                closed_set.contains(rowid)
            };
            listed && (held.read.is_some() || !wanted(&held.instrument_id))
        });
        let mut missing: Vec<i64> = ready
            .keys()
            .chain(closed.iter())
            .filter(|rowid| !self.candidates.contains_key(rowid))
            .copied()
            .collect();
        if missing.is_empty() {
            return Ok(());
        }
        missing.sort_unstable();
        let mut columns = tx.prepare_cached(CANDIDATE_AT)?;
        let mut record = tx.prepare_cached(RECORD_AT)?;
        for rowid in missing {
            let held = columns
                .query_row([rowid], |row| {
                    Ok(HeldCandidate {
                        row_version: row.get(0)?,
                        candidate_id: row.get(1)?,
                        instrument_id: row.get(2)?,
                        strategy_id: row.get(3)?,
                        ready: row.get::<_, String>(4)? == "SCENARIO_READY",
                        terminal_reason: row.get(5)?,
                        ended_at_ns: row.get(6)?,
                        created_at_ns: row.get(7)?,
                        read: None,
                        record_bytes: 0,
                    })
                })
                .optional()?;
            let Some(mut held) = held else {
                continue;
            };
            if wanted(&held.instrument_id) {
                let json: String = record.query_row([rowid], |r| r.get(0))?;
                held.record_bytes = json.len();
                held.read = Some(held_record(&json, held.ready, day));
            }
            self.candidates.insert(rowid, held);
        }
        Ok(())
    }
}

/// What the record `json` of a candidate says for the list moves ([`HeldRecord`]; `ready` = it is
/// `SCENARIO_READY`), or why it does not read — the owner's parse (`read::candidate_rows`'s
/// words).
fn held_record(json: &str, ready: bool, day: &super::lists::Day) -> Result<HeldRecord, String> {
    let wire: CandidateRecordWire = serde_json::from_str(json)
        .map_err(|error| format!("CandidateRecordWire 로 읽을 수 없음 — {error}"))?;
    if ready {
        let restored = super::lists::restore_wire(&wire);
        return Ok(HeldRecord::Ready(Box::new((wire, restored))));
    }
    Ok(HeldRecord::Closed(held_drop(&wire, day)))
}

/// A closed record's move off the lists ([`HeldDrop`]): the list it left at its close on `day`'s
/// calendar (`lists::left_from`, `None` = never listed) and why it is on neither list
/// (`lists::place_wire` — a closed record's answer, whatever the session and instant).
fn held_drop(wire: &CandidateRecordWire, day: &super::lists::Day) -> Option<HeldDrop> {
    let at = wire.terminal.as_ref()?.at_ns;
    let left = super::lists::left_from(wire, day, at)?;
    let placed = match super::lists::place_wire(wire, day.session, day.now_ns) {
        Ok(Err(why)) => Ok(Some(reason_words(&why))),
        Ok(Ok(_)) => Ok(None),
        Err(why) => Err(why),
    };
    Some(HeldDrop {
        candidate: wire.id.as_str().to_string(),
        strategy: wire.id.strategy_id().to_string(),
        at,
        left,
        placed,
    })
}

// ── junk filter health ─────────────────────────────────────────────────────────

/// One market's census for the desk ([`junk_health_block`]): the state, the session, the counts,
/// the unjudged share, the causes in words and the sentence; `None` = none in the window. The
/// census is the runner's `JUNK_HEALTH` row (`composition/junk_filter.rs` `JunkHealth`, its
/// counts in `detail_json`).
pub(crate) fn junk_health_value(census: Option<&day_records::AlertEvent>) -> Option<Value> {
    let census = census?;
    let detail: Value = serde_json::from_str(&census.detail_json).unwrap_or(Value::Null);
    // A census without its state code is no warning and no OK (G2-T3 L8): `UNSTATED`.
    let state = if census.code.trim().is_empty() {
        "UNSTATED".to_string()
    } else {
        census.code.clone()
    };
    let unstated = state == "UNSTATED";
    let n = |key: &str| detail[key].as_i64();
    let causes: Vec<Value> = detail["causes"]
        .as_object()
        .map(|causes| {
            causes
                .iter()
                .filter_map(|(code, count)| {
                    Some(json!({"code": code, "words": super::lists::junk_words(code), "count": count.as_i64()?}))
                })
                .collect()
        })
        .unwrap_or_default();
    let warning = !unstated && state != "OK";
    let share = n("unjudged_ppm").map(|ppm| format!("{:.1}%", ppm as f64 / 10_000.0));
    let count = |key: &str| n(key).map_or_else(|| "—".into(), |v| v.to_string());
    let mut sentence = format!(
        "잡주 거르개 판정 {} — {}종목 중 걸림 {} · 통과 {} · 일부 규칙만 판정하고 통과 {} · 판정 못 함 {}{}",
        census.session,
        count("judged"),
        count("junk"),
        count("pass"),
        count("pass_partial"),
        count("unjudged"),
        share
            .as_ref()
            .map_or_else(String::new, |s| format!("({s})")),
    );
    if unstated {
        sentence = format!(
            "러너의 거르개 판정 건강 기록에 상태 코드가 없음 — 경고인지 정상인지 말하지 못함. {sentence}"
        );
    } else if warning {
        sentence = format!(
            "판정의 절반 넘게 규칙을 판정하지 못함 — {} · 새 발견이 거르개를 판정 없이 지나감. {sentence}",
            super::lists::junk_words(&state)
        );
    }
    let mut value = json!({
        "state": state,
        "warning": warning,
        "session": census.session,
        "observed_at": super::at_ns(census.at_ns),
        "judged": n("judged"),
        "junk": n("junk"),
        "pass": n("pass"),
        "pass_partial": n("pass_partial"),
        "unjudged": n("unjudged"),
        "unjudged_ppm": n("unjudged_ppm"),
        "causes": causes,
        "sentence": sentence,
    });
    blank::reason_nulls(&mut value, |key| {
        blank::unjudgeable(
            format!("러너의 거르개 판정 건강 기록에 {key} 값이 없거나 읽히지 않음"),
            "runtime.sqlite alert_event JUNK_HEALTH",
            "기록 형식",
        )
    });
    Some(value)
}

/// Why a market has no census: none written in the window, or no runner record read at all.
fn census_missing(read_any: bool) -> &'static str {
    if read_any {
        "잡주 판정 실행 기록 없음(최근 7일) — 러너가 이 기간에 이 시장의 판정을 세지 않았음"
    } else {
        "러너 기록이 아직 없거나 열리지 않아 잡주 거르개 판정 건강을 읽지 못함 — 사유는 러너 알림 기록 줄"
    }
}

/// The `junk_filter` source line of one market's newest census (module doc, "The junk filter's
/// health"); `read_any` = some deployment's alert rows read.
fn junk_health_line(census: Option<&day_records::AlertEvent>, read_any: bool) -> Value {
    match junk_health_value(census) {
        None => source_line(
            "junk_filter",
            if read_any { "MISSING" } else { "UNREADABLE" },
            Some(census_missing(read_any).into()),
        ),
        Some(value) if value["state"] == "UNSTATED" => source_line(
            "junk_filter",
            "UNSTATED",
            value["sentence"].as_str().map(str::to_string),
        ),
        Some(value) if value["warning"] == true => source_line(
            "junk_filter",
            "WARN",
            value["sentence"].as_str().map(str::to_string),
        ),
        Some(_) => source_line("junk_filter", "OK", None),
    }
}

/// The junk-filter census rows of `market` written at or after `since_ns` — what
/// `day_records::alert_events_of(conn, market, ALERT_CENSUS_KIND, since_ns)` reads, the same rows
/// in the same order — found by their kind (`alert_event`'s key leads with it: one row a session
/// a market) rather than by the market's index (`alert_event_by_market`), which SQLite's planner
/// picks for `market = ?` and which walks every arm instant of the window to find them (2026-11-03:
/// ~50,000 a market, each a table row read; the data board's census ran on every tick that read
/// the runner's stores — the importer tick's `gate` part, p95 1.6 s). `+market` keeps the market a
/// filter, not an index key; the table is `STRICT`, so the comparison is the same.
fn census_events(
    conn: &Connection,
    market: &str,
    since_ns: i64,
) -> Result<Vec<day_records::AlertEvent>, stock_domain::error::DomainError> {
    let mut stmt = conn.prepare(
        "SELECT market, kind, subject, symbol, session, at_ns, code, detail_json
           FROM alert_event WHERE +market = ?1 AND kind = ?3 AND at_ns >= ?2
          ORDER BY at_ns, kind, subject",
    )?;
    let rows = stmt.query_map(
        params![market, since_ns, day_records::ALERT_CENSUS_KIND],
        |row| {
            Ok(day_records::AlertEvent {
                market: row.get(0)?,
                kind: row.get(1)?,
                subject: row.get(2)?,
                symbol: row.get(3)?,
                session: row.get(4)?,
                at_ns: row.get(5)?,
                code: row.get(6)?,
                detail_json: row.get(7)?,
            })
        },
    )?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// `ui.data_health.v1` `junk_filter` (module doc, "The junk filter's health"): each market's newest
/// census in the alert window from every deployment's `runtime.sqlite` — `null` with its reason
/// when none was written — and the `runner_alerts` line.
pub(crate) fn junk_health_block(config: &RuntimeConfig, now_ns: i64) -> Value {
    let since = now_ns - WINDOW_NS;
    let mut newest: BTreeMap<String, day_records::AlertEvent> = BTreeMap::new();
    let mut broken: Vec<String> = Vec::new();
    let mut read_any = false;
    // Every store that did not open is not there yet (no runner started in that folder).
    let mut only_missing = true;
    for dir in &config.state_dirs {
        let (db, conn) = read::open_checked(
            dir,
            read::RUNTIME_DB,
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        );
        let Some(conn) = conn else {
            only_missing &= db.status == crate::legacy_import::SourceStatus::Missing;
            broken.push(format!(
                "{} — {}",
                db.path.display(),
                db.reason.unwrap_or_else(|| "열지 못함".into())
            ));
            continue;
        };
        for market in ["KR", "US"] {
            // The census rows alone (the window holds ~50,000 arm instants a market).
            match census_events(&conn, market, since) {
                Ok(events) => {
                    read_any = true;
                    for event in events {
                        let newer = newest.get(market).is_none_or(|held| {
                            (&event.session, event.at_ns) > (&held.session, held.at_ns)
                        });
                        if newer {
                            newest.insert(market.to_string(), event);
                        }
                    }
                }
                Err(error) => {
                    only_missing = false;
                    broken.push(format!("{} {market} — {error}", dir.display()));
                }
            }
        }
    }
    let line = if !config.configured() {
        source_line(
            "runner_alerts",
            "NOT_CONFIGURED",
            Some("러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".into()),
        )
    } else if broken.is_empty() {
        source_line("runner_alerts", "OK", None)
    } else {
        source_line(
            "runner_alerts",
            match (read_any, only_missing) {
                (true, _) => "PARTIAL",
                (false, true) => "MISSING",
                (false, false) => "UNREADABLE",
            },
            Some(format!(
                "{} — {}",
                if only_missing && !read_any {
                    "러너 알림 기록이 아직 없음"
                } else {
                    "러너 알림 기록을 읽지 못함"
                },
                broken.join("; ")
            )),
        )
    };
    let mut markets = Map::new();
    for market in ["KR", "US"] {
        let value = junk_health_value(newest.get(market));
        let missing = value.is_none();
        markets.insert(market.to_string(), value.unwrap_or(Value::Null));
        if missing {
            markets.insert(
                format!("{market}_blank_reason"),
                blank::not_ready(census_missing(read_any), None, None, ""),
            );
        }
    }
    json!({"markets": markets, "source": line})
}

// ── lake filing lists ──────────────────────────────────────────────────────────

/// One DART list row a rule reads.
#[derive(Clone, Debug)]
struct KrFiling {
    symbol: String,
    receipt: String,
    title: String,
    available_at_ns: i64,
}

/// One SEC row a rule reads.
#[derive(Clone, Debug)]
struct UsFiling {
    cik: i64,
    accession: String,
    text: String,
    knowable_at_ns: i64,
    first_seen_ns: i64,
}

/// A lake list decoded at one committed generation (`CURRENT`; `None` = nothing committed) and
/// kept until `CURRENT` names another: the rows a rule reads, every instant — the window
/// (`since`, `now`) is applied when they are handed out, so a kept read answers exactly what a
/// fresh read would. A read that failed is kept for its generation too (it would fail again).
///
/// 2026-10-20 22:24– (US session): the 64 SEC buckets (132 MB) were read, SHA-256 verified and
/// decoded again every 60 s, so `ui.alert_feed.v1` took 12–27 s and `ui.lists.v1` 17–32 s on every
/// poll and held the desk's read pool — the instrument page's first requests waited behind them
/// past the desk's 10 s limit. The KR list was fast only because it was empty (no Rust DART
/// read had ever connected).
type Held<G, T> = (G, Result<Arc<T>, String>);

/// The DART months, by analysis lake and month.
type KrCache = Mutex<HashMap<(PathBuf, String), Held<Option<u64>, (bool, Vec<KrFiling>)>>>;
/// The SEC filer reads (cik, read instant, tickers) of every bucket, by analysis lake.
type FilerCache = Mutex<HashMap<PathBuf, Held<Vec<Option<u64>>, Vec<(i64, i64, Vec<String>)>>>>;
/// The SEC filings buckets, by analysis lake and bucket.
/// One SEC filings bucket's kept rows by `(lake, bucket)`, held at `(its generation, the UTC day
/// they are kept from)` ([`us_bucket`]).
type BucketCache = Mutex<HashMap<(PathBuf, u32), Held<(Option<u64>, i64), Vec<UsFiling>>>>;
/// One symbol's news as the verdict reads it ([`tone_moves`]): each entry's receipt, its
/// publication (an item's), and what it adds.
type NewsEntries = Vec<(i64, Option<i64>, NewsEntry)>;
/// One `company_news` partition (a market's month and bucket) decoded at one generation: each
/// ticker's entries in the partition's row order ([`news_partition`]).
type NewsPartition = HashMap<String, NewsEntries>;
/// The `company_news` partitions, by analysis lake, market, month and bucket (2026-10-28: the
/// alert feed read both months' bucket of every one of ~1,200 US symbols — ~2,400 verified
/// decodes of 128 partitions, 31–42 s a US computation, again whenever the 60 s reuse of a
/// symbol's read ran out; a partition moves once a day, at the news collection).
type NewsCache =
    Mutex<HashMap<(PathBuf, String, String, u32), Held<NewsGeneration, NewsPartition>>>;
/// What a news partition's decode stands for: the generation `CURRENT` names and whether the
/// partition carries a retire marker — a partition retired under the terms keeps its `CURRENT`
/// until the lake's gc and reads as nothing (`company_news::read_partition`), so a decode from
/// before its retirement is not served after it.
type NewsGeneration = (Option<u64>, bool);

fn kr_cache() -> &'static KrCache {
    static CACHE: OnceLock<KrCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn us_filer_cache() -> &'static FilerCache {
    static CACHE: OnceLock<FilerCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn us_bucket_cache() -> &'static BucketCache {
    static CACHE: OnceLock<BucketCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn news_cache() -> &'static NewsCache {
    static CACHE: OnceLock<NewsCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The rows `cache` holds at `key` when they were decoded at `generation`, else `read()`
/// (which returns the generation it read at) kept in their place.
fn held_at<K: std::hash::Hash + Eq + Clone, G: PartialEq + Clone, T>(
    cache: &Mutex<HashMap<K, Held<G, T>>>,
    key: &K,
    generation: G,
    read: impl FnOnce() -> Result<(G, T), String>,
) -> Result<Arc<T>, String> {
    {
        let held = cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((at, value)) = held.get(key)
            && *at == generation
        {
            return value.clone();
        }
    }
    let (at, value) = match read() {
        Ok((at, rows)) => (at, Ok(Arc::new(rows))),
        Err(why) => (generation, Err(why)),
    };
    cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(key.clone(), (at, value.clone()));
    value
}

/// The DART list's rule-read rows (`title_kept`, corrections left out) available from `since`
/// through `now`; `Ok(None)` = no month of the window was collected.
fn kr_filings(analysis: &Path, since: i64, now: i64) -> Result<Option<Arc<Vec<KrFiling>>>, String> {
    use stock_analysis::screen_sources::{is_correction, title_kept};
    let tz = market_tz(stock_domain::market::MarketId::Kr);
    let from = local_datetime(since, tz).date_naive();
    let to = local_datetime(now, tz).date_naive();
    let mut rows = Vec::new();
    let mut months_read = 0_usize;
    for month in stock_analysis::dart_filings::months(from, to) {
        let generation = stock_analysis::dart_filings::month_generation(analysis, &month)
            .map_err(|e| format!("dart_filings {month}: {e}"))?;
        if generation.is_none() {
            continue;
        }
        let kept = held_at(
            kr_cache(),
            &(analysis.to_path_buf(), month.clone()),
            generation,
            || {
                let (at, read) = stock_analysis::dart_filings::read_month_held(analysis, &month)
                    .map_err(|e| format!("dart_filings {month}: {e}"))?;
                let read_any = !read.is_empty();
                let kept: Vec<KrFiling> = read
                    .into_iter()
                    .filter(|row| !row.is_read())
                    .filter_map(|row| {
                        let (Some(symbol), Some(title), Some(receipt)) =
                            (row.stock_code, row.report_nm, row.rcept_no)
                        else {
                            return None;
                        };
                        (!is_correction(&title) && title_kept(&title)).then_some(KrFiling {
                            symbol,
                            receipt,
                            title,
                            available_at_ns: row.available_at_ns,
                        })
                    })
                    .collect();
                Ok((at, (read_any, kept)))
            },
        )?;
        let (read_any, list) = &*kept;
        if *read_any {
            months_read += 1;
        }
        rows.extend(
            list.iter()
                .filter(|f| since <= f.available_at_ns && f.available_at_ns <= now)
                .cloned(),
        );
    }
    Ok((months_read > 0).then(|| Arc::new(rows)))
}

/// Whether an SEC form's reading reduces (`classify_offering`, else `classify` — the F4 rule).
fn us_adverse(text: &str) -> bool {
    use stock_strategy::disclosure::{classify, classify_offering};
    classify_offering(text)
        .unwrap_or_else(|| classify(text))
        .reduces()
}

/// Ticker → CIK from every filer bucket's newest read (`sec_filers.v1`); `Ok(None)` = never
/// collected.
fn us_ciks(analysis: &Path, now: i64) -> Result<Option<Arc<HashMap<String, i64>>>, String> {
    use stock_analysis::sec_filings::{BUCKETS, filers_generation, read_filers_held};
    let mut generations = Vec::with_capacity(BUCKETS as usize);
    for bucket in 0..BUCKETS {
        generations.push(
            filers_generation(analysis, bucket)
                .map_err(|e| format!("sec_filers {bucket:02}: {e}"))?,
        );
    }
    let reads = held_at(
        us_filer_cache(),
        &analysis.to_path_buf(),
        generations,
        || {
            let mut at = Vec::with_capacity(BUCKETS as usize);
            let mut rows = Vec::new();
            for bucket in 0..BUCKETS {
                let (generation, read) = read_filers_held(analysis, bucket)
                    .map_err(|e| format!("sec_filers {bucket:02}: {e}"))?;
                at.push(generation);
                rows.extend(read.into_iter().map(|r| (r.cik, r.read_at_ns, r.tickers)));
            }
            Ok((at, rows))
        },
    )?;
    let mut latest: HashMap<i64, (i64, &Vec<String>)> = HashMap::new();
    for (cik, read_at, tickers) in reads.iter() {
        if *read_at > now {
            continue;
        }
        if latest.get(cik).is_none_or(|(at, _)| at < read_at) {
            latest.insert(*cik, (*read_at, tickers));
        }
    }
    if latest.is_empty() {
        return Ok(None);
    }
    let mut stamped: HashMap<String, (i64, i64)> = HashMap::new();
    for (cik, (at, tickers)) in latest {
        for ticker in tickers {
            if stamped.get(ticker).is_none_or(|(held, _)| *held < at) {
                stamped.insert(ticker.clone(), (at, cik));
            }
        }
    }
    Ok(Some(Arc::new(
        stamped.into_iter().map(|(t, (_, cik))| (t, cik)).collect(),
    )))
}

/// One SEC filings bucket's rows a rule reads (`sec_kept`, or adverse), knowable from `since`
/// and seen by `now`. A bucket's rows are kept per committed generation from the UTC day before
/// `since`'s (built only from there — `read_filings_held_where`; a later day reads the bucket
/// again): until 2026-11-04 every filing of a bucket's whole history was built and the rule-read
/// ones kept (US 155,534 rows in the 11-03 census, of 3.3 M), and each read copied a bucket's
/// rows to keep its window's.
fn us_bucket(
    analysis: &Path,
    bucket: u32,
    since: i64,
    now: i64,
) -> Result<Option<Arc<Vec<UsFiling>>>, String> {
    use stock_analysis::screen_sources::sec_kept;
    use stock_analysis::sec_filings::{filings_generation, read_filings_held_where};
    let generation = filings_generation(analysis, bucket)
        .map_err(|e| format!("sec_filings {bucket:02}: {e}"))?;
    let floor_day = since.div_euclid(DAY_NS) - 1;
    let floor_ns = floor_day.saturating_mul(DAY_NS);
    let kept = held_at(
        us_bucket_cache(),
        &(analysis.to_path_buf(), bucket),
        (generation, floor_day),
        || {
            let (at, read) = read_filings_held_where(analysis, bucket, |known| known >= floor_ns)
                .map_err(|e| format!("sec_filings {bucket:02}: {e}"))?;
            let rows = read
                .into_iter()
                .filter_map(|f| {
                    let text = f.form_items();
                    (sec_kept(&text) || us_adverse(&text)).then(|| UsFiling {
                        cik: f.cik,
                        knowable_at_ns: f.knowable_at_ns(),
                        accession: f.accession,
                        text,
                        first_seen_ns: f.first_seen_ns,
                    })
                })
                .collect();
            Ok(((at, floor_day), rows))
        },
    )?;
    Ok(Some(Arc::new(
        kept.iter()
            .filter(|f| {
                f.knowable_at_ns >= since && f.knowable_at_ns <= now && f.first_seen_ns <= now
            })
            .cloned()
            .collect(),
    )))
}

/// ② adverse filings of `held` and ④ rule-read filings of `watched`, and the `sources` line.
fn filing_rows(
    root: &Path,
    market: &str,
    held: &BTreeSet<String>,
    watched: &BTreeSet<String>,
    since: i64,
    now: i64,
) -> (Vec<Row>, Value) {
    let analysis = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let mut rows = Vec::new();
    let list_name = if market == "KR" {
        "dart_filings"
    } else {
        "sec_filings"
    };
    if held.is_empty() && watched.is_empty() {
        return (
            rows,
            source_line(
                list_name,
                "NOT_APPLICABLE",
                Some("보유 · 후보 · 요청 · 관심 종목이 없음 — 읽을 공시 없음".into()),
            ),
        );
    }
    let row = |kind: Kind,
               symbol: &str,
               state: String,
               at: i64,
               basis: &'static str,
               observed: i64,
               text: String,
               tone: Option<&'static str>| Row {
        kind,
        state: state.clone(),
        instrument_id: None,
        symbol: Some(symbol.to_string()),
        account_id: None,
        at_ns: at,
        at_basis: basis,
        observed_ns: Some(observed),
        text,
        cause: None,
        source: if market == "KR" {
            "lake dart_filings"
        } else {
            "lake sec_filings"
        },
        source_id: state,
        link: Link::Symbol,
        strategy: None,
        tone,
        detail: None,
    };
    let line = match market {
        "KR" => match kr_filings(&analysis, since, now) {
            Err(why) => source_line("dart_filings", "UNREADABLE", Some(why)),
            Ok(None) => source_line(
                "dart_filings",
                "MISSING",
                Some(
                    "DART 공시 목록이 이 기간에 수집되지 않음 — 공시 알림 없음(없는 공시가 아님)"
                        .into(),
                ),
            ),
            Ok(Some(list)) => {
                use stock_strategy::disclosure::classify;
                for f in list.iter().filter(|f| f.available_at_ns >= since) {
                    if held.contains(&f.symbol) {
                        if classify(&f.title).reduces() {
                            rows.push(row(
                                Kind::AdverseFiling,
                                &f.symbol,
                                f.receipt.clone(),
                                f.available_at_ns,
                                AT_FILING_LISTED,
                                f.available_at_ns,
                                format!("악재 공시 · {}", f.title),
                                Some(disclosure_tone(&f.title).code()),
                            ));
                        }
                    } else if watched.contains(&f.symbol) {
                        rows.push(row(
                            Kind::Filing,
                            &f.symbol,
                            f.receipt.clone(),
                            f.available_at_ns,
                            AT_FILING_LISTED,
                            f.available_at_ns,
                            format!("공시 · {}", f.title),
                            Some(disclosure_tone(&f.title).code()),
                        ));
                    }
                }
                source_line("dart_filings", "OK", None)
            }
        },
        _ => match us_ciks(&analysis, now) {
            Err(why) => source_line("sec_filings", "UNREADABLE", Some(why)),
            Ok(None) => source_line(
                "sec_filings",
                "MISSING",
                Some("SEC 제출자 목록이 수집되지 않음 — 공시 알림 없음(없는 공시가 아님)".into()),
            ),
            Ok(Some(ciks)) => {
                let mut wanted: BTreeMap<u32, Vec<(i64, &str, bool)>> = BTreeMap::new();
                let mut unmapped: Vec<&str> = Vec::new();
                for (symbol, is_held) in held.iter().map(|s| (s.as_str(), true)).chain(
                    watched
                        .iter()
                        .filter(|s| !held.contains(*s))
                        .map(|s| (s.as_str(), false)),
                ) {
                    // KIS spells a class share `BRK/B`, SEC `BRK-B`.
                    let cik = ciks
                        .get(symbol)
                        .or_else(|| ciks.get(&symbol.replace('/', "-")))
                        .copied();
                    match cik {
                        Some(cik) => wanted
                            .entry(stock_analysis::sec_filings::bucket_of(cik))
                            .or_default()
                            .push((cik, symbol, is_held)),
                        None => unmapped.push(symbol),
                    }
                }
                let mut broken: Vec<String> = Vec::new();
                for (bucket, members) in wanted {
                    match us_bucket(&analysis, bucket, since, now) {
                        Err(why) => broken.push(why),
                        Ok(None) => {}
                        Ok(Some(list)) => {
                            for f in list.iter().filter(|f| f.knowable_at_ns >= since) {
                                for (cik, symbol, is_held) in &members {
                                    if f.cik != *cik {
                                        continue;
                                    }
                                    if *is_held {
                                        if us_adverse(&f.text) {
                                            rows.push(row(
                                                Kind::AdverseFiling,
                                                symbol,
                                                f.accession.clone(),
                                                f.knowable_at_ns,
                                                AT_FILING_ACCEPTED,
                                                f.first_seen_ns,
                                                format!("악재 공시 · {}", f.text),
                                                Some(disclosure_tone(&f.text).code()),
                                            ));
                                        }
                                    } else {
                                        rows.push(row(
                                            Kind::Filing,
                                            symbol,
                                            f.accession.clone(),
                                            f.knowable_at_ns,
                                            AT_FILING_ACCEPTED,
                                            f.first_seen_ns,
                                            format!("공시 · {}", f.text),
                                            Some(disclosure_tone(&f.text).code()),
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                if !broken.is_empty() {
                    source_line("sec_filings", "UNREADABLE", Some(broken.join("; ")))
                } else if !unmapped.is_empty() {
                    source_line(
                        "sec_filings",
                        "OK",
                        Some(format!(
                            "SEC 제출자 목록에 없는 종목 {} — 그 종목의 공시는 읽지 못함",
                            unmapped.join(", ")
                        )),
                    )
                } else {
                    source_line("sec_filings", "OK", None)
                }
            }
        },
    };
    (rows, line)
}

// ── news tone (④) ─────────────────────────────────────────────────────────────

/// One move of a symbol's news verdict ([`tone_moves`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ToneMove {
    /// The receipt of the complete read that made the verdict (UTC ns).
    at_ns: i64,
    /// The newest complete read day (market-local `Date32`); the window is the
    /// [`NEWS_RECENT_DAYS`] days before it.
    read_day: i32,
    /// The verdict before (`None` = none known earlier in the rows).
    before: Option<Tone>,
    /// The verdict at the read.
    tone: Tone,
    /// The window's headlines by tone.
    counts: ToneCounts,
}

/// The verdict moves of one symbol's news (module doc, "News tone"): at each complete read's
/// receipt up to `now`, the entries received (and published) by then make the recent window's
/// verdict (`story_inputs::{covered_days, day_tones, news_tone}` — the analysis' own rule); a
/// verdict that differs from the one before is a move, kept when it is at or after `since` (a
/// first known verdict only when it is not 중립). `day_of` = an instant's market-local `Date32`.
fn tone_moves(
    entries: &[(i64, Option<i64>, NewsEntry)],
    day_of: impl Fn(i64) -> Option<i32>,
    since: i64,
    now: i64,
) -> Vec<ToneMove> {
    use stock_analysis::screen_sources::TickerNews;
    use stock_analysis::story_inputs::{covered_days, day_tones, news_tone};
    let cutoffs: BTreeSet<i64> = entries
        .iter()
        .filter(|(at, _, e)| *at <= now && matches!(e, NewsEntry::Read { .. }))
        .map(|(at, _, _)| *at)
        .collect();
    let mut out = Vec::new();
    let mut before: Option<Tone> = None;
    for cutoff in cutoffs {
        let Some(as_of) = day_of(cutoff) else {
            continue;
        };
        let mut book = TickerNews::default();
        for (at, published, entry) in entries {
            if *at <= cutoff && published.is_none_or(|p| p <= cutoff) {
                book.push(*entry);
            }
        }
        let covered = covered_days(&book.reads, as_of);
        let days: BTreeMap<i32, Option<ToneCounts>> = day_tones(&book.toned(), &covered)
            .into_iter()
            .map(|(day, counts)| (day, Some(counts)))
            .collect();
        let newest = book
            .reads
            .iter()
            .map(|(day, _)| *day)
            .filter(|d| *d <= as_of)
            .max();
        let reading = news_tone(&days, newest, as_of);
        // An unread window (a gap, a stale read) is no verdict — the one before stands.
        let (Ok(counts), Some(read_day)) = (reading.recent, reading.as_of) else {
            continue;
        };
        let tone = counts.tone();
        if before == Some(tone) {
            continue;
        }
        if cutoff >= since && (before.is_some() || tone != Tone::Neutral) {
            out.push(ToneMove {
                at_ns: cutoff,
                read_day,
                before,
                tone,
                counts,
            });
        }
        before = Some(tone);
    }
    out
}

/// What the owner reads for a verdict.
fn tone_word(tone: Tone) -> &'static str {
    match tone {
        Tone::Good => "호재",
        Tone::Bad => "악재",
        Tone::Neutral => "중립",
    }
}

/// The months a symbol's news rows from `from` through `now` sit in, oldest first — an item's
/// partition month is its UTC month of publication, a read's of its receipt (with a day's slack
/// before `from`).
fn news_months(from: i64, now: i64) -> Vec<String> {
    let months: BTreeSet<String> = (0..)
        .map(|back: i64| now - back * DAY_NS)
        .take_while(|at| *at >= from - DAY_NS)
        .map(|at| {
            chrono::DateTime::from_timestamp_nanos(at)
                .format("%Y-%m")
                .to_string()
        })
        .collect();
    months.into_iter().collect()
}

/// One `company_news` partition of `market` (its `month` and `bucket`) as the verdict reads it:
/// each ticker's entries by the screen's admission rule (`screen_sources::news_entry`, each
/// headline's tone in the market's language, no cutoff — the window is the verdict's), in the
/// partition's row order. Decoded once per committed generation ([`held_at`] on `CURRENT`) and
/// shared by every symbol of the bucket; a read that failed is kept for its generation too.
fn news_partition(
    analysis: &Path,
    market: &str,
    month: &str,
    bucket: u32,
) -> Result<Arc<NewsPartition>, String> {
    let tz = stock_analysis::time::market_tz(market).map_err(|e| e.to_string())?;
    let lang = stock_analysis::news_tone::Lang::of_market(market)
        .ok_or_else(|| format!("뉴스 판정 말 사전이 없는 시장 {market}"))?;
    let name = stock_analysis::company_news::partition(market, month, bucket);
    let dir = stock_lake::layout::partition_dir(
        analysis,
        stock_lake::analysis_schema::COMPANY_NEWS_DATASET,
        &name,
    )
    .map_err(|e| e.to_string())?;
    let generation: NewsGeneration = (
        stock_lake::layout::read_current(&dir).map_err(|e| e.to_string())?,
        stock_lake::retire::read_marker(&dir)
            .map_err(|e| e.to_string())?
            .is_some(),
    );
    held_at(
        news_cache(),
        &(
            analysis.to_path_buf(),
            market.to_string(),
            month.to_string(),
            bucket,
        ),
        generation,
        || {
            let rows =
                stock_analysis::company_news::read_partition(analysis, market, month, bucket)
                    .map_err(|e| e.to_string())?;
            // KR: only the items about the company searched (`stock_analysis::news_relevance`,
            // the company news' rule; no listed-name dictionary here — its fallback mode).
            let names = stock_analysis::news_relevance::ListedNames::default();
            let mut relevance = (lang == stock_analysis::news_tone::Lang::Ko)
                .then(|| stock_analysis::news_relevance::Relevance::new(&names));
            let mut by_ticker: NewsPartition = HashMap::new();
            for row in &rows {
                let Some(entry) = stock_analysis::screen_sources::news_entry(
                    row,
                    tz,
                    lang,
                    i64::MAX,
                    relevance.as_mut(),
                ) else {
                    continue;
                };
                by_ticker.entry(row.ticker.clone()).or_default().push((
                    row.available_at_ns,
                    row.published_at_ns,
                    entry,
                ));
            }
            Ok((generation, by_ticker))
        },
    )
}

/// The partitions one computation has looked at, by month and bucket: each `CURRENT` is probed
/// once per computation, not once per symbol of its bucket.
type NewsSeen = HashMap<(String, u32), Result<Arc<NewsPartition>, String>>;

/// One symbol's news entries of `months` (`company_news.v1`, its bucket of each month —
/// [`news_partition`], through the computation's `seen`), oldest month first.
fn news_of(
    analysis: &Path,
    market: &str,
    symbol: &str,
    months: &[String],
    seen: &mut NewsSeen,
) -> Result<NewsEntries, String> {
    let bucket = stock_analysis::statements::bucket_of(symbol);
    let mut entries = NewsEntries::new();
    for month in months {
        let partition = seen
            .entry((month.clone(), bucket))
            .or_insert_with(|| news_partition(analysis, market, month, bucket))
            .clone()?;
        if let Some(found) = partition.get(symbol) {
            entries.extend_from_slice(found);
        }
    }
    Ok(entries)
}

/// ② news verdict moves of `held` and ④ of `watched` not held (module doc, "News tone"), and the
/// `company_news` source line.
fn news_rows(
    root: &Path,
    market: &str,
    held: &BTreeSet<String>,
    watched: &BTreeSet<String>,
    since: i64,
    now: i64,
) -> (Vec<Row>, Value) {
    // A held symbol is ② only.
    let symbols: Vec<(&String, bool)> = held
        .iter()
        .map(|s| (s, true))
        .chain(
            watched
                .iter()
                .filter(|s| !held.contains(*s))
                .map(|s| (s, false)),
        )
        .collect();
    let mut rows = Vec::new();
    if symbols.is_empty() {
        return (
            rows,
            source_line(
                "company_news",
                "NOT_APPLICABLE",
                Some("보유 · 후보 · 요청 · 관심 종목이 없음 — 읽을 뉴스 없음".into()),
            ),
        );
    }
    let Ok(tz) = stock_analysis::time::market_tz(market) else {
        return (
            rows,
            source_line(
                "company_news",
                "NOT_APPLICABLE",
                Some(format!("뉴스 판정이 없는 시장 {market}")),
            ),
        );
    };
    let analysis = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    // Back far enough for the verdict at `since`: the recent days, a read's reach before them,
    // a day's slack each side.
    let from = since - i64::from(NEWS_RECENT_DAYS + NEWS_MAX_GAP_DAYS + 2) * DAY_NS;
    let day_of =
        |ns: i64| stock_analysis::time::session_date(tz, ns).map(stock_analysis::time::date32);
    // The partitions of months the window has left are let go (each month's buckets are kept
    // while a window reads them).
    let months = news_months(from, now);
    news_cache()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|(lake, held_market, month, _), _| {
            *lake != analysis || held_market != market || months.contains(month)
        });
    let mut seen = NewsSeen::new();
    let mut broken: Vec<String> = Vec::new();
    let mut unread: Vec<&str> = Vec::new();
    for (symbol, is_held) in &symbols {
        let entries = match news_of(&analysis, market, symbol, &months, &mut seen) {
            Err(why) => {
                broken.push(format!("{symbol}: {why}"));
                continue;
            }
            Ok(entries) => entries,
        };
        if !entries
            .iter()
            .any(|(at, _, e)| *at >= from && *at <= now && matches!(e, NewsEntry::Read { .. }))
        {
            unread.push(symbol.as_str());
            continue;
        }
        for m in tone_moves(&entries, day_of, since, now) {
            let window_from = stock_analysis::time::date_label(m.read_day - NEWS_RECENT_DAYS);
            let window_to = stock_analysis::time::date_label(m.read_day - 1);
            let counts = format!(
                "최근 {NEWS_RECENT_DAYS}일 호재 {} · 악재 {} · 중립 {}",
                m.counts.good, m.counts.bad, m.counts.neutral
            );
            let state = format!(
                "{}@{}",
                m.tone.code(),
                stock_analysis::time::date_label(m.read_day)
            );
            let verdict = match m.before {
                Some(before) => format!(
                    "뉴스 {} → {} — {counts}",
                    tone_word(before),
                    tone_word(m.tone)
                ),
                None => format!("뉴스 {} — {counts}", tone_word(m.tone)),
            };
            rows.push(Row {
                kind: if *is_held {
                    Kind::HeldNewsTone
                } else {
                    Kind::NewsTone
                },
                state: state.clone(),
                instrument_id: None,
                symbol: Some((*symbol).clone()),
                account_id: None,
                at_ns: m.at_ns,
                at_basis: AT_NEWS_READ,
                observed_ns: Some(m.at_ns),
                text: if *is_held {
                    format!("{verdict} · 참고 정보(러너 판단 · 주문과 무관)")
                } else {
                    verdict
                },
                cause: None,
                source: "lake company_news",
                source_id: format!("{symbol}:{state}"),
                link: Link::Symbol,
                strategy: None,
                tone: None,
                detail: Some(format!(
                    "{window_from} ~ {window_to} 기사 제목을 정해 둔 말 사전으로 읽은 수(호재가 악재보다 많으면 호재) · 그다음 날 뉴스 수집 기준"
                )),
            });
        }
    }
    let line = if !broken.is_empty() {
        source_line(
            "company_news",
            "UNREADABLE",
            Some(format!(
                "뉴스 수집분을 읽지 못함 — 그 종목의 뉴스 알림 빠짐 · {}",
                broken.join("; ")
            )),
        )
    } else if unread.len() == symbols.len() {
        source_line(
            "company_news",
            "MISSING",
            Some("최근 뉴스 수집이 없음 — 뉴스 알림 없음(없는 뉴스가 아님)".into()),
        )
    } else if !unread.is_empty() {
        let shown: Vec<&str> = unread.iter().take(5).copied().collect();
        source_line(
            "company_news",
            "OK",
            Some(format!(
                "최근 뉴스 수집이 없는 종목 {}개({}{}) — 그 종목의 뉴스 판정 없음",
                unread.len(),
                shown.join(", "),
                if unread.len() > shown.len() {
                    " …"
                } else {
                    ""
                }
            )),
        )
    } else {
        source_line("company_news", "OK", None)
    };
    (rows, line)
}

/// One filing a rule of this feed reads ([`newest_filings`]): when it became knowable, its title
/// (KR the DART report name, US the form and its items) and its receipt / accession.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Filed {
    /// KR: the first collection that listed it; US: SEC's acceptance (or its first sighting).
    pub(crate) at_ns: i64,
    /// The words of the list row.
    pub(crate) title: String,
    /// The receipt number / accession.
    pub(crate) id: String,
}

/// The newest filing of each of `symbols` in `market` knowable from `since` through `now`, read
/// by the same lists and the same rules as ④ (KR `title_kept` without corrections, US `sec_kept`
/// or adverse — `kr_filings`, `us_ciks`, `us_bucket`, each list decoded once per committed generation): `Ok(None)` = none in the
/// window, the inner `Err` = why that symbol's filings are not read (a US ticker the filer list
/// does not map, its bucket unreadable). The outer `Err` = the list as a whole is not read (a
/// `blank::*` reason) — the lists model's `latest_news` cells (`super::lists`).
pub(crate) fn newest_filings(
    root: &Path,
    market: &str,
    symbols: &BTreeSet<String>,
    since: i64,
    now: i64,
) -> Result<BTreeMap<String, Result<Option<Filed>, String>>, Value> {
    let analysis = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let mut out: BTreeMap<String, Result<Option<Filed>, String>> =
        symbols.iter().map(|s| (s.clone(), Ok(None))).collect();
    if market == "KR" {
        match kr_filings(&analysis, since, now) {
            Err(why) => {
                return Err(blank::error(
                    format!("DART 공시 목록을 읽지 못함 — {why}"),
                    "lake dart_filings",
                    &why,
                    None,
                ));
            }
            Ok(None) => {
                return Err(blank::not_ready(
                    "DART 공시 목록이 최근 기간에 수집되지 않음 — 없는 공시가 아님",
                    None,
                    None,
                    "",
                ));
            }
            Ok(Some(list)) => {
                for f in list.iter().filter(|f| f.available_at_ns >= since) {
                    if let Some(Ok(slot)) = out.get_mut(&f.symbol)
                        && slot
                            .as_ref()
                            .is_none_or(|held| held.at_ns < f.available_at_ns)
                    {
                        *slot = Some(Filed {
                            at_ns: f.available_at_ns,
                            title: f.title.clone(),
                            id: f.receipt.clone(),
                        });
                    }
                }
            }
        }
        return Ok(out);
    }
    let ciks = match us_ciks(&analysis, now) {
        Err(why) => {
            return Err(blank::error(
                format!("SEC 제출자 목록을 읽지 못함 — {why}"),
                "lake sec_filers",
                &why,
                None,
            ));
        }
        Ok(None) => {
            return Err(blank::not_ready(
                "SEC 제출자 목록이 수집되지 않음 — 없는 공시가 아님",
                None,
                None,
                "",
            ));
        }
        Ok(Some(ciks)) => ciks,
    };
    let mut wanted: BTreeMap<u32, Vec<(i64, String)>> = BTreeMap::new();
    for symbol in symbols {
        // KIS spells a class share `BRK/B`, SEC `BRK-B` (④'s own lookup).
        match ciks
            .get(symbol)
            .or_else(|| ciks.get(&symbol.replace('/', "-")))
            .copied()
        {
            Some(cik) => wanted
                .entry(stock_analysis::sec_filings::bucket_of(cik))
                .or_default()
                .push((cik, symbol.clone())),
            None => {
                out.insert(
                    symbol.clone(),
                    Err(format!(
                        "SEC 제출자 목록에 {symbol} 없음 — 이 종목의 공시는 읽지 못함"
                    )),
                );
            }
        }
    }
    for (bucket, members) in wanted {
        match us_bucket(&analysis, bucket, since, now) {
            Err(why) => {
                for (_, symbol) in &members {
                    out.insert(
                        symbol.clone(),
                        Err(format!("SEC 공시 묶음 {bucket:02} 을 읽지 못함 — {why}")),
                    );
                }
            }
            Ok(None) => {}
            Ok(Some(list)) => {
                for f in list.iter().filter(|f| f.knowable_at_ns >= since) {
                    for (cik, symbol) in &members {
                        if f.cik == *cik
                            && let Some(Ok(slot)) = out.get_mut(symbol)
                            && slot
                                .as_ref()
                                .is_none_or(|held| held.at_ns < f.knowable_at_ns)
                        {
                            *slot = Some(Filed {
                                at_ns: f.knowable_at_ns,
                                title: f.text.clone(),
                                id: f.accession.clone(),
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

// ── earnings D-1 ─────────────────────────────────────────────────────────────

/// ② `EARNINGS_D1` from the holding-events read's earnings axis (KR `basis = pattern` rows, and —
/// OVERHAUL-1103 O-17 — every market's announced rows of `earnings_events.v1`, `estimated = false`,
/// whose date is tomorrow or today, market-local), the `sources` line, and the US gap's cause
/// (only while the US file does not read).
fn earnings_rows(
    config: &RuntimeConfig,
    names: &NameIndex,
    root: &Path,
    market: &str,
    now_us: i64,
    now_ns: i64,
) -> (Vec<Row>, Value, Option<String>) {
    let mut rows = Vec::new();
    let read = super::holding_events::holding_events(config, names, root, Some(market), now_us);
    let data = match read {
        Ok((data, _)) => data,
        Err(refused) => {
            let why = match refused {
                super::Refused::Invalid(_, m)
                | super::Refused::NotFound(m)
                | super::Refused::Unavailable(m) => m,
            };
            return (
                rows,
                source_line("earnings_calendar", "UNREADABLE", Some(why)),
                None,
            );
        }
    };
    let axis = &data["axes"]["earnings"];
    let status = axis["status"].as_str().unwrap_or("UNREADABLE").to_string();
    let reason = axis["blank_reason"].as_str().map(str::to_string);
    // OVERHAUL-1103 O-17: the US axis reads earnings_events.v1 — a gap only while it does not.
    if market == "US" && !axis["rows"].is_array() {
        return (
            rows,
            source_line("earnings_calendar", &status, reason.clone()),
            Some(reason.unwrap_or_else(|| format!("실적 일정 축 상태 {status}"))),
        );
    }
    let today =
        local_date(market, now_ns).and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok());
    let tz = market_id(market).map(market_tz);
    if let (Some(today), Some(tz), Some(list)) = (today, tz, axis["rows"].as_array()) {
        for item in list {
            let announced = item["estimated"].as_bool() == Some(false);
            // OVERHAUL-1103 O-17b: a KR 잠정실적 pattern day overlaid on the periodic row is a
            // reaction-day estimate, alerted as the periodic pattern was.
            let proxy = item["source"].as_str() == Some("KR_PRELIMINARY_PATTERN");
            if item["basis"].as_str() != Some("pattern") && !announced && !proxy {
                continue;
            }
            let (Some(symbol), Some(date)) = (
                item["symbol"].as_str(),
                item["date"]
                    .as_str()
                    .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()),
            ) else {
                continue;
            };
            let Some(eve) = date.checked_sub_days(Days::new(1)) else {
                continue;
            };
            if today != eve && today != date {
                continue;
            }
            let Some(at) = eve
                .and_hms_opt(0, 0, 0)
                .and_then(|t| tz.from_local_datetime(&t).earliest())
                .and_then(|t| t.timestamp_nanos_opt())
            else {
                continue;
            };
            rows.push(Row {
                kind: Kind::EarningsD1,
                state: date.to_string(),
                instrument_id: None,
                symbol: Some(symbol.to_string()),
                account_id: None,
                at_ns: at,
                at_basis: AT_SCHEDULE_DAY,
                observed_ns: None,
                text: if announced {
                    format!(
                        "실적 발표 {date} {} — 발표일이 정해진 일정({})",
                        item["hour_ko"].as_str().unwrap_or(""),
                        item["source"].as_str().unwrap_or("")
                    )
                } else {
                    format!("실적 발표 예정 {date} — 지난 정기공시 주기로 잡은 날")
                },
                cause: None,
                source: if announced {
                    "data/state earnings_events"
                } else {
                    "data/state kr_earnings_calendar"
                },
                source_id: format!("{symbol}@{date}"),
                link: Link::Symbol,
                strategy: None,
                tone: None,
                detail: None,
            });
        }
    }
    let line = match status.as_str() {
        "LIVE" | "EMPTY" | "OK" => source_line("earnings_calendar", "OK", reason),
        other => source_line(
            "earnings_calendar",
            other,
            Some(reason.unwrap_or_else(|| format!("실적 일정 축 상태 {other}"))),
        ),
    };
    (rows, line, None)
}

// ── ① near the stop line (`ui.sell_slot.v1`, T2.5) ─────────────────────────────

/// `a <= b` for two decimals of the read model (`fixed()` text), `None` when either does not read.
/// A stop cell's key in the near-stop memory: its kind, a person's numbered line with its number
/// (`LINE2`).
fn line_key(stop: &Value) -> String {
    let kind = stop["kind"].as_str().unwrap_or_default();
    match stop["n"].as_u64() {
        Some(n) if kind == "LINE" => format!("LINE{n}"),
        _ => kind.to_string(),
    }
}

fn at_or_below(a: &str, b: &str) -> Option<bool> {
    let parse = |text: &str| -> Option<(i128, usize)> {
        let (int, frac) = text.split_once('.').unwrap_or((text, ""));
        let digits = format!("{int}{frac}");
        Some((digits.parse::<i128>().ok()?, frac.len()))
    };
    let ((a, sa), (b, sb)) = (parse(a)?, parse(b)?);
    let scale = sa.max(sb);
    let up = |raw: i128, from: usize| {
        raw.checked_mul(10_i128.checked_pow(u32::try_from(scale - from).ok()?)?)
    };
    Some(up(a, sa)? <= up(b, sb)?)
}

/// The near-stop memory of this server process: the state of each stop line
/// (`(market, account, position, stop kind)` → near) and the transition rows it raised.
#[derive(Default)]
struct NearMemory {
    states: BTreeMap<(String, String, String, String), bool>,
    rows: Vec<(String, Row)>,
    /// The markets whose boot snapshot was read (seeded silently).
    seeded: BTreeSet<String>,
}

/// Whether a reading of a stop line raises a row (module doc, "Near the stop line"): it changed;
/// a line first seen raises only when it is near and is not the boot snapshot (`seeding`).
const fn near_raises(before: Option<bool>, near: bool, seeding: bool) -> bool {
    match before {
        Some(was) => was != near,
        None => near && !seeding,
    }
}

fn near_memory() -> &'static Mutex<NearMemory> {
    static MEMORY: OnceLock<Mutex<NearMemory>> = OnceLock::new();
    MEMORY.get_or_init(|| Mutex::new(NearMemory::default()))
}

/// ① near-stop transitions of `market` (a live state — module doc "Near the stop line"): the
/// sell-slot read model's every holding (`sell_slot::read`, the route's own function), each stop
/// line's `near_stop` against the slot's `bid` with the model's own fields and the model's rule
/// (at or under, `TpWindow::near`). The first reading of a line after this process starts seeds
/// it silently; a change raises one row; a bid that does not read changes nothing and is the
/// source line's cause.
fn near_stop_rows(
    config: &RuntimeConfig,
    market: &str,
    now_us: i64,
    now_ns: i64,
    since: i64,
) -> (Vec<Row>, Value) {
    let pairs = [("market".to_string(), market.to_string())];
    let data = match super::super::analysis::sell_slot::read(config, &pairs, now_us) {
        Ok((data, _)) => data,
        Err(refused) => {
            let why = match refused {
                super::Refused::Invalid(_, m)
                | super::Refused::NotFound(m)
                | super::Refused::Unavailable(m) => m,
            };
            let mut memory = near_memory().lock().unwrap_or_else(PoisonError::into_inner);
            memory.rows.retain(|(_, row)| row.at_ns >= since);
            let rows = memory
                .rows
                .iter()
                .filter(|(m, _)| m == market)
                .map(|(_, row)| row.clone())
                .collect();
            return (
                rows,
                source_line(
                    "sell_slots",
                    "UNREADABLE",
                    Some(format!(
                        "매도 자리(손절선 · 매수 1호가)를 읽지 못함 — 손절선 근처 상태는 그대로 둠 · {why}"
                    )),
                ),
            );
        }
    };
    let source = &data["runtime_source"];
    let mut unknown_bid: Vec<String> = Vec::new();
    let mut no_band = 0_usize;
    let mut seen: BTreeSet<(String, String, String, String)> = BTreeSet::new();
    let mut memory = near_memory().lock().unwrap_or_else(PoisonError::into_inner);
    // The boot snapshot (this market's first reading in this process) only seeds.
    let seeding = !memory.seeded.contains(market);
    for slot in data["slots"].as_array().into_iter().flatten() {
        let account = slot["account_id"].as_str().unwrap_or_default().to_string();
        let instrument = slot["instrument_id"].as_str().map(str::to_string);
        let symbol = slot["symbol"].as_str().map(str::to_string);
        let stops = slot["stops"].as_array().cloned().unwrap_or_default();
        let bid = slot["bid"]["price"].as_str();
        let Some(bid) = bid else {
            if !stops.is_empty() {
                let why = slot["bid_blank_reason"]["text"]
                    .as_str()
                    .or_else(|| slot["bid_blank_reason"].as_str())
                    .unwrap_or("매수 1호가 없음");
                unknown_bid.push(format!("{} {why}", symbol.as_deref().unwrap_or(&account)));
                // The lines stay as they were: an unknown bid is no state change.
                for stop in &stops {
                    seen.insert((
                        market.to_string(),
                        account.clone(),
                        stop["position_id"].as_str().unwrap_or_default().to_string(),
                        line_key(stop),
                    ));
                }
            }
            continue;
        };
        let observed = slot["bid"]["observed_at"].as_str().map(str::to_string);
        let observed_ns = observed
            .as_deref()
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .and_then(|at| at.timestamp_nanos_opt());
        let estimate = slot["bid"]["estimate"].as_bool().unwrap_or(true);
        for stop in &stops {
            let position = stop["position_id"].as_str().unwrap_or_default().to_string();
            // A person's stop lines are numbered (T2 lines 10-19): `LINE` with `n` — each its own state.
            let kind = line_key(stop);
            let key = (
                market.to_string(),
                account.clone(),
                position.clone(),
                kind.clone(),
            );
            seen.insert(key.clone());
            let (Some(line), Some(price)) = (stop["near_stop"].as_str(), stop["price"].as_str())
            else {
                no_band += 1;
                continue;
            };
            // The model's own comparison (`near`, 정민님 10-19 변경 2 — the sell-slot cell), else the
            // same rule here for a model without the cell.
            let Some(near) = stop["near"].as_bool().or_else(|| at_or_below(bid, line)) else {
                unknown_bid.push(format!(
                    "{} 매수 1호가 {bid} 와 근처선 {line} 을 견주지 못함",
                    symbol.as_deref().unwrap_or(&account)
                ));
                continue;
            };
            let before = memory.states.insert(key, near);
            if !near_raises(before, near, seeding) {
                continue;
            }
            let at = observed_ns.unwrap_or(now_ns);
            let line_name = if kind == "TP1_HALF" {
                "TP1 절반 손절선".to_string()
            } else if let Some(n) = kind.strip_prefix("LINE") {
                format!("손절 줄{n}")
            } else {
                "손절선".to_string()
            };
            let qty = stop["qty"].as_str().unwrap_or_default();
            let age = now_ns.saturating_sub(at).div_euclid(SECOND_NS);
            let text = if near {
                format!(
                    "{line_name} 근처 — 매수 1호가 {}가 근처선 {} 이하 · {line_name} {} · {qty}주",
                    money(market, bid),
                    money(market, line),
                    money(market, price)
                )
            } else {
                format!(
                    "{line_name} 근처에서 벗어남 — 매수 1호가 {} · 근처선 {}",
                    money(market, bid),
                    money(market, line)
                )
            };
            let row = Row {
                kind: if near {
                    Kind::NearStop
                } else {
                    Kind::NearStopCleared
                },
                state: format!("{position}#{kind}@{at}"),
                instrument_id: instrument.clone(),
                symbol: symbol.clone(),
                account_id: Some(account.clone()),
                at_ns: at,
                at_basis: if observed_ns.is_some() {
                    AT_BID_OBSERVED
                } else {
                    AT_FEED_READ
                },
                observed_ns: Some(now_ns),
                text,
                cause: None,
                source: "ui.sell_slot.v1",
                source_id: format!("{position}#{kind}"),
                link: Link::Position(position.clone()),
                strategy: None,
                tone: None,
                detail: Some(format!(
                    "매수 1호가 {}{}",
                    match (&observed, observed_ns) {
                        (Some(at), Some(_)) => format!("{at} · {age}초 전"),
                        (Some(at), None) =>
                            format!("시각 {at} 을 읽지 못함 — 알림 시각은 알림 센터가 읽은 때"),
                        (None, _) => {
                            "시각 없음 — 알림 시각은 알림 센터가 읽은 때".to_string()
                        }
                    },
                    if estimate {
                        " · 추정(러너는 자기 호가 · 자기 시각으로 다시 견줌)"
                    } else {
                        ""
                    }
                )),
            };
            memory.rows.push((market.to_string(), row));
        }
    }
    // A line no slot states any more (the lot closed) is forgotten: seen again, it is a new line.
    memory
        .states
        .retain(|key, _| key.0 != market || seen.contains(key));
    memory.seeded.insert(market.to_string());
    memory.rows.retain(|(_, row)| row.at_ns >= since);
    let rows: Vec<Row> = memory
        .rows
        .iter()
        .filter(|(m, _)| m == market)
        .map(|(_, row)| row.clone())
        .collect();
    drop(memory);
    let runtime_why = source["blank_reason"].as_str();
    let line = match (source["status"].as_str(), runtime_why) {
        (Some("READY"), _) if unknown_bid.is_empty() && no_band == 0 => {
            source_line("sell_slots", "OK", None)
        }
        (Some("READY"), _) => {
            let mut parts = Vec::new();
            if !unknown_bid.is_empty() {
                parts.push(format!(
                    "매수 1호가를 모르는 보유 {}건 — 그 손절선 근처 상태는 그대로 둠({})",
                    unknown_bid.len(),
                    unknown_bid.join("; ")
                ));
            }
            if no_band > 0 {
                parts.push(format!(
                    "진입 때 일봉 ATR 이 없는 손절선 {no_band}개 — 근처 구간이 없어 알림 없음"
                ));
            }
            source_line("sell_slots", "PARTIAL", Some(parts.join(" · ")))
        }
        (Some(status), why) => source_line(
            "sell_slots",
            if status == "NOT_CONFIGURED" {
                "NOT_CONFIGURED"
            } else {
                "UNREADABLE"
            },
            Some(format!(
                "매도 자리를 읽지 못함 — 손절선 근처 상태는 그대로 둠 · {}",
                why.unwrap_or(status)
            )),
        ),
        (None, _) => source_line(
            "sell_slots",
            "UNREADABLE",
            Some(
                "매도 자리 모델에 runtime_source 상태가 없음 — 손절선 근처 상태는 그대로 둠"
                    .to_string(),
            ),
        ),
    };
    (rows, line)
}

// ── assembly ────────────────────────────────────────────────────────────────

/// What the feed does not carry yet, and who owes it.
fn gaps(market: &str, us_earnings: Option<String>) -> Vec<Value> {
    // `reason` is what the owner reads on screen (plain words: what is missing, what turns it
    // on); `owed_by` is the development reference — the track and the rule — shown only as
    // evidence in the tooltip with the code.
    let gap = |field: &str, code: &str, reason: &str, owed_by: &str| json!({"field": field, "code": code, "reason": reason, "owed_by": owed_by});
    let mut out = vec![gap(
        "PRICE_LEVEL",
        "PRICE_LEVEL_C10",
        "가격 레벨 알림 — 관심 종목의 가격 레벨을 정하는 기준이 아직 없음",
        "T3.7 — 관심 종목의 레벨 계약, 완료봉 확인(관심 목록 C10 은 있음)",
    )];
    if market == "US"
        && let Some(why) = us_earnings
    {
        out.push(gap(
            "EARNINGS_D1",
            "US_EARNINGS_SOURCE",
            "미장 실적일 알림 — 미장 실적 일정 파일(earnings_events)을 아직 읽지 못함",
            &format!("보유 일정 실적 축: {why}"),
        ));
    }
    out
}

/// Each tier's newest [`TIER_ROW_CAP`] rows of `rows` and ③'s arms `arms`, one row per transition
/// key (the earliest; the first read of a key on a tie), newest first (by instant, then the
/// state, the kind and the subject), and how many rows each tier left out. `arms` = the arms when
/// they are not in `rows` ([`newest_arms`]: the newest of them as rows, and how many there are —
/// each its own key, none another source's).
fn capped(rows: Vec<Row>, arms: Option<(Vec<Row>, usize)>) -> (Vec<Row>, BTreeMap<Tier, usize>) {
    let mut first: HashMap<(Kind, &str, &str), usize> = HashMap::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let key = (row.kind, row.subject(), row.state.as_str());
        match first.get(&key) {
            Some(&held) if rows[held].at_ns <= row.at_ns => {}
            _ => {
                first.insert(key, index);
            }
        }
    }
    let mut keep = vec![false; rows.len()];
    for index in first.into_values() {
        keep[index] = true;
    }
    let mut by_tier: BTreeMap<Tier, (usize, Vec<Row>)> = BTreeMap::new();
    for (row, kept) in rows.into_iter().zip(keep) {
        if kept {
            let tier = by_tier.entry(row.kind.tier()).or_default();
            tier.0 += 1;
            tier.1.push(row);
        }
    }
    if let Some((rows, count)) = arms
        && count > 0
    {
        let tier = by_tier.entry(Tier::Candidate).or_default();
        tier.0 += count;
        tier.1.extend(rows);
    }
    let mut kept = Vec::new();
    let mut cut = BTreeMap::new();
    for (tier, (count, mut list)) in by_tier {
        if list.len() > TIER_ROW_CAP {
            list.select_nth_unstable_by(TIER_ROW_CAP - 1, newest_first);
            list.truncate(TIER_ROW_CAP);
        }
        list.sort_by(newest_first);
        if count > TIER_ROW_CAP {
            cut.insert(tier, count - TIER_ROW_CAP);
        }
        kept.extend(list);
    }
    (kept, cut)
}

/// A tier's order: the newest first, then by state, kind and subject — one row per key, so no
/// two rows tie.
fn newest_first(a: &Row, b: &Row) -> std::cmp::Ordering {
    b.at_ns
        .cmp(&a.at_ns)
        .then_with(|| a.state.cmp(&b.state))
        .then_with(|| a.kind.cmp(&b.kind))
        .then_with(|| a.subject().cmp(b.subject()))
}

/// The ×N fold (module doc): groups of row indices, each oldest first, the groups by tier then
/// the newest last row first.
fn fold(rows: &[Row]) -> Vec<Vec<usize>> {
    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_by(|&a, &b| {
        let (x, y) = (&rows[a], &rows[b]);
        (x.kind, x.subject(), x.at_ns, &x.state).cmp(&(y.kind, y.subject(), y.at_ns, &y.state))
    });
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for index in order {
        let row = &rows[index];
        let joins = groups.last().is_some_and(|group| {
            let first = &rows[group[0]];
            first.kind == row.kind
                && first.subject() == row.subject()
                && row.at_ns.saturating_sub(first.at_ns) < FOLD_WINDOW_NS
        });
        match groups.last_mut() {
            Some(group) if joins => group.push(index),
            _ => groups.push(vec![index]),
        }
    }
    groups.sort_by(|a, b| {
        let (x, y) = (&rows[a[0]], &rows[b[0]]);
        let (lx, ly) = (
            &rows[*a.last().unwrap_or(&a[0])],
            &rows[*b.last().unwrap_or(&b[0])],
        );
        x.kind
            .tier()
            .cmp(&y.kind.tier())
            .then_with(|| ly.at_ns.cmp(&lx.at_ns))
            .then_with(|| (x.kind, x.subject()).cmp(&(y.kind, y.subject())))
    });
    groups
}

/// Why an `observed_at` is blank: the source keeps no separate record instant.
fn observed_blank(source: &str) -> Value {
    blank::not_applicable(match source {
        "execution.sqlite orders" => "집행기가 제출 시각을 기록한 행 — 따로 저장된 관측 시각 없음",
        EXIT_REJECTED_SOURCE => "집행기가 거부를 기록한 사건 — 따로 저장된 관측 시각 없음",
        "runtime.sqlite candidate_record" => {
            "러너가 결정한 그 틱에 기록한 사실 — 따로 저장된 관측 시각 없음"
        }
        "runtime.sqlite execution_lot_actions" => {
            "적용 시각이 곧 기록 시각 — 따로 저장된 관측 시각 없음"
        }
        ALERT_EVENT_SOURCE => "러너가 그 틱의 커밋에 쓴 순간 — 따로 저장된 관측 시각 없음",
        _ => "일정 파일에서 계산한 날 — 관측 시각 없음",
    })
}

fn row_json(row: &Row, market: &str, names: &NameIndex) -> Value {
    let (name, name_reason) = named(names, Some(market), row.symbol.as_deref());
    let mut link = match &row.link {
        Link::Position(id) => json!({"drawer": "runtimePosition", "id": id}),
        Link::Candidate(id) => json!({"drawer": "runtimeCandidate", "id": id}),
        Link::Symbol => json!({"drawer": "symbol", "id": row.symbol}),
    };
    blank::reason_nulls(&mut link, |_| {
        blank::unjudgeable(
            "배포 설정 종목 지도에 이 종목의 시장 기호 없음 — 종목 서랍을 열 수 없음",
            "shadow_config instruments",
            "기호 없음",
        )
    });
    let mut out = json!({
        "key": format!("{}:{market}:{}:{}", row.kind.code(), row.subject(), row.state),
        "tier": row.kind.tier().rank(),
        "tier_code": row.kind.tier().code(),
        "kind": row.kind.code(),
        "state": row.state,
        "market": market,
        "instrument_id": row.instrument_id,
        "symbol": row.symbol,
        "name": name,
        "account_id": row.account_id,
        "at": at_ns(row.at_ns),
        "at_basis": row.at_basis,
        "observed_at": row.observed_ns.and_then(at_ns),
        "text": row.text,
        "cause": row.cause,
        "strategy": row.strategy,
        "detail": row.detail,
        "source": {"kind": row.source, "id": row.source_id},
        "link": link,
    });
    if let (Some(reason), Value::Object(map)) = (name_reason, &mut out) {
        map.insert("name_blank_reason".into(), Value::String(reason));
    }
    if let (Some(tone), Value::Object(map)) = (row.tone, &mut out) {
        map.insert("tone".into(), Value::String(tone.to_string()));
    }
    let source = row.source;
    let observed = row.observed_ns;
    blank::reason_nulls(&mut out, |key| match key {
        "instrument_id" => {
            blank::not_applicable("종목 기호로 읽은 행(공시 목록 · 실적 일정) — 러너 종목 id 없음")
        }
        "symbol" => blank::unjudgeable(
            "배포 설정 종목 지도에 이 종목의 시장 기호 없음",
            "shadow_config instruments",
            "기호 없음",
        ),
        "name" => blank::unjudgeable("종목 기호가 없어 이름을 찾지 못함", "symbol", "없음"),
        "account_id" => blank::not_applicable("계좌 행이 아님 — 후보 · 공시 · 일정"),
        "observed_at" if observed.is_some() => blank::unjudgeable(
            "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            source,
            "범위 밖",
        ),
        "observed_at" => observed_blank(source),
        "at" => blank::unjudgeable(
            "사건 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            source,
            "범위 밖",
        ),
        "cause" => blank::not_applicable("러너 관리 원인 코드가 없는 사건"),
        "strategy" => blank::not_applicable("후보 줄이 아님 — 전략 이름은 후보 알림에만"),
        "detail" => blank::not_applicable("러너가 따로 남긴 말이 없는 사건"),
        _ => blank::not_applicable("이 알림 종류에 없는 칸"),
    });
    out
}

/// `ui.alert_feed.v1` of `market` at `now_us` (module doc).
pub fn read(store: &Store, market: Option<&str>, now_us: i64) -> Answer {
    let names = store.names();
    feed(
        store.runtime_config(),
        &names,
        store.instrument().root(),
        market,
        now_us,
    )
}

/// The feed of `market` as the alert centre last served it, for another reader (`ui.lists.v1`'s
/// newest alert per symbol): the kept `ui.alert_feed.v1` answer of `?market=` alone
/// ([`crate::surface_http::read_cache`] — current to its runner markers, at most its `max_age`
/// old), else built now. Its data only (the reader states its own sources).
pub fn feed_as_served(store: &Store, market: &str, now_us: i64) -> Answer {
    let key = (ALERT_FEED, vec![("market".to_string(), market.to_string())]);
    if let Some(kept) = store.runtime_answers().peek(&key)
        && let Ok(published) = kept.as_ref()
        && let Ok(mut envelope) = serde_json::from_slice::<Value>(&published.body)
        && envelope["data"].is_object()
    {
        return Ok((envelope["data"].take(), Vec::new()));
    }
    read(store, Some(market), now_us)
}

/// [`read`] over the deployments `config`, the name index and the repository `root` the
/// collectors write under (`data/state`, `data/lake/analysis`, the request queues).
pub fn feed(
    config: &RuntimeConfig,
    names: &NameIndex,
    root: &Path,
    market: Option<&str>,
    now_us: i64,
) -> Answer {
    let market = check_market(market)?;
    // Where a slow computation's time went (`blocking::Parts`: observation only).
    let mut parts =
        crate::surface_http::blocking::Parts::new("alert_feed.read", market.to_string());
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let since = now_ns.saturating_sub(WINDOW_NS);
    let mut rows: Vec<Row> = Vec::new();
    let mut sources: Vec<Value> = Vec::new();
    let mut files: Vec<SourceFile> = Vec::new();
    let mut defects: Vec<read::Defect> = Vec::new();
    let mut held: BTreeSet<String> = BTreeSet::new();
    let mut candidates: BTreeSet<String> = BTreeSet::new();
    let mut blank_reason: Option<String> = None;
    let mut census: Option<day_records::AlertEvent> = None;
    let mut census_read = false;
    // ③'s arms when they are left out of `rows` ([`newest_arms`]).
    let mut arms: Option<(Vec<Row>, usize)> = None;
    if config.configured() {
        let opened = open_all(config);
        files.extend(opened.files.iter().cloned());
        // The lists' session facts, their moves read over the window (module doc, "List moves").
        let (day, calendar_why) = super::lists::day_of(config, market, now_ns);
        let day = day.moving_from(since);
        if !opened.instruments.configured() {
            sources.push(source_line(
                "shadow_config",
                "NOT_CONFIGURED",
                Some("배포 설정(--shadow-config)이 없어 러너 종목의 시장을 정할 수 없음 — 러너 사건 알림 없음".into()),
            ));
        }
        let mut arm_sets: Vec<Arc<Arms>> = Vec::new();
        for (dir, runtime, execution) in &opened.deployments {
            let Some(conn) = runtime else {
                let why = opened
                    .files
                    .iter()
                    .find(|f| {
                        f.name == "runtime_db" && f.path.starts_with(&dir.display().to_string())
                    })
                    .and_then(|f| f.blank_reason.clone());
                sources.push(source_line(
                    "runtime_records",
                    "UNREADABLE",
                    Some(format!(
                        "{} 의 {} 를 읽지 못함 — 러너 사건 알림 없음{}",
                        dir.display(),
                        read::RUNTIME_DB,
                        why.map_or(String::new(), |w| format!(" · {w}"))
                    )),
                ));
                continue;
            };
            match runner_rows(
                (dir, conn, execution.as_ref()),
                &opened.instruments,
                (market, &day, calendar_why.as_deref()),
                since,
                now_ns,
            ) {
                Ok(found) => {
                    parts.note("runner_ms", found.steps.json());
                    arm_sets.extend(found.arms);
                    census_read |= found.census_read;
                    if let Some(event) = found.census
                        && census.as_ref().is_none_or(|held| {
                            (&event.session, event.at_ns) > (&held.session, held.at_ns)
                        })
                    {
                        census = Some(event);
                    }
                    rows.extend(found.rows);
                    held.extend(found.held);
                    candidates.extend(found.candidates);
                    defects.extend(found.defects);
                    sources.extend(found.lines);
                }
                Err(error) if unreadable(&error) => sources.push(source_line(
                    "runtime_records",
                    "UNREADABLE",
                    Some(format!(
                        "{} 러너 DB 를 읽을 수 없음 — {error}",
                        dir.display()
                    )),
                )),
                Err(error) => return Err(super::sql_refused(error)),
            }
        }
        // One deployment's arms are each their own transition: only the newest are rows. Arms of
        // several deployments can name one transition twice — every arm is a row, after every
        // deployment's other rows, the first deployment's first.
        match arm_sets.as_slice() {
            [one] => arms = Some(newest_arms(one, &opened.instruments, (market, &day))),
            sets => {
                for set in sets {
                    rows.extend(set.iter().map(|((at, _), arm)| {
                        armed_row(*at, arm, &opened.instruments, (market, &day))
                    }));
                }
            }
        }
        sources.push(junk_health_line(census.as_ref(), census_read));
    } else {
        let why =
            "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string();
        sources.push(source_line(
            "runtime_records",
            "NOT_CONFIGURED",
            Some(why.clone()),
        ));
        blank_reason = Some(why);
    }
    parts.mark("runner_rows");

    let (earnings, line, us_earnings) = earnings_rows(config, names, root, market, now_us, now_ns);
    rows.extend(earnings);
    sources.push(line);
    parts.mark("earnings");

    let mut watched: BTreeSet<String> = candidates.difference(&held).cloned().collect();
    let since_us =
        now_us.saturating_sub(super::super::analysis_request::WINDOW_HOURS * 3_600_000_000);
    let mut asked_broken: Vec<String> = Vec::new();
    for queue in [
        super::super::analysis_request::DB_FILE,
        crate::report::queue::DB_FILE,
    ] {
        match super::super::interest::requested(&root.join(queue), market, since_us) {
            Ok(symbols) => watched.extend(symbols.into_iter().filter(|s| !held.contains(s))),
            Err(why) => asked_broken.push(why),
        }
    }
    sources.push(if asked_broken.is_empty() {
        source_line("interest_requests", "OK", None)
    } else {
        source_line(
            "interest_requests",
            "UNREADABLE",
            Some(format!(
                "분석·리포트 요청 대기열을 읽지 못함 — 요청한 종목의 공시 알림 빠짐 · {}",
                asked_broken.join("; ")
            )),
        )
    });
    // C10: the owner's interest list — its symbols of this market, not held, are ④ symbols. A
    // ledger that does not read adds none and says so; a row that does not read is a defect (the
    // list keeps what its readable rows say).
    match super::super::interest_list::read(root) {
        super::super::interest_list::Ledger::Missing => {
            sources.push(source_line("interest_list", "OK", None));
        }
        super::super::interest_list::Ledger::Read {
            active,
            defects: skipped,
        } => {
            watched.extend(
                active
                    .into_iter()
                    .filter(|e| e.market == market && !held.contains(&e.symbol))
                    .map(|e| e.symbol),
            );
            sources.push(source_line("interest_list", "OK", None));
            for d in skipped {
                defects.push(read::Defect {
                    table: "interest_rows",
                    key: d.seq.to_string(),
                    reason: format!("{} — 관심 목록은 읽은 줄로 정함", d.reason),
                });
            }
        }
        super::super::interest_list::Ledger::Unreadable(why) => sources.push(source_line(
            "interest_list",
            "UNREADABLE",
            Some(format!(
                "관심 목록 기록을 읽지 못함 — 관심 종목의 공시 알림 빠짐 · {why}"
            )),
        )),
    }
    parts.mark("interest");
    parts.note("held", json!(held.len()));
    parts.note("watched", json!(watched.len()));
    let (near, line) = near_stop_rows(config, market, now_us, now_ns, since);
    rows.extend(near);
    sources.push(line);
    parts.mark("near_stop");
    let (filings, line) = filing_rows(root, market, &held, &watched, since, now_ns);
    rows.extend(filings);
    sources.push(line);
    parts.mark("filings");
    let (news, line) = news_rows(root, market, &held, &watched, since, now_ns);
    rows.extend(news);
    sources.push(line);
    parts.mark("news");

    // C11: the desk's own mute ledger. Unreadable or a row that does not read mutes nothing more
    // (`alert_mute::fold`) — every group is still served, a muted one marked and counted.
    let mutes = super::super::alert_mute::read(root);
    let muted_keys = mutes.keys();
    match &mutes {
        super::super::alert_mute::Ledger::Missing => {
            sources.push(source_line("alert_mutes", "OK", None));
        }
        super::super::alert_mute::Ledger::Read {
            defects: skipped, ..
        } => {
            sources.push(source_line("alert_mutes", "OK", None));
            for d in skipped {
                defects.push(read::Defect {
                    table: "alert_mutes",
                    key: d.seq.to_string(),
                    reason: format!("{} — 이 종목 · 단계는 끄지 않은 것으로 봄", d.reason),
                });
            }
        }
        super::super::alert_mute::Ledger::Unreadable(why) => sources.push(source_line(
            "alert_mutes",
            "UNREADABLE",
            Some(format!(
                "알림 끄기 기록을 읽지 못함 — 꺼 둔 알림도 모두 보임 · {why}"
            )),
        )),
    }
    parts.mark("mutes");
    let (rows, cut) = capped(rows, arms);
    let groups = fold(&rows);
    let muted = |group: &[usize]| {
        let first = &rows[group[0]];
        let tier = i64::from(first.kind.tier().rank());
        matches!(first.kind.tier(), Tier::Candidate | Tier::Interest)
            && first.symbol.as_ref().is_some_and(|symbol| {
                muted_keys.contains(&(market.to_string(), symbol.clone(), tier))
            })
    };
    let mut counts = Map::new();
    for tier in Tier::ALL {
        let in_tier: Vec<&Vec<usize>> = groups
            .iter()
            .filter(|g| rows[g[0]].kind.tier() == tier)
            .collect();
        counts.insert(
            tier.code().into(),
            json!({
                "rank": tier.rank(),
                "groups": in_tier.len(),
                "rows": in_tier.iter().map(|g| g.len()).sum::<usize>(),
                "cut": cut.get(&tier).copied().unwrap_or(0),
                "muted": in_tier.iter().filter(|g| muted(g)).count(),
            }),
        );
    }
    let groups_json: Vec<Value> = groups
        .iter()
        .map(|group| {
            let first = &rows[group[0]];
            let last = &rows[*group.last().unwrap_or(&group[0])];
            let members: Vec<Value> = group
                .iter()
                .rev()
                .map(|&i| row_json(&rows[i], market, names))
                .collect();
            let mut out = json!({
                // One (kind, symbol) can hold several groups (outside the fold window): the key
                // names the group's first transition.
                "key": format!(
                    "{}:{market}:{}@{}",
                    first.kind.code(),
                    first.subject(),
                    first.state
                ),
                "tier": first.kind.tier().rank(),
                "tier_code": first.kind.tier().code(),
                "kind": first.kind.code(),
                "market": market,
                "symbol": first.symbol,
                "count": group.len(),
                "first_at": at_ns(first.at_ns),
                "last_at": at_ns(last.at_ns),
                "muted": muted(group),
                "members": members,
            });
            blank::reason_nulls(&mut out, |key| match key {
                "symbol" => blank::not_applicable("종목 기호 없는 행 — 러너 종목 id 로 묶음"),
                _ => blank::unjudgeable(
                    "사건 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                    "rows",
                    "범위 밖",
                ),
            });
            out
        })
        .collect();
    let newest = rows.iter().map(|r| r.at_ns).max();
    let mut data = json!({
        "market": market,
        "window_days": WINDOW_NS / DAY_NS,
        "fold_window_sec": FOLD_WINDOW_NS / SECOND_NS,
        "tier_row_cap": TIER_ROW_CAP,
        "counts": Value::Object(counts),
        "newest_at": newest.and_then(at_ns),
        "groups": groups_json,
        "sources": sources,
        "gaps": gaps(market, us_earnings),
        "row_defects": super::portfolio::defects_json(&defects),
        "blank_reason": blank_reason,
    });
    blank::reason_nulls(&mut data, |key| match key {
        "newest_at" => blank::not_applicable(format!(
            "최근 {}일 안에 이 시장의 알림 사건 없음(읽은 원천은 sources)",
            WINDOW_NS / DAY_NS
        )),
        _ => blank::not_applicable("값 없음"),
    });
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A SEC bucket keeps only the rule-read filings from the day before the window: an 8-K of a
    /// month ago is never kept, one of three hours ago is kept and answered.
    #[test]
    fn a_sec_bucket_keeps_the_filings_from_the_day_before_the_window() {
        use stock_analysis::sec_filings::{FilingRow, bucket_of, commit};
        let lake = std::env::temp_dir().join(format!("alert-sec-floor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lake);
        std::fs::create_dir_all(&lake).unwrap();
        let now = 1_793_000_000_000_000_000_i64;
        let cik = 789_019;
        let filing = |accession: &str, accepted: i64| FilingRow {
            cik,
            accession: accession.into(),
            form: "8-K".into(),
            filing_date: i32::try_from(accepted.div_euclid(DAY_NS)).unwrap(),
            report_date: None,
            accepted_at_ns: Some(accepted),
            primary_document: None,
            primary_doc_description: None,
            items: Some("3.02".into()),
            size: None,
            is_xbrl: None,
            is_inline_xbrl: None,
            first_seen_ns: accepted,
            last_seen_ns: accepted,
            collected_at_ns: accepted,
        };
        let bucket = bucket_of(cik);
        commit(
            &lake,
            bucket,
            vec![
                filing("0000789019-26-000001", now - 30 * DAY_NS),
                filing("0000789019-26-000002", now - 3 * 3_600 * SECOND_NS),
            ],
            Vec::new(),
            now,
        )
        .unwrap();
        let answered = us_bucket(&lake, bucket, now - WINDOW_NS, now)
            .unwrap()
            .expect("committed");
        assert_eq!(
            answered
                .iter()
                .map(|f| f.accession.as_str())
                .collect::<Vec<_>>(),
            ["0000789019-26-000002"]
        );
        let kept = us_bucket_cache()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(lake.clone(), bucket))
            .expect("kept");
        let rows = kept.1.expect("read");
        assert_eq!(rows.len(), 1, "the month-old filing is never built");
        let _ = std::fs::remove_dir_all(&lake);
    }

    /// The census counts what a lake list keeps once decoded, a failed decode apart from rows
    /// (other tests share the process's caches, so the counts are at least this test's).
    #[test]
    fn the_held_census_counts_the_decoded_rows_of_a_lake_list() {
        let lake = std::env::temp_dir().join(format!("alert-census-{}", std::process::id()));
        let filing = |accession: &str| UsFiling {
            cik: 1,
            accession: accession.to_string(),
            text: "8-K 2.02".to_string(),
            knowable_at_ns: 1,
            first_seen_ns: 1,
        };
        let kept = held_at(us_bucket_cache(), &(lake.clone(), 63), (Some(7), 0), || {
            Ok(((Some(7), 0), vec![filing("a"), filing("b"), filing("c")]))
        })
        .expect("kept");
        assert_eq!(kept.len(), 3);
        let failed = held_at(us_bucket_cache(), &(lake.clone(), 62), (Some(7), 0), || {
            Err::<((Option<u64>, i64), Vec<UsFiling>), String>("unreadable".to_string())
        });
        assert!(failed.is_err());
        let census = held_census();
        let buckets = &census["us_filings_buckets"];
        assert!(
            buckets["entries"].as_u64().is_some_and(|n| n >= 2),
            "{census}"
        );
        assert!(buckets["rows"].as_u64().is_some_and(|n| n >= 3));
        assert!(buckets["failed"].as_u64().is_some_and(|n| n >= 1));
        assert_eq!(
            buckets["shallow_bytes"].as_u64(),
            buckets["rows"]
                .as_u64()
                .map(|rows| rows * size_of::<UsFiling>() as u64)
        );
        for list in ["kr_dart_months", "us_filers", "news_partitions"] {
            assert!(census[list]["rows"].is_u64(), "{list}");
        }
        assert!(census["runner"].is_array());
        let mut cache = us_bucket_cache()
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        cache.remove(&(lake.clone(), 63));
        cache.remove(&(lake, 62));
    }

    fn row(kind: Kind, symbol: &str, state: &str, at_ns: i64) -> Row {
        Row {
            kind,
            state: state.to_string(),
            instrument_id: None,
            symbol: Some(symbol.to_string()),
            account_id: None,
            at_ns,
            at_basis: AT_FILL,
            observed_ns: None,
            text: String::new(),
            cause: None,
            source: "test",
            source_id: state.to_string(),
            link: Link::Symbol,
            strategy: None,
            tone: None,
            detail: None,
        }
    }

    #[test]
    fn ids_read_back_exactly() {
        assert_eq!(
            pm_id("pm:lot:KR:005930:S04@1.0.0:D1:DAYS:1@17:PROTECTIVE_STOP:1700"),
            Some((
                "lot:KR:005930:S04@1.0.0:D1:DAYS:1@17",
                "PROTECTIVE_STOP",
                1700
            ))
        );
        assert_eq!(
            pm_id("pm:lot-1#paper-kr:TP1_GUARD_STOP:5"),
            Some(("lot-1#paper-kr", "TP1_GUARD_STOP", 5))
        );
        assert_eq!(base_lot("lot-1#paper-kr"), "lot-1");
        assert_eq!(pm_id("entry:KR:005930@1"), None);
        assert_eq!(
            revision_digits(&json!({"revision": "3,"})).as_deref(),
            Some("3")
        );
        assert_eq!(revision_digits(&json!({"words": "legs=2"})), None);
        assert_eq!(plain(12_000_000, 6), "12");
        assert_eq!(plain(712_500, 1), "71250");
        assert_eq!(plain(7_125_050, 2), "71250.5");
    }

    #[test]
    fn the_same_symbol_and_kind_inside_the_window_is_one_line() {
        let minute = 60 * SECOND_NS;
        let rows = vec![
            row(Kind::ProtectiveSellFilled, "005930", "f1", 0),
            row(Kind::ProtectiveSellFilled, "005930", "f2", 3 * minute),
            row(Kind::ProtectiveSellFilled, "005930", "f3", 9 * minute),
            // Ten minutes after the group's first row: a new line.
            row(Kind::ProtectiveSellFilled, "005930", "f4", 10 * minute),
            row(Kind::ProtectiveSellFilled, "000660", "g1", minute),
            row(Kind::Filing, "005930", "r1", 2 * minute),
            row(Kind::CandidateArmed, "035720", "c1", 20 * minute),
        ];
        let groups = fold(&rows);
        let states: Vec<Vec<&str>> = groups
            .iter()
            .map(|g| g.iter().map(|&i| rows[i].state.as_str()).collect())
            .collect();
        // ① first, newest last row first inside a tier; ③ before ④.
        assert_eq!(
            states,
            vec![
                vec!["f4"],
                vec!["f1", "f2", "f3"],
                vec!["g1"],
                vec!["c1"],
                vec!["r1"],
            ]
        );
    }

    /// A list drop folds into the close row a search of the rows in order finds (the search the
    /// index replaced, 2026-10-29): the candidate's first close row within the fold window, none
    /// for a candidate without one or outside the window, never a row of another kind or link.
    #[test]
    fn a_drop_folds_into_the_close_row_the_search_in_order_finds() {
        let minute = 60 * SECOND_NS;
        let close_at = |n: i64| n * 7 * minute;
        let linked = |kind: Kind, candidate: &str, state: String, at_ns: i64| Row {
            link: Link::Candidate(candidate.to_string()),
            ..row(kind, "005930", &state, at_ns)
        };
        let mut rows = vec![row(Kind::ProtectiveSellFilled, "005930", "f1", 0)];
        for n in 0..600_i64 {
            let candidate = format!("c{}", n % 250);
            let at = close_at(n);
            rows.push(linked(
                Kind::CandidateDropped,
                &candidate,
                format!("{candidate}@{n}"),
                at,
            ));
            // The same candidate under another kind: never a close row.
            rows.push(linked(
                Kind::CandidateArmed,
                &candidate,
                format!("a{n}"),
                at,
            ));
            // A second close of the candidate two minutes on, later in the rows.
            if n % 3 == 0 {
                rows.push(linked(
                    Kind::CandidateDropped,
                    &candidate,
                    format!("{candidate}@{n}+2"),
                    at + 2 * minute,
                ));
            }
            // A close row linked to its symbol: never the candidate's.
            if n % 5 == 0 {
                rows.push(row(Kind::CandidateDropped, "005930", &format!("s{n}"), at));
            }
        }
        let closes = close_rows(&rows);
        let searched = |candidate: &str, at: i64| {
            rows.iter().position(|row| {
                row.kind == Kind::CandidateDropped
                    && row.link == Link::Candidate(candidate.to_string())
                    && (at - row.at_ns).abs() < FOLD_WINDOW_NS
            })
        };
        let (mut found, mut second) = (0, 0);
        for n in 0..650_i64 {
            let candidate = if n < 600 {
                format!("c{}", n % 250)
            } else {
                format!("none{n}")
            };
            for offset in [-11, -10, -9, 0, 9, 10, 11, 12] {
                let at = close_at(n % 600) + offset * minute;
                let indexed = close_row_of(&closes, &rows, &candidate, at);
                assert_eq!(indexed, searched(&candidate, at), "{candidate} at {at}");
                if let Some(index) = indexed {
                    found += 1;
                    second += usize::from(rows[index].state.ends_with("+2"));
                }
            }
        }
        // Both paths of the search are crossed: a first close, and a second one past the first's
        // window.
        assert!(found > 0 && second > 0, "found {found}, second {second}");
    }

    /// The feed's rule over all its rows: one row per transition key (the earliest — the first
    /// read on a tie), then each tier's newest [`TIER_ROW_CAP`] — stated plainly, as the feed
    /// computed it before it kept the arms apart (2026-10-30).
    fn kept_by_the_rule(rows: Vec<Row>) -> (Vec<Row>, BTreeMap<Tier, usize>) {
        let mut by_key: BTreeMap<(Kind, String, String), Row> = BTreeMap::new();
        for row in rows {
            let key = (row.kind, row.subject().to_string(), row.state.clone());
            match by_key.get(&key) {
                Some(held) if held.at_ns <= row.at_ns => {}
                _ => {
                    by_key.insert(key, row);
                }
            }
        }
        let mut by_tier: BTreeMap<Tier, Vec<Row>> = BTreeMap::new();
        for row in by_key.into_values() {
            by_tier.entry(row.kind.tier()).or_default().push(row);
        }
        let mut kept = Vec::new();
        let mut cut = BTreeMap::new();
        for (tier, mut list) in by_tier {
            list.sort_by(|a, b| b.at_ns.cmp(&a.at_ns).then_with(|| a.state.cmp(&b.state)));
            if list.len() > TIER_ROW_CAP {
                cut.insert(tier, list.len() - TIER_ROW_CAP);
                list.truncate(TIER_ROW_CAP);
            }
            kept.extend(list);
        }
        (kept, cut)
    }

    #[test]
    fn a_transition_is_kept_once_and_each_tier_is_capped() {
        let rows = vec![
            row(Kind::Filing, "005930", "r1", 5),
            row(Kind::Filing, "005930", "r1", 3),
            row(Kind::Filing, "005930", "r2", 4),
        ];
        let (kept, cut) = capped(rows, None);
        assert_eq!(kept.len(), 2);
        assert!(cut.is_empty());
        assert!(kept.iter().any(|r| r.state == "r1" && r.at_ns == 3));
        let many: Vec<Row> = (0..(TIER_ROW_CAP as i64 + 7))
            .map(|i| row(Kind::Filing, "005930", &format!("r{i}"), i))
            .collect();
        let (kept, cut) = capped(many, None);
        assert_eq!(kept.len(), TIER_ROW_CAP);
        assert_eq!(cut.get(&Tier::Interest), Some(&7));
        assert!(kept.iter().all(|r| r.at_ns >= 7));
    }

    /// The cap over rows with repeated keys, ties of instant and state across kinds and subjects,
    /// every tier past its cap — and ③'s arms kept apart (the newest of them as rows,
    /// [`newest_arms`]) — keeps exactly what the rule over all the rows keeps, in its order, and
    /// cuts as many.
    #[test]
    fn the_cap_with_the_arms_apart_keeps_what_the_rule_keeps() {
        let instruments = InstrumentMap::default();
        let (day, _) = super::super::lists::day_of(&RuntimeConfig::default(), "KR", 5_000);
        // A small generator: the same sequence on every run.
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = |bound: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % bound
        };
        let kinds = [
            Kind::ProtectiveSellFilled,
            Kind::BreakevenMove,
            Kind::CandidateDropped,
            Kind::ListDropped,
            Kind::ScenarioRevised,
            Kind::Filing,
            Kind::NewsTone,
        ];
        for round in 0..6_u64 {
            let mut rows = Vec::new();
            for _ in 0..(150 + 40 * round) {
                let kind = kinds[usize::try_from(next(7)).unwrap()];
                let symbol = format!("{:06}", next(9));
                let state = format!("s{}", next(60));
                // Instants that repeat, so states and kinds decide.
                let at = i64::try_from(next(40)).unwrap();
                rows.push(row(kind, &symbol, &state, at));
            }
            let mut arms = Arms::new();
            for rowid in 0..i64::try_from(120 + 30 * round).unwrap() {
                let at = i64::try_from(next(50)).unwrap();
                // One arm per candidate and instant (the store's key).
                let candidate = format!("KR:{:06}:W01@1:D1:DAYS:{rowid}", next(5));
                arms.insert(
                    (at, rowid),
                    Arm {
                        subject: candidate.into(),
                        symbol: Some(format!("KR:{:06}", next(5)).into()),
                        code: "W01".into(),
                    },
                );
            }
            let all: Vec<Row> = rows
                .iter()
                .cloned()
                .chain(
                    arms.iter()
                        .map(|((at, _), arm)| armed_row(*at, arm, &instruments, ("KR", &day))),
                )
                .collect();
            let expected = kept_by_the_rule(all.clone());
            let apart = capped(rows, Some(newest_arms(&arms, &instruments, ("KR", &day))));
            assert_eq!(apart, expected, "round {round}, the arms apart");
            assert_eq!(capped(all, None), expected, "round {round}, every row");
        }
    }

    /// The near-stop comparison reads the model's two decimals as they are (`fixed()` text, any
    /// scale): at or under is near; a value that does not read is no verdict.
    #[test]
    fn a_bid_at_or_under_the_near_stop_price_is_near() {
        assert_eq!(at_or_below("955", "960"), Some(true));
        assert_eq!(at_or_below("960", "960"), Some(true));
        assert_eq!(at_or_below("960.5", "960"), Some(false));
        assert_eq!(at_or_below("187.50", "187.5"), Some(true));
        assert_eq!(at_or_below("187.51", "187.5"), Some(false));
        assert_eq!(at_or_below("x", "187.5"), None);
        assert_eq!(money("KR", "71250"), "71,250원");
        assert_eq!(money("US", "187.50"), "$187.50");
    }

    /// A person's numbered stop lines (T2 lines 10-19) are each their own near-stop state; the
    /// other kinds keep their name.
    #[test]
    fn a_numbered_stop_line_is_its_own_state() {
        assert_eq!(line_key(&json!({"kind": "LINE", "n": 2})), "LINE2");
        assert_eq!(
            line_key(&json!({"kind": "STRUCTURE", "n": null})),
            "STRUCTURE"
        );
        assert_eq!(line_key(&json!({"kind": "TP1_HALF"})), "TP1_HALF");
    }

    #[test]
    fn every_kind_has_one_tier_and_a_distinct_code() {
        let codes: BTreeSet<&str> = Kind::ALL.iter().map(|k| k.code()).collect();
        assert_eq!(codes.len(), Kind::ALL.len());
        for tier in Tier::ALL {
            assert!(Kind::ALL.iter().any(|k| k.tier() == tier), "{tier:?}");
        }
    }

    /// The census read finds the rows `alert_events_of` finds — the same rows, in the same order —
    /// by the kind that leads `alert_event`'s key, never walking the window's arm instants through
    /// the market index (2026-11-03).
    #[test]
    fn the_census_is_read_by_its_kind_not_through_the_arm_instants() {
        let mut conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(stock_domain::sqlite::DAY_RECORDS_DDL)
            .unwrap();
        let tx = conn.transaction().unwrap();
        let event = |market: &str, kind: &str, subject: String, session: &str, at_ns: i64| {
            day_records::AlertEvent {
                market: market.into(),
                kind: kind.into(),
                subject,
                symbol: (kind != day_records::ALERT_CENSUS_KIND).then(|| "KR:005930".into()),
                session: session.into(),
                at_ns,
                code: "OK".into(),
                detail_json: "{\"judged\":1}".into(),
            }
        };
        for n in 0..2_000_i64 {
            let market = if n % 2 == 0 { "KR" } else { "US" };
            let armed = event(
                market,
                "CANDIDATE_ARMED",
                format!("{market}:{n:06}:W01@1.0.0:base-1:DAYS:1"),
                "2026-10-16",
                1_000 + n,
            );
            day_records::write_alert_event(&tx, &armed).unwrap();
        }
        for (day, at) in [
            ("2026-10-14", 500),
            ("2026-10-15", 1_500),
            ("2026-10-16", 2_500),
        ] {
            for market in ["KR", "US"] {
                let census = event(
                    market,
                    day_records::ALERT_CENSUS_KIND,
                    format!("{market}:{day}"),
                    day,
                    at,
                );
                day_records::write_alert_event(&tx, &census).unwrap();
            }
        }
        tx.commit().unwrap();
        for market in ["KR", "US"] {
            for since in [0, 1_000, 2_000, 3_000] {
                let read = census_events(&conn, market, since).unwrap();
                let before = day_records::alert_events_of(
                    &conn,
                    market,
                    day_records::ALERT_CENSUS_KIND,
                    since,
                )
                .unwrap();
                assert_eq!(read, before, "{market} {since}");
            }
            assert_eq!(census_events(&conn, market, 0).unwrap().len(), 3);
        }
        let plan: Vec<String> = conn
            .prepare(
                "EXPLAIN QUERY PLAN SELECT market, kind, subject, symbol, session, at_ns, code, detail_json
                   FROM alert_event WHERE +market = ?1 AND kind = ?3 AND at_ns >= ?2
                  ORDER BY at_ns, kind, subject",
            )
            .unwrap()
            .query_map(params!["KR", 0, day_records::ALERT_CENSUS_KIND], |r| {
                r.get::<_, String>(3)
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        let plan = plan.join(" | ");
        assert!(plan.contains("(kind=?)"), "{plan}");
        assert!(!plan.contains("alert_event_by_market"), "{plan}");
    }

    /// Whether a plan reads every row of `candidate_record` (a scan through no index; the open
    /// rows' partial index holds the open rows only).
    fn scans_rows(plan: &str) -> bool {
        plan.split(" | ")
            .any(|step| step == "SCAN candidate_record")
    }

    /// What a kept read lists on every poll is read off an index or the rowid — never a scan of
    /// `candidate_record` (2026-11-03: every row of it, documents in the pages, each poll of each
    /// market) and never the market's arm instants (~384,000 US): the plans SQLite makes for the
    /// runtime's own schema (no statistics, as the runner's store has none).
    #[test]
    fn a_kept_feed_read_lists_off_an_index_or_the_rowid() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(stock_domain::sqlite::RUNTIME_DDL)
            .unwrap();
        let plan = |sql: &str| -> String {
            let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
            let args = vec![1_i64; stmt.parameter_count()];
            let steps: Vec<String> = stmt
                .query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap();
            steps.join(" | ")
        };
        for (sql, wanted) in [
            (READY_ROWS.to_string(), "ix_candidate_record_open_identity"),
            (CANDIDATE_AT.to_string(), "INTEGER PRIMARY KEY (rowid=?)"),
            (RECORD_AT.to_string(), "INTEGER PRIMARY KEY (rowid=?)"),
            (
                format!("{ARM_COLUMNS} {ARMS_ABOVE}"),
                "INTEGER PRIMARY KEY (rowid>?)",
            ),
            (OTHER_ROWS.to_string(), "(kind=?)"),
        ] {
            let plan = plan(&sql);
            assert!(plan.contains(wanted), "{sql}: {plan}");
            assert!(!scans_rows(&plan), "{sql}: {plan}");
            assert!(!plan.contains("alert_event_by_market"), "{sql}: {plan}");
        }
        // The listing the kept read replaced: a scan of every row.
        let before = plan(
            "SELECT rowid, row_version FROM candidate_record \
             WHERE state = 'SCENARIO_READY' OR (state = 'CLOSED' AND ended_at_ns >= ?1)",
        );
        assert!(scans_rows(&before), "{before}");
    }

    /// The junk census: counts and causes read from the runner's row, a warning's sentence names
    /// the leading cause in words, a census that is not there is `MISSING` (or `UNREADABLE` when
    /// no runner record read) — never a calm line.
    #[test]
    fn junk_health_reads_the_census() {
        let census = |code: &str, detail: Value| day_records::AlertEvent {
            market: "KR".into(),
            kind: day_records::ALERT_CENSUS_KIND.into(),
            subject: "KR:2026-10-16".into(),
            symbol: None,
            session: "2026-10-16".into(),
            at_ns: 1_760_000_000_000_000_000,
            code: code.into(),
            detail_json: detail.to_string(),
        };
        let warn = census(
            "JUNK_RUN_STALE",
            json!({"judged": 40, "junk": 2, "pass": 5, "pass_partial": 3, "unjudged": 30,
                   "unjudged_ppm": 750_000, "causes": {"JUNK_RUN_STALE": 30}}),
        );
        let value = junk_health_value(Some(&warn)).unwrap();
        assert_eq!(value["warning"], true);
        assert_eq!(value["unjudged"], 30);
        assert_eq!(value["session"], "2026-10-16");
        assert_eq!(value["causes"][0]["count"], 30);
        let sentence = value["sentence"].as_str().unwrap();
        assert!(sentence.contains("판정 못 함 30(75.0%)"), "{sentence}");
        assert!(!sentence.contains("JUNK_"), "{sentence}");
        assert_eq!(junk_health_line(Some(&warn), true)["status"], "WARN");
        let ok = census(
            "OK",
            json!({"judged": 40, "junk": 2, "pass": 35, "pass_partial": 3, "unjudged": 0,
                   "unjudged_ppm": 0, "causes": {}}),
        );
        assert_eq!(junk_health_line(Some(&ok), true)["status"], "OK");
        assert!(
            junk_health_value(Some(&ok)).unwrap()["causes"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        assert_eq!(junk_health_line(None, true)["status"], "MISSING");
        assert_eq!(junk_health_line(None, false)["status"], "UNREADABLE");
        // G2-T3 L8: a census without its state code is neither WARN nor OK.
        let unstated = census(" ", json!({"judged": 1}));
        assert_eq!(
            junk_health_line(Some(&unstated), true)["status"],
            "UNSTATED"
        );
        let value = junk_health_value(Some(&unstated)).unwrap();
        assert_eq!(value["warning"], false);
        // A count the row does not carry is null with its reason, never 0.
        assert!(value["junk"].is_null());
        assert!(value["junk_blank_reason"].is_object());
    }

    /// FIX-1025 E10: the runner's written arm and revision are ③ rows at their instants; an arm
    /// judged in the session says it was promoted; a revision without its number is a defect,
    /// never a row; the newest census is kept apart; no row of `LIST_PROMOTED`.
    #[test]
    fn the_runners_alert_rows_are_the_feeds_arms_and_revisions() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(stock_domain::sqlite::DAY_RECORDS_DDL)
            .unwrap();
        // 2026-10-12 09:30 KST
        let at: i64 = 1_791_765_000_000_000_000;
        let event = |kind: &str, subject: &str, at_ns: i64, code: &str, detail: Value| {
            day_records::AlertEvent {
                market: "KR".into(),
                kind: kind.into(),
                subject: subject.into(),
                symbol: (kind != day_records::ALERT_CENSUS_KIND
                    && kind != day_records::ALERT_LIVE_APPROVAL_KIND)
                    .then(|| "KR:005930".into()),
                session: "2026-10-12".into(),
                at_ns,
                code: code.into(),
                detail_json: detail.to_string(),
            }
        };
        let rows = [
            event(
                "CANDIDATE_ARMED",
                "c-1",
                at,
                "S04",
                json!({"strategy": "S04@1.0.0"}),
            ),
            event(
                "SCENARIO_REVISED",
                "c-1",
                at + 1,
                "PB_V2",
                json!({"revision": "3", "words": "E 101 revision=3"}),
            ),
            event(
                "SCENARIO_REVISED",
                "c-1",
                at + 2,
                "PB_V2",
                json!({"words": "no number"}),
            ),
            event(
                day_records::ALERT_CENSUS_KIND,
                "KR:2026-10-12",
                at + 3,
                "OK",
                json!({"judged": 1}),
            ),
            event(
                day_records::ALERT_LIVE_APPROVAL_KIND,
                "KR-LIVE-1",
                at + 4,
                "ON",
                json!({"command_id": "desk-on-1", "operator_sid": "S-1-5-21-1-2-3-1001",
                       "request_sha256": "ab".repeat(32), "venue": "TOSS"}),
            ),
        ];
        for row in &rows {
            conn.execute(
                "INSERT INTO alert_event (market, kind, subject, symbol, session, at_ns, code, detail_json) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![row.market, row.kind, row.subject, row.symbol, row.session, row.at_ns, row.code, row.detail_json],
            )
            .unwrap();
        }
        let tx = conn.unchecked_transaction().unwrap();
        let instruments = InstrumentMap::default();
        let (day, _) = super::super::lists::day_of(&RuntimeConfig::default(), "KR", at + 10);
        let mut out = RunnerRead::default();
        let mut kept = Kept::default();
        alert_event_rows(&tx, &mut kept, &instruments, "KR", at - 1, &mut out);
        assert!(out.census_read);
        assert_eq!(out.census.as_ref().map(|c| c.code.as_str()), Some("OK"));
        let kinds: Vec<Kind> = out.rows.iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds,
            vec![Kind::ScenarioRevised, Kind::LiveApprovalChanged]
        );
        // The arm is kept apart; its row is the feed's when the cap keeps it.
        let arms = out.arms.as_deref().expect("the arms read");
        assert_eq!(arms.len(), 1);
        let (arms_rows, count) = newest_arms(arms, &instruments, ("KR", &day));
        assert_eq!(count, 1);
        let arm = &arms_rows[0];
        assert_eq!(arm.kind, Kind::CandidateArmed);
        // F25 LIVE-5: the ON row names its account and its provenance, tier ①.
        let live = &out.rows[1];
        assert_eq!(live.account_id.as_deref(), Some("KR-LIVE-1"));
        assert_eq!(live.symbol, None);
        assert_eq!(live.state, format!("KR-LIVE-1:ON@{}", at + 4));
        assert_eq!(live.at_basis, AT_RUNTIME_RECEIPT);
        assert_eq!(live.kind.tier(), Tier::HoldingProtection);
        assert_eq!(live.text, "실거래 자동매매 켜짐 — 계좌 KR-LIVE-1");
        assert_eq!(
            live.detail.as_deref(),
            Some("명령 desk-on-1 · 운영자 S-1-5-21-1-2-3-1001 · 요청 지문 abababababababab")
        );
        assert_eq!(arm.at_ns, at);
        assert_eq!(arm.source, ALERT_EVENT_SOURCE);
        assert_eq!(arm.strategy.as_deref(), Some("S04"));
        assert_eq!(arm.state, format!("c-1@{at}"));
        // No calendar in this config: the promotion is not claimed.
        assert!(
            arm.detail
                .as_deref()
                .unwrap()
                .contains("승급 여부는 말하지 못함")
        );
        assert_eq!(out.rows[0].state, "c-1#3");
        assert_eq!(out.rows[0].detail.as_deref(), Some("E 101 revision=3"));
        assert_eq!(out.defects.len(), 1);
        assert_eq!(out.lines.last().unwrap()["status"], "OK");
        // A store without the table: its line says so, nothing is invented.
        let bare = Connection::open_in_memory().unwrap();
        let mut out = RunnerRead::default();
        alert_event_rows(
            &bare,
            &mut Kept::default(),
            &instruments,
            "KR",
            at - 1,
            &mut out,
        );
        assert!(out.rows.is_empty() && out.arms.is_none() && !out.census_read);
        assert_eq!(out.lines[0]["status"], "UNREADABLE");
        tx.finish().unwrap();
    }

    /// G2-T3 M1: the boot snapshot only seeds; after it a stop line seen for the first time that
    /// is already near (a TP1 half's stop drawn near the price) raises `NEAR_STOP` at once; a new
    /// line that is not near says nothing; a change always raises.
    #[test]
    fn a_new_stop_line_already_near_raises_after_the_boot() {
        assert!(!near_raises(None, true, true));
        assert!(near_raises(None, true, false));
        assert!(!near_raises(None, false, false));
        assert!(near_raises(Some(false), true, true));
        assert!(near_raises(Some(true), false, false));
        assert!(!near_raises(Some(true), true, false));
        assert_eq!(Kind::Tp1HalfStopFilled.tier(), Tier::HoldingProtection);
    }

    /// News verdict moves: a first 중립 seeds silently, 중립 → 악재 at the read that tips it, the
    /// same verdict again raises nothing, a gap day leaves the verdict standing, a move before
    /// `since` only seeds, and a first known 악재 is a row.
    #[test]
    fn news_tone_moves() {
        const DAY: i64 = 86_400_000_000_000;
        // Instants on day `d` at noon; `day_of` = the instant's day.
        let at = |d: i32| i64::from(d) * DAY + DAY / 2;
        let day_of = |ns: i64| i32::try_from(ns.div_euclid(DAY)).ok();
        let read = |d: i32| (at(d), None, NewsEntry::Read { day: d, from: None });
        let item = |d: i32, tone: Tone, seen: i32| {
            (at(seen), Some(at(d)), NewsEntry::Item { day: d, tone })
        };
        let base = 20_000;
        let entries = vec![
            item(base - 2, Tone::Neutral, base),
            read(base),
            // Day base: two 악재 seen at the next read.
            item(base, Tone::Bad, base + 1),
            item(base, Tone::Bad, base + 1),
            read(base + 1),
            // Another 악재 read the next day: still 악재 — no row.
            item(base + 1, Tone::Bad, base + 2),
            read(base + 2),
        ];
        let moves = tone_moves(&entries, day_of, 0, at(base + 10));
        assert_eq!(moves.len(), 1, "{moves:?}");
        assert_eq!(moves[0].before, Some(Tone::Neutral));
        assert_eq!(moves[0].tone, Tone::Bad);
        assert_eq!(moves[0].at_ns, at(base + 1));
        assert_eq!(moves[0].read_day, base + 1);
        assert_eq!(
            moves[0].counts,
            ToneCounts {
                good: 0,
                bad: 2,
                neutral: 1
            }
        );
        // `since` after the move: the move only seeds.
        assert!(tone_moves(&entries, day_of, at(base + 2), at(base + 10)).is_empty());
        // `now` before the second read: nothing moved yet.
        assert!(tone_moves(&entries, day_of, 0, at(base) + 1).is_empty());
        // A first known verdict of 악재 is a row.
        let first_bad = vec![item(base - 1, Tone::Bad, base), read(base)];
        let moves = tone_moves(&first_bad, day_of, 0, at(base + 10));
        assert_eq!(moves.len(), 1);
        assert_eq!((moves[0].before, moves[0].tone), (None, Tone::Bad));
        // 악재 → 중립 when the bad days roll out of the window (a 호재 and a 악재 = 중립).
        let mut rolled = entries.clone();
        rolled.push(item(base + 3, Tone::Good, base + 6));
        rolled.push(item(base + 4, Tone::Bad, base + 6));
        rolled.push(read(base + 6));
        let moves = tone_moves(&rolled, day_of, 0, at(base + 10));
        assert_eq!(moves.len(), 2, "{moves:?}");
        assert_eq!(
            (moves[1].before, moves[1].tone),
            (Some(Tone::Bad), Tone::Neutral)
        );
    }

    /// The news list is decoded once per committed partition generation and shared by the
    /// bucket's symbols (2026-10-28: ~1,200 US symbols each decoded both months' bucket afresh,
    /// 31–42 s a computation): each symbol's entries are exactly the per-symbol read's
    /// (`company_news::read_instrument` through the same admission rule); two symbols of one
    /// bucket hold one decode; at the same generation nothing is read again (the generation's
    /// file moved away, the answer stands); a commit that moves `CURRENT` is read afresh; a
    /// partition retired under the terms (its `CURRENT` kept until the gc) reads as nothing.
    #[test]
    fn news_partitions_are_decoded_once_per_generation() {
        use chrono::NaiveDate;
        use stock_analysis::company_news::{self, OK};
        const HOUR: i64 = 3_600_000_000_000;
        let root = std::env::temp_dir().join(format!("alert-news-gen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let analysis = root.join(stock_analysis::ANALYSIS_LAKE);
        std::fs::create_dir_all(&analysis).unwrap();
        // Two KR tickers of one bucket.
        let codes: Vec<String> = (1..2_000).map(|n| format!("{n:06}")).collect();
        let bucket = |code: &str| stock_analysis::statements::bucket_of(code);
        let a = codes[0].clone();
        let b = codes
            .iter()
            .skip(1)
            .find(|code| bucket(code) == bucket(&a))
            .unwrap()
            .clone();
        // 2023-11-15 07:13:20 Seoul.
        let base = 1_700_000_000_000_000_000_i64;
        let item = |ticker: &str, name: &str, title: &str, url: &str, received: i64| {
            company_news::naver_item(
                ticker,
                &format!("KR:{ticker}"),
                name,
                "Tue, 14 Nov 2023 10:00:00 +0900",
                base - 21 * HOUR - 800_000_000_000,
                title,
                "",
                url,
                received,
                received,
            )
        };
        let read = |ticker: &str, name: &str, day: u32, received: i64| {
            company_news::naver_read_row(
                ticker,
                Some(&format!("KR:{ticker}")),
                Some(name),
                NaiveDate::from_ymd_opt(2023, 11, day).unwrap(),
                Some(1),
                OK,
                received,
                received,
            )
        };
        company_news::commit(
            &analysis,
            vec![
                item(
                    &a,
                    "카카오",
                    "카카오 급락…투심 위축",
                    "https://news.example/a1",
                    base - HOUR,
                ),
                read(&a, "카카오", 15, base - HOUR),
                item(
                    &b,
                    "삼성전자",
                    "삼성전자 신고가",
                    "https://news.example/b1",
                    base - HOUR,
                ),
                read(&b, "삼성전자", 15, base - HOUR),
            ],
        )
        .unwrap();
        // A window inside one month (2023-11).
        let (from, now) = (base - 5 * 24 * HOUR, base);
        // The per-symbol read the feed made before, through the same rule.
        let per_symbol = |ticker: &str| -> NewsEntries {
            let tz = stock_analysis::time::market_tz("KR").unwrap();
            let lang = stock_analysis::news_tone::Lang::of_market("KR").unwrap();
            let names = stock_analysis::news_relevance::ListedNames::default();
            let mut relevance = stock_analysis::news_relevance::Relevance::new(&names);
            company_news::read_instrument(&analysis, "KR", ticker, &news_months(from, now))
                .unwrap()
                .iter()
                .filter_map(|row| {
                    let entry = stock_analysis::screen_sources::news_entry(
                        row,
                        tz,
                        lang,
                        i64::MAX,
                        Some(&mut relevance),
                    )?;
                    Some((row.available_at_ns, row.published_at_ns, entry))
                })
                .collect()
        };
        let months = news_months(from, now);
        // One computation's view (`news_rows` keeps one per computation).
        let entries_of =
            |ticker: &str| news_of(&analysis, "KR", ticker, &months, &mut NewsSeen::new());
        let first_a = entries_of(&a).unwrap();
        assert_eq!(first_a, per_symbol(&a));
        assert_eq!(first_a.len(), 2, "{first_a:?}");
        assert_eq!(entries_of(&b).unwrap(), per_symbol(&b));
        let decodes = news_cache()
            .lock()
            .unwrap()
            .keys()
            .filter(|(lake, _, _, _)| *lake == analysis)
            .count();
        assert_eq!(
            decodes, 1,
            "one month, one bucket: one decode for both symbols"
        );

        // The generation's file moved away: the same generation answers from the decode.
        let partition = company_news::partition("KR", "2023-11", bucket(&a));
        let dir = stock_lake::layout::partition_dir(
            &analysis,
            stock_lake::analysis_schema::COMPANY_NEWS_DATASET,
            &partition,
        )
        .unwrap();
        let generation = stock_lake::layout::read_current(&dir).unwrap().unwrap();
        let gen_dir = dir.join(format!("gen-{generation}"));
        let aside = root.join("aside");
        std::fs::rename(&gen_dir, &aside).unwrap();
        assert_eq!(entries_of(&a).unwrap(), first_a);
        std::fs::rename(&aside, &gen_dir).unwrap();

        // A commit moves `CURRENT`: read afresh.
        company_news::commit(
            &analysis,
            vec![item(
                &a,
                "카카오",
                "카카오 유상증자 결정",
                "https://news.example/a2",
                base - HOUR / 2,
            )],
        )
        .unwrap();
        let moved = entries_of(&a).unwrap();
        assert_eq!(moved, per_symbol(&a));
        assert_eq!(moved.len(), 3, "{moved:?}");

        // Retired under the terms (its `CURRENT` kept until the gc): nothing, as a fresh read.
        let generation = stock_lake::layout::read_current(&dir).unwrap().unwrap();
        stock_lake::retire::retire_partition(&stock_lake::retire::RetireRequest {
            root: &analysis,
            dataset: stock_lake::analysis_schema::COMPANY_NEWS_DATASET,
            partition: &partition,
            generation,
            successors: &[],
            cause: stock_lake::retire::RetireCause::TermsExpiry,
            writer_id: company_news::PRUNE_WRITER,
            reason: "terms K1",
            now_ns: base,
        })
        .unwrap();
        let retired = entries_of(&a).unwrap();
        assert_eq!(retired, per_symbol(&a));
        assert!(retired.is_empty(), "{retired:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// FIX-1029: execd's refusals of one exit are one row per trading day — the lot's other exit,
    /// or another day, is its own row; the text names the last refusal (who refused, its code,
    /// its words with a preflight age in seconds), the detail counts each code; a venue's
    /// rejection names the venue, its code under its class and its message.
    #[test]
    fn refusals_of_one_exit_are_one_row_per_trading_day() {
        let order = |n: i64, cause: &str| PmOrder {
            order_id: format!("o{n}"),
            intent_id: format!("pm:lot-1#KR-PAPER-1:{cause}:{n}"),
            account_id: "KR-PAPER-1".to_string(),
            instrument_id: "006280".to_string(),
            side: "SELL".to_string(),
            qty: "31".to_string(),
            limit: None,
            submitted_at_ns: None,
        };
        let orders = [
            order(1, "EXIT_BY_AVG_STOP_LOSS"),
            order(2, "EXIT_BY_AVG_STOP_LOSS"),
            order(3, "EXIT_BY_AVG_STOP_LOSS"),
            order(4, "PROTECTIVE_STOP"),
        ];
        let by_id: HashMap<&str, (&PmOrder, &str, Option<String>)> = orders
            .iter()
            .zip(["EXIT", "EXIT", "EXIT", "PROTECTIVE_EXIT"])
            .map(|(order, purpose)| {
                let (_, cause, _) = pm_id(&order.intent_id).unwrap();
                (
                    order.order_id.as_str(),
                    (order, cause, Some(purpose.to_string())),
                )
            })
            .collect();
        // 2026-10-26 15:20:04 KST.
        let t0 = 1_792_995_604_000_000_000;
        let market = r#"{"reason":"MARKET_QUALITY_NOT_HEALTHY","detail":"market data quality is STALE","escalate":false}"#;
        let quote = r#"{"reason":"QUOTE_STALE","detail":"quote 62236101300ns old, tolerance 30000000000ns","escalate":false}"#;
        let kis = r#"{"venue":"KIS_PAPER","class":"PERMANENT_REJECT","refusal":"PERMANENT_REJECT","code":"90000000","msg":"모의투자에서는 해당업무가 제공되지 않습니다."}"#;
        let refusals: Vec<PmRefusal> = vec![
            ("o1".into(), t0, Refuser::Preflight, market.into()),
            (
                "o2".into(),
                t0 + 61 * SECOND_NS,
                Refuser::Preflight,
                quote.into(),
            ),
            ("o4".into(), t0 + 90 * SECOND_NS, Refuser::Venue, kis.into()),
            ("o3".into(), t0 + DAY_NS, Refuser::Preflight, quote.into()),
        ];
        let mut rows = exit_rejected_rows(&refusals, &by_id, (&InstrumentMap::default(), "KR"));
        rows.sort_by(|a, b| a.0.state.cmp(&b.0.state));
        let states: Vec<&str> = rows.iter().map(|(row, _)| row.state.as_str()).collect();
        assert_eq!(states, ["o1", "o3", "o4"]);
        let (day, (account, lot)) = &rows[0];
        assert_eq!(
            (account.as_str(), lot.as_str()),
            ("KR-PAPER-1", "lot-1#KR-PAPER-1")
        );
        assert_eq!(day.kind, Kind::ExitRejected);
        assert_eq!(day.kind.tier(), Tier::HoldingProtection);
        assert_eq!((day.at_ns, day.at_basis), (t0, AT_ORDER_REFUSED));
        assert_eq!(day.cause.as_deref(), Some("EXIT_BY_AVG_STOP_LOSS"));
        assert_eq!(
            day.text,
            "청산 매도 거부 2회 · 15:20:04–15:21:05 · 마지막 거부: 주문 전 점검(집행기) QUOTE_STALE \
             — quote 62.2s old, tolerance 30s · 31주 · 시장가"
        );
        assert_eq!(
            day.detail.as_deref(),
            Some(
                "거부 사유별 MARKET_QUALITY_NOT_HEALTHY 1 · QUOTE_STALE 1 · 마지막 거부 원문: \
                 quote 62236101300ns old, tolerance 30000000000ns"
            )
        );
        assert_eq!(
            rows[1].0.text,
            "청산 매도 거부 1회 · 15:20:04 · 마지막 거부: 주문 전 점검(집행기) QUOTE_STALE — quote \
             62.2s old, tolerance 30s · 31주 · 시장가"
        );
        assert_eq!(
            rows[2].0.text,
            "보호 매도 거부 1회 · 15:21:34 · 마지막 거부: 증권사(KIS_PAPER) PERMANENT_REJECT: \
             90000000 — 모의투자에서는 해당업무가 제공되지 않습니다. · 31주 · 시장가"
        );
        assert_eq!(
            ns_as_seconds("HTTP422 · 7nsx · 1500000000ns"),
            "HTTP422 · 7nsx · 1.5s"
        );
    }
}
