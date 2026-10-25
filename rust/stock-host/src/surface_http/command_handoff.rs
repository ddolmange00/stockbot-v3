//! The runner's answer to a person's order command, on the command receipt
//! (`plan/impl/STAGE-BOUNDARIES.md` §9-3, runtime generation 26 — de 172f33e7e): the command's
//! `human_handoff_resolutions` row in `runtime.sqlite` — how the runner acted on its handoff
//! (`ISSUED` · `REFUSED`, each with its registered code, or a protective handoff's `FILL` ·
//! `RECONCILE` · `EXPIRY`) — and, when the cause names an order intent, that order as the
//! runtime's own record holds it (`execution_intents.record_json`, read as
//! `stock_execution::OrderRecord`; its preflight denial or broker refusal from
//! `execution_events`). Read-only, on request.
//!
//! `reading` is this surface's one statement of what the row means, so the page states it and
//! judges nothing (the codes' meanings are de's, the H2 contract):
//!
//! | reading | when |
//! |---|---|
//! | `WORKING` | an issued order not ended: its unfilled shares rest at its limit — a market buy's ceiling — and the owner may cancel or modify it |
//! | `FILLED` · `CANCELLED` · `REJECTED` | an issued order that ended so |
//! | `CANCEL_SENT` | `HUMAN_CANCEL_SENT` while the cancelled order has not ended |
//! | `ORDER_GONE` | a correction cancelled the original and its replacement was not issued (`MODIFY_REPLACE_REFUSED`) or was denied (`MODIFY_REPLACED`, the replacement `REJECTED`) |
//! | `ORDER_STANDS` | `MODIFY_CANCEL_REFUSED`: the venue refused the cancel, the original stands |
//! | `FILLED_NO_REPLACE` | `MODIFY_FILLED_NO_REPLACE`: fills before the cancel ack left nothing to replace |
//! | `ORDER_ENDED` | `HUMAN_ORDER_ENDED`: the order a cancel or a correction named had ended (`cause` its bare state `FILLED` · `CANCELLED` · `REJECTED`, or `CANCELLED: …`), another command was already cancelling or correcting it (`CANCEL_PENDING: <command id> …`), the runtime holds no such order (`ORDER_UNKNOWN: …`), or the system was withdrawing it (`<cancel reason>: the system withdraws the order`) — nothing done (de 10-15) |
//! | `NOT_ISSUED` | any other `REFUSED`: no order went out |
//! | `ISSUED` | issued, its order not read (the reason beside it) |
//! | `PROTECT_FILLED` · `PROTECT_RECONCILED` · `PROTECT_EXPIRED` | a protective handoff's resolutions (`REDUCE` · `EXIT`) |
//! | `EXPIRED` | any other command's `EXPIRY` (`cause` = the command id): past its TTL, the runner never acted — an entry or an add never issued, a cancel or a correction never asked, a stop never raised |
//! | `APPLIED` | a lot command the runtime applied without an order (§9-3 `STOP_RAISE` → `HUMAN_STOP_RAISED`; `TP_LINE` → `HUMAN_TP_MOVED` / `TP_RETIRED` — cause = `<from>-><to>` in raw prices, `-` = no line, de 38b23f63c · ad3a37ca5), with `moved {from, to}` as decimals at the order account's market price scale (`null` for `-`) |
//! | `WAITING` | not resolved: the runner holds the order back for a brake that clears by itself (`human_handoff_waits`, de 930777669 — a statement of now, gone in the transaction that resolves the handoff) — `cause` the brake, `code` what it resolves under if its time runs out still waiting, `since` / `updated_at` |
//!
//! An issued person's add (`pm:<lot>:<cause>:<ns>`) carries `risk_budget {from, to, requested,
//! settled}`: `from` and the requested `to` are its `ENTRY_PM_INTENT` item's `risk_budget_from` /
//! `risk_budget_to` (de f29b8c378, owner-decision 9 — the add raises the lot's 1R), each at its own
//! scale, read off the execution plan the runner handed over with the order
//! (`execution_intents.request_json` `$.plan.decision.entry_pm_intent` — the decision prefix every
//! plan carries; generation 29 keeps no decision tape, FIX-1025 B7). The add raises it only for
//! what it bought (de 8d380f734), so `to` is the lot's latest `RISK_BUDGET_SETTLED` record of that
//! add (`manage_hold_record`, cause `HUMAN_ADD`, detail `intent_id` = the add's intent — de
//! 8ae0e5da4 — and `text` = `<from>-><to>` raw at that scale, `settled: true`) when there is one,
//! else the requested one. Absent when the plan states none — or no longer holds the intent (a
//! closed lot's intents are pruned with it).
//!
//! An order's `refusal` is its head as the runner reads it; `refusal_detail` is the venue's own
//! code under that head when the desk words one (`composition::manage::REFUSAL_DETAIL_CODES` — the
//! runtime's list, safety audit #6 LOW-2:
//! `OPPOSITE_BUY_KEPT` under `OPPOSITE_ORDER_PENDING`, a SELL not sent for a BUY a person placed or
//! one of unstated origin, which only the system's protective exit cancels). Then the block carries
//! `kept_buys`: the account's BUYs on the pair the runtime holds not ended now (`human` = a
//! person's, `working`, `cancelling`, price and shares) — the one to cancel for the SELL to go.
//!
//! A person's `REDUCE` / `EXIT` whose sell was refused waits (de e100ea4c4, `human_handoff_waits`:
//! `code` the refusal's head, `cause` = `"<detail>: <intent id>"`): its `WAITING` block carries that
//! sell as `order` (its head and detail as above) and, for `OPPOSITE_BUY_KEPT`, `kept_buys` the
//! same way — the receipt says which BUY holds the protective sell.
//!
//! A file before generation 26 has no `code` column: its rows read with `code` null (only
//! protective handoffs then — no `ISSUED` or `REFUSED` row exists before it).

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use stock_execution::{OrderEvent, OrderRecord};
use stock_runtime::human::HumanSide;

use crate::composition::manage::refusal_detail;

use super::blank;
use super::runtime::read::{self, fixed};
use crate::execution::ExecutionUpdate;
use crate::legacy_import::py::rfc3339_micros;

/// Where the rows are read from (the reason's `source`).
const SOURCE: &str = "runtime.sqlite human_handoff_resolutions · execution_intents";

/// One open of `runtime.sqlite` for the receipts of one answer.
pub struct HandoffReader {
    conn: Option<Connection>,
    why: Option<String>,
}

impl HandoffReader {
    /// Opens `state_dir`'s `runtime.sqlite` read-only (its generation checked).
    pub fn open(state_dir: &Path) -> HandoffReader {
        let (db, conn) = read::open_checked(
            state_dir,
            read::RUNTIME_DB,
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        );
        HandoffReader {
            why: conn.is_none().then(|| {
                db.reason
                    .unwrap_or_else(|| "runtime.sqlite 를 열지 못함".to_string())
            }),
            conn,
        }
    }

    /// `(handoff, its blank reason)` of command `command_id` (module doc); `ceiling` = the
    /// command asked a market buy, so its order's limit is the ceiling; `protective` = the command
    /// is a `REDUCE` / `EXIT` (the runtime's protective handoff), whose `EXPIRY` is the
    /// protection's.
    ///
    /// `price_scale` = the command's order account's market price scale: an `APPLIED` cause's raw
    /// `<from>-><to>` reads at it (`moved`).
    pub fn handoff(
        &self,
        command_id: &str,
        ceiling: bool,
        protective: bool,
        price_scale: Option<u8>,
    ) -> (Value, Value) {
        let Some(conn) = &self.conn else {
            return (
                Value::Null,
                blank::error(
                    "러너의 처리 결과를 읽지 못함",
                    SOURCE,
                    self.why.as_deref().unwrap_or("runtime.sqlite 를 열지 못함"),
                    None,
                ),
            );
        };
        match read_handoff(conn, command_id, ceiling, protective, price_scale) {
            Ok(Found::Resolved(block)) => (block, Value::Null),
            Ok(Found::Pending) => (
                Value::Null,
                blank::not_ready(
                    "러너가 아직 이 주문 명령을 처리하지 않음 — 다음 판단 회차에 나감 · 거부가 남는다",
                    None,
                    None,
                    "",
                ),
            ),
            Ok(Found::NoHandoff) => (
                Value::Null,
                blank::not_applicable(
                    "러너에 넘긴 주문이 없음 — 주문 명령이 아니거나(제동 · 켜기 · 끄기) 아직 러너에 전달 전",
                ),
            ),
            Err(error) => (
                Value::Null,
                blank::error(
                    "러너의 처리 결과를 읽지 못함",
                    SOURCE,
                    &error.to_string(),
                    None,
                ),
            ),
        }
    }
}

/// What the runtime holds of one command's handoff.
enum Found {
    /// Its resolution, read (module doc).
    Resolved(Value),
    /// Handed off, not resolved yet.
    Pending,
    /// No handoff of this command.
    NoHandoff,
}

/// A `human_handoff_resolutions` row: resolution, cause, resolved at, code, lot.
type Resolution = (String, String, i64, Option<String>, Option<String>);

fn read_handoff(
    conn: &Connection,
    command_id: &str,
    ceiling: bool,
    protective: bool,
    price_scale: Option<u8>,
) -> rusqlite::Result<Found> {
    let has_code: i64 = conn.query_row(
        "SELECT count(*) FROM pragma_table_info('human_handoff_resolutions') WHERE name = 'code'",
        [],
        |r| r.get(0),
    )?;
    let sql = if has_code > 0 {
        "SELECT resolution, cause, resolved_at_ns, code, position_id FROM human_handoff_resolutions \
         WHERE command_id = ?1"
    } else {
        "SELECT resolution, cause, resolved_at_ns, NULL, position_id FROM human_handoff_resolutions \
         WHERE command_id = ?1"
    };
    let row: Option<Resolution> = conn
        .query_row(sql, params![command_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .optional()?;
    let Some((resolution, cause, resolved_at_ns, code, position_id)) = row else {
        let handed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM human_execution_handoffs WHERE command_id = ?1)",
            params![command_id],
            |r| r.get(0),
        )?;
        if !handed {
            return Ok(Found::NoHandoff);
        }
        return Ok(waiting(conn, command_id)?.map_or(Found::Pending, Found::Resolved));
    };
    let record: Option<String> = conn
        .query_row(
            "SELECT record_json FROM execution_intents WHERE intent_id = ?1",
            params![cause],
            |r| r.get(0),
        )
        .optional()?;
    let (order, order_blank) = match &record {
        None => (
            None,
            blank::not_applicable("원인이 주문이 아님 — 거부 원인 · 체결 · 관측 id(위 cause)"),
        ),
        Some(text) => match serde_json::from_str::<OrderRecord>(text) {
            Ok(order) => (Some(order), Value::Null),
            Err(error) => (
                None,
                blank::error(
                    "러너의 주문 기록을 읽지 못함",
                    "runtime.sqlite execution_intents.record_json",
                    &error.to_string(),
                    None,
                ),
            ),
        },
    };
    let refusal = match &order {
        Some(_) => refusal_of(conn, &cause)?,
        None => None,
    };
    let reading = reading(&resolution, code.as_deref(), order.as_ref(), protective);
    let mut block = json!({
        "resolution": resolution,
        "code": code,
        "cause": cause,
        "resolved_at": rfc3339_micros(resolved_at_ns / 1_000),
        "reading": reading,
        "order": order.as_ref().map(|o| {
            order_value(
                o,
                &cause,
                ceiling,
                refusal.as_ref().map(|(head, _)| head.as_str()),
                refusal.as_ref().and_then(|(_, detail)| detail.as_deref()),
            )
        }),
        "order_blank_reason": order_blank,
    });
    // A lot command applied without an order: its raw `<from>-><to>` as decimals, `-` = no
    // line (a take-profit set where there was none, or retired — de ad3a37ca5). A lot's ticket
    // lines (`EXEC_LINES_SET`, owner ticket design 2026-10-19) state their sections in the cause
    // itself — the lines before and after, section by section — and move no single price.
    if resolution == "APPLIED"
        && code.as_deref() != Some("EXEC_LINES_SET")
        && let Some((from, to)) = cause.split_once("->")
    {
        let side = |text: &str| -> Option<Option<i64>> {
            let text = text.trim();
            if text == "-" {
                Some(None)
            } else {
                text.parse::<i64>().ok().map(Some)
            }
        };
        match (price_scale, side(from), side(to)) {
            (Some(scale), Some(from), Some(to)) => {
                let scale = i64::from(scale);
                block["moved"] = json!({
                    "from": from.map(|raw| read::decimal(raw, scale)),
                    "to": to.map(|raw| read::decimal(raw, scale)),
                });
            }
            _ => {
                block["moved"] = Value::Null;
                block["moved_blank_reason"] = blank::unjudgeable(
                    "옮긴 가격을 읽지 못함 — 원인 칸의 원 가격만 있음",
                    "명령 계좌의 시장 가격 자릿수",
                    "자릿수 또는 가격 없음",
                );
            }
        }
    }
    // A person's add raises the lot's 1R: "위험 예산 X → Y" from its PM intent's numbers.
    if resolution == "ISSUED" && cause.starts_with("pm:") {
        match risk_budget(conn, &cause, position_id.as_deref(), resolved_at_ns) {
            Ok(Some(budget)) => block["risk_budget"] = budget,
            Ok(None) => {}
            Err(error) => {
                block["risk_budget"] = Value::Null;
                block["risk_budget_blank_reason"] = blank::error(
                    "추가 매수의 위험 예산 기록을 읽지 못함",
                    "runtime.sqlite execution_intents request_json",
                    &error.to_string(),
                    None,
                );
            }
        }
    }
    // A SELL the venue did not send for a BUY it must not cancel (safety audit #6 LOW-2): the
    // account's BUYs on the pair now, as the runtime holds them — the one the owner cancels.
    if let (Some(o), Some((_, Some(detail)))) = (&order, &refusal)
        && detail == crate::execution::toss_venue::OPPOSITE_BUY_KEPT
    {
        put_kept_buys(conn, o, &mut block);
    }
    if block["code"].is_null() {
        block["code_blank_reason"] = blank::not_applicable(
            "코드 없는 해소 — 보호 위임의 체결 · 대사 · 만료(코드는 나감 · 거부에만)",
        );
    }
    if block["order_blank_reason"].is_null()
        && let Some(fields) = block.as_object_mut()
    {
        fields.remove("order_blank_reason");
    }
    Ok(Found::Resolved(block))
}

/// The 1R move of a person's add `intent_id` on lot `position_id` (module doc): its
/// `ENTRY_PM_INTENT` item's numbers in the plan the runner handed over, the requested `to`
/// replaced by that add's `RISK_BUDGET_SETTLED` record on the lot (matched by its `intent_id`;
/// `resolved_at_ns` bounds it to after the add resolved); `None` without the item or its two
/// numbers.
fn risk_budget(
    conn: &Connection,
    intent_id: &str,
    position_id: Option<&str>,
    resolved_at_ns: i64,
) -> rusqlite::Result<Option<Value>> {
    let item: Option<String> = conn
        .query_row(
            "SELECT json_extract(request_json, '$.plan.decision.entry_pm_intent') \
             FROM execution_intents WHERE intent_id = ?1",
            params![intent_id],
            |r| r.get(0),
        )
        .optional()?
        .flatten();
    let Some(item) = item.and_then(|text| serde_json::from_str::<Value>(&text).ok()) else {
        return Ok(None);
    };
    let value = |label: &str| -> Option<(i64, i64)> {
        let n = item["numeric"]
            .as_array()?
            .iter()
            .find(|n| n["label"] == label)?;
        let raw = n["raw"]
            .as_i64()
            .or_else(|| n["raw"].as_str().and_then(|text| text.parse().ok()))?;
        Some((raw, n["scale"].as_i64()?))
    };
    let (Some((from, scale)), Some((requested, _))) =
        (value("risk_budget_from"), value("risk_budget_to"))
    else {
        return Ok(None);
    };
    // The add ended with shares unbought: management gave their risk back (de 8d380f734).
    let settled: Option<String> = match position_id {
        Some(position_id) => conn
            .query_row(
                "SELECT detail_json FROM manage_hold_record WHERE position_id = ?1 \
                 AND reason = 'RISK_BUDGET_SETTLED' AND cause = 'HUMAN_ADD' AND decided_at_ns >= ?2 \
                 AND json_extract(detail_json, '$.intent_id') = ?3 \
                 ORDER BY decided_at_ns DESC, ordinal DESC LIMIT 1",
                params![position_id, resolved_at_ns, intent_id],
                |r| r.get(0),
            )
            .optional()?,
        None => None,
    };
    let settled_to = settled
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|detail| {
            let text = detail["text"].as_str()?.to_string();
            text.split_once("->")?.1.trim().parse::<i64>().ok()
        });
    Ok(Some(json!({
        "from": read::decimal(from, scale),
        "to": read::decimal(settled_to.unwrap_or(requested), scale),
        "requested": read::decimal(requested, scale),
        "settled": settled_to.is_some(),
    })))
}

/// The `WAITING` reading of a handed-off command the runner holds back (module doc): its brake
/// (`cause`), the code it resolves under if its time runs out still waiting (`code`), since when
/// and when the brake last changed. `None` without a row, or in a file before the table.
fn waiting(conn: &Connection, command_id: &str) -> rusqlite::Result<Option<Value>> {
    let table: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'human_handoff_waits')",
        [],
        |r| r.get(0),
    )?;
    if !table {
        return Ok(None);
    }
    let row: Option<(String, String, i64, i64)> = conn
        .query_row(
            "SELECT code, cause, since_ns, updated_at_ns FROM human_handoff_waits WHERE command_id = ?1",
            params![command_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((code, cause, since_ns, updated_at_ns)) = row else {
        return Ok(None);
    };
    let mut block = {
        json!({
            "resolution": null,
            "resolution_blank_reason": blank::not_ready(
                "아직 해소 전 — 러너가 이 주문을 붙잡고 브레이크가 풀리기를 기다림",
                None,
                None,
                "",
            ),
            "code": code,
            "cause": cause,
            "resolved_at": null,
            "resolved_at_blank_reason": blank::not_applicable("해소 전"),
            "reading": "WAITING",
            "since": rfc3339_micros(since_ns / 1_000),
            "updated_at": rfc3339_micros(updated_at_ns / 1_000),
            "order": null,
            "order_blank_reason": blank::not_applicable("기다리는 중 — 아직 주문이 나가지 않음"),
        })
    };
    // A person's protective command whose sell was refused (de e100ea4c4): `cause` names that sell
    // — `"<detail>: <intent id>"`, the intent all after the first `": "`. A brake's cause names no
    // order the runtime holds, and stays as it is.
    if let Some((detail, intent_id)) = cause.split_once(": ") {
        let record: Option<String> = conn
            .query_row(
                "SELECT record_json FROM execution_intents WHERE intent_id = ?1",
                params![intent_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(text) = record {
            match serde_json::from_str::<OrderRecord>(&text) {
                Ok(order) => {
                    let refusal = refusal_of(conn, intent_id)?;
                    block["order"] = order_value(
                        &order,
                        intent_id,
                        false,
                        refusal.as_ref().map(|(head, _)| head.as_str()),
                        refusal.as_ref().and_then(|(_, detail)| detail.as_deref()),
                    );
                    block["order_blank_reason"] = Value::Null;
                    if detail == crate::execution::toss_venue::OPPOSITE_BUY_KEPT {
                        put_kept_buys(conn, &order, &mut block);
                    }
                }
                Err(error) => {
                    block["order_blank_reason"] = blank::error(
                        "거부된 매도의 주문 기록을 읽지 못함",
                        "runtime.sqlite execution_intents.record_json",
                        &error.to_string(),
                        None,
                    );
                }
            }
        }
    }
    Ok(Some(block))
}

/// `kept_buys` of a SELL the venue did not send for a BUY it must not cancel (module doc): the
/// account's BUYs on the pair the runtime holds not ended now, or why they do not read.
fn put_kept_buys(conn: &Connection, order: &OrderRecord, block: &mut Value) {
    let intent = order.intent();
    match crate::service::durable::control::human_orders(
        conn,
        intent.account_id(),
        intent.instrument_id().as_str(),
    ) {
        Ok(rows) => {
            block["kept_buys"] = Value::Array(
                rows.iter()
                    .filter(|row| row.order.side == HumanSide::Buy)
                    .map(kept_buy)
                    .collect(),
            );
        }
        Err(error) => {
            block["kept_buys"] = Value::Null;
            block["kept_buys_blank_reason"] = blank::error(
                "같은 종목에 걸린 매수를 읽지 못함",
                "runtime.sqlite execution_intents",
                &error.to_string(),
                None,
            );
        }
    }
}

/// The last preflight denial or broker refusal recorded for `intent_id`, read as the runner reads
/// it (`composition::manage::refusal_code`, de 1be10cb80): a deny's `reason`, a broker refusal of
/// its own, a venue's own code under its class (`PERMANENT_REJECT: APBK0919`) — never the raw
/// record, so the desk words it from the registry — with the venue's detail code under it when
/// the desk words one (`composition::manage::refusal_detail`, the runtime's rule).
fn refusal_of(
    conn: &Connection,
    intent_id: &str,
) -> rusqlite::Result<Option<(String, Option<String>)>> {
    let mut statement = conn.prepare(
        "SELECT event_json FROM execution_events WHERE intent_id = ?1 ORDER BY causal_seq",
    )?;
    let texts = statement.query_map(params![intent_id], |r| r.get::<_, String>(0))?;
    let mut last = None;
    for text in texts {
        if let Ok(update) = serde_json::from_str::<ExecutionUpdate>(&text?)
            && let OrderEvent::PreflightDenied { reason, .. } | OrderEvent::Rejected { reason, .. } =
                update.event
        {
            last = Some((
                crate::composition::manage::refusal_code(&reason),
                refusal_detail(&reason),
            ));
        }
    }
    Ok(last)
}

/// One BUY of the pair a refused SELL names (`OPPOSITE_BUY_KEPT`): as an `ORDER` command evaluates it.
fn kept_buy(row: &crate::service::durable::control::HumanOrderRow) -> Value {
    let order = &row.order;
    let mut value = json!({
        "intent_id": order.intent_id,
        "human": order.human,
        "limit_price": order.limit_price.map(fixed),
        "qty": fixed(order.quantity),
        "filled": fixed(order.filled),
        "working": order.working,
        "cancelling": row.cancelling,
    });
    blank::reason_nulls(&mut value, |_| {
        blank::not_applicable("시장가 주문 — 지정가 없음")
    });
    value
}

/// The order a resolution names (`cause` = its intent id).
fn order_value(
    order: &OrderRecord,
    intent_id: &str,
    ceiling: bool,
    refusal: Option<&str>,
    detail: Option<&str>,
) -> Value {
    let intent = order.intent();
    let limit = intent.limit_price();
    let mut value = json!({
        "intent_id": intent_id,
        "side": intent.side().code(),
        "kind": intent.kind().code(),
        "limit_price": limit.map(fixed),
        // A market buy goes out as a LIMIT at its ceiling (§9-3 H2 ②): this is that ceiling.
        "ceiling": ceiling && limit.is_some() && intent.side().code() == "BUY",
        "qty": fixed(order.submitted_qty()),
        "filled": fixed(order.cumulative_filled()),
        "remaining": fixed(order.remaining()),
        "state": order.state().code(),
        "refusal": refusal,
        "refusal_detail": detail,
    });
    blank::reason_nulls(&mut value, |key| match key {
        "limit_price" => blank::not_applicable("시장가 주문 — 지정가 없음"),
        "refusal_detail" if refusal.is_some() => {
            blank::not_applicable("데스크가 읽는 세부 코드 없음 — 거부 분류만")
        }
        _ => blank::not_applicable("거부되지 않음 — 사전 검사 거부 · 증권사 거부 기록 없음"),
    });
    value
}

/// The receipt's statement of the resolution (module doc); `protective` = a `REDUCE` / `EXIT`.
fn reading(
    resolution: &str,
    code: Option<&str>,
    order: Option<&OrderRecord>,
    protective: bool,
) -> &'static str {
    let state = order.map(|o| o.state().code());
    match (resolution, code) {
        ("REFUSED", Some("MODIFY_CANCEL_REFUSED")) => "ORDER_STANDS",
        ("REFUSED", Some("MODIFY_REPLACE_REFUSED")) => "ORDER_GONE",
        // de 10-15: a cancel or a correction whose order had ended, was being cancelled or
        // corrected already, was unknown, or was being withdrawn by the system — nothing done.
        ("REFUSED", Some("HUMAN_ORDER_ENDED")) => "ORDER_ENDED",
        ("REFUSED", _) => "NOT_ISSUED",
        ("FILL", Some("MODIFY_FILLED_NO_REPLACE")) => "FILLED_NO_REPLACE",
        ("FILL", _) => "PROTECT_FILLED",
        ("RECONCILE", _) => "PROTECT_RECONCILED",
        ("EXPIRY", _) if protective => "PROTECT_EXPIRED",
        // Every other command's TTL (an entry, an add, a cancel or a correction not yet asked,
        // a stop raise): the runner never acted on it.
        ("EXPIRY", _) => "EXPIRED",
        // §9-3 U8: a person's STOP_RAISE applied to the lot, no order (cause = `<from>-><to>`).
        ("APPLIED", _) => "APPLIED",
        ("ISSUED", Some("MODIFY_REPLACED")) if state == Some("REJECTED") => "ORDER_GONE",
        ("ISSUED", Some("HUMAN_CANCEL_SENT")) => match state {
            Some("CANCELLED") => "CANCELLED",
            Some("FILLED") => "FILLED",
            Some("REJECTED") => "REJECTED",
            _ => "CANCEL_SENT",
        },
        (_, _) => match state {
            Some("FILLED") => "FILLED",
            Some("CANCELLED") => "CANCELLED",
            Some("REJECTED") => "REJECTED",
            Some(_) => "WORKING",
            None => "ISSUED",
        },
    }
}

#[cfg(test)]
mod tests {
    use stock_domain::instrument::InstrumentId;
    use stock_domain::numeric::{Price, Qty};
    use stock_execution::{
        IdempotencyKey, OrderIntent, OrderKind, PackagePin, ScenarioPin, TimeInForce, reduce_order,
    };

    use super::*;

    fn order(intent_id: &str) -> OrderRecord {
        let instrument = InstrumentId::new("KRX:005930").unwrap();
        let intent = OrderIntent::new(
            intent_id,
            IdempotencyKey::derive("KR-LIVE-1", &instrument, intent_id, 1).unwrap(),
            "KR-LIVE-1",
            instrument,
            serde_json::from_str("\"BUY\"").unwrap(),
            OrderKind::Limit,
            TimeInForce::Day,
            Qty::new(10, 0).unwrap(),
            Some(Price::new(72_000, 0).unwrap()),
            0,
            ScenarioPin::new("human-scenario", 1).unwrap(),
            PackagePin::new("HUMAN_MANUAL@1.0.0", "a".repeat(64)).unwrap(),
            "human-decision",
        )
        .unwrap();
        OrderRecord::new(intent).unwrap()
    }

    /// A runtime database with the tables the reader reads; `code` = a generation-26 table.
    fn runtime(dir: &Path, code: bool) -> Connection {
        std::fs::create_dir_all(dir).unwrap();
        let conn = Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        conn.execute_batch(&format!(
            "CREATE TABLE human_execution_handoffs (command_id TEXT PRIMARY KEY);
             CREATE TABLE human_handoff_resolutions (command_id TEXT PRIMARY KEY, account_id TEXT,
               position_id TEXT, resolution TEXT, cause TEXT, resolved_at_ns INTEGER{});
             CREATE TABLE execution_intents (intent_id TEXT PRIMARY KEY, record_json TEXT,
               request_json TEXT);
             CREATE TABLE manage_hold_record (position_id TEXT, decided_at_ns INTEGER, ordinal INTEGER,
               cause TEXT, reason TEXT, detail_json TEXT);
             CREATE TABLE execution_events (causal_seq INTEGER PRIMARY KEY AUTOINCREMENT,
               intent_id TEXT, event_json TEXT);
             PRAGMA user_version = {};",
            if code { ", code TEXT" } else { "" },
            stock_domain::sqlite::RUNTIME_SCHEMA_VERSION
        ))
        .unwrap();
        conn
    }

    fn resolve(
        conn: &Connection,
        command: &str,
        resolution: &str,
        cause: &str,
        code: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO human_execution_handoffs (command_id) VALUES (?1)",
            params![command],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO human_handoff_resolutions (command_id, account_id, position_id, \
             resolution, cause, resolved_at_ns, code) VALUES (?1, 'KR-LIVE-1', '#KR-LIVE-1', ?2, ?3, \
             1800000000000000000, ?4)",
            params![command, resolution, cause, code],
        )
        .unwrap();
    }

    fn intent_row(conn: &Connection, record: &OrderRecord, events: &[OrderEvent]) {
        let id = record.intent().intent_id().to_string();
        let mut record = record.clone();
        for (n, event) in events.iter().enumerate() {
            let update = ExecutionUpdate {
                event_id: format!("{id}-e{n}"),
                intent_id: id.clone(),
                expected_revision: record.revision(),
                event: event.clone(),
                occurred_at_ns: 1_800_000_000_000_000_000,
                preflight: None,
            };
            conn.execute(
                "INSERT INTO execution_events (intent_id, event_json) VALUES (?1, ?2)",
                params![id, serde_json::to_string(&update).unwrap()],
            )
            .unwrap();
            record = reduce_order(&record, event).unwrap().next;
        }
        conn.execute(
            "INSERT INTO execution_intents (intent_id, record_json) VALUES (?1, ?2)",
            params![id, serde_json::to_string(&record).unwrap()],
        )
        .unwrap();
    }

    fn temp(tag: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "command-handoff-{tag}-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ))
    }

    /// The cases the receipt states, each from its row: an order still working rests at its
    /// ceiling; a correction whose replacement was denied, or not issued, leaves no order; a
    /// refused cancel leaves the original; fills before the ack leave nothing to replace; any
    /// other refusal issued nothing; no handoff and an unresolved one are named blanks.
    #[test]
    fn each_resolution_reads_as_the_contract_says() {
        let dir = temp("cases");
        let conn = runtime(&dir, true);
        intent_row(&conn, &order("i-entry"), &[]);
        resolve(
            &conn,
            "desk-a",
            "ISSUED",
            "i-entry",
            Some("HUMAN_ORDER_ISSUED"),
        );
        intent_row(
            &conn,
            &order("i-replace"),
            // A deny as execd records it (`{"reason", "detail"}`): read as its code.
            &[OrderEvent::PreflightDenied {
                reason: r#"{"reason":"LIVE_OFF","detail":"KR-LIVE-1 was never turned ON"}"#
                    .to_string(),
            }],
        );
        resolve(
            &conn,
            "desk-b",
            "ISSUED",
            "i-replace",
            Some("MODIFY_REPLACED"),
        );
        resolve(
            &conn,
            "desk-c",
            "REFUSED",
            "KILL_ENGAGED",
            Some("MODIFY_REPLACE_REFUSED"),
        );
        resolve(
            &conn,
            "desk-d",
            "REFUSED",
            "i-entry",
            Some("MODIFY_CANCEL_REFUSED"),
        );
        resolve(
            &conn,
            "desk-e",
            "FILL",
            "f-9",
            Some("MODIFY_FILLED_NO_REPLACE"),
        );
        resolve(
            &conn,
            "desk-f",
            "REFUSED",
            "STALE",
            Some("HUMAN_QUOTE_UNUSABLE"),
        );
        resolve(
            &conn,
            "desk-h",
            "REFUSED",
            "FILLED",
            Some("HUMAN_ORDER_ENDED"),
        );
        resolve(&conn, "desk-x", "EXPIRY", "desk-x", None);
        resolve(
            &conn,
            "desk-t",
            "APPLIED",
            "1234500->1250000",
            Some("HUMAN_TP_MOVED"),
        );
        resolve(&conn, "desk-r", "APPLIED", "1234500->-", Some("TP_RETIRED"));
        // A person's add (de f29b8c378): the plan handed over with it states the lot's 1R before
        // and after on its PM intent item.
        intent_row(&conn, &order("pm:KR-LIVE-1:L-1:HUMAN_ADD:1"), &[]);
        conn.execute(
            "UPDATE execution_intents SET request_json = ?2 WHERE intent_id = ?1",
            params![
                "pm:KR-LIVE-1:L-1:HUMAN_ADD:1",
                r#"{"plan":{"decision":{"entry_pm_intent":{"numeric":[{"label":"human_add_qty","raw":3,"scale":0},{"label":"risk_budget_from","raw":10000,"scale":0},{"label":"risk_budget_to","raw":18000,"scale":0}]}}}}"#
            ],
        )
        .unwrap();
        resolve(
            &conn,
            "desk-add",
            "ISSUED",
            "pm:KR-LIVE-1:L-1:HUMAN_ADD:1",
            Some("HUMAN_ORDER_ISSUED"),
        );
        conn.execute(
            "INSERT INTO human_execution_handoffs (command_id) VALUES ('desk-g')",
            [],
        )
        .unwrap();
        conn.execute_batch(
            "CREATE TABLE human_handoff_waits (command_id TEXT PRIMARY KEY, account_id TEXT, code TEXT, \
             cause TEXT, since_ns INTEGER, updated_at_ns INTEGER);
             INSERT INTO human_execution_handoffs (command_id) VALUES ('desk-w');
             INSERT INTO human_handoff_waits VALUES ('desk-w', 'KR-LIVE-1', 'HUMAN_ORDER_BLOCKED', \
             'CLOCK_BLOCKS_NEW_RISK', 1800000000000000000, 1800000000500000000);",
        )
        .unwrap();
        drop(conn);

        let reader = HandoffReader::open(&dir);
        let (a, _) = reader.handoff("desk-a", true, false, None);
        assert_eq!(a["reading"], "WORKING", "{a}");
        assert_eq!(a["order"]["limit_price"], "72000");
        assert_eq!(a["order"]["ceiling"], true);
        assert_eq!(a["order"]["remaining"], "10");
        let (b, _) = reader.handoff("desk-b", false, false, None);
        assert_eq!(b["reading"], "ORDER_GONE", "{b}");
        assert_eq!(b["order"]["state"], "REJECTED");
        assert_eq!(b["order"]["refusal"], "LIVE_OFF");
        let reading = |id: &str| reader.handoff(id, false, false, None).0["reading"].clone();
        assert_eq!(reading("desk-c"), "ORDER_GONE");
        assert_eq!(reading("desk-d"), "ORDER_STANDS");
        assert_eq!(reading("desk-e"), "FILLED_NO_REPLACE");
        assert_eq!(reading("desk-f"), "NOT_ISSUED");
        assert_eq!(reading("desk-h"), "ORDER_ENDED");
        // A person's command past its TTL is EXPIRED; a REDUCE / EXIT's is the protection's.
        assert_eq!(reading("desk-x"), "EXPIRED");
        // U9: a take-profit moved — its raw prices read at the account's market scale (US 4).
        let (moved, _) = reader.handoff("desk-t", false, false, Some(4));
        assert_eq!(moved["reading"], "APPLIED", "{moved}");
        assert_eq!(
            moved["moved"],
            json!({"from": "123.4500", "to": "125.0000"})
        );
        let (added, _) = reader.handoff("desk-add", false, false, Some(0));
        assert_eq!(
            added["risk_budget"],
            json!({"from": "10000", "to": "18000", "requested": "18000", "settled": false}),
            "{added}"
        );
        // de 8d380f734: its order ended with shares unbought — the 1R settles lower; a later add's
        // settle on the same lot is not this add's (de 8ae0e5da4: matched by intent_id).
        Connection::open(dir.join(read::RUNTIME_DB))
            .unwrap()
            .execute(
                "INSERT INTO manage_hold_record VALUES ('#KR-LIVE-1', 1800000000000000001, 0, \
                 'HUMAN_ADD', 'RISK_BUDGET_SETTLED', \
                 '{\"intent_id\":\"pm:KR-LIVE-1:L-1:HUMAN_ADD:1\",\"text\":\"18000->13200\"}'), \
                 ('#KR-LIVE-1', 1800000000000000009, 0, 'HUMAN_ADD', 'RISK_BUDGET_SETTLED', \
                 '{\"intent_id\":\"pm:KR-LIVE-1:L-1:HUMAN_ADD:2\",\"text\":\"30000->25000\"}')",
                [],
            )
            .unwrap();
        let (settled, _) = HandoffReader::open(&dir).handoff("desk-add", false, false, Some(0));
        assert_eq!(
            settled["risk_budget"],
            json!({"from": "10000", "to": "13200", "requested": "18000", "settled": true}),
            "{settled}"
        );
        // An issued entry (not a pm intent) carries none.
        assert!(
            reader
                .handoff("desk-a", true, false, None)
                .0
                .get("risk_budget")
                .is_none()
        );
        // Retired: the line it had, none after.
        let (retired, _) = reader.handoff("desk-r", false, false, Some(4));
        assert_eq!(
            retired["moved"],
            json!({"from": "123.4500", "to": null}),
            "{retired}"
        );
        let (unscaled, _) = reader.handoff("desk-t", false, false, None);
        assert!(
            unscaled["moved"].is_null() && unscaled["moved_blank_reason"].is_object(),
            "{unscaled}"
        );
        assert_eq!(
            reader.handoff("desk-x", false, true, None).0["reading"],
            "PROTECT_EXPIRED"
        );
        let (f, _) = reader.handoff("desk-f", false, false, None);
        assert!(
            f["order"].is_null() && f["order_blank_reason"].is_object(),
            "{f}"
        );
        let (pending, why) = reader.handoff("desk-g", false, false, None);
        assert!(pending.is_null() && why.is_object());
        let (wait, why) = reader.handoff("desk-w", false, false, None);
        assert_eq!(wait["reading"], "WAITING", "{wait}");
        assert_eq!(wait["cause"], "CLOCK_BLOCKS_NEW_RISK");
        assert_eq!(wait["code"], "HUMAN_ORDER_BLOCKED");
        assert!(wait["resolution"].is_null() && wait["since"].is_string() && why.is_null());
        let (none, why) = reader.handoff("desk-zz", false, false, None);
        assert!(none.is_null() && why.is_object());
        drop(reader);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A file before generation 26 has no `code` column: a protective handoff's resolution still
    /// reads, its code null with the reason.
    #[test]
    fn a_table_without_the_code_column_still_reads() {
        let dir = temp("gen25");
        let conn = runtime(&dir, false);
        conn.execute(
            "INSERT INTO human_execution_handoffs (command_id) VALUES ('desk-p')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO human_handoff_resolutions (command_id, account_id, position_id, \
             resolution, cause, resolved_at_ns) VALUES ('desk-p', 'KR-SHADOW-1', 'p-1', 'EXPIRY', \
             'desk-p', 1800000000000000000)",
            [],
        )
        .unwrap();
        drop(conn);
        let (block, _) = HandoffReader::open(&dir).handoff("desk-p", false, true, None);
        assert_eq!(block["reading"], "PROTECT_EXPIRED", "{block}");
        assert!(block["code"].is_null() && block["code_blank_reason"].is_object());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Safety audit #6 LOW-2: a SELL the venue kept back for a person's BUY reads its head as the
    /// runner does with the venue's detail code beside it, and the block names the pair's BUYs —
    /// here from a table without the columns the runtime's order read needs, so their reason. A
    /// deny states no detail.
    #[test]
    fn a_sell_kept_back_for_a_persons_buy_names_the_detail_and_the_buys() {
        let dir = temp("kept");
        let conn = runtime(&dir, true);
        intent_row(
            &conn,
            &order("i-sell"),
            &[OrderEvent::Rejected {
                reason: r#"{"venue":"TOSS","class":"OPPOSITE_ORDER_PENDING","refusal":"OPPOSITE_ORDER_PENDING","code":"OPPOSITE_BUY_KEPT","msg":"a person's SELL never cancels a BUY a person placed"}"#
                    .to_string(),
            }],
        );
        resolve(
            &conn,
            "desk-k",
            "ISSUED",
            "i-sell",
            Some("HUMAN_ORDER_ISSUED"),
        );
        let (block, _) = HandoffReader::open(&dir).handoff("desk-k", false, false, None);
        assert_eq!(block["reading"], "REJECTED", "{block}");
        assert_eq!(
            block["order"]["refusal"], "OPPOSITE_ORDER_PENDING",
            "{block}"
        );
        assert_eq!(
            block["order"]["refusal_detail"], "OPPOSITE_BUY_KEPT",
            "{block}"
        );
        assert!(block["kept_buys"].is_null(), "{block}");
        assert!(block["kept_buys_blank_reason"].is_object(), "{block}");

        // de e100ea4c4: a person's EXIT waits on that refused sell — the cause names it, the
        // WAITING block carries it with its detail and the pair's BUYs (their reason here).
        conn.execute_batch(
            "CREATE TABLE human_handoff_waits (command_id TEXT PRIMARY KEY, account_id TEXT, code TEXT, \
             cause TEXT, since_ns INTEGER, updated_at_ns INTEGER);
             INSERT INTO human_execution_handoffs (command_id) VALUES ('desk-p');
             INSERT INTO human_handoff_waits VALUES ('desk-p', 'KR-LIVE-1', 'OPPOSITE_ORDER_PENDING', \
             'OPPOSITE_BUY_KEPT: i-sell', 1800000000000000000, 1800000000000000000);",
        )
        .unwrap();
        let (wait, _) = HandoffReader::open(&dir).handoff("desk-p", false, true, None);
        assert_eq!(wait["reading"], "WAITING", "{wait}");
        assert_eq!(wait["code"], "OPPOSITE_ORDER_PENDING");
        assert_eq!(wait["order"]["intent_id"], "i-sell", "{wait}");
        assert_eq!(
            wait["order"]["refusal_detail"], "OPPOSITE_BUY_KEPT",
            "{wait}"
        );
        assert!(wait["order_blank_reason"].is_null(), "{wait}");
        assert!(wait["kept_buys_blank_reason"].is_object(), "{wait}");

        assert_eq!(
            refusal_detail(r#"{"reason":"LIVE_OFF","detail":"KR-LIVE-1 was never turned ON"}"#),
            None
        );
        assert_eq!(
            refusal_detail(r#"{"refusal":"PERMANENT_REJECT","code":"APBK0919","msg":"x"}"#),
            None
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
