//! A person's `ADD` in legs (`PositionEvent::HumanLegsPlanned`, owner ticket design 2026-10-19):
//! the legs join the plan as its next generation of `PLANNED` ladder legs of the person's shares
//! — rising quantities allowed, the prices strictly descending — each carrying its per-share risk
//! at the stop in force, and the 1R rises by that risk (owner-decision 9). Nothing is sent. A leg
//! written off gives its risk back, one whose order ends unbought gives the unbought back, and a
//! re-armed one takes it again; no leg at or under the stop, none under the kill latch, one plan
//! at a time, and no holding revision writes a person's planned legs off.
//!
//! One hand-computed lot, KRW at scale 0: a single-leg entry 10 × 10,000 filled, stop 9,000,
//! 1R = 10 × 1,000 = 10,000. The person's legs:
//!
//! | leg | price | qty | qty × (price − 9,000) |
//! |---|---|---|---|
//! | `p1` | 9,800 | 5 | 4,000 |
//! | `p2` | 9,500 | 10 | 5,000 |
//!
//! 1R after = 19,000.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    EntryOpen, FillId, HoldPolicy, Invariant, LadderQuantities, OrderId, PlannedLadder,
    PolicyContext, PositionError, PositionEvent, PositionIntent, PositionState, PromotionGate,
    Reservation, ReservationClass, RevisedLeg, RungId, RungKind, RungStatus, Side, Sleeve,
    Transition, reduce_position,
};

const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ENTRY: i64 = 10_000;
const STOP: i64 = 9_000;
const QTY: i64 = 10;

fn price(raw: i64) -> Price {
    Price::new(raw, 0).expect("price")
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

fn pin() -> PositionPin {
    PositionPin::new(
        "HUMAN_MANUAL".to_string(),
        PACKAGE_HASH.to_string(),
        "1.0.0".to_string(),
        "human:CMD-1".to_string(),
        1,
        "4.0.0".to_string(),
        "KR:005930:HUMAN_MANUAL@1.0.0:CMD-1:DAYS:1".to_string(),
        "HUMAN_MANUAL".to_string(),
    )
    .expect("pin")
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

fn step(
    state: &PositionState,
    event: PositionEvent,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), &HoldPolicy)
}

fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    step(state, event).expect("transition").next
}

/// The single-leg entry, filled.
fn held() -> PositionState {
    let opened = PositionState::open_entry(EntryOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        order_id: order("entry"),
        qty: shares(QTY),
        limit_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: Money::new(QTY * (ENTRY - STOP), 0).expect("1R"),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(QTY), price(ENTRY))
            .expect("claim"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    apply(
        &opened,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: FillId::new("f-entry").expect("fill"),
            order_id: order("entry"),
            side: Side::Buy,
            qty: shares(QTY),
            price: price(ENTRY),
        },
    )
}

fn legs(seq: u64, legs: &[(&str, i64, i64)]) -> PositionEvent {
    PositionEvent::HumanLegsPlanned {
        ordering: key(seq),
        legs: legs
            .iter()
            .map(|&(id, at, qty)| RevisedLeg {
                id: RungId::new(id).expect("id"),
                trigger_price: price(at),
                planned_qty: shares(qty),
            })
            .collect(),
    }
}

fn index(state: &PositionState, id: &str) -> usize {
    state
        .ladder()
        .by_id(&RungId::new(id).expect("id"))
        .expect("rung")
        .0
}

fn status(state: &PositionState, id: &str) -> RungStatus {
    state
        .ladder()
        .by_id(&RungId::new(id).expect("id"))
        .expect("rung")
        .1
        .status()
}

fn planned() -> PositionState {
    apply(&held(), legs(3, &[("p1", 9_800, 5), ("p2", 9_500, 10)]))
}

#[test]
fn a_persons_legs_are_planned_with_their_risk_raising_the_1r() {
    let laid = step(&held(), legs(3, &[("p1", 9_800, 5), ("p2", 9_500, 10)])).expect("laid");
    assert!(laid.intents.is_empty(), "nothing is sent");
    let state = &laid.next;
    assert_eq!(
        state.initial_risk_1r().raw(),
        19_000,
        "10,000 + 4,000 + 5,000"
    );
    for (id, risk) in [("p1", 800), ("p2", 500)] {
        let (_, rung) = state
            .ladder()
            .by_id(&RungId::new(id).expect("id"))
            .expect("rung");
        assert_eq!(rung.kind(), RungKind::Ladder);
        assert_eq!(rung.status(), RungStatus::Planned);
        assert_eq!(rung.human_risk(), Some(price(risk)), "{id}");
    }
    assert_eq!(
        state.ladder().quantities(),
        LadderQuantities::DeclaredRising,
        "the person's quantities: 5 then 10"
    );
}

#[test]
fn a_persons_legs_stay_above_the_stop_one_plan_at_a_time_and_never_under_a_kill() {
    let below = step(&held(), legs(3, &[("p1", 9_800, 5), ("p2", 9_000, 5)])).unwrap_err();
    assert_eq!(
        below,
        PositionError::InvariantViolated(Invariant::BelowInvalidation)
    );
    let ascending = step(&held(), legs(3, &[("p1", 9_500, 5), ("p2", 9_800, 5)]));
    assert!(ascending.is_err(), "prices strictly descend");
    let again = step(&planned(), legs(4, &[("p3", 9_400, 5)])).unwrap_err();
    assert!(
        matches!(again, PositionError::UnplannedAdd(_)),
        "one plan at a time: {again:?}"
    );
    let killed = apply(
        &held(),
        PositionEvent::Kill {
            ordering: key(3),
            engaged: true,
        },
    );
    assert!(step(&killed, legs(4, &[("p1", 9_800, 5)])).is_err());
    // A holding revision lays no legs over a person's planned ones.
    let revised = step(
        &planned(),
        PositionEvent::LadderRevised {
            ordering: key(4),
            scenario_revision_link: "zone:scn-1@2@100".to_string(),
            legs: vec![RevisedLeg {
                id: RungId::new("r1").expect("id"),
                trigger_price: price(9_700),
                planned_qty: shares(1),
            }],
        },
    );
    assert!(revised.is_err(), "the person's legs stand");
}

#[test]
fn a_persons_leg_gives_its_risk_back_when_written_off_and_takes_it_again_when_rearmed() {
    let state = planned();
    let discarded = apply(
        &state,
        PositionEvent::RungDiscarded {
            ordering: key(4),
            tranche_idx: index(&state, "p2"),
        },
    );
    assert_eq!(status(&discarded, "p2"), RungStatus::Discarded);
    assert_eq!(discarded.initial_risk_1r().raw(), 14_000, "p2's 5,000 back");

    // p1 sent, then ended unbought (its DAY order withdrawn): its 4,000 back; re-armed: again.
    let sent = apply(
        &state,
        PositionEvent::AddRequested {
            ordering: key(5),
            tranche_idx: index(&state, "p1"),
            order_id: order("leg-p1"),
            max_qty: None,
        },
    );
    assert_eq!(status(&sent, "p1"), RungStatus::Working);
    assert_eq!(
        sent.initial_risk_1r().raw(),
        19_000,
        "sending moves nothing"
    );
    let pending = apply(
        &sent,
        PositionEvent::CancelRequested {
            ordering: key(6),
            order_id: order("leg-p1"),
        },
    );
    let reaped = apply(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(7),
            order_id: order("leg-p1"),
            released_qty: shares(5),
        },
    );
    assert_eq!(status(&reaped, "p1"), RungStatus::Reaped);
    assert_eq!(reaped.initial_risk_1r().raw(), 15_000, "p1's 4,000 back");
    let rearmed = apply(
        &reaped,
        PositionEvent::RungRearmed {
            ordering: key(8),
            tranche_idx: index(&reaped, "p1"),
        },
    );
    assert_eq!(status(&rearmed, "p1"), RungStatus::Planned);
    assert_eq!(
        rearmed.initial_risk_1r().raw(),
        19_000,
        "and takes it again"
    );
    let (_, rung) = rearmed
        .ladder()
        .by_id(&RungId::new("p1").expect("id"))
        .expect("rung");
    assert_eq!(rung.human_risk(), Some(price(800)), "it stays the person's");
}
