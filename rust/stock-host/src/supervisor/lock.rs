//! Single-instance ownership of a state directory, and the orphan reaper that
//! runs when the previous owner did not get to clean up.
//!
//! Two independent facts guard the directory, and they live in two files:
//!
//! * an **OS file lock** on the empty `<state-dir>/stockctl.lock`, which the
//!   kernel releases when the holding process dies — the same mechanism and the
//!   same zero-byte shape `HostService::open` uses for `STOCK_RUNTIME.lock`;
//! * a **recorded identity** (pid *and* process start time) in
//!   `<state-dir>/stockctl.owner.json`.
//!
//! Two files and not one, because Windows' `LockFileEx` is mandatory: an
//! exclusive lock on a range stops **every** other process from reading that
//! range, so a record kept inside the locked file would be unreadable by
//! `stockctl health`, `drain` and `stop` for exactly as long as the supervisor
//! it describes is alive. The lock file stays empty; the record stays outside it.
//!
//! The lock alone answers "is someone running"; the record answers "who", and it
//! is pid **plus** start time because a pid on its own is reused by the OS.
//! `stock_runtime::reaper` makes the same distinction for children
//! (`ChildRecord::matches_observed`), and the orphan reap below routes every
//! kill through [`crate::service::may_reap`] so that a leftover child is only
//! signalled when its lease has expired, its parent is gone, its ownership
//! matches, and the live pid is still that exact process.
//!
//! Neither file is deleted on a clean stop. A reader that finds the record can
//! tell "the supervisor is running" from "the supervisor stopped here", which an
//! absent file could not say.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use stock_domain::sqlite::LEASE_TTL_NS;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::reaper::ChildRecordWire;

use super::health::Child;
use super::os::{self, Identity};

/// Services `stockctl` starts, and therefore the only ones it may reap.
///
/// All three of them: the supervisor is the parent of the read model too, so a
/// surface left behind by a crashed supervisor is reaped under the same
/// lease/identity/ownership rule instead of being reported `NOT_OWNED`.
pub const MANAGED: [ServiceKind; 3] = ServiceKind::ALL;

/// `<state-dir>/stockctl.lock` — empty, held under an exclusive OS lock.
pub fn lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stockctl.lock")
}

/// `<state-dir>/stockctl.owner.json` — the readable owner record.
pub fn record_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stockctl.owner.json")
}

/// `<state-dir>/stockctl.children.json`.
pub fn children_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stockctl.children.json")
}

/// Who owns, or last owned, the state directory.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LockRecord {
    /// Supervisor process id.
    pub pid: u32,
    /// Supervisor process creation time, Unix nanoseconds. Defeats pid reuse.
    pub start_time_ns: i64,
    /// When the supervisor took ownership, Unix nanoseconds.
    pub boot_unix_ns: i64,
}

impl LockRecord {
    /// Whether the recorded process is still the live process with that pid.
    ///
    /// [`Identity::Opaque`] counts as alive: a process that refuses inspection
    /// must never have its resources reclaimed on the strength of a guess.
    ///
    /// # Errors
    ///
    /// The OS error from the process query.
    pub fn is_live(&self) -> std::io::Result<bool> {
        Ok(match os::identity(self.pid)? {
            Identity::Gone => false,
            Identity::Opaque => true,
            Identity::Alive { start_time_ns } => start_time_ns == self.start_time_ns,
        })
    }
}

/// Why ownership was refused.
#[derive(Debug, thiserror::Error)]
pub enum LockError {
    /// Another supervisor holds the directory.
    #[error("state directory is already supervised by pid {pid}")]
    Owned {
        /// The live holder's pid.
        pid: u32,
    },
    /// The file lock was free but the recorded owner is still running.
    #[error(
        "stockctl.owner.json names live pid {pid} but the OS lock is free; stop that process first"
    )]
    Contradiction {
        /// The pid the record names.
        pid: u32,
    },
    /// The OS refused the lock file itself.
    #[error("stockctl.lock: {0}")]
    Io(#[from] std::io::Error),
    /// The supervisor could not establish its own process identity.
    #[error("supervisor identity: {0}")]
    Identity(String),
}

/// Exclusive ownership of one state directory.
pub struct Lock {
    /// The held file. Dropping it releases the OS lock.
    file: File,
    path: PathBuf,
    record: LockRecord,
}

impl Lock {
    /// Takes ownership, reclaiming a crashed owner's lock and reaping the
    /// children it left behind.
    ///
    /// Returns the reap decisions that were acted on, for the boot report, and
    /// every record the reaper judged ([`Boot::leftovers`]): the files they
    /// came from are overwritten by this supervisor's first publication.
    ///
    /// # Errors
    ///
    /// [`LockError::Owned`] when a live supervisor holds the directory,
    /// [`LockError::Contradiction`] when the record disagrees with the OS lock,
    /// and the OS error for anything else.
    pub fn acquire(state_dir: &Path, now_ns: i64) -> Result<(Lock, Boot), LockError> {
        std::fs::create_dir_all(state_dir)?;
        let path = lock_path(state_dir);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        let previous = read_record(state_dir).ok();
        if file.try_lock().is_err() {
            return Err(LockError::Owned {
                pid: previous.map_or(0, |record| record.pid),
            });
        }
        // The kernel released the lock, so the recorded owner should be gone.
        // If it is not, something is running without holding the lock and this
        // supervisor must not start alongside it.
        if let Some(record) = &previous
            && record.is_live()?
        {
            return Err(LockError::Contradiction { pid: record.pid });
        }
        let pid = std::process::id();
        let start_time_ns = os::identity(pid)
            .map_err(|error| LockError::Identity(error.to_string()))?
            .start_time_ns()
            .ok_or_else(|| {
                LockError::Identity("the supervisor cannot read its own start time".to_string())
            })?;
        let mut boot = Boot::default();
        if previous.is_some() {
            reap_orphans(state_dir, now_ns, &mut boot);
            reap_aux(state_dir, Child::Collector, now_ns, &mut boot);
            reap_aux(state_dir, Child::BrokerView, now_ns, &mut boot);
            reap_aux(state_dir, Child::LiveExecd, now_ns, &mut boot);
        }
        let record = LockRecord {
            pid,
            start_time_ns,
            boot_unix_ns: now_ns,
        };
        write_json(&record_path(state_dir), &record)?;
        Ok((Lock { file, path, record }, boot))
    }

    /// The record this supervisor wrote.
    pub const fn record(&self) -> &LockRecord {
        &self.record
    }

    /// The lock file path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Releases the OS lock, leaving the record for the next reader.
    ///
    /// # Errors
    ///
    /// The OS error from unlocking.
    pub fn release(self) -> std::io::Result<()> {
        self.file.unlock()
    }
}

/// Reads the owner recorded in `<state-dir>/stockctl.owner.json`.
///
/// # Errors
///
/// The OS error, including [`std::io::ErrorKind::NotFound`] when no supervisor
/// has ever owned the directory, and a parse error for a truncated record.
pub fn read_record(state_dir: &Path) -> std::io::Result<LockRecord> {
    let text = std::fs::read_to_string(record_path(state_dir))?;
    serde_json::from_str(text.trim()).map_err(std::io::Error::other)
}

/// Replaces the recorded child set.
///
/// # Errors
///
/// The OS error from writing or renaming.
pub fn write_children(state_dir: &Path, children: &[ChildRecordWire]) -> std::io::Result<()> {
    write_json(&children_path(state_dir), children)
}

/// `<state-dir>/stockctl.collector.json`.
pub fn collector_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stockctl.collector.json")
}

/// `<state-dir>/stockctl.broker_view.json`.
pub fn broker_view_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stockctl.broker_view.json")
}

/// `<state-dir>/stockctl.live_execd.json` — in the supervisor's directory, not
/// the live execd's own.
pub fn live_execd_path(state_dir: &Path) -> PathBuf {
    state_dir.join("stockctl.live_execd.json")
}

/// The reaper record file of a child that is not a §1 service (the collector,
/// the Toss account reader); `None` for a §1 service, whose record is the
/// child set.
pub fn aux_record_path(state_dir: &Path, child: Child) -> Option<PathBuf> {
    match child {
        Child::Collector => Some(collector_path(state_dir)),
        Child::BrokerView => Some(broker_view_path(state_dir)),
        Child::LiveExecd => Some(live_execd_path(state_dir)),
        Child::Service(_) => None,
    }
}

/// The collector child, as the reaper needs to recognise it.
///
/// Not a [`ChildRecordWire`]: that record's `owner_service` and `lease_id`
/// axes are a §1 service's writer-lease identity, and the collector holds no
/// lease. What it keeps is exactly the identity the reaper matches a live
/// process by — pid **and** start time — plus the heartbeat that says when the
/// supervisor last heard from it and the digest of the command it started.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CollectorRecord {
    /// Collector process id.
    pub pid: u32,
    /// Collector process creation time, Unix nanoseconds.
    pub start_time_ns: i64,
    /// Last snapshot the supervisor read from it, Unix nanoseconds.
    pub heartbeat_ns: i64,
    /// sha256 of the executable and arguments it was started with.
    pub command_hash: String,
}

/// Replaces the recorded collector.
///
/// # Errors
///
/// The OS error from writing or renaming.
pub fn write_collector(state_dir: &Path, record: &CollectorRecord) -> std::io::Result<()> {
    write_json(&collector_path(state_dir), record)
}

/// Replaces the recorded non-§1 child (`child` = the collector or the Toss
/// account reader); a §1 service has no such record and nothing is written.
///
/// # Errors
///
/// The OS error from writing or renaming.
pub fn write_aux(state_dir: &Path, child: Child, record: &CollectorRecord) -> std::io::Result<()> {
    match aux_record_path(state_dir, child) {
        Some(path) => write_json(&path, record),
        None => Ok(()),
    }
}

/// What the boot reaper did and what it judged ([`Lock::acquire`]).
#[derive(Debug, Default)]
pub struct Boot {
    /// One line per decision, failures included, for the operator's stderr.
    pub report: Vec<String>,
    /// Every child record a previous supervisor of this directory left,
    /// whatever was decided about it — a kept child, one whose signal failed
    /// and one that was signalled alike. [`judge_leftover`] re-reads them; the
    /// files they came from do not survive this supervisor's first
    /// publication.
    pub leftovers: Vec<Leftover>,
}

impl Boot {
    /// A record the reaper could not read: reported, and kept as a child
    /// nobody can judge.
    fn unreadable(&mut self, line: String) {
        self.leftovers.push(Leftover::Unreadable(line.clone()));
        self.report.push(line);
    }
}

/// A child record a previous supervisor of this state directory left behind.
#[derive(Clone, Debug)]
pub enum Leftover {
    /// A §1 service's record (`stockctl.children.json`), with the service it
    /// names.
    Service(ServiceKind, stock_runtime::reaper::ChildRecord),
    /// The collector's or the Toss account reader's record.
    Aux(Child, CollectorRecord),
    /// A record that could not be read or validated, with why. Whatever it
    /// named cannot be judged.
    Unreadable(String),
}

/// What one look at a [`Leftover`] found ([`judge_leftover`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftoverState {
    /// No process is the recorded one any more: it exited, or its pid now
    /// belongs to a different process.
    Gone,
    /// Still the recorded process, and the boot reaper's own rule says REAP:
    /// lease expired, parent gone, owned. An orphan.
    Orphan,
    /// Still the recorded process, kept by that rule: its lease is still
    /// inside the TTL.
    Kept,
    /// Cannot be judged: the identity is unreadable or its query failed, the
    /// heartbeat is ahead of the clock, or the record itself is unreadable.
    Unknown,
}

/// The boot reaper's judgement of one leftover, at `now_ns`, without acting
/// on it: the same identity check (pid **and** start time) and the same rule
/// (`stock_runtime::reaper::decide` for a §1 child with `parent_alive =
/// false`, the lease TTL for the collector and the account reader). Nothing
/// is signalled here, ever — reaping stays the boot reaper's.
pub fn judge_leftover(leftover: &Leftover, now_ns: i64) -> LeftoverState {
    let (pid, start_time_ns) = match leftover {
        Leftover::Service(_, record) => (record.pid().get(), record.start_time_ns()),
        Leftover::Aux(_, record) => (record.pid, record.start_time_ns),
        Leftover::Unreadable(_) => return LeftoverState::Unknown,
    };
    match os::identity(pid) {
        Ok(Identity::Gone) => return LeftoverState::Gone,
        Ok(Identity::Alive {
            start_time_ns: live,
        }) if live != start_time_ns => {
            return LeftoverState::Gone;
        }
        Ok(Identity::Alive { .. }) => {}
        Ok(Identity::Opaque) | Err(_) => return LeftoverState::Unknown,
    }
    match leftover {
        Leftover::Service(owner, record) => {
            match stock_runtime::reaper::decide(record, *owner, false, now_ns, LEASE_TTL_NS) {
                Ok(decision) if decision.is_reap() => LeftoverState::Orphan,
                Ok(stock_runtime::reaper::ReapDecision::Keep(
                    stock_runtime::reaper::KeepReason::ClockIncident { .. },
                ))
                | Err(_) => LeftoverState::Unknown,
                Ok(_) => LeftoverState::Kept,
            }
        }
        Leftover::Aux(_, record) => {
            if record.heartbeat_ns > now_ns {
                LeftoverState::Unknown
            } else if now_ns.saturating_sub(record.heartbeat_ns) <= LEASE_TTL_NS {
                LeftoverState::Kept
            } else {
                LeftoverState::Orphan
            }
        }
        Leftover::Unreadable(_) => LeftoverState::Unknown,
    }
}

/// Reaps a collector (or the Toss account reader) a dead supervisor left
/// behind, by the reaper's own rule (`IMP-60` §11): parent gone — this runs
/// only after the recorded owner of the lock was proven gone — the heartbeat
/// older than the lease TTL, and the live pid still the exact recorded
/// process. A collector left running would keep a second websocket session
/// and a second lake writer next to the one the new supervisor starts; an
/// account reader left running would be a second writer of its store.
fn reap_aux(state_dir: &Path, child: Child, now_ns: i64, boot: &mut Boot) {
    let Some(path) = aux_record_path(state_dir, child) else {
        return;
    };
    let label = aux_label(child);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            boot.unreadable(format!("{label} record: {error}"));
            return;
        }
    };
    let record: CollectorRecord = match serde_json::from_slice(&bytes) {
        Ok(record) => record,
        Err(error) => {
            boot.unreadable(format!("{label} record: {error}"));
            return;
        }
    };
    let line = reap_aux_record(child, &record, now_ns);
    boot.leftovers.push(Leftover::Aux(child, record));
    boot.report.push(line);
}

/// How the report names a non-§1 child.
const fn aux_label(child: Child) -> &'static str {
    match child {
        Child::BrokerView => "broker view",
        Child::LiveExecd => "live execd",
        _ => "collector",
    }
}

/// [`reap_aux`]'s decision about one readable record.
fn reap_aux_record(child: Child, record: &CollectorRecord, now_ns: i64) -> String {
    let label = aux_label(child);
    let pid = record.pid;
    let identity = match os::identity(pid) {
        Ok(identity) => identity,
        Err(error) => return format!("{label} pid {pid}: process query: {error}"),
    };
    match identity {
        Identity::Gone => return format!("{label} pid {pid}: already gone"),
        // Unreadable identity is never proof of anything: keep.
        Identity::Opaque => {
            return format!("{label} pid {pid}: KEEP (identity unreadable)");
        }
        Identity::Alive { start_time_ns } if start_time_ns != record.start_time_ns => {
            return format!("{label} pid {pid}: KEEP (pid reused by another process)");
        }
        Identity::Alive { .. } => {}
    }
    let age = now_ns.saturating_sub(record.heartbeat_ns);
    if record.heartbeat_ns > now_ns {
        return format!("{label} pid {pid}: KEEP (heartbeat in the future: clock incident)");
    }
    if age <= LEASE_TTL_NS {
        return format!(
            "{label} pid {pid}: KEEP (heard from {}ms ago, inside the lease TTL)",
            age / 1_000_000
        );
    }
    match os::terminate(pid, record.start_time_ns) {
        Ok(true) => format!("{label} pid {pid}: REAP ({})", child.code()),
        Ok(false) => format!("{label} pid {pid}: vanished before the signal"),
        Err(error) => format!("{label} pid {pid}: terminate: {error}"),
    }
}

/// Temp file, sync, rename: a reader never sees a half-written record.
fn write_json<T: serde::Serialize + ?Sized>(path: &Path, value: &T) -> std::io::Result<()> {
    let staging = path.with_extension(format!("tmp-{}", std::process::id()));
    {
        let mut file = File::create(&staging)?;
        file.write_all(&serde_json::to_vec(value).map_err(std::io::Error::other)?)?;
        file.sync_all()?;
    }
    std::fs::rename(&staging, path)
}

/// Applies `stock_runtime::reaper`'s rule to every child a dead supervisor left.
///
/// Returns one line per child describing what was decided, including the
/// failures — a reaper that silently does nothing is indistinguishable from one
/// that silently kills the wrong process.
fn reap_orphans(state_dir: &Path, now_ns: i64, boot: &mut Boot) {
    let path = children_path(state_dir);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            boot.unreadable(format!("children record: {error}"));
            return;
        }
    };
    let wires: Vec<ChildRecordWire> = match serde_json::from_slice(&bytes) {
        Ok(wires) => wires,
        Err(error) => {
            boot.unreadable(format!("children record: {error}"));
            return;
        }
    };
    for wire in wires {
        let pid = wire.pid;
        let record = match stock_runtime::reaper::ChildRecord::try_from(wire) {
            Ok(record) => record,
            Err(error) => {
                boot.unreadable(format!("pid {pid}: invalid child record: {error}"));
                continue;
            }
        };
        let Some(owner) = MANAGED
            .iter()
            .copied()
            .find(|kind| *kind == record.owner_service())
        else {
            boot.report.push(format!(
                "pid {pid}: NOT_OWNED ({})",
                record.owner_service().code()
            ));
            continue;
        };
        boot.leftovers
            .push(Leftover::Service(owner, record.clone()));
        let report = &mut boot.report;
        let identity = match os::identity(pid) {
            Ok(identity) => identity,
            Err(error) => {
                report.push(format!("pid {pid}: process query: {error}"));
                continue;
            }
        };
        let Some(start_time_ns) = identity.start_time_ns() else {
            report.push(format!(
                "pid {pid}: no live process with a readable identity"
            ));
            continue;
        };
        let observed = match stock_runtime::reaper::Pid::new(pid) {
            Ok(observed) => observed,
            Err(error) => {
                report.push(format!("pid {pid}: {error}"));
                continue;
            }
        };
        // parent_alive = false: this path only runs after the recorded owner of
        // the lock was proven gone.
        match crate::service::may_reap(
            &record,
            owner,
            observed,
            start_time_ns,
            false,
            now_ns,
            LEASE_TTL_NS,
        ) {
            Ok(true) => match os::terminate(pid, start_time_ns) {
                Ok(true) => report.push(format!("pid {pid}: REAP ({})", owner.code())),
                Ok(false) => report.push(format!("pid {pid}: vanished before the signal")),
                Err(error) => report.push(format!("pid {pid}: terminate: {error}")),
            },
            Ok(false) => report.push(format!("pid {pid}: KEEP")),
            Err(error) => report.push(format!("pid {pid}: reaper: {error}")),
        }
    }
}
