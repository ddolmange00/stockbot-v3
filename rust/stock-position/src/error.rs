//! Single error type for every position-lifecycle refusal.
//!
//! Nothing here is recoverable by substituting a default. A refused transition
//! leaves the caller holding the *unchanged* state, which is what makes a
//! duplicate or out-of-order event idempotent: the reducer returns an error and
//! the ledger is untouched.

use stock_data::quant::risk_sizer::NoEntryReason;
use stock_domain::error::DomainError;
use thiserror::Error;

use crate::capital::SagaState;

code_enum! {
    /// The named invariant a refused transition would have broken.
    ///
    /// The first seven map one-to-one onto `STRATEGY.md` §7 /
    /// `.claude/rules/architecture.md` "포지션 관리 원칙"; the rest are the
    /// structural rules those seven depend on (kill, unknown-recovery freeze).
    pub enum Invariant {
        /// §7-1 `stop 불변식`: a long stop may rise, never fall.
        StopRaiseOnly => "STOP_RAISE_ONLY",
        /// §6 / §7 `불타기 수학`: total planned loss stays inside the frozen 1R.
        RiskBudgetFixed => "RISK_BUDGET_FIXED",
        /// §5-2 / §7 `물타기`: an add must name a pre-declared ladder rung.
        PlannedLadderOnly => "PLANNED_LADDER_ONLY",
        /// §7 `불타기`: pyramiding requires the position to be in profit.
        PyramidWhileLosing => "PYRAMID_WHILE_LOSING",
        /// §8 `kill switch`: no new BUY/ADD while the kill is engaged.
        KillNewRiskBlocked => "KILL_NEW_RISK_BLOCKED",
        /// §14 / IMP-40 §11: while broker truth is unknown, quantity, cost
        /// basis and reservations are frozen and no order intent is emitted.
        UnknownRecoveryFrozen => "UNKNOWN_RECOVERY_FROZEN",
        /// §1 / §7-3: `ACCUMULATE → SWING` downgrade is forbidden.
        SleeveDowngrade => "SLEEVE_DOWNGRADE",
        /// §7-3: promotion while the position is losing is forbidden.
        PromotionWhileLosing => "PROMOTION_WHILE_LOSING",
    }
}

/// Every way a position transition can be refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PositionError {
    /// A named position invariant would have been broken.
    #[error("position invariant violated: {0}")]
    InvariantViolated(Invariant),

    /// The event's [`stock_domain::time::OrderingKey`] is not strictly after
    /// the last one applied — a duplicate or a replay arriving out of order.
    ///
    /// The state is returned unchanged, which is the idempotency guarantee.
    #[error("event ordering key {got} is not after the last applied key {last}")]
    NonMonotonicEvent {
        /// Stable id of the offending event's key.
        got: String,
        /// Stable id of the last applied key.
        last: String,
    },

    /// An add named a rung that is not in the plan, is already consumed, or
    /// would be taken out of the plan's declared order.
    #[error("unplanned add: {0}")]
    UnplannedAdd(String),

    /// The frozen 1R budget leaves no positive quantity for this add.
    #[error("no add quantity available: {}", .0.code())]
    NoAddQuantity(NoEntryReason),

    /// A per-order quantity equation would have been broken:
    /// `cumulative_filled + remaining + cancelled == submitted`, and no order
    /// may fill or release beyond its own remainder
    /// (GPT-AUTO-CHECK-8c-0002 P0-2).
    #[error("order {order} conservation violated: {detail}")]
    ConservationViolated {
        /// Broker order id.
        order: String,
        /// Which part of the equation broke.
        detail: String,
    },

    /// A fill named an order id that belongs to no submitted rung.
    /// `STRATEGY.md` §14: attribution is by order id, never by balance
    /// difference, so an unattributable fill is refused rather than guessed at.
    #[error("unattributed fill: {0}")]
    UnattributedFill(String),

    /// This fill id was already applied. Returning an error leaves quantity and
    /// capital untouched, which is the idempotency guarantee for a replay.
    #[error("duplicate fill id: {0}")]
    DuplicateFill(String),

    /// The state handed to the reducer is not well formed — for example a
    /// current stop below the initial one, or a quantity carrying a fractional
    /// scale. Refused rather than repaired.
    #[error("corrupt position state: {0}")]
    CorruptState(&'static str),

    /// A capital saga transition that the table does not allow.
    #[error("illegal capital saga transition {from} -> {to}")]
    IllegalSagaTransition {
        /// State the reservation was in.
        from: SagaState,
        /// State that was asked for.
        to: SagaState,
    },

    /// A reservation release was attempted while broker truth was `UNKNOWN`.
    /// Owner decision (GPT-REPLY-8c-0002 §2): release under `UNKNOWN` is
    /// forbidden, full stop.
    #[error("reservation release is forbidden while broker truth is UNKNOWN")]
    ReleaseUnderUnknown,

    /// A `Clock` event moved time backwards. Wall-clock regression is a clock
    /// health incident (OPS-17), not a reason to expire anything.
    #[error("clock went backward: {from} -> {to}")]
    ClockWentBackward {
        /// Last accepted clock value, ns.
        from: i64,
        /// Value the event carried, ns.
        to: i64,
    },

    /// The policy changed a field it does not own. Only the stop and the phase
    /// are the policy's to move.
    #[error("policy changed a field it does not own: {0}")]
    PolicyScopeViolation(&'static str),

    /// Two `Fixed` values that must share a scale did not.
    #[error("scale mismatch: {0}")]
    ScaleMismatch(&'static str),

    /// Integer arithmetic overflowed. Refused rather than wrapped.
    #[error("arithmetic overflow in {0}")]
    Overflow(&'static str),

    /// `SWING → ACCUMULATE` was requested but the §7-3 gate is not satisfied.
    #[error("promotion gate not met: {0}")]
    PromotionGateNotMet(&'static str),

    /// A field failed its own validation.
    #[error("invalid field {field}: {reason}")]
    InvalidField {
        /// Dotted field path.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// A `stock-domain` contract refused the value.
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// An unknown contract string was parsed.
    #[error("unknown contract code: {0}")]
    UnknownCode(String),
}

impl PositionError {
    /// Builds an [`PositionError::InvalidField`] without the call site
    /// repeating two `to_string()` calls.
    pub fn invalid_field(field: &str, reason: &str) -> PositionError {
        PositionError::InvalidField {
            field: field.to_string(),
            reason: reason.to_string(),
        }
    }
}
