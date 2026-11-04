//! `ui.scenario_board.v1` — `GET /api/v1/runtime/scenario-board?market=KR|US`
//! (`plan/impl/DESK-1018.md` §3.6 C7, f1 2026-10-18): every open scenario and every open lot of
//! the market's Shadow deployments in one read — the board's one price line per row.
//!
//! Read on request through the §16 read-only opener, one deferred read per database:
//!
//! * a candidate row = a `SCENARIO_READY` candidate with a scenario ([`super::read::lane_rows`]):
//!   its frozen coordinates (`entry` E, `structure_floor` X, `stop` H, `target`), the entry
//!   state, the wait label, the expiry, the last why-not, and its display cells (`current` mark,
//!   `distance` to entry / stop / target — [`super::display::Book`]: the live quote, else the last
//!   completed daily close, since runtime generation 29 keeps no runner valuation);
//! * a lot row = a `position_state` row not `CLOSED` ([`super::position_row`]): its average,
//!   the line X, the stop in force H (and the first one), the quantity and whether it is held,
//!   the zone machine's support / watched band and touch, its ladder legs read through the
//!   reducer's own type (`PositionState::ladder` — kind, planned price and quantity, status,
//!   plan generation), and its valuation
//!   (mark, unrealized net, R).
//!
//! Rows: lots first (newest update first), then candidates in the Z4 order (expiry soonest,
//! then id). Every value is the owner's; nothing is computed here but the selection and the
//! display cells ([`super::display`]: the mark, the distances, a lot's figures at the mark).
//!
//! OVERHAUL-1103 O-24 (정민님 11-04 "눌림매수인데 왜 분할 진입 계획이 없지?" · "무효선은 왜 아직도 남아있는거지"):
//! each leg of a lot states what became of it, read from the reducer's rung and the runner's own
//! record of its order (`ManageMemory`) — `state` `PLANNED` (not sent) · `WORKING` (resting) ·
//! `CANCELLING` · `FILLED` · `CARRIED` (its `DAY` order ended and the runner re-arms it, the runner's
//! own `leg_rearms` with the re-arm latch, kill and X exit — `rearm_at` = the next session's open on
//! the deployment's calendar, the runner lays it on that session's first print) · `ENDED` (with
//! `ended_cause`: the cancel management asked, the venue's refusal, or why it is not re-armed) ·
//! `WITHDRAWN_BELOW_STOP` · `DISCARDED`; with the day it was sent and when it ended. The lot's
//! `levels.x` is the close-break line the runner judges (`entry_structure_lo`); `levels.x_scenario`
//! is the scenario's X the first fill re-anchored it from (`reanchor_x`: `min(X, average − 1 D1 ATR
//! at entry)`), kept for the entry's cushion only.
//!
//! A lot also carries its TP1 guard (`tp1_guard{qty, line, order}` — the guarded half's stop, the
//! reducer's) and its TP1 / TP2 lines (`tp_lines`, the runner's frozen `pm.tp1` machine) as
//! `position_row` states them.
//!
//! The one value this board computes: a lot not held yet (its entry order resting, `held = false`)
//! states how far its entry limit (the lot's `avg_price` until the first fill) stands from the
//! mark — `entry_distance{price, distance_bp, basis}`, `(limit − mark) × 10,000 ÷ mark`
//! floored, the runner's own `LEVEL_MINUS_MARK_BP_OF_MARK` for a candidate's entry (the runner
//! publishes no distance for a lot). A held lot has none (`NOT_APPLICABLE`).
//!
//! `rows=LOT` (or `CANDIDATE`) keeps one kind only — the 자동매매 holdings table reads the lots
//! (their legs and entry distance) without the market's every open scenario.
//!
//! Not on the board yet, said in `gaps`: the next condition's code (T1.6 / T1.7 — the runner
//! publishes none).

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};
use serde_json::{Value, json};
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::execution::OrderState;
use stock_domain::market::MarketId;
use stock_position::{KillState, LadderRung, RungStatus};

use super::display;
use super::read::{self, Defect};
use super::{
    Answer, NANOS_PER_MICRO, Refused, candidate_row, check_market, open_all, position_row,
    sql_refused,
};
use crate::composition::manage::{CancelReason, ManageMemory, leg_rearms};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;

/// `ui.scenario_board.v1`.
pub const SCENARIO_BOARD: &str = "ui.scenario_board.v1";

/// What the board does not carry yet, and who owes it.
fn gaps() -> Vec<Value> {
    vec![
        json!({"field": "next_condition", "reason": "다음 조건 한 줄(서버 문장 코드) — 러너가 대기 중인 조건 코드를 게시하지 않음(T1.6·T1.7 계약 뒤)"}),
    ]
}

/// The keys of `from` the board keeps, in its own names.
fn pick(from: &Value, keys: &[(&str, &str)]) -> Value {
    let mut out = serde_json::Map::new();
    for (to, key) in keys {
        out.insert((*to).to_string(), from[*key].clone());
        let why = &from[format!("{key}_blank_reason")];
        if !why.is_null() {
            out.insert(format!("{to}_blank_reason"), why.clone());
        }
    }
    Value::Object(out)
}

/// One day in nanoseconds: a reaped leg is judged carried as of the next day (the order preview's
/// rule, `order_preview::lines`).
const NS_PER_DAY: i64 = 86_400_000_000_000;

/// What a leg cell reads beyond its rung (module doc, O-24).
struct LegFacts<'a> {
    /// The runner's record of the lot; `None` = the sidecar did not read (the cells say so).
    memory: Option<&'a ManageMemory>,
    /// The deployment's calendar of the lot's market; `None` = no `--shadow-config` calendar.
    calendar: Option<&'a dyn MarketCalendar>,
    /// The venue's or preflight's refusal of each refused leg order, by intent (`execution_events`).
    refusals: &'a BTreeMap<String, String>,
    /// The read's instant.
    now_ns: i64,
}

/// The lot's ladder legs (empty: a lot without a ladder), through the reducer's accessors, each with
/// what became of it (module doc, O-24).
fn legs_of(state: &stock_position::state::PositionState, facts: &LegFacts<'_>) -> Vec<Value> {
    state
        .ladder()
        .rungs()
        .iter()
        .map(|r| {
            let mut cell = json!({
                "id": r.id().as_str(),
                "kind": r.kind().code(),
                "price": read::fixed(r.trigger_price()),
                "qty": read::fixed(r.planned_qty()),
                "status": r.status().code(),
                "generation": r.generation(),
                "filled": r.filled_qty().to_string(),
            });
            leg_fate(&mut cell, state, r, facts);
            cell
        })
        .collect()
}

/// A leg's `state`, its order's facts and why it ended (module doc, O-24).
#[allow(clippy::too_many_lines)]
fn leg_fate(
    cell: &mut Value,
    state: &stock_position::state::PositionState,
    rung: &LadderRung,
    facts: &LegFacts<'_>,
) {
    let intent = rung
        .order()
        .map(|order| order.order_id().as_str().to_owned());
    let memory = facts.memory;
    let sent = intent.as_deref().and_then(|intent| {
        memory.and_then(|memory| {
            memory
                .ladder_legs()
                .into_iter()
                .find(|(id, _, _)| *id == intent)
                .map(|(_, sent, ended)| (sent, ended))
        })
    });
    let cancel = intent
        .as_deref()
        .and_then(|intent| memory.and_then(|memory| memory.buy_cancel_reason(intent)));
    let order_state = intent
        .as_deref()
        .and_then(|intent| memory.and_then(|memory| memory.buy_state(intent)));
    let below = CancelReason::LegWithdrawnBelowStop;
    let folded = memory
        .and_then(ManageMemory::ticket)
        .is_some_and(|ticket| ticket.ended.contains_key(rung.id().as_str()));
    // The runner's own re-arm rule (`leg_rearms`, judged as of the next day) and what holds a
    // re-arm beyond the rung (`rearm_allowed`'s lot terms the record states: the latch, a kill, a
    // decided X exit, a broken close).
    // O-24b: a refused leg the lot kept no refusal of reads the ledger's (the runner reads it once
    // a run the same way, `refused_legs_unread`).
    let ledger_refusal = intent
        .as_deref()
        .and_then(|intent| facts.refusals.get(intent))
        .cloned();
    let kept_refusal = intent
        .as_deref()
        .and_then(|intent| memory.and_then(|memory| memory.leg_refusal(intent)))
        .map(str::to_owned);
    let with_refusal = match (memory, intent.as_deref(), &kept_refusal, &ledger_refusal) {
        (Some(memory), Some(intent), None, Some(refusal)) => {
            Some(memory.with_leg_refusal(intent, refusal))
        }
        _ => None,
    };
    let judged = with_refusal.as_ref().or(memory);
    let rearms = match (judged, rung.status()) {
        (Some(memory), RungStatus::Reaped) => leg_rearms(
            memory,
            state,
            rung,
            memory.market(),
            facts.calendar,
            facts.now_ns.saturating_add(NS_PER_DAY),
        ),
        _ => Some(false),
    };
    let held_by = memory.and_then(|memory| {
        if let Some(off) = memory.rearm_off() {
            Some(format!("재무장이 끝난 로트({off}) — 다시 걸지 않음"))
        } else if state.kill() == KillState::Engaged {
            Some("킬이 걸려 있음 — 해제 뒤에도 거둔 다리는 다시 걸지 않음".to_owned())
        } else if let Some(exit) = memory.x_exit() {
            Some(format!(
                "무효선 X 종가 이탈로 청산이 정해짐({}) — 다시 걸지 않음",
                exit.code()
            ))
        } else if memory.x_confirm().is_some_and(|confirm| confirm.broken) {
            Some("최근 종가 판정이 무효선 X 이탈 — 확인 전까지 다시 걸지 않음".to_owned())
        } else {
            None
        }
    });
    let carried = rearms == Some(true) && held_by.is_none();
    let word = match rung.status() {
        RungStatus::Planned => "PLANNED",
        RungStatus::Filled => "FILLED",
        _ if cancel == Some(below) || folded => "WITHDRAWN_BELOW_STOP",
        RungStatus::Working if cancel.is_some() => "CANCELLING",
        RungStatus::Working => "WORKING",
        RungStatus::CancelPending => "CANCELLING",
        RungStatus::Reaped if carried => "CARRIED",
        RungStatus::Reaped => "ENDED",
        RungStatus::Discarded => "DISCARDED",
    };
    let refusal = kept_refusal.or(ledger_refusal);
    let ended_cause: Option<String> = match word {
        "WITHDRAWN_BELOW_STOP" => Some(below.code().to_owned()),
        // A leg the runner's rule would re-arm but the lot's latch, kill or X exit holds: that is
        // why it ended (the blank reason), not the drain's or the venue's end of its order.
        "ENDED" if rearms == Some(true) && held_by.is_some() => None,
        "ENDED" | "CANCELLING" => match (cancel, order_state) {
            (_, Some(OrderState::Rejected)) => refusal.or_else(|| Some("REJECTED".to_owned())),
            (Some(reason), _) => Some(reason.code().to_owned()),
            _ => None,
        },
        "CARRIED" if order_state == Some(OrderState::Rejected) => refusal,
        "CARRIED" => cancel.map(|reason| reason.code().to_owned()),
        _ => None,
    };
    let rearm_at = if carried {
        facts.calendar.and_then(|calendar| {
            next_open(
                calendar,
                memory.map_or(MarketId::Kr, ManageMemory::market),
                sent.map(|s| s.0),
                facts.now_ns,
            )
        })
    } else {
        None
    };
    let object = cell.as_object_mut().expect("a leg cell is an object");
    object.insert("state".into(), json!(word));
    object.insert("intent_id".into(), json!(intent.as_deref()));
    object.insert(
        "order_state".into(),
        json!(order_state.map(OrderState::code)),
    );
    object.insert(
        "sent_on".into(),
        json!(sent.map(|(day, _)| day.format("%Y-%m-%d").to_string())),
    );
    object.insert(
        "ended_at".into(),
        sent.and_then(|(_, ended)| ended)
            .and_then(super::at_ns)
            .map_or(Value::Null, Value::String),
    );
    object.insert("ended_cause".into(), json!(ended_cause));
    object.insert(
        "rearm_at".into(),
        rearm_at
            .and_then(super::at_ns)
            .map_or(Value::Null, Value::String),
    );
    let no_memory = || {
        blank::unjudgeable(
            "러너 관리 기록(sidecar)을 ManageMemory 로 읽지 못함 — 이 다리 주문의 보낸 날 · 끝난 시각 · 취소 사유를 읽을 곳이 없음",
            "runtime.sqlite position_state sidecar_json",
            "읽기 실패",
        )
    };
    let has_memory = memory.is_some();
    let has_calendar = facts.calendar.is_some();
    let rejected = order_state == Some(OrderState::Rejected);
    blank::reason_nulls(cell, |key| match key {
        "intent_id" | "order_state" if intent.is_none() => {
            blank::not_applicable("주문을 내기 전의 다리 — 가격에 오면 러너가 건다")
        }
        "order_state" if !has_memory => no_memory(),
        "order_state" => blank::not_applicable("러너가 이 주문의 상태를 아직 보지 못함"),
        "sent_on" | "ended_at" if !has_memory => no_memory(),
        "sent_on" if intent.is_none() => blank::not_applicable("아직 보내지 않은 다리"),
        "sent_on" => blank::not_applicable("보낸 날 기록 없음 — 사다리 기록 전 주문"),
        "ended_at" if rejected => blank::not_applicable(
            "브로커 · 주문 전 검사가 거부한 주문 — 끝난 시각 기록은 취소로 끝난 주문만",
        ),
        "ended_at" => {
            blank::not_applicable("이 다리 주문이 취소로 끝난 기록 없음 — 대기 중 · 체결 · 주문 전")
        }
        "ended_cause" => match word {
            "ENDED" if !has_memory => no_memory(),
            "ENDED" if held_by.is_some() => {
                blank::not_applicable(held_by.clone().unwrap_or_default())
            }
            "ENDED" if rearms.is_none() => blank::unjudgeable(
                "거래소가 끝낸 주문 — 배포 설정에 거래소 달력이 없어 다음 세션에 다시 걸리는지 판정하지 못함",
                "shadow_config.v1 calendars",
                "달력 없음",
            ),
            "ENDED" if rung.filled_qty() > 0 => {
                blank::not_applicable("일부 체결 뒤 끝난 다리 — 일부 체결 다리는 다시 걸지 않음")
            }
            "ENDED" => blank::not_applicable(
                "세션 중에 끝난 주문(운영 · execd 취소) 또는 손절 줄 아래 — 다음 세션 재무장 조건(세션 끝 만료 · 손절 줄 위 · 체결 없음) 밖",
            ),
            "CARRIED" => blank::not_applicable(
                "거래소가 세션 끝에 끝낸 당일 주문 — 다음 세션에 같은 가격 · 수량으로 다시 걸림(재무장)",
            ),
            "DISCARDED" => blank::not_applicable(
                "주문을 내기 전에 러너가 계획을 거둠 — 로트 기록이 거둔 까닭을 남기지 않음",
            ),
            "FILLED" => blank::not_applicable("체결됨"),
            "CANCELLING" => blank::not_applicable("취소 요청 중 — 브로커 답 대기"),
            _ => blank::not_applicable("끝나지 않은 다리"),
        },
        "rearm_at" if word == "CARRIED" && !has_calendar => blank::unjudgeable(
            "배포 설정에 거래소 달력이 없어 다음 세션 시작 시각을 정하지 못함",
            "shadow_config.v1 calendars",
            "달력 없음",
        ),
        "rearm_at" if word == "CARRIED" => blank::unjudgeable(
            "달력에 14일 안 다음 개장 세션 없음",
            "shadow_config.v1 calendars",
            "범위 밖",
        ),
        "rearm_at" => blank::not_applicable("다시 걸 다리가 아님"),
        other => blank::unjudgeable(
            format!("다리 칸 {other} 값이 없음"),
            "runtime.sqlite position_state",
            "값 없음",
        ),
    });
}

/// The open of the first session after `sent` (and not yet over at `now_ns`) on `calendar` — the
/// session whose first print re-arms a carried leg (`l7`); `None` past 14 days or unreadable.
fn next_open(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    sent: Option<NaiveDate>,
    now_ns: i64,
) -> Option<i64> {
    let today = local_datetime(now_ns, market_tz(market)).date_naive();
    let after = sent.and_then(|day| day.checked_add_days(Days::new(1)))?;
    let from = after.max(today);
    (0..14)
        .filter_map(|offset| from.checked_add_days(Days::new(offset)))
        .find_map(|day| match session_interval(Timeframe::D1, calendar, day) {
            Ok(Some(session)) if session.end_ns > now_ns => Some(session.start_ns),
            _ => None,
        })
}

/// The refusal of each refused leg order of `state` (its last `execution_events` row's
/// `PreflightDenied` / `Rejected` reason, read as the runner reads it — `refusal_code`). A table
/// that does not read leaves the cell `REJECTED` alone.
fn refusals_of(
    tx: &rusqlite::Transaction<'_>,
    state: &stock_position::state::PositionState,
    memory: Option<&ManageMemory>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let Some(memory) = memory else { return out };
    for rung in state.ladder().rungs() {
        let Some(order) = rung.order() else { continue };
        let intent = order.order_id().as_str();
        if memory.buy_state(intent) != Some(OrderState::Rejected) {
            continue;
        }
        let row: Option<String> = tx
            .query_row(
                "SELECT event_json FROM execution_events WHERE intent_id = ?1 ORDER BY causal_seq DESC LIMIT 1",
                [intent],
                |row| row.get(0),
            )
            .ok();
        let Some(event) = row.and_then(|text| serde_json::from_str::<Value>(&text).ok()) else {
            continue;
        };
        let refused = &event["event"];
        let text = refused["PreflightDenied"]["reason"]
            .as_str()
            .or_else(|| refused["Rejected"]["reason"].as_str());
        if let Some(text) = text {
            // The runner's own reading (`refusal_code`): the preflight's JSON `reason`, a venue
            // class with its code, else the text — `PREFLIGHT_UNOBSERVED: <why>` as O-30 keeps it.
            out.insert(
                intent.to_owned(),
                crate::composition::manage::refusal_code(text),
            );
        }
    }
    out
}

/// A `levels` block with a reason beside each price the owner left empty (the owner's own reason
/// first, [`pick`] carried it).
fn levels(mut block: Value, why: impl Fn(&str) -> Value) -> Value {
    blank::reason_nulls(&mut block, why);
    block
}

/// Why a row has no symbol or name: the projected row's own sentence (`blank_reason`, where
/// `named` puts it).
fn name_reason(row: &Value) -> Value {
    match &row["blank_reason"] {
        Value::Null => blank::unjudgeable(
            "이 종목의 시장 기호·이름 없음",
            "shadow_config · 종목 사전",
            "값 없음",
        ),
        why => why.clone(),
    }
}

fn candidate_line(row: &Value) -> Value {
    let s = &row["scenario"];
    let mut line = json!({
        "kind": "CANDIDATE",
        "id": row["candidate_id"],
        "instrument_id": row["instrument_id"],
        "symbol": row["symbol"],
        "name": row["name"],
        "strategy_id": row["strategy_id"],
        "structural_scope": row["structural_scope"],
        "state": row["entry_state"],
        "levels": levels(
            pick(s, &[("e", "entry"), ("x", "structure_floor"), ("h", "stop"), ("target", "target")]),
            |key| match key {
                "x" => blank::not_applicable("이 시나리오는 구조 무효선 X 를 얼리지 않음"),
                "h" => blank::not_applicable("시나리오에 손절가 없음"),
                "target" => blank::not_applicable("목표가 없음 — 추적 청산"),
                _ => blank::unjudgeable(format!("시나리오에 {key} 없음"), "runtime.sqlite candidate_record", "값 없음"),
            },
        ),
        "current": row["current"],
        "distance": row["distance"],
        "wait_label": s["wait_label"],
        "expiry_at": s["expiry_at"],
        "last_why_not": row["last_why_not"],
    });
    blank::reason_nulls(&mut line, |key: &str| match key {
        "state" => blank::not_applicable(
            "진입 상태 없음 — 시나리오 준비 뒤 아직 진입 기계가 상태를 찍지 않음",
        ),
        "wait_label" => blank::not_applicable("시나리오의 대기 표지 없음"),
        "expiry_at" => blank::not_applicable("시나리오에 만료 시각 없음"),
        "last_why_not" => {
            blank::not_applicable("미진입 사유 기록 없음 — 아직 판정하지 않았거나 막힌 적 없음")
        }
        "symbol" | "name" => name_reason(row),
        _ => blank::unjudgeable(
            format!("후보 행에 {key} 없음"),
            "runtime.sqlite candidate_record",
            "값 없음",
        ),
    });
    line
}

/// `(level − mark) × 10,000 ÷ mark`, floored (the runner's `LEVEL_MINUS_MARK_BP_OF_MARK`): how far
/// `level` stands from `mark` in basis points of the mark. `None` without a positive mark or for a
/// value that is not a plain decimal.
pub(super) fn bp_of_mark(level: &str, mark: &str) -> Option<i64> {
    let (l, ls) = display::parse_decimal(level)?;
    let (m, ms) = display::parse_decimal(mark)?;
    let scale = ls.max(ms);
    let widen =
        |raw: i128, from: u8| raw.checked_mul(10_i128.checked_pow(u32::from(scale - from))?);
    let (l, m) = (widen(l, ls)?, widen(m, ms)?);
    if m <= 0 {
        return None;
    }
    i64::try_from(l.checked_sub(m)?.checked_mul(10_000)?.div_euclid(m)).ok()
}

/// A lot's `entry_distance` and, when it has none, why (module doc).
fn entry_distance(row: &Value) -> (Value, Value) {
    if row["held"] != Value::Bool(false) {
        return (
            Value::Null,
            blank::not_applicable("보유 중인 로트 — 진입 지정가까지의 거리는 체결 전 로트만"),
        );
    }
    let limit = row["avg_price"].as_str();
    let mark = row["valuation"]["mark"]["price"].as_str();
    match (limit, mark) {
        (Some(limit), Some(mark)) => match bp_of_mark(limit, mark) {
            Some(bp) => (
                json!({"price": limit, "distance_bp": bp, "basis": "LEVEL_MINUS_MARK_BP_OF_MARK"}),
                Value::Null,
            ),
            None => (
                Value::Null,
                blank::unjudgeable(
                    format!("지정가 {limit} · 기준가 {mark} 로 거리를 잴 수 없음"),
                    "기준가",
                    "값 이상",
                ),
            ),
        },
        (None, _) => (
            Value::Null,
            blank::unjudgeable(
                "로트에 진입 지정가(평단 칸) 없음",
                "runtime.sqlite position_state",
                "값 없음",
            ),
        ),
        (_, None) => (
            Value::Null,
            blank::unjudgeable(
                row["valuation"]["mark"]["blank_reason"]
                    .as_str()
                    .unwrap_or("로트 행에 기준가 칸 없음"),
                "기준가",
                "값 없음",
            ),
        ),
    }
}

fn lot_line(row: &Value, legs: Vec<Value>) -> Value {
    let zone = &row["zone"];
    let (distance, distance_why) = entry_distance(row);
    let mut line = json!({
        "kind": "LOT",
        "id": row["position_id"],
        "account_id": row["account_id"],
        "instrument_id": row["instrument_id"],
        "symbol": row["symbol"],
        "name": row["name"],
        "strategy_id": row["strategy"],
        "state": row["phase"],
        "held": row["held"],
        "qty": row["qty"],
        "levels": levels(
            pick(row, &[("e", "avg_price"), ("x", "x"), ("x_scenario", "x_scenario"), ("h", "stop"), ("h_initial", "initial_stop")]),
            |key| match key {
                "x" => blank::not_applicable("이 로트는 진입 때 구조 무효선 X 를 얼리지 않음"),
                "x_scenario" => blank::not_applicable(
                    "첫 체결 때 무효선 X 를 옮기지 않음 — 시나리오 X 그대로(이미 평단 − 1 ATR 이하이거나 X 종가 판정 로트가 아님)",
                ),
                "h" | "h_initial" => blank::not_applicable("로트에 손절가 없음"),
                _ => blank::unjudgeable(format!("로트에 {key} 없음"), "runtime.sqlite position_state", "값 없음"),
            },
        ),
        "current": row["valuation"]["mark"],
        "valuation": pick(&row["valuation"], &[("unrealized_net", "unrealized_net"), ("r_multiple_bp", "r_multiple_bp")]),
        "zone": if zone.is_object() {
            pick(zone, &[("support", "support"), ("watch", "watch"), ("touched", "touched"), ("rev", "rev")])
        } else {
            Value::Null
        },
        "legs": legs,
        "entry_distance": distance,
        "tp1_guard": row["tp1_guard"],
        "tp_lines": row["tp_lines"],
    });
    let zone_why = row["zone_blank_reason"].clone();
    blank::reason_nulls(&mut line, |key: &str| match key {
        "entry_distance" => distance_why.clone(),
        "zone" if !zone_why.is_null() => zone_why.clone(),
        "zone" => blank::not_applicable("존 기계 기록 없음"),
        "current" => blank::unjudgeable("로트 행에 평가 칸 없음", "기준가", "값 없음"),
        "symbol" | "name" => name_reason(row),
        "tp1_guard" | "tp_lines" => row[format!("{key}_blank_reason")].clone(),
        _ => blank::unjudgeable(
            format!("로트 행에 {key} 없음"),
            "runtime.sqlite position_state",
            "값 없음",
        ),
    });
    line
}

/// Which rows `rows=` keeps: `(lots, candidates)` — absent = both.
fn kinds(rows: Option<&str>) -> Result<(bool, bool), Refused> {
    match rows {
        None => Ok((true, true)),
        Some("LOT") => Ok((true, false)),
        Some("CANDIDATE") => Ok((false, true)),
        Some(_) => Err(Refused::Invalid(
            "INVALID_ROWS",
            "rows 는 LOT 또는 CANDIDATE(없으면 둘 다)".into(),
        )),
    }
}

/// `ui.scenario_board.v1` of `market` at `now_us` — `rows` keeps one kind (module doc).
pub fn read(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    rows: Option<&str>,
    now_us: i64,
) -> Answer {
    read_with(config, names, market, rows, now_us, None)
}

/// [`read`] with the desk's lake reads (`reads`: the daily closes a mark falls back to,
/// [`super::display::Book`]).
pub fn read_with(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    rows: Option<&str>,
    now_us: i64,
    reads: Option<&crate::surface_http::analysis::InstrumentReads>,
) -> Answer {
    let market = check_market(market)?;
    let (want_lots, want_candidates) = kinds(rows)?;
    let opened = open_all(config);
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let book = super::display::Book::new(config, &opened.instruments, reads, now_ns);
    // O-24: the calendar a carried leg's next session is read on (none = the cells say so).
    let shadow = crate::surface_http::outlook::shadow(config).ok();
    let calendar = shadow
        .as_ref()
        .and_then(|(shadow, _)| super::market_id(market).and_then(|id| shadow.market_calendar(id)));
    let mut defects: Vec<Defect> = Vec::new();
    let mut lots: Vec<(i64, Value)> = Vec::new();
    let mut candidates: Vec<(i64, String, Value)> = Vec::new();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let tx = conn.unchecked_transaction().map_err(sql_refused)?;
        let shown = book.display();
        let scenarios = if want_candidates {
            read::lane_rows(&tx, "SCENARIO_READY", None, &mut defects).map_err(sql_refused)?
        } else {
            Vec::new()
        };
        for c in scenarios {
            if opened.instruments.market(&c.instrument_id) != Some(market) {
                continue;
            }
            let Some(expiry) = c
                .record
                .scenario
                .as_ref()
                .map(|s| s.coordinates().expiry_at_ns())
            else {
                continue;
            };
            let mut row = candidate_row(&c, &opened.instruments, None, names);
            display::decorate_candidate(&mut row, shown);
            candidates.push((expiry, c.record.id.as_str().to_string(), row));
        }
        let positions = if want_lots {
            read::position_rows(
                &tx,
                &format!(
                    "SELECT {} FROM position_state WHERE json_extract(state_json, '$.phase') IS NOT 'CLOSED' ORDER BY updated_at_ns DESC, position_id",
                    read::POSITION_COLUMNS
                ),
                &[],
                &mut defects,
            )
            .map_err(sql_refused)?
        } else {
            Vec::new()
        };
        for p in positions {
            if opened.instruments.market(&p.instrument_id) != Some(market) {
                continue;
            }
            let mut row = position_row(&p, &opened.instruments, names);
            display::decorate_position(&mut row, shown);
            let memory = serde_json::from_value::<ManageMemory>(p.sidecar.clone()).ok();
            // O-24: the scenario's X the first fill re-anchored the line from (cushion only).
            row["x_scenario"] = memory
                .as_ref()
                .and_then(ManageMemory::scenario_x)
                .map_or(Value::Null, |x| Value::String(read::fixed(x)));
            let refusals = refusals_of(&tx, &p.state, memory.as_ref());
            let facts = LegFacts {
                memory: memory.as_ref(),
                calendar: calendar.as_deref().map(|c| c as &dyn MarketCalendar),
                refusals: &refusals,
                now_ns,
            };
            lots.push((p.updated_at_ns, lot_line(&row, legs_of(&p.state, &facts))));
        }
        tx.finish().map_err(sql_refused)?;
    }
    lots.sort_by_key(|lot| std::cmp::Reverse(lot.0));
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let (lot_count, candidate_count) = (lots.len(), candidates.len());
    // 정민님 2026-10-22: the candidates near their line (or working) as lines, the rest counted
    // by why (`focus`) — the US board held 1,738 rows and was cut to 873 silently.
    let focus = super::focus::Focus::read(&config.state_dirs, now_ns);
    let (shown, candidate_focus) =
        focus.split(candidates.into_iter().map(|(_, _, row)| row).collect());
    let rows: Vec<Value> = lots
        .into_iter()
        .map(|(_, v)| v)
        .chain(shown.iter().map(candidate_line))
        .collect();
    let blank = if !opened.instruments.configured() {
        Some("배포 설정(--shadow-config)이 없어 후보·로트의 시장을 정할 수 없음".to_string())
    } else {
        super::not_ready(&opened.files)
    };
    Ok((
        json!({
            "market": market,
            "rows": rows,
            "lot_count": lot_count,
            "candidate_count": candidate_count,
            "candidate_focus": candidate_focus,
            "order": "로트(최근 갱신 순) → 후보(만료 이른 순, 같으면 id)",
            "gaps": gaps(),
            "row_defects": defects.iter().map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason})).collect::<Vec<_>>(),
            "blank_reason": blank,
        }),
        opened.files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_candidate_line_keeps_the_scenario_prices_and_says_why_one_is_missing() {
        let row = json!({
            "candidate_id": "cand:1", "instrument_id": "KR_005930", "symbol": "005930", "name": "삼성전자",
            "strategy_id": "S04", "structural_scope": "D1_SETUP_A2_T2", "entry_state": "ARMED",
            "scenario": {"entry": "71000", "structure_floor": null, "stop": "68000", "target": null,
                         "wait_label": "PULLBACK", "expiry_at": "2026-10-20T06:30:00.000000Z"},
            "current": {"price": "72400"}, "distance": {"entry": "-190"}, "last_why_not": null,
        });
        let line = candidate_line(&row);
        assert_eq!(line["kind"], "CANDIDATE");
        assert_eq!(line["levels"]["e"], "71000");
        assert_eq!(line["levels"]["h"], "68000");
        assert!(line["levels"]["x"].is_null());
        assert_eq!(line["levels"]["x_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(
            line["levels"]["target_blank_reason"]["text"],
            "목표가 없음 — 추적 청산"
        );
        assert_eq!(line["last_why_not_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(line["state"], "ARMED");
    }

    #[test]
    fn a_lot_line_carries_the_owners_reasons_and_its_legs() {
        let row = json!({
            "position_id": "acct:lot1", "account_id": "acct", "instrument_id": "KR_005930",
            "symbol": "005930", "name": "삼성전자", "strategy": "S04", "phase": "OPEN", "held": true,
            "qty": "10", "avg_price": "70000", "x": null, "x_blank_reason": "진입 때 X 를 얼리지 않은 로트",
            "stop": "67000", "initial_stop": "66000",
            "valuation": {"mark": {"price": "72400"}, "unrealized_net": "24000", "r_multiple_bp": 6000},
            "zone": null, "zone_blank_reason": "존 기계가 이 로트를 기록하지 않음",
            "tp1_guard": {"qty": "5", "line": "71200", "order": null},
            "tp_lines": null, "tp_lines_blank_reason": "TP1 · TP2 선 그리기 전",
        });
        let legs = vec![
            json!({"kind": "LADDER", "price": "69000", "qty": "5", "status": "PLANNED", "generation": 0}),
        ];
        let line = lot_line(&row, legs);
        assert_eq!(line["levels"]["e"], "70000");
        // The owner's own reason is carried, not replaced.
        assert_eq!(
            line["levels"]["x_blank_reason"],
            "진입 때 X 를 얼리지 않은 로트"
        );
        assert_eq!(
            line["zone_blank_reason"],
            "존 기계가 이 로트를 기록하지 않음"
        );
        assert_eq!(line["legs"][0]["price"], "69000");
        assert_eq!(line["current"]["price"], "72400");
        assert_eq!(line["valuation"]["r_multiple_bp"], 6000);
        // The guarded half's stop and the TP lines, as position_row states them (and their reasons).
        assert_eq!(line["tp1_guard"]["line"], "71200");
        assert_eq!(line["tp_lines_blank_reason"], "TP1 · TP2 선 그리기 전");
        // No ladder = no legs (an empty list, not a blank).
        assert_eq!(lot_line(&row, Vec::new())["legs"], json!([]));
        // A held lot has no entry distance — said, not left bare.
        assert!(line["entry_distance"].is_null());
        assert_eq!(
            line["entry_distance_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );
    }

    #[test]
    fn the_entry_distance_floors_like_the_runners_candidate_distance() {
        // The runner's published candidate distances (US board 2026-10-22): APA 49.85 vs mark
        // 50.125 = -55, BTE 5.45 vs 5.405 = 83, KBR 37.15 vs 37.175 = -7, MPC 470.99 vs 473.18 = -47.
        assert_eq!(bp_of_mark("49.8500", "50.1250"), Some(-55));
        assert_eq!(bp_of_mark("5.4500", "5.4050"), Some(83));
        assert_eq!(bp_of_mark("37.1500", "37.1750"), Some(-7));
        assert_eq!(bp_of_mark("470.9900", "473.1800"), Some(-47));
        assert_eq!(bp_of_mark("197400", "197400"), Some(0));
        assert_eq!(bp_of_mark("100", "0"), None);
        assert_eq!(bp_of_mark("1e3", "100"), None);
    }

    #[test]
    fn a_lot_waiting_for_its_entry_states_how_far_the_limit_is() {
        let mut row = json!({
            "position_id": "acct:lot2", "account_id": "acct", "instrument_id": "WDS",
            "symbol": "WDS", "name": "우드사이드", "strategy": "S04", "phase": "OPEN", "held": false,
            "qty": "0", "avg_price": "23.5300", "x": "22.3600", "stop": "22.1200",
            "initial_stop": "22.1200",
            "valuation": {"mark": {"price": "23.6650"}, "unrealized_net": null, "r_multiple_bp": null},
            "zone": null, "zone_blank_reason": "보유 수량 0",
            "tp1_guard": null, "tp1_guard_blank_reason": "TP1 전",
            "tp_lines": null, "tp_lines_blank_reason": "TP1 · TP2 선 그리기 전",
        });
        let line = lot_line(&row, Vec::new());
        assert_eq!(line["entry_distance"]["price"], "23.5300");
        assert_eq!(line["entry_distance"]["distance_bp"], -58);
        assert_eq!(
            line["entry_distance"]["basis"],
            "LEVEL_MINUS_MARK_BP_OF_MARK"
        );
        assert!(line.get("entry_distance_blank_reason").is_none());
        // Without a mark: blank, and why.
        row["valuation"]["mark"] = Value::Null;
        let line = lot_line(&row, Vec::new());
        assert!(line["entry_distance"].is_null());
        assert_eq!(line["entry_distance_blank_reason"]["code"], "UNJUDGEABLE");
    }

    #[test]
    fn rows_keeps_one_kind_or_refuses() {
        assert_eq!(kinds(None).ok(), Some((true, true)));
        assert_eq!(kinds(Some("LOT")).ok(), Some((true, false)));
        assert_eq!(kinds(Some("CANDIDATE")).ok(), Some((false, true)));
        assert!(kinds(Some("lots")).is_err());
    }

    /// The 096770 lot as `runtime.sqlite` held it on 11-04 (fixture `o24_096770_lot.json`): its leg
    /// as a `PositionState` and its runner record, mutated per case.
    fn lot_096770() -> (stock_position::state::PositionState, Value) {
        let doc: Value = serde_json::from_str(include_str!(
            "../../../tests/fixtures/runtime/o24_096770_lot.json"
        ))
        .expect("fixture");
        let state = serde_json::from_value(doc["state"].clone()).expect("PositionState");
        (state, doc["sidecar"].clone())
    }

    /// Every weekday of 2026-10 … 2026-12 is a KR trading day (09:00–15:30 KST).
    fn kr_calendar() -> stock_data::calendar::TradingDaySet {
        use chrono::Datelike;
        let start = NaiveDate::from_ymd_opt(2026, 10, 1).expect("date");
        let end = NaiveDate::from_ymd_opt(2026, 12, 31).expect("date");
        stock_data::calendar::TradingDaySet::new(
            MarketId::Kr,
            start
                .iter_days()
                .take_while(|day| *day <= end)
                .filter(|day| day.weekday().number_from_monday() <= 5)
                .collect(),
            Default::default(),
            Default::default(),
            (start, end),
            "o24-fixture",
        )
        .expect("calendar")
    }

    /// 2026-11-`day` `h`:`m` KST in ns.
    fn kst(day: u32, h: u32, m: u32) -> i64 {
        use chrono::TimeZone;
        chrono::FixedOffset::east_opt(9 * 3600)
            .expect("kst")
            .with_ymd_and_hms(2026, 11, day, h, m, 0)
            .single()
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns")
    }

    fn legs(sidecar: &Value, refusals: &BTreeMap<String, String>, now_ns: i64) -> Vec<Value> {
        let (state, _) = lot_096770();
        let memory = serde_json::from_value::<ManageMemory>(sidecar.clone()).ok();
        let calendar = kr_calendar();
        let facts = LegFacts {
            memory: memory.as_ref(),
            calendar: Some(&calendar),
            refusals,
            now_ns,
        };
        legs_of(&state, &facts)
    }

    const LEG: &str = "pm:lot:096770:S09_VALUE_PULLBACK_BUY@1.9.0:D1_SETUP_E4_RSI2_OVERSOLD_T6:DAYS:1@1793318610724388600#KR-PAPER-1:LADDER_LEG:1793577930938617100";

    /// O-24 (정민님 11-04 "눌림매수인데 왜 분할 진입 계획이 없지?"): 096770's leg 2 (119,600 × 10), sent
    /// 11-02, drained after the close (`DRAIN_RESTING_BUY`, the venue refused the cancel) and stated
    /// `CANCELLED` at 16:48 — the runner re-arms it, so the board shows it `CARRIED` with its sent
    /// day, its end and the next session's open (11-04 09:00 KST read the evening before; read at
    /// 09:10 the open has passed and the cell still names it — the next print lays it). Before the
    /// board sent only `REAPED` and the desk dropped the leg.
    #[test]
    fn a_drained_leg_reads_carried_with_its_order_facts() {
        let (_, sidecar) = lot_096770();
        let none = BTreeMap::new();
        let cell = &legs(&sidecar, &none, kst(3, 20, 0))[0];
        assert_eq!(cell["id"], "leg2");
        assert_eq!(cell["price"], "119600");
        assert_eq!(cell["qty"], "10");
        assert_eq!(cell["filled"], "0");
        assert_eq!(cell["status"], "REAPED");
        assert_eq!(cell["state"], "CARRIED");
        assert_eq!(cell["intent_id"], LEG);
        assert_eq!(cell["order_state"], "CANCELLED");
        assert_eq!(cell["sent_on"], "2026-11-02");
        assert_eq!(cell["ended_at"], "2026-11-02T07:48:31.909020Z");
        assert_eq!(cell["ended_cause"], "DRAIN_RESTING_BUY");
        assert_eq!(cell["rearm_at"], "2026-11-04T00:00:00.000000Z");
        let late = &legs(&sidecar, &none, kst(4, 9, 10))[0];
        assert_eq!(late["state"], "CARRIED");
        assert_eq!(late["rearm_at"], "2026-11-04T00:00:00.000000Z");
    }

    /// O-24: a leg ended by a cancel the lot asked (a pyramid's withdrawal) or refused before the
    /// venue (preflight `ACCOUNT_TRUTH_NOT_HEALTHY`, MNST 10-23) reads `ENDED` with that cause; a
    /// closed scenario's latch holds a re-armable leg `ENDED` with the latch said; an unread record
    /// says so.
    #[test]
    fn an_ended_leg_says_why() {
        let (_, sidecar) = lot_096770();
        let now = kst(3, 20, 0);
        let none = BTreeMap::new();

        let mut pyramid = sidecar.clone();
        pyramid["buys"][LEG]["cancel_wanted"] = json!("PYRAMID_WITHDRAWS_PLAN");
        let cell = &legs(&pyramid, &none, now)[0];
        assert_eq!(cell["state"], "ENDED");
        assert_eq!(cell["ended_cause"], "PYRAMID_WITHDRAWS_PLAN");
        assert!(cell["rearm_at"].is_null());
        assert_eq!(cell["rearm_at_blank_reason"]["code"], "NOT_APPLICABLE");

        let mut refused = sidecar.clone();
        refused["buys"][LEG]["state"] = json!("REJECTED");
        refused["buys"][LEG]["cancel_wanted"] = Value::Null;
        // O-24b: a refusal of the moment (MNST 10-23) re-arms the leg the next session — the
        // board reads the ledger's when the lot kept none, as the runner does once a run.
        let why = BTreeMap::from([(LEG.to_owned(), "ACCOUNT_TRUTH_NOT_HEALTHY".to_owned())]);
        let cell = &legs(&refused, &why, now)[0];
        assert_eq!(cell["state"], "CARRIED");
        assert_eq!(cell["order_state"], "REJECTED");
        assert_eq!(cell["ended_cause"], "ACCOUNT_TRUTH_NOT_HEALTHY");
        assert_eq!(cell["rearm_at"], "2026-11-04T00:00:00.000000Z");
        // ... a refusal that would refuse it again (the price band) keeps it ended, said.
        let band = BTreeMap::from([(LEG.to_owned(), "PRICE_OUTSIDE_DAILY_LIMIT".to_owned())]);
        let cell = &legs(&refused, &band, now)[0];
        assert_eq!(cell["state"], "ENDED");
        assert_eq!(cell["ended_cause"], "PRICE_OUTSIDE_DAILY_LIMIT");
        // ... and the lot's own kept refusal is read first.
        let mut kept = refused.clone();
        kept["ladder"]["leg_refused"] = json!({ LEG: "KILL_ENGAGED" });
        let cell = &legs(&kept, &why, now)[0];
        assert_eq!(cell["state"], "ENDED");
        assert_eq!(cell["ended_cause"], "KILL_ENGAGED");

        let mut closed = sidecar.clone();
        closed["judge"]["machines"]["ladder.rearm"]["state"] = json!("OffScenarioClosed");
        let memory = serde_json::from_value::<ManageMemory>(closed.clone()).expect("the record");
        assert_eq!(memory.rearm_off(), Some("SCENARIO_CLOSED"));
        let cell = &legs(&closed, &none, now)[0];
        assert_eq!(cell["state"], "ENDED");
        assert!(cell["ended_cause"].is_null());
        let text = cell["ended_cause_blank_reason"]["text"]
            .as_str()
            .unwrap_or_default();
        assert!(text.contains("SCENARIO_CLOSED"), "{text}");

        let cell = &legs(&json!({"unreadable": true}), &none, now)[0];
        assert_eq!(cell["state"], "ENDED");
        assert_eq!(cell["ended_cause_blank_reason"]["code"], "UNJUDGEABLE");
        assert_eq!(cell["sent_on_blank_reason"]["code"], "UNJUDGEABLE");
    }
}
