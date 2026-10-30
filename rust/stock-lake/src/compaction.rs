//! Compaction and garbage collection.
//!
//! `plan/impl/IMP-50-DATA.md` §7: *old generation + deltas -> new generation; 새
//! generation commit 전 old 삭제 금지; commit 후 grace period/tombstone 뒤 old
//! delete; retry 가 duplicate row 를 만들지 않게 primary key uniqueness 검증.*
//!
//! Determinism is the whole point. Two compactions of the same input must
//! produce byte-identical Parquet, otherwise "did compaction change anything?"
//! can only be answered by comparing rows, and a retry after a crash looks like
//! a data change. The resolution rule is therefore explicit
//! ([`TieBreak`]) rather than implied by row order, and the output row order is
//! fixed: **a key keeps the position of its first row.**

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use arrow::array::{RecordBatch, UInt32Array};
use arrow::compute::{concat_batches, take_record_batch};
use arrow::row::{RowConverter, Rows, SortField};
use stock_domain::lake::MIN_FILE_BYTES;

use crate::commit::{self, CommitRequest};
use crate::error::LakeError;
use crate::layout::{self, PartitionLock};
use crate::manifest::GenerationManifest;
use crate::reader::{self, Verify};

/// How compaction picks the surviving row when a key appears more than once.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TieBreak<'a> {
    /// The last row in input order wins.
    LastRow,
    /// The row with the greatest value in this column wins; equal values fall
    /// back to the last row in input order.
    ///
    /// This is what a bar revision needs: `bars` re-issues the same
    /// `instrument_id + ts_ns` as `revision + 1` when a late tick lands inside
    /// the grace window, and the effective bar is the highest revision — not
    /// whichever row the writer happened to append last.
    MaxColumn(&'a str),
}

/// Where compaction or gc is asked to stop, simulating a crash at that point.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaintenanceFailPoint {
    /// Run to completion.
    #[default]
    None,
    /// The compacted generation is committed and durable; the caller never got
    /// the report.
    AfterNewGenCommit,
    /// gc renamed a manifest to `.tombstone` and died before deleting its data.
    AfterTombstoneRename,
}

impl fmt::Display for MaintenanceFailPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            MaintenanceFailPoint::None => "None",
            MaintenanceFailPoint::AfterNewGenCommit => "AfterNewGenCommit",
            MaintenanceFailPoint::AfterTombstoneRename => "AfterTombstoneRename",
        })
    }
}

/// What [`compact`] produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompactionReport {
    /// Manifest of the generation compaction wrote.
    pub manifest: GenerationManifest,
    /// Rows read from the generation that was compacted.
    pub rows_in: u64,
    /// Rows written after duplicate keys collapsed.
    pub rows_out: u64,
    /// True when the compacted output is still under
    /// [`stock_domain::lake::MIN_FILE_BYTES`], i.e. this partition is a
    /// small-file offender that merging alone cannot fix — the caller has to
    /// widen the partition, not compact it again.
    pub below_min_file_bytes: bool,
}

/// What [`gc`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Generation `CURRENT` points at; never collected.
    pub current: Option<u64>,
    /// Generations whose data was deleted and whose manifest was tombstoned
    /// (and the tombstone removed after the data, by
    /// [`DeferredSweep::finish_removing_tombstones`]).
    pub collected: Vec<u64>,
    /// Generations still inside the grace window.
    pub retained_in_grace: Vec<u64>,
    /// Generations kept because the caller pinned them for replay.
    pub retained_pinned: Vec<u64>,
    /// Generations kept because the partition's price-basis lineage reads
    /// them: a migration generation and the one before it
    /// ([`crate::price_basis::lineage_generations`]). Grace and pins do not
    /// matter for these.
    pub retained_lineage: Vec<u64>,
    /// Generations ahead of `CURRENT`; recovery owns those, not gc.
    pub skipped_uncommitted: Vec<u64>,
    /// Generations whose manifest could not be read. Reported and stepped over
    /// so one bad file does not stop the sweep, never deleted blind.
    pub skipped_corrupt: Vec<u64>,
    /// `_quarantine/*` directories deleted (past `quarantine_grace_ns`).
    pub collected_quarantine: Vec<String>,
    /// `_quarantine/*` directories kept — inside the grace window, or with
    /// evidence this build could not date.
    pub retained_quarantine: Vec<String>,
}

/// Selection rules [`GcRequest`] does not carry, for [`gc_plan`]. The default
/// is exactly [`gc`]'s selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GcLimits {
    /// Also keep a superseded generation while the generation that replaced it
    /// is younger than this (by its `committed_at_ns`).
    ///
    /// [`GcRequest::grace_ns`] is measured from a generation's **own** commit.
    /// A partition that commits rarely and then twice in quick succession can
    /// therefore lose its previous generation the instant it is superseded —
    /// while a reader that resolved `CURRENT` a moment before still holds it.
    /// Measured from the supersession instead, the window a reader has is the
    /// whole of this value whatever the partition's commit cadence. `0` turns
    /// the rule off.
    pub superseded_grace_ns: i64,
}

/// Floor on [`GcRequest::grace_ns`], and its default.
///
/// A reader resolves `CURRENT`, then opens the files its manifest names. Between
/// those two steps the generation can be superseded, and gc is what decides
/// whether the files are still there. Sixty seconds is the window that read
/// has to complete in; a smaller grace would let gc delete a partition out from
/// under a reader that had already committed to it.
pub const DEFAULT_MIN_GRACE_NS: i64 = 60_000_000_000;

/// Everything [`gc`] needs.
#[derive(Debug, Clone, Copy)]
pub struct GcRequest<'a> {
    /// Lake root.
    pub root: &'a Path,
    /// Dataset directory.
    pub dataset: &'a str,
    /// Partition below the dataset.
    pub partition: &'a str,
    /// How long a superseded generation is kept after its commit. Must be at
    /// least `min_grace_ns`.
    pub grace_ns: i64,
    /// Reader-safety floor on `grace_ns`. Must be positive;
    /// [`DEFAULT_MIN_GRACE_NS`] unless the caller has measured its readers.
    /// Zero is refused — "delete immediately" is not a grace period.
    pub min_grace_ns: i64,
    /// How long a quarantined writer's output is kept.
    pub quarantine_grace_ns: i64,
    /// Clock the grace windows are measured against.
    pub now_ns: i64,
    /// Generations a replay still points at. Never collected, grace or not.
    pub pinned: &'a [u64],
}

/// Rewrites the current generation as a single deduplicated file and commits it
/// as the next generation.
///
/// The old generation is left on disk — [`gc`] removes it after its grace
/// window, never this function.
pub fn compact(
    root: &Path,
    dataset: &str,
    partition: &str,
    key_columns: &[&str],
    tie_break: TieBreak<'_>,
    writer_id: &str,
) -> Result<CompactionReport, LakeError> {
    compact_with(
        root,
        dataset,
        partition,
        key_columns,
        tie_break,
        writer_id,
        MaintenanceFailPoint::None,
    )
}

/// [`compact`] with a crash injected at `fail_point`.
pub fn compact_with(
    root: &Path,
    dataset: &str,
    partition: &str,
    key_columns: &[&str],
    tie_break: TieBreak<'_>,
    writer_id: &str,
    fail_point: MaintenanceFailPoint,
) -> Result<CompactionReport, LakeError> {
    if fail_point == MaintenanceFailPoint::AfterTombstoneRename {
        return Err(LakeError::InvalidArgument {
            field: "fail_point".to_string(),
            reason: "AfterTombstoneRename belongs to gc_with, not compact_with".to_string(),
        });
    }
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    // Held across read + dedupe + commit: compaction reads the generation it is
    // about to supersede, and a writer landing in between would be compacted
    // away.
    let lock = PartitionLock::acquire(&partition_dir, writer_id, layout::LOCK_WAIT)?;

    let current = layout::read_current(&partition_dir)?.ok_or_else(|| LakeError::NotCommitted {
        dataset: dataset.to_string(),
        partition: partition.to_string(),
    })?;
    let source = reader::read_manifest_at(root, dataset, partition, current)?;

    // Sha256 verification is mandatory here: compaction rewrites the partition,
    // so a file that silently failed to verify would be dropped permanently.
    let outcome = reader::read_partition(root, dataset, partition, Verify::Sha256)?;
    if !outcome.quarantined.is_empty() {
        return Err(LakeError::CompactionBlocked {
            generation: current,
            quarantined: outcome.quarantined,
        });
    }
    if outcome.batches.is_empty() {
        return Err(LakeError::EmptyCommit);
    }

    // Reading and de-duplicating a whole generation is the longest stretch in
    // this crate with no file being created; without a beat the lock would look
    // abandoned to a concurrent recovery.
    let rows_in = outcome.num_rows() as u64;
    lock.beat()?;
    let deduplicated = deduplicate(&outcome.batches, key_columns, tie_break)?;
    lock.beat()?;
    let source_revisions = source.source_revisions().to_vec();
    let request = CommitRequest {
        root,
        dataset,
        partition,
        batches: std::slice::from_ref(&deduplicated),
        schema_version: source.schema_version(),
        key_columns,
        expected_prev: current,
        writer_id,
        source_revisions: &source_revisions,
        heartbeat_rows: None,
    };
    let manifest = commit::commit_locked(&request, commit::FailPoint::None, &partition_dir, &lock)?;

    if fail_point == MaintenanceFailPoint::AfterNewGenCommit {
        return Err(LakeError::MaintenanceFailPointTriggered(
            MaintenanceFailPoint::AfterNewGenCommit,
        ));
    }

    Ok(CompactionReport {
        rows_in,
        rows_out: manifest.total_rows(),
        below_min_file_bytes: manifest.total_bytes() < MIN_FILE_BYTES,
        manifest,
    })
}

/// Collapses duplicate keys.
///
/// Row position comes from the key's first occurrence; the surviving values come
/// from [`TieBreak`]. The full input is never concatenated — each batch is
/// `take`n down to its winners first, so the only materialised copy is the
/// deduplicated result.
fn deduplicate(
    batches: &[RecordBatch],
    key_columns: &[&str],
    tie_break: TieBreak<'_>,
) -> Result<RecordBatch, LakeError> {
    let keys = commit::row_keys(batches, key_columns)?;
    let ranks = match tie_break {
        TieBreak::LastRow => None,
        TieBreak::MaxColumn(column) => Some(rank_column(batches, column)?),
    };

    // slot = output position (first occurrence order); chosen[slot] = the global
    // row index that currently wins that slot.
    let mut slot_of: HashMap<&str, usize> = HashMap::with_capacity(keys.len());
    let mut chosen: Vec<usize> = Vec::with_capacity(keys.len());
    for (index, key) in keys.iter().enumerate() {
        match slot_of.get(key.as_str()) {
            Some(&slot) => {
                let incumbent = chosen[slot];
                let wins = match &ranks {
                    None => true,
                    Some(ranks) => ranks.row(index) >= ranks.row(incumbent),
                };
                if wins {
                    chosen[slot] = index;
                }
            }
            None => {
                slot_of.insert(key.as_str(), chosen.len());
                chosen.push(index);
            }
        }
    }

    // Global index -> (batch, row in batch).
    let mut offsets = Vec::with_capacity(batches.len() + 1);
    let mut running = 0_usize;
    offsets.push(0_usize);
    for batch in batches {
        running += batch.num_rows();
        offsets.push(running);
    }

    // (row within its batch, output slot) for every winner, grouped by batch.
    let mut per_batch: Vec<Vec<(u32, u32)>> = vec![Vec::new(); batches.len()];
    for (slot, &global) in chosen.iter().enumerate() {
        let batch_index = offsets.partition_point(|start| *start <= global) - 1;
        let local = global - offsets[batch_index];
        per_batch[batch_index].push((index_u32(local, keys.len())?, index_u32(slot, keys.len())?));
    }

    let mut taken = Vec::with_capacity(batches.len());
    let mut emitted_slots: Vec<u32> = Vec::with_capacity(chosen.len());
    for (batch, entries) in batches.iter().zip(per_batch.iter()) {
        if entries.is_empty() {
            continue;
        }
        let indices =
            UInt32Array::from(entries.iter().map(|(local, _)| *local).collect::<Vec<_>>());
        taken.push(take_record_batch(batch, &indices)?);
        emitted_slots.extend(entries.iter().map(|(_, slot)| *slot));
    }

    let schema = batches[0].schema();
    let merged = concat_batches(&schema, &taken)?;

    // Restore first-occurrence order: `emitted_slots[i]` is the output slot of
    // merged row `i`, so sorting positions by slot is the permutation to take.
    let mut permutation: Vec<u32> = (0..merged.num_rows() as u32).collect();
    permutation.sort_by_key(|position| emitted_slots[*position as usize]);
    Ok(take_record_batch(&merged, &UInt32Array::from(permutation))?)
}

/// Type-aware comparable encoding of one column across every batch, so
/// `MaxColumn` orders `UInt32` numerically rather than lexicographically.
fn rank_column(batches: &[RecordBatch], column: &str) -> Result<Rows, LakeError> {
    let field = batches[0]
        .schema()
        .field_with_name(column)
        .map_err(|_| LakeError::UnknownKeyColumn {
            column: column.to_string(),
        })?
        .clone();
    let converter = RowConverter::new(vec![SortField::new(field.data_type().clone())])?;
    let mut rows = converter.empty_rows(0, 0);
    for batch in batches {
        let array = batch
            .column_by_name(column)
            .ok_or_else(|| LakeError::UnknownKeyColumn {
                column: column.to_string(),
            })?;
        converter.append(&mut rows, std::slice::from_ref(array))?;
    }
    Ok(rows)
}

fn index_u32(value: usize, total: usize) -> Result<u32, LakeError> {
    u32::try_from(value).map_err(|_| LakeError::InvalidArgument {
        field: "batches".to_string(),
        reason: format!("partition has {total} rows; arrow take indices are u32"),
    })
}

/// Deletes generations that nothing can reach any more.
///
/// A generation is collected only when all five hold: it is not `CURRENT`, it is
/// older than `CURRENT`, its `committed_at_ns + grace_ns` is in the past, it is
/// not in `pinned`, and the price-basis lineage does not read it (it is neither
/// a migration generation nor the generation just before one —
/// [`crate::price_basis::lineage_generations`]; without them a migrated
/// history's rows could no longer be told from raw prints). The manifest is
/// renamed to `.json.tombstone` **before** the data is deleted, so a crash in
/// the middle leaves a manifest that no reader follows rather than a manifest
/// pointing at deleted files.
pub fn gc(request: &GcRequest<'_>) -> Result<GcReport, LakeError> {
    gc_with(request, MaintenanceFailPoint::None)
}

/// [`gc`] with a crash injected at `fail_point`.
pub fn gc_with(
    request: &GcRequest<'_>,
    fail_point: MaintenanceFailPoint,
) -> Result<GcReport, LakeError> {
    if fail_point == MaintenanceFailPoint::AfterNewGenCommit {
        return Err(LakeError::InvalidArgument {
            field: "fail_point".to_string(),
            reason: "AfterNewGenCommit belongs to compact_with, not gc_with".to_string(),
        });
    }
    validate_grace(request)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
    let (mut report, tombstoned) =
        tombstone_unreachable(request, &partition_dir, &lock, fail_point)?;
    remove_tombstoned(&partition_dir, &lock, &tombstoned, false, &mut report)?;
    collect_quarantine(
        &partition_dir,
        request.quarantine_grace_ns,
        request.now_ns,
        &lock,
        &mut report,
    )?;
    Ok(report)
}

/// The data deletion [`gc_deferred`] leaves for after its caller's lock.
///
/// Holds no partition lock between the two phases; [`DeferredSweep::finish`]
/// takes it again.
#[derive(Debug)]
#[must_use = "a tombstoned generation's data stays on disk until finish() or recover() removes it"]
pub struct DeferredSweep {
    partition_dir: PathBuf,
    tombstoned: Vec<u64>,
    quarantine_grace_ns: i64,
    now_ns: i64,
    report: GcReport,
    /// The retired generation, for a sweep of a retired partition
    /// ([`tombstone_retired_planned`]): it may go too, and `CURRENT` with the
    /// last generation.
    retired: Option<u64>,
}

impl DeferredSweep {
    /// Generations whose manifests this pass tombstoned. No reader can reach
    /// them any more; their data is what [`DeferredSweep::finish`] removes.
    pub fn tombstoned(&self) -> &[u64] {
        &self.tombstoned
    }

    /// The partition directory this sweep belongs to.
    pub fn partition_dir(&self) -> &Path {
        &self.partition_dir
    }

    /// The report so far: every retention verdict, `collected` still empty.
    pub fn report(&self) -> &GcReport {
        &self.report
    }

    /// Deletes the tombstoned generations' data and the expired quarantine,
    /// under the partition lock, and returns the finished report.
    ///
    /// A generation is removed only while its manifest is still a tombstone
    /// and it is still behind `CURRENT`; anything else found in between is
    /// left alone. A failure here deletes nothing further and leaves the rest
    /// to [`crate::recover`], which removes tombstoned data.
    ///
    /// A retired partition's sweep ([`tombstone_retired_planned`]) may also
    /// remove the retired generation `CURRENT` names, while `CURRENT` still
    /// names it; and once no generation of the partition is left — no live
    /// manifest, no `gen-*` directory — it removes `CURRENT` too (a pinned
    /// generation kept behind keeps `CURRENT`, so [`crate::recover`] never reads
    /// it as uncommitted). The `RETIRED` marker and the tombstones stay.
    ///
    /// # Errors
    /// Lock acquisition and filesystem failures.
    pub fn finish(self) -> Result<GcReport, LakeError> {
        self.finish_with(false)
    }

    /// [`DeferredSweep::finish`], and each collected generation's tombstone
    /// removed right after its data, under the same lock hold — so a
    /// tombstone exists only between the rename and the data deletion, the
    /// one stretch [`crate::recover`] reads it for.
    ///
    /// Nothing reads a tombstone whose `gen-<n>/` is gone
    /// ([`plan_tombstone_purge`]): readers follow `CURRENT`, commit numbers
    /// from `CURRENT + 1`, the price-basis lineage reads live manifests only,
    /// and recover deletes a `gen-<n>/` with no live manifest whether or not a
    /// tombstone names it (an orphan). A crash between the data deletion and
    /// the tombstone's removal leaves a tombstone with no data, which
    /// [`purge_tombstones`] removes.
    ///
    /// For a writer whose partitions take a commit every few seconds: a
    /// tombstone kept per collected generation is one standing file per
    /// commit (2026-10-30: 5,490 in one `quotes` bucket of one US session).
    ///
    /// # Errors
    /// As [`DeferredSweep::finish`].
    pub fn finish_removing_tombstones(self) -> Result<GcReport, LakeError> {
        self.finish_with(true)
    }

    fn finish_with(self, remove_tombstones: bool) -> Result<GcReport, LakeError> {
        let DeferredSweep {
            partition_dir,
            tombstoned,
            quarantine_grace_ns,
            now_ns,
            mut report,
            retired,
        } = self;
        let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
        let current = layout::read_current(&partition_dir)?;
        let still_tombstoned: Vec<u64> = tombstoned
            .into_iter()
            .filter(|generation| {
                let reachable_rule = match retired {
                    Some(retired) => *generation <= retired && current.is_none_or(|c| c == retired),
                    None => current.is_some_and(|current| *generation < current),
                };
                reachable_rule
                    && !layout::manifest_path(&partition_dir, *generation).exists()
                    && layout::tombstone_path(&partition_dir, *generation).exists()
            })
            .collect();
        remove_tombstoned(
            &partition_dir,
            &lock,
            &still_tombstoned,
            remove_tombstones,
            &mut report,
        )?;
        if let Some(retired) = retired
            && current == Some(retired)
            && no_generation_left(&partition_dir)?
        {
            lock.verify()?;
            layout::remove_file(&layout::current_path(&partition_dir))?;
        }
        collect_quarantine(
            &partition_dir,
            quarantine_grace_ns,
            now_ns,
            &lock,
            &mut report,
        )?;
        Ok(report)
    }
}

/// [`gc`] split at the only point a crash is already safe: the manifests of
/// every collectible generation are tombstoned (fast renames — no reader can
/// reach them afterwards), and the data deletion, the slow part, is returned
/// as a [`DeferredSweep`] to run later.
///
/// This exists for a caller that must decide *under another lock*: the pin
/// authority's `runtime.sqlite` write lock is held for the decision and the
/// renames, and released before any directory is deleted, so a large or
/// stalled deletion never makes the runtime's own writes wait
/// (GPT-AUTO-CHECK 0065-A P1-2). The selection rules are exactly [`gc`]'s.
///
/// # Errors
/// As [`gc`].
pub fn gc_deferred(request: &GcRequest<'_>) -> Result<DeferredSweep, LakeError> {
    validate_grace(request)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
    let (report, tombstoned) =
        tombstone_unreachable(request, &partition_dir, &lock, MaintenanceFailPoint::None)?;
    drop(lock);
    Ok(DeferredSweep {
        partition_dir,
        tombstoned,
        quarantine_grace_ns: request.quarantine_grace_ns,
        now_ns: request.now_ns,
        report,
        retired: None,
    })
}

/// What [`gc`] would select under [`GcLimits`], **without touching the
/// partition**: no lock is taken, nothing is renamed or deleted.
///
/// `collected` lists the generations that would be tombstoned and removed,
/// `collected_quarantine` the quarantine directories that would go; every
/// retention list is filled exactly as gc fills it — the selection is gc's
/// own, so a plan and an apply of it on an unchanged partition name the same
/// generations. Generations superseded less than
/// [`GcLimits::superseded_grace_ns`] ago are reported in `retained_in_grace`.
///
/// Without the lock a writer may commit while the plan is being made; the
/// plan is then of the partition as it was when `CURRENT` was read, which only
/// ever under-collects: a later commit makes nothing that was collectible
/// reachable again ([`tombstone_planned`]).
///
/// # Errors
/// As [`gc`], minus lock acquisition.
pub fn gc_plan(request: &GcRequest<'_>, limits: GcLimits) -> Result<GcReport, LakeError> {
    validate_grace(request)?;
    validate_limits(limits)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let (mut report, collectible) = select_unreachable(request, limits, &partition_dir)?;
    report.collected = collectible
        .into_iter()
        .map(|(generation, _)| generation)
        .collect();
    for (name, expired) in
        quarantine_verdicts(&partition_dir, request.quarantine_grace_ns, request.now_ns)?
    {
        if expired {
            report.collected_quarantine.push(name);
        } else {
            report.retained_quarantine.push(name);
        }
    }
    Ok(report)
}

/// Tombstones `planned` — generations a [`gc_plan`] of this partition selected
/// — under the partition lock, and returns their deletion as a
/// [`DeferredSweep`].
///
/// The selection, the slow part (every manifest of the partition is read),
/// ran without the lock; this call holds it for the renames only, so a
/// streaming writer waiting on the lock ([`crate::layout::LOCK_WAIT`]) waits
/// for at most `planned.len()` renames. A caller with thousands of planned
/// generations passes them in chunks.
///
/// Applying a plan later is safe because nothing makes a planned generation
/// reachable again: it stays behind `CURRENT` (which only moves forward), its
/// grace only runs further out, and a later migration commit adds lineage at
/// the old `CURRENT` and above, never below. What can change is re-checked
/// here, at the rename:
///
/// * a generation in `request.pinned` is kept (`retained_pinned`) — the pins
///   of *this* call are the ones that count, so a caller that reads them
///   under the pin authority's lock right before calling is current;
/// * a generation that is not behind `CURRENT`, or whose manifest is gone
///   (another gc tombstoned it meanwhile), is left alone.
///
/// `request.grace_ns` is validated as in [`gc`]; the grace itself was the
/// plan's to apply.
///
/// # Errors
/// Lock acquisition and filesystem failures, as [`gc`].
pub fn tombstone_planned(
    request: &GcRequest<'_>,
    planned: &[u64],
) -> Result<DeferredSweep, LakeError> {
    validate_grace(request)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
    let current = layout::read_current(&partition_dir)?;
    let mut report = GcReport {
        current,
        ..GcReport::default()
    };
    let mut ordered = planned.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    let mut tombstoned = Vec::with_capacity(ordered.len());
    for generation in ordered {
        if current.is_none_or(|current| generation >= current) {
            continue;
        }
        if request.pinned.contains(&generation) {
            report.retained_pinned.push(generation);
            continue;
        }
        let manifest_path = layout::manifest_path(&partition_dir, generation);
        if !manifest_path.exists() {
            continue;
        }
        lock.verify()?;
        layout::rename(
            &manifest_path,
            &layout::tombstone_path(&partition_dir, generation),
        )?;
        tombstoned.push(generation);
    }
    drop(lock);
    Ok(DeferredSweep {
        partition_dir,
        tombstoned,
        quarantine_grace_ns: request.quarantine_grace_ns,
        now_ns: request.now_ns,
        report,
        retired: None,
    })
}

// ── retired partitions ─────────────────────────────────────────────────────────

/// [`gc`] of a retired partition ([`crate::retire`]): every generation may go,
/// the retired one `CURRENT` names included, and `CURRENT` with the last of
/// them ([`DeferredSweep::finish`]). The rules, each checked per generation:
///
/// * `CURRENT` must still name the marker's `retired_generation` — a commit
///   after the retirement (which the lake refuses, so it means something wrote
///   around it) stops the sweep with [`LakeError::GenerationConflict`] before
///   anything is touched;
/// * a generation in `request.pinned` is kept (`retained_pinned`);
/// * the price-basis lineage is kept, and an unreadable manifest is stepped
///   over, as in [`gc`];
/// * grace: the retired generation's runs from the marker's `retired_at_ns`
///   (a reader may have resolved `CURRENT` just before the marker), an older
///   one's from its own commit.
///
/// Which generations a pin authority holds is the caller's to say, as for
/// [`gc`]; a caller whose authority has no entry for the partition decides
/// whether that may count as no pins (it may for a retired partition only —
/// lead 6e 2026-10-15).
///
/// # Errors
///
/// [`LakeError::InvalidArgument`] for a partition that is not retired; the
/// conflict above; lock and filesystem failures.
pub fn gc_retired(request: &GcRequest<'_>) -> Result<GcReport, LakeError> {
    validate_grace(request)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
    let marker = retired_marker(request, &partition_dir)?;
    let (report, collectible) = select_retired(request, &partition_dir, &marker)?;
    let mut tombstoned = Vec::with_capacity(collectible.len());
    for (generation, manifest_path) in collectible {
        lock.verify()?;
        layout::rename(
            &manifest_path,
            &layout::tombstone_path(&partition_dir, generation),
        )?;
        tombstoned.push(generation);
    }
    drop(lock);
    DeferredSweep {
        partition_dir,
        tombstoned,
        quarantine_grace_ns: request.quarantine_grace_ns,
        now_ns: request.now_ns,
        report,
        retired: Some(marker.retired_generation),
    }
    .finish()
}

/// What [`gc_retired`] would collect, without touching the partition (no lock;
/// a plan of a partition that has not moved since names what an apply names).
///
/// # Errors
/// As [`gc_retired`], minus the lock.
pub fn gc_retired_plan(request: &GcRequest<'_>) -> Result<GcReport, LakeError> {
    validate_grace(request)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let marker = retired_marker(request, &partition_dir)?;
    let (mut report, collectible) = select_retired(request, &partition_dir, &marker)?;
    report.collected = collectible
        .into_iter()
        .map(|(generation, _)| generation)
        .collect();
    for (name, expired) in
        quarantine_verdicts(&partition_dir, request.quarantine_grace_ns, request.now_ns)?
    {
        if expired {
            report.collected_quarantine.push(name);
        } else {
            report.retained_quarantine.push(name);
        }
    }
    Ok(report)
}

/// [`tombstone_planned`] for a retired partition: tombstones `planned` — a
/// [`gc_retired_plan`]'s selection — under the partition lock, re-checking the
/// marker, `CURRENT` (still the retired generation, else the conflict) and
/// `request.pinned`, and returns the deletion as a [`DeferredSweep`] whose
/// [`DeferredSweep::finish`] may remove the retired generation and `CURRENT`.
///
/// # Errors
/// As [`gc_retired`].
pub fn tombstone_retired_planned(
    request: &GcRequest<'_>,
    planned: &[u64],
) -> Result<DeferredSweep, LakeError> {
    validate_grace(request)?;
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
    let marker = retired_marker(request, &partition_dir)?;
    let current = retired_current(&partition_dir, &marker)?;
    let mut report = GcReport {
        current,
        ..GcReport::default()
    };
    let mut ordered = planned.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    let mut tombstoned = Vec::with_capacity(ordered.len());
    for generation in ordered {
        if generation > marker.retired_generation {
            continue;
        }
        if request.pinned.contains(&generation) {
            report.retained_pinned.push(generation);
            continue;
        }
        let manifest_path = layout::manifest_path(&partition_dir, generation);
        if !manifest_path.exists() {
            continue;
        }
        lock.verify()?;
        layout::rename(
            &manifest_path,
            &layout::tombstone_path(&partition_dir, generation),
        )?;
        tombstoned.push(generation);
    }
    drop(lock);
    Ok(DeferredSweep {
        partition_dir,
        tombstoned,
        quarantine_grace_ns: request.quarantine_grace_ns,
        now_ns: request.now_ns,
        report,
        retired: Some(marker.retired_generation),
    })
}

fn retired_marker(
    request: &GcRequest<'_>,
    partition_dir: &Path,
) -> Result<crate::retire::RetiredMarker, LakeError> {
    crate::retire::read_marker(partition_dir)?.ok_or_else(|| LakeError::InvalidArgument {
        field: "partition".to_string(),
        reason: format!(
            "{}/{} is not retired — the retired gc collects retired partitions only",
            request.dataset, request.partition
        ),
    })
}

/// `CURRENT` of a retired partition: the marker's generation, or none once the
/// sweep finished. Anything else is a commit after the retirement.
fn retired_current(
    partition_dir: &Path,
    marker: &crate::retire::RetiredMarker,
) -> Result<Option<u64>, LakeError> {
    let current = layout::read_current(partition_dir)?;
    match current {
        Some(current) if current != marker.retired_generation => {
            Err(LakeError::GenerationConflict {
                expected: marker.retired_generation,
                found: Some(current),
                quarantined: None,
                single_writer_violation: true,
            })
        }
        _ => Ok(current),
    }
}

/// The selection of [`gc_retired`] (its doc), with no mutation.
fn select_retired(
    request: &GcRequest<'_>,
    partition_dir: &Path,
    marker: &crate::retire::RetiredMarker,
) -> Result<(GcReport, Vec<(u64, PathBuf)>), LakeError> {
    let current = retired_current(partition_dir, marker)?;
    let mut report = GcReport {
        current,
        ..GcReport::default()
    };
    let manifest_dir = partition_dir.join(layout::MANIFEST_DIR);
    let mut generations: Vec<u64> = layout::list_dir(&manifest_dir)?
        .into_iter()
        .filter(|(name, is_dir)| !is_dir && !name.ends_with(layout::TOMBSTONE_SUFFIX))
        .filter_map(|(name, _)| layout::parse_manifest_file(&name))
        .collect();
    generations.sort_unstable();
    let mut manifests: BTreeMap<u64, Option<GenerationManifest>> = BTreeMap::new();
    for &generation in &generations {
        if generation <= marker.retired_generation {
            let manifest_path = layout::manifest_path(partition_dir, generation);
            manifests.insert(
                generation,
                crate::manifest::read_manifest(&manifest_path).ok(),
            );
        }
    }
    let lineage = crate::price_basis::lineage_generations(
        &manifests
            .iter()
            .map(|(generation, manifest)| {
                (
                    *generation,
                    manifest.as_ref().map(|m| m.source_revisions().to_vec()),
                )
            })
            .collect(),
    );
    let mut collectible = Vec::new();
    for generation in generations {
        if generation > marker.retired_generation {
            report.skipped_uncommitted.push(generation);
            continue;
        }
        if request.pinned.contains(&generation) {
            report.retained_pinned.push(generation);
            continue;
        }
        if lineage.contains(&generation) {
            report.retained_lineage.push(generation);
            continue;
        }
        let Some(manifest) = manifests.get(&generation).and_then(Option::as_ref) else {
            report.skipped_corrupt.push(generation);
            continue;
        };
        let since = if generation == marker.retired_generation {
            marker.retired_at_ns
        } else {
            manifest.committed_at_ns()
        };
        if since.saturating_add(request.grace_ns) >= request.now_ns {
            report.retained_in_grace.push(generation);
            continue;
        }
        collectible.push((generation, layout::manifest_path(partition_dir, generation)));
    }
    Ok((report, collectible))
}

/// No live manifest and no generation directory left in the partition.
fn no_generation_left(partition_dir: &Path) -> Result<bool, LakeError> {
    let live_manifest = layout::list_dir(&partition_dir.join(layout::MANIFEST_DIR))?
        .into_iter()
        .any(|(name, is_dir)| {
            !is_dir
                && !name.ends_with(layout::TOMBSTONE_SUFFIX)
                && layout::parse_manifest_file(&name).is_some()
        });
    let generation_dir = layout::list_dir(partition_dir)?
        .into_iter()
        .any(|(name, is_dir)| is_dir && layout::parse_generation_dir(&name).is_some());
    Ok(!live_manifest && !generation_dir)
}

/// Tombstones of a partition a purge would remove, and why the rest stay.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TombstonePlan {
    /// Generations whose tombstone may go: behind `CURRENT`, data directory
    /// gone, no live manifest beside it, older than the purge age.
    pub purgeable: Vec<u64>,
    /// Bytes of those tombstone files.
    pub bytes: u64,
    /// Tombstones whose `gen-<n>/` is still on disk — the case
    /// [`crate::recover`] reads a tombstone for (gc renamed the manifest and
    /// died before the data went). Never purged.
    pub kept_with_data: Vec<u64>,
    /// Tombstones younger than the purge age, or whose age cannot be read.
    pub kept_young: Vec<u64>,
}

/// Which tombstones of a partition [`purge_tombstones`] may remove, without
/// touching the partition.
///
/// A tombstone (`_manifests/gen-<n>.json.tombstone`) is read by exactly one
/// thing: [`crate::recover`], to delete `gen-<n>/` when gc renamed the manifest
/// and died before the data went. No reader follows it (readers resolve
/// `CURRENT`), commit never reuses a number behind `CURRENT`, and the
/// price-basis lineage reads only live manifests (a collected generation is a
/// missing manifest there, tombstone or not). Once `gen-<n>/` is gone the file
/// is a record and nothing else.
///
/// `min_age_ns` keeps that record for a while: a tombstone is purgeable only
/// when its file's modification time (the manifest's write, i.e. the
/// generation's commit — a rename keeps it) is at least that far behind
/// `now_ns`. An age that cannot be read keeps the tombstone. `0` purges every
/// tombstone whose data is gone.
///
/// The plan is two directory listings, `_manifests/` and the partition, and
/// no lookup per tombstone: a streaming partition's day is thousands of
/// tombstones, and a lookup opens each one — on Windows a file object, an
/// NTFS FCB and a filter stream context per file, the kernel pool a purge
/// exists to relieve (2026-10-30). A listing carries each entry's size and
/// write time without opening it.
///
/// # Errors
/// Layout and filesystem failures.
pub fn plan_tombstone_purge(
    root: &Path,
    dataset: &str,
    partition: &str,
    min_age_ns: i64,
    now_ns: i64,
) -> Result<TombstonePlan, LakeError> {
    if min_age_ns < 0 {
        return Err(LakeError::InvalidArgument {
            field: "min_age_ns".to_string(),
            reason: "must not be negative".to_string(),
        });
    }
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    let current = layout::read_current(&partition_dir)?;
    let mut plan = TombstonePlan::default();
    let mut live: BTreeSet<u64> = BTreeSet::new();
    let mut tombstones: Vec<(u64, Option<i64>, u64)> = Vec::new();
    for entry in list_files(&partition_dir.join(layout::MANIFEST_DIR))? {
        if let Some(generation) = entry
            .name
            .strip_suffix(layout::TOMBSTONE_SUFFIX)
            .and_then(layout::parse_manifest_file)
        {
            tombstones.push((generation, entry.written_ns, entry.bytes));
        } else if let Some(generation) = layout::parse_manifest_file(&entry.name) {
            live.insert(generation);
        }
    }
    let with_data: BTreeSet<u64> = layout::list_dir(&partition_dir)?
        .into_iter()
        .filter(|(_, is_dir)| *is_dir)
        .filter_map(|(name, _)| layout::parse_generation_dir(&name))
        .collect();
    for (generation, written_ns, bytes) in tombstones {
        if current.is_none_or(|current| generation >= current) || live.contains(&generation) {
            continue;
        }
        if with_data.contains(&generation) {
            plan.kept_with_data.push(generation);
            continue;
        }
        match written_ns {
            Some(at) if at.saturating_add(min_age_ns) <= now_ns => {
                plan.bytes += bytes;
                plan.purgeable.push(generation);
            }
            _ => plan.kept_young.push(generation),
        }
    }
    plan.purgeable.sort_unstable();
    plan.kept_with_data.sort_unstable();
    plan.kept_young.sort_unstable();
    Ok(plan)
}

/// One file of a directory listing, with what the listing itself says of it.
struct ListedFile {
    name: String,
    /// Last write, Unix ns; `None` when the listing cannot say.
    written_ns: Option<i64>,
    bytes: u64,
}

/// The files (not directories) of `dir` with their size and write time, from
/// the listing alone (`DirEntry::metadata`: on Windows the directory's own
/// record, no open), or nothing when `dir` does not exist. A non-UTF-8 name
/// is an error, as in [`layout::list_dir`]; metadata that cannot be read
/// (an entry removed since the listing) is no age and no size.
fn list_files(dir: &Path) -> Result<Vec<ListedFile>, LakeError> {
    let iter = match std::fs::read_dir(dir) {
        Ok(iter) => iter,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(LakeError::io(dir, err)),
    };
    let mut out = Vec::new();
    for entry in iter {
        let entry = entry.map_err(|err| LakeError::io(dir, err))?;
        let is_dir = entry
            .file_type()
            .map_err(|err| LakeError::io(&entry.path(), err))?
            .is_dir();
        if is_dir {
            continue;
        }
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| LakeError::NonUtf8Name {
                path: dir.display().to_string(),
            })?;
        let meta = entry.metadata().ok();
        let written_ns = meta
            .as_ref()
            .and_then(|meta| meta.modified().ok())
            .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|since| i64::try_from(since.as_nanos()).ok());
        out.push(ListedFile {
            name,
            written_ns,
            bytes: meta.map_or(0, |meta| meta.len()),
        });
    }
    Ok(out)
}

/// Removes the tombstones of `planned` (from [`plan_tombstone_purge`]) under
/// the partition lock, re-checking each at the removal: still behind
/// `CURRENT`, data directory still gone, no live manifest. Returns the
/// generations whose tombstone was removed. A caller with thousands passes
/// them in chunks, as for [`tombstone_planned`].
///
/// # Errors
/// Lock acquisition and filesystem failures.
pub fn purge_tombstones(
    root: &Path,
    dataset: &str,
    partition: &str,
    planned: &[u64],
) -> Result<Vec<u64>, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, "gc")?;
    let current = layout::read_current(&partition_dir)?;
    let mut purged = Vec::with_capacity(planned.len());
    for &generation in planned {
        let tombstone = layout::tombstone_path(&partition_dir, generation);
        if current.is_none_or(|current| generation >= current)
            || !tombstone.exists()
            || layout::manifest_path(&partition_dir, generation).exists()
            || layout::generation_dir(&partition_dir, generation).exists()
        {
            continue;
        }
        lock.verify()?;
        layout::remove_file(&tombstone)?;
        purged.push(generation);
    }
    Ok(purged)
}

fn validate_limits(limits: GcLimits) -> Result<(), LakeError> {
    if limits.superseded_grace_ns < 0 {
        return Err(LakeError::InvalidArgument {
            field: "superseded_grace_ns".to_string(),
            reason: "must not be negative".to_string(),
        });
    }
    Ok(())
}

/// The grace floor both entry points refuse before touching the partition.
fn validate_grace(request: &GcRequest<'_>) -> Result<(), LakeError> {
    if request.min_grace_ns <= 0 {
        return Err(LakeError::InvalidArgument {
            field: "min_grace_ns".to_string(),
            reason: format!(
                "must be positive (suggested {DEFAULT_MIN_GRACE_NS} ns); a zero floor lets gc                  delete files a reader has already resolved"
            ),
        });
    }
    if request.grace_ns < request.min_grace_ns {
        return Err(LakeError::InvalidArgument {
            field: "grace_ns".to_string(),
            reason: format!(
                "{} ns is below the reader-safety floor of {} ns",
                request.grace_ns, request.min_grace_ns
            ),
        });
    }
    Ok(())
}

/// Tombstones every collectible generation's manifest. Returns the report
/// (retention verdicts; `collected` still empty) and the tombstoned
/// generations, ascending.
fn tombstone_unreachable(
    request: &GcRequest<'_>,
    partition_dir: &Path,
    lock: &PartitionLock,
    fail_point: MaintenanceFailPoint,
) -> Result<(GcReport, Vec<u64>), LakeError> {
    let (report, collectible) = select_unreachable(request, GcLimits::default(), partition_dir)?;
    let mut tombstoned = Vec::with_capacity(collectible.len());
    for (generation, manifest_path) in collectible {
        // Both halves of "tombstone then delete" are mutations of shared state.
        lock.verify()?;
        layout::rename(
            &manifest_path,
            &layout::tombstone_path(partition_dir, generation),
        )?;
        if fail_point == MaintenanceFailPoint::AfterTombstoneRename {
            return Err(LakeError::MaintenanceFailPointTriggered(
                MaintenanceFailPoint::AfterTombstoneRename,
            ));
        }
        tombstoned.push(generation);
    }
    Ok((report, tombstoned))
}

/// The selection half of gc, with no mutation: the report's retention
/// verdicts and every collectible generation with its manifest path,
/// ascending. Shared by [`gc`], [`gc_deferred`] and [`gc_plan`] so a
/// plan cannot drift from the apply.
fn select_unreachable(
    request: &GcRequest<'_>,
    limits: GcLimits,
    partition_dir: &Path,
) -> Result<(GcReport, Vec<(u64, PathBuf)>), LakeError> {
    let current = layout::read_current(partition_dir)?;
    let mut report = GcReport {
        current,
        ..GcReport::default()
    };

    let manifest_dir = partition_dir.join(layout::MANIFEST_DIR);
    let mut generations: Vec<u64> = layout::list_dir(&manifest_dir)?
        .into_iter()
        .filter(|(name, is_dir)| !is_dir && !name.ends_with(layout::TOMBSTONE_SUFFIX))
        .filter_map(|(name, _)| layout::parse_manifest_file(&name))
        .collect();
    generations.sort_unstable();

    // Every committed generation's manifest, read once: the lineage needs them
    // all (pinned or not) and the grace checks below reuse them.
    let mut manifests: BTreeMap<u64, Option<GenerationManifest>> = BTreeMap::new();
    for &generation in &generations {
        if current.is_some_and(|current| generation <= current) {
            let manifest_path = layout::manifest_path(partition_dir, generation);
            manifests.insert(
                generation,
                crate::manifest::read_manifest(&manifest_path).ok(),
            );
        }
    }
    let lineage = crate::price_basis::lineage_generations(
        &manifests
            .iter()
            .map(|(generation, manifest)| {
                (
                    *generation,
                    manifest.as_ref().map(|m| m.source_revisions().to_vec()),
                )
            })
            .collect(),
    );
    // The commit instant of the generation that superseded each committed
    // one: the next committed manifest above it. `None` inside = that
    // manifest could not be read, so the supersession instant is unknown.
    let successor_commit: BTreeMap<u64, Option<i64>> = if limits.superseded_grace_ns > 0 {
        let committed: Vec<u64> = manifests.keys().copied().collect();
        committed
            .windows(2)
            .map(|pair| {
                (
                    pair[0],
                    manifests
                        .get(&pair[1])
                        .and_then(|m| m.as_ref().map(GenerationManifest::committed_at_ns)),
                )
            })
            .collect()
    } else {
        BTreeMap::new()
    };

    let mut collectible = Vec::new();
    for generation in generations {
        if current == Some(generation) {
            continue;
        }
        if current.is_none_or(|current| generation > current) {
            report.skipped_uncommitted.push(generation);
            continue;
        }
        if request.pinned.contains(&generation) {
            report.retained_pinned.push(generation);
            continue;
        }
        if lineage.contains(&generation) {
            report.retained_lineage.push(generation);
            continue;
        }

        let manifest_path = layout::manifest_path(partition_dir, generation);
        let manifest = match manifests.get(&generation).and_then(Option::as_ref) {
            Some(manifest) => manifest,
            // A manifest this build cannot read has no readable age, so its data
            // cannot be shown to be unreachable. Reported and stepped over.
            None => {
                report.skipped_corrupt.push(generation);
                continue;
            }
        };
        if manifest.committed_at_ns().saturating_add(request.grace_ns) >= request.now_ns {
            report.retained_in_grace.push(generation);
            continue;
        }
        if limits.superseded_grace_ns > 0 {
            // A successor whose commit instant is unreadable is treated as
            // just committed: the reader-safety window cannot be shown to
            // have passed.
            let superseded_recently = match successor_commit.get(&generation) {
                Some(Some(at)) => at.saturating_add(limits.superseded_grace_ns) >= request.now_ns,
                Some(None) | None => true,
            };
            if superseded_recently {
                report.retained_in_grace.push(generation);
                continue;
            }
        }
        collectible.push((generation, manifest_path));
    }
    Ok((report, collectible))
}

/// Directory removals between two lock heartbeats. A removal is a few
/// milliseconds; a sweep of a partition with thousands of superseded
/// generations would otherwise run minutes on one stamp.
const REMOVALS_PER_BEAT: usize = 64;

/// Deletes the data of generations whose manifests are already tombstoned,
/// and with `remove_tombstones` each tombstone right after its data
/// ([`DeferredSweep::finish_removing_tombstones`]).
fn remove_tombstoned(
    partition_dir: &Path,
    lock: &PartitionLock,
    tombstoned: &[u64],
    remove_tombstones: bool,
    report: &mut GcReport,
) -> Result<(), LakeError> {
    for (index, &generation) in tombstoned.iter().enumerate() {
        if index > 0 && index % REMOVALS_PER_BEAT == 0 {
            lock.beat()?;
        }
        lock.verify()?;
        layout::remove_dir_all(&layout::generation_dir(partition_dir, generation))?;
        report.collected.push(generation);
        if remove_tombstones {
            // Under the fence just verified: a holder that broke the lock in
            // between (recover) reads this generation the same with or without
            // the tombstone — no live manifest, so any `gen-<n>/` left is
            // deleted either way.
            layout::remove_file(&layout::tombstone_path(partition_dir, generation))?;
        }
    }
    Ok(())
}

/// Every `_quarantine/*` entry with whether its grace has passed. Quarantined
/// output is evidence: an entry that is not a directory, or whose age cannot
/// be established, is never expired.
fn quarantine_verdicts(
    partition_dir: &Path,
    quarantine_grace_ns: i64,
    now_ns: i64,
) -> Result<Vec<(String, bool)>, LakeError> {
    let quarantine_root = partition_dir.join(layout::QUARANTINE_DIR);
    let mut verdicts = Vec::new();
    for (name, is_dir) in layout::list_dir(&quarantine_root)? {
        if !is_dir {
            verdicts.push((name, false));
            continue;
        }
        let evidence = quarantine_root
            .join(&name)
            .join(layout::QUARANTINE_EVIDENCE);
        let quarantined_at = std::fs::read_to_string(&evidence)
            .ok()
            .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
            .and_then(|value| {
                value
                    .get("quarantined_at_ns")
                    .and_then(serde_json::Value::as_i64)
            });
        let expired =
            quarantined_at.is_some_and(|at| at.saturating_add(quarantine_grace_ns) < now_ns);
        verdicts.push((name, expired));
    }
    Ok(verdicts)
}

/// Quarantined output is evidence, so it is only removed once it is older than
/// its own grace window — and never when its age cannot be established.
fn collect_quarantine(
    partition_dir: &Path,
    quarantine_grace_ns: i64,
    now_ns: i64,
    lock: &PartitionLock,
    report: &mut GcReport,
) -> Result<(), LakeError> {
    let quarantine_root = partition_dir.join(layout::QUARANTINE_DIR);
    for (name, expired) in quarantine_verdicts(partition_dir, quarantine_grace_ns, now_ns)? {
        if expired {
            lock.verify()?;
            layout::remove_dir_all(&quarantine_root.join(&name))?;
            report.collected_quarantine.push(name);
        } else {
            report.retained_quarantine.push(name);
        }
    }
    Ok(())
}
