//! Service lifecycle goldens (`plan/impl/IMP-60-HUMAN-OPS.md` §8~§10,
//! `aibrain/intake/IN-0041.md`, `plan/OPS.md` OPS-17).
//!
//! Two acceptance rows drive this file. "service start random order no
//! premature Ready" is proved by walking **every** arrival order of the
//! readiness statements — all 120 permutations for the runtime and all 24 for
//! execd — and asserting the service is not `READY` until the last statement
//! lands, whichever one that is. "graceful shutdown pending order safety" is
//! proved by attempting the lease release with work outstanding and showing the
//! plan does not move.
//!
//! The rest pin the refusals: a step skipped, a step repeated, evidence arriving
//! after the drain began, a stale observation overwriting a fresh one. Every one
//! of them also asserts the state is unchanged, because an error that half-moved
//! a state machine is worse than no error at all.

use stock_runtime::alert::EvidenceRef;
use stock_runtime::error::RuntimeError;
use stock_runtime::lifecycle::{
    ConditionStatement, ConditionStatus, EXECD_READY_CONDITIONS, EXECD_SHUTDOWN_STEPS,
    MissingReason, PendingWork, RUNTIME_READY_CONDITIONS, RUNTIME_SHUTDOWN_STEPS, ReadyCondition,
    ReadyEvidence, SURFACE_SHUTDOWN_STEPS, ServiceFsm, ServiceKind, ServiceState, ShutdownStep,
};

// ── fixtures ─────────────────────────────────────────────────────────────────

const SECOND: i64 = 1_000_000_000;

fn evidence_ref(tag: &str) -> EvidenceRef {
    EvidenceRef::new(tag).expect("evidence ref")
}

fn met(condition: ReadyCondition, at_ns: i64) -> ConditionStatement {
    ConditionStatement::new(
        condition,
        ConditionStatus::Met,
        evidence_ref(&format!("probe://{}", condition.code())),
        at_ns,
    )
    .expect("statement")
}

fn not_met(condition: ReadyCondition, at_ns: i64) -> ConditionStatement {
    ConditionStatement::new(
        condition,
        ConditionStatus::NotMet,
        evidence_ref(&format!("probe://{}#failed", condition.code())),
        at_ns,
    )
    .expect("statement")
}

/// Every arrival order of a condition list (Heap's algorithm).
fn permutations(items: &[ReadyCondition]) -> Vec<Vec<ReadyCondition>> {
    fn walk(items: &mut Vec<ReadyCondition>, k: usize, out: &mut Vec<Vec<ReadyCondition>>) {
        if k == 1 {
            out.push(items.clone());
            return;
        }
        for index in 0..k {
            walk(items, k - 1, out);
            if k.is_multiple_of(2) {
                items.swap(index, k - 1);
            } else {
                items.swap(0, k - 1);
            }
        }
    }
    let mut items = items.to_vec();
    let mut out = Vec::new();
    let count = items.len();
    walk(&mut items, count, &mut out);
    out
}

/// A service driven to `READY` by stating every condition it requires.
fn ready_service(kind: ServiceKind) -> (ServiceFsm, ReadyEvidence) {
    let mut fsm = ServiceFsm::new(kind);
    let mut evidence = ReadyEvidence::new(kind);
    for (index, condition) in kind.required_conditions().iter().enumerate() {
        evidence
            .record(met(*condition, index as i64 * SECOND))
            .expect("record");
    }
    let step = fsm.observe(&evidence, 10 * SECOND).expect("observe");
    assert_eq!(step.state, ServiceState::Ready);
    (fsm, evidence)
}

// ── §8 readiness conditions ─────────────────────────────────────────────────

#[test]
fn runtime_ready_conditions_are_the_five_of_section_8() {
    assert_eq!(
        ServiceKind::Runtime
            .required_conditions()
            .iter()
            .map(|condition| condition.code())
            .collect::<Vec<_>>(),
        vec![
            "SCHEMA_MIGRATION_DONE",
            "STATE_RECOVERED",
            "CALENDAR_LOADED",
            "COMMON_TRUTH_HEALTH",
            "EXECD_HANDSHAKE",
        ]
    );
    assert_eq!(RUNTIME_READY_CONDITIONS.len(), 5);
}

#[test]
fn execd_ready_conditions_are_the_four_of_section_8() {
    assert_eq!(
        ServiceKind::Execd
            .required_conditions()
            .iter()
            .map(|condition| condition.code())
            .collect::<Vec<_>>(),
        vec![
            "CREDENTIAL_HEALTH",
            "BROKER_READ",
            "RECONCILE",
            "EXECUTION_MODE_LOADED",
        ]
    );
    assert_eq!(EXECD_READY_CONDITIONS.len(), 4);
}

#[test]
fn every_condition_belongs_to_exactly_one_service() {
    for condition in ReadyCondition::ALL {
        let owners: Vec<ServiceKind> = ServiceKind::ALL
            .into_iter()
            .filter(|kind| kind.required_conditions().contains(&condition))
            .collect();
        assert_eq!(owners.len(), 1, "{condition} is owned by {owners:?}");
    }
}

/// `IMP-60` §1: "surface 장애는 core trading 을 멈추지 않는다". At kernel level
/// that is a statement about the runtime's condition set: it names nothing the
/// surface owns, so no surface observation can exist that lowers core readiness.
#[test]
fn runtime_readiness_does_not_depend_on_the_surface() {
    let surface_conditions = ServiceKind::Surface.required_conditions();
    assert!(surface_conditions.is_empty());
    for condition in ServiceKind::Runtime.required_conditions() {
        assert!(!surface_conditions.contains(condition));
    }
    // And a ready runtime cannot be moved by anything the surface does: the only
    // input `observe` takes is evidence of its own kind.
    let (mut runtime, evidence) = ready_service(ServiceKind::Runtime);
    let surface_evidence = ReadyEvidence::new(ServiceKind::Surface);
    let refused = runtime
        .observe(&surface_evidence, 20 * SECOND)
        .expect_err("surface evidence must not be accepted by the runtime");
    assert!(matches!(refused, RuntimeError::InvalidField { .. }));
    assert_eq!(runtime.state(), ServiceState::Ready);
    assert_eq!(
        runtime
            .observe(&evidence, 21 * SECOND)
            .expect("observe")
            .state,
        ServiceState::Ready
    );
}

// ── §9 no premature Ready, any arrival order ────────────────────────────────

#[test]
fn runtime_reaches_ready_only_on_the_last_statement_in_every_arrival_order() {
    let orders = permutations(&RUNTIME_READY_CONDITIONS);
    assert_eq!(orders.len(), 120);
    for order in orders {
        let mut fsm = ServiceFsm::new(ServiceKind::Runtime);
        let mut evidence = ReadyEvidence::new(ServiceKind::Runtime);
        for (index, condition) in order.iter().enumerate() {
            let at_ns = index as i64 * SECOND;
            evidence.record(met(*condition, at_ns)).expect("record");
            let step = fsm.observe(&evidence, at_ns).expect("observe");
            if index + 1 == order.len() {
                assert_eq!(step.state, ServiceState::Ready, "order {order:?}");
                assert!(step.missing.is_empty());
            } else {
                assert_eq!(step.state, ServiceState::Recovering, "order {order:?}");
                assert_eq!(step.missing.len(), order.len() - index - 1);
            }
        }
    }
}

#[test]
fn execd_reaches_ready_only_on_the_last_statement_in_every_arrival_order() {
    let orders = permutations(&EXECD_READY_CONDITIONS);
    assert_eq!(orders.len(), 24);
    for order in orders {
        let mut fsm = ServiceFsm::new(ServiceKind::Execd);
        let mut evidence = ReadyEvidence::new(ServiceKind::Execd);
        for (index, condition) in order.iter().enumerate() {
            let at_ns = index as i64 * SECOND;
            evidence.record(met(*condition, at_ns)).expect("record");
            let step = fsm.observe(&evidence, at_ns).expect("observe");
            let ready = index + 1 == order.len();
            assert_eq!(
                step.state,
                if ready {
                    ServiceState::Ready
                } else {
                    ServiceState::Recovering
                },
                "order {order:?}"
            );
        }
    }
}

#[test]
fn a_service_with_nothing_stated_stays_starting() {
    let mut fsm = ServiceFsm::new(ServiceKind::Runtime);
    let evidence = ReadyEvidence::new(ServiceKind::Runtime);
    let step = fsm.observe(&evidence, SECOND).expect("observe");
    assert_eq!(step.state, ServiceState::Starting);
    assert_eq!(step.missing.len(), 5);
    assert!(
        step.missing
            .iter()
            .all(|missing| missing.reason == MissingReason::NoStatement)
    );
    assert!(!step.changed());
}

#[test]
fn a_refuted_condition_is_not_the_same_as_an_unstated_one() {
    let mut fsm = ServiceFsm::new(ServiceKind::Execd);
    let mut evidence = ReadyEvidence::new(ServiceKind::Execd);
    evidence
        .record(met(ReadyCondition::CredentialHealth, SECOND))
        .expect("record");
    evidence
        .record(not_met(ReadyCondition::BrokerRead, SECOND))
        .expect("record");
    let step = fsm.observe(&evidence, 2 * SECOND).expect("observe");
    assert_eq!(step.state, ServiceState::Recovering);
    let refuted = step
        .missing
        .iter()
        .find(|missing| missing.condition == ReadyCondition::BrokerRead)
        .expect("broker read");
    assert_eq!(refuted.reason, MissingReason::Refuted);
    assert_eq!(
        refuted.evidence.as_ref().map(EvidenceRef::as_str),
        Some("probe://BROKER_READ#failed")
    );
    let unstated = step
        .missing
        .iter()
        .find(|missing| missing.condition == ReadyCondition::Reconcile)
        .expect("reconcile");
    assert_eq!(unstated.reason, MissingReason::NoStatement);
    assert!(unstated.evidence.is_none());
}

#[test]
fn losing_a_condition_after_ready_degrades_with_the_reason() {
    let (mut fsm, mut evidence) = ready_service(ServiceKind::Runtime);
    evidence
        .record(not_met(ReadyCondition::CommonTruthHealth, 11 * SECOND))
        .expect("record");
    let step = fsm.observe(&evidence, 12 * SECOND).expect("observe");
    assert_eq!(step.previous, ServiceState::Ready);
    assert_eq!(step.state, ServiceState::Degraded);
    assert!(step.changed());
    assert_eq!(step.missing.len(), 1);
    assert_eq!(step.missing[0].condition, ReadyCondition::CommonTruthHealth);
    assert_eq!(step.missing[0].reason, MissingReason::Refuted);
}

#[test]
fn a_restored_condition_returns_a_degraded_service_to_ready() {
    let (mut fsm, mut evidence) = ready_service(ServiceKind::Execd);
    evidence
        .record(not_met(ReadyCondition::Reconcile, 11 * SECOND))
        .expect("record");
    assert_eq!(
        fsm.observe(&evidence, 12 * SECOND).expect("observe").state,
        ServiceState::Degraded
    );
    evidence
        .record(met(ReadyCondition::Reconcile, 13 * SECOND))
        .expect("record");
    let step = fsm.observe(&evidence, 14 * SECOND).expect("observe");
    assert_eq!(step.state, ServiceState::Ready);
    assert!(step.missing.is_empty());
}

#[test]
fn readiness_of_a_service_with_no_declared_conditions_is_refused() {
    let mut fsm = ServiceFsm::new(ServiceKind::Surface);
    let evidence = ReadyEvidence::new(ServiceKind::Surface);
    let refused = fsm
        .observe(&evidence, SECOND)
        .expect_err("surface readiness is undeclared in IMP-60 §8");
    assert_eq!(refused, RuntimeError::ReadinessUndeclared("STOCK_SURFACE"));
    assert_eq!(fsm.state(), ServiceState::Starting);
}

#[test]
fn a_statement_about_another_services_condition_is_refused() {
    let mut evidence = ReadyEvidence::new(ServiceKind::Runtime);
    let refused = evidence
        .record(met(ReadyCondition::BrokerRead, SECOND))
        .expect_err("broker read belongs to execd");
    assert_eq!(
        refused,
        RuntimeError::ConditionNotRequired {
            kind: "STOCK_RUNTIME",
            condition: "BROKER_READ",
        }
    );
    assert!(evidence.is_empty());
}

#[test]
fn a_stale_observation_cannot_overwrite_a_fresher_one() {
    let mut evidence = ReadyEvidence::new(ServiceKind::Runtime);
    evidence
        .record(met(ReadyCondition::StateRecovered, 10 * SECOND))
        .expect("record");
    let refused = evidence
        .record(not_met(ReadyCondition::StateRecovered, 9 * SECOND))
        .expect_err("a late-arriving old reading must not win");
    assert!(matches!(refused, RuntimeError::ClockRegression { .. }));
    assert_eq!(
        evidence
            .statement(ReadyCondition::StateRecovered)
            .expect("statement")
            .status(),
        ConditionStatus::Met
    );
}

#[test]
fn an_observation_before_the_last_accepted_event_is_refused() {
    let (mut fsm, evidence) = ready_service(ServiceKind::Runtime);
    let refused = fsm
        .observe(&evidence, 9 * SECOND)
        .expect_err("clock ran backwards");
    assert_eq!(
        refused,
        RuntimeError::ClockRegression {
            field: "ServiceFsm.last_event_ns",
            now_ns: 9 * SECOND,
            previous_ns: 10 * SECOND,
        }
    );
    assert_eq!(fsm.state(), ServiceState::Ready);
    assert_eq!(fsm.last_event_ns(), Some(10 * SECOND));
}

#[test]
fn a_negative_instant_is_refused_everywhere() {
    let mut fsm = ServiceFsm::new(ServiceKind::Runtime);
    let evidence = ReadyEvidence::new(ServiceKind::Runtime);
    assert!(matches!(
        fsm.observe(&evidence, -1),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        fsm.begin_drain(-1),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert!(matches!(
        ConditionStatement::new(
            ReadyCondition::CalendarLoaded,
            ConditionStatus::Met,
            evidence_ref("probe://x"),
            -1,
        ),
        Err(RuntimeError::InvalidField { .. })
    ));
    assert_eq!(fsm.state(), ServiceState::Starting);
}

// ── §10 graceful shutdown ───────────────────────────────────────────────────

#[test]
fn the_runtime_shutdown_sequence_is_the_one_section_10_lists() {
    assert_eq!(
        RUNTIME_SHUTDOWN_STEPS
            .iter()
            .map(|step| step.code())
            .collect::<Vec<_>>(),
        vec![
            "STOP_NEW_RISK",
            "FLUSH_DURABLE",
            "HANDOFF_PENDING_EXECUTION",
            "RELEASE_LEASE",
            "STOP",
        ]
    );
}

#[test]
fn the_execd_shutdown_sequence_is_the_one_section_10_lists() {
    assert_eq!(
        EXECD_SHUTDOWN_STEPS
            .iter()
            .map(|step| step.code())
            .collect::<Vec<_>>(),
        vec![
            "STOP_NEW_INTENTS",
            "RECONCILE_PENDING_BROKER",
            "PERSIST_STATE",
            "RELEASE_LEASE",
            "STOP",
        ]
    );
}

#[test]
fn every_service_releases_its_lease_before_it_stops() {
    for kind in ServiceKind::ALL {
        let steps = kind.shutdown_steps();
        let release = steps
            .iter()
            .position(|step| *step == ShutdownStep::ReleaseLease)
            .expect("every service holds a writer lease");
        let stop = steps
            .iter()
            .position(|step| *step == ShutdownStep::Stop)
            .expect("every sequence ends at STOP");
        assert!(release < stop, "{kind}");
        assert_eq!(stop, steps.len() - 1, "{kind}");
    }
    assert_eq!(SURFACE_SHUTDOWN_STEPS.len(), 2);
}

#[test]
fn a_clean_runtime_drain_walks_the_sequence_to_stopped() {
    let (mut fsm, _) = ready_service(ServiceKind::Runtime);
    let plan = fsm.begin_drain(20 * SECOND).expect("drain").clone();
    assert_eq!(fsm.state(), ServiceState::Draining);
    assert_eq!(plan.next_step(), Some(ShutdownStep::StopNewRisk));
    for (index, step) in RUNTIME_SHUTDOWN_STEPS.iter().enumerate() {
        let progress = fsm
            .complete_step(*step, PendingWork::NONE, (21 + index as i64) * SECOND)
            .expect("step");
        assert_eq!(progress.completed, *step);
        assert_eq!(progress.remaining, RUNTIME_SHUTDOWN_STEPS.len() - index - 1);
    }
    assert_eq!(fsm.state(), ServiceState::Stopped);
    assert!(fsm.plan().expect("plan").is_finished());
}

#[test]
fn skipping_a_shutdown_step_is_refused_and_the_plan_does_not_move() {
    let (mut fsm, _) = ready_service(ServiceKind::Runtime);
    fsm.begin_drain(20 * SECOND).expect("drain");
    let refused = fsm
        .complete_step(ShutdownStep::ReleaseLease, PendingWork::NONE, 21 * SECOND)
        .expect_err("the lease cannot be released first");
    assert_eq!(
        refused,
        RuntimeError::ShutdownOrder {
            expected: "STOP_NEW_RISK",
            attempted: "RELEASE_LEASE",
        }
    );
    assert_eq!(
        fsm.plan().expect("plan").next_step(),
        Some(ShutdownStep::StopNewRisk)
    );
    assert_eq!(fsm.state(), ServiceState::Draining);
}

#[test]
fn repeating_a_completed_shutdown_step_is_refused() {
    let (mut fsm, _) = ready_service(ServiceKind::Execd);
    fsm.begin_drain(20 * SECOND).expect("drain");
    fsm.complete_step(ShutdownStep::StopNewIntents, PendingWork::NONE, 21 * SECOND)
        .expect("step");
    let refused = fsm
        .complete_step(ShutdownStep::StopNewIntents, PendingWork::NONE, 22 * SECOND)
        .expect_err("a finished step cannot run again");
    assert_eq!(
        refused,
        RuntimeError::ShutdownOrder {
            expected: "RECONCILE_PENDING_BROKER",
            attempted: "STOP_NEW_INTENTS",
        }
    );
    assert_eq!(fsm.plan().expect("plan").completed_steps().len(), 1);
}

#[test]
fn completing_a_step_after_the_sequence_is_finished_is_refused() {
    // Surface readiness is undeclared (§8), so it goes straight to draining.
    let mut surface = ServiceFsm::new(ServiceKind::Surface);
    surface.begin_drain(SECOND).expect("drain");
    for (index, step) in SURFACE_SHUTDOWN_STEPS.iter().enumerate() {
        surface
            .complete_step(*step, PendingWork::NONE, (2 + index as i64) * SECOND)
            .expect("step");
    }
    assert_eq!(surface.state(), ServiceState::Stopped);
    let refused = surface
        .complete_step(ShutdownStep::Stop, PendingWork::NONE, 9 * SECOND)
        .expect_err("a stopped service completes nothing");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "ServiceFsm",
            from: "STOPPED",
            to: "STOPPED",
        }
    );
    // The plan itself says the same thing with no next step left to name.
    let mut finished = surface.plan().expect("plan").clone();
    assert!(finished.is_finished());
    assert_eq!(
        finished
            .complete(ShutdownStep::Stop, PendingWork::NONE, 10 * SECOND)
            .expect_err("nothing comes after the last step"),
        RuntimeError::ShutdownOrder {
            expected: "NONE",
            attempted: "STOP",
        }
    );
}

#[test]
fn the_lease_is_not_released_while_an_order_is_pending() {
    let (mut fsm, _) = ready_service(ServiceKind::Runtime);
    fsm.begin_drain(20 * SECOND).expect("drain");
    fsm.complete_step(
        ShutdownStep::StopNewRisk,
        PendingWork::new(2, 1),
        21 * SECOND,
    )
    .expect("stopping new risk does not need a clear book");
    fsm.complete_step(
        ShutdownStep::FlushDurable,
        PendingWork::new(2, 1),
        22 * SECOND,
    )
    .expect("flush");
    let refused = fsm
        .complete_step(
            ShutdownStep::HandoffPendingExecution,
            PendingWork::new(2, 1),
            23 * SECOND,
        )
        .expect_err("the handoff is not done while orders are pending");
    assert_eq!(
        refused,
        RuntimeError::PendingWork {
            step: "HANDOFF_PENDING_EXECUTION",
            pending_orders: 2,
            capital_reservations: 1,
        }
    );
    // The handoff clears the orders; the reservation alone still blocks the
    // lease release.
    fsm.complete_step(
        ShutdownStep::HandoffPendingExecution,
        PendingWork::new(0, 1),
        24 * SECOND,
    )
    .expect("handoff");
    let refused = fsm
        .complete_step(
            ShutdownStep::ReleaseLease,
            PendingWork::new(0, 1),
            25 * SECOND,
        )
        .expect_err("a reservation outlives the lease that fenced it");
    assert_eq!(
        refused,
        RuntimeError::PendingWork {
            step: "RELEASE_LEASE",
            pending_orders: 0,
            capital_reservations: 1,
        }
    );
    assert_eq!(
        fsm.plan().expect("plan").next_step(),
        Some(ShutdownStep::ReleaseLease)
    );
    assert_eq!(fsm.state(), ServiceState::Draining);
    fsm.complete_step(ShutdownStep::ReleaseLease, PendingWork::NONE, 26 * SECOND)
        .expect("release");
    fsm.complete_step(ShutdownStep::Stop, PendingWork::NONE, 27 * SECOND)
        .expect("stop");
    assert_eq!(fsm.state(), ServiceState::Stopped);
}

#[test]
fn execd_does_not_release_its_lease_over_pending_broker_state() {
    let (mut fsm, _) = ready_service(ServiceKind::Execd);
    fsm.begin_drain(20 * SECOND).expect("drain");
    fsm.complete_step(
        ShutdownStep::StopNewIntents,
        PendingWork::new(3, 0),
        21 * SECOND,
    )
    .expect("stop new intents");
    let refused = fsm
        .complete_step(
            ShutdownStep::ReconcilePendingBroker,
            PendingWork::new(3, 0),
            22 * SECOND,
        )
        .expect_err("reconcile is not complete while three orders are pending");
    assert!(matches!(refused, RuntimeError::PendingWork { .. }));
    assert_eq!(fsm.plan().expect("plan").completed_steps().len(), 1);
}

#[test]
fn readiness_observations_stop_once_draining_begins() {
    let (mut fsm, evidence) = ready_service(ServiceKind::Runtime);
    fsm.begin_drain(20 * SECOND).expect("drain");
    let refused = fsm
        .observe(&evidence, 21 * SECOND)
        .expect_err("evidence cannot un-drain a service");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "ServiceFsm",
            from: "DRAINING",
            to: "READY",
        }
    );
    assert_eq!(fsm.state(), ServiceState::Draining);
}

#[test]
fn draining_twice_is_refused() {
    let (mut fsm, _) = ready_service(ServiceKind::Runtime);
    fsm.begin_drain(20 * SECOND).expect("drain");
    let completed_before = fsm.plan().expect("plan").completed_steps().len();
    let refused = fsm.begin_drain(21 * SECOND).expect_err("already draining");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "ServiceFsm",
            from: "DRAINING",
            to: "DRAINING",
        }
    );
    assert_eq!(
        fsm.plan().expect("plan").completed_steps().len(),
        completed_before
    );
}

#[test]
fn a_shutdown_step_completed_before_the_previous_one_is_refused() {
    let mut fsm = ServiceFsm::new(ServiceKind::Surface);
    fsm.begin_drain(20 * SECOND).expect("drain");
    let refused = fsm
        .complete_step(ShutdownStep::ReleaseLease, PendingWork::NONE, 19 * SECOND)
        .expect_err("clock ran backwards");
    assert!(matches!(refused, RuntimeError::ClockRegression { .. }));
    assert_eq!(fsm.plan().expect("plan").completed_steps().len(), 0);
}

#[test]
fn a_service_that_is_not_draining_completes_nothing() {
    let (mut fsm, _) = ready_service(ServiceKind::Runtime);
    let refused = fsm
        .complete_step(ShutdownStep::StopNewRisk, PendingWork::NONE, 20 * SECOND)
        .expect_err("a ready service has no shutdown plan");
    assert_eq!(
        refused,
        RuntimeError::IllegalTransition {
            machine: "ServiceFsm",
            from: "READY",
            to: "STOPPED",
        }
    );
    assert!(fsm.plan().is_none());
    assert_eq!(fsm.state(), ServiceState::Ready);
}

// ── vocabulary ──────────────────────────────────────────────────────────────

#[test]
fn service_kinds_name_the_writer_leases_they_hold() {
    for kind in ServiceKind::ALL {
        assert_eq!(kind.code(), kind.writer_id().code());
        assert_eq!(
            ServiceKind::from_code(kind.code()).expect("round trip"),
            kind
        );
    }
}

#[test]
fn unknown_contract_strings_are_errors_not_defaults() {
    assert!(matches!(
        ServiceKind::from_code("STOCK_DESK"),
        Err(RuntimeError::UnknownCode(_))
    ));
    assert!(matches!(
        ServiceState::from_code("HEALTHY"),
        Err(RuntimeError::UnknownCode(_))
    ));
    assert!(matches!(
        ReadyCondition::from_code("LOOKS_FINE"),
        Err(RuntimeError::UnknownCode(_))
    ));
    assert!(matches!(
        ShutdownStep::from_code("KILL"),
        Err(RuntimeError::UnknownCode(_))
    ));
}

#[test]
fn ready_evidence_round_trips_through_json() {
    let (_, evidence) = ready_service(ServiceKind::Execd);
    let json = serde_json::to_string(&evidence).expect("serialize");
    let parsed: ReadyEvidence = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, evidence);
    assert!(json.contains("EXECUTION_MODE_LOADED"));
}

#[test]
fn a_condition_statement_keeps_its_evidence_and_instant_through_json() {
    let statement = not_met(ReadyCondition::CalendarLoaded, 7 * SECOND);
    let json = serde_json::to_string(&statement).expect("serialize");
    let parsed: ConditionStatement = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(parsed, statement);
    assert_eq!(parsed.status(), ConditionStatus::NotMet);
    assert_eq!(parsed.observed_at_ns(), 7 * SECOND);
    assert_eq!(parsed.evidence().as_str(), "probe://CALENDAR_LOADED#failed");
}

#[test]
fn a_statement_with_a_blank_evidence_reference_is_refused_on_the_wire() {
    let json =
        r#"{"condition":"CALENDAR_LOADED","status":"MET","evidence":"  ","observed_at_ns":1}"#;
    let refused = serde_json::from_str::<ConditionStatement>(json)
        .expect_err("evidence that names nothing is not evidence");
    assert!(refused.to_string().contains("must not be blank"));
}
