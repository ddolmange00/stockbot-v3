//! Golden: a lease keeper is not starved by its own writer.
//!
//! SQLite's write lock is not fair. A keeper whose `BEGIN IMMEDIATE` finds the
//! lock taken sleeps in the busy handler and wins only if the lock is free the
//! instant it wakes; a writer running write transactions back to back frees it
//! for microseconds between `COMMIT` and the next `BEGIN`. On 2026-09-28/29 the
//! execd loop's back-to-back writes (and one boot-long gap) left the keeper
//! without a renewal for three heartbeats and the service fenced a lease no
//! other process could have touched (`LEASE_HEALTH_FAILED`, `HOST_WRITER_FENCED`).
//!
//! These cases run on real threads, but assert nothing about scheduling luck:
//! the writer never leaves the lock free for more than a few microseconds, so a
//! keeper renews only because the writer yields its next write to it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::Connection;
use stock_domain::error::DomainError;
use stock_domain::sqlite::{self, LeasePolicy, WriterConnection, WriterId};

/// TTL 30 s and heartbeat 5 s as decided; a 250 ms busy timeout so one renewal
/// attempt is short. Every instant below is well inside the TTL.
fn policy() -> LeasePolicy {
    LeasePolicy::new(sqlite::LEASE_TTL_NS, sqlite::LEASE_HEARTBEAT_NS, 250).unwrap()
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-keeper-turn-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

fn unix_now() -> i64 {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap()
}

fn open(scratch: &Scratch, now_ns: i64) -> WriterConnection {
    let mut writer = sqlite::open_with_wal_at(
        scratch.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockExecd),
        now_ns,
        policy(),
    )
    .unwrap();
    writer
        .write_transaction(|tx| {
            tx.execute_batch("CREATE TABLE keeper_turn_probe (n INTEGER NOT NULL)")?;
            Ok(())
        })
        .unwrap();
    writer
}

fn heartbeat(path: &Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row("SELECT heartbeat_ns FROM writer_lease", [], |r| r.get(0))
        .unwrap()
}

/// The writer runs 25 ms write transactions back to back while the keeper
/// makes eight renewal attempts — the lock is free only between a `COMMIT` and
/// the next `BEGIN`. Every attempt commits: the writer's next transaction waits
/// for it. Without the turn nearly every attempt runs out its 250 ms busy
/// timeout.
#[test]
fn back_to_back_writes_cannot_starve_the_keeper() {
    let scratch = Scratch::new("starve");
    let t0 = unix_now();
    let origin = Instant::now();
    let mut writer = open(&scratch, t0);
    let keeper = writer.keeper().unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let busy = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            let mut commits = 0_u32;
            while !stop.load(Ordering::Acquire) {
                writer
                    .write_transaction(|tx| {
                        tx.execute("INSERT INTO keeper_turn_probe (n) VALUES (?1)", [commits])?;
                        std::thread::sleep(Duration::from_millis(25));
                        Ok(())
                    })
                    .expect("the writer holds its lease throughout");
                commits += 1;
            }
            (writer, commits)
        })
    };

    // Let the writer's burst start before the first renewal.
    std::thread::sleep(Duration::from_millis(100));
    let mut outcomes = Vec::new();
    let mut slowest = Duration::ZERO;
    for _ in 0..8 {
        let started = Instant::now();
        let now_ns = t0 + i64::try_from(origin.elapsed().as_nanos()).unwrap();
        outcomes.push(keeper.renew_at(now_ns).map(|()| now_ns));
        slowest = slowest.max(started.elapsed());
        std::thread::sleep(Duration::from_millis(50));
    }
    stop.store(true, Ordering::Release);
    let (writer, commits) = busy.join().unwrap();

    let failed: Vec<&DomainError> = outcomes.iter().filter_map(|o| o.as_ref().err()).collect();
    assert!(
        commits >= 8,
        "the writer must have kept the lock busy ({commits} commits)"
    );
    assert!(
        failed.is_empty(),
        "{} of {} renewals starved behind the writer's back-to-back writes: {failed:?}",
        failed.len(),
        outcomes.len()
    );
    // A renewal waits for at most the transaction it arrived during.
    assert!(
        slowest < Duration::from_millis(250),
        "slowest renewal {slowest:?}"
    );
    let last = outcomes.last().unwrap().as_ref().copied().unwrap();
    assert_eq!(heartbeat(scratch.path()), last);
    // Nothing about ownership moved: the writer still holds its lease.
    assert!(writer.holds_lease().unwrap());
}

/// The writer waits for a renewal only up to its busy timeout: a keeper that is
/// itself stuck behind another connection's lock cannot hold the writer longer
/// than that lock would have anyway.
#[test]
fn a_keeper_stuck_behind_a_foreign_lock_holds_the_writer_back_only_briefly() {
    let scratch = Scratch::new("foreign");
    let t0 = unix_now();
    let mut writer = open(&scratch, t0);
    let keeper = writer.keeper().unwrap();

    let foreign = Connection::open(scratch.path()).unwrap();
    foreign.execute_batch("BEGIN IMMEDIATE").unwrap();
    let renewing = std::thread::spawn(move || keeper.renew_at(t0 + 1_000_000));
    std::thread::sleep(Duration::from_millis(20));

    let started = Instant::now();
    let write = writer.write_transaction(|_| Ok(()));
    let waited = started.elapsed();
    foreign.execute_batch("COMMIT").unwrap();

    // Both were refused by the foreign lock, not by a lost lease.
    assert!(matches!(
        renewing.join().unwrap(),
        Err(DomainError::Sqlite(_))
    ));
    assert!(matches!(write, Err(DomainError::Sqlite(_))), "{write:?}");
    // At most the keeper's busy timeout, then its own.
    assert!(
        waited < Duration::from_millis(1_000),
        "writer waited {waited:?}"
    );
    // The lock freed, the writer writes again and still holds the lease.
    writer.write_transaction(|_| Ok(())).unwrap();
    assert!(writer.holds_lease().unwrap());
}
