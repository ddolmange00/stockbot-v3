//! `reduce_position` — the one entry point.
//!
//! ```text
//! check_state_wellformed        the incoming ledger is sound
//!   -> ordering gate            duplicate / out-of-order events are refused
//!   -> mechanical transition    book, stop, plan, reservation, kill, clock
//!   -> policy.reduce            discretionary: stop and phase only
//!   -> check_policy_scope       the policy stayed in its half
//!   -> check_invariants         the seven rules hold on the finished result
//! ```
//!
//! The order matters. The mechanical step runs first so a policy sees the
//! post-fill book rather than a stale one, and the invariants run last so a
//! policy cannot slip past them by being clever about ordering. Every gate is
//! a `match` inside the reducer, never an `if` the caller is trusted to write
//! (`.claude/rules/architecture.md` "게이트를 reducer 안 match 로").
//!
//! # Cancellation is not cancellation until the broker says so
//!
//! Asking to cancel moves a rung to [`RungStatus::CancelPending`] and emits a
//! [`PositionIntent::ReapRung`]. Nothing is released and nothing is terminal:
//! more fills may still arrive, a refusal puts the rung back to `Working`, and
//! only [`PositionEvent::CancelAck`] reaps the rung and returns its remainder
//! (owner decision 1, GPT-REPLY-8c-0002; GPT-AUTO-CHECK-8c-0002 P0-1).
//!
//! # Attribution is by order id
//!
//! Fills, cancels and reconciled allocations name an [`OrderId`], and the
//! reducer resolves it against every book this position sends orders into —
//! the planned ladder and the entry order on the buy side, the exit registry
//! on the sell side. An id in none of them is
//! [`PositionError::UnattributedFill`], never a guess from the balance
//! difference (`STRATEGY.md` §14), and a replayed [`FillId`] is
//! [`PositionError::DuplicateFill`], which leaves quantity and capital exactly
//! where they were.
//!
//! # The phase follows the orders
//!
//! `REDUCING` and `EXITING` say an order is working. They are entered when the
//! reduce or exit is emitted and again when its order is registered, and
//! settled from the registry the moment one of its orders stops working —
//! filled out, or cancelled down to nothing live (`settled_phase`); a
//! part-fill leaves them where they are. Reconciliation settles them by the
//! same rule (`reconciled_phase`).
//!
//! # Leaving the lot withdraws its buys
//!
//! A full exit — requested, the policy's, or the clock's fallback — also asks
//! every working buy to cancel, and a sell that empties the lot while a buy is
//! still live keeps the lot open until that buy is gone (`reap_working_buys`).
//! A buy left working would otherwise fill after the lot sold out.

use stock_data::quant::limit_reaper::ReapTrigger;
use stock_data::quant::risk_sizer::NoEntryReason;
use stock_data::tick::round_to_market_tick;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};

use std::collections::BTreeSet;

use crate::capital::SagaState;
use crate::error::{Invariant, PositionError};
use crate::event::{BrokerTruth, ExitReason, PositionEvent, ReconciledOrder, RevisedLeg};
use crate::fill::{FillFacts, FillLedger, FillVerdict};
use crate::intent::{PositionIntent, Purpose, ReasonCode, Side, Transition};
use crate::policy::{PolicyContext, PositionPolicy};
use crate::safety::{check_invariants_restating, check_policy_scope, check_state_wellformed};
use crate::state::{
    BasisRebase, ExitOrder, FillId, KillState, LadderRung, LotOrigin, OrderId, OrderProgress,
    PlannedLadder, PositionPhase, PositionState, QtyFactor, RebaseCorrection, RebaseStatus, RungId,
    RungKind, RungStatus, Sleeve, Tp1Guard, ceil_div, checked_mul_qty_price,
};
use stock_domain::time::OrderingKey;

/// Applies one event to one position.
///
/// The argument order is `IMP-40` §16's (`state, event, context, policy`); the
/// return type is `IMP-CODE-RULES` §4's `Transition`, per the lead decision in
/// `plan/S8.md` §D.
///
/// # Errors
///
/// Every refusal leaves the caller's state untouched, which is what makes a
/// duplicate delivery safe: [`PositionError::NonMonotonicEvent`] or
/// [`PositionError::DuplicateFill`] and nothing else happens.
pub fn reduce_position(
    state: &PositionState,
    event: &PositionEvent,
    ctx: &PolicyContext,
    policy: &dyn PositionPolicy,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    check_state_wellformed(state)?;

    if event.ordering() <= state.last_event_seq() {
        return Err(PositionError::NonMonotonicEvent {
            got: event.ordering().stable_id.clone(),
            last: state.last_event_seq().stable_id.clone(),
        });
    }

    let (base, mut intents, mechanical_reason) = apply_mechanical(state, event, ctx)?;

    let proposed = policy.reduce(&base, event, ctx)?;
    check_policy_scope(&base, &proposed.next)?;

    let reason = if proposed.reason == ReasonCode::NoChange {
        mechanical_reason
    } else {
        proposed.reason
    };
    intents.extend(proposed.intents);

    let mut next = proposed.next.with_seq(event.ordering().clone());
    if emits_full_exit(&intents) {
        let (reaped, reaps) = reap_working_buys(&next)?;
        next = reaped;
        intents.extend(reaps);
    }
    let next = settle_guard(state, prune_unknown_buys(settle_protection(next), event))?;
    let rearmed = match event {
        PositionEvent::RungRearmed { tranche_idx, .. } => Some(*tranche_idx),
        _ => None,
    };
    // Owner-decision 9: a person's add moves the 1R — up by its request when laid, down by its
    // unbought remainder when its order ends — and nothing else does.
    let budget = state.initial_risk_1r();
    let mut settled = budget
        .raw()
        .checked_add(state.human_budget_delta(&next)?)
        .ok_or(PositionError::Overflow("position.human_budget"))?;
    // FIX-1025 A10: the broker's book is the lot's, and the 1R takes the risk it carries over
    // the budget — exactly that, never less than the budget was.
    let restated = matches!(event, PositionEvent::BrokerRestated { .. });
    if restated {
        settled = settled.max(next.total_committed_risk()?.raw());
    }
    let next = if settled == next.initial_risk_1r().raw() {
        next
    } else {
        next.with_initial_risk_1r(Money::new(settled, budget.scale())?)
    };
    check_invariants_restating(state, &next, &intents, rearmed, restated)?;

    Ok(Transition {
        next,
        intents,
        reason,
    })
}

/// Whether a transition sends the whole lot out: a sell for `EXIT` or
/// `PROTECTIVE_EXIT`, from the reducer, the clock's fallback or the policy.
fn emits_full_exit(intents: &[PositionIntent]) -> bool {
    intents.iter().any(|intent| {
        matches!(
            intent,
            PositionIntent::OrderIntent {
                side: Side::Sell,
                purpose: Purpose::Exit | Purpose::ProtectiveExit,
                ..
            }
        )
    })
}

/// Asks every buy this lot still has working — each `WORKING` rung, and a
/// `WORKING` entry order — to cancel.
///
/// Requested, not done: each goes to `CANCEL_PENDING` and nothing is released
/// until the broker acknowledges (owner decision 1). A buy whose cancel is
/// already in flight is not asked twice.
///
/// Several callers, one reason: the plan the buy was part of is over, so the
/// trigger is always [`ReapTrigger::PlanInvalidated`].
///
/// * A kill stops new risk (`IMP-40` §17) — and a cancel the broker refuses
///   while the kill holds is asked again ([`on_cancel_rejected`]).
/// * A full exit leaves the lot, and a buy still working under it is the plan
///   `STRATEGY.md` §5-2 says to withdraw ("plan_stop 이탈 = 미체결 leg 즉시
///   회수"): left alone, it can fill after the lot has sold out. That covers
///   every full exit ([`reduce_position`]'s tail) and an exit request on a lot
///   that holds nothing yet, where the cancel is all leaving means.
/// * A sell that empties the lot while a buy is still live asks it to stop
///   rather than closing over it.
fn reap_working_buys(
    state: &PositionState,
) -> Result<(PositionState, Vec<PositionIntent>), PositionError> {
    let trigger = ReapTrigger::PlanInvalidated;
    let working: Vec<usize> = state.ladder().open().map(|(index, _)| index).collect();

    let mut ladder = state.ladder().clone();
    let mut intents = Vec::with_capacity(working.len() + 1);
    for index in working {
        let rung = ladder
            .rung(index)
            .ok_or(PositionError::CorruptState("rung vanished from the plan"))?
            .clone();
        ladder = ladder.replace(index, rung.with_status(RungStatus::CancelPending))?;
        intents.push(PositionIntent::ReapRung {
            rung: rung.id().clone(),
            trigger,
        });
    }
    let mut next = state.with_ladder(ladder);
    if let Some(entry) = state.entry()
        && entry.status() == RungStatus::Working
    {
        intents.push(PositionIntent::CancelEntry {
            order_id: entry.order_id().clone(),
            trigger,
        });
        next = next.with_entry(entry.with_status(RungStatus::CancelPending));
    }
    Ok((next, intents))
}

/// FLOW-1018 §1-7: the TP1 guard after an event ([`Tp1Guard`]) — the shares its bound sale sold
/// leave it (counted on the order's own `filled`, a named fill or a reconciliation alike); any
/// other change of the lot's quantity takes the structural shares first, so it keeps
/// `min(qty, held)`; the bound sale no longer working unbinds; none left, or the lot done, ends it.
fn settle_guard(prev: &PositionState, next: PositionState) -> Result<PositionState, PositionError> {
    let Some(guard) = next.tp1_guard().cloned() else {
        return Ok(next);
    };
    let filled = |state: &PositionState, id: &OrderId| {
        state
            .exit_orders()
            .get(id)
            .map_or(0, |sale| sale.filled().raw())
    };
    let sold = guard.order().map_or(0, |id| {
        filled(&next, id).saturating_sub(filled(prev, id)).max(0)
    });
    let kept = guard.qty().raw().saturating_sub(sold).min(next.qty().raw());
    if kept <= 0 || next.phase().is_terminal() {
        return Ok(next.with_tp1_guard(None));
    }
    let order = guard
        .order()
        .filter(|id| {
            next.exit_orders()
                .get(*id)
                .is_some_and(|sale| sale.outstanding_raw() > 0)
        })
        .cloned();
    let guard = Tp1Guard::new(Qty::new(kept, 0)?, guard.line(), order)?;
    Ok(next.with_tp1_guard(Some(guard)))
}

/// A full exit in force is the protective action, so no `PM_PROTECTION`
/// deadline survives it — whoever emitted the exit.
///
/// [`on_exit_requested`] and the clock's own fallback always cleared the
/// deadline with the exit they sent. The policy's ③ did not: a policy may not
/// touch the deadline at all ([`check_policy_scope`]), and nothing cleared it
/// on the policy's behalf, so the clock then found it armed and sent a second
/// full exit on top of the first. One rule at the end of every transition
/// covers every way into `EXITING` — the policy, a reconciliation, a human —
/// and a breach tick that arrives while the exit is working can no longer arm
/// a deadline the clock would answer with another exit.
fn settle_protection(next: PositionState) -> PositionState {
    if next.phase() == PositionPhase::Exiting && next.protection_due_ns().is_some() {
        next.with_protection_due(None)
    } else {
        next
    }
}

// ── mechanical transition ────────────────────────────────────────────────────

type Mechanical = (PositionState, Vec<PositionIntent>, ReasonCode);

fn apply_mechanical(
    state: &PositionState,
    event: &PositionEvent,
    ctx: &PolicyContext,
) -> Result<Mechanical, PositionError> {
    match event {
        PositionEvent::Clock { now_ns, .. } => on_clock(state, *now_ns),
        PositionEvent::MarketData { last, .. } => on_market_data(state, *last, ctx),
        PositionEvent::CorporateAction {
            ordering,
            action_id,
            revision,
            ex_date,
            qty_num,
            qty_den,
        } => on_corporate_action(
            state,
            action_id,
            *revision,
            *ex_date,
            QtyFactor::new(*qty_num, *qty_den)?,
            ordering,
        ),
        PositionEvent::BrokerRestated {
            qty, cost_basis, ..
        } => on_broker_restated(state, *qty, *cost_basis),
        PositionEvent::Kill { engaged, .. } => on_kill(state, *engaged),
        PositionEvent::StopUpdateRequested { new_stop, .. } => on_stop_update(state, *new_stop),
        PositionEvent::AddRequested {
            tranche_idx,
            order_id,
            max_qty,
            ..
        } => on_add_requested(state, *tranche_idx, order_id, *max_qty),
        PositionEvent::PyramidRequested {
            rung_id,
            limit,
            qty,
            order_id,
            ..
        } => on_pyramid_requested(state, rung_id, *limit, *qty, order_id, ctx.tick_market()),
        PositionEvent::HumanAddRequested {
            rung_id,
            limit,
            qty,
            order_id,
            ..
        } => on_human_add_requested(state, rung_id, *limit, *qty, order_id),
        PositionEvent::AbsorbAddRequested {
            rung_id,
            limit,
            qty,
            order_id,
            grant,
            ..
        } => on_absorb_add_requested(state, rung_id, (*limit, *qty), order_id, grant),
        PositionEvent::CancelRequested { order_id, .. } => {
            on_cancel_requested(state, order_id, ReapTrigger::PlanInvalidated)
        }
        PositionEvent::RungDiscarded { tranche_idx, .. } => on_rung_discarded(state, *tranche_idx),
        PositionEvent::RungRearmed { tranche_idx, .. } => on_rung_rearmed(state, *tranche_idx),
        PositionEvent::LadderRevised {
            scenario_revision_link,
            legs,
            ..
        } => on_ladder_revised(state, scenario_revision_link, legs),
        PositionEvent::HumanLegsPlanned { legs, .. } => on_human_legs_planned(state, legs),
        PositionEvent::ExitRequested { reason, .. } => on_exit_requested(state, *reason),
        PositionEvent::Tp1GuardSet {
            qty, line, link, ..
        } => on_tp1_guard_set(state, *qty, *line, link),
        PositionEvent::Tp1GuardOrder { order_id, .. } => on_tp1_guard_order(state, order_id),
        PositionEvent::SleeveChangeRequested { to, .. } => on_sleeve_change(state, *to, ctx),
        PositionEvent::ExitOrderSubmitted {
            order_id,
            qty,
            purpose,
            ..
        } => on_exit_order_submitted(state, order_id, *qty, *purpose),
        PositionEvent::ExitOrderCancelled {
            order_id,
            cancelled_qty,
            ..
        } => on_exit_order_cancelled(state, order_id, *cancelled_qty),
        PositionEvent::Fill {
            fill_id,
            order_id,
            side,
            qty,
            price,
            ..
        } => on_fill(
            state,
            fill_id,
            order_id,
            *side,
            (*qty, None),
            *price,
            ctx.tick_market(),
        ),
        PositionEvent::PartialFill {
            fill_id,
            order_id,
            side,
            filled_qty,
            remaining_qty,
            price,
            ..
        } => on_fill(
            state,
            fill_id,
            order_id,
            *side,
            (*filled_qty, Some(*remaining_qty)),
            *price,
            ctx.tick_market(),
        ),
        PositionEvent::CancelAck {
            order_id,
            released_qty,
            ..
        } => on_cancel_ack(state, order_id, *released_qty),
        PositionEvent::CancelRejected { order_id, .. } => on_cancel_rejected(state, order_id),
        PositionEvent::LostAck { order_id, .. } => on_lost_ack(state, order_id.as_ref()),
        PositionEvent::Reconciled { broker_truth, .. } => {
            on_reconciled(state, broker_truth, ctx.tick_market())
        }
    }
}

fn refuse_if_closed(state: &PositionState) -> Result<(), PositionError> {
    if state.phase().is_terminal() {
        return Err(PositionError::CorruptState(
            "a closed position accepts no further management",
        ));
    }
    Ok(())
}

fn refuse_if_unknown(state: &PositionState) -> Result<(), PositionError> {
    if state.phase() == PositionPhase::UnknownRecovery {
        return Err(PositionError::InvariantViolated(
            Invariant::UnknownRecoveryFrozen,
        ));
    }
    Ok(())
}

/// SB-50: no new buy while one of this lot's buys is unknown.
fn refuse_if_unknown_buy(state: &PositionState) -> Result<(), PositionError> {
    if state.has_unknown_buy() {
        return Err(PositionError::InvariantViolated(
            Invariant::UnknownBuyPending,
        ));
    }
    Ok(())
}

/// SB-50: an unknown buy leaves the set once its order is no longer open
/// (filled, cancelled, reaped) or the broker **answers** for it in a
/// reconciliation — an allocation the lot only restated
/// ([`ReconciledOrder::restated`]) is not an answer. The set survives a
/// freeze: the reconciliation that lifts it may be another order's, and a
/// buy whose answer is still lost must not come back as a known order a new
/// buy may join (lead 46 review of eb88bf1ff). It goes when the lot closes.
fn prune_unknown_buys(next: PositionState, event: &PositionEvent) -> PositionState {
    if !next.has_unknown_buy() {
        return next;
    }
    if next.phase().is_terminal() {
        return next.with_unknown_buys(BTreeSet::new());
    }
    let named: BTreeSet<&OrderId> = match event {
        PositionEvent::Reconciled { broker_truth, .. } => broker_truth
            .orders
            .iter()
            .filter(|order| !order.restated)
            .map(|order| &order.order_id)
            .collect(),
        _ => BTreeSet::new(),
    };
    let kept: BTreeSet<OrderId> = next
        .unknown_buys()
        .iter()
        .filter(|id| !named.contains(id))
        .filter(|id| {
            find_buy_order(&next, id)
                .and_then(|at| buy_progress(&next, at).ok())
                .is_some_and(|(status, _)| status.is_open())
        })
        .cloned()
        .collect();
    if &kept == next.unknown_buys() {
        next
    } else {
        next.with_unknown_buys(kept)
    }
}

/// Names the broker order a conservation refusal belongs to.
///
/// [`ExitOrder`]'s own methods raise the refusal against the literal
/// `exit_order`, because the type holds no id; every caller knows the id it
/// looked the order up by, so the message the caller reports carries it.
fn under_order(err: PositionError, order_id: &OrderId) -> PositionError {
    match err {
        PositionError::ConservationViolated { detail, .. } => PositionError::ConservationViolated {
            order: order_id.to_string(),
            detail,
        },
        other => other,
    }
}

// ── the broker's holding (FIX-1025 A10) ─────────────────────────────────────

/// The broker's holding is the lot's book (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회
/// 값", [`PositionEvent::BrokerRestated`]): the shares and the cost basis become the broker's,
/// the average `ceil(cost / qty)` as a fill's. The stop, the initial stop, the ladder, the
/// orders, the reservation, the kill latch and the pin do not move; a provisional capital action
/// is confirmed by the broker's shares as a reconciliation confirms it. The frozen 1R takes
/// exactly the risk the restated book carries over it ([`reduce_position`]): the stop then sells
/// every share the broker holds, inside the budget. A broker holding none of a lot with no buy
/// still live closes it; one holding none while a buy works leaves it `OPEN` and empty.
///
/// Only the lot's own shares are its book (LIVE-3, safety audit H1 —
/// [`attribute_broker_holding`]): a broker holding above them is someone else's (the owner's own
/// shares of the pair, `MANUAL_EXTERNAL`), never the lot's quantity, cost, 1R or stop size; one
/// below them restates the book down and the lot keeps its own count, so a later answer that
/// shows them again restates it back up to that count and no further.
///
/// Refused ([`PositionError::RestateRefused`], the book unchanged) while the lot is closed or in
/// `UNKNOWN_RECOVERY`, a fill is held for reconciliation, or its working sells promise more
/// shares than the broker holds. The same book again is no change.
fn on_broker_restated(
    state: &PositionState,
    qty: Qty,
    cost: Money,
) -> Result<Mechanical, PositionError> {
    if state.phase().is_terminal() {
        return Err(PositionError::RestateRefused("the lot is closed"));
    }
    if state.phase() == PositionPhase::UnknownRecovery {
        return Err(PositionError::RestateRefused(
            "broker truth of an order is unknown",
        ));
    }
    if qty.scale() != 0 || qty.raw() < 0 {
        return Err(PositionError::invalid_field(
            "broker_restated.qty",
            "must be a non-negative whole number of shares",
        ));
    }
    if cost.scale() != state.cost_basis().scale() {
        return Err(PositionError::ScaleMismatch("broker_restated.cost_basis"));
    }
    if cost.raw() < 0 || (qty.raw() == 0) != (cost.raw() == 0) {
        return Err(PositionError::invalid_field(
            "broker_restated.cost_basis",
            "must be positive for shares held and zero for none",
        ));
    }
    if state.pending_fills().ids().next().is_some() {
        return Err(PositionError::RestateRefused(
            "a fill is held for reconciliation",
        ));
    }
    let broker_qty = qty;
    let (qty, cost) = attribute_broker_holding(state, qty, cost)?;
    let promised = state
        .exit_orders()
        .values()
        .try_fold(0_i64, |total, order| total.checked_add(order.outstanding_raw()))
        .ok_or(PositionError::Overflow("broker_restated.promised"))?;
    if promised > qty.raw() {
        return Err(PositionError::RestateRefused(
            "working sells promise more shares than the broker holds",
        ));
    }
    // A capital action is confirmed by the pair's whole holding only: a surplus of someone
    // else's shares confirms nothing.
    let confirmed = confirm_rebases(state, broker_qty);
    if qty == state.qty() && cost == state.cost_basis() {
        return Ok((confirmed, Vec::new(), ReasonCode::NoChange));
    }
    let avg = if qty.raw() == 0 {
        state.avg_price()
    } else {
        average(cost, qty)?
    };
    let mut next = confirmed
        .with_book(qty, cost, avg)
        .with_own_qty(state.own_qty());
    if qty.raw() == 0 && !next.has_live_buy() {
        next = next.with_phase(PositionPhase::Closed);
    }
    Ok((next, Vec::new(), ReasonCode::BrokerRestated))
}

/// The lot's own shares after a reconciliation booked `booked` from `before`, and what they
/// cost (LIVE-3b): its own shares before, moved by what the allocation changed in its own
/// orders' cumulatives — every buy (rungs, entry) up, every reduce order down. The cost is the
/// own shares' cost before (its book's, scaled to the own shares as
/// [`attribute_broker_holding`] does) plus each newly bought share at its order's limit (a buy
/// fills at or under it, so the cost is never understated), and a sale takes its average
/// share of that. Never below zero shares.
fn own_book_after_reconcile(
    before: &PositionState,
    booked: &PositionState,
) -> Result<(Qty, Money), PositionError> {
    let overflow = || PositionError::Overflow("reconciled.own_book");
    let rung_fills = |state: &PositionState| -> Vec<i64> {
        state
            .ladder()
            .rungs()
            .iter()
            .map(|rung| rung.filled_qty())
            .collect()
    };
    let entry_fill = |state: &PositionState| {
        state
            .entry()
            .map_or(0, |entry| entry.order().cumulative_filled().raw())
    };
    let sold = |state: &PositionState| -> Option<i64> {
        state
            .exit_orders()
            .values()
            .try_fold(0_i64, |sum, order| sum.checked_add(order.filled().raw()))
    };
    let book = before.cost_basis();
    let own_before = before.own_qty();
    let mut own = i128::from(own_before.raw());
    let mut cost: i128 = if before.qty() == own_before {
        i128::from(book.raw())
    } else if before.qty().raw() > 0 {
        ceil_div_i128(i128::from(book.raw()) * own, i128::from(before.qty().raw()))
    } else {
        0
    };
    let (rungs_before, rungs_after) = (rung_fills(before), rung_fills(booked));
    for (index, rung) in booked.ladder().rungs().iter().enumerate() {
        let bought = rungs_after[index] - rungs_before.get(index).copied().unwrap_or(0);
        own += i128::from(bought);
        cost += i128::from(bought) * i128::from(rung.trigger_price().raw());
    }
    if let Some(entry) = booked.entry() {
        let bought = entry_fill(booked) - entry_fill(before);
        own += i128::from(bought);
        cost += i128::from(bought) * i128::from(entry.limit_price().raw());
    }
    let sold = i128::from(
        sold(booked)
            .ok_or_else(overflow)?
            .checked_sub(sold(before).ok_or_else(overflow)?)
            .ok_or_else(overflow)?,
    );
    if sold > 0 && own > 0 {
        let kept = (own - sold).max(0);
        cost = ceil_div_i128(cost * kept, own);
        own = kept;
    } else {
        own -= sold;
    }
    let own = i64::try_from(own.max(0)).map_err(|_| overflow())?;
    let cost = i64::try_from(cost.max(0)).map_err(|_| overflow())?;
    Ok((Qty::new(own, 0)?, Money::new(cost, book.scale())?))
}

/// The part of a broker holding of the lot's pair that is the lot's (LIVE-3, safety audit H1):
/// `qty` shares costing `cost` (매입금액) as the broker states the pair's holding for this lot,
/// at most the lot's own shares ([`PositionState::own_qty`] — what its own fills and capital
/// actions account for). Within them, the broker's holding and cost as stated (the broker is
/// the truth of what the lot holds: fewer restate it down). Above them, the surplus is another
/// holder's (`MANUAL_EXTERNAL`): the lot keeps its own shares at its own cost — its book's
/// average for own shares a broker answer once restated away, the broker's average only when
/// the book holds none to price them by. Pure; the runner states the durable ledger's book by
/// it and the reducer takes the same.
///
/// # Errors
///
/// [`PositionError::Overflow`], or a cost out of range.
pub fn attribute_broker_holding(
    state: &PositionState,
    qty: Qty,
    cost: Money,
) -> Result<(Qty, Money), PositionError> {
    let own = state.own_qty();
    if qty.scale() != own.scale() || qty.raw() <= own.raw() {
        return Ok((qty, cost));
    }
    let book = state.cost_basis();
    let (cost_raw, scale) = if state.qty() == own {
        (i128::from(book.raw()), book.scale())
    } else if state.qty().raw() > 0 {
        (
            ceil_div_i128(
                i128::from(book.raw()) * i128::from(own.raw()),
                i128::from(state.qty().raw()),
            ),
            book.scale(),
        )
    } else {
        (
            ceil_div_i128(
                i128::from(cost.raw()) * i128::from(own.raw()),
                i128::from(qty.raw()),
            ),
            cost.scale(),
        )
    };
    let cost_raw =
        i64::try_from(cost_raw).map_err(|_| PositionError::Overflow("broker_restated.own_cost"))?;
    Ok((own, Money::new(cost_raw, scale)?))
}

/// `ceil(n / d)` for `d > 0`.
fn ceil_div_i128(n: i128, d: i128) -> i128 {
    n.div_euclid(d) + i128::from(n.rem_euclid(d) != 0)
}

// ── corporate actions on a held lot (plan/LIVE.md LIVE-12) ───────────────────

/// A capital action re-bases the lot by one share factor `q` (`STRATEGY.md` §1 4분리:
/// price and accounting move together). Applied once, before the ex session, from the
/// ledger's factor — the runner issues it; the reducer only does the arithmetic:
///
/// * quantity `floor(qty × q)`, the fraction left over paid as cash in lieu: its share
///   of the cost leaves the lot (`removed_cost`, rounded up so the cost kept never
///   grows); the average is `ceil(cost / qty)` as for a fill;
/// * the stop and the initial stop `÷ q` rounded **up** (the protective side: the
///   re-based stop is never looser than the old one on the new basis), the mark `÷ q`
///   to nearest, every rung trigger `÷ q` to nearest, and the planned size of a rung
///   not yet sent `× q` (floor — written off below a share);
/// * the frozen 1R, the reservation, the kill latch, the phase and the pin do not move;
///   the lot's orders and fills stay as the broker stated them ([`BasisRebase`]).
///
/// Refused ([`PositionError::RebaseRefused`]) — the caller reconciles first and keeps
/// adds blocked; a protective exit is never blocked by the refusal: while a buy or a
/// reduce order is still live or a fill is held (an order straddling the ex-date cannot
/// be counted in one share), outside `OPEN`, under unknown broker truth (frozen), when
/// the action leaves no whole share, or when the re-based ladder no longer fits its
/// price grid. A later ledger revision of the same action corrects it
/// ([`on_corporate_action_correction`]); the same revision again is no change.
fn on_corporate_action(
    state: &PositionState,
    action_id: &str,
    revision: u32,
    ex_date: i32,
    factor: QtyFactor,
    at: &OrderingKey,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    if action_id.trim().is_empty() {
        return Err(PositionError::invalid_field(
            "corporate_action.action_id",
            "must not be blank",
        ));
    }
    if let Some(index) = state
        .rebases()
        .iter()
        .position(|rebase| rebase.action_id == action_id)
    {
        return on_corporate_action_correction(state, index, revision, factor, at);
    }
    rebase_preconditions(state)?;
    let qty_before = state.qty();
    let cost_before = state.cost_basis();
    let (qty, cost, removed, fraction_rem) = rebased_book(qty_before, cost_before, factor)?;
    let mut next = rebase_prices(state, factor)?;
    next = next.with_book(qty, cost, average(cost, qty)?);
    // The lot's own shares take the same action (LIVE-3).
    if state.own_qty() != qty_before {
        let (own, _) = factor.shares(state.own_qty().raw())?;
        next = next.with_own_qty(Qty::new(own.max(qty.raw()), 0)?);
    }
    let mut rebases = state.rebases().to_vec();
    rebases.push(BasisRebase {
        action_id: action_id.to_string(),
        revision,
        ex_date,
        qty_factor: factor,
        price_factor: factor,
        qty_before,
        cost_before,
        expected_qty: qty,
        fraction_rem,
        removed_cost: removed,
        prior_orders: state.order_ids(),
        status: RebaseStatus::Provisional,
        applied_at: at.clone(),
        corrections: Vec::new(),
    });
    Ok((
        next.with_rebases(rebases),
        Vec::new(),
        ReasonCode::CorporateActionRebased,
    ))
}

/// A later ledger revision of an applied action (owner decision 2026-10-11, lead
/// relay): the same revision is no change; an older one is refused; a newer one with
/// the same factor only records the revision. A different factor `q′` while the rebase
/// is `PROVISIONAL` re-bases the book again from the lot it started from (and the
/// prices by `q′ / q`), kept as a [`RebaseCorrection`].
///
/// Once the broker **confirmed** the quantity, that quantity is the factor (`qty_before
/// × q` shares are held): a revision stating another factor contradicts the broker, and
/// moving the prices alone would put the stop on a basis the shares are not on — the
/// frozen 1R would no longer bound the lot (a 2:1 lot of 200 shares re-priced to 3:1
/// moves the stop from 47.50 to 31.67 under 200 shares). It is refused
/// ([`PositionError::RebaseRefused`]); the caller reconciles with the evidence.
fn on_corporate_action_correction(
    state: &PositionState,
    index: usize,
    revision: u32,
    factor: QtyFactor,
    at: &OrderingKey,
) -> Result<Mechanical, PositionError> {
    let applied = &state.rebases()[index];
    if revision == applied.revision && factor == applied.price_factor {
        return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
    }
    if revision <= applied.revision {
        return Err(PositionError::RebaseRefused(
            "an older or conflicting revision of an applied action",
        ));
    }
    if index + 1 != state.rebases().len() {
        return Err(PositionError::RebaseRefused(
            "a correction of an action another action has since re-based",
        ));
    }
    let mut record = applied.clone();
    record.revision = revision;
    if factor == applied.price_factor {
        let mut rebases = state.rebases().to_vec();
        rebases[index] = record;
        return Ok((
            state.with_rebases(rebases),
            Vec::new(),
            ReasonCode::CorporateActionCorrected,
        ));
    }
    if applied.status == RebaseStatus::Confirmed {
        return Err(PositionError::RebaseRefused(
            "a revision contradicts the quantity the broker confirmed",
        ));
    }
    let step = factor.over(applied.price_factor)?;
    record.corrections.push(RebaseCorrection {
        revision,
        from: applied.price_factor,
        to: factor,
        status: applied.status,
        at: at.clone(),
    });
    record.price_factor = factor;
    rebase_preconditions(state)?;
    let (qty, cost, removed, fraction_rem) =
        rebased_book(applied.qty_before, applied.cost_before, factor)?;
    let mut next = rebase_prices(state, step)?.with_book(qty, cost, average(cost, qty)?);
    // The lot's own shares above its book keep their share of it on the corrected basis
    // (LIVE-3): the action's own count of them before is not recorded.
    if state.own_qty() != state.qty() && state.qty().raw() > 0 {
        let above = i128::from(state.own_qty().raw() - state.qty().raw()) * i128::from(qty.raw())
            / i128::from(state.qty().raw());
        let own = i64::try_from(i128::from(qty.raw()) + above)
            .map_err(|_| PositionError::Overflow("corporate_action.own_qty"))?;
        next = next.with_own_qty(Qty::new(own, 0)?);
    }
    record.qty_factor = factor;
    record.expected_qty = qty;
    record.removed_cost = removed;
    record.fraction_rem = fraction_rem;
    let mut rebases = state.rebases().to_vec();
    rebases[index] = record;
    Ok((
        next.with_rebases(rebases),
        Vec::new(),
        ReasonCode::CorporateActionCorrected,
    ))
}

/// What a quantity re-base needs (module doc of [`on_corporate_action`]).
fn rebase_preconditions(state: &PositionState) -> Result<(), PositionError> {
    if state.phase() != PositionPhase::Open {
        return Err(PositionError::RebaseRefused(
            "the lot is not OPEN (a reduce or full exit is working)",
        ));
    }
    let live_rung = state
        .ladder()
        .rungs()
        .iter()
        .any(|rung| rung.status().is_open());
    let live_entry = state.entry().is_some_and(|entry| entry.status().is_open());
    let live_exit = state
        .exit_orders()
        .values()
        .any(|order| order.outstanding_raw() > 0);
    if live_rung || live_entry || live_exit {
        return Err(PositionError::RebaseRefused(
            "an order is still live: it would straddle the ex-date",
        ));
    }
    if state.pending_fills().ids().next().is_some() {
        return Err(PositionError::RebaseRefused(
            "a fill is held for reconciliation",
        ));
    }
    Ok(())
}

/// `(qty, cost, removed cost, fraction remainder)` of `qty`/`cost` re-based by `factor`.
fn rebased_book(
    qty: Qty,
    cost: Money,
    factor: QtyFactor,
) -> Result<(Qty, Money, Money, i64), PositionError> {
    let (kept, rem) = factor.shares(qty.raw())?;
    if kept <= 0 {
        return Err(PositionError::RebaseRefused(
            "the action leaves the lot no whole share",
        ));
    }
    // cost kept = cost × kept / (qty × q) = cost × kept × den / (qty × num), floor.
    let kept_cost = if rem == 0 {
        cost.raw()
    } else {
        let n = i128::from(cost.raw()) * i128::from(kept) * i128::from(factor.den());
        let d = i128::from(qty.raw()) * i128::from(factor.num());
        i64::try_from(n.div_euclid(d)).map_err(|_| PositionError::Overflow("rebase.cost"))?
    };
    let removed = cost
        .raw()
        .checked_sub(kept_cost)
        .ok_or(PositionError::Overflow("rebase.removed_cost"))?;
    Ok((
        Qty::new(kept, 0)?,
        Money::new(kept_cost, cost.scale())?,
        Money::new(removed, cost.scale())?,
        rem,
    ))
}

/// The displayed average, as a fill computes it (rounded up from the exact cost).
fn average(cost: Money, qty: Qty) -> Result<Price, PositionError> {
    Ok(Price::new(ceil_div(cost.raw(), qty.raw()), cost.scale())?)
}

/// The plan on the new price basis: stops up, mark and triggers to nearest, planned
/// sizes of unsent rungs scaled (module doc of [`on_corporate_action`]).
/// FLOW-1018 §1-7: the TP1 guard set (`Tp1GuardSet`, module doc of [`Tp1Guard`]).
fn on_tp1_guard_set(
    state: &PositionState,
    qty: Qty,
    line: Price,
    link: &str,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    if state.phase() != PositionPhase::Open {
        return Err(PositionError::invalid_field(
            "tp1_guard",
            "the lot is not OPEN (a sale works)",
        ));
    }
    if state.tp1_guard().is_some() {
        return Err(PositionError::invalid_field("tp1_guard", "already set"));
    }
    if link.is_empty() || link.len() > 512 {
        return Err(PositionError::invalid_field(
            "tp1_guard.link",
            "must be 1 to 512 bytes",
        ));
    }
    let buying = state.entry().is_some_and(|entry| entry.status().is_open())
        || state
            .ladder()
            .rungs()
            .iter()
            .any(|rung| rung.status().is_open());
    if buying || state.has_unknown_buy() {
        return Err(PositionError::invalid_field(
            "tp1_guard",
            "a buy of the lot works: its quantity would still move",
        ));
    }
    if state
        .exit_orders()
        .values()
        .any(|sale| sale.outstanding_raw() > 0)
    {
        return Err(PositionError::invalid_field("tp1_guard", "a sale works"));
    }
    if qty.scale() != 0 || qty.raw() < 1 || qty.raw() >= state.qty().raw() {
        return Err(PositionError::invalid_field(
            "tp1_guard.qty",
            "must be a whole number of shares in [1, held - 1]",
        ));
    }
    // A line at or under the lot's stop is kept as it is: the guarded shares' stop is the higher
    // of the two (the lot's stop protects every share), and the guard still names the part TP2
    // takes.
    if line.scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("tp1_guard.line"));
    }
    if state.stop().is_none() {
        return Err(PositionError::invalid_field(
            "tp1_guard",
            "a lot without a stop has nothing to guard",
        ));
    }
    let guard = Tp1Guard::new(qty, line, None)?;
    Ok((
        state.with_tp1_guard(Some(guard)),
        Vec::new(),
        ReasonCode::Tp1GuardSet,
    ))
}

/// FLOW-1018 §1-7: a registered sale bound to the TP1 guard (`Tp1GuardOrder`).
fn on_tp1_guard_order(
    state: &PositionState,
    order_id: &OrderId,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    let Some(guard) = state.tp1_guard() else {
        return Err(PositionError::invalid_field("tp1_guard", "no guard is set"));
    };
    match guard.order() {
        Some(bound) if bound == order_id => {
            return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
        }
        Some(_) => {
            return Err(PositionError::invalid_field(
                "tp1_guard.order",
                "another sale is bound to the guard",
            ));
        }
        None => {}
    }
    let Some(sale) = state
        .exit_orders()
        .get(order_id)
        .filter(|sale| sale.outstanding_raw() > 0)
    else {
        return Err(PositionError::invalid_field(
            "tp1_guard.order",
            "no working sale of the lot",
        ));
    };
    if sale.qty().raw() > guard.qty().raw() {
        return Err(PositionError::invalid_field(
            "tp1_guard.order",
            "sells more than the guard holds",
        ));
    }
    let bound = Tp1Guard::new(guard.qty(), guard.line(), Some(order_id.clone()))?;
    Ok((
        state.with_tp1_guard(Some(bound)),
        Vec::new(),
        ReasonCode::Tp1GuardOrderBound,
    ))
}

fn rebase_prices(state: &PositionState, factor: QtyFactor) -> Result<PositionState, PositionError> {
    let stop = state
        .stop()
        .map(|stop| factor.price(stop, RoundMode::Up))
        .transpose()?;
    let initial = state
        .initial_stop()
        .map(|stop| factor.price(stop, RoundMode::Up))
        .transpose()?;
    let rungs = state
        .ladder()
        .rungs()
        .iter()
        .map(|rung| rung.rebased(factor))
        .collect::<Result<Vec<_>, _>>()?;
    let ladder =
        PlannedLadder::with_quantities(rungs, state.ladder().quantities()).map_err(|_| {
            PositionError::RebaseRefused("the re-based ladder no longer fits its price grid")
        })?;
    let mut next = state.with_stops(stop, initial).with_ladder(ladder);
    if let Some(mark) = state.mark() {
        next = next.with_mark(factor.price(mark, RoundMode::Nearest)?);
    }
    // FLOW-1018 §1-7: the TP1 guard on the new basis — its line as the stop (rounded up), its
    // shares as the lot's (whole shares kept; none kept ends it). No sale works across a rebase
    // (`rebase_preconditions`), so none is bound.
    if let Some(guard) = state.tp1_guard() {
        let (kept, _) = factor.shares(guard.qty().raw())?;
        let rebased = if kept > 0 {
            Some(Tp1Guard::new(
                Qty::new(kept, 0)?,
                factor.price(guard.line(), RoundMode::Up)?,
                None,
            )?)
        } else {
            None
        };
        next = next.with_tp1_guard(rebased);
    }
    Ok(next)
}

/// A reconciliation that sees the broker hold the lot's quantity on the new basis
/// confirms every provisional rebase (LIVE-12: confirmed only on the broker's
/// holdings). The book's quantity is the rebase's expected one plus every fill since,
/// on the new basis — a protective sell after the ex-date leaves the confirmation
/// reachable. A different quantity leaves it provisional — the caller's
/// reconciliation decides.
fn confirm_rebases(state: &PositionState, broker_qty: Qty) -> PositionState {
    if broker_qty != state.qty()
        || !state
            .rebases()
            .iter()
            .any(|r| r.status == RebaseStatus::Provisional)
    {
        return state.clone();
    }
    let rebases = state
        .rebases()
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.status = RebaseStatus::Confirmed;
            r
        })
        .collect();
    state.with_rebases(rebases)
}

// ── clock and marks ──────────────────────────────────────────────────────────

/// `PM_PROTECTION` misses fall back to protection; they never abstain.
///
/// `stock_domain::time::Deadline` only allows `FALLBACK_PROTECTION` for this
/// class, and [`crate::PolicyContext::new`] refuses anything else, so the miss
/// branch below has exactly one shape: emit the protective exit. There is no
/// "deadline missed, do nothing" path to write.
fn on_clock(state: &PositionState, now_ns: i64) -> Result<Mechanical, PositionError> {
    if now_ns < state.clock_ns() {
        return Err(PositionError::ClockWentBackward {
            from: state.clock_ns(),
            to: now_ns,
        });
    }
    let next = state.with_clock(now_ns);

    let Some(due) = state.protection_due_ns() else {
        return Ok((next, Vec::new(), ReasonCode::ClockAdvanced));
    };
    if now_ns <= due {
        return Ok((next, Vec::new(), ReasonCode::ClockAdvanced));
    }
    if state.phase() == PositionPhase::UnknownRecovery {
        // Broker truth is unknown: the protective path is execution's, and this
        // reducer must not invent an order against a book it cannot trust.
        return Ok((next, Vec::new(), ReasonCode::AwaitingReconcile));
    }
    if state.qty().raw() == 0 {
        return Ok((
            next.with_protection_due(None),
            Vec::new(),
            ReasonCode::ClockAdvanced,
        ));
    }
    let intent =
        PositionIntent::order(Side::Sell, state.qty(), None, Purpose::ProtectiveExit, None)?;
    Ok((
        next.with_protection_due(None)
            .with_phase(PositionPhase::Exiting),
        vec![intent],
        ReasonCode::ProtectionDeadlineMissed,
    ))
}

fn on_market_data(
    state: &PositionState,
    last: Price,
    ctx: &PolicyContext,
) -> Result<Mechanical, PositionError> {
    if last.scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("market_data.last"));
    }
    let mut next = state.with_mark(last);

    // Arm the protection budget the moment the mark breaches the stop. The
    // action itself is the policy's or execution's; the deadline is what makes
    // "we noticed but nothing happened" impossible to leave silent. A lot whose
    // full exit is already in force keeps none — `settle_protection` clears it
    // at the end of the transition, whatever armed it.
    let breached = match state.stop() {
        Some(stop) => last.raw() <= stop.raw(),
        None => false,
    };
    if breached
        && state.protection_due_ns().is_none()
        && state.qty().raw() > 0
        && !state.phase().is_terminal()
    {
        let due = state
            .clock_ns()
            .checked_add(ctx.protection_budget_ns())
            .ok_or(PositionError::Overflow("protection_due_ns"))?;
        next = next.with_protection_due(Some(due));
    }
    Ok((next, Vec::new(), ReasonCode::MarkUpdated))
}

// ── kill and cancels ─────────────────────────────────────────────────────────

/// Engaging the kill *asks* to cancel every working buy and blocks new risk; it
/// does not touch protective exits (`STRATEGY.md` §8: "청산·보호 SELL 은 kill
/// 게이트 밖") and it does not pretend the cancels have happened.
///
/// A working entry order is a resting buy as much as a rung is (`IMP-40` §17
/// "resting BUY cancel request"), so it is asked to cancel by the same step.
fn on_kill(state: &PositionState, engaged: bool) -> Result<Mechanical, PositionError> {
    if !engaged {
        return Ok((
            state.with_kill(KillState::Clear),
            Vec::new(),
            ReasonCode::KillCleared,
        ));
    }
    let (next, intents) = reap_working_buys(&state.with_kill(KillState::Engaged))?;
    Ok((next, intents, ReasonCode::KillRequested))
}

/// Where a buy order this lot sent is booked.
///
/// A lot sends buys from two places — a planned rung, and the entry order a
/// lot opened at submission carries beside its plan — and a fill, a cancel or
/// an acknowledgement for either is judged by the same rules. The lookup is
/// by broker order id only (`STRATEGY.md` §14); the registration gates and
/// [`check_state_wellformed`] keep one id in one book.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BuyOrder {
    /// The rung at this index of the plan.
    Rung(usize),
    /// The lot's entry order.
    Entry,
}

fn find_buy_order(state: &PositionState, order_id: &OrderId) -> Option<BuyOrder> {
    if let Some((index, _)) = state.ladder().by_order(order_id) {
        return Some(BuyOrder::Rung(index));
    }
    match state.entry() {
        Some(entry) if entry.order_id() == order_id => Some(BuyOrder::Entry),
        _ => None,
    }
}

/// The status of a booked buy order and what its order has done.
fn buy_progress(
    state: &PositionState,
    at: BuyOrder,
) -> Result<(RungStatus, OrderProgress), PositionError> {
    match at {
        BuyOrder::Rung(index) => {
            let rung = state
                .ladder()
                .rung(index)
                .ok_or(PositionError::CorruptState("rung vanished from the plan"))?;
            let order = rung
                .order()
                .ok_or(PositionError::CorruptState("open rung without an order"))?;
            Ok((rung.status(), order.clone()))
        }
        BuyOrder::Entry => {
            let entry = state
                .entry()
                .ok_or(PositionError::CorruptState("entry order vanished"))?;
            Ok((entry.status(), entry.order().clone()))
        }
    }
}

/// Writes a booked buy order's new progress and status back where it lives.
fn with_buy_progress(
    state: &PositionState,
    at: BuyOrder,
    progress: OrderProgress,
    status: RungStatus,
) -> Result<PositionState, PositionError> {
    match at {
        BuyOrder::Rung(index) => {
            let rung = state
                .ladder()
                .rung(index)
                .ok_or(PositionError::CorruptState("rung vanished from the plan"))?
                .clone();
            let ladder = state
                .ladder()
                .replace(index, rung.with_order(progress, status))?;
            Ok(state.with_ladder(ladder))
        }
        BuyOrder::Entry => {
            let entry = state
                .entry()
                .ok_or(PositionError::CorruptState("entry order vanished"))?;
            Ok(state.with_entry(entry.with_order(progress, status)))
        }
    }
}

/// Requests a cancel for one working buy order — a rung's or the entry's.
/// Non-terminal by construction.
fn on_cancel_requested(
    state: &PositionState,
    order_id: &OrderId,
    trigger: ReapTrigger,
) -> Result<Mechanical, PositionError> {
    let at = find_buy_order(state, order_id)
        .ok_or_else(|| PositionError::UnattributedFill(order_id.to_string()))?;
    let (status, progress) = buy_progress(state, at)?;
    match status {
        RungStatus::Working => {}
        RungStatus::CancelPending => {
            // The cancel is already in flight; asking twice changes nothing.
            return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
        }
        other => {
            return Err(PositionError::UnplannedAdd(format!(
                "order {order_id} is {other} and has nothing to cancel"
            )));
        }
    }
    let intent = match at {
        BuyOrder::Rung(index) => PositionIntent::ReapRung {
            rung: state
                .ladder()
                .rung(index)
                .ok_or(PositionError::CorruptState("rung vanished from the plan"))?
                .id()
                .clone(),
            trigger,
        },
        BuyOrder::Entry => PositionIntent::CancelEntry {
            order_id: order_id.clone(),
            trigger,
        },
    };
    Ok((
        with_buy_progress(state, at, progress, RungStatus::CancelPending)?,
        vec![intent],
        ReasonCode::CancelRequested,
    ))
}

/// The broker acknowledged the cancel. Only now is anything released, and only
/// **this order's** remainder — an acknowledgement for one rung can never free
/// capital attributable to another (GPT-AUTO-CHECK-8c-0002 P0-2).
///
/// "This order's remainder" is the whole of it. The quantity the event carries
/// must equal what is still live on that order, which is the meaning
/// `stock-execution`'s order FSM already holds, so one broker message cannot
/// mean two things in the two books (GPT-AUTO-CHECK-8c-0006 P1-6). The single
/// definition lives in [`crate::OrderProgress::apply_cancel`]; a short or long
/// figure is [`PositionError::ConservationViolated`] and the lot is unchanged.
/// A rung whose cancel is acknowledged is therefore always [`RungStatus::Reaped`].
///
/// The event resolves [`RungStatus::CancelPending`] and nothing else. A
/// `Working` rung has no cancel in flight, so an acknowledgement for it is a
/// contradiction and is refused rather than treated as a shortcut from
/// `Working` straight to `Reaped` (GPT-AUTO-CHECK-8c-0003 P1; owner decision 1,
/// GPT-REPLY-8c-0002). A cancellation the broker originated on its own — an
/// exchange-side pull with no local request — carries no `CancelPending` state
/// either, and is expressed through the reconciliation path
/// ([`PositionEvent::LostAck`] then an attributed [`PositionEvent::Reconciled`]),
/// which reaps the rung from broker truth instead of from a request we never
/// made.
///
/// The entry order follows the same rules. And an acknowledgement that leaves
/// a lot holding nothing with no buy still live closes it: nothing is held and
/// nothing can arrive. For the entry that is [`ReasonCode::EntryCancelled`] —
/// the "cancelled or expired with nothing filled" end of an entry, whose
/// expiry reaches this book as the same request-and-acknowledgement pair
/// (`stock-host` `shadow_adapter`) — or a lot that sold every share its entry
/// bought. For a rung it is the flat lot a full exit left behind, closing on
/// the last buy it asked to cancel.
///
/// Refused under `UNKNOWN_RECOVERY`: releasing capital there is what the
/// recovery lock exists to prevent, and the acknowledgement is one of the
/// facts the reconciliation has to settle.
fn on_cancel_ack(
    state: &PositionState,
    order_id: &OrderId,
    released_qty: Qty,
) -> Result<Mechanical, PositionError> {
    refuse_if_unknown(state)?;
    let at = find_buy_order(state, order_id)
        .ok_or_else(|| PositionError::UnattributedFill(order_id.to_string()))?;
    let (status, order) = buy_progress(state, at)?;
    if status != RungStatus::CancelPending {
        return Err(PositionError::invalid_field(
            "cancel_ack.order_id",
            &format!(
                "cancel not requested: order {order_id} is {status} and has no cancel in flight"
            ),
        ));
    }
    let progress = order.apply_cancel(released_qty)?;
    let reservation = state.reservation().release_remainder(released_qty)?;
    let next =
        with_buy_progress(state, at, progress, RungStatus::Reaped)?.with_reservation(reservation);
    if next.qty().raw() == 0 && !next.has_live_buy() {
        let reason = match at {
            BuyOrder::Entry => ReasonCode::EntryCancelled,
            BuyOrder::Rung(_) => ReasonCode::CancelReleased,
        };
        return Ok((
            next.with_phase(PositionPhase::Closed)
                .with_protection_due(None),
            Vec::new(),
            reason,
        ));
    }
    Ok((next, Vec::new(), ReasonCode::CancelReleased))
}

/// The broker refused the cancel and confirmed the order is still working, so
/// the rung — or the entry — goes back to `Working`. Inferring `Cancelled`
/// from a cancel *request* is exactly what owner decision 1 forbids.
///
/// Under an engaged kill the buy is asked again in the same step (`IMP-40`
/// §17: every resting BUY is cancelled while the kill holds). Leaving it
/// `Working` would forget the kill's request for the rest of the kill: nothing
/// else re-asks, and the order can still fill into a lot that is barred from
/// new risk. Outside a kill the refusal stands and the caller decides.
fn on_cancel_rejected(
    state: &PositionState,
    order_id: &OrderId,
) -> Result<Mechanical, PositionError> {
    let at = find_buy_order(state, order_id)
        .ok_or_else(|| PositionError::UnattributedFill(order_id.to_string()))?;
    let (status, progress) = buy_progress(state, at)?;
    if status != RungStatus::CancelPending {
        return Err(PositionError::UnplannedAdd(format!(
            "order {order_id} is {status} and has no cancel in flight"
        )));
    }
    let refused = with_buy_progress(state, at, progress, RungStatus::Working)?;
    if state.kill() == KillState::Engaged {
        let (asked_again, intents) = reap_working_buys(&refused)?;
        return Ok((asked_again, intents, ReasonCode::CancelRefused));
    }
    Ok((refused, Vec::new(), ReasonCode::CancelRefused))
}

// ── stop ─────────────────────────────────────────────────────────────────────

fn on_stop_update(state: &PositionState, new_stop: Price) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    if new_stop.scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("stop_update.new_stop"));
    }
    if new_stop.raw() <= 0 {
        return Err(PositionError::invalid_field(
            "stop_update.new_stop",
            "must be positive",
        ));
    }
    if let Some(current) = state.stop() {
        if new_stop.raw() < current.raw() {
            return Err(PositionError::InvariantViolated(Invariant::StopRaiseOnly));
        }
        if new_stop.raw() == current.raw() {
            return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
        }
    }
    let intent = PositionIntent::StopMoved {
        from: state.stop(),
        to: new_stop,
    };
    Ok((
        state.with_stop(new_stop),
        vec![intent],
        ReasonCode::StopRaised,
    ))
}

// ── planned adds ─────────────────────────────────────────────────────────────

/// Takes one pre-declared rung.
///
/// The quantity is not simply the planned one. For a ladder leg it is capped by
/// the frozen 1R budget, solved exactly in integers:
///
/// ```text
/// committed = cost_basis − qty·stop + Σ_resting_ladder remaining·(price − stop)
/// n_max     = floor( (1R − committed) / (this price − stop) )
/// ```
///
/// which is `risk_sizer`'s `qty = floor(risk_amount / per_share_risk)` with the
/// already-committed risk removed from the numerator. The `Σ` term is
/// GPT-AUTO-CHECK-8c-0002 P1: a resting ladder leg is committed risk from the
/// moment it is submitted, so two concurrent legs are sized against each other
/// and cannot both fill past the frozen plan.
///
/// It is written out here rather than calling `RiskSizer::size_long`, because
/// that function is the *entry* sizer: it needs ATR, equity and a cap tier to
/// derive a stop, and it works in `f64`, which `IMP-CODE-RULES` §3 forbids for
/// an order quantity.
///
/// A pyramid leg is not capped this way. `STRATEGY.md` §7 pays for it with a
/// mandatory stop raise — `new_stop = new_avg − 1R / new_qty` — which the
/// reducer applies on the fill, so the budget holds by construction.
///
/// No add is taken while a full exit is in force
/// ([`Invariant::ExitNewRiskBlocked`]): the exit has already asked every
/// working buy to cancel, and a rung taken now would buy into a lot that is
/// being sold out. Once the exit ends without emptying the lot — its order
/// cancelled, the lot back to `OPEN` — the plan is available again.
fn on_add_requested(
    state: &PositionState,
    tranche_idx: usize,
    order_id: &OrderId,
    max_qty: Option<Qty>,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    refuse_if_unknown_buy(state)?;
    if state.kill() == KillState::Engaged {
        return Err(PositionError::InvariantViolated(
            Invariant::KillNewRiskBlocked,
        ));
    }
    if state.phase() == PositionPhase::Exiting {
        return Err(PositionError::InvariantViolated(
            Invariant::ExitNewRiskBlocked,
        ));
    }
    if state.ladder().by_order(order_id).is_some() {
        return Err(PositionError::invalid_field(
            "add.order_id",
            "this order id is already attached to a rung",
        ));
    }
    // A broker order id names one order, so it belongs to one of this
    // position's two books and never to both. The reduce registry is checked
    // here for the same reason the ladder is checked in
    // `on_exit_order_submitted`: an id in both makes every later fill, cancel
    // and reconciliation resolvable two ways, and the one that is consulted
    // first wins silently (`GPT-AUTO-CHECK-8c-0009` P0-3, IN-0024).
    if state.exit_orders().contains_key(order_id) {
        return Err(PositionError::invalid_field(
            "add.order_id",
            "this order id is already registered as a reduce order",
        ));
    }
    if state
        .entry()
        .is_some_and(|entry| entry.order_id() == order_id)
    {
        return Err(PositionError::invalid_field(
            "add.order_id",
            "this order id is already the lot's entry order",
        ));
    }

    let rung = state.ladder().rung(tranche_idx).ok_or_else(|| {
        PositionError::UnplannedAdd(format!("rung index {tranche_idx} is not in the plan"))
    })?;
    if rung.status() != RungStatus::Planned {
        return Err(PositionError::UnplannedAdd(format!(
            "rung {} is already {}",
            rung.id(),
            rung.status()
        )));
    }
    if !state.ladder().is_next_of_kind(tranche_idx) {
        return Err(PositionError::UnplannedAdd(format!(
            "rung {} would be taken out of plan order",
            rung.id()
        )));
    }

    let price = rung.trigger_price();
    let add_qty = match rung.kind() {
        RungKind::Pyramid => {
            let in_profit = match state.mark() {
                Some(mark) => mark.raw() > state.avg_price().raw(),
                None => false,
            };
            if !in_profit {
                return Err(PositionError::InvariantViolated(
                    Invariant::PyramidWhileLosing,
                ));
            }
            let doubled = rung
                .planned_qty()
                .raw()
                .checked_mul(2)
                .ok_or(PositionError::Overflow("add.pyramid_qty"))?;
            if doubled > state.qty().raw() {
                return Err(PositionError::invalid_field(
                    "add.qty",
                    "a pyramid leg is at most half the position it adds to",
                ));
            }
            rung.planned_qty()
        }
        RungKind::Ladder | RungKind::Main => {
            let stop = state.stop().ok_or_else(|| {
                PositionError::invalid_field(
                    "add.ladder",
                    "a ladder leg needs a plan stop to size against",
                )
            })?;
            if price.raw() <= stop.raw() {
                return Err(PositionError::invalid_field(
                    "add.trigger_price",
                    "a ladder leg at or below the plan stop carries no positive risk geometry",
                ));
            }
            let committed = state.total_committed_risk()?.raw();
            let headroom = state
                .initial_risk_1r()
                .raw()
                .checked_sub(committed)
                .ok_or(PositionError::Overflow("add.headroom"))?;
            if headroom <= 0 {
                return Err(PositionError::NoAddQuantity(
                    NoEntryReason::RiskBudgetBelowOneShare,
                ));
            }
            let n_max = headroom / (price.raw() - stop.raw());
            if n_max < 1 {
                return Err(PositionError::NoAddQuantity(
                    NoEntryReason::RiskBudgetBelowOneShare,
                ));
            }
            Qty::new(n_max.min(rung.planned_qty().raw()), 0)?
        }
    };
    // The caller's ceiling (`PositionEvent::AddRequested::max_qty`, a leg
    // short of cash — STR-31 v1.15-b rule 3) only lowers the order; it is
    // whole positive shares or no ceiling at all.
    if let Some(cap) = max_qty {
        whole_shares_positive("add.max_qty", cap)?;
    }
    let add_qty = match max_qty {
        Some(cap) if cap.raw() < add_qty.raw() => cap,
        _ => add_qty,
    };

    let progress = OrderProgress::submitted(order_id.clone(), add_qty)?;
    let ladder = state
        .ladder()
        .replace(tranche_idx, rung.with_order(progress, RungStatus::Working))?;
    // A lot opened at its entry holds a claim for the orders it has sent; the
    // rung's order joins it now, `HARD_RESERVED` (`Reservation::extended_for_order`).
    // A lot opened by its fill carries a claim sized for its whole plan up
    // front, which the order only arms.
    let reservation = match state.origin() {
        LotOrigin::EntryOrder => state.reservation().extended_for_order(add_qty)?,
        LotOrigin::Fill => state.reservation().clone(),
    }
    .armed_for_submission()?;
    let intent = PositionIntent::order(
        Side::Buy,
        add_qty,
        Some(price),
        Purpose::Add,
        Some(rung.id().clone()),
    )?;
    Ok((
        state.with_ladder(ladder).with_reservation(reservation),
        vec![intent],
        ReasonCode::TrancheAdded,
    ))
}

/// Adds to a winner (`STRATEGY.md` §7-1 ⑥.5 피라미딩): appends a `PYRAMID`
/// rung with its order already `WORKING`.
///
/// The decision is `policies::pyramid::propose_pyramid`'s; this is where the
/// lot's own books hold it to §7-1 again, whoever asked:
///
/// * new risk — refused on a closed, recovering or exiting lot and under a
///   kill, like every add;
/// * a `SWING` lot with a stop, opened at its entry order (its base — the
///   shares bought before any add — is what its orders record);
/// * `손실 중 추가 구조적 불가` — the mark and the limit above the average;
/// * the plan withdrawn first — no entry order, main entry or ladder leg still
///   planned or live, so the frozen 1R is never committed below and above at
///   once (§7-1 "피라미딩 arm 시 미체결 사다리 leg 를 먼저 전량 회수");
/// * one add at a time — none still live (the idempotent marker);
/// * at most three adds, each at most half the previous leg's shares (the
///   first: half the base);
/// * the raised stop below the new average if the whole add fills at its
///   limit — `max(stop, ceil((cost' − 1R) / qty')) × qty' < cost'`.
///
/// The claim takes the order's shares `HARD_RESERVED` as a ladder leg's does.
/// The 1R is not checked here because the add carries its own repair: every
/// fill of it raises the stop to `new_avg − 1R / new_qty` (`on_fill`).
fn on_pyramid_requested(
    state: &PositionState,
    rung_id: &RungId,
    limit: Price,
    qty: Qty,
    order_id: &OrderId,
    grid: Option<MarketId>,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    refuse_if_unknown_buy(state)?;
    if state.kill() == KillState::Engaged {
        return Err(PositionError::InvariantViolated(
            Invariant::KillNewRiskBlocked,
        ));
    }
    if state.phase() == PositionPhase::Exiting {
        return Err(PositionError::InvariantViolated(
            Invariant::ExitNewRiskBlocked,
        ));
    }
    refuse_if_persons_lot(state, "pyramid add")?;
    refuse_known_order_id(state, order_id)?;
    if state.sleeve() != Sleeve::Swing {
        return Err(PositionError::invalid_field(
            "pyramid.sleeve",
            "only a SWING lot pyramids (STRATEGY.md §7-1)",
        ));
    }
    let stop = state.stop().ok_or_else(|| {
        PositionError::invalid_field("pyramid.stop", "a pyramid raises a stop the lot must have")
    })?;
    whole_shares_positive("pyramid.qty", qty)?;
    if limit.scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("pyramid.limit"));
    }
    let avg = state.avg_price().raw();
    let in_profit = state.mark().is_some_and(|mark| mark.raw() > avg);
    if !in_profit || limit.raw() <= avg || state.qty().raw() <= 0 {
        return Err(PositionError::InvariantViolated(
            Invariant::PyramidWhileLosing,
        ));
    }
    let book = state.pyramid_book().ok_or_else(|| {
        PositionError::invalid_field(
            "pyramid.base",
            "a lot opened by its fill has no order recording its base",
        )
    })?;
    if book.plan_live {
        return Err(PositionError::UnplannedAdd(
            "the plan's entry, main entry and ladder legs are withdrawn before an add".to_owned(),
        ));
    }
    if book.add_live {
        return Err(PositionError::UnplannedAdd(
            "an add is still live; one add at a time".to_owned(),
        ));
    }
    if book.adds_taken as usize >= crate::state::MAX_PYRAMID_ADDS {
        return Err(PositionError::UnplannedAdd(
            "three adds already (STRATEGY.md §7-1 최대 3회)".to_owned(),
        ));
    }
    let previous = book.last_add_qty.unwrap_or(book.base_qty);
    if qty
        .raw()
        .checked_mul(2)
        .ok_or(PositionError::Overflow("pyramid.qty"))?
        > previous
    {
        return Err(PositionError::invalid_field(
            "pyramid.qty",
            "an add is at most half the previous leg (STRATEGY.md §7-1 × 0.5)",
        ));
    }
    let new_qty = state
        .qty()
        .raw()
        .checked_add(qty.raw())
        .ok_or(PositionError::Overflow("pyramid.new_qty"))?;
    let add_cost = checked_mul_qty_price("pyramid.add_cost", qty, limit)?;
    let new_cost = state
        .cost_basis()
        .raw()
        .checked_add(add_cost.raw())
        .ok_or(PositionError::Overflow("pyramid.new_cost"))?;
    let required = ceil_div(
        new_cost
            .checked_sub(state.initial_risk_1r().raw())
            .ok_or(PositionError::Overflow("pyramid.required_stop"))?,
        new_qty,
    );
    // The stop the fills will raise to, on the grid they will raise it to.
    let required = if required > 0 {
        tick_ceil(grid, Price::new(required, limit.scale())?)?.raw()
    } else {
        required
    };
    let projected = i128::from(required.max(stop.raw()));
    // The add must not carry a stop at or above its own price (it would be
    // stopped by the price it buys at). A stop at or above the new average is
    // allowed: the lot then risks nothing, inside the frozen 1R — the
    // structural add of `STRATEGY.md` §7-1b (owner 2026-10-06) adds only once
    // the stop is at or above the average. The policy keeps its own stricter
    // gate where its rule wants one (`pyramid.rs` gate 7).
    if projected >= i128::from(limit.raw()) {
        return Err(PositionError::invalid_field(
            "pyramid.limit",
            "the raised stop would not sit below the add's price",
        ));
    }

    let rung = LadderRung::new(rung_id.clone(), RungKind::Pyramid, limit, qty)?.with_order(
        OrderProgress::submitted(order_id.clone(), qty)?,
        RungStatus::Working,
    );
    let ladder = state.ladder().appended(rung)?;
    let reservation = state
        .reservation()
        .extended_for_order(qty)?
        .armed_for_submission()?;
    let intent = PositionIntent::order(
        Side::Buy,
        qty,
        Some(limit),
        Purpose::Add,
        Some(rung_id.clone()),
    )?;
    Ok((
        state.with_ladder(ladder).with_reservation(reservation),
        vec![intent],
        ReasonCode::TrancheAdded,
    ))
}

/// A person's add ([`PositionEvent::HumanAddRequested`], `plan/impl/STAGE-BOUNDARIES.md` §9-3,
/// lead 6e 2026-10-15): the pyramid's safety lines without its sizing — no ×0.5 of the previous
/// leg, no cap of three adds — and without its in-profit condition: below the average is the
/// person's to choose, at or under the stop never ([`Invariant::BelowInvalidation`], owner
/// 2026-10-15). It raises the lot's 1R by its own risk at the stop in force
/// ([`human_add_budget`], owner-decision 9). Its fills raise nothing the person's stop does not
/// already hold.
fn on_human_add_requested(
    state: &PositionState,
    rung_id: &RungId,
    limit: Price,
    qty: Qty,
    order_id: &OrderId,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    refuse_if_unknown_buy(state)?;
    if state.kill() == KillState::Engaged {
        return Err(PositionError::InvariantViolated(
            Invariant::KillNewRiskBlocked,
        ));
    }
    if state.phase() == PositionPhase::Exiting {
        return Err(PositionError::InvariantViolated(
            Invariant::ExitNewRiskBlocked,
        ));
    }
    refuse_known_order_id(state, order_id)?;
    if state.sleeve() != Sleeve::Swing {
        return Err(PositionError::invalid_field(
            "human_add.sleeve",
            "only a SWING lot takes an add",
        ));
    }
    let stop = state.stop().ok_or_else(|| {
        PositionError::invalid_field(
            "human_add.stop",
            "an add is held to a stop the lot must have",
        )
    })?;
    whole_shares_positive("human_add.qty", qty)?;
    if limit.scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("human_add.limit"));
    }
    if state.qty().raw() <= 0 {
        return Err(PositionError::invalid_field(
            "human_add.held",
            "a lot holding no share takes no add",
        ));
    }
    let book = state.pyramid_book().ok_or_else(|| {
        PositionError::invalid_field(
            "human_add.base",
            "a lot opened by its fill has no order recording its base",
        )
    })?;
    if book.plan_live {
        return Err(PositionError::UnplannedAdd(
            "the plan's entry, main entry and ladder legs are finished before an add".to_owned(),
        ));
    }
    if book.add_live {
        return Err(PositionError::UnplannedAdd(
            "an add is still live; one add at a time".to_owned(),
        ));
    }
    if stop.raw() >= limit.raw() {
        return Err(PositionError::InvariantViolated(
            Invariant::BelowInvalidation,
        ));
    }
    let budget = human_add_budget(state, qty, limit)?;

    // Its per-share raise rides on the rung: the 1R gives back what it does not buy.
    let rung = LadderRung::new(rung_id.clone(), RungKind::Pyramid, limit, qty)?
        .with_human_risk(Some(Price::new(limit.raw() - stop.raw(), limit.scale())?))
        .with_order(
            OrderProgress::submitted(order_id.clone(), qty)?,
            RungStatus::Working,
        );
    let ladder = state.ladder().appended(rung)?;
    let reservation = state
        .reservation()
        .extended_for_order(qty)?
        .armed_for_submission()?;
    let intent = PositionIntent::order(
        Side::Buy,
        qty,
        Some(limit),
        Purpose::Add,
        Some(rung_id.clone()),
    )?;
    Ok((
        state
            .with_ladder(ladder)
            .with_reservation(reservation)
            .with_initial_risk_1r(budget),
        vec![intent],
        ReasonCode::TrancheAdded,
    ))
}

/// An absorption add ([`PositionEvent::AbsorbAddRequested`], FLOW-1018 §1-5): every new-risk
/// refusal of an add, then its own lines — its price over the stop in force
/// ([`Invariant::BelowInvalidation`]), the stop at or over the grant's floor, at most the shares
/// the trim sold, and the add's whole fill keeping the lot's open risk within the frozen 1R
/// ([`Invariant::RiskBudgetFixed`]). Its rung carries the grant's filing and floor
/// ([`crate::AbsorbMark`]) for the safety block; the 1R does not move.
fn on_absorb_add_requested(
    state: &PositionState,
    rung_id: &RungId,
    (limit, qty): (Price, Qty),
    order_id: &OrderId,
    grant: &crate::AbsorbGrant,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    refuse_if_unknown_buy(state)?;
    if state.kill() == KillState::Engaged {
        return Err(PositionError::InvariantViolated(
            Invariant::KillNewRiskBlocked,
        ));
    }
    if state.phase() == PositionPhase::Exiting {
        return Err(PositionError::InvariantViolated(
            Invariant::ExitNewRiskBlocked,
        ));
    }
    refuse_if_persons_lot(state, "absorption add")?;
    refuse_known_order_id(state, order_id)?;
    if state.sleeve() != Sleeve::Swing {
        return Err(PositionError::invalid_field(
            "absorb_add.sleeve",
            "only a SWING lot takes an add",
        ));
    }
    let stop = state.stop().ok_or_else(|| {
        PositionError::invalid_field(
            "absorb_add.stop",
            "an add is held to a stop the lot must have",
        )
    })?;
    whole_shares_positive("absorb_add.qty", qty)?;
    if limit.scale() != state.avg_price().scale() || grant.floor.scale() != limit.scale() {
        return Err(PositionError::ScaleMismatch("absorb_add.limit"));
    }
    if state.qty().raw() <= 0 {
        return Err(PositionError::invalid_field(
            "absorb_add.held",
            "a lot holding no share takes no add",
        ));
    }
    let book = state.pyramid_book().ok_or_else(|| {
        PositionError::invalid_field(
            "absorb_add.base",
            "a lot opened by its fill has no order recording its base",
        )
    })?;
    if book.plan_live {
        return Err(PositionError::UnplannedAdd(
            "the plan's entry, main entry and ladder legs are finished before an add".to_owned(),
        ));
    }
    if book.add_live {
        return Err(PositionError::UnplannedAdd(
            "an add is still live; one add at a time".to_owned(),
        ));
    }
    if book.adds_taken as usize >= crate::state::MAX_PYRAMID_ADDS {
        return Err(PositionError::UnplannedAdd(
            "three adds already (STRATEGY.md §7-1 최대 3회)".to_owned(),
        ));
    }
    if stop.raw() >= limit.raw() {
        return Err(PositionError::InvariantViolated(
            Invariant::BelowInvalidation,
        ));
    }
    // The stop is raised to the reclaim's floor first, never lowered to make room (AGENTS §2).
    if stop.raw() < grant.floor.raw() {
        return Err(PositionError::invalid_field(
            "absorb_add.floor",
            "the stop stands under the reclaim's floor: it is raised there before the add",
        ));
    }
    // Its cap: what the trim sold, on today's basis, the trim done.
    let (sold, done) = state.sold_now(&grant.trim).ok_or_else(|| {
        PositionError::invalid_field("absorb_add.trim", "the grant names no sell of this lot")
    })?;
    if !done {
        return Err(PositionError::invalid_field(
            "absorb_add.trim",
            "the trim still works: the add waits for it to end",
        ));
    }
    if qty.raw() > sold.raw() {
        return Err(PositionError::invalid_field(
            "absorb_add.qty",
            "an absorption add buys back at most the shares the trim sold",
        ));
    }
    // Once a filing: no other absorption add of it live or bought.
    if state.ladder().rungs().iter().any(|rung| {
        rung.counts_as_add()
            && rung
                .absorb()
                .is_some_and(|mark| mark.filing == grant.filing)
    }) {
        return Err(PositionError::UnplannedAdd(
            "an absorption add already answered this filing".to_owned(),
        ));
    }
    // The whole fill at the limit: the open risk `cost' − stop × qty'` within the frozen 1R.
    let new_qty = state
        .qty()
        .raw()
        .checked_add(qty.raw())
        .ok_or(PositionError::Overflow("absorb_add.new_qty"))?;
    let add_cost = checked_mul_qty_price("absorb_add.add_cost", qty, limit)?;
    let new_cost = state
        .cost_basis()
        .raw()
        .checked_add(add_cost.raw())
        .ok_or(PositionError::Overflow("absorb_add.new_cost"))?;
    let floor_value = i128::from(stop.raw()) * i128::from(new_qty);
    if i128::from(new_cost) - floor_value > i128::from(state.initial_risk_1r().raw()) {
        return Err(PositionError::InvariantViolated(Invariant::RiskBudgetFixed));
    }
    let rung = LadderRung::new(rung_id.clone(), RungKind::Pyramid, limit, qty)?
        .with_absorb(Some(crate::AbsorbMark {
            filing: grant.filing.clone(),
            floor: grant.floor,
        }))
        .with_order(
            OrderProgress::submitted(order_id.clone(), qty)?,
            RungStatus::Working,
        );
    let ladder = state.ladder().appended(rung)?;
    let reservation = state
        .reservation()
        .extended_for_order(qty)?
        .armed_for_submission()?;
    let intent = PositionIntent::order(
        Side::Buy,
        qty,
        Some(limit),
        Purpose::Add,
        Some(rung_id.clone()),
    )?;
    Ok((
        state.with_ladder(ladder).with_reservation(reservation),
        vec![intent],
        ReasonCode::AbsorbAdded,
    ))
}

/// The lot's 1R budget once a person adds `qty` at `limit` (owner-decision 9, lead 6e
/// 2026-10-15): the 1R raised by the add's own risk at the stop in force, `qty × (limit − stop)`
/// — a person's add is an explicit budget event; every other event keeps the 1R frozen
/// ([`Invariant::RiskBudgetFixed`]).
///
/// # Errors
///
/// A lot without a stop, a quantity that is not whole and positive, a limit off the lot's price
/// scale or not above the stop ([`Invariant::BelowInvalidation`]), or arithmetic past `i64`.
pub fn human_add_budget(
    state: &PositionState,
    qty: Qty,
    limit: Price,
) -> Result<Money, PositionError> {
    whole_shares_positive("human_add.qty", qty)?;
    let stop = state.stop().ok_or_else(|| {
        PositionError::invalid_field(
            "human_add.stop",
            "an add is held to a stop the lot must have",
        )
    })?;
    let budget = state.initial_risk_1r();
    if limit.scale() != stop.scale() || limit.scale() != budget.scale() {
        return Err(PositionError::ScaleMismatch("human_add.budget"));
    }
    let per_share = limit
        .raw()
        .checked_sub(stop.raw())
        .ok_or(PositionError::Overflow("human_add.per_share"))?;
    if per_share <= 0 {
        return Err(PositionError::InvariantViolated(
            Invariant::BelowInvalidation,
        ));
    }
    let raised = qty
        .raw()
        .checked_mul(per_share)
        .and_then(|risk| budget.raw().checked_add(risk))
        .ok_or(PositionError::Overflow("human_add.budget"))?;
    Ok(Money::new(raised, budget.scale())?)
}

/// `price` rounded **up** onto `grid`'s tick grid — the 1R raise's direction:
/// a breach is a price on the grid, so a stop between two ticks would fire one
/// tick below the level that keeps the loss inside 1R. No grid: unchanged.
fn tick_ceil(grid: Option<MarketId>, price: Price) -> Result<Price, PositionError> {
    match grid {
        None => Ok(price),
        Some(market) => round_to_market_tick(market, price, RoundMode::Up)
            .map_err(|err| PositionError::invalid_field("stop.tick_ceil", &err.to_string())),
    }
}

/// Refuses a system add on a person's lot ([`stock_domain::package::PositionPin::is_human_manual`],
/// lead 2026-10-18): the system adds no risk to it — its adds are the person's own
/// ([`PositionEvent::HumanAddRequested`]), its playbook only manages it. The host's tables never
/// ask one; this is the last line.
fn refuse_if_persons_lot(state: &PositionState, what: &str) -> Result<(), PositionError> {
    if state.pin().is_human_manual() {
        return Err(PositionError::UnplannedAdd(format!(
            "a person's lot takes no system {what}: its adds are the person's own"
        )));
    }
    Ok(())
}

/// Refuses a broker order id this lot already knows: a rung's, a reduce
/// order's or the entry's. One id names one order in one book
/// (`GPT-AUTO-CHECK-8c-0009` P0-3, IN-0024).
fn refuse_known_order_id(state: &PositionState, order_id: &OrderId) -> Result<(), PositionError> {
    if state.ladder().by_order(order_id).is_some() {
        return Err(PositionError::invalid_field(
            "add.order_id",
            "this order id is already attached to a rung",
        ));
    }
    if state.exit_orders().contains_key(order_id) {
        return Err(PositionError::invalid_field(
            "add.order_id",
            "this order id is already registered as a reduce order",
        ));
    }
    if state
        .entry()
        .is_some_and(|entry| entry.order_id() == order_id)
    {
        return Err(PositionError::invalid_field(
            "add.order_id",
            "this order id is already the lot's entry order",
        ));
    }
    Ok(())
}

fn whole_shares_positive(field: &'static str, qty: Qty) -> Result<(), PositionError> {
    if qty.scale() != 0 || qty.raw() <= 0 {
        return Err(PositionError::invalid_field(
            field,
            "must be a positive whole number of shares",
        ));
    }
    Ok(())
}

/// Writes one `PLANNED` rung off before any order was sent for it
/// ([`RungStatus::Discarded`]): the price traded through its level before it
/// rested, the plan was resolved another way, or its scenario ended.
///
/// No order existed, so nothing is cancelled and nothing is released — the
/// rung held a conditional claim only. A rung with an order is refused: an
/// order is withdrawn by a cancel the broker answers, never by this.
fn on_rung_discarded(
    state: &PositionState,
    tranche_idx: usize,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    let rung = state.ladder().rung(tranche_idx).ok_or_else(|| {
        PositionError::UnplannedAdd(format!("rung index {tranche_idx} is not in the plan"))
    })?;
    if rung.status() != RungStatus::Planned {
        return Err(PositionError::UnplannedAdd(format!(
            "rung {} is {} and was not merely planned",
            rung.id(),
            rung.status()
        )));
    }
    // A person's planned leg (owner ticket design 2026-10-19) gives the risk it raised back: the
    // 1R's settlement after every event (`human_budget_delta`).
    let ladder = state
        .ladder()
        .replace(tranche_idx, rung.with_status(RungStatus::Discarded))?;
    Ok((
        state.with_ladder(ladder),
        Vec::new(),
        ReasonCode::RungDiscarded,
    ))
}

/// Plans a `LADDER` leg again whose order ended with nothing bought
/// (`STRATEGY.md` §4-1 "미체결 DAY leg 는 재무장"): `REAPED`, no share filled —
/// back to `PLANNED` at its planned price and size, no order named, so its
/// claim is conditional again and nothing is sent. A leg that bought any
/// share, a leg still working, a main entry or a pyramid leg, a lot that is
/// leaving, closed or recovering, or one whose kill latch is engaged is
/// refused: a re-arm never adds risk the plan did not own, never repeats a
/// filled share, and never plans new risk under a kill.
fn on_rung_rearmed(state: &PositionState, tranche_idx: usize) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown_buy(state)?;
    if !matches!(state.phase(), PositionPhase::Open | PositionPhase::Reducing) {
        return Err(PositionError::UnplannedAdd(format!(
            "a {} lot re-arms no leg",
            state.phase()
        )));
    }
    if state.kill() == KillState::Engaged {
        return Err(PositionError::UnplannedAdd(
            "the kill latch is engaged: no leg is re-armed".to_string(),
        ));
    }
    let rung = state.ladder().rung(tranche_idx).ok_or_else(|| {
        PositionError::UnplannedAdd(format!("rung index {tranche_idx} is not in the plan"))
    })?;
    if rung.kind() != RungKind::Ladder
        || rung.status() != RungStatus::Reaped
        || rung.filled_qty() != 0
    {
        return Err(PositionError::UnplannedAdd(format!(
            "rung {} is a {} {} rung that bought {} shares: only a reaped ladder leg that bought nothing is re-armed",
            rung.id(),
            rung.kind(),
            rung.status(),
            rung.filled_qty()
        )));
    }
    // A leg a revision laid stays in its generation (D3); a person's leg keeps its per-share
    // raise and takes its risk again — the 1R's settlement after every event
    // (`human_budget_delta`, owner ticket design 2026-10-19).
    let fresh = LadderRung::new(
        rung.id().clone(),
        rung.kind(),
        rung.trigger_price(),
        rung.planned_qty(),
    )?
    .in_generation(rung.generation())
    .with_human_risk(rung.human_risk());
    let ladder = state.ladder().replace(tranche_idx, fresh)?;
    Ok((
        state.with_ladder(ladder),
        Vec::new(),
        ReasonCode::RungRearmed,
    ))
}

/// Plans a person's `ADD` legs ([`PositionEvent::HumanLegsPlanned`], owner ticket design
/// 2026-10-19): `legs` join the plan as its next generation of `PLANNED` ladder legs of the
/// person's shares ([`crate::LadderQuantities::DeclaredRising`]), each carrying its per-share risk
/// at the stop in force ([`LadderRung::human_risk`]), and the 1R rises by their risk - `Σ qty ×
/// (price − stop)`, owner-decision 9. Nothing is sent.
///
/// Refused as new risk is: on a lot closed, recovering or not open or reducing, under an unknown
/// buy or the kill latch; while a ladder leg or the main entry of the plan is planned or live
/// (one plan at a time); for no leg, a lot without a stop, and a leg at or under the stop
/// ([`Invariant::BelowInvalidation`]).
fn on_human_legs_planned(
    state: &PositionState,
    legs: &[RevisedLeg],
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    refuse_if_unknown_buy(state)?;
    if state.kill() == KillState::Engaged {
        return Err(PositionError::InvariantViolated(
            Invariant::KillNewRiskBlocked,
        ));
    }
    if !matches!(state.phase(), PositionPhase::Open | PositionPhase::Reducing) {
        return Err(PositionError::UnplannedAdd(format!(
            "a {} lot plans no person's leg",
            state.phase()
        )));
    }
    if legs.is_empty() {
        return Err(PositionError::invalid_field(
            "human_legs.legs",
            "a person's legs are at least one",
        ));
    }
    if let Some(live) = state.ladder().rungs().iter().find(|rung| {
        matches!(rung.kind(), RungKind::Ladder | RungKind::Main)
            && matches!(
                rung.status(),
                RungStatus::Planned | RungStatus::Working | RungStatus::CancelPending
            )
    }) {
        return Err(PositionError::UnplannedAdd(format!(
            "rung {} is {}: a person's legs are planned once the plan's are finished",
            live.id(),
            live.status()
        )));
    }
    let stop = state.stop().ok_or_else(|| {
        PositionError::invalid_field(
            "human_legs.stop",
            "a person's legs are held to a stop the lot must have",
        )
    })?;
    let budget = state.initial_risk_1r();
    if budget.scale() != stop.scale() {
        return Err(PositionError::ScaleMismatch("human_legs.budget"));
    }
    let mut raised = budget.raw();
    let mut rungs = Vec::with_capacity(legs.len());
    for leg in legs {
        whole_shares_positive("human_legs.qty", leg.planned_qty)?;
        if leg.trigger_price.scale() != stop.scale() {
            return Err(PositionError::ScaleMismatch("human_legs.trigger_price"));
        }
        let per_share = leg
            .trigger_price
            .raw()
            .checked_sub(stop.raw())
            .ok_or(PositionError::Overflow("human_legs.per_share"))?;
        if per_share <= 0 {
            return Err(PositionError::InvariantViolated(
                Invariant::BelowInvalidation,
            ));
        }
        raised = leg
            .planned_qty
            .raw()
            .checked_mul(per_share)
            .and_then(|risk| raised.checked_add(risk))
            .ok_or(PositionError::Overflow("human_legs.budget"))?;
        rungs.push(
            LadderRung::new(
                leg.id.clone(),
                RungKind::Ladder,
                leg.trigger_price,
                leg.planned_qty,
            )?
            .with_human_risk(Some(Price::new(per_share, stop.scale())?)),
        );
    }
    let ladder = state.ladder().with_person_legs(rungs)?;
    Ok((
        state
            .with_ladder(ladder)
            .with_initial_risk_1r(Money::new(raised, budget.scale())?),
        Vec::new(),
        ReasonCode::LadderRevised,
    ))
}

/// Lays a holding scenario revision's legs (`STRATEGY.md` §7-3 "새 E·새 다리", decision D3
/// 2026-10-14): every ladder leg still `PLANNED` is written off and `legs` join the plan as its
/// next generation ([`PlannedLadder`] checks their geometry within it). Nothing is sent.
///
/// Refused as new risk is: on a closed, recovering or leaving lot, under an unknown buy or the
/// kill latch. Refused too while a ladder leg's order is live — the revision replaces planned
/// legs only, so the working ones end first — on a lot without a stop, for a leg at or under
/// the stop, and when the legs' planned risk `Σ qty × (price − stop)` does not fit in the
/// frozen 1R less what is committed (filled, live and the entry's): that is
/// [`Invariant::RiskBudgetFixed`].
fn on_ladder_revised(
    state: &PositionState,
    scenario_revision_link: &str,
    legs: &[RevisedLeg],
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    refuse_if_unknown_buy(state)?;
    if !matches!(state.phase(), PositionPhase::Open | PositionPhase::Reducing) {
        return Err(PositionError::UnplannedAdd(format!(
            "a {} lot lays no leg",
            state.phase()
        )));
    }
    if state.kill() == KillState::Engaged {
        return Err(PositionError::UnplannedAdd(
            "the kill latch is engaged: no leg is laid".to_string(),
        ));
    }
    if scenario_revision_link.is_empty() || scenario_revision_link.len() > 512 {
        return Err(PositionError::invalid_field(
            "ladder_revised.scenario_revision_link",
            "names the scenario revision, in at most 512 bytes",
        ));
    }
    if let Some(live) = state.ladder().rungs().iter().find(|rung| {
        rung.kind() == RungKind::Ladder
            && matches!(
                rung.status(),
                RungStatus::Working | RungStatus::CancelPending
            )
    }) {
        return Err(PositionError::UnplannedAdd(format!(
            "ladder leg {} is {}: a revision lays its legs once the working ones end",
            live.id(),
            live.status()
        )));
    }
    // A person's planned legs are theirs (owner ticket design 2026-10-19): no revision writes
    // them off.
    if let Some(person) = state.ladder().rungs().iter().find(|rung| {
        rung.kind() == RungKind::Ladder
            && rung.status() == RungStatus::Planned
            && rung.human_risk().is_some()
    }) {
        return Err(PositionError::UnplannedAdd(format!(
            "ladder leg {} is a person's: a revision lays no legs over them",
            person.id()
        )));
    }
    let Some(stop) = state.stop() else {
        return Err(PositionError::UnplannedAdd(
            "a lot without a stop lays no leg".to_string(),
        ));
    };
    let budget = state.initial_risk_1r();
    if budget.scale() != stop.scale() {
        return Err(PositionError::ScaleMismatch("ladder_revised.budget"));
    }
    let mut planned: i64 = 0;
    let mut rungs = Vec::with_capacity(legs.len());
    for leg in legs {
        if leg.trigger_price.scale() != stop.scale() {
            return Err(PositionError::ScaleMismatch("ladder_revised.trigger_price"));
        }
        let per_share = leg
            .trigger_price
            .raw()
            .checked_sub(stop.raw())
            .ok_or(PositionError::Overflow("ladder_revised.risk"))?;
        if per_share <= 0 {
            return Err(PositionError::UnplannedAdd(format!(
                "leg {} at {} is not above the stop {}",
                leg.id,
                leg.trigger_price.raw(),
                stop.raw()
            )));
        }
        rungs.push(LadderRung::new(
            leg.id.clone(),
            RungKind::Ladder,
            leg.trigger_price,
            leg.planned_qty,
        )?);
        let risk = leg
            .planned_qty
            .raw()
            .checked_mul(per_share)
            .ok_or(PositionError::Overflow("ladder_revised.risk"))?;
        planned = planned
            .checked_add(risk)
            .ok_or(PositionError::Overflow("ladder_revised.risk"))?;
    }
    let headroom = budget
        .raw()
        .checked_sub(state.total_committed_risk()?.raw())
        .ok_or(PositionError::Overflow("ladder_revised.headroom"))?;
    if planned > headroom {
        return Err(PositionError::InvariantViolated(Invariant::RiskBudgetFixed));
    }
    let ladder = state.ladder().revised(rungs)?;
    Ok((
        state.with_ladder(ladder),
        Vec::new(),
        ReasonCode::LadderRevised,
    ))
}

// ── exits ────────────────────────────────────────────────────────────────────

/// Leaves the lot: a full sell of everything held.
///
/// The sell is only half of leaving. A buy still working would keep adding to
/// the lot after it has sold out, so the transition that emits this exit also
/// asks every working buy to cancel ([`reap_working_buys`], applied at the end
/// of [`reduce_position`] to every full exit, the policy's included). A lot
/// that holds nothing yet — its entry still working — has nothing to sell, and
/// leaving it is exactly that cancel.
fn on_exit_requested(
    state: &PositionState,
    reason: ExitReason,
) -> Result<Mechanical, PositionError> {
    // Under unknown broker truth an exit request does not become an order: we
    // do not know what to sell. It locks the reservation for recovery instead
    // (owner decision, GPT-REPLY-8c-0002 §2 — release is forbidden here).
    if state.phase() == PositionPhase::UnknownRecovery {
        let reservation = if state
            .reservation()
            .saga()
            .can_transition(SagaState::RecoveryLock)
        {
            state.reservation().transition(SagaState::RecoveryLock)?
        } else {
            state.reservation().clone()
        };
        return Ok((
            state.with_reservation(reservation),
            Vec::new(),
            ReasonCode::AwaitingReconcile,
        ));
    }
    if state.phase().is_terminal() {
        return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
    }
    if state.qty().raw() == 0 {
        let (next, reaps) = reap_working_buys(state)?;
        if reaps.is_empty() {
            // Every live buy already has its cancel in flight.
            return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
        }
        return Ok((next, reaps, ReasonCode::CancelRequested));
    }

    let (purpose, code) = match reason {
        ExitReason::Protective => (Purpose::ProtectiveExit, ReasonCode::ProtectiveExit),
        _ => (Purpose::Exit, ReasonCode::ExitEmitted),
    };
    let intent = PositionIntent::order(Side::Sell, state.qty(), None, purpose, None)?;
    Ok((
        state
            .with_phase(PositionPhase::Exiting)
            .with_protection_due(None),
        vec![intent],
        code,
    ))
}

// ── sleeve ───────────────────────────────────────────────────────────────────

fn on_sleeve_change(
    state: &PositionState,
    to: Sleeve,
    ctx: &PolicyContext,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    if to == state.sleeve() {
        return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
    }
    if state.sleeve() == Sleeve::Accumulate && to == Sleeve::Swing {
        return Err(PositionError::InvariantViolated(Invariant::SleeveDowngrade));
    }

    // §7-3: promotion carries the remaining lot forward. An unknown mark blocks
    // it the same way a losing one does — "모르면 보류".
    match state.mark() {
        Some(mark) if mark.raw() < state.avg_price().raw() => {
            return Err(PositionError::InvariantViolated(
                Invariant::PromotionWhileLosing,
            ));
        }
        None => {
            return Err(PositionError::PromotionGateNotMet("mark unknown"));
        }
        Some(_) => {}
    }
    let gate = ctx.promotion_gate();
    if !gate.allows_promotion() {
        return Err(PositionError::PromotionGateNotMet(gate.first_unmet()));
    }
    let intent = PositionIntent::SleevePromoted {
        from: state.sleeve(),
        to,
    };
    Ok((
        state.with_sleeve(to),
        vec![intent],
        ReasonCode::SleevePromoted,
    ))
}

// ── exit orders ──────────────────────────────────────────────────────────────

/// Registers the broker order a reduce intent became.
///
/// The SELL-side mirror of a rung's submitted order. Until an order is here it
/// cannot reduce the position at all, which is the whole point: the identity
/// execution already holds is the identity the position book has to hold too
/// (`GPT-AUTO-CHECK-0010` P0, IN-0024, `STRATEGY.md` §14).
///
/// Two conservation rules, both checked before anything is stored:
///
/// * The registry may never promise more shares than the position holds —
///   `Σ outstanding + qty <= position qty`. An exit plan that sells more than
///   is held is a short, and nothing in this crate opens one.
/// * Re-registering the same order id is idempotent only when it says the same
///   thing. Different terms under one id would silently raise or lower a
///   ceiling that fills are already being judged against.
///
/// # A registered order sets the phase it works under
///
/// `EXITING` is "a full exit is working" and `REDUCING` "a reduce is working"
/// ([`PositionPhase`]), so the registration that puts one at the broker puts
/// the lot in that phase — an `EXIT` or `PROTECTIVE_EXIT` order makes it
/// `EXITING`, a `REDUCE` raises an `OPEN` lot to `REDUCING` — and nothing is
/// lowered by it. Without the rule a replaced exit ran with the §7-1 lattice
/// open: the first exit order's cancellation settled the lot back to `OPEN`,
/// its replacement registered without moving it, and the next breach tick
/// proposed a second full exit on top of the working one (safety audit S2-1).
fn on_exit_order_submitted(
    state: &PositionState,
    order_id: &OrderId,
    qty: Qty,
    purpose: Purpose,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    let order = ExitOrder::submitted(qty, purpose)?;

    // The ladder owns the same id space. See `on_add_requested` for the rule
    // and `GPT-AUTO-CHECK-8c-0009` P0-3 for what an overlap cost.
    if state.ladder().by_order(order_id).is_some() {
        return Err(PositionError::invalid_field(
            "exit_order.order_id",
            "this order id is already attached to a ladder rung",
        ));
    }
    if state
        .entry()
        .is_some_and(|entry| entry.order_id() == order_id)
    {
        return Err(PositionError::invalid_field(
            "exit_order.order_id",
            "this order id is already the lot's entry order",
        ));
    }

    if let Some(existing) = state.exit_orders().get(order_id) {
        if existing.qty() == qty && existing.purpose() == purpose {
            // A replayed submission of the same order: idempotent, and it does
            // not reset the fills already attributed to it.
            return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
        }
        return Err(PositionError::invalid_field(
            "exit_order",
            "this order id is already registered with different terms",
        ));
    }

    let promised = state
        .exit_outstanding_raw()
        .checked_add(qty.raw())
        .ok_or(PositionError::Overflow("exit_order.outstanding"))?;
    if promised > state.qty().raw() {
        return Err(PositionError::ConservationViolated {
            order: order_id.to_string(),
            detail: format!(
                "reduce orders would promise {promised} shares of the {} held",
                state.qty().raw()
            ),
        });
    }

    let phase = match (purpose, state.phase()) {
        (Purpose::Exit | Purpose::ProtectiveExit, _) => PositionPhase::Exiting,
        (Purpose::Reduce, PositionPhase::Open) => PositionPhase::Reducing,
        (_, current) => current,
    };
    Ok((
        state
            .with_exit_order(order_id.clone(), order)
            .with_phase(phase),
        Vec::new(),
        ReasonCode::ExitOrderRegistered,
    ))
}

/// Records the broker's confirmed cancellation on a registered reduce order.
///
/// Registration promises shares: `Σ outstanding ≤ position qty`, so until this
/// event existed a cancelled exit order went on promising its whole unfilled
/// size and every later exit was refused for the rest of the lot's life
/// (`GPT-AUTO-CHECK-0010` 잔여). [`crate::ExitOrder::outstanding_raw`] now
/// subtracts the cancellation, so the ceiling moves by arithmetic rather than
/// by a second rule.
///
/// Three refusals, and they are the SELL-side form of the ones
/// `stock_execution`'s `observed_cancelled` makes:
///
/// * An order this position never registered. It is not a cancellation of
///   anything this book can reason about, and inventing a row for it would let
///   an unregistered id raise the exit ceiling — the inverse of the hole
///   `ExitOrderSubmitted` closed.
/// * A figure below the one already held. The quantity is cumulative, which is
///   what makes a redelivered broker answer resolve the same shares rather
///   than twice as many, and cumulative means monotone.
/// * `filled + cancelled` above the order's size — more shares accounted for
///   than the order was ever sent for.
///
/// Nothing about the position's own quantity, cost or capital moves here: a
/// cancellation is the absence of a sale, not a sale. The phase does: a
/// cancellation that leaves the order nothing to work settles it
/// ([`settled_phase`]), so a discretionary exit the broker killed no longer
/// leaves the lot `EXITING` — with the §7-1 lattice closed — for the rest of
/// its life. One that leaves shares working changes nothing.
fn on_exit_order_cancelled(
    state: &PositionState,
    order_id: &OrderId,
    cancelled_qty: Qty,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;

    let Some(existing) = state.exit_orders().get(order_id) else {
        return Err(PositionError::invalid_field(
            "exit_order_cancelled.order_id",
            &format!("order {order_id} is not a registered reduce order"),
        ));
    };
    let cancelled = existing
        .with_cancelled(cancelled_qty)
        .map_err(|err| under_order(err, order_id))?;
    if &cancelled == existing {
        // The same cumulative figure restated: the broker is repeating itself.
        return Ok((state.clone(), Vec::new(), ReasonCode::NoChange));
    }

    let mut next = state.with_exit_order(order_id.clone(), cancelled);
    if cancelled.is_done() {
        let phase = settled_phase(state.phase(), cancelled.purpose(), next.qty(), &next);
        next = next.with_phase(phase);
    }
    Ok((next, Vec::new(), ReasonCode::ExitOrderCancelled))
}

// ── fills ────────────────────────────────────────────────────────────────────

/// Applies a fill to the book.
///
/// Every fill names its broker order and states its side. A buy is attributed
/// to the rung that submitted that order, or to the lot's entry order; a sell
/// is attributed to the [`crate::ExitOrder`] registered under it by
/// [`PositionEvent::ExitOrderSubmitted`]. Attribution is by order id, never by
/// balance difference (`STRATEGY.md` §14 "rung 귀속은 잔고 차분이 아니라
/// order_id 로만"), and the order's own remainder is the ceiling — not the
/// shared reservation.
///
/// # A sell nobody sent does not shrink the book
///
/// A sell naming an order this position never registered is not a smaller
/// position: it is a statement the book cannot attribute. It takes the same
/// path a lost acknowledgement takes — `UNKNOWN_RECOVERY`, quantity and
/// reservation frozen, nothing emitted — because the same thing is true in
/// both cases: broker truth about this position is no longer established
/// (`GPT-AUTO-CHECK-0010` P0, IN-0024).
///
/// # A repeat is judged by what it says
///
/// The `fill_id` alone does not decide anything. The lot keeps the facts each
/// applied fill stated ([`crate::fill::FillLedger`]) and the repeat is judged
/// against them, because IN-0053 separates the two things a reused id can
/// mean:
///
/// * **exactly the same statement** — the restart replay. Refused with
///   [`PositionError::DuplicateFill`], which moves quantity and capital by
///   zero, exactly as before this ledger existed.
/// * **a different statement** — a late revision or a broker contradiction.
///   Adopting either number would be a guess, and filing it as a duplicate
///   would hide the contradiction behind the ordinary replay path
///   (`GPT-AUTO-CHECK-0008` P1-2). The lot instead goes to
///   `UNKNOWN_RECOVERY` with its reservation recovery-locked and emits
///   nothing — the same answer a lost acknowledgement gets, because it is the
///   same condition: broker truth is no longer known.
///
/// The body is validated **before** the ledger is asked, because a malformed
/// message is not an idempotent replay of a well-formed one
/// (`IMP-CODE-RULES` §7).
fn on_fill(
    state: &PositionState,
    fill_id: &FillId,
    order_id: &OrderId,
    side: Side,
    (filled_qty, remaining_qty): (Qty, Option<Qty>),
    price: Price,
    grid: Option<MarketId>,
) -> Result<Mechanical, PositionError> {
    refuse_if_closed(state)?;
    refuse_if_unknown(state)?;
    if price.scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("fill.price"));
    }
    if filled_qty.scale() != 0 || filled_qty.raw() <= 0 {
        return Err(PositionError::invalid_field(
            "fill.qty",
            "must be a positive whole number of shares",
        ));
    }
    // The side is the broker's own statement, so one id cannot be counted once
    // as a buy and once as a sell; the order id and the stated remainder are
    // part of the statement too, so the same id re-attributed to another
    // broker order is a contradiction rather than a replay — on the sell side
    // as much as on the buy side.
    let facts = FillFacts::stated(
        side,
        filled_qty,
        price,
        None,
        Some(order_id.clone()),
        remaining_qty,
    )?;
    match state.fills().check(fill_id, &facts) {
        FillVerdict::ExactDuplicate => {
            return Err(PositionError::DuplicateFill(fill_id.to_string()));
        }
        // Same condition as a lost acknowledgement — broker truth is no
        // longer known — so it gets the same answer: freeze the book, mark
        // the reservation unknown (its quantities do not move) and emit
        // nothing until an attributed `Reconciled` settles which statement
        // was true.
        // SB-50: never the unknown-buy carve-out — two statements of one fill
        // disagree, so no held quantity is confirmed: the lot freezes.
        FillVerdict::Conflict { .. } => return on_lost_ack(state, None),
        FillVerdict::New => {}
    }
    let scale = state.avg_price().scale();
    let code = if remaining_qty.is_some_and(|r| r.raw() > 0) {
        ReasonCode::PartialFillApplied
    } else {
        ReasonCode::FillApplied
    };

    match side {
        Side::Sell => {
            // Attribution first: only an order this position registered may
            // reduce it. An unregistered one is refused *before* any
            // arithmetic, and refused into recovery rather than into an error,
            // because an unattributable sell means broker truth is no longer
            // established — the same condition `LostAck` reports.
            let Some(exit_order) = state.exit_orders().get(order_id) else {
                return on_lost_ack(state, None);
            };

            // The order already carries shares reconciliation counted without
            // an identity, so this fill has two possible meanings and the
            // difference is worth 20 shares of the position: it is either the
            // *name* of a sale already applied, or a further one. Nothing here
            // can tell them apart — only broker truth can, by saying which
            // fills its cumulative counts — so the fill is held rather than
            // applied and the lot goes to `UNKNOWN_RECOVERY` until an
            // attributed `Reconciled` decides. Applying it and asking later is
            // what sold the same shares twice (`GPT-AUTO-CHECK-8c-0008` P0-1).
            if exit_order.unnamed_filled().raw() > 0 {
                let (frozen, intents, _) = on_lost_ack(state, None)?;
                return Ok((
                    frozen.with_pending_fill(fill_id.clone(), facts)?,
                    intents,
                    ReasonCode::AwaitingReconcile,
                ));
            }

            let purpose = exit_order.purpose();
            let exit_order = exit_order
                .apply_fill(filled_qty)
                .map_err(|err| under_order(err, order_id))?;
            // Sell fill: quantity falls, the per-share cost basis does not move.
            if filled_qty.raw() > state.qty().raw() {
                return Err(PositionError::invalid_field(
                    "fill.qty",
                    "sell fill exceeds the position",
                ));
            }
            let new_qty = Qty::new(state.qty().raw() - filled_qty.raw(), 0)?;
            let new_cost = if new_qty.raw() == 0 {
                Money::new(0, scale)?
            } else {
                let sold = checked_mul_qty_price("fill.sold_cost", filled_qty, state.avg_price())?;
                Money::new((state.cost_basis().raw() - sold.raw()).max(0), scale)?
            };
            let mut next = state
                .with_book(new_qty, new_cost, state.avg_price())
                .with_exit_order(order_id.clone(), exit_order)
                .with_applied_fill(fill_id.clone(), facts)?;
            // A sale that empties the lot while a buy is still working does not
            // close it over that buy: the buy could fill after the close into
            // a book that refuses it, leaving shares at the broker nothing
            // tracks. It is asked to cancel instead, and the lot stays open
            // until it is gone (safety audit S2-2).
            let mut intents = Vec::new();
            if new_qty.raw() == 0 {
                next = next.with_protection_due(None);
                let (reaped, reaps) = reap_working_buys(&next)?;
                next = reaped;
                intents = reaps;
            }
            // The fill that finishes its order settles the phase; a part-fill
            // leaves the reduce or exit in progress. A flat lot is always
            // settled — it closes, or, with a buy still live, it stays open.
            if exit_order.is_done() || new_qty.raw() == 0 {
                let phase = settled_phase(state.phase(), purpose, new_qty, &next);
                next = next.with_phase(phase);
            }
            Ok((next, intents, code))
        }
        Side::Buy => {
            let id = order_id;
            let at = find_buy_order(state, id)
                .ok_or_else(|| PositionError::UnattributedFill(id.to_string()))?;
            let (status, order) = buy_progress(state, at)?;
            if !status.is_open() {
                return Err(PositionError::UnplannedAdd(format!(
                    "order {id} is {status} and cannot take a fill"
                )));
            }

            // The order already carries shares reconciliation counted without
            // an identity, so this fill is either the *name* of one of them or
            // a further purchase, and the order's own conservation equation
            // cannot tell them apart — it passed either way, and 105 broker
            // shares became a local 110 (`GPT-AUTO-CHECK-8c-0009` P0-2). The
            // SELL side has held such a fill since `GPT-AUTO-CHECK-8c-0008`
            // P0-1; the BUY side does the same thing here, and the next
            // attributed `Reconciled` decides it by the same rule.
            if order.unnamed_filled().raw() > 0 {
                let (frozen, intents, _) = on_lost_ack(state, None)?;
                return Ok((
                    frozen.with_pending_fill(fill_id.clone(), facts)?,
                    intents,
                    ReasonCode::AwaitingReconcile,
                ));
            }

            // The order's own conservation equation, checked rather than
            // trusted: `filled + remaining == remaining before`.
            let before = order.remaining_qty().raw();
            let claimed = match remaining_qty {
                Some(rest) => filled_qty.raw() + rest.raw(),
                None => filled_qty.raw(),
            };
            if claimed != before {
                return Err(PositionError::ConservationViolated {
                    order: id.to_string(),
                    detail: format!(
                        "filled {} + remaining {} must equal the outstanding {before}",
                        filled_qty.raw(),
                        claimed - filled_qty.raw()
                    ),
                });
            }
            let progress = order.apply_fill(filled_qty)?;
            // A cancel in flight survives a partial fill: the intent does not
            // disappear because the broker filled part of the order first
            // (owner decision 1).
            let status = if progress.is_done() {
                RungStatus::Filled
            } else {
                status
            };

            let new_qty = Qty::new(
                state
                    .qty()
                    .raw()
                    .checked_add(filled_qty.raw())
                    .ok_or(PositionError::Overflow("fill.qty"))?,
                0,
            )?;
            let add_cost = checked_mul_qty_price("fill.add_cost", filled_qty, price)?;
            let new_cost = Money::new(
                state
                    .cost_basis()
                    .raw()
                    .checked_add(add_cost.raw())
                    .ok_or(PositionError::Overflow("fill.cost_basis"))?,
                scale,
            )?;
            // The displayed average rounds **up**; risk is computed from the
            // exact cost, so the rounding cannot drift the budget.
            let new_avg = Price::new(ceil_div(new_cost.raw(), new_qty.raw()), scale)?;

            let reservation = state.reservation().commit_filled(filled_qty)?;

            let mut next = with_buy_progress(
                &state.with_book(new_qty, new_cost, new_avg),
                at,
                progress,
                status,
            )?
            .with_reservation(reservation)
            .with_applied_fill(fill_id.clone(), facts)?;

            // §7 "불타기 수학": after an add the stop moves to
            // `new_avg − 1R/new_qty` when that is higher than the current stop.
            // Raise-only, so a ladder leg that lowers the required stop leaves
            // the stop where it is.
            let mut intents = Vec::new();
            if state.stop().is_some()
                && let Some(required) = next.required_stop_for(new_qty, new_cost, scale)?
                && let required = tick_ceil(grid, required)?
                && next.stop().is_some_and(|s| required.raw() > s.raw())
            {
                intents.push(PositionIntent::StopMoved {
                    from: next.stop(),
                    to: required,
                });
                next = next.with_stop(required);
            }
            Ok((next, intents, code))
        }
    }
}

// ── recovery ─────────────────────────────────────────────────────────────────

/// Broker truth was lost. The book freezes: no quantity change, no release, no
/// intent. Only an **attributed** [`PositionEvent::Reconciled`] leaves it.
fn on_lost_ack(
    state: &PositionState,
    order_id: Option<&OrderId>,
) -> Result<Mechanical, PositionError> {
    // SB-50 (`STRATEGY.md` §14): a lost ack on one of this lot's open buys,
    // while it holds confirmed shares, freezes nothing — the buy is marked
    // unknown, its claim stays as it was, every sell up to the held shares
    // stays possible and no new buy goes until the buy resolves. A sell's, a
    // flat lot's or an unattributable lost ack freezes the lot as before.
    if state.phase() != PositionPhase::UnknownRecovery
        && !state.phase().is_terminal()
        && state.qty().raw() > 0
        && let Some(id) = order_id
        && let Some(at) = find_buy_order(state, id)
        && buy_progress(state, at)?.0.is_open()
    {
        let mut unknown = state.unknown_buys().clone();
        unknown.insert(id.clone());
        return Ok((
            state.with_unknown_buys(unknown),
            Vec::new(),
            ReasonCode::AwaitingReconcile,
        ));
    }
    let reservation = if state
        .reservation()
        .saga()
        .can_transition(SagaState::Unknown)
    {
        state.reservation().transition(SagaState::Unknown)?
    } else {
        state.reservation().clone()
    };
    // An unknown buy stays unknown through the freeze (`prune_unknown_buys`).
    Ok((
        state
            .with_phase(PositionPhase::UnknownRecovery)
            .with_reservation(reservation),
        Vec::new(),
        ReasonCode::AwaitingReconcile,
    ))
}

/// Orders the broker may still be working on this position's behalf.
///
/// Two kinds, because this position sends two kinds of order:
///
/// * A **buy** order — a rung's, or the entry's — is live while it is open,
///   `Working` or `CancelPending`. Both can still fill, so both still need
///   their remainder reserved. This is deliberately *not*
///   [`crate::PlannedLadder::open`], which answers the narrower question "what
///   does a kill have to ask to cancel" and therefore skips the rungs whose
///   cancel is already in flight.
/// * A registered [`ExitOrder`] is live while it still has shares
///   outstanding. It owns no *capital* — a sell reserves nothing — but it owns
///   part of the position's **sell capacity**, and a reconciliation that
///   leaves it out is as silent about it as one that leaves out a rung. Until
///   this list named them, a lost acknowledgement on a reduce order had no
///   legal way out of `UNKNOWN_RECOVERY` at all (`GPT-AUTO-CHECK-0012` P0).
fn live_order_ids(state: &PositionState) -> Vec<OrderId> {
    let rungs = state
        .ladder()
        .rungs()
        .iter()
        .filter(|rung| rung.status().is_open())
        .filter_map(|rung| rung.order().map(|order| order.order_id().clone()));
    let entry = state
        .entry()
        .filter(|entry| entry.status().is_open())
        .map(|entry| entry.order_id().clone());
    let exits = state
        .exit_orders()
        .iter()
        .filter(|(_, order)| order.outstanding_raw() > 0)
        .map(|(order_id, _)| order_id.clone());
    rungs.chain(entry).chain(exits).collect()
}

/// How one reconciled order's filled quantity divides between the fills that
/// name it and the shares nothing names.
struct Attribution {
    /// Held fills this truth promotes to applied, in the order they were
    /// judged.
    named: Vec<FillId>,
    /// `unnamed_filled` the order carries afterwards.
    unnamed: i64,
}

/// Decides what the fills held against one broker order are, given what the
/// broker now says that order has filled.
///
/// One rule, both sides of the book. `counted_fill_ids` states the fills the
/// broker's **current** `cumulative_filled` already includes — that is the
/// field's own definition ([`ReconciledOrder::counted_fill_ids`]) — so the
/// judgment reads it literally rather than inferring an "old versus new" slot
/// from quantity (`GPT-AUTO-CHECK-8c-0009` P0-1):
///
/// ```text
/// pool          = unnamed_before + delta
/// promoted      = { pending fills of this order named in counted_fill_ids }
/// unnamed_after = pool − Σ promoted qty
/// ```
///
/// | `delta` | `counted_fill_ids` | a pending fill of this order | outcome |
/// |---|---|---|---|
/// | `>= 0` | `None` | any | promoted 0; the whole delta joins the unnamed pool and every pending fill stays pending |
/// | `>= 0` | `Some`, naming it | that one | promoted: it moves into [`PositionState::fills`] and the unnamed pool falls by its quantity |
/// | `>= 0` | `Some`, not naming it | that one | stays pending — the broker said its cumulative does not include it |
/// | `>= 0` | either | `Σ promoted > pool` | [`PositionError::ConservationViolated`] |
///
/// Promotion is **attribution only**: it moves no quantity and no cost. The
/// quantity of record already moved — the broker's own cumulative on the
/// order, and `truth.qty` on the position — so naming a share does not sell or
/// buy it a second time.
///
/// Only the *held* fills are judged here. A `Some` list that leaves out a fill
/// already **applied** never reaches this function: [`on_reconciled`] refuses
/// the whole answer first, because a broker whose cumulative excludes a share
/// this book has counted is contradicting the book's identity rather than
/// resolving it (`ASTRA-f82168f4` P1-4).
fn judge_held_fills(
    state: &PositionState,
    order_id: &OrderId,
    side: Side,
    unnamed_before: i64,
    delta: i64,
    counted_fill_ids: Option<&[FillId]>,
) -> Result<Attribution, PositionError> {
    let pool = unnamed_before
        .checked_add(delta)
        .ok_or(PositionError::Overflow("reconciled.unnamed_pool"))?;
    if pool < 0 {
        return Err(PositionError::ConservationViolated {
            order: order_id.to_string(),
            detail: format!(
                "the reconciled cumulative falls {} shares below the shares \
                 counted without a fill id",
                -pool
            ),
        });
    }

    let mut named: Vec<FillId> = Vec::new();
    let mut promoted_qty: i64 = 0;
    for fill_id in state.pending_fills().ids() {
        let Some(facts) = state.pending_fills().get(fill_id) else {
            continue;
        };
        if facts.side() != side || facts.order_id() != Some(order_id) {
            continue;
        }
        // An unstated list is not an empty one, and neither of them names a
        // fill: `None` is a broker that carried no fill identity at all, so
        // nothing it says puts a held fill inside its cumulative.
        let counted = match counted_fill_ids {
            None => false,
            Some(ids) => ids.contains(fill_id),
        };
        if !counted {
            continue;
        }
        named.push(fill_id.clone());
        promoted_qty = promoted_qty
            .checked_add(facts.qty().raw())
            .ok_or(PositionError::Overflow("reconciled.promoted_qty"))?;
    }

    if promoted_qty > pool {
        return Err(PositionError::ConservationViolated {
            order: order_id.to_string(),
            detail: format!(
                "the fills the broker counted name {promoted_qty} shares of the \
                 {pool} it counted without a fill id"
            ),
        });
    }
    Ok(Attribution {
        named,
        unnamed: pool - promoted_qty,
    })
}

/// Moves the named fills out of the held ledger and into the applied one.
///
/// Both ledgers are rebuilt rather than edited in place: [`FillLedger`] has no
/// removal, which is deliberate — an applied fill is never unapplied — so the
/// held ledger is written again from the rows that were not promoted.
fn promote_fills(
    state: &PositionState,
    promoted: &[FillId],
) -> Result<(FillLedger, FillLedger), PositionError> {
    let mut fills = state.fills().clone();
    let mut pending = FillLedger::new();
    for fill_id in state.pending_fills().ids() {
        let Some(facts) = state.pending_fills().get(fill_id) else {
            continue;
        };
        if promoted.contains(fill_id) {
            fills.record(fill_id.clone(), facts.clone())?;
        } else {
            pending.record(fill_id.clone(), facts.clone())?;
        }
    }
    Ok((fills, pending))
}

/// The lifecycle phase broker truth leaves the lot in.
///
/// Derived from the registry rather than assumed: [`PositionPhase::Reducing`]
/// is "a reduce is working" and [`PositionPhase::Exiting`] is "a full exit is
/// working" ([`PositionPhase`]), and a reconciliation that ends with 50 shares
/// of a full exit still at the broker has not stopped that being true. Writing
/// `Open` regardless dropped the manager lock a full exit holds
/// (`GPT-AUTO-CHECK-8c-0009` P1-6).
///
/// | broker net | outstanding exit orders | buy orders | phase |
/// |---|---|---|---|
/// | `0` | any | one still live | `Open` — it can still buy into the lot |
/// | `0` | any | none live | `Closed` |
/// | `> 0` | one is `EXIT` or `PROTECTIVE_EXIT` | any | `Exiting` |
/// | `> 0` | only `REDUCE` | any | `Reducing` |
/// | `> 0` | none | any | `Open` |
///
/// No new state and no new field: [`ExitOrder::purpose`],
/// [`ExitOrder::outstanding_raw`] and the buy orders' statuses are all
/// already the books' own. `lot` is read for its books only — the rungs, the
/// entry and the exit registry as they stand after the step that settles the
/// phase; the net is the caller's.
fn reconciled_phase(net: Qty, lot: &PositionState) -> PositionPhase {
    if net.raw() == 0 {
        if lot.has_live_buy() {
            return PositionPhase::Open;
        }
        return PositionPhase::Closed;
    }
    let working = || {
        lot.exit_orders()
            .values()
            .filter(|o| o.outstanding_raw() > 0)
    };
    if working().any(|order| matches!(order.purpose(), Purpose::Exit | Purpose::ProtectiveExit)) {
        return PositionPhase::Exiting;
    }
    if working().next().is_some() {
        return PositionPhase::Reducing;
    }
    PositionPhase::Open
}

/// The phase once one registered reduce order has stopped working — filled
/// out, or cancelled down to nothing live.
///
/// `REDUCING` and `EXITING` used to be left only through an attributed
/// `Reconciled`: a take-profit that filled, or an exit the broker confirmed
/// cancelled, left the lot claiming a working order forever, and under
/// `EXITING` the §7-1 lattice is closed. Local fills and cancellations are not
/// broker truth about the whole lot, so this does not pretend a
/// reconciliation happened; it reads the same registry by the same rule
/// ([`reconciled_phase`]) at the moment that registry changes.
///
/// One exception, and it is the next failure boundary of the rule: a `REDUCE`
/// order finishing while the lot is `EXITING` does not end the exit. A full
/// exit cannot be registered while a take-profit still promises shares, so
/// the runner cancels the take-profit first and registers the exit second
/// (cancel first, then replace); the take-profit's end is the exit making
/// room, not the exit finishing. Only an exit-purpose order resolving can
/// release `EXITING`, and only when no other exit-purpose order is still
/// working ([`reconciled_phase`]) — a flat lot is settled whatever finished.
fn settled_phase(
    current: PositionPhase,
    finished: Purpose,
    net: Qty,
    lot: &PositionState,
) -> PositionPhase {
    if current == PositionPhase::Exiting && finished == Purpose::Reduce && net.raw() > 0 {
        return PositionPhase::Exiting;
    }
    reconciled_phase(net, lot)
}

/// Resolves one buy order — a rung's or the entry's — against its reconciled
/// allocation, by one rule for both books.
///
/// A reconciliation that raises the order's cumulative without naming a fill
/// leaves that many shares unnamed, and a late named BUY fill on the order is
/// then held rather than applied twice (`GPT-AUTO-CHECK-8c-0009` P0-2).
///
/// The cumulative figures only grow ([`OrderProgress::refuse_regression`]):
/// broker truth that un-buys or un-cancels shares contradicts the book rather
/// than correcting it, on this side exactly as on the sell side.
///
/// The status follows what the broker says is left: shares still working keep
/// the order open, a finished order that bought something is filled, one that
/// bought nothing is reaped. An order whose cancel was requested stays
/// `CANCEL_PENDING` while the broker still reports shares working: the truth
/// says the order is live, not that the request was refused, and reading it
/// as `WORKING` forgot the request — a kill's among them (safety audit S2-4).
fn reconcile_buy_order(
    state: &PositionState,
    status: RungStatus,
    order: &OrderProgress,
    allocation: &ReconciledOrder,
) -> Result<(OrderProgress, RungStatus, Vec<FillId>), PositionError> {
    order.refuse_regression(allocation.cumulative_filled, allocation.cancelled)?;
    let delta = allocation
        .cumulative_filled
        .raw()
        .checked_sub(order.cumulative_filled().raw())
        .ok_or(PositionError::Overflow("reconciled.rung_delta"))?;
    let Attribution { named, unnamed } = judge_held_fills(
        state,
        &allocation.order_id,
        Side::Buy,
        order.unnamed_filled().raw(),
        delta,
        allocation.counted_fill_ids.as_deref(),
    )?;
    let progress = order.reconciled(
        allocation.cumulative_filled,
        allocation.remaining,
        allocation.cancelled,
        Qty::new(unnamed, 0)?,
    )?;
    let status = if allocation.remaining.raw() > 0 {
        if status == RungStatus::CancelPending {
            RungStatus::CancelPending
        } else {
            RungStatus::Working
        }
    } else if allocation.cumulative_filled.raw() > 0 {
        RungStatus::Filled
    } else {
        RungStatus::Reaped
    };
    Ok((progress, status, named))
}

/// Settles recovery from execution's reconciliation.
///
/// A net position snapshot is **observation**, not allocation: two different
/// in-flight orders can produce the same net quantity, so a net figure cannot
/// say which reservation filled. Without a per-order allocation the capital
/// stays recovery-locked and the phase stays `UNKNOWN_RECOVERY`
/// (GPT-AUTO-CHECK-8c-0002 P0-3, `STRATEGY.md` §14).
///
/// A *partial* allocation is the same problem one step further in: it names
/// some of the orders that own the reservation and stays silent about the
/// rest. Totalling only what it names and settling the whole reservation from
/// that total returns an omitted — still live — order's capital to free cash,
/// where it can be spent a second time while the broker is still able to fill
/// it. So the allocation has to cover **every** live order before the saga may
/// terminate; short of that the reservation keeps the omitted orders' exact
/// remainders under `RECOVERY_LOCK` and the phase stays `UNKNOWN_RECOVERY`
/// (GPT-AUTO-CHECK-8c-0003 P0-1).
///
/// Duplicate order ids are refused before any total is accumulated: the same
/// order counted twice is not an allocation, it is a corrupt one.
///
/// # Both kinds of order are attributed here
///
/// An allocation names a broker order id, and this position sends two kinds:
/// a buy — a rung's ([`crate::LadderRung`]) or the entry's ([`crate::EntryOrder`]) —
/// and a registered reduce order ([`ExitOrder`]). All are resolved by the same
/// loop — rung, entry, exit registry — so that a reduce order whose
/// acknowledgement was lost has the same way home as a rung's: an attributed
/// broker truth. The entry is judged by the rung's own rule
/// ([`reconcile_buy_order`]), and a flat lot with a buy the truth leaves live
/// stays open rather than closed ([`reconciled_phase`]). Until it had
/// one, [`live_order_ids`] could not see it and `ladder.by_order` could not
/// find it, so the truth that named it was refused as an unattributed fill
/// and the lot stayed frozen for the rest of its life
/// (`GPT-AUTO-CHECK-0012` P0, `plan/S8.md` D ④-c).
///
/// The quantity a reconciled exit order sold does not reach the book as an
/// arithmetic subtraction: `truth.qty` is the broker's own net and is what the
/// book becomes, so the 40 shares an exit order reports having sold arrive as
/// a position 40 shares smaller. That is the same rule the buy side has
/// followed since this function existed — broker truth is the book, and the
/// per-order allocation says who owns what, not what the total is
/// (`STRATEGY.md` §14). Up to the lot's own shares (LIVE-3b, safety audit H1): a net above
/// what the lot's own orders account for ([`own_book_after_reconcile`]) is another holder's
/// (`MANUAL_EXTERNAL`) and the lot keeps its own shares at their own cost.
///
/// A reconciled exit order's newly reported fills carry no [`FillId`], so
/// nothing is added to [`crate::PositionState::fills`]: the shares are
/// attributed to the **order**, which is the identity `STRATEGY.md` §14 names,
/// and the order's own conservation equation is what a later fill on it is
/// judged against.
fn on_reconciled(
    state: &PositionState,
    truth: &BrokerTruth,
    grid: Option<MarketId>,
) -> Result<Mechanical, PositionError> {
    // A provisional capital action is confirmed by the broker's quantity (LIVE-12).
    let confirmed = confirm_rebases(state, truth.qty);
    let state = &confirmed;
    let scale = state.avg_price().scale();
    if truth.qty.scale() != 0 || truth.qty.raw() < 0 {
        return Err(PositionError::invalid_field(
            "reconciled.qty",
            "must be a non-negative whole number of shares",
        ));
    }
    if truth.avg_price.scale() != scale {
        return Err(PositionError::ScaleMismatch("reconciled.avg_price"));
    }
    if truth.avg_price.raw() <= 0 {
        return Err(PositionError::invalid_field(
            "reconciled.avg_price",
            "must be positive",
        ));
    }

    let mut reservation = state.reservation().clone();
    if reservation.saga() == SagaState::Unknown {
        reservation = reservation.transition(SagaState::RecoveryLock)?;
    }

    if !truth.is_attributed() {
        // Observation recorded, ownership untouched.
        return Ok((
            state.with_reservation(reservation),
            Vec::new(),
            ReasonCode::AwaitingReconcile,
        ));
    }

    // SB-50: a held lot's unknown buy kept its claim in its own saga
    // (`on_lost_ack`). The attributed truth that answers it settles the claim
    // as a recovery does — every live order named, or the lock retained and
    // the lot in recovery — so a buy the broker cancelled does not stay
    // claimed (rel7: the claim was never settled).
    if state.has_unknown_buy() && reservation.saga().can_transition(SagaState::Unknown) {
        reservation = reservation
            .transition(SagaState::Unknown)?
            .transition(SagaState::RecoveryLock)?;
    }

    // An order counted twice would inflate both totals. Refused before a
    // single share is accumulated, so a corrupt allocation cannot half-apply.
    for (position, allocation) in truth.orders.iter().enumerate() {
        if truth.orders[..position]
            .iter()
            .any(|earlier| earlier.order_id == allocation.order_id)
        {
            return Err(PositionError::invalid_field(
                "reconciled.orders",
                &format!(
                    "order {} appears in the allocation more than once",
                    allocation.order_id
                ),
            ));
        }
    }

    // Identity, before any of it is believed. `counted_fill_ids` states the
    // fills the broker's **current** cumulative includes, so a list that
    // leaves out a fill this book has already *applied* says the broker's
    // cumulative does not count shares the book has already counted. The two
    // statements cannot both be true, and the field's own definition gives no
    // third reading: `Some([])` after `F` was applied, or `Some([G])` naming
    // somebody else's 20 shares, are both the broker contradicting the local
    // identity rather than confirming it. Adopting the answer kept `F`
    // applied, left the unnamed pool at zero, and let `G` arrive afterwards as
    // new quantity — 20 broker shares booked as 40
    // (`ASTRA-f82168f4` P1-4). The honest answer is the one a lost
    // acknowledgement gets: freeze the book, change nothing, and ask again.
    //
    // `None` is not an empty list — it is a broker that carried no fill
    // identity at all — so it says nothing about the applied fills and is not
    // checked here.
    for allocation in &truth.orders {
        let Some(counted) = allocation.counted_fill_ids.as_deref() else {
            continue;
        };
        let side = if find_buy_order(state, &allocation.order_id).is_some() {
            Side::Buy
        } else if state.exit_orders().contains_key(&allocation.order_id) {
            Side::Sell
        } else {
            // In neither book; the allocation loop below refuses it as
            // unattributable rather than judging its identity here.
            continue;
        };
        for fill_id in state.fills().ids() {
            let Some(facts) = state.fills().get(fill_id) else {
                continue;
            };
            if facts.side() != side || facts.order_id() != Some(&allocation.order_id) {
                continue;
            }
            if !counted.contains(fill_id) {
                return on_lost_ack(state, None);
            }
        }
    }

    // Completeness is measured against the books as they stand *before* the
    // allocation is applied: those are the orders whose capital and whose sell
    // capacity are at stake.
    let omitted: Vec<OrderId> = live_order_ids(state)
        .into_iter()
        .filter(|live| {
            !truth
                .orders
                .iter()
                .any(|allocation| &allocation.order_id == live)
        })
        .collect();

    let mut ladder = state.ladder().clone();
    let mut entry = state.entry().cloned();
    let mut exit_orders = state.exit_orders().clone();
    let mut promoted: Vec<FillId> = Vec::new();
    for allocation in &truth.orders {
        // The rung is looked up and cloned in one step so the ladder is free to
        // be replaced inside the loop.
        let planned = ladder
            .by_order(&allocation.order_id)
            .map(|(index, rung)| (index, rung.clone()));
        let entered = entry
            .as_ref()
            .filter(|entry| entry.order_id() == &allocation.order_id)
            .cloned();
        let registered = exit_orders.contains_key(&allocation.order_id);
        // One broker order id belongs to one book. The registration gates keep
        // the books apart on the way in and `check_state_wellformed` keeps a
        // restored document from carrying an overlap, so an id in two of them
        // here is a state neither gate can produce — refused rather than
        // resolved against whichever book is consulted first
        // (`GPT-AUTO-CHECK-8c-0009` P0-3).
        if planned.is_some() && registered {
            return Err(PositionError::invalid_field(
                "reconciled.orders",
                &format!(
                    "order {} is registered as both a ladder rung and a reduce order",
                    allocation.order_id
                ),
            ));
        }
        if entered.is_some() && (planned.is_some() || registered) {
            return Err(PositionError::invalid_field(
                "reconciled.orders",
                &format!(
                    "order {} is registered as both the entry order and another order",
                    allocation.order_id
                ),
            ));
        }
        if let Some((index, rung)) = planned {
            let order = rung
                .order()
                .ok_or(PositionError::CorruptState("attributed rung has no order"))?;
            let (progress, status, named) =
                reconcile_buy_order(state, rung.status(), order, allocation)?;
            ladder = ladder.replace(index, rung.with_order(progress, status))?;
            promoted.extend(named);
            continue;
        }
        if let Some(opened) = entered {
            let (progress, status, named) =
                reconcile_buy_order(state, opened.status(), opened.order(), allocation)?;
            entry = Some(opened.with_order(progress, status));
            promoted.extend(named);
            continue;
        }

        // Not a buy: the other kind of order this position sends. An id that
        // is in no book is attributable to nothing, which is the one answer a
        // reconciliation may not guess at (`STRATEGY.md` §14).
        let Some(registered) = exit_orders.get(&allocation.order_id) else {
            return Err(PositionError::UnattributedFill(
                allocation.order_id.to_string(),
            ));
        };
        let resolved = registered
            .reconciled(
                allocation.cumulative_filled,
                allocation.remaining,
                allocation.cancelled,
            )
            .map_err(|err| under_order(err, &allocation.order_id))?;

        // Who the newly counted shares belong to, and what the fills held for
        // this order turn out to be.
        let delta = allocation
            .cumulative_filled
            .raw()
            .checked_sub(registered.filled().raw())
            .ok_or(PositionError::Overflow("reconciled.exit_delta"))?;
        let Attribution { named, unnamed } = judge_held_fills(
            state,
            &allocation.order_id,
            Side::Sell,
            registered.unnamed_filled().raw(),
            delta,
            allocation.counted_fill_ids.as_deref(),
        )?;
        let resolved = resolved
            .with_unnamed_filled(Qty::new(unnamed, 0)?)
            .map_err(|err| under_order(err, &allocation.order_id))?;
        exit_orders.insert(allocation.order_id.clone(), resolved);
        promoted.extend(named);
    }

    // The fills the allocation named are applied ledgers now: they moved no
    // quantity, because the quantity they name was counted by the broker's own
    // cumulative, but they are the identity that makes a further delivery of
    // the same fill a duplicate rather than a sale.
    let (fills, pending) = promote_fills(state, &promoted)?;

    // The reservation is derived from the order books, not from the
    // allocation list. An order the allocation skipped therefore keeps
    // contributing its last known remainder instead of silently contributing
    // zero. Both buy books back the same claim: the rungs' and the entry's.
    let mut reserved_total: i64 = 0;
    let mut committed_total: i64 = 0;
    let buys = ladder
        .rungs()
        .iter()
        .filter_map(|rung| rung.order().map(|order| (rung.status(), order)))
        .chain(entry.as_ref().map(|entry| (entry.status(), entry.order())));
    for (status, order) in buys {
        committed_total = committed_total
            .checked_add(order.cumulative_filled().raw())
            .ok_or(PositionError::Overflow("reconciled.committed_total"))?;
        if status.is_open() {
            reserved_total = reserved_total
                .checked_add(order.remaining_qty().raw())
                .ok_or(PositionError::Overflow("reconciled.reserved_total"))?;
        }
    }

    let mut booked = state
        .with_ladder(ladder)
        .with_exit_orders(exit_orders)
        .with_fill_ledgers(fills, pending);
    if let Some(entry) = entry {
        booked = booked.with_entry(entry);
    }

    if !omitted.is_empty() && reservation.saga() == SagaState::RecoveryLock {
        // Incomplete attribution cannot leave the recovery lock. The book stays
        // frozen (`Invariant::UnknownRecoveryFrozen`) and the omitted orders'
        // remainders stay locked.
        reservation = reservation
            .retain_locked(Qty::new(reserved_total, 0)?, Qty::new(committed_total, 0)?)?;
        return Ok((
            booked
                .with_reservation(reservation)
                .with_phase(PositionPhase::UnknownRecovery),
            Vec::new(),
            ReasonCode::AwaitingReconcile,
        ));
    }

    if reservation.saga() == SagaState::RecoveryLock {
        reservation =
            reservation.settle(Qty::new(reserved_total, 0)?, Qty::new(committed_total, 0)?)?;
    }

    // Registration is a promise against the position: `Σ outstanding ≤ qty`
    // (`on_exit_order_submitted`). This is the one path that moves the two
    // sides of that inequality at once, so it is the one place the promise can
    // be broken without anybody asking for it. A truth that leaves reduce
    // orders working for more shares than it says are held is a short, and the
    // honest answer is to refuse it and stay in recovery rather than to book a
    // position the registry contradicts.
    let mut promised: i64 = 0;
    for order in booked.exit_orders().values() {
        promised = promised
            .checked_add(order.outstanding_raw())
            .ok_or(PositionError::Overflow("reconciled.exit_outstanding"))?;
    }
    // LIVE-3b (safety audit H1 on this path): the broker's net is the lot's book only up to
    // the lot's own shares — what they were plus what the allocated orders' cumulatives moved
    // them by. A holding above that is another holder's (the owner's, MANUAL_EXTERNAL): the
    // lot keeps its own shares at its own average (the broker's only while it held none).
    let (own, own_cost) = own_book_after_reconcile(state, &booked)?;
    let (held, cost_basis, avg_price) = if truth.qty.raw() > own.raw() {
        let avg = if own.raw() > 0 {
            average(own_cost, own)?
        } else {
            truth.avg_price
        };
        (own, own_cost, avg)
    } else {
        (
            truth.qty,
            checked_mul_qty_price("reconciled.cost_basis", truth.qty, truth.avg_price)?,
            truth.avg_price,
        )
    };
    if promised > held.raw() {
        return Err(PositionError::ConservationViolated {
            order: "reconciled.exit_orders".to_string(),
            detail: format!(
                "reduce orders are still working {promised} shares of the {} the broker reports \
                 held for the lot",
                held.raw()
            ),
        });
    }

    let phase = reconciled_phase(held, &booked);
    let mut next = booked
        .with_book(held, cost_basis, avg_price)
        .with_own_qty(own)
        .with_phase(phase)
        .with_reservation(reservation);
    if held.raw() == 0 {
        next = next.with_protection_due(None);
    }

    // Broker truth may be a larger position than we believed. The stop rises to
    // keep the frozen budget rather than the budget bending to the truth.
    if state.stop().is_some()
        && held.raw() > 0
        && let Some(required) = next.required_stop_for(held, cost_basis, scale)?
        && let required = tick_ceil(grid, required)?
        && next.stop().is_some_and(|s| required.raw() > s.raw())
    {
        next = next.with_stop(required);
    }
    Ok((next, Vec::new(), ReasonCode::Reconciled))
}
