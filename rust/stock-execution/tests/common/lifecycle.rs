//! One fixture for the twelve end-to-end lifecycle rows of
//! `plan/impl/IMP-40-LIFECYCLE.md` §19, plus the eight acceptance assertions
//! that document names right under it.
//!
//! Nothing here is new behaviour. Every function composes the public API of
//! `stock-position`, `stock-execution` and `stock-runtime` that the W5–W13
//! goldens already pin one module at a time; what this module adds is the
//! *shape of a row*: a starting state, a literal event sequence, and the
//! acceptance run that every row ends with.
//!
//! # The price grid
//!
//! Scale 2 on the KR grid, exactly as `golden_bridge.rs` uses it: raw `10_000`
//! is 100.00 KRW, which is inside the `< 2,000` KRW band whose tick is 1 KRW,
//! so every limit in these goldens is a multiple of raw `100` and therefore
//! already tick-aligned. Quantities are whole shares (`scale == 0`).
//!
//! # The two position fixtures
//!
//! * [`ladder_lot`] — 100 shares at 100.00, stop 95.00, 1R budget 800.00, one
//!   planned ladder rung (98.00 × 100). Committed risk at open is
//!   `1,000.00 − 100 × 95.00 = 500.00`, so the headroom is 300.00 and the rung
//!   sizes to `300.00 / (98.00 − 95.00) = 100` shares — the whole planned leg.
//!   With that leg resting the total committed risk is exactly the budget,
//!   which is what makes the partial-fill row a boundary case rather than a
//!   comfortable one.
//! * [`tp_lot`] — the same 100 shares with no add plan and a 500.00 budget, so
//!   the §7-1 ladder is the only thing moving. `R = 100.00 − 95.00 = 5.00`,
//!   TP1 fires at `entry + 1.0R = 105.00` for `floor(100 × 40%) = 40` shares.

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey, Pit4};
use stock_execution::attribution::{
    AllocationRule, BrokerFill, VirtualFillAllocation, allocate_fill,
};
use stock_execution::idempotency::IdempotencyDisposition;
use stock_execution::lot::{LotApplied, LotId, LotLedger};
use stock_execution::netting::{
    AccountKey, IntentId, NettingError, NettingResult, StrategyId, StrategyIntent, net_intents,
};
use stock_execution::order::{
    ExecutionReason, OrderEvent, OrderIntent, OrderRecord, TimeInForce, reduce_order,
};
use stock_execution::preflight::{
    ApprovalEvidence, BrokerSnapshot, CapitalAccountSnapshot, InstrumentStatus, MarketState,
    PositionTruth, PreflightClock, PreflightDeny, PreflightIntent, PreflightPermit,
    StaleThresholds, preflight,
};
use stock_position::{
    FillId, HoldPolicy, LadderRung, LadderStage, ManageFacts, ManageFactsInput, OrderId,
    PlannedLadder, PolicyContext, PositionError, PositionEvent, PositionIntent, PositionOpen,
    PositionPolicy, PositionState, PromotionGate, Purpose, Reservation, ReservationClass, RungId,
    RungKind, Side, Sleeve, StrategyParams, StrategyPolicy, Transition, reduce_position,
};
use stock_runtime::event::{EngineEvent, EventId, EventPayloadKind, SourceRevision};

/// The kill latch, re-exported so each golden imports it from one place.
pub use stock_position::KillState;

// ── the grid ─────────────────────────────────────────────────────────────────

/// Price/money scale. Raw `10_000` is 100.00 KRW.
pub const SCALE: u8 = 2;
/// One second in nanoseconds.
pub const SEC_NS: i64 = 1_000_000_000;
/// One minute in nanoseconds.
pub const MIN_NS: i64 = 60 * SEC_NS;
/// The engine clock every gate in these goldens is asked at.
pub const NOW_NS: i64 = 1_700_000_000_000_000_000;
/// Quote tolerance handed to [`StaleThresholds::lifecycle_17`].
pub const QUOTE_TOLERANCE_NS: i64 = 2 * SEC_NS;
/// Broker lot size; every quantity here is a multiple of it.
pub const LOT_SIZE: i64 = 10;
/// The one KR account these rows trade.
pub const ACCOUNT_ID: &str = "KR-ACCT-1";
/// The US account that must never share a batch with it.
pub const US_ACCOUNT_ID: &str = "US-ACCT-1";
/// Position revision every intent is built on.
pub const POSITION_REVISION: u64 = 7;
/// Package hash of the entry package.
pub const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// Package hash of the upgraded package (row 08).
pub const PACKAGE_HASH_V2: &str =
    "fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210";

/// Cost basis at entry, 100.00.
pub const ENTRY: i64 = 10_000;
/// Structural stop at entry, 95.00.
pub const STOP: i64 = 9_500;
/// Planned ladder rung price, 98.00.
pub const LADDER_PRICE: i64 = 9_800;
/// TP1 level, `entry + 1.0R` = 105.00.
pub const TP1_PRICE: i64 = 10_500;
/// Frozen 1R budget of [`ladder_lot`], 800.00.
pub const LADDER_BUDGET_1R: i64 = 80_000;
/// Frozen 1R budget of [`tp_lot`], 500.00.
pub const TP_BUDGET_1R: i64 = 50_000;
/// Shares both position fixtures open with.
pub const OPEN_QTY: i64 = 100;

// ── small constructors ───────────────────────────────────────────────────────

/// A price on the KR scale-2 grid.
pub fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

/// Money on the same grid as the prices, so `qty × price` is exact.
pub fn money(raw: i64) -> Money {
    Money::new(raw, SCALE).expect("money")
}

/// Whole shares.
pub fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

/// A causal key. Strictly increasing `seq` is what the position reducer's
/// ordering gate reads.
pub fn ordering(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

/// The KR instrument every row trades.
pub fn instrument() -> InstrumentId {
    InstrumentId::new("KR-005930").expect("instrument")
}

/// A US instrument, used only to prove a KR batch refuses it.
pub fn us_instrument() -> InstrumentId {
    InstrumentId::new("US-AAPL").expect("instrument")
}

/// The KR account key.
pub fn account() -> AccountKey {
    AccountKey::new(ACCOUNT_ID, MarketId::Kr).expect("account")
}

/// The US account key.
pub fn us_account() -> AccountKey {
    AccountKey::new(US_ACCOUNT_ID, MarketId::Us).expect("account")
}

/// A netting intent id.
pub fn intent_id(id: &str) -> IntentId {
    IntentId::new(id).expect("intent id")
}

/// A lot id.
pub fn lot_id(id: &str) -> LotId {
    LotId::new(id).expect("lot id")
}

/// A broker order id.
pub fn order_id(id: &str) -> OrderId {
    OrderId::new(id).expect("order id")
}

/// A broker fill id.
pub fn fill_id(id: &str) -> FillId {
    FillId::new(id).expect("fill id")
}

/// A planned rung id.
pub fn rung_id(id: &str) -> RungId {
    RungId::new(id).expect("rung id")
}

/// Four PIT clocks derived from one base instant.
pub fn pit(base: i64) -> Pit4 {
    Pit4::new(base, base, base + 100_000_000, base + 200_000_000).expect("pit")
}

/// The provenance of the entry package.
pub fn pin(strategy: &str) -> PositionPin {
    pin_with(strategy, PACKAGE_HASH, "1.0.0", 3, "dec-1")
}

/// The provenance of the upgraded package: same strategy, other build.
pub fn pin_v2(strategy: &str) -> PositionPin {
    pin_with(strategy, PACKAGE_HASH_V2, "2.0.0", 4, "dec-2")
}

/// A pin with every field a package upgrade would move spelled out.
pub fn pin_with(
    strategy: &str,
    package_hash: &str,
    package_version: &str,
    scenario_revision: u32,
    decision: &str,
) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        package_hash.to_string(),
        package_version.to_string(),
        format!("scn-{strategy}"),
        scenario_revision,
        "pm.v1".to_string(),
        format!("{decision}-{strategy}"),
        strategy.to_string(),
    )
    .expect("position pin")
}

// ── netting → order → preflight ──────────────────────────────────────────────

/// One strategy intent on the KR account and instrument.
#[allow(clippy::too_many_arguments)]
pub fn strategy_intent(
    id: &str,
    strategy: &str,
    owner: PositionPin,
    lot: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
    seq: u64,
) -> StrategyIntent {
    StrategyIntent::new(
        intent_id(id),
        StrategyId::new(strategy).expect("strategy id"),
        owner,
        Some(lot_id(lot)),
        account(),
        instrument(),
        side,
        shares(qty),
        limit,
        ordering(seq),
    )
    .expect("strategy intent")
}

/// One intent netted on its own, so the broker delta *is* that intent and the
/// intent is its only carrier. Every row that needs an `ExecutedAllocation`
/// goes through here: the type has no literal form outside the crate.
pub fn solo(
    id: &str,
    strategy: &str,
    owner: PositionPin,
    lot: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
) -> NettingResult {
    let intents = vec![strategy_intent(
        id, strategy, owner, lot, side, qty, limit, 1,
    )];
    net_intents(&account(), &instrument(), &intents).expect("netting")
}

/// The one order intent a netted batch produces, carried by `carrier`.
pub fn order_intent(netted: &NettingResult, carrier: &str, revision: u32) -> OrderIntent {
    OrderIntent::from_broker_order(
        netted.broker_delta().expect("broker delta"),
        netted,
        &intent_id(carrier),
        revision,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent")
}

/// The narrow view the gate checks.
pub fn view(intent: &OrderIntent, purpose: Purpose, mode: ExecutionMode) -> PreflightIntent {
    PreflightIntent::from_order_intent(intent, MarketId::Kr, purpose, mode).expect("preflight view")
}

/// `INTENT -> PREFLIGHT -> SUBMITTED(broker_id) -> ACK`.
pub fn resting(intent: OrderIntent, broker_id: &str) -> OrderRecord {
    let record = OrderRecord::new(intent).expect("record");
    let record = reduce_order(&record, &OrderEvent::PreflightPassed)
        .expect("preflight")
        .next;
    let record = reduce_order(
        &record,
        &OrderEvent::Submitted {
            order_id: order_id(broker_id),
        },
    )
    .expect("submit")
    .next;
    reduce_order(&record, &OrderEvent::Ack).expect("ack").next
}

/// A broker fill event.
pub fn fill_event(id: &str, qty: i64, at: i64, fee: i64) -> OrderEvent {
    OrderEvent::Fill {
        fill_id: fill_id(id),
        qty: shares(qty),
        price: price(at),
        fee: money(fee),
    }
}

/// A broker reconciliation answer.
///
/// `cancelled` is the broker's **cumulative** cancelled quantity — the field
/// that lets one record hold a partial cancel (`GPT-AUTO-CHECK-8c-0007` P1).
/// `None` is the answer of a broker that reported no cancelled/working split
/// and is what every row before 13 sends.
pub fn reconciled_event(
    observed: OrderState,
    cumulative_filled: i64,
    avg: i64,
    cancelled: Option<i64>,
) -> OrderEvent {
    OrderEvent::ReconcileResolved {
        observed,
        order_id: None,
        cumulative_filled: shares(cumulative_filled),
        avg_fill_price: Some(price(avg)),
        observed_cancelled: cancelled.map(shares),
        counted_fill_ids: None,
    }
}

/// Applies `event` and hands back the advanced record together with the reason,
/// so a row can assert both without restating the call.
pub fn advance(record: &OrderRecord, event: &OrderEvent) -> (OrderRecord, ExecutionReason) {
    let transition = reduce_order(record, event).expect("order transition");
    (transition.next, transition.reason)
}

/// The `VIRTUAL_FILL_ALLOCATION` rows one broker fill produces for one netted
/// batch. `side` is the order's side, which is what the ledger's fill identity
/// is built from.
pub fn allocation(
    netted: &NettingResult,
    fill: &str,
    broker_id: &str,
    side: Side,
    qty: i64,
    at: i64,
    fee: i64,
) -> Vec<VirtualFillAllocation> {
    allocate_fill(
        &BrokerFill {
            fill_id: fill_id(fill),
            order_id: order_id(broker_id),
            side,
            qty: shares(qty),
            price: price(at),
            fee: money(fee),
        },
        netted.executed_allocation(),
        order_id(broker_id),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocation")
}

// ── the gate ─────────────────────────────────────────────────────────────────

/// The world `preflight` is asked about, with one healthy default per field so
/// a row states only what it is varying.
#[derive(Clone, Copy, Debug)]
pub struct Gate {
    /// Kill latch as the market state reports it.
    pub kill: KillState,
    /// Instant of the last market event, for the §17 stale tiers.
    pub last_market_event_ns: i64,
    /// Market data quality.
    pub market_quality: Quality,
    /// Broker account truth.
    pub account_truth: Quality,
    /// Instrument tradability.
    pub instrument_status: InstrumentStatus,
    /// Cash the account reports, raw on the price grid.
    pub cash_available: i64,
    /// Cash the account has already committed.
    pub cash_reserved: i64,
    /// What reconciliation says about this instrument's holding.
    pub truth: Option<PositionTruth>,
}

impl Gate {
    /// Everything healthy, a `BOT_OWNED` holding, and cash for ten of these
    /// orders.
    pub fn healthy() -> Gate {
        Gate {
            kill: KillState::Clear,
            last_market_event_ns: NOW_NS - SEC_NS,
            market_quality: Quality::Healthy,
            account_truth: Quality::Healthy,
            instrument_status: InstrumentStatus::Tradable,
            cash_available: 10_000_000,
            cash_reserved: 0,
            truth: Some(bot_owned_truth()),
        }
    }

    /// Runs the thirteen checks. A `LIMIT` order needs no quote (check 13), so
    /// none is supplied anywhere in these rows.
    pub fn run(&self, intent: &PreflightIntent) -> Result<PreflightPermit, PreflightDeny> {
        preflight(
            intent,
            &BrokerSnapshot::new(
                self.account_truth,
                true,
                true,
                self.instrument_status,
                LOT_SIZE,
                NOW_NS,
            )
            .expect("broker snapshot"),
            &MarketState::new(
                self.market_quality,
                self.last_market_event_ns,
                self.kill,
                StaleThresholds::lifecycle_17(QUOTE_TOLERANCE_NS).expect("tiers"),
            ),
            None,
            &CapitalAccountSnapshot::new(
                ACCOUNT_ID,
                MarketId::Kr,
                money(self.cash_available),
                money(self.cash_reserved),
                3,
                POSITION_REVISION,
            )
            .expect("account snapshot"),
            self.truth.as_ref(),
            &ApprovalEvidence::none(),
            PreflightClock::new(NOW_NS),
        )
    }

    /// The same run, for a case that must pass.
    pub fn permit(&self, intent: &PreflightIntent) -> PreflightPermit {
        self.run(intent).expect("permit")
    }

    /// The same run, for a case that must be refused.
    pub fn deny(&self, intent: &PreflightIntent) -> PreflightDeny {
        self.run(intent).expect_err("deny")
    }
}

/// A holding the bot opened and still agrees with: nothing blocked, protective
/// exits allowed, no open order to reconcile.
pub fn bot_owned_truth() -> PositionTruth {
    PositionTruth::new(false, true, None, NOW_NS - SEC_NS).expect("bot-owned truth")
}

// ── the position fixtures ────────────────────────────────────────────────────

/// A planned rung.
pub fn rung(id: &str, kind: RungKind, trigger: i64, qty: i64) -> LadderRung {
    LadderRung::new(rung_id(id), kind, price(trigger), shares(qty)).expect("rung")
}

/// A hard capital reservation for `qty` shares measured at `at`.
pub fn reservation(qty: i64, at: i64) -> Reservation {
    Reservation::new(ReservationClass::HardReserved, shares(qty), price(at)).expect("reservation")
}

/// 100 shares at 100.00, stop 95.00, 1R = 800.00, one ladder rung 98.00 × 100.
pub fn ladder_lot() -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: instrument(),
        qty: shares(OPEN_QTY),
        avg_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(LADDER_BUDGET_1R),
        ladder: PlannedLadder::new(vec![rung("L1", RungKind::Ladder, LADDER_PRICE, 100)])
            .expect("plan"),
        sleeve: Sleeve::Swing,
        reservation: reservation(100, LADDER_PRICE),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .expect("open")
}

/// The same lot with no add plan and a 500.00 budget — the §7-1 ladder only.
pub fn tp_lot() -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin("W01"),
        instrument_id: instrument(),
        qty: shares(OPEN_QTY),
        avg_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(TP_BUDGET_1R),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: reservation(OPEN_QTY, ENTRY),
        opened_at_seq: ordering(1),
        clock_ns: 1_000,
    })
    .expect("open")
}

/// Healthy data, a 500 ms `PM_PROTECTION` budget, promotion blocked.
pub fn ctx() -> PolicyContext {
    PolicyContext::new(
        Quality::Healthy,
        Deadline::new(
            500,
            DeadlineClass::PmProtection,
            MissPolicy::FallbackProtection,
        )
        .expect("deadline"),
        PromotionGate::blocked(),
    )
    .expect("context")
}

/// `STRATEGY.md` §7-1 with the facts one tick knows: the ladder is at its
/// initial risk stage and the high-water mark is the tick itself.
pub fn tp1_policy(high_water: i64) -> StrategyPolicy {
    StrategyPolicy::with_facts(
        StrategyParams::canonical().expect("params"),
        ManageFacts::new(ManageFactsInput {
            market: MarketId::Kr,
            stage: LadderStage::InitialRisk,
            high_water: Some(price(high_water)),
            atr_at_entry: None,
            bars_held: None,
            trading_days_held: None,
            entry_structure_lo: None,
            target_at_entry: None,
            lean: None,
            forecast_axes: 0,
            risk_anchor_stop: None,
            pyramid: None,
            ladder: None,
        })
        .expect("facts"),
    )
}

/// One position transition, with the neutral policy.
pub fn step(
    state: &PositionState,
    event: PositionEvent,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), &HoldPolicy)
}

/// One position transition under a named policy.
pub fn step_with(
    state: &PositionState,
    event: PositionEvent,
    policy: &dyn PositionPolicy,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), policy)
}

/// The state after one transition that must succeed.
pub fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    step(state, event).expect("position transition").next
}

/// Status of a planned rung, by rung id.
pub fn rung_status(state: &PositionState, id: &str) -> stock_position::RungStatus {
    state.ladder().by_id(&rung_id(id)).expect("rung").1.status()
}

/// A registered reduce order, by broker order id — the SELL-side counterpart
/// of [`progress`] (`GPT-AUTO-CHECK-0010`).
pub fn exit_order(state: &PositionState, broker_id: &str) -> stock_position::ExitOrder {
    *state
        .exit_orders()
        .get(&order_id(broker_id))
        .expect("registered reduce order")
}

/// Per-order progress of a rung, by broker order id.
pub fn progress(state: &PositionState, broker_id: &str) -> stock_position::OrderProgress {
    state
        .ladder()
        .by_order(&order_id(broker_id))
        .expect("order")
        .1
        .order()
        .expect("progress")
        .clone()
}

// ── the runtime envelope ─────────────────────────────────────────────────────

/// An engine event carrying an opaque string payload.
///
/// `kind` fixes the priority class, and [`EngineEvent::new`] refuses an
/// ordering key whose class disagrees — which is why `seq` here builds the key
/// at the class the kind resolves to rather than at zero.
pub fn engine_event(id: &str, kind: EventPayloadKind, seq: u64) -> EngineEvent<String> {
    EngineEvent::new(
        EventId::new(id).expect("event id"),
        kind,
        OrderingKey {
            engine_delivery_seq: seq,
            priority_class: kind.priority_class().as_u8(),
            source_seq: seq,
            stable_id: format!("{}-{seq:04}", kind.code()),
        },
        pit(NOW_NS),
        SourceRevision::new(seq),
        format!("{}#{seq}", kind.code()),
    )
    .expect("engine event")
}

// ── acceptance ───────────────────────────────────────────────────────────────

/// The sources the "broker write import in runtime 0" check reads.
///
/// Compiled into the test binary by `include_str!`, so the check cannot pass by
/// looking at a stale copy on disk, and a new `stock-runtime` module that this
/// list forgets is a visible omission rather than a silent pass — the list is
/// asserted to cover every `.rs` file the crate's `src` directory declares.
const RUNTIME_SOURCES: [(&str, &str); 7] = [
    (
        "stock-runtime/Cargo.toml",
        include_str!("../../../stock-runtime/Cargo.toml"),
    ),
    (
        "stock-runtime/src/lib.rs",
        include_str!("../../../stock-runtime/src/lib.rs"),
    ),
    (
        "stock-runtime/src/error.rs",
        include_str!("../../../stock-runtime/src/error.rs"),
    ),
    (
        "stock-runtime/src/event.rs",
        include_str!("../../../stock-runtime/src/event.rs"),
    ),
    (
        "stock-runtime/src/pressure.rs",
        include_str!("../../../stock-runtime/src/pressure.rs"),
    ),
    (
        "stock-runtime/src/queue.rs",
        include_str!("../../../stock-runtime/src/queue.rs"),
    ),
    (
        "stock-runtime/src/schedule.rs",
        include_str!("../../../stock-runtime/src/schedule.rs"),
    ),
];

/// A lot replay probe: applying this allocation a second time must move
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LotReplay {
    /// The allocation opened the lot.
    Open,
    /// The allocation reduced it.
    Reduce,
}

/// What one lifecycle row hands the acceptance run.
///
/// Built field by field so a row states only the artifacts it actually
/// produced; an absent artifact skips its check rather than asserting a
/// default.
pub struct Acceptance<'a> {
    row: &'static str,
    orders: &'a [OrderRecord],
    duplicate_fill: Option<(&'a OrderRecord, OrderEvent)>,
    position: Option<&'a PositionState>,
    duplicate_position_fill: Option<PositionEvent>,
    reservation_opened: i64,
    reservation_released: i64,
    lots: Option<(&'a LotLedger, i64)>,
    lot_replay: Option<(&'a LotLedger, &'a VirtualFillAllocation, Price, LotReplay)>,
    pins: Vec<(&'static str, PositionPin, PositionPin)>,
}

impl<'a> Acceptance<'a> {
    /// An acceptance run with nothing supplied yet. The three universal probes
    /// (cross-reference, runtime imports, blind retry) run for every row.
    pub fn row(name: &'static str) -> Acceptance<'a> {
        Acceptance {
            row: name,
            orders: &[],
            duplicate_fill: None,
            position: None,
            duplicate_position_fill: None,
            reservation_opened: 0,
            reservation_released: 0,
            lots: None,
            lot_replay: None,
            pins: Vec::new(),
        }
    }

    /// The order records this row ended with.
    pub fn orders(mut self, orders: &'a [OrderRecord]) -> Acceptance<'a> {
        self.orders = orders;
        self
    }

    /// A fill this row already applied; re-applying it must move nothing.
    pub fn duplicate_fill(mut self, record: &'a OrderRecord, event: OrderEvent) -> Acceptance<'a> {
        self.duplicate_fill = Some((record, event));
        self
    }

    /// The position this row ended with, the shares its reservation was opened
    /// for, and the shares an acknowledged cancel released from it.
    pub fn position(
        mut self,
        state: &'a PositionState,
        opened_shares: i64,
        released_shares: i64,
    ) -> Acceptance<'a> {
        self.position = Some(state);
        self.reservation_opened = opened_shares;
        self.reservation_released = released_shares;
        self
    }

    /// A position fill this row already applied; replaying it must be refused.
    pub fn duplicate_position_fill(mut self, event: PositionEvent) -> Acceptance<'a> {
        self.duplicate_position_fill = Some(event);
        self
    }

    /// The lot book and the net quantity it must agree on.
    pub fn lots(mut self, ledger: &'a LotLedger, net: i64) -> Acceptance<'a> {
        self.lots = Some((ledger, net));
        self
    }

    /// An allocation already applied to the lot book.
    pub fn lot_replay(
        mut self,
        ledger: &'a LotLedger,
        alloc: &'a VirtualFillAllocation,
        at: Price,
        how: LotReplay,
    ) -> Acceptance<'a> {
        self.lot_replay = Some((ledger, alloc, at, how));
        self
    }

    /// A provenance pin that must be the same before and after the row.
    pub fn pin_stable(
        mut self,
        label: &'static str,
        before: PositionPin,
        after: PositionPin,
    ) -> Acceptance<'a> {
        self.pins.push((label, before, after));
        self
    }
}

/// The eight acceptance items of `plan/impl/IMP-40-LIFECYCLE.md` §19.
///
/// | # | acceptance line | what is asserted |
/// |---|---|---|
/// | 1 | conservation invariant 0 error | `filled + remaining + cancelled == submitted` per order; `reserved + committed + released == opened` per reservation; `Σ lot qty == net` |
/// | 2 | duplicate order 0 | the same idempotency key never classifies `Fresh`; a settled order classifies `Replay` |
/// | 3 | duplicate fill accounting 0 | replaying a fill is `DUPLICATE_FILL_IGNORED` / `Replayed` / `DuplicateFill`, and moves nothing |
/// | 4 | restart continuous semantics | every persisted value survives a wire round-trip unchanged |
/// | 5 | position pin stable | each supplied pin pair is equal |
/// | 6 | KR/US account cross-reference 0 | a KR batch refuses a US account and a US instrument |
/// | 7 | broker write import in runtime 0 | no `stock-runtime` source or manifest names an execution crate or a broker client |
/// | 8 | UnknownRecovery blind retry 0 | `UNKNOWN_RECOVERY` refuses everything but reconciliation |
pub fn assert_acceptance(a: &Acceptance<'_>) {
    assert_conservation(a);
    assert_no_duplicate_order(a);
    assert_no_duplicate_fill(a);
    assert_restart_is_continuous(a);
    assert_pins_stable(a);
    assert_no_cross_account_reference(a.row);
    assert_no_broker_write_in_runtime(a.row);
    assert_no_blind_retry(a.row);
}

/// Acceptance 1 — conservation.
fn assert_conservation(a: &Acceptance<'_>) {
    for record in a.orders {
        record
            .check()
            .unwrap_or_else(|err| panic!("{}: order ledger does not balance: {err}", a.row));
        assert_eq!(
            record.cumulative_filled().raw() + record.remaining().raw() + record.cancelled().raw(),
            record.submitted_qty().raw(),
            "{}: filled + remaining + cancelled must equal submitted for {:?}",
            a.row,
            record.order_id()
        );
    }

    if let Some(state) = a.position {
        let reservation = state.reservation();
        assert_eq!(
            reservation.reserved_qty().raw()
                + reservation.committed_qty().raw()
                + a.reservation_released,
            a.reservation_opened,
            "{}: reserved {} + committed {} + released {} must equal the {} shares reserved at open",
            a.row,
            reservation.reserved_qty().raw(),
            reservation.committed_qty().raw(),
            a.reservation_released,
            a.reservation_opened
        );
        for rung in state.ladder().rungs() {
            let Some(order) = rung.order() else { continue };
            assert!(
                order.conservation_holds(),
                "{}: rung {} order {} does not balance",
                a.row,
                rung.id(),
                order.order_id()
            );
        }
    }

    if let Some((ledger, net)) = a.lots {
        assert_eq!(
            ledger.net_position().expect("net position"),
            shares(net),
            "{}: the lot book must sum to the position quantity",
            a.row
        );
    }
}

/// Acceptance 2 — duplicate order 0.
fn assert_no_duplicate_order(a: &Acceptance<'_>) {
    for record in a.orders {
        let disposition = IdempotencyDisposition::for_replay(Some(record));
        assert_ne!(
            disposition,
            IdempotencyDisposition::Fresh,
            "{}: a stored record under this key must never look fresh",
            a.row
        );
        if matches!(record.state(), OrderState::Filled | OrderState::Cancelled) {
            assert_eq!(
                disposition,
                IdempotencyDisposition::Replay {
                    order_id: record.order_id().cloned(),
                    state: record.state(),
                    cumulative_filled: record.cumulative_filled(),
                },
                "{}: a settled order replays its outcome instead of submitting again",
                a.row
            );
        }
    }
}

/// Acceptance 3 — duplicate fill accounting 0.
fn assert_no_duplicate_fill(a: &Acceptance<'_>) {
    if let Some((record, event)) = &a.duplicate_fill {
        let replay = reduce_order(record, event).expect("a replayed fill is never an error");
        assert_eq!(
            replay.reason,
            ExecutionReason::DuplicateFillIgnored,
            "{}: the same fill stating the same facts is ignored",
            a.row
        );
        assert_eq!(&replay.next, *record, "{}: and moves nothing", a.row);
        assert_eq!(
            replay.next.revision(),
            record.revision(),
            "{}: a quiet replay does not bump the revision",
            a.row
        );
        assert!(
            replay.effects.is_empty(),
            "{}: a replayed fill asks for nothing",
            a.row
        );
    }

    if let Some((ledger, alloc, at, how)) = &a.lot_replay {
        let mut replayed = (*ledger).clone();
        let applied = match how {
            LotReplay::Open => replayed.open_lot(alloc, *at),
            LotReplay::Reduce => replayed.reduce_lot(alloc, *at),
        }
        .expect("a replayed allocation is never an error");
        assert_eq!(
            applied,
            LotApplied::Replayed,
            "{}: the lot book recognises the fill it already applied",
            a.row
        );
        assert_eq!(&replayed, *ledger, "{}: and moves nothing", a.row);
    }

    if let (Some(state), Some(event)) = (a.position, &a.duplicate_position_fill) {
        let err = step(state, event.clone())
            .expect_err("a replayed position fill is refused, not applied");
        assert!(
            matches!(err, PositionError::DuplicateFill(_)),
            "{}: expected DuplicateFill, got {err}",
            a.row
        );
    }
}

/// Acceptance 4 — restart continuous semantics.
fn assert_restart_is_continuous(a: &Acceptance<'_>) {
    for record in a.orders {
        assert_eq!(
            &roundtrip_order(record),
            record,
            "{}: an order record must survive a restart unchanged",
            a.row
        );
    }
    if let Some(state) = a.position {
        let restored = roundtrip_position(state);
        assert_eq!(
            &restored, state,
            "{}: a position lot must survive a restart unchanged",
            a.row
        );
        assert_eq!(
            restored.reservation(),
            state.reservation(),
            "{}: a capital reservation must survive a restart unchanged",
            a.row
        );
    }
}

/// One order record through the wire shape and back.
///
/// Deliberately a serde round-trip rather than a hand-written JSON literal: the
/// wire shape is `stock-execution`'s to extend, and a golden that spelled its
/// fields out would break on every field added there.
pub fn roundtrip_order(record: &OrderRecord) -> OrderRecord {
    let text = serde_json::to_string(record).expect("serialize order record");
    serde_json::from_str(&text).expect("deserialize order record")
}

/// One position lot through the wire shape and back.
///
/// `PositionState` deserialises through its validating wire type, so this is
/// not only "the bytes came back": a lot that could not have been reached in
/// process would fail to parse here rather than return a degraded value.
/// `stock-position`'s own `golden_state_wire.rs` pins the refusals; this
/// helper is how a lifecycle row states the positive half.
pub fn roundtrip_position(state: &PositionState) -> PositionState {
    let text = serde_json::to_string(state).expect("serialize position state");
    serde_json::from_str(&text).expect("deserialize position state")
}

/// Acceptance 5 — position pin stable.
fn assert_pins_stable(a: &Acceptance<'_>) {
    for (label, before, after) in &a.pins {
        assert_eq!(
            before, after,
            "{}: {label} provenance moved; an open position is never migrated",
            a.row
        );
    }
}

/// Acceptance 6 — KR/US account cross-reference 0.
///
/// Both directions of the one mistake that would let two markets share capital:
/// a US-account intent inside the KR batch, and a US instrument on a KR intent.
fn assert_no_cross_account_reference(row: &'static str) {
    let foreign_account = StrategyIntent::new(
        intent_id("i-us"),
        StrategyId::new("W01").expect("strategy id"),
        pin("W01"),
        Some(lot_id("lot-us")),
        us_account(),
        instrument(),
        Side::Buy,
        shares(10),
        Some(price(ENTRY)),
        ordering(1),
    )
    .expect("strategy intent");
    match net_intents(&account(), &instrument(), &[foreign_account]) {
        Err(NettingError::AccountMismatch { .. }) => {}
        other => panic!("{row}: a US account must not net into a KR batch, got {other:?}"),
    }

    let foreign_instrument = StrategyIntent::new(
        intent_id("i-aapl"),
        StrategyId::new("W01").expect("strategy id"),
        pin("W01"),
        Some(lot_id("lot-aapl")),
        account(),
        us_instrument(),
        Side::Buy,
        shares(10),
        Some(price(ENTRY)),
        ordering(1),
    )
    .expect("strategy intent");
    match net_intents(&account(), &instrument(), &[foreign_instrument]) {
        Err(NettingError::InstrumentMismatch { .. }) => {}
        other => panic!("{row}: a US instrument must not net into a KR batch, got {other:?}"),
    }
}

/// Acceptance 7 — broker write import in runtime 0 (`IMP-CODE-RULES` §12).
///
/// Comment lines are skipped: `stock-runtime`'s module docs *name* the crates
/// above it precisely to say they are not imported, and a check that could not
/// tell a doc line from a `use` line would have to be deleted the first time
/// someone wrote that sentence down.
fn assert_no_broker_write_in_runtime(row: &'static str) {
    for (path, source) in RUNTIME_SOURCES {
        for (number, line) in source.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") || trimmed.starts_with('#') {
                continue;
            }
            for forbidden in [
                "stock_execution",
                "stock-execution",
                "stock_position",
                "stock-position",
                "reqwest",
            ] {
                assert!(
                    !trimmed.contains(forbidden),
                    "{row}: {path}:{} names {forbidden}; stock-runtime carries an opaque \
                     payload and never a broker write path",
                    number + 1
                );
            }
            assert!(
                !trimmed.to_ascii_lowercase().contains("broker"),
                "{row}: {path}:{} names a broker outside a comment",
                number + 1
            );
        }
    }
}

/// Acceptance 8 — `UnknownRecovery` blind retry 0.
///
/// The order is pushed into `UNKNOWN_RECOVERY` by a lost acknowledgement and
/// then offered a fresh submission, a fill and a cancel. All three are refused;
/// only reconciliation is a way out.
fn assert_no_blind_retry(row: &'static str) {
    let netted = solo(
        "i-retry",
        "W01",
        pin("W01"),
        "lot-retry",
        Side::Buy,
        100,
        Some(price(ENTRY)),
    );
    let record = resting(order_intent(&netted, "i-retry", 1), "BRK-RETRY");
    let unknown = reduce_order(
        &record,
        &OrderEvent::Unknown {
            reason: "ack timeout".to_string(),
        },
    )
    .expect("lost ack")
    .next;
    assert_eq!(unknown.state(), OrderState::UnknownRecovery);

    for event in [
        OrderEvent::Submitted {
            order_id: order_id("BRK-RETRY-2"),
        },
        fill_event("F-RETRY", 100, ENTRY, 0),
        OrderEvent::CancelRequested,
    ] {
        assert!(
            reduce_order(&unknown, &event).is_err(),
            "{row}: {event:?} must not leave UNKNOWN_RECOVERY without broker truth"
        );
    }

    let resolved = reduce_order(
        &unknown,
        &OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: Some(order_id("BRK-RETRY")),
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(ENTRY)),
            // No fill is held for attribution here, so identity is not read
            // (`apply_reconciled`: the `held > 0 && delta > 0` row).
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .expect("reconciliation is the one way out")
    .next;
    assert_eq!(resolved.state(), OrderState::Filled);
}
