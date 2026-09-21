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
    KillState, PositionPhase, PositionState, RungKind, RungStatus, Sleeve, whole_shares,
};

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
    if state.phase().is_terminal() && state.qty().raw() != 0 {
        return Err(PositionError::CorruptState(
            "a closed position still holds shares",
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

    if state.total_committed_risk()?.raw() > state.initial_risk_1r().raw() {
        return Err(PositionError::InvariantViolated(Invariant::RiskBudgetFixed));
    }
    Ok(())
}

/// Refuses a policy that reached outside its half of the transition.
///
/// The policy owns the stop and the phase. Quantity, cost basis, the frozen 1R
/// budget, the plan, the reservation, the kill latch, the pin, the mark and the
/// clock are the reducer's, because each of them encodes something the policy
/// must not be able to talk itself out of.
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
/// Plus the structural gates the seven depend on: no new risk under a kill, a
/// frozen book under `UNKNOWN_RECOVERY`, and a rung lifecycle that only moves
/// forward.
pub fn check_invariants(
    prev: &PositionState,
    next: &PositionState,
    intents: &[PositionIntent],
) -> Result<(), PositionError> {
    // 1, 2, 6 — the stop is monotone upward.
    match (prev.stop(), next.stop()) {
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

    // 3 — the 1R budget is frozen, and filled plus resting ladder risk fits
    // inside it (GPT-AUTO-CHECK-8c-0002 P1).
    if prev.initial_risk_1r() != next.initial_risk_1r() {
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
        if planned.kind() == RungKind::Pyramid {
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

    // The rung lifecycle only moves forward. `CancelPending` is deliberately
    // not terminal (owner decision 1), so it may fall back to `Working` when
    // the broker refuses the cancel — but a `Filled` or `Reaped` rung is done.
    for (index, before) in prev.ladder().rungs().iter().enumerate() {
        let Some(after) = next.ladder().rung(index) else {
            return Err(PositionError::PolicyScopeViolation("ladder (rung removed)"));
        };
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

    Ok(())
}
