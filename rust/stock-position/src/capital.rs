//! Capital reservation: two independent axes (owner decision, GPT-REPLY-8c-0002 §2).
//!
//! * **Axis A — [`ReservationClass`]**: what kind of claim this is.
//!   `HARD_RESERVED` locks cash, `CONDITIONAL_CLAIM` is a priority right that
//!   only shows up in the stress figure, `OPPORTUNISTIC` uses what is left.
//!   Available cash is `cash − hard_reserved` and nothing else
//!   ([`hard_reserved_notional`]).
//! * **Axis B — [`SagaState`]**: where the reservation is in its lifecycle.
//!   `STRATEGY.md` §1 `REQUESTED → PREPARED → SUBMITTING → BROKER_ACK |
//!   PARTIAL | REJECT | UNKNOWN → COMMITTED | RELEASED | RECOVERY_LOCK`.
//!
//! The two axes never merge into one enum: `HARD_RESERVED` is *not* a saga
//! state, and a class change is not a lifecycle step. The
//! `class_axis_is_independent_of_saga_axis` golden asserts the product is a
//! genuine product — the legal saga transitions are identical for all three
//! classes.
//!
//! Two rules carry the safety weight:
//!
//! * `UNKNOWN` may only go to `RECOVERY_LOCK`. Releasing capital because the
//!   broker stopped answering is how the same cash gets spent twice.
//! * A partial fill commits **only the filled quantity**; the unfilled
//!   remainder stays reserved until a cancel is *acknowledged* (IMP-40 §13).
//!
//! Persistence is out of this slice — `runtime.sqlite` still carries the old
//! four-state `capital_reservations.state` vocabulary, and promoting it needs a
//! `user_version` 3 migration inside `stock-domain`, which this worker does not
//! own. See the SPEC_CONFLICT note in the crate report.

use stock_domain::numeric::{Money, Price, Qty};

use crate::error::PositionError;
use crate::state::{checked_mul_qty_price, non_negative_qty, sub_fixed, whole_shares};

/// Axis A — what kind of claim the reservation is.
///
/// This is `stock_domain`'s enum, not a second copy of it. The one-way
/// promotion rule (`CONDITIONAL_CLAIM | OPPORTUNISTIC -> HARD_RESERVED`) lives
/// in [`stock_domain::reservation::ReservationClass::promote`] and is the only
/// way [`Reservation::promote_class`] may change a class, so there is exactly
/// one place that decides whether locked cash may stop being locked
/// (GPT-AUTO-CHECK-8c-0003 P0-2).
pub use stock_domain::reservation::ReservationClass;

code_enum! {
    /// Axis B — the reservation saga (`STRATEGY.md` §1).
    ///
    /// The broker is not a transaction participant, so this is a saga rather
    /// than a two-phase commit: every step is locally durable and the
    /// compensations are explicit.
    pub enum SagaState {
        /// A strategy asked for capital.
        Requested => "REQUESTED",
        /// Claim checked and provisionally held.
        Prepared => "PREPARED",
        /// Handed to execution; broker contact in flight.
        Submitting => "SUBMITTING",
        /// Broker acknowledged the order.
        BrokerAck => "BROKER_ACK",
        /// Partially filled: the filled part is committed, the remainder is
        /// still reserved.
        Partial => "PARTIAL",
        /// Broker rejected the order.
        Reject => "REJECT",
        /// Broker truth is unknown. Release is forbidden from here.
        Unknown => "UNKNOWN",
        /// Capital is deployed (terminal).
        Committed => "COMMITTED",
        /// Capital returned to free cash (terminal).
        Released => "RELEASED",
        /// Held pending reconciliation after an unknown outcome.
        RecoveryLock => "RECOVERY_LOCK",
    }
}

impl SagaState {
    /// Terminal saga states accept no further transition.
    pub const fn is_terminal(self) -> bool {
        matches!(self, SagaState::Committed | SagaState::Released)
    }

    /// The legal transition table.
    ///
    /// The safety-critical edge is the one that does **not** exist:
    /// `UNKNOWN -> RELEASED`. From `UNKNOWN` the only way out is
    /// `RECOVERY_LOCK`, and from there only a reconciliation outcome.
    pub const fn can_transition(self, to: SagaState) -> bool {
        match self {
            SagaState::Requested => matches!(
                to,
                SagaState::Prepared | SagaState::Reject | SagaState::Released
            ),
            SagaState::Prepared => matches!(
                to,
                SagaState::Submitting | SagaState::Reject | SagaState::Released
            ),
            SagaState::Submitting => matches!(
                to,
                SagaState::BrokerAck | SagaState::Partial | SagaState::Reject | SagaState::Unknown
            ),
            SagaState::BrokerAck => matches!(
                to,
                SagaState::Partial
                    | SagaState::Committed
                    | SagaState::Released
                    | SagaState::Unknown
            ),
            // Self-loop: each further partial fill is its own step.
            SagaState::Partial => matches!(
                to,
                SagaState::Partial
                    | SagaState::Committed
                    | SagaState::Released
                    | SagaState::Unknown
            ),
            SagaState::Reject => matches!(to, SagaState::Released),
            // Unknown never releases capital. Only the recovery lock.
            SagaState::Unknown => matches!(to, SagaState::RecoveryLock),
            // Reconciliation outcomes only.
            SagaState::RecoveryLock => matches!(
                to,
                SagaState::Partial | SagaState::Committed | SagaState::Released
            ),
            SagaState::Committed | SagaState::Released => false,
        }
    }
}

/// One capital reservation: a class, a saga position and the split between the
/// quantity still reserved and the quantity already committed.
///
/// Fields are private: `reserved_qty` and `committed_qty` only move through
/// [`Reservation::commit_filled`] and [`Reservation::release_remainder`], which
/// is what keeps "cancel requested" from releasing anything.
///
/// Deserialization routes through [`ReservationWire`] and
/// [`Reservation::validate`], so a stored or transmitted reservation satisfies
/// the same invariants as one built in process. Without that, a JSON document
/// could hand the runtime a `RELEASED` claim that still holds reserved shares,
/// and [`Reservation::hard_reserved_notional`] would report the locked cash as
/// zero (GPT-AUTO-CHECK-0002 P0-2).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ReservationWire")]
pub struct Reservation {
    class: ReservationClass,
    saga: SagaState,
    reserved_qty: Qty,
    committed_qty: Qty,
    unit_price: Price,
}

/// Untrusted shape of [`Reservation`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ReservationWire {
    class: ReservationClass,
    saga: SagaState,
    reserved_qty: Qty,
    committed_qty: Qty,
    unit_price: Price,
}

impl TryFrom<ReservationWire> for Reservation {
    type Error = PositionError;

    fn try_from(wire: ReservationWire) -> Result<Self, Self::Error> {
        let reservation = Reservation {
            class: wire.class,
            saga: wire.saga,
            reserved_qty: wire.reserved_qty,
            committed_qty: wire.committed_qty,
            unit_price: wire.unit_price,
        };
        reservation.validate()?;
        Ok(reservation)
    }
}

impl Reservation {
    /// Checks the shape invariants every construction path must satisfy.
    ///
    /// * quantities are non-negative whole shares;
    /// * the unit price is positive and shares no scale with the quantities;
    /// * the saga agrees with the quantities — a terminal `RELEASED` holds
    ///   nothing, a terminal `COMMITTED` holds nothing but has deployed
    ///   something, `PARTIAL` still has something outstanding, and nothing has
    ///   been committed before the broker has answered.
    pub fn validate(&self) -> Result<(), PositionError> {
        whole_shares("reservation.reserved_qty", self.reserved_qty)?;
        whole_shares("reservation.committed_qty", self.committed_qty)?;
        non_negative_qty("reservation.reserved_qty", self.reserved_qty)?;
        non_negative_qty("reservation.committed_qty", self.committed_qty)?;
        if self.unit_price.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "reservation.unit_price",
                "must be positive",
            ));
        }
        let reserved = self.reserved_qty.raw();
        let committed = self.committed_qty.raw();
        let bad = |reason: &str| PositionError::invalid_field("reservation.saga", reason);
        match self.saga {
            SagaState::Released if reserved != 0 || committed != 0 => {
                Err(bad("RELEASED holds neither reserved nor committed shares"))
            }
            SagaState::Committed if reserved != 0 => {
                Err(bad("COMMITTED has released every reserved share"))
            }
            SagaState::Committed if committed == 0 => Err(bad("COMMITTED has deployed something")),
            SagaState::Partial if reserved == 0 => {
                Err(bad("PARTIAL still has an outstanding remainder"))
            }
            SagaState::Requested | SagaState::Prepared if reserved == 0 => {
                Err(bad("a claim before submission reserves something"))
            }
            SagaState::Requested
            | SagaState::Prepared
            | SagaState::Submitting
            | SagaState::BrokerAck
                if committed != 0 =>
            {
                Err(bad("nothing is committed before a fill"))
            }
            _ => Ok(()),
        }
    }

    /// Opens a reservation in [`SagaState::Requested`].
    ///
    /// `unit_price` is the price the claim is measured at, so a claim's cash
    /// figure is an exact `qty × price` integer product rather than a float.
    pub fn new(
        class: ReservationClass,
        reserved_qty: Qty,
        unit_price: Price,
    ) -> Result<Reservation, PositionError> {
        whole_shares("reservation.reserved_qty", reserved_qty)?;
        if reserved_qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "reservation.reserved_qty",
                "must be positive",
            ));
        }
        let committed_qty = Qty::new(0, reserved_qty.scale())?;
        let reservation = Reservation {
            class,
            saga: SagaState::Requested,
            reserved_qty,
            committed_qty,
            unit_price,
        };
        reservation.validate()?;
        Ok(reservation)
    }

    /// The claim's class.
    pub const fn class(&self) -> ReservationClass {
        self.class
    }

    /// Where the reservation is in the saga.
    pub const fn saga(&self) -> SagaState {
        self.saga
    }

    /// Quantity still reserved and not yet filled.
    pub const fn reserved_qty(&self) -> Qty {
        self.reserved_qty
    }

    /// Quantity already filled and committed.
    pub const fn committed_qty(&self) -> Qty {
        self.committed_qty
    }

    /// Price the claim is measured at.
    pub const fn unit_price(&self) -> Price {
        self.unit_price
    }

    /// Promotes the claim's class (for example `CONDITIONAL_CLAIM` to
    /// `HARD_RESERVED` just before submission, `STRATEGY.md` §6).
    ///
    /// The saga position is untouched: the two axes are independent. The class
    /// axis, however, is **one-way** — the decision is delegated to
    /// [`ReservationClass::promote`], so a `HARD_RESERVED` claim cannot be
    /// demoted to `OPPORTUNISTIC` and quietly stop deducting cash from
    /// [`hard_reserved_notional`]. Demoting a hard reservation would free
    /// locked cash with no broker fact saying the order is gone, which is the
    /// same mistake as releasing on a cancel *request*.
    ///
    /// # Errors
    ///
    /// [`PositionError::Domain`] wrapping
    /// [`stock_domain::error::DomainError::InvalidTransition`] for any class
    /// move the domain rule refuses, including the no-op `X -> X`.
    pub fn promote_class(&self, to: ReservationClass) -> Result<Reservation, PositionError> {
        let class = self.class.promote(to)?;
        let promoted = Reservation {
            class,
            ..self.clone()
        };
        promoted.validate()?;
        Ok(promoted)
    }

    /// Moves along the saga, refusing anything the table does not allow.
    pub fn transition(&self, to: SagaState) -> Result<Reservation, PositionError> {
        if self.saga == SagaState::Unknown && to == SagaState::Released {
            return Err(PositionError::ReleaseUnderUnknown);
        }
        if !self.saga.can_transition(to) {
            return Err(PositionError::IllegalSagaTransition {
                from: self.saga,
                to,
            });
        }
        // Releasing *is* returning the reserved shares. Leaving them on a
        // `RELEASED` row would make `hard_reserved_notional` report zero for
        // capital that is still locked.
        let reserved_qty = if to == SagaState::Released {
            Qty::new(0, self.reserved_qty.scale())?
        } else {
            self.reserved_qty
        };
        let moved = Reservation {
            saga: to,
            reserved_qty,
            ..self.clone()
        };
        moved.validate()?;
        Ok(moved)
    }

    /// Commits exactly the filled quantity and leaves the remainder reserved.
    ///
    /// `filled` larger than what is reserved is a refusal, not a clamp: a fill
    /// bigger than the order is broker-truth divergence, and silently absorbing
    /// it would hide a duplicate fill.
    pub fn commit_filled(&self, filled: Qty) -> Result<Reservation, PositionError> {
        whole_shares("reservation.commit_filled", filled)?;
        non_negative_qty("reservation.commit_filled", filled)?;
        if filled.scale() != self.reserved_qty.scale() {
            return Err(PositionError::ScaleMismatch("reservation.commit_filled"));
        }
        if filled.raw() > self.reserved_qty.raw() {
            return Err(PositionError::invalid_field(
                "reservation.commit_filled",
                "fill exceeds the reserved quantity",
            ));
        }
        let remaining = sub_fixed("reservation.reserved_qty", self.reserved_qty, filled)?;
        let committed = Qty::new(
            self.committed_qty
                .raw()
                .checked_add(filled.raw())
                .ok_or(PositionError::Overflow("reservation.committed_qty"))?,
            self.committed_qty.scale(),
        )?;
        // A fill is itself an acknowledgement, so a reservation still in
        // `SUBMITTING` passes through `BROKER_ACK` rather than jumping the
        // table. `STRATEGY.md` §1 puts `COMMITTED` after one of the four
        // broker outcomes, never straight after the submit.
        let current = if self.saga == SagaState::Submitting {
            SagaState::BrokerAck
        } else {
            self.saga
        };
        let saga = if remaining.raw() == 0 {
            SagaState::Committed
        } else {
            SagaState::Partial
        };
        if current != saga && !current.can_transition(saga) {
            return Err(PositionError::IllegalSagaTransition {
                from: self.saga,
                to: saga,
            });
        }
        let filled = Reservation {
            class: self.class,
            saga,
            reserved_qty: remaining,
            committed_qty: committed,
            unit_price: self.unit_price,
        };
        filled.validate()?;
        Ok(filled)
    }

    /// Takes one more order's shares onto a lot's claim — the moment a planned
    /// rung of a lot opened at its entry ([`crate::PositionState::open_entry`])
    /// is sent: its conditional claim becomes `HARD_RESERVED` for exactly the
    /// shares of the order (`STRATEGY.md` §6 "주문 제출 직전 HARD_RESERVED").
    ///
    /// The lot's claim is the sum of its sent buys — what reconciliation
    /// re-derives from the order books (`Σ remaining`, `Σ filled`) — so a new
    /// order adds its shares to `reserved` and nothing else:
    ///
    /// | saga | after |
    /// |---|---|
    /// | `REQUESTED` … `PARTIAL` (an earlier order still working) | unchanged, `reserved += qty` |
    /// | `COMMITTED` (every earlier order finished, some shares bought) | `PARTIAL`, `reserved = qty` — the claim has a live remainder again |
    /// | `UNKNOWN`, `RECOVERY_LOCK` | refused: no new order while broker truth is unknown |
    /// | `REJECT`, `RELEASED` | refused: a claim that bought nothing backs no lot that can add |
    ///
    /// The `COMMITTED → PARTIAL` row is this method's alone and is not a saga
    /// transition: no reservation goes back on its broker's answer — the
    /// committed shares stay committed — the claim gains a new order. Only a
    /// `HARD_RESERVED` claim takes one, since a sent order locks its cash.
    pub fn extended_for_order(&self, qty: Qty) -> Result<Reservation, PositionError> {
        whole_shares("reservation.extend", qty)?;
        if qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "reservation.extend",
                "must be positive",
            ));
        }
        if self.class != ReservationClass::HardReserved {
            return Err(PositionError::invalid_field(
                "reservation.class",
                "a sent order locks its cash: only a HARD_RESERVED claim takes one",
            ));
        }
        let saga = match self.saga {
            SagaState::Unknown | SagaState::RecoveryLock => {
                return Err(PositionError::ReleaseUnderUnknown);
            }
            SagaState::Reject | SagaState::Released => {
                return Err(PositionError::IllegalSagaTransition {
                    from: self.saga,
                    to: SagaState::Partial,
                });
            }
            SagaState::Committed => SagaState::Partial,
            other => other,
        };
        let reserved = self
            .reserved_qty
            .raw()
            .checked_add(qty.raw())
            .ok_or(PositionError::Overflow("reservation.extend"))?;
        let extended = Reservation {
            saga,
            reserved_qty: Qty::new(reserved, self.reserved_qty.scale())?,
            ..self.clone()
        };
        extended.validate()?;
        Ok(extended)
    }

    /// Walks a fresh claim up to `SUBMITTING`, the step an order being sent
    /// takes; emitting the order is the submit itself.
    ///
    /// A claim already at `SUBMITTING` or beyond is returned unchanged, so a
    /// second order sent against the same reservation does not ask the table
    /// for a step it has already taken.
    pub(crate) fn armed_for_submission(&self) -> Result<Reservation, PositionError> {
        let mut armed = self.clone();
        if armed.saga == SagaState::Requested {
            armed = armed.transition(SagaState::Prepared)?;
        }
        if armed.saga == SagaState::Prepared {
            armed = armed.transition(SagaState::Submitting)?;
        }
        Ok(armed)
    }

    /// Releases the unfilled remainder — only valid once a cancel has been
    /// **acknowledged** (IMP-40 §13). A cancel *request* carries no released
    /// quantity, so it cannot reach this method.
    ///
    /// A cancel acknowledgement is itself the broker's answer about the order,
    /// so a reservation still in `SUBMITTING` — nothing filled, nothing
    /// acknowledged yet — passes through `BROKER_ACK` on its way to
    /// `RELEASED`, the same step [`Reservation::commit_filled`] takes for a
    /// fill. The table has no `SUBMITTING -> RELEASED` edge, and without the
    /// step the one cancel an unfilled order ends with was refused.
    pub fn release_remainder(&self, released: Qty) -> Result<Reservation, PositionError> {
        if self.saga == SagaState::Unknown || self.saga == SagaState::RecoveryLock {
            return Err(PositionError::ReleaseUnderUnknown);
        }
        whole_shares("reservation.release_remainder", released)?;
        non_negative_qty("reservation.release_remainder", released)?;
        if released.scale() != self.reserved_qty.scale() {
            return Err(PositionError::ScaleMismatch(
                "reservation.release_remainder",
            ));
        }
        if released.raw() > self.reserved_qty.raw() {
            return Err(PositionError::invalid_field(
                "reservation.release_remainder",
                "release exceeds the reserved quantity",
            ));
        }
        let remaining = sub_fixed("reservation.reserved_qty", self.reserved_qty, released)?;
        let saga = if remaining.raw() == 0 {
            if self.committed_qty.raw() > 0 {
                SagaState::Committed
            } else {
                SagaState::Released
            }
        } else {
            self.saga
        };
        let current = if saga != self.saga && self.saga == SagaState::Submitting {
            SagaState::BrokerAck
        } else {
            self.saga
        };
        if saga != self.saga && !current.can_transition(saga) {
            return Err(PositionError::IllegalSagaTransition {
                from: self.saga,
                to: saga,
            });
        }
        let settled = Reservation {
            class: self.class,
            saga,
            reserved_qty: remaining,
            committed_qty: self.committed_qty,
            unit_price: self.unit_price,
        };
        settled.validate()?;
        Ok(settled)
    }

    /// Settles the reservation from an execution-supplied allocation.
    ///
    /// Only reachable from [`SagaState::RecoveryLock`], and only with explicit
    /// reserved/committed quantities. A net broker position is not an
    /// allocation: it cannot say which order filled, so it cannot reach this
    /// method (GPT-AUTO-CHECK-8c-0002 P0-3).
    pub fn settle(&self, reserved: Qty, committed: Qty) -> Result<Reservation, PositionError> {
        if self.saga != SagaState::RecoveryLock {
            return Err(PositionError::IllegalSagaTransition {
                from: self.saga,
                to: SagaState::Committed,
            });
        }
        for (field, value) in [
            ("reservation.settle.reserved", reserved),
            ("reservation.settle.committed", committed),
        ] {
            whole_shares("reservation.settle", value)?;
            non_negative_qty(field, value)?;
        }
        let saga = if reserved.raw() > 0 {
            SagaState::Partial
        } else if committed.raw() > 0 {
            SagaState::Committed
        } else {
            SagaState::Released
        };
        if !self.saga.can_transition(saga) {
            return Err(PositionError::IllegalSagaTransition {
                from: self.saga,
                to: saga,
            });
        }
        let resolved = Reservation {
            class: self.class,
            saga,
            reserved_qty: reserved,
            committed_qty: committed,
            unit_price: self.unit_price,
        };
        resolved.validate()?;
        Ok(resolved)
    }

    /// Keeps the reservation **inside** [`SagaState::RecoveryLock`] while
    /// writing down what is now known about it.
    ///
    /// This is the partial-attribution counterpart of [`Reservation::settle`]:
    /// reconciliation named some of the orders that own this reservation but
    /// not all of them, so the saga may not terminate. The quantities the
    /// caller passes are the ones still owned by orders the broker has *not*
    /// accounted for, plus whatever the attributed orders left outstanding —
    /// their capital stays locked until every relevant order is attributed
    /// (GPT-AUTO-CHECK-8c-0003 P0-1).
    ///
    /// The lock may only ever shrink, and only by the quantity an attributed
    /// order resolved. A larger `reserved` than the one held is a refusal: a
    /// reconciliation cannot invent a claim on cash.
    pub fn retain_locked(
        &self,
        reserved: Qty,
        committed: Qty,
    ) -> Result<Reservation, PositionError> {
        if self.saga != SagaState::RecoveryLock {
            return Err(PositionError::IllegalSagaTransition {
                from: self.saga,
                to: SagaState::RecoveryLock,
            });
        }
        for (field, value) in [
            ("reservation.retain_locked.reserved", reserved),
            ("reservation.retain_locked.committed", committed),
        ] {
            whole_shares(field, value)?;
            non_negative_qty(field, value)?;
        }
        if reserved.scale() != self.reserved_qty.scale()
            || committed.scale() != self.committed_qty.scale()
        {
            return Err(PositionError::ScaleMismatch("reservation.retain_locked"));
        }
        if reserved.raw() > self.reserved_qty.raw() {
            return Err(PositionError::invalid_field(
                "reservation.retain_locked.reserved",
                "a recovery lock may shrink but never grow",
            ));
        }
        let held = Reservation {
            class: self.class,
            saga: SagaState::RecoveryLock,
            reserved_qty: reserved,
            committed_qty: committed,
            unit_price: self.unit_price,
        };
        held.validate()?;
        Ok(held)
    }

    /// Cash this reservation locks: `reserved_qty × unit_price` for
    /// `HARD_RESERVED`, zero for the other two classes.
    pub fn hard_reserved_notional(&self) -> Result<Money, PositionError> {
        if self.class != ReservationClass::HardReserved || self.saga.is_terminal() {
            return Ok(Money::new(0, self.unit_price.scale())?);
        }
        checked_mul_qty_price(
            "reservation.hard_reserved_notional",
            self.reserved_qty,
            self.unit_price,
        )
    }
}

/// Available-cash deduction over a set of reservations.
///
/// Only [`ReservationClass::HardReserved`] is deducted — that is the whole
/// point of the class axis (`STRATEGY.md` §1: "가용현금 = 계좌 현금 −
/// hard_reserved"). Conditional claims are stress demand and are reported
/// separately; they are not a cash deduction.
pub fn hard_reserved_notional(
    reservations: &[Reservation],
    scale: u8,
) -> Result<Money, PositionError> {
    let mut total: i64 = 0;
    for reservation in reservations {
        let amount = reservation.hard_reserved_notional()?;
        if amount.scale() != scale {
            return Err(PositionError::ScaleMismatch("hard_reserved_notional.scale"));
        }
        total = total
            .checked_add(amount.raw())
            .ok_or(PositionError::Overflow("hard_reserved_notional"))?;
    }
    Ok(Money::new(total, scale)?)
}
