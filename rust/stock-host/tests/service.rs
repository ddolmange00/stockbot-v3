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
use stock_host::clock_sync::{
    ClockSyncPolicy, ClockSyncProbe, ClockSyncVerdict, SntpRequest, interpret,
};
use stock_host::execution::{CrashPoint, ExecutionPlan};
use stock_host::safety::{
    AuthorityProcess, AuthorityRole, ColdBootInventory, Compatibility, CredentialOwnership,
    HostObservation,
};
use stock_host::service::{
    Clock, ClockSyncStatus, HostService, ReadinessSource, Request, StopSource, Time, Wire, may_reap,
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

#[path = "support/clock_source.rs"]
mod clock_source;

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
    ///
    /// A deployed service also has an authoritative time source answering it. Without one the
    /// clock is UNKNOWN and new risk is blocked, which is the production default and what
    /// `a_stably_skewed_boot_clock_blocks_new_risk_until_external_sync_is_healthy` asserts.
    fn open(&self, kind: K, time: i64) -> HostService {
        let mut host = self.open_unsynced(kind, time);
        host.note_clock_sync(Ok(synchronized(time)), &clock_policy(), now(time));
        host
    }
    /// The same service before any external clock measurement reaches it.
    fn open_unsynced(&self, kind: K, time: i64) -> HostService {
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
            execd_has_broker_credentials: true,
            isolated_service_identity: true,
            paper_identity_exemption: None,
            live_same_principal: None,
            execd_paper_credentials: false,
            execd_live_credentials: false,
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
/// The fixture's declared time source. The address is never dialled here: the
/// verdicts below are supplied directly, and the goldens that do dial one start
/// a loopback responder.
fn clock_policy() -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec!["127.0.0.1:123".to_string()],
        timeout_ns: 1_000_000,
        max_rtt_ns: 1_000_000,
        skew_budget_ns: 1_000,
        max_age_ns: 10_000,
    }
}
/// An external measurement taken at `time`, agreeing with this host.
fn synchronized(time: i64) -> ClockSyncVerdict {
    ClockSyncVerdict {
        source: "127.0.0.1:123".to_string(),
        offset_ns: 0,
        rtt_ns: 1,
        measured_mono_ns: now(time).monotonic_ns,
        measured_unix_ns: now(time).unix_ns,
    }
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
        price_band: None,
        session: Default::default(),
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
            // SB-48 D-6: new risk is open exactly while READY (unfenced, the
            // clock synchronized); no paper venue takes orders here.
            assert_eq!(a.new_risk_blocked, a.lifecycle_state != S::Ready);
            assert_eq!(b.new_risk_blocked, b.lifecycle_state != S::Ready);
            assert!(!a.broker_write_capable && !b.broker_write_capable);
        }
    }
}

/// SB-48 D-6: the Shadow venue states `EXECUTION_MODE_LOADED` only once it
/// opened with its modes — before that execd cannot become `READY` on the
/// venue's evidence.
#[test]
fn execd_reaches_ready_once_its_mode_is_loaded() {
    let mut venue = stock_host::shadow_config::VenueReadiness::new();
    let mode = |venue: &stock_host::shadow_config::VenueReadiness| {
        venue
            .statements(now(1))
            .unwrap()
            .into_iter()
            .find(|statement| statement.condition() == C::ExecutionModeLoaded)
            .map(|statement| statement.status())
    };
    assert_eq!(mode(&venue), Some(ConditionStatus::NotMet));
    venue.mode_loaded("SHADOW_VENUE_OPENED test");
    assert_eq!(mode(&venue), Some(ConditionStatus::Met));
}

/// Lead 46 2026-10-13: execd's driver failing tick after tick is a
/// `DriverStall` on the snapshot — `stalled` after twenty failed ticks or a
/// minute of them, whichever comes first — and a step clears it.
#[test]
fn a_driver_failing_tick_after_tick_stalls_and_a_step_clears_it() {
    let dir = Temp::new();
    let mut execd = dir.open(K::Execd, 0);
    assert!(execd.snapshot().driver_stall.is_none());
    let fail = |execd: &mut HostService, at: Time| {
        execd.note_driver_step(
            Some(("EXECUTION_TRANSPORT_FAILED", "oversized".to_string())),
            at,
        )
    };
    // Nineteen failures inside the minute: failing, not yet stalled.
    for tick in 1..=19 {
        assert!(!fail(&mut execd, now(tick)));
    }
    let failing = execd.snapshot().driver_stall.unwrap();
    assert_eq!((failing.failed_ticks, failing.stalled), (19, false));
    assert_eq!(failing.since_unix_ns, now(1).unix_ns);
    // The twentieth stalls it, once.
    assert!(fail(&mut execd, now(20)));
    assert!(!fail(&mut execd, now(21)));
    assert!(execd.snapshot().driver_stall.unwrap().stalled);
    // A step clears it; a new run starts over.
    assert!(!execd.note_driver_step(None, now(22)));
    assert!(execd.snapshot().driver_stall.is_none());
    // A slow loop: two failures a minute apart stall it as well.
    assert!(!fail(&mut execd, now(100)));
    assert!(fail(
        &mut execd,
        now(100 + stock_host::service::DRIVER_STALL_AFTER_NS)
    ));
    let stalled = execd.snapshot().driver_stall.unwrap();
    assert_eq!((stalled.failed_ticks, stalled.stalled), (2, true));
    let document = serde_json::to_value(execd.snapshot()).unwrap();
    assert_eq!(document["driver_stall"]["stalled"], true, "{document:#}");
}

/// SB-48 D-6: new risk is blocked unless the service is `READY`, unfenced
/// and its clock synchronized; execd may write to a broker only while `READY`
/// with a paper venue taking orders, and the runtime never.
#[test]
fn the_snapshot_flags_follow_the_state() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    let mut execd = dir.open(K::Execd, 0);
    connect(&mut runtime, &mut execd, 1);
    let all = [
        C::CredentialHealth,
        C::BrokerRead,
        C::Reconcile,
        C::ExecutionModeLoaded,
    ];
    let three = execd.tick(now(2), evidence(&all[..3], 2), false).unwrap();
    assert_ne!(three.lifecycle_state, S::Ready, "the mode not loaded");
    assert!(three.new_risk_blocked && !three.broker_write_capable);
    execd.note_broker_write(true);
    let ready = execd.tick(now(3), evidence(&all, 3), false).unwrap();
    assert_eq!(ready.lifecycle_state, S::Ready);
    assert!(!ready.new_risk_blocked);
    assert!(ready.broker_write_capable);
    execd.note_broker_write(false);
    assert!(
        !execd.snapshot().broker_write_capable,
        "no paper venue takes orders"
    );
    // A condition lost after READY: DEGRADED, new risk blocked again.
    execd.note_broker_write(true);
    let lost = execd.tick(now(4), evidence(&all[..3], 4), false).unwrap();
    assert_eq!(lost.lifecycle_state, S::Degraded);
    assert!(lost.new_risk_blocked && !lost.broker_write_capable);
    // The runtime never writes to a broker.
    let rt = runtime
        .tick(
            now(5),
            evidence(&[C::CalendarLoaded, C::CommonTruthHealth], 5),
            false,
        )
        .unwrap();
    assert_eq!(rt.lifecycle_state, S::Ready);
    assert!(!rt.new_risk_blocked && !rt.broker_write_capable);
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
/// for its own reason — the same reason, byte for byte, with a healthy clock,
/// with a locally stepped one, and with one no authoritative source has ever
/// measured.
///
/// The third case is the one the external axis makes possible: adding
/// Windows Time/NTP health to the verdict could have taken the exits away from
/// every host that cannot reach a time server, which is the opposite of
/// fail-safe. It blocks new risk and nothing else.
#[test]
fn a_protective_exit_reaches_the_durable_layer_whatever_the_wall_clock_says() {
    let mut reasons = Vec::new();
    for (offset_ns, measured) in [(0_i64, true), (1_489, true), (0, false)] {
        let dir = Temp::new();
        let mut host = if measured {
            dir.open(K::Runtime, 0)
        } else {
            dir.open_unsynced(K::Runtime, 0)
        };
        host.initialize_execution_account(&account(), money(1_000_000), now(1))
            .expect("the runtime owns capital");
        let at = Time {
            monotonic_ns: 11,
            unix_ns: now(11).unix_ns + offset_ns,
        };
        host.tick(at, Vec::new(), false).expect("still running");
        let clock = host.snapshot().clock;
        assert_eq!(clock.healthy, measured && offset_ns == 0, "{clock:?}");
        assert_eq!(
            clock.status,
            if measured {
                ClockSyncStatus::Healthy
            } else {
                ClockSyncStatus::Unknown
            }
        );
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
    assert_eq!(
        reasons[0], reasons[2],
        "an unmeasured clock does not take the exits away either"
    );
}

/// `GPT-AUTO-CHECK-0058`/`0059` P0-1, `IN-0014` P0-6, `plan/OPS.md` OPS-17: a
/// machine whose wall clock has been wrong since boot.
///
/// The local axis provably cannot see this. The host's wall clock and its
/// monotonic clock advance together here, exactly as they do on a desk that came
/// up ten minutes wrong and then ran normally, so the wall-versus-anchor offset
/// is zero at every instant below. Before this golden that zero *was* clock
/// health, and an initially skewed machine admitted new risk forever.
///
/// What decides now is an authoritative source, measured over a real SNTP
/// exchange with a loopback server this test owns. All four of its verdicts are
/// exercised and only one of them opens the gate:
///
/// | `clock.status` | new risk | reconcile |
/// |---|---|---|
/// | `UNKNOWN` (never measured) | refused | callable |
/// | `SKEWED` (outside the budget) | refused | callable |
/// | `STALE` (older than the age limit) | refused | callable |
/// | `HEALTHY` | admitted | callable |
#[test]
fn a_stably_skewed_boot_clock_blocks_new_risk_until_external_sync_is_healthy() {
    let dir = Temp::new();
    let mut host = dir.open_unsynced(K::Runtime, 0);
    let mut execd = dir.open_unsynced(K::Execd, 0);
    connect(&mut host, &mut execd, 1);
    host.initialize_execution_account(&account(), money(1_000_000), now(2))
        .expect("the runtime owns capital");

    // ---- UNKNOWN: nothing external has answered yet.
    let clock = host.snapshot().clock;
    assert_eq!(
        (clock.offset_ns, clock.local_healthy),
        (0, true),
        "the local axis is self-consistent and therefore blind: {clock:?}"
    );
    assert_eq!(clock.status, ClockSyncStatus::Unknown);
    assert_eq!(clock.external, None);
    assert!(
        !clock.healthy && clock.blocks_new_risk(),
        "an unmeasured clock is not a healthy clock: {clock:?}"
    );
    refuses_new_risk_and_keeps_reconcile(&mut host, 3, "i-unknown");

    // ---- SKEWED: a real exchange with a server that is ten minutes ahead.
    let ahead = clock_source::TimeSource::start(clock_source::Answer::skewed_by(600_000_000_000));
    let policy = dialled(ahead.address(), 10_000);
    let verdict = ClockSyncProbe::new(policy.clone())
        .measure(now(5).monotonic_ns)
        .expect("the loopback time source answers");
    assert!(
        (verdict.offset_ns - 600_000_000_000).abs() < 1_000_000_000,
        "the measured offset is the server's own error: {verdict:?}"
    );
    assert_eq!(verdict.source, ahead.address());
    host.note_clock_sync(Ok(verdict), &policy, now(5));
    let clock = host.snapshot().clock;
    assert_eq!(clock.status, ClockSyncStatus::Skewed);
    assert!(clock.local_healthy && !clock.healthy, "{clock:?}");
    assert_eq!(clock.sync_fault, None, "the measurement itself succeeded");
    refuses_new_risk_and_keeps_reconcile(&mut host, 6, "i-skewed");

    // ---- STALE: an agreeing measurement that is older than the age limit.
    let source = clock_source::TimeSource::start(clock_source::Answer::SYNCHRONIZED);
    let agreed = ClockSyncProbe::new(dialled(source.address(), 10_000))
        .measure(now(9).monotonic_ns)
        .expect("the loopback time source answers");
    assert!(
        agreed.offset_ns.abs() < 1_000_000_000,
        "a server that agrees measures no skew: {agreed:?}"
    );
    host.note_clock_sync(Ok(agreed.clone()), &dialled(source.address(), 1), now(11));
    let clock = host.snapshot().clock;
    assert_eq!(clock.status, ClockSyncStatus::Stale);
    assert_eq!(
        clock.external.as_ref().map(|e| e.age_ns),
        Some(2),
        "the age is measured on the monotonic clock: {clock:?}"
    );
    assert!(!clock.healthy, "{clock:?}");
    refuses_new_risk_and_keeps_reconcile(&mut host, 12, "i-stale");

    // ---- A failed measurement does not discard the held one and does not
    // invent a number: the reason reaches the health document and the held
    // measurement keeps ageing on its own.
    host.note_clock_sync(
        Err("CLOCK_SYNC_NO_REPLY"),
        &dialled(source.address(), 1),
        now(13),
    );
    let clock = host.snapshot().clock;
    assert_eq!(clock.sync_fault, Some("CLOCK_SYNC_NO_REPLY"));
    assert_eq!(
        clock.external.as_ref().map(|e| e.offset_ns),
        Some(agreed.offset_ns),
        "a failure is not an offset: {clock:?}"
    );
    assert_eq!(clock.status, ClockSyncStatus::Stale);

    // ---- HEALTHY: the same source inside both budgets admits new risk.
    let fresh = ClockSyncProbe::new(dialled(source.address(), 10_000))
        .measure(now(14).monotonic_ns)
        .expect("the loopback time source answers");
    host.note_clock_sync(Ok(fresh), &dialled(source.address(), 10_000), now(14));
    let clock = host.snapshot().clock;
    assert_eq!(clock.status, ClockSyncStatus::Healthy);
    assert_eq!(clock.sync_fault, None);
    assert!(clock.healthy && !clock.blocks_new_risk(), "{clock:?}");
    // The gate is open: the very plan the three degraded states refused now
    // reaches the durable layer and is admitted there — no pair's broker truth
    // is judged at admission (FIX-1025 D2).
    host.submit_execution_plan(
        execution_plan(Side::Buy, Purpose::Add, "i-admitted"),
        stock_domain::exec_mode::ExecutionMode::Shadow,
        now(15),
        CrashPoint::None,
    )
    .expect("the clock gate is open and nothing else refuses it");
}

/// The invariant every degraded clock state shares: an ADD is refused by the
/// clock gate before any durable write, reconcile is still accepted and durably
/// enqueued, and the writer keeps its lease.
///
/// What a protective exit does under a degraded clock is the neighbouring
/// golden, `a_protective_exit_reaches_the_durable_layer_whatever_the_wall_clock_says`.
/// It needs a host of its own because the durable layer fences a writer that
/// hands it an impossible sell, and the point being proven is that the exit got
/// that far.
fn refuses_new_risk_and_keeps_reconcile(host: &mut HostService, time: i64, intent: &str) {
    let refused = host
        .submit_execution_plan(
            execution_plan(Side::Buy, Purpose::Add, intent),
            stock_domain::exec_mode::ExecutionMode::Shadow,
            now(time),
            CrashPoint::None,
        )
        .expect_err("an ADD is new risk");
    assert_eq!(
        refused.to_string(),
        "host contract: clock health degraded: new risk is blocked"
    );
    let before = host.snapshot().reconcile_requests;
    host.request(
        Request::Reconcile {
            request_id: format!("{intent}-reconcile"),
        },
        now(time),
    )
    .expect("reconcile stays callable through a degraded clock");
    assert_eq!(host.snapshot().reconcile_requests, before + 1);
    assert!(
        !host.snapshot().fenced,
        "a refused admission costs neither the lease nor the writer"
    );
}

/// A policy that really dials `server`.
fn dialled(server: &str, max_age_ns: i64) -> ClockSyncPolicy {
    ClockSyncPolicy {
        servers: vec![server.to_string()],
        timeout_ns: 2_000_000_000,
        max_rtt_ns: 1_000_000_000,
        skew_budget_ns: 1_000_000_000,
        max_age_ns,
    }
}

/// RFC 4330 section 5 arithmetic and the reply-rejection rules, with no socket
/// at all.
///
/// The offset must come from **all four** timestamps: a client that used only
/// `t3 - t4` would report the server's error plus half the round trip, and a
/// client that trusted a reply it never asked for could be walked anywhere by an
/// off-path forgery.
///
/// The tolerances below are 4 ns, which is the NTP wire format's own quantum:
/// the 32-bit binary fraction resolves ~0.233 ns and the offset averages two
/// converted timestamps. They are not a slack budget; every assertion is on a
/// quantity measured in milliseconds or seconds.
#[test]
fn sntp_offset_is_computed_from_all_four_timestamps_and_rejects_bad_replies() {
    const T1: i64 = 1_700_000_000_000_000_000;
    // A server whose clock reads one second ahead, answering 20 ms into a 40 ms
    // round trip and taking 2 ms to turn the packet around.
    const T2: i64 = T1 + 20_000_000 + 1_000_000_000;
    const T3: i64 = T2 + 2_000_000;
    const T4: i64 = T1 + 40_000_000;
    const QUANTUM_NS: i64 = 4;
    let request = SntpRequest::new(T1).expect("a representable originate instant");

    let measured = interpret(&reply(&request, T2, T3), &request, T4, 250_000_000)
        .expect("a well formed stratum-2 reply");
    assert!(
        (measured.offset_ns - ((T2 - T1) + (T3 - T4)) / 2).abs() <= QUANTUM_NS,
        "offset = ((t2-t1)+(t3-t4))/2: {measured:?}"
    );
    assert!(
        (measured.rtt_ns - ((T4 - T1) - (T3 - T2))).abs() <= QUANTUM_NS,
        "delay = (t4-t1)-(t3-t2): {measured:?}"
    );
    assert!(
        (measured.offset_ns - 1_001_000_000).abs() <= QUANTUM_NS,
        "the server's real error, not its error plus half the trip: {measured:?}"
    );

    // Each pair moves what it should. Shifting the server's two timestamps moves
    // the offset and leaves the delay alone; shifting the local t4 lengthens the
    // delay and takes half of that off the offset.
    let later = interpret(
        &reply(&request, T2 + 500_000_000, T3 + 500_000_000),
        &request,
        T4,
        250_000_000,
    )
    .expect("a well formed reply");
    assert!((later.offset_ns - measured.offset_ns - 500_000_000).abs() <= QUANTUM_NS);
    assert!((later.rtt_ns - measured.rtt_ns).abs() <= QUANTUM_NS);
    let slower = interpret(
        &reply(&request, T2, T3),
        &request,
        T4 + 10_000_000,
        250_000_000,
    )
    .expect("a well formed reply");
    assert!((slower.rtt_ns - measured.rtt_ns - 10_000_000).abs() <= QUANTUM_NS);
    assert!((slower.offset_ns - measured.offset_ns + 5_000_000).abs() <= QUANTUM_NS);

    // Every refusal names itself, and none of them yields a number.
    let good = reply(&request, T2, T3);
    let mut kiss_of_death = good;
    kiss_of_death[1] = 0;
    let mut reserved = good;
    reserved[1] = 16;
    let mut unsynchronized = good;
    unsynchronized[0] |= 0b1100_0000;
    let mut client_mode = good;
    client_mode[0] = 0b00_100_011;
    let mut forged = good;
    forged[24..32].copy_from_slice(&[0; 8]);
    let mut no_transmit = good;
    no_transmit[40..48].copy_from_slice(&[0; 8]);
    for (bytes, expected) in [
        (&good[..47], "CLOCK_SYNC_SHORT_REPLY"),
        (&kiss_of_death[..], "CLOCK_SYNC_KISS_OF_DEATH"),
        (&reserved[..], "CLOCK_SYNC_STRATUM_RESERVED"),
        (&unsynchronized[..], "CLOCK_SYNC_UNSYNCHRONIZED"),
        (&client_mode[..], "CLOCK_SYNC_NOT_A_SERVER_REPLY"),
        (&forged[..], "CLOCK_SYNC_BOGUS_ORIGIN"),
        (&no_transmit[..], "CLOCK_SYNC_NO_TRANSMIT_TIMESTAMP"),
    ] {
        assert_eq!(
            interpret(bytes, &request, T4, 250_000_000).expect_err(expected),
            expected
        );
    }
    // A round trip wider than the budget carries an offset estimate worse than
    // the budget it would be judged against, and a reply that arrived before it
    // was sent is not a measurement at all.
    assert_eq!(
        interpret(&good, &request, T4, 1_000).expect_err("40 ms exceeds 1 us"),
        "CLOCK_SYNC_ROUND_TRIP_TOO_LONG"
    );
    assert_eq!(
        interpret(&good, &request, T1 - 1_000_000, 250_000_000).expect_err("t4 precedes t1"),
        "CLOCK_SYNC_NEGATIVE_ROUND_TRIP"
    );
}

/// A stratum-2 server reply to `request` carrying the given receive/transmit
/// instants. The NTP encoding is written here, independently of the client's own
/// conversion, so agreement between them is evidence rather than tautology.
fn reply(request: &SntpRequest, t2_unix_ns: i64, t3_unix_ns: i64) -> [u8; 48] {
    let mut packet = [0_u8; 48];
    packet[0] = 0b00_100_100; // LI = 0, VN = 4, Mode = 4 (server)
    packet[1] = 2;
    packet[24..32].copy_from_slice(&request.packet()[40..48]);
    packet[32..40].copy_from_slice(&clock_source::ntp(t2_unix_ns).to_be_bytes());
    packet[40..48].copy_from_slice(&clock_source::ntp(t3_unix_ns).to_be_bytes());
    packet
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

/// FIX-1025 A1/A2 acceptance (the 10-25 03:27 stop): four unresolved
/// position-level reconcile rows — no order, expected 0 = observed 0, written
/// `DIVERGED_UNKNOWN` only because the answer arrived after its validity
/// (DT, PAYX, RS, RSG on US-PAPER-1) — and no broker statement at all (a
/// first boot without one, SB-40). A finding is evidence, not work, and the
/// broker's statements never hold a drain: execd stops within a few ticks —
/// far inside `stop_timeout_ms` (120 s) — and the rows stay as they were.
#[test]
fn execd_drain_ends_within_the_stop_timeout_over_unresolved_reconcile_findings() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let db = dir.db(K::Execd);
    for symbol in ["DT", "PAYX", "RS", "RSG"] {
        db.execute(
            "INSERT INTO execution_reconcile VALUES (?1,'US-PAPER-1',?2,NULL,'DIVERGED_UNKNOWN',\
             '0','{\"position_qty\":0,\"orders\":[]}','account/instrument reconcile',0,NULL)",
            rusqlite::params![format!("rc:{symbol}"), format!("US:{symbol}")],
        )
        .unwrap();
    }
    stop(&mut host, 1);
    let stopped = host.snapshot();
    assert_eq!(stopped.lifecycle_state, S::Stopped);
    assert_eq!(stopped.shutdown_hold, None);
    assert_eq!(lease_pid(&db), 0);
    let stop_timeout_ns: i64 = 120_000 * 1_000_000;
    assert!(
        now(7).monotonic_ns - now(1).monotonic_ns < stop_timeout_ns,
        "the drain took at most six ticks"
    );
    let unresolved: i64 = db
        .query_row(
            "SELECT count(*) FROM execution_reconcile WHERE resolved_at_ns IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        unresolved, 4,
        "the findings are kept as evidence, untouched"
    );
}

/// 2026-10-25 (FIX-1025): execd fenced `DURABLE_STATE_FAILED` at its drain
/// when the FULL checkpoint answered busy. A reader holding an older snapshot
/// — another connection's read transaction across a later commit — keeps it
/// busy; that is not damage: the drain flushes what it can, stops, releases
/// its lease and is not fenced.
#[test]
fn a_busy_checkpoint_at_the_drain_is_no_fence() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    host.tick(now(1), Vec::new(), false).unwrap();
    let reader = dir.db(K::Execd);
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT count(*) FROM orders", [], |r| r.get(0))
        .unwrap();
    // A commit after the reader's snapshot: the checkpoint cannot pass it.
    dir.db(K::Execd)
        .execute(
            "INSERT INTO execution_reconcile VALUES ('r-late','a','i',NULL,'MATCHED','{}','{}',\
             'after the reader',0,0)",
            [],
        )
        .unwrap();
    stop(&mut host, 2);
    let stopped = host.snapshot();
    assert_eq!(stopped.lifecycle_state, S::Stopped);
    assert!(!stopped.fenced, "{stopped:?}");
    assert_eq!(stopped.fault, None);
    reader.execute_batch("COMMIT").unwrap();
    assert_eq!(lease_pid(&dir.db(K::Execd)), 0);
}

/// An order still open does hold the drain (the one thing a finding was
/// counted with), and only it: once it is terminal execd stops.
#[test]
fn execd_drain_waits_for_an_open_order_not_for_findings() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let db = dir.db(K::Execd);
    db.execute("INSERT INTO execution_reconcile VALUES ('r','a','i',NULL,'RECOVERING','{}','{}','pending',0,NULL)", []).unwrap();
    drain_order(&db, "o-buy", "BUY", "INTENT");
    for time in 1..5 {
        host.tick(now(time), Vec::new(), true).unwrap();
    }
    assert_eq!(
        host.snapshot().next_shutdown_step,
        Some(ShutdownStep::ReconcilePendingBroker)
    );
    assert_eq!(
        host.snapshot().shutdown_hold.as_deref(),
        Some("PENDING_WORK: 1 orders, 0 capital reservations outstanding"),
        "the order, not the finding"
    );
    db.execute("UPDATE orders SET state='REJECTED'", [])
        .unwrap();
    stop(&mut host, 5);
    assert_eq!(host.snapshot().shutdown_hold, None);
    assert_eq!(lease_pid(&db), 0);
}

/// The runtime drains and stops before execd (the supervisor mirrors its
/// drain), so a broker-truth restatement execd sent as it left is never
/// acknowledged. While the runtime is connected every unacknowledged frame
/// holds execd's drain; once it is gone only a frame that carries more than a
/// restatement does — an execution event. A reconcile that names a divergence
/// does not (FIX-1025 A2). With no event left, execd reconciles, persists,
/// releases its lease and stops, and the restatement stays in its outbox for
/// the next handshake.
#[test]
fn execd_drain_is_held_by_handoff_but_not_by_a_divergence_or_a_restatement_nobody_can_ack() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    let mut execd = dir.open(K::Execd, 0);
    connect(&mut runtime, &mut execd, 1);
    let instrument = InstrumentId::new("KR:005930").unwrap();
    execd
        .reconcile_execution(
            stock_host::execution::ReconcileObservation {
                observation_id: "obs-1".into(),
                account_id: "KR-ACCT-1".into(),
                instrument_id: instrument,
                observed_at_ns: now(2).unix_ns,
                valid_until_ns: now(2).unix_ns + 1_000,
                position_qty: Some(Qty::new(0, 0).unwrap()),
                orders: Vec::new(),
                scope: stock_host::execution::ObservationScope::AllOrders,
            },
            now(2),
        )
        .unwrap();
    assert_eq!(
        execd.snapshot().unacked_frames,
        0,
        "a reconcile sends nothing (FIX-1025 A11)"
    );
    // The one restatement execd still sends: the account's broker cash.
    let cash = Money::new(1_000_000, 0).unwrap();
    assert!(
        execd
            .publish_broker_cash(
                stock_host::execution::BrokerCashObservation {
                    account_id: "KR-PAPER-1".into(),
                    market: MarketId::Kr,
                    venue: "KIS_PAPER".into(),
                    orderable_cash: Some(cash),
                    deposit: Some(cash),
                    as_of_ns: Some(now(2).unix_ns),
                    observed_at_ns: now(2).unix_ns,
                    valid_until_ns: now(2).unix_ns + 1_000,
                    source_tr: "VTTC8908R".into(),
                    quality: stock_domain::quality::Quality::Healthy,
                    daily_new_risk_sent: None,
                    reason: None,
                    balance: None,
                    reads: None,
                },
                now(2),
            )
            .unwrap()
    );
    assert_eq!(
        execd.snapshot().unacked_frames,
        1,
        "the restatement is in flight"
    );
    // An execution event in flight beside it, as a frame execd committed.
    let event = serde_json::to_vec(&Wire::ExecutionUpdate {
        update: Box::new(stock_host::execution::ExecutionUpdate {
            event_id: "evt-1".into(),
            intent_id: "int-1".into(),
            expected_revision: 0,
            event: stock_execution::OrderEvent::Unknown {
                reason: "in flight".into(),
            },
            occurred_at_ns: now(2).unix_ns,
            preflight: None,
        }),
    })
    .unwrap();
    let frame = stock_ipc::Frame::new(stock_ipc::Channel::Execution, 2, &event).unwrap();
    let db = dir.db(K::Execd);
    db.execute(
        "INSERT INTO ipc_outbox(channel,session_id,seq,frame,created_at_ns) \
         VALUES ('EXECUTION','test-session',?1,?2,2)",
        rusqlite::params![2_u64.to_be_bytes().to_vec(), encode(&frame)],
    )
    .unwrap();
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 3..6 {
        execd.tick(now(time), met(time), true).unwrap();
    }
    let held = execd.snapshot();
    assert_eq!(
        held.next_shutdown_step,
        Some(ShutdownStep::ReconcilePendingBroker)
    );
    assert_eq!(
        held.shutdown_hold.as_deref(),
        Some("UNACKED_HANDOFF: 2 execution frames the peer has not acknowledged"),
        "the runtime is connected: it is there to take both"
    );

    execd
        .disconnect(now(6), "EXECUTION_PEER_UNAVAILABLE")
        .unwrap();
    execd.tick(now(7), met(7), true).unwrap();
    assert_eq!(
        execd.snapshot().shutdown_hold.as_deref(),
        Some("UNACKED_HANDOFF: 1 execution frames the peer has not acknowledged"),
        "the runtime is gone: the execution event still holds, the restatement does not"
    );

    // The event was acknowledged before the runtime left; the reconcile now
    // names a divergence, and the drain goes on regardless.
    db.execute(
        "UPDATE ipc_outbox SET acked_at_ns=7 WHERE seq=?1",
        [2_u64.to_be_bytes().to_vec()],
    )
    .unwrap();
    let mut diverged = evidence(&[C::CredentialHealth, C::BrokerRead], 8);
    diverged.push(
        ConditionStatement::new(
            C::Reconcile,
            ConditionStatus::NotMet,
            EvidenceRef::new(
                "SHADOW_BOOK_DIVERGED at 8: 1 divergences: position KR-ACCT-1/KR:005930: \
                 execd 0 vs venue 10",
            )
            .unwrap(),
            now(8).unix_ns,
        )
        .unwrap(),
    );
    execd.tick(now(8), diverged, true).unwrap();
    for time in 9..13 {
        if execd.snapshot().lifecycle_state == S::Stopped {
            break;
        }
        execd.tick(now(time), Vec::new(), true).unwrap();
    }
    assert_eq!(execd.snapshot().lifecycle_state, S::Stopped);
    assert_eq!(execd.snapshot().shutdown_hold, None);
    assert_eq!(lease_pid(&db), 0);
    let kept: i64 = db
        .query_row(
            "SELECT count(*) FROM ipc_outbox WHERE acked_at_ns IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        kept, 1,
        "the restatement stays durable for the next handshake"
    );
}

/// A producer stamps its statements with the wall reading; the host stamps its
/// own refusal from its monotonic projection. When the wall runs ahead of the
/// projection, the host's `CREDENTIAL_HEALTH` refusal still overrides the
/// producer's statement — it used to be refused as an older observation, and
/// that refusal fenced the service.
#[test]
fn the_hosts_credential_refusal_overrides_a_producer_statement_stamped_ahead_of_it() {
    let dir = Temp::new();
    stock_host::safety::select_rust(&dir.0, &dir.0).unwrap();
    // No host sample: host safety is unverified, so the host refuses credentials.
    let mut execd =
        HostService::open(&dir.0, K::Execd, "test-session", now(0), policy(), 80).unwrap();
    let ahead = Time {
        monotonic_ns: 5,
        unix_ns: now(5).unix_ns + 500,
    };
    let stated = vec![
        ConditionStatement::new(
            C::CredentialHealth,
            ConditionStatus::Met,
            EvidenceRef::new("producer: no broker credential is used").unwrap(),
            ahead.unix_ns,
        )
        .unwrap(),
    ];
    let snapshot = execd.tick(ahead, stated, false).unwrap();
    assert!(!snapshot.fenced, "{:?}", snapshot.fault);
    let credential = snapshot
        .readiness
        .iter()
        .find(|s| s.condition() == C::CredentialHealth)
        .unwrap();
    assert_eq!(credential.status(), ConditionStatus::NotMet);
    assert_eq!(credential.observed_at_ns(), ahead.unix_ns);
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
    // Before the peer's first frame the deadline is HANDSHAKE_GRACE timeouts
    // (80 each), not one: a peer whose loop is busy gets to its Hello.
    let snapshot = host.tick(now(81), Vec::new(), false).unwrap();
    assert_eq!(snapshot.fault, Some("AWAITING_EXECUTION_HANDSHAKE"));
    let deadline = 1 + 80 * stock_host::service::HANDSHAKE_GRACE;
    // Ticks inside the lease's heartbeat (100) so only the peer deadline acts.
    for time in (121..deadline).step_by(40).chain([deadline - 1]) {
        let snapshot = host.tick(now(time), Vec::new(), false).unwrap();
        assert_eq!(
            snapshot.fault,
            Some("AWAITING_EXECUTION_HANDSHAKE"),
            "at {time}"
        );
    }
    let snapshot = host.tick(now(deadline), Vec::new(), false).unwrap();
    assert!(!snapshot.execution_connected);
    assert_eq!(snapshot.fault, Some("EXECUTION_PEER_TIMEOUT"));
    let hello = Wire::Hello {
        compatibility: Some(compatibility()),
        service: K::Execd,
        handshake: Handshake::new("test-session", 0, PROTOCOL_VERSION).unwrap(),
    }
    .control_frame()
    .unwrap();
    assert!(host.receive_frame(hello, now(deadline + 1)).is_err());
}

/// Once the peer's first frame has arrived the plain timeout applies again: a
/// peer silent for one timeout after its Hello is dropped, grace or not.
#[test]
fn after_the_peers_first_frame_silence_times_out_after_one_timeout() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    let mut execd = dir.open(K::Execd, 0);
    connect(&mut runtime, &mut execd, 1);
    let snapshot = runtime.tick(now(80), Vec::new(), false).unwrap();
    assert_ne!(snapshot.fault, Some("EXECUTION_PEER_TIMEOUT"));
    let snapshot = runtime.tick(now(81), Vec::new(), false).unwrap();
    assert!(!snapshot.execution_connected);
    assert_eq!(snapshot.fault, Some("EXECUTION_PEER_TIMEOUT"));
}

/// A frame the transport took off the connection while the loop was busy
/// counts from its arrival, not from when the loop gets to it — and silence
/// past the timeout from the newest arrival still times the peer out.
#[test]
fn a_queued_arrival_is_liveness_but_silence_after_it_still_times_out() {
    let dir = Temp::new();
    let mut host = dir.open(K::Runtime, 0);
    // No connection: an arrival opens nothing and moves nothing.
    host.note_peer_traffic(70);
    host.begin_connection(now(1)).unwrap();
    // Arrived at 60; the loop's next step is at 100, past 1 + 80.
    host.note_peer_traffic(60);
    // An older arrival never moves liveness back.
    host.note_peer_traffic(10);
    let snapshot = host.tick(now(100), Vec::new(), false).unwrap();
    assert_eq!(snapshot.fault, Some("AWAITING_EXECUTION_HANDSHAKE"));
    let snapshot = host.tick(now(140), Vec::new(), false).unwrap();
    assert_eq!(snapshot.fault, Some("EXECUTION_PEER_TIMEOUT"));
    // Disconnected: a late arrival of the dropped connection revives nothing.
    host.note_peer_traffic(139);
    let snapshot = host.tick(now(141), Vec::new(), false).unwrap();
    assert_eq!(snapshot.fault, Some("EXECUTION_PEER_TIMEOUT"));
    assert!(!snapshot.execution_connected);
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

// ── SB-48 3(a): what a drain leaves working ────────────────────────────────

/// One `orders` row of KR:005930, 10 shares at 70,000, in `state`.
fn drain_order(db: &Connection, id: &str, side: &str, state: &str) {
    db.execute(
        "INSERT INTO orders (order_id, broker_order_id, intent_id, idempotency_key, account_id, \
         market, instrument_id, side, order_kind, qty_raw, qty_scale, limit_price_raw, price_scale, \
         filled_qty_raw, state, execution_mode, scenario_id, scenario_revision, rung_id, \
         submitted_at_ns, updated_at_ns) VALUES (?1, 'b-' || ?1, 'i-' || ?1, 'k-' || ?1, \
         'KR-ACCT-1', 'KR', 'KR:005930', ?2, 'LIMIT', 10, 0, 70000, 0, 0, ?3, 'PAPER', 's', 1, \
         NULL, 1, 1)",
        rusqlite::params![id, side, state],
    )
    .unwrap();
}

fn drain_left(dir: &Temp) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(dir.0.join("execd_drain_left.json")).unwrap())
        .unwrap()
}

/// A working protective sell neither holds the drain nor is cancelled by it:
/// execd stops with the sell still `ACK` in its book, writes it down
/// (`ORDERS_LEFT_WORKING:1`, `SELL_LEFT_WORKING`), and the next boot states
/// that its book took it back (`adoption` 1/1).
#[test]
fn a_drain_leaves_a_working_sell_at_the_broker_and_the_next_boot_takes_it_back() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let db = dir.db(K::Execd);
    drain_order(&db, "o-sell", "SELL", "ACK");
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..8 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_eq!(
        host.snapshot().lifecycle_state,
        S::Stopped,
        "{:?}",
        host.snapshot().shutdown_hold
    );
    let state: String = db
        .query_row(
            "SELECT state FROM orders WHERE order_id='o-sell'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "ACK", "the sell keeps working");
    let left = drain_left(&dir);
    assert_eq!(left["schema"], "execd_drain_left.v1");
    assert_eq!(left["result"], "ORDERS_LEFT_WORKING:1");
    assert_eq!(left["orders"][0]["order_id"], "o-sell");
    assert_eq!(left["orders"][0]["reason"], "SELL_LEFT_WORKING");
    drop(host);

    let reopened = dir.open(K::Execd, 20);
    drop(reopened);
    let adopted = drain_left(&dir);
    assert_eq!(adopted["adoption"]["adopted"], 1);
    assert_eq!(adopted["adoption"]["listed"], 1);
}

/// A buy whose cancel the broker has not answered holds the drain for the
/// window; past it the drain stops, the buy is written down as
/// `CANCEL_TIMEOUT_60S` with the operator-alert note, and nothing is cancelled
/// or released by execd for it.
#[test]
fn an_unanswered_cancel_holds_the_drain_for_its_window_then_goes_to_a_person() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    host.set_drain_cancel_window_ns(5);
    let db = dir.db(K::Execd);
    drain_order(&db, "o-buy", "BUY", "PENDING_CANCEL");
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..4 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert!(
        host.snapshot()
            .shutdown_hold
            .is_some_and(|hold| hold.starts_with("PENDING_WORK: 1 orders")),
        "{:?}",
        host.snapshot().shutdown_hold
    );
    for time in 4..14 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_eq!(
        host.snapshot().lifecycle_state,
        S::Stopped,
        "{:?}",
        host.snapshot().shutdown_hold
    );
    let left = drain_left(&dir);
    assert_eq!(left["orders"][0]["reason"], "CANCEL_TIMEOUT_60S");
    let note = left["orders"][0]["note"].as_str().unwrap();
    assert!(
        note.starts_with("DRAIN_CANCEL_TIMEOUT") && note.contains("BUY is live"),
        "{note}"
    );
    assert!(
        note.contains("UNKNOWN_RECOVERY"),
        "the next boot's state is stated: {note}"
    );
}

/// Lead review SHOULD-FIX 1: a buy left past its cancel window drops only its
/// own reservation from the runtime drain's count — a sibling leg of the same
/// scenario in RECOVERY_LOCK still holds the lease (its recovery is not
/// released by another leg's timeout).
#[test]
fn a_sibling_reservation_in_recovery_lock_still_holds_the_runtime_drain() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    runtime.set_drain_cancel_window_ns(3);
    let db = dir.db(K::Runtime);
    db.execute(
        "INSERT INTO open_orders VALUES ('leg-b', 'k-leg-b', 'KR-ACCT-1', 'KR:005930', 'BUY', \
         'LIMIT', 10, 0, 70000, 0, 'PENDING_CANCEL', 's', 1, 'B', 1, 1)",
        [],
    )
    .unwrap();
    for (id, state) in [("leg-a", "RECOVERY_LOCK"), ("leg-b", "SUBMITTING")] {
        db.execute(
            "INSERT INTO capital_reservations VALUES (?1, 'KR-ACCT-1', 'W01', 's', 1, 700000, 0, \
             'KRW', 'HARD_RESERVED', ?2, 1, 999999999999)",
            rusqlite::params![id, state],
        )
        .unwrap();
    }
    for time in 1..12 {
        runtime.tick(now(time), Vec::new(), true).unwrap();
    }
    assert_ne!(runtime.snapshot().lifecycle_state, S::Stopped);
    let hold = runtime.snapshot().shutdown_hold.unwrap_or_default();
    assert!(
        hold.contains("1 capital reservations"),
        "leg-a's claim holds: {hold}"
    );
    assert_ne!(lease_pid(&db), 0);
}

/// A sell whose fate is unknown is not "working": it holds the drain as before.
#[test]
fn a_sell_in_unknown_recovery_still_holds_the_drain() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let db = dir.db(K::Execd);
    drain_order(&db, "o-lost", "SELL", "UNKNOWN_RECOVERY");
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..10 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_ne!(host.snapshot().lifecycle_state, S::Stopped);
    assert!(
        host.snapshot()
            .shutdown_hold
            .is_some_and(|hold| hold.starts_with("PENDING_WORK: 1 orders")),
        "{:?}",
        host.snapshot().shutdown_hold
    );
    assert_ne!(lease_pid(&db), 0);
}

/// One `orders` row of KR:005930 — a 10-share `LIMIT` `SELL` at 70,000 of
/// intent `intent`, in `state`, under `mode`.
fn drain_sell(db: &Connection, id: &str, intent: &str, mode: &str, state: &str) {
    db.execute(
        "INSERT INTO orders (order_id, broker_order_id, intent_id, idempotency_key, account_id, \
         market, instrument_id, side, order_kind, qty_raw, qty_scale, limit_price_raw, price_scale, \
         filled_qty_raw, state, execution_mode, scenario_id, scenario_revision, rung_id, \
         submitted_at_ns, updated_at_ns) VALUES (?1, 'b-' || ?1, ?2, 'k-' || ?1, 'KR-LIVE-1', \
         'KR', 'KR:005930', 'SELL', 'LIMIT', 10, 0, 70000, 0, 0, ?3, ?4, 's', 1, NULL, 1, 1)",
        rusqlite::params![id, intent, state, mode],
    )
    .unwrap();
}

/// Safety audit #6 MED-2 (lead 2026-10-15): a live account's take-profit
/// touch order still working holds the drain — the live venue cancels it at
/// the drain and restates its end as it is (safety audit #7 F1) — and the
/// drain goes on once it has ended. A live protective sell, a paper touch
/// order and a working sell whose intent only looks like one are left working
/// as before.
#[test]
fn a_live_take_profit_touch_order_holds_the_drain_until_it_has_ended() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    let db = dir.db(K::Execd);
    drain_sell(&db, "o-tp", "pm:lot-1:HUMAN_TP:7", "LIMITED_LIVE", "ACK");
    drain_sell(
        &db,
        "o-protect",
        "pm:lot-1:PROTECTION_DEADLINE:8",
        "LIMITED_LIVE",
        "ACK",
    );
    drain_sell(&db, "o-paper-tp", "pm:lot-2:HUMAN_TP:9", "PAPER", "ACK");
    drain_sell(
        &db,
        "o-not-tp",
        "pm:lot-3:HUMAN_TP:later",
        "PRODUCTION_LIVE",
        "PARTIAL",
    );
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..8 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_ne!(host.snapshot().lifecycle_state, S::Stopped);
    assert!(
        host.snapshot()
            .shutdown_hold
            .is_some_and(|hold| hold.starts_with("PENDING_WORK: 1 orders")),
        "the touch order alone holds: {:?}",
        host.snapshot().shutdown_hold
    );
    assert_ne!(lease_pid(&db), 0);
    // Its end restated (cancelled, its backup standing again): the drain goes on.
    db.execute(
        "UPDATE orders SET state='CANCELLED' WHERE order_id='o-tp'",
        [],
    )
    .unwrap();
    for time in 8..16 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_eq!(
        host.snapshot().lifecycle_state,
        S::Stopped,
        "{:?}",
        host.snapshot().shutdown_hold
    );
    let left = drain_left(&dir);
    assert_eq!(left["result"], "ORDERS_LEFT_WORKING:3");
}

/// The same touch order in `PRODUCTION_LIVE`, partly filled, holds the drain
/// as well; one the broker has already ended does not.
#[test]
fn a_partly_filled_live_touch_order_holds_the_drain_and_an_ended_one_does_not() {
    for (state, holds) in [("PARTIAL", true), ("CANCELLED", false), ("FILLED", false)] {
        let dir = Temp::new();
        let mut host = dir.open(K::Execd, 0);
        let db = dir.db(K::Execd);
        drain_sell(&db, "o-tp", "pm:lot-1:HUMAN_TP:7", "PRODUCTION_LIVE", state);
        let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
        for time in 1..10 {
            host.tick(now(time), met(time), true).unwrap();
        }
        assert_eq!(
            host.snapshot().lifecycle_state != S::Stopped,
            holds,
            "{state}: {:?}",
            host.snapshot().shutdown_hold
        );
    }
}

/// Safety audit #7 F1: a live touch order the drain's cancel did not end
/// within the cancel window no longer holds the drain — never an unbounded
/// wait — and is written down as left, a protection gap with its own note:
/// its lot's backup stays reduced by it.
#[test]
fn a_live_touch_order_past_the_cancel_window_is_left_as_a_protection_gap() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    host.set_drain_cancel_window_ns(5);
    let db = dir.db(K::Execd);
    drain_sell(&db, "o-tp", "pm:lot-1:HUMAN_TP:7", "LIMITED_LIVE", "ACK");
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..5 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert!(
        host.snapshot()
            .shutdown_hold
            .is_some_and(|hold| hold.starts_with("PENDING_WORK: 1 orders")),
        "inside the window the touch order holds: {:?}",
        host.snapshot().shutdown_hold
    );
    for time in 5..20 {
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_eq!(
        host.snapshot().lifecycle_state,
        S::Stopped,
        "{:?}",
        host.snapshot().shutdown_hold
    );
    let left = drain_left(&dir);
    assert_eq!(left["result"], "ORDERS_LEFT_WORKING:1");
    assert_eq!(left["protection_gaps"], 1);
    assert_eq!(left["orders"][0]["order_id"], "o-tp");
    assert_eq!(left["orders"][0]["reason"], "CANCEL_TIMEOUT_60S");
    assert_eq!(left["orders"][0]["protection_gap"], true);
    let note = left["orders"][0]["note"].as_str().unwrap();
    assert!(
        note.starts_with("DRAIN_CANCEL_TIMEOUT PROTECTION_GAP") && note.contains("backup stop"),
        "{note}"
    );
}

/// A live backup stop waiting to be placed again after its touch order ended
/// on `005930`, as the live venue states it
/// (`TossLiveVenue::backup_restore_waits`).
fn restore_wait() -> stock_host::execution::toss_venue::BackupRestoreWait {
    stock_host::execution::toss_venue::BackupRestoreWait {
        account_id: "KR-LIVE-1".to_string(),
        symbol: "005930".to_string(),
        since_ns: 1_000_001,
        lots: vec![stock_host::execution::toss_venue::BackupRestoreLot {
            lot_key: "pos-1".to_string(),
            qty: "100".to_string(),
            stop: "70000".to_string(),
        }],
        backup: None,
    }
}

/// Safety audit #7 F1: the live venue's flag that a backup stop waits to be
/// placed again holds the drain, named, for at most its grace from the drain's
/// start — never an unbounded wait, whatever reached the drain — and past it
/// the drain goes on and writes the symbol down loudly with its lots
/// (`DRAIN_BACKUP_RESTORE_TIMEOUT`, never `CLEAN`).
#[test]
fn a_backup_restore_holds_the_drain_for_its_grace_then_is_written_down_with_its_lots() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    host.set_drain_restore_grace_ns(5);
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..6 {
        host.note_backup_restore_pending(vec![restore_wait()], now(time));
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_ne!(host.snapshot().lifecycle_state, S::Stopped);
    let hold = host.snapshot().shutdown_hold.unwrap_or_default();
    assert!(
        hold.starts_with("PENDING_WORK: 1 orders")
            && hold.contains("DRAIN_BACKUP_RESTORE_PENDING")
            && hold.contains("KR-LIVE-1:005930"),
        "the wait is named: {hold}"
    );
    for time in 6..30 {
        host.note_backup_restore_pending(vec![restore_wait()], now(time));
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_eq!(
        host.snapshot().lifecycle_state,
        S::Stopped,
        "past its grace the drain goes on: {:?}",
        host.snapshot().shutdown_hold
    );
    let left = drain_left(&dir);
    assert_eq!(left["result"], "DRAIN_BACKUP_RESTORE_TIMEOUT:1");
    assert_eq!(left["orders"], serde_json::json!([]));
    let restore = &left["backup_restore_pending"][0];
    assert_eq!(restore["account_id"], "KR-LIVE-1");
    assert_eq!(restore["symbol"], "005930");
    assert_eq!(restore["lots"][0]["lot_key"], "pos-1");
    assert_eq!(restore["lots"][0]["qty"], "100");
    assert!(restore["backup"].is_null());
}

/// Safety audit #7 F1: a backup stop placed again inside the grace — the
/// venue no longer states it — releases the drain, and nothing is written
/// down for it: the drain is `CLEAN`.
#[test]
fn a_backup_restored_inside_its_grace_releases_the_drain_clean() {
    let dir = Temp::new();
    let mut host = dir.open(K::Execd, 0);
    host.set_drain_restore_grace_ns(1_000);
    let met = |time| evidence(&[C::CredentialHealth, C::BrokerRead, C::Reconcile], time);
    for time in 1..5 {
        host.note_backup_restore_pending(vec![restore_wait()], now(time));
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_ne!(host.snapshot().lifecycle_state, S::Stopped);
    for time in 5..20 {
        host.note_backup_restore_pending(Vec::new(), now(time));
        host.tick(now(time), met(time), true).unwrap();
    }
    assert_eq!(
        host.snapshot().lifecycle_state,
        S::Stopped,
        "{:?}",
        host.snapshot().shutdown_hold
    );
    let left = drain_left(&dir);
    assert_eq!(left["result"], "CLEAN");
    assert_eq!(left["backup_restore_pending"], serde_json::json!([]));
}

/// The steered number a runtime ping carries (`Wire::Ping`'s `steered`).
fn steered(frame: &stock_ipc::Frame) -> Option<u64> {
    match serde_json::from_slice::<Wire>(frame.payload()).unwrap() {
        Wire::Ping { steered, .. } => steered,
        other => panic!("not a ping: {other:?}"),
    }
}

/// Safety audit #7 F3: the live take-profit lease is renewed by management's
/// progress, not by the pipe. A runtime ping numbers a steered tick only after
/// a runner tick that ended accepted while the outbox the live accounts'
/// frames travel has room (here the primary's: no live link), and execd
/// renews only when that number moves, at its own instant — never on a ping
/// with none (a refused tick, frames held in a full outbox, before any tick),
/// nor on the same bytes again (the pipe worker's keepalive), while the
/// connection stays up throughout.
#[test]
fn the_take_profit_lease_is_renewed_by_steered_ticks_not_by_the_pipe() {
    let dir = Temp::new();
    let mut runtime = dir.open(K::Runtime, 0);
    let mut execd = dir.open(K::Execd, 0);
    connect(&mut runtime, &mut execd, 1);
    // Before any tick: nothing steered, nothing renewed.
    let ping = runtime.ping().unwrap();
    assert_eq!(steered(&ping), None);
    execd.receive_frame(ping, now(2)).unwrap();
    assert_eq!(execd.runtime_steered_at(), None);
    // An accepted tick with room: renewed at execd's own instant.
    runtime.note_runner_tick(true).unwrap();
    let ping = runtime.ping().unwrap();
    assert_eq!(steered(&ping), Some(1));
    execd.receive_frame(ping.clone(), now(3)).unwrap();
    assert_eq!(execd.runtime_steered_at(), Some(now(3).unix_ns));
    // The same bytes again: no renewal.
    execd.receive_frame(ping, now(4)).unwrap();
    assert_eq!(execd.runtime_steered_at(), Some(now(3).unix_ns));
    // A refused tick: the pings carry nothing, the pipe still up.
    runtime.note_runner_tick(false).unwrap();
    let ping = runtime.ping().unwrap();
    assert_eq!(steered(&ping), None);
    execd.receive_frame(ping, now(5)).unwrap();
    assert_eq!(execd.runtime_steered_at(), Some(now(3).unix_ns));
    assert!(execd.snapshot().execution_connected);
    // Accepted again: a new number renews.
    runtime.note_runner_tick(true).unwrap();
    let ping = runtime.ping().unwrap();
    assert_eq!(steered(&ping), Some(2));
    execd.receive_frame(ping, now(6)).unwrap();
    assert_eq!(execd.runtime_steered_at(), Some(now(6).unix_ns));
    // The outbox full — frames held, execd connected but not taking them: an
    // accepted tick steers nothing.
    for i in 0..64 {
        enqueue(&mut runtime, &format!("r-{i}"), 7);
    }
    assert_eq!(runtime.outbox_room().unwrap(), 0);
    runtime.note_runner_tick(true).unwrap();
    let ping = runtime.ping().unwrap();
    assert_eq!(steered(&ping), None);
    execd.receive_frame(ping, now(8)).unwrap();
    assert_eq!(execd.runtime_steered_at(), Some(now(6).unix_ns));
    assert!(execd.snapshot().execution_connected);
}
