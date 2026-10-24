//! `PAPER` execution goldens (U3): the one path on which an order leaves the
//! process — to a broker's simulated venue (KIS 모의투자), through
//! `HostService::drive_broker_execution` and the `BrokerAdapter` seam.
//!
//! The broker is scripted data, exactly as `ScriptAdapter` scripts the Shadow
//! venue: no network, no credential. What these goldens pin is the order of
//! what becomes durable around the one send, and that nothing — a crash, a
//! restart, a refusal, a lost answer, a re-drive — ever sends an intent twice.

#[path = "support/world.rs"]
mod world;

#[path = "support/paper.rs"]
mod paper;

use std::path::PathBuf;

use paper::*;
use rusqlite::Connection;
use stock_broker_kis::net::service::{LateAnswer, SendAnswer};
use stock_broker_kis::order::OrderOutcome;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_domain::quality::Quality;
use stock_execution::{
    OrderEvent, OrderIntent, OrderRecord, PaperVenue, PaperVenueAuthority, TimeInForce,
};
use stock_host::execution::kis_venue::{
    BALANCE_UNPROVEN, KisPaperVenue, UnknownVerdict, kst_date, unknown_escalate_window,
};
use stock_host::execution::{
    BrokerAdapter, BrokerCancelOutcome, BrokerRefusal, BrokerResolution, BrokerSubmitOutcome,
    CrashPoint, VenueDeny,
};
use stock_position::{FillId, OrderId, Purpose, Side};
use stock_runtime::lifecycle::ServiceKind as K;
use world::*;

// ── the scripted broker ─────────────────────────────────────────────────────

/// What the broker's ledger looked like at the instant a send left.
#[derive(Clone, Debug, PartialEq, Eq)]
struct AtSend {
    attempt_outcome: Option<String>,
    real_submit_count: Option<i64>,
}

struct FakeBroker {
    /// The answer to each send, in call order (the last repeats).
    answers: Vec<BrokerSubmitOutcome>,
    sends: usize,
    cancels: Vec<BrokerCancelOutcome>,
    cancel_sends: usize,
    deny: Option<VenueDeny>,
    /// The order cannot be expressed by the venue (`payload` refuses).
    payload_error: Option<String>,
    /// execution.sqlite, read at the instant of each send.
    ledger: PathBuf,
    at_send: Vec<AtSend>,
}

impl FakeBroker {
    fn new(world: &World, answers: Vec<BrokerSubmitOutcome>) -> FakeBroker {
        FakeBroker {
            answers,
            sends: 0,
            cancels: Vec::new(),
            cancel_sends: 0,
            deny: None,
            payload_error: None,
            ledger: world.dir.0.join("execution.sqlite"),
            at_send: Vec::new(),
        }
    }

    fn accepting(world: &World, odno: &str) -> FakeBroker {
        FakeBroker::new(
            world,
            vec![BrokerSubmitOutcome::Accepted {
                broker_order_id: OrderId::new(odno).unwrap(),
                msg_cd: "40600000".into(),
                broker_org_no: Some("00950".into()),
            }],
        )
    }
}

impl BrokerAdapter for FakeBroker {
    fn venue(&self) -> PaperVenue {
        PaperVenue::KisPaper
    }

    fn admit(&self, _order: &OrderIntent, _purpose: Purpose) -> Result<(), VenueDeny> {
        match &self.deny {
            Some(deny) => Err(deny.clone()),
            None => Ok(()),
        }
    }

    fn payload(&mut self, order: &OrderIntent) -> Result<serde_json::Value, String> {
        if let Some(reason) = &self.payload_error {
            return Err(reason.clone());
        }
        Ok(serde_json::json!({
            "tr_id": "VTTC0012U",
            "body": {"CANO": "********", "ACNT_PRDT_CD": "**", "ORD_QTY": order.qty().raw().to_string()},
        }))
    }

    fn submit(&mut self, order: &OrderIntent, _now_ns: i64) -> BrokerSubmitOutcome {
        let db = Connection::open(&self.ledger).unwrap();
        let attempt_outcome = db
            .query_row(
                "SELECT outcome FROM execution_broker_submits WHERE intent_id=?1",
                [order.intent_id()],
                |r| r.get(0),
            )
            .ok();
        let real_submit_count = db
            .query_row(
                "SELECT real_submit_count FROM execution_would_submits WHERE intent_id=?1",
                [order.intent_id()],
                |r| r.get(0),
            )
            .ok();
        self.at_send.push(AtSend {
            attempt_outcome,
            real_submit_count,
        });
        let index = self.sends.min(self.answers.len() - 1);
        self.sends += 1;
        self.answers[index].clone()
    }

    fn cancel(&mut self, record: &OrderRecord, _now_ns: i64) -> BrokerCancelOutcome {
        self.cancel_sends += 1;
        if self.cancels.is_empty() {
            return BrokerCancelOutcome::Answered(vec![OrderEvent::CancelAck {
                cancelled_qty: record.remaining(),
            }]);
        }
        let index = (self.cancel_sends - 1).min(self.cancels.len() - 1);
        self.cancels[index].clone()
    }
}

fn authority() -> PaperVenueAuthority {
    PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_KR, true, Some("owner"))
}

/// Reconciles the account flat and submits one PAPER BUY of `shares`.
fn paper_buy(world: &mut World, intent: &str, shares: i64) -> String {
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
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
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    id
}

fn drive_paper(
    world: &mut World,
    intent: &str,
    broker: &mut FakeBroker,
    fault: CrashPoint,
) -> Result<(), stock_host::service::HostError> {
    let mut preflight = ScriptAdapter::new(vec![Err("a paper order is never simulated".into())]);
    let now = world.tick();
    let result = world.execd().drive_broker_execution(
        intent,
        &mut preflight,
        broker,
        Some(&authority()),
        now,
        fault,
    );
    assert_eq!(
        preflight.calls, 0,
        "the preflight adapter is never asked to simulate"
    );
    result
}

fn attempt(world: &World, intent: &str) -> (String, Option<String>, Option<String>) {
    world
        .db(K::Execd)
        .query_row(
            "SELECT outcome, broker_order_id, msg_cd FROM execution_broker_submits WHERE intent_id=?1",
            [intent],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
}

fn event_reason(world: &World, intent: &str, kind: &str) -> String {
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

// ── (a) the send order ──────────────────────────────────────────────────────

#[test]
fn the_pending_attempt_is_durable_before_the_one_send_and_the_answer_names_the_order() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-accept", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000032341");
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();

    assert_eq!(broker.sends, 1);
    // At the instant the request left, the attempt was already committed
    // PENDING and the would-submit row already counted the send.
    assert_eq!(
        broker.at_send,
        vec![AtSend {
            attempt_outcome: Some("PENDING".into()),
            real_submit_count: Some(1),
        }]
    );
    assert_eq!(world.order_state(&id), "ACK");
    assert_eq!(
        attempt(&world, &id),
        (
            "ACCEPTED".into(),
            Some("kis-paper:20261012:0000032341".into()),
            Some("40600000".into())
        )
    );
    assert_eq!(
        world.broker_order_id(&id).as_str(),
        "kis-paper:20261012:0000032341"
    );
    let mode: String = world
        .db(K::Execd)
        .query_row(
            "SELECT mode FROM execution_would_submits WHERE intent_id=?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(mode, "PAPER");
    // The runtime holds the order as working, its cash still reserved.
    assert_eq!(world.account(ACCOUNT_KR).reserved, 10 * PRICE + FEE);

    // A re-drive of a working order sends nothing.
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    assert_eq!(broker.sends, 1);
}

// ── (b) restart during a pending order (LIVE-5) ─────────────────────────────

#[test]
fn a_restart_between_the_pending_commit_and_the_send_is_unknown_and_never_sends() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-crash-before", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000001");
    assert!(drive_paper(&mut world, &id, &mut broker, CrashPoint::BeforeAdapter).is_err());
    assert_eq!(broker.sends, 0);
    assert_eq!(attempt(&world, &id).0, "PENDING");

    world.restart_execd();
    world.pump();
    // The broker may or may not hold the order: UNKNOWN, never a resend.
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(attempt(&world, &id).0, "UNKNOWN");
    for _ in 0..3 {
        let _ = drive_paper(&mut world, &id, &mut broker, CrashPoint::None);
    }
    assert_eq!(broker.sends, 0, "a restarted PENDING attempt is never sent");
    // Capital stays held until reconciliation names the order.
    assert_eq!(world.account(ACCOUNT_KR).reserved, 10 * PRICE + FEE);
}

#[test]
fn a_restart_after_the_send_before_its_answer_is_unknown_and_sends_once() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-crash-after", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000002");
    assert!(drive_paper(&mut world, &id, &mut broker, CrashPoint::AfterAdapter).is_err());
    assert_eq!(broker.sends, 1);

    world.restart_execd();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(attempt(&world, &id).0, "UNKNOWN");
    for _ in 0..3 {
        let _ = drive_paper(&mut world, &id, &mut broker, CrashPoint::None);
    }
    assert_eq!(broker.sends, 1, "the one send is the only send");
    // A second restart changes nothing either.
    world.restart_execd();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(broker.sends, 1);
}

// ── (c) ambiguous → UNKNOWN_RECOVERY → resolved by a named match ────────────

#[test]
fn an_ambiguous_send_waits_in_unknown_recovery_until_reconciliation_names_the_order() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-ambiguous", 10);
    let mut broker = FakeBroker::new(
        &world,
        vec![BrokerSubmitOutcome::Ambiguous {
            stage: "timeout".into(),
            code: None,
        }],
    );
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(attempt(&world, &id).0, "UNKNOWN");
    let open: i64 = world.count(
        K::Execd,
        "SELECT count(*) FROM execution_reconcile WHERE resolved_at_ns IS NULL",
    );
    assert!(open >= 1, "the unknown order is an open reconcile finding");

    // Fills arriving for an unknown order are kept, not applied to its state.
    let now = world.tick();
    world
        .execd()
        .intake_execution(
            "notice-early",
            &id,
            OrderEvent::Fill {
                fill_id: FillId::new("kis-paper:early").unwrap(),
                qty: qty(1),
                price: price(PRICE),
                fee: money(1),
            },
            now,
            CrashPoint::None,
        )
        .unwrap();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");

    // Reconciliation's unique match names the order.
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(
            &id,
            &BrokerResolution {
                broker_order_id: Some(OrderId::new("kis-paper:20261012:0000000077").unwrap()),
                observed: OrderState::Ack,
                cumulative_filled: qty(0),
                avg_fill_price: None,
                cancelled: None,
                broker_org_no: Some("00950".into()),
                evidence: "receipt notice".into(),
            },
            now,
        )
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");
    assert_eq!(
        attempt(&world, &id),
        (
            "ACCEPTED".into(),
            Some("kis-paper:20261012:0000000077".into()),
            Some("RECONCILED".into())
        )
    );
    assert_eq!(
        world.count(
            K::Execd,
            "SELECT count(*) FROM execution_reconcile WHERE resolved_at_ns IS NULL"
        ),
        0
    );
    assert_eq!(broker.sends, 1);

    // A resolution is not repeatable: the order left UNKNOWN_RECOVERY.
    let now = world.tick();
    assert!(
        world
            .execd()
            .resolve_broker_unknown(
                &id,
                &BrokerResolution {
                    broker_order_id: Some(OrderId::new("kis-paper:20261012:0000000078").unwrap()),
                    observed: OrderState::Ack,
                    cumulative_filled: qty(0),
                    avg_fill_price: None,
                    cancelled: None,
                    broker_org_no: None,
                    evidence: "second".into(),
                },
                now,
            )
            .is_err()
    );
}

// ── (d) no retry on any error path ──────────────────────────────────────────

#[test]
fn every_refusal_and_a_request_that_never_left_reject_the_order_after_one_send() {
    let cases = [
        (
            BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::PermanentReject,
                code: "40250000".into(),
                msg: "주문가능금액을 초과".into(),
            },
            "PERMANENT_REJECT",
        ),
        (
            BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::RateLimit,
                code: "EGW00201".into(),
                msg: "초당 거래건수를 초과하였습니다.".into(),
            },
            "RATE_LIMIT",
        ),
        (
            BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::Auth,
                code: "EGW00123".into(),
                msg: "기간이 만료된 token".into(),
            },
            "AUTH",
        ),
        (
            BrokerSubmitOutcome::Refused {
                refusal: BrokerRefusal::AccountExpired,
                code: "40910000".into(),
                msg: "모의투자 주문이 불가한 계좌".into(),
            },
            "ACCOUNT_EXPIRED",
        ),
        (
            BrokerSubmitOutcome::NotSent {
                reason: "token cooldown".into(),
            },
            "NOT_SENT",
        ),
    ];
    for (index, (answer, refusal)) in cases.into_iter().enumerate() {
        let mut world = World::new();
        let id = paper_buy(&mut world, &format!("p-refused-{index}"), 10);
        let mut broker = FakeBroker::new(&world, vec![answer]);
        drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
        world.pump();
        assert_eq!(world.order_state(&id), "REJECTED", "{refusal}");
        assert_eq!(attempt(&world, &id).0, "REJECTED", "{refusal}");
        assert!(
            event_reason(&world, &id, "Rejected").contains(refusal),
            "{refusal}"
        );
        // The reservation is released; the runner decides again, as a new intent.
        assert_eq!(world.account(ACCOUNT_KR).reserved, 0, "{refusal}");
        for _ in 0..3 {
            drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
        }
        world.restart_execd();
        let _ = drive_paper(&mut world, &id, &mut broker, CrashPoint::None);
        assert_eq!(broker.sends, 1, "{refusal}: never retried");
    }

    // The ambiguous path: one send, UNKNOWN, never repeated.
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-ambiguous-once", 10);
    let mut broker = FakeBroker::new(
        &world,
        vec![BrokerSubmitOutcome::Ambiguous {
            stage: "read_body".into(),
            code: Some("EGW00215".into()),
        }],
    );
    for _ in 0..3 {
        let _ = drive_paper(&mut world, &id, &mut broker, CrashPoint::None);
    }
    world.restart_execd();
    let _ = drive_paper(&mut world, &id, &mut broker, CrashPoint::None);
    assert_eq!(broker.sends, 1);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
}

// ── the gates in front of the send ──────────────────────────────────────────

#[test]
fn a_paper_order_never_reaches_the_shadow_drive_or_a_send_without_its_authority() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-gates", 10);

    // The Shadow drive refuses it outright: nothing simulated, nothing moved.
    let mut shadow = ScriptAdapter::filling("F-shadow");
    let now = world.tick();
    assert!(
        world
            .execd()
            .drive_execution(&id, &mut shadow, now, CrashPoint::None)
            .is_err()
    );
    assert_eq!(shadow.calls, 0);
    assert_eq!(world.order_state(&id), "INTENT");

    // No authority: preflight check 5 refuses it, and nothing is sent.
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000003");
    let mut preflight = ScriptAdapter::new(vec![Err("never".into())]);
    let now = world.tick();
    world
        .execd()
        .drive_broker_execution(
            &id,
            &mut preflight,
            &mut broker,
            None,
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    assert_eq!(broker.sends, 0);
    assert_eq!(world.order_state(&id), "REJECTED");
    assert!(event_reason(&world, &id, "PreflightDenied").contains("PAPER_AUTHORITY_MISSING"));
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM execution_broker_submits"),
        0
    );

    // KIS_PAPER_SUBMIT=0: the venue's authority is there, its switch off.
    // Check 5 refuses it the same way, and nothing is sent.
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-submit-off", 10);
    let off = PaperVenueAuthority::new(PaperVenue::KisPaper, ACCOUNT_KR, false, Some("owner"));
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000004");
    let mut preflight = ScriptAdapter::new(vec![Err("never".into())]);
    let now = world.tick();
    world
        .execd()
        .drive_broker_execution(
            &id,
            &mut preflight,
            &mut broker,
            Some(&off),
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
    assert_eq!(broker.sends, 0);
    assert_eq!(world.order_state(&id), "REJECTED");
    let denied = event_reason(&world, &id, "PreflightDenied");
    assert!(
        denied.contains("PAPER_AUTHORITY_MISSING") && denied.contains("submit false"),
        "{denied}"
    );
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM execution_broker_submits"),
        0
    );
    // Its reservation is released with the rejection.
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);
}

#[test]
fn a_venue_capability_refusal_is_a_preflight_deny_and_sends_nothing() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-venue", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000004");
    broker.deny = Some(VenueDeny::new(
        "VENUE_INSTRUMENT_NOT_ELIGIBLE",
        "KR:005930 is not on the contest list",
        false,
    ));
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(broker.sends, 0);
    assert_eq!(world.order_state(&id), "REJECTED");
    let reason = event_reason(&world, &id, "PreflightDenied");
    assert!(reason.contains("VENUE_INSTRUMENT_NOT_ELIGIBLE"), "{reason}");
    assert!(reason.contains("VENUE_CAPABILITY"), "{reason}");
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);
}

// ── (f) pushed fills: partial, full, a duplicate ────────────────────────────

#[test]
fn pushed_fills_accumulate_to_filled_and_a_repeated_notice_moves_nothing() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-fills", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000005");
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    let fill = |fill_id: &str, shares: i64| OrderEvent::Fill {
        fill_id: FillId::new(fill_id).unwrap(),
        qty: qty(shares),
        price: price(PRICE),
        fee: money(1),
    };
    world.intake(
        &id,
        "notice-1",
        fill("kis-paper:0000000005:090001:4:1000:1", 4),
    );
    assert_eq!(world.order_state(&id), "PARTIAL");
    // The same notice again, under another event id: one accounting.
    world.intake(
        &id,
        "notice-1-again",
        fill("kis-paper:0000000005:090001:4:1000:1", 4),
    );
    assert_eq!(world.order_state(&id), "PARTIAL");
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 1);
    world.intake(
        &id,
        "notice-2",
        fill("kis-paper:0000000005:090002:6:1000:1", 6),
    );
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(world.count(K::Execd, "SELECT sum(qty_raw) FROM fills"), 10);
    let account = world.account(ACCOUNT_KR);
    assert_eq!(account.deployed, 10 * PRICE);
    assert_eq!(account.reserved, 0);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(broker.sends, 1);
}

// ── cancel: once per episode, never UNKNOWN for a request that did not leave

#[test]
fn a_paper_cancel_is_sent_once_and_a_request_that_did_not_leave_is_asked_again() {
    // A lease that outlives the two-second steps below.
    let lease = stock_domain::sqlite::LeasePolicy::new(10_000_000_000, 2_000_000_000, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    let id = paper_buy(&mut world, "p-cancel", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000006");
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    world.intake(&id, "cancel-requested", OrderEvent::CancelRequested);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");

    // The cancel did not go out (no token): still PENDING_CANCEL, not UNKNOWN.
    broker.cancels = vec![
        BrokerCancelOutcome::NotSent {
            reason: "no usable token".into(),
        },
        BrokerCancelOutcome::Answered(Vec::new()),
        BrokerCancelOutcome::Answered(vec![OrderEvent::CancelAck {
            cancelled_qty: qty(10),
        }]),
    ];
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    assert_eq!(broker.cancel_sends, 1);
    // Asked again only after the re-drive interval.
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    assert_eq!(broker.cancel_sends, 1);
    world.step += 2_000_000_000;
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    assert_eq!(broker.cancel_sends, 2);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    world.step += 2_000_000_000;
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "CANCELLED");
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);

    // A lost cancel answer is UNKNOWN, holding every reservation.
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-cancel-lost", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000007");
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    world.intake(&id, "cancel-requested", OrderEvent::CancelRequested);
    broker.cancels = vec![BrokerCancelOutcome::Ambiguous {
        reason: "cancel answer lost".into(),
    }];
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(world.account(ACCOUNT_KR).reserved, 10 * PRICE + FEE);
}

// ── SB-50-CXL: the cancel of an order whose answer was lost ────────────────

/// A paper BUY acknowledged, then its answer lost: `UNKNOWN_RECOVERY`.
fn paper_buy_unknown(world: &mut World, intent: &str, odno: &str) -> (String, FakeBroker) {
    let id = paper_buy(world, intent, 10);
    let mut broker = FakeBroker::accepting(world, odno);
    drive_paper(world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");
    world.intake(
        &id,
        "answer-lost",
        OrderEvent::Unknown {
            reason: "the notice stream dropped".into(),
        },
    );
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    (id, broker)
}

/// SB-50-CXL (lead 46 2026-10-13): the runtime may cancel an order whose
/// answer was lost; execd sends that cancel once and applies nothing it
/// answers — the order stays `UNKNOWN_RECOVERY` and its reservation held
/// until reconciliation, the answer kept as a finding. Never sent again.
#[test]
fn a_cancel_of_an_unknown_paper_order_is_sent_once_and_applies_nothing() {
    let lease = stock_domain::sqlite::LeasePolicy::new(10_000_000_000, 2_000_000_000, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    let (id, mut broker) = paper_buy_unknown(
        &mut world,
        "p-unknown-cancel",
        "kis-paper:20261013:0000000011",
    );
    let reserved = world.account(ACCOUNT_KR).reserved;

    assert_eq!(world.cancel(&id, "exit withdraws buy"), vec![id.clone()]);
    // The broker refuses it: already filled, or no such order.
    broker.cancels = vec![BrokerCancelOutcome::Answered(vec![
        OrderEvent::CancelRejected,
    ])];
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(broker.cancel_sends, 1);
    assert_eq!(
        world.order_state(&id),
        "UNKNOWN_RECOVERY",
        "an answer under UNKNOWN is evidence only"
    );
    assert_eq!(world.account(ACCOUNT_KR).reserved, reserved);
    let evidence = world.count(
        K::Execd,
        "SELECT count(*) FROM execution_reconcile \
         WHERE reconcile_id LIKE '%:cancel-unknown:%' AND resolved_at_ns IS NULL \
         AND detail LIKE 'CANCEL_UNDER_UNKNOWN_ANSWERED%'",
    );
    assert_eq!(evidence, 1);

    // Never again, however long it stays unknown.
    world.step += 2_000_000_000;
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.step += 2_000_000_000;
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    assert_eq!(broker.cancel_sends, 1);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
}

/// SB-50-CXL condition 1 (lead 46): execd stopped between writing the marker
/// and the venue's answer — whether the cancel left is unknown. The next
/// drive settles the marker `AMBIGUOUS` with a finding and sends nothing.
#[test]
fn a_cancel_left_sending_by_a_stop_is_ambiguous_and_never_sent_again() {
    let mut world = World::new();
    let (id, mut broker) = paper_buy_unknown(
        &mut world,
        "p-unknown-crash",
        "kis-paper:20261013:0000000012",
    );
    assert_eq!(world.cancel(&id, "exit withdraws buy"), vec![id.clone()]);
    assert!(drive_paper(&mut world, &id, &mut broker, CrashPoint::BeforeAdapter).is_err());
    assert_eq!(broker.cancel_sends, 0);

    world.restart_execd();
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    assert_eq!(
        broker.cancel_sends, 0,
        "a SENDING marker is never sent again"
    );
    let marker: String = world
        .db(K::Execd)
        .query_row(
            "SELECT outcome FROM idempotency_keys WHERE idempotency_key LIKE ?1",
            [format!("%cancel-unknown:{id}:%")],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(marker, "AMBIGUOUS");
    let evidence = world.count(
        K::Execd,
        "SELECT count(*) FROM execution_reconcile \
         WHERE detail LIKE 'CANCEL_UNDER_UNKNOWN_AMBIGUOUS%' AND resolved_at_ns IS NULL",
    );
    assert_eq!(evidence, 1);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
}

// ── the KIS paper venue over a scripted broker ──────────────────────────────

fn accepted(odno: &str) -> SendAnswer {
    SendAnswer::Answered {
        request: 1,
        answer: Ok(OrderOutcome::Accepted {
            odno: odno.to_string(),
            org_no: Some("00950".to_string()),
            ord_time: Some("090001".to_string()),
            msg_cd: "40600000".to_string(),
        }),
    }
}

/// One drive of `intent` through the paper venue, preflight scripted.
fn drive_venue(world: &mut World, intent: &str, venue: &mut KisPaperVenue) {
    let authority = venue.authority().clone();
    let mut preflight = ScriptAdapter::new(vec![Err("never".into())]);
    let now = world.tick();
    world
        .execd()
        .drive_broker_execution(
            intent,
            &mut preflight,
            venue,
            Some(&authority),
            now,
            CrashPoint::None,
        )
        .unwrap();
    world.pump();
}

/// Every place `needle` appears in a database file: `table.column` per hit,
/// every column read as text (frames and other blobs included).
fn occurrences(conn: &Connection, needle: &str) -> Vec<String> {
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type='table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut hits = Vec::new();
    for table in tables {
        let columns: Vec<String> = conn
            .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for column in columns {
            let count: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM \"{table}\" WHERE instr(CAST(\"{column}\" AS TEXT), ?1) > 0"
                    ),
                    [needle],
                    |r| r.get(0),
                )
                .unwrap();
            if count > 0 {
                hits.push(format!("{table}.{column}"));
            }
        }
    }
    hits
}

/// (e) The request on the wire carries the paper account number; nothing
/// execd or the runtime writes does — the would-submit payload is the same
/// request with the account masked.
#[test]
fn the_wire_holds_the_account_number_and_no_execution_file_ever_does() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-wire", 10);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted("0000032341"));
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &id, &mut venue);

    assert_eq!(world.order_state(&id), "ACK");
    let date = kst_date(world.now().unix_ns);
    assert_eq!(
        world.broker_order_id(&id).as_str(),
        format!("kis-paper:{date}:0000032341")
    );
    let sent = io.state().sent.clone();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains(&format!("\"CANO\":\"{PAPER_CANO}\"")),
        "{}",
        sent[0]
    );

    let payload: String = world
        .db(K::Execd)
        .query_row(
            "SELECT payload_json FROM execution_would_submits WHERE intent_id=?1",
            [&id],
            |r| r.get(0),
        )
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["tr_id"], "VTTC0012U");
    assert_eq!(payload["body"]["CANO"], "********");
    assert_eq!(payload["body"]["ACNT_PRDT_CD"], "**");
    // Everything else is the wire body, key for key.
    let wire: serde_json::Value = serde_json::from_str(&sent[0]).unwrap();
    for (key, value) in wire.as_object().unwrap() {
        if key != "CANO" && key != "ACNT_PRDT_CD" {
            assert_eq!(&payload["body"][key], value, "{key}");
        }
    }

    for kind in [K::Execd, K::Runtime] {
        assert_eq!(
            occurrences(&world.db(kind), PAPER_CANO),
            Vec::<String>::new(),
            "{kind:?} holds the paper account number"
        );
    }
}

/// (f) Fill notices become fills of the order they name: a partial, a repeat
/// of it (the same fill — dropped by the venue and, after a restart, by the
/// reducer), then the rest. A notice of an order the venue does not know is
/// kept as evidence and applied to nothing.
#[test]
fn notices_fill_the_order_partially_then_fully_and_a_repeated_notice_moves_nothing() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-notices", 10);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted("0000032341"));
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &id, &mut venue);

    let at = world.now().unix_ns;
    io.push_notice(fill_notice("0000032341", 4, "1000", "090001"), at);
    io.push_notice(fill_notice("32341", 4, "1000", "090001"), at);
    io.push_notice(fill_notice("0000099999", 3, "1000", "090001"), at);
    let poll = venue.poll(at);
    assert_eq!(poll.fills.len(), 1, "{poll:?}");
    assert_eq!((poll.duplicates, poll.orphans), (1, 1));
    let first = poll.fills[0].clone();
    assert_eq!(first.intent_id, id);
    let OrderEvent::Fill { fill_id, fee, .. } = &first.event else {
        panic!("{first:?}");
    };
    let date = kst_date(at);
    assert_eq!(
        fill_id.as_str(),
        format!("kis-paper:{date}:32341:090001:4:1000")
    );
    // 4,000 won × 0.0140527% = 0.56 → 1 won, rounded up.
    assert_eq!((fee.raw(), fee.scale()), (1, 0));
    world.intake(&id, &first.event_id, first.event.clone());
    assert_eq!(world.order_state(&id), "PARTIAL");

    io.push_notice(fill_notice("0000032341", 6, "1000", "090002"), at);
    for fill in venue.poll(at).fills {
        world.intake(&fill.intent_id, &fill.event_id, fill.event);
    }
    assert_eq!(world.order_state(&id), "FILLED");
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 2);
    let account = world.account(ACCOUNT_KR);
    assert_eq!(account.deployed, 10 * PRICE);
    assert_eq!(account.reserved, 0);
    assert!(account.conserved(), "{account:?}");

    // A restarted venue, seated from execd's book, hears the first notice
    // again: the same fill id, a duplicate the reducer drops.
    world.restart_execd();
    let mut seated = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    seated.seat(&world.execd().account_book(ACCOUNT_KR, 0).unwrap());
    io.push_notice(fill_notice("0000032341", 4, "1000", "090001"), at);
    let again = seated.poll(at);
    assert_eq!(again.fills.len(), 1);
    assert_eq!(again.fills[0].event, first.event);
    world.intake(&id, &again.fills[0].event_id, again.fills[0].event.clone());
    assert_eq!(world.count(K::Execd, "SELECT count(*) FROM fills"), 2);
    assert_eq!(world.account(ACCOUNT_KR), account);
}

/// FIX-1025 A3: a paper notice is read as KIS's client reads a short record,
/// so a fill binds only when its symbol is the named order's too — a record
/// laid out otherwise is an anomaly, never a fill; `A005930` is the same code.
#[test]
fn a_fill_notice_on_another_symbol_never_fills_the_order_it_names() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-notice-symbol", 10);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted("0000032341"));
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &id, &mut venue);

    let at = world.now().unix_ns;
    let mut shifted = fill_notice("0000032341", 4, "1000", "090001");
    shifted.symbol = "4".to_string();
    io.push_notice(shifted, at);
    let poll = venue.poll(at);
    assert!(poll.fills.is_empty(), "{poll:?}");
    assert!(
        poll.anomalies
            .iter()
            .any(|anomaly| anomaly.contains("states another symbol")),
        "{poll:?}"
    );

    let mut prefixed = fill_notice("0000032341", 4, "1000", "090002");
    prefixed.symbol = "A005930".to_string();
    io.push_notice(prefixed, at);
    let poll = venue.poll(at);
    assert_eq!(poll.fills.len(), 1, "{poll:?}");
    assert_eq!(poll.fills[0].intent_id, id);
}

/// (c) An ambiguous send is named only by a unique match of the broker's
/// evidence: nothing yet waits, then goes to an operator; two candidates go
/// to an operator; one receipt names it; the send's own late answer names it
/// exactly. Nothing is ever sent again.
#[test]
fn an_ambiguous_send_is_named_only_by_a_unique_match_of_the_brokers_evidence() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-match", 10);
    let io = FakeIo::default();
    io.healthy(0, 50_000_000, 0);
    io.push_answer(SendAnswer::Unanswered { request: 7 });
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    assert_eq!(attempt.outcome, "UNKNOWN");
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let at = attempt.attempt_at_ns;
    let date = kst_date(at);

    // Nothing yet: wait — and past the escalation window, an operator.
    assert!(matches!(
        venue.match_unknown(&attempt, &order, None, at + 1),
        UnknownVerdict::Pending(_)
    ));
    assert!(
        !io.state().ccld_requests.is_empty(),
        "the daily orders are asked for"
    );
    assert!(matches!(
        venue.match_unknown(&attempt, &order, None, at + 601_000_000_000),
        UnknownVerdict::ManualIntervention(_)
    ));

    // Two receipts of the same product, side and quantity: an operator's.
    let io_two = FakeIo::default();
    io_two.healthy(0, 50_000_000, 0);
    let mut two = paper_venue(&io_two, ACCOUNT_KR, Ok(universe("005930")));
    io_two.push_notice(receipt_notice("0000000071", 10, false), at + 1);
    io_two.push_notice(receipt_notice("0000000072", 10, false), at + 2);
    // Another quantity and a receipt outside the window are no candidates.
    io_two.push_notice(receipt_notice("0000000073", 9, false), at + 3);
    io_two.push_notice(
        receipt_notice("0000000074", 10, false),
        at + 120_000_000_000,
    );
    two.poll(at + 3);
    assert!(matches!(
        two.match_unknown(&attempt, &order, None, at + 5),
        UnknownVerdict::ManualIntervention(reason) if reason.starts_with("2 broker orders")
    ));

    // One receipt: named, as the broker accepted it; its fills follow.
    let io_one = FakeIo::default();
    io_one.healthy(0, 50_000_000, 0);
    let mut one = paper_venue(&io_one, ACCOUNT_KR, Ok(universe("005930")));
    io_one.push_notice(receipt_notice("0000000077", 10, false), at + 1);
    io_one.push_notice(fill_notice("0000000077", 4, "1000", "090001"), at + 2);
    let early = one.poll(at + 2);
    assert_eq!((early.fills.len(), early.orphans), (0, 1));
    let UnknownVerdict::Resolved(resolution) = one.match_unknown(&attempt, &order, None, at + 5)
    else {
        panic!("a unique receipt names the order");
    };
    let named = format!("kis-paper:{date}:0000000077");
    assert_eq!(
        resolution.broker_order_id.as_ref().map(OrderId::as_str),
        Some(named.as_str())
    );
    assert_eq!(resolution.observed, OrderState::Ack);
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");
    let fills = one.bind(&id, &named, &order.handoff.order).unwrap();
    assert_eq!(
        fills.len(),
        1,
        "the fill that arrived before the order was named"
    );
    world.intake(&id, &fills[0].event_id, fills[0].event.clone());
    assert_eq!(world.order_state(&id), "PARTIAL");

    // The send's own late answer names the order exactly.
    io.state().late.push(LateAnswer {
        request: 7,
        answer: Ok(OrderOutcome::Accepted {
            odno: "0000000088".to_string(),
            org_no: Some("00950".to_string()),
            ord_time: None,
            msg_cd: "40600000".to_string(),
        }),
    });
    venue.poll(at + 6);
    let UnknownVerdict::Resolved(late) = venue.match_unknown(&attempt, &order, None, at + 6) else {
        panic!("the late answer names the order");
    };
    assert_eq!(
        late.broker_order_id.as_ref().map(OrderId::as_str),
        Some(format!("kis-paper:{date}:0000000088").as_str())
    );
    assert_eq!(io.state().sent.len(), 1, "the one send is the only send");
}

/// (i) The contest list gates new risk only: an instrument off the list is
/// refused, an unreadable list holds every entry, and a protective exit
/// passes either way.
#[test]
fn the_contest_list_refuses_entries_off_it_and_never_blocks_an_exit() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-off-list", 10);
    let order = world
        .execd()
        .execution_order(&id)
        .unwrap()
        .unwrap()
        .handoff
        .order;
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);

    let mut off = paper_venue(&io, ACCOUNT_KR, Ok(universe("000660")));
    let deny = off.admit(&order, Purpose::Add).unwrap_err();
    assert_eq!(deny.reason, "VENUE_INSTRUMENT_NOT_ELIGIBLE");
    let unread = paper_venue(&io, ACCOUNT_KR, Err("partition not committed".into()));
    assert_eq!(
        unread.admit(&order, Purpose::Add).unwrap_err().reason,
        "VENUE_UNIVERSE_NOT_READY"
    );
    for purpose in [Purpose::ProtectiveExit, Purpose::Exit, Purpose::Reduce] {
        unread.admit(&order, purpose).unwrap();
        off.admit(&order, purpose).unwrap();
    }
    paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")))
        .admit(&order, Purpose::Add)
        .unwrap();
    // A venue never takes another account's order.
    let other = paper_venue(&io, "KR-PAPER-OTHER", Ok(universe("005930")));
    assert_eq!(
        other
            .admit(&order, Purpose::ProtectiveExit)
            .unwrap_err()
            .reason,
        "VENUE_ACCOUNT_MISMATCH"
    );

    // Through the chain: refused at the gate, nothing sent.
    drive_venue(&mut world, &id, &mut off);
    assert_eq!(world.order_state(&id), "REJECTED");
    assert!(io.state().sent.is_empty());
}

/// A plan of `tif` on the KR account, submitted in `mode` and handed to execd.
fn tif_plan(world: &mut World, intent: &str, tif: TimeInForce, mode: ExecutionMode) -> String {
    world.initialize(&kr());
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let mut planned = plan(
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
    );
    planned.tif = tif;
    let id = world.submit_as(planned, mode).unwrap();
    world.pump();
    id
}

/// `OPG` and `CLS` (STAGE-BOUNDARIES §9-3) are Toss's: the paper venue's
/// order-cash body states `DAY` alone, so either is refused by its own code
/// before anything is sent — a new-risk order quietly, a protective exit with
/// an operator told — and never sent as a `DAY` order.
#[test]
fn a_time_in_force_the_paper_venue_cannot_state_is_refused_by_name() {
    let mut world = World::new();
    let id = tif_plan(&mut world, "p-opg", TimeInForce::Opg, ExecutionMode::Paper);
    let order = world
        .execd()
        .execution_order(&id)
        .unwrap()
        .unwrap()
        .handoff
        .order;
    assert_eq!(order.tif(), TimeInForce::Opg);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    let deny = venue.admit(&order, Purpose::Add).unwrap_err();
    assert_eq!(deny.reason, "VENUE_TIF_UNSUPPORTED");
    assert!(!deny.escalate);
    let deny = venue.admit(&order, Purpose::ProtectiveExit).unwrap_err();
    assert_eq!(deny.reason, "VENUE_TIF_UNSUPPORTED");
    assert!(
        deny.escalate,
        "an exit that can never go as asked is an operator's"
    );

    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "REJECTED");
    let reason = event_reason(&world, &id, "PreflightDenied");
    assert!(reason.contains("VENUE_TIF_UNSUPPORTED"), "{reason}");
    assert!(io.state().sent.is_empty());
}

/// The Shadow venue's would-submit is the KIS order body (`DAY` only): an
/// `OPG` or `CLS` Shadow order is refused by name before preflight — never a
/// payload build that fails on every drive — and nothing is simulated.
#[test]
fn a_time_in_force_the_shadow_venue_cannot_state_is_refused_before_preflight() {
    for (intent, tif) in [("s-opg", TimeInForce::Opg), ("s-cls", TimeInForce::Cls)] {
        let mut world = World::new();
        let id = tif_plan(&mut world, intent, tif, ExecutionMode::Shadow);
        let mut adapter = ScriptAdapter::filling("f-never");
        world.drive(&id, &mut adapter).unwrap();
        world.pump();
        assert_eq!(world.order_state(&id), "REJECTED", "{tif:?}");
        assert_eq!((adapter.calls, adapter.payloads), (0, 0), "{tif:?}");
        let reason = event_reason(&world, &id, "PreflightDenied");
        assert!(reason.contains("VENUE_TIF_UNSUPPORTED"), "{reason}");
        assert!(reason.contains(tif.code()), "{reason}");
    }
}

/// The account's cash, for the runner: absent is `MISSING` with no figure,
/// never zero; a fresh answer is `HEALTHY` and usable until its validity; an
/// expired paper account degrades it and takes the venue's order capability.
#[test]
fn broker_cash_reaches_the_runtime_with_its_absence_and_age_stated() {
    let mut world = World::new();
    world.initialize(&kr());
    let io = FakeIo::default();
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));

    let now = world.tick();
    let missing = venue.cash_observation(now.unix_ns);
    assert_eq!(missing.quality, Quality::Missing);
    assert_eq!(missing.orderable_cash, None);
    assert_eq!(missing.valid_until_ns, now.unix_ns);
    assert!(
        world
            .execd()
            .publish_broker_cash(missing.clone(), now)
            .unwrap()
    );
    world.pump();
    let held = world.runtime().broker_cash(ACCOUNT_KR).cloned().unwrap();
    assert_eq!(held, missing);
    assert!(!held.usable_at(now.unix_ns));

    io.healthy(now.unix_ns, 48_000_000, 0);
    let now = world.tick();
    let fresh = venue.cash_observation(now.unix_ns);
    assert_eq!(fresh.quality, Quality::Healthy);
    assert_eq!(
        fresh.orderable_cash.map(|cash| cash.raw()),
        Some(48_000_000)
    );
    assert_eq!(fresh.deposit.map(|cash| cash.raw()), Some(48_000_000));
    assert_eq!(fresh.source_tr, "VTTC8908R");
    assert!(venue.cash_due(&fresh));
    assert_eq!(
        venue.status(now.unix_ns).broker_cash,
        None,
        "the status states only a published observation"
    );
    venue.note_published(&fresh);
    assert!(!venue.cash_due(&fresh), "nothing new to say");
    // The status (and the status file written on its change) carries the
    // observation the runner was sent, with the notice channel and the
    // account truth preflight reads.
    let status = venue.status(now.unix_ns);
    assert_eq!(status.broker_cash.as_ref(), Some(&fresh));
    assert!(status.notices_connected.is_some());
    assert_eq!(
        status.account_truth,
        Some(if status.notices_connected == Some(true) {
            Quality::Healthy
        } else {
            Quality::Degraded
        })
    );
    let line = serde_json::to_value(&status).unwrap();
    assert_eq!(line["broker_cash"]["orderable_cash"]["raw"], 48_000_000);
    assert_eq!(line["broker_cash"]["quality"], "HEALTHY");
    let later = venue.status(now.unix_ns + 1_000_000_000);
    assert_eq!(
        later, status,
        "a refresh that restates the figure leaves the status unchanged"
    );
    assert!(
        world
            .execd()
            .publish_broker_cash(fresh.clone(), now)
            .unwrap()
    );
    world.pump();
    let held = world.runtime().broker_cash(ACCOUNT_KR).cloned().unwrap();
    assert!(held.usable_at(now.unix_ns));
    assert!(!held.usable_at(held.valid_until_ns + 1));

    // Past the venue's tolerance: STALE, with the figure still stated.
    let stale = venue.cash_observation(now.unix_ns + 31_000_000_000);
    assert_eq!(stale.quality, Quality::Stale);
    assert_eq!(
        stale.orderable_cash.map(|cash| cash.raw()),
        Some(48_000_000)
    );

    // An expired paper account: the venue cannot take orders.
    let id = paper_buy_on(&mut world, "p-expired", 10);
    io.push_answer(SendAnswer::Answered {
        request: 2,
        answer: Ok(OrderOutcome::AccountExpired {
            msg_cd: "40910000".to_string(),
            msg: "모의투자 주문이 불가한 계좌".to_string(),
        }),
    });
    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "REJECTED");
    assert!(venue.order_capability().is_err());
    let degraded = venue.cash_observation(world.now().unix_ns);
    assert_eq!(degraded.quality, Quality::Degraded);
    let status = venue.status(world.now().unix_ns);
    assert!(!status.order_capability && !status.new_risk_ready);
}

/// Submits one PAPER BUY on an account already initialized.
fn paper_buy_on(world: &mut World, intent: &str, shares: i64) -> String {
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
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
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    id
}

/// A cancel through the venue: one `order-rvsecncl` per episode, nothing sent
/// again while it is in flight, and the order cancelled only once the
/// broker's notice confirms the remainder.
#[test]
fn a_venue_cancel_is_sent_once_and_confirmed_by_the_brokers_notice() {
    let lease = stock_domain::sqlite::LeasePolicy::new(10_000_000_000, 2_000_000_000, 5_000);
    let mut world = World::with_lease(lease.unwrap());
    let id = paper_buy(&mut world, "p-venue-cancel", 10);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted("0000032341"));
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &id, &mut venue);
    world.intake(&id, "cancel-requested", OrderEvent::CancelRequested);

    io.state().rvse_answers.push_back(accepted("0000032399"));
    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    let sent = io.state().rvse_sent.clone();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].contains("\"ORGN_ODNO\":\"0000032341\""),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].contains("\"KRX_FWDG_ORD_ORGNO\":\"00950\""),
        "{}",
        sent[0]
    );
    assert!(
        sent[0].contains("\"RVSE_CNCL_DVSN_CD\":\"02\""),
        "{}",
        sent[0]
    );
    assert!(sent[0].contains("\"ORD_QTY\":\"10\""), "{}", sent[0]);

    // Asked again later: nothing confirmed, nothing sent again.
    world.step += 2_000_000_000;
    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    assert_eq!(io.state().rvse_sent.len(), 1);

    io.push_notice(
        cancel_confirmed("0000032399", "0000032341", 10),
        world.now().unix_ns,
    );
    venue.poll(world.now().unix_ns);
    world.step += 2_000_000_000;
    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "CANCELLED");
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);
    assert_eq!(io.state().rvse_sent.len(), 1);
}

// ── the contest list from the lake ──────────────────────────────────────────

const LAKE_CONTEST: stock_host::execution::kis_venue::ContestDefinition =
    stock_host::execution::kis_venue::ContestDefinition {
        contest_id: "lake_golden",
        base_date: "2026-09-21",
        indexes: &[("KOSPI200", 2), ("KOSDAQ150", 1)],
    };

/// One constituent edge of the stored contest list, as the removed KRX collector wrote it
/// (`krx_index_constituents.py`, deleted 2026-10-18 for terms — the stored list stays).
struct Constituent {
    index: &'static str,
    code: &'static str,
    sha: String,
    at_ns: i64,
    revision: u32,
}

fn commit_constituents(root: &std::path::Path, edges: &[Constituent], kind: &str) {
    use sha2::{Digest, Sha256};
    use stock_domain::canonical::{RelationRow, relations_batch};
    /// `(edge id, source edge id, src node, dst node, attrs digest,
    /// supersedes, attrs)` — the owned text a `RelationRow` borrows.
    type Owned = (
        String,
        String,
        String,
        String,
        Vec<u8>,
        Option<String>,
        String,
    );
    let owned: Vec<Owned> = edges
        .iter()
        .map(|edge| {
            let attrs = serde_json::json!({
                "base_date": "2026-09-21",
                "code": edge.code,
                "index": edge.index,
                "response_sha256": edge.sha,
            })
            .to_string();
            let digest = Sha256::digest(attrs.as_bytes()).to_vec();
            let edge_id = format!("krx_index:{}:{}:r{}", edge.index, edge.code, edge.revision);
            let supersedes = (edge.revision > 0).then(|| {
                format!(
                    "krx_index:{}:{}:r{}",
                    edge.index,
                    edge.code,
                    edge.revision - 1
                )
            });
            (
                edge_id,
                format!("{}:2026-09-21:{}", edge.index, edge.code),
                format!("krx_index:{}", edge.index),
                format!("krx:{}", edge.code),
                digest,
                supersedes,
                attrs,
            )
        })
        .collect();
    let rows: Vec<RelationRow<'_>> = owned
        .iter()
        .zip(edges)
        .map(
            |((edge_id, source_edge_id, src, dst, digest, supersedes, attrs), edge)| RelationRow {
                edge_id,
                source_id: "krx_index",
                source_edge_id,
                relation_kind: "OTHER",
                source_relation_kind: Some(kind),
                src_node: src,
                src_instrument_id: None,
                dst_node: dst,
                dst_instrument_id: None,
                period: "2026-09-21",
                weight_raw: None,
                weight_scale: None,
                occurred_at_ns: None,
                available_at_ns: Some(edge.at_ns),
                available_date: None,
                availability_policy: "EXACT",
                ingested_at_ns: edge.at_ns,
                revision: edge.revision,
                supersedes: supersedes.as_deref(),
                attrs_json: attrs,
                attrs_sha256: digest,
                quality: "HEALTHY",
            },
        )
        .collect();
    let batch = relations_batch(&rows).unwrap();
    let partition = stock_domain::lake::relations_partition_segment("krx_index", 2026).unwrap();
    stock_lake::commit::commit_partition(&stock_lake::commit::CommitRequest {
        root,
        dataset: "relations",
        partition: &partition,
        batches: &[batch],
        schema_version: stock_lake::schema::RELATIONS_V1,
        key_columns: &["edge_id"],
        expected_prev: 0,
        writer_id: "golden-contest",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .unwrap();
}

/// The list is the newest response of each index (a code a later response
/// dropped stays out), at the exact counts — and an uncommitted partition or
/// a count off the contract is an error, never a partial list.
#[test]
fn the_contest_list_is_read_from_the_lake_at_its_exact_counts() {
    use stock_host::execution::kis_venue::load_contest_universe;
    let root = Temp::new();
    assert!(
        load_contest_universe(&root.0, &LAKE_CONTEST).is_err(),
        "not committed"
    );

    let (first, second) = (1_790_000_000_000_000_000, 1_790_000_100_000_000_000);
    let a = "a".repeat(64);
    let b = "b".repeat(64);
    let c = "c".repeat(64);
    let edge = |index, code, sha: &String, at_ns, revision| Constituent {
        index,
        code,
        sha: sha.clone(),
        at_ns,
        revision,
    };
    commit_constituents(
        &root.0,
        &[
            // The first KOSPI200 response named three codes; the later one two.
            edge("KOSPI200", "005930", &a, first, 0),
            edge("KOSPI200", "000660", &a, first, 0),
            edge("KOSPI200", "035420", &a, first, 0),
            edge("KOSPI200", "005930", &b, second, 1),
            edge("KOSPI200", "000660", &b, second, 1),
            edge("KOSDAQ150", "247540", &c, first, 0),
        ],
        "INDEX_CONSTITUENT",
    );
    let list = load_contest_universe(&root.0, &LAKE_CONTEST).unwrap();
    assert_eq!(list.len(), 3);
    assert!(list.contains("005930") && list.contains("000660") && list.contains("247540"));
    assert!(!list.contains("035420"), "dropped by the newest response");
    assert_eq!(list.generation(), 1);

    // The real contract's counts are not this partition's: an error.
    assert!(
        load_contest_universe(&root.0, &stock_host::execution::kis_venue::HANTOO_MTB_2026).is_err()
    );
}

/// A paper order working at the broker when execd restarts: its notices of
/// the downtime were never heard, so it waits in `UNKNOWN_RECOVERY` — never
/// sent again — until the broker's daily-order row of its order number says
/// what it became.
#[test]
fn a_working_paper_order_across_a_restart_waits_for_the_brokers_row() {
    use stock_broker_kis::net::service::Stamped;
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-working-restart", 10);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted("0000032341"));
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "ACK");

    world.restart_execd();
    world.pump();
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    assert_eq!(attempt.outcome, "ACCEPTED", "the acceptance stays on file");
    assert_eq!(world.account(ACCOUNT_KR).reserved, 10 * PRICE + FEE);
    let mut seated = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    seated.seat(&world.execd().account_book(ACCOUNT_KR, 0).unwrap());
    drive_venue(&mut world, &id, &mut seated);
    assert_eq!(io.state().sent.len(), 1, "never sent again");

    // No row yet: it waits.
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let at = attempt.attempt_at_ns;
    assert!(matches!(
        seated.match_unknown(&attempt, &order, None, at + 1),
        UnknownVerdict::Pending(_)
    ));
    // The broker's row: accepted, nothing filled, nothing cancelled.
    let date = kst_date(at);
    io.state().cache.daily_ccld = Some(Stamped {
        value: daily_ccld(
            &date,
            vec![vec![
                ("odno", "0000032341"),
                ("orgn_odno", ""),
                ("pdno", "005930"),
                ("sll_buy_dvsn_cd", "02"),
                ("ord_qty", "10"),
                ("ord_tmd", "090001"),
                ("tot_ccld_qty", "0"),
                ("cncl_yn", "N"),
                ("avg_prvs", "0"),
            ]],
        ),
        at_ns: at + 2,
    });
    let UnknownVerdict::Resolved(resolution) = seated.match_unknown(&attempt, &order, None, at + 3)
    else {
        panic!("the row names the order");
    };
    assert_eq!(resolution.observed, OrderState::Ack);
    assert_eq!(resolution.cumulative_filled.raw(), 0);
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");
    assert_eq!(
        world.execd().broker_attempt(&id).unwrap().unwrap().outcome,
        "ACCEPTED"
    );
    assert_eq!(io.state().sent.len(), 1);
}

// ── SB-48 3(b): the broker's balance against execd's book ───────────────────

/// A paper BUY of 10 the broker accepted as `odno` (`ACK`), over `io` healthy
/// and holding nothing, and the venue that sent it.
fn accepted_buy(
    world: &mut World,
    intent: &str,
    odno: &str,
    io: &FakeIo,
) -> (String, KisPaperVenue) {
    let id = paper_buy(world, intent, 10);
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted(odno));
    let mut venue = paper_venue(io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(world, &id, &mut venue);
    assert_eq!(world.order_state(&id), "ACK");
    (id, venue)
}

/// Execd restarted under `intent` — `UNKNOWN_RECOVERY`, its acceptance on
/// file — and a venue seated from execd's book over the same broker.
fn reseated(world: &mut World, io: &FakeIo, intent: &str) -> KisPaperVenue {
    world.restart_execd();
    world.pump();
    assert_eq!(world.order_state(intent), "UNKNOWN_RECOVERY");
    let mut seated = paper_venue(io, ACCOUNT_KR, Ok(universe("005930")));
    seated.seat(&world.execd().account_book(ACCOUNT_KR, 0).unwrap());
    seated
}

/// The broker's daily orders of `date` answered at `at_ns`, listing none —
/// what paper has been seen to answer (6ed5d3c48).
fn rowless_daily_orders(io: &FakeIo, date: &str, at_ns: i64) {
    io.state().cache.daily_ccld = Some(stock_broker_kis::net::service::Stamped {
        value: daily_ccld(date, Vec::new()),
        at_ns,
    });
}

/// SB-48 3(b) (lead 46 2026-10-13): a restarted paper order whose daily-order
/// row never comes is read against the broker's balance and execd's book. A
/// balance from before the question proves nothing; one after it holding what
/// the book holds says nothing moved unheard — the order is as execd last
/// knew it, still working (`ACK`), with no row at all — and it is never sent
/// again.
#[test]
fn a_restarted_paper_order_is_named_by_a_balance_that_agrees_with_the_book() {
    let mut world = World::new();
    let io = FakeIo::default();
    let (id, _venue) = accepted_buy(&mut world, "p-balance-agrees", "0000032341", &io);
    let mut seated = reseated(&mut world, &io, &id);
    drive_venue(&mut world, &id, &mut seated);
    assert_eq!(io.state().sent.len(), 1, "never sent again");

    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let now = world.now();
    let holding = world
        .execd()
        .book_holding(ACCOUNT_KR, "KR:005930", &id, now)
        .unwrap();
    assert_eq!(
        (holding.qty, holding.working.clone(), holding.cancel_open),
        (Some(0), vec![id.clone()], false)
    );
    let at = attempt.attempt_at_ns;
    assert!(
        matches!(
            seated.match_unknown(&attempt, &order, Some(&holding), at + 1),
            UnknownVerdict::Pending(_)
        ),
        "the balance answered before the question"
    );
    io.healthy(at + 2, 50_000_000, 0);
    let UnknownVerdict::Resolved(resolution) =
        seated.match_unknown(&attempt, &order, Some(&holding), at + 3)
    else {
        panic!("the balance names the order");
    };
    assert_eq!(resolution.observed, OrderState::Ack);
    assert_eq!(resolution.cumulative_filled.raw(), 0);
    assert_eq!(resolution.cancelled, None);
    assert_eq!(
        resolution
            .broker_order_id
            .as_ref()
            .map(|named| named.as_str().to_owned()),
        Some(format!("kis-paper:{}:0000032341", kst_date(at)))
    );
    assert!(
        resolution.evidence.contains("VTTC8434R"),
        "{}",
        resolution.evidence
    );
    assert!(
        !io.state().ccld_requests.is_empty(),
        "the daily orders were asked for"
    );
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "ACK");
    assert_eq!(io.state().sent.len(), 1);
}

/// SB-48 3(b): a balance holding what execd's book does not — shares moved
/// unheard, at prices the balance does not state — waits like any unanswered
/// question while no daily-order answer has come; once one comes without the
/// order's row it is an operator's at once (`BALANCE_UNPROVEN`), long before
/// the escalation window, never filled from the balance and never sent again.
#[test]
fn a_balance_that_contradicts_the_book_is_an_operators_once_the_rows_omit_the_order() {
    let mut world = World::new();
    let io = FakeIo::default();
    let (id, _venue) = accepted_buy(&mut world, "p-balance-differs", "0000032341", &io);
    let mut seated = reseated(&mut world, &io, &id);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let now = world.now();
    let holding = world
        .execd()
        .book_holding(ACCOUNT_KR, "KR:005930", &id, now)
        .unwrap();
    let at = attempt.attempt_at_ns;
    assert!(matches!(
        seated.match_unknown(&attempt, &order, Some(&holding), at + 1),
        UnknownVerdict::Pending(_)
    ));
    // Four shares the book never heard of.
    io.healthy(at + 2, 50_000_000, 4);
    assert!(
        matches!(
            seated.match_unknown(&attempt, &order, Some(&holding), at + 3),
            UnknownVerdict::Pending(_)
        ),
        "no daily-order answer yet: it waits"
    );
    rowless_daily_orders(&io, &kst_date(at), at + 4);
    let manual_at = at + 5;
    let UnknownVerdict::ManualIntervention(reason) =
        seated.match_unknown(&attempt, &order, Some(&holding), manual_at)
    else {
        panic!("the rows omit the order and the balance cannot say: an operator's");
    };
    assert!(reason.starts_with(BALANCE_UNPROVEN), "{reason}");
    assert!(reason.contains("holds 4 shares"), "{reason}");
    assert!(
        manual_at < at + unknown_escalate_window(Side::Buy, 600_000_000_000),
        "at once, not after the window"
    );
    assert!(
        seated
            .manual_intervention()
            .get(&id)
            .is_some_and(|listed| listed.starts_with(BALANCE_UNPROVEN)),
        "{:?}",
        seated.manual_intervention()
    );
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
    assert_eq!(io.state().sent.len(), 1);
}

/// SB-48 3(b): a cancel sent on the order's own date and never answered — the
/// balance cannot tell a cancel that landed from one that did not, even when
/// it holds what the book holds — is an operator's at once when the rows omit
/// the order, never `CANCELLED` on that ground.
#[test]
fn an_unanswered_cancel_on_its_own_date_is_an_operators_however_the_balance_agrees() {
    let mut world = World::new();
    let io = FakeIo::default();
    let (id, _venue) = accepted_buy(&mut world, "p-balance-cancel", "0000032341", &io);
    assert_eq!(world.cancel(&id, "exit withdraws buy"), vec![id.clone()]);
    assert_eq!(world.order_state(&id), "PENDING_CANCEL");
    let mut seated = reseated(&mut world, &io, &id);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let now = world.now();
    let holding = world
        .execd()
        .book_holding(ACCOUNT_KR, "KR:005930", &id, now)
        .unwrap();
    assert_eq!((holding.qty, holding.cancel_open), (Some(0), true));
    let at = attempt.attempt_at_ns;
    assert!(matches!(
        seated.match_unknown(&attempt, &order, Some(&holding), at + 1),
        UnknownVerdict::Pending(_)
    ));
    io.healthy(at + 2, 50_000_000, 0);
    assert!(
        matches!(
            seated.match_unknown(&attempt, &order, Some(&holding), at + 3),
            UnknownVerdict::Pending(_)
        ),
        "no daily-order answer yet: it waits"
    );
    rowless_daily_orders(&io, &kst_date(at), at + 4);
    let manual_at = at + 5;
    let UnknownVerdict::ManualIntervention(reason) =
        seated.match_unknown(&attempt, &order, Some(&holding), manual_at)
    else {
        panic!("a cancel the balance cannot judge: an operator's");
    };
    assert!(reason.starts_with(BALANCE_UNPROVEN), "{reason}");
    assert!(reason.contains("cancel"), "{reason}");
    assert!(
        manual_at < at + unknown_escalate_window(Side::Buy, 600_000_000_000),
        "at once, not after the window"
    );
    assert_eq!(world.order_state(&id), "UNKNOWN_RECOVERY");
}

/// SB-48 3(b): past the order's trade date a `DAY` order no longer works at
/// the broker. A balance holding what the book holds — the four shares its
/// notices filled — says nothing more filled: the remainder expired
/// (`CANCELLED`, six), the four kept.
#[test]
fn past_its_trade_date_a_balance_that_agrees_expires_the_remainder_and_keeps_the_fills() {
    let mut world = World::new();
    let io = FakeIo::default();
    let (id, mut venue) = accepted_buy(&mut world, "p-balance-expired", "0000032341", &io);
    let heard = world.now().unix_ns;
    io.push_notice(fill_notice("0000032341", 4, "1000", "090001"), heard);
    for fill in venue.poll(heard).fills {
        world.intake(&fill.intent_id, &fill.event_id, fill.event);
    }
    assert_eq!(world.order_state(&id), "PARTIAL");
    let mut seated = reseated(&mut world, &io, &id);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let now = world.now();
    let holding = world
        .execd()
        .book_holding(ACCOUNT_KR, "KR:005930", &id, now)
        .unwrap();
    assert_eq!(holding.qty, Some(4));
    let at = attempt.attempt_at_ns;
    assert!(matches!(
        seated.match_unknown(&attempt, &order, Some(&holding), at + 1),
        UnknownVerdict::Pending(_)
    ));
    // The clock the venue is asked on, not the world's (its lease is short).
    let end = seated
        .day_end_ns(&kst_date(at))
        .expect("the trade date's end");
    io.healthy(end + 1, 50_000_000, 4);
    let UnknownVerdict::Resolved(resolution) =
        seated.match_unknown(&attempt, &order, Some(&holding), end + 2)
    else {
        panic!("past the date the balance names the order");
    };
    assert_eq!(resolution.observed, OrderState::Cancelled);
    assert_eq!(resolution.cumulative_filled.raw(), 4);
    assert_eq!(resolution.cancelled.map(|qty| qty.raw()), Some(6));
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(&id, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "CANCELLED");
    let account = world.account(ACCOUNT_KR);
    assert_eq!(account.deployed, 4 * PRICE);
    assert_eq!(account.reserved, 0);
    assert!(account.conserved(), "{account:?}");
    assert_eq!(io.state().sent.len(), 1);
}

/// SB-48 3(b): with two orders of the pair working at the broker the balance
/// cannot say which moved — no evidence, even agreeing with the book and with
/// the rows omitting the order: it waits as before, nobody's yet.
#[test]
fn two_working_orders_of_one_pair_make_the_balance_no_evidence() {
    let mut world = World::new();
    let io = FakeIo::default();
    let (id, mut venue) = accepted_buy(&mut world, "p-balance-two-a", "0000032341", &io);
    // A second buy of the pair, on truth restated with the first working.
    let orders = world.mirror();
    world.reconcile(ACCOUNT_KR, 0, orders);
    let revision = world.account_revision(ACCOUNT_KR);
    let other = world
        .submit_as(
            plan(
                "W01",
                "p-balance-two-b",
                "lot-2",
                &kr(),
                Side::Buy,
                10,
                Purpose::Add,
                revision,
                0,
                11,
            ),
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    io.push_answer(accepted("0000032342"));
    drive_venue(&mut world, &other, &mut venue);
    assert_eq!(world.order_state(&other), "ACK");

    let mut seated = reseated(&mut world, &io, &id);
    let attempt = world.execd().broker_attempt(&id).unwrap().unwrap();
    let order = world.execd().execution_order(&id).unwrap().unwrap();
    let now = world.now();
    let holding = world
        .execd()
        .book_holding(ACCOUNT_KR, "KR:005930", &id, now)
        .unwrap();
    assert_eq!(holding.working, vec![id.clone(), other.clone()]);
    let at = attempt.attempt_at_ns;
    assert!(matches!(
        seated.match_unknown(&attempt, &order, Some(&holding), at + 1),
        UnknownVerdict::Pending(_)
    ));
    io.healthy(at + 2, 50_000_000, 0);
    rowless_daily_orders(&io, &kst_date(at), at + 2);
    let UnknownVerdict::Pending(why) =
        seated.match_unknown(&attempt, &order, Some(&holding), at + 3)
    else {
        panic!("two working orders: the balance is no evidence, it waits");
    };
    assert!(
        why.contains("the balance is no evidence: 2 orders of the pair work at the broker"),
        "the cause is stated: {why}"
    );
    assert!(seated.manual_intervention().is_empty());
    assert_eq!(io.state().sent.len(), 2);
}

/// The runner hears a cash figure when it changes, and otherwise at half its
/// validity — not on every account refresh.
#[test]
fn broker_cash_is_published_on_change_and_as_a_heartbeat() {
    let io = FakeIo::default();
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    io.healthy(1_000, 48_000_000, 0);
    let first = venue.cash_observation(2_000);
    assert!(venue.cash_due(&first));
    venue.note_published(&first);
    // A refresh that restates the figure: not due.
    io.healthy(5_000_000_000, 48_000_000, 0);
    assert!(!venue.cash_due(&venue.cash_observation(5_000_000_001)));
    // Another figure: due.
    io.healthy(6_000_000_000, 47_000_000, 0);
    assert!(venue.cash_due(&venue.cash_observation(6_000_000_001)));
    // The same figure, half the validity (60 s) after the last frame: due.
    io.healthy(29_000_000_000, 48_000_000, 0);
    assert!(venue.cash_due(&venue.cash_observation(30_000_002_000)));
}

/// U5c: the observation states what its fresh balance answer holds, so the
/// runner opens a paper ledger only on an account known to hold nothing — a
/// row sold flat today counts as none held, a row whose quantity does not
/// read makes the holdings unknown (never none), a balance past the cash
/// tolerance states nothing — and a change of it is worth a frame. An
/// observation without a balance is the frame it always was.
#[test]
fn broker_cash_states_what_its_fresh_balance_holds() {
    let io = FakeIo::default();
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    let without = venue.cash_observation(2_000);
    assert_eq!(without.balance, None);
    assert!(
        !serde_json::to_string(&without).unwrap().contains("balance"),
        "no balance, no key"
    );

    io.healthy(1_000, 48_000_000, 0);
    let flat = venue.cash_observation(2_000);
    let facts = flat.balance.clone().expect("a fresh balance");
    assert_eq!(
        (
            facts.source_tr.as_str(),
            facts.as_of_ns,
            facts.held_instruments
        ),
        ("VTTC8434R", 1_000, Some(0))
    );
    venue.note_published(&flat);

    io.healthy(3_000, 48_000_000, 10);
    let holding = venue.cash_observation(4_000);
    assert_eq!(holding.held_instruments(), Some(1));
    assert!(venue.cash_due(&holding), "the holdings changed");

    // A row sold flat today holds nothing; a row that does not read is not
    // "none held".
    let mut rows = balance(48_000_000, 10);
    rows.holdings[0].hldg_qty = Some(0);
    io.state().cache.balance = Some(stock_broker_kis::net::service::Stamped {
        value: rows.clone(),
        at_ns: 5_000,
    });
    assert_eq!(venue.cash_observation(6_000).held_instruments(), Some(0));
    rows.holdings[0].hldg_qty = None;
    io.state().cache.balance = Some(stock_broker_kis::net::service::Stamped {
        value: rows,
        at_ns: 5_000,
    });
    let unknown = venue.cash_observation(6_000);
    assert!(unknown.balance.is_some());
    assert_eq!(unknown.held_instruments(), None);

    // Past the venue's cash tolerance (30 s) the balance states nothing.
    io.healthy(10_000, 48_000_000, 0);
    assert_eq!(venue.cash_observation(31_000_010_001).balance, None);
}

/// The contest return's figure: a fresh balance answer's 총평가금액
/// (`tot_evlu_amt`) rides beside its holdings, exactly as the broker stated
/// it — not the 예수금, which still holds a buy until it settles (the
/// `inquire_balance_with_holding.json` figures: `dnca_tot_amt` 100,403,738
/// with the day's 72,600 buy in it, `tot_evlu_amt` 100,403,728 =
/// `prvs_rcdl_excc_amt` 100,331,128 + `scts_evlu_amt` 72,600). An answer
/// that states no total carries no key: the frame it always was.
#[test]
fn broker_cash_carries_the_balances_total_eval() {
    let io = FakeIo::default();
    let venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    io.healthy(1_000, 48_000_000, 10);
    let mut rows = balance(100_403_738, 10);
    let summary = rows.summary.as_mut().unwrap();
    summary.prvs_rcdl_excc_amt = Some(decimal("100331128"));
    summary.scts_evlu_amt = Some(decimal("72600"));
    summary.tot_evlu_amt = Some(decimal("100403728"));
    io.state().cache.balance = Some(stock_broker_kis::net::service::Stamped {
        value: rows,
        at_ns: 1_000,
    });
    let cash = venue.cash_observation(2_000);
    assert_eq!(cash.deposit.map(|m| m.raw()), Some(100_403_738));
    let facts = cash.balance.clone().expect("a fresh balance");
    assert_eq!(
        (facts.source_tr.as_str(), facts.as_of_ns),
        ("VTTC8434R", 1_000)
    );
    assert_eq!(facts.total_eval.map(|m| m.raw()), Some(100_403_728));
    let line = serde_json::to_value(&cash).unwrap();
    assert_eq!(line["balance"]["total_eval"]["raw"], 100_403_728);
    let back: stock_host::execution::BrokerCashObservation = serde_json::from_value(line).unwrap();
    assert_eq!(back, cash, "the frame reads back as sent");

    io.healthy(3_000, 48_000_000, 10);
    let none = venue.cash_observation(4_000);
    assert_eq!(none.balance.as_ref().unwrap().total_eval, None);
    assert!(
        !serde_json::to_string(&none).unwrap().contains("total_eval"),
        "no total, no key"
    );
}

// ── (FX) the paper audit at the chain ───────────────────────────────────────

/// F-4: a would-submit row that cannot take the send (another payload on
/// file for the intent, a crash between its two transactions) rejects that
/// one intent — nothing having left — and never fences execd.
#[test]
fn a_would_submit_that_cannot_take_the_send_rejects_the_intent_and_never_fences() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-payload", 10);
    world
        .db(K::Execd)
        .execute(
            "INSERT INTO execution_would_submits VALUES (?1, '{\"other\":1}', ?2, 'PAPER', 1, 0)",
            rusqlite::params![id, "a".repeat(64)],
        )
        .unwrap();
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000009");
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(broker.sends, 0, "nothing left");
    assert_eq!(world.order_state(&id), "REJECTED");
    assert!(event_reason(&world, &id, "Rejected").contains("WOULD_SUBMIT_PAYLOAD_CHANGED"));
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);
    assert_eq!(
        world.count(K::Execd, "SELECT count(*) FROM execution_broker_submits"),
        0,
        "no attempt for a send that never went"
    );
    // execd still works: the next intent goes.
    world.reconcile(ACCOUNT_KR, 0, Vec::new());
    let revision = world.account_revision(ACCOUNT_KR);
    let next = world
        .submit_as(
            plan(
                "W01",
                "p-payload-next",
                "lot-2",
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
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000010");
    drive_paper(&mut world, &next, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&next), "ACK");
}

/// F-8: an order the venue cannot express (no KRX code for a protective
/// exit) is refused for good and named for an operator — not left in
/// `PREFLIGHT` holding its reservation, re-driven every tick.
#[test]
fn an_order_the_venue_cannot_express_is_refused_for_good_and_named() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-unbuildable", 10);
    let mut broker = FakeBroker::accepting(&world, "kis-paper:20261012:0000000011");
    broker.payload_error = Some("no KRX code declared for KR:005930".into());
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "REJECTED");
    let reason = event_reason(&world, &id, "PreflightDenied");
    assert!(
        reason.contains("VENUE_PAYLOAD_UNBUILDABLE") && reason.contains(r#"\"escalate\":true"#),
        "{reason}"
    );
    assert_eq!(broker.sends, 0);
    assert_eq!(world.account(ACCOUNT_KR).reserved, 0);

    // The venue itself refuses a protective exit it has no code for, and
    // says an operator must hear of it.
    let io = FakeIo::default();
    let order = world
        .execd()
        .execution_order(&id)
        .unwrap()
        .unwrap()
        .handoff
        .order;
    let venue = KisPaperVenue::new(
        stock_host::execution::kis_venue::KisPaperVenueConfig {
            account_id: ACCOUNT_KR.to_string(),
            market: stock_domain::market::MarketId::Kr,
            exchanges: std::collections::BTreeMap::new(),
            authority: PaperVenueAuthority::new(
                PaperVenue::KisPaper,
                ACCOUNT_KR,
                true,
                Some("owner"),
            ),
            lot_size: 1,
            money_scale: 0,
            submit_wait: std::time::Duration::from_secs(1),
            cash_max_age_ns: 30_000_000_000,
            cash_validity_ns: 60_000_000_000,
            unknown_escalate_after_ns: 600_000_000_000,
            costs: stock_host::execution::kis_venue::PaperCostSchedule::kis_contest_2026(
                "2026-09-01",
            )
            .unwrap(),
        },
        Box::new(io),
        Some(Ok(universe("005930"))),
    )
    .unwrap();
    for purpose in [Purpose::ProtectiveExit, Purpose::Exit] {
        let deny = venue.admit(&order, purpose).unwrap_err();
        assert_eq!((deny.reason, deny.escalate), ("VENUE_SYMBOL_UNKNOWN", true));
    }
}

/// F-9b: a broker's free-text message is written with every run of eight
/// or more digits masked — the attempt's `msg` and the `Rejected` reason —
/// while its code stays as the broker stated it.
#[test]
fn a_brokers_message_is_written_with_long_digit_runs_masked() {
    let mut world = World::new();
    let id = paper_buy(&mut world, "p-masked", 10);
    let mut broker = FakeBroker::new(
        &world,
        vec![BrokerSubmitOutcome::Refused {
            refusal: BrokerRefusal::PermanentReject,
            code: "40250000".into(),
            msg: "계좌 50123456-01 주문가능금액을 초과".into(),
        }],
    );
    drive_paper(&mut world, &id, &mut broker, CrashPoint::None).unwrap();
    world.pump();
    assert_eq!(world.order_state(&id), "REJECTED");
    let (code, msg): (String, String) = world
        .db(K::Execd)
        .query_row(
            "SELECT msg_cd, msg FROM execution_broker_submits WHERE intent_id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(code, "40250000", "a code is not free text");
    assert!(msg.contains("********-01"), "{msg}");
    let reason = event_reason(&world, &id, "Rejected");
    assert!(reason.contains("********-01"), "{reason}");
    for kind in [K::Execd, K::Runtime] {
        assert_eq!(
            occurrences(&world.db(kind), "50123456"),
            Vec::<String>::new(),
            "{kind:?}"
        );
    }
}

/// SB-48 3(a) (lead review NOTE 7): a protective sell working at the broker
/// when execd drains is left there — the drain stops with it `ACK`, writes it
/// down — and the next boot takes it back: the restart makes it
/// `UNKNOWN_RECOVERY` by design (`recover_paper`: notices sent while execd was
/// down were not heard), a venue seated from execd's book and polled sends
/// nothing again, and the broker's daily-order row naming it working returns
/// it to `ACK`.
#[test]
fn a_sell_left_working_by_a_drain_is_reseated_at_the_next_boot_without_a_second_send() {
    let mut world = World::new();
    // A held paper lot: a buy of 10, filled by its notice.
    let buy = paper_buy(&mut world, "p-left-buy", 10);
    let io = FakeIo::default();
    io.healthy(world.now().unix_ns, 50_000_000, 0);
    io.push_answer(accepted("0000041001"));
    let mut venue = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    drive_venue(&mut world, &buy, &mut venue);
    let at = world.now().unix_ns;
    io.push_notice(fill_notice("0000041001", 10, "1000", "090001"), at);
    for fill in venue.poll(at).fills {
        world.intake(&fill.intent_id, &fill.event_id, fill.event);
    }
    world.pump();
    assert_eq!(world.order_state(&buy), "FILLED");

    // Its protective sell, accepted and working. The broker's complete
    // listing names the filled buy: an `ALL_ORDERS` listing without it is the
    // broker disagreeing with the book (a `DIVERGED_UNKNOWN` finding the drain
    // rightly waits on, rel10).
    let listing = world.mirror();
    world.reconcile(ACCOUNT_KR, 10, listing);
    let revision = world.account_revision(ACCOUNT_KR);
    let sell = world
        .submit_as(
            plan(
                "W01",
                "p-left-sell",
                "lot-1",
                &kr(),
                Side::Sell,
                10,
                Purpose::ProtectiveExit,
                revision,
                0,
                11,
            ),
            ExecutionMode::Paper,
        )
        .unwrap();
    world.pump();
    io.push_answer(accepted("0000041002"));
    drive_venue(&mut world, &sell, &mut venue);
    assert_eq!(world.order_state(&sell), "ACK");
    let sent = io.state().sent.len();

    // The drain stops execd with the sell still at the broker, written down.
    world.drain_execd();
    assert_eq!(world.order_state(&sell), "ACK");
    assert_eq!(io.state().sent.len(), sent, "the drain sends nothing");

    // The next boot: execd's book seats a new venue, which polls and answers.
    world.restart_execd();
    let mut seated = paper_venue(&io, ACCOUNT_KR, Ok(universe("005930")));
    seated.seat(&world.execd().account_book(ACCOUNT_KR, 0).unwrap());
    let _ = seated.poll(world.now().unix_ns);
    world.pump();
    assert_eq!(io.state().sent.len(), sent, "nothing sent again");
    assert_eq!(
        world.order_state(&sell),
        "UNKNOWN_RECOVERY",
        "held until the broker answers"
    );

    // The broker's daily-order row of its order number (as
    // `a_working_paper_order_across_a_restart_waits_for_the_brokers_row`):
    // working, nothing filled, nothing cancelled — it is `ACK` again.
    let attempt = world.execd().broker_attempt(&sell).unwrap().unwrap();
    assert_eq!(attempt.outcome, "ACCEPTED", "the acceptance stays on file");
    let order = world.execd().execution_order(&sell).unwrap().unwrap();
    let at = world.now().unix_ns;
    assert!(matches!(
        seated.match_unknown(&attempt, &order, None, at + 1),
        UnknownVerdict::Pending(_)
    ));
    io.state().cache.daily_ccld = Some(stock_broker_kis::net::service::Stamped {
        value: daily_ccld(
            &kst_date(attempt.attempt_at_ns),
            vec![vec![
                ("odno", "0000041002"),
                ("orgn_odno", ""),
                ("pdno", "005930"),
                ("sll_buy_dvsn_cd", "01"),
                ("ord_qty", "10"),
                ("ord_tmd", "090002"),
                ("tot_ccld_qty", "0"),
                ("cncl_yn", "N"),
                ("avg_prvs", "0"),
            ]],
        ),
        at_ns: at + 2,
    });
    let UnknownVerdict::Resolved(resolution) = seated.match_unknown(&attempt, &order, None, at + 3)
    else {
        panic!("the row names the order");
    };
    assert_eq!(resolution.observed, OrderState::Ack);
    let now = world.tick();
    world
        .execd()
        .resolve_broker_unknown(&sell, &resolution, now)
        .unwrap();
    world.pump();
    assert_eq!(world.order_state(&sell), "ACK", "taken back as it was");
    assert_eq!(io.state().sent.len(), sent, "nothing sent again");
}
