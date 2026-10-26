//! The broker's statements on the runtime's ledger (generation 29, FIX-1025 A10; 정민님
//! 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"), through the public `HostService` seam: a
//! lot's book set to the broker's holding, the day's fees divided over the day's fills by
//! notional, and the free cash set to the broker's — each one row of `execution_restatements`,
//! the account's identity `opening + restated = cash + reserved + deployed + fee basis −
//! realized` kept, the lot's position revision still execd's fill count.

#[path = "support/world.rs"]
mod world;

use stock_execution::{LotId, OrderEvent};
use stock_host::execution::{BrokerBalanceFacts, BrokerOrderFilled, BrokerOrdersRead, Restatement};
use stock_position::{FillId, Purpose, Side};
use stock_runtime::lifecycle::ServiceKind as K;
use world::*;

/// `opening + restated == cash + reserved + deployed + fee basis − realized`, read from the row.
fn identity_holds(world: &World) -> bool {
    let (opening, restated, cash, reserved, deployed, fee_basis, realized): (
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
        i64,
    ) = world
        .db(K::Runtime)
        .query_row(
            "SELECT opening_raw,restated_raw,cash_raw,reserved_raw,deployed_raw,\
             open_fee_basis_raw,realized_pnl_raw FROM execution_accounts WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                ))
            },
        )
        .unwrap();
    opening + restated == cash + reserved + deployed + fee_basis - realized
}

fn restated_raw(world: &World) -> i64 {
    world
        .db(K::Runtime)
        .query_row(
            "SELECT restated_raw FROM execution_accounts WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| r.get(0),
        )
        .unwrap()
}

/// 10 shares of `lot-1` bought in two fills, F-1 4 and F-2 6, at `PRICE`, fees 20 and 30.
fn bought(world: &mut World) {
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-buy",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![
        OrderEvent::Ack,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(4),
            price: price(PRICE),
            fee: money(20),
        },
        OrderEvent::Fill {
            fill_id: FillId::new("F-2").unwrap(),
            qty: qty(6),
            price: price(PRICE),
            fee: money(30),
        },
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.local_qty(), 10);
    assert!(identity_holds(world));
}

fn lot_book(qty_raw: i64, cost: i64) -> Restatement {
    Restatement::LotBook {
        instrument: instrument(),
        lot_id: LotId::new("lot-1").unwrap(),
        qty: qty(qty_raw),
        cost_basis: money(cost),
    }
}

/// The broker holds 12 for 12,600: the lot takes them (avg 1,050), the position row moves with
/// `state_revision` + 1, the cost change is the identity's restated term (no cash moves), the
/// lot's position revision stays execd's fill count, and the same statement again writes
/// nothing.
#[test]
fn a_broker_holding_restates_the_lot_book_and_keeps_the_identity() {
    let mut world = World::new();
    bought(&mut world);
    let before = world.account(ACCOUNT_KR);
    let revision_before: i64 = world
        .db(K::Runtime)
        .query_row(
            "SELECT state_revision FROM open_positions WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| r.get(0),
        )
        .unwrap();
    let fills_before = world.runtime().open_lots(&kr()).unwrap()[0].position_revision;
    let now = world.tick().unix_ns;
    let restated = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[lot_book(12, 12_600)],
            now - 1,
            "VTTC8434R",
            now,
        )
        .unwrap();
    assert_eq!(restated.written, 1, "{restated:?}");
    assert_eq!(world.local_qty(), 12);
    let (avg, revision): (i64, i64) = world
        .db(K::Runtime)
        .query_row(
            "SELECT avg_price_raw, state_revision FROM open_positions WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(avg, 1_050);
    assert_eq!(revision, revision_before + 1);
    let lots = world.runtime().open_lots(&kr()).unwrap();
    assert_eq!(lots[0].qty, qty(12));
    assert_eq!(lots[0].cost_basis, money(12_600));
    assert_eq!(
        lots[0].position_revision, fills_before,
        "execd's lot revision counts fills, not restatements"
    );
    let after = world.account(ACCOUNT_KR);
    assert_eq!(after.cash, before.cash, "a restated lot moves no cash");
    assert_eq!(after.deployed, before.deployed + 12_600 - 10 * PRICE);
    assert_eq!(restated_raw(&world), 12_600 - 10 * PRICE);
    assert!(identity_holds(&world));
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_restatements WHERE kind='LOT_BOOK' \
             AND qty_before=10 AND qty_after=12 AND before_raw=10000 AND after_raw=12600"
        ),
        1
    );

    let now = world.tick().unix_ns;
    let again = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[lot_book(12, 12_600)],
            now - 1,
            "VTTC8434R",
            now,
        )
        .unwrap();
    assert_eq!((again.written, again.unchanged), (0, 1));
    // A restart rebuilds the same book from the journal and the restatement.
    world.restart_runtime();
    let lots = world.runtime().open_lots(&kr()).unwrap();
    assert_eq!((lots[0].qty, lots[0].cost_basis), (qty(12), money(12_600)));
    assert!(identity_holds(&world));
}

/// The broker's 1,001 of fees and tax for the day goes over F-1 (4 shares) and F-2 (6 shares)
/// by notional, largest remainder: 400 and 601. Each is a `LOT_FEE` row, the fees leave the
/// ledger's cash (the entry fee basis takes them on the open lot), and the identity holds.
#[test]
fn the_days_fees_divide_over_the_days_fills_by_notional() {
    let mut world = World::new();
    bought(&mut world);
    let before = world.account(ACCOUNT_KR);
    let now = world.tick().unix_ns;
    let restated = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::DayFees {
                from_ns: 0,
                fees: money(1_001),
            }],
            now - 1,
            "VTTC8434R",
            now,
        )
        .unwrap();
    assert_eq!(restated.written, 2, "{restated:?}");
    let fees: Vec<(String, i64, i64)> = {
        let db = world.db(K::Runtime);
        let mut stmt = db
            .prepare(
                "SELECT fill_id, before_raw, after_raw FROM execution_restatements \
                 WHERE kind='LOT_FEE' ORDER BY fill_id",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(
        fees,
        vec![("F-1".to_owned(), 20, 400), ("F-2".to_owned(), 30, 601)]
    );
    let after = world.account(ACCOUNT_KR);
    assert_eq!(after.open_fee_basis, before.open_fee_basis + 1_001 - 50);
    assert_eq!(after.cash, before.cash - (1_001 - 50));
    assert_eq!(restated_raw(&world), 0, "a fee is no restated term");
    assert!(identity_holds(&world));

    // The same total again changes nothing.
    let now = world.tick().unix_ns;
    let again = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::DayFees {
                from_ns: 0,
                fees: money(1_001),
            }],
            now - 1,
            "VTTC8434R",
            now,
        )
        .unwrap();
    assert_eq!((again.written, again.unchanged), (0, 2));
    world.restart_runtime();
    assert_eq!(
        world.account(ACCOUNT_KR).open_fee_basis,
        after.open_fee_basis
    );
    assert!(identity_holds(&world));
}

/// An answer older than a fill waits: its total cannot hold that fill's fee yet.
#[test]
fn the_days_fees_wait_for_an_answer_after_the_last_fill() {
    let mut world = World::new();
    let start = world.now().unix_ns;
    bought(&mut world);
    let now = world.tick().unix_ns;
    let restated = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::DayFees {
                from_ns: 0,
                fees: money(1_001),
            }],
            start,
            "VTTC8434R",
            now,
        )
        .unwrap();
    assert_eq!((restated.written, restated.waited), (0, 1), "{restated:?}");
}

/// The broker's free cash of 9,000,000 becomes the ledger's (a `CASH` row, the change the
/// identity's restated term); the same answer again, or an older one, waits; an answer older
/// than an event of the account waits too.
#[test]
fn the_cash_restates_once_per_answer_and_never_over_a_later_move() {
    let mut world = World::new();
    let start = world.now().unix_ns;
    bought(&mut world);
    let before = world.account(ACCOUNT_KR);
    let now = world.tick().unix_ns;
    let cash = Restatement::Cash {
        cash: money(9_000_000),
    };
    let restated = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            std::slice::from_ref(&cash),
            now - 1,
            "VTTC8908R",
            now,
        )
        .unwrap();
    assert_eq!(restated.written, 1, "{restated:?}");
    let after = world.account(ACCOUNT_KR);
    assert_eq!(after.cash, 9_000_000);
    assert_eq!(after.deployed, before.deployed);
    assert_eq!(restated_raw(&world), 9_000_000 - before.cash);
    assert!(identity_holds(&world));

    let later = world.tick().unix_ns;
    let again = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::Cash {
                cash: money(8_000_000),
            }],
            now - 1,
            "VTTC8908R",
            later,
        )
        .unwrap();
    assert_eq!((again.written, again.waited), (0, 1), "the same answer");

    let stale = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::Cash {
                cash: money(8_000_000),
            }],
            start,
            "VTTC8908R",
            later,
        )
        .unwrap();
    assert_eq!((stale.written, stale.waited), (0, 1), "an older answer");
    assert_eq!(world.account(ACCOUNT_KR).cash, 9_000_000);
    world.restart_runtime();
    assert_eq!(world.account(ACCOUNT_KR).cash, 9_000_000);
    assert!(identity_holds(&world));
}

/// An answer older than the account's last event waits even when no cash row was written yet.
#[test]
fn the_cash_waits_for_an_answer_after_the_accounts_last_event() {
    let mut world = World::new();
    let start = world.now().unix_ns;
    bought(&mut world);
    let now = world.tick().unix_ns;
    let restated = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::Cash {
                cash: money(9_000_000),
            }],
            start,
            "VTTC8908R",
            now,
        )
        .unwrap();
    assert_eq!((restated.written, restated.waited), (0, 1), "{restated:?}");
}

fn balance_at(as_of_ns: i64, orders_read: Option<BrokerOrdersRead>) -> BrokerBalanceFacts {
    BrokerBalanceFacts {
        source_tr: "VTTC8434R".to_owned(),
        as_of_ns,
        held_instruments: Some(0),
        total_eval: None,
        fees_today: None,
        buy_amount_today: None,
        sell_amount_today: None,
        unfilled_buy_amount: None,
        account_totals: std::collections::BTreeMap::new(),
        holdings: Vec::new(),
        active_after: Vec::new(),
        orders_read,
    }
}

/// Lead 2026-10-25: a working order alone moves no holding. A resting buy nothing filled is
/// settled when a today's-orders read at or after the balance states the cumulative this file
/// holds (0); without such a read — or with one older than the balance, or one that counts a
/// fill this file does not hold — its pair is not settled.
#[test]
fn a_resting_leg_the_brokers_count_confirms_does_not_hold_the_pair() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-rest",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::new(vec![Ok(vec![OrderEvent::Ack])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let as_of = world.tick().unix_ns;
    let read = |at: i64, filled: i64| BrokerOrdersRead {
        as_of_ns: at,
        filled: vec![BrokerOrderFilled {
            intent_id: id.clone(),
            instrument_id: instrument().as_str().to_owned(),
            filled_qty: filled,
        }],
    };
    let unsettled = |world: &mut World, facts: BrokerBalanceFacts| {
        world
            .runtime()
            .instruments_unsettled_since(&kr(), &facts)
            .unwrap()
    };
    assert!(
        unsettled(&mut world, balance_at(as_of, Some(read(as_of + 1, 0)))).is_empty(),
        "a resting leg the broker counts at 0 holds nothing"
    );
    let pair = std::collections::BTreeSet::from([instrument().as_str().to_owned()]);
    assert_eq!(
        unsettled(&mut world, balance_at(as_of, None)),
        pair,
        "no orders read"
    );
    assert_eq!(
        unsettled(&mut world, balance_at(as_of, Some(read(as_of - 1, 0)))),
        pair,
        "an orders read older than the balance"
    );
    assert_eq!(
        unsettled(&mut world, balance_at(as_of, Some(read(as_of + 1, 3)))),
        pair,
        "the broker counts a fill this file does not hold"
    );
}
