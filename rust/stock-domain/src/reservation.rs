//! Capital reservation: **two independent axes** (`STRATEGY.md` §1, owner
//! decision GPT-REPLY-8c-0002 Decision 2, recorded in `plan/S8.md` §D).
//!
//! Axis A — [`ReservationClass`]: *how hard* the claim on cash is.
//! `HARD_RESERVED` locks cash, `CONDITIONAL_CLAIM` is a priority right that only
//! contributes to stress demand, `OPPORTUNISTIC` is a right to use whatever is
//! left. `STRATEGY.md` §1: "Capital Brain 은 `free cash − hard_reserved` 를
//! 보호하고 conditional claims 의 **동시 발생 stress** 를 계산한다".
//!
//! Axis B — [`ReservationSagaState`]: *where in the allocation saga* the
//! reservation is. The broker is not a transaction participant, so this is a
//! saga and not two-phase commit.
//!
//! The two are **not** one enum. `HARD_RESERVED` is a class, not a step; mixing
//! them makes "a hard reservation that is still only REQUESTED" inexpressible
//! and invites a single column to answer two different questions. The storage
//! side keeps them as two columns (`migrations/runtime.sql`
//! `capital_reservations.reservation_class` and `.state`).
//!
//! `EXPIRED` is a terminal of axis B only. It is the TTL fact
//! (`capital_reservations.expires_at_ns` elapsed) and it is kept separate from
//! `RELEASED` because "nobody ever claimed it" and "it was given back" are
//! different histories. It is not part of the §1 saga sentence; it is carried
//! under the owner decision recorded in `plan/S8.md` §D.

use crate::error::DomainError;
use crate::execution::OrderState;

code_enum! {
    /// How hard a reservation claims cash (`STRATEGY.md` §1 "조건부 청구권 3단").
    pub enum ReservationClass {
        /// Cash is locked. Available cash = account cash − hard reserved.
        HardReserved => "HARD_RESERVED",
        /// Priority right if the condition triggers; cash is not fully locked.
        /// Contributes to concurrent-stress demand, not to the cash deduction.
        ConditionalClaim => "CONDITIONAL_CLAIM",
        /// A right to use capital that is left over.
        Opportunistic => "OPPORTUNISTIC",
    }
}

impl ReservationClass {
    /// Whether this class deducts from available cash.
    ///
    /// Only `HARD_RESERVED` does. Deducting conditional claims as well is the
    /// failure `STRATEGY.md` §1 names outright — twenty candidates each
    /// reserving their second and third ladder legs makes cash look like zero.
    pub const fn locks_cash(self) -> bool {
        matches!(self, ReservationClass::HardReserved)
    }

    /// Whether this class is counted in the concurrent-stress calculation.
    pub const fn is_stress_demand(self) -> bool {
        matches!(self, ReservationClass::ConditionalClaim)
    }

    /// Legal class promotions.
    ///
    /// `STRATEGY.md` §6: a planned ladder's leg 2/3 is a `CONDITIONAL_CLAIM`
    /// and is promoted to `HARD_RESERVED` immediately before the order is
    /// submitted. Opportunistic use is promoted the same way. The reverse is
    /// refused: demoting a `HARD_RESERVED` claim would free locked cash without
    /// any broker fact saying the order is gone, which is the same mistake as
    /// releasing on a cancel request.
    pub const fn can_promote_to(self, to: ReservationClass) -> bool {
        match self {
            ReservationClass::ConditionalClaim | ReservationClass::Opportunistic => {
                matches!(to, ReservationClass::HardReserved)
            }
            ReservationClass::HardReserved => false,
        }
    }

    /// Rejects an illegal promotion instead of silently ignoring it.
    pub fn promote(self, to: ReservationClass) -> Result<ReservationClass, DomainError> {
        if self.can_promote_to(to) {
            Ok(to)
        } else {
            Err(DomainError::InvalidTransition)
        }
    }
}

code_enum! {
    /// Capital allocation saga state (`STRATEGY.md` §1).
    ///
    /// `REQUESTED → PREPARED → SUBMITTING → BROKER_ACK | PARTIAL | REJECT |
    /// UNKNOWN → COMMITTED | RELEASED | RECOVERY_LOCK`, plus the TTL terminal
    /// `EXPIRED`.
    pub enum ReservationSagaState {
        /// A strategy asked the account Capital Brain for capital.
        Requested => "REQUESTED",
        /// Claim check passed; capital is provisionally held.
        Prepared => "PREPARED",
        /// The order is being handed to execution / the broker.
        Submitting => "SUBMITTING",
        /// The broker acknowledged the order the capital backs.
        BrokerAck => "BROKER_ACK",
        /// Part of the order filled; the unfilled remainder is still held.
        Partial => "PARTIAL",
        /// The broker refused the order. Nothing will consume the capital.
        Reject => "REJECT",
        /// Broker truth is unavailable. **Releasing here is forbidden.**
        Unknown => "UNKNOWN",
        /// The capital was deployed into a position (terminal).
        Committed => "COMMITTED",
        /// The capital was given back (terminal).
        Released => "RELEASED",
        /// The TTL elapsed without the capital being claimed (terminal).
        Expired => "EXPIRED",
        /// Reconciliation could not settle the saga; it is frozen for manual
        /// resolution and is **not** terminal.
        RecoveryLock => "RECOVERY_LOCK",
    }
}

impl ReservationSagaState {
    /// Terminal states accept no further transition.
    ///
    /// `RECOVERY_LOCK` is **not** terminal: a frozen saga still has to be
    /// resolved, and calling it terminal would make "we never found out"
    /// indistinguishable from "we settled it".
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            ReservationSagaState::Reject
                | ReservationSagaState::Committed
                | ReservationSagaState::Released
                | ReservationSagaState::Expired
        )
    }

    /// Whether broker truth for this saga is currently unknown.
    pub const fn is_truth_unknown(self) -> bool {
        matches!(
            self,
            ReservationSagaState::Unknown | ReservationSagaState::RecoveryLock
        )
    }

    /// Legal transition table.
    ///
    /// The two edges that do **not** exist are the point of the table:
    /// `UNKNOWN -> RELEASED` and `RECOVERY_LOCK -> RELEASED`
    /// (`STRATEGY.md` §1: "**UNKNOWN 이면 예약 해제 금지**"). Capital may only be
    /// handed back once broker truth says what consumed it, so both paths go
    /// through a known state first.
    ///
    /// `PARTIAL -> COMMITTED` books only the filled portion; the unfilled
    /// remainder stays reserved, which is why `PARTIAL` also self-loops (one
    /// transition per additional fill) and may end at `EXPIRED` rather than
    /// being force-released.
    pub const fn can_transition(self, to: ReservationSagaState) -> bool {
        match self {
            ReservationSagaState::Requested => matches!(
                to,
                ReservationSagaState::Prepared
                    | ReservationSagaState::Reject
                    | ReservationSagaState::Released
            ),
            ReservationSagaState::Prepared => matches!(
                to,
                ReservationSagaState::Submitting
                    | ReservationSagaState::Released
                    | ReservationSagaState::Expired
            ),
            ReservationSagaState::Submitting => matches!(
                to,
                ReservationSagaState::BrokerAck
                    | ReservationSagaState::Partial
                    | ReservationSagaState::Reject
                    | ReservationSagaState::Unknown
            ),
            ReservationSagaState::BrokerAck => matches!(
                to,
                ReservationSagaState::Partial
                    | ReservationSagaState::Committed
                    | ReservationSagaState::Released
                    | ReservationSagaState::Unknown
            ),
            ReservationSagaState::Partial => matches!(
                to,
                ReservationSagaState::Partial
                    | ReservationSagaState::Committed
                    | ReservationSagaState::Released
                    | ReservationSagaState::Expired
                    | ReservationSagaState::Unknown
            ),
            // Reconciliation outcomes only. No RELEASED: see the table docs.
            ReservationSagaState::Unknown => matches!(
                to,
                ReservationSagaState::BrokerAck
                    | ReservationSagaState::Partial
                    | ReservationSagaState::Committed
                    | ReservationSagaState::Reject
                    | ReservationSagaState::RecoveryLock
            ),
            // Manual resolution outcomes only. No RELEASED, same reason.
            ReservationSagaState::RecoveryLock => matches!(
                to,
                ReservationSagaState::BrokerAck
                    | ReservationSagaState::Partial
                    | ReservationSagaState::Committed
                    | ReservationSagaState::Reject
            ),
            ReservationSagaState::Reject
            | ReservationSagaState::Committed
            | ReservationSagaState::Released
            | ReservationSagaState::Expired => false,
        }
    }

    /// Rejects an illegal transition instead of silently ignoring it.
    pub fn transition(self, to: ReservationSagaState) -> Result<ReservationSagaState, DomainError> {
        if self.can_transition(to) {
            Ok(to)
        } else {
            Err(DomainError::InvalidTransition)
        }
    }
}

/// Whether the capital held for an order may be released, given the order state.
///
/// This is the bridge between the two contracts, and it exists for exactly one
/// case: a cancel in flight. Sending a cancel is not the broker confirming it
/// (GPT-REPLY-8c-0002 Decision 1; `plan/impl/IMP-40-LIFECYCLE.md` §13 "cancel
/// 요청만 보낸 상태에서는 해제 금지"), so `PENDING_CANCEL` holds the remainder
/// just as `SUBMITTED`/`ACK`/`PARTIAL` do.
///
/// `FILLED` is `false` because a filled order **commits** its reservation
/// (`COMMITTED`) rather than releasing it — routing a fill through `RELEASED`
/// would return capital that is standing in a position.
pub const fn release_is_allowed_under(order_state: OrderState) -> bool {
    match order_state {
        // No broker has the order; nothing can consume the capital.
        OrderState::Intent | OrderState::Preflight => true,
        // Broker truth says the order is dead.
        OrderState::Cancelled | OrderState::Rejected => true,
        // The order may still consume capital, or already has.
        OrderState::Submitted
        | OrderState::Ack
        | OrderState::Partial
        | OrderState::PendingCancel
        | OrderState::Filled
        | OrderState::UnknownRecovery => false,
    }
}
