//! Live execution goldens (`plan/impl/STAGE-BOUNDARIES.md` §9-1, §9-2, §9-4):
//! the one-send path `paper_execution.rs` pins, on a live venue (`TOSS`),
//! through `HostService::drive_live_execution` under the account's ON evidence.
//!
//! What these pin is that the live layers refuse **without approval evidence
//! for the account** and nothing else: a live intent is handed off only for a
//! declared live account, never simulated, never sent through a paper venue,
//! never sent without that account's ON (another account's ON is none), sent
//! once with ON — and that OFF stops new risk while a held live lot's
//! protective sell still goes (`AGENTS.md` §2). The broker is scripted data: no
//! network, no credential.

#[path = "support/world.rs"]
mod world;

use stock_domain::exec_mode::ExecutionMode;
use stock_execution::{
    ApprovalEvidence, BrokerVenue, OrderEvent, OrderIntent, OrderRecord, PaperVenue,
    PaperVenueAuthority,
};
use stock_host::execution::{
    BrokerAdapter, BrokerCancelOutcome, BrokerSubmitOutcome, CrashPoint, VenueDeny,
};
use stock_host::service::{HostError, HostService, Request};
use stock_position::{FillId, OrderId, Purpose, Side};
use stock_runtime::lifecycle::ServiceKind as K;
use world::*;

/// A scripted broker of either kind of venue.
struct ScriptedVenue {
    venue: BrokerVenue,
    answers: Vec<BrokerSubmitOutcome>,
    sends: usize,
}

impl ScriptedVenue {
    fn toss(answers: Vec<BrokerSubmitOutcome>) -> ScriptedVenue {
        ScriptedVenue {
            venue: BrokerVenue::Toss,
            answers,
            sends: 0,
        }
    }

    fn toss_accepting(order_id: &str) -> ScriptedVenue {
        ScriptedVenue::toss(vec![BrokerSubmitOutcome::Accepted {
            broker_order_id: OrderId::new(order_id).unwrap(),
            msg_cd: String::new(),
            broker_org_no: None,
        }])
    }
}

impl BrokerAdapter for ScriptedVenue {
    fn venue(&self) -> BrokerVenue {
        self.venue
    }

    fn admit(&self, _order: &OrderIntent, _purpose: Purpose) -> Result<(), VenueDeny> {
        Ok(())
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<serde_json::Value, String> {
        Ok(serde_json::json!({
            "path": "/api/v1/orders",
            "account": "<accountSeq masked>",
            "body": {"symbol": "005930", "quantity": order.qty().raw().to_string()},
        }))
    }

    fn submit(&mut self, _order: &OrderIntent, _now_ns: i64) -> BrokerSubmitOutcome {
        let index = self.sends.min(self.answers.len() - 1);
        self.sends += 1;
        self.answers[index].clone()
    }

    fn cancel(&mut self, record: &OrderRecord, _now_ns: i64) -> BrokerCancelOutcome {
        BrokerCancelOutcome::Answered(vec![OrderEvent::CancelAck {
            cancelled_qty: record.remaining(),
        }])
    }
}

/// The fixture account's ON: declared and approved, for that account only.
fn on() -> ApprovalEvidence {
    ApprovalEvidence::new(true, true, Some("owner")).for_account(ACCOUNT_KR)
}

/// The fixture account declared live, its ON off (or unreadable).
fn off() -> ApprovalEvidence {
    ApprovalEvidence::new(true, false, None).for_account(ACCOUNT_KR)
}

/// Reconciles the account flat, declares it live and hands off one
/// `LIMITED_LIVE` BUY of `shares`.
fn live_buy(world: &mut World, intent: &str, shares: i64) -> String {
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    world
        .runtime()
        .declare_live_accounts([ACCOUNT_KR.to_string()]);
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit_as(
            plan(
                "W01",
                intent,
                "lot-1",
                &kr(),
                Side::Buy,
                shares,
                Purpose::Add,
                revision,
                0,
                10,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    id
}

fn drive_live(
    world: &mut World,
    intent: &str,
    broker: &mut ScriptedVenue,
    approval: &ApprovalEvidence,
) -> Result<(), HostError> {
    let mut preflight = ScriptAdapter::new(vec![Err("a live order is never simulated".into())]);
    let now = world.tick();
    let result = world.execd().drive_live_execution(
        intent,
        &mut preflight,
        broker,
        approval,
        now,
        CrashPoint::None,
    );
    assert_eq!(
        preflight.calls, 0,
        "the preflight adapter is never asked to simulate"
    );
    result
}

fn attempt_count(world: &World, intent: &str) -> i64 {
    world.count(
        K::Execd,
        &format!("SELECT count(*) FROM execution_broker_submits WHERE intent_id='{intent}'"),
    )
}

fn event_json(world: &World, intent: &str, kind: &str) -> String {
    let db = world.db(K::Execd);
    let mut stmt = db
        .prepare("SELECT event_json FROM execution_events WHERE intent_id=?1 ORDER BY causal_seq")
        .unwrap();
    let rows: Vec<String> = stmt
        .query_map([intent], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    rows.into_iter()
        .find(|row| row.contains(kind))
        .unwrap_or_else(|| panic!("no {kind} event for {intent}"))
}

// ── the runtime hands off live only for a declared live account ─────────────

#[test]
fn live_is_refused_at_hand_off_without_a_declared_live_account() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let buy = |intent: &str| {
        plan(
            "W01",
            intent,
            "lot-1",
            &kr(),
            Side::Buy,
            10,
            Purpose::Add,
            revision,
            0,
            10,
        )
    };
    // No declaration: refused, as every live hand-off was before live existed.
    for mode in [ExecutionMode::LimitedLive, ExecutionMode::ProductionLive] {
        assert!(
            world.submit_as(buy("l-undeclared"), mode).is_err(),
            "{}",
            mode.code()
        );
    }
    // Declared: LIMITED_LIVE only; PRODUCTION_LIVE stays refused.
    world
        .runtime()
        .declare_live_accounts([ACCOUNT_KR.to_string()]);
    assert!(
        world
            .submit_as(buy("l-production"), ExecutionMode::ProductionLive)
            .is_err()
    );
    // Another account declared is no declaration of this one.
    world
        .runtime()
        .declare_live_accounts(["KR-LIVE-OTHER".to_string()]);
    assert!(
        world
            .submit_as(buy("l-other"), ExecutionMode::LimitedLive)
            .is_err()
    );
    assert_eq!(
        world.count(K::Runtime, "SELECT count(*) FROM execution_intents"),
        0,
        "nothing was reserved or handed off"
    );
}

// ── check 5: refused WITHOUT approval evidence for the account ──────────────

#[test]
fn a_live_buy_is_refused_without_its_accounts_on_and_nothing_leaves() {
    for (why, approval) in [
        ("no evidence at all", ApprovalEvidence::none()),
        ("declared, ON off", off()),
        (
            "another account's ON",
            ApprovalEvidence::new(true, true, Some("owner")).for_account("KR-LIVE-OTHER"),
        ),
        (
            "an unscoped ON",
            ApprovalEvidence::new(true, true, Some("owner")),
        ),
        (
            "ON without the deployment's half",
            ApprovalEvidence::new(false, true, Some("owner")).for_account(ACCOUNT_KR),
        ),
    ] {
        let mut world = World::new();
        let id = live_buy(&mut world, "l-denied", 10);
        let mut broker = ScriptedVenue::toss_accepting("toss-order-0");
        drive_live(&mut world, &id, &mut broker, &approval).unwrap();
        world.pump();
        assert_eq!(broker.sends, 0, "{why}: nothing leaves");
        assert_eq!(attempt_count(&world, &id), 0, "{why}: no attempt recorded");
        let denied = event_json(&world, &id, "PreflightDenied");
        assert!(denied.contains("APPROVAL_MISSING"), "{why}: {denied}");
        assert_eq!(world.account(ACCOUNT_KR).reserved, 0, "{why}");
    }
}

#[test]
fn a_live_buy_with_its_accounts_on_is_sent_once_and_recorded_as_live() {
    let mut world = World::new();
    let id = live_buy(&mut world, "l-on", 10);
    let mut broker = ScriptedVenue::toss_accepting("toss-order-1");
    drive_live(&mut world, &id, &mut broker, &on()).unwrap();
    world.pump();
    assert_eq!(broker.sends, 1);
    assert_eq!(world.order_state(&id), "ACK");
    let (venue, outcome, order_id): (String, String, Option<String>) = world
        .db(K::Execd)
        .query_row(
            "SELECT venue, outcome, broker_order_id FROM execution_broker_submits \
             WHERE intent_id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (venue.as_str(), outcome.as_str(), order_id.as_deref()),
        ("TOSS", "ACCEPTED", Some("toss-order-1"))
    );
    let (mode, sent): (String, i64) = world
        .db(K::Execd)
        .query_row(
            "SELECT mode, real_submit_count FROM execution_would_submits WHERE intent_id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((mode.as_str(), sent), ("LIMITED_LIVE", 1));
    // Driven again: settled from the file, never sent twice.
    drive_live(&mut world, &id, &mut broker, &on()).unwrap();
    assert_eq!(broker.sends, 1);
}

// ── a venue takes only the modes of its kind ────────────────────────────────

#[test]
fn a_live_intent_never_reaches_a_paper_venue_nor_the_simulated_one() {
    let mut world = World::new();
    let id = live_buy(&mut world, "l-wrong-venue", 10);
    let mut paper = ScriptedVenue {
        venue: BrokerVenue::KisPaper,
        answers: vec![BrokerSubmitOutcome::NotSent {
            reason: "never".into(),
        }],
        sends: 0,
    };
    let mut preflight = ScriptAdapter::new(vec![Err("never simulated".into())]);
    let now = world.tick();
    let authority = PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_KR, true, Some("owner"));
    let refused = world.execd().drive_broker_execution(
        &id,
        &mut preflight,
        &mut paper,
        Some(&authority),
        now,
        CrashPoint::None,
    );
    assert!(
        matches!(refused, Err(HostError::Contract(why)) if why.contains("does not take")),
        "{refused:?}"
    );
    assert_eq!(paper.sends, 0);
    // The counterfactual drive refuses it before anything moves.
    let mut shadow = ScriptAdapter::filling("never");
    assert!(world.drive(&id, &mut shadow).is_err());
    assert_eq!(shadow.calls, 0);
    assert_eq!(attempt_count(&world, &id), 0);
    assert_eq!(world.order_state(&id), "INTENT");
}

#[test]
fn a_paper_intent_never_reaches_a_live_venue() {
    let mut world = World::new();
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let id = world
        .submit_as(
            plan(
                "W01",
                "p-to-live",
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
    let mut live = ScriptedVenue::toss_accepting("toss-order-x");
    let refused = drive_live(&mut world, &id, &mut live, &on());
    assert!(
        matches!(refused, Err(HostError::Contract(why)) if why.contains("does not take")),
        "{refused:?}"
    );
    assert_eq!(live.sends, 0);
    assert_eq!(attempt_count(&world, &id), 0);
}

// ── UNKNOWN: never sent again ───────────────────────────────────────────────

#[test]
fn an_ambiguous_live_send_is_unknown_and_never_resent() {
    let mut world = World::new();
    let id = live_buy(&mut world, "l-ambiguous", 10);
    let mut broker = ScriptedVenue::toss(vec![BrokerSubmitOutcome::Ambiguous {
        stage: "the POST timed out after it was written".into(),
        code: None,
    }]);
    drive_live(&mut world, &id, &mut broker, &on()).unwrap();
    world.pump();
    assert_eq!(broker.sends, 1);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let outcome: String = world
        .db(K::Execd)
        .query_row(
            "SELECT outcome FROM execution_broker_submits WHERE intent_id=?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(outcome, "UNKNOWN");
    let _ = drive_live(&mut world, &id, &mut broker, &on());
    world.restart_execd();
    let _ = drive_live(&mut world, &id, &mut broker, &on());
    assert_eq!(broker.sends, 1, "an UNKNOWN live order is never sent again");
}

// ── the day a live BUY counts on (G3 8th A-2, carry-over 4) ─────────────────

/// A live `BUY`'s day for the daily new-risk cap is its send's on the runtime's book, as it is on
/// the venue's (`HostService::sent_at`, the journal's first `Submitted` / `Unknown` event):
/// handed off 1 ms before KST midnight it counts today while it waits for its send (it can only
/// leave today or later); sent 1 ms after midnight it is the new day's and no longer the day
/// before's — the venue, which counts the same send at the same instant, never holds more for
/// the new day than the runtime does. A `BUY` refused at preflight never left: it counts on
/// neither day.
#[test]
fn a_live_buys_day_is_its_sends_across_kst_midnight() {
    const DAY: i64 = 86_400_000_000_000;
    // The world's clock starts at BASE_NS = 2023-11-14 22:13:20 UTC (07:13:20 KST); KST
    // midnight is 15:00 UTC, 60 400 s later.
    const MIDNIGHT: i64 = 60_400_000_000_000;
    const MS: i64 = 1_000_000;
    let lease = stock_domain::sqlite::LeasePolicy::new(4 * DAY, 2 * DAY, 5_000).unwrap();
    let mut world = World::with_lease(lease);
    let day = |at: i64| stock_host::execution::live_caps::trade_date(at);
    let risk = |world: &mut World, at| {
        world
            .runtime()
            .live_new_risk_today(ACCOUNT_KR, 0, at)
            .unwrap()
    };
    let new_day = day(BASE_NS + MIDNIGHT);

    world.step = MIDNIGHT - MS;
    let id = live_buy(&mut world, "l-midnight", 10);
    let before = world.tick();
    assert_ne!(day(before.unix_ns), new_day, "handed off before midnight");
    assert_eq!(
        risk(&mut world, before),
        i128::from(10 * PRICE),
        "waiting for its send: today's"
    );

    world.step = MIDNIGHT + MS;
    let mut broker = ScriptedVenue::toss_accepting("toss-order-midnight");
    drive_live(&mut world, &id, &mut broker, &on()).unwrap();
    world.pump();
    assert_eq!(broker.sends, 1);
    let sent = world.execd().sent_at(&id).unwrap().expect("the BUY left");
    assert_eq!(day(sent), new_day, "sent after midnight");
    let after = world.tick();
    assert_eq!(
        risk(&mut world, after),
        i128::from(10 * PRICE),
        "the day it left"
    );
    assert_eq!(risk(&mut world, before), 0, "not the day it was handed off");

    // A BUY refused at preflight (the account OFF) never left: neither day's.
    let listing = world.mirror();
    world.reconcile(ACCOUNT_KR, 0, listing);
    let revision = world.account_revision(ACCOUNT_KR);
    let refused = world
        .submit_as(
            plan(
                "W01",
                "l-midnight-off",
                "lot-2",
                &kr(),
                Side::Buy,
                5,
                Purpose::Add,
                revision,
                0,
                11,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let mut off_broker = ScriptedVenue::toss_accepting("toss-order-off");
    drive_live(&mut world, &refused, &mut off_broker, &off()).unwrap();
    world.pump();
    assert_eq!(off_broker.sends, 0);
    assert_eq!(world.order_state(&refused), "REJECTED");
    assert_eq!(world.execd().sent_at(&refused).unwrap(), None);
    let later = world.tick();
    assert_eq!(
        risk(&mut world, later),
        i128::from(10 * PRICE),
        "the refused BUY counts on no day"
    );
}

// ── OFF stops new risk, never the protection of a held live lot ─────────────

#[test]
fn off_refuses_new_risk_and_still_sends_a_held_live_lots_protective_sell() {
    let mut world = World::new();
    let buy = live_buy(&mut world, "l-held-buy", 10);
    let mut broker = ScriptedVenue::toss_accepting("toss-order-2");
    drive_live(&mut world, &buy, &mut broker, &on()).unwrap();
    world.pump();
    world.intake(
        &buy,
        "toss-fill-1",
        OrderEvent::Fill {
            fill_id: FillId::new("toss-order-2:10").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(1),
        },
    );
    assert_eq!(world.order_state(&buy), "FILLED");

    // The owner turns the account OFF. A new buy is refused at check 5 …
    let listing = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, listing);
    let revision = world.account_revision(ACCOUNT_KR);
    let more = world
        .submit_as(
            plan(
                "W01",
                "l-more",
                "lot-2",
                &kr(),
                Side::Buy,
                5,
                Purpose::Add,
                revision,
                0,
                11,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let mut more_broker = ScriptedVenue::toss_accepting("toss-order-3");
    drive_live(&mut world, &more, &mut more_broker, &off()).unwrap();
    world.pump();
    assert_eq!(more_broker.sends, 0);
    assert!(event_json(&world, &more, "PreflightDenied").contains("APPROVAL_MISSING"));

    // … and the held lot's protective sell goes, carrying the carve-out.
    let listing = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, listing);
    let revision = world.account_revision(ACCOUNT_KR);
    let sell = world
        .submit_as(
            plan(
                "W01",
                "l-protect",
                "lot-1",
                &kr(),
                Side::Sell,
                10,
                Purpose::ProtectiveExit,
                revision,
                0,
                12,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let mut sell_broker = ScriptedVenue::toss_accepting("toss-order-4");
    drive_live(&mut world, &sell, &mut sell_broker, &off()).unwrap();
    world.pump();
    assert_eq!(
        sell_broker.sends, 1,
        "OFF never holds a held lot's protection"
    );
    assert_eq!(world.order_state(&sell), "ACK");
    let passed = event_json(&world, &sell, "PreflightPassed");
    assert!(
        passed.contains("LIVE_APPROVAL_RISK_REDUCING_ONLY"),
        "{passed}"
    );
}

/// LIVE-3 (safety audit M1): the broker holds the owner's 100 shares beside the lot's own 10 — a
/// lot restated from that answer keeps its own 10 (`stock_position::attribute_broker_holding`),
/// which is exactly what check 5 admits while OFF (`live_open`: execd's own fills). The lot's
/// whole protective sell therefore passes OFF; it never carries the owner's shares.
#[test]
fn off_passes_the_lots_own_protective_sell_while_the_broker_also_holds_the_owners_shares() {
    let mut world = World::new();
    let buy = live_buy(&mut world, "l-own-buy", 10);
    let mut broker = ScriptedVenue::toss_accepting("toss-order-7");
    drive_live(&mut world, &buy, &mut broker, &on()).unwrap();
    world.pump();
    world.intake(
        &buy,
        "toss-fill-7",
        OrderEvent::Fill {
            fill_id: FillId::new("toss-order-7:10").unwrap(),
            qty: qty(10),
            price: price(PRICE),
            fee: money(1),
        },
    );
    assert_eq!(world.order_state(&buy), "FILLED");
    // The lot's own shares as the reducer attributes the broker's 110 (the owner's 100 above).
    let own = stock_position::PositionState::open(stock_position::PositionOpen {
        pin: stock_domain::package::PositionPin::new(
            "W01".to_string(),
            "0".repeat(64),
            "1.0.0".to_string(),
            "scn".to_string(),
            1,
            "pm".to_string(),
            "dec".to_string(),
            "W01".to_string(),
        )
        .unwrap(),
        instrument_id: instrument(),
        qty: qty(10),
        avg_price: price(PRICE),
        initial_stop: Some(price(PRICE - 100)),
        initial_risk_1r: money(1_000),
        ladder: stock_position::PlannedLadder::new(Vec::new()).unwrap(),
        sleeve: stock_position::Sleeve::Swing,
        reservation: stock_position::Reservation::new(
            stock_position::ReservationClass::HardReserved,
            qty(0),
            price(PRICE),
        )
        .unwrap(),
        opened_at_seq: stock_domain::time::OrderingKey {
            engine_delivery_seq: 1,
            priority_class: 0,
            source_seq: 1,
            stable_id: "open".to_string(),
        },
        clock_ns: 1,
    })
    .unwrap();
    let (attributed, _) =
        stock_position::attribute_broker_holding(&own, qty(110), money(110 * PRICE)).unwrap();
    assert_eq!(attributed, qty(10));

    let listing = world.mirror();
    world.reconcile(ACCOUNT_KR, 110, listing);
    let revision = world.account_revision(ACCOUNT_KR);
    let sell = world
        .submit_as(
            plan(
                "W01",
                "l-own-protect",
                "lot-1",
                &kr(),
                Side::Sell,
                attributed.raw(),
                Purpose::ProtectiveExit,
                revision,
                0,
                12,
            ),
            ExecutionMode::LimitedLive,
        )
        .unwrap();
    world.pump();
    let mut sell_broker = ScriptedVenue::toss_accepting("toss-order-8");
    drive_live(&mut world, &sell, &mut sell_broker, &off()).unwrap();
    world.pump();
    assert_eq!(
        sell_broker.sends, 1,
        "OFF passes the lot's own protective sell"
    );
    let passed = event_json(&world, &sell, "PreflightPassed");
    assert!(
        passed.contains("LIVE_APPROVAL_RISK_REDUCING_ONLY"),
        "{passed}"
    );
}

// ── the runtime's second link (STAGE-BOUNDARIES §9-5) ───────────────────────

/// With the live execd's link open, a declared live account's intent goes on
/// that link alone — the live execd's own session and book — never to the
/// Shadow/paper execd, and is acknowledged back on it; the primary link and the
/// runtime's readiness are untouched, and a live link that drops leaves the
/// primary connected.
#[test]
fn a_live_accounts_intent_goes_to_the_live_execd_alone() {
    let mut world = World::new();
    let live_dir = Temp::new();
    let now = world.tick();
    world.runtime().enable_live_link(now).unwrap();
    assert!(world.runtime().enable_live_link(now).is_err(), "once");
    let mut live = HostService::open(
        &live_dir.0,
        K::Execd,
        "exec-session.live",
        now,
        world.lease,
        8_000,
    )
    .unwrap();
    let now = world.tick();
    let hello_runtime = world.runtime().begin_live_connection(now).unwrap();
    let hello_live = live.begin_connection(now).unwrap();
    world.runtime().receive_live_frame(hello_live, now).unwrap();
    live.receive_frame(hello_runtime, now).unwrap();
    assert!(world.runtime().live_connected());
    assert_eq!(
        world.runtime().snapshot().live_execution_connected,
        Some(true)
    );
    assert!(world.runtime().snapshot().execution_connected);

    let id = live_buy(&mut world, "l-route", 10);
    assert!(
        world.execd().execution_order(&id).unwrap().is_none(),
        "the Shadow/paper execd never holds a live account's intent"
    );
    let now = world.tick();
    let frames = world.runtime().replay_live(now).unwrap();
    assert_eq!(frames.len(), 1, "one intent on the live link");
    for frame in frames {
        let ack = live
            .receive_frame(frame, now)
            .unwrap()
            .expect("the live execd acknowledges");
        world.runtime().receive_live_frame(ack, now).unwrap();
    }
    let booked = live
        .execution_order(&id)
        .unwrap()
        .expect("the live execd's");
    assert_eq!(booked.handoff.order.account_id(), ACCOUNT_KR);
    let now = world.tick();
    assert!(
        world.runtime().replay_live(now).unwrap().is_empty(),
        "acknowledged on its own link"
    );

    // The live link drops: only it.
    let now = world.tick();
    world
        .runtime()
        .disconnect_live(now, "EXECUTION_PEER_UNAVAILABLE");
    assert!(!world.runtime().live_connected());
    assert_eq!(
        world.runtime().live_fault(),
        Some("EXECUTION_PEER_UNAVAILABLE")
    );
    assert!(world.runtime().snapshot().execution_connected);
    drop(live);
}

/// Without a live link the runtime has one execd, which carries every account
/// (the single-execd world above); a deployment pairs `[[live]]` with the link.
#[test]
fn without_a_live_link_the_primary_carries_every_account() {
    let mut world = World::new();
    assert!(!world.runtime().live_link_enabled());
    assert_eq!(world.runtime().snapshot().live_execution_connected, None);
    let id = live_buy(&mut world, "l-primary", 10);
    assert!(world.execd().execution_order(&id).unwrap().is_some());
    assert_eq!(world.runtime().live_outbox_room().unwrap(), None);
}

/// Safety audit #7 F3: with the live link open, the take-profit lease's
/// renewal rides the live execd's own pings and follows the live link's
/// outbox — a primary outbox the Shadow/paper execd has not taken holds back
/// no live renewal — and the live execd renews only on a newly steered tick:
/// the keepalive's same bytes and a refused tick's pings renew nothing.
#[test]
fn the_live_link_renews_the_take_profit_lease_on_its_own_outbox() {
    let mut world = World::new();
    let live_dir = Temp::new();
    let now = world.tick();
    world.runtime().enable_live_link(now).unwrap();
    let mut live = HostService::open(
        &live_dir.0,
        K::Execd,
        "exec-session.live",
        now,
        world.lease,
        8_000,
    )
    .unwrap();
    let now = world.tick();
    let hello_runtime = world.runtime().begin_live_connection(now).unwrap();
    let hello_live = live.begin_connection(now).unwrap();
    world.runtime().receive_live_frame(hello_live, now).unwrap();
    live.receive_frame(hello_runtime, now).unwrap();
    assert_eq!(live.runtime_steered_at(), None, "nothing steered yet");
    // The primary outbox full: not the outbox the live accounts' frames take.
    let now = world.tick();
    let mut asked = 0;
    while world.runtime().outbox_room().unwrap() > 0 {
        world
            .runtime()
            .request(
                Request::Reconcile {
                    request_id: format!("r-{asked}"),
                },
                now,
            )
            .unwrap();
        asked += 1;
    }
    world.runtime().note_runner_tick(true).unwrap();
    let renewed = world.tick();
    let ping = world.runtime().live_ping().unwrap();
    live.receive_frame(ping.clone(), renewed).unwrap();
    assert_eq!(
        live.runtime_steered_at(),
        Some(renewed.unix_ns),
        "renewed on the live link's own room"
    );
    // The pipe worker's keepalive repeats the same bytes: no renewal.
    let later = world.tick();
    live.receive_frame(ping, later).unwrap();
    assert_eq!(live.runtime_steered_at(), Some(renewed.unix_ns));
    // A refused tick: the next ping carries nothing, the pipe still up.
    world.runtime().note_runner_tick(false).unwrap();
    let ping = world.runtime().live_ping().unwrap();
    let after = world.tick();
    live.receive_frame(ping, after).unwrap();
    assert_eq!(live.runtime_steered_at(), Some(renewed.unix_ns));
    drop(live);
}
