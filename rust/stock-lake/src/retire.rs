//! Retiring a partition (2026-10-15, lead 6e — the sec_nport year partitions
//! after their move to filing-quarter partitions).
//!
//! A commit cannot empty a partition ([`LakeError::EmptyCommit`]: an empty
//! generation would read as "the source produced nothing"), so a partition whose
//! rows moved elsewhere is closed by its own operation: a `RETIRED` marker
//! ([`RetiredMarker`]) written under the partition lock, only while `CURRENT` is
//! the generation the caller verified. From then on
//!
//! * a named read ([`crate::reader::read_partition`], `read_partition_where`,
//!   `read_generation`, `visit_partition`) refuses with
//!   [`LakeError::Retired`] — the rows are in the successors the marker names;
//! * a commit (and so a compaction) refuses the same way;
//! * a reader that lists partitions skips it ([`is_retired`]);
//! * gc may collect every generation, `CURRENT` included
//!   ([`crate::compaction::gc_retired`]) — the marker stays, as the record of
//!   what was retired and when.
//!
//! The marker is never removed and never rewritten: retiring again at the same
//! generation with the same successors returns the marker that is there, any
//! other retire of the partition is refused.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::LakeError;
use crate::layout::{self, PartitionLock};

/// The marker's schema.
pub const RETIRED_SCHEMA: &str = "lake_partition_retired.v1";

/// The `RETIRED` marker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetiredMarker {
    /// [`RETIRED_SCHEMA`].
    pub schema: String,
    /// Dataset of the partition.
    pub dataset: String,
    /// The partition below the dataset.
    pub partition: String,
    /// The generation `CURRENT` named when it was retired.
    pub retired_generation: u64,
    /// When the marker was written.
    pub retired_at_ns: i64,
    /// Who retired it.
    pub writer_id: String,
    /// Why, in a line.
    pub reason: String,
    /// The partitions (below the same dataset) its rows went to.
    pub successors: Vec<String>,
}

/// Everything [`retire_partition`] needs.
#[derive(Clone, Copy, Debug)]
pub struct RetireRequest<'a> {
    /// Lake root.
    pub root: &'a Path,
    /// Dataset directory.
    pub dataset: &'a str,
    /// Partition below the dataset.
    pub partition: &'a str,
    /// The generation the caller verified the move against; `CURRENT` must
    /// still name it.
    pub generation: u64,
    /// The partitions its rows went to (at least one, none of them itself).
    pub successors: &'a [String],
    /// Who retires it.
    pub writer_id: &'a str,
    /// Why.
    pub reason: &'a str,
    /// The marker's clock.
    pub now_ns: i64,
}

/// Writes the `RETIRED` marker of `request.partition` (module doc).
///
/// # Errors
///
/// * [`LakeError::NotCommitted`] — nothing was ever committed there.
/// * [`LakeError::GenerationConflict`] — `CURRENT` is not `request.generation`
///   (something committed after the caller verified it).
/// * [`LakeError::Retired`] — retired before, at another generation or towards
///   other successors.
/// * An argument the layout refuses, the lock, or the write.
pub fn retire_partition(request: &RetireRequest<'_>) -> Result<RetiredMarker, LakeError> {
    layout::check_name("writer_id", request.writer_id)?;
    if request.successors.is_empty() {
        return Err(LakeError::InvalidArgument {
            field: "successors".to_string(),
            reason: "a retired partition names where its rows went".to_string(),
        });
    }
    for successor in request.successors {
        layout::check_relative("successors", successor)?;
        if successor == request.partition {
            return Err(LakeError::InvalidArgument {
                field: "successors".to_string(),
                reason: format!("{successor:?} is the partition being retired"),
            });
        }
    }
    if request.reason.trim().is_empty() {
        return Err(LakeError::InvalidArgument {
            field: "reason".to_string(),
            reason: "a retirement says why".to_string(),
        });
    }
    let partition_dir = layout::partition_dir(request.root, request.dataset, request.partition)?;
    let lock = PartitionLock::acquire(&partition_dir, request.writer_id, layout::LOCK_WAIT)?;
    let marker = RetiredMarker {
        schema: RETIRED_SCHEMA.to_string(),
        dataset: request.dataset.to_string(),
        partition: request.partition.to_string(),
        retired_generation: request.generation,
        retired_at_ns: request.now_ns,
        writer_id: request.writer_id.to_string(),
        reason: request.reason.to_string(),
        successors: request.successors.to_vec(),
    };
    if let Some(held) = read_marker(&partition_dir)? {
        drop(lock);
        if held.retired_generation == marker.retired_generation
            && held.successors == marker.successors
        {
            return Ok(held);
        }
        return Err(retired_error(&held));
    }
    match layout::read_current(&partition_dir)? {
        None => {
            return Err(LakeError::NotCommitted {
                dataset: request.dataset.to_string(),
                partition: request.partition.to_string(),
            });
        }
        Some(current) if current != request.generation => {
            return Err(LakeError::GenerationConflict {
                expected: request.generation,
                found: Some(current),
                quarantined: None,
                single_writer_violation: false,
            });
        }
        Some(_) => {}
    }
    let mut bytes =
        serde_json::to_vec_pretty(&marker).map_err(|err| LakeError::InvalidArgument {
            field: "marker".to_string(),
            reason: err.to_string(),
        })?;
    bytes.push(b'\n');
    let staging = partition_dir.join(layout::RETIRED_TMP_FILE);
    lock.verify()?;
    layout::write_sync(&staging, &bytes)?;
    lock.verify()?;
    layout::rename(&staging, &layout::retired_path(&partition_dir))?;
    drop(lock);
    Ok(marker)
}

/// The marker of the partition at `partition_dir`, if retired.
///
/// # Errors
///
/// A marker that cannot be read or is not this schema's
/// ([`LakeError::CorruptRetired`]) — never read as "not retired".
pub fn read_marker(partition_dir: &Path) -> Result<Option<RetiredMarker>, LakeError> {
    let path = layout::retired_path(partition_dir);
    let raw = match std::fs::read(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(LakeError::io(&path, err)),
    };
    let marker: RetiredMarker =
        serde_json::from_slice(&raw).map_err(|err| LakeError::CorruptRetired {
            path: path.display().to_string(),
            reason: err.to_string(),
        })?;
    if marker.schema != RETIRED_SCHEMA {
        return Err(LakeError::CorruptRetired {
            path: path.display().to_string(),
            reason: format!("schema {:?}, not {RETIRED_SCHEMA}", marker.schema),
        });
    }
    Ok(Some(marker))
}

/// Whether the partition at `partition_dir` carries a `RETIRED` marker — for a
/// reader that lists partitions and skips the retired ones. A marker that
/// exists counts, readable or not.
pub fn is_retired(partition_dir: &Path) -> bool {
    layout::retired_path(partition_dir).is_file()
}

/// [`LakeError::Retired`] when the partition at `partition_dir` carries a marker.
pub(crate) fn refuse_if_retired(partition_dir: &Path) -> Result<(), LakeError> {
    match read_marker(partition_dir)? {
        Some(marker) => Err(retired_error(&marker)),
        None => Ok(()),
    }
}

fn retired_error(marker: &RetiredMarker) -> LakeError {
    LakeError::Retired {
        dataset: marker.dataset.clone(),
        partition: marker.partition.clone(),
        generation: marker.retired_generation,
        successors: marker.successors.join(","),
    }
}
