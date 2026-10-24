//! Atomic generation commit (`plan/S8.md` §E, IN-0014 P0-5).
//!
//! The sequence is fixed and every step is observable by a fail point:
//!
//! ```text
//! acquire _lock -> write temp parquet -> close -> sync_all -> sha256 + read-back verify
//!   -> reserve _manifests/gen-<n>.json.tmp (create_new) -> rename data into gen-<n>/
//!   -> write manifest into the reservation -> rename manifest
//!   -> CURRENT.tmp -> rename CURRENT      <- the only moment anything becomes visible
//! ```
//!
//! Two independent guards keep two writers from producing one broken partition:
//! the partition lock serialises them, and the `create_new` reservation makes the
//! generation number itself a thing exactly one writer can win even if the lock
//! is ever bypassed. Nothing before the last rename changes what a reader sees.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use arrow::array::{BooleanArray, RecordBatch};
use arrow::compute::filter_record_batch;
use arrow::datatypes::Schema;
use arrow::util::display::{ArrayFormatter, FormatOptions};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use stock_domain::lake::TARGET_ROW_GROUP_ROWS;

/// Rows encoded between heartbeats, and therefore the row-group size a commit
/// writes.
///
/// The liveness contract needs an *upper bound on the gap between beats*, and
/// the only unit the encoder controls is the row group: once `write` is called
/// the writer is busy until the group is flushed. 131,072 rows of bars encode in
/// well under a second, which keeps the gap an order of magnitude below the 30 s
/// `stale_lock_after_ns` default.
///
/// [`TARGET_ROW_GROUP_ROWS`] stays the hard cap the writer is configured with;
/// this is the smaller unit actually emitted. Smaller groups make row-group
/// statistics *more* selective for the `instrument_id` predicate the lake is
/// built around, at the cost of more footer metadata.
pub const HEARTBEAT_ROWS: usize = 131_072;

use stock_domain::canonical::{self, EventDuplicate};

use crate::error::LakeError;
use crate::layout::{self, PartitionLock};
use crate::manifest::{FileEntry, GenerationManifest, ManifestDraft};
use crate::reader::{Verify, read_partition};
use crate::schema;

/// Everything one commit needs.
///
/// A struct rather than the positional arguments of the spec sketch: at eight
/// arguments `clippy::too_many_arguments` fires under `-D warnings`, and
/// `expected_prev`/`writer_id` next to each other as bare values is exactly the
/// kind of call site that gets transposed.
#[derive(Debug, Clone, Copy)]
pub struct CommitRequest<'a> {
    /// Lake root, e.g. `data/lake/canonical`.
    pub root: &'a Path,
    /// Dataset directory below the root (`bars`, `features`, ...).
    pub dataset: &'a str,
    /// Partition below the dataset, `/` separated
    /// (`market=KR/tf=D1/period=2026-09`, intraday 는 `tf=M1/date=2026-09-20/bucket=NN`). Use
    /// [`crate::layout::from_domain_partition`] to derive it from a
    /// `stock_domain::lake` path.
    pub partition: &'a str,
    /// Rows to commit. One batch becomes one Parquet file.
    pub batches: &'a [RecordBatch],
    /// Schema contract version; resolves to an Arrow schema the batches are
    /// checked against ([`crate::schema::expected_schema`]).
    pub schema_version: &'a str,
    /// Columns whose combination must be unique. Must not be empty: an unkeyed
    /// commit cannot tell a retry from a genuine duplicate.
    pub key_columns: &'a [&'a str],
    /// Compare-and-swap guard: the generation the caller believes is committed.
    /// **0 means "nothing is committed yet"** — there is no "skip the check"
    /// value, because a blind append is how two writers overwrite each other.
    pub expected_prev: u64,
    /// Writer identity; also the prefix of the temp directory and the lock body.
    pub writer_id: &'a str,
    /// Upstream revisions this generation is derived from.
    pub source_revisions: &'a [String],
    /// Rows per row group, and therefore the heartbeat cadence while encoding.
    /// `None` uses [`HEARTBEAT_ROWS`]; `Some(0)` is refused.
    pub heartbeat_rows: Option<usize>,
}

/// Where a commit is asked to stop, simulating a crash at that exact point.
///
/// Public on purpose: the crash matrix in `README.md` is proven by the golden
/// tests driving these, and an operator reproducing a recovery incident needs
/// the same lever.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum FailPoint {
    /// Run the commit to completion.
    #[default]
    None,
    /// The Parquet file is truncated before its footer: bytes on disk, no
    /// readable file. This is what a power loss mid-write looks like.
    MidTempWrite,
    /// Parquet footers written and files closed; nothing forced to the device.
    AfterTempWrite,
    /// `sync_all` done, digests not computed.
    AfterSync,
    /// Digests and read-back verification done, data still only in `_tmp`.
    AfterChecksum,
    /// Generation reserved, data renamed into `gen-<n>/`, manifest staged in the
    /// reservation file.
    AfterManifestTmp,
    /// Manifest renamed into place, `CURRENT` still on the previous generation.
    AfterManifestRename,
    /// `CURRENT.tmp` written, not yet renamed over `CURRENT`.
    AfterCurrentTmp,
    /// `CURRENT` has been replaced — the commit **did** land — but the caller
    /// never got the acknowledgement. The retry must recognise its own work
    /// instead of writing a second generation with the same rows.
    AfterCurrentRename,
}

impl FailPoint {
    /// Every injectable point, in the order the commit reaches them.
    pub const ALL: [FailPoint; 8] = [
        FailPoint::MidTempWrite,
        FailPoint::AfterTempWrite,
        FailPoint::AfterSync,
        FailPoint::AfterChecksum,
        FailPoint::AfterManifestTmp,
        FailPoint::AfterManifestRename,
        FailPoint::AfterCurrentTmp,
        FailPoint::AfterCurrentRename,
    ];

    /// True when the commit is already durable at this point, so a reader sees
    /// the new generation and recovery has nothing to undo.
    pub fn is_committed(self) -> bool {
        self == FailPoint::AfterCurrentRename
    }
}

impl fmt::Display for FailPoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            FailPoint::None => "None",
            FailPoint::MidTempWrite => "MidTempWrite",
            FailPoint::AfterTempWrite => "AfterTempWrite",
            FailPoint::AfterSync => "AfterSync",
            FailPoint::AfterChecksum => "AfterChecksum",
            FailPoint::AfterManifestTmp => "AfterManifestTmp",
            FailPoint::AfterManifestRename => "AfterManifestRename",
            FailPoint::AfterCurrentTmp => "AfterCurrentTmp",
            FailPoint::AfterCurrentRename => "AfterCurrentRename",
        };
        f.write_str(name)
    }
}

/// Commits `batches` as the next generation of the partition.
pub fn commit_partition(request: &CommitRequest<'_>) -> Result<GenerationManifest, LakeError> {
    commit_partition_with(request, FailPoint::None)
}

/// [`commit_partition`], breaking the `_lock` of a writer that died mid-commit
/// ([`crate::recover::acquire_or_break`]: heartbeat silent past
/// [`crate::recover::DEFAULT_STALE_LOCK_NS`] and the recorded pid gone or
/// reused, per the probe this process installed). The collector's writers
/// commit through this: 2026-10-23 a reboot killed one mid-commit and its lock
/// refused every restart.
pub fn commit_partition_recovering(
    request: &CommitRequest<'_>,
) -> Result<GenerationManifest, LakeError> {
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = crate::recover::acquire_or_break(&partition_dir, request.writer_id)?;
    let result = commit_locked(request, FailPoint::None, &partition_dir, &lock);
    drop(lock);
    result
}

/// [`commit_partition`] with a crash injected at `fail_point`.
///
/// On a fail point the partial output is deliberately **not** rolled back — that
/// is the state [`crate::recover::recover`] has to clean up. On any other error
/// the commit removes exactly the paths this call created, so a refused commit
/// leaves no trace.
pub fn commit_partition_with(
    request: &CommitRequest<'_>,
    fail_point: FailPoint,
) -> Result<GenerationManifest, LakeError> {
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = PartitionLock::acquire(&partition_dir, request.writer_id, layout::LOCK_WAIT)?;
    let result = commit_locked(request, fail_point, &partition_dir, &lock);
    drop(lock);
    result
}

/// Commits under a lock the caller already holds.
///
/// For callers that need several operations to be one exclusive stretch —
/// compaction reads a generation and then supersedes it — and for resuming a
/// commit after a pause, which is where the fence earns its keep: if recovery
/// broke this lock while the caller was away, the first mutation refuses with
/// [`LakeError::LockLost`] instead of racing the writer that replaced it.
///
/// The lock must guard this request's partition.
pub fn commit_partition_locked(
    request: &CommitRequest<'_>,
    fail_point: FailPoint,
    lock: &PartitionLock,
) -> Result<GenerationManifest, LakeError> {
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    if !lock.guards(&partition_dir) {
        return Err(LakeError::InvalidArgument {
            field: "lock".to_string(),
            reason: format!(
                "lock guards a different partition than {}",
                partition_dir.display()
            ),
        });
    }
    lock.verify()?;
    commit_locked(request, fail_point, &partition_dir, lock)
}

/// The commit body, with the partition lock already held. Shared with
/// compaction, which holds the lock across read + dedupe + commit.
pub(crate) fn commit_locked(
    request: &CommitRequest<'_>,
    fail_point: FailPoint,
    partition_dir: &Path,
    lock: &PartitionLock,
) -> Result<GenerationManifest, LakeError> {
    let mut trace = CommitTrace::default();
    match run_commit(request, fail_point, partition_dir, lock, &mut trace) {
        Ok(manifest) => Ok(manifest),
        Err(err @ LakeError::FailPointTriggered(_)) => Err(err),
        Err(err) => match trace.rollback() {
            Ok(()) => Err(err),
            Err(io) => Err(LakeError::Rollback {
                cause: err.to_string(),
                io: io.to_string(),
            }),
        },
    }
}

/// Paths this commit created with `create_new` (or `create_dir_all` on a path it
/// had just proven absent), so a refused commit can undo exactly its own work
/// and nothing else.
#[derive(Debug, Default)]
struct CommitTrace {
    temp_dir: Option<PathBuf>,
    generation_dir: Option<PathBuf>,
    current_tmp: Option<PathBuf>,
}

impl CommitTrace {
    fn rollback(&self) -> Result<(), LakeError> {
        if let Some(path) = &self.current_tmp {
            layout::remove_file(path)?;
        }
        if let Some(path) = &self.generation_dir {
            layout::remove_dir_all(path)?;
        }
        if let Some(path) = &self.temp_dir {
            layout::remove_dir_all(path)?;
        }
        Ok(())
    }
}

fn run_commit(
    request: &CommitRequest<'_>,
    fail_point: FailPoint,
    partition_dir: &Path,
    lock: &PartitionLock,
    trace: &mut CommitTrace,
) -> Result<GenerationManifest, LakeError> {
    let contract = validate_request(request)?;
    // A retired partition's rows live in its successors; it takes no new
    // generation (`crate::retire`).
    crate::retire::refuse_if_retired(partition_dir)?;
    // A retry that re-sends a row it already sent states the same fact twice,
    // not a conflict; collapsing it here is what makes the commit idempotent at
    // row grain. Rows that share the key but differ in any column are a real
    // disagreement and still fail below.
    // An event delivered twice under other delivery metadata is folded the
    // same way (IN-0053, `collapse_rows`); a caller that wants the evidence of
    // what was folded calls `collapse_rows` itself first.
    let (batches, _) = collapse_rows(request.dataset, request.batches)?;
    // Dataset row rules run over the whole request, and against the partition
    // it is addressed to, before anything is encoded.
    schema::validate_rows(request.dataset, request.partition, &batches)?;
    // A correction of a row outside the request must correct a committed row.
    verify_supersedes_history(request.root, request.dataset, &batches)?;
    let keys = row_keys(&batches, request.key_columns)?;
    reject_duplicate_keys(&keys, request.key_columns)?;

    let plan = plan_commit(partition_dir, request.expected_prev)?;
    let generation = plan.generation();
    let generation_dir = layout::generation_dir(partition_dir, generation);
    if matches!(plan, CommitPlan::Fresh { .. }) && generation_dir.exists() {
        return Err(LakeError::GenerationDirExists {
            path: generation_dir.display().to_string(),
        });
    }

    // --- temp write -------------------------------------------------------
    let temp_dir = partition_dir
        .join(layout::TEMP_DIR)
        .join(layout::temp_dir_name(request.writer_id)?);
    lock.verify()?;
    layout::create_dir_all(&temp_dir)?;
    trace.temp_dir = Some(temp_dir.clone());

    let rows_per_group = request.heartbeat_rows.unwrap_or(HEARTBEAT_ROWS);
    let mut written = Vec::with_capacity(batches.len());
    let mut handles = Vec::with_capacity(batches.len());
    for (index, batch) in batches.iter().enumerate() {
        let name = format!("part-{index:04}.parquet");
        let path = temp_dir.join(&name);
        // One beat per row group, inside `write_parquet`: a single 8,500-symbol
        // batch is one call, and without splitting it there would be no beat
        // until it finished.
        handles.push(write_parquet(
            &path,
            &contract,
            batch,
            rows_per_group,
            lock,
        )?);
        written.push((name, path));
    }
    if fail_point == FailPoint::MidTempWrite {
        truncate_last_file(&mut handles, &written)?;
        return Err(LakeError::FailPointTriggered(FailPoint::MidTempWrite));
    }
    stop_at(fail_point, FailPoint::AfterTempWrite)?;

    // --- durability -------------------------------------------------------
    for (handle, (_, path)) in handles.iter().zip(written.iter()) {
        handle.sync_all().map_err(|err| LakeError::io(path, err))?;
    }
    stop_at(fail_point, FailPoint::AfterSync)?;
    drop(handles);

    // --- checksum + read-back verification --------------------------------
    let mut files = Vec::with_capacity(written.len());
    for (name, path) in &written {
        // `sha256_file` beats every HEARTBEAT_BYTES on its own.
        let (sha256, bytes) = layout::sha256_file(path, Some(lock))?;
        let rows = verify_written_file(path, &contract)?;
        files.push(FileEntry::new(name.clone(), sha256, rows, bytes)?);
        lock.beat()?;
    }
    let claimed: u64 = files.iter().map(FileEntry::rows).sum();
    let expected = keys.len() as u64;
    if claimed != expected {
        return Err(LakeError::RowCountMismatch {
            path: temp_dir.display().to_string(),
            expected,
            actual: claimed,
        });
    }
    stop_at(fail_point, FailPoint::AfterChecksum)?;

    // --- retry of a commit that already landed ----------------------------
    // `AfterCurrentRename` crashed between the rename and the acknowledgement,
    // so the caller retries with a stale `expected_prev`. If the committed
    // generation is byte-for-byte this commit, answer with it instead of
    // writing the same rows a second time.
    if let CommitPlan::VerifyExisting { generation } = plan {
        return match verify_existing(partition_dir, generation, request, &files) {
            Ok(manifest) => {
                layout::remove_dir_all(&temp_dir)?;
                trace.temp_dir = None;
                Ok(manifest)
            }
            Err(VerifyMiss::Damaged(err)) => Err(err),
            Err(VerifyMiss::OtherWriter(reason)) => {
                let quarantined = quarantine(partition_dir, &temp_dir, &reason)?;
                trace.temp_dir = None;
                Err(LakeError::GenerationConflict {
                    expected: request.expected_prev,
                    found: Some(generation),
                    quarantined: Some(quarantined),
                    single_writer_violation: true,
                })
            }
            Err(VerifyMiss::SameWriterDifferentBytes(reason)) => {
                let quarantined = quarantine(partition_dir, &temp_dir, &reason)?;
                trace.temp_dir = None;
                Err(LakeError::RetryContentMismatch {
                    generation,
                    reason,
                    quarantined: Some(quarantined),
                })
            }
            Err(VerifyMiss::Provenance {
                recorded,
                requested,
            }) => {
                let quarantined = quarantine(
                    partition_dir,
                    &temp_dir,
                    &format!(
                        "generation {generation} records provenance {recorded:?}, \
                         the retry supplied {requested:?}"
                    ),
                )?;
                trace.temp_dir = None;
                Err(LakeError::RetryProvenanceMismatch {
                    generation,
                    recorded,
                    requested,
                    quarantined: Some(quarantined),
                })
            }
        };
    }
    let previous = plan.previous();

    // Re-read `CURRENT`: another writer may have committed while this one was
    // encoding, and publishing on a stale generation number would overwrite
    // their manifest.
    let now_current = layout::read_current(partition_dir)?;
    if now_current != previous {
        let quarantined = quarantine(
            partition_dir,
            &temp_dir,
            &format!("CURRENT moved from {previous:?} to {now_current:?} during encode"),
        )?;
        trace.temp_dir = None;
        return Err(LakeError::GenerationConflict {
            expected: request.expected_prev,
            found: now_current,
            quarantined: Some(quarantined),
            single_writer_violation: true,
        });
    }

    // --- reserve the generation number ------------------------------------
    // Two fences, checked in this order, because the reservation file is
    // *consumed by rename* when the manifest is published: after publication
    // `gen-N.json.tmp` no longer exists, so `create_new` alone would hand the
    // number out a second time. The published manifest is therefore checked
    // first, and it is the one that cannot be un-published.
    layout::create_dir_all(&partition_dir.join(layout::MANIFEST_DIR))?;
    let published = layout::manifest_path(partition_dir, generation);
    if published.exists() {
        let quarantined = quarantine(
            partition_dir,
            &temp_dir,
            &format!(
                "generation {generation} is already published at {}",
                published.display()
            ),
        )?;
        trace.temp_dir = None;
        return Err(LakeError::GenerationConflict {
            expected: request.expected_prev,
            found: now_current,
            quarantined: Some(quarantined),
            single_writer_violation: true,
        });
    }
    // `create_new` is the atomic part: two writers that somehow both reach here
    // cannot both own generation N, lock or no lock.
    let reservation = layout::manifest_tmp_path(partition_dir, generation);
    lock.verify()?;
    match layout::create_new_sync(&reservation, b"") {
        Ok(()) => {}
        Err(LakeError::Io { source, .. }) if source.kind() == std::io::ErrorKind::AlreadyExists => {
            let quarantined = quarantine(
                partition_dir,
                &temp_dir,
                &format!("generation {generation} was already reserved"),
            )?;
            trace.temp_dir = None;
            return Err(LakeError::GenerationReserved {
                generation,
                path: format!(
                    "{}; output quarantined at {quarantined}",
                    reservation.display()
                ),
            });
        }
        Err(err) => return Err(err),
    }
    // Deliberately *not* recorded in `CommitTrace`: the reservation is the fence
    // for this generation number and it disappears only by being renamed to
    // `gen-N.json`. Deleting it on a failed commit would reopen the number to a
    // writer that never saw this attempt. `recover()` clears it, under the lock,
    // when no writer is running.

    // --- publish data -----------------------------------------------------
    // Last check before the first rename that touches shared state.
    lock.verify()?;
    layout::create_dir_all(&generation_dir)?;
    trace.generation_dir = Some(generation_dir.clone());
    for (name, path) in &written {
        layout::rename(path, &generation_dir.join(name))?;
    }
    layout::remove_dir_all(&temp_dir)?;
    trace.temp_dir = None;

    // --- publish manifest -------------------------------------------------
    let manifest = GenerationManifest::seal(ManifestDraft {
        dataset: request.dataset.to_string(),
        partition: request.partition.to_string(),
        generation,
        schema_version: request.schema_version.to_string(),
        files,
        committed_at_ns: layout::now_ns()?,
        source_revisions: request.source_revisions.to_vec(),
        writer_id: request.writer_id.to_string(),
    })?;
    manifest.check_supersedes(previous)?;
    crate::manifest::write_manifest_tmp(&reservation, &manifest)?;
    stop_at(fail_point, FailPoint::AfterManifestTmp)?;

    // A failed rename leaves the reservation in place, still fencing the number.
    lock.verify()?;
    layout::rename(&reservation, &published)?;
    stop_at(fail_point, FailPoint::AfterManifestRename)?;

    // --- publish CURRENT --------------------------------------------------
    let current_tmp = partition_dir.join(layout::CURRENT_TMP_FILE);
    layout::write_sync(&current_tmp, generation.to_string().as_bytes())?;
    trace.current_tmp = Some(current_tmp.clone());
    stop_at(fail_point, FailPoint::AfterCurrentTmp)?;

    lock.verify()?;
    layout::rename(&current_tmp, &layout::current_path(partition_dir))?;
    trace.current_tmp = None;
    stop_at(fail_point, FailPoint::AfterCurrentRename)?;

    Ok(manifest)
}

fn stop_at(configured: FailPoint, reached: FailPoint) -> Result<(), LakeError> {
    if configured == reached {
        Err(LakeError::FailPointTriggered(reached))
    } else {
        Ok(())
    }
}

/// Cuts the last Parquet file in half so it has data but no footer — the shape a
/// power loss leaves, and the one a decoder must refuse rather than read short.
fn truncate_last_file(
    handles: &mut [File],
    written: &[(String, PathBuf)],
) -> Result<(), LakeError> {
    let Some(handle) = handles.last_mut() else {
        return Ok(());
    };
    let path = &written[written.len() - 1].1;
    let len = handle
        .metadata()
        .map_err(|err| LakeError::io(path, err))?
        .len();
    handle
        .set_len(len / 2)
        .map_err(|err| LakeError::io(path, err))?;
    handle.flush().map_err(|err| LakeError::io(path, err))?;
    Ok(())
}

/// What this call is going to do, decided from `CURRENT` and `expected_prev`
/// before anything is encoded.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum CommitPlan {
    /// Write a new generation after `previous`.
    Fresh {
        previous: Option<u64>,
        generation: u64,
    },
    /// `CURRENT` is already one ahead of `expected_prev`: this may be the retry
    /// of a commit that landed without acknowledgement.
    VerifyExisting { generation: u64 },
}

impl CommitPlan {
    fn generation(self) -> u64 {
        match self {
            CommitPlan::Fresh { generation, .. } | CommitPlan::VerifyExisting { generation } => {
                generation
            }
        }
    }

    fn previous(self) -> Option<u64> {
        match self {
            CommitPlan::Fresh { previous, .. } => previous,
            CommitPlan::VerifyExisting { generation } => Some(generation),
        }
    }
}

fn plan_commit(partition_dir: &Path, expected_prev: u64) -> Result<CommitPlan, LakeError> {
    let found = layout::read_current(partition_dir)?;
    let found_number = found.unwrap_or(0);
    if found_number == expected_prev {
        return Ok(CommitPlan::Fresh {
            previous: found,
            generation: expected_prev + 1,
        });
    }
    if found_number == expected_prev + 1 {
        return Ok(CommitPlan::VerifyExisting {
            generation: found_number,
        });
    }
    Err(LakeError::GenerationConflict {
        expected: expected_prev,
        found,
        quarantined: None,
        single_writer_violation: found_number > expected_prev,
    })
}

/// Why a `VerifyExisting` plan could not be answered with "already committed".
enum VerifyMiss {
    /// Someone else wrote the generation that is now current.
    OtherWriter(String),
    /// The same writer wrote it, but with different bytes.
    SameWriterDifferentBytes(String),
    /// Same writer, same bytes, different upstream lineage.
    Provenance {
        recorded: Vec<String>,
        requested: Vec<String>,
    },
    /// The committed generation matches the manifest but the bytes on disk do
    /// not match their recorded digests.
    Damaged(LakeError),
}

/// Byte-level idempotency check: is the committed generation exactly what this
/// call was asked to write?
///
/// All three checks are required. The manifest comparison proves the *intent* is
/// the same (same writer, same schema version, same files with the same
/// digests); the `source_revisions` comparison proves the *lineage* is the same,
/// because identical bytes derived from different upstream revisions are two
/// different facts; re-hashing the files on disk proves the *bytes* are still
/// those. Returning "already committed" on the strength of a manifest alone
/// would hand the caller a success for a generation that had since been
/// corrupted.
///
/// The durable manifest is never rewritten by this path — a mismatch is refused,
/// not reconciled.
fn verify_existing(
    partition_dir: &Path,
    generation: u64,
    request: &CommitRequest<'_>,
    files: &[FileEntry],
) -> Result<GenerationManifest, VerifyMiss> {
    let manifest = crate::reader::read_committed_manifest(
        partition_dir,
        request.dataset,
        request.partition,
        generation,
    )
    .map_err(VerifyMiss::Damaged)?;

    if manifest.writer_id() != request.writer_id {
        return Err(VerifyMiss::OtherWriter(format!(
            "generation {generation} was written by {}, not {}",
            manifest.writer_id(),
            request.writer_id
        )));
    }
    if manifest.schema_version() != request.schema_version {
        return Err(VerifyMiss::SameWriterDifferentBytes(format!(
            "generation {generation} is {}, this commit is {}",
            manifest.schema_version(),
            request.schema_version
        )));
    }
    if manifest.files() != files {
        return Err(VerifyMiss::SameWriterDifferentBytes(format!(
            "generation {generation} lists {:?}, this commit produced {:?}",
            describe(manifest.files()),
            describe(files)
        )));
    }
    // Ordered, exact comparison — not set equality. `source_revisions` is a
    // recorded sequence, and a retry that reorders or substitutes it is claiming
    // a different lineage for the same rows.
    if manifest.source_revisions() != request.source_revisions {
        return Err(VerifyMiss::Provenance {
            recorded: manifest.source_revisions().to_vec(),
            requested: request.source_revisions.to_vec(),
        });
    }

    let generation_dir = layout::generation_dir(partition_dir, generation);
    for entry in manifest.files() {
        let path = generation_dir.join(entry.path());
        let (sha256, _) = layout::sha256_file(&path, None).map_err(VerifyMiss::Damaged)?;
        if sha256 != entry.sha256() {
            return Err(VerifyMiss::Damaged(LakeError::DamagedGeneration {
                generation,
                reason: format!(
                    "{} hashes to {sha256}, manifest records {}",
                    entry.path(),
                    entry.sha256()
                ),
            }));
        }
    }
    Ok(manifest)
}

fn describe(files: &[FileEntry]) -> Vec<(String, String, u64)> {
    files
        .iter()
        .map(|file| {
            (
                file.path().to_string(),
                file.sha256().to_string(),
                file.rows(),
            )
        })
        .collect()
}

/// Moves a refused writer's own output to `_quarantine/<name>` and drops a
/// `QUARANTINE.json` beside it.
///
/// Deleting it would be the convenient thing and the wrong one: the bytes the
/// loser produced are the only record of what it believed the partition should
/// contain. A name that is already taken gets a `-2`, `-3`, ... suffix; nothing
/// in this crate ever overwrites a quarantine directory.
fn quarantine(partition_dir: &Path, temp_dir: &Path, reason: &str) -> Result<String, LakeError> {
    let base = temp_dir
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| LakeError::NonUtf8Name {
            path: temp_dir.display().to_string(),
        })?
        .to_string();
    let quarantine_root = partition_dir.join(layout::QUARANTINE_DIR);
    layout::create_dir_all(&quarantine_root)?;

    let mut name = base.clone();
    let mut suffix = 1_u32;
    while quarantine_root.join(&name).exists() {
        suffix += 1;
        name = format!("{base}-{suffix}");
    }
    let target = quarantine_root.join(&name);
    layout::rename(temp_dir, &target)?;

    let evidence = serde_json::json!({
        "fact": "SingleWriterViolation",
        "reason": reason,
        "quarantined_at_ns": layout::now_ns()?,
    });
    let bytes = serde_json::to_vec_pretty(&evidence).map_err(|err| LakeError::InvalidArgument {
        field: "quarantine evidence".to_string(),
        reason: err.to_string(),
    })?;
    layout::write_sync(&target.join(layout::QUARANTINE_EVIDENCE), &bytes)?;

    Ok(format!("{}/{name}", layout::QUARANTINE_DIR))
}

/// Argument contract, checked before a single byte is written.
///
/// Returns the Arrow schema the `schema_version` is contracted to hold; every
/// batch must already match it field for field.
fn validate_request(request: &CommitRequest<'_>) -> Result<Schema, LakeError> {
    layout::check_name("dataset", request.dataset)?;
    layout::check_relative("partition", request.partition)?;
    layout::check_name("writer_id", request.writer_id)?;
    if request.key_columns.is_empty() {
        return Err(LakeError::InvalidArgument {
            field: "key_columns".to_string(),
            reason: "at least one key column is required; without one a retry is \
                     indistinguishable from a duplicate row"
                .to_string(),
        });
    }
    if request.batches.is_empty() {
        return Err(LakeError::EmptyCommit);
    }
    if request.heartbeat_rows == Some(0) {
        return Err(LakeError::InvalidArgument {
            field: "heartbeat_rows".to_string(),
            reason: "must be at least 1 row per group".to_string(),
        });
    }
    let contract = schema::expected_schema(request.dataset, request.schema_version)?;

    for (index, batch) in request.batches.iter().enumerate() {
        if batch.num_rows() == 0 {
            return Err(LakeError::InvalidArgument {
                field: format!("batches[{index}]"),
                reason: "batch has no rows".to_string(),
            });
        }
        schema::compare_fields(&contract, &batch.schema(), &format!("batches[{index}]"))?;
    }
    Ok(contract)
}

/// Drops rows that repeat an earlier row of the request **in every column**.
///
/// A commit is retried whenever an acknowledgement is lost, and a producer that
/// re-sends an overlapping window is restating facts, not asserting new ones.
/// Refusing that as a duplicate key would make the safe action (re-send) look
/// like corruption, while silently keeping both copies would double every
/// aggregate. Only an exact repeat is collapsed: two rows with the same key and
/// any differing column disagree, and the duplicate-key check still refuses
/// them.
///
/// Public because a caller that validates rows before handing them over — the
/// `stockcore` binding does — has to check the rows this commit will actually
/// write, not the ones it was handed.
pub fn collapse_identical_rows(batches: &[RecordBatch]) -> Result<Vec<RecordBatch>, LakeError> {
    let options = FormatOptions::default();
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(batches.len());
    for batch in batches {
        let mut formatters = Vec::with_capacity(batch.num_columns());
        for column in batch.columns() {
            formatters.push((
                column.as_ref(),
                ArrayFormatter::try_new(column.as_ref(), &options)?,
            ));
        }
        let mut keep = Vec::with_capacity(batch.num_rows());
        let mut dropped = false;
        for row in 0..batch.num_rows() {
            let mut signature = String::new();
            for (array, formatter) in &formatters {
                // NULL and the empty string are different facts, so the marker
                // has to distinguish them before the length framing.
                if array.is_null(row) {
                    signature.push_str("~|");
                    continue;
                }
                let value = formatter.value(row).to_string();
                signature.push_str(&value.len().to_string());
                signature.push(':');
                signature.push_str(&value);
                signature.push('|');
            }
            let fresh = seen.insert(signature);
            keep.push(fresh);
            dropped |= !fresh;
        }
        drop(formatters);
        if dropped {
            let mask = BooleanArray::from(keep);
            let filtered = filter_record_batch(batch, &mask)?;
            if filtered.num_rows() > 0 {
                out.push(filtered);
            }
        } else {
            out.push(batch.clone());
        }
    }
    if out.is_empty() {
        return Err(LakeError::EmptyCommit);
    }
    Ok(out)
}

/// What [`collapse_rows`] folded: the evidence IN-0053 asks a duplicate drop
/// to leave ("duplicate drop 도 observability counter 와 evidence ref 를
/// 남긴다").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollapseReport {
    /// Rows that repeated an earlier row in every column
    /// ([`collapse_identical_rows`]).
    pub identical_rows: usize,
    /// `events.v1` rows that restated an earlier-received event under other
    /// delivery metadata, each with the row kept in its place
    /// (`stock_domain::canonical::event_duplicates`). Row positions are those
    /// after the identical rows were folded.
    pub duplicate_events: Vec<EventDuplicate>,
}

impl CollapseReport {
    /// Rows folded, of both kinds.
    pub fn folded(&self) -> usize {
        self.identical_rows + self.duplicate_events.len()
    }
}

/// The rows a commit of `dataset` actually writes, and what was folded to get
/// them: rows repeated in every column ([`collapse_identical_rows`]), then —
/// `events.v1` only — the copies of one event delivered twice: the same
/// IN-0053 identity `(source_id, source_event_id, event_kind)` at the same
/// revision with the same payload, whatever `event_id`, ingest instant or
/// quality the copy carries. Of those the first receipt is kept
/// (`stock_domain::canonical::event_duplicates`). Same identity and revision
/// with another payload is not folded: the dataset's row rules refuse it as a
/// conflict.
///
/// Every commit folds this way; a caller that reports what was folded (the
/// `stockcore` binding does, into the job's commit summary) calls this first
/// and commits its result, which the commit then folds to itself.
pub fn collapse_rows(
    dataset: &str,
    batches: &[RecordBatch],
) -> Result<(Vec<RecordBatch>, CollapseReport), LakeError> {
    let before: usize = batches.iter().map(RecordBatch::num_rows).sum();
    let collapsed = collapse_identical_rows(batches)?;
    let after: usize = collapsed.iter().map(RecordBatch::num_rows).sum();
    let mut report = CollapseReport {
        identical_rows: before.saturating_sub(after),
        duplicate_events: Vec::new(),
    };
    if dataset != canonical::EVENTS_DATASET {
        return Ok((collapsed, report));
    }
    report.duplicate_events =
        canonical::event_duplicates(&collapsed).map_err(|err| schema::domain_err(dataset, err))?;
    if report.duplicate_events.is_empty() {
        return Ok((collapsed, report));
    }
    let dropped: HashSet<usize> = report
        .duplicate_events
        .iter()
        .map(|duplicate| duplicate.dropped)
        .collect();
    let mut out = Vec::with_capacity(collapsed.len());
    let mut offset = 0;
    for batch in &collapsed {
        let keep: Vec<bool> = (0..batch.num_rows())
            .map(|row| !dropped.contains(&(offset + row)))
            .collect();
        offset += batch.num_rows();
        let filtered = filter_record_batch(batch, &BooleanArray::from(keep))?;
        if filtered.num_rows() > 0 {
            out.push(filtered);
        }
    }
    Ok((out, report))
}

/// How deep below a dataset directory a partition may sit — the canonical
/// datasets are two levels (`market=…/period=…`); the walk stops well past
/// that rather than following an unbounded tree.
const MAX_PARTITION_DEPTH: usize = 6;

/// Proves every `supersedes` of a canonical commit request that names a row
/// outside the request against the dataset's committed history: the current
/// generation of every partition of the dataset, which holds every row that
/// partition ever committed (a generation is a snapshot, and a revision is
/// appended, never overwritten). An orphan correction — a target no committed
/// generation holds — another logical fact, or a revision that is not exactly
/// one step on, is refused before anything is written
/// (`stock_domain::canonical::check_external_supersedes`); so is a committed
/// generation with a file that did not verify, because the target may be in
/// that file.
fn verify_supersedes_history(
    root: &Path,
    dataset: &str,
    batches: &[RecordBatch],
) -> Result<(), LakeError> {
    if !canonical::has_supersedes_lineage(dataset) {
        return Ok(());
    }
    let domain = |err| schema::domain_err(dataset, err);
    let references = canonical::external_supersedes(dataset, batches).map_err(domain)?;
    if references.is_empty() {
        return Ok(());
    }
    let mut history = HashMap::new();
    for partition in committed_partitions(&root.join(dataset))? {
        let outcome = read_partition(root, dataset, &partition, Verify::Sha256)?;
        if let Some(first) = outcome.quarantined.first() {
            return Err(LakeError::InvalidArgument {
                field: format!("{dataset}.supersedes"),
                reason: format!(
                    "committed partition {partition} generation {} has a file that did not \
                     verify ({}: {}), so a corrected row cannot be proven to exist",
                    outcome.generation, first.path, first.reason
                ),
            });
        }
        history.extend(canonical::committed_lineage(dataset, &outcome.batches).map_err(domain)?);
    }
    canonical::check_external_supersedes(&references, &history).map_err(domain)
}

/// Every partition below `dataset_dir` with a committed generation, as the
/// dataset-relative path `read_partition` takes — the directories that hold a
/// `CURRENT`, never the layout's own (`_manifests`, `_tmp`, …, `gen-*`), and
/// never a retired one (its rows are in its successors, which are listed).
fn committed_partitions(dataset_dir: &Path) -> Result<Vec<String>, LakeError> {
    let mut found = Vec::new();
    let mut pending = vec![(dataset_dir.to_path_buf(), Vec::<String>::new())];
    while let Some((dir, segments)) = pending.pop() {
        if !segments.is_empty()
            && layout::current_path(&dir).is_file()
            && !crate::retire::is_retired(&dir)
        {
            found.push(segments.join("/"));
        }
        if segments.len() >= MAX_PARTITION_DEPTH {
            continue;
        }
        for (name, is_dir) in layout::list_dir(&dir)? {
            if !is_dir
                || layout::RESERVED_SEGMENTS.contains(&name.as_str())
                || name.starts_with(layout::GENERATION_PREFIX)
            {
                continue;
            }
            let mut child = segments.clone();
            child.push(name.clone());
            pending.push((dir.join(&name), child));
        }
    }
    found.sort();
    Ok(found)
}

/// Encodes one batch as one Parquet file, in row groups of `rows_per_group`,
/// beating the lock after each group.
///
/// Chunking is deterministic (same rows, same group size, same bytes), so the
/// compaction idempotency contract is unaffected.
fn write_parquet(
    path: &Path,
    contract: &Schema,
    batch: &RecordBatch,
    rows_per_group: usize,
    lock: &PartitionLock,
) -> Result<File, LakeError> {
    let properties = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_max_row_group_row_count(Some(TARGET_ROW_GROUP_ROWS))
        .build();
    let file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|err| LakeError::io(path, err))?;
    let mut writer = ArrowWriter::try_new(file, contract.clone().into(), Some(properties))?;

    let mut offset = 0;
    while offset < batch.num_rows() {
        let length = rows_per_group.min(batch.num_rows() - offset);
        writer.write(&batch.slice(offset, length))?;
        // Ends the row group, which is the point at which the encoder is idle
        // long enough to stamp the lock.
        writer.flush()?;
        lock.beat()?;
        offset += length;
    }

    // `into_inner` writes the footer and hands the handle back, which `close`
    // does not — and without the handle there is nothing to `sync_all`.
    Ok(writer.into_inner()?)
}

/// Reads the file back and checks it against the **schema contract**, not
/// against whatever the caller handed in.
///
/// The batches were already compared to the contract before encoding; this pass
/// closes the other half of the loop — that the Parquet round trip preserved it
/// and that the file reports the rows it was given. A writer that re-typed a
/// column would otherwise be found weeks later by a scanner.
fn verify_written_file(path: &Path, contract: &Schema) -> Result<u64, LakeError> {
    let file = File::open(path).map_err(|err| LakeError::io(path, err))?;
    let builder = ParquetRecordBatchReaderBuilder::try_new(file)?;
    schema::compare_fields(
        contract,
        &builder.schema().clone(),
        &path.display().to_string(),
    )?;
    let rows = builder.metadata().file_metadata().num_rows();
    u64::try_from(rows).map_err(|_| LakeError::InvalidManifest {
        reason: format!(
            "{}: parquet reports a negative row count {rows}",
            path.display()
        ),
    })
}

/// Rewinds and returns a handle positioned at the start. Used by the verifying
/// reader so one open handle serves both the digest pass and the decode pass.
pub(crate) fn rewind(file: &mut File, path: &Path) -> Result<(), LakeError> {
    file.seek(SeekFrom::Start(0))
        .map_err(|err| LakeError::io(path, err))?;
    Ok(())
}

/// Renders the key of every row, in batch order then row order.
///
/// Each component is length prefixed (`10:KRX:005930`) so `("ab", "c")` and
/// `("a", "bc")` cannot collide into the same key.
pub(crate) fn row_keys(
    batches: &[RecordBatch],
    key_columns: &[&str],
) -> Result<Vec<String>, LakeError> {
    let options = FormatOptions::default();
    let mut keys = Vec::new();
    for batch in batches {
        let mut columns = Vec::with_capacity(key_columns.len());
        for name in key_columns {
            let array = batch
                .column_by_name(name)
                .ok_or_else(|| LakeError::UnknownKeyColumn {
                    column: (*name).to_string(),
                })?;
            let formatter = ArrayFormatter::try_new(array.as_ref(), &options)?;
            columns.push((*name, array, formatter));
        }
        for row in 0..batch.num_rows() {
            let mut key = String::new();
            for (name, array, formatter) in &columns {
                if array.is_null(row) {
                    return Err(LakeError::NullKey {
                        column: (*name).to_string(),
                        row: keys.len(),
                    });
                }
                let value = formatter.value(row).to_string();
                key.push_str(&value.len().to_string());
                key.push(':');
                key.push_str(&value);
                key.push('|');
            }
            keys.push(key);
        }
    }
    Ok(keys)
}

fn reject_duplicate_keys(keys: &[String], key_columns: &[&str]) -> Result<(), LakeError> {
    let mut seen: HashMap<&str, usize> = HashMap::with_capacity(keys.len());
    for (index, key) in keys.iter().enumerate() {
        if let Some(first) = seen.insert(key.as_str(), index) {
            return Err(LakeError::DuplicateKey {
                columns: key_columns.join(","),
                key: key.clone(),
                first,
                second: index,
            });
        }
    }
    Ok(())
}
