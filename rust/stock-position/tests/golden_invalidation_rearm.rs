//! Goldens of the `STRATEGY.md` §4-1 invalidation-model lot (PLAN STR-27):
//! a re-armed `DAY` ladder leg (`PositionEvent::RungRearmed`) and the 1R bound
//! `Σ qᵢ (pᵢ − H) ≤ 1R` over every fill sequence of the §4-1 plan.
//!
//! One hand-computed lot, KRW at scale 0 — the plan
//! `stock_strategy::swing_ladder::plan_invalidation_ladder` sizes in
//! `golden_invalidation_model.rs` `every_tranche_is_sized_at_the_planned_average`:
//! X = 48,000, H = 47,500, 1R = 100,000.
//!
//! | tranche | kind | price | qty | qty × (price − H) |
//! |---|---|---|---|---|
//! | starter | entry | 49,800 | 13 | 29,900 |
//! | `main` | MAIN | 51,500 | 9 | 36,000 |
//! | `leg2` | LADDER | 49,500 | 9 | 18,000 |
//! | `leg3` | LADDER | 49,000 | 9 | 13,500 |
//!
//! Every tranche filled at its price: 97,400 ≤ 100,000, whatever the order.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    EntryOpen, FillId, HoldPolicy, LadderRung, OrderId, PlannedLadder, PolicyContext,
    PositionError, PositionEvent, PositionIntent, PositionState, PromotionGate, Purpose,
    ReasonCode, Reservation, ReservationClass, RungId, RungKind, RungStatus, Side, Sleeve,
    Transition, reduce_position,
};

const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const BUDGET: i64 = 100_000;
const STARTER: i64 = 49_800;
const H: i64 = 47_500;
const STARTER_QTY: i64 = 13;
const MAIN: i64 = 51_500;
const LEG2: i64 = 49_500;
const LEG3: i64 = 49_000;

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
        "1.3.0".to_string(),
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

fn fill(seq: u64, id: &str, order_id: &str, qty: i64, at: i64) -> PositionEvent {
    PositionEvent::Fill {
        ordering: key(seq),
        fill_id: FillId::new(id).expect("fill"),
        order_id: order(order_id),
        side: Side::Buy,
        qty: shares(qty),
        price: price(at),
    }
}

fn add(seq: u64, index: usize, order_id: &str) -> PositionEvent {
    PositionEvent::AddRequested {
        ordering: key(seq),
        tranche_idx: index,
        order_id: order(order_id),
        max_qty: None,
    }
}

fn rearm(seq: u64, index: usize) -> PositionEvent {
    PositionEvent::RungRearmed {
        ordering: key(seq),
        tranche_idx: index,
    }
}

fn reaped(state: &PositionState, seq: u64, order_id: &str, released: i64) -> PositionState {
    let pending = apply(
        state,
        PositionEvent::CancelRequested {
            ordering: key(seq),
            order_id: order(order_id),
        },
    );
    apply(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(seq + 1),
            order_id: order(order_id),
            released_qty: shares(released),
        },
    )
}

fn status(state: &PositionState, id: &str) -> RungStatus {
    state
        .ladder()
        .by_id(&RungId::new(id).expect("id"))
        .expect("rung")
        .1
        .status()
}

fn added(t: &Transition<PositionState, PositionIntent>) -> i64 {
    t.intents
        .iter()
        .find_map(|intent| match intent {
            PositionIntent::OrderIntent {
                purpose: Purpose::Add,
                qty,
                ..
            } => Some(qty.raw()),
            _ => None,
        })
        .expect("an ADD intent")
}

fn starter_filled() -> PositionState {
    apply(
        &opened(),
        fill(2, "f-starter", "starter", STARTER_QTY, STARTER),
    )
}

/// The leg rested `DAY` and ended unfilled (`REAPED`, nothing bought): the
/// next session plans it again at 49,500 × 9 — a conditional claim again
/// (9 × 49,500 = 445,500 back in the claim), nothing sent — and the next
/// `AddRequested` sends it as before.
#[test]
fn an_unfilled_day_leg_is_re_armed_at_its_price_and_size() {
    let sent = step(&starter_filled(), add(3, 1, "leg2-d1")).expect("leg2 rests");
    assert_eq!(added(&sent), 9);
    let expired = reaped(&sent.next, 4, "leg2-d1", 9);
    assert_eq!(status(&expired, "leg2"), RungStatus::Reaped);
    let claim_before = expired.conditional_claim().expect("claim").raw();

    let armed = step(&expired, rearm(6, 1)).expect("re-armed");
    assert_eq!(armed.reason, ReasonCode::RungRearmed);
    assert!(armed.intents.is_empty(), "a re-arm sends nothing");
    assert_eq!(status(&armed.next, "leg2"), RungStatus::Planned);
    assert_eq!(
        armed.next.conditional_claim().expect("claim").raw() - claim_before,
        9 * LEG2
    );
    // Committed risk is unchanged: the starter's 13 × 2,300 alone.
    assert_eq!(
        armed.next.total_committed_risk().expect("risk").raw(),
        29_900
    );

    let again = step(&armed.next, add(7, 1, "leg2-d2")).expect("rests again");
    assert_eq!(added(&again), 9);
    let filled = apply(&again.next, fill(8, "f-leg2", "leg2-d2", 9, LEG2));
    assert_eq!(filled.qty().raw(), 22);
    // 29,900 + 9 × 2,000 = 47,900.
    assert_eq!(filled.planned_risk().expect("risk").raw(), 47_900);
}

/// Only a reaped ladder leg that bought nothing is re-armed: a partly filled
/// one, a working one, a discarded one, the main entry, and any leg under an
/// engaged kill latch are refused — the books unchanged.
#[test]
fn only_an_unfilled_reaped_leg_is_re_armed() {
    let base = starter_filled();
    // Partly filled, then reaped: 5 bought, 4 released.
    let sent = apply(&base, add(3, 1, "leg2-o"));
    let partial = apply(
        &sent,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: FillId::new("f-part").expect("fill"),
            order_id: order("leg2-o"),
            side: Side::Buy,
            filled_qty: shares(5),
            remaining_qty: shares(4),
            price: price(LEG2),
        },
    );
    let partly = reaped(&partial, 5, "leg2-o", 4);
    assert_eq!(status(&partly, "leg2"), RungStatus::Reaped);
    assert!(matches!(
        step(&partly, rearm(7, 1)),
        Err(PositionError::UnplannedAdd(_))
    ));
    // Working.
    assert!(matches!(
        step(&sent, rearm(5, 1)),
        Err(PositionError::UnplannedAdd(_))
    ));
    // Discarded.
    let discarded = apply(
        &base,
        PositionEvent::RungDiscarded {
            ordering: key(3),
            tranche_idx: 1,
        },
    );
    assert!(matches!(
        step(&discarded, rearm(4, 1)),
        Err(PositionError::UnplannedAdd(_))
    ));
    // The main entry.
    let main = apply(&base, add(3, 0, "main-o"));
    let main_reaped = reaped(&main, 4, "main-o", 9);
    assert!(matches!(
        step(&main_reaped, rearm(6, 0)),
        Err(PositionError::UnplannedAdd(_))
    ));
    // Under an engaged kill latch.
    let leg = reaped(&sent, 4, "leg2-o", 9);
    let killed = apply(
        &leg,
        PositionEvent::Kill {
            ordering: key(6),
            engaged: true,
        },
    );
    assert!(matches!(
        step(&killed, rearm(7, 1)),
        Err(PositionError::UnplannedAdd(_))
    ));
}

/// A reaped rung's lifecycle still only moves forward for every other event:
/// the re-arm exception is the event's own.
#[test]
fn the_rung_lifecycle_rule_holds_outside_a_re_arm() {
    let expired = reaped(
        &apply(&starter_filled(), add(3, 1, "leg2-o")),
        4,
        "leg2-o",
        9,
    );
    // Another add of the reaped rung is refused as before.
    assert!(matches!(
        step(&expired, add(6, 1, "leg2-x")),
        Err(PositionError::UnplannedAdd(_))
    ));
}

/// `Σ qᵢ (pᵢ − H) ≤ 1R` (§4-1 ⑨) over each fill order of the plan — the
/// starter first, then the main before the legs, the legs before the main, a
/// re-armed leg in between — with the books' committed risk at or under 1R
/// after every step and 97,400 at the end.
#[test]
fn every_fill_sequence_stays_inside_one_r() {
    let check = |state: &PositionState| {
        let committed = state.total_committed_risk().expect("risk").raw();
        assert!(committed <= BUDGET, "committed {committed} > 1R");
        committed
    };
    // Main, then the legs.
    let mut s = starter_filled();
    check(&s);
    let t = step(&s, add(3, 0, "main-o")).expect("main");
    assert_eq!(added(&t), 9);
    s = apply(&t.next, fill(4, "f-main", "main-o", 9, MAIN));
    assert_eq!(check(&s), 29_900 + 36_000);
    for (seq, index, id, at) in [(5, 1, "leg2-o", LEG2), (7, 2, "leg3-o", LEG3)] {
        let t = step(&s, add(seq, index, id)).expect("leg");
        assert_eq!(added(&t), 9);
        s = apply(&t.next, fill(seq + 1, &format!("f-{id}"), id, 9, at));
        check(&s);
    }
    assert_eq!(s.planned_risk().expect("risk").raw(), 97_400);

    // The legs (one re-armed after a day unfilled), then the main.
    let mut s = starter_filled();
    let t = step(&s, add(3, 1, "leg2-d1")).expect("leg2");
    s = reaped(&t.next, 4, "leg2-d1", 9);
    s = apply(&s, rearm(6, 1));
    for (seq, index, id, at) in [(7, 1, "leg2-d2", LEG2), (9, 2, "leg3-o", LEG3)] {
        let t = step(&s, add(seq, index, id)).expect("leg");
        assert_eq!(added(&t), 9);
        s = apply(&t.next, fill(seq + 1, &format!("f-{id}"), id, 9, at));
        check(&s);
    }
    // (100,000 − 29,900 − 18,000 − 13,500) / 4,000 = 9.6 → the planned 9.
    let t = step(&s, add(11, 0, "main-o")).expect("main");
    assert_eq!(added(&t), 9);
    s = apply(&t.next, fill(12, "f-main", "main-o", 9, MAIN));
    assert_eq!(check(&s), 97_400);
    assert_eq!(s.qty().raw(), 40);
    // Planned average 1,997,400 / 40 = 49,935; (49,935 − 47,500) × 40 = 97,400.
    assert_eq!(s.cost_basis().raw(), 1_997_400);
}
