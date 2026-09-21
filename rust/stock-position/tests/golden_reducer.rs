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
            order_id: Some(order("o-P1")),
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
            order_id: Some(order("o-L1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-C1")),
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
            order_id: Some(order("o-L1")),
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
            order_id: Some(order("o-ghost")),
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

    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-L1")),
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
            order_id: Some(order("o-L1")),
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
                    },
                    ReconciledOrder {
                        order_id: order("o-L2"),
                        cumulative_filled: shares(0),
                        remaining: shares(0),
                        cancelled: shares(10),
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
                    },
                    ReconciledOrder {
                        order_id: order("o-L2"),
                        cumulative_filled: shares(0),
                        remaining: shares(0),
                        cancelled: shares(10),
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

    state = apply(
        &state,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-L1")),
        },
        &ctx,
    );
    assert_eq!(state.phase(), PositionPhase::UnknownRecovery);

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
                order_id: Some(order("o-P1")),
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

    let t = step(
        &state,
        PositionEvent::Fill {
            ordering: key(3),
            fill_id: fill("f-exit"),
            order_id: None,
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
