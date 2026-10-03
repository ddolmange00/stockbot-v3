//! `ui.symbol_plan.v1` — 종목 조건부 계획 (`plan/STR.md` STR-24 "심볼 화면 조건부
//! 계획"): `GET /api/v1/instrument/plan?market=KR|US&symbol=` answers, for one
//! instrument, **what the runner's own S04 rule waits for, where, on what
//! evidence, with which stop and which ladder** — in sentences built from
//! code templates (no model writes a word here) and numbers the kernels
//! produced. Nothing is judged, scored or ordered here; a value no producer
//! gives is `null` with its reason.
//!
//! Read only, like `ui.scenario_request.v1` and `ui.instrument_outlook.v1`:
//! the runner's databases are opened read-only, the lake through the runner's
//! boot backfill (the outlook's cached history), and the answer says it
//! changed nothing (`read_only`).
//!
//! # Where every number comes from
//!
//! | block | value | source |
//! |---|---|---|
//! | coordinates | entry · stop · target · expiry · invalidation | the runner's open S04 candidate's scenario (`ui.runtime_instrument.v1` row) when it has one (`basis.coordinates = RUNNER_CANDIDATE`), else `scenario::evaluate` over the same completed bars (`REQUEST_EVALUATION`) — the scenario route's own answer |
//! | `now` | scenario state · candidate state · entry state · Family · grade | the scenario evaluation; the runner's candidate row and the §3-3 grade document it restated (`Display::candidate_grade`) — a non-candidate has none and says so |
//! | `wait` | trigger, arm price, chase limit, conditions | the scenario's entry; `level_respect` (`+0.1 %`), the Family chase cap (`plan.rs` `chase_archetype` — F02 = 3.0 %), the package's `can_arm` / `can_trigger` guards in words ([`CONDITION_TEXTS`]) |
//! | `wait.zone` · `stop.zone` | the support/resistance zone at the trigger / at the stop's floor | `stock_data::structure::zones` over the completed bars (the chart overlay's wire form, `chart::zone_value`), nearest within the engine's own merge tolerance |
//! | `evidence.structure` | structure sources at those zones, the latest swing break | `market_structure` (observe-only, DAT-25) |
//! | `evidence.edge` | conditional frequencies with sample size and interval | the chart's MEA-16 overlay (`chart::edge::edge_overlay`) — the instrument's own events and the committed market cross-section; observe-only, never a gate |
//! | `stop` | the stop **as the current rule computes it** | the coordinates above — floor (`base_low`) − 0.4 ATR, at least 1.0 ATR under the entry; this module restates the formula, it never moves the stop |
//! | `ladder` | starter · main · leg 2 · leg 3 | the active package's tranche policy (`plans_starter`): `SWING_3_TRANCHE_V1` = one leg, the whole 1R; the starter-and-ladder kernel (`stock_strategy::swing_ladder` — `decide_starter`, `plan_starter_ladder`) on the runner's own inputs (key-level supports below the price, `FEATURE.atr_14` on the price grid), shown as the active plan or, when the active version does not plan it, in the `if_active` column |
//! | `reward` | target or none, TP rungs in R | the coordinates and the package's position policy (`tp1_r`, `tp2_r`, trail) |
//! | `against` | the evidence against | the facts above read by the fixed rules in [`rules_value`] (missing grade axes, small samples, an interval under one half, resistance inside the chase band or before the first take-profit, a stop wider than the 8 % cap, an ineligible Family, an untracked instrument, a bearish last swing break) |
//!
//! The last price is the latest completed daily close (the lake has no
//! intraday bars), as in the scenario route; `gaps[]` says so.

use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use chrono::Datelike;
use serde_json::{Map, Value, json};
use stock_analysis::edge::MarketEdge;
use stock_data::bar::Bar;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::edge::stats::EDGE_STATS_RULE;
use stock_data::structure::breakout::Detection;
use stock_data::structure::breakout_geometry::{LEVEL_BUFFER_BP, TRIGGER_BREAK_BUFFER_BP};
use stock_data::structure::key_levels::{KeyLevelInputs, build_key_levels};
use stock_data::structure::level_map::{KeyLevels, ZoneRole, build_structures_below};
use stock_data::structure::market_structure::{
    Depth, STRUCTURE_RULE, build_market_structure, structure_zone_evidence,
};
use stock_data::structure::zones::{ZONE_RULE, Zone, ZoneSet, build_zones};
use stock_data::tick::round_to_market_tick;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::family::Family;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};
use stock_strategy::ir::NormalizedStrategyIr;
use stock_strategy::policy_params::PositionPolicyParams;
use stock_strategy::swing_ladder::{
    ApproachSide, LadderGeometry, StarterFacts, StarterGrade, StarterLadderInput, decide_starter,
    plan_starter_ladder, split_quantities,
};

use super::analysis::chart::edge::{EdgeInput, edge_overlay};
use super::analysis::{self, COMPOSITE_KIND, bot, chart, last, read_model};
use super::outlook::{self, px_text, reason_word, zone_px};
use super::runtime::Answer;
use super::scenario::{self, Evaluation, bp, feature_atr, local_date_text, px};
use super::server::AppState;
use crate::composition::derive::{KR_TURNOVER_FLOOR_KRW, US_TURNOVER_FLOOR_USD, lane_breakout};
use crate::composition::derive_acc::walk;
use crate::composition::discovery::weeks_before;
use crate::composition::plan::{
    ChaseArchetype, MAX_STOP_WIDTH_BP, STARTER_LADDER_POLICIES, chase_archetype, plans_starter,
};
use crate::legacy_import::SourceStatus;

/// `ui.symbol_plan.v1`.
pub const SYMBOL_PLAN: &str = "ui.symbol_plan.v1";
/// The template and reading-rule revision of this model (a change of any
/// sentence, rule or field bumps it).
pub const PLAN_RULE: &str = "symbol_plan.2026-10-03.1";
/// The authored S04 version whose capital policy plans the starter and the
/// ladder (`strategies/packages/S04_SWING_BREAKOUT/1.1.0` — the test below
/// compiles it and checks its tranche policy).
pub const LADDER_PACKAGE_VERSION: &str = "1.1.0";
/// [`rules_value`] `EDGE_CI_LOW`: an interval whose lower end is under this
/// share is listed against (a reading rule, not a gate).
pub const CI_HALF: f64 = 0.5;
/// Basis points in one.
const BP: i128 = 10_000;

/// The package guards this module can state in words, by their exact text
/// (`[entry] can_arm` / `can_trigger` of S04 1.0.0 and 1.1.0). A guard not
/// listed is carried raw with "no template" — never guessed.
pub const CONDITION_TEXTS: [(&str, &str); 2] = [
    (
        "level_respect AND (rvol_band == 'CONFIRMED' OR rvol_band == 'SOFT_ZONE')",
        "ARM",
    ),
    (
        "resistance_break AND tick_rvol >= 2.0 AND session_turnover >= turnover_floor",
        "TRIGGER",
    ),
];

// ── the route ────────────────────────────────────────────────────────────────

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn plan_route(
    State(state): State<AppState>,
    query: QueryPairs,
    headers: HeaderMap,
) -> Response {
    read_model(
        state,
        query,
        headers,
        COMPOSITE_KIND,
        SYMBOL_PLAN,
        |store, pairs, now_us| {
            let inst = analysis::instrument(last(pairs, "market"), last(pairs, "symbol"))?;
            let root = store.instrument().root().to_path_buf();
            let names = store.names();
            let inputs = outlook::Inputs {
                config: store.runtime_config(),
                root: &root,
                names: &names,
            };
            read(&inputs, &inst, now_us)
        },
    )
    .await
}

/// The route, merged into the server's router.
pub fn routes() -> Router<AppState> {
    Router::new().route("/api/v1/instrument/plan", get(plan_route))
}

// ── the runner's side ───────────────────────────────────────────────────────

/// What the runner holds for the instrument, as `ui.runtime_instrument.v1`
/// reads it: its open S04 candidate (the one with a scenario first, in the
/// cards' order) and the grade document restated for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunnerView {
    /// `READY` | `NOT_READY` | `NOT_CONFIGURED` | `UNREADABLE`.
    pub status: String,
    pub blank_reason: Option<String>,
    pub tracked: Option<bool>,
    pub tracked_blank_reason: Option<String>,
    /// The candidate row (`runtime::candidate_row` + display decoration).
    pub candidate: Option<Value>,
    /// The candidate's grade document (`Display::candidate_grade`).
    pub grade: Option<Value>,
}

impl RunnerView {
    /// No runner facts, and why.
    pub fn unavailable(status: &str, reason: String) -> RunnerView {
        RunnerView {
            status: status.to_string(),
            blank_reason: Some(reason),
            ..RunnerView::default()
        }
    }

    /// From a `ui.runtime_instrument.v1` `data` and its grade documents.
    pub fn from_read(data: &Value, grades: &BTreeMap<String, Value>, strategy_id: &str) -> Self {
        let source = &data["runtime_source"];
        let open: Vec<&Value> = data["open"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|row| row["strategy_id"].as_str() == Some(strategy_id))
            .collect();
        let candidate = open
            .iter()
            .find(|row| row["scenario"].is_object())
            .or_else(|| open.first())
            .map(|row| (*row).clone());
        let grade = candidate
            .as_ref()
            .and_then(|row| row["candidate_id"].as_str())
            .and_then(|id| grades.get(id))
            .cloned();
        RunnerView {
            status: source["status"].as_str().unwrap_or("NOT_READY").to_string(),
            blank_reason: source["blank_reason"].as_str().map(str::to_string),
            tracked: data["tracked"].as_bool(),
            tracked_blank_reason: data["tracked_blank_reason"].as_str().map(str::to_string),
            candidate,
            grade,
        }
    }
}

// ── small helpers ───────────────────────────────────────────────────────────

fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// A decimal price string (`scenario::px`, `runtime::fixed`) at `scale`;
/// `None` for anything else (more decimals than the scale included).
pub fn parse_price(text: &str, scale: u8) -> Option<Price> {
    let (negative, body) = text
        .strip_prefix('-')
        .map_or((false, text), |rest| (true, rest));
    let (int, frac) = body.split_once('.').unwrap_or((body, ""));
    if int.is_empty()
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let frac = frac.trim_end_matches('0');
    if frac.len() > usize::from(scale) {
        return None;
    }
    let mut raw: i128 = int.parse().ok()?;
    for _ in 0..scale {
        raw = raw.checked_mul(10)?;
    }
    let mut digits = frac.to_string();
    while digits.len() < usize::from(scale) {
        digits.push('0');
    }
    if !digits.is_empty() {
        raw = raw.checked_add(digits.parse::<i128>().ok()?)?;
    }
    if negative {
        raw = -raw;
    }
    Fixed::new(i64::try_from(raw).ok()?, scale).ok()
}

/// A price for reading: separators, the market's unit.
fn money(market: MarketId, price: Price) -> String {
    let text = px_text(&px(price));
    match market {
        MarketId::Kr => format!("{text}원"),
        MarketId::Us => format!("${text}"),
    }
}

/// A zone bound for reading (at most two decimals), the market's unit.
fn zone_money(market: MarketId, text: &str) -> String {
    let text = zone_px(text);
    match market {
        MarketId::Kr => format!("{text}원"),
        MarketId::Us => format!("${text}"),
    }
}

/// Basis points as a signed percent with one decimal (half away from zero).
fn pct(bp: i64) -> String {
    let tenths = (bp.abs() + 5) / 10;
    let sign = match bp.signum() {
        1 => "+",
        -1 => "-",
        _ => "",
    };
    format!("{sign}{}.{}%", tenths / 10, tenths % 10)
}

/// Basis points as an unsigned percent with one decimal.
fn pct_abs(bp: i64) -> String {
    let tenths = (bp.abs() + 5) / 10;
    format!("{}.{}%", tenths / 10, tenths % 10)
}

/// A share (0–1) as a whole percent.
fn share(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

/// `entry + r × (entry − stop)` (the scenario route's `take_profit` rule,
/// truncated toward zero at the price scale).
fn take_profit(entry: Price, stop: Price, r_ppm: u32) -> Option<Price> {
    let risk = i128::from(entry.raw()) - i128::from(stop.raw());
    if risk <= 0 {
        return None;
    }
    let raw = i128::from(entry.raw()) + risk * i128::from(r_ppm) / 1_000_000;
    Fixed::new(i64::try_from(raw).ok()?, entry.scale()).ok()
}

/// `tick_floor(entry × (10 000 + cap) / 10 000)` — the planner's main-entry
/// limit (`composition/plan.rs` `chase_limit`, same formula, read only).
fn chase_limit(entry: Price, cap_bp: u32, market: MarketId) -> Option<Price> {
    let raw = i128::from(entry.raw()) * (BP + i128::from(cap_bp)) / BP;
    let capped = Price::new(i64::try_from(raw).ok()?, entry.scale()).ok()?;
    round_to_market_tick(market, capped, RoundMode::Down).ok()
}

/// `price × (10 000 + bp) / 10 000` exactly when it lands on the scale,
/// else rounded `mode` at the scale (a threshold, not a traded price).
fn scaled(price: Price, bp_delta: i64, mode: RoundMode) -> Option<Price> {
    let num = i128::from(price.raw()) * (BP + i128::from(bp_delta));
    let raw = match mode {
        RoundMode::Up => (num + BP - 1).div_euclid(BP),
        _ => num.div_euclid(BP),
    };
    Fixed::new(i64::try_from(raw).ok()?, price.scale()).ok()
}

/// `FEATURE.atr_14` (the fact value) on the price grid, as the runner hands
/// it to the ladder (`runner.rs` starters: normalized, or rounded up).
fn atr_on_grid(fact: Fixed, scale: u8) -> Option<i128> {
    let value = if fact.scale() <= scale {
        fact.normalize_to(scale).ok()?
    } else {
        let factor = 10_i64.checked_pow(u32::from(fact.scale() - scale))?;
        fact.round_to_tick(factor, RoundMode::Up)
            .ok()?
            .normalize_to(scale)
            .ok()?
    };
    Some(i128::from(value.raw()))
}

fn turnover_floor_text(market: MarketId) -> String {
    match market {
        MarketId::Kr => format!("{}억원", KR_TURNOVER_FLOOR_KRW / 100_000_000),
        MarketId::Us => format!("{}만 달러", US_TURNOVER_FLOOR_USD / 10_000),
    }
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

// ── zones ───────────────────────────────────────────────────────────────────

/// The engine's merge tolerance (`merge_atr × ATR(as-of)`) in raw units.
fn tolerance(set: &ZoneSet, scale: u8) -> i64 {
    set.atr.map_or(0, |atr| {
        let raw = atr.stat() * set.params.merge_atr * 10f64.powi(i32::from(scale));
        if raw.is_finite() && raw > 0.0 {
            raw.floor() as i64
        } else {
            0
        }
    })
}

/// The zone at `price` within the tolerance: the preferred role first, then
/// the nearest box, the strongest, the newest.
fn zone_at(set: &ZoneSet, price: Price, prefer: ZoneRole, tol: i64) -> Option<&Zone> {
    let p = price.raw();
    set.zones
        .iter()
        .filter(|z| z.lo.raw() - tol <= p && p <= z.hi.raw() + tol)
        .min_by_key(|z| {
            let distance = if p < z.lo.raw() {
                z.lo.raw() - p
            } else if p > z.hi.raw() {
                p - z.hi.raw()
            } else {
                0
            };
            (
                z.role() != Some(prefer),
                distance,
                Reverse(z.strength),
                Reverse(z.ordinal),
            )
        })
}

/// A zone's rank in its side's list (1 = nearest), 0 when it has no role.
fn rank_of(set: &ZoneSet, zone: &Zone) -> usize {
    let list = match zone.role() {
        Some(ZoneRole::Support) => set.supports(),
        Some(ZoneRole::Resistance) => set.resistances(),
        _ => return 0,
    };
    list.iter()
        .position(|z| z.ordinal == zone.ordinal)
        .map_or(0, |i| i + 1)
}

/// A zone in words: box, role/state, touches, sources.
fn zone_words(market: MarketId, zone: &Value) -> String {
    let role = match (str_of(zone, "role"), str_of(zone, "state")) {
        (_, Some("BROKEN")) => "이탈한 존",
        (Some("SUPPORT"), Some("FLIPPED")) => "지지로 바뀐 존",
        (Some("RESISTANCE"), Some("FLIPPED")) => "저항으로 바뀐 존",
        (Some("SUPPORT"), _) => "지지 존",
        (Some("RESISTANCE"), _) => "저항 존",
        _ => "존",
    };
    let sources: Vec<&str> = zone["sources"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(source_word)
        .collect();
    format!(
        "{role} {}~{}(접촉 {}회{})",
        str_of(zone, "lo").map_or("—".into(), |t| zone_money(market, t)),
        str_of(zone, "hi").map_or("—".into(), |t| zone_money(market, t)),
        zone["touches"].as_u64().unwrap_or(0),
        if sources.is_empty() {
            String::new()
        } else {
            format!("·근거 {}", sources.join("·"))
        }
    )
}

/// A zone or structure source name in words (the desk's `ZONE_SOURCE_LABEL`
/// words, so a source reads the same on the chart and here).
fn source_word(name: &str) -> &str {
    match name {
        "swing_low" => "스윙 저점",
        "swing_high" => "스윙 고점",
        "weekly_support" => "주봉 스윙 저점",
        "weekly_resistance" => "주봉 스윙 고점",
        "support" => "검출 베이스 저점",
        "resistance" => "검출 돌파선",
        "prior_high" => "전일 고가",
        "prior_low" => "전일 저가",
        "ma_support" => "아래 이동평균",
        "ma_resistance" => "위 이동평균",
        "trendline_support" => "아래 추세선",
        "trendline_resistance" => "위 추세선",
        "bos" => "구조 돌파(BOS)",
        "choch" => "추세 전환 돌파(CHoCH)",
        "liquidity_sweep" => "유동성 스윕",
        "equal_highs" => "동일 고점",
        "equal_lows" => "동일 저점",
        "order_block" => "오더블록",
        "fair_value_gap" => "FVG",
        other => other,
    }
}

// ── edge (MEA-16, observe-only) ─────────────────────────────────────────────

fn group<'v>(scope: &'v Value, kind: &str, side: &str, condition: &str) -> Option<&'v Value> {
    scope["groups"].as_array()?.iter().find(|g| {
        str_of(g, "kind") == Some(kind)
            && str_of(g, "side") == Some(side)
            && str_of(g, "condition") == Some(condition)
    })
}

/// One scope's estimate in words; `short` drops a blank scope's reason.
fn estimate_words(
    scope_word: &str,
    scope: &Value,
    estimate: Option<&Value>,
    short: bool,
) -> String {
    if let Some(reason) = scope["blank_reason"].as_str() {
        return if short {
            format!("{scope_word} 통계 없음")
        } else {
            format!("{scope_word} 통계 없음({reason})")
        };
    }
    let Some(e) = estimate else {
        return format!("{scope_word} 같은 조건의 사건 없음");
    };
    let n = e["n"].as_u64().unwrap_or(0);
    let n_eff = e["n_eff"]
        .as_f64()
        .map_or("—".to_string(), |v| format!("{v:.1}"));
    match (
        str_of(e, "status"),
        e["rate"].as_f64(),
        e["ci_lo"].as_f64(),
        e["ci_hi"].as_f64(),
    ) {
        (Some("NO_ESTIMATE"), ..) | (_, None, ..) => {
            format!(
                "{scope_word} 표본 {n}건(유효 {n_eff}) — 유효 표본 10 미만이라 비율을 내지 않음"
            )
        }
        (status, Some(rate), Some(lo), Some(hi)) => format!(
            "{scope_word} {}(표본 {n}건·유효 {n_eff}, 95% 구간 {}~{}){}",
            share(rate),
            share(lo),
            share(hi),
            if status == Some("LOW_SAMPLE") {
                " · 표본 적음"
            } else {
                ""
            }
        ),
        _ => format!("{scope_word} 구간 없음"),
    }
}

/// One edge item: a group in the instrument's own history and in the
/// market's cross-section.
fn edge_item(
    id: &str,
    label: &str,
    meaning: &str,
    key: (&str, &str, &str),
    overlay: &Value,
) -> Value {
    let (kind, side, condition) = key;
    let own = group(&overlay["self"], kind, side, condition);
    let market = group(&overlay["market"], kind, side, condition);
    let estimate = |g: Option<&Value>| g.map_or(Value::Null, |g| g["overall"].clone());
    let words = |short: bool| {
        format!(
            "{label} — {} · {}",
            estimate_words(
                "이 종목",
                &overlay["self"],
                own.map(|g| &g["overall"]),
                short
            ),
            estimate_words(
                "시장 단면",
                &overlay["market"],
                market.map(|g| &g["overall"]),
                short
            ),
        )
    };
    let measured = own.is_some_and(|g| g["overall"]["rate"].is_number())
        || market.is_some_and(|g| g["overall"]["rate"].is_number());
    json!({
        "id": id,
        "label": label,
        "meaning": meaning,
        "kind": kind,
        "side": side,
        "condition": condition,
        "self": estimate(own),
        "self_events": own.and_then(|g| g["events"].as_u64()),
        "market": estimate(market),
        "market_as_of": overlay["market"]["as_of"].clone(),
        "self_blank_reason": overlay["self"]["blank_reason"].clone(),
        "market_blank_reason": overlay["market"]["blank_reason"].clone(),
        "measured": measured,
        "text": words(false),
        "short": words(true),
    })
}

/// The zone's edge key (`ZONE_RETEST`, side, the condition its next retest
/// counts under) from the overlay's zone entries, or why none.
fn zone_edge_key(overlay: &Value, zone: &Zone) -> Result<(String, String), String> {
    let id = format!("z{}", zone.ordinal);
    let entry = overlay["zones"]
        .as_array()
        .and_then(|zones| zones.iter().find(|z| str_of(z, "zone_id") == Some(&id)));
    match entry {
        Some(e) => match (str_of(e, "side"), str_of(e, "condition")) {
            (Some(side), Some(condition)) => Ok((side.to_string(), condition.to_string())),
            _ => Err(str_of(e, "blank_reason")
                .unwrap_or("이 존의 사건 조건 없음")
                .to_string()),
        },
        None => Err("통계 목록(위·아래 각 3개·최근 이탈) 밖의 존".to_string()),
    }
}

// ── the plan ────────────────────────────────────────────────────────────────

/// Everything [`compose`] reads.
pub struct PlanInput<'a> {
    pub market: MarketId,
    /// The scenario package (the runner's first scenario package).
    pub strategy_id: &'a str,
    pub ir: &'a NormalizedStrategyIr,
    /// Completed daily bars, oldest first (the runner's backfill lane).
    pub d1: &'a [Bar],
    /// Completed weekly bars, oldest first.
    pub w1: &'a [Bar],
    pub calendar: &'a dyn MarketCalendar,
    pub now_ns: i64,
    pub runner: &'a RunnerView,
    /// The market's committed MEA-16 summaries (`None` = never computed).
    pub market_edge: &'a Result<Option<Arc<MarketEdge>>, String>,
}

/// The coordinates the plan states and where they came from.
struct Coordinates {
    source: &'static str,
    entry: Price,
    stop: Option<Price>,
    target: Option<Price>,
    expiry_at: Value,
    expired: bool,
    invalidation: Vec<(String, String)>,
}

fn coordinates(input: &PlanInput<'_>, s04: &Value, scale: u8) -> Option<Coordinates> {
    let runner = input
        .runner
        .candidate
        .as_ref()
        .and_then(|row| row.get("scenario"))
        .filter(|s| s.is_object());
    if let Some(s) = runner
        && let Some(entry) = str_of(s, "entry").and_then(|t| parse_price(t, scale))
    {
        let expiry = s["expiry_at"].clone();
        let expired = expiry
            .as_str()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            .and_then(|t| t.timestamp_nanos_opt())
            .is_some_and(|ns| ns <= input.now_ns);
        return Some(Coordinates {
            source: "RUNNER_CANDIDATE",
            entry,
            stop: str_of(s, "stop").and_then(|t| parse_price(t, scale)),
            target: str_of(s, "target").and_then(|t| parse_price(t, scale)),
            expiry_at: expiry,
            expired,
            invalidation: s["invalidation"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|i| {
                    Some((
                        str_of(i, "kind")?.to_string(),
                        str_of(i, "spec")?.to_string(),
                    ))
                })
                .collect(),
        });
    }
    let s = s04.get("scenario").filter(|s| s.is_object())?;
    let entry = str_of(s, "entry").and_then(|t| parse_price(t, scale))?;
    Some(Coordinates {
        source: "REQUEST_EVALUATION",
        entry,
        stop: str_of(s, "stop").and_then(|t| parse_price(t, scale)),
        target: str_of(s, "target").and_then(|t| parse_price(t, scale)),
        expiry_at: s["expiry_at"].clone(),
        expired: s["expired"].as_bool().unwrap_or(false),
        invalidation: input
            .ir
            .scenario
            .invalidation
            .iter()
            .map(|c| (c.kind.code().to_string(), c.spec.clone()))
            .collect(),
    })
}

/// The runner's Family on the candidate row, when stamped.
fn runner_family(runner: &RunnerView) -> Option<(Family, String)> {
    let family = runner.candidate.as_ref()?.get("family")?;
    let code = str_of(family, "family")?;
    Some((Family::from_code(code).ok()?, code.to_string()))
}

/// The §5-2 starter grade the runner reads from the grade document.
fn starter_grade(grade: Option<&Value>) -> Option<StarterGrade> {
    match grade.and_then(|g| str_of(g, "starter_grade")) {
        Some("A") => Some(StarterGrade::A),
        Some("B") => Some(StarterGrade::B),
        Some("C") => Some(StarterGrade::C),
        _ => None,
    }
}

/// The package's guard expression in words (`CONDITION_TEXTS`).
fn condition_value(
    market: MarketId,
    role: &str,
    expression: Option<&str>,
    entry: Price,
    arm: Option<Price>,
) -> Value {
    let Some(expression) = expression else {
        return json!({"code": role, "expression": null, "text": null, "blank_reason": "패키지에 이 조건식이 없음"});
    };
    let known = CONDITION_TEXTS
        .iter()
        .find(|(text, _)| *text == expression)
        .map(|(_, code)| *code);
    let text = match known {
        Some("ARM") => Some(format!(
            "15분봉 종가가 {}(트리거 +{}) 이상으로 마감하고 거래량 배수 구간이 '확인' 또는 '중간'이면 무장",
            arm.map_or("—".into(), |p| money(market, p)),
            pct_abs(LEVEL_BUFFER_BP)
        )),
        Some("TRIGGER") => Some(format!(
            "무장 뒤 15분봉 종가 {} 이상 · 발화 틱 거래량 배수 2.0 이상 · 장중 누적 거래대금 {} 이상이면 진입 신호",
            money(market, entry),
            turnover_floor_text(market)
        )),
        _ => None,
    };
    json!({
        "code": role,
        "expression": expression,
        "text": text,
        "blank_reason": if text.is_none() { json!("이 조건식의 문장 틀 없음 — 원 식 그대로") } else { Value::Null },
    })
}

/// `ui.symbol_plan.v1` `data` (without the identity) over bars already read.
/// Pure: the same inputs give the same answer.
#[allow(clippy::too_many_lines)]
pub fn compose(input: &PlanInput<'_>) -> Value {
    let market = input.market;
    let s04 = scenario::evaluate(&Evaluation {
        market,
        ir: input.ir,
        d1: input.d1,
        w1: input.w1,
        calendar: input.calendar,
        now_ns: input.now_ns,
    });
    let mut gaps: Vec<Value> = vec![
        gap(
            "last_price",
            "마지막 가격 = 마지막 완료 일봉 종가 — 러너는 15분봉 종가·실시간 호가로 판정한다(저장된 분봉 없음)",
        ),
        gap(
            "quantity",
            "수량은 러너 계좌 자본·호가·거래대금으로 발주 직전에 정함 — 계획은 비중 규칙만 싣는다",
        ),
    ];
    let package = package_facts(input);
    let Some(latest) = input.d1.last() else {
        return not_ready(&s04, package, gaps, "lake 에 이 종목의 완료 일봉이 없음");
    };
    let scale = latest.close().scale();
    let close = latest.close();
    let as_of_date = local_date_text(market, latest.ts_ns());
    let today = local_datetime(input.now_ns, market_tz(market)).date_naive();
    let last_day = local_datetime(latest.ts_ns(), market_tz(market)).date_naive();
    let expected = walk(input.calendar, today, false);
    let fresh = expected.map(|e| last_day >= e);
    let label = |i: usize| {
        input.d1.get(i).map_or(Value::Null, |bar| {
            json!(local_date_text(market, bar.ts_ns()))
        })
    };

    // ── the kernels' facts ──
    let atr = feature_atr(input.d1);
    let breakout = lane_breakout(input.d1, input.calendar).ok();
    let weeks = weeks_before(input.w1, latest, input.calendar, market);
    let level_detections: Vec<Detection> = match breakout.as_ref() {
        Some(b) => match &b.live {
            Some(live) => vec![Detection {
                detector: live.detector,
                breakout_level: live.level,
                base_low: live.base_low,
                bar_index: input.d1.len() - 1,
                bar_ts_ns: latest.ts_ns(),
            }],
            None => b.today.clone(),
        },
        None => Vec::new(),
    };
    let key_levels = |detections: &[Detection]| -> Option<KeyLevels> {
        build_key_levels(
            &KeyLevelInputs {
                d1: input.d1,
                w1: weeks?,
                price: close,
                atr: atr.map(|(_, a)| a),
                detections,
            },
            None,
        )
        .ok()
    };
    let display_levels = key_levels(&level_detections);
    let zone_set = build_zones(input.d1, display_levels.as_ref(), None).ok();
    let days: Option<Vec<i32>> = input
        .d1
        .iter()
        .map(|bar| stock_analysis::time::parse_date(&local_date_text(market, bar.ts_ns())).ok())
        .collect();
    let edge = match &days {
        Some(days) => edge_overlay(
            input.d1,
            0,
            zone_set.as_ref(),
            &EdgeInput {
                market: market.code(),
                days: days.clone(),
                market_stats: input.market_edge.clone(),
            },
        ),
        None => {
            json!({"self": {"groups": [], "blank_reason": "거래일을 해석할 수 없는 봉"}, "market": {"groups": [], "blank_reason": "거래일을 해석할 수 없는 봉"}, "zones": []})
        }
    };
    let week_keys: Option<Vec<i64>> = input
        .d1
        .iter()
        .map(|bar| {
            let week = local_datetime(bar.ts_ns(), market_tz(market))
                .date_naive()
                .iso_week();
            Some(i64::from(week.year()) * 100 + i64::from(week.week()))
        })
        .collect();
    let structure = build_market_structure(input.d1, week_keys.as_deref(), 0, None).ok();
    let zone_evidence = match (&zone_set, &structure) {
        (Some(set), Some(ms)) => structure_zone_evidence(set, ms).unwrap_or_default(),
        _ => Vec::new(),
    };
    let structure_sources = |zone: &Zone| -> Vec<&'static str> {
        zone_evidence
            .iter()
            .find(|e| e.ordinal == zone.ordinal)
            .map(|e| e.sources.iter().map(|s| s.name()).collect())
            .unwrap_or_default()
    };
    let last_swing_break = structure.as_ref().and_then(|ms| {
        ms.breaks
            .iter()
            .rev()
            .find(|b| b.depth == Depth::Swing)
            .map(|b| {
                json!({
                    "type": b.kind.code(),
                    "direction": b.direction.code(),
                    "level": px(b.level),
                    "at": label(b.idx),
                })
            })
    });

    // ── the runner ──
    let runner = input.runner;
    let candidate = runner.candidate.as_ref();
    let family = runner_family(runner);
    let eligible_families: Vec<&str> = match &input.ir.entry.eligible_families {
        stock_strategy::ir::FamilyGate::Allow(families) => {
            families.iter().map(|f| f.code()).collect()
        }
        stock_strategy::ir::FamilyGate::NotDeclared => Vec::new(),
    };
    let grade_doc = runner.grade.as_ref().filter(|g| !g["grade"].is_null());
    let grade_value = grade_value(runner, grade_doc);

    let coords = coordinates(input, &s04, scale);
    let s04_status = str_of(&s04, "status").unwrap_or("NOT_READY");
    let s04_code = s04["verdict"]["code"].clone();
    let s04_reason = str_of(&s04["verdict"], "reason").map(str::to_string);
    if let Some(c) = &coords
        && c.source == "RUNNER_CANDIDATE"
        && let Some(own) = s04.get("scenario").filter(|s| s.is_object())
        && (str_of(own, "entry") != Some(px(c.entry).as_str())
            || str_of(own, "stop") != c.stop.map(px).as_deref())
    {
        gaps.push(gap(
            "coordinates",
            "러너 후보의 좌표와 지금 일봉으로 다시 계산한 좌표가 다름 — 러너 값(후보가 만들어질 때 고정)을 싣는다",
        ));
    }
    let status = match (&coords, s04_status) {
        (Some(c), _) if !c.expired => "PLAN",
        (_, "NOT_READY") if coords.is_none() => "NOT_READY",
        _ => "NO_PLAN",
    };

    let now = json!({
        "scenario": {
            "status": s04_status,
            "code": s04_code,
            "reason": s04_reason,
            "state": s04.get("scenario").and_then(|s| s.get("state")).cloned().unwrap_or(Value::Null),
            "detection": s04["detection"].clone(),
        },
        "runner": {
            "status": runner.status,
            "blank_reason": runner.blank_reason,
            "tracked": runner.tracked,
            "tracked_blank_reason": runner.tracked_blank_reason,
            "candidate_id": candidate.and_then(|c| c.get("candidate_id")).cloned(),
            "state": candidate.and_then(|c| c.get("state")).cloned(),
            "entry_state": candidate.and_then(|c| c.get("entry_state")).cloned(),
            "last_why_not": candidate.and_then(|c| c.get("last_why_not")).cloned(),
            "family": family.as_ref().map(|(_, code)| code.clone()),
            "family_at": candidate.and_then(|c| c.get("family")).and_then(|f| f.get("at")).cloned(),
            "family_eligible": family.as_ref().map(|(f, _)| eligible_families.contains(&f.code())),
            "family_blank_reason": if family.is_some() { Value::Null } else {
                json!("가격 행동 유형(60분봉)은 러너 후보 행에만 찍힘 — 이 종목의 러너 후보 행에 없음")
            },
            "eligible_families": eligible_families,
            "candidate_blank_reason": if candidate.is_some() { Value::Null } else {
                json!(runner.tracked_blank_reason.clone().or_else(|| runner.blank_reason.clone()).unwrap_or_else(|| "러너에 이 종목의 열린 S04 후보 없음".to_string()))
            },
        },
        "grade": grade_value,
    });

    // ── zones at the coordinates ──
    let tol = zone_set.as_ref().map_or(0, |set| tolerance(set, scale));
    let zone_json = |zone: &Zone| -> Value {
        let set = zone_set.as_ref().expect("a zone comes from the set");
        let mut v = chart::zone_value(zone, rank_of(set, zone), set.as_of_idx, &label);
        v["structure_sources"] = json!(structure_sources(zone));
        v
    };
    let trigger_zone = coords.as_ref().and_then(|c| {
        zone_set
            .as_ref()
            .and_then(|set| zone_at(set, c.entry, ZoneRole::Resistance, tol))
    });
    let floor = s04
        .get("scenario")
        .and_then(|s| str_of(s, "floor"))
        .and_then(|t| parse_price(t, scale));
    let floor_source = s04
        .get("scenario")
        .and_then(|s| str_of(s, "floor_source"))
        .map(str::to_string);
    // The stop's zone: at the support floor the stop hangs from (a found
    // `base_low`), else at the stop itself — never the trigger's own zone.
    let stop_anchor = coords.as_ref().and_then(|c| {
        if c.source == "REQUEST_EVALUATION" && floor_source.as_deref() == Some("base_low") {
            floor.or(c.stop)
        } else {
            c.stop
        }
    });
    let stop_zone = stop_anchor
        .and_then(|p| {
            zone_set
                .as_ref()
                .and_then(|set| zone_at(set, p, ZoneRole::Support, tol))
        })
        .filter(|z| trigger_zone.is_none_or(|t| t.ordinal != z.ordinal));

    // ── wait ──
    let chase_cap_bp = ChaseArchetype::Breakout.cap_bp();
    let chase = coords
        .as_ref()
        .and_then(|c| chase_limit(c.entry, chase_cap_bp, market));
    let arm_price = coords
        .as_ref()
        .and_then(|c| scaled(c.entry, LEVEL_BUFFER_BP, RoundMode::Up));
    let invalid_price = coords
        .as_ref()
        .and_then(|c| scaled(c.entry, -TRIGGER_BREAK_BUFFER_BP, RoundMode::Up));
    let wait = wait_value(
        input,
        coords.as_ref(),
        close,
        chase,
        arm_price,
        trigger_zone.map(&zone_json),
        &s04,
        zone_set.as_ref(),
        tol,
        &zone_json,
    );

    // ── evidence ──
    let mut items = Vec::new();
    if let Some(zone) = trigger_zone {
        match zone_edge_key(&edge, zone) {
            Ok((side, condition)) => items.push(edge_item(
                "trigger_zone",
                if side == "BEAR" { "트리거 존 되밀림" } else { "트리거 존 지지 반응" },
                if side == "BEAR" {
                    "존에 다시 닿은 뒤 10봉 안에 아래로 1 ATR 밀린 비율 — 높을수록 돌파에 불리"
                } else {
                    "존에 다시 닿은 뒤 10봉 안에 위로 1 ATR 반등한 비율"
                },
                ("ZONE_RETEST", &side, &condition),
                &edge,
            )),
            Err(reason) => items.push(json!({"id": "trigger_zone", "label": "트리거 존", "text": format!("트리거 존 통계 없음 — {reason}"), "self": null, "market": null})),
        }
    }
    items.push(edge_item(
        "breakout_retest",
        "돌파 뒤 리테스트 반등",
        "스윙 고점을 종가로 넘은 뒤 10봉 안 되돌림에서 위로 1 ATR 반등이 먼저 나온 비율",
        ("BOS_RETEST", "BULL", "SWING"),
        &edge,
    ));
    if let Some(zone) = stop_zone {
        match zone_edge_key(&edge, zone) {
            Ok((side, condition)) => items.push(edge_item(
                "stop_zone",
                "손절 근거 존 지지 반응",
                "존에 다시 닿은 뒤 10봉 안에 위로 1 ATR 반등한 비율",
                ("ZONE_RETEST", &side, &condition),
                &edge,
            )),
            Err(reason) => items.push(json!({"id": "stop_zone", "label": "손절 근거 존", "text": format!("손절 근거 존 통계 없음 — {reason}"), "self": null, "market": null})),
        }
    }
    let evidence = json!({
        "zone_rule": ZONE_RULE,
        "structure": {
            "rule_version": STRUCTURE_RULE,
            "role": "OBSERVE_ONLY",
            "last_swing_break": last_swing_break,
            "trigger_zone_sources": trigger_zone.map(&structure_sources),
            "stop_zone_sources": stop_zone.map(&structure_sources),
            "blank_reason": if structure.is_none() { json!("시장구조 계산 불가") } else { Value::Null },
        },
        "edge": {
            "role": "OBSERVE_ONLY",
            "rule_version": EDGE_STATS_RULE,
            "rule": chart::edge::EDGE_RULE_TEXT,
            "items": items,
            "market_as_of": edge["market"]["as_of"].clone(),
            "blank_reason": edge["blank_reason"].clone(),
        },
        "text": evidence_text(market, trigger_zone.map(&zone_json).as_ref(), &items, last_swing_break.as_ref()),
        "headline": evidence_headline(&items, last_swing_break.as_ref()),
    });

    // ── stop ──
    let stop = stop_value(
        market,
        coords.as_ref(),
        chase,
        floor,
        floor_source.as_deref(),
        &s04,
        stop_zone.map(&zone_json),
    );

    // ── ladder ──
    let ladder = ladder_value(
        input,
        &package,
        coords.as_ref(),
        close,
        chase,
        atr.map(|(fact, _)| fact),
        family.as_ref().map(|(f, _)| *f),
        grade_doc,
        &key_levels(breakout.as_ref().map_or(&[][..], |b| &b.today[..])),
    );

    // ── reward · invalidation · expiry ──
    let reward = reward_value(input, coords.as_ref());
    let invalidation = invalidation_value(
        input,
        coords.as_ref(),
        invalid_price,
        floor,
        floor_source.as_deref(),
    );
    let expiry = expiry_value(market, coords.as_ref(), &s04);

    // ── against ──
    let against = against_value(
        input,
        coords.as_ref(),
        chase,
        zone_set.as_ref(),
        grade_doc,
        family.as_ref(),
        &eligible_families,
        &items,
        last_swing_break.as_ref(),
        &reward,
        fresh,
    );

    // ── chart ──
    let chart_value = chart_value(
        market,
        coords.as_ref(),
        chase,
        &ladder,
        &reward,
        trigger_zone.map(&zone_json),
        stop_zone.map(&zone_json),
    );

    let basis = json!({
        "bars": "LAKE_COMPLETED_D1",
        "d1_count": input.d1.len(),
        "last_trade_date": as_of_date,
        "last_close": px(close),
        "last_price_basis": "D1_CLOSE",
        "expected_session": expected.map(|d| d.to_string()),
        "fresh": fresh,
        "coordinates": coords.as_ref().map(|c| c.source),
        "evaluated_at": scenario::at(input.now_ns),
    });
    let mut out = json!({
        "rule": PLAN_RULE,
        "status": status,
        "status_reason": {
            "code": match status { "PLAN" => Value::Null, _ => s04_code.clone() },
            "reason": match status {
                "PLAN" => Value::Null,
                _ if coords.as_ref().is_some_and(|c| c.expired) => json!("시나리오 유효기간이 지남 — 러너는 이 후보를 닫는다"),
                _ => json!(s04_reason),
            },
        },
        "basis": basis,
        "package": package,
        "now": now,
        "wait": wait,
        "evidence": evidence,
        "stop": stop,
        "ladder": ladder,
        "reward": reward,
        "invalidation": invalidation,
        "expiry": expiry,
        "against": against,
        "chart": chart_value,
        "rules": rules_value(),
        "gaps": gaps,
    });
    let summary = summary_lines(market, &out, close, &as_of_date, &s04);
    out["summary"] = Value::Array(summary);
    out
}

/// The package facts the plan names.
fn package_facts(input: &PlanInput<'_>) -> Value {
    let tranche = match &input.ir.capital_policy {
        stock_domain::capital::CapitalPolicy::RiskBased {
            tranche_policy_ref, ..
        } => Some(tranche_policy_ref.clone()),
        _ => None,
    };
    json!({
        "strategy_id": input.strategy_id,
        "version": input.ir.identity.version,
        "tranche_policy": tranche,
        "plans_starter": plans_starter(&input.ir.capital_policy),
        "ladder_policy": STARTER_LADDER_POLICIES[0],
        "ladder_version": LADDER_PACKAGE_VERSION,
    })
}

/// A plan with no bars to read.
fn not_ready(s04: &Value, package: Value, gaps: Vec<Value>, reason: &str) -> Value {
    json!({
        "rule": PLAN_RULE,
        "status": "NOT_READY",
        "status_reason": {"code": s04["verdict"]["code"].clone(), "reason": reason},
        "basis": null,
        "package": package,
        "summary": [{"id": "now", "text": format!("지금: 계획을 세울 수 없음 — {reason}")}],
        "now": null, "wait": null, "evidence": null, "stop": null, "ladder": null,
        "reward": null, "invalidation": [], "expiry": null, "against": [],
        "chart": {"lines": [], "zones": []},
        "rules": rules_value(),
        "gaps": gaps,
    })
}

/// The grade block: the runner's §3-3 grade document, cut to its breakdown.
fn grade_value(runner: &RunnerView, grade: Option<&Value>) -> Value {
    let Some(g) = grade else {
        let reason = runner
            .grade
            .as_ref()
            .and_then(|g| str_of(g, "blank_reason"))
            .map(str::to_string)
            .unwrap_or_else(|| {
                if runner.candidate.is_some() {
                    "러너가 이 후보의 등급을 게시하지 않음".to_string()
                } else {
                    "후보 등급은 러너 후보에만 매긴다 — 이 종목은 지금 러너 S04 후보가 아님"
                        .to_string()
                }
            });
        return json!({"grade": null, "starter_grade": null, "blank_reason": reason});
    };
    let missing: Vec<Value> = g["axes_missing"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| json!({"axis": m["axis"].clone(), "outcome": m["outcome"].clone(), "why": m["why"].clone()}))
        .collect();
    let playbook_axes: Vec<Value> = g["playbook"]["axes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| json!({"axis": a["axis"].clone(), "score": a["score"].clone(), "state": a["state"].clone(), "why": a["why"].clone()}))
        .collect();
    json!({
        "grade": g["grade"].clone(),
        "starter_grade": g["starter_grade"].clone(),
        "rule_version": g["rule_version"].clone(),
        "a_reachable": g["a_reachable"].clone(),
        "axes_hit": g["axes_hit"].clone(),
        "axes_missing": missing,
        "playbook_score": g["playbook"]["score"].clone(),
        "playbook_range": g["playbook"]["range"].clone(),
        "playbook_axes": playbook_axes,
        "source_eligible": g["source_eligible"].clone(),
        "source_tags": g["source_tags"].clone(),
        "blank_reason": g["blank_reason"].clone(),
    })
}

#[allow(clippy::too_many_arguments)]
fn wait_value(
    input: &PlanInput<'_>,
    coords: Option<&Coordinates>,
    close: Price,
    chase: Option<Price>,
    arm: Option<Price>,
    zone: Option<Value>,
    s04: &Value,
    zone_set: Option<&ZoneSet>,
    tol: i64,
    zone_json: &dyn Fn(&Zone) -> Value,
) -> Value {
    let market = input.market;
    let Some(c) = coords else {
        // No scenario: what the rule waits for is a detection.
        let resistance = zone_set.and_then(|set| {
            set.resistances()
                .into_iter()
                .find(|z| z.lo.raw() > close.raw() - tol)
                .map(zone_json)
        });
        let detectors: Vec<Value> = s04["detectors"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|d| {
                let level = match str_of(d, "detector") {
                    Some("MOMENTUM_52W") => d["facts"]["high_52w"].as_str().map(str::to_string),
                    Some("RECTANGLE") => d["facts"]["box_top"].as_f64().map(|v| format!("{v}")),
                    _ => None,
                };
                let unmet: Vec<&str> = d["reasons"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(reason_word)
                    .collect();
                json!({
                    "detector": d["detector"].clone(),
                    "level": level,
                    "evaluated": d["evaluated"].clone(),
                    "unmet": unmet,
                    "blank_reason": d["blank_reason"].clone(),
                })
            })
            .collect();
        let text = no_plan_wait_text(market, s04, &detectors, resistance.as_ref());
        return json!({
            "trigger": null, "arm_price": null, "chase_limit": null, "chase_cap_bp": null,
            "distance_bp": null, "zone": null, "zone_blank_reason": null,
            "conditions": [], "detectors": detectors, "nearest_resistance": resistance,
            "text": text,
        });
    };
    let conditions = vec![
        condition_value(
            market,
            "ARM",
            Some(input.ir.entry.can_arm.as_str()),
            c.entry,
            arm,
        ),
        condition_value(
            market,
            "TRIGGER",
            Some(input.ir.entry.can_trigger.as_str()),
            c.entry,
            arm,
        ),
        json!({
            "code": "FAMILY",
            "expression": null,
            "text": "60분봉 가격 행동 유형이 '돌파 지속'일 때만 진입(패키지 허용 유형)",
            "blank_reason": null,
        }),
        json!({
            "code": "ORDER",
            "expression": null,
            "text": chase.map(|p| format!(
                "진입 주문 = 지정가 {} 매수(트리거 +{} 추격 상한 — 그보다 비싸게 사지 않음)",
                money(market, p), pct_abs(i64::from(ChaseArchetype::Breakout.cap_bp()))
            )),
            "blank_reason": if chase.is_none() { json!("추격 상한을 호가 단위에 놓을 수 없음") } else { Value::Null },
        }),
    ];
    let distance = bp(c.entry, close, close);
    let zone_blank = if zone.is_none() {
        json!(if zone_set.is_none() {
            "존 계산 불가"
        } else {
            "트리거 가격에 겹치는 지지·저항 존 없음 — 트리거 = 검출 돌파선"
        })
    } else {
        Value::Null
    };
    let text = format!(
        "기다리는 자리: 트리거 {}{} · 조건: {}",
        money(market, c.entry),
        zone.as_ref()
            .map_or(String::new(), |z| format!(" — {}", zone_words(market, z))),
        [
            arm.map(|p| format!("15분봉 종가 {} 이상 마감(무장)", money(market, p))),
            Some(format!(
                "15분봉 종가 {} 이상·발화 틱 거래량 2배 이상·장중 거래대금 {} 이상이면 진입",
                money(market, c.entry),
                turnover_floor_text(market)
            )),
            chase.map(|p| format!("지정가 상한 {}", money(market, p))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" → ")
    );
    json!({
        "trigger": px(c.entry),
        "arm_price": arm.map(px),
        "chase_limit": chase.map(px),
        "chase_cap_bp": ChaseArchetype::Breakout.cap_bp(),
        "distance_bp": distance,
        "zone": zone,
        "zone_blank_reason": zone_blank,
        "conditions": conditions,
        "detectors": [],
        "nearest_resistance": null,
        "text": text,
    })
}

fn no_plan_wait_text(
    market: MarketId,
    s04: &Value,
    detectors: &[Value],
    resistance: Option<&Value>,
) -> String {
    let code = str_of(&s04["verdict"], "code").unwrap_or("");
    let head = match code {
        "NO_LIVE_DETECTION" => {
            let parts: Vec<String> = detectors
                .iter()
                .map(|d| {
                    let name = match str_of(d, "detector") {
                        Some("MOMENTUM_52W") => "52주 신고가 돌파",
                        Some("RECTANGLE") => "박스 상단 돌파",
                        _ => "돌파",
                    };
                    let level = str_of(d, "level")
                        .and_then(|l| l.parse::<f64>().ok())
                        .map_or(String::new(), |v| {
                            format!(
                                " {}",
                                match market {
                                    MarketId::Kr => format!("{}원", outlook::num(v, 0)),
                                    MarketId::Us => format!("${}", outlook::num(v, 2)),
                                }
                            )
                        });
                    let unmet: Vec<&str> = d["unmet"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect();
                    if d["evaluated"] != Value::Bool(true) {
                        format!(
                            "{name}(판정 안 됨: {})",
                            str_of(d, "blank_reason").unwrap_or("—")
                        )
                    } else if unmet.is_empty() {
                        format!("{name}{level}")
                    } else {
                        format!("{name}{level}(마지막 일봉 미달: {})", unmet.join(" · "))
                    }
                })
                .collect();
            format!(
                "기다리는 자리: 돌파 검출 — {} · 검출된 날 트리거·손절·사다리가 정해진다",
                parts.join(" / ")
            )
        }
        "STALE_BREAKOUT" => {
            "기다리는 자리: 이미 트리거에서 10% 넘게 올라 이 돌파는 지나감 — 새 베이스와 새 돌파 검출을 기다린다".to_string()
        }
        "HORIZON_EXPIRED" => {
            "기다리는 자리: 이 돌파의 유효기간(검출 뒤 5거래일)이 지남 — 새 돌파 검출을 기다린다".to_string()
        }
        _ => format!(
            "기다리는 자리: 시나리오가 성립하지 않음 — {}",
            str_of(&s04["verdict"], "reason").unwrap_or("사유 미상")
        ),
    };
    match resistance {
        Some(z) => format!("{head} · 가장 가까운 위 {}", zone_words(market, z)),
        None => head,
    }
}

fn evidence_text(
    market: MarketId,
    zone: Option<&Value>,
    items: &[Value],
    last_break: Option<&Value>,
) -> String {
    let mut parts = Vec::new();
    if let Some(z) = zone {
        let structure: Vec<&str> = z["structure_sources"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(source_word)
            .collect();
        parts.push(format!(
            "트리거 {}{}",
            zone_words(market, z),
            if structure.is_empty() {
                String::new()
            } else {
                format!(" · 시장구조 {}", structure.join("·"))
            }
        ));
    }
    if let Some(b) = last_break {
        parts.push(break_words(b));
    }
    for item in items {
        if let Some(text) = str_of(item, "text") {
            parts.push(text.to_string());
        }
    }
    format!("근거(관측 통계, 진입 조건 아님): {}", parts.join(" · "))
}

/// The latest swing break in words.
fn break_words(b: &Value) -> String {
    format!(
        "마지막 스윙 구조 {} {} {}",
        str_of(b, "at").unwrap_or("—"),
        match str_of(b, "direction") {
            Some("BULL") => "상승",
            Some("BEAR") => "하락",
            _ => "",
        },
        match str_of(b, "type") {
            Some("BOS") => "BOS",
            Some("CHOCH") => "CHoCH",
            _ => "",
        }
    )
}

/// The summary's evidence line: the measured frequencies (blank scopes
/// without their reasons) and the latest swing break.
fn evidence_headline(items: &[Value], last_break: Option<&Value>) -> String {
    let mut parts: Vec<String> = items
        .iter()
        .filter(|i| i["measured"] == Value::Bool(true))
        .filter_map(|i| str_of(i, "short").map(str::to_string))
        .collect();
    if parts.is_empty() {
        parts.push("같은 조건의 과거 빈도 — 비율을 낼 표본 없음".to_string());
    }
    if let Some(b) = last_break {
        parts.push(break_words(b));
    }
    format!("근거(관측 통계, 진입 조건 아님): {}", parts.join(" · "))
}

fn stop_value(
    market: MarketId,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    floor: Option<Price>,
    floor_source: Option<&str>,
    s04: &Value,
    zone: Option<Value>,
) -> Value {
    let Some(c) = coords else {
        return json!({"price": null, "blank_reason": "시나리오가 없어 손절 좌표도 없음"});
    };
    let Some(stop) = c.stop else {
        return json!({"price": null, "blank_reason": "좌표에 손절가 없음"});
    };
    let width_trigger = bp(c.entry, stop, c.entry);
    let width_limit = chase.and_then(|limit| bp(limit, stop, limit));
    let scenario = s04.get("scenario").filter(|s| s.is_object());
    let request = c.source == "REQUEST_EVALUATION";
    let floor_words = match (request, floor_source) {
        (true, Some("base_low")) => {
            floor.map(|f| format!("지지 겹침 구간 하단 {} − 0.4 ATR", money(market, f)))
        }
        (true, Some("base_low_too_deep")) => floor.map(|f| {
            format!(
                "가장 가까운 지지 겹침 구간이 3 ATR 보다 깊어 돌파선 {} − 0.4 ATR",
                money(market, f)
            )
        }),
        (true, Some(_)) => floor.map(|f| {
            format!(
                "트리거 아래 지지 겹침 구간이 없어 돌파선 {} − 0.4 ATR",
                money(market, f)
            )
        }),
        _ => None,
    };
    let widened = scenario
        .filter(|_| request)
        .and_then(|s| s["atr_floor_widened"].as_bool());
    let text = format!(
        "손절 {}(트리거 대비 {}){}{}",
        money(market, stop),
        width_trigger.map_or("—".into(), |b| pct(-b)),
        floor_words.map_or(String::new(), |w| format!(" — {w}")),
        if widened == Some(true) {
            " · 1.0 ATR 최소 폭으로 넓힘"
        } else {
            ""
        }
    );
    json!({
        "price": px(stop),
        "source": c.source,
        "basis": "BASE_LOW",
        "floor": floor.filter(|_| request).map(px),
        "floor_source": floor_source.filter(|_| request),
        "support_zone_sources": scenario.filter(|_| request).map(|s| s["support_zone_sources"].clone()),
        "atr_floor_widened": widened,
        "width_bp_from_trigger": width_trigger,
        "width_bp_from_limit": width_limit,
        "max_width_bp": MAX_STOP_WIDTH_BP,
        "formula": "손절 = 지지 겹침 구간 하단(3 ATR 안, 없으면 돌파선) − 0.4 ATR, 트리거보다 최소 1.0 ATR 아래, 호가 단위 내림 — 현행 산식 그대로(이 화면은 손절을 바꾸지 않음)",
        "zone": zone,
        "zone_blank_reason": if zone.is_none() { json!("손절 근처에 겹치는 지지 존 없음") } else { Value::Null },
        "text": text,
        "blank_reason": null,
    })
}

/// One ladder row.
fn row(
    leg: &str,
    price: Option<Price>,
    price_to: Option<Price>,
    share: &str,
    source: Option<&str>,
    condition: String,
) -> Value {
    json!({
        "leg": leg,
        "price": price.map(px),
        "price_to": price_to.map(px),
        "order": "LIMIT",
        "share": share,
        "source": source,
        "condition": condition,
    })
}

#[allow(clippy::too_many_arguments)]
fn ladder_value(
    input: &PlanInput<'_>,
    package: &Value,
    coords: Option<&Coordinates>,
    close: Price,
    chase: Option<Price>,
    atr_fact: Option<Fixed>,
    family: Option<Family>,
    grade: Option<&Value>,
    runner_levels: &Option<KeyLevels>,
) -> Value {
    let market = input.market;
    let active = package["plans_starter"].as_bool().unwrap_or(false);
    let version = str_of(package, "version").unwrap_or("—").to_string();
    let tranche = str_of(package, "tranche_policy").unwrap_or("—").to_string();
    let share_rule = "스타터 = 계획 수량의 1/3(올림) · 2차 ≤ 스타터 · 3차 = 나머지(≤ 2차) — 세 칸 합계가 1R 계획 수량, 본진입은 스타터가 남긴 1R 잔여(2·3차와 같은 잔여의 다른 갈래), 손절은 하나";
    let Some(c) = coords else {
        return json!({
            "active": active, "version": version, "tranche_policy": tranche,
            "rows": [], "if_active": null, "share_rule": share_rule,
            "text": null, "blank_reason": "시나리오가 없어 진입 사다리도 없음",
        });
    };
    // The planner refuses an entry whose stop lies more than 8 % under its
    // limit — the chase limit (`plan.rs` `size`, and the starter's main rung).
    let main_width_ok = match (chase, c.stop) {
        (Some(limit), Some(stop)) => {
            (i128::from(limit.raw()) - i128::from(stop.raw())) * BP
                <= i128::from(MAX_STOP_WIDTH_BP) * i128::from(limit.raw())
        }
        _ => true,
    };
    let main_row = |share: &str| {
        row(
            "MAIN",
            Some(c.entry),
            chase,
            share,
            Some("trigger"),
            format!(
                "트리거 {} 돌파 확인 시 지정가 {}까지{}",
                money(market, c.entry),
                chase.map_or("—".into(), |p| money(market, p)),
                if main_width_ok {
                    String::new()
                } else {
                    format!(
                        " — 지정가 상한 대비 손절 폭이 {}를 넘어 러너는 이 진입을 거부",
                        pct_abs(i64::from(MAX_STOP_WIDTH_BP))
                    )
                }
            ),
        )
    };
    // The starter-and-ladder plan on the runner's own inputs.
    let band_bp = chase_archetype(family).cap_bp();
    let band_lo = scaled(c.entry, -i64::from(band_bp), RoundMode::Up)
        .and_then(|p| round_to_market_tick(market, p, RoundMode::Up).ok());
    let starter_limit = round_to_market_tick(market, close, RoundMode::Nearest).ok();
    let grade_doc = grade;
    let decision = decide_starter(&StarterFacts {
        grade: starter_grade(grade_doc),
        source_eligible: grade_doc.and_then(|g| g["source_eligible"].as_bool()),
        extended: None,
        price: i128::from(close.raw()),
        anchor: i128::from(c.entry.raw()),
        approach: ApproachSide::Below,
        band_bp,
    });
    let supports: Vec<i128> = runner_levels
        .as_ref()
        .and_then(|levels| build_structures_below(levels, Some(close), None).ok())
        .unwrap_or_default()
        .into_iter()
        .map(|p| i128::from(p.raw()))
        .collect();
    let atr_raw = atr_fact.and_then(|f| atr_on_grid(f, close.scale()));
    let plan = match (starter_limit, c.stop) {
        (Some(limit), Some(stop)) if limit.raw() < c.entry.raw() => {
            let width_ok = (i128::from(limit.raw()) - i128::from(stop.raw())) * BP
                <= i128::from(MAX_STOP_WIDTH_BP) * i128::from(limit.raw());
            if !width_ok {
                Err(("STOP_TOO_WIDE".to_string(), format!(
                    "스타터 가격 {} 기준 손절 폭이 {} 상한을 넘음 — 러너는 스타터를 거부",
                    money(market, limit), pct_abs(i64::from(MAX_STOP_WIDTH_BP))
                )))
            } else {
                plan_starter_ladder(&StarterLadderInput {
                    market,
                    starter_limit: limit,
                    stop,
                    planned_qty: 3,
                    supports_below: &supports,
                    atr: atr_raw,
                    impulse: None,
                    geometry: LadderGeometry::V1,
                })
                .map(|ladder| (limit, ladder))
                .map_err(|refusal| {
                    (refusal.code().to_string(), match refusal.code() {
                        "NO_LADDER_STRUCTURE" => "스타터 아래 지지 레벨·ATR 이 없어 2·3차 자리를 정하지 못함(ATR 만으로 자리를 만들지 않음)".to_string(),
                        "LADDER_LEGS_UNPLACEABLE" => "손절 위·스타터 아래에 2·3차를 차례로 놓을 자리가 없음".to_string(),
                        "LADDER_GEOMETRY" => "스타터 가격이 손절보다 높지 않음".to_string(),
                        other => format!("사다리 커널 거부 {other}"),
                    })
                })
            }
        }
        (Some(_), Some(_)) => Err((
            "ALREADY_CROSSED_ANCHOR".to_string(),
            "가격이 이미 트리거 이상 — 스타터·사다리는 트리거 아래에서만(트리거 아래로 되돌아오면 다시 계산)".to_string(),
        )),
        (_, None) => Err(("NO_STOP".to_string(), "손절가가 없어 사다리를 놓지 않음".to_string())),
        (None, _) => Err(("TICK".to_string(), "마지막 종가를 호가 단위에 놓을 수 없음".to_string())),
    };
    let ladder_rows: Vec<Value> = {
        let mut rows = vec![row(
            "STARTER",
            band_lo,
            Some(c.entry),
            "1/3",
            Some("band"),
            format!(
                "후보 등급 A·출처(꿀종목·SEPA·MEGA·스윙 품질 검색식) 충족, 가격이 트리거 아래 {} 안({}~{} 미만)이면 그때 호가로 즉시{}",
                pct_abs(i64::from(band_bp)),
                band_lo.map_or("—".into(), |p| money(market, p)),
                money(market, c.entry),
                match &plan {
                    Ok((limit, _)) => format!(" — 마지막 종가 기준 {}", money(market, *limit)),
                    Err(_) => String::new(),
                }
            ),
        )];
        rows.push(main_row("1R 잔여"));
        if let Ok((_, ladder)) = &plan {
            for (i, leg) in ladder.legs.iter().enumerate() {
                rows.push(row(
                    if i == 0 { "LEG2" } else { "LEG3" },
                    Some(leg.price),
                    None,
                    if i == 0 { "≤ 1/3" } else { "나머지" },
                    Some(leg.source.code()),
                    format!(
                        "{} 지정가 대기(스타터 체결 뒤, {})",
                        money(market, leg.price),
                        match leg.source.code() {
                            "structure" => "아래 지지 레벨",
                            "atr" => "ATR 바닥",
                            _ => "되돌림 구간",
                        }
                    ),
                ));
            }
        }
        rows
    };
    let starter = json!({
        "eligible_now": decision.eligible,
        "reason": decision.reason,
        "band_bp": band_bp,
        "band_lo": band_lo.map(px),
        "band_basis": if family.is_some() { "RUNNER_FAMILY" } else { "FAMILY_UNKNOWN" },
        "limit_basis": "D1_CLOSE",
    });
    let refusal = plan
        .as_ref()
        .err()
        .map(|(code, text)| json!({"code": code, "text": text}));
    let ladder_text = |rows: &[Value]| -> String {
        rows.iter()
            .map(|r| {
                let leg = match str_of(r, "leg") {
                    Some("STARTER") => "스타터",
                    Some("MAIN") => "본진입",
                    Some("LEG2") => "2차",
                    Some("LEG3") => "3차",
                    _ => "—",
                };
                let price = str_of(r, "price").and_then(|t| parse_price(t, close.scale()));
                let to = str_of(r, "price_to").and_then(|t| parse_price(t, close.scale()));
                match (str_of(r, "leg"), price, to) {
                    (Some("STARTER"), lo, Some(t)) => format!(
                        "{leg} {}~{} 미만에서 {}({})",
                        lo.map_or("—".into(), |p| money(market, p)),
                        money(market, t),
                        str_of(r, "share").unwrap_or(""),
                        if decision.eligible {
                            "마지막 종가 기준 지금 조건 충족".to_string()
                        } else {
                            format!("지금 미충족: {}", starter_reason_word(decision.reason))
                        }
                    ),
                    (_, Some(p), Some(t)) => {
                        format!("{leg} {}~{}", money(market, p), money(market, t))
                    }
                    (_, Some(p), None) => format!("{leg} {}", money(market, p)),
                    _ => format!("{leg} —"),
                }
            })
            .collect::<Vec<_>>()
            .join(" → ")
    };
    let full_text = format!(
        "{}{}",
        ladder_text(&ladder_rows),
        refusal
            .as_ref()
            .and_then(|r| str_of(r, "text"))
            .map_or(String::new(), |t| format!(" (2·3차: {t})"))
    );
    if active {
        json!({
            "active": true,
            "version": version,
            "tranche_policy": tranche,
            "rows": ladder_rows,
            "starter": starter,
            "refusal": refusal,
            "if_active": null,
            "share_rule": share_rule,
            "split_example": split_quantities(10),
            "text": format!("진입(판본 {version}): {full_text}"),
            "blank_reason": null,
        })
    } else {
        let current = vec![main_row("1R 전부")];
        json!({
            "active": false,
            "version": version,
            "tranche_policy": tranche,
            "rows": current,
            "starter": null,
            "refusal": null,
            "if_active": {
                "version": LADDER_PACKAGE_VERSION,
                "tranche_policy": STARTER_LADDER_POLICIES[0],
                "rows": ladder_rows,
                "starter": starter,
                "refusal": refusal,
                "text": full_text,
            },
            "share_rule": share_rule,
            "split_example": split_quantities(10),
            "text": format!(
                "진입: 지금 판본 {version}은 1트랜치(트리거에서 1R 한 번, 사다리 판본 {LADDER_PACKAGE_VERSION} 미활성) · {LADDER_PACKAGE_VERSION} 활성 시 {full_text}"
            ),
            "blank_reason": null,
        })
    }
}

fn reward_value(input: &PlanInput<'_>, coords: Option<&Coordinates>) -> Value {
    let market = input.market;
    let params = stock_strategy::position_policy_params(input.ir).ok();
    let Some(c) = coords else {
        return json!({"target": null, "take_profit": [], "text": null, "blank_reason": "시나리오가 없어 손익 계획 없음"});
    };
    let (rungs, trail) = match (&params, c.stop) {
        (Some(PositionPolicyParams::Swing(p)), Some(stop)) => (
            vec![
                ("TP1", p.tp1_r_ppm(), p.tp1_fraction_ppm()),
                ("TP2", p.tp2_r_ppm(), p.tp2_fraction_ppm()),
            ]
            .into_iter()
            .map(|(rung, r, fraction)| {
                json!({
                    "rung": rung,
                    "r": f64::from(r) / 1_000_000.0,
                    "fraction": f64::from(fraction) / 1_000_000.0,
                    "price": take_profit(c.entry, stop, r).map(px),
                })
            })
            .collect::<Vec<_>>(),
            json!({"trail_r": f64::from(p.trail_r_ppm()) / 1_000_000.0,
                   "chandelier_atr": f64::from(p.chandelier_atr_ppm()) / 1_000_000.0}),
        ),
        _ => (Vec::new(), Value::Null),
    };
    let risk = c
        .stop
        .and_then(|stop| Fixed::new(c.entry.raw() - stop.raw(), c.entry.scale()).ok());
    let rr = c.target.and_then(|target| {
        let risk = i128::from(c.entry.raw()) - i128::from(c.stop?.raw());
        (risk > 0)
            .then(|| (i128::from(target.raw()) - i128::from(c.entry.raw())) as f64 / risk as f64)
    });
    let rung_words: Vec<String> = rungs
        .iter()
        .filter_map(|r| {
            let price = str_of(r, "price").and_then(|t| parse_price(t, c.entry.scale()))?;
            Some(format!(
                "{} {}(+{:.1}R·{})",
                if r["rung"] == "TP1" { "1차" } else { "2차" },
                money(market, price),
                r["r"].as_f64().unwrap_or(0.0),
                share(r["fraction"].as_f64().unwrap_or(0.0))
            ))
        })
        .collect();
    let target_text = match (c.target, rr) {
        (Some(t), Some(rr)) => format!("목표 {}(손익비 {rr:.1})", money(market, t)),
        (Some(t), None) => format!("목표 {}", money(market, t)),
        (None, _) => "목표가 없음(추적 청산)".to_string(),
    };
    let text = format!(
        "{target_text}{}",
        if rung_words.is_empty() {
            String::new()
        } else {
            format!(" — 부분 익절 {}", rung_words.join(", "))
        }
    );
    json!({
        "target": c.target.map(px),
        "target_rule": if c.target.is_none() { json!("TRAIL") } else { json!("PRICE") },
        "rr": rr,
        "risk_per_share": risk.map(px),
        "take_profit": rungs,
        "take_profit_basis": "TRIGGER_PLUS_R",
        "trail": trail,
        "text": text,
        "blank_reason": null,
    })
}

fn invalidation_value(
    input: &PlanInput<'_>,
    coords: Option<&Coordinates>,
    invalid_price: Option<Price>,
    floor: Option<Price>,
    floor_source: Option<&str>,
) -> Value {
    let market = input.market;
    let Some(c) = coords else {
        return json!([]);
    };
    let guard = match &input.ir.entry.invalidate {
        stock_strategy::ir::InvalidationGuard::Expression(expression) => Some(expression.as_str()),
        stock_strategy::ir::InvalidationGuard::Absent => None,
    };
    let mut out: Vec<Value> = Vec::new();
    for (kind, spec) in &c.invalidation {
        let evaluated = guard == Some(spec.as_str());
        let (price, text) = match spec.as_str() {
            "trigger_level_break_intraday" => (
                invalid_price,
                format!(
                    "트리거에 한 번 닿은 뒤 15분봉 종가가 {}(트리거 -{}) 미만이면 무효",
                    invalid_price.map_or("—".into(), |p| money(market, p)),
                    pct_abs(TRIGGER_BREAK_BUFFER_BP)
                ),
            ),
            "structure_break_intraday" => {
                let floor = floor.filter(|_| c.source == "REQUEST_EVALUATION");
                (
                    floor,
                    match (floor, floor_source) {
                        (Some(f), Some("base_low")) => {
                            format!("베이스 저점(지지 겹침 구간 하단) {} 상실", money(market, f))
                        }
                        (Some(f), _) => format!("구조 기준선(돌파선) {} 상실", money(market, f)),
                        (None, _) => "베이스 저점 상실".to_string(),
                    },
                )
            }
            "rvol_collapse" => (None, "돌파 거래량 소멸".to_string()),
            other => (None, other.to_string()),
        };
        out.push(json!({
            "kind": kind,
            "spec": spec,
            "price": price.map(px),
            "evaluated_by_runner": evaluated,
            "text": if evaluated { text } else { format!("{text}(시나리오 선언 — 러너가 진입 전에 판정하는 무효화는 트리거 재이탈 하나)") },
        }));
    }
    Value::Array(out)
}

fn expiry_value(market: MarketId, coords: Option<&Coordinates>, s04: &Value) -> Value {
    let Some(c) = coords else {
        return json!({"at": null, "expired": null, "text": null, "blank_reason": "시나리오가 없어 만료도 없음"});
    };
    let local = c
        .expiry_at
        .as_str()
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| {
            t.with_timezone(&market_tz(market))
                .format("%m-%d %H:%M")
                .to_string()
        });
    json!({
        "at": c.expiry_at.clone(),
        "local": local,
        "basis": s04.get("scenario").and_then(|s| s.get("expiry_basis")).cloned().unwrap_or(json!("DETECTION_SESSION_END_PLUS_5_TRADING_DAYS")),
        "expired": c.expired,
        "text": format!(
            "만료 {}(검출 뒤 5거래일) — 그때까지 진입 신호가 없으면 후보 종료, 새 검출이면 새 시나리오",
            local.as_deref().unwrap_or("—")
        ),
        "blank_reason": null,
    })
}

#[allow(clippy::too_many_arguments)]
fn against_value(
    input: &PlanInput<'_>,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    zone_set: Option<&ZoneSet>,
    grade: Option<&Value>,
    family: Option<&(Family, String)>,
    eligible: &[&str],
    items: &[Value],
    last_break: Option<&Value>,
    reward: &Value,
    fresh: Option<bool>,
) -> Value {
    let market = input.market;
    let mut out: Vec<Value> = Vec::new();
    let mut push = |code: &str, text: String| out.push(json!({"code": code, "text": text}));
    if input.runner.tracked == Some(false) {
        push(
            "NOT_TRACKED",
            "러너 유니버스 밖 종목 — 러너는 이 계획대로 매매하지 않음(같은 규칙의 분석용 계산)"
                .into(),
        );
    }
    if fresh == Some(false) {
        push(
            "BARS_STALE",
            "마지막 완료 일봉이 직전 거래일보다 오래됨 — 좌표가 하루 이상 늦을 수 있음".into(),
        );
    }
    match grade {
        None => push(
            "GRADE_UNKNOWN",
            "후보 등급 없음 — 등급 A 가 아니면 스타터를 받지 않음".into(),
        ),
        Some(g) => {
            let missing: Vec<String> = g["axes_missing"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| {
                    format!(
                        "{}({})",
                        grade_axis_word(str_of(m, "axis").unwrap_or("")),
                        str_of(m, "why").unwrap_or("—")
                    )
                })
                .collect();
            if !missing.is_empty() {
                push(
                    "GRADE_AXES_MISSING",
                    format!("등급 결손 축 {}개 — {}", missing.len(), missing.join(" · ")),
                );
            }
            match str_of(g, "starter_grade") {
                Some("A") => {}
                Some(other) => push(
                    "GRADE_NOT_A",
                    format!("후보 등급 {other} — 스타터는 등급 A 만"),
                ),
                None => push(
                    "GRADE_UNDECIDED",
                    "후보 등급 미확정(측정 못 한 축이 A 로 올릴 수 있음) — 스타터 보류".into(),
                ),
            }
        }
    }
    if let Some((f, code)) = family
        && !eligible.contains(&f.code())
    {
        push(
            "FAMILY_NOT_ELIGIBLE",
            format!("60분봉 가격 행동 유형 {code} — 이 패키지는 돌파 지속에서만 진입"),
        );
    }
    for item in items {
        let id = str_of(item, "id").unwrap_or("");
        let label = str_of(item, "label").unwrap_or("");
        let own = &item["self"];
        match str_of(own, "status") {
            Some("NO_ESTIMATE") => push(
                "EDGE_NO_ESTIMATE",
                format!("{label} — 이 종목 유효 표본 10 미만(비율 없음)"),
            ),
            Some("LOW_SAMPLE") => push(
                "EDGE_LOW_SAMPLE",
                format!("{label} — 이 종목 유효 표본 30 미만"),
            ),
            _ => {}
        }
        let side = str_of(item, "side");
        if let Some(lo) = own["ci_lo"].as_f64() {
            if side == Some("BULL") && lo < CI_HALF {
                push(
                    "EDGE_CI_LOW",
                    format!("{label} — 95% 구간 하단 {}로 절반 미만", share(lo)),
                );
            }
            if id == "trigger_zone" && side == Some("BEAR") && lo >= CI_HALF {
                push(
                    "TRIGGER_ZONE_REJECTS",
                    format!("{label} — 95% 구간 하단 {}로 절반 이상 되밀림", share(lo)),
                );
            }
        }
    }
    if let (Some(c), Some(set)) = (coords, zone_set) {
        let tp1 = reward["take_profit"]
            .as_array()
            .and_then(|r| r.first())
            .and_then(|r| str_of(r, "price"))
            .and_then(|t| parse_price(t, c.entry.scale()));
        for z in set.resistances() {
            if z.lo.raw() <= c.entry.raw() {
                continue;
            }
            let words = format!("{}~{}", money(market, z.lo), money(market, z.hi));
            if chase.is_some_and(|limit| z.lo.raw() <= limit.raw()) {
                push(
                    "RESISTANCE_IN_CHASE",
                    format!("추격 상한 안에 저항 존 {words}"),
                );
                break;
            }
            if tp1.is_some_and(|tp| z.lo.raw() < tp.raw()) {
                push(
                    "RESISTANCE_BEFORE_TP1",
                    format!("1차 익절 전에 저항 존 {words}"),
                );
            }
            break;
        }
        if let (Some(stop), Some(limit)) = (c.stop, chase)
            && (i128::from(limit.raw()) - i128::from(stop.raw())) * BP
                > i128::from(MAX_STOP_WIDTH_BP) * i128::from(limit.raw())
        {
            push(
                "STOP_TOO_WIDE",
                format!(
                    "지정가 상한 {} 대비 손절 폭이 {} 를 넘음 — 러너는 이 진입을 거부",
                    money(market, limit),
                    pct_abs(i64::from(MAX_STOP_WIDTH_BP))
                ),
            );
        }
    }
    if let Some(b) = last_break
        && str_of(b, "direction") == Some("BEAR")
    {
        push(
            "STRUCTURE_BEAR",
            format!(
                "마지막 스윙 구조가 하락 돌파({} {})",
                str_of(b, "at").unwrap_or("—"),
                str_of(b, "level").map_or("—".to_string(), px_text)
            ),
        );
    }
    Value::Array(out)
}

/// A `decide_starter` reason in words.
fn starter_reason_word(code: &str) -> &str {
    match code {
        "STARTER_IMMEDIATE" => "조건 충족",
        "GRADE_UNKNOWN" => "후보 등급 없음",
        "GRADE_INELIGIBLE" => "후보 등급 A 아님",
        "SOURCE_UNKNOWN" => "출처 미확인",
        "SOURCE_INELIGIBLE" => "출처 검색식 불충족",
        "EXTENDED" => "과열",
        "NON_POSITIVE_LEVELS" => "가격 값 이상",
        "ALREADY_CROSSED_ANCHOR" => "가격이 이미 트리거 이상",
        "THESIS_INVALIDATED_BELOW_ANCHOR" => "가격이 기준선 아래",
        "OUTSIDE_PROXIMITY_BAND" => "가격이 밴드 밖",
        other => other,
    }
}

/// A §3-3 grade axis code in words (the desk glossary's `gradeAxisRule` words).
fn grade_axis_word(code: &str) -> &str {
    match code {
        "SCREENER_HIT" => "검색식 적중",
        "CANDIDATE_TYPES" => "셋업 유형 겹침",
        "SUPPORT_CONFLUENCE" => "지지 겹침",
        "LEADERSHIP" => "주도력",
        "PLAYBOOK_SCORE" => "플레이북 점수",
        other => other,
    }
}

fn chart_value(
    market: MarketId,
    coords: Option<&Coordinates>,
    chase: Option<Price>,
    ladder: &Value,
    reward: &Value,
    trigger_zone: Option<Value>,
    stop_zone: Option<Value>,
) -> Value {
    let mut lines = Vec::new();
    let mut line = |key: &str, role: &str, price: Option<String>, label: String| {
        if let Some(price) = price {
            lines.push(json!({"key": key, "role": role, "price": price, "label": label}));
        }
    };
    if let Some(c) = coords {
        line(
            "plan:trigger",
            "TRIGGER",
            Some(px(c.entry)),
            format!("트리거 {}", money(market, c.entry)),
        );
        line(
            "plan:chase",
            "CHASE",
            chase.map(px),
            format!(
                "추격 상한 {}",
                chase.map_or("—".into(), |p| money(market, p))
            ),
        );
        line(
            "plan:stop",
            "STOP",
            c.stop.map(px),
            format!("손절 {}", c.stop.map_or("—".into(), |p| money(market, p))),
        );
    }
    let rows = if ladder["active"] == Value::Bool(true) {
        ladder["rows"].clone()
    } else {
        ladder["if_active"]["rows"].clone()
    };
    for r in rows.as_array().into_iter().flatten() {
        let leg = str_of(r, "leg").unwrap_or("");
        if matches!(leg, "LEG2" | "LEG3")
            && let Some(price) = str_of(r, "price")
        {
            line(
                &format!("plan:{}", leg.to_ascii_lowercase()),
                leg,
                Some(price.to_string()),
                format!(
                    "{} {}",
                    if leg == "LEG2" { "2차" } else { "3차" },
                    zone_money(market, price)
                ),
            );
        }
    }
    for r in reward["take_profit"].as_array().into_iter().flatten() {
        let rung = str_of(r, "rung").unwrap_or("");
        if let Some(price) = str_of(r, "price") {
            line(
                &format!("plan:{}", rung.to_ascii_lowercase()),
                rung,
                Some(price.to_string()),
                format!(
                    "{} {}",
                    if rung == "TP1" {
                        "1차 익절"
                    } else {
                        "2차 익절"
                    },
                    zone_money(market, price)
                ),
            );
        }
    }
    let mut zones = Vec::new();
    for (key, role, label, zone) in [
        (
            "plan:trigger_zone",
            "TRIGGER_ZONE",
            "기다리는 자리",
            trigger_zone,
        ),
        ("plan:stop_zone", "STOP_ZONE", "손절 근거", stop_zone),
    ] {
        if let Some(z) = zone {
            zones.push(json!({
                "key": key, "role": role, "label": label,
                "zone_id": z["id"].clone(), "lo": z["lo"].clone(), "hi": z["hi"].clone(),
                "from": z["created_at"].clone(),
            }));
        }
    }
    json!({"lines": lines, "zones": zones})
}

/// The reading rules the `against` list and the edge items follow.
pub fn rules_value() -> Value {
    json!({
        "id": PLAN_RULE,
        "against": [
            {"code": "NOT_TRACKED", "when": "러너 배포 설정에 이 종목이 없음"},
            {"code": "BARS_STALE", "when": "마지막 완료 일봉 < 직전 거래일"},
            {"code": "GRADE_UNKNOWN", "when": "러너가 이 종목 후보 등급을 게시하지 않음"},
            {"code": "GRADE_AXES_MISSING", "when": "등급 문서의 결손 축이 하나 이상"},
            {"code": "GRADE_NOT_A", "when": "스타터가 읽는 등급이 A 아님"},
            {"code": "GRADE_UNDECIDED", "when": "측정 못 한 축이 A 로 올릴 수 있어 스타터 등급 미확정"},
            {"code": "FAMILY_NOT_ELIGIBLE", "when": "러너가 찍은 Family 가 패키지 허용 목록 밖"},
            {"code": "EDGE_NO_ESTIMATE", "when": "이 종목 유효 표본 < 10"},
            {"code": "EDGE_LOW_SAMPLE", "when": "이 종목 유효 표본 10~30"},
            {"code": "EDGE_CI_LOW", "when": format!("반등 쪽(BULL) 항목의 95% 구간 하단 < {}", share(CI_HALF))},
            {"code": "TRIGGER_ZONE_REJECTS", "when": format!("트리거 존이 저항(BEAR)이고 되밀림 95% 구간 하단 ≥ {}", share(CI_HALF))},
            {"code": "RESISTANCE_IN_CHASE", "when": "트리거 위 첫 저항 존 하단 ≤ 추격 상한"},
            {"code": "RESISTANCE_BEFORE_TP1", "when": "트리거 위 첫 저항 존 하단 < 1차 익절가"},
            {"code": "STOP_TOO_WIDE", "when": "(추격 상한 − 손절) / 추격 상한 > 8% — 러너 거부 규칙과 같음"},
            {"code": "STRUCTURE_BEAR", "when": "마지막 스윙 깊이 구조 돌파가 하락"},
        ],
        "note": "읽기 규칙일 뿐 진입·사이징·차단 입력이 아님. 통계는 관측 전용",
    })
}

/// Why there is no plan, short (the scenario's own reason stays in
/// `status_reason`).
fn no_plan_reason<'a>(status_reason: &'a Value, s04: &'a Value) -> &'a str {
    match str_of(status_reason, "code").or_else(|| str_of(&s04["verdict"], "code")) {
        Some("NO_LIVE_DETECTION") => "최근 5거래일 안 돌파 검출 없음",
        Some("STALE_BREAKOUT") => "돌파가 트리거에서 10% 넘게 진행됨",
        Some("ENTRY_UNREACHABLE") => "트리거가 도달 범위 밖",
        Some("HORIZON_EXPIRED") => "검출 뒤 5거래일 유효기간 지남",
        Some("CALENDAR_UNKNOWN") => "거래일 달력이 마지막 주를 모름",
        _ => str_of(status_reason, "reason")
            .or_else(|| str_of(&s04["verdict"], "reason"))
            .unwrap_or("사유 미상"),
    }
}

/// The summary lines (3–5), top of the block.
fn summary_lines(
    market: MarketId,
    out: &Value,
    close: Price,
    as_of: &str,
    s04: &Value,
) -> Vec<Value> {
    let status = str_of(out, "status").unwrap_or("NOT_READY");
    let mut lines = Vec::new();
    let date = as_of.get(5..).unwrap_or(as_of);
    let runner = &out["now"]["runner"];
    let grade = &out["now"]["grade"];
    let runner_words = match (str_of(runner, "state"), runner["tracked"].as_bool()) {
        (Some(state), _) => format!(
            "러너 후보 {}{}",
            match state {
                "DISCOVERED" => "발견",
                "OBSERVING" => "관찰",
                "SCENARIO_READY" => "시나리오 준비",
                other => other,
            },
            match str_of(runner, "entry_state") {
                Some("WATCH") => "·진입 감시",
                Some("ARMED") => "·무장",
                Some("TRIGGERED") => "·진입 신호",
                Some("ORDER_PENDING") => "·주문 대기",
                Some("ACTIVE") => "·보유 중",
                _ => "",
            }
        ),
        (None, Some(false)) => "러너 유니버스 밖(분석용 계산)".to_string(),
        _ => "러너 후보 아님(분석용 계산)".to_string(),
    };
    let grade_words = match (str_of(grade, "grade"), grade["playbook_score"].as_f64()) {
        (Some(g), Some(score)) => format!(" · 등급 {g}(플레이북 {score:.1})"),
        (Some(g), None) => format!(" · 등급 {g}"),
        _ => String::new(),
    };
    match status {
        "PLAN" => {
            let trigger =
                str_of(&out["wait"], "trigger").and_then(|t| parse_price(t, close.scale()));
            let chase =
                str_of(&out["wait"], "chase_limit").and_then(|t| parse_price(t, close.scale()));
            let position = match (trigger, chase) {
                (Some(t), _) if close.raw() < t.raw() => format!(
                    "트리거 {}보다 {} 아래",
                    money(market, t),
                    bp(t, close, t).map_or("—".into(), pct_abs)
                ),
                (Some(t), Some(c)) if close.raw() <= c.raw() => format!(
                    "트리거 {} 위 {}(추격 상한 {} 안)",
                    money(market, t),
                    bp(close, t, t).map_or("—".into(), pct_abs),
                    money(market, c)
                ),
                (Some(t), _) => format!(
                    "트리거 {} 위 {} — 추격 상한 밖, 따라 사지 않음",
                    money(market, t),
                    bp(close, t, t).map_or("—".into(), pct_abs)
                ),
                _ => "트리거 —".to_string(),
            };
            lines.push(json!({"id": "now", "text": format!(
                "지금: 돌파 대기 — 마지막 종가 {}({date}), {position} · {runner_words}{grade_words}",
                money(market, close)
            )}));
            if let Some(t) = str_of(&out["wait"], "text") {
                lines.push(json!({"id": "wait", "text": t}));
            }
            if let Some(t) = str_of(&out["evidence"], "headline") {
                lines.push(json!({"id": "evidence", "text": t}));
            }
            let stop = str_of(&out["stop"], "text");
            let ladder = str_of(&out["ladder"], "text");
            let joined: Vec<&str> = [stop, ladder].into_iter().flatten().collect();
            if !joined.is_empty() {
                lines.push(json!({"id": "stop_ladder", "text": joined.join(" · ")}));
            }
            let reward = str_of(&out["reward"], "text");
            let expiry = str_of(&out["expiry"], "text");
            let invalid = out["invalidation"]
                .as_array()
                .and_then(|list| {
                    list.iter()
                        .find(|i| i["evaluated_by_runner"] == Value::Bool(true))
                })
                .and_then(|i| str_of(i, "text"))
                .map(|t| format!("무효화: {t}"));
            let tail: Vec<String> = [
                reward.map(str::to_string),
                invalid,
                expiry.map(str::to_string),
            ]
            .into_iter()
            .flatten()
            .collect();
            if !tail.is_empty() {
                lines.push(json!({"id": "reward_expiry", "text": tail.join(" · ")}));
            }
        }
        "NO_PLAN" => {
            lines.push(json!({"id": "now", "text": format!(
                "지금: 스윙 돌파 시나리오 없음 — {} · 마지막 종가 {}({date}) · {runner_words}{grade_words}",
                no_plan_reason(&out["status_reason"], s04),
                money(market, close)
            )}));
            if let Some(t) = str_of(&out["wait"], "text") {
                lines.push(json!({"id": "wait", "text": t}));
            }
            if let Some(t) = str_of(&out["evidence"], "headline") {
                lines.push(json!({"id": "evidence", "text": t}));
            }
        }
        _ => {
            lines.push(json!({"id": "now", "text": format!(
                "지금: 계획을 세울 수 없음 — {}",
                str_of(&out["status_reason"], "reason").unwrap_or("사유 미상")
            )}));
        }
    }
    lines
}

// ── the request ─────────────────────────────────────────────────────────────

/// `ui.symbol_plan.v1` for one instrument at `now_us`.
pub fn read(inputs: &outlook::Inputs<'_>, inst: &analysis::Instrument, now_us: i64) -> Answer {
    let now_ns = now_us.saturating_mul(1_000);
    let market = if inst.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let instrument = inst.symbol.as_str();
    let identity = scenario::identity(inputs.config, inputs.names, market, instrument);
    let mut files = Vec::new();
    let head = |code: &str, reason: String| -> Value {
        let mut out = Map::new();
        out.extend(identity.clone());
        out.insert("symbol".into(), json!(instrument));
        let mut data = json!({
            "rule": PLAN_RULE,
            "status": "NOT_READY",
            "status_reason": {"code": code, "reason": reason},
            "basis": null, "package": null,
            "summary": [{"id": "now", "text": format!("지금: 계획을 세울 수 없음 — {reason}")}],
            "now": null, "wait": null, "evidence": null, "stop": null, "ladder": null,
            "reward": null, "invalidation": [], "expiry": null, "against": [],
            "chart": {"lines": [], "zones": []},
            "rules": rules_value(), "gaps": [],
        });
        if let Value::Object(map) = &mut data {
            for (k, v) in out {
                map.insert(k, v);
            }
        }
        data
    };
    let (set, dir) = match scenario::active_set(inputs.config, now_ns) {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "runtime_db",
                "runtime.sqlite",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return Ok((head("PACKAGE_UNAVAILABLE", reason), files));
        }
    };
    files.push(scenario::file("runtime_db", &dir, SourceStatus::Ok, None));
    let packages = scenario::scenario_packages(&set);
    let Some((strategy_id, ir, rule, state)) = packages.first().copied() else {
        return Ok((
            head(
                "NO_SCENARIO_PACKAGE",
                "활성 패키지 중 발견 규칙과 시나리오 생산자를 둘 다 가진 것이 없음".into(),
            ),
            files,
        ));
    };
    let (shadow, _) = match outlook::shadow(inputs.config) {
        Ok(found) => found,
        Err(reason) => {
            files.push(scenario::file(
                "shadow_config",
                "(미지정)",
                SourceStatus::Missing,
                Some(reason.clone()),
            ));
            return Ok((head("HISTORY_UNREADABLE", reason), files));
        }
    };
    let config_path = inputs
        .config
        .shadow_configs
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let benchmark = shadow.benchmark(market).map(str::to_string);
    let history = match outlook::bars(
        &shadow,
        &config_path,
        &set,
        market,
        instrument,
        benchmark.as_deref(),
        now_ns,
    ) {
        Ok((history, _)) => history,
        Err(reason) => {
            files.push(scenario::file(
                "lake_d1",
                &shadow.lake_root().display().to_string(),
                SourceStatus::Unreadable,
                Some(reason.clone()),
            ));
            return Ok((head("HISTORY_UNREADABLE", reason), files));
        }
    };
    files.push(scenario::file(
        "shadow_config",
        &history.config,
        SourceStatus::Ok,
        None,
    ));
    files.push(scenario::file(
        "lake_d1",
        &shadow.lake_root().display().to_string(),
        SourceStatus::Ok,
        None,
    ));
    let d1 = history.lane(instrument, Timeframe::D1);
    let w1 = history.lane(instrument, Timeframe::W1);
    let runner = match bot::read_detailed(inputs.config, inputs.names, inst, now_us) {
        Ok(read) => {
            files.extend(read.files);
            RunnerView::from_read(&read.data, &read.grades, strategy_id)
        }
        Err(_) => RunnerView::unavailable(
            "UNREADABLE",
            "러너 상태 DB 를 읽지 못함 — 러너 후보·등급 없이 계산".to_string(),
        ),
    };
    let lake = inputs.root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let market_edge = stock_analysis::edge::MarketEdgeCache::global()
        .get(&lake, market.code())
        .map_err(|error| error.to_string());
    let mut data = compose(&PlanInput {
        market,
        strategy_id,
        ir,
        d1: &d1,
        w1: &w1,
        calendar: history.calendar.as_ref(),
        now_ns,
        runner: &runner,
        market_edge: &market_edge,
    });
    if let Value::Object(map) = &mut data {
        for (key, value) in &identity {
            map.insert(key.clone(), value.clone());
        }
        map.insert("symbol".into(), json!(instrument));
        if let Value::Object(package) = &mut map["package"]
            && let Value::Object(more) =
                scenario::package_value(&set, strategy_id, ir, rule, state, packages.len() - 1)
        {
            for (key, value) in more {
                package.entry(key).or_insert(value);
            }
        }
    }
    Ok((data, files))
}

#[cfg(test)]
mod tests;
