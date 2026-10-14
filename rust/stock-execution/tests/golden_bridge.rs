//! Module-wiring goldens (S8 D ③ W7).
//!
//! The six execution modules each have their own goldens. What no suite could
//! cover before this one is the **seams**: whether the type one module produces
//! still means the same thing when the next module reads it.
//!
//! 1. [`strategy_14_example_walks_netting_to_a_matched_reconcile`] runs the one
//!    worked example of `STRATEGY.md` §14 through every seam in order —
//!    `net_intents` → `OrderIntent` → `preflight` → `reduce_order` →
//!    `allocate_fill` → `LotLedger` → `classify` — asserting each hop against
//!    hand-computed literals. Its value is that a mapping which silently
//!    dropped, rescaled or re-derived a number would move one of them.
//! 2. The cancel block pins the one field that is *not* a copy
//!    ([`stock_execution::reconcile::ExpectedOrder::from_record`]'s
//!    `remaining + cancelled`), with the alternative reading present as a
//!    negative control so the difference is visible rather than asserted.
//! 3. [`bridge_derives_the_pinned_idempotency_digest`] runs the W1 golden's
//!    exact inputs through the bridge path and lands on the same pinned digest.
//! 4. The `p0_8c0004_*` block pins the seam's *binding*: which intent may name
//!    a netted delta's submission, and where that submission's scenario,
//!    package and decision come from. The lot half of the same rule is in
//!    `golden_netting_attribution.rs`.
//!
//! Fixture: account `KR-ACCT-1` on `MarketId::Kr`, instrument `KR-005930`,
//! strategies `W01` and `W07`. Prices and money are on the scale-2 grid
//! (raw `9_900` = 99.00 KRW, inside the 1 KRW KRX tick band, so every limit
//! here is tick-aligned); quantities are whole shares.

use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::reconcile::ReconcileState;
use stock_domain::time::{OrderingKey, Pit4};
use stock_execution::attribution::{AllocationRule, BrokerFill, allocate_fill};
use stock_execution::error::ExecutionError;
use stock_execution::idempotency::IdempotencyKey;
use stock_execution::lot::{LotId, LotLedger};
use stock_execution::netting::{
    AccountKey, IntentId, NettingResult, StrategyId, StrategyIntent, net_intents,
};
use stock_execution::order::{
    ExecutionReason, OrderEvent, OrderIntent, OrderKind, OrderRecord, PackagePin, ScenarioPin,
    TimeInForce, reduce_order,
};
use stock_execution::preflight::{
    ApprovalEvidence, BrokerSnapshot, CapitalAccountSnapshot, CheckId, DenyReason,
    InstrumentStatus, MarketState, PositionTruth, PreflightClock, PreflightDeny, PreflightIntent,
    PreflightOrderKind, PreflightPermit, Route, StaleThresholds, Warn, preflight,
};
use stock_execution::reconcile::{
    BrokerHolding, BrokerOrderView, BrokerTermination, ExpectedOrder, FillProgress, LagBudget,
    LocalLot, MismatchCause, OrderKey, OwnershipStatus, classify, classify_holdings,
};
use stock_position::{FillId, KillState, OrderId, Purpose, Side};

// ── fixture ──────────────────────────────────────────────────────────────────

const SCALE: u8 = 2;
const SEC_NS: i64 = 1_000_000_000;
const NOW_NS: i64 = 1_700_000_000_000_000_000;
const QUOTE_TOLERANCE_NS: i64 = 2 * SEC_NS;
const LOT: i64 = 10;
const ACCOUNT_ID: &str = "KR-ACCT-1";
const POSITION_REVISION: u64 = 7;
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

fn money(raw: i64) -> Money {
    Money::new(raw, SCALE).expect("money")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn instrument() -> InstrumentId {
    InstrumentId::new("KR-005930").expect("instrument")
}

fn account() -> AccountKey {
    AccountKey::new(ACCOUNT_ID, MarketId::Kr).expect("account")
}

fn ordering(seq: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    }
}

fn intent_id(id: &str) -> IntentId {
    IntentId::new(id).expect("intent id")
}

/// The provenance a strategy's intents carry, and the only source the bridge
/// and the lot book have for it.
fn pin(strategy: &str) -> PositionPin {
    pin_with(strategy, PACKAGE_HASH, 3)
}

/// The same pin with the package hash and scenario revision a hostile caller
/// would want to move.
fn pin_with(strategy: &str, package_hash: &str, scenario_revision: u32) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        package_hash.to_string(),
        "1.0.0".to_string(),
        format!("scn-{strategy}"),
        scenario_revision,
        "pm.v1".to_string(),
        format!("dec-{strategy}"),
        strategy.to_string(),
    )
    .expect("position pin")
}

/// One strategy intent of the §14 example.
fn strategy_intent(
    id: &str,
    strategy: &str,
    side: Side,
    qty: i64,
    limit: i64,
    seq: u64,
) -> StrategyIntent {
    limited_intent(
        id,
        strategy,
        side,
        qty,
        Some(price(limit)),
        seq,
        instrument(),
    )
}

/// The same intent with an explicit limit and instrument, for the deltas the
/// later goldens need.
#[allow(clippy::too_many_arguments)]
fn limited_intent(
    id: &str,
    strategy: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
    seq: u64,
    instrument_id: InstrumentId,
) -> StrategyIntent {
    StrategyIntent::new(
        intent_id(id),
        StrategyId::new(strategy).expect("strategy id"),
        pin(strategy),
        Some(LotId::new(format!("lot-{strategy}")).expect("lot id")),
        account(),
        instrument_id,
        side,
        shares(qty),
        limit,
        ordering(seq),
    )
    .expect("strategy intent")
}

/// One intent, netted on its own, so the batch's broker delta is exactly that
/// intent's request and the intent is its only carrier.
fn solo_netting(
    id: &str,
    strategy: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
    instrument_id: InstrumentId,
) -> NettingResult {
    let intents = vec![limited_intent(
        id,
        strategy,
        side,
        qty,
        limit,
        1,
        instrument_id.clone(),
    )];
    net_intents(&account(), &instrument_id, &intents).expect("netting")
}

/// Runs the thirteen checks against a healthy KR snapshot set. A LIMIT order
/// needs no quote (check 13), so none is supplied. `truth` is what
/// reconciliation says about the instrument (check 3, check 4).
fn try_preflight(
    intent: &PreflightIntent,
    truth: &PositionTruth,
) -> Result<PreflightPermit, PreflightDeny> {
    preflight(
        intent,
        &BrokerSnapshot::new(
            Quality::Healthy,
            true,
            true,
            InstrumentStatus::Tradable,
            LOT,
            NOW_NS,
        )
        .expect("broker snapshot"),
        &MarketState::new(
            Quality::Healthy,
            NOW_NS - SEC_NS,
            KillState::Clear,
            StaleThresholds::lifecycle_17(QUOTE_TOLERANCE_NS).expect("tiers"),
        ),
        None,
        &CapitalAccountSnapshot::new(
            ACCOUNT_ID,
            MarketId::Kr,
            money(10_000_000),
            money(2_850_000),
            3,
            POSITION_REVISION,
        )
        .expect("account snapshot"),
        Some(truth),
        &ApprovalEvidence::none(),
        PreflightClock::new(NOW_NS),
    )
}

/// The same run, for a case that must pass.
fn run_preflight(intent: &PreflightIntent, truth: &PositionTruth) -> PreflightPermit {
    try_preflight(intent, truth).expect("permit")
}

/// A `BOT_OWNED` truth with no open order: the state every hop-3 assertion in
/// this file is written against.
fn bot_owned_truth() -> PositionTruth {
    PositionTruth::new(false, true, None, NOW_NS - SEC_NS).expect("bot-owned truth")
}

fn pit(base: i64) -> Pit4 {
    Pit4::new(base, base, base + 100_000_000, base + 200_000_000).expect("pit")
}

fn budget() -> LagBudget {
    LagBudget {
        now_ns: NOW_NS,
        query_attempts: 0,
        max_query_attempts: 3,
        max_missing_lag_ns: 60 * SEC_NS,
    }
}

/// `INTENT -> PREFLIGHT -> SUBMITTED -> ACK` with `BRK-1` assigned.
fn resting(intent: OrderIntent) -> OrderRecord {
    let record = OrderRecord::new(intent).expect("record");
    let record = reduce_order(&record, &OrderEvent::PreflightPassed)
        .expect("preflight")
        .next;
    let record = reduce_order(
        &record,
        &OrderEvent::Submitted {
            order_id: OrderId::new("BRK-1").expect("order id"),
        },
    )
    .expect("submit")
    .next;
    reduce_order(&record, &OrderEvent::Ack).expect("ack").next
}

// ── 1. the whole chain, one worked example ───────────────────────────────────

/// `STRATEGY.md` §14: `W01 ADD +20` and `W07 EXIT −30` net to one broker
/// `SELL 10`, that order fills once, the fill is credited to `W07` alone
/// because `W01`'s whole size was internally netted, the lot book shrinks by
/// the credited shares, and reconciliation finds our record and broker truth
/// identical.
///
/// Every literal below is hand-computed from the two intents.
#[test]
fn strategy_14_example_walks_netting_to_a_matched_reconcile() {
    // ── hop 1: intents → one broker delta ────────────────────────────────
    let batch = vec![
        strategy_intent("i-w01", "W01", Side::Buy, 20, 10_000, 1),
        strategy_intent("i-w07", "W07", Side::Sell, 30, 9_900, 2),
    ];
    let netted = net_intents(&account(), &instrument(), &batch).expect("netting");
    let delta = netted.broker_delta().expect("broker delta");
    assert_eq!(delta.side(), Side::Sell);
    assert_eq!(delta.qty(), shares(10), "30 sold − 20 bought");
    assert_eq!(
        delta.limit(),
        Some(price(9_900)),
        "only W07 carries the delta, so only its limit constrains it"
    );
    assert_eq!(netted.executed_allocation().len(), 1);
    assert_eq!(
        netted.executed_allocation()[0].intent_id(),
        &intent_id("i-w07")
    );
    assert_eq!(netted.internal_netted_qty_raw(), 20);

    // ── hop 2: broker delta → order intent ───────────────────────────────
    // The carrier is proven, not asserted: `i-w07` is the only executed
    // allocation of this delta, and its pin is where the order's provenance
    // comes from.
    let intent = OrderIntent::from_broker_order(
        delta,
        &netted,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    assert_eq!(intent.intent_id(), "i-w07");
    assert_eq!(
        intent.scenario_pin(),
        &ScenarioPin::new("scn-W07", 3).expect("scenario pin"),
        "the scenario the carrying intent was authorized by"
    );
    assert_eq!(
        intent.package_pin(),
        &PackagePin::new("pkg-W07", PACKAGE_HASH).expect("package pin")
    );
    assert_eq!(intent.entry_decision_id(), "dec-W07");
    assert_eq!(intent.account_id(), ACCOUNT_ID);
    assert_eq!(intent.instrument_id(), &instrument());
    assert_eq!(intent.side(), Side::Sell);
    assert_eq!(
        intent.kind(),
        OrderKind::Limit,
        "a delta carrying a limit is a LIMIT order"
    );
    assert_eq!(intent.qty(), shares(10));
    assert_eq!(intent.limit_price(), Some(price(9_900)));
    assert_eq!(intent.tif(), TimeInForce::Day);
    assert_eq!(intent.expected_position_revision(), POSITION_REVISION);
    assert_eq!(
        intent.idempotency_key(),
        &IdempotencyKey::derive(ACCOUNT_ID, &instrument(), "i-w07", 1).expect("key"),
        "the key is derived from this order's own account and instrument"
    );

    // ── hop 3: order intent → preflight view → permit ────────────────────
    let view = PreflightIntent::from_order_intent(
        &intent,
        MarketId::Kr,
        Purpose::Exit,
        ExecutionMode::Shadow,
    )
    .expect("preflight view");
    assert_eq!(view.intent_id(), intent.intent_id());
    assert_eq!(view.account_id(), intent.account_id());
    assert_eq!(view.instrument(), intent.instrument_id());
    assert_eq!(view.side(), intent.side());
    assert_eq!(view.kind(), PreflightOrderKind::Limit);
    assert_eq!(view.qty(), intent.qty());
    assert_eq!(view.limit_price(), intent.limit_price());
    assert_eq!(
        view.expected_position_revision(),
        intent.expected_position_revision()
    );
    assert_eq!(view.market(), MarketId::Kr);
    assert_eq!(view.purpose(), Purpose::Exit);
    assert!(!view.adds_risk(), "a discretionary exit adds no risk");

    let permit = run_preflight(&view, &bot_owned_truth());
    assert_eq!(
        permit.route,
        Route::Shadow,
        "SHADOW permits the path, never the wire"
    );
    assert!(permit.warnings.is_empty());
    assert_eq!(permit.checks, CheckId::ALL);

    // ── hop 4: order intent → record → one full fill ─────────────────────
    let record = resting(intent);
    assert_eq!(record.state(), OrderState::Ack);
    assert_eq!(record.remaining(), shares(10));

    let fill_event = OrderEvent::Fill {
        fill_id: FillId::new("F-1").expect("fill id"),
        qty: shares(10),
        price: price(9_900),
        fee: money(15),
    };
    let filled = reduce_order(&record, &fill_event).expect("fill");
    assert_eq!(filled.reason, ExecutionReason::FillApplied);
    let record = filled.next;
    assert_eq!(record.state(), OrderState::Filled);
    assert_eq!(record.cumulative_filled(), shares(10));
    assert_eq!(record.remaining(), shares(0));
    assert_eq!(record.cancelled(), shares(0));
    // 10 × 99.00 = 990.00 exactly; the average is that quotient.
    assert_eq!(record.filled_notional(), Some(money(99_000)));
    assert_eq!(record.avg_fill_price(), Some(price(9_900)));

    // ── hop 5: fill event → broker fill → attribution ────────────────────
    let broker_fill = BrokerFill::from_fill_event(
        &fill_event,
        record.order_id().expect("broker order id"),
        record.intent().side(),
    )
    .expect("broker fill");
    assert_eq!(broker_fill.fill_id, FillId::new("F-1").expect("fill id"));
    assert_eq!(
        broker_fill.order_id,
        OrderId::new("BRK-1").expect("order id")
    );
    assert_eq!(broker_fill.side, Side::Sell);
    assert_eq!(broker_fill.qty, shares(10));
    assert_eq!(broker_fill.price, price(9_900));
    assert_eq!(broker_fill.fee, money(15));

    let rows = allocate_fill(
        &broker_fill,
        netted.executed_allocation(),
        broker_fill.order_id.clone(),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocation");
    assert_eq!(rows.len(), 1, "W01 was internally netted, so it has no row");
    assert_eq!(rows[0].intent_id(), &intent_id("i-w07"));
    assert_eq!(rows[0].strategy_id().as_str(), "W07");
    assert_eq!(
        rows[0].pin(),
        &pin("W07"),
        "provenance survives netting and attribution unchanged"
    );
    assert_eq!(
        rows[0].lot_id().map(LotId::as_str),
        Some("lot-W07"),
        "lot attribution survives netting"
    );
    assert_eq!(rows[0].allocated_qty(), shares(10), "the whole fill");
    assert_eq!(rows[0].allocated_fee(), money(15), "and the whole fee");
    assert_eq!(
        rows[0].allocated_slippage(),
        None,
        "no reference price given"
    );
    assert!(
        !rows
            .iter()
            .any(|row| *row.intent_id() == intent_id("i-w01")),
        "a virtual +20 must never be recorded as a real fill"
    );

    // ── hop 6: allocation → lot ledger ───────────────────────────────────
    let mut ledger = LotLedger::new(instrument());
    // The opening allocation comes from `net_intents` like every other row:
    // `ExecutedAllocation` has no literal form outside the crate
    // (`GPT-AUTO-CHECK-8c-0005` P0-1), which is the point — the lot below can
    // only be pinned to provenance a real intent carried.
    let opened = solo_netting(
        "i-open",
        "W07",
        Side::Buy,
        30,
        Some(price(9_000)),
        instrument(),
    );
    let opening = allocate_fill(
        &BrokerFill {
            fill_id: FillId::new("F-0").expect("fill id"),
            order_id: OrderId::new("BRK-0").expect("order id"),
            side: Side::Buy,
            qty: shares(30),
            price: price(9_000),
            fee: money(0),
        },
        opened.executed_allocation(),
        OrderId::new("BRK-0").expect("order id"),
        None,
        AllocationRule::ProRata,
    )
    .expect("opening allocation");
    ledger
        .open_lot(&opening[0], price(9_000))
        .expect("open lot");
    let lot_id = LotId::new("lot-W07").expect("lot id");
    assert_eq!(
        ledger.lot(&lot_id).expect("lot").management_owner(),
        &pin("W07"),
        "the lot is pinned to the provenance its own fill carried"
    );
    // 30 × 90.00 = 2,700.00.
    assert_eq!(
        ledger.lot(&lot_id).expect("lot").cost_basis(),
        money(270_000)
    );

    // The reduce takes the allocation row, not a bare quantity: a sell needs a
    // fill identity too, or a replayed tape would sell the same shares twice.
    ledger
        .reduce_lot(&rows[0], price(9_900))
        .expect("reduce by the credited shares");
    let lot = ledger.lot(&lot_id).expect("lot");
    assert_eq!(lot.qty(), shares(20), "30 held − 10 sold");
    // 2,700.00 − 10 × 90.00 = 1,800.00.
    assert_eq!(lot.cost_basis(), money(180_000));
    assert_eq!(ledger.net_position().expect("net"), shares(20));

    // ── hop 7: record → expected state vs broker truth ───────────────────
    let expected = ExpectedOrder::from_record(&record, 1, NOW_NS).expect("expected order");
    assert_eq!(
        expected.key().intent_id(),
        Some(&intent_id("i-w07")),
        "the reconciler's attribution key is the netter's intent id"
    );
    assert_eq!(
        expected.key().order_id(),
        Some(&OrderId::new("BRK-1").expect("order id"))
    );
    assert_eq!(expected.key().side(), Side::Sell);
    assert_eq!(expected.state(), OrderState::Filled);
    assert_eq!(expected.progress().cumulative_filled(), shares(10));
    assert_eq!(expected.progress().order_qty_raw(), 10);

    let observed = BrokerOrderView::new(
        OrderKey::new(
            None,
            Some(OrderId::new("BRK-1").expect("order id")),
            instrument(),
            Side::Sell,
        ),
        OrderState::Filled,
        None,
        FillProgress::new(shares(10), shares(0)).expect("progress"),
        Some(price(9_900)),
        pit(NOW_NS),
    )
    .expect("broker view");

    let finding = classify(Some(&expected), Some(&observed), budget()).expect("classify");
    assert_eq!(finding.state, ReconcileState::Matched);
    assert_eq!(finding.cause, None);
    assert!(finding.actions.is_empty());
    assert!(!finding.blocks_new_entry());
}

// ── 2. the field that is not a copy: remaining + cancelled ───────────────────

/// A 100-share order that filled 40 and had its unfilled 60 cancelled.
fn partially_filled_then_cancelled() -> OrderRecord {
    let netted = solo_netting(
        "i-w07",
        "W07",
        Side::Sell,
        100,
        Some(price(9_900)),
        instrument(),
    );
    let intent = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");

    let record = resting(intent);
    let record = reduce_order(
        &record,
        &OrderEvent::Fill {
            fill_id: FillId::new("F-1").expect("fill id"),
            qty: shares(40),
            price: price(9_900),
            fee: money(60),
        },
    )
    .expect("partial fill")
    .next;
    let record = reduce_order(&record, &OrderEvent::CancelRequested)
        .expect("cancel request")
        .next;
    reduce_order(
        &record,
        &OrderEvent::CancelAck {
            cancelled_qty: shares(60),
        },
    )
    .expect("cancel ack")
    .next
}

/// `ExpectedOrder::from_record` reports the order's **size**, not its
/// post-cancel remainder: `remaining(0) + cancelled(60) + filled(40) == 100`,
/// which is exactly `submitted_qty`.
#[test]
fn a_cancelled_record_still_reports_the_size_it_was_ordered_for() {
    let record = partially_filled_then_cancelled();
    assert_eq!(record.state(), OrderState::Cancelled);
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.remaining(), shares(0));
    assert_eq!(record.cancelled(), shares(60));

    let expected = ExpectedOrder::from_record(&record, 1, NOW_NS).expect("expected order");
    assert_eq!(expected.progress().cumulative_filled(), shares(40));
    assert_eq!(
        expected.progress().remaining(),
        shares(60),
        "remaining + cancelled — the quantity that is not filled"
    );
    assert_eq!(
        expected.progress().order_qty_raw(),
        record.submitted_qty().raw(),
        "order_qty_raw is the size of the order, which a cancel does not shrink"
    );
}

/// The routine case: the broker agrees the order ended after 40.
#[test]
fn a_cancelled_record_matches_a_cancelled_broker_report() {
    let record = partially_filled_then_cancelled();
    let expected = ExpectedOrder::from_record(&record, 1, NOW_NS).expect("expected order");
    let observed = BrokerOrderView::new(
        OrderKey::new(
            None,
            Some(OrderId::new("BRK-1").expect("order id")),
            instrument(),
            Side::Sell,
        ),
        OrderState::Cancelled,
        Some(BrokerTermination::CancelReported),
        FillProgress::new(shares(40), shares(0)).expect("progress"),
        Some(price(9_900)),
        pit(NOW_NS),
    )
    .expect("broker view");

    let finding = classify(Some(&expected), Some(&observed), budget()).expect("classify");
    assert_eq!(finding.state, ReconcileState::Matched);
    assert_eq!(finding.cause, None);
}

/// The discriminating case, and the reason the adapter adds `cancelled` back.
///
/// Broker truth says the whole 100 filled while our record is locally
/// `CANCELLED` at 40. The real finding is a terminal contradiction — two
/// terminal states that cannot both be true — and it must not be hidden behind
/// an arithmetic complaint.
///
/// The second half of this test is the negative control: the same comparison
/// with the post-cancel remainder (40 instead of 100) reports
/// `QTY_OVER_ORDER`, "broker filled 100 > ordered 40", which is false — the
/// order *was* for 100.
#[test]
fn a_cancelled_record_against_a_filled_broker_is_a_terminal_contradiction() {
    let record = partially_filled_then_cancelled();
    let observed = BrokerOrderView::new(
        OrderKey::new(
            None,
            Some(OrderId::new("BRK-1").expect("order id")),
            instrument(),
            Side::Sell,
        ),
        OrderState::Filled,
        None,
        FillProgress::new(shares(100), shares(0)).expect("progress"),
        Some(price(9_900)),
        pit(NOW_NS),
    )
    .expect("broker view");

    let expected = ExpectedOrder::from_record(&record, 1, NOW_NS).expect("expected order");
    let finding = classify(Some(&expected), Some(&observed), budget()).expect("classify");
    assert_eq!(finding.state, ReconcileState::ManualInterventionRequired);
    assert_eq!(finding.cause, Some(MismatchCause::TerminalContradiction));
    assert!(finding.blocks_new_entry());

    // Negative control: the reading the adapter does not use.
    let post_cancel_remainder = ExpectedOrder::new(
        OrderKey::new(
            Some(intent_id("i-w07")),
            Some(OrderId::new("BRK-1").expect("order id")),
            instrument(),
            Side::Sell,
        ),
        OrderState::Cancelled,
        FillProgress::new(record.cumulative_filled(), record.remaining()).expect("progress"),
        1,
        NOW_NS,
    )
    .expect("expected order");
    assert_eq!(post_cancel_remainder.progress().order_qty_raw(), 40);
    let wrong =
        classify(Some(&post_cancel_remainder), Some(&observed), budget()).expect("classify");
    assert_eq!(wrong.cause, Some(MismatchCause::QtyOverOrder));
    assert_ne!(
        wrong.cause, finding.cause,
        "the two readings do not agree, which is why the adapter fixes one"
    );
}

// ── 3. the idempotency key survives the bridge path ──────────────────────────

/// The W1 golden derives its key straight from the four inputs and pins the
/// digest. The same four inputs arriving as a netted delta must land on that
/// identical digest — otherwise a restart that rebuilt the intent from netting
/// would submit under a second key and the duplicate-submit guard would be
/// blind.
#[test]
fn bridge_derives_the_pinned_idempotency_digest() {
    let w1_instrument = InstrumentId::new("KRX:005930").expect("instrument");
    let netted = solo_netting(
        "INT-0001",
        "W01",
        Side::Buy,
        100,
        Some(price(10_000)),
        w1_instrument.clone(),
    );
    let intent = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        &intent_id("INT-0001"),
        7,
        3,
        TimeInForce::Day,
    )
    .expect("order intent");

    assert_eq!(
        intent.idempotency_key().as_str(),
        "7a798867e2c3e624e2b652026e8a6f463c6924e4622bc5b1781491e66e341d3a"
    );
    assert_eq!(
        intent.idempotency_key(),
        &IdempotencyKey::derive("KR-ACCT-1", &w1_instrument, "INT-0001", 7).expect("key")
    );
}

// ── 4. the small mappings ────────────────────────────────────────────────────

/// A delta with no limit becomes a `MARKET` order carrying no price — the
/// shape `OrderIntent::new` would refuse if the two disagreed.
#[test]
fn a_limitless_delta_becomes_a_market_order() {
    let netted = solo_netting("i-w07", "W07", Side::Sell, 10, None, instrument());
    let intent = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Ioc,
    )
    .expect("order intent");
    assert_eq!(intent.kind(), OrderKind::Market);
    assert_eq!(intent.limit_price(), None);
    assert_eq!(intent.tif(), TimeInForce::Ioc);

    let view = PreflightIntent::from_order_intent(
        &intent,
        MarketId::Kr,
        Purpose::ProtectiveExit,
        ExecutionMode::Shadow,
    )
    .expect("preflight view");
    assert_eq!(view.kind(), PreflightOrderKind::Market);
    assert!(view.is_protective());
}

/// The two order-kind vocabularies are the same two words, both ways.
#[test]
fn order_kind_and_preflight_order_kind_round_trip() {
    for kind in OrderKind::ALL {
        let narrowed: PreflightOrderKind = kind.into();
        assert_eq!(narrowed.code(), kind.code());
        assert_eq!(OrderKind::from(narrowed), kind);
    }
    for kind in PreflightOrderKind::ALL {
        let widened: OrderKind = kind.into();
        assert_eq!(widened.code(), kind.code());
        assert_eq!(PreflightOrderKind::from(widened), kind);
    }
}

/// An event with no execution in it must not reach a ledger whose rows are all
/// executions. There is no empty-fill fallback.
#[test]
fn only_a_fill_event_becomes_a_broker_fill() {
    let order_id = OrderId::new("BRK-1").expect("order id");
    let not_fills = [
        OrderEvent::PreflightPassed,
        OrderEvent::Ack,
        OrderEvent::CancelRequested,
        OrderEvent::CancelAck {
            cancelled_qty: shares(10),
        },
        OrderEvent::Rejected {
            reason: "TOO_LATE".to_string(),
        },
        OrderEvent::Unknown {
            reason: "TIMEOUT".to_string(),
        },
    ];
    for event in &not_fills {
        let err =
            BrokerFill::from_fill_event(event, &order_id, Side::Sell).expect_err("not a fill");
        assert!(
            matches!(err, ExecutionError::Refused(_)),
            "expected a refusal for {event:?}, got {err:?}"
        );
    }
}

// ── 5. P0 (GPT-AUTO-CHECK-8c-0004): the submit identity is bound ─────────────
//
// `GPT-AUTO-CHECK-8c-0004` P0-1: the netted broker delta used to be paired with
// a caller-supplied bag of ids, so `SELL 10` authorized by `W07` on scenario
// `scn-W07` revision 3 could be submitted as `totally-unbound-carrier` pinned
// to an unrelated scenario, package and decision — and `intent_id` is an input
// to the restart-stable idempotency digest.
//
// The fix is that `from_broker_order` takes the whole `NettingResult`. The
// hostile carrier of the audit's probe is no longer a refusal path but an
// absent one: there is no parameter through which a scenario revision, a
// package hash or a decision id can be supplied at all. What remains to pin is
// the refusals and the digest.

/// The §14 example: `W01 ADD +20`, `W07 EXIT −30` → one broker `SELL 10`
/// carried by `i-w07` alone.
fn strategy_14_netting() -> NettingResult {
    let batch = vec![
        strategy_intent("i-w01", "W01", Side::Buy, 20, 10_000, 1),
        strategy_intent("i-w07", "W07", Side::Sell, 30, 9_900, 2),
    ];
    net_intents(&account(), &instrument(), &batch).expect("netting")
}

/// The audit's probe carrier. `totally-unbound-carrier` is in no attribution
/// layer of this batch, so it carries none of the delta and cannot name the
/// submission.
#[test]
fn p0_8c0004_an_unbound_intent_id_cannot_carry_the_netted_delta() {
    let netted = strategy_14_netting();
    let err = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        &intent_id("totally-unbound-carrier"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect_err("an unrelated intent id may not carry this delta");
    assert_eq!(
        err,
        ExecutionError::UnboundProvenance {
            intent_id: "totally-unbound-carrier".to_string(),
            reason: "names no executed allocation carrying this delta",
        }
    );
}

/// `i-w01` is a real intent of this very batch — it is in `INTENT_ATTRIBUTION`
/// — but its whole +20 was netted internally, so it reached the broker with
/// nothing and has no `EXECUTED_ALLOCATION` row. Being in the batch is not
/// being a carrier.
#[test]
fn p0_8c0004_an_internally_netted_intent_is_not_a_carrier() {
    let netted = strategy_14_netting();
    assert!(
        netted
            .intent_attribution()
            .iter()
            .any(|row| *row.intent_id() == intent_id("i-w01")),
        "i-w01 is in layer 1"
    );
    assert!(
        !netted
            .executed_allocation()
            .iter()
            .any(|row| *row.intent_id() == intent_id("i-w01")),
        "and in no row of layer 2"
    );

    let err = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        &intent_id("i-w01"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect_err("an internally netted intent carries none of the delta");
    assert!(
        matches!(err, ExecutionError::UnboundProvenance { .. }),
        "got {err}"
    );
}

/// The order and the provenance must describe the same delta. A quantity, a
/// limit, a side, an instrument or an account that is not the batch's own is
/// refused rather than submitted under this batch's pins.
#[test]
fn p0_8c0004_an_order_that_is_not_the_netted_delta_is_refused() {
    let netted = strategy_14_netting();

    // Each "other order" is itself a real netted delta. A `BrokerOrder` has no
    // literal form and no setter outside the crate, so the only way to hold
    // one that is not *this* batch's delta is to net a different batch
    // (`GPT-AUTO-CHECK-8c-0005` P0-1) — which is also the closest a caller can
    // get to the substitution this golden refuses.
    let bigger = solo_netting(
        "i-w07",
        "W07",
        Side::Sell,
        11,
        Some(price(9_900)),
        instrument(),
    );
    let repriced = solo_netting(
        "i-w07",
        "W07",
        Side::Sell,
        10,
        Some(price(9_800)),
        instrument(),
    );
    let flipped = solo_netting(
        "i-w07",
        "W07",
        Side::Buy,
        10,
        Some(price(9_900)),
        instrument(),
    );
    let elsewhere = solo_netting(
        "i-w07",
        "W07",
        Side::Sell,
        10,
        Some(price(9_900)),
        InstrumentId::new("KR-000660").expect("instrument"),
    );
    let other_key = AccountKey::new("KR-ACCT-2", MarketId::Kr).expect("account");
    let elsewhere_intents = vec![
        StrategyIntent::new(
            intent_id("i-w07"),
            StrategyId::new("W07").expect("strategy id"),
            pin("W07"),
            Some(LotId::new("lot-W07").expect("lot id")),
            other_key.clone(),
            instrument(),
            Side::Sell,
            shares(10),
            Some(price(9_900)),
            ordering(1),
        )
        .expect("strategy intent"),
    ];
    let other_account =
        net_intents(&other_key, &instrument(), &elsewhere_intents).expect("netting");

    for foreign in [&bigger, &repriced, &flipped, &elsewhere, &other_account] {
        let order = foreign.broker_delta().expect("delta");
        let err = OrderIntent::from_broker_order(
            order,
            &netted,
            &intent_id("i-w07"),
            1,
            POSITION_REVISION,
            TimeInForce::Day,
        )
        .expect_err("this is not the batch's broker delta");
        assert_eq!(
            err,
            ExecutionError::UnboundProvenance {
                intent_id: "i-w07".to_string(),
                reason: "the order handed in is not this batch's broker delta",
            },
            "for {order:?}"
        );
    }
}

/// A batch that nets exactly flat asks the broker for nothing, so no identity
/// can be bound to it.
#[test]
fn p0_8c0004_a_flat_batch_has_no_delta_to_carry() {
    let batch = vec![
        strategy_intent("i-w01", "W01", Side::Buy, 30, 10_000, 1),
        strategy_intent("i-w07", "W07", Side::Sell, 30, 9_900, 2),
    ];
    let netted = net_intents(&account(), &instrument(), &batch).expect("netting");
    assert!(netted.broker_delta().is_none());
    assert_eq!(netted.submit_identity(), None);

    // The order is a genuine delta of another batch; what it cannot be is this
    // batch's, because this batch asked the broker for nothing.
    let other = strategy_14_netting();
    let err = OrderIntent::from_broker_order(
        other.broker_delta().expect("the other batch's delta"),
        &netted,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect_err("no delta");
    assert_eq!(
        err,
        ExecutionError::UnboundProvenance {
            intent_id: "i-w07".to_string(),
            reason: "the netted batch produced no broker order",
        }
    );
}

/// With several carriers, `submit_identity` is the causally first one and any
/// other carrier is accepted too — the rule refuses non-contributors, it does
/// not pick a winner for the caller. Whichever is chosen, the pins are that
/// carrier's own.
#[test]
fn p0_8c0004_any_contributing_carrier_is_accepted_and_the_default_is_deterministic() {
    let batch = vec![
        strategy_intent("i-buy", "B00", Side::Buy, 20, 10_000, 1),
        strategy_intent("i-s1", "S01", Side::Sell, 10, 9_900, 2),
        strategy_intent("i-s2", "S02", Side::Sell, 10, 9_900, 3),
        strategy_intent("i-s3", "S03", Side::Sell, 10, 9_900, 4),
    ];
    let netted = net_intents(&account(), &instrument(), &batch).expect("netting");
    let delta = netted.broker_delta().expect("delta");
    assert_eq!(delta.qty(), shares(10), "30 sold − 20 bought");
    assert_eq!(
        netted.submit_identity(),
        Some(&intent_id("i-s1")),
        "the causally first contributor"
    );

    for (carrier, strategy) in [("i-s1", "S01"), ("i-s2", "S02"), ("i-s3", "S03")] {
        let intent = OrderIntent::from_broker_order(
            delta,
            &netted,
            &intent_id(carrier),
            1,
            POSITION_REVISION,
            TimeInForce::Day,
        )
        .expect("a contributing carrier");
        assert_eq!(intent.intent_id(), carrier);
        assert_eq!(
            intent.scenario_pin(),
            &ScenarioPin::new(format!("scn-{strategy}"), 3).expect("scenario pin"),
            "each carrier submits under its own provenance"
        );
        assert_eq!(intent.entry_decision_id(), format!("dec-{strategy}"));
    }

    // The fully netted buyer is still not a carrier.
    assert!(
        OrderIntent::from_broker_order(
            delta,
            &netted,
            &intent_id("i-buy"),
            1,
            POSITION_REVISION,
            TimeInForce::Day,
        )
        .is_err()
    );
}

/// Restart safety, end to end: re-running netting from the same intents and
/// re-deriving the intent, then round-tripping that intent through its own wire
/// form, lands on one digest. A carrier substituted on replay would move it —
/// which is why the substitution has no API.
#[test]
fn p0_8c0004_a_restart_and_a_wire_round_trip_reproduce_one_digest() {
    let first = strategy_14_netting();
    let intent = OrderIntent::from_broker_order(
        first.broker_delta().expect("delta"),
        &first,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");

    // Restart: the same intents netted again, the same carrier bound again.
    let replayed = strategy_14_netting();
    assert_eq!(replayed, first, "netting is deterministic");
    let rebuilt = OrderIntent::from_broker_order(
        replayed.broker_delta().expect("delta"),
        &replayed,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    assert_eq!(rebuilt, intent);

    // Wire: persisted and read back through the validating `TryFrom`.
    let json = serde_json::to_string(&intent).expect("serialize");
    let restored: OrderIntent = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(restored, intent);
    assert_eq!(restored.idempotency_key(), intent.idempotency_key());
    assert_eq!(
        restored.idempotency_key(),
        &IdempotencyKey::derive(ACCOUNT_ID, &instrument(), "i-w07", 1).expect("key")
    );
    assert_eq!(restored.scenario_pin(), intent.scenario_pin());
    assert_eq!(restored.package_pin(), intent.package_pin());
    assert_eq!(restored.entry_decision_id(), "dec-W07");
}

/// The other half of the audit's sketch: a carrier for `i-w07` with a
/// mismatched scenario revision, package hash or decision id. It cannot be
/// *supplied*, so the only way to get one is to change the intent itself — and
/// that changes who the fill is attributed to and what the lot is pinned to, in
/// every layer at once, which is the property the fix is for.
#[test]
fn p0_8c0004_a_mismatched_pin_has_to_change_the_intent_it_cannot_be_attached() {
    let authoritative = strategy_14_netting();
    let bound = OrderIntent::from_broker_order(
        authoritative.broker_delta().expect("delta"),
        &authoritative,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    assert_eq!(bound.scenario_pin().scenario_revision(), 3);
    assert_eq!(bound.package_pin().package_hash(), PACKAGE_HASH);

    // A batch whose W07 intent really is on revision 999 and another package.
    let hostile_batch = vec![
        strategy_intent("i-w01", "W01", Side::Buy, 20, 10_000, 1),
        StrategyIntent::new(
            intent_id("i-w07"),
            StrategyId::new("W07").expect("strategy id"),
            pin_with("W07", &"c".repeat(64), 999),
            Some(LotId::new("lot-W07").expect("lot id")),
            account(),
            instrument(),
            Side::Sell,
            shares(30),
            Some(price(9_900)),
            ordering(2),
        )
        .expect("strategy intent"),
    ];
    let hostile = net_intents(&account(), &instrument(), &hostile_batch).expect("netting");

    // The broker delta is byte-identical — the difference is only provenance.
    assert_eq!(hostile.broker_delta(), authoritative.broker_delta());
    assert_ne!(
        hostile.executed_allocation(),
        authoritative.executed_allocation()
    );

    let rebound = OrderIntent::from_broker_order(
        hostile.broker_delta().expect("delta"),
        &hostile,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    assert_eq!(
        rebound.scenario_pin().scenario_revision(),
        999,
        "the order reports the revision its own intent carried"
    );
    assert_eq!(rebound.package_pin().package_hash(), "c".repeat(64));

    // Which is the point: the two orders are distinguishable, and the delta
    // authorized by revision 3 can never be recorded as revision 999.
    assert_ne!(rebound, bound);
    assert_eq!(
        rebound.idempotency_key(),
        bound.idempotency_key(),
        "the submit key is account × instrument × intent × revision, which did not change"
    );
}

// ── 5. ownership report → position truth → preflight ───────────────────

/// One reconciliation pass, two instruments, two opposite verdicts at the gate.
///
/// `KR-005930` is ours: our lot and the broker's holding agree, so
/// [`classify_holdings`] calls it `BOT_OWNED` and a buy passes. `KR-000660` is
/// on the broker's books and on none of ours — the `OrphanBrokerState` of
/// IMP-40 §18 — so it is `EXTERNAL`, and the same buy is refused with
/// `OWNERSHIP_BLOCKED` without the reconciler and the gate sharing a type.
///
/// The seam under test is [`PositionTruth::from_ownership`]: both answers are
/// read off the report's own predicates, per instrument.
#[test]
fn an_ownership_report_gates_preflight_per_instrument() {
    let ours = instrument();
    let orphan = InstrumentId::new("KR-000660").expect("instrument");

    let report = classify_holdings(
        &[LocalLot::new(ours.clone(), shares(100), pin("W01")).expect("local lot")],
        &[
            BrokerHolding::new(ours.clone(), shares(100)).expect("holding"),
            BrokerHolding::new(orphan.clone(), shares(40)).expect("holding"),
        ],
    )
    .expect("ownership report");
    assert_eq!(report.holdings[0].status, OwnershipStatus::BotOwned);
    assert_eq!(report.holdings[1].status, OwnershipStatus::External);
    assert_eq!(report.blocked(), vec![&orphan]);

    // ── our own name: not blocked, and the buy passes ─────────────────────
    let truth = PositionTruth::from_ownership(&report, &ours, NOW_NS - SEC_NS).expect("truth");
    assert!(!truth.ownership_blocked());
    assert!(truth.protective_allowed());
    assert_eq!(
        truth.reconcile_state(),
        None,
        "holdings say nothing about open orders"
    );
    assert_eq!(truth.as_of_ns(), NOW_NS - SEC_NS);

    let permit = run_preflight(&buy_view(ours.clone()), &truth);
    assert_eq!(permit.route, Route::Shadow);
    assert!(permit.warnings.is_empty());

    // ── the orphan: blocked both ways ─────────────────────────────────────
    let orphan_truth =
        PositionTruth::from_ownership(&report, &orphan, NOW_NS - SEC_NS).expect("truth");
    assert!(orphan_truth.ownership_blocked());
    assert!(
        !orphan_truth.protective_allowed(),
        "IMP-40 §18: the bot never liquidates a holding it did not open"
    );

    let deny = try_preflight(&buy_view(orphan.clone()), &orphan_truth).expect_err("deny");
    assert_eq!(deny.reason, DenyReason::OwnershipBlocked);
    assert_eq!(deny.reason.check(), Some(CheckId::PositionTruth));

    let protective =
        try_preflight(&protective_view(orphan.clone()), &orphan_truth).expect_err("deny");
    assert_eq!(protective.reason, DenyReason::OwnershipBlocked);

    // ── a name the report never mentions is a flat position, not missing
    //    evidence ───────────────────────────────────────────────────────────
    let untouched = InstrumentId::new("KR-035420").expect("instrument");
    let untouched_truth =
        PositionTruth::from_ownership(&report, &untouched, NOW_NS - SEC_NS).expect("truth");
    assert!(!untouched_truth.ownership_blocked());
    assert!(untouched_truth.protective_allowed());
    run_preflight(&buy_view(untouched), &untouched_truth);
}

/// The other half of the seam: a reconcile finding's state, attached to the
/// same truth, stops the order the ownership answer alone would have let past.
#[test]
fn a_reconcile_finding_state_reaches_the_gate_through_the_same_truth() {
    let report = classify_holdings(
        &[LocalLot::new(instrument(), shares(100), pin("W01")).expect("local lot")],
        &[BrokerHolding::new(instrument(), shares(100)).expect("holding")],
    )
    .expect("ownership report");
    let truth =
        PositionTruth::from_ownership(&report, &instrument(), NOW_NS - SEC_NS).expect("truth");

    let recovering = truth.with_reconcile(ReconcileState::Recovering);
    let deny = try_preflight(&buy_view(instrument()), &recovering).expect_err("deny");
    assert_eq!(deny.reason, DenyReason::ReconcilePending);
    assert_eq!(deny.reason.check(), Some(CheckId::ReconcileState));

    let lagging = truth.with_reconcile(ReconcileState::Lagging);
    let permit = run_preflight(&buy_view(instrument()), &lagging);
    assert_eq!(permit.warnings, vec![Warn::ReconcileLagging]);
}

/// A buy the healthy fixture permits: 10 shares at 99.00, inside the budget and
/// on the KR tick grid.
fn buy_view(instrument_id: InstrumentId) -> PreflightIntent {
    preflight_view(instrument_id, Side::Buy, Purpose::Add)
}

/// The protection fallback on the same instrument.
fn protective_view(instrument_id: InstrumentId) -> PreflightIntent {
    preflight_view(instrument_id, Side::Sell, Purpose::ProtectiveExit)
}

fn preflight_view(instrument_id: InstrumentId, side: Side, purpose: Purpose) -> PreflightIntent {
    PreflightIntent::new(
        "i-gate",
        ACCOUNT_ID,
        MarketId::Kr,
        instrument_id,
        side,
        purpose,
        PreflightOrderKind::Limit,
        shares(10),
        Some(price(9_900)),
        POSITION_REVISION,
        ExecutionMode::Shadow,
    )
    .expect("preflight intent")
}

// ── 6. P0 (GPT-AUTO-CHECK-8c-0005): the netting result cannot be fabricated ──
//
// `8c-0004` bound the submission to `result.broker_delta` and to a row of
// `result.executed_allocation`. `8c-0005` showed that was a comparison of two
// values the same caller had built: with every field public, a hand-written
// `NettingResult` whose delta happened to equal the order, carrying a row
// pinned to `scn-FORGED:999` / package `9.9.9` / `dec-forged`, walked through
// `from_broker_order` without `net_intents` ever running.
//
// The fields are now private with read-only accessors, so the probe's literal
// has no form at all — that half is pinned by the `compile_fail` doctests on
// `NettingResult`, `ExecutedAllocation` and `VirtualFillAllocation`, which the
// `cargo test` doc run executes. What is left for a runtime golden is what a
// caller *can* still do: carry a hostile pin on a real intent through real
// netting. These pin what that buys.

/// The probe's provenance — the same eight fields it forged — now on a real
/// `StrategyIntent`, which is the one door provenance enters by.
fn forged_pin() -> PositionPin {
    PositionPin::new(
        "pkg-W07".to_string(),
        "a".repeat(64),
        "9.9.9".to_string(),
        "scn-FORGED".to_string(),
        999,
        "pm.forged".to_string(),
        "dec-forged".to_string(),
        "W07".to_string(),
    )
    .expect("position pin")
}

/// One intent carrying [`forged_pin`], netted alone.
fn forged_netting() -> NettingResult {
    let intents = vec![
        StrategyIntent::new(
            intent_id("i-forged"),
            StrategyId::new("W07").expect("strategy id"),
            forged_pin(),
            Some(LotId::new("lot-W07").expect("lot id")),
            account(),
            instrument(),
            Side::Sell,
            shares(10),
            Some(price(9_900)),
            ordering(1),
        )
        .expect("strategy intent"),
    ];
    net_intents(&account(), &instrument(), &intents).expect("netting")
}

/// A result may only authorize the delta it produced, and it may only be named
/// by an intent that carries part of that delta.
///
/// The probe paired the §14 batch's order with a fabricated result. The
/// closest reachable form is pairing it with *another real batch's* result —
/// and that is `UnboundProvenance`, because the order handed in is not that
/// batch's delta. A hostile pin therefore reaches an order only as the
/// provenance of its own batch's own delta, which is exactly what
/// `STRATEGY.md` §3-5 means by immutable provenance: it says who authorized
/// this order, and it is never borrowed from elsewhere.
#[test]
fn p0_8c0005_a_result_authorizes_only_the_delta_it_produced() {
    let honest = strategy_14_netting();
    let hostile = forged_netting();

    // Its own delta: accepted, and the order records that batch's own pins.
    let own = OrderIntent::from_broker_order(
        hostile.broker_delta().expect("delta"),
        &hostile,
        &intent_id("i-forged"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("a batch may submit its own delta");
    assert_eq!(own.scenario_pin().scenario_id(), "scn-FORGED");
    assert_eq!(own.scenario_pin().scenario_revision(), 999);
    assert_eq!(own.entry_decision_id(), "dec-forged");

    // The §14 batch's delta under the hostile result: refused. `i-forged`
    // carries none of *that* delta, and that result did not produce it.
    let err = OrderIntent::from_broker_order(
        honest.broker_delta().expect("delta"),
        &hostile,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect_err("this result did not produce that delta");
    assert_eq!(
        err,
        ExecutionError::UnboundProvenance {
            intent_id: "i-w07".to_string(),
            reason: "names no executed allocation carrying this delta",
        }
    );

    // And the honest batch's own submission still names the honest pins, which
    // is the assertion the probe broke.
    let honest_intent = OrderIntent::from_broker_order(
        honest.broker_delta().expect("delta"),
        &honest,
        &intent_id("i-w07"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    assert_eq!(honest_intent.scenario_pin().scenario_id(), "scn-W07");
    assert_eq!(honest_intent.scenario_pin().scenario_revision(), 3);
    assert_eq!(honest_intent.entry_decision_id(), "dec-W07");
    assert_eq!(honest_intent.package_pin().package_hash(), PACKAGE_HASH);
}

/// The real `net_intents` result still bridges, and a restart reproduces the
/// same submission byte for byte: same idempotency digest, same pins, same
/// record after a wire round trip.
#[test]
fn p0_8c0005_the_real_netted_result_keeps_its_digest_across_a_restart() {
    let netted = strategy_14_netting();
    let intent = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        netted.submit_identity().expect("submit identity"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    let digest = intent.idempotency_key().as_str().to_string();

    // The record that carries it survives a wire round trip unchanged...
    let record = OrderRecord::new(intent.clone()).expect("record");
    let json = serde_json::to_string(&record).expect("serialize");
    let reloaded: OrderRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(reloaded, record);
    assert_eq!(reloaded.intent().idempotency_key().as_str(), digest);

    // ...and re-deriving the submission from the same netting result after the
    // restart lands on the same digest and the same provenance.
    let again = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        netted.submit_identity().expect("submit identity"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    assert_eq!(again, intent);
    assert_eq!(again.idempotency_key().as_str(), digest);
}

/// §9-3 (lead 6e 10-14): a human command's high-value confirmation travels from its intent to the
/// order and across both wires; an unconfirmed intent or order serializes without the field, so
/// every document on file keeps its bytes and reads back unconfirmed.
#[test]
fn a_high_value_confirmation_travels_from_the_intent_to_the_order_and_its_wire() {
    let intent = limited_intent(
        "i-h1",
        "W01",
        Side::Buy,
        10,
        Some(price(70_000)),
        1,
        instrument(),
    );
    let plain = serde_json::to_string(&intent).expect("serialize");
    assert!(!plain.contains("high_value_confirmed"), "{plain}");
    assert!(!intent.high_value_confirmed());
    let restored: StrategyIntent = serde_json::from_str(&plain).expect("deserialize");
    assert_eq!(restored, intent);
    let confirmed = intent.clone().with_high_value_confirmed();
    assert!(confirmed.high_value_confirmed());
    let json = serde_json::to_string(&confirmed).expect("serialize");
    let back: StrategyIntent = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, confirmed);

    let netted = solo_netting(
        "i-h1",
        "W01",
        Side::Buy,
        10,
        Some(price(70_000)),
        instrument(),
    );
    let order = OrderIntent::from_broker_order(
        netted.broker_delta().expect("delta"),
        &netted,
        &intent_id("i-h1"),
        1,
        POSITION_REVISION,
        TimeInForce::Day,
    )
    .expect("order intent");
    let unset = serde_json::to_string(&order).expect("serialize");
    assert!(!unset.contains("high_value_confirmed"), "{unset}");
    assert!(!order.high_value_confirmed());
    let order = order.with_high_value_confirmed(true);
    let wire = serde_json::to_string(&order).expect("serialize");
    let read: OrderIntent = serde_json::from_str(&wire).expect("deserialize");
    assert_eq!(read, order);
    assert!(read.high_value_confirmed());
}
