//! Goldens of the TP1 guard (`plan/impl/FLOW-1018.md` §1-7, 정민님 2026-10-18 #7; lead T1.7
//! decision: one lot, a guard — not a split): once the lot first reached TP1, half its shares
//! are protected at `TP1 − ⌈0.3·D⌉` (`PositionEvent::Tp1GuardSet`); the sale bound to them
//! (`PositionEvent::Tp1GuardOrder` — their stop sale or TP2) takes them out, a partial fill
//! leaving the rest guarded at the same line; any other sale takes the structural shares first;
//! a split re-bases the guard with the lot.
//!
//! One hand-computed lot, KRW at scale 2: 100 shares bought at 100.00, stop 95.00, 1R 500.00, no
//! legs. The guard: 50 shares at 106.00.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    EntryOpen, FillId, HoldPolicy, OrderId, PlannedLadder, PolicyContext, PositionError,
    PositionEvent, PositionIntent, PositionPhase, PositionState, PromotionGate, Purpose,
    ReasonCode, Reservation, ReservationClass, Side, Sleeve, Transition, reduce_position,
};

const SCALE: u8 = 2;
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const LINK: &str = "pm:lot-1:TP1_GUARD_SET:500";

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

fn fill_id(id: &str) -> FillId {
    FillId::new(id).expect("fill id")
}

fn pin() -> PositionPin {
    PositionPin::new(
        "S04_SWING_BREAKOUT".to_string(),
        PACKAGE_HASH.to_string(),
        "1.6.2".to_string(),
        "scn-1".to_string(),
        1,
        "4.0.0".to_string(),
        "dec-1".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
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

/// 100 shares bought at 100.00 on the entry order, stop 95.00, 1R 500.00.
fn held() -> PositionState {
    let opened = PositionState::open_entry(EntryOpen {
        pin: pin(),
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
    apply(
        &opened,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: fill_id("f-entry"),
            order_id: order("entry"),
            side: Side::Buy,
            qty: shares(100),
            price: price(10_000),
        },
    )
}

fn guard_set(seq: u64, qty: i64, line: i64) -> PositionEvent {
    PositionEvent::Tp1GuardSet {
        ordering: key(seq),
        qty: shares(qty),
        line: price(line),
        link: LINK.to_owned(),
    }
}

fn submitted(seq: u64, id: &str, qty: i64, purpose: Purpose) -> PositionEvent {
    PositionEvent::ExitOrderSubmitted {
        ordering: key(seq),
        order_id: order(id),
        qty: shares(qty),
        purpose,
    }
}

/// A sale's fill: partial while `remaining` is left, the last one otherwise.
fn sold(seq: u64, id: &str, filled: i64, remaining: i64) -> PositionEvent {
    if remaining == 0 {
        return PositionEvent::Fill {
            ordering: key(seq),
            fill_id: fill_id(&format!("f-{seq}")),
            order_id: order(id),
            side: Side::Sell,
            qty: shares(filled),
            price: price(10_600),
        };
    }
    PositionEvent::PartialFill {
        ordering: key(seq),
        fill_id: fill_id(&format!("f-{seq}")),
        order_id: order(id),
        side: Side::Sell,
        filled_qty: shares(filled),
        remaining_qty: shares(remaining),
        price: price(10_600),
    }
}

fn guarded() -> PositionState {
    apply(&held(), guard_set(3, 50, 10_600))
}

fn guard_of(state: &PositionState) -> Option<(i64, i64, Option<String>)> {
    state.tp1_guard().map(|guard| {
        (
            guard.qty().raw(),
            guard.line().raw(),
            guard.order().map(ToString::to_string),
        )
    })
}

/// The guard is set on an open lot and is part of its document from then on; a lot without one
/// keeps the bytes it had before the field existed — an old document reads back the same.
#[test]
fn the_guard_is_set_on_an_open_lot_and_a_lot_without_one_keeps_its_bytes() {
    let before = held();
    let old = serde_json::to_value(&before).expect("json");
    assert!(old.get("tp1_guard").is_none(), "{old}");
    let restored: PositionState = serde_json::from_value(old).expect("an old document reads");
    assert_eq!(restored, before);

    let t = step(&before, guard_set(3, 50, 10_600)).expect("set");
    assert_eq!(t.reason, ReasonCode::Tp1GuardSet);
    assert!(t.intents.is_empty(), "the guard sends nothing");
    assert_eq!(guard_of(&t.next), Some((50, 10_600, None)));
    assert_eq!(
        t.next.stop(),
        Some(price(9_500)),
        "the lot's stop is its own"
    );
    assert_eq!(t.next.qty(), shares(100));
    let doc = serde_json::to_value(&t.next).expect("json");
    assert!(doc.get("tp1_guard").is_some(), "{doc}");
    let back: PositionState = serde_json::from_value(doc).expect("reads back");
    assert_eq!(back, t.next);
}

/// Refused: a quantity outside [1, held − 1], a line off the grid, no link, a guard already set,
/// a sale working (the lot not `OPEN`). A line under the stop is kept — the guarded shares' stop
/// is then the lot's (the higher of the two).
#[test]
fn the_guard_is_refused_outside_its_terms() {
    let lot = held();
    for (qty, why) in [(0, "no shares"), (100, "every share")] {
        assert!(step(&lot, guard_set(3, qty, 10_600)).is_err(), "{why}");
    }
    let under = apply(&lot, guard_set(3, 50, 9_400));
    assert_eq!(guard_of(&under), Some((50, 9_400, None)));
    assert_eq!(under.stop(), Some(price(9_500)));
    let off_grid = PositionEvent::Tp1GuardSet {
        ordering: key(3),
        qty: shares(50),
        line: Price::new(106, 0).expect("price"),
        link: LINK.to_owned(),
    };
    assert!(step(&lot, off_grid).is_err(), "off the grid");
    let no_link = PositionEvent::Tp1GuardSet {
        ordering: key(3),
        qty: shares(50),
        line: price(10_600),
        link: String::new(),
    };
    assert!(step(&lot, no_link).is_err(), "no link");
    assert!(
        step(&guarded(), guard_set(4, 40, 10_700)).is_err(),
        "set once"
    );
    let reducing = apply(&lot, submitted(3, "o-r", 10, Purpose::Reduce));
    assert_eq!(reducing.phase(), PositionPhase::Reducing);
    assert!(
        step(&reducing, guard_set(4, 50, 10_600)).is_err(),
        "a sale works"
    );
}

/// The guard's own sale takes its shares: 20 of 50 fill — 30 stay guarded at 106.00, still bound;
/// the other 30 fill — the guard ends, the structural 50 stay.
#[test]
fn the_guards_own_sale_takes_its_shares() {
    let bound = apply(
        &apply(&guarded(), submitted(4, "o-g", 50, Purpose::Reduce)),
        PositionEvent::Tp1GuardOrder {
            ordering: key(5),
            order_id: order("o-g"),
        },
    );
    assert_eq!(guard_of(&bound), Some((50, 10_600, Some("o-g".to_owned()))));
    let part = apply(&bound, sold(6, "o-g", 20, 30));
    assert_eq!(part.qty(), shares(80));
    assert_eq!(guard_of(&part), Some((30, 10_600, Some("o-g".to_owned()))));
    let done = apply(&part, sold(7, "o-g", 30, 0));
    assert_eq!(done.qty(), shares(50));
    assert_eq!(guard_of(&done), None, "the guarded half is sold");
    assert_eq!(done.phase(), PositionPhase::Open);
}

/// A cancelled guard sale unbinds: 20 sold, the other 30 cancelled — 30 stay guarded, unbound,
/// and a new sale may be bound.
#[test]
fn a_cancelled_guard_sale_leaves_the_rest_guarded() {
    let bound = apply(
        &apply(&guarded(), submitted(4, "o-g", 50, Purpose::Reduce)),
        PositionEvent::Tp1GuardOrder {
            ordering: key(5),
            order_id: order("o-g"),
        },
    );
    let part = apply(&bound, sold(6, "o-g", 20, 30));
    let cancelled = apply(
        &part,
        PositionEvent::ExitOrderCancelled {
            ordering: key(7),
            order_id: order("o-g"),
            cancelled_qty: shares(30),
        },
    );
    assert_eq!(guard_of(&cancelled), Some((30, 10_600, None)));
    let rebound = apply(
        &apply(&cancelled, submitted(8, "o-g2", 30, Purpose::Reduce)),
        PositionEvent::Tp1GuardOrder {
            ordering: key(9),
            order_id: order("o-g2"),
        },
    );
    assert_eq!(
        guard_of(&rebound),
        Some((30, 10_600, Some("o-g2".to_owned())))
    );
}

/// Any other sale takes the structural shares first: 30 of a 70-share reduce leave the guard's
/// 50; the other 40 leave the lot 30 — the guard keeps all of them, its line their stop.
#[test]
fn another_sale_takes_the_structural_shares_first() {
    let reducing = apply(&guarded(), submitted(4, "o-r", 70, Purpose::Reduce));
    let first = apply(&reducing, sold(5, "o-r", 30, 40));
    assert_eq!(first.qty(), shares(70));
    assert_eq!(guard_of(&first), Some((50, 10_600, None)));
    let second = apply(&first, sold(6, "o-r", 40, 0));
    assert_eq!(second.qty(), shares(30));
    assert_eq!(guard_of(&second), Some((30, 10_600, None)));
}

/// Bound only to a working sale of the lot within the guard, one at a time.
#[test]
fn a_sale_is_bound_only_within_the_guard() {
    let bind = |seq: u64, id: &str| PositionEvent::Tp1GuardOrder {
        ordering: key(seq),
        order_id: order(id),
    };
    let unguarded = apply(&held(), submitted(3, "o-g", 50, Purpose::Reduce));
    assert!(step(&unguarded, bind(4, "o-g")).is_err(), "no guard");
    assert!(step(&guarded(), bind(4, "o-x")).is_err(), "no such sale");
    let too_big = apply(&guarded(), submitted(4, "o-big", 60, Purpose::Reduce));
    assert!(
        step(&too_big, bind(5, "o-big")).is_err(),
        "more than the guard"
    );
    let two = apply(
        &apply(
            &apply(&guarded(), submitted(4, "o-a", 20, Purpose::Reduce)),
            submitted(5, "o-b", 20, Purpose::Reduce),
        ),
        bind(6, "o-a"),
    );
    assert!(step(&two, bind(7, "o-b")).is_err(), "one sale at a time");
    assert_eq!(
        step(&two, bind(7, "o-a")).expect("replay").reason,
        ReasonCode::NoChange
    );
}

/// The lot's full exit ends the guard with the lot.
#[test]
fn the_guard_ends_with_the_lot() {
    let exiting = apply(
        &guarded(),
        submitted(4, "o-x", 100, Purpose::ProtectiveExit),
    );
    let closed = apply(&exiting, sold(5, "o-x", 100, 0));
    assert_eq!(closed.qty(), shares(0));
    assert_eq!(guard_of(&closed), None);
}

/// A 2:1 split re-bases the guard with the lot: 100 shares at 53.00 (106.00 / 2).
#[test]
fn a_split_rebases_the_guard() {
    let split = apply(
        &guarded(),
        PositionEvent::CorporateAction {
            ordering: key(4),
            action_id: "massive_ca:split:005930:e0".to_string(),
            revision: 1,
            ex_date: 20_400,
            qty_num: 2,
            qty_den: 1,
        },
    );
    assert_eq!(split.qty(), shares(200));
    assert_eq!(guard_of(&split), Some((100, 5_300, None)));
    assert_eq!(split.stop(), Some(price(4_750)));
}
