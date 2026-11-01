//! `overlays.edge_stats` — MEA-16 conditional outcome frequencies on a daily chart
//! (`stock_data::edge`), **observe-only**: a display and research figure, not a signal,
//! score, ranking or order input.
//!
//! * `self` — this instrument's own history: the chart's assembled completed daily bars, cut
//!   into continuous segments and labelled on request (`stock_analysis::edge`, well under a
//!   millisecond per instrument at the median), so it is as of the chart's last bar — on the
//!   **same price basis as the `market` rows** (DAT-13, `stock_analysis::price_basis`): the
//!   back-adjusted view of the bars as of the request, with the market's corporate-action
//!   ledger (`corporate_actions` + the symbol master, read once per committed generation —
//!   `price_basis::BasisCache`), each bar's basis from its row's `source_id` against the
//!   months' migration lineage, and the sessions those months hold. The chart builds that view
//!   **once** (`chart.rs` `chart_basis`) and hands it here ([`EdgeBasis::Viewed`]) — the same
//!   view its candles and other overlays are drawn from. A split whose factor is knowable is
//!   one segment across its ex-date; one without a factor, or a bar of unknown basis, is still
//!   a cut. No row of the ledger reaching the lane is the stored bars, cut where the chart's
//!   view of them cuts ([`EdgeBasis::Unreached`]): the MEA-16 breaks as the fact-checked
//!   verdicts that reach the lane settle them — a US price break nothing explains is flagged,
//!   not cut (owner 2026-10-10, `stock_data::adjust::view` "Remaining breaks"). On any lane the
//!   instrument's own history starts at its last knowable `IDENTITY_CHANGE`
//!   (`stock_analysis::edge::own_history_from`, the lake's edge job alike — SB-14 2026-10-12:
//!   `self` read the stored bars without the verdicts); when rows do reach it, `self`
//!   says so (`price_basis`: the policy, the factor revision, the factors applied and the cuts
//!   left). The candles the chart draws are that view (`chart.rs` "Price basis"), drawn only
//!   after its last cut for the zone-bearing overlays, so a zone's hover reads its condition on
//!   the drawn (adjusted) bars and a zone born before a cut **of the drawn series** stays
//!   outside the rule.
//! * `market` — the same market's cross-section, read from the committed `edge_stats.v1`
//!   partition (`stock-analysis edge`); its own `as_of`. A partition written under another
//!   rule version is not shown.
//! * `zones` — for each listed zone, the event group its next retest (or the retest under way)
//!   is counted in (`stock_data::edge::events::zone_retests`), so the desk can put the group's
//!   rate in the zone's hover. A rate is only ever sent with its sample size and interval; under
//!   the minimum-sample rule it is absent (`NO_ESTIMATE`).

use std::sync::Arc;

use serde_json::{Value, json};
use stock_analysis::edge::{
    DatedEvent, GroupSummary, InstrumentEdge, MarketEdge, instrument_edge, instrument_edge_view,
    summarize_groups,
};
use stock_analysis::price_basis;
use stock_analysis::time::{date_label, iso_utc};
use stock_data::adjust::{AdjustedSeries, AsOf, PRICE_POLICY_RULE};
use stock_data::bar::Bar;
use stock_data::edge::events::{
    CensorReason, DEFAULT_FVG_HORIZON, DEFAULT_HORIZON, DEFAULT_RETEST_WINDOW, DEFAULT_TARGET_ATR,
    EDGE_EVENT_RULE, EdgeKind, Outcome, zone_retests,
};
use stock_data::edge::segments::{DEFAULT_GAP_DAYS, SEGMENT_RULE, series_segments};
use stock_data::edge::stats::{
    EDGE_STATS_RULE, Estimate, MIN_ESTIMATE, MIN_RELIABLE, Quartiles, RECENT_SESSIONS, SampleStatus,
};
use stock_data::structure::swings::SwingKind;
use stock_data::structure::zones::{Zone, ZoneSet};

use super::unstated;
use crate::surface_http::blank;

/// What the daily chart hands the overlay.
#[derive(Clone, Debug)]
pub(crate) struct EdgeInput {
    /// `KR` | `US` (the price-break rule).
    pub market: &'static str,
    /// Session date (`Date32`) of every series row.
    pub days: Vec<i32>,
    /// The committed market summaries, `None` when never computed, `Err` when unreadable.
    pub market_stats: Result<Option<Arc<MarketEdge>>, String>,
    /// The setup kernels' volume of every series row (`setups::kernel_volume`, owner decision
    /// 2026-10-12 — the KR regular session from 2026-09-14): inner `None` = unknown, the setups
    /// not judged; `None` = not stated by this route (it draws no setups).
    pub kernel_volume: Option<Vec<Option<i64>>>,
    /// F4's adverse-filing feed of the instrument (`setups::F4Feed`, FLOW-1018 §1-5 — the lake's
    /// `setup-facts` reading); `None` = no feed or not stated by this route: F4 absent
    /// `EVENTS_UNSTATED`.
    pub f4: Option<super::setups::F4Feed>,
    /// Where the `setups` overlay comes from (FIX-1025 E12): the premarket batch's kept judgement
    /// on the chart route, judged in place only by the batch and the unit tests.
    pub setups: super::setups::SetupsSource,
}

/// The price basis of a daily chart's bars for the instrument's own statistics (module doc).
#[derive(Clone, Debug)]
pub(crate) enum EdgeBasis {
    /// No row of the market's ledger reaches the lane: the stored bars are its view — the one
    /// the chart built of every assembled daily bar (`chart.rs` `chart_basis`: multipliers one,
    /// cut where the fact-checked verdicts that reach the lane cut it), with each bar's session
    /// date (`Date32`); `None` when the chart could not build it or a mask dropped one of its
    /// bars (the stored bars then, cut by the MEA-16 rule alone).
    Unreached(Option<(Arc<AdjustedSeries>, Vec<i32>)>),
    /// The ledger could not be read: the stored bars, and `self` says why.
    Unreadable(String),
    /// Rows of the ledger reach the lane: the lane's back-adjusted view as the chart built it
    /// (`chart.rs` `chart_basis` — one view per request, never a second one here).
    Viewed {
        /// The view of every assembled daily bar, or why it could not be built.
        view: Result<Arc<AdjustedSeries>, String>,
        /// Each view bar's session date (`Date32`).
        days: Vec<i32>,
        /// Why the months' migration lineage could not be read (every bar's basis was then
        /// unknown — a cut, never a factor applied twice).
        lineage_error: Option<String>,
        /// The request's instant on the `DELIVERY` clock.
        as_of: AsOf,
    },
}

impl EdgeBasis {
    /// The basis of the bars `complete` keeps (`chart.rs` `completed_overlays_on`): the view
    /// is of every assembled daily bar, which a daily chart always keeps (a `D1` row is a
    /// completed session) — a mask that drops one cannot reuse it; the forming daily bar after
    /// them is no view bar.
    pub(crate) fn kept(&self, complete: &[bool]) -> EdgeBasis {
        // The view's bars are the first `days.len()` of the mask: a forming daily bar past the
        // view's last (`chart.rs` "The forming daily bar") is no view bar, and dropping it drops
        // none of the view's.
        let drops = |days: usize| complete.iter().take(days).any(|done| !done);
        match self {
            EdgeBasis::Viewed { days, .. } if drops(days.len()) => {
                EdgeBasis::Unreadable("가격 기준 뷰와 완료 봉 목록이 맞지 않음".to_string())
            }
            EdgeBasis::Unreached(Some((_, days))) if drops(days.len()) => {
                EdgeBasis::Unreached(None)
            }
            other => other.clone(),
        }
    }

    /// The basis of the bars from `start` on (`chart.rs` `completed_overlays_on`: the
    /// single-set window of a daily chart): the view's bars, cuts, flags and verdicts from
    /// there — the same prices, anchored on the same last bar — and the factors that moved
    /// one of them (ex-date after the window's first session). `0` = the basis itself.
    pub(crate) fn window_from(&self, start: usize) -> EdgeBasis {
        match self {
            EdgeBasis::Viewed {
                view: Ok(view),
                days,
                lineage_error,
                as_of,
            } if start > 0 && view.bars.len() == days.len() => {
                let (window, days) = view_from(view, days, start);
                EdgeBasis::Viewed {
                    view: Ok(Arc::new(window)),
                    days,
                    lineage_error: lineage_error.clone(),
                    as_of: *as_of,
                }
            }
            EdgeBasis::Unreached(Some((view, days)))
                if start > 0 && view.bars.len() == days.len() =>
            {
                let (window, days) = view_from(view, days, start);
                EdgeBasis::Unreached(Some((Arc::new(window), days)))
            }
            other => other.clone(),
        }
    }
}

/// `view` (with its bars' session dates `days`) from bar `start` on ([`EdgeBasis::window_from`]):
/// its bars, cuts, flags and verdicts from there — the same prices, anchored on the same last
/// bar — and the factors that moved one of them (ex-date after the window's first session).
fn view_from(view: &AdjustedSeries, days: &[i32], start: usize) -> (AdjustedSeries, Vec<i32>) {
    let mut window = AdjustedSeries {
        bars: view
            .bars
            .get(start..)
            .map(<[_]>::to_vec)
            .unwrap_or_default(),
        cuts: Vec::new(),
        flags: Vec::new(),
        verdicts: Vec::new(),
        applied: Vec::new(),
        ..view.clone()
    };
    let inside = |index: usize| (index > start).then(|| index - start);
    window.cuts = view
        .cuts
        .iter()
        .filter_map(|cut| {
            let mut cut = cut.clone();
            cut.index = inside(cut.index)?;
            Some(cut)
        })
        .collect();
    window.flags = view
        .flags
        .iter()
        .filter_map(|flag| {
            let mut flag = flag.clone();
            flag.index = inside(flag.index)?;
            Some(flag)
        })
        .collect();
    window.verdicts = view
        .verdicts
        .iter()
        .filter_map(|verdict| {
            let mut verdict = verdict.clone();
            verdict.index = inside(verdict.index)?;
            Some(verdict)
        })
        .collect();
    let first = days.get(start).copied();
    window.applied = view
        .applied
        .iter()
        .copied()
        .filter(|i| {
            view.actions
                .get(*i)
                .and_then(|action| action.ex_date)
                .zip(first)
                .is_some_and(|(ex, first)| ex > first)
        })
        .collect();
    (
        window,
        days.get(start..).map(<[i32]>::to_vec).unwrap_or_default(),
    )
}

/// The overlay's rule in words (the desk shows it as the source note).
pub const EDGE_RULE_TEXT: &str = "조건부 빈도(MEA-16, stock_data::edge, LuxAlgo edge-stats 방법론의 독립 구현) — 표시·연구 전용, 매매 판단·순위·손절 입력 아님. \
    사건: 존 리테스트(확정 뒤 존에 다시 닿은 봉, 첫 종가 이탈 전까지 · 첫 번째/그 뒤), 오더블록 재방문, BOS 뒤 10봉 안 리테스트, 유동성 스윕, FVG(차트 봉). \
    결과: 사건 봉부터 10봉 안에 존 밖 1 ATR(사건 전 봉의 ATR) 반응이 먼저면 적중, 반대쪽 종가 이탈이 먼저면 실패, 둘 다 없으면 무반응, 한 봉에 둘 다면 판정 불가, \
    창이 데이터 끝·가격 단절·20일 넘는 공백·거래량 0 봉에 걸리면 중도 절단(승패로 세지 않음). 사건 봉은 종가만 봄(봉 안 접촉 이전 고저는 안 씀). FVG = 20봉 안 채움. \
    비율 = 적중 ÷ (적중+실패+무반응). 유효 표본 = 같은 존·겹치는 창(종목 안), 같은 날(시장 단면)을 군집으로 본 분산 보정값. \
    유효 표본 10 미만 = 추정 안 함, 30 미만 = 표본 적음. 신뢰구간 = Wilson 95%. 전후반 = 시간순 반으로 나눈 두 추정의 일치 검정. 최근 = 마지막 250세션";

/// Events listed per group in the instrument's drill-down (latest first).
const DRILL: usize = 8;

fn round(v: f64, places: i32) -> Value {
    if !v.is_finite() {
        return Value::Null;
    }
    let f = 10f64.powi(places);
    json!((v * f).round() / f)
}

fn opt(v: Option<f64>, places: i32) -> Value {
    v.map_or(Value::Null, |v| round(v, places))
}

fn estimate_value(e: &Estimate) -> Value {
    let mut value = json!({
        "n": e.n,
        "hits": e.hits,
        "n_eff": opt(e.n_eff, 1),
        "clusters": e.clusters,
        "rate": opt(e.rate, 4),
        "ci_lo": opt(e.ci_lo, 4),
        "ci_hi": opt(e.ci_hi, 4),
        "status": e.status.code(),
    });
    blank::reason_nulls(&mut value, |key: &str| estimate_reason(e, key));
    value
}

/// Why a cell of one estimate is blank — the sample rule (`stock_data::edge::stats`): no
/// resolved event (`n = 0`: no effective sample, rate or interval), or an effective sample under
/// [`MIN_ESTIMATE`] (`NO_ESTIMATE`: counts only).
fn estimate_reason(e: &Estimate, key: &str) -> Value {
    match key {
        "n_eff" | "rate" | "ci_lo" | "ci_hi" if e.n == 0 => {
            blank::not_applicable("결정된 사건(적중·실패·무반응) 0건 — 유효 표본·비율·구간 없음")
        }
        "rate" | "ci_lo" | "ci_hi" if e.status == SampleStatus::NoEstimate => {
            let n_eff = e.n_eff.unwrap_or(0.0);
            blank::not_ready(
                format!(
                    "유효 표본 {n_eff:.1} — {MIN_ESTIMATE} 미만이라 비율·구간을 추정하지 않음(NO_ESTIMATE, 건수만)"
                ),
                Some(n_eff.floor() as u64),
                Some(MIN_ESTIMATE as u64),
                "유효 표본",
            )
        }
        _ => blank::unjudgeable(
            format!("추정 값({key})이 유한하지 않음"),
            "stock_data::edge::stats",
            "유한하지 않음",
        ),
    }
}

fn quartiles_value(q: Option<&Quartiles>) -> Value {
    q.map_or(
        Value::Null,
        |q| json!({"p25": round(q.p25, 2), "p50": round(q.p50, 2), "p75": round(q.p75, 2)}),
    )
}

fn day(d: i32) -> Value {
    json!(date_label(d))
}

/// One group's summary (`sessions` = the sessions of the instrument's own scope, `None` for the
/// market cross-section). A blank cell says why (`stock_data::edge::stats` module doc): a half
/// without an estimate leaves `stable` untested, a scope under [`RECENT_SESSIONS`] has no recent
/// window, no `HIT` / `FAIL` no distribution of bars to it, an `FVG_FILL` event no excursions.
fn group_value(
    g: &GroupSummary,
    drill: Option<Vec<&DatedEvent>>,
    sessions: Option<usize>,
) -> Value {
    let s = &g.summary;
    let mut v = json!({
        "kind": g.kind.code(),
        "side": g.side.code(),
        "condition": g.condition.code(),
        "instruments": g.instruments,
        "events": s.events,
        "fails": s.fails,
        "timeouts": s.timeouts,
        "ambiguous": s.ambiguous,
        "censored": s.censored,
        "censored_by": CensorReason::ALL.iter().zip(s.censored_by)
            .map(|(r, n)| (r.code().to_string(), json!(n)))
            .collect::<serde_json::Map<String, Value>>(),
        "overall": estimate_value(&s.overall),
        "halves": s.halves.iter().map(estimate_value).collect::<Vec<_>>(),
        "stable": s.stable,
        "years": s.years.iter().map(|y| {
            let mut e = estimate_value(&y.estimate);
            e["year"] = json!(y.year);
            e
        }).collect::<Vec<_>>(),
        "recent_from": s.recent_from_day.map_or(Value::Null, day),
        "recent": s.recent.as_ref().map_or(Value::Null, estimate_value),
        "bars_to_hit": quartiles_value(s.bars_to_hit.as_ref()),
        "bars_to_fail": quartiles_value(s.bars_to_fail.as_ref()),
        "mfe_atr": quartiles_value(s.mfe_atr.as_ref()),
        "mae_atr": quartiles_value(s.mae_atr.as_ref()),
        "first": s.first_day.map_or(Value::Null, day),
        "last": s.last_day.map_or(Value::Null, day),
    });
    blank::reason_nulls(&mut v, |key: &str| match key {
        "stable" => {
            let missing: Vec<&str> = [("전반", &s.halves[0]), ("후반", &s.halves[1])]
                .into_iter()
                .filter(|(_, half)| half.rate.is_none())
                .map(|(name, _)| name)
                .collect();
            blank::unjudgeable(
                format!(
                    "{} 비율 추정 없음(NO_ESTIMATE) — 전후반 일치 검정을 하지 않음",
                    missing.join("·")
                ),
                "halves",
                "NO_ESTIMATE",
            )
        }
        "recent_from" | "recent" => match sessions {
            Some(have) => blank::not_ready(
                format!("이 종목 세션 {have}개 — 최근 창은 {RECENT_SESSIONS}세션부터"),
                u64::try_from(have).ok(),
                u64::try_from(RECENT_SESSIONS).ok(),
                "세션",
            ),
            None => blank::not_ready(
                format!("시장 단면 세션 {RECENT_SESSIONS}개 미만 — 최근 창 없음"),
                None,
                u64::try_from(RECENT_SESSIONS).ok(),
                "세션",
            ),
        },
        "bars_to_hit" => blank::unjudgeable(
            "적중(HIT) 사건 0건 — 적중까지 봉 수 분포 없음",
            "적중 사건",
            "0건",
        ),
        "bars_to_fail" => blank::unjudgeable(
            "실패(FAIL) 사건 0건 — 실패까지 봉 수 분포 없음",
            "실패 사건",
            "0건",
        ),
        "mfe_atr" | "mae_atr" if g.kind == EdgeKind::GapFill => {
            blank::not_applicable("FVG 채움 사건은 ATR 기준 순행·역행(MFE·MAE)을 재지 않음")
        }
        "mfe_atr" | "mae_atr" if s.overall.n == 0 => blank::unjudgeable(
            "결정된 사건(적중·실패·무반응) 0건 — 순행·역행 분포 없음",
            "결정된 사건",
            "0건",
        ),
        "mfe_atr" | "mae_atr" => blank::unjudgeable(
            "결정된 사건에 ATR 기준 순행·역행 값 없음 — 사건 전 ATR 이 없어 배수로 잴 수 없음",
            "사건 ATR",
            "ATR 값 없음",
        ),
        "first" | "last" => blank::not_applicable("이 묶음에 사건 없음"),
        _ => unstated("edge_stats group", key),
    });
    if let Some(events) = drill {
        v["drill"] = json!(
            events
                .iter()
                .map(|d| {
                    let mut item = json!({
                        "at": day(d.day),
                        "outcome": d.event.outcome.code(),
                        "censor": d.event.censor.map(|r| r.code()),
                        "bars": d.event.bars_to_outcome,
                        "resolved_at": d.resolved_day.map_or(Value::Null, day),
                    });
                    blank::reason_nulls(&mut item, |key: &str| drill_reason(d, key));
                    item
                })
                .collect::<Vec<_>>()
        );
    }
    v
}

/// Why a cell of one drill-down event is blank (`stock_data::edge::events`): only a `CENSORED`
/// event has a censor reason, and a `TIMEOUT` or `CENSORED` one has no resolving bar.
fn drill_reason(d: &DatedEvent, key: &str) -> Value {
    let outcome = d.event.outcome;
    match (key, outcome) {
        ("censor", _) => blank::not_applicable(format!(
            "결과 {} — 중도 절단 사유는 중도 절단(CENSORED) 사건에만",
            outcome.code()
        )),
        ("bars" | "resolved_at", Outcome::Timeout) => {
            blank::not_applicable("무반응(TIMEOUT) — 판정 창 안에 적중·실패 없이 끝나 결정 봉 없음")
        }
        ("bars" | "resolved_at", Outcome::Censored) => blank::not_applicable(format!(
            "중도 절단(CENSORED{}) — 판정 창 끝까지 관측하지 못해 결정 봉 없음",
            d.event
                .censor
                .map_or(String::new(), |r| format!(" · {}", r.code()))
        )),
        _ => unstated("edge_stats drill", key),
    }
}

/// The zone hover keys (module doc) of the zones the overlay lists.
fn zone_entries(
    set: &ZoneSet,
    visible_from: usize,
    bars: &[Bar],
    days: &[i32],
    last_cut: Option<i32>,
) -> Vec<Value> {
    let n = set.params.per_side;
    let broken: Vec<&Zone> = set
        .broken()
        .into_iter()
        .filter(|z| z.broken_idx.is_some_and(|i| i >= visible_from))
        .take(n)
        .collect();
    let mut listed: Vec<&Zone> = set.supports().into_iter().take(n).collect();
    listed.extend(set.resistances().into_iter().take(n));
    listed.extend(broken);
    listed
        .into_iter()
        .map(|z| {
            let side = if z.origin == SwingKind::Low { "BULL" } else { "BEAR" };
            let base = json!({"zone_id": format!("z{}", z.ordinal), "kind": EdgeKind::ZoneRetest.code(), "side": side});
            let blank = |why: &str| {
                let mut v = base.clone();
                v["condition"] = Value::Null;
                v["blank_reason"] = json!(why);
                v
            };
            if last_cut.is_some_and(|cut| days.get(z.created_idx).is_some_and(|d| *d < cut)) {
                return blank("가격 단절(액면 변경 등) 이전 피벗의 존 — 통계 조건 밖");
            }
            let r = zone_retests(z, bars);
            match r.live_condition() {
                Some((condition, ordinal)) => {
                    let mut v = base.clone();
                    v["condition"] = json!(condition.code());
                    v["ordinal"] = json!(ordinal);
                    v["retests_so_far"] = json!(r.retests.len());
                    v["touching_now"] = json!(r.touching_now);
                    v["blank_reason"] = Value::Null;
                    v
                }
                None => blank("첫 종가 이탈 뒤의 존 — 이 규칙판(이탈 전 리테스트)의 사건 밖"),
            }
        })
        .collect()
}

fn market_value(input: &Result<Option<Arc<MarketEdge>>, String>, market: &str) -> Value {
    let blank = |why: String| json!({"scope": "MARKET", "groups": [], "blank_reason": why});
    match input {
        Err(why) => blank(format!("시장 단면 통계를 읽을 수 없음 — {why}")),
        Ok(None) => blank(format!(
            "시장 단면 통계 미산출 — stock-analysis edge --market {market} 실행 전"
        )),
        Ok(Some(m))
            if m.rules.0 != EDGE_EVENT_RULE
                || m.rules.1 != EDGE_STATS_RULE
                || m.rules.2 != SEGMENT_RULE =>
        {
            blank(format!(
                "시장 단면 통계의 규칙 판본({}·{}·{})이 현재({EDGE_EVENT_RULE}·{EDGE_STATS_RULE}·{SEGMENT_RULE})와 달라 보이지 않음 — 다시 계산 필요",
                m.rules.0, m.rules.1, m.rules.2
            ))
        }
        Ok(Some(m)) => json!({
            "scope": "MARKET",
            "as_of": day(m.as_of_day),
            "computed_at": iso_utc(m.computed_at_ns),
            "generation": m.generation,
            "source": format!("data/lake/analysis/edge_stats/market={market}"),
            "groups": m.groups.iter().map(|g| group_value(g, None, None)).collect::<Vec<_>>(),
            "blank_reason": null,
        }),
    }
}

/// The `edge_stats` overlay of a daily chart's completed bars (`bars`, one scale, with their
/// session dates), the zone set the `zones` overlay drew, and the market summaries — the
/// instrument's own statistics on the stored bars (no ledger).
pub(crate) fn edge_overlay(
    bars: &[Bar],
    visible_from: usize,
    zone_set: Option<&ZoneSet>,
    input: &EdgeInput,
) -> Value {
    edge_overlay_on(bars, visible_from, zone_set, input, None)
}

/// The instrument's own events on `basis` (module doc): with rows reaching the lane, the
/// back-adjusted view's, the `price_basis` note `self` carries, and the last cut of the drawn
/// series (the zones' rule reads the drawn bars); otherwise the stored bars' (`None`: the
/// events' own last cut is the drawn series').
fn own_events(
    bars: &[Bar],
    input: &EdgeInput,
    basis: Option<&EdgeBasis>,
) -> (
    Result<InstrumentEdge, String>,
    Option<Value>,
    Option<Option<i32>>,
) {
    let kr = input.market == "KR";
    match basis {
        Some(EdgeBasis::Viewed {
            view,
            days,
            lineage_error,
            as_of,
        }) => {
            // A US break the view flags is no cut of the drawn series either: there the drawn
            // segments are the view's own (its cuts and calendar gaps).
            let segments = match view {
                Ok(view) if !kr && view.bars.len() == bars.len() => view.segments(DEFAULT_GAP_DAYS),
                _ => series_segments(bars, kr, DEFAULT_GAP_DAYS),
            };
            let drawn_cut = (segments.len() > 1)
                .then(|| {
                    segments
                        .last()
                        .and_then(|s| input.days.get(s.start).copied())
                })
                .flatten();
            match view {
                Ok(view) => {
                    let note = json!({
                        "policy": price_basis::POLICY.basis.code(),
                        "rule": PRICE_POLICY_RULE,
                        "as_of": iso_utc(as_of.at_ns),
                        "factor_revision": view.factor_revision,
                        "factors_applied": view.applied.len(),
                        "cuts": view.cuts.len(),
                        "lookahead_risk": view.lookahead_risk,
                        "blank_reason": lineage_error.as_ref().map(|why| format!(
                            "이관 계보를 읽을 수 없어 봉마다 가격 기준을 정하지 못함(단절로 봄) — {why}"
                        )),
                    });
                    (
                        instrument_edge_view(view, days, None).map_err(|e| e.to_string()),
                        Some(note),
                        Some(drawn_cut),
                    )
                }
                Err(why) => (Err(format!("가격 기준 뷰 — {why}")), None, Some(drawn_cut)),
            }
        }
        Some(EdgeBasis::Unreadable(why)) => (
            instrument_edge(bars, &input.days, kr, None).map_err(|e| e.to_string()),
            Some(json!({
                "policy": null,
                "policy_blank_reason": blank::error(
                    format!("가격 기준을 쓸 수 없어 수정 정책 없이 저장 봉(무조정)으로 계산 — {why}"),
                    "price_basis",
                    why,
                    None,
                ),
                "blank_reason": format!(
                    "기업행위 원장을 읽을 수 없어 저장 봉(무조정)으로 계산 — {why}"
                ),
            })),
            None,
        ),
        // No row reaches the lane: the chart's view of the stored bars, with the verdicts that
        // reach it — the drawn series' own cuts, so no drawn cut apart.
        Some(EdgeBasis::Unreached(Some((view, days)))) => (
            instrument_edge_view(view, days, None).map_err(|e| e.to_string()),
            None,
            None,
        ),
        Some(EdgeBasis::Unreached(None)) | None => (
            instrument_edge(bars, &input.days, kr, None).map_err(|e| e.to_string()),
            None,
            None,
        ),
    }
}

/// [`edge_overlay`] with the instrument's own statistics on `basis` (module doc).
pub(crate) fn edge_overlay_on(
    bars: &[Bar],
    visible_from: usize,
    zone_set: Option<&ZoneSet>,
    input: &EdgeInput,
    basis: Option<&EdgeBasis>,
) -> Value {
    let mut out = json!({
        "rule_version": EDGE_STATS_RULE,
        "event_rule": EDGE_EVENT_RULE,
        "segment_rule": SEGMENT_RULE,
        "role": "OBSERVE_ONLY",
        "rule": EDGE_RULE_TEXT,
        "params": {
            "horizon_bars": DEFAULT_HORIZON,
            "target_atr": DEFAULT_TARGET_ATR,
            "fvg_horizon_bars": DEFAULT_FVG_HORIZON,
            "bos_retest_window_bars": DEFAULT_RETEST_WINDOW,
            "gap_days": DEFAULT_GAP_DAYS,
            "min_estimate_n_eff": MIN_ESTIMATE,
            "min_reliable_n_eff": MIN_RELIABLE,
            "recent_sessions": RECENT_SESSIONS,
            "ci": "WILSON_95",
        },
        "market": market_value(&input.market_stats, input.market),
    });
    let (own, basis_note, drawn_cut) = own_events(bars, input, basis);
    let own = match own {
        Ok(own) => own,
        Err(why) => {
            out["self"] = json!({"scope": "INSTRUMENT", "groups": [], "blank_reason": format!("사건 계산 불가 — {why}")});
            out["zones"] = json!([]);
            out["blank_reason"] = Value::Null;
            return out;
        }
    };
    let groups = summarize_groups(
        &[own.events.as_slice()],
        own.sessions.iter().copied(),
        false,
    );
    let self_groups: Vec<Value> = groups
        .iter()
        .map(|g| {
            let mut mine: Vec<&DatedEvent> = own
                .events
                .iter()
                .filter(|d| {
                    d.event.kind == g.kind
                        && d.event.side == g.side
                        && d.event.condition == g.condition
                })
                .collect();
            mine.sort_by_key(|d| std::cmp::Reverse((d.day, d.event.idx)));
            mine.truncate(DRILL);
            group_value(g, Some(mine), Some(own.sessions.len()))
        })
        .collect();
    let mut own_value = json!({
        "scope": "INSTRUMENT",
        // The bars the statistics read (the view's — every assembled bar — when the chart
        // drew its overlays after a cut only).
        "bars": own.sessions.len(),
        "from": own.sessions.first().map_or(Value::Null, |d| day(*d)),
        "to": own.sessions.last().map_or(Value::Null, |d| day(*d)),
        "segments": own.segments,
        "cuts": own.cuts.iter().map(|(d, r)| json!({"at": day(*d), "reason": r.code()})).collect::<Vec<_>>(),
        "groups": self_groups,
        "blank_reason": if groups.is_empty() { json!("이 종목 이력에 사건 없음") } else { Value::Null },
    });
    blank::reason_nulls(&mut own_value, |key: &str| match key {
        "from" | "to" => blank::not_applicable("통계가 읽은 봉 없음 — 기간 없음"),
        _ => unstated("edge_stats self", key),
    });
    out["self"] = own_value;
    if let Some(note) = basis_note {
        out["self"]["price_basis"] = note;
    }
    // The zones are the drawn bars' (module doc): a zone born before a cut of the drawn series
    // is outside the rule whatever the view joined — and one born before the instrument's own
    // history starts (its last identity change, where `self` starts after the drawn bars do):
    // another security's.
    let history_from = own
        .sessions
        .first()
        .copied()
        .filter(|first| input.days.first().is_some_and(|drawn| first > drawn));
    let last_cut = drawn_cut
        .unwrap_or_else(|| own.cuts.last().map(|c| c.0))
        .max(history_from);
    out["zones"] = match zone_set {
        Some(set) => json!(zone_entries(set, visible_from, bars, &input.days, last_cut)),
        None => json!([]),
    };
    out["blank_reason"] = Value::Null;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::structure::zones::build_zones;
    use stock_domain::numeric::{Fixed, Price};

    const DAY_NS: i64 = 86_400_000_000_000;

    fn px(raw: i64) -> Price {
        Fixed::new(raw, 0).unwrap()
    }

    /// The zone engine's 68-bar fixture (`stock-data/tests/golden_zones.rs`).
    fn fixture() -> Vec<Bar> {
        let mut c = vec![1000i64];
        let ramp = |c: &mut Vec<i64>, to: i64, step: i64| {
            while *c.last().unwrap() != to {
                let v = c.last().unwrap() + step;
                c.push(v);
            }
        };
        ramp(&mut c, 900, -10);
        ramp(&mut c, 1000, 10);
        ramp(&mut c, 900, -10);
        ramp(&mut c, 960, 10);
        ramp(&mut c, 870, -10);
        c.extend([880, 890, 897, 880]);
        ramp(&mut c, 850, -10);
        ramp(&mut c, 1000, 10);
        c.iter()
            .enumerate()
            .map(|(i, &close)| {
                let o = if i == 0 { close } else { c[i - 1] };
                let (h, l) = if i == 0 {
                    (close + 1, close - 1)
                } else if close < o {
                    (o + 1, close - 2)
                } else {
                    (close + 1, o)
                };
                Bar::new(i as i64 * DAY_NS, px(o), px(h), px(l), px(close), 1_000).unwrap()
            })
            .collect()
    }

    #[test]
    fn zone_keys_and_no_rate_without_sample_and_interval() {
        let bars = fixture();
        let days: Vec<i32> = (0..bars.len() as i32).map(|i| 20_000 + i).collect();
        let set = build_zones(&bars, None, None).unwrap();
        let input = EdgeInput {
            market: "KR",
            days,
            market_stats: Ok(None),
            kernel_volume: None,
            f4: None,
            setups: super::super::setups::SetupsSource::Judge,
        };
        let v = edge_overlay(&bars, 0, Some(&set), &input);
        assert_eq!(v["role"], "OBSERVE_ONLY");
        assert!(
            v["market"]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("미산출")
        );
        let zone = |id: &str| {
            v["zones"]
                .as_array()
                .unwrap()
                .iter()
                .find(|z| z["zone_id"] == id)
                .cloned()
                .unwrap_or_else(|| panic!("{id} not listed: {}", v["zones"]))
        };
        // Zone 0 (resistance): its second retest is under way at the last bar.
        let z0 = zone("z0");
        assert_eq!(
            (z0["side"].as_str(), z0["condition"].as_str()),
            (Some("BEAR"), Some("REPEAT"))
        );
        assert_eq!(z0["ordinal"], 2);
        assert_eq!(z0["touching_now"], true);
        // Zone 3 (support, never retested): its next retest is the first.
        let z3 = zone("z3");
        assert_eq!(
            (z3["side"].as_str(), z3["condition"].as_str()),
            (Some("BULL"), Some("FIRST"))
        );
        // Every rate travels with its sample and interval; NO_ESTIMATE carries none.
        let groups = v["self"]["groups"].as_array().unwrap();
        assert!(!groups.is_empty());
        for g in groups {
            for e in std::iter::once(&g["overall"]).chain(g["halves"].as_array().unwrap()) {
                if e["status"] == "NO_ESTIMATE" {
                    assert!(e["rate"].is_null() && e["ci_lo"].is_null() && e["ci_hi"].is_null());
                } else {
                    assert!(
                        e["rate"].is_number() && e["ci_lo"].is_number() && e["ci_hi"].is_number()
                    );
                    assert!(e["n"].as_u64().unwrap() >= 10);
                }
            }
        }
        // A handful of zone retests in 68 bars: far below the minimum sample.
        let zone_first = groups
            .iter()
            .find(|g| {
                g["kind"] == "ZONE_RETEST" && g["side"] == "BULL" && g["condition"] == "FIRST"
            })
            .unwrap();
        assert_eq!(zone_first["overall"]["status"], "NO_ESTIMATE");
        assert_eq!(zone_first["drill"][0]["at"], date_label(20_030));
    }

    #[test]
    fn broken_zone_is_outside_the_rule() {
        let bars = fixture();
        let days: Vec<i32> = (0..bars.len() as i32).map(|i| 20_000 + i).collect();
        let set = build_zones(&bars, None, None).unwrap();
        // Zone 1 was closed through @43 (reclaimed later): no condition, a reason.
        let entries = zone_entries(&set, 0, &bars, &days, None);
        let z1 = entries
            .iter()
            .find(|z| z["zone_id"] == "z1")
            .expect("z1 listed");
        assert!(z1["condition"].is_null());
        assert!(z1["blank_reason"].is_string());
        // A zone born before a price cut is outside too.
        let cut = zone_entries(&set, 0, &bars, &days, Some(20_067));
        assert_eq!(cut.len(), entries.len());
        assert!(cut.iter().all(|z| z["condition"].is_null()));
    }

    #[test]
    fn market_rows_of_another_rule_version_are_not_shown() {
        let other = MarketEdge {
            market: "KR".into(),
            generation: 3,
            as_of_day: 20_000,
            rules: (
                "edge-events.old".into(),
                EDGE_STATS_RULE.into(),
                SEGMENT_RULE.into(),
            ),
            groups: Vec::new(),
            computed_at_ns: 0,
        };
        let v = market_value(&Ok(Some(Arc::new(other))), "KR");
        assert!(v["groups"].as_array().unwrap().is_empty());
        assert!(v["blank_reason"].as_str().unwrap().contains("규칙 판본"));
        // A table under the segmentation before SB-14 (`.2` counted the bars before an identity
        // change) is not shown either.
        let earlier_segments = MarketEdge {
            market: "KR".into(),
            generation: 3,
            as_of_day: 20_000,
            rules: (
                EDGE_EVENT_RULE.into(),
                EDGE_STATS_RULE.into(),
                "edge-segments.2026-10-04.2".into(),
            ),
            groups: Vec::new(),
            computed_at_ns: 0,
        };
        let v = market_value(&Ok(Some(Arc::new(earlier_segments))), "KR");
        assert!(v["groups"].as_array().unwrap().is_empty());
        assert!(
            v["blank_reason"]
                .as_str()
                .unwrap()
                .contains("edge-segments.2026-10-04.2")
        );
        let v = market_value(&Err("disk".into()), "KR");
        assert!(v["blank_reason"].as_str().unwrap().contains("disk"));
    }
}
