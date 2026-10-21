//! Durable execution composition — the eight Acceptance invariants of
//! `plan/impl/IMP-40-LIFECYCLE.md`, exercised through the public `HostService`
//! seam only.
//!
//! The two-process world (`support/world.rs`) is shared with `runner_seam.rs`:
//! the runtime and execd are in-process `HostService` instances over one
//! directory, frames move between them exactly as the transport would, and the
//! broker's answers are scripted data.

#[path = "support/world.rs"]
mod world;

use std::collections::BTreeMap;

use rusqlite::Connection;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::quality::Quality;
use stock_execution::{AccountKey, OrderEvent};
use stock_host::clock_sync::ClockSyncPolicy;
use stock_host::execution::{CrashPoint, ObservationScope, ObservedFill, ObservedOrder};
use stock_host::service::{ClockSyncStatus, HostService, Request};
use stock_position::{FillId, KillState, Purpose, Side};
use stock_runtime::human::{HumanHandoff, PositionControl};
use stock_runtime::lifecycle::ServiceKind as K;
use stock_surface::{AccountId, CommandId};
use world::*;

// ── 1. conservation ─────────────────────────────────────────────────────────

#[test]
fn reserve_fill_and_release_conserve_account_capital_end_to_end() {
    let mut world = World::new();
    world.initialize(&kr());
    let opening = world.account(ACCOUNT_KR);
    assert_eq!(opening.cash, OPENING);
    assert!(opening.conserved());

    let mut adapter = ScriptAdapter::filling("F-1");
    let intent = world.buy("W01", "i-buy-1", "lot-1", 10, &mut adapter, 10);
    assert_eq!(adapter.payloads, 1);

    let after = world.account(ACCOUNT_KR);
    assert!(after.conserved(), "{after:?}");
    // Ten shares at 1_000 with a 50 fee budget: the deployed cost basis and the
    // accrued fee are exactly what left cash, and nothing stays reserved.
    assert_eq!(after.deployed, 10 * PRICE);
    assert_eq!(after.open_fee_basis, FEE);
    assert_eq!(after.accrued_fee, FEE);
    assert_eq!(after.reserved, 0);
    assert_eq!(after.cash, OPENING - 10 * PRICE - FEE);

    let state: String = world
        .db(K::Execd)
        .query_row(
            "SELECT state FROM orders WHERE order_id=?1",
            [&intent],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "FILLED");
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM capital_reservations WHERE state NOT IN \
             ('REJECT','COMMITTED','RELEASED','EXPIRED')"
        ),
        0
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM pending_buys"),
        0
    );
}

// ── 2. duplicate order 0 ────────────────────────────────────────────────────

#[test]
fn a_repeated_intent_and_a_replayed_frame_never_become_a_second_order() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let request = plan(
        "W01",
        "i-dup",
        "lot-1",
        &kr(),
        Side::Buy,
        10,
        Purpose::Add,
        revision,
        0,
        10,
    );

    let first = world.submit(request.clone()).unwrap();
    let reserved = world.account(ACCOUNT_KR).reserved;
    assert_eq!(reserved, 10 * PRICE + FEE);
    // The same intent submitted again is the same durable request, not a second
    // reservation and not a second outbox frame.
    let second = world.submit(request).unwrap();
    assert_eq!(first, second);
    assert_eq!(world.account(ACCOUNT_KR).reserved, reserved);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_intents"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM capital_reservations"),
        1
    );

    let now = world.tick();
    let frames = world.runtime().replay(now).unwrap();
    assert_eq!(frames.len(), 1);
    let frame = frames[0].clone();
    let ack = world
        .execd()
        .receive_frame(frame.clone(), now)
        .unwrap()
        .unwrap();
    // An ack-loss retry of the very same frame must not admit the intent twice.
    world.execd().receive_frame(frame, now).unwrap();
    world.runtime().receive_frame(ack, now).unwrap();
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM orders"), 1);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM idempotency_keys WHERE scope='ORDER'"
        ),
        1
    );

    // Reusing the intent id for different facts is refused, not merged.
    let conflicting = plan(
        "W01",
        "i-dup",
        "lot-1",
        &kr(),
        Side::Buy,
        11,
        Purpose::Add,
        revision,
        0,
        10,
    );
    assert!(world.submit(conflicting).is_err());
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        1
    );
}

// ── 3. duplicate fill accounting 0 ──────────────────────────────────────────

#[test]
fn a_replayed_broker_fill_moves_nothing_and_a_contradicting_one_is_refused() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-fill",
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
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();

    let after_first = world.account(ACCOUNT_KR);
    assert_eq!(after_first.deployed, 4 * PRICE);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_events"),
        1
    );

    // Same fill id, same facts, a different event id: one accounting.
    let now = world.tick();
    world
        .execd()
        .intake_execution(
            "replayed-fill",
            &id,
            OrderEvent::Fill {
                fill_id: FillId::new("F-1").unwrap(),
                qty: qty(4),
                price: price(PRICE),
                fee: money(20),
            },
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.account(ACCOUNT_KR), after_first);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_lot_events"),
        1
    );
    assert_eq!(world.local_qty(), 4);

    // Same fill id, different facts: refused outright, with the durable fill
    // untouched. A fill identity that contradicts the ledger is not a retry.
    let now = world.tick();
    let conflict = world.execd().intake_execution(
        "conflicting-fill",
        &id,
        OrderEvent::Fill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(9),
            price: price(PRICE),
            fee: money(20),
        },
        now,
        CrashPoint::None,
    );
    assert!(conflict.is_err());
    assert!(world.execd().snapshot().fenced);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(
        world.count(K::Execd, "SELECT sum(qty_raw) FROM fills"),
        4,
        "the stored fill facts must stay the ones the broker first reported"
    );
    assert_eq!(world.account(ACCOUNT_KR), after_first);
}

// ── 4. restart continuous semantics ─────────────────────────────────────────

/// Drives one BUY to convergence with `fault` injected, restarting whichever
/// process the injection killed, and returns the economic projection.
fn converge(fault: CrashPoint) -> (bool, BTreeMap<String, String>) {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    // One request, retried verbatim. A retry that rebuilt the plan against the
    // revision it finds after the crash would be a *different* durable request,
    // and the receipt guard refuses that rather than reserving twice.
    let request = plan(
        "W01",
        "i-crash",
        "lot-1",
        &kr(),
        Side::Buy,
        10,
        Purpose::Add,
        world.account_revision(ACCOUNT_KR),
        0,
        10,
    );
    let now = world.tick();
    let submitted =
        world
            .runtime()
            .submit_execution_plan(request.clone(), ExecutionMode::Shadow, now, fault);
    let mut crashed = submitted.is_err();
    if submitted.is_err() {
        // A rolled-back admission leaves no reservation and no handoff, and a
        // restarted runtime must re-establish broker truth before new risk.
        world.restart_runtime();
        world.reconcile(ACCOUNT_KR, 0, Vec::new());
        let now = world.tick();
        world
            .runtime()
            .submit_execution_plan(request, ExecutionMode::Shadow, now, CrashPoint::None)
            .unwrap();
    }
    world.pump();

    let mut adapter = ScriptAdapter::filling("F-1");
    let now = world.tick();
    if world
        .execd()
        .drive_execution("i-crash", &mut adapter, now, fault)
        .is_err()
    {
        crashed = true;
        world.restart_execd();
        let now = world.tick();
        // Never a blind re-fire: a restarted order at an unresolved adapter
        // boundary only leaves UNKNOWN_RECOVERY through reconciliation.
        world
            .execd()
            .drive_execution("i-crash", &mut adapter, now, CrashPoint::None)
            .unwrap();
    }
    world.pump();

    // Broker truth: one order, received once, filled once.
    let observed = ObservedOrder {
        intent_id: "i-crash".into(),
        broker_order_id: world.broker_order_id("i-crash"),
        state: OrderState::Filled,
        cumulative_filled: qty(10),
        cancelled: qty(0),
        avg_fill_price: Some(price(PRICE)),
        fills: vec![ObservedFill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        }],
    };
    world.reconcile(ACCOUNT_KR, 10, vec![observed]);

    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{fault:?}: {account:?}");
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM orders"),
        1,
        "{fault:?}"
    );
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM fills"),
        1,
        "{fault:?}"
    );
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM execution_would_submits"),
        1,
        "{fault:?}"
    );
    assert_eq!(world.local_qty(), 10, "{fault:?}");
    // A listing that names its fills books them named, each at its own price,
    // never as an unnamed step (`DurableExecution::name_observed_fills`): the
    // venue counts one lot revision per fill, and so must the lot journal.
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_lot_events WHERE fill_id LIKE 'unnamed:%'"
        ),
        0,
        "{fault:?}"
    );
    let projection = world.projection();
    // The comparison below is only worth making if the projection is populated.
    assert!(projection["positions"].contains("lot-1"), "{fault:?}");
    assert!(projection["fills"].contains("F-1"), "{fault:?}");
    assert!(projection["orders"].contains("FILLED"), "{fault:?}");
    (crashed, projection)
}

#[test]
fn a_crash_at_every_injected_boundary_replays_into_the_same_book() {
    let (crashed, baseline) = converge(CrashPoint::None);
    assert!(!crashed, "the uninjected run must not fault");
    for fault in [
        CrashPoint::BeforeCommit,
        CrashPoint::AfterReservation,
        CrashPoint::AfterIntent,
        CrashPoint::BeforeAdapter,
        CrashPoint::AfterAdapter,
        CrashPoint::AfterEvent,
    ] {
        let (crashed, projection) = converge(fault);
        assert!(crashed, "{fault:?} never fired");
        assert_eq!(projection, baseline, "{fault:?} diverged from a clean run");
    }
}

// ── 5. position pin stable ──────────────────────────────────────────────────

#[test]
fn a_lots_pin_survives_partial_fills_and_a_restart_of_both_processes() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-pin",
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
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let first = world.pins();
    assert_eq!(first.len(), 1);
    assert!(first[0].contains("W01"), "{first:?}");

    world.restart_runtime();
    world.restart_execd();
    world.intake(
        &id,
        "second-fill",
        OrderEvent::Fill {
            fill_id: FillId::new("F-2").unwrap(),
            qty: qty(6),
            price: price(PRICE + 100),
            fee: money(30),
        },
    );

    assert_eq!(world.local_qty(), 10);
    // Quantity and average cost move; the eight pin axes do not.
    assert_eq!(world.pins(), first);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM strategy_instance_ownership \
             WHERE management_owner_strategy='W01'"
        ),
        1
    );
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
}

// ── 6. KR/US account cross-reference 0 ──────────────────────────────────────

#[test]
fn a_kr_intent_can_never_touch_the_us_accounts_capital() {
    let mut world = World::new();
    world.initialize(&kr());
    world.initialize(&us());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let before = world.account(ACCOUNT_US);
    let revision = world.account_revision(ACCOUNT_KR);

    // The US account id carried on a KR-market key: durable admission reads the
    // row the id names and refuses the scope instead of reserving there.
    let foreign = AccountKey::new(ACCOUNT_US, MarketId::Kr).unwrap();
    let error = world
        .submit(plan(
            "W01",
            "i-cross",
            "lot-1",
            &foreign,
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("capital account scope, scale or revision mismatch"),
        "{error}"
    );
    assert_eq!(world.account(ACCOUNT_US), before);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM capital_reservations WHERE account_id='US-ACCT-1'"
        ),
        0
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        0
    );
    assert!(world.account(ACCOUNT_KR).conserved());

    // The same fence catches a stale account revision.
    world.restart_runtime();
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let stale = world.account_revision(ACCOUNT_KR) + 1;
    let error = world
        .submit(plan(
            "W01",
            "i-stale-rev",
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            stale,
            0,
            10,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("capital account scope, scale or revision mismatch"),
        "{error}"
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM open_orders"),
        0
    );
}

// ── 7. broker write import in runtime 0 ─────────────────────────────────────

#[test]
fn neither_service_consumes_the_other_sides_execution_messages() {
    // A donor pair produces real, committed frames of each class; each frame is
    // then offered to the service that must never consume it.
    let mut donor = World::new();
    donor.initialize(&kr());
    donor.reconcile(ACCOUNT_KR, 0, Vec::new());
    let now = donor.tick();
    donor
        .runtime()
        .request(
            Request::Reconcile {
                request_id: "donor-request".into(),
            },
            now,
        )
        .unwrap();
    let revision = donor.account_revision(ACCOUNT_KR);
    let id = donor
        .submit(plan(
            "W01",
            "i-owner",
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
    let now = donor.tick();
    let runtime_frames = donor.runtime().replay(now).unwrap();
    assert_eq!(runtime_frames.len(), 2, "reconcile request and intent");
    donor.pump();
    let mut adapter = ScriptAdapter::filling("F-1");
    let now = donor.tick();
    donor
        .execd()
        .drive_execution(&id, &mut adapter, now, CrashPoint::None)
        .unwrap();
    let now = donor.tick();
    let execd_frames = donor.execd().replay(now).unwrap();
    assert!(execd_frames.len() > 1, "broker truth and execution updates");

    for frame in runtime_frames {
        let mut world = World::new();
        let now = world.tick();
        let error = world
            .runtime()
            .receive_frame(frame, now)
            .expect_err("the runtime consumed a reconcile request or an intent");
        assert!(
            format!("{error}").contains("addressed to the other service"),
            "{error}"
        );
        assert_eq!(
            world.count(K::Runtime, "SELECT count(*) FROM execution_intents"),
            0
        );
        assert_eq!(
            world.count(K::Runtime, "SELECT count(*) FROM idempotency_keys"),
            0
        );
    }
    for frame in execd_frames {
        let mut world = World::new();
        let now = world.tick();
        let error = world
            .execd()
            .receive_frame(frame, now)
            .expect_err("execd consumed an execution update or broker truth");
        assert!(
            format!("{error}").contains("addressed to the other service"),
            "{error}"
        );
        assert_eq!(
            world.count(K::Execd, "SELECT count(*) FROM execution_events"),
            0
        );
        assert_eq!(
            world.count(K::Execd, "SELECT count(*) FROM execution_truth"),
            0
        );
    }
}

// ── 8. UnknownRecovery blind retry 0 ────────────────────────────────────────

#[test]
fn an_ambiguous_submit_never_fires_again_and_only_reconcile_resolves_it() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-unknown",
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

    // The broker's answer never arrived.
    let mut adapter = ScriptAdapter::new(vec![Err("connection reset before ack".into())]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let broker_order = world.broker_order_id(&id);

    // Every retry shape: driving again, and a plain ack from a reconnected
    // stream. Neither may build a payload, submit, or move the order.
    world.drive(&id, &mut adapter).unwrap();
    assert_eq!(
        adapter.payloads, 1,
        "a second would-submit payload was built"
    );
    assert_eq!(adapter.calls, 1, "the adapter was asked to act again");
    let now = world.tick();
    assert!(
        world
            .execd()
            .intake_execution("late-ack", &id, OrderEvent::Ack, now, CrashPoint::None)
            .is_err()
    );
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM orders"), 1);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_would_submits WHERE real_submit_count=0"
        ),
        1
    );
    assert_eq!(world.broker_order_id(&id), broker_order);
    assert!(world.account(ACCOUNT_KR).conserved());

    // Broker truth — and only broker truth — resolves it.
    let observed = ObservedOrder {
        intent_id: id.clone(),
        broker_order_id: broker_order,
        state: OrderState::Filled,
        cumulative_filled: qty(10),
        cancelled: qty(0),
        avg_fill_price: Some(price(PRICE)),
        fills: vec![ObservedFill {
            fill_id: FillId::new("F-1").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(FEE),
        }],
    };
    world.reconcile(ACCOUNT_KR, 10, vec![observed]);
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM orders"), 1);
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(world.local_qty(), 10);
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(account.reserved, 0);
    assert_eq!(account.deployed, 10 * PRICE);
}

// ── §13 cancel semantics ────────────────────────────────────────────────────

#[test]
fn a_cancel_request_releases_nothing_until_the_broker_confirms_it() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit(plan(
            "W01",
            "i-cancel",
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
    ])]);
    world.drive(&id, &mut adapter).unwrap();
    world.pump();
    let partial = world.account(ACCOUNT_KR);
    assert_eq!(partial.deployed, 4 * PRICE);
    // Six unfilled shares plus the fee budget stay locked.
    assert_eq!(partial.reserved, 6 * PRICE + FEE);

    world.intake(&id, "cancel-requested", OrderEvent::CancelRequested);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    assert_eq!(
        world.account(ACCOUNT_KR).reserved,
        partial.reserved,
        "a cancel request is not a broker confirmation"
    );

    world.intake(
        &id,
        "cancel-ack",
        OrderEvent::CancelAck {
            cancelled_qty: qty(6),
        },
    );
    assert_eq!(world.order_state(&id), "CANCELLED");
    let settled = world.account(ACCOUNT_KR);
    assert_eq!(settled.reserved, 0);
    assert_eq!(settled.deployed, 4 * PRICE);
    assert_eq!(settled.open_fee_basis, 20);
    assert_eq!(settled.accrued_fee, 20);
    assert_eq!(settled.cash, OPENING - 4 * PRICE - 20);
    assert!(settled.conserved(), "{settled:?}");
}

/// `IMP-40` §8 / `GPT-AUTO-CHECK-0056` P1-1: a settled fee is charged against
/// cash exactly once.
///
/// `LotLedger::reduce_lot` computes realized P&L net of the released entry fee
/// and the exit fee, so an account that adds realized P&L to cash and then also
/// subtracts the cumulative accrued fee deducts every settled fee twice. The
/// four shapes below each state what a broker statement would show, which is
/// the same arithmetic a human does by hand.
#[test]
fn closed_position_cash_does_not_double_subtract_fees() {
    const EXIT: i64 = 1_100;

    // ① one exit closes the lot: terminal cash is opening plus net realized.
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let open = world.account(ACCOUNT_KR);
    assert_eq!(open.cash, OPENING - 10 * PRICE - FEE);
    assert_eq!(open.cash, open.broker_cash(), "{open:?}");

    let mut exit = ScriptAdapter::filling_at("F-OUT", EXIT, 60);
    world.sell("W01", "i-exit", "lot-1", 10, Purpose::Exit, &mut exit, 20);
    let closed = world.account(ACCOUNT_KR);
    // 11_000 proceeds − 10_000 cost − 50 entry fee − 60 exit fee.
    assert_eq!(closed.realized_pnl, 890);
    assert_eq!(closed.deployed, 0);
    assert_eq!(closed.open_fee_basis, 0, "a closed lot holds no fee basis");
    assert_eq!(closed.accrued_fee, FEE + 60, "the total is still evidence");
    assert_eq!(
        closed.cash,
        OPENING + closed.realized_pnl,
        "terminal cash is opening plus net realized P&L: {closed:?}"
    );
    assert_eq!(closed.cash, OPENING - 10 * PRICE - FEE + 11_000 - 60);
    assert!(closed.conserved(), "{closed:?}");

    // ② the same exit taken in two halves ends at the same cash.
    let mut split = World::new();
    split.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    split.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut first = ScriptAdapter::filling_at("F-OUT-1", EXIT, 30);
    split.sell(
        "W01",
        "i-exit-1",
        "lot-1",
        5,
        Purpose::Reduce,
        &mut first,
        20,
    );
    let mut second = ScriptAdapter::filling_at("F-OUT-2", EXIT, 30);
    split.sell(
        "W01",
        "i-exit-2",
        "lot-1",
        5,
        Purpose::Exit,
        &mut second,
        30,
    );
    let halved = split.account(ACCOUNT_KR);
    assert_eq!(
        halved.cash, closed.cash,
        "split exits must equal one exit: {halved:?} vs {closed:?}"
    );
    assert_eq!(halved.realized_pnl, closed.realized_pnl);
    assert_eq!(halved.open_fee_basis, 0);
    assert!(halved.conserved(), "{halved:?}");

    // ③ inventory still open keeps the entry fee that is still attached to it,
    //    and nothing more.
    let mut partial = World::new();
    partial.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    partial.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut trim = ScriptAdapter::filling_at("F-TRIM", EXIT, 24);
    partial.sell("W01", "i-trim", "lot-1", 4, Purpose::Reduce, &mut trim, 20);
    let held = partial.account(ACCOUNT_KR);
    // 4_400 proceeds − 4_000 cost − 20 released entry fee − 24 exit fee.
    assert_eq!(held.realized_pnl, 356);
    assert_eq!(held.deployed, 6 * PRICE);
    assert_eq!(held.open_fee_basis, 30, "six of ten shares still carry 30");
    assert_eq!(held.accrued_fee, FEE + 24);
    assert_eq!(held.cash, OPENING - 10 * PRICE - FEE + 4_400 - 24);
    assert_eq!(held.cash, held.broker_cash(), "{held:?}");
    assert!(held.conserved(), "{held:?}");

    // ④ a restart and a broker reconcile change none of it.
    partial.restart_runtime();
    let after_restart = partial.account(ACCOUNT_KR);
    assert_eq!(after_restart, held, "a restart reads back the same book");
    let orders = partial.mirror();
    let local = partial.local_qty();
    partial.reconcile(ACCOUNT_KR, local, orders);
    let after_reconcile = partial.account(ACCOUNT_KR);
    assert_eq!(
        after_reconcile, held,
        "reconcile restates, never re-charges"
    );
}

/// `runtime.sqlite` as generation 6 held it: `execution_accounts` carries one `fees_raw`
/// column for both fee meanings and `open_positions` has no `state_revision`.
///
/// `cash_raw` is what generation 6's own `revalue_account` stored — `opening + realized −
/// deployed − reserved − cumulative fees` — which is the generation-7 value less every fee
/// already settled inside realized P&L. Writing the defect rather than asserting around it
/// is what makes the golden a migration test and not a restatement of the fix.
fn downgrade_runtime_to_generation_six(conn: &Connection) {
    conn.execute_batch(
        "PRAGMA foreign_keys=OFF;
         DROP TRIGGER IF EXISTS open_positions_revision_is_monotone;
         ALTER TABLE open_positions DROP COLUMN state_revision;
         ALTER TABLE runtime_heartbeat DROP COLUMN phase;
         CREATE TABLE execution_accounts_6 (
           account_id TEXT NOT NULL PRIMARY KEY,
           market TEXT NOT NULL CHECK(market IN ('KR','US')),
           currency TEXT NOT NULL CHECK(currency IN ('KRW','USD')),
           scale INTEGER NOT NULL CHECK(scale BETWEEN 0 AND 18),
           opening_raw INTEGER NOT NULL CHECK(opening_raw >= 0),
           cash_raw INTEGER NOT NULL,
           reserved_raw INTEGER NOT NULL CHECK(reserved_raw >= 0),
           deployed_raw INTEGER NOT NULL CHECK(deployed_raw >= 0),
           fees_raw INTEGER NOT NULL CHECK(fees_raw >= 0),
           realized_pnl_raw INTEGER NOT NULL,
           revision INTEGER NOT NULL CHECK(revision >= 0),
           CHECK(opening_raw = cash_raw + reserved_raw + deployed_raw + fees_raw
                               - realized_pnl_raw)
         ) STRICT;
         INSERT INTO execution_accounts_6
           SELECT account_id, market, currency, scale, opening_raw,
                  cash_raw - (accrued_fee_raw - open_fee_basis_raw),
                  reserved_raw, deployed_raw, accrued_fee_raw, realized_pnl_raw, revision
           FROM execution_accounts;
         DROP TABLE execution_accounts;
         ALTER TABLE execution_accounts_6 RENAME TO execution_accounts;
         PRAGMA user_version=6;",
    )
    .unwrap();
}

/// `GPT-AUTO-CHECK-0056` P1-1, the upgrade half: the 6 → 7 step has only generation 6's
/// single `fees_raw` to put into both generation-7 fee terms, so `open_fee_basis_raw`
/// arrives holding the cumulative total. For an account that has already reduced a lot that
/// over-states the basis — and under-states cash — by exactly the fees realized P&L has
/// already charged.
///
/// `execution_lot_events` crosses the migration intact and is the authority for both terms,
/// so the open that performs the migration restates every account from it. The book is true
/// before the service consumes anything: reaching it must not require an execution event.
#[test]
fn opening_a_generation_six_ledger_recomputes_cash_before_any_event() {
    // Six of ten shares still held, four sold at 1_100 with a 24 exit fee.
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut trim = ScriptAdapter::filling_at("F-TRIM", 1_100, 24);
    world.sell("W01", "i-trim", "lot-1", 4, Purpose::Reduce, &mut trim, 20);
    let truth = world.account(ACCOUNT_KR);
    assert_eq!(truth.open_fee_basis, 30, "six of ten shares still carry 30");
    assert_eq!(
        truth.accrued_fee,
        FEE + 24,
        "50 entry and 24 exit ever paid"
    );
    assert!(truth.conserved(), "{truth:?}");
    let double_charged = truth.accrued_fee - truth.open_fee_basis;

    // Release runtime.sqlite, write it back as generation 6, and state what that file holds.
    drop(world.runtime.take());
    downgrade_runtime_to_generation_six(&world.db(K::Runtime));
    let old = world.db(K::Runtime);
    let generation: i64 = old
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    let (cash, fees): (i64, i64) = old
        .query_row(
            "SELECT cash_raw, fees_raw FROM execution_accounts WHERE account_id=?1",
            [ACCOUNT_KR],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    drop(old);
    assert_eq!(generation, 6);
    assert_eq!(fees, truth.accrued_fee, "one column, the cumulative total");
    assert_eq!(
        cash,
        truth.cash - double_charged,
        "the 20 released entry fee and the 24 exit fee are charged a second time"
    );

    // Open it. The migration runs, and so does the restatement that follows it.
    world.open_runtime();
    world.connect();
    let repaired = world.account(ACCOUNT_KR);
    assert_eq!(
        repaired, truth,
        "the migrated book is the one the lot journal states"
    );
    assert_eq!(repaired.open_fee_basis, 30, "no invented fee basis remains");
    assert_eq!(repaired.cash, repaired.broker_cash(), "{repaired:?}");
    assert!(repaired.conserved(), "{repaired:?}");

    // The restatement is an authoritative write, so it advances the account revision once
    // and no further: a second open of an already-current file must change nothing.
    let restated = world.account_revision(ACCOUNT_KR);
    world.restart_runtime();
    assert_eq!(world.account(ACCOUNT_KR), truth);
    assert_eq!(
        world.account_revision(ACCOUNT_KR),
        restated,
        "an open that migrates nothing must not restate anything"
    );
}

/// Cash, the single fee column and the revision, as a generation-6 file holds
/// them. Reading it through the old column names is the assertion: at
/// generation 7 the query itself would fail.
fn generation_six_account(conn: &Connection) -> (i64, i64, i64) {
    conn.query_row(
        "SELECT cash_raw, fees_raw, revision FROM execution_accounts WHERE account_id=?1",
        [ACCOUNT_KR],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .unwrap()
}

/// `GPT-AUTO-CHECK-0063` P0-2: the restatement belongs to the migration
/// transaction, so a boot that cannot finish it publishes no generation at all.
///
/// The interruption is a restatement that fails — the lot journal it reads is
/// made undecodable — which ends in the uncommitted transaction a crash at that
/// same point would leave. The outcome under refusal is the one the audit named:
/// a file stamped generation 7 or 8 whose `open_fee_basis_raw` is still the
/// cumulative total the migration SQL could only guess. Every later boot would
/// find a current file, skip the repair, and keep `cash_raw` below journal truth
/// forever — across exactly the restart boundary `IN-0023` requires to be
/// invariant-safe.
#[test]
fn a_crash_during_the_generation_six_repair_cannot_skip_it() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);
    let mut trim = ScriptAdapter::filling_at("F-TRIM", 1_100, 24);
    world.sell("W01", "i-trim", "lot-1", 4, Purpose::Reduce, &mut trim, 20);
    let truth = world.account(ACCOUNT_KR);

    drop(world.runtime.take());
    downgrade_runtime_to_generation_six(&world.db(K::Runtime));

    // Break the restatement where it reads: valid JSON that is not a
    // `FillAllocator`, so `books` refuses the lot journal.
    let db = world.db(K::Runtime);
    let (seq, allocator): (i64, String) = db
        .query_row(
            "SELECT causal_seq, allocator_json FROM execution_lot_events \
             ORDER BY causal_seq LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    db.execute(
        "UPDATE execution_lot_events SET allocator_json='{}' WHERE causal_seq=?1",
        [seq],
    )
    .unwrap();
    let before = generation_six_account(&db);
    drop(db);

    let now = world.tick();
    let opened = HostService::open(
        &world.dir.0,
        K::Runtime,
        "exec-session",
        now,
        policy(),
        8_000,
    );
    let Err(failed) = opened else {
        panic!("a restatement that cannot read the journal must fail the open");
    };
    assert!(
        failed.to_string().contains("durable execution"),
        "the failure must be the restatement, got {failed}"
    );

    // Nothing was published. The file is still the generation whose repair is
    // owed, with one fee column and the cash generation 6 stored.
    let db = world.db(K::Runtime);
    let generation: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        generation, 6,
        "a generation whose repair did not commit must not be published"
    );
    assert_eq!(
        generation_six_account(&db),
        before,
        "a rolled-back repair leaves no half-restated account"
    );

    // Boot again with the journal readable: the file still says 6, so the
    // migration and the restatement both run, and the book is journal truth.
    db.execute(
        "UPDATE execution_lot_events SET allocator_json=?2 WHERE causal_seq=?1",
        rusqlite::params![seq, allocator],
    )
    .unwrap();
    drop(db);
    world.open_runtime();
    world.connect();
    let repaired = world.account(ACCOUNT_KR);
    assert_eq!(
        repaired, truth,
        "the boot after the interrupted one states the book the lot journal states"
    );
    assert!(repaired.conserved(), "{repaired:?}");
    assert_eq!(
        world.account_revision(ACCOUNT_KR),
        u64::try_from(before.2).unwrap() + 1,
        "the interrupted boot advanced nothing; the one that migrated restated once"
    );
}

/// `IN-0060` / `GPT-AUTO-CHECK-0056` P0-2, execution half: the fill that
/// carries out a protective handoff is what ends its claim on the lot.
///
/// The handoff is seeded directly because a protective command is a dry
/// handoff today — execd records it and physical submission stays locked — so
/// there is no order to drive. What is under test is the consumer: the
/// runtime's own fill path must write the terminal fact, keyed by the command,
/// naming the fill, and must not write a second one.
#[test]
fn a_fill_that_discharges_a_protective_handoff_releases_its_claim() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut entry = ScriptAdapter::filling("F-IN");
    world.buy("W01", "i-open", "lot-1", 10, &mut entry, 10);

    let position_id = format!("{ACCOUNT_KR}:lot-1");
    let (held, scale, revision): (i64, u8, i64) = world
        .db(K::Runtime)
        .query_row(
            "SELECT qty_raw,qty_scale,state_revision FROM open_positions WHERE position_id=?1",
            [&position_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(held, 10);
    let handoff = HumanHandoff::Protect {
        command_id: CommandId::new("cmd-protect").unwrap(),
        account: AccountId::new(ACCOUNT_KR).unwrap(),
        position: PositionControl {
            position_id: position_id.clone(),
            account: AccountId::new(ACCOUNT_KR).unwrap(),
            instrument_id: instrument().as_str().to_string(),
            quantity: Fixed::new(held, scale).unwrap(),
            revision: u64::try_from(revision).unwrap(),
            management_owner: "W01".into(),
            entry_decision_id: "dec-W01".into(),
        },
        quantity: Fixed::new(4, scale).unwrap(),
        expires_at_ns: i64::MAX,
        order: None,
    };
    {
        let db = world.db(K::Runtime);
        db.execute(
            "INSERT INTO human_runtime_receipts VALUES ('cmd-protect',?1,'{}','{}')",
            [ACCOUNT_KR],
        )
        .unwrap();
        db.execute(
            "INSERT INTO human_execution_handoffs(command_id,account_id,handoff_json) \
             VALUES ('cmd-protect',?1,?2)",
            rusqlite::params![ACCOUNT_KR, serde_json::to_string(&handoff).unwrap()],
        )
        .unwrap();
    }
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM human_handoff_resolutions"),
        0,
        "an unresolved handoff holds the lot"
    );

    // The reduction the command asked for happens.
    let mut trim = ScriptAdapter::filling_at("F-TRIM", PRICE, 24);
    world.sell("W01", "i-trim", "lot-1", 4, Purpose::Reduce, &mut trim, 20);
    assert_eq!(world.local_qty(), 6);

    let (command, position, resolution, cause): (String, String, String, String) = world
        .db(K::Runtime)
        .query_row(
            "SELECT command_id,position_id,resolution,cause FROM human_handoff_resolutions",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    assert_eq!(command, "cmd-protect");
    assert_eq!(position, position_id);
    assert_eq!(resolution, "FILL");
    assert_eq!(cause, "F-TRIM", "the fill that discharged it is named");

    // A later fill on the same lot adds no second terminal fact, and the
    // handoff history itself is untouched.
    let mut more = ScriptAdapter::filling_at("F-TRIM-2", PRICE, 12);
    world.sell(
        "W01",
        "i-trim-2",
        "lot-1",
        2,
        Purpose::Reduce,
        &mut more,
        30,
    );
    assert_eq!(world.local_qty(), 4);
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM human_handoff_resolutions"),
        1
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM human_execution_handoffs"),
        1
    );
}

// ────────────────────────────────────────────────── OPS-17 clock health

/// `IN-0014` P0-6 on a runtime that really can admit new risk.
///
/// `service.rs` owns the four external clock verdicts and what each one refuses.
/// What this proves is the other half of the same gate: on a world that is
/// fully reconciled, kill disengaged and holding capital, the authoritative
/// clock verdict is the *only* thing that differs between the plan this runtime
/// refuses and the byte-identical plan it admits.
#[test]
fn an_unmeasured_clock_refuses_the_identical_plan_a_measured_one_admits() {
    let mut world = World::new();
    world.initialize(&kr());
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let request = plan(
        "W01",
        "i-clock",
        "lot-1",
        &kr(),
        Side::Buy,
        10,
        Purpose::Add,
        revision,
        0,
        10,
    );

    // The time source stops answering and the held measurement is past its age
    // limit. Nothing else about the world changes, and no number is invented:
    // the last measured offset is still on the snapshot beside the reason it is
    // not being refreshed.
    let tight = ClockSyncPolicy {
        max_age_ns: 1,
        ..clock_policy()
    };
    let now = world.now();
    world
        .runtime()
        .note_clock_sync(Err("CLOCK_SYNC_NO_REPLY"), &tight, now);
    let clock = world.runtime().snapshot().clock;
    assert_eq!(clock.status, ClockSyncStatus::Stale);
    assert_eq!(clock.sync_fault, Some("CLOCK_SYNC_NO_REPLY"));
    assert_eq!(clock.external.map(|e| e.offset_ns), Some(0));
    let refused = world.submit(request.clone()).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "host contract: clock health degraded: new risk is blocked"
    );
    assert!(
        !world.runtime().snapshot().fenced,
        "the refusal is before any durable write"
    );

    // The source answers again. The identical plan is admitted.
    let now = world.now();
    world
        .runtime()
        .note_clock_sync(Ok(synchronized(now)), &clock_policy(), now);
    assert_eq!(
        world.runtime().snapshot().clock.status,
        ClockSyncStatus::Healthy
    );
    let id = world
        .submit(request)
        .expect("a measured clock admits new risk");
    assert_eq!(id, "i-clock");
}

// ── §17 kill and staleness ──────────────────────────────────────────────────

#[test]
fn a_kill_or_stale_truth_blocks_new_risk_while_a_protective_exit_still_reserves() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut adapter, 10);
    assert_eq!(world.local_qty(), 10);

    // Execution events invalidate broker truth, so the next entry is refused on
    // staleness alone — before any kill is engaged.
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-stale",
            "lot-2",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            20,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );

    world.restart_runtime();
    world.engage_kill();
    let held = world.local_qty();
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, held, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-killed",
            "lot-3",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            30,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM open_orders WHERE state='INTENT'"
        ),
        0
    );

    // The protective exit of the lot we do own is blocked by neither gate.
    world.restart_runtime();
    let revision = world.account_revision(ACCOUNT_KR);
    let exit = world
        .submit(plan(
            "W01",
            "i-protect",
            "lot-1",
            &kr(),
            Side::Sell,
            10,
            Purpose::ProtectiveExit,
            revision,
            0,
            40,
        ))
        .unwrap();
    world.pump();
    let mut adapter = ScriptAdapter::filling("F-2");
    adapter.kill = KillState::Engaged;
    adapter.account_truth = Quality::Degraded;
    world.drive(&exit, &mut adapter).unwrap();
    world.pump();
    assert_eq!(world.order_state(&exit), "FILLED");
    assert_eq!(world.local_qty(), 0);
    let account = world.account(ACCOUNT_KR);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(account.deployed, 0);
}

#[test]
fn a_broker_answer_that_contradicts_a_settled_order_is_never_adopted() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    let id = world.buy("W01", "i-sealed", "lot-1", 10, &mut adapter, 10);
    let before = world.account(ACCOUNT_KR);

    // The order is FILLED with every share named. An answer that restates it
    // is already reconciled; an answer that says something else is a divergence
    // and may not be written over broker facts we hold.
    let contradiction = world.observation(
        ACCOUNT_KR,
        7,
        vec![ObservedOrder {
            intent_id: id.clone(),
            broker_order_id: world.broker_order_id(&id),
            state: OrderState::Filled,
            cumulative_filled: qty(7),
            cancelled: qty(0),
            avg_fill_price: Some(price(PRICE)),
            fills: vec![ObservedFill {
                fill_id: FillId::new("F-9").unwrap(),
                qty: qty(7),
                price: price(PRICE),
                fee: money(FEE),
            }],
        }],
    );
    let now = world.tick();
    assert!(
        world
            .execd()
            .reconcile_execution(contradiction, now)
            .is_err(),
        "a contradicting restatement was accepted"
    );
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    assert_eq!(world.count(K::Execd, "SELECT sum(qty_raw) FROM fills"), 10);
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
        ),
        0,
        "a divergent observation must not leave broker truth matched"
    );
    assert_eq!(world.account(ACCOUNT_KR), before);
    assert_eq!(world.local_qty(), 10);
}

// ── observation scope: absence is judged by what the broker enumerated ──────

/// A routine KIS open-order listing never shows a filled order again. Under
/// `OpenOrders` that absence is the expected truth and new risk stays
/// admissible; under `AllOrders` the same absence is the broker forgetting an
/// order and blocks new risk; under `Partial` nothing is ever judged matched.
#[test]
fn a_sealed_orders_absence_is_matched_only_under_an_open_order_listing() {
    let mut world = World::new();
    world.initialize(&kr());
    let mut adapter = ScriptAdapter::filling("F-1");
    world.buy("W01", "i-open", "lot-1", 10, &mut adapter, 10);
    assert_eq!(world.local_qty(), 10);
    let held = world.local_qty();

    // The broker lists working orders only: the sealed fill is absent, and that
    // is exactly what a sealed order looks like there.
    world.restart_runtime();
    world.reconcile_scoped(ACCOUNT_KR, held, vec![], ObservationScope::OpenOrders);
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_reconcile WHERE state='MATCHED' AND resolved_at_ns IS NOT NULL AND detail LIKE '%absent from an open-order listing%'"
        ),
        1,
        "the absence is recorded as an expected, resolved match"
    );
    // Both ledgers must agree on the aggregate truth (GPT-0055): execd's
    // account-level verdict and the runtime's stored truth are one answer.
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_reconcile WHERE order_id IS NULL AND state='DIVERGED_UNKNOWN'"
        ),
        0,
        "execd must not call the broker position divergent when the sealed fill explains it"
    );
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
        ),
        1
    );
    let revision = world.account_revision(ACCOUNT_KR);
    world
        .submit(plan(
            "W01",
            "i-next",
            "lot-2",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            adapter.position_revision,
            20,
        ))
        .expect("fresh truth from an open-order listing admits new risk");

    // A listing that claims to be complete and still omits the sealed order is
    // a divergence: the broker forgot an order the book has settled.
    let held = world.local_qty();
    world.restart_runtime();
    world.reconcile_scoped(ACCOUNT_KR, held, vec![], ObservationScope::AllOrders);
    assert_eq!(
        world.count(
            K::Runtime,
            "SELECT count(*) FROM execution_truth WHERE state='MATCHED'"
        ),
        0,
        "a complete listing that forgets a sealed order diverges in the runtime too"
    );
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-blocked",
            "lot-3",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            30,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );

    // A partial listing, even one that restates every order, proves nothing.
    let orders = world.mirror();
    world.restart_runtime();
    world.reconcile_scoped(ACCOUNT_KR, held, orders, ObservationScope::Partial);
    let revision = world.account_revision(ACCOUNT_KR);
    let error = world
        .submit(plan(
            "W01",
            "i-partial",
            "lot-4",
            &kr(),
            Side::Buy,
            1,
            Purpose::Add,
            revision,
            0,
            40,
        ))
        .unwrap_err();
    assert!(
        format!("{error}").contains("new risk requires fresh reconcile and disengaged kill"),
        "{error}"
    );
}
