//! Hostile accounting goldens: economic origin and action actor are orthogonal.
//! All expected values are exact minor units, not rounded return estimates.
use stock_domain::human::{
    ActionActor as Actor, ActionProvenance, EconomicBook as Book, InterventionStatus,
};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Qty};
use stock_domain::package::PositionPin;
use stock_domain::time::OrderingKey;
use stock_execution::attribution::{
    AllocationRule, BrokerFill, FillAllocator, VirtualFillAllocation,
};
use stock_execution::fill_model::{Arm, FillOutcome, PrecisionTier, Remainder, SimFill};
use stock_execution::lot::{LotApplied, LotError, LotId, LotLedger};
use stock_execution::netting::{
    AccountKey, IntentId, NettingError, StrategyId, StrategyIntent, net_intents,
};
use stock_execution::shadow::ModelVersions;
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
fn outcome(n: i64, price: i64, fee: i64) -> FillOutcome {
    FillOutcome::new(
        qty(n),
        vec![SimFill::new(100, qty(n), money(price), money(fee)).unwrap()],
        Remainder::Filled,
        PrecisionTier::Quote,
        Arm::Realistic,
        vec![],
    )
    .unwrap()
}
fn versions() -> ModelVersions {
    ModelVersions::new("realistic.v1", "cost.v1").unwrap()
}
fn evidence() -> Vec<String> {
    vec![
        "decision-tape:original-policy".into(),
        "shadow-run:fixture".into(),
    ]
}
fn continuation(ledger: &mut LotLedger, seq: u64, n: i64, price: i64, fee: i64) {
    ledger
        .continue_autonomous(
            &intent(seq, Book::AutoLive, Actor::Auto, Side::Sell, n),
            &outcome(n, price, fee),
            &versions(),
            &evidence(),
        )
        .unwrap();
}
fn auto_book() -> LotLedger {
    LotLedger::for_book(instrument(), Book::AutoLive)
}

#[test]
fn auto_entry_human_full_exit_actual_once_counterfactual_separate_negative_delta() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 10);
    let human = trade(&mut ledger, 2, Actor::Human, Side::Sell, 10, 11_000, 20);
    let actual = ledger.lot(&lot()).unwrap();
    assert_eq!(actual.economic_book(), Some(Book::AutoLive));
    assert_eq!(actual.management_owner(), &pin());
    assert_eq!(
        actual.intervention_status(),
        InterventionStatus::HumanIntervened
    );
    assert_eq!(
        actual.actions().last().unwrap().provenance().unwrap().actor,
        Actor::Human
    );
    assert_eq!(actual.realized_pnl(), money(9_970));
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(9_970)));
    assert_eq!(ledger.strategy_realized_pnl(&lot()).unwrap(), None);
    assert_eq!(ledger.intervention_comparison(&lot()).unwrap(), None);
    assert_eq!(
        ledger.autonomous_continuation(&lot()).unwrap().lot().qty(),
        qty(10)
    );
    let once = ledger.clone();
    for _ in 0..5 {
        assert_eq!(apply(&mut ledger, &human, 11_000), LotApplied::Replayed);
    }
    assert_eq!(ledger, once); // duplicate intervention cannot fork or charge twice
    continuation(&mut ledger, 3, 10, 12_000, 20);
    let comparison = ledger.intervention_comparison(&lot()).unwrap().unwrap();
    assert_eq!(comparison.actual, money(9_970));
    assert_eq!(comparison.autonomous, money(19_970));
    assert_eq!(comparison.intervention_delta, money(-10_000));
    assert_eq!(
        ledger.strategy_realized_pnl(&lot()).unwrap(),
        Some(money(19_970))
    );
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(9_970)));
    assert_eq!(ledger.net_position().unwrap(), qty(0));
    let done = ledger.clone();
    continuation(&mut ledger, 3, 10, 12_000, 20);
    assert_eq!(ledger, done);
}

#[test]
fn human_partial_then_auto_exit_keeps_human_intervened_and_positive_delta() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 10);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 4, 11_000, 4);
    assert_eq!(ledger.lot(&lot()).unwrap().realized_pnl(), money(3_992));
    trade(&mut ledger, 3, Actor::Auto, Side::Sell, 6, 12_000, 6);
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(15_980)));
    assert_eq!(
        ledger.lot(&lot()).unwrap().intervention_status(),
        InterventionStatus::HumanIntervened
    );
    assert_eq!(
        ledger.autonomous_continuation(&lot()).unwrap().lot().qty(),
        qty(10)
    );
    assert_eq!(ledger.strategy_realized_pnl(&lot()).unwrap(), None);
    continuation(&mut ledger, 4, 4, 9_000, 4);
    assert_eq!(ledger.intervention_comparison(&lot()).unwrap(), None);
    continuation(&mut ledger, 5, 6, 9_000, 6);
    let compared = ledger.intervention_comparison(&lot()).unwrap().unwrap();
    assert_eq!(compared.autonomous, money(-10_020));
    assert_eq!(compared.intervention_delta, money(26_000));
    assert_eq!(compared.actual, money(15_980));
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(compared.actual));
}

#[test]
fn manual_entry_auto_exit_stays_manual_no_strategy_credit_or_owner_transfer() {
    let mut ledger = LotLedger::for_book(instrument(), Book::ManualLive);
    trade(&mut ledger, 1, Actor::Human, Side::Buy, 10, 10_000, 10);
    trade(&mut ledger, 2, Actor::Auto, Side::Sell, 10, 12_000, 20);
    let position = ledger.lot(&lot()).unwrap();
    assert_eq!(position.economic_book(), Some(Book::ManualLive));
    assert_eq!(position.management_owner(), &pin());
    assert_eq!(
        position.actions()[1].provenance().unwrap().actor,
        Actor::Auto
    );
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(19_970)));
    assert_eq!(ledger.strategy_realized_pnl(&lot()).unwrap(), None);
    assert!(ledger.autonomous_continuation(&lot()).is_none());
    let before = ledger.clone();
    let foreign = fill(
        &mut allocator(&intent(3, Book::AutoLive, Actor::Auto, Side::Buy, 1)),
        "foreign",
        1,
        10_000,
        0,
    );
    assert_eq!(
        ledger.open_lot(&foreign, money(10_000)),
        Err(LotError::BookMismatch)
    );
    assert_eq!(ledger, before);
}

#[test]
fn lot_ledgers_reject_foreign_books_without_mutation() {
    for left in Book::ALL {
        for right in Book::ALL {
            if left == right {
                continue;
            }
            let actor = |book| {
                if book == Book::AutoLive {
                    Actor::Auto
                } else {
                    Actor::Human
                }
            };
            let b = intent(2, right, actor(right), Side::Sell, 10);
            let mut ledger = LotLedger::for_book(instrument(), left);
            let before = ledger.clone();
            let row = fill(&mut allocator(&b), "cross-book", 10, 10_000, 0);
            assert_eq!(
                ledger.reduce_lot(&row, money(10_000)),
                Err(LotError::BookMismatch)
            );
            let buy = intent(3, right, actor(right), Side::Buy, 10);
            let row = fill(&mut allocator(&buy), "cross-book-buy", 10, 10_000, 0);
            assert_eq!(
                ledger.open_lot(&row, money(10_000)),
                Err(LotError::BookMismatch)
            );
            assert_eq!(ledger, before);
        }
    }
}

#[test]
fn opposite_live_books_net_at_broker_scope_without_self_cross_or_synthetic_fills() {
    for (buy_book, sell_book) in [
        (Book::AutoLive, Book::ManualLive),
        (Book::ManualLive, Book::AutoLive),
    ] {
        for (buy_qty, sell_qty) in [(10, 10), (10, 4), (4, 10)] {
            // Actor deliberately differs from origin: it must not partition netting either.
            let buy = intent(1, buy_book, Actor::Human, Side::Buy, buy_qty);
            let sell = intent(2, sell_book, Actor::Auto, Side::Sell, sell_qty);
            let result =
                net_intents(&account(), &instrument(), &[buy.clone(), sell.clone()]).unwrap();
            assert_eq!(
                result,
                net_intents(&account(), &instrument(), &[sell.clone(), buy.clone()]).unwrap()
            );
            for (row, original) in result.intent_attribution().iter().zip([&buy, &sell]) {
                assert_eq!(row.intent_id(), original.intent_id());
                assert_eq!(row.qty(), original.qty());
                assert_eq!(row.side(), original.side());
                assert_eq!(row.provenance(), original.provenance());
            }
            let offset = buy_qty.min(sell_qty);
            assert_eq!(result.internal_netted_qty_raw(), offset);
            assert_eq!(result.internal_netted().len(), 1);
            let internal = &result.internal_netted()[0];
            assert_eq!(internal.buy_intent_id(), buy.intent_id());
            assert_eq!(internal.sell_intent_id(), sell.intent_id());
            assert_eq!(internal.fee().raw(), 0);
            if buy_qty == sell_qty {
                assert!(result.broker_delta().is_none());
                assert!(result.executed_allocation().is_empty());
                assert!(result.submit_identity().is_none());
                continue;
            }
            let surviving = if buy_qty > sell_qty { &buy } else { &sell };
            let delta = (buy_qty - sell_qty).abs();
            let broker = result.broker_delta().unwrap();
            assert_eq!(broker.account(), &account());
            assert_eq!(broker.instrument_id(), &instrument());
            assert_eq!(broker.side(), surviving.side());
            assert_eq!(broker.qty(), qty(delta));
            assert_eq!(result.executed_allocation().len(), 1);
            let executed = &result.executed_allocation()[0];
            assert_eq!(executed.intent_id(), surviving.intent_id());
            assert_eq!(executed.qty(), qty(delta));
            assert_eq!(executed.provenance(), surviving.provenance());
            let mut a = FillAllocator::new(
                result.executed_allocation(),
                OrderId::new("netted-live").unwrap(),
            )
            .unwrap();
            let row = fill(&mut a, "netted-fill", delta, 10_000, 5);
            assert_eq!(row.intent_id(), surviving.intent_id());
            assert_eq!(row.provenance(), surviving.provenance());
            assert_eq!(row.side(), surviving.side());
            assert_eq!(row.allocated_qty(), qty(delta));
            assert_eq!(row.allocated_fee(), money(5));
            assert!(a.is_complete());
        }
    }
}

#[test]
fn mixed_book_partial_fills_restart_and_exits_preserve_attribution_and_actual_cash_once() {
    let auto_lot = lot();
    let manual_lot = LotId::new("manual-lot").unwrap();
    let buys = [
        intent(1, Book::AutoLive, Actor::Auto, Side::Buy, 5),
        intent_for_lot(
            2,
            Book::ManualLive,
            Actor::Human,
            Side::Buy,
            3,
            manual_lot.clone(),
        ),
        intent_for_lot(
            3,
            Book::ManualLive,
            Actor::Auto,
            Side::Sell,
            2,
            LotId::new("offset-lot").unwrap(),
        ),
    ];
    let result = net_intents(&account(), &instrument(), &buys).unwrap();
    for shuffled in [
        [buys[2].clone(), buys[0].clone(), buys[1].clone()],
        [buys[1].clone(), buys[2].clone(), buys[0].clone()],
    ] {
        assert_eq!(
            result,
            net_intents(&account(), &instrument(), &shuffled).unwrap()
        );
    }
    assert_eq!(result.broker_delta().unwrap().side(), Side::Buy);
    assert_eq!(result.broker_qty_raw(), 6);
    assert_eq!(result.internal_netted_qty_raw(), 2);
    assert_eq!(result.executed_allocation().len(), 2);
    for (row, (original, n)) in result
        .executed_allocation()
        .iter()
        .zip([(&buys[0], 4), (&buys[1], 2)])
    {
        assert_eq!(row.intent_id(), original.intent_id());
        assert_eq!(row.provenance(), original.provenance());
        assert_eq!(row.qty(), qty(n));
    }
    let mut a = FillAllocator::new(
        result.executed_allocation(),
        OrderId::new("mixed-buy").unwrap(),
    )
    .unwrap();
    let mut books = [
        auto_book(),
        LotLedger::for_book(instrument(), Book::ManualLive),
    ];
    let mut replayed = books.clone();
    let mut tape = Vec::new();
    for (id, price, fee) in [("first", 10_000, 5), ("late", 11_000, 7)] {
        let mut restarted: FillAllocator =
            serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
        let broker_fill = BrokerFill {
            fill_id: FillId::new(id).unwrap(),
            order_id: a.expected_order().clone(),
            side: Side::Buy,
            qty: qty(3),
            price: money(price),
            fee: money(fee),
        };
        let rows = a
            .allocate(&broker_fill, None, AllocationRule::ProRata)
            .unwrap();
        assert_eq!(
            rows,
            restarted
                .allocate(&broker_fill, None, AllocationRule::ProRata)
                .unwrap()
        );
        assert_eq!(a, restarted);
        assert_eq!(rows.iter().map(|r| r.allocated_qty().raw()).sum::<i64>(), 3);
        assert_eq!(
            rows.iter().map(|r| r.allocated_fee().raw()).sum::<i64>(),
            fee
        );
        assert_eq!(rows.len(), 2);
        for (i, (row, book)) in rows.iter().zip(&mut books).enumerate() {
            assert_eq!(row.provenance(), buys[i].provenance());
            assert_eq!(row.lot_id(), buys[i].lot_id());
            assert_eq!(row.order_id(), &broker_fill.order_id);
            apply(book, row, price);
            assert_eq!(apply(book, row, price), LotApplied::Replayed);
        }
        let before = a.clone();
        assert_eq!(
            rows,
            a.allocate(&broker_fill, None, AllocationRule::ProRata)
                .unwrap()
        );
        assert_eq!(a, before);
        tape.push((broker_fill.fill_id, price));
    }
    assert!(a.is_complete());
    let restored: FillAllocator = serde_json::from_slice(&serde_json::to_vec(&a).unwrap()).unwrap();
    assert_eq!(a, restored);
    for (id, price) in tape {
        for (row, book) in restored.applied(&id).unwrap().iter().zip(&mut replayed) {
            apply(book, row, price);
            assert_eq!(apply(book, row, price), LotApplied::Replayed);
        }
    }
    assert_eq!(books, replayed);
    assert_eq!(books[0].net_position().unwrap(), qty(4));
    assert_eq!(books[1].net_position().unwrap(), qty(2));
    let sells = [
        intent(10, Book::AutoLive, Actor::Human, Side::Sell, 4),
        intent_for_lot(
            11,
            Book::ManualLive,
            Actor::Auto,
            Side::Sell,
            2,
            manual_lot.clone(),
        ),
    ];
    let result = net_intents(&account(), &instrument(), &sells).unwrap();
    assert_eq!(result.broker_delta().unwrap().side(), Side::Sell);
    assert_eq!(result.broker_qty_raw(), 6);
    let mut exits = FillAllocator::new(
        result.executed_allocation(),
        OrderId::new("mixed-exit").unwrap(),
    )
    .unwrap();
    let rows = exits
        .allocate(
            &BrokerFill {
                fill_id: FillId::new("exit").unwrap(),
                order_id: exits.expected_order().clone(),
                side: Side::Sell,
                qty: qty(6),
                price: money(12_000),
                fee: money(6),
            },
            None,
            AllocationRule::ProRata,
        )
        .unwrap();
    assert_eq!(rows.len(), 2);
    for (i, (row, book)) in rows.iter().zip(&mut books).enumerate() {
        assert_eq!(row.provenance(), sells[i].provenance());
        apply(book, row, 12_000);
        assert_eq!(apply(book, row, 12_000), LotApplied::Replayed);
        assert_eq!(book.net_position().unwrap(), qty(0));
    }
    assert_eq!(books[0].actual_realized_pnl().unwrap(), Some(money(5_988)));
    assert_eq!(books[1].actual_realized_pnl().unwrap(), Some(money(2_994)));
    assert_eq!(
        books[0].lot(&auto_lot).unwrap().intervention_status(),
        InterventionStatus::HumanIntervened
    );
    assert_eq!(
        books[1].lot(&manual_lot).unwrap().economic_book(),
        Some(Book::ManualLive)
    );
    assert!(books[1].autonomous_continuation(&manual_lot).is_none());
    continuation(&mut books[0], 12, 4, 13_000, 4);
    let comparison = books[0]
        .intervention_comparison(&auto_lot)
        .unwrap()
        .unwrap();
    assert_eq!(comparison.autonomous, money(9_988));
    assert_eq!(comparison.intervention_delta, money(-4_000));
    // Actual cash is 72_000 proceeds - 63_000 basis - 18 total fees, once.
    assert_eq!(
        books
            .iter()
            .map(|book| book.actual_realized_pnl().unwrap().unwrap().raw())
            .sum::<i64>(),
        8_982
    );
}

#[test]
fn mixed_books_do_not_bypass_account_or_instrument_netting_boundaries() {
    let buy = intent(1, Book::AutoLive, Actor::Auto, Side::Buy, 10);
    let sell = intent(2, Book::ManualLive, Actor::Human, Side::Sell, 10);
    for (foreign_account, foreign_instrument) in [
        (
            AccountKey::new("account-2", MarketId::Kr).unwrap(),
            instrument(),
        ),
        (account(), InstrumentId::new("KR:000660").unwrap()),
    ] {
        let foreign = StrategyIntent::new(
            sell.intent_id().clone(),
            sell.strategy_id().clone(),
            sell.pin().clone(),
            sell.lot_id().cloned(),
            foreign_account.clone(),
            foreign_instrument,
            sell.side(),
            sell.qty(),
            sell.limit(),
            sell.ordering().clone(),
        )
        .unwrap()
        .with_provenance(sell.provenance().unwrap());
        let result = net_intents(&account(), &instrument(), &[buy.clone(), foreign]);
        if foreign_account == account() {
            assert!(matches!(
                result,
                Err(NettingError::InstrumentMismatch { .. })
            ));
        } else {
            assert!(matches!(result, Err(NettingError::AccountMismatch { .. })));
        }
    }
}

#[test]
fn restart_from_persisted_allocators_replays_actual_and_continuation_identically() {
    let intents = [
        intent(1, Book::AutoLive, Actor::Auto, Side::Buy, 10),
        intent(2, Book::AutoLive, Actor::Human, Side::Sell, 4),
        intent(3, Book::AutoLive, Actor::Auto, Side::Sell, 6),
    ];
    let mut ledger = auto_book();
    let mut persisted = Vec::new();
    for (i, n, price, fee) in [(0, 10, 10_000, 10), (1, 4, 11_000, 4), (2, 6, 12_000, 6)] {
        let mut a = allocator(&intents[i]);
        let id = format!("fill-{i}");
        let row = fill(&mut a, &id, n, price, fee);
        apply(&mut ledger, &row, price);
        persisted.push((serde_json::to_string(&a).unwrap(), id, price));
    }
    continuation(&mut ledger, 4, 10, 9_000, 10);
    let restart = || {
        let mut rebuilt = auto_book();
        for (wire, id, price) in &persisted {
            let restored: FillAllocator = serde_json::from_str(wire).unwrap();
            let rows = restored.applied(&FillId::new(id).unwrap()).unwrap();
            for row in rows {
                apply(&mut rebuilt, row, *price);
                assert_eq!(apply(&mut rebuilt, row, *price), LotApplied::Replayed);
            }
        }
        for step in ledger.autonomous_continuation(&lot()).unwrap().steps() {
            rebuilt
                .continue_autonomous(
                    step.intent(),
                    step.outcome(),
                    step.versions(),
                    step.evidence_refs(),
                )
                .unwrap();
        }
        rebuilt
    };
    let rebuilt = restart();
    assert_eq!(ledger, rebuilt);
    assert_eq!(
        serde_json::to_vec(&ledger).unwrap(),
        serde_json::to_vec(&rebuilt).unwrap()
    );
    assert_eq!(rebuilt.actual_realized_pnl().unwrap(), Some(money(15_980)));
}

#[test]
fn late_fill_of_known_buy_order_after_human_close_is_once_and_keeps_actor() {
    let entry = intent(1, Book::AutoLive, Actor::Auto, Side::Buy, 10);
    let mut a = allocator(&entry);
    let mut ledger = auto_book();
    let first = fill(&mut a, "first-part", 6, 10_000, 6);
    apply(&mut ledger, &first, 10_000);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 6, 11_000, 6);
    let serialized = serde_json::to_string(&a).unwrap();
    let mut restored: FillAllocator = serde_json::from_str(&serialized).unwrap();
    let late = fill(&mut a, "late-part", 4, 10_000, 4);
    assert_eq!(late, fill(&mut restored, "late-part", 4, 10_000, 4));
    apply(&mut ledger, &late, 10_000);
    assert_eq!(apply(&mut ledger, &late, 10_000), LotApplied::Replayed);
    assert_eq!(ledger.lot(&lot()).unwrap().qty(), qty(4));
    assert_eq!(
        ledger.lot(&lot()).unwrap().intervention_status(),
        InterventionStatus::HumanIntervened
    );
    assert_eq!(
        ledger.autonomous_continuation(&lot()).unwrap().lot().qty(),
        qty(6)
    );
    // The late pending buy is continued independently, then the strategy exits all ten.
    ledger
        .continue_autonomous(
            &intent(3, Book::AutoLive, Actor::Auto, Side::Buy, 4),
            &outcome(4, 10_000, 4),
            &versions(),
            &evidence(),
        )
        .unwrap();
    trade(&mut ledger, 4, Actor::Auto, Side::Sell, 4, 12_000, 4);
    continuation(&mut ledger, 5, 10, 9_000, 10);
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(13_980)));
    assert_eq!(
        ledger
            .intervention_comparison(&lot())
            .unwrap()
            .unwrap()
            .intervention_delta,
        money(24_000)
    );
    let mut replayed = auto_book();
    apply(&mut replayed, &first, 10_000);
    trade(&mut replayed, 2, Actor::Human, Side::Sell, 6, 11_000, 6);
    apply(&mut replayed, &late, 10_000);
    trade(&mut replayed, 4, Actor::Auto, Side::Sell, 4, 12_000, 4);
    for step in ledger.autonomous_continuation(&lot()).unwrap().steps() {
        replayed
            .continue_autonomous(
                step.intent(),
                step.outcome(),
                step.versions(),
                step.evidence_refs(),
            )
            .unwrap();
    }
    assert_eq!(ledger, replayed);
}

#[test]
fn fractional_average_and_fee_residuals_conserve_every_minor_unit() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 2, 100, 1);
    trade(&mut ledger, 2, Actor::Auto, Side::Buy, 1, 101, 2);
    assert_eq!(ledger.lot(&lot()).unwrap().avg_cost(), money(101));
    trade(&mut ledger, 3, Actor::Human, Side::Sell, 1, 103, 1);
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(0)));
    trade(&mut ledger, 4, Actor::Auto, Side::Sell, 2, 103, 1);
    let actual = ledger.lot(&lot()).unwrap();
    assert_eq!(actual.cost_basis(), money(0));
    assert_eq!(actual.accrued_fee(), money(5));
    assert_eq!(actual.realized_pnl(), money(3)); // 309 - 301 - 5
    continuation(&mut ledger, 5, 3, 103, 2);
    assert_eq!(
        ledger
            .intervention_comparison(&lot())
            .unwrap()
            .unwrap()
            .intervention_delta,
        money(0)
    );
}

#[test]
fn human_scale_in_never_enters_strategy_only_inventory() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 0);
    trade(&mut ledger, 2, Actor::Human, Side::Buy, 5, 8_000, 0);
    assert_eq!(ledger.lot(&lot()).unwrap().qty(), qty(15));
    assert_eq!(
        ledger.autonomous_continuation(&lot()).unwrap().lot().qty(),
        qty(10)
    );
    trade(&mut ledger, 3, Actor::Auto, Side::Sell, 15, 11_000, 0);
    continuation(&mut ledger, 4, 10, 11_000, 0);
    let compared = ledger.intervention_comparison(&lot()).unwrap().unwrap();
    assert_eq!(compared.actual, money(25_000));
    assert_eq!(compared.autonomous, money(10_000));
    assert_eq!(compared.intervention_delta, money(15_000));
}

#[test]
fn actor_restatement_wrong_pin_and_failed_intervention_leave_both_paths_unchanged() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 0);
    let before = ledger.clone();
    let too_large = fill(
        &mut allocator(&intent(2, Book::AutoLive, Actor::Human, Side::Sell, 11)),
        "bad",
        11,
        11_000,
        0,
    );
    assert!(ledger.reduce_lot(&too_large, money(11_000)).is_err());
    assert_eq!(ledger, before);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 10, 11_000, 0);
    let before = ledger.clone();
    let restated = fill(
        &mut allocator(&intent(2, Book::AutoLive, Actor::Auto, Side::Sell, 10)),
        "fill-2",
        10,
        11_000,
        0,
    );
    assert_eq!(
        ledger.reduce_lot(&restated, money(11_000)),
        Err(LotError::ActionConflict)
    );
    assert_eq!(ledger, before);
    let foreign_pin = PositionPin::new(
        "other-package".into(),
        "b".repeat(64),
        "2".into(),
        "other".into(),
        2,
        "policy-2".into(),
        "decision-2".into(),
        "origin-owner".into(),
    )
    .unwrap();
    let mut wire = serde_json::to_value(allocator(&intent(
        4,
        Book::AutoLive,
        Actor::Auto,
        Side::Buy,
        1,
    )))
    .unwrap();
    wire["entries"][0]["pin"] = serde_json::to_value(foreign_pin).unwrap();
    let mut a: FillAllocator = serde_json::from_value(wire).unwrap();
    let row = fill(&mut a, "other-pin", 1, 10_000, 0);
    assert!(matches!(
        ledger.open_lot(&row, money(10_000)),
        Err(LotError::OwnerPinImmutable { .. })
    ));
    assert_eq!(ledger, before);
}

#[test]
fn continuation_conflicts_and_multi_fill_failure_are_atomic() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 0);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 10, 11_000, 0);
    let before = ledger.clone();
    let oversized = FillOutcome::new(
        qty(11),
        vec![
            SimFill::new(1, qty(5), money(12_000), money(0)).unwrap(),
            SimFill::new(2, qty(6), money(12_000), money(0)).unwrap(),
        ],
        Remainder::Filled,
        PrecisionTier::Quote,
        Arm::Realistic,
        vec![],
    )
    .unwrap();
    assert!(
        ledger
            .continue_autonomous(
                &intent(3, Book::AutoLive, Actor::Auto, Side::Sell, 11),
                &oversized,
                &versions(),
                &evidence()
            )
            .is_err()
    );
    assert_eq!(ledger, before);
    continuation(&mut ledger, 3, 10, 12_000, 0);
    let done = ledger.clone();
    assert!(
        ledger
            .continue_autonomous(
                &intent(3, Book::AutoLive, Actor::Auto, Side::Sell, 10),
                &outcome(10, 13_000, 0),
                &versions(),
                &evidence()
            )
            .is_err()
    );
    assert_eq!(ledger, done);
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(10_000)));
}

#[test]
fn unknown_legacy_is_not_silently_promoted_to_auto_live() {
    let mut ledger = LotLedger::new(instrument());
    assert_eq!(ledger.economic_book(), None);
    assert_eq!(ledger.actual_realized_pnl(), Err(LotError::BookMismatch));
    let row = fill(
        &mut allocator(&intent(1, Book::AutoLive, Actor::Auto, Side::Buy, 1)),
        "typed",
        1,
        10_000,
        0,
    );
    assert_eq!(
        ledger.open_lot(&row, money(10_000)),
        Err(LotError::BookMismatch)
    );
    for book in [Book::AutoLive, Book::ManualLive] {
        let wrong_actor = if book == Book::AutoLive {
            Actor::Human
        } else {
            Actor::Auto
        };
        let row = fill(
            &mut allocator(&intent(1, book, wrong_actor, Side::Buy, 1)),
            "wrong-origin",
            1,
            10_000,
            0,
        );
        assert_eq!(
            LotLedger::for_book(instrument(), book).open_lot(&row, money(10_000)),
            Err(LotError::OriginActorMismatch)
        );
    }
}

#[test]
fn shadow_finer_fee_precision_is_preserved_and_excluded_from_actual_cash() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 1, 10_000, 0);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 1, 11_000, 0);
    let result = FillOutcome::new(
        qty(1),
        vec![SimFill::new(100, qty(1), money(12_000), Money::new(15, 5).unwrap()).unwrap()],
        Remainder::Filled,
        PrecisionTier::Quote,
        Arm::Realistic,
        vec![],
    )
    .unwrap();
    ledger
        .continue_autonomous(
            &intent(3, Book::AutoLive, Actor::Auto, Side::Sell, 1),
            &result,
            &versions(),
            &evidence(),
        )
        .unwrap();
    let compared = ledger.intervention_comparison(&lot()).unwrap().unwrap();
    assert_eq!(compared.actual, Money::new(1_000_000, 5).unwrap());
    assert_eq!(compared.autonomous, Money::new(1_999_985, 5).unwrap());
    assert_eq!(
        compared.intervention_delta,
        Money::new(-999_985, 5).unwrap()
    );
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(1_000)));
}

#[test]
fn real_shadow_model_outcome_continues_original_inventory_with_exact_fees() {
    use stock_data::cost::KrCostModel;
    use stock_execution::fill_model::{
        FeeSchedule, FillContext, FillIntent, FillKind, FillModel, MarketPath, MarketPoint,
        RealisticFillModel, SessionPhase,
    };
    use stock_execution::order::TimeInForce;
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 10);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 10, 11_000, 20);
    let tape = MarketPath::new(vec![
        MarketPoint::new(
            100,
            None,
            None,
            SessionPhase::OpeningAuction,
            Some(money(12_000)),
            None,
            None,
        )
        .unwrap(),
    ])
    .unwrap();
    let context = FillContext::new(
        0,
        0,
        FeeSchedule::Kr(KrCostModel::default_2026().unwrap()),
        1_000,
        None,
    )
    .unwrap();
    let fill_intent =
        FillIntent::new(Side::Sell, FillKind::Market, qty(10), TimeInForce::Day, 0).unwrap();
    let result = RealisticFillModel
        .evaluate(&fill_intent, &tape, &context)
        .unwrap();
    assert_eq!(result.filled(), qty(10));
    ledger
        .continue_autonomous(
            &intent(3, Book::AutoLive, Actor::Auto, Side::Sell, 10),
            &result,
            &versions(),
            &evidence(),
        )
        .unwrap();
    let compared = ledger.intervention_comparison(&lot()).unwrap().unwrap();
    // 120000 minor-unit proceeds - 100000 entry - 10 entry fee - 258 exit fee.
    assert_eq!(compared.autonomous, Money::new(1_973_200_000, 7).unwrap());
    assert_eq!(
        compared.intervention_delta,
        Money::new(-976_200_000, 7).unwrap()
    );
    assert_eq!(ledger.actual_realized_pnl().unwrap(), Some(money(9_970)));
}

#[test]
fn continuation_requires_realistic_evidence_same_pin_and_monotone_order() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 10, 10_000, 0);
    trade(&mut ledger, 2, Actor::Human, Side::Sell, 10, 11_000, 0);
    let sell = intent(3, Book::AutoLive, Actor::Auto, Side::Sell, 5);
    let before = ledger.clone();
    let optimistic = FillOutcome::new(
        qty(5),
        vec![SimFill::new(100, qty(5), money(12_000), money(0)).unwrap()],
        Remainder::Filled,
        PrecisionTier::Quote,
        Arm::Ideal,
        vec![],
    )
    .unwrap();
    assert!(
        ledger
            .continue_autonomous(&sell, &optimistic, &versions(), &evidence())
            .is_err()
    );
    assert!(
        ledger
            .continue_autonomous(&sell, &outcome(5, 12_000, 0), &versions(), &[])
            .is_err()
    );
    assert!(
        ledger
            .continue_autonomous(
                &intent(3, Book::AutoLive, Actor::Human, Side::Sell, 5),
                &outcome(5, 12_000, 0),
                &versions(),
                &evidence()
            )
            .is_err()
    );
    assert_eq!(ledger, before);
    continuation(&mut ledger, 3, 5, 12_000, 0);
    let before = ledger.clone();
    assert!(
        ledger
            .continue_autonomous(
                &intent(4, Book::AutoLive, Actor::Auto, Side::Sell, 5),
                &outcome(5, 12_000, 0),
                &ModelVersions::new("changed", "cost.v1").unwrap(),
                &evidence()
            )
            .is_err()
    );
    assert!(
        ledger
            .continue_autonomous(
                &intent(2, Book::AutoLive, Actor::Auto, Side::Sell, 5),
                &outcome(5, 12_000, 0),
                &versions(),
                &evidence()
            )
            .is_err()
    );
    assert_eq!(ledger, before);
}

#[test]
fn overflow_on_human_scale_in_cannot_leave_a_phantom_fork() {
    let mut ledger = auto_book();
    trade(&mut ledger, 1, Actor::Auto, Side::Buy, 1, i64::MAX, 0);
    let before = ledger.clone();
    let row = fill(
        &mut allocator(&intent(2, Book::AutoLive, Actor::Human, Side::Buy, 1)),
        "overflow",
        1,
        1,
        0,
    );
    assert!(matches!(
        ledger.open_lot(&row, money(1)),
        Err(LotError::Overflow(_))
    ));
    assert_eq!(ledger, before);
}
