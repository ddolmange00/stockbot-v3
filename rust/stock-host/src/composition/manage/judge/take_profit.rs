//! A person's take-profit line (`HUMAN_TP`, `plan/impl/STAGE-BOUNDARIES.md` §9-3; audit #5 HIGH-2,
//! lead 6e 10-15): a line management watches on every clock call, never an order resting at the
//! broker — a resting whole-lot sell would take the broker-side backup stop's shares (§9-4) for
//! the session, and with the live execd gone the lot would hold an above-market limit and no
//! downside protection.
//!
//! On a call whose usable bid is at or over the line, the lot's whole quantity goes as one `LIMIT`
//! `DAY` reduce at the line, actor `HUMAN`, cause `HUMAN_TP` — through the gate table like any
//! reduce (the live outbox, the session, the truth, the quote, a working sell all hold it). A
//! touch order still working on a later call whose bid is under the line is cancelled
//! (`HUMAN_TP_UNTOUCHED`) and the line is watched again: it rests while the bid touches the line,
//! never a session. A protective sell cancels it first as any working reduce (gate `g17p`).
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
//! **TP2** (`plan/impl/FLOW-1018.md` §1-7, lead T1.7 decision: one lot, the TP1 guard) is watched
//! the same way once the lot's guard is set (`pm.tp1` `Guarded`): a usable bid at or over TP2
//! sends the guard's shares — not the lot's — as one `LIMIT` `DAY` reduce at TP2, actor `AUTO`,
//! cause `PM_TP2_TAKE_PROFIT`, bound to the guard (`emit_exit`: its fills leave the guard, a
//! partial one leaves the rest guarded); withdrawn when the bid leaves TP2 (`TP2_UNTOUCHED`) or is
//! unknown (`TP2_UNQUOTED`). TP2 and the guard's stop are one sale of the same shares — whichever
//! comes first; one sale at a time (a working sell, a person's take-profit order among them,
//! holds TP2). Its refusals are kept as a person's line keeps them (`TpMemory`).

use stock_data::calendar::{MarketCalendar, SessionState};
use stock_domain::numeric::{Price, Qty};
use stock_position::{ExitReason, PositionPhase};
use stock_runtime::event::EventId;

use super::super::{
    CancelReason, Cause, InstrumentGates, Judge, ManageError, ManageGates, ManagedLot, QuoteState,
    Work, gates_of, tape_error, want_cancel,
};
use super::effect::{self, Feed, Issuer, Sell, Under};
use super::request::{SellClass, SellOrigin, SellRequest};

/// Which line the watch is of (module doc).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Watched {
    /// A person's take-profit line: the lot's shares, actor `HUMAN`.
    Person,
    /// TP2: the TP1 guard's shares, actor `AUTO`.
    Tp2,
}

impl Watched {
    const fn cause(self) -> Cause {
        match self {
            Watched::Person => Cause::HumanTp,
            Watched::Tp2 => Cause::Tp2TakeProfit,
        }
    }

    const fn untouched(self) -> CancelReason {
        match self {
            Watched::Person => CancelReason::HumanTpUntouched,
            Watched::Tp2 => CancelReason::Tp2Untouched,
        }
    }

    const fn unquoted(self) -> CancelReason {
        match self {
            Watched::Person => CancelReason::HumanTpUnquoted,
            Watched::Tp2 => CancelReason::Tp2Unquoted,
        }
    }

    /// The line, while it is watched: a person's set line; TP2 once the guard is set.
    fn line(self, lot: &ManagedLot) -> Option<Price> {
        match self {
            Watched::Person => lot.memory.human_tp.as_ref().map(|tp| tp.line),
            Watched::Tp2 => lot
                .memory
                .tp
                .as_ref()
                .filter(|tp| tp.state == "Guarded" && lot.state.tp1_guard().is_some())
                .and_then(|tp| tp.tp2),
        }
    }

    /// Its touch order's wait: refused this session (`refused_on`), or not before `retry_at`.
    fn waits(self, lot: &ManagedLot, date: chrono::NaiveDate, now: i64) -> bool {
        match self {
            Watched::Person => lot.memory.human_tp.as_ref().is_some_and(|tp| {
                tp.refused_on == Some(date) || tp.retry_at_ns.is_some_and(|at| now < at)
            }),
            Watched::Tp2 => lot.memory.tp.as_ref().is_some_and(|tp| {
                tp.tp2_refused_on == Some(date) || tp.tp2_retry_at_ns.is_some_and(|at| now < at)
            }),
        }
    }

    /// The touch order's shares: the lot's whole quantity, or the guard's.
    fn qty(self, lot: &ManagedLot) -> Option<Qty> {
        match self {
            Watched::Person => Some(lot.state.qty()),
            Watched::Tp2 => lot.state.tp1_guard().map(|guard| guard.qty()),
        }
    }

    const fn issuer(self, line: Price) -> Issuer {
        match self {
            Watched::Person => Issuer::HumanTp(line),
            Watched::Tp2 => Issuer::Tp2(line),
        }
    }

    const fn tag(self) -> &'static str {
        match self {
            Watched::Person => "human_tp",
            Watched::Tp2 => "tp2",
        }
    }
}

/// The clock's watch of `lot`'s take-profit lines at `now` — a person's, then TP2 (module doc).
pub(in crate::composition::manage) fn tp_watch_tick(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    session: Option<SessionState>,
    now: i64,
    calendar: &dyn MarketCalendar,
) -> Result<(), ManageError> {
    watch(work, lot, gates, (session, now, calendar), Watched::Person)?;
    watch(work, lot, gates, (session, now, calendar), Watched::Tp2)
}

/// One line's watch (module doc).
fn watch(
    work: &mut Work<'_>,
    lot: &mut ManagedLot,
    gates: &ManageGates,
    (session, now, calendar): (Option<SessionState>, i64, &dyn MarketCalendar),
    watched: Watched,
) -> Result<(), ManageError> {
    let Some(line) = watched.line(lot) else {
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
    let touching = lot
        .memory
        .exits
        .iter()
        .find(|(_, ticket)| ticket.cause == watched.cause() && ticket.order.working())
        .map(|(intent, _)| intent.clone());
    if let Some(intent) = touching {
        match bid {
            None => want_cancel(work, lot, &intent, watched.unquoted())?,
            Some(bid) if bid.raw() < line.raw() => {
                want_cancel(work, lot, &intent, watched.untouched())?;
            }
            Some(_) => {}
        }
        return Ok(());
    }
    let Some(bid) = bid else {
        return Ok(());
    };
    if !account.order_capable
        || bid.raw() < line.raw()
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
    {
        return Ok(());
    }
    let judge = Judge::new(account, lot, session, now, calendar);
    let context = judge.context();
    if watched.waits(lot, context.date, now) {
        return Ok(());
    }
    let Some(qty) = watched.qty(lot) else {
        return Ok(());
    };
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
            cause: watched.cause(),
            class: SellClass::Reduce,
            human: false,
            // The shares, stated (the lot's, or the guard's): a durable ledger behind them waits
            // at `g20r` and escalates at `g20x` instead of reaching the sell (safety audit #6
            // MED-1).
            qty: Some(qty),
            origin: SellOrigin::Decided,
        },
        reason: ExitReason::TakeProfit,
        feed: Feed::None,
        early: false,
        price: None,
        structure_low: None,
        facts: vec![
            EventId::new(format!("{}:{}@{now}", watched.tag(), lot.lot_id.as_str()))
                .map_err(tape_error)?,
        ],
        source_seq: 0,
        details: Vec::new(),
        issuer: watched.issuer(line),
    };
    let judgment = work.judgment;
    effect::sell(work, lot, judgment, &sell, &under).map(|_| ())
}
