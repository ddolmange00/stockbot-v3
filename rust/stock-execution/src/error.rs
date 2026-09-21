//! Single error type for every execution refusal.
//!
//! Nothing here is recoverable by substituting a default. A refused transition
//! leaves the caller holding the **unchanged** record, which is what makes a
//! replayed or out-of-order broker message safe: the reducer returns an error
//! and the order ledger is untouched (`IMP-CODE-RULES` §10).
//!
//! The one deliberate exception is a replayed *fill*, which is not an error at
//! all — it is a quiet transition with zero quantity movement
//! ([`crate::order::reduce_order`]), because a restart that re-reads the same
//! broker tape must land on the same numbers.

use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use thiserror::Error;

/// Every way an execution transition can be refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ExecutionError {
    /// A field failed its own validation — a blank id, a non-positive
    /// quantity, a limit order without a limit price.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// The order state machine was asked for a transition
    /// [`OrderState::can_transition`] forbids. Wraps
    /// [`DomainError::InvalidTransition`] with the two states, so a rejected
    /// broker message names the edge that does not exist.
    #[error("illegal order transition {from} -> {to}")]
    IllegalTransition {
        /// State the order was in.
        from: OrderState,
        /// State the event asked for.
        to: OrderState,
    },

    /// A per-order quantity equation would have been broken:
    /// `cumulative_filled + remaining + cancelled == submitted`, and no order
    /// may fill, cancel or release beyond its own remainder (`IMP-40` §13).
    #[error("order conservation violated: {0}")]
    Conservation(&'static str),

    /// This fill id was already applied to a *different* order, or to a ledger
    /// that must not see it twice. The order reducer treats a replay of its own
    /// fill id as a quiet no-op instead; this variant is for the layers that
    /// cannot (attribution, lot ledger).
    #[error("duplicate fill id: {0}")]
    DuplicateFill(String),

    /// A broker message named an order id that belongs to no known order.
    /// `STRATEGY.md` §14: attribution is by order id, never by a balance
    /// difference, so an unattributable report is refused rather than guessed.
    #[error("unattributed order: {0}")]
    UnattributedOrder(String),

    /// The operation is legal in shape but forbidden by policy — reassigning a
    /// broker order id, re-firing out of `UNKNOWN_RECOVERY`, blind-retrying an
    /// ambiguous submit.
    #[error("refused: {0}")]
    Refused(String),

    /// Two [`stock_domain::numeric::Fixed`] values that must share a scale did
    /// not. Never a silent rescale — a price compared at the wrong scale is a
    /// price on the wrong tick grid.
    #[error("scale mismatch: {0}")]
    ScaleMismatch(&'static str),

    /// Integer arithmetic left the `i64` range. Refused rather than wrapped.
    #[error("arithmetic overflow in {0}")]
    Overflow(&'static str),

    /// A `stock-domain` contract refused the value.
    #[error(transparent)]
    Domain(#[from] DomainError),
}

impl ExecutionError {
    /// Builds an [`ExecutionError::InvalidField`] without the call site
    /// repeating two `to_string()` calls.
    pub fn invalid_field(field: &str, reason: &str) -> ExecutionError {
        ExecutionError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }

    /// Names the edge the transition table refused.
    pub const fn illegal(from: OrderState, to: OrderState) -> ExecutionError {
        ExecutionError::IllegalTransition { from, to }
    }
}
