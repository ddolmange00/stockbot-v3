//! Order FSM (`STRATEGY.md` §14).
//!
//! `INTENT -> PREFLIGHT -> SUBMITTED -> ACK -> PARTIAL -> FILLED | CANCELLED |
//! REJECTED | UNKNOWN_RECOVERY`. The safety-critical edge is the one that does
//! **not** exist: `UNKNOWN_RECOVERY -> SUBMITTED`. Re-firing before broker truth
//! is reconciled is how duplicate live orders happen.
//!
//! [`OrderState::PendingCancel`] is the owner-approved eleventh word of that
//! vocabulary (GPT-REPLY-8c-0002 Decision 1, recorded in `plan/S8.md` §D).
//! Sending a cancel is not the broker confirming one, so "cancel in flight" is a
//! state of its own rather than a boolean beside the state: while it holds, the
//! unfilled remainder and the capital reserved for it stay held
//! ([`crate::reservation::release_is_allowed_under`]).

use crate::error::DomainError;

code_enum! {
    /// Authoritative order state. Only the execution process writes it.
    pub enum OrderState {
        /// Runtime produced an intent; no broker contact yet.
        Intent => "INTENT",
        /// Execution-side safety revalidation.
        Preflight => "PREFLIGHT",
        /// Sent to the broker, no acknowledgement yet.
        Submitted => "SUBMITTED",
        /// Broker acknowledged.
        Ack => "ACK",
        /// Partially filled.
        Partial => "PARTIAL",
        /// A cancel was sent and the broker has not resolved it yet.
        ///
        /// Not terminal, and not a synonym for `CANCELLED`: the order may still
        /// fill in full, fill further, or turn out to have been working all
        /// along. Fill progress is carried beside this state (cumulative filled
        /// quantity), never by leaving it.
        PendingCancel => "PENDING_CANCEL",
        /// Fully filled (terminal).
        Filled => "FILLED",
        /// Cancelled (terminal).
        Cancelled => "CANCELLED",
        /// Rejected (terminal).
        Rejected => "REJECTED",
        /// Broker truth unknown; reconcile before anything else.
        UnknownRecovery => "UNKNOWN_RECOVERY",
    }
}

impl OrderState {
    /// Terminal states accept no further transition.
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            OrderState::Filled | OrderState::Cancelled | OrderState::Rejected
        )
    }

    /// Whether a cancel is in flight and unresolved.
    ///
    /// The capital and quantity consequences hang off this, not off a separate
    /// flag that could disagree with the state.
    pub const fn is_cancel_in_flight(self) -> bool {
        matches!(self, OrderState::PendingCancel)
    }

    /// Legal transition table.
    ///
    /// Cancel edges (GPT-REPLY-8c-0002 Decision 1):
    ///
    /// * `SUBMITTED | ACK | PARTIAL -> PENDING_CANCEL` — a cancel was sent.
    /// * `PENDING_CANCEL -> PENDING_CANCEL` — a further fill arrived while the
    ///   cancel was in flight. The cancel intent does not evaporate because the
    ///   broker filled more of the order, so cumulative filled quantity moves
    ///   and the state does not.
    /// * `PENDING_CANCEL -> CANCELLED` — the broker confirmed the cancel; the
    ///   remainder is dead.
    /// * `PENDING_CANCEL -> FILLED` — the order filled in full before the cancel
    ///   landed.
    /// * `PENDING_CANCEL -> ACK | PARTIAL` — **only** when the broker explicitly
    ///   refused the cancel and stated the order is still working; `ACK` when
    ///   nothing has filled, `PARTIAL` when something has. Silence is not a
    ///   refusal.
    /// * `PENDING_CANCEL -> UNKNOWN_RECOVERY` — broker truth is unavailable.
    ///   Having sent a cancel is never, by itself, grounds for `CANCELLED`.
    ///
    /// There is deliberately no `PENDING_CANCEL -> REJECTED`: a refused *cancel*
    /// returns to `ACK`/`PARTIAL`, and a rejection of the *order* arriving in
    /// this window is broker truth this table cannot distinguish from a
    /// refused cancel, so it goes through `UNKNOWN_RECOVERY` (see the module
    /// docs and `plan/S8.md` §D residual list).
    pub const fn can_transition(self, to: OrderState) -> bool {
        match self {
            OrderState::Intent => matches!(
                to,
                OrderState::Preflight | OrderState::Cancelled | OrderState::Rejected
            ),
            OrderState::Preflight => matches!(
                to,
                OrderState::Submitted
                    | OrderState::Cancelled
                    | OrderState::Rejected
                    | OrderState::UnknownRecovery
            ),
            OrderState::Submitted => matches!(
                to,
                OrderState::Ack
                    | OrderState::Partial
                    | OrderState::PendingCancel
                    | OrderState::Filled
                    | OrderState::Cancelled
                    | OrderState::Rejected
                    | OrderState::UnknownRecovery
            ),
            OrderState::Ack => matches!(
                to,
                OrderState::Partial
                    | OrderState::PendingCancel
                    | OrderState::Filled
                    | OrderState::Cancelled
                    | OrderState::Rejected
                    | OrderState::UnknownRecovery
            ),
            // Self-loop: every additional partial fill is its own transition.
            OrderState::Partial => matches!(
                to,
                OrderState::Partial
                    | OrderState::PendingCancel
                    | OrderState::Filled
                    | OrderState::Cancelled
                    | OrderState::UnknownRecovery
            ),
            // Cancel in flight. The self-loop is a fill arriving mid-cancel.
            OrderState::PendingCancel => matches!(
                to,
                OrderState::PendingCancel
                    | OrderState::Cancelled
                    | OrderState::Filled
                    | OrderState::Partial
                    | OrderState::Ack
                    | OrderState::UnknownRecovery
            ),
            // Reconciliation outcomes only — never back to Intent/Preflight/Submitted.
            OrderState::UnknownRecovery => matches!(
                to,
                OrderState::Ack
                    | OrderState::Partial
                    | OrderState::Filled
                    | OrderState::Cancelled
                    | OrderState::Rejected
            ),
            OrderState::Filled | OrderState::Cancelled | OrderState::Rejected => false,
        }
    }

    /// Rejects an illegal transition instead of silently ignoring it.
    pub fn transition(self, to: OrderState) -> Result<OrderState, DomainError> {
        if self.can_transition(to) {
            Ok(to)
        } else {
            Err(DomainError::InvalidTransition)
        }
    }
}
