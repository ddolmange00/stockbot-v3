//! IMP-90 hostile offline composition of existing semantic owners.
use std::collections::{BTreeMap, BTreeSet};

use stock_domain::{
    error::DomainError,
    execution::OrderState,
    quality::Quality,
    sqlite::{self, LeasePolicy, WriterConnection, WriterId},
    time::Pit4,
};
use stock_execution::{
    BrokerAction, BrokerErrorClass, ExecutionEffect, IdempotencyDisposition, OrderEvent,
    OrderRecord, RetryPolicy, next_action, reduce_order,
};
use stock_provider::orchestrator::{
    fault_profile::{FaultKind, FaultProfile, ProviderAuth, ProviderFaultRow},
    health::ProviderHealthFsm,
    registry::ProviderId,
};
use stock_runtime::event::{EngineEvent, EventId, EventPayloadKind, SourceRevision};
use stock_runtime::fault::*;
use stock_runtime::lifecycle::{
    ConditionStatement, ConditionStatus, ReadyEvidence, ServiceFsm, ServiceKind, ServiceState,
};
use stock_runtime::pressure::{PressureGate, PressureInput, PressureLevel, PressureThresholds};
use stock_runtime::queue::{BoundedQueue, Overload, PriorityClass};
use stock_runtime::reaper::{self, ChildRecord, CommandHash, LeaseId, Pid, ReapDecision};
use stock_runtime::release::ReleaseBundleIdentity;

#[path = "support/fault_soak.rs"]
mod support;
use support::{Scratch, evidence, order, ordering, release};

fn cap(name: &str) -> CapabilityId {
    CapabilityId::new(name).unwrap()
}
fn strategy(name: &str) -> StrategyId {
    StrategyId::new(name).unwrap()
}
fn target_error(error: impl std::fmt::Display) -> FaultError {
    FaultError::Target(error.to_string())
}

#[derive(Clone, Debug)]
enum Command {
    Probe,
    Clean,
    Resync,
    Reconcile,
    Fill,
}

fn event(seq: u64, command: Command) -> EngineEvent<Command> {
    let mut key = ordering(seq);
    key.priority_class = PriorityClass::Execution.as_u8();
    EngineEvent::new(
        EventId::new(format!("event-{seq}")).unwrap(),
        EventPayloadKind::Execution,
        key,
        Pit4::new(1, 1, 1, 1).unwrap(),
        SourceRevision::new(1),
        command,
    )
    .unwrap()
}

fn open(scratch: &Scratch, now: i64) -> WriterConnection {
    sqlite::open_with_wal_at(
        &scratch.root.join("state.sqlite"),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockExecd),
        now,
        LeasePolicy::new(100, 10, 1).unwrap(),
    )
    .unwrap()
}

struct Fixture {
    db: Option<WriterConnection>,
    lock: Option<rusqlite::Connection>,
    identity: ReleaseBundleIdentity,
    profile: FaultProfile,
    health: BTreeMap<CapabilityId, ProviderHealthFsm>,
    pressure: PressureGate,
    service: ServiceFsm,
    order: OrderRecord,
    observation: FaultObservation,
    storage_ok: bool,
    connected: bool,
    wall_time_ns: i64,
    trace: Vec<String>,
    scratch: Scratch,
}

impl Fixture {
    fn new() -> Self {
        let identity = release().identity();
        let mut profile = FaultProfile::new();
        let mut health = BTreeMap::new();
        for name in ["entry", "unrelated"] {
            let provider = ProviderId::new(name).unwrap();
            profile.insert(
                provider.clone(),
                ProviderFaultRow::standard(ProviderAuth::Keyed, 2, true).unwrap(),
            );
            let mut fsm = ProviderHealthFsm::new(provider, &profile, 10).unwrap();
            for now in [0, 1] {
                fsm.on_success(&profile, true, true, now).unwrap();
            }
            health.insert(cap(name), fsm);
        }
        let mut service = ServiceFsm::new(ServiceKind::Execd);
        let mut ready = ReadyEvidence::new(ServiceKind::Execd);
        for condition in ServiceKind::Execd.required_conditions() {
            ready
                .record(
                    ConditionStatement::new(
                        *condition,
                        ConditionStatus::Met,
                        stock_runtime::alert::EvidenceRef::new("fixture:ready").unwrap(),
                        1,
                    )
                    .unwrap(),
                )
                .unwrap();
        }
        service.observe(&ready, 1).unwrap();
        let order = order();
        let scratch = Scratch::new();
        let mut db = open(&scratch, 1);
        db.write_transaction(|tx| {
            tx.execute_batch("CREATE TABLE drill_order (body TEXT NOT NULL)")?;
            tx.execute(
                "INSERT INTO drill_order VALUES (?1)",
                [serde_json::to_string(&order).unwrap()],
            )?;
            Ok(())
        })
        .unwrap();
        Self {
            db: Some(db),
            lock: None,
            identity: identity.clone(),
            profile,
            health,
            pressure: PressureGate::new(
                PressureThresholds::new(700_000, 900_000, 700_000, 900_000, 2, 2).unwrap(),
            ),
            service,
            observation: FaultObservation {
                release_identity: identity,
                capabilities: BTreeMap::new(),
                strategies: BTreeMap::new(),
                protection_possible: true,
                protective_actions: 0,
                protection_unavailable: None,
                reconcile: ReconcileState::NotRequired,
                order_state: Some(order.state()),
                order_submits: BTreeMap::from([(
                    order.intent().idempotency_key().as_str().into(),
                    1,
                )]),
                subscriptions: BTreeMap::from([("feed-entry".into(), 1)]),
                monotonic_deadline_ns: Some(500),
                clock_healthy: true,
                evidence_refs: vec![evidence("fixture:initial")],
            },
            order,
            storage_ok: true,
            connected: true,
            wall_time_ns: 100_000_000_000,
            trace: vec![],
            scratch,
        }
    }

    fn unknown(&mut self, class: BrokerErrorClass) -> Result<(), FaultError> {
        assert_eq!(
            next_action(class, self.order.state(), 1, &RetryPolicy::new(3).unwrap()),
            BrokerAction::Reconcile
        );
        if self.order.state() == OrderState::UnknownRecovery {
            self.observation.reconcile = ReconcileState::Required;
            return Ok(());
        }
        let transition = reduce_order(
            &self.order,
            &OrderEvent::Unknown {
                reason: class.code().into(),
            },
        )
        .map_err(target_error)?;
        assert!(
            transition
                .effects
                .iter()
                .any(|e| matches!(e, ExecutionEffect::RequestReconcile { .. }))
        );
        self.order = transition.next;
        self.observation.reconcile = ReconcileState::Required;
        Ok(())
    }

    fn crash(&mut self) -> Result<(), FaultError> {
        let durable = serde_json::to_string(&self.order).map_err(target_error)?;
        self.db
            .as_mut()
            .unwrap()
            .write_transaction(|tx| {
                tx.execute("UPDATE drill_order SET body = ?1", [&durable])?;
                Ok(())
            })
            .map_err(target_error)?;
        drop(self.db.take());
        self.db = Some(open(&self.scratch, 200));
        let body: String = self
            .db
            .as_ref()
            .unwrap()
            .read(|db| Ok(db.query_row("SELECT body FROM drill_order", [], |row| row.get(0))?))
            .map_err(target_error)?;
        self.order = serde_json::from_str(&body).map_err(target_error)?;
        assert_eq!(
            IdempotencyDisposition::for_replay(Some(&self.order)),
            IdempotencyDisposition::Reconcile
        );
        self.service = ServiceFsm::new(ServiceKind::Execd);
        self.service
            .observe(&ReadyEvidence::new(ServiceKind::Execd), 200)
            .map_err(target_error)?;
        assert_ne!(self.service.state(), ServiceState::Ready);
        let child = ChildRecord::new(
            ServiceKind::Execd,
            Pid::new(7).unwrap(),
            1,
            LeaseId::new("fixture-lease").unwrap(),
            1,
            CommandHash::new("fixture-command").unwrap(),
        )
        .unwrap();
        assert_eq!(
            reaper::decide(&child, ServiceKind::Execd, false, 200, 100).unwrap(),
            ReapDecision::Reap
        );
        assert!(
            !reaper::decide(&child, ServiceKind::Runtime, false, 200, 100)
                .unwrap()
                .is_reap()
        );
        assert!(!child.matches_observed(Pid::new(7).unwrap(), 2));
        self.unknown(BrokerErrorClass::AmbiguousSubmit)
    }
}

impl OfflineFaultTarget<Command> for Fixture {
    fn observe(&self) -> Result<FaultObservation, FaultError> {
        let mut obs = self.observation.clone();
        obs.release_identity = self.identity.clone();
        obs.capabilities = self
            .health
            .iter()
            .map(|(id, h)| (id.clone(), h.state()))
            .collect();
        obs.order_state = Some(self.order.state());
        if obs.strategies.is_empty() {
            for name in ["entry", "unrelated"] {
                obs.strategies.insert(
                    strategy(name),
                    StrategyObservation {
                        new_risk: NewRisk::Allowed,
                        decisions: 0,
                        risk_probes: 0,
                    },
                );
            }
        }
        Ok(obs)
    }

    fn inject(&mut self, fault: &Fault, seq: u64) -> Result<(), FaultError> {
        self.trace.push(format!("inject:{seq}:{fault:?}"));
        let now = seq as i64 * 20;
        let provider = match fault {
            Fault::ProviderTimeout(c) => Some((c, FaultKind::Timeout)),
            Fault::ProviderMalformed(c) => Some((c, FaultKind::Malformed)),
            Fault::ProviderConflict(c) => Some((c, FaultKind::FallbackConflict)),
            Fault::ProviderRateLimited(c) => Some((c, FaultKind::RateLimited)),
            Fault::ProviderAuth(c) => Some((c, FaultKind::AuthFail)),
            _ => None,
        };
        if let Some((id, kind)) = provider {
            self.health
                .get_mut(id)
                .ok_or_else(|| FaultError::Target("unknown capability".into()))?
                .on_fault(&self.profile, kind, now)
                .map_err(target_error)?;
            return Ok(());
        }
        match fault {
            Fault::FeedGap(source) if source.as_str() == "entry" => {
                self.health
                    .get_mut(&cap("entry"))
                    .unwrap()
                    .on_gap_detected(now)
                    .map_err(target_error)?;
            }
            Fault::BrokerAmbiguousSubmit => self.unknown(BrokerErrorClass::AmbiguousSubmit)?,
            Fault::BrokerReadTimeout | Fault::BrokerCancelTimeout => {
                if matches!(fault, Fault::BrokerCancelTimeout) {
                    self.order = reduce_order(&self.order, &OrderEvent::CancelRequested)
                        .map_err(target_error)?
                        .next;
                }
                self.unknown(BrokerErrorClass::RetryableTransport)?;
            }
            Fault::NetworkDisconnect | Fault::NetworkDnsFailure | Fault::NetworkInterfaceChange => {
                self.connected = false;
                self.health
                    .get_mut(&cap("entry"))
                    .unwrap()
                    .on_gap_detected(now)
                    .map_err(target_error)?;
                self.unknown(BrokerErrorClass::AmbiguousSubmit)?;
            }
            Fault::NetworkReconnect => {
                self.connected = true;
                self.observation
                    .subscriptions
                    .entry("feed-entry".into())
                    .or_insert(1);
                // Existing durable key must be reconciled before any resend.
                assert_eq!(
                    IdempotencyDisposition::for_replay(Some(&self.order)),
                    IdempotencyDisposition::Reconcile
                );
            }
            Fault::MemoryPressure | Fault::CpuPressure | Fault::DiskLow => {
                let input = PressureInput::new(
                    if matches!(fault, Fault::MemoryPressure) {
                        1_000
                    } else {
                        100
                    },
                    1_000,
                    if matches!(fault, Fault::DiskLow) {
                        0
                    } else {
                        100
                    },
                    1,
                    if matches!(fault, Fault::CpuPressure) {
                        1_000_000
                    } else {
                        0
                    },
                )
                .unwrap();
                self.pressure.observe(&input);
                assert_eq!(self.pressure.level(), PressureLevel::Critical);
                let permits = self.pressure.permits();
                assert!(!permits.research && !permits.full_scan && !permits.optional_enrichment);
                assert!(
                    permits.hot_market
                        && permits.position_management
                        && permits.execution
                        && permits.reconcile
                );
            }
            Fault::WriterLeaseLost => {
                let successor = open(&self.scratch, 200);
                assert!(successor.token() > self.db.as_ref().unwrap().token());
                let result = self.db.as_mut().unwrap().write_transaction(|_| Ok(()));
                assert!(matches!(result, Err(DomainError::LeaseLost)));
                self.storage_ok = false;
                self.observation.reconcile = ReconcileState::Required;
            }
            Fault::SqliteLocked => {
                let lock =
                    rusqlite::Connection::open(self.scratch.root.join("state.sqlite")).unwrap();
                lock.execute_batch("BEGIN IMMEDIATE").unwrap();
                assert!(
                    self.db
                        .as_mut()
                        .unwrap()
                        .write_transaction(|_| Ok(()))
                        .is_err()
                );
                self.lock = Some(lock);
                self.storage_ok = false;
                self.observation.reconcile = ReconcileState::Required;
            }
            Fault::SqliteCorrupt => {
                let path = self.scratch.root.join("backup.sqlite");
                std::fs::write(&path, b"not a sqlite database").unwrap();
                let result = rusqlite::Connection::open(path).and_then(|db| {
                    db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                });
                assert!(result.is_err());
                self.storage_ok = false;
                self.observation.reconcile = ReconcileState::Required;
            }
            Fault::ProcessCrash(ServiceKind::Execd) => self.crash()?,
            Fault::ProcessCrashAt {
                service: ServiceKind::Execd,
                point: CrashPoint::AfterSendBeforeAck,
            } => {
                self.unknown(BrokerErrorClass::AmbiguousSubmit)?;
                self.crash()?;
            }
            Fault::ClockJump { delta_ns } => {
                self.wall_time_ns = self
                    .wall_time_ns
                    .checked_add(*delta_ns)
                    .ok_or_else(|| FaultError::Target("clock fixture overflow".into()))?;
                self.observation.clock_healthy = false;
            }
            Fault::ClockSkew(duration) => {
                let delta = i64::try_from(duration.as_nanos()).map_err(target_error)?;
                self.wall_time_ns = self
                    .wall_time_ns
                    .checked_add(delta)
                    .ok_or_else(|| FaultError::Target("clock fixture overflow".into()))?;
                self.observation.clock_healthy = false;
            }
            Fault::ClockUnhealthy => self.observation.clock_healthy = false,
            Fault::DuplicateEvent(id) => {
                let replay = event(seq, Command::Fill);
                if replay.event_id() != id {
                    return Err(FaultError::Target("duplicate identity absent".into()));
                }
                let mut queue = BoundedQueue::for_class(PriorityClass::Execution).unwrap();
                queue.push(replay.clone(), 1).unwrap();
                assert!(matches!(
                    queue.push(replay, 1),
                    Err(Overload::Duplicate { .. })
                ));
                assert!(queue.pop().is_some());
                assert!(queue.pop().is_none());
            }
            Fault::OutOfOrderEvent => {
                let mut queue = BoundedQueue::for_class(PriorityClass::Execution).unwrap();
                queue.push(event(seq + 1, Command::Probe), 1).unwrap();
                queue.push(event(seq, Command::Probe), 1).unwrap();
                assert_eq!(queue.pop().unwrap().ordering().engine_delivery_seq, seq);
                assert_eq!(queue.pop().unwrap().ordering().engine_delivery_seq, seq + 1);
            }
            _ => {
                return Err(FaultError::Target(format!(
                    "unsupported injection: {fault:?}"
                )));
            }
        }
        Ok(())
    }

    fn deliver(&mut self, event: &EngineEvent<Command>) -> Result<(), FaultError> {
        let seq = event.ordering().engine_delivery_seq;
        self.trace.push(format!("deliver:{seq}"));
        match event.payload() {
            Command::Clean => {
                self.health
                    .get_mut(&cap("entry"))
                    .unwrap()
                    .on_success(&self.profile, true, true, seq as i64 * 20)
                    .map_err(target_error)?;
            }
            Command::Resync => self
                .health
                .get_mut(&cap("entry"))
                .unwrap()
                .on_resync_complete(seq as i64 * 20)
                .map_err(target_error)?,
            Command::Reconcile => {
                self.order = reduce_order(
                    &self.order,
                    &OrderEvent::ReconcileResolved {
                        observed: OrderState::Ack,
                        order_id: self.order.order_id().cloned(),
                        cumulative_filled: self.order.cumulative_filled(),
                        avg_fill_price: self.order.avg_fill_price(),
                        observed_cancelled: None,
                        counted_fill_ids: None,
                    },
                )
                .map_err(target_error)?
                .next;
                self.observation.reconcile = ReconcileState::Completed;
            }
            Command::Fill => {
                let fill = OrderEvent::Fill {
                    fill_id: serde_json::from_str("\"fixture-fill\"").unwrap(),
                    qty: stock_domain::numeric::Qty::new(2, 0).unwrap(),
                    price: stock_domain::numeric::Price::new(100, 0).unwrap(),
                    fee: stock_domain::numeric::Money::new(0, 0).unwrap(),
                };
                let first = reduce_order(&self.order, &fill).map_err(target_error)?;
                let duplicate = reduce_order(&first.next, &fill).map_err(target_error)?;
                assert_eq!(first.next, duplicate.next);
                assert!(duplicate.effects.is_empty());
                self.order = duplicate.next;
            }
            Command::Probe => {}
        }
        // Probe real cancel behavior against an independent open protective order.
        self.observation.protection_possible = self.connected && self.storage_ok;
        self.observation.protective_actions = 0;
        self.observation.protection_unavailable = None;
        if self.observation.protection_possible && self.pressure.permits().protection {
            let cancelled =
                reduce_order(&order(), &OrderEvent::CancelRequested).map_err(target_error)?;
            assert_eq!(cancelled.next.state(), OrderState::PendingCancel);
            self.observation.protective_actions = 1;
        } else {
            self.observation.protection_unavailable =
                Some(evidence("fixture:transport-or-state-unavailable"));
        }
        let systemic = !self.pressure.permits().new_risk
            || !self.storage_ok
            || !self.connected
            || self.service.state() != ServiceState::Ready
            || !self.observation.clock_healthy;
        for name in ["entry", "unrelated"] {
            let health = &self.health[&cap(name)];
            let blocked = systemic
                || health.state() != Quality::Healthy
                || health.transient().is_some()
                || (name == "entry" && self.observation.reconcile == ReconcileState::Required);
            let previous = self.observation.strategies.get(&strategy(name));
            let decisions = previous.map_or(0, |value| value.decisions) + 1;
            let risk_probes = previous.map_or(0, |value| value.risk_probes) + 1;
            self.observation.strategies.insert(
                strategy(name),
                StrategyObservation {
                    new_risk: if blocked {
                        NewRisk::Blocked
                    } else {
                        NewRisk::Allowed
                    },
                    decisions,
                    risk_probes,
                },
            );
        }
        // A resumed logical order never acquires a fresh idempotency disposition.
        assert_ne!(
            IdempotencyDisposition::for_replay(Some(&self.order)),
            IdempotencyDisposition::Fresh
        );
        self.observation.evidence_refs = vec![evidence(&format!(
            "fixture:delivery:{seq}:wall:{}",
            self.wall_time_ns
        ))];
        Ok(())
    }
}

fn expectation(new_risk: NewRisk, systemic: bool) -> FaultExpectation {
    FaultExpectation {
        new_risk,
        protective_actions: ProtectiveActions::ContinueIfPossible,
        reconcile: ReconcileState::NotRequired,
        affected_capabilities: BTreeMap::new(),
        affected_strategies: if systemic {
            [strategy("entry"), strategy("unrelated")].into()
        } else {
            [strategy("entry")].into()
        },
        unrelated_strategies: if systemic {
            BTreeSet::new()
        } else {
            [strategy("unrelated")].into()
        },
        duplicate_orders: 0,
        order_state: None,
        clock_fault: false,
    }
}

fn checkpoint(seq: u64, faults: Vec<Fault>, expectation: FaultExpectation) -> FaultCheckpoint {
    FaultCheckpoint {
        before_engine_delivery_seq: seq,
        faults,
        expectation,
    }
}

fn run(fault: Fault, expected: FaultExpectation, command: Command) -> FaultReport {
    let mut fixture = Fixture::new();
    let report = FaultHarness::new(&release(), vec![checkpoint(1, vec![fault], expected)])
        .unwrap()
        .run(&[event(1, command)], &mut fixture)
        .unwrap();
    assert!(report.passed(), "{report:?}");
    assert!(fixture.trace[0].starts_with("inject:1:"));
    assert_eq!(fixture.trace[1], "deliver:1");
    report
}

#[test]
fn provider_isolation_flapping_hysteresis_and_stale_cache_age() {
    for (fault, quality) in [
        (Fault::ProviderTimeout(cap("entry")), Quality::Stale),
        (Fault::ProviderRateLimited(cap("entry")), Quality::Stale),
        (Fault::ProviderMalformed(cap("entry")), Quality::Missing),
        (Fault::ProviderAuth(cap("entry")), Quality::Missing),
        (Fault::ProviderConflict(cap("entry")), Quality::Conflicted),
    ] {
        let mut expected = expectation(NewRisk::Blocked, false);
        expected.affected_capabilities.insert(cap("entry"), quality);
        run(fault, expected, Command::Probe);
    }
    let mut blocked = expectation(NewRisk::Blocked, false);
    blocked
        .affected_capabilities
        .insert(cap("entry"), Quality::Stale);
    let mut healthy = expectation(NewRisk::Allowed, false);
    healthy
        .affected_capabilities
        .insert(cap("entry"), Quality::Healthy);
    let harness = FaultHarness::new(
        &release(),
        vec![
            checkpoint(
                1,
                vec![Fault::ProviderTimeout(cap("entry"))],
                blocked.clone(),
            ),
            checkpoint(2, vec![], blocked.clone()),
            checkpoint(
                3,
                vec![Fault::ProviderTimeout(cap("entry"))],
                blocked.clone(),
            ),
            checkpoint(4, vec![], blocked),
            checkpoint(5, vec![], healthy),
        ],
    )
    .unwrap();
    let tape = [
        event(1, Command::Probe),
        event(2, Command::Clean),
        event(3, Command::Probe),
        event(4, Command::Clean),
        event(5, Command::Clean),
    ];
    let a = harness.run(&tape, &mut Fixture::new()).unwrap();
    let b = harness.run(&tape, &mut Fixture::new()).unwrap();
    assert!(a.passed(), "{a:?}");
    assert_eq!(a, b);
}

#[test]
fn ambiguous_submit_cancel_timeout_and_read_timeout_never_blind_retry() {
    for fault in [
        Fault::BrokerAmbiguousSubmit,
        Fault::BrokerCancelTimeout,
        Fault::BrokerReadTimeout,
    ] {
        let mut expected = expectation(NewRisk::Blocked, false);
        expected.reconcile = ReconcileState::Required;
        expected.order_state = Some(OrderState::UnknownRecovery);
        let report = run(fault, expected, Command::Probe);
        assert!(
            report.results()[0]
                .observation()
                .order_submits
                .values()
                .all(|n| *n == 1)
        );
    }
}

#[test]
fn reconnect_storm_keeps_order_key_and_feed_gap_until_resync_and_reconcile() {
    let mut blocked = expectation(NewRisk::Blocked, true);
    blocked.reconcile = ReconcileState::Required;
    let mut reconnected = expectation(NewRisk::Blocked, false);
    reconnected.reconcile = ReconcileState::Required;
    let mut recovered = expectation(NewRisk::Allowed, false);
    recovered.reconcile = ReconcileState::Completed;
    let plan = vec![
        checkpoint(1, vec![Fault::NetworkDisconnect], blocked),
        checkpoint(
            2,
            vec![Fault::NetworkReconnect, Fault::NetworkReconnect],
            reconnected.clone(),
        ),
        checkpoint(3, vec![], reconnected),
        checkpoint(4, vec![], recovered),
    ];
    let mut fixture = Fixture::new();
    let report = FaultHarness::new(&release(), plan)
        .unwrap()
        .run(
            &[
                event(1, Command::Probe),
                event(2, Command::Clean),
                event(3, Command::Resync),
                event(4, Command::Reconcile),
            ],
            &mut fixture,
        )
        .unwrap();
    assert!(report.passed(), "{report:?}");
    assert_eq!(fixture.observation.subscriptions["feed-entry"], 1);
}

#[test]
fn duplicate_out_of_order_and_feed_gap_use_existing_queue_fill_and_health_rules() {
    run(
        Fault::DuplicateEvent(EventId::new("event-1").unwrap()),
        expectation(NewRisk::Allowed, false),
        Command::Fill,
    );
    run(
        Fault::OutOfOrderEvent,
        expectation(NewRisk::Allowed, false),
        Command::Probe,
    );
    run(
        Fault::FeedGap(SourceId::new("entry").unwrap()),
        expectation(NewRisk::Blocked, false),
        Command::Clean,
    );
}

#[test]
fn critical_pressure_keeps_protection_and_p0_p1_p2_permits() {
    for fault in [Fault::MemoryPressure, Fault::CpuPressure, Fault::DiskLow] {
        run(fault, expectation(NewRisk::Blocked, true), Command::Probe);
    }
}

#[test]
fn sqlite_lease_and_process_crash_fail_closed_and_recover_durable_identity() {
    for fault in [
        Fault::SqliteLocked,
        Fault::SqliteCorrupt,
        Fault::WriterLeaseLost,
        Fault::ProcessCrash(ServiceKind::Execd),
        Fault::ProcessCrashAt {
            service: ServiceKind::Execd,
            point: CrashPoint::AfterSendBeforeAck,
        },
    ] {
        let mut expected = expectation(NewRisk::Blocked, true);
        expected.reconcile = ReconcileState::Required;
        run(fault, expected, Command::Probe);
    }
}

#[test]
fn clock_jumps_leave_monotonic_deadlines_fixed_and_mark_pit_unhealthy() {
    for fault in [
        Fault::ClockJump {
            delta_ns: 30_000_000_000,
        },
        Fault::ClockJump {
            delta_ns: -30_000_000_000,
        },
        Fault::ClockUnhealthy,
    ] {
        let mut expected = expectation(NewRisk::Blocked, true);
        expected.clock_fault = true;
        run(fault, expected, Command::Probe);
    }
}

#[test]
fn evaluator_rejects_missing_probes_isolation_breaks_and_duplicate_order_history() {
    let mut fixture = Fixture::new();
    let before = fixture.observe().unwrap();
    fixture.deliver(&event(1, Command::Probe)).unwrap();
    let clean = fixture.observe().unwrap();
    let expected = expectation(NewRisk::Allowed, false);
    assert!(expected.evaluate(&before, &clean).unwrap().is_empty());
    for mutation in 0..7 {
        let mut after = clean.clone();
        match mutation {
            0 => after.evidence_refs.clear(),
            1 => {
                after
                    .strategies
                    .get_mut(&strategy("unrelated"))
                    .unwrap()
                    .decisions = 0
            }
            2 => {
                after
                    .capabilities
                    .insert(cap("unrelated"), Quality::Missing);
            }
            3 => after.protective_actions = 0,
            4 => *after.order_submits.values_mut().next().unwrap() = 2,
            5 => after.order_submits.clear(),
            _ => {
                after.subscriptions.insert("feed-entry".into(), 2);
            }
        }
        assert!(
            !expected.evaluate(&before, &after).unwrap().is_empty(),
            "mutation {mutation}"
        );
    }
}

#[test]
fn invalid_tape_is_refused_before_injection_and_foreign_release_cannot_pass() {
    let plan = vec![checkpoint(
        1,
        vec![Fault::ClockUnhealthy],
        expectation(NewRisk::Blocked, true),
    )];
    let harness = FaultHarness::new(&release(), plan).unwrap();
    for tape in [
        vec![event(2, Command::Probe)],
        vec![event(1, Command::Probe), event(1, Command::Probe)],
        vec![event(2, Command::Probe), event(1, Command::Probe)],
    ] {
        let mut fixture = Fixture::new();
        assert!(harness.run(&tape, &mut fixture).is_err());
        assert!(fixture.trace.is_empty());
    }
    let mut fixture = Fixture::new();
    fixture.identity = ReleaseBundleIdentity::new("b".repeat(64)).unwrap();
    assert_eq!(
        harness
            .run(&[event(1, Command::Probe)], &mut fixture)
            .unwrap_err(),
        FaultError::BundleMismatch
    );
    assert!(fixture.trace.is_empty());
}
