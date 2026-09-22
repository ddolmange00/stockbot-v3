use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::Connection;
use stock_domain::human::{ActionActor, ActionProvenance, EconomicBook};
use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty};
use stock_domain::package::PositionPin;
use stock_domain::sqlite::LeasePolicy;
use stock_domain::time::OrderingKey;
use stock_execution::{AccountKey, IntentId, LotId, StrategyId, StrategyIntent, TimeInForce};
use stock_host::execution::{CrashPoint, ExecutionPlan};
use stock_host::safety::{
    AuthorityProcess, AuthorityRole, ColdBootInventory, Compatibility, CredentialOwnership,
    HostObservation,
};
use stock_host::service::{
    Clock, HostService, ReadinessSource, Request, StopSource, Time, Wire, may_reap,
};
use stock_ipc::{Handshake, PROTOCOL_VERSION, encode};
use stock_position::{Purpose, Side};
use stock_runtime::alert::EvidenceRef;
use stock_runtime::event::EventId;
use stock_runtime::lifecycle::{
    ConditionStatement, ConditionStatus, ReadyCondition as C, ServiceKind as K, ServiceState as S,
    ShutdownStep,
};
use stock_runtime::reaper::{ChildRecord, CommandHash, LeaseId, Pid};
use stock_runtime::tape::{DecisionStep, StepItem, StepKind};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-service-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    /// A fully deployed service: the cutover marker is written by the deployment step (never by
    /// `HostService::open`), then the bundle and the host sample are supplied.
    fn open(&self, kind: K, time: i64) -> HostService {
        stock_host::safety::select_rust(&self.0, &self.0).unwrap();
        let mut host =
            HostService::open(&self.0, kind, "test-session", now(time), policy(), 80).unwrap();
        host.select_release(compatibility()).unwrap();
        host.observe_host(host_observation(time), now(time), 10_000)
            .unwrap();
        host
    }
    fn db(&self, kind: K) -> Connection {
        Connection::open(self.0.join(if kind == K::Runtime {
            "runtime.sqlite"
        } else {
            "execution.sqlite"
        }))
        .unwrap()
    }
}
fn compatibility() -> Compatibility {
    Compatibility {
        release_identity: "a".repeat(64),
        runtime_schema: stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
        execution_schema: stock_domain::sqlite::EXECUTION_SCHEMA_VERSION,
        protocol: PROTOCOL_VERSION,
    }
}
fn host_observation(time: i64) -> HostObservation {
    HostObservation {
        inventory: ColdBootInventory {
            observed_at_ns: now(time).unix_ns,
            complete: true,
            old_autostart_enabled: Some(false),
            processes: vec![
                AuthorityProcess {
                    pid: 101,
                    role: AuthorityRole::Runtime,
                },
                AuthorityProcess {
                    pid: 102,
                    role: AuthorityRole::Execd,
                },
            ],
        },
        compatibility: compatibility(),
        credentials: CredentialOwnership {
            broker_owner: K::Execd,
            runtime_has_broker_credentials: false,
            surface_has_broker_credentials: false,
            isolated_service_identity: true,
        },
        available_disk_bytes: Some(2_000),
        minimum_disk_bytes: 1_000,
        database_integrity_ok: true,
        execution_service_healthy: true,
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn policy() -> LeasePolicy {
    LeasePolicy::new(1_000, 100, 10).unwrap()
}
fn now(n: i64) -> Time {
    Time {
        monotonic_ns: n,
        unix_ns: 1_000_000 + n,
    }
}
fn evidence(conditions: &[C], time: i64) -> Vec<ConditionStatement> {
    conditions
        .iter()
        .map(|c| {
            ConditionStatement::new(
                *c,
                ConditionStatus::Met,
                EvidenceRef::new("test-only observed evidence").unwrap(),
                now(time).unix_ns,
            )
            .unwrap()
        })
        .collect()
}
fn connect(a: &mut HostService, b: &mut HostService, time: i64) {
    let ah = a.begin_connection(now(time)).unwrap();
    let bh = b.begin_connection(now(time)).unwrap();
    a.receive_frame(bh, now(time)).unwrap();
    b.receive_frame(ah, now(time)).unwrap();
}
fn enqueue(host: &mut HostService, id: &str, time: i64) {
    host.request(
        Request::Reconcile {
            request_id: id.into(),
        },
        now(time),
    )
    .unwrap();
}
fn stop(host: &mut HostService, start: i64) {
    for time in start..start + 6 {
        host.tick(now(time), Vec::new(), true).unwrap();
        if host.snapshot().lifecycle_state == S::Stopped {
            return;
        }
    }
    panic!("did not stop: {:?}", host.snapshot());
}
fn lease_pid(db: &Connection) -> i64 {
    db.query_row("SELECT pid FROM writer_lease", [], |r| r.get(0))
        .unwrap()
}

fn account() -> AccountKey {
    AccountKey::new("KR-ACCT-1", MarketId::Kr).unwrap()
}

fn money(raw: i64) -> Money {
    Money::new(raw, 0).unwrap()
}

/// One strategy intent and the decision prefix it must carry. Whether the plan
/// is admitted is decided downstream; what these tests need is a plan that is
/// structurally valid, so the only thing that can refuse it is a gate.
fn execution_plan(side: Side, purpose: Purpose, intent_id: &str) -> ExecutionPlan {
    let pin = PositionPin::new(
        "pkg-S01".to_string(),
        "b".repeat(64),
        "1.0.0".to_string(),
        "scn-S01".to_string(),
        3,
        "pm.v1".to_string(),
        "dec-S01".to_string(),
        "S01".to_string(),
    )
    .unwrap();
    let ordering = |seq: u64| OrderingKey {
        engine_delivery_seq: seq,
        priority_class: 0,
        source_seq: seq,
        stable_id: format!("evt-{seq:04}"),
    };
    let intent = StrategyIntent::new(
        IntentId::new(intent_id).unwrap(),
        StrategyId::new("S01").unwrap(),
        pin,
        Some(LotId::new("lot-1").unwrap()),
        account(),
        InstrumentId::new("KR:005930").unwrap(),
        side,
        Qty::new(1, 0).unwrap(),
        None,
        ordering(1),
    )
    .unwrap()
    .with_provenance(ActionProvenance {
        book: EconomicBook::Shadow,
        actor: ActionActor::Auto,
    });
    let item = |kind: StepKind, seq: u64| {
        StepItem::new(
            kind,
            format!("{intent_id}-{}", kind.code()),
            "c".repeat(64),
            ordering(seq),
            Vec::new(),
        )
        .unwrap()
    };
    ExecutionPlan {
        intents: vec![intent],
        intent_revision: 1,
        expected_account_revision: 0,
        expected_position_revision: 0,
        purpose,
        tif: TimeInForce::Day,
        reservation_price: Price::new(1_000, 0).unwrap(),
        fee_budget: money(50),
        decision: DecisionStep::new(
            vec![EventId::new(format!("fact-{intent_id}")).unwrap()],
            vec![
                item(StepKind::CandidateTransition, 1),
                item(StepKind::ScenarioRevision, 2),
                item(StepKind::EntryPmIntent, 3),
            ],
        )
        .unwrap(),
    }
}

#[test]
fn randomized_startup_order_never_fabricates_runtime_or_execd_readiness() {
    for seed in 1_u64..=32 {
        let dir = Temp::new();
        let mut runtime = dir.open(K::Runtime, 0);
        let mut execd = dir.open(K::Execd, 0);
        let mut actions = [0, 1, 2, 3, 4, 5, 6];
        let mut rng = seed;
        for i in (1..actions.len()).rev() {
            rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
            actions.swap(i, (rng as usize) % (i + 1));
        }
        let mut rt = Vec::new();
        let mut ex = Vec::new();
        let mut handshake = false;
        for (index, action) in actions.into_iter().enumerate() {
            let time = index as i64 + 1;
            match action {
                0 => {
                    connect(&mut runtime, &mut execd, time);
                    handshake = true;
                }
                1 => rt.push(C::CalendarLoaded),
                2 => rt.push(C::CommonTruthHealth),
                3 => ex.push(C::CredentialHealth),
                4 => ex.push(C::BrokerRead),
                5 => ex.push(C::Reconcile),
                6 => ex.push(C::ExecutionModeLoaded),
                _ => unreachable!(),
            }
            let a = runtime.tick(now(time), evidence(&rt, time), false).unwrap();
            let b = execd.tick(now(time), evidence(&ex, time), false).unwrap();
            assert_eq!(a.lifecycle_state == S::Ready, rt.len() == 2 && handshake);
            assert_eq!(b.lifecycle_state == S::Ready, ex.len() == 4);
            assert!(a.new_risk_blocked && b.new_risk_blocked);
            assert!(!a.broker_write_capable && !b.broker_write_capable);
        }
    }
}

#[test]
fn runtime_without_execd_stays_non_ready_and_rejects_injected_handshake() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    let snapshot = runtime
        .tick(
            now(1),
            evidence(
                &[C::CalendarLoaded, C::CommonTruthHealth, C::StateRecovered],
                1,
            ),
            false,
        )
        .unwrap();
    assert_ne!(snapshot.lifecycle_state, S::Ready);
    assert!(!snapshot.broker_truth_healthy);
    assert!(
        runtime
            .tick(now(2), evidence(&[C::ExecdHandshake], 2), false)
            .is_err()
    );
    assert!(runtime.snapshot().fenced);
}

#[test]
fn nonempty_domain_requires_actual_recovery_evidence() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    dir.db(K::Runtime)
        .execute(
            "INSERT INTO pending_buys VALUES ('p','a','i','intent','reserve',1,0,NULL,0)",
            [],
        )
        .unwrap();
    let snapshot = runtime.tick(now(1), Vec::new(), false).unwrap();
    assert!(
        snapshot
            .missing
            .iter()
            .any(|m| m.condition == C::StateRecovered)
    );
}

#[test]
fn missing_credentials_never_promote_execd_and_submit_vocabulary_is_absent() {
    let dir = Temp::new();
    let mut execd = dir.open(K::Execd, 0);
    let snapshot = execd
        .tick(now(1), evidence(&[C::ExecutionModeLoaded], 1), false)
        .unwrap();
    assert_ne!(snapshot.lifecycle_state, S::Ready);
    assert!(!snapshot.broker_write_capable);
    for raw in [
        r#"{"type":"SUBMIT","order":{}}"#,
        r#"{"type":"LIVE_ENABLE"}"#,
        r#"{"request":"LIVE_ENABLE"}"#,
    ] {
        assert!(serde_json::from_str::<Wire>(raw).is_err());
        assert!(serde_json::from_str::<Request>(raw).is_err());
    }
}

#[test]
fn protocol_session_and_role_mismatches_isolate_until_new_connection() {
    for case in 0..3 {
        let dir = Temp::new();
        let mut host = dir.open(K::Runtime, 0);
        host.begin_connection(now(1)).unwrap();
        let hello = Wire::Hello {
            compatibility: Some(compatibility()),
            service: if case == 2 { K::Runtime } else { K::Execd },
            handshake: Handshake::new(
                if case == 1 { "wrong" } else { "test-session" },
                0,
                PROTOCOL_VERSION,
            )
            .unwrap(),
        }
        .control_frame()
        .unwrap();
        let mut bytes = encode(&hello);
        if case == 0 {
            bytes[5] = 99;
        }
        assert!(host.receive_bytes(&bytes, now(2)).is_err());
        assert!(!host.snapshot().execution_connected);
        let valid = Wire::Hello {
            compatibility: Some(compatibility()),
            service: K::Execd,
            handshake: Handshake::new("test-session", 0, PROTOCOL_VERSION).unwrap(),
        }
        .control_frame()
        .unwrap();
        assert!(host.receive_frame(valid, now(3)).is_err());
    }
}

#[test]
fn crash_after_enqueue_recovers_unacked_once_with_logical_dedup() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    let mut execd = dir.open(K::Execd, 0);
    connect(&mut runtime, &mut execd, 1);
    enqueue(&mut runtime, "request-one", 2);
    let original = runtime.replay(now(2)).unwrap();
    assert_eq!(original.len(), 1);
    drop(runtime); // abrupt: no ACK, drain or lease release
    let mut runtime = dir.open(K::Runtime, 3);
    assert!(runtime.snapshot().dirty_restart);
    connect(&mut runtime, &mut execd, 4);
    let replay = runtime.replay(now(4)).unwrap();
    assert_eq!(replay, original);
    let ack = execd
        .receive_frame(replay[0].clone(), now(5))
        .unwrap()
        .unwrap();
    // An ACK-loss retry never delivers the logical request a second time.
    execd.receive_frame(replay[0].clone(), now(5)).unwrap();
    assert_eq!(execd.snapshot().reconcile_requests, 1);
    runtime.receive_frame(ack, now(6)).unwrap();
    assert!(runtime.replay(now(6)).unwrap().is_empty());
    enqueue(&mut runtime, "request-one", 7);
    assert!(runtime.replay(now(7)).unwrap().is_empty());
    let count: i64 = dir
        .db(K::Execd)
        .query_row("SELECT count(*) FROM idempotency_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
}

#[test]
fn persisted_ack_is_not_replayed_after_restart() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    enqueue(&mut a, "acked", 2);
    let ack = b
        .receive_frame(a.replay(now(2)).unwrap().remove(0), now(3))
        .unwrap()
        .unwrap();
    a.receive_frame(ack, now(4)).unwrap();
    drop(a);
    drop(b);
    let mut a = dir.open(K::Runtime, 5);
    let mut b = dir.open(K::Execd, 5);
    connect(&mut a, &mut b, 6);
    assert!(a.replay(now(6)).unwrap().is_empty());
    assert_eq!(b.snapshot().reconcile_requests, 1);
}

#[test]
fn consumer_crash_before_ack_delivery_recovers_checkpoint_and_suppresses_replay() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    enqueue(&mut a, "received", 2);
    let frame = a.replay(now(2)).unwrap().remove(0);
    b.receive_frame(frame.clone(), now(3)).unwrap(); // returned ACK deliberately lost
    drop(b);
    let mut b = dir.open(K::Execd, 4);
    connect(&mut a, &mut b, 5); // durable receive ACK returned by handshake
    assert!(a.replay(now(5)).unwrap().is_empty());
    b.receive_frame(frame, now(6)).unwrap(); // ambiguous duplicate must verify receipt
    assert_eq!(b.snapshot().reconcile_requests, 1);
}

#[test]
fn commit_failure_does_not_ack_or_advance_consumer_checkpoint() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    enqueue(&mut a, "rollback", 2);
    let db = dir.db(K::Execd);
    db.execute_batch("CREATE TRIGGER deny_inbound BEFORE UPDATE ON ipc_session_state BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    assert!(
        b.receive_frame(a.replay(now(2)).unwrap().remove(0), now(3))
            .is_err()
    );
    assert!(b.snapshot().fenced);
    let count: i64 = db
        .query_row("SELECT count(*) FROM idempotency_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
    assert_eq!(a.snapshot().unacked_frames, 1);
}

#[test]
fn partial_frame_timeout_and_poison_preserve_durable_execution() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    enqueue(&mut a, "partial", 2);
    let frame = a.replay(now(2)).unwrap().remove(0);
    let bytes = encode(&frame);
    assert!(b.receive_bytes(&bytes[..8], now(3)).unwrap().is_empty());
    assert_eq!(b.snapshot().reconcile_requests, 0);
    assert!(b.receive_bytes(&bytes[8..], now(83)).is_err());
    assert!(b.receive_bytes(&bytes, now(84)).is_err());
    assert_eq!(b.snapshot().reconcile_requests, 0);
    connect(&mut a, &mut b, 85);
    let mut corrupt = bytes.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(b.receive_bytes(&corrupt, now(86)).is_err());
    connect(&mut a, &mut b, 87);
    let ack = b.receive_bytes(&bytes, now(88)).unwrap().remove(0);
    a.receive_frame(ack, now(89)).unwrap();
    assert_eq!(b.snapshot().reconcile_requests, 1);
}

#[test]
fn heartbeat_cadence_and_missed_heartbeat_permanently_fence_before_renewal() {
    let dir = Temp::new();
    let mut host = dir.open(K::Runtime, 0);
    let db = dir.db(K::Runtime);
    host.tick(now(99), Vec::new(), false).unwrap();
    let heartbeat = || {
        db.query_row("SELECT heartbeat_ns FROM writer_lease", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap()
    };
    assert_eq!(heartbeat(), now(0).unix_ns);
    host.tick(now(100), Vec::new(), false).unwrap();
    assert_eq!(heartbeat(), now(100).unix_ns);
    assert!(host.tick(now(400), Vec::new(), false).is_err());
    assert_eq!(heartbeat(), now(100).unix_ns);
    db.execute(
        "UPDATE writer_lease SET heartbeat_ns=?1",
        [now(401).unix_ns],
    )
    .unwrap();
    assert!(host.tick(now(401), Vec::new(), false).is_err());
    assert!(host.snapshot().fenced && host.snapshot().new_risk_blocked);
    assert_ne!(lease_pid(&db), 0);
}

/// Losing the lease row, the role, or the token is a loss of writer authority
/// and stays a hard fence. So does a monotonic clock that goes backwards: every
/// duration, deadline and lease age in the host is measured on it, so a
/// regression there means no elapsed time can be trusted.
#[test]
fn writer_ownership_loss_and_monotonic_regression_fail_closed() {
    for case in 0..3 {
        let dir = Temp::new();
        let mut host = dir.open(K::Runtime, 10);
        let db = dir.db(K::Runtime);
        let time = match case {
            0 => {
                db.execute("UPDATE writer_lease SET writer='STOCK_EXECD'", [])
                    .unwrap();
                now(11)
            }
            1 => {
                db.execute("UPDATE writer_lease SET lease_token=lease_token+1", [])
                    .unwrap();
                now(11)
            }
            // Monotonic time before the last accepted sample.
            _ => Time {
                monotonic_ns: 9,
                unix_ns: now(11).unix_ns,
            },
        };
        assert!(host.tick(time, Vec::new(), false).is_err());
        assert!(host.snapshot().fenced);
        assert_eq!(
            host.snapshot().fault,
            Some(if case == 2 {
                "MONOTONIC_REGRESSION"
            } else {
                "LEASE_HEALTH_FAILED"
            })
        );
    }
}

/// `plan/OPS.md` OPS-17 clock health, `IN-0014` P0-6: an OS wall-clock step is
/// a clock incident, not a loss of writer authority.
///
/// Both directions are exercised, and the four things the fault contract asks
/// for are each asserted: the writer is not fenced, clock health carries the
/// measured offset, new risk is refused while protective work is not, and the
/// lease keeps its deadlines on monotonic time — the renewed heartbeat carries
/// the monotonic projection, not the jumped wall reading, which is what used to
/// age the lease past its TTL and fence the service.
#[test]
fn wall_clock_jump_blocks_new_risk_but_keeps_protect_and_reconcile() {
    // The skew budget is the lease heartbeat interval: 100 ns under `policy()`.
    for jump_ns in [1_489_i64, -660] {
        let dir = Temp::new();
        let mut host = dir.open(K::Runtime, 0);
        let mut execd = dir.open(K::Execd, 0);
        connect(&mut host, &mut execd, 1);
        let db = dir.db(K::Runtime);
        host.initialize_execution_account(&account(), money(1_000_000), now(1))
            .expect("the runtime owns capital");
        assert!(host.snapshot().clock.healthy);
        assert_eq!(host.snapshot().clock.offset_ns, 0);
        assert_eq!(host.snapshot().clock.budget_ns, 100);

        // The OS clock steps. Monotonic time keeps its own pace.
        let jumped = |monotonic_ns: i64| Time {
            monotonic_ns,
            unix_ns: now(monotonic_ns).unix_ns + jump_ns,
        };
        host.tick(jumped(11), Vec::new(), false)
            .expect("a wall-clock step does not stop the service");
        let snapshot = host.snapshot();
        assert!(!snapshot.fenced, "{snapshot:?}");
        assert!(!snapshot.clock.healthy);
        assert_eq!(snapshot.clock.offset_ns, jump_ns);
        assert!(snapshot.clock.blocks_new_risk());

        // Reconcile: still accepted, still durably enqueued.
        host.request(
            Request::Reconcile {
                request_id: "after-jump".into(),
            },
            jumped(12),
        )
        .expect("reconcile stays callable through a degraded clock");
        assert_eq!(host.snapshot().reconcile_requests, 1);

        // New risk: refused by the clock gate, before any durable write, so the
        // refusal costs neither the lease nor the writer.
        let refused = host
            .submit_execution_plan(
                execution_plan(Side::Buy, Purpose::Add, "i-add"),
                stock_domain::exec_mode::ExecutionMode::Shadow,
                jumped(13),
                CrashPoint::None,
            )
            .expect_err("an ADD is new risk");
        assert_eq!(
            refused.to_string(),
            "host contract: clock health degraded: new risk is blocked"
        );
        assert!(!host.snapshot().fenced);

        // The lease heartbeat is due on the monotonic clock (100 ns) and is
        // written in the monotonic projection, not in the jumped wall frame.
        host.tick(jumped(150), Vec::new(), false)
            .expect("the lease is renewed across the jump");
        let heartbeat: i64 = db
            .query_row("SELECT heartbeat_ns FROM writer_lease", [], |r| r.get(0))
            .unwrap();
        assert_eq!(heartbeat, now(150).unix_ns);
        assert!(!host.snapshot().fenced);
    }
}

/// The other half of the same contract: risk reduction is never what the clock
/// gate stops. A protective exit reaches the durable layer and is refused there
/// for its own reason — the same reason, byte for byte, with a healthy clock
/// and with a degraded one.
#[test]
fn a_protective_exit_reaches_the_durable_layer_whatever_the_wall_clock_says() {
    let mut reasons = Vec::new();
    for offset_ns in [0_i64, 1_489] {
        let dir = Temp::new();
        let mut host = dir.open(K::Runtime, 0);
        host.initialize_execution_account(&account(), money(1_000_000), now(1))
            .expect("the runtime owns capital");
        let at = Time {
            monotonic_ns: 11,
            unix_ns: now(11).unix_ns + offset_ns,
        };
        host.tick(at, Vec::new(), false).expect("still running");
        assert_eq!(host.snapshot().clock.healthy, offset_ns == 0);
        let error = host
            .submit_execution_plan(
                execution_plan(Side::Sell, Purpose::ProtectiveExit, "i-exit"),
                stock_domain::exec_mode::ExecutionMode::Shadow,
                at,
                CrashPoint::None,
            )
            .expect_err("this account holds no lot to exit");
        reasons.push(error.to_string());
    }
    assert!(
        reasons[0].contains("sell without owned position"),
        "{reasons:?}"
    );
    assert_eq!(reasons[0], reasons[1], "the clock gate never saw the exit");
}

#[test]
fn pid_reuse_cannot_bypass_process_lock_and_reaper_checks_start_and_owner() {
    let dir = Temp::new();
    let _owner = dir.open(K::Runtime, 0);
    // Even an expired SQLite lease or the identical PID cannot override a live OS owner.
    assert!(
        HostService::open(&dir.0, K::Runtime, "test-session", now(2_000), policy(), 80).is_err()
    );
    let pid = Pid::new(123).unwrap();
    let child = ChildRecord::new(
        K::Runtime,
        pid,
        1,
        LeaseId::new("lease").unwrap(),
        2,
        CommandHash::new("hash").unwrap(),
    )
    .unwrap();
    assert!(!may_reap(&child, K::Runtime, pid, 3, false, 100, 10).unwrap());
    assert!(!may_reap(&child, K::Execd, pid, 1, false, 100, 10).unwrap());
    assert!(
        !may_reap(
            &child,
            K::Runtime,
            Pid::new(124).unwrap(),
            1,
            false,
            100,
            10
        )
        .unwrap()
    );
    assert!(may_reap(&child, K::Runtime, pid, 1, false, 100, 10).unwrap());
}

#[test]
fn runtime_shutdown_waits_for_pending_execution_and_outbox_handoff() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    enqueue(&mut a, "handoff", 2);
    let db = dir.db(K::Runtime);
    db.execute(
        "INSERT INTO pending_buys VALUES ('p','a','i','intent','reserve',1,0,NULL,0)",
        [],
    )
    .unwrap();
    for time in 3..9 {
        a.tick(now(time), Vec::new(), true).unwrap();
    }
    assert_eq!(
        a.snapshot().next_shutdown_step,
        Some(ShutdownStep::HandoffPendingExecution)
    );
    assert_ne!(lease_pid(&db), 0);
    db.execute("DELETE FROM pending_buys", []).unwrap();
    a.tick(now(9), Vec::new(), true).unwrap();
    assert_ne!(lease_pid(&db), 0); // unacked durable handoff remains
    let ack = b
        .receive_frame(a.replay(now(10)).unwrap().remove(0), now(10))
        .unwrap()
        .unwrap();
    a.receive_frame(ack, now(11)).unwrap();
    stop(&mut a, 12);
    assert_eq!(lease_pid(&db), 0);
}

#[test]
fn execd_shutdown_needs_pending_broker_safety_and_real_reconcile_evidence() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let db = dir.db(K::Execd);
    db.execute("INSERT INTO execution_reconcile VALUES ('r','a','i',NULL,'RECOVERING','{}','{}','pending',0,NULL)", []).unwrap();
    for time in 1..5 {
        host.tick(now(time), Vec::new(), true).unwrap();
    }
    assert_eq!(
        host.snapshot().next_shutdown_step,
        Some(ShutdownStep::ReconcilePendingBroker)
    );
    db.execute("UPDATE execution_reconcile SET resolved_at_ns=1", [])
        .unwrap();
    host.tick(now(5), Vec::new(), true).unwrap();
    assert_ne!(lease_pid(&db), 0); // resolved local row is not proof of broker truth
    for time in 6..10 {
        host.tick(
            now(time),
            evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time),
            true,
        )
        .unwrap();
    }
    assert_eq!(host.snapshot().lifecycle_state, S::Stopped);
    assert_eq!(lease_pid(&db), 0);
}

#[test]
fn execd_loss_degrades_truth_and_preserves_state_without_surface_dependency() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    let ready = a
        .tick(
            now(2),
            evidence(&[C::CalendarLoaded, C::CommonTruthHealth], 2),
            false,
        )
        .unwrap();
    assert_eq!(ready.lifecycle_state, S::Ready);
    enqueue(&mut a, "preserve", 3);
    a.disconnect(now(4), "EXECUTION_PEER_UNAVAILABLE").unwrap();
    let snapshot = a
        .tick(
            now(5),
            evidence(&[C::CalendarLoaded, C::CommonTruthHealth], 5),
            false,
        )
        .unwrap();
    assert_eq!(snapshot.lifecycle_state, S::Degraded);
    assert!(!snapshot.broker_truth_healthy);
    assert_eq!(snapshot.unacked_frames, 1);
    assert!(!dir.0.join("human.sqlite").exists());
    connect(&mut a, &mut b, 6);
    assert_eq!(a.replay(now(6)).unwrap().len(), 1);
}

#[test]
fn execution_backpressure_is_bounded_without_sequence_gaps() {
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    for i in 0..64 {
        enqueue(&mut a, &format!("r-{i}"), 2);
    }
    assert!(
        a.request(
            Request::Reconcile {
                request_id: "overflow".into()
            },
            now(2)
        )
        .is_err()
    );
    assert_eq!(a.replay(now(2)).unwrap().len(), 64);
    assert!(!a.snapshot().fenced);
}

#[test]
fn injected_clock_stop_and_failing_readiness_sources_drive_the_same_service() {
    struct ScriptClock(i64);
    impl Clock for ScriptClock {
        fn sample(&mut self) -> stock_host::service::Result<Time> {
            self.0 += 1;
            Ok(now(self.0))
        }
    }
    struct ScriptStop;
    impl StopSource for ScriptStop {
        fn stop_requested(&mut self) -> bool {
            true
        }
    }
    struct Failed;
    impl ReadinessSource for Failed {
        fn observe(
            &mut self,
            _: K,
            _: Time,
        ) -> stock_host::service::Result<Vec<ConditionStatement>> {
            Err(stock_host::service::HostError::Contract(
                "evidence unavailable",
            ))
        }
    }
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let mut clock = ScriptClock(0);
    for _ in 0..5 {
        host.step(&mut clock, &mut ScriptStop, &mut Failed).unwrap();
    }
    assert_eq!(host.snapshot().lifecycle_state, S::Stopped);
    assert_eq!(host.snapshot().fault, Some("READINESS_SOURCE_FAILED"));
}

#[test]
fn telemetry_flood_never_enters_host_execution_queue() {
    use stock_ipc::{ChannelTransport, Telemetry};
    let dir = Temp::new();
    let mut a = dir.open(K::Runtime, 0);
    let mut b = dir.open(K::Execd, 0);
    connect(&mut a, &mut b, 1);
    let mut telemetry = ChannelTransport::<Telemetry>::new("telemetry", 1, 80).unwrap();
    telemetry.connect(&telemetry.handshake()).unwrap();
    telemetry.enqueue(b"full").unwrap();
    for _ in 0..1000 {
        assert!(telemetry.enqueue(b"flood").is_err());
    }
    enqueue(&mut a, "execution", 2);
    let ack = b
        .receive_frame(a.replay(now(2)).unwrap().remove(0), now(2))
        .unwrap()
        .unwrap();
    a.receive_frame(ack, now(2)).unwrap();
    assert_eq!(a.snapshot().unacked_frames, 0);
}

#[test]
fn unsupported_session_reopen_does_not_reset_durable_state() {
    let dir = Temp::new();
    drop(dir.open(K::Runtime, 0));
    assert!(HostService::open(&dir.0, K::Runtime, "different", now(1), policy(), 80).is_err());
    let session: String = dir
        .db(K::Runtime)
        .query_row("SELECT session_id FROM ipc_session_state", [], |r| r.get(0))
        .unwrap();
    assert_eq!(session, "test-session");
}

#[test]
fn wrong_durable_writer_owner_cannot_be_taken_over_even_after_expiry() {
    let dir = Temp::new();
    drop(dir.open(K::Runtime, 0));
    let db = dir.db(K::Runtime);
    db.execute("UPDATE writer_lease SET writer='STOCK_EXECD'", [])
        .unwrap();
    assert!(
        HostService::open(&dir.0, K::Runtime, "test-session", now(2_000), policy(), 80).is_err()
    );
    let owner: String = db
        .query_row("SELECT writer FROM writer_lease", [], |r| r.get(0))
        .unwrap();
    assert_eq!(owner, "STOCK_EXECD");
}

#[test]
fn handshake_deadline_is_enforced_even_when_peer_never_sends_any_bytes() {
    let dir = Temp::new();
    let mut host = dir.open(K::Runtime, 0);
    host.begin_connection(now(1)).unwrap();
    let snapshot = host.tick(now(81), Vec::new(), false).unwrap();
    assert!(!snapshot.execution_connected);
    assert_eq!(snapshot.fault, Some("EXECUTION_PEER_TIMEOUT"));
    let hello = Wire::Hello {
        compatibility: Some(compatibility()),
        service: K::Execd,
        handshake: Handshake::new("test-session", 0, PROTOCOL_VERSION).unwrap(),
    }
    .control_frame()
    .unwrap();
    assert!(host.receive_frame(hello, now(82)).is_err());
}

#[test]
fn clean_shutdown_restarts_without_dirty_marker() {
    let dir = Temp::new();
    for kind in [K::Runtime, K::Execd] {
        let mut host = dir.open(kind, 0);
        stop(&mut host, 1);
        drop(host);
        let host = dir.open(kind, 10);
        assert!(!host.snapshot().dirty_restart);
        assert_eq!(host.snapshot().lease_token, 2);
    }
}

#[test]
fn legacy_duplicate_autostart_missing_inventory_and_host_faults_refuse_ready() {
    for fault in 0..13 {
        let dir = Temp::new();
        let mut host = dir.open(K::Execd, 0);
        let mut observation = host_observation(1);
        match fault {
            0 => observation.inventory.processes.push(AuthorityProcess {
                pid: 103,
                role: AuthorityRole::LegacyTrading,
            }),
            1 => observation.inventory.processes.push(AuthorityProcess {
                pid: 103,
                role: AuthorityRole::Runtime,
            }),
            2 => observation.inventory.old_autostart_enabled = Some(true),
            3 => observation.inventory.complete = false,
            4 => observation.available_disk_bytes = Some(999),
            5 => observation.available_disk_bytes = None,
            6 => observation.database_integrity_ok = false,
            7 => observation.execution_service_healthy = false,
            8 => observation.compatibility.runtime_schema += 1,
            9 => observation.compatibility.protocol += 1,
            10 => observation.compatibility.release_identity = "b".repeat(64),
            11 => observation.credentials.runtime_has_broker_credentials = true,
            _ => observation.inventory.old_autostart_enabled = None,
        }
        assert!(host.observe_host(observation, now(1), 100).is_err());
        let snapshot = host
            .tick(
                now(2),
                evidence(
                    &[
                        C::CredentialHealth,
                        C::BrokerRead,
                        C::Reconcile,
                        C::ExecutionModeLoaded,
                    ],
                    2,
                ),
                false,
            )
            .unwrap();
        assert_ne!(snapshot.lifecycle_state, S::Ready, "fault {fault}");
        assert!(!snapshot.host_safety_verified);
        assert!(snapshot.new_risk_blocked);
        // Safety traffic remains usable; a receipt is not broker reconciliation.
        assert!(host.request(Request::Health, now(3)).is_ok());
        enqueue(&mut host, "fault-reconcile", 4);
        assert_eq!(host.snapshot().reconcile_requests, 1);
    }
}

#[test]
fn missing_host_evidence_and_expiry_cannot_be_overridden_by_ready_flags() {
    let dir = Temp::new();
    let mut host =
        HostService::open(&dir.0, K::Execd, "test-session", now(0), policy(), 80).unwrap();
    let all = [
        C::CredentialHealth,
        C::BrokerRead,
        C::Reconcile,
        C::ExecutionModeLoaded,
    ];
    assert_ne!(
        host.tick(now(1), evidence(&all, 1), false)
            .unwrap()
            .lifecycle_state,
        S::Ready
    );
    host.select_release(compatibility()).unwrap();
    host.observe_host(host_observation(2), now(2), 10).unwrap();
    assert_eq!(
        host.tick(now(3), evidence(&all, 3), false)
            .unwrap()
            .lifecycle_state,
        S::Ready
    );
    assert_ne!(
        host.tick(now(13), evidence(&all, 13), false)
            .unwrap()
            .lifecycle_state,
        S::Ready
    );
}

#[test]
fn peer_bundle_mismatch_and_legacy_kill_cannot_override_rust_state() {
    let dir = Temp::new();
    let mut host = dir.open(K::Runtime, 0);
    let before = host.snapshot();
    std::fs::write(dir.0.join("kill_switch.json"), br#"{"active":false}"#).unwrap();
    std::fs::write(dir.0.join("runtime_state.json"), br#"{"ready":true}"#).unwrap();
    host.begin_connection(now(1)).unwrap();
    let mut peer = compatibility();
    peer.release_identity = "b".repeat(64);
    let hello = Wire::Hello {
        service: K::Execd,
        handshake: Handshake::new("test-session", 0, PROTOCOL_VERSION).unwrap(),
        compatibility: Some(peer),
    }
    .control_frame()
    .unwrap();
    assert!(host.receive_frame(hello, now(2)).is_err());
    assert!(!host.snapshot().execution_connected);
    assert_eq!(host.snapshot().lease_token, before.lease_token);
    assert!(dir.0.join(stock_host::safety::RUST_MARKER).exists());
    assert!(host.snapshot().new_risk_blocked);
}

/// `GPT-AUTO-CHECK-0056` residue: a refused host sample withdraws evidence and leaves the
/// service running read-only — unchanged — and now also says why, on the one document an
/// operator reads. The reason is a channel of its own: an accepted sample clears the code it
/// published and nothing else, so an incident another channel recorded in between survives.
#[test]
fn a_rejected_host_sample_reason_clears_on_the_next_accepted_sample() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let clean = host.tick(now(1), Vec::new(), false).unwrap();
    assert_eq!(clean.fault, None);
    assert!(clean.host_safety_verified);

    // A refused sample publishes the deployment's own refusal literal — the same value the
    // OS loop's `code()` lifts out of `HostError::Contract`.
    let mut incomplete = host_observation(2);
    incomplete.inventory.complete = false;
    let stock_host::service::HostError::Contract(reason) =
        host.observe_host(incomplete, now(2), 10_000).unwrap_err()
    else {
        panic!("a refused host sample is a contract refusal");
    };
    assert_eq!(
        reason,
        "cold boot inventory is incomplete; part of this machine went unobserved"
    );
    host.note_host_sample(Some(reason));
    let refused = host.tick(now(3), Vec::new(), false).unwrap();
    assert_eq!(refused.fault, Some(reason));
    assert!(!refused.host_safety_verified);
    assert!(
        !refused.fenced,
        "a refused sample withdraws, it does not fence"
    );
    assert_ne!(refused.lifecycle_state, S::Ready);

    // The next accepted sample clears it.
    host.observe_host(host_observation(4), now(4), 10_000)
        .unwrap();
    host.note_host_sample(None);
    let accepted = host.tick(now(5), Vec::new(), false).unwrap();
    assert_eq!(accepted.fault, None);
    assert!(accepted.host_safety_verified);

    // A fault another channel raised is not this channel's to clear.
    host.disconnect(now(6), "EXECUTION_PEER_TIMEOUT").unwrap();
    host.observe_host(host_observation(7), now(7), 10_000)
        .unwrap();
    host.note_host_sample(None);
    let disconnected = host.tick(now(8), Vec::new(), false).unwrap();
    assert_eq!(disconnected.fault, Some("EXECUTION_PEER_TIMEOUT"));
    assert!(
        disconnected.host_safety_verified,
        "the host sample itself was accepted"
    );
}

#[test]
fn database_schema_tamper_fences_without_file_repair() {
    let dir = Temp::new();
    let mut host = dir.open(K::Runtime, 0);
    dir.db(K::Runtime)
        .pragma_update(None, "user_version", 999)
        .unwrap();
    assert!(host.observe_host(host_observation(1), now(1), 100).is_err());
    assert!(host.snapshot().fenced);
    assert!(host.snapshot().new_risk_blocked);
    assert!(!host.snapshot().broker_write_capable);
}

/// `HostService::open` alone is not a deployed service. Without `select_release` AND
/// `observe_host` the host-owned condition stays NotMet for every tick, no matter how much
/// external readiness evidence arrives — the deployment adapter is not optional.
#[test]
fn raw_open_without_release_and_host_sample_can_never_reach_ready() {
    for (kind, conditions) in [
        (
            K::Runtime,
            &[C::StateRecovered, C::CalendarLoaded, C::CommonTruthHealth][..],
        ),
        (
            K::Execd,
            &[
                C::CredentialHealth,
                C::BrokerRead,
                C::Reconcile,
                C::ExecutionModeLoaded,
            ][..],
        ),
    ] {
        let dir = Temp::new();
        let mut host =
            HostService::open(&dir.0, kind, "test-session", now(0), policy(), 80).unwrap();
        assert!(
            !dir.0.join(stock_host::safety::RUST_MARKER).exists(),
            "open must not cut over"
        );
        for time in 1..=6 {
            let snapshot = host
                .tick(now(time), evidence(conditions, time), false)
                .unwrap();
            assert_ne!(snapshot.lifecycle_state, S::Ready, "{kind:?} at {time}");
            assert!(!snapshot.host_safety_verified);
            assert!(snapshot.release_identity.is_none());
            assert!(snapshot.new_risk_blocked);
            assert!(!snapshot.broker_write_capable);
        }
        let missing: Vec<_> = host
            .snapshot()
            .missing
            .iter()
            .map(|m| m.condition)
            .collect();
        assert!(missing.contains(&if kind == K::Runtime {
            C::SchemaMigrationDone
        } else {
            C::CredentialHealth
        }));
    }
}

/// The marker binds one authority root to one SQLite home. A second service directory cannot
/// quietly share the root the Python fence watches.
#[test]
fn authority_marker_binds_a_single_state_directory() {
    let dir = Temp::new();
    let other = dir.0.join("second-service");
    std::fs::create_dir(&other).unwrap();
    stock_host::safety::select_rust(&dir.0, &dir.0).unwrap();
    stock_host::safety::select_rust(&dir.0, &dir.0).expect("same deployment is idempotent");
    assert!(stock_host::safety::select_rust(&dir.0, &other).is_err());
    assert!(
        std::fs::read_to_string(dir.0.join(stock_host::safety::RUST_MARKER))
            .unwrap()
            .contains("NO_PYTHON_FALLBACK")
    );
}
