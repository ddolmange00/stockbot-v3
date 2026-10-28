//! The account's money in one block (`capital`, 정민님 2026-10-28 "전체 총 평가금액, 보유주식들
//! 평가금액 … 지금 들어가있는 금액이 총 얼마이고 추매위해 남겨둔 금액은 얼마고 여유 금액은 얼마인지"): of
//! `ui.runtime_account.v1` and `ui.runtime_portfolio.v1`, for the market's paper account. Each figure is
//! its owner's, read as it states it — nothing is estimated here:
//!
//! | field | source |
//! |---|---|
//! | `total_eval` | the broker's 총평가금액 (`broker_book.cash.total_eval` — KR `tot_evlu_amt`, US the broker's dollar pieces added) |
//! | `holdings_value` | `valuation.market_value` — the broker's 보유수량 at the desk's marks, the holdings table's |
//! | `invested` | `broker_book.pnl_total.purchase` — Σ 매입금액 of the broker's holding rows |
//! | `working_buys` | Σ `amount` and the count of the account's live `HARD_RESERVED` capital reservations (`runtime.sqlite`): the cash the runner holds for the buys it sent that still work — new entries and ladder legs |
//! | `addbuy_reserved` | the runner's plan reservation (`paper_account_status.json` `accounts[].plan_reserve.reserved`): what the open lots' planned main entries and ladder legs not yet sent hold |
//! | `addbuy_unfunded` | `plan_reserve.unfunded`: what the plans the cash could not hold would need |
//! | `free_cash` | `plan_reserve.available_for_new_entries`: the cash new entries may still use |
//!
//! Each figure is `{amount, as_of, source, blank_reason}`; an amount nobody states is `null` with its
//! reason (`code` + text) — never 0. The runner's figures stand while the runner that wrote them still
//! beats (`paper_account_status.json` is rewritten when they move: its `producer` must be the beating
//! runtime's pid and that heartbeat fresh); a tick that judged the ledger's cash because the broker's
//! was not usable leaves them blank with that cause.
//!
//! `check` and `basis` state how the figures relate: `free_cash + addbuy_reserved` = the cash the runner
//! judged (`plan_cash`, exact when nothing is unfunded) — the broker's 주문가능현금 less the buys sent after
//! that answer, which already nets every working buy; and the broker's cash in its total
//! (`total_eval − Σ 평가금액`) against `free_cash + addbuy_reserved + working_buys`, with the gap — it
//! does not close exactly: the runner's buy reservation carries a fee allowance the broker does not hold,
//! and the two answers are not of one instant.

use serde_json::{Value, json};

use super::paper::Exact;
use super::read::{self, Heartbeat};
use crate::surface_http::blank::{not_applicable, not_ready, reason_nulls, stale, unjudgeable};

/// The reservation states that still hold cash (`capital_reservations`, the account answer's
/// `reservations`).
const LIVE_STATES: [&str; 7] = [
    "REQUESTED",
    "PREPARED",
    "SUBMITTING",
    "BROKER_ACK",
    "PARTIAL",
    "UNKNOWN",
    "RECOVERY_LOCK",
];

/// The runner's plan reservation of one account as its status file states it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Plan {
    cash: Exact,
    reserved: Exact,
    unfunded: Exact,
    available: Exact,
    lots: usize,
    stated_at: Option<String>,
    /// `Some(code)` = the tick judged the ledger's cash: the broker's was not usable (`code`,
    /// e.g. `BROKER_CASH_EXPIRED` after the close). The ledger's cash is the broker's free cash
    /// restated each tick it is usable, so it is the last broker figure carried on.
    ledger: Option<String>,
}

/// The account's working buys: their summed amount and count.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Working {
    amount: Exact,
    count: usize,
}

/// The inputs of one [`block`].
pub(super) struct Inputs<'a> {
    /// The account's currency.
    pub currency: &'a str,
    /// The `broker_book` block (`broker_book::block_in`), or `Null` with `broker_why`.
    pub broker_book: &'a Value,
    /// Why there is no `broker_book`.
    pub broker_why: Option<&'a str>,
    /// The account's `valuation` (`display::Book::account`).
    pub valuation: &'a Value,
    /// The account's working buys, or why they were not read.
    pub working: Result<Working, Value>,
    /// The instant the reservations were read at (RFC 3339).
    pub read_at: Option<String>,
    /// The runner's plan reservation, or why it is blank ([`plan_read`]).
    pub plan: Result<Plan, Value>,
}

/// `text` as an exact decimal, `None` when it is no decimal text.
fn exact(value: &Value) -> Option<Exact> {
    value.as_str().and_then(Exact::parse)
}

/// The reason in `value` (a sentence or a reason object), else `fallback`.
fn reason_of(value: Option<&Value>, fallback: impl FnOnce() -> Value) -> Value {
    match value {
        Some(Value::String(text)) if !text.trim().is_empty() => {
            unjudgeable(text.clone(), "원천 응답", "값 없음")
        }
        Some(Value::Object(map)) if map.contains_key("code") => Value::Object(map.clone()),
        _ => fallback(),
    }
}

/// One figure: its amount, instant and source, or why it is blank.
fn item(
    amount: Result<Exact, Value>,
    as_of: Option<String>,
    source: &str,
    as_of_why: impl Fn() -> Value,
) -> Value {
    let mut out = match amount {
        Ok(amount) => json!({
            "amount": amount.text(), "as_of": as_of, "source": source, "blank_reason": null,
        }),
        Err(why) => json!({
            "amount": null, "as_of": null, "source": source, "blank_reason": why,
        }),
    };
    if out["blank_reason"].is_null() {
        reason_nulls(&mut out, |key| match key {
            "as_of" => as_of_why(),
            _ => not_applicable("값이 있음 — 사유 없음"),
        });
    }
    out
}

/// The account's working buys among `rows` — the account answer's `reservations` rows (or the
/// portfolio's own read of them, [`reservation_rows`]): every live `HARD_RESERVED` row of
/// `account_id`, its `amount` a decimal text. A row whose amount does not read leaves the sum
/// blank with the row named — never a partial sum.
pub(super) fn working_of<'r>(
    rows: impl IntoIterator<Item = &'r Value>,
    account_id: &str,
) -> Result<Working, Value> {
    let mut sum = Working {
        amount: Exact::default(),
        count: 0,
    };
    for row in rows {
        if row["account_id"].as_str() != Some(account_id)
            || row["reservation_class"].as_str() != Some("HARD_RESERVED")
            || !row["state"]
                .as_str()
                .is_some_and(|state| LIVE_STATES.contains(&state))
        {
            continue;
        }
        let id = row["reservation_id"].as_str().unwrap_or("?");
        let amount = exact(&row["amount"]).ok_or_else(|| {
            unjudgeable(
                format!("매수 예약 {id} 의 금액을 읽지 못함 — 걸린 매수 주문 합을 내지 않음"),
                "runtime.sqlite capital_reservations amount",
                "값 없음",
            )
        })?;
        sum.amount = sum.amount.add(amount).ok_or_else(|| {
            unjudgeable(
                "걸린 매수 주문 합이 범위를 넘음",
                "runtime.sqlite capital_reservations",
                "범위 밖",
            )
        })?;
        sum.count += 1;
    }
    Ok(sum)
}

/// `account_id`'s live reservations as the account answer's `reservations` rows carry them
/// (`reservation_id`, `account_id`, `amount` as a decimal, `reservation_class`, `state`), read from
/// `conn` (`runtime.sqlite`).
pub(super) fn reservation_rows(
    conn: &rusqlite::Connection,
    account_id: &str,
) -> rusqlite::Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT reservation_id, account_id, amount_raw, amount_scale, reservation_class, state \
         FROM capital_reservations WHERE account_id = ?1 ORDER BY created_at_ns, reservation_id",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok(json!({
            "reservation_id": r.get::<_, String>(0)?,
            "account_id": r.get::<_, String>(1)?,
            "amount": read::decimal(r.get(2)?, r.get(3)?),
            "reservation_class": r.get::<_, String>(4)?,
            "state": r.get::<_, String>(5)?,
        }))
    })?;
    rows.collect()
}

/// The runner's plan reservation of `account_id` (money `scale`) in the deployment's
/// `paper_account_status.json` under `state_dir`, judged against the deployment's runtime
/// heartbeat at `now_ns` (see the module doc), or why it is blank.
pub(super) fn plan_read(
    state_dir: &std::path::Path,
    account_id: &str,
    scale: u8,
    heartbeat: Option<&Heartbeat>,
    now_ns: i64,
) -> Result<Plan, Value> {
    use super::paper::{StatusFile, read_status_file};
    let path = state_dir.join(crate::shadow_config::PAPER_ACCOUNT_STATUS_FILE);
    let source = "paper_account_status.json accounts[].plan_reserve";
    let (producer, items) = match read_status_file(
        &path,
        crate::shadow_config::PAPER_ACCOUNT_STATUS_SCHEMA,
        "accounts",
    ) {
        StatusFile::Loaded {
            producer, items, ..
        } => (producer, items),
        StatusFile::Missing => {
            return Err(not_ready(
                "러너 모의 계좌 상태 파일 없음 — 러너가 기동하면 씀",
                None,
                None,
                "",
            ));
        }
        StatusFile::Unreadable(why) => {
            return Err(unjudgeable(
                format!("러너 모의 계좌 상태 파일 {why}"),
                source,
                "읽지 못함",
            ));
        }
    };
    let Some(entry) = items
        .iter()
        .find(|item| item["account_id"].as_str() == Some(account_id))
    else {
        return Err(unjudgeable(
            "러너 모의 계좌 상태 파일에 이 계좌 없음",
            source,
            "계좌 없음",
        ));
    };
    let Some(reserve) = entry.get("plan_reserve") else {
        return Err(unjudgeable(
            "러너가 계획 예약을 싣지 않음 — 이 칸을 싣기 전 러너 빌드",
            source,
            "칸 없음",
        ));
    };
    if reserve.is_null() {
        let code = entry["plan_reserve_blank"]["code"].as_str();
        return Err(match code {
            Some(crate::shadow_config::PLAN_RESERVE_NOT_PLANNED) => {
                not_applicable("러너가 이 계좌를 계획하지 않음(제외) — 예약 없음")
            }
            Some(crate::shadow_config::PLAN_RESERVE_NOT_READ) => {
                not_ready("러너가 기동 뒤 아직 이 계좌를 읽지 않음", None, None, "")
            }
            _ => unjudgeable("러너가 계획 예약을 비워 씀", source, "값 없음"),
        });
    }
    // The figures stand while the runner that wrote them beats (it rewrites them when they move).
    let pid = producer
        .as_deref()
        .and_then(|p| p.strip_prefix("stock-runtime:"))
        .and_then(|p| p.parse::<i64>().ok());
    match (pid, heartbeat) {
        (_, None) => {
            return Err(unjudgeable(
                "러너 heartbeat 없음 — 계획 예약을 쓴 러너가 지금 도는지 대조할 수 없음",
                "runtime.sqlite runtime_heartbeat",
                "행 없음",
            ));
        }
        (None, Some(_)) => {
            return Err(unjudgeable(
                format!(
                    "상태 파일의 기록자 {} 가 stock-runtime:<pid> 형식이 아님",
                    producer.as_deref().unwrap_or("없음")
                ),
                "paper_account_status.json producer",
                "형식 오류",
            ));
        }
        (Some(pid), Some(beat)) if pid != beat.pid => {
            return Err(stale(
                format!(
                    "이전 러너 기동(pid {pid})의 계획 예약 — 지금 러너(pid {})가 아직 다시 쓰지 않음",
                    beat.pid
                ),
                None,
            ));
        }
        (Some(_), Some(beat))
            if now_ns.saturating_sub(beat.sent_at_ns)
                > super::display::HEARTBEAT_STALE_AFTER_NS =>
        {
            return Err(stale(
                format!(
                    "러너 heartbeat 가 {}초 넘게 멈춤 — 마지막 계획 예약은 지금 값이 아님",
                    super::display::HEARTBEAT_STALE_AFTER_NS / 1_000_000_000
                ),
                super::at_ns(beat.sent_at_ns).as_deref(),
            ));
        }
        _ => {}
    }
    let ledger = (reserve["cash_basis"].as_str() != Some(crate::shadow_config::PLAN_CASH_BROKER))
        .then(|| {
            reserve["ledger_cash_code"]
                .as_str()
                .unwrap_or("사유 코드 없음")
                .to_string()
        });
    if reserve["scale"].as_u64() != Some(u64::from(scale)) {
        return Err(unjudgeable(
            format!(
                "계획 예약의 금액 자릿수({})가 계좌의 자릿수({scale})와 다름",
                reserve["scale"]
            ),
            source,
            "자릿수 불일치",
        ));
    }
    let figure = |key: &str| {
        exact(&reserve[key]).ok_or_else(|| {
            unjudgeable(
                format!("계획 예약의 {key} 를 숫자로 읽지 못함"),
                source,
                "값 없음",
            )
        })
    };
    Ok(Plan {
        cash: figure("cash")?,
        reserved: figure("reserved")?,
        unfunded: figure("unfunded")?,
        available: figure("available_for_new_entries")?,
        lots: reserve["lots"].as_array().map_or(0, Vec::len),
        stated_at: reserve["stated_at_ns"].as_i64().and_then(super::at_ns),
        ledger,
    })
}

/// The `capital` block of `inputs` (module doc).
pub(super) fn block(inputs: &Inputs<'_>) -> Value {
    let book = inputs.broker_book;
    let cash = &book["cash"];
    let no_book = || {
        unjudgeable(
            inputs
                .broker_why
                .unwrap_or("증권사 계좌 블록 없음")
                .to_string(),
            "paper_venue_status.json broker_cash",
            "값 없음",
        )
    };
    let no_cash = || {
        reason_of(book.get("cash_blank_reason"), || {
            if book.is_null() {
                no_book()
            } else {
                unjudgeable(
                    "증권사 현금 응답 없음",
                    "paper_venue_status.json broker_cash",
                    "값 없음",
                )
            }
        })
    };
    let total = exact(&cash["total_eval"]).ok_or_else(|| {
        if cash.is_object() {
            reason_of(cash.get("total_eval_blank_reason"), || {
                unjudgeable("증권사가 총평가금액을 적지 않음", "총평가금액", "값 없음")
            })
        } else {
            no_cash()
        }
    });
    let total_as_of = cash["total_eval_as_of"]
        .as_str()
        .or(cash["as_of"].as_str())
        .map(str::to_string);
    let mut total_eval = item(
        total.clone(),
        total_as_of,
        if cash["total_eval_basis"].is_string() {
            "BROKER_PIECES"
        } else {
            "BROKER_TOTAL_EVAL"
        },
        || unjudgeable("증권사 응답 시각 없음", "broker_cash.as_of", "값 없음"),
    );
    if let Some(provisional) = cash
        .get("total_eval_provisional_reason")
        .filter(|why| !why.is_null())
    {
        total_eval["provisional_reason"] = provisional.clone();
    }

    let valuation = inputs.valuation;
    let holdings_value = item(
        exact(&valuation["market_value"]).ok_or_else(|| {
            reason_of(
                valuation
                    .get("market_value_blank_reason")
                    .or(valuation.get("blank_reason")),
                || unjudgeable("보유 평가금액 없음", "valuation.market_value", "값 없음"),
            )
        }),
        valuation["marks_oldest_as_of"].as_str().map(str::to_string),
        "DESK_MARKS",
        || not_applicable("기준가로 평가한 보유 행이 없음 — 보유가 없거나 모든 행에 기준가가 없음"),
    );

    let pnl = &book["pnl_total"];
    let purchase = exact(&pnl["purchase"]).ok_or_else(|| {
        if pnl.is_object() {
            reason_of(pnl.get("purchase_blank_reason"), || {
                unjudgeable(
                    "증권사 보유 행의 매입금액 합 없음",
                    "pnl_total.purchase",
                    "값 없음",
                )
            })
        } else {
            reason_of(book.get("pnl_total_blank_reason"), no_cash)
        }
    });
    let invested = item(
        purchase,
        book["holdings_as_of"].as_str().map(str::to_string),
        "BROKER_PURCHASE",
        || unjudgeable("증권사 잔고 응답 시각 없음", "holdings_as_of", "값 없음"),
    );

    let read_at = inputs.read_at.clone();
    let mut working_buys = item(
        inputs.working.clone().map(|w| w.amount),
        read_at.clone(),
        "RUNNER_HARD_RESERVED",
        || unjudgeable("읽은 시각 없음", "runtime.sqlite", "값 없음"),
    );
    working_buys["count"] = inputs
        .working
        .as_ref()
        .map_or(Value::Null, |w| json!(w.count));
    if working_buys["count"].is_null() {
        working_buys["count_blank_reason"] = working_buys["blank_reason"].clone();
    }

    let plan = &inputs.plan;
    let plan_item = |pick: fn(&Plan) -> Exact| {
        item(
            plan.clone().map(|p| pick(&p)),
            plan.as_ref().ok().and_then(|p| p.stated_at.clone()),
            "RUNNER_PLAN_RESERVE",
            || {
                unjudgeable(
                    "러너가 계획 예약 시각을 적지 않음",
                    "stated_at_ns",
                    "값 없음",
                )
            },
        )
    };
    let addbuy_reserved = plan_item(|p| p.reserved);
    let addbuy_unfunded = plan_item(|p| p.unfunded);
    let free_cash = plan_item(|p| p.available);

    let (check, basis) = check(
        plan.as_ref().ok(),
        exact(&cash["orderable_cash"]),
        total.as_ref().ok().copied(),
        exact(&pnl["eval"]),
        inputs.working.as_ref().ok().copied(),
    );
    json!({
        "currency": inputs.currency,
        "total_eval": total_eval,
        "holdings_value": holdings_value,
        "invested": invested,
        "working_buys": working_buys,
        "addbuy_reserved": addbuy_reserved,
        "addbuy_unfunded": addbuy_unfunded,
        "free_cash": free_cash,
        "plan_lots": plan.as_ref().ok().map(|p| p.lots),
        "plan_lots_blank_reason": plan.as_ref().err(),
        // What the runner judged the plan against: the broker's free cash, or — its read not usable
        // (after the close: `BROKER_CASH_EXPIRED`) — the ledger's, the last broker figure carried on.
        "plan_cash_basis": plan.as_ref().ok().map(|p| if p.ledger.is_some() {
            crate::shadow_config::PLAN_CASH_LEDGER
        } else {
            crate::shadow_config::PLAN_CASH_BROKER
        }),
        "plan_cash_basis_blank_reason": plan.as_ref().err(),
        "plan_ledger_code": plan.as_ref().ok().and_then(|p| p.ledger.clone()),
        "plan_ledger_code_blank_reason": match plan {
            Ok(_) => not_applicable("증권사 현금 기준 — 장부로 판단한 사유 없음"),
            Err(why) => why.clone(),
        },
        "check": check,
        "basis": basis,
    })
}

/// How the figures relate (module doc): `{plan_cash, plan_parts, plan_closes, orderable_cash,
/// plan_cash_vs_orderable, broker_cash_in_total, runner_cash_parts, gap}` and the sentence that
/// says it — a relation whose piece is missing is blank with which.
fn check(
    plan: Option<&Plan>,
    orderable: Option<Exact>,
    total: Option<Exact>,
    holdings_eval: Option<Exact>,
    working: Option<Working>,
) -> (Value, String) {
    let parts = plan.and_then(|p| p.available.add(p.reserved));
    let closes = plan
        .zip(parts)
        .and_then(|(p, parts)| parts.sub(p.cash))
        .map(Exact::is_zero);
    let vs_orderable = plan.zip(orderable).and_then(|(p, o)| p.cash.sub(o));
    let in_total = total.zip(holdings_eval).and_then(|(t, e)| t.sub(e));
    let runner = parts
        .zip(working)
        .and_then(|(parts, w)| parts.add(w.amount));
    let gap = in_total.zip(runner).and_then(|(t, r)| t.sub(r));
    let text = |v: Option<Exact>| v.map(Exact::text);
    let mut out = json!({
        "plan_cash": plan.map(|p| p.cash.text()),
        "plan_parts": text(parts),
        "plan_closes": closes,
        "orderable_cash": text(orderable),
        "plan_cash_vs_orderable": text(vs_orderable),
        "broker_cash_in_total": text(in_total),
        "runner_cash_parts": text(runner),
        "gap": text(gap),
    });
    reason_nulls(&mut out, |key| {
        let missing = match key {
            "plan_cash" | "plan_parts" | "plan_closes" => "러너 계획 예약",
            "orderable_cash" => "증권사 주문가능현금",
            "plan_cash_vs_orderable" => "러너 계획 예약 또는 증권사 주문가능현금",
            "broker_cash_in_total" => "증권사 총평가금액 또는 보유 평가금액 합",
            "runner_cash_parts" => "러너 계획 예약 또는 걸린 매수 주문",
            _ => "대조할 값",
        };
        unjudgeable(
            format!("{missing} 없음 — 대조하지 않음"),
            missing,
            "값 없음",
        )
    });
    let unfunded = plan.is_some_and(|p| !p.unfunded.is_zero());
    let mut basis = String::from(
        "신규 진입 가능 + 추매 예약 = 러너가 판단한 현금(증권사 주문가능현금 − 그 응답 뒤 보낸 매수)",
    );
    if let Some(code) = plan.and_then(|p| p.ledger.as_deref()) {
        basis.push_str(&format!(
            " · 이번 판단은 증권사 현금을 쓸 수 없어({code}) 장부 현금 — 마지막 증권사 값에서 이어진 값"
        ));
    }
    if unfunded {
        basis.push_str(
            " · 추매 부족 = 현금이 담지 못한 계획 몫(현금을 잡지 않고, 그 다리는 걸지 않음)",
        );
    }
    basis.push_str(" · 증권사 주문가능현금은 걸린 매수 주문 금액을 이미 뺀 값");
    match gap {
        Some(gap) => basis.push_str(&format!(
            " · 총평가금액 − 증권사 보유 평가금액 합 = 신규 진입 가능 + 추매 예약 + 걸린 매수 주문 + 차이 {} (러너 매수 예약의 수수료 여유분 · 두 응답의 시각 차)",
            gap.text()
        )),
        None => basis.push_str(" · 총평가금액 대조는 값이 모자라 하지 않음"),
    }
    (out, basis)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(cash: &str, reserved: &str, unfunded: &str, available: &str) -> Plan {
        let e = |t: &str| Exact::parse(t).expect("decimal");
        Plan {
            cash: e(cash),
            reserved: e(reserved),
            unfunded: e(unfunded),
            available: e(available),
            lots: 2,
            stated_at: Some("2026-10-28T03:20:41Z".into()),
            ledger: None,
        }
    }

    /// The KR paper account of 2026-10-28 12:20 KST (`/api/v1/runtime/account?market=KR`): the
    /// broker's total 97,303,955 holds Σ 평가금액 79,616,540 and 17,687,415 of cash; the runner
    /// holds 17,676,584 for three working buys and judged 11,585 — the broker's 주문가능현금 — of
    /// which a ladder leg's 5,000 is reserved, 6,585 free. free + reserved = the cash judged
    /// exactly; against the total's cash the runner's parts are 754 more (its reservations' fee
    /// allowance).
    #[test]
    fn the_capital_block_states_each_figure_and_how_they_relate() {
        let book = json!({
            "cash": {"total_eval": "97303955", "total_eval_as_of": "2026-10-28T03:20:52Z",
                     "as_of": "2026-10-28T03:20:41Z", "orderable_cash": "11585", "deposit": "2076494"},
            "pnl_total": {"purchase": "80184620", "eval": "79616540", "pnl": "-568080"},
            "holdings_as_of": "2026-10-28T03:20:52Z",
        });
        let valuation =
            json!({"market_value": "79620000", "marks_oldest_as_of": "2026-10-28T03:20:00Z"});
        let rows = [
            json!({"reservation_id": "buy:253590", "account_id": "KR-PAPER-1", "amount": "7476045",
                   "reservation_class": "HARD_RESERVED", "state": "BROKER_ACK"}),
            json!({"reservation_id": "buy:008930", "account_id": "KR-PAPER-1", "amount": "627853",
                   "reservation_class": "HARD_RESERVED", "state": "BROKER_ACK"}),
            json!({"reservation_id": "buy:035760", "account_id": "KR-PAPER-1", "amount": "9572686",
                   "reservation_class": "HARD_RESERVED", "state": "PARTIAL"}),
            // Not the account's, not live, not a hard reservation: none counts.
            json!({"reservation_id": "buy:x", "account_id": "US-PAPER-1", "amount": "1",
                   "reservation_class": "HARD_RESERVED", "state": "BROKER_ACK"}),
            json!({"reservation_id": "buy:y", "account_id": "KR-PAPER-1", "amount": "1",
                   "reservation_class": "HARD_RESERVED", "state": "RELEASED"}),
        ];
        let working = working_of(&rows, "KR-PAPER-1");
        assert_eq!(
            working.as_ref().map(|w| (w.amount.text(), w.count)),
            Ok(("17676584".to_string(), 3))
        );
        let out = block(&Inputs {
            currency: "KRW",
            broker_book: &book,
            broker_why: None,
            valuation: &valuation,
            working,
            read_at: Some("2026-10-28T03:21:00Z".into()),
            plan: Ok(plan("11585", "5000", "0", "6585")),
        });
        let amount = |key: &str| out[key]["amount"].clone();
        assert_eq!(amount("total_eval"), "97303955");
        assert_eq!(amount("holdings_value"), "79620000");
        assert_eq!(amount("invested"), "80184620");
        assert_eq!(amount("working_buys"), "17676584");
        assert_eq!(out["working_buys"]["count"], 3);
        assert_eq!(amount("addbuy_reserved"), "5000");
        assert_eq!(amount("addbuy_unfunded"), "0");
        assert_eq!(amount("free_cash"), "6585");
        assert_eq!(out["free_cash"]["as_of"], "2026-10-28T03:20:41Z");
        assert_eq!(out["plan_cash_basis"], "BROKER_ORDERABLE");
        assert!(out["plan_ledger_code"].is_null());
        let check = &out["check"];
        assert_eq!(check["plan_parts"], "11585");
        assert_eq!(check["plan_closes"], true);
        assert_eq!(check["plan_cash_vs_orderable"], "0");
        assert_eq!(check["broker_cash_in_total"], "17687415");
        assert_eq!(check["runner_cash_parts"], "17688169");
        assert_eq!(check["gap"], "-754");
        let basis = out["basis"].as_str().expect("basis");
        assert!(
            basis.contains("신규 진입 가능 + 추매 예약 = 러너가 판단한 현금"),
            "{basis}"
        );
        assert!(basis.contains("차이 -754"), "{basis}");
        assert!(
            crate::surface_http::blank::reasonless_nulls(&out).is_empty(),
            "{:?}",
            crate::surface_http::blank::reasonless_nulls(&out)
        );
    }

    /// No figure is 0 for unknown: a runner that has not stated its plan, a broker that sent no
    /// cash and no valuation leave each figure blank with its reason, and the relations blank with
    /// what is missing.
    #[test]
    fn a_figure_nobody_states_is_blank_with_its_reason() {
        let out = block(&Inputs {
            currency: "USD",
            broker_book: &Value::Null,
            broker_why: Some("이 시장의 계좌를 정하지 못함"),
            valuation: &json!({"market_value": null, "market_value_blank_reason":
                {"code": "NOT_READY", "text": "증권사 보유 없음"}}),
            working: Err(unjudgeable(
                "runtime.sqlite 를 읽지 못함",
                "runtime.sqlite",
                "값 없음",
            )),
            read_at: None,
            plan: Err(not_ready(
                "러너가 기동 뒤 아직 이 계좌를 읽지 않음",
                None,
                None,
                "",
            )),
        });
        for key in [
            "total_eval",
            "holdings_value",
            "invested",
            "working_buys",
            "addbuy_reserved",
            "addbuy_unfunded",
            "free_cash",
        ] {
            assert!(out[key]["amount"].is_null(), "{key}: {out}");
            let why = &out[key]["blank_reason"];
            assert!(
                why["code"].is_string() && why["text"].is_string(),
                "{key}: {why}"
            );
        }
        assert_eq!(
            out["holdings_value"]["blank_reason"]["text"],
            "증권사 보유 없음"
        );
        assert_eq!(
            out["free_cash"]["blank_reason"]["text"],
            "러너가 기동 뒤 아직 이 계좌를 읽지 않음"
        );
        assert!(out["working_buys"]["count"].is_null());
        assert!(out["check"]["gap"].is_null());
        assert!(
            crate::surface_http::blank::reasonless_nulls(&out).is_empty(),
            "{:?}",
            crate::surface_http::blank::reasonless_nulls(&out)
        );
    }

    /// A planned account's figures stand only while the runner that wrote them beats, and only on
    /// the broker's cash: an earlier runner's file, a stopped heartbeat and a tick on the ledger's
    /// cash are each blank with that cause; an account not planned says so.
    #[test]
    fn the_runners_plan_stands_only_while_its_writer_beats_on_the_brokers_cash() {
        let dir = std::env::temp_dir().join(format!("capital-plan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let write = |reserve: Value, blank: Value| {
            std::fs::write(
                dir.join(crate::shadow_config::PAPER_ACCOUNT_STATUS_FILE),
                serde_json::to_vec(&json!({
                    "schema": crate::shadow_config::PAPER_ACCOUNT_STATUS_SCHEMA,
                    "produced_at_ns": 1, "producer": "stock-runtime:42",
                    "accounts": [{"account_id": "KR-PAPER-1", "state": "OPEN",
                                  "plan_reserve": reserve, "plan_reserve_blank": blank}],
                }))
                .expect("json"),
            )
            .expect("written");
        };
        let beat = |pid: i64, sent_at_ns: i64| Heartbeat {
            writer: "runtime".into(),
            pid,
            sequence: 1,
            execution_mode: "PAPER".into(),
            sent_at_ns,
            phase: "RUNNING".into(),
        };
        let now = 1_000_000_000_000;
        let reserve = json!({"scale": 0, "cash": "11585", "reserved": "5000", "unfunded": "0",
            "available_for_new_entries": "6585", "lots": [{}, {}], "cash_basis": "BROKER_ORDERABLE",
            "ledger_cash_code": null, "stated_at_ns": now - 1});
        write(reserve.clone(), Value::Null);
        let read = |hb: Option<&Heartbeat>| plan_read(&dir, "KR-PAPER-1", 0, hb, now);
        assert_eq!(
            read(Some(&beat(42, now))),
            Ok(Plan {
                stated_at: super::super::at_ns(now - 1),
                ..plan("11585", "5000", "0", "6585")
            })
        );
        assert_eq!(read(Some(&beat(7, now))).unwrap_err()["code"], "STALE");
        let stopped = now - super::super::display::HEARTBEAT_STALE_AFTER_NS - 1;
        assert_eq!(read(Some(&beat(42, stopped))).unwrap_err()["code"], "STALE");
        assert_eq!(read(None).unwrap_err()["code"], "UNJUDGEABLE");
        assert_eq!(
            plan_read(&dir, "KR-PAPER-1", 2, Some(&beat(42, now)), now).unwrap_err()["code"],
            "UNJUDGEABLE"
        );
        let mut ledger = reserve.clone();
        ledger["cash_basis"] = json!("LEDGER");
        ledger["ledger_cash_code"] = json!("BROKER_READ_STALE");
        write(ledger, Value::Null);
        // After the close the broker's read expires: the figures stand, judged on the ledger's
        // cash (the last broker figure carried on), and say so.
        let carried = read(Some(&beat(42, now))).expect("the figures on the ledger's cash");
        assert_eq!(carried.ledger.as_deref(), Some("BROKER_READ_STALE"));
        assert_eq!(carried.available.text(), "6585");
        let out = block(&Inputs {
            currency: "KRW",
            broker_book: &Value::Null,
            broker_why: Some("x"),
            valuation: &Value::Null,
            working: Ok(Working {
                amount: Exact::default(),
                count: 0,
            }),
            read_at: None,
            plan: Ok(carried),
        });
        assert_eq!(out["free_cash"]["amount"], "6585");
        assert_eq!(out["plan_cash_basis"], "LEDGER");
        assert_eq!(out["plan_ledger_code"], "BROKER_READ_STALE");
        assert!(
            out["basis"]
                .as_str()
                .is_some_and(|b| b.contains("장부 현금")),
            "{out}"
        );
        write(
            Value::Null,
            json!({"code": crate::shadow_config::PLAN_RESERVE_NOT_PLANNED, "detail": "x"}),
        );
        assert_eq!(
            read(Some(&beat(42, now))).unwrap_err()["code"],
            "NOT_APPLICABLE"
        );
        assert_eq!(
            plan_read(&dir, "US-PAPER-1", 0, Some(&beat(42, now)), now).unwrap_err()["code"],
            "UNJUDGEABLE"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
