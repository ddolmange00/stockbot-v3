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
    }
}

/// Cleans one partition after a restart. Idempotent: running it twice on a clean
/// partition reports nothing both times.
///
/// `stale_lock_after_ns` is how long a `_lock`'s **heartbeat** may have been
/// silent before recovery may break it. A live writer refreshes its heartbeat
/// between steps, so recovery refuses with [`LakeError::PartitionLocked`] rather
/// than deleting the directory that writer is filling — however long the commit
/// has been running.
pub fn recover(
    root: &Path,
    dataset: &str,
    partition: &str,
    stale_lock_after_ns: i64,
) -> Result<RecoveryReport, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    layout::create_dir_all(&partition_dir)?;

    let mut report = RecoveryReport::default();
    let mut broken: Option<PartitionLock> = None;
    if let Some(holder) = PartitionLock::holder(&partition_dir)? {
        // Staleness is measured against the *heartbeat*, never against how long
        // the lock has been held: a commit of a full trading day runs for
        // minutes, and breaking that lock would delete the generation directory
        // the writer is still filling.
        let stale = match PartitionLock::heartbeat_ns(&partition_dir)? {
            Some(beat) => layout::now_ns()? - beat > stale_lock_after_ns,
            // No readable heartbeat (missing field, torn rewrite) is not evidence
            // of death.
            None => false,
        };
        if !stale {
            return Err(LakeError::PartitionLocked { holder });
        }
        // Breaking is a *replacement*, not a deletion: the new fence invalidates
        // the old holder even if it never learns it was broken, so a zombie that
        // resumes cannot heartbeat over us or delete our lock on its way out.
        broken = Some(PartitionLock::break_and_take(&partition_dir, "recover")?);
        report.broken_lock = Some(holder);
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
