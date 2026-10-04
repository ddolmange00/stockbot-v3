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

use std::path::PathBuf;

use rusqlite::Connection;
use stock_domain::exec_mode::ExecutionMode;
use stock_domain::execution::OrderState;
use stock_execution::{OrderEvent, OrderIntent, OrderRecord, PaperVenue, PaperVenueAuthority};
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
                broker_order_id: OrderId::new("kis-paper:20261012:0000000077").unwrap(),
                observed: OrderState::Ack,
                cumulative_filled: qty(0),
                avg_fill_price: None,
                cancelled: None,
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
                    broker_order_id: OrderId::new("kis-paper:20261012:0000000078").unwrap(),
                    observed: OrderState::Ack,
                    cumulative_filled: qty(0),
                    avg_fill_price: None,
                    cancelled: None,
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
