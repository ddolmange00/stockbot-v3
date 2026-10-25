//! Reducer goldens.
//!
//! Test names follow the adversarial matrix rows of
//! `aibrain/intake/gpt auto check/GPT-PROPOSAL-8c-0002.md` §2 and the finding
//! ids of `GPT-AUTO-CHECK-8c-0002.md`, so a finding in either document maps to
//! a test without a translation step.
//!
//! The main fixture is one lot: 100 shares at 100.00, stop 95.00, a frozen 1R
//! budget of 600.00. Committed risk is therefore `1,000.00 − 100 × 95.00 =
//! 500.00` and the headroom for a planned add is `100.00`. The plan holds one
//! ladder leg (98.00 × 50) and one pyramid leg (105.00 × 40).

use stock_data::quant::limit_reaper::ReapTrigger;
use stock_data::quant::risk_sizer::NoEntryReason;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::LadderQuantities;
use stock_position::{
    BrokerTruth, ExitReason, FillId, HoldPolicy, Invariant, KillState, LadderRung, OrderId,
    PlannedLadder, PolicyContext, PositionError, PositionEvent, PositionIntent, PositionOpen,
    PositionPhase, PositionPolicy, PositionState, PromotionGate, Purpose, ReasonCode,
    ReconciledOrder, Reservation, ReservationClass, RungId, RungKind, RungStatus, SagaState, Side,
    Sleeve, Transition, reduce_position,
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

fn rung_id(id: &str) -> RungId {
    RungId::new(id).expect("rung id")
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
    LadderRung::new(rung_id(id), kind, price(trigger), shares(qty)).expect("rung")
}

fn reservation(qty: i64) -> Reservation {
    Reservation::new(ReservationClass::HardReserved, shares(qty), price(10_000))
        .expect("reservation")
}

fn lot(budget: i64, ladder: PlannedLadder, reserved: i64, sleeve: Sleeve) -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: InstrumentId::new("KRX:005930").expect("instrument"),
        qty: shares(100),
        avg_price: price(10_000),
        initial_stop: Some(price(9_500)),
        initial_risk_1r: money(budget),
        ladder,
        sleeve,
        reservation: reservation(reserved),
        opened_at_seq: key(1),
        clock_ns: 1_000,
    })
    .expect("open")
}

/// 1R = 600.00, one ladder leg (98.00 × 50) and one pyramid leg (105.00 × 40).
fn base() -> PositionState {
    lot(
        60_000,
        PlannedLadder::new(vec![
            rung("L1", RungKind::Ladder, 9_800, 50),
            rung("P1", RungKind::Pyramid, 10_500, 40),
        ])
        .expect("plan"),
        90,
        Sleeve::Swing,
    )
}

/// 1R = 660.00, two ladder legs that can rest at the same time.
fn two_ladder_lot() -> PositionState {
    lot(
        66_000,
        PlannedLadder::new(vec![
            rung("L1", RungKind::Ladder, 9_800, 50),
            rung("L2", RungKind::Ladder, 9_600, 30),
        ])
        .expect("plan"),
        80,
        Sleeve::Swing,
    )
}

/// 1R = 2,000.00 and one ten-share leg — plenty of budget, so the only ceiling
/// left is the order's own quantity.
fn ten_share_lot() -> PositionState {
    lot(
        200_000,
        PlannedLadder::new(vec![rung("C1", RungKind::Ladder, 9_800, 10)]).expect("plan"),
        10,
        Sleeve::Swing,
    )
}

fn gate(hidden_gem: u8, market: Option<bool>, tp1: bool) -> PromotionGate {
    PromotionGate {
        hidden_gem_conditions: hidden_gem,
        market_direction_pass: market,
        tp1_realised: tp1,
    }
}

fn context(promotion: PromotionGate) -> PolicyContext {
    PolicyContext::new(
        Quality::Healthy,
        Deadline::new(
            500,
            DeadlineClass::PmProtection,
            MissPolicy::FallbackProtection,
        )
        .expect("deadline"),
        promotion,
    )
    .expect("context")
}

fn ctx() -> PolicyContext {
    context(PromotionGate::blocked())
}

fn step(
    state: &PositionState,
    event: PositionEvent,
    ctx: &PolicyContext,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, ctx, &HoldPolicy)
}

fn apply(state: &PositionState, event: PositionEvent, ctx: &PolicyContext) -> PositionState {
    step(state, event, ctx).expect("transition").next
}

fn add_event(seq: u64, idx: usize, order_id: &str) -> PositionEvent {
    PositionEvent::AddRequested {
        ordering: key(seq),
        tranche_idx: idx,
        order_id: order(order_id),
        max_qty: None,
    }
}

/// The quantity of the single ADD order intent in a transition.
fn add_qty(t: &Transition<PositionState, PositionIntent>) -> i64 {
    t.intents
        .iter()
        .find_map(|i| match i {
            PositionIntent::OrderIntent {
                purpose: Purpose::Add,
                qty,
                ..
            } => Some(qty.raw()),
            _ => None,
        })
        .expect("an ADD order intent")
}

fn status_of(state: &PositionState, id: &str) -> RungStatus {
    state.ladder().by_id(&rung_id(id)).expect("rung").1.status()
}

fn remaining_of(state: &PositionState, order_id: &str) -> i64 {
    state
        .ladder()
        .by_order(&order(order_id))
        .expect("order")
        .1
        .order()
        .expect("progress")
        .remaining_qty()
        .raw()
}

// ── invariants 1, 2, 6 — the stop only rises ────────────────────────────────

/// Matrix row 1: long stop 95, requested 97 -> accepted.
#[test]
fn row01_stop_raise_to_97_is_accepted() {
    let t = step(
        &base(),
        PositionEvent::StopUpdateRequested {
            ordering: key(2),
            new_stop: price(9_700),
        },
        &ctx(),
    )
    .expect("raise accepted");

    assert_eq!(t.reason, ReasonCode::StopRaised);
    assert_eq!(t.next.stop(), Some(price(9_700)));
    assert!(matches!(
        t.intents.as_slice(),
        [PositionIntent::StopMoved {
            from: Some(_),
            to: _
        }]
    ));
}

/// Matrix row 2: long stop 95, requested 94 -> rejected, stop unchanged.
#[test]
fn row02_stop_widen_to_94_is_rejected() {
    let state = base();
    let err = step(
        &state,
        PositionEvent::StopUpdateRequested {
            ordering: key(2),
            new_stop: price(9_400),
        },
        &ctx(),
    )
    .expect_err("widening must be refused");

    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::StopRaiseOnly)
    );
    assert_eq!(state.stop(), Some(price(9_500)));
}

/// Matrix row 3: requesting the stop it already has is an idempotent hold.
#[test]
fn row03_stop_unchanged_is_idempotent_hold() {
    let t = step(
        &base(),
        PositionEvent::StopUpdateRequested {
            ordering: key(2),
            new_stop: price(9_500),
        },
        &ctx(),
    )
    .expect("no-op accepted");

    assert_eq!(t.reason, ReasonCode::NoChange);
    assert!(t.intents.is_empty());
    assert_eq!(t.next.stop(), Some(price(9_500)));
}

/// Matrix row 4: a state whose current stop sits below its initial stop is
/// corrupt and is refused, not repaired.
#[test]
fn row04_corrupt_state_current_stop_below_initial_is_refused() {
    let corrupt = base().with_stop(price(9_000));
    let err = step(
        &corrupt,
        PositionEvent::Clock {
            ordering: key(2),
            now_ns: 2_000,
        },
        &ctx(),
    )
    .expect_err("corrupt state must be refused");

    assert_eq!(
        err,
        PositionError::CorruptState("current stop is below the initial stop")
    );
}

/// A policy that proposes a lower stop is an invariant violation, not a
/// preference the reducer honours.
#[test]
fn policy_that_lowers_the_stop_is_refused_as_invariant_violation() {
    struct LoweringPolicy;
    impl PositionPolicy for LoweringPolicy {
        fn reduce(
            &self,
            state: &PositionState,
            _event: &PositionEvent,
            _ctx: &PolicyContext,
        ) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
            Ok(Transition::quiet(
                state.with_stop(price(9_000)),
                ReasonCode::NoChange,
            ))
        }
    }

    let err = reduce_position(
        &base(),
        &PositionEvent::Clock {
            ordering: key(2),
            now_ns: 2_000,
        },
        &ctx(),
        &LoweringPolicy,
    )
    .expect_err("policy stop widening must be refused");

    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::StopRaiseOnly)
    );
}

// ── invariant 3 — the 1R budget is frozen, so a wider stop buys fewer shares ─

/// Matrix row 13: a planned leg that would push total planned loss past the
/// fixed 1R is shrunk, never allowed to widen the stop instead.
#[test]
fn row13_planned_leg_shrinks_when_it_would_exceed_fixed_1r() {
    let t = step(&base(), add_event(2, 0, "o-L1"), &ctx()).expect("ladder add accepted");

    // headroom 100.00 / (98.00 - 95.00) = 33 shares, against a planned 50.
    assert_eq!(add_qty(&t), 33);
    assert_eq!(t.reason, ReasonCode::TrancheAdded);
    assert_eq!(t.next.stop(), Some(price(9_500)));
    assert!(t.next.total_committed_risk().expect("risk").raw() <= 60_000);
}

/// Matrix row 14: the same plan under a wider stop buys strictly fewer shares.
#[test]
fn row14_wider_stop_yields_smaller_allowed_add_qty() {
    let wide = base(); // stop 95.00
    let tight = apply(
        &base(),
        PositionEvent::StopUpdateRequested {
            ordering: key(2),
            new_stop: price(9_700),
        },
        &ctx(),
    );

    let wide_add = add_qty(&step(&wide, add_event(3, 0, "o-L1"), &ctx()).expect("wide add"));
    let tight_add = add_qty(&step(&tight, add_event(3, 0, "o-L1"), &ctx()).expect("tight add"));

    assert_eq!(wide_add, 33);
    assert_eq!(tight_add, 50);
    assert!(wide_add < tight_add);
}

/// Matrix row 15: a narrower stop does not inflate the size beyond the frozen
/// plan. The budget would allow 300 shares; the plan declared 50.
#[test]
fn row15_narrower_stop_does_not_inflate_qty_beyond_frozen_plan() {
    let tight = apply(
        &base(),
        PositionEvent::StopUpdateRequested {
            ordering: key(2),
            new_stop: price(9_700),
        },
        &ctx(),
    );
    let t = step(&tight, add_event(3, 0, "o-L1"), &ctx()).expect("tight add");

    assert_eq!(add_qty(&t), 50);
}

/// The budget can be exhausted outright: then there is no add at all, and the
/// refusal carries the shared `risk_sizer` reason code.
#[test]
fn ladder_add_with_no_headroom_is_refused_with_risk_budget_reason() {
    // Budget exactly equals the committed risk: zero headroom.
    let exhausted = lot(
        50_000,
        PlannedLadder::new(vec![rung("L1", RungKind::Ladder, 9_800, 50)]).expect("plan"),
        50,
        Sleeve::Swing,
    );

    let err = step(&exhausted, add_event(2, 0, "o-L1"), &ctx()).expect_err("no headroom");

    assert_eq!(
        err,
        PositionError::NoAddQuantity(NoEntryReason::RiskBudgetBelowOneShare)
    );
}

// ── GPT-AUTO-CHECK-8c-0002 P1 — concurrent resting rungs share one budget ────

/// A resting ladder leg is committed risk from the moment it is submitted, so
/// the next leg is sized against it. Freeing the first leg gives the headroom
/// back.
#[test]
fn p1_second_resting_ladder_rung_is_sized_against_the_first() {
    let ctx = ctx();
    let first = step(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx).expect("first leg");
    assert_eq!(add_qty(&first), 50);
    let resting = first.next;
    assert_eq!(
        resting.pending_ladder_risk().expect("pending").raw(),
        15_000
    );

    // Headroom is now 660.00 − 500.00 − 150.00 = 10.00, and 10.00 / 1.00 = 10
    // shares — a third of the thirty the plan declared.
    let second = step(&resting, add_event(3, 1, "o-L2"), &ctx).expect("second leg");
    assert_eq!(add_qty(&second), 10);
    assert!(second.next.total_committed_risk().expect("risk").raw() <= 66_000);

    // Cancel the first leg — request first, acknowledgement second — and the
    // whole planned thirty fits again.
    let requested = apply(
        &resting,
        PositionEvent::CancelRequested {
            ordering: key(3),
            order_id: order("o-L1"),
        },
        &ctx,
    );
    assert_eq!(status_of(&requested, "L1"), RungStatus::CancelPending);
    assert_eq!(
        requested.pending_ladder_risk().expect("pending").raw(),
        15_000,
        "a cancel in flight is still resting risk"
    );

    let freed = apply(
        &requested,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-L1"),
            released_qty: shares(50),
        },
        &ctx,
    );
    assert_eq!(freed.pending_ladder_risk().expect("pending").raw(), 0);
    let reopened = step(&freed, add_event(5, 1, "o-L2"), &ctx).expect("second leg after cancel");
    assert_eq!(add_qty(&reopened), 30);
}

// ── invariant 4 — planned ladder only ───────────────────────────────────────

/// Matrix row 11: a pre-declared leg is allowed.
#[test]
fn row11_planned_ladder_leg_is_allowed_within_plan() {
    let t = step(&base(), add_event(2, 0, "o-L1"), &ctx()).expect("planned leg accepted");

    assert!(matches!(
        t.intents.as_slice(),
        [PositionIntent::OrderIntent {
            side: Side::Buy,
            purpose: Purpose::Add,
            rung: Some(_),
            ..
        }]
    ));
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Working);
    assert_eq!(remaining_of(&t.next, "o-L1"), 33);
}

/// Matrix row 12: an add that names no pre-declared leg is rejected.
#[test]
fn row12_add_without_predeclared_leg_is_rejected() {
    let err = step(&base(), add_event(2, 9, "o-x"), &ctx()).expect_err("unplanned add");
    assert!(matches!(err, PositionError::UnplannedAdd(_)));
}

/// Matrix row 30: "the price is lower" is not a plan. A leg that has already
/// been written off cannot be taken again just because it looks cheap.
#[test]
fn row30_add_justified_only_by_lower_price_is_rejected() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(
        &state,
        PositionEvent::Kill {
            ordering: key(3),
            engaged: true,
        },
        &ctx,
    );
    state = apply(
        &state,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-L1"),
            released_qty: shares(33),
        },
        &ctx,
    );
    state = apply(
        &state,
        PositionEvent::Kill {
            ordering: key(5),
            engaged: false,
        },
        &ctx,
    );
    assert_eq!(status_of(&state, "L1"), RungStatus::Reaped);

    let err = step(&state, add_event(6, 0, "o-L1b"), &ctx).expect_err("a reaped leg is not a plan");
    assert!(matches!(err, PositionError::UnplannedAdd(_)));
}

// ── invariant 5 — pyramiding in profit, inside the same budget ──────────────

/// Adding into a loss on the pyramid leg is refused: pyramiding is an
/// add-into-strength rule, not an averaging-down one.
#[test]
fn pyramid_add_while_losing_is_rejected() {
    let ctx = ctx();
    let state = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(9_900),
            structure_low: None,
        },
        &ctx,
    );

    let err = step(&state, add_event(3, 1, "o-P1"), &ctx).expect_err("pyramid while losing");
    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::PyramidWhileLosing)
    );
}

/// In profit the pyramid leg is allowed, and the fill drags the stop up to
/// `new_avg − 1R/new_qty` so the frozen budget still holds afterwards.
#[test]
fn pyramid_add_in_profit_is_allowed_and_its_fill_raises_the_stop() {
    let ctx = ctx();
    let mut state = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(10_600),
            structure_low: None,
        },
        &ctx,
    );
    let armed = step(&state, add_event(3, 1, "o-P1"), &ctx).expect("pyramid add");
    assert_eq!(add_qty(&armed), 40);
    state = armed.next;

    let filled = step(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-P1"),
            order_id: order("o-P1"),
            side: Side::Buy,
            qty: shares(40),
            price: price(10_500),
        },
        &ctx,
    )
    .expect("pyramid fill");

    // Exact cost 14,200.00 over 140 shares; the displayed average rounds up.
    assert_eq!(filled.next.qty(), shares(140));
    assert_eq!(filled.next.cost_basis(), money(1_420_000));
    assert_eq!(filled.next.avg_price(), price(10_143));
    // ceil((14,200.00 − 600.00) / 140) = 97.15
    assert_eq!(filled.next.stop(), Some(price(9_715)));
    assert!(
        filled
            .intents
            .iter()
            .any(|i| matches!(i, PositionIntent::StopMoved { .. }))
    );
    assert!(filled.next.planned_risk().expect("risk").raw() <= 60_000);
}

// ── GPT-AUTO-CHECK-8c-0002 P0-1 — a cancel request is never a cancellation ──

/// The required sequence: `Working -> kill -> cancel request emitted, still
/// nonterminal -> additional partial fill accepted -> CancelAck -> only the
/// remaining quantity released -> Reaped`.
#[test]
fn p0_1_kill_requests_cancel_without_terminalizing_the_rung() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    assert_eq!(status_of(&state, "L1"), RungStatus::Working);

    let killed = step(
        &state,
        PositionEvent::Kill {
            ordering: key(3),
            engaged: true,
        },
        &ctx,
    )
    .expect("kill engaged");
    assert_eq!(killed.reason, ReasonCode::KillRequested);
    assert!(matches!(
        killed.intents.as_slice(),
        [PositionIntent::ReapRung {
            trigger: ReapTrigger::PlanInvalidated,
            ..
        }]
    ));
    state = killed.next;

    // Non-terminal: the rung is cancel-pending, not reaped, and nothing has
    // been released.
    assert_eq!(status_of(&state, "L1"), RungStatus::CancelPending);
    assert!(!status_of(&state, "L1").is_terminal());
    assert_eq!(state.reservation().reserved_qty(), shares(90));
    assert_eq!(remaining_of(&state, "o-L1"), 33);

    // A fill that arrives while the cancel is in flight is accepted, and the
    // cancel intent does not disappear.
    let filled = step(
        &state,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-L1"),
            side: Side::Buy,
            filled_qty: shares(20),
            remaining_qty: shares(13),
            price: price(9_800),
        },
        &ctx,
    )
    .expect("cancel-flight fill accepted");
    state = filled.next;
    assert_eq!(status_of(&state, "L1"), RungStatus::CancelPending);
    assert_eq!(state.qty(), shares(120));
    assert_eq!(remaining_of(&state, "o-L1"), 13);
    assert_eq!(state.reservation().reserved_qty(), shares(70));

    // Only the acknowledgement releases, and only the remainder.
    let acked = step(
        &state,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("o-L1"),
            released_qty: shares(13),
        },
        &ctx,
    )
    .expect("cancel acknowledged");

    assert_eq!(acked.reason, ReasonCode::CancelReleased);
    assert_eq!(status_of(&acked.next, "L1"), RungStatus::Reaped);
    assert_eq!(acked.next.reservation().reserved_qty(), shares(57));
    assert_eq!(acked.next.reservation().committed_qty(), shares(20));
    assert_eq!(remaining_of(&acked.next, "o-L1"), 0);
}

/// A refused cancel puts the rung back to `Working`; the order never stopped
/// being live.
#[test]
fn p0_1_cancel_rejected_returns_the_rung_to_working() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(
        &state,
        PositionEvent::CancelRequested {
            ordering: key(3),
            order_id: order("o-L1"),
        },
        &ctx,
    );
    assert_eq!(status_of(&state, "L1"), RungStatus::CancelPending);

    let t = step(
        &state,
        PositionEvent::CancelRejected {
            ordering: key(4),
            order_id: order("o-L1"),
        },
        &ctx,
    )
    .expect("cancel refused");

    assert_eq!(t.reason, ReasonCode::CancelRefused);
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Working);
    assert_eq!(t.next.reservation().reserved_qty(), shares(90));
}

// ── GPT-AUTO-CHECK-8c-0002 P0-2 — per-order quantity conservation ───────────

/// A ten-share order takes 8 + 2 and no more.
#[test]
fn p0_2_rung_of_ten_accepts_partial_eight_then_fill_two() {
    let ctx = ctx();
    let mut state = apply(&ten_share_lot(), add_event(2, 0, "o-C1"), &ctx);
    assert_eq!(remaining_of(&state, "o-C1"), 10);

    state = apply(
        &state,
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    );
    assert_eq!(remaining_of(&state, "o-C1"), 2);

    state = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-2"),
            order_id: order("o-C1"),
            side: Side::Buy,
            qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    );
    assert_eq!(state.qty(), shares(110));
    assert_eq!(status_of(&state, "C1"), RungStatus::Filled);
    assert_eq!(remaining_of(&state, "o-C1"), 0);
}

/// The same order refuses a second eight-share fill, whatever the shared
/// reservation still has room for.
#[test]
fn p0_2_rung_of_ten_refuses_a_second_eight_share_fill() {
    let ctx = ctx();
    let mut state = apply(&ten_share_lot(), add_event(2, 0, "o-C1"), &ctx);
    state = apply(
        &state,
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    );

    let err = step(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-2"),
            order_id: order("o-C1"),
            side: Side::Buy,
            qty: shares(8),
            price: price(9_800),
        },
        &ctx,
    )
    .expect_err("over-fill must be refused");

    assert!(matches!(err, PositionError::ConservationViolated { .. }));
    assert_eq!(state.qty(), shares(108));
}

/// An acknowledgement for one order cannot release capital attributable to
/// another rung.
///
/// `o-L1` has 50 outstanding and `o-L2` has 10. 60 is the whole position's
/// reserved quantity, not `o-L1`'s remainder, so it is refused; 50 — which is
/// exactly `o-L1`'s remainder, the only figure a `CancelAck` may carry
/// (GPT-AUTO-CHECK-8c-0006 P1-6) — releases `o-L1`'s share and leaves `o-L2`'s
/// alone.
#[test]
fn p0_2_cancel_ack_for_one_order_cannot_release_another_rungs_reservation() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(&state, add_event(3, 1, "o-L2"), &ctx);
    assert_eq!(remaining_of(&state, "o-L1"), 50);
    assert_eq!(remaining_of(&state, "o-L2"), 10);
    assert_eq!(state.reservation().reserved_qty(), shares(80));

    state = apply(
        &state,
        PositionEvent::CancelRequested {
            ordering: key(4),
            order_id: order("o-L1"),
        },
        &ctx,
    );
    assert_eq!(state.reservation().reserved_qty(), shares(80));

    // L1 has 50 outstanding; claiming 60 would eat into L2's share.
    let err = step(
        &state,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("o-L1"),
            released_qty: shares(60),
        },
        &ctx,
    )
    .expect_err("cross-rung release must be refused");
    assert!(matches!(err, PositionError::ConservationViolated { .. }));

    // The honest release leaves L2's reservation alone.
    let ok = apply(
        &state,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("o-L1"),
            released_qty: shares(50),
        },
        &ctx,
    );
    assert_eq!(ok.reservation().reserved_qty(), shares(30));
    assert_eq!(remaining_of(&ok, "o-L2"), 10);
    assert_eq!(status_of(&ok, "L2"), RungStatus::Working);
    assert_eq!(status_of(&ok, "L1"), RungStatus::Reaped);
}

/// `CancelAck` means the broker cancelled the **whole** remainder of that
/// order. An acknowledgement one share short of it is broker divergence, not a
/// partial cancellation, and the lot does not move
/// (GPT-AUTO-CHECK-8c-0006 P1-6).
///
/// This is the same reading `stock-execution`'s order FSM already holds
/// (`apply_cancel_ack`: "an acknowledged cancel must cover exactly the order's
/// remainder"), so one broker message no longer means two different things in
/// the two books.
#[test]
fn p1_8c0006_a_cancel_ack_short_of_the_remainder_is_refused() {
    let ctx = ctx();
    let mut state = apply(&ten_share_lot(), add_event(2, 0, "o-C1"), &ctx);
    state = apply(
        &state,
        PositionEvent::CancelRequested {
            ordering: key(3),
            order_id: order("o-C1"),
        },
        &ctx,
    );
    assert_eq!(remaining_of(&state, "o-C1"), 10);
    let before = state.clone();

    let err = step(
        &state,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-C1"),
            released_qty: shares(9),
        },
        &ctx,
    )
    .expect_err("9 of 10 is not the remainder");
    assert!(
        matches!(
            &err,
            PositionError::ConservationViolated { detail, .. }
                if detail == "an acknowledged cancel must cover exactly the order's remainder"
        ),
        "expected an exact-remainder refusal, got {err}"
    );

    // Refused means unchanged: the rung is still waiting on the broker and not
    // one share of capital moved.
    assert_eq!(state, before);
    assert_eq!(status_of(&state, "C1"), RungStatus::CancelPending);
    assert_eq!(remaining_of(&state, "o-C1"), 10);
    assert_eq!(state.reservation().reserved_qty(), shares(10));
    assert_eq!(state.reservation().saga(), SagaState::Submitting);
}

/// The acknowledgement that *does* cover the remainder retires the rung and
/// releases exactly that order's reservation.
#[test]
fn p1_8c0006_a_cancel_ack_equal_to_the_remainder_releases_it() {
    let ctx = ctx();
    let mut state = apply(&ten_share_lot(), add_event(2, 0, "o-C1"), &ctx);
    state = apply(
        &state,
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(4),
            remaining_qty: shares(6),
            price: price(9_800),
        },
        &ctx,
    );
    state = apply(
        &state,
        PositionEvent::CancelRequested {
            ordering: key(4),
            order_id: order("o-C1"),
        },
        &ctx,
    );

    let reaped = apply(
        &state,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("o-C1"),
            released_qty: shares(6),
        },
        &ctx,
    );
    let progress = reaped
        .ladder()
        .by_order(&order("o-C1"))
        .expect("order")
        .1
        .order()
        .expect("progress")
        .clone();
    assert_eq!(progress.cumulative_filled(), shares(4));
    assert_eq!(progress.remaining_qty(), shares(0));
    assert_eq!(progress.cancelled_qty(), shares(6));
    assert_eq!(status_of(&reaped, "C1"), RungStatus::Reaped);
    assert_eq!(reaped.reservation().reserved_qty(), shares(0));
    assert_eq!(reaped.reservation().committed_qty(), shares(4));
    assert_eq!(reaped.reservation().saga(), SagaState::Committed);
}

/// A replayed fill id changes quantity and capital by exactly zero.
#[test]
fn p0_2_duplicate_fill_id_changes_quantity_and_capital_by_zero() {
    let ctx = ctx();
    let mut state = apply(&ten_share_lot(), add_event(2, 0, "o-C1"), &ctx);
    state = apply(
        &state,
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    );
    let before = state.clone();

    // Same fill id under a new ordering key: a restart replay.
    let err = step(
        &state,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    )
    .expect_err("replayed fill must be refused");

    assert!(matches!(err, PositionError::DuplicateFill(_)));
    assert_eq!(before.qty(), state.qty());
    assert_eq!(before.cost_basis(), state.cost_basis());
    assert_eq!(before.reservation(), state.reservation());
}

// ── sell attribution by broker order (GPT-AUTO-CHECK-0010 P0, IN-0024) ─────
//
// A sell used to reach the book carrying `order_id: None`, and the reducer
// read that absence as "this is a sell". Two things followed: a fill naming no
// order at all reduced the position, and two sells of the same `fill_id` under
// different broker orders compared as the same statement. Both are closed by
// stating the order and the side, and by attributing a sell only to an order
// this position registered with `ExitOrderSubmitted`.

/// A 100-share lot leaving the position, with its exit order registered under
/// `o-exit` for `qty` shares.
fn exiting_with_registered_order(qty: i64) -> (PositionState, PolicyContext) {
    let ctx = ctx();
    let exiting = apply(
        &base(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::TakeProfit,
        },
        &ctx,
    );
    let registered = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("o-exit"),
            qty: shares(qty),
            purpose: Purpose::Exit,
        },
        &ctx,
    );
    (registered, ctx)
}

/// The audit's counterexample: an open position and a well-formed sell naming
/// a broker order nobody registered. It may not shrink the book — an
/// unattributable sell means broker truth is no longer established, so it
/// takes the same path a lost acknowledgement takes.
#[test]
fn p0_0010_a_sell_naming_an_unregistered_order_does_not_reduce() {
    let ctx = ctx();
    let before = base();

    let transition = step(
        &before,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: fill("f-ghost"),
            order_id: order("o-nobody-sent-this"),
            side: Side::Sell,
            qty: shares(40),
            price: price(10_400),
        },
        &ctx,
    )
    .expect("an unattributable sell enters recovery");

    assert_eq!(transition.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(transition.next.phase(), PositionPhase::UnknownRecovery);
    assert!(transition.intents.is_empty());
    assert_eq!(transition.next.qty(), before.qty(), "nothing was sold");
    assert_eq!(transition.next.cost_basis(), before.cost_basis());
    assert_eq!(
        transition.next.reservation().reserved_qty(),
        before.reservation().reserved_qty()
    );
    // The fill is not recorded either: it was never applied to anything.
    assert_eq!(transition.next.fills(), before.fills());
}

/// The registered order's own fill still reduces the position, exactly once,
/// and the registry counts it.
#[test]
fn p0_0010_a_sell_on_a_registered_exit_order_reduces_once() {
    let (state, ctx) = exiting_with_registered_order(40);
    assert_eq!(state.exit_orders().len(), 1);
    assert_eq!(state.exit_outstanding_raw(), 40);

    let sold = step(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-tp"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(40),
            price: price(10_400),
        },
        &ctx,
    )
    .expect("the registered order's fill");

    assert_eq!(sold.next.qty(), shares(60));
    // A sell keeps the per-share basis: 10,000.00 − 40 × 100.00 = 6,000.00.
    assert_eq!(sold.next.cost_basis(), money(600_000));
    assert_eq!(sold.next.avg_price(), price(10_000));
    let registered = sold
        .next
        .exit_orders()
        .get(&order("o-exit"))
        .expect("order");
    assert_eq!(registered.filled(), shares(40));
    assert_eq!(registered.outstanding_raw(), 0);
    assert!(registered.is_done());

    // The exact replay is the quiet duplicate it is for a buy.
    let err = step(
        &sold.next,
        PositionEvent::Fill {
            ordering: key(5),
            fill_id: fill("f-tp"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(40),
            price: price(10_400),
        },
        &ctx,
    )
    .expect_err("a replayed sell is refused");
    assert_eq!(err.to_string(), "duplicate fill id: f-tp");
}

/// The case the old shape could not see at all: the same SELL `fill_id`, the
/// same quantity and price, restated under a **different** broker order. With
/// `order_id: None` on both statements the two compared equal and the second
/// was answered "duplicate"; now it is the contradiction it is.
#[test]
fn p0_0010_the_same_sell_fill_id_under_another_order_is_a_conflict() {
    let (state, ctx) = exiting_with_registered_order(40);
    let state = apply(
        &state,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(4),
            order_id: order("o-exit-2"),
            qty: shares(30),
            purpose: Purpose::Reduce,
        },
        &ctx,
    );
    let before = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(5),
            fill_id: fill("f-tp"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(40),
            price: price(10_400),
        },
        &ctx,
    );
    assert_eq!(before.qty(), shares(60));

    let restated = step(
        &before,
        PositionEvent::Fill {
            ordering: key(6),
            fill_id: fill("f-tp"),
            order_id: order("o-exit-2"),
            side: Side::Sell,
            qty: shares(40),
            price: price(10_400),
        },
        &ctx,
    )
    .expect("a conflict enters recovery");

    assert_eq!(restated.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(restated.next.phase(), PositionPhase::UnknownRecovery);
    assert!(restated.intents.is_empty());
    assert_eq!(restated.next.qty(), before.qty(), "nothing sold twice");
    assert_eq!(restated.next.cost_basis(), before.cost_basis());
    assert_eq!(restated.next.exit_orders(), before.exit_orders());
    assert_eq!(restated.next.fills(), before.fills());
}

/// A registered order is a ceiling as well as a name: the broker may not sell
/// more under it than it was sent for.
#[test]
fn p0_0010_a_sell_beyond_the_registered_order_is_refused() {
    let (state, ctx) = exiting_with_registered_order(40);

    let err = step(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-too-big"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(41),
            price: price(10_400),
        },
        &ctx,
    )
    .expect_err("41 sold on a 40-share order");

    match err {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(detail.contains("41"), "{detail}");
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
}

/// The registry may not promise more shares than the position holds: reduce
/// orders that add up past the book would be a short.
#[test]
fn p0_0010_reduce_orders_may_not_promise_more_than_is_held() {
    let (state, ctx) = exiting_with_registered_order(100);

    let err = step(
        &state,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(4),
            order_id: order("o-exit-2"),
            qty: shares(1),
            purpose: Purpose::Reduce,
        },
        &ctx,
    )
    .expect_err("101 promised of 100 held");

    assert!(
        matches!(err, PositionError::ConservationViolated { .. }),
        "got {err}"
    );
}

/// Restart changes nothing: the registry and the fill facts both survive the
/// wire, so the restored lot answers an unregistered sell exactly as the lot
/// that never left memory.
#[test]
fn p0_0010_the_exit_registry_survives_the_wire() {
    let (state, ctx) = exiting_with_registered_order(40);
    let sold = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-tp"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(40),
            price: price(10_400),
        },
        &ctx,
    );

    let json = serde_json::to_string(&sold).expect("serialize");
    let restored = serde_json::from_str::<PositionState>(&json).expect("restore");
    assert_eq!(restored, sold);
    assert_eq!(
        restored
            .exit_orders()
            .get(&order("o-exit"))
            .expect("order")
            .filled(),
        shares(40)
    );

    let ghost = PositionEvent::Fill {
        ordering: key(5),
        fill_id: fill("f-ghost"),
        order_id: order("o-nobody-sent-this"),
        side: Side::Sell,
        qty: shares(10),
        price: price(10_400),
    };
    assert_eq!(
        step(&restored, ghost.clone(), &ctx).expect("recovery"),
        step(&sold, ghost, &ctx).expect("recovery")
    );
}

// ── same fill id, different facts (GPT-AUTO-CHECK-0008 P1-2, IN-0053) ───────

/// The lot after `f-1` was applied as `8 @ 98.00` against `o-C1`, leaving 2
/// working. Every conflict golden below restates exactly one axis of it.
fn lot_with_f1_applied() -> (PositionState, PolicyContext) {
    let ctx = ctx();
    let opened = apply(&ten_share_lot(), add_event(2, 0, "o-C1"), &ctx);
    let filled = apply(
        &opened,
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    );
    (filled, ctx)
}

/// A restated fill is a contradiction, not a replay: the book freezes and
/// nothing moves. Shared by the four axis goldens so each of them states only
/// what it changed.
fn assert_conflict_freezes(before: &PositionState, restated: PositionEvent, ctx: &PolicyContext) {
    let transition = step(before, restated, ctx).expect("a conflict enters recovery");

    assert_eq!(transition.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(transition.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(transition.next.reservation().saga(), SagaState::Unknown);
    assert!(
        transition.intents.is_empty(),
        "a frozen book emits no intent"
    );
    // Quantity, cost, the reservation's quantities and the ledger itself are
    // exactly what they were: neither statement was adopted.
    assert_eq!(transition.next.qty(), before.qty());
    assert_eq!(transition.next.cost_basis(), before.cost_basis());
    assert_eq!(transition.next.avg_price(), before.avg_price());
    assert_eq!(
        transition.next.reservation().reserved_qty(),
        before.reservation().reserved_qty()
    );
    assert_eq!(
        transition.next.reservation().committed_qty(),
        before.reservation().committed_qty()
    );
    assert_eq!(transition.next.fills(), before.fills());
    assert_eq!(remaining_of(&transition.next, "o-C1"), 2);
}

/// Same id, different quantity — the `40 -> 60` restatement IN-0053 calls a
/// late revision rather than a duplicate.
#[test]
fn p1_0008_same_fill_id_with_a_changed_quantity_is_a_conflict() {
    let (before, ctx) = lot_with_f1_applied();
    assert_conflict_freezes(
        &before,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(5),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    );
}

/// Same id, different price. The shares would cost different money, so the two
/// statements cannot both be true.
#[test]
fn p1_0008_same_fill_id_with_a_changed_price_is_a_conflict() {
    let (before, ctx) = lot_with_f1_applied();
    assert_conflict_freezes(
        &before,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_900),
        },
        &ctx,
    );
}

/// Same id, re-attributed to another broker order. Side, quantity and price
/// all still fit, which is exactly the case a bare id list cannot see: without
/// the stored `order_id` this lands on the quiet duplicate path and the
/// cross-order restatement is never reported (`STRATEGY.md` §14).
#[test]
fn p1_0008_same_fill_id_re_attributed_to_another_order_is_a_conflict() {
    let ctx = ctx();
    let two = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    let two = apply(&two, add_event(3, 1, "o-L2"), &ctx);
    let before = apply(
        &two,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-L1"),
            side: Side::Buy,
            filled_qty: shares(10),
            remaining_qty: shares(40),
            price: price(9_800),
        },
        &ctx,
    );

    let transition = step(
        &before,
        PositionEvent::PartialFill {
            ordering: key(5),
            fill_id: fill("f-1"),
            order_id: order("o-L2"),
            side: Side::Buy,
            filled_qty: shares(10),
            remaining_qty: shares(40),
            price: price(9_800),
        },
        &ctx,
    )
    .expect("a conflict enters recovery");

    assert_eq!(transition.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(transition.next.phase(), PositionPhase::UnknownRecovery);
    assert!(transition.intents.is_empty());
    assert_eq!(transition.next.qty(), before.qty());
    assert_eq!(transition.next.cost_basis(), before.cost_basis());
    assert_eq!(transition.next.fills(), before.fills());
    // Neither order moved: the second rung is untouched and the first keeps
    // the remainder the applied fill left it.
    assert_eq!(
        remaining_of(&transition.next, "o-L1"),
        remaining_of(&before, "o-L1")
    );
    assert_eq!(
        remaining_of(&transition.next, "o-L2"),
        remaining_of(&before, "o-L2")
    );
}

/// Same id, same quantity and price, different stated remainder. The broker is
/// contradicting itself about what is still working, which decides reserved
/// capital — so it is a conflict, not a replay.
#[test]
fn p1_0008_same_partial_fill_with_a_changed_remainder_is_a_conflict() {
    let (before, ctx) = lot_with_f1_applied();
    assert_conflict_freezes(
        &before,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(0),
            price: price(9_800),
        },
        &ctx,
    );
}

/// `Fill` and `PartialFill` are two statements about the remainder, so the
/// same id arriving as the other kind is a conflict even when every number
/// matches.
#[test]
fn p1_0008_the_same_fill_id_as_a_full_fill_is_a_conflict() {
    let (before, ctx) = lot_with_f1_applied();
    assert_conflict_freezes(
        &before,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            qty: shares(8),
            price: price(9_800),
        },
        &ctx,
    );
}

/// The other half of the rule: every axis equal is still the quiet duplicate
/// it always was — `DuplicateFill`, quantity and capital unchanged. Without
/// this, "distinguish a revision" could be satisfied by calling everything a
/// conflict.
#[test]
fn p1_0008_the_identical_restatement_is_still_an_ordinary_duplicate() {
    let (before, ctx) = lot_with_f1_applied();
    let err = step(
        &before,
        PositionEvent::PartialFill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            filled_qty: shares(8),
            remaining_qty: shares(2),
            price: price(9_800),
        },
        &ctx,
    )
    .expect_err("an exact replay is refused");

    assert_eq!(err.to_string(), "duplicate fill id: f-1");
    assert_eq!(before.phase(), PositionPhase::Open);
    assert_ne!(before.reservation().saga(), SagaState::Unknown);
}

/// A cancel request keeps the exact remainder until the acknowledgement.
#[test]
fn p0_2_partial_then_cancel_request_retains_exact_remainder_until_ack() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(
        &state,
        PositionEvent::PartialFill {
            ordering: key(3),
            fill_id: fill("f-1"),
            order_id: order("o-L1"),
            side: Side::Buy,
            filled_qty: shares(20),
            remaining_qty: shares(13),
            price: price(9_800),
        },
        &ctx,
    );

    let requested = step(
        &state,
        PositionEvent::CancelRequested {
            ordering: key(4),
            order_id: order("o-L1"),
        },
        &ctx,
    )
    .expect("cancel requested");
    assert_eq!(requested.reason, ReasonCode::CancelRequested);
    assert_eq!(remaining_of(&requested.next, "o-L1"), 13);
    assert_eq!(requested.next.reservation().reserved_qty(), shares(70));
    assert_eq!(status_of(&requested.next, "L1"), RungStatus::CancelPending);

    let acked = apply(
        &requested.next,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("o-L1"),
            released_qty: shares(13),
        },
        &ctx,
    );
    assert_eq!(acked.reservation().reserved_qty(), shares(57));
    assert_eq!(acked.reservation().committed_qty(), shares(20));
}

/// A fill for an order nobody submitted is refused, never attributed by
/// balance difference.
#[test]
fn p0_2_fill_for_an_unknown_order_id_is_unattributed() {
    let err = step(
        &base(),
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: fill("f-x"),
            order_id: order("o-ghost"),
            side: Side::Buy,
            qty: shares(5),
            price: price(9_800),
        },
        &ctx(),
    )
    .expect_err("unattributed fill");

    assert!(matches!(err, PositionError::UnattributedFill(_)));
}

// ── kill (STRATEGY §8) ──────────────────────────────────────────────────────

/// Matrix rows 22/23: no new risk of any kind while the kill is engaged.
#[test]
fn row22_kill_active_new_add_is_denied() {
    let ctx = ctx();
    let state = apply(
        &base(),
        PositionEvent::Kill {
            ordering: key(2),
            engaged: true,
        },
        &ctx,
    );
    assert_eq!(state.kill(), KillState::Engaged);

    let err = step(&state, add_event(3, 0, "o-L1"), &ctx).expect_err("kill blocks new risk");
    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::KillNewRiskBlocked)
    );
}

/// Matrix rows 24/25: a protective exit is outside the kill gate.
#[test]
fn row24_kill_active_protective_sell_is_allowed() {
    let ctx = ctx();
    let state = apply(
        &base(),
        PositionEvent::Kill {
            ordering: key(2),
            engaged: true,
        },
        &ctx,
    );

    let t = step(
        &state,
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::Protective,
        },
        &ctx,
    )
    .expect("protective exit survives the kill");

    assert_eq!(t.reason, ReasonCode::ProtectiveExit);
    assert!(matches!(
        t.intents.as_slice(),
        [PositionIntent::OrderIntent {
            side: Side::Sell,
            purpose: Purpose::ProtectiveExit,
            ..
        }]
    ));
    assert_eq!(t.next.phase(), PositionPhase::Exiting);
}

// ── unknown broker truth (IMP-40 §11, matrix rows 20/21) ────────────────────

/// A lost acknowledgement freezes the book; an exit request under it produces
/// no intent at all and locks the reservation for recovery instead.
#[test]
fn row20_lost_ack_freezes_book_and_exit_request_locks_recovery_without_intent() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    assert_eq!(state.reservation().saga(), SagaState::Submitting);

    // Unattributable: since SB-50 a lost ack naming a held lot's open buy
    // freezes nothing (`sb50_*`), so the freeze is driven by the generic one.
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: None,
        },
        &ctx,
    );
    assert_eq!(state.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(state.reservation().saga(), SagaState::Unknown);
    assert_eq!(state.qty(), shares(100));

    let t = step(
        &state,
        PositionEvent::ExitRequested {
            ordering: key(4),
            reason: ExitReason::Protective,
        },
        &ctx,
    )
    .expect("exit under unknown");

    assert_eq!(t.reason, ReasonCode::AwaitingReconcile);
    assert!(t.intents.is_empty());
    assert_eq!(t.next.reservation().saga(), SagaState::RecoveryLock);
    assert_eq!(t.next.qty(), shares(100));
}

/// No fill may touch the book while broker truth is unknown.
#[test]
fn unknown_recovery_freezes_the_book() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: None,
        },
        &ctx,
    );

    let err = step(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-1"),
            order_id: order("o-L1"),
            side: Side::Buy,
            qty: shares(10),
            price: price(9_800),
        },
        &ctx,
    )
    .expect_err("no book change under unknown truth");

    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::UnknownRecoveryFrozen)
    );
}

// ── GPT-AUTO-CHECK-8c-0002 P0-3 — net truth cannot allocate ─────────────────

/// Two in-flight orders can produce the same net quantity, so a net-only
/// snapshot may not pick one. The capital stays recovery-locked.
#[test]
fn p0_3_net_only_reconcile_does_not_settle_an_ambiguous_reservation() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(&state, add_event(3, 1, "o-L2"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: None,
        },
        &ctx,
    );
    let before = state.clone();

    // Net 150 shares is reachable as "L1 filled 50" or as several other
    // splits across the two live orders.
    let t = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth::net_only(shares(150), price(9_934)),
        },
        &ctx,
    )
    .expect("net-only reconcile recorded");

    assert_eq!(t.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(t.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(t.next.reservation().saga(), SagaState::RecoveryLock);
    assert_eq!(t.next.qty(), before.qty());
    assert_eq!(t.next.cost_basis(), before.cost_basis());
    assert_eq!(
        t.next.reservation().reserved_qty(),
        before.reservation().reserved_qty()
    );
    assert_eq!(remaining_of(&t.next, "o-L1"), 50);
    assert_eq!(remaining_of(&t.next, "o-L2"), 10);
}

/// With a per-order allocation the same net quantity settles exactly.
#[test]
fn p0_3_attributed_reconcile_settles_each_order_exactly() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(&state, add_event(3, 1, "o-L2"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: None,
        },
        &ctx,
    );

    let t = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(150),
                avg_price: price(9_934),
                orders: vec![
                    ReconciledOrder {
                        order_id: order("o-L1"),
                        cumulative_filled: shares(50),
                        remaining: shares(0),
                        cancelled: shares(0),
                        counted_fill_ids: None,
                        restated: false,
                    },
                    ReconciledOrder {
                        order_id: order("o-L2"),
                        cumulative_filled: shares(0),
                        remaining: shares(0),
                        cancelled: shares(10),
                        counted_fill_ids: None,
                        restated: false,
                    },
                ],
            },
        },
        &ctx,
    )
    .expect("attributed reconcile");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_eq!(t.next.phase(), PositionPhase::Open);
    assert_eq!(t.next.qty(), shares(150));
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Filled);
    assert_eq!(status_of(&t.next, "L2"), RungStatus::Reaped);
    assert_eq!(t.next.reservation().saga(), SagaState::Committed);
    assert_eq!(t.next.reservation().reserved_qty(), shares(0));
    assert_eq!(t.next.reservation().committed_qty(), shares(50));
    assert!(t.next.total_committed_risk().expect("risk").raw() <= 66_000);
}

/// LIVE-3b (safety audit H1 on the recovery path): the broker's net in an unknown-order
/// recovery is the lot's book only up to the lot's own shares. The owner also holds 1,000
/// shares of the pair, bought cheaper: the lot keeps its 100 plus the 50 its rung bought (at
/// the rung's limit, 98.00 — never the broker's mixed average), and the 1,000 stay the
/// owner's (`MANUAL_EXTERNAL`), never the lot's to sell.
#[test]
fn live3b_unknown_recovery_keeps_the_lots_own_shares_and_not_the_owners() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: None,
        },
        &ctx,
    );

    let t = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth {
                qty: shares(1_150),
                avg_price: price(9_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-L1"),
                    cumulative_filled: shares(50),
                    remaining: shares(0),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("attributed reconcile");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_eq!(
        t.next.qty(),
        shares(150),
        "the owner's 1,000 are not the lot's"
    );
    assert_eq!(t.next.own_qty(), shares(150));
    assert_eq!(
        t.next.cost_basis(),
        money(1_490_000),
        "100 x 100.00 + 50 x 98.00"
    );
    assert_eq!(t.next.avg_price(), price(9_934));
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Filled);
    assert_eq!(t.next.phase(), PositionPhase::Open);
}

/// An allocation that does not balance is refused, not absorbed.
#[test]
fn p0_3_unbalanced_allocation_is_refused() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: None,
        },
        &ctx,
    );

    let err = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth {
                qty: shares(150),
                avg_price: price(9_934),
                orders: vec![ReconciledOrder {
                    order_id: order("o-L1"),
                    cumulative_filled: shares(40),
                    remaining: shares(0),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect_err("40 + 0 + 0 != 50 submitted");

    assert!(matches!(err, PositionError::ConservationViolated { .. }));
}

// ── GPT-AUTO-CHECK-8c-0003 P0-1 — a partial allocation settles nothing ──────

/// Two live rungs, an allocation that names only the first. Totalling just what
/// the allocation names and settling the whole reservation from it would return
/// the second rung's capital to free cash while the broker can still fill it.
/// The reservation therefore keeps the omitted rung's exact remainder locked
/// and the phase stays `UNKNOWN_RECOVERY`.
#[test]
fn p0_1_partial_allocation_cannot_release_the_omitted_rung() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(&state, add_event(3, 1, "o-L2"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: None,
        },
        &ctx,
    );
    assert_eq!(state.reservation().reserved_qty(), shares(80));
    assert_eq!(remaining_of(&state, "o-L1"), 50);
    assert_eq!(remaining_of(&state, "o-L2"), 10);
    let before = state.clone();

    // Execution accounted for L1 only; L2 is still live at the broker.
    let t = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(100),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-L1"),
                    cumulative_filled: shares(0),
                    remaining: shares(0),
                    cancelled: shares(50),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("partial allocation recorded");

    assert_eq!(t.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(t.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(t.next.reservation().saga(), SagaState::RecoveryLock);

    // Exactly L2's remainder is still reserved, and it is still locked cash.
    assert_eq!(t.next.reservation().reserved_qty(), shares(10));
    assert_eq!(t.next.reservation().committed_qty(), shares(0));
    assert_eq!(
        t.next
            .reservation()
            .hard_reserved_notional()
            .expect("locked"),
        money(100_000)
    );

    // L1's attributed outcome is applied; L2 is untouched and still live.
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Reaped);
    assert_eq!(status_of(&t.next, "L2"), RungStatus::Working);
    assert_eq!(remaining_of(&t.next, "o-L2"), 10);

    // The book stays frozen while attribution is incomplete.
    assert_eq!(t.next.qty(), before.qty());
    assert_eq!(t.next.cost_basis(), before.cost_basis());
    assert!(t.intents.is_empty());
}

/// The same order counted twice is a corrupt allocation, not a bigger one. It
/// is refused before a single share is accumulated, so the state is untouched.
#[test]
fn p0_1_duplicate_order_allocation_is_refused() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(&state, add_event(3, 1, "o-L2"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: None,
        },
        &ctx,
    );
    let before = state.clone();

    let duplicated = ReconciledOrder {
        order_id: order("o-L1"),
        cumulative_filled: shares(0),
        remaining: shares(25),
        cancelled: shares(25),
        counted_fill_ids: None,
        restated: false,
    };
    let err = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(100),
                avg_price: price(10_000),
                orders: vec![duplicated.clone(), duplicated],
            },
        },
        &ctx,
    )
    .expect_err("a duplicate order id must be refused");

    assert!(matches!(err, PositionError::InvalidField { .. }), "{err}");
    assert_eq!(before, state);
}

/// With every live order accounted for, the same machinery settles exactly and
/// the recovery lock is released.
#[test]
fn p0_1_full_allocation_of_every_open_order_settles() {
    let ctx = ctx();
    let mut state = apply(&two_ladder_lot(), add_event(2, 0, "o-L1"), &ctx);
    state = apply(&state, add_event(3, 1, "o-L2"), &ctx);
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: None,
        },
        &ctx,
    );

    let t = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(100),
                avg_price: price(10_000),
                orders: vec![
                    ReconciledOrder {
                        order_id: order("o-L1"),
                        cumulative_filled: shares(0),
                        remaining: shares(0),
                        cancelled: shares(50),
                        counted_fill_ids: None,
                        restated: false,
                    },
                    ReconciledOrder {
                        order_id: order("o-L2"),
                        cumulative_filled: shares(0),
                        remaining: shares(0),
                        cancelled: shares(10),
                        counted_fill_ids: None,
                        restated: false,
                    },
                ],
            },
        },
        &ctx,
    )
    .expect("complete allocation settles");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_eq!(t.next.phase(), PositionPhase::Open);
    assert_eq!(t.next.reservation().saga(), SagaState::Released);
    assert_eq!(t.next.reservation().reserved_qty(), shares(0));
    assert_eq!(
        t.next
            .reservation()
            .hard_reserved_notional()
            .expect("released"),
        money(0)
    );
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Reaped);
    assert_eq!(status_of(&t.next, "L2"), RungStatus::Reaped);
}

// ── GPT-AUTO-CHECK-8c-0003 P1 — CancelAck resolves CancelPending only ───────

/// `CancelAck` is the answer to a cancel *request*. A `Working` rung has no
/// request in flight, so the acknowledgement is a contradiction: refusing it is
/// what keeps the reducer's cancel flight from being weaker than the order FSM.
#[test]
fn p1_cancel_ack_without_request_is_refused() {
    let ctx = ctx();
    let state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    assert_eq!(status_of(&state, "L1"), RungStatus::Working);

    let err = step(
        &state,
        PositionEvent::CancelAck {
            ordering: key(3),
            order_id: order("o-L1"),
            released_qty: shares(33),
        },
        &ctx,
    )
    .expect_err("no cancel was ever requested");

    match &err {
        PositionError::InvalidField { field, reason } => {
            assert_eq!(field, "cancel_ack.order_id");
            assert!(reason.contains("cancel not requested"), "{reason}");
        }
        other => panic!("expected an invalid-field refusal, got {other}"),
    }
    assert_eq!(status_of(&state, "L1"), RungStatus::Working);
    assert_eq!(state.reservation().reserved_qty(), shares(90));
    assert_eq!(remaining_of(&state, "o-L1"), 33);
}

/// A cancellation the broker originated on its own has no local request behind
/// it, so it does not arrive as `CancelAck`. It arrives as broker truth:
/// `LostAck` freezes the book and an attributed `Reconciled` reaps the rung and
/// settles the capital — the already-defined recovery path, with no new event
/// variant and no shortcut past `CancelPending`.
#[test]
fn p1_broker_originated_cancel_arrives_through_reconcile() {
    let ctx = ctx();
    let mut state = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    assert_eq!(status_of(&state, "L1"), RungStatus::Working);

    // The shortcut is closed.
    assert!(
        step(
            &state,
            PositionEvent::CancelAck {
                ordering: key(3),
                order_id: order("o-L1"),
                released_qty: shares(33),
            },
            &ctx,
        )
        .is_err()
    );

    let claimed = state.reservation().clone();
    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-L1")),
        },
        &ctx,
    );
    // SB-50: the held lot stays open with the buy unknown and its claim kept;
    // the reconciliation below is what settles that claim.
    assert_eq!(state.phase(), PositionPhase::Open);
    assert!(state.has_unknown_buy());
    assert_eq!(state.reservation(), &claimed);

    let t = step(
        &state,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth {
                qty: shares(100),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-L1"),
                    cumulative_filled: shares(0),
                    remaining: shares(0),
                    cancelled: shares(33),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("broker-originated cancel reconciled");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Reaped);
    assert_eq!(remaining_of(&t.next, "o-L1"), 0);
    assert_eq!(t.next.phase(), PositionPhase::Open);
    assert_eq!(t.next.reservation().saga(), SagaState::Released);
    assert_eq!(t.next.reservation().reserved_qty(), shares(0));
    assert_eq!(t.next.qty(), shares(100));
}

// ── invariant 7 — promotion is one-way and never while losing ───────────────

/// Matrix row 26: a losing SWING lot is not promoted.
#[test]
fn row26_swing_losing_position_promotion_is_rejected() {
    let ctx = context(gate(3, Some(true), true));
    let state = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(9_900),
            structure_low: None,
        },
        &ctx,
    );

    let err = step(
        &state,
        PositionEvent::SleeveChangeRequested {
            ordering: key(3),
            to: Sleeve::Accumulate,
        },
        &ctx,
    )
    .expect_err("loss promotion");

    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::PromotionWhileLosing)
    );
}

/// Matrix row 27: TP1 realised, three HIDDEN_GEM conditions and a passing
/// market gate promote the remaining lot — with the pin untouched.
#[test]
fn row27_swing_tp1_realised_with_all_gates_allows_promotion() {
    let ctx = context(gate(3, Some(true), true));
    let state = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(10_500),
            structure_low: None,
        },
        &ctx,
    );

    let t = step(
        &state,
        PositionEvent::SleeveChangeRequested {
            ordering: key(3),
            to: Sleeve::Accumulate,
        },
        &ctx,
    )
    .expect("promotion accepted");

    assert_eq!(t.reason, ReasonCode::SleevePromoted);
    assert_eq!(t.next.sleeve(), Sleeve::Accumulate);
    assert_eq!(t.next.pin(), state.pin());
    assert!(matches!(
        t.intents.as_slice(),
        [PositionIntent::SleevePromoted {
            from: Sleeve::Swing,
            to: Sleeve::Accumulate
        }]
    ));
}

/// Matrix row 28: an unknown market gate blocks promotion exactly as a failing
/// one does.
#[test]
fn row28_swing_tp1_realised_but_market_gate_unknown_blocks_promotion() {
    let ctx = context(gate(3, None, true));
    let state = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(10_500),
            structure_low: None,
        },
        &ctx,
    );

    let err = step(
        &state,
        PositionEvent::SleeveChangeRequested {
            ordering: key(3),
            to: Sleeve::Accumulate,
        },
        &ctx,
    )
    .expect_err("unknown gate blocks");

    assert!(matches!(err, PositionError::PromotionGateNotMet(_)));
}

/// Matrix row 29: `ACCUMULATE -> SWING` is refused.
#[test]
fn row29_accumulate_to_swing_downgrade_is_rejected() {
    let ctx = context(gate(3, Some(true), true));
    let mut state = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(10_500),
            structure_low: None,
        },
        &ctx,
    );
    state = apply(
        &state,
        PositionEvent::SleeveChangeRequested {
            ordering: key(3),
            to: Sleeve::Accumulate,
        },
        &ctx,
    );

    let err = step(
        &state,
        PositionEvent::SleeveChangeRequested {
            ordering: key(4),
            to: Sleeve::Swing,
        },
        &ctx,
    )
    .expect_err("downgrade");

    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::SleeveDowngrade)
    );
}

// ── PM_PROTECTION deadline (matrix rows 35/36) ──────────────────────────────

/// Matrix row 36: a missed `PM_PROTECTION` deadline falls back to the
/// protective action. There is no abstain branch to reach.
#[test]
fn row36_pm_protection_deadline_miss_emits_fallback_never_abstains() {
    let ctx = ctx();
    let armed = apply(
        &base(),
        PositionEvent::MarketData {
            ordering: key(2),
            last: price(9_400),
            structure_low: None,
        },
        &ctx,
    );
    assert_eq!(armed.protection_due_ns(), Some(1_000 + 500_000_000));

    let inside = step(
        &armed,
        PositionEvent::Clock {
            ordering: key(3),
            now_ns: 1_000 + 500_000_000,
        },
        &ctx,
    )
    .expect("inside the budget");
    assert_eq!(inside.reason, ReasonCode::ClockAdvanced);
    assert!(inside.intents.is_empty());

    let missed = step(
        &armed,
        PositionEvent::Clock {
            ordering: key(3),
            now_ns: 1_000 + 500_000_001,
        },
        &ctx,
    )
    .expect("past the budget");

    assert_eq!(missed.reason, ReasonCode::ProtectionDeadlineMissed);
    assert!(matches!(
        missed.intents.as_slice(),
        [PositionIntent::OrderIntent {
            side: Side::Sell,
            purpose: Purpose::ProtectiveExit,
            ..
        }]
    ));
    assert!(
        !missed
            .intents
            .iter()
            .any(|i| matches!(i, PositionIntent::NoOp { .. }))
    );
}

/// A clock that moves backwards is a clock-health incident, never an expiry.
#[test]
fn clock_regression_is_refused_and_expires_nothing() {
    let err = step(
        &base(),
        PositionEvent::Clock {
            ordering: key(2),
            now_ns: 999,
        },
        &ctx(),
    )
    .expect_err("clock regression");

    assert_eq!(
        err,
        PositionError::ClockWentBackward {
            from: 1_000,
            to: 999
        }
    );
}

// ── ordering and determinism ────────────────────────────────────────────────

/// Matrix rows 9/37: a duplicate or out-of-order delivery is refused and the
/// state is untouched.
#[test]
fn row37_duplicate_or_out_of_order_ordering_key_is_refused() {
    let ctx = ctx();
    let advanced = apply(
        &base(),
        PositionEvent::Clock {
            ordering: key(5),
            now_ns: 2_000,
        },
        &ctx,
    );

    for seq in [3_u64, 5] {
        let err = step(
            &advanced,
            PositionEvent::Clock {
                ordering: key(seq),
                now_ns: 3_000,
            },
            &ctx,
        )
        .expect_err("stale key");
        assert!(matches!(err, PositionError::NonMonotonicEvent { .. }));
    }
    assert_eq!(advanced.clock_ns(), 2_000);
}

/// Matrix row 43: the same tape from the same immutable state twice gives the
/// same state and the same intents.
#[test]
fn row43_same_event_tape_twice_is_identical() {
    let ctx = context(gate(3, Some(true), true));
    let tape = || {
        vec![
            PositionEvent::MarketData {
                ordering: key(2),
                last: price(10_600),
                structure_low: Some(price(10_200)),
            },
            PositionEvent::StopUpdateRequested {
                ordering: key(3),
                new_stop: price(9_700),
            },
            add_event(4, 1, "o-P1"),
            PositionEvent::Fill {
                ordering: key(5),
                fill_id: fill("f-P1"),
                order_id: order("o-P1"),
                side: Side::Buy,
                qty: shares(40),
                price: price(10_500),
            },
            PositionEvent::Clock {
                ordering: key(6),
                now_ns: 9_000,
            },
        ]
    };

    let run = || {
        let mut state = base();
        let mut intents = Vec::new();
        for event in tape() {
            let t = step(&state, event, &ctx).expect("tape step");
            intents.extend(t.intents);
            state = t.next;
        }
        (state, intents)
    };

    let (first_state, first_intents) = run();
    let (second_state, second_intents) = run();
    assert_eq!(first_state, second_state);
    assert_eq!(first_intents, second_intents);
}

/// A full sell fill closes the position and clears the armed protection.
#[test]
fn full_exit_fill_closes_the_position() {
    let ctx = ctx();
    let state = apply(
        &base(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::TakeProfit,
        },
        &ctx,
    );
    assert_eq!(state.phase(), PositionPhase::Exiting);

    // The runtime submits the exit intent and tells the book which broker
    // order it became; only then can that order's fill reduce the position.
    let state = apply(
        &state,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("o-exit"),
            qty: shares(100),
            purpose: Purpose::Exit,
        },
        &ctx,
    );

    let t = step(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-exit"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(100),
            price: price(10_400),
        },
        &ctx,
    )
    .expect("exit fill");

    assert_eq!(t.next.qty(), shares(0));
    assert_eq!(t.next.cost_basis(), money(0));
    assert_eq!(t.next.phase(), PositionPhase::Closed);
    assert_eq!(t.next.avg_price(), price(10_000));
}

// ── P1 (GPT-AUTO-CHECK-0010 잔여): a cancelled exit order stops promising ────
//
// Registering a reduce order is a promise against the position:
// `Σ outstanding ≤ position qty`. With no way to record a cancellation that
// promise never expired — a 100-share exit the broker killed went on counting
// against the ceiling, and every later exit was refused for the rest of the
// lot's life. `ExitOrderCancelled` is the broker's cumulative confirmed
// cancellation, and `outstanding` subtracts it.

/// The broker cancels 30 of a 100-share exit order: the position gets those 30
/// shares of exit capacity back, and the order goes on owning the 70 it is
/// still working.
#[test]
fn p1_0010_a_partly_cancelled_exit_order_frees_what_it_no_longer_promises() {
    let (state, ctx) = exiting_with_registered_order(100);
    assert_eq!(state.exit_outstanding_raw(), 100);

    let cancelled = step(
        &state,
        PositionEvent::ExitOrderCancelled {
            ordering: key(4),
            order_id: order("o-exit"),
            cancelled_qty: shares(30),
        },
        &ctx,
    )
    .expect("a confirmed cancellation");

    assert_eq!(cancelled.reason, ReasonCode::ExitOrderCancelled);
    assert!(cancelled.intents.is_empty(), "a cancel sells nothing");
    let next = cancelled.next;
    assert_eq!(next.qty(), state.qty(), "the book did not move");
    assert_eq!(next.cost_basis(), state.cost_basis());
    let registered = next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(registered.qty(), shares(100));
    assert_eq!(registered.filled(), shares(0));
    assert_eq!(registered.cancelled(), shares(30));
    assert_eq!(registered.outstanding_raw(), 70);
    assert_eq!(next.exit_outstanding_raw(), 70);

    // The freed capacity is real: before the cancellation this registration
    // was refused as a short.
    let refused = step(
        &state,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(4),
            order_id: order("o-exit-2"),
            qty: shares(30),
            purpose: Purpose::Reduce,
        },
        &ctx,
    )
    .expect_err("130 promised of 100 held");
    assert!(
        matches!(refused, PositionError::ConservationViolated { .. }),
        "got {refused}"
    );

    let second = step(
        &next,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(5),
            order_id: order("o-exit-2"),
            qty: shares(30),
            purpose: Purpose::Reduce,
        },
        &ctx,
    )
    .expect("70 working + 30 new = the 100 held");
    assert_eq!(second.reason, ReasonCode::ExitOrderRegistered);
    assert_eq!(second.next.exit_outstanding_raw(), 100);
}

/// The whole order cancelled: it promises nothing, so the position's exit
/// capacity is whole again — and the row stays in the registry, so the order
/// id keeps its identity and a fill arriving after it is refused rather than
/// unattributable.
#[test]
fn p1_0010_a_fully_cancelled_exit_order_promises_nothing() {
    let (state, ctx) = exiting_with_registered_order(100);

    let cancelled = apply(
        &state,
        PositionEvent::ExitOrderCancelled {
            ordering: key(4),
            order_id: order("o-exit"),
            cancelled_qty: shares(100),
        },
        &ctx,
    );
    assert_eq!(cancelled.exit_outstanding_raw(), 0);
    let registered = cancelled
        .exit_orders()
        .get(&order("o-exit"))
        .expect("the row is kept, not dropped");
    assert_eq!(registered.cancelled(), shares(100));
    assert!(registered.is_done(), "nothing is working on it");

    // A fresh exit for the whole position registers again.
    let replaced = apply(
        &cancelled,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(5),
            order_id: order("o-exit-2"),
            qty: shares(100),
            purpose: Purpose::Exit,
        },
        &ctx,
    );
    assert_eq!(replaced.exit_outstanding_raw(), 100);

    // And a late fill on the dead order is refused by the order's own
    // conservation equation: 100 cancelled leaves no share for it to sell.
    let err = step(
        &replaced,
        PositionEvent::Fill {
            ordering: key(6),
            fill_id: fill("f-late"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(10),
            price: price(10_400),
        },
        &ctx,
    )
    .expect_err("a cancelled order sells nothing");
    match err {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(detail.contains("cancelled 100"), "{detail}");
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
}

/// The quantity is the broker's cumulative confirmation, which is what makes a
/// redelivered answer resolve the same shares rather than twice as many — so
/// it is monotone, and a restatement is a no-op.
#[test]
fn p1_0010_a_shrinking_cancellation_is_refused() {
    let (state, ctx) = exiting_with_registered_order(100);
    let cancelled = apply(
        &state,
        PositionEvent::ExitOrderCancelled {
            ordering: key(4),
            order_id: order("o-exit"),
            cancelled_qty: shares(30),
        },
        &ctx,
    );

    let err = step(
        &cancelled,
        PositionEvent::ExitOrderCancelled {
            ordering: key(5),
            order_id: order("o-exit"),
            cancelled_qty: shares(10),
        },
        &ctx,
    )
    .expect_err("30 cancelled shares cannot become 10");
    assert!(err.to_string().contains("may not decrease"), "got {err}");

    let restated = step(
        &cancelled,
        PositionEvent::ExitOrderCancelled {
            ordering: key(5),
            order_id: order("o-exit"),
            cancelled_qty: shares(30),
        },
        &ctx,
    )
    .expect("the broker repeating itself");
    assert_eq!(restated.reason, ReasonCode::NoChange);
    assert_eq!(restated.next.exit_orders(), cancelled.exit_orders());
    assert_eq!(restated.next.exit_outstanding_raw(), 70);
}

/// One equation covers fills and cancellations together: an order may not sell
/// and kill more shares than it was sent for.
#[test]
fn p1_0010_a_cancellation_beyond_the_order_is_refused() {
    let (state, ctx) = exiting_with_registered_order(40);
    let sold = apply(
        &state,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-tp"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(20),
            price: price(10_400),
        },
        &ctx,
    );
    assert_eq!(sold.exit_outstanding_raw(), 20);

    let err = step(
        &sold,
        PositionEvent::ExitOrderCancelled {
            ordering: key(5),
            order_id: order("o-exit"),
            cancelled_qty: shares(30),
        },
        &ctx,
    )
    .expect_err("20 sold + 30 cancelled on a 40-share order");

    match err {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(
                detail.contains("40 shares the order was sent for"),
                "{detail}"
            );
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
    assert_eq!(sold.exit_outstanding_raw(), 20, "and nothing moved");
}

/// The inverse of the hole `ExitOrderSubmitted` closed: an id the position
/// never registered cannot raise its exit ceiling by claiming to have been
/// cancelled.
#[test]
fn p1_0010_an_unregistered_order_cannot_be_cancelled() {
    let (state, ctx) = exiting_with_registered_order(100);

    let err = step(
        &state,
        PositionEvent::ExitOrderCancelled {
            ordering: key(4),
            order_id: order("o-nobody-sent-this"),
            cancelled_qty: shares(30),
        },
        &ctx,
    )
    .expect_err("an unregistered order is not cancellable");

    assert!(
        err.to_string().contains("not a registered reduce order"),
        "got {err}"
    );
    assert_eq!(state.exit_outstanding_raw(), 100, "and nothing moved");
}

// ── P0 (GPT-AUTO-CHECK-0012 · plan/S8.md D ④-c): a reduce order's way out of
//    UNKNOWN_RECOVERY ──────────────────────────────────────────────────────
//
// `on_lost_ack` freezes the whole lot and its contract says only an attributed
// `Reconciled` leaves it. Attribution, though, looked in one book: the ladder.
// A registered reduce order named in broker truth was therefore an
// `UnattributedFill`, `live_order_ids` could not see it, and
// `ExitOrderCancelled` is refused while recovery is open — so a lost
// acknowledgement on an exit order had no legal exit at all. Reconciliation
// now resolves both books, rung first and exit registry second.

/// Lost acknowledgement on a 100-share reduce order, answered by broker truth
/// that splits it 40 sold / 30 cancelled / 30 still working.
///
/// The 40 sold reach the book as the broker's own net — 100 held − 40 sold =
/// 60 — rather than as a subtraction this reducer performs, which is the same
/// rule the buy side has always followed: broker truth *is* the book, and the
/// allocation says who owns what.
#[test]
fn p2_0410_reconcile_attributes_a_registered_exit_order() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );
    assert_eq!(lost.phase(), PositionPhase::UnknownRecovery);

    let t = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(60),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(40),
                    remaining: shares(30),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("an attributed truth naming the reduce order");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_ne!(t.next.phase(), PositionPhase::UnknownRecovery);
    // 30 shares of the full `EXIT` order are still working, so the lot is
    // still exiting. The phase is derived from the registry rather than reset
    // to `Open` (`GPT-AUTO-CHECK-8c-0009` P1-6).
    assert_eq!(t.next.phase(), PositionPhase::Exiting);
    assert_eq!(t.next.qty(), shares(60), "100 held − 40 sold");
    assert_eq!(t.next.cost_basis(), money(600_000));
    assert!(t.intents.is_empty(), "a reconciliation sends nothing");

    let resolved = t.next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.qty(), shares(100));
    assert_eq!(resolved.filled(), shares(40));
    assert_eq!(resolved.cancelled(), shares(30));
    assert_eq!(resolved.outstanding_raw(), 30);
    assert_eq!(t.next.exit_outstanding_raw(), 30);

    // No fill identity was invented for the 40: broker truth named the order,
    // not a `fill_id`, so the ledger is exactly the one the lot already had.
    assert_eq!(t.next.fills(), lost.fills());
    // A reduce order owns no capital, so resolving one settles no reservation.
    assert_eq!(t.next.reservation(), lost.reservation());
}

/// One allocation, both books: the rung that was buying and the order that was
/// selling are resolved in the same pass, and the capital the rung owned
/// settles exactly once.
#[test]
fn p2_0410_a_rung_and_an_exit_order_reconcile_in_one_allocation() {
    let ctx = ctx();
    let resting = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    assert_eq!(remaining_of(&resting, "o-L1"), 33);
    let exiting = apply(
        &resting,
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::TakeProfit,
        },
        &ctx,
    );
    let registered = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(4),
            order_id: order("o-exit"),
            qty: shares(40),
            purpose: Purpose::Reduce,
        },
        &ctx,
    );
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(5),
            order_id: None,
        },
        &ctx,
    );
    assert_eq!(lost.reservation().saga(), SagaState::Unknown);

    // 100 held + 33 bought − 40 sold = 93.
    let t = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(6),
            broker_truth: BrokerTruth {
                qty: shares(93),
                avg_price: price(10_000),
                orders: vec![
                    ReconciledOrder {
                        order_id: order("o-L1"),
                        cumulative_filled: shares(33),
                        remaining: shares(0),
                        cancelled: shares(0),
                        counted_fill_ids: None,
                        restated: false,
                    },
                    ReconciledOrder {
                        order_id: order("o-exit"),
                        cumulative_filled: shares(40),
                        remaining: shares(0),
                        cancelled: shares(0),
                        counted_fill_ids: None,
                        restated: false,
                    },
                ],
            },
        },
        &ctx,
    )
    .expect("both books are attributed");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_eq!(t.next.phase(), PositionPhase::Open);
    assert_eq!(t.next.qty(), shares(93));
    assert_eq!(status_of(&t.next, "L1"), RungStatus::Filled);
    assert_eq!(remaining_of(&t.next, "o-L1"), 0);
    assert_eq!(t.next.reservation().saga(), SagaState::Committed);
    assert_eq!(t.next.reservation().committed_qty(), shares(33));
    assert_eq!(t.next.reservation().reserved_qty(), shares(0));

    let resolved = t.next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.filled(), shares(40));
    assert!(resolved.is_done());
    assert_eq!(t.next.exit_outstanding_raw(), 0);
}

/// The reconciled figures are cumulative, so neither may fall: a truth that
/// un-sells or un-cancels shares is a contradiction, and one that does not
/// balance is not an allocation. All three leave the lot exactly as it was.
#[test]
fn p2_0410_an_exit_allocation_that_shrinks_or_unbalances_is_refused() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let sold = apply(
        &registered,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("f-tp"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(20),
            price: price(10_400),
        },
        &ctx,
    );
    let partly_cancelled = apply(
        &sold,
        PositionEvent::ExitOrderCancelled {
            ordering: key(5),
            order_id: order("o-exit"),
            cancelled_qty: shares(30),
        },
        &ctx,
    );
    let lost = apply(
        &partly_cancelled,
        PositionEvent::LostAck {
            ordering: key(6),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );
    assert_eq!(lost.exit_outstanding_raw(), 50);

    let refuse = |filled: i64, remaining: i64, cancelled: i64| -> PositionError {
        step(
            &lost,
            PositionEvent::Reconciled {
                ordering: key(7),
                broker_truth: BrokerTruth {
                    qty: shares(80),
                    avg_price: price(10_000),
                    orders: vec![ReconciledOrder {
                        order_id: order("o-exit"),
                        cumulative_filled: shares(filled),
                        remaining: shares(remaining),
                        cancelled: shares(cancelled),
                        counted_fill_ids: None,
                        restated: false,
                    }],
                },
            },
            &ctx,
        )
        .expect_err("a contradictory allocation must be refused")
    };

    match refuse(10, 60, 30) {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(detail.contains("filled is cumulative"), "{detail}");
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
    match refuse(20, 70, 10) {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(detail.contains("cancelled is cumulative"), "{detail}");
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
    match refuse(20, 40, 30) {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(
                detail.contains("must equal the 100 shares the order was sent for"),
                "{detail}"
            );
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }

    // Nothing was half-applied by any of the three.
    assert_eq!(lost.exit_outstanding_raw(), 50);
    assert_eq!(lost.qty(), shares(80));
}

/// More shares accounted for than the order was ever sent for is a
/// reconciliation question, not a smaller position.
#[test]
fn p2_0410_an_exit_allocation_beyond_the_order_is_refused() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );

    let err = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(20),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(80),
                    remaining: shares(0),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect_err("80 sold + 30 cancelled on a 100-share order");

    match err {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "o-exit");
            assert!(
                detail.contains("must equal the 100 shares the order was sent for"),
                "{detail}"
            );
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
    assert_eq!(lost.phase(), PositionPhase::UnknownRecovery);
}

/// Reduce orders promise shares: `Σ outstanding ≤ position qty`. This is the
/// one path that moves both sides of that inequality at once, so a truth that
/// books a position smaller than the orders still working on it is refused
/// rather than turned into a short.
#[test]
fn p2_0410_truth_smaller_than_the_orders_still_working_is_refused() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );

    let err = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                // 40 sold leaves 60 held, but the order is still working 60
                // while the broker says only 30 are left.
                qty: shares(30),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(40),
                    remaining: shares(60),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect_err("60 working against 30 held is a short");

    match err {
        PositionError::ConservationViolated { order, detail } => {
            assert_eq!(order, "reconciled.exit_orders");
            assert!(detail.contains("working 60 shares"), "{detail}");
        }
        other => panic!("expected a conservation refusal, got {other}"),
    }
    assert_eq!(lost.phase(), PositionPhase::UnknownRecovery);
}

/// An id in neither book is attributable to nothing, and reconciliation may
/// not guess. The refusal is unchanged by the exit registry being consulted.
#[test]
fn p2_0410_an_order_in_neither_book_is_still_unattributed() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: None,
        },
        &ctx,
    );

    let err = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-nobody-sent-this"),
                    cumulative_filled: shares(20),
                    remaining: shares(0),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect_err("neither a rung nor a registered reduce order");

    assert_eq!(
        err,
        PositionError::UnattributedFill("o-nobody-sent-this".to_string())
    );
    assert_eq!(lost.qty(), shares(100), "and nothing moved");
}

/// The audit's own row (`GPT-AUTO-CHECK-0012` P0): 100 submitted, 20 sold, 30
/// cancelled, 50 working. The lot leaves recovery exactly once, with the split
/// execution reconciled preserved, without an `ExitOrderCancelled` event —
/// which is the point, because that event is refused while recovery is open.
#[test]
fn p0_0012_a_lost_ack_on_a_reduce_order_reconciles_out_of_recovery_with_the_split_preserved() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );

    let truth = BrokerTruth {
        qty: shares(80),
        avg_price: price(10_000),
        orders: vec![ReconciledOrder {
            order_id: order("o-exit"),
            cumulative_filled: shares(20),
            remaining: shares(50),
            cancelled: shares(30),
            counted_fill_ids: None,
            restated: false,
        }],
    };
    let t = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: truth.clone(),
        },
        &ctx,
    )
    .expect("the frozen acceptance row: lost ack -> UNKNOWN_RECOVERY -> reconcile");

    let settled = t.next;
    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_ne!(settled.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(settled.qty(), shares(80), "100 held − 20 sold");
    let resolved = settled.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.qty(), shares(100));
    assert_eq!(resolved.filled(), shares(20));
    assert_eq!(resolved.cancelled(), shares(30));
    assert_eq!(resolved.outstanding_raw(), 50);
    assert_eq!(
        resolved.filled().raw() + resolved.cancelled().raw() + resolved.outstanding_raw(),
        100,
        "20 sold + 30 cancelled + 50 working = the 100 the order was sent for"
    );

    // The same truth restated is the broker repeating itself: cumulative
    // figures make it a no-op rather than a second cancellation.
    let again = step(
        &settled,
        PositionEvent::Reconciled {
            ordering: key(6),
            broker_truth: truth,
        },
        &ctx,
    )
    .expect("a redelivered reconciliation");
    assert_eq!(
        again.next.exit_orders(),
        settled.exit_orders(),
        "the split did not move"
    );
    assert_eq!(again.next.qty(), settled.qty());

    // And the restart answers identically.
    let json = serde_json::to_string(&settled).expect("serialize");
    let restored = serde_json::from_str::<PositionState>(&json).expect("restore");
    assert_eq!(restored, settled);
    assert_eq!(restored.exit_outstanding_raw(), 50);

    // The 30 the broker released are exit capacity again: 50 working + 30 new
    // ≤ the 80 now held.
    let replaced = step(
        &settled,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(6),
            order_id: order("o-exit-2"),
            qty: shares(30),
            purpose: Purpose::Reduce,
        },
        &ctx,
    )
    .expect("the cancelled shares can be sold again");
    assert_eq!(replaced.next.exit_outstanding_raw(), 80);
}

/// Completeness covers the exit registry too: an allocation that accounts for
/// the rung and stays silent about a reduce order the broker is still working
/// keeps the recovery lock and the frozen book. The omission is not a zero.
#[test]
fn p0_0012_an_omitted_exit_order_keeps_the_recovery_lock() {
    let ctx = ctx();
    let resting = apply(&base(), add_event(2, 0, "o-L1"), &ctx);
    let exiting = apply(
        &resting,
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::TakeProfit,
        },
        &ctx,
    );
    let registered = apply(
        &exiting,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(4),
            order_id: order("o-exit"),
            qty: shares(40),
            purpose: Purpose::Reduce,
        },
        &ctx,
    );
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(5),
            order_id: None,
        },
        &ctx,
    );

    let rung_only = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(6),
            broker_truth: BrokerTruth {
                qty: shares(100),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-L1"),
                    cumulative_filled: shares(0),
                    remaining: shares(0),
                    cancelled: shares(33),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("a partial allocation is recorded, not settled");

    assert_eq!(rung_only.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(rung_only.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(rung_only.next.reservation().saga(), SagaState::RecoveryLock);
    assert!(rung_only.intents.is_empty());
    assert_eq!(rung_only.next.qty(), lost.qty(), "the book stays frozen");
    assert_eq!(rung_only.next.cost_basis(), lost.cost_basis());
    assert_eq!(
        rung_only.next.exit_orders(),
        lost.exit_orders(),
        "the omitted order is untouched, not zeroed"
    );
    assert_eq!(rung_only.next.exit_outstanding_raw(), 40);

    // Naming it too is what leaves recovery.
    let complete = step(
        &rung_only.next,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(20),
                    remaining: shares(0),
                    cancelled: shares(20),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("every live order is now accounted for");

    assert_eq!(complete.reason, ReasonCode::Reconciled);
    assert_eq!(complete.next.phase(), PositionPhase::Open);
    assert_eq!(complete.next.qty(), shares(80));
    assert_eq!(complete.next.exit_outstanding_raw(), 0);
    assert_eq!(complete.next.reservation().saga(), SagaState::Released);
}

/// Reconciliation is the *only* exit. A broker-confirmed cancellation arriving
/// as its own event while the lot is recovering is still refused, so the two
/// ways out cannot disagree about what happened.
#[test]
fn p0_0012_exit_order_cancelled_is_still_refused_while_recovery_is_open() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );

    let err = step(
        &lost,
        PositionEvent::ExitOrderCancelled {
            ordering: key(5),
            order_id: order("o-exit"),
            cancelled_qty: shares(30),
        },
        &ctx,
    )
    .expect_err("broker truth is unknown; only reconciliation may speak");
    assert_eq!(
        err,
        PositionError::InvariantViolated(Invariant::UnknownRecoveryFrozen)
    );
    assert_eq!(lost.exit_outstanding_raw(), 100, "and nothing moved");
}

// ── P0-1 (GPT-AUTO-CHECK-8c-0008): a name is not a second sale ──────────────
//
// Reconciliation states a broker **cumulative**, so the shares it applies
// carry no `fill_id`. The audit's probe is what that costs when the fill that
// explains them arrives afterwards: `on_fill` saw a new id and sold the same
// 20 shares again (100 → 80 → 60). `ExitOrder::unnamed_filled` is the witness
// that they were already counted, `PositionState::pending_fills` is where a
// fill waits while only the broker can say which it is, and
// `ReconciledOrder::counted_fill_ids` is the broker saying so.

/// The audit's probe, run to the end: the late fill moves nothing, waits, and
/// is then recognised as the *name* of the shares reconciliation counted.
#[test]
fn p0_8c0008_a_late_named_fill_does_not_sell_the_shares_reconciliation_counted() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );
    let settled = apply(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(20),
                    remaining: shares(50),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    );
    assert_eq!(settled.qty(), shares(80));
    let resolved = settled.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.filled(), shares(20));
    assert_eq!(
        resolved.unnamed_filled(),
        shares(20),
        "20 shares counted, nothing naming them"
    );

    // The late fill for those same 20 shares. It moves nothing.
    let late = PositionEvent::Fill {
        ordering: key(6),
        fill_id: fill("F-LATE"),
        order_id: order("o-exit"),
        side: Side::Sell,
        qty: shares(20),
        price: price(10_400),
    };
    let held = step(&settled, late.clone(), &ctx).expect("the fill is held, not refused");
    assert_eq!(held.reason, ReasonCode::AwaitingReconcile);
    assert!(held.intents.is_empty());
    let frozen = held.next;
    assert_eq!(
        frozen.qty(),
        shares(80),
        "the shares were already sold once"
    );
    assert_eq!(frozen.cost_basis(), settled.cost_basis());
    assert_eq!(frozen.phase(), PositionPhase::UnknownRecovery);
    assert!(frozen.pending_fills().contains(&fill("F-LATE")));
    assert!(!frozen.fills().contains(&fill("F-LATE")));
    assert_eq!(
        frozen.exit_orders().get(&order("o-exit")).expect("order"),
        resolved,
        "and the registry did not move either"
    );

    // A restart in the middle of the question answers it the same way.
    let json = serde_json::to_string(&frozen).expect("serialize");
    let restored = serde_json::from_str::<PositionState>(&json).expect("restore");
    assert_eq!(restored, frozen);

    // Broker truth names it: the same cumulative, now with the identity behind
    // it. The fill becomes applied, the unnamed count falls to zero, and not a
    // share moves.
    let named = step(
        &restored,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(20),
                    remaining: shares(50),
                    cancelled: shares(30),
                    counted_fill_ids: Some(vec![fill("F-LATE")]),
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("the broker names the fill its cumulative counted");

    assert_eq!(named.reason, ReasonCode::Reconciled);
    let attributed = named.next;
    assert_eq!(
        attributed.qty(),
        shares(80),
        "still 80: identity, not a sale"
    );
    assert_ne!(attributed.phase(), PositionPhase::UnknownRecovery);
    let order_now = attributed
        .exit_orders()
        .get(&order("o-exit"))
        .expect("order");
    assert_eq!(order_now.filled(), shares(20));
    assert_eq!(order_now.unnamed_filled(), shares(0));
    assert_eq!(
        attributed
            .named_exit_filled_raw(&order("o-exit"))
            .expect("named"),
        20
    );
    assert!(attributed.pending_fills().is_empty());
    assert!(attributed.fills().contains(&fill("F-LATE")));

    // And now that it has a name, a further delivery of it is the ordinary
    // duplicate it always should have been.
    let err = step(
        &attributed,
        PositionEvent::Fill {
            ordering: key(8),
            fill_id: fill("F-LATE"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(20),
            price: price(10_400),
        },
        &ctx,
    )
    .expect_err("a named fill is a duplicate, not a sale");
    assert_eq!(err, PositionError::DuplicateFill("F-LATE".to_string()));
}

/// The lot after the probe's reconciliation, holding `F-LATE` unapplied.
fn holding_a_late_fill() -> (PositionState, PolicyContext) {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );
    let settled = apply(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(20),
                    remaining: shares(50),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    );
    let frozen = apply(
        &settled,
        PositionEvent::Fill {
            ordering: key(6),
            fill_id: fill("F-LATE"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(20),
            price: price(10_400),
        },
        &ctx,
    );
    (frozen, ctx)
}

/// A truth that states which fills it counted and leaves the held one out is
/// the broker saying, in as many words, that its cumulative does **not**
/// include that fill. The fill therefore stays held and the unnamed count
/// stays where it is: nothing about the order's quantity has been decided, and
/// nothing is inferred from the absence (`GPT-AUTO-CHECK-8c-0009` P0-1).
#[test]
fn p0_8c0009_a_truth_that_does_not_count_the_held_fill_leaves_it_pending() {
    let (frozen, ctx) = holding_a_late_fill();

    let t = step(
        &frozen,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(20),
                    remaining: shares(50),
                    cancelled: shares(30),
                    counted_fill_ids: Some(Vec::new()),
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("a stated cumulative resolves the order whether or not it names a held fill");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    // 50 shares of the full exit are still working, so the lot is exiting.
    assert_eq!(t.next.phase(), PositionPhase::Exiting);
    assert!(t.intents.is_empty());
    assert_eq!(t.next.qty(), shares(80), "identity is not quantity");
    let resolved = t.next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.filled(), shares(20));
    assert_eq!(
        resolved.unnamed_filled(),
        shares(20),
        "pool = 20 unnamed + 0 delta, nothing promoted"
    );
    assert!(
        t.next.pending_fills().contains(&fill("F-LATE")),
        "the fill the broker did not count is still waiting to be named"
    );
    assert!(!t.next.fills().contains(&fill("F-LATE")));
}

/// A cumulative that grew and says nothing about which fills it counted names
/// no held fill either: `None` is a broker that carried no fill identity at
/// all, so the whole increase joins the unnamed pool and the held fill stays
/// held. This is the audit's counterexample in its `None` form
/// (`GPT-AUTO-CHECK-8c-0009` P0-1).
#[test]
fn p0_8c0009_a_grown_cumulative_without_identity_names_nothing() {
    let (frozen, ctx) = holding_a_late_fill();

    let t = step(
        &frozen,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(60),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(40),
                    remaining: shares(30),
                    cancelled: shares(30),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("an unstated identity list is an answer, not a contradiction");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    assert_eq!(t.next.qty(), shares(60), "the broker's own net is the book");
    let resolved = t.next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.filled(), shares(40));
    assert_eq!(
        resolved.unnamed_filled(),
        shares(40),
        "pool = 20 unnamed + 20 delta, nothing promoted"
    );
    assert!(t.next.pending_fills().contains(&fill("F-LATE")));
    assert_eq!(
        t.next
            .named_exit_filled_raw(&order("o-exit"))
            .expect("named"),
        0
    );
}

/// The audit's counterexample, literally: previous cumulative 20 with 20
/// unnamed, `F-LATE` held for 20, and a broker now reporting 40 with an
/// explicit **empty** counted set.
///
/// `Some([])` says the current 40 includes none of the held fills. The old
/// rule read the absence the other way round — "not counted" meant "new
/// quantity" — and promoted `F-LATE` into the increase, which is the identity
/// inversion `GPT-AUTO-CHECK-8c-0009` P0-1 names. The fill stays pending and
/// all 40 filled shares are unnamed.
#[test]
fn p0_8c0009_an_empty_counted_set_on_a_grown_cumulative_promotes_nothing() {
    let (frozen, ctx) = holding_a_late_fill();

    let t = step(
        &frozen,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(60),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(40),
                    remaining: shares(30),
                    cancelled: shares(30),
                    counted_fill_ids: Some(Vec::new()),
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("an empty counted set resolves the order without naming anything");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    let next = t.next;
    assert_eq!(next.qty(), shares(60));
    let resolved = next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.filled(), shares(40));
    assert_eq!(resolved.unnamed_filled(), shares(40));
    assert_eq!(resolved.outstanding_raw(), 30);
    assert!(
        next.pending_fills().contains(&fill("F-LATE")),
        "the broker said its 40 do not include F-LATE"
    );
    assert!(!next.fills().contains(&fill("F-LATE")));
}

/// The same grown cumulative with `F-LATE` **named**: it is promoted, and only
/// it. Promotion is attribution only — the quantity is still the broker's 60 —
/// and the pool it came out of is `20 unnamed + 20 delta`, so 20 shares are
/// still unnamed afterwards.
#[test]
fn p0_8c0009_a_named_held_fill_is_promoted_out_of_the_pool() {
    let (frozen, ctx) = holding_a_late_fill();

    let t = step(
        &frozen,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(60),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(40),
                    remaining: shares(30),
                    cancelled: shares(30),
                    counted_fill_ids: Some(vec![fill("F-LATE")]),
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("the broker names the fill its cumulative counts");

    assert_eq!(t.reason, ReasonCode::Reconciled);
    let next = t.next;
    assert_eq!(next.qty(), shares(60), "attribution moved no share");
    let resolved = next.exit_orders().get(&order("o-exit")).expect("order");
    assert_eq!(resolved.filled(), shares(40));
    assert_eq!(
        resolved.unnamed_filled(),
        shares(20),
        "pool 40 minus the 20 F-LATE names"
    );
    assert_eq!(
        next.named_exit_filled_raw(&order("o-exit")).expect("named"),
        20
    );
    assert!(next.fills().contains(&fill("F-LATE")));
    assert!(next.pending_fills().is_empty());
}

/// The one refusal the single rule keeps: the fills the broker says it counted
/// name more shares than the pool it counted without a name. Promoted 20
/// against a pool of 10 unnamed plus a delta of 0, so the two statements
/// cannot both be true and neither is adopted.
#[test]
fn p0_8c0009_promoting_more_than_the_pool_is_a_conservation_refusal() {
    let (frozen, ctx) = holding_a_late_fill();

    // A stored lot whose order carries only 10 unnamed shares while a 20-share
    // fill waits to be named against it. The reducer cannot reach this shape —
    // it is the restart door, which is where a disagreement like this arrives.
    let mut doc: serde_json::Value = serde_json::to_value(&frozen).expect("serialize");
    doc["exit_orders"]["o-exit"]["filled"] = serde_json::json!({"raw": 10, "scale": 0});
    doc["exit_orders"]["o-exit"]["unnamed_filled"] = serde_json::json!({"raw": 10, "scale": 0});
    let restored: PositionState = serde_json::from_value(doc).expect("restore");

    let err = step(
        &restored,
        PositionEvent::Reconciled {
            ordering: key(7),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(10),
                    remaining: shares(60),
                    cancelled: shares(30),
                    counted_fill_ids: Some(vec![fill("F-LATE")]),
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect_err("20 named against a pool of 10");

    assert_eq!(
        err,
        PositionError::ConservationViolated {
            order: "o-exit".to_string(),
            detail: "the fills the broker counted name 20 shares of the 10 it counted without a \
                     fill id"
                .to_string(),
        }
    );
}

// ── P0-2 (GPT-AUTO-CHECK-8c-0009): the BUY side gets the same witness ───────
//
// A reconciliation that raises a rung's cumulative states a broker number, not
// a list of fills, so those shares have no identity either. The audit's probe
// is what that cost: 100 held, a 10-share rung, broker truth `filled 5 /
// remaining 5` and a net of 105 — then the late named `F-BUY-LATE` for those
// same 5 shares arrived, passed the rung's own conservation equation (the
// remainder really was 5) and bought them a second time: 105 became 110.

/// A ten-share rung whose acknowledgement was lost and whose broker truth
/// counted five shares without naming a fill.
fn rung_with_unnamed_five() -> (PositionState, PolicyContext) {
    let ctx = ctx();
    let working = apply(&ten_share_lot(), add_event(2, 0, "BUY-LATE"), &ctx);
    let unknown = apply(
        &working,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("BUY-LATE")),
        },
        &ctx,
    );
    let reconciled = apply(
        &unknown,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth {
                qty: shares(105),
                avg_price: price(9_990),
                orders: vec![ReconciledOrder {
                    order_id: order("BUY-LATE"),
                    cumulative_filled: shares(5),
                    remaining: shares(5),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    );
    assert_eq!(reconciled.qty(), shares(105));
    (reconciled, ctx)
}

/// The rung progress of one broker order.
fn progress_of(state: &PositionState, order_id: &str) -> stock_position::OrderProgress {
    state
        .ladder()
        .by_order(&order(order_id))
        .expect("rung")
        .1
        .order()
        .expect("progress")
        .clone()
}

/// The audit's probe, run to the end: the late named BUY fill moves nothing,
/// waits, and is then recognised as the name of shares already counted.
#[test]
fn p0_8c0009_a_late_named_buy_does_not_buy_the_shares_reconciliation_counted() {
    let (reconciled, ctx) = rung_with_unnamed_five();
    let progress = progress_of(&reconciled, "BUY-LATE");
    assert_eq!(progress.cumulative_filled(), shares(5));
    assert_eq!(progress.remaining_qty(), shares(5));
    assert_eq!(
        progress.unnamed_filled(),
        shares(5),
        "five shares counted, nothing naming them"
    );

    // The late fill for those same five shares. It moves nothing.
    let held = step(
        &reconciled,
        PositionEvent::Fill {
            ordering: key(5),
            fill_id: fill("F-BUY-LATE"),
            order_id: order("BUY-LATE"),
            side: Side::Buy,
            qty: shares(5),
            price: price(9_800),
        },
        &ctx,
    )
    .expect("the fill is held, not applied");

    assert_eq!(held.reason, ReasonCode::AwaitingReconcile);
    assert!(held.intents.is_empty());
    assert_eq!(
        held.next.qty(),
        shares(105),
        "the shares were already bought once"
    );
    assert_eq!(held.next.cost_basis(), reconciled.cost_basis());
    assert_eq!(held.next.phase(), PositionPhase::UnknownRecovery);
    assert!(held.next.pending_fills().contains(&fill("F-BUY-LATE")));
    assert!(!held.next.fills().contains(&fill("F-BUY-LATE")));

    // A restart in the middle of the question answers it the same way.
    let json = serde_json::to_string(&held.next).expect("serialize");
    let restored = serde_json::from_str::<PositionState>(&json).expect("restore");
    assert_eq!(restored, held.next);

    // Broker truth names it: same cumulative, now with the identity behind it.
    let named = step(
        &restored,
        PositionEvent::Reconciled {
            ordering: key(6),
            broker_truth: BrokerTruth {
                qty: shares(105),
                avg_price: price(9_990),
                orders: vec![ReconciledOrder {
                    order_id: order("BUY-LATE"),
                    cumulative_filled: shares(5),
                    remaining: shares(5),
                    cancelled: shares(0),
                    counted_fill_ids: Some(vec![fill("F-BUY-LATE")]),
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("the broker names the fill its cumulative counted");

    assert_eq!(named.reason, ReasonCode::Reconciled);
    let attributed = named.next;
    assert_eq!(
        attributed.qty(),
        shares(105),
        "still 105: identity, not a purchase"
    );
    assert_ne!(attributed.phase(), PositionPhase::UnknownRecovery);
    let progress = progress_of(&attributed, "BUY-LATE");
    assert_eq!(progress.cumulative_filled(), shares(5));
    assert_eq!(progress.unnamed_filled(), shares(0));
    assert!(attributed.fills().contains(&fill("F-BUY-LATE")));
    assert!(attributed.pending_fills().is_empty());

    // And now that it has a name, a further delivery of it is the ordinary
    // duplicate it always should have been.
    let err = step(
        &attributed,
        PositionEvent::Fill {
            ordering: key(7),
            fill_id: fill("F-BUY-LATE"),
            order_id: order("BUY-LATE"),
            side: Side::Buy,
            qty: shares(5),
            price: price(9_800),
        },
        &ctx,
    )
    .expect_err("a named fill is a duplicate, not a purchase");
    assert_eq!(err, PositionError::DuplicateFill("F-BUY-LATE".to_string()));
}

// ── P0-3 (GPT-AUTO-CHECK-8c-0009): one broker order id, one book ────────────
//
// A position sends two kinds of order and kept two books of them. Nothing
// stopped one `OrderId` being in both, and reconciliation resolved the rung
// and then moved on, so the exit row's shares stayed outstanding forever while
// the lot walked out of recovery reporting `Open`.

/// A rung already owns the id, so the reduce registry may not take it.
#[test]
fn p0_8c0009_an_exit_order_may_not_reuse_a_rungs_broker_order_id() {
    let ctx = ctx();
    let working = apply(&ten_share_lot(), add_event(2, 0, "BRK-COLLIDE"), &ctx);

    let err = step(
        &working,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("BRK-COLLIDE"),
            qty: shares(5),
            purpose: Purpose::Reduce,
        },
        &ctx,
    )
    .expect_err("one broker order id belongs to one book");
    assert_eq!(
        err,
        PositionError::invalid_field(
            "exit_order.order_id",
            "this order id is already attached to a ladder rung",
        )
    );
    assert!(working.exit_orders().is_empty(), "and nothing was written");
}

/// The same rule in the other direction.
#[test]
fn p0_8c0009_a_rung_may_not_reuse_a_registered_exit_orders_broker_order_id() {
    let ctx = ctx();
    let registered = apply(
        &ten_share_lot(),
        PositionEvent::ExitOrderSubmitted {
            ordering: key(2),
            order_id: order("BRK-COLLIDE"),
            qty: shares(5),
            purpose: Purpose::Reduce,
        },
        &ctx,
    );

    let err = step(&registered, add_event(3, 0, "BRK-COLLIDE"), &ctx)
        .expect_err("one broker order id belongs to one book");
    assert_eq!(
        err,
        PositionError::invalid_field(
            "add.order_id",
            "this order id is already registered as a reduce order",
        )
    );
    assert_eq!(status_of(&registered, "C1"), RungStatus::Planned);
}

/// The restart door: a stored lot carrying the overlap is refused on load, so
/// a document neither registration gate could produce cannot be restored into
/// one.
#[test]
fn p0_8c0009_the_wire_refuses_one_order_id_in_both_books() {
    let ctx = ctx();
    let working = apply(&ten_share_lot(), add_event(2, 0, "BRK-RUNG"), &ctx);
    let registered = apply(
        &working,
        PositionEvent::ExitOrderSubmitted {
            ordering: key(3),
            order_id: order("BRK-EXIT"),
            qty: shares(5),
            purpose: Purpose::Reduce,
        },
        &ctx,
    );

    let mut doc: serde_json::Value = serde_json::to_value(&registered).expect("serialize");
    let row = doc["exit_orders"]["BRK-EXIT"].clone();
    let orders = doc["exit_orders"].as_object_mut().expect("registry");
    orders.remove("BRK-EXIT");
    orders.insert("BRK-RUNG".to_string(), row);

    let err = serde_json::from_value::<PositionState>(doc).expect_err("the overlap is refused");
    assert!(
        err.to_string()
            .contains("registered as both a ladder rung and a reduce order"),
        "{err}"
    );
}

// ── P1-6 (GPT-AUTO-CHECK-8c-0009): the phase reconciliation leaves ──────────

/// A working `REDUCE` order leaves the lot `Reducing`, not `Open`: the phase
/// is derived from `ExitOrder::purpose` and `outstanding`, which the registry
/// already holds.
#[test]
fn p1_8c0009_reconcile_derives_reducing_from_a_working_reduce_order() {
    let ctx = ctx();
    let registered = apply(
        &base(),
        PositionEvent::ExitOrderSubmitted {
            ordering: key(2),
            order_id: order("o-trim"),
            qty: shares(40),
            purpose: Purpose::Reduce,
        },
        &ctx,
    );
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-trim")),
        },
        &ctx,
    );

    let t = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth {
                qty: shares(90),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-trim"),
                    cumulative_filled: shares(10),
                    remaining: shares(30),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("an attributed truth");

    assert_eq!(t.next.phase(), PositionPhase::Reducing);
    assert_eq!(t.next.exit_outstanding_raw(), 30);
}

/// Nothing outstanding leaves the lot `Open`, and a flat one `Closed`.
#[test]
fn p1_8c0009_reconcile_derives_open_and_closed_from_the_registry() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let lost = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );

    // The whole exit order cancelled: nothing is working, so the lot is open.
    let open = apply(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(100),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(0),
                    remaining: shares(0),
                    cancelled: shares(100),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    );
    assert_eq!(open.phase(), PositionPhase::Open);
    assert_eq!(open.exit_outstanding_raw(), 0);

    // The whole exit order filled: the lot is flat and terminal.
    let closed = apply(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(0),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(100),
                    remaining: shares(0),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    );
    assert_eq!(closed.phase(), PositionPhase::Closed);
}

// ── P1-4 (ASTRA-f82168f4): a list that omits an applied fill is a ───────────
// contradiction
//
// `counted_fill_ids` states the fills the broker's **current** cumulative is
// made of. A fill this book has already applied is part of that cumulative by
// the book's own conservation equation, so an answer that carries identity and
// does not name it says the broker's cumulative excludes a share the book has
// counted. The judgment used to look only at the held fills, so `Some([])`
// after `F-1` was applied was read as "nothing to promote" and adopted — and
// when `F-2`, the identity the broker had just given those same 20 shares,
// arrived afterwards, the unnamed pool was zero and it was booked as a further
// sale.

/// The audit's counterexample: `Some([])` against an applied fill freezes the
/// book instead of confirming it.
#[test]
fn p1_astra_a_counted_list_that_omits_an_applied_fill_freezes_the_book() {
    let (registered, ctx) = exiting_with_registered_order(100);
    let sold = apply(
        &registered,
        PositionEvent::Fill {
            ordering: key(4),
            fill_id: fill("F-1"),
            order_id: order("o-exit"),
            side: Side::Sell,
            qty: shares(20),
            price: price(10_400),
        },
        &ctx,
    );
    assert_eq!(sold.qty(), shares(80));
    assert_eq!(
        sold.named_exit_filled_raw(&order("o-exit")).expect("named"),
        20
    );

    let lost = apply(
        &sold,
        PositionEvent::LostAck {
            ordering: key(5),
            order_id: Some(order("o-exit")),
        },
        &ctx,
    );

    let contradiction = |seq: u64, counted: Vec<FillId>| PositionEvent::Reconciled {
        ordering: key(seq),
        broker_truth: BrokerTruth {
            qty: shares(80),
            avg_price: price(10_000),
            orders: vec![ReconciledOrder {
                order_id: order("o-exit"),
                cumulative_filled: shares(20),
                remaining: shares(80),
                cancelled: shares(0),
                counted_fill_ids: Some(counted),
                restated: false,
            }],
        },
    };

    // ① An empty list: the broker's 20 contains none of the fills it knows,
    //    and the book has applied one of them.
    let refused = step(&lost, contradiction(6, Vec::new()), &ctx).expect("frozen, not errored");
    assert_eq!(refused.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(refused.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(refused.next.qty(), shares(80), "nothing moved");
    assert_eq!(
        refused
            .next
            .exit_orders()
            .get(&order("o-exit"))
            .expect("order"),
        lost.exit_orders().get(&order("o-exit")).expect("order"),
        "and the registry did not move either"
    );
    assert!(refused.next.fills().contains(&fill("F-1")));
    assert!(refused.intents.is_empty());

    // ② A list naming somebody else's 20 shares says the same thing.
    let renamed = step(&lost, contradiction(7, vec![fill("F-2")]), &ctx).expect("frozen");
    assert_eq!(renamed.reason, ReasonCode::AwaitingReconcile);
    assert_eq!(renamed.next.qty(), shares(80));
    assert_eq!(
        renamed
            .next
            .exit_orders()
            .get(&order("o-exit"))
            .expect("order")
            .unnamed_filled(),
        shares(0),
        "no unnamed pool was opened for a later fill to fall into"
    );

    // ③ The honest answer names the fill the book applied, and settles.
    let named = step(&lost, contradiction(8, vec![fill("F-1")]), &ctx).expect("settled");
    assert_eq!(named.reason, ReasonCode::Reconciled);
    assert_ne!(named.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(named.next.qty(), shares(80));
    assert_eq!(
        named
            .next
            .exit_orders()
            .get(&order("o-exit"))
            .expect("order")
            .unnamed_filled(),
        shares(0)
    );

    // ④ `None` is not an empty list: a broker that carried no identity at all
    //    says nothing about the applied fills and is not a contradiction.
    let silent = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(9),
            broker_truth: BrokerTruth {
                qty: shares(80),
                avg_price: price(10_000),
                orders: vec![ReconciledOrder {
                    order_id: order("o-exit"),
                    cumulative_filled: shares(20),
                    remaining: shares(80),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
        &ctx,
    )
    .expect("settled");
    assert_eq!(silent.reason, ReasonCode::Reconciled);
    assert_ne!(silent.next.phase(), PositionPhase::UnknownRecovery);
}

/// STR-31 v1.15-b rule 3 (`PositionEvent::AddRequested::max_qty`): a ceiling
/// only lowers a planned leg — above the reducer's own size it changes
/// nothing; it must be whole positive shares (zero, or a fraction, is
/// refused, safety-auditor 2026-10-12).
#[test]
fn a_max_qty_ceiling_only_lowers_the_leg() {
    let capped = |max: i64| PositionEvent::AddRequested {
        ordering: key(2),
        tranche_idx: 0,
        order_id: order("o-C1"),
        max_qty: Some(shares(max)),
    };
    let four = step(&ten_share_lot(), capped(4), &ctx()).expect("a capped add");
    assert_eq!(add_qty(&four), 4);
    assert_eq!(status_of(&four.next, "C1"), RungStatus::Working);
    let loose = step(&ten_share_lot(), capped(25), &ctx()).expect("a loose ceiling");
    assert_eq!(add_qty(&loose), 10, "the leg's planned shares still bind");
    assert!(step(&ten_share_lot(), capped(0), &ctx()).is_err());
    let fractional = PositionEvent::AddRequested {
        ordering: key(2),
        tranche_idx: 0,
        order_id: order("o-C1"),
        max_qty: Some(Qty::new(450, 2).expect("4.50 shares")),
    };
    assert!(step(&ten_share_lot(), fractional, &ctx()).is_err());
}

/// STR-31 v1.15 rule 2 (lead 46, 2026-10-12): a ladder whose quantities rise
/// downwards is a plan only when frozen `DECLARED_RISING`; the mark keeps the
/// price order and travels with the document, and a plan without it writes
/// exactly the document it wrote before the mark existed.
#[test]
fn a_rising_ladder_needs_the_declared_mark_and_keeps_it_on_the_wire() {
    let rising = || {
        vec![
            rung("L1", RungKind::Ladder, 9_800, 10),
            rung("L2", RungKind::Ladder, 9_600, 20),
        ]
    };
    assert!(
        PlannedLadder::new(rising()).is_err(),
        "non-increasing by default"
    );
    let declared = PlannedLadder::with_quantities(rising(), LadderQuantities::DeclaredRising)
        .expect("a declared rising plan");
    assert_eq!(declared.quantities(), LadderQuantities::DeclaredRising);
    assert!(
        PlannedLadder::with_quantities(
            vec![
                rung("L1", RungKind::Ladder, 9_600, 10),
                rung("L2", RungKind::Ladder, 9_800, 20),
            ],
            LadderQuantities::DeclaredRising,
        )
        .is_err(),
        "prices still strictly descend"
    );
    let wire = serde_json::to_value(&declared).expect("the plan's document");
    assert_eq!(wire["quantities"], "DECLARED_RISING");
    let restored: PlannedLadder = serde_json::from_value(wire.clone()).expect("restored");
    assert_eq!(restored, declared);
    let mut unmarked = wire;
    unmarked
        .as_object_mut()
        .expect("an object")
        .remove("quantities");
    assert!(
        serde_json::from_value::<PlannedLadder>(unmarked).is_err(),
        "rising quantities without the mark are refused on restore"
    );
    let plain = PlannedLadder::new(vec![
        rung("L1", RungKind::Ladder, 9_800, 20),
        rung("L2", RungKind::Ladder, 9_600, 10),
    ])
    .expect("a non-increasing plan");
    let plain_wire = serde_json::to_value(&plain).expect("its document");
    let keys: Vec<&String> = plain_wire.as_object().expect("an object").keys().collect();
    assert_eq!(keys, vec!["rungs"], "no mark at the default");
    assert_eq!(
        serde_json::from_value::<PlannedLadder>(plain_wire).expect("restored"),
        plain
    );
}

/// The mark does not loosen the frozen 1R: a rising plan's legs are still
/// sized against what the budget has left.
#[test]
fn a_rising_plan_still_sizes_legs_inside_the_frozen_budget() {
    let state = lot(
        60_000,
        PlannedLadder::with_quantities(
            vec![
                rung("L1", RungKind::Ladder, 9_800, 50),
                rung("L2", RungKind::Ladder, 9_600, 80),
            ],
            LadderQuantities::DeclaredRising,
        )
        .expect("plan"),
        130,
        Sleeve::Swing,
    );
    let t = step(&state, add_event(2, 0, "o-L1"), &ctx()).expect("ladder add accepted");
    assert!(add_qty(&t) <= 50);
    assert!(t.next.total_committed_risk().expect("risk").raw() <= 60_000);
}
