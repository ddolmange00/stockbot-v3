//! The writer lease renewed off the service loop (`HostService::keep_lease`).
//!
//! The first real cutover (2026-09-27) fenced the Shadow runtime with
//! `LEASE_HEALTH_FAILED` right after its runner booted: the heartbeat ran only
//! between two loop steps, and the boot held the loop for longer than three
//! heartbeat intervals. These goldens run on a real clock and a short policy:
//! a step longer than the whole TTL leaves a writer that still holds its lease
//! unfenced, and every way of truly losing the lease still fences — the keeper
//! extends nothing it does not hold, revives nothing that lapsed and stops with
//! the writer.
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use stock_domain::sqlite::LeasePolicy;
use stock_host::service::{Clock, HostService, Result, Time};
use stock_runtime::lifecycle::ServiceKind as K;

/// TTL 3 s, heartbeat 250 ms (self-fence from 750 ms without a renewal),
/// busy timeout 100 ms.
const TTL: Duration = Duration::from_secs(3);
fn policy() -> LeasePolicy {
    LeasePolicy::new(3_000_000_000, 250_000_000, 100).unwrap()
}

/// The process clock: one origin for the loop and the keeper, the wall
/// reading projected from it so no clock step enters the golden.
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
            "stock-host-lease-keeper-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self, clock: &mut RealClock, keeper: bool) -> HostService {
        stock_host::safety::select_rust(&self.0, &self.0).unwrap();
        let mut host = HostService::open(
            &self.0,
            K::Runtime,
            "test-session",
            clock.sample().unwrap(),
            policy(),
            80,
        )
        .unwrap();
        if keeper {
            host.keep_lease(clock.clone()).unwrap();
        }
        host
    }
    fn db(&self) -> Connection {
        let db = Connection::open(self.0.join("runtime.sqlite")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        // A dropped service stops its keeper without joining it, and on Windows
        // the keeper's connection keeps `runtime.sqlite` open until its thread
        // ends: retry briefly instead of leaving the directory behind.
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn heartbeat(db: &Connection) -> i64 {
    db.query_row("SELECT heartbeat_ns FROM writer_lease", [], |r| r.get(0))
        .unwrap()
}
fn tick(host: &mut HostService, clock: &mut RealClock) -> bool {
    host.tick(clock.sample().unwrap(), Vec::new(), false)
        .is_ok()
}

/// A step longer than the whole TTL — the runner's boot over the full KR
/// board, a heavy tick — makes no host call at all. With the keeper the writer
/// comes back to a lease it still holds and is not fenced, and the row kept
/// moving while the loop was away. The same step without the keeper is the
/// 2026-09-27 cutover's fence, so the golden cannot pass by accident.
#[test]
fn a_step_longer_than_the_ttl_leaves_a_writer_that_holds_its_lease_unfenced() {
    for keeper in [true, false] {
        let dir = Temp::new();
        let mut clock = RealClock::new();
        let mut host = dir.open(&mut clock, keeper);
        let db = dir.db();
        assert!(tick(&mut host, &mut clock));
        let before = heartbeat(&db);

        std::thread::sleep(TTL + Duration::from_secs(1));

        let kept = tick(&mut host, &mut clock);
        let snapshot = host.snapshot();
        if keeper {
            assert!(kept, "{snapshot:?}");
            assert!(!snapshot.fenced && snapshot.fault.is_none(), "{snapshot:?}");
            assert!(
                heartbeat(&db) - before >= 3_000_000_000,
                "the row must have been renewed while the loop was away"
            );
            // Still a live, renewing writer afterwards.
            std::thread::sleep(Duration::from_millis(600));
            assert!(tick(&mut host, &mut clock));
        } else {
            assert!(!kept);
            assert!(snapshot.fenced);
            assert_eq!(snapshot.fault, Some("LEASE_HEALTH_FAILED"));
        }
    }
}

/// Another writer's token on the row is a lost lease: the next loop step
/// fences, and nothing in this process renews the successor's row afterwards.
#[test]
fn a_lease_taken_by_another_writer_still_fences_and_is_never_renewed() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock, true);
    let db = dir.db();
    assert!(tick(&mut host, &mut clock));
    db.execute("UPDATE writer_lease SET lease_token=lease_token+1", [])
        .unwrap();
    let taken = heartbeat(&db);
    // Several heartbeat intervals: the keeper tries and is refused.
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(heartbeat(&db), taken, "a successor's row was renewed");
    assert!(!tick(&mut host, &mut clock));
    let snapshot = host.snapshot();
    assert!(snapshot.fenced && snapshot.new_risk_blocked);
    assert!(
        matches!(
            snapshot.fault,
            Some("LEASE_HEALTH_FAILED" | "LEASE_HEARTBEAT_FAILED")
        ),
        "{snapshot:?}"
    );
}

/// A lease no renewal could reach for longer than the TTL (the database held
/// by another connection) has lapsed: it is not revived when the database
/// frees up, and the writer fences.
#[test]
fn a_lease_that_lapsed_is_not_revived_and_the_writer_fences() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock, true);
    let db = dir.db();
    assert!(tick(&mut host, &mut clock));
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let held = heartbeat(&db);
    std::thread::sleep(TTL + Duration::from_millis(500));
    db.execute_batch("COMMIT").unwrap();
    // Time for the keeper to try again on the freed database.
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(heartbeat(&db), held, "a lapsed lease was revived");
    assert!(!tick(&mut host, &mut clock));
    let snapshot = host.snapshot();
    assert!(snapshot.fenced);
    assert!(
        matches!(
            snapshot.fault,
            Some("LEASE_HEALTH_FAILED" | "LEASE_HEARTBEAT_FAILED")
        ),
        "{snapshot:?}"
    );
}

/// A writer that fences for any reason stops renewing: its own row is left
/// to lapse for a successor, not kept alive by the keeper.
#[test]
fn a_fenced_writer_stops_renewing_its_lease() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock, true);
    let db = dir.db();
    assert!(tick(&mut host, &mut clock));
    std::thread::sleep(Duration::from_millis(100));
    let mut last = clock.sample().unwrap();
    assert!(host.tick(last, Vec::new(), false).is_ok());
    // A monotonic regression is a hard fence.
    last.monotonic_ns -= 1;
    assert!(host.tick(last, Vec::new(), false).is_err());
    assert_eq!(host.snapshot().fault, Some("MONOTONIC_REGRESSION"));
    // At most the renewal already under way may still land.
    std::thread::sleep(Duration::from_millis(400));
    let after_fence = heartbeat(&db);
    std::thread::sleep(Duration::from_millis(1_000));
    assert_eq!(heartbeat(&db), after_fence, "a fenced writer kept renewing");
    assert_ne!(
        db.query_row("SELECT pid FROM writer_lease", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0,
        "fencing does not release the lease"
    );
}

/// The open's own reads run after the lease is claimed and grow with the file:
/// after the 2026-09-29 reboot, the integrity read over a ~600 MB file and the
/// intent recovery took long enough that a keeper started once `open` returned
/// met a lease three heartbeats old at the first loop step
/// (`LEASE_HEALTH_FAILED`, `HOST_WRITER_FENCED`). `open_keeping_lease` renews
/// from the claim: an open that stalls past the self-fence at any of its stages
/// leaves a writer that still holds its lease, unfenced, and the row moved
/// while the open was busy.
#[test]
fn an_open_that_stalls_after_the_claim_keeps_its_lease() {
    let stall = Duration::from_millis(1_000);
    for stalled in [
        "host_migrate",
        "host_claim",
        "host_integrity",
        "host_recover",
        "host_verify",
    ] {
        let dir = Temp::new();
        let mut clock = RealClock::new();
        stock_host::safety::select_rust(&dir.0, &dir.0).unwrap();
        let claimed = clock.sample().unwrap();
        let mut seen = Vec::new();
        let mut host = HostService::open_keeping_lease(
            &dir.0,
            K::Runtime,
            "test-session",
            claimed,
            policy(),
            80,
            clock.clone(),
            &mut |stage| {
                seen.push(stage.to_owned());
                if stage == stalled {
                    std::thread::sleep(stall);
                }
            },
        )
        .unwrap();
        assert_eq!(
            seen,
            [
                "host_migrate",
                "host_claim",
                "host_integrity",
                "host_recover",
                "host_verify",
                "host_open"
            ]
        );
        let renewed = heartbeat(&dir.db()) - claimed.unix_ns;
        assert!(
            renewed >= 500_000_000,
            "stalled at {stalled}: the row moved only {renewed} ns past the claim"
        );
        assert!(
            tick(&mut host, &mut clock),
            "stalled at {stalled}: {:?}",
            host.snapshot()
        );
        let snapshot = host.snapshot();
        assert!(!snapshot.fenced && snapshot.fault.is_none(), "{snapshot:?}");
        // The keeper is the one already running; a second is refused.
        assert!(host.keep_lease(clock.clone()).is_err());
    }
}

/// The migration runs before the claim and over a grown file runs long:
/// `execution.sqlite` 5 → 6 took 28.9 s on a copy of the 2026-10-01 file, and a
/// lease stamped at the instant the caller sampled before it was past the 30 s
/// TTL at the keeper's first renewal (`LEASE_HEARTBEAT_FAILED` right after the
/// open). A migration longer than the whole TTL leaves the writer holding a
/// lease claimed after it, unfenced.
#[test]
fn a_migration_longer_than_the_ttl_claims_after_it_and_keeps_its_lease() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    stock_host::safety::select_rust(&dir.0, &dir.0).unwrap();
    let sampled = clock.sample().unwrap();
    let migration = TTL + Duration::from_millis(500);
    let mut host = HostService::open_keeping_lease(
        &dir.0,
        K::Runtime,
        "test-session",
        sampled,
        policy(),
        80,
        clock.clone(),
        &mut |stage| {
            if stage == "host_migrate" {
                std::thread::sleep(migration);
            }
        },
    )
    .unwrap();
    let db = dir.db();
    let claimed_after = heartbeat(&db) - sampled.unix_ns;
    assert!(
        claimed_after >= migration.as_nanos() as i64,
        "the lease was stamped {claimed_after} ns after the caller's instant"
    );
    // Past several renewals: the keeper keeps the lease it claimed.
    std::thread::sleep(Duration::from_millis(1_000));
    assert!(tick(&mut host, &mut clock), "{:?}", host.snapshot());
    let snapshot = host.snapshot();
    assert!(!snapshot.fenced && snapshot.fault.is_none(), "{snapshot:?}");
}

/// The same stall with the keeper started only after `open` returned — the
/// sequence of 2026-09-29 — fences the writer at its first loop step, so the
/// golden above cannot pass by accident.
#[test]
fn a_keeper_started_after_a_stalled_open_is_too_late() {
    let dir = Temp::new();
    let mut clock = RealClock::new();
    let mut host = dir.open(&mut clock, false);
    std::thread::sleep(Duration::from_millis(1_000));
    host.keep_lease(clock.clone()).unwrap();
    assert!(!tick(&mut host, &mut clock));
    let snapshot = host.snapshot();
    assert!(snapshot.fenced);
    assert_eq!(snapshot.fault, Some("LEASE_HEALTH_FAILED"));
}
