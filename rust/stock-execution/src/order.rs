//! The order state machine (`STRATEGY.md` §14, `IMP-40` §9/§11/§13).
//!
//! ```text
//! INTENT -> PREFLIGHT -> SUBMITTED -> ACK -> PARTIAL
//!        -> FILLED | CANCELLED | REJECTED | UNKNOWN_RECOVERY
//! ```
//!
//! The vocabulary is [`stock_domain::execution::OrderState`] and its
//! [`OrderState::can_transition`] table — this module does not restate it, it
//! consumes it. Everything here is a pure transition: no broker client, no
//! filesystem, no clock (`IMP-CODE-RULES` §4).
//!
//! # The five rules that make this worth having
//!
//! 1. **Conservation.** Two equations hold after every transition and on every
//!    record read back from storage ([`OrderRecord::check`]):
//!    `cumulative_filled + remaining + cancelled == submitted_qty`, and
//!    `Σ fills + unattributed_filled == cumulative_filled` — every filled share
//!    is either named by a fill id or counted as an `UNKNOWN_RECONCILED` one,
//!    never neither. A fill larger than the remainder is
//!    [`ExecutionError::Conservation`] rather than an invented share.
//!    [`OrderRecord::pending_attribution`] is deliberately outside both
//!    equations — see rule 5.
//! 2. **A cancel request releases nothing.** `IMP-40` §13: sending a cancel for
//!    the unfilled 60 of a 100-share order does not free the 60. Only
//!    [`OrderEvent::CancelAck`], [`OrderEvent::Rejected`], a reconciled
//!    `CANCELLED`/`REJECTED` and a reconciliation whose `observed_cancelled`
//!    is larger than the one held ([`OrderEvent::ReconcileResolved`]) emit
//!    [`ExecutionEffect::ReleaseReservation`] — each of them a broker
//!    confirmation, never a local request.
//! 3. **A replayed fill moves nothing; a contradictory one reconciles.** A
//!    restart that re-reads the same broker tape lands on the same numbers, so
//!    a known `fill_id` restating the same facts is a quiet transition, not an
//!    error and not a second fill. The same `fill_id` saying something *else*
//!    is not a duplicate at all ([`crate::fill`], IN-0053): a working order is
//!    pushed to `UNKNOWN_RECOVERY` with a
//!    [`ExecutionEffect::RequestReconcile`] and nothing moves, and an order
//!    that cannot move is [`ExecutionError::FillConflict`].
//! 4. **`UNKNOWN_RECOVERY` is left only by reconciliation.** There is no path
//!    from it back to `SUBMITTED`; re-firing before broker truth is how
//!    duplicate live orders happen (`IMP-40` Acceptance: "UnknownRecovery blind
//!    retry 0").
//! 5. **A fill that arrives while shares are unattributed settles nothing
//!    until the broker says so.** Reconciliation absorbs the exposure it finds
//!    into `unattributed_filled` (IN-0024: broker truth first, then the local
//!    ledger catches up). A named fill arriving afterwards is either one of
//!    those already-counted shares reaching a reconnected stream late, or new
//!    quantity on top of them, and the message itself does not say which.
//!    Settling it regardless is how 60 broker shares became 80 local ones
//!    (`GPT-AUTO-CHECK-0007` P0). So it is held in
//!    [`OrderRecord::pending_attribution`], the order returns to
//!    `UNKNOWN_RECOVERY` carrying a [`ExecutionEffect::RequestReconcile`], and
//!    the next [`OrderEvent::ReconcileResolved`] decides. A cumulative that did
//!    not move re-attributes them ([`ExecutionEffect::AttributeFill`], no
//!    economic effect). A cumulative that *did* move is decided by the
//!    broker's own `counted_fill_ids` and never by quantity alone — equal
//!    quantities are not equal identities, and without that evidence the order
//!    stays in recovery (IN-0053: one event, one accounting; never a guessed
//!    offset).
//!
//! # What the structural checks are a witness against
//!
//! [`OrderRecord::check`] runs on every deserialization, so a record edited in
//! storage has to satisfy the same equations a record built by
//! [`reduce_order`] does. That catches every **single-field** edit of the fill
//! accounting: deleting a row from `fills`, inflating `unattributed_filled`,
//! repeating a `fill_id`, holding a fill that is also applied, or moving
//! `cumulative_filled` on its own. Each of those breaks
//! `Σ fills + unattributed_filled == cumulative_filled` and the record never
//! becomes an `OrderRecord` to replay into.
//!
//! It does **not** catch a *coordinated* rewrite that keeps the equation true.
//! Serializing a record whose 40 shares are named by `F-1`, clearing `fills`
//! and setting `unattributed_filled` to 40 still balances, and the record
//! reloads as 40 broker-confirmed shares whose fill identity has been erased
//! (`GPT-AUTO-CHECK-8c-0006` P1-4; the golden
//! `p1_8c0006_a_coordinated_rename_of_a_named_fill_into_witness_is_outside_this_crates_boundary`
//! fixes that this passes). No equation over the record's own fields can
//! distinguish it, because every quantity the equation reads was edited
//! together — and inventing a second quantity field would only add one more
//! field to edit in tandem.
//!
//! That boundary is deliberate: this crate is a pure state machine over the
//! snapshot it is handed, and an attacker who can rewrite that snapshot at rest
//! is outside its threat model. The independent witness lives one layer down —
//! the append-only `fills` ledger of `execution.sqlite`, which records each
//! named fill as its own row rather than as a field of a mutable snapshot. The
//! snapshot-against-ledger comparison on restart is therefore an acceptance
//! obligation of the `stock-execd` persistence layer (`plan/S8.md` D ④-c), not
//! a check this module can make (IN-0053).
//!
//! # Money
//!
//! Quantities are whole shares (`scale == 0`) and prices/money are
//! [`stock_domain::numeric::Fixed`] integers. The authoritative number for a
//! partially filled order is [`OrderRecord::filled_notional`] — an exact
//! integer `Σ qty × price`. [`OrderRecord::avg_fill_price`] is that quotient
//! rounded **up**, the same `ceil_div` convention
//! `stock_position::reduce_position` uses for a lot's `avg_price`, so the two
//! ledgers never disagree by a rounding rule. The legacy Python
//! `stockbot/execution/order_state_machine.py::_vwap` is an `f64` running mean
//! with no rounding rule at all; `IMP-CODE-RULES` §3 forbids an `f64` price, so
//! the exact integer notional replaces it and the displayed average is derived,
//! never accumulated.

use stock_domain::error::DomainError;
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_position::{FillId, OrderId, Side};

use crate::error::ExecutionError;
use crate::fill::{FillFacts, FillLedger, FillVerdict};
use crate::idempotency::IdempotencyKey;

// ── numeric helpers ──────────────────────────────────────────────────────────

/// Refuses a quantity that is not a whole number of shares.
fn whole_shares(field: &'static str, qty: Qty) -> Result<(), ExecutionError> {
    if qty.scale() != 0 {
        return Err(ExecutionError::ScaleMismatch(field));
    }
    Ok(())
}

/// Shares, always at `scale == 0`.
fn shares(raw: i64) -> Result<Qty, ExecutionError> {
    Ok(Qty::new(raw, 0)?)
}

/// `ceil(num / den)` for a positive denominator.
fn ceil_div(num: i64, den: i64) -> i64 {
    debug_assert!(den > 0);
    if num > 0 {
        (num + den - 1) / den
    } else {
        num / den
    }
}

/// `qty × price` as money on the price's grid — exact integer arithmetic.
fn notional_of(field: &'static str, qty: Qty, price: Price) -> Result<Money, ExecutionError> {
    whole_shares(field, qty)?;
    let raw = price
        .raw()
        .checked_mul(qty.raw())
        .ok_or(ExecutionError::Overflow(field))?;
    Ok(Money::new(raw, price.scale())?)
}

/// Builds an [`OrderId`], turning the `stock-position` refusal into this
/// crate's error rather than adding a second id vocabulary.
fn order_id(field: &'static str, raw: &str) -> Result<OrderId, ExecutionError> {
    OrderId::new(raw).map_err(|_| ExecutionError::invalid_field(field, "must not be blank"))
}

/// Maps the transition table's refusal onto the named edge.
fn advance(from: OrderState, to: OrderState) -> Result<OrderState, ExecutionError> {
    from.transition(to).map_err(|err| match err {
        DomainError::InvalidTransition => ExecutionError::illegal(from, to),
        other => ExecutionError::Domain(other),
    })
}

// ── vocabulary this crate owns ───────────────────────────────────────────────

/// Market or limit.
///
/// Declared here rather than reused: `stock-domain` carries only the Protobuf
/// `ipc::OrderKind`, and `IMP-CODE-RULES` §1 forbids a transport type as an
/// execution type. The `code()` strings match the wire enum's suffixes so the
/// two never drift apart in a log line.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum OrderKind {
    /// No limit price; the venue fills at whatever is there.
    #[serde(rename = "MARKET")]
    Market,
    /// Fills at the limit price or better, or rests.
    #[serde(rename = "LIMIT")]
    Limit,
}

impl OrderKind {
    /// Every variant, in declaration order.
    pub const ALL: [OrderKind; 2] = [OrderKind::Market, OrderKind::Limit];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            OrderKind::Market => "MARKET",
            OrderKind::Limit => "LIMIT",
        }
    }
}

impl core::fmt::Display for OrderKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// How long the order stays alive.
///
/// The three the KRX and the US venues both express. There is deliberately no
/// `GTC`: KRX has no good-till-cancelled order, and a tif the venue silently
/// downgrades to `DAY` would make the local record disagree with broker truth.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum TimeInForce {
    /// Rests until the session closes.
    #[serde(rename = "DAY")]
    Day,
    /// Fills what it can immediately, cancels the rest.
    #[serde(rename = "IOC")]
    Ioc,
    /// Fills in full immediately or not at all.
    #[serde(rename = "FOK")]
    Fok,
}

impl TimeInForce {
    /// Every variant, in declaration order.
    pub const ALL: [TimeInForce; 3] = [TimeInForce::Day, TimeInForce::Ioc, TimeInForce::Fok];

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            TimeInForce::Day => "DAY",
            TimeInForce::Ioc => "IOC",
            TimeInForce::Fok => "FOK",
        }
    }
}

impl core::fmt::Display for TimeInForce {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Why the reducer did what it did — one code per committed transition, so a
/// decision tape reads without re-running it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum ExecutionReason {
    /// Execution-side safety revalidation passed.
    #[serde(rename = "PREFLIGHT_PASSED")]
    PreflightPassed,
    /// Preflight refused the order; it never reached the broker.
    #[serde(rename = "PREFLIGHT_DENIED")]
    PreflightDenied,
    /// Sent to the broker and given an order id.
    #[serde(rename = "SUBMITTED")]
    Submitted,
    /// The broker acknowledged.
    #[serde(rename = "ACKNOWLEDGED")]
    Acknowledged,
    /// A fill completed the order.
    #[serde(rename = "FILL_APPLIED")]
    FillApplied,
    /// A fill left a remainder working.
    #[serde(rename = "PARTIAL_FILL_APPLIED")]
    PartialFillApplied,
    /// A `fill_id` already applied arrived again restating the same facts;
    /// nothing moved. A restatement that differs is not this — it is
    /// [`ExecutionReason::AwaitingReconcile`] or
    /// [`ExecutionError::FillConflict`] ([`crate::fill`]).
    #[serde(rename = "DUPLICATE_FILL_IGNORED")]
    DuplicateFillIgnored,
    /// A cancel was requested; nothing is released until the broker answers.
    #[serde(rename = "CANCEL_REQUESTED")]
    CancelRequested,
    /// A cancel was acknowledged and the remainder released.
    #[serde(rename = "CANCEL_RELEASED")]
    CancelReleased,
    /// The broker refused the cancel; the order is still working.
    #[serde(rename = "CANCEL_REFUSED")]
    CancelRefused,
    /// The broker rejected the order.
    #[serde(rename = "REJECTED")]
    Rejected,
    /// Broker truth is unknown; reconcile before anything else.
    #[serde(rename = "AWAITING_RECONCILE")]
    AwaitingReconcile,
    /// Reconciliation replaced local belief with broker truth.
    #[serde(rename = "RECONCILED")]
    Reconciled,
}

impl ExecutionReason {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            ExecutionReason::PreflightPassed => "PREFLIGHT_PASSED",
            ExecutionReason::PreflightDenied => "PREFLIGHT_DENIED",
            ExecutionReason::Submitted => "SUBMITTED",
            ExecutionReason::Acknowledged => "ACKNOWLEDGED",
            ExecutionReason::FillApplied => "FILL_APPLIED",
            ExecutionReason::PartialFillApplied => "PARTIAL_FILL_APPLIED",
            ExecutionReason::DuplicateFillIgnored => "DUPLICATE_FILL_IGNORED",
            ExecutionReason::CancelRequested => "CANCEL_REQUESTED",
            ExecutionReason::CancelReleased => "CANCEL_RELEASED",
            ExecutionReason::CancelRefused => "CANCEL_REFUSED",
            ExecutionReason::Rejected => "REJECTED",
            ExecutionReason::AwaitingReconcile => "AWAITING_RECONCILE",
            ExecutionReason::Reconciled => "RECONCILED",
        }
    }
}

impl core::fmt::Display for ExecutionReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

// ── pins ─────────────────────────────────────────────────────────────────────

/// The scenario revision that authorized the order. Immutable: a redeploy never
/// re-points a working order.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "ScenarioPinWire")]
pub struct ScenarioPin {
    scenario_id: String,
    scenario_revision: u32,
}

/// Untrusted on-the-wire shape of [`ScenarioPin`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ScenarioPinWire {
    scenario_id: String,
    scenario_revision: u32,
}

impl TryFrom<ScenarioPinWire> for ScenarioPin {
    type Error = ExecutionError;

    fn try_from(wire: ScenarioPinWire) -> Result<Self, Self::Error> {
        ScenarioPin::new(wire.scenario_id, wire.scenario_revision)
    }
}

impl ScenarioPin {
    /// Rejects a blank scenario id.
    pub fn new(
        scenario_id: impl Into<String>,
        scenario_revision: u32,
    ) -> Result<ScenarioPin, ExecutionError> {
        let scenario_id = scenario_id.into();
        if scenario_id.trim().is_empty() {
            return Err(ExecutionError::invalid_field(
                "scenario_pin.scenario_id",
                "must not be blank",
            ));
        }
        Ok(ScenarioPin {
            scenario_id,
            scenario_revision,
        })
    }

    /// Scenario the order was authorized by.
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }

    /// Immutable revision of that scenario.
    pub const fn scenario_revision(&self) -> u32 {
        self.scenario_revision
    }
}

/// The strategy package build the order was produced by.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "PackagePinWire")]
pub struct PackagePin {
    strategy_package_id: String,
    package_hash: String,
}

/// Untrusted on-the-wire shape of [`PackagePin`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PackagePinWire {
    strategy_package_id: String,
    package_hash: String,
}

impl TryFrom<PackagePinWire> for PackagePin {
    type Error = ExecutionError;

    fn try_from(wire: PackagePinWire) -> Result<Self, Self::Error> {
        PackagePin::new(wire.strategy_package_id, wire.package_hash)
    }
}

impl PackagePin {
    /// Rejects a blank package id and a hash that is not 64 lower-case hex
    /// characters — the same shape `stock-domain` enforces on the wire.
    pub fn new(
        strategy_package_id: impl Into<String>,
        package_hash: impl Into<String>,
    ) -> Result<PackagePin, ExecutionError> {
        let strategy_package_id = strategy_package_id.into();
        let package_hash = package_hash.into();
        if strategy_package_id.trim().is_empty() {
            return Err(ExecutionError::invalid_field(
                "package_pin.strategy_package_id",
                "must not be blank",
            ));
        }
        let looks_right = package_hash.len() == 64
            && package_hash
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !looks_right {
            return Err(ExecutionError::invalid_field(
                "package_pin.package_hash",
                "must be 64 lower-case hex characters",
            ));
        }
        Ok(PackagePin {
            strategy_package_id,
            package_hash,
        })
    }

    /// Package identity.
    pub fn strategy_package_id(&self) -> &str {
        &self.strategy_package_id
    }

    /// Content address of the package build.
    pub fn package_hash(&self) -> &str {
        &self.package_hash
    }
}

// ── the intent ───────────────────────────────────────────────────────────────

/// What `stock-runtime` hands to execution (`IMP-40` §9).
///
/// Fields are private and serde routes through [`OrderIntent::new`], so a limit
/// order without a limit price, a market order carrying one, a blank id or a
/// non-positive quantity cannot arrive from a struct literal, a JSON document
/// or a restart replay.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "OrderIntentWire")]
pub struct OrderIntent {
    intent_id: String,
    idempotency_key: IdempotencyKey,
    account_id: String,
    instrument_id: InstrumentId,
    side: Side,
    kind: OrderKind,
    tif: TimeInForce,
    qty: Qty,
    limit_price: Option<Price>,
    expected_position_revision: u64,
    scenario_pin: ScenarioPin,
    package_pin: PackagePin,
    entry_decision_id: String,
}

/// Untrusted on-the-wire shape of [`OrderIntent`].
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderIntentWire {
    intent_id: String,
    idempotency_key: IdempotencyKey,
    account_id: String,
    instrument_id: InstrumentId,
    side: Side,
    kind: OrderKind,
    tif: TimeInForce,
    qty: Qty,
    limit_price: Option<Price>,
    expected_position_revision: u64,
    scenario_pin: ScenarioPin,
    package_pin: PackagePin,
    entry_decision_id: String,
}

impl TryFrom<OrderIntentWire> for OrderIntent {
    type Error = ExecutionError;

    fn try_from(wire: OrderIntentWire) -> Result<Self, Self::Error> {
        OrderIntent::new(
            wire.intent_id,
            wire.idempotency_key,
            wire.account_id,
            wire.instrument_id,
            wire.side,
            wire.kind,
            wire.tif,
            wire.qty,
            wire.limit_price,
            wire.expected_position_revision,
            wire.scenario_pin,
            wire.package_pin,
            wire.entry_decision_id,
        )
    }
}

impl OrderIntent {
    /// The one construction path.
    ///
    /// Refuses: a blank `intent_id`/`account_id`/`entry_decision_id`, a
    /// fractional or non-positive quantity, a `LIMIT` without a positive limit
    /// price, and a `MARKET` that carries one.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        intent_id: impl Into<String>,
        idempotency_key: IdempotencyKey,
        account_id: impl Into<String>,
        instrument_id: InstrumentId,
        side: Side,
        kind: OrderKind,
        tif: TimeInForce,
        qty: Qty,
        limit_price: Option<Price>,
        expected_position_revision: u64,
        scenario_pin: ScenarioPin,
        package_pin: PackagePin,
        entry_decision_id: impl Into<String>,
    ) -> Result<OrderIntent, ExecutionError> {
        let intent_id = non_blank("order_intent.intent_id", intent_id)?;
        let account_id = non_blank("order_intent.account_id", account_id)?;
        let entry_decision_id = non_blank("order_intent.entry_decision_id", entry_decision_id)?;

        whole_shares("order_intent.qty", qty)?;
        if qty.raw() <= 0 {
            return Err(ExecutionError::invalid_field(
                "order_intent.qty",
                "must be greater than zero",
            ));
        }

        match (kind, limit_price) {
            (OrderKind::Limit, Some(price)) if price.raw() > 0 => {}
            (OrderKind::Limit, Some(_)) => {
                return Err(ExecutionError::invalid_field(
                    "order_intent.limit_price",
                    "a limit price must be greater than zero",
                ));
            }
            (OrderKind::Limit, None) => {
                return Err(ExecutionError::invalid_field(
                    "order_intent.limit_price",
                    "a LIMIT order requires a limit price",
                ));
            }
            (OrderKind::Market, Some(_)) => {
                return Err(ExecutionError::invalid_field(
                    "order_intent.limit_price",
                    "a MARKET order must not carry a limit price",
                ));
            }
            (OrderKind::Market, None) => {}
        }

        Ok(OrderIntent {
            intent_id,
            idempotency_key,
            account_id,
            instrument_id,
            side,
            kind,
            tif,
            qty,
            limit_price,
            expected_position_revision,
            scenario_pin,
            package_pin,
            entry_decision_id,
        })
    }

    /// Intent identity.
    pub fn intent_id(&self) -> &str {
        &self.intent_id
    }

    /// Stable submission key (`IMP-CODE-RULES` §7).
    pub const fn idempotency_key(&self) -> &IdempotencyKey {
        &self.idempotency_key
    }

    /// Account the order belongs to.
    pub fn account_id(&self) -> &str {
        &self.account_id
    }

    /// Canonical instrument identity.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Buy or sell.
    pub const fn side(&self) -> Side {
        self.side
    }

    /// Market or limit.
    pub const fn kind(&self) -> OrderKind {
        self.kind
    }

    /// How long the order lives.
    pub const fn tif(&self) -> TimeInForce {
        self.tif
    }

    /// Ordered quantity, whole shares.
    pub const fn qty(&self) -> Qty {
        self.qty
    }

    /// Limit price; present exactly when [`OrderKind::Limit`].
    pub const fn limit_price(&self) -> Option<Price> {
        self.limit_price
    }

    /// Position revision this intent was computed against (`IMP-40` §7).
    pub const fn expected_position_revision(&self) -> u64 {
        self.expected_position_revision
    }

    /// Scenario the order is pinned to.
    pub const fn scenario_pin(&self) -> &ScenarioPin {
        &self.scenario_pin
    }

    /// Package build the order is pinned to.
    pub const fn package_pin(&self) -> &PackagePin {
        &self.package_pin
    }

    /// Entry decision that produced the intent.
    pub fn entry_decision_id(&self) -> &str {
        &self.entry_decision_id
    }
}

/// Trims-and-checks a required text field.
fn non_blank(field: &'static str, value: impl Into<String>) -> Result<String, ExecutionError> {
    let value = value.into();
    if value.trim().is_empty() {
        return Err(ExecutionError::invalid_field(field, "must not be blank"));
    }
    Ok(value)
}

// ── events and effects ───────────────────────────────────────────────────────

/// Everything that can happen to an order.
///
/// Each variant carries exactly what the transition needs, so a `Fill` without
/// a price or a `CancelAck` without a cancelled quantity cannot be constructed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OrderEvent {
    /// Execution-side safety revalidation passed.
    PreflightPassed,
    /// Execution-side safety revalidation refused the order.
    PreflightDenied {
        /// Reason code from the preflight layer.
        reason: String,
    },
    /// The broker accepted the submission and issued an order id.
    Submitted {
        /// Broker order id. Never reassigned once set.
        order_id: OrderId,
    },
    /// The broker acknowledged the resting order.
    Ack,
    /// A broker fill.
    Fill {
        /// Broker fill id; a replay of one already applied moves nothing.
        fill_id: FillId,
        /// Filled quantity, whole shares, strictly positive.
        qty: Qty,
        /// Fill price, strictly positive.
        price: Price,
        /// Fee charged on this fill, non-negative.
        fee: Money,
    },
    /// A cancel was sent. Releases nothing (`IMP-40` §13).
    CancelRequested,
    /// The broker confirmed the cancel.
    CancelAck {
        /// Quantity the broker says it cancelled; must equal the remainder.
        cancelled_qty: Qty,
    },
    /// The broker refused the cancel and says the order is still working.
    CancelRejected,
    /// The broker rejected the order.
    Rejected {
        /// Broker reason code.
        reason: String,
    },
    /// Broker truth is unavailable — a lost ack, a timeout, an ambiguous
    /// submit.
    Unknown {
        /// What made the truth unavailable.
        reason: String,
    },
    /// Reconciliation established broker truth. The only way out of
    /// `UNKNOWN_RECOVERY`.
    ReconcileResolved {
        /// State the broker reports.
        observed: OrderState,
        /// Order id the broker reports. Fills in the id an ambiguous submit
        /// never returned; never overwrites one already held.
        order_id: Option<OrderId>,
        /// Cumulative filled quantity the broker reports.
        cumulative_filled: Qty,
        /// Average fill price the broker reports, when it reports one.
        avg_fill_price: Option<Price>,
        /// **Cumulative** quantity the broker's order detail says it has
        /// cancelled on this order — the one number that can state a *partial*
        /// cancel (`GPT-AUTO-CHECK-8c-0007` P1).
        ///
        /// [`OrderEvent::CancelAck`] carries a single meaning, "the whole
        /// remainder is confirmed dead", so a broker that killed 30 of a
        /// 100-share order and left 50 working has no acknowledgement to send:
        /// the record it needs is `filled 20 / cancelled 30 / remaining 50`,
        /// and before this field no event could name that third number. The
        /// broker order detail reports it directly, so it is carried rather
        /// than derived.
        ///
        /// `Some(c)` **replaces** [`OrderRecord::cancelled`] and re-derives the
        /// remainder as `submitted − cumulative_filled − c`; the increase over
        /// the cancelled quantity already held is what
        /// [`ExecutionEffect::ReleaseReservation`] frees, so a reconciliation
        /// that repeats the same `c` releases nothing a second time. It is
        /// cumulative and therefore monotone: a smaller figure would un-cancel
        /// shares the broker already declared dead, and is refused rather than
        /// adopted.
        ///
        /// `None` is the answer of a broker that reported no split, and keeps
        /// the behaviour that predates this field: a working order's cancelled
        /// quantity does not move, and a terminal `CANCELLED`/`REJECTED` retires
        /// its whole remainder.
        observed_cancelled: Option<Qty>,
        /// Fill ids the broker's own order detail says are **already counted**
        /// in `cumulative_filled`. This is the durable fill identity of
        /// IN-0053 travelling with the reconciliation answer, not a new number
        /// to reconcile against.
        ///
        /// `None` means the broker response carried no fill identity at all,
        /// which is different from `Some(vec![])` — "it carried identity, and
        /// none of the held fills was among the shares already counted".
        /// Reconciliation reads it only when
        /// [`OrderRecord::pending_attribution`] is non-empty and the broker's
        /// cumulative moved: that is the one case where quantity alone cannot
        /// say which held fill is new and which is a late name for shares
        /// already counted (`GPT-AUTO-CHECK-8c-0006` P0-5). Ids that name no
        /// held fill are ignored — a fill already in [`OrderRecord::fills`] is
        /// of course counted.
        counted_fill_ids: Option<Vec<FillId>>,
    },
}

impl OrderEvent {
    /// The state this event asks for, used to name the edge in an
    /// [`ExecutionError::IllegalTransition`]. `Fill` names `PARTIAL` because
    /// that is the edge a fill needs before it can complete an order.
    pub const fn attempted_state(&self) -> OrderState {
        match self {
            OrderEvent::PreflightPassed => OrderState::Preflight,
            OrderEvent::PreflightDenied { .. } | OrderEvent::Rejected { .. } => {
                OrderState::Rejected
            }
            OrderEvent::Submitted { .. } => OrderState::Submitted,
            OrderEvent::Ack | OrderEvent::CancelRejected => OrderState::Ack,
            OrderEvent::Fill { .. } => OrderState::Partial,
            OrderEvent::CancelRequested => OrderState::PendingCancel,
            OrderEvent::CancelAck { .. } => OrderState::Cancelled,
            OrderEvent::Unknown { .. } => OrderState::UnknownRecovery,
            OrderEvent::ReconcileResolved { observed, .. } => *observed,
        }
    }
}

/// What a transition asks the world outside this crate to do.
///
/// An effect is a *request*, never an action: nothing here touches a broker, a
/// ledger or a capital account. The capital consequence of an order lives in
/// exactly these variants, so "which transitions release capital" is answerable
/// by reading one enum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExecutionEffect {
    /// Release the reservation held for this quantity. Emitted **only** when a
    /// cancel is acknowledged or the order is rejected/cancelled by broker
    /// truth — never on a cancel *request* (`IMP-40` §13, 금지 목록).
    ReleaseReservation {
        /// Shares whose reservation is now dead.
        qty: Qty,
    },
    /// Book this fill into the position and cost ledgers.
    SettleFill {
        /// Broker fill id.
        fill_id: FillId,
        /// Filled shares.
        qty: Qty,
        /// Fill price.
        price: Price,
        /// Fee charged.
        fee: Money,
    },
    /// Establish broker truth before doing anything else with this order.
    RequestReconcile {
        /// Why truth is in doubt.
        reason: String,
    },
    /// Reconciliation found more filled quantity than the local tape explains.
    /// The shares are real and are applied; the attribution is not known, so
    /// they are flagged rather than assigned (`STRATEGY.md` §14
    /// `UNKNOWN_RECONCILED`).
    UnattributedFill {
        /// Shares that appeared without a local fill record.
        qty: Qty,
    },
    /// Reconciliation proved a fill held in
    /// [`OrderRecord::pending_attribution`] names shares already booked as
    /// [`ExecutionEffect::UnattributedFill`] — either because the broker's
    /// cumulative did not move, or because its `counted_fill_ids` named this
    /// fill among the shares it had already counted.
    ///
    /// **Provenance only; economic mutation is exactly zero.** The position and
    /// cost ledgers already hold these shares, and `unattributed_filled` merely
    /// stops counting them as unnamed. A consumer of this effect writes the
    /// fill id onto shares it already has and nothing else: no position
    /// quantity, no reservation, no capital, no cost basis, no lot economics.
    /// The [`ExecutionEffect::SettleFill`] handler must **not** be reused for
    /// it — routing an `AttributeFill` through the settle path commits exactly
    /// the double-count this variant exists to prevent
    /// (`GPT-AUTO-CHECK-0007` P0, `GPT-AUTO-CHECK-8c-0006` P0-5, IN-0053).
    AttributeFill {
        /// Broker fill id that now names the shares.
        fill_id: FillId,
        /// Shares it names, moved out of `unattributed_filled`.
        qty: Qty,
    },
}

/// The result of one pure transition: the next record, what it wants done, and
/// why.
///
/// Shaped like [`stock_position::Transition`] but declared here: that type's
/// `reason` is `stock_position::ReasonCode`, whose vocabulary has no word for
/// `PREFLIGHT_PASSED`, `SUBMITTED`, `ACKNOWLEDGED` or `REJECTED`. Reusing it
/// would mean collapsing four distinct execution transitions onto codes that do
/// not mean them; `stock-position` is out of this worker's write scope, so the
/// shape is repeated and the vocabulary is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transition<S, E> {
    /// Record after the event.
    pub next: S,
    /// What the transition wants done, in emission order.
    pub effects: Vec<E>,
    /// Why.
    pub reason: ExecutionReason,
}

impl<S, E> Transition<S, E> {
    /// A transition that asks for nothing.
    pub fn quiet(next: S, reason: ExecutionReason) -> Transition<S, E> {
        Transition {
            next,
            effects: Vec::new(),
            reason,
        }
    }
}

// ── the record ───────────────────────────────────────────────────────────────

/// One order's authoritative state. Immutable: every transition returns a new
/// value, so a captured reference is a stable point-in-time view.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "OrderRecordWire")]
pub struct OrderRecord {
    intent: OrderIntent,
    order_id: Option<OrderId>,
    state: OrderState,
    submitted_qty: Qty,
    cumulative_filled: Qty,
    remaining: Qty,
    cancelled: Qty,
    filled_notional: Option<Money>,
    avg_fill_price: Option<Price>,
    fills: FillLedger,
    pending_attribution: FillLedger,
    unattributed_filled: Qty,
    revision: u64,
}

/// Untrusted on-the-wire shape of [`OrderRecord`].
///
/// Ids arrive as plain strings because `stock_position`'s id types are
/// serialize-only; they are rebuilt through their own constructors here, so a
/// blank order id cannot survive a restart. Every field then goes through
/// [`OrderRecord::check`], which is what makes a persisted record that does not
/// balance a refusal rather than a silently accepted ledger.
///
/// Neither `unattributed_filled` nor `pending_attribution` has a `serde`
/// default, for the same reason: a record written before the field existed
/// cannot be told apart from one whose rows were deleted, and defaulting to
/// empty would be the caller choosing which (`GPT-AUTO-CHECK-8c-0005` P0-3).
/// A dropped `pending_attribution` would additionally release a held fill back
/// into the settle path across a restart, which is `GPT-AUTO-CHECK-0007` P0 by
/// another route.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderRecordWire {
    intent: OrderIntent,
    order_id: Option<String>,
    state: OrderState,
    submitted_qty: Qty,
    cumulative_filled: Qty,
    remaining: Qty,
    cancelled: Qty,
    filled_notional: Option<Money>,
    avg_fill_price: Option<Price>,
    fills: FillLedger,
    pending_attribution: FillLedger,
    unattributed_filled: Qty,
    revision: u64,
}

impl TryFrom<OrderRecordWire> for OrderRecord {
    type Error = ExecutionError;

    fn try_from(wire: OrderRecordWire) -> Result<Self, Self::Error> {
        let order_id = match wire.order_id {
            Some(raw) => Some(order_id("order_record.order_id", &raw)?),
            None => None,
        };
        let record = OrderRecord {
            intent: wire.intent,
            order_id,
            state: wire.state,
            submitted_qty: wire.submitted_qty,
            cumulative_filled: wire.cumulative_filled,
            remaining: wire.remaining,
            cancelled: wire.cancelled,
            filled_notional: wire.filled_notional,
            avg_fill_price: wire.avg_fill_price,
            fills: wire.fills,
            pending_attribution: wire.pending_attribution,
            unattributed_filled: wire.unattributed_filled,
            revision: wire.revision,
        };
        record.check()?;
        Ok(record)
    }
}

impl OrderRecord {
    /// Opens a record in `INTENT`: nothing filled, nothing cancelled, the whole
    /// quantity still to do.
    pub fn new(intent: OrderIntent) -> Result<OrderRecord, ExecutionError> {
        let submitted_qty = intent.qty();
        let record = OrderRecord {
            intent,
            order_id: None,
            state: OrderState::Intent,
            submitted_qty,
            cumulative_filled: shares(0)?,
            remaining: submitted_qty,
            cancelled: shares(0)?,
            filled_notional: None,
            avg_fill_price: None,
            fills: FillLedger::new(),
            pending_attribution: FillLedger::new(),
            unattributed_filled: shares(0)?,
            revision: 0,
        };
        record.check()?;
        Ok(record)
    }

    /// The intent this order came from.
    pub const fn intent(&self) -> &OrderIntent {
        &self.intent
    }

    /// Broker order id; `None` until the broker issues one.
    pub const fn order_id(&self) -> Option<&OrderId> {
        self.order_id.as_ref()
    }

    /// Authoritative state.
    pub const fn state(&self) -> OrderState {
        self.state
    }

    /// Quantity the order was placed for (`== intent.qty()`).
    pub const fn submitted_qty(&self) -> Qty {
        self.submitted_qty
    }

    /// Quantity filled so far.
    pub const fn cumulative_filled(&self) -> Qty {
        self.cumulative_filled
    }

    /// Quantity still live at the broker.
    pub const fn remaining(&self) -> Qty {
        self.remaining
    }

    /// Quantity the broker confirmed will never fill.
    pub const fn cancelled(&self) -> Qty {
        self.cancelled
    }

    /// Exact `Σ qty × price` over applied fills; `None` while nothing is filled
    /// or while reconciliation left the cost unknown.
    pub const fn filled_notional(&self) -> Option<Money> {
        self.filled_notional
    }

    /// [`OrderRecord::filled_notional`] divided by
    /// [`OrderRecord::cumulative_filled`], rounded up.
    pub const fn avg_fill_price(&self) -> Option<Price> {
        self.avg_fill_price
    }

    /// Fills already applied, with the facts each one stated.
    ///
    /// The facts are kept, not just the ids: a resent `fill_id` is a duplicate
    /// only if it still says the same thing ([`crate::fill`], IN-0053).
    pub const fn fills(&self) -> &FillLedger {
        &self.fills
    }

    /// Fills the broker named while reconciliation was still holding shares
    /// nobody named — not applied, not discarded, waiting for broker truth
    /// (`GPT-AUTO-CHECK-0007` P0).
    ///
    /// These name **no** share of [`OrderRecord::cumulative_filled`] and
    /// appear in neither conservation equation: a held fill has not been
    /// judged yet, so counting it either way would be the inference the
    /// reducer refused to make. The next
    /// [`OrderEvent::ReconcileResolved`] empties this ledger, into
    /// [`OrderRecord::fills`] with an [`ExecutionEffect::AttributeFill`] when
    /// the broker's cumulative already counts the shares, or through the
    /// ordinary settle path when it does not.
    pub const fn pending_attribution(&self) -> &FillLedger {
        &self.pending_attribution
    }

    /// Shares reconciliation found at the broker that no local fill explains —
    /// `UNKNOWN_RECONCILED` (`STRATEGY.md` §14).
    ///
    /// The durable witness for the one gap [`OrderRecord::check`] allows
    /// between the fill ledger and [`OrderRecord::cumulative_filled`]. It is
    /// raised only by [`OrderEvent::ReconcileResolved`], alongside the
    /// [`ExecutionEffect::UnattributedFill`] that reports the same shares.
    pub const fn unattributed_filled(&self) -> Qty {
        self.unattributed_filled
    }

    /// Transition counter; `+1` per committed transition, unchanged by a quiet
    /// replay.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Every per-order invariant, checked on construction, after every
    /// transition and on every record read back from storage.
    ///
    /// Removing this call is the negative control for the goldens: the
    /// conservation equation is the one thing no single transition branch can
    /// prove on its own.
    pub fn check(&self) -> Result<(), ExecutionError> {
        for (field, qty) in [
            ("order_record.submitted_qty", self.submitted_qty),
            ("order_record.cumulative_filled", self.cumulative_filled),
            ("order_record.remaining", self.remaining),
            ("order_record.cancelled", self.cancelled),
            ("order_record.unattributed_filled", self.unattributed_filled),
        ] {
            whole_shares(field, qty)?;
            if qty.raw() < 0 {
                return Err(ExecutionError::Conservation(
                    "no component of an order quantity may be negative",
                ));
            }
        }

        if self.submitted_qty != self.intent.qty() {
            return Err(ExecutionError::Conservation(
                "submitted quantity must equal the intent quantity",
            ));
        }
        if self.submitted_qty.raw() <= 0 {
            return Err(ExecutionError::Conservation(
                "submitted quantity must be positive",
            ));
        }

        let sum = self
            .cumulative_filled
            .raw()
            .checked_add(self.remaining.raw())
            .and_then(|partial| partial.checked_add(self.cancelled.raw()))
            .ok_or(ExecutionError::Overflow("order_record.conservation"))?;
        if sum != self.submitted_qty.raw() {
            return Err(ExecutionError::Conservation(
                "filled + remaining + cancelled must equal submitted",
            ));
        }

        if self.state.is_terminal() && self.remaining.raw() != 0 {
            return Err(ExecutionError::Conservation(
                "a terminal order has no remainder",
            ));
        }
        if self.state == OrderState::Filled && self.cumulative_filled != self.submitted_qty {
            return Err(ExecutionError::Conservation(
                "FILLED requires the whole quantity to have filled",
            ));
        }
        if matches!(self.state, OrderState::Intent | OrderState::Preflight)
            && (self.cumulative_filled.raw() != 0 || self.cancelled.raw() != 0)
        {
            return Err(ExecutionError::Conservation(
                "nothing can fill or cancel before the order is submitted",
            ));
        }
        if matches!(
            self.state,
            OrderState::Submitted
                | OrderState::Ack
                | OrderState::Partial
                | OrderState::PendingCancel
        ) && self.order_id.is_none()
        {
            return Err(ExecutionError::invalid_field(
                "order_record.order_id",
                "a working order must carry the broker order id",
            ));
        }

        if self.filled_notional.is_some() != self.avg_fill_price.is_some() {
            return Err(ExecutionError::invalid_field(
                "order_record.avg_fill_price",
                "the average and the exact notional are known together or not at all",
            ));
        }
        if self.filled_notional.is_some() && self.cumulative_filled.raw() == 0 {
            return Err(ExecutionError::invalid_field(
                "order_record.filled_notional",
                "an unfilled order has no notional",
            ));
        }
        if let (Some(notional), Some(avg)) = (self.filled_notional, self.avg_fill_price)
            && notional.scale() != avg.scale()
        {
            return Err(ExecutionError::ScaleMismatch(
                "order_record.filled_notional",
            ));
        }

        // Every filled share is either named by a fill in the ledger or
        // counted as an unattributed reconciliation share. Nothing else:
        //
        //     Σ fills + unattributed_filled == cumulative_filled
        //
        // An equation, not `<=`. `apply_reconciled` raises `cumulative_filled`
        // by shares the broker reports and the local tape cannot name —
        // `UNKNOWN_RECONCILED` (`STRATEGY.md` §14) — and those shares have no
        // `fill_id`, so `unattributed_filled` is the durable witness that
        // counts them. While the relation was `<=`, that legitimate gap also
        // excused an illegitimate one: deleting an applied row from a
        // persisted `fills` list left the record balanced, and the deleted
        // `fill_id` then settled a second time on replay
        // (`GPT-AUTO-CHECK-8c-0005` P0-3). A deleted row explains nothing, so
        // the gap must now be stated rather than inferred.
        let ledger_filled = self.fills.total_qty_raw()?;
        let accounted = ledger_filled
            .checked_add(self.unattributed_filled.raw())
            .ok_or(ExecutionError::Overflow("order_record.fill_accounting"))?;
        if accounted != self.cumulative_filled.raw() {
            return Err(ExecutionError::Conservation(
                "the fill ledger plus the unattributed shares must equal the cumulative quantity",
            ));
        }

        // Fills held for attribution sit outside that equation on purpose:
        // they are statements the broker has not yet confirmed as new shares
        // or as names for shares already counted. Three things must still
        // hold, and each closes a way the holding pen could hide a fill
        // forever (`GPT-AUTO-CHECK-0007` P0).
        //
        // There is deliberately **no** `Σ pending <= unattributed_filled`
        // bound: a held fill may turn out to be new quantity, in which case it
        // never was an unattributed share, and a bound would refuse the legal
        // reading of a record before reconciliation had a chance to pick one.
        // `apply_reconciled` enforces the relation once the broker has stated
        // which reading is true.
        for fill_id in self.pending_attribution.ids() {
            // One id, one meaning. A fill cannot be both applied and awaiting
            // a verdict on whether to apply it.
            if self.fills.contains(fill_id) {
                return Err(ExecutionError::DuplicateFill(fill_id.to_string()));
            }
        }
        if self.unattributed_filled.raw() == 0 && !self.pending_attribution.is_empty() {
            // Nothing is unattributed, so there is nothing for a held fill to
            // possibly be a name for: it is simply a fill that never settled.
            return Err(ExecutionError::Conservation(
                "a fill is held for attribution although no share is unattributed",
            ));
        }
        if self.state.is_terminal() && !self.pending_attribution.is_empty() {
            // Only reconciliation empties this ledger, and a terminal order
            // accepts no reconciliation ([`reduce_order`]), so a sealed record
            // carrying a held fill could never resolve it.
            return Err(ExecutionError::Conservation(
                "a terminal order holds no fill for attribution",
            ));
        }

        Ok(())
    }

    /// Clones the record into `to`, bumping the revision. The transition table
    /// is consulted here and nowhere else.
    fn advanced(&self, to: OrderState) -> Result<OrderRecord, ExecutionError> {
        let mut next = self.clone();
        next.state = advance(self.state, to)?;
        next.revision = self
            .revision
            .checked_add(1)
            .ok_or(ExecutionError::Overflow("order_record.revision"))?;
        Ok(next)
    }
}

// ── the reducer ──────────────────────────────────────────────────────────────

/// Applies one event to one order.
///
/// Returns the next record, the effects it asks for and the reason, or refuses
/// and leaves the caller holding the unchanged record.
///
/// Order of checks, and why:
///
/// 1. The incoming record must be well formed — a corrupt persisted ledger is
///    refused, not repaired.
/// 2. A `fill_id` already applied **stating the same facts** is a quiet no-op
///    before the terminal guard, so replaying the tape that closed an order
///    reproduces the closed order instead of erroring. The same id stating
///    different facts is a conflict, not a duplicate — see
///    `conflicting_fill`.
/// 3. A terminal order accepts no new event.
/// 4. The per-event branch, which consults
///    [`OrderState::can_transition`] for every state change.
/// 5. The resulting record must be well formed.
pub fn reduce_order(
    record: &OrderRecord,
    event: &OrderEvent,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    record.check()?;

    if let OrderEvent::Fill {
        fill_id,
        qty,
        price,
        fee,
    } = event
    {
        // The side is the order's own: `OrderEvent::Fill` cannot restate it,
        // but a persisted ledger written by another writer can, and the
        // attribution ledger compares the broker's stated side. One definition
        // of fill identity, asked the same way in both places.
        let incoming = FillFacts::new(record.intent.side(), *qty, *price, *fee)?;
        // Both ledgers are asked the same question with the same definition of
        // identity. A fill already held for attribution is, for dedup, as
        // decided as one that settled: re-announcing it must not queue it a
        // second time, and restating it differently is the same contradiction
        // it would be against an applied fill (IN-0053).
        for ledger in [&record.fills, &record.pending_attribution] {
            match ledger.check(fill_id, &incoming) {
                FillVerdict::ExactDuplicate => {
                    return Ok(Transition::quiet(
                        record.clone(),
                        ExecutionReason::DuplicateFillIgnored,
                    ));
                }
                FillVerdict::Conflict { differs, .. } => {
                    return conflicting_fill(record, fill_id, &differs);
                }
                FillVerdict::New => {}
            }
        }
    }

    if record.state.is_terminal() {
        return Err(ExecutionError::illegal(
            record.state,
            event.attempted_state(),
        ));
    }

    // The safety-critical edge that does not exist. `OrderState`'s table alone
    // would let a stray `PARTIAL` fill walk out of `UNKNOWN_RECOVERY` without
    // broker truth ever being established; `IMP-40` §11 says reconciliation is
    // the only exit, so the guard is here rather than in the shared table.
    if record.state == OrderState::UnknownRecovery
        && !matches!(event, OrderEvent::ReconcileResolved { .. })
    {
        return Err(ExecutionError::Refused(
            "UNKNOWN_RECOVERY is left only by reconciliation".to_string(),
        ));
    }

    let transition = match event {
        OrderEvent::PreflightPassed => Transition::quiet(
            record.advanced(OrderState::Preflight)?,
            ExecutionReason::PreflightPassed,
        ),
        OrderEvent::PreflightDenied { .. } => retire(
            record,
            OrderState::Rejected,
            ExecutionReason::PreflightDenied,
        )?,
        OrderEvent::Rejected { .. } => {
            retire(record, OrderState::Rejected, ExecutionReason::Rejected)?
        }
        OrderEvent::Submitted { order_id } => apply_submitted(record, order_id)?,
        OrderEvent::Ack => Transition::quiet(
            record.advanced(OrderState::Ack)?,
            ExecutionReason::Acknowledged,
        ),
        OrderEvent::Fill {
            fill_id,
            qty,
            price,
            fee,
        } => apply_fill(
            record,
            fill_id,
            FillFacts::new(record.intent.side(), *qty, *price, *fee)?,
        )?,
        OrderEvent::CancelRequested => apply_cancel_requested(record)?,
        OrderEvent::CancelAck { cancelled_qty } => apply_cancel_ack(record, *cancelled_qty)?,
        OrderEvent::CancelRejected => apply_cancel_rejected(record)?,
        OrderEvent::Unknown { reason } => Transition {
            next: record.advanced(OrderState::UnknownRecovery)?,
            effects: vec![ExecutionEffect::RequestReconcile {
                reason: reason.clone(),
            }],
            reason: ExecutionReason::AwaitingReconcile,
        },
        OrderEvent::ReconcileResolved {
            observed,
            order_id,
            cumulative_filled,
            avg_fill_price,
            observed_cancelled,
            counted_fill_ids,
        } => apply_reconciled(
            record,
            *observed,
            order_id.as_ref(),
            *cumulative_filled,
            *avg_fill_price,
            *observed_cancelled,
            counted_fill_ids.as_deref(),
        )?,
    };

    transition.next.check()?;
    Ok(transition)
}

/// `PREFLIGHT -> SUBMITTED`, taking the broker order id. The id is written
/// once: a second, different id would silently re-point every later fill.
fn apply_submitted(
    record: &OrderRecord,
    assigned: &OrderId,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    if let Some(existing) = &record.order_id
        && existing != assigned
    {
        return Err(ExecutionError::Refused(format!(
            "order id already assigned as {existing}; refusing to reassign to {assigned}"
        )));
    }
    let mut next = record.advanced(OrderState::Submitted)?;
    next.order_id = Some(assigned.clone());
    Ok(Transition::quiet(next, ExecutionReason::Submitted))
}

/// The same `fill_id` arrived saying something else.
///
/// Neither statement is adopted. A working order is pushed to
/// `UNKNOWN_RECOVERY` — quantity, cost and reservations frozen, no capital
/// released, the contradictory numbers not written — and carries a
/// [`ExecutionEffect::RequestReconcile`]; the ordinary
/// [`OrderEvent::ReconcileResolved`] path then replaces local belief with
/// broker truth, which is where the accumulated observation resolves this.
///
/// An order that cannot move is refused instead, with the record untouched:
/// a terminal order has no `UNKNOWN_RECOVERY` edge
/// ([`OrderState::can_transition`]), and one already in `UNKNOWN_RECOVERY`
/// has no self-loop and is already carrying the obligation to reconcile.
fn conflicting_fill(
    record: &OrderRecord,
    fill: &FillId,
    differs: &[&'static str],
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    if record.state.is_terminal() || record.state == OrderState::UnknownRecovery {
        return Err(ExecutionError::FillConflict {
            fill_id: fill.to_string(),
            differs: differs.to_vec(),
        });
    }

    let next = record.advanced(OrderState::UnknownRecovery)?;
    next.check()?;
    Ok(Transition {
        next,
        effects: vec![ExecutionEffect::RequestReconcile {
            reason: format!("FILL_CONFLICT fill_id={fill} differs={}", differs.join(",")),
        }],
        reason: ExecutionReason::AwaitingReconcile,
    })
}

/// A broker fill. Refuses a fill larger than this order's own remainder — a
/// share that was never ordered is a divergence, not a fill.
///
/// The facts arrive already validated ([`FillFacts::new`]); what is left is
/// the checks that need the order itself — and the one question that is not a
/// check at all: whether this order is currently carrying shares
/// reconciliation counted but could not name. If it is, the fill is held
/// rather than settled ([`hold_for_attribution`], rule 5).
fn apply_fill(
    record: &OrderRecord,
    fill: &FillId,
    facts: FillFacts,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    let qty = facts.qty();
    let price = facts.price();
    // An order fill always states its fee ([`FillFacts::new`]). Refused
    // rather than defaulted: a settlement that invents a zero fee is a
    // settlement on numbers the broker never sent (`IMP-CODE-RULES` §10).
    let Some(fee) = facts.fee() else {
        return Err(ExecutionError::invalid_field(
            "fill.fee",
            "an order fill must state its fee",
        ));
    };

    if let Some(limit) = record.intent.limit_price()
        && limit.scale() != price.scale()
    {
        return Err(ExecutionError::ScaleMismatch("fill.price"));
    }

    // Unnamed shares are outstanding, so this fill's meaning is undecided.
    // Everything below this line assumes the fill is new quantity; that
    // assumption is exactly what `GPT-AUTO-CHECK-0007` P0 falsified.
    if record.unattributed_filled.raw() > 0 {
        return hold_for_attribution(record, fill, facts);
    }

    if qty.raw() > record.remaining.raw() {
        return Err(ExecutionError::Conservation(
            "a fill may not exceed the order's own remainder",
        ));
    }

    let filled = shares(record.cumulative_filled.raw() + qty.raw())?;
    let remaining = shares(record.remaining.raw() - qty.raw())?;

    let added = notional_of("fill.notional", qty, price)?;
    let notional = match record.filled_notional {
        None => added,
        Some(previous) => {
            if previous.scale() != added.scale() {
                return Err(ExecutionError::ScaleMismatch("fill.notional"));
            }
            Money::new(
                previous
                    .raw()
                    .checked_add(added.raw())
                    .ok_or(ExecutionError::Overflow("fill.notional"))?,
                added.scale(),
            )?
        }
    };
    let average = Price::new(ceil_div(notional.raw(), filled.raw()), notional.scale())?;

    let target = if remaining.raw() == 0 {
        OrderState::Filled
    } else if record.state == OrderState::PendingCancel {
        // The cancel intent does not evaporate because more of the order filled.
        OrderState::PendingCancel
    } else {
        OrderState::Partial
    };

    let mut next = record.advanced(target)?;
    next.cumulative_filled = filled;
    next.remaining = remaining;
    next.filled_notional = Some(notional);
    next.avg_fill_price = Some(average);
    next.fills.record(fill.clone(), facts)?;

    Ok(Transition {
        next,
        effects: vec![ExecutionEffect::SettleFill {
            fill_id: fill.clone(),
            qty,
            price,
            fee,
        }],
        reason: if remaining.raw() == 0 {
            ExecutionReason::FillApplied
        } else {
            ExecutionReason::PartialFillApplied
        },
    })
}

/// A named fill arrived while reconciliation is still holding shares nobody
/// named. It is kept, not applied and not discarded.
///
/// Settling it would be a guess. The broker's cumulative already counts
/// `unattributed_filled` shares, and this fill is either *some of them* —
/// arriving late on a stream that reconnected after the snapshot — or new
/// quantity on top of them. The message states neither, and IN-0024 puts
/// broker truth above local inference, so the reducer refuses to pick: the
/// fill goes into [`OrderRecord::pending_attribution`], the order returns to
/// `UNKNOWN_RECOVERY`, and a [`ExecutionEffect::RequestReconcile`] asks the
/// broker whose cumulative decides it ([`apply_reconciled`]).
///
/// Nothing else moves — not `cumulative_filled`, not `remaining`, not the
/// cost, not a reservation. The only economic effect a held fill can ever have
/// is the one the next reconciliation authorizes, which is what makes the
/// audit's `60 -> 80` impossible rather than merely unlikely.
///
/// Only [`reduce_order`]'s fill branch reaches this, and it does so from a
/// working state: `UNKNOWN_RECOVERY` refuses every non-reconcile event above,
/// and a terminal order refuses the fill outright, so the edge to
/// `UNKNOWN_RECOVERY` always exists ([`OrderState::can_transition`]).
fn hold_for_attribution(
    record: &OrderRecord,
    fill: &FillId,
    facts: FillFacts,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    // The most this order could ever account for: the shares still working
    // (if the fill is new quantity) plus the unnamed ones (if it is naming
    // them). A fill larger than both fits no reconciliation outcome at all, so
    // it is a divergence exactly as an overfill is.
    let accountable = record
        .remaining
        .raw()
        .checked_add(record.unattributed_filled.raw())
        .ok_or(ExecutionError::Overflow("fill.accountable"))?;
    if facts.qty().raw() > accountable {
        return Err(ExecutionError::Conservation(
            "a held fill may not exceed the order's remainder plus its unattributed shares",
        ));
    }

    let mut next = record.advanced(OrderState::UnknownRecovery)?;
    let qty_raw = facts.qty().raw();
    next.pending_attribution.record(fill.clone(), facts)?;

    Ok(Transition {
        next,
        effects: vec![ExecutionEffect::RequestReconcile {
            reason: format!(
                "LATE_FILL_WHILE_UNATTRIBUTED fill_id={fill} qty={} unattributed={}",
                qty_raw,
                record.unattributed_filled.raw()
            ),
        }],
        reason: ExecutionReason::AwaitingReconcile,
    })
}

/// `SUBMITTED | ACK | PARTIAL -> PENDING_CANCEL`. Releases nothing: a cancel
/// that was sent is not a cancel that was confirmed (`IMP-40` §13, 금지 목록
/// "cancel request 시 reservation 즉시 release").
fn apply_cancel_requested(
    record: &OrderRecord,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    if !matches!(
        record.state,
        OrderState::Submitted | OrderState::Ack | OrderState::Partial
    ) {
        return Err(ExecutionError::illegal(
            record.state,
            OrderState::PendingCancel,
        ));
    }
    Ok(Transition::quiet(
        record.advanced(OrderState::PendingCancel)?,
        ExecutionReason::CancelRequested,
    ))
}

/// The broker confirmed the cancel. The confirmed quantity must be exactly this
/// order's remainder — a broker that cancels more or less than is outstanding is
/// a divergence, not a number to adopt.
fn apply_cancel_ack(
    record: &OrderRecord,
    cancelled_qty: Qty,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    whole_shares("cancel_ack.cancelled_qty", cancelled_qty)?;
    if cancelled_qty != record.remaining {
        return Err(ExecutionError::Conservation(
            "an acknowledged cancel must cover exactly the order's remainder",
        ));
    }

    // With the remainder retired, an order whose whole quantity filled is
    // FILLED and anything else is CANCELLED.
    let target = if record.cumulative_filled == record.submitted_qty {
        OrderState::Filled
    } else {
        OrderState::Cancelled
    };

    let mut next = record.advanced(target)?;
    next.cancelled = shares(record.cancelled.raw() + cancelled_qty.raw())?;
    next.remaining = shares(0)?;

    let effects = if cancelled_qty.raw() > 0 {
        vec![ExecutionEffect::ReleaseReservation { qty: cancelled_qty }]
    } else {
        Vec::new()
    };

    Ok(Transition {
        next,
        effects,
        reason: ExecutionReason::CancelReleased,
    })
}

/// The broker refused the cancel: the order is still working, so it returns to
/// `ACK` when nothing has filled and `PARTIAL` when something has.
fn apply_cancel_rejected(
    record: &OrderRecord,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    if record.state != OrderState::PendingCancel {
        return Err(ExecutionError::illegal(record.state, OrderState::Ack));
    }
    let target = if record.cumulative_filled.raw() > 0 {
        OrderState::Partial
    } else {
        OrderState::Ack
    };
    Ok(Transition::quiet(
        record.advanced(target)?,
        ExecutionReason::CancelRefused,
    ))
}

/// Retires the remainder into `cancelled` and releases its reservation. Used by
/// the two rejection paths, which are the only terminal outcomes that keep no
/// working quantity and fill nothing further.
fn retire(
    record: &OrderRecord,
    to: OrderState,
    reason: ExecutionReason,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    let released = record.remaining;
    let mut next = record.advanced(to)?;
    next.cancelled = shares(record.cancelled.raw() + released.raw())?;
    next.remaining = shares(0)?;

    let effects = if released.raw() > 0 {
        vec![ExecutionEffect::ReleaseReservation { qty: released }]
    } else {
        Vec::new()
    };
    Ok(Transition {
        next,
        effects,
        reason,
    })
}

/// Prices a record from the broker's own reported average, for the one
/// situation that needs it: shares are counted that no named fill covers, so
/// no set of exact fill facts prices the whole cumulative.
///
/// `Some(avg)` re-derives the notional over the *whole* `observed_filled`;
/// `None` means the broker reported no average, and then the cost is genuinely
/// UNKNOWN — which is not the previous number, so both fields are cleared
/// rather than left showing a total that omits the unnamed shares
/// (`.claude/rules/principles.md` D). A non-positive average is refused, not
/// adopted.
fn adopt_broker_average(
    next: &mut OrderRecord,
    observed_filled: Qty,
    observed_avg: Option<Price>,
) -> Result<(), ExecutionError> {
    match observed_avg {
        Some(avg) if avg.raw() > 0 => {
            next.filled_notional = Some(notional_of("reconciled.notional", observed_filled, avg)?);
            next.avg_fill_price = Some(avg);
        }
        Some(_) => {
            return Err(ExecutionError::invalid_field(
                "reconciled.avg_fill_price",
                "must be greater than zero",
            ));
        }
        None => {
            next.filled_notional = None;
            next.avg_fill_price = None;
        }
    }
    Ok(())
}

/// `Σ qty × price` over every named fill — the exact integer the Money
/// contract calls authoritative.
///
/// [`None`] only for an empty ledger, which is a ledger that prices nothing;
/// the caller keeps "UNKNOWN" rather than turning it into a zero.
fn exact_named_notional(fills: &FillLedger) -> Result<Option<Money>, ExecutionError> {
    let mut total: Option<Money> = None;
    for fill_id in fills.ids() {
        let Some(facts) = fills.get(fill_id) else {
            // `ids()` yields the ledger's own keys, so this cannot happen;
            // refusing beats an `expect` in a pure reducer.
            return Err(ExecutionError::Conservation("a named fill lost its facts"));
        };
        let added = notional_of("reconciled.exact_notional", facts.qty(), facts.price())?;
        total = Some(match total {
            None => added,
            Some(previous) => {
                if previous.scale() != added.scale() {
                    return Err(ExecutionError::ScaleMismatch("reconciled.exact_notional"));
                }
                Money::new(
                    previous
                        .raw()
                        .checked_add(added.raw())
                        .ok_or(ExecutionError::Overflow("reconciled.exact_notional"))?,
                    added.scale(),
                )?
            }
        });
    }
    Ok(total)
}

/// Reconciliation: the only way out of `UNKNOWN_RECOVERY`.
///
/// Broker truth wins, with one thing it may not do: it may not un-fill shares.
/// A reported cumulative below the local one is a divergence
/// ([`ExecutionError::Conservation`]); a reported cumulative above it is
/// applied and the difference is flagged as
/// [`ExecutionEffect::UnattributedFill`] — real shares whose attribution is
/// unknown (`STRATEGY.md` §14: "귀속 불가 체결은 `UNKNOWN_RECONCILED`").
///
/// When unattributed shares arrive and the broker reports no average, the cost
/// of the position is genuinely unknown, so the average and the notional are
/// cleared rather than left showing a number that is now wrong.
///
/// # The cancelled/working split
///
/// `observed_cancelled` is the broker's cumulative cancelled quantity, and it
/// is the only way a *partial* cancel reaches this record
/// (`GPT-AUTO-CHECK-8c-0007` P1). With `Some(c)` the order's three quantities
/// are taken from broker truth together rather than one at a time:
/// `cancelled = c` and `remaining = submitted − cumulative_filled − c`, so the
/// audit's row — submitted 100, filled 20, cancelled 30, working 50 — is one
/// record rather than a choice between two wrong ones. Four ways that answer
/// can be self-contradictory are refused instead of adopted, each with the
/// record left untouched:
///
/// * `c` below the cancelled quantity already held — cancellation is the
///   broker declaring shares dead, and the dead do not come back to work.
/// * `cumulative_filled + c` above `submitted` — more shares accounted for
///   than were ever ordered.
/// * a working observed state (`ACK`/`PARTIAL`/`PENDING_CANCEL`) with no
///   remainder left — an order working nothing is not working.
/// * a terminal observed state with a remainder left — a sealed order has no
///   shares at the venue.
///
/// The increase `c − cancelled` is released through the ordinary
/// [`ExecutionEffect::ReleaseReservation`], so `IMP-40` §13 still holds in both
/// directions: a cancel *request* frees nothing, and what reconciliation frees
/// is exactly what the broker confirmed cancelled — once, because `c` is
/// cumulative and a repeated answer has no increase in it.
///
/// # Fills held for attribution
///
/// This is also where [`hold_for_attribution`]'s question is answered
/// (`GPT-AUTO-CHECK-0007` P0). With `held` shares waiting and
/// `delta = observed - cumulative`:
///
/// | `delta` | `counted_fill_ids` | what happens |
/// |---|---|---|
/// | `0` | `None`, or `Some` naming every held fill | the broker's cumulative did not move, so every held fill names shares it already counted: re-attribute. The held fills move into [`OrderRecord::fills`], `unattributed_filled` drops by the same quantity, one [`ExecutionEffect::AttributeFill`] per fill, and no quantity or reservation moves. Refused if the held fills name more shares than were left unattributed |
/// | `0` | `Some`, missing a held fill | **nothing moves.** The broker says its cumulative did not grow *and* names a counted set this fill is not in — quantity it does not report. Neither statement is overturned by inference: the record is returned untouched with a [`ExecutionEffect::RequestReconcile`] carrying `IDENTITY_CONTRADICTION` (`GPT-AUTO-CHECK-8c-0007` P0-1) |
/// | `> 0` | `None` | **nothing moves.** The order stays in `UNKNOWN_RECOVERY`, the holding pen keeps its fills, `cumulative_filled`, `remaining`, `unattributed_filled` and the cost are untouched, and a [`ExecutionEffect::RequestReconcile`] asks again with `IDENTITY_INCOMPLETE` |
/// | `> 0` | `Some`, `Σ(held ∖ counted) <= delta` | split by identity: held ∩ counted are re-attributed (`AttributeFill`, no economic effect), held ∖ counted are settled ([`ExecutionEffect::SettleFill`]), and whatever the two do not cover — `delta − Σ(held ∖ counted)` — is booked as [`ExecutionEffect::UnattributedFill`] |
/// | `> 0` | `Some`, `Σ(held ∖ counted) > delta` | [`ExecutionError::Conservation`]; the record is untouched and reconciliation is asked again |
///
/// Whatever the row, a reconciliation that leaves `unattributed_filled == 0`
/// re-derives [`OrderRecord::filled_notional`] as the exact integer
/// `Σ qty × price` over the whole fill ledger and
/// [`OrderRecord::avg_fill_price`] as its `ceil_div` quotient. A broker
/// average is a stand-in for shares nothing names; it does not outlive them
/// (`GPT-AUTO-CHECK-8c-0007` P0-2).
///
/// The third row is `GPT-AUTO-CHECK-8c-0006` P0-5. `delta == held` used to be
/// read as proof that the held fills *are* the new quantity, and it is not: with
/// `cumulative = 60` (`F-1 = 40` named, `20` unattributed), a late `F-2 = 20`
/// that is really the name of those 20, and a genuinely new `F-3 = 20` whose
/// event has not arrived yet, the broker reports 80 and `delta == held == 20`
/// — yet settling `F-2` books the new shares at `F-2`'s price and fee instead
/// of `F-3`'s. Quantity conservation survives that; cost and provenance do not
/// (IN-0053, `IMP-40` §19 "duplicate fill accounting 0"). `delta == 0` stays
/// safe without identity because a cumulative that did not move admits no new
/// quantity at all.
///
/// So above `delta == 0` the answer comes from the broker's own fill identity
/// or it does not come: IN-0024 puts broker truth above local inference, and
/// staying in recovery costs a round trip where guessing costs a mispriced
/// position.
///
/// What the identity list does **not** have to do is account for the whole
/// delta. Shares it leaves over are shares the broker counts and no held fill
/// names — the ordinary `UNKNOWN_RECONCILED` fact of `STRATEGY.md` §14 — so
/// they are booked into `unattributed_filled` with an
/// [`ExecutionEffect::UnattributedFill`], exactly as the `held == 0` branch
/// books them. That is a statement rather than a guess (the broker named the
/// counted set), and it is what stops the audit's counterexample from
/// deadlocking: the fill that owns those shares can still arrive, be held, and
/// be re-attributed by the next `delta == 0` reconciliation. Only held fills
/// claiming **more** than the delta remain a contradiction.
fn apply_reconciled(
    record: &OrderRecord,
    observed: OrderState,
    observed_order_id: Option<&OrderId>,
    observed_filled: Qty,
    observed_avg: Option<Price>,
    observed_cancelled: Option<Qty>,
    counted_fill_ids: Option<&[FillId]>,
) -> Result<Transition<OrderRecord, ExecutionEffect>, ExecutionError> {
    if record.state != OrderState::UnknownRecovery {
        return Err(ExecutionError::illegal(record.state, observed));
    }
    if let (Some(existing), Some(found)) = (&record.order_id, observed_order_id)
        && existing != found
    {
        return Err(ExecutionError::Refused(format!(
            "order id already assigned as {existing}; refusing to reassign to {found}"
        )));
    }
    whole_shares("reconciled.cumulative_filled", observed_filled)?;
    if observed_filled.raw() < 0 {
        return Err(ExecutionError::invalid_field(
            "reconciled.cumulative_filled",
            "must not be negative",
        ));
    }
    if observed_filled.raw() < record.cumulative_filled.raw() {
        return Err(ExecutionError::Conservation(
            "reconciliation may not un-fill shares that already filled",
        ));
    }
    let delta = observed_filled.raw() - record.cumulative_filled.raw();
    if delta > record.remaining.raw() {
        return Err(ExecutionError::Conservation(
            "reconciled fill exceeds the order's own remainder",
        ));
    }

    let expected = match observed {
        OrderState::Ack | OrderState::Rejected => observed_filled.raw() == 0,
        OrderState::Partial => {
            observed_filled.raw() > 0 && observed_filled.raw() < record.submitted_qty.raw()
        }
        OrderState::Filled => observed_filled.raw() == record.submitted_qty.raw(),
        OrderState::Cancelled => observed_filled.raw() < record.submitted_qty.raw(),
        _ => {
            return Err(ExecutionError::illegal(record.state, observed));
        }
    };
    if !expected {
        return Err(ExecutionError::Conservation(
            "reconciled state and cumulative filled quantity disagree",
        ));
    }

    // The broker's cancelled/working split, when it sent one. Validated here
    // and applied below, so a contradictory answer leaves the record untouched
    // rather than half-adopted.
    let reconciled_cancelled = match observed_cancelled {
        None => None,
        Some(cancelled) => {
            whole_shares("reconciled.observed_cancelled", cancelled)?;
            if cancelled.raw() < 0 {
                return Err(ExecutionError::invalid_field(
                    "reconciled.observed_cancelled",
                    "must not be negative",
                ));
            }
            if cancelled.raw() < record.cancelled.raw() {
                return Err(ExecutionError::Conservation(
                    "reconciliation may not un-cancel shares that were already cancelled",
                ));
            }
            let remaining = record
                .submitted_qty
                .raw()
                .checked_sub(observed_filled.raw())
                .and_then(|working| working.checked_sub(cancelled.raw()))
                .ok_or(ExecutionError::Overflow("reconciled.remaining"))?;
            if remaining < 0 {
                return Err(ExecutionError::Conservation(
                    "the filled and cancelled quantities the broker reports exceed the order",
                ));
            }
            // The split and the state the broker reports have to be the same
            // story. `is_terminal` answers both halves: a resting order works
            // a remainder, a sealed one has none.
            if !observed.is_terminal() && remaining == 0 {
                return Err(ExecutionError::Conservation(
                    "a working order with no remainder is not working",
                ));
            }
            if observed.is_terminal() && remaining > 0 {
                return Err(ExecutionError::Conservation(
                    "a terminal order leaves no remainder at the broker",
                ));
            }
            Some((cancelled, remaining))
        }
    };

    let held = record.pending_attribution.total_qty_raw()?;

    // Identity-incomplete: the broker counts shares the snapshot did not, and
    // fills are waiting to be named, but the answer carried no fill identity.
    // Which held fill is the new quantity cannot be read off an aggregate
    // (`GPT-AUTO-CHECK-8c-0006` P0-5), so nothing is judged: not the
    // cumulative, not the remainder, not `unattributed_filled` — the delta is
    // deliberately *not* booked as unattributed, because it may turn out to be
    // a held fill's own shares. The order stays where it is and the broker is
    // asked again, this time for its order detail.
    if held > 0 && delta > 0 && counted_fill_ids.is_none() {
        return Ok(Transition {
            next: record.clone(),
            effects: vec![ExecutionEffect::RequestReconcile {
                reason: format!(
                    "IDENTITY_INCOMPLETE delta={delta} held={held} unattributed={}",
                    record.unattributed_filled.raw()
                ),
            }],
            reason: ExecutionReason::AwaitingReconcile,
        });
    }

    // Identity-contradiction: the broker's cumulative did not move **and** it
    // named the held fills it had already counted — and a held fill is not on
    // that list. The two statements cannot both be true: a fill the broker did
    // not count is quantity it does not report, and a cumulative that did not
    // move admits none. Absorbing it anyway would overturn the broker's own
    // identity statement with a local inference, which is exactly what IN-0024
    // forbids, so nothing is judged and the broker is asked again
    // (`GPT-AUTO-CHECK-8c-0007` P0-1). `counted_fill_ids == None` keeps the
    // quantity-monotonicity reading below: no identity was offered, and a
    // cumulative that did not move admits no new quantity.
    if held > 0
        && delta == 0
        && let Some(counted) = counted_fill_ids
    {
        let uncounted: Vec<&str> = record
            .pending_attribution
            .ids()
            .filter(|held_id| !counted.iter().any(|counted_id| counted_id == *held_id))
            .map(FillId::as_str)
            .collect();
        if !uncounted.is_empty() {
            return Ok(Transition {
                next: record.clone(),
                effects: vec![ExecutionEffect::RequestReconcile {
                    reason: format!(
                        "IDENTITY_CONTRADICTION delta=0 uncounted={} unattributed={}",
                        uncounted.join(","),
                        record.unattributed_filled.raw()
                    ),
                }],
                reason: ExecutionReason::AwaitingReconcile,
            });
        }
    }

    let mut next = record.advanced(observed)?;
    if next.order_id.is_none() {
        next.order_id = observed_order_id.cloned();
    }
    next.cumulative_filled = observed_filled;
    next.remaining = shares(record.remaining.raw() - delta)?;
    if let Some((cancelled, remaining)) = reconciled_cancelled {
        // Broker truth states all three quantities at once; the remainder
        // derived from the fill delta alone does not know about the cancel.
        next.cancelled = cancelled;
        next.remaining = shares(remaining)?;
    }

    let mut effects = Vec::new();
    if held > 0 {
        // Whatever the verdict, the holding pen empties here: these fills have
        // been judged, and a fill judged twice is the defect itself.
        next.pending_attribution = FillLedger::new();
        if delta == 0 {
            // The broker's cumulative did not move, so the held fills name
            // shares it already reported — the ones `unattributed_filled` has
            // been counting. Attribution only: no share, no reservation and no
            // new money changes hands. The cost of those shares is restated,
            // not re-settled: once nothing is unattributed the convergence
            // step below re-derives the notional from the fills' own prices
            // (`GPT-AUTO-CHECK-8c-0007` P0-2).
            if record.unattributed_filled.raw() < held {
                return Err(ExecutionError::Conservation(
                    "the held fills name more shares than reconciliation left unattributed",
                ));
            }
            next.unattributed_filled = shares(record.unattributed_filled.raw() - held)?;
            for fill_id in record.pending_attribution.ids() {
                let Some(facts) = record.pending_attribution.get(fill_id) else {
                    // `ids()` yields the ledger's own keys, so this cannot
                    // happen; refusing beats an `expect` in a pure reducer
                    // (`IMP-CODE-RULES` §10).
                    return Err(ExecutionError::Conservation("a held fill lost its facts"));
                };
                next.fills.record(fill_id.clone(), facts.clone())?;
                effects.push(ExecutionEffect::AttributeFill {
                    fill_id: fill_id.clone(),
                    qty: facts.qty(),
                });
            }
        } else {
            // `delta > 0`. The early return above guarantees the broker sent
            // its fill identity, so each held fill is decided by *name*: one
            // the broker already counted is a late name for shares the
            // snapshot booked, one it did not is new quantity. An empty list
            // is a real answer — "none of these was counted" — and lands every
            // held fill in the settle set, which is what the old `delta ==
            // held` rule assumed without asking.
            let counted = counted_fill_ids.unwrap_or(&[]);
            let mut settled_raw: i64 = 0;
            let mut absorbed_raw: i64 = 0;
            let mut notional = record.filled_notional;
            for fill_id in record.pending_attribution.ids() {
                let Some(facts) = record.pending_attribution.get(fill_id) else {
                    return Err(ExecutionError::Conservation("a held fill lost its facts"));
                };
                next.fills.record(fill_id.clone(), facts.clone())?;

                if counted.iter().any(|counted_id| counted_id == fill_id) {
                    // Already in the broker's cumulative: attribution only,
                    // exactly as the `delta == 0` branch does it. The cost of
                    // these shares was set when they were booked unattributed
                    // and naming them does not re-price them.
                    absorbed_raw = absorbed_raw
                        .checked_add(facts.qty().raw())
                        .ok_or(ExecutionError::Overflow("reconciled.absorbed_qty"))?;
                    effects.push(ExecutionEffect::AttributeFill {
                        fill_id: fill_id.clone(),
                        qty: facts.qty(),
                    });
                    continue;
                }

                // New quantity: settle once, here, with its own exact integer
                // notional — the named facts are a better number than the
                // broker's rounded average, and `avg_fill_price` stays the
                // quotient the settle path defines.
                settled_raw = settled_raw
                    .checked_add(facts.qty().raw())
                    .ok_or(ExecutionError::Overflow("reconciled.settled_qty"))?;
                notional = match notional {
                    // The cost of this order is already UNKNOWN — earlier
                    // reconciliation found shares with no reported average.
                    // Naming one fill does not price the unnamed ones, so
                    // UNKNOWN it stays rather than becoming a total that
                    // silently omits them.
                    None => None,
                    Some(previous) => {
                        let added =
                            notional_of("reconciled.fill_notional", facts.qty(), facts.price())?;
                        if previous.scale() != added.scale() {
                            return Err(ExecutionError::ScaleMismatch("reconciled.fill_notional"));
                        }
                        Some(Money::new(
                            previous
                                .raw()
                                .checked_add(added.raw())
                                .ok_or(ExecutionError::Overflow("reconciled.fill_notional"))?,
                            added.scale(),
                        )?)
                    }
                };
                let Some(fee) = facts.fee() else {
                    return Err(ExecutionError::invalid_field(
                        "fill.fee",
                        "a held fill must state its fee",
                    ));
                };
                effects.push(ExecutionEffect::SettleFill {
                    fill_id: fill_id.clone(),
                    qty: facts.qty(),
                    price: facts.price(),
                    fee,
                });
            }

            if settled_raw > delta {
                // The uncounted held fills claim more new shares than the
                // broker reports. The two statements cannot both be true, and
                // trimming one to fit would be the inference IN-0024 forbids.
                return Err(ExecutionError::Conservation(
                    "the held fills the broker did not count claim more shares \
                     than the reconciled delta",
                ));
            }
            if record.unattributed_filled.raw() < absorbed_raw {
                return Err(ExecutionError::Conservation(
                    "the held fills the broker already counted name more shares than \
                     reconciliation left unattributed",
                ));
            }

            // Whatever the uncounted held fills do not cover is broker-observed
            // quantity that nothing local names yet — the same fact the
            // `held == 0` branch below books, reached with the same evidence.
            // The identity list already said which held fills were counted, so
            // this remainder is a statement, not a guess; and it is what keeps
            // the audit's counterexample from deadlocking, because the fill
            // that owns it can still arrive, be held and be re-attributed by
            // the next `delta == 0` reconciliation.
            let unnamed = delta - settled_raw;
            next.unattributed_filled = shares(
                record
                    .unattributed_filled
                    .raw()
                    .checked_sub(absorbed_raw)
                    .and_then(|kept| kept.checked_add(unnamed))
                    .ok_or(ExecutionError::Overflow("reconciled.unattributed_filled"))?,
            )?;

            if unnamed > 0 {
                // Unnamed shares exist, so no set of named facts prices the
                // whole cumulative. The broker's own average is the only
                // number that covers them, exactly as in the `held == 0`
                // branch — and when it reports none, the cost is UNKNOWN.
                effects.push(ExecutionEffect::UnattributedFill {
                    qty: shares(unnamed)?,
                });
                adopt_broker_average(&mut next, observed_filled, observed_avg)?;
            } else {
                next.filled_notional = notional;
                next.avg_fill_price = match notional {
                    Some(total) => Some(Price::new(
                        ceil_div(total.raw(), observed_filled.raw()),
                        total.scale(),
                    )?),
                    None => None,
                };
            }
        }
    } else if delta > 0 {
        // The effect tells the caller; this field is what survives a restart.
        // Without it the gap between the fill ledger and `cumulative_filled`
        // would be unexplained on reload, and an unexplained gap is
        // indistinguishable from a deleted ledger row
        // (`GPT-AUTO-CHECK-8c-0005` P0-3).
        next.unattributed_filled = shares(
            record
                .unattributed_filled
                .raw()
                .checked_add(delta)
                .ok_or(ExecutionError::Overflow("reconciled.unattributed_filled"))?,
        )?;
        effects.push(ExecutionEffect::UnattributedFill {
            qty: shares(delta)?,
        });
        adopt_broker_average(&mut next, observed_filled, observed_avg)?;
    }

    // Cost provenance converges when identity does.
    //
    // While shares are unattributed no set of named facts prices the whole
    // cumulative, so the broker's rounded average stands in for all of it
    // ([`adopt_broker_average`]). The moment every share is named again, that
    // stand-in is no longer the best number available: the authoritative one
    // is the one this module's Money contract names — the exact integer
    // `Σ qty × price` over the whole fill ledger — and the displayed average
    // is its `ceil_div` quotient. Leaving the provisional aggregate in place
    // would make a broker-rounded number permanently authoritative over facts
    // that contradict it (`GPT-AUTO-CHECK-8c-0007` P0-2, IN-0053).
    //
    // Nothing is re-settled: no quantity, no reservation and no effect. Only
    // the cost of shares already counted is restated at the price their own
    // fills stated. The ledger total is compared rather than assumed, so the
    // restatement happens only when the fills really do cover the cumulative.
    if next.unattributed_filled.raw() == 0
        && next.cumulative_filled.raw() > 0
        && next.fills.total_qty_raw()? == next.cumulative_filled.raw()
    {
        let exact = exact_named_notional(&next.fills)?;
        next.avg_fill_price = match exact {
            Some(total) => Some(Price::new(
                ceil_div(total.raw(), next.cumulative_filled.raw()),
                total.scale(),
            )?),
            None => None,
        };
        next.filled_notional = exact;
    }

    // Only the *increase* is released: `observed_cancelled` is cumulative, so
    // an answer repeating a figure already held frees nothing a second time.
    if let Some((cancelled, _)) = reconciled_cancelled {
        let released = cancelled
            .raw()
            .checked_sub(record.cancelled.raw())
            .ok_or(ExecutionError::Overflow("reconciled.released"))?;
        if released > 0 {
            effects.push(ExecutionEffect::ReleaseReservation {
                qty: shares(released)?,
            });
        }
    }

    // A terminal state with no split reported retires whatever is still
    // working. With a split there is nothing left to retire — the checks above
    // refused a terminal answer that kept a remainder — so this is a no-op
    // rather than a second release of the same shares.
    if matches!(observed, OrderState::Cancelled | OrderState::Rejected) {
        let released = next.remaining;
        next.cancelled = shares(next.cancelled.raw() + released.raw())?;
        next.remaining = shares(0)?;
        if released.raw() > 0 {
            effects.push(ExecutionEffect::ReleaseReservation { qty: released });
        }
    }

    Ok(Transition {
        next,
        effects,
        reason: ExecutionReason::Reconciled,
    })
}
