//! A capital action on a held lot (`plan/LIVE.md` LIVE-12): a split, reverse split or
//! bonus issue re-bases the quantity, the average, the stops, the ladder and the mark
//! by one share factor; the money the lot cost, the frozen 1R and the lot's orders and
//! fills (broker statements, in the shares of their own day) do not move.
//!
//! The lot is `golden_reducer`'s base: 100 shares at 100.00, stop 95.00, 1R 600.00,
//! a ladder leg 98.00 × 50 and a pyramid leg 105.00 × 40.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    BrokerTruth, EntryOpen, FillId, HoldPolicy, LadderRung, OrderId, PlannedLadder, PolicyContext,
    PositionError, PositionEvent, PositionIntent, PositionOpen, PositionPhase, PositionState,
    PromotionGate, Purpose, QtyFactor, ReasonCode, RebaseStatus, Reservation, ReservationClass,
    RungId, RungKind, RungStatus, Side, Sleeve, Transition, reduce_position,
};

const SCALE: u8 = 2;
const EX: i32 = 20_600;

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

fn lot(qty: i64) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("US:AAA").expect("instrument"),
        qty: shares(qty),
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

fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    step(state, event).expect("transition").next
}

fn action(seq: u64, revision: u32, num: i64, den: i64) -> PositionEvent {
    PositionEvent::CorporateAction {
        ordering: key(seq),
        action_id: "massive_ca:split:AAA:e0".to_string(),
        revision,
        ex_date: EX,
        qty_num: num,
        qty_den: den,
    }
}

fn holdings(seq: u64, qty: i64, avg: i64) -> PositionEvent {
    PositionEvent::Reconciled {
        ordering: key(seq),
        broker_truth: BrokerTruth {
            qty: shares(qty),
            avg_price: price(avg),
            orders: Vec::new(),
        },
    }
}

fn trigger(state: &PositionState, id: &str) -> (i64, i64, RungStatus) {
    let (_, rung) = state
        .ladder()
        .by_id(&RungId::new(id).expect("rung id"))
        .expect("rung");
    (
        rung.trigger_price().raw(),
        rung.planned_qty().raw(),
        rung.status(),
    )
}

/// A 2:1 split: twice the shares at half the price, the cost and the 1R untouched,
/// every plan price halved, the unsent legs' sizes doubled, the committed risk not
/// grown; provisional until the broker shows 200 shares.
#[test]
fn a_forward_split_rebases_the_book_and_the_plan() {
    let before = lot(100);
    let t = step(&before, action(2, 0, 2, 1)).expect("rebased");
    assert_eq!(t.reason, ReasonCode::CorporateActionRebased);
    assert!(t.intents.is_empty());
    let s = &t.next;
    assert_eq!(s.qty(), shares(200));
    assert_eq!(s.cost_basis(), before.cost_basis());
    assert_eq!(s.avg_price(), price(5_000));
    assert_eq!(s.stop(), Some(price(4_750)));
    assert_eq!(s.initial_stop(), Some(price(4_750)));
    assert_eq!(s.initial_risk_1r(), before.initial_risk_1r());
    assert_eq!(trigger(s, "L1"), (4_900, 100, RungStatus::Planned));
    assert_eq!(trigger(s, "P1"), (5_250, 80, RungStatus::Planned));
    assert!(
        s.total_committed_risk().unwrap().raw() <= before.total_committed_risk().unwrap().raw()
    );
    assert_eq!(s.phase(), PositionPhase::Open);
    let [rebase] = s.rebases() else {
        panic!("{:?}", s.rebases())
    };
    assert_eq!(rebase.status, RebaseStatus::Provisional);
    assert_eq!(rebase.expected_qty, shares(200));
    assert_eq!(rebase.qty_factor, QtyFactor::new(2, 1).unwrap());
    assert_eq!(rebase.removed_cost, money(0));

    // The broker shows 200: confirmed. Another quantity leaves it provisional.
    let confirmed = apply(s, holdings(3, 200, 5_000));
    assert_eq!(confirmed.rebases()[0].status, RebaseStatus::Confirmed);
    let off = apply(s, holdings(3, 150, 5_000));
    assert_eq!(off.rebases()[0].status, RebaseStatus::Provisional);

    // The same revision again is no change.
    let again = step(s, action(4, 0, 2, 1)).expect("no change");
    assert_eq!(again.reason, ReasonCode::NoChange);
    assert_eq!(again.next.qty(), shares(200));
}

/// A 1:10 consolidation of 105 shares: 10 whole shares, half a share paid in cash; the
/// cost that half carried leaves the lot (rounded so the kept cost never grows); stops
/// ×10 up; the ladder's unsent legs ÷10.
#[test]
fn a_consolidation_pays_the_fraction_and_rebases_up() {
    let before = lot(105);
    let s = apply(&before, action(2, 0, 1, 10));
    assert_eq!(s.qty(), shares(10));
    let kept = before.cost_basis().raw() * 10 * 10 / 105;
    assert_eq!(s.cost_basis(), money(kept));
    assert_eq!(
        s.rebases()[0].removed_cost,
        money(before.cost_basis().raw() - kept)
    );
    assert_eq!(s.rebases()[0].fraction_rem, 5, "half a share = 5/10");
    assert_eq!(s.avg_price(), price((kept + 9) / 10));
    assert_eq!(s.stop(), Some(price(95_000)));
    assert_eq!(trigger(&s, "L1"), (98_000, 5, RungStatus::Planned));
    assert_eq!(trigger(&s, "P1"), (105_000, 4, RungStatus::Planned));
}

/// The stop is read against new-basis prints (lead 2026-10-11 ①): before the action
/// a 2:1 print of 49.00 would breach the old 95.00 stop — the stray protective sale
/// of the old quantity this prevents —, after it the same print is above the re-based
/// 47.50, and a print under 47.50 arms protection whose deadline sells all 200 shares.
#[test]
fn the_rebased_stop_protects_on_new_basis_prints() {
    let before = lot(100);
    let stale = apply(
        &before,
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(4_900),
            structure_low: None,
        },
    );
    assert!(
        stale.protection_due_ns().is_some(),
        "the old stop misreads a split print"
    );

    let s = apply(&before, action(2, 0, 2, 1));
    let above = apply(
        &s,
        PositionEvent::MarketData {
            ordering: key(3),
            last: price(4_900),
            structure_low: None,
        },
    );
    assert_eq!(above.protection_due_ns(), None);
    let breached = apply(
        &above,
        PositionEvent::MarketData {
            ordering: key(4),
            last: price(4_700),
            structure_low: None,
        },
    );
    let due = breached.protection_due_ns().expect("armed");
    let t = step(
        &breached,
        PositionEvent::Clock {
            ordering: key(5),
            now_ns: due + 1,
        },
    )
    .expect("deadline");
    assert_eq!(t.reason, ReasonCode::ProtectionDeadlineMissed);
    assert!(t.intents.iter().any(|intent| matches!(
        intent,
        PositionIntent::OrderIntent {
            side: Side::Sell,
            purpose: Purpose::ProtectiveExit,
            qty,
            ..
        } if *qty == shares(200)
    )));
}

/// Refused while an order would straddle the ex-date, and under unknown broker truth
/// (the reducer emits nothing there); the lot is unchanged and the caller reconciles.
#[test]
fn a_live_order_or_unknown_truth_refuses_the_rebase() {
    let before = lot(100);
    let working = apply(
        &before,
        PositionEvent::AddRequested {
            ordering: key(2),
            tranche_idx: 0,
            order_id: order("add-1"),
            max_qty: None,
        },
    );
    assert!(matches!(
        step(&working, action(3, 0, 2, 1)),
        Err(PositionError::RebaseRefused(_))
    ));
    let unknown = apply(
        &before,
        PositionEvent::LostAck {
            ordering: key(2),
            order_id: None,
        },
    );
    assert!(step(&unknown, action(3, 0, 2, 1)).is_err());
    assert!(
        matches!(
            step(&lot(5), action(2, 0, 1, 10)),
            Err(PositionError::RebaseRefused(_))
        ),
        "no whole share left"
    );
}

/// A later ledger revision with another factor (owner decision via the lead): while
/// provisional the book is re-based again from the lot it started from, kept as a
/// correction. Once the broker confirmed the quantity, that quantity is the factor: a
/// revision contradicting it is refused (re-pricing alone would break the frozen 1R —
/// 200 shares under a 3:1 stop), and so is an older revision.
#[test]
fn a_correction_rebases_from_the_start_or_moves_prices_only() {
    let before = lot(100);
    let provisional = apply(&before, action(2, 0, 2, 1));
    let corrected = step(&provisional, action(3, 1, 3, 1)).expect("corrected");
    assert_eq!(corrected.reason, ReasonCode::CorporateActionCorrected);
    let s = &corrected.next;
    assert_eq!(s.qty(), shares(300));
    assert_eq!(s.cost_basis(), before.cost_basis());
    assert_eq!(s.rebases()[0].expected_qty, shares(300));
    assert_eq!(s.rebases()[0].corrections.len(), 1);
    assert_eq!(
        s.rebases()[0].corrections[0].status,
        RebaseStatus::Provisional
    );
    assert!(
        s.stop().unwrap().raw() >= 9_500 / 3,
        "the stop never loosens on the new basis"
    );

    let confirmed = apply(&provisional, holdings(3, 200, 5_000));
    assert!(
        matches!(
            step(&confirmed, action(4, 1, 3, 1)),
            Err(PositionError::RebaseRefused(_))
        ),
        "the broker confirmed 2:1"
    );
    let recorded = step(&confirmed, action(4, 1, 2, 1)).expect("same factor, later revision");
    assert_eq!(recorded.reason, ReasonCode::CorporateActionCorrected);
    assert_eq!(recorded.next.rebases()[0].revision, 1);
    assert_eq!(recorded.next.qty(), shares(200));
    assert!(
        matches!(
            step(&recorded.next, action(5, 0, 2, 1)),
            Err(PositionError::RebaseRefused(_))
        ),
        "an older revision"
    );
}

/// The rebased lot round-trips its wire form through the restore gate, and a lot with
/// no action writes no `rebases` field (its stored bytes do not change).
#[test]
fn a_rebased_lot_restores_and_an_untouched_one_keeps_its_bytes() {
    let s = apply(&lot(100), action(2, 0, 2, 1));
    let json = serde_json::to_string(&s).expect("serialize");
    let back: PositionState = serde_json::from_str(&json).expect("restore");
    assert_eq!(back, s);
    let plain = serde_json::to_value(lot(100)).expect("serialize");
    assert!(plain.get("rebases").is_none());
}

/// The pyramid bookkeeping reads the entry's fills on today's basis: 100 shares bought
/// before a 2:1 split count as 200.
#[test]
fn the_pyramid_base_is_on_the_current_basis() {
    let opened = PositionState::open_entry(EntryOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("US:AAA").expect("instrument"),
        order_id: order("entry"),
        qty: shares(100),
        limit_price: price(10_000),
        initial_stop: Some(price(9_500)),
        initial_risk_1r: money(50_000),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: Reservation::new(ReservationClass::HardReserved, shares(100), price(10_000))
            .expect("claim"),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open");
    let bought = apply(
        &opened,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: FillId::new("f-entry").expect("fill"),
            order_id: order("entry"),
            side: Side::Buy,
            qty: shares(100),
            price: price(10_000),
        },
    );
    assert_eq!(bought.pyramid_book().unwrap().base_qty, 100);
    let split = apply(&bought, action(3, 0, 2, 1));
    assert_eq!(split.pyramid_book().unwrap().base_qty, 200);
    assert!(split.is_prior_order(&order("entry")));
    assert_eq!(
        split.order_basis_factor(&order("entry")).unwrap(),
        QtyFactor::new(2, 1).unwrap()
    );
}
