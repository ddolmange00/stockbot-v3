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

use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_execution::attribution::{
    AllocationRule, AttributionError, BrokerFill, FillAllocator, VirtualFillAllocation,
    allocate_fill,
};
use stock_execution::lot::{LotApplied, LotError, LotId, LotLedger, LotReconcile, PositionLot};
use stock_execution::netting::{
    AccountKey, CancelIntent, ExecutedAllocation, IntentId, NettingError, NettingWarning,
    StrategyId, StrategyIntent, dedup_cancels, net_intents,
};
use stock_position::{FillId, OrderId, Side};

const SCALE: u8 = 2;

#[test]
fn durable_strategy_intent_restores_through_validated_constructors() {
    let original = intent("durable-1", "W01", Side::Buy, 20, Some(price(100)), 1);
    let value = serde_json::to_value(&original).unwrap();
    let restored: StrategyIntent = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(original, restored);
    for (field, replacement) in [
        ("strategy_id", json!("foreign-owner")),
        ("intent_id", json!("")),
        ("lot_id", json!("")),
        ("account", json!({"account_id":"", "market":"KR"})),
        ("qty", json!({"raw":0, "scale":0})),
    ] {
        let mut bad = value.clone();
        bad[field] = replacement;
        assert!(
            serde_json::from_value::<StrategyIntent>(bad).is_err(),
            "{field}"
        );
    }
}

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

/// One intent on the batch's own account and instrument. `seq` is both the
/// ordering key and the tie-break.
fn intent(
    id: &str,
    strategy: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
    seq: u64,
) -> StrategyIntent {
    intent_in(id, strategy, side, qty, limit, seq, account(), instrument())
}

/// The same intent placed on a chosen account and instrument, for the scope
/// refusals.
#[allow(clippy::too_many_arguments)]
fn intent_in(
    id: &str,
    strategy: &str,
    side: Side,
    qty: i64,
    limit: Option<Price>,
    seq: u64,
    account: AccountKey,
    instrument: InstrumentId,
) -> StrategyIntent {
    StrategyIntent::new(
        intent_id(id),
        strategy_id(strategy),
        pin(strategy, "1.0.0"),
        Some(lot_id(&format!("lot-{strategy}"))),
        account,
        instrument,
        side,
        shares(qty),
        limit,
        key(seq),
    )
    .expect("intent")
}

/// One intent, netted alone, so its executed allocation is the whole delta and
/// carries exactly `owner`, `lot` and `qty`.
///
/// This is the only way a test can hold an [`ExecutedAllocation`]: the row has
/// no literal form outside the crate and `net_intents` is its sole producer
/// (`GPT-AUTO-CHECK-8c-0005` P0-1). Which is the point — a pin a test could
/// type in is a pin a caller could type in.
#[allow(clippy::too_many_arguments)]
fn allocation_of(
    id: &str,
    strategy: &str,
    owner: &PositionPin,
    lot: Option<LotId>,
    side: Side,
    qty: i64,
    seq: u64,
) -> Vec<ExecutedAllocation> {
    let intents = vec![
        StrategyIntent::new(
            intent_id(id),
            strategy_id(strategy),
            owner.clone(),
            lot,
            account(),
            instrument(),
            side,
            shares(qty),
            None,
            key(seq),
        )
        .expect("intent"),
    ];
    net_intents(&account(), &instrument(), &intents)
        .expect("netting")
        .executed_allocation()
        .to_vec()
}

/// `W01 ADD +20`, `W07 EXIT −30` — `IMP-40-LIFECYCLE.md` §15.
fn strategy_example() -> Vec<StrategyIntent> {
    vec![
        intent("i-w01", "W01", Side::Buy, 20, Some(price(10_000)), 1),
        intent("i-w07", "W07", Side::Sell, 30, Some(price(9_900)), 2),
    ]
}

/// The provenance one strategy's intents carry: package `pkg-<strategy>` at
/// `version`, scenario `scn-<strategy>` revision 3, decision `dec-<strategy>`,
/// managed by `<strategy>` itself.
fn pin(strategy: &str, version: &str) -> PositionPin {
    pin_at(strategy, version, 3, "b")
}

/// The same pin with the two axes a hostile caller would want to move: the
/// scenario `revision` and the package hash `fill` character.
fn pin_at(strategy: &str, version: &str, revision: u32, fill: &str) -> PositionPin {
    PositionPin::new(
        format!("pkg-{strategy}"),
        fill.repeat(64),
        version.to_string(),
        format!("scn-{strategy}"),
        revision,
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
    let delta = result.broker_delta().expect("broker delta");
    assert_eq!(delta.side(), Side::Sell);
    assert_eq!(delta.qty(), shares(10));
    assert_eq!(delta.account(), &account());
    assert_eq!(delta.instrument_id(), &instrument());

    // Layer 1: the original intents survive netting at full size.
    assert_eq!(result.intent_attribution().len(), 2);
    assert_eq!(
        result.intent_attribution()[0].intent_id(),
        &intent_id("i-w01")
    );
    assert_eq!(result.intent_attribution()[0].qty(), shares(20));
    assert_eq!(result.intent_attribution()[0].side(), Side::Buy);
    assert_eq!(
        result.intent_attribution()[1].intent_id(),
        &intent_id("i-w07")
    );
    assert_eq!(result.intent_attribution()[1].qty(), shares(30));
    assert_eq!(result.intent_attribution()[1].side(), Side::Sell);

    // Layer 2: only W07 carries the broker delta, and only 10 of its 30.
    assert_eq!(result.executed_allocation().len(), 1);
    assert_eq!(
        result.executed_allocation()[0].intent_id(),
        &intent_id("i-w07")
    );
    assert_eq!(result.executed_allocation()[0].qty(), shares(10));
    assert_eq!(result.executed_qty_raw(), result.broker_qty_raw());

    // The offset is internal and free.
    assert_eq!(result.internal_netted().len(), 1);
    let netted = &result.internal_netted()[0];
    assert_eq!(netted.buy_intent_id(), &intent_id("i-w01"));
    assert_eq!(netted.sell_intent_id(), &intent_id("i-w07"));
    assert_eq!(netted.qty(), shares(20));
    assert_eq!(netted.fee().raw(), 0);
    assert_eq!(result.internal_netted_qty_raw(), 20);

    assert!(result.warnings().is_empty());
}

#[test]
fn intent_attribution_and_executed_allocation_are_different_books() {
    let result = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    let intended: i64 = result
        .intent_attribution()
        .iter()
        .map(|a| a.qty().raw())
        .sum();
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
        .executed_allocation()
        .iter()
        .map(|a| (a.intent_id().to_string(), a.qty().raw()))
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
        .executed_allocation()
        .iter()
        .map(|a| a.qty().raw())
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

// ── P0 (GPT-AUTO-CHECK-8c-0006): one lot, one manager ────────────────────────
//
// The audit built two SELL 5 intents on one `lot-1`, netted them into a broker
// SELL 10 and let one broker fill of 10 split back into two allocations of 5.
// Lot identity is the broker `fill_id` plus its facts (`crate::fill`,
// IN-0053), so the two rows were *identical*: `LotLedger::reduce_lot` applied
// the first and reported the second as a replay. The broker moved 10 shares
// and the lot moved 5, with nothing raised.
//
// `STRATEGY.md`:150 gives a lot one manager and says two PMs cannot mutate it
// at once; the Position Coordinator that guarantees this sits before the
// netter. These goldens make that promise fail-closed at the netter and at the
// allocator, so the audit's step 4 cannot be constructed at all.

/// One intent on a chosen lot, so a golden can put two intents on one lot —
/// which the strategy-keyed [`intent`] helper cannot express.
fn intent_on_lot(
    id: &str,
    strategy: &str,
    lot: &str,
    side: Side,
    qty: i64,
    seq: u64,
) -> StrategyIntent {
    StrategyIntent::new(
        intent_id(id),
        strategy_id(strategy),
        pin(strategy, "1.0.0"),
        Some(lot_id(lot)),
        account(),
        instrument(),
        side,
        shares(qty),
        None,
        key(seq),
    )
    .expect("intent")
}

/// The audit's repro, at the step before a broker order exists. An equal split
/// is the worst case precisely because the two allocations come out identical.
#[test]
fn p0_8c0006_an_equal_split_of_one_lot_is_refused_before_the_broker_order() {
    let intents = vec![
        intent_on_lot("i-a", "S01", "lot-1", Side::Sell, 5, 1),
        intent_on_lot("i-b", "S01", "lot-1", Side::Sell, 5, 2),
    ];
    let err = net_intents(&account(), &instrument(), &intents).expect_err("one lot, two managers");
    assert_eq!(
        err,
        NettingError::DuplicateLot {
            lot_id: lot_id("lot-1"),
            intents: vec![intent_id("i-a"), intent_id("i-b")],
        }
    );
}

/// An unequal split is refused by the same rule. It would not have produced
/// two identical rows, but it divides one lot between two contributors just
/// the same, and the lot book has one owner per lot either way.
#[test]
fn p0_8c0006_an_unequal_split_of_one_lot_is_refused_the_same_way() {
    let intents = vec![
        intent_on_lot("i-a", "S01", "lot-1", Side::Sell, 3, 1),
        intent_on_lot("i-b", "S01", "lot-1", Side::Sell, 7, 2),
    ];
    let err = net_intents(&account(), &instrument(), &intents).expect_err("one lot, two managers");
    assert_eq!(
        err,
        NettingError::DuplicateLot {
            lot_id: lot_id("lot-1"),
            intents: vec![intent_id("i-a"), intent_id("i-b")],
        }
    );
}

/// The refusal is about the lot, not about the strategy: two lots managed by
/// one strategy net exactly as before, each with its own allocation row.
#[test]
fn p0_8c0006_two_lots_of_one_strategy_still_net() {
    let intents = vec![
        intent_on_lot("i-a", "S01", "lot-1", Side::Sell, 5, 1),
        intent_on_lot("i-b", "S01", "lot-2", Side::Sell, 5, 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");
    assert_eq!(result.broker_qty_raw(), 10);
    let lots: Vec<Option<&str>> = result
        .executed_allocation()
        .iter()
        .map(|row| row.lot_id().map(LotId::as_str))
        .collect();
    assert_eq!(lots, vec![Some("lot-1"), Some("lot-2")]);
}

/// Opposite sides on one lot are the self-cross of §15, not this defect: only
/// the delta side is allocated, so one broker fill still reaches one row.
#[test]
fn p0_8c0006_one_lot_on_opposite_sides_is_a_self_cross_not_a_split() {
    let intents = vec![
        intent_on_lot("i-buy", "S01", "lot-1", Side::Buy, 20, 1),
        intent_on_lot("i-sell", "S01", "lot-1", Side::Sell, 5, 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");
    assert_eq!(result.broker_qty_raw(), 15);
    assert_eq!(result.internal_netted_qty_raw(), 5);
    assert_eq!(
        result.executed_allocation().len(),
        1,
        "only the delta side carries the broker order"
    );
}

/// An intent with no lot names no lot, so two of them are not two managers of
/// one lot. `None` is not an id that can collide.
#[test]
fn p0_8c0006_two_intents_without_a_lot_are_not_a_duplicate() {
    let intents = vec![
        StrategyIntent::new(
            intent_id("i-a"),
            strategy_id("S01"),
            pin("S01", "1.0.0"),
            None,
            account(),
            instrument(),
            Side::Sell,
            shares(5),
            None,
            key(1),
        )
        .expect("intent"),
        StrategyIntent::new(
            intent_id("i-b"),
            strategy_id("S02"),
            pin("S02", "1.0.0"),
            None,
            account(),
            instrument(),
            Side::Sell,
            shares(5),
            None,
            key(2),
        )
        .expect("intent"),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");
    assert_eq!(result.broker_qty_raw(), 10);
    assert_eq!(result.executed_allocation().len(), 2);
}

/// The same rule at the allocator. `net_intents` is the only producer of an
/// [`ExecutedAllocation`], but two separately netted rows can still be handed
/// to one allocator, and that path must fail closed too — it is the one that
/// actually reaches [`LotLedger`].
#[test]
fn p0_8c0006_the_allocator_alone_refuses_two_rows_on_one_lot() {
    let owner = pin("S01", "1.0.0");
    let mut rows = allocation_of(
        "i-a",
        "S01",
        &owner,
        Some(lot_id("lot-1")),
        Side::Sell,
        5,
        1,
    );
    rows.extend(allocation_of(
        "i-b",
        "S01",
        &owner,
        Some(lot_id("lot-1")),
        Side::Sell,
        5,
        2,
    ));

    let err = FillAllocator::new(&rows, order_id("ord-1")).expect_err("one lot, two rows");
    assert_eq!(
        err,
        AttributionError::DuplicateLot {
            lot_id: lot_id("lot-1"),
            intents: vec![intent_id("i-a"), intent_id("i-b")],
        }
    );
}

/// The allocator still accepts the same two rows on two lots, so the guard is
/// the lot collision and nothing wider.
#[test]
fn p0_8c0006_the_allocator_accepts_two_rows_on_two_lots() {
    let owner = pin("S01", "1.0.0");
    let mut rows = allocation_of(
        "i-a",
        "S01",
        &owner,
        Some(lot_id("lot-1")),
        Side::Sell,
        5,
        1,
    );
    rows.extend(allocation_of(
        "i-b",
        "S01",
        &owner,
        Some(lot_id("lot-2")),
        Side::Sell,
        5,
        2,
    ));

    let allocator = FillAllocator::new(&rows, order_id("ord-1")).expect("two lots, two rows");
    assert_eq!(allocator.target_total_raw(), 10);
}

/// A quantity that is not strictly positive whole shares cannot reach a batch
/// at all: it is refused where the intent is built.
#[test]
fn non_positive_quantity_is_refused() {
    let err = StrategyIntent::new(
        intent_id("i-a"),
        strategy_id("S01"),
        pin("S01", "1.0.0"),
        Some(lot_id("lot-S01")),
        account(),
        instrument(),
        Side::Buy,
        shares(0),
        None,
        key(1),
    )
    .expect_err("qty");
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
    let intents = vec![
        intent("i-w01", "W01", Side::Buy, 20, Some(price(10_000)), 1),
        intent_in(
            "i-w07",
            "W07",
            Side::Sell,
            30,
            Some(price(9_900)),
            2,
            account(),
            InstrumentId::new("KR:000660").expect("instrument"),
        ),
    ];
    let err = net_intents(&account(), &instrument(), &intents).expect_err("instrument");
    assert!(matches!(err, NettingError::InstrumentMismatch { .. }));
}

/// `IMP-40-LIFECYCLE.md` Acceptance: "KR/US account cross-reference 0". Same
/// account id, other market — still a different account.
#[test]
fn an_intent_from_the_other_market_is_refused() {
    let intents = vec![
        intent("i-w01", "W01", Side::Buy, 20, Some(price(10_000)), 1),
        intent_in(
            "i-w07",
            "W07",
            Side::Sell,
            30,
            Some(price(9_900)),
            2,
            us_account(),
            instrument(),
        ),
    ];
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
        result.broker_delta().as_ref().map(|o| o.side()),
        Some(Side::Buy)
    );
    assert_eq!(result.internal_netted_qty_raw(), 5);
    assert_eq!(result.internal_netted()[0].fee().raw(), 0);
    assert_eq!(
        result.warnings(),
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

    let delta = result.broker_delta().expect("delta");
    assert_eq!(delta.qty(), shares(20));
    assert_eq!(
        delta.limit(),
        Some(price(10_100)),
        "never sell below a stated limit"
    );
    assert_eq!(
        result.warnings(),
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
    let delta = result.broker_delta().expect("delta");
    assert_eq!(
        delta.limit(),
        Some(price(9_900)),
        "never pay above a stated limit"
    );
}

#[test]
fn a_fully_netted_intents_limit_does_not_bind_the_broker_order() {
    // W01's buy is entirely internal, so its 100.00 limit never constrains the
    // SELL 10 that actually reaches the broker.
    let result = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    let delta = result.broker_delta().expect("delta");
    assert_eq!(delta.limit(), Some(price(9_900)));
    assert!(result.warnings().is_empty());
}

#[test]
fn an_exactly_flat_batch_sends_no_broker_order() {
    let intents = vec![
        intent("i-buy", "S01", Side::Buy, 12, None, 1),
        intent("i-sell", "S02", Side::Sell, 12, None, 2),
    ];
    let result = net_intents(&account(), &instrument(), &intents).expect("netting");
    assert!(result.broker_delta().is_none());
    assert!(result.executed_allocation().is_empty());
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
        .executed_allocation()
        .to_vec()
}

#[test]
fn a_fill_conserves_quantity_and_fee_to_the_minor_unit() {
    let allocation = three_way_allocation();
    // 10.01 of fee across 4/3/3 does not divide evenly: 400.4 / 300.3 / 300.3.
    let broker_fill = fill("f-1", Side::Sell, 10, 10_050, 1_001);
    let rows = allocate_fill(
        &broker_fill,
        &allocation,
        order_id("ord-1"),
        Some(price(10_000)),
        AllocationRule::ProRata,
    )
    .expect("allocate");

    let qty: i64 = rows.iter().map(|r| r.allocated_qty().raw()).sum();
    let fee: i64 = rows.iter().map(|r| r.allocated_fee().raw()).sum();
    assert_eq!(qty, 10, "Σ allocated_qty == fill.qty");
    assert_eq!(fee, 1_001, "Σ allocated_fee == fill.fee, to the minor unit");

    let fees: Vec<i64> = rows.iter().map(|r| r.allocated_fee().raw()).collect();
    assert_eq!(
        fees,
        vec![401, 300, 300],
        "the residual minor unit goes to the largest remainder, ties by ordering"
    );
    for row in &rows {
        assert_eq!(row.allocation_rule_version(), "pro_rata.v1");
    }
}

#[test]
fn slippage_is_signed_so_positive_is_always_cost() {
    let allocation = three_way_allocation();
    // A sell below the reference is a cost: (100.00 − 99.50) × 4 = 2.00.
    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_950, 0),
        &allocation,
        order_id("ord-1"),
        Some(price(10_000)),
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert_eq!(rows[0].allocated_qty(), shares(4));
    assert_eq!(rows[0].allocated_slippage(), Some(money(200)));

    // Mirror on the buy side: (100.50 − 100.00) × 20 = 10.00.
    let buys = vec![intent("i-b1", "S01", Side::Buy, 20, None, 1)];
    let buy_allocation = net_intents(&account(), &instrument(), &buys)
        .expect("netting")
        .executed_allocation()
        .to_vec();
    let buy_rows = allocate_fill(
        &fill("f-2", Side::Buy, 20, 10_050, 0),
        &buy_allocation,
        order_id("ord-1"),
        Some(price(10_000)),
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert_eq!(buy_rows[0].allocated_slippage(), Some(money(1_000)));
}

#[test]
fn a_missing_reference_price_leaves_slippage_unknown_not_zero() {
    let allocation = three_way_allocation();
    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_950, 0),
        &allocation,
        order_id("ord-1"),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert!(rows.iter().all(|r| r.allocated_slippage().is_none()));
}

#[test]
fn partial_fills_accumulate_in_order_and_end_on_the_target() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
    assert_eq!(allocator.target_total_raw(), 10);

    let first = allocator
        .allocate(
            &fill("f-1", Side::Sell, 4, 10_000, 0),
            None,
            AllocationRule::ProRata,
        )
        .expect("first fill");
    let split: Vec<i64> = first.iter().map(|r| r.allocated_qty().raw()).collect();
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
    let split: Vec<i64> = second.iter().map(|r| r.allocated_qty().raw()).collect();
    assert_eq!(split, vec![2, 2, 2]);
    assert!(allocator.is_complete());

    // Per-intent totals land exactly on the executed allocation.
    for (intent, expected) in [("i-s1", 4), ("i-s2", 3), ("i-s3", 3)] {
        let total: i64 = first
            .iter()
            .chain(second.iter())
            .filter(|r| *r.intent_id() == intent_id(intent))
            .map(|r| r.allocated_qty().raw())
            .sum();
        assert_eq!(total, expected, "intent {intent}");
    }
}

/// `IMP-40-LIFECYCLE.md` Acceptance: "duplicate fill accounting 0".
#[test]
fn a_replayed_fill_id_returns_the_stored_rows_and_changes_nothing() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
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
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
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
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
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
        result.executed_allocation(),
        order_id("ord-1"),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");

    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].intent_id(), &intent_id("i-w07"));
    assert_eq!(
        rows.iter().map(|r| r.allocated_qty().raw()).sum::<i64>(),
        10,
        "only the 10 shares the broker actually executed are attributed"
    );
    assert_eq!(
        rows.iter().map(|r| r.allocated_fee().raw()).sum::<i64>(),
        500,
        "the whole broker fee lands on the executed share, none on the offset"
    );
    assert!(
        !rows.iter().any(|r| *r.intent_id() == intent_id("i-w01")),
        "the internally netted buy never receives a fill row"
    );
}

// ── broker order identity (GPT-AUTO-CHECK-0008 P0-1, IN-0024) ──────────────

/// A `BrokerFill` of `order`, otherwise identical to the file's fixture fill.
fn fill_of(
    order: &str,
    id: &str,
    side: Side,
    qty: i64,
    price_raw: i64,
    fee_raw: i64,
) -> BrokerFill {
    BrokerFill {
        fill_id: fill_id(id),
        order_id: order_id(order),
        side,
        qty: shares(qty),
        price: price(price_raw),
        fee: money(fee_raw),
    }
}

/// The allocator is the attribution book of **one** broker order. A fill of
/// another order that happens to fit — same side, same instrument, a quantity
/// inside the outstanding allocation — is refused before anything moves.
///
/// `STRATEGY.md` §14 attributes a fill by broker order id and IN-0024 keeps
/// intent, broker order and fill identities separate; without the binding this
/// fill produces ordinary `VIRTUAL_FILL_ALLOCATION` rows and the lot book,
/// which never sees a broker order id, cannot catch it.
#[test]
fn p0_0008_a_fill_of_another_order_is_refused_with_the_allocator_unchanged() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
    let before = allocator.clone();

    let err = allocator
        .allocate(
            &fill_of("ord-2", "f-1", Side::Sell, 4, 10_000, 100),
            None,
            AllocationRule::ProRata,
        )
        .expect_err("a fill of another broker order");

    assert_eq!(
        err,
        AttributionError::OrderMismatch {
            expected: order_id("ord-1"),
            got: order_id("ord-2"),
        }
    );
    assert_eq!(allocator, before, "the refusal moved nothing");
    assert_eq!(allocator.remaining_total_raw(), 10);
    assert!(allocator.applied(&fill_id("f-1")).is_none());

    // The same fill under its own order is attributed normally, so the gate
    // refuses the identity and nothing else.
    let rows = allocator
        .allocate(
            &fill_of("ord-1", "f-1", Side::Sell, 4, 10_000, 100),
            None,
            AllocationRule::ProRata,
        )
        .expect("the allocator's own order");
    assert_eq!(rows.iter().map(|r| r.allocated_qty().raw()).sum::<i64>(), 4);
    assert_eq!(allocator.remaining_total_raw(), 6);
}

/// Identity is checked **first**: a cross-order fill is refused as a cross-order
/// fill, not as a malformed one, so the reason a reader gets is the real one
/// and no body validation runs against another order's numbers.
#[test]
fn p0_0008_the_order_gate_runs_before_the_body_is_validated() {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");

    // Zero quantity *and* a mismatched fee scale — both would be refused on
    // their own — carried by a fill of another order.
    let mut malformed = fill_of("ord-2", "f-1", Side::Sell, 4, 10_000, 0);
    malformed.qty = Qty::new(0, 0).expect("qty");
    malformed.fee = Money::new(0, 4).expect("fee");

    let err = allocator
        .allocate(&malformed, None, AllocationRule::ProRata)
        .expect_err("identity first");
    assert!(matches!(err, AttributionError::OrderMismatch { .. }));
}

/// Restart: the allocator is rebuilt from the persisted executed allocation
/// and the same broker order, and the replayed tape lands on the same numbers
/// — including the same refusal of the same cross-order fill. The binding is
/// not an in-memory nicety that a restart loses.
#[test]
fn p0_0008_the_order_binding_survives_a_rebuild_from_the_stored_allocation() {
    let allocation = three_way_allocation();
    let mut live = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
    let first = live
        .allocate(
            &fill_of("ord-1", "f-1", Side::Sell, 4, 10_000, 100),
            None,
            AllocationRule::ProRata,
        )
        .expect("first fill");

    // The restart: same stored rows, same broker order, same tape.
    let mut rebuilt = FillAllocator::new(&allocation, order_id("ord-1")).expect("rebuilt");
    let replayed = rebuilt
        .allocate(
            &fill_of("ord-1", "f-1", Side::Sell, 4, 10_000, 100),
            None,
            AllocationRule::ProRata,
        )
        .expect("replayed fill");
    assert_eq!(first, replayed);
    assert_eq!(rebuilt, live, "the rebuilt book equals the continuous one");
    assert_eq!(rebuilt.expected_order(), &order_id("ord-1"));

    let err = rebuilt
        .allocate(
            &fill_of("ord-2", "f-2", Side::Sell, 4, 10_000, 100),
            None,
            AllocationRule::ProRata,
        )
        .expect_err("still bound after the rebuild");
    assert_eq!(
        err,
        AttributionError::OrderMismatch {
            expected: order_id("ord-1"),
            got: order_id("ord-2"),
        }
    );
    assert_eq!(rebuilt.remaining_total_raw(), 6);
}

#[test]
fn an_empty_executed_allocation_is_refused() {
    let err = FillAllocator::new(&[], order_id("ord-1")).expect_err("empty");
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

/// One sell allocation row against `lot`, produced the only way an allocation
/// row can be: netting one intent, then attributing one broker fill to it.
fn sell_allocation(
    fill_name: &str,
    strategy: &str,
    lot: &str,
    qty: i64,
    price_raw: i64,
) -> VirtualFillAllocation {
    sell_allocation_pinned(
        fill_name,
        strategy,
        &pin(strategy, "1.0.0"),
        lot,
        qty,
        price_raw,
    )
}

/// The same row under a chosen pin, for the ownership refusals: the pin an
/// allocation carries is the only thing the lot book is given, so a hostile
/// case has to be built by netting a real intent under that pin.
fn sell_allocation_pinned(
    fill_name: &str,
    strategy: &str,
    owner: &PositionPin,
    lot: &str,
    qty: i64,
    price_raw: i64,
) -> VirtualFillAllocation {
    let allocation = allocation_of(
        &format!("i-{fill_name}"),
        strategy,
        owner,
        Some(lot_id(lot)),
        Side::Sell,
        qty,
        9,
    );
    let order = format!("ord-i-{fill_name}");
    allocate_fill(
        &fill_of(&order, fill_name, Side::Sell, qty, price_raw, 0),
        &allocation,
        order_id(&order),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate")
    .remove(0)
}

/// Runs `buy` through the attribution ledger under `owner`'s provenance and
/// books the resulting row on `ledger`.
///
/// `owner` is the pin the *executed allocation* carries, not a second value
/// handed to the lot book: `open_lot` has no pin argument, so the only way to
/// book a lot under a given pin is to have the fill carry it.
fn apply_buy(
    ledger: &mut LotLedger,
    buy: Buy<'_>,
    owner: &PositionPin,
) -> Result<LotApplied, LotError> {
    let allocation = allocation_of(
        &format!("i-{}", buy.fill),
        buy.strategy,
        owner,
        Some(lot_id(buy.lot)),
        Side::Buy,
        buy.qty,
        1,
    );
    // Each fixture intent is a separate order; replaying it retains that id.
    let order = format!("ord-i-{}", buy.fill);
    let rows = allocate_fill(
        &fill_of(
            &order,
            buy.fill,
            Side::Buy,
            buy.qty,
            buy.price_raw,
            buy.fee_raw,
        ),
        &allocation,
        order_id(&order),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    ledger.open_lot(&rows[0], price(buy.price_raw))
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

    // A reduce is an allocation row like any other: it carries the fill whose
    // identity the lot dedups on.
    let err = ledger
        .reduce_lot(
            &sell_allocation("s-1", "W01", "lot-1", 11, 10_000),
            price(10_000),
        )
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
        .reduce_lot(
            &sell_allocation("s-2", "W01", "lot-1", 10, 10_000),
            price(10_000),
        )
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
    assert_eq!(lot.management_owner().package_version(), "1.0.0");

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
            .package_version(),
        "1.0.0"
    );
    assert_eq!(
        ledger
            .lot(&lot_id("lot-2"))
            .expect("lot")
            .management_owner()
            .package_version(),
        "2.0.0"
    );
    assert_eq!(ledger.net_position().expect("net"), shares(15));
}

#[test]
fn an_allocation_without_a_lot_id_cannot_be_booked() {
    let owner = pin("W01", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    let allocation = allocation_of("i-1", "W01", &owner, None, Side::Buy, 10, 1);
    let rows = allocate_fill(
        &fill("f-1", Side::Buy, 10, 10_000, 0),
        &allocation,
        order_id("ord-1"),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    let err = ledger
        .open_lot(&rows[0], price(10_000))
        .expect_err("no lot id");
    assert_eq!(err, LotError::MissingLotId);
    assert!(ledger.lots().is_empty());
}

/// A lot names the fill that opened it because it is *built from* that fill —
/// the fill id is read off the allocation, so a lot with no opening fill has no
/// way to exist.
#[test]
fn a_lot_must_name_the_fill_that_opened_it() {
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
        &pin("W01", "1.0.0"),
    )
    .expect("open");
    let lot: &PositionLot = ledger.lot(&lot_id("lot-1")).expect("lot");
    assert_eq!(lot.opened_by_fill_ids(), &[fill_id("f-1")]);
}

/// A lot cannot be opened with zero shares, and since
/// `GPT-AUTO-CHECK-8c-0005` P0-1 the reason is structural rather than a guard:
/// no producer emits a zero-quantity row, and `VirtualFillAllocation` has no
/// literal form outside the crate, so there is no fourth way in.
#[test]
fn a_lot_cannot_be_opened_with_zero_shares() {
    // 1. the intent refuses the quantity,
    let err = StrategyIntent::new(
        intent_id("i-1"),
        strategy_id("W01"),
        pin("W01", "1.0.0"),
        Some(lot_id("lot-1")),
        account(),
        instrument(),
        Side::Buy,
        shares(0),
        None,
        key(1),
    )
    .expect_err("zero qty");
    assert!(matches!(err, NettingError::InvalidQty { .. }));

    // 2. an intent that carries none of the delta gets no executed allocation
    //    row, so a zero row never exists to be booked,
    let netted = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    assert!(
        netted
            .executed_allocation()
            .iter()
            .all(|row| row.qty().raw() > 0)
    );

    // 3. and neither does a zero attribution share.
    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_900, 0),
        netted.executed_allocation(),
        order_id("ord-1"),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert!(rows.iter().all(|row| row.allocated_qty().raw() > 0));
}

// ── P0 (GPT-AUTO-CHECK-0005): the attribution ledger uses the same rule ──────
//
// `GPT-AUTO-CHECK-0005` §P0 required one definition of fill identity across
// both dedup ledgers, so the fix cannot be half-applied: what `OrderRecord`
// calls a conflict `FillAllocator` must call a conflict too. The order-side
// half of this rule is pinned in `golden_order_fsm.rs::p0_0005_*`; these are
// the same four facts asked of this ledger.

/// A hundred-share buy carried by one intent — the size the
/// `GPT-AUTO-CHECK-0005` reproduction needs.
fn hundred_share_allocation() -> Vec<ExecutedAllocation> {
    net_intents(
        &account(),
        &instrument(),
        &[intent("i-b1", "B01", Side::Buy, 100, None, 1)],
    )
    .expect("netting")
    .executed_allocation()
    .to_vec()
}

/// Applies `F-1` as 40 @ 100.00 with a 0.15 fee and hands back the allocator
/// holding it.
fn allocator_with_forty() -> FillAllocator {
    let mut allocator =
        FillAllocator::new(&hundred_share_allocation(), order_id("ord-1")).expect("allocator");
    allocator
        .allocate(
            &fill("F-1", Side::Buy, 40, 10_000, 15),
            None,
            AllocationRule::ProRata,
        )
        .expect("first fill");
    allocator
}

/// Asserts that re-sending `F-1` with `incoming` is refused as a conflict on
/// exactly `differs`, and that the allocator did not move.
fn assert_conflict(incoming: BrokerFill, differs: &[&str]) {
    let mut allocator = allocator_with_forty();
    let before = allocator.clone();
    let stored = allocator
        .applied(&fill_id("F-1"))
        .expect("the first fill is applied")
        .to_vec();

    let err = allocator
        .allocate(&incoming, None, AllocationRule::ProRata)
        .expect_err("a contradictory fill is not an idempotent success");

    match err {
        AttributionError::FillConflict {
            fill_id: id,
            differs: got,
        } => {
            assert_eq!(id, fill_id("F-1"));
            assert_eq!(got, differs);
        }
        other => panic!("expected a fill conflict, got {other}"),
    }

    assert_eq!(allocator, before, "a refusal changed nothing");
    assert_eq!(allocator.remaining_total_raw(), 60);
    assert_eq!(
        allocator.applied(&fill_id("F-1")).expect("still applied"),
        stored.as_slice(),
        "the stored rows were neither returned nor rewritten"
    );
}

#[test]
fn p0_0005_same_fill_id_with_a_changed_qty_is_a_conflict() {
    assert_conflict(fill("F-1", Side::Buy, 60, 10_000, 15), &["qty"]);
}

#[test]
fn p0_0005_same_fill_id_with_a_changed_price_is_a_conflict() {
    assert_conflict(fill("F-1", Side::Buy, 40, 11_000, 15), &["price"]);
}

#[test]
fn p0_0005_same_fill_id_with_a_changed_fee_is_a_conflict() {
    assert_conflict(fill("F-1", Side::Buy, 40, 10_000, 99), &["fee"]);
}

/// A side flip is a conflict, not `SideMismatch`: the allocator's own
/// side check would also refuse it, but the reason the caller is given has to
/// be the one that says "this id already said something else", so the two
/// ledgers report the same event the same way.
#[test]
fn p0_0005_same_fill_id_with_a_changed_side_is_a_conflict() {
    assert_conflict(fill("F-1", Side::Sell, 40, 10_000, 15), &["side"]);
}

/// The `GPT-AUTO-CHECK-0005` §P0 reproduction, literally: `F-1` at 40 @ 100.00
/// fee 0.15, then the same `F-1` at 60 @ 110.00 fee 0.99. The audited
/// allocator returned the stored rows for it; it now refuses, and the fill's
/// 40 shares stay attributed exactly once.
#[test]
fn p0_0005_gpt_repro_forty_at_100_then_sixty_at_110() {
    assert_conflict(
        fill("F-1", Side::Buy, 60, 11_000, 99),
        &["qty", "price", "fee"],
    );
}

/// The exact replay is still the quiet idempotent path (`IMP-CODE-RULES` §7),
/// and it still returns the stored rows verbatim — the conflict rule narrows
/// what counts as a duplicate, it does not remove duplicates.
#[test]
fn p0_0005_an_identical_replay_is_still_returned_verbatim() {
    let mut allocator = allocator_with_forty();
    let before = allocator.clone();

    let replay = allocator
        .allocate(
            &fill("F-1", Side::Buy, 40, 10_000, 15),
            None,
            AllocationRule::ProRata,
        )
        .expect("identical replay");

    assert_eq!(
        replay,
        allocator
            .applied(&fill_id("F-1"))
            .expect("applied")
            .to_vec()
    );
    assert_eq!(allocator, before, "no state moved");
}

/// A malformed body is refused even under an already-applied id: validation
/// now runs before the duplicate lookup, because a message that cannot be
/// compared cannot be declared identical.
#[test]
fn p0_0005_a_malformed_replay_is_refused_rather_than_answered_from_the_store() {
    let mut allocator = allocator_with_forty();
    let before = allocator.clone();

    let err = allocator
        .allocate(
            &fill("F-1", Side::Buy, 0, 10_000, 15),
            None,
            AllocationRule::ProRata,
        )
        .expect_err("zero quantity");

    assert!(
        matches!(
            err,
            AttributionError::InvalidField {
                field: "fill.qty",
                ..
            }
        ),
        "got {err}"
    );
    assert_eq!(allocator, before, "a refusal changed nothing");
}

// ── P0 (GPT-AUTO-CHECK-8c-0004): provenance is carried, never supplied ───────
//
// `GPT-AUTO-CHECK-8c-0004` P0-2: a filled lot used to be pinned by an
// externally supplied `PositionPin` that was only compared on the strategy
// *name*, so a real W07 fill on scenario revision 3 could be pinned — for the
// life of the lot — to `WRONG-SCENARIO`, another package and another decision,
// and every later "owner immutable" check would agree with the wrong owner.
//
// The fix is structural: `open_lot` has no pin argument. These goldens pin the
// three things that follow.

/// The `STRATEGY.md` §14 W07 allocation, at scenario revision 3, ready to open
/// `lot-W07`.
fn w07_allocation(owner: &PositionPin, fill_name: &str, qty: i64) -> VirtualFillAllocation {
    let allocation = allocation_of(
        "i-w07",
        "W07",
        owner,
        Some(lot_id("lot-W07")),
        Side::Buy,
        qty,
        2,
    );
    allocate_fill(
        &fill(fill_name, Side::Buy, qty, 9_000, 0),
        &allocation,
        order_id("ord-1"),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate")
    .remove(0)
}

/// The lot's owner **is** the allocation's pin, field for field. There is no
/// second value to disagree with: the only pin `open_lot` can see is the one
/// the fill carried out of netting.
#[test]
fn p0_8c0004_a_lot_is_pinned_to_the_provenance_its_fill_carried() {
    let owner = pin("W07", "1.0.0");
    let alloc = w07_allocation(&owner, "f-1", 30);
    let mut ledger = LotLedger::new(instrument());
    ledger.open_lot(&alloc, price(9_000)).expect("open");

    let lot = ledger.lot(&lot_id("lot-W07")).expect("lot");
    assert_eq!(lot.management_owner(), alloc.pin());
    assert_eq!(lot.management_owner(), &owner);
    assert_eq!(lot.management_owner().originating_scenario_revision(), 3);
    assert_eq!(lot.management_owner().scenario_id(), "scn-W07");
    assert_eq!(lot.management_owner().strategy_package_id(), "pkg-W07");
    assert_eq!(lot.management_owner().entry_decision_id(), "dec-W07");
}

/// The audited hostile fixture: the same strategy name, `WRONG-SCENARIO`-style
/// revision 999 and another package hash. Because the pin can only arrive on
/// the allocation, the mismatch is visible at the seam it matters — the second
/// application to an already-open lot — and it names every field that differs
/// rather than only the (matching) strategy.
#[test]
fn p0_8c0004_a_wrong_scenario_or_package_pin_cannot_take_over_an_open_lot() {
    let right = pin("W07", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    ledger
        .open_lot(&w07_allocation(&right, "f-1", 30), price(9_000))
        .expect("open");
    let before = ledger.clone();

    let wrong = pin_at("W07", "9.9.9", 999, "c");
    let err = ledger
        .open_lot(&w07_allocation(&wrong, "f-2", 5), price(9_500))
        .expect_err("a wrong scenario/package pin may not take the lot over");

    match err {
        LotError::OwnerPinImmutable {
            lot_id: id,
            lot_owner,
            requested_owner,
            differs,
        } => {
            assert_eq!(id, lot_id("lot-W07"));
            assert_eq!(lot_owner, "W07");
            assert_eq!(
                requested_owner, "W07",
                "the strategy name matches — which is exactly why matching it was never enough"
            );
            assert_eq!(
                differs,
                vec!["package_hash", "package_version", "scenario_revision"]
            );
        }
        other => panic!("expected OwnerPinImmutable, got {other}"),
    }

    assert_eq!(ledger, before, "a refusal changed nothing");
    let lot = ledger.lot(&lot_id("lot-W07")).expect("lot");
    assert_eq!(lot.qty(), shares(30));
    assert_eq!(lot.management_owner(), &right);
}

/// The matching pin is the ordinary path and still accumulates.
#[test]
fn p0_8c0004_an_exactly_matching_pin_still_accumulates_on_the_lot() {
    let owner = pin("W07", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    ledger
        .open_lot(&w07_allocation(&owner, "f-1", 30), price(9_000))
        .expect("open");
    ledger
        .open_lot(&w07_allocation(&owner, "f-2", 10), price(9_500))
        .expect("accumulate");

    let lot = ledger.lot(&lot_id("lot-W07")).expect("lot");
    assert_eq!(lot.qty(), shares(40));
    // 30 × 90.00 + 10 × 95.00 = 3,650.00.
    assert_eq!(lot.cost_basis(), money(365_000));
    assert_eq!(lot.management_owner(), &owner);
    assert_eq!(lot.opened_by_fill_ids().len(), 2);
}

/// An intent cannot be built at all if its
/// `strategy_id` and its pin's management owner disagree, so no netting batch
/// can produce such a row in the first place.
#[test]
fn p0_8c0004_an_intent_pinned_to_another_strategy_cannot_be_built() {
    let err = StrategyIntent::new(
        intent_id("i-w07"),
        strategy_id("W07"),
        pin("W01", "1.0.0"),
        Some(lot_id("lot-W07")),
        account(),
        instrument(),
        Side::Sell,
        shares(30),
        Some(price(9_900)),
        key(2),
    )
    .expect_err("owner mismatch");
    assert_eq!(
        err,
        NettingError::OwnerMismatch {
            intent_id: intent_id("i-w07"),
            strategy_id: "W07".to_string(),
            pin_owner: "W01".to_string(),
        }
    );
}

/// The pin survives netting and attribution unchanged — this is what makes the
/// lot's owner the authoritative one rather than a nearby copy.
#[test]
fn p0_8c0004_the_pin_reaches_the_fill_row_unchanged() {
    let result = net_intents(&account(), &instrument(), &strategy_example()).expect("netting");
    assert_eq!(result.executed_allocation().len(), 1);
    assert_eq!(result.executed_allocation()[0].pin(), &pin("W07", "1.0.0"));

    let rows = allocate_fill(
        &fill("f-1", Side::Sell, 10, 9_900, 500),
        result.executed_allocation(),
        order_id("ord-1"),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].pin(), &pin("W07", "1.0.0"));
    assert_eq!(rows[0].pin(), result.executed_allocation()[0].pin());
}

// ── P0 (GPT-AUTO-CHECK-8c-0005): one fill, one application to a lot ─────────
//
// The audit's first probe took one *legitimate* allocation row out of
// `allocate_fill` and handed it to `open_lot` twice. The economic addition ran
// before fill identity protected anything, so the lot went from 10 shares to
// 20 while `opened_by_fill_ids` still showed one fill. IN-0053 requires
// injecting the same event 1–100 times to land where one injection lands.
//
// The lot now keeps its own `FillLedger` — the crate's one definition of fill
// identity, not a second one — and asks it before any field moves.

/// 1, 2 and 100 applications of one allocation land on the same lot.
///
/// Removing the identity guard in `LotLedger::open_lot` is the negative
/// control for this test.
#[test]
fn p0_8c0005_the_same_allocation_applied_1_2_and_100_times_is_one_application() {
    let owner = pin("W07", "1.0.0");
    let alloc = w07_allocation(&owner, "f-replay", 10);

    let mut once = LotLedger::new(instrument());
    assert_eq!(
        once.open_lot(&alloc, price(9_000)).expect("open"),
        LotApplied::Applied
    );

    let mut twice = once.clone();
    assert_eq!(
        twice.open_lot(&alloc, price(9_000)).expect("replay"),
        LotApplied::Replayed,
        "an exact replay is a success that moves nothing"
    );
    assert_eq!(twice, once, "and leaves the ledger identical");

    let mut hundred = LotLedger::new(instrument());
    for _ in 0..100 {
        hundred.open_lot(&alloc, price(9_000)).expect("apply");
    }
    assert_eq!(hundred, once);

    let lot = once.lot(&lot_id("lot-W07")).expect("lot");
    assert_eq!(lot.qty(), shares(10), "the probe's 10 -> 20 cannot happen");
    assert_eq!(lot.cost_basis(), money(90_000));
    assert_eq!(lot.accrued_fee(), money(0));
    assert_eq!(lot.opened_by_fill_ids().len(), 1);
    assert_eq!(lot.fills().len(), 1);
}

/// The same lot, an accumulating second fill, then the *first* one replayed:
/// the replay is still a no-op, so the accumulation is neither undone nor
/// doubled.
#[test]
fn p0_8c0005_a_replay_between_two_real_fills_changes_nothing() {
    let owner = pin("W07", "1.0.0");
    let first = w07_allocation(&owner, "f-1", 30);
    let second = w07_allocation(&owner, "f-2", 10);

    let mut ledger = LotLedger::new(instrument());
    ledger.open_lot(&first, price(9_000)).expect("open");
    ledger.open_lot(&second, price(9_500)).expect("accumulate");
    let after_two = ledger.clone();

    assert_eq!(
        ledger.open_lot(&first, price(9_000)).expect("replay f-1"),
        LotApplied::Replayed
    );
    assert_eq!(
        ledger.open_lot(&second, price(9_500)).expect("replay f-2"),
        LotApplied::Replayed
    );
    assert_eq!(ledger, after_two);

    let lot = ledger.lot(&lot_id("lot-W07")).expect("lot");
    assert_eq!(lot.qty(), shares(40));
    // 30 × 90.00 + 10 × 95.00 = 3,650.00.
    assert_eq!(lot.cost_basis(), money(365_000));
    assert_eq!(lot.opened_by_fill_ids().len(), 2);
}

/// The same `fill_id` saying something else is a conflict, never a duplicate:
/// the two statements cannot both be true, so neither moves a share.
#[test]
fn p0_8c0005_the_same_fill_id_with_other_facts_never_mutates_the_lot() {
    let owner = pin("W07", "1.0.0");
    let mut ledger = LotLedger::new(instrument());
    ledger
        .open_lot(&w07_allocation(&owner, "f-1", 30), price(9_000))
        .expect("open");
    let before = ledger.clone();

    // Same id, different quantity.
    let restated = w07_allocation(&owner, "f-1", 5);
    let err = ledger
        .open_lot(&restated, price(9_000))
        .expect_err("f-1 already said 30");
    match err {
        LotError::FillConflict {
            lot_id: id,
            fill_id,
            differs,
        } => {
            assert_eq!(id, lot_id("lot-W07"));
            assert_eq!(fill_id, "f-1");
            assert_eq!(differs, vec!["qty"]);
        }
        other => panic!("expected FillConflict, got {other}"),
    }
    assert_eq!(ledger, before, "a conflict changed nothing");

    // Same id and quantity, different price.
    let repriced = w07_allocation(&owner, "f-1", 30);
    let err = ledger
        .open_lot(&repriced, price(9_500))
        .expect_err("f-1 already said 90.00");
    assert!(matches!(err, LotError::FillConflict { .. }), "got {err}");
    assert_eq!(ledger, before);
}

/// The mirror on the sell side: a replayed reduce does not sell the same
/// shares twice, and a restated one is refused.
#[test]
fn p0_8c0005_a_replayed_sell_allocation_does_not_reduce_twice() {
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

    let sell = sell_allocation("s-1", "W01", "lot-1", 4, 10_500);
    assert_eq!(
        ledger.reduce_lot(&sell, price(10_500)).expect("reduce"),
        LotApplied::Applied
    );
    let after_one = ledger.clone();

    for _ in 0..100 {
        assert_eq!(
            ledger.reduce_lot(&sell, price(10_500)).expect("replay"),
            LotApplied::Replayed
        );
    }
    assert_eq!(ledger, after_one);
    assert_eq!(
        ledger.lot(&lot_id("lot-1")).expect("lot").qty(),
        shares(6),
        "10 held − 4 sold, once"
    );

    // The same sell id restating its quantity moves nothing either.
    let restated = sell_allocation("s-1", "W01", "lot-1", 6, 10_500);
    let err = ledger
        .reduce_lot(&restated, price(10_500))
        .expect_err("s-1 already said 4");
    assert!(matches!(err, LotError::FillConflict { .. }), "got {err}");
    assert_eq!(ledger, after_one);
}

// ── one lot, one manager — on the way down (GPT-AUTO-CHECK-0009 P0) ────────

/// A lot of 10 shares opened under W01, for the reduce-ownership goldens.
fn w01_lot_of_ten() -> LotLedger {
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
        &pin("W01", "1.0.0"),
    )
    .expect("open");
    ledger
}

/// The audit's counterexample: a perfectly well-formed W07 SELL allocation —
/// `StrategyIntent::new` only binds a pin to its own intent's strategy, so
/// netting and attribution produce it without complaint — naming a lot that
/// belongs to W01. Reducing it would be a second manager taking shares out of
/// another strategy's lot (IN-0025, `STRATEGY.md` §14).
#[test]
fn p0_0009_a_foreign_strategy_cannot_reduce_another_strategys_lot() {
    let mut ledger = w01_lot_of_ten();
    let before = ledger.clone();

    let foreign = sell_allocation("s-1", "W07", "lot-1", 5, 10_500);
    let err = ledger
        .reduce_lot(&foreign, price(10_500))
        .expect_err("W07 may not sell W01's lot");

    match err {
        LotError::OwnerPinImmutable {
            ref lot_owner,
            ref requested_owner,
            ..
        } => {
            assert_eq!(lot_owner, "W01");
            assert_eq!(requested_owner, "W07");
        }
        other => panic!("expected an ownership refusal, got {other}"),
    }
    assert_eq!(ledger, before, "the refusal moved nothing");
    assert_eq!(ledger.lot(&lot_id("lot-1")).expect("lot").qty(), shares(10));
}

/// Same strategy, newer provenance. `STRATEGY.md` §14 forbids an implicit pin
/// migration on an open position, so a W01 sell carrying a different package
/// hash or scenario revision is refused on the way down exactly as it is on
/// the way up — the caller opens a new lot id instead.
#[test]
fn p0_0009_the_same_strategy_with_a_different_pin_cannot_reduce_the_lot() {
    for (label, moved) in [
        ("package version", pin("W01", "2.0.0")),
        ("package hash", pin_at("W01", "1.0.0", 3, "c")),
        ("scenario revision", pin_at("W01", "1.0.0", 4, "b")),
    ] {
        let mut ledger = w01_lot_of_ten();
        let before = ledger.clone();
        let sell = sell_allocation_pinned("s-1", "W01", &moved, "lot-1", 5, 10_500);

        let err = ledger
            .reduce_lot(&sell, price(10_500))
            .expect_err("a migrated pin may not reduce the lot");
        assert!(
            matches!(err, LotError::OwnerPinImmutable { .. }),
            "{label}: got {err}"
        );
        assert_eq!(ledger, before, "{label}: the refusal moved nothing");
    }
}

/// The gate is ownership, not immobility: the lot's own owner under its own
/// pin still reduces it, and the replay of that reduce is still the quiet
/// no-op `GPT-AUTO-CHECK-8c-0005` P0-2 requires.
#[test]
fn p0_0009_the_owner_still_reduces_its_own_lot_and_the_replay_stays_quiet() {
    let mut ledger = w01_lot_of_ten();
    let sell = sell_allocation("s-1", "W01", "lot-1", 4, 10_500);

    assert_eq!(
        ledger.reduce_lot(&sell, price(10_500)).expect("reduce"),
        LotApplied::Applied
    );
    assert_eq!(ledger.lot(&lot_id("lot-1")).expect("lot").qty(), shares(6));
    let after_one = ledger.clone();

    assert_eq!(
        ledger.reduce_lot(&sell, price(10_500)).expect("replay"),
        LotApplied::Replayed
    );
    assert_eq!(ledger, after_one);
}

/// Replaying the buy that opened a lot which has since been sold out stays a
/// no-op rather than becoming `ReopenClosedLot`: a restart re-reading the tape
/// must be able to get past it.
#[test]
fn p0_8c0005_replaying_the_opening_fill_of_a_closed_lot_is_still_quiet() {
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
    ledger
        .reduce_lot(
            &sell_allocation("s-1", "W01", "lot-1", 10, 10_000),
            price(10_000),
        )
        .expect("close");
    assert!(ledger.lot(&lot_id("lot-1")).expect("lot").is_closed());
    let closed = ledger.clone();

    let replay = apply_buy(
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
    .expect("the opening fill replayed");
    assert_eq!(replay, LotApplied::Replayed);
    assert_eq!(ledger, closed);
}

/// A new buy order on a closed lot is still refused. Late fills on an already
/// attributed buy order have separate coverage in `golden_mixed_provenance`.
#[test]
fn p0_8c0005_a_new_buy_order_still_cannot_reopen_a_closed_lot() {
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
    ledger
        .reduce_lot(
            &sell_allocation("s-1", "W01", "lot-1", 10, 10_000),
            price(10_000),
        )
        .expect("close");

    let err = apply_buy(
        &mut ledger,
        Buy {
            lot: "lot-1",
            strategy: "W01",
            qty: 5,
            price_raw: 10_000,
            fee_raw: 0,
            fill: "f-2",
        },
        &owner,
    )
    .expect_err("a closed lot takes no new shares");
    assert!(matches!(err, LotError::ReopenClosedLot(_)), "got {err}");
}

/// A foreign pin is refused before the ledger is even asked, so a row whose
/// four fill facts happen to match an applied one cannot be answered
/// "already applied" and quietly accepted.
#[test]
fn p0_8c0005_ownership_is_asked_before_the_fill_ledger() {
    let right = pin("W07", "1.0.0");
    let wrong = pin_at("W07", "9.9.9", 999, "c");
    let mut ledger = LotLedger::new(instrument());
    ledger
        .open_lot(&w07_allocation(&right, "f-1", 30), price(9_000))
        .expect("open");
    let before = ledger.clone();

    // Identical fill facts (same id, qty, price, fee), other provenance.
    let err = ledger
        .open_lot(&w07_allocation(&wrong, "f-1", 30), price(9_000))
        .expect_err("a foreign pin is not a duplicate");
    assert!(
        matches!(err, LotError::OwnerPinImmutable { .. }),
        "got {err}"
    );
    assert_eq!(ledger, before);
}

// ── the allocator survives a restart (plan/S8.md D ④-c) ─────────────────────
//
// An order that arrives as several fills is allocated across several
// deliveries. Until the allocator had a wire shape, a process that stopped
// between two of them came back with `FillAllocator::new`'s book — every
// intent outstanding in full, no rows, an empty fill ledger — so the next
// fill was apportioned against the whole target again and the fill already
// applied looked new. These goldens pin the four things the document has to
// carry, and the refusals that keep a hand-written one from inventing a fifth.

/// One allocator through the wire shape and back.
fn roundtrip_allocator(allocator: &FillAllocator) -> FillAllocator {
    let text = serde_json::to_string(allocator).expect("serialize allocator");
    serde_json::from_str(&text).expect("deserialize allocator")
}

/// Serialises `allocator`, lets `mutate` corrupt the document, and returns the
/// refusal message. A document that parses is a test failure.
fn refuse_allocator(allocator: &FillAllocator, mutate: impl FnOnce(&mut Value)) -> String {
    let mut doc = serde_json::to_value(allocator).expect("serialize allocator");
    mutate(&mut doc);
    serde_json::from_value::<FillAllocator>(doc)
        .expect_err("a malformed allocator document must be refused")
        .to_string()
}

/// The three-way sell allocation with `f-1` (4 shares, 10.01 of fee, a 100.50
/// reference) already attributed: 2/1/1 shares and 51/25/25 of fee, 6 shares
/// still outstanding.
fn allocator_mid_allocation() -> (FillAllocator, Vec<VirtualFillAllocation>) {
    let allocation = three_way_allocation();
    let mut allocator = FillAllocator::new(&allocation, order_id("ord-1")).expect("allocator");
    let rows = allocator
        .allocate(
            &fill("f-1", Side::Sell, 4, 10_000, 1_001),
            Some(price(10_050)),
            AllocationRule::ProRata,
        )
        .expect("first fill");
    (allocator, rows)
}

/// The restart is continuous: the restored allocator is the same value, it
/// recognises the fill it already applied, it still refuses a fill of another
/// broker order, and the next fill lands exactly where it would have without
/// the restart.
#[test]
fn p2_0410_allocator_survives_the_wire_mid_allocation() {
    let (allocator, first) = allocator_mid_allocation();
    assert_eq!(allocator.remaining_total_raw(), 6);

    let restored = roundtrip_allocator(&allocator);
    assert_eq!(restored, allocator, "every moving part came back");
    assert_eq!(restored.remaining(&intent_id("i-s1")), Some(shares(2)));
    assert_eq!(restored.expected_order(), &order_id("ord-1"));
    assert_eq!(restored.side(), Side::Sell);
    assert_eq!(
        restored.applied(&fill_id("f-1")),
        Some(first.as_slice()),
        "the rows it already produced, pin and lot included"
    );

    // The fill ledger came back too, so the replay is a replay.
    let mut replayed = restored.clone();
    let again = replayed
        .allocate(
            &fill("f-1", Side::Sell, 4, 10_000, 1_001),
            Some(price(10_050)),
            AllocationRule::ProRata,
        )
        .expect("a replayed fill returns its stored rows");
    assert_eq!(again, first);
    assert_eq!(replayed, restored, "and moves nothing");

    // Identity is still the allocator's own order.
    let mut foreign = restored.clone();
    let err = foreign
        .allocate(
            &BrokerFill {
                fill_id: fill_id("f-9"),
                order_id: order_id("ord-2"),
                side: Side::Sell,
                qty: shares(2),
                price: price(10_000),
                fee: money(0),
            },
            None,
            AllocationRule::ProRata,
        )
        .expect_err("a fill of another order is not this allocator's");
    assert_eq!(
        err,
        AttributionError::OrderMismatch {
            expected: order_id("ord-1"),
            got: order_id("ord-2"),
        }
    );
    assert_eq!(foreign, restored, "and nothing moved");

    // And the next fill is apportioned against what is left, not the target.
    let mut live = allocator;
    let mut from_wire = restored;
    let second = fill("f-2", Side::Sell, 6, 10_000, 0);
    let in_memory = live
        .allocate(&second, Some(price(10_050)), AllocationRule::ProRata)
        .expect("second fill");
    let after_restart = from_wire
        .allocate(&second, Some(price(10_050)), AllocationRule::ProRata)
        .expect("second fill");
    assert_eq!(after_restart, in_memory);
    assert_eq!(from_wire, live);
    assert!(from_wire.is_complete());
}

/// The outstanding quantity is not a number the document gets to choose: it is
/// the target minus the rows already produced. A remainder above the target —
/// the shape that would let a restored allocator absorb a second full fill —
/// is refused by that one equation.
#[test]
fn p2_0410_allocator_wire_refuses_a_remaining_above_its_target() {
    let (allocator, _) = allocator_mid_allocation();
    let message = refuse_allocator(&allocator, |doc| {
        doc["entries"][0]["remaining_raw"] = json!(99);
    });
    assert!(
        message.contains("target minus everything already allocated is what remains"),
        "{message}"
    );

    // The same equation catches the quieter version: a remainder that forgot
    // the fill that was applied.
    let message = refuse_allocator(&allocator, |doc| {
        let target = doc["entries"][0]["target_raw"].clone();
        doc["entries"][0]["remaining_raw"] = target;
    });
    assert!(
        message.contains("target minus everything already allocated is what remains"),
        "{message}"
    );
}

/// `applied` and `fills` are written in one step and must come back in one
/// step. Rows without their facts are an attribution nothing judged; facts
/// without rows are a fill whose shares went nowhere; and rows that do not sum
/// to what the fill stated are not an attribution of that fill at all.
#[test]
fn p2_0410_allocator_wire_refuses_applied_rows_that_contradict_the_fill_ledger() {
    let (allocator, _) = allocator_mid_allocation();

    let message = refuse_allocator(&allocator, |doc| {
        doc["applied"] = json!([]);
    });
    assert!(
        message.contains("every applied fill states its facts and every stated fill its rows"),
        "{message}"
    );

    let message = refuse_allocator(&allocator, |doc| {
        doc["fills"] = json!([]);
    });
    assert!(
        message.contains("every applied fill states its facts and every stated fill its rows"),
        "{message}"
    );

    let message = refuse_allocator(&allocator, |doc| {
        doc["applied"][0]["rows"][0]["allocated_qty"]["raw"] = json!(1);
    });
    assert!(
        message.contains("must sum to the quantity the fill stated"),
        "{message}"
    );

    let message = refuse_allocator(&allocator, |doc| {
        doc["applied"][0]["rows"][0]["allocated_fee"]["raw"] = json!(1);
    });
    assert!(
        message.contains("must sum to the fee the fill stated"),
        "{message}"
    );

    let message = refuse_allocator(&allocator, |doc| {
        doc["applied"][0]["rows"][0]["allocation_rule_version"] = json!("hand_written.v1");
    });
    assert!(
        message.contains("names no allocation rule this crate produces"),
        "{message}"
    );
}

/// Attribution by a blank string is no attribution at all, on the way in from
/// a document as much as in process.
#[test]
fn p2_0410_allocator_wire_refuses_a_blank_order_or_intent() {
    let (allocator, _) = allocator_mid_allocation();

    let message = refuse_allocator(&allocator, |doc| {
        doc["expected_order"] = json!("   ");
    });
    assert!(message.contains("must not be blank"), "{message}");

    let message = refuse_allocator(&allocator, |doc| {
        doc["entries"][0]["intent_id"] = json!("");
    });
    assert!(message.contains("must not be blank"), "{message}");
}

/// One lot, one manager (`STRATEGY.md`:150). The rule that
/// `GPT-AUTO-CHECK-8c-0006` P0-1 closed at the netter and at the allocator
/// closes on the wire too, because the restore path *is* the allocator's own
/// constructor rather than a second way in.
#[test]
fn p2_0410_allocator_wire_refuses_a_duplicate_lot() {
    let (allocator, _) = allocator_mid_allocation();

    let message = refuse_allocator(&allocator, |doc| {
        let first = doc["entries"][0]["lot_id"].clone();
        doc["entries"][1]["lot_id"] = first;
    });
    assert!(message.contains("one lot has one manager"), "{message}");

    // And so does the pin rule: a document cannot credit one strategy while
    // pinning the lot to another.
    let message = refuse_allocator(&allocator, |doc| {
        doc["entries"][0]["strategy_id"] = json!("S99");
    });
    assert!(
        message.contains("must name the allocation's own strategy"),
        "{message}"
    );
}

// ── P0-4 (GPT-AUTO-CHECK-8c-0009): the order id reaches the lot boundary ────
//
// `VirtualFillAllocation` carried the fill id, the strategy, the pin and the
// lot, but not the broker order the fill executed on, so `LotLedger` dedupped
// on facts that two different broker orders can state identically. The audit's
// probe: `ORD-A/F-SAME` opens `lot-W01` with 10 shares, `ORD-B/F-SAME` states
// the same side, quantity, price and fee against the same lot, and the ledger
// answered `Replayed` — the second order's shares went nowhere and nothing
// reconciled. Under the frozen definition of fill identity (`crate::fill`),
// "same fill id, different order" is a contradiction, so it has to be visible
// where it is judged.

/// One BUY allocation row on `lot-W01`, produced through a named broker order.
fn buy_allocation_on_order(
    broker_order: &str,
    intent: &str,
    fill_name: &str,
    qty: i64,
) -> VirtualFillAllocation {
    let owner = pin("W01", "1.0.0");
    let allocation = allocation_of(
        intent,
        "W01",
        &owner,
        Some(lot_id("lot-W01")),
        Side::Buy,
        qty,
        9,
    );
    allocate_fill(
        &BrokerFill {
            fill_id: fill_id(fill_name),
            order_id: order_id(broker_order),
            side: Side::Buy,
            qty: shares(qty),
            price: price(10_000),
            fee: money(0),
        },
        &allocation,
        order_id(broker_order),
        None,
        AllocationRule::ProRata,
    )
    .expect("allocate")
    .remove(0)
}

/// The row states the broker order it came from — the allocator's own
/// `expected_order`, not a value a caller supplies.
#[test]
fn p0_8c0009_an_allocation_row_states_its_broker_order() {
    let row = buy_allocation_on_order("ORD-A", "i-a", "F-SAME", 10);
    assert_eq!(row.order_id(), &order_id("ORD-A"));
    assert_eq!(row.fill_id(), &fill_id("F-SAME"));
}

/// The audit's probe: the same `fill_id` on two different broker orders is a
/// contradiction at the lot boundary, not a replay.
#[test]
fn p0_8c0009_the_same_fill_id_on_two_orders_is_a_lot_conflict() {
    let first = buy_allocation_on_order("ORD-A", "i-a", "F-SAME", 10);
    let second = buy_allocation_on_order("ORD-B", "i-b", "F-SAME", 10);

    let mut ledger = LotLedger::new(instrument());
    assert_eq!(
        ledger.open_lot(&first, price(10_000)).expect("first"),
        LotApplied::Applied
    );

    let err = ledger
        .open_lot(&second, price(10_000))
        .expect_err("one fill id, two broker orders");
    assert_eq!(
        err,
        LotError::FillConflict {
            lot_id: lot_id("lot-W01"),
            fill_id: "F-SAME".to_string(),
            differs: vec!["order_id"],
        }
    );
    // A refusal moves nothing: the lot still holds the first order's shares.
    assert_eq!(
        ledger.lot(&lot_id("lot-W01")).expect("lot").qty(),
        shares(10)
    );
}

/// The same order replaying its own fill is still the quiet no-op it was: the
/// new axis narrows the ledger, it does not turn every replay into a conflict.
#[test]
fn p0_8c0009_the_same_order_replaying_its_fill_is_still_a_replay() {
    let row = buy_allocation_on_order("ORD-A", "i-a", "F-SAME", 10);
    let mut ledger = LotLedger::new(instrument());
    assert_eq!(
        ledger.open_lot(&row, price(10_000)).expect("first"),
        LotApplied::Applied
    );
    assert_eq!(
        ledger.open_lot(&row, price(10_000)).expect("replay"),
        LotApplied::Replayed
    );
    assert_eq!(
        ledger.lot(&lot_id("lot-W01")).expect("lot").qty(),
        shares(10)
    );
}

// ── P1-5 (GPT-AUTO-CHECK-8c-0009): the allocator's own producer axes ────────
//
// `FillAllocator::allocate` builds its fill facts with `FillFacts::new`, which
// states the fee and leaves `order_id` and `remaining` unstated: the expected
// broker order is a field of the allocator itself and the remainder belongs to
// the order record. A restored document carrying either axis is therefore a
// state the serializer cannot produce — and it changed the live verdict, since
// the replay of the original fill then differed on those axes and came back
// `FillConflict` instead of the stored rows.

/// A restored `order_id` on the allocator's own fill ledger is refused.
#[test]
fn p1_8c0009_allocator_wire_refuses_a_foreign_order_id_axis() {
    let (allocator, _) = allocator_mid_allocation();
    let message = refuse_allocator(&allocator, |doc| {
        doc["fills"][0]["order_id"] = json!("ORD-OTHER");
    });
    assert!(
        message.contains("this ledger's producer never states an order id"),
        "{message}"
    );
}

/// And so is a restored `remaining`.
#[test]
fn p1_8c0009_allocator_wire_refuses_a_foreign_remaining_axis() {
    let (allocator, _) = allocator_mid_allocation();
    let message = refuse_allocator(&allocator, |doc| {
        doc["fills"][0]["remaining"] = json!({"raw": 0, "scale": 0});
    });
    assert!(
        message.contains("this ledger's producer never states a remainder"),
        "{message}"
    );
}

/// The restart equality the two refusals protect: with the axes as the
/// producer writes them, the original fill replays into its stored rows.
#[test]
fn p1_8c0009_a_faithful_restore_still_replays_the_original_fill() {
    let (allocator, first) = allocator_mid_allocation();
    let mut restored = roundtrip_allocator(&allocator);
    let again = restored
        .allocate(
            &fill("f-1", Side::Sell, 4, 10_000, 1_001),
            Some(price(10_050)),
            AllocationRule::ProRata,
        )
        .expect("the restored allocator recognises its own fill");
    assert_eq!(again, first);
    assert_eq!(restored, allocator);
}
