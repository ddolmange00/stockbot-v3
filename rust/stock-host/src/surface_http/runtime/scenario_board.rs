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

use serde_json::{Value, json};

use super::display;
use super::read::{self, Defect};
use super::{
    Answer, NANOS_PER_MICRO, Refused, candidate_row, check_market, open_all, position_row,
    sql_refused,
};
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

/// The lot's ladder legs (empty: a lot without a ladder), through the reducer's accessors.
fn legs_of(state: &stock_position::state::PositionState) -> Vec<Value> {
    state
        .ladder()
        .rungs()
        .iter()
        .map(|r| {
            json!({
                "kind": r.kind().code(),
                "price": read::fixed(r.trigger_price()),
                "qty": read::fixed(r.planned_qty()),
                "status": r.status().code(),
                "generation": r.generation(),
            })
        })
        .collect()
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
            pick(row, &[("e", "avg_price"), ("x", "x"), ("h", "stop"), ("h_initial", "initial_stop")]),
            |key| match key {
                "x" => blank::not_applicable("이 로트는 진입 때 구조 무효선 X 를 얼리지 않음"),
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
            lots.push((p.updated_at_ns, lot_line(&row, legs_of(&p.state))));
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
}
