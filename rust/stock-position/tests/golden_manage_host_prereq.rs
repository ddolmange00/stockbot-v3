//! The three reducer prerequisites the Shadow runner's manage tick (S-7) needs
//! before it hosts this reducer (`plan/S8.md` D, `IMP-40` §13·§16·§17).
//!
//! 1. **Phase recovery.** `REDUCING` and `EXITING` say an order is working
//!    (`PositionPhase`). They used to be left only by an attributed
//!    `Reconciled`, so a take-profit that filled or an exit the broker
//!    confirmed cancelled left the lot claiming a working order forever — and
//!    under `EXITING` the §7-1 lattice is closed. The phase is now settled
//!    from the reduce-order registry the moment one of its orders stops
//!    working, and held while an order only part-fills.
//! 2. **Protection deadline.** A full exit in force is the protective action,
//!    so no `PM_PROTECTION` deadline survives it. The policy's ③ exit used to
//!    leave the deadline armed, and `on_clock` then sent a second exit.
//! 3. **Entry order.** A lot opened at its first fill cannot attribute the rest
//!    of the same order; a lot has to exist from the moment its entry is
//!    sent. `PositionState::open_entry` opens it with nothing held and one
//!    `EntryOrder` working — beside the add plan, not in it, so the §5-2
//!    ladder geometry is untouched — and every fill of that order is
//!    attributed to it. An entry that ends with nothing filled closes the lot.
//!
//! The safety audit of that round (S2-1…S2-5, S3) is pinned here too: a
//! registered exit order holds the lot `EXITING`; a full exit withdraws the
//! working buys and a lot never closes over a live one; `origin` makes a
//! deleted entry unrestorable; reconciliation keeps a requested cancel; a
//! `SWING` lot carries its stop; and the three small refusals beside them.
//!
//! The fixture is the E2E grid (`stock-execution` `tests/common/lifecycle.rs`):
//! scale 2 on the KR grid, 100 shares at 100.00, stop 95.00, so `R = 5.00`,
//! TP1 at 105.00 for `floor(100 × 40%) = 40` shares, TP2 at 110.00, and a 1R
//! budget of exactly `100 × 5.00 = 500.00`. The entry fixture sends that same
//! lot as a 100-share order at a 100.00 limit, so its worst case is the whole
//! budget.

use serde_json::{Value, json};
use stock_data::quant::limit_reaper::ReapTrigger;
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::quality::Quality;
use stock_domain::time::{Deadline, DeadlineClass, MissPolicy, OrderingKey};
use stock_position::{
    BrokerTruth, EntryOpen, ExitReason, FillId, HoldPolicy, Invariant, LadderRung, LadderStage,
    LotOrigin, ManageFacts, ManageFactsInput, OrderId, PlannedLadder, PolicyContext, PositionError,
    PositionEvent, PositionIntent, PositionOpen, PositionPhase, PositionPolicy, PositionState,
    PromotionGate, Purpose, ReasonCode, ReconciledOrder, Reservation, ReservationClass, RungId,
    RungKind, RungStatus, SagaState, Side, Sleeve, StrategyParams, StrategyPolicy, Transition,
    reduce_position,
};

const SCALE: u8 = 2;
/// 100.00 — the cost basis at entry.
const ENTRY: i64 = 10_000;
/// 95.00 — the structural stop.
const STOP: i64 = 9_500;
/// 105.00 — `entry + 1.0R`.
const TP1: i64 = 10_500;
/// 110.00 — `entry + 2.0R`.
const TP2: i64 = 11_000;
/// 500.00 — exactly `100 × (100.00 − 95.00)`.
const BUDGET_1R: i64 = 50_000;
const OPEN_QTY: i64 = 100;
/// The engine clock every lot opens at.
const OPEN_NS: i64 = 1_000;
/// 500 ms of `PM_PROTECTION`, in ns.
const BUDGET_NS: i64 = 500_000_000;

// ── small constructors ───────────────────────────────────────────────────────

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

/// A package hash has the one shape `PositionPin::new` accepts.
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

fn instrument() -> InstrumentId {
    InstrumentId::new("KRX:005930").expect("instrument")
}

fn reservation(qty: i64, at: i64) -> Reservation {
    Reservation::new(ReservationClass::HardReserved, shares(qty), price(at)).expect("reservation")
}

/// 100 shares held at 100.00, stop 95.00, 1R = 500.00, no add plan.
fn lot() -> PositionState {
    PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: instrument(),
        qty: shares(OPEN_QTY),
        avg_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(BUDGET_1R),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: reservation(OPEN_QTY, ENTRY),
        opened_at_seq: key(1),
        clock_ns: OPEN_NS,
    })
    .expect("open")
}

fn ctx_with(quality: Quality) -> PolicyContext {
    PolicyContext::new(
        quality,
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

fn ctx() -> PolicyContext {
    ctx_with(Quality::Healthy)
}

/// `STRATEGY.md` §7-1 with the facts one tick knows.
fn policy(stage: LadderStage, high_water: Option<i64>) -> StrategyPolicy {
    StrategyPolicy::with_facts(
        StrategyParams::canonical().expect("params"),
        ManageFacts::new(ManageFactsInput {
            market: MarketId::Kr,
            stage,
            high_water: high_water.map(price),
            atr_at_entry: None,
            bars_held: None,
            trading_days_held: None,
            entry_structure_lo: None,
            target_at_entry: None,
            lean: None,
            forecast_axes: 0,
            risk_anchor_stop: None,
            pyramid: None,
            ladder: None,
        })
        .expect("facts"),
    )
}

fn step_with(
    state: &PositionState,
    event: PositionEvent,
    policy: &dyn PositionPolicy,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    reduce_position(state, &event, &ctx(), policy)
}

fn step(
    state: &PositionState,
    event: PositionEvent,
) -> Result<Transition<PositionState, PositionIntent>, PositionError> {
    step_with(state, event, &HoldPolicy)
}

fn apply(state: &PositionState, event: PositionEvent) -> PositionState {
    step(state, event).expect("transition").next
}

fn tick(seq: u64, last: i64) -> PositionEvent {
    PositionEvent::MarketData {
        ordering: key(seq),
        last: price(last),
        structure_low: None,
    }
}

fn clock(seq: u64, now_ns: i64) -> PositionEvent {
    PositionEvent::Clock {
        ordering: key(seq),
        now_ns,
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

fn sold(seq: u64, fill_id: &str, id: &str, qty: i64, remaining: Option<i64>) -> PositionEvent {
    match remaining {
        Some(rest) => PositionEvent::PartialFill {
            ordering: key(seq),
            fill_id: fill(fill_id),
            order_id: order(id),
            side: Side::Sell,
            filled_qty: shares(qty),
            remaining_qty: shares(rest),
            price: price(TP1),
        },
        None => PositionEvent::Fill {
            ordering: key(seq),
            fill_id: fill(fill_id),
            order_id: order(id),
            side: Side::Sell,
            qty: shares(qty),
            price: price(TP1),
        },
    }
}

fn cancelled(seq: u64, id: &str, cumulative: i64) -> PositionEvent {
    PositionEvent::ExitOrderCancelled {
        ordering: key(seq),
        order_id: order(id),
        cancelled_qty: shares(cumulative),
    }
}

/// Every sell order intent in a transition, as `(purpose, qty)`.
fn sells(intents: &[PositionIntent]) -> Vec<(Purpose, i64)> {
    intents
        .iter()
        .filter_map(|intent| match intent {
            PositionIntent::OrderIntent {
                side: Side::Sell,
                purpose,
                qty,
                ..
            } => Some((*purpose, qty.raw())),
            _ => None,
        })
        .collect()
}

// ── 1. phase recovery ────────────────────────────────────────────────────────

/// The §7-1 TP1 lot after its take-profit was emitted and registered: 40
/// shares of `REDUCE` working at 105.00, stop at break-even.
fn take_profit_working() -> PositionState {
    let tp1 = step_with(
        &lot(),
        tick(2, TP1),
        &policy(LadderStage::InitialRisk, Some(TP1)),
    )
    .expect("TP1 transition");
    assert_eq!(sells(&tp1.intents), vec![(Purpose::Reduce, 40)]);
    assert_eq!(tp1.next.phase(), PositionPhase::Reducing);
    assert_eq!(
        tp1.next.stop(),
        Some(price(ENTRY)),
        "TP1 moves the stop to break-even"
    );
    apply(&tp1.next, submitted(3, "o-tp1", 40, Purpose::Reduce))
}

/// A take-profit that part-fills keeps the lot `REDUCING`; the fill that
/// completes it returns the lot to `OPEN`, and the lattice evaluates the next
/// rung — TP2 — on the next tick.
#[test]
fn a_take_profit_holds_reducing_while_it_fills_and_opens_when_done() {
    let working = take_profit_working();

    let part = step(&working, sold(4, "f-1", "o-tp1", 20, Some(20))).expect("part fill");
    assert_eq!(part.reason, ReasonCode::PartialFillApplied);
    assert_eq!(part.next.qty(), shares(80));
    assert_eq!(
        part.next.phase(),
        PositionPhase::Reducing,
        "20 shares of the take-profit are still working"
    );

    let done = step(&part.next, sold(5, "f-2", "o-tp1", 20, None)).expect("last fill");
    assert_eq!(done.reason, ReasonCode::FillApplied);
    assert_eq!(done.next.qty(), shares(60));
    assert_eq!(done.next.exit_outstanding_raw(), 0);
    assert_eq!(
        done.next.phase(),
        PositionPhase::Open,
        "nothing is working any more, so the lot is not reducing"
    );

    // The next rung of the lattice: TP2 at `entry + 2R` takes half of the 60.
    let tp2 = step_with(
        &done.next,
        tick(6, TP2),
        &policy(LadderStage::Tp1Locked, Some(TP2)),
    )
    .expect("TP2 transition");
    assert_eq!(sells(&tp2.intents), vec![(Purpose::Reduce, 30)]);
    assert_eq!(tp2.next.phase(), PositionPhase::Reducing);
}

/// A discretionary exit the broker confirms cancelled does not leave the lot
/// `EXITING`: the lattice, which is closed under `EXITING`, reopens and the
/// next breach is protected again.
#[test]
fn a_cancelled_discretionary_exit_does_not_leave_the_lot_exiting() {
    let exiting = apply(
        &lot(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    assert_eq!(exiting.phase(), PositionPhase::Exiting);
    let registered = apply(&exiting, submitted(3, "o-exit", OPEN_QTY, Purpose::Exit));

    let released = step(&registered, cancelled(4, "o-exit", OPEN_QTY)).expect("cancel confirmed");
    assert_eq!(released.reason, ReasonCode::ExitOrderCancelled);
    assert_eq!(
        released.next.qty(),
        shares(OPEN_QTY),
        "a cancel sells nothing"
    );
    assert_eq!(released.next.phase(), PositionPhase::Open);

    let breach = step_with(
        &released.next,
        tick(5, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach tick");
    assert_eq!(
        sells(&breach.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)],
        "③ fires again because the lattice is open again"
    );
    assert_eq!(breach.next.phase(), PositionPhase::Exiting);
}

/// An exit that sold 30 and was then cancelled settles on what is left: 70
/// held, nothing working, `OPEN`. While it was only part-filled it stayed
/// `EXITING`.
#[test]
fn a_part_filled_exit_then_cancelled_settles_on_the_remainder() {
    let exiting = apply(
        &lot(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    let registered = apply(&exiting, submitted(3, "o-exit", OPEN_QTY, Purpose::Exit));

    let part = apply(&registered, sold(4, "f-1", "o-exit", 30, Some(70)));
    assert_eq!(part.qty(), shares(70));
    assert_eq!(
        part.phase(),
        PositionPhase::Exiting,
        "70 are still being sold"
    );

    // A cancellation that leaves shares working keeps the exit in force.
    let partly = apply(&part, cancelled(5, "o-exit", 30));
    assert_eq!(partly.exit_outstanding_raw(), 40);
    assert_eq!(partly.phase(), PositionPhase::Exiting);

    let settled = apply(&partly, cancelled(6, "o-exit", 70));
    assert_eq!(settled.exit_outstanding_raw(), 0);
    assert_eq!(settled.qty(), shares(70));
    assert_eq!(settled.phase(), PositionPhase::Open);
}

/// The registry, not the event, decides: with a second reduce still working
/// when the first one resolves, the lot stays `REDUCING`, and only the last
/// one to resolve returns it to `OPEN`.
#[test]
fn the_phase_follows_what_is_still_working_in_the_registry() {
    let working = take_profit_working();
    let two = apply(&working, submitted(4, "o-trim", 20, Purpose::Reduce));
    assert_eq!(two.exit_outstanding_raw(), 60);

    let first = apply(&two, sold(5, "f-1", "o-tp1", 10, Some(30)));
    let first = apply(&first, cancelled(6, "o-tp1", 30));
    assert_eq!(first.qty(), shares(90));
    assert_eq!(
        first.phase(),
        PositionPhase::Reducing,
        "o-trim still has 20 working"
    );

    let last = apply(&first, sold(7, "f-2", "o-trim", 20, None));
    assert_eq!(last.qty(), shares(70));
    assert_eq!(last.phase(), PositionPhase::Open);
}

/// The next failure boundary of the rule above. A take-profit that resolves
/// while a full exit is in force does not end the exit: the runner cancels a
/// resting take-profit *before* it registers the protective exit (cancel
/// first, then replace), so that cancellation is the exit making room, not the
/// exit finishing. Only an exit-purpose order resolving can release `EXITING`.
#[test]
fn a_reduce_that_resolves_under_a_full_exit_keeps_the_lot_exiting() {
    let working = take_profit_working();

    // ③ on the break-even stop: a full protective exit, while o-tp1 rests.
    let breach = step_with(
        &working,
        tick(4, 9_900),
        &policy(LadderStage::InitialRisk, Some(TP1)),
    )
    .expect("breach tick");
    assert_eq!(
        sells(&breach.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)]
    );
    assert_eq!(breach.next.phase(), PositionPhase::Exiting);

    // The runner cancels the take-profit first …
    let room = step(&breach.next, cancelled(5, "o-tp1", 40)).expect("take-profit cancelled");
    assert_eq!(room.next.exit_outstanding_raw(), 0);
    assert_eq!(
        room.next.phase(),
        PositionPhase::Exiting,
        "the protective exit is still in force"
    );

    // … and a tick in that window proposes nothing: the lattice stays closed.
    let quiet = step_with(
        &room.next,
        tick(6, 9_800),
        &policy(LadderStage::InitialRisk, Some(TP1)),
    )
    .expect("quiet tick");
    assert!(sells(&quiet.intents).is_empty(), "no second exit");

    // Then registers and fills the exit.
    let replaced = apply(
        &quiet.next,
        submitted(7, "o-protect", OPEN_QTY, Purpose::ProtectiveExit),
    );
    let flat = apply(&replaced, sold(8, "f-3", "o-protect", OPEN_QTY, None));
    assert_eq!(flat.qty(), shares(0));
    assert_eq!(flat.phase(), PositionPhase::Closed);
}

// ── 2. protection deadline ───────────────────────────────────────────────────

/// ③ from the policy is the protective action: the deadline the breach armed
/// is satisfied by it, so the clock that passes the deadline sends nothing —
/// and neither does a clock after a later tick that is still below the stop.
#[test]
fn a_policy_protective_exit_leaves_no_deadline_for_the_clock_to_fire() {
    let breach = step_with(
        &lot(),
        tick(2, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach tick");
    assert_eq!(breach.reason, ReasonCode::ProtectiveExit);
    assert_eq!(
        sells(&breach.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)]
    );
    assert_eq!(breach.next.phase(), PositionPhase::Exiting);
    assert_eq!(breach.next.protection_due_ns(), None);

    let late = step(&breach.next, clock(3, OPEN_NS + BUDGET_NS + 1)).expect("late clock");
    assert!(sells(&late.intents).is_empty(), "no second exit");
    assert_eq!(late.reason, ReasonCode::ClockAdvanced);

    // Still below the stop while the exit works: nothing is re-armed.
    let again = step_with(
        &late.next,
        tick(4, 9_300),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("second breach tick");
    assert!(sells(&again.intents).is_empty());
    assert_eq!(again.next.protection_due_ns(), None);
    let later = step(&again.next, clock(5, OPEN_NS + 3 * BUDGET_NS)).expect("later clock");
    assert!(sells(&later.intents).is_empty(), "still no second exit");
}

/// The human path keeps its behaviour — one exit, deadline cleared — and a
/// breach tick after it no longer re-arms a deadline the clock would answer
/// with a second exit.
#[test]
fn a_human_exit_request_clears_the_deadline_and_stays_the_only_exit() {
    let armed = apply(&lot(), tick(2, 9_400));
    assert_eq!(armed.protection_due_ns(), Some(OPEN_NS + BUDGET_NS));

    let exit = step(
        &armed,
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::Protective,
        },
    )
    .expect("human exit");
    assert_eq!(exit.reason, ReasonCode::ProtectiveExit);
    assert_eq!(
        sells(&exit.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)]
    );
    assert_eq!(exit.next.protection_due_ns(), None);

    let tick_below = apply(&exit.next, tick(4, 9_300));
    assert_eq!(tick_below.protection_due_ns(), None);
    let late = step(&tick_below, clock(5, OPEN_NS + 3 * BUDGET_NS)).expect("late clock");
    assert!(sells(&late.intents).is_empty(), "no second exit");
}

/// The success boundary the change must not move: when nothing answers the
/// breach — the mark is `STALE`, so the policy holds — the missed deadline
/// still falls back to exactly one protective exit.
#[test]
fn an_unanswered_breach_still_falls_back_to_one_protective_exit() {
    let stale = ctx_with(Quality::Stale);
    let armed = reduce_position(
        &lot(),
        &tick(2, 9_400),
        &stale,
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach tick");
    assert!(armed.intents.is_empty(), "a stale mark decides nothing");
    assert_eq!(armed.next.protection_due_ns(), Some(OPEN_NS + BUDGET_NS));

    let missed = step(&armed.next, clock(3, OPEN_NS + BUDGET_NS + 1)).expect("missed deadline");
    assert_eq!(missed.reason, ReasonCode::ProtectionDeadlineMissed);
    assert_eq!(
        sells(&missed.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)]
    );
    let after = step(&missed.next, clock(4, OPEN_NS + 3 * BUDGET_NS)).expect("after");
    assert!(sells(&after.intents).is_empty(), "the fallback fires once");
}

/// A protective exit the broker cancels hands protection back: the lot is
/// `OPEN` again, and the next breach arms and exits once more.
#[test]
fn a_cancelled_protective_exit_is_protected_again_by_the_next_breach() {
    let breach = step_with(
        &lot(),
        tick(2, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach tick");
    let registered = apply(
        &breach.next,
        submitted(3, "o-protect", OPEN_QTY, Purpose::ProtectiveExit),
    );
    let refused = apply(&registered, cancelled(4, "o-protect", OPEN_QTY));
    assert_eq!(refused.phase(), PositionPhase::Open);

    let again = step_with(
        &refused,
        tick(5, 9_300),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("next breach");
    assert_eq!(
        sells(&again.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)]
    );
    assert_eq!(again.next.protection_due_ns(), None);
}

// ── 3. the entry order ───────────────────────────────────────────────────────

/// A buy acknowledged cancelled with nothing filled returns its whole claim.
///
/// The reservation is still `SUBMITTING` — no fill ever moved it — and the
/// saga table has no `SUBMITTING -> RELEASED` edge, because releasing on a
/// submission nobody answered is how cash gets spent twice. A cancel
/// acknowledgement *is* the broker's answer about the order, so the claim
/// passes through `BROKER_ACK` exactly as `commit_filled` does for a fill.
/// Without that step the one cancel an unfilled entry order ends with was
/// refused as an illegal saga transition.
#[test]
fn a_buy_cancelled_before_any_fill_releases_its_whole_claim() {
    let working = lot_with_working_rung();
    assert_eq!(working.reservation().saga(), SagaState::Submitting);
    let pending = apply(
        &working,
        PositionEvent::CancelRequested {
            ordering: key(3),
            order_id: order("o-C1"),
        },
    );

    let released = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-C1"),
            released_qty: shares(10),
        },
    )
    .expect("the whole unfilled order is released");
    assert_eq!(released.reason, ReasonCode::CancelReleased);
    assert_eq!(released.next.reservation().saga(), SagaState::Released);
    assert_eq!(released.next.reservation().reserved_qty(), shares(0));
    assert_eq!(released.next.reservation().committed_qty(), shares(0));
    assert_eq!(released.next.qty(), shares(OPEN_QTY), "nothing was bought");
}

/// Why a lot has to exist before its entry fills: opened at the first fill,
/// the lot holds 40 shares and no record of the order that bought them, so
/// the other 60 of the same order are refused as unattributable.
#[test]
fn a_lot_opened_at_its_first_fill_cannot_attribute_the_rest_of_that_order() {
    let at_first_fill = PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: instrument(),
        qty: shares(40),
        avg_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(BUDGET_1R),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: reservation(60, ENTRY),
        opened_at_seq: key(1),
        clock_ns: OPEN_NS,
    })
    .expect("open at the first fill");

    let err = step(
        &at_first_fill,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: fill("f-2"),
            order_id: order("o-entry"),
            side: Side::Buy,
            qty: shares(60),
            price: price(ENTRY),
        },
    )
    .expect_err("the rest of the order has nothing to attribute to");
    assert_eq!(err, PositionError::UnattributedFill("o-entry".to_string()));
    assert_eq!(at_first_fill.qty(), shares(40));
}

/// The 100-share entry sent at a 100.00 limit, with a `budget` 1R.
fn entry_open(budget: i64) -> EntryOpen {
    EntryOpen {
        pin: pin(),
        instrument_id: instrument(),
        order_id: order("o-entry"),
        qty: shares(OPEN_QTY),
        limit_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(budget),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: reservation(OPEN_QTY, ENTRY),
        opened_at_seq: key(1),
        clock_ns: OPEN_NS,
    }
}

/// A lot whose entry has just been sent: nothing held, the entry working.
fn entering() -> PositionState {
    PositionState::open_entry(entry_open(BUDGET_1R)).expect("open at submission")
}

/// A buy of the entry order.
fn bought(seq: u64, fill_id: &str, qty: i64, remaining: Option<i64>, at: i64) -> PositionEvent {
    match remaining {
        Some(rest) => PositionEvent::PartialFill {
            ordering: key(seq),
            fill_id: fill(fill_id),
            order_id: order("o-entry"),
            side: Side::Buy,
            filled_qty: shares(qty),
            remaining_qty: shares(rest),
            price: price(at),
        },
        None => PositionEvent::Fill {
            ordering: key(seq),
            fill_id: fill(fill_id),
            order_id: order("o-entry"),
            side: Side::Buy,
            qty: shares(qty),
            price: price(at),
        },
    }
}

fn entry_of(state: &PositionState) -> stock_position::EntryOrder {
    state.entry().expect("an entry order").clone()
}

/// The refusal a lot opened with an entry order gets when its entry is gone.
const ENTRY_DELETED: &str =
    "corrupt position state: an ENTRY_ORDER lot names its entry order and a FILL lot has none";

/// 100 shares held at 100.00, stop 95.00, and one planned ladder rung
/// (98.00 × 10). 1R = 530.00: 500.00 is already at risk, so the rung sizes to
/// `30.00 / 3.00 = 10` — the whole leg.
fn lot_with_rung() -> PositionState {
    let ladder = PlannedLadder::new(vec![
        LadderRung::new(
            RungId::new("C1").expect("rung id"),
            RungKind::Ladder,
            price(9_800),
            shares(10),
        )
        .expect("rung"),
    ])
    .expect("plan");
    PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: instrument(),
        qty: shares(OPEN_QTY),
        avg_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(BUDGET_1R + 3_000),
        ladder,
        sleeve: Sleeve::Swing,
        reservation: reservation(10, 9_800),
        opened_at_seq: key(1),
        clock_ns: OPEN_NS,
    })
    .expect("open")
}

/// The same lot with the rung's order working under `o-C1`.
fn lot_with_working_rung() -> PositionState {
    apply(
        &lot_with_rung(),
        PositionEvent::AddRequested {
            ordering: key(2),
            tranche_idx: 0,
            order_id: order("o-C1"),
            max_qty: None,
        },
    )
}

fn rung_status(state: &PositionState) -> RungStatus {
    state.ladder().rung(0).expect("C1").status()
}

/// Opened at submission: nothing held, the entry `WORKING`, its claim walked
/// to `SUBMITTING`, and the entry's worst case — every share at the limit,
/// then the plan stop — committed against the frozen 1R from the start.
///
/// The success boundary is a worst case of exactly the budget; one money unit
/// less of budget is the next failure.
#[test]
fn an_entry_sent_opens_a_lot_that_holds_nothing_and_commits_its_worst_case() {
    assert_eq!(lot().origin(), LotOrigin::Fill);
    let lot = entering();
    assert_eq!(lot.origin(), LotOrigin::EntryOrder);
    assert_eq!(lot.qty(), shares(0));
    assert_eq!(lot.cost_basis(), money(0));
    assert_eq!(
        lot.avg_price(),
        price(ENTRY),
        "the limit, until a share fills"
    );
    assert_eq!(lot.phase(), PositionPhase::Open);
    assert!(lot.entry_is_live());
    assert!(
        lot.ladder().rungs().is_empty(),
        "the entry is not a ladder leg"
    );

    let entry = entry_of(&lot);
    assert_eq!(entry.order_id(), &order("o-entry"));
    assert_eq!(entry.status(), RungStatus::Working);
    assert_eq!(entry.limit_price(), price(ENTRY));
    assert_eq!(entry.open_qty(), OPEN_QTY);
    assert_eq!(entry.order().submitted_qty(), shares(OPEN_QTY));

    assert_eq!(lot.reservation().saga(), SagaState::Submitting);
    assert_eq!(lot.reservation().reserved_qty(), shares(OPEN_QTY));
    assert_eq!(lot.reservation().committed_qty(), shares(0));

    // 100 × (100.00 − 95.00) = 500.00 = the budget, to the unit.
    assert_eq!(lot.pending_entry_risk().expect("risk"), money(BUDGET_1R));
    assert_eq!(lot.total_committed_risk().expect("risk"), money(BUDGET_1R));

    let over = PositionState::open_entry(entry_open(BUDGET_1R - 1))
        .expect_err("a worst case one unit over the budget");
    assert_eq!(
        over,
        PositionError::InvariantViolated(Invariant::RiskBudgetFixed)
    );
}

/// The one order, filled 40 then 60: both fills are attributed to it, the
/// claim commits exactly what filled, and the finished entry takes no more.
#[test]
fn the_entry_attributes_40_then_60_to_the_one_order() {
    let part = step(&entering(), bought(2, "f-1", 40, Some(60), ENTRY)).expect("40 of 100");
    assert_eq!(part.reason, ReasonCode::PartialFillApplied);
    let lot = part.next;
    assert_eq!(lot.qty(), shares(40));
    assert_eq!(lot.cost_basis(), money(400_000), "40 × 100.00");
    assert_eq!(lot.avg_price(), price(ENTRY));
    assert_eq!(lot.phase(), PositionPhase::Open);
    let entry = entry_of(&lot);
    assert_eq!(entry.status(), RungStatus::Working);
    assert_eq!(entry.order().cumulative_filled(), shares(40));
    assert_eq!(entry.order().remaining_qty(), shares(60));
    assert_eq!(lot.reservation().saga(), SagaState::Partial);
    assert_eq!(lot.reservation().reserved_qty(), shares(60));
    assert_eq!(lot.reservation().committed_qty(), shares(40));
    // Filled 40 × 5.00 + working 60 × 5.00: still exactly the budget.
    assert_eq!(lot.total_committed_risk().expect("risk"), money(BUDGET_1R));

    let done = step(&lot, bought(3, "f-2", 60, None, 9_900)).expect("the other 60");
    assert_eq!(done.reason, ReasonCode::FillApplied);
    let lot = done.next;
    assert_eq!(lot.qty(), shares(OPEN_QTY), "40 + 60 on the one order");
    // 4,000.00 + 60 × 99.00 = 9,940.00, an average of exactly 99.40.
    assert_eq!(lot.cost_basis(), money(994_000));
    assert_eq!(lot.avg_price(), price(9_940));
    assert_eq!(
        lot.stop(),
        Some(price(STOP)),
        "a fill under the limit needs no raise"
    );
    let entry = entry_of(&lot);
    assert_eq!(entry.status(), RungStatus::Filled);
    assert_eq!(entry.order().cumulative_filled(), shares(OPEN_QTY));
    assert_eq!(entry.order().remaining_qty(), shares(0));
    assert!(!lot.entry_is_live());
    assert_eq!(
        lot.named_rung_filled_raw(&order("o-entry")).expect("named"),
        OPEN_QTY
    );
    assert_eq!(lot.reservation().saga(), SagaState::Committed);
    assert_eq!(lot.reservation().reserved_qty(), shares(0));
    assert_eq!(lot.reservation().committed_qty(), shares(OPEN_QTY));
    assert_eq!(lot.pending_entry_risk().expect("risk"), money(0));

    // The same fill again is the quiet replay; a new one is a buy nobody sent.
    let replay = step(&lot, bought(4, "f-2", 60, None, 9_900)).expect_err("replay");
    assert_eq!(replay, PositionError::DuplicateFill("f-2".to_string()));
    let extra = step(&lot, bought(4, "f-3", 1, None, 9_900)).expect_err("a finished entry");
    assert!(
        matches!(&extra, PositionError::UnplannedAdd(detail) if detail.contains("FILLED")),
        "{extra}"
    );

    // And the lot the entry opened is managed like any other: R is now
    // 99.40 − 95.00 = 4.40, so TP1 sits at 103.80 and a 105.00 mark takes 40.
    let tp1 = step_with(
        &lot,
        tick(5, TP1),
        &policy(LadderStage::InitialRisk, Some(TP1)),
    )
    .expect("TP1");
    assert_eq!(sells(&tp1.intents), vec![(Purpose::Reduce, 40)]);
    assert_eq!(tp1.next.phase(), PositionPhase::Reducing);
}

/// Attribution is by order id and nothing else: a buy naming another order is
/// not the entry's, and the entry's own remainder is the ceiling.
#[test]
fn a_fill_naming_another_order_is_not_the_entrys() {
    let lot = entering();
    let other = step(
        &lot,
        PositionEvent::Fill {
            ordering: key(2),
            fill_id: fill("f-x"),
            order_id: order("o-other"),
            side: Side::Buy,
            qty: shares(40),
            price: price(ENTRY),
        },
    )
    .expect_err("another order");
    assert_eq!(
        other,
        PositionError::UnattributedFill("o-other".to_string())
    );

    let over = step(&lot, bought(2, "f-1", 101, None, ENTRY)).expect_err("101 of 100");
    assert!(
        matches!(over, PositionError::ConservationViolated { ref order, .. } if order == "o-entry"),
        "{over}"
    );
    assert_eq!(lot.qty(), shares(0));
}

/// Cancelled — or expired, which reaches this book as the same request and
/// acknowledgement — with nothing filled: the claim is released whole and the
/// lot closes, never having held a share.
#[test]
fn an_entry_cancelled_with_nothing_filled_closes_the_lot() {
    let asked = step(
        &entering(),
        PositionEvent::CancelRequested {
            ordering: key(2),
            order_id: order("o-entry"),
        },
    )
    .expect("cancel requested");
    assert_eq!(asked.reason, ReasonCode::CancelRequested);
    assert_eq!(
        asked.intents,
        vec![PositionIntent::CancelEntry {
            order_id: order("o-entry"),
            trigger: ReapTrigger::PlanInvalidated,
        }]
    );
    let pending = asked.next;
    assert_eq!(entry_of(&pending).status(), RungStatus::CancelPending);
    assert_eq!(
        pending.phase(),
        PositionPhase::Open,
        "nothing is cancelled yet"
    );
    assert_eq!(pending.reservation().reserved_qty(), shares(OPEN_QTY));

    // One share short of the remainder is not the broker's answer.
    let short = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(3),
            order_id: order("o-entry"),
            released_qty: shares(99),
        },
    )
    .expect_err("99 of 100");
    assert!(
        matches!(short, PositionError::ConservationViolated { .. }),
        "{short}"
    );

    let gone = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(3),
            order_id: order("o-entry"),
            released_qty: shares(OPEN_QTY),
        },
    )
    .expect("the whole remainder");
    assert_eq!(gone.reason, ReasonCode::EntryCancelled);
    assert!(gone.intents.is_empty());
    let closed = gone.next;
    assert_eq!(closed.phase(), PositionPhase::Closed);
    assert_eq!(closed.qty(), shares(0));
    let entry = entry_of(&closed);
    assert_eq!(entry.status(), RungStatus::Reaped);
    assert_eq!(entry.order().cumulative_filled(), shares(0));
    assert_eq!(entry.order().cancelled_qty(), shares(OPEN_QTY));
    assert_eq!(closed.reservation().saga(), SagaState::Released);
    assert_eq!(closed.reservation().reserved_qty(), shares(0));
    assert_eq!(closed.reservation().committed_qty(), shares(0));

    // A closed lot takes nothing further.
    let late = step(&closed, bought(4, "f-late", 10, None, ENTRY)).expect_err("closed");
    assert!(matches!(late, PositionError::CorruptState(_)), "{late}");
}

/// A part-filled entry cancelled for the rest keeps what it bought: the lot is
/// open on the 40, and the claim commits the 40 and releases the 60.
#[test]
fn an_entry_cancelled_after_a_partial_fill_keeps_what_it_bought() {
    let part = apply(&entering(), bought(2, "f-1", 40, Some(60), ENTRY));
    let pending = apply(
        &part,
        PositionEvent::CancelRequested {
            ordering: key(3),
            order_id: order("o-entry"),
        },
    );
    let reaped = step(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-entry"),
            released_qty: shares(60),
        },
    )
    .expect("the remainder");
    assert_eq!(reaped.reason, ReasonCode::CancelReleased);
    let lot = reaped.next;
    assert_eq!(lot.phase(), PositionPhase::Open);
    assert_eq!(lot.qty(), shares(40));
    let entry = entry_of(&lot);
    assert_eq!(entry.status(), RungStatus::Reaped);
    assert_eq!(entry.order().cumulative_filled(), shares(40));
    assert_eq!(entry.order().cancelled_qty(), shares(60));
    assert_eq!(lot.reservation().saga(), SagaState::Committed);
    assert_eq!(lot.reservation().committed_qty(), shares(40));
    assert_eq!(lot.reservation().reserved_qty(), shares(0));
}

/// `IMP-40` §17: a kill asks the resting entry to cancel and releases nothing;
/// a fill in flight is still taken; a cancel the broker refuses is asked again
/// while the kill holds; only the acknowledgement releases the rest.
#[test]
fn a_kill_asks_the_working_entry_to_cancel_and_releases_nothing_until_the_ack() {
    let killed = step(
        &entering(),
        PositionEvent::Kill {
            ordering: key(2),
            engaged: true,
        },
    )
    .expect("kill");
    assert_eq!(killed.reason, ReasonCode::KillRequested);
    assert_eq!(
        killed.intents,
        vec![PositionIntent::CancelEntry {
            order_id: order("o-entry"),
            trigger: ReapTrigger::PlanInvalidated,
        }]
    );
    let lot = killed.next;
    assert_eq!(entry_of(&lot).status(), RungStatus::CancelPending);
    assert_eq!(lot.reservation().reserved_qty(), shares(OPEN_QTY));

    // Refused under the kill: asked again in the same step, never left working.
    let refused = step(
        &lot,
        PositionEvent::CancelRejected {
            ordering: key(3),
            order_id: order("o-entry"),
        },
    )
    .expect("refused");
    assert_eq!(refused.reason, ReasonCode::CancelRefused);
    assert_eq!(
        refused.intents,
        vec![PositionIntent::CancelEntry {
            order_id: order("o-entry"),
            trigger: ReapTrigger::PlanInvalidated,
        }]
    );
    assert_eq!(entry_of(&refused.next).status(), RungStatus::CancelPending);

    // The next boundary: with the kill cleared, a refusal stands.
    let cleared = apply(
        &lot,
        PositionEvent::Kill {
            ordering: key(3),
            engaged: false,
        },
    );
    let stands = step(
        &cleared,
        PositionEvent::CancelRejected {
            ordering: key(4),
            order_id: order("o-entry"),
        },
    )
    .expect("refused without a kill");
    assert!(stands.intents.is_empty());
    assert_eq!(entry_of(&stands.next).status(), RungStatus::Working);

    let in_flight = apply(&lot, bought(3, "f-1", 30, Some(70), ENTRY));
    assert_eq!(in_flight.qty(), shares(30));
    assert_eq!(entry_of(&in_flight).status(), RungStatus::CancelPending);

    let acked = step(
        &in_flight,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-entry"),
            released_qty: shares(70),
        },
    )
    .expect("ack");
    assert_eq!(acked.reason, ReasonCode::CancelReleased);
    assert_eq!(acked.next.phase(), PositionPhase::Open, "it holds the 30");
    assert_eq!(acked.next.reservation().committed_qty(), shares(30));
}

/// Safety audit S2-2 — leaving the lot withdraws its buys (`STRATEGY.md` §5-2
/// "plan_stop 이탈 = 미체결 leg 즉시 회수"). The exit that sells the 40 held
/// asks the 60 still working on the entry to cancel in the same step; the sale
/// that empties the lot does not close it over that live entry; the
/// acknowledgement closes it. A fill already on its way when the cancel was
/// asked is the lot's — attributed, never an orphan the book refuses.
#[test]
fn a_full_exit_withdraws_the_live_entry_and_the_lot_closes_on_its_cancel() {
    let part = apply(&entering(), bought(2, "f-1", 40, Some(60), ENTRY));
    let exit = step(
        &part,
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::Protective,
        },
    )
    .expect("exit");
    assert_eq!(exit.reason, ReasonCode::ProtectiveExit);
    assert_eq!(
        exit.intents,
        vec![
            PositionIntent::order(Side::Sell, shares(40), None, Purpose::ProtectiveExit, None)
                .expect("sell"),
            PositionIntent::CancelEntry {
                order_id: order("o-entry"),
                trigger: ReapTrigger::PlanInvalidated,
            },
        ]
    );
    assert_eq!(exit.next.phase(), PositionPhase::Exiting);
    assert_eq!(entry_of(&exit.next).status(), RungStatus::CancelPending);
    assert_eq!(
        exit.next.reservation().reserved_qty(),
        shares(60),
        "asking releases nothing"
    );

    let registered = apply(
        &exit.next,
        submitted(4, "o-exit", 40, Purpose::ProtectiveExit),
    );
    let flat = step(&registered, sold(5, "f-s", "o-exit", 40, None)).expect("sold out");
    assert_eq!(flat.next.qty(), shares(0));
    assert!(
        flat.intents.is_empty(),
        "the entry's cancel is already in flight"
    );
    assert_eq!(
        flat.next.phase(),
        PositionPhase::Open,
        "not closed over an entry that can still fill"
    );
    assert!(flat.next.has_live_buy());

    let closed = step(
        &flat.next,
        PositionEvent::CancelAck {
            ordering: key(6),
            order_id: order("o-entry"),
            released_qty: shares(60),
        },
    )
    .expect("the rest cancelled");
    assert_eq!(closed.reason, ReasonCode::EntryCancelled);
    assert_eq!(closed.next.phase(), PositionPhase::Closed);
    assert_eq!(closed.next.reservation().saga(), SagaState::Committed);
    assert_eq!(closed.next.reservation().committed_qty(), shares(40));

    // The race the cancel lost: the 60 were already filling.
    let late = step(&flat.next, bought(6, "f-2", 60, None, ENTRY)).expect("the late 60");
    assert_eq!(late.next.qty(), shares(60));
    assert_eq!(late.next.phase(), PositionPhase::Open);
    assert_eq!(entry_of(&late.next).status(), RungStatus::Filled);
}

/// The same rule for a planned rung, at the sale that empties the lot. The
/// exit's own request to cancel the rung was refused by the broker — outside a
/// kill a refusal stands — so the rung is still working when the last share
/// sells; that sale asks it again and leaves the lot open instead of closing
/// it over the rung, and the rung's acknowledgement closes it.
///
/// The next boundary: a sale that leaves shares held does not touch the rung.
#[test]
fn the_sale_that_empties_the_lot_withdraws_a_buy_still_working() {
    let reap = PositionIntent::ReapRung {
        rung: RungId::new("C1").expect("rung id"),
        trigger: ReapTrigger::PlanInvalidated,
    };
    let exiting = step(
        &lot_with_working_rung(),
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::ThesisInvalidated,
        },
    )
    .expect("exit");
    assert_eq!(sells(&exiting.intents), vec![(Purpose::Exit, OPEN_QTY)]);
    assert!(exiting.intents.contains(&reap));
    let refused = apply(
        &exiting.next,
        PositionEvent::CancelRejected {
            ordering: key(4),
            order_id: order("o-C1"),
        },
    );
    assert_eq!(rung_status(&refused), RungStatus::Working);
    let registered = apply(&refused, submitted(5, "o-exit", OPEN_QTY, Purpose::Exit));

    let part = step(&registered, sold(6, "f-1", "o-exit", 60, Some(40))).expect("60 of 100");
    assert!(
        part.intents.is_empty(),
        "40 still held: the rung is left alone"
    );
    assert_eq!(rung_status(&part.next), RungStatus::Working);

    let flat = step(&part.next, sold(7, "f-2", "o-exit", 40, None)).expect("sold out");
    assert_eq!(flat.next.qty(), shares(0));
    assert_eq!(flat.intents, vec![reap]);
    assert_eq!(flat.next.phase(), PositionPhase::Open);
    assert_eq!(rung_status(&flat.next), RungStatus::CancelPending);

    let closed = step(
        &flat.next,
        PositionEvent::CancelAck {
            ordering: key(8),
            order_id: order("o-C1"),
            released_qty: shares(10),
        },
    )
    .expect("the rung cancelled");
    assert_eq!(closed.reason, ReasonCode::CancelReleased);
    assert_eq!(closed.next.phase(), PositionPhase::Closed);
    assert_eq!(closed.next.reservation().saga(), SagaState::Released);
}

/// No add while a full exit is in force: from the moment the exit is asked
/// for, and while its order is registered, `AddRequested` is refused with
/// [`Invariant::ExitNewRiskBlocked`] and the plan does not move. When the exit
/// ends without emptying the lot — the broker cancels its order and the lot is
/// `OPEN` again — the same rung is taken.
#[test]
fn an_add_is_refused_while_a_full_exit_is_in_force_and_taken_once_it_ends() {
    let add = |seq: u64| PositionEvent::AddRequested {
        ordering: key(seq),
        tranche_idx: 0,
        order_id: order("o-C1"),
        max_qty: None,
    };
    let blocked = PositionError::InvariantViolated(Invariant::ExitNewRiskBlocked);

    let exiting = apply(
        &lot_with_rung(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    assert_eq!(exiting.phase(), PositionPhase::Exiting);
    assert_eq!(step(&exiting, add(3)).expect_err("asked for"), blocked);

    let registered = apply(&exiting, submitted(3, "o-exit", OPEN_QTY, Purpose::Exit));
    assert_eq!(step(&registered, add(4)).expect_err("registered"), blocked);
    assert_eq!(rung_status(&registered), RungStatus::Planned);

    let ended = apply(&registered, cancelled(4, "o-exit", OPEN_QTY));
    assert_eq!(ended.phase(), PositionPhase::Open);
    let taken = step(&ended, add(5)).expect("the plan is available again");
    assert_eq!(taken.reason, ReasonCode::TrancheAdded);
    assert_eq!(rung_status(&taken.next), RungStatus::Working);
}

/// Every way a full exit is emitted withdraws the working buys — the policy's
/// ③ and the clock's fallback as well as a request; a take-profit, which
/// leaves shares held, does not.
#[test]
fn every_full_exit_withdraws_the_working_buys_and_a_take_profit_does_not() {
    let reap = PositionIntent::CancelEntry {
        order_id: order("o-entry"),
        trigger: ReapTrigger::PlanInvalidated,
    };
    let part = apply(&entering(), bought(2, "f-1", 40, Some(60), ENTRY));

    // ③ from the policy.
    let breach = step_with(
        &part,
        tick(3, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach");
    assert_eq!(sells(&breach.intents), vec![(Purpose::ProtectiveExit, 40)]);
    assert!(breach.intents.contains(&reap), "{:?}", breach.intents);
    assert_eq!(entry_of(&breach.next).status(), RungStatus::CancelPending);

    // The clock's fallback, when a stale mark let the breach go unanswered.
    let armed = reduce_position(
        &part,
        &tick(3, 9_400),
        &ctx_with(Quality::Stale),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("stale breach")
    .next;
    let fallback = step(&armed, clock(4, OPEN_NS + BUDGET_NS + 1)).expect("fallback");
    assert_eq!(fallback.reason, ReasonCode::ProtectionDeadlineMissed);
    assert_eq!(
        sells(&fallback.intents),
        vec![(Purpose::ProtectiveExit, 40)]
    );
    assert!(fallback.intents.contains(&reap), "{:?}", fallback.intents);

    // A take-profit keeps what it does not sell, and the entry keeps working.
    // The 40 held cost 100.00 against a 95.00 stop, so TP1 is at 105.00.
    let tp1 = step_with(
        &part,
        tick(3, TP1),
        &policy(LadderStage::InitialRisk, Some(TP1)),
    )
    .expect("TP1");
    assert_eq!(sells(&tp1.intents), vec![(Purpose::Reduce, 16)]);
    assert!(!tp1.intents.contains(&reap));
    assert_eq!(entry_of(&tp1.next).status(), RungStatus::Working);
}

/// Leaving a lot that holds nothing yet is cancelling its entry — not a
/// `NO_CHANGE`. A second request while that cancel is in flight changes
/// nothing, and the acknowledgement closes the lot.
#[test]
fn an_exit_request_on_a_lot_that_holds_nothing_cancels_its_entry() {
    let asked = step(
        &entering(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    )
    .expect("exit on a flat lot");
    assert_eq!(asked.reason, ReasonCode::CancelRequested);
    assert_eq!(
        asked.intents,
        vec![PositionIntent::CancelEntry {
            order_id: order("o-entry"),
            trigger: ReapTrigger::PlanInvalidated,
        }]
    );
    assert!(sells(&asked.intents).is_empty(), "there is nothing to sell");
    assert_eq!(asked.next.phase(), PositionPhase::Open);
    assert_eq!(entry_of(&asked.next).status(), RungStatus::CancelPending);

    let again = step(
        &asked.next,
        PositionEvent::ExitRequested {
            ordering: key(3),
            reason: ExitReason::Protective,
        },
    )
    .expect("asked twice");
    assert_eq!(again.reason, ReasonCode::NoChange);
    assert!(again.intents.is_empty());

    let closed = step(
        &asked.next,
        PositionEvent::CancelAck {
            ordering: key(3),
            order_id: order("o-entry"),
            released_qty: shares(OPEN_QTY),
        },
    )
    .expect("ack");
    assert_eq!(closed.reason, ReasonCode::EntryCancelled);
    assert_eq!(closed.next.phase(), PositionPhase::Closed);
}

/// Safety audit S2-1 — the replaced exit. The broker cancels the first exit
/// order and the runner registers a replacement: registering it puts the lot
/// back in `EXITING`, so neither the policy's ③ nor the clock sends a second
/// full exit beside the working one. The replacement used to register with
/// the lot still `OPEN`, and the next breach tick proposed another.
#[test]
fn a_replacement_exit_order_holds_the_lot_exiting() {
    let exiting = apply(
        &lot(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    let first = apply(&exiting, submitted(3, "o-e1", OPEN_QTY, Purpose::Exit));
    let gone = apply(&first, cancelled(4, "o-e1", OPEN_QTY));
    assert_eq!(gone.phase(), PositionPhase::Open, "nothing is working");

    let replaced = step(&gone, submitted(5, "o-e2", OPEN_QTY, Purpose::Exit)).expect("replace");
    assert_eq!(replaced.reason, ReasonCode::ExitOrderRegistered);
    assert_eq!(replaced.next.phase(), PositionPhase::Exiting);

    let breach = step_with(
        &replaced.next,
        tick(6, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach tick");
    assert!(sells(&breach.intents).is_empty(), "no second full exit");
    assert_eq!(breach.next.protection_due_ns(), None);
    let late = step(&breach.next, clock(7, OPEN_NS + 3 * BUDGET_NS)).expect("clock");
    assert!(
        sells(&late.intents).is_empty(),
        "and nothing to fall back on"
    );

    let flat = apply(&late.next, sold(8, "f-1", "o-e2", OPEN_QTY, None));
    assert_eq!(flat.phase(), PositionPhase::Closed);
}

/// The settle rule for exit orders and the raise rule for registration. With a
/// second exit order still working, the one that finishes leaves the lot
/// `EXITING` and the last one settles it. A `REDUCE` registered on an `OPEN`
/// lot raises it to `REDUCING`; on an `EXITING` lot it lowers nothing.
#[test]
fn registration_raises_the_phase_and_the_last_exit_order_settles_it() {
    let exiting = apply(
        &lot(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    let one = apply(&exiting, submitted(3, "o-e1", 60, Purpose::Exit));
    let both = apply(&one, submitted(4, "o-e2", 40, Purpose::Exit));
    let first = apply(&both, sold(5, "f-1", "o-e1", 60, None));
    assert_eq!(first.qty(), shares(40));
    assert_eq!(
        first.phase(),
        PositionPhase::Exiting,
        "o-e2 is still working"
    );
    let last = apply(&first, cancelled(6, "o-e2", 40));
    assert_eq!(last.phase(), PositionPhase::Open);

    let reducing = apply(&lot(), submitted(2, "o-trim", 30, Purpose::Reduce));
    assert_eq!(reducing.phase(), PositionPhase::Reducing);
    let still = apply(&exiting, submitted(3, "o-trim", 30, Purpose::Reduce));
    assert_eq!(still.phase(), PositionPhase::Exiting);
}

/// Broker truth attributes the entry by the rung's own rule: a lost
/// acknowledgement freezes the lot, and an allocation naming the entry settles
/// it. A flat lot whose entry the truth leaves live stays open; one whose
/// entry the truth says is gone closes.
#[test]
fn reconciliation_attributes_the_entry_and_keeps_a_live_one_open() {
    let lost = apply(
        &entering(),
        PositionEvent::LostAck {
            ordering: key(2),
            order_id: Some(order("o-entry")),
        },
    );
    assert_eq!(lost.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(lost.reservation().saga(), SagaState::Unknown);

    let truth = |seq: u64, qty: i64, filled: i64, remaining: i64, cancelled: i64| {
        PositionEvent::Reconciled {
            ordering: key(seq),
            broker_truth: BrokerTruth {
                qty: shares(qty),
                avg_price: price(ENTRY),
                orders: vec![ReconciledOrder {
                    order_id: order("o-entry"),
                    cumulative_filled: shares(filled),
                    remaining: shares(remaining),
                    cancelled: shares(cancelled),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        }
    };

    let part = step(&lost, truth(3, 40, 40, 60, 0)).expect("40 filled, 60 working");
    assert_eq!(part.reason, ReasonCode::Reconciled);
    assert_eq!(part.next.phase(), PositionPhase::Open);
    assert_eq!(part.next.qty(), shares(40));
    let entry = entry_of(&part.next);
    assert_eq!(entry.status(), RungStatus::Working);
    assert_eq!(entry.order().cumulative_filled(), shares(40));
    assert_eq!(
        entry.order().unnamed_filled(),
        shares(40),
        "no fill names them"
    );
    assert_eq!(part.next.reservation().saga(), SagaState::Partial);
    assert_eq!(part.next.reservation().reserved_qty(), shares(60));
    assert_eq!(part.next.reservation().committed_qty(), shares(40));

    let waiting = step(&lost, truth(3, 0, 0, OPEN_QTY, 0)).expect("nothing filled yet");
    assert_eq!(
        waiting.next.phase(),
        PositionPhase::Open,
        "flat, but the entry is still working"
    );
    assert!(waiting.next.entry_is_live());

    let gone = step(&lost, truth(3, 0, 0, 0, OPEN_QTY)).expect("cancelled at the broker");
    assert_eq!(gone.next.phase(), PositionPhase::Closed);
    assert_eq!(entry_of(&gone.next).status(), RungStatus::Reaped);
    assert_eq!(gone.next.reservation().saga(), SagaState::Released);

    // An allocation that leaves the live entry out does not settle the claim.
    let silent = step(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(3),
            broker_truth: BrokerTruth::net_only(shares(0), price(ENTRY)),
        },
    )
    .expect("observation only");
    assert_eq!(silent.next.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(silent.next.reservation().saga(), SagaState::RecoveryLock);
}

/// One broker order id is one order: the entry's id cannot be registered again
/// as a reduce order.
#[test]
fn the_entrys_order_id_is_not_reused_by_an_exit_order() {
    let part = apply(&entering(), bought(2, "f-1", 40, Some(60), ENTRY));
    let err =
        step(&part, submitted(3, "o-entry", 40, Purpose::Reduce)).expect_err("the entry's id");
    assert!(
        matches!(&err, PositionError::InvalidField { reason, .. } if reason.contains("entry order")),
        "{err}"
    );
}

/// The two ways to open a lot do not overlap: a lot opened by its fill holds
/// shares, and one whose entry is still working names that entry.
#[test]
fn a_lot_opened_by_its_fill_must_hold_shares() {
    let err = PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: instrument(),
        qty: shares(0),
        avg_price: price(ENTRY),
        initial_stop: Some(price(STOP)),
        initial_risk_1r: money(BUDGET_1R),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: reservation(OPEN_QTY, ENTRY),
        opened_at_seq: key(1),
        clock_ns: OPEN_NS,
    })
    .expect_err("a flat lot opened by nothing");
    assert!(
        matches!(&err, PositionError::InvalidField { field, .. } if field == "position.qty"),
        "{err}"
    );
}

/// A claim that does not back exactly this order, and a stop that does not sit
/// under the limit, are refused before any lot exists.
#[test]
fn open_entry_refuses_a_claim_or_a_stop_that_does_not_fit_the_order() {
    let refusal = |open: EntryOpen| {
        PositionState::open_entry(open)
            .expect_err("refused")
            .to_string()
    };

    let nothing = refusal(EntryOpen {
        qty: shares(0),
        ..entry_open(BUDGET_1R)
    });
    assert!(nothing.contains("entry.qty"), "{nothing}");

    let short = refusal(EntryOpen {
        reservation: reservation(OPEN_QTY - 1, ENTRY),
        ..entry_open(BUDGET_1R)
    });
    assert!(short.contains("entry.reservation.reserved_qty"), "{short}");

    let conditional = refusal(EntryOpen {
        reservation: Reservation::new(
            ReservationClass::ConditionalClaim,
            shares(OPEN_QTY),
            price(ENTRY),
        )
        .expect("claim"),
        ..entry_open(BUDGET_1R)
    });
    assert!(conditional.contains("HARD_RESERVED"), "{conditional}");

    let spent = refusal(EntryOpen {
        reservation: reservation(OPEN_QTY, ENTRY)
            .transition(SagaState::Reject)
            .expect("rejected claim"),
        ..entry_open(BUDGET_1R)
    });
    assert!(spent.contains("entry.reservation.saga"), "{spent}");

    let stop_at_limit = refusal(EntryOpen {
        initial_stop: Some(price(ENTRY)),
        ..entry_open(BUDGET_1R)
    });
    assert!(
        stop_at_limit.contains("below the entry limit"),
        "{stop_at_limit}"
    );

    let mixed = refusal(EntryOpen {
        initial_stop: Some(Price::new(95_000, 3).expect("price")),
        ..entry_open(BUDGET_1R)
    });
    assert!(mixed.contains("entry.initial_stop"), "{mixed}");

    // The claim is measured at the limit: one tick under it locks less cash
    // than the order can spend, and the same 100.00 on a finer grid is not the
    // same price.
    let cheap = refusal(EntryOpen {
        reservation: reservation(OPEN_QTY, ENTRY - 100),
        ..entry_open(BUDGET_1R)
    });
    assert!(cheap.contains("entry.reservation.unit_price"), "{cheap}");
    let regridded = refusal(EntryOpen {
        reservation: Reservation::new(
            ReservationClass::HardReserved,
            shares(OPEN_QTY),
            Price::new(100_000, 3).expect("price"),
        )
        .expect("claim"),
        ..entry_open(BUDGET_1R)
    });
    assert!(
        regridded.contains("entry.reservation.unit_price"),
        "{regridded}"
    );

    // The success boundary beside them: a claim still `REQUESTED` at the
    // limit is walked to `SUBMITTING`, because sending the order is the submit.
    let opened = entering();
    assert_eq!(opened.reservation().saga(), SagaState::Submitting);
    assert_eq!(opened.reservation().unit_price(), price(ENTRY));
}

/// Safety audit S2-5: a stop-less lot is `ACCUMULATE`'s alone
/// (`STRATEGY.md` §7-2). A `SWING` entry without a stop is refused, as is a
/// `SWING` lot opened by its fill without one and a `SWING` document whose
/// stop was stripped; `ACCUMULATE` opens without one.
#[test]
fn a_swing_lot_needs_its_stop_and_only_accumulate_goes_without() {
    let swing_entry = PositionState::open_entry(EntryOpen {
        initial_stop: None,
        ..entry_open(BUDGET_1R)
    })
    .expect_err("a SWING entry with no stop")
    .to_string();
    assert!(
        swing_entry.contains("entry.initial_stop") && swing_entry.contains("only ACCUMULATE"),
        "{swing_entry}"
    );

    let accumulate = PositionState::open_entry(EntryOpen {
        initial_stop: None,
        sleeve: Sleeve::Accumulate,
        ..entry_open(BUDGET_1R)
    })
    .expect("ACCUMULATE opens without a stop");
    assert_eq!(accumulate.stop(), None);

    let swing_fill = PositionState::open(PositionOpen {
        pin: pin(),
        instrument_id: instrument(),
        qty: shares(OPEN_QTY),
        avg_price: price(ENTRY),
        initial_stop: None,
        initial_risk_1r: money(BUDGET_1R),
        ladder: PlannedLadder::empty(),
        sleeve: Sleeve::Swing,
        reservation: reservation(OPEN_QTY, ENTRY),
        opened_at_seq: key(1),
        clock_ns: OPEN_NS,
    })
    .expect_err("a SWING lot opened by its fill with no stop")
    .to_string();
    assert!(swing_fill.contains("position.initial_stop"), "{swing_fill}");

    let stripped = refuse(&lot(), |doc| {
        doc["stop"] = Value::Null;
        doc["initial_stop"] = Value::Null;
    });
    assert_eq!(
        stripped,
        "corrupt position state: a SWING lot carries its structural stop"
    );
}

/// Safety audit S2-3: an entry cannot be deleted from a lot opened with one —
/// not from a flat lot in `UNKNOWN_RECOVERY` (a), and not from one whose
/// shares reconciliation counted without a fill id (b), where no fill names
/// the entry. `origin` states how the lot opened and is required; an
/// `ENTRY_ORDER` lot names its entry and a `FILL` lot has none.
#[test]
fn the_wire_refuses_an_entry_lot_whose_entry_was_deleted() {
    // (a) flat and recovering.
    let lost = apply(
        &entering(),
        PositionEvent::LostAck {
            ordering: key(2),
            order_id: Some(order("o-entry")),
        },
    );
    assert_eq!(lost.phase(), PositionPhase::UnknownRecovery);
    assert_eq!(lost.qty(), shares(0));
    assert_eq!(
        refuse(&lost, |doc| doc["entry"] = Value::Null),
        ENTRY_DELETED
    );
    assert_eq!(
        refuse(&lost, |doc| {
            doc.as_object_mut().expect("an object").remove("entry");
        }),
        ENTRY_DELETED
    );

    // (b) holding shares no fill names.
    let counted = apply(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(3),
            broker_truth: BrokerTruth {
                qty: shares(40),
                avg_price: price(ENTRY),
                orders: vec![ReconciledOrder {
                    order_id: order("o-entry"),
                    cumulative_filled: shares(40),
                    remaining: shares(60),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    );
    assert_eq!(counted.qty(), shares(40));
    assert!(counted.fills().is_empty(), "no fill names the 40");
    assert_eq!(
        refuse(&counted, |doc| doc["entry"] = Value::Null),
        ENTRY_DELETED
    );

    // The other direction, and the discriminant itself.
    let entry_doc = serde_json::to_value(entering().entry()).expect("entry");
    assert_eq!(
        refuse(&lot(), |doc| doc["entry"] = entry_doc),
        ENTRY_DELETED,
        "a FILL lot does not acquire an entry"
    );
    let missing = refuse(&lot(), |doc| {
        doc.as_object_mut().expect("an object").remove("origin");
    });
    assert!(missing.contains("missing field `origin`"), "{missing}");

    // The success boundary: both documents as written come back unchanged.
    assert_eq!(roundtrip(&lost), lost);
    assert_eq!(roundtrip(&counted), counted);
}

/// Safety audit S2-4: reconciliation keeps a requested cancel in flight. The
/// broker reporting shares still working says the order is live, not that the
/// cancel was refused, so `CANCEL_PENDING` stays — for the entry and for a
/// rung the kill asked to cancel. A truth that ends the order ends it.
#[test]
fn reconciliation_keeps_a_requested_cancel_in_flight() {
    let asked = apply(
        &entering(),
        PositionEvent::CancelRequested {
            ordering: key(2),
            order_id: order("o-entry"),
        },
    );
    let lost = apply(
        &asked,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-entry")),
        },
    );
    let truth = |qty: i64, filled: i64, remaining: i64, cancelled: i64| PositionEvent::Reconciled {
        ordering: key(4),
        broker_truth: BrokerTruth {
            qty: shares(qty),
            avg_price: price(ENTRY),
            orders: vec![ReconciledOrder {
                order_id: order("o-entry"),
                cumulative_filled: shares(filled),
                remaining: shares(remaining),
                cancelled: shares(cancelled),
                counted_fill_ids: None,
                restated: false,
            }],
        },
    };

    let live = apply(&lost, truth(40, 40, 60, 0));
    assert_eq!(entry_of(&live).status(), RungStatus::CancelPending);
    assert_eq!(live.qty(), shares(40));
    let acked = step(
        &live,
        PositionEvent::CancelAck {
            ordering: key(5),
            order_id: order("o-entry"),
            released_qty: shares(60),
        },
    )
    .expect("the request still in flight is answered");
    assert_eq!(acked.reason, ReasonCode::CancelReleased);
    assert_eq!(entry_of(&acked.next).status(), RungStatus::Reaped);

    let ended = apply(&lost, truth(0, 0, 0, OPEN_QTY));
    assert_eq!(entry_of(&ended).status(), RungStatus::Reaped);
    assert_eq!(ended.phase(), PositionPhase::Closed);

    // A rung the kill asked to cancel keeps the kill's request.
    let killed = apply(
        &lot_with_working_rung(),
        PositionEvent::Kill {
            ordering: key(3),
            engaged: true,
        },
    );
    assert_eq!(rung_status(&killed), RungStatus::CancelPending);
    let lost_rung = apply(
        &killed,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-C1")),
        },
    );
    // 100 at 100.00 + 4 at 98.00 = 10,392.00 over 104, an average of 99.92.
    let reconciled = apply(
        &lost_rung,
        PositionEvent::Reconciled {
            ordering: key(5),
            broker_truth: BrokerTruth {
                qty: shares(104),
                avg_price: price(9_992),
                orders: vec![ReconciledOrder {
                    order_id: order("o-C1"),
                    cumulative_filled: shares(4),
                    remaining: shares(6),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    );
    assert_eq!(rung_status(&reconciled), RungStatus::CancelPending);

    // And a cancel the broker refuses under the kill is asked again.
    let refused = step(
        &reconciled,
        PositionEvent::CancelRejected {
            ordering: key(6),
            order_id: order("o-C1"),
        },
    )
    .expect("refused");
    assert_eq!(
        refused.intents,
        vec![PositionIntent::ReapRung {
            rung: RungId::new("C1").expect("rung id"),
            trigger: ReapTrigger::PlanInvalidated,
        }]
    );
    assert_eq!(rung_status(&refused.next), RungStatus::CancelPending);
}

/// S3: an acknowledgement cannot release capital while broker truth is
/// unknown; the same acknowledgement is taken once reconciliation has run.
#[test]
fn a_cancel_ack_waits_for_reconciliation_under_unknown_truth() {
    let asked = apply(
        &entering(),
        PositionEvent::CancelRequested {
            ordering: key(2),
            order_id: order("o-entry"),
        },
    );
    let lost = apply(
        &asked,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-entry")),
        },
    );
    let ack = |seq: u64| PositionEvent::CancelAck {
        ordering: key(seq),
        order_id: order("o-entry"),
        released_qty: shares(OPEN_QTY),
    };
    assert_eq!(
        step(&lost, ack(4)).expect_err("frozen"),
        PositionError::InvariantViolated(Invariant::UnknownRecoveryFrozen)
    );

    let reconciled = apply(
        &lost,
        PositionEvent::Reconciled {
            ordering: key(4),
            broker_truth: BrokerTruth {
                qty: shares(0),
                avg_price: price(ENTRY),
                orders: vec![ReconciledOrder {
                    order_id: order("o-entry"),
                    cumulative_filled: shares(0),
                    remaining: shares(OPEN_QTY),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    );
    assert_eq!(reconciled.phase(), PositionPhase::Open);
    let closed = step(&reconciled, ack(5)).expect("taken after reconciliation");
    assert_eq!(closed.reason, ReasonCode::EntryCancelled);
    assert_eq!(closed.next.phase(), PositionPhase::Closed);
}

/// S3: on the buy side, as on the sell side, a reconciled figure may not fall.
/// Broker truth that un-buys or un-cancels shares contradicts the book; the
/// same figures restated are accepted.
#[test]
fn a_buy_reconciliation_may_not_un_fill_or_un_cancel() {
    let part = apply(&entering(), bought(2, "f-1", 40, Some(60), ENTRY));
    let lost = apply(
        &part,
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-entry")),
        },
    );
    let truth = |qty: i64, filled: i64, remaining: i64, cancelled: i64| PositionEvent::Reconciled {
        ordering: key(4),
        broker_truth: BrokerTruth {
            qty: shares(qty),
            avg_price: price(ENTRY),
            orders: vec![ReconciledOrder {
                order_id: order("o-entry"),
                cumulative_filled: shares(filled),
                remaining: shares(remaining),
                cancelled: shares(cancelled),
                counted_fill_ids: None,
                restated: false,
            }],
        },
    };

    let un_filled = step(&lost, truth(30, 30, 70, 0)).expect_err("40 bought cannot become 30");
    assert!(
        matches!(&un_filled, PositionError::ConservationViolated { order, detail }
            if order == "o-entry" && detail.contains("filled is cumulative")),
        "{un_filled}"
    );
    let restated = step(&lost, truth(40, 40, 60, 0)).expect("the same figures");
    assert_eq!(restated.reason, ReasonCode::Reconciled);

    // Cancelled, the same way: 60 confirmed dead cannot come back to work.
    let pending = apply(
        &part,
        PositionEvent::CancelRequested {
            ordering: key(3),
            order_id: order("o-entry"),
        },
    );
    let reaped = apply(
        &pending,
        PositionEvent::CancelAck {
            ordering: key(4),
            order_id: order("o-entry"),
            released_qty: shares(60),
        },
    );
    let lost_after = apply(
        &reaped,
        PositionEvent::LostAck {
            ordering: key(5),
            order_id: None,
        },
    );
    let un_cancelled = step(
        &lost_after,
        PositionEvent::Reconciled {
            ordering: key(6),
            broker_truth: BrokerTruth {
                qty: shares(40),
                avg_price: price(ENTRY),
                orders: vec![ReconciledOrder {
                    order_id: order("o-entry"),
                    cumulative_filled: shares(40),
                    remaining: shares(20),
                    cancelled: shares(40),
                    counted_fill_ids: None,
                    restated: false,
                }],
            },
        },
    )
    .expect_err("60 cancelled cannot become 40");
    assert!(
        matches!(&un_cancelled, PositionError::ConservationViolated { detail, .. }
            if detail.contains("cancelled is cumulative")),
        "{un_cancelled}"
    );
}

/// The entry is not a ladder leg, and the §5-2 ladder's own geometry is
/// exactly as strict as it was: descending price, non-increasing size, at most
/// three pyramid legs each at most half the one before.
#[test]
fn a_real_ladder_still_refuses_its_broken_geometry() {
    let leg = |id: &str, kind: RungKind, at: i64, qty: i64| {
        LadderRung::new(
            RungId::new(id).expect("rung id"),
            kind,
            price(at),
            shares(qty),
        )
        .expect("rung")
    };
    let ascending = PlannedLadder::new(vec![
        leg("L1", RungKind::Ladder, 9_700, 30),
        leg("L2", RungKind::Ladder, 9_800, 30),
    ])
    .expect_err("an ascending ladder");
    assert!(
        ascending.to_string().contains("strictly descend"),
        "{ascending}"
    );

    let growing = PlannedLadder::new(vec![
        leg("L1", RungKind::Ladder, 9_800, 20),
        leg("L2", RungKind::Ladder, 9_700, 30),
    ])
    .expect_err("a growing ladder");
    assert!(growing.to_string().contains("non-increasing"), "{growing}");

    let pyramid = PlannedLadder::new(vec![
        leg("P1", RungKind::Pyramid, 10_500, 40),
        leg("P2", RungKind::Pyramid, 11_000, 30),
    ])
    .expect_err("a pyramid leg over half the previous");
    assert!(pyramid.to_string().contains("at most half"), "{pyramid}");

    let legal = PlannedLadder::new(vec![
        leg("L1", RungKind::Ladder, 9_800, 30),
        leg("L2", RungKind::Ladder, 9_700, 30),
    ]);
    assert!(
        legal.is_ok(),
        "descending price, equal size is a legal ladder"
    );
}

// ── restart ──────────────────────────────────────────────────────────────────

fn roundtrip(state: &PositionState) -> PositionState {
    let text = serde_json::to_string(state).expect("serialize");
    serde_json::from_str(&text).expect("deserialize")
}

fn refuse(state: &PositionState, mutate: impl FnOnce(&mut Value)) -> String {
    let mut doc = serde_json::to_value(state).expect("serialize");
    mutate(&mut doc);
    serde_json::from_value::<PositionState>(doc)
        .expect_err("a malformed position document must be refused")
        .to_string()
}

/// The entry survives the wire, and the restored lot answers the next fill of
/// the entry exactly as the lot that never left memory.
#[test]
fn the_entry_survives_the_wire_and_the_restored_lot_answers_the_same() {
    for (lot, next) in [
        (entering(), bought(3, "f-2", 60, Some(40), 9_900)),
        (
            apply(&entering(), bought(2, "f-1", 40, Some(60), ENTRY)),
            bought(3, "f-2", 60, None, 9_900),
        ),
    ] {
        let restored = roundtrip(&lot);
        assert_eq!(restored, lot);
        let live = step(&lot, next.clone()).expect("live");
        let after = step(&restored, next).expect("restored");
        assert_eq!(after, live);
    }
    let doc = serde_json::to_value(entering()).expect("serialize");
    assert_eq!(doc["entry"]["status"], json!("WORKING"));
    assert_eq!(doc["entry"]["order"]["order_id"], json!("o-entry"));
    assert_eq!(
        doc["entry"]["limit_price"],
        json!({"raw": ENTRY, "scale": SCALE})
    );
}

/// Each rule the entry keeps in process is kept on the way back in.
#[test]
fn the_wire_refuses_an_entry_the_reducer_could_not_have_produced() {
    let lot = entering();

    let planned = refuse(&lot, |doc| doc["entry"]["status"] = json!("PLANNED"));
    assert!(planned.contains("never PLANNED"), "{planned}");

    let finished_but_live = refuse(&lot, |doc| doc["entry"]["status"] = json!("FILLED"));
    assert!(
        finished_but_live.contains("a finished entry order has no live remainder"),
        "{finished_but_live}"
    );

    let filled = apply(&lot, bought(2, "f-1", OPEN_QTY, None, ENTRY));
    let live_but_done = refuse(&filled, |doc| doc["entry"]["status"] = json!("WORKING"));
    assert!(
        live_but_done.contains("a live entry order has shares still working"),
        "{live_but_done}"
    );

    // Deleting the entry — as `null`, or as an absent key, which serde reads
    // the same — is refused by the origin the lot was opened with, whatever
    // else the lot holds.
    let orphaned = refuse(&lot, |doc| doc["entry"] = Value::Null);
    assert_eq!(orphaned, ENTRY_DELETED);
    let dropped = refuse(&lot, |doc| {
        doc.as_object_mut().expect("an object").remove("entry");
    });
    assert_eq!(dropped, ENTRY_DELETED);
    let part = apply(&lot, bought(2, "f-1", 40, Some(60), ENTRY));
    let deleted = refuse(&part, |doc| doc["entry"] = Value::Null);
    assert_eq!(deleted, ENTRY_DELETED);

    // A flat lot opened by its fill, with nothing left to buy into it, is a
    // lot nobody can close.
    let flat_fill_lot = refuse(&lot_with_working_rung(), |doc| {
        doc["qty"] = json!({"raw": 0, "scale": 0});
        doc["cost_basis"] = json!({"raw": 0, "scale": SCALE});
        doc["ladder"]["rungs"][0]["status"] = json!("REAPED");
        doc["ladder"]["rungs"][0]["order"]["remaining"] = json!({"raw": 0, "scale": 0});
        doc["ladder"]["rungs"][0]["order"]["cancelled"] = json!({"raw": 10, "scale": 0});
    });
    assert_eq!(
        flat_fill_lot,
        "corrupt position state: a lot that holds nothing and is not closed has a live buy order"
    );

    let closed_but_live = refuse(&lot, |doc| doc["phase"] = json!("CLOSED"));
    assert_eq!(
        closed_but_live,
        "corrupt position state: a closed lot has no live buy order"
    );

    let rescaled = refuse(&lot, |doc| doc["entry"]["limit_price"]["scale"] = json!(3));
    assert_eq!(rescaled, "scale mismatch: position.entry");

    let deleted_fill = refuse(&filled, |doc| doc["fills"] = json!([]));
    assert!(
        deleted_fill.contains("0 shares named by fills + 0 counted without one must equal the 100"),
        "{deleted_fill}"
    );

    let unknown = refuse(&lot, |doc| {
        doc["entry"]
            .as_object_mut()
            .expect("an object")
            .insert("settled_offline".to_string(), json!(true));
    });
    assert!(unknown.contains("unknown field"), "{unknown}");

    let trim = apply(&part, submitted(3, "o-trim", 20, Purpose::Reduce));
    let twice = refuse(&trim, |doc| {
        let row = doc["exit_orders"]["o-trim"].clone();
        let registry = doc["exit_orders"].as_object_mut().expect("registry");
        registry.remove("o-trim");
        registry.insert("o-entry".to_string(), row);
    });
    assert!(
        twice.contains("registered as both the entry order and another order"),
        "{twice}"
    );

    // The same rule on the sell side: a reduce order deleted while its fill
    // stays in the ledger.
    let trimmed = apply(&trim, sold(4, "f-s", "o-trim", 10, Some(10)));
    let unregistered = refuse(&trimmed, |doc| {
        doc["exit_orders"]
            .as_object_mut()
            .expect("registry")
            .remove("o-trim");
    });
    assert!(
        unregistered.contains("fill f-s names no SELL order this lot sent"),
        "{unregistered}"
    );
}

/// The restart door of item 2: a lot whose full exit is in force and that
/// still carries a protection deadline is one the clock would answer with a
/// second exit, so the wire refuses it.
#[test]
fn the_wire_refuses_a_deadline_beside_a_full_exit() {
    let exiting = apply(
        &lot(),
        PositionEvent::ExitRequested {
            ordering: key(2),
            reason: ExitReason::ThesisInvalidated,
        },
    );
    assert_eq!(exiting.protection_due_ns(), None);
    let message = refuse(&exiting, |doc| {
        doc["protection_due_ns"] = json!(OPEN_NS + BUDGET_NS);
    });
    assert_eq!(
        message,
        "corrupt position state: a lot whose full exit is in force carries no protection deadline"
    );
}

// ── SB-50: an unknown buy does not stop the held shares' protection ─────────
//
// `docs/research/2026-10-13-sb50-unknown-buy-design.md` (review D-1, lead 46
// plan A). Written before the change: the tests that state the new rule fail
// on the current reducer (a lost ack on any order freezes the lot); the
// guards around it (a flat lot's buy, a sell) pass and must keep passing.

/// The held lot of `lot_with_working_rung` after the rung's ack was lost.
fn lot_with_unknown_rung() -> Transition<PositionState, PositionIntent> {
    step(
        &lot_with_working_rung(),
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: Some(order("o-C1")),
        },
    )
    .expect("lost ack")
}

#[test]
fn sb50_a_lost_ack_on_a_held_lots_buy_keeps_it_open() {
    let before = lot_with_working_rung();
    let lost = lot_with_unknown_rung();
    assert!(lost.intents.is_empty(), "a lost ack sends nothing");
    assert_eq!(
        lost.next.phase(),
        PositionPhase::Open,
        "100 shares stay protectable"
    );
    assert_eq!(
        lost.next.qty(),
        shares(OPEN_QTY),
        "the confirmed shares only"
    );
    assert_eq!(
        lost.next.reservation(),
        before.reservation(),
        "the unknown buy's claim stays as it was: neither released nor moved"
    );
}

#[test]
fn sb50_a_lost_ack_on_a_flat_lots_buy_still_freezes() {
    let lost = apply(
        &entering(),
        PositionEvent::LostAck {
            ordering: key(2),
            order_id: Some(order("o-entry")),
        },
    );
    assert_eq!(
        lost.phase(),
        PositionPhase::UnknownRecovery,
        "nothing held to protect"
    );
}

#[test]
fn sb50_a_lost_ack_on_a_sell_or_an_unnamed_order_still_freezes() {
    let breach = step_with(
        &lot(),
        tick(2, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach tick");
    let registered = apply(
        &breach.next,
        submitted(3, "o-protect", OPEN_QTY, Purpose::ProtectiveExit),
    );
    let lost_sell = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(4),
            order_id: Some(order("o-protect")),
        },
    );
    assert_eq!(lost_sell.phase(), PositionPhase::UnknownRecovery);
    let again = step_with(
        &lost_sell,
        tick(5, 9_300),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("tick under an unknown sell");
    assert!(
        sells(&again.intents).is_empty(),
        "no further sell under an unknown sell"
    );

    let unnamed = apply(
        &lot_with_working_rung(),
        PositionEvent::LostAck {
            ordering: key(3),
            order_id: None,
        },
    );
    assert_eq!(unnamed.phase(), PositionPhase::UnknownRecovery);
}

/// Lead 46 review of eb88bf1ff: the rung's answer is lost, then the
/// protective sell's too — the lot freezes. The reconciliation that lifts the
/// freeze answers for the sell and only restates the rung's last figures (the
/// runtime lists every live order): the rung stays unknown and no buy may
/// join it — it may have filled. Only the broker's answer for the rung itself
/// clears it.
#[test]
fn sb50_an_unknown_buy_survives_another_orders_freeze_until_the_broker_answers_for_it() {
    let lost = lot_with_unknown_rung().next;
    let breach = step_with(
        &lost,
        tick(4, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach under an unknown buy")
    .next;
    let registered = apply(
        &breach,
        submitted(5, "o-protect", OPEN_QTY, Purpose::ProtectiveExit),
    );
    let frozen = apply(
        &registered,
        PositionEvent::LostAck {
            ordering: key(6),
            order_id: Some(order("o-protect")),
        },
    );
    assert_eq!(frozen.phase(), PositionPhase::UnknownRecovery);
    assert!(
        frozen.has_unknown_buy(),
        "the freeze keeps the rung unknown"
    );

    let truth = |rung_restated: bool| PositionEvent::Reconciled {
        ordering: key(7),
        broker_truth: BrokerTruth {
            qty: shares(OPEN_QTY),
            avg_price: price(ENTRY),
            orders: vec![
                ReconciledOrder {
                    order_id: order("o-protect"),
                    cumulative_filled: shares(0),
                    remaining: shares(0),
                    cancelled: shares(OPEN_QTY),
                    counted_fill_ids: None,
                    restated: false,
                },
                ReconciledOrder {
                    order_id: order("o-C1"),
                    cumulative_filled: shares(0),
                    remaining: shares(10),
                    cancelled: shares(0),
                    counted_fill_ids: None,
                    restated: rung_restated,
                },
            ],
        },
    };
    let add = PositionEvent::AddRequested {
        ordering: key(8),
        tranche_idx: 0,
        order_id: order("o-C1b"),
        max_qty: None,
    };

    let restated = apply(&frozen, truth(true));
    assert_ne!(restated.phase(), PositionPhase::UnknownRecovery);
    assert!(restated.has_unknown_buy(), "a restatement is not an answer");
    assert_eq!(
        step(&restated, add.clone()).expect_err("no buy beside the unknown rung"),
        PositionError::InvariantViolated(Invariant::UnknownBuyPending)
    );

    let answered = apply(&frozen, truth(false));
    assert!(
        !answered.has_unknown_buy(),
        "the broker answered for the rung"
    );
}

#[test]
fn sb50_an_unknown_buy_lets_the_stop_sell_the_confirmed_shares() {
    let lost = lot_with_unknown_rung().next;
    let breach = step_with(
        &lost,
        tick(4, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach under an unknown buy");
    assert_eq!(breach.reason, ReasonCode::ProtectiveExit);
    assert_eq!(
        sells(&breach.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)],
        "the confirmed 100, never the unknown rung's 10"
    );
}

#[test]
fn sb50_an_unknown_buy_lets_a_human_protective_exit_through() {
    let lost = lot_with_unknown_rung().next;
    let exit = step(
        &lost,
        PositionEvent::ExitRequested {
            ordering: key(4),
            reason: ExitReason::Protective,
        },
    )
    .expect("human protective exit under an unknown buy");
    assert_eq!(
        sells(&exit.intents),
        vec![(Purpose::ProtectiveExit, OPEN_QTY)]
    );
}

#[test]
fn sb50_a_late_fill_of_the_unknown_buy_is_protected_on_the_next_breach() {
    let lost = lot_with_unknown_rung().next;
    let breach = step_with(
        &lost,
        tick(4, 9_400),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("breach");
    let registered = apply(
        &breach.next,
        submitted(5, "o-protect", OPEN_QTY, Purpose::ProtectiveExit),
    );
    let flat = apply(
        &registered,
        sold(6, "f-protect", "o-protect", OPEN_QTY, None),
    );
    assert_eq!(flat.qty(), shares(0));
    // The rung the ack was lost for turns out to have filled.
    let late = apply(
        &flat,
        PositionEvent::Fill {
            ordering: key(7),
            fill_id: fill("f-C1"),
            order_id: order("o-C1"),
            side: Side::Buy,
            qty: shares(10),
            price: price(9_800),
        },
    );
    assert_eq!(late.qty(), shares(10));
    let again = step_with(
        &late,
        tick(8, 9_300),
        &policy(LadderStage::InitialRisk, None),
    )
    .expect("next breach");
    assert_eq!(sells(&again.intents), vec![(Purpose::ProtectiveExit, 10)]);
}

#[test]
fn sb50_the_unknown_buy_is_on_the_wire_only_while_it_exists() {
    let held = lot_with_working_rung();
    let doc = serde_json::to_value(&held).expect("serialize");
    assert!(
        doc.get("unknown_buys").is_none(),
        "a lot without an unknown buy keeps its bytes (replay digests unchanged)"
    );
    let lost = lot_with_unknown_rung().next;
    let doc = serde_json::to_value(&lost).expect("serialize");
    assert_eq!(doc["unknown_buys"], json!(["o-C1"]));
    assert_eq!(roundtrip(&lost), lost);
}

#[test]
fn sb50_a_restored_unknown_buy_that_is_not_the_lots_buy_is_refused() {
    let message = refuse(&lot_with_working_rung(), |doc| {
        doc["unknown_buys"] = json!(["o-someone-else"]);
    });
    assert!(
        message.starts_with("corrupt position state:") && message.contains("unknown buy"),
        "{message}"
    );
}
