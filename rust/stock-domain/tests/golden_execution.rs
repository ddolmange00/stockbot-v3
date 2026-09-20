//! Golden 5 (S8A spec §3): order and entry state machines.
//! The candidate lifecycle has its own contract file, `golden_candidate.rs`.

use stock_domain::entry::EntryState;
use stock_domain::execution::OrderState;
use stock_domain::reconcile::ReconcileState;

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
