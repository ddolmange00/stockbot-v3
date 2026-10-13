//! Goldens of a holding scenario revision's new legs (`PositionEvent::LadderRevised`,
//! `STRATEGY.md` §7-3 "새 E·새 다리", decision D3 lead 6e 2026-10-14): every ladder leg still
//! `PLANNED` is written off, the new legs join the plan as its next generation, nothing is
//! sent, and the legs' planned risk fits in the frozen 1R less what is committed.
//!
//! One hand-computed lot, KRW at scale 0 (the §4-1 lot of `golden_invalidation_rearm.rs`):
//! starter 13 × 49,800 filled, H = 47,500, 1R = 100,000; the plan frozen at the open is
//! `main` MAIN 51,500 × 9 · `leg2` LADDER 49,500 × 9 · `leg3` LADDER 49,000 × 9.
//!
//! The revision raises the stop to 49,000 first (`StopUpdateRequested`), so the starter
//! commits 13 × (49,800 − 49,000) = 10,400 and the 1R leaves 89,600. It lays
//!
//! | leg | price | qty | qty × (price − 49,000) |
//! |---|---|---|---|
//! | `r1` | 51,000 | 10 | 20,000 |
//! | `r2` | 50,500 | 10 | 15,000 |
//!
//! 35,000 ≤ 89,600 — above the written-off generation-0 legs, which only a new generation
//! may do.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    EntryOpen, FillId, HoldPolicy, Invariant, LadderRung, OrderId, PlannedLadder, PolicyContext,
    PositionError, PositionEvent, PositionIntent, PositionState, PromotionGate, Purpose,
    ReasonCode, Reservation, ReservationClass, RevisedLeg, RungId, RungKind, RungStatus, Side,
    Sleeve, Transition, reduce_position,
};

const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const BUDGET: i64 = 100_000;
const STARTER: i64 = 49_800;
const H: i64 = 47_500;
const STARTER_QTY: i64 = 13;
const MAIN: i64 = 51_500;
const LEG2: i64 = 49_500;
const LEG3: i64 = 49_000;
const RAISED: i64 = 49_000;
const LINK: &str = "zone:scn-1@2@100";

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
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.5.1".to_string(),
        "scn-1".to_string(),
        1,
        "3.0.0".to_string(),
        "starter:cand@1".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("pin")
}

fn rung(id: &str, kind: RungKind, at: i64, qty: i64) -> LadderRung {
    LadderRung::new(RungId::new(id).expect("id"), kind, price(at), shares(qty)).expect("rung")
}

fn opened() -> PositionState {
    let ladder = PlannedLadder::new(vec![
        rung("main", RungKind::Main, MAIN, 9),
        rung("leg2", RungKind::Ladder, LEG2, 9),
        rung("leg3", RungKind::Ladder, LEG3, 9),
    ])
    .expect("plan");
    PositionState::open_entry(EntryOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        order_id: order("starter"),
        qty: shares(STARTER_QTY),
        limit_price: price(STARTER),
        initial_stop: Some(price(H)),
        initial_risk_1r: Money::new(BUDGET, 0).expect("1R"),
        ladder,
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(
            ReservationClass::HardReserved,
            shares(STARTER_QTY),
            price(STARTER),
        )
        .expect("claim"),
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

fn step(
    state: &PositionState,
    event: PositionEvent,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), &HoldPolicy)
}

fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    step(state, event).expect("transition").next
}

fn add(seq: u64, index: usize, order_id: &str) -> PositionEvent {
    PositionEvent::AddRequested {
        ordering: key(seq),
        tranche_idx: index,
        order_id: order(order_id),
        max_qty: None,
    }
}

fn revise(seq: u64, link: &str, legs: &[(&str, i64, i64)]) -> PositionEvent {
    PositionEvent::LadderRevised {
        ordering: key(seq),
        scenario_revision_link: link.to_string(),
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

fn found(state: &PositionState, id: &str) -> (usize, LadderRung) {
    let (index, rung) = state
        .ladder()
        .by_id(&RungId::new(id).expect("id"))
        .expect("rung");
    (index, rung.clone())
}

/// The starter filled and the stop raised to 49,000 — the state a breakout revision lays
/// its legs on.
fn raised() -> PositionState {
    let filled = apply(
        &opened(),
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: FillId::new("f-starter").expect("fill"),
            order_id: order("starter"),
            side: Side::Buy,
            qty: shares(STARTER_QTY),
            price: price(STARTER),
        },
    );
    apply(
        &filled,
        PositionEvent::StopUpdateRequested {
            ordering: key(3),
            new_stop: price(RAISED),
        },
    )
}

fn laid() -> Transition<PositionState, PositionIntent> {
    step(
        &raised(),
        revise(4, LINK, &[("r1", 51_000, 10), ("r2", 50_500, 10)]),
    )
    .expect("laid")
}

fn refused(state: &PositionState, event: PositionEvent) -> PositionError {
    match step(state, event) {
        Ok(transition) => panic!("expected a refusal, got {:?}", transition.reason),
        Err(error) => error,
    }
}

/// The planned ladder legs are written off; the main entry is left as it was planned — a
/// revision lays ladder legs only, and a starter lot's main entry is its candidate's trigger,
/// which the revision does not decide. The new
/// legs join as generation 1 above the old legs' prices, nothing is sent and nothing more is
/// committed; the conditional claim moves from the old legs to the new
/// (463,500 + 445,500 + 441,000 = 1,350,000 → 463,500 + 510,000 + 505,000 = 1,478,500).
#[test]
fn a_revision_writes_off_the_planned_legs_and_lays_the_next_generation() {
    let base = raised();
    assert_eq!(base.total_committed_risk().expect("risk").raw(), 10_400);
    assert_eq!(base.conditional_claim().expect("claim").raw(), 1_350_000);

    let t = laid();
    assert_eq!(t.reason, ReasonCode::LadderRevised);
    assert!(t.intents.is_empty(), "a revision sends nothing");
    let next = &t.next;
    assert_eq!(found(next, "leg2").1.status(), RungStatus::Discarded);
    assert_eq!(found(next, "leg3").1.status(), RungStatus::Discarded);
    assert_eq!(found(next, "main").1.status(), RungStatus::Planned);
    assert_eq!(found(next, "leg2").1.generation(), 0);
    for id in ["r1", "r2"] {
        let (_, leg) = found(next, id);
        assert_eq!(leg.status(), RungStatus::Planned);
        assert_eq!(leg.kind(), RungKind::Ladder);
        assert_eq!(leg.generation(), 1);
    }
    assert_eq!(next.ladder().generation(), 1);
    assert_eq!(next.total_committed_risk().expect("risk").raw(), 10_400);
    assert_eq!(next.conditional_claim().expect("claim").raw(), 1_478_500);
}

/// A new leg is taken as a planned one is: the earlier ladder legs are no longer planned, so
/// `r1` is next of its kind and goes out at its 10 shares (the 1R leaves 89,600, room for 44
/// at 2,000 a share).
#[test]
fn a_laid_leg_is_taken_by_an_add_request() {
    let t = laid();
    let (index, _) = found(&t.next, "r1");
    let sent = step(&t.next, add(5, index, "r1-o")).expect("r1 rests");
    assert_eq!(sent.reason, ReasonCode::TrancheAdded);
    let qty = sent
        .intents
        .iter()
        .find_map(|intent| match intent {
            PositionIntent::OrderIntent {
                purpose: Purpose::Add,
                qty,
                ..
            } => Some(qty.raw()),
            _ => None,
        })
        .expect("an ADD intent");
    assert_eq!(qty, 10);
    assert_eq!(found(&sent.next, "r1").1.status(), RungStatus::Working);
}

/// A leg that went out and ended unfilled is re-armed in the generation that laid it.
#[test]
fn a_re_armed_revised_leg_stays_in_its_generation() {
    let t = laid();
    let (index, _) = found(&t.next, "r1");
    let sent = apply(&t.next, add(5, index, "r1-o"));
    let pending = apply(
        &sent,
        PositionEvent::CancelRequested {
            ordering: key(6),
            order_id: order("r1-o"),
        },
    );
    let reaped = apply(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(7),
            order_id: order("r1-o"),
            released_qty: shares(10),
        },
    );
    assert_eq!(found(&reaped, "r1").1.status(), RungStatus::Reaped);
    let armed = step(
        &reaped,
        PositionEvent::RungRearmed {
            ordering: key(8),
            tranche_idx: index,
        },
    )
    .expect("re-armed");
    let (_, leg) = found(&armed.next, "r1");
    assert_eq!(leg.status(), RungStatus::Planned);
    assert_eq!(leg.generation(), 1);
}

/// Refused as new risk is — under the kill latch — and while a ladder leg is working (the
/// revision replaces planned legs only), and without the revision's link.
#[test]
fn a_revision_is_refused_where_new_risk_is_and_while_a_leg_works() {
    let base = raised();
    let killed = apply(
        &base,
        PositionEvent::Kill {
            ordering: key(4),
            engaged: true,
        },
    );
    assert!(matches!(
        refused(&killed, revise(5, LINK, &[("r1", 51_000, 10)])),
        PositionError::UnplannedAdd(_)
    ));

    let working = apply(&base, add(4, 1, "leg2-o"));
    assert_eq!(found(&working, "leg2").1.status(), RungStatus::Working);
    assert!(matches!(
        refused(&working, revise(5, LINK, &[("r1", 51_000, 10)])),
        PositionError::UnplannedAdd(_)
    ));

    assert!(matches!(
        refused(&base, revise(4, "", &[("r1", 51_000, 10)])),
        PositionError::InvalidField { .. }
    ));
}

/// A leg at the stop is refused; the legs' planned risk is held to the 1R less what is
/// committed — 44 shares at 2,000 (88,000) fit in 89,600, 45 (90,000) do not; and the legs
/// strictly descend within their generation.
#[test]
fn a_revision_holds_to_the_stop_the_budget_and_the_geometry() {
    let base = raised();
    assert!(matches!(
        refused(&base, revise(4, LINK, &[("r1", RAISED, 10)])),
        PositionError::UnplannedAdd(_)
    ));
    assert!(matches!(
        refused(&base, revise(4, LINK, &[("r1", 51_000, 45)])),
        PositionError::InvariantViolated(Invariant::RiskBudgetFixed)
    ));
    step(&base, revise(4, LINK, &[("r1", 51_000, 44)])).expect("44 fit");
    assert!(matches!(
        refused(
            &base,
            revise(4, LINK, &[("r1", 50_500, 10), ("r2", 51_000, 10)])
        ),
        PositionError::InvalidField { .. }
    ));
}

/// A generation-0 rung is written without the field, byte for byte as before revisions
/// existed; a revised rung carries its generation and reads back the same.
#[test]
fn the_generation_is_left_out_of_a_first_generation_rung() {
    let t = laid();
    let (_, first) = found(&t.next, "main");
    let json = serde_json::to_value(&first).expect("json");
    assert!(json.get("generation").is_none(), "{json}");

    let (_, revised) = found(&t.next, "r1");
    let json = serde_json::to_value(&revised).expect("json");
    assert_eq!(json.get("generation"), Some(&serde_json::json!(1)));
    let back: LadderRung = serde_json::from_value(json).expect("back");
    assert_eq!(back, revised);
}
