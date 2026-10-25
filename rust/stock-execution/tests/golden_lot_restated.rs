//! FIX-1025 A10 (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"): the broker's
//! holding is the lot's book ([`LotLedger::restate_lot`]) and the broker's day of fees is the
//! fills' ([`LotLedger::restate_fee`]). Exact minor units throughout.
use stock_domain::human::{ActionActor as Actor, ActionProvenance, EconomicBook as Book};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_execution::attribution::{
    AllocationRule, BrokerFill, FillAllocator, VirtualFillAllocation,
};
use stock_execution::lot::{LotApplied, LotError, LotId, LotLedger, LotRestated};
use stock_execution::netting::{AccountKey, IntentId, StrategyId, StrategyIntent, net_intents};
use stock_position::{FillId, OrderId, Side};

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
fn intent(seq: u64, side: Side, n: i64) -> StrategyIntent {
    StrategyIntent::new(
        IntentId::new(format!("action-{seq}")).unwrap(),
        StrategyId::new("origin-owner").unwrap(),
        pin(),
        Some(lot()),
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
    .with_provenance(ActionProvenance {
        book: Book::AutoLive,
        actor: Actor::Auto,
    })
}
fn allocator(intent: &StrategyIntent) -> FillAllocator {
    let result = net_intents(&account(), &instrument(), std::slice::from_ref(intent)).unwrap();
    FillAllocator::new(
        result.executed_allocation(),
        OrderId::new(format!("order-{}", intent.intent_id())).unwrap(),
    )
    .unwrap()
}
fn trade(ledger: &mut LotLedger, seq: u64, side: Side, n: i64, price: i64, fee: i64) -> FillId {
    let mut a = allocator(&intent(seq, side, n));
    let id = FillId::new(format!("fill-{seq}")).unwrap();
    let row: VirtualFillAllocation = a
        .allocate(
            &BrokerFill {
                fill_id: id.clone(),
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
        .remove(0);
    let applied = match side {
        Side::Buy => ledger.open_lot(&row, money(price)),
        Side::Sell => ledger.reduce_lot(&row, money(price)),
    }
    .unwrap();
    assert_eq!(applied, LotApplied::Applied);
    id
}
fn book() -> LotLedger {
    LotLedger::for_book(instrument(), Book::AutoLive)
}

/// The broker holds 12 shares of a 10-share lot, bought for 1,206.00: the lot is the broker's
/// (12 at 1,206.00, average 100.50), its fee basis, its realized P&L and its fills stay; the
/// same book again moves nothing; a later sale of all 12 realizes against the broker's cost.
#[test]
fn the_brokers_holding_is_the_lots_book() {
    let mut ledger = book();
    let buy = trade(&mut ledger, 1, Side::Buy, 10, 10_000, 10);
    let before = ledger.lot(&lot()).unwrap().clone();
    assert_eq!(
        ledger.restate_lot(&lot(), qty(12), money(120_600)).unwrap(),
        LotRestated::Restated {
            qty_before: qty(10),
            cost_before: money(100_000),
        }
    );
    let after = ledger.lot(&lot()).unwrap();
    assert_eq!(after.qty(), qty(12));
    assert_eq!(after.cost_basis(), money(120_600));
    assert_eq!(after.avg_cost().raw(), 10_050);
    assert_eq!(after.entry_fee_basis(), before.entry_fee_basis());
    assert_eq!(after.realized_pnl(), before.realized_pnl());
    assert_eq!(after.opened_by_fill_ids(), &[buy][..]);
    assert_eq!(
        ledger.restate_lot(&lot(), qty(12), money(120_600)).unwrap(),
        LotRestated::Unchanged
    );
    trade(&mut ledger, 2, Side::Sell, 12, 11_000, 20);
    let sold = ledger.lot(&lot()).unwrap();
    assert_eq!(sold.qty(), qty(0));
    // 12 × 110.00 − 1,206.00 cost − 0.10 entry fee − 0.20 exit fee.
    assert_eq!(sold.realized_pnl(), money(132_000 - 120_600 - 10 - 20));
}

/// The broker holds none: the lot closes, its cost goes and the entry fee it still carried is
/// realized; a closed lot is restated no more.
#[test]
fn a_broker_holding_none_closes_the_lot_and_realizes_its_fee() {
    let mut ledger = book();
    trade(&mut ledger, 1, Side::Buy, 10, 10_000, 10);
    ledger.restate_lot(&lot(), qty(0), money(0)).unwrap();
    let closed = ledger.lot(&lot()).unwrap();
    assert_eq!((closed.qty(), closed.cost_basis()), (qty(0), money(0)));
    assert_eq!(closed.entry_fee_basis(), money(0));
    assert_eq!(closed.realized_pnl(), money(-10));
    assert_eq!(ledger.net_position().unwrap(), qty(0));
    assert!(matches!(
        ledger.restate_lot(&lot(), qty(5), money(50_000)),
        Err(LotError::InvalidField { .. })
    ));
}

/// What cannot be the book is refused with nothing moved: an unknown lot, shares without a
/// cost, a cost off the lot's money scale.
#[test]
fn an_answer_that_cannot_be_the_book_is_refused() {
    let mut ledger = book();
    trade(&mut ledger, 1, Side::Buy, 10, 10_000, 10);
    let once = ledger.clone();
    assert!(matches!(
        ledger.restate_lot(&LotId::new("other").unwrap(), qty(1), money(100)),
        Err(LotError::UnknownLot(_))
    ));
    assert!(ledger.restate_lot(&lot(), qty(5), money(0)).is_err());
    assert!(matches!(
        ledger.restate_lot(&lot(), qty(5), Money::new(5_000, 4).unwrap()),
        Err(LotError::ScaleMismatch(_))
    ));
    assert_eq!(ledger, once);
}

/// A buy's fee restated on a lot still holding shares moves its fee basis; a sell's moves the
/// realized P&L; the lot's fee total moves either way, and a fill the lot never applied is
/// refused.
#[test]
fn a_fills_fee_restated_moves_the_basis_or_the_realized() {
    let mut ledger = book();
    let buy = trade(&mut ledger, 1, Side::Buy, 10, 10_000, 10);
    let sell = trade(&mut ledger, 2, Side::Sell, 4, 11_000, 0);
    let before = ledger.lot(&lot()).unwrap().clone();
    ledger.restate_fee(&lot(), &buy, money(5)).unwrap();
    let after = ledger.lot(&lot()).unwrap().clone();
    assert_eq!(
        after.entry_fee_basis().raw(),
        before.entry_fee_basis().raw() + 5
    );
    assert_eq!(after.realized_pnl(), before.realized_pnl());
    assert_eq!(after.accrued_fee().raw(), before.accrued_fee().raw() + 5);
    ledger.restate_fee(&lot(), &sell, money(7)).unwrap();
    let sold = ledger.lot(&lot()).unwrap();
    assert_eq!(sold.realized_pnl().raw(), after.realized_pnl().raw() - 7);
    assert_eq!(sold.entry_fee_basis(), after.entry_fee_basis());
    assert_eq!(sold.accrued_fee().raw(), after.accrued_fee().raw() + 7);
    assert!(
        ledger
            .restate_fee(&lot(), &FillId::new("fill-9").unwrap(), money(1))
            .is_err()
    );
}

/// Less fee than the basis still carries: the basis empties and the rest comes back to the
/// realized P&L — the fee basis is never negative.
#[test]
fn a_fee_cut_below_the_basis_gives_the_rest_back_to_the_realized() {
    let mut ledger = book();
    let buy = trade(&mut ledger, 1, Side::Buy, 10, 10_000, 10);
    trade(&mut ledger, 2, Side::Sell, 5, 10_000, 0);
    // Half the buy's 0.10 fee went with the 5 sold: 0.05 left in the basis.
    let before = ledger.lot(&lot()).unwrap().clone();
    assert_eq!(before.entry_fee_basis(), money(5));
    ledger.restate_fee(&lot(), &buy, money(-8)).unwrap();
    let after = ledger.lot(&lot()).unwrap();
    assert_eq!(after.entry_fee_basis(), money(0));
    assert_eq!(after.realized_pnl().raw(), before.realized_pnl().raw() + 3);
    assert_eq!(after.accrued_fee().raw(), before.accrued_fee().raw() - 8);
}
