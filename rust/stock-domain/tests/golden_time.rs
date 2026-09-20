//! Golden 2 (S8A spec §3, §8-2.1, §8-2.2): PIT invariant, causal ordering,
//! deadline policy matrix.

use stock_domain::error::DomainError;
use stock_domain::time::{Clock, Deadline, DeadlineClass, MissPolicy, OrderingKey, Pit4};

fn key(engine_seq: u64, priority: u8, source_seq: u64, stable: &str) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: engine_seq,
        priority_class: priority,
        source_seq,
        stable_id: stable.to_string(),
    }
}

#[test]
fn pit4_accepts_non_decreasing_order() {
    let pit = Pit4::new(10, 20, 30, 40).expect("ordered");
    assert_eq!(pit.occurred_at_ns(), 10);
    assert_eq!(pit.available_at_ns(), 20);
    assert_eq!(pit.ingested_at_ns(), 30);
    assert_eq!(pit.decision_at_ns(), 40);
    // Equal timestamps are legal (same-instant delivery).
    assert!(Pit4::new(10, 10, 10, 10).is_ok());
}

#[test]
fn pit4_rejects_each_order_violation() {
    let cases = [
        (20, 10, 30, 40), // occurred > available
        (10, 30, 20, 40), // available > ingested
        (10, 20, 40, 30), // ingested > decision
    ];
    for (o, a, i, d) in cases {
        assert!(
            matches!(Pit4::new(o, a, i, d), Err(DomainError::PitOrderViolation)),
            "({o},{a},{i},{d}) must be rejected"
        );
    }
}

/// Serde must not be a side door around the constructor.
#[test]
fn pit4_cannot_be_smuggled_in_through_serde() {
    let good =
        r#"{"occurred_at_ns":10,"available_at_ns":20,"ingested_at_ns":30,"decision_at_ns":40}"#;
    let parsed: Pit4 = serde_json::from_str(good).expect("ordered");
    assert_eq!(parsed.decision_at_ns(), 40);

    let look_ahead =
        r#"{"occurred_at_ns":40,"available_at_ns":20,"ingested_at_ns":30,"decision_at_ns":40}"#;
    assert!(
        serde_json::from_str::<Pit4>(look_ahead).is_err(),
        "a look-ahead PIT must not deserialize"
    );

    // Round trip keeps the wire field names.
    let round: Pit4 =
        serde_json::from_str(&serde_json::to_string(&parsed).expect("serializable")).unwrap();
    assert_eq!(round, parsed);
}

#[test]
fn ordering_key_is_causal_not_chronological() {
    // Event B occurred later in wall-clock time but was delivered to the engine
    // first. Ordering must follow engine_delivery_seq, not any timestamp.
    let early_timestamp_late_delivery = key(9, 0, 100, "a");
    let late_timestamp_early_delivery = key(2, 0, 5, "b");
    assert!(late_timestamp_early_delivery < early_timestamp_late_delivery);

    let mut batch = [
        (key(9, 0, 100, "a"), 1_000_i64),
        (key(2, 0, 5, "b"), 9_000_i64),
    ];
    batch.sort_by(|l, r| l.0.cmp(&r.0));
    let timestamps: Vec<i64> = batch.iter().map(|(_, ts)| *ts).collect();
    assert_eq!(
        timestamps,
        vec![9_000, 1_000],
        "sorting by OrderingKey must not sort by timestamp"
    );
}

#[test]
fn ordering_key_tie_breaks_in_declared_precedence() {
    assert!(key(1, 0, 0, "z") < key(1, 1, 0, "a")); // priority_class beats stable_id
    assert!(key(1, 1, 0, "z") < key(1, 1, 1, "a")); // source_seq beats stable_id
    assert!(key(1, 1, 1, "a") < key(1, 1, 1, "b")); // stable_id last
}

/// One allowed policy per class, everything else refused (STRATEGY.md §3-5).
#[test]
fn deadline_policy_matrix_is_exhaustive() {
    let allowed: [(DeadlineClass, &[MissPolicy]); 5] = [
        (
            DeadlineClass::Discovery,
            &[MissPolicy::Skip, MissPolicy::Defer],
        ),
        (
            DeadlineClass::Candidate,
            &[MissPolicy::Stale, MissPolicy::Abstain],
        ),
        (DeadlineClass::Entry, &[MissPolicy::AbstainEntry]),
        (
            DeadlineClass::PmProtection,
            &[MissPolicy::FallbackProtection],
        ),
        (
            DeadlineClass::Reconciliation,
            &[MissPolicy::NewRiskBlockEscalate],
        ),
    ];

    for (class, policies) in allowed {
        for policy in MissPolicy::ALL {
            let result = Deadline::new(250, class, policy);
            if policies.contains(&policy) {
                let deadline = result
                    .unwrap_or_else(|err| panic!("{class} + {policy} must be allowed, got {err}"));
                assert_eq!(deadline.deadline_ms, 250);
                assert_eq!(deadline.class, class);
                assert_eq!(deadline.miss_policy, policy);
            } else {
                assert!(
                    matches!(result, Err(DomainError::DeadlinePolicyViolation)),
                    "{class} + {policy} must be refused"
                );
            }
        }
    }
}

/// The rule that motivates the matrix: protection may degrade, never abstain.
#[test]
fn pm_protection_can_never_abstain() {
    for policy in [MissPolicy::Abstain, MissPolicy::AbstainEntry] {
        assert!(matches!(
            Deadline::new(250, DeadlineClass::PmProtection, policy),
            Err(DomainError::DeadlinePolicyViolation)
        ));
    }
    assert!(
        Deadline::new(
            250,
            DeadlineClass::PmProtection,
            MissPolicy::FallbackProtection
        )
        .is_ok()
    );
}

/// Serde is held to the same matrix as the constructor.
#[test]
fn a_forbidden_deadline_policy_cannot_arrive_through_serde() {
    let legal = Deadline::new(
        250,
        DeadlineClass::PmProtection,
        MissPolicy::FallbackProtection,
    )
    .expect("allowed");
    let json = serde_json::to_string(&legal).expect("serializable");
    assert_eq!(
        serde_json::from_str::<Deadline>(&json).expect("round trip"),
        legal
    );

    let smuggled = json.replace("FALLBACK_PROTECTION", "ABSTAIN");
    assert!(
        serde_json::from_str::<Deadline>(&smuggled).is_err(),
        "PM_PROTECTION must not be able to abstain via a stored payload"
    );
}

#[test]
fn clock_and_class_codes_are_stable() {
    assert_eq!(Clock::Event.code(), "EVENT");
    assert_eq!(Clock::Knowledge.code(), "KNOWLEDGE");
    assert_eq!(Clock::Engine.code(), "ENGINE");
    assert_eq!(DeadlineClass::PmProtection.code(), "PM_PROTECTION");
    assert_eq!(
        MissPolicy::NewRiskBlockEscalate.code(),
        "NEW_RISK_BLOCK_ESCALATE"
    );
}
