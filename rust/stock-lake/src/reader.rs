//! Committed-generation reader.
//!
//! The reader never lists `gen-*`. It reads `CURRENT`, then the manifest that
//! names, then exactly the files that manifest lists. Orphaned temp output, a
//! generation left behind by a crashed writer and a future generation written by
//! a racing process are all invisible for the same reason: nothing points at
//! them.
//!
//! A file that cannot be trusted is **quarantined, not skipped**. The rows are
//! missing either way, but the caller gets the path and the reason and can
//! degrade the capability instead of treating a short partition as a complete
//! one (IN-0014 P0-5: "corrupt file 하나가 scanner 전체를 죽이지 않고 capability
//! quality 로 격리").

use std::fmt;
use std::fs::File;
use std::path::Path;

use arrow::array::RecordBatch;
use arrow::datatypes::Schema;
use parquet::arrow::arrow_reader::{ArrowReaderOptions, ParquetRecordBatchReaderBuilder};
use parquet::file::metadata::PageIndexPolicy;

use crate::commit;
use crate::error::LakeError;
use crate::layout;
use crate::manifest::{self, GenerationManifest};
use crate::schema;

/// How hard the reader checks each file before trusting it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Verify {
    /// Recompute the sha256 of the file bytes as well as decoding it.
    ///
    /// The default, because a rename returning on Windows does not mean the
    /// bytes reached the device: a file whose content was only partly written
    /// can still decode and still be wrong.
    ///
    /// Once per file per process (2026-10-29, desk speed): a committed
    /// generation's files are never rewritten, so a file whose digest matched
    /// its manifest entry is not hashed again while its length and modified
    /// time are the ones it had when it matched (module `sealed`). Any write to the
    /// file moves its modified time and the next read hashes it whole again.
    /// Before this, the desk hashed every whole-market minute file of 20 days
    /// to read one instrument's rows, on every new instrument (06:28 UTC: a
    /// cold one-minute chart 19.9 s).
    #[default]
    Sha256,
    /// Decode the Parquet and check the row count, but do not hash.
    ///
    /// **Opt-in with care.** This catches a truncated or unparsable file, and
    /// nothing else: a file whose *values* were replaced by a valid Parquet of
    /// the same shape reads clean. Use it only where the same process wrote the
    /// bytes moments earlier.
    None,
}

/// Why one file of a committed generation could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuarantineReason {
    /// The manifest lists it, the filesystem does not have it.
    Missing,
    /// Bytes on disk do not hash to the digest the manifest recorded.
    ChecksumMismatch {
        /// Digest recorded at commit time.
        expected: String,
        /// Digest of the bytes found now.
        actual: String,
    },
    /// The file decoded but holds a different number of rows than recorded.
    RowCountMismatch {
        /// Rows the manifest recorded.
        expected: u64,
        /// Rows actually decoded.
        actual: u64,
    },
    /// The file decoded but does not hold the schema its `schema_version` names.
    SchemaMismatch(String),
    /// The file could not be decoded as Parquet at all.
    Unreadable(String),
}

impl fmt::Display for QuarantineReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            QuarantineReason::Missing => f.write_str("file listed in the manifest is missing"),
            QuarantineReason::ChecksumMismatch { expected, actual } => {
                write!(f, "sha256 mismatch: expected {expected}, found {actual}")
            }
            QuarantineReason::RowCountMismatch { expected, actual } => {
                write!(f, "row count mismatch: expected {expected}, found {actual}")
            }
            QuarantineReason::SchemaMismatch(detail) => write!(f, "schema mismatch: {detail}"),
            QuarantineReason::Unreadable(detail) => write!(f, "unreadable: {detail}"),
        }
    }
}

/// One quarantined file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quarantine {
    /// Path relative to the partition directory, e.g. `gen-42/part-0001.parquet`.
    pub path: String,
    /// Why it was quarantined.
    pub reason: QuarantineReason,
}

/// Result of reading one partition at its committed generation.
#[derive(Clone, Debug)]
pub struct ReadOutcome {
    /// Generation that was read.
    pub generation: u64,
    /// Batches from every file that verified, in manifest order.
    pub batches: Vec<RecordBatch>,
    /// Files that did not verify. Empty means the generation was read whole.
    pub quarantined: Vec<Quarantine>,
}

impl ReadOutcome {
    /// Rows actually returned (quarantined rows are not counted, because they
    /// are not there).
    pub fn num_rows(&self) -> usize {
        self.batches.iter().map(RecordBatch::num_rows).sum()
    }
}

/// The rows of one value of a string column ([`read_partition_where`]):
/// `column == value`.
#[derive(Clone, Copy, Debug)]
pub struct StringEq<'a> {
    /// A `Utf8` column of the dataset's contract (e.g. `instrument_id`).
    pub column: &'a str,
    /// The value kept.
    pub value: &'a str,
}

/// [`read_partition`], but only the rows whose `only.column` equals
/// `only.value` — one instrument out of a day's minute partition without
/// decoding the rest (2026-10-13, lead 46: a KR analysis read the whole
/// ~600k-row `M1` day into Python for one name's ~400 rows).
///
/// Each file is verified exactly as [`read_partition`] verifies it: the
/// sha256 of the whole file (streamed) and its row count — here the count of
/// the file's own metadata, since the skipped row groups are not decoded.
/// A row group is decoded only when its statistics for the column can hold
/// the value (no statistics = decoded), and in it only the pages whose page
/// statistics can (the file's column index; none = every page); the column is
/// decoded first and the other columns only at the rows that hold the value.
pub fn read_partition_where(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
    only: StringEq<'_>,
) -> Result<ReadOutcome, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    crate::retire::refuse_if_retired(&partition_dir)?;
    let generation =
        layout::read_current(&partition_dir)?.ok_or_else(|| LakeError::NotCommitted {
            dataset: dataset.to_string(),
            partition: partition.to_string(),
        })?;
    read_filtered_at(
        &partition_dir,
        dataset,
        partition,
        generation,
        verify,
        Some(only),
    )
}

/// What a reader reads one committed generation's files by, taken from the generation's manifest
/// after it was read and checked whole ([`read_manifest_at`]: its own digest, its partition, a
/// known schema version): the files with their digests and row counts, the schema version, the
/// commit instant. Kept by a reader that reads the same generation again for one value at a time
/// ([`read_files_where`] — the desk's minute chart, one instrument per request), so the manifest
/// is parsed once per generation, not once per value: a `bars` minute day's manifest lists about
/// 7,000 source revisions, 1.1–1.6 MB of JSON parsed, re-serialized and hashed on every read
/// (2026-10-30).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GenerationFiles {
    dataset: String,
    partition: String,
    generation: u64,
    schema_version: String,
    committed_at_ns: i64,
    files: Vec<manifest::FileEntry>,
}

impl GenerationFiles {
    /// The files `manifest` lists, as it lists them.
    pub fn of(manifest: &GenerationManifest) -> GenerationFiles {
        GenerationFiles {
            dataset: manifest.dataset().to_string(),
            partition: manifest.partition().to_string(),
            generation: manifest.generation(),
            schema_version: manifest.schema_version().to_string(),
            committed_at_ns: manifest.committed_at_ns(),
            files: manifest.files().to_vec(),
        }
    }

    /// Logical dataset.
    pub fn dataset(&self) -> &str {
        &self.dataset
    }

    /// Partition path below the dataset.
    pub fn partition(&self) -> &str {
        &self.partition
    }

    /// Generation number.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Schema contract version.
    pub fn schema_version(&self) -> &str {
        &self.schema_version
    }

    /// Commit wall clock, nanoseconds since the unix epoch.
    pub fn committed_at_ns(&self) -> i64 {
        self.committed_at_ns
    }

    /// Total rows across every file, as the manifest recorded them.
    pub fn total_rows(&self) -> u64 {
        self.files.iter().map(manifest::FileEntry::rows).sum()
    }
}

/// [`read_partition_where`] of the generation `files` names (a generation a caller read
/// [`GenerationFiles`] of before, or just now from the manifest `CURRENT` names): only its files,
/// each verified exactly as [`read_partition_where`] verifies it. `CURRENT` is not read — the
/// caller names the generation. A generation whose files were already collected comes back with
/// them quarantined as missing, never as an empty success ([`read_generation`]'s contract).
///
/// # Errors
///
/// As [`read_partition_where`]: a retired partition, a filter column that is not a `Utf8` column
/// of the contract, a schema version this build does not know.
pub fn read_files_where(
    root: &Path,
    files: &GenerationFiles,
    verify: Verify,
    only: StringEq<'_>,
) -> Result<ReadOutcome, LakeError> {
    let partition_dir = layout::partition_dir(root, &files.dataset, &files.partition)?;
    crate::retire::refuse_if_retired(&partition_dir)?;
    read_listed(&partition_dir, files, verify, Some(only))
}

/// Reads the committed generation of a partition.
///
/// Errors (as opposed to quarantines) are reserved for "the lake itself does not
/// make sense": no `CURRENT`, an unparsable `CURRENT`, a missing or invalid
/// manifest for the committed generation, a manifest belonging to a different
/// partition, or a `schema_version` this build does not know — and for a
/// retired partition ([`LakeError::Retired`], [`crate::retire`]).
pub fn read_partition(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
) -> Result<ReadOutcome, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    crate::retire::refuse_if_retired(&partition_dir)?;
    let generation =
        layout::read_current(&partition_dir)?.ok_or_else(|| LakeError::NotCommitted {
            dataset: dataset.to_string(),
            partition: partition.to_string(),
        })?;
    read_at(&partition_dir, dataset, partition, generation, verify)
}

/// The files of a partition's committed generation, each checked as [`read_partition`] checks it
/// — the sha256 of the whole file (with [`Verify::Sha256`]), the schema against the contract and
/// the row count its footer declares against the manifest's — without decoding a row
/// (2026-10-19, G2-T4 3: a Python builder that reads the files columnar with its own reader reads
/// only these, never a `gen-<N>` directory it listed itself).
#[derive(Clone, Debug)]
pub struct VerifiedFiles {
    /// Generation the files are of.
    pub generation: u64,
    /// The files that verified, in manifest order (absolute paths).
    pub files: Vec<std::path::PathBuf>,
    /// Rows the verified files hold (their footers').
    pub rows: u64,
    /// Files that did not verify.
    pub quarantined: Vec<Quarantine>,
}

/// [`VerifiedFiles`] of `partition`'s committed generation.
///
/// # Errors
///
/// As [`read_partition`]: an invalid or retired partition, none committed, a manifest that does
/// not read.
pub fn verified_files(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
) -> Result<VerifiedFiles, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    crate::retire::refuse_if_retired(&partition_dir)?;
    let generation =
        layout::read_current(&partition_dir)?.ok_or_else(|| LakeError::NotCommitted {
            dataset: dataset.to_string(),
            partition: partition.to_string(),
        })?;
    let manifest = read_committed_manifest(&partition_dir, dataset, partition, generation)?;
    let contract = schema::expected_schema(manifest.dataset(), manifest.schema_version())?;
    let generation_dir = layout::generation_dir(&partition_dir, generation);
    let mut files = Vec::new();
    let mut rows = 0_u64;
    let mut quarantined = Vec::new();
    for entry in manifest.files() {
        let path = generation_dir.join(entry.path());
        let relative = format!(
            "{}/{}",
            layout::generation_dir_name(generation),
            entry.path()
        );
        let checked =
            open_verified(&path, entry.sha256(), verify, &contract, false).and_then(|builder| {
                let declared = u64::try_from(builder.metadata().file_metadata().num_rows())
                    .unwrap_or(u64::MAX);
                if declared == entry.rows() {
                    Ok(declared)
                } else {
                    Err(QuarantineReason::RowCountMismatch {
                        expected: entry.rows(),
                        actual: declared,
                    })
                }
            });
        match checked {
            Ok(n) => {
                rows += n;
                files.push(path);
            }
            Err(reason) => quarantined.push(Quarantine {
                path: relative,
                reason,
            }),
        }
    }
    Ok(VerifiedFiles {
        generation,
        files,
        rows,
        quarantined,
    })
}

/// Reads one **earlier** generation of a partition, as it was committed —
/// for lineage questions about what a generation added (DAT-13: which rows
/// came from the migration). The files are verified exactly as
/// [`read_partition`] verifies the current ones; a generation whose files were
/// already collected comes back with every file quarantined as missing, not as
/// an empty success.
pub fn read_generation(
    root: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
    verify: Verify,
) -> Result<ReadOutcome, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    crate::retire::refuse_if_retired(&partition_dir)?;
    read_at(&partition_dir, dataset, partition, generation, verify)
}

fn read_at(
    partition_dir: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
    verify: Verify,
) -> Result<ReadOutcome, LakeError> {
    read_filtered_at(partition_dir, dataset, partition, generation, verify, None)
}

fn read_filtered_at(
    partition_dir: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
    verify: Verify,
    only: Option<StringEq<'_>>,
) -> Result<ReadOutcome, LakeError> {
    let manifest = read_committed_manifest(partition_dir, dataset, partition, generation)?;
    read_listed(partition_dir, &GenerationFiles::of(&manifest), verify, only)
}

/// The files `files` lists, each verified and read (filtered by `only`), in manifest order.
fn read_listed(
    partition_dir: &Path,
    files: &GenerationFiles,
    verify: Verify,
    only: Option<StringEq<'_>>,
) -> Result<ReadOutcome, LakeError> {
    let generation = files.generation;
    let contract = schema::expected_schema(&files.dataset, &files.schema_version)?;
    if let Some(only) = only {
        match contract.field_with_name(only.column) {
            Ok(field) if field.data_type() == &arrow::datatypes::DataType::Utf8 => {}
            Ok(field) => {
                return Err(LakeError::InvalidArgument {
                    field: "only.column".to_string(),
                    reason: format!(
                        "{} is {:?} in {}, not Utf8",
                        only.column,
                        field.data_type(),
                        files.schema_version
                    ),
                });
            }
            Err(_) => {
                return Err(LakeError::InvalidArgument {
                    field: "only.column".to_string(),
                    reason: format!(
                        "{} is not a column of {}",
                        only.column, files.schema_version
                    ),
                });
            }
        }
    }

    let generation_dir = layout::generation_dir(partition_dir, generation);
    let mut batches = Vec::new();
    let mut quarantined = Vec::new();

    for entry in &files.files {
        let path = generation_dir.join(entry.path());
        let relative = format!(
            "{}/{}",
            layout::generation_dir_name(generation),
            entry.path()
        );
        match read_verified_file(&path, entry.rows(), entry.sha256(), verify, &contract, only) {
            Ok(mut file_batches) => batches.append(&mut file_batches),
            Err(reason) => quarantined.push(Quarantine {
                path: relative,
                reason,
            }),
        }
    }

    Ok(ReadOutcome {
        generation,
        batches,
        quarantined,
    })
}

/// Rows per batch [`visit_partition`] hands its visitor.
pub const VISIT_BATCH_ROWS: usize = 8192;

/// What [`visit_partition`] read.
#[derive(Clone, Debug)]
pub struct VisitOutcome {
    /// Generation that was read.
    pub generation: u64,
    /// Rows handed to the visitor.
    pub rows: u64,
    /// Files that did not verify ([`ReadOutcome::quarantined`]).
    pub quarantined: Vec<Quarantine>,
}

/// Why [`visit_partition`] stopped.
#[derive(Debug)]
pub enum VisitError<E> {
    /// The lake refused, as [`read_partition`] refuses.
    Lake(LakeError),
    /// The visitor refused a batch; nothing after it was read.
    Visitor(E),
}

impl<E> From<LakeError> for VisitError<E> {
    fn from(err: LakeError) -> Self {
        VisitError::Lake(err)
    }
}

/// [`read_partition`], one batch of at most [`VISIT_BATCH_ROWS`] rows at a time
/// (2026-10-15, lead 6e — the sec_nport quarter migration reads 1.75M-row
/// partitions it must not hold whole): the committed generation's files in
/// manifest order, each checked exactly as [`read_partition`] checks it before
/// any of its rows is handed over — the sha256 of the whole file (with
/// [`Verify::Sha256`]), the schema, and the row count the file's footer
/// declares against the manifest's. A file that fails a check is quarantined
/// as [`read_partition`] quarantines it and none of its rows reach the visitor.
///
/// One case differs, and only in what was already handed over: a file whose
/// digest and footer verified but whose pages fail to decode part-way is
/// quarantined (`Unreadable`) after the batches before the failure were
/// visited. A caller that needs all or nothing treats any quarantine as a
/// failure of the whole read.
///
/// # Errors
///
/// [`VisitError::Lake`] where [`read_partition`] errors (a retired partition
/// included); [`VisitError::Visitor`] with the visitor's own error, at once.
pub fn visit_partition<E>(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
    mut visit: impl FnMut(RecordBatch) -> Result<(), E>,
) -> Result<VisitOutcome, VisitError<E>> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    crate::retire::refuse_if_retired(&partition_dir)?;
    let generation =
        layout::read_current(&partition_dir)?.ok_or_else(|| LakeError::NotCommitted {
            dataset: dataset.to_string(),
            partition: partition.to_string(),
        })?;
    let manifest = read_committed_manifest(&partition_dir, dataset, partition, generation)?;
    let contract = schema::expected_schema(manifest.dataset(), manifest.schema_version())?;
    let generation_dir = layout::generation_dir(&partition_dir, generation);
    let mut outcome = VisitOutcome {
        generation,
        rows: 0,
        quarantined: Vec::new(),
    };
    for entry in manifest.files() {
        let path = generation_dir.join(entry.path());
        let relative = format!(
            "{}/{}",
            layout::generation_dir_name(generation),
            entry.path()
        );
        let mut quarantine = |reason| {
            outcome.quarantined.push(Quarantine {
                path: relative.clone(),
                reason,
            });
        };
        let builder = match open_verified(&path, entry.sha256(), verify, &contract, false) {
            Ok(builder) => builder,
            Err(reason) => {
                quarantine(reason);
                continue;
            }
        };
        let declared =
            u64::try_from(builder.metadata().file_metadata().num_rows()).unwrap_or(u64::MAX);
        if declared != entry.rows() {
            quarantine(QuarantineReason::RowCountMismatch {
                expected: entry.rows(),
                actual: declared,
            });
            continue;
        }
        let reader = match builder.with_batch_size(VISIT_BATCH_ROWS).build() {
            Ok(reader) => reader,
            Err(err) => {
                quarantine(QuarantineReason::Unreadable(err.to_string()));
                continue;
            }
        };
        let mut rows: u64 = 0;
        let mut failed = None;
        for batch in reader {
            match batch {
                Ok(batch) => {
                    rows += batch.num_rows() as u64;
                    outcome.rows += batch.num_rows() as u64;
                    visit(batch).map_err(VisitError::Visitor)?;
                }
                Err(err) => {
                    failed = Some(QuarantineReason::Unreadable(err.to_string()));
                    break;
                }
            }
        }
        if let Some(reason) = failed {
            quarantine(reason);
        } else if rows != entry.rows() {
            quarantine(QuarantineReason::RowCountMismatch {
                expected: entry.rows(),
                actual: rows,
            });
        }
    }
    Ok(outcome)
}

/// Reads and validates the manifest of a specific generation.
pub fn read_manifest_at(
    root: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
) -> Result<GenerationManifest, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    read_committed_manifest(&partition_dir, dataset, partition, generation)
}

pub(crate) fn read_committed_manifest(
    partition_dir: &Path,
    dataset: &str,
    partition: &str,
    generation: u64,
) -> Result<GenerationManifest, LakeError> {
    let path = layout::manifest_path(partition_dir, generation);
    if !path.exists() {
        return Err(LakeError::ManifestMissing {
            generation,
            path: path.display().to_string(),
        });
    }
    let manifest = manifest::read_manifest(&path)?;
    if manifest.generation() != generation {
        return Err(LakeError::InvalidManifest {
            reason: format!(
                "{} declares generation {}, not {generation}",
                path.display(),
                manifest.generation()
            ),
        });
    }
    // A manifest copied in from another partition is well formed and describes
    // files that are not here; following it would quarantine the whole
    // generation instead of naming the real problem.
    manifest.check_belongs_to(dataset, partition)?;
    // Fail closed on a version this build does not know: the columns a newer
    // writer added are exactly the ones this reader would silently not see.
    manifest.check_schema_known()?;
    Ok(manifest)
}

/// Verification of a single file. Failures become quarantine reasons, never
/// silently dropped rows.
///
/// One open handle serves both passes: the digest streams the file in 64 KiB
/// chunks, then the handle is rewound and the decoder streams it again. Neither
/// pass puts the file in memory and neither re-opens it, so the bytes hashed and
/// the bytes decoded are the same bytes. A file this process already hashed and
/// that still has the length and modified time it had then is decoded without
/// the digest pass ([`Verify::Sha256`]).
fn read_verified_file(
    path: &Path,
    expected_rows: u64,
    expected_sha256: &str,
    verify: Verify,
    contract: &Schema,
    only: Option<StringEq<'_>>,
) -> Result<Vec<RecordBatch>, QuarantineReason> {
    let builder = open_verified(path, expected_sha256, verify, contract, only.is_some())?;
    if let Some(only) = only {
        return read_matching(builder, expected_rows, only);
    }
    let reader = builder
        .build()
        .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;

    let mut batches = Vec::new();
    let mut rows: u64 = 0;
    for batch in reader {
        let batch = batch.map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
        rows += batch.num_rows() as u64;
        batches.push(batch);
    }
    if rows != expected_rows {
        return Err(QuarantineReason::RowCountMismatch {
            expected: expected_rows,
            actual: rows,
        });
    }
    Ok(batches)
}

/// The opening half of [`read_verified_file`], shared with [`visit_partition`]:
/// the file opened, its sha256 streamed and compared (with [`Verify::Sha256`]),
/// the handle rewound, the Parquet footer read and its schema compared with the
/// contract. Nothing is decoded yet. `page_index` = the page index (column and
/// offset indexes) read too when the file has one ([`read_matching`] skips pages
/// by it).
fn open_verified(
    path: &Path,
    expected_sha256: &str,
    verify: Verify,
    contract: &Schema,
    page_index: bool,
) -> Result<ParquetRecordBatchReaderBuilder<File>, QuarantineReason> {
    crate::opens::note(path, crate::opens::Open::Data);
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(QuarantineReason::Missing);
        }
        Err(err) => return Err(QuarantineReason::Unreadable(format!("open failed: {err}"))),
    };

    if verify == Verify::Sha256 {
        let stamp = sealed::Stamp::of(&file);
        if !stamp
            .as_ref()
            .is_some_and(|stamp| sealed::holds(path, expected_sha256, stamp))
        {
            crate::opens::note(path, crate::opens::Open::Digest);
            let (actual, _) = layout::sha256_reader(&mut file)
                .map_err(|err| QuarantineReason::Unreadable(format!("read failed: {err}")))?;
            if actual != expected_sha256 {
                return Err(QuarantineReason::ChecksumMismatch {
                    expected: expected_sha256.to_string(),
                    actual,
                });
            }
            commit::rewind(&mut file, path)
                .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
            if let Some(stamp) = stamp {
                sealed::seal(path, expected_sha256, stamp);
            }
        }
    }

    let options = ArrowReaderOptions::new().with_page_index_policy(if page_index {
        PageIndexPolicy::Optional
    } else {
        PageIndexPolicy::Skip
    });
    let builder = ParquetRecordBatchReaderBuilder::try_new_with_options(file, options)
        .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
    let found = builder.schema().clone();
    schema::compare_fields(contract, &found, &path.display().to_string())
        .map_err(|err| QuarantineReason::SchemaMismatch(err.to_string()))?;
    Ok(builder)
}

/// The files this process has hashed and found equal to their manifest entry
/// ([`Verify::Sha256`], once per file per process): each with the length and
/// modified time it had when it matched. A file is trusted again only under the
/// same path, the same expected digest, the same length and the same modified
/// time; anything else is hashed whole again. A platform without a modified
/// time seals nothing (every read hashes).
mod sealed {
    use std::collections::HashMap;
    use std::fs::File;
    use std::path::{Path, PathBuf};
    use std::sync::{Mutex, OnceLock, PoisonError};
    use std::time::SystemTime;

    /// More files than this and the set starts over (a long-running reader
    /// walks through many generations; collected ones are never read again).
    /// About 300 bytes a file: at most ~20 MB.
    const MAX_SEALED: usize = 65_536;

    /// What a file looked like when its digest matched.
    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(super) struct Stamp {
        len: u64,
        modified: SystemTime,
    }

    impl Stamp {
        /// The open file's length and modified time (`None` when the platform
        /// cannot say).
        pub(super) fn of(file: &File) -> Option<Stamp> {
            let meta = file.metadata().ok()?;
            Some(Stamp {
                len: meta.len(),
                modified: meta.modified().ok()?,
            })
        }
    }

    fn held() -> &'static Mutex<HashMap<PathBuf, (String, Stamp)>> {
        static HELD: OnceLock<Mutex<HashMap<PathBuf, (String, Stamp)>>> = OnceLock::new();
        HELD.get_or_init(|| Mutex::new(HashMap::new()))
    }

    /// Whether `path` matched `sha256` in this process and still looks as it did.
    pub(super) fn holds(path: &Path, sha256: &str, stamp: &Stamp) -> bool {
        held()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .is_some_and(|(sealed, at)| sealed == sha256 && at == stamp)
    }

    /// Records that `path`, looking as `stamp` says, matched `sha256`.
    pub(super) fn seal(path: &Path, sha256: &str, stamp: Stamp) {
        let mut held = held().lock().unwrap_or_else(PoisonError::into_inner);
        if held.len() >= MAX_SEALED {
            held.clear();
        }
        held.insert(path.to_path_buf(), (sha256.to_string(), stamp));
    }
}

/// The rows of a verified file's open reader where `only` holds: the row
/// count checked against the file's metadata, the row groups whose
/// statistics exclude the value skipped, and in the others the pages whose
/// page statistics (the column index, when the file has one) exclude it.
/// The filter column is decoded first, over the pages left, and every other
/// column only where it holds the value (a Parquet row filter): a page it
/// selects no row of is not decoded at all. 2026-10-30: one instrument of a
/// KR minute day (5 row groups of ~112 k rows, sorted by instrument) decoded
/// a whole row group of every column for its ~390 rows; of a US day (one row
/// group of ~990 k rows) every row; of each of the REST tape's 16 hash buckets
/// (one row group each, statistics spanning every instrument) every row —
/// 0.4–1.6 s of a cold desk minute chart.
fn read_matching(
    builder: ParquetRecordBatchReaderBuilder<File>,
    expected_rows: u64,
    only: StringEq<'_>,
) -> Result<Vec<RecordBatch>, QuarantineReason> {
    use arrow::array::{Scalar, StringArray};
    use arrow::compute::kernels::cmp::eq;
    use parquet::arrow::ProjectionMask;
    use parquet::arrow::arrow_reader::{ArrowPredicateFn, RowFilter, RowSelection};

    let metadata = builder.metadata().clone();
    let declared = u64::try_from(metadata.file_metadata().num_rows()).unwrap_or(u64::MAX);
    if declared != expected_rows {
        return Err(QuarantineReason::RowCountMismatch {
            expected: expected_rows,
            actual: declared,
        });
    }
    let leaf = metadata
        .file_metadata()
        .schema_descr()
        .columns()
        .iter()
        .position(|column| column.path().string() == only.column)
        .ok_or_else(|| {
            QuarantineReason::Unreadable(format!("no parquet column {}", only.column))
        })?;
    let value = only.value.as_bytes();
    // The row groups that can hold the value, and over their rows (concatenated in order) the
    // ranges of the pages that can.
    let mut groups: Vec<usize> = Vec::new();
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut kept_rows = 0usize;
    for (index, group) in metadata.row_groups().iter().enumerate() {
        if !may_hold(
            group
                .column(leaf)
                .statistics()
                .and_then(|stats| Some((stats.min_bytes_opt()?, stats.max_bytes_opt()?))),
            value,
        ) {
            continue;
        }
        let rows = usize::try_from(group.num_rows()).map_err(|_| {
            QuarantineReason::Unreadable(format!(
                "row group {index} declares {} rows",
                group.num_rows()
            ))
        })?;
        match candidate_pages(&metadata, index, leaf, rows, value) {
            // No page of the group can hold it: the group is not read.
            Some(pages) if pages.is_empty() => continue,
            Some(pages) => ranges.extend(
                pages
                    .into_iter()
                    .map(|page| kept_rows + page.start..kept_rows + page.end),
            ),
            None => ranges.push(kept_rows..kept_rows + rows),
        }
        groups.push(index);
        kept_rows += rows;
    }
    if groups.is_empty() {
        return Ok(Vec::new());
    }
    let wanted = Scalar::new(StringArray::from(vec![only.value.to_string()]));
    let predicate = ArrowPredicateFn::new(
        ProjectionMask::leaves(metadata.file_metadata().schema_descr(), [leaf]),
        move |batch: RecordBatch| eq(batch.column(0), &wanted),
    );
    let reader = builder
        .with_row_groups(groups)
        .with_row_selection(RowSelection::from_consecutive_ranges(
            ranges.into_iter(),
            kept_rows,
        ))
        .with_row_filter(RowFilter::new(vec![Box::new(predicate)]))
        .build()
        .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
    let mut batches = Vec::new();
    for batch in reader {
        let batch = batch.map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
        if batch.num_rows() > 0 {
            batches.push(batch);
        }
    }
    Ok(batches)
}

/// Whether a chunk or page whose statistics are `bounds` (`(min, max)`; `None` = not stated) can
/// hold `value`: inside the bounds, or nothing stated.
fn may_hold(bounds: Option<(&[u8], &[u8])>, value: &[u8]) -> bool {
    bounds.is_none_or(|(min, max)| min <= value && value <= max)
}

/// The row ranges (within row group `group` of `rows` rows) of the pages of column `leaf` whose
/// page statistics can hold `value` — from the file's column index and offset index; `None` when
/// the file has no usable page index for the column (every row of the group is read). A page
/// whose values are all null cannot hold a value.
fn candidate_pages(
    metadata: &parquet::file::metadata::ParquetMetaData,
    group: usize,
    leaf: usize,
    rows: usize,
    value: &[u8],
) -> Option<Vec<std::ops::Range<usize>>> {
    use parquet::file::page_index::column_index::ColumnIndexMetaData;

    let index = metadata.column_index()?.get(group)?.get(leaf)?;
    let locations = metadata
        .offset_index()?
        .get(group)?
        .get(leaf)?
        .page_locations();
    let ColumnIndexMetaData::BYTE_ARRAY(bounds) = index else {
        return None;
    };
    // Pages that cover the group from its first row, one bound each — anything else is not
    // used to skip a row.
    if u64::try_from(locations.len()).ok()? != index.num_pages()
        || locations.first()?.first_row_index != 0
    {
        return None;
    }
    let mut pages = Vec::new();
    for (page, location) in locations.iter().enumerate() {
        let start = usize::try_from(location.first_row_index).ok()?;
        let end = match locations.get(page + 1) {
            Some(next) => usize::try_from(next.first_row_index).ok()?,
            None => rows,
        };
        if start > end || end > rows {
            return None;
        }
        if index.is_null_page(page) {
            continue;
        }
        let stated = bounds.min_value(page).zip(bounds.max_value(page));
        if may_hold(stated, value) {
            pages.push(start..end);
        }
    }
    Some(pages)
}
