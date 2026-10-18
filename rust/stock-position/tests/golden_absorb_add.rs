//! Goldens of the absorption add (`plan/impl/FLOW-1018.md` §1-5 rule 4, G-10; lead 10-18
//! decision B): the one system add allowed under the average, by its own lines — never a
//! pyramid's (`PyramidWhileLosing` stays as it is) and never a person's. A structure confirmed
//! (the absorption reclaim), a risk cap, once a filing: the opposite of an impulsive average-down
//! (`AGENTS.md` §2).
//!
//! One hand-computed lot, KRW at scale 2: 100 shares bought at 100.00, stop 95.00, 1R 500.00, no
//! legs. A reduce filing trims 33 (67 held, cost 6,700.00); the price is at 98.00, under the
//! average; the stop is raised to the reclaim's floor, 96.00. The add: 20 at 98.00 — its whole
//! fill leaves `6,700.00 + 1,960.00 − 96.00 × 87 = 308.00` of open risk, within the 1R.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    AbsorbGrant, EntryOpen, FillId, HoldPolicy, Invariant, OrderId, PlannedLadder, PolicyContext,
    PositionError, PositionEvent, PositionIntent, PositionState, PromotionGate, Purpose,
    ReasonCode, Reservation, ReservationClass, RungId, Side, Sleeve, Transition, reduce_position,
};

const SCALE: u8 = 2;
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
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
    pinned("S04_SWING_BREAKOUT")
}

/// A pin managed by `owner`.
fn pinned(owner: &str) -> PositionPin {
    PositionPin::new(
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.6.2".to_string(),
        "scn-1".to_string(),
        1,
        "4.0.0".to_string(),
        "dec-1".to_string(),
        owner.to_string(),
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

/// 100 shares bought at 100.00, stop 95.00, 1R 500.00; a reduce filing's trim sold 33 at 97.00;
/// the price at 98.00; the stop at `stop`.
fn trimmed(stop: i64) -> PositionState {
    trimmed_lot(pin(), stop)
}

/// [`trimmed`] under `pin`.
fn trimmed_lot(pin: PositionPin, stop: i64) -> PositionState {
    let opened = PositionState::open_entry(EntryOpen {
        pin,
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        order_id: order("entry"),
        qty: shares(100),
        limit_price: price(10_000),
        initial_stop: Some(price(9_500)),
        initial_risk_1r: Money::new(50_000, SCALE).expect("1R"),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(100), price(10_000))
            .expect("claim"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let mut state = apply(
        &opened,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: FillId::new("f-entry").expect("fill id"),
            order_id: order("entry"),
            side: Side::Buy,
            qty: shares(100),
            price: price(10_000),
        },
    );
    state = apply(
        &state,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("trim"),
            qty: shares(33),
            purpose: Purpose::Reduce,
        },
    );
    state = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: FillId::new("f-trim").expect("fill id"),
            order_id: order("trim"),
            side: Side::Sell,
            qty: shares(33),
            price: price(9_700),
        },
    );
    state = apply(
        &state,
        PositionEvent::MarketData {
            ordering: key(5),
            last: price(9_800),
            structure_low: None,
        },
    );
    if stop > 9_500 {
        state = apply(
            &state,
            PositionEvent::StopUpdateRequested {
                ordering: key(6),
                new_stop: price(stop),
            },
        );
    }
    state
}

fn absorb(seq: u64, qty: i64, limit: i64) -> PositionEvent {
    PositionEvent::AbsorbAddRequested {
        ordering: key(seq),
        rung_id: RungId::new(format!("pyramid{seq}")).expect("rung id"),
        limit: price(limit),
        qty: shares(qty),
        order_id: order(&format!("absorb-{seq}")),
        grant: AbsorbGrant {
            filing: "20261016000123".to_owned(),
            trim: order("trim"),
            floor: price(9_600),
        },
    }
}

/// Under the average (98.00 against 100.00), over the stop raised to the reclaim's floor, within
/// the trim's 33 shares and the 1R: the add goes, its rung carrying the filing and the floor, the
/// 1R unmoved — and a document read back keeps them.
#[test]
fn an_absorption_add_buys_back_under_the_average_within_its_lines() {
    let state = trimmed(9_600);
    assert_eq!(state.qty(), shares(67));
    assert_eq!(state.avg_price(), price(10_000));
    let t = step(&state, absorb(10, 20, 9_800)).expect("the absorption add goes");
    assert_eq!(t.reason, ReasonCode::AbsorbAdded);
    let [
        PositionIntent::OrderIntent {
            side: Side::Buy,
            qty,
            limit: Some(limit),
            purpose: Purpose::Add,
            ..
        },
    ] = t.intents.as_slice()
    else {
        panic!("one add order: {:?}", t.intents);
    };
    assert_eq!((*qty, *limit), (shares(20), price(9_800)));
    let rung = t
        .next
        .ladder()
        .by_id(&RungId::new("pyramid10").expect("rung id"))
        .map(|(_, rung)| rung.clone())
        .expect("the rung");
    let mark = rung.absorb().expect("an absorption add's mark");
    assert_eq!(mark.filing, "20261016000123");
    assert_eq!(mark.floor, price(9_600));
    assert_eq!(
        t.next.initial_risk_1r(),
        Money::new(50_000, SCALE).expect("1R")
    );
    let doc = serde_json::to_value(&t.next).expect("json");
    let back: PositionState = serde_json::from_value(doc).expect("reads back");
    assert_eq!(back, t.next);
}

/// Each line refuses on its own: the stop under the reclaim's floor (never lowered to make room
/// — it is raised first), more than the trim sold, a price at the stop, an open risk over the 1R
/// (33 at 103.10: `6,700.00 + 3,402.30 − 96.00 × 100 = 502.30`), a kill.
#[test]
fn an_absorption_add_never_passes_its_lines() {
    let refused =
        |state: &PositionState, event: PositionEvent| step(state, event).expect_err("refused");
    assert!(matches!(
        refused(&trimmed(9_500), absorb(10, 20, 9_800)),
        PositionError::InvalidField { .. }
    ));
    assert!(matches!(
        refused(&trimmed(9_600), absorb(10, 34, 9_800)),
        PositionError::InvalidField { .. }
    ));
    assert_eq!(
        refused(&trimmed(9_600), absorb(10, 20, 9_600)),
        PositionError::InvariantViolated(Invariant::BelowInvalidation)
    );
    assert_eq!(
        refused(&trimmed(9_600), absorb(10, 33, 10_310)),
        PositionError::InvariantViolated(Invariant::RiskBudgetFixed)
    );
    let killed = apply(
        &trimmed(9_600),
        PositionEvent::Kill {
            ordering: key(9),
            engaged: true,
        },
    );
    assert_eq!(
        refused(&killed, absorb(10, 20, 9_800)),
        PositionError::InvariantViolated(Invariant::KillNewRiskBlocked)
    );
}

/// The trim's own order is the cap's source: a trim still working holds the add until it ends;
/// once a filing — a second absorption add of the same filing is refused after the first bought,
/// whatever the sidecar says (G2 audit MED 7).
#[test]
fn an_absorption_add_waits_for_its_trim_and_answers_its_filing_once() {
    let working = {
        let mut state = trimmed(9_600);
        state = apply(
            &state,
            PositionEvent::ExitOrderSubmitted {
                ordering: key(7),
                order_id: order("trim-2"),
                qty: shares(10),
                purpose: Purpose::Reduce,
            },
        );
        state
    };
    let mut grant_on_working = absorb(10, 20, 9_800);
    if let PositionEvent::AbsorbAddRequested { grant, .. } = &mut grant_on_working {
        grant.trim = order("trim-2");
    }
    assert!(matches!(
        step(&working, grant_on_working).expect_err("refused"),
        PositionError::InvalidField { .. }
    ));

    let added = apply(&trimmed(9_600), absorb(10, 20, 9_800));
    let bought = apply(
        &added,
        PositionEvent::Fill {
            ordering: key(11),
            fill_id: FillId::new("f-absorb").expect("fill id"),
            order_id: order("absorb-10"),
            side: Side::Buy,
            qty: shares(20),
            price: price(9_800),
        },
    );
    assert_eq!(bought.qty(), shares(87));
    assert!(matches!(
        step(&bought, absorb(12, 5, 9_800)).expect_err("once a filing"),
        PositionError::UnplannedAdd(_)
    ));
}

/// A person's lot (lead 10-18): the reducer refuses every system add on it — the absorption add
/// and a pyramid's, whatever their own lines say — and the person's own add goes.
#[test]
fn a_persons_lot_takes_no_system_add() {
    let person = trimmed_lot(
        pinned(stock_domain::package::HUMAN_MANUAL_STRATEGY_ID),
        9_600,
    );
    assert!(matches!(
        step(&person, absorb(10, 20, 9_800)).expect_err("no absorption add"),
        PositionError::UnplannedAdd(_)
    ));
    assert!(matches!(
        step(
            &person,
            PositionEvent::PyramidRequested {
                ordering: key(10),
                rung_id: RungId::new("pyramid1").expect("rung id"),
                limit: price(9_800),
                qty: shares(20),
                order_id: order("pyramid-10"),
            },
        )
        .expect_err("no pyramid add"),
        PositionError::UnplannedAdd(_)
    ));
    let t = step(
        &person,
        PositionEvent::HumanAddRequested {
            ordering: key(10),
            rung_id: RungId::new("human10").expect("rung id"),
            limit: price(9_800),
            qty: shares(20),
            order_id: order("human-10"),
        },
    )
    .expect("the person's own add goes");
    assert_eq!(t.reason, ReasonCode::TrancheAdded);
}

/// The pyramid's line is unchanged: a pyramid add under the average is still refused
/// (`PyramidWhileLosing`) — only the absorption add's own block lets an add under it.
#[test]
fn a_pyramid_add_under_the_average_is_still_refused() {
    let refused = step(
        &trimmed(9_600),
        PositionEvent::PyramidRequested {
            ordering: key(10),
            rung_id: RungId::new("pyramid1").expect("rung id"),
            limit: price(9_800),
            qty: shares(20),
            order_id: order("pyramid-10"),
        },
    )
    .expect_err("refused");
    assert_eq!(
        refused,
        PositionError::InvariantViolated(Invariant::PyramidWhileLosing)
    );
}
