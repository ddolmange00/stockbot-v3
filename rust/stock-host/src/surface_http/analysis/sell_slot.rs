//! `ui.sell_slot.v1` — `GET /api/v1/runtime/sell-slots?market=[&symbol=]` (T2.5, lead decisions
//! 2026-10-18, `plan/impl/DESK-1018.md` §4.2 C2): per account and instrument the runtime holds a
//! lot or a working sell of, the one sell slot — the sell of ours that rests there (one at a time,
//! the durable layer's rule), the take-profit lines management watches with the band they rest in
//! (`composition::manage::tp_window`, the runtime's own function on the lot's own memory), the
//! stop lines with their near-stop price (`near_stop_price`), and why each take-profit rests or is
//! held off. Read on request from the runtime's `runtime.sqlite` (read-only, the §16 opener) and
//! the collector's live cache; `symbol` absent = every held instrument of the market (the desk's
//! near-stop alert), present = that one (the order ticket).
//!
//! | cell | source |
//! |---|---|
//! | `order` | the runtime's own reader of a pair's orders not ended (`service::durable::control::human_orders`, what an `ORDER_CANCEL` is judged on): the first working sell, else the first one cancelling or unresolved; `kind` by the cause management issued it under (`ManageMemory::exit_cause`) — `TAKE_PROFIT` (a person's line, `HUMAN_TP`), `TP2` (`PM_TP2_TAKE_PROFIT` — only a touch order an earlier binary left working: TP2 is sold at no more, see `auto_take_profit`), `PERSON` (a person's own priced sell), `SYSTEM_EXIT` (any other sell of the system: a stop, a protective or discretionary exit, a reduce — the strong-band take-profits included); `cause` the code it was issued under (`Cause::code`, e.g. `EXIT_BAND_REJECT_TAKE_PROFIT`), `who` its plan's actor |
//! | `state` | `NONE` (no sell of ours) · `TP_LIMIT` (a take-profit rests) · `HUMAN_LIMIT` (a person's limit rests — the system never moves it; a protective sell cancels it first) · `EXITING` (a system sell works) · `SWITCHING` (a cancel of the sell is in flight) — never a state the runtime does not hold |
//! | `take_profits[]` | each line a touch sells at (`judge::take_profit`): a person's line (`ManageMemory::human_tp`, `HUMAN_TP`, `n` 1) — the line, the shares a touch sells, the band (`basis` `ENTRY_ATR` · `TOUCH_FALLBACK`, `rest_from` = line − `TP_ARM`, `near_stop` = the nearer stop line + `NEAR_STOP_DISARM`, the `[U]` multipliers) and `status` `RESTING` · `WATCHING` with its `reason {code, args}`. A person's ticket's take-profit lines (owner ticket design 2026-10-19, lead decision 3) are one row each, `n` nearest first, `qty_on_touch` the line's shares: `RESTING` (its order works), `NEAR_STOP` (`DESK_TP_NEAR_STOP` — the bid near the highest stop line in force), else `WAITING` — the slot taken, no bid, a live account's band (`DESK_TP_UNDER_BAND` · `DESK_TP_IN_BAND`: on live a line rests only inside `TP_ARM`), or `PM_HUMAN_TP_WAITING` with `cause` `NOT_NEAREST` (one sell at a time: the nearest rests first) · `NEXT_CALL` (Shadow · paper: the runner places it at its next clock call whatever the bid; a gate that holds it records why on the lot). TP2 is no row: since FLOW-1018 §1-7 '구현 10-18 — 프로필' (정민님 2026-10-18) it is drawn and recorded only, one of the strong bands the band judgment watches, never a touch order |
//! | `auto_take_profit` | where the system's own take-profit comes from (FLOW-1018 §1-7 '프로필', exit table `x11` · `x12` · `x13`): the strong-band judgment on the profile's completed bars — a confirmed rejection at a profit sells the whole lot (`x11`, tried again until it goes: `x11r`), a swing lot's first unclear verdict half (`x12`), a day lot's surge a third once its break-even stands (`x13`) — each a `MARKET` sell of the system decided on a bar, never a line resting in the slot; a person's lot is sold by none of them |
//! | `stops[]` | `STRUCTURE` (the lot's stop, the shares the guard does not hold) and `TP1_HALF` (the guard's line and shares), each with its `near_stop` price, the bid's `distance_bp` to the line (`(bid − stop) × 10,000 ÷ bid`, truncated) and `near` (the bid at or under `near_stop`) — what the desk's near-stop alert and the 자동매매 holdings table read (정민님 10-19 변경 2). A person's ticket lot's stop lines in force are rows `LINE` with `n` (highest first; the lowest is the lot's stop, its shares less a guard's). Every row also states `floor` (its price — a line only rises), `state` (`STOP` · `BREAKEVEN` against the lot's break-even) and its P&L if it fills (`pnl_at_line` · `_nav_bp` · `_r_bp`: the shares its line covers — held and every buy still to come — on the `HELD_AND_LEGS` basis, `order_preview::lines`) |
//! | `lots[]` | per lot of the slot, its `lines` (`order_preview::lines::lot_lines`: line shares, break-even, legs with their states, stop lines, take-profit lines with these statuses, the invalidation line, `exit_all`) — `null` with its cause when the lot's basis does not price |
//! | `bid` | the collector's best bid with its instant, held to the deployment's quote tolerance as the runner's gates hold theirs — the band is compared with it here (`estimate: true`: the runner compares its own bid at its own clock call) |
//!
//! # A person's whole-lot sale: `REDUCE` 100 % against `EXIT` (lead T2.6 follow-up item 5)
//!
//! Management never reads the command's kind: it reads the quantity the runtime handed on
//! (`protect_cause`, the exit table's `x9f` / `x9p`) — at or over the lot's shares at that moment
//! it is the full protective sale (`HUMAN_PROTECT`), under them a partial one (`HUMAN_REDUCE`).
//! Both go as the person's `LIMIT` at their price, through the same one-sell slot (a resting
//! take-profit cancelled first), as a protective exit at preflight. Where they part:
//!
//! * **`EXIT`** — the runtime takes the lot's shares when it evaluates the command
//!   (`stock_runtime::human`): always the whole lot then, whatever filled since the person
//!   pressed; the desk sends no quantity.
//! * **`REDUCE` of 100 %** — the shares are fixed earlier: by the person, or at the door from
//!   the sellable shares (the lot less the sells of ours that hold shares — a resting
//!   take-profit's included, so a take-profit holding the whole lot leaves 0 and the door refuses
//!   `QTY_ZERO_AT_BASIS`). At evaluation: still the lot's whole quantity → the same full sale as
//!   `EXIT`; the lot grew meanwhile (an add filled) → only those shares (a partial sale); it
//!   shrank (a take-profit or guard sale filled) → the runtime refuses it (a reduce is bounded by
//!   the current lot) and the person sends it again.
//!
//! So "sell everything" is `EXIT`; `REDUCE` is for a stated part. The model's `sell_all` sentence
//! says so for the desk.
//!
//! # What a person's priced sell does to the slot (lead T2.6 follow-up item 6)
//!
//! `slots[].person_sell` `{effect, code, text}` states it for the slot's state — what the gate
//! table and the runtime do with the person's protective command (`strategies/judge/gate.toml`
//! `g17p` / `g17d`, the effector's bind, `service::durable::control`), never a rule of its own:
//!
//! | `state` | `effect` | what happens |
//! |---|---|---|
//! | `NONE` | `RESTS` | it goes at once and rests as the person's `LIMIT` at their price — the system never moves it; a later stop breach cancels it first |
//! | `TP_LIMIT` | `CANCELS_FIRST` | the resting take-profit (a person's line, or an earlier binary's TP2 touch order) is asked to cancel first (`PROTECT_CANCEL_FIRST`) and the sell holds `EXIT_WORKING` until the venue answers, then rests as the person's `LIMIT` (`PROTECTION_OVERDUE` escalates a lost answer) |
//! | `HUMAN_LIMIT` | `REFUSED_OR_CANCELS_FIRST` | the same lot: refused by the runtime while that lot's first protective handoff is unresolved (correct or cancel the resting sell instead); another lot of the pair: the resting person's sell is cancelled first, as a take-profit |
//! | `EXITING` | `BINDS_OR_WAITS` | a lot already leaving on a whole-lot exit: the command binds to that sell and is answered by it (no second order); a system reduce working: the sell holds `EXIT_WORKING` until it ends |
//! | `SWITCHING` | `WAITS` | a cancel is in flight: the sell holds `EXIT_WORKING` until the venue answers it, then goes |
//!
//! The reasons are registered (`desk` owner): `DESK_TP_RESTS` (its order works), `DESK_TP_SLOT_TAKEN`
//! (another sell of ours holds the slot), `DESK_TP_BID_UNKNOWN`, `DESK_TP_NEAR_STOP`,
//! `DESK_TP_UNDER_BAND`, `DESK_TP_IN_BAND` (the runner places it at its next clock call; a gate
//! that holds it records why on the lot). Their `args` carry the band's `basis` — what the desk
//! shows the band stands on.

use std::collections::BTreeMap;
use std::path::Path;

use rusqlite::{Connection, ToSql};
use serde_json::{Value, json};
use stock_data::calendar::MarketCalendar;
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_runtime::human::{HumanOrderType, HumanSide};

use super::order_preview::lines::{self, LotIn, TpStatus};
use super::order_preview::sizing::FeeOf;
use super::order_preview::{collector_quote, reservation};
use super::{Instrument, last};
use crate::composition::manage::{
    BandBasis, Cause, ManageMemory, NEAR_STOP_DISARM_ATR_PPM, TP_ARM_ATR_PPM, TpWindow,
    highest_stop_line, line_qty, near_stop_price, nearer_stop, tp_window,
};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;
use crate::service::durable::control::HumanOrderRow;
use crate::surface_http::blank;
use crate::surface_http::runtime::read::{
    Defect, POSITION_COLUMNS, Position, fixed, position_rows,
};
use crate::surface_http::runtime::{Answer, Refused, RuntimeConfig, open_all, sql_refused};

/// `GET /api/v1/runtime/sell-slots`.
pub const SELL_SLOT: &str = "ui.sell_slot.v1";

/// The take-profit's order works.
pub const DESK_TP_RESTS: &str = "DESK_TP_RESTS";
/// Another sell of ours on the pair holds the one sell slot.
pub const DESK_TP_SLOT_TAKEN: &str = "DESK_TP_SLOT_TAKEN";
/// The bid the band is compared with does not read.
pub const DESK_TP_BID_UNKNOWN: &str = "DESK_TP_BID_UNKNOWN";
/// The bid is at or under the near-stop price: the take-profit is held off.
pub const DESK_TP_NEAR_STOP: &str = "DESK_TP_NEAR_STOP";
/// The bid is under the band: the line is watched, nothing rests.
pub const DESK_TP_UNDER_BAND: &str = "DESK_TP_UNDER_BAND";
/// The bid is inside the band: the runner places it at its next clock call.
pub const DESK_TP_IN_BAND: &str = "DESK_TP_IN_BAND";
/// A person's ticket's take-profit line waits its turn (module doc, `take_profits[]`).
pub const PM_HUMAN_TP_WAITING: &str = "PM_HUMAN_TP_WAITING";

/// A reason with its registered code and arguments.
fn reason(code: &str, args: Value) -> Value {
    json!({"code": code, "args": args})
}

/// The query: `market` (required), `symbol` (optional).
fn parse(pairs: &[(String, String)]) -> Result<(MarketId, Option<Instrument>), Refused> {
    let market = match last(pairs, "market") {
        Some("KR") => MarketId::Kr,
        Some("US") => MarketId::Us,
        _ => {
            return Err(Refused::Invalid(
                "INVALID_MARKET",
                "market 은 KR 또는 US".into(),
            ));
        }
    };
    let instrument = last(pairs, "symbol")
        .filter(|symbol| !symbol.trim().is_empty())
        .map(|symbol| super::instrument(Some(market.code()), Some(symbol)))
        .transpose()?;
    Ok((market, instrument))
}

/// What kind of sell an order is (module doc, `order.kind`).
fn kind_of(row: &HumanOrderRow, memory: Option<&ManageMemory>) -> &'static str {
    let cause = memory.and_then(|memory| memory.exit_cause(&row.order.intent_id));
    match cause {
        Some(Cause::HumanTp) => "TAKE_PROFIT",
        Some(Cause::Tp2TakeProfit) => "TP2",
        _ if row.order.take_profit => "TAKE_PROFIT",
        _ if row.order.human => "PERSON",
        _ => "SYSTEM_EXIT",
    }
}

/// Where the order stands at the venue (`human_orders`' own reading).
const fn venue_state(row: &HumanOrderRow) -> &'static str {
    if row.cancelling {
        "CANCELLING"
    } else if row.order.working {
        "WORKING"
    } else {
        "UNRESOLVED"
    }
}

/// The order cell (module doc): `cause` the code management issued it under, when its lot's
/// memory names it.
fn order_cell(row: &HumanOrderRow, kind: &str, cause: Option<Cause>) -> Value {
    let order = &row.order;
    let mut cell = json!({
        "intent_id": order.intent_id,
        "position_id": order.position_id,
        "kind": kind,
        "cause": cause.map(Cause::code),
        "who": if order.human { "HUMAN" } else { "SYSTEM" },
        "side": "SELL",
        "order_type": match order.order_type {
            HumanOrderType::Limit => "LIMIT",
            HumanOrderType::Market => "MARKET",
        },
        "price": order.limit_price.map(fixed),
        "price_blank_reason": order.limit_price.is_none().then(|| blank::not_applicable(
            "시장가 매도 — 시스템의 보호 청산(손절)이거나 T2.6 전에 낸 사람 주문",
        )),
        "qty": fixed(order.quantity),
        "filled": fixed(order.filled),
        "venue_state": venue_state(row),
        "covers": match kind {
            "TAKE_PROFIT" => "TP_LINE",
            "TP2" => "TP2_LINE",
            "PERSON" => "HUMAN",
            _ => "EXIT",
        },
    });
    if cause.is_none() {
        cell["cause_blank_reason"] = blank::not_applicable(
            "러너 로트 기록에 이 매도의 관리 원인이 없음 — 로트 기록을 읽지 못했거나 관리 밖에서 낸 매도",
        );
    }
    cell
}

/// The slot's state from its order (module doc, `state`).
fn state_of(order: Option<(&HumanOrderRow, &str)>) -> &'static str {
    match order {
        None => "NONE",
        Some((row, _)) if row.cancelling => "SWITCHING",
        Some((_, "TAKE_PROFIT" | "TP2")) => "TP_LIMIT",
        Some((_, "PERSON")) => "HUMAN_LIMIT",
        Some(_) => "EXITING",
    }
}

/// What a person's priced sell does to a slot in `state` (module doc, "What a person's priced
/// sell does to the slot"): `{effect, code, text}`, `code` the hold it meets, when one.
fn person_sell(state: &str) -> Value {
    let (effect, code, text) = match state {
        "NONE" => (
            "RESTS",
            None,
            "매도 자리가 비어 있음 — 사람의 지정가 매도는 바로 그 가격에 걸리고, 시스템은 그 가격을 옮기지 않음(손절선에 닿으면 보호 매도가 먼저 취소)",
        ),
        "TP_LIMIT" => (
            "CANCELS_FIRST",
            Some("EXIT_WORKING"),
            "걸린 익절 주문(사람 익절선, 또는 예전 판이 남긴 두 번째 익절 주문)을 먼저 취소하고, 취소가 확인되면 사람의 지정가로 걸림 — 그동안 보류(취소 답이 늦으면 운영자에게 올림)",
        ),
        "HUMAN_LIMIT" => (
            "REFUSED_OR_CANCELS_FIRST",
            None,
            "사람의 매도가 이미 걸려 있음 — 같은 로트면 그 주문이 끝날 때까지 새 매도는 거부(걸린 주문을 정정 · 취소), 다른 로트면 걸린 사람 매도를 먼저 취소하고 걸림",
        ),
        "EXITING" => (
            "BINDS_OR_WAITS",
            Some("EXIT_WORKING"),
            "시스템의 매도가 진행 중 — 로트 전체가 나가는 중이면 사람의 명령은 그 매도에 묶여 답을 받고(새 주문 없음), 시스템의 줄이기면 그것이 끝날 때까지 보류",
        ),
        _ => (
            "WAITS",
            Some("EXIT_WORKING"),
            "걸린 매도의 취소가 진행 중 — 사람의 매도는 취소 답을 기다린 뒤 걸림",
        ),
    };
    let mut cell = json!({"effect": effect, "code": code, "text": text});
    blank::reason_nulls(&mut cell, |_| {
        blank::not_applicable("보류 없이 바로 판단됨 — 거치는 보류 코드 없음")
    });
    cell
}

/// The band cell of a take-profit (module doc).
fn band_cell(window: &TpWindow, atr: Option<Price>, stop_line: Option<Price>) -> Value {
    let mut cell = json!({
        "basis": window.basis.code(),
        "atr": (window.basis == BandBasis::EntryAtr).then(|| atr.map(fixed)).flatten(),
        "tp_arm_atr_ppm": TP_ARM_ATR_PPM,
        "near_stop_disarm_atr_ppm": NEAR_STOP_DISARM_ATR_PPM,
        "rest_from": fixed(window.rest_from),
        "near_stop": window.near_stop.map(fixed),
        "stop_line": stop_line.map(fixed),
    });
    let touch = window.basis == BandBasis::TouchFallback;
    blank::reason_nulls(&mut cell, |key| match key {
        "atr" | "near_stop" if touch => blank::not_applicable(
            "진입 때 일봉 ATR 없음 — 익절선에 닿을 때만 걸고 손절선 가까움 구간 없음(보호 매도의 취소 우선이 매도 자리를 비움)",
        ),
        "stop_line" | "near_stop" => blank::not_applicable("손절선 없음 — 손절선 가까움 구간 없음"),
        _ => blank::unjudgeable(
            format!("익절 구간의 {key} 를 정하지 못함"),
            "러너 로트 기록",
            "값 없음",
        ),
    });
    cell
}

/// One watched take-profit: its line, shares, band, status and reason (module doc).
struct Watched<'a> {
    kind: &'static str,
    position_id: &'a str,
    line: Price,
    qty: stock_domain::numeric::Qty,
    window: TpWindow,
    atr: Option<Price>,
    stop_line: Option<Price>,
}

/// The status and reason of `tp` (module doc): resting when its order works; else held off by
/// another sell of the pair, else compared with the bid.
fn status_of(
    tp: &Watched<'_>,
    resting: bool,
    other: Option<&str>,
    bid: &Result<(Price, i64), Value>,
) -> (&'static str, Value) {
    let basis = tp.window.basis.code();
    let rest_from = fixed(tp.window.rest_from);
    if resting {
        return (
            "RESTING",
            reason(
                DESK_TP_RESTS,
                json!({"basis": basis, "rest_from": rest_from}),
            ),
        );
    }
    if let Some(other) = other {
        return (
            "WATCHING",
            reason(DESK_TP_SLOT_TAKEN, json!({"intent_id": other})),
        );
    }
    let (bid, _) = match bid {
        Ok(found) => *found,
        Err(why) => {
            return (
                "WATCHING",
                reason(
                    DESK_TP_BID_UNKNOWN,
                    json!({"detail": why["text"].as_str().unwrap_or("매수 1호가 없음")}),
                ),
            );
        }
    };
    let args = |key: &str, value: Value| json!({"basis": basis, "bid": fixed(bid), key: value, "rest_from": rest_from});
    if tp.window.near(bid) {
        let near = tp.window.near_stop.map(fixed);
        return (
            "WATCHING",
            reason(DESK_TP_NEAR_STOP, args("near_stop", json!(near))),
        );
    }
    if tp.window.under(bid) {
        return (
            "WATCHING",
            reason(DESK_TP_UNDER_BAND, args("line", json!(fixed(tp.line)))),
        );
    }
    (
        "WATCHING",
        reason(DESK_TP_IN_BAND, args("line", json!(fixed(tp.line)))),
    )
}

/// A take-profit's row; `n` its line's number, nearest first.
fn take_profit_cell(tp: &Watched<'_>, n: usize, status: &str, why: Value) -> Value {
    json!({
        "kind": tp.kind,
        "position_id": tp.position_id,
        "n": n,
        "line": fixed(tp.line),
        "qty_on_touch": fixed(tp.qty),
        "band": band_cell(&tp.window, tp.atr, tp.stop_line),
        "status": status,
        "reason": why,
    })
}

/// A ticket's take-profit line's status (module doc, `take_profits[]`; lead decision 3): its
/// order works; a line behind the nearest waits its turn; the nearest is held by another sell of
/// ours, by no bid, by the bid near the stop line, on a live account by its band — else the runner
/// places it at its next clock call.
fn ticket_tp_status(
    tp: &Watched<'_>,
    nearest: Price,
    resting: bool,
    other: Option<&str>,
    bid: &Result<(Price, i64), Value>,
    banded: bool,
) -> (&'static str, Value) {
    let waiting = |cause: &str| {
        (
            "WAITING",
            reason(
                PM_HUMAN_TP_WAITING,
                json!({"line": fixed(tp.line), "nearest": fixed(nearest), "cause": cause}),
            ),
        )
    };
    if !resting && nearest != tp.line {
        return waiting("NOT_NEAREST");
    }
    let (status, why) = status_of(tp, resting, other, bid);
    match why["code"].as_str() {
        Some(DESK_TP_RESTS) => (status, why),
        Some(DESK_TP_NEAR_STOP) => ("NEAR_STOP", why),
        Some(DESK_TP_UNDER_BAND | DESK_TP_IN_BAND) if !banded => waiting("NEXT_CALL"),
        _ => ("WAITING", why),
    }
}

/// A lot's take-profit rows (module doc, `take_profits[]`): `(n, line, status)` — a ticket's lines
/// judged by [`ticket_tp_status`], the single line by [`status_of`].
fn tp_view<'a>(
    lot: &'a Position,
    memory: &ManageMemory,
    sells: &[(&HumanOrderRow, &'static str)],
    bid: &Result<(Price, i64), Value>,
    live: bool,
) -> Vec<(usize, Watched<'a>, (&'static str, Value))> {
    let state = &lot.state;
    let atr = memory.atr_at_entry();
    let resting = memory.take_profit_working();
    // Its own order: a sell of its lot issued under its cause.
    let mine = |row: &HumanOrderRow| {
        row.order.position_id == lot.position_id
            && memory.exit_cause(&row.order.intent_id) == Some(Cause::HumanTp)
    };
    let working = sells.iter().any(|(row, _)| row.order.working && mine(row));
    let other = sells
        .iter()
        .find(|(row, _)| !mine(row))
        .map(|(row, _)| row.order.intent_id.as_str());
    let ticket = memory.ticket().filter(|ticket| !ticket.tps.is_empty());
    let Some(ticket) = ticket else {
        return watched(lot, memory)
            .into_iter()
            .map(|tp| {
                let status = status_of(&tp, working, other, bid);
                (1, tp, status)
            })
            .collect();
    };
    // The near-stop line of the ticket's take-profits: the highest stop line in force, or a
    // guard's above it (the runtime's watch, `judge::take_profit`).
    let stop_line = nearer_stop(
        false,
        highest_stop_line(memory, state),
        state.tp1_guard().map(|guard| guard.line()),
    );
    let nearest = ticket.tps.first().map(|line| line.price);
    ticket
        .tps
        .iter()
        .enumerate()
        .map(|(index, line)| {
            // The shares a touch sells (the runtime's `tp_touch_qty`): the line's own, at most
            // what the lot holds.
            let held = state.qty();
            let qty = if line.qty.scale() == held.scale() && line.qty.raw() < held.raw() {
                line.qty
            } else {
                held
            };
            let tp = Watched {
                kind: "HUMAN_TP",
                position_id: &lot.position_id,
                line: line.price,
                qty,
                window: tp_window(line.price, stop_line, atr),
                atr,
                stop_line,
            };
            let rests = working
                && resting.is_some_and(|(_, limit)| limit.is_none_or(|limit| limit == line.price));
            let status =
                ticket_tp_status(&tp, nearest.unwrap_or(line.price), rests, other, bid, live);
            (index + 1, tp, status)
        })
        .collect()
}

/// A `lines.tp_lines[]` status of a take-profit row's (the desk's line words, f1 `TP_LINE_STATUSES`):
/// `WATCHING` near the stop is `NEAR_STOP`, otherwise `WAITING`.
fn line_status((status, why): &(&'static str, Value)) -> (&'static str, Value) {
    let status = match (*status, why["code"].as_str()) {
        ("WATCHING", Some(DESK_TP_NEAR_STOP)) => "NEAR_STOP",
        ("WATCHING", _) => "WAITING",
        (status, _) => status,
    };
    (status, why.clone())
}

/// The take-profits a touch sells on `lot` (module doc, `take_profits[]`) — the line
/// `judge::take_profit` watches: a person's line on the whole lot. TP2 is none (FLOW-1018 §1-7
/// '구현 10-18 — 프로필'): it is drawn and recorded, and the strong-band judgment sells at a band
/// (`auto_take_profit`), never a touch order at the line.
fn watched<'a>(lot: &'a Position, memory: &ManageMemory) -> Vec<Watched<'a>> {
    let state = &lot.state;
    let atr = memory.atr_at_entry();
    let guard = state.tp1_guard();
    let mut out = Vec::new();
    if let Some(line) = memory.human_tp() {
        let stop_line = nearer_stop(false, state.stop(), guard.map(|g| g.line()));
        out.push(Watched {
            kind: "HUMAN_TP",
            position_id: &lot.position_id,
            line,
            qty: state.qty(),
            window: tp_window(line, stop_line, atr),
            atr,
            stop_line,
        });
    }
    out
}

/// `auto_take_profit` (module doc): where the system's own take-profit comes from — the
/// strong-band judgment's exit rows (FLOW-1018 §1-7 '구현 10-18 — 프로필', `strategies/judge/
/// exit.toml` `x11` · `x12` · `x13`), each with the code its sell is issued under (`order.cause`),
/// what it sells and when. A statement of the tables, not a judgment of any lot.
fn auto_take_profit() -> Value {
    json!({
        "source": "STRONG_BAND_JUDGMENT",
        "rows": [
            {
                "row": "x11",
                "code": "EXIT_BAND_REJECT_TAKE_PROFIT",
                "sells": "WHOLE_LOT",
                "text": "강한 저항대에서 거절이 확인되고 그 봉이 평단 + 왕복 비용 이상에서 끝나면 로트 전체를 판다(단타 · 스윙 모두) — 나갈 때까지 체결마다 다시 시도(x11r)",
            },
            {
                "row": "x12",
                "code": "EXIT_BAND_UNCLEAR_HALF",
                "sells": "HALF",
                "text": "스윙 로트가 강한 저항대에서 처음 애매 판정을 받으면 절반을 판다 — TP1 guard 가 있으면 guard 가 지킨 몫, 로트당 한 번",
            },
            {
                "row": "x13",
                "code": "EXIT_DAY_SURGE_PART",
                "sells": "THIRD",
                "text": "단타 로트가 급등하면 급등 자체로 3분의 1을 판다 — 로트당 한 번",
            },
            {
                "row": "x14s",
                "code": "EXIT_TP1_PART",
                "sells": "THIRD",
                "text": "스윙 로트가 TP1 에 닿으면 다음 봉에 3분의 1을 판다 — 로트당 한 번, 팔린 뒤 나머지 손절은 평단 + 왕복 비용",
            },
            {
                "row": "x14d",
                "code": "EXIT_TP1_PART",
                "sells": "HALF",
                "text": "단타 로트가 TP1 에 닿으면 다음 봉에 절반을 판다 — 로트당 한 번, 팔린 뒤 나머지 손절은 평단 + 왕복 비용",
            },
        ],
        "order": "시스템의 시장가 매도 — 완료된 봉에서 판단해 그때 나감, 매도 자리에 미리 걸어 두는 익절선이 아님",
        "tp2": "TP2 선은 그려지고 기록되지만 닿아도 팔지 않음 — 로트 위의 강한 저항대(TP1 · TP2 선 포함) 전부가 이 판단의 대상",
        "person_lot": "사람이 연 로트는 시스템이 익절하지 않음 — 사람의 익절선(take_profits)만",
    })
}

/// `a` and `b` on one scale (the finer of the two), or `None` when one cannot be re-expressed.
fn same_scale(a: Price, b: Price) -> Option<(i128, i128)> {
    let scale = a.scale().max(b.scale());
    Some((
        i128::from(a.normalize_to(scale).ok()?.raw()),
        i128::from(b.normalize_to(scale).ok()?.raw()),
    ))
}

/// How far the bid stands above a stop line, in basis points of the bid — `(bid − stop) × 10,000
/// ÷ bid`, truncated toward zero (negative = the bid is under the line). `None` without a
/// positive bid.
fn distance_bp(bid: Price, stop: Price) -> Option<i64> {
    let (b, s) = same_scale(bid, stop)?;
    if b <= 0 {
        return None;
    }
    i64::try_from((b - s) * 10_000 / b).ok()
}

/// One stop row of a slot (module doc, `stops[]`): its kind, a ticket line's number, its price,
/// its shares, and the shares its line covers for its P&L (held and every buy still to come).
struct StopRow {
    kind: &'static str,
    n: Option<usize>,
    price: Price,
    qty: i64,
    covered: i64,
}

/// The stop rows of `lot` (module doc, `stops[]`): a ticket lot's lines in force (`LINE`, the
/// lowest less a guard's shares), else the lot's stop (`STRUCTURE`, the shares the guard does
/// not hold); then the guard's line (`TP1_HALF`).
fn stop_rows(lot: &Position, memory: Option<&ManageMemory>) -> Vec<StopRow> {
    let state = &lot.state;
    let guard = state.tp1_guard();
    let guarded = guard.map_or(0, |guard| guard.qty().raw());
    let mut out = Vec::new();
    match memory.filter(|memory| {
        memory
            .ticket()
            .is_some_and(|ticket| !ticket.stops.is_empty())
    }) {
        Some(memory) => {
            let lines = lines::stop_lines_of(memory, state);
            let last = lines.len().saturating_sub(1);
            for (index, line) in lines.iter().enumerate() {
                let qty = if index == last {
                    (line.qty - guarded).max(0)
                } else {
                    line.qty
                };
                out.push(StopRow {
                    kind: "LINE",
                    n: Some(index + 1),
                    price: line.price,
                    qty,
                    covered: qty,
                });
            }
        }
        None => {
            if let Some(stop) = state.stop() {
                out.push(StopRow {
                    kind: "STRUCTURE",
                    n: None,
                    price: stop,
                    qty: state.qty().raw() - guarded,
                    covered: (line_qty(state) - guarded).max(0),
                });
            }
        }
    }
    if let Some(guard) = guard {
        out.push(StopRow {
            kind: "TP1_HALF",
            n: None,
            price: guard.line(),
            qty: guarded,
            covered: guarded,
        });
    }
    out
}

/// The stop rows of `lot` (module doc, `stops[]`), each with the bid's distance to it
/// (`distance_bp`) and whether the bid is at or under its near-stop price (`near` — the comparison
/// the desk's near-stop alert and the holdings table read, 정민님 10-19 변경 2), its floor, its
/// state against the break-even and its P&L if it fills (`money`, the rows' money cells in order).
fn stops(
    lot: &Position,
    rows: &[StopRow],
    money: Vec<serde_json::Map<String, Value>>,
    atr: Option<Price>,
    bid: &Result<(Price, i64), Value>,
) -> Vec<Value> {
    let quote = bid.as_ref().ok().map(|(price, _)| *price);
    let bid_why = bid.as_ref().err().cloned();
    let mut out = Vec::new();
    let mut money = money.into_iter();
    for stop in rows {
        let (kind, price, qty) = (stop.kind, stop.price, stop.qty);
        let near_stop = near_stop_price(price, atr);
        let near = match (quote, near_stop) {
            (Some(quote), Some(line)) => same_scale(quote, line).map(|(q, l)| q <= l),
            _ => None,
        };
        let mut cell = json!({
            "kind": kind,
            "position_id": lot.position_id,
            "n": stop.n,
            "price": fixed(price),
            "qty": qty.to_string(),
            "floor": fixed(price),
            "near_stop": near_stop.map(fixed),
            "distance_bp": quote.and_then(|quote| distance_bp(quote, price)),
            "near": near,
        });
        if let (Value::Object(map), Some(cells)) = (&mut cell, money.next()) {
            map.extend(cells);
        }
        let no_atr = || {
            blank::not_applicable(
                "진입 때 일봉 ATR 없음 — 손절선 가까움 구간 없음(보호 매도의 취소 우선이 매도 자리를 비움)",
            )
        };
        let no_bid = || {
            bid_why.clone().unwrap_or_else(|| {
                blank::unjudgeable(
                    "매수 1호가가 0 이하 — 손절선까지 거리를 말하지 못함",
                    "live_view.v2.sqlite bid",
                    "값 아님",
                )
            })
        };
        blank::reason_nulls(&mut cell, |key| match key {
            "n" => blank::not_applicable("사람의 손절 줄이 아님 — 로트 손절 · TP1 절반의 선"),
            "near_stop" => no_atr(),
            "near" if near_stop.is_none() => no_atr(),
            _ => no_bid(),
        });
        out.push(cell);
    }
    out
}

/// The bid of `symbol` the band is compared with (module doc, `bid`), or why none.
fn bid_of(
    state_dir: &Path,
    market: MarketId,
    symbol: &str,
    max_age_ns: Option<i64>,
    now_ns: i64,
) -> Result<(Price, i64), Value> {
    let max_age_ns = max_age_ns.ok_or_else(|| {
        blank::unjudgeable(
            "배포 설정을 읽지 못해 호가 허용 시간이 정해지지 않음 — 매수 1호가를 쓰지 않음",
            "shadow_config.v1 quote_max_age_ns",
            "읽지 못함",
        )
    })?;
    let quote = collector_quote(state_dir, market, symbol).map_err(|why| {
        blank::error(
            "수집기 실시간 호가를 읽지 못함",
            "live_view.v2.sqlite",
            &why,
            None,
        )
    })?;
    reservation(quote.bid, now_ns, max_age_ns, "매수 1호가")
        .map_err(|(cause, why)| json!({"code": "UNJUDGEABLE", "cause": cause, "text": why}))
}

/// What a slot's money and leg cells read beside the runner's book (owner ticket design
/// 2026-10-19, `order_preview::lines`).
struct Money<'a> {
    market: MarketId,
    /// The account's fee of one fill; `None` = no schedule.
    fee: Option<FeeOf<'a>>,
    /// The account's 1R and NAV.
    unit: &'a lines::Unit,
    /// The market's calendar (a carried-over leg's re-arm).
    calendar: Option<&'a dyn MarketCalendar>,
    /// A live account: a ticket's take-profit rests only inside its band.
    live: bool,
    now_ns: i64,
}

/// One slot (module doc).
fn slot(
    conn: &Connection,
    (account, instrument, symbol): (&str, &str, Option<&str>),
    lots: &[&Position],
    bid: &Result<(Price, i64), Value>,
    money: &Money<'_>,
    defects: &mut Vec<Defect>,
) -> Value {
    let memories: BTreeMap<&str, Result<ManageMemory, String>> = lots
        .iter()
        .map(|lot| {
            (
                lot.position_id.as_str(),
                serde_json::from_value::<ManageMemory>(lot.sidecar.clone())
                    .map_err(|error| error.to_string()),
            )
        })
        .collect();
    let memory_of = |position_id: &str| memories.get(position_id).and_then(|m| m.as_ref().ok());
    let (sells, orders_why): (Vec<HumanOrderRow>, Option<String>) =
        match crate::service::durable::control::human_orders(conn, account, instrument) {
            Ok(rows) => (
                rows.into_iter()
                    .filter(|row| row.order.side == HumanSide::Sell)
                    .collect(),
                None,
            ),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
    let classified: Vec<(&HumanOrderRow, &'static str)> = sells
        .iter()
        .map(|row| (row, kind_of(row, memory_of(row.order.position_id.as_str()))))
        .collect();
    // The slot's sell: the first working, else the first cancelling or unresolved.
    let current = classified
        .iter()
        .find(|(row, _)| row.order.working)
        .or_else(|| classified.first())
        .copied();
    let mut take_profits = Vec::new();
    let mut memory_errors = Vec::new();
    let mut lot_stops = Vec::new();
    let mut lot_lines = Vec::new();
    for lot in lots {
        // The lot's basis: the entry fee still on its held shares (the order preview's reader).
        let held_entry_fee = lines::held_entry_fee(conn, account, &lot.lot_id, &lot.state);
        let money_of = |rows: &[StopRow]| {
            let covered: Vec<lines::Line> = rows
                .iter()
                .map(|row| lines::Line {
                    price: row.price,
                    qty: row.covered,
                })
                .collect();
            lines::stop_row_money(
                &lot.state,
                held_entry_fee.clone(),
                money.market,
                &covered,
                money.fee,
                money.unit,
            )
        };
        let memory = match memories.get(lot.position_id.as_str()) {
            Some(Ok(memory)) => memory,
            Some(Err(error)) => {
                memory_errors.push(format!("{}: {error}", lot.position_id));
                defects.push(Defect {
                    table: "position_state",
                    key: lot.position_id.clone(),
                    reason: format!("sidecar_json 을 ManageMemory 로 읽지 못함 — {error}"),
                });
                let rows = stop_rows(lot, None);
                lot_stops.extend(stops(lot, &rows, money_of(&rows), None, bid));
                lot_lines.push(json!({
                    "position_id": lot.position_id,
                    "lines": null,
                    "lines_blank_reason": blank::error(
                        "러너 로트 기록을 읽지 못해 줄을 말하지 못함",
                        "runtime.sqlite position_state sidecar_json",
                        error,
                        None,
                    ),
                }));
                continue;
            }
            None => continue,
        };
        let rows = stop_rows(lot, Some(memory));
        lot_stops.extend(stops(
            lot,
            &rows,
            money_of(&rows),
            memory.atr_at_entry(),
            bid,
        ));
        let view = tp_view(lot, memory, &classified, bid, money.live);
        for (n, tp, (status, why)) in &view {
            let mut cell = take_profit_cell(tp, *n, status, why.clone());
            // The orders not read (G2-T3 M2): whether its order rests is not known — no status.
            if let (Some(why), Value::Object(map)) = (&orders_why, &mut cell) {
                map.insert("status".into(), Value::Null);
                map.insert("reason".into(), Value::Null);
                map.insert("status_blank_reason".into(), orders_unread(why));
                map.insert("reason_blank_reason".into(), orders_unread(why));
            }
            take_profits.push(cell);
        }
        let tp_status = |n: usize, _: lines::Line, _: bool| -> TpStatus {
            if let Some(why) = &orders_why {
                return Err(orders_unread(why));
            }
            view.iter()
                .find(|(at, _, _)| *at == n)
                .map(|(_, _, status)| line_status(status))
                .ok_or_else(|| {
                    blank::unjudgeable("이 익절 줄의 상태를 정하지 못함", "매도 자리", "줄 없음")
                })
        };
        let found = lines::lot_lines(&LotIn {
            state: &lot.state,
            memory,
            held_entry_fee: held_entry_fee.clone(),
            fee: money.fee,
            unit: money.unit,
            calendar: money.calendar,
            now_ns: money.now_ns,
            tp_status: &tp_status,
        });
        lot_lines.push(match found {
            Ok(cell) => json!({"position_id": lot.position_id, "lines": cell}),
            Err(why) => json!({
                "position_id": lot.position_id,
                "lines": null,
                "lines_blank_reason": why,
            }),
        });
    }
    // The orders not read: the slot's state, what a person's sell would do and the open count
    // stand on them — each null with that cause, never an empty slot.
    let unread = orders_why.as_ref();
    let mut cell = json!({
        "account_id": account,
        "instrument_id": instrument,
        "symbol": symbol,
        "state": unread.is_none().then(|| state_of(current)),
        "person_sell": unread.is_none().then(|| person_sell(state_of(current))),
        "order": current.map(|(row, kind)| {
            let cause = memory_of(row.order.position_id.as_str())
                .and_then(|memory| memory.exit_cause(&row.order.intent_id));
            order_cell(row, kind, cause)
        }),
        "orders_open": unread.is_none().then_some(sells.len()),
        "take_profits": take_profits,
        "take_profits_blank_reason": (!memory_errors.is_empty()).then(|| blank::error(
            "러너 로트 기록을 읽지 못해 익절선을 말하지 못함",
            "runtime.sqlite position_state sidecar_json",
            &memory_errors.join("; "),
            None,
        )),
        "stops": lot_stops,
        "lots": lot_lines,
        "bid": bid.as_ref().ok().map(|(price, at)| json!({
            "price": fixed(*price),
            "observed_at": rfc3339_micros(at.div_euclid(1_000)),
            "estimate": true,
        })),
        "bid_blank_reason": bid.as_ref().err().cloned(),
    });
    blank::reason_nulls(&mut cell, |key| match key {
        "order" | "state" | "person_sell" | "orders_open" if orders_why.is_some() => {
            orders_unread(orders_why.as_deref().unwrap_or_default())
        }
        "order" => blank::not_applicable("걸린 매도 없음 — 매도 자리가 비어 있음"),
        "symbol" => blank::unjudgeable(
            "배포 설정에 이 러너 종목의 거래소 심볼이 없음",
            "shadow_config.v1 instruments",
            "심볼 없음",
        ),
        _ => blank::unjudgeable(format!("매도 자리의 {key} 없음"), "매도 자리", "값 없음"),
    });
    cell
}

/// Why a cell that stands on the runner's orders is blank when they did not read (G2-T3 M2).
fn orders_unread(why: &str) -> Value {
    blank::error(
        "러너의 걸린 주문을 읽지 못함 — 매도 자리 상태 · 걸린 매도 · 익절선 상태를 말하지 못함",
        "runtime.sqlite execution_intents",
        why,
        None,
    )
}

/// The open lots of the read: `ids` of the instrument, or every lot of the market.
fn lots_of(
    conn: &Connection,
    ids: Option<&[String]>,
    defects: &mut Vec<Defect>,
) -> rusqlite::Result<Vec<Position>> {
    let open = "json_extract(state_json, '$.phase') IS NOT 'CLOSED'";
    match ids {
        Some(ids) => {
            let mut out = Vec::new();
            for id in ids {
                out.extend(position_rows(
                    conn,
                    &format!(
                        "SELECT {POSITION_COLUMNS} FROM position_state WHERE instrument_id = ?1 \
                         AND {open} ORDER BY account_id, position_id"
                    ),
                    &[id as &dyn ToSql],
                    defects,
                )?);
            }
            Ok(out)
        }
        None => position_rows(
            conn,
            &format!(
                "SELECT {POSITION_COLUMNS} FROM position_state WHERE {open} \
                 ORDER BY account_id, instrument_id, position_id"
            ),
            &[],
            defects,
        ),
    }
}

/// `ui.sell_slot.v1` (module doc).
pub fn read(config: &RuntimeConfig, pairs: &[(String, String)], now_us: i64) -> Answer {
    let (market, instrument) = parse(pairs)?;
    let now_ns = now_us.saturating_mul(1_000);
    let opened = open_all(config);
    let ids = instrument
        .as_ref()
        .map(|inst| opened.instruments.ids_of(inst.market, &inst.symbol));
    let shadow = super::super::outlook::shadow(config)
        .ok()
        .map(|(shadow, _)| shadow);
    let max_age_ns = shadow.as_ref().map(|shadow| shadow.quote_max_age_ns());
    let calendar = shadow
        .as_ref()
        .and_then(|shadow| shadow.market_calendar(market));
    let mut slots = Vec::new();
    let mut defects = Vec::new();
    for (dir, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let tx = conn.unchecked_transaction().map_err(sql_refused)?;
        let lots: Vec<Position> = lots_of(&tx, ids.as_deref(), &mut defects)
            .map_err(sql_refused)?
            .into_iter()
            .filter(|lot| opened.instruments.market(&lot.instrument_id) == Some(market.code()))
            .collect();
        let mut pairs_of: BTreeMap<(String, String), Vec<&Position>> = BTreeMap::new();
        for lot in &lots {
            pairs_of
                .entry((lot.account_id.clone(), lot.instrument_id.clone()))
                .or_default()
                .push(lot);
        }
        for ((account, instrument), held) in &pairs_of {
            let symbol = opened.instruments.symbol(instrument);
            let bid = match symbol {
                Some(symbol) => bid_of(dir, market, symbol, max_age_ns, now_ns),
                None => Err(blank::unjudgeable(
                    "배포 설정에 이 러너 종목의 거래소 심볼이 없음 — 호가를 찾지 못함",
                    "shadow_config.v1 instruments",
                    "심볼 없음",
                )),
            };
            // The account's fee schedule and 1R (the order preview's), its market's calendar.
            let fees = shadow
                .as_ref()
                .and_then(|shadow| shadow.order_fees(account));
            let fee_fn = fees.as_ref().map(lines::fee_fn);
            let unit = lines::Unit::read(&tx, config, shadow.as_deref(), account, market, now_ns);
            let money = Money {
                market,
                fee: fee_fn.as_ref().map(|fee| fee as FeeOf<'_>),
                unit: &unit,
                calendar: calendar
                    .as_deref()
                    .map(|calendar| calendar as &dyn MarketCalendar),
                live: opened.instruments.is_live(account),
                now_ns,
            };
            slots.push(slot(
                &tx,
                (account.as_str(), instrument.as_str(), symbol),
                held,
                &bid,
                &money,
                &mut defects,
            ));
        }
        tx.finish().map_err(sql_refused)?;
    }
    let db_reasons: Vec<String> = opened
        .files
        .iter()
        .filter(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok)
        .filter_map(|f| f.blank_reason.clone())
        .collect();
    let (status, why) = if !config.configured() {
        (
            "NOT_CONFIGURED",
            Some(
                "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
            ),
        )
    } else if !db_reasons.is_empty() {
        ("NOT_READY", Some(db_reasons.join("; ")))
    } else {
        ("READY", None)
    };
    let slots_blank = slots.is_empty().then(|| {
        why.clone().unwrap_or_else(|| {
            "러너가 이 시장에 보유 로트를 두지 않음 — 매도 자리 없음".to_string()
        })
    });
    let data = json!({
        "market": market.code(),
        "symbol": instrument.as_ref().map(|inst| inst.symbol.clone()),
        "symbol_blank_reason": instrument.is_none().then(|| blank::not_applicable(
            "종목을 정하지 않음 — 이 시장의 보유 종목 전부(손절선 가까움 알림용)",
        )),
        "runtime_source": {"kind": "RUNTIME", "status": status, "blank_reason": why},
        "rule": "매도 주문은 계좌 · 종목마다 한 번에 하나 — 익절 주문은 매수 1호가가 익절선에서 진입 때 일봉 평균 진폭의 4분의 1 안으로 올라왔을 때만 걸고(진입 때 진폭이 없는 로트는 익절선에 닿을 때만), 손절선에서 그 진폭의 절반 위까지 내려오면 거둔다(그동안 주식은 브로커 쪽 백업 손절이 맡고, 보호 매도가 우리 주문 뒤에 줄 서지 않음). 손절선에 닿으면 시스템의 보호 청산(시장가)이 걸린 매도를 먼저 취소하고 나간다. 사람의 지정가 매도는 걸린 익절 주문을 먼저 취소한 뒤 사람의 지정가로 걸리고(시스템이 그 가격을 옮기지 않음), 시스템의 매도나 취소가 진행 중이면 로트 전체가 나가는 중엔 그 매도에 묶여 답을 받고 그 밖엔 끝날 때까지 기다리며, 같은 로트에 사람의 매도가 이미 걸려 있으면 거부된다(걸린 주문을 정정 · 취소)",

        "sell_all": "사람의 전량 매도 — 청산은 러너가 명령을 판단하는 순간의 로트 수량 전부를 판다(그 사이 체결이 늘거나 줄어도 그때 로트 전부, 수량을 보내지 않음). 줄이기 100 %는 수량이 먼저 정해진다: 사람이 적거나, 문 앞에서 그 순간의 매도 가능 수량(로트 − 우리 매도가 잡은 주식, 걸린 익절 주문 몫도 빠짐 — 익절 주문이 로트 전부를 잡고 있으면 0주라 거부)으로. 러너가 판단할 때 그 수가 로트 전부면 청산과 같고, 그 사이 로트가 늘었으면 그 수만큼만, 줄었으면 거부된다. 둘 다 사람의 지정가 · 같은 매도 자리(걸린 익절 주문을 먼저 취소) — 전부 팔기는 청산, 일부는 줄이기",

        "auto_take_profit": auto_take_profit(),
        "slots": slots,
        "slots_blank_reason": slots_blank,
        "row_defects": defects.iter().map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason})).collect::<Vec<_>>(),
    });
    Ok((data, opened.files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(raw: i64) -> Price {
        Price::new(raw, 0).unwrap()
    }

    /// The bid's distance to a stop line (정민님 10-19 변경 2): bp of the bid, truncated toward
    /// zero, negative under the line, on one scale whatever the two were written at.
    #[test]
    fn the_distance_to_a_stop_is_bp_of_the_bid() {
        assert_eq!(distance_bp(px(72_500), px(69_100)), Some(468));
        assert_eq!(distance_bp(px(69_000), px(69_100)), Some(-14));
        assert_eq!(distance_bp(px(69_100), px(69_100)), Some(0));
        assert_eq!(
            distance_bp(Price::new(1_015, 1).unwrap(), px(100)),
            Some(147)
        );
        assert_eq!(distance_bp(px(0), px(100)), None);
    }

    /// A take-profit's status (lead T2.5): its own order works = `RESTING`; another sell of ours on
    /// the pair = held off by the one slot; otherwise the bid against the band — near the stop
    /// first, then under the band, then inside it — each reason carrying the band's basis; a bid
    /// that does not read says why.
    #[test]
    fn a_take_profits_status_is_its_order_then_the_slot_then_the_bid_against_its_band() {
        let tp = Watched {
            kind: "HUMAN_TP",
            position_id: "ACC:LOT",
            line: px(1_700),
            qty: stock_domain::numeric::Qty::new(100, 0).unwrap(),
            window: tp_window(px(1_700), Some(px(1_400)), Some(px(30))),
            atr: Some(px(30)),
            stop_line: Some(px(1_400)),
        };
        let at = |raw: i64| Ok((px(raw), 1));
        let (status, why) = status_of(&tp, true, None, &at(1_695));
        assert_eq!(
            (status, why["code"].as_str()),
            ("RESTING", Some(DESK_TP_RESTS))
        );
        assert_eq!(why["args"]["basis"], "ENTRY_ATR");
        assert_eq!(why["args"]["rest_from"], "1693");
        let (status, why) = status_of(&tp, false, Some("pm:LOT:HUMAN_REDUCE:1"), &at(1_695));
        assert_eq!(
            (status, why["code"].as_str()),
            ("WATCHING", Some(DESK_TP_SLOT_TAKEN))
        );
        assert_eq!(
            status_of(&tp, false, None, &at(1_410)).1["code"],
            DESK_TP_NEAR_STOP
        );
        assert_eq!(
            status_of(&tp, false, None, &at(1_692)).1["code"],
            DESK_TP_UNDER_BAND
        );
        assert_eq!(
            status_of(&tp, false, None, &at(1_693)).1["code"],
            DESK_TP_IN_BAND
        );
        let unknown =
            Err(json!({"code": "UNJUDGEABLE", "cause": "QUOTE_ABSENT", "text": "매수 1호가 없음"}));
        assert_eq!(
            status_of(&tp, false, None, &unknown).1["code"],
            DESK_TP_BID_UNKNOWN
        );
    }

    /// A ticket's take-profit lines (owner ticket design 2026-10-19, lead decision 3): the nearest
    /// rests whatever the bid on Shadow and paper — `WAITING` with `NEXT_CALL` until the runner
    /// places it — and only inside its band on a live account; a line behind it waits its turn
    /// (`NOT_NEAREST`, naming the nearest); near the stop it is `NEAR_STOP`; its own order working
    /// is `RESTING`; another sell of ours holds the slot. The `lines` statuses read `WATCHING` as
    /// `NEAR_STOP` or `WAITING`.
    #[test]
    fn a_tickets_take_profit_lines_rest_one_at_a_time() {
        let tp = |line: i64| Watched {
            kind: "HUMAN_TP",
            position_id: "ACC:LOT",
            line: px(line),
            qty: stock_domain::numeric::Qty::new(10, 0).unwrap(),
            window: tp_window(px(line), Some(px(1_400)), Some(px(30))),
            atr: Some(px(30)),
            stop_line: Some(px(1_400)),
        };
        let at = |raw: i64| Ok((px(raw), 1));
        let near = tp(1_700);
        let (status, why) = ticket_tp_status(&near, px(1_700), false, None, &at(1_600), false);
        assert_eq!(
            (status, why["code"].as_str(), why["args"]["cause"].as_str()),
            ("WAITING", Some(PM_HUMAN_TP_WAITING), Some("NEXT_CALL"))
        );
        assert_eq!(
            ticket_tp_status(&near, px(1_700), false, None, &at(1_600), true).1["code"],
            DESK_TP_UNDER_BAND,
            "a live account's band holds it"
        );
        let (status, why) = ticket_tp_status(&tp(1_800), px(1_700), false, None, &at(1_750), false);
        assert_eq!(
            (status, why["args"]["cause"].as_str()),
            ("WAITING", Some("NOT_NEAREST"))
        );
        assert_eq!(why["args"]["nearest"], "1700");
        assert_eq!(
            ticket_tp_status(&near, px(1_700), false, None, &at(1_410), false).0,
            "NEAR_STOP"
        );
        assert_eq!(
            ticket_tp_status(&near, px(1_700), true, None, &at(1_600), false).0,
            "RESTING"
        );
        let (status, why) = ticket_tp_status(
            &near,
            px(1_700),
            false,
            Some("pm:LOT:X:1"),
            &at(1_600),
            false,
        );
        assert_eq!(
            (status, why["code"].as_str()),
            ("WAITING", Some(DESK_TP_SLOT_TAKEN))
        );
        assert_eq!(
            line_status(&("WATCHING", json!({"code": DESK_TP_NEAR_STOP}))).0,
            "NEAR_STOP"
        );
        assert_eq!(
            line_status(&("WATCHING", json!({"code": DESK_TP_UNDER_BAND}))).0,
            "WAITING"
        );
        assert_eq!(
            line_status(&("RESTING", json!({"code": DESK_TP_RESTS}))).0,
            "RESTING"
        );
    }

    /// The band cell states its basis and the `[U]` multipliers; the touch fallback's ATR and
    /// near-stop price are blank with that reason, never zero.
    #[test]
    fn the_band_cell_says_what_it_stands_on() {
        let atr = Some(px(30));
        let on_atr = band_cell(
            &tp_window(px(1_700), Some(px(1_400)), atr),
            atr,
            Some(px(1_400)),
        );
        assert_eq!(on_atr["basis"], "ENTRY_ATR");
        assert_eq!(on_atr["atr"], "30");
        assert_eq!(on_atr["rest_from"], "1693");
        assert_eq!(on_atr["near_stop"], "1415");
        assert_eq!(on_atr["tp_arm_atr_ppm"], 250_000);
        assert_eq!(on_atr["near_stop_disarm_atr_ppm"], 500_000);
        let touch = band_cell(
            &tp_window(px(1_700), Some(px(1_400)), None),
            None,
            Some(px(1_400)),
        );
        assert_eq!(touch["basis"], "TOUCH_FALLBACK");
        assert_eq!(touch["rest_from"], "1700");
        assert_eq!(touch["atr"], Value::Null);
        assert_eq!(touch["near_stop_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(blank::reasonless_nulls(&touch), Vec::<String>::new());
    }

    /// What a person's priced sell does to the slot, by its state (item 6): it rests on an empty
    /// slot, cancels a resting take-profit first, is refused or cancels first beside a person's
    /// resting sell, binds or waits behind a system sell, waits out a cancel — each with the hold
    /// code it meets, a blank one reasoned.
    #[test]
    fn a_persons_priced_sell_is_stated_for_each_slot_state() {
        let effect = |state: &str| person_sell(state)["effect"].as_str().unwrap().to_owned();
        assert_eq!(effect("NONE"), "RESTS");
        assert_eq!(effect("TP_LIMIT"), "CANCELS_FIRST");
        assert_eq!(effect("HUMAN_LIMIT"), "REFUSED_OR_CANCELS_FIRST");
        assert_eq!(effect("EXITING"), "BINDS_OR_WAITS");
        assert_eq!(effect("SWITCHING"), "WAITS");
        assert_eq!(person_sell("TP_LIMIT")["code"], "EXIT_WORKING");
        for state in ["NONE", "TP_LIMIT", "HUMAN_LIMIT", "EXITING", "SWITCHING"] {
            let cell = person_sell(state);
            assert!(
                cell["text"].as_str().is_some_and(|t| !t.is_empty()),
                "{state}"
            );
            assert_eq!(
                blank::reasonless_nulls(&cell),
                Vec::<String>::new(),
                "{state}"
            );
        }
    }

    /// TP2 is no line a touch sells (FLOW-1018 §1-7 '구현 10-18 — 프로필', 정민님 2026-10-18): the
    /// system's own take-profit is the strong-band judgment's exit rows `x11` · `x12` · `x13` —
    /// the whole lot, half, a third — each stated with the code its sell carries (`order.cause`),
    /// a market sell decided on a bar, never a line resting in the slot.
    #[test]
    fn the_systems_take_profit_is_the_strong_band_judgment() {
        let cell = auto_take_profit();
        assert_eq!(cell["source"], "STRONG_BAND_JUDGMENT");
        let rows: Vec<(&str, &str, &str)> = cell["rows"]
            .as_array()
            .expect("rows")
            .iter()
            .map(|row| {
                (
                    row["row"].as_str().unwrap(),
                    row["code"].as_str().unwrap(),
                    row["sells"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            rows,
            vec![
                ("x11", "EXIT_BAND_REJECT_TAKE_PROFIT", "WHOLE_LOT"),
                ("x12", "EXIT_BAND_UNCLEAR_HALF", "HALF"),
                ("x13", "EXIT_DAY_SURGE_PART", "THIRD"),
                ("x14s", "EXIT_TP1_PART", "THIRD"),
                ("x14d", "EXIT_TP1_PART", "HALF"),
            ]
        );
        for key in ["order", "tp2", "person_lot"] {
            assert!(
                cell[key].as_str().is_some_and(|text| !text.is_empty()),
                "{key}"
            );
        }
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }

    /// The order cell names the cause management issued the sell under — the code a strong-band
    /// take-profit carries is how the desk tells it from a stop — or, when the lot's memory names
    /// none, why.
    #[test]
    fn the_order_cell_names_its_cause_or_why_none() {
        let row = HumanOrderRow {
            order: stock_runtime::human::OrderControl {
                intent_id: "pm:KR-SHADOW-1:LOT:HUMAN_REDUCE:1".to_string(),
                account: stock_surface::AccountId::new("KR-SHADOW-1").unwrap(),
                instrument_id: "KR:005930".to_string(),
                position_id: "KR-SHADOW-1:LOT".to_string(),
                side: HumanSide::Sell,
                order_type: HumanOrderType::Market,
                limit_price: None,
                quantity: stock_domain::numeric::Fixed::new(30, 0).unwrap(),
                filled: stock_domain::numeric::Fixed::new(0, 0).unwrap(),
                working: true,
                human: false,
                take_profit: false,
            },
            cancelling: false,
            tif: stock_execution::TimeInForce::Day,
        };
        let cell = order_cell(&row, "SYSTEM_EXIT", Some(Cause::HumanReduce));
        assert_eq!(cell["cause"], "HUMAN_REDUCE", "{cell:#}");
        assert!(cell.get("cause_blank_reason").is_none());
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
        let cell = order_cell(&row, "SYSTEM_EXIT", None);
        assert_eq!(cell["cause"], Value::Null);
        assert_eq!(cell["cause_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }

    /// The query: a market is required, a symbol optional and checked.
    #[test]
    fn the_query_takes_a_market_and_an_optional_symbol() {
        let pairs = |list: &[(&str, &str)]| -> Vec<(String, String)> {
            list.iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect()
        };
        assert!(parse(&pairs(&[("market", "KR")])).unwrap().1.is_none());
        assert_eq!(
            parse(&pairs(&[("market", "US"), ("symbol", "aapl")]))
                .unwrap()
                .1
                .unwrap()
                .symbol,
            "AAPL"
        );
        assert!(parse(&pairs(&[("market", "JP")])).is_err());
        assert!(parse(&pairs(&[("market", "KR"), ("symbol", "../x")])).is_err());
    }
}
