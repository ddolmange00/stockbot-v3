//! Restart recovery.
//!
//! Recovery answers one question per directory entry: *can a reader ever reach
//! this?* `CURRENT` and the manifests are the only things that can make a
//! generation reachable, so:
//!
//! | on disk | manifest | vs CURRENT | action |
//! |---|---|---|---|
//! | `_tmp/*` | — | — | delete (a writer died mid encode) |
//! | `CURRENT.tmp`, `_manifests/*.json.tmp` | — | — | delete (staging residue / generation reservation) |
//! | `_quarantine/*` | — | — | **never touched** — reported, collected only by `gc` |
//! | `gen-n` | no | any | delete (orphan: nothing will ever name it) |
//! | `gen-n` | tombstoned | any | delete (gc renamed the manifest and died before the data) |
//! | `gen-n` | yes | `n > CURRENT` | delete data **and** manifest (crash between manifest rename and CURRENT rename) |
//! | `gen-n` | yes | `n < CURRENT` | keep — this is history, [`crate::compaction::gc`] decides |
//! | `gen-n` | any | `n == CURRENT` | never touched |
//!
//! **Recovery assumes no writer is running.** It deletes generation directories
//! that `CURRENT` cannot reach, and a writer three renames into a commit owns
//! exactly such a directory. That assumption is enforced, not hoped for: recovery
//! takes the same `_lock` every writer takes, and only breaks an existing one
//! past the explicit `stale_lock_after_ns` threshold — reporting the fact.
//!
//! Anything whose name this crate would not have written is reported in
//! `unknown_entries` and left alone. Deleting a file we do not recognise is how
//! a recovery routine turns a crash into data loss.

use std::path::Path;
use std::sync::OnceLock;

use crate::error::LakeError;
use crate::layout::{self, PartitionLock};

/// How long a `_lock`'s heartbeat may be silent before recovery may break it.
///
/// The writer beats once per row group ([`crate::commit::HEARTBEAT_ROWS`]) and
/// once per [`crate::layout::HEARTBEAT_BYTES`] of digest, so the gap between
/// beats is seconds. Thirty seconds is that bound with an order of magnitude of
/// headroom.
pub const DEFAULT_STALE_LOCK_NS: i64 = 30_000_000_000;

/// What [`recover`] removed, by category.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Committed generation after recovery (unchanged by it).
    pub current: Option<u64>,
    /// `_tmp/<writer>-<nonce>` directories removed.
    pub removed_temp_dirs: Vec<String>,
    /// Staging files removed (`CURRENT.tmp`, `gen-*.json.tmp`).
    pub removed_partial_files: Vec<String>,
    /// Generations removed because no manifest ever named them.
    pub removed_orphan_generations: Vec<u64>,
    /// Generations removed because their manifest was published but `CURRENT`
    /// never reached them.
    pub removed_uncommitted_generations: Vec<u64>,
    /// Generations removed because gc had already tombstoned their manifest.
    pub removed_tombstoned_generations: Vec<u64>,
    /// `_quarantine/*` directories present. Never removed here.
    pub quarantine_entries: Vec<String>,
    /// Lock body that was broken because it was older than the threshold.
    pub broken_lock: Option<String>,
    /// Why that lock could be broken: its recorded pid was `gone` or `reused`,
    /// or no probe could tell (`heartbeat_only`, `opaque`).
    pub broken_lock_reason: Option<&'static str>,
    /// Entries left untouched because this crate did not write their names.
    pub unknown_entries: Vec<String>,
}

impl RecoveryReport {
    /// True when recovery had nothing to remove.
    pub fn is_clean(&self) -> bool {
        self.removed_temp_dirs.is_empty()
            && self.removed_partial_files.is_empty()
            && self.removed_orphan_generations.is_empty()
            && self.removed_uncommitted_generations.is_empty()
            && self.removed_tombstoned_generations.is_empty()
            && self.broken_lock.is_none()
            && self.broken_lock_reason.is_none()
    }
}

/// What a liveness probe established about the pid a `_lock` records.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HolderLiveness {
    /// No process holds the pid: the writer is dead.
    Gone,
    /// A process holds the pid.
    Alive {
        /// Its creation time, Unix nanoseconds. Later than the lock's
        /// `acquired_at_ns` means the pid now belongs to a newer process.
        start_time_ns: i64,
    },
    /// The pid could not be inspected (access denied, unsupported platform).
    Opaque,
}

/// Reads a pid's liveness. A plain `fn`, so it can sit in the process-wide slot
/// [`install_liveness_probe`] fills.
pub type LivenessProbe = fn(u32) -> HolderLiveness;

static LIVENESS_PROBE: OnceLock<LivenessProbe> = OnceLock::new();

/// Installs this process's liveness probe, used by [`acquire_or_break`] (the
/// collector's commits and every gc lock). This crate cannot read a process
/// itself (`std` has no process handle), so the binary that can supplies it —
/// `stock-stream` through `stock-process`. Returns `false` when a probe was
/// installed already; the first one stays.
pub fn install_liveness_probe(probe: LivenessProbe) -> bool {
    LIVENESS_PROBE.set(probe).is_ok()
}

/// The probe [`install_liveness_probe`] installed, if any.
pub fn liveness_probe() -> Option<LivenessProbe> {
    LIVENESS_PROBE.get().copied()
}

/// Whether a lock whose heartbeat has been silent for `silent_ns` may be broken,
/// and why. `None` = it may not.
///
/// The heartbeat must be silent past `stale_after_ns` first: a live writer beats
/// between its steps, however long its commit runs. Then, with a probe, the pid
/// the lock records must be gone or reused (a process that started after the
/// lock was taken cannot be its writer); a recorded process that still runs is
/// never broken — a stalled writer is not a dead one. A probe that cannot see
/// the process (`Opaque`), a body with no pid, or no probe at all leaves the
/// heartbeat as the only signal.
fn breakable(
    body: &str,
    silent_ns: i64,
    stale_after_ns: i64,
    probe: Option<LivenessProbe>,
) -> Option<&'static str> {
    if silent_ns <= stale_after_ns {
        return None;
    }
    let Some(probe) = probe else {
        return Some("heartbeat_only");
    };
    let parsed: serde_json::Value = serde_json::from_str(body).ok()?;
    let Some(pid) = parsed
        .get("pid")
        .and_then(serde_json::Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
    else {
        return Some("heartbeat_only");
    };
    match probe(pid) {
        HolderLiveness::Gone => Some("gone"),
        HolderLiveness::Alive { start_time_ns } => parsed
            .get("acquired_at_ns")
            .and_then(serde_json::Value::as_i64)
            .is_some_and(|acquired| start_time_ns > acquired)
            .then_some("reused"),
        HolderLiveness::Opaque => Some("opaque"),
    }
}

/// Cleans one partition after a restart. Idempotent: running it twice on a clean
/// partition reports nothing both times.
///
/// `stale_lock_after_ns` is how long a `_lock`'s **heartbeat** may have been
/// silent before recovery may break it. A live writer refreshes its heartbeat
/// between steps, so recovery refuses with [`LakeError::PartitionLocked`] rather
/// than deleting the directory that writer is filling — however long the commit
/// has been running. The heartbeat is the only signal here; [`recover_with`]
/// also asks a liveness probe.
pub fn recover(
    root: &Path,
    dataset: &str,
    partition: &str,
    stale_lock_after_ns: i64,
) -> Result<RecoveryReport, LakeError> {
    recover_dir(
        &layout::partition_dir(root, dataset, partition)?,
        stale_lock_after_ns,
        None,
    )
}

/// [`recover`], breaking a silent lock only when `probe` says its recorded pid
/// is gone or reused, or cannot tell ([`HolderLiveness::Opaque`]).
pub fn recover_with(
    root: &Path,
    dataset: &str,
    partition: &str,
    stale_lock_after_ns: i64,
    probe: LivenessProbe,
) -> Result<RecoveryReport, LakeError> {
    recover_dir(
        &layout::partition_dir(root, dataset, partition)?,
        stale_lock_after_ns,
        Some(probe),
    )
}

/// Takes `partition_dir`'s lock for `writer_id`, breaking a dead writer's.
///
/// A lock still held after [`layout::LOCK_WAIT`] is judged by the
/// [`recover_with`] rule with the installed probe ([`install_liveness_probe`])
/// and the [`DEFAULT_STALE_LOCK_NS`] heartbeat bound: when its writer is gone it
/// is broken — the dead writer's half-written output removed — and taken again.
/// 2026-10-23: a collector killed mid-commit by a reboot left a `_lock` that
/// refused every restart until the restart budget was spent.
///
/// Without an installed probe this is [`PartitionLock::acquire`]: a process that
/// cannot read process liveness never breaks a lock here.
pub fn acquire_or_break(partition_dir: &Path, writer_id: &str) -> Result<PartitionLock, LakeError> {
    match liveness_probe() {
        Some(probe) => acquire_or_break_with(partition_dir, writer_id, probe),
        None => PartitionLock::acquire(partition_dir, writer_id, layout::LOCK_WAIT),
    }
}

/// [`acquire_or_break`] with an explicit probe.
pub fn acquire_or_break_with(
    partition_dir: &Path,
    writer_id: &str,
    probe: LivenessProbe,
) -> Result<PartitionLock, LakeError> {
    match PartitionLock::acquire(partition_dir, writer_id, layout::LOCK_WAIT) {
        Err(LakeError::PartitionLocked { .. }) => {
            recover_dir(partition_dir, DEFAULT_STALE_LOCK_NS, Some(probe))?;
            PartitionLock::acquire(partition_dir, writer_id, layout::LOCK_WAIT)
        }
        other => other,
    }
}

fn recover_dir(
    partition_dir: &Path,
    stale_lock_after_ns: i64,
    probe: Option<LivenessProbe>,
) -> Result<RecoveryReport, LakeError> {
    let partition_dir = partition_dir.to_path_buf();
    layout::create_dir_all(&partition_dir)?;

    let mut report = RecoveryReport::default();
    let mut broken: Option<PartitionLock> = None;
    if let Some(holder) = PartitionLock::holder(&partition_dir)? {
        // Staleness is measured against the *heartbeat*, never against how long
        // the lock has been held: a commit of a full trading day runs for
        // minutes, and breaking that lock would delete the generation directory
        // the writer is still filling. No readable heartbeat (missing field,
        // torn rewrite) is not evidence of death.
        let silent_ns = PartitionLock::heartbeat_ns(&partition_dir)?
            .map(|beat| layout::now_ns().map(|now| now.saturating_sub(beat)))
            .transpose()?;
        let verdict = silent_ns.and_then(|silent| {
            breakable(&holder, silent, stale_lock_after_ns, probe).map(|why| (silent, why))
        });
        let Some((silent_ns, reason)) = verdict else {
            return Err(LakeError::PartitionLocked {
                partition: partition_dir.display().to_string(),
                holder,
            });
        };
        // Breaking is a *replacement*, not a deletion: the new fence invalidates
        // the old holder even if it never learns it was broken, so a zombie that
        // resumes cannot heartbeat over us or delete our lock on its way out.
        broken = Some(PartitionLock::break_and_take(&partition_dir, "recover")?);
        eprintln!(
            "{}",
            serde_json::json!({
                "event": "LAKE_LOCK_BROKEN",
                "partition": partition_dir.display().to_string(),
                "holder": serde_json::from_str::<serde_json::Value>(&holder)
                    .unwrap_or_else(|_| serde_json::Value::String(holder.clone())),
                "heartbeat_age_ms": silent_ns / 1_000_000,
                "liveness": reason,
            })
        );
        report.broken_lock = Some(holder);
        report.broken_lock_reason = Some(reason);
    }
    let _lock = match broken {
        Some(lock) => lock,
        None => PartitionLock::acquire(&partition_dir, "recover", layout::LOCK_WAIT)?,
    };
    report.current = layout::read_current(&partition_dir)?;

    // 1. in-flight writer output
    let temp_root = partition_dir.join(layout::TEMP_DIR);
    for (name, is_dir) in layout::list_dir(&temp_root)? {
        let path = temp_root.join(&name);
        if is_dir {
            layout::remove_dir_all(&path)?;
        } else {
            layout::remove_file(&path)?;
        }
        report.removed_temp_dirs.push(name);
    }

    // 2. refused writers' output — reported, never deleted here
    for (name, _) in layout::list_dir(&partition_dir.join(layout::QUARANTINE_DIR))? {
        report.quarantine_entries.push(name);
    }

    // 3. staging residue (including unused generation reservations)
    let current_tmp = partition_dir.join(layout::CURRENT_TMP_FILE);
    if current_tmp.exists() {
        layout::remove_file(&current_tmp)?;
        report
            .removed_partial_files
            .push(layout::CURRENT_TMP_FILE.to_string());
    }
    let retired_tmp = partition_dir.join(layout::RETIRED_TMP_FILE);
    if retired_tmp.exists() {
        layout::remove_file(&retired_tmp)?;
        report
            .removed_partial_files
            .push(layout::RETIRED_TMP_FILE.to_string());
    }
    let lock_tmp = partition_dir.join(layout::LOCK_TMP_FILE);
    if lock_tmp.exists() {
        layout::remove_file(&lock_tmp)?;
        report
            .removed_partial_files
            .push(layout::LOCK_TMP_FILE.to_string());
    }
    let manifest_dir = partition_dir.join(layout::MANIFEST_DIR);
    let manifest_entries = layout::list_dir(&manifest_dir)?;
    for (name, _) in &manifest_entries {
        if name.ends_with(layout::TMP_SUFFIX) {
            layout::remove_file(&manifest_dir.join(name))?;
            report.removed_partial_files.push(name.clone());
        }
    }

    // 4. which generations have a published manifest, and which are tombstoned
    let mut manifested: Vec<u64> = Vec::new();
    let mut tombstoned: Vec<u64> = Vec::new();
    for (name, is_dir) in &manifest_entries {
        if *is_dir || name.ends_with(layout::TMP_SUFFIX) {
            continue;
        }
        if let Some(stem) = name.strip_suffix(layout::TOMBSTONE_SUFFIX) {
            match layout::parse_manifest_file(stem) {
                Some(generation) => tombstoned.push(generation),
                None => report
                    .unknown_entries
                    .push(format!("{}/{name}", layout::MANIFEST_DIR)),
            }
            continue;
        }
        match layout::parse_manifest_file(name) {
            Some(generation) => manifested.push(generation),
            None => report
                .unknown_entries
                .push(format!("{}/{name}", layout::MANIFEST_DIR)),
        }
    }

    // 5. generation directories
    for (name, is_dir) in layout::list_dir(&partition_dir)? {
        if matches!(
            name.as_str(),
            layout::MANIFEST_DIR
                | layout::TEMP_DIR
                | layout::QUARANTINE_DIR
                | layout::LOCK_FILE
                | layout::LOCK_TMP_FILE
                | layout::CURRENT_FILE
                | layout::RETIRED_FILE
        ) {
            continue;
        }
        let Some(generation) = layout::parse_generation_dir(&name) else {
            report.unknown_entries.push(name);
            continue;
        };
        if !is_dir {
            report.unknown_entries.push(name);
            continue;
        }
        if report.current == Some(generation) {
            continue;
        }

        let path = partition_dir.join(&name);
        if tombstoned.contains(&generation) {
            // gc renamed the manifest and died before deleting the data.
            layout::remove_dir_all(&path)?;
            report.removed_tombstoned_generations.push(generation);
            continue;
        }
        let has_manifest = manifested.contains(&generation);
        let beyond_current = report.current.is_none_or(|current| generation > current);

        if !has_manifest {
            layout::remove_dir_all(&path)?;
            report.removed_orphan_generations.push(generation);
        } else if beyond_current {
            layout::remove_dir_all(&path)?;
            layout::remove_file(&layout::manifest_path(&partition_dir, generation))?;
            report.removed_uncommitted_generations.push(generation);
        }
    }

    // 6. a manifest published for a generation beyond CURRENT whose data
    //    directory is already gone still has to go: it names files that do not
    //    exist, and a later reader following it would see a missing-file
    //    quarantine instead of a clean history.
    for generation in manifested {
        if report.current == Some(generation) {
            continue;
        }
        if report.current.is_none_or(|current| generation > current)
            && !layout::generation_dir(&partition_dir, generation).exists()
        {
            layout::remove_file(&layout::manifest_path(&partition_dir, generation))?;
            if !report.removed_uncommitted_generations.contains(&generation) {
                report.removed_uncommitted_generations.push(generation);
            }
        }
    }

    report.removed_orphan_generations.sort_unstable();
    report.removed_uncommitted_generations.sort_unstable();
    report.removed_tombstoned_generations.sort_unstable();
    Ok(report)
}
