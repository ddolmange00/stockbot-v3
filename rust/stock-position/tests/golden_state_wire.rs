//! Position-ledger wire goldens — the restart round-trip (S8 D W16).
//!
//! `STRATEGY.md` §14 requires `order_id`, the plan's rung id, the cumulative
//! filled quantity and the remaining reserved risk to be **persisted in the
//! position ledger**. Persisting them is only half a guarantee: the other half
//! is that reading them back cannot produce a lot that could not have been
//! reached in process. IMP-40 §19 row ⑤ ("restart during pending order") and
//! the Acceptance row "restart continuous semantics" are about exactly that
//! second half, and IN-0015 fixes the shape of the answer — malformed input
//! becomes a typed error, and the number of unsafe states reachable from the
//! wire is zero.
//!
//! The file is in three parts:
//!
//! 1. **Round-trip** — six representative lots serialise, parse and compare
//!    equal (`==`), covering an empty plan, a resting ladder leg, a partial
//!    fill whose cancel is in flight, an engaged kill, a recovery lock and an
//!    exited lot.
//! 2. **Continuity** — the restored lot, given the same next event, produces
//!    the same state and the same reason code as the lot that never left
//!    memory. This is what "a restart changes nothing" means operationally.
//! 3. **Refusal** — eighteen malformed documents, one per rule, each refused
//!    with the named error rather than repaired.
//!
//! The fixture is `golden_reducer.rs`'s: 100 shares at 100.00, stop 95.00,
//! frozen 1R of 600.00, one ladder leg (98.00 × 50) and one pyramid leg
//! (105.00 × 40).

use serde_json::{Value, json};
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    BrokerTruth, ExitReason, FillId, HoldPolicy, KillState, LadderRung, OrderId, PlannedLadder,
    PolicyContext, PositionEvent, PositionOpen, PositionPhase, PositionState, PromotionGate,
    Purpose, ReasonCode, ReconciledOrder, Reservation, ReservationClass, RungId, RungKind,
    RungStatus, SagaState, Side, Sleeve, reduce_position,
};

const SCALE: u8 = 2;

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

fn order(id: &str) -> OrderId {
    OrderId::new(id).expect("order id")
}

fn fill(id: &str) -> FillId {
    FillId::new(id).expect("fill id")
}

/// A package hash has the one shape `PositionPin::new` accepts: 64
/// lower-case hex characters, the output of `stock_domain::package::package_hash`.
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn pin() -> PositionPin {
    PositionPin::new(
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.0.0".to_string(),
        "scn-1".to_string(),
        1,
        "pm-1.0".to_string(),
        "dec-1".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("pin")
}

fn rung(id: &str, kind: RungKind, trigger: i64, qty: i64) -> LadderRung {
    LadderRung::new(
        RungId::new(id).expect("rung id"),
        kind,
        price(trigger),
        shares(qty),
    )
    .expect("rung")
}

fn lot(ladder: PlannedLadder) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        qty: shares(100),
        avg_price: price(10_000),
        initial_stop: Some(price(9_500)),
        initial_risk_1r: money(60_000),
        ladder,
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(90), price(10_000))
            .expect("reservation"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open")
}

fn ctx() -> PolicyContext {
    PolicyContext::new(
        Quality::Healthy,
        Deadline::new(
            500,
            DeadlineClass::PmProtection,
            MissPolicy::FallbackProtection,
        )
        .expect("deadline"),
        PromotionGate::blocked(),
    )
    .expect("context")
}

fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    reduce_position(state, &event, &ctx(), &HoldPolicy)
        .expect("transition")
        .next
}

// ── the six representative lots ──────────────────────────────────────────────

/// ① A lot with no add plan at all: the shape a lot opened without a ladder has.
fn empty_plan() -> PositionState {
    lot(PlannedLadder::empty())
}

/// The full fixture plan: one ladder leg and one pyramid leg.
fn planned() -> PositionState {
    lot(PlannedLadder::new(vec![
        rung("L1", RungKind::Ladder, 9_800, 50),
        rung("P1", RungKind::Pyramid, 10_500, 40),
    ])
    .expect("plan"))
}

/// ② A ladder leg resting at the broker: rung `WORKING`, an `OrderProgress`
/// with everything still outstanding, reservation in `SUBMITTING`.
fn resting_ladder() -> PositionState {
    apply(
        &planned(),
        PositionEvent::AddRequested {
            ordering: key(2),
            tranche_idx: 0,
            order_id: order("BRK-1"),
            max_qty: None,
        },
    )
}

/// ③ The same leg part-filled with a cancel in flight: `CANCEL_PENDING`, a
/// non-zero `cumulative_filled` and a non-zero remainder still reserved. This
/// is IMP-40 §19 row ⑤'s starting state.
fn partial_cancel_pending() -> PositionState {
    let filled = apply(
        &resting_ladder(),
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("F-1"),
            order_id: order("BRK-1"),
            side: Side::Buy,
            filled_qty: shares(13),
            remaining_qty: shares(20),
            price: price(9_800),
        },
    );
    apply(
        &filled,
        PositionEvent::CancelRequested {
            ordering: key(4),
            order_id: order("BRK-1"),
        },
    )
}

/// ④ Kill engaged: the latch is set and the resting leg has been asked to
/// cancel.
fn kill_engaged() -> PositionState {
    apply(
        &resting_ladder(),
        PositionEvent::Kill {
            ordering: key(3),
            engaged: true,
        },
    )
}

/// ⑤ `UNKNOWN_RECOVERY` with the capital in `RECOVERY_LOCK`: the lost
/// acknowledgement moved the saga to `UNKNOWN`, and an unattributed
/// reconciliation locked it rather than releasing it.
fn recovery_locked() -> PositionState {
    // Unattributable: since SB-50 a lost ack naming a held lot's open buy
    // leaves the lot open, and this shape is the frozen one.
    let unknown = apply(
        &resting_ladder(),
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: None,
        },
    );
    apply(
        &unknown,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth::net_only(shares(100), price(10_000)),
        },
    )
}

/// ⑥ An exited lot: flat, `CLOSED`, with the fill that closed it still in the
/// replay guard.
fn exited() -> PositionState {
    let exiting = apply(
        &planned(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    let submitted = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("BRK-X"),
            qty: shares(100),
            purpose: Purpose::Exit,
        },
    );
    apply(
        &submitted,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("F-X"),
            order_id: order("BRK-X"),
            side: Side::Sell,
            qty: shares(100),
            price: price(10_100),
        },
    )
}

/// A reduce order the broker partly cancelled: 100 sent, 60 sold, 30 confirmed
/// dead and 10 still working.
///
/// The registry's third number. Before [`PositionEvent::ExitOrderCancelled`]
/// the row could only say 100 sent and 60 sold, so the 30 the broker had
/// killed went on being promised to the position and no later exit could be
/// registered against them (`GPT-AUTO-CHECK-0010` 잔여, `plan/S8.md` D ④-c).
fn partly_cancelled_exit() -> PositionState {
    let exiting = apply(
        &planned(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    let submitted = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("BRK-X"),
            qty: shares(100),
            purpose: Purpose::Exit,
        },
    );
    let sold = apply(
        &submitted,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("F-X"),
            order_id: order("BRK-X"),
            side: Side::Sell,
            qty: shares(60),
            price: price(10_100),
        },
    );
    apply(
        &sold,
        PositionEvent::ExitOrderCancelled {
            ordering: key(5),
            order_id: order("BRK-X"),
            cancelled_qty: shares(30),
        },
    )
}

/// Every representative lot with the name its golden reports.
fn representatives() -> Vec<(&'static str, PositionState)> {
    vec![
        ("empty plan", empty_plan()),
        ("resting ladder leg", resting_ladder()),
        ("partial fill, cancel pending", partial_cancel_pending()),
        ("kill engaged", kill_engaged()),
        ("recovery lock", recovery_locked()),
        ("exited", exited()),
    ]
}

/// One lot through the wire shape and back.
fn roundtrip(state: &PositionState) -> PositionState {
    let text = serde_json::to_string(state).expect("serialize position state");
    serde_json::from_str(&text).expect("deserialize position state")
}

// ── 1. round-trip ────────────────────────────────────────────────────────────

/// The six representative lots survive the wire unchanged.
#[test]
fn six_representative_lots_round_trip_unchanged() {
    for (name, state) in representatives() {
        assert_eq!(
            &roundtrip(&state),
            &state,
            "{name} did not survive the wire"
        );
    }
}

/// The lots really are the six different shapes the round-trip claims to
/// cover — a golden that round-tripped six copies of the same state would pass
/// for the wrong reason.
#[test]
fn the_six_lots_are_six_different_shapes() {
    let plan = resting_ladder();
    let working = plan.ladder().rung(0).expect("L1");
    assert_eq!(working.status(), RungStatus::Working);
    assert_eq!(
        working.order().expect("submitted").remaining_qty(),
        shares(33)
    );
    assert_eq!(plan.reservation().saga(), SagaState::Submitting);

    assert!(empty_plan().ladder().rungs().is_empty());

    let pending = partial_cancel_pending();
    let progress = pending
        .ladder()
        .rung(0)
        .expect("L1")
        .order()
        .expect("submitted");
    assert_eq!(
        pending.ladder().rung(0).expect("L1").status(),
        RungStatus::CancelPending
    );
    assert_eq!(progress.cumulative_filled(), shares(13));
    assert_eq!(progress.remaining_qty(), shares(20));
    assert_eq!(pending.fills().len(), 1);

    assert_eq!(kill_engaged().kill(), KillState::Engaged);

    let locked = recovery_locked();
    assert_eq!(locked.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(locked.reservation().saga(), SagaState::RecoveryLock);

    let done = exited();
    assert_eq!(done.phase(), PositionPhase::Closed);
    assert_eq!(done.qty(), shares(0));
}

/// The wire's field names, order and nesting are pinned here, so a change to
/// the document a ledger row holds is a visible edit of this list rather than a
/// side effect. `origin` and `entry` are the two fields added after the wire
/// type existed: how the lot was opened — required, with no default — and the
/// entry order of a lot opened at submission, `null` for a lot opened by its
/// fill.
#[test]
fn the_serialised_shape_is_pinned() {
    let declared = [
        "pin",
        "instrument_id",
        "qty",
        "cost_basis",
        "avg_price",
        "stop",
        "initial_stop",
        "initial_risk_1r",
        "ladder",
        "origin",
        "entry",
        "phase",
        "sleeve",
        "kill",
        "reservation",
        "mark",
        "clock_ns",
        "protection_due_ns",
        "exit_orders",
        "fills",
        "pending",
        "last_event_seq",
    ];
    // `serde_json::Value` sorts its keys, so the emitted order is read from the
    // text. None of the twenty-two names is reused by a nested object, so the
    // first occurrence of each is the top-level one.
    let text = serde_json::to_string(&partial_cancel_pending()).expect("serialize");
    let mut previous = 0usize;
    for name in declared {
        let at = text
            .find(&format!("\"{name}\":"))
            .unwrap_or_else(|| panic!("{name} is missing from the document"));
        assert!(at >= previous, "{name} moved in the emitted document");
        previous = at;
    }

    let doc = serde_json::to_value(partial_cancel_pending()).expect("serialize");
    assert_eq!(
        doc.as_object().expect("an object").len(),
        declared.len(),
        "the document gained or lost a field"
    );
    assert_eq!(doc["instrument_id"], json!("KRX:005930"));
    // A lot opened by its fill says so, and has no entry order; the field is
    // stated, not omitted.
    assert_eq!(doc["origin"], json!("FILL"));
    assert_eq!(doc["entry"], Value::Null);
    // The ledger row is the fill's own statement, not just its id: the
    // position book judges a reused id by what it says (IN-0053,
    // `GPT-AUTO-CHECK-0008` P1-2). `fee` is absent because a position event
    // does not carry one.
    // A resting ladder leg has sent no reduce order, so the SELL-side registry
    // is empty; `exited()` below is where it carries one
    // (`GPT-AUTO-CHECK-0010` P0).
    assert_eq!(doc["exit_orders"], json!({}));
    // And the registry's own three numbers, on the lot that carries one: the
    // shares the order was sent for, the shares it sold, and the shares the
    // broker confirmed it will never sell. `outstanding` is read from the
    // three rather than stored beside them.
    let cancelled_doc = serde_json::to_value(partly_cancelled_exit()).expect("serialize");
    assert_eq!(
        cancelled_doc["exit_orders"],
        json!({
            "BRK-X": {
                "qty": {"raw": 100, "scale": 0},
                "filled": {"raw": 60, "scale": 0},
                "cancelled": {"raw": 30, "scale": 0},
                "unnamed_filled": {"raw": 0, "scale": 0},
                "purpose": "EXIT",
            }
        })
    );
    assert_eq!(partly_cancelled_exit().exit_outstanding_raw(), 10);
    assert_eq!(
        roundtrip(&partly_cancelled_exit()),
        partly_cancelled_exit(),
        "the cancellation survives the wire"
    );
    assert_eq!(
        doc["fills"],
        json!([{
            "fill_id": "F-1",
            "side": "BUY",
            "qty": {"raw": 13, "scale": 0},
            "price": {"raw": 9_800, "scale": 2},
            "order_id": "BRK-1",
            "remaining": {"raw": 20, "scale": 0},
        }])
    );
    assert_eq!(doc["phase"], json!("OPEN"));
    assert_eq!(doc["ladder"]["rungs"][0]["id"], json!("L1"));
    assert_eq!(doc["ladder"]["rungs"][0]["status"], json!("CANCEL_PENDING"));
    assert_eq!(
        doc["ladder"]["rungs"][0]["order"]["order_id"],
        json!("BRK-1")
    );
    assert_eq!(doc["qty"], json!({"raw": 113, "scale": 0}));
}

// ── 2. restart continuity ────────────────────────────────────────────────────

/// Same state, same event, same result — whether the lot came from memory or
/// from the wire. This is IMP-40 Acceptance "restart continuous semantics" for
/// the position book.
fn assert_continuous(name: &str, state: &PositionState, event: PositionEvent) {
    let restored = roundtrip(state);
    assert_eq!(&restored, state, "{name}: the wire changed the lot");

    let live = reduce_position(state, &event, &ctx(), &HoldPolicy).expect("live transition");
    let after = reduce_position(&restored, &event, &ctx(), &HoldPolicy).expect("restarted");
    assert_eq!(
        after.next, live.next,
        "{name}: divergent state after restart"
    );
    assert_eq!(after.reason, live.reason, "{name}: divergent reason");
    assert_eq!(after.intents, live.intents, "{name}: divergent intents");
}

/// The cancel acknowledgement that row ⑤ ends on releases the same remainder
/// after a restart as without one.
#[test]
fn cancel_ack_after_restart_releases_the_same_remainder() {
    let pending = partial_cancel_pending();
    assert_continuous(
        "cancel ack",
        &pending,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("BRK-1"),
            released_qty: shares(20),
        },
    );

    let settled = apply(
        &roundtrip(&pending),
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("BRK-1"),
            released_qty: shares(20),
        },
    );
    assert_eq!(
        settled.ladder().rung(0).expect("L1").status(),
        RungStatus::Reaped
    );
    assert_eq!(settled.reservation().committed_qty(), shares(13));
}

/// A fill lands on the restored lot exactly as it would have on the live one,
/// including the order-local remainder ceiling.
#[test]
fn fill_after_restart_books_the_same_shares() {
    assert_continuous(
        "partial fill",
        &resting_ladder(),
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("F-1"),
            order_id: order("BRK-1"),
            side: Side::Buy,
            filled_qty: shares(13),
            remaining_qty: shares(20),
            price: price(9_800),
        },
    );
}

/// A reconciliation leaves the recovery lock the same way after a restart —
/// the case where getting it wrong spends the same cash twice.
#[test]
fn reconcile_after_restart_settles_the_same_capital() {
    let locked = recovery_locked();
    let truth = PositionEvent::Reconciled {
        ordering: key(5),
        broker_truth: BrokerTruth {
            qty: shares(133),
            avg_price: price(9_950),
            orders: vec![ReconciledOrder {
                order_id: order("BRK-1"),
                cumulative_filled: shares(33),
                remaining: shares(0),
                cancelled: shares(0),
                counted_fill_ids: None,
                restated: false,
            }],
        },
    };
    assert_continuous("reconcile", &locked, truth);
}

/// The replay guard survives the wire: a fill already applied before the
/// restart, **restated identically**, is still refused after it.
#[test]
fn a_fill_applied_before_the_restart_is_still_a_duplicate_after_it() {
    let restored = roundtrip(&partial_cancel_pending());
    let replay = PositionEvent::PartialFill {
        ordering: key(5),
        fill_id: fill("F-1"),
        order_id: order("BRK-1"),
        side: Side::Buy,
        filled_qty: shares(13),
        remaining_qty: shares(20),
        price: price(9_800),
    };
    let err = reduce_position(&restored, &replay, &ctx(), &HoldPolicy)
        .expect_err("a replayed fill is refused");
    assert_eq!(err.to_string(), "duplicate fill id: F-1");
}

/// The *facts* survive the wire too, which is the half of the guard a bare id
/// list could not carry: the restored lot answers a restated `F-1` exactly as
/// the in-memory lot does — recovery, not "duplicate"
/// (`GPT-AUTO-CHECK-0008` P1-2, IN-0053).
#[test]
fn a_restated_fill_after_the_restart_reaches_recovery_not_duplicate() {
    let live = partial_cancel_pending();
    let restored = roundtrip(&live);
    let restated = PositionEvent::PartialFill {
        ordering: key(5),
        fill_id: fill("F-1"),
        order_id: order("BRK-1"),
        side: Side::Buy,
        filled_qty: shares(5),
        remaining_qty: shares(15),
        price: price(9_800),
    };

    let from_memory =
        reduce_position(&live, &restated, &ctx(), &HoldPolicy).expect("conflict enters recovery");
    let from_wire = reduce_position(&restored, &restated, &ctx(), &HoldPolicy)
        .expect("conflict enters recovery");

    assert_eq!(from_memory.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(from_memory.next.phase(), PositionPhase::UnknownRecovery);
    assert!(from_memory.intents.is_empty());
    // Nothing moved: the contradiction is recorded as "unknown", not applied.
    assert_eq!(from_memory.next.qty(), live.qty());
    assert_eq!(from_memory.next.cost_basis(), live.cost_basis());
    assert_eq!(
        from_memory.next.reservation().reserved_qty(),
        live.reservation().reserved_qty()
    );
    assert_eq!(from_memory.next.fills(), live.fills());
    assert_eq!(from_wire, from_memory);
}

// ── 3. refusals ──────────────────────────────────────────────────────────────

/// Serialises `state`, lets `mutate` corrupt the document, and returns the
/// refusal message. A document that parses is a test failure.
fn refuse(state: &PositionState, mutate: impl FnOnce(&mut Value)) -> String {
    let mut doc = serde_json::to_value(state).expect("serialize");
    mutate(&mut doc);
    serde_json::from_value::<PositionState>(doc)
        .expect_err("a malformed position document must be refused")
        .to_string()
}

/// `filled + remaining + cancelled == submitted` is checked on the way in, not
/// assumed. A document that inflates the remainder claims reserved capital the
/// order never had.
#[test]
fn wire_rejects_broken_order_conservation() {
    let message = refuse(&partial_cancel_pending(), |doc| {
        doc["ladder"]["rungs"][0]["order"]["remaining"]["raw"] = json!(30);
    });
    assert!(
        message.contains("conservation violated")
            && message.contains("filled + remaining + cancelled"),
        "{message}"
    );
}

/// An order larger than the rung the plan declared is the unplanned add of
/// `STRATEGY.md` §5-2 wearing a planned rung's id.
#[test]
fn wire_rejects_an_order_larger_than_its_planned_rung() {
    let message = refuse(&resting_ladder(), |doc| {
        doc["ladder"]["rungs"][0]["order"]["submitted"]["raw"] = json!(80);
        doc["ladder"]["rungs"][0]["order"]["remaining"]["raw"] = json!(80);
    });
    assert!(
        message.contains("exceeds the planned rung quantity"),
        "{message}"
    );
}

/// §7 invariants ② and ⑥: a stop below the one the position opened with is a
/// widened stop, and the corrupt-state golden that refuses it in process
/// refuses it from the wire too.
#[test]
fn wire_rejects_a_stop_below_the_initial_stop() {
    let message = refuse(&planned(), |doc| {
        doc["stop"]["raw"] = json!(9_400);
    });
    assert_eq!(
        message,
        "corrupt position state: current stop is below the initial stop"
    );
}

/// A position that opened with a stop cannot come back without one.
#[test]
fn wire_rejects_a_lost_stop() {
    let message = refuse(&planned(), |doc| {
        doc["stop"] = Value::Null;
    });
    assert_eq!(
        message,
        "corrupt position state: a position that opened with a stop cannot lose it"
    );
}

/// Shares are whole and non-negative; neither is repaired.
#[test]
fn wire_rejects_impossible_quantities() {
    let negative = refuse(&planned(), |doc| {
        doc["qty"]["raw"] = json!(-100);
    });
    assert_eq!(negative, "corrupt position state: quantity is negative");

    let fractional = refuse(&planned(), |doc| {
        doc["qty"]["scale"] = json!(1);
    });
    assert_eq!(fractional, "scale mismatch: position.qty");
}

/// Every price and money field on a lot lives on one grid. A rescaled budget
/// would silently compare 1R against a different unit.
#[test]
fn wire_rejects_a_mixed_scale_lot() {
    let budget = refuse(&planned(), |doc| {
        doc["initial_risk_1r"]["scale"] = json!(3);
    });
    assert_eq!(budget, "scale mismatch: position.initial_risk_1r");

    let stop = refuse(&planned(), |doc| {
        doc["stop"]["scale"] = json!(3);
        doc["initial_stop"]["scale"] = json!(3);
    });
    assert_eq!(stop, "scale mismatch: position.stop");

    let ladder = refuse(&planned(), |doc| {
        doc["ladder"]["rungs"][0]["trigger_price"]["scale"] = json!(3);
        doc["ladder"]["rungs"][1]["trigger_price"]["scale"] = json!(3);
    });
    assert_eq!(ladder, "scale mismatch: position.ladder");
}

/// A cancel cannot be pending against nothing: `CANCEL_PENDING` names the order
/// whose remainder is still live at the broker.
#[test]
fn wire_rejects_cancel_pending_without_an_order() {
    let message = refuse(&partial_cancel_pending(), |doc| {
        doc["ladder"]["rungs"][0]["order"] = Value::Null;
    });
    assert!(
        message.contains("a rung past PLANNED names the order that took it"),
        "{message}"
    );
}

/// A `PLANNED` rung has not been submitted, so it has no order progress.
#[test]
fn wire_rejects_a_planned_rung_that_carries_an_order() {
    let message = refuse(&partial_cancel_pending(), |doc| {
        doc["ladder"]["rungs"][0]["status"] = json!("PLANNED");
    });
    assert!(message.contains("a PLANNED rung has no order"), "{message}");
}

/// `FILLED` and `REAPED` are terminal. A terminal rung holding a live remainder
/// makes `open_qty` report zero for capital the broker can still spend.
#[test]
fn wire_rejects_a_terminal_rung_with_a_live_remainder() {
    for status in ["FILLED", "REAPED"] {
        let message = refuse(&partial_cancel_pending(), |doc| {
            doc["ladder"]["rungs"][0]["status"] = json!(status);
        });
        assert!(
            message.contains("a terminal rung has no live remainder"),
            "{status}: {message}"
        );
    }
}

/// The reservation's own saga rules apply to a lot's reservation exactly as
/// they do to a standalone one (`GPT-AUTO-CHECK-0002` P0-2).
#[test]
fn wire_rejects_a_reservation_the_saga_forbids() {
    let released = refuse(&resting_ladder(), |doc| {
        doc["reservation"]["saga"] = json!("RELEASED");
    });
    assert!(
        released.contains("RELEASED holds neither reserved nor committed shares"),
        "{released}"
    );

    let unknown_release = refuse(&recovery_locked(), |doc| {
        doc["reservation"]["saga"] = json!("COMMITTED");
    });
    assert!(
        unknown_release.contains("COMMITTED has released every reserved share"),
        "{unknown_release}"
    );
}

/// The replay guard has to be a set. A list that already contains a fill id
/// twice cannot answer "have I applied this fill".
#[test]
fn wire_rejects_a_duplicated_applied_fill() {
    let message = refuse(&partial_cancel_pending(), |doc| {
        let row = doc["fills"][0].clone();
        doc["fills"] = json!([row.clone(), row]);
    });
    assert_eq!(message, "duplicate fill id: F-1");
}

/// The ledger's own invariants hold on the way in, not only at the call site:
/// a stored fill row that states no shares, a fractional remainder or a
/// negative one could never have been applied in process
/// (`GPT-AUTO-CHECK-0008` P1-2).
#[test]
fn wire_rejects_a_malformed_fill_row() {
    let no_shares = refuse(&partial_cancel_pending(), |doc| {
        doc["fills"][0]["qty"]["raw"] = json!(0);
    });
    assert!(
        no_shares.contains("must be a positive whole number of shares"),
        "{no_shares}"
    );

    let fractional_remainder = refuse(&partial_cancel_pending(), |doc| {
        doc["fills"][0]["remaining"]["scale"] = json!(2);
    });
    assert!(
        fractional_remainder.contains("must be a non-negative whole number of shares"),
        "{fractional_remainder}"
    );

    let free_price = refuse(&partial_cancel_pending(), |doc| {
        doc["fills"][0]["price"]["raw"] = json!(0);
    });
    assert!(
        free_price.contains("must be greater than zero"),
        "{free_price}"
    );

    let unknown_axis = refuse(&partial_cancel_pending(), |doc| {
        doc["fills"][0]["slippage"] = json!({"raw": 1, "scale": 2});
    });
    assert!(unknown_axis.contains("unknown field"), "{unknown_axis}");
}

/// The SELL-side registry is checked on the way in exactly as the rungs are: a
/// reduce order whose fills and cancellation add up past the shares it was sent
/// for could never have been reached in process, and a restored one that claims
/// it is a ledger that lost a sale (`GPT-AUTO-CHECK-0010` P0 and 잔여).
#[test]
fn wire_rejects_a_reduce_order_that_overfilled() {
    let overfilled = refuse(&exited(), |doc| {
        doc["exit_orders"]["BRK-X"]["filled"]["raw"] = json!(101);
    });
    assert!(
        overfilled.contains("exceed the 100 shares the order was sent for"),
        "{overfilled}"
    );

    // The same equation from the other side: 60 sold and 60 cancelled is 120
    // shares of an order that was sent for 100.
    let over_cancelled = refuse(&partly_cancelled_exit(), |doc| {
        doc["exit_orders"]["BRK-X"]["cancelled"]["raw"] = json!(60);
    });
    assert!(
        over_cancelled.contains("exceed the 100 shares the order was sent for"),
        "{over_cancelled}"
    );

    let negative_cancelled = refuse(&partly_cancelled_exit(), |doc| {
        doc["exit_orders"]["BRK-X"]["cancelled"]["raw"] = json!(-1);
    });
    assert!(
        negative_cancelled.contains("must not be negative"),
        "{negative_cancelled}"
    );

    // No `serde` default: a document written before the field existed and one
    // whose cancellation was deleted would otherwise read the same, and the
    // difference is an order that promises shares nobody is working.
    let dropped = refuse(&partly_cancelled_exit(), |doc| {
        doc["exit_orders"]["BRK-X"]
            .as_object_mut()
            .expect("an object")
            .remove("cancelled");
    });
    assert!(dropped.contains("cancelled"), "{dropped}");

    let no_shares = refuse(&exited(), |doc| {
        doc["exit_orders"]["BRK-X"]["qty"]["raw"] = json!(0);
    });
    assert!(no_shares.contains("must be positive"), "{no_shares}");

    // A buy has a rung, not an entry here.
    let buy = refuse(&exited(), |doc| {
        doc["exit_orders"]["BRK-X"]["purpose"] = json!("ADD");
    });
    assert!(buy.contains("an ADD belongs to a rung"), "{buy}");
}

/// Two rungs with one id make `by_id` attribution ambiguous, which is the same
/// failure `STRATEGY.md` §14 forbids for fills.
#[test]
fn wire_rejects_duplicate_rung_ids() {
    let message = refuse(&planned(), |doc| {
        doc["ladder"]["rungs"][1]["id"] = json!("L1");
        doc["ladder"]["rungs"][1]["kind"] = json!("LADDER");
        doc["ladder"]["rungs"][1]["trigger_price"]["raw"] = json!(9_600);
    });
    assert!(message.contains("duplicate rung id"), "{message}");
}

/// Ladder geometry (`STRATEGY.md` §5-2: descending price, non-increasing size)
/// is re-checked on the way in, not trusted because it was checked once.
#[test]
fn wire_rejects_broken_ladder_geometry() {
    let message = refuse(&planned(), |doc| {
        doc["ladder"]["rungs"][1]["kind"] = json!("LADDER");
        doc["ladder"]["rungs"][1]["trigger_price"]["raw"] = json!(10_500);
    });
    assert!(
        message.contains("ladder prices must strictly descend"),
        "{message}"
    );
}

/// The frozen 1R is a ceiling on filled plus resting ladder risk. A shrunken
/// budget on the wire is a lot that is already over budget, and no rule that
/// only raises stops can bring it back inside.
#[test]
fn wire_rejects_a_lot_already_outside_its_frozen_budget() {
    let message = refuse(&planned(), |doc| {
        doc["initial_risk_1r"]["raw"] = json!(40_000);
    });
    assert_eq!(message, "position invariant violated: RISK_BUDGET_FIXED");
}

/// A blank id is no attribution at all, from the wire as from a call site.
#[test]
fn wire_rejects_blank_identifiers() {
    let blank_order = refuse(&resting_ladder(), |doc| {
        doc["ladder"]["rungs"][0]["order"]["order_id"] = json!("  ");
    });
    assert!(blank_order.contains("must not be blank"), "{blank_order}");

    let blank_fill = refuse(&partial_cancel_pending(), |doc| {
        doc["fills"][0]["fill_id"] = json!("");
    });
    assert!(blank_fill.contains("must not be blank"), "{blank_fill}");
}

/// A closed lot is flat. Anything else is a ledger that lost a sale.
#[test]
fn wire_rejects_a_closed_lot_that_still_holds_shares() {
    let message = refuse(&exited(), |doc| {
        doc["qty"]["raw"] = json!(50);
    });
    assert_eq!(
        message,
        "corrupt position state: a closed position still holds shares"
    );
}

/// An unknown field is refused rather than ignored, at every level of the
/// document — a silently dropped field is a silently dropped fact.
#[test]
fn wire_rejects_unknown_fields_at_every_level() {
    for pointer in [
        "",
        "/ladder",
        "/ladder/rungs/0",
        "/ladder/rungs/0/order",
        "/reservation",
    ] {
        let message = refuse(&partial_cancel_pending(), |doc| {
            let target = if pointer.is_empty() {
                doc
            } else {
                doc.pointer_mut(pointer).expect("pointer")
            };
            target
                .as_object_mut()
                .expect("an object")
                .insert("settled_offline".to_string(), json!(true));
        });
        assert!(
            message.contains("unknown field") && message.contains("settled_offline"),
            "{pointer}: {message}"
        );
    }
}

/// P1-2 (`GPT-AUTO-CHECK-8c-0008`): the exit registry's ceiling is a property
/// of the whole registry, so a document whose rows are each legal can still
/// promise more shares than the lot holds.
///
/// `on_exit_order_submitted` checks `Σ outstanding ≤ qty` on the way in and
/// the reconciliation guard checks it when broker truth moves both sides; the
/// restart boundary reached neither, so a duplicated — individually valid —
/// reduce order was accepted and the lot came back promising to sell shares it
/// did not have. The check now lives in the shared well-formedness gate, which
/// is the one `open`, the reducer and the wire all come through.
#[test]
fn p1_8c0008_wire_rejects_exit_orders_that_promise_more_than_is_held() {
    let lot = partly_cancelled_exit();
    assert_eq!(lot.qty(), shares(40));
    assert_eq!(lot.exit_outstanding_raw(), 10);

    let message = refuse(&lot, |doc| {
        // A second reduce order that is perfectly well formed on its own.
        doc["exit_orders"]["BRK-Y"] = json!({
            "qty": {"raw": 100, "scale": 0},
            "filled": {"raw": 0, "scale": 0},
            "cancelled": {"raw": 0, "scale": 0},
            "unnamed_filled": {"raw": 0, "scale": 0},
            "purpose": "EXIT",
        });
    });
    assert!(
        message.contains("reduce orders promise 110 shares of the 40 held"),
        "{message}"
    );
}

/// The other half of the same gate: `Σ named + unnamed == filled`. A document
/// that inflates the unnamed count is claiming shares were counted twice —
/// once by a fill that names them and once by a reconciliation that did not.
#[test]
fn p1_8c0008_wire_rejects_an_unnamed_count_that_contradicts_the_named_fills() {
    let lot = partly_cancelled_exit();
    let message = refuse(&lot, |doc| {
        doc["exit_orders"]["BRK-X"]["unnamed_filled"] = json!({"raw": 10, "scale": 0});
    });
    assert!(
        message.contains("60 shares named by fills + 10 counted without one"),
        "{message}"
    );

    // And the row's own rule still holds underneath it: the unnamed part of a
    // quantity cannot be larger than the quantity.
    let message = refuse(&lot, |doc| {
        doc["exit_orders"]["BRK-X"]["unnamed_filled"] = json!({"raw": 90, "scale": 0});
    });
    assert!(
        message.contains("counted without a fill id exceed the 60 filled"),
        "{message}"
    );
}

/// P1-1 (`ASTRA-f82168f4`): the same equation, asked of the BUY side.
///
/// A part-filled rung's own `filled + remaining + cancelled == submitted` says
/// nothing about the fill ledger, so deleting the row that names the 13 shares
/// left a balanced document: it reloaded as a lot holding 113 shares whose
/// rung had filled 13 that no fill named, and re-delivering `F-1` under a new
/// ordering key was judged `New` and bought them a second time.
#[test]
fn p1_astra_wire_rejects_a_deleted_buy_fill_row() {
    let lot = partial_cancel_pending();
    assert_eq!(lot.fills().len(), 1);
    assert_eq!(
        lot.ladder()
            .rung(0)
            .expect("L1")
            .order()
            .expect("submitted")
            .cumulative_filled(),
        shares(13)
    );

    let message = refuse(&lot, |doc| {
        doc["fills"] = json!([]);
    });
    assert!(
        message.contains("0 shares named by fills + 0 counted without one must equal the 13"),
        "{message}"
    );
}

/// The legitimate shape the same equation has to keep accepting: a rung whose
/// filled shares came from reconciliation and are therefore named by nothing.
///
/// `unnamed_filled` is the witness that says so. The document below is the one
/// `reconcile_after_restart_settles_the_same_capital` produces — 33 shares
/// filled, 0 named, 33 counted without a name — and it round-trips.
#[test]
fn p1_astra_wire_accepts_a_rung_filled_only_by_reconciliation() {
    let reconciled = apply(
        &recovery_locked(),
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(133),
                avg_price: price(9_950),
                orders: vec![ReconciledOrder {
                    order_id: order("BRK-1"),
                    cumulative_filled: shares(33),
                    remaining: shares(0),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    );
    let progress = reconciled
        .ladder()
        .rung(0)
        .expect("L1")
        .order()
        .expect("submitted")
        .clone();
    assert_eq!(progress.cumulative_filled(), shares(33));
    assert_eq!(progress.unnamed_filled(), shares(33));
    assert!(reconciled.fills().is_empty());

    assert_eq!(roundtrip(&reconciled), reconciled);

    // And the witness is load-bearing: a document that keeps the 33 filled but
    // drops the count of what nothing names is the deleted-row shape again.
    let message = refuse(&reconciled, |doc| {
        doc["ladder"]["rungs"][0]["order"]["unnamed_filled"] = json!({"raw": 0, "scale": 0});
    });
    assert!(
        message.contains("0 shares named by fills + 0 counted without one must equal the 33"),
        "{message}"
    );
}
