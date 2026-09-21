//! Reconciliation FSM and orphan broker state (`STRATEGY.md` §14,
//! `plan/impl/IMP-40-LIFECYCLE.md` §11/§18).
//!
//! Two pure classifiers live here, both ported from the Python originals
//! (`stockbot/execution/order_reconciler.py`,
//! `stockbot/execution/position_ownership.py`):
//!
//! * [`classify`] compares one expected order against what the broker reports
//!   and answers with a [`ReconcileState`] — `MATCHED / LAGGING /
//!   DIVERGED_KNOWN / DIVERGED_UNKNOWN / RECOVERING /
//!   MANUAL_INTERVENTION_REQUIRED` — a [`MismatchCause`], and an ordered plan
//!   of [`ReconcileAction`]s.
//! * [`classify_holdings`] compares our lots against the broker's holdings and
//!   quarantines everything it cannot positively attribute.
//!
//! # The action vocabulary can never re-fire an order
//!
//! `STRATEGY.md` §14 forbids re-firing from an unknown state, and
//! [`stock_domain::execution::OrderState`] has no `UNKNOWN_RECOVERY ->
//! SUBMITTED` edge. This module holds the other half of that rule: no
//! [`ReconcileActionKind`] sends anything to a broker
//! ([`ReconcileActionKind::submits_to_broker`] is exhaustively `false`), so a
//! reconciliation pass cannot produce a duplicate live order no matter which
//! branch it takes.
//!
//! # Vocabulary is borrowed, not redeclared
//!
//! [`ReconcileState`] comes from `stock-domain`, order states come from
//! [`OrderState`], quantities and prices are `stock-domain` `Fixed`, [`Side`]
//! and [`OrderId`] come from `stock-position`. The enums declared here
//! (`MismatchCause`, `ReconcileActionKind`, `OwnershipStatus`,
//! `BrokerTermination`) exist nowhere else.
//!
//! # No clock, no I/O
//!
//! Every time value is an input: [`ExpectedOrder::expected_at_ns`] is when our
//! record last moved, [`BrokerOrderView::observed_at`] is the PIT of the broker
//! snapshot, and [`LagBudget::now_ns`] is the clock of the reconciliation pass.
//! The budget is the **only** clock-sensitive rule, and it only decides how
//! long an order may be missing from the broker's book before "not listed yet"
//! becomes "diverged" — no timing rule ever downgrades a contradiction.
//!
//! # Where this deliberately differs from the Python original
//!
//! The differences are recorded row by row in
//! `tests/fixtures/reconcile_parity.json` (`delta` field) and summarised here:
//!
//! 1. `PENDING_CANCEL` survives a fill. The Python OSM moves a cancel-in-flight
//!    order to `PARTIALLY_FILLED` on the catch-up fill and loses the fact that
//!    a cancel is outstanding; V3 gave that fact its own state, so a fill while
//!    cancelling emits [`ReconcileAction::RecordFill`] **without** applying the
//!    observed working state.
//! 2. A local `UNKNOWN_RECOVERY` facing a concrete broker fate resolves
//!    ([`ReconcileState::Recovering`] + [`ReconcileAction::Resolve`]) instead of
//!    waiting for an operator. `IMP-40` §11 fixes reconciliation as the *only*
//!    way out of that state, so refusing to reconcile would strand the order.
//! 3. An order the broker does not list yet is [`ReconcileState::Recovering`]
//!    while the [`LagBudget`] allows another query, and only then diverges.
//! 4. A broker rejection carrying fills, and a broker working state whose order
//!    size disagrees with ours, are contradictions here; the Python branch for
//!    `REJECTED` silently dropped the fills.
//! 5. Broker `EXPIRED` has no word in the ten-state V3 vocabulary; it arrives as
//!    `CANCELLED` plus [`BrokerTermination::ExpiryReported`], which keeps the
//!    Python distinction between "the exchange ended it" (routine) and "the
//!    broker cancelled an order we never asked to cancel" (a surprise).

use crate::netting::IntentId;
use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::reconcile::ReconcileState;
use stock_domain::time::Pit4;
use stock_position::{OrderId, Side};
use thiserror::Error;

// ── errors ───────────────────────────────────────────────────────────────────

/// A wiring or malformed-input failure. None of these is a market condition:
/// a genuine broker/local disagreement is a [`ReconcileFinding`], not an error.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ReconcileError {
    /// [`classify`] was called with neither side present.
    #[error("classify requires at least one of expected / observed")]
    NoInput,

    /// A quantity arrived at a scale other than whole units.
    #[error("{0} must be a whole-unit quantity (scale 0)")]
    ScaleMismatch(&'static str),

    /// A quantity was negative.
    #[error("{0} must not be negative")]
    NegativeQty(&'static str),

    /// A price was zero or negative. A fill at a non-positive price is not a
    /// fill we can book.
    #[error("{0} must be strictly positive")]
    NonPositivePrice(&'static str),

    /// An expected order arrived without the intent it came from. Attribution
    /// starts at the intent id; without one the order cannot be attributed at
    /// all.
    #[error("an expected order must name the intent it came from")]
    MissingIntentId,

    /// The broker reported a state that only exists on our side of the wire
    /// (`INTENT`, `PREFLIGHT`, `SUBMITTED`, `PENDING_CANCEL`).
    #[error("{0} is a local-only state and cannot be a broker observation")]
    NotABrokerState(&'static str),

    /// A broker observation is missing the broker's own order id.
    #[error("a broker observation requires the broker order id")]
    MissingBrokerOrderId,

    /// [`BrokerTermination`] was supplied without `CANCELLED`, or `CANCELLED`
    /// arrived without saying who ended the order.
    #[error("CANCELLED must carry exactly one termination source")]
    TerminationMismatch,

    /// The broker reported `FILLED` with nothing filled, or with a remainder.
    #[error("a FILLED observation requires a positive fill and no remainder")]
    MalformedFilledObservation,

    /// The same instrument appeared twice in one holdings input. Picking one
    /// silently would make the quantity comparison meaningless.
    #[error("instrument {0} appears more than once in {1}")]
    DuplicateInstrument(String, &'static str),

    /// Integer overflow while adding or subtracting quantities.
    #[error("{0} overflowed")]
    Overflow(&'static str),

    /// A `stock-domain` constructor refused the value.
    #[error(transparent)]
    Domain(#[from] DomainError),
}

// ── vocabulary ───────────────────────────────────────────────────────────────

/// Who ended an order the broker reports as `CANCELLED`.
///
/// The ten-word [`OrderState`] vocabulary has no `EXPIRED`, so a session expiry
/// and a cancel land on the same state. They are not the same event: an expiry
/// from a resting order is routine, a cancel we never requested is a surprise
/// that must not be applied silently. This enum keeps that difference on the
/// observation instead of inventing an eleventh order state.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum BrokerTermination {
    /// The broker says the order was cancelled.
    CancelReported,
    /// The broker or exchange says the session ended the order.
    ExpiryReported,
}

impl BrokerTermination {
    /// Every variant, in declaration order.
    pub const ALL: [BrokerTermination; 2] = [
        BrokerTermination::CancelReported,
        BrokerTermination::ExpiryReported,
    ];

    /// Stable uppercase code.
    pub const fn as_str(self) -> &'static str {
        match self {
            BrokerTermination::CancelReported => "CANCEL_REPORTED",
            BrokerTermination::ExpiryReported => "EXPIRY_REPORTED",
        }
    }
}

/// Why expected and observed disagree.
///
/// Ported name-for-name from the Python `MismatchCause`, minus its `NONE`
/// (absence is `Option::None` here) and plus the four causes the Python version
/// had no row for (`BROKER_AHEAD_STATE`, `IDENTITY_MISMATCH`,
/// `ORDER_SIZE_MISMATCH`, `FILLS_ON_REJECTED`).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MismatchCause {
    /// The broker filled more than we had booked.
    BrokerAheadFill,
    /// The broker advanced the order's state with no new fill (an ack).
    BrokerAheadState,
    /// The broker reached a terminal fate we had not booked.
    BrokerTerminal,
    /// The broker filled the order in full.
    BrokerFilled,
    /// We booked more fills than the broker reports. Phantom inventory.
    LocalAheadOfBroker,
    /// The broker filled more than the order's size.
    QtyOverOrder,
    /// We believe the order is live; the broker has no record of it.
    MissingAtBroker,
    /// The broker reports an order we never registered.
    OrphanAtBroker,
    /// No legal transition explains the pair of states.
    StatusContradiction,
    /// Our record is terminal and sealed, and the broker disagrees with it.
    TerminalContradiction,
    /// A fill would have to be booked at a price the broker did not supply.
    PriceUnavailable,
    /// The broker itself reports an indeterminate state.
    BrokerUnknown,
    /// Our record is already `UNKNOWN_RECOVERY`.
    AwaitingResolution,
    /// The two sides describe different instruments, sides or intents.
    IdentityMismatch,
    /// The broker's working order is a different size from ours.
    OrderSizeMismatch,
    /// The broker rejected an order it also reports fills for.
    FillsOnRejected,
}

impl MismatchCause {
    /// Stable uppercase code, matching the Python `MismatchCause` value where
    /// one exists.
    pub const fn as_str(self) -> &'static str {
        match self {
            MismatchCause::BrokerAheadFill => "BROKER_AHEAD_FILL",
            MismatchCause::BrokerAheadState => "BROKER_AHEAD_STATE",
            MismatchCause::BrokerTerminal => "BROKER_TERMINAL",
            MismatchCause::BrokerFilled => "BROKER_FILLED",
            MismatchCause::LocalAheadOfBroker => "LOCAL_AHEAD_OF_BROKER",
            MismatchCause::QtyOverOrder => "QTY_OVER_ORDER",
            MismatchCause::MissingAtBroker => "MISSING_AT_BROKER",
            MismatchCause::OrphanAtBroker => "ORPHAN_AT_BROKER",
            MismatchCause::StatusContradiction => "STATUS_CONTRADICTION",
            MismatchCause::TerminalContradiction => "TERMINAL_CONTRADICTION",
            MismatchCause::PriceUnavailable => "PRICE_UNAVAILABLE",
            MismatchCause::BrokerUnknown => "BROKER_UNKNOWN",
            MismatchCause::AwaitingResolution => "AWAITING_RESOLUTION",
            MismatchCause::IdentityMismatch => "IDENTITY_MISMATCH",
            MismatchCause::OrderSizeMismatch => "ORDER_SIZE_MISMATCH",
            MismatchCause::FillsOnRejected => "FILLS_ON_REJECTED",
        }
    }
}

/// The kind of one [`ReconcileAction`], without its payload.
///
/// It exists so that "no reconciliation action ever talks to a broker" can be
/// asserted over the whole vocabulary rather than over the branches a test
/// happens to reach.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ReconcileActionKind {
    /// Book the fill quantity the broker reports and we had not.
    RecordFill,
    /// Move our record to the state the broker observed.
    ApplyObserved,
    /// Move our record to `UNKNOWN_RECOVERY`: broker truth is not available.
    MarkUnknownRecovery,
    /// Leave `UNKNOWN_RECOVERY` for a broker-confirmed fate.
    Resolve,
    /// Block new risk on this instrument.
    Freeze,
    /// Hand the case to a human.
    Escalate,
    /// Protective exit stays permitted for this position.
    Protect,
    /// Ownership may only be assigned by an explicit `HumanCommand`.
    AwaitHumanAttribution,
}

impl ReconcileActionKind {
    /// Every variant, in declaration order.
    pub const ALL: [ReconcileActionKind; 8] = [
        ReconcileActionKind::RecordFill,
        ReconcileActionKind::ApplyObserved,
        ReconcileActionKind::MarkUnknownRecovery,
        ReconcileActionKind::Resolve,
        ReconcileActionKind::Freeze,
        ReconcileActionKind::Escalate,
        ReconcileActionKind::Protect,
        ReconcileActionKind::AwaitHumanAttribution,
    ];

    /// Stable uppercase code.
    pub const fn as_str(self) -> &'static str {
        match self {
            ReconcileActionKind::RecordFill => "RECORD_FILL",
            ReconcileActionKind::ApplyObserved => "APPLY_OBSERVED",
            ReconcileActionKind::MarkUnknownRecovery => "MARK_UNKNOWN_RECOVERY",
            ReconcileActionKind::Resolve => "RESOLVE",
            ReconcileActionKind::Freeze => "FREEZE",
            ReconcileActionKind::Escalate => "ESCALATE",
            ReconcileActionKind::Protect => "PROTECT",
            ReconcileActionKind::AwaitHumanAttribution => "AWAIT_HUMAN_ATTRIBUTION",
        }
    }

    /// Whether applying this action sends an order to a broker.
    ///
    /// It is `false` for every variant, and the match is exhaustive on purpose:
    /// adding a submitting action would have to be written down here, in the
    /// one place `STRATEGY.md` §14's "no re-firing" rule is checked.
    pub const fn submits_to_broker(self) -> bool {
        match self {
            ReconcileActionKind::RecordFill
            | ReconcileActionKind::ApplyObserved
            | ReconcileActionKind::MarkUnknownRecovery
            | ReconcileActionKind::Resolve
            | ReconcileActionKind::Freeze
            | ReconcileActionKind::Escalate
            | ReconcileActionKind::Protect
            | ReconcileActionKind::AwaitHumanAttribution => false,
        }
    }
}

/// One step of a reconciliation plan. Every step is local bookkeeping or a
/// safety gate; none of them contacts a broker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReconcileAction {
    /// Book `qty` more filled units at `price`, the amount the broker reports
    /// beyond what we had. Never a negative or fabricated fill: a fill the
    /// broker cannot price is [`MismatchCause::PriceUnavailable`] instead.
    RecordFill {
        /// Additional filled units.
        qty: Qty,
        /// Price the broker reported for them.
        price: Price,
    },
    /// Move our record to `state`, the state the broker observed. Only emitted
    /// when [`OrderState::can_transition`] allows it.
    ApplyObserved {
        /// The broker-observed state.
        state: OrderState,
    },
    /// Move our record to [`OrderState::UnknownRecovery`]; new risk stops until
    /// a later pass resolves it.
    MarkUnknownRecovery,
    /// Leave [`OrderState::UnknownRecovery`] for the broker-confirmed fate.
    Resolve {
        /// The fate the broker confirmed.
        observed: OrderState,
    },
    /// Block new entries on this instrument.
    Freeze,
    /// Escalate to a human; automation will not resolve this pair.
    Escalate,
    /// Protective exits remain allowed even while frozen
    /// (`STRATEGY.md` §14 `UNKNOWN_RECONCILED`: block new entries, allow
    /// protective liquidation).
    Protect,
    /// Ownership is unknown and may only be set by an explicit `HumanCommand`
    /// (`IMP-40` §18). There is no automatic-attribution action.
    AwaitHumanAttribution,
}

impl ReconcileAction {
    /// This action's kind.
    pub const fn kind(&self) -> ReconcileActionKind {
        match self {
            ReconcileAction::RecordFill { .. } => ReconcileActionKind::RecordFill,
            ReconcileAction::ApplyObserved { .. } => ReconcileActionKind::ApplyObserved,
            ReconcileAction::MarkUnknownRecovery => ReconcileActionKind::MarkUnknownRecovery,
            ReconcileAction::Resolve { .. } => ReconcileActionKind::Resolve,
            ReconcileAction::Freeze => ReconcileActionKind::Freeze,
            ReconcileAction::Escalate => ReconcileActionKind::Escalate,
            ReconcileAction::Protect => ReconcileActionKind::Protect,
            ReconcileAction::AwaitHumanAttribution => ReconcileActionKind::AwaitHumanAttribution,
        }
    }
}

// ── inputs ───────────────────────────────────────────────────────────────────

/// Who an order belongs to, on either side of the comparison.
///
/// `intent_id` is `None` on a broker observation (the broker does not know our
/// intents) and on nothing else; `order_id` is `None` while a submission is in
/// flight and we have no broker id yet. The intent id is
/// [`crate::netting::IntentId`], the same attribution key the netter and the
/// fill-allocation ledger quote — reconciliation does not invent its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderKey {
    intent_id: Option<IntentId>,
    order_id: Option<OrderId>,
    instrument: InstrumentId,
    side: Side,
}

impl OrderKey {
    /// Builds a key. The blank-id invariant lives in [`IntentId`] and
    /// [`OrderId`], so there is nothing left to check here.
    pub const fn new(
        intent_id: Option<IntentId>,
        order_id: Option<OrderId>,
        instrument: InstrumentId,
        side: Side,
    ) -> OrderKey {
        OrderKey {
            intent_id,
            order_id,
            instrument,
            side,
        }
    }

    /// Intent this order came from, when the side knows it.
    pub const fn intent_id(&self) -> Option<&IntentId> {
        self.intent_id.as_ref()
    }

    /// Broker order id, when one exists.
    pub const fn order_id(&self) -> Option<&OrderId> {
        self.order_id.as_ref()
    }

    /// Instrument.
    pub const fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// Buy or sell.
    pub const fn side(&self) -> Side {
        self.side
    }
}

/// Filled and still-working quantities, in whole units.
///
/// Both are stored rather than one being derived: `STRATEGY.md` §14 requires
/// the remaining reservation to be persisted per order, and the same shape is
/// what [`stock_position::OrderProgress`] keeps.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct FillProgress {
    cumulative_filled: Qty,
    remaining: Qty,
}

impl FillProgress {
    /// Rejects fractional or negative quantities, and an order size that
    /// overflows.
    pub fn new(cumulative_filled: Qty, remaining: Qty) -> Result<FillProgress, ReconcileError> {
        whole_units("cumulative_filled", cumulative_filled)?;
        whole_units("remaining", remaining)?;
        cumulative_filled
            .raw()
            .checked_add(remaining.raw())
            .ok_or(ReconcileError::Overflow("order_qty"))?;
        Ok(FillProgress {
            cumulative_filled,
            remaining,
        })
    }

    /// Units filled so far.
    pub const fn cumulative_filled(self) -> Qty {
        self.cumulative_filled
    }

    /// Units still working.
    pub const fn remaining(self) -> Qty {
        self.remaining
    }

    /// `cumulative_filled + remaining`, the size of the order as this side sees
    /// it. Checked in [`FillProgress::new`], so the addition cannot overflow.
    pub const fn order_qty_raw(self) -> i64 {
        self.cumulative_filled.raw() + self.remaining.raw()
    }
}

/// What our ledger expects one order to be — the `EXPECTED_STATE` of
/// `STRATEGY.md` §14.
///
/// This is a read-only view, not the order record itself: the execution
/// `OrderRecord` converts into it, so the reconciler cannot mutate an order and
/// cannot depend on the record's internals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectedOrder {
    key: OrderKey,
    state: OrderState,
    progress: FillProgress,
    revision: u32,
    expected_at_ns: i64,
}

impl ExpectedOrder {
    /// Builds the expected view. An expected order must name its intent.
    pub fn new(
        key: OrderKey,
        state: OrderState,
        progress: FillProgress,
        revision: u32,
        expected_at_ns: i64,
    ) -> Result<ExpectedOrder, ReconcileError> {
        if key.intent_id().is_none() {
            return Err(ReconcileError::MissingIntentId);
        }
        Ok(ExpectedOrder {
            key,
            state,
            progress,
            revision,
            expected_at_ns,
        })
    }

    /// Identity.
    pub const fn key(&self) -> &OrderKey {
        &self.key
    }

    /// State our ledger holds.
    pub const fn state(&self) -> OrderState {
        self.state
    }

    /// Filled and remaining quantities.
    pub const fn progress(&self) -> FillProgress {
        self.progress
    }

    /// Intent revision this order was submitted under.
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// When our record last moved (ns since the unix epoch).
    pub const fn expected_at_ns(&self) -> i64 {
        self.expected_at_ns
    }
}

/// What the broker reports for one order — the `BROKER_OBSERVED_STATE` of
/// `STRATEGY.md` §14.
///
/// `state_code` is already translated into the V3 vocabulary by the broker
/// adapter, which owns the venue-specific table. A broker `EXPIRED` arrives as
/// [`OrderState::Cancelled`] plus [`BrokerTermination::ExpiryReported`], and a
/// broker's own "indeterminate" arrives as [`OrderState::UnknownRecovery`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerOrderView {
    key: OrderKey,
    state_code: OrderState,
    termination: Option<BrokerTermination>,
    progress: FillProgress,
    avg_fill_price: Option<Price>,
    observed_at: Pit4,
}

impl BrokerOrderView {
    /// Builds an observation, refusing everything the broker cannot mean:
    /// a local-only state, a missing broker order id, `FILLED` with nothing
    /// filled or with a remainder, `CANCELLED` without a termination source (or
    /// a termination source on anything else), and a non-positive price.
    pub fn new(
        key: OrderKey,
        state_code: OrderState,
        termination: Option<BrokerTermination>,
        progress: FillProgress,
        avg_fill_price: Option<Price>,
        observed_at: Pit4,
    ) -> Result<BrokerOrderView, ReconcileError> {
        if key.order_id().is_none() {
            return Err(ReconcileError::MissingBrokerOrderId);
        }
        match state_code {
            OrderState::Ack
            | OrderState::Partial
            | OrderState::Filled
            | OrderState::Cancelled
            | OrderState::Rejected
            | OrderState::UnknownRecovery => {}
            OrderState::Intent
            | OrderState::Preflight
            | OrderState::Submitted
            | OrderState::PendingCancel => {
                return Err(ReconcileError::NotABrokerState(state_code.code()));
            }
        }
        if (state_code == OrderState::Cancelled) != termination.is_some() {
            return Err(ReconcileError::TerminationMismatch);
        }
        if state_code == OrderState::Filled
            && (progress.cumulative_filled().raw() < 1 || progress.remaining().raw() != 0)
        {
            return Err(ReconcileError::MalformedFilledObservation);
        }
        if let Some(price) = avg_fill_price
            && price.raw() <= 0
        {
            return Err(ReconcileError::NonPositivePrice("avg_fill_price"));
        }
        Ok(BrokerOrderView {
            key,
            state_code,
            termination,
            progress,
            avg_fill_price,
            observed_at,
        })
    }

    /// Identity as the broker reports it.
    pub const fn key(&self) -> &OrderKey {
        &self.key
    }

    /// Broker state, already mapped into the V3 vocabulary.
    pub const fn state_code(&self) -> OrderState {
        self.state_code
    }

    /// Who ended the order, when it is `CANCELLED`.
    pub const fn termination(&self) -> Option<BrokerTermination> {
        self.termination
    }

    /// Filled and remaining quantities as the broker reports them.
    pub const fn progress(&self) -> FillProgress {
        self.progress
    }

    /// Average fill price, `None` when the broker supplies none. A missing
    /// price is never replaced with a guess.
    pub const fn avg_fill_price(&self) -> Option<Price> {
        self.avg_fill_price
    }

    /// PIT of the snapshot this observation came from.
    pub const fn observed_at(&self) -> Pit4 {
        self.observed_at
    }
}

/// How long, and how many broker queries, an order may stay unlisted before
/// "the broker has not listed it yet" becomes "the broker disagrees with us".
///
/// This is the only place in the module where a clock changes a verdict, and it
/// can only ever make the verdict *stricter* over time: an exhausted budget
/// turns [`ReconcileState::Recovering`] into
/// [`ReconcileState::DivergedUnknown`], never the other way round.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct LagBudget {
    /// Clock of this reconciliation pass (ns since the unix epoch), injected by
    /// the caller — this module never reads a clock.
    pub now_ns: i64,
    /// Broker queries already spent looking for this order.
    pub query_attempts: u32,
    /// Queries allowed before an unlisted order counts as diverged.
    pub max_query_attempts: u32,
    /// How long after our last local update an order may stay unlisted.
    pub max_missing_lag_ns: i64,
}

impl LagBudget {
    /// Whether another broker query is still owed for an order last moved at
    /// `expected_at_ns`.
    pub const fn allows_another_query(self, expected_at_ns: i64) -> bool {
        if self.query_attempts >= self.max_query_attempts {
            return false;
        }
        let elapsed = self.now_ns.saturating_sub(expected_at_ns);
        elapsed <= self.max_missing_lag_ns
    }
}

// ── outputs ──────────────────────────────────────────────────────────────────

/// What the classifier looked at, kept beside the verdict so a reconciliation
/// log entry can be re-read without re-running the pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconcileEvidence {
    /// Intent id, when our side knows it.
    pub intent_id: Option<IntentId>,
    /// Broker order id, when either side knows it.
    pub order_id: Option<OrderId>,
    /// Instrument the verdict applies to.
    pub instrument: InstrumentId,
    /// State our ledger held.
    pub expected_state: Option<OrderState>,
    /// State the broker reported.
    pub observed_state: Option<OrderState>,
    /// Units we had booked. `None` when we have no record of the order — the
    /// absence of a number, never a fabricated zero.
    pub expected_cumulative: Option<Qty>,
    /// Units the broker reports. `None` when the broker has no record.
    pub observed_cumulative: Option<Qty>,
    /// PIT of the broker snapshot, when there was one.
    pub observed_at: Option<Pit4>,
    /// One human-readable line. Never parsed; the codes carry the meaning.
    pub detail: String,
}

/// The verdict for one order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconcileFinding {
    /// Agreement state (`stock-domain` vocabulary).
    pub state: ReconcileState,
    /// Why, when there is a disagreement.
    pub cause: Option<MismatchCause>,
    /// Ordered plan. Empty when nothing should change.
    pub actions: Vec<ReconcileAction>,
    /// What was compared.
    pub evidence: ReconcileEvidence,
}

impl ReconcileFinding {
    /// Whether this finding must stop new risk on its instrument.
    pub fn blocks_new_entry(&self) -> bool {
        self.actions.contains(&ReconcileAction::Freeze)
    }
}

// ── the order classifier ─────────────────────────────────────────────────────

/// Compares one expected order against one broker observation.
///
/// Pure: no clock, no I/O, no mutation. `expected` is `None` for an order the
/// broker reports and we do not track (the order-level orphan), `observed` is
/// `None` for an order the broker does not list.
///
/// The branch order is fixed and matters. Contradiction guards (identity, order
/// size, over-fill, lost fills, broker-side unknown) run **before** anything
/// that would advance our record, so a resolve or a catch-up can never be
/// emitted on top of an unexplained disagreement. This is the one ordering
/// change from the Python original, which classified a local `UNKNOWN` first
/// because its answer there was always "halt".
pub fn classify(
    expected: Option<&ExpectedOrder>,
    observed: Option<&BrokerOrderView>,
    lag_budget: LagBudget,
) -> Result<ReconcileFinding, ReconcileError> {
    match (expected, observed) {
        (None, None) => Err(ReconcileError::NoInput),
        (None, Some(broker)) => orphan_order(broker),
        (Some(local), None) => missing_at_broker(local, lag_budget),
        (Some(local), Some(broker)) => both_present(local, broker),
    }
}

/// The broker reports an order we never registered (`IMP-40` §18). Ownership is
/// not guessed: the plan freezes new risk and waits for a `HumanCommand`.
fn orphan_order(broker: &BrokerOrderView) -> Result<ReconcileFinding, ReconcileError> {
    let evidence = ReconcileEvidence {
        intent_id: None,
        order_id: broker.key().order_id().cloned(),
        instrument: broker.key().instrument().clone(),
        expected_state: None,
        observed_state: Some(broker.state_code()),
        expected_cumulative: None,
        observed_cumulative: Some(broker.progress().cumulative_filled()),
        observed_at: Some(broker.observed_at()),
        detail: format!(
            "broker reports untracked order in {}",
            broker.state_code().code()
        ),
    };
    Ok(ReconcileFinding {
        state: ReconcileState::DivergedKnown,
        cause: Some(MismatchCause::OrphanAtBroker),
        actions: vec![
            ReconcileAction::Freeze,
            ReconcileAction::AwaitHumanAttribution,
        ],
        evidence,
    })
}

/// The broker has no record of an order we hold.
fn missing_at_broker(
    local: &ExpectedOrder,
    budget: LagBudget,
) -> Result<ReconcileFinding, ReconcileError> {
    let state = local.state();
    if state.is_terminal() || state == OrderState::Intent || state == OrderState::Preflight {
        return Ok(finding_for(
            local,
            None,
            ReconcileState::Matched,
            None,
            Vec::new(),
            "no broker record; local is terminal or pre-submission (benign)".to_string(),
        ));
    }
    if budget.allows_another_query(local.expected_at_ns()) {
        return Ok(finding_for(
            local,
            None,
            ReconcileState::Recovering,
            Some(MismatchCause::MissingAtBroker),
            vec![ReconcileAction::Freeze],
            format!(
                "local {} not listed at broker; query {} of {} still owed",
                state.code(),
                budget.query_attempts.saturating_add(1),
                budget.max_query_attempts
            ),
        ));
    }
    Ok(finding_for(
        local,
        None,
        ReconcileState::DivergedUnknown,
        Some(MismatchCause::MissingAtBroker),
        halt_actions(Some(local)),
        format!("local {} but broker has no record", state.code()),
    ))
}

/// Both sides present. Mirrors the Python `classify` body, with the branch
/// order documented on [`classify`].
fn both_present(
    local: &ExpectedOrder,
    broker: &BrokerOrderView,
) -> Result<ReconcileFinding, ReconcileError> {
    let expected_state = local.state();
    let observed_state = broker.state_code();
    let booked = local.progress().cumulative_filled().raw();
    let reported = broker.progress().cumulative_filled().raw();
    let order_qty = local.progress().order_qty_raw();

    // 0. identity. Two different instruments or sides are not the same order,
    //    and nothing about them may be applied to each other.
    if local.key().instrument() != broker.key().instrument()
        || local.key().side() != broker.key().side()
        || (local.key().order_id().is_some()
            && broker.key().order_id().is_some()
            && local.key().order_id() != broker.key().order_id())
    {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedUnknown,
            Some(MismatchCause::IdentityMismatch),
            halt_actions(Some(local)),
            "expected and observed describe different orders".to_string(),
        ));
    }

    // 1. the broker filled more than the order's size.
    if reported > order_qty {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedUnknown,
            Some(MismatchCause::QtyOverOrder),
            halt_actions(Some(local)),
            format!("broker filled {reported} > ordered {order_qty}"),
        ));
    }

    // 2. phantom inventory: we booked fills the broker does not report. Never
    //    "un-fill" — halt.
    if reported < booked {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedUnknown,
            Some(MismatchCause::LocalAheadOfBroker),
            halt_actions(Some(local)),
            format!("local booked {booked} > broker filled {reported}"),
        ));
    }

    // 3. the broker itself does not know. Catching up to an unknown is not
    //    catching up.
    if observed_state == OrderState::UnknownRecovery {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedUnknown,
            Some(MismatchCause::BrokerUnknown),
            halt_actions(Some(local)),
            "broker reports an indeterminate state".to_string(),
        ));
    }

    let delta = reported
        .checked_sub(booked)
        .ok_or(ReconcileError::Overflow("fill_delta"))?;

    // 4. our record is already in recovery: reconciliation is its only exit
    //    (`IMP-40` §11).
    if expected_state == OrderState::UnknownRecovery {
        return resolve_recovery(local, broker, delta);
    }

    match observed_state {
        OrderState::Ack | OrderState::Partial => broker_working(local, broker, delta),
        OrderState::Filled => broker_filled(local, broker, delta),
        OrderState::Cancelled => broker_cancelled(local, broker, delta),
        OrderState::Rejected => broker_rejected(local, broker),
        // Guarded by `BrokerOrderView::new` and by branch 3 above.
        OrderState::Intent
        | OrderState::Preflight
        | OrderState::Submitted
        | OrderState::PendingCancel
        | OrderState::UnknownRecovery => Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::ManualInterventionRequired,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!("unhandled broker state {}", observed_state.code()),
        )),
    }
}

/// `UNKNOWN_RECOVERY` facing a concrete broker fate.
fn resolve_recovery(
    local: &ExpectedOrder,
    broker: &BrokerOrderView,
    delta: i64,
) -> Result<ReconcileFinding, ReconcileError> {
    let target = broker.state_code();
    if let Some(detail) = terminal_shape_conflict(local, broker) {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            detail,
        ));
    }
    if !OrderState::UnknownRecovery.can_transition(target) {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::ManualInterventionRequired,
            Some(MismatchCause::AwaitingResolution),
            halt_actions(Some(local)),
            format!("cannot resolve UNKNOWN_RECOVERY to {}", target.code()),
        ));
    }
    let mut actions = Vec::new();
    if delta > 0 {
        match broker.avg_fill_price() {
            None => {
                return Ok(finding_for(
                    local,
                    Some(broker),
                    ReconcileState::DivergedKnown,
                    Some(MismatchCause::PriceUnavailable),
                    halt_actions(Some(local)),
                    format!("resolve needs +{delta} fill and the broker gave no price"),
                ));
            }
            Some(price) => actions.push(ReconcileAction::RecordFill {
                qty: whole(delta)?,
                price,
            }),
        }
    }
    actions.push(ReconcileAction::Resolve { observed: target });
    Ok(finding_for(
        local,
        Some(broker),
        ReconcileState::Recovering,
        Some(MismatchCause::AwaitingResolution),
        actions,
        format!("resolving UNKNOWN_RECOVERY with broker {}", target.code()),
    ))
}

/// The broker still has the order working (`ACK` / `PARTIAL`).
fn broker_working(
    local: &ExpectedOrder,
    broker: &BrokerOrderView,
    delta: i64,
) -> Result<ReconcileFinding, ReconcileError> {
    let expected_state = local.state();
    let observed_state = broker.state_code();

    if expected_state.is_terminal() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!(
                "local terminal {} but broker still working ({})",
                expected_state.code(),
                observed_state.code()
            ),
        ));
    }
    if expected_state == OrderState::Intent || expected_state == OrderState::Preflight {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!(
                "local {} was never submitted but broker is working it",
                expected_state.code()
            ),
        ));
    }
    // A working order the broker sizes differently from us is not our order's
    // twin; applying its fills would book quantity we never ordered.
    if broker.progress().order_qty_raw() != local.progress().order_qty_raw() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::OrderSizeMismatch),
            halt_actions(Some(local)),
            format!(
                "broker order size {} != local {}",
                broker.progress().order_qty_raw(),
                local.progress().order_qty_raw()
            ),
        ));
    }
    if delta > 0 && broker.avg_fill_price().is_none() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::PriceUnavailable),
            halt_actions(Some(local)),
            format!("broker shows +{delta} fill with no price"),
        ));
    }

    let mut actions = Vec::new();
    let mut cause = None;
    if delta > 0 {
        if !expected_state.can_transition(OrderState::Partial)
            && !expected_state.can_transition(OrderState::Filled)
        {
            return Ok(finding_for(
                local,
                Some(broker),
                ReconcileState::DivergedKnown,
                Some(MismatchCause::StatusContradiction),
                halt_actions(Some(local)),
                format!("+{delta} fill is not legal from {}", expected_state.code()),
            ));
        }
        match broker.avg_fill_price() {
            None => return Err(ReconcileError::NonPositivePrice("avg_fill_price")),
            Some(price) => actions.push(ReconcileAction::RecordFill {
                qty: whole(delta)?,
                price,
            }),
        }
        cause = Some(MismatchCause::BrokerAheadFill);
    } else if expected_state != observed_state && expected_state != OrderState::PendingCancel {
        // A state-only advance, e.g. SUBMITTED -> ACK. A cancel in flight is
        // deliberately excluded: the broker reporting the order as working is
        // not the broker refusing our cancel, and silence is not a refusal
        // (`stock_domain::execution::OrderState` docs).
        if !expected_state.can_transition(observed_state) {
            return Ok(finding_for(
                local,
                Some(broker),
                ReconcileState::DivergedKnown,
                Some(MismatchCause::StatusContradiction),
                halt_actions(Some(local)),
                format!(
                    "no legal transition {} -> {}",
                    expected_state.code(),
                    observed_state.code()
                ),
            ));
        }
        actions.push(ReconcileAction::ApplyObserved {
            state: observed_state,
        });
        cause = Some(MismatchCause::BrokerAheadState);
    }

    if actions.is_empty() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::Matched,
            None,
            Vec::new(),
            format!(
                "both working at {}",
                local.progress().cumulative_filled().raw()
            ),
        ));
    }
    let detail = match cause {
        Some(MismatchCause::BrokerAheadFill) => format!("catching up +{delta} fill"),
        _ => format!("catching up to broker {}", observed_state.code()),
    };
    Ok(finding_for(
        local,
        Some(broker),
        ReconcileState::Lagging,
        cause,
        actions,
        detail,
    ))
}

/// The broker reports the order fully filled.
fn broker_filled(
    local: &ExpectedOrder,
    broker: &BrokerOrderView,
    delta: i64,
) -> Result<ReconcileFinding, ReconcileError> {
    let expected_state = local.state();
    if let Some(detail) = terminal_shape_conflict(local, broker) {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            detail,
        ));
    }
    if expected_state == OrderState::Filled {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::Matched,
            None,
            Vec::new(),
            format!("both filled {}", local.progress().order_qty_raw()),
        ));
    }
    if expected_state.is_terminal() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::ManualInterventionRequired,
            Some(MismatchCause::TerminalContradiction),
            halt_actions(Some(local)),
            format!("local terminal {} but broker FILLED", expected_state.code()),
        ));
    }
    if expected_state == OrderState::Intent || expected_state == OrderState::Preflight {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!(
                "local {} was never submitted but broker FILLED",
                expected_state.code()
            ),
        ));
    }
    if !expected_state.can_transition(OrderState::Filled) {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!("no legal transition {} -> FILLED", expected_state.code()),
        ));
    }
    let actions = if delta > 0 {
        match broker.avg_fill_price() {
            None => {
                return Ok(finding_for(
                    local,
                    Some(broker),
                    ReconcileState::DivergedKnown,
                    Some(MismatchCause::PriceUnavailable),
                    halt_actions(Some(local)),
                    format!("broker FILLED needs +{delta} fill with no price"),
                ));
            }
            Some(price) => vec![ReconcileAction::RecordFill {
                qty: whole(delta)?,
                price,
            }],
        }
    } else {
        // Everything is already booked; only the state lags.
        vec![ReconcileAction::ApplyObserved {
            state: OrderState::Filled,
        }]
    };
    Ok(finding_for(
        local,
        Some(broker),
        ReconcileState::Lagging,
        Some(MismatchCause::BrokerFilled),
        actions,
        format!("catching up to FILLED (+{delta})"),
    ))
}

/// The broker reports the order cancelled or expired.
fn broker_cancelled(
    local: &ExpectedOrder,
    broker: &BrokerOrderView,
    delta: i64,
) -> Result<ReconcileFinding, ReconcileError> {
    let expected_state = local.state();
    if expected_state == OrderState::Cancelled {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::Matched,
            None,
            Vec::new(),
            "both cancelled".to_string(),
        ));
    }
    if expected_state.is_terminal() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::ManualInterventionRequired,
            Some(MismatchCause::TerminalContradiction),
            halt_actions(Some(local)),
            format!(
                "local terminal {} but broker CANCELLED",
                expected_state.code()
            ),
        ));
    }
    if let Some(detail) = terminal_shape_conflict(local, broker) {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            detail,
        ));
    }
    if expected_state == OrderState::Intent || expected_state == OrderState::Preflight {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!(
                "local {} was never submitted but broker CANCELLED",
                expected_state.code()
            ),
        ));
    }
    // Who ended it decides whether this is routine. A confirmed cancel is only
    // routine when we asked for one; a session expiry is routine from any
    // working state. This is the Python `_CONFIRM_CANCEL_LEGAL` /
    // `_EXPIRE_LEGAL` split, kept because `OrderState` has no `EXPIRED` word.
    match broker.termination() {
        None => return Err(ReconcileError::TerminationMismatch),
        Some(BrokerTermination::CancelReported) => {
            if expected_state != OrderState::PendingCancel {
                return Ok(finding_for(
                    local,
                    Some(broker),
                    ReconcileState::DivergedKnown,
                    Some(MismatchCause::StatusContradiction),
                    halt_actions(Some(local)),
                    format!(
                        "broker CANCELLED but local {} never requested a cancel",
                        expected_state.code()
                    ),
                ));
            }
        }
        Some(BrokerTermination::ExpiryReported) => {
            if !matches!(
                expected_state,
                OrderState::Submitted
                    | OrderState::Ack
                    | OrderState::Partial
                    | OrderState::PendingCancel
            ) {
                return Ok(finding_for(
                    local,
                    Some(broker),
                    ReconcileState::DivergedKnown,
                    Some(MismatchCause::StatusContradiction),
                    halt_actions(Some(local)),
                    format!(
                        "broker EXPIRED but local {} was not working",
                        expected_state.code()
                    ),
                ));
            }
        }
    }
    if !expected_state.can_transition(OrderState::Cancelled) {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!("no legal transition {} -> CANCELLED", expected_state.code()),
        ));
    }
    let mut actions = Vec::new();
    if delta > 0 {
        match broker.avg_fill_price() {
            None => {
                return Ok(finding_for(
                    local,
                    Some(broker),
                    ReconcileState::DivergedKnown,
                    Some(MismatchCause::PriceUnavailable),
                    halt_actions(Some(local)),
                    format!("cancel after +{delta} fill with no price"),
                ));
            }
            Some(price) => actions.push(ReconcileAction::RecordFill {
                qty: whole(delta)?,
                price,
            }),
        }
    }
    actions.push(ReconcileAction::ApplyObserved {
        state: OrderState::Cancelled,
    });
    Ok(finding_for(
        local,
        Some(broker),
        ReconcileState::Lagging,
        Some(MismatchCause::BrokerTerminal),
        actions,
        format!(
            "catching up to CANCELLED ({}, filled {})",
            broker.termination().map_or("", BrokerTermination::as_str),
            broker.progress().cumulative_filled().raw()
        ),
    ))
}

/// The broker rejected the order.
fn broker_rejected(
    local: &ExpectedOrder,
    broker: &BrokerOrderView,
) -> Result<ReconcileFinding, ReconcileError> {
    let expected_state = local.state();
    if expected_state == OrderState::Rejected {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::Matched,
            None,
            Vec::new(),
            "both rejected".to_string(),
        ));
    }
    if expected_state.is_terminal() {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::ManualInterventionRequired,
            Some(MismatchCause::TerminalContradiction),
            halt_actions(Some(local)),
            format!(
                "local terminal {} but broker REJECTED",
                expected_state.code()
            ),
        ));
    }
    // A rejection that also carries fills contradicts itself, and dropping
    // those fills to keep the rejection would lose inventory.
    if broker.progress().cumulative_filled().raw() > 0 {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedUnknown,
            Some(MismatchCause::FillsOnRejected),
            halt_actions(Some(local)),
            format!(
                "broker REJECTED but reports {} filled",
                broker.progress().cumulative_filled().raw()
            ),
        ));
    }
    // Only a submission in flight can come back rejected. A rejection arriving
    // for an acknowledged, working order is a surprise, not a catch-up.
    if expected_state != OrderState::Submitted {
        return Ok(finding_for(
            local,
            Some(broker),
            ReconcileState::DivergedKnown,
            Some(MismatchCause::StatusContradiction),
            halt_actions(Some(local)),
            format!("broker REJECTED but local {}", expected_state.code()),
        ));
    }
    Ok(finding_for(
        local,
        Some(broker),
        ReconcileState::Lagging,
        Some(MismatchCause::BrokerTerminal),
        vec![ReconcileAction::ApplyObserved {
            state: OrderState::Rejected,
        }],
        "catching up to REJECTED".to_string(),
    ))
}

/// Shape checks a terminal broker report must satisfy: `FILLED` means the whole
/// order filled, and a dead order cannot also be fully filled.
fn terminal_shape_conflict(local: &ExpectedOrder, broker: &BrokerOrderView) -> Option<String> {
    let reported = broker.progress().cumulative_filled().raw();
    let order_qty = local.progress().order_qty_raw();
    match broker.state_code() {
        OrderState::Filled if reported != order_qty => Some(format!(
            "broker FILLED at {reported} != ordered {order_qty}"
        )),
        OrderState::Cancelled if reported == order_qty && order_qty > 0 => {
            Some("broker reports the order both fully filled and ended".to_string())
        }
        _ => None,
    }
}

/// The plan for a disagreement nothing may auto-apply: put our record into
/// recovery when the transition table allows it, stop new risk, and escalate.
fn halt_actions(expected: Option<&ExpectedOrder>) -> Vec<ReconcileAction> {
    let mut actions = Vec::new();
    if let Some(local) = expected
        && local.state().can_transition(OrderState::UnknownRecovery)
    {
        actions.push(ReconcileAction::MarkUnknownRecovery);
    }
    actions.push(ReconcileAction::Freeze);
    actions.push(ReconcileAction::Escalate);
    actions
}

fn finding_for(
    local: &ExpectedOrder,
    broker: Option<&BrokerOrderView>,
    state: ReconcileState,
    cause: Option<MismatchCause>,
    actions: Vec<ReconcileAction>,
    detail: String,
) -> ReconcileFinding {
    ReconcileFinding {
        state,
        cause,
        actions,
        evidence: ReconcileEvidence {
            intent_id: local.key().intent_id().cloned(),
            order_id: local
                .key()
                .order_id()
                .or_else(|| broker.and_then(|b| b.key().order_id()))
                .cloned(),
            instrument: local.key().instrument().clone(),
            expected_state: Some(local.state()),
            observed_state: broker.map(BrokerOrderView::state_code),
            expected_cumulative: Some(local.progress().cumulative_filled()),
            observed_cumulative: broker.map(|b| b.progress().cumulative_filled()),
            observed_at: broker.map(BrokerOrderView::observed_at),
            detail,
        },
    }
}

// ── ownership / orphan holdings ──────────────────────────────────────────────

/// One open lot as our ledger holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalLot {
    instrument: InstrumentId,
    qty: Qty,
    owner_pin: PositionPin,
}

impl LocalLot {
    /// Rejects a fractional or negative quantity.
    pub fn new(
        instrument: InstrumentId,
        qty: Qty,
        owner_pin: PositionPin,
    ) -> Result<LocalLot, ReconcileError> {
        whole_units("local_lot.qty", qty)?;
        Ok(LocalLot {
            instrument,
            qty,
            owner_pin,
        })
    }

    /// Instrument held.
    pub const fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// Units held.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// The single strategy allowed to manage this lot.
    pub const fn owner_pin(&self) -> &PositionPin {
        &self.owner_pin
    }
}

/// One holding as the broker reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrokerHolding {
    instrument: InstrumentId,
    qty: Qty,
}

impl BrokerHolding {
    /// Rejects a fractional or negative quantity.
    pub fn new(instrument: InstrumentId, qty: Qty) -> Result<BrokerHolding, ReconcileError> {
        whole_units("broker_holding.qty", qty)?;
        Ok(BrokerHolding { instrument, qty })
    }

    /// Instrument held.
    pub const fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// Units the broker reports.
    pub const fn qty(&self) -> Qty {
        self.qty
    }
}

/// How a broker holding relates to our book.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum OwnershipStatus {
    /// We opened it and the quantities agree: it may be managed autonomously.
    BotOwned,
    /// We never opened it (`OrphanBrokerState`, `IMP-40` §18). Quarantined:
    /// no owner is assigned, no new entry, and no automatic exit either — the
    /// bot never liquidates a position it did not open.
    External,
    /// Ours, but the quantity cannot be reconciled
    /// (`STRATEGY.md` §14 `UNKNOWN_RECONCILED`): new entries are blocked and
    /// protective exits stay allowed.
    UnknownReconciled,
}

impl OwnershipStatus {
    /// Every variant, in declaration order.
    pub const ALL: [OwnershipStatus; 3] = [
        OwnershipStatus::BotOwned,
        OwnershipStatus::External,
        OwnershipStatus::UnknownReconciled,
    ];

    /// Stable uppercase code. `BOT_OWNED` and `EXTERNAL` match the Python
    /// `OwnershipStatus` values.
    pub const fn as_str(self) -> &'static str {
        match self {
            OwnershipStatus::BotOwned => "BOT_OWNED",
            OwnershipStatus::External => "EXTERNAL",
            OwnershipStatus::UnknownReconciled => "UNKNOWN_RECONCILED",
        }
    }

    /// Whether this status freezes new entries on its instrument.
    pub const fn blocks_new_entry(self) -> bool {
        match self {
            OwnershipStatus::BotOwned => false,
            OwnershipStatus::External | OwnershipStatus::UnknownReconciled => true,
        }
    }

    /// Whether the bot may run a protective exit on the position.
    ///
    /// `EXTERNAL` is `false`: an operator's manual holding is quarantined from
    /// the exit logic too, so a reconciliation pass can never liquidate it.
    pub const fn protective_exit_allowed(self) -> bool {
        match self {
            OwnershipStatus::BotOwned | OwnershipStatus::UnknownReconciled => true,
            OwnershipStatus::External => false,
        }
    }

    /// The recommended plan for this status.
    pub fn actions(self) -> Vec<ReconcileAction> {
        match self {
            OwnershipStatus::BotOwned => Vec::new(),
            OwnershipStatus::External => vec![
                ReconcileAction::Freeze,
                ReconcileAction::AwaitHumanAttribution,
            ],
            OwnershipStatus::UnknownReconciled => vec![
                ReconcileAction::Freeze,
                ReconcileAction::Protect,
                ReconcileAction::Escalate,
            ],
        }
    }
}

/// The verdict for one instrument's holding.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoldingOwnership {
    /// Instrument.
    pub instrument: InstrumentId,
    /// Units the broker reports (zero when the broker has no holding).
    pub broker_qty: Qty,
    /// Units our book holds (zero when we have no lot).
    pub local_qty: Qty,
    /// Classification.
    pub status: OwnershipStatus,
    /// The lot's owner. Always `None` for [`OwnershipStatus::External`]: there
    /// is no API in this module that assigns one, by design.
    pub owner: Option<PositionPin>,
    /// Recommended plan.
    pub actions: Vec<ReconcileAction>,
}

/// Classification of every holding, broker-side and book-side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnershipReport {
    /// One entry per instrument: broker holdings in input order, then our lots
    /// the broker does not report.
    pub holdings: Vec<HoldingOwnership>,
}

impl OwnershipReport {
    /// Instruments the bot never opened (the quarantine set).
    pub fn external(&self) -> Vec<&InstrumentId> {
        self.holdings
            .iter()
            .filter(|h| h.status == OwnershipStatus::External)
            .map(|h| &h.instrument)
            .collect()
    }

    /// Instruments new entries must be blocked on.
    pub fn blocked(&self) -> Vec<&InstrumentId> {
        self.holdings
            .iter()
            .filter(|h| h.status.blocks_new_entry())
            .map(|h| &h.instrument)
            .collect()
    }
}

/// Classifies broker holdings against our lots (`IMP-40` §18).
///
/// Ported from the Python `classify_holdings`, which answered bot-owned vs
/// external by symbol membership. Two things are added, both strictly more
/// conservative than the original:
///
/// * a quantity that disagrees with our lot is [`OwnershipStatus::UnknownReconciled`]
///   rather than plain bot-owned, so `STRATEGY.md` §14's "block new entries,
///   allow protective exits" applies;
/// * a lot the broker does not report at all is classified too, instead of
///   being invisible because the Python loop only walked broker rows.
///
/// A repeated instrument on either side is an error, not a silently dropped
/// row: the quantity comparison would otherwise be meaningless.
pub fn classify_holdings(
    local_lots: &[LocalLot],
    broker: &[BrokerHolding],
) -> Result<OwnershipReport, ReconcileError> {
    check_unique(local_lots.iter().map(LocalLot::instrument), "local_lots")?;
    check_unique(broker.iter().map(BrokerHolding::instrument), "broker")?;

    let zero = whole(0)?;
    let mut holdings = Vec::with_capacity(broker.len() + local_lots.len());

    for holding in broker {
        let lot = local_lots
            .iter()
            .find(|l| l.instrument() == holding.instrument());
        let (status, owner, local_qty) = match lot {
            None => (OwnershipStatus::External, None, zero),
            Some(lot) if lot.qty().raw() == holding.qty().raw() => (
                OwnershipStatus::BotOwned,
                Some(lot.owner_pin().clone()),
                lot.qty(),
            ),
            Some(lot) => (
                OwnershipStatus::UnknownReconciled,
                Some(lot.owner_pin().clone()),
                lot.qty(),
            ),
        };
        holdings.push(HoldingOwnership {
            instrument: holding.instrument().clone(),
            broker_qty: holding.qty(),
            local_qty,
            status,
            owner,
            actions: status.actions(),
        });
    }

    for lot in local_lots {
        if broker.iter().any(|h| h.instrument() == lot.instrument()) {
            continue;
        }
        holdings.push(HoldingOwnership {
            instrument: lot.instrument().clone(),
            broker_qty: zero,
            local_qty: lot.qty(),
            status: OwnershipStatus::UnknownReconciled,
            owner: Some(lot.owner_pin().clone()),
            actions: OwnershipStatus::UnknownReconciled.actions(),
        });
    }

    Ok(OwnershipReport { holdings })
}

// ── small helpers ────────────────────────────────────────────────────────────

/// A whole-unit quantity.
fn whole(raw: i64) -> Result<Qty, ReconcileError> {
    Ok(Qty::new(raw, 0)?)
}

fn whole_units(field: &'static str, qty: Qty) -> Result<(), ReconcileError> {
    if qty.scale() != 0 {
        return Err(ReconcileError::ScaleMismatch(field));
    }
    if qty.raw() < 0 {
        return Err(ReconcileError::NegativeQty(field));
    }
    Ok(())
}

fn check_unique<'a, I>(instruments: I, field: &'static str) -> Result<(), ReconcileError>
where
    I: Iterator<Item = &'a InstrumentId>,
{
    let mut seen: Vec<&InstrumentId> = Vec::new();
    for instrument in instruments {
        if seen.contains(&instrument) {
            return Err(ReconcileError::DuplicateInstrument(
                instrument.to_string(),
                field,
            ));
        }
        seen.push(instrument);
    }
    Ok(())
}
