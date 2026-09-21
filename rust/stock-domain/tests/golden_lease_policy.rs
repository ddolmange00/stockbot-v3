//! Golden: writer-lease timing policy (`plan/S8.md` §D ①, owner decision
//! GPT-REPLY-8c-0002 Decision 3, adversarial matrix GPT-PROPOSAL-8c-0002 §1).
//!
//! The boundary these tests exist for is exact: an age of **29.999s and 30.000s
//! still holds the lease; only >30.000s may be taken over**. That sentence is
//! untestable against a wall clock, so every case here injects `now_ns` — no
//! test in this file sleeps, and none of them is timing-dependent.
//!
//! What is being defended, in order: the boundary itself, a heartbeat that comes
//! back late, a delayed heartbeat after a takeover (no resurrection), a fenced
//! writer that may still read, exactly-one-claimer under contention, a live
//! `BEGIN IMMEDIATE` that `SQLITE_BUSY`s a takeover instead of yielding to it,
//! and a backwards clock that is refused rather than treated as an expiry.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, params};
use stock_domain::error::DomainError;
use stock_domain::sqlite::{
    self, Durability, LeaseClock, LeaseHealth, LeasePolicy, SystemClock, WriterConnection, WriterId,
};

/// A fixed, round instant to anchor every case: 2026-01-01T00:00:00Z.
const T0: i64 = 1_767_225_600_000_000_000;

const MS: i64 = 1_000_000;
const S: i64 = 1_000_000_000;

/// Session-scoped scratch file; removed on drop (including -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-lease-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Opens as `writer` at `now_ns` under the default policy.
    fn open_at(&self, writer: WriterId, now_ns: i64) -> Result<WriterConnection, DomainError> {
        self.open_with(writer, now_ns, LeasePolicy::DEFAULT)
    }

    fn open_with(
        &self,
        writer: WriterId,
        now_ns: i64,
        policy: LeasePolicy,
    ) -> Result<WriterConnection, DomainError> {
        sqlite::open_with_wal_at(
            self.path(),
            writer,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(writer),
            now_ns,
            policy,
        )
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

/// Rewrites the lease row directly, standing in for the other process whose
/// heartbeat we want to place at a chosen instant.
fn forge_lease(db: &mut WriterConnection, pid: i64, heartbeat_ns: i64) {
    db.write_transaction(|tx| {
        tx.execute(
            "UPDATE writer_lease SET pid = ?1, heartbeat_ns = ?2 WHERE lease_id = 'singleton'",
            params![pid, heartbeat_ns],
        )?;
        Ok(())
    })
    .expect("we still hold the lease at this point");
}

fn lease_row(db: &WriterConnection) -> (String, i64, i64, i64) {
    db.read(|conn| {
        Ok(conn.query_row(
            "SELECT writer, pid, lease_token, heartbeat_ns FROM writer_lease
             WHERE lease_id = 'singleton'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?)
    })
    .expect("lease row")
}

/// Same, for a connection we do not own (the row is world-readable).
fn lease_row_raw(path: &Path) -> (i64, i64, i64) {
    let conn = Connection::open(path).expect("readable");
    conn.query_row(
        "SELECT pid, lease_token, heartbeat_ns FROM writer_lease WHERE lease_id = 'singleton'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .expect("lease row")
}

// ---------------------------------------------------------------------------
// 1. The constants and the policy that binds them
// ---------------------------------------------------------------------------

/// Owner decision: TTL 30.000s, heartbeat 5s (`plan/S8.md` §D).
#[test]
fn the_policy_constants_are_the_decided_ones() {
    assert_eq!(sqlite::LEASE_TTL_NS, 30_000_000_000);
    assert_eq!(sqlite::LEASE_HEARTBEAT_NS, 5_000_000_000);
    assert_eq!(LeasePolicy::DEFAULT.ttl_ns(), sqlite::LEASE_TTL_NS);
    assert_eq!(
        LeasePolicy::DEFAULT.heartbeat_ns(),
        sqlite::LEASE_HEARTBEAT_NS
    );
    assert_eq!(
        LeasePolicy::DEFAULT.busy_timeout_ms(),
        sqlite::BUSY_TIMEOUT_MS
    );
    assert_eq!(LeasePolicy::default(), LeasePolicy::DEFAULT);
}

/// A heartbeat interval at or above the TTL evicts the live writer on every
/// tick, and a zero of either disables the mechanism. Both are refused at
/// construction rather than left to run.
#[test]
fn a_policy_that_cannot_work_is_refused() {
    for (ttl, heartbeat, busy) in [
        (30 * S, 30 * S, 5_000_u64), // heartbeat == ttl
        (30 * S, 31 * S, 5_000),     // heartbeat > ttl
        (0, 5 * S, 5_000),           // no ttl
        (30 * S, 0, 5_000),          // no heartbeat
        (-1, 5 * S, 5_000),          // negative ttl
        (30 * S, -1, 5_000),         // negative heartbeat
        (30 * S, 5 * S, 0),          // a contender that never waits
    ] {
        assert!(
            matches!(
                LeasePolicy::new(ttl, heartbeat, busy),
                Err(DomainError::InvalidField { .. })
            ),
            "ttl={ttl} heartbeat={heartbeat} busy={busy} must be refused"
        );
    }

    let ok = LeasePolicy::new(30 * S, 5 * S, 5_000).expect("the decided policy is valid");
    assert_eq!(ok, LeasePolicy::DEFAULT);
}

/// The boundary table, as a pure function: 29.999 / 30.000 valid, 30.001 not.
///
/// One predicate, used by both claim and health, so the two can never disagree
/// about where the edge is (GPT-PROPOSAL-8c-0002 §1 rec. 1).
#[test]
fn the_expiry_boundary_is_inclusive_at_exactly_thirty_seconds() {
    let policy = LeasePolicy::DEFAULT;
    let cases = [
        (0, true),
        (29_999 * MS, true),
        (30_000 * MS, true),
        (30_000 * MS + 1, false),
        (30_001 * MS, false),
        (60 * S, false),
    ];
    for (age_ns, expected_live) in cases {
        let heartbeat = T0;
        let now = T0 + age_ns;
        assert_eq!(
            policy.is_live(heartbeat, now).expect("forward clock"),
            expected_live,
            "age {age_ns}ns"
        );
    }
}

// ---------------------------------------------------------------------------
// 2. The same boundary, through the storage layer
// ---------------------------------------------------------------------------

/// Rows 4–6 of the adversarial matrix: another process's lease at 29.999s and
/// 30.000s is held; at 30.001s it can be taken over and the token increments.
#[test]
fn takeover_happens_only_strictly_after_thirty_seconds() {
    for (age_ns, takes_over) in [
        (29_999 * MS, false),
        (30_000 * MS, false),
        (30_001 * MS, true),
    ] {
        let scratch = Scratch::new(&format!("boundary{age_ns}"));
        let mut first = scratch
            .open_at(WriterId::StockRuntime, T0)
            .expect("first open");
        let first_token = first.token();
        // Another process holds it, last heartbeat at T0.
        forge_lease(&mut first, 999_999, T0);
        drop(first);

        let attempt = scratch.open_at(WriterId::StockExecd, T0 + age_ns);
        if takes_over {
            let taken = attempt.expect("expired lease is takeable");
            assert_eq!(taken.writer(), WriterId::StockExecd);
            assert_eq!(
                taken.token(),
                first_token + 1,
                "a takeover fences the previous holder"
            );
            let (writer, pid, token, heartbeat) = lease_row(&taken);
            assert_eq!(writer, WriterId::StockExecd.code());
            assert_eq!(pid, i64::from(std::process::id()));
            assert_eq!(u64::try_from(token).expect("non-negative"), taken.token());
            assert_eq!(heartbeat, T0 + age_ns, "the claim stamps its own instant");
        } else {
            assert!(
                matches!(attempt, Err(DomainError::LeaseHeld)),
                "age {age_ns}ns must still be held"
            );
            let (pid, token, heartbeat) = lease_row_raw(scratch.path());
            assert_eq!(pid, 999_999, "a refused claim leaves the holder alone");
            assert_eq!(
                u64::try_from(token).expect("non-negative"),
                first_token,
                "a refused claim does not burn a token"
            );
            assert_eq!(heartbeat, T0);
        }
    }
}

/// Row 14: one missed heartbeat is not a lost lease. The writer resumes inside
/// the TTL and keeps its token.
#[test]
fn a_late_heartbeat_inside_the_ttl_keeps_the_lease_and_the_token() {
    let scratch = Scratch::new("late");
    let mut db = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    let token = db.token();

    // A heartbeat was skipped; the next one lands at 10s, then 5s later again.
    forge_lease(&mut db, i64::from(std::process::id()), T0);
    db.renew_lease_at(T0 + 10 * S).expect("10s < 30s TTL");
    db.renew_lease_at(T0 + 15 * S).expect("back on cadence");

    assert_eq!(db.token(), token, "renewing never changes the token");
    let (_, _, stored_token, heartbeat) = lease_row(&db);
    assert_eq!(u64::try_from(stored_token).expect("non-negative"), token);
    assert_eq!(heartbeat, T0 + 15 * S);
}

/// Rows 15–16: three missed heartbeats is a health signal, not an expiry.
///
/// At 15s the lease has 15s of TTL left and the row still names us — the holder
/// is told to stop taking on new risk, and a successful heartbeat clears it.
/// `stock-domain` reports; enforcement (which writes count as new risk) is the
/// runtime's.
#[test]
fn three_missed_heartbeats_recommend_self_fencing_without_expiring_the_lease() {
    let scratch = Scratch::new("selffence");
    let mut db = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    let token = db.token();
    forge_lease(&mut db, i64::from(std::process::id()), T0);

    let cases = [
        (0, 0, false),
        (5 * S, 1, false),
        (10 * S, 2, false),
        (15 * S, 3, true),
        (29 * S, 5, true),
    ];
    for (age_ns, missed, fenced) in cases {
        let health = db.lease_health_at(T0 + age_ns).expect("still ours");
        assert_eq!(
            health,
            LeaseHealth {
                age_ns,
                missed_heartbeats: missed,
                live: true,
            },
            "age {age_ns}ns"
        );
        assert_eq!(health.self_fence_recommended(), fenced, "age {age_ns}ns");
    }
    assert_eq!(sqlite::SELF_FENCE_MISSED_HEARTBEATS, 3);

    // A heartbeat that gets through clears the recommendation (row 16).
    db.renew_lease_at(T0 + 20 * S).expect("inside the TTL");
    let recovered = db.lease_health_at(T0 + 21 * S).expect("still ours");
    assert!(!recovered.self_fence_recommended());
    assert_eq!(recovered.missed_heartbeats, 0);
    assert_eq!(db.token(), token, "self-fencing never moved the lease");

    // Past the TTL the recommendation stands even though nobody took over
    // (row 22): the row still names us, but our authority lapsed.
    let lapsed = db
        .lease_health_at(T0 + 20 * S + 31 * S)
        .expect("still ours");
    assert!(!lapsed.live);
    assert!(lapsed.self_fence_recommended());
}

/// Row 7: a heartbeat that arrives after the takeover is refused. There is no
/// path back from being fenced — the old holder must re-open, which takes a new
/// token.
#[test]
fn a_delayed_heartbeat_after_takeover_cannot_resurrect_the_lease() {
    let scratch = Scratch::new("resurrect");
    let mut old = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    forge_lease(&mut old, i64::from(std::process::id()), T0);

    let new_holder = scratch
        .open_at(WriterId::StockExecd, T0 + 30_001 * MS)
        .expect("takeover past the boundary");
    assert_eq!(new_holder.token(), old.token() + 1);

    // The old writer wakes up and heartbeats "on time" by its own reckoning.
    assert!(matches!(
        old.renew_lease_at(T0 + 30_002 * MS),
        Err(DomainError::LeaseLost)
    ));
    // And it cannot report health on a lease it no longer holds.
    assert!(matches!(
        old.lease_health_at(T0 + 30_002 * MS),
        Err(DomainError::LeaseLost)
    ));

    let (_, _, token, heartbeat) = lease_row(&new_holder);
    assert_eq!(
        u64::try_from(token).expect("non-negative"),
        new_holder.token(),
        "the refused renew left the new holder's row alone"
    );
    assert_eq!(heartbeat, T0 + 30_001 * MS);
}

/// A holder that went quiet for longer than the TTL cannot backdate its way out
/// of the gap, even when nobody took over in the meantime: it was evictable for
/// the whole window, so it re-opens (new token) instead of renewing.
#[test]
fn a_renew_after_the_ttl_is_refused_even_without_a_takeover() {
    let scratch = Scratch::new("lapsed");
    let mut db = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    forge_lease(&mut db, i64::from(std::process::id()), T0);

    db.renew_lease_at(T0 + 30_000 * MS)
        .expect("exactly 30.000s still holds");
    forge_lease(&mut db, i64::from(std::process::id()), T0);
    assert!(matches!(
        db.renew_lease_at(T0 + 30_001 * MS),
        Err(DomainError::LeaseLost)
    ));

    let (_, _, _, heartbeat) = lease_row(&db);
    assert_eq!(heartbeat, T0, "a refused renew writes nothing");
}

/// Rows 8–9: after a takeover the old writer's writes fail closed, and its reads
/// keep working so it can find out why it was demoted.
#[test]
fn a_fenced_writer_cannot_write_but_may_still_read() {
    let scratch = Scratch::new("fencedrw");
    let mut old = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    forge_lease(&mut old, i64::from(std::process::id()), T0);

    let mut new_holder = scratch
        .open_at(WriterId::StockExecd, T0 + 31 * S)
        .expect("takeover");
    new_holder
        .write_transaction(|tx| {
            tx.execute(
                "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
                 VALUES ('KR-CASH', 1, 'real writer', 0, 'stock-execd')",
                [],
            )?;
            Ok(())
        })
        .expect("the current holder may write");

    let blocked = old.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
             VALUES ('US-CASH', 1, 'ghost', 0, 'ghost')",
            [],
        )?;
        Ok(())
    });
    assert!(matches!(blocked, Err(DomainError::LeaseLost)));

    let rows: Vec<String> = old
        .read(|conn| {
            let mut stmt = conn.prepare("SELECT actor FROM kill_switch ORDER BY account_id")?;
            let actors = stmt
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            Ok(actors)
        })
        .expect("a fenced writer may still read");
    assert_eq!(rows, vec!["stock-execd".to_owned()]);
}

/// Row 12: two contenders, exactly one holder.
///
/// The loser sees the winner's fresh lease and fails closed; the row shows one
/// holder and exactly one token increment, so no second claim happened quietly.
#[test]
fn two_contenders_produce_exactly_one_holder() {
    let scratch = Scratch::new("contend");
    let mut seeded = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("file exists");
    let base_token = seeded.token();
    // Let the lease go stale so both contenders are eligible...
    forge_lease(&mut seeded, 999_999, T0 - 60 * S);
    drop(seeded);

    // ...then process A wins the BEGIN IMMEDIATE race at T0.
    let winner = scratch
        .open_at(WriterId::StockExecd, T0)
        .expect("A takes the expired lease");
    assert_eq!(winner.token(), base_token + 1);

    // B arrives a millisecond later and re-reads a lease that is now live.
    forge_lease_pid(scratch.path(), 999_999);
    let loser = scratch.open_at(WriterId::StockRuntime, T0 + MS);
    assert!(matches!(loser, Err(DomainError::LeaseHeld)));

    let (_, token, _) = lease_row_raw(scratch.path());
    assert_eq!(
        u64::try_from(token).expect("non-negative"),
        base_token + 1,
        "exactly one acquisition happened"
    );
}

/// Makes the current holder look like a different process, without going through
/// the fencing check (the winner of the race is another process, not us).
fn forge_lease_pid(path: &Path, pid: i64) {
    let conn = Connection::open(path).expect("writable");
    conn.execute(
        "UPDATE writer_lease SET pid = ?1 WHERE lease_id = 'singleton'",
        params![pid],
    )
    .expect("update");
}

/// Row 10: the same process reconnecting takes a new token, and the old
/// connection is fenced by it.
#[test]
fn a_reconnect_by_the_same_process_bumps_the_token() {
    let scratch = Scratch::new("reconnect");
    let mut first = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    let first_token = first.token();

    let second = scratch
        .open_at(WriterId::StockRuntime, T0 + S)
        .expect("a reconnect inside the TTL is allowed for the same pid");
    assert_eq!(second.token(), first_token + 1);

    let blocked = first.write_transaction(|tx| {
        tx.execute(
            "INSERT INTO kill_switch (account_id, engaged, reason, engaged_at_unix_s, actor)
             VALUES ('KR-CASH', 1, 'old connection', 0, 'ghost')",
            [],
        )?;
        Ok(())
    });
    assert!(matches!(blocked, Err(DomainError::LeaseLost)));
}

#[test]
fn release_preserves_tokens_and_stale_connections_cannot_release_successors() {
    let scratch = Scratch::new("release-successor");
    let mut old = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    let mut successor = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    let owned = lease_row(&successor);
    assert!(matches!(old.release_lease(), Err(DomainError::LeaseLost)));
    assert_eq!(lease_row(&successor), owned);

    successor.release_lease().unwrap();
    let released = lease_row(&successor);
    assert_eq!(released, (owned.0, 0, owned.2, owned.3));
    assert!(matches!(old.release_lease(), Err(DomainError::LeaseLost)));
    assert!(matches!(
        successor.lease_health_at(T0),
        Err(DomainError::LeaseLost)
    ));
    assert!(matches!(
        successor.renew_lease_at(T0),
        Err(DomainError::LeaseLost)
    ));
    assert!(matches!(
        successor.write_transaction::<()>(|_| panic!("released writer must not run writes")),
        Err(DomainError::LeaseLost)
    ));

    // Same role, pid and instant: only the retained token prevents ABA.
    let mut latest = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    assert_eq!(latest.token(), successor.token() + 1);
    let owned = lease_row(&latest);
    for stale in [&mut old, &mut successor] {
        assert!(matches!(stale.release_lease(), Err(DomainError::LeaseLost)));
        assert!(matches!(
            stale.renew_lease_at(T0),
            Err(DomainError::LeaseLost)
        ));
        assert!(matches!(
            stale.write_transaction::<()>(|_| panic!("stale writer must not run writes")),
            Err(DomainError::LeaseLost)
        ));
        assert_eq!(lease_row(&latest), owned);
    }
    drop(old);
    drop(successor);
    assert_eq!(lease_row(&latest), owned);
    latest.renew_lease_at(T0 + S).unwrap();
    latest.write_transaction(|_| Ok(())).unwrap();
    latest.release_lease().unwrap();
    assert!(matches!(
        latest.release_lease(),
        Err(DomainError::LeaseLost)
    ));
}

#[test]
fn release_requires_matching_writer_process_and_token_independently() {
    let pid = i64::from(std::process::id());
    for (writer, owner_pid, token) in [
        (WriterId::StockExecd, pid, 1),
        (WriterId::StockRuntime, pid + 1, 1),
        (WriterId::StockRuntime, pid, 2),
    ] {
        let scratch = Scratch::new("release-ownership");
        let mut old = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
        assert_eq!(old.token(), 1);
        old.write_transaction(|tx| {
            tx.execute(
                "UPDATE writer_lease SET writer = ?1, pid = ?2, lease_token = ?3",
                params![writer.code(), owner_pid, token],
            )?;
            Ok(())
        })
        .unwrap();
        let before = lease_row(&old);
        assert!(matches!(old.release_lease(), Err(DomainError::LeaseLost)));
        assert_eq!(lease_row(&old), before);
    }
}

#[test]
fn release_of_a_missing_lease_fails_closed() {
    let scratch = Scratch::new("release-missing");
    let mut db = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    db.write_transaction(|tx| {
        tx.execute("DELETE FROM writer_lease", [])?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(db.release_lease(), Err(DomainError::LeaseLost)));
    let count: i64 = db
        .read(|conn| Ok(conn.query_row("SELECT count(*) FROM writer_lease", [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn release_does_not_reset_the_clock_regression_guard() {
    let scratch = Scratch::new("release-clock");
    let mut db = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    db.release_lease().unwrap();
    let released = lease_row(&db);
    assert!(matches!(
        scratch.open_at(WriterId::StockRuntime, T0 - 1),
        Err(DomainError::SystemClock(_))
    ));
    assert_eq!(lease_row(&db), released);
    let successor = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    assert_eq!(successor.token(), db.token() + 1);
}

// ---------------------------------------------------------------------------
// 3. Busy is not takeover
// ---------------------------------------------------------------------------

#[test]
fn a_busy_release_retains_authority_and_rechecks_ownership_on_retry() {
    let scratch = Scratch::new("release-busy");
    let policy = LeasePolicy::new(sqlite::LEASE_TTL_NS, sqlite::LEASE_HEARTBEAT_NS, 50).unwrap();
    let mut old = scratch
        .open_with(WriterId::StockRuntime, T0, policy)
        .unwrap();
    let before = lease_row(&old);
    let blocker = Connection::open(scratch.path()).unwrap();
    blocker.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(matches!(old.release_lease(), Err(DomainError::Sqlite(_))));
    assert_eq!(lease_row(&old), before);
    blocker.execute_batch("ROLLBACK").unwrap();

    let mut successor = scratch.open_at(WriterId::StockRuntime, T0).unwrap();
    let before = lease_row(&successor);
    assert!(matches!(old.release_lease(), Err(DomainError::LeaseLost)));
    assert_eq!(lease_row(&successor), before);
    successor.release_lease().unwrap();
}

/// Row 13: an expired TTL does not preempt a live `BEGIN IMMEDIATE`.
///
/// While another connection holds the write lock, the contender waits out its
/// busy timeout and then fails. `SQLITE_BUSY` is reported as a failure to claim
/// — it must never be read as a successful takeover, or two processes would both
/// believe they own the file (GPT-PROPOSAL-8c-0001 §4.1).
#[test]
fn a_live_write_transaction_busies_out_a_takeover_instead_of_yielding_to_it() {
    let scratch = Scratch::new("busy");
    let mut seeded = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    // Long expired, and owned by another process: eligible on every axis but the
    // write lock.
    forge_lease(&mut seeded, 999_999, T0 - 60 * S);
    let (_, token_before, heartbeat_before) = lease_row_raw(scratch.path());
    drop(seeded);

    // Another connection is mid-write.
    let blocker = Connection::open(scratch.path()).expect("open");
    blocker
        .busy_timeout(Duration::from_millis(50))
        .expect("timeout");
    blocker
        .execute_batch("BEGIN IMMEDIATE")
        .expect("takes the write lock");

    let impatient = LeasePolicy::new(sqlite::LEASE_TTL_NS, sqlite::LEASE_HEARTBEAT_NS, 50)
        .expect("valid policy");
    let attempt = scratch.open_with(WriterId::StockExecd, T0, impatient);
    assert!(
        matches!(attempt, Err(DomainError::Sqlite(_))),
        "a locked file is a failed claim, not a takeover: {attempt:?}"
    );

    blocker.execute_batch("ROLLBACK").expect("release");
    let (pid_after, token_after, heartbeat_after) = lease_row_raw(scratch.path());
    assert_eq!(pid_after, 999_999, "the lease row did not move");
    assert_eq!(token_after, token_before, "no token was issued");
    assert_eq!(heartbeat_after, heartbeat_before);

    // Once the lock is free the same claim succeeds, so the refusal really was
    // the lock and nothing else.
    let taken = scratch
        .open_with(WriterId::StockExecd, T0, impatient)
        .expect("claimable once unlocked");
    assert_eq!(
        u64::try_from(token_before).expect("non-negative") + 1,
        taken.token()
    );
}

// ---------------------------------------------------------------------------
// 4. A broken clock is an incident, not an expiry
// ---------------------------------------------------------------------------

/// Rows 18–19: a `now_ns` before the stored heartbeat is a clock fault. It must
/// not produce a negative age, a "fresh" lease, or a takeover.
#[test]
fn a_backwards_clock_is_refused_rather_than_interpreted() {
    let policy = LeasePolicy::DEFAULT;
    assert!(matches!(
        policy.age_ns(T0, T0 - 1),
        Err(DomainError::SystemClock(_))
    ));
    assert!(matches!(
        policy.is_live(T0, T0 - 60 * S),
        Err(DomainError::SystemClock(_))
    ));
    assert!(matches!(
        policy.health(T0, T0 - 1),
        Err(DomainError::SystemClock(_))
    ));
    assert!(matches!(
        policy.age_ns(T0, -1),
        Err(DomainError::SystemClock(_))
    ));
    assert_eq!(policy.age_ns(T0, T0), Ok(0), "equal instants are legal");

    let scratch = Scratch::new("backwards");
    let mut db = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    forge_lease(&mut db, 999_999, T0);
    drop(db);

    // The contender's clock is behind the holder's stored heartbeat. Refusing is
    // the only safe answer: granting would hand out a second writer.
    assert!(matches!(
        scratch.open_at(WriterId::StockExecd, T0 - S),
        Err(DomainError::SystemClock(_))
    ));
    let (pid, _, heartbeat) = lease_row_raw(scratch.path());
    assert_eq!(pid, 999_999);
    assert_eq!(heartbeat, T0);
}

/// Our own row is checked against the clock too, so a reconnect cannot be
/// granted on the strength of a heartbeat stamped in the future.
#[test]
fn a_reconnect_with_a_future_heartbeat_is_refused() {
    let scratch = Scratch::new("future");
    let mut db = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    forge_lease(&mut db, i64::from(std::process::id()), T0 + 60 * S);
    drop(db);

    assert!(matches!(
        scratch.open_at(WriterId::StockRuntime, T0),
        Err(DomainError::SystemClock(_))
    ));
}

/// A renew whose instant precedes the stored heartbeat is refused as a clock
/// fault, and is not silently downgraded to `LeaseLost`.
#[test]
fn a_renew_with_a_backwards_clock_is_a_clock_error() {
    let scratch = Scratch::new("renewback");
    let mut db = scratch
        .open_at(WriterId::StockRuntime, T0)
        .expect("first open");
    forge_lease(&mut db, i64::from(std::process::id()), T0 + 10 * S);

    assert!(matches!(
        db.renew_lease_at(T0),
        Err(DomainError::SystemClock(_))
    ));
    let (_, _, _, heartbeat) = lease_row(&db);
    assert_eq!(heartbeat, T0 + 10 * S, "nothing was written");
}

/// The production clock is a real unix instant and is the only host-clock read
/// in the crate; everything above drives the same code with an injected one.
#[test]
fn the_system_clock_adapter_returns_a_plausible_unix_instant() {
    let now = SystemClock.now_ns().expect("host clock after epoch");
    assert!(now > T0, "the build is after 2026-01-01");
    let again = SystemClock.now_ns().expect("host clock after epoch");
    assert!(
        again >= now,
        "unix time does not run backwards within a test"
    );
}

/// `open_with_wal` is `open_with_wal_at` with the host clock and the decided
/// policy — the wrapper must not carry a second, divergent policy.
#[test]
fn the_default_open_uses_the_decided_policy() {
    let scratch = Scratch::new("defaultopen");
    let db = sqlite::open_with_wal(
        scratch.path(),
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        Durability::Normal,
    )
    .expect("open");
    assert_eq!(db.policy(), LeasePolicy::DEFAULT);

    let (_, _, _, heartbeat) = lease_row(&db);
    let now = SystemClock.now_ns().expect("host clock");
    assert!(
        heartbeat <= now && now - heartbeat < 60 * S,
        "the wrapper stamped the host clock, not a placeholder"
    );
    db.renew_lease().expect("still ours");
}
