//! The lines of a ticket as the desk reads them (owner ticket design 2026-10-19, the T2 contract
//! §C): one costing core for a held lot — `ui.sell_slot.v1` `slots[].lots[].lines` and
//! `ui.runtime_position.v1` `position.lines` ([`lot_lines`]) — and for a buy draft —
//! `ui.order_preview.v2` `risk.lines` ([`risk_lines`]) and `sizing.qty_at_r` ([`qty_at_r`]). The
//! held lot's figures and the draft's are the same function over the same basis, so the figure
//! the ticket shows before the buy is the one it shows after.
//!
//! # Basis (`HELD_AND_LEGS`)
//!
//! Every money cell stands on the lot as its lines cover it: the shares held at their exact cost
//! (`position_state` `cost_basis`, fees out) with the entry fee still on them (the lot journal's
//! `entry_fee_basis`, the order preview's own reader), and every buy still to come — the entry's
//! live remainder, each planned leg, each working leg's remainder — counted as bought at its own
//! price in its own fill with its buy fee (`line_qty`, the shares the stop lines cover). Every leg
//! sits above every stop line, so a stop is reached only past the legs: this is the cost the stop
//! lines sell. With no leg pending it is the held shares' cost alone.
//!
//! * **A line's P&L** (`pnl_at_line` · `pnl`) = its shares sold at its price in their own fill
//!   (the account's schedule: fee and tax in) − their part of the cost (`cost × shares ÷
//!   line_qty`, toward zero; the last line takes the remainder when the lines cover every share).
//!   Signed: negative is a loss.
//! * **`exit_all`** = Σ of the lines' P&L: `stops` every stop line filled, `tps` every
//!   take-profit line filled (their shares only — the rest unsold). A playbook lot's TP1 guard
//!   half sells at its own line first; `exit_all.stops` counts every share at the stop lines, the
//!   floor of what the lot can lose.
//! * **`nav_bp` · `r_bp`** = P&L ÷ the runner's NAV of the account · ÷ 1R (NAV × the active
//!   `HUMAN_MANUAL` package's rate — the order preview's 1R), bp, toward zero. A NAV past the
//!   runner display's age rule still measures (`nav_stale: true` with its cause), as the `risk`
//!   block does; `qty_at_r` sizes nothing on it.
//! * **`breakeven_price`** = the lowest price on the market's tick grid at which every share of
//!   the basis sold in one fill (fee and tax in) gets the cost back. A stop line at or above it
//!   is `BREAKEVEN`, under it `STOP`.
//!
//! A lot whose basis does not price — no fee schedule, the held entry fee unread — states no
//! stop line's `state`, so its `lines` is `null` with that cause (never a line without one).
//!
//! # A lot's legs
//!
//! `legs[]` = the entry order (the lot's leg 1) and every rung of its plan, highest price first,
//! each `PLANNED` · `WORKING` · `FILLED` · `WITHDRAWN_BELOW_STOP` · `ENDED` — the rung's status
//! read with why it ended: a cancel management asked (`ManageMemory::buy_cancel_reason`), a
//! person's planned leg written off (`TicketLines::ended`). A `DAY` leg the venue ended unfilled
//! that the runner re-arms on a later trading day (`leg_rearms`, the runner's own rule — lead
//! decision 2: it lives until it fills, a raised line reaches it, the lot closes or the person
//! withdraws it) is `PLANNED` with `carried: true`. `who` = `PERSON` (the ticket's legs, a person's
//! adds) or `SYSTEM`.
//!
//! # Take-profit lines and the invalidation line
//!
//! `tp_lines[]` = the ticket's lines, nearest first, or the single line (`TP_LINE`, every held
//! share); each `status` (`RESTING` · `WAITING` · `NEAR_STOP`) with its `status_reason` is the
//! caller's — the sell slot judges the slot and the bid, the position read the lot's record
//! alone. `tp_resting` = the `n` whose order works. `invalidation` = the person's close-confirmed
//! line with the whole lot's held shares (a break sells them and withdraws every unfilled leg)
//! and the latest close judged against it.

use rusqlite::Connection;
use serde_json::{Map, Value, json};
use stock_data::calendar::MarketCalendar;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, RoundMode};
use stock_execution::FeeSchedule;
use stock_position::{LadderRung, PositionPhase, PositionState, RungStatus, Side};

use super::sizing::{self, FeeOf, Refusal};
use super::{RiskUnit, account_nav, human_ir, package_refusal, refusal_blank, risk_unit_from};
use crate::composition::manage::{
    CancelReason, Cause, LotOrigin, ManageMemory, TicketLine, leg_rearms, line_qty, persons_rung,
    stop_lines_in_force,
};
use crate::surface_http::blank;
use crate::surface_http::runtime::read::fixed;

/// `exit_all.basis` (module doc, "Basis").
pub(in crate::surface_http) const BASIS: &str = "HELD_AND_LEGS";

/// The most ticks [`breakeven`] climbs from the cost per share (fees are a few ticks; a US
/// $1,000 share at 0.3 % is 300).
const BREAKEVEN_TICKS: usize = 10_000;

/// One day, for a carried-over leg's re-arm (it re-arms on a later trading day).
const NS_PER_DAY: i64 = 86_400_000_000_000;

/// The legs' state words (f1 `LEG_STATES`).
const PLANNED: &str = "PLANNED";
const WORKING: &str = "WORKING";
const FILLED: &str = "FILLED";
const WITHDRAWN_BELOW_STOP: &str = "WITHDRAWN_BELOW_STOP";
const ENDED: &str = "ENDED";

/// A ticket's line: a price and its whole shares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::surface_http) struct Line {
    /// The line's price, at the market's price scale.
    pub(in crate::surface_http) price: Fixed,
    /// Its whole shares.
    pub(in crate::surface_http) qty: i64,
}

impl Line {
    fn of(line: &TicketLine) -> Line {
        Line {
            price: line.price,
            qty: line.qty.raw(),
        }
    }
}

/// The account's 1R and NAV the money cells are measured on, or why none.
pub(in crate::surface_http) struct Unit(Result<RiskUnit, Refusal>);

impl Unit {
    /// The account's 1R as the order preview reads it: the active `HUMAN_MANUAL` package's rate
    /// on `conn` (the runner's `runtime.sqlite`) × the broker's NAV of `account` (its execd's
    /// balance answer, on the account's lane in `shadow`).
    pub(in crate::surface_http) fn read(
        conn: &Connection,
        config: &crate::surface_http::runtime::RuntimeConfig,
        shadow: Option<&crate::shadow_config::ShadowConfig>,
        account: &str,
        market: MarketId,
        now_ns: i64,
    ) -> Unit {
        let unit = human_ir(conn, now_ns)
            .map_err(|refusal| package_refusal(&refusal))
            .and_then(|ir| {
                let nav = account_nav(config, shadow, account, currency(market), now_ns)?;
                risk_unit_from(&ir, nav, market, currency(market))
            });
        Unit(unit)
    }

    /// The order preview's 1R.
    pub(super) fn of(unit: &Result<RiskUnit, Refusal>) -> Unit {
        Unit(unit.clone())
    }
}

/// The account's currency on `market`.
const fn currency(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "KRW",
        MarketId::Us => "USD",
    }
}

/// The account's fee of one fill as [`FeeOf`] reads it — the order preview's own closure.
pub(in crate::surface_http) fn fee_fn(
    fees: &FeeSchedule,
) -> impl Fn(Side, Fixed, i64) -> Result<Fixed, String> + '_ {
    move |side, price, qty| {
        let qty = Fixed::new(qty, 0).map_err(|error| error.to_string())?;
        fees.fill_fee(side, price, qty)
            .map_err(|error| error.to_string())
    }
}

/// The entry fee still on a lot's held shares (the lot journal's, the order preview's reader), or
/// why it is not read. A lot holding nothing yet — its entry working, no fill — has none (the
/// journal holds no lot before its first fill): its basis is its pending legs alone.
pub(in crate::surface_http) fn held_entry_fee(
    conn: &Connection,
    account: &str,
    lot_id: &str,
    state: &PositionState,
) -> Result<Fixed, Refusal> {
    if state.qty().raw() <= 0 {
        return Fixed::new(0, state.cost_basis().scale())
            .map_err(|error| refused(error.to_string()));
    }
    super::held_entry_fee(
        conn,
        account,
        lot_id,
        state.instrument_id(),
        state.qty().raw(),
    )
}

/// What a ticket's money stands on (module doc, "Basis").
#[derive(Clone, Debug)]
pub(in crate::surface_http) struct Basis {
    /// The shares held now.
    pub(in crate::surface_http) held_qty: i64,
    /// Their exact cost, fees out.
    pub(in crate::surface_http) held_cost: Fixed,
    /// The entry fee still on them, or why it is not read.
    pub(in crate::surface_http) held_entry_fee: Result<Fixed, Refusal>,
    /// Every buy still to come, each its own fill at its price.
    pub(in crate::surface_http) pending: Vec<Line>,
}

impl Basis {
    /// Nothing held (a new entry's draft): its legs alone.
    pub(in crate::surface_http) fn draft(pending: Vec<Line>) -> Result<Basis, Refusal> {
        let zero = Fixed::new(0, 0).map_err(|error| refused(error.to_string()))?;
        Ok(Basis {
            held_qty: 0,
            held_cost: zero,
            held_entry_fee: Ok(zero),
            pending,
        })
    }

    /// Every buy still to come of `state` (the shares [`line_qty`] counts beyond the held).
    pub(in crate::surface_http) fn pending_of(state: &PositionState) -> Vec<Line> {
        let mut out = Vec::new();
        if let Some(entry) = state.entry() {
            let open = entry.open_qty();
            if open > 0 {
                out.push(Line {
                    price: entry.limit_price(),
                    qty: open,
                });
            }
        }
        for rung in state.ladder().rungs() {
            let qty = match rung.status() {
                RungStatus::Planned => rung.planned_qty().raw(),
                RungStatus::Working | RungStatus::CancelPending => rung.open_qty(),
                RungStatus::Filled | RungStatus::Reaped | RungStatus::Discarded => 0,
            };
            if qty > 0 {
                out.push(Line {
                    price: rung.trigger_price(),
                    qty,
                });
            }
        }
        out
    }
}

/// No fee schedule: no money cell.
fn no_fee() -> Refusal {
    (
        sizing::FEE_REFUSED,
        "이 계좌의 수수료 표를 이 빌드가 싣지 않음 — 수수료 · 세금을 넣은 손익은 적지 않음"
            .to_string(),
    )
}

/// An amount the arithmetic or the fee schedule refused.
fn refused(why: String) -> Refusal {
    (
        sizing::FEE_REFUSED,
        format!("수수료 · 금액 계산 거부 — {why}"),
    )
}

/// A ticket's money (module doc): the basis's cost and shares, the break-even price, every stop
/// line's and take-profit line's P&L and their sums.
#[derive(Clone, Debug)]
struct Priced {
    breakeven: Fixed,
    stops: Vec<Fixed>,
    tps: Vec<Fixed>,
    stops_total: Fixed,
    tps_total: Fixed,
}

/// `basis` and `stops` / `tps` priced (module doc, "Basis").
fn priced(
    market: MarketId,
    basis: &Basis,
    stops: &[Line],
    tps: &[Line],
    fee: Option<FeeOf<'_>>,
) -> Result<Priced, Refusal> {
    let fee = fee.ok_or_else(no_fee)?;
    let (cost, shares) = cost_of(basis, fee)?;
    if shares <= 0 {
        return Err((
            sizing::QTY_ZERO_AT_BASIS,
            "줄이 덮을 주식이 없음 — 보유도 남은 매수 차수도 없음".to_string(),
        ));
    }
    let stops = pnl_lines(stops, cost, shares, fee).map_err(refused)?;
    let tps = pnl_lines(tps, cost, shares, fee).map_err(refused)?;
    let breakeven = breakeven(market, cost, shares, fee).map_err(refused)?;
    Ok(Priced {
        breakeven,
        stops_total: total(&stops, cost.scale()).map_err(refused)?,
        tps_total: total(&tps, cost.scale()).map_err(refused)?,
        stops,
        tps,
    })
}

/// The basis's cost — the held cost and its entry fee, every pending leg's notional and buy fee —
/// and its shares.
fn cost_of(basis: &Basis, fee: FeeOf<'_>) -> Result<(Fixed, i64), Refusal> {
    let held_fee = basis.held_entry_fee.clone()?;
    let mut cost = sizing::add(basis.held_cost, held_fee).map_err(refused)?;
    let mut shares = basis.held_qty;
    for leg in basis.pending.iter().filter(|leg| leg.qty > 0) {
        let notional = sizing::times(leg.price, leg.qty).map_err(refused)?;
        let buy = fee(Side::Buy, leg.price, leg.qty).map_err(refused)?;
        cost = sizing::add(cost, sizing::add(notional, buy).map_err(refused)?).map_err(refused)?;
        shares = shares
            .checked_add(leg.qty)
            .ok_or_else(|| refused("shares out of range".to_string()))?;
    }
    Ok((cost, shares))
}

/// Σ `values` at `scale` or finer.
fn total(values: &[Fixed], scale: u8) -> Result<Fixed, String> {
    let mut sum = Fixed::new(0, scale).map_err(|error| error.to_string())?;
    for value in values {
        sum = sizing::add(sum, *value)?;
    }
    Ok(sum)
}

/// Every line's P&L (module doc, "Basis"): its shares sold at its price in its own fill less
/// their part of `cost`, the last line taking the remainder when the lines cover every one of
/// `shares`.
fn pnl_lines(
    lines: &[Line],
    cost: Fixed,
    shares: i64,
    fee: FeeOf<'_>,
) -> Result<Vec<Fixed>, String> {
    let covered = lines
        .iter()
        .try_fold(0_i64, |sum, line| sum.checked_add(line.qty.max(0)))
        .ok_or("shares out of range")?;
    let whole = covered == shares;
    let all = i128::from(cost.raw());
    let mut given = 0_i128;
    let mut out = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        let qty = line.qty.max(0);
        let part = if whole && index + 1 == lines.len() {
            all - given
        } else {
            all * i128::from(qty) / i128::from(shares)
        };
        given += part;
        let part = i64::try_from(part).map_err(|_| "cost out of range".to_string())?;
        let part = Fixed::new(part, cost.scale()).map_err(|error| error.to_string())?;
        let proceeds = if qty > 0 {
            sizing::sub(
                sizing::times(line.price, qty)?,
                fee(Side::Sell, line.price, qty)?,
            )?
        } else {
            Fixed::new(0, cost.scale()).map_err(|error| error.to_string())?
        };
        out.push(sizing::sub(proceeds, part)?);
    }
    Ok(out)
}

/// The lowest price on `market`'s tick grid at which `shares` sold in one fill (fee and tax in)
/// get `cost` back (module doc, "Basis"): from ⌈cost ÷ shares⌉ rounded up onto the grid, a tick
/// at a time.
fn breakeven(market: MarketId, cost: Fixed, shares: i64, fee: FeeOf<'_>) -> Result<Fixed, String> {
    let scale = market.price_scale();
    let pow = |exp: u8| 10_i128.pow(u32::from(exp));
    let (num, den) = if cost.scale() >= scale {
        (
            i128::from(cost.raw()),
            i128::from(shares) * pow(cost.scale() - scale),
        )
    } else {
        (
            i128::from(cost.raw()) * pow(scale - cost.scale()),
            i128::from(shares),
        )
    };
    let per = ((num + den - 1).div_euclid(den)).max(1);
    let per = i64::try_from(per).map_err(|_| "price out of range".to_string())?;
    let tick = |raw: i64| -> Result<Fixed, String> {
        let at = Fixed::new(raw, scale).map_err(|error| error.to_string())?;
        stock_data::tick::round_to_market_tick(market, at, RoundMode::Up)
            .map_err(|error| error.to_string())
    };
    let mut price = tick(per)?;
    for _ in 0..BREAKEVEN_TICKS {
        let proceeds = sizing::sub(
            sizing::times(price, shares)?,
            fee(Side::Sell, price, shares)?,
        )?;
        if sizing::sub(proceeds, cost)?.raw() >= 0 {
            return Ok(price);
        }
        price = tick(
            price
                .raw()
                .checked_add(1)
                .ok_or_else(|| "price out of range".to_string())?,
        )?;
    }
    Err(format!("no break-even within {BREAKEVEN_TICKS} ticks"))
}

/// The three money cells of `pnl` on `unit` under `keys` (`[pnl, nav_bp, r_bp]`), each `null`
/// with its reason.
fn put_money(
    map: &mut Map<String, Value>,
    keys: [&str; 3],
    pnl: &Result<Fixed, Refusal>,
    unit: &Unit,
) {
    let [pnl_key, nav_key, r_key] = keys;
    match pnl {
        Ok(pnl) => {
            map.insert(pnl_key.into(), json!(fixed(*pnl)));
            let bp = |whole: fn(&RiskUnit) -> Fixed| match &unit.0 {
                Ok(unit) => sizing::bp_of(*pnl, whole(unit)).ok_or_else(|| {
                    blank::unjudgeable(
                        "NAV · 1R 대비 비율을 계산하지 못함(범위 밖)",
                        "주문 줄",
                        "계산 거부",
                    )
                }),
                Err(refusal) => Err(refusal_blank(refusal)),
            };
            for (key, found) in [
                (nav_key, bp(|unit| unit.nav.amount)),
                (r_key, bp(|unit| unit.amount)),
            ] {
                match found {
                    Ok(bp) => {
                        map.insert(key.into(), json!(bp));
                    }
                    Err(why) => {
                        map.insert(key.into(), Value::Null);
                        map.insert(format!("{key}_blank_reason"), why);
                    }
                }
            }
        }
        Err(refusal) => {
            for key in keys {
                map.insert(key.into(), Value::Null);
                map.insert(format!("{key}_blank_reason"), refusal_blank(refusal));
            }
        }
    }
}

/// `exit_all` (module doc): every stop line's and take-profit line's P&L summed, with what it is
/// measured on.
fn exit_all(priced: &Result<Priced, Refusal>, stops: &[Line], tps: &[Line], unit: &Unit) -> Value {
    let mut out = Map::new();
    for (key, sum, lines) in [
        (
            "stops",
            priced.as_ref().map(|p| p.stops_total).map_err(Clone::clone),
            stops,
        ),
        (
            "tps",
            priced.as_ref().map(|p| p.tps_total).map_err(Clone::clone),
            tps,
        ),
    ] {
        let mut cell = Map::new();
        cell.insert("qty".into(), json!(shares(lines).to_string()));
        put_money(&mut cell, ["pnl", "nav_bp", "r_bp"], &sum, unit);
        out.insert(key.into(), Value::Object(cell));
    }
    out.insert("basis".into(), json!(BASIS));
    match &unit.0 {
        Ok(unit) => {
            out.insert("nav".into(), json!(fixed(unit.nav.amount)));
            out.insert("r_unit".into(), json!(fixed(unit.amount)));
            out.insert("nav_stale".into(), json!(unit.nav.stale));
            if unit.nav.stale {
                out.insert(
                    "nav_stale_cause".into(),
                    refusal_blank(&super::nav_stale(&unit.nav)),
                );
            }
        }
        Err(refusal) => {
            for key in ["nav", "r_unit", "nav_stale"] {
                out.insert(key.into(), Value::Null);
                out.insert(format!("{key}_blank_reason"), refusal_blank(refusal));
            }
        }
    }
    Value::Object(out)
}

/// A take-profit line's status and reason as the caller judged it — `RESTING` · `WAITING` ·
/// `NEAR_STOP` with its `{code, args}` — or why none (the orders did not read).
pub(in crate::surface_http) type TpStatus = Result<(&'static str, Value), Value>;

/// What a held lot's `lines` are read from (module doc).
pub(in crate::surface_http) struct LotIn<'a> {
    /// The runner's book of the lot.
    pub(in crate::surface_http) state: &'a PositionState,
    /// The runner's record beside it.
    pub(in crate::surface_http) memory: &'a ManageMemory,
    /// The entry fee still on the held shares ([`held_entry_fee`]), or why not.
    pub(in crate::surface_http) held_entry_fee: Result<Fixed, Refusal>,
    /// The account's fee of one fill; `None` = no schedule.
    pub(in crate::surface_http) fee: Option<FeeOf<'a>>,
    /// The account's 1R and NAV.
    pub(in crate::surface_http) unit: &'a Unit,
    /// The market's calendar (a carried-over leg's re-arm).
    pub(in crate::surface_http) calendar: Option<&'a dyn MarketCalendar>,
    /// The read's instant.
    pub(in crate::surface_http) now_ns: i64,
    /// A take-profit line's status (`n`, the line, whether it is the nearest).
    pub(in crate::surface_http) tp_status: &'a dyn Fn(usize, Line, bool) -> TpStatus,
}

/// The take-profit lines of a lot, nearest first (module doc): the ticket's, or the single line
/// for every held share.
pub(in crate::surface_http) fn tp_lines_of(
    memory: &ManageMemory,
    state: &PositionState,
) -> Vec<Line> {
    match memory.ticket().filter(|ticket| !ticket.tps.is_empty()) {
        Some(ticket) => ticket.tps.iter().map(Line::of).collect(),
        None => memory
            .human_tp()
            .map(|line| Line {
                price: line,
                qty: state.qty().raw(),
            })
            .into_iter()
            .collect(),
    }
}

/// The stop lines of a lot in force, highest first (`stop_lines_in_force`).
pub(in crate::surface_http) fn stop_lines_of(
    memory: &ManageMemory,
    state: &PositionState,
) -> Vec<Line> {
    stop_lines_in_force(memory, state)
        .iter()
        .map(Line::of)
        .collect()
}

/// One leg of a lot (module doc, "A lot's legs").
struct Leg<'a> {
    price: Fixed,
    qty: i64,
    filled: i64,
    status: RungStatus,
    intent: Option<String>,
    rung: Option<&'a LadderRung>,
    person: bool,
}

/// The lot's legs: its entry and every rung, highest price first.
fn legs_of<'a>(memory: &ManageMemory, state: &'a PositionState) -> Vec<Leg<'a>> {
    let mut out = Vec::new();
    if let Some(entry) = state.entry() {
        out.push(Leg {
            price: entry.limit_price(),
            qty: entry.order().submitted_qty().raw(),
            filled: entry.order().cumulative_filled().raw(),
            status: entry.status(),
            intent: Some(entry.order_id().as_str().to_owned()),
            rung: None,
            person: memory.origin() == LotOrigin::Human || state.pin().is_human_manual(),
        });
    }
    for rung in state.ladder().rungs() {
        out.push(Leg {
            price: rung.trigger_price(),
            qty: rung.planned_qty().raw(),
            filled: rung.filled_qty(),
            status: rung.status(),
            intent: rung
                .order()
                .map(|order| order.order_id().as_str().to_owned()),
            rung: Some(rung),
            person: persons_rung(memory, rung),
        });
    }
    out.sort_by_key(|leg| std::cmp::Reverse(leg.price.raw()));
    out
}

/// A leg's state word (module doc, "A lot's legs"): its rung's status read with the cancel asked
/// of its order, the cause a planned leg was written off under, and whether the runner re-arms it.
fn leg_state(
    status: RungStatus,
    cancel: Option<&str>,
    written_off: Option<&str>,
    carried: bool,
) -> &'static str {
    let below = Some(CancelReason::LegWithdrawnBelowStop.code());
    match status {
        RungStatus::Planned => PLANNED,
        RungStatus::Filled => FILLED,
        _ if cancel == below || written_off == below => WITHDRAWN_BELOW_STOP,
        RungStatus::Working | RungStatus::CancelPending => WORKING,
        RungStatus::Reaped if carried => PLANNED,
        RungStatus::Reaped | RungStatus::Discarded => ENDED,
    }
}

/// A leg's cell (module doc, "A lot's legs").
fn leg_cell(n: usize, leg: &Leg<'_>, input: &LotIn<'_>) -> Value {
    let below = CancelReason::LegWithdrawnBelowStop.code();
    let cancel = leg
        .intent
        .as_deref()
        .and_then(|intent| input.memory.buy_cancel_reason(intent))
        .map(CancelReason::code);
    let written_off = leg.rung.and_then(|rung| {
        input
            .memory
            .ticket()
            .and_then(|ticket| ticket.ended.get(rung.id().as_str()))
            .map(String::as_str)
    });
    // A `DAY` leg the venue ended unfilled that the runner re-arms on a later trading day
    // (lead decision 2) — judged as of the next day, the runner's own rule (which reads the
    // cancel asked of it: none, the host's drain after the close —
    // OVERHAUL-1103 O-24 — or the closing call's withdrawal).
    let carried = leg.status == RungStatus::Reaped
        && leg.rung.is_some_and(|rung| {
            leg_rearms(
                input.memory,
                input.state,
                rung,
                input.memory.market(),
                input.calendar,
                input.now_ns.saturating_add(NS_PER_DAY),
            ) == Some(true)
        });
    let state = leg_state(leg.status, cancel, written_off, carried);
    let cause = match (state, leg.status) {
        (WITHDRAWN_BELOW_STOP, _) => Some(below.to_owned()),
        (ENDED, RungStatus::Reaped) => cancel.map(str::to_owned),
        (ENDED, _) => written_off.map(str::to_owned),
        _ => None,
    };
    let mut cell = json!({
        "n": n,
        "price": fixed(leg.price),
        "qty": leg.qty.to_string(),
        "filled": leg.filled.to_string(),
        "state": state,
        "who": if leg.person { "PERSON" } else { "SYSTEM" },
        "carried": carried,
        "cancelling": matches!(leg.status, RungStatus::Working | RungStatus::CancelPending) && cancel.is_some(),
        "intent_id": leg.intent,
        "ended_cause": cause,
    });
    let calendar = input.calendar.is_some();
    blank::reason_nulls(&mut cell, |key| match (key, state) {
        ("intent_id", _) => {
            blank::not_applicable("주문을 내기 전의 차수 — 가격에 오면 러너가 건다")
        }
        ("ended_cause", ENDED) if leg.status == RungStatus::Reaped && !calendar => {
            blank::unjudgeable(
                "거래소가 끝낸 주문 — 배포 설정에 거래소 달력이 없어 다음 세션에 다시 걸리는지 판정하지 못함",
                "shadow_config.v1 calendars",
                "달력 없음",
            )
        }
        ("ended_cause", ENDED) if leg.status == RungStatus::Reaped => blank::not_applicable(
            "거래소가 주문을 끝냄(당일 주문 만료 · 운영 취소 등) — 다음 세션 재무장 조건(같은 날 세션 끝 만료 · 손절 줄 위 · 체결 없음) 밖",
        ),
        ("ended_cause", ENDED) => blank::not_applicable(
            "주문을 내기 전에 러너가 계획을 거둠 — 이 판의 로트 기록이 거둔 까닭을 남기지 않음",
        ),
        ("ended_cause", PLANNED) if carried => blank::not_applicable(
            "거래소가 세션 끝에 끝낸 당일 주문 — 다음 세션에 같은 가격 · 수량으로 다시 걸림(재무장)",
        ),
        ("ended_cause", FILLED) => blank::not_applicable("다 체결됨"),
        _ => blank::not_applicable("끝나지 않은 차수"),
    });
    cell
}

/// The stop lines' cells (module doc): each with its floor, its state against the break-even,
/// whether a touch sells held shares now (`sells_now` — the held shares go to the highest lines
/// first, as a falling price reaches them), whether its sale works (`selling`), and its P&L.
fn stop_cells(stops: &[Line], priced: &Priced, input: &LotIn<'_>) -> Vec<Value> {
    let mut held = input.state.qty().raw();
    let last = stops.len().saturating_sub(1);
    let mark = input.state.mark();
    stops
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let sells = line.qty.min(held).max(0);
            held -= sells;
            let selling = if index == last {
                input.state.phase() == PositionPhase::Exiting
            } else {
                input.memory.selling(Cause::HumanStopLine)
                    && mark.is_some_and(|mark| {
                        mark.scale() == line.price.scale() && mark.raw() <= line.price.raw()
                    })
            };
            let state = line_state(line.price, priced.breakeven);
            let mut cell = Map::new();
            cell.insert("n".into(), json!(index + 1));
            cell.insert("price".into(), json!(fixed(line.price)));
            cell.insert("qty".into(), json!(line.qty.to_string()));
            cell.insert("floor".into(), json!(fixed(line.price)));
            cell.insert("state".into(), json!(state));
            cell.insert("sells_now".into(), json!(sells > 0));
            cell.insert("selling".into(), json!(selling));
            let pnl = priced
                .stops
                .get(index)
                .copied()
                .ok_or_else(|| refused("a line without its P&L".to_string()));
            put_money(
                &mut cell,
                ["pnl_at_line", "pnl_at_line_nav_bp", "pnl_at_line_r_bp"],
                &pnl,
                input.unit,
            );
            Value::Object(cell)
        })
        .collect()
}

/// A stop line's state against the break-even (module doc, "Basis"): at or above it `BREAKEVEN`,
/// under it `STOP` — compared at the finer of the two scales.
fn line_state(price: Fixed, breakeven: Fixed) -> &'static str {
    match sizing::sub(price, breakeven) {
        Ok(gap) if gap.raw() >= 0 => "BREAKEVEN",
        _ => "STOP",
    }
}

/// The money cells of a sell slot's stop rows (`ui.sell_slot.v1` `stops[]`): each row's `state`
/// against the lot's break-even and its P&L if its line fills — `rows`' prices and the shares
/// they cover, on the lot's basis — or every cell `null` with why.
pub(in crate::surface_http) fn stop_row_money(
    state: &PositionState,
    held_entry_fee: Result<Fixed, Refusal>,
    market: MarketId,
    rows: &[Line],
    fee: Option<FeeOf<'_>>,
    unit: &Unit,
) -> Vec<Map<String, Value>> {
    let basis = Basis {
        held_qty: state.qty().raw(),
        held_cost: state.cost_basis(),
        held_entry_fee,
        pending: Basis::pending_of(state),
    };
    let found = priced(market, &basis, rows, &[], fee);
    rows.iter()
        .enumerate()
        .map(|(index, line)| {
            let mut cell = Map::new();
            match &found {
                Ok(priced) => {
                    cell.insert(
                        "state".into(),
                        json!(line_state(line.price, priced.breakeven)),
                    );
                }
                Err(refusal) => {
                    cell.insert("state".into(), Value::Null);
                    cell.insert("state_blank_reason".into(), refusal_blank(refusal));
                }
            }
            let pnl = found.as_ref().map_err(Clone::clone).and_then(|priced| {
                priced
                    .stops
                    .get(index)
                    .copied()
                    .ok_or_else(|| refused("a line without its P&L".to_string()))
            });
            put_money(
                &mut cell,
                ["pnl_at_line", "pnl_at_line_nav_bp", "pnl_at_line_r_bp"],
                &pnl,
                unit,
            );
            cell
        })
        .collect()
}

/// A held lot's `lines` (module doc), or why none (its basis does not price).
pub(in crate::surface_http) fn lot_lines(input: &LotIn<'_>) -> Result<Value, Value> {
    let memory = input.memory;
    let state = input.state;
    let stops = stop_lines_of(memory, state);
    let tps = tp_lines_of(memory, state);
    let basis = Basis {
        held_qty: state.qty().raw(),
        held_cost: state.cost_basis(),
        held_entry_fee: input.held_entry_fee.clone(),
        pending: Basis::pending_of(state),
    };
    let found = priced(memory.market(), &basis, &stops, &tps, input.fee);
    let priced_ok = found.as_ref().map_err(refusal_blank)?;
    let legs: Vec<Value> = legs_of(memory, state)
        .iter()
        .enumerate()
        .map(|(index, leg)| leg_cell(index + 1, leg, input))
        .collect();
    let resting = memory.take_profit_working();
    let tp_resting = resting.and_then(|(_, limit)| {
        tps.iter()
            .position(|line| limit.is_none_or(|limit| limit == line.price))
            .map(|index| index + 1)
    });
    let tp_cells: Vec<Value> = tps
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let n = index + 1;
            let mut cell = Map::new();
            cell.insert("n".into(), json!(n));
            cell.insert("price".into(), json!(fixed(line.price)));
            cell.insert("qty".into(), json!(line.qty.to_string()));
            match (input.tp_status)(n, *line, index == 0) {
                Ok((status, reason)) => {
                    cell.insert("status".into(), json!(status));
                    cell.insert("status_reason".into(), reason);
                }
                Err(why) => {
                    for key in ["status", "status_reason"] {
                        cell.insert(key.into(), Value::Null);
                        cell.insert(format!("{key}_blank_reason"), why.clone());
                    }
                }
            }
            match resting.filter(|_| tp_resting == Some(n)) {
                Some((intent, _)) => {
                    cell.insert("intent_id".into(), json!(intent));
                }
                None => {
                    cell.insert("intent_id".into(), Value::Null);
                    cell.insert(
                        "intent_id_blank_reason".into(),
                        blank::not_applicable("이 익절 줄의 주문이 지금 걸려 있지 않음"),
                    );
                }
            }
            let pnl = priced_ok
                .tps
                .get(index)
                .copied()
                .ok_or_else(|| refused("a line without its P&L".to_string()));
            put_money(
                &mut cell,
                ["pnl_at_line", "pnl_at_line_nav_bp", "pnl_at_line_r_bp"],
                &pnl,
                input.unit,
            );
            Value::Object(cell)
        })
        .collect();
    let (invalidation, invalidation_why) = invalidation_cell(input);
    let mut out = json!({
        "line_qty": line_qty(state).to_string(),
        "held_qty": fixed(state.qty()),
        "breakeven_price": fixed(priced_ok.breakeven),
        "breakeven_basis": BASIS,
        "legs": legs,
        "stop_lines": stop_cells(&stops, priced_ok, input),
        "tp_lines": tp_cells,
        "tp_resting": tp_resting,
        "invalidation": invalidation,
        "invalidation_blank_reason": invalidation_why,
        "exit_all": exit_all(&found, &stops, &tps, input.unit),
    });
    if tp_resting.is_none() {
        out["tp_resting_blank_reason"] = blank::not_applicable("걸린 익절 줄 없음");
    }
    Ok(out)
}

/// `invalidation` (module doc): the person's close-confirmed line, the whole lot's held shares a
/// break sells, the unfilled legs it withdraws, and the latest close judged against it — or why
/// none.
fn invalidation_cell(input: &LotIn<'_>) -> (Value, Value) {
    let Some(line) = input.memory.ticket().and_then(|ticket| ticket.invalidation) else {
        return (
            Value::Null,
            blank::not_applicable("사람 무효 줄 없음 — 손절 줄만"),
        );
    };
    let unfilled = Basis::pending_of(input.state).len();
    let judged = input.memory.x_confirm().and_then(|confirm| {
        confirm.price.map(|price| {
            json!({
                "date": confirm.date.to_string(),
                "price": fixed(price),
                "broken": confirm.broken,
                "closes_before": confirm.closes_before,
            })
        })
    });
    let mut cell = json!({
        "price": fixed(line),
        "qty": fixed(input.state.qty()),
        "withdraws_legs": unfilled,
        "judged_on": "CLOSE",
        "confirm_closes": 1,
        "judged": judged,
    });
    blank::reason_nulls(&mut cell, |_| {
        blank::not_applicable(
            "아직 이 줄을 종가로 판정한 날이 없음 — 줄을 놓거나 옮긴 뒤 첫 마감 판정 전",
        )
    });
    (cell, Value::Null)
}

/// What a buy draft's `risk.lines` and `sizing.qty_at_r` are read from (module doc): the basis
/// (an add's lot, or nothing held), the draft's legs, the stop and take-profit lines over every
/// share of the basis.
pub(super) struct DraftIn<'a> {
    pub(super) market: MarketId,
    /// An add's lot as held (its held shares and its own pending legs), or nothing held.
    pub(super) held: Basis,
    /// The draft's legs, highest first.
    pub(super) legs: Vec<Line>,
    /// The stop lines over every share after the draft (highest first) — an entry's own, an
    /// add's lot's in force with the new shares on its lowest.
    pub(super) stops: Vec<Line>,
    /// The take-profit lines, nearest first.
    pub(super) tps: Vec<Line>,
    pub(super) fee: Option<FeeOf<'a>>,
    pub(super) unit: &'a Unit,
}

impl DraftIn<'_> {
    /// The draft's basis: the held one with the draft's legs pending.
    fn basis(&self) -> Basis {
        let mut basis = self.held.clone();
        basis.pending.extend(self.legs.iter().copied());
        basis
    }
}

/// `risk.lines` (module doc): the draft's legs with their notional and buy fee, every stop and
/// take-profit line's P&L, `exit_all` and the break-even price.
pub(super) fn risk_lines(input: &DraftIn<'_>) -> Value {
    let found = priced(
        input.market,
        &input.basis(),
        &input.stops,
        &input.tps,
        input.fee,
    );
    let legs: Vec<Value> = input
        .legs
        .iter()
        .map(|leg| {
            let notional = sizing::times(leg.price, leg.qty).ok();
            let fee = input
                .fee
                .and_then(|fee| fee(Side::Buy, leg.price, leg.qty).ok());
            let mut cell = json!({
                "price": fixed(leg.price),
                "qty": leg.qty.to_string(),
                "notional": notional.map(fixed),
                "fee": fee.map(fixed),
            });
            blank::reason_nulls(&mut cell, |key| match key {
                "fee" if input.fee.is_none() => refusal_blank(&no_fee()),
                _ => blank::unjudgeable(
                    format!("이 차수의 {key} 를 계산하지 못함"),
                    "주문 줄",
                    "계산 거부",
                ),
            });
            cell
        })
        .collect();
    let lines = |lines: &[Line], pnl: fn(&Priced) -> &Vec<Fixed>| -> Vec<Value> {
        lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let mut cell = Map::new();
                cell.insert("price".into(), json!(fixed(line.price)));
                cell.insert("qty".into(), json!(line.qty.to_string()));
                let value = found.as_ref().map_err(Clone::clone).and_then(|priced| {
                    pnl(priced)
                        .get(index)
                        .copied()
                        .ok_or_else(|| refused("a line without its P&L".to_string()))
                });
                put_money(&mut cell, ["pnl", "nav_bp", "r_bp"], &value, input.unit);
                Value::Object(cell)
            })
            .collect()
    };
    let mut out = json!({
        "basis": BASIS,
        "legs": legs,
        "stop_lines": lines(&input.stops, |priced| &priced.stops),
        "tp_lines": lines(&input.tps, |priced| &priced.tps),
        "exit_all": exit_all(&found, &input.stops, &input.tps, input.unit),
        "breakeven_price": found.as_ref().ok().map(|priced| fixed(priced.breakeven)),
    });
    if let Err(refusal) = &found {
        out["breakeven_price_blank_reason"] = refusal_blank(refusal);
    }
    out
}

/// The R multiples `sizing.qty_at_r` states (T2 contract: 0.5R and 1R).
pub(super) const QTY_AT_R_BP: [u32; 2] = [5_000, 10_000];

/// `n` split over `weights` in their proportion, each rounded down.
fn split(n: i64, weights: &[i64]) -> Vec<i64> {
    let all: i128 = weights.iter().map(|w| i128::from((*w).max(0))).sum();
    weights
        .iter()
        .map(|w| {
            if all <= 0 {
                0
            } else {
                i64::try_from(i128::from(n) * i128::from((*w).max(0)) / all).unwrap_or(0)
            }
        })
        .collect()
}

/// `stops` brought to `total` shares in their proportion, the lowest taking the remainder.
fn fit_stops(stops: &[Line], total: i64) -> Vec<Line> {
    let mut qty = split(
        total,
        &stops.iter().map(|line| line.qty).collect::<Vec<_>>(),
    );
    let given: i64 = qty.iter().sum();
    if let Some(last) = qty.last_mut() {
        *last += total - given;
    }
    stops
        .iter()
        .zip(qty)
        .map(|(line, qty)| Line {
            price: line.price,
            qty,
        })
        .collect()
}

/// The draft at `n` shares: its legs split in their proportion, the stop lines carrying them —
/// an entry's split in its own proportion, an add's new shares on the lot's lowest line
/// (`joined`) — and the loss every stop line filled leaves (positive a loss).
fn at_total(
    input: &DraftIn<'_>,
    n: i64,
    joined: bool,
    held_lines: i64,
) -> Result<(Vec<i64>, Fixed), Refusal> {
    let legs_qty = split(n, &input.legs.iter().map(|leg| leg.qty).collect::<Vec<_>>());
    let bought: i64 = legs_qty.iter().sum();
    let legs: Vec<Line> = input
        .legs
        .iter()
        .zip(&legs_qty)
        .map(|(leg, qty)| Line {
            price: leg.price,
            qty: *qty,
        })
        .collect();
    let stops = if joined {
        // The lot's lines in force over its own shares, the new ones on the lowest.
        let mut stops = fit_stops(&input.stops, held_lines);
        if let Some(last) = stops.last_mut() {
            last.qty += bought;
        }
        stops
    } else {
        fit_stops(&input.stops, bought)
    };
    let mut basis = input.held.clone();
    basis.pending.extend(legs);
    let zero = Fixed::new(0, 0).map_err(|error| refused(error.to_string()))?;
    if basis.held_qty <= 0 && basis.pending.iter().all(|leg| leg.qty <= 0) {
        // Nothing bought at this total: nothing lost.
        return Ok((legs_qty, zero));
    }
    let found = priced(input.market, &basis, &stops, &[], input.fee)?;
    let loss = sizing::sub(
        Fixed::new(0, found.stops_total.scale()).map_err(|error| refused(error.to_string()))?,
        found.stops_total,
    )
    .map_err(refused)?;
    Ok((legs_qty, loss))
}

/// `sizing.qty_at_r` (T2 contract, lead 10-19): for 0.5R and 1R, the most shares whose every
/// stop line filled loses at most that R × 1R (fees and tax in, [`at_total`]) split over the
/// draft's legs in their proportion, rounded down, every leg at least one whole share — or why
/// none (`total_qty_blank_reason`). `found` = the draft of weights, whether it is an add (its
/// shares join the lot's lowest line) and the lot's own line shares — or why there is none.
pub(super) fn qty_at_r(found: Result<(&DraftIn<'_>, bool, i64), &Refusal>) -> Value {
    let rows: Vec<Value> = QTY_AT_R_BP
        .iter()
        .map(|r_bp| {
            let sized = match &found {
                Ok((input, joined, held_lines)) => size_at_r(input, *r_bp, *joined, *held_lines),
                Err(refusal) => Err((*refusal).clone()),
            };
            match sized {
                Ok((total, legs, loss)) => {
                    let mut cell = Map::new();
                    cell.insert("r_bp".into(), json!(r_bp));
                    cell.insert("total_qty".into(), json!(total.to_string()));
                    cell.insert(
                        "legs_qty".into(),
                        json!(legs.iter().map(i64::to_string).collect::<Vec<_>>()),
                    );
                    cell.insert("loss_at_stops".into(), json!(fixed(loss)));
                    Value::Object(cell)
                }
                Err(refusal) => {
                    let why = refusal_blank(&refusal);
                    json!({
                        "r_bp": r_bp,
                        "total_qty": null,
                        "total_qty_blank_reason": why,
                        "legs_qty": null,
                        "legs_qty_blank_reason": why,
                        "loss_at_stops": null,
                        "loss_at_stops_blank_reason": why,
                    })
                }
            }
        })
        .collect();
    json!(rows)
}

/// The most shares at `r_bp` ([`qty_at_r`]): an exponential then a binary search over the
/// total, a step down past any rounding bump, the legs each at least one share.
fn size_at_r(
    input: &DraftIn<'_>,
    r_bp: u32,
    joined: bool,
    held_lines: i64,
) -> Result<(i64, Vec<i64>, Fixed), Refusal> {
    if input.legs.is_empty() {
        return Err((
            sizing::PRICE_REQUIRED,
            "매수 차수(가격 · 수량)가 없음 — R 로 나눌 비율이 없음".to_string(),
        ));
    }
    if input.stops.is_empty() {
        return Err((
            sizing::NO_STOP_LINE,
            "손절 줄이 없음 — 손절까지 손실을 셀 수 없음".to_string(),
        ));
    }
    let unit = input.unit.0.as_ref().map_err(Clone::clone)?;
    if unit.nav.stale {
        return Err(super::nav_stale(&unit.nav));
    }
    let budget = sizing::r_share(unit.amount, r_bp).map_err(|why| (sizing::NAV_UNKNOWN, why))?;
    let fits = |n: i64| -> Result<bool, Refusal> {
        let (_, loss) = at_total(input, n, joined, held_lines)?;
        Ok(sizing::sub(budget, loss).map_err(refused)?.raw() >= 0)
    };
    if !fits(0)? {
        return Err((
            sizing::QTY_ZERO_AT_BASIS,
            "이 로트는 지금 손절 줄까지의 손실이 이미 이 R 을 넘음 — 더 살 몫이 없음".to_string(),
        ));
    }
    // The least total that buys every leg one share: ⌊n × w ÷ W⌋ ≥ 1 ⇔ n ≥ ⌈W ÷ w⌉ for each leg.
    let all: i64 = shares(&input.legs);
    let least = input
        .legs
        .iter()
        .map(|leg| {
            if leg.qty <= 0 {
                i64::MAX
            } else {
                (all + leg.qty - 1) / leg.qty
            }
        })
        .max()
        .unwrap_or(i64::MAX);
    let mut hi = 1_i64;
    while hi < 1_000_000_000 && fits(hi)? {
        hi = hi.saturating_mul(2);
    }
    let mut lo = 0_i64;
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if fits(mid)? {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    while lo > 0 && !fits(lo)? {
        lo -= 1;
    }
    if lo < least {
        return Err((
            sizing::QTY_ZERO_AT_BASIS,
            "이 R 안에서는 차수마다 1주가 안 됨 — 차수를 줄이거나 R 을 키움".to_string(),
        ));
    }
    let (legs, loss) = at_total(input, lo, joined, held_lines)?;
    let total = legs.iter().sum();
    Ok((total, legs, loss))
}

/// The leg weights' sum (the lines' shares the draft states).
pub(super) fn shares(lines: &[Line]) -> i64 {
    lines.iter().map(|line| line.qty.max(0)).sum()
}

/// A lot's lines and basis as an add's draft starts from (its stop lines in force, its
/// take-profit lines, its held shares with their cost and its own pending legs).
pub(super) fn lot_base(
    memory: &ManageMemory,
    state: &PositionState,
    held_entry_fee: Result<Fixed, Refusal>,
) -> (Basis, Vec<Line>, Vec<Line>) {
    (
        Basis {
            held_qty: state.qty().raw(),
            held_cost: state.cost_basis(),
            held_entry_fee,
            pending: Basis::pending_of(state),
        },
        stop_lines_of(memory, state),
        tp_lines_of(memory, state),
    )
}

/// Ticket lines as the order preview echoes them (`inputs`).
pub(super) fn echo(lines: &[Line]) -> Value {
    json!(
        lines
            .iter()
            .map(|line| json!({"price": fixed(line.price), "qty": line.qty.to_string()}))
            .collect::<Vec<_>>()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(raw: i64) -> Fixed {
        Fixed::new(raw, 0).unwrap()
    }

    fn line(price: i64, qty: i64) -> Line {
        Line {
            price: px(price),
            qty,
        }
    }

    /// A KR-like schedule: 0.015 % commission both sides, 0.18 % tax on a sell, exact (scale 6).
    fn fee(side: Side, price: Fixed, qty: i64) -> Result<Fixed, String> {
        let notional = i128::from(price.raw()) * i128::from(qty);
        let ppm = if side == Side::Sell { 150 + 1_800 } else { 150 };
        let raw = i64::try_from(notional * ppm).map_err(|_| "range".to_string())?;
        Fixed::new(raw, 6).map_err(|error| error.to_string())
    }

    fn unit(nav: i64, rate_ppm: i64) -> Unit {
        let nav_amount = px(nav);
        Unit(Ok(RiskUnit {
            amount: sizing::risk_unit(nav_amount, rate_ppm).unwrap(),
            rate: crate::surface_http::symbol_plan::RiskRate {
                policy_id: "RISK_BUDGETS_V1".to_string(),
                tiers: false,
                ppm: rate_ppm,
                scope: None,
                setup_type: None,
            },
            package: "HUMAN_MANUAL@1".to_string(),
            nav: super::super::AccountNav {
                amount: nav_amount,
                as_of: None,
                source_tr: None,
                age_ns: None,
                stale: false,
                stale_why: None,
                balance: None,
            },
            currency: "KRW",
        }))
    }

    /// The break-even price is the lowest tick price at which every share of the basis sold in
    /// one fill gets the cost back — on the held shares alone, and lower once a pending leg below
    /// the price is counted bought (`HELD_AND_LEGS`).
    #[test]
    fn the_break_even_is_the_lowest_tick_that_gets_the_cost_back() {
        let fee: FeeOf<'_> = &fee;
        // 100 shares at 70,000 with 1,050 entry fee: (7,001,050) ÷ (100 × (1 − 0.00195)) =
        // 70,147.3 → the 70,200 tick (100-won grid).
        let held = Basis {
            held_qty: 100,
            held_cost: px(7_000_000),
            held_entry_fee: Ok(px(1_050)),
            pending: Vec::new(),
        };
        let found = priced(MarketId::Kr, &held, &[line(66_000, 100)], &[], Some(fee)).unwrap();
        assert_eq!(found.breakeven, px(70_200));
        let with_leg = Basis {
            pending: vec![line(68_000, 100)],
            ..held.clone()
        };
        let found = priced(
            MarketId::Kr,
            &with_leg,
            &[line(66_000, 200)],
            &[],
            Some(fee),
        )
        .unwrap();
        assert!(found.breakeven.raw() < 70_200, "{:?}", found.breakeven);
        assert_eq!(found.breakeven, px(69_200));
        // A lot just sent — its entry working, nothing held — prices its pending legs alone.
        let sent = Basis {
            held_qty: 0,
            held_cost: px(0),
            held_entry_fee: Ok(px(0)),
            pending: vec![line(70_000, 100), line(68_000, 100)],
        };
        let found = priced(MarketId::Kr, &sent, &[line(66_000, 200)], &[], Some(fee)).unwrap();
        assert!(found.stops_total.raw() < 0, "{:?}", found.stops_total);
        assert_eq!(
            found.breakeven,
            px(69_200),
            "the same shares at the same cost"
        );
    }

    /// Each line's P&L is its own fill against its part of the cost, the lowest stop line taking
    /// the remainder so every stop line filled sums to the lot's whole loss; take-profit lines
    /// covering part of the shares count their shares only.
    #[test]
    fn every_line_sells_its_own_shares_against_its_part_of_the_cost() {
        let fee: FeeOf<'_> = &fee;
        let draft =
            Basis::draft(vec![line(70_000, 10), line(69_000, 10), line(68_000, 10)]).unwrap();
        let stops = [line(67_000, 10), line(66_000, 20)];
        let tps = [line(75_000, 15)];
        let found = priced(MarketId::Kr, &draft, &stops, &tps, Some(fee)).unwrap();
        let (cost, shares) = cost_of(&draft, fee).unwrap();
        assert_eq!(shares, 30);
        let sold = |line: Line| {
            sizing::sub(
                sizing::times(line.price, line.qty).unwrap(),
                fee(Side::Sell, line.price, line.qty).unwrap(),
            )
            .unwrap()
        };
        let all_out =
            sizing::sub(sizing::add(sold(stops[0]), sold(stops[1])).unwrap(), cost).unwrap();
        assert_eq!(
            found.stops_total, all_out,
            "every stop line filled = the whole loss"
        );
        assert!(found.stops_total.raw() < 0);
        assert!(found.tps_total.raw() > 0);
        assert_eq!(found.stops.len(), 2);
    }

    /// `qty_at_r` (lead 10-19): the most shares whose every stop line filled loses at most the R,
    /// split over the legs in their proportion — 1R twice 0.5R's shares give or take a rounding,
    /// each loss inside its budget, every leg at least one share; no stop line, no 1R, a stale
    /// NAV are each the cause, never a zero.
    #[test]
    fn qty_at_r_sizes_the_ticket_to_its_r() {
        let fee: FeeOf<'_> = &fee;
        let unit = unit(100_000_000, 10_000); // 1R = 1,000,000
        let input = DraftIn {
            market: MarketId::Kr,
            held: Basis::draft(Vec::new()).unwrap(),
            legs: vec![line(70_000, 1), line(69_000, 1), line(68_000, 2)],
            stops: vec![line(67_000, 1), line(66_000, 3)],
            tps: Vec::new(),
            fee: Some(fee),
            unit: &unit,
        };
        let rows = qty_at_r(Ok((&input, false, 0)));
        let total =
            |index: usize| -> i64 { rows[index]["total_qty"].as_str().unwrap().parse().unwrap() };
        assert_eq!(rows[0]["r_bp"], 5_000);
        assert_eq!(rows[1]["r_bp"], 10_000);
        let (half, one) = (total(0), total(1));
        assert!(
            half > 0 && one >= 2 * half - 4 && one <= 2 * half + 4,
            "{half} {one}"
        );
        let legs: Vec<i64> = rows[1]["legs_qty"]
            .as_array()
            .unwrap()
            .iter()
            .map(|qty| qty.as_str().unwrap().parse().unwrap())
            .collect();
        assert_eq!(legs.iter().sum::<i64>(), one);
        assert!(legs.iter().all(|qty| *qty >= 1));
        assert!(legs[2] >= legs[0], "the 2-weight leg holds the most");
        let budget = px(1_000_000);
        let (_, loss) = at_total(&input, one, false, 0).unwrap();
        assert!(sizing::sub(budget, loss).unwrap().raw() >= 0, "{loss:?}");
        let (_, over) = at_total(&input, one + 4, false, 0).unwrap();
        assert!(sizing::sub(budget, over).unwrap().raw() < 0, "{over:?}");
        assert_eq!(blank::reasonless_nulls(&rows), Vec::<String>::new());
        let no_stop = DraftIn {
            stops: Vec::new(),
            ..input
        };
        let rows = qty_at_r(Ok((&no_stop, false, 0)));
        assert_eq!(rows[0]["total_qty"], Value::Null);
        assert_eq!(
            rows[0]["total_qty_blank_reason"]["cause"],
            sizing::NO_STOP_LINE
        );
        assert_eq!(blank::reasonless_nulls(&rows), Vec::<String>::new());
    }

    /// A leg's state (lead decisions 1–2): planned until armed, working while its order lives,
    /// withdrawn under a raised stop line by the cancel asked or the write-off recorded (even
    /// while its cancel is in flight), carried over to the next session as planned, otherwise
    /// ended.
    #[test]
    fn a_legs_state_reads_its_rung_with_why_it_ended() {
        let below = Some("LADDER_LEG_WITHDRAWN_BELOW_STOP");
        assert_eq!(leg_state(RungStatus::Planned, None, None, false), PLANNED);
        assert_eq!(leg_state(RungStatus::Working, None, None, false), WORKING);
        assert_eq!(
            leg_state(RungStatus::Working, below, None, false),
            WITHDRAWN_BELOW_STOP,
            "its cancel in flight"
        );
        assert_eq!(
            leg_state(RungStatus::Discarded, None, below, false),
            WITHDRAWN_BELOW_STOP
        );
        assert_eq!(
            leg_state(RungStatus::Reaped, below, None, false),
            WITHDRAWN_BELOW_STOP
        );
        assert_eq!(leg_state(RungStatus::Reaped, None, None, true), PLANNED);
        assert_eq!(
            leg_state(RungStatus::Reaped, Some("HUMAN_CANCEL"), None, false),
            ENDED
        );
        assert_eq!(
            leg_state(
                RungStatus::Discarded,
                None,
                Some("LADDER_LEG_WITHDRAWN_BY_PERSON"),
                false
            ),
            ENDED
        );
        assert_eq!(leg_state(RungStatus::Filled, below, None, false), FILLED);
    }

    /// `risk.lines` of a draft: every leg's notional and fee, every line's money with its NAV and
    /// R cells, `exit_all` both ways and the break-even — the same core a held lot reads; no fee
    /// schedule leaves every money cell null with that cause.
    #[test]
    fn a_drafts_risk_lines_are_the_held_lots_figures() {
        let fee: FeeOf<'_> = &fee;
        let unit = unit(100_000_000, 10_000);
        let input = DraftIn {
            market: MarketId::Kr,
            held: Basis::draft(Vec::new()).unwrap(),
            legs: vec![line(70_000, 10), line(69_000, 10)],
            stops: vec![line(67_000, 5), line(66_000, 15)],
            tps: vec![line(75_000, 10)],
            fee: Some(fee),
            unit: &unit,
        };
        let cell = risk_lines(&input);
        assert_eq!(cell["basis"], BASIS);
        assert_eq!(cell["legs"].as_array().unwrap().len(), 2);
        assert_eq!(cell["legs"][0]["notional"], "700000");
        assert!(
            cell["stop_lines"][1]["pnl"]
                .as_str()
                .unwrap()
                .starts_with('-')
        );
        assert!(cell["exit_all"]["stops"]["r_bp"].as_i64().unwrap() < 0);
        assert!(cell["exit_all"]["tps"]["pnl"].as_str().is_some());
        assert!(cell["breakeven_price"].as_str().is_some());
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
        let unpriced = DraftIn { fee: None, ..input };
        let cell = risk_lines(&unpriced);
        assert_eq!(cell["exit_all"]["stops"]["pnl"], Value::Null);
        assert_eq!(cell["breakeven_price"], Value::Null);
        assert_eq!(blank::reasonless_nulls(&cell), Vec::<String>::new());
    }
}
