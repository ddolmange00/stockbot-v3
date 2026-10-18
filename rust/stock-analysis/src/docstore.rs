//! Append-only document partitions: the write path shared by the verbatim-document datasets
//! (`analysis_deep.v1`, `filing_documents.v1`, `filing_digests.v1`).
//!
//! A lake generation is a snapshot of its partition, so adding one document means committing the
//! partition's rows plus the new one. These datasets are therefore partitioned small (a symbol
//! bucket, a receipt day) — a write rewrites tens of documents, not a market — and every append
//! runs under the partition lock from read to commit, so two producers writing the same partition
//! serialise instead of losing a row to a compare-and-swap race.
//!
//! [`append`] never drops a row: the next generation holds every committed row plus the rows whose
//! key is new, so a superseded generation holds nothing the current one lacks. [`upsert`] is the
//! cache variant (a key written again replaces its row). Both collect the superseded generations
//! past the lake's reader grace (the one just superseded is kept until the next write, so a reader
//! that resolved it a moment ago still finds its files). [`rewrite`] is the retention path (rows
//! replaced in place under the same lock — [`crate::news_purge`]) and [`sweep`] collects the kept
//! generation once it has been superseded for the reader window.

use std::collections::HashMap;
use std::path::Path;

use arrow::array::RecordBatch;
use stock_lake::commit::{CommitRequest, FailPoint, commit_partition_locked};
use stock_lake::compaction::{DEFAULT_MIN_GRACE_NS, GcRequest, gc};
use stock_lake::layout::{self, PartitionLock};
use stock_lake::reader::{Verify, read_partition};

use crate::WRITER_ID;
use crate::error::{AnalysisError, Result};

/// Rows per row group of a document partition: small, so a reader of one document decodes
/// few others (documents are tens to hundreds of KB each).
pub const DOC_ROW_GROUP_ROWS: usize = 16;

/// How long a quarantined writer's output (a refused commit) is kept as evidence.
pub(crate) const QUARANTINE_GRACE_NS: i64 = 7 * 24 * 3_600 * 1_000_000_000;

/// A row of a verbatim-document dataset.
pub trait DocRow: Sized + Clone {
    /// The commit key of the row (unique within its partition).
    fn key(&self) -> String;
    /// Content address of the row's payload when the dataset keeps one — an [`upsert`] of the
    /// same key and content is no change (append-only datasets need none).
    fn digest(&self) -> Option<&str> {
        None
    }
    /// Sort order of the committed file.
    fn order(&self) -> (String, i64);
    /// Rows → one batch of the dataset schema.
    fn batch(rows: &[Self]) -> Result<RecordBatch>;
    /// One batch → rows.
    fn rows(batch: &RecordBatch) -> Result<Vec<Self>>;
}

/// A dataset of verbatim documents.
#[derive(Clone, Copy, Debug)]
pub struct DocSpec {
    /// Dataset directory below the lake root.
    pub dataset: &'static str,
    /// Schema contract version.
    pub version: &'static str,
    /// Commit key columns (what [`DocRow::key`] joins).
    pub key_columns: &'static [&'static str],
}

/// What one append did to one partition.
#[derive(Clone, Debug, Default)]
pub struct AppendOutcome {
    /// Partition below the dataset.
    pub partition: String,
    /// Rows whose key was new.
    pub added: usize,
    /// Rows that replaced a committed row of the same key ([`upsert`] only).
    pub replaced: usize,
    /// Rows already committed (same key; with [`upsert`], same key and content).
    pub unchanged: usize,
    /// Rows in the partition after the append.
    pub rows: usize,
    /// Generation committed, or the one left in place when nothing was new.
    pub generation: Option<u64>,
    /// Superseded generations collected.
    pub collected: Vec<u64>,
    /// Why the collection of superseded generations failed (the append itself landed).
    pub gc_error: Option<String>,
}

/// How long a partition lock's heartbeat may be silent before a writer treats its holder as
/// dead. A document commit takes well under a second and beats between its steps, so two
/// silent minutes is a writer that was killed mid-commit (a job timeout), not a slow one.
const STALE_LOCK_AFTER_NS: i64 = 120 * 1_000_000_000;

/// The partition lock. A lock left by a killed writer (heartbeat silent past
/// [`STALE_LOCK_AFTER_NS`]) is broken by the lake's own recovery — which also removes that
/// writer's half-written output — and the lock is taken again; a live holder is waited for
/// ([`layout::LOCK_WAIT`]) and then refused.
pub(crate) fn acquire(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    dir: &Path,
) -> Result<PartitionLock> {
    match PartitionLock::acquire(dir, WRITER_ID, layout::LOCK_WAIT) {
        Ok(lock) => Ok(lock),
        Err(stock_lake::LakeError::PartitionLocked { .. }) => {
            stock_lake::recover::recover(lake, spec.dataset, partition, STALE_LOCK_AFTER_NS)?;
            Ok(PartitionLock::acquire(dir, WRITER_ID, layout::LOCK_WAIT)?)
        }
        Err(error) => Err(error.into()),
    }
}

/// Committed rows of a partition (`None` generation when nothing is committed yet). A file
/// that does not verify is an error — appending onto a partial read would drop its rows.
pub fn read<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
) -> Result<(Option<u64>, Vec<R>)> {
    let dir = layout::partition_dir(lake, spec.dataset, partition)?;
    if layout::read_current(&dir)?.is_none() {
        return Ok((None, Vec::new()));
    }
    let outcome = read_partition(lake, spec.dataset, partition, Verify::Sha256)?;
    if !outcome.quarantined.is_empty() {
        return Err(AnalysisError::Corrupt(format!(
            "{}/{partition} generation {} has files that do not verify ({})",
            spec.dataset,
            outcome.generation,
            outcome
                .quarantined
                .iter()
                .map(|q| format!("{}: {}", q.path, q.reason))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    let mut rows = Vec::new();
    for batch in &outcome.batches {
        rows.extend(R::rows(batch)?);
    }
    Ok((Some(outcome.generation), rows))
}

/// Appends `incoming` to `partition`: rows whose key is already committed (or repeated within
/// `incoming`) add nothing; the rest become the next generation together with every committed
/// row. Nothing new = no commit.
pub fn append<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    incoming: Vec<R>,
    now_ns: i64,
) -> Result<AppendOutcome> {
    write(lake, spec, partition, incoming, now_ns, false, |_| Ok(()))
}

/// Validates the committed rows while holding the same partition lock used by the commit.
pub fn append_checked<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    incoming: Vec<R>,
    now_ns: i64,
    check: impl FnOnce(&[R]) -> Result<()>,
) -> Result<AppendOutcome> {
    write(lake, spec, partition, incoming, now_ns, false, check)
}

/// Writes `incoming` to `partition` as a cache does: a row whose key is committed with other
/// content replaces that row (the last of `incoming` wins); same key and content adds nothing.
pub fn upsert<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    incoming: Vec<R>,
    now_ns: i64,
) -> Result<AppendOutcome> {
    write(lake, spec, partition, incoming, now_ns, true, |_| Ok(()))
}

fn write<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    incoming: Vec<R>,
    now_ns: i64,
    replace: bool,
    check: impl FnOnce(&[R]) -> Result<()>,
) -> Result<AppendOutcome> {
    let dir = layout::partition_dir(lake, spec.dataset, partition)?;
    let lock = acquire(lake, spec, partition, &dir)?;
    let (generation, mut rows) = read::<R>(lake, spec, partition)?;
    check(&rows)?;
    let mut outcome = AppendOutcome {
        partition: partition.to_string(),
        generation,
        ..AppendOutcome::default()
    };
    let mut at: HashMap<String, usize> = rows
        .iter()
        .enumerate()
        .map(|(i, row)| (row.key(), i))
        .collect();
    let committed = rows.len();
    for row in incoming {
        match at.get(&row.key()) {
            None => {
                at.insert(row.key(), rows.len());
                rows.push(row);
                outcome.added += 1;
            }
            Some(&i) if replace && rows[i].digest() != row.digest() => {
                rows[i] = row;
                outcome.replaced += 1;
            }
            Some(_) => outcome.unchanged += 1,
        }
    }
    outcome.rows = rows.len();
    if outcome.added == 0 && outcome.replaced == 0 {
        drop(lock);
        return Ok(outcome);
    }
    debug_assert_eq!(rows.len(), committed + outcome.added);
    rows.sort_by_key(DocRow::order);
    let batch = R::batch(&rows)?;
    let revisions = vec![format!("{}:{}", spec.dataset, rows.len())];
    let request = CommitRequest {
        root: lake,
        dataset: spec.dataset,
        partition,
        batches: std::slice::from_ref(&batch),
        schema_version: spec.version,
        key_columns: spec.key_columns,
        expected_prev: generation.unwrap_or(0),
        writer_id: WRITER_ID,
        source_revisions: &revisions,
        heartbeat_rows: Some(DOC_ROW_GROUP_ROWS),
    };
    let manifest = commit_partition_locked(&request, FailPoint::None, &lock)?;
    drop(lock);
    outcome.generation = Some(manifest.generation());
    // The generation just superseded stays until the next append; older ones past the grace go.
    let pinned: Vec<u64> = generation.into_iter().collect();
    match gc(&GcRequest {
        root: lake,
        dataset: spec.dataset,
        partition,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: QUARANTINE_GRACE_NS,
        now_ns,
        pinned: &pinned,
    }) {
        Ok(report) => outcome.collected = report.collected,
        Err(error) => outcome.gc_error = Some(error.to_string()),
    }
    Ok(outcome)
}

/// Rewrites `partition` in place — the one write path that takes content *out* of a document
/// partition (a retention rule, [`crate::news_purge`]). Same lock, read, commit and collection as
/// [`append`]: under the partition lock `transform` gets every committed row in committed order
/// and returns how many it replaced; a non-zero count commits all the rows as the next generation
/// (the whole partition, never an increment) with `lineage` beside the row count in the
/// manifest's `source_revisions`, and the generation just superseded is kept as an append keeps
/// it ([`sweep`] collects it later). Unlike an append, the superseded generation may hold rows the
/// new one lacks, so the caller answers for the pins readers hold to the rows it replaced.
/// Nothing committed yet, or nothing replaced = no commit.
pub fn rewrite<R: DocRow>(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    now_ns: i64,
    lineage: &str,
    transform: impl FnOnce(&mut Vec<R>) -> Result<usize>,
) -> Result<AppendOutcome> {
    let dir = layout::partition_dir(lake, spec.dataset, partition)?;
    let lock = acquire(lake, spec, partition, &dir)?;
    let (generation, mut rows) = read::<R>(lake, spec, partition)?;
    let mut outcome = AppendOutcome {
        partition: partition.to_string(),
        generation,
        rows: rows.len(),
        ..AppendOutcome::default()
    };
    if generation.is_none() {
        drop(lock);
        return Ok(outcome);
    }
    lock.beat()?;
    outcome.replaced = transform(&mut rows)?;
    outcome.rows = rows.len();
    outcome.unchanged = rows.len().saturating_sub(outcome.replaced);
    if outcome.replaced == 0 {
        drop(lock);
        return Ok(outcome);
    }
    lock.beat()?;
    rows.sort_by_key(DocRow::order);
    let batch = R::batch(&rows)?;
    let revisions = vec![
        format!("{}:{}", spec.dataset, rows.len()),
        lineage.to_string(),
    ];
    let request = CommitRequest {
        root: lake,
        dataset: spec.dataset,
        partition,
        batches: std::slice::from_ref(&batch),
        schema_version: spec.version,
        key_columns: spec.key_columns,
        expected_prev: generation.unwrap_or(0),
        writer_id: WRITER_ID,
        source_revisions: &revisions,
        heartbeat_rows: Some(DOC_ROW_GROUP_ROWS),
    };
    let manifest = commit_partition_locked(&request, FailPoint::None, &lock)?;
    drop(lock);
    outcome.generation = Some(manifest.generation());
    let pinned: Vec<u64> = generation.into_iter().collect();
    match gc(&GcRequest {
        root: lake,
        dataset: spec.dataset,
        partition,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: QUARANTINE_GRACE_NS,
        now_ns,
        pinned: &pinned,
    }) {
        Ok(report) => outcome.collected = report.collected,
        Err(error) => outcome.gc_error = Some(error.to_string()),
    }
    Ok(outcome)
}

/// Collects the superseded generations of `partition` that [`append`] / [`rewrite`] keep for a
/// reader that resolved them a moment before they were superseded: every generation behind
/// `CURRENT` once it has been superseded for the lake's reader window ([`DEFAULT_MIN_GRACE_NS`],
/// measured from the commit that superseded it — `GcLimits::superseded_grace_ns`), selected by
/// the lake's own plan and tombstoned under the partition lock (`tombstone_planned`), so a commit
/// landing meanwhile only leaves more behind. With `apply` false nothing is touched (the plan
/// alone). Generations superseded more recently are in `retained_in_grace`.
pub fn sweep(
    lake: &Path,
    spec: &DocSpec,
    partition: &str,
    now_ns: i64,
    apply: bool,
) -> Result<stock_lake::compaction::GcReport> {
    let request = GcRequest {
        root: lake,
        dataset: spec.dataset,
        partition,
        grace_ns: DEFAULT_MIN_GRACE_NS,
        min_grace_ns: DEFAULT_MIN_GRACE_NS,
        quarantine_grace_ns: QUARANTINE_GRACE_NS,
        now_ns,
        pinned: &[],
    };
    let limits = stock_lake::compaction::GcLimits {
        superseded_grace_ns: DEFAULT_MIN_GRACE_NS,
    };
    let plan = stock_lake::compaction::gc_plan(&request, limits)?;
    if !apply || plan.collected.is_empty() {
        return Ok(plan);
    }
    let mut report =
        stock_lake::compaction::tombstone_planned(&request, &plan.collected)?.finish()?;
    report.retained_in_grace = plan.retained_in_grace;
    report.retained_lineage = plan.retained_lineage;
    report.skipped_corrupt = plan.skipped_corrupt;
    report.skipped_uncommitted = plan.skipped_uncommitted;
    Ok(report)
}

/// FNV-1a (32 bit) of `bytes` — the bucket hash of the document datasets (stable across builds
/// and platforms; changing it moves rows to other partitions).
pub fn fnv1a32(bytes: impl IntoIterator<Item = u8>) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in bytes {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// sha256 of `bytes`, lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}

/// mtime of a file, UTC ns (`None` when it cannot be read).
pub fn mtime_ns(path: &Path) -> Option<i64> {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
}

/// Committed partitions of a dataset one level below `prefix` (e.g. the bucket or date
/// directories of `market=KR`), as partition strings, sorted.
pub fn child_partitions(lake: &Path, spec: &DocSpec, prefix: &str) -> Result<Vec<String>> {
    let dir = layout::partition_dir(lake, spec.dataset, prefix)?;
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.contains('=') && entry.path().join(layout::CURRENT_FILE).exists() {
            found.push(format!("{prefix}/{name}"));
        }
    }
    found.sort();
    Ok(found)
}
