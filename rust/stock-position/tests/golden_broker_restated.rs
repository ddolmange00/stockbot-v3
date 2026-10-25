//! FIX-1025 A10 (정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값"): the broker's holding
//! of a lot's pair is its book. [`PositionEvent::BrokerRestated`] sets the shares and the cost
//! basis to the broker's, the average rounded up from them as a fill's; the stop, the plan and
//! the orders stay; the frozen 1R takes exactly the risk the restated book carries over it.
//!
//! The lot is `golden_reducer`'s base: 100 shares at 100.00, stop 95.00, 1R 600.00, a ladder leg
//! 98.00 × 50 and a pyramid leg 105.00 × 40 — committed risk 500.00.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    HoldPolicy, LadderRung, OrderId, PlannedLadder, PolicyContext, PositionError, PositionEvent,
    PositionIntent, PositionOpen, PositionPhase, PositionState, PromotionGate, Purpose, ReasonCode,
    Reservation, ReservationClass, RungId, RungKind, Side, Sleeve, Transition,
    attribute_broker_holding, reduce_position,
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

fn lot() -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:000001").expect("instrument"),
        qty: shares(100),
        avg_price: price(10_000),
        initial_stop: Some(price(9_500)),
        initial_risk_1r: money(60_000),
        ladder: PlannedLadder::new(vec![
            rung("L1", RungKind::Ladder, 9_800, 50),
            rung("P1", RungKind::Pyramid, 10_500, 40),
        ])
        .expect("plan"),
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

fn step(
    state: &PositionState,
    event: PositionEvent,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), &HoldPolicy)
}

fn restated(seq: u64, qty: i64, cost: i64) -> PositionEvent {
    PositionEvent::BrokerRestated {
        ordering: key(seq),
        qty: shares(qty),
        cost_basis: money(cost),
    }
}

/// LIVE-3 (safety audit H1): the owner holds 1,000 shares of the pair by hand and the system's
/// lot its own 100 — the broker's 1,100 at a blended cost are not the lot's book. The lot keeps
/// its own 100 at its own cost and 1R, the stop sells those 100 and no more (the owner's 1,000
/// are never sold by the stop, a kill-flatten or the backup stop sized from the lot), and the
/// attribution states the same split.
#[test]
fn a_broker_holding_above_the_lots_own_shares_is_not_the_lots() {
    let t = step(&lot(), restated(2, 1_100, 4_206_000)).expect("restated");
    assert_eq!(t.reason, ReasonCode::NoChange, "the lot's own book already");
    let next = t.next;
    assert_eq!(next.qty(), shares(100));
    assert_eq!(next.own_qty(), shares(100));
    assert_eq!(next.cost_basis(), money(1_000_000));
    assert_eq!(
        next.initial_risk_1r(),
        money(60_000),
        "the 1R does not take them"
    );
    assert_eq!(
        attribute_broker_holding(&lot(), shares(1_100), money(4_206_000)).unwrap(),
        (shares(100), money(1_000_000))
    );
    let breached = step(
        &next,
        PositionEvent::MarketData {
            ordering: key(3),
            last: price(9_400),
            structure_low: None,
        },
    )
    .expect("a stop breach");
    let sells: Vec<i64> = breached
        .intents
        .iter()
        .filter_map(|intent| match intent {
            PositionIntent::OrderIntent {
                side: Side::Sell,
                qty,
                ..
            } => Some(qty.raw()),
            _ => None,
        })
        .collect();
    assert_eq!(sells, vec![100], "the stop sells the lot's own shares only");
}

/// LIVE-3: an answer holding fewer than the lot's own shares restates the book down and the lot
/// keeps its own count; a later answer holding them again (and the owner's on top) restates it
/// back up to that count at the book's average — never past it.
#[test]
fn a_restatement_below_the_own_shares_comes_back_up_to_them_and_no_further() {
    let down = step(&lot(), restated(2, 80, 800_001)).expect("down").next;
    assert_eq!(down.qty(), shares(80));
    assert_eq!(down.own_qty(), shares(100), "the lot's own count is kept");
    let up = step(&down, restated(3, 1_100, 4_206_000)).expect("up").next;
    assert_eq!(up.qty(), shares(100));
    // ceil(800,001 × 100 / 80) at the book's average, not the broker's blended one.
    assert_eq!(up.cost_basis(), money(1_000_002));
    assert_eq!(up.own_qty(), shares(100));
    assert_eq!(up.initial_risk_1r(), money(60_000));
    // A round trip through the wire keeps the own count.
    let json = serde_json::to_string(&down).expect("serialize");
    let back: PositionState = serde_json::from_str(&json).expect("restore");
    assert_eq!(back.own_qty(), shares(100));
    // A lot whose book is its own shares writes no own count (its bytes are what they were).
    assert!(!serde_json::to_string(&lot()).unwrap().contains("own_qty"));
}

/// Fewer shares at their cost: the book is the broker's and the 1R stays as frozen (the risk
/// fell, the budget never shrinks); the average rounds up from the stated cost.
#[test]
fn fewer_shares_than_the_book_keep_the_frozen_1r() {
    let next = step(&lot(), restated(2, 80, 800_001))
        .expect("restated")
        .next;
    assert_eq!(next.qty(), shares(80));
    assert_eq!(next.cost_basis(), money(800_001));
    assert_eq!(next.avg_price(), price(10_001), "ceil(800,001 / 80)");
    assert_eq!(next.initial_risk_1r(), money(60_000));
}

/// The book the broker states already: no change.
#[test]
fn the_same_book_is_no_change() {
    let t = step(&lot(), restated(2, 100, 1_000_000)).expect("restated");
    assert_eq!(t.reason, ReasonCode::NoChange);
    assert_eq!(t.next.qty(), shares(100));
    assert_eq!(t.next.initial_risk_1r(), money(60_000));
}

/// The broker holds none of a lot no buy works for: the lot closes empty.
#[test]
fn a_broker_holding_none_closes_a_lot_with_no_live_buy() {
    let next = step(&lot(), restated(2, 0, 0)).expect("restated").next;
    assert_eq!(next.qty(), shares(0));
    assert_eq!(next.cost_basis(), money(0));
    assert_eq!(next.phase(), PositionPhase::Closed);
}

/// A sell working for more shares than the broker holds is a promise the restated book cannot
/// keep: refused, the book as it was; a closed lot and an ill-formed answer are refused too.
#[test]
fn a_restatement_under_the_working_sells_or_of_a_closed_lot_is_refused() {
    let selling = step(
        &lot(),
        PositionEvent::ExitOrderSubmitted {
            ordering: key(2),
            order_id: OrderId::new("sell-1").expect("order id"),
            qty: shares(100),
            purpose: Purpose::ProtectiveExit,
        },
    )
    .expect("registered")
    .next;
    assert!(matches!(
        step(&selling, restated(3, 60, 600_000)),
        Err(PositionError::RestateRefused(_))
    ));
    let closed = step(&lot(), restated(2, 0, 0)).expect("closed").next;
    assert!(matches!(
        step(&closed, restated(3, 10, 100_000)),
        Err(PositionError::RestateRefused(_))
    ));
    assert!(
        step(&lot(), restated(2, 10, 0)).is_err(),
        "shares need a cost"
    );
    assert!(
        step(
            &lot(),
            PositionEvent::BrokerRestated {
                ordering: key(2),
                qty: shares(10),
                cost_basis: Money::new(100_000, 4).unwrap(),
            }
        )
        .is_err(),
        "the lot's money scale"
    );
}
