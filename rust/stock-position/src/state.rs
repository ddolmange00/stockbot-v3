//! Position state — an immutable value, advanced only by the reducer.
//!
//! Every transition returns a **new** [`PositionState`]; nothing mutates in
//! place. That is what makes "run the same event tape twice from the same
//! state and get the same result" a property the type system helps with rather
//! than a convention.
//!
//! # Two ledgers, not one
//!
//! The lot carries an exact [`PositionState::cost_basis`] in money **and** a
//! displayed [`PositionState::avg_price`]. Risk is always computed from the
//! exact cost, never from `qty × avg`: the average is a rounded quotient, and
//! a rounded quotient drifts by a tick per share, which is exactly the size of
//! the headroom a planned ladder is sized against.
//!
//! # Per-order progress
//!
//! Each planned rung carries an [`OrderProgress`] once it is submitted, and so
//! does the [`EntryOrder`] of a lot opened when its entry was sent
//! (`STRATEGY.md` §14: "order_id·계획 rung id·누적 체결량·잔여 예약 리스크를
//! 포지션 원장에 영속"). Every fill and cancel keeps
//! `cumulative_filled + remaining + cancelled == submitted`, and a cancel
//! acknowledgement can only release **that order's** remainder — the aggregate
//! reservation cannot be raided on another rung's behalf.
//!
//! # Scale contract
//!
//! * `qty` is whole shares: `scale == 0`.
//! * `avg_price`, `stop` and every rung price share one price scale.
//! * `cost_basis` and `initial_risk_1r` (money) share the **price** scale, so
//!   `qty × price` is an exact integer product at that scale — the convention
//!   `stock_data::quant::risk_sizer` uses for its notional.
//!
//! A mismatch is [`PositionError::ScaleMismatch`], never a silent rescale.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Fixed, Money, Price, Qty, RoundMode};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;

use crate::capital::{Reservation, ReservationClass, SagaState};
use crate::error::PositionError;
use crate::fill::{FillFacts, FillLedger};
use crate::intent::{Purpose, Side};

/// `STRATEGY.md` §7 "불타기": at most three pyramid adds per position.
pub const MAX_PYRAMID_ADDS: usize = 3;

// ── numeric helpers ──────────────────────────────────────────────────────────

/// Refuses a quantity that is not a whole number of shares.
pub(crate) fn whole_shares(field: &'static str, qty: Qty) -> Result<(), PositionError> {
    if qty.scale() != 0 {
        return Err(PositionError::ScaleMismatch(field));
    }
    Ok(())
}

/// Refuses a negative quantity.
pub(crate) fn non_negative_qty(field: &str, qty: Qty) -> Result<(), PositionError> {
    if qty.raw() < 0 {
        return Err(PositionError::invalid_field(field, "must not be negative"));
    }
    Ok(())
}

/// `a - b` at a shared scale, refusing a mismatch and an overflow.
pub(crate) fn sub_fixed(field: &'static str, a: Fixed, b: Fixed) -> Result<Fixed, PositionError> {
    if a.scale() != b.scale() {
        return Err(PositionError::ScaleMismatch(field));
    }
    let raw = a
        .raw()
        .checked_sub(b.raw())
        .ok_or(PositionError::Overflow(field))?;
    Ok(Fixed::new(raw, a.scale())?)
}

/// `qty × price` as money on the price's grid — exact integer arithmetic,
/// the same product `risk_sizer::notional_of` computes.
pub(crate) fn checked_mul_qty_price(
    field: &'static str,
    qty: Qty,
    price: Price,
) -> Result<Money, PositionError> {
    whole_shares(field, qty)?;
    let raw = price
        .raw()
        .checked_mul(qty.raw())
        .ok_or(PositionError::Overflow(field))?;
    Ok(Money::new(raw, price.scale())?)
}

/// Refuses a `SWING` lot with no stop. `STRATEGY.md` §7-1 manages SWING by a
/// structural stop and §7-2 exempts only ACCUMULATE ("종목별 하드 스탑 없음"),
/// so a SWING lot without one has nothing its §7-1 lattice or its protection
/// deadline could act on.
pub(crate) fn refuse_swing_without_stop(
    field: &str,
    sleeve: Sleeve,
    stop: Option<Price>,
) -> Result<(), PositionError> {
    if sleeve == Sleeve::Swing && stop.is_none() {
        return Err(PositionError::invalid_field(
            field,
            "a SWING lot carries its structural stop; only ACCUMULATE has none",
        ));
    }
    Ok(())
}

/// `Σ qty` over the fills of one ledger that name `order_id` on `side`.
///
/// The named half of an order's filled quantity, on either side of the book:
/// an [`ExitOrder`]'s for `SELL`, a rung [`OrderProgress`]'s for `BUY`. Kept
/// as one function so the reducer, the invariant gate and the goldens all ask
/// the question the same way.
pub(crate) fn sum_named_fills(
    ledger: &FillLedger,
    order_id: &OrderId,
    side: Side,
) -> Result<i64, PositionError> {
    let mut total: i64 = 0;
    for fill_id in ledger.ids() {
        let Some(facts) = ledger.get(fill_id) else {
            continue;
        };
        if facts.side() != side || facts.order_id() != Some(order_id) {
            continue;
        }
        total = total
            .checked_add(facts.qty().raw())
            .ok_or(PositionError::Overflow("order.named_filled"))?;
    }
    Ok(total)
}

/// `ceil(num / den)` for a positive denominator, correct for a negative
/// numerator too (truncation toward zero is already the ceiling there).
pub(crate) fn ceil_div(num: i64, den: i64) -> i64 {
    debug_assert!(den > 0);
    if num > 0 {
        (num + den - 1) / den
    } else {
        num / den
    }
}

// ── identifiers ──────────────────────────────────────────────────────────────

macro_rules! string_id {
    ($(#[$meta:meta])* $name:ident, $field:literal) => {
        $(#[$meta])*
        ///
        /// Both directions of serde go through the plain string: serializing
        /// converts to [`String`], deserializing converts back through
        /// [`TryFrom`], which calls `new`. A blank id therefore cannot arrive
        /// from a stored ledger any more than from a call site.
        #[derive(
            Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord,
            serde::Serialize, serde::Deserialize
        )]
        #[serde(into = "String", try_from = "String")]
        pub struct $name(String);

        impl $name {
            /// Rejects a blank id — attribution by a blank string is no
            /// attribution at all.
            pub fn new(id: impl Into<String>) -> Result<$name, PositionError> {
                let id = id.into();
                if id.trim().is_empty() {
                    return Err(PositionError::invalid_field($field, "must not be blank"));
                }
                Ok($name(id))
            }

            /// The validated id.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl From<$name> for String {
            fn from(id: $name) -> String {
                id.0
            }
        }

        impl TryFrom<String> for $name {
            type Error = PositionError;

            fn try_from(id: String) -> Result<$name, PositionError> {
                $name::new(id)
            }
        }

        impl core::fmt::Display for $name {
            fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(
    /// Stable identifier of a planned rung.
    RungId,
    "rung_id"
);
string_id!(
    /// Broker order identifier. The only legal attribution key for a fill
    /// (`STRATEGY.md` §14) — never a balance difference.
    OrderId,
    "order_id"
);
string_id!(
    /// Broker fill identifier, used to make a replayed fill a no-op.
    FillId,
    "fill_id"
);

// ── vocabulary ───────────────────────────────────────────────────────────────

code_enum! {
    /// Where the position is in its life.
    ///
    /// `UnknownRecovery` is not a degraded `Open`: while it holds, quantity,
    /// cost basis and reservations are frozen and no order intent leaves the
    /// reducer. The only way out is an **attributed**
    /// [`crate::PositionEvent::Reconciled`].
    pub enum PositionPhase {
        /// Held and managed normally. A lot holding nothing is `OPEN` while a
        /// buy can still fill into it — its entry still working, or a buy a
        /// full exit asked to cancel that the broker has not confirmed.
        Open => "OPEN",
        /// A reduce (TP, partial exit) is working.
        Reducing => "REDUCING",
        /// A full exit is working.
        Exiting => "EXITING",
        /// Flat, with no buy order still live (terminal).
        Closed => "CLOSED",
        /// Broker truth unknown; reconcile before anything else.
        UnknownRecovery => "UNKNOWN_RECOVERY",
    }
}

impl PositionPhase {
    /// A closed position accepts no further management.
    pub const fn is_terminal(self) -> bool {
        matches!(self, PositionPhase::Closed)
    }
}

code_enum! {
    /// Horizon tag (`STRATEGY.md` §1 "지평 태그"). Capital is not split by
    /// sleeve; the exit rules are (`STRATEGY.md` §7).
    pub enum Sleeve {
        /// Structural stop, one day to a few weeks.
        Swing => "SWING",
        /// Accumulate over months; no per-name hard stop.
        Accumulate => "ACCUMULATE",
    }
}

code_enum! {
    /// How a lot came to exist, and so where its opening is recorded.
    ///
    /// Stated rather than inferred from whether [`PositionState::entry`] is
    /// present: an absent entry and a deleted one are the same document to a
    /// parser, and a lot that lost its entry order can no longer attribute the
    /// fills that order still sends (safety audit S2-3). The pair is fixed —
    /// `ENTRY_ORDER` names its entry and `FILL` has none — and checked on
    /// every door ([`crate::safety::check_state_wellformed`]).
    pub enum LotOrigin {
        /// Opened by an opening fill already applied ([`PositionState::open`]).
        Fill => "FILL",
        /// Opened when its entry order was sent ([`PositionState::open_entry`]);
        /// the entry order stays part of the lot for its whole life.
        EntryOrder => "ENTRY_ORDER",
    }
}

code_enum! {
    /// Kill-switch latch as this position sees it.
    ///
    /// A typed latch rather than a bare `bool`, so "kill engaged" reads the
    /// same in a log line, a golden name and the state dump.
    pub enum KillState {
        /// Trading allowed.
        Clear => "CLEAR",
        /// New risk blocked; protective exits still allowed.
        Engaged => "ENGAGED",
    }
}

code_enum! {
    /// Which kind of pre-declared add a rung is.
    ///
    /// The distinction is the anti-martingale boundary: a `Ladder` rung is the
    /// planned averaging-down leg of `STRATEGY.md` §5-2 and may never expand
    /// risk; a `Pyramid` rung is the §7 add-into-profit leg and carries a
    /// mandatory stop raise.
    pub enum RungKind {
        /// Planned ladder leg below the entry (descending price, non-increasing size).
        Ladder => "LADDER",
        /// Pyramid leg above the entry (ascending price, halving size).
        Pyramid => "PYRAMID",
        /// The planned main entry of a starter lot (`STRATEGY.md` §5-2 leg 1):
        /// taken at the scenario trigger, above the starter and every ladder
        /// leg, sized like a ladder leg against what the frozen 1R has left.
        /// It is the breakout branch of the same budget the ladder legs are
        /// the pullback branch of, so it adds no risk the plan did not own and
        /// needs no profit: the starter already bought below it.
        Main => "MAIN",
    }
}

code_enum! {
    /// Lifecycle of one planned rung.
    ///
    /// `CancelPending` is the position-side name for "a cancel was requested
    /// and the broker has not answered". It is deliberately **not** terminal:
    /// owner decision 1 (`GPT-REPLY-8c-0002`) says a cancel request never
    /// becomes a cancellation on its own, and additional fills may still
    /// arrive while the cancel is in flight. The authoritative order-side
    /// state is `OrderState::PendingCancel` in `stock-domain`, which a
    /// separate contract slice is adding; the mapping is one to one.
    pub enum RungStatus {
        /// Declared in the plan, nothing submitted.
        Planned => "PLANNED",
        /// An order is working at the broker.
        Working => "WORKING",
        /// A cancel was requested; the order is still live until the broker
        /// answers.
        CancelPending => "CANCEL_PENDING",
        /// Fully filled (terminal).
        Filled => "FILLED",
        /// Cancel acknowledged; the unfilled remainder was released (terminal).
        Reaped => "REAPED",
        /// Written off before any order was sent (terminal): the price traded
        /// through the planned level before the leg rested, the plan was
        /// resolved another way, or its scenario ended (`STRATEGY.md` §5-2
        /// "갭이 계획가를 관통하면 체결을 발명하지 않고 leg 를 폐기"). It held a
        /// conditional claim only, so nothing is released.
        Discarded => "DISCARDED",
    }
}

impl RungStatus {
    /// Whether an order is live at the broker and may still fill.
    pub const fn is_open(self) -> bool {
        matches!(self, RungStatus::Working | RungStatus::CancelPending)
    }

    /// Whether the rung can never change again.
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            RungStatus::Filled | RungStatus::Reaped | RungStatus::Discarded
        )
    }
}

// ── per-order progress ───────────────────────────────────────────────────────

/// What one submitted order has actually done.
///
/// The four order quantities are stored, and the conservation equation
/// `cumulative_filled + remaining + cancelled == submitted` is checked by
/// `build` on every construction path. Storing `remaining` rather than
/// recomputing it is deliberate: `STRATEGY.md` §14 requires the remaining
/// reservation to be persisted per order, and a stored value that is validated
/// on the way in cannot silently disagree with the other three.
///
/// Serde goes through `OrderProgressWire` in both directions, so a stored or
/// transmitted order carries the same equation as one built in process: the
/// `TryFrom` calls `OrderProgress::build`, the single construction path,
/// rather than restating the check.
///
/// # Named and unnamed fills — the BUY-side witness
///
/// `cumulative_filled` has the same two parts [`ExitOrder::filled`] has.
/// Shares that arrived as a [`crate::PositionEvent::Fill`] carry a [`FillId`]
/// and are in the lot's [`crate::PositionState::fills`] ledger; shares that
/// arrived as a broker **cumulative** through reconciliation carry no identity
/// at all, and [`OrderProgress::unnamed_filled`] counts them.
///
/// Without that witness a late named BUY fill naming shares reconciliation had
/// already counted passed the order's own conservation equation — the rung's
/// remainder still covered it — and was applied a second time: broker truth
/// 105 became a local 110 (`GPT-AUTO-CHECK-8c-0009` P0-2). It is the exact
/// mirror of the SELL-side [`ExitOrder::unnamed_filled`], and the reducer
/// judges both through the same function.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "OrderProgressWire", try_from = "OrderProgressWire")]
pub struct OrderProgress {
    order_id: OrderId,
    submitted: Qty,
    cumulative_filled: Qty,
    remaining: Qty,
    cancelled: Qty,
    /// Of `cumulative_filled`, the shares reconciliation counted **without** a
    /// [`FillId`]. See the type documentation.
    unnamed_filled: Qty,
}

/// Untrusted shape of [`OrderProgress`]; only reachable through `TryFrom`.
///
/// Field order matches [`OrderProgress`] exactly, so the JSON a ledger already
/// holds is byte-for-byte what this type emits.
///
/// `unnamed_filled` has no `serde` default, for the reason
/// [`ExitOrderWire::cancelled`](ExitOrder) has none: a document written
/// without the witness and one whose witness was deleted would otherwise be
/// the same document, and the difference is a late fill applied twice.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderProgressWire {
    order_id: OrderId,
    submitted: Qty,
    cumulative_filled: Qty,
    remaining: Qty,
    cancelled: Qty,
    unnamed_filled: Qty,
}

impl From<OrderProgress> for OrderProgressWire {
    fn from(progress: OrderProgress) -> OrderProgressWire {
        OrderProgressWire {
            order_id: progress.order_id,
            submitted: progress.submitted,
            cumulative_filled: progress.cumulative_filled,
            remaining: progress.remaining,
            cancelled: progress.cancelled,
            unnamed_filled: progress.unnamed_filled,
        }
    }
}

impl TryFrom<OrderProgressWire> for OrderProgress {
    type Error = PositionError;

    fn try_from(wire: OrderProgressWire) -> Result<OrderProgress, PositionError> {
        for value in [
            wire.cumulative_filled,
            wire.remaining,
            wire.cancelled,
            wire.unnamed_filled,
        ] {
            whole_shares("order.wire", value)?;
        }
        OrderProgress::build(
            wire.order_id,
            wire.submitted,
            wire.cumulative_filled.raw(),
            wire.remaining.raw(),
            wire.cancelled.raw(),
            wire.unnamed_filled.raw(),
        )
    }
}

impl OrderProgress {
    /// The one construction path: assembles the four quantities and refuses
    /// anything that does not balance.
    fn build(
        order_id: OrderId,
        submitted: Qty,
        cumulative_filled: i64,
        remaining: i64,
        cancelled: i64,
        unnamed_filled: i64,
    ) -> Result<OrderProgress, PositionError> {
        whole_shares("order.submitted", submitted)?;
        if cumulative_filled < 0 || remaining < 0 || cancelled < 0 || unnamed_filled < 0 {
            return Err(PositionError::ConservationViolated {
                order: order_id.to_string(),
                detail: "no component of an order quantity may be negative".to_string(),
            });
        }
        if cumulative_filled + remaining + cancelled != submitted.raw() {
            return Err(PositionError::ConservationViolated {
                order: order_id.to_string(),
                detail: "filled + remaining + cancelled must equal submitted".to_string(),
            });
        }
        if unnamed_filled > cumulative_filled {
            return Err(PositionError::ConservationViolated {
                order: order_id.to_string(),
                detail: format!(
                    "{unnamed_filled} shares counted without a fill id exceed the \
                     {cumulative_filled} filled"
                ),
            });
        }
        Ok(OrderProgress {
            order_id,
            submitted,
            cumulative_filled: Qty::new(cumulative_filled, 0)?,
            remaining: Qty::new(remaining, 0)?,
            cancelled: Qty::new(cancelled, 0)?,
            unnamed_filled: Qty::new(unnamed_filled, 0)?,
        })
    }

    /// Records a submitted order with nothing filled or cancelled yet.
    pub fn submitted(order_id: OrderId, submitted: Qty) -> Result<OrderProgress, PositionError> {
        if submitted.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "order.submitted",
                "must be positive",
            ));
        }
        OrderProgress::build(order_id, submitted, 0, submitted.raw(), 0, 0)
    }

    /// Broker order id this progress belongs to.
    pub const fn order_id(&self) -> &OrderId {
        &self.order_id
    }

    /// Quantity sent to the broker.
    pub const fn submitted_qty(&self) -> Qty {
        self.submitted
    }

    /// Quantity filled so far.
    pub const fn cumulative_filled(&self) -> Qty {
        self.cumulative_filled
    }

    /// Quantity the broker confirmed cancelled.
    pub const fn cancelled_qty(&self) -> Qty {
        self.cancelled
    }

    /// Quantity still live at the broker for this order.
    pub const fn remaining_qty(&self) -> Qty {
        self.remaining
    }

    /// Of [`OrderProgress::cumulative_filled`], the shares no [`FillId`]
    /// accounts for — the BUY-side mirror of [`ExitOrder::unnamed_filled`].
    ///
    /// Reconciliation states a broker **cumulative**, not a list of fills, so
    /// the shares it adds to a rung's order are economically applied with no
    /// identity behind them. While this is above zero a named BUY fill on the
    /// order cannot be told apart from the name of a share already counted, so
    /// [`crate::reduce_position`] holds it instead of applying it
    /// (`GPT-AUTO-CHECK-8c-0009` P0-2).
    pub const fn unnamed_filled(&self) -> Qty {
        self.unnamed_filled
    }

    /// Replaces the count of filled shares no fill id accounts for.
    ///
    /// Bounded by [`OrderProgress::cumulative_filled`] on the way in, because
    /// the unnamed part of a quantity cannot be larger than the quantity.
    pub fn with_unnamed_filled(&self, unnamed_filled: Qty) -> Result<OrderProgress, PositionError> {
        whole_shares("order.unnamed_filled", unnamed_filled)?;
        OrderProgress::build(
            self.order_id.clone(),
            self.submitted,
            self.cumulative_filled.raw(),
            self.remaining.raw(),
            self.cancelled.raw(),
            unnamed_filled.raw(),
        )
    }

    /// Nothing more can arrive for this order.
    pub const fn is_done(&self) -> bool {
        self.remaining.raw() == 0
    }

    /// Applies a fill, refusing one larger than this order's own remainder.
    ///
    /// This is the order-local ceiling the aggregate reservation cannot
    /// provide: a ten-share order must refuse a second eight-share fill even
    /// when the position's shared reservation still has room.
    pub fn apply_fill(&self, filled: Qty) -> Result<OrderProgress, PositionError> {
        whole_shares("order.fill", filled)?;
        if filled.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "order.fill",
                "must be positive",
            ));
        }
        if filled.raw() > self.remaining.raw() {
            return Err(PositionError::ConservationViolated {
                order: self.order_id.to_string(),
                detail: "fill exceeds this order's remaining quantity".to_string(),
            });
        }
        OrderProgress::build(
            self.order_id.clone(),
            self.submitted,
            self.cumulative_filled.raw() + filled.raw(),
            self.remaining.raw() - filled.raw(),
            self.cancelled.raw(),
            self.unnamed_filled.raw(),
        )
    }

    /// Applies an acknowledged cancellation, which retires **exactly** this
    /// order's remainder.
    ///
    /// [`crate::PositionEvent::CancelAck`] is the broker saying "the rest of
    /// that order is gone" (IMP-40 §13: 100 submitted, 40 filled, cancel
    /// acknowledged, release 60). A figure that is not the remainder is
    /// therefore broker divergence, not a partial cancellation to adopt, and
    /// `stock-execution`'s `apply_cancel_ack` already refuses it
    /// (`ExecutionError::Conservation`). Accepting `0..=remaining` here made the
    /// same broker message mean two different things in the two books
    /// (GPT-AUTO-CHECK-8c-0006 P1-6), so this method carries the one meaning:
    /// `cancelled == remaining` or the state does not move.
    ///
    /// A broker that genuinely cancels part of an order expresses it through
    /// the frozen cancel/replace/reconcile chain — a fresh order for the
    /// surviving quantity, or an attributed
    /// [`crate::PositionEvent::Reconciled`] — never by overloading this
    /// acknowledgement with a second meaning.
    pub fn apply_cancel(&self, cancelled: Qty) -> Result<OrderProgress, PositionError> {
        whole_shares("order.cancelled", cancelled)?;
        non_negative_qty("order.cancelled", cancelled)?;
        if cancelled.raw() != self.remaining.raw() {
            return Err(PositionError::ConservationViolated {
                order: self.order_id.to_string(),
                detail: "an acknowledged cancel must cover exactly the order's remainder"
                    .to_string(),
            });
        }
        OrderProgress::build(
            self.order_id.clone(),
            self.submitted,
            self.cumulative_filled.raw(),
            0,
            self.cancelled.raw() + cancelled.raw(),
            self.unnamed_filled.raw(),
        )
    }

    /// Refuses a reconciled figure that un-fills or un-cancels shares.
    ///
    /// `cumulative_filled` and `cancelled` are cumulative, so neither may
    /// fall: a reconciliation that says this order bought fewer shares than
    /// the book already counted, or that shares the broker declared dead are
    /// working again, contradicts the book rather than correcting it. The
    /// sell-side [`ExitOrder::reconciled`] has refused the same two since it
    /// existed; this is its buy-side form.
    pub fn refuse_regression(
        &self,
        cumulative_filled: Qty,
        cancelled: Qty,
    ) -> Result<(), PositionError> {
        let violated = |detail: String| PositionError::ConservationViolated {
            order: self.order_id.to_string(),
            detail,
        };
        if cumulative_filled.raw() < self.cumulative_filled.raw() {
            return Err(violated(format!(
                "filled is cumulative: {} may not fall below the {} already applied",
                cumulative_filled.raw(),
                self.cumulative_filled.raw()
            )));
        }
        if cancelled.raw() < self.cancelled.raw() {
            return Err(violated(format!(
                "cancelled is cumulative: {} may not fall below the {} already confirmed",
                cancelled.raw(),
                self.cancelled.raw()
            )));
        }
        Ok(())
    }

    /// Replaces the progress with an execution-reconciled allocation.
    ///
    /// Only reconciliation may rewrite an order's history, and it must still
    /// balance: the equation is checked here rather than trusted, and neither
    /// cumulative figure may fall ([`OrderProgress::refuse_regression`]).
    ///
    /// `unnamed_filled` is stated rather than carried over, because the shares
    /// a reconciliation counts without a [`FillId`] are exactly what it is
    /// deciding: the caller has already divided the new cumulative between the
    /// held fills the broker named and the shares nothing names
    /// (`GPT-AUTO-CHECK-8c-0009` P0-1, P0-2), and a figure above the new
    /// cumulative is refused here rather than clamped.
    pub fn reconciled(
        &self,
        cumulative_filled: Qty,
        remaining: Qty,
        cancelled: Qty,
        unnamed_filled: Qty,
    ) -> Result<OrderProgress, PositionError> {
        whole_shares("order.reconciled", unnamed_filled)?;
        non_negative_qty("unnamed_filled", unnamed_filled)?;
        for (field, value) in [
            ("cumulative_filled", cumulative_filled),
            ("remaining", remaining),
            ("cancelled", cancelled),
        ] {
            whole_shares("order.reconciled", value)?;
            non_negative_qty(field, value)?;
        }
        self.refuse_regression(cumulative_filled, cancelled)?;
        OrderProgress::build(
            self.order_id.clone(),
            self.submitted,
            cumulative_filled.raw(),
            remaining.raw(),
            cancelled.raw(),
            unnamed_filled.raw(),
        )
    }

    /// The conservation equation, exposed so a test and an assertion read the
    /// same statement.
    pub fn conservation_holds(&self) -> bool {
        self.cumulative_filled.raw() + self.remaining.raw() + self.cancelled.raw()
            == self.submitted.raw()
            && self.cumulative_filled.raw() >= 0
            && self.cancelled.raw() >= 0
            && self.remaining.raw() >= 0
            && self.unnamed_filled.raw() >= 0
            && self.unnamed_filled.raw() <= self.cumulative_filled.raw()
    }
}

// ── plan ─────────────────────────────────────────────────────────────────────

/// One pre-declared add, with the price and size the plan froze for it, plus
/// the progress of the order that was sent for it.
///
/// Serde goes through `LadderRungWire` in both directions;
/// `LadderRung::from_parts` is the single path that re-pairs a status with an
/// order, so a restored rung cannot claim a cancel is pending with no order to
/// cancel, nor call itself finished while shares are still live.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "LadderRungWire", try_from = "LadderRungWire")]
pub struct LadderRung {
    id: RungId,
    kind: RungKind,
    trigger_price: Price,
    planned_qty: Qty,
    status: RungStatus,
    order: Option<OrderProgress>,
    /// The plan generation the rung belongs to: 0 = frozen when the lot opened, one more at
    /// each [`crate::PositionEvent::LadderRevised`] (a holding scenario revision's new legs,
    /// decision D3 2026-10-14). Ladder geometry is checked within a generation.
    generation: u32,
    /// A person's add (owner-decision 9, lead 6e 10-15): the 1R it raises per share it may still
    /// buy or bought — `limit − stop` at its request ([`PositionState::human_budget_delta`]).
    /// `None` for every system rung.
    human_risk: Option<Price>,
    /// FLOW-1018 §1-5: an absorption add ([`crate::PositionEvent::AbsorbAddRequested`]) — the
    /// filing it answers and the stop's floor it was asked over ([`AbsorbMark`]); `None` for every
    /// other rung.
    absorb: Option<AbsorbMark>,
}

/// What an absorption add's rung keeps of its grant (FLOW-1018 §1-5): the filing it answers and
/// the reclaim's floor the stop stood at or over when it was asked — the safety block's lines.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AbsorbMark {
    /// The reduce filing.
    pub filing: String,
    /// The reclaim's floor.
    pub floor: Price,
}

/// Untrusted shape of [`LadderRung`]; only reachable through `TryFrom`.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct LadderRungWire {
    id: RungId,
    kind: RungKind,
    trigger_price: Price,
    planned_qty: Qty,
    status: RungStatus,
    order: Option<OrderProgress>,
    /// Left out at 0, so every rung stored before revisions existed reads and writes byte
    /// for byte as it did.
    #[serde(default, skip_serializing_if = "is_first_generation")]
    generation: u32,
    /// A person's add's per-share raise of the 1R; left out for every system rung, so every rung
    /// stored before it reads and writes byte for byte as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    human_risk: Option<Price>,
    /// An absorption add's mark; left out for every other rung, so every rung stored before it
    /// reads and writes byte for byte as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    absorb: Option<AbsorbMark>,
}

/// Whether a rung belongs to the plan frozen when its lot opened (generation 0).
#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_first_generation(generation: &u32) -> bool {
    *generation == 0
}

impl From<LadderRung> for LadderRungWire {
    fn from(rung: LadderRung) -> LadderRungWire {
        LadderRungWire {
            id: rung.id,
            kind: rung.kind,
            trigger_price: rung.trigger_price,
            planned_qty: rung.planned_qty,
            status: rung.status,
            order: rung.order,
            generation: rung.generation,
            human_risk: rung.human_risk,
            absorb: rung.absorb,
        }
    }
}

impl TryFrom<LadderRungWire> for LadderRung {
    type Error = PositionError;

    fn try_from(wire: LadderRungWire) -> Result<LadderRung, PositionError> {
        Ok(LadderRung::from_parts(
            wire.id,
            wire.kind,
            wire.trigger_price,
            wire.planned_qty,
            wire.status,
            wire.order,
        )?
        .in_generation(wire.generation)
        .with_human_risk(wire.human_risk)
        .with_absorb(wire.absorb))
    }
}

impl LadderRung {
    /// Rebuilds a rung from a stored status/order pair.
    ///
    /// The declaration half goes through [`LadderRung::new`]; what is added
    /// here is the pairing rule the reducer holds by construction and a wire
    /// document does not:
    ///
    /// * a rung past `PLANNED` names the order that took it — a
    ///   `CANCEL_PENDING` with no order has nothing to cancel, and a `WORKING`
    ///   one has nothing that could fill;
    /// * a `PLANNED` rung has no order, because submitting one is what leaves
    ///   `PLANNED`;
    /// * a terminal rung (`FILLED`, `REAPED`) has no live remainder — a
    ///   remainder means the broker can still fill it, which is the opposite of
    ///   terminal, and [`LadderRung::open_qty`] would report zero for capital
    ///   that is still at risk.
    fn from_parts(
        id: RungId,
        kind: RungKind,
        trigger_price: Price,
        planned_qty: Qty,
        status: RungStatus,
        order: Option<OrderProgress>,
    ) -> Result<LadderRung, PositionError> {
        let declared = LadderRung::new(id, kind, trigger_price, planned_qty)?;
        match (order, status) {
            (None, RungStatus::Planned) => Ok(declared),
            // A discarded rung was written off before any order existed.
            (None, RungStatus::Discarded) => Ok(declared.with_status(RungStatus::Discarded)),
            (Some(_), RungStatus::Discarded) => Err(PositionError::invalid_field(
                "ladder_rung.status",
                "a DISCARDED rung never sent an order",
            )),
            (None, _) => Err(PositionError::invalid_field(
                "ladder_rung.order",
                "a rung past PLANNED names the order that took it",
            )),
            (Some(_), RungStatus::Planned) => Err(PositionError::invalid_field(
                "ladder_rung.status",
                "a PLANNED rung has no order",
            )),
            (Some(progress), _) => {
                if status.is_terminal() && progress.remaining_qty().raw() != 0 {
                    return Err(PositionError::ConservationViolated {
                        order: progress.order_id().to_string(),
                        detail: "a terminal rung has no live remainder".to_string(),
                    });
                }
                Ok(declared.with_order(progress, status))
            }
        }
    }

    /// Declares a rung in [`RungStatus::Planned`].
    pub fn new(
        id: RungId,
        kind: RungKind,
        trigger_price: Price,
        planned_qty: Qty,
    ) -> Result<LadderRung, PositionError> {
        whole_shares("ladder_rung.qty", planned_qty)?;
        if planned_qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "ladder_rung.qty",
                "must be positive",
            ));
        }
        if trigger_price.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "ladder_rung.trigger_price",
                "must be positive",
            ));
        }
        Ok(LadderRung {
            id,
            kind,
            trigger_price,
            planned_qty,
            status: RungStatus::Planned,
            order: None,
            generation: 0,
            human_risk: None,
            absorb: None,
        })
    }

    /// Stable rung id.
    pub const fn id(&self) -> &RungId {
        &self.id
    }

    /// The plan generation the rung belongs to: 0 = frozen when the lot opened, one more at
    /// each [`crate::PositionEvent::LadderRevised`].
    pub const fn generation(&self) -> u32 {
        self.generation
    }

    /// The same rung in plan generation `generation`.
    pub(crate) fn in_generation(self, generation: u32) -> LadderRung {
        LadderRung { generation, ..self }
    }

    /// A person's add's per-share raise of the lot's 1R (owner-decision 9); `None` for a
    /// system rung.
    pub const fn human_risk(&self) -> Option<Price> {
        self.human_risk
    }

    /// The same rung carrying a person's add's per-share raise (`None`: a system rung).
    pub(crate) fn with_human_risk(self, human_risk: Option<Price>) -> LadderRung {
        LadderRung { human_risk, ..self }
    }

    /// An absorption add's mark (FLOW-1018 §1-5); `None` for every other rung.
    pub const fn absorb(&self) -> Option<&AbsorbMark> {
        self.absorb.as_ref()
    }

    /// The same rung carrying an absorption add's mark.
    pub(crate) fn with_absorb(self, absorb: Option<AbsorbMark>) -> LadderRung {
        LadderRung { absorb, ..self }
    }

    /// Ladder or pyramid.
    pub const fn kind(&self) -> RungKind {
        self.kind
    }

    /// Planned price for this leg.
    pub const fn trigger_price(&self) -> Price {
        self.trigger_price
    }

    /// Planned size for this leg — the ceiling a submitted order may not pass.
    pub const fn planned_qty(&self) -> Qty {
        self.planned_qty
    }

    /// Current rung status.
    pub const fn status(&self) -> RungStatus {
        self.status
    }

    /// Progress of the order sent for this rung, once one has been.
    pub const fn order(&self) -> Option<&OrderProgress> {
        self.order.as_ref()
    }

    /// Quantity still live at the broker for this rung.
    pub fn open_qty(&self) -> i64 {
        match (&self.order, self.status.is_open()) {
            (Some(order), true) => order.remaining_qty().raw(),
            _ => 0,
        }
    }

    /// Shares this rung's order has bought so far; 0 before an order exists.
    pub fn filled_qty(&self) -> i64 {
        self.order
            .as_ref()
            .map_or(0, |order| order.cumulative_filled().raw())
    }

    /// Whether the rung is, or was, an add: it may still buy (not terminal) or
    /// it bought something. A rung that ended with nothing bought is not.
    pub fn counts_as_add(&self) -> bool {
        !self.status.is_terminal() || self.filled_qty() > 0
    }

    pub(crate) fn with_status(&self, status: RungStatus) -> LadderRung {
        LadderRung {
            status,
            ..self.clone()
        }
    }

    pub(crate) fn with_order(&self, order: OrderProgress, status: RungStatus) -> LadderRung {
        LadderRung {
            order: Some(order),
            status,
            ..self.clone()
        }
    }
}

/// One broker order this position sent to *reduce* itself — a take-profit, a
/// planned trim, a protective exit or a discretionary one.
///
/// It is the SELL-side counterpart of a rung's [`OrderProgress`], and it
/// exists for the same reason: `STRATEGY.md` §14 attributes a fill by broker
/// order id, never by balance difference. Before this registry a SELL fill
/// reached the book carrying no order at all, so a new `fill_id` with a
/// plausible quantity and price was enough to reduce the position — the
/// execution side knew which broker order sold the shares and the position
/// side had thrown that identity away (`GPT-AUTO-CHECK-0010` P0, IN-0024).
///
/// A registered order is a ceiling as well as a name: `filled + cancelled` may
/// never pass `qty`, so a broker that reports more sold than was ever asked for
/// is a reconciliation question rather than a smaller position.
///
/// # Outstanding, not submitted
///
/// What the registry promises the position is
/// [`ExitOrder::outstanding_raw`] — `qty − filled − cancelled` — and not `qty`.
/// A cancelled order that kept promising its whole size would block every
/// later exit for the rest of the lot's life: `Σ outstanding ≤ position qty`
/// would still be counting shares no broker is working
/// (`GPT-AUTO-CHECK-0010` 잔여, `plan/S8.md` D ④-c). The row itself is kept
/// rather than removed when the order resolves, so the identity a fill is
/// judged against survives the cancel and the order id cannot be re-registered
/// under different terms.
///
/// # Named and unnamed fills
///
/// `filled` has two parts. Fills that arrived as
/// [`crate::PositionEvent::Fill`] carry a [`FillId`] and are in the lot's
/// [`crate::PositionState::fills`] ledger; shares that arrived as a broker
/// **cumulative** through reconciliation carry no identity at all, and
/// [`ExitOrder::unnamed_filled`] counts them. The two always add up —
/// `Σ named + unnamed == filled`, enforced in
/// [`crate::safety::check_state_wellformed`] — which is what lets a late fill
/// naming shares reconciliation already counted be recognised as the name of
/// a sale rather than a second one (`GPT-AUTO-CHECK-8c-0008` P0-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "ExitOrderWire", try_from = "ExitOrderWire")]
pub struct ExitOrder {
    qty: Qty,
    filled: Qty,
    cancelled: Qty,
    /// Of `filled`, the shares reconciliation counted **without** a
    /// [`FillId`]: economically applied, but with no fill identity behind
    /// them. See the type documentation.
    unnamed_filled: Qty,
    purpose: Purpose,
}

/// Untrusted shape of [`ExitOrder`]; only reachable through `TryFrom`.
///
/// `cancelled` has no `serde` default on purpose: a document written before
/// the field existed and one whose cancellation was deleted would otherwise
/// be the same document, and the difference is an order that promises shares
/// nobody is working (`GPT-AUTO-CHECK-8c-0005` P0-3 applied to this registry).
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ExitOrderWire {
    qty: Qty,
    filled: Qty,
    cancelled: Qty,
    unnamed_filled: Qty,
    purpose: Purpose,
}

impl From<ExitOrder> for ExitOrderWire {
    fn from(order: ExitOrder) -> ExitOrderWire {
        ExitOrderWire {
            qty: order.qty,
            filled: order.filled,
            cancelled: order.cancelled,
            unnamed_filled: order.unnamed_filled,
            purpose: order.purpose,
        }
    }
}

impl TryFrom<ExitOrderWire> for ExitOrder {
    type Error = PositionError;

    fn try_from(wire: ExitOrderWire) -> Result<ExitOrder, PositionError> {
        let order = ExitOrder::submitted(wire.qty, wire.purpose)?;
        let order = order.with_cancelled(wire.cancelled)?;
        let order = order.with_fill(wire.filled)?;
        order.with_unnamed_filled(wire.unnamed_filled)
    }
}

impl ExitOrder {
    /// Registers a submitted reduce order, nothing filled yet.
    ///
    /// An `ADD` is refused: this registry is what a SELL fill is attributed
    /// against, and a buy has a rung ([`LadderRung`]) instead.
    pub fn submitted(qty: Qty, purpose: Purpose) -> Result<ExitOrder, PositionError> {
        whole_shares("exit_order.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "exit_order.qty",
                "must be positive",
            ));
        }
        if purpose == Purpose::Add {
            return Err(PositionError::invalid_field(
                "exit_order.purpose",
                "an exit order reduces the position; an ADD belongs to a rung",
            ));
        }
        Ok(ExitOrder {
            qty,
            filled: Qty::new(0, 0)?,
            cancelled: Qty::new(0, 0)?,
            unnamed_filled: Qty::new(0, 0)?,
            purpose,
        })
    }

    /// Shares this order was sent for.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Shares it has filled so far.
    pub const fn filled(&self) -> Qty {
        self.filled
    }

    /// Shares the broker confirmed will never fill on it.
    pub const fn cancelled(&self) -> Qty {
        self.cancelled
    }

    /// Of [`ExitOrder::filled`], the shares no [`FillId`] accounts for.
    ///
    /// Reconciliation states a broker **cumulative**, not a list of fills, so
    /// the shares it adds are economically applied with no identity behind
    /// them. The count is kept because the fills that explain them can still
    /// arrive: a later named SELL on this order is not a second sale, it is
    /// the name of a sale already counted, and without this witness the
    /// reducer had no way to tell the two apart — it applied the quantity a
    /// second time (`GPT-AUTO-CHECK-8c-0008` P0-1). It is the SELL-side form
    /// of `stock_execution`'s `unattributed_filled`.
    pub const fn unnamed_filled(&self) -> Qty {
        self.unnamed_filled
    }

    /// What the order is for.
    pub const fn purpose(&self) -> Purpose {
        self.purpose
    }

    /// Shares still working at the broker — what the order still promises the
    /// position, which is neither its size nor its unfilled part once a cancel
    /// has been confirmed.
    pub fn outstanding_raw(&self) -> i64 {
        self.qty.raw() - self.filled.raw() - self.cancelled.raw()
    }

    /// Whether the broker is working nothing further on this order, whether it
    /// ended by filling, by cancellation or by both.
    pub fn is_done(&self) -> bool {
        self.outstanding_raw() == 0
    }

    /// Replaces the cumulative filled quantity, refusing a total the order was
    /// never sent for — the SELL-side form of the rung conservation equation.
    fn with_fill(&self, filled: Qty) -> Result<ExitOrder, PositionError> {
        whole_shares("exit_order.filled", filled)?;
        if filled.raw() < 0 {
            return Err(PositionError::invalid_field(
                "exit_order.filled",
                "must not be negative",
            ));
        }
        let accounted = filled
            .raw()
            .checked_add(self.cancelled.raw())
            .ok_or(PositionError::Overflow("exit_order.filled"))?;
        if accounted > self.qty.raw() {
            return Err(PositionError::ConservationViolated {
                order: "exit_order".to_string(),
                detail: format!(
                    "filled {} and cancelled {} exceed the {} shares the order was sent for",
                    filled.raw(),
                    self.cancelled.raw(),
                    self.qty.raw()
                ),
            });
        }
        if self.unnamed_filled.raw() > filled.raw() {
            return Err(PositionError::ConservationViolated {
                order: "exit_order".to_string(),
                detail: format!(
                    "{} shares are counted without a fill id, which is more than the {} filled",
                    self.unnamed_filled.raw(),
                    filled.raw()
                ),
            });
        }
        Ok(ExitOrder { filled, ..*self })
    }

    /// Replaces the count of filled shares no fill id accounts for.
    ///
    /// Bounded by [`ExitOrder::filled`] on the way in, because the unnamed
    /// part of a quantity cannot be larger than the quantity.
    pub fn with_unnamed_filled(&self, unnamed_filled: Qty) -> Result<ExitOrder, PositionError> {
        whole_shares("exit_order.unnamed_filled", unnamed_filled)?;
        if unnamed_filled.raw() < 0 {
            return Err(PositionError::invalid_field(
                "exit_order.unnamed_filled",
                "must not be negative",
            ));
        }
        if unnamed_filled.raw() > self.filled.raw() {
            return Err(PositionError::ConservationViolated {
                order: "exit_order".to_string(),
                detail: format!(
                    "{} shares counted without a fill id exceed the {} filled",
                    unnamed_filled.raw(),
                    self.filled.raw()
                ),
            });
        }
        Ok(ExitOrder {
            unnamed_filled,
            ..*self
        })
    }

    /// Replaces the cumulative cancelled quantity.
    ///
    /// Cumulative rather than incremental, for the reason
    /// `stock_execution`'s own `observed_cancelled` is: a broker answer
    /// restated is then the no-op it should be instead of a second
    /// cancellation of the same shares. It is therefore monotone — a figure
    /// below the one already held would put shares the broker declared dead
    /// back to work — and it shares the order's one conservation equation with
    /// the fills.
    pub fn with_cancelled(&self, cancelled: Qty) -> Result<ExitOrder, PositionError> {
        whole_shares("exit_order.cancelled", cancelled)?;
        if cancelled.raw() < 0 {
            return Err(PositionError::invalid_field(
                "exit_order.cancelled",
                "must not be negative",
            ));
        }
        if cancelled.raw() < self.cancelled.raw() {
            return Err(PositionError::invalid_field(
                "exit_order.cancelled",
                "is cumulative and may not decrease",
            ));
        }
        let accounted = cancelled
            .raw()
            .checked_add(self.filled.raw())
            .ok_or(PositionError::Overflow("exit_order.cancelled"))?;
        if accounted > self.qty.raw() {
            return Err(PositionError::ConservationViolated {
                order: "exit_order".to_string(),
                detail: format!(
                    "filled {} and cancelled {} exceed the {} shares the order was sent for",
                    self.filled.raw(),
                    cancelled.raw(),
                    self.qty.raw()
                ),
            });
        }
        Ok(ExitOrder { cancelled, ..*self })
    }

    /// Adds one fill to the cumulative, refusing an overfill.
    pub fn apply_fill(&self, qty: Qty) -> Result<ExitOrder, PositionError> {
        whole_shares("exit_order.fill", qty)?;
        if qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "exit_order.fill",
                "must be positive",
            ));
        }
        let total = self
            .filled
            .raw()
            .checked_add(qty.raw())
            .ok_or(PositionError::Overflow("exit_order.filled"))?;
        self.with_fill(Qty::new(total, 0)?)
    }

    /// Replaces the order's split with the one execution reconciled.
    ///
    /// The SELL-side form of [`OrderProgress::reconciled`], and the only way a
    /// registered reduce order leaves
    /// [`crate::PositionPhase::UnknownRecovery`]: a lost acknowledgement on an
    /// exit order is answered by broker truth naming that order, never by an
    /// event the position originates for itself (`STRATEGY.md` §14, IN-0024,
    /// `GPT-AUTO-CHECK-0012` P0).
    ///
    /// Three rules, all checked here rather than trusted:
    ///
    /// * The equation `filled + remaining + cancelled == qty` — the same one
    ///   an [`OrderProgress`] enforces in its own construction on the buy
    ///   side.
    /// * `filled` and `cancelled` are cumulative, so neither may fall. A
    ///   reconciliation that un-sells or un-cancels shares is a contradiction,
    ///   not a correction.
    /// * No component is negative.
    ///
    /// Every refusal is [`PositionError::ConservationViolated`] naming
    /// `exit_order`; the reducer relabels it with the broker order id.
    pub fn reconciled(
        &self,
        cumulative_filled: Qty,
        remaining: Qty,
        cancelled: Qty,
    ) -> Result<ExitOrder, PositionError> {
        let violated = |detail: String| PositionError::ConservationViolated {
            order: "exit_order".to_string(),
            detail,
        };
        for (field, value) in [
            ("cumulative_filled", cumulative_filled),
            ("remaining", remaining),
            ("cancelled", cancelled),
        ] {
            whole_shares("exit_order.reconciled", value)?;
            if value.raw() < 0 {
                return Err(violated(format!("{field} must not be negative")));
            }
        }
        if cumulative_filled.raw() < self.filled.raw() {
            return Err(violated(format!(
                "filled is cumulative: {} may not fall below the {} already applied",
                cumulative_filled.raw(),
                self.filled.raw()
            )));
        }
        if cancelled.raw() < self.cancelled.raw() {
            return Err(violated(format!(
                "cancelled is cumulative: {} may not fall below the {} already confirmed",
                cancelled.raw(),
                self.cancelled.raw()
            )));
        }
        let accounted = cumulative_filled
            .raw()
            .checked_add(remaining.raw())
            .and_then(|sum| sum.checked_add(cancelled.raw()))
            .ok_or(PositionError::Overflow("exit_order.reconciled"))?;
        if accounted != self.qty.raw() {
            return Err(violated(format!(
                "filled {} + remaining {} + cancelled {} must equal the {} shares the order was sent for",
                cumulative_filled.raw(),
                remaining.raw(),
                cancelled.raw(),
                self.qty.raw()
            )));
        }
        Ok(ExitOrder {
            filled: cumulative_filled,
            cancelled,
            ..*self
        })
    }
}

/// The one opening order of a lot opened when its entry was sent
/// ([`PositionState::open_entry`]) — `STRATEGY.md` §14's "order_id·누적
/// 체결량·잔여 예약" for the order that creates the lot.
///
/// # Why a lot exists before its first share
///
/// A fill is attributed by broker order id and nothing else (§14). A lot
/// opened at its entry's first fill holds shares and no record of the order
/// that bought them, so the rest of that same order has nothing to be
/// attributed to and is refused as [`PositionError::UnattributedFill`]. The lot
/// is therefore opened when the entry is sent — capital reserved, nothing held
/// — and every fill of that order, partial or final, is attributed here.
///
/// # Why not a rung
///
/// A [`PlannedLadder`] is the frozen **add** plan: ladder legs descend in price
/// with non-increasing size under one plan stop inside one 1R (`STRATEGY.md`
/// §5-2), and each add is sized against the risk already committed. The entry
/// is not an add — it is what the adds are added to — and entry legs need not
/// descend: a breakout's main entry is taken at the trigger, above a starter
/// already bought. Writing the entry as a ladder leg would have to loosen the
/// descending-price rule for every real ladder, so it lives beside the plan
/// instead, and the plan's geometry gate is untouched.
///
/// # Lifecycle
///
/// The statuses a submitted rung has, without [`RungStatus::Planned`]: an entry
/// is registered when it is sent. [`RungStatus::Working`] and
/// [`RungStatus::CancelPending`] still have shares live at the broker;
/// [`RungStatus::Filled`] and [`RungStatus::Reaped`] have none. The
/// [`OrderProgress`] it carries is a rung's, so the conservation equation, the
/// exact-remainder cancel and the BUY-side unnamed-fill witness are one
/// definition for both.
///
/// Serde goes through `EntryOrderWire`; its `TryFrom` calls the same
/// construction path the reducer uses, so a restored entry cannot be
/// `PLANNED`, live with nothing working, or finished with shares still live.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "EntryOrderWire", try_from = "EntryOrderWire")]
pub struct EntryOrder {
    limit_price: Price,
    status: RungStatus,
    order: OrderProgress,
}

/// Untrusted shape of [`EntryOrder`]; only reachable through `TryFrom`.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryOrderWire {
    limit_price: Price,
    status: RungStatus,
    order: OrderProgress,
}

impl From<EntryOrder> for EntryOrderWire {
    fn from(entry: EntryOrder) -> EntryOrderWire {
        EntryOrderWire {
            limit_price: entry.limit_price,
            status: entry.status,
            order: entry.order,
        }
    }
}

impl TryFrom<EntryOrderWire> for EntryOrder {
    type Error = PositionError;

    fn try_from(wire: EntryOrderWire) -> Result<EntryOrder, PositionError> {
        EntryOrder::from_parts(wire.limit_price, wire.status, wire.order)
    }
}

impl EntryOrder {
    /// The one construction path: pairs a status with the order it describes.
    ///
    /// * The limit is positive: it is the worst price the entry can fill at,
    ///   and the lot's 1R geometry is sized against it.
    /// * An entry is never `PLANNED`; it is registered when it is sent.
    /// * A live status has shares still working and a finished one has none —
    ///   [`EntryOrder::open_qty`] would otherwise report zero for capital still
    ///   at risk, or a live order with nothing to fill.
    fn from_parts(
        limit_price: Price,
        status: RungStatus,
        order: OrderProgress,
    ) -> Result<EntryOrder, PositionError> {
        if limit_price.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "entry.limit_price",
                "must be positive",
            ));
        }
        if status == RungStatus::Planned {
            return Err(PositionError::invalid_field(
                "entry.status",
                "an entry order is registered when it is sent, so it is never PLANNED",
            ));
        }
        let live = order.remaining_qty().raw() > 0;
        if status.is_open() != live {
            return Err(PositionError::ConservationViolated {
                order: order.order_id().to_string(),
                detail: if live {
                    "a finished entry order has no live remainder".to_string()
                } else {
                    "a live entry order has shares still working".to_string()
                },
            });
        }
        Ok(EntryOrder {
            limit_price,
            status,
            order,
        })
    }

    /// An entry order just sent: `WORKING`, nothing filled or cancelled.
    pub fn submitted(
        order_id: OrderId,
        qty: Qty,
        limit_price: Price,
    ) -> Result<EntryOrder, PositionError> {
        EntryOrder::from_parts(
            limit_price,
            RungStatus::Working,
            OrderProgress::submitted(order_id, qty)?,
        )
    }

    /// Broker order id every fill of the entry names.
    pub const fn order_id(&self) -> &OrderId {
        self.order.order_id()
    }

    /// The entry's limit — the worst price it can fill at.
    pub const fn limit_price(&self) -> Price {
        self.limit_price
    }

    /// Where the order is in its life.
    pub const fn status(&self) -> RungStatus {
        self.status
    }

    /// What the order has done: sent, filled, cancelled, still working.
    pub const fn order(&self) -> &OrderProgress {
        &self.order
    }

    /// Shares still live at the broker.
    pub fn open_qty(&self) -> i64 {
        if self.status.is_open() {
            self.order.remaining_qty().raw()
        } else {
            0
        }
    }

    pub(crate) fn with_order(&self, order: OrderProgress, status: RungStatus) -> EntryOrder {
        EntryOrder {
            order,
            status,
            ..self.clone()
        }
    }

    pub(crate) fn with_status(&self, status: RungStatus) -> EntryOrder {
        EntryOrder {
            status,
            ..self.clone()
        }
    }
}

/// The frozen add plan for one position.
///
/// Geometry is validated once, here, so the reducer never has to re-derive
/// whether a leg is "planned": if it is in this list it was planned, and if it
/// is not, the add is [`crate::Invariant::PlannedLadderOnly`].
///
/// * Ladder legs: strictly descending price, non-increasing size
///   (`STRATEGY.md` §5-2 "가격 DESCEND ∧ 수량 NON-INCREASING").
/// * Pyramid legs of the system's own (a person's add, carrying
///   [`LadderRung::human_risk`], is held to its own 1R budget and the stop instead,
///   lead 6e 10-15): strictly ascending price, each at most half the previous
///   one, at most [`MAX_PYRAMID_ADDS`] of them (`STRATEGY.md` §7 "최대 3회 ·
///   직전 leg × 0.5").
///
/// Serde goes through `PlannedLadderWire` in both directions, and the
/// `TryFrom` calls [`PlannedLadder::with_quantities`] — the same geometry
/// gate a plan passes when it is frozen. A restored plan therefore cannot
/// carry two rungs with the same id, an ascending ladder, a fourth pyramid leg
/// or — unless it was frozen [`LadderQuantities::DeclaredRising`] — ladder
/// quantities that rise.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "PlannedLadderWire", try_from = "PlannedLadderWire")]
pub struct PlannedLadder {
    rungs: Vec<LadderRung>,
    quantities: LadderQuantities,
}

/// How a plan's ladder legs may size against each other.
///
/// `STRATEGY.md` §4-1/§5-2 hold the ladder to non-increasing quantities (a
/// deeper leg never buys more). A ladder profile (`STRATEGY.md` §4-1 사다리
/// 프로필, `plan/impl/STR-31-setups.md` v1.15 — 정민님 2026-10-12, C3 money
/// 1:2:2 then; the planner sizes 2:1:1 since 10-22, 정민님 2026-10-25) may buy more on
/// the way down by design, every price, quantity and the
/// planned loss fixed before the first fill; its plan is frozen
/// `DeclaredRising`, which skips the quantity-order check **only** — prices
/// still strictly descend and the committed risk stays within the frozen
/// `initial_risk_1r` (`safety`'s invariant 3).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum LadderQuantities {
    /// Each ladder leg buys at most the leg above it.
    #[default]
    #[serde(rename = "NON_INCREASING")]
    NonIncreasing,
    /// The plan declares its quantities (a ladder profile): they may rise
    /// downwards.
    #[serde(rename = "DECLARED_RISING")]
    DeclaredRising,
}

impl LadderQuantities {
    /// The default is left out of a document, so every plan frozen before the
    /// mark existed reads and writes byte for byte as it did.
    #[allow(clippy::trivially_copy_pass_by_ref)]
    fn is_default(&self) -> bool {
        *self == LadderQuantities::NonIncreasing
    }
}

/// Untrusted shape of [`PlannedLadder`]; only reachable through `TryFrom`.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PlannedLadderWire {
    rungs: Vec<LadderRung>,
    #[serde(default, skip_serializing_if = "LadderQuantities::is_default")]
    quantities: LadderQuantities,
}

impl From<PlannedLadder> for PlannedLadderWire {
    fn from(ladder: PlannedLadder) -> PlannedLadderWire {
        PlannedLadderWire {
            rungs: ladder.rungs,
            quantities: ladder.quantities,
        }
    }
}

impl TryFrom<PlannedLadderWire> for PlannedLadder {
    type Error = PositionError;

    fn try_from(wire: PlannedLadderWire) -> Result<PlannedLadder, PositionError> {
        PlannedLadder::with_quantities(wire.rungs, wire.quantities)
    }
}

impl PlannedLadder {
    /// An empty plan: no add is possible at all.
    pub fn empty() -> PlannedLadder {
        PlannedLadder {
            rungs: Vec::new(),
            quantities: LadderQuantities::NonIncreasing,
        }
    }

    /// Validates and freezes a plan whose ladder quantities do not rise.
    pub fn new(rungs: Vec<LadderRung>) -> Result<PlannedLadder, PositionError> {
        PlannedLadder::with_quantities(rungs, LadderQuantities::NonIncreasing)
    }

    /// Validates and freezes a plan under `quantities` ([`LadderQuantities`]).
    pub fn with_quantities(
        rungs: Vec<LadderRung>,
        quantities: LadderQuantities,
    ) -> Result<PlannedLadder, PositionError> {
        let mut seen: Vec<&str> = Vec::with_capacity(rungs.len());
        for rung in &rungs {
            if seen.contains(&rung.id.as_str()) {
                return Err(PositionError::invalid_field(
                    "planned_ladder.rungs",
                    "duplicate rung id",
                ));
            }
            seen.push(rung.id.as_str());
        }
        if let Some(first) = rungs.first() {
            let scale = first.trigger_price.scale();
            if rungs.iter().any(|r| r.trigger_price.scale() != scale) {
                return Err(PositionError::ScaleMismatch("planned_ladder.trigger_price"));
            }
        }

        // Only ladder legs are laid by a holding revision (D3): a main entry and a pyramid
        // leg belong to the plan as it opened.
        if rungs
            .iter()
            .any(|r| r.kind != RungKind::Ladder && r.generation != 0)
        {
            return Err(PositionError::invalid_field(
                "planned_ladder.generation",
                "only ladder legs are laid by a revision",
            ));
        }
        let ladder: Vec<&LadderRung> = rungs
            .iter()
            .filter(|r| r.kind == RungKind::Ladder)
            .collect();
        // The ladder comes in plan generations that never go back, and the geometry holds
        // within one: a revision lays its legs under its own new line, which may sit above
        // the earlier generation's written-off or filled legs.
        for pair in ladder.windows(2) {
            if pair[1].generation < pair[0].generation {
                return Err(PositionError::invalid_field(
                    "planned_ladder.ladder",
                    "ladder generations never go back",
                ));
            }
            if pair[1].generation != pair[0].generation {
                continue;
            }
            if pair[1].trigger_price.raw() >= pair[0].trigger_price.raw() {
                return Err(PositionError::invalid_field(
                    "planned_ladder.ladder",
                    "ladder prices must strictly descend",
                ));
            }
            if quantities == LadderQuantities::NonIncreasing
                && pair[1].planned_qty.raw() > pair[0].planned_qty.raw()
            {
                return Err(PositionError::invalid_field(
                    "planned_ladder.ladder",
                    "ladder quantities must be non-increasing",
                ));
            }
        }

        // At most one main entry, and it sits above every ladder leg: the
        // breakout is bought above the pullback legs, never among them.
        let main: Vec<&LadderRung> = rungs.iter().filter(|r| r.kind == RungKind::Main).collect();
        if main.len() > 1 {
            return Err(PositionError::invalid_field(
                "planned_ladder.main",
                "at most one main entry",
            ));
        }
        if let Some(main) = main.first()
            && ladder
                .iter()
                .filter(|leg| leg.generation == 0)
                .any(|leg| leg.trigger_price.raw() >= main.trigger_price.raw())
        {
            return Err(PositionError::invalid_field(
                "planned_ladder.main",
                "the main entry is priced above every ladder leg",
            ));
        }

        // A pyramid leg counts once it is live or has bought. One that ended
        // with nothing bought — reaped unfilled, or written off — was never an
        // add (`STRATEGY.md` §7-1 counts adds, and the Python counted a grown
        // position), so it neither uses one of the three nor is the "previous
        // leg" the next one halves. A person's add (`human_risk`) is none of the
        // system's: its price and size are the person's, within the 1R they raised
        // and above the stop (lead 6e 10-15).
        // An absorption add (`absorb`) is none of the pyramid's chain either: it buys back a trim
        // under the average (FLOW-1018 §1-5), by its own block.
        let pyramid: Vec<&LadderRung> = rungs
            .iter()
            .filter(|r| {
                r.kind == RungKind::Pyramid
                    && r.counts_as_add()
                    && r.human_risk.is_none()
                    && r.absorb.is_none()
            })
            .collect();
        if pyramid.len() > MAX_PYRAMID_ADDS {
            return Err(PositionError::invalid_field(
                "planned_ladder.pyramid",
                "at most three pyramid legs",
            ));
        }
        for pair in pyramid.windows(2) {
            if pair[1].trigger_price.raw() <= pair[0].trigger_price.raw() {
                return Err(PositionError::invalid_field(
                    "planned_ladder.pyramid",
                    "pyramid prices must strictly ascend",
                ));
            }
            let doubled = pair[1]
                .planned_qty
                .raw()
                .checked_mul(2)
                .ok_or(PositionError::Overflow("planned_ladder.pyramid"))?;
            if doubled > pair[0].planned_qty.raw() {
                return Err(PositionError::invalid_field(
                    "planned_ladder.pyramid",
                    "each pyramid leg is at most half the previous one",
                ));
            }
        }

        Ok(PlannedLadder { rungs, quantities })
    }

    /// How the plan's ladder legs may size against each other.
    pub const fn quantities(&self) -> LadderQuantities {
        self.quantities
    }

    /// The latest plan generation of the ladder (0 with no leg laid by a revision).
    pub fn generation(&self) -> u32 {
        self.rungs
            .iter()
            .filter(|r| r.kind == RungKind::Ladder)
            .map(|r| r.generation)
            .max()
            .unwrap_or(0)
    }

    /// The plan a holding scenario revision lays ([`crate::PositionEvent::LadderRevised`],
    /// D3): every ladder leg still `PLANNED` written off (`DISCARDED`), then `legs` — each a
    /// `PLANNED` ladder leg — appended as the next generation, through the same geometry
    /// gate as [`PlannedLadder::new`].
    pub(crate) fn revised(&self, legs: Vec<LadderRung>) -> Result<PlannedLadder, PositionError> {
        let generation = self
            .generation()
            .checked_add(1)
            .ok_or(PositionError::Overflow("planned_ladder.generation"))?;
        let mut rungs: Vec<LadderRung> = self
            .rungs
            .iter()
            .map(|rung| {
                if rung.kind == RungKind::Ladder && rung.status == RungStatus::Planned {
                    rung.with_status(RungStatus::Discarded)
                } else {
                    rung.clone()
                }
            })
            .collect();
        for leg in legs {
            if leg.kind != RungKind::Ladder
                || leg.status != RungStatus::Planned
                || leg.order.is_some()
            {
                return Err(PositionError::invalid_field(
                    "planned_ladder.revised",
                    "a revision lays planned ladder legs only",
                ));
            }
            rungs.push(leg.in_generation(generation));
        }
        PlannedLadder::with_quantities(rungs, self.quantities)
    }

    /// The plan a person's `ADD` in legs lays ([`crate::PositionEvent::HumanLegsPlanned`],
    /// owner ticket design 2026-10-19): `legs` — each a `PLANNED` ladder leg — appended as the
    /// next generation, the plan's quantities the person's from then on
    /// ([`LadderQuantities::DeclaredRising`]: prices still strictly descend within the
    /// generation), through the same geometry gate as [`PlannedLadder::new`]. Nothing is written
    /// off: the reducer refuses it while the plan's own legs are planned or live.
    pub(crate) fn with_person_legs(
        &self,
        legs: Vec<LadderRung>,
    ) -> Result<PlannedLadder, PositionError> {
        let generation = self
            .generation()
            .checked_add(1)
            .ok_or(PositionError::Overflow("planned_ladder.generation"))?;
        let mut rungs = self.rungs.clone();
        for leg in legs {
            if leg.kind != RungKind::Ladder
                || leg.status != RungStatus::Planned
                || leg.order.is_some()
            {
                return Err(PositionError::invalid_field(
                    "planned_ladder.person_legs",
                    "a person's legs are planned ladder legs",
                ));
            }
            rungs.push(leg.in_generation(generation));
        }
        PlannedLadder::with_quantities(rungs, LadderQuantities::DeclaredRising)
    }

    /// Every rung, in declaration order.
    pub fn rungs(&self) -> &[LadderRung] {
        &self.rungs
    }

    /// The rung at `index`, if the plan has one.
    pub fn rung(&self, index: usize) -> Option<&LadderRung> {
        self.rungs.get(index)
    }

    /// Looks a rung up by id.
    pub fn by_id(&self, id: &RungId) -> Option<(usize, &LadderRung)> {
        self.rungs.iter().enumerate().find(|(_, r)| r.id == *id)
    }

    /// Looks a rung up by the broker order id sent for it — the only legal
    /// fill-attribution key (`STRATEGY.md` §14).
    pub fn by_order(&self, order_id: &OrderId) -> Option<(usize, &LadderRung)> {
        self.rungs
            .iter()
            .enumerate()
            .find(|(_, r)| r.order.as_ref().is_some_and(|o| o.order_id == *order_id))
    }

    /// True when every earlier rung **of the same kind** has already been
    /// taken or written off, so `index` is the next one in plan order.
    ///
    /// Without this a runtime could skip straight to the deepest ladder leg and
    /// commit the whole plan's risk at once.
    pub fn is_next_of_kind(&self, index: usize) -> bool {
        let Some(target) = self.rungs.get(index) else {
            return false;
        };
        self.rungs
            .iter()
            .take(index)
            .filter(|r| r.kind == target.kind)
            .all(|r| r.status != RungStatus::Planned)
    }

    pub(crate) fn replace(
        &self,
        index: usize,
        rung: LadderRung,
    ) -> Result<PlannedLadder, PositionError> {
        let mut rungs = self.rungs.clone();
        let slot = rungs.get_mut(index).ok_or_else(|| {
            PositionError::UnplannedAdd(format!("rung index {index} is not in the plan"))
        })?;
        *slot = rung;
        Ok(PlannedLadder {
            rungs,
            quantities: self.quantities,
        })
    }

    /// The plan with one more rung at its end, through the same geometry gate
    /// as [`PlannedLadder::new`] — the one way a pyramid leg, which no plan can
    /// price in advance (it is bought at a new high), joins the lot's books.
    pub(crate) fn appended(&self, rung: LadderRung) -> Result<PlannedLadder, PositionError> {
        let mut rungs = self.rungs.clone();
        rungs.push(rung);
        PlannedLadder::with_quantities(rungs, self.quantities)
    }

    /// Rungs with a live broker order — what a kill has to ask to cancel.
    pub fn open(&self) -> impl Iterator<Item = (usize, &LadderRung)> {
        self.rungs
            .iter()
            .enumerate()
            .filter(|(_, r)| r.status == RungStatus::Working)
    }
}

/// The lot's pyramid bookkeeping ([`PositionState::pyramid_book`]), read off
/// its orders — nothing here is stored beside them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PyramidBook {
    /// Shares bought before any add: the entry order's and every planned
    /// main/ladder rung's fills — the first add's "previous leg".
    pub base_qty: i64,
    /// Adds of the system's own that are live or bought something (`STRATEGY.md` §7-1
    /// "최대 3회"); a person's add is out of the cap, as out of the x0.5 (lead 6e 10-15).
    pub adds_taken: u32,
    /// Shares the latest add of the system's own that bought anything bought — the next
    /// add's "previous leg" (§7-1 x0.5). A person's add (a rung carrying
    /// [`LadderRung::human_risk`]) sizes nothing of the system's (lead 6e 10-15): their own
    /// price and size, within the 1R they raised.
    pub last_add_qty: Option<i64>,
    /// An add is still live (planned, working or cancel-pending): the
    /// idempotent marker — no second add while one is out.
    pub add_live: bool,
    /// The entry or a planned main/ladder rung is not finished (planned,
    /// working or cancel-pending): §7-1 withdraws the plan's unfilled rungs
    /// before an add, so the 1R is not committed twice.
    pub plan_live: bool,
}

// ── corporate actions on a held lot (plan/LIVE.md LIVE-12) ───────────────────

/// Largest term a [`QtyFactor`] keeps: real share actions are small integer pairs
/// (2:1, 1:10, 11:10, 1:32 000 at the extreme); anything past this is refused, never
/// rounded.
pub const QTY_FACTOR_TERM_LIMIT: i64 = 1_000_000_000;

fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.abs()
}

/// The share factor of a capital action on a held lot: `num / den` new shares per old
/// share — a 2:1 split is `2/1`, a 1:10 consolidation `1/10`, a 10 % bonus issue
/// `11/10`. Prices move by its reciprocal (`price × den / num`): the actions this
/// covers (split, reverse split, bonus issue, a capital reduction by consolidation)
/// re-base price and quantity by one factor and leave the money the lot cost alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "QtyFactorWire", into = "QtyFactorWire")]
pub struct QtyFactor {
    num: i64,
    den: i64,
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct QtyFactorWire {
    num: i64,
    den: i64,
}

impl From<QtyFactor> for QtyFactorWire {
    fn from(factor: QtyFactor) -> QtyFactorWire {
        QtyFactorWire {
            num: factor.num,
            den: factor.den,
        }
    }
}

impl TryFrom<QtyFactorWire> for QtyFactor {
    type Error = PositionError;

    fn try_from(wire: QtyFactorWire) -> Result<QtyFactor, PositionError> {
        QtyFactor::new(wire.num, wire.den)
    }
}

impl QtyFactor {
    /// One.
    pub const ONE: QtyFactor = QtyFactor { num: 1, den: 1 };

    /// `num / den`, both positive and at most [`QTY_FACTOR_TERM_LIMIT`], reduced.
    pub fn new(num: i64, den: i64) -> Result<QtyFactor, PositionError> {
        if num <= 0 || den <= 0 || num > QTY_FACTOR_TERM_LIMIT || den > QTY_FACTOR_TERM_LIMIT {
            return Err(PositionError::invalid_field(
                "qty_factor",
                &format!("{num}/{den} is not a positive share factor within the term limit"),
            ));
        }
        let g = gcd_i64(num, den);
        Ok(QtyFactor {
            num: num / g,
            den: den / g,
        })
    }

    /// Numerator (new shares).
    pub const fn num(self) -> i64 {
        self.num
    }

    /// Denominator (old shares).
    pub const fn den(self) -> i64 {
        self.den
    }

    /// `self / other` — the step from a factor already applied to a corrected one.
    pub fn over(self, other: QtyFactor) -> Result<QtyFactor, PositionError> {
        let num = i128::from(self.num) * i128::from(other.den);
        let den = i128::from(self.den) * i128::from(other.num);
        let g = {
            let (mut a, mut b) = (num, den);
            while b != 0 {
                let t = a % b;
                a = b;
                b = t;
            }
            a
        };
        let (num, den) = (num / g, den / g);
        QtyFactor::new(
            i64::try_from(num).map_err(|_| PositionError::Overflow("qty_factor.over"))?,
            i64::try_from(den).map_err(|_| PositionError::Overflow("qty_factor.over"))?,
        )
    }

    /// `self × other`.
    pub fn then(self, other: QtyFactor) -> Result<QtyFactor, PositionError> {
        self.over(QtyFactor {
            num: other.den,
            den: other.num,
        })
    }

    /// `floor(qty × num / den)` and the fraction of a share left over (`rem / den`).
    pub fn shares(self, qty: i64) -> Result<(i64, i64), PositionError> {
        let exact = i128::from(qty) * i128::from(self.num);
        let den = i128::from(self.den);
        let kept = i64::try_from(exact.div_euclid(den))
            .map_err(|_| PositionError::Overflow("qty_factor.shares"))?;
        let rem = i64::try_from(exact.rem_euclid(den))
            .map_err(|_| PositionError::Overflow("qty_factor.shares"))?;
        Ok((kept, rem))
    }

    /// `price × den / num` at the price's own scale, rounded by `mode`.
    pub fn price(self, price: Price, mode: RoundMode) -> Result<Price, PositionError> {
        let n = i128::from(price.raw()) * i128::from(self.den);
        let d = i128::from(self.num);
        let floor = n.div_euclid(d);
        let rem = n.rem_euclid(d);
        let raw = match mode {
            RoundMode::Down => floor,
            RoundMode::Up if rem > 0 => floor + 1,
            RoundMode::Up => floor,
            RoundMode::Nearest if rem * 2 >= d => floor + 1,
            RoundMode::Nearest => floor,
        };
        let raw = i64::try_from(raw).map_err(|_| PositionError::Overflow("qty_factor.price"))?;
        Ok(Price::new(raw, price.scale())?)
    }
}

code_enum! {
    /// Whether the broker has shown the re-based quantity (`plan/LIVE.md` LIVE-12).
    pub enum RebaseStatus {
        /// Applied before the ex session from the ledger's factor: prices are on the new
        /// basis now (the stop must be read against new-basis prints); the quantity is
        /// the expected one until the broker's holdings show it.
        Provisional => "PROVISIONAL",
        /// A reconciliation saw the broker hold exactly the expected quantity.
        Confirmed => "CONFIRMED",
    }
}

/// A later ledger revision of an applied action, kept as an audit record (who: the
/// revision; when: the event's ordering key; what moved).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RebaseCorrection {
    /// The ledger revision the correction came from.
    pub revision: u32,
    /// The factor in force before it.
    pub from: QtyFactor,
    /// The corrected factor.
    pub to: QtyFactor,
    /// The status the rebase had when it was corrected: a `PROVISIONAL` one re-bases
    /// quantity and prices from the lot it started from; a `CONFIRMED` one moves the
    /// prices only — the quantity is the broker's.
    pub status: RebaseStatus,
    /// The event that applied it.
    pub at: OrderingKey,
}

/// One capital action applied to a held lot (`plan/LIVE.md` LIVE-12).
///
/// The lot's orders and fills are broker statements and stay as they were stated, in
/// the shares of their own day: `prior_orders` names every order that existed when the
/// action was applied, and every check that compares an order with the plan or the
/// book converts it by the factors of the actions it predates
/// ([`PositionState::order_basis_factor`]). The plan (stop, ladder triggers, planned
/// quantities of the rungs not yet sent) and the book (quantity, average) move to the
/// new basis; the money the lot cost does not, except the cost of a fraction of a share
/// the action leaves (`removed_cost` — paid out as cash in lieu, outside this ledger).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BasisRebase {
    /// The ledger action (`corporate_actions.v1` `action_id`).
    pub action_id: String,
    /// The ledger revision last applied.
    pub revision: u32,
    /// The first session on the new basis (`Date32`, market-local).
    pub ex_date: i32,
    /// The share factor applied to the quantity.
    pub qty_factor: QtyFactor,
    /// The factor the prices were divided by — `qty_factor` unless a correction
    /// arrived after the broker confirmed the quantity.
    pub price_factor: QtyFactor,
    /// The quantity and cost before the action (a provisional correction starts
    /// over from them).
    pub qty_before: Qty,
    /// Cost basis before the action.
    pub cost_before: Money,
    /// The quantity the broker must show for the rebase to be confirmed.
    pub expected_qty: Qty,
    /// The fraction of a share left over (`fraction_rem / qty_factor.den`), paid as
    /// cash in lieu.
    pub fraction_rem: i64,
    /// The cost basis that fraction carried, taken off the lot.
    pub removed_cost: Money,
    /// Every order of the lot when the action was applied (orders are in the shares
    /// of their own day).
    pub prior_orders: std::collections::BTreeSet<OrderId>,
    /// Provisional until the broker's holdings show `expected_qty`.
    pub status: RebaseStatus,
    /// The event that applied it.
    pub applied_at: OrderingKey,
    /// Later revisions, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections: Vec<RebaseCorrection>,
}

impl LadderRung {
    /// The same rung on a new price basis (LIVE-12): its trigger re-based, and — for a
    /// rung not yet sent — its planned size; a `PLANNED` rung the action leaves less
    /// than a share is written off (`DISCARDED`). A rung whose order exists keeps its
    /// size, stated in its order's shares (the order is in `prior_orders`).
    pub(crate) fn rebased(&self, factor: QtyFactor) -> Result<LadderRung, PositionError> {
        let trigger_price = factor.price(self.trigger_price, RoundMode::Nearest)?;
        if trigger_price.raw() <= 0 {
            return Err(PositionError::RebaseRefused(
                "a rung's re-based trigger is not a positive price",
            ));
        }
        // An absorption add's floor moves with the stop it bounds (rounded up, as the stop).
        let absorb = self
            .absorb
            .as_ref()
            .map(|mark| -> Result<AbsorbMark, PositionError> {
                Ok(AbsorbMark {
                    filing: mark.filing.clone(),
                    floor: factor.price(mark.floor, RoundMode::Up)?,
                })
            })
            .transpose()?;
        if self.status != RungStatus::Planned {
            return Ok(LadderRung {
                trigger_price,
                absorb,
                ..self.clone()
            });
        }
        let (planned, _) = factor.shares(self.planned_qty.raw())?;
        Ok(if planned > 0 {
            LadderRung {
                trigger_price,
                planned_qty: Qty::new(planned, 0)?,
                absorb,
                ..self.clone()
            }
        } else {
            LadderRung {
                trigger_price,
                status: RungStatus::Discarded,
                absorb,
                ..self.clone()
            }
        })
    }
}

// ── state ────────────────────────────────────────────────────────────────────

/// What a caller supplies to open a position whose opening fill has already
/// been applied. A lot whose entry order is still working is opened by
/// [`PositionState::open_entry`] from an [`EntryOpen`] instead.
///
/// A parameter struct rather than a sixteen-argument constructor: the fields
/// are named at the call site, so a price and a stop cannot be swapped by
/// position.
#[derive(Clone, Debug)]
pub struct PositionOpen {
    /// Immutable provenance pin (`stock_domain::package::PositionPin`).
    pub pin: PositionPin,
    /// Instrument the lot is in.
    pub instrument_id: InstrumentId,
    /// Shares held after the opening fill.
    pub qty: Qty,
    /// Cost basis per share at entry. The exact money cost is `qty × avg`.
    pub avg_price: Price,
    /// Structural stop at entry. `None` only for `ACCUMULATE`
    /// (`STRATEGY.md` §7-2 "종목별 하드 스탑 없음").
    pub initial_stop: Option<Price>,
    /// The 1R budget, frozen for the life of the position.
    pub initial_risk_1r: Money,
    /// Pre-declared add plan.
    pub ladder: PlannedLadder,
    /// Horizon tag.
    pub sleeve: Sleeve,
    /// Capital reservation backing the plan.
    pub reservation: Reservation,
    /// Ordering key of the event that opened the position.
    pub opened_at_seq: OrderingKey,
    /// Engine clock, ns, at open.
    pub clock_ns: i64,
}

/// What a caller supplies to open a lot at the moment its entry order is sent
/// ([`PositionState::open_entry`]).
///
/// One entry order and the lot's frozen add plan. An empty plan is the
/// single-leg entry `STRATEGY.md` §5-2 falls back to when no structure level
/// and no impulse exist to place a ladder on ("사다리 None"); a starter lot
/// (`SWING_STARTER_LADDER_V1`) carries its main entry and its ladder legs,
/// every rung `PLANNED` (module doc of [`PositionState::open_entry`]).
#[derive(Clone, Debug)]
pub struct EntryOpen {
    /// Immutable provenance pin (`stock_domain::package::PositionPin`).
    pub pin: PositionPin,
    /// Instrument the lot is in.
    pub instrument_id: InstrumentId,
    /// Broker order id the entry was sent under — stable across a restart
    /// (`IMP-CODE-RULES` §7). Every fill of the entry names it.
    pub order_id: OrderId,
    /// Shares the entry order was sent for.
    pub qty: Qty,
    /// The entry's limit, the worst price it can fill at. The 1R geometry is
    /// sized against it: `qty × (limit − stop)` may not pass the budget.
    pub limit_price: Price,
    /// Plan stop. `None` only for `ACCUMULATE` (`STRATEGY.md` §7-2).
    pub initial_stop: Option<Price>,
    /// The 1R budget, frozen for the life of the lot.
    pub initial_risk_1r: Money,
    /// The frozen add plan; [`PlannedLadder::empty`] for a single-leg entry.
    pub ladder: PlannedLadder,
    /// Horizon tag.
    pub sleeve: Sleeve,
    /// The claim backing the entry: `HARD_RESERVED` (an order at the broker
    /// locks its cash, `STRATEGY.md` §6), for exactly `qty` shares, and not
    /// yet past `SUBMITTING`.
    pub reservation: Reservation,
    /// Ordering key of the event that sent the entry.
    pub opened_at_seq: OrderingKey,
    /// Engine clock, ns, when the entry was sent.
    pub clock_ns: i64,
}

/// FLOW-1018 §1-7 (정민님 2026-10-18 #7; lead T1.7 decision: one lot, the TP1 guard): once the
/// lot's price first reached TP1, `qty` of its shares — half, the part TP2 takes — are protected
/// at `line` (`TP1 − ⌈0.3·D⌉`): a second stop for that part, at or under which those shares leave
/// as a protective sale, while the lot's own stop stays the stop of every share. The 1R and the
/// open risk stay measured on the lot's stop — the guard is never room for an add. Set once
/// ([`crate::PositionEvent::Tp1GuardSet`]). Its shares leave it only through the sale bound to it
/// ([`crate::PositionEvent::Tp1GuardOrder`] — its stop sale or TP2): a partial fill leaves the
/// rest guarded at the same line. Any other sale takes the structural shares first, so the guard
/// keeps `min(qty, held)` — once the lot is down to it, `line` is the stop of all it holds.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tp1Guard {
    qty: Qty,
    line: Price,
    /// The working sale of the guarded shares, while one works.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<OrderId>,
}

impl Tp1Guard {
    /// A guard of `qty` whole shares at `line`, its sale `order` when one works.
    ///
    /// # Errors
    ///
    /// [`PositionError::InvalidField`] for a quantity that is not a positive whole number of
    /// shares or a line that is not positive.
    pub fn new(qty: Qty, line: Price, order: Option<OrderId>) -> Result<Tp1Guard, PositionError> {
        if qty.scale() != 0 || qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "tp1_guard.qty",
                "must be a positive whole number of shares",
            ));
        }
        if line.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "tp1_guard.line",
                "must be positive",
            ));
        }
        Ok(Tp1Guard { qty, line, order })
    }

    /// The guarded shares.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Their stop: at or under it they leave.
    pub const fn line(&self) -> Price {
        self.line
    }

    /// The working sale bound to them.
    pub fn order(&self) -> Option<&OrderId> {
        self.order.as_ref()
    }
}

/// One position lot: immutable, advanced only through
/// [`crate::reduce_position`].
///
/// # Restart
///
/// Serde goes through `PositionStateWire` in both directions. Serializing
/// converts into the wire and emits it; deserializing parses the wire and
/// converts back through `TryFrom`, which runs
/// [`crate::safety::check_state_wellformed`] — the *same* gate
/// [`PositionState::open`] runs, not a second copy of it. A ledger row that
/// would be refused in process is therefore refused on the way back in, and a
/// restart cannot resume a position whose stop sits below its initial one,
/// whose orders do not balance, or whose committed risk has escaped the frozen
/// 1R (IN-0015: malformed input becomes a typed error, never a degraded state).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "PositionStateWire", try_from = "PositionStateWire")]
pub struct PositionState {
    pin: PositionPin,
    instrument_id: InstrumentId,
    qty: Qty,
    cost_basis: Money,
    avg_price: Price,
    stop: Option<Price>,
    initial_stop: Option<Price>,
    initial_risk_1r: Money,
    ladder: PlannedLadder,
    /// How the lot was opened; fixes whether `entry` is present.
    origin: LotOrigin,
    /// The opening order of a lot opened when its entry was sent; `None` for
    /// a lot opened by its fill ([`PositionState::open`]).
    entry: Option<EntryOrder>,
    phase: PositionPhase,
    sleeve: Sleeve,
    kill: KillState,
    reservation: Reservation,
    mark: Option<Price>,
    clock_ns: i64,
    protection_due_ns: Option<i64>,
    exit_orders: BTreeMap<OrderId, ExitOrder>,
    fills: FillLedger,
    /// Fills that named an order whose `filled` already counts unnamed
    /// shares. Held, not applied: only reconciliation can say whether they
    /// are the names of shares already counted or a further sale
    /// (`GPT-AUTO-CHECK-8c-0008` P0-1).
    pending: FillLedger,
    /// Capital actions applied to the lot, oldest first (LIVE-12, [`BasisRebase`]).
    rebases: Vec<BasisRebase>,
    /// Buy orders of this lot whose acknowledgement was lost while it held
    /// shares (SB-50, `STRATEGY.md` §14): the lot stays managed, every sell
    /// up to the confirmed shares goes, no new buy does until each resolves.
    /// Empty everywhere else, and then omitted from the wire.
    unknown_buys: BTreeSet<OrderId>,
    /// The TP1 guard, once set ([`Tp1Guard`]).
    tp1_guard: Option<Tp1Guard>,
    /// The shares the lot's own fills and capital actions account for, when a broker
    /// restatement left the book below them (LIVE-3, [`PositionState::own_qty`]); `None` while
    /// the book is exactly its own shares.
    own_qty: Option<Qty>,
    last_event_seq: OrderingKey,
}

/// Untrusted shape of [`PositionState`]; only reachable through `TryFrom`.
///
/// Field order matches [`PositionState`] exactly. Like every optional field
/// here, a missing `entry` reads as `None` — serde's rule for `Option` — so the
/// parser alone cannot tell an absent entry from a deleted one. `origin` is
/// the required field that can: it has no default, and
/// [`crate::safety::check_state_wellformed`] refuses an `ENTRY_ORDER` lot
/// without its entry and a `FILL` lot with one.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PositionStateWire {
    pin: PositionPin,
    instrument_id: InstrumentId,
    qty: Qty,
    cost_basis: Money,
    avg_price: Price,
    stop: Option<Price>,
    initial_stop: Option<Price>,
    initial_risk_1r: Money,
    ladder: PlannedLadder,
    origin: LotOrigin,
    entry: Option<EntryOrder>,
    phase: PositionPhase,
    sleeve: Sleeve,
    kill: KillState,
    reservation: Reservation,
    mark: Option<Price>,
    clock_ns: i64,
    protection_due_ns: Option<i64>,
    exit_orders: BTreeMap<OrderId, ExitOrder>,
    fills: FillLedger,
    pending: FillLedger,
    /// Absent in a document written before LIVE-12 (no action applied) and omitted
    /// while empty, so such a lot's bytes do not change.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rebases: Vec<BasisRebase>,
    /// Absent before SB-50 and omitted while empty, so a lot without an
    /// unknown buy keeps its bytes (and every replay digest over them).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    unknown_buys: BTreeSet<OrderId>,
    /// Absent before FLOW-1018 §1-7 and omitted while unset, so a lot without a guard keeps its
    /// bytes (the open Shadow lots restore as they were).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tp1_guard: Option<Tp1Guard>,
    /// Absent before LIVE-3 and omitted while the book is its own shares, so a lot no broker
    /// restatement moved below them keeps its bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    own_qty: Option<Qty>,
    last_event_seq: OrderingKey,
}

impl From<PositionState> for PositionStateWire {
    fn from(state: PositionState) -> PositionStateWire {
        PositionStateWire {
            pin: state.pin,
            instrument_id: state.instrument_id,
            qty: state.qty,
            cost_basis: state.cost_basis,
            avg_price: state.avg_price,
            stop: state.stop,
            initial_stop: state.initial_stop,
            initial_risk_1r: state.initial_risk_1r,
            ladder: state.ladder,
            origin: state.origin,
            entry: state.entry,
            phase: state.phase,
            sleeve: state.sleeve,
            kill: state.kill,
            reservation: state.reservation,
            mark: state.mark,
            clock_ns: state.clock_ns,
            protection_due_ns: state.protection_due_ns,
            exit_orders: state.exit_orders,
            fills: state.fills,
            pending: state.pending,
            rebases: state.rebases,
            unknown_buys: state.unknown_buys,
            tp1_guard: state.tp1_guard,
            own_qty: state.own_qty,
            last_event_seq: state.last_event_seq,
        }
    }
}

impl TryFrom<PositionStateWire> for PositionState {
    type Error = PositionError;

    fn try_from(wire: PositionStateWire) -> Result<PositionState, PositionError> {
        let state = PositionState {
            pin: wire.pin,
            instrument_id: wire.instrument_id,
            qty: wire.qty,
            cost_basis: wire.cost_basis,
            avg_price: wire.avg_price,
            stop: wire.stop,
            initial_stop: wire.initial_stop,
            initial_risk_1r: wire.initial_risk_1r,
            ladder: wire.ladder,
            origin: wire.origin,
            entry: wire.entry,
            phase: wire.phase,
            sleeve: wire.sleeve,
            kill: wire.kill,
            reservation: wire.reservation,
            mark: wire.mark,
            clock_ns: wire.clock_ns,
            protection_due_ns: wire.protection_due_ns,
            exit_orders: wire.exit_orders,
            fills: wire.fills,
            pending: wire.pending,
            rebases: wire.rebases,
            unknown_buys: wire.unknown_buys,
            tp1_guard: wire.tp1_guard,
            own_qty: wire.own_qty,
            last_event_seq: wire.last_event_seq,
        };
        state.check_restored()?;
        Ok(state)
    }
}

impl PositionState {
    /// The three things a restored lot can get wrong that a lot built by
    /// [`PositionState::open`] cannot, plus the shared well-formedness gate.
    ///
    /// * Every price on the lot lives on one grid. `open` fixes that grid by
    ///   refusing a mismatched stop or ladder; a wire document has to be told.
    /// * The applied-fill ledger is the replay guard
    ///   ([`crate::fill::FillLedger`]). Its own `TryFrom` refuses a document
    ///   that repeats a fill id or carries a malformed row, because a ledger
    ///   that lost count makes "have I seen this fill" unanswerable — so
    ///   nothing is re-checked here.
    /// * Everything else — quantity, cost basis, the frozen budget, the
    ///   stop floor, per-order conservation, the 1R ceiling — is
    ///   [`crate::safety::check_state_wellformed`], which is also what the
    ///   reducer runs on every event.
    fn check_restored(&self) -> Result<(), PositionError> {
        let scale = self.avg_price.scale();
        for (field, price) in [
            ("position.stop", self.stop),
            ("position.initial_stop", self.initial_stop),
            ("position.mark", self.mark),
        ] {
            if price.is_some_and(|p| p.scale() != scale) {
                return Err(PositionError::ScaleMismatch(field));
            }
        }
        if let Some(first) = self.ladder.rungs().first()
            && first.trigger_price().scale() != scale
        {
            return Err(PositionError::ScaleMismatch("position.ladder"));
        }
        if self
            .entry
            .as_ref()
            .is_some_and(|entry| entry.limit_price().scale() != scale)
        {
            return Err(PositionError::ScaleMismatch("position.entry"));
        }
        crate::safety::check_state_wellformed(self)
    }

    /// Opens a position whose opening fill has already been applied, refusing
    /// anything that is already inconsistent.
    ///
    /// In particular the opening quantity must already fit the frozen 1R
    /// budget: a lot that is born over budget can never be brought back inside
    /// it by a rule that only raises stops. And it must be positive: a lot that
    /// holds nothing yet is one whose entry is still working, and that lot is
    /// opened by [`PositionState::open_entry`], which records the order its
    /// fills will name.
    pub fn open(params: PositionOpen) -> Result<PositionState, PositionError> {
        let PositionOpen {
            pin,
            instrument_id,
            qty,
            avg_price,
            initial_stop,
            initial_risk_1r,
            ladder,
            sleeve,
            reservation,
            opened_at_seq,
            clock_ns,
        } = params;

        whole_shares("position.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "position.qty",
                "a lot opened by its fill holds shares; one whose entry is still \
                 working is opened by open_entry",
            ));
        }
        if avg_price.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "position.avg_price",
                "must be positive",
            ));
        }
        if initial_risk_1r.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "position.initial_risk_1r",
                "must be positive — it is the 1R denominator",
            ));
        }
        if initial_risk_1r.scale() != avg_price.scale() {
            return Err(PositionError::ScaleMismatch("position.initial_risk_1r"));
        }
        refuse_swing_without_stop("position.initial_stop", sleeve, initial_stop)?;
        if let Some(stop) = initial_stop {
            if stop.scale() != avg_price.scale() {
                return Err(PositionError::ScaleMismatch("position.initial_stop"));
            }
            if stop.raw() <= 0 || stop.raw() >= avg_price.raw() {
                return Err(PositionError::invalid_field(
                    "position.initial_stop",
                    "a long stop sits above zero and below the cost basis",
                ));
            }
        }
        if let Some(first) = ladder.rungs().first()
            && first.trigger_price().scale() != avg_price.scale()
        {
            return Err(PositionError::ScaleMismatch("position.ladder"));
        }

        let cost_basis = checked_mul_qty_price("position.cost_basis", qty, avg_price)?;
        let state = PositionState {
            pin,
            instrument_id,
            qty,
            cost_basis,
            avg_price,
            stop: initial_stop,
            initial_stop,
            initial_risk_1r,
            ladder,
            origin: LotOrigin::Fill,
            entry: None,
            phase: PositionPhase::Open,
            sleeve,
            kill: KillState::Clear,
            reservation,
            mark: None,
            clock_ns,
            protection_due_ns: None,
            exit_orders: BTreeMap::new(),
            fills: FillLedger::new(),
            pending: FillLedger::new(),
            rebases: Vec::new(),
            unknown_buys: BTreeSet::new(),
            tp1_guard: None,
            own_qty: None,
            last_event_seq: opened_at_seq,
        };
        crate::safety::check_state_wellformed(&state)?;
        Ok(state)
    }

    /// Opens a lot at the moment its entry order is sent: nothing held, one
    /// [`EntryOrder`] working, its capital reserved.
    ///
    /// Every fill of that order, partial or final, is then attributed to the
    /// entry by its broker order id, and an entry that ends with nothing
    /// filled closes the lot ([`crate::ReasonCode::EntryCancelled`]). The lot
    /// is `OPEN` from the start and the §7-1 lattice simply has nothing to
    /// manage until a share arrives; [`PositionState::avg_price`] shows the
    /// entry limit until then.
    ///
    /// Refused, before any state exists:
    ///
    /// * a limit, budget or stop that is not positive, or not on one price
    ///   grid; a long stop at or above the limit; a `SWING` entry with no stop
    ///   (a stop-less lot is `ACCUMULATE`'s alone, `STRATEGY.md` §7-2);
    /// * worst-case risk over the budget — `qty × (limit − stop)` is the loss
    ///   at the plan stop if every share fills at the limit, and it may not
    ///   pass the frozen 1R ([`crate::Invariant::RiskBudgetFixed`]);
    /// * a claim that does not back exactly this order: not `HARD_RESERVED`,
    ///   not for `qty` shares, not measured at the limit on the limit's grid,
    ///   or already past `SUBMITTING`. The claim is walked to `SUBMITTING`
    ///   here, because sending the order is the submit;
    /// * a plan that is not fresh or does not fit the entry: every rung
    ///   `PLANNED`, on the entry's price grid; every ladder leg strictly below
    ///   the entry limit and no larger than the entry (`STRATEGY.md` §5-2
    ///   "가격 DESCEND ∧ 수량 NON-INCREASING", the entry being the first
    ///   tranche); the main entry strictly above the entry limit; and a plan
    ///   only on a lot with a stop — a leg is sized against it.
    ///
    /// # A starter lot's capital
    ///
    /// The claim backs the entry order alone. A planned rung holds a
    /// conditional claim only ([`PositionState::conditional_claim`]) — no
    /// cash — until its order is sent, when the lot's claim takes that order's
    /// shares `HARD_RESERVED` (`STRATEGY.md` §6 "2·3차 예약금 =
    /// CONDITIONAL_CLAIM, 주문 제출 직전 HARD_RESERVED").
    pub fn open_entry(params: EntryOpen) -> Result<PositionState, PositionError> {
        let EntryOpen {
            pin,
            instrument_id,
            order_id,
            qty,
            limit_price,
            initial_stop,
            initial_risk_1r,
            ladder,
            sleeve,
            reservation,
            opened_at_seq,
            clock_ns,
        } = params;
        for rung in ladder.rungs() {
            if rung.status() != RungStatus::Planned {
                return Err(PositionError::invalid_field(
                    "entry.ladder",
                    "a lot opens with every rung PLANNED",
                ));
            }
            if rung.trigger_price().scale() != limit_price.scale() {
                return Err(PositionError::ScaleMismatch("entry.ladder"));
            }
            let price = rung.trigger_price().raw();
            match rung.kind() {
                RungKind::Ladder => {
                    if price >= limit_price.raw() {
                        return Err(PositionError::invalid_field(
                            "entry.ladder",
                            "a ladder leg is priced below the entry limit",
                        ));
                    }
                    // A plan frozen DECLARED_RISING (a ladder profile, STR-31
                    // v1.15) buys more below by design: only this size check
                    // follows the mark — the price order above and the plan
                    // stop below hold for every plan.
                    if ladder.quantities() == LadderQuantities::NonIncreasing
                        && rung.planned_qty().raw() > qty.raw()
                    {
                        return Err(PositionError::invalid_field(
                            "entry.ladder",
                            "a ladder leg is no larger than the entry (non-increasing)",
                        ));
                    }
                }
                RungKind::Main => {
                    if price <= limit_price.raw() {
                        return Err(PositionError::invalid_field(
                            "entry.ladder",
                            "the main entry is priced above the starter",
                        ));
                    }
                }
                RungKind::Pyramid => {}
            }
        }
        if !ladder.rungs().is_empty() && initial_stop.is_none() {
            return Err(PositionError::invalid_field(
                "entry.ladder",
                "a planned add is sized against the plan stop",
            ));
        }

        whole_shares("entry.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "entry.qty",
                "must be positive",
            ));
        }
        if limit_price.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "entry.limit_price",
                "must be positive",
            ));
        }
        if initial_risk_1r.raw() <= 0 {
            return Err(PositionError::invalid_field(
                "entry.initial_risk_1r",
                "must be positive — it is the 1R denominator",
            ));
        }
        if initial_risk_1r.scale() != limit_price.scale() {
            return Err(PositionError::ScaleMismatch("entry.initial_risk_1r"));
        }
        refuse_swing_without_stop("entry.initial_stop", sleeve, initial_stop)?;
        if let Some(stop) = initial_stop {
            if stop.scale() != limit_price.scale() {
                return Err(PositionError::ScaleMismatch("entry.initial_stop"));
            }
            if stop.raw() <= 0 || stop.raw() >= limit_price.raw() {
                return Err(PositionError::invalid_field(
                    "entry.initial_stop",
                    "a long stop sits above zero and below the entry limit",
                ));
            }
        }
        if reservation.class() != ReservationClass::HardReserved {
            return Err(PositionError::invalid_field(
                "entry.reservation.class",
                "an order at the broker locks its cash: HARD_RESERVED",
            ));
        }
        if reservation.reserved_qty() != qty {
            return Err(PositionError::invalid_field(
                "entry.reservation.reserved_qty",
                "the claim backs exactly the shares the entry order was sent for",
            ));
        }
        // The claim is measured at the entry's worst fill: a lower price, or
        // the same number on another grid, locks less cash than the order can
        // spend.
        if reservation.unit_price() != limit_price {
            return Err(PositionError::invalid_field(
                "entry.reservation.unit_price",
                "the claim is measured at the entry limit, on the same price grid",
            ));
        }
        if !matches!(
            reservation.saga(),
            SagaState::Requested | SagaState::Prepared | SagaState::Submitting
        ) {
            return Err(PositionError::invalid_field(
                "entry.reservation.saga",
                "a claim backing an order being sent is REQUESTED, PREPARED or SUBMITTING",
            ));
        }

        let entry = EntryOrder::submitted(order_id, qty, limit_price)?;
        let state = PositionState {
            pin,
            instrument_id,
            qty: Qty::new(0, 0)?,
            cost_basis: Money::new(0, limit_price.scale())?,
            avg_price: limit_price,
            stop: initial_stop,
            initial_stop,
            initial_risk_1r,
            ladder,
            origin: LotOrigin::EntryOrder,
            entry: Some(entry),
            phase: PositionPhase::Open,
            sleeve,
            kill: KillState::Clear,
            reservation: reservation.armed_for_submission()?,
            mark: None,
            clock_ns,
            protection_due_ns: None,
            exit_orders: BTreeMap::new(),
            fills: FillLedger::new(),
            pending: FillLedger::new(),
            rebases: Vec::new(),
            unknown_buys: BTreeSet::new(),
            tp1_guard: None,
            own_qty: None,
            last_event_seq: opened_at_seq,
        };
        crate::safety::check_state_wellformed(&state)?;
        Ok(state)
    }

    /// Immutable provenance pin. A package upgrade never rewrites it
    /// (`stock_domain::package::PositionPin`).
    pub const fn pin(&self) -> &PositionPin {
        &self.pin
    }

    /// Instrument the lot is in.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Shares held.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Exact money cost of the shares held. Risk is computed from this, never
    /// from `qty × avg_price`.
    pub const fn cost_basis(&self) -> Money {
        self.cost_basis
    }

    /// Displayed cost basis per share (`ceil(cost_basis / qty)`). A lot that
    /// holds nothing yet because its entry is still working shows the entry
    /// limit.
    pub const fn avg_price(&self) -> Price {
        self.avg_price
    }

    /// Current stop, if the sleeve has one.
    pub const fn stop(&self) -> Option<Price> {
        self.stop
    }

    /// Stop at entry — the floor the current stop may never go back below.
    pub const fn initial_stop(&self) -> Option<Price> {
        self.initial_stop
    }

    /// The frozen 1R budget.
    pub const fn initial_risk_1r(&self) -> Money {
        self.initial_risk_1r
    }

    /// The frozen add plan.
    pub const fn ladder(&self) -> &PlannedLadder {
        &self.ladder
    }

    /// How the lot was opened — by its fill, or when its entry order was sent.
    pub const fn origin(&self) -> LotOrigin {
        self.origin
    }

    /// The opening order, for a lot opened when its entry was sent
    /// ([`PositionState::open_entry`]); `None` for a lot opened by its fill.
    pub const fn entry(&self) -> Option<&EntryOrder> {
        self.entry.as_ref()
    }

    /// Whether the entry order still has shares working at the broker.
    pub fn entry_is_live(&self) -> bool {
        self.entry
            .as_ref()
            .is_some_and(|entry| entry.status().is_open())
    }

    /// Whether any buy this lot sent can still fill: the entry order, or a
    /// rung whose order is `WORKING` or `CANCEL_PENDING`.
    ///
    /// A lot that holds nothing and is not closed is exactly a lot with a live
    /// buy — its entry still working, or a buy a full exit asked to cancel and
    /// the broker has not yet confirmed — so it is neither flat-and-done nor
    /// anything a runner may archive: shares can still arrive.
    pub fn has_live_buy(&self) -> bool {
        self.entry_is_live()
            || self
                .ladder
                .rungs()
                .iter()
                .any(|rung| rung.status().is_open())
    }

    /// What `STRATEGY.md` §7-1 불타기 counts on this lot (⑥.5), or `None` for
    /// a lot opened by its fill, whose original size no order records.
    pub fn pyramid_book(&self) -> Option<PyramidBook> {
        let entry = self.entry.as_ref()?;
        // Orders are in the shares of their own day; the book is in today's (LIVE-12).
        let current = |order_id: &OrderId, qty: i64| -> i64 {
            self.order_basis_factor(order_id)
                .and_then(|factor| factor.shares(qty))
                .map_or(qty, |(kept, _)| kept)
        };
        let mut base = current(entry.order_id(), entry.order().cumulative_filled().raw());
        let mut adds_taken: u32 = 0;
        let mut last_add_qty = None;
        let mut add_live = false;
        let mut plan_live = entry.status().is_open();
        for rung in self.ladder.rungs() {
            match rung.kind() {
                RungKind::Ladder | RungKind::Main => {
                    let filled = rung
                        .order()
                        .map_or(0, |order| current(order.order_id(), rung.filled_qty()));
                    base = base.saturating_add(filled);
                    plan_live |= !rung.status().is_terminal();
                }
                RungKind::Pyramid => {
                    if rung.counts_as_add() && rung.human_risk().is_none() {
                        adds_taken = adds_taken.saturating_add(1);
                    }
                    // An absorption add bought back trimmed shares: no leg the next system add
                    // halves.
                    if let Some(order) = rung.order()
                        && rung.filled_qty() > 0
                        && rung.human_risk().is_none()
                        && rung.absorb().is_none()
                    {
                        last_add_qty = Some(current(order.order_id(), rung.filled_qty()));
                    }
                    add_live |= !rung.status().is_terminal();
                }
            }
        }
        Some(PyramidBook {
            base_qty: base,
            adds_taken,
            last_add_qty,
            add_live,
            plan_live,
        })
    }

    /// Lifecycle phase.
    pub const fn phase(&self) -> PositionPhase {
        self.phase
    }

    /// Horizon tag.
    pub const fn sleeve(&self) -> Sleeve {
        self.sleeve
    }

    /// Kill latch.
    pub const fn kill(&self) -> KillState {
        self.kill
    }

    /// Capital reservation backing the plan.
    pub const fn reservation(&self) -> &Reservation {
        &self.reservation
    }

    /// Last mark seen, from [`crate::PositionEvent::MarketData`].
    pub const fn mark(&self) -> Option<Price> {
        self.mark
    }

    /// Engine clock, ns. Advanced only by [`crate::PositionEvent::Clock`].
    pub const fn clock_ns(&self) -> i64 {
        self.clock_ns
    }

    /// When the armed protective action must have been emitted by.
    pub const fn protection_due_ns(&self) -> Option<i64> {
        self.protection_due_ns
    }

    /// Reduce orders this position has sent, by broker order id — the SELL
    /// side of "attribution is by order id" ([`ExitOrder`],
    /// `GPT-AUTO-CHECK-0010` P0).
    pub const fn exit_orders(&self) -> &BTreeMap<OrderId, ExitOrder> {
        &self.exit_orders
    }

    /// Shares still working across every registered reduce order.
    pub fn exit_outstanding_raw(&self) -> i64 {
        self.exit_orders
            .values()
            .map(ExitOrder::outstanding_raw)
            .sum()
    }

    /// Fills already applied, with the facts each one stated, so a replayed
    /// fill is a no-op and a *restated* one is a contradiction rather than a
    /// duplicate ([`crate::fill::FillLedger`], IN-0053).
    pub const fn fills(&self) -> &FillLedger {
        &self.fills
    }

    /// Fills received but **not** applied, because the order they named
    /// already carries shares reconciliation counted without an identity
    /// ([`ExitOrder::unnamed_filled`]).
    ///
    /// They move nothing while they are here. The next attributed
    /// [`crate::PositionEvent::Reconciled`] decides which they are: the names
    /// of shares already counted, in which case they move into
    /// [`PositionState::fills`] and the unnamed count falls by their
    /// quantity, or a further sale the broker's own cumulative proves
    /// (`GPT-AUTO-CHECK-8c-0008` P0-1).
    pub const fn pending_fills(&self) -> &FillLedger {
        &self.pending
    }

    /// `Σ` shares of the fills already applied against one registered reduce
    /// order — the *named* half of [`ExitOrder::filled`].
    pub fn named_exit_filled_raw(&self, order_id: &OrderId) -> Result<i64, PositionError> {
        sum_named_fills(&self.fills, order_id, Side::Sell)
    }

    /// The same sum over the fills being held for that order.
    pub fn pending_exit_filled_raw(&self, order_id: &OrderId) -> Result<i64, PositionError> {
        sum_named_fills(&self.pending, order_id, Side::Sell)
    }

    /// `Σ` shares of the BUY fills already applied against one buy order — a
    /// rung's or the entry's — the *named* half of
    /// [`OrderProgress::cumulative_filled`], and the mirror of
    /// [`PositionState::named_exit_filled_raw`].
    pub fn named_rung_filled_raw(&self, order_id: &OrderId) -> Result<i64, PositionError> {
        sum_named_fills(&self.fills, order_id, Side::Buy)
    }

    /// Ordering key of the last applied event.
    pub const fn last_event_seq(&self) -> &OrderingKey {
        &self.last_event_seq
    }

    // ── derived risk figures ────────────────────────────────────────────────

    /// `avg_price − stop`, or `None` when there is no stop or the stop is at or
    /// above the cost basis (a break-even-or-better stop carries no planned
    /// loss, so there is no denominator).
    pub fn per_share_risk(&self) -> Option<Price> {
        let stop = self.stop?;
        if stop.raw() >= self.avg_price.raw() {
            return None;
        }
        Price::new(self.avg_price.raw() - stop.raw(), self.avg_price.scale()).ok()
    }

    /// Money this lot would lose at its stop, from the **exact** cost basis:
    /// `cost_basis − qty × stop`, floored at zero.
    pub fn planned_risk(&self) -> Result<Money, PositionError> {
        let Some(stop) = self.stop else {
            return Ok(Money::new(0, self.avg_price.scale())?);
        };
        let at_stop = checked_mul_qty_price("position.planned_risk", self.qty, stop)?;
        let raw = self
            .cost_basis
            .raw()
            .checked_sub(at_stop.raw())
            .ok_or(PositionError::Overflow("position.planned_risk"))?;
        Ok(Money::new(raw.max(0), self.avg_price.scale())?)
    }

    /// Worst-case money committed by ladder orders that are still live.
    ///
    /// GPT-AUTO-CHECK-8c-0002 P1: a resting ladder leg is committed risk the
    /// moment it is submitted, not the moment it fills. Two resting legs that
    /// both fill must still land inside the frozen 1R, so the later one is
    /// sized against the earlier one's worst case.
    ///
    /// Pyramid legs contribute nothing here: `STRATEGY.md` §7 pays for them
    /// with the mandatory `new_stop = new_avg − 1R/new_qty` raise the reducer
    /// applies on their fill, which brings the total back inside the budget by
    /// construction.
    pub fn pending_ladder_risk(&self) -> Result<Money, PositionError> {
        let scale = self.avg_price.scale();
        let Some(stop) = self.stop else {
            return Ok(Money::new(0, scale)?);
        };
        let mut total: i64 = 0;
        for rung in self.ladder.rungs() {
            // A main entry is sized against the budget exactly as a ladder leg
            // is, so its live remainder is committed risk the same way.
            if !matches!(rung.kind(), RungKind::Ladder | RungKind::Main) {
                continue;
            }
            let open = rung.open_qty();
            if open <= 0 {
                continue;
            }
            let per_share = rung.trigger_price().raw() - stop.raw();
            if per_share <= 0 {
                continue;
            }
            let leg = open
                .checked_mul(per_share)
                .ok_or(PositionError::Overflow("position.pending_ladder_risk"))?;
            total = total
                .checked_add(leg)
                .ok_or(PositionError::Overflow("position.pending_ladder_risk"))?;
        }
        Ok(Money::new(total, scale)?)
    }

    /// Worst-case money the entry order's live remainder commits:
    /// `open × (limit − stop)`, the measure [`PositionState::pending_ladder_risk`]
    /// takes of a resting ladder leg, for the same reason — the shares are
    /// committed risk from the moment the order is sent, not from the moment
    /// they fill. Zero with no stop, no entry or nothing live.
    pub fn pending_entry_risk(&self) -> Result<Money, PositionError> {
        let scale = self.avg_price.scale();
        let (Some(stop), Some(entry)) = (self.stop, self.entry.as_ref()) else {
            return Ok(Money::new(0, scale)?);
        };
        let open = entry.open_qty();
        let per_share = entry.limit_price().raw() - stop.raw();
        if open <= 0 || per_share <= 0 {
            return Ok(Money::new(0, scale)?);
        }
        let raw = open
            .checked_mul(per_share)
            .ok_or(PositionError::Overflow("position.pending_entry_risk"))?;
        Ok(Money::new(raw, scale)?)
    }

    /// What a transition from `self` to `next` moves the 1R by (owner-decision 9, lead 6e 10-15):
    /// a person's add raises it by its request's risk at the stop in force when its rung is laid,
    /// and gives its unbought remainder's back when its order ends — cancelled, expired,
    /// rejected — so the budget is what the person actually took. Every other rung and every
    /// other transition moves nothing.
    ///
    /// # Errors
    ///
    /// Arithmetic past `i64`.
    pub fn human_budget_delta(&self, next: &PositionState) -> Result<i64, PositionError> {
        let mut delta: i64 = 0;
        for rung in next.ladder.rungs() {
            let Some(per_share) = rung.human_risk() else {
                continue;
            };
            let shares = match self.ladder.by_id(rung.id()) {
                // Laid now: its whole request.
                None => rung.planned_qty().raw(),
                // A person's planned leg written off now: its whole request goes back; re-armed
                // now, it takes it again (owner ticket design 2026-10-19).
                Some((_, before))
                    if before.status() == RungStatus::Planned
                        && rung.status() == RungStatus::Discarded =>
                {
                    -rung.planned_qty().raw()
                }
                Some((_, before))
                    if before.status() == RungStatus::Reaped
                        && rung.status() == RungStatus::Planned =>
                {
                    rung.planned_qty().raw()
                }
                // Ended now: what it did not buy goes back.
                Some((_, before)) if before.status().is_open() && !rung.status().is_open() => {
                    let bought = rung.filled_qty() - before.filled_qty();
                    -(before.open_qty() - bought)
                }
                Some(_) => 0,
            };
            delta = shares
                .checked_mul(per_share.raw())
                .and_then(|moved| delta.checked_add(moved))
                .ok_or(PositionError::Overflow("position.human_budget_delta"))?;
        }
        Ok(delta)
    }

    /// Filled risk plus resting ladder risk plus the live entry remainder's
    /// risk — the figure the frozen 1R bounds.
    pub fn total_committed_risk(&self) -> Result<Money, PositionError> {
        let filled = self.planned_risk()?;
        let mut total = filled.raw();
        for pending in [self.pending_ladder_risk()?, self.pending_entry_risk()?] {
            total = total
                .checked_add(pending.raw())
                .ok_or(PositionError::Overflow("position.total_committed_risk"))?;
        }
        Ok(Money::new(total, filled.scale())?)
    }

    /// The conditional claim of the plan's rungs not yet sent: `Σ planned
    /// qty × planned price` over every `PLANNED` ladder leg and main entry of
    /// a lot that can still add (open or reducing — an exiting, closed or
    /// recovering lot adds nothing).
    ///
    /// `STRATEGY.md` §1/§6 `CONDITIONAL_CLAIM`: a priority right, **not** a
    /// cash deduction — available cash stays `cash − hard_reserved`. It is the
    /// figure the concurrent-stress view sums; a rung leaves it when its order
    /// is sent (and takes a hard claim), or when it is discarded.
    pub fn conditional_claim(&self) -> Result<Money, PositionError> {
        let scale = self.avg_price.scale();
        if !matches!(self.phase, PositionPhase::Open | PositionPhase::Reducing) {
            return Ok(Money::new(0, scale)?);
        }
        let mut total: i64 = 0;
        for rung in self.ladder.rungs() {
            if rung.status() != RungStatus::Planned
                || !matches!(rung.kind(), RungKind::Ladder | RungKind::Main)
            {
                continue;
            }
            let notional = checked_mul_qty_price(
                "position.conditional_claim",
                rung.planned_qty(),
                rung.trigger_price(),
            )?;
            total = total
                .checked_add(notional.raw())
                .ok_or(PositionError::Overflow("position.conditional_claim"))?;
        }
        Ok(Money::new(total, scale)?)
    }

    /// The stop that puts `qty` shares costing `cost` at exactly the frozen
    /// budget: `ceil((cost − 1R) / qty)`.
    ///
    /// This is `STRATEGY.md` §7's `new_stop = new_avg − 총1R / new_qty` in exact
    /// integers. The ceiling makes the resulting risk land at or below the
    /// budget, never above it.
    pub fn required_stop_for(
        &self,
        qty: Qty,
        cost: Money,
        scale: u8,
    ) -> Result<Option<Price>, PositionError> {
        whole_shares("position.required_stop_for", qty)?;
        if qty.raw() <= 0 {
            return Ok(None);
        }
        let numerator = cost
            .raw()
            .checked_sub(self.initial_risk_1r.raw())
            .ok_or(PositionError::Overflow("position.required_stop_for"))?;
        let raw = ceil_div(numerator, qty.raw());
        if raw <= 0 {
            return Ok(None);
        }
        Ok(Some(Price::new(raw, scale)?))
    }

    // ── policy-visible transitions ──────────────────────────────────────────

    /// Capital actions applied to the lot, oldest first (LIVE-12).
    pub fn rebases(&self) -> &[BasisRebase] {
        &self.rebases
    }

    /// Whether `order_id` existed when a capital action was applied — its quantities are
    /// in the shares of its own day.
    pub fn is_prior_order(&self, order_id: &OrderId) -> bool {
        self.rebases
            .iter()
            .any(|rebase| rebase.prior_orders.contains(order_id))
    }

    /// FLOW-1018 §1-5 rule 4: the shares this lot's sell order `order_id` sold, on today's basis
    /// (an order is in the shares of its own day, LIVE-12 — [`PositionState::order_basis_factor`]),
    /// and whether it is done — nothing of it left working; `None` for an order this lot did not
    /// sell with.
    pub fn sold_now(&self, order_id: &OrderId) -> Option<(Qty, bool)> {
        let exit = self.exit_orders.get(order_id)?;
        let filled = exit.filled().raw();
        let sold = self
            .order_basis_factor(order_id)
            .and_then(|factor| factor.shares(filled))
            .map_or(filled, |(kept, _)| kept);
        let done = exit.filled().raw().saturating_add(exit.cancelled().raw()) >= exit.qty().raw();
        Some((Qty::new(sold, 0).ok()?, done))
    }

    /// The share factor from `order_id`'s basis to the lot's current one: the product
    /// of the factors of every action it predates (one for an order sent since).
    pub fn order_basis_factor(&self, order_id: &OrderId) -> Result<QtyFactor, PositionError> {
        let mut factor = QtyFactor::ONE;
        for rebase in &self.rebases {
            if rebase.prior_orders.contains(order_id) {
                factor = factor.then(rebase.qty_factor)?;
            }
        }
        Ok(factor)
    }

    /// The price step a transition from `prev` to `self` applied: a new action's factor,
    /// or a correction's `new / old` (LIVE-12 — the stop-raise-only check compares the
    /// old stop on the new basis). `None` = no capital action moved prices.
    pub fn price_step_from(
        &self,
        prev: &PositionState,
    ) -> Result<Option<QtyFactor>, PositionError> {
        match (prev.rebases.last(), self.rebases.last()) {
            _ if self.rebases.len() == prev.rebases.len() + 1 => {
                Ok(self.rebases.last().map(|r| r.price_factor))
            }
            (Some(before), Some(after))
                if self.rebases.len() == prev.rebases.len()
                    && before.price_factor != after.price_factor =>
            {
                Ok(Some(after.price_factor.over(before.price_factor)?))
            }
            _ => Ok(None),
        }
    }

    /// Every order the lot has sent: its entry, its rungs' and its reduce orders.
    pub(crate) fn order_ids(&self) -> std::collections::BTreeSet<OrderId> {
        let mut ids = std::collections::BTreeSet::new();
        if let Some(entry) = &self.entry {
            ids.insert(entry.order_id().clone());
        }
        for rung in self.ladder.rungs() {
            if let Some(order) = rung.order() {
                ids.insert(order.order_id().clone());
            }
        }
        ids.extend(self.exit_orders.keys().cloned());
        ids
    }

    pub(crate) fn with_rebases(&self, rebases: Vec<BasisRebase>) -> PositionState {
        PositionState {
            rebases,
            ..self.clone()
        }
    }

    /// The lot's buy orders whose acknowledgement was lost while it held
    /// shares (SB-50); empty when none.
    pub fn unknown_buys(&self) -> &BTreeSet<OrderId> {
        &self.unknown_buys
    }

    /// Whether a buy of this lot is unknown (SB-50): no new buy until it
    /// resolves.
    pub fn has_unknown_buy(&self) -> bool {
        !self.unknown_buys.is_empty()
    }

    /// The reducer's, never a policy's (`check_policy_scope`).
    pub(crate) fn with_unknown_buys(&self, unknown_buys: BTreeSet<OrderId>) -> PositionState {
        PositionState {
            unknown_buys,
            ..self.clone()
        }
    }

    /// The TP1 guard, once set (FLOW-1018 §1-7, [`Tp1Guard`]).
    pub fn tp1_guard(&self) -> Option<&Tp1Guard> {
        self.tp1_guard.as_ref()
    }

    /// The shares this lot's own fills and capital actions account for (LIVE-3): its book,
    /// unless a broker answer holding fewer restated it below them. What a broker holding may
    /// attribute to the lot at most ([`crate::attribute_broker_holding`]) — never another
    /// holder's shares of the pair (an owner's own, `MANUAL_EXTERNAL`).
    pub fn own_qty(&self) -> Qty {
        self.own_qty.unwrap_or(self.qty)
    }

    /// The reducer's: the lot's own shares, `None` when they are its book.
    pub(crate) fn with_own_qty(&self, own: Qty) -> PositionState {
        PositionState {
            own_qty: (own != self.qty).then_some(own),
            ..self.clone()
        }
    }

    /// The reducer's, never a policy's (`check_policy_scope`).
    pub(crate) fn with_tp1_guard(&self, tp1_guard: Option<Tp1Guard>) -> PositionState {
        PositionState {
            tp1_guard,
            ..self.clone()
        }
    }

    /// Re-bases both stops at once (LIVE-12): the reducer's, never a policy's.
    pub(crate) fn with_stops(
        &self,
        stop: Option<Price>,
        initial_stop: Option<Price>,
    ) -> PositionState {
        PositionState {
            stop,
            initial_stop,
            ..self.clone()
        }
    }

    /// Proposes a new stop. Public because a [`crate::PositionPolicy`] must be
    /// able to trail; a proposal that lowers the stop is refused by
    /// [`crate::safety::check_invariants`] when the reducer validates it.
    pub fn with_stop(&self, stop: Price) -> PositionState {
        PositionState {
            stop: Some(stop),
            ..self.clone()
        }
    }

    /// Proposes a new phase.
    pub fn with_phase(&self, phase: PositionPhase) -> PositionState {
        PositionState {
            phase,
            ..self.clone()
        }
    }

    // ── reducer-only transitions ────────────────────────────────────────────

    pub(crate) fn with_seq(&self, seq: OrderingKey) -> PositionState {
        PositionState {
            last_event_seq: seq,
            ..self.clone()
        }
    }

    pub(crate) fn with_clock(&self, clock_ns: i64) -> PositionState {
        PositionState {
            clock_ns,
            ..self.clone()
        }
    }

    pub(crate) fn with_mark(&self, mark: Price) -> PositionState {
        PositionState {
            mark: Some(mark),
            ..self.clone()
        }
    }

    pub(crate) fn with_protection_due(&self, due: Option<i64>) -> PositionState {
        PositionState {
            protection_due_ns: due,
            ..self.clone()
        }
    }

    /// The state with its 1R budget at `budget` — a person's add alone raises it
    /// ([`crate::PositionEvent::HumanAddRequested`], owner-decision 9); every other event keeps
    /// it frozen ([`crate::Invariant::RiskBudgetFixed`]).
    pub(crate) fn with_initial_risk_1r(&self, budget: Money) -> PositionState {
        PositionState {
            initial_risk_1r: budget,
            ..self.clone()
        }
    }

    pub(crate) fn with_kill(&self, kill: KillState) -> PositionState {
        PositionState {
            kill,
            ..self.clone()
        }
    }

    pub(crate) fn with_sleeve(&self, sleeve: Sleeve) -> PositionState {
        PositionState {
            sleeve,
            ..self.clone()
        }
    }

    pub(crate) fn with_ladder(&self, ladder: PlannedLadder) -> PositionState {
        PositionState {
            ladder,
            ..self.clone()
        }
    }

    pub(crate) fn with_entry(&self, entry: EntryOrder) -> PositionState {
        PositionState {
            entry: Some(entry),
            ..self.clone()
        }
    }

    pub(crate) fn with_reservation(&self, reservation: Reservation) -> PositionState {
        PositionState {
            reservation,
            ..self.clone()
        }
    }

    /// Replaces the book. `cost_basis` is authoritative; `avg_price` is the
    /// rounded view of it. The lot's own shares ([`Self::own_qty`]) move by the same
    /// number of shares the book does — a fill's; a capital action, a broker restatement
    /// and a reconciliation state theirs after.
    pub(crate) fn with_book(&self, qty: Qty, cost_basis: Money, avg_price: Price) -> PositionState {
        let own_qty = self.own_qty.and_then(|own| {
            let moved = own
                .raw()
                .checked_add(qty.raw().checked_sub(self.qty.raw())?)?;
            Qty::new(moved.max(qty.raw()), qty.scale())
                .ok()
                .filter(|own| *own != qty)
        });
        PositionState {
            qty,
            cost_basis,
            avg_price,
            own_qty,
            ..self.clone()
        }
    }

    /// Registers or replaces one reduce order in the exit registry.
    pub(crate) fn with_exit_order(&self, order_id: OrderId, order: ExitOrder) -> PositionState {
        let mut exit_orders = self.exit_orders.clone();
        exit_orders.insert(order_id, order);
        PositionState {
            exit_orders,
            ..self.clone()
        }
    }

    /// Replaces the whole exit registry, for the one caller that resolves
    /// several reduce orders in a single step (reconciliation).
    pub(crate) fn with_exit_orders(
        &self,
        exit_orders: BTreeMap<OrderId, ExitOrder>,
    ) -> PositionState {
        PositionState {
            exit_orders,
            ..self.clone()
        }
    }

    /// Replaces both fill ledgers at once — the one step that moves a held
    /// fill into the applied ledger (reconciliation).
    pub(crate) fn with_fill_ledgers(
        &self,
        fills: FillLedger,
        pending: FillLedger,
    ) -> PositionState {
        PositionState {
            fills,
            pending,
            ..self.clone()
        }
    }

    /// Holds a fill without applying it.
    pub(crate) fn with_pending_fill(
        &self,
        fill_id: FillId,
        facts: FillFacts,
    ) -> Result<PositionState, PositionError> {
        let mut pending = self.pending.clone();
        pending.record(fill_id, facts)?;
        Ok(PositionState {
            pending,
            ..self.clone()
        })
    }

    /// Records an applied fill and the facts it stated.
    ///
    /// The caller has already asked [`FillLedger::check`] and acted on the
    /// verdict, so the only failure left is the ledger refusing what it just
    /// judged new — surfaced rather than swallowed.
    pub(crate) fn with_applied_fill(
        &self,
        fill_id: FillId,
        facts: FillFacts,
    ) -> Result<PositionState, PositionError> {
        let mut fills = self.fills.clone();
        fills.record(fill_id, facts)?;
        Ok(PositionState {
            fills,
            ..self.clone()
        })
    }
}
