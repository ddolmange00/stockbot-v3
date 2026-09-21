//! Single error type for every execution refusal.
//!
//! Nothing here is recoverable by substituting a default. A refused transition
//! leaves the caller holding the **unchanged** record, which is what makes a
//! replayed or out-of-order broker message safe: the reducer returns an error
//! and the order ledger is untouched (`IMP-CODE-RULES` §10).
//!
//! The one deliberate exception is a replayed *fill* that says exactly what it
//! said the first time, which is not an error at all — it is a quiet
//! transition with zero quantity movement ([`crate::order::reduce_order`]),
//! because a restart that re-reads the same broker tape must land on the same
//! numbers. A replay of the same `fill_id` saying something *else* is
//! [`ExecutionError::FillConflict`], never a quiet success
//! ([`crate::fill`], IN-0053).

use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_position::fill::{FillFactsError, FillLedgerError};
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

    /// This fill id was already applied to a *different* order, or appears
    /// twice in one persisted ledger. The order reducer treats a replay of its
    /// own fill id **stating the same facts** as a quiet no-op instead; this
    /// variant is for the layers that cannot (attribution, lot ledger) and for
    /// a wire whose fill ledger repeats a key.
    #[error("duplicate fill id: {0}")]
    DuplicateFill(String),

    /// The same `fill_id` arrived twice saying different things — a different
    /// side, quantity, price or fee (`crate::fill`, IN-0053). Neither
    /// statement is adopted: a contradictory broker message may not move
    /// quantity, cost or a reservation before broker truth is re-established
    /// (`GPT-AUTO-CHECK-0005` P0, `plan/LIVE.md` LIVE-5/LIVE-12).
    #[error("conflicting fill {fill_id}: {} differ from the fill already applied", .differs.join(", "))]
    FillConflict {
        /// Fill id both statements claim.
        fill_id: String,
        /// Fields that disagree, in [`crate::fill::FILL_FACT_FIELDS`] order.
        differs: Vec<&'static str>,
    },

    /// A submit identity could not be bound to the provenance that authorized
    /// the order.
    ///
    /// Raised where a netted broker delta becomes an
    /// [`crate::order::OrderIntent`]: the batch produced no delta, the order
    /// handed in is not that delta, or the named intent carries none of it.
    /// Pairing a delta with an unrelated carrier would both change its
    /// restart-stable idempotency key and record an audit trail naming a
    /// strategy state that authorized nothing (`GPT-AUTO-CHECK-8c-0004` P0-1).
    #[error("intent {intent_id} cannot carry this broker delta: {reason}")]
    UnboundProvenance {
        /// Identity the submission was asked to be made under.
        intent_id: String,
        /// What could not be proven.
        reason: &'static str,
    },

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

impl From<FillFactsError> for ExecutionError {
    /// Maps the shared fill-facts refusals onto this crate's vocabulary, so
    /// [`crate::fill`] can be the single definition without this crate
    /// inheriting a foreign error type.
    fn from(err: FillFactsError) -> ExecutionError {
        match err {
            FillFactsError::QtyScale => ExecutionError::ScaleMismatch("fill.qty"),
            FillFactsError::QtyNotPositive => {
                ExecutionError::invalid_field("fill.qty", "must be greater than zero")
            }
            FillFactsError::PriceNotPositive => {
                ExecutionError::invalid_field("fill.price", "must be greater than zero")
            }
            FillFactsError::NegativeFee => {
                ExecutionError::invalid_field("fill.fee", "must not be negative")
            }
            FillFactsError::RemainingScale => ExecutionError::ScaleMismatch("fill.remaining"),
            FillFactsError::RemainingNegative => {
                ExecutionError::invalid_field("fill.remaining", "must not be negative")
            }
        }
    }
}

impl From<FillLedgerError> for ExecutionError {
    fn from(err: FillLedgerError) -> ExecutionError {
        match err {
            FillLedgerError::BlankFillId => {
                ExecutionError::invalid_field("fill_ledger.fill_id", "must not be blank")
            }
            FillLedgerError::DuplicateFill(id) => ExecutionError::DuplicateFill(id),
            FillLedgerError::Facts(facts) => facts.into(),
            FillLedgerError::Conflict { fill_id, differs } => {
                ExecutionError::FillConflict { fill_id, differs }
            }
            FillLedgerError::Overflow(field) => ExecutionError::Overflow(field),
        }
    }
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
