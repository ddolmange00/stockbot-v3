//! Validated cross-process messages (IN-0012 P0-4).
//!
//! proto3 has no `required`: every string defaults to `""`, every enum to
//! `UNSPECIFIED`, every nested message to absent, and a decode of hostile or
//! simply buggy bytes succeeds. The raw [`crate::ipc`] structs are therefore a
//! transport shape, **not** a domain shape — nothing on an execution path may
//! consume them directly.
//!
//! This module is the only sanctioned door in. Each `TryFrom<ipc::X>` validates
//! every field before the message becomes a typed value:
//!
//! * ids are non-blank;
//! * `market`, `execution_mode`, `order_state`, `writer` parse through their
//!   `code_enum` (`from_code`), so an unknown string fails instead of defaulting;
//! * `Side`/`OrderKind` reject `UNSPECIFIED` — that is what an *unset* field
//!   looks like on the wire, and reading it as BUY would invent an order;
//! * quantities are positive, prices non-negative (limit prices positive);
//! * `package_hash`/`fingerprint` are 64 lower-case hex characters;
//! * `Pit4` and `OrderingKey` must be present and internally consistent.
//!
//! Failures are [`DomainError`], never a substituted default.

use crate::error::DomainError;
use crate::exec_mode::ExecutionMode;
use crate::execution::OrderState;
use crate::instrument::InstrumentId;
use crate::ipc;
use crate::market::MarketId;
use crate::numeric::{Fixed, Money, Price, Qty};
use crate::sqlite::WriterId;
use crate::time::{OrderingKey, Pit4};

/// Entity kinds a [`StateTransitionV1`] may describe.
///
/// `CANDIDATE`/`ENTRY`/`ORDER`/`RECONCILE` have a `code_enum` that owns their
/// state vocabulary and is checked here. `SCENARIO` is a revision event
/// ([`crate::scenario::ScenarioRevisionKind`]) or a revision number
/// (`STRATEGY.md:195`). `POSITION` and `CAPITAL` have no domain enum yet — their
/// state machines arrive with S8 D — so their states are only checked for being
/// non-blank; that gap is deliberate and visible rather than a silent accept-all.
const TRANSITION_DOMAINS: [&str; 7] = [
    "CANDIDATE",
    "SCENARIO",
    "ENTRY",
    "ORDER",
    "RECONCILE",
    "POSITION",
    "CAPITAL",
];

fn invalid(field: &str, reason: &str) -> DomainError {
    DomainError::InvalidField {
        field: field.to_string(),
        reason: reason.to_string(),
    }
}

fn missing(field: &str) -> DomainError {
    DomainError::MissingField(field.to_string())
}

fn required_text(field: &str, value: String) -> Result<String, DomainError> {
    if value.trim().is_empty() {
        return Err(invalid(field, "must not be blank"));
    }
    Ok(value)
}

/// 64 lower-case hex characters — the shape every sha256 in this system has.
fn required_sha256_hex(field: &str, value: String) -> Result<String, DomainError> {
    let looks_right = value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if !looks_right {
        return Err(invalid(field, "must be 64 lower-case hex characters"));
    }
    Ok(value)
}

fn required_fixed(field: &str, value: Option<ipc::Fixed>) -> Result<Fixed, DomainError> {
    Fixed::try_from(value.ok_or_else(|| missing(field))?)
}

fn positive_qty(field: &str, value: Option<ipc::Fixed>) -> Result<Qty, DomainError> {
    let qty = required_fixed(field, value)?;
    if qty.raw() <= 0 {
        return Err(invalid(field, "must be greater than zero"));
    }
    Ok(qty)
}

fn non_negative(field: &str, value: Option<ipc::Fixed>) -> Result<Fixed, DomainError> {
    let amount = required_fixed(field, value)?;
    if amount.raw() < 0 {
        return Err(invalid(field, "must not be negative"));
    }
    Ok(amount)
}

fn required_pit(field: &str, value: Option<ipc::Pit4>) -> Result<Pit4, DomainError> {
    Pit4::try_from(value.ok_or_else(|| missing(field))?)
}

fn required_ordering(
    field: &str,
    value: Option<ipc::OrderingKey>,
) -> Result<OrderingKey, DomainError> {
    OrderingKey::try_from(value.ok_or_else(|| missing(field))?)
}

fn required_side(field: &str, value: i32) -> Result<ipc::Side, DomainError> {
    match ipc::Side::try_from(value) {
        Ok(ipc::Side::Unspecified) | Err(_) => Err(invalid(field, "must be SIDE_BUY or SIDE_SELL")),
        Ok(side) => Ok(side),
    }
}

impl TryFrom<ipc::OrderingKey> for OrderingKey {
    type Error = DomainError;

    /// The wire carries `priority_class` as `uint32`; the domain contract is a
    /// `u8`, and `stable_id` is the final determinism guarantee so it may not be
    /// blank.
    fn try_from(wire: ipc::OrderingKey) -> Result<Self, Self::Error> {
        let priority_class = u8::try_from(wire.priority_class)
            .map_err(|_| invalid("stock.ipc.v1.OrderingKey.priority_class", "must fit in u8"))?;
        let stable_id = required_text("stock.ipc.v1.OrderingKey.stable_id", wire.stable_id)?;
        Ok(OrderingKey {
            engine_delivery_seq: wire.engine_delivery_seq,
            priority_class,
            source_seq: wire.source_seq,
            stable_id,
        })
    }
}

/// Validated `OrderIntent`: what `stock-runtime` hands to `stock-execd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderIntentV1 {
    /// Intent id.
    pub intent_id: String,
    /// Deduplication key for the broker submission.
    pub idempotency_key: String,
    /// Account the order belongs to.
    pub account_id: String,
    /// Market adapter to use.
    pub market: MarketId,
    /// Canonical instrument identity.
    pub instrument_id: InstrumentId,
    /// BUY or SELL.
    pub side: ipc::Side,
    /// MARKET or LIMIT.
    pub kind: ipc::OrderKind,
    /// Quantity, strictly positive.
    pub qty: Qty,
    /// Present for LIMIT, absent for MARKET.
    pub limit_price: Option<Price>,
    /// Scenario that authorized the order.
    pub scenario_id: String,
    /// Immutable scenario revision.
    pub scenario_revision: u32,
    /// Strategy package the position will be pinned to.
    pub strategy_package_id: String,
    /// Package hash at entry.
    pub package_hash: String,
    /// Entry decision id.
    pub entry_decision_id: String,
    /// Execution authority mode.
    pub execution_mode: ExecutionMode,
    /// Four PIT clocks.
    pub pit: Pit4,
    /// Causal ordering key.
    pub ordering: OrderingKey,
}

impl TryFrom<ipc::OrderIntent> for OrderIntentV1 {
    type Error = DomainError;

    fn try_from(wire: ipc::OrderIntent) -> Result<Self, Self::Error> {
        let kind = match ipc::OrderKind::try_from(wire.kind) {
            Ok(ipc::OrderKind::Unspecified) | Err(_) => {
                return Err(invalid(
                    "stock.ipc.v1.OrderIntent.kind",
                    "must be ORDER_KIND_MARKET or ORDER_KIND_LIMIT",
                ));
            }
            Ok(kind) => kind,
        };

        let limit_price = match (kind, wire.limit_price) {
            (ipc::OrderKind::Limit, Some(price)) => {
                let price = Fixed::try_from(price)?;
                if price.raw() <= 0 {
                    return Err(invalid(
                        "stock.ipc.v1.OrderIntent.limit_price",
                        "a limit price must be greater than zero",
                    ));
                }
                Some(price)
            }
            (ipc::OrderKind::Limit, None) => {
                return Err(missing("stock.ipc.v1.OrderIntent.limit_price"));
            }
            (ipc::OrderKind::Market, Some(_)) => {
                return Err(invalid(
                    "stock.ipc.v1.OrderIntent.limit_price",
                    "a market order must not carry a limit price",
                ));
            }
            (ipc::OrderKind::Market, None) => None,
            // `Unspecified` was rejected above; this arm cannot be reached.
            (ipc::OrderKind::Unspecified, _) => {
                return Err(invalid(
                    "stock.ipc.v1.OrderIntent.kind",
                    "must be ORDER_KIND_MARKET or ORDER_KIND_LIMIT",
                ));
            }
        };

        Ok(OrderIntentV1 {
            intent_id: required_text("stock.ipc.v1.OrderIntent.intent_id", wire.intent_id)?,
            idempotency_key: required_text(
                "stock.ipc.v1.OrderIntent.idempotency_key",
                wire.idempotency_key,
            )?,
            account_id: required_text("stock.ipc.v1.OrderIntent.account_id", wire.account_id)?,
            market: MarketId::from_code(&wire.market)?,
            instrument_id: InstrumentId::new(wire.instrument_id)?,
            side: required_side("stock.ipc.v1.OrderIntent.side", wire.side)?,
            kind,
            qty: positive_qty("stock.ipc.v1.OrderIntent.qty", wire.qty)?,
            limit_price,
            scenario_id: required_text("stock.ipc.v1.OrderIntent.scenario_id", wire.scenario_id)?,
            scenario_revision: wire.scenario_revision,
            strategy_package_id: required_text(
                "stock.ipc.v1.OrderIntent.strategy_package_id",
                wire.strategy_package_id,
            )?,
            package_hash: required_sha256_hex(
                "stock.ipc.v1.OrderIntent.package_hash",
                wire.package_hash,
            )?,
            entry_decision_id: required_text(
                "stock.ipc.v1.OrderIntent.entry_decision_id",
                wire.entry_decision_id,
            )?,
            execution_mode: ExecutionMode::from_code(&wire.execution_mode)?,
            pit: required_pit("stock.ipc.v1.OrderIntent.pit", wire.pit)?,
            ordering: required_ordering("stock.ipc.v1.OrderIntent.ordering", wire.ordering)?,
        })
    }
}

/// Validated `FillEvent`: broker fill truth reported by `stock-execd`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FillEventV1 {
    /// Our fill id.
    pub fill_id: String,
    /// Order the fill belongs to.
    pub order_id: String,
    /// Intent the order came from.
    pub intent_id: String,
    /// Account.
    pub account_id: String,
    /// Instrument.
    pub instrument_id: InstrumentId,
    /// BUY or SELL.
    pub side: ipc::Side,
    /// Filled quantity, strictly positive.
    pub qty: Qty,
    /// Fill price, non-negative.
    pub price: Price,
    /// Fee charged, non-negative.
    pub fee: Money,
    /// Resulting order state.
    pub order_state: OrderState,
    /// Four PIT clocks.
    pub pit: Pit4,
    /// Causal ordering key.
    pub ordering: OrderingKey,
}

impl TryFrom<ipc::FillEvent> for FillEventV1 {
    type Error = DomainError;

    fn try_from(wire: ipc::FillEvent) -> Result<Self, Self::Error> {
        Ok(FillEventV1 {
            fill_id: required_text("stock.ipc.v1.FillEvent.fill_id", wire.fill_id)?,
            order_id: required_text("stock.ipc.v1.FillEvent.order_id", wire.order_id)?,
            intent_id: required_text("stock.ipc.v1.FillEvent.intent_id", wire.intent_id)?,
            account_id: required_text("stock.ipc.v1.FillEvent.account_id", wire.account_id)?,
            instrument_id: InstrumentId::new(wire.instrument_id)?,
            side: required_side("stock.ipc.v1.FillEvent.side", wire.side)?,
            qty: positive_qty("stock.ipc.v1.FillEvent.qty", wire.qty)?,
            price: non_negative("stock.ipc.v1.FillEvent.price", wire.price)?,
            fee: non_negative("stock.ipc.v1.FillEvent.fee", wire.fee)?,
            order_state: OrderState::from_code(&wire.order_state)?,
            pit: required_pit("stock.ipc.v1.FillEvent.pit", wire.pit)?,
            ordering: required_ordering("stock.ipc.v1.FillEvent.ordering", wire.ordering)?,
        })
    }
}

/// Validated `PositionEvent`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionEventV1 {
    /// Position id.
    pub position_id: String,
    /// Account.
    pub account_id: String,
    /// Instrument.
    pub instrument_id: InstrumentId,
    /// Held quantity. Zero is legal — a closed position is a real event.
    pub qty: Qty,
    /// Average price, non-negative.
    pub avg_price: Price,
    /// The single strategy that manages this lot.
    pub management_owner_strategy: String,
    /// Scenario the position is attributed to.
    pub originating_scenario_id: String,
    /// Immutable revision of that scenario.
    pub originating_scenario_revision: u32,
    /// Four PIT clocks.
    pub pit: Pit4,
    /// Causal ordering key.
    pub ordering: OrderingKey,
}

impl TryFrom<ipc::PositionEvent> for PositionEventV1 {
    type Error = DomainError;

    fn try_from(wire: ipc::PositionEvent) -> Result<Self, Self::Error> {
        Ok(PositionEventV1 {
            position_id: required_text("stock.ipc.v1.PositionEvent.position_id", wire.position_id)?,
            account_id: required_text("stock.ipc.v1.PositionEvent.account_id", wire.account_id)?,
            instrument_id: InstrumentId::new(wire.instrument_id)?,
            // Unlike an order quantity, 0 means "flat", which must stay reportable.
            qty: non_negative("stock.ipc.v1.PositionEvent.qty", wire.qty)?,
            avg_price: non_negative("stock.ipc.v1.PositionEvent.avg_price", wire.avg_price)?,
            management_owner_strategy: required_text(
                "stock.ipc.v1.PositionEvent.management_owner_strategy",
                wire.management_owner_strategy,
            )?,
            originating_scenario_id: required_text(
                "stock.ipc.v1.PositionEvent.originating_scenario_id",
                wire.originating_scenario_id,
            )?,
            originating_scenario_revision: wire.originating_scenario_revision,
            pit: required_pit("stock.ipc.v1.PositionEvent.pit", wire.pit)?,
            ordering: required_ordering("stock.ipc.v1.PositionEvent.ordering", wire.ordering)?,
        })
    }
}

/// Validated `HumanCommand` (durable-before-action intake).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HumanCommandV1 {
    /// Command id.
    pub command_id: String,
    /// Command kind, owned by the surface vocabulary.
    pub kind: String,
    /// Who issued it.
    pub issued_by: String,
    /// When it was issued (ns since unix epoch).
    pub issued_at_ns: i64,
    /// Raw payload; `{}` for a command with no arguments.
    pub payload_json: String,
    /// Causal ordering key.
    pub ordering: OrderingKey,
}

impl TryFrom<ipc::HumanCommand> for HumanCommandV1 {
    type Error = DomainError;

    fn try_from(wire: ipc::HumanCommand) -> Result<Self, Self::Error> {
        Ok(HumanCommandV1 {
            command_id: required_text("stock.ipc.v1.HumanCommand.command_id", wire.command_id)?,
            kind: required_text("stock.ipc.v1.HumanCommand.kind", wire.kind)?,
            issued_by: required_text("stock.ipc.v1.HumanCommand.issued_by", wire.issued_by)?,
            issued_at_ns: wire.issued_at_ns,
            payload_json: required_text(
                "stock.ipc.v1.HumanCommand.payload_json",
                wire.payload_json,
            )?,
            ordering: required_ordering("stock.ipc.v1.HumanCommand.ordering", wire.ordering)?,
        })
    }
}

/// Validated `Heartbeat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeartbeatV1 {
    /// Which single-writer role is alive.
    pub writer: WriterId,
    /// Process id.
    pub pid: u32,
    /// Send time (ns since unix epoch).
    pub sent_at_ns: i64,
    /// Monotonic sequence per writer.
    pub sequence: u64,
    /// Execution authority the writer is running under.
    pub execution_mode: ExecutionMode,
}

impl TryFrom<ipc::Heartbeat> for HeartbeatV1 {
    type Error = DomainError;

    fn try_from(wire: ipc::Heartbeat) -> Result<Self, Self::Error> {
        if wire.pid == 0 {
            return Err(invalid("stock.ipc.v1.Heartbeat.pid", "must be non-zero"));
        }
        Ok(HeartbeatV1 {
            writer: WriterId::from_code(&wire.writer)?,
            pid: wire.pid,
            sent_at_ns: wire.sent_at_ns,
            sequence: wire.sequence,
            execution_mode: ExecutionMode::from_code(&wire.execution_mode)?,
        })
    }
}

/// Validated `StateTransition` (the durable decision event).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateTransitionV1 {
    /// Which state machine moved: `CANDIDATE`, `ENTRY`, `ORDER` or `RECONCILE`.
    pub entity_kind: String,
    /// Identity of the entity.
    pub entity_id: String,
    /// Previous state code, parsed with that machine's enum.
    pub from_state: String,
    /// New state code, parsed with that machine's enum.
    pub to_state: String,
    /// Why it moved.
    pub reason: String,
    /// Decision semantic fingerprint (64 hex).
    pub fingerprint: String,
    /// Four PIT clocks.
    pub pit: Pit4,
    /// Causal ordering key.
    pub ordering: OrderingKey,
}

/// Parses `state` with the enum that owns `entity_kind`'s vocabulary.
///
/// Cross-checking here is what stops an entry state (`ORDER_PENDING`) from being
/// written into an order transition, which would silently corrupt the tape.
fn state_in_domain(entity_kind: &str, field: &str, state: String) -> Result<String, DomainError> {
    use crate::candidate::CandidateState;
    use crate::entry::EntryState;
    use crate::reconcile::ReconcileState;
    use crate::reservation::ReservationSagaState;
    use crate::scenario::ScenarioRevisionKind;

    match entity_kind {
        "CANDIDATE" => CandidateState::from_code(&state).map(|_| state),
        "ENTRY" => EntryState::from_code(&state).map(|_| state),
        "ORDER" => OrderState::from_code(&state).map(|_| state),
        "RECONCILE" => ReconcileState::from_code(&state).map(|_| state),
        // Capital moves along the allocation saga axis. The class axis is not a
        // transition domain: a promotion is a class change on a live
        // reservation, not a state change of one.
        "CAPITAL" => ReservationSagaState::from_code(&state).map(|_| state),
        // A scenario moves by revision event, or simply to the next revision.
        "SCENARIO" => {
            if ScenarioRevisionKind::from_code(&state).is_ok() || state.parse::<u32>().is_ok() {
                Ok(state)
            } else {
                Err(DomainError::UnknownCode(state))
            }
        }
        // No enum yet (S8 D position reducer). Non-blank is all this layer can
        // honestly assert.
        "POSITION" => required_text(field, state),
        other => Err(DomainError::UnknownCode(other.to_string())),
    }
}

impl TryFrom<ipc::StateTransition> for StateTransitionV1 {
    type Error = DomainError;

    fn try_from(wire: ipc::StateTransition) -> Result<Self, Self::Error> {
        let entity_kind =
            required_text("stock.ipc.v1.StateTransition.entity_kind", wire.entity_kind)?;
        if !TRANSITION_DOMAINS.contains(&entity_kind.as_str()) {
            return Err(invalid(
                "stock.ipc.v1.StateTransition.entity_kind",
                "must be CANDIDATE, ENTRY, ORDER or RECONCILE",
            ));
        }
        Ok(StateTransitionV1 {
            entity_id: required_text("stock.ipc.v1.StateTransition.entity_id", wire.entity_id)?,
            from_state: state_in_domain(
                &entity_kind,
                "stock.ipc.v1.StateTransition.from_state",
                wire.from_state,
            )?,
            to_state: state_in_domain(
                &entity_kind,
                "stock.ipc.v1.StateTransition.to_state",
                wire.to_state,
            )?,
            reason: required_text("stock.ipc.v1.StateTransition.reason", wire.reason)?,
            fingerprint: required_sha256_hex(
                "stock.ipc.v1.StateTransition.fingerprint",
                wire.fingerprint,
            )?,
            pit: required_pit("stock.ipc.v1.StateTransition.pit", wire.pit)?,
            ordering: required_ordering("stock.ipc.v1.StateTransition.ordering", wire.ordering)?,
            entity_kind,
        })
    }
}
