//! A person's take-profit line (`HUMAN_TP`, `plan/impl/STAGE-BOUNDARIES.md` §9-3; audit #5 HIGH-2,
//! lead 6e 10-15): a line management watches on every clock call, never an order resting at the
//! broker — a resting whole-lot sell would take the broker-side backup stop's shares (§9-4) for
//! the session, and with the live execd gone the lot would hold an above-market limit and no
//! downside protection.
//!
//! On a call whose usable bid is inside the line's rest band — at or over `line − TP_ARM` (the
//! band below), the lot's whole quantity goes as one `LIMIT` `DAY` reduce at the line, actor
//! `HUMAN`, cause `HUMAN_TP` — through the gate table like any reduce (the live outbox, the
//! session, the truth, the quote, a working sell all hold it). A touch order still working on a
//! later call whose bid is under the band is cancelled (`HUMAN_TP_UNTOUCHED`) and the line is
//! watched again: it rests while the bid is near the line, never a session. A protective sell
//! cancels it first as any working reduce (gate `g17p`).
//!
//! # The rest band (lead T2.5 decisions 2026-10-18, `[U]` until measured)
//!
//! A take-profit's limit rests only while the price is near its line (owner decision 8: the
//! take-profit is placed again; audit #5 HIGH-2: the rest of the time the broker-side backup stop
//! holds the shares), and never while the price is near the stop its shares are under:
//!
//! * **`TP_ARM`** = [`TP_ARM_ATR_PPM`] (0.25) × the lot's D1 ATR14 frozen at entry
//!   (`atr_at_entry`, the ATR TP1 / TP2 are drawn on), floored on the price grid: the limit rests
//!   while the bid is at or over `line − TP_ARM` and is withdrawn below it (`*_UNTOUCHED`).
//! * **`NEAR_STOP_DISARM`** = [`NEAR_STOP_DISARM_ATR_PPM`] (0.5) × the same ATR, rounded up: the
//!   limit is withdrawn — and not placed — while the bid is at or under the nearer stop line of
//!   its shares + `NEAR_STOP_DISARM` (`HUMAN_TP_NEAR_STOP` · `TP2_NEAR_STOP`), so the shares go
//!   back to the broker-side backup stop and the protective sell at the breach is never queued
//!   behind our own order. The nearer stop line: the TP1 guard's line for TP2 (the guard's
//!   shares); for a person's line (the whole lot) the higher of the lot's stop and the guard's
//!   line. Inside both (an overlap) the stop wins.
//! * **No entry ATR** (a lot opened while the view stated none, or one on another grid): band 0,
//!   the touch rule — it rests while the bid is at or over the line and is withdrawn one tick
//!   under — and no near-stop disarm for that lot (the protective exit's own cancel-first at its
//!   trigger still frees the slot). The take-profit is never left unplaced for it.
//!
//! The band is [`tp_window`], one declaration: this watch and the desk's `sell_slot` read model
//! call it on the same lot memory, and its [`BandBasis`] (`ENTRY_ATR` · `TOUCH_FALLBACK`) is what
//! the desk shows the band stands on. The protective exit at the breach is unchanged — the
//! system's `MARKET` sell (lead decision 2).
//!
//! A touch order working while no usable bid is known is withdrawn too, fail-closed
//! (`HUMAN_TP_UNQUOTED`, safety audit #6 MED-2): the broker-side backup stop gets its shares back,
//! and the line is watched again once a bid is known. The touch order asks the lot's whole
//! quantity, so a durable lot ledger behind the lot holds it (`g20r`) and is escalated
//! (`g20x`, `LEDGER_BEHIND`) as any reduce (audit #6 MED-1).
//!
//! Not asked: an account whose venue takes no orders now, a lot not holding shares or neither
//! open nor reducing, leaving on a decided exit, a protective decision of the pair waiting — a
//! lot's protection due, or a protective sell held behind a working one (a person's command, a
//! filing's sell; audit #6 LOW-1, `PROTECT_WAITING_NS`) — a sell of the lot working, a buy of
//! the pair working (Toss refuses a sell beside one), its touch order refused this session for
//! what would refuse it again, or refused for what clears by itself within its doubling wait
//! (audit #6 LOW-3, the protective re-issue's), the line outside the session's daily limits.
//!
//! **TP2 is no line this watch sells at** (`plan/impl/FLOW-1018.md` §1-7 '구현 10-18 — 프로필',
//! 정민님 2026-10-18 'TP2 자동 절반 매도는 저항대 판단으로 대체'): TP2 stays drawn and recorded, and
//! every strong band over the lot — TP2's included — is the strong-band judgment's
//! (`manage/profile.rs`, exit `x11`/`x12`: a swing lot's unclear verdict sells the TP1 guard's
//! shares, bound to the guard). The codes of the touch order it once sent (`PM_TP2_TAKE_PROFIT`,
//! `TP2_*`) stay readable for the rows an earlier binary wrote.

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::Price;
use stock_position::{ExitReason, PositionPhase, RungKind, RungStatus};
use stock_runtime::event::EventId;

use super::super::{
    BP, CancelReason, Cause, InstrumentGates, Judge, LEG_ARMING_BAND_BP, ManageError, ManageGates,
    ManagedLot, QuoteState, Work, gates_of, tape_error, want_cancel,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::request::{SellClass, SellOrigin, SellRequest};

/// `[U]` `TP_ARM` (module doc, "The rest band"): a take-profit's limit rests while the bid is at
/// or over `line − TP_ARM`, `TP_ARM` = this share of the lot's D1 ATR14 at entry, parts per
/// million (0.25), floored on the price grid. Until measured (lead T2.5 decision 2026-10-18).
pub const TP_ARM_ATR_PPM: i64 = 250_000;

/// `[U]` `NEAR_STOP_DISARM` (module doc, "The rest band"): a take-profit's limit is withdrawn,
/// and not placed, while the bid is at or under the nearer stop line of its shares +
/// `NEAR_STOP_DISARM`, this share of the lot's D1 ATR14 at entry, parts per million (0.5),
/// rounded up. The desk's near-stop alert reads it through `sell_slot`, never a copy.
pub const NEAR_STOP_DISARM_ATR_PPM: i64 = 500_000;

/// What a take-profit's rest band stands on (module doc, "The rest band").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandBasis {
    /// The lot's D1 ATR14 frozen at entry: `TP_ARM` under the line, `NEAR_STOP_DISARM` over the
    /// stop.
    EntryAtr,
    /// No entry ATR on the line's grid: band 0, the touch rule, no near-stop disarm.
    TouchFallback,
}

impl BandBasis {
    /// The contract's word.
    pub const fn code(self) -> &'static str {
        match self {
            BandBasis::EntryAtr => "ENTRY_ATR",
            BandBasis::TouchFallback => "TOUCH_FALLBACK",
        }
    }
}

/// Where a take-profit's limit may rest ([`tp_window`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TpWindow {
    /// It rests while the usable bid is at or over this: `line − TP_ARM`, the line itself on the
    /// touch fallback.
    pub rest_from: Price,
    /// It is withdrawn, and not placed, while the bid is at or under this: the nearer stop line +
    /// `NEAR_STOP_DISARM`; `None` on the touch fallback, or without a stop on the line's grid.
    pub near_stop: Option<Price>,
    /// What the band stands on.
    pub basis: BandBasis,
}

impl TpWindow {
    /// Whether `bid` is near the stop (at or under [`TpWindow::near_stop`], on its grid).
    pub fn near(&self, bid: Price) -> bool {
        self.near_stop
            .is_some_and(|near| near.scale() == bid.scale() && bid.raw() <= near.raw())
    }

    /// Whether `bid` is under the band ([`TpWindow::rest_from`], on its grid; another grid is
    /// under it — nothing rests on a bid it cannot compare).
    pub fn under(&self, bid: Price) -> bool {
        self.rest_from.scale() != bid.scale() || bid.raw() < self.rest_from.raw()
    }
}

/// `atr × ppm / 10⁶` on the ATR's grid — floored, or rounded up (`up`).
fn atr_share(atr: Price, ppm: i64, up: bool) -> Option<i128> {
    let scaled = i128::from(atr.raw()).checked_mul(i128::from(ppm))?;
    Some(if up {
        (scaled + 999_999).div_euclid(1_000_000)
    } else {
        scaled.div_euclid(1_000_000)
    })
}

/// The near-stop price of the stop line `stop` (module doc, "The rest band"): `stop +
/// ⌈NEAR_STOP_DISARM_ATR_PPM × atr / 10⁶⌉` on the lot's D1 ATR14 at entry `atr`; `None` without
/// an entry ATR on the stop's grid (the touch fallback disarms nothing). The desk's near-stop
/// alert reads this through `sell_slot`.
pub fn near_stop_price(stop: Price, atr: Option<Price>) -> Option<Price> {
    let atr = atr.filter(|atr| atr.scale() == stop.scale() && atr.raw() > 0)?;
    let disarm = atr_share(atr, NEAR_STOP_DISARM_ATR_PPM, true)?;
    let raw = i64::try_from(i128::from(stop.raw()) + disarm).ok()?;
    Price::new(raw, stop.scale()).ok()
}

/// The rest band of a take-profit at `line` whose shares' nearer stop line is `stop`, on the lot's
/// D1 ATR14 at entry `atr` (module doc, "The rest band"): the band on the entry ATR when it is on
/// the line's grid and positive, else band 0 — the touch rule, no near-stop disarm. Never `None`:
/// a take-profit always has a band.
pub fn tp_window(line: Price, stop: Option<Price>, atr: Option<Price>) -> TpWindow {
    let touch = TpWindow {
        rest_from: line,
        near_stop: None,
        basis: BandBasis::TouchFallback,
    };
    let Some(atr) = atr.filter(|atr| atr.scale() == line.scale() && atr.raw() > 0) else {
        return touch;
    };
    let rest_from = atr_share(atr, TP_ARM_ATR_PPM, false)
        .and_then(|arm| i64::try_from(i128::from(line.raw()) - arm).ok())
        .filter(|raw| *raw > 0)
        .and_then(|raw| Price::new(raw, line.scale()).ok());
    let Some(rest_from) = rest_from else {
        return touch;
    };
    let near_stop = stop
        .filter(|stop| stop.scale() == line.scale())
        .and_then(|stop| near_stop_price(stop, Some(atr)));
    TpWindow {
        rest_from,
        near_stop,
        basis: BandBasis::EntryAtr,
    }
}

/// The nearer stop line under a take-profit's shares (module doc, "The rest band"): the guard's
/// `line` for TP2 (`guarded`); for a person's line the higher of the lot's `stop` and the guard's,
/// on one grid (the lot's stop when they share none).
pub fn nearer_stop(guarded: bool, stop: Option<Price>, guard: Option<Price>) -> Option<Price> {
    if guarded {
        return guard;
    }
    match (stop, guard) {
        (Some(stop), Some(guard)) if stop.scale() == guard.scale() && guard.raw() > stop.raw() => {
            Some(guard)
        }
        (Some(stop), _) => Some(stop),
        (None, guard) => guard,
    }
}

/// Whether the price came to one of the person's planned legs of `lot` (owner ticket design
/// 2026-10-19, `TicketLines::legs`): `bid` within [`LEG_ARMING_BAND_BP`] above it over the lot's
/// stop, or under it — the leg would rest or go now, and the pair's one side at a time is the
/// person's leg's. The system's own legs never take a person's sell away (gate `g17h`: they wait
/// for it).
fn leg_near(lot: &ManagedLot, bid: Price) -> bool {
    let stop = lot.state.stop().map_or(0, |stop| stop.raw());
    let Some(ticket) = lot.memory.ticket() else {
        return false;
    };
    lot.state.ladder().rungs().iter().any(|rung| {
        let trigger = rung.trigger_price();
        rung.kind() == RungKind::Ladder
            && rung.status() == RungStatus::Planned
            && ticket.legs.contains_key(rung.id().as_str())
            && trigger.scale() == bid.scale()
            && trigger.raw() > stop
            && i128::from(bid.raw()) * i128::from(BP)
                <= i128::from(trigger.raw()) * i128::from(BP + LEG_ARMING_BAND_BP)
    })
}

/// The clock's watch of `lot`'s take-profit line at `now` — a person's (module doc: TP2 is the
/// strong-band judgment's).
pub(in crate::composition::manage) fn tp_watch_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    watch(work, lot, gates, (session, now, calendar))
}

/// A person's line's watch (module doc): the lot's shares, actor `HUMAN`, cause `HUMAN_TP`.
fn watch(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    (session, now, calendar): (Option<SessionState>, i64, &dyn MarketCalendar),
) -> Result<(), ManageError> {
    let Some(line) = lot.memory.human_tp.as_ref().map(|tp| tp.line) else {
        return Ok(());
    };
    let account = gates_of(gates, lot)?;
    let instrument = account
        .instruments
        .get(lot.instrument())
        .copied()
        .unwrap_or(InstrumentGates::UNKNOWN);
    let bid = match (instrument.quote, instrument.book) {
        (QuoteState::Usable, Some(book)) if book.bid().scale() == line.scale() => Some(book.bid()),
        _ => None,
    };
    // The rest band (module doc): on the lot's entry ATR, else the touch rule; the nearer stop
    // line under the lot's shares — the higher of its stop (a person's highest stop line in force,
    // owner ticket design 2026-10-19) and the guard's line.
    let stop_line = nearer_stop(
        false,
        super::super::highest_stop_line(&lot.memory, &lot.state),
        lot.state.tp1_guard().map(|guard| guard.line()),
    );
    let window = tp_window(line, stop_line, lot.memory.atr_at_entry);
    let touching = lot
        .memory
        .exits
        .iter()
        .find(|(_, ticket)| ticket.cause == Cause::HumanTp && ticket.order.working())
        .map(|(intent, _)| intent.clone());
    // Owner ticket design 2026-10-19 (lead decision 3): a ticket's take-profit lines are resting
    // `LIMIT` sells — on Shadow and paper the nearest rests whatever the bid, under the one-sell
    // rule; on a live account (the broker-side backup stop's venue) audit #5 HIGH-2's band holds:
    // it rests only inside `TP_ARM` of the price. The single line of the older form (`tp_line`,
    // `TP_LINE`) keeps that band on every venue. Near the stop it is withdrawn everywhere.
    let single = lot
        .memory
        .ticket()
        .is_none_or(|ticket| ticket.tps.is_empty());
    let banded = account.live_caps.is_some() || single;
    if let Some(intent) = touching {
        match bid {
            None => want_cancel(work, lot, &intent, CancelReason::HumanTpUnquoted)?,
            // Near the stop wins over the band: the shares go back to the backup stop.
            Some(bid) if window.near(bid) => {
                want_cancel(work, lot, &intent, CancelReason::HumanTpNearStop)?;
            }
            // Owner ticket design 2026-10-19: one side of the pair at a time — the take-profit
            // yields to the lot's leg the price came to (g17h holds a buy beside a person's
            // resting sell), so the leg goes.
            Some(bid) if leg_near(lot, bid) => {
                want_cancel(work, lot, &intent, CancelReason::HumanTpYieldsToLeg)?;
            }
            Some(bid) if banded && window.under(bid) => {
                want_cancel(work, lot, &intent, CancelReason::HumanTpUntouched)?;
            }
            Some(_) => {}
        }
        return Ok(());
    }
    let Some(bid) = bid else {
        return Ok(());
    };
    if !account.order_capable
        || (banded && window.under(bid))
        || window.near(bid)
        || lot.memory.contradicted
        || lot.memory.x_exit.is_some()
        || work.protection_waiting(lot, now)
        || lot.state.qty().raw() <= 0
        || !matches!(
            lot.state.phase(),
            PositionPhase::Open | PositionPhase::Reducing
        )
        || lot
            .memory
            .exits
            .values()
            .any(|ticket| ticket.order.working())
        || work.buy_working(lot)
        || leg_near(lot, bid)
    {
        return Ok(());
    }
    let judge = Judge::new(account, lot, session, now, calendar);
    let context = judge.context();
    // Its touch order's wait: refused this session (`refused_on`), or not before `retry_at`.
    let waits = lot.memory.human_tp.as_ref().is_some_and(|tp| {
        tp.refused_on == Some(context.date) || tp.retry_at_ns.is_some_and(|at| now < at)
    });
    if waits {
        return Ok(());
    }
    // The nearest line's shares (owner ticket design 2026-10-19), the lot's with the single line.
    let qty = super::super::tp_touch_qty(lot);
    if let Ok(band) = instrument.price_band
        && band.upper.scale() == line.scale()
        && (line.raw() > band.upper.raw() || line.raw() < band.lower.raw())
    {
        return Ok(());
    }
    let under = Under {
        gates,
        account,
        instrument: &instrument,
        session,
        calendar,
        now,
        manage_ok: judge.session_ok,
        matching_ok: judge.matching_ok,
        context,
    };
    let sell = Sell {
        request: SellRequest {
            cause: Cause::HumanTp,
            class: SellClass::Reduce,
            human: false,
            // The shares, stated (the lot's): a durable ledger behind them waits at `g20r` and
            // escalates at `g20x` instead of reaching the sell (safety audit #6 MED-1).
            qty: Some(qty),
            origin: SellOrigin::Decided,
        },
        reason: ExitReason::TakeProfit,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts: vec![
            EventId::new(format!("human_tp:{}@{now}", lot.lot_id.as_str())).map_err(tape_error)?,
        ],
        source_seq: 0,
        details: Vec::new(),
        issuer: Issuer::HumanTp(line),
    };
    let judgment = work.judgment;
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
