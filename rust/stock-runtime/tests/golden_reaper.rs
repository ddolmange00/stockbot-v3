//! Orphan reaper goldens (`plan/impl/IMP-60-HUMAN-OPS.md` §11,
//! `plan/OPS.md` OPS-17).
//!
//! The row worth pinning is the whole truth table. §11 allows a kill when the
//! lease has expired **and** the parent is gone **and** the ownership matches,
//! so the interesting assertion is not that the reap case works — it is that
//! the other seven cells do **not**, each with the reason named. That is
//! `IMP-60`'s "orphan reaper ownership test".
//!
//! The second row is negative in a different way: the record's serialized shape
//! is exactly §11's six axes. A reaper that could see a process name could be
//! asked to kill by process name, and "무조건 python/node kill 금지" would then
//! be a policy rather than a property.

use stock_domain::sqlite::{LEASE_TTL_NS, LeasePolicy};
use stock_runtime::error::RuntimeError;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::reaper::{
    CHILD_RECORD_AXES, ChildRecord, ChildRecordWire, CommandHash, KeepReason, LeaseId, Pid,
    ReapDecision, decide,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

const SECOND: i64 = 1_000_000_000;
const START_NS: i64 = 1_000 * SECOND;

fn child(owner: ServiceKind, heartbeat_ns: i64) -> ChildRecord {
    ChildRecord::new(
        owner,
        Pid::new(4_812).expect("pid"),
        START_NS,
        LeaseId::new("lease-4812").expect("lease id"),
        heartbeat_ns,
        CommandHash::new("c0ffee").expect("command hash"),
    )
    .expect("child record")
}

/// A heartbeat whose age at `now_ns` is exactly `age_ns`.
fn aged(owner: ServiceKind, now_ns: i64, age_ns: i64) -> ChildRecord {
    child(owner, now_ns - age_ns)
}

// ── §11 the three conditions ────────────────────────────────────────────────

#[test]
fn only_the_cell_where_all_three_conditions_hold_reaps() {
    let now_ns = START_NS + 600 * SECOND;
    let mut reaped = 0;
    for lease_expired in [false, true] {
        for parent_alive in [true, false] {
            for owned in [false, true] {
                let owner = if owned {
                    ServiceKind::Runtime
                } else {
                    ServiceKind::Execd
                };
                let age_ns = if lease_expired {
                    LEASE_TTL_NS + SECOND
                } else {
                    SECOND
                };
                let record = aged(owner, now_ns, age_ns);
                let decision = decide(
                    &record,
                    ServiceKind::Runtime,
                    parent_alive,
                    now_ns,
                    LEASE_TTL_NS,
                )
                .expect("decision");
                let all_three = lease_expired && !parent_alive && owned;
                assert_eq!(
                    decision.is_reap(),
                    all_three,
                    "lease_expired={lease_expired} parent_alive={parent_alive} owned={owned}"
                );
                if all_three {
                    reaped += 1;
                    continue;
                }
                let reason = decision
                    .keep_reason()
                    .expect("a kept child names its reason");
                let expected = if !owned {
                    "NOT_OWNED"
                } else if parent_alive {
                    "PARENT_ALIVE"
                } else {
                    "LEASE_LIVE"
                };
                assert_eq!(reason.code(), expected);
            }
        }
    }
    assert_eq!(reaped, 1, "exactly one of the eight cells may reap");
}

#[test]
fn ownership_outranks_every_other_objection() {
    let now_ns = START_NS + 600 * SECOND;
    let foreign = aged(ServiceKind::Execd, now_ns, LEASE_TTL_NS + SECOND);
    let decision =
        decide(&foreign, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS).expect("decision");
    assert_eq!(
        decision,
        ReapDecision::Keep(KeepReason::NotOwned {
            owner: ServiceKind::Execd,
            supervisor: ServiceKind::Runtime,
        })
    );
}

#[test]
fn the_lease_boundary_is_the_one_stock_domain_uses() {
    let now_ns = START_NS + 600 * SECOND;
    let policy = LeasePolicy::DEFAULT;

    let exactly_ttl = aged(ServiceKind::Runtime, now_ns, LEASE_TTL_NS);
    assert!(
        policy
            .is_live(exactly_ttl.heartbeat_ns(), now_ns)
            .expect("is_live")
    );
    let decision = decide(
        &exactly_ttl,
        ServiceKind::Runtime,
        false,
        now_ns,
        LEASE_TTL_NS,
    )
    .expect("decision");
    assert_eq!(
        decision,
        ReapDecision::Keep(KeepReason::LeaseLive {
            age_ns: LEASE_TTL_NS,
            ttl_ns: LEASE_TTL_NS,
        })
    );

    let one_past = aged(ServiceKind::Runtime, now_ns, LEASE_TTL_NS + 1);
    assert!(
        !policy
            .is_live(one_past.heartbeat_ns(), now_ns)
            .expect("is_live")
    );
    assert!(
        decide(&one_past, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS)
            .expect("decision")
            .is_reap()
    );
}

#[test]
fn a_heartbeat_from_the_future_keeps_the_child() {
    let now_ns = START_NS + 600 * SECOND;
    let record = child(ServiceKind::Runtime, now_ns + 5 * SECOND);
    let decision =
        decide(&record, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS).expect("decision");
    assert_eq!(
        decision,
        ReapDecision::Keep(KeepReason::ClockIncident {
            ahead_ns: 5 * SECOND,
        })
    );
}

/// A start time in the future cannot hide behind a plausible heartbeat: the
/// record invariant (`heartbeat_ns >= start_time_ns`) drags the heartbeat into
/// the future with it, and the heartbeat is the axis [`decide`] reads.
#[test]
fn a_start_time_from_the_future_keeps_the_child() {
    let now_ns = START_NS - SECOND;
    let record = child(ServiceKind::Runtime, START_NS);
    assert!(record.start_time_ns() > now_ns);
    let decision =
        decide(&record, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS).expect("decision");
    assert_eq!(
        decision,
        ReapDecision::Keep(KeepReason::ClockIncident { ahead_ns: SECOND })
    );
    // A child registered at its own start time holds a lease of age zero.
    let fresh = child(ServiceKind::Runtime, START_NS);
    assert_eq!(
        decide(&fresh, ServiceKind::Runtime, false, START_NS, LEASE_TTL_NS).expect("decision"),
        ReapDecision::Keep(KeepReason::LeaseLive {
            age_ns: 0,
            ttl_ns: LEASE_TTL_NS,
        })
    );
}

#[test]
fn a_clock_incident_is_not_an_error_and_never_a_reap() {
    let now_ns = START_NS + 10 * SECOND;
    let record = child(ServiceKind::Runtime, now_ns + SECOND);
    let decision =
        decide(&record, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS).expect("decision");
    assert!(!decision.is_reap());
    assert_eq!(
        record.lease_age_ns(now_ns).expect_err("age is unusable"),
        RuntimeError::ClockRegression {
            field: "ChildRecord.heartbeat_ns",
            now_ns,
            previous_ns: now_ns + SECOND,
        }
    );
}

#[test]
fn the_decision_is_pure_and_repeats_itself() {
    let now_ns = START_NS + 600 * SECOND;
    let record = aged(ServiceKind::Runtime, now_ns, LEASE_TTL_NS + SECOND);
    let first =
        decide(&record, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS).expect("decision");
    let second =
        decide(&record, ServiceKind::Runtime, false, now_ns, LEASE_TTL_NS).expect("decision");
    assert_eq!(first, second);
    assert!(first.is_reap());
}

// ── refusals ────────────────────────────────────────────────────────────────

#[test]
fn a_non_positive_ttl_is_refused_rather_than_expiring_everything() {
    let now_ns = START_NS + 600 * SECOND;
    let record = aged(ServiceKind::Runtime, now_ns, SECOND);
    for ttl in [0, -1] {
        let refused = decide(&record, ServiceKind::Runtime, false, now_ns, ttl)
            .expect_err("a TTL that expires on issue is the unconditional kill §11 forbids");
        assert!(matches!(refused, RuntimeError::InvalidField { .. }));
    }
}

#[test]
fn a_negative_now_is_refused() {
    let record = child(ServiceKind::Runtime, START_NS);
    assert!(matches!(
        decide(&record, ServiceKind::Runtime, false, -1, LEASE_TTL_NS),
        Err(RuntimeError::InvalidField { .. })
    ));
}

#[test]
fn a_record_that_cannot_identify_a_process_is_refused() {
    assert!(matches!(
        Pid::new(0),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        LeaseId::new("  "),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        CommandHash::new(""),
        Err(RuntimeError::InvalidField { .. })
    ));
    let heartbeat_before_start = ChildRecord::new(
        ServiceKind::Runtime,
        Pid::new(7).expect("pid"),
        START_NS,
        LeaseId::new("lease-7").expect("lease id"),
        START_NS - 1,
        CommandHash::new("beef").expect("command hash"),
    );
    assert!(matches!(
        heartbeat_before_start,
        Err(RuntimeError::InvalidField { .. })
    ));
}

#[test]
fn a_heartbeat_cannot_move_backwards() {
    let mut record = child(ServiceKind::Runtime, START_NS + SECOND);
    let refused = record
        .heartbeat(START_NS)
        .expect_err("a heartbeat older than the last one is a clock incident");
    assert!(matches!(refused, RuntimeError::ClockRegression { .. }));
    assert_eq!(record.heartbeat_ns(), START_NS + SECOND);
    record.heartbeat(START_NS + 2 * SECOND).expect("heartbeat");
    assert_eq!(record.heartbeat_ns(), START_NS + 2 * SECOND);
}

// ── identity ────────────────────────────────────────────────────────────────

#[test]
fn a_reused_pid_is_not_the_same_child() {
    let record = child(ServiceKind::Runtime, START_NS);
    let pid = record.pid();
    assert!(record.matches_observed(pid, START_NS));
    assert!(
        !record.matches_observed(pid, START_NS + 1),
        "same pid, later start time: the OS handed the number to someone else"
    );
    assert!(!record.matches_observed(Pid::new(9_999).expect("pid"), START_NS));
}

#[test]
fn the_record_carries_exactly_the_six_axes_of_section_11() {
    let record = child(ServiceKind::Execd, START_NS);
    let json = serde_json::to_value(&record).expect("serialize");
    let object = json.as_object().expect("object");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    let mut expected: Vec<&str> = CHILD_RECORD_AXES.to_vec();
    expected.sort_unstable();
    assert_eq!(keys, expected);
    // Nothing name-shaped exists to judge by.
    for forbidden in [
        "name",
        "process_name",
        "image_name",
        "executable",
        "command_line",
        "cmdline",
    ] {
        assert!(
            !object.contains_key(forbidden),
            "{forbidden} must not exist"
        );
    }
}

#[test]
fn a_child_record_round_trips_through_json() {
    let record = child(ServiceKind::Surface, START_NS + 3 * SECOND);
    let json = serde_json::to_string(&record).expect("serialize");
    let parsed: ChildRecord = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, record);
    assert_eq!(parsed.owner_service(), ServiceKind::Surface);
    assert_eq!(parsed.lease_id().as_str(), "lease-4812");
    assert_eq!(parsed.command_hash().as_str(), "c0ffee");
}

#[test]
fn an_invalid_record_is_refused_on_the_wire_too() {
    let wire = ChildRecordWire {
        owner_service: ServiceKind::Runtime,
        pid: 0,
        start_time_ns: START_NS,
        lease_id: "lease".to_string(),
        heartbeat_ns: START_NS,
        command_hash: "hash".to_string(),
    };
    assert!(matches!(
        ChildRecord::try_from(wire),
        Err(RuntimeError::InvalidField { .. })
    ));
    let json = r#"{"owner_service":"STOCK_RUNTIME","pid":12,"start_time_ns":5,"lease_id":"l","heartbeat_ns":5,"command_hash":"h","process_name":"python.exe"}"#;
    let refused = serde_json::from_str::<ChildRecord>(json)
        .expect_err("a seventh axis is not silently accepted");
    assert!(refused.to_string().contains("process_name"));
}

#[test]
fn a_decision_round_trips_through_json() {
    let now_ns = START_NS + 600 * SECOND;
    let kept = decide(
        &aged(ServiceKind::Runtime, now_ns, SECOND),
        ServiceKind::Runtime,
        false,
        now_ns,
        LEASE_TTL_NS,
    )
    .expect("decision");
    let json = serde_json::to_string(&kept).expect("serialize");
    let parsed: ReapDecision = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, kept);
    assert!(json.contains("LEASE_LIVE"));

    let reaped = decide(
        &aged(ServiceKind::Runtime, now_ns, LEASE_TTL_NS + SECOND),
        ServiceKind::Runtime,
        false,
        now_ns,
        LEASE_TTL_NS,
    )
    .expect("decision");
    let json = serde_json::to_string(&reaped).expect("serialize");
    assert_eq!(json, "\"REAP\"");
}
