//! Golden 5 (S8A spec §3): order and entry state machines.
//! The candidate lifecycle has its own contract file, `golden_candidate.rs`.

use stock_domain::entry::EntryState;
use stock_domain::execution::OrderState;
use stock_domain::reconcile::ReconcileState;
use stock_domain::reservation::{ReservationSagaState, release_is_allowed_under};

#[test]
fn unknown_recovery_must_reconcile_before_resubmit() {
    assert!(
        !OrderState::UnknownRecovery.can_transition(OrderState::Submitted),
        "re-firing from UNKNOWN_RECOVERY would duplicate a live order"
    );
    assert!(!OrderState::UnknownRecovery.can_transition(OrderState::Preflight));
    assert!(!OrderState::UnknownRecovery.can_transition(OrderState::Intent));
    // Reconcile outcomes are allowed.
    assert!(OrderState::UnknownRecovery.can_transition(OrderState::Filled));
    assert!(OrderState::UnknownRecovery.can_transition(OrderState::Partial));
    assert!(OrderState::UnknownRecovery.can_transition(OrderState::Cancelled));
}

#[test]
fn happy_path_and_partial_fills_are_allowed() {
    assert!(OrderState::Intent.can_transition(OrderState::Preflight));
    assert!(OrderState::Preflight.can_transition(OrderState::Submitted));
    assert!(OrderState::Submitted.can_transition(OrderState::Ack));
    assert!(OrderState::Ack.can_transition(OrderState::Partial));
    assert!(OrderState::Partial.can_transition(OrderState::Partial));
    assert!(OrderState::Partial.can_transition(OrderState::Filled));
}

#[test]
fn terminal_states_never_transition() {
    for terminal in [
        OrderState::Filled,
        OrderState::Cancelled,
        OrderState::Rejected,
    ] {
        assert!(terminal.is_terminal(), "{terminal} must be terminal");
        for to in OrderState::ALL {
            assert!(
                !terminal.can_transition(to),
                "{terminal} -> {to} must be forbidden"
            );
        }
    }
    assert!(!OrderState::UnknownRecovery.is_terminal());
    assert!(!OrderState::Partial.is_terminal());
}

/// Cancel requested is not cancelled (GPT-REPLY-8c-0002 Decision 1).
#[test]
fn pending_cancel_is_entered_from_every_live_broker_state() {
    for from in [OrderState::Submitted, OrderState::Ack, OrderState::Partial] {
        assert!(
            from.can_transition(OrderState::PendingCancel),
            "{from} -> PENDING_CANCEL must be legal"
        );
    }
    // Before the broker has the order there is nothing to cancel; after a
    // terminal there is nothing left either.
    assert!(!OrderState::Intent.can_transition(OrderState::PendingCancel));
    assert!(!OrderState::Preflight.can_transition(OrderState::PendingCancel));
    assert!(!OrderState::Filled.can_transition(OrderState::PendingCancel));
    assert!(!OrderState::Cancelled.can_transition(OrderState::PendingCancel));
    assert!(!OrderState::Rejected.can_transition(OrderState::PendingCancel));

    assert!(OrderState::PendingCancel.is_cancel_in_flight());
    assert!(!OrderState::Partial.is_cancel_in_flight());
    assert_eq!(OrderState::PendingCancel.code(), "PENDING_CANCEL");
}

#[test]
fn pending_cancel_is_not_terminal_and_resolves_only_on_broker_truth() {
    assert!(
        !OrderState::PendingCancel.is_terminal(),
        "a cancel request is not an outcome"
    );
    // A fill arriving mid-cancel updates cumulative quantity and keeps the
    // cancel intent — the state does not move.
    assert!(OrderState::PendingCancel.can_transition(OrderState::PendingCancel));
    // Broker-confirmed outcomes.
    assert!(OrderState::PendingCancel.can_transition(OrderState::Cancelled));
    assert!(OrderState::PendingCancel.can_transition(OrderState::Filled));
    // Only on an explicit "cancel refused, still working".
    assert!(OrderState::PendingCancel.can_transition(OrderState::Ack));
    assert!(OrderState::PendingCancel.can_transition(OrderState::Partial));
    // Broker truth unavailable.
    assert!(OrderState::PendingCancel.can_transition(OrderState::UnknownRecovery));
    // Never back to the pre-broker states, and never a re-submit.
    assert!(!OrderState::PendingCancel.can_transition(OrderState::Intent));
    assert!(!OrderState::PendingCancel.can_transition(OrderState::Preflight));
    assert!(!OrderState::PendingCancel.can_transition(OrderState::Submitted));
    assert!(!OrderState::PendingCancel.can_transition(OrderState::Rejected));
}

/// The invariant the state exists for: **no reservation release while a cancel
/// is in flight** (`plan/impl/IMP-40-LIFECYCLE.md` §13, Decision 1).
#[test]
fn no_transition_out_of_pending_cancel_releases_the_reservation() {
    assert!(
        !release_is_allowed_under(OrderState::PendingCancel),
        "the unfilled remainder stays reserved until the broker resolves the cancel"
    );
    for to in OrderState::ALL {
        if !OrderState::PendingCancel.can_transition(to) {
            continue;
        }
        if release_is_allowed_under(to) {
            assert_eq!(
                to,
                OrderState::Cancelled,
                "{to} released the reservation without the broker confirming the cancel"
            );
        }
    }
    // Sibling live states hold it for the same reason; the pre-broker states and
    // the dead-order terminals do not.
    for held in [
        OrderState::Submitted,
        OrderState::Ack,
        OrderState::Partial,
        OrderState::UnknownRecovery,
        OrderState::Filled,
    ] {
        assert!(!release_is_allowed_under(held), "{held} must hold capital");
    }
    for free in [
        OrderState::Intent,
        OrderState::Preflight,
        OrderState::Cancelled,
        OrderState::Rejected,
    ] {
        assert!(release_is_allowed_under(free), "{free} may release capital");
    }
    // A filled order commits its capital; it must not be routed to RELEASED.
    assert!(
        ReservationSagaState::Partial.can_transition(ReservationSagaState::Committed),
        "the filled portion books as COMMITTED"
    );
}

#[test]
fn entry_fsm_advances_one_step_and_rewinds_only_to_watch() {
    assert!(EntryState::Watch.can_transition(EntryState::Armed));
    assert!(EntryState::Armed.can_transition(EntryState::Triggered));
    assert!(EntryState::Triggered.can_transition(EntryState::OrderPending));
    assert!(EntryState::OrderPending.can_transition(EntryState::Active));
    // No skipping forward.
    assert!(!EntryState::Watch.can_transition(EntryState::Triggered));
    // Backward is only to WATCH.
    assert!(EntryState::Triggered.can_transition(EntryState::Watch));
    assert!(!EntryState::Triggered.can_transition(EntryState::Armed));
    assert!(!EntryState::Watch.can_transition(EntryState::Watch));
}

#[test]
fn state_codes_match_the_contract_strings() {
    assert_eq!(OrderState::UnknownRecovery.code(), "UNKNOWN_RECOVERY");
    assert_eq!(OrderState::Ack.code(), "ACK");
    assert_eq!(EntryState::OrderPending.code(), "ORDER_PENDING");
    assert_eq!(
        ReconcileState::ManualInterventionRequired.code(),
        "MANUAL_INTERVENTION_REQUIRED"
    );
    assert_eq!(ReconcileState::DivergedUnknown.code(), "DIVERGED_UNKNOWN");
    assert_eq!(
        serde_json::to_string(&OrderState::UnknownRecovery).expect("serializable"),
        "\"UNKNOWN_RECOVERY\""
    );
}
