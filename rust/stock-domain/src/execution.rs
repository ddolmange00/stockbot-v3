//! Order FSM (`STRATEGY.md` §14).
//!
//! `INTENT -> PREFLIGHT -> SUBMITTED -> ACK -> PARTIAL -> FILLED | CANCELLED |
//! REJECTED | UNKNOWN_RECOVERY`. The safety-critical edge is the one that does
//! **not** exist: `UNKNOWN_RECOVERY -> SUBMITTED`. Re-firing before broker truth
//! is reconciled is how duplicate live orders happen.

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

    /// Legal transition table.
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
                    | OrderState::Filled
                    | OrderState::Cancelled
                    | OrderState::Rejected
                    | OrderState::UnknownRecovery
            ),
            OrderState::Ack => matches!(
                to,
                OrderState::Partial
                    | OrderState::Filled
                    | OrderState::Cancelled
                    | OrderState::Rejected
                    | OrderState::UnknownRecovery
            ),
            // Self-loop: every additional partial fill is its own transition.
            OrderState::Partial => matches!(
                to,
                OrderState::Partial
                    | OrderState::Filled
                    | OrderState::Cancelled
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
