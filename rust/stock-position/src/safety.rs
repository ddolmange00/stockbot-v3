//! The invariant gate.
//!
//! [`crate::reduce_position`] calls [`check_state_wellformed`] on the way in,
//! [`check_policy_scope`] on what the policy returned, and
//! [`check_invariants`] on the finished transition. A rule that lives here
//! holds for **every** strategy package, every policy and every event — that is
//! the difference between a rule and a preference.
//!
//! Nothing here repairs a value. A broken invariant is
//! [`PositionError::InvariantViolated`] and the caller keeps the state it had.

use crate::error::{Invariant, PositionError};
use crate::intent::{PositionIntent, Purpose, Side};
use crate::state::{
    KillState, LotOrigin, PositionPhase, PositionState, RungKind, RungStatus, Sleeve, whole_shares,
};
use stock_domain::numeric::RoundMode;

/// Refuses a state that is already inconsistent.
///
/// GPT-PROPOSAL-8c-0002 §2 case 4: a state whose current stop sits below its
/// initial stop is corrupt, and the only honest response is to refuse it, not
/// to clamp it back up and carry on as if the ledger were sound.
pub fn check_state_wellformed(state: &PositionState) -> Result<(), PositionError> {
    whole_shares("position.qty", state.qty())?;
    if state.qty().raw() < 0 {
        return Err(PositionError::CorruptState("quantity is negative"));
    }
    if state.avg_price().raw() <= 0 {
        return Err(PositionError::CorruptState("cost basis is not positive"));
    }
    if state.cost_basis().raw() < 0 {
        return Err(PositionError::CorruptState("cost basis is negative"));
    }
    if state.initial_risk_1r().raw() <= 0 {
        return Err(PositionError::CorruptState("1R budget is not positive"));
    }
    if state.initial_risk_1r().scale() != state.avg_price().scale() {
        return Err(PositionError::ScaleMismatch("position.initial_risk_1r"));
    }
    match (state.initial_stop(), state.stop()) {
        (Some(initial), Some(current)) => {
            if current.scale() != initial.scale() {
                return Err(PositionError::ScaleMismatch("position.stop"));
            }
            if current.raw() < initial.raw() {
                return Err(PositionError::CorruptState(
                    "current stop is below the initial stop",
                ));
            }
        }
        (Some(_), None) => {
            return Err(PositionError::CorruptState(
                "a position that opened with a stop cannot lose it",
            ));
        }
        (None, Some(_)) | (None, None) => {}
    }
    // FLOW-1018 §1-7: the TP1 guard holds some of the lot's shares, at a line on its grid, and
    // the sale bound to it works.
    if let Some(guard) = state.tp1_guard() {
        if guard.qty().scale() != 0
            || guard.qty().raw() <= 0
            || guard.qty().raw() > state.qty().raw()
        {
            return Err(PositionError::CorruptState(
                "the TP1 guard holds none of the lot's shares or more than it holds",
            ));
        }
        if guard.line().scale() != state.avg_price().scale() || guard.line().raw() <= 0 {
            return Err(PositionError::CorruptState(
                "the TP1 guard's line is off the lot's price grid",
            ));
        }
        if let Some(order) = guard.order()
            && !state
                .exit_orders()
                .get(order)
                .is_some_and(|sale| sale.outstanding_raw() > 0)
        {
            return Err(PositionError::CorruptState(
                "the TP1 guard's sale is no working sale of the lot",
            ));
        }
    }
    // `STRATEGY.md` §7-2 exempts ACCUMULATE from a per-name stop and nothing
    // else; a SWING lot restored without one has no stop for §7-1 or the
    // protection deadline to act on.
    if state.sleeve() == Sleeve::Swing && state.initial_stop().is_none() {
        return Err(PositionError::CorruptState(
            "a SWING lot carries its structural stop",
        ));
    }
    if state.phase().is_terminal() && state.qty().raw() != 0 {
        return Err(PositionError::CorruptState(
            "a closed position still holds shares",
        ));
    }

    // The origin fixes whether an entry order exists, so an entry cannot be
    // deleted from a lot that was opened with one — whatever phase the lot is
    // in and however its shares were counted (safety audit S2-3).
    if (state.origin() == LotOrigin::EntryOrder) != state.entry().is_some() {
        return Err(PositionError::CorruptState(
            "an ENTRY_ORDER lot names its entry order and a FILL lot has none",
        ));
    }

    // A lot that holds nothing and is not closed is waiting for a buy — its
    // entry, or one a full exit asked to cancel — and a closed one is waiting
    // for nothing. Every path that empties a lot — the last sell, a
    // reconciliation to zero, the last buy's cancel — settles the phase on
    // this pair, so a flat `OPEN` lot with no live buy is a lot nobody can
    // ever close, and a closed lot with a live buy is one that can still be
    // bought into. `UNKNOWN_RECOVERY` is outside both: until broker truth
    // returns, the book states what it last knew.
    // SB-50: an unknown buy is one of this lot's open buy orders, on a lot
    // that is not closed — a freeze keeps it (`prune_unknown_buys`).
    if state.has_unknown_buy() {
        if state.phase().is_terminal() {
            return Err(PositionError::CorruptState(
                "an unknown buy on a closed lot",
            ));
        }
        for id in state.unknown_buys() {
            let open = match state.ladder().by_order(id) {
                Some((_, rung)) => rung.status().is_open(),
                None => state
                    .entry()
                    .is_some_and(|entry| entry.order_id() == id && entry.status().is_open()),
            };
            if !open {
                return Err(PositionError::CorruptState(
                    "an unknown buy that is not one of the lot's open buy orders",
                ));
            }
        }
    }
    let recovering = state.phase() == PositionPhase::UnknownRecovery;
    if state.qty().raw() == 0
        && !state.phase().is_terminal()
        && !recovering
        && !state.has_live_buy()
    {
        return Err(PositionError::CorruptState(
            "a lot that holds nothing and is not closed has a live buy order",
        ));
    }
    if state.phase().is_terminal() && state.has_live_buy() {
        return Err(PositionError::CorruptState(
            "a closed lot has no live buy order",
        ));
    }

    // A full exit in force is the protective action; a deadline beside it is
    // one the clock would answer with a second full exit.
    if state.phase() == PositionPhase::Exiting && state.protection_due_ns().is_some() {
        return Err(PositionError::CorruptState(
            "a lot whose full exit is in force carries no protection deadline",
        ));
    }

    // Per-order conservation: every submitted rung order balances, no order
    // was ever submitted for more than the plan declared, and every filled
    // share of it is either named by an applied BUY fill or counted without a
    // name.
    //
    // That last equation is the SELL side's, asked of the BUY side. Without
    // it the rung's own `filled + remaining + cancelled == submitted` was the
    // only thing a restored document had to satisfy, and that equation says
    // nothing about the fill ledger: deleting the `F` row of a part-filled
    // rung left the document balanced, the deleted fill came back as `New` on
    // the next delivery, and 120 shares became 140
    // (`ASTRA-f82168f4` P1-1). `open`, the reducer and the wire all
    // come through here, so the BUY and SELL halves of the book are now
    // judged by one statement.
    for rung in state.ladder().rungs() {
        let Some(order) = rung.order() else {
            continue;
        };
        if !order.conservation_holds() {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail: "filled + remaining + cancelled must equal submitted".to_string(),
            });
        }
        if order.submitted_qty().raw() > rung.planned_qty().raw() {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail: "submitted quantity exceeds the planned rung quantity".to_string(),
            });
        }
        let named = state.named_rung_filled_raw(order.order_id())?;
        let accounted = named
            .checked_add(order.unnamed_filled().raw())
            .ok_or(PositionError::Overflow("rung_order.accounted"))?;
        if accounted != order.cumulative_filled().raw() {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail: format!(
                    "{named} shares named by fills + {} counted without one must equal the {} filled",
                    order.unnamed_filled().raw(),
                    order.cumulative_filled().raw()
                ),
            });
        }
    }

    // The entry order keeps the same two equations a rung's order does, and
    // its broker order id belongs to no other order of this lot — a fill
    // naming it must resolve one way only.
    if let Some(entry) = state.entry() {
        let order = entry.order();
        if !order.conservation_holds() {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail: "filled + remaining + cancelled must equal submitted".to_string(),
            });
        }
        let named = state.named_rung_filled_raw(order.order_id())?;
        let accounted = named
            .checked_add(order.unnamed_filled().raw())
            .ok_or(PositionError::Overflow("entry_order.accounted"))?;
        if accounted != order.cumulative_filled().raw() {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail: format!(
                    "{named} shares named by fills + {} counted without one must equal the {} filled",
                    order.unnamed_filled().raw(),
                    order.cumulative_filled().raw()
                ),
            });
        }
        if state.ladder().by_order(order.order_id()).is_some()
            || state.exit_orders().contains_key(order.order_id())
        {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail:
                    "one broker order id is registered as both the entry order and another order"
                        .to_string(),
            });
        }
    }

    // Per-reduce-order conservation, and the promise the registry makes the
    // position as a whole. `on_exit_order_submitted` and the reconciliation
    // guard check the ceiling on the way in; a restored document reached
    // neither, so a lot whose individually legal exit rows promise more shares
    // than it holds was accepted at the restart boundary
    // (`GPT-AUTO-CHECK-8c-0008` P1-2). One definition, three doors: `open`,
    // the reducer and the wire all come through here.
    let mut promised: i64 = 0;
    for (order_id, order) in state.exit_orders() {
        let named = state.named_exit_filled_raw(order_id)?;
        let accounted = named
            .checked_add(order.unnamed_filled().raw())
            .ok_or(PositionError::Overflow("exit_order.accounted"))?;
        if accounted != order.filled().raw() {
            return Err(PositionError::ConservationViolated {
                order: order_id.to_string(),
                detail: format!(
                    "{named} shares named by fills + {} counted without one must equal the {} filled",
                    order.unnamed_filled().raw(),
                    order.filled().raw()
                ),
            });
        }
        promised = promised
            .checked_add(order.outstanding_raw())
            .ok_or(PositionError::Overflow("exit_orders.outstanding"))?;
    }
    if promised > state.qty().raw() {
        return Err(PositionError::ConservationViolated {
            order: "exit_orders".to_string(),
            detail: format!(
                "reduce orders promise {promised} shares of the {} held",
                state.qty().raw()
            ),
        });
    }

    // One broker order id, one order. A position sends two kinds — a rung's
    // buy and a registered reduce order — and `IN-0024` keeps broker order
    // identity single, so the union of the two books has to be unique. It was
    // not: the same id registered in both made every fill, cancel and
    // reconciliation resolvable two ways, and reconciliation took the rung and
    // left the exit row's shares outstanding forever
    // (`GPT-AUTO-CHECK-8c-0009` P0-3). `on_add_requested` and
    // `on_exit_order_submitted` refuse the overlap on the way in; this is the
    // restart door, which neither of them guards.
    for rung in state.ladder().rungs() {
        let Some(order) = rung.order() else {
            continue;
        };
        if state.exit_orders().contains_key(order.order_id()) {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail:
                    "one broker order id is registered as both a ladder rung and a reduce order"
                        .to_string(),
            });
        }
    }

    // Every fill the lot holds, applied or held, names an order the lot sent on
    // the fill's own side — a buy a rung's order or the entry's, a sell a
    // registered reduce order. The reducer records a fill only against the
    // order it resolved, so a fill that names nothing is an order deleted from
    // the document: its shares stay in the book while the order that bounded
    // them is gone. The origin rule above catches a deleted entry whatever it
    // bought; this catches a deleted reduce order or rung order.
    for ledger in [state.fills(), state.pending_fills()] {
        for fill_id in ledger.ids() {
            let Some(facts) = ledger.get(fill_id) else {
                continue;
            };
            let named = match (facts.side(), facts.order_id()) {
                (Side::Buy, Some(order_id)) => {
                    state.ladder().by_order(order_id).is_some()
                        || state
                            .entry()
                            .is_some_and(|entry| entry.order_id() == order_id)
                }
                (Side::Sell, Some(order_id)) => state.exit_orders().contains_key(order_id),
                (_, None) => false,
            };
            if !named {
                return Err(PositionError::ConservationViolated {
                    order: facts
                        .order_id()
                        .map_or_else(|| "none".to_string(), ToString::to_string),
                    detail: format!(
                        "fill {fill_id} names no {} order this lot sent",
                        facts.side()
                    ),
                });
            }
        }
    }

    if state.total_committed_risk()?.raw() > state.initial_risk_1r().raw() {
        return Err(PositionError::InvariantViolated(Invariant::RiskBudgetFixed));
    }
    Ok(())
}

/// Refuses a policy that reached outside its half of the transition.
///
/// The policy owns the stop and the phase. Quantity, cost basis, the frozen 1R
/// budget, the plan, the entry order, the reservation, the kill latch, the pin,
/// the mark, the clock and the protection deadline are the reducer's, because
/// each of them encodes something the policy must not be able to talk itself
/// out of.
pub fn check_policy_scope(base: &PositionState, next: &PositionState) -> Result<(), PositionError> {
    if base.pin() != next.pin() {
        return Err(PositionError::PolicyScopeViolation("pin"));
    }
    if base.instrument_id() != next.instrument_id() {
        return Err(PositionError::PolicyScopeViolation("instrument_id"));
    }
    if base.qty() != next.qty() {
        return Err(PositionError::PolicyScopeViolation("qty"));
    }
    if base.cost_basis() != next.cost_basis() {
        return Err(PositionError::PolicyScopeViolation("cost_basis"));
    }
    if base.avg_price() != next.avg_price() {
        return Err(PositionError::PolicyScopeViolation("avg_price"));
    }
    if base.initial_stop() != next.initial_stop() {
        return Err(PositionError::PolicyScopeViolation("initial_stop"));
    }
    if base.initial_risk_1r() != next.initial_risk_1r() {
        return Err(PositionError::PolicyScopeViolation("initial_risk_1r"));
    }
    if base.ladder() != next.ladder() {
        return Err(PositionError::PolicyScopeViolation("ladder"));
    }
    if base.entry() != next.entry() {
        return Err(PositionError::PolicyScopeViolation("entry"));
    }
    if base.sleeve() != next.sleeve() {
        return Err(PositionError::PolicyScopeViolation("sleeve"));
    }
    if base.kill() != next.kill() {
        return Err(PositionError::PolicyScopeViolation("kill"));
    }
    if base.reservation() != next.reservation() {
        return Err(PositionError::PolicyScopeViolation("reservation"));
    }
    if base.mark() != next.mark() {
        return Err(PositionError::PolicyScopeViolation("mark"));
    }
    if base.clock_ns() != next.clock_ns() {
        return Err(PositionError::PolicyScopeViolation("clock_ns"));
    }
    // The deadline is the reducer's: it arms on a breach and is settled by the
    // exit that answers it, whoever emits that exit.
    if base.protection_due_ns() != next.protection_due_ns() {
        return Err(PositionError::PolicyScopeViolation("protection_due_ns"));
    }
    if base.exit_orders() != next.exit_orders() {
        return Err(PositionError::PolicyScopeViolation("exit_orders"));
    }
    if base.fills() != next.fills() {
        return Err(PositionError::PolicyScopeViolation("fills"));
    }
    if base.pending_fills() != next.pending_fills() {
        return Err(PositionError::PolicyScopeViolation("pending_fills"));
    }
    if base.last_event_seq() != next.last_event_seq() {
        return Err(PositionError::PolicyScopeViolation("last_event_seq"));
    }
    if base.unknown_buys() != next.unknown_buys() {
        return Err(PositionError::PolicyScopeViolation("unknown_buys"));
    }
    if base.tp1_guard() != next.tp1_guard() {
        return Err(PositionError::PolicyScopeViolation("tp1_guard"));
    }
    if base.phase() == PositionPhase::UnknownRecovery && next.phase() != base.phase() {
        return Err(PositionError::PolicyScopeViolation(
            "phase (only reconciliation leaves UNKNOWN_RECOVERY)",
        ));
    }
    if next.phase() == PositionPhase::UnknownRecovery && base.phase() != next.phase() {
        return Err(PositionError::PolicyScopeViolation(
            "phase (only lost broker truth enters UNKNOWN_RECOVERY)",
        ));
    }
    if next.phase() == PositionPhase::Closed && next.qty().raw() != 0 {
        return Err(PositionError::PolicyScopeViolation(
            "phase (a position with shares is not closed)",
        ));
    }
    if next.phase() == PositionPhase::Closed && next.has_live_buy() {
        return Err(PositionError::PolicyScopeViolation(
            "phase (a lot with a live buy order is not closed)",
        ));
    }
    Ok(())
}

/// The seven position invariants, checked on a finished transition.
///
/// | # | `STRATEGY.md` §7 rule | check |
/// |---|---|---|
/// | 1 | no loss-avoidance stop widening | stop never falls, no `StopMoved` downward |
/// | 2 | a long stop only rises | same check; the intent vocabulary has no lower-stop variant |
/// | 3 | wider stop ⇒ fewer shares (1R frozen) | budget unchanged and filled + resting ladder risk ≤ 1R |
/// | 4 | planned ladder only | every `ADD` names a rung that is in the plan |
/// | 5 | pyramiding allowed, in profit, inside budget | a pyramid `ADD` requires `mark > avg` |
/// | 6 | stops may be pulled forward, never pushed back | same as 1 and 2 |
/// | 7 | `SWING → ACCUMULATE` only | no downgrade |
///
/// Plus the structural gates the seven depend on: no new risk under a kill or
/// while a full exit is in force, a frozen book under `UNKNOWN_RECOVERY`, and a
/// rung lifecycle that only moves forward.
pub fn check_invariants(
    prev: &PositionState,
    next: &PositionState,
    intents: &[PositionIntent],
) -> Result<(), PositionError> {
    check_invariants_rearming(prev, next, intents, None)
}

/// [`check_invariants`] for a transition that may re-arm the ladder leg at
/// `rearmed` (`PositionEvent::RungRearmed`, `STRATEGY.md` §4-1 재무장): the
/// one exception to "the rung lifecycle only moves forward" — a `LADDER` rung
/// that was `REAPED` having bought nothing may become `PLANNED` again at its
/// planned price and size, naming no order. Nothing else about the rule moves.
pub(crate) fn check_invariants_rearming(
    prev: &PositionState,
    next: &PositionState,
    intents: &[PositionIntent],
    rearmed: Option<usize>,
) -> Result<(), PositionError> {
    check_invariants_restating(prev, next, intents, rearmed, false)
}

/// [`check_invariants_rearming`] for a transition that may take the broker's holding as the
/// book (`PositionEvent::BrokerRestated`, FIX-1025 A10, `restated`): the 1R may then grow to the
/// risk the restated book carries — to exactly that, from no less than it was — and nothing
/// else about rule 3 moves.
pub(crate) fn check_invariants_restating(
    prev: &PositionState,
    next: &PositionState,
    intents: &[PositionIntent],
    rearmed: Option<usize>,
    restated: bool,
) -> Result<(), PositionError> {
    // 1, 2, 6 — the stop is monotone upward — compared on one price basis: a capital
    // action applied by this transition puts the old stop on the new basis first
    // (LIVE-12; rounded up, as the reducer re-bases it).
    let prev_stop = match (prev.stop(), next.price_step_from(prev)?) {
        (Some(stop), Some(step)) => Some(step.price(stop, RoundMode::Up)?),
        (stop, _) => stop,
    };
    match (prev_stop, next.stop()) {
        (Some(before), Some(after)) if after.raw() < before.raw() => {
            return Err(PositionError::InvariantViolated(Invariant::StopRaiseOnly));
        }
        (Some(_), None) => {
            return Err(PositionError::InvariantViolated(Invariant::StopRaiseOnly));
        }
        _ => {}
    }
    for intent in intents {
        if let PositionIntent::StopMoved {
            from: Some(from),
            to,
        } = intent
            && to.raw() < from.raw()
        {
            return Err(PositionError::InvariantViolated(Invariant::StopRaiseOnly));
        }
    }

    // 3 — the 1R budget is frozen but for a person's adds (owner-decision 9): each moves it by
    // exactly its own risk — up when laid, its unbought remainder's down when its order ends
    // ([`PositionState::human_budget_delta`]) — and filled plus resting ladder risk fits inside
    // it (GPT-AUTO-CHECK-8c-0002 P1).
    let mut budget = prev
        .initial_risk_1r()
        .raw()
        .checked_add(prev.human_budget_delta(next)?)
        .ok_or(PositionError::Overflow("position.human_budget"))?;
    if restated {
        budget = budget.max(next.total_committed_risk()?.raw());
    }
    if next.initial_risk_1r().raw() != budget
        || next.initial_risk_1r().scale() != prev.initial_risk_1r().scale()
    {
        return Err(PositionError::InvariantViolated(Invariant::RiskBudgetFixed));
    }
    if next.total_committed_risk()?.raw() > next.initial_risk_1r().raw() {
        return Err(PositionError::InvariantViolated(Invariant::RiskBudgetFixed));
    }

    // 4, 5 — an add exists only as a planned rung, and a pyramid rung only in
    // profit.
    for intent in intents {
        let PositionIntent::OrderIntent { purpose, rung, .. } = intent else {
            continue;
        };
        if *purpose != Purpose::Add {
            continue;
        }
        let Some(rung_id) = rung else {
            return Err(PositionError::InvariantViolated(
                Invariant::PlannedLadderOnly,
            ));
        };
        let Some((_, planned)) = next.ladder().by_id(rung_id) else {
            return Err(PositionError::InvariantViolated(
                Invariant::PlannedLadderOnly,
            ));
        };
        // A person's add is theirs below the average too (owner 2026-10-15): its line is the
        // stop, which the reducer holds it above. An absorption add has its own block (below).
        if planned.kind() == RungKind::Pyramid
            && planned.human_risk().is_none()
            && planned.absorb().is_none()
        {
            let in_profit = match next.mark() {
                Some(mark) => mark.raw() > next.avg_price().raw(),
                None => false,
            };
            if !in_profit {
                return Err(PositionError::InvariantViolated(
                    Invariant::PyramidWhileLosing,
                ));
            }
        }
    }

    // 6a — an absorption add (FLOW-1018 §1-5, lead 10-18): the one system add allowed under the
    // average, by these lines only — a structure confirmed (the reclaim), a risk cap, once a
    // filing; never an impulsive average-down (AGENTS §2). Its price over the stop, the stop at or
    // over the reclaim's floor (raised, never lowered to make room), the 1R frozen (3, above).
    for intent in intents {
        let PositionIntent::OrderIntent {
            purpose: Purpose::Add,
            rung: Some(rung_id),
            ..
        } = intent
        else {
            continue;
        };
        let Some((_, planned)) = next.ladder().by_id(rung_id) else {
            continue;
        };
        let Some(mark) = planned.absorb() else {
            continue;
        };
        let stop = next.stop().ok_or(PositionError::InvariantViolated(
            Invariant::BelowInvalidation,
        ))?;
        if stop.raw() >= planned.trigger_price().raw()
            || stop.raw() < mark.floor.raw()
            || planned.human_risk().is_some()
        {
            return Err(PositionError::InvariantViolated(
                Invariant::BelowInvalidation,
            ));
        }
    }

    // 7 — promotion is one-way.
    if prev.sleeve() == Sleeve::Accumulate && next.sleeve() == Sleeve::Swing {
        return Err(PositionError::InvariantViolated(Invariant::SleeveDowngrade));
    }

    // Kill — no new risk, protective exits still allowed.
    if next.kill() == KillState::Engaged {
        for intent in intents {
            if intent.adds_risk() || intent.side() == Some(Side::Buy) {
                return Err(PositionError::InvariantViolated(
                    Invariant::KillNewRiskBlocked,
                ));
            }
        }
    }

    // A full exit in force — no new risk either, whoever proposes it.
    if next.phase() == PositionPhase::Exiting
        && intents
            .iter()
            .any(|intent| intent.adds_risk() || intent.side() == Some(Side::Buy))
    {
        return Err(PositionError::InvariantViolated(
            Invariant::ExitNewRiskBlocked,
        ));
    }

    // UNKNOWN_RECOVERY — the book is frozen and nothing is sent.
    if next.phase() == PositionPhase::UnknownRecovery {
        if next.qty() != prev.qty() || next.cost_basis() != prev.cost_basis() {
            return Err(PositionError::InvariantViolated(
                Invariant::UnknownRecoveryFrozen,
            ));
        }
        if intents
            .iter()
            .any(|i| matches!(i, PositionIntent::OrderIntent { .. }))
        {
            return Err(PositionError::InvariantViolated(
                Invariant::UnknownRecoveryFrozen,
            ));
        }
    }

    // SB-50 — an unknown buy: sells go (up to the held shares, below), no buy.
    if next.has_unknown_buy()
        && intents
            .iter()
            .any(|intent| intent.adds_risk() || intent.side() == Some(Side::Buy))
    {
        return Err(PositionError::InvariantViolated(
            Invariant::UnknownBuyPending,
        ));
    }

    // The rung lifecycle only moves forward. `CancelPending` is deliberately
    // not terminal (owner decision 1), so it may fall back to `Working` when
    // the broker refuses the cancel — but a `Filled` or `Reaped` rung is done.
    for (index, before) in prev.ladder().rungs().iter().enumerate() {
        let Some(after) = next.ladder().rung(index) else {
            return Err(PositionError::PolicyScopeViolation("ladder (rung removed)"));
        };
        if rearmed == Some(index)
            && before.kind() == RungKind::Ladder
            && before.status() == RungStatus::Reaped
            && before.filled_qty() == 0
            && after.status() == RungStatus::Planned
            && after.order().is_none()
            && after.kind() == before.kind()
            && after.id() == before.id()
            && after.trigger_price() == before.trigger_price()
            && after.planned_qty() == before.planned_qty()
        {
            continue;
        }
        if before.status() != RungStatus::Planned && after.status() == RungStatus::Planned {
            return Err(PositionError::InvariantViolated(
                Invariant::PlannedLadderOnly,
            ));
        }
        if before.status().is_terminal() && after.status() != before.status() {
            return Err(PositionError::InvariantViolated(
                Invariant::PlannedLadderOnly,
            ));
        }
    }

    // The entry order is fixed when the lot opens and moves forward the way a
    // rung's order does: a filled or reaped entry is done.
    match (prev.entry(), next.entry()) {
        (None, None) => {}
        (Some(before), Some(after)) => {
            if before.status().is_terminal() && after.status() != before.status() {
                return Err(PositionError::ConservationViolated {
                    order: before.order_id().to_string(),
                    detail: format!(
                        "a {} entry order is finished and does not become {}",
                        before.status(),
                        after.status()
                    ),
                });
            }
        }
        _ => {
            return Err(PositionError::PolicyScopeViolation(
                "entry (a lot's entry order is fixed when it opens)",
            ));
        }
    }

    Ok(())
}
