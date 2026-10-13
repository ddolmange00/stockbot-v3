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
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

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
/// the value (no statistics = decoded); its rows are then filtered.
pub fn read_partition_where(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
    only: StringEq<'_>,
) -> Result<ReadOutcome, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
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

/// Reads the committed generation of a partition.
///
/// Errors (as opposed to quarantines) are reserved for "the lake itself does not
/// make sense": no `CURRENT`, an unparsable `CURRENT`, a missing or invalid
/// manifest for the committed generation, a manifest belonging to a different
/// partition, or a `schema_version` this build does not know.
pub fn read_partition(
    root: &Path,
    dataset: &str,
    partition: &str,
    verify: Verify,
) -> Result<ReadOutcome, LakeError> {
    let partition_dir = layout::partition_dir(root, dataset, partition)?;
    let generation =
        layout::read_current(&partition_dir)?.ok_or_else(|| LakeError::NotCommitted {
            dataset: dataset.to_string(),
            partition: partition.to_string(),
        })?;
    read_at(&partition_dir, dataset, partition, generation, verify)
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
    let contract = schema::expected_schema(manifest.dataset(), manifest.schema_version())?;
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
                        manifest.schema_version()
                    ),
                });
            }
            Err(_) => {
                return Err(LakeError::InvalidArgument {
                    field: "only.column".to_string(),
                    reason: format!(
                        "{} is not a column of {}",
                        only.column,
                        manifest.schema_version()
                    ),
                });
            }
        }
    }

    let generation_dir = layout::generation_dir(partition_dir, generation);
    let mut batches = Vec::new();
    let mut quarantined = Vec::new();

    for entry in manifest.files() {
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
/// the bytes decoded are the same bytes.
fn read_verified_file(
    path: &Path,
    expected_rows: u64,
    expected_sha256: &str,
    verify: Verify,
    contract: &Schema,
    only: Option<StringEq<'_>>,
) -> Result<Vec<RecordBatch>, QuarantineReason> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(QuarantineReason::Missing);
        }
        Err(err) => return Err(QuarantineReason::Unreadable(format!("open failed: {err}"))),
    };

    if verify == Verify::Sha256 {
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
    }

    let builder = ParquetRecordBatchReaderBuilder::try_new(file)
        .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
    let found = builder.schema().clone();
    schema::compare_fields(contract, &found, &path.display().to_string())
        .map_err(|err| QuarantineReason::SchemaMismatch(err.to_string()))?;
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

/// The rows of a verified file's open reader where `only` holds: the row
/// count checked against the file's metadata, the row groups whose
/// statistics exclude the value skipped, the others decoded and filtered.
fn read_matching(
    builder: ParquetRecordBatchReaderBuilder<File>,
    expected_rows: u64,
    only: StringEq<'_>,
) -> Result<Vec<RecordBatch>, QuarantineReason> {
    use arrow::array::{BooleanArray, Scalar, StringArray};
    use arrow::compute::filter_record_batch;
    use arrow::compute::kernels::cmp::eq;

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
    let groups: Vec<usize> = metadata
        .row_groups()
        .iter()
        .enumerate()
        .filter(|(_, group)| {
            let Some(stats) = group.column(leaf).statistics() else {
                return true;
            };
            match (stats.min_bytes_opt(), stats.max_bytes_opt()) {
                (Some(min), Some(max)) => min <= value && value <= max,
                _ => true,
            }
        })
        .map(|(index, _)| index)
        .collect();
    let reader = builder
        .with_row_groups(groups)
        .build()
        .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
    let wanted = Scalar::new(StringArray::from(vec![only.value]));
    let mut batches = Vec::new();
    for batch in reader {
        let batch = batch.map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
        let column = batch
            .column_by_name(only.column)
            .ok_or_else(|| QuarantineReason::Unreadable(format!("no column {}", only.column)))?;
        let keep: BooleanArray =
            eq(column, &wanted).map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
        let kept = filter_record_batch(&batch, &keep)
            .map_err(|err| QuarantineReason::Unreadable(err.to_string()))?;
        if kept.num_rows() > 0 {
            batches.push(kept);
        }
    }
    Ok(batches)
}
