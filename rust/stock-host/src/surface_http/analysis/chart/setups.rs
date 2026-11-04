//! `overlays.setups` — the setups the runner trades (STR-31, `plan/impl/STR-31-setups.md` §6)
//! drawn where the daily scan judged them: identity, state, E / X / H and the geometry the
//! verdict was judged on (`stock_data::screen::setups::scan_with_geometry`). A display of the
//! lake's judgement, not a signal: nothing here ranks, sizes or orders, and no level is
//! re-fitted (the geometry's known limits are WP-A's, `scan_with_geometry` doc).
//!
//! **Judged once, before the session** (FIX-1025 E12, 정민님 2026-10-20 "장전 1회"): the chart
//! route and the quick drawer draw the premarket batch's judgement ([`KeptSetups`], `prepared`
//! kind `SETUPS`, `stock-surface desk-prepare`) — every pair at its reference, bar positions
//! counted back from the last judged bar — and judge nothing at request time. They draw it while
//! the digest of every input the judgement read (each window's bars, days and judge's context,
//! the floor, the rules, the excluded tail — [`judged_digest`]) is the one of the bars they hold
//! now; otherwise the block is blank with `prepared.code` `PREPARED_STALE` (the bars or an input
//! moved since the batch: the next batch draws them) or `PREPARED_NOT_READY` (the batch never ran,
//! did not reach the name, the file unreadable), said in words. The batch judges every name with a
//! daily lane, the runner's candidates too (the candidate carries E / X / H, not the geometry; the
//! chart joins it per request). [`setups_overlay`] / [`last_bar_overlay`] judge in place: the
//! batch's pass and the unit tests.
//!
//! **Judgement = the lake's.** Each of the last [`SETUP_LOOKBACK`] completed bars `t` is judged
//! the way `stock-analysis scan-setups` judges a session: on the bars through `t` after the last
//! cut of the lane's view before it, at most `SCAN_WINDOW` of them, with their session dates, and
//! only when `LOOKBACK` (60, the setups judge's minimum) are there — the lake's window
//! (`scan_setups::judge_window` on the view's cuts put on the chart's bars by session,
//! [`LaneCuts`]; lead 46 C1-1 2026-10-13), so a verdict here is the verdict the lake and the
//! runner state for the same bars. A bar short of them is not judged, and the block says why for
//! the last bar (`last_unjudged`: `BARS_SHORT_FOR_SETUP:<n>/<need>`,
//! `PRICE_BREAK_UNADJUSTED:<n>/<need>`, `SESSION_GAP_OVER_20D:<n>/<need>`).
//!
//! **Bars judged = the completed bars whose kernel volume is known** ([`kernel_input`], lead a2
//! 2026-10-19): a KR session's regular-session volume reaches the lake the next morning
//! (`regular_session_values`), so the evening's newest bar has none yet. The trailing bars without
//! one are left out — the setups are judged through the last bar that has it (`judged_through`)
//! and the block names the excluded tail (`excluded_tail`: code [`REGULAR_VOLUME_UNKNOWN`] — the
//! runner's own code for the same fact, `composition::derive` — and the bar count); a bar without
//! one **before** a known bar still refuses the whole block, as before. The runner's own setups
//! fact is not read or changed here (it states `REGULAR_VOLUME_UNKNOWN` for such a session).
//!
//! The lake's other gate is not applied: its liquidity floor (price, turnover) decides which lanes it publishes,
//! so the setups screen lists only lanes over the floor while a chart judges any lane — a setup
//! can be drawn on a chart and be absent from the screen. A pair's **reference** is the latest `t` whose verdict holds it, so a live setup
//! states the values the setups screen states for the same day; its lines, boxes and pivots are
//! that verdict's geometry, judged again with geometry at the reference only.
//!
//! **F4's feed = the lake's** (FLOW-1018 §1-5; b0's F4 fix, lead 2026-10-18): every judged window
//! reads the instrument's adverse filings as the lake's `setup-facts` and the runner read them —
//! the market's feed below `data/lake/analysis` as of the request
//! (`scan_setups::adverse_feeds`, [`f4_feed`]), put on the window by `scan_setups::f4_context`
//! ([`F4Feed::context`]). The feed reaches 45 calendar days back (52 for KR's DART list), the
//! lake's one session's need: a judged bar whose F4 window (the `F4_EVENT_SESSIONS` sessions
//! before it) starts before the feed is complete — an older bar of the lookback, a source not
//! collected, an unreadable feed — has no context, and F4 is absent `EVENTS_UNSTATED`, never
//! "no filing". The quality gate is not stated (T1.1), as in the lake: a covered window makes F4
//! absent `QUALITY_UNSTATED`.
//!
//! **State** (the runner's 5-trading-day queue, [`STATE_SESSIONS`]; [`standing`]): reference = the
//! last bar → `READY`; otherwise [`setups::track`] over at most five bars after the reference: the
//! entry filled → `TRIGGERED` (at the fill bar; a T6 or fired T3 verdict fills at its own close), a
//! close under X or the hard stop touched while waiting → `INVALIDATED` (at that bar), neither →
//! `EXPIRED` at the first bar the pair no longer held. The contract's "READY otherwise" would
//! draw a setup that stopped holding at full strength; the runner closes such a candidate
//! `SETUP_NOT_LIVE` (contract v1.7), so it is `EXPIRED` here.
//!
//! **A filled setup lives until its lines break** (정민님 2026-11-03, INTC: filled 10-30 on the bar
//! that went 28 % under its hard stop, still drawn `TRIGGERED` with live lines). After the fill
//! every judged bar through the last one is read, `track`'s own checks: the hard stop touched (an
//! intraday fill's own bar counts, pessimistically) or a close under X less the scan's
//! `X_BUFFER` → `INVALIDATED` at that bar, the fill kept in `filled_at`. `state_cause` names why a
//! pair ended — `HARD_STOP_TOUCHED`, `X_CLOSE_BROKEN`, `NOT_HELD` (expired) — and is blank while it
//! lives. Completed judged bars only (through `judged_through`): nothing after the as-of is read.
//! A cut of the lane after the reference (an unadjusted price break, a calendar gap over 20 days —
//! the lake's [`LaneCuts`]) leaves the bars after it incomparable with the levels: what they did is
//! not told — `state` null with `state_blank_reason`, `state_at` the first bar after the cut,
//! `state_cause` the cut's code (`PRICE_BREAK_UNADJUSTED` · `SESSION_GAP_OVER_20D`).
//!
//! `formed_at` = the first bar of the reference's run inside the lookback; a run that reaches
//! the first judged bar may have formed earlier than the chart judged, so `formed_at` and
//! `bars_since_formed` are then null (unknown, not "today"). Every anchor is a served bar's
//! label; a line, box or pivot reaching before the first served bar starts at it
//! (`start_clipped`). Levels are statistics (two digits past the price scale), not prices.
//! `package` and `runner` stay null here: the chart route joins the runner's candidate on the
//! same pair ([`join_runner`], contract v1.8).
//!
//! **Runner join.** [`join_runner`] reads the instrument's candidates from every deployment's
//! runtime DB (the §16 read-only opener) and, per item, takes the newest open candidate whose
//! structural scope is the item's pair (`DiscoveryRule::pair_of_scope`, contract §2-1): its id,
//! package, states and scenario prices (decimal strings, as the runner froze them), and
//! `chart_matches_runner` — the drawn verdict is the one the runner froze: the drawn E put on the
//! market tick the way the setup factory puts the fact's (E up, T4's down) equals the scenario's
//! entry. A drawn verdict newer than the candidate's detection, or a later corporate action on the
//! back-adjusted chart, makes them differ; the desk says so. X is not compared (OVERHAUL-1103
//! O-24): the scenario's X is the V2 factory's (`SETUP_SCENARIO_FACTORY_V2` — the band rule, then
//! the 1 D1 ATR room `X = min(X, E − ⌈ATR⌉)` of 10-28), never the drawn structure line, so since
//! 10-28 every joined item read "차트 값이 러너 값과 다름"; the block's levels state both. The block's `runner_source` states
//! whether the runtime was read (`READY`) or why not (`NOT_CONFIGURED` / `NOT_READY`), so a null
//! `runner` is "no candidate" only when the read happened.
//!
//! **Eligibility** (lead 97 2026-10-11, contract v1.12, desk ↔ runner parity). The chart draws
//! what the lake's rule states on any lane; each item says whether the runner can act on that
//! verdict — the runner's own gates only, as codes in priority order (all that apply; the desk
//! shows the first): `OUTSIDE_RUNNER_UNIVERSE` — no deployment names a runner instrument for the
//! symbol (`InstrumentMap`); `PRICE_BREAK_UNADJUSTED` · `SESSION_GAP_OVER_20D` ·
//! `BARS_SHORT_FOR_SETUP` — the lake's rule on the chart's view of the whole lane
//! (`AdjustedSeries::segments`) does not judge the item's verdict (`judged_at`): under 60 bars
//! after the last cut (`scan_setups::judge_window` at horizon 0, the runner's rule too; a drawn
//! item is judged on the same rule, so this states a view the chart and the lane disagree on);
//! `ELIGIBLE` — every gate known and none excludes. A gate that cannot be told (no view,
//! no deployment) is no code: `eligibility_blank_reason` says why, and no `ELIGIBLE` is stated.
//! The lake's liquidity floor is not a runner gate — the runner judges any universe lane with the
//! history — so the block states it apart: `lake_listing` = `LISTED`, or `BELOW_LIQUIDITY_FLOOR`
//! when the lane's last session is under the setup facts' floor (`scan_setups::over_floor` with
//! `setup_facts::facts_floor`, on the facts' basis `setup_facts::TURNOVER_BASIS` — the mean
//! official traded value, SB-70: [`lane_turnover`]) — the lake scan does not publish the lane, the
//! reason the setups screen does not list it (`lake_listing_blank_reason` when the view cannot
//! tell, or the official value is not ready: `TURNOVER_HISTORY_SHORT:<n>` ·
//! `TURNOVER_NOT_OFFICIAL:<n>/20` and what was read).
//!
//! **The runner's recorded gate** (lead 46 2026-10-12, audit finding 1): each item also carries
//! `runner_gate` — the runner's own §2 gate rows at the item's verdict session
//! ([`crate::surface_http::runtime::gate`]: `EXCLUDED` with the runner's code and text verbatim,
//! `ADMITTED`, `NOT_JUDGED`; null with `runner_gate_blank_reason` when unread). It goes first as
//! [`RUNNER_GATE_EXCLUDED`], and `ELIGIBLE` is stated only when that gate `ADMITTED` the
//! instrument — a gate the runner did not judge is no `ELIGIBLE`; the desk judges nothing. A verdict
//! that is not candidate-shaped (READY ∧ within reach ∧ not observe-only — the only pairs the
//! runner discovers, STR-31 §1) carries [`NOT_CANDIDATE_SHAPED`] and is never `ELIGIBLE` either:
//! the runner will not act on it whatever its gate says (review G F5, 2026-10-13).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use chrono::NaiveDate;
use rusqlite::ToSql;
use serde_json::{Value, json};
use stock_analysis::scan_setups::{
    ScanFeeds, SessionTurnover, SetupsUnjudged, TurnoverReading, adverse_feeds, as_traded_close,
    judge_window, lane_segments, over_floor, session_turnover, setup_money_floor,
};
use stock_analysis::screen_inputs::Clock;
use stock_analysis::setup_facts::{FACTS_MIN_PRICE, facts_floor};
use stock_data::adjust::AdjustedSeries;
use stock_data::bar::Bar;
use stock_data::edge::events::CensorReason;
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, Segment};
use stock_data::official_value::bar_value;
use stock_data::screen::pyf::{Ohlcv, ohlcv_of};
use stock_data::screen::setups::{
    self, Bucket, GeometryHit, Outcome, SETUP_RULE, SETUP_TIMINGS, ScanContext, SetupHit, Timing,
};
use stock_data::tick::round_to_market_tick;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};
use stock_strategy::registry::policy::DiscoveryRule;
use stock_strategy::universe::{GATE_TURNOVER_MIN_SESSIONS, GATE_TURNOVER_SESSIONS};

use super::{ChartBasis, DayBar, Row, Tf, market_id, stat, unstated};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::analysis::{Instrument, InstrumentReads};
use crate::surface_http::blank::{not_applicable, not_ready, reason_nulls, unjudgeable};
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::runtime::gate::{GateBook, RUNNER_GATE_EXCLUDED, gate_terms};
use crate::surface_http::runtime::read::{Candidate, InstrumentMap, candidate_rows, fixed};
use crate::surface_http::runtime::{RuntimeConfig, open_all};

/// The `setups` overlay rule version (bump on any change of a window, a state rule or a field).
pub const SETUPS_OVERLAY_RULE: &str = "chart-setups.2026-11-03.1";
/// The code of the trailing bars left out because their regular-session volume is not known yet
/// (`excluded_tail.code`) — the runner's code for the same fact
/// (`composition::derive::REGULAR_VOLUME_UNKNOWN`).
pub const REGULAR_VOLUME_UNKNOWN: &str = "REGULAR_VOLUME_UNKNOWN";
/// How many latest completed bars are judged.
pub const SETUP_LOOKBACK: usize = 60;
/// Bars after the reference a state is decided over — the runner's 5-trading-day queue
/// (`queue_ttl_5_trading_days`).
pub const STATE_SESSIONS: usize = 5;

/// The `setups` overlay rule in words (the desk shows it as the source note).
pub const SETUPS_RULE_TEXT: &str = "셋업(stock_data::screen::setups — 레이크 scan-setups 와 같은 판정) — 최근 완료 일봉 60개 각각을(정규장 거래량이 아직 없는 맨 뒤 봉은 빼고 — 판정한 마지막 날 = judged_through) \
    판정 봉으로 두고 레이크·러너와 같은 창(그 봉까지 최대 310봉, 보정 안 된 가격 단절·20일 넘는 공백 뒤 봉만, 60봉 이상)으로 판정 — \
    60봉이 안 되면 판정하지 않고 원인(BARS_SHORT_FOR_SETUP·PRICE_BREAK_UNADJUSTED·SESSION_GAP_OVER_20D:봉/필요)을 적음, \
    더 긴 이력이 필요한 셋업은 그 셋업만 빠짐. 레이크의 유동성 하한은 적용하지 않아 셋업 검색 표에 없는 종목에도 그려질 수 있음. 셋업마다 가장 최근에 성립한 봉의 판정 \
    (진입선 E · 무효선 X · 하드 손절 H · 판정 기하)을 그리고 그 뒤 5봉으로 상태를 정함: 그 봉이 마지막 봉 = 준비, \
    진입선 체결 = 체결, 대기 중 X 아래 마감·H 닿음 = 무효, 그 밖 = 만료(셋업이 더 이상 성립하지 않음 — 러너도 후보를 닫음). \
    체결 뒤에도 판정한 마지막 봉까지 H 닿음·X 아래 마감이면 무효(그 봉 · 까닭 · 체결 봉을 적음). 판정 뒤 가격 기준 단절·20일 넘는 공백이 있으면 \
    그 뒤 봉은 선과 견줄 수 없어 상태를 판정하지 않고 까닭을 적음. 표시 전용 — 매매 신호·점수·주문 입력 아님";

/// A `(setup, timing)` pair — the `SETUP_TIMINGS` element.
pub(crate) type Pair = (&'static str, Timing);

/// A chart state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ready,
    Triggered,
    Invalidated,
    Expired,
}

impl State {
    const fn code(self) -> &'static str {
        match self {
            State::Ready => "READY",
            State::Triggered => "TRIGGERED",
            State::Invalidated => "INVALIDATED",
            State::Expired => "EXPIRED",
        }
    }
}

/// Why a pair ended, or why its state is not told (`state_cause`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cause {
    /// A bar's low reached the hard stop H — before or after the fill.
    HardStopTouched,
    /// A close under X less the scan's `X_BUFFER` — before or after the fill.
    XCloseBroken,
    /// Neither filled nor broken in the queue, and the pair no longer held after its reference.
    NotHeld,
    /// A cut of the lane after the reference — the code of the lake's unjudged window
    /// (`PRICE_BREAK_UNADJUSTED` · `SESSION_GAP_OVER_20D`): the bars after it are not comparable
    /// with the levels judged before it.
    Cut(&'static str),
}

impl Cause {
    const fn code(self) -> &'static str {
        match self {
            Cause::HardStopTouched => "HARD_STOP_TOUCHED",
            Cause::XCloseBroken => "X_CLOSE_BROKEN",
            Cause::NotHeld => "NOT_HELD",
            Cause::Cut(code) => code,
        }
    }
}

/// The code of a cut whose segment before it ended `tail` — the lake's own mapping
/// (`scan_setups::judge_window`: a calendar gap, else an unadjusted break).
fn cut_code(tail: CensorReason) -> &'static str {
    match tail {
        CensorReason::CalendarGap => stock_analysis::scan_setups::SESSION_GAP_OVER_20D,
        _ => stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED,
    }
}

/// Where a pair stands at the last judged bar (module doc, "State").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Standing {
    /// `None` = not told: the lane is cut after the reference ([`Cause::Cut`]).
    state: Option<State>,
    /// The bar the state is stated at (not told: the first bar after the cut).
    at: usize,
    /// The bar the entry filled at — `TRIGGERED`, or `INVALIDATED` after the fill.
    filled: Option<usize>,
    /// Why it ended (`INVALIDATED` · `EXPIRED`) or is not told; `None` while it lives.
    cause: Option<Cause>,
}

/// Whether bar `b` ends the setup of `hit`: its low at or under H first (the stop trades before
/// the close), then a close under X less `X_BUFFER` — `setups::track`'s own checks.
fn broke(hit: &SetupHit, b: &Ohlcv) -> Option<Cause> {
    if b.low <= hit.hard_stop {
        Some(Cause::HardStopTouched)
    } else if b.close < hit.invalidation * (1.0 - setups::X_BUFFER) {
        Some(Cause::XCloseBroken)
    } else {
        None
    }
}

/// Where the pair of `hit`, whose latest holding verdict is on bar `reference`, stands at the last
/// judged bar `last` (module doc, "State"). `ohlcv` = the judged bars; `cut` = the first bar of the
/// lane's next segment after the reference and its code, when there is one.
fn standing(
    hit: &SetupHit,
    ohlcv: &[Ohlcv],
    reference: usize,
    last: usize,
    cut: Option<(usize, &'static str)>,
) -> Standing {
    let stands = |state: State, at: usize, filled: Option<usize>, cause: Option<Cause>| Standing {
        state: Some(state),
        at,
        filled,
        cause,
    };
    if reference >= last {
        return stands(State::Ready, last, None, None);
    }
    // The bars the levels can be read against end before the cut.
    let cut = cut.filter(|&(at, _)| at > reference && at <= last);
    let comparable = cut.map_or(last, |(at, _)| at - 1);
    let not_told = |(at, code): (usize, &'static str), filled: Option<usize>| Standing {
        state: None,
        at,
        filled,
        cause: Some(Cause::Cut(code)),
    };
    let queue = (reference + STATE_SESSIONS).min(last);
    let watched = queue.min(comparable);
    let track = setups::track(hit, &ohlcv[reference + 1..watched + 1]);
    let Some(k) = track.fill_after else {
        if track.outcome == Outcome::WatchInvalidated {
            let at = reference + track.end_after;
            let cause = broke(hit, &ohlcv[at]).unwrap_or(Cause::XCloseBroken);
            return stands(State::Invalidated, at, None, Some(cause));
        }
        // The queue cut short: whether it filled or broke after the cut is not told.
        if watched < queue
            && let Some(cut) = cut
        {
            return not_told(cut, None);
        }
        return stands(State::Expired, reference + 1, None, Some(Cause::NotHeld));
    };
    let fill = reference + k;
    // A fill at a close (T6, a fired T3 at the reference, any T3 at its bar) has nothing after it
    // on that bar; an intraday fill's own bar counts — its stop first (`track`, pessimistic).
    let intraday = k > 0 && hit.timing != Timing::CloseConfirm;
    let from = if intraday { fill } else { fill + 1 };
    for (at, bar) in ohlcv.iter().enumerate().take(comparable + 1).skip(from) {
        if let Some(cause) = broke(hit, bar) {
            return stands(State::Invalidated, at, Some(fill), Some(cause));
        }
    }
    match cut {
        Some(cut) => not_told(cut, Some(fill)),
        None => stands(State::Triggered, fill, Some(fill), None),
    }
}

fn blank(why: &str) -> Value {
    json!({
        "rule_version": SETUP_RULE,
        "overlay_rule": SETUPS_OVERLAY_RULE,
        "lookback": SETUP_LOOKBACK,
        "items": null,
        "blank_reason": why,
    })
}

/// A ratio to four decimals (`entry_dist_atr`).
fn ratio(value: f64) -> Value {
    if value.is_finite() {
        json!((value * 10_000.0).round() / 10_000.0)
    } else {
        Value::Null
    }
}

/// How a chart's daily bars are cut into the segments the lake reads the lane in.
pub(crate) enum LaneCuts<'a> {
    /// The cuts of the lane's view by session ([`view_cuts`]): each cut's first session and why the
    /// bars before it ended — put on the chart's bars by date, whatever slice of the lane they are.
    View(&'a [(i32, CensorReason)]),
    /// No view to read: the bars as stored (`scan_setups::lane_segments`; `kr` = the KR
    /// price-limit cuts besides the calendar gaps).
    Stored {
        /// KR lane.
        kr: bool,
    },
}

/// The cuts of `view` (its bars' session dates `days`) by session: the first session after each
/// cut of its segments (`AdjustedSeries::segments`, the lake's) and the tail of the segment before
/// it; `None` when the dates do not match the view's bars.
pub(crate) fn view_cuts(view: &AdjustedSeries, days: &[i32]) -> Option<Vec<(i32, CensorReason)>> {
    (view.bars.len() == days.len()).then(|| {
        view.segments(DEFAULT_GAP_DAYS)
            .windows(2)
            .map(|pair| (days[pair[1].start], pair[0].tail))
            .collect()
    })
}

/// The cuts of the chart route's view (`EdgeBasis`), when it has one.
pub(crate) fn edge_cuts(basis: &super::edge::EdgeBasis) -> Option<Vec<(i32, CensorReason)>> {
    match basis {
        super::edge::EdgeBasis::Unreached(Some((view, days)))
        | super::edge::EdgeBasis::Viewed {
            view: Ok(view),
            days,
            ..
        } => view_cuts(view, days),
        _ => None,
    }
}

/// The segments of the chart's `bars` (session dates `days`) under `cuts`.
fn chart_segments(bars: &[Bar], days: &[i32], cuts: &LaneCuts<'_>) -> Vec<Segment> {
    let cuts = match cuts {
        LaneCuts::View(cuts) => cuts,
        LaneCuts::Stored { kr } => return lane_segments(bars, *kr),
    };
    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..days.len() {
        if let Some((_, tail)) = cuts
            .iter()
            .find(|(day, _)| days[i - 1] < *day && *day <= days[i])
        {
            out.push(Segment {
                start,
                end: i,
                tail: *tail,
            });
            start = i;
        }
    }
    if !days.is_empty() {
        out.push(Segment {
            start,
            end: days.len(),
            tail: CensorReason::SeriesEnd,
        });
    }
    out
}

/// The window the lake judges bar `t` on (`scan_setups::judge_window`, horizon 0), or why not.
fn window(
    segments: &[Segment],
    t: usize,
) -> Result<std::ops::RangeInclusive<usize>, SetupsUnjudged> {
    let len = segments.last().map_or(t + 1, |segment| segment.end);
    judge_window(segments, t, 0, len).map(|from| from..=t)
}

/// `D1_SETUP_<SETUP>_<Tn>` — the runner's structural scope of a pair (contract §2).
pub(crate) fn scope_of(setup: &str, timing: Timing) -> String {
    format!("D1_SETUP_{setup}_{}", timing.short())
}

/// What one item is built from.
struct Judged {
    /// The bar whose verdict is drawn.
    reference: usize,
    pair: Pair,
    /// The judged window's first bar (geometry anchors are offsets from it).
    offset: usize,
    geometry: GeometryHit,
    standing: Standing,
    /// The run's first bar inside the lookback, when the run did not reach its first judged bar.
    formed: Option<usize>,
}

/// One judged pair as the premarket batch keeps it (FIX-1025 E12, [`KeptSetups`]): every bar
/// position counted back from the last judged bar — the digest pins those bars, so the positions
/// name the same bars in any slice of the lane that ends there — and the fields that do not depend
/// on the served bars already drawn.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct KeptItem {
    /// `last − reference`.
    reference_back: usize,
    /// `None` = not told (a cut after the reference — `cause` names it).
    state: Option<String>,
    /// `last − state_at`.
    state_back: usize,
    /// Why it ended or is not told (`state_cause`, [`Cause`]); `None` while it lives.
    #[serde(default)]
    cause: Option<String>,
    /// `last − the fill bar`; `None` = not filled.
    #[serde(default)]
    filled_back: Option<usize>,
    /// `last − formed`; `None` = the run reached the first judged bar (unknown).
    formed_back: Option<usize>,
    /// Identity, bucket, E / X / H / ATR, `fired`, `shaped` (as [`item`] draws them).
    fixed: serde_json::Map<String, Value>,
    lines: Vec<KeptLine>,
    boxes: Vec<KeptBox>,
    pivots: Vec<KeptPivot>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct KeptLine {
    role: String,
    from_back: usize,
    from_level: f64,
    to_back: usize,
    to_level: f64,
    extend: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct KeptBox {
    role: String,
    from_back: usize,
    to_back: usize,
    lo: f64,
    hi: f64,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct KeptPivot {
    back: usize,
    price: f64,
    label: String,
}

/// `j` as kept ([`KeptItem`]), `last` = the last judged bar.
fn kept_of(j: &Judged, last: usize, scale: u8) -> KeptItem {
    let hit: &SetupHit = &j.geometry.hit;
    let g = &j.geometry.geometry;
    let back = |at: usize| last - at;
    let fixed = json!({
        "setup": hit.setup,
        "timing": hit.timing.short(),
        "fact_id": setups::fact_id(hit.setup, hit.timing),
        "archetype": hit.archetype.code(),
        "playbook": hit.playbook,
        "package": null,
        "scope": scope_of(hit.setup, hit.timing),
        "bucket": hit.bucket.code(),
        "fired": hit.fired,
        // `candidate_tags::SetupFired::candidate_shaped`: READY ∧ within reach ∧ not observe-only.
        "shaped": hit.bucket == Bucket::Ready && hit.proximity_ok() && !hit.observe_only(),
        "entry": stat(hit.entry, scale),
        "invalidation": stat(hit.invalidation, scale),
        "hard_stop": stat(hit.hard_stop, scale),
        "atr": stat(hit.atr, scale),
        "entry_dist_atr": ratio(hit.entry_dist_atr()),
        "runner": null,
    });
    let Value::Object(fixed) = fixed else {
        unreachable!("an object literal")
    };
    KeptItem {
        reference_back: back(j.reference),
        state: j.standing.state.map(|s| s.code().to_owned()),
        state_back: back(j.standing.at),
        cause: j.standing.cause.map(|c| c.code().to_owned()),
        filled_back: j.standing.filled.map(back),
        formed_back: j.formed.map(back),
        fixed,
        lines: g
            .lines
            .iter()
            .map(|l| KeptLine {
                role: l.role.code().to_owned(),
                from_back: back(j.offset + l.from.at),
                from_level: l.from.level,
                to_back: back(j.offset + l.to.at),
                to_level: l.to.level,
                extend: l.extend,
            })
            .collect(),
        boxes: g
            .boxes
            .iter()
            .map(|x| KeptBox {
                role: x.role.code().to_owned(),
                from_back: back(j.offset + x.from_at),
                to_back: back(j.offset + x.to_at),
                lo: x.lo.min(x.hi),
                hi: x.lo.max(x.hi),
            })
            .collect(),
        pivots: g
            .pivots
            .iter()
            .map(|p| KeptPivot {
                back: back(j.offset + p.at),
                price: p.price,
                label: p.label.code().to_owned(),
            })
            .collect(),
    }
}

/// One item's JSON on the bars whose last judged bar is `last`; anchors before `from` start at
/// it. `mini` = the drawer's last-bar verdict ([`last_bar_overlay`]: no run walked, no runner
/// join).
fn item(
    k: &KeptItem,
    last: usize,
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
    mini: bool,
) -> Value {
    let at = |back: usize| last.saturating_sub(back);
    let formed = if mini { None } else { k.formed_back.map(at) };
    let mut clipped = false;
    let mut lines = Vec::new();
    for l in &k.lines {
        let (a, b) = (at(l.from_back), at(l.to_back));
        if b < from {
            clipped = true;
            continue;
        }
        let start = a.max(from);
        clipped |= start > a;
        // A straight line between its two anchors, read at the clipped start.
        let level = if b > a {
            l.from_level + (l.to_level - l.from_level) * (start - a) as f64 / (b - a) as f64
        } else {
            l.from_level
        };
        lines.push(json!({
            "role": l.role,
            "from": {"at": label(start), "level": stat(level, scale)},
            "to": {"at": label(b), "level": stat(l.to_level, scale)},
            "extend": l.extend,
        }));
    }
    let mut boxes = Vec::new();
    for x in &k.boxes {
        let (a, b) = (at(x.from_back), at(x.to_back));
        if b < from {
            clipped = true;
            continue;
        }
        let start = a.max(from);
        clipped |= start > a;
        boxes.push(json!({
            "role": x.role,
            "from_at": label(start),
            "to_at": label(b),
            "lo": stat(x.lo, scale),
            "hi": stat(x.hi, scale),
        }));
    }
    let mut pivots = Vec::new();
    for p in &k.pivots {
        let bar = at(p.back);
        if bar < from {
            clipped = true;
            continue;
        }
        pivots.push(json!({"at": label(bar), "price": stat(p.price, scale), "label": p.label}));
    }
    let mut value = Value::Object(k.fixed.clone());
    let (state, cause, filled) = if mini {
        (Some(State::Ready.code()), None, None)
    } else {
        (
            k.state.as_deref(),
            k.cause.as_deref(),
            k.filled_back.map(at),
        )
    };
    value["state"] = json!(state);
    value["state_at"] = label(if mini { last } else { at(k.state_back) });
    value["state_cause"] = json!(cause);
    value["filled_at"] = filled.map_or(Value::Null, label);
    value["judged_at"] = label(at(k.reference_back));
    value["formed_at"] = formed.map_or(Value::Null, label);
    value["bars_since_formed"] = formed.map_or(Value::Null, |f| json!(last - f));
    value["start_clipped"] = json!(clipped);
    value["lines"] = json!(lines);
    value["boxes"] = json!(boxes);
    value["pivots"] = json!(pivots);
    let held = ItemHeld {
        formed_known: formed.is_some(),
        mini,
        cut: if state.is_none() { cause } else { None },
        filled: filled.is_some(),
    };
    reason_nulls(&mut value, |key: &str| item_reason(&held, key));
    value
}

/// What [`item_reason`] reads of one item.
struct ItemHeld<'a> {
    /// The run's formation bar is known.
    formed_known: bool,
    /// The drawer's last-bar verdict.
    mini: bool,
    /// The cut's code when the state is not told.
    cut: Option<&'a str>,
    /// The entry filled.
    filled: bool,
}

/// The words of a cut code (`state_blank_reason`).
fn cut_words(code: &str) -> &'static str {
    if code == stock_analysis::scan_setups::SESSION_GAP_OVER_20D {
        "20일 넘는 거래 공백"
    } else {
        "보정 안 된 가격 기준 단절"
    }
}

/// Why a cell of one item is blank: `package` / `runner` before the chart route's runner join
/// ([`join_runner`] restates them) or on the drawer's mini (never joined); `formed_at` /
/// `bars_since_formed` a run reaching the first judged bar (the mini walks none) or a formation
/// bar before the first served one (no label); `state` a cut after the reference; `state_cause`
/// a live setup; `filled_at` no fill (or a fill bar before the first served one); a judged value
/// that is not finite.
fn item_reason(held: &ItemHeld<'_>, key: &str) -> Value {
    let ItemHeld {
        formed_known,
        mini,
        cut,
        filled,
    } = *held;
    match key {
        "state" => {
            let code = cut.unwrap_or_default();
            unjudgeable(
                format!(
                    "판정 뒤 {}({code}) — 그 뒤 봉은 판정한 진입·무효·손절선과 견줄 수 없어 상태를 판정하지 않음(state_at = 끊긴 뒤 첫 봉)",
                    cut_words(code)
                ),
                "판정 뒤 일봉",
                code,
            )
        }
        "state_cause" if mini => not_applicable(
            "미니 차트는 마지막 봉만 판정 — 마지막 봉에 성립한 셋업만 있음(끝난 까닭 없음)",
        ),
        "state_cause" => not_applicable(
            "살아 있는 셋업 — 판정한 마지막 봉까지 손절선 닿음·무효선 아래 마감 없음",
        ),
        "filled_at" if mini => {
            not_applicable("미니 차트는 마지막 봉만 판정 — 진입선 체결을 거슬러 보지 않음")
        }
        "filled_at" if filled => {
            not_applicable("체결 봉이 이 쪽 첫 표시 봉보다 앞 — 날짜는 표시된 봉에만 붙음")
        }
        "filled_at" => {
            not_applicable("진입선 체결 없음 — 판정 뒤 읽은 봉에서 진입선이 채워지지 않음")
        }
        "package" | "runner" if mini => not_applicable(
            "미니 차트는 러너 후보를 잇지 않음 — 서랍의 러너 블록이 이 종목의 후보를 보여 줌",
        ),
        "package" | "runner" => not_ready(
            "러너 후보 결합 전 — 차트 경로가 같은 셋업 쌍의 러너 후보를 잇는 단계(join_runner)에서 채움",
            None,
            None,
            "",
        ),
        "formed_at" | "bars_since_formed" if mini => not_applicable(
            "미니 차트는 마지막 봉만 판정 — 성립 구간을 거슬러 보지 않아 형성 봉 없음",
        ),
        "formed_at" | "bars_since_formed" if !formed_known => unjudgeable(
            format!(
                "성립 구간이 판정 창(최근 {SETUP_LOOKBACK}봉)의 첫 봉까지 이어짐 — 그 전에 성립했을 수 있어 형성 시점 미확정"
            ),
            "판정 창",
            "창 첫 봉까지 성립",
        ),
        "formed_at" => not_applicable(
            "형성 봉이 이 쪽 첫 표시 봉보다 앞 — 날짜는 표시된 봉에만 붙음(형성 뒤 봉 수는 bars_since_formed)",
        ),
        "entry_dist_atr" => unjudgeable(
            "ATR 이 0 이거나 진입 거리(ATR 배수)가 유한하지 않음",
            "셋업 판정 ATR",
            "0·유한하지 않음",
        ),
        "entry" | "invalidation" | "hard_stop" | "atr" => unjudgeable(
            format!("셋업 판정 값({key})이 유한하지 않음"),
            "stock_data::screen::setups",
            "유한하지 않음",
        ),
        "state_at" | "judged_at" => {
            not_applicable("판정·상태 봉이 이 쪽 표시 봉 밖 — 날짜는 표시된 봉에만 붙음")
        }
        _ => unstated("chart overlays.setups item", key),
    }
}

// ── the facts' floor on the official traded value (SB-70) ───────────────────────────

/// The lake's official traded values observed beside the bars (`daily_values.v1`), one book per
/// lake root, read again only when a partition's committed generation moved — the period years a
/// lane's floor window reads only (`DailyValueBook::refresh_years`, SB-70: the whole KR history
/// held 153.6 MiB in the desk, measured 2026-10-13).
fn value_book()
-> &'static std::sync::Mutex<BTreeMap<std::path::PathBuf, stock_lake::daily_values::DailyValueBook>>
{
    static BOOKS: std::sync::OnceLock<
        std::sync::Mutex<BTreeMap<std::path::PathBuf, stock_lake::daily_values::DailyValueBook>>,
    > = std::sync::OnceLock::new();
    BOOKS.get_or_init(Default::default)
}

/// The setup facts' floor reading of a lane's last session (`setup_facts::TURNOVER_BASIS`, the
/// runner's §2 rule): the official traded value of each of the lane's last
/// [`GATE_TURNOVER_SESSIONS`] daily bars — the bar's own statement
/// (`stock_data::official_value::bar_value`), else the value the lake's `daily_values.v1` holds of
/// the session ([`session_turnover`], the latest the lake holds as the chart reads the bars) — the
/// mean of the known ones when there are at least [`GATE_TURNOVER_MIN_SESSIONS`]. The lane's bars
/// stand for the sessions: a session the lane has no bar on is outside its window here, where the
/// job's window is the market calendar's and counts it as a session without a value. `Err` = the
/// values could not be read, or a bar could not be.
fn lane_turnover(
    lake: &std::path::Path,
    market: MarketId,
    symbol: &str,
    lane: &[DayBar],
) -> Result<TurnoverReading, String> {
    let tail = &lane[lane.len().saturating_sub(GATE_TURNOVER_SESSIONS)..];
    let mut books = value_book()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let book = books.entry(lake.to_path_buf()).or_insert_with(|| {
        stock_lake::daily_values::DailyValueBook::from_lake(Some(lake.to_path_buf()))
    });
    let year = |bar: Option<&DayBar>| {
        bar.and_then(|bar| bar.day.get(..4))
            .and_then(|year| year.parse::<i32>().ok())
    };
    let years = match (year(tail.first()), year(tail.last())) {
        (Some(first), Some(last)) => first..=last,
        _ => {
            return Err(
                "판정 창 봉의 거래일 연도를 읽지 못함 — 공식 거래대금 판정 불가".to_string(),
            );
        }
    };
    book.refresh_years(&[market], years)
        .map_err(|why| format!("공식 거래대금(daily_values)을 읽지 못함 — {why}"))?;
    let sessions = tail
        .iter()
        .rev()
        .map(|bar| {
            let kernel = super::view_bar(&bar.row)
                .map_err(|why| format!("{} 봉을 읽지 못함 — {why}", bar.day))?;
            let session = NaiveDate::parse_from_str(&bar.day, "%Y-%m-%d")
                .map_err(|why| format!("거래일 {} 을 날짜로 읽지 못함 — {why}", bar.day))?;
            Ok(session_turnover(bar_value(&kernel), || {
                book.value(market, symbol, session, i64::MAX)
            }))
        })
        .collect::<Result<Vec<SessionTurnover>, String>>()?;
    Ok(TurnoverReading::of(sessions))
}

// ── the kernels' daily volume (owner decision 2026-10-12) ───────────────────────────

/// The lake's regular-session days, one book per lake root, read again only when a partition's
/// committed generation moved (`RegularSessionValueBook::refresh`).
fn regular_book() -> &'static std::sync::Mutex<
    BTreeMap<std::path::PathBuf, stock_lake::regular_session_values::RegularSessionValueBook>,
> {
    static BOOKS: std::sync::OnceLock<
        std::sync::Mutex<
            BTreeMap<
                std::path::PathBuf,
                stock_lake::regular_session_values::RegularSessionValueBook,
            >,
        >,
    > = std::sync::OnceLock::new();
    BOOKS.get_or_init(Default::default)
}

/// The volume the setup kernels read for each of a lane's daily bars (`days` = each bar's session,
/// `volumes` = its daily volume as served, aligned): the lake's rule (`stock_analysis::bars::
/// apply_regular_volume`, `regular_session_values.v1`) — a KR bar from 2026-09-14 takes its
/// regular-session volume, the latest the lake holds as the chart reads the bars; the bars before
/// and every US bar keep theirs. The lake states a raw share count and the lake scan replaces the
/// stored volume before its view rebases the bar; so here, on a back-adjusted lane, the
/// regular-session volume is divided by the bar's view multiplier exactly as the view divides a
/// volume (`stock_data::adjust::view`, `multiplier.recip().apply(volume, 0, 0)`) — a split after
/// the session would otherwise put a raw count among adjusted ones. `None` = a KR session from that
/// date with no regular-session day — never judged at the daily volume: a trailing run of them is
/// left out of the judged bars, one before a known day refuses the setups ([`kernel_input`]).
/// `Err` = the days could not be read.
pub(super) fn kernel_volume(
    lake: &std::path::Path,
    market: &str,
    symbol: &str,
    days: &[i32],
    volumes: &[i64],
    basis: &ChartBasis,
) -> Result<Vec<Option<i64>>, String> {
    if days.len() != volumes.len() {
        return Err("거래일과 거래량 수가 맞지 않음".to_string());
    }
    let multipliers: Option<Vec<stock_data::adjust::Ratio>> = match basis.back_adjusted() {
        Some(view) => Some(
            view.bars
                .get(..days.len())
                .filter(|bars| bars.iter().zip(days).all(|(bar, day)| bar.date == *day))
                .ok_or_else(|| "가격 기준 뷰와 봉의 거래일이 맞지 않음".to_string())?
                .iter()
                .map(|bar| bar.multiplier)
                .collect(),
        ),
        None => None,
    };
    let market_id = market_id(market);
    let mut books = regular_book()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let book = books.entry(lake.to_path_buf()).or_insert_with(|| {
        stock_lake::regular_session_values::RegularSessionValueBook::from_lake(Some(
            lake.to_path_buf(),
        ))
    });
    if market_id == MarketId::Kr {
        book.refresh(&[MarketId::Kr])
            .map_err(|why| format!("정규장 거래량(regular_session_values)을 읽지 못함 — {why}"))?;
    }
    let first = stock_lake::regular_session_values::krx_after_market_first_session();
    days.iter()
        .zip(volumes)
        .enumerate()
        .map(|(index, (day, volume))| {
            let session = stock_analysis::time::date_of(*day)
                .ok_or_else(|| format!("거래일 {day} 을 날짜로 읽지 못함"))?;
            if market_id != MarketId::Kr || session < first {
                return Ok(Some(*volume));
            }
            let Some(raw) = book.kernel_volume(market_id, symbol, session, *volume, i64::MAX)
            else {
                return Ok(None);
            };
            match multipliers.as_ref().map(|all| all[index]) {
                Some(multiplier) => multiplier
                    .recip()
                    .apply(raw, 0, 0)
                    .map(Some)
                    .map_err(|why| format!("정규장 거래량을 가격 기준으로 옮기지 못함 — {why}")),
                None => Ok(Some(raw)),
            }
        })
        .collect()
}

/// The setup kernels' input of a lane: the bars judged — the leading bars of the lane, each with
/// its kernel volume — and how many trailing bars were left out because their regular-session
/// volume is not known yet (module doc, "Bars judged").
#[derive(Clone, Debug)]
pub(crate) struct KernelInput {
    /// The bars judged, the lane's first `bars.len()` bars.
    pub bars: Vec<Bar>,
    /// The lane's bars after them, left out ([`REGULAR_VOLUME_UNKNOWN`]); 0 = none.
    pub excluded_tail: usize,
}

impl From<Vec<Bar>> for KernelInput {
    /// Every bar judged, none left out.
    fn from(bars: Vec<Bar>) -> Self {
        Self {
            bars,
            excluded_tail: 0,
        }
    }
}

/// The setup kernels' bars of `series` (`kernel_volume` aligned with it, from the chart's
/// [`super::EdgeInput`]): each row with its kernel volume, the trailing rows whose
/// regular-session volume is not known yet left out ([`KernelInput::excluded_tail`] — the
/// evening's newest KR session before the next morning's `regular_session_values`), or why the
/// setups are not judged — a bar with an unknown regular-session volume before a known one, or
/// none known at all. Without a stated kernel volume (a route that states none) the rows as they
/// are.
pub(super) fn kernel_input(
    series: &[Row],
    scale: u8,
    kernel_volume: Option<&[Option<i64>]>,
) -> Result<KernelInput, String> {
    let Some(volumes) = kernel_volume else {
        return super::kernel_bars(series, scale).map(KernelInput::from);
    };
    if volumes.len() != series.len() {
        return Err("커널 거래량과 봉 수가 맞지 않음".to_string());
    }
    let unknown = |index: usize| {
        format!(
            "정규장 거래량을 모르는 봉이 있음({}번째 봉) — 셋업을 판정하지 않음(정규장만 읽는 규칙, regular_session_values)",
            index + 1
        )
    };
    // The bars judged end at the last bar with a known volume; one after it is the tail.
    let known = volumes
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |last| last + 1);
    if known == 0 && !series.is_empty() {
        return Err(unknown(0));
    }
    let mut rows = series[..known].to_vec();
    for (index, (row, volume)) in rows.iter_mut().zip(volumes).enumerate() {
        let Some(volume) = volume else {
            return Err(unknown(index));
        };
        row.volume = *volume;
    }
    super::kernel_bars(&rows, scale).map(|bars| KernelInput {
        bars,
        excluded_tail: series.len() - known,
    })
}

/// The judged bars, their days (the lane's `days` cut to them), the excluded tail, or the blank
/// that says why there are none — the inputs both overlays read.
fn inputs(
    tf: Tf,
    kernel: Result<KernelInput, String>,
    days: Option<&[i32]>,
) -> Result<(Vec<Bar>, &[i32], usize), Value> {
    if tf != Tf::D1 {
        return Err(blank("셋업은 일봉 차트에서만(판정 = 일봉 스캔 규칙)"));
    }
    let KernelInput {
        bars,
        excluded_tail,
    } = kernel.map_err(|why| blank(&format!("봉을 커널 입력으로 옮길 수 없음 — {why}")))?;
    let Some(days) = days else {
        return Err(blank(
            "거래일을 해석할 수 없는 봉이 있어 셋업을 판정하지 않음",
        ));
    };
    if days.len() != bars.len() + excluded_tail {
        return Err(blank("봉과 거래일 수가 맞지 않아 셋업을 판정하지 않음"));
    }
    if bars.is_empty() {
        return Err(blank("봉 없음"));
    }
    let days = &days[..bars.len()];
    Ok((bars, days, excluded_tail))
}

/// States the bars judged on a block: `judged_through` = the last judged bar's session, and the
/// excluded tail (module doc, "Bars judged") — `{code, bars, text}`, or null with its reason.
fn mark_judged(out: &mut Value, days: &[i32], excluded_tail: usize) {
    let through = days
        .last()
        .and_then(|day| stock_analysis::time::date_of(*day))
        .map(|date| date.to_string());
    out["judged_through"] = json!(through);
    if excluded_tail == 0 {
        out["excluded_tail"] = Value::Null;
        out["excluded_tail_blank_reason"] =
            not_applicable("마지막 봉까지 정규장 거래량이 있어 뺀 봉 없음");
    } else {
        out["excluded_tail"] = json!({
            "code": REGULAR_VOLUME_UNKNOWN,
            "bars": excluded_tail,
            "text": format!(
                "맨 뒤 {excluded_tail}봉은 정규장 거래량(regular_session_values)이 아직 없어 셋업 판정에서 뺌 — {}까지 판정(다음 아침 수집 뒤 판정)",
                through.as_deref().unwrap_or("—")
            ),
        });
        out["excluded_tail_blank_reason"] = Value::Null;
    }
}

/// Orders items: latest reference first, then the `SETUP_TIMINGS` order.
fn order(pair: &Pair) -> usize {
    SETUP_TIMINGS
        .iter()
        .position(|p| p == pair)
        .unwrap_or(usize::MAX)
}

/// The `setups` overlay of a chart's completed bars (`kernel` = the bars as kernel input, one
/// scale `scale`; `days` = each bar's session date; `money_floor` = the market's C6 traded-value
/// floor, the lake's and the runner's own — `stock_analysis::scan_setups::setup_money_floor`,
/// rule `.4`; `f4` = the instrument's adverse-filing feed, [`F4Feed`] — `None` = F4 absent
/// `EVENTS_UNSTATED`; the served bars are `from..`, `label(i)` names bar `i`; `cuts` = the lane's
/// segments, [`LaneCuts`]). Daily charts only.
#[allow(clippy::too_many_arguments)]
pub(crate) fn setups_overlay(
    tf: Tf,
    kernel: Result<KernelInput, String>,
    days: Option<&[i32]>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    cuts: &LaneCuts<'_>,
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
) -> Value {
    let look = match lookback(tf, kernel, days, cuts) {
        Ok(look) => look,
        Err(blank) => return blank,
    };
    let items = judge(&look, money_floor, f4, scale);
    render(&look, &items, from, scale, label)
}

/// The lookback a chart judges ([`setups_overlay`]): the judged bars, their days, the excluded
/// tail and each lookback bar's window or why it is not judged — everything before any scan.
struct Lookback<'d> {
    bars: Vec<Bar>,
    days: &'d [i32],
    excluded_tail: usize,
    first: usize,
    last: usize,
    windows: Vec<Result<std::ops::RangeInclusive<usize>, SetupsUnjudged>>,
    last_unjudged: Option<String>,
    /// The lane's segments over the judged bars ([`chart_segments`]) — a state is not told past
    /// a cut ([`standing`]).
    segments: Vec<Segment>,
}

/// The first bar of the segment after the one holding bar `t`, and the cut's code, when that bar
/// is at or before `last` (a judged bar after the cut).
fn cut_after(segments: &[Segment], t: usize, last: usize) -> Option<(usize, &'static str)> {
    segments
        .iter()
        .find(|s| s.start <= t && t < s.end)
        .filter(|s| s.end <= last)
        .map(|s| (s.end, cut_code(s.tail)))
}

/// The [`Lookback`] of the chart's bars, or the blank that says why nothing is judged (no
/// daily bars, a bar the kernel cannot read, no lookback bar judged).
fn lookback<'d>(
    tf: Tf,
    kernel: Result<KernelInput, String>,
    days: Option<&'d [i32]>,
    cuts: &LaneCuts<'_>,
) -> Result<Lookback<'d>, Value> {
    let (bars, days, excluded_tail) = inputs(tf, kernel, days)?;
    let last = bars.len() - 1;
    let segments = chart_segments(&bars, days, cuts);
    let first = (last + 1).saturating_sub(SETUP_LOOKBACK);
    // Each bar's window, or why it is not judged (lead 46 C1-1: the lake's and the runner's rule).
    let windows: Vec<Result<std::ops::RangeInclusive<usize>, SetupsUnjudged>> =
        (first..=last).map(|t| window(&segments, t)).collect();
    let last_unjudged = windows
        .last()
        .and_then(|w| w.as_ref().err())
        .map(SetupsUnjudged::code);
    if windows.iter().all(Result::is_err) {
        let mut out = blank(&format!(
            "{} — 판정 봉마다 가격 기준 단절(보정 안 된 끊김)·20일 넘는 공백 뒤 봉이 60봉 이상이어야 판정(레이크·러너와 같은 기준)",
            last_unjudged.as_deref().unwrap_or_default()
        ));
        out["last_unjudged"] = json!(last_unjudged);
        mark_judged(&mut out, days, excluded_tail);
        return Err(out);
    }
    Ok(Lookback {
        bars,
        days,
        excluded_tail,
        first,
        last,
        windows,
        last_unjudged,
        segments,
    })
}

/// Every pair the lookback's verdicts hold, at its reference (the latest judged bar holding it),
/// latest reference first, then the `SETUP_TIMINGS` order — kept ([`KeptItem`]).
fn judge(
    look: &Lookback<'_>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    scale: u8,
) -> Vec<KeptItem> {
    let Lookback {
        bars,
        days,
        first,
        last,
        windows,
        segments,
        ..
    } = look;
    let (first, last) = (*first, *last);
    let judged_at = |t: usize| windows[t - first].is_ok();
    // Presence: the pairs each judged bar's verdict holds.
    let held: Vec<BTreeSet<Pair>> = windows
        .iter()
        .map(|w| match w {
            Ok(w) => {
                let context = context_of(f4, &days[w.clone()]);
                setups::scan_in(&bars[w.clone()], &days[w.clone()], money_floor, &context)
                    .iter()
                    .map(|h| (h.setup, h.timing))
                    .collect()
            }
            Err(_) => BTreeSet::new(),
        })
        .collect();
    let holds = |t: usize, pair: &Pair| held[t - first].contains(pair);
    // Each pair's reference: the latest judged bar holding it.
    let mut reference: BTreeMap<Pair, usize> = BTreeMap::new();
    for (k, set) in held.iter().enumerate() {
        for pair in set {
            reference.insert(*pair, first + k);
        }
    }
    // Geometry once per reference bar.
    let mut by_bar: BTreeMap<usize, Vec<Pair>> = BTreeMap::new();
    for (pair, t) in &reference {
        by_bar.entry(*t).or_default().push(*pair);
    }
    let ohlcv: Vec<Ohlcv> = ohlcv_of(bars);
    let mut judged: Vec<Judged> = Vec::new();
    for (t, pairs) in by_bar {
        let Ok(w) = windows[t - first].clone() else {
            continue;
        };
        let offset = *w.start();
        let context = context_of(f4, &days[w.clone()]);
        let geometry = scan_cached(&bars[w.clone()], &days[w], money_floor, &context);
        for pair in pairs {
            let Some(g) = geometry
                .iter()
                .find(|g| (g.hit.setup, g.hit.timing) == pair)
            else {
                continue;
            };
            let standing = standing(&g.hit, &ohlcv, t, last, cut_after(segments, t, last));
            let mut formed = t;
            while formed > first && holds(formed - 1, &pair) {
                formed -= 1;
            }
            // A run reaching an unjudged bar may have formed before it: unknown, as at `first`.
            let formed_known = formed > first && judged_at(formed - 1);
            judged.push(Judged {
                reference: t,
                pair,
                offset,
                geometry: g.clone(),
                standing,
                formed: formed_known.then_some(formed),
            });
        }
    }
    judged.sort_by(|a, b| {
        b.reference
            .cmp(&a.reference)
            .then_with(|| order(&a.pair).cmp(&order(&b.pair)))
    });
    judged.iter().map(|j| kept_of(j, last, scale)).collect()
}

/// The overlay of the kept `items` on the served bars `from..` (an item whose reference is
/// before `from` is not drawn).
fn render(
    look: &Lookback<'_>,
    items: &[KeptItem],
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
) -> Value {
    let last = look.last;
    let items: Vec<Value> = items
        .iter()
        .filter(|k| {
            last.checked_sub(k.reference_back)
                .is_some_and(|at| at >= from)
        })
        .map(|k| item(k, last, from, scale, label, false))
        .collect();
    let mut out = json!({
        "rule_version": SETUP_RULE,
        "overlay_rule": SETUPS_OVERLAY_RULE,
        "lookback": SETUP_LOOKBACK,
        "items": items,
        "last_unjudged": look.last_unjudged,
        // SB-52: a judged last bar has no cause to name.
        "last_unjudged_blank_reason": look.last_unjudged.is_none().then(last_bar_judged),
        "blank_reason": null,
    });
    mark_judged(&mut out, look.days, look.excluded_tail);
    out
}

/// Why `last_unjudged` is blank when the last bar was judged (SB-52).
fn last_bar_judged() -> Value {
    not_applicable("마지막 봉이 판정됨 — 판정하지 못한 까닭 없음")
}

/// The last bar's window of a chart's bars ([`last_bar_overlay`]), or the blank that says why it
/// is not judged.
struct LastWindow<'d> {
    bars: Vec<Bar>,
    days: &'d [i32],
    excluded_tail: usize,
    window: std::ops::RangeInclusive<usize>,
}

fn last_window<'d>(
    kernel: Result<KernelInput, String>,
    days: Option<&'d [i32]>,
    cuts: &LaneCuts<'_>,
) -> Result<LastWindow<'d>, Value> {
    let (bars, days, excluded_tail) = match inputs(Tf::D1, kernel, days) {
        Ok(inputs) => inputs,
        // The mini judges its last bar only, blank or not.
        Err(mut blank) => {
            blank["lookback"] = json!(1);
            return Err(blank);
        }
    };
    let last = bars.len() - 1;
    match window(&chart_segments(&bars, days, cuts), last) {
        Ok(window) => Ok(LastWindow {
            bars,
            days,
            excluded_tail,
            window,
        }),
        Err(why) => {
            let mut out = blank(&format!(
                "{} — 가격 기준 단절(보정 안 된 끊김)·20일 넘는 공백 뒤 봉이 60봉 이상이어야 판정(레이크·러너와 같은 기준)",
                why.code()
            ));
            out["lookback"] = json!(1);
            out["last_unjudged"] = json!(why.code());
            mark_judged(&mut out, days, excluded_tail);
            Err(out)
        }
    }
}

/// The last-bar block around its `items`.
fn last_bar_block(lw: &LastWindow<'_>, items: Vec<Value>) -> Value {
    let mut out = json!({
        "rule_version": SETUP_RULE,
        "overlay_rule": SETUPS_OVERLAY_RULE,
        "lookback": 1,
        "items": items,
        "last_unjudged": null,
        "last_unjudged_blank_reason": last_bar_judged(),
        "blank_reason": null,
    });
    mark_judged(&mut out, lw.days, lw.excluded_tail);
    out
}

/// The mini chart's `setups` (`ui.symbol_quick.v1` `mini_chart.overlays.setups`, contract §6):
/// the verdict of the last bar only — every pair it holds, `READY` — with the same item schema,
/// anchors before `from` (the first mini bar) starting at it; no run is walked, so `formed_at`
/// is null. `f4` = the instrument's adverse-filing feed, as in [`setups_overlay`]. The verdict is
/// judged here (the unit tests' reference); the quick drawer serves the batch's ([`mini_overlay`]).
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn last_bar_overlay(
    kernel: Result<KernelInput, String>,
    days: Option<&[i32]>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    cuts: &LaneCuts<'_>,
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
) -> Value {
    let lw = match last_window(kernel, days, cuts) {
        Ok(lw) => lw,
        Err(blank) => return blank,
    };
    let items = last_bar_items(&lw, money_floor, f4, from, scale, label);
    last_bar_block(&lw, items)
}

/// The last window's setups judged on the spot, drawn on the served bars.
fn last_bar_items(
    lw: &LastWindow<'_>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
) -> Vec<Value> {
    let last = lw.bars.len() - 1;
    let w = lw.window.clone();
    let offset = *w.start();
    let context = context_of(f4, &lw.days[w.clone()]);
    let mut hits: Vec<GeometryHit> =
        scan_cached(&lw.bars[w.clone()], &lw.days[w], money_floor, &context).to_vec();
    hits.sort_by_key(|g| order(&(g.hit.setup, g.hit.timing)));
    hits.into_iter()
        .map(|geometry| {
            let judged = Judged {
                reference: last,
                pair: (geometry.hit.setup, geometry.hit.timing),
                offset,
                geometry,
                standing: Standing {
                    state: Some(State::Ready),
                    at: last,
                    filled: None,
                    cause: None,
                },
                formed: None,
            };
            item(
                &kept_of(&judged, last, scale),
                last,
                from,
                scale,
                label,
                true,
            )
        })
        .collect()
}

/// An instrument's daily lane on the chart's price basis, assembled the way the chart route
/// assembles it (`assemble_daily`, `chart_basis`, the bars after the view's last cut, the kernels'
/// regular-session volume, the view's cuts, F4's feed as of the read) — what the quick drawer and
/// the premarket batch judge.
struct JudgedLane {
    market: &'static str,
    lake: std::path::PathBuf,
    all: Vec<DayBar>,
    basis: ChartBasis,
    basis_from: usize,
    scale: u8,
    all_kernel_volume: Option<Vec<Option<i64>>>,
    days: Option<Vec<i32>>,
    cuts: Option<Vec<(i32, CensorReason)>>,
    f4: Option<F4Feed>,
}

impl JudgedLane {
    /// `inst`'s lane, or the blank that says why there is none.
    fn read(
        reads: &InstrumentReads,
        inst: &Instrument,
        now_ns: i64,
        parts: &mut crate::surface_http::blocking::Parts,
    ) -> Result<JudgedLane, Value> {
        let lake = super::lake_root(reads.root());
        let market = super::market_key(inst.market);
        let Ok(listing) = super::scan(&lake, market) else {
            return Err(blank("lake 에 이 시장 일봉 파티션 없음"));
        };
        parts.mark("scan");
        let lane = super::assemble_daily(reads, &lake, market, &inst.symbol, &listing);
        parts.mark("assemble_daily");
        let mut all = lane.all;
        let (basis, _) = super::chart_basis(
            &lake,
            market,
            &inst.symbol,
            &mut all,
            &lane.bar_sources,
            &lane.months,
            false,
        );
        let basis_from = basis.overlay_from().map_or(0, |cut| {
            all.iter()
                .position(|bar| bar.day.as_str() >= cut.as_str())
                .unwrap_or(all.len())
        });
        let Some(first) = all.get(basis_from) else {
            return Err(blank("가격 기준 단절 뒤 봉 없음"));
        };
        let scale = first.row.scale;
        // The kernels' volume of the whole lane (owner decision 2026-10-12): the setups and the
        // floor read it; unreadable = every bar unknown, nothing judged.
        let all_kernel_volume: Option<Vec<Option<i64>>> = all
            .iter()
            .map(|bar| stock_analysis::time::parse_date(&bar.day).ok())
            .collect::<Option<Vec<i32>>>()
            .map(|all_days| {
                let volumes: Vec<i64> = all.iter().map(|bar| bar.row.volume).collect();
                kernel_volume(&lake, market, &inst.symbol, &all_days, &volumes, &basis)
                    .unwrap_or_else(|_| vec![None; all_days.len()])
            });
        parts.mark("basis_and_volume");
        let days: Option<Vec<i32>> = all[basis_from..]
            .iter()
            .map(|bar| stock_analysis::time::parse_date(&bar.day).ok())
            .collect();
        let cuts = basis
            .view
            .as_deref()
            .and_then(|view| view_cuts(view, &basis.days));
        let f4 = f4_feed(reads.root(), market, &inst.symbol, now_ns);
        parts.mark("f4_feed");
        Ok(JudgedLane {
            market,
            lake,
            all,
            basis,
            basis_from,
            scale,
            all_kernel_volume,
            days,
            cuts,
            f4,
        })
    }

    /// The bars on the basis.
    fn on_basis(&self) -> &[DayBar] {
        &self.all[self.basis_from..]
    }

    fn kernel(&self) -> Result<KernelInput, String> {
        let rows: Vec<Row> = self.on_basis().iter().map(|bar| bar.row).collect();
        kernel_input(
            &rows,
            self.scale,
            self.all_kernel_volume
                .as_deref()
                .map(|volumes| &volumes[self.basis_from..]),
        )
    }

    fn lane_cuts(&self) -> LaneCuts<'_> {
        match &self.cuts {
            Some(cuts) => LaneCuts::View(cuts),
            None => LaneCuts::Stored {
                kr: self.market == "KR",
            },
        }
    }
}

/// [`last_bar_overlay`]'s block drawn from the kept judgement (`kept`): its items on the last bar
/// when its last window's inputs are these bars' now, else blank with `prepared.code` and why.
#[allow(clippy::too_many_arguments)]
fn served_last_bar(
    kernel: Result<KernelInput, String>,
    days: Option<&[i32]>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    cuts: &LaneCuts<'_>,
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
    kept: &Result<Kept, String>,
) -> Value {
    let lw = match last_window(kernel, days, cuts) {
        Ok(lw) => lw,
        Err(blank) => return blank,
    };
    let digest = last_digest(&lw, money_floor, f4);
    match kept_match(kept, |k| k.last_digest.as_deref() == Some(digest.as_str())) {
        // Not kept this session, or judged on other bars (the day's bar settled since): the last
        // window judged here.
        None => {
            let items = last_bar_items(&lw, money_floor, f4, from, scale, label);
            let mut out = last_bar_block(&lw, items);
            out["prepared"] = on_spot_note();
            out
        }
        Some(held) => {
            let last = lw.bars.len() - 1;
            let items: Vec<Value> = held
                .setups
                .items
                .iter()
                .filter(|k| k.reference_back == 0)
                .map(|k| item(k, last, from, scale, label, true))
                .collect();
            let mut out = last_bar_block(&lw, items);
            out["prepared"] = held.note();
            out
        }
    }
}

/// The quick drawer's mini chart `setups` (`ui.symbol_quick.v1` `mini_chart.overlays.setups`,
/// contract §6): the lane assembled as the chart route assembles it ([`JudgedLane`]), the last
/// `mini_bars` bars served, and the last bar's verdict as kept this session ([`kept_now`]) when
/// its last window's inputs are the lane's now, else judged here ([`last_bar_overlay`]'s shape). The drawer draws setups only, so the rest of the overlay set is not computed;
/// `runner` stays null (the drawer's runner block states the instrument's candidates).
pub(crate) fn mini_overlay(
    reads: &InstrumentReads,
    config: &RuntimeConfig,
    inst: &Instrument,
    mini_bars: usize,
    now_ns: i64,
) -> Value {
    // Each reader's share of a slow quick view (`blocking::Parts`).
    let mut parts = crate::surface_http::blocking::Parts::new(
        "setups.mini_overlay",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let lane = match JudgedLane::read(reads, inst, now_ns, &mut parts) {
        Ok(lane) => lane,
        Err(blank) => return blank,
    };
    let kept = kept_now(reads, inst, now_ns);
    parts.mark("kept_setups");
    let n = lane.on_basis().len();
    let from = n.saturating_sub(mini_bars);
    let labels: Vec<String> = lane.on_basis()[from..]
        .iter()
        .map(|bar| bar.day.clone())
        .collect();
    let label = |i: usize| super::label_at(&labels, from, i);
    let mut block = served_last_bar(
        lane.kernel(),
        lane.days.as_deref(),
        setup_money_floor(lane.market),
        lane.f4.as_ref(),
        &lane.lane_cuts(),
        from,
        lane.scale,
        &label,
        &kept,
    );
    parts.mark("overlay");
    mark_lake(
        &mut block,
        &lane.basis,
        &lane.all,
        market_id(lane.market),
        &lane.lake,
        &inst.symbol,
    );
    parts.mark("mark_lake");
    let gate = runner_gate_of(config, inst);
    parts.mark("runner_gate");
    finish_eligibility(&mut block, &universe(config, inst), &gate);
    parts.mark("eligibility");
    block
}

// ── the judgement kept for the session (FIX-1025 E12) ──────────────────────────────

/// The setups judgement of one instrument kept for the session (`prepared` kind `SETUPS`,
/// FIX-1025 E12; 정민님 2026-10-25 "요청 들어올 때 그 종목만"): the chart's lookback judged on the
/// first request of the session, every pair at its reference ([`KeptItem`]), and the digests of
/// the inputs it read — the chart route and the quick drawer draw it while the bars and the judge's
/// inputs they hold now are the same ([`judged_digest`]), else judge on the spot.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct KeptSetups {
    rule: String,
    overlay_rule: String,
    /// Every lookback window's inputs and the bars after them ([`judged_digest`]).
    digest: String,
    /// The last bar's window only (the quick drawer's verdict); `None` = the last bar not judged.
    last_digest: Option<String>,
    /// The last judged bar's session (`YYYY-MM-DD`).
    judged_through: Option<String>,
    items: Vec<KeptItem>,
}

/// A kept judgement as read, with its instants (`run_started_at_us = 0` = kept on a request).
#[derive(Clone, Debug)]
pub(crate) struct Kept {
    setups: KeptSetups,
    computed_at_us: i64,
    run_started_at_us: i64,
}

impl Kept {
    /// The served block's `prepared` note.
    fn note(&self) -> Value {
        let at = |us: i64| {
            chrono::DateTime::<chrono::Utc>::from_timestamp_micros(us).map_or(Value::Null, |at| {
                json!(at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
            })
        };
        let batch = self.run_started_at_us != 0;
        json!({
            "basis": if batch {
                crate::surface_http::prepared::PREMARKET_BATCH
            } else {
                crate::surface_http::prepared::ON_REQUEST
            },
            "rule": crate::surface_http::prepared::PREPARED_RULE,
            "computed_at": at(self.computed_at_us),
            "run_started_at": if batch { at(self.run_started_at_us) } else { Value::Null },
        })
    }
}

/// The note of a judgement made on the spot (nothing kept matched the bars).
fn on_spot_note() -> Value {
    let at = wall_ns().and_then(|ns| {
        chrono::DateTime::<chrono::Utc>::from_timestamp_micros(ns / 1_000)
            .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Micros, true))
    });
    json!({
        "basis": crate::surface_http::prepared::ON_REQUEST,
        "rule": crate::surface_http::prepared::PREPARED_RULE,
        "computed_at": at,
        "run_started_at": null,
    })
}

/// Where a chart's `setups` come from.
#[derive(Clone, Debug)]
pub(crate) enum SetupsSource {
    /// Judged here — the warm's own pass and the unit tests.
    Judge,
    /// The judgement kept this session ([`kept_now`]), or why none, in words — judged here when it
    /// is not there or its inputs are not the bars' now.
    Kept(Result<Kept, String>),
}

/// The judgement of `inst` kept this session: the stored one when it was judged in the market's
/// session of `now_ns` under today's rules, else judged now ([`kept_for`]) and kept for the session
/// — kept only when the daily index was read whole (a partial-history judgement is never kept).
pub(crate) fn kept_now(
    reads: &InstrumentReads,
    inst: &Instrument,
    now_ns: i64,
) -> Result<Kept, String> {
    use crate::surface_http::prepared::{self, Kind};
    let now_us = now_ns / 1_000;
    if let Ok(Some(stored)) = prepared::read(reads.root(), inst.market, &inst.symbol, Kind::Setups)
        && prepared::same_session(inst.market, stored.computed_at_us, now_us)
        && let Ok(setups) = serde_json::from_value::<KeptSetups>(stored.data)
        && setups.rule == SETUP_RULE
        && setups.overlay_rule == SETUPS_OVERLAY_RULE
    {
        return Ok(Kept {
            setups,
            computed_at_us: stored.computed_at_us,
            run_started_at_us: stored.run_started_at_us,
        });
    }
    let whole = super::d1_whole(reads, inst.market);
    let setups = kept_for(reads, inst, now_ns)?.ok_or_else(|| {
        "판정할 일봉이 없음 — 이 종목의 레이크 일봉이 판정 창보다 짧거나 없음".to_owned()
    })?;
    if whole.is_ok()
        && let Err(why) = serde_json::to_value(&setups)
            .map_err(|error| error.to_string())
            .and_then(|data| {
                prepared::store(
                    reads.root(),
                    inst.market,
                    &inst.symbol,
                    Kind::Setups,
                    &data,
                    &[],
                    now_us,
                )
            })
    {
        eprintln!(
            "stock-surface: {}:{} 차트 셋업을 보관하지 못함 — {why}",
            inst.market, inst.symbol
        );
    }
    Ok(Kept {
        setups,
        computed_at_us: now_us,
        run_started_at_us: 0,
    })
}

/// The kept judgement when its rules are today's and `same` holds for it.
fn kept_match(kept: &Result<Kept, String>, same: impl Fn(&KeptSetups) -> bool) -> Option<&Kept> {
    kept.as_ref().ok().filter(|held| {
        held.setups.rule == SETUP_RULE
            && held.setups.overlay_rule == SETUPS_OVERLAY_RULE
            && same(&held.setups)
    })
}

/// A `std::hash::Hasher` into SHA-256 — the digest is the same in the batch's process and the
/// desk's whatever the build's `DefaultHasher` seeds.
struct Sha(sha2::Sha256);

impl std::hash::Hasher for Sha {
    fn finish(&self) -> u64 {
        0
    }

    fn write(&mut self, bytes: &[u8]) {
        sha2::Digest::update(&mut self.0, bytes);
    }
}

/// The digest of what judging the windows `windows` (`(t, window or why not)`) of `bars` (`days`,
/// last judged bar `bars.len() − 1`) reads — every window's bars, days and judge's context (F4's
/// adverse days, the quality gate), the money floor, the rules, the excluded tail — plus the bars
/// `track` the states are tracked on. Positions are counted back from the last bar, so two slices
/// of one lane that end at the same bar give the same digest.
fn judged_digest<'w>(
    bars: &[Bar],
    days: &[i32],
    excluded_tail: usize,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    windows: impl Iterator<Item = (usize, Result<&'w std::ops::RangeInclusive<usize>, String>)>,
    track: Option<std::ops::RangeInclusive<usize>>,
) -> String {
    use std::hash::Hash;
    let mut h = Sha(<sha2::Sha256 as sha2::Digest>::new());
    let last = bars.len() - 1;
    SETUP_RULE.hash(&mut h);
    SETUPS_OVERLAY_RULE.hash(&mut h);
    money_floor.map(f64::to_bits).hash(&mut h);
    excluded_tail.hash(&mut h);
    for (t, w) in windows {
        (last - t).hash(&mut h);
        match w {
            Ok(w) => {
                0_u8.hash(&mut h);
                (last - *w.start()).hash(&mut h);
                bars[w.clone()].hash(&mut h);
                days[w.clone()].hash(&mut h);
                let context = context_of(f4, &days[w.clone()]);
                context.adverse_days.hash(&mut h);
                context.quality_ok.hash(&mut h);
            }
            Err(code) => {
                1_u8.hash(&mut h);
                code.hash(&mut h);
            }
        }
    }
    if let Some(track) = track {
        bars[track.clone()].hash(&mut h);
        days[track].hash(&mut h);
    }
    hex::encode(sha2::Digest::finalize(h.0))
}

/// [`judged_digest`] of a chart's whole lookback.
fn lookback_digest(look: &Lookback<'_>, money_floor: Option<f64>, f4: Option<&F4Feed>) -> String {
    judged_digest(
        &look.bars,
        look.days,
        look.excluded_tail,
        money_floor,
        f4,
        look.windows
            .iter()
            .enumerate()
            .map(|(k, w)| (look.first + k, w.as_ref().map_err(SetupsUnjudged::code))),
        Some(look.first..=look.last),
    )
}

/// [`judged_digest`] of the last bar's window alone (the quick drawer's verdict).
fn last_digest(lw: &LastWindow<'_>, money_floor: Option<f64>, f4: Option<&F4Feed>) -> String {
    judged_digest(
        &lw.bars,
        lw.days,
        lw.excluded_tail,
        money_floor,
        f4,
        std::iter::once((lw.bars.len() - 1, Ok(&lw.window))),
        None,
    )
}

/// The chart route's `setups` ([`setups_overlay`]'s inputs): judged here for
/// [`SetupsSource::Judge`]; for [`SetupsSource::Kept`] the kept items drawn on the served bars
/// when its digest is the chart's now, else judged here (the same items judging in place draws).
#[allow(clippy::too_many_arguments)]
pub(crate) fn chart_setups(
    tf: Tf,
    kernel: Result<KernelInput, String>,
    days: Option<&[i32]>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    cuts: &LaneCuts<'_>,
    from: usize,
    scale: u8,
    label: &dyn Fn(usize) -> Value,
    source: &SetupsSource,
) -> Value {
    let SetupsSource::Kept(kept) = source else {
        return setups_overlay(tf, kernel, days, money_floor, f4, cuts, from, scale, label);
    };
    let look = match lookback(tf, kernel, days, cuts) {
        Ok(look) => look,
        Err(blank) => return blank,
    };
    let digest = lookback_digest(&look, money_floor, f4);
    match kept_match(kept, |k| k.digest == digest) {
        Some(held) => {
            let mut out = render(&look, &held.setups.items, from, scale, label);
            out["prepared"] = held.note();
            out
        }
        None => {
            let items = judge(&look, money_floor, f4, scale);
            let mut out = render(&look, &items, from, scale, label);
            out["prepared"] = on_spot_note();
            out
        }
    }
}

/// The setups judgement of `inst` to keep (FIX-1025 E12): its lane as the chart assembles it
/// ([`JudgedLane`]) judged over the lookback, with the digests the chart and the drawer compare.
/// `Ok(None)` = nothing to judge (no bars, none the kernel can read, no lookback bar judged) — the
/// chart states that blank from the bars alone.
pub(crate) fn kept_for(
    reads: &InstrumentReads,
    inst: &Instrument,
    now_ns: i64,
) -> Result<Option<KeptSetups>, String> {
    let mut parts = crate::surface_http::blocking::Parts::new(
        "setups.kept_for",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let Ok(lane) = JudgedLane::read(reads, inst, now_ns, &mut parts) else {
        return Ok(None);
    };
    let Ok(look) = lookback(
        Tf::D1,
        lane.kernel(),
        lane.days.as_deref(),
        &lane.lane_cuts(),
    ) else {
        return Ok(None);
    };
    let kept = keep(
        &look,
        setup_money_floor(lane.market),
        lane.f4.as_ref(),
        lane.scale,
    );
    parts.mark("judge");
    Ok(Some(kept))
}

/// `look` judged and kept, with its digests ([`KeptSetups`]).
fn keep(
    look: &Lookback<'_>,
    money_floor: Option<f64>,
    f4: Option<&F4Feed>,
    scale: u8,
) -> KeptSetups {
    let items = judge(look, money_floor, f4, scale);
    let last_digest = look.windows.last().and_then(|w| w.as_ref().ok()).map(|w| {
        judged_digest(
            &look.bars,
            look.days,
            look.excluded_tail,
            money_floor,
            f4,
            std::iter::once((look.last, Ok(w))),
            None,
        )
    });
    KeptSetups {
        rule: SETUP_RULE.to_owned(),
        overlay_rule: SETUPS_OVERLAY_RULE.to_owned(),
        digest: lookback_digest(look, money_floor, f4),
        last_digest,
        judged_through: look
            .days
            .last()
            .and_then(|day| stock_analysis::time::date_of(*day))
            .map(|date| date.to_string()),
        items,
    }
}

// ── the shared last-bar verdict (the desk pattern scenario, lead 46 2026-10-13) ──────

/// Verdicts kept by their input (`scan_cached`): the chart overlays and the desk pattern scenario
/// (`surface_http::desk_pattern`) judge the same window once (lead 46 2026-10-13: never twice).
const SCAN_CACHE_CAP: usize = 512;

fn scan_cache() -> &'static std::sync::Mutex<BTreeMap<u64, std::sync::Arc<Vec<GeometryHit>>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<BTreeMap<u64, std::sync::Arc<Vec<GeometryHit>>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()))
}

/// `setups::scan_with_geometry_in` of one window, kept by a digest of its every input (the bars,
/// their days, the floor, the judge's context — F4's adverse days, `None` and an empty list apart,
/// and the quality gate) — the same input is judged once whichever route asks; a full cache is
/// emptied (verdicts are cheap to remake, never stale: the key is the input itself).
pub(crate) fn scan_cached(
    bars: &[Bar],
    days: &[i32],
    money_floor: Option<f64>,
    extra: &ScanContext<'_>,
) -> std::sync::Arc<Vec<GeometryHit>> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    SETUP_RULE.hash(&mut hasher);
    bars.hash(&mut hasher);
    days.hash(&mut hasher);
    money_floor.map(f64::to_bits).hash(&mut hasher);
    extra.adverse_days.hash(&mut hasher);
    extra.quality_ok.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(cache) = scan_cache().lock()
        && let Some(held) = cache.get(&key)
    {
        return held.clone();
    }
    let hits = std::sync::Arc::new(setups::scan_with_geometry_in(
        bars,
        days,
        money_floor,
        extra,
    ));
    if let Ok(mut cache) = scan_cache().lock() {
        if cache.len() >= SCAN_CACHE_CAP {
            cache.clear();
        }
        cache.insert(key, hits.clone());
    }
    hits
}

/// The last bar's verdict of an instrument's daily lane, assembled as the chart judges it
/// ([`mini_overlay`]'s steps: the lake lane, the view's price basis and last cut, the kernels'
/// regular-session volume, the market's money floor, F4's feed): the kernel bars and their days
/// of the judged window, the feed and the hits, in the kernel's order.
pub(crate) struct LastBarScan {
    /// The judged window's kernel bars (the last is the judged bar).
    pub bars: Vec<Bar>,
    /// Their session dates (days since the epoch).
    pub days: Vec<i32>,
    /// The lane's trailing bars after the judged bar left out because their regular-session
    /// volume is not known yet ([`KernelInput::excluded_tail`]; 0 = the judged bar is the lane's
    /// last).
    pub excluded_tail: usize,
    /// F4's adverse-filing feed the verdict read ([`f4_feed`]); `None` = none.
    pub f4: Option<F4Feed>,
    /// The verdict ([`scan_cached`]).
    pub hits: std::sync::Arc<Vec<GeometryHit>>,
}

impl LastBarScan {
    /// The judge's context of the judged window (F4's, [`F4Feed::context`]; nothing beyond the
    /// bars without a feed) — what any further judgement of the window reads.
    pub(crate) fn context(&self) -> ScanContext<'_> {
        context_of(self.f4.as_ref(), &self.days)
    }
}

/// [`LastBarScan`] of `inst` with F4's feed as of `now_ns` ([`f4_feed`]), or why there is none:
/// `(code, number, text)` — `D1_HISTORY_SHORT` (number = the bars held), `NO_LAKE_D1`,
/// `KERNEL_INPUT` (the kernel cannot read the bars). The judged bar is the last with a known
/// regular-session volume ([`kernel_input`]; the bars after it = `excluded_tail`).
pub(crate) fn last_bar_scan(
    reads: &InstrumentReads,
    inst: &Instrument,
    now_ns: i64,
) -> Result<LastBarScan, (&'static str, i64, String)> {
    let lake = super::lake_root(reads.root());
    let market = super::market_key(inst.market);
    let Ok(listing) = super::scan(&lake, market) else {
        return Err((
            "NO_LAKE_D1",
            1,
            "lake 에 이 시장 일봉 파티션 없음".to_owned(),
        ));
    };
    // The verdict's window read whole (11-02: a cold index judged one month — every AI bundle's
    // `BARS_SHORT_FOR_SETUP:20/60`); a month that still cannot be read is the verdict's cause, never
    // a short history.
    let lane = super::assemble_window(reads, &lake, market, &inst.symbol, &listing);
    if !lane.pending.is_empty() {
        return Err((
            "DESK_D1_MONTHS_NOT_READ",
            i64::try_from(lane.pending.len()).unwrap_or(i64::MAX),
            format!(
                "일봉 월 {} 을 지금 읽지 못해 판정하지 않음 (판정 창 {}개월)",
                lane.pending.join(", "),
                super::VERDICT_MONTHS
            ),
        ));
    }
    let mut all = lane.all;
    let (basis, _) = super::chart_basis(
        &lake,
        market,
        &inst.symbol,
        &mut all,
        &lane.bar_sources,
        &lane.months,
        false,
    );
    let basis_from = basis.overlay_from().map_or(0, |cut| {
        all.iter()
            .position(|bar| bar.day.as_str() >= cut.as_str())
            .unwrap_or(all.len())
    });
    let on_basis = &all[basis_from..];
    let Some(first) = on_basis.first() else {
        return Err((
            "D1_HISTORY_SHORT",
            0,
            "가격 기준 단절 뒤 봉 없음".to_owned(),
        ));
    };
    let scale = first.row.scale;
    let all_kernel_volume: Option<Vec<Option<i64>>> = all
        .iter()
        .map(|bar| stock_analysis::time::parse_date(&bar.day).ok())
        .collect::<Option<Vec<i32>>>()
        .map(|all_days| {
            let volumes: Vec<i64> = all.iter().map(|bar| bar.row.volume).collect();
            kernel_volume(&lake, market, &inst.symbol, &all_days, &volumes, &basis)
                .unwrap_or_else(|_| vec![None; all_days.len()])
        });
    let rows: Vec<Row> = on_basis.iter().map(|bar| bar.row).collect();
    let Some(days) = on_basis
        .iter()
        .map(|bar| stock_analysis::time::parse_date(&bar.day).ok())
        .collect::<Option<Vec<i32>>>()
    else {
        return Err((
            "KERNEL_INPUT",
            1,
            "거래일을 해석할 수 없는 봉이 있어 셋업을 판정하지 않음".to_owned(),
        ));
    };
    let KernelInput {
        bars,
        excluded_tail,
    } = kernel_input(
        &rows,
        scale,
        all_kernel_volume
            .as_deref()
            .map(|volumes| &volumes[basis_from..]),
    )
    .map_err(|why| ("KERNEL_INPUT", 1, why))?;
    // The judged bars' days: the trailing bars without a regular-session volume are left out.
    let days = &days[..bars.len()];
    let cuts = basis
        .view
        .as_deref()
        .and_then(|view| view_cuts(view, &basis.days));
    let cuts = match &cuts {
        Some(cuts) => LaneCuts::View(cuts),
        None => LaneCuts::Stored { kr: market == "KR" },
    };
    let w = window(&chart_segments(&bars, days, &cuts), bars.len() - 1).map_err(|why| {
        let bars = match why {
            SetupsUnjudged::BarsShort { bars }
            | SetupsUnjudged::PriceBreakUnadjusted { bars }
            | SetupsUnjudged::SessionGap { bars } => bars,
            SetupsUnjudged::HorizonCut => 0,
        };
        (
            "D1_HISTORY_SHORT",
            i64::try_from(bars).unwrap_or(i64::MAX),
            format!(
                "{} — 가격 기준 단절(보정 안 된 끊김)·20일 넘는 공백 뒤 봉이 60봉 이상이어야 판정(레이크·러너와 같은 기준)",
                why.code()
            ),
        )
    })?;
    let f4 = f4_feed(reads.root(), market, &inst.symbol, now_ns);
    let hits = scan_cached(
        &bars[w.clone()],
        &days[w.clone()],
        setup_money_floor(market),
        &context_of(f4.as_ref(), &days[w.clone()]),
    );
    Ok(LastBarScan {
        bars: bars[w.clone()].to_vec(),
        days: days[w].to_vec(),
        excluded_tail,
        f4,
        hits,
    })
}

// ── F4's adverse-filing feed (module doc, "F4's feed") ─────────────────────────────

/// One instrument's F4 feed: the market's adverse-filing feed as the lake's `setup-facts` reads it
/// (`scan_setups::adverse_feeds` — KR the DART list, US the SEC filings list; no quality gate)
/// and the instrument's lane id in it (`Instrument::symbol`, the key the lake's bars use).
#[derive(Clone, Debug)]
pub(crate) struct F4Feed {
    /// The feed (this instrument's entries).
    pub feeds: std::sync::Arc<ScanFeeds>,
    /// The lane id.
    pub id: String,
}

impl F4Feed {
    /// The judge's context at the last session of `days` (`ScanFeeds::context`, the lake's and the
    /// runner's `f4_context`): the adverse days when the feed is complete over the F4 window
    /// before it, else none — `EVENTS_UNSTATED`, never "no filing".
    pub(crate) fn context(&self, days: &[i32]) -> ScanContext<'_> {
        self.feeds.context(&self.id, days)
    }
}

/// The judge's context of a window whose session dates are `days`: `f4`'s, or nothing beyond the
/// bars without a feed.
fn context_of<'a>(f4: Option<&'a F4Feed>, days: &[i32]) -> ScanContext<'a> {
    f4.map_or(ScanContext::NONE, |feed| feed.context(days))
}

/// F4's feed of `symbol` in `market` as of `now_ns` ([`F4Feed`]), read below the repo `root`
/// (`data/lake/analysis`, the lake's `setup-facts` input) on every call. The market's list is
/// decoded once per committed generation and its book built once per cutoff signature
/// (`stock_analysis::screen_sources::read_dart_shared` · `read_sec_shared`), so each call answers
/// what a fresh read would without decoding the whole market's list again (2026-10-29: 492 ms KR,
/// 20.7 s US cold, three calls a page). `None` = no feed: the clock or a partition could not be
/// read (logged), and F4 is absent `EVENTS_UNSTATED`, as with a feed that does not cover the
/// window.
pub(crate) fn f4_feed(root: &Path, market: &str, symbol: &str, now_ns: i64) -> Option<F4Feed> {
    let market = super::market_key(market);
    let clock = match Clock::new(market, None, now_ns) {
        Ok(clock) => clock,
        Err(error) => {
            eprintln!(
                "stock-surface: F4 adverse feed {market}:{symbol} has no clock — {error} (F4 EVENTS_UNSTATED)"
            );
            return None;
        }
    };
    let read = adverse_feeds(
        &root.join("data").join(stock_analysis::ANALYSIS_LAKE),
        market_id(market),
        std::iter::once(symbol),
        clock,
    );
    let feeds = match read {
        Ok(feeds) => Some(std::sync::Arc::new(feeds)),
        Err(error) => {
            eprintln!(
                "stock-surface: F4 adverse feed {market}:{symbol} unreadable — {error} (F4 EVENTS_UNSTATED)"
            );
            None
        }
    };
    feeds.map(|feeds| F4Feed {
        feeds,
        id: symbol.to_owned(),
    })
}

/// The wall clock (UTC ns): the instant the chart route reads F4's feed as of (`None` before the
/// epoch or past `i64`).
pub(crate) fn wall_ns() -> Option<i64> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
}

// ── runner eligibility (module doc, "Eligibility") ──────────────────────────────

/// No deployment names a runner instrument for the symbol.
pub const OUTSIDE_RUNNER_UNIVERSE: &str = "OUTSIDE_RUNNER_UNIVERSE";
/// A block's `lake_listing`: the lane's last session clears the setup facts' floor.
pub const LISTED: &str = "LISTED";
/// A block's `lake_listing`: the lane's last session is under the setup facts' floor — the lake
/// scan does not publish it (not a runner gate).
pub const BELOW_LIQUIDITY_FLOOR: &str = "BELOW_LIQUIDITY_FLOOR";
/// Every gate known and none excludes.
pub const ELIGIBLE: &str = "ELIGIBLE";
/// The verdict is not candidate-shaped: the runner discovers only READY pairs within reach that are
/// not observe-only (STR-31 §1, `SetupFired::candidate_shaped`), so it will not act on this one.
pub const NOT_CANDIDATE_SHAPED: &str = "NOT_CANDIDATE_SHAPED";

/// The lake's two gates on the chart's view of the whole lane (`basis`, aligned with `lane`):
/// its segments — or why the view cannot tell — and whether the last session clears the facts'
/// floor on their basis (`official`, [`lane_turnover`]) — or why that cannot be told (the
/// official value not ready: its cause code and what was read).
fn lake_gates(
    basis: &ChartBasis,
    lane: &[DayBar],
    market: MarketId,
    official: impl FnOnce() -> Result<TurnoverReading, String>,
) -> Result<(Vec<Segment>, Result<bool, String>), String> {
    let view = basis
        .view
        .as_deref()
        .ok_or_else(|| "가격 기준 뷰를 만들지 못함 — 연속성·하한 판정 불가".to_string())?;
    if view.bars.len() != lane.len() || lane.is_empty() {
        return Err("가격 기준 뷰와 일봉 목록이 맞지 않음 — 판정 불가".to_string());
    }
    let last = lane.len() - 1;
    let row = lane[last].row;
    let close = as_traded_close(
        row.close as f64 / 10f64.powi(i32::from(row.scale)),
        view.bars[last].multiplier,
    );
    let over = official().and_then(|reading| {
        let mean = reading.mean.ok_or_else(|| {
            format!(
                "{} — 최근 {GATE_TURNOVER_SESSIONS}봉 중 공식 거래대금 {}봉(판정 하한 \
                 {GATE_TURNOVER_MIN_SESSIONS}봉), 공식 거래대금 없는 체결 봉 {} — 하한(공식 \
                 거래대금 평균) 판정 안 함",
                reading.not_ready_code().unwrap_or_default(),
                reading.known,
                reading.not_official
            )
        })?;
        Ok(over_floor(
            close,
            mean,
            FACTS_MIN_PRICE,
            facts_floor(market),
        ))
    });
    Ok((view.segments(DEFAULT_GAP_DAYS), over))
}

/// The lake's continuity gate of every item of a `setups` block, at its verdict (`judged_at`),
/// and the block's `lake_listing` (the floor) — or why the view cannot tell. The universe and
/// `ELIGIBLE` come after ([`finish_eligibility`]).
fn mark_lake(
    block: &mut Value,
    basis: &ChartBasis,
    lane: &[DayBar],
    market: MarketId,
    lake: &std::path::Path,
    symbol: &str,
) {
    if !block["items"].is_array() {
        return;
    }
    let gates = lake_gates(basis, lane, market, || {
        lane_turnover(lake, market, symbol, lane)
    });
    match &gates {
        Ok((_, Ok(over))) => {
            block["lake_listing"] = json!(if *over { LISTED } else { BELOW_LIQUIDITY_FLOOR });
            block["lake_listing_blank_reason"] = Value::Null;
        }
        Ok((_, Err(why))) => {
            block["lake_listing"] = Value::Null;
            block["lake_listing_blank_reason"] = json!(why);
        }
        Err(why) => {
            block["lake_listing"] = Value::Null;
            block["lake_listing_blank_reason"] = json!(why);
        }
    }
    let Some(items) = block.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items.iter_mut() {
        let at = item["judged_at"]
            .as_str()
            .and_then(|day| lane.binary_search_by(|bar| bar.day.as_str().cmp(day)).ok());
        let (codes, reason): (Vec<&str>, Option<String>) = match (&gates, at) {
            (Ok((segments, _)), Some(t)) => {
                let mut codes = Vec::new();
                // The scan's own rule, at horizon 0 (`judge_window`).
                if let Err(why) = judge_window(segments, t, 0, lane.len()) {
                    codes.push(why.kind());
                }
                (codes, None)
            }
            (Err(why), _) => (Vec::new(), Some(why.clone())),
            (Ok(_), None) => (
                Vec::new(),
                Some("판정 봉이 일봉 목록에 없음 — 판정 불가".to_string()),
            ),
        };
        item["eligibility"] = json!(codes);
        item["eligibility_blank_reason"] = json!(reason);
    }
}

/// Whether a deployment names a runner instrument for the symbol, or why that is unknown.
fn universe(config: &RuntimeConfig, inst: &Instrument) -> Result<bool, String> {
    if !config.configured() {
        return Err("러너 상태 폴더가 지정되지 않음 — 러너 유니버스 판정 불가".to_string());
    }
    universe_in(&InstrumentMap::load_cached(&config.shadow_configs), inst)
}

fn universe_in(instruments: &InstrumentMap, inst: &Instrument) -> Result<bool, String> {
    universe_of(instruments, inst.market, &inst.symbol)
}

/// Whether the deployments' instrument map names a runner instrument for `market` `symbol`, or
/// why that is unknown (the chart's items and the setups screen's rows).
pub(crate) fn universe_of(
    instruments: &InstrumentMap,
    market: &str,
    symbol: &str,
) -> Result<bool, String> {
    if !instruments.configured() {
        return Err("배포 설정(--shadow-config) 없음 — 러너 유니버스 판정 불가".to_string());
    }
    Ok(!instruments.ids_of(market, symbol).is_empty())
}

/// The runner's recorded gate of one item or row at its verdict's day: `(runner_gate,
/// runner_gate_blank_reason)` ([`GateBook::judge`]).
pub(crate) type GateAt<'a> = &'a dyn Fn(Option<&str>) -> (Value, Option<String>);

/// The runner's recorded gate of `inst` by verdict day (`judged_at`, `YYYY-MM-DD`), read once from
/// the deployments' rows of the instrument ([`GateBook::load_for`]).
fn runner_gate_of(
    config: &RuntimeConfig,
    inst: &Instrument,
) -> impl Fn(Option<&str>) -> (Value, Option<String>) + use<> {
    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX));
    let ids = if config.configured() {
        InstrumentMap::load_cached(&config.shadow_configs).ids_of(inst.market, &inst.symbol)
    } else {
        Vec::new()
    };
    let book = GateBook::load_for(config, now_ns, inst.market, &ids);
    let market = inst.market.to_string();
    move |day: Option<&str>| match day.and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) {
        Some(day) => book.judge(&market, &ids, day),
        None => (
            Value::Null,
            Some("판정 봉 날짜를 읽지 못함 — 러너 관문 결과를 잇지 않음".to_string()),
        ),
    }
}

/// The eligibility of one item or row (module doc, "Eligibility" and "The runner's recorded
/// gate"): `codes` / `reasons` = the lake's gates already stated, `lake_known` = none of them
/// unknown; the runner's recorded gate ([`RUNNER_GATE_EXCLUDED`]) first, the universe next, the
/// lake's after; `ELIGIBLE` only when every gate is known, none excludes and the runner's gate
/// admitted the instrument at the verdict's session. Returns the codes and the joined reasons.
pub(crate) fn runner_eligibility(
    mut codes: Vec<String>,
    mut reasons: Vec<String>,
    lake_known: bool,
    universe: &Result<bool, String>,
    gate: &Value,
    gate_blank: Option<&str>,
    shaped: Option<bool>,
) -> (Vec<String>, Option<String>) {
    let (excluded, admitted, gate_reason) = gate_terms(gate, gate_blank);
    match shaped {
        Some(true) => {}
        Some(false) => codes.push(NOT_CANDIDATE_SHAPED.to_owned()),
        None => reasons.push(
            "REASON_NOT_RECORDED: 항목에 shaped(후보 모양 — READY·도달 범위) 값 없음".to_owned(),
        ),
    }
    match universe {
        Ok(false) => codes.insert(0, OUTSIDE_RUNNER_UNIVERSE.to_owned()),
        Ok(true) => reasons.extend(gate_reason),
        Err(why) => reasons.push(why.clone()),
    }
    if excluded {
        codes.insert(0, RUNNER_GATE_EXCLUDED.to_owned());
    }
    if codes.is_empty() && lake_known && universe.is_ok() && admitted && shaped == Some(true) {
        codes.push(ELIGIBLE.to_owned());
    }
    (codes, (!reasons.is_empty()).then(|| reasons.join(" · ")))
}

/// The final codes of every item (module doc, "Eligibility"): [`runner_eligibility`] at each
/// item's verdict day, the item's `runner_gate` beside them.
fn finish_eligibility(block: &mut Value, universe: &Result<bool, String>, gate: GateAt<'_>) {
    let Some(items) = block.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items.iter_mut() {
        let lake_known =
            item["eligibility"].is_array() && item["eligibility_blank_reason"].is_null();
        let codes: Vec<String> = item["eligibility"]
            .as_array()
            .map(|codes| {
                codes
                    .iter()
                    .filter_map(|c| c.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let reasons: Vec<String> = item["eligibility_blank_reason"]
            .as_str()
            .map(|r| vec![r.to_owned()])
            .unwrap_or_default();
        let (runner_gate, gate_blank) = gate(item["judged_at"].as_str());
        let (codes, reason) = runner_eligibility(
            codes,
            reasons,
            lake_known,
            universe,
            &runner_gate,
            gate_blank.as_deref(),
            item["shaped"].as_bool(),
        );
        item["runner_gate"] = runner_gate;
        item["runner_gate_blank_reason"] = json!(gate_blank);
        item["eligibility"] = json!(codes);
        item["eligibility_blank_reason"] = json!(reason);
    }
}

/// The chart route's lake gates (contract v1.9, the one line after `completed_overlays_on`): the
/// view the served bars are, built once (`basis`), and the lane up to the page's last bar; `lake`
/// and `symbol` name the official values the floor reads beside the bars (SB-70).
pub(super) fn mark_eligibility(
    overlays: &mut Value,
    basis: &ChartBasis,
    lane: &[DayBar],
    market: &str,
    lake: &std::path::Path,
    symbol: &str,
) {
    if let Some(block) = overlays.get_mut("setups") {
        mark_lake(block, basis, lane, market_id(market), lake, symbol);
    }
}

// ── the runner join (contract v1.8: the chart route, after `read_tf_page`) ─────

/// Candidates read per instrument and deployment for the join (newest first).
const JOIN_CANDIDATES: usize = 50;

/// The pair a candidate's structural scope names, when a setup rule owns it (the chart join and
/// the setups screen's).
pub(crate) fn pair_of(candidate: &Candidate) -> Option<Pair> {
    let scope = candidate.record.id.structural_scope();
    DiscoveryRule::ALL
        .iter()
        .find_map(|rule| rule.pair_of_scope(scope))
}

/// A drawn level put on the market tick the way the setup factory puts a fact's
/// (`factory.rs` `on_lane_tick`): the statistic at six decimals (the fact's precision), rounded
/// to the market tick in `mode`, on `lane` (the scenario price's scale).
fn on_tick(market: MarketId, value: f64, mode: RoundMode, lane: u8) -> Option<Price> {
    let raw = (value * 1e6).round();
    if !raw.is_finite() || raw.abs() >= 9.0e18 {
        return None;
    }
    let price: Price = Fixed::new(raw as i64, 6).ok()?;
    let work = price.normalize_to(lane.max(6)).ok()?;
    round_to_market_tick(market, work, mode)
        .ok()?
        .normalize_to(lane)
        .ok()
}

/// The drawn E against the candidate's scenario — the same verdict (module doc, "Runner join":
/// X is the V2 factory's, not compared); `None` when the candidate has no scenario or the drawn E
/// cannot be put on the tick.
fn chart_matches(
    item: &Value,
    candidate: &Candidate,
    timing: Timing,
    market: MarketId,
) -> Option<bool> {
    let scenario = candidate.record.scenario.as_ref()?;
    let entry = scenario.coordinates().entry();
    let mode = if timing == Timing::LimitAtLine {
        RoundMode::Down
    } else {
        RoundMode::Up
    };
    let e = on_tick(market, item["entry"].as_f64()?, mode, entry.scale())?;
    Some(e.raw() == entry.raw())
}

/// `runner.levels_blank_reason`: the candidate has no scenario yet (OBSERVING), so no prices.
pub const SCENARIO_NOT_BUILT: &str = "SCENARIO_NOT_BUILT";

/// The runner's candidate as the desk shows it beside a lake verdict (the chart's items and the
/// setups screen's rows): ids, states and the scenario's prices as the runner froze them (on the
/// tick, decimal strings) — `levels_blank_reason` = [`SCENARIO_NOT_BUILT`] while it has none.
pub(crate) fn runner_levels(candidate: &Candidate) -> Value {
    let record = &candidate.record;
    let coordinates = record.scenario.as_ref().map(|s| s.coordinates());
    let mut value = json!({
        "candidate_id": record.id.as_str(),
        "strategy": record.id.strategy_id(),
        "candidate_state": record.state.code(),
        "entry_state": record.entry.map(|e| e.code()),
        "entry": coordinates.map(|c| fixed(c.entry())),
        "invalidation": coordinates.and_then(|c| c.structure_floor().map(fixed)),
        "hard_stop": coordinates.and_then(|c| c.stop().map(fixed)),
        "expiry_at": coordinates.and_then(|c| rfc3339_micros(c.expiry_at_ns().div_euclid(1_000))),
        "levels_blank_reason": coordinates.is_none().then_some(SCENARIO_NOT_BUILT),
    });
    // The candidate record's own stages (runtime.rs `candidate_row` says the same): no scenario
    // before SCENARIO_READY, no structure floor or stop on a scenario that froze none.
    let closed = record.terminal.is_some();
    reason_nulls(&mut value, |key: &str| match key {
        "entry_state" if closed => {
            not_applicable("시나리오 준비(SCENARIO_READY)에 이르지 못하고 종료됨 — 진입 상태 없음")
        }
        "entry_state" => not_applicable("시나리오 준비(SCENARIO_READY) 전 — 진입 상태 없음"),
        "entry" | "invalidation" | "hard_stop" | "expiry_at" if coordinates.is_none() => not_ready(
            "시나리오 생성 전(SCENARIO_NOT_BUILT, 관찰 단계) — 진입·무효·손절 가격과 만료 없음",
            None,
            None,
            "",
        ),
        "invalidation" => not_applicable(
            "이 시나리오는 구조 무효선 X 를 얼리지 않음 — 구조 시나리오(SWING_SCENARIO_FACTORY_V2) 아님",
        ),
        "hard_stop" => not_applicable("적립(ACCUMULATE) 시나리오 — 구조 손절가 없음"),
        "expiry_at" => unjudgeable(
            "기록된 만료 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
            "runtime.sqlite candidate_record scenario expiry_at_ns",
            "범위 밖",
        ),
        _ => unstated("runtime.sqlite candidate_record", key),
    });
    value
}

/// The runner's block of one joined item: [`runner_levels`] and `chart_matches_runner`.
fn runner_block(item: &Value, candidate: &Candidate, timing: Timing, market: MarketId) -> Value {
    let mut block = runner_levels(candidate);
    block["chart_matches_runner"] = json!(chart_matches(item, candidate, timing, market));
    reason_nulls(&mut block, |key: &str| match key {
        "chart_matches_runner" => matches_reason(item, candidate),
        _ => unstated("runtime.sqlite candidate_record", key),
    });
    block
}

/// Why `chart_matches_runner` is blank ([`chart_matches`] gave none): the candidate has no
/// scenario yet, the item draws no E, or the drawn E could not be put on the market tick.
fn matches_reason(item: &Value, candidate: &Candidate) -> Value {
    if candidate.record.scenario.is_none() {
        return not_ready(
            "시나리오 생성 전(SCENARIO_NOT_BUILT) — 차트 E 와 비교할 시나리오 가격 없음",
            None,
            None,
            "",
        );
    }
    if item["entry"].as_f64().is_none() {
        return unjudgeable(
            "차트 항목에 진입선 E 값이 없음 — 비교 불가",
            "overlays.setups item entry",
            "값 없음",
        );
    }
    unjudgeable(
        "차트 E 를 시장 호가 단위로 옮길 수 없음 — 비교 불가",
        "stock_data::tick::round_to_market_tick",
        "호가 단위 변환 실패",
    )
}

/// The instrument's candidates in every deployment's runtime DB (newest first), or why the
/// runtime was not read: `(candidates, status, reason, universe)` — `universe` = whether a
/// deployment names a runner instrument for the symbol (the shadow configs, whatever the DBs).
fn runner_candidates(
    config: &RuntimeConfig,
    inst: &Instrument,
) -> (
    Vec<Candidate>,
    &'static str,
    Option<String>,
    Result<bool, String>,
) {
    if !config.configured() {
        return (
            Vec::new(),
            "NOT_CONFIGURED",
            Some("러너 상태 폴더가 지정되지 않음 — 러너 후보를 잇지 않음".into()),
            Err("러너 상태 폴더가 지정되지 않음 — 러너 유니버스 판정 불가".to_string()),
        );
    }
    let opened = open_all(config);
    let in_universe = universe_in(&opened.instruments, inst);
    if !opened.instruments.configured() {
        return (
            Vec::new(),
            "NOT_READY",
            Some("배포 설정(--shadow-config)이 없어 종목을 러너 종목으로 잇지 못함".into()),
            in_universe,
        );
    }
    let unread: Vec<String> = opened
        .files
        .iter()
        .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
        .filter_map(|f| f.blank_reason.clone())
        .collect();
    if !unread.is_empty() {
        return (
            Vec::new(),
            "NOT_READY",
            Some(unread.join("; ")),
            in_universe,
        );
    }
    let ids = opened.instruments.ids_of(inst.market, &inst.symbol);
    let sql = format!(
        "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE instrument_id = ?1 \
         ORDER BY created_at_ns DESC, candidate_id LIMIT {JOIN_CANDIDATES}"
    );
    let mut found = Vec::new();
    let mut defects = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else {
            continue;
        };
        for id in &ids {
            match candidate_rows(conn, &sql, &[id as &dyn ToSql], &mut defects) {
                Ok(rows) => found.extend(rows),
                Err(e) => {
                    return (
                        Vec::new(),
                        "NOT_READY",
                        Some(format!("러너 DB 읽기 실패 — {e}")),
                        in_universe,
                    );
                }
            }
        }
    }
    found.sort_by(|a, b| {
        b.record
            .created
            .decision_at_ns()
            .cmp(&a.record.created.decision_at_ns())
    });
    let outside = ids.is_empty().then(|| {
        format!(
            "배포 설정에 {} {} 없음 — 러너 유니버스 밖 종목(러너가 보지 않음)",
            inst.market, inst.symbol
        )
    });
    (found, "READY", outside, in_universe)
}

/// The chart route's join (contract v1.8): each `overlays.setups` item gains the runner's newest
/// open candidate on its pair (module doc, "Runner join"), the block its `runner_source`. An
/// answer without setup items (another timeframe, a blank block) is returned untouched, with no
/// runtime read.
pub(crate) fn join_runner(
    answer: (Value, Vec<SourceFile>),
    config: &RuntimeConfig,
    inst: &Instrument,
) -> (Value, Vec<SourceFile>) {
    let (mut data, files) = answer;
    let has_items = data
        .pointer("/overlays/setups/items")
        .is_some_and(Value::is_array);
    if !has_items {
        return (data, files);
    }
    let (candidates, status, reason, in_universe) = runner_candidates(config, inst);
    let gate = runner_gate_of(config, inst);
    let market = market_id(inst.market);
    let open: Vec<(&Candidate, Pair)> = candidates
        .iter()
        .filter(|c| c.record.state.code() != "CLOSED")
        .filter_map(|c| pair_of(c).map(|pair| (c, pair)))
        .collect();
    // Why an item stays without a candidate when the runtime was not read or the instrument is
    // outside the runner's universe (`runner_candidates`); `None` = read, so an item without one
    // has no open candidate on its pair.
    let unjoined: Option<Value> = reason.as_deref().map(|why| match status {
        "NOT_CONFIGURED" => unjudgeable(why, "러너 상태 폴더(runtime state)", "지정 안 됨"),
        "NOT_READY" if in_universe.is_err() => {
            unjudgeable(why, "배포 설정(--shadow-config)", "배포 설정 파일 없음")
        }
        "NOT_READY" => crate::surface_http::blank::error(why, "runtime_db", why, None),
        _ => not_applicable(why),
    });
    if let Some(block) = data.pointer_mut("/overlays/setups") {
        if let Some(items) = block.get_mut("items").and_then(Value::as_array_mut) {
            for item in items.iter_mut() {
                let joined = open.iter().find(|(_, (setup, timing))| {
                    item["setup"] == *setup && item["timing"] == timing.short()
                });
                if let Some((candidate, (_, timing))) = joined {
                    let runner = runner_block(item, candidate, *timing, market);
                    item["package"] = json!(format!(
                        "{}@{}",
                        candidate.record.id.strategy_id(),
                        candidate.record.id.strategy_version()
                    ));
                    item["runner"] = runner;
                    // Joined: the build's "before the join" reasons no longer apply.
                    if let Some(fields) = item.as_object_mut() {
                        fields.remove("package_blank_reason");
                        fields.remove("runner_blank_reason");
                    }
                } else {
                    let why = unjoined.clone().unwrap_or_else(|| {
                        not_applicable(format!(
                            "러너에 이 셋업 쌍({})의 열린 후보 없음 — 같은 쌍 후보가 없거나 모두 종료(CLOSED)",
                            item["scope"].as_str().unwrap_or_default()
                        ))
                    });
                    item["package_blank_reason"] = why.clone();
                    item["runner_blank_reason"] = why;
                }
            }
        }
        block["runner_source"] = json!({"status": status, "blank_reason": reason});
        finish_eligibility(block, &in_universe, &gate);
    }
    (data, files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::{Fixed, Price};

    /// OVERHAUL-1103 O-24 (the desk read "차트 값이 러너 값과 다름" on every joined item): the runner's
    /// match is the drawn verdict's E on the tick — the scenario's X is the V2 factory's (096770 E4:
    /// drawn X 110,500, the runner's 119,600 = E − 1 ATR) and is not compared. A drawn E that moved
    /// (a newer verdict) still differs; a candidate without a scenario has no answer.
    #[test]
    fn the_runner_match_is_the_drawn_e_on_the_tick() {
        let record = |scenario: bool| {
            let mut doc = json!({
                "id": "096770:S09_VALUE_PULLBACK_BUY@1.9.0:D1_SETUP_E4_RSI2_OVERSOLD_T6:DAYS:1",
                "state": "SCENARIO_READY",
                "discovery_axis": "STRUCTURAL",
                "created": {"occurred_at_ns": 1_793_169_000_000_000_000_i64, "available_at_ns": 1_793_229_441_214_089_600_i64,
                            "ingested_at_ns": 1_793_232_067_779_510_000_i64, "decision_at_ns": 1_793_267_141_711_775_400_i64},
                "revision": 2,
                "observing_at_ns": 1_793_267_141_711_775_400_i64,
                "scenario": {
                    "scenario_id": "SCN:096770:S09_VALUE_PULLBACK_BUY@1.9.0:D1_SETUP_E4_RSI2_OVERSOLD_T6:DAYS:1",
                    "revision": 1,
                    "candidate_id": "096770:S09_VALUE_PULLBACK_BUY@1.9.0:D1_SETUP_E4_RSI2_OVERSOLD_T6:DAYS:1",
                    "horizon": "DAYS",
                    "market_sentence": "",
                    "entry_opportunities": ["T3_CLOSE_CONFIRM"],
                    "coordinates": {"entry": {"raw": 129_800, "scale": 0}, "stop": {"raw": 109_400, "scale": 0}, "target": null,
                                    "wait_label": "REVERSAL_CONFIRM_WAIT", "expiry_at_ns": 1_793_871_941_711_775_400_i64,
                                    "structure_floor": {"raw": 119_600, "scale": 0}},
                    "invalidation": [{"kind": "PRICE_STOP", "spec": "invalidation_line_close_break"}],
                    "policy_version": "1.0.0",
                    "policy_refs": ["SETUP_SCENARIO_FACTORY_V2@1.0.0"]
                },
                "ready_at_ns": 1_793_267_194_489_115_700_i64,
                "entry": "WATCH",
                "last_step_at_ns": null,
                "decision": null,
                "last_why_not": null,
                "terminal": null
            });
            if !scenario {
                doc["state"] = json!("OBSERVING");
                doc["scenario"] = Value::Null;
                doc["ready_at_ns"] = Value::Null;
                doc["entry"] = Value::Null;
            }
            Candidate {
                instrument_id: "096770".to_owned(),
                record: serde_json::from_value(doc).expect("a candidate record"),
            }
        };
        let held = record(true);
        let drawn = json!({"entry": 129_800.0, "invalidation": 110_500.0});
        assert_eq!(chart_matches(&drawn, &held, Timing::AtClose, MarketId::Kr), Some(true));
        let newer = json!({"entry": 131_204.4, "invalidation": 119_600.0});
        assert_eq!(chart_matches(&newer, &held, Timing::AtClose, MarketId::Kr), Some(false));
        let observing = record(false);
        assert_eq!(chart_matches(&drawn, &observing, Timing::AtClose, MarketId::Kr), None);
        assert_eq!(matches_reason(&drawn, &observing)["code"], "NOT_READY");
        assert_eq!(matches_reason(&json!({"entry": null}), &held)["code"], "UNJUDGEABLE");
    }

    /// A lane read as stored, cut at its calendar gaps only (the fixtures' bars are a day apart).
    const US: LaneCuts<'static> = LaneCuts::Stored { kr: false };

    /// A support setup judged at close 90: E 85, X 84, H 82 (`timing` as given).
    fn hit(timing: Timing) -> SetupHit {
        SetupHit {
            setup: "D4_TRENDLINE_SUPPORT",
            archetype: setups::Archetype::Support,
            playbook: "S03S",
            timing,
            entry: 85.0,
            invalidation: 84.0,
            hard_stop: 82.0,
            atr: 2.0,
            close: 90.0,
            fired: false,
            bucket: Bucket::Ready,
        }
    }

    fn bar(open: f64, high: f64, low: f64, close: f64) -> Ohlcv {
        Ohlcv {
            open,
            high,
            low,
            close,
            volume: 1_000.0,
        }
    }

    /// `n` bars at 90 (never near E 85), with `at` replaced.
    fn quiet(n: usize, at: &[(usize, Ohlcv)]) -> Vec<Ohlcv> {
        let mut bars = vec![bar(90.0, 91.0, 89.0, 90.0); n];
        for &(i, b) in at {
            bars[i] = b;
        }
        bars
    }

    fn stood(
        state: Option<State>,
        at: usize,
        filled: Option<usize>,
        cause: Option<Cause>,
    ) -> Standing {
        Standing {
            state,
            at,
            filled,
            cause,
        }
    }

    #[test]
    fn state_follows_the_reference_and_what_the_next_five_bars_did() {
        let t4 = hit(Timing::LimitAtLine);
        // The last bar holds it: ready now (nothing after it to read — the live state).
        let bars = quiet(100, &[]);
        assert_eq!(
            standing(&t4, &bars, 99, 99, None),
            stood(Some(State::Ready), 99, None, None)
        );
        // Filled two bars after its latest verdict (low 84.9 ≤ E, over H and X's buffer), held
        // since: triggered at the fill.
        let bars = quiet(100, &[(92, bar(86.0, 87.0, 84.9, 86.0))]);
        assert_eq!(
            standing(&t4, &bars, 90, 99, None),
            stood(Some(State::Triggered), 92, Some(92), None)
        );
        // A T6 verdict fills at its own close.
        let t6 = hit(Timing::AtClose);
        assert_eq!(
            standing(&t6, &quiet(100, &[]), 90, 99, None),
            stood(Some(State::Triggered), 90, Some(90), None)
        );
        // A close under X (less the buffer) while waiting under a breakout's E 95: invalidated
        // there.
        let t2 = SetupHit {
            entry: 95.0,
            ..hit(Timing::LineCross)
        };
        let bars = quiet(100, &[(93, bar(88.0, 88.5, 83.0, 83.4))]);
        assert_eq!(
            standing(&t2, &bars, 90, 99, None),
            stood(
                Some(State::Invalidated),
                93,
                None,
                Some(Cause::XCloseBroken)
            )
        );
        // Neither: the pair stopped holding the bar after its reference — expired there, even
        // with fewer than five bars left (the runner closes it SETUP_NOT_LIVE).
        assert_eq!(
            standing(&t4, &quiet(100, &[]), 97, 99, None),
            stood(Some(State::Expired), 98, None, Some(Cause::NotHeld))
        );
        assert_eq!(
            standing(&t4, &quiet(100, &[]), 80, 99, None),
            stood(Some(State::Expired), 81, None, Some(Cause::NotHeld))
        );
    }

    /// 정민님 2026-11-03 (INTC): a limit filled on the bar that fell through the hard stop is not a
    /// live setup — it ended on that bar, the fill kept.
    #[test]
    fn a_fill_whose_bar_touches_the_hard_stop_ends_there() {
        let t4 = hit(Timing::LimitAtLine);
        // Gap down through E and H on bar 92 (the limit fills at the open, under H).
        let bars = quiet(100, &[(92, bar(66.0, 70.0, 63.2, 65.8))]);
        assert_eq!(
            standing(&t4, &bars, 90, 99, None),
            stood(
                Some(State::Invalidated),
                92,
                Some(92),
                Some(Cause::HardStopTouched)
            )
        );
    }

    /// The fill is read through the last judged bar, not the five-bar queue: a stop touched on
    /// bar 98, a close under X on bar 97 — whichever comes first ends it.
    #[test]
    fn a_filled_setup_ends_at_the_first_stop_or_x_close_after_the_fill() {
        let t4 = hit(Timing::LimitAtLine);
        let fill = (91, bar(86.0, 87.0, 84.9, 86.0));
        let stop = quiet(100, &[fill, (98, bar(85.0, 85.5, 81.9, 84.5))]);
        assert_eq!(
            standing(&t4, &stop, 90, 99, None),
            stood(
                Some(State::Invalidated),
                98,
                Some(91),
                Some(Cause::HardStopTouched)
            )
        );
        // A close 83.5 under X 84 less 0.5 % (83.58), the low over H: X broken on that close.
        let x = quiet(
            100,
            &[
                fill,
                (97, bar(84.5, 85.0, 83.2, 83.5)),
                (98, bar(85.0, 85.5, 81.9, 84.5)),
            ],
        );
        assert_eq!(
            standing(&t4, &x, 90, 99, None),
            stood(
                Some(State::Invalidated),
                97,
                Some(91),
                Some(Cause::XCloseBroken)
            )
        );
        // A close inside the buffer (83.7 ≥ 83.58) does not break X: still triggered.
        let held = quiet(100, &[fill, (97, bar(84.5, 85.0, 83.2, 83.7))]);
        assert_eq!(
            standing(&t4, &held, 90, 99, None),
            stood(Some(State::Triggered), 91, Some(91), None)
        );
        // A close fill (T3 at its bar's close) does not read that bar's low: the next bar ends it.
        let t3 = hit(Timing::CloseConfirm);
        let confirm = quiet(
            100,
            &[
                (91, bar(84.0, 86.0, 81.5, 85.5)),
                (93, bar(84.0, 84.5, 81.0, 83.0)),
            ],
        );
        assert_eq!(
            standing(&t3, &confirm, 90, 99, None),
            stood(
                Some(State::Invalidated),
                93,
                Some(91),
                Some(Cause::HardStopTouched)
            )
        );
    }

    /// A cut of the lane after the reference: the bars after it are not compared with the levels
    /// — the state is not told, never READY or TRIGGERED; what was told before it stands.
    #[test]
    fn a_cut_after_the_reference_leaves_the_state_untold() {
        let t4 = hit(Timing::LimitAtLine);
        let cut = Some((95, stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED));
        // Filled on 91, a 1:10 break on 95 (prices a tenth): not told from 95, the fill kept.
        let mut bars = quiet(100, &[(91, bar(86.0, 87.0, 84.9, 86.0))]);
        for b in &mut bars[95..] {
            *b = bar(8.6, 8.7, 8.5, 8.6);
        }
        assert_eq!(
            standing(&t4, &bars, 90, 99, cut),
            stood(
                None,
                95,
                Some(91),
                Some(Cause::Cut(
                    stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED
                ))
            )
        );
        // Not filled before a cut inside the queue: whether it filled after is not told.
        let gap = Some((93, stock_analysis::scan_setups::SESSION_GAP_OVER_20D));
        assert_eq!(
            standing(&t4, &quiet(100, &[]), 90, 99, gap),
            stood(
                None,
                93,
                None,
                Some(Cause::Cut(
                    stock_analysis::scan_setups::SESSION_GAP_OVER_20D
                ))
            )
        );
        // A stop before the cut is told.
        let stopped = quiet(100, &[(91, bar(86.0, 87.0, 81.0, 83.0))]);
        assert_eq!(
            standing(&t4, &stopped, 90, 99, cut),
            stood(
                Some(State::Invalidated),
                91,
                Some(91),
                Some(Cause::HardStopTouched)
            )
        );
        // A cut past the last judged bar is no cut.
        assert_eq!(
            standing(&t4, &quiet(100, &[]), 99, 99, cut),
            stood(Some(State::Ready), 99, None, None)
        );
    }

    /// The served item says it: an ended setup carries its cause and fill, a live one blank
    /// causes with their reasons, an untold one a null state with the cut in words.
    #[test]
    fn the_item_states_the_cause_the_fill_and_an_untold_state() {
        let kept =
            |state: Option<&str>, cause: Option<&str>, filled_back: Option<usize>| KeptItem {
                reference_back: 9,
                state: state.map(str::to_owned),
                state_back: 2,
                cause: cause.map(str::to_owned),
                filled_back,
                formed_back: Some(11),
                fixed: serde_json::Map::new(),
                lines: Vec::new(),
                boxes: Vec::new(),
                pivots: Vec::new(),
            };
        let ended = item(
            &kept(Some("INVALIDATED"), Some("HARD_STOP_TOUCHED"), Some(8)),
            99,
            0,
            2,
            &label,
            false,
        );
        assert_eq!(ended["state"], "INVALIDATED");
        assert_eq!(ended["state_at"], "d97");
        assert_eq!(ended["state_cause"], "HARD_STOP_TOUCHED");
        assert_eq!(ended["filled_at"], "d91");
        let live = item(
            &kept(Some("TRIGGERED"), None, Some(2)),
            99,
            0,
            2,
            &label,
            false,
        );
        assert_eq!(live["state_cause"], Value::Null);
        assert_eq!(live["state_cause_blank_reason"]["code"], "NOT_APPLICABLE");
        let untold = item(
            &kept(None, Some("SESSION_GAP_OVER_20D"), None),
            99,
            0,
            2,
            &label,
            false,
        );
        assert_eq!(untold["state"], Value::Null);
        assert_eq!(untold["state_at"], "d97");
        assert_eq!(untold["state_blank_reason"]["code"], "UNJUDGEABLE");
        assert!(
            untold["state_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("20일 넘는 거래 공백"),
            "{untold}"
        );
        assert_eq!(untold["filled_at"], Value::Null);
        assert_eq!(untold["filled_at_blank_reason"]["code"], "NOT_APPLICABLE");
        // The drawer's mini: the last bar's verdict, ready, nothing walked.
        let mini = item(
            &kept(Some("INVALIDATED"), Some("X_CLOSE_BROKEN"), Some(8)),
            99,
            0,
            2,
            &label,
            true,
        );
        assert_eq!(mini["state"], "READY");
        assert_eq!(mini["state_cause"], Value::Null);
        assert_eq!(mini["filled_at"], Value::Null);
    }

    fn day(i: usize) -> i32 {
        // Weekdays from 2025-01-06 (a Monday; Date32 20094), five a week.
        let weeks = (i / 5) as i32;
        20_094 + weeks * 7 + (i % 5) as i32
    }

    /// `n` bars climbing slowly with a five-bar wobble, the last close `last_gap` under the
    /// highest high of the 20 bars before it.
    fn series(n: usize, last_gap: f64) -> (Vec<Bar>, Vec<i32>) {
        let mut bars = Vec::with_capacity(n);
        for i in 0..n {
            let base = 100.0 + i as f64 * 0.2 + [0.0, 0.8, 1.6, 0.8, 0.0][i % 5];
            let close = if i == n - 1 {
                let peak = (n - 21..n - 1)
                    .map(|k| 100.0 + k as f64 * 0.2 + [0.0, 0.8, 1.6, 0.8, 0.0][k % 5] + 0.6)
                    .fold(f64::MIN, f64::max);
                peak - last_gap
            } else {
                base
            };
            let raw = |v: f64| -> Price { Fixed::new((v * 100.0).round() as i64, 2).unwrap() };
            bars.push(
                Bar::new(
                    (i as i64) * 86_400_000_000_000,
                    raw(close - 0.2),
                    raw(close + 0.6),
                    raw(close - 0.6),
                    raw(close),
                    1_000_000,
                )
                .unwrap(),
            );
        }
        let days = (0..n).map(day).collect();
        (bars, days)
    }

    fn label(i: usize) -> Value {
        json!(format!("d{i}"))
    }

    #[test]
    fn the_last_bar_states_exactly_the_lakes_verdict() {
        let (bars, days) = series(330, 0.3);
        let v = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars.clone())),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        let items = v["items"].as_array().unwrap();
        let w = (330 - stock_analysis::scan_setups::SCAN_WINDOW)..=329;
        let lake = setups::scan(&bars[w.clone()], &days[w], None);
        assert!(
            !lake.is_empty(),
            "the series is built to hold a channel setup"
        );
        let ready: Vec<&Value> = items.iter().filter(|i| i["state"] == "READY").collect();
        assert_eq!(ready.len(), lake.len(), "{v}");
        for hit in &lake {
            let it = ready
                .iter()
                .find(|i| i["setup"] == hit.setup && i["timing"] == hit.timing.short())
                .unwrap_or_else(|| panic!("{} missing", hit.setup));
            assert_eq!(it["entry"], stat(hit.entry, 2));
            assert_eq!(it["invalidation"], stat(hit.invalidation, 2));
            assert_eq!(it["hard_stop"], stat(hit.hard_stop, 2));
            assert_eq!(it["state_at"], "d329");
            assert_eq!(it["scope"], scope_of(hit.setup, hit.timing));
            assert_eq!(it["runner"], Value::Null);
        }
        // The mini states the same verdict.
        let mini = last_bar_overlay(
            Ok(KernelInput::from(bars)),
            Some(days.as_slice()),
            None,
            None,
            &US,
            270,
            2,
            &label,
        );
        assert_eq!(mini["items"].as_array().unwrap().len(), lake.len());
    }

    /// A cut of the view inside the 310-bar window (lead 46 C1-1): the verdict reads the bars
    /// after it — the lake's and the runner's window — never withheld while 60 are there; with
    /// fewer the last bar says why and the bars before the cut keep their verdicts.
    #[test]
    fn a_cut_inside_the_window_reads_the_bars_after_it() {
        let (bars, days) = series(330, 0.3);
        let after = [(days[250], CensorReason::PriceBreak)];
        let v = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars.clone())),
            Some(days.as_slice()),
            None,
            None,
            &LaneCuts::View(&after),
            0,
            2,
            &label,
        );
        let lake = setups::scan(&bars[250..], &days[250..], None);
        let ready = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["state"] == "READY")
            .count();
        assert_eq!(ready, lake.len(), "{v}");
        assert_eq!(v["last_unjudged"], Value::Null);
        let mini = last_bar_overlay(
            Ok(KernelInput::from(bars.clone())),
            Some(days.as_slice()),
            None,
            None,
            &LaneCuts::View(&after),
            270,
            2,
            &label,
        );
        assert_eq!(mini["items"].as_array().unwrap().len(), lake.len());
        // 30 bars after a cut: the last bar is not judged, and says why.
        let late = [(days[300], CensorReason::PriceBreak)];
        let v = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars.clone())),
            Some(days.as_slice()),
            None,
            None,
            &LaneCuts::View(&late),
            0,
            2,
            &label,
        );
        assert_eq!(v["last_unjudged"], "PRICE_BREAK_UNADJUSTED:30/60");
        assert!(
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .all(|i| i["judged_at"].as_str().is_none_or(|d| d < "d300"))
        );
        let mini = last_bar_overlay(
            Ok(KernelInput::from(bars)),
            Some(days.as_slice()),
            None,
            None,
            &LaneCuts::View(&late),
            270,
            2,
            &label,
        );
        assert_eq!(mini["items"], Value::Null);
        assert_eq!(mini["last_unjudged"], "PRICE_BREAK_UNADJUSTED:30/60");
    }

    /// The kept judgement of `bars` as the batch keeps it.
    fn kept(bars: &[Bar], days: &[i32], cuts: &LaneCuts<'_>) -> Result<Kept, String> {
        let look = lookback(
            Tf::D1,
            Ok(KernelInput::from(bars.to_vec())),
            Some(days),
            cuts,
        )
        .expect("judged");
        let setups = keep(&look, None, None, 2);
        // Through the file's form: the batch stores JSON.
        let setups: KeptSetups =
            serde_json::from_value(serde_json::to_value(&setups).unwrap()).unwrap();
        Ok(Kept {
            setups,
            computed_at_us: 1_000_000,
            run_started_at_us: 0,
        })
    }

    fn without_note(mut v: Value) -> Value {
        v.as_object_mut().unwrap().remove("prepared");
        v
    }

    /// FIX-1025 E12: the chart and the drawer draw the kept judgement exactly as judging in place
    /// draws it, on any slice of the served bars (anchors clipped, items before the page dropped);
    /// the same lane with one bar moved (the day's bar settled after it was kept), or none kept, is
    /// judged on the spot — the same items judging in place draws.
    #[test]
    fn the_kept_judgement_draws_what_judging_in_place_draws() {
        let (bars, days) = series(330, 0.3);
        let held = kept(&bars, &days, &US);
        let source = SetupsSource::Kept(held.clone());
        for from in [0, 270, 300, 325, 329] {
            let judged = setups_overlay(
                Tf::D1,
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                None,
                &US,
                from,
                2,
                &label,
            );
            let served = chart_setups(
                Tf::D1,
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                None,
                &US,
                from,
                2,
                &label,
                &source,
            );
            assert_eq!(served["prepared"]["basis"], "ON_REQUEST", "{served}");
            assert_eq!(without_note(served), judged, "from {from}");
            let judged = last_bar_overlay(
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                None,
                &US,
                from,
                2,
                &label,
            );
            let served = served_last_bar(
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                None,
                &US,
                from,
                2,
                &label,
                &held,
            );
            assert_eq!(without_note(served), judged, "mini from {from}");
        }
        assert!(
            !held.as_ref().unwrap().setups.items.is_empty(),
            "the series is built to hold setups"
        );
        // A shorter slice of the same lane that still holds every window and ends at the same bar
        // (the chart's single-set window against the batch's whole lane): the same digest, served.
        let (long, long_days) = series(500, 0.3);
        let held_long = kept(&long, &long_days, &US);
        let short = long[100..].to_vec();
        let short_days = long_days[100..].to_vec();
        assert_eq!(
            held_long.as_ref().unwrap().setups.digest,
            kept(&short, &short_days, &US).unwrap().setups.digest
        );
        let on_short = chart_setups(
            Tf::D1,
            Ok(KernelInput::from(short)),
            Some(short_days.as_slice()),
            None,
            None,
            &US,
            390,
            2,
            &label,
            &SetupsSource::Kept(held_long),
        );
        assert_eq!(
            on_short["prepared"]["computed_at"], "1970-01-01T00:00:01.000000Z",
            "the kept one: {on_short}"
        );
        let held = held.unwrap();
        // One bar moved: judged on the spot, as judging in place judges the moved bars.
        let mut moved = bars.clone();
        let b = moved[320];
        moved[320] = Bar::new(
            b.ts_ns(),
            b.open(),
            b.high(),
            b.low(),
            b.close(),
            b.volume() + 1,
        )
        .unwrap();
        let on_spot = chart_setups(
            Tf::D1,
            Ok(KernelInput::from(moved.clone())),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
            &SetupsSource::Kept(Ok(held.clone())),
        );
        assert_eq!(on_spot["prepared"]["basis"], "ON_REQUEST", "{on_spot}");
        assert_ne!(
            on_spot["prepared"]["computed_at"], "1970-01-01T00:00:01.000000Z",
            "judged now, not the kept one"
        );
        let in_place = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(moved.clone())),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(without_note(on_spot), in_place);
        // The last window moved too: the drawer judges it on the spot as well.
        let mini = served_last_bar(
            Ok(KernelInput::from(moved.clone())),
            Some(days.as_slice()),
            None,
            None,
            &US,
            270,
            2,
            &label,
            &Ok(held),
        );
        let in_place = last_bar_overlay(
            Ok(KernelInput::from(moved)),
            Some(days.as_slice()),
            None,
            None,
            &US,
            270,
            2,
            &label,
        );
        assert_eq!(without_note(mini), in_place);
        // None kept (the judgement could not be made then): judged on the spot.
        let none = chart_setups(
            Tf::D1,
            Ok(KernelInput::from(bars.clone())),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
            &SetupsSource::Kept(Err("판정할 일봉이 없음".to_owned())),
        );
        let in_place = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars)),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(without_note(none), in_place);
    }

    #[test]
    fn anchors_before_the_served_bars_start_at_the_first_served_bar() {
        let (bars, days) = series(330, 0.3);
        let from = 325;
        let v = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars)),
            Some(days.as_slice()),
            None,
            None,
            &US,
            from,
            2,
            &label,
        );
        let items = v["items"].as_array().unwrap();
        let at = |v: &Value| -> usize { v.as_str().unwrap()[1..].parse().unwrap() };
        for it in items {
            for l in it["lines"].as_array().unwrap() {
                assert!(at(&l["from"]["at"]) >= from, "{l}");
            }
            for b in it["boxes"].as_array().unwrap() {
                assert!(at(&b["from_at"]) >= from, "{b}");
            }
            for p in it["pivots"].as_array().unwrap() {
                assert!(at(&p["at"]) >= from, "{p}");
            }
        }
        // The channel setups' 20- and 55-bar ranges begin long before the five served bars.
        assert!(items.iter().any(|it| it["start_clipped"] == true), "{v}");
    }

    #[test]
    fn eligibility_is_the_gates_in_priority_order_and_eligible_only_when_every_gate_is_known() {
        let block = |codes: Value, reason: Value| json!({"items": [{"eligibility": codes, "eligibility_blank_reason": reason, "judged_at": "2026-10-08", "shaped": true}]});
        let codes = |b: &Value| b["items"][0]["eligibility"].clone();
        let admitted = |_: Option<&str>| (json!({"status": "ADMITTED"}), None);
        let mut b = block(json!([]), Value::Null);
        finish_eligibility(&mut b, &Ok(true), &admitted);
        assert_eq!(codes(&b), json!([ELIGIBLE]));
        assert_eq!(b["items"][0]["runner_gate"]["status"], "ADMITTED");
        // Not candidate-shaped: never ELIGIBLE, whatever the gate (review G F5).
        let mut b = block(json!([]), Value::Null);
        b["items"][0]["shaped"] = json!(false);
        finish_eligibility(&mut b, &Ok(true), &admitted);
        assert_eq!(codes(&b), json!([NOT_CANDIDATE_SHAPED]));
        // The runner's recorded gate goes first; a gate it did not judge is no ELIGIBLE.
        let excluded = |day: Option<&str>| {
            assert_eq!(day, Some("2026-10-08"), "the item's verdict day");
            (
                json!({"status": "EXCLUDED", "code": "BELOW_MARKET_CAP"}),
                None,
            )
        };
        let mut b = block(
            json!([stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED]),
            Value::Null,
        );
        finish_eligibility(&mut b, &Ok(true), &excluded);
        assert_eq!(
            codes(&b),
            json!([
                RUNNER_GATE_EXCLUDED,
                stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED
            ])
        );
        let not_judged = |_: Option<&str>| {
            (
                json!({"status": "NOT_JUDGED", "not_judged": "NO_SIGNAL"}),
                None,
            )
        };
        let mut b = block(json!([]), Value::Null);
        finish_eligibility(&mut b, &Ok(true), &not_judged);
        assert_eq!(codes(&b), json!([]));
        assert!(
            b["items"][0]["eligibility_blank_reason"]
                .as_str()
                .is_some_and(|r| r.contains("신호 없음"))
        );
        let unread = |_: Option<&str>| (Value::Null, Some("러너 관측 없음".to_string()));
        let mut b = block(json!([]), Value::Null);
        finish_eligibility(&mut b, &Ok(true), &unread);
        assert_eq!(codes(&b), json!([]));
        assert_eq!(b["items"][0]["runner_gate"], Value::Null);
        assert_eq!(b["items"][0]["runner_gate_blank_reason"], "러너 관측 없음");
        assert_eq!(b["items"][0]["eligibility_blank_reason"], "러너 관측 없음");
        // The universe first, the window's after; all that apply. The floor is no runner gate
        // (contract v1.12): it is the block's `lake_listing`, never an item code.
        let mut b = block(
            json!([stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED]),
            Value::Null,
        );
        finish_eligibility(&mut b, &Ok(false), &unread);
        assert_eq!(
            codes(&b),
            json!([
                OUTSIDE_RUNNER_UNIVERSE,
                stock_analysis::scan_setups::PRICE_BREAK_UNADJUSTED
            ])
        );
        // A gate that cannot be told is no code and no ELIGIBLE, with its reason.
        let mut b = block(json!([]), json!("가격 기준 뷰 없음"));
        finish_eligibility(&mut b, &Ok(true), &admitted);
        assert_eq!(codes(&b), json!([]));
        assert_eq!(
            b["items"][0]["eligibility_blank_reason"],
            "가격 기준 뷰 없음"
        );
        let mut b = block(json!([]), Value::Null);
        finish_eligibility(&mut b, &Err("배포 설정 없음".into()), &unread);
        assert_eq!(codes(&b), json!([]));
        assert_eq!(b["items"][0]["eligibility_blank_reason"], "배포 설정 없음");
    }

    #[test]
    fn a_drawn_level_goes_on_the_tick_the_factory_rounds_to() {
        // KR 50,000–200,000: a 100 won tick; E up (a buy-stop), T4 and X down.
        let up = on_tick(MarketId::Kr, 70_050.0, RoundMode::Up, 4).unwrap();
        assert_eq!((up.raw(), up.scale()), (700_000_000 + 1_000_000, 4));
        let down = on_tick(MarketId::Kr, 70_050.0, RoundMode::Down, 4).unwrap();
        assert_eq!((down.raw(), down.scale()), (700_000_000, 4));
        // US: a cent.
        let us = on_tick(MarketId::Us, 12.345, RoundMode::Up, 4).unwrap();
        assert_eq!((us.raw(), us.scale()), (123_500, 4));
        assert!(on_tick(MarketId::Us, f64::NAN, RoundMode::Up, 4).is_none());
    }

    #[test]
    fn an_answer_without_setup_items_is_returned_untouched() {
        let config = RuntimeConfig::default();
        let inst = Instrument {
            market: "KR",
            symbol: "005930".into(),
        };
        let blank_block = json!({"overlays": {"setups": {"items": null, "blank_reason": "x"}}});
        let (out, _) = join_runner((blank_block.clone(), Vec::new()), &config, &inst);
        assert_eq!(out, blank_block);
        // Items present, the runtime not configured: no runner, and the block says why.
        let with_items = json!({"overlays": {"setups": {"items": [{"setup": "A2_BOX_BREAKOUT", "timing": "T2", "runner": null}]}}});
        let (out, _) = join_runner((with_items, Vec::new()), &config, &inst);
        assert_eq!(
            out["overlays"]["setups"]["runner_source"]["status"],
            "NOT_CONFIGURED"
        );
        assert_eq!(out["overlays"]["setups"]["items"][0]["runner"], Value::Null);
        // The join restates why: the runtime was not configured, not "before the join".
        let item = &out["overlays"]["setups"]["items"][0];
        assert_eq!(item["runner_blank_reason"]["code"], "UNJUDGEABLE");
        assert_eq!(item["package_blank_reason"], item["runner_blank_reason"]);
    }

    /// stock-data's path fixture (`screen::setups` tests' `path_rows` + `bars_of`): closes through
    /// the knots, each bar opening at the last close with a 0.3 % wick, weekdays from 2024-01-01.
    fn path(knots: &[(usize, f64)]) -> (Vec<Bar>, Vec<i32>) {
        let last = knots.last().expect("knots").0;
        let mut closes = vec![0.0; last + 1];
        for w in knots.windows(2) {
            let ((i0, c0), (i1, c1)) = (w[0], w[1]);
            for (i, close) in closes.iter_mut().enumerate().take(i1 + 1).skip(i0) {
                *close = c0 + (c1 - c0) * (i - i0) as f64 / (i1 - i0) as f64;
            }
        }
        let cents = |p: f64| (p * 100.0).round() as i64;
        let px = |c: i64| -> Price { Fixed::new(c, 2).unwrap() };
        let mut bars = Vec::with_capacity(closes.len());
        let mut days = Vec::with_capacity(closes.len());
        let mut day: i32 = 19_723; // 2024-01-01 (a Monday)
        let mut open = closes[0];
        for (i, &close) in closes.iter().enumerate() {
            let (o, c) = (cents(open), cents(close));
            let h = cents(open.max(close) * 1.003).max(o).max(c);
            let l = cents(open.min(close) * 0.997).min(o).min(c);
            bars.push(
                Bar::new(
                    i as i64 * 86_400_000_000_000,
                    px(o),
                    px(h),
                    px(l),
                    px(c),
                    1_000_000,
                )
                .unwrap(),
            );
            days.push(day);
            day += if (day + 3).rem_euclid(7) == 4 { 3 } else { 1 };
            open = close;
        }
        (bars, days)
    }

    /// F4 reads the instrument's adverse-filing feed as the lake does (FLOW-1018 §1-5, b0's F4
    /// fix): a reduce filing inside the F4 window (and, here, a stated quality gate) gives the
    /// chart and the mini the verdict `scan_in` gives with the same context; a feed whose `since`
    /// does not reach the window's first F4 session is no context — F4 absent `EVENTS_UNSTATED`,
    /// not "no filing". The same bars are judged first without a feed: the verdict cache must key
    /// the context, or the covered call would read the uncovered verdict.
    #[test]
    fn f4_reads_the_adverse_feed_the_way_the_lake_does() {
        const F4: &str = "F4_ADVERSE_ABSORB_RECLAIM";
        let (bars, days) = path(&[
            (0, 50.0),
            (150, 100.0),
            (158, 85.0),
            (162, 93.0),
            (165, 88.0),
            (170, 92.8),
        ]);
        let last = bars.len() - 1;
        let ready_f4 = |v: &Value| -> Vec<Value> {
            v["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i["setup"] == F4 && i["state"] == "READY")
                .cloned()
                .collect()
        };
        let feed = |since: i32| F4Feed {
            feeds: std::sync::Arc::new(ScanFeeds {
                adverse: [("X".to_owned(), vec![days[151]])].into(),
                adverse_since: [("X".to_owned(), since)].into(),
                quality: [("X".to_owned(), true)].into(),
            }),
            id: "X".to_owned(),
        };
        let overlay = |f4: Option<&F4Feed>| {
            setups_overlay(
                Tf::D1,
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                f4,
                &US,
                0,
                2,
                &label,
            )
        };
        let mini = |f4: Option<&F4Feed>| {
            last_bar_overlay(
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                f4,
                &US,
                0,
                2,
                &label,
            )
        };
        // No feed: F4 is not judged.
        assert!(ready_f4(&overlay(None)).is_empty());
        assert!(ready_f4(&mini(None)).is_empty());
        // A feed complete over the window: the lake's verdict with the same context.
        let covered = feed(days[0]);
        let context = covered.context(&days);
        assert_eq!(context.adverse_days, Some(&[days[151]][..]));
        let lake = setups::scan_in(&bars, &days, None, &context);
        let hit = lake
            .iter()
            .find(|h| h.setup == F4)
            .expect("the fixture holds F4 with the event and the quality gate");
        let v = overlay(Some(&covered));
        let items = ready_f4(&v);
        assert_eq!(items.len(), 1, "{v}");
        assert_eq!(items[0]["timing"], json!(hit.timing.short()));
        assert_eq!(items[0]["entry"], stat(hit.entry, 2));
        assert_eq!(items[0]["invalidation"], stat(hit.invalidation, 2));
        assert_eq!(items[0]["hard_stop"], stat(hit.hard_stop, 2));
        assert_eq!(items[0]["state_at"], json!(format!("d{last}")));
        let m = mini(Some(&covered));
        let items = ready_f4(&m);
        assert_eq!(items.len(), 1, "{m}");
        assert_eq!(items[0]["entry"], stat(hit.entry, 2));
        // A feed complete only from the session after the window's first F4 session: no context.
        let short = feed(days[last - setups::F4_EVENT_SESSIONS + 1]);
        let context = short.context(&days);
        assert_eq!(context.adverse_days, None);
        let (_, absent) = setups::scan_explain_in(&bars, &days, None, &context);
        assert_eq!(
            absent.iter().find(|a| a.setup == F4).map(|a| a.cause),
            Some("EVENTS_UNSTATED")
        );
        assert!(ready_f4(&overlay(Some(&short))).is_empty());
        assert!(ready_f4(&mini(Some(&short))).is_empty());
    }

    #[test]
    fn other_timeframes_short_history_and_unreadable_days_are_blank_not_empty() {
        let (bars, days) = series(330, 0.3);
        let w = setups_overlay(
            Tf::W1,
            Ok(KernelInput::from(bars.clone())),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(w["items"], Value::Null);
        assert!(w["blank_reason"].is_string());
        let no_days = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars.clone())),
            None,
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(no_days["items"], Value::Null);
        let short = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars[..59].to_vec())),
            Some(&days[..59]),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(short["items"], Value::Null);
        assert!(
            short["blank_reason"]
                .as_str()
                .unwrap()
                .starts_with("BARS_SHORT_FOR_SETUP:59/60")
        );
        assert_eq!(short["last_unjudged"], "BARS_SHORT_FOR_SETUP:59/60");
        let bad = setups_overlay(
            Tf::D1,
            Err("scale".into()),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(bad["items"], Value::Null);
        assert_eq!(bad["rule_version"], SETUP_RULE);
        assert_eq!(bad["overlay_rule"], SETUPS_OVERLAY_RULE);
    }

    /// Timing (the 5a slot's measurement ②, lead 97 2026-10-11; not a gate): the daily chart's
    /// setups overlay on a 330-bar lane — 60 judged bars, each the lake's 310-bar window — and the
    /// mini's last-bar verdict, median of 7. Debug build: an upper bound of the release server's.
    #[test]
    #[ignore = "timing: --ignored --nocapture"]
    fn timing_setups_overlay_and_mini() {
        let (bars, days) = series(330, 0.3);
        let median = |f: &dyn Fn()| {
            let mut us: Vec<u128> = (0..7)
                .map(|_| {
                    let t = std::time::Instant::now();
                    f();
                    t.elapsed().as_micros()
                })
                .collect();
            us.sort_unstable();
            us[us.len() / 2]
        };
        let overlay = median(&|| {
            std::hint::black_box(setups_overlay(
                Tf::D1,
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                None,
                &US,
                0,
                2,
                &label,
            ));
        });
        let mini = median(&|| {
            std::hint::black_box(last_bar_overlay(
                Ok(KernelInput::from(bars.clone())),
                Some(days.as_slice()),
                None,
                None,
                &US,
                270,
                2,
                &label,
            ));
        });
        println!(
            "TIMING setups_overlay (330 bars, 60 judged) median {overlay} us; last_bar_overlay median {mini} us"
        );
    }

    /// A lane row at session `day` (a KR-style daily bar; the volume as stored).
    fn lane_row(day: i64) -> Row {
        let close = 10_000 + (day % 7) * 10;
        Row {
            ts_ns: day * 86_400_000_000_000,
            open: close,
            high: close + 50,
            low: close - 50,
            close,
            volume: 9_999,
            turnover_raw: super::super::NO_TURNOVER,
            available_ns: (day + 1) * 86_400_000_000_000,
            revision: 1,
            scale: 0,
            quality: 0,
            source: super::super::NO_SOURCE,
        }
    }

    #[test]
    fn the_trailing_bars_without_a_regular_volume_are_left_out_and_counted() {
        let rows: Vec<Row> = (0..5).map(lane_row).collect();
        // The evening: the newest session has no regular-session volume yet.
        let volumes = [Some(10), Some(11), Some(12), Some(13), None];
        let input = kernel_input(&rows, 0, Some(&volumes)).unwrap();
        assert_eq!(input.excluded_tail, 1);
        assert_eq!(input.bars.len(), 4);
        assert_eq!(
            input.bars.iter().map(Bar::volume).collect::<Vec<_>>(),
            [10, 11, 12, 13],
            "the judged bars read the regular-session volume"
        );
        // Two sessions not collected yet: both left out.
        let two = [Some(10), Some(11), Some(12), None, None];
        assert_eq!(kernel_input(&rows, 0, Some(&two)).unwrap().excluded_tail, 2);
        // Every volume known: nothing left out.
        let all = [Some(10), Some(11), Some(12), Some(13), Some(14)];
        let full = kernel_input(&rows, 0, Some(&all)).unwrap();
        assert_eq!((full.bars.len(), full.excluded_tail), (5, 0));
        // No stated kernel volume (a route that states none): the rows as they are.
        let plain = kernel_input(&rows, 0, None).unwrap();
        assert_eq!((plain.bars.len(), plain.excluded_tail), (5, 0));
        assert!(plain.bars.iter().all(|bar| bar.volume() == 9_999));
    }

    #[test]
    fn an_unknown_regular_volume_before_a_known_one_still_refuses() {
        let rows: Vec<Row> = (0..5).map(lane_row).collect();
        let gap = [Some(10), None, Some(12), Some(13), None];
        let why = kernel_input(&rows, 0, Some(&gap)).unwrap_err();
        assert!(why.contains("2번째 봉"), "{why}");
        // None known at all (the regular-session book unreadable): refused, not "all tail".
        let none = [None, None, None, None, None];
        let why = kernel_input(&rows, 0, Some(&none)).unwrap_err();
        assert!(why.contains("1번째 봉"), "{why}");
        // A misaligned volume list is refused.
        assert!(kernel_input(&rows, 0, Some(&[Some(1)])).is_err());
    }

    #[test]
    fn the_overlay_judges_through_the_last_known_bar_and_names_the_tail() {
        let (bars, days) = series(330, 0.3);
        let judged = KernelInput {
            bars: bars[..329].to_vec(),
            excluded_tail: 1,
        };
        let v = setups_overlay(
            Tf::D1,
            Ok(judged),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        // The same verdicts as a lane that ends at the judged bar.
        let shorter = setups_overlay(
            Tf::D1,
            Ok(KernelInput::from(bars[..329].to_vec())),
            Some(&days[..329]),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert_eq!(v["items"], shorter["items"]);
        let through = stock_analysis::time::date_of(days[328])
            .unwrap()
            .to_string();
        assert_eq!(v["judged_through"], json!(through));
        assert_eq!(v["excluded_tail"]["code"], REGULAR_VOLUME_UNKNOWN);
        assert_eq!(v["excluded_tail"]["bars"], 1);
        assert!(v["excluded_tail_blank_reason"].is_null());
        assert!(shorter["excluded_tail"].is_null());
        assert_eq!(
            shorter["excluded_tail_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
        // The mini chart: its last bar is the last judged one.
        let mini = last_bar_overlay(
            Ok(KernelInput {
                bars: bars[..329].to_vec(),
                excluded_tail: 1,
            }),
            Some(days.as_slice()),
            None,
            None,
            &US,
            270,
            2,
            &label,
        );
        assert_eq!(mini["judged_through"], json!(through));
        assert_eq!(mini["excluded_tail"]["bars"], 1);
        // Days that do not cover the judged bars and the tail are refused, as any misalignment.
        let bad = setups_overlay(
            Tf::D1,
            Ok(KernelInput {
                bars: bars[..329].to_vec(),
                excluded_tail: 2,
            }),
            Some(days.as_slice()),
            None,
            None,
            &US,
            0,
            2,
            &label,
        );
        assert!(bad["items"].is_null());
    }
}
