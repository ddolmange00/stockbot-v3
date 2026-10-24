//! Single error type for the lake write/read path.
//!
//! Every failure mode of a commit is a named variant. There is no variant that
//! means "something went wrong, carry on with less data": a caller that cannot
//! distinguish "generation 41 is what is committed" from "generation 42 half
//! landed" would publish a partial trading day as a complete one.

use std::path::Path;

use thiserror::Error;

use crate::reader::Quarantine;

/// Every way a lake operation can refuse.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum LakeError {
    /// Filesystem call failed; the path is carried so the caller does not have
    /// to guess which of the five files in a commit it was.
    #[error("io error at {path}: {source}")]
    Io {
        /// Path the failing call was made against.
        path: String,
        /// Underlying OS error.
        #[source]
        source: std::io::Error,
    },

    /// A directory entry is not valid UTF-8, so this crate cannot decide whether
    /// it wrote it. Reported rather than lossily renamed or deleted.
    #[error("directory entry under {path} is not valid UTF-8")]
    NonUtf8Name {
        /// Directory that contains the entry.
        path: String,
    },

    /// Arrow kernel failure (concat/take/format).
    #[error("arrow error: {0}")]
    Arrow(#[from] arrow::error::ArrowError),

    /// Parquet encode/decode failure.
    #[error("parquet error: {0}")]
    Parquet(#[from] parquet::errors::ParquetError),

    /// A manifest file was not the JSON this crate writes (unknown field,
    /// missing field, wrong type).
    #[error("manifest json at {path} is not a generation manifest: {reason}")]
    ManifestJson {
        /// Manifest file that failed to parse.
        path: String,
        /// serde_json message.
        reason: String,
    },

    /// A manifest parsed but violated a structural rule (generation 0, empty
    /// file list, duplicate path, malformed digest, ...).
    #[error("invalid manifest: {reason}")]
    InvalidManifest {
        /// Which rule was broken.
        reason: String,
    },

    /// The manifest's self-digest does not match its body, so the file was
    /// edited or truncated after it was sealed.
    #[error("manifest checksum mismatch: recorded {recorded}, computed {computed}")]
    ManifestChecksum {
        /// `manifest_sha256` as found in the file.
        recorded: String,
        /// Digest recomputed over the body.
        computed: String,
    },

    /// The manifest found in a partition directory describes a different
    /// dataset or partition. A manifest copied between partitions would
    /// otherwise be followed as if it belonged there.
    #[error("manifest belongs to {found}, not {expected}")]
    ManifestPartitionMismatch {
        /// `<dataset>/<partition>` the reader asked for.
        expected: String,
        /// `<dataset>/<partition>` the manifest declares.
        found: String,
    },

    /// The partition exists but nothing has been committed to it yet — distinct
    /// from "committed and empty", which cannot happen (a manifest always has at
    /// least one file).
    #[error("partition {partition} of dataset {dataset} has no committed generation")]
    NotCommitted {
        /// Dataset name.
        dataset: String,
        /// Partition path.
        partition: String,
    },

    /// The partition carries a `RETIRED` marker ([`crate::retire`]): its rows
    /// moved to the successor partitions the marker names, it is never read or
    /// written again, and gc removes its generations.
    #[error(
        "partition {partition} of dataset {dataset} was retired at generation {generation} \
         (successors: {successors})"
    )]
    Retired {
        /// Dataset name.
        dataset: String,
        /// Partition path.
        partition: String,
        /// The generation that was `CURRENT` when it was retired.
        generation: u64,
        /// Where its rows went, comma-separated.
        successors: String,
    },

    /// A `RETIRED` marker exists but is not one this crate writes. Never read
    /// as "not retired".
    #[error("RETIRED marker at {path} is corrupt: {reason}")]
    CorruptRetired {
        /// The marker file.
        path: String,
        /// What is wrong with it.
        reason: String,
    },

    /// `CURRENT` exists but does not hold a generation number.
    #[error("CURRENT at {path} is corrupt: {reason}")]
    CorruptCurrent {
        /// The `CURRENT` file.
        path: String,
        /// What was found instead of a decimal generation.
        reason: String,
    },

    /// `CURRENT` points at a generation whose manifest is not on disk. The lake
    /// is inconsistent; this is never downgraded to `NotCommitted`.
    #[error("committed generation {generation} has no manifest at {path}")]
    ManifestMissing {
        /// Generation named by `CURRENT`.
        generation: u64,
        /// Where the manifest was expected.
        path: String,
    },

    /// Compare-and-swap lost: `CURRENT` is not what the caller expected, so
    /// another writer reached the partition. Nothing of this commit is visible.
    ///
    /// The loser's already-encoded output is **moved to `_quarantine/`, not
    /// deleted**: two writers on one partition is a contract breach
    /// (`single_writer_violation`), and the bytes it produced are the evidence
    /// of what the second writer thought the partition should contain.
    #[error(
        "generation conflict: expected {expected}, found {found:?}{}{}",
        if *single_writer_violation { "; single-writer violation" } else { "" },
        match quarantined { Some(dir) => format!("; output quarantined at {dir}"), None => String::new() }
    )]
    GenerationConflict {
        /// Generation the caller believed was current (0 = none).
        expected: u64,
        /// Generation actually recorded in `CURRENT`.
        found: Option<u64>,
        /// Where the refused commit's own output was parked, if it had produced
        /// any before losing the race.
        quarantined: Option<String>,
        /// True when `CURRENT` had moved forward, which only a second writer can
        /// do.
        single_writer_violation: bool,
    },

    /// The same writer retried a commit that already landed, but with different
    /// bytes. That is not a retry and not a second writer either — it is one
    /// writer producing two answers for one generation.
    #[error("retry of generation {generation} does not match what landed: {reason}{}",
        match quarantined { Some(dir) => format!("; output quarantined at {dir}"), None => String::new() })]
    RetryContentMismatch {
        /// Generation that is already committed.
        generation: u64,
        /// Which part differs.
        reason: String,
        /// Where the retry's output was parked.
        quarantined: Option<String>,
    },

    /// The same writer retried a commit that already landed, with the same
    /// bytes but different provenance.
    ///
    /// `source_revisions` is the upstream lineage of the rows, and it is part of
    /// the commit, not decoration: two runs that produce identical bytes from
    /// different upstream revisions are two different facts about where the data
    /// came from. Answering "already committed" would silently keep the first
    /// lineage and throw the second away.
    #[error(
        "retry of generation {generation} carries different provenance: committed {recorded:?}, \
         retried with {requested:?}{}",
        match quarantined { Some(dir) => format!("; output quarantined at {dir}"), None => String::new() }
    )]
    RetryProvenanceMismatch {
        /// Generation that is already committed.
        generation: u64,
        /// `source_revisions` recorded in the durable manifest, in order.
        recorded: Vec<String>,
        /// `source_revisions` the retry supplied, in order.
        requested: Vec<String>,
        /// Where the retry's output was parked.
        quarantined: Option<String>,
    },

    /// A manifest claims a generation that is not ahead of the committed one.
    /// Publishing it would move the partition backwards in time.
    #[error("generation {generation} does not supersede the committed generation {current:?}")]
    GenerationRegression {
        /// Generation the manifest claims.
        generation: u64,
        /// Generation currently committed.
        current: Option<u64>,
    },

    /// The manifest names a `dataset`/`schema_version` pair this build was not
    /// compiled against. Fail closed: a newer writer's extra columns are exactly
    /// the ones an older reader would silently not see.
    #[error("unknown schema version {schema_version} for dataset {dataset} (known: {known})")]
    UnknownSchemaVersion {
        /// Dataset from the manifest or the commit request.
        dataset: String,
        /// Version string that is not in the registry.
        schema_version: String,
        /// What this build does understand.
        known: String,
    },

    /// The generation directory this commit would create is already on disk,
    /// left behind by an earlier crash. Deleting it here would destroy data this
    /// crate did not write, so recovery is the caller's explicit step.
    #[error("generation directory {path} already exists; run recover() first")]
    GenerationDirExists {
        /// Directory that blocks the commit.
        path: String,
    },

    /// Another writer atomically reserved this generation number first.
    #[error("generation {generation} is already reserved at {path}")]
    GenerationReserved {
        /// Generation number that was lost.
        generation: u64,
        /// Reservation file that blocked it.
        path: String,
    },

    /// This holder no longer owns the partition lock: recovery judged it stale
    /// and a different writer took over.
    ///
    /// Fail-closed and reported *before* the mutation that would have collided,
    /// so the writer that replaced us keeps a consistent partition and its lock
    /// file is left exactly as it was.
    #[error("partition lock was lost: held fence {expected}, found {found:?}")]
    LockLost {
        /// Fence this holder was issued.
        expected: u64,
        /// Fence found on disk; `None` when the lock file is gone or unreadable.
        found: Option<u64>,
    },

    /// Another process holds the single-writer lock on this partition.
    #[error("partition {partition} is locked by {holder}")]
    PartitionLocked {
        /// The partition directory whose `_lock` refused us (dataset and
        /// partition are in it: the 10-23 refusal named only the holder).
        partition: String,
        /// Contents of the `_lock` file.
        holder: String,
    },

    /// The generation that is already committed cannot be verified byte for
    /// byte, so a retry cannot be answered with "that commit already landed".
    #[error("committed generation {generation} is damaged: {reason}")]
    DamagedGeneration {
        /// Generation that failed verification.
        generation: u64,
        /// Which file and how it differs.
        reason: String,
    },

    /// The key columns did not identify rows uniquely, so the commit would make
    /// a retry indistinguishable from a real duplicate.
    #[error("duplicate key [{columns}] = {key} at rows {first} and {second}")]
    DuplicateKey {
        /// Key column names, comma separated.
        columns: String,
        /// Rendered key value.
        key: String,
        /// Global row index of the first occurrence.
        first: usize,
        /// Global row index of the duplicate.
        second: usize,
    },

    /// A key column is absent from the batch schema.
    #[error("key column {column} is not in the schema")]
    UnknownKeyColumn {
        /// Requested column name.
        column: String,
    },

    /// A key column held NULL. A null key is not a key, so uniqueness cannot be
    /// decided and the commit is refused instead of guessed.
    #[error("key column {column} is NULL at row {row}")]
    NullKey {
        /// Column that held the null.
        column: String,
        /// Global row index.
        row: usize,
    },

    /// Data did not match the schema contract its `schema_version` names.
    #[error("schema mismatch: {reason}")]
    SchemaMismatch {
        /// Which field or property differed.
        reason: String,
    },

    /// Row count recorded and row count found differ.
    #[error("row count mismatch at {path}: expected {expected}, found {actual}")]
    RowCountMismatch {
        /// File the counts were compared for.
        path: String,
        /// Count the manifest claims.
        expected: u64,
        /// Count actually present.
        actual: u64,
    },

    /// A commit was asked for with no record batches. An empty generation would
    /// be indistinguishable from "the source produced nothing today", which is a
    /// fact the caller has to record explicitly, not by committing nothing.
    #[error("commit requires at least one record batch")]
    EmptyCommit,

    /// An argument violated its contract before any IO happened.
    #[error("invalid {field}: {reason}")]
    InvalidArgument {
        /// Argument name.
        field: String,
        /// Why it was refused.
        reason: String,
    },

    /// A [`crate::commit::FailPoint`] stopped the commit on purpose. Disk state
    /// is left exactly as a crash at that point would leave it.
    #[error("fail point {0} triggered; commit aborted with disk state intact")]
    FailPointTriggered(crate::commit::FailPoint),

    /// A [`crate::compaction::MaintenanceFailPoint`] stopped compaction or gc on
    /// purpose.
    #[error("maintenance fail point {0} triggered; disk state intact")]
    MaintenanceFailPointTriggered(crate::compaction::MaintenanceFailPoint),

    /// A commit failed and the rollback of its own partial output also failed,
    /// so the partition needs `recover()` before the next write.
    #[error("rollback failed after {cause}: {io}")]
    Rollback {
        /// The original failure.
        cause: String,
        /// The rollback failure.
        io: String,
    },

    /// Compaction refused to run because part of the current generation is
    /// unreadable. Compacting would silently drop those rows.
    #[error("compaction blocked: generation {generation} has {} quarantined file(s)", quarantined.len())]
    CompactionBlocked {
        /// Generation that could not be fully read.
        generation: u64,
        /// The unreadable files and why.
        quarantined: Vec<Quarantine>,
    },

    /// The host clock is before the unix epoch, so `committed_at_ns` would be
    /// meaningless.
    #[error("system clock error: {0}")]
    SystemClock(String),
}

impl LakeError {
    /// Wraps an IO failure with the path it happened on.
    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        LakeError::Io {
            path: path.display().to_string(),
            source,
        }
    }
}
