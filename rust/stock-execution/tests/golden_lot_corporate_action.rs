//! A capital action on the execution lot book (`plan/LIVE.md` LIVE-12): every open lot is
//! re-based by one share factor, the cost of a fraction stays deployed as in-lieu pending,
//! and a share the lots cannot attribute is refused. Exact minor units throughout.
use stock_domain::human::{ActionActor as Actor, ActionProvenance, EconomicBook as Book};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_execution::attribution::{
    AllocationRule, BrokerFill, FillAllocator, VirtualFillAllocation,
};
use stock_execution::lot::{CorporateActionApplied, LotApplied, LotError, LotId, LotLedger};
use stock_execution::netting::{AccountKey, IntentId, StrategyId, StrategyIntent, net_intents};
use stock_position::{FillId, OrderId, QtyFactor, Side};

fn money(n: i64) -> Money {
    Money::new(n, 2).unwrap()
}
fn qty(n: i64) -> Qty {
    Qty::new(n, 0).unwrap()
}
fn instrument() -> InstrumentId {
    InstrumentId::new("KR:005930").unwrap()
}
fn lot() -> LotId {
    LotId::new("origin-lot").unwrap()
}
fn account() -> AccountKey {
    AccountKey::new("account-1", MarketId::Kr).unwrap()
}
fn pin() -> PositionPin {
    PositionPin::new(
        "original-package".into(),
        "a".repeat(64),
        "1".into(),
        "original-scenario".into(),
        1,
        "original-policy".into(),
        "entry-decision".into(),
        "origin-owner".into(),
    )
    .unwrap()
}
fn intent(seq: u64, book: Book, actor: Actor, side: Side, n: i64) -> StrategyIntent {
    intent_for_lot(seq, book, actor, side, n, lot())
}
fn intent_for_lot(
    seq: u64,
    book: Book,
    actor: Actor,
    side: Side,
    n: i64,
    lot_id: LotId,
) -> StrategyIntent {
    StrategyIntent::new(
        IntentId::new(format!("action-{seq}")).unwrap(),
        StrategyId::new("origin-owner").unwrap(),
        pin(),
        Some(lot_id),
        account(),
        instrument(),
        side,
        qty(n),
        None,
        OrderingKey {
            engine_delivery_seq: seq,
            priority_class: 0,
            source_seq: seq,
            stable_id: format!("event-{seq}"),
        },
    )
    .unwrap()
    .with_provenance(ActionProvenance { book, actor })
}
fn allocator(intent: &StrategyIntent) -> FillAllocator {
    let result = net_intents(&account(), &instrument(), std::slice::from_ref(intent)).unwrap();
    FillAllocator::new(
        result.executed_allocation(),
        OrderId::new(format!("order-{}", intent.intent_id())).unwrap(),
    )
    .unwrap()
}
fn fill(a: &mut FillAllocator, id: &str, n: i64, price: i64, fee: i64) -> VirtualFillAllocation {
    a.allocate(
        &BrokerFill {
            fill_id: FillId::new(id).unwrap(),
            order_id: a.expected_order().clone(),
            side: a.side(),
            qty: qty(n),
            price: money(price),
            fee: money(fee),
        },
        None,
        AllocationRule::ProRata,
    )
    .unwrap()
    .remove(0)
}
fn apply(ledger: &mut LotLedger, allocation: &VirtualFillAllocation, price: i64) -> LotApplied {
    match allocation.side() {
        Side::Buy => ledger.open_lot(allocation, money(price)),
        Side::Sell => ledger.reduce_lot(allocation, money(price)),
    }
    .unwrap()
}
fn trade(
    ledger: &mut LotLedger,
    seq: u64,
    actor: Actor,
    side: Side,
    n: i64,
    price: i64,
    fee: i64,
) -> VirtualFillAllocation {
    let mut a = allocator(&intent(
        seq,
        ledger.economic_book().unwrap(),
        actor,
        side,
        n,
    ));
    let row = fill(&mut a, &format!("fill-{seq}"), n, price, fee);
    apply(ledger, &row, price);
    row
}
fn auto_book() -> LotLedger {
    LotLedger::for_book(instrument(), Book::AutoLive)
}

fn split(num: i64, den: i64) -> QtyFactor {
    QtyFactor::new(num, den).unwrap()
}

const ACTION: &str = "massive_ca:split:X:e0";

/// A 2:1 split of one 10-share lot bought at 100.00 (fee 0.10): 20 shares, the cost and
/// the fees unchanged, the average re-derived (50.00), nothing pending; the same action
/// again moves nothing; the buy fill redelivered is still a replay (fills keep their
/// day's shares); a later sale of all 20 at 60.00 realizes against the unchanged cost.
#[test]
fn a_forward_split_rebases_the_lot_and_keeps_its_money() {
    let mut ledger = auto_book();
    let buy = trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 10);
    let before = ledger.lot(&lot()).unwrap().clone();
    assert_eq!(
        ledger
            .apply_corporate_action(ACTION, 0, split(2, 1))
            .unwrap(),
        CorporateActionApplied::Applied { lots: 1 }
    );
    let after = ledger.lot(&lot()).unwrap();
    assert_eq!(after.qty(), qty(20));
    assert_eq!(after.cost_basis(), before.cost_basis());
    assert_eq!(after.avg_cost().raw(), 5_000);
    assert_eq!(after.realized_pnl(), before.realized_pnl());
    assert_eq!(after.in_lieu_pending(), money(0));
    assert_eq!(after.rebases().len(), 1);
    let once = ledger.clone();
    assert_eq!(
        ledger
            .apply_corporate_action(ACTION, 0, split(2, 1))
            .unwrap(),
        CorporateActionApplied::Replayed
    );
    assert_eq!(apply(&mut ledger, &buy, 10_000), LotApplied::Replayed);
    assert_eq!(ledger, once);

    trade(&mut ledger, 2, Actor::Auto, Side::Sell, 20, 6_000, 20);
    let sold = ledger.lot(&lot()).unwrap();
    assert_eq!(sold.qty(), qty(0));
    // 20 × 60.00 − 1,000.00 cost − 0.10 entry fee − 0.20 exit fee.
    assert_eq!(sold.realized_pnl(), money(120_000 - 100_000 - 10 - 20));
}

/// A 1:3 consolidation of 10 shares: 3 whole shares and a third of one; the cost that
/// third carries stays deployed as in-lieu pending (rounded so the kept cost never grows),
/// awaiting the cash in lieu.
#[test]
fn a_consolidation_keeps_the_fraction_cost_pending() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 10);
    ledger
        .apply_corporate_action(ACTION, 0, split(1, 3))
        .unwrap();
    let lot = ledger.lot(&lot()).unwrap();
    assert_eq!(lot.qty(), qty(3));
    assert_eq!(lot.cost_basis(), money(90_000));
    assert_eq!(lot.in_lieu_pending(), money(10_000));
    assert_eq!(lot.avg_cost().raw(), 30_000);
    assert_eq!(lot.rebases()[0].fraction_rem, 1, "a third of a share");
    assert_eq!(ledger.net_position().unwrap(), qty(3));
}

/// Two 3-share lots at 1:2: the lots keep 1 + 1, the broker's account keeps 3 — a share
/// no lot can own. Refused with both counts; nothing moves.
#[test]
fn a_share_the_lots_cannot_attribute_is_refused_with_the_counts() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 3, 10_000, 0);
    let mut second = allocator(&intent_for_lot(
        2,
        Book::AutoLive,
        Actor::Auto,
        Side::Buy,
        3,
        LotId::new("second-lot").unwrap(),
    ));
    let row = fill(&mut second, "fill-2", 3, 10_000, 0);
    apply(&mut ledger, &row, 10_000);
    let before = ledger.clone();
    let err = ledger
        .apply_corporate_action(ACTION, 0, split(1, 2))
        .unwrap_err();
    assert_eq!(
        err,
        LotError::CorporateActionLeftover {
            action_id: ACTION.to_string(),
            lots_kept: 2,
            broker_expected: 3,
        }
    );
    assert!(
        err.to_string().contains("1 share(s) no lot can own"),
        "{err}"
    );
    assert_eq!(ledger, before);
}

/// A later revision re-bases from the lot's quantity before the action; an earlier one
/// is refused.
#[test]
fn a_later_revision_rebases_from_the_start() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 10);
    ledger
        .apply_corporate_action(ACTION, 0, split(2, 1))
        .unwrap();
    assert_eq!(
        ledger
            .apply_corporate_action(ACTION, 1, split(3, 1))
            .unwrap(),
        CorporateActionApplied::Corrected { lots: 1 }
    );
    assert_eq!(ledger.lot(&lot()).unwrap().qty(), qty(30));
    assert_eq!(ledger.lot(&lot()).unwrap().cost_basis(), money(100_000));
    assert!(
        ledger
            .apply_corporate_action(ACTION, 0, split(2, 1))
            .is_err()
    );
}

/// An AUTO_LIVE lot a human partly sold keeps an autonomous continuation (the frozen
/// pre-intervention inventory): the action re-bases both, so the comparison stays on one
/// basis.
#[test]
fn the_autonomous_continuation_moves_with_the_lot() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 0);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 4, 11_000, 0);
    assert_eq!(ledger.lot(&lot()).unwrap().qty(), qty(6));
    assert_eq!(
        ledger.autonomous_continuation(&lot()).unwrap().lot().qty(),
        qty(10)
    );
    ledger
        .apply_corporate_action(ACTION, 0, split(2, 1))
        .unwrap();
    assert_eq!(ledger.lot(&lot()).unwrap().qty(), qty(12));
    assert_eq!(
        ledger.autonomous_continuation(&lot()).unwrap().lot().qty(),
        qty(20)
    );
}
