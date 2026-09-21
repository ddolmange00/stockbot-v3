//! Capital reservation goldens — the two axes of owner decision 2
//! (`GPT-REPLY-8c-0002` §2).
//!
//! Axis A is the claim class, axis B is the saga. The tests below assert that
//! they really are two axes (the legal saga transitions do not depend on the
//! class), that `UNKNOWN` never releases capital, and that a partial fill
//! commits only what filled.

use stock_domain::numeric::{Money, Price, Qty};
use stock_position::capital::hard_reserved_notional;
use stock_position::{PositionError, Reservation, ReservationClass, SagaState};

const SCALE: u8 = 2;

fn price(raw: i64) -> Price {
    Price::new(raw, SCALE).expect("price")
}

fn shares(raw: i64) -> Qty {
    Qty::new(raw, 0).expect("qty")
}

fn money(raw: i64) -> Money {
    Money::new(raw, SCALE).expect("money")
}

fn submitted(class: ReservationClass, qty: i64) -> Reservation {
    Reservation::new(class, shares(qty), price(10_000))
        .expect("reservation")
        .transition(SagaState::Prepared)
        .expect("prepared")
        .transition(SagaState::Submitting)
        .expect("submitting")
}

/// The saga vocabulary is exactly the ten states owner decision 2 lists, with
/// the class vocabulary kept separate.
#[test]
fn two_axes_carry_their_own_vocabularies() {
    assert_eq!(SagaState::ALL.len(), 10);
    assert_eq!(ReservationClass::ALL.len(), 3);
    assert_eq!(SagaState::Unknown.code(), "UNKNOWN");
    assert_eq!(ReservationClass::HardReserved.code(), "HARD_RESERVED");
}

/// Releasing capital because the broker stopped answering is forbidden.
#[test]
fn unknown_cannot_release() {
    let unknown = submitted(ReservationClass::HardReserved, 100)
        .transition(SagaState::Unknown)
        .expect("unknown");

    assert_eq!(
        unknown
            .transition(SagaState::Released)
            .expect_err("release under unknown"),
        PositionError::ReleaseUnderUnknown
    );
    assert_eq!(
        unknown
            .release_remainder(shares(100))
            .expect_err("remainder release under unknown"),
        PositionError::ReleaseUnderUnknown
    );
}

/// From `UNKNOWN` the only way forward is the recovery lock.
#[test]
fn unknown_only_reaches_recovery_lock() {
    for target in SagaState::ALL {
        let allowed = SagaState::Unknown.can_transition(target);
        assert_eq!(
            allowed,
            target == SagaState::RecoveryLock,
            "UNKNOWN -> {target} must be {}",
            target == SagaState::RecoveryLock
        );
    }
}

/// The recovery lock resolves only through a reconciliation outcome.
#[test]
fn recovery_lock_resolves_only_through_reconciliation() {
    let expected = [
        SagaState::Partial,
        SagaState::Committed,
        SagaState::Released,
    ];
    for target in SagaState::ALL {
        assert_eq!(
            SagaState::RecoveryLock.can_transition(target),
            expected.contains(&target),
            "RECOVERY_LOCK -> {target}"
        );
    }
}

/// A partial fill commits the filled quantity and leaves the rest reserved.
#[test]
fn partial_commits_filled_and_keeps_remainder_reserved() {
    let partial = submitted(ReservationClass::HardReserved, 100)
        .commit_filled(shares(40))
        .expect("partial fill");

    assert_eq!(partial.saga(), SagaState::Partial);
    assert_eq!(partial.committed_qty(), shares(40));
    assert_eq!(partial.reserved_qty(), shares(60));
}

/// An acknowledged cancel releases the unfilled remainder and nothing else.
#[test]
fn cancel_ack_releases_only_the_unfilled_remainder() {
    let released = submitted(ReservationClass::HardReserved, 100)
        .commit_filled(shares(40))
        .expect("partial fill")
        .release_remainder(shares(60))
        .expect("cancel acknowledged");

    assert_eq!(released.committed_qty(), shares(40));
    assert_eq!(released.reserved_qty(), shares(0));
    assert_eq!(released.saga(), SagaState::Committed);
}

/// Filling everything commits the whole reservation.
#[test]
fn full_fill_commits_the_reservation() {
    let committed = submitted(ReservationClass::ConditionalClaim, 100)
        .commit_filled(shares(100))
        .expect("full fill");

    assert_eq!(committed.saga(), SagaState::Committed);
    assert_eq!(committed.reserved_qty(), shares(0));
    assert!(committed.saga().is_terminal());
}

/// A fill larger than the reservation is a refusal, not a clamp: silently
/// absorbing it would hide a duplicate fill.
#[test]
fn fill_larger_than_the_reservation_is_refused() {
    let err = submitted(ReservationClass::HardReserved, 100)
        .commit_filled(shares(101))
        .expect_err("over-fill");
    assert!(matches!(err, PositionError::InvalidField { .. }));
}

/// The two axes are independent: the legal saga transitions are identical for
/// every class, and changing the class does not move the saga.
#[test]
fn class_axis_is_independent_of_saga_axis() {
    // The same operations, run against each class, walk the same saga path.
    let walks: Vec<Vec<SagaState>> = ReservationClass::ALL
        .iter()
        .map(|class| {
            let submitting = submitted(*class, 100);
            let partial = submitting.commit_filled(shares(40)).expect("partial fill");
            let settled = partial
                .release_remainder(shares(60))
                .expect("cancel acknowledged");
            let unknown = submitting
                .transition(SagaState::Unknown)
                .expect("broker silence");
            vec![
                submitting.saga(),
                partial.saga(),
                settled.saga(),
                unknown.saga(),
            ]
        })
        .collect();
    assert_eq!(walks[0], walks[1]);
    assert_eq!(walks[1], walks[2]);

    let submitting = submitted(ReservationClass::ConditionalClaim, 100);
    let promoted = submitting
        .promote_class(ReservationClass::HardReserved)
        .expect("promotion");
    assert_eq!(promoted.saga(), SagaState::Submitting);
    assert_eq!(promoted.class(), ReservationClass::HardReserved);
    assert_eq!(promoted.reserved_qty(), submitting.reserved_qty());
}

// ── GPT-AUTO-CHECK-8c-0003 P0-2 — the class axis is one-way ─────────────────

/// Demoting a `HARD_RESERVED` claim would free locked cash without any broker
/// fact saying the order is gone. The domain rule refuses it, and the
/// `stock-position` boundary has no second door that skips the rule: the class
/// and the locked cash both stay exactly where they were.
#[test]
fn p0_2_hard_reserved_cannot_be_demoted() {
    let live = Reservation::new(ReservationClass::HardReserved, shares(10), price(10_000))
        .expect("reservation")
        .transition(SagaState::Prepared)
        .expect("prepared");
    assert_eq!(
        live.hard_reserved_notional().expect("locked"),
        money(100_000)
    );

    for demotion in [
        ReservationClass::Opportunistic,
        ReservationClass::ConditionalClaim,
        ReservationClass::HardReserved,
    ] {
        let err = live
            .promote_class(demotion)
            .expect_err("HARD_RESERVED is terminal on the class axis");
        assert!(matches!(err, PositionError::Domain(_)), "{err}");
    }

    assert_eq!(live.class(), ReservationClass::HardReserved);
    assert_eq!(live.saga(), SagaState::Prepared);
    assert_eq!(
        live.hard_reserved_notional().expect("locked"),
        money(100_000)
    );
}

/// A conditional claim is promoted to `HARD_RESERVED` exactly once — which is
/// what starts the cash deduction — and cannot walk back down afterwards.
#[test]
fn p0_2_claim_promotes_to_hard_reserved_once() {
    let claim = Reservation::new(
        ReservationClass::ConditionalClaim,
        shares(10),
        price(10_000),
    )
    .expect("reservation")
    .transition(SagaState::Prepared)
    .expect("prepared");
    assert_eq!(claim.hard_reserved_notional().expect("claim"), money(0));

    let hard = claim
        .promote_class(ReservationClass::HardReserved)
        .expect("one-way promotion");
    assert_eq!(hard.class(), ReservationClass::HardReserved);
    assert_eq!(hard.saga(), SagaState::Prepared);
    assert_eq!(
        hard.hard_reserved_notional().expect("locked"),
        money(100_000)
    );

    let err = hard
        .promote_class(ReservationClass::ConditionalClaim)
        .expect_err("the promotion does not reverse");
    assert!(matches!(err, PositionError::Domain(_)), "{err}");
    assert_eq!(
        hard.hard_reserved_notional().expect("still locked"),
        money(100_000)
    );
}

/// A recovery lock may only ever shrink, and only while it stays locked.
/// Growing one would invent a claim on cash that no order ever made.
#[test]
fn p0_1_recovery_lock_retention_shrinks_but_never_grows() {
    let locked = submitted(ReservationClass::HardReserved, 80)
        .transition(SagaState::Unknown)
        .expect("unknown")
        .transition(SagaState::RecoveryLock)
        .expect("recovery lock");

    let retained = locked
        .retain_locked(shares(10), shares(0))
        .expect("shrink to the omitted remainder");
    assert_eq!(retained.saga(), SagaState::RecoveryLock);
    assert_eq!(retained.reserved_qty(), shares(10));
    assert_eq!(
        retained.hard_reserved_notional().expect("still locked"),
        money(100_000)
    );

    assert!(matches!(
        retained
            .retain_locked(shares(11), shares(0))
            .expect_err("a lock cannot grow"),
        PositionError::InvalidField { .. }
    ));
    assert!(matches!(
        submitted(ReservationClass::HardReserved, 80)
            .retain_locked(shares(10), shares(0))
            .expect_err("only a locked reservation is retained"),
        PositionError::IllegalSagaTransition { .. }
    ));
}

/// Available cash is reduced by `HARD_RESERVED` and by nothing else.
#[test]
fn hard_reserved_is_the_only_cash_deduction() {
    let hard = submitted(ReservationClass::HardReserved, 10);
    let conditional = submitted(ReservationClass::ConditionalClaim, 10);
    let opportunistic = submitted(ReservationClass::Opportunistic, 10);

    assert_eq!(hard.hard_reserved_notional().expect("hard"), money(100_000));
    assert_eq!(
        conditional.hard_reserved_notional().expect("conditional"),
        money(0)
    );
    assert_eq!(
        opportunistic
            .hard_reserved_notional()
            .expect("opportunistic"),
        money(0)
    );
    assert_eq!(
        hard_reserved_notional(&[hard, conditional, opportunistic], SCALE).expect("total"),
        money(100_000)
    );
}

/// Terminal saga states accept nothing further.
#[test]
fn terminal_states_accept_nothing() {
    for terminal in [SagaState::Committed, SagaState::Released] {
        assert!(terminal.is_terminal());
        for target in SagaState::ALL {
            assert!(
                !terminal.can_transition(target),
                "{terminal} -> {target} must be refused"
            );
        }
    }
}

/// A rejected order returns its capital through an explicit release step.
#[test]
fn reject_releases_through_an_explicit_step() {
    let rejected = submitted(ReservationClass::HardReserved, 100)
        .transition(SagaState::Reject)
        .expect("reject");

    assert_eq!(
        rejected
            .transition(SagaState::Committed)
            .expect_err("reject cannot commit"),
        PositionError::IllegalSagaTransition {
            from: SagaState::Reject,
            to: SagaState::Committed,
        }
    );
    assert_eq!(
        rejected
            .transition(SagaState::Released)
            .expect("reject releases")
            .saga(),
        SagaState::Released
    );
}

// ── GPT-AUTO-CHECK-0002 P0-2 — deserialization cannot bypass the constructor ─

fn from_json(json: &str) -> Result<Reservation, serde_json::Error> {
    serde_json::from_str::<Reservation>(json)
}

fn wire(saga: &str, reserved: i64, committed: i64, unit_price: i64) -> String {
    format!(
        r#"{{"class":"HARD_RESERVED","saga":"{saga}",
            "reserved_qty":{{"raw":{reserved},"scale":0}},
            "committed_qty":{{"raw":{committed},"scale":0}},
            "unit_price":{{"raw":{unit_price},"scale":2}}}}"#
    )
}

/// A valid reservation round-trips through JSON unchanged.
#[test]
fn serde_round_trips_a_valid_reservation() {
    let original = submitted(ReservationClass::HardReserved, 100);
    let json = serde_json::to_string(&original).expect("serialize");
    let restored = from_json(&json).expect("deserialize");
    assert_eq!(restored, original);
}

/// A negative reserved quantity cannot arrive from the wire.
#[test]
fn serde_rejects_negative_reserved_qty() {
    assert!(from_json(&wire("SUBMITTING", -100, 0, 10_000)).is_err());
}

/// A negative committed quantity cannot arrive from the wire.
#[test]
fn serde_rejects_negative_committed_qty() {
    assert!(from_json(&wire("PARTIAL", 10, -5, 10_000)).is_err());
}

/// A non-positive unit price cannot arrive from the wire: it would make the
/// locked cash figure zero or negative.
#[test]
fn serde_rejects_non_positive_unit_price() {
    assert!(from_json(&wire("SUBMITTING", 100, 0, 0)).is_err());
    assert!(from_json(&wire("SUBMITTING", 100, 0, -10_000)).is_err());
}

/// A terminal `RELEASED` row that still carries reserved shares is the exact
/// shape that made `hard_reserved_notional` under-report locked capital.
#[test]
fn serde_rejects_terminal_released_with_reserved_qty() {
    assert!(from_json(&wire("RELEASED", 100, 0, 10_000)).is_err());
    assert!(from_json(&wire("RELEASED", 0, 40, 10_000)).is_err());
}

/// A terminal `COMMITTED` row must have deployed something and released
/// everything else.
#[test]
fn serde_rejects_inconsistent_committed_rows() {
    assert!(from_json(&wire("COMMITTED", 10, 40, 10_000)).is_err());
    assert!(from_json(&wire("COMMITTED", 0, 0, 10_000)).is_err());
}

/// `PARTIAL` means something is still outstanding; `REQUESTED` means nothing
/// has been committed yet.
#[test]
fn serde_rejects_saga_quantity_contradictions() {
    assert!(from_json(&wire("PARTIAL", 0, 40, 10_000)).is_err());
    assert!(from_json(&wire("REQUESTED", 100, 40, 10_000)).is_err());
    assert!(from_json(&wire("SUBMITTING", 100, 40, 10_000)).is_err());
}

/// A fractional quantity scale is refused: shares are whole.
#[test]
fn serde_rejects_fractional_quantities() {
    let json = r#"{"class":"HARD_RESERVED","saga":"SUBMITTING",
        "reserved_qty":{"raw":1005,"scale":1},
        "committed_qty":{"raw":0,"scale":0},
        "unit_price":{"raw":10000,"scale":2}}"#;
    assert!(from_json(json).is_err());
}

/// An unknown field is refused rather than ignored.
#[test]
fn serde_rejects_unknown_fields() {
    let json = r#"{"class":"HARD_RESERVED","saga":"SUBMITTING",
        "reserved_qty":{"raw":100,"scale":0},
        "committed_qty":{"raw":0,"scale":0},
        "unit_price":{"raw":10000,"scale":2},
        "expired":true}"#;
    assert!(from_json(json).is_err());
}

/// A deserialized row reports the same locked cash as an in-process one — the
/// property the bypass broke.
#[test]
fn deserialized_rows_report_the_same_locked_cash() {
    let restored = from_json(&wire("SUBMITTING", 100, 0, 10_000)).expect("valid row");
    assert_eq!(
        restored.hard_reserved_notional().expect("locked"),
        submitted(ReservationClass::HardReserved, 100)
            .hard_reserved_notional()
            .expect("locked")
    );
}
