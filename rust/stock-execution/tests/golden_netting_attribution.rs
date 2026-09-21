//! Goldens for intent netting, the fill attribution ledger and the lot book.
//!
//! Every test name maps to a clause of `STRATEGY.md` §14 ("Intent Netting",
//! "Fill Attribution Ledger"), `plan/impl/IMP-40-LIFECYCLE.md` §14/§15 and its
//! Acceptance list (duplicate fill accounting 0, KR/US cross-reference 0) or to
//! IN-0035 (shared-capital arbitration must be order-independent).
//!
//! The shared fixture is the §15 worked example: account `KR-ACCT-1` on
//! `MarketId::Kr`, instrument `KR:005930`, strategies `W01` and `W07`. Prices
//! and money are on the scale-2 grid; quantities are whole shares (scale 0).

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_execution::attribution::{
    AllocationRule, AttributionError, BrokerFill, FillAllocator, allocate_fill,
};
use stock_execution::lot::{LotError, LotId, LotLedger, LotReconcile, PositionLot};
use stock_execution::netting::{
    AccountKey, CancelIntent, ExecutedAllocation, IntentId, NettingError, NettingWarning,
    StrategyId, StrategyIntent, dedup_cancels, net_intents,
};
use stock_position::{FillId, OrderId, Side};

const SCALE: u8 = 2;

// ── fixture helpers ──────────────────────────────────────────────────────────

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

fn money(raw: i64) -> Money {
    Money::new(raw, SCALE).expect("money")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn key(seq: u64) -> OrderingKey {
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

fn strategy_id(id: &str) -> StrategyId {
    StrategyId::new(id).expect("strategy id")
}

fn lot_id(id: &str) -> LotId {
    LotId::new(id).expect("lot id")
}

fn fill_id(id: &str) -> FillId {
    FillId::new(id).expect("fill id")
}

fn order_id(id: &str) -> OrderId {
    OrderId::new(id).expect("order id")
}

fn account() -> AccountKey {
    AccountKey::new("KR-ACCT-1", MarketId::Kr).expect("account")
}

fn us_account() -> AccountKey {
    AccountKey::new("KR-ACCT-1", MarketId::Us).expect("account")
}

fn instrument() -> InstrumentId {
    InstrumentId::new("KR:005930").expect("instrument")
}

/// One intent. `seq` is both the ordering key and the tie-break.
fn intent(
    id: &str,
    strategy: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
    seq: u64,
) -> StrategyIntent {
    StrategyIntent {
        intent_id: intent_id(id),
        strategy_id: strategy_id(strategy),
        scenario_id: format!("scn-{strategy}"),
        scenario_revision: 3,
        package_hash: "a".repeat(64),
        lot_id: Some(lot_id(&format!("lot-{strategy}"))),
        account: account(),
        instrument_id: instrument(),
        side,
        qty: shares(qty),
        limit,
        ordering: key(seq),
    }
}

/// `W01 ADD +20`, `W07 EXIT −30` — `IMP-40-LIFECYCLE.md` §15.
fn strategy_example() -> Vec<StrategyIntent> {
    vec![
        intent("i-w01", "W01", Side::Buy, 20, Some(price(10_000)), 1),
        intent("i-w07", "W07", Side::Sell, 30, Some(price(9_900)), 2),
    ]
}

fn pin(strategy: &str, version: &str) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        "b".repeat(64),
        version.to_string(),
        format!("scn-{strategy}"),
        3,
        "pm.v1".to_string(),
        format!("dec-{strategy}"),
        strategy.to_string(),
    )
    .expect("pin")
}

fn fill(id: &str, side: Side, qty: i64, price_raw: i64, fee_raw: i64) -> BrokerFill {
    BrokerFill {
        fill_id: fill_id(id),
        order_id: order_id("ord-1"),
        side,
        qty: shares(qty),
        price: price(price_raw),
        fee: money(fee_raw),
    }
}

// ── netting: the worked example ──────────────────────────────────────────────

#[test]
fn strategy_example_nets_plus20_minus30_into_one_broker_sell_10() {
    let intents = strategy_example();
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");

    // Broker sees exactly one order for the delta.
    let delta = result.broker_delta.as_ref().expect("broker delta");
    assert_eq!(delta.side, Side::Sell);
    assert_eq!(delta.qty, shares(10));
    assert_eq!(delta.account, account());
    assert_eq!(delta.instrument_id, instrument());

    // Layer 1: the original intents survive netting at full size.
    assert_eq!(result.intent_attribution.len(), 2);
    assert_eq!(result.intent_attribution[0].intent_id, intent_id("i-w01"));
    assert_eq!(result.intent_attribution[0].qty, shares(20));
    assert_eq!(result.intent_attribution[0].side, Side::Buy);
    assert_eq!(result.intent_attribution[1].intent_id, intent_id("i-w07"));
    assert_eq!(result.intent_attribution[1].qty, shares(30));
    assert_eq!(result.intent_attribution[1].side, Side::Sell);

    // Layer 2: only W07 carries the broker delta, and only 10 of its 30.
    assert_eq!(result.executed_allocation.len(), 1);
    assert_eq!(result.executed_allocation[0].intent_id, intent_id("i-w07"));
    assert_eq!(result.executed_allocation[0].qty, shares(10));
    assert_eq!(result.executed_qty_raw(), result.broker_qty_raw());

    // The offset is internal and free.
    assert_eq!(result.internal_netted.len(), 1);
    let netted = &result.internal_netted[0];
    assert_eq!(netted.buy_intent_id, intent_id("i-w01"));
    assert_eq!(netted.sell_intent_id, intent_id("i-w07"));
    assert_eq!(netted.qty, shares(20));
    assert_eq!(netted.fee.raw(), 0);
    assert_eq!(result.internal_netted_qty_raw(), 20);

    assert!(result.warnings.is_empty());
}

#[test]
fn intent_attribution_and_executed_allocation_are_different_books() {
    let result = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    let intended: i64 = result.intent_attribution.iter().map(|a| a.qty.raw()).sum();
    assert_eq!(
        intended, 50,
        "INTENT_ATTRIBUTION is +20 and −30 at full size"
    );
    assert_eq!(
        result.executed_qty_raw(),
        10,
        "EXECUTED_ALLOCATION only ever sums to the broker delta"
    );
}

// ── netting: apportionment ───────────────────────────────────────────────────

/// Three equal sellers split a delta of 10. Largest remainder leaves one unit
/// over and every remainder is identical, so the `OrderingKey` tie-break
/// decides: the causally first intent takes it.
#[test]
fn three_strategies_split_a_delta_by_largest_remainder_with_ordering_tie_break() {
    let intents = vec![
        intent("i-buy", "B00", Side::Buy, 20, None, 1),
        intent("i-s1", "S01", Side::Sell, 10, None, 2),
        intent("i-s2", "S02", Side::Sell, 10, None, 3),
        intent("i-s3", "S03", Side::Sell, 10, None, 4),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");

    assert_eq!(result.broker_qty_raw(), 10);
    let allocated: Vec<(String, i64)> = result
        .executed_allocation
        .iter()
        .map(|a| (a.intent_id.to_string(), a.qty.raw()))
        .collect();
    assert_eq!(
        allocated,
        vec![
            ("i-s1".to_string(), 4),
            ("i-s2".to_string(), 3),
            ("i-s3".to_string(), 3),
        ]
    );
    assert_eq!(
        result.executed_qty_raw(),
        10,
        "Σ allocated == delta exactly"
    );
}

/// Unequal weights, one leftover unit, no tie: it goes to the largest
/// fractional remainder (50/100 beats 40/100 and 10/100).
#[test]
fn largest_remainder_places_the_leftover_unit_on_the_largest_fraction() {
    let intents = vec![
        intent("i-buy", "B00", Side::Buy, 93, None, 1),
        intent("i-s1", "S01", Side::Sell, 50, None, 2),
        intent("i-s2", "S02", Side::Sell, 30, None, 3),
        intent("i-s3", "S03", Side::Sell, 20, None, 4),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");

    assert_eq!(result.broker_qty_raw(), 7);
    let allocated: Vec<i64> = result
        .executed_allocation
        .iter()
        .map(|a| a.qty.raw())
        .collect();
    assert_eq!(allocated, vec![4, 2, 1]);
    assert_eq!(result.executed_qty_raw(), 7);
}

/// IN-0035: the answer depends on `OrderingKey`, never on which thread
/// finished first.
#[test]
fn shuffled_input_produces_an_identical_result() {
    let ordered = vec![
        intent("i-buy", "B00", Side::Buy, 20, None, 1),
        intent("i-s1", "S01", Side::Sell, 10, None, 2),
        intent("i-s2", "S02", Side::Sell, 10, None, 3),
        intent("i-s3", "S03", Side::Sell, 10, None, 4),
    ];
    let shuffled = vec![
        ordered[2].clone(),
        ordered[0].clone(),
        ordered[3].clone(),
        ordered[1].clone(),
    ];

    let a = net_intents(&account(), &instrument(), &ordered).expect("netting");
    let b = net_intents(&account(), &instrument(), &shuffled).expect("netting");
    assert_eq!(a, b);
}

#[test]
fn two_intents_sharing_an_ordering_key_are_refused() {
    let intents = vec![
        intent("i-a", "S01", Side::Buy, 10, None, 7),
        intent("i-b", "S02", Side::Sell, 10, None, 7),
    ];
    let err = net_intents(&account(), &instrument(), &intents).expect_err("ambiguous");
    assert_eq!(err, NettingError::AmbiguousOrdering("evt-0007".to_string()));
}

#[test]
fn duplicate_intent_id_is_refused() {
    let intents = vec![
        intent("i-a", "S01", Side::Buy, 10, None, 1),
        intent("i-a", "S02", Side::Sell, 10, None, 2),
    ];
    let err = net_intents(&account(), &instrument(), &intents).expect_err("duplicate");
    assert_eq!(err, NettingError::DuplicateIntent(intent_id("i-a")));
}

#[test]
fn non_positive_quantity_is_refused() {
    let intents = vec![intent("i-a", "S01", Side::Buy, 0, None, 1)];
    let err = net_intents(&account(), &instrument(), &intents).expect_err("qty");
    assert!(matches!(err, NettingError::InvalidQty { .. }));
}

#[test]
fn empty_batch_is_refused_rather_than_returning_an_empty_result() {
    let err = net_intents(&account(), &instrument(), &[]).expect_err("empty");
    assert_eq!(err, NettingError::NoIntents);
}

// ── netting: account and instrument scope ────────────────────────────────────

#[test]
fn an_intent_for_another_instrument_is_refused() {
    let mut intents = strategy_example();
    intents[1].instrument_id = InstrumentId::new("KR:000660").expect("instrument");
    let err = net_intents(&account(), &instrument(), &intents).expect_err("instrument");
    assert!(matches!(err, NettingError::InstrumentMismatch { .. }));
}

/// `IMP-40-LIFECYCLE.md` Acceptance: "KR/US account cross-reference 0". Same
/// account id, other market — still a different account.
#[test]
fn an_intent_from_the_other_market_is_refused() {
    let mut intents = strategy_example();
    intents[1].account = us_account();
    let err = net_intents(&account(), &instrument(), &intents).expect_err("market");
    match err {
        NettingError::AccountMismatch {
            found_market,
            expected_market,
            ..
        } => {
            assert_eq!(found_market, MarketId::Us);
            assert_eq!(expected_market, MarketId::Kr);
        }
        other => panic!("expected AccountMismatch, got {other:?}"),
    }
}

// ── netting: self-cross, limits, cancels ─────────────────────────────────────

#[test]
fn self_cross_is_absorbed_internally_and_warned() {
    let intents = vec![
        intent("i-buy", "W01", Side::Buy, 20, None, 1),
        intent("i-sell", "W01", Side::Sell, 5, None, 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");

    assert_eq!(result.broker_qty_raw(), 15);
    assert_eq!(
        result.broker_delta.as_ref().map(|o| o.side),
        Some(Side::Buy)
    );
    assert_eq!(result.internal_netted_qty_raw(), 5);
    assert_eq!(result.internal_netted[0].fee.raw(), 0);
    assert_eq!(
        result.warnings,
        vec![NettingWarning::SelfCross {
            strategy_id: strategy_id("W01")
        }]
    );
}

#[test]
fn a_sell_delta_takes_the_highest_limit_and_reports_the_conflict() {
    let intents = vec![
        intent("i-s1", "S01", Side::Sell, 10, Some(price(10_000)), 1),
        intent("i-s2", "S02", Side::Sell, 10, Some(price(10_100)), 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");

    let delta = result.broker_delta.as_ref().expect("delta");
    assert_eq!(delta.qty, shares(20));
    assert_eq!(
        delta.limit,
        Some(price(10_100)),
        "never sell below a stated limit"
    );
    assert_eq!(
        result.warnings,
        vec![NettingWarning::LimitConflict {
            chosen: price(10_100),
            distinct: vec![price(10_000), price(10_100)],
        }]
    );
}

#[test]
fn a_buy_delta_takes_the_lowest_limit() {
    let intents = vec![
        intent("i-b1", "S01", Side::Buy, 10, Some(price(10_000)), 1),
        intent("i-b2", "S02", Side::Buy, 10, Some(price(9_900)), 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");
    let delta = result.broker_delta.as_ref().expect("delta");
    assert_eq!(
        delta.limit,
        Some(price(9_900)),
        "never pay above a stated limit"
    );
}

#[test]
fn a_fully_netted_intents_limit_does_not_bind_the_broker_order() {
    // W01's buy is entirely internal, so its 100.00 limit never constrains the
    // SELL 10 that actually reaches the broker.
    let result = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    let delta = result.broker_delta.as_ref().expect("delta");
    assert_eq!(delta.limit, Some(price(9_900)));
    assert!(result.warnings.is_empty());
}

#[test]
fn an_exactly_flat_batch_sends_no_broker_order() {
    let intents = vec![
        intent("i-buy", "S01", Side::Buy, 12, None, 1),
        intent("i-sell", "S02", Side::Sell, 12, None, 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");
    assert!(result.broker_delta.is_none());
    assert!(result.executed_allocation.is_empty());
    assert_eq!(result.internal_netted_qty_raw(), 12);
}

#[test]
fn duplicate_cancels_for_one_order_id_are_merged_keeping_the_first() {
    let cancels = vec![
        CancelIntent {
            intent_id: intent_id("c-2"),
            order_id: order_id("ord-A"),
            ordering: key(5),
        },
        CancelIntent {
            intent_id: intent_id("c-1"),
            order_id: order_id("ord-A"),
            ordering: key(2),
        },
        CancelIntent {
            intent_id: intent_id("c-3"),
            order_id: order_id("ord-B"),
            ordering: key(9),
        },
    ];
    let merged = dedup_cancels(&cancels).expect("dedup");
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].intent_id, intent_id("c-1"));
    assert_eq!(merged[0].order_id, order_id("ord-A"));
    assert_eq!(merged[1].order_id, order_id("ord-B"));
}

// ── attribution ──────────────────────────────────────────────────────────────

/// The 4/3/3 split of a delta of 10, used by the attribution goldens.
fn three_way_allocation() -> Vec<ExecutedAllocation> {
    let intents = vec![
        intent("i-buy", "B00", Side::Buy, 20, None, 1),
        intent("i-s1", "S01", Side::Sell, 10, None, 2),
        intent("i-s2", "S02", Side::Sell, 10, None, 3),
        intent("i-s3", "S03", Side::Sell, 10, None, 4),
    ];
    net_intents(&account(), &instrument(), &intents)
        .expect("netting")
        .executed_allocation
}

#[test]
fn a_fill_conserves_quantity_and_fee_to_the_minor_unit() {
    let allocation = three_way_allocation();
    // 10.01 of fee across 4/3/3 does not divide evenly: 400.4 / 300.3 / 300.3.
    let broker_fill = fill("f-1", Side::Sell, 10, 10_050, 1_001);
    let rows = allocate_fill(
        &broker_fill,
        &allocation,
        Some(price(10_000)),
        AllocationRule::ProRata,
    )
    .expect("allocate");

    let qty: i64 = rows.iter().map(|r| r.allocated_qty.raw()).sum();
    let fee: i64 = rows.iter().map(|r| r.allocated_fee.raw()).sum();
    assert_eq!(qty, 10, "Σ allocated_qty == fill.qty");
    assert_eq!(fee, 1_001, "Σ allocated_fee == fill.fee, to the minor unit");

    let fees: Vec<i64> = rows.iter().map(|r| r.allocated_fee.raw()).collect();
    assert_eq!(
        fees,
        vec![401, 300, 300],
        "the residual minor unit goes to the largest remainder, ties by ordering"
    );
    for row in &rows {
        assert_eq!(row.allocation_rule_version, "pro_rata.v1");
    }
}

#[test]
fn slippage_is_signed_so_positive_is_always_cost() {
    let allocation = three_way_allocation();
    // A sell below the reference is a cost: (100.00 − 99.50) × 4 = 2.00.
    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_950, 0),
        &allocation,
        Some(price(10_000)),
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert_eq!(rows[0].allocated_qty, shares(4));
    assert_eq!(rows[0].allocated_slippage, Some(money(200)));

    // Mirror on the buy side: (100.50 − 100.00) × 20 = 10.00.
    let buys = vec![intent("i-b1", "S01", Side::Buy, 20, None, 1)];
    let buy_allocation = net_intents(&account(), &instrument(), &buys)
        .expect("netting")
        .executed_allocation;
    let buy_rows = allocate_fill(
        &fill("f-2", Side::Buy, 20, 10_050, 0),
        &buy_allocation,
        Some(price(10_000)),
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert_eq!(buy_rows[0].allocated_slippage, Some(money(1_000)));
}

#[test]
fn a_missing_reference_price_leaves_slippage_unknown_not_zero() {
    let allocation = three_way_allocation();
    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_950, 0),
        &allocation,
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert!(rows.iter().all(|r| r.allocated_slippage.is_none()));
}

#[test]
fn partial_fills_accumulate_in_order_and_end_on_the_target() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation).expect("allocator");
    assert_eq!(allocator.target_total_raw(), 10);

    let first = allocator
        .allocate(
            &fill("f-1", Side::Sell, 4, 10_000, 0),
            None,
            AllocationRule::ProRata,
        )
        .expect("first fill");
    let split: Vec<i64> = first.iter().map(|r| r.allocated_qty.raw()).collect();
    assert_eq!(split, vec![2, 1, 1]);
    assert_eq!(allocator.remaining_total_raw(), 6);
    assert_eq!(allocator.remaining(&intent_id("i-s1")), Some(shares(2)));

    let second = allocator
        .allocate(
            &fill("f-2", Side::Sell, 6, 10_000, 0),
            None,
            AllocationRule::ProRata,
        )
        .expect("second fill");
    let split: Vec<i64> = second.iter().map(|r| r.allocated_qty.raw()).collect();
    assert_eq!(split, vec![2, 2, 2]);
    assert!(allocator.is_complete());

    // Per-intent totals land exactly on the executed allocation.
    for (intent, expected) in [("i-s1", 4), ("i-s2", 3), ("i-s3", 3)] {
        let total: i64 = first
            .iter()
            .chain(second.iter())
            .filter(|r| r.intent_id == intent_id(intent))
            .map(|r| r.allocated_qty.raw())
            .sum();
        assert_eq!(total, expected, "intent {intent}");
    }
}

/// `IMP-40-LIFECYCLE.md` Acceptance: "duplicate fill accounting 0".
#[test]
fn a_replayed_fill_id_returns_the_stored_rows_and_changes_nothing() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation).expect("allocator");
    let broker_fill = fill("f-1", Side::Sell, 4, 10_000, 100);

    let first = allocator
        .allocate(&broker_fill, None, AllocationRule::ProRata)
        .expect("first");
    let after_first = allocator.clone();

    let replay = allocator
        .allocate(&broker_fill, None, AllocationRule::ProRata)
        .expect("replay");
    assert_eq!(first, replay, "the stored result is returned verbatim");
    assert_eq!(allocator, after_first, "no state moved");
    assert_eq!(allocator.remaining_total_raw(), 6);
}

#[test]
fn a_fill_beyond_the_outstanding_allocation_is_refused() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation).expect("allocator");
    let err = allocator
        .allocate(
            &fill("f-1", Side::Sell, 11, 10_000, 0),
            None,
            AllocationRule::ProRata,
        )
        .expect_err("overfill");
    assert!(matches!(
        err,
        AttributionError::OverFill {
            fill_qty: 11,
            outstanding: 10,
            ..
        }
    ));
    assert_eq!(
        allocator.remaining_total_raw(),
        10,
        "refusal changed nothing"
    );
}

#[test]
fn a_fill_on_the_other_side_is_refused() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation).expect("allocator");
    let err = allocator
        .allocate(
            &fill("f-1", Side::Buy, 4, 10_000, 0),
            None,
            AllocationRule::ProRata,
        )
        .expect_err("side");
    assert!(matches!(err, AttributionError::SideMismatch { .. }));
}

/// `STRATEGY.md` §14: a virtual +20/−30 must never be recorded as a real fill.
/// The internally netted 20 shares have no executed allocation, so no
/// `VIRTUAL_FILL_ALLOCATION` can exist for them.
#[test]
fn internally_netted_quantity_produces_no_fill_allocation() {
    let result = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    assert_eq!(result.internal_netted_qty_raw(), 20);

    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_900, 500),
        &result.executed_allocation,
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].intent_id, intent_id("i-w07"));
    assert_eq!(
        rows.iter().map(|r| r.allocated_qty.raw()).sum::<i64>(),
        10,
        "only the 10 shares the broker actually executed are attributed"
    );
    assert_eq!(
        rows.iter().map(|r| r.allocated_fee.raw()).sum::<i64>(),
        500,
        "the whole broker fee lands on the executed share, none on the offset"
    );
    assert!(
        !rows.iter().any(|r| r.intent_id == intent_id("i-w01")),
        "the internally netted buy never receives a fill row"
    );
}

#[test]
fn an_empty_executed_allocation_is_refused() {
    let err = FillAllocator::new(&[]).expect_err("empty");
    assert_eq!(err, AttributionError::NoAllocation);
}

// ── lot ledger ───────────────────────────────────────────────────────────────

/// One buy to book against a lot.
struct Buy<'a> {
    lot: &'a str,
    strategy: &'a str,
    qty: i64,
    price_raw: i64,
    fee_raw: i64,
    fill: &'a str,
}

/// Runs `buy` through the attribution ledger and books the row on `ledger`.
fn apply_buy(ledger: &mut LotLedger, buy: Buy<'_>, owner: &PositionPin) -> Result<(), LotError> {
    let strategy = buy.strategy;
    let allocation = vec![ExecutedAllocation {
        intent_id: intent_id(&format!("i-{}", buy.fill)),
        strategy_id: strategy_id(strategy),
        scenario_id: format!("scn-{strategy}"),
        scenario_revision: 3,
        lot_id: Some(lot_id(buy.lot)),
        side: Side::Buy,
        qty: shares(buy.qty),
        ordering: key(1),
    }];
    let rows = allocate_fill(
        &fill(buy.fill, Side::Buy, buy.qty, buy.price_raw, buy.fee_raw),
        &allocation,
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    ledger.open_lot(&rows[0], price(buy.price_raw), owner)
}

#[test]
fn lot_vwap_is_the_ceiling_of_the_exact_cost_basis() {
    let owner = pin("W01", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 10,
            price_raw: 10_000,
            fee_raw: 0,
            fill: "f-1",
        },
        &owner,
    )
    .expect("open");
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 3,
            price_raw: 10_111,
            fee_raw: 0,
            fill: "f-2",
        },
        &owner,
    )
    .expect("add");

    let lot = ledger.lot(&lot_id("lot-1")).expect("lot");
    assert_eq!(lot.qty(), shares(13));
    // 10 × 100.00 + 3 × 101.11 = 1,303.33 exactly.
    assert_eq!(lot.cost_basis(), money(130_333));
    // ceil(130_333 / 13) = 10_026 (13 × 10_025 = 130_325 < 130_333).
    assert_eq!(lot.avg_cost(), price(10_026));
    assert_eq!(lot.opened_by_fill_ids().len(), 2);
    assert_eq!(ledger.net_position().expect("net"), shares(13));
}

#[test]
fn lot_fees_accrue_beside_the_cost_basis_rather_than_inside_it() {
    let owner = pin("W01", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 10,
            price_raw: 10_000,
            fee_raw: 250,
            fill: "f-1",
        },
        &owner,
    )
    .expect("open");
    let lot = ledger.lot(&lot_id("lot-1")).expect("lot");
    assert_eq!(lot.cost_basis(), money(100_000));
    assert_eq!(lot.avg_cost(), price(10_000));
    assert_eq!(lot.accrued_fee(), money(250));
}

#[test]
fn reducing_more_than_the_lot_holds_is_refused_and_changes_nothing() {
    let owner = pin("W01", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 10,
            price_raw: 10_000,
            fee_raw: 0,
            fill: "f-1",
        },
        &owner,
    )
    .expect("open");

    let err = ledger
        .reduce_lot(&lot_id("lot-1"), shares(11))
        .expect_err("over-reduce");
    assert!(matches!(
        err,
        LotError::ReduceExceedsLot {
            held: 10,
            requested: 11,
            ..
        }
    ));
    assert_eq!(ledger.net_position().expect("net"), shares(10));

    ledger
        .reduce_lot(&lot_id("lot-1"), shares(10))
        .expect("close");
    let lot = ledger.lot(&lot_id("lot-1")).expect("lot");
    assert!(lot.is_closed());
    assert_eq!(lot.cost_basis(), money(0));
    assert_eq!(ledger.net_position().expect("net"), shares(0));
}

/// `IMP-40-LIFECYCLE.md` §18: a difference is reported, never assigned.
#[test]
fn a_diverged_broker_net_is_reported_and_never_auto_assigned() {
    let owner = pin("W01", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 13,
            price_raw: 10_000,
            fee_raw: 0,
            fill: "f-1",
        },
        &owner,
    )
    .expect("open");

    assert_eq!(
        ledger.reconcile_net(shares(13)).expect("reconcile"),
        LotReconcile::Matched
    );
    let verdict = ledger.reconcile_net(shares(20)).expect("reconcile");
    assert_eq!(verdict, LotReconcile::Diverged { diff: shares(7) });

    // The seven broker-only shares belong to no lot and none was created.
    assert_eq!(ledger.lots().len(), 1);
    assert_eq!(ledger.net_position().expect("net"), shares(13));
}

/// `IMP-40-LIFECYCLE.md` 금지: "open position을 최신 package로 자동 migrate 금지".
#[test]
fn an_open_lot_is_never_migrated_to_a_newer_package() {
    let v1 = pin("W01", "1.0.0");
    let v2 = pin("W01", "2.0.0");
    let mut ledger = LotLedger::new(instrument());
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 10,
            price_raw: 10_000,
            fee_raw: 0,
            fill: "f-1",
        },
        &v1,
    )
    .expect("open");

    // Same lot, newer package: refused, and the lot keeps its pin and size.
    let err = apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 5,
            price_raw: 10_500,
            fee_raw: 0,
            fill: "f-2",
        },
        &v2,
    )
    .expect_err("no migration");
    assert!(matches!(err, LotError::OwnerPinImmutable { .. }));
    let lot = ledger.lot(&lot_id("lot-1")).expect("lot");
    assert_eq!(lot.qty(), shares(10));
    assert_eq!(lot.management_owner().package_version, "1.0.0");

    // The newer package opens its own lot; the old one is untouched.
    apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-2",
            strategy: "W01",
            qty: 5,
            price_raw: 10_500,
            fee_raw: 0,
            fill: "f-3",
        },
        &v2,
    )
    .expect("new lot");
    assert_eq!(ledger.lots().len(), 2);
    assert_eq!(
        ledger
            .lot(&lot_id("lot-1"))
            .expect("lot")
            .management_owner()
            .package_version,
        "1.0.0"
    );
    assert_eq!(
        ledger
            .lot(&lot_id("lot-2"))
            .expect("lot")
            .management_owner()
            .package_version,
        "2.0.0"
    );
    assert_eq!(ledger.net_position().expect("net"), shares(15));
}

#[test]
fn an_allocation_without_a_lot_id_cannot_be_booked() {
    let owner = pin("W01", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    let allocation = vec![ExecutedAllocation {
        intent_id: intent_id("i-1"),
        strategy_id: strategy_id("W01"),
        scenario_id: "scn-W01".to_string(),
        scenario_revision: 3,
        lot_id: None,
        side: Side::Buy,
        qty: shares(10),
        ordering: key(1),
    }];
    let rows = allocate_fill(
        &fill("f-1", Side::Buy, 10, 10_000, 0),
        &allocation,
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    let err = ledger
        .open_lot(&rows[0], price(10_000), &owner)
        .expect_err("no lot id");
    assert_eq!(err, LotError::MissingLotId);
    assert!(ledger.lots().is_empty());
}

#[test]
fn a_lot_must_name_the_fill_that_opened_it() {
    let err = PositionLot::new(
        lot_id("lot-1"),
        instrument(),
        shares(10),
        price(10_000),
        pin("W01", "1.0.0"),
        Vec::new(),
    )
    .expect_err("no fill");
    assert!(matches!(
        err,
        LotError::InvalidField {
            field: "lot.opened_by_fill_ids",
            ..
        }
    ));
}

#[test]
fn a_lot_cannot_be_opened_with_zero_shares() {
    let err = PositionLot::new(
        lot_id("lot-1"),
        instrument(),
        shares(0),
        price(10_000),
        pin("W01", "1.0.0"),
        vec![fill_id("f-1")],
    )
    .expect_err("zero qty");
    assert!(matches!(
        err,
        LotError::InvalidField {
            field: "lot.qty",
            ..
        }
    ));
}
