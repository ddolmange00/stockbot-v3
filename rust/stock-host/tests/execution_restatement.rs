//! The broker's statements on the runtime's ledger (generation 29, FIX-1025 A10; 정민님
//! 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"), through the public `HostService` seam: a
//! lot's book set to the broker's holding, the day's fees divided over the day's fills by
//! notional, and the free cash set to the broker's — each one row of `execution_restatements`,
//! the account's identity `opening + restated = cash + reserved + deployed + fee basis −
//! realized` kept, the lot's position revision still execd's fill count.

#[path = "support/world.rs"]
mod world;

use stock_domain::error::DomainError;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::sqlite::LeaseClock;
use stock_execution::{
    AccountKey, LotId, OrderEvent, OrderIntent, OrderRecord, PaperVenue, PaperVenueAuthority,
};
use stock_host::execution::kis_venue::PaperCostSchedule;
use stock_host::execution::{
    BrokerAdapter, BrokerBalanceFacts, BrokerCancelOutcome, BrokerOrderFilled, BrokerOrdersRead,
    BrokerResolution, BrokerSubmitOutcome, CrashPoint, Restatement, VenueDeny,
};
use stock_host::paper_restate;
use stock_position::{FillId, OrderId, Purpose, Side};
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
        unsettled_proceeds: None,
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

/// A paper venue that accepts every send under one broker order id and names no fill: the
/// order's shares reach the ledger only through the broker's own row of it.
struct AcceptingBroker(OrderId);

impl BrokerAdapter for AcceptingBroker {
    fn venue(&self) -> PaperVenue {
        PaperVenue::KisPaper
    }

    fn admit(&self, _order: &OrderIntent, _purpose: Purpose) -> Result<(), VenueDeny> {
        Ok(())
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({"tr_id": "VTTC0012U", "ORD_QTY": order.qty().raw().to_string()}))
    }

    fn submit(&mut self, _order: &OrderIntent, _now_ns: i64) -> BrokerSubmitOutcome {
        BrokerSubmitOutcome::Accepted {
            broker_order_id: self.0.clone(),
            msg_cd: "40600000".into(),
            broker_org_no: Some("00950".into()),
        }
    }

    fn cancel(&mut self, record: &OrderRecord, _now_ns: i64) -> BrokerCancelOutcome {
        BrokerCancelOutcome::Answered(vec![OrderEvent::CancelAck {
            cancelled_qty: record.remaining(),
        }])
    }
}

/// KR-PAPER-1 / US-PAPER-1 2026-10-22–27: a paper order only the broker's daily-order row
/// filled seals `FILLED` with every share unnamed (`unattributed_filled` = its cumulative,
/// nothing held). Those shares are on its lot — the unnamed step under its broker id — so an
/// answer after that row finds the pair settled with no today's-orders read at all (before
/// the fix the order held it unsettled for good, and no cash restatement was ever written);
/// an answer before the row still waits on the fill since. The account's cash then restates.
#[test]
fn a_sealed_order_only_a_broker_row_counted_does_not_hold_the_pair() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit_as(
            plan(
                "W01",
                "p-row",
                "lot-1",
                &kr(),
                Side::Buy,
                10,
                Purpose::Add,
                revision,
                0,
                10,
            ),
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    let broker_id = OrderId::new("kis-paper:20261022:0000032601").unwrap();
    let mut broker = AcceptingBroker(broker_id.clone());
    let mut preflight = ScriptAdapter::new(vec![Err("a paper order is never simulated".into())]);
    let authority = PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_KR, true, Some("owner"));
    let now = world.tick();
    world
        .execd()
        .drive_broker_execution(
            &id,
            &mut preflight,
            &mut broker,
            Some(&authority),
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");

    let before = world.tick().unix_ns;
    let now = world.tick();
    world
        .execd()
        .resolve_broker_row(
            &id,
            &BrokerResolution {
                broker_order_id: Some(broker_id),
                observed: OrderState::Filled,
                cumulative_filled: qty(10),
                avg_fill_price: Some(price(PRICE)),
                cancelled: Some(qty(0)),
                broker_org_no: Some("00950".into()),
                evidence: "daily-order row".into(),
            },
            now,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "FILLED");
    // Every share unnamed, nothing held, and all ten on the lot.
    let record: String = world
        .db(K::Runtime)
        .query_row(
            "SELECT record_json FROM execution_intents WHERE intent_id=?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    let record: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert_eq!(record["unattributed_filled"]["raw"].as_i64(), Some(10));
    assert_eq!(
        record["pending_attribution"].as_array().map_or(0, Vec::len),
        0
    );
    assert_eq!(world.local_qty(), 10);

    let unsettled = |world: &mut World, as_of: i64| {
        world
            .runtime()
            .instruments_unsettled_since(&kr(), &balance_at(as_of, None))
            .unwrap()
    };
    let after = world.tick().unix_ns;
    assert!(
        unsettled(&mut world, after).is_empty(),
        "unnamed shares on their lot hold nothing"
    );
    assert_eq!(
        unsettled(&mut world, before),
        std::collections::BTreeSet::from([instrument().as_str().to_owned()]),
        "an answer before the row may not count its shares"
    );

    let now = world.tick().unix_ns;
    let restated = world
        .runtime()
        .restate(
            ACCOUNT_KR,
            &[Restatement::Cash {
                cash: money(9_000_000),
            }],
            after,
            "VTTC8908R",
            now,
        )
        .unwrap();
    assert_eq!(restated.written, 1, "{restated:?}");
    assert_eq!(world.account(ACCOUNT_KR).cash, 9_000_000);
    assert!(identity_holds(&world));

    // Execd's broker-truth verdict reads the same order clean (10-27: the paper
    // execd held 154 such pairs DIVERGED_UNKNOWN with no cause), and a real
    // divergence states its cause.
    let truth = |world: &World| -> (String, String) {
        world
            .db(K::Execd)
            .query_row(
                "SELECT t.state, COALESCE((SELECT r.detail FROM execution_reconcile r \
                 WHERE r.account_id=t.account_id AND r.instrument_id=t.instrument_id \
                 AND r.order_id IS NULL ORDER BY r.opened_at_ns DESC, r.rowid DESC LIMIT 1), '') \
                 FROM execution_truth t WHERE t.account_id=?1 AND t.instrument_id=?2",
                [ACCOUNT_KR, instrument().as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };
    let mirror = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, mirror.clone());
    assert_eq!(truth(&world).0, "MATCHED", "{:?}", truth(&world));
    world.reconcile(ACCOUNT_KR, 9, mirror);
    let (state, detail) = truth(&world);
    assert_eq!(state, "DIVERGED_UNKNOWN");
    assert!(
        detail.contains("HOLDING_MISMATCH: the ledger's orders make 10, the broker shows 9"),
        "{detail}"
    );
}

/// A wall clock stopped at one instant (`stockctl paper restate-fill` claims the lease at it).
struct At(i64);

impl LeaseClock for At {
    fn now_ns(&self) -> Result<i64, DomainError> {
        Ok(self.0)
    }
}

/// KR-PAPER-1 2026-10-22·23 (정민님 2026-10-28 13:0x 승인): `stockctl paper restate-fill` gives an
/// unnamed step — shares only the broker's daily-order row counted, so no `Fill` event names
/// them — the fee table's fee in place of the plan's fee budget it was booked with. The step's
/// instant is the broker row's (`unnamed_step_instants`) instead of a refusal for want of a
/// `Fill` event: one `LOT_FEE` row 50 → 2 at the price as booked (no `FILL_PRICE`); the lot still
/// holds the shares, so its entry fee basis and the cash move by 48 and the realized P&L does
/// not; the identity holds; a second run is `UNCHANGED` and writes nothing.
#[test]
fn restate_fill_takes_an_unnamed_steps_fee_at_its_broker_rows_instant() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit_as(
            plan(
                "W01",
                "p-step",
                "lot-1",
                &kr(),
                Side::Buy,
                10,
                Purpose::Add,
                revision,
                0,
                10,
            ),
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    let broker_id = OrderId::new("kis-paper:20261022:0000032601").unwrap();
    let mut broker = AcceptingBroker(broker_id.clone());
    let mut preflight = ScriptAdapter::new(vec![Err("a paper order is never simulated".into())]);
    let authority = PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_KR, true, Some("owner"));
    let now = world.tick();
    world
        .execd()
        .drive_broker_execution(
            &id,
            &mut preflight,
            &mut broker,
            Some(&authority),
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    let now = world.tick();
    world
        .execd()
        .resolve_broker_row(
            &id,
            &BrokerResolution {
                broker_order_id: Some(broker_id),
                observed: OrderState::Filled,
                cumulative_filled: qty(10),
                avg_fill_price: Some(price(PRICE)),
                cancelled: Some(qty(0)),
                broker_org_no: Some("00950".into()),
                evidence: "daily-order row".into(),
            },
            now,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "FILLED");

    // The step as the live ones are booked: the plan's budget for a fee, the row's average.
    let step = "unnamed:kis-paper:20261022:0000032601:10";
    let (booked_fee, booked_price): (i64, i64) = world
        .db(K::Runtime)
        .query_row(
            "SELECT json_extract(allocator_json, '$.fills[0].fee.raw'), price_raw \
             FROM execution_lot_events WHERE account_id=?1 AND fill_id=?2",
            [ACCOUNT_KR, step],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((booked_fee, booked_price), (FEE, PRICE));
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_events WHERE json_type(event_json, '$.event.Fill') \
             IS NOT NULL"
        ),
        0,
        "no Fill event names the step"
    );
    let before = world.account(ACCOUNT_KR);

    // The platform stopped, as the install's step o runs it.
    let now = world.tick();
    let mut runtime = world.runtime.take().unwrap();
    runtime.release_offline(now).unwrap();
    drop(runtime);
    let fee = PaperCostSchedule::kis_contest_2026("2026-10-12")
        .unwrap()
        .fill_fee(Side::Buy, price(PRICE), qty(10), 0)
        .unwrap();
    assert_eq!(fee.raw(), 2, "10 × 1,000 × 0.0140527 %, rounded up");
    let file = world.dir.0.join("restate-step.json");
    std::fs::write(
        &file,
        serde_json::json!({"schema": paper_restate::RESTATE_SCHEMA, "fills": [{
            "account_id": ACCOUNT_KR, "instrument_id": instrument().as_str(), "fill_id": step,
            "price": PRICE.to_string(), "fee": fee.raw().to_string(),
            "source": "test: the fee table's fee of an unnamed step"}]})
        .to_string(),
    )
    .unwrap();
    let at = world.tick().unix_ns;
    let report = paper_restate::restate_fill(&world.dir.0, &file, false, &At(at)).unwrap();
    assert_eq!(report.fills.len(), 1);
    let done = &report.fills[0];
    assert_eq!(done.outcome, "RESTATED", "{done:?}");
    assert_eq!(
        (done.price_before.as_str(), done.price_after.as_str()),
        ("1000", "1000")
    );
    assert_eq!(done.realized_change, "0", "{done:?}");
    assert!(done.closes.is_empty(), "{done:?}");
    let rows: Vec<(String, String, i64, i64)> = world
        .db(K::Runtime)
        .prepare(
            "SELECT kind, fill_id, before_raw, after_raw FROM execution_restatements \
             WHERE kind IN ('LOT_FEE', 'FILL_PRICE') ORDER BY restatement_seq",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(rows, vec![("LOT_FEE".to_owned(), step.to_owned(), FEE, 2)]);
    let after = world.account(ACCOUNT_KR);
    assert_eq!(after.cash, before.cash + FEE - 2);
    assert_eq!(after.open_fee_basis, before.open_fee_basis - FEE + 2);
    assert_eq!(after.realized_pnl, before.realized_pnl);
    assert!(identity_holds(&world));

    // Again (an install resumed): nothing to do.
    let at = world.tick().unix_ns;
    let again = paper_restate::restate_fill(&world.dir.0, &file, false, &At(at)).unwrap();
    assert_eq!(again.fills[0].outcome, "UNCHANGED", "{:?}", again.fills);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_restatements"),
        1
    );
}

// ── an unnamed step books the fee table's fee (owner 2026-10-28) ────────────────────────────────

/// Shares `account` holds by the runtime's lots.
fn held(world: &World, account: &str) -> i64 {
    world
        .db(K::Runtime)
        .query_row(
            "SELECT COALESCE(sum(qty_raw),0) FROM open_positions WHERE account_id=?1",
            [account],
            |r| r.get(0),
        )
        .unwrap()
}

/// A paper order of 10 `lot-1` shares on `account`, `side`, that only the broker's daily-order
/// row fills (`FILLED` 10 @ `PRICE`, under broker order `order`): returns the unnamed step's
/// fee and price as the runtime's lot event booked them, and the fee its `allocator_json` on
/// execd's file states.
fn row_filled(
    world: &mut World,
    account: &AccountKey,
    intent: &str,
    side: Side,
    purpose: Purpose,
    order: &str,
) -> (i64, i64, i64) {
    let held_now = held(world, account.account_id());
    let mirror = world.mirror();
    world.reconcile(account.account_id(), held_now, mirror);
    let revision = world.account_revision(account.account_id());
    let id = world
        .submit_as(
            plan(
                "W01", intent, "lot-1", account, side, 10, purpose, revision, 0, 10,
            ),
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    let broker_id = OrderId::new(order).unwrap();
    let mut broker = AcceptingBroker(broker_id.clone());
    let mut preflight = ScriptAdapter::new(vec![Err("a paper order is never simulated".into())]);
    let authority = PaperVenueAuthority::new(
        PaperVenue::KisPaper,
        account.account_id(),
        true,
        Some("owner"),
    );
    let now = world.tick();
    world
        .execd()
        .drive_broker_execution(
            &id,
            &mut preflight,
            &mut broker,
            Some(&authority),
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    let now = world.tick();
    world
        .execd()
        .resolve_broker_row(
            &id,
            &BrokerResolution {
                broker_order_id: Some(broker_id),
                observed: OrderState::Filled,
                cumulative_filled: qty(10),
                avg_fill_price: Some(price(PRICE)),
                cancelled: Some(qty(0)),
                broker_org_no: Some("00950".into()),
                evidence: "daily-order row".into(),
            },
            now,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "FILLED");
    let step = format!("unnamed:{order}:10");
    let (fee, step_price): (i64, i64) = world
        .db(K::Runtime)
        .query_row(
            "SELECT json_extract(allocator_json, '$.fills[0].fee.raw'), price_raw \
             FROM execution_lot_events WHERE account_id=?1 AND fill_id=?2",
            [account.account_id(), step.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let execd_fee: i64 = world
        .db(K::Execd)
        .query_row(
            "SELECT json_extract(f.value, '$.fee.raw') FROM execution_intents i, \
             json_each(i.allocator_json, '$.fills') f \
             WHERE i.intent_id=?1 AND json_extract(f.value, '$.fill_id')=?2",
            [id.as_str(), step.as_str()],
            |r| r.get(0),
        )
        .unwrap();
    (fee, step_price, execd_fee)
}

/// `account`'s round trip — bought and sold 10 @ `PRICE`, each order filled only by the
/// broker's daily-order row — with the runtime declaring `costs` for the account: the handoffs
/// carry the schedule, and each unnamed step books the schedule's fee of its shares at its
/// price on both files (KR the 0.20 % sell tax, US the SEC fee and TAF on the sell), not the
/// plan's fee budget (`FEE` both ways; a sell plan's is 0 live). The lot closes with realized
/// = −(buy fee + sell fee), no fee basis left, and the account conserved.
fn unnamed_round_trip_books_the_schedules_fees(
    account: AccountKey,
    costs: PaperCostSchedule,
    buy_order: &str,
    sell_order: &str,
) -> (i64, i64) {
    let mut world = World::new();
    world.initialize(&account);
    world
        .runtime()
        .declare_account_fees([(account.account_id().to_owned(), costs.schedule().clone())]);
    let want = |side| {
        costs
            .fill_fee(side, price(PRICE), qty(10), 0)
            .unwrap()
            .raw()
    };
    let (buy_fee, buy_price, buy_execd) = row_filled(
        &mut world,
        &account,
        "p-buy",
        Side::Buy,
        Purpose::Add,
        buy_order,
    );
    assert_eq!(buy_price, PRICE);
    assert_eq!(buy_fee, want(Side::Buy), "the buy step");
    assert_eq!(buy_execd, buy_fee, "execd's file counts the step alike");
    assert_ne!(buy_fee, FEE, "not the plan's budget");
    let handoff: String = world
        .db(K::Runtime)
        .query_row(
            "SELECT json_extract(request_json, '$.fees.market') FROM execution_intents \
             WHERE intent_id LIKE 'p-buy%'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        handoff,
        account.market().code(),
        "the handoff carries the schedule"
    );
    let (sell_fee, sell_price, sell_execd) = row_filled(
        &mut world,
        &account,
        "p-sell",
        Side::Sell,
        Purpose::Exit,
        sell_order,
    );
    assert_eq!(sell_price, PRICE);
    assert_eq!(sell_fee, want(Side::Sell), "the sell step");
    assert_eq!(sell_execd, sell_fee);
    let closed = world.account(account.account_id());
    assert_eq!(held(&world, account.account_id()), 0);
    assert_eq!(closed.realized_pnl, -(buy_fee + sell_fee), "{closed:?}");
    assert_eq!(closed.open_fee_basis, 0, "{closed:?}");
    assert_eq!(closed.accrued_fee, buy_fee + sell_fee, "{closed:?}");
    assert!(closed.conserved(), "{closed:?}");
    (buy_fee, sell_fee)
}

/// KR: 10 × 1,000 bought — 0.0140527 % = 1.41 → 2; sold — + 0.20 % tax = 21.41 → 22.
#[test]
fn a_kr_unnamed_step_books_the_contest_tables_fee_buy_and_sell() {
    let fees = unnamed_round_trip_books_the_schedules_fees(
        kr(),
        PaperCostSchedule::kis_contest_2026("2026-10-12").unwrap(),
        "kis-paper:20261022:0000032601",
        "kis-paper:20261022:0000032602",
    );
    assert_eq!(fees, (2, 22));
}

/// US: 10 × 1,000 bought — 0.25 % = 25; sold — 25 + SEC 0.206 + TAF 0.00195 → 26.
#[test]
fn a_us_unnamed_step_books_the_us_paper_tables_fee_buy_and_sell() {
    let fees = unnamed_round_trip_books_the_schedules_fees(
        us(),
        PaperCostSchedule::kis_paper_us_2026("2026-10-21").unwrap(),
        "kis-paper:20261022:0000032611",
        "kis-paper:20261022:0000032612",
    );
    assert_eq!(fees, (25, 26));
}

/// A named fill keeps the fee its venue stated (`FEE`) with the schedule declared: only an
/// unnamed step — which no venue fee comes with — is charged the schedule.
#[test]
fn a_named_fill_keeps_its_venues_fee_with_the_schedule_declared() {
    let mut world = World::new();
    world.initialize(&kr());
    let costs = PaperCostSchedule::kis_contest_2026("2026-10-12").unwrap();
    world
        .runtime()
        .declare_account_fees([(ACCOUNT_KR.to_owned(), costs.schedule().clone())]);
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let fee: i64 = world
        .db(K::Runtime)
        .query_row(
            "SELECT json_extract(allocator_json, '$.fills[0].fee.raw') FROM execution_lot_events \
             WHERE account_id=?1 AND fill_id='F-IN'",
            [ACCOUNT_KR],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(fee, FEE);
    let open = world.account(ACCOUNT_KR);
    assert_eq!(open.cash, OPENING - 10 * PRICE - FEE, "{open:?}");
    assert!(open.conserved(), "{open:?}");
}
