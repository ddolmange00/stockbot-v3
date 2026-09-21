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
use stock_execution::bridge::IntentIds;
use stock_execution::error::ExecutionError;
use stock_execution::idempotency::IdempotencyKey;
use stock_execution::lot::{LotId, LotLedger};
use stock_execution::netting::{
    AccountKey, BrokerOrder, ExecutedAllocation, IntentId, StrategyId, StrategyIntent, net_intents,
};
use stock_execution::order::{
    ExecutionReason, OrderEvent, OrderIntent, OrderKind, OrderRecord, PackagePin, ScenarioPin,
    TimeInForce, reduce_order,
};
use stock_execution::preflight::{
    ApprovalEvidence, BrokerSnapshot, CapitalAccountSnapshot, CheckId, InstrumentStatus,
    MarketState, PreflightClock, PreflightIntent, PreflightOrderKind, PreflightPermit, Route,
    StaleThresholds, preflight,
};
use stock_execution::reconcile::{
    BrokerOrderView, BrokerTermination, ExpectedOrder, FillProgress, LagBudget, MismatchCause,
    OrderKey, classify,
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

fn ids(intent: &str, revision: u32) -> IntentIds {
    IntentIds {
        intent_id: intent_id(intent),
        intent_revision: revision,
        scenario_pin: ScenarioPin::new("SC-1", 2).expect("scenario pin"),
        package_pin: PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
        entry_decision_id: "DEC-1".to_string(),
    }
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
    StrategyIntent {
        intent_id: intent_id(id),
        strategy_id: StrategyId::new(strategy).expect("strategy id"),
        scenario_id: format!("scn-{strategy}"),
        scenario_revision: 3,
        package_hash: "a".repeat(64),
        lot_id: Some(LotId::new(format!("lot-{strategy}")).expect("lot id")),
        account: account(),
        instrument_id: instrument(),
        side,
        qty: shares(qty),
        limit: Some(price(limit)),
        ordering: ordering(seq),
    }
}

fn owner_pin(strategy: &str) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        "b".repeat(64),
        "1.0.0".to_string(),
        format!("scn-{strategy}"),
        3,
        "pm.v1".to_string(),
        format!("dec-{strategy}"),
        strategy.to_string(),
    )
    .expect("position pin")
}

/// Runs the eleven checks against a healthy KR snapshot set. A LIMIT order
/// needs no quote (check 11), so none is supplied.
fn run_preflight(intent: &PreflightIntent) -> PreflightPermit {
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
        &ApprovalEvidence::none(),
        PreflightClock::new(NOW_NS),
    )
    .expect("permit")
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
    let delta = netted.broker_delta.as_ref().expect("broker delta");
    assert_eq!(delta.side, Side::Sell);
    assert_eq!(delta.qty, shares(10), "30 sold − 20 bought");
    assert_eq!(
        delta.limit,
        Some(price(9_900)),
        "only W07 carries the delta, so only its limit constrains it"
    );
    assert_eq!(netted.executed_allocation.len(), 1);
    assert_eq!(netted.executed_allocation[0].intent_id, intent_id("i-w07"));
    assert_eq!(netted.internal_netted_qty_raw(), 20);

    // ── hop 2: broker delta → order intent ───────────────────────────────
    let ids = ids("i-w07", 1);
    let intent = OrderIntent::from_broker_order(delta, &ids, POSITION_REVISION, TimeInForce::Day)
        .expect("order intent");
    assert_eq!(intent.intent_id(), "i-w07");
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

    let permit = run_preflight(&view);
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
        &netted.executed_allocation,
        None,
        AllocationRule::ProRata,
    )
    .expect("allocation");
    assert_eq!(rows.len(), 1, "W01 was internally netted, so it has no row");
    assert_eq!(rows[0].intent_id, intent_id("i-w07"));
    assert_eq!(rows[0].strategy_id.as_str(), "W07");
    assert_eq!(rows[0].scenario_revision, 3);
    assert_eq!(
        rows[0].lot_id.as_ref().map(LotId::as_str),
        Some("lot-W07"),
        "lot attribution survives netting"
    );
    assert_eq!(rows[0].allocated_qty, shares(10), "the whole fill");
    assert_eq!(rows[0].allocated_fee, money(15), "and the whole fee");
    assert_eq!(rows[0].allocated_slippage, None, "no reference price given");
    assert!(
        !rows.iter().any(|row| row.intent_id == intent_id("i-w01")),
        "a virtual +20 must never be recorded as a real fill"
    );

    // ── hop 6: allocation → lot ledger ───────────────────────────────────
    let owner = owner_pin("W07");
    let mut ledger = LotLedger::new(instrument());
    let opening = allocate_fill(
        &BrokerFill {
            fill_id: FillId::new("F-0").expect("fill id"),
            order_id: OrderId::new("BRK-0").expect("order id"),
            side: Side::Buy,
            qty: shares(30),
            price: price(9_000),
            fee: money(0),
        },
        &[ExecutedAllocation {
            intent_id: intent_id("i-open"),
            strategy_id: StrategyId::new("W07").expect("strategy id"),
            scenario_id: "scn-W07".to_string(),
            scenario_revision: 3,
            lot_id: Some(LotId::new("lot-W07").expect("lot id")),
            side: Side::Buy,
            qty: shares(30),
            ordering: ordering(0),
        }],
        None,
        AllocationRule::ProRata,
    )
    .expect("opening allocation");
    ledger
        .open_lot(&opening[0], price(9_000), &owner)
        .expect("open lot");
    let lot_id = LotId::new("lot-W07").expect("lot id");
    // 30 × 90.00 = 2,700.00.
    assert_eq!(
        ledger.lot(&lot_id).expect("lot").cost_basis(),
        money(270_000)
    );

    ledger
        .reduce_lot(&lot_id, rows[0].allocated_qty)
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
    let intent = OrderIntent::from_broker_order(
        &BrokerOrder {
            account: account(),
            instrument_id: instrument(),
            side: Side::Sell,
            qty: shares(100),
            limit: Some(price(9_900)),
        },
        &ids("i-w07", 1),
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
/// digest. The same four inputs arriving as a [`BrokerOrder`] plus
/// [`IntentIds`] must land on that identical digest — otherwise a restart that
/// rebuilt the intent from netting would submit under a second key and the
/// duplicate-submit guard would be blind.
#[test]
fn bridge_derives_the_pinned_idempotency_digest() {
    let w1_instrument = InstrumentId::new("KRX:005930").expect("instrument");
    let intent = OrderIntent::from_broker_order(
        &BrokerOrder {
            account: AccountKey::new("KR-ACCT-1", MarketId::Kr).expect("account"),
            instrument_id: w1_instrument.clone(),
            side: Side::Buy,
            qty: shares(100),
            limit: Some(price(10_000)),
        },
        &ids("INT-0001", 7),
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
    let intent = OrderIntent::from_broker_order(
        &BrokerOrder {
            account: account(),
            instrument_id: instrument(),
            side: Side::Sell,
            qty: shares(10),
            limit: None,
        },
        &ids("i-w07", 1),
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
