//! `legacy_attestation.v1` — an administrator's sealed account of the
//! scheduled-task store, and the rule that decides whether it still applies.
//!
//! Task Scheduler writes its own DACL onto every definition it registers
//! (`SYSTEM`, `Administrators` and `NT TASK\<task>` only, inheritance blocked)
//! and re-applies it, so granting read on `%SystemRoot%\System32\Tasks` does
//! not make every definition readable by an ordinary account. Measured on this
//! machine after such a grant: 296 definitions, 233 readable, 63 refused.
//!
//! `LegacyScan` may not read those refusals as "no marker found"
//! (`GPT-AUTO-CHECK-0056` P0-6), and this module is the alternative to the one
//! thing that would be worse — a hidden allow list that simply stops asking.
//! An administrator runs `stockctl legacy-attest` once; it reads **every**
//! definition or fails, and seals what it read. Afterwards an ordinary scan
//! that is refused a definition may treat it as observed only when the seal
//! accounts for *exactly* that definition, by the identity a non-administrator
//! can still see: its path, its byte size and its last-write time, all of which
//! come from the directory enumeration itself rather than from opening the
//! file.
//!
//! What the seal therefore cannot survive, by construction: a definition
//! appearing that it never accounted for, a sealed definition changing size or
//! last-write time (a Windows Update servicing its own tasks does this), a
//! different marker list, a different store, a different host, or any edit to
//! the document itself. Each of those puts the scan back to
//! `legacy_scan_incomplete`, and the answer is to re-seal as an administrator —
//! never to widen what the scan is willing to skip.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Schema identity of the sealed document.
pub const SCHEMA: &str = "legacy_attestation.v1";

/// File name under the state directory. Fixed by convention rather than
/// declared in a configuration: a seal an operator could point elsewhere would
/// be one more thing to substitute.
pub const FILE_NAME: &str = "legacy_attestation.v1.json";

/// What an account that cannot read a definition can still observe about it.
///
/// Every field here comes from the directory walk (`DirEntry::metadata`), which
/// answers from the enumeration data and never opens the file — the reason this
/// identity is available on exactly the definitions whose bytes are refused.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileIdentity {
    /// Full path of the definition.
    pub path: PathBuf,
    /// Size in bytes.
    pub size_bytes: u64,
    /// Last write time, Unix nanoseconds.
    pub modified_unix_ns: i64,
}

impl FileIdentity {
    /// Whether two identities name the same file in the same state.
    ///
    /// Paths are compared case-insensitively with a single separator spelling,
    /// because Windows resolves them that way and a seal written from one
    /// spelling must still match a scan that walked the other.
    pub fn same(&self, other: &FileIdentity) -> bool {
        self.size_bytes == other.size_bytes
            && self.modified_unix_ns == other.modified_unix_ns
            && comparable(&self.path) == comparable(&other.path)
    }
}

/// One sealed definition: the identity an ordinary account sees, the digest of
/// the bytes the administrator read, and the marker verdict on those bytes.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SealedFile {
    /// Full path of the definition.
    pub path: PathBuf,
    /// Size in bytes at the time of sealing.
    pub size_bytes: u64,
    /// Last write time at the time of sealing, Unix nanoseconds.
    pub modified_unix_ns: i64,
    /// SHA-256 of the definition's bytes, lower-case hex.
    pub sha256: String,
    /// The retired-daemon marker those bytes carried, if any. `None` is the
    /// only verdict that lets a scan treat the definition as clean.
    pub marker: Option<String>,
}

impl SealedFile {
    /// The identity half, for comparison against a scan's observation.
    pub fn identity(&self) -> FileIdentity {
        FileIdentity {
            path: self.path.clone(),
            size_bytes: self.size_bytes,
            modified_unix_ns: self.modified_unix_ns,
        }
    }
}

/// The sealed document.
///
/// `files` accounts for **every** definition in the store, not only the ones an
/// ordinary account is refused: an administrator cannot know which definitions
/// another account will be denied, so the only honest seal is a complete one.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Attestation {
    /// Must be [`SCHEMA`].
    pub schema: String,
    /// When the administrator read the store, Unix nanoseconds.
    pub attested_at_ns: i64,
    /// Host this seal was taken on. A seal is not portable between machines.
    pub host_fingerprint: String,
    /// Store root that was read.
    pub task_store: PathBuf,
    /// Digest of the marker list the verdicts were computed against.
    pub markers_sha256: String,
    /// Every definition in the store, sorted by path.
    pub files: Vec<SealedFile>,
    /// Digest of everything above. A document whose body and seal disagree is
    /// refused rather than repaired.
    pub sealed_sha256: String,
}

impl Attestation {
    /// Seals `files` taken from `task_store` against `markers`.
    ///
    /// The input is sorted and the digest computed here, so a caller cannot
    /// produce a document whose `sealed_sha256` was not derived from its body.
    pub fn seal(
        task_store: &Path,
        markers: &[String],
        mut files: Vec<SealedFile>,
        attested_at_ns: i64,
    ) -> Attestation {
        files.sort_by_key(|file| comparable(&file.path));
        let mut document = Attestation {
            schema: SCHEMA.to_string(),
            attested_at_ns,
            host_fingerprint: crate::local::host_fingerprint(),
            task_store: task_store.to_path_buf(),
            markers_sha256: markers_digest(markers),
            files,
            sealed_sha256: String::new(),
        };
        document.sealed_sha256 = document.digest();
        document
    }

    /// Digest of the document body, excluding the seal itself.
    ///
    /// Framed length-free but NUL-separated over a fixed field order, so no two
    /// different bodies can produce the same bytes by rearranging their content.
    fn digest(&self) -> String {
        let mut digest = Sha256::new();
        let mut field = |bytes: &[u8]| {
            digest.update(bytes);
            digest.update([0]);
        };
        field(self.schema.as_bytes());
        field(&self.attested_at_ns.to_le_bytes());
        field(self.host_fingerprint.as_bytes());
        field(self.task_store.as_os_str().as_encoded_bytes());
        field(self.markers_sha256.as_bytes());
        field(
            &u64::try_from(self.files.len())
                .unwrap_or(u64::MAX)
                .to_le_bytes(),
        );
        for file in &self.files {
            field(file.path.as_os_str().as_encoded_bytes());
            field(&file.size_bytes.to_le_bytes());
            field(&file.modified_unix_ns.to_le_bytes());
            field(file.sha256.as_bytes());
            field(file.marker.as_deref().unwrap_or_default().as_bytes());
            field(&[u8::from(file.marker.is_some())]);
        }
        hex::encode(digest.finalize())
    }

    /// The sealed entries that account for `unreadable`, or why they do not.
    ///
    /// `unreadable` is what this scan was refused **now**. A sealed definition
    /// that has since become readable is not required to appear: the scan read
    /// its bytes and judged them directly, which is more observation than the
    /// seal offered, never less.
    ///
    /// # Errors
    ///
    /// One line naming the first reason this seal does not apply, for
    /// publication in `legacy.attested` and in the supervisor's refusal.
    pub fn accounts_for<'a>(
        &'a self,
        task_store: &Path,
        markers: &[String],
        unreadable: &[FileIdentity],
    ) -> Result<Vec<&'a SealedFile>, String> {
        if self.schema != SCHEMA {
            return Err(format!(
                "{FILE_NAME} declares schema `{}`, not {SCHEMA}",
                self.schema
            ));
        }
        if self.sealed_sha256 != self.digest() {
            return Err(format!("{FILE_NAME} does not match its own seal digest"));
        }
        let host = crate::local::host_fingerprint();
        if self.host_fingerprint != host {
            return Err(format!(
                "{FILE_NAME} was sealed on `{}`, not on `{host}`",
                self.host_fingerprint
            ));
        }
        if self.markers_sha256 != markers_digest(markers) {
            return Err(format!(
                "{FILE_NAME} was sealed against a different legacy_markers list"
            ));
        }
        if comparable(&self.task_store) != comparable(task_store) {
            return Err(format!(
                "{FILE_NAME} was sealed against `{}`, not `{}`",
                self.task_store.display(),
                task_store.display()
            ));
        }
        for file in &self.files {
            if file.sha256.len() != 64
                || !file
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(format!(
                    "{FILE_NAME} carries no content digest for `{}`",
                    file.path.display()
                ));
            }
        }
        let mut accounted = Vec::with_capacity(unreadable.len());
        for observed in unreadable {
            let sealed = self
                .files
                .iter()
                .find(|file| file.identity().same(observed));
            match sealed {
                Some(file) => accounted.push(file),
                None => {
                    return Err(format!(
                        "`{}` ({} bytes, mtime {}) is not the definition {FILE_NAME} sealed; \
                         re-seal as an administrator",
                        observed.path.display(),
                        observed.size_bytes,
                        observed.modified_unix_ns
                    ));
                }
            }
        }
        Ok(accounted)
    }
}

/// Digest of the marker list a seal's verdicts were computed against.
///
/// Widening `legacy_markers` therefore invalidates every seal: the verdicts in
/// it were reached without looking for the new fragment.
pub fn markers_digest(markers: &[String]) -> String {
    let mut digest = Sha256::new();
    for marker in markers {
        digest.update(marker.as_bytes());
        digest.update([0]);
    }
    hex::encode(digest.finalize())
}

/// One spelling for both sides of a path comparison.
fn comparable(path: &Path) -> String {
    path.as_os_str()
        .to_string_lossy()
        .to_lowercase()
        .replace('/', "\\")
}

/// `<state-dir>/legacy_attestation.v1.json`.
pub fn path(state_dir: &Path) -> PathBuf {
    state_dir.join(FILE_NAME)
}

/// Reads the seal, if one was ever written.
///
/// # Errors
///
/// One line naming why an existing document could not be used. An absent
/// document is `Ok(None)`: not having sealed is a different operator action
/// from having sealed something unusable.
pub fn read(state_dir: &Path) -> Result<Option<Attestation>, String> {
    let file = path(state_dir);
    let bytes = match std::fs::read(&file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|error| format!("{}: {error}", file.display()))
}

/// Writes the seal so a reader sees either the previous document or this one.
///
/// # Errors
///
/// The OS error from creating, writing, syncing or renaming.
pub fn write(state_dir: &Path, document: &Attestation) -> io::Result<PathBuf> {
    use std::io::Write;
    let final_path = path(state_dir);
    std::fs::create_dir_all(state_dir)?;
    let staging = state_dir.join(format!(".{FILE_NAME}.tmp-{}", std::process::id()));
    let body = serde_json::to_vec_pretty(document).map_err(io::Error::other)?;
    {
        let mut file = std::fs::File::create(&staging)?;
        file.write_all(&body)?;
        file.sync_all()?;
    }
    std::fs::rename(&staging, &final_path)?;
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sealed(path: &str, size: u64, modified: i64, marker: Option<&str>) -> SealedFile {
        SealedFile {
            path: PathBuf::from(path),
            size_bytes: size,
            modified_unix_ns: modified,
            sha256: "a".repeat(64),
            marker: marker.map(str::to_string),
        }
    }

    fn identity(path: &str, size: u64, modified: i64) -> FileIdentity {
        FileIdentity {
            path: PathBuf::from(path),
            size_bytes: size,
            modified_unix_ns: modified,
        }
    }

    fn markers() -> Vec<String> {
        vec!["stockbot.app.runner".to_string()]
    }

    fn document() -> Attestation {
        Attestation::seal(
            Path::new("C:\\Windows\\System32\\Tasks"),
            &markers(),
            vec![
                sealed("C:\\Windows\\System32\\Tasks\\Microsoft\\B", 20, 200, None),
                sealed("C:\\Windows\\System32\\Tasks\\A", 10, 100, None),
            ],
            42,
        )
    }

    const STORE: &str = "C:\\Windows\\System32\\Tasks";

    /// The seal applies to exactly what it accounted for, and to nothing that
    /// arrived, changed or was sealed elsewhere.
    #[test]
    fn a_seal_accounts_only_for_the_definitions_it_sealed() {
        let document = document();
        assert_eq!(
            document.files[0].path,
            PathBuf::from("C:\\Windows\\System32\\Tasks\\A")
        );
        let accounted = document
            .accounts_for(
                Path::new(STORE),
                &markers(),
                &[identity("C:\\Windows\\System32\\Tasks\\A", 10, 100)],
            )
            .expect("the sealed definition is accounted for");
        assert_eq!(accounted.len(), 1);
        assert_eq!(accounted[0].marker, None);

        // Nothing refused at all still verifies: the seal simply covers nothing.
        assert!(
            document
                .accounts_for(Path::new(STORE), &markers(), &[])
                .is_ok()
        );

        // A definition the seal never accounted for.
        let reason = document
            .accounts_for(
                Path::new(STORE),
                &markers(),
                &[identity("C:\\Windows\\System32\\Tasks\\New", 10, 100)],
            )
            .expect_err("an unsealed definition is not accounted for");
        assert!(reason.contains("New"), "{reason}");

        // The same path with different bytes behind it.
        for changed in [
            identity("C:\\Windows\\System32\\Tasks\\A", 11, 100),
            identity("C:\\Windows\\System32\\Tasks\\A", 10, 101),
        ] {
            assert!(
                document
                    .accounts_for(Path::new(STORE), &markers(), &[changed])
                    .is_err(),
                "a changed definition must not be covered by its old seal"
            );
        }

        // A different store, a different marker list, a different host.
        assert!(
            document
                .accounts_for(Path::new("C:\\Other\\Tasks"), &markers(), &[])
                .is_err()
        );
        assert!(
            document
                .accounts_for(
                    Path::new(STORE),
                    &[
                        "stockbot.app.runner".to_string(),
                        "us_order_runner".to_string()
                    ],
                    &[]
                )
                .is_err()
        );
        let mut foreign = document.clone();
        foreign.host_fingerprint = "somewhere-else".to_string();
        foreign.sealed_sha256 = foreign.digest();
        assert!(
            foreign
                .accounts_for(Path::new(STORE), &markers(), &[])
                .is_err()
        );
    }

    /// Editing the body without re-deriving the digest is refused, and so is a
    /// digest that was never derived from any body.
    #[test]
    fn a_tampered_seal_is_refused() {
        let mut tampered = document();
        tampered.files[0].marker = None;
        tampered.files[0].size_bytes = 999;
        let reason = tampered
            .accounts_for(Path::new(STORE), &markers(), &[])
            .expect_err("an edited body no longer matches its seal");
        assert!(reason.contains("seal digest"), "{reason}");

        let mut empty = document();
        empty.sealed_sha256 = String::new();
        assert!(
            empty
                .accounts_for(Path::new(STORE), &markers(), &[])
                .is_err()
        );

        let mut wrong_schema = document();
        wrong_schema.schema = "legacy_attestation.v2".to_string();
        wrong_schema.sealed_sha256 = wrong_schema.digest();
        let reason = wrong_schema
            .accounts_for(Path::new(STORE), &markers(), &[])
            .expect_err("another schema is not this contract");
        assert!(reason.contains("schema"), "{reason}");
    }

    /// Every sealed verdict must be content-addressed: a "clean" verdict with
    /// no digest behind it is an assertion, not evidence.
    #[test]
    fn a_verdict_without_a_content_digest_is_refused() {
        let mut document = document();
        document.files[0].sha256 = "not a digest".to_string();
        document.sealed_sha256 = document.digest();
        let reason = document
            .accounts_for(Path::new(STORE), &markers(), &[])
            .expect_err("a verdict needs the digest of what was judged");
        assert!(reason.contains("content digest"), "{reason}");
    }

    /// The digest changes with every axis of the body, so no two different
    /// seals share one.
    #[test]
    fn every_sealed_axis_changes_the_digest() {
        let base = document();
        let mut variants = Vec::new();
        let mut attested_at = base.clone();
        attested_at.attested_at_ns = 43;
        variants.push(attested_at);
        let mut marker = base.clone();
        marker.files[0].marker = Some("stockbot.app.runner".to_string());
        variants.push(marker);
        let mut size = base.clone();
        size.files[1].size_bytes = 21;
        variants.push(size);
        let mut modified = base.clone();
        modified.files[1].modified_unix_ns = 201;
        variants.push(modified);
        let mut sha = base.clone();
        sha.files[0].sha256 = "b".repeat(64);
        variants.push(sha);
        let mut dropped = base.clone();
        dropped.files.pop();
        variants.push(dropped);
        for variant in variants {
            assert_ne!(
                variant.digest(),
                base.sealed_sha256,
                "a changed body must not keep the old digest"
            );
        }
    }

    #[test]
    fn a_seal_round_trips_through_the_state_directory() {
        let directory = std::env::temp_dir().join(format!("attestation-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        assert_eq!(read(&directory).unwrap(), None);
        let document = document();
        let written = write(&directory, &document).unwrap();
        assert_eq!(written, path(&directory));
        assert_eq!(read(&directory).unwrap().as_ref(), Some(&document));
        std::fs::write(&written, b"{ not json").unwrap();
        assert!(
            read(&directory).is_err(),
            "a corrupt seal is not an absent seal"
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
