//! Order FSM goldens (`STRATEGY.md` §14, `IMP-40` §9/§11/§12/§13/§19).
//!
//! The rows of `IMP-40` §19 that belong to the pure layer are one test each:
//! normal full fill, partial + cancel, lost ack + reconcile, duplicate fill,
//! restart of a pending order, and kill while a BUY is resting. The §12 broker
//! error table and the `IMP-CODE-RULES` §7 idempotency table are pinned
//! exhaustively rather than by example, because their value is in the rows
//! nobody thinks to write by hand.

use stock_domain::execution::OrderState;
use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_execution::broker_error::{
    BROKER_ERROR_TAXONOMY_VERSION, BrokerAction, BrokerErrorClass, BrokerErrorTaxonomyIdentity,
    RetryPolicy, current_broker_error_taxonomy_identity, next_action,
};
use stock_execution::error::ExecutionError;
use stock_execution::idempotency::{IdempotencyDisposition, IdempotencyKey};
use stock_execution::order::{
    ExecutionEffect, ExecutionReason, OrderEvent, OrderIntent, OrderKind, OrderRecord, PackagePin,
    ScenarioPin, TimeInForce, Transition, reduce_order,
};
use stock_position::{FillId, OrderId, Side};

const PRICE_SCALE: u8 = 2;
const PACKAGE_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

// ── fixtures ─────────────────────────────────────────────────────────────────

fn price(raw: i64) -> Price {
    Price::new(raw, PRICE_SCALE).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn money(raw: i64) -> Money {
    Money::new(raw, PRICE_SCALE).expect("money")
}

fn instrument() -> InstrumentId {
    InstrumentId::new("KRX:005930").expect("instrument")
}

fn key() -> IdempotencyKey {
    IdempotencyKey::derive("KR-ACCT-1", &instrument(), "INT-0001", 7).expect("key")
}

fn limit_intent(qty: i64) -> OrderIntent {
    OrderIntent::new(
        "INT-0001",
        key(),
        "KR-ACCT-1",
        instrument(),
        Side::Buy,
        OrderKind::Limit,
        TimeInForce::Day,
        shares(qty),
        Some(price(10_000)),
        3,
        ScenarioPin::new("SC-1", 2).expect("scenario pin"),
        PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
        "DEC-1",
    )
    .expect("intent")
}

fn fresh(qty: i64) -> OrderRecord {
    OrderRecord::new(limit_intent(qty)).expect("record")
}

fn step(record: &OrderRecord, event: OrderEvent) -> Transition<OrderRecord, ExecutionEffect> {
    reduce_order(record, &event).expect("legal transition")
}

/// `INTENT -> PREFLIGHT -> SUBMITTED -> ACK` with the broker order id assigned.
fn resting(qty: i64) -> OrderRecord {
    let record = fresh(qty);
    let record = step(&record, OrderEvent::PreflightPassed).next;
    let record = step(
        &record,
        OrderEvent::Submitted {
            order_id: OrderId::new("BRK-1").expect("order id"),
        },
    )
    .next;
    step(&record, OrderEvent::Ack).next
}

fn fill(id: &str, qty: i64, raw_price: i64) -> OrderEvent {
    OrderEvent::Fill {
        fill_id: FillId::new(id).expect("fill id"),
        qty: shares(qty),
        price: price(raw_price),
        fee: money(15),
    }
}

// ── happy path ───────────────────────────────────────────────────────────────

/// `IMP-40` §19 "normal entry / full fill": the whole quantity fills and the
/// order seals at `FILLED` with nothing left reserved.
#[test]
fn full_fill_walks_intent_to_filled() {
    let record = resting(100);
    assert_eq!(record.state(), OrderState::Ack);
    assert_eq!(record.remaining(), shares(100));

    let transition = step(&record, fill("F-1", 100, 10_000));

    assert_eq!(transition.reason, ExecutionReason::FillApplied);
    assert_eq!(transition.next.state(), OrderState::Filled);
    assert_eq!(transition.next.cumulative_filled(), shares(100));
    assert_eq!(transition.next.remaining(), shares(0));
    assert_eq!(transition.next.cancelled(), shares(0));
    assert_eq!(transition.next.filled_notional(), Some(money(1_000_000)));
    assert_eq!(transition.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(
        transition.effects,
        vec![ExecutionEffect::SettleFill {
            fill_id: FillId::new("F-1").expect("fill id"),
            qty: shares(100),
            price: price(10_000),
            fee: money(15),
        }]
    );
    // A completed order releases nothing: every share was spent, not freed.
    assert!(
        !transition
            .effects
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::ReleaseReservation { .. }))
    );
}

/// Every committed transition bumps the revision exactly once.
#[test]
fn revision_counts_committed_transitions() {
    let record = fresh(100);
    assert_eq!(record.revision(), 0);
    let record = step(&record, OrderEvent::PreflightPassed).next;
    assert_eq!(record.revision(), 1);
    let record = step(
        &record,
        OrderEvent::Submitted {
            order_id: OrderId::new("BRK-1").expect("order id"),
        },
    )
    .next;
    assert_eq!(record.revision(), 2);
    let record = step(&record, OrderEvent::Ack).next;
    assert_eq!(record.revision(), 3);
}

// ── partial fill and cancel (IMP-40 §13) ─────────────────────────────────────

/// The §13 worked example, exactly: 100 ordered, 40 filled, cancel *requested*
/// releases nothing, cancel *acknowledged* releases 60.
#[test]
fn partial_fill_then_cancel_releases_only_on_ack() {
    let record = resting(100);

    let filled = step(&record, fill("F-1", 40, 10_000));
    assert_eq!(filled.reason, ExecutionReason::PartialFillApplied);
    assert_eq!(filled.next.state(), OrderState::Partial);
    assert_eq!(filled.next.cumulative_filled(), shares(40));
    assert_eq!(filled.next.remaining(), shares(60));

    let requested = step(&filled.next, OrderEvent::CancelRequested);
    assert_eq!(requested.reason, ExecutionReason::CancelRequested);
    assert_eq!(requested.next.state(), OrderState::PendingCancel);
    assert_eq!(requested.next.remaining(), shares(60));
    assert_eq!(requested.next.cancelled(), shares(0));
    assert!(
        requested.effects.is_empty(),
        "a cancel request must release nothing (IMP-40 §13)"
    );

    let acked = step(
        &requested.next,
        OrderEvent::CancelAck {
            cancelled_qty: shares(60),
        },
    );
    assert_eq!(acked.reason, ExecutionReason::CancelReleased);
    assert_eq!(acked.next.state(), OrderState::Cancelled);
    assert_eq!(acked.next.cumulative_filled(), shares(40));
    assert_eq!(acked.next.remaining(), shares(0));
    assert_eq!(acked.next.cancelled(), shares(60));
    assert_eq!(
        acked.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(60) }]
    );
}

/// `IMP-40` §19 "kill while resting BUY": the kill requests a cancel, and the
/// reservation stays held until the broker answers.
#[test]
fn kill_while_resting_buy_holds_the_reservation_until_ack() {
    let record = resting(100);

    let requested = step(&record, OrderEvent::CancelRequested);
    assert_eq!(requested.next.state(), OrderState::PendingCancel);
    assert_eq!(requested.next.remaining(), shares(100));
    assert!(requested.effects.is_empty());

    let acked = step(
        &requested.next,
        OrderEvent::CancelAck {
            cancelled_qty: shares(100),
        },
    );
    assert_eq!(acked.next.state(), OrderState::Cancelled);
    assert_eq!(
        acked.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(100) }]
    );
}

/// A broker that acknowledges a cancel for a quantity other than the remainder
/// is a divergence, not a number to adopt.
#[test]
fn cancel_ack_must_cover_exactly_the_remainder() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let pending = step(&record, OrderEvent::CancelRequested).next;

    assert_eq!(
        reduce_order(
            &pending,
            &OrderEvent::CancelAck {
                cancelled_qty: shares(50)
            }
        )
        .expect_err("mismatched cancel"),
        ExecutionError::Conservation(
            "an acknowledged cancel must cover exactly the order's remainder"
        )
    );
}

/// A fill that lands while the cancel is in flight keeps the cancel intent.
#[test]
fn fill_during_pending_cancel_keeps_the_cancel_intent() {
    let pending = step(&resting(100), OrderEvent::CancelRequested).next;
    let filled = step(&pending, fill("F-1", 40, 10_000));

    assert_eq!(filled.next.state(), OrderState::PendingCancel);
    assert_eq!(filled.next.cumulative_filled(), shares(40));
    assert_eq!(filled.next.remaining(), shares(60));

    // The order can still fill in full before the cancel lands.
    let rest = step(&filled.next, fill("F-2", 60, 10_050));
    assert_eq!(rest.next.state(), OrderState::Filled);
    assert_eq!(rest.next.remaining(), shares(0));
}

/// A refused cancel returns the order to where it was working from.
#[test]
fn cancel_rejected_returns_to_ack_when_nothing_filled() {
    let pending = step(&resting(100), OrderEvent::CancelRequested).next;
    let refused = step(&pending, OrderEvent::CancelRejected);

    assert_eq!(refused.reason, ExecutionReason::CancelRefused);
    assert_eq!(refused.next.state(), OrderState::Ack);
    assert_eq!(refused.next.remaining(), shares(100));
    assert!(refused.effects.is_empty());
}

#[test]
fn cancel_rejected_returns_to_partial_when_something_filled() {
    let partial = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let pending = step(&partial, OrderEvent::CancelRequested).next;
    let refused = step(&pending, OrderEvent::CancelRejected);

    assert_eq!(refused.next.state(), OrderState::Partial);
    assert_eq!(refused.next.cumulative_filled(), shares(40));
    assert_eq!(refused.next.remaining(), shares(60));
}

/// A second cancel request while one is already in flight has no edge.
#[test]
fn second_cancel_request_is_refused() {
    let pending = step(&resting(100), OrderEvent::CancelRequested).next;

    assert_eq!(
        reduce_order(&pending, &OrderEvent::CancelRequested).expect_err("double cancel"),
        ExecutionError::illegal(OrderState::PendingCancel, OrderState::PendingCancel)
    );
}

// ── conservation ─────────────────────────────────────────────────────────────

/// A fill larger than the order's own remainder is a divergence. Shares are
/// never invented to make a broker message fit.
#[test]
fn overfill_is_refused() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;

    assert_eq!(
        reduce_order(&record, &fill("F-2", 61, 10_000)).expect_err("overfill"),
        ExecutionError::Conservation("a fill may not exceed the order's own remainder")
    );
    // The refusal left the record untouched.
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.remaining(), shares(60));
}

/// `IMP-CODE-RULES` §11 "duplicate_fill_is_idempotent": a replayed fill id moves
/// nothing at all — not the state, not a quantity, not the revision.
#[test]
fn duplicate_fill_changes_nothing() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let replay = step(&record, fill("F-1", 40, 10_000));

    assert_eq!(replay.reason, ExecutionReason::DuplicateFillIgnored);
    assert_eq!(replay.next, record);
    assert_eq!(replay.next.revision(), record.revision());
    assert!(replay.effects.is_empty());
}

/// Replaying the fill that sealed an order reproduces the sealed order rather
/// than erroring — that is what makes a restart's re-read of the broker tape
/// safe.
#[test]
fn duplicate_fill_on_a_sealed_order_is_still_quiet() {
    let record = step(&resting(100), fill("F-1", 100, 10_000)).next;
    assert_eq!(record.state(), OrderState::Filled);

    let replay = step(&record, fill("F-1", 100, 10_000));
    assert_eq!(replay.next, record);
}

/// A fill with a non-positive quantity or price is refused before any
/// arithmetic happens.
#[test]
fn malformed_fill_is_refused() {
    let record = resting(100);

    assert_eq!(
        reduce_order(&record, &fill("F-1", 0, 10_000)).expect_err("zero qty"),
        ExecutionError::invalid_field("fill.qty", "must be greater than zero")
    );
    assert_eq!(
        reduce_order(&record, &fill("F-1", 10, 0)).expect_err("zero price"),
        ExecutionError::invalid_field("fill.price", "must be greater than zero")
    );
    assert_eq!(
        reduce_order(
            &record,
            &OrderEvent::Fill {
                fill_id: FillId::new("F-1").expect("fill id"),
                qty: shares(10),
                price: price(10_000),
                fee: money(-1),
            }
        )
        .expect_err("negative fee"),
        ExecutionError::invalid_field("fill.fee", "must not be negative")
    );
}

// ── VWAP ─────────────────────────────────────────────────────────────────────

/// The average is the exact integer notional divided by the filled quantity,
/// rounded **up** — the `ceil_div` convention `stock_position`'s lot average
/// uses, not the legacy Python `f64` running mean.
#[test]
fn vwap_is_the_exact_notional_rounded_up() {
    let record = resting(100);
    let first = step(&record, fill("F-1", 40, 10_000));
    assert_eq!(first.next.filled_notional(), Some(money(400_000)));
    assert_eq!(first.next.avg_fill_price(), Some(price(10_000)));

    let second = step(&first.next, fill("F-2", 60, 10_050));
    // 40 x 10_000 + 60 x 10_050 = 1_003_000; 1_003_000 / 100 = 10_030 exactly.
    assert_eq!(second.next.filled_notional(), Some(money(1_003_000)));
    assert_eq!(second.next.avg_fill_price(), Some(price(10_030)));
}

/// A quotient that does not divide evenly rounds up, never down.
#[test]
fn vwap_rounds_up_on_an_inexact_quotient() {
    let record = resting(7);
    let first = step(&record, fill("F-1", 3, 10_100));
    let second = step(&first.next, fill("F-2", 4, 10_000));

    // 3 x 10_100 + 4 x 10_000 = 70_300; 70_300 / 7 = 10_042.857..., ceil = 10_043.
    assert_eq!(second.next.filled_notional(), Some(money(70_300)));
    assert_eq!(second.next.avg_fill_price(), Some(price(10_043)));
}

// ── rejection ────────────────────────────────────────────────────────────────

/// A preflight denial never reaches the broker, so the whole reservation goes
/// back.
#[test]
fn preflight_denied_releases_the_whole_reservation() {
    let record = fresh(100);
    let denied = step(
        &record,
        OrderEvent::PreflightDenied {
            reason: "BUYING_POWER".to_string(),
        },
    );

    assert_eq!(denied.reason, ExecutionReason::PreflightDenied);
    assert_eq!(denied.next.state(), OrderState::Rejected);
    assert_eq!(denied.next.remaining(), shares(0));
    assert_eq!(denied.next.cancelled(), shares(100));
    assert_eq!(
        denied.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(100) }]
    );
}

/// A broker rejection of a working order releases its remainder.
#[test]
fn broker_rejection_releases_the_remainder() {
    let rejected = step(
        &resting(100),
        OrderEvent::Rejected {
            reason: "ODD_LOT".to_string(),
        },
    );
    assert_eq!(rejected.next.state(), OrderState::Rejected);
    assert_eq!(
        rejected.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(100) }]
    );
}

/// `OrderState` has no `PARTIAL -> REJECTED` edge: an order that has filled
/// cannot also have been rejected.
#[test]
fn a_partially_filled_order_cannot_be_rejected() {
    let partial = step(&resting(100), fill("F-1", 40, 10_000)).next;

    assert_eq!(
        reduce_order(
            &partial,
            &OrderEvent::Rejected {
                reason: "LATE".to_string()
            }
        )
        .expect_err("reject after fill"),
        ExecutionError::illegal(OrderState::Partial, OrderState::Rejected)
    );
}

// ── order id ─────────────────────────────────────────────────────────────────

/// The broker order id is written once. `STRATEGY.md` §14 attributes fills by
/// order id, so re-pointing it would silently re-attribute every fill.
#[test]
fn order_id_is_never_reassigned() {
    let record = step(&fresh(100), OrderEvent::PreflightPassed).next;
    let submitted = step(
        &record,
        OrderEvent::Submitted {
            order_id: OrderId::new("BRK-1").expect("order id"),
        },
    )
    .next;
    assert_eq!(
        submitted.order_id(),
        Some(&OrderId::new("BRK-1").expect("order id"))
    );

    let unknown = step(
        &submitted,
        OrderEvent::Unknown {
            reason: "TIMEOUT".to_string(),
        },
    )
    .next;
    let err = reduce_order(
        &unknown,
        &OrderEvent::ReconcileResolved {
            observed: OrderState::Ack,
            order_id: Some(OrderId::new("BRK-2").expect("order id")),
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .expect_err("reassignment");
    assert!(matches!(err, ExecutionError::Refused(_)), "got {err:?}");
}

// ── unknown recovery (IMP-40 §11) ────────────────────────────────────────────

/// A lost ack freezes the order. Nothing is released: the order may be resting
/// at the broker right now.
#[test]
fn lost_ack_moves_to_unknown_recovery_without_releasing() {
    let record = resting(100);
    let unknown = step(
        &record,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    );

    assert_eq!(unknown.reason, ExecutionReason::AwaitingReconcile);
    assert_eq!(unknown.next.state(), OrderState::UnknownRecovery);
    assert_eq!(unknown.next.remaining(), shares(100));
    assert_eq!(unknown.next.cancelled(), shares(0));
    assert_eq!(
        unknown.effects,
        vec![ExecutionEffect::RequestReconcile {
            reason: "LOST_ACK".to_string()
        }]
    );
}

fn unknown_after_partial() -> OrderRecord {
    let partial = step(&resting(100), fill("F-1", 40, 10_000)).next;
    step(
        &partial,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next
}

/// Reconciliation that agrees with the local tape changes only the state.
#[test]
fn reconcile_resolves_unknown_to_partial() {
    let unknown = unknown_after_partial();
    let resolved = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: None,
            cumulative_filled: shares(40),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    );

    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(resolved.next.state(), OrderState::Partial);
    assert_eq!(resolved.next.cumulative_filled(), shares(40));
    assert_eq!(resolved.next.remaining(), shares(60));
    assert_eq!(resolved.next.avg_fill_price(), Some(price(10_000)));
    assert!(resolved.effects.is_empty());
}

/// Broker truth says nothing filled and the order is resting.
#[test]
fn reconcile_resolves_unknown_to_ack() {
    let unknown = step(
        &resting(100),
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let resolved = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Ack,
            order_id: None,
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    );

    assert_eq!(resolved.next.state(), OrderState::Ack);
    assert_eq!(resolved.next.remaining(), shares(100));
    assert!(resolved.effects.is_empty());
}

/// Broker truth says the order filled in full while we were blind. The extra 60
/// shares are real and are applied, flagged as unattributed.
#[test]
fn reconcile_resolves_unknown_to_filled_with_unattributed_shares() {
    let unknown = unknown_after_partial();
    let resolved = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(10_030)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    );

    assert_eq!(resolved.next.state(), OrderState::Filled);
    assert_eq!(resolved.next.cumulative_filled(), shares(100));
    assert_eq!(resolved.next.remaining(), shares(0));
    assert_eq!(resolved.next.avg_fill_price(), Some(price(10_030)));
    assert_eq!(resolved.next.filled_notional(), Some(money(1_003_000)));
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(60) }]
    );
}

/// Unattributed shares with no broker average leave the cost UNKNOWN rather
/// than showing the stale average as if it were still true.
#[test]
fn unattributed_shares_without_an_average_clear_the_cost() {
    let unknown = unknown_after_partial();
    let resolved = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    );

    assert_eq!(resolved.next.avg_fill_price(), None);
    assert_eq!(resolved.next.filled_notional(), None);
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(60) }]
    );
}

/// Broker truth says the order was cancelled: the dead remainder is released
/// now, and only now.
#[test]
fn reconcile_resolves_unknown_to_cancelled_and_releases() {
    let unknown = unknown_after_partial();
    let resolved = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Cancelled,
            order_id: None,
            cumulative_filled: shares(40),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    );

    assert_eq!(resolved.next.state(), OrderState::Cancelled);
    assert_eq!(resolved.next.cancelled(), shares(60));
    assert_eq!(resolved.next.remaining(), shares(0));
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(60) }]
    );
}

/// Fills do not disappear. A broker report below the local cumulative is a
/// divergence, not a correction.
#[test]
fn reconcile_may_not_unfill() {
    let unknown = unknown_after_partial();

    assert_eq!(
        reduce_order(
            &unknown,
            &OrderEvent::ReconcileResolved {
                observed: OrderState::Ack,
                order_id: None,
                cumulative_filled: shares(0),
                avg_fill_price: None,
                observed_cancelled: None,
                counted_fill_ids: None,
            }
        )
        .expect_err("un-fill"),
        ExecutionError::Conservation("reconciliation may not un-fill shares that already filled")
    );
}

/// A reported state and a reported quantity that contradict each other are
/// refused rather than reconciled to whichever one is convenient.
#[test]
fn reconcile_refuses_a_state_that_contradicts_the_quantity() {
    let unknown = unknown_after_partial();

    assert_eq!(
        reduce_order(
            &unknown,
            &OrderEvent::ReconcileResolved {
                observed: OrderState::Filled,
                order_id: None,
                cumulative_filled: shares(40),
                avg_fill_price: None,
                observed_cancelled: None,
                counted_fill_ids: None,
            }
        )
        .expect_err("filled but short"),
        ExecutionError::Conservation("reconciled state and cumulative filled quantity disagree")
    );
}

/// `IMP-40` Acceptance "UnknownRecovery blind retry 0": from
/// `UNKNOWN_RECOVERY`, every event except reconciliation is refused, and no
/// reconciliation outcome is `SUBMITTED`.
#[test]
fn unknown_recovery_is_left_only_by_reconciliation() {
    let unknown = unknown_after_partial();

    let non_reconcile = [
        OrderEvent::PreflightPassed,
        OrderEvent::PreflightDenied {
            reason: "X".to_string(),
        },
        OrderEvent::Submitted {
            order_id: OrderId::new("BRK-9").expect("order id"),
        },
        OrderEvent::Ack,
        fill("F-9", 10, 10_000),
        OrderEvent::CancelRequested,
        OrderEvent::CancelAck {
            cancelled_qty: shares(60),
        },
        OrderEvent::CancelRejected,
        OrderEvent::Rejected {
            reason: "X".to_string(),
        },
        OrderEvent::Unknown {
            reason: "X".to_string(),
        },
    ];
    for event in &non_reconcile {
        let err = reduce_order(&unknown, event).expect_err("must be refused");
        assert!(
            matches!(
                err,
                ExecutionError::Refused(_) | ExecutionError::IllegalTransition { .. }
            ),
            "{event:?} produced {err:?}"
        );
    }

    for observed in OrderState::ALL {
        let outcome = reduce_order(
            &unknown,
            &OrderEvent::ReconcileResolved {
                observed,
                order_id: None,
                cumulative_filled: shares(40),
                avg_fill_price: None,
                observed_cancelled: None,
                counted_fill_ids: None,
            },
        );
        if let Ok(transition) = outcome {
            assert_ne!(
                transition.next.state(),
                OrderState::Submitted,
                "reconciliation re-fired the order"
            );
        }
    }
}

/// The edge itself does not exist: only `PREFLIGHT` may reach `SUBMITTED`.
#[test]
fn only_preflight_reaches_submitted() {
    for from in OrderState::ALL {
        assert_eq!(
            from.can_transition(OrderState::Submitted),
            from == OrderState::Preflight,
            "{from} -> SUBMITTED"
        );
    }
}

// ── terminal ─────────────────────────────────────────────────────────────────

/// A sealed order accepts no new event.
#[test]
fn terminal_orders_refuse_every_event() {
    let filled = step(&resting(100), fill("F-1", 100, 10_000)).next;
    let cancelled = step(
        &step(&resting(100), OrderEvent::CancelRequested).next,
        OrderEvent::CancelAck {
            cancelled_qty: shares(100),
        },
    )
    .next;
    let rejected = step(
        &fresh(100),
        OrderEvent::PreflightDenied {
            reason: "X".to_string(),
        },
    )
    .next;

    let events = [
        OrderEvent::PreflightPassed,
        OrderEvent::Submitted {
            order_id: OrderId::new("BRK-9").expect("order id"),
        },
        OrderEvent::Ack,
        fill("F-NEW", 1, 10_000),
        OrderEvent::CancelRequested,
        OrderEvent::CancelAck {
            cancelled_qty: shares(0),
        },
        OrderEvent::CancelRejected,
        OrderEvent::Rejected {
            reason: "X".to_string(),
        },
        OrderEvent::Unknown {
            reason: "X".to_string(),
        },
        OrderEvent::ReconcileResolved {
            observed: OrderState::Ack,
            order_id: None,
            cumulative_filled: shares(0),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    ];

    for record in [&filled, &cancelled, &rejected] {
        assert!(record.state().is_terminal());
        for event in &events {
            let err = reduce_order(record, event).expect_err("terminal refuses");
            assert!(
                matches!(err, ExecutionError::IllegalTransition { .. }),
                "{:?} + {event:?} produced {err:?}",
                record.state()
            );
        }
    }
}

// ── restart (serde) ──────────────────────────────────────────────────────────

/// `IMP-CODE-RULES` §11 "restart_replay_equals_continuous_run": a pending order
/// persisted and read back produces the same result from the same event.
#[test]
fn restart_replay_equals_continuous_run() {
    let pending = step(&resting(100), fill("F-1", 40, 10_000)).next;

    let json = serde_json::to_string(&pending).expect("serialize");
    let reloaded: OrderRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(reloaded, pending);

    let continuous = step(&pending, fill("F-2", 60, 10_050));
    let after_restart = step(&reloaded, fill("F-2", 60, 10_050));
    assert_eq!(after_restart.next, continuous.next);
    assert_eq!(after_restart.effects, continuous.effects);
    assert_eq!(after_restart.reason, continuous.reason);
}

/// Every record read back from storage goes through the invariant check.
/// Deleting that call is the negative control for this file.
#[test]
fn wire_refuses_a_record_that_does_not_balance() {
    let pending = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&pending).expect("serialize");
    // 40 filled + 50 remaining + 0 cancelled != 100 submitted.
    let tampered = json.replace(
        "\"remaining\":{\"raw\":60,\"scale\":0}",
        "\"remaining\":{\"raw\":50,\"scale\":0}",
    );
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("unbalanced");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

/// A terminal state cannot carry a working remainder.
#[test]
fn wire_refuses_a_terminal_record_with_a_remainder() {
    let pending = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&pending)
        .expect("serialize")
        .replace("\"PARTIAL\"", "\"FILLED\"");

    let err = serde_json::from_str::<OrderRecord>(&json).expect_err("terminal with remainder");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

/// An unknown field is refused rather than silently dropped.
#[test]
fn wire_refuses_an_unknown_field() {
    let pending = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&pending)
        .expect("serialize")
        .replacen('{', "{\"shadow_qty\":7,", 1);

    let err = serde_json::from_str::<OrderRecord>(&json).expect_err("unknown field");
    assert!(err.to_string().contains("shadow_qty"), "got {err}");
}

/// A working order without its broker order id cannot be attributed, so it
/// cannot be loaded.
#[test]
fn wire_refuses_a_working_order_without_an_order_id() {
    let pending = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&pending)
        .expect("serialize")
        .replace("\"order_id\":\"BRK-1\"", "\"order_id\":null");

    let err = serde_json::from_str::<OrderRecord>(&json).expect_err("no order id");
    assert!(err.to_string().contains("order_id"), "got {err}");
}

/// An order whose stored quantity disagrees with its own intent is refused.
#[test]
fn wire_refuses_a_submitted_quantity_that_left_the_intent_behind() {
    let pending = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&pending).expect("serialize").replace(
        "\"submitted_qty\":{\"raw\":100,\"scale\":0}",
        "\"submitted_qty\":{\"raw\":140,\"scale\":0}",
    );

    let err = serde_json::from_str::<OrderRecord>(&json).expect_err("qty drift");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

// ── intent validation (IMP-40 §9) ────────────────────────────────────────────

#[test]
fn a_limit_order_requires_a_positive_limit_price() {
    let attempt = |limit: Option<Price>| {
        OrderIntent::new(
            "INT-1",
            key(),
            "ACCT",
            instrument(),
            Side::Buy,
            OrderKind::Limit,
            TimeInForce::Day,
            shares(10),
            limit,
            0,
            ScenarioPin::new("SC-1", 1).expect("scenario pin"),
            PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
            "DEC-1",
        )
    };
    assert_eq!(
        attempt(None).expect_err("no limit"),
        ExecutionError::invalid_field(
            "order_intent.limit_price",
            "a LIMIT order requires a limit price"
        )
    );
    assert_eq!(
        attempt(Some(price(0))).expect_err("zero limit"),
        ExecutionError::invalid_field(
            "order_intent.limit_price",
            "a limit price must be greater than zero"
        )
    );
    assert!(attempt(Some(price(10_000))).is_ok());
}

#[test]
fn a_market_order_refuses_a_limit_price() {
    let err = OrderIntent::new(
        "INT-1",
        key(),
        "ACCT",
        instrument(),
        Side::Buy,
        OrderKind::Market,
        TimeInForce::Ioc,
        shares(10),
        Some(price(10_000)),
        0,
        ScenarioPin::new("SC-1", 1).expect("scenario pin"),
        PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
        "DEC-1",
    )
    .expect_err("market with limit");
    assert_eq!(
        err,
        ExecutionError::invalid_field(
            "order_intent.limit_price",
            "a MARKET order must not carry a limit price"
        )
    );
}

#[test]
fn an_intent_refuses_blank_ids_and_a_non_positive_quantity() {
    let build = |intent_id: &str, qty: i64| {
        OrderIntent::new(
            intent_id,
            key(),
            "ACCT",
            instrument(),
            Side::Buy,
            OrderKind::Market,
            TimeInForce::Day,
            shares(qty),
            None,
            0,
            ScenarioPin::new("SC-1", 1).expect("scenario pin"),
            PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
            "DEC-1",
        )
    };
    assert_eq!(
        build("   ", 10).expect_err("blank intent id"),
        ExecutionError::invalid_field("order_intent.intent_id", "must not be blank")
    );
    assert_eq!(
        build("INT-1", 0).expect_err("zero qty"),
        ExecutionError::invalid_field("order_intent.qty", "must be greater than zero")
    );
    assert!(ScenarioPin::new("  ", 1).is_err());
    assert!(PackagePin::new("PKG-1", "not-a-hash").is_err());
}

// ── idempotency (IMP-CODE-RULES §7) ──────────────────────────────────────────

/// The digest is pinned to a literal. It must survive a restart, a rebuild and
/// a platform change, so a change here is a contract change.
#[test]
fn idempotency_key_is_a_pinned_digest() {
    assert_eq!(
        key().as_str(),
        "7a798867e2c3e624e2b652026e8a6f463c6924e4622bc5b1781491e66e341d3a"
    );
    // Same inputs, same key — the guarantee a restart depends on.
    assert_eq!(
        key(),
        IdempotencyKey::derive("KR-ACCT-1", &instrument(), "INT-0001", 7).expect("key")
    );
}

/// Moving any single input moves the key.
#[test]
fn idempotency_key_moves_with_every_field() {
    let other_instrument = InstrumentId::new("KRX:000660").expect("instrument");
    let variants = [
        IdempotencyKey::derive("KR-ACCT-2", &instrument(), "INT-0001", 7).expect("key"),
        IdempotencyKey::derive("KR-ACCT-1", &other_instrument, "INT-0001", 7).expect("key"),
        IdempotencyKey::derive("KR-ACCT-1", &instrument(), "INT-0002", 7).expect("key"),
        IdempotencyKey::derive("KR-ACCT-1", &instrument(), "INT-0001", 8).expect("key"),
    ];
    for variant in &variants {
        assert_ne!(*variant, key());
    }
    // And they are all different from each other.
    for (index, left) in variants.iter().enumerate() {
        for right in &variants[index + 1..] {
            assert_ne!(left, right);
        }
    }
}

/// The length prefix is what stops a field from impersonating the next one:
/// `("ab", "c")` and `("a", "bc")` would collide under plain concatenation.
#[test]
fn idempotency_framing_defeats_separator_injection() {
    let left =
        IdempotencyKey::derive("ab", &InstrumentId::new("c").expect("i"), "X", 1).expect("key");
    let right =
        IdempotencyKey::derive("a", &InstrumentId::new("bc").expect("i"), "X", 1).expect("key");
    assert_ne!(left, right);

    let colon =
        IdempotencyKey::derive("a:b", &InstrumentId::new("c").expect("i"), "X", 1).expect("key");
    let newline =
        IdempotencyKey::derive("a\nb", &InstrumentId::new("c").expect("i"), "X", 1).expect("key");
    assert_ne!(colon, newline);
}

#[test]
fn idempotency_key_refuses_blank_inputs_and_malformed_hex() {
    assert!(IdempotencyKey::derive("", &instrument(), "INT-1", 0).is_err());
    assert!(IdempotencyKey::derive("ACCT", &instrument(), "  ", 0).is_err());
    assert!(IdempotencyKey::parse("ABCD").is_err());
    assert!(IdempotencyKey::parse(key().as_str().to_uppercase()).is_err());
    assert!(IdempotencyKey::parse(key().as_str()).is_ok());
}

/// The §7 table, every state. Nothing outside `FILLED`/`CANCELLED` replays and
/// nothing at all blindly resends.
#[test]
fn idempotency_disposition_covers_every_state() {
    assert_eq!(
        IdempotencyDisposition::for_replay(None),
        IdempotencyDisposition::Fresh
    );

    for state in OrderState::ALL {
        let record = record_in_state(state);
        let disposition = IdempotencyDisposition::for_replay(Some(&record));
        let expected = match state {
            OrderState::Filled | OrderState::Cancelled => "REPLAY",
            OrderState::Rejected => "NEW_REVISION",
            _ => "RECONCILE",
        };
        let actual = match disposition {
            IdempotencyDisposition::Replay { .. } => "REPLAY",
            IdempotencyDisposition::NewRevisionRequired => "NEW_REVISION",
            IdempotencyDisposition::Reconcile => "RECONCILE",
            IdempotencyDisposition::Fresh => "FRESH",
        };
        assert_eq!(actual, expected, "state {state}");
    }
}

/// Builds a record genuinely in `state` by driving the reducer, so the table
/// above is checked against reachable states rather than hand-built structs.
fn record_in_state(state: OrderState) -> OrderRecord {
    match state {
        OrderState::Intent => fresh(100),
        OrderState::Preflight => step(&fresh(100), OrderEvent::PreflightPassed).next,
        OrderState::Submitted => {
            let preflight = step(&fresh(100), OrderEvent::PreflightPassed).next;
            step(
                &preflight,
                OrderEvent::Submitted {
                    order_id: OrderId::new("BRK-1").expect("order id"),
                },
            )
            .next
        }
        OrderState::Ack => resting(100),
        OrderState::Partial => step(&resting(100), fill("F-1", 40, 10_000)).next,
        OrderState::PendingCancel => step(&resting(100), OrderEvent::CancelRequested).next,
        OrderState::Filled => step(&resting(100), fill("F-1", 100, 10_000)).next,
        OrderState::Cancelled => {
            step(
                &step(&resting(100), OrderEvent::CancelRequested).next,
                OrderEvent::CancelAck {
                    cancelled_qty: shares(100),
                },
            )
            .next
        }
        OrderState::Rejected => {
            step(
                &fresh(100),
                OrderEvent::PreflightDenied {
                    reason: "X".to_string(),
                },
            )
            .next
        }
        OrderState::UnknownRecovery => unknown_after_partial(),
    }
}

/// Every one of the eleven states is reachable through the reducer, so the
/// tables above cover the real machine and not a subset of it.
#[test]
fn every_order_state_is_reachable() {
    for state in OrderState::ALL {
        assert_eq!(record_in_state(state).state(), state);
    }
}

// ── broker error table (IMP-40 §12) ──────────────────────────────────────────

/// Fixed independently from the six-class policy table and retry boundaries.
/// A behavior/code/version change must not silently keep the release identity.
#[test]
fn broker_taxonomy_identity_pins_the_closed_policy() {
    assert_eq!(BROKER_ERROR_TAXONOMY_VERSION, 1);
    let identity = current_broker_error_taxonomy_identity().unwrap();
    assert_eq!(
        identity.as_str(),
        "broker-error.v1:sha256:0f796710cbeacf033e6ce56a21889d6a237654af641b4cade405c757a30310ae"
    );
    assert_eq!(identity, current_broker_error_taxonomy_identity().unwrap());
    let json = serde_json::to_string(&identity).unwrap();
    assert_eq!(json, format!("\"{}\"", identity.as_str()));
    assert_eq!(
        serde_json::from_str::<BrokerErrorTaxonomyIdentity>(&json).unwrap(),
        identity
    );
}

/// Neutral parsing rejects malformed identities through both construction paths.
#[test]
fn malformed_broker_taxonomy_identity_cannot_bypass_validation_via_serde() {
    let digest = "a".repeat(64);
    for value in [
        String::new(),
        " \t\n".to_string(),
        "broker-error.v1".to_string(),
        format!("broker-error.v0:sha256:{digest}"),
        format!("broker-error.v01:sha256:{digest}"),
        format!("broker-error.v+1:sha256:{digest}"),
        format!("broker-error.v4294967296:sha256:{digest}"),
        format!("broker-error.v1:sha256:{}", "A".repeat(64)),
        format!("broker-error.v1:sha256:{}", "g".repeat(64)),
        format!("broker-error.v1:sha256:{}", "a".repeat(63)),
        format!("broker-error.v1:sha256:{digest} "),
        format!(" broker-error.v1:sha256:{digest}"),
    ] {
        assert!(
            BrokerErrorTaxonomyIdentity::new(&value).is_err(),
            "{value:?}"
        );
        assert!(
            serde_json::from_value::<BrokerErrorTaxonomyIdentity>(serde_json::Value::String(
                value.clone()
            ))
            .is_err(),
            "{value:?}"
        );
    }

    // Shape validation accepts historical/future identities without declaring
    // support for their policy or silently substituting this kernel's identity.
    for version in [1, 2, u32::MAX] {
        let value = format!("broker-error.v{version}:sha256:{digest}");
        let parsed = BrokerErrorTaxonomyIdentity::new(&value).unwrap();
        assert_eq!(parsed.as_str(), value);
        assert_eq!(
            serde_json::from_value::<BrokerErrorTaxonomyIdentity>(serde_json::Value::String(value))
                .unwrap(),
            parsed
        );
    }
}

/// The codes hashed by the identity must be the codes adapters serialize.
#[test]
fn broker_taxonomy_codes_match_the_closed_wire_vocabulary() {
    let codes = [
        "RETRYABLE_TRANSPORT",
        "RATE_LIMIT",
        "PERMANENT_REJECT",
        "AUTH",
        "MARKET_STATE",
        "AMBIGUOUS_SUBMIT",
    ];
    assert_eq!(BrokerErrorClass::ALL.len(), codes.len());
    for (class, code) in BrokerErrorClass::ALL.into_iter().zip(codes) {
        assert_eq!(class.code(), code);
        let wire = serde_json::to_value(class).unwrap();
        assert_eq!(wire, code);
        assert_eq!(
            serde_json::from_value::<BrokerErrorClass>(wire).unwrap(),
            class
        );
    }
    assert!(serde_json::from_str::<BrokerErrorClass>("\"UNKNOWN\"").is_err());
}

#[test]
fn execution_taxonomy_identity_reaches_release_evidence_without_redefinition() {
    use stock_runtime::release::{ReleaseBundle, ReleaseBundleDraft};

    let identity = current_broker_error_taxonomy_identity().unwrap();
    let digest = "a".repeat(64);
    let wire = serde_json::json!({
        "release_bundle_id": "rb-taxonomy-interop",
        "source": {"git_tree": "b".repeat(40), "git_commit": "a".repeat(40), "dirty": false},
        "rust": {"toolchain": "1.97.1", "cargo_lock_sha256": digest,
            "stock_runtime_sha256": digest, "stock_execd_sha256": digest,
            "stock_surface_sha256": digest},
        "python": {"version": "3.12", "uv_lock_sha256": digest, "stockcore_wheel_sha256": digest},
        "ui": {"pnpm_lock_sha256": digest, "asset_manifest_sha256": digest},
        "schemas": {"semantic_abi_sha256": digest, "strategy_package_schema_sha256": digest,
            "proto_sha256": digest},
        "broker_error_taxonomy_identity": identity,
        "package_set_hash": digest, "config_schema_hash": digest,
        "built_at_ns": 0, "target": "x86_64-pc-windows-msvc"
    });
    let draft: ReleaseBundleDraft = serde_json::from_value(wire).unwrap();
    let release = ReleaseBundle::try_from(draft).unwrap();
    assert_eq!(release.broker_error_taxonomy_identity(), &identity);
    let emitted = serde_json::to_value(&release).unwrap();
    assert_eq!(emitted["broker_error_taxonomy_identity"], identity.as_str());
    let restored =
        ReleaseBundle::try_from(serde_json::from_value::<ReleaseBundleDraft>(emitted).unwrap())
            .unwrap();
    assert_eq!(release.identity(), restored.identity());
}

/// The `class x state` table in full: 6 classes x the 10 `OrderState`
/// variants, with the expectation written from `IMP-40` §12 rather than copied
/// from the implementation.
#[test]
fn broker_error_table_is_exhaustive() {
    let policy = RetryPolicy::new(3).expect("policy");
    let mut rows = 0;

    for class in BrokerErrorClass::ALL {
        for state in OrderState::ALL {
            rows += 1;
            let action = next_action(class, state, 0, &policy);
            let expected = if state.is_terminal() {
                BrokerAction::Escalate
            } else {
                match class {
                    BrokerErrorClass::Auth | BrokerErrorClass::MarketState => {
                        BrokerAction::Escalate
                    }
                    BrokerErrorClass::AmbiguousSubmit => BrokerAction::Reconcile,
                    BrokerErrorClass::PermanentReject => {
                        if state.can_transition(OrderState::Rejected) {
                            BrokerAction::Terminal(OrderState::Rejected)
                        } else {
                            BrokerAction::Reconcile
                        }
                    }
                    BrokerErrorClass::RetryableTransport | BrokerErrorClass::RateLimit => {
                        if state == OrderState::Preflight {
                            BrokerAction::Retry { after_attempt: 0 }
                        } else {
                            BrokerAction::Reconcile
                        }
                    }
                }
            };
            assert_eq!(action, expected, "{class} x {state}");
        }
    }
    assert_eq!(OrderState::ALL.len(), 10);
    assert_eq!(rows, 60);
}

/// `IMP-40` §12: an ambiguous submit reconciles first and never blind-retries,
/// no matter how few attempts have been made.
#[test]
fn ambiguous_submit_never_retries() {
    let policy = RetryPolicy::new(10).expect("policy");
    for state in OrderState::ALL {
        for attempts in 0..3 {
            let action = next_action(BrokerErrorClass::AmbiguousSubmit, state, attempts, &policy);
            assert_ne!(
                action,
                BrokerAction::Retry {
                    after_attempt: attempts
                },
                "{state} after {attempts} attempts"
            );
        }
    }
}

/// A retry is only ever offered before the order could have reached the broker.
#[test]
fn retry_is_offered_only_before_submission() {
    let policy = RetryPolicy::new(3).expect("policy");
    for class in BrokerErrorClass::ALL {
        for state in OrderState::ALL {
            if let BrokerAction::Retry { .. } = next_action(class, state, 0, &policy) {
                assert_eq!(state, OrderState::Preflight, "{class} retried from {state}");
            }
        }
    }
}

/// The retry budget is a bound, not a suggestion; past it the failure goes to a
/// human instead of looping.
#[test]
fn retry_stops_at_the_attempt_bound() {
    let policy = RetryPolicy::new(2).expect("policy");
    assert_eq!(
        next_action(
            BrokerErrorClass::RetryableTransport,
            OrderState::Preflight,
            0,
            &policy
        ),
        BrokerAction::Retry { after_attempt: 0 }
    );
    assert_eq!(
        next_action(
            BrokerErrorClass::RateLimit,
            OrderState::Preflight,
            1,
            &policy
        ),
        BrokerAction::Retry { after_attempt: 1 }
    );
    assert_eq!(
        next_action(
            BrokerErrorClass::RateLimit,
            OrderState::Preflight,
            2,
            &policy
        ),
        BrokerAction::Escalate
    );
    assert!(RetryPolicy::new(0).is_err());
}

// ── P0 (GPT-AUTO-CHECK-0005): a contradictory fill is not a duplicate ────────
//
// IN-0053 ("Event Deduplication Ledger"): identity is stable *facts*, and a
// late revision is not a duplicate. Before this block a resent `fill_id`
// carrying different numbers was answered `DUPLICATE_FILL_IGNORED` and the
// broker's contradiction was discarded (`plan/S8.md` D③ residual, `IMP-40`
// Acceptance "duplicate fill accounting 0").
//
// The rule these goldens pin: same id + any different fact ⇒ nothing moves and
// broker truth is re-established. `stock_execution::fill::FillLedger` is the
// one place that decides it, so `OrderRecord` and `FillAllocator` cannot
// disagree.

/// A fill with an explicit fee, for the conflicts that differ only in the fee.
fn fill_with_fee(id: &str, qty: i64, raw_price: i64, raw_fee: i64) -> OrderEvent {
    OrderEvent::Fill {
        fill_id: FillId::new(id).expect("fill id"),
        qty: shares(qty),
        price: price(raw_price),
        fee: money(raw_fee),
    }
}

/// The record every conflict golden starts from: `F-1` applied as 40 @ 100.00
/// with a 0.15 fee, 60 still working.
fn applied_forty() -> OrderRecord {
    step(&resting(100), fill_with_fee("F-1", 40, 10_000, 15)).next
}

/// Asserts that `event` conflicts with what `record` already holds: the order
/// is pushed to `UNKNOWN_RECOVERY` carrying a reconcile request, and not one
/// number of the ledger moves.
fn assert_conflict(
    record: &OrderRecord,
    event: OrderEvent,
    differs: &str,
) -> Transition<OrderRecord, ExecutionEffect> {
    let transition =
        reduce_order(record, &event).expect("a conflict is a transition, not a refusal");

    assert_eq!(transition.reason, ExecutionReason::AwaitingReconcile);
    assert_eq!(transition.next.state(), OrderState::UnknownRecovery);
    assert_eq!(
        transition.effects,
        vec![ExecutionEffect::RequestReconcile {
            reason: format!("FILL_CONFLICT fill_id=F-1 differs={differs}"),
        }]
    );

    // Nothing the contradictory message said was adopted, and nothing was
    // released: the reservation, the quantities and the cost are exactly as
    // they were.
    assert_eq!(
        transition.next.cumulative_filled(),
        record.cumulative_filled()
    );
    assert_eq!(transition.next.remaining(), record.remaining());
    assert_eq!(transition.next.cancelled(), record.cancelled());
    assert_eq!(transition.next.filled_notional(), record.filled_notional());
    assert_eq!(transition.next.avg_fill_price(), record.avg_fill_price());
    assert_eq!(transition.next.fills(), record.fills());
    assert_eq!(transition.next.revision(), record.revision() + 1);
    transition
}

/// Same id, more shares.
#[test]
fn p0_0005_same_fill_id_with_a_changed_qty_is_a_conflict() {
    let record = applied_forty();
    assert_conflict(&record, fill_with_fee("F-1", 50, 10_000, 15), "qty");
}

/// Same id, a different price.
#[test]
fn p0_0005_same_fill_id_with_a_changed_price_is_a_conflict() {
    let record = applied_forty();
    assert_conflict(&record, fill_with_fee("F-1", 40, 10_050, 15), "price");
}

/// Same id, a different fee. The cheapest fact to get wrong and the one that
/// silently moves realized cost, so it conflicts like any other.
#[test]
fn p0_0005_same_fill_id_with_a_changed_fee_is_a_conflict() {
    let record = applied_forty();
    assert_conflict(&record, fill_with_fee("F-1", 40, 10_000, 99), "fee");
}

/// Same id, the other side.
///
/// `OrderEvent::Fill` carries no side — the order's side comes from its intent
/// — so the only way a side disagreement reaches this ledger is a persisted
/// record whose stored fill says something the intent does not. That record
/// loads (the ledger is well formed on its own) and the next replay of `F-1`
/// is a conflict rather than a quiet no-op.
#[test]
fn p0_0005_same_fill_id_with_a_changed_side_is_a_conflict() {
    let json = serde_json::to_string(&applied_forty()).expect("serialize");
    let flipped = json.replace(
        "\"fill_id\":\"F-1\",\"side\":\"BUY\"",
        "\"fill_id\":\"F-1\",\"side\":\"SELL\"",
    );
    assert_ne!(flipped, json, "fixture did not match the serialized shape");

    let record: OrderRecord = serde_json::from_str(&flipped).expect("deserialize");
    assert_conflict(&record, fill_with_fee("F-1", 40, 10_000, 15), "side");
}

/// The reproduction from `GPT-AUTO-CHECK-0005` §P0, literally: `F-1` applied as
/// 40 @ 100.00 fee 0.15, then the same `F-1` resent as 60 @ 110.00 fee 0.99.
///
/// The audited reducer answered `DuplicateFillIgnored` with `filled=40
/// remaining=60 avg=Some(10000) effects=0` and dropped the contradiction. It
/// now lands in `UNKNOWN_RECOVERY` with the same three numbers and a reconcile
/// request — and `ReconcileResolved`, the ordinary exit, closes it with the
/// broker's own accumulated observation.
#[test]
fn p0_0005_gpt_repro_forty_at_100_then_sixty_at_110() {
    let record = applied_forty();
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.remaining(), shares(60));
    assert_eq!(record.avg_fill_price(), Some(price(10_000)));

    let conflict = assert_conflict(
        &record,
        fill_with_fee("F-1", 60, 11_000, 99),
        "qty,price,fee",
    );

    let resolved = step(
        &conflict.next,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: None,
            cumulative_filled: shares(60),
            avg_fill_price: Some(price(10_500)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    );
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(resolved.next.state(), OrderState::Partial);
    assert_eq!(resolved.next.cumulative_filled(), shares(60));
    assert_eq!(resolved.next.remaining(), shares(40));
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(20) }]
    );
    // The 20 shares reconciliation added carry no fill id, so the ledger
    // totals less than the cumulative — the one gap `OrderRecord::check`
    // allows. It is allowed because it is *stated*: `unattributed_filled`
    // closes the equation rather than the check being relaxed to `<=`
    // (`GPT-AUTO-CHECK-8c-0005` P0-3).
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(resolved.next.unattributed_filled(), shares(20));
}

/// A sealed order cannot be pushed anywhere, so a contradictory fill on one is
/// refused outright and the record is left exactly as it was.
#[test]
fn p0_0005_conflict_after_a_terminal_fill_is_refused() {
    let sealed = step(&resting(100), fill_with_fee("F-1", 100, 10_000, 15)).next;
    assert_eq!(sealed.state(), OrderState::Filled);

    let err = reduce_order(&sealed, &fill_with_fee("F-1", 60, 11_000, 99))
        .expect_err("terminal conflict");
    assert_eq!(
        err,
        ExecutionError::FillConflict {
            fill_id: "F-1".to_string(),
            differs: vec!["qty", "price", "fee"],
        }
    );
    // A refusal leaves the caller holding the unchanged record.
    assert_eq!(sealed.state(), OrderState::Filled);
    assert_eq!(sealed.cumulative_filled(), shares(100));
    assert_eq!(sealed.fills().total_qty_raw().expect("total"), 100);
}

/// An order already awaiting reconciliation has no `UNKNOWN_RECOVERY`
/// self-loop and is already carrying the obligation, so a contradictory fill is
/// refused rather than re-announced.
#[test]
fn p0_0005_conflict_in_unknown_recovery_is_refused() {
    let unknown = unknown_after_partial();
    assert_eq!(unknown.state(), OrderState::UnknownRecovery);

    let err = reduce_order(&unknown, &fill_with_fee("F-1", 40, 10_050, 15))
        .expect_err("conflict while recovering");
    assert_eq!(
        err,
        ExecutionError::FillConflict {
            fill_id: "F-1".to_string(),
            differs: vec!["price"],
        }
    );
    assert_eq!(unknown.cumulative_filled(), shares(40));
}

/// Replay must reach the same verdict as the live run: the facts travel with
/// the record, so a restart does not forget what `F-1` said.
#[test]
fn p0_0005_conflict_verdict_survives_a_restart() {
    let record = applied_forty();
    let json = serde_json::to_string(&record).expect("serialize");
    let reloaded: OrderRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(reloaded, record);

    let continuous = assert_conflict(
        &record,
        fill_with_fee("F-1", 60, 11_000, 99),
        "qty,price,fee",
    );
    let after_restart = assert_conflict(
        &reloaded,
        fill_with_fee("F-1", 60, 11_000, 99),
        "qty,price,fee",
    );
    assert_eq!(after_restart.next, continuous.next);
    assert_eq!(after_restart.effects, continuous.effects);
    assert_eq!(after_restart.reason, continuous.reason);
}

/// A stored ledger that totals more than the order ever filled is a corrupt
/// record, not a number to adopt. Since `GPT-AUTO-CHECK-8c-0005` P0-3 the
/// relation is the equation `Σ fills + unattributed == cumulative`, so this
/// tampering breaks it from the high side. Deleting the ledger check in
/// `OrderRecord::check` is the negative control for this test.
#[test]
fn p0_0005_wire_refuses_a_fill_ledger_over_the_cumulative_quantity() {
    let json = serde_json::to_string(&applied_forty()).expect("serialize");
    let tampered = json.replace(
        "\"fill_id\":\"F-1\",\"side\":\"BUY\",\"qty\":{\"raw\":40,\"scale\":0}",
        "\"fill_id\":\"F-1\",\"side\":\"BUY\",\"qty\":{\"raw\":41,\"scale\":0}",
    );
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("ledger over cumulative");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

/// One `fill_id` cannot appear twice in a persisted ledger. A list rather than
/// a JSON object is what makes this a refusal instead of a silent last-wins.
#[test]
fn p0_0005_wire_refuses_a_repeated_fill_id() {
    let row = "{\"fill_id\":\"F-1\",\"side\":\"BUY\",\"qty\":{\"raw\":40,\"scale\":0},\"price\":{\"raw\":10000,\"scale\":2},\"fee\":{\"raw\":15,\"scale\":2}}";
    let json = serde_json::to_string(&applied_forty()).expect("serialize");
    let doubled = json.replace(row, &format!("{row},{row}"));
    assert_ne!(doubled, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&doubled).expect_err("repeated fill id");
    assert!(err.to_string().contains("duplicate fill id"), "got {err}");
}

// ── P0 (GPT-AUTO-CHECK-8c-0005): a persisted fill row cannot be erased ───────
//
// The audit's second probe serialized a partially filled order, deleted the
// single row from `fills`, and reloaded it: the record still balanced, because
// `check()` only required `Σ fills <= cumulative_filled`. The deleted `F-1`
// was then classified `New` and settled a second time — 40 filled became 80.
//
// The gap the `<=` existed for is real (`UNKNOWN_RECONCILED` shares have no
// fill id), so the fix is not to forbid the gap but to make it *stated*:
// `unattributed_filled` is the durable witness and the relation is the
// equation `Σ fills + unattributed_filled == cumulative_filled`.

/// The probe, exactly: delete the applied row, keep every quantity. The record
/// no longer balances, so it never becomes an `OrderRecord` to replay into.
///
/// Relaxing the equation back to `<=` in `OrderRecord::check` is the negative
/// control for this test.
#[test]
fn p0_8c0005_wire_refuses_a_deleted_fill_row() {
    let record = applied_forty();
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.fills().len(), 1);
    assert_eq!(record.unattributed_filled(), shares(0));

    let mut wire: serde_json::Value = serde_json::to_value(&record).expect("serialize");
    wire["fills"]
        .as_array_mut()
        .expect("fills is a list")
        .clear();

    let err = serde_json::from_value::<OrderRecord>(wire).expect_err("erased ledger row");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

/// The legitimate gap still round-trips: 40 named by `F-1`, 20 reconciled
/// without an id, and the witness says so.
#[test]
fn p0_8c0005_a_reconciled_gap_round_trips_with_its_witness() {
    let unknown = step(
        &applied_forty(),
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let resolved = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Partial,
            order_id: None,
            cumulative_filled: shares(60),
            avg_fill_price: Some(price(10_500)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .next;
    assert_eq!(resolved.cumulative_filled(), shares(60));
    assert_eq!(resolved.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(resolved.unattributed_filled(), shares(20));

    let json = serde_json::to_string(&resolved).expect("serialize");
    let reloaded: OrderRecord = serde_json::from_str(&json).expect("a stated gap reloads");
    assert_eq!(reloaded, resolved);
    assert_eq!(reloaded.unattributed_filled(), shares(20));
}

/// A witness larger than the gap is as corrupt as a deleted row: the equation
/// refuses both directions, so unattributed shares cannot be invented either.
#[test]
fn p0_8c0005_wire_refuses_more_unattributed_shares_than_the_gap() {
    let json = serde_json::to_string(&applied_forty()).expect("serialize");
    let inflated = json.replace(
        "\"unattributed_filled\":{\"raw\":0,\"scale\":0}",
        "\"unattributed_filled\":{\"raw\":10,\"scale\":0}",
    );
    assert_ne!(inflated, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&inflated).expect_err("invented gap");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

/// After a restart the ledger still holds `F-1`, so the broker resending it is
/// a quiet no-op when it says the same thing and a conflict when it does not.
/// Either way the order settles once — the probe's `40 -> 80` cannot happen.
#[test]
fn p0_8c0005_a_replayed_fill_after_restart_never_settles_twice() {
    let record = applied_forty();
    let json = serde_json::to_string(&record).expect("serialize");
    let reloaded: OrderRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(reloaded, record);

    // Same facts: quiet, and nothing moves.
    let quiet = step(&reloaded, fill_with_fee("F-1", 40, 10_000, 15));
    assert_eq!(quiet.reason, ExecutionReason::DuplicateFillIgnored);
    assert_eq!(quiet.next, reloaded);
    assert_eq!(quiet.next.cumulative_filled(), shares(40));
    assert!(quiet.effects.is_empty());

    // Other facts: a conflict, and still nothing settles.
    let conflict = assert_conflict(
        &reloaded,
        fill_with_fee("F-1", 60, 11_000, 99),
        "qty,price,fee",
    );
    assert_eq!(conflict.next.cumulative_filled(), shares(40));
    assert_eq!(conflict.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(conflict.next.unattributed_filled(), shares(0));
}

// ── P1 (GPT-AUTO-CHECK-8c-0006): where the structural witness stops ──────────

/// A **coordinated** storage rewrite passes, and that is the stated boundary of
/// this crate — not an oversight and not something the record's own fields can
/// close.
///
/// Delete the named row *and* move its quantity into `unattributed_filled` in
/// the same edit: `Σ fills (0) + unattributed (40) == cumulative (40)` still
/// holds, so the record reloads as 40 broker-confirmed shares whose fill
/// identity has been erased. Every single-field version of this edit is refused
/// (`p0_8c0005_wire_refuses_a_deleted_fill_row`,
/// `p0_8c0005_wire_refuses_more_unattributed_shares_than_the_gap`); no equation
/// over fields that were all edited together can refuse this one, and adding a
/// second quantity field would only add one more field to edit in tandem.
///
/// The independent witness is therefore one layer down: the append-only `fills`
/// ledger of `execution.sqlite`, where each named fill is its own row rather
/// than a field of a mutable snapshot. Comparing the snapshot against that
/// ledger on restart is an acceptance obligation of the `stock-execd`
/// persistence layer (`plan/S8.md` D ④-c), documented in the `order` module's
/// "What the structural checks are a witness against".
///
/// This golden fixes the boundary: if a later change makes this deserialization
/// fail, the crate has taken on a guarantee it did not have, and the module doc
/// must move with it.
#[test]
fn p1_8c0006_a_coordinated_rename_of_a_named_fill_into_witness_is_outside_this_crates_boundary() {
    let record = applied_forty();
    assert_eq!(record.cumulative_filled(), shares(40));
    assert_eq!(record.fills().len(), 1);
    assert_eq!(record.unattributed_filled(), shares(0));

    let mut wire: serde_json::Value = serde_json::to_value(&record).expect("serialize");
    wire["fills"]
        .as_array_mut()
        .expect("fills is a list")
        .clear();
    wire["unattributed_filled"] = serde_json::json!({ "raw": 40, "scale": 0 });

    let reloaded: OrderRecord =
        serde_json::from_value(wire).expect("the equation balances, so the record is accepted");
    assert_eq!(reloaded.cumulative_filled(), shares(40));
    assert_eq!(
        reloaded.fills().total_qty_raw().expect("total"),
        0,
        "the fill identity is gone"
    );
    assert_eq!(
        reloaded.unattributed_filled(),
        shares(40),
        "and the 40 shares now read as UNKNOWN_RECONCILED"
    );
    assert_ne!(reloaded, record, "this is not the record that was written");
}

// ── P0 (GPT-AUTO-CHECK-0007): reconciliation's shares settle once ────────────
//
// The audit's probe reconnected in the ordinary order — snapshot first, then
// the fill stream catching up:
//
//     F-1 40  ->  UNKNOWN  ->  snapshot says 60  ->  F-2 20 arrives late
//
// The snapshot's extra 20 shares were absorbed as `unattributed_filled`, and
// `F-2` — an id the ledger had never seen — then settled them a second time:
// 60 broker shares became 80 local ones. The conservation equation could not
// see it, because `Σ fills (60) + unattributed (20)` balanced the inflated
// cumulative exactly.
//
// The fix is not an offset. A late fill arriving while shares are unattributed
// is *undecided*: it is held, the order goes back to `UNKNOWN_RECOVERY`, and
// the broker's own next cumulative says whether it names shares already
// counted or adds new ones (IN-0024 broker truth first, IN-0053 one event one
// accounting).

/// A broker snapshot of a still-working order, reporting `filled` at the one
/// price every fill in these goldens executes at — so the exact local notional
/// and the broker's average are the same number, and the delivery-order golden
/// compares cost as well as quantity.
fn resolved_partial(filled: i64) -> OrderEvent {
    OrderEvent::ReconcileResolved {
        observed: OrderState::Partial,
        order_id: None,
        cumulative_filled: shares(filled),
        avg_fill_price: Some(price(10_000)),
        observed_cancelled: None,
        counted_fill_ids: None,
    }
}

/// The same snapshot, with the broker's order detail naming the fills it has
/// **already counted** in `filled` (`GPT-AUTO-CHECK-8c-0006` P0-5).
///
/// The list is what it says it is: *every* fill the broker's cumulative is
/// made of, the ones this record already applied as much as any held one it
/// counted. A list that leaves an applied fill out is the broker contradicting
/// the record's identity, not an answer about the held fills
/// (`ASTRA-f82168f4` P1-4), so the goldens below name the applied ids too.
fn resolved_partial_with_identity(filled: i64, counted: &[&str]) -> OrderEvent {
    OrderEvent::ReconcileResolved {
        observed: OrderState::Partial,
        order_id: None,
        cumulative_filled: shares(filled),
        avg_fill_price: Some(price(10_000)),
        observed_cancelled: None,
        counted_fill_ids: Some(
            counted
                .iter()
                .map(|id| FillId::new(*id).expect("fill id"))
                .collect(),
        ),
    }
}

/// The audit's starting point: 100 ordered, `F-1` applied as 40 @ 100.00, the
/// stream lost, and the broker's snapshot reporting 60 filled — 20 of which no
/// local fill names.
fn reconciled_with_twenty_unattributed() -> OrderRecord {
    let partial = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let unknown = step(
        &partial,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let resolved = step(&unknown, resolved_partial(60));

    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(20) }]
    );
    assert_eq!(resolved.next.cumulative_filled(), shares(60));
    assert_eq!(resolved.next.unattributed_filled(), shares(20));
    resolved.next
}

/// The record the audit's probe ended on, one step earlier: the late `F-2` is
/// held rather than settled.
fn late_fill_held() -> OrderRecord {
    step(
        &reconciled_with_twenty_unattributed(),
        fill("F-2", 20, 10_000),
    )
    .next
}

/// The reproduction from `GPT-AUTO-CHECK-0007` §P0, literally.
///
/// The audited reducer answered `PartialFillApplied` with `filled=80
/// remaining=20 unattributed=20` and a `SettleFill` for the whole 20 shares.
/// `F-2` is now held instead: the cumulative stays at the broker's 60, the
/// second snapshot names `F-2` among the fills that cumulative counts, and the
/// only effect is an attribution with no economic consequence.
#[test]
fn p0_0007_gpt_repro_late_fill_after_reconcile_does_not_settle_twice() {
    let reconciled = reconciled_with_twenty_unattributed();

    // The late fill. Nothing about it settles.
    let held = step(&reconciled, fill("F-2", 20, 10_000));
    assert_eq!(held.reason, ExecutionReason::AwaitingReconcile);
    assert_eq!(held.next.state(), OrderState::UnknownRecovery);
    assert_eq!(held.next.cumulative_filled(), shares(60));
    assert_eq!(held.next.remaining(), shares(40));
    assert_eq!(held.next.unattributed_filled(), shares(20));
    assert_eq!(held.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(held.next.filled_notional(), Some(money(600_000)));
    assert_eq!(held.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(held.next.pending_attribution().len(), 1);
    assert!(
        held.next
            .pending_attribution()
            .contains(&FillId::new("F-2").expect("fill id"))
    );
    assert_eq!(held.next.revision(), reconciled.revision() + 1);
    assert_eq!(
        held.effects,
        vec![ExecutionEffect::RequestReconcile {
            reason: "LATE_FILL_WHILE_UNATTRIBUTED fill_id=F-2 qty=20 unattributed=20".to_string(),
        }]
    );
    assert!(
        !held
            .effects
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::SettleFill { .. })),
        "a held fill settles nothing"
    );

    // Broker truth, asked again: still 60, and its order detail names `F-2`
    // among the fills that 60 is made of. So `F-2` is one of the shares the
    // snapshot already reported.
    let attributed = step(
        &held.next,
        resolved_partial_with_identity(60, &["F-1", "F-2"]),
    );
    assert_eq!(attributed.reason, ExecutionReason::Reconciled);
    assert_eq!(attributed.next.state(), OrderState::Partial);
    assert_eq!(attributed.next.cumulative_filled(), shares(60));
    assert_eq!(attributed.next.remaining(), shares(40));
    assert_eq!(attributed.next.unattributed_filled(), shares(0));
    assert_eq!(attributed.next.fills().total_qty_raw().expect("total"), 60);
    assert_eq!(attributed.next.fills().len(), 2);
    assert!(attributed.next.pending_attribution().is_empty());
    assert_eq!(attributed.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(attributed.next.filled_notional(), Some(money(600_000)));
    assert_eq!(
        attributed.effects,
        vec![ExecutionEffect::AttributeFill {
            fill_id: FillId::new("F-2").expect("fill id"),
            qty: shares(20),
        }]
    );
    assert!(
        !attributed
            .effects
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::SettleFill { .. })),
        "re-attribution books no fill"
    );
}

/// Delivery order does not change the accounting.
///
/// Same three broker facts, two arrival orders: `F-2` before the snapshot (it
/// settles ordinarily, and the snapshot then agrees with the tape) and `F-2`
/// after it (it is held, and the snapshot that names it attributes it).
/// Quantity, cost, ledger and witness land identically.
#[test]
fn p0_0007_delivery_order_does_not_change_the_final_accounting() {
    // F-2 before the snapshot.
    let direct = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let direct = step(&direct, fill("F-2", 20, 10_000)).next;
    let direct = step(
        &direct,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let direct = step(&direct, resolved_partial(60)).next;

    // The snapshot before F-2.
    let late = step(
        &late_fill_held(),
        resolved_partial_with_identity(60, &["F-1", "F-2"]),
    )
    .next;

    assert_eq!(late.state(), direct.state());
    assert_eq!(late.cumulative_filled(), direct.cumulative_filled());
    assert_eq!(late.remaining(), direct.remaining());
    assert_eq!(late.cancelled(), direct.cancelled());
    assert_eq!(late.avg_fill_price(), direct.avg_fill_price());
    assert_eq!(late.filled_notional(), direct.filled_notional());
    assert_eq!(late.unattributed_filled(), direct.unattributed_filled());
    assert_eq!(late.fills(), direct.fills());
    assert_eq!(late.pending_attribution(), direct.pending_attribution());

    // The one thing that legitimately differs: the second order took two more
    // transitions to reach the same accounting, and the revision counts
    // transitions, not shares.
    assert_ne!(late.revision(), direct.revision());
}

// ── P0 (GPT-AUTO-CHECK-8c-0006 P0-5): equal quantity is not equal identity ───
//
// The rule above used to read `delta == held` as proof that the held fills are
// the new quantity. The audit's counterexample is indistinguishable by
// quantity:
//
//     cumulative 60  =  F-1 40 (named)  +  20 unattributed
//     F-2 20 arrives late and is really the NAME of those 20
//     F-3 20 genuinely executes, its event delayed
//     broker now says 80  ->  delta 20 == held 20
//
// Settling `F-2` there books the new shares at `F-2`'s price and fee while the
// shares that actually executed were `F-3`'s. Quantity conservation survives
// it; cost and provenance do not (IN-0053, IMP-40 §19). So above `delta == 0`
// the verdict comes from the broker's own fill identity or it does not come.

/// No fill identity, so nothing is named. `None` is a broker that carried no
/// fill identity at all, so it puts no held fill inside its cumulative: the
/// whole increase joins the unnamed pool and `F-2` keeps waiting.
///
/// This is the `None` form of the `GPT-AUTO-CHECK-8c-0009` P0-1 rule. It
/// settles nothing — which is the guarantee this branch has always carried —
/// but it no longer refuses to advance the record either: a cumulative is a
/// quantity the broker reports, and reporting it as unnamed is a statement
/// rather than a guess.
#[test]
fn p0_8c0006_a_moved_cumulative_without_fill_identity_names_nothing() {
    let held = late_fill_held();
    let asked_again = step(&held, resolved_partial(80));

    assert_eq!(asked_again.reason, ExecutionReason::Reconciled);
    assert_eq!(asked_again.next.state(), OrderState::Partial);
    assert_eq!(asked_again.next.cumulative_filled(), shares(80));
    assert_eq!(
        asked_again.next.unattributed_filled(),
        shares(40),
        "pool = 20 unnamed + 20 delta, nothing promoted"
    );
    assert_eq!(asked_again.next.fills().total_qty_raw().expect("total"), 40);
    assert!(
        asked_again
            .next
            .pending_attribution()
            .contains(&FillId::new("F-2").expect("fill id")),
        "the fill the broker did not name is still held"
    );
    assert_eq!(
        asked_again.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(20) }]
    );
    assert!(
        !asked_again
            .effects
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::SettleFill { .. })),
        "an unnamed delta settles no held fill"
    );
}

/// A persisted record holding **two** fills: `F-2` (the late name for the 20
/// unattributed shares) and `F-3` (20 more, at its own price and fee).
///
/// The reducer holds at most one — the first hold enters `UNKNOWN_RECOVERY`,
/// which refuses every later fill (`only_one_fill_can_be_held_at_a_time`) — so
/// this shape is built through the wire, which is the route a stored record
/// takes on reload.
fn two_fills_held() -> OrderRecord {
    let mut wire: serde_json::Value = serde_json::to_value(late_fill_held()).expect("serialize");
    wire["pending_attribution"]
        .as_array_mut()
        .expect("holding pen is a list")
        .push(serde_json::json!({
            "fill_id": "F-3",
            "side": "BUY",
            "qty": { "raw": 20, "scale": 0 },
            "price": { "raw": 11_000, "scale": 2 },
            "fee": { "raw": 99, "scale": 2 },
        }));
    serde_json::from_value(wire).expect("two held fills reload")
}

/// The audit's counterexample in one step, when both fills are already on hand.
///
/// The broker reports 80 and names `F-2` among the shares it already counted.
/// `F-2` is promoted with no economic effect; `F-3`, which the broker did not
/// name, stays held — the old rule settled it at its own price against the
/// delta, and that is the identity inversion `GPT-AUTO-CHECK-8c-0009` P0-1
/// removes. The 20 new shares are unnamed until the broker names the fill that
/// owns them, so the broker's own average prices the cumulative.
#[test]
fn p0_8c0006_broker_identity_promotes_only_the_counted_fill() {
    let held = two_fills_held();
    assert_eq!(held.pending_attribution().len(), 2);
    assert_eq!(held.cumulative_filled(), shares(60));
    assert_eq!(held.unattributed_filled(), shares(20));

    let resolved = step(&held, resolved_partial_with_identity(80, &["F-1", "F-2"]));
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(resolved.next.cumulative_filled(), shares(80));
    assert_eq!(resolved.next.remaining(), shares(20));
    assert_eq!(
        resolved.next.unattributed_filled(),
        shares(20),
        "pool 40 minus the 20 F-2 names"
    );
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 60);
    assert_eq!(resolved.next.pending_attribution().len(), 1);
    assert!(
        resolved
            .next
            .pending_attribution()
            .contains(&FillId::new("F-3").expect("fill id"))
    );
    assert_eq!(resolved.next.filled_notional(), Some(money(800_000)));
    assert_eq!(resolved.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(
        resolved.effects,
        vec![
            ExecutionEffect::AttributeFill {
                fill_id: FillId::new("F-2").expect("fill id"),
                qty: shares(20),
            },
            ExecutionEffect::UnattributedFill { qty: shares(20) },
        ]
    );
    assert!(
        !resolved
            .effects
            .iter()
            .any(|effect| matches!(effect, ExecutionEffect::SettleFill { .. })),
        "reconciliation never settles a held fill"
    );
}

/// The reducer holds at most one fill: the first hold enters
/// `UNKNOWN_RECOVERY`, and `IMP-40` §11 makes reconciliation its only exit, so
/// a second, unknown fill id is refused outright rather than queued. This is
/// why the two-held record above has to come from storage.
#[test]
fn only_one_fill_can_be_held_at_a_time() {
    let held = late_fill_held();
    assert_eq!(held.state(), OrderState::UnknownRecovery);

    assert_eq!(
        reduce_order(&held, &fill_with_fee("F-3", 20, 11_000, 99))
            .expect_err("a second hold has no edge"),
        ExecutionError::Refused("UNKNOWN_RECOVERY is left only by reconciliation".to_string())
    );
}

/// The counterexample as it actually arrives — `F-3`'s event still missing —
/// converges instead of deadlocking.
///
/// Only `F-2` is held and the broker names it as already counted, so nothing
/// held explains the 20 new shares. They become ordinary `UNKNOWN_RECONCILED`
/// shares: that is a statement, not a guess — the broker said which held fills
/// its cumulative contains. `F-3` then arrives against a working order, is
/// held, and the next reconciliation that names it promotes it. Three steps,
/// no deadlock, and `F-2` was never made to stand in for `F-3`.
#[test]
fn p0_8c0006_the_counterexample_converges_instead_of_deadlocking() {
    let held = late_fill_held();
    assert_eq!(held.pending_attribution().len(), 1);
    assert_eq!(held.cumulative_filled(), shares(60));
    assert_eq!(held.unattributed_filled(), shares(20));

    // ① The broker reports 80 and names F-2 among the shares it had counted.
    let resolved = step(&held, resolved_partial_with_identity(80, &["F-1", "F-2"]));
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(resolved.next.state(), OrderState::Partial);
    assert_eq!(resolved.next.cumulative_filled(), shares(80));
    assert_eq!(resolved.next.remaining(), shares(20));
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 60);
    assert!(resolved.next.pending_attribution().is_empty());
    assert_eq!(
        resolved.next.unattributed_filled(),
        shares(20),
        "F-2's 20 stop being unnamed; F-3's 20 start being unnamed"
    );
    // Unnamed shares exist, so the broker's own average prices the cumulative.
    assert_eq!(resolved.next.filled_notional(), Some(money(800_000)));
    assert_eq!(resolved.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(
        resolved.effects,
        vec![
            ExecutionEffect::AttributeFill {
                fill_id: FillId::new("F-2").expect("fill id"),
                qty: shares(20),
            },
            ExecutionEffect::UnattributedFill { qty: shares(20) },
        ]
    );

    // ② F-3 finally arrives. The order is working again, so it is held rather
    //    than refused — and still settles nothing on its own.
    let held_again = step(&resolved.next, fill_with_fee("F-3", 20, 11_000, 99));
    assert_eq!(held_again.reason, ExecutionReason::AwaitingReconcile);
    assert_eq!(held_again.next.state(), OrderState::UnknownRecovery);
    assert_eq!(held_again.next.cumulative_filled(), shares(80));
    assert_eq!(held_again.next.pending_attribution().len(), 1);

    // ③ The broker still says 80 and now names F-3: it is the name of shares
    //    already counted.
    let converged = step(
        &held_again.next,
        resolved_partial_with_identity(80, &["F-1", "F-2", "F-3"]),
    );
    assert_eq!(converged.reason, ExecutionReason::Reconciled);
    assert_eq!(converged.next.state(), OrderState::Partial);
    assert_eq!(converged.next.cumulative_filled(), shares(80));
    assert_eq!(
        converged.next.unattributed_filled(),
        shares(0),
        "every filled share is named again"
    );
    assert_eq!(converged.next.fills().total_qty_raw().expect("total"), 80);
    assert_eq!(converged.next.fills().len(), 3);
    assert!(converged.next.pending_attribution().is_empty());
    assert_eq!(
        converged.effects,
        vec![ExecutionEffect::AttributeFill {
            fill_id: FillId::new("F-3").expect("fill id"),
            qty: shares(20),
        }]
    );
}

/// Held fills the broker did not name stay held, however many shares they
/// claim.
///
/// Both `F-2` and `F-3` are held and the broker counted neither. The old rule
/// read "uncounted" as "new quantity" and refused because 40 claimed shares
/// did not fit a delta of 20; the rule now reads the field as written — the
/// broker's 80 contains neither fill — so nothing is promoted, the delta joins
/// the unnamed pool, and both fills keep waiting for an answer that names them
/// (`GPT-AUTO-CHECK-8c-0009` P0-1).
#[test]
fn p0_8c0009_uncounted_held_fills_stay_held() {
    let held = two_fills_held();
    assert_eq!(held.pending_attribution().len(), 2);

    let resolved = step(&held, resolved_partial_with_identity(80, &["F-1"]));
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(resolved.next.cumulative_filled(), shares(80));
    assert_eq!(
        resolved.next.unattributed_filled(),
        shares(40),
        "pool = 20 unnamed + 20 delta, nothing promoted"
    );
    assert_eq!(resolved.next.pending_attribution().len(), 2);
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(20) }]
    );
}

/// The single rule read on the smallest case: identity present, the held fill
/// not among the counted ones.
///
/// The old reading made `F-2` the new quantity and settled it at its own
/// price. A list that names `F-1` and stops there says the broker's 80 does
/// not contain `F-2`, so settling it would book shares the broker excluded: it
/// stays held, all 40 filled shares are unnamed, and the broker's average
/// keeps pricing them.
#[test]
fn p0_8c0009_an_uncounted_held_fill_is_not_promoted() {
    let resolved = step(
        &late_fill_held(),
        resolved_partial_with_identity(80, &["F-1"]),
    );

    assert_eq!(resolved.next.cumulative_filled(), shares(80));
    assert_eq!(resolved.next.remaining(), shares(20));
    assert_eq!(resolved.next.unattributed_filled(), shares(40));
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(resolved.next.pending_attribution().len(), 1);
    assert_eq!(resolved.next.filled_notional(), Some(money(800_000)));
    assert_eq!(resolved.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(20) }]
    );
}

/// A cumulative smaller than the held fill is no longer a refusal either.
///
/// `F-2` claims 20 shares and the broker reports a delta of 10 — but the
/// broker also says its 70 does not contain `F-2`, so the two numbers are not
/// about the same shares and there is nothing to fit. The delta joins the
/// pool, the fill stays held, and the only refusal left is the one that
/// matters: naming *more* shares than were ever counted without a name
/// (`p0_8c0009_promoting_more_than_the_pool_is_refused`).
#[test]
fn p0_8c0009_a_smaller_delta_than_the_held_fill_is_not_a_contradiction() {
    let held = late_fill_held();

    let resolved = step(&held, resolved_partial_with_identity(70, &["F-1"]));
    assert_eq!(resolved.reason, ExecutionReason::Reconciled);
    assert_eq!(resolved.next.cumulative_filled(), shares(70));
    assert_eq!(
        resolved.next.unattributed_filled(),
        shares(30),
        "pool = 20 unnamed + 10 delta"
    );
    assert_eq!(resolved.next.pending_attribution().len(), 1);
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 40);
}

/// A delta arriving while a fill is held is simply more unnamed quantity.
///
/// The broker reports 30 new shares and names none of the held fills, so all
/// 50 filled-but-unnamed shares sit in the pool together and the broker's
/// average prices the cumulative. Nothing was inferred about which 20 of them
/// `F-2` might be.
#[test]
fn p0_8c0009_a_delta_beside_a_held_fill_is_all_unnamed() {
    let resolved = step(
        &late_fill_held(),
        resolved_partial_with_identity(90, &["F-1"]),
    );

    assert_eq!(resolved.next.cumulative_filled(), shares(90));
    assert_eq!(resolved.next.remaining(), shares(10));
    assert_eq!(resolved.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(resolved.next.pending_attribution().len(), 1);
    assert_eq!(
        resolved.next.unattributed_filled(),
        shares(50),
        "the 20 that were already unnamed, plus the 30 nothing explains"
    );
    assert_eq!(resolved.next.filled_notional(), Some(money(900_000)));
    assert_eq!(resolved.next.avg_fill_price(), Some(price(10_000)));
    assert_eq!(
        resolved.effects,
        vec![ExecutionEffect::UnattributedFill { qty: shares(30) }]
    );
}

/// The one refusal the single rule keeps: the fills the broker says it counted
/// name more shares than it ever counted without a name.
///
/// The broker says its cumulative did not move and that `F-2` is one of the
/// fills it contains — but `F-2` claims 30 of the 20 unnamed shares. The two
/// statements do not fit, and trimming one to make them fit is the inference
/// IN-0024 forbids, so neither is adopted (`GPT-AUTO-CHECK-8c-0009` P0-1).
#[test]
fn p0_8c0009_promoting_more_than_the_pool_is_refused() {
    let held = step(
        &reconciled_with_twenty_unattributed(),
        fill("F-2", 30, 10_000),
    )
    .next;
    assert_eq!(held.pending_attribution().len(), 1);

    assert_eq!(
        reduce_order(&held, &resolved_partial_with_identity(60, &["F-1", "F-2"]))
            .expect_err("30 named against a pool of 20"),
        ExecutionError::Conservation(
            "the held fills the broker counted name more shares than reconciliation left unattributed"
        )
    );
    // Refused means untouched.
    assert_eq!(held.cumulative_filled(), shares(60));
    assert_eq!(held.unattributed_filled(), shares(20));
    assert_eq!(held.pending_attribution().len(), 1);
}

/// A fill larger than everything this order could still account for — its
/// remainder plus its unnamed shares — is a divergence, not a fill to hold.
#[test]
fn p0_0007_a_held_fill_beyond_the_accountable_quantity_is_refused() {
    let reconciled = reconciled_with_twenty_unattributed();
    assert_eq!(reconciled.remaining(), shares(40));
    assert_eq!(reconciled.unattributed_filled(), shares(20));

    // 60 fits exactly; 61 fits no reconciliation outcome at all.
    assert!(reduce_order(&reconciled, &fill("F-2", 60, 10_000)).is_ok());
    assert_eq!(
        reduce_order(&reconciled, &fill("F-2", 61, 10_000)).expect_err("beyond accountable"),
        ExecutionError::Conservation(
            "a held fill may not exceed the order's remainder plus its unattributed shares"
        )
    );
}

/// A held fill re-announced identically is a duplicate, not a second held
/// fill: the holding pen dedups by the same identity the applied ledger does.
#[test]
fn p0_0007_a_replayed_held_fill_is_quiet() {
    let held = late_fill_held();

    let quiet = step(&held, fill("F-2", 20, 10_000));
    assert_eq!(quiet.reason, ExecutionReason::DuplicateFillIgnored);
    assert_eq!(quiet.next, held);
    assert!(quiet.effects.is_empty());
}

/// A held fill restated differently is a conflict on the same rule an applied
/// fill would be. The order is already in `UNKNOWN_RECOVERY`, which has no
/// self-loop and is already carrying the obligation, so it is refused outright
/// and the held statement is not overwritten by the one contradicting it.
#[test]
fn p0_0007_a_held_fill_restated_differently_is_a_conflict() {
    let held = late_fill_held();

    assert_eq!(
        reduce_order(&held, &fill_with_fee("F-2", 25, 11_000, 99)).expect_err("restated"),
        ExecutionError::FillConflict {
            fill_id: "F-2".to_string(),
            differs: vec!["qty", "price", "fee"],
        }
    );
    assert_eq!(
        held.pending_attribution()
            .get(&FillId::new("F-2").expect("fill id"))
            .expect("still held")
            .qty(),
        shares(20)
    );
}

/// `IMP-CODE-RULES` §11 "restart_replay_equals_continuous_run" for the holding
/// pen: a held fill is durable, so a restart before the second snapshot
/// reaches the same verdict as the run that never stopped. Dropping the field
/// would release `F-2` back into the settle path — the audited defect by
/// another route.
#[test]
fn p0_0007_a_held_fill_survives_a_restart() {
    let held = late_fill_held();

    let json = serde_json::to_string(&held).expect("serialize");
    let reloaded: OrderRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(reloaded, held);
    assert_eq!(reloaded.pending_attribution().len(), 1);

    let continuous = step(&held, resolved_partial(60));
    let after_restart = step(&reloaded, resolved_partial(60));
    assert_eq!(after_restart.next, continuous.next);
    assert_eq!(after_restart.effects, continuous.effects);
    assert_eq!(after_restart.reason, continuous.reason);
    assert_eq!(after_restart.next.cumulative_filled(), shares(60));
}

/// The field has no `serde` default: a record that does not state its holding
/// pen is refused rather than read as an empty one.
#[test]
fn p0_0007_wire_requires_the_pending_ledger() {
    let held = late_fill_held();
    let mut wire: serde_json::Value = serde_json::to_value(&held).expect("serialize");
    wire.as_object_mut()
        .expect("object")
        .remove("pending_attribution")
        .expect("fixture did not match the serialized shape");

    let err = serde_json::from_value::<OrderRecord>(wire).expect_err("missing ledger");
    assert!(err.to_string().contains("pending_attribution"), "got {err}");
}

/// A held fill row, for the wire goldens that inject one.
fn held_row(fill_id: &str, qty: i64) -> String {
    format!(
        "{{\"fill_id\":\"{fill_id}\",\"side\":\"BUY\",\"qty\":{{\"raw\":{qty},\"scale\":0}},\"price\":{{\"raw\":10000,\"scale\":2}},\"fee\":{{\"raw\":15,\"scale\":2}}}}"
    )
}

/// Injects `row` into a serialized record's empty holding pen.
fn with_held_row(record: &OrderRecord, row: &str) -> String {
    let json = serde_json::to_string(record).expect("serialize");
    let tampered = json.replace(
        "\"pending_attribution\":[]",
        &format!("\"pending_attribution\":[{row}]"),
    );
    assert_ne!(tampered, json, "fixture did not match the serialized shape");
    tampered
}

/// Nothing is unattributed, so there is nothing a held fill could be a name
/// for: such a record is a fill that quietly never settled.
#[test]
fn p0_0007_wire_refuses_a_held_fill_with_nothing_unattributed() {
    let settled = step(&resting(100), fill("F-1", 40, 10_000)).next;
    assert_eq!(settled.unattributed_filled(), shares(0));

    let tampered = with_held_row(&settled, &held_row("F-9", 20));
    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("held with no gap");
    assert!(err.to_string().contains("conservation"), "got {err}");
}

/// One id, one meaning: a fill cannot be both applied and awaiting the verdict
/// on whether to apply it.
#[test]
fn p0_0007_wire_refuses_a_held_fill_that_is_also_applied() {
    let held = late_fill_held();
    let json = serde_json::to_string(&held).expect("serialize");
    let tampered = json.replace("\"fill_id\":\"F-2\"", "\"fill_id\":\"F-1\"");
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("applied and held");
    assert!(err.to_string().contains("duplicate fill id"), "got {err}");
}

/// A sealed order that still carries shares nobody named **may** hold a fill,
/// because the attribution-only reconciliation can still name it
/// (`ASTRA-f82168f4` P1-3). What keeps that from being a fill nothing can ever
/// resolve is the rule above: holding one requires an unattributed share.
#[test]
fn p1_astra_wire_accepts_a_held_fill_on_a_sealed_order_with_unnamed_shares() {
    let unknown = step(
        &step(&resting(100), fill("F-1", 40, 10_000)).next,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let sealed = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(10_000)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .next;
    assert!(sealed.state().is_terminal());
    assert_eq!(sealed.unattributed_filled(), shares(60));

    let tampered = with_held_row(&sealed, &held_row("F-9", 20));
    let reloaded = serde_json::from_str::<OrderRecord>(&tampered).expect("sealed and held");
    assert!(reloaded.state().is_terminal());
    assert_eq!(reloaded.pending_attribution().len(), 1);
    assert_eq!(reloaded.unattributed_filled(), shares(60));

    // And it is not a dead end: the broker naming both fills empties the pen
    // without moving a share.
    let named = step(
        &reloaded,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(10_000)),
            observed_cancelled: None,
            counted_fill_ids: Some(vec![
                FillId::new("F-1").expect("fill id"),
                FillId::new("F-9").expect("fill id"),
            ]),
        },
    );
    assert_eq!(named.next.state(), OrderState::Filled);
    assert_eq!(named.next.cumulative_filled(), shares(100));
    assert_eq!(named.next.unattributed_filled(), shares(40));
    assert!(named.next.pending_attribution().is_empty());
}

// ── P0 (GPT-AUTO-CHECK-8c-0007): identity truth and cost provenance ─────────
//
// Two defects with one fixture. The broker reports a cumulative of 60 whose
// last 20 shares no local fill names, prices them with its own rounded average
// of 101.00, and a late `F-2` for 20 @ 102.00 then arrives and is held.
//
//   P0-1: when the broker's next answer keeps the cumulative at 60 *and* names
//         the fills it counted, a held fill outside that set is quantity the
//         broker does not report. Absorbing it regardless overturns the
//         broker's own identity statement with a local inference (IN-0024).
//   P0-2: once `F-2` is legitimately attributed, every share is named again —
//         40 @ 100.00 + 20 @ 102.00 = 6,040.00 exactly — and the provisional
//         6,060.00 the broker's average produced must not stay authoritative
//         (`order.rs` Money contract, IN-0053).

/// The reconcile answer the audit's probe sends: cumulative unchanged at 60,
/// broker average 101.00, and an explicit list of the fills it has counted.
fn resolved_sixty_counting(counted: Option<&[&str]>) -> OrderEvent {
    OrderEvent::ReconcileResolved {
        observed: OrderState::Partial,
        order_id: None,
        cumulative_filled: shares(60),
        avg_fill_price: Some(price(10_100)),
        observed_cancelled: None,
        counted_fill_ids: counted.map(|ids| {
            ids.iter()
                .map(|id| FillId::new(*id).expect("fill id"))
                .collect()
        }),
    }
}

/// `F-1` 40 @ 100.00 named, the broker reporting 60 @ 101.00, and the late
/// `F-2` 20 @ 102.00 held for attribution.
fn probe_8c0007_held() -> OrderRecord {
    let partial = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let unknown = step(
        &partial,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let reconciled = step(&unknown, resolved_sixty_counting(None)).next;

    // The provisional state P0-2 is about: 20 shares nothing names, priced by
    // the broker's average over the whole cumulative.
    assert_eq!(reconciled.unattributed_filled(), shares(20));
    assert_eq!(reconciled.filled_notional(), Some(money(606_000)));
    assert_eq!(reconciled.avg_fill_price(), Some(price(10_100)));

    step(&reconciled, fill("F-2", 20, 10_200)).next
}

/// P0-1, the probe literally: the broker says its cumulative did not move
/// **and** that it counted none of the held fills. `F-2` is therefore not part
/// of the 60, so it is not promoted — and, because nothing about the order's
/// quantity was in doubt, the record still advances on the broker's own
/// numbers. The unnamed count and the cost stay exactly where they were.
#[test]
fn p0_8c0007_a_counted_set_without_the_held_fill_promotes_nothing() {
    let held = probe_8c0007_held();

    let answer = step(&held, resolved_sixty_counting(Some(&["F-1"])));

    assert_eq!(answer.reason, ExecutionReason::Reconciled);
    assert!(answer.effects.is_empty(), "no delta, nothing promoted");
    assert_eq!(answer.next.state(), OrderState::Partial);
    assert_eq!(answer.next.cumulative_filled(), shares(60));
    assert_eq!(answer.next.unattributed_filled(), shares(20));
    assert_eq!(answer.next.fills().total_qty_raw().expect("total"), 40);
    assert_eq!(answer.next.pending_attribution().len(), 1);
    // The provisional broker average still prices the 20 nothing names.
    assert_eq!(answer.next.filled_notional(), Some(money(606_000)));
}

/// The same fixture with the broker naming `F-2` as counted: the ordinary
/// re-attribution, and — P0-2 — the cost converges on the exact integer the
/// named fills state. `40 × 100.00 + 20 × 102.00 = 6,040.00`, and the
/// displayed average is `ceil(604000 / 60) = 100.67`, not the broker's 101.00.
#[test]
fn p0_8c0007_naming_the_last_share_restores_the_exact_notional() {
    let held = probe_8c0007_held();

    let attributed = step(&held, resolved_sixty_counting(Some(&["F-1", "F-2"])));

    assert_eq!(attributed.reason, ExecutionReason::Reconciled);
    assert_eq!(
        attributed.effects,
        vec![ExecutionEffect::AttributeFill {
            fill_id: FillId::new("F-2").expect("fill id"),
            qty: shares(20),
        }],
        "re-attribution settles nothing"
    );
    // Quantity is untouched by the restatement: 60 filled, 40 working.
    assert_eq!(attributed.next.cumulative_filled(), shares(60));
    assert_eq!(attributed.next.remaining(), shares(40));
    assert_eq!(attributed.next.unattributed_filled(), shares(0));
    assert_eq!(attributed.next.fills().total_qty_raw().expect("total"), 60);
    // Cost is: the provisional 6,060.00 is gone.
    assert_eq!(attributed.next.filled_notional(), Some(money(604_000)));
    assert_eq!(attributed.next.avg_fill_price(), Some(price(10_067)));

    // The restatement survives a restart — it is a field of the record, not a
    // view computed on the way out.
    let json = serde_json::to_string(&attributed.next).expect("serialize");
    let reloaded = serde_json::from_str::<OrderRecord>(&json).expect("reload");
    assert_eq!(reloaded, attributed.next);
    assert_eq!(reloaded.filled_notional(), Some(money(604_000)));
    assert_eq!(reloaded.avg_fill_price(), Some(price(10_067)));
}

/// `counted_fill_ids == None` is a broker that carried no fill identity at
/// all, and an answer that names no fill promotes none: the held fill stays
/// held and the 20 unnamed shares stay unnamed, priced by the broker's own
/// average. Only an answer that names `F-2` converges the cost
/// (`p0_8c0007_naming_the_last_share_restores_the_exact_notional`).
#[test]
fn p0_8c0009_no_identity_list_promotes_nothing_at_an_unmoved_cumulative() {
    let held = probe_8c0007_held();

    let answer = step(&held, resolved_sixty_counting(None));

    assert_eq!(answer.reason, ExecutionReason::Reconciled);
    assert_eq!(answer.next.unattributed_filled(), shares(20));
    assert_eq!(answer.next.pending_attribution().len(), 1);
    assert_eq!(answer.next.filled_notional(), Some(money(606_000)));
    assert_eq!(answer.next.avg_fill_price(), Some(price(10_100)));
}

/// The other half of P0-2: while shares remain unattributed there is no set of
/// named facts that prices the whole cumulative, so the broker's average is
/// still the right answer and is **not** replaced by a total that omits them.
#[test]
fn p0_8c0007_the_broker_average_stands_while_shares_stay_unnamed() {
    let partial = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let unknown = step(
        &partial,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;

    let reconciled = step(&unknown, resolved_sixty_counting(None)).next;

    assert_eq!(reconciled.unattributed_filled(), shares(20));
    assert_eq!(reconciled.fills().total_qty_raw().expect("total"), 40);
    // Not 400,000: a total over the named 40 alone would silently drop the 20
    // shares the broker reports.
    assert_eq!(reconciled.filled_notional(), Some(money(606_000)));
    assert_eq!(reconciled.avg_fill_price(), Some(price(10_100)));
}

// ── P1 (GPT-AUTO-CHECK-8c-0007): the partial broker cancel ──────────────────
//
// The audit's acceptance row is one order in three parts at once: submitted
// 100, filled 20, cancelled 30, and 50 still working. `CancelAck` cannot say
// it — it means "the whole remainder is dead" and nothing else — and before
// `observed_cancelled` the two available reconcile answers were both wrong:
// `PARTIAL` left cancelled at 0 and remaining at 80, `CANCELLED` moved all 80
// into cancelled. The broker's own cumulative cancelled figure is the third
// number, so the record can now hold the row the broker is actually reporting.

/// 100 submitted, `F-1` 20 filled, then a lost acknowledgement — the state the
/// broker is asked about.
fn partial_cancel_probe() -> OrderRecord {
    let partial = step(&resting(100), fill("F-1", 20, 10_000)).next;
    assert_eq!(partial.cumulative_filled(), shares(20));
    assert_eq!(partial.remaining(), shares(80));
    assert_eq!(partial.cancelled(), shares(0));

    step(
        &partial,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next
}

/// A reconcile answer carrying the broker's cancelled/working split.
fn resolved_with_cancel(observed: OrderState, filled: i64, cancelled: Option<i64>) -> OrderEvent {
    OrderEvent::ReconcileResolved {
        observed,
        order_id: None,
        cumulative_filled: shares(filled),
        avg_fill_price: Some(price(10_000)),
        observed_cancelled: cancelled.map(shares),
        counted_fill_ids: None,
    }
}

/// Puts a record that is no longer in recovery back into it, so a second
/// broker answer can be applied to it.
fn back_to_recovery(record: &OrderRecord) -> OrderRecord {
    step(
        record,
        OrderEvent::Unknown {
            reason: "RECHECK".to_string(),
        },
    )
    .next
}

/// The audit's row, literally: `20 + 30 + 50 == 100` in one record, the order
/// still `PARTIAL` because 50 shares are still working, and the 30 the broker
/// confirmed cancelled released — no more and no less.
#[test]
fn p1_8c0007_a_partial_broker_cancel_is_one_record() {
    let unknown = partial_cancel_probe();

    let answer = step(
        &unknown,
        resolved_with_cancel(OrderState::Partial, 20, Some(30)),
    );

    assert_eq!(answer.reason, ExecutionReason::Reconciled);
    assert_eq!(answer.next.state(), OrderState::Partial);
    assert_eq!(answer.next.cumulative_filled(), shares(20));
    assert_eq!(answer.next.cancelled(), shares(30));
    assert_eq!(answer.next.remaining(), shares(50));
    assert_eq!(
        answer.next.cumulative_filled().raw()
            + answer.next.cancelled().raw()
            + answer.next.remaining().raw(),
        answer.next.submitted_qty().raw(),
        "20 filled + 30 cancelled + 50 working = the 100 submitted"
    );
    assert_eq!(
        answer.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(30) }],
        "only the shares the broker confirmed dead come back"
    );
    // The fill is untouched by the cancel: 20 × 100.00 exactly.
    assert_eq!(answer.next.filled_notional(), Some(money(200_000)));
    assert_eq!(answer.next.avg_fill_price(), Some(price(10_000)));

    // And the row survives a restart, because it is three fields of the
    // record rather than a reading of one.
    let json = serde_json::to_string(&answer.next).expect("serialize");
    let reloaded = serde_json::from_str::<OrderRecord>(&json).expect("reload");
    assert_eq!(reloaded, answer.next);
    assert_eq!(reloaded.cancelled(), shares(30));
    assert_eq!(reloaded.remaining(), shares(50));
}

/// `observed_cancelled` is cumulative, so a broker that has now killed 60 of
/// the 100 releases the 30 it killed since the last answer — and an answer
/// that repeats 60 releases nothing at all.
#[test]
fn p1_8c0007_a_second_answer_releases_only_the_new_cancellation() {
    let first = step(
        &partial_cancel_probe(),
        resolved_with_cancel(OrderState::Partial, 20, Some(30)),
    )
    .next;

    let second = step(
        &back_to_recovery(&first),
        resolved_with_cancel(OrderState::Partial, 20, Some(60)),
    );
    assert_eq!(second.next.cancelled(), shares(60));
    assert_eq!(second.next.remaining(), shares(20));
    assert_eq!(
        second.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(30) }],
        "60 − 30, not 60"
    );

    let repeated = step(
        &back_to_recovery(&second.next),
        resolved_with_cancel(OrderState::Partial, 20, Some(60)),
    );
    assert_eq!(repeated.next.cancelled(), shares(60));
    assert_eq!(repeated.next.remaining(), shares(20));
    assert!(
        repeated.effects.is_empty(),
        "a cumulative answer restated releases nothing a second time"
    );
}

/// Cancellation is the broker declaring shares dead. A later answer reporting
/// fewer of them contradicts the earlier one, and neither is adopted.
#[test]
fn p1_8c0007_a_shrinking_cancelled_quantity_is_refused() {
    let first = step(
        &partial_cancel_probe(),
        resolved_with_cancel(OrderState::Partial, 20, Some(30)),
    )
    .next;
    let unknown = back_to_recovery(&first);

    let err = reduce_order(
        &unknown,
        &resolved_with_cancel(OrderState::Partial, 20, Some(10)),
    )
    .expect_err("30 cancelled shares cannot become 10");

    assert!(
        matches!(err, ExecutionError::Conservation(_)),
        "got {err:?}"
    );
    assert_eq!(unknown.cancelled(), shares(30), "and nothing moved");
}

/// More shares accounted for than were ever ordered.
#[test]
fn p1_8c0007_filled_and_cancelled_may_not_exceed_the_order() {
    let unknown = partial_cancel_probe();

    let err = reduce_order(
        &unknown,
        &resolved_with_cancel(OrderState::Partial, 20, Some(90)),
    )
    .expect_err("20 + 90 > 100");

    assert!(
        matches!(err, ExecutionError::Conservation(_)),
        "got {err:?}"
    );
}

/// The split and the state have to tell the same story: a sealed order works
/// nothing, and an order that works nothing is not `PARTIAL`.
#[test]
fn p1_8c0007_the_split_and_the_observed_state_must_agree() {
    let unknown = partial_cancel_probe();

    let short = reduce_order(
        &unknown,
        &resolved_with_cancel(OrderState::Cancelled, 20, Some(30)),
    )
    .expect_err("a CANCELLED order cannot leave 50 working");
    assert!(
        matches!(short, ExecutionError::Conservation(_)),
        "got {short:?}"
    );

    let idle = reduce_order(
        &unknown,
        &resolved_with_cancel(OrderState::Partial, 20, Some(80)),
    )
    .expect_err("a PARTIAL order with no remainder is not working");
    assert!(
        matches!(idle, ExecutionError::Conservation(_)),
        "got {idle:?}"
    );

    // The one that does agree: the broker cancelled the whole remainder.
    let sealed = step(
        &unknown,
        resolved_with_cancel(OrderState::Cancelled, 20, Some(80)),
    );
    assert_eq!(sealed.next.state(), OrderState::Cancelled);
    assert_eq!(sealed.next.cancelled(), shares(80));
    assert_eq!(sealed.next.remaining(), shares(0));
    assert_eq!(
        sealed.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(80) }],
        "released once, not once per path"
    );
}

/// `None` is not "nothing was cancelled" — it is "the broker reported no
/// split", and it keeps the answer this reducer always gave: a working order's
/// cancelled quantity does not move, and a terminal one retires its remainder.
#[test]
fn p1_8c0007_no_split_reported_keeps_the_answer_it_always_gave() {
    let unknown = partial_cancel_probe();

    let working = step(
        &unknown,
        resolved_with_cancel(OrderState::Partial, 20, None),
    );
    assert_eq!(working.next.cancelled(), shares(0));
    assert_eq!(working.next.remaining(), shares(80));
    assert!(working.effects.is_empty());

    let sealed = step(
        &unknown,
        resolved_with_cancel(OrderState::Cancelled, 20, None),
    );
    assert_eq!(sealed.next.cancelled(), shares(80));
    assert_eq!(sealed.next.remaining(), shares(0));
    assert_eq!(
        sealed.effects,
        vec![ExecutionEffect::ReleaseReservation { qty: shares(80) }]
    );
}

// ── P1-2 (ASTRA-f82168f4): the axes this record's producer is pinned to ─────
//
// `reduce_order` writes every ledger row with `FillFacts::new`, which states
// `fee` and leaves `order_id` and `remaining` unstated. A stored row that
// carries either of the two or drops the one is a row no serializer of this
// type could have written — and because fill identity is compared literally
// (IN-0053), a ledger whose axes differ from the producer's turns the *replay*
// of that fill from a duplicate into a conflict: the restart no longer equals
// the run it resumed.

/// The honest document is the control: `F-1` re-delivered after a restart is
/// still the quiet duplicate it was before it.
#[test]
fn p1_astra_an_honest_ledger_still_replays_as_a_duplicate() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&record).expect("serialize");
    let reloaded = serde_json::from_str::<OrderRecord>(&json).expect("reload");

    let replay = step(&reloaded, fill("F-1", 40, 10_000));
    assert_eq!(replay.reason, ExecutionReason::DuplicateFillIgnored);
    assert_eq!(replay.next, reloaded);
    assert!(replay.effects.is_empty());
}

/// An injected `order_id` is refused on load, rather than reloaded into a
/// record whose next delivery of `F-1` is a `FillConflict`.
#[test]
fn p1_astra_wire_rejects_a_fill_row_that_states_an_order_id() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&record).expect("serialize");
    let tampered = json.replace(
        "\"fill_id\":\"F-1\"",
        "\"fill_id\":\"F-1\",\"order_id\":\"BRK-1\"",
    );
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("producer axis");
    assert!(
        err.to_string().contains("never states an order id"),
        "got {err}"
    );
}

/// The same for an injected remainder — `Some(0)` included, which is the one
/// that looks most like a fact the record already knows.
#[test]
fn p1_astra_wire_rejects_a_fill_row_that_states_a_remainder() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&record).expect("serialize");
    let tampered = json.replace(
        "\"fill_id\":\"F-1\"",
        "\"fill_id\":\"F-1\",\"remaining\":{\"raw\":0,\"scale\":0}",
    );
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("producer axis");
    assert!(
        err.to_string().contains("never states a remainder"),
        "got {err}"
    );
}

/// The holding pen is the same ledger and gets the same rule.
#[test]
fn p1_astra_wire_rejects_a_held_row_that_states_a_producer_axis() {
    let held = late_fill_held();
    let json = serde_json::to_string(&held).expect("serialize");
    let tampered = json.replace(
        "\"fill_id\":\"F-2\"",
        "\"fill_id\":\"F-2\",\"order_id\":\"BRK-1\"",
    );
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("producer axis");
    assert!(
        err.to_string().contains("pending_attribution")
            && err.to_string().contains("never states an order id"),
        "got {err}"
    );
}

/// Removes the `fee` written on one ledger row, leaving every other row's
/// intact — the document a restart would see if the axis had been dropped.
fn without_the_fee_of(json: &str, fill_id: &str) -> String {
    let row = format!("\"fill_id\":\"{fill_id}\"");
    let at = json
        .find(&row)
        .expect("fixture did not match the row shape");
    let fee = ",\"fee\":{\"raw\":15,\"scale\":2}";
    let offset = at
        + json[at..]
            .find(fee)
            .expect("fixture did not match the serialized fee");
    let mut tampered = json.to_string();
    tampered.replace_range(offset..offset + fee.len(), "");
    tampered
}

/// The third axis, the one stated rather than withheld: a row that drops its
/// fee is refused on load. Accepting it is the same defect by the mirror
/// route — the producer restates `F-1` *with* its fee, the ledger holds none,
/// and `DuplicateFillIgnored` becomes a `FillConflict`.
#[test]
fn p1_astra_wire_rejects_a_fill_row_without_a_fee() {
    let record = step(&resting(100), fill("F-1", 40, 10_000)).next;
    let json = serde_json::to_string(&record).expect("serialize");
    let tampered = without_the_fee_of(&json, "F-1");
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("producer axis");
    assert!(
        err.to_string().contains("order_record.fills")
            && err.to_string().contains("always states a fee"),
        "got {err}"
    );
}

/// The holding pen is the same ledger and gets the same rule, and the fills
/// beside it keep their own fee — so the refusal names `pending_attribution`
/// rather than passing on the first ledger's account.
#[test]
fn p1_astra_wire_rejects_a_held_row_without_a_fee() {
    let held = late_fill_held();
    let json = serde_json::to_string(&held).expect("serialize");
    let tampered = without_the_fee_of(&json, "F-2");
    assert_ne!(tampered, json, "fixture did not match the serialized shape");

    let err = serde_json::from_str::<OrderRecord>(&tampered).expect_err("producer axis");
    assert!(
        err.to_string().contains("pending_attribution")
            && err.to_string().contains("always states a fee"),
        "got {err}"
    );
}

// ── P1-3 (ASTRA-f82168f4): a sealed order still answers about identity ──────
//
// A snapshot can seal an order before the fills it is made of arrive. The
// terminal guard used to refuse the late fill *and* every reconciliation after
// it, so the same two broker messages produced a different final attribution
// depending only on which one arrived first — and in the snapshot-first order
// the fill could never be applied at all.

/// The whole quantity, reported by a snapshot, and the fill that names it
/// arriving afterwards: the record ends where the fill-first delivery ends.
#[test]
fn p1_astra_a_snapshot_that_seals_an_order_still_names_the_late_fill() {
    // Delivery order A — the fill first: 100 shares, named, `FILLED`.
    let fill_first = step(&resting(100), fill("F-1", 100, 10_000)).next;
    assert_eq!(fill_first.state(), OrderState::Filled);
    assert_eq!(fill_first.unattributed_filled(), shares(0));
    assert_eq!(fill_first.fills().total_qty_raw().expect("total"), 100);

    // Delivery order B — the snapshot first: `FILLED`, 100 shares, nothing
    // naming any of them.
    let unknown = step(
        &resting(100),
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let sealed = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(10_000)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .next;
    assert_eq!(sealed.state(), OrderState::Filled);
    assert_eq!(sealed.unattributed_filled(), shares(100));

    // The late fill. It is held: the quantity of record does not move, the
    // state does not move, and nothing settles.
    let held = step(&sealed, fill("F-1", 100, 10_000));
    assert_eq!(held.reason, ExecutionReason::AwaitingReconcile);
    assert_eq!(held.next.state(), OrderState::Filled);
    assert_eq!(held.next.cumulative_filled(), shares(100));
    assert_eq!(held.next.remaining(), shares(0));
    assert_eq!(held.next.unattributed_filled(), shares(100));
    assert_eq!(held.next.pending_attribution().len(), 1);
    assert_eq!(held.next.revision(), sealed.revision() + 1);
    assert_eq!(
        held.effects,
        vec![ExecutionEffect::RequestReconcile {
            reason: "ATTRIBUTION_ONLY fill_id=F-1 qty=100 unattributed=100".to_string(),
        }]
    );

    // A restart in the middle of the question: the document is legal and the
    // answer is the same on either side of it.
    let json = serde_json::to_string(&held.next).expect("serialize");
    let restored = serde_json::from_str::<OrderRecord>(&json).expect("reload");
    assert_eq!(restored, held.next);

    // Broker truth names it. Attribution only: the state, the cumulative and
    // the remainder are exactly what they were.
    let named = step(
        &restored,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: Some(price(10_000)),
            observed_cancelled: None,
            counted_fill_ids: Some(vec![FillId::new("F-1").expect("fill id")]),
        },
    );
    assert_eq!(named.reason, ExecutionReason::Reconciled);
    assert_eq!(
        named.effects,
        vec![ExecutionEffect::AttributeFill {
            fill_id: FillId::new("F-1").expect("fill id"),
            qty: shares(100),
        }]
    );
    assert_eq!(named.next.state(), OrderState::Filled);
    assert_eq!(named.next.cumulative_filled(), shares(100));
    assert_eq!(named.next.unattributed_filled(), shares(0));
    assert!(named.next.pending_attribution().is_empty());

    // The two delivery orders now agree on everything that is not a counter.
    assert_eq!(named.next.state(), fill_first.state());
    assert_eq!(
        named.next.cumulative_filled(),
        fill_first.cumulative_filled()
    );
    assert_eq!(named.next.remaining(), fill_first.remaining());
    assert_eq!(
        named.next.unattributed_filled(),
        fill_first.unattributed_filled()
    );
    assert_eq!(named.next.fills(), fill_first.fills());
    assert_eq!(named.next.filled_notional(), fill_first.filled_notional());
    assert_eq!(named.next.avg_fill_price(), fill_first.avg_fill_price());
}

/// A sealed order with every share named answers nothing: the terminal guard
/// is exactly as closed as it was.
#[test]
fn p1_astra_a_fully_named_terminal_order_still_refuses_everything() {
    let sealed = step(&resting(100), fill("F-1", 100, 10_000)).next;
    assert_eq!(sealed.unattributed_filled(), shares(0));

    for event in [
        fill("F-2", 10, 10_000),
        OrderEvent::ReconcileResolved {
            observed: OrderState::Filled,
            order_id: None,
            cumulative_filled: shares(100),
            avg_fill_price: None,
            observed_cancelled: None,
            counted_fill_ids: Some(vec![FillId::new("F-1").expect("fill id")]),
        },
        OrderEvent::CancelRequested,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    ] {
        let err = reduce_order(&sealed, &event).expect_err("a sealed order moves no share");
        assert!(
            matches!(err, ExecutionError::IllegalTransition { .. }),
            "got {err:?}"
        );
    }
}

/// And the attribution-only answer may not smuggle a quantity in: a sealed
/// order's shares are gone from the venue, so a different cumulative is a
/// divergence rather than a number to write over a terminal record.
#[test]
fn p1_astra_a_terminal_reconciliation_may_not_change_the_quantity() {
    let unknown = step(
        &resting(100),
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next;
    let sealed = step(
        &unknown,
        OrderEvent::ReconcileResolved {
            observed: OrderState::Cancelled,
            order_id: None,
            cumulative_filled: shares(40),
            avg_fill_price: Some(price(10_000)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .next;
    assert_eq!(sealed.state(), OrderState::Cancelled);
    assert_eq!(sealed.unattributed_filled(), shares(40));

    let err = reduce_order(
        &sealed,
        &OrderEvent::ReconcileResolved {
            observed: OrderState::Cancelled,
            order_id: None,
            cumulative_filled: shares(60),
            avg_fill_price: Some(price(10_000)),
            observed_cancelled: None,
            counted_fill_ids: None,
        },
    )
    .expect_err("a sealed order's quantity is settled");
    assert!(
        matches!(err, ExecutionError::Conservation(_)),
        "got {err:?}"
    );
    assert_eq!(
        err.to_string(),
        "order conservation violated: reconciling a terminal order may name its shares, \
         not change how many filled"
    );
}

// ── P1-4 (ASTRA-f82168f4): applied fills are part of the answer ─────────────
//
// `counted_fill_ids` names the fills the broker's current cumulative is made
// of. An applied fill is part of that cumulative by this record's own
// conservation equation, so an answer that carries identity and leaves it out
// contradicts the record instead of resolving it. Reading only the held fills
// let `Some([])` and `Some([G])` through: `F` stayed applied, the unnamed pool
// stayed at zero, and `G` — the identity the broker had just given those same
// 20 shares — arrived afterwards as new quantity.

/// The record the four answers are asked of: `F-1` applied, 20 shares, and the
/// broker's own cumulative agreeing at 20.
fn applied_twenty_in_recovery() -> OrderRecord {
    let partial = step(&resting(100), fill("F-1", 20, 10_000)).next;
    assert_eq!(partial.fills().total_qty_raw().expect("total"), 20);
    step(
        &partial,
        OrderEvent::Unknown {
            reason: "LOST_ACK".to_string(),
        },
    )
    .next
}

fn resolved_twenty_counting(counted: &[&str]) -> OrderEvent {
    OrderEvent::ReconcileResolved {
        observed: OrderState::Partial,
        order_id: None,
        cumulative_filled: shares(20),
        avg_fill_price: Some(price(10_000)),
        observed_cancelled: None,
        counted_fill_ids: Some(
            counted
                .iter()
                .map(|id| FillId::new(*id).expect("fill id"))
                .collect(),
        ),
    }
}

/// The audit's counterexample, both halves: an empty list and a list naming
/// somebody else both leave the record exactly as it was.
#[test]
fn p1_astra_a_counted_list_that_omits_an_applied_fill_is_a_contradiction() {
    let record = applied_twenty_in_recovery();

    for counted in [Vec::new(), vec!["F-2"]] {
        let answer = step(&record, resolved_twenty_counting(&counted));
        assert_eq!(answer.reason, ExecutionReason::AwaitingReconcile);
        assert_eq!(answer.next, record, "the record is untouched");
        assert_eq!(
            answer.effects,
            vec![ExecutionEffect::RequestReconcile {
                reason: "IDENTITY_CONTRADICTION applied=F-1".to_string(),
            }]
        );
    }

    // The 20 shares are still named by `F-1` and the unnamed pool was never
    // opened, so a later `F-2` cannot be booked as new quantity behind it: the
    // order is still in recovery and refuses everything but reconciliation.
    let err = reduce_order(&record, &fill("F-2", 20, 10_000))
        .expect_err("UNKNOWN_RECOVERY is left only by reconciliation");
    assert!(matches!(err, ExecutionError::Refused(_)), "got {err:?}");
}

/// The honest answers still settle: naming the applied fill alone, and naming
/// it alongside a held one that the answer promotes.
#[test]
fn p1_astra_an_answer_that_names_the_applied_fill_settles() {
    let record = applied_twenty_in_recovery();

    let named = step(&record, resolved_twenty_counting(&["F-1"]));
    assert_eq!(named.reason, ExecutionReason::Reconciled);
    assert_eq!(named.next.state(), OrderState::Partial);
    assert_eq!(named.next.cumulative_filled(), shares(20));
    assert_eq!(named.next.unattributed_filled(), shares(0));
    assert!(named.effects.is_empty());

    // The same rule with a held fill on top of it: the answer names both, and
    // only the held one is promoted.
    let held = step(
        &late_fill_held(),
        resolved_partial_with_identity(60, &["F-1", "F-2"]),
    );
    assert_eq!(held.reason, ExecutionReason::Reconciled);
    assert_eq!(
        held.effects,
        vec![ExecutionEffect::AttributeFill {
            fill_id: FillId::new("F-2").expect("fill id"),
            qty: shares(20),
        }]
    );
    assert_eq!(held.next.unattributed_filled(), shares(0));
    assert!(held.next.pending_attribution().is_empty());
}

/// 정민님 결정 ⑦: an extended session takes only a SELL, and the session
/// rides the wire only when it is not REGULAR — an intent stored before reads
/// byte for byte as it did, and one for the after-market comes back with it.
#[test]
fn an_extended_session_takes_only_a_sell_and_rides_the_wire_only_when_set() {
    let buy = limit_intent(10);
    assert!(
        buy.clone()
            .with_session(stock_execution::OrderSession::KrxAfterMarket)
            .is_err(),
        "no new risk outside the regular session"
    );
    let regular = serde_json::to_value(&buy).expect("json");
    assert!(regular.get("session").is_none(), "{regular}");

    let sell = OrderIntent::new(
        "INT-0002",
        key(),
        "KR-ACCT-1",
        instrument(),
        Side::Sell,
        OrderKind::Market,
        TimeInForce::Day,
        shares(10),
        None,
        3,
        ScenarioPin::new("SC-1", 2).expect("scenario pin"),
        PackagePin::new("PKG-1", PACKAGE_HASH).expect("package pin"),
        "DEC-2",
    )
    .expect("intent")
    .with_session(stock_execution::OrderSession::KrxAfterMarket)
    .expect("a sell may go to the after-market");
    let json = serde_json::to_value(&sell).expect("json");
    assert_eq!(json["session"], "KRX_AFTER_MARKET");
    let back: OrderIntent = serde_json::from_value(json).expect("back");
    assert_eq!(back, sell);
    assert_eq!(
        back.session(),
        stock_execution::OrderSession::KrxAfterMarket
    );
}
