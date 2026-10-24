//! The storage integrity read, off the thread that writes.
//!
//! `SCHEMA_MIGRATION_DONE` (runtime) and the execd host sample rest on an
//! executed `PRAGMA user_version` + `PRAGMA quick_check` read, never on the fact
//! that a file opened (`plan/OPS.md` OPS-16, IN-0043: boot `quick_check` and
//! schema check, a damaged file is never taken for a healthy one). The service
//! loop used to run that read on every host sample — every
//! `observation_max_age / 4`, 15 s in the deployed manifest — on the writer's
//! own connection. `quick_check` walks the whole file: on the 2026-10-01
//! `execution.sqlite` (2.19 GB) it took ~5 s with the file in the OS cache and
//! 100–125 s without it, and the loop it held was the one that answers the
//! execution peer and the supervisor (`host_observe` median 1.1 s on 09-28,
//! 5 s on 09-30, peaks 75–147 s execd / 30–65 s runtime; then
//! `EXECUTION_PEER_TIMEOUT` and fences).
//!
//! Here the read runs on its own thread and its own **read-only** connection
//! (`SQLITE_OPEN_READ_ONLY` + `query_only`), on a cadence of its own. What the
//! loop judges is the newest result:
//!
//! * a check that **failed** — `quick_check` reported anything but `ok`, the
//!   generation on disk is not this build's, or SQLite answered with an error
//!   that is not a transient lock — is the same fail-safe as before: the writer
//!   fences (`DURABLE_STATE_FAILED`) at its next guard;
//! * a **passing** check whose start is no older than
//!   [`IntegrityPolicy::max_age_ns`] verifies storage;
//! * no passing check that recent — a check still walking a cold file, a lock
//!   that kept it from starting — is **stale**: storage is not verified, so the
//!   host sample is refused (`STORAGE_INTEGRITY_STALE`) and readiness is lost
//!   (READY → DEGRADED, new risk blocked) while protective and reconcile paths
//!   keep running. It does not fence: a slow read is not a damaged file.
//!
//! The boot check stays in the open, once, under the lease keeper
//! (`DurableExecution::open`, stage `host_integrity`): a file that fails it is
//! never recovered into. The monitor is seeded with that result and starts its
//! own first check at once, which judges the file after the open's writes.
//!
//! The same thread keeps the file's WAL ([`wal`], FIX-1025 F6/F7): a grown WAL
//! is checkpointed (and truncated once fully checkpointed) on a connection of
//! its own that holds no writer lease. One thread for both, so a `TRUNCATE`
//! never overlaps a `quick_check`: a due check runs first, the keeper step
//! after it, so the next check reads the WAL the keeper left. The check is
//! never skipped, deferred or cut short for the WAL's sake — an unverified
//! file refuses the host sample (`STORAGE_INTEGRITY_STALE`), which would be a
//! new block on entries. A keeper step delays the next check by its own
//! length only; a catch-up of tens of GB (the 30.8 GB of 10-25) could reach
//! `max_age_ns`, so that one-time backlog is truncated with the stack stopped
//! (install), not by the keeper.
//!
//! **Open at merge (lead):** `DurableExecution::flush` (drain step
//! `FlushDurable`) fences on a `FULL` checkpoint that answers busy, and SQLite
//! answers busy at once when another connection holds the checkpoint lock — or,
//! after the writer's busy timeout, when a `quick_check` holds an older
//! snapshot. This monitor is stopped only at `ReleaseLease`, after that flush.
//! The keeper's checkpoints run only on a WAL past
//! [`wal::TRUNCATE_ABOVE_BYTES`], but until the service stops this monitor
//! before `FlushDurable` (or the flush retries a busy checkpoint instead of
//! fencing), a drain that meets a keeper checkpoint fences.
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rusqlite::{Connection, ErrorCode, InterruptHandle, OpenFlags};
use serde::Serialize;

use super::{Clock, Time};

mod wal;

/// How the monitor paces itself and how old a passing check may be.
///
/// The canonical documents fix a boot check (`plan/OPS.md` OPS-16, IN-0043)
/// and no periodic cadence, so [`IntegrityPolicy::DEFAULT`] is a `[U]` prior,
/// chosen from the 2026-10-01 measurements on a copy of the 2.19 GB execd file:
///
/// * `interval_ns` = 300 s between the end of one check and the start of the
///   next: a warm check (~5 s) costs under 2 % of one core, a cold one
///   (~125 s, the whole file read from disk) ~7 MB/s averaged.
/// * `max_age_ns` = 900 s: one interval plus 600 s for the check itself — about
///   five times the slowest cold check measured — before storage stops counting
///   as verified. The loop's earlier cadence (15 s) detected sooner only by
///   holding the loop for the length of every check.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct IntegrityPolicy {
    pub interval_ns: i64,
    pub max_age_ns: i64,
}

impl IntegrityPolicy {
    pub const DEFAULT: Self = Self {
        interval_ns: 300 * 1_000_000_000,
        max_age_ns: 900 * 1_000_000_000,
    };

    /// `interval_ns` must be positive and leave room for a check inside
    /// `max_age_ns`.
    pub fn new(interval_ns: i64, max_age_ns: i64) -> Option<Self> {
        (interval_ns > 0 && max_age_ns > interval_ns).then_some(Self {
            interval_ns,
            max_age_ns,
        })
    }
}

/// What one check found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IntegrityVerdict {
    /// `user_version` is this build's and `quick_check` answered `ok`.
    Pass,
    /// The file is not what this build may keep writing: fence.
    Fail(&'static str),
    /// The read could not run (a lock, an interrupted read): neither a pass
    /// nor a failure. The age of the last pass judges the gap.
    Transient,
}

/// The check the monitor runs, given its read-only connection. Production uses
/// [`sqlite_probe`]; a test may wrap it (a slow or failing read).
pub type IntegrityProbe = Box<dyn FnMut(&Connection) -> IntegrityVerdict + Send>;

/// `PRAGMA user_version` against `expected`, then `PRAGMA quick_check`. Any
/// SQLite error other than a lock or an interrupt is a failure, as it was when
/// the loop ran the read itself (a `DomainError` fenced).
pub fn sqlite_probe(expected: i64) -> IntegrityProbe {
    Box::new(move |conn: &Connection| {
        let read = (|| -> rusqlite::Result<IntegrityVerdict> {
            let version: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
            if version != expected {
                return Ok(IntegrityVerdict::Fail("schema generation changed"));
            }
            let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            Ok(if check == "ok" {
                IntegrityVerdict::Pass
            } else {
                IntegrityVerdict::Fail("quick_check failed")
            })
        })();
        match read {
            Ok(verdict) => verdict,
            Err(error) => match error.sqlite_error_code() {
                Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
                | Some(ErrorCode::OperationInterrupted) => IntegrityVerdict::Transient,
                _ => IntegrityVerdict::Fail("integrity read failed"),
            },
        }
    })
}

/// One completed check: when it started (the service's monotonic frame and
/// the wall reading), how long it took and what it found.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct IntegrityCheck {
    pub started_mono_ns: i64,
    pub started_unix_ns: i64,
    pub elapsed_ns: i64,
    pub verdict: IntegrityVerdict,
}

/// What the health snapshot shows of the monitor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StorageIntegrity {
    pub policy: IntegrityPolicy,
    /// The newest passing check (the boot check until a periodic one passes).
    pub last_pass: Option<IntegrityCheck>,
    /// The newest completed check of any verdict.
    pub last: Option<IntegrityCheck>,
    /// The first failing check; once set it stays set.
    pub failure: Option<IntegrityCheck>,
    /// A check is walking the file right now, since this monotonic instant.
    pub running_since_mono_ns: Option<i64>,
}

/// How the loop reads the monitor at `now`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Judgement {
    Verified,
    Stale,
    Failed(&'static str),
}

struct Shared {
    state: Mutex<StorageIntegrity>,
    failed: AtomicBool,
    stop: Mutex<bool>,
    wake: Condvar,
    interrupt: Mutex<Option<InterruptHandle>>,
    /// The WAL keeper's connection's interrupt, when it has one.
    maintenance_interrupt: Mutex<Option<InterruptHandle>>,
}

/// The running monitor of one service's file.
pub(super) struct IntegrityHandle {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl IntegrityHandle {
    /// Starts the monitor on `connection` (read-only), seeded with `boot`, the
    /// check the open ran. The first periodic check starts at once; the next
    /// ones one interval after the previous one ended.
    pub(super) fn spawn(
        connection: Connection,
        mut probe: IntegrityProbe,
        mut clock: impl Clock + Send + 'static,
        policy: IntegrityPolicy,
        boot: IntegrityCheck,
        log: Option<&'static str>,
    ) -> std::io::Result<Self> {
        let failed = !matches!(boot.verdict, IntegrityVerdict::Pass);
        // The keeper's connection, from the file the monitor reads (an
        // in-memory or unnamed database has no WAL to keep).
        let db = connection
            .path()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from);
        let maintenance = db
            .as_deref()
            .and_then(|path| match wal::open_maintenance(path) {
                Ok(conn) => Some(conn),
                Err(error) => {
                    if let Some(service) = log {
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "event": "HOST_WAL_CHECKPOINT", "service": service,
                                "error": format!("the keeper's connection did not open: {error}"),
                            })
                        );
                    }
                    None
                }
            });
        let shared = Arc::new(Shared {
            state: Mutex::new(StorageIntegrity {
                policy,
                last_pass: (!failed).then_some(boot),
                last: Some(boot),
                failure: failed.then_some(boot),
                running_since_mono_ns: None,
            }),
            failed: AtomicBool::new(failed),
            stop: Mutex::new(false),
            wake: Condvar::new(),
            interrupt: Mutex::new(Some(connection.get_interrupt_handle())),
            maintenance_interrupt: Mutex::new(
                maintenance.as_ref().map(Connection::get_interrupt_handle),
            ),
        });
        let thread = {
            let shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("storage-integrity".to_owned())
                .spawn(move || {
                    let keeper = Keeper {
                        db,
                        maintenance,
                        log,
                    };
                    run(
                        &connection,
                        &keeper,
                        &mut *probe,
                        &mut clock,
                        policy,
                        &shared,
                    );
                })?
        };
        Ok(Self {
            shared,
            thread: Some(thread),
        })
    }

    /// Whether a check failed. Cheap: the guard reads it on every host call.
    pub(super) fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }

    pub(super) fn status(&self) -> StorageIntegrity {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(super) fn judge(&self, now: Time) -> Judgement {
        let state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(failure) = state.failure {
            return Judgement::Failed(match failure.verdict {
                IntegrityVerdict::Fail(reason) => reason,
                _ => "integrity read failed",
            });
        }
        match state.last_pass {
            // A pass "from the future" of `now` (the monitor sampled its clock
            // after the loop did) is age zero, never a regression.
            Some(pass)
                if now.monotonic_ns.saturating_sub(pass.started_mono_ns)
                    <= state.policy.max_age_ns =>
            {
                Judgement::Verified
            }
            _ => Judgement::Stale,
        }
    }

    /// Stops the monitor without waiting; a check under way is interrupted.
    pub(super) fn stop(&self) {
        if let Ok(mut stop) = self.shared.stop.lock() {
            *stop = true;
        }
        self.shared.wake.notify_all();
        for slot in [&self.shared.interrupt, &self.shared.maintenance_interrupt] {
            if let Ok(interrupt) = slot.lock()
                && let Some(handle) = interrupt.as_ref()
            {
                handle.interrupt();
            }
        }
    }

    /// [`IntegrityHandle::stop`], then waits for the thread: after this
    /// returns the monitor's connection is closed.
    pub(super) fn stop_and_join(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for IntegrityHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// How soon a check that could not run (a lock) is tried again.
const RETRY: Duration = Duration::from_secs(5);

/// The WAL keeper's part of the monitor thread ([`wal`]).
struct Keeper {
    /// The service's file; `None` for an unnamed database.
    db: Option<PathBuf>,
    /// The keeper's connection ([`wal::open_maintenance`]); `None` = no keeper.
    maintenance: Option<Connection>,
    /// The service named on the stderr lines; `None` = silent (tests).
    log: Option<&'static str>,
}

impl Keeper {
    /// One keeper step, logged when it ran a checkpoint or met an error.
    fn step(&self) {
        let (Some(db), Some(conn)) = (self.db.as_deref(), self.maintenance.as_ref()) else {
            return;
        };
        let kept = wal::keep(conn, db, wal::TRUNCATE_ABOVE_BYTES);
        if let Some(service) = self.log
            && (!kept.checkpoints.is_empty() || kept.error.is_some())
        {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "HOST_WAL_CHECKPOINT", "service": service,
                    "wal_bytes_before": kept.wal_bytes_before,
                    "wal_bytes_after": kept.wal_bytes_after,
                    "checkpoints": kept.checkpoints,
                    "error": kept.error,
                })
            );
        }
    }

    fn wal_bytes(&self) -> Option<u64> {
        self.db.as_deref().and_then(wal::wal_bytes)
    }
}

fn stopped(shared: &Shared) -> bool {
    *shared.stop.lock().unwrap_or_else(PoisonError::into_inner)
}

fn run(
    connection: &Connection,
    keeper: &Keeper,
    probe: &mut dyn FnMut(&Connection) -> IntegrityVerdict,
    clock: &mut impl Clock,
    policy: IntegrityPolicy,
    shared: &Shared,
) {
    let interval = Duration::from_nanos(policy.interval_ns.unsigned_abs());
    let keeping = keeper.maintenance.is_some();
    // The first check starts at once: it judges the file after the open's own
    // writes (IPC checkpoint, chain recovery), which the boot check preceded.
    let mut next_check = Instant::now();
    let mut next_keep = Instant::now();
    loop {
        {
            let now = Instant::now();
            let mut wait = next_check.saturating_duration_since(now);
            if keeping {
                wait = wait.min(next_keep.saturating_duration_since(now));
            }
            let Ok(stop) = shared.stop.lock() else {
                return;
            };
            let Ok((stop, _)) = shared.wake.wait_timeout_while(stop, wait, |stop| !*stop) else {
                return;
            };
            if *stop {
                return;
            }
        }
        let check_due = Instant::now() >= next_check;
        let keep_due = keeping && Instant::now() >= next_keep;
        if check_due {
            let Ok(started) = clock.sample() else {
                next_check = Instant::now() + RETRY;
                continue;
            };
            shared
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .running_since_mono_ns = Some(started.monotonic_ns);
            let timer = Instant::now();
            let verdict = probe(connection);
            let check = IntegrityCheck {
                started_mono_ns: started.monotonic_ns,
                started_unix_ns: started.unix_ns,
                elapsed_ns: i64::try_from(timer.elapsed().as_nanos()).unwrap_or(i64::MAX),
                verdict,
            };
            // A read interrupted by the stop is not a verdict on the file.
            if stopped(shared) {
                return;
            }
            {
                let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
                state.running_since_mono_ns = None;
                match verdict {
                    IntegrityVerdict::Pass => {
                        state.last_pass = Some(check);
                        state.last = Some(check);
                    }
                    IntegrityVerdict::Fail(_) => {
                        state.last = Some(check);
                        if state.failure.is_none() {
                            state.failure = Some(check);
                        }
                        shared.failed.store(true, Ordering::Release);
                    }
                    IntegrityVerdict::Transient => {}
                }
            }
            if let Some(service) = keeper.log {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "HOST_INTEGRITY_CHECK", "service": service,
                        "ms": check.elapsed_ns / 1_000_000, "verdict": verdict,
                        "wal_bytes": keeper.wal_bytes(),
                    })
                );
            }
            next_check = Instant::now()
                + match verdict {
                    IntegrityVerdict::Pass => interval,
                    // Nothing after a failure can un-fail the file.
                    IntegrityVerdict::Fail(_) => return,
                    IntegrityVerdict::Transient => RETRY,
                };
        }
        // After the check: never in front of it.
        if keep_due {
            keeper.step();
            next_keep = Instant::now() + wal::CHECKPOINT_EVERY;
            if stopped(shared) {
                return;
            }
        }
    }
}

/// Opens the monitor's own connection: read-only, and refusing writes even if
/// a statement tried one.
pub(super) fn reader(path: &std::path::Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA query_only = 1")?;
    Ok(conn)
}
