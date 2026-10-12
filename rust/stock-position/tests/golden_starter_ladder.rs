//! Starter-and-ladder lot goldens (`STRATEGY.md` §5-2, `SWING_STARTER_LADDER_V1`).
//!
//! One hand-computed lot, KRW at scale 0: NAV 20,000,000, 1R = 0.5 % =
//! 100,000. The starter is sent for 34 shares at 10,000 (`ceil(100/3)` of the
//! 100 shares 1R buys at the starter, stop 9,000). The plan, every rung
//! `PLANNED`:
//!
//! | rung | kind | price | planned |
//! |---|---|---|---|
//! | `main` | MAIN | 10,609 (trigger 10,300 + 3 % chase) | 41 = floor(66,000 / 1,609) |
//! | `leg2` | LADDER | 9,800 | 34 |
//! | `leg3` | LADDER | 9,600 | 32 |
//!
//! Starter + both legs filled: 34 × 1,000 + 34 × 800 + 32 × 600 = 80,400 ≤ 1R.
//! Starter + main filled: 34,000 + 41 × 1,609 = 99,969 ≤ 1R.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    EntryOpen, ExitReason, FillId, HoldPolicy, Invariant, LadderRung, OrderId, PlannedLadder,
    PolicyContext, PositionError, PositionEvent, PositionIntent, PositionPhase, PositionState,
    PromotionGate, Purpose, ReasonCode, Reservation, ReservationClass, RungId, RungKind,
    RungStatus, SagaState, Side, Sleeve, Transition, reduce_position,
};

const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const BUDGET: i64 = 100_000;
const STARTER: i64 = 10_000;
const STOP: i64 = 9_000;
const STARTER_QTY: i64 = 34;
const MAIN: i64 = 10_609;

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
        "1.1.0".to_string(),
        "scn-1".to_string(),
        1,
        "1.0.0".to_string(),
        "starter:cand@1".to_string(),
        "S04_SWING_BREAKOUT".to_string(),
    )
    .expect("pin")
}

fn rung(id: &str, kind: RungKind, at: i64, qty: i64) -> LadderRung {
    LadderRung::new(RungId::new(id).expect("id"), kind, price(at), shares(qty)).expect("rung")
}

fn plan() -> PlannedLadder {
    PlannedLadder::new(vec![
        rung("main", RungKind::Main, MAIN, 41),
        rung("leg2", RungKind::Ladder, 9_800, 34),
        rung("leg3", RungKind::Ladder, 9_600, 32),
    ])
    .expect("plan")
}

fn opening(ladder: PlannedLadder) -> EntryOpen {
    EntryOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        order_id: order("starter"),
        qty: shares(STARTER_QTY),
        limit_price: price(STARTER),
        initial_stop: Some(price(STOP)),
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
    }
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

fn status(state: &PositionState, id: &str) -> RungStatus {
    state
        .ladder()
        .by_id(&RungId::new(id).expect("id"))
        .expect("rung")
        .1
        .status()
}

fn add_qty(t: &Transition<PositionState, PositionIntent>) -> (i64, Option<Price>) {
    t.intents
        .iter()
        .find_map(|intent| match intent {
            PositionIntent::OrderIntent {
                purpose: Purpose::Add,
                qty,
                limit,
                ..
            } => Some((qty.raw(), *limit)),
            _ => None,
        })
        .expect("an ADD intent")
}

/// The starter sent and filled: 34 held, the claim committed.
fn starter_filled() -> PositionState {
    let sent = PositionState::open_entry(opening(plan())).expect("open");
    apply(&sent, fill(2, "f-starter", "starter", STARTER_QTY, STARTER))
}

#[test]
fn a_starter_lot_opens_with_its_plan_and_claims_only_the_starter_in_cash() {
    let sent = PositionState::open_entry(opening(plan())).expect("open");
    assert_eq!(sent.reservation().reserved_qty(), shares(STARTER_QTY));
    assert_eq!(sent.reservation().class(), ReservationClass::HardReserved);
    // 41 × 10,609 + 34 × 9,800 + 32 × 9,600 — a priority right, no cash.
    assert_eq!(sent.conditional_claim().expect("claim").raw(), 1_075_369);
    // Only the working starter is committed risk: 34 × 1,000.
    assert_eq!(sent.total_committed_risk().expect("risk").raw(), 34_000);
    // The wire round trip keeps the plan.
    let wire = serde_json::to_string(&sent).expect("serialize");
    let back: PositionState = serde_json::from_str(&wire).expect("restore");
    assert_eq!(back, sent);
}

#[test]
fn a_plan_that_does_not_fit_the_starter_is_refused() {
    let refuse = |ladder: Result<PlannedLadder, PositionError>| -> String {
        match ladder {
            Err(error) => error.to_string(),
            Ok(ladder) => PositionState::open_entry(opening(ladder))
                .expect_err("refused")
                .to_string(),
        }
    };
    // A ladder leg at the starter is not below it.
    let at_starter = refuse(PlannedLadder::new(vec![rung(
        "leg2",
        RungKind::Ladder,
        STARTER,
        10,
    )]));
    assert!(at_starter.contains("below the entry limit"), "{at_starter}");
    // A leg larger than the starter averages down with more size.
    let larger = refuse(PlannedLadder::new(vec![rung(
        "leg2",
        RungKind::Ladder,
        9_800,
        STARTER_QTY + 1,
    )]));
    assert!(larger.contains("non-increasing"), "{larger}");
    // The main entry is the breakout, above the starter.
    let low_main = refuse(PlannedLadder::new(vec![rung(
        "main",
        RungKind::Main,
        9_900,
        10,
    )]));
    assert!(low_main.contains("above the starter"), "{low_main}");
    // At most one main, and above every ladder leg.
    let two = refuse(PlannedLadder::new(vec![
        rung("m1", RungKind::Main, 10_600, 10),
        rung("m2", RungKind::Main, 10_700, 10),
    ]));
    assert!(two.contains("at most one main"), "{two}");
    let under = refuse(PlannedLadder::new(vec![
        rung("main", RungKind::Main, 9_700, 10),
        rung("leg2", RungKind::Ladder, 9_800, 10),
    ]));
    assert!(under.contains("above every ladder leg"), "{under}");
    // A discarded rung is not a fresh plan.
    let wire = r#"{"rungs":[{"id":"leg2","kind":"LADDER","trigger_price":{"raw":9800,"scale":0},"planned_qty":{"raw":10,"scale":0},"status":"DISCARDED","order":null}]}"#;
    let discarded: PlannedLadder = serde_json::from_str(wire).expect("a discarded rung restores");
    let stale = refuse(Ok(discarded));
    assert!(stale.contains("PLANNED"), "{stale}");
    // A discarded rung never carries an order.
    let forged = r#"{"rungs":[{"id":"leg2","kind":"LADDER","trigger_price":{"raw":9800,"scale":0},"planned_qty":{"raw":10,"scale":0},"status":"DISCARDED","order":{"order_id":"o","submitted":{"raw":10,"scale":0},"cumulative_filled":{"raw":0,"scale":0},"remaining":{"raw":10,"scale":0},"cancelled":{"raw":0,"scale":0},"unnamed_filled":{"raw":0,"scale":0}}}]}"#;
    assert!(serde_json::from_str::<PlannedLadder>(forged).is_err());
}

#[test]
fn starter_only_fill_commits_one_third_of_the_budget() {
    let lot = starter_filled();
    assert_eq!(lot.qty(), shares(STARTER_QTY));
    assert_eq!(lot.reservation().saga(), SagaState::Committed);
    assert_eq!(lot.reservation().reserved_qty(), shares(0));
    assert_eq!(lot.planned_risk().expect("risk").raw(), 34_000);
    assert_eq!(status(&lot, "main"), RungStatus::Planned);
    assert_eq!(lot.stop(), Some(price(STOP)));
}

#[test]
fn starter_then_main_lands_inside_one_r_and_the_main_needs_no_profit() {
    let lot = starter_filled();
    // The mark sits below the starter: a pyramid would be refused here, the
    // planned main is not.
    let lot = apply(
        &lot,
        PositionEvent::MarketData {
            ordering: key(3),
            last: price(9_950),
            structure_low: None,
        },
    );
    let sent = step(&lot, add(4, 0, "main-o")).expect("main sent");
    assert_eq!(sent.reason, ReasonCode::TrancheAdded);
    assert_eq!(add_qty(&sent), (41, Some(price(MAIN))));
    // The claim takes the main's shares HARD: committed 34 stay committed.
    assert_eq!(sent.next.reservation().saga(), SagaState::Partial);
    assert_eq!(sent.next.reservation().reserved_qty(), shares(41));
    assert_eq!(sent.next.reservation().committed_qty(), shares(STARTER_QTY));
    let held = apply(&sent.next, fill(5, "f-main", "main-o", 41, MAIN));
    assert_eq!(held.qty(), shares(75));
    assert_eq!(held.reservation().saga(), SagaState::Committed);
    assert_eq!(held.total_committed_risk().expect("risk").raw(), 99_969);
    assert!(held.total_committed_risk().expect("risk").raw() <= BUDGET);
    assert_eq!(held.stop(), Some(price(STOP)), "inside 1R: no raise");
}

#[test]
fn a_filled_leg_shrinks_the_main_so_the_two_branches_never_both_spend_1r() {
    let lot = starter_filled();
    let leg = step(&lot, add(3, 1, "leg2-o")).expect("leg2 sent");
    assert_eq!(add_qty(&leg), (34, Some(price(9_800))));
    let lot = apply(&leg.next, fill(4, "f-leg2", "leg2-o", 34, 9_800));
    assert_eq!(lot.total_committed_risk().expect("risk").raw(), 61_200);
    // 1R − 61,200 = 38,800 left: floor(38,800 / 1,609) = 24, not the 41 planned.
    let main = step(&lot, add(5, 0, "main-o")).expect("main sent");
    assert_eq!(add_qty(&main).0, 24);
    let lot = apply(&main.next, fill(6, "f-main", "main-o", 24, MAIN));
    assert!(lot.total_committed_risk().expect("risk").raw() <= BUDGET);
}

/// A resting leg commits its worst case while it rests: with leg2 resting the
/// main is sized against what both could cost.
#[test]
fn a_resting_leg_is_committed_risk_for_the_main() {
    let lot = starter_filled();
    let lot = step(&lot, add(3, 1, "leg2-o")).expect("leg2").next;
    assert_eq!(
        lot.total_committed_risk().expect("risk").raw(),
        34_000 + 27_200
    );
    let main = step(&lot, add(4, 0, "main-o")).expect("main");
    assert_eq!(add_qty(&main).0, 24);
}

#[test]
fn leg3_unfilled_expiry_releases_only_its_own_remainder() {
    let lot = starter_filled();
    let lot = apply(
        &lot,
        PositionEvent::RungDiscarded {
            ordering: key(3),
            tranche_idx: 1,
        },
    );
    let lot = step(&lot, add(4, 2, "leg3-o")).expect("leg3 is next").next;
    assert_eq!(lot.reservation().reserved_qty(), shares(32));
    let pending = apply(
        &lot,
        PositionEvent::CancelRequested {
            ordering: key(5),
            order_id: order("leg3-o"),
        },
    );
    // A cancel request releases nothing.
    assert_eq!(status(&pending, "leg3"), RungStatus::CancelPending);
    assert_eq!(pending.reservation().reserved_qty(), shares(32));
    let expired = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(6),
            order_id: order("leg3-o"),
            released_qty: shares(32),
        },
    )
    .expect("expiry acknowledged");
    assert_eq!(status(&expired.next, "leg3"), RungStatus::Reaped);
    assert_eq!(expired.next.reservation().reserved_qty(), shares(0));
    assert_eq!(expired.next.reservation().saga(), SagaState::Committed);
    assert_eq!(expired.next.qty(), shares(STARTER_QTY));
    assert_eq!(expired.next.phase(), PositionPhase::Open);
}

#[test]
fn a_gap_through_discards_the_leg_and_invents_no_fill() {
    let lot = starter_filled();
    let before = lot.conditional_claim().expect("claim").raw();
    let discarded = step(
        &lot,
        PositionEvent::RungDiscarded {
            ordering: key(3),
            tranche_idx: 1,
        },
    )
    .expect("discarded");
    assert_eq!(discarded.reason, ReasonCode::RungDiscarded);
    assert!(discarded.intents.is_empty(), "no order, no fill");
    let lot = discarded.next;
    assert_eq!(status(&lot, "leg2"), RungStatus::Discarded);
    assert_eq!(lot.qty(), shares(STARTER_QTY));
    assert_eq!(
        lot.conditional_claim().expect("claim").raw(),
        before - 34 * 9_800
    );
    // The discarded leg cannot be taken, and cannot be discarded twice.
    assert!(matches!(
        step(&lot, add(4, 1, "leg2-o")),
        Err(PositionError::UnplannedAdd(_))
    ));
    assert!(matches!(
        step(
            &lot,
            PositionEvent::RungDiscarded {
                ordering: key(4),
                tranche_idx: 1
            }
        ),
        Err(PositionError::UnplannedAdd(_))
    ));
    // leg3 is now next in plan order.
    assert!(lot.ladder().is_next_of_kind(2));
}

#[test]
fn partial_fill_cancel_and_unknown_never_release_a_leg_early() {
    let lot = starter_filled();
    let lot = step(&lot, add(3, 1, "leg2-o")).expect("leg2").next;
    let lot = apply(
        &lot,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: FillId::new("f-leg2-a").expect("fill"),
            order_id: order("leg2-o"),
            side: Side::Buy,
            filled_qty: shares(10),
            remaining_qty: shares(24),
            price: price(9_800),
        },
    );
    assert_eq!(lot.reservation().reserved_qty(), shares(24));
    assert_eq!(lot.reservation().saga(), SagaState::Partial);
    let pending = apply(
        &lot,
        PositionEvent::CancelRequested {
            ordering: key(5),
            order_id: order("leg2-o"),
        },
    );
    assert_eq!(pending.reservation().reserved_qty(), shares(24));
    // SB-50: the lost answer names the held lot's open leg — the lot stays
    // open, the leg is unknown, its 24 stay claimed in their own saga and no
    // new buy goes until it resolves.
    let named = apply(
        &pending,
        PositionEvent::LostAck {
            ordering: key(6),
            order_id: Some(order("leg2-o")),
        },
    );
    assert_eq!(named.phase(), PositionPhase::Open);
    assert!(named.has_unknown_buy());
    assert_eq!(named.reservation(), pending.reservation());
    assert_eq!(
        step(&named, add(8, 0, "main-o")).expect_err("unknown buy"),
        PositionError::InvariantViolated(Invariant::UnknownBuyPending)
    );
    // Unattributable: the lot freezes.
    let unknown = apply(
        &pending,
        PositionEvent::LostAck {
            ordering: key(6),
            order_id: None,
        },
    );
    assert_eq!(unknown.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(unknown.reservation().saga(), SagaState::Unknown);
    assert_eq!(unknown.reservation().reserved_qty(), shares(24));
    // No release under UNKNOWN, and no new leg either.
    assert!(
        step(
            &unknown,
            PositionEvent::CancelAck {
                ordering: key(7),
                order_id: order("leg2-o"),
                released_qty: shares(24),
            }
        )
        .is_err()
    );
    assert_eq!(
        step(&unknown, add(8, 0, "main-o")).expect_err("frozen"),
        PositionError::InvariantViolated(Invariant::UnknownRecoveryFrozen)
    );
}

#[test]
fn kill_blocks_new_legs_and_a_protective_exit_still_runs() {
    let lot = starter_filled();
    let lot = step(&lot, add(3, 1, "leg2-o")).expect("leg2").next;
    let killed = step(
        &lot,
        PositionEvent::Kill {
            ordering: key(4),
            engaged: true,
        },
    )
    .expect("kill");
    // The resting leg is asked to cancel; the planned main stays planned.
    assert_eq!(status(&killed.next, "leg2"), RungStatus::CancelPending);
    assert_eq!(status(&killed.next, "main"), RungStatus::Planned);
    assert_eq!(
        step(&killed.next, add(5, 0, "main-o")).expect_err("no new risk"),
        PositionError::InvariantViolated(Invariant::KillNewRiskBlocked)
    );
    let exit = step(
        &killed.next,
        PositionEvent::ExitRequested {
            ordering: key(6),
            reason: ExitReason::Protective,
        },
    )
    .expect("protection is outside the kill");
    assert!(exit.intents.iter().any(|intent| matches!(
        intent,
        PositionIntent::OrderIntent {
            side: Side::Sell,
            purpose: Purpose::ProtectiveExit,
            ..
        }
    )));
    // An exiting lot claims nothing conditionally.
    assert_eq!(exit.next.conditional_claim().expect("claim").raw(), 0);
}

/// Thesis invalidated after the starter: the starter leaves at the market,
/// a resting leg is withdrawn with it.
#[test]
fn invalidation_after_the_starter_exits_it_and_withdraws_the_resting_leg() {
    let lot = starter_filled();
    let lot = step(&lot, add(3, 1, "leg2-o")).expect("leg2").next;
    let exit = step(
        &lot,
        PositionEvent::ExitRequested {
            ordering: key(4),
            reason: ExitReason::ThesisInvalidated,
        },
    )
    .expect("exit");
    assert_eq!(exit.next.phase(), PositionPhase::Exiting);
    assert!(exit.intents.iter().any(|intent| matches!(
        intent,
        PositionIntent::OrderIntent {
            side: Side::Sell,
            qty,
            ..
        } if qty.raw() == STARTER_QTY
    )));
    assert_eq!(status(&exit.next, "leg2"), RungStatus::CancelPending);
}
