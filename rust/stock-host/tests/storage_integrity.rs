//! The storage integrity read off the service loop (`HostService::watch_integrity`,
//! `service/integrity.rs`).
//!
//! 2026-09-30/10-01: the loop ran `PRAGMA quick_check` over the whole file on
//! every host sample (15 s); on the 2.19 GB execd file that held the loop 5 s
//! warm and 100-125 s cold, the peer timed out behind it and the writers
//! fenced. These goldens run on a real clock with a short lease policy and a
//! check that is made slow, failing or stuck on purpose:
//!
//! * a check longer than the whole lease TTL holds neither the loop nor the
//!   lease;
//! * a failing check — injected, or the real read finding a generation this
//!   build does not write — fences exactly as the inline read did;
//! * no passing check within the freshness bound withdraws readiness
//!   (READY → DEGRADED) without fencing, and a later pass restores it.
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use stock_domain::sqlite::LeasePolicy;
use stock_host::safety::{
    AuthorityProcess, AuthorityRole, ColdBootInventory, Compatibility, CredentialOwnership,
    HostObservation,
};
use stock_host::service::integrity::{
    IntegrityPolicy, IntegrityProbe, IntegrityVerdict, sqlite_probe,
};
use stock_host::service::{Clock, HostError, HostService, Result, Time};
use stock_ipc::PROTOCOL_VERSION;
use stock_runtime::alert::EvidenceRef;
use stock_runtime::lifecycle::{
    ConditionStatement, ConditionStatus, ReadyCondition as C, ServiceKind as K, ServiceState as S,
};

/// TTL 3 s, heartbeat 250 ms (self-fence from 750 ms without a renewal),
/// busy timeout 100 ms — `tests/lease_keeper.rs`'s policy.
const TTL: Duration = Duration::from_secs(3);
fn lease() -> LeasePolicy {
    LeasePolicy::new(3_000_000_000, 250_000_000, 100).unwrap()
}
/// Host samples stay valid for a minute: only the integrity verdict moves.
const SAMPLE_MAX_AGE_NS: i64 = 60_000_000_000;

#[derive(Clone)]
struct RealClock {
    origin: Instant,
    unix0: i64,
}
impl RealClock {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            unix0: i64::try_from(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
            )
            .unwrap(),
        }
    }
    fn now(&mut self) -> Time {
        self.sample().unwrap()
    }
}
impl Clock for RealClock {
    fn sample(&mut self) -> Result<Time> {
        let elapsed = i64::try_from(self.origin.elapsed().as_nanos()).unwrap();
        Ok(Time {
            monotonic_ns: elapsed,
            unix_ns: self.unix0 + elapsed,
        })
    }
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "stock-host-integrity-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    /// Execd, deployed and sampled, its lease on the keeper's thread.
    fn open(&self, clock: &mut RealClock) -> HostService {
        stock_host::safety::select_rust(&self.0, &self.0).unwrap();
        let mut host =
            HostService::open(&self.0, K::Execd, "test-session", clock.now(), lease(), 80).unwrap();
        host.keep_lease(clock.clone()).unwrap();
        host.select_release(compatibility()).unwrap();
        host
    }
    fn db(&self) -> Connection {
        let db = Connection::open(self.0.join("execution.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // A dropped service stops its monitor and keeper without joining
        // them; on Windows their connections keep the file open until their
        // threads end (a test probe may still be asleep).
        for _ in 0..200 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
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

/// `local.rs`'s sample: the integrity verdict is the host's own, the rest is
/// a healthy deployment.
fn sample(host: &mut HostService, now: Time) -> std::result::Result<(), HostError> {
    let integrity = host.verify_storage(now);
    let ok = integrity.is_ok();
    let observation = HostObservation {
        inventory: ColdBootInventory {
            observed_at_ns: now.unix_ns,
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
        database_integrity_ok: ok,
        execution_service_healthy: ok,
    };
    host.observe_host(observation, now, SAMPLE_MAX_AGE_NS)?;
    integrity
}

fn evidence(now: Time) -> Vec<ConditionStatement> {
    [
        C::CredentialHealth,
        C::BrokerRead,
        C::Reconcile,
        C::ExecutionModeLoaded,
    ]
    .iter()
    .map(|c| {
        ConditionStatement::new(
            *c,
            ConditionStatus::Met,
            EvidenceRef::new("test-only observed evidence").unwrap(),
            now.unix_ns,
        )
        .unwrap()
    })
    .collect()
}

fn heartbeat(db: &Connection) -> i64 {
    db.query_row("SELECT heartbeat_ns FROM writer_lease", [], |r| r.get(0))
        .unwrap()
}

/// The real read, but first `hold` inside a read transaction of its own — a
/// cold walk of a grown file, as long as the test wants it.
fn slow(hold: Duration, expected: i64) -> IntegrityProbe {
    let mut real = sqlite_probe(expected);
    Box::new(move |conn: &Connection| {
        conn.execute_batch("BEGIN").unwrap();
        let _: i64 = conn
            .query_row("SELECT count(*) FROM writer_lease", [], |r| r.get(0))
            .unwrap();
        std::thread::sleep(hold);
        conn.execute_batch("COMMIT").unwrap();
        real(conn)
    })
}

fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    while started.elapsed() < limit {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

/// A check longer than the whole lease TTL runs while the loop keeps
/// stepping: every step returns at once, the boot check keeps storage
/// verified, the keeper renews throughout, and the check's pass lands on the
/// snapshot with its start and length.
#[test]
fn a_check_longer_than_the_ttl_holds_neither_the_loop_nor_the_lease() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock);
    let db = dir.db();
    let hold = TTL + Duration::from_secs(1);
    host.watch_integrity_with(
        clock.clone(),
        IntegrityPolicy::new(60_000_000_000, 120_000_000_000).unwrap(),
        slow(hold, stock_domain::sqlite::EXECUTION_SCHEMA_VERSION),
        None,
    )
    .unwrap();
    assert!(
        wait_until(Duration::from_secs(2), || host
            .storage_integrity()
            .is_some_and(|s| s.running_since_mono_ns.is_some())),
        "the first check starts at once"
    );
    let before = heartbeat(&db);
    let started = Instant::now();
    let mut slowest = Duration::ZERO;
    while started.elapsed() < hold {
        let step = Instant::now();
        let now = clock.now();
        host.tick(now, evidence(now), false).unwrap();
        sample(&mut host, now).unwrap();
        slowest = slowest.max(step.elapsed());
        std::thread::sleep(Duration::from_millis(50));
    }
    let snapshot = host.snapshot();
    assert!(!snapshot.fenced && snapshot.fault.is_none(), "{snapshot:?}");
    assert!(
        slowest < Duration::from_millis(500),
        "a loop step waited on the check: {slowest:?}"
    );
    assert!(
        heartbeat(&db) - before >= 3_000_000_000,
        "the lease kept moving while the check held its read"
    );
    assert!(wait_until(Duration::from_secs(5), || host
        .storage_integrity()
        .and_then(|s| s.last)
        .is_some_and(|last| last.elapsed_ns >= 4_000_000_000)));
    let status = host.storage_integrity().unwrap();
    let pass = status.last_pass.unwrap();
    assert_eq!(pass.verdict, IntegrityVerdict::Pass);
    assert!(pass.elapsed_ns >= 4_000_000_000, "{status:?}");
    assert!(status.failure.is_none());
}

/// A check that fails fences the writer at its next host call with the fault
/// the inline read raised. The failure stays: nothing after it un-fails the
/// file.
#[test]
fn a_failing_check_fences_the_writer() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock);
    let now = clock.now();
    host.tick(now, evidence(now), false).unwrap();
    host.watch_integrity_with(
        clock.clone(),
        IntegrityPolicy::new(50_000_000, 10_000_000_000).unwrap(),
        Box::new(|_: &Connection| IntegrityVerdict::Fail("quick_check failed")),
        None,
    )
    .unwrap();
    assert!(wait_until(Duration::from_secs(5), || host
        .storage_integrity()
        .is_some_and(|s| s.failure.is_some())));
    let now = clock.now();
    assert!(matches!(
        host.tick(now, evidence(now), false),
        Err(HostError::Fenced)
    ));
    let snapshot = host.snapshot();
    assert!(snapshot.fenced);
    assert_eq!(snapshot.fault, Some("DURABLE_STATE_FAILED"));
    assert_ne!(snapshot.lifecycle_state, S::Ready);
}

/// The production read, not an injected verdict: a file whose generation
/// moved under the writer is a failed check, and the writer fences.
#[test]
fn the_real_read_fails_a_file_whose_generation_moved() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock);
    host.watch_integrity_with(
        clock.clone(),
        IntegrityPolicy::new(50_000_000, 10_000_000_000).unwrap(),
        sqlite_probe(stock_domain::sqlite::EXECUTION_SCHEMA_VERSION),
        None,
    )
    .unwrap();
    assert!(wait_until(Duration::from_secs(5), || host
        .storage_integrity()
        .and_then(|s| s.last)
        .is_some_and(
            |last| last.started_mono_ns > 0 && last.verdict == IntegrityVerdict::Pass
        )));
    let now = clock.now();
    host.tick(now, evidence(now), false).unwrap();
    dir.db().execute_batch("PRAGMA user_version = 99").unwrap();
    assert!(wait_until(Duration::from_secs(5), || host
        .storage_integrity()
        .is_some_and(|s| s.failure.is_some())));
    assert_eq!(
        host.storage_integrity().unwrap().failure.unwrap().verdict,
        IntegrityVerdict::Fail("schema generation changed")
    );
    let now = clock.now();
    assert!(host.tick(now, evidence(now), false).is_err());
    assert_eq!(host.snapshot().fault, Some("DURABLE_STATE_FAILED"));
}

/// No passing check within `max_age_ns`: the sample is refused with
/// `STORAGE_INTEGRITY_STALE`, READY falls to DEGRADED, and the writer is not
/// fenced — it keeps every call a degraded service keeps. The next pass
/// restores READY.
#[test]
fn a_check_that_has_not_passed_recently_degrades_without_fencing() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock);
    let stuck = Arc::new(AtomicBool::new(false));
    let probe: IntegrityProbe = {
        let stuck = Arc::clone(&stuck);
        let mut real = sqlite_probe(stock_domain::sqlite::EXECUTION_SCHEMA_VERSION);
        Box::new(move |conn: &Connection| {
            while stuck.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(10));
            }
            real(conn)
        })
    };
    // Freshness 1 s, a check every 100 ms while unstuck.
    host.watch_integrity_with(
        clock.clone(),
        IntegrityPolicy::new(100_000_000, 1_000_000_000).unwrap(),
        probe,
        None,
    )
    .unwrap();
    let now = clock.now();
    sample(&mut host, now).unwrap();
    assert_eq!(
        host.tick(now, evidence(now), false)
            .unwrap()
            .lifecycle_state,
        S::Ready
    );

    stuck.store(true, Ordering::Release);
    std::thread::sleep(Duration::from_millis(1_500));
    let now = clock.now();
    let refused = sample(&mut host, now).unwrap_err();
    assert!(
        matches!(refused, HostError::Contract("STORAGE_INTEGRITY_STALE")),
        "{refused:?}"
    );
    host.note_host_sample(Some("STORAGE_INTEGRITY_STALE"));
    let degraded = host.tick(now, evidence(now), false).unwrap();
    assert_eq!(degraded.lifecycle_state, S::Degraded);
    assert!(!degraded.fenced, "{degraded:?}");
    assert_eq!(degraded.fault, Some("STORAGE_INTEGRITY_STALE"));
    assert!(
        degraded
            .storage_integrity
            .as_ref()
            .is_some_and(|s| s.running_since_mono_ns.is_some() && s.failure.is_none()),
        "{degraded:?}"
    );

    stuck.store(false, Ordering::Release);
    let resumed = clock.now().monotonic_ns;
    assert!(wait_until(Duration::from_secs(5), || host
        .storage_integrity()
        .and_then(|s| s.last_pass)
        .is_some_and(|pass| pass.started_mono_ns >= resumed)));
    let now = clock.now();
    sample(&mut host, now).unwrap();
    host.note_host_sample(None);
    let ready = host.tick(now, evidence(now), false).unwrap();
    assert_eq!(ready.lifecycle_state, S::Ready, "{ready:?}");
    assert_eq!(ready.fault, None);
}
