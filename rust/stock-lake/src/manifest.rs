//! The generation manifest — the only thing that decides what a reader sees.
//!
//! Shape is `plan/impl/IMP-50-DATA.md` §6 plus a self-digest:
//!
//! ```json
//! {
//!   "dataset": "bars",
//!   "partition": "market=KR/tf=D1/period=2026-09",
//!   "generation": 42,
//!   "schema_version": "bars.v1",
//!   "files": [{"path": "part-0000.parquet", "sha256": "...", "rows": 8500, "bytes": 401234}],
//!   "committed_at_ns": 1790000000000000000,
//!   "source_revisions": ["krx:2026-09-20T18:10:00Z"],
//!   "writer_id": "ingest-kr",
//!   "manifest_sha256": "..."
//! }
//! ```
//!
//! `manifest_sha256` covers the other eight fields, serialized in declaration
//! order. It answers a different question from the per-file digests: those say
//! "this Parquet file is the one that was written", the manifest digest says
//! "this list of files is the one that was committed". Without it a truncated
//! manifest could still parse and would silently shrink a partition.
//!
//! Fields are private and deserialization goes through
//! `#[serde(try_from = "...")]`, so **every** `GenerationManifest` that exists
//! has passed [`GenerationManifest::validate`] — there is no struct literal and
//! no `serde_json::from_slice` that can produce an unchecked one.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::LakeError;
use crate::layout;

/// One Parquet file inside a generation directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "FileEntryWire")]
pub struct FileEntry {
    path: String,
    sha256: String,
    rows: u64,
    bytes: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileEntryWire {
    path: String,
    sha256: String,
    rows: u64,
    bytes: u64,
}

impl TryFrom<FileEntryWire> for FileEntry {
    type Error = LakeError;

    fn try_from(wire: FileEntryWire) -> Result<Self, Self::Error> {
        FileEntry::new(wire.path, wire.sha256, wire.rows, wire.bytes)
    }
}

impl FileEntry {
    /// Builds a validated entry.
    pub fn new(
        path: impl Into<String>,
        sha256: impl Into<String>,
        rows: u64,
        bytes: u64,
    ) -> Result<Self, LakeError> {
        let entry = FileEntry {
            path: path.into(),
            sha256: sha256.into(),
            rows,
            bytes,
        };
        entry.validate()?;
        Ok(entry)
    }

    /// File name relative to `<partition>/gen-<n>/`, e.g. `part-0000.parquet`.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Lowercase hex sha256 of the file bytes.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }

    /// Rows in the file.
    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// Size of the file in bytes.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    fn validate(&self) -> Result<(), LakeError> {
        layout::check_name("files[].path", &self.path)?;
        check_sha256("files[].sha256", &self.sha256)?;
        if self.rows == 0 {
            return Err(LakeError::InvalidManifest {
                reason: format!(
                    "file {} records 0 rows; an empty file is not a fact worth committing",
                    self.path
                ),
            });
        }
        if self.bytes == 0 {
            return Err(LakeError::InvalidManifest {
                reason: format!("file {} records 0 bytes", self.path),
            });
        }
        Ok(())
    }
}

/// Everything needed to seal a manifest. Separate from [`GenerationManifest`] so
/// the sealed value can only come from [`GenerationManifest::seal`] or from
/// parsing, never from a struct literal that skipped validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestDraft {
    /// Logical dataset (`bars`, `features`, `candidates`, `decisions`).
    pub dataset: String,
    /// Partition path below the dataset, `/` separated.
    pub partition: String,
    /// Generation number, 1-based and strictly increasing.
    pub generation: u64,
    /// Schema contract version this generation was written against.
    pub schema_version: String,
    /// Data files, in read order.
    pub files: Vec<FileEntry>,
    /// Wall clock of the commit, nanoseconds since the unix epoch.
    pub committed_at_ns: i64,
    /// Upstream revisions this generation was derived from.
    pub source_revisions: Vec<String>,
    /// Who wrote it.
    pub writer_id: String,
}

/// A sealed, self-verifying generation manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ManifestWire")]
pub struct GenerationManifest {
    dataset: String,
    partition: String,
    generation: u64,
    schema_version: String,
    files: Vec<FileEntry>,
    committed_at_ns: i64,
    source_revisions: Vec<String>,
    writer_id: String,
    manifest_sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestWire {
    dataset: String,
    partition: String,
    generation: u64,
    schema_version: String,
    files: Vec<FileEntry>,
    committed_at_ns: i64,
    source_revisions: Vec<String>,
    writer_id: String,
    manifest_sha256: String,
}

impl TryFrom<ManifestWire> for GenerationManifest {
    type Error = LakeError;

    fn try_from(wire: ManifestWire) -> Result<Self, Self::Error> {
        let manifest = GenerationManifest {
            dataset: wire.dataset,
            partition: wire.partition,
            generation: wire.generation,
            schema_version: wire.schema_version,
            files: wire.files,
            committed_at_ns: wire.committed_at_ns,
            source_revisions: wire.source_revisions,
            writer_id: wire.writer_id,
            manifest_sha256: wire.manifest_sha256,
        };
        manifest.validate()?;
        Ok(manifest)
    }
}

/// The digest input. Field order is the declaration order above; `serde_json`
/// emits struct fields in that order, so the bytes are reproducible.
#[derive(Serialize)]
struct ManifestBody<'a> {
    dataset: &'a str,
    partition: &'a str,
    generation: u64,
    schema_version: &'a str,
    files: &'a [FileEntry],
    committed_at_ns: i64,
    source_revisions: &'a [String],
    writer_id: &'a str,
}

impl GenerationManifest {
    /// Seals a draft: validates it, then computes `manifest_sha256`.
    pub fn seal(draft: ManifestDraft) -> Result<Self, LakeError> {
        let mut manifest = GenerationManifest {
            dataset: draft.dataset,
            partition: draft.partition,
            generation: draft.generation,
            schema_version: draft.schema_version,
            files: draft.files,
            committed_at_ns: draft.committed_at_ns,
            source_revisions: draft.source_revisions,
            writer_id: draft.writer_id,
            manifest_sha256: String::new(),
        };
        manifest.validate_body()?;
        manifest.manifest_sha256 = manifest.body_digest()?;
        Ok(manifest)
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

    /// Data files, in read order.
    pub fn files(&self) -> &[FileEntry] {
        &self.files
    }

    /// Commit wall clock, nanoseconds since the unix epoch.
    pub fn committed_at_ns(&self) -> i64 {
        self.committed_at_ns
    }

    /// Upstream revisions. Uninterpreted strings: nothing in this crate reads
    /// their content.
    pub fn source_revisions(&self) -> &[String] {
        &self.source_revisions
    }

    /// Writer identity.
    pub fn writer_id(&self) -> &str {
        &self.writer_id
    }

    /// Lowercase hex sha256 over the eight body fields.
    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }

    /// Total rows across every file.
    pub fn total_rows(&self) -> u64 {
        self.files.iter().map(|file| file.rows).sum()
    }

    /// Total bytes across every file.
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|file| file.bytes).sum()
    }

    /// Serializes the sealed manifest as the bytes written to disk.
    pub fn to_json_bytes(&self) -> Result<Vec<u8>, LakeError> {
        let mut bytes =
            serde_json::to_vec_pretty(self).map_err(|err| LakeError::InvalidManifest {
                reason: format!("serialization failed: {err}"),
            })?;
        bytes.push(b'\n');
        Ok(bytes)
    }

    /// Refuses a manifest that does not move the partition forward.
    ///
    /// Structural validity is not enough: a manifest for generation 41 is a
    /// perfectly well formed document, and publishing it over a committed
    /// generation 42 would silently roll the partition back a day.
    pub fn check_supersedes(&self, current: Option<u64>) -> Result<(), LakeError> {
        match current {
            Some(current) if self.generation <= current => Err(LakeError::GenerationRegression {
                generation: self.generation,
                current: Some(current),
            }),
            _ => Ok(()),
        }
    }

    /// Fail-closed schema compatibility for this manifest's dataset.
    pub fn check_schema_known(&self) -> Result<(), LakeError> {
        crate::schema::check_schema_version(&self.dataset, &self.schema_version)
    }

    /// Refuses a manifest that belongs to a different partition, which is what
    /// a copied or misplaced manifest looks like.
    pub fn check_belongs_to(&self, dataset: &str, partition: &str) -> Result<(), LakeError> {
        if self.dataset == dataset && self.partition == partition {
            Ok(())
        } else {
            Err(LakeError::ManifestPartitionMismatch {
                expected: format!("{dataset}/{partition}"),
                found: format!("{}/{}", self.dataset, self.partition),
            })
        }
    }

    /// Structural rules that do not involve the digest.
    fn validate_body(&self) -> Result<(), LakeError> {
        layout::check_name("dataset", &self.dataset)?;
        layout::check_relative("partition", &self.partition)?;
        layout::check_name("writer_id", &self.writer_id)?;
        if self.schema_version.trim().is_empty() {
            return Err(LakeError::InvalidManifest {
                reason: "schema_version must not be blank".to_string(),
            });
        }
        if self.generation == 0 {
            return Err(LakeError::InvalidManifest {
                reason: "generation must be >= 1; 0 means 'never committed'".to_string(),
            });
        }
        if self.files.is_empty() {
            return Err(LakeError::InvalidManifest {
                reason: "a committed generation must list at least one file".to_string(),
            });
        }
        for file in &self.files {
            file.validate()?;
        }
        for (index, file) in self.files.iter().enumerate() {
            if let Some(earlier) = self.files[..index].iter().find(|f| f.path == file.path) {
                return Err(LakeError::InvalidManifest {
                    reason: format!("duplicate file path {}", earlier.path),
                });
            }
        }
        for revision in &self.source_revisions {
            if revision.trim().is_empty() {
                return Err(LakeError::InvalidManifest {
                    reason: "source_revisions must not contain blank entries".to_string(),
                });
            }
        }
        Ok(())
    }

    /// Full validation: structure plus the self-digest.
    pub fn validate(&self) -> Result<(), LakeError> {
        self.validate_body()?;
        check_sha256("manifest_sha256", &self.manifest_sha256)?;
        let computed = self.body_digest()?;
        if computed != self.manifest_sha256 {
            return Err(LakeError::ManifestChecksum {
                recorded: self.manifest_sha256.clone(),
                computed,
            });
        }
        Ok(())
    }

    fn body_digest(&self) -> Result<String, LakeError> {
        let body = ManifestBody {
            dataset: &self.dataset,
            partition: &self.partition,
            generation: self.generation,
            schema_version: &self.schema_version,
            files: &self.files,
            committed_at_ns: self.committed_at_ns,
            source_revisions: &self.source_revisions,
            writer_id: &self.writer_id,
        };
        let bytes = serde_json::to_vec(&body).map_err(|err| LakeError::InvalidManifest {
            reason: format!("digest serialization failed: {err}"),
        })?;
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        Ok(hex::encode(hasher.finalize()))
    }
}

/// Parses and validates manifest bytes. This is the only ingress for a manifest
/// that came from disk.
impl TryFrom<&[u8]> for GenerationManifest {
    type Error = LakeError;

    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        serde_json::from_slice(bytes).map_err(|err| LakeError::ManifestJson {
            path: "<bytes>".to_string(),
            reason: err.to_string(),
        })
    }
}

/// Reads and validates the manifest at `path`.
pub fn read_manifest(path: &Path) -> Result<GenerationManifest, LakeError> {
    crate::opens::note(path, crate::opens::Open::Manifest);
    let bytes = std::fs::read(path).map_err(|err| LakeError::io(path, err))?;
    serde_json::from_slice(&bytes).map_err(|err| LakeError::ManifestJson {
        path: path.display().to_string(),
        reason: err.to_string(),
    })
}

/// Writes the sealed manifest into the reservation file this commit already
/// holds, leaving the publishing rename to the caller so a fail point can sit
/// between the two.
///
/// Re-validates first: the reservation proves the generation number is ours, not
/// that the bytes about to be written are well formed.
pub fn write_manifest_tmp(
    reservation: &Path,
    manifest: &GenerationManifest,
) -> Result<(), LakeError> {
    manifest.validate()?;
    layout::write_sync(reservation, &manifest.to_json_bytes()?)
}

/// 64 lowercase hex characters, nothing else. An uppercase or truncated digest
/// is a different string and would never match, so it is refused at the door.
fn check_sha256(field: &str, value: &str) -> Result<(), LakeError> {
    let ok = value.len() == 64
        && value
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
    if ok {
        Ok(())
    } else {
        Err(LakeError::InvalidManifest {
            reason: format!("{field} must be 64 lowercase hex characters, found {value:?}"),
        })
    }
}
