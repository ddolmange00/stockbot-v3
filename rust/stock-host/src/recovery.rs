//! SQLite online-backup/restore drill adapter. It can only operate below a new
//! private temporary root it created. No production destination or overwrite API.
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::{
    Connection, OpenFlags,
    backup::{Backup, StepResult},
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use stock_domain::error::DomainError;
use stock_runtime::release::ReleaseBundleIdentity;

use crate::service::{HostError, Result};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReplayEvidence {
    pub replay_hash: String,
    pub decision_hash: String,
    pub transitions: u64,
}

impl ReplayEvidence {
    fn verify(&self) -> Result<()> {
        if self.transitions == 0
            || [&self.replay_hash, &self.decision_hash]
                .iter()
                .any(|hash| ReleaseBundleIdentity::new((*hash).clone()).is_err())
        {
            return Err(HostError::Contract(
                "restore requires a nonempty verified replay",
            ));
        }
        Ok(())
    }
}

/// Receipt fields are constructed from actual backup bytes and replay, not
/// deserialized PASS flags. It contains no credential or account payload.
#[derive(Clone, Debug, Serialize)]
pub struct BackupReceipt {
    pub release_identity: String,
    pub schema_version: i64,
    pub sha256: String,
    pub bytes: u64,
    pub replay: ReplayEvidence,
}

#[derive(Debug, Serialize)]
pub struct RestoreReceipt {
    pub scope: &'static str,
    pub backup: BackupReceipt,
    pub restored_sha256: String,
    pub replay: ReplayEvidence,
    pub production_restore_observed: bool,
}

pub struct OfflineDrill {
    root: PathBuf,
}

impl OfflineDrill {
    pub fn create() -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = std::env::temp_dir().canonicalize()?;
        let root = parent.join(format!(
            "stock-dr-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root)?;
        Ok(Self {
            root: root.canonicalize()?,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Tests/fixture producers may populate this root. Production sources cannot
    /// be smuggled into a drill by a symlink or parent traversal.
    fn owned_file(&self, path: &Path) -> Result<PathBuf> {
        let canonical = path.canonicalize()?;
        if canonical.parent() != Some(self.root.as_path())
            || fs::symlink_metadata(path)?.file_type().is_symlink()
        {
            return Err(HostError::Contract(
                "DR file must be directly inside owned temporary root",
            ));
        }
        Ok(canonical)
    }

    pub fn backup(
        &self,
        source: &Path,
        release: &ReleaseBundleIdentity,
        expected_schema: i64,
        replay: impl Fn(&Connection) -> Result<ReplayEvidence>,
    ) -> Result<BackupReceipt> {
        let source = self.owned_file(source)?;
        let source = read_db(&source)?;
        integrity(&source, expected_schema)?;
        let target = self.root.join("online-backup.sqlite");
        File::create_new(&target)?;
        let mut destination = Connection::open(&target).map_err(DomainError::from)?;
        {
            let backup = Backup::new(&source, &mut destination).map_err(DomainError::from)?;
            // Bounded work: lock/pressure cannot produce an infinite backup or
            // a success receipt for partial bytes. Retry needs a new drill.
            let mut done = false;
            for _ in 0..16_384 {
                match backup.step(128).map_err(DomainError::from)? {
                    StepResult::Done => {
                        done = true;
                        break;
                    }
                    StepResult::More => (),
                    _ => return Err(HostError::Contract("online backup busy or locked")),
                }
            }
            if !done {
                return Err(HostError::Contract("online backup exceeded page budget"));
            }
        }
        integrity(&destination, expected_schema)?;
        drop(destination);
        // FlushFileBuffers needs a writable handle on Windows; a read-only
        // handle fails with ERROR_ACCESS_DENIED.
        std::fs::OpenOptions::new()
            .write(true)
            .open(&target)?
            .sync_all()?;
        // Replay a read-only connection: a replay callback cannot rewrite the
        // artifact whose bytes the receipt attests to.
        let baseline = replay(&read_db(&target)?)?;
        baseline.verify()?;
        let (sha256, bytes) = digest(&target)?;
        let receipt = BackupReceipt {
            release_identity: release.as_str().into(),
            schema_version: expected_schema,
            sha256,
            bytes,
            replay: baseline,
        };
        let mut manifest = File::create_new(self.root.join("backup-receipt.json"))?;
        manifest.write_all(&serde_json::to_vec(&receipt)?)?;
        manifest.sync_all()?;
        Ok(receipt)
    }

    pub fn restore(
        &self,
        receipt: &BackupReceipt,
        release: &ReleaseBundleIdentity,
        replay: impl Fn(&Connection) -> Result<ReplayEvidence>,
    ) -> Result<RestoreReceipt> {
        if receipt.release_identity != release.as_str() {
            return Err(HostError::Contract("restore ReleaseBundle mismatch"));
        }
        let backup = self.owned_file(&self.root.join("online-backup.sqlite"))?;
        if digest(&backup)? != (receipt.sha256.clone(), receipt.bytes) {
            return Err(HostError::Contract("backup checksum mismatch"));
        }
        integrity(&read_db(&backup)?, receipt.schema_version)?;
        let target = self.root.join("restored.sqlite");
        let mut output = File::create_new(&target)?;
        std::io::copy(&mut File::open(&backup)?, &mut output)?;
        output.sync_all()?;
        drop(output);
        let restored_sha256 = digest(&target)?.0;
        if restored_sha256 != receipt.sha256 {
            return Err(HostError::Contract("restored checksum mismatch"));
        }
        let connection = read_db(&target)?;
        integrity(&connection, receipt.schema_version)?;
        let observed = replay(&connection)?;
        observed.verify()?;
        if observed != receipt.replay {
            return Err(HostError::Contract("restore replay/decision mismatch"));
        }
        Ok(RestoreReceipt {
            scope: "OWNED_TEMPORARY_FIXTURE",
            backup: receipt.clone(),
            restored_sha256,
            replay: observed,
            production_restore_observed: false,
        })
    }
}

fn read_db(path: &Path) -> Result<Connection> {
    Ok(
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(DomainError::from)?,
    )
}

fn integrity(connection: &Connection, expected_schema: i64) -> Result<()> {
    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(DomainError::from)?;
    let check: String = connection
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(DomainError::from)?;
    if expected_schema <= 0 || version != expected_schema || check != "ok" {
        return Err(HostError::Contract(
            "backup/restore SQLite integrity or schema mismatch",
        ));
    }
    Ok(())
}

fn digest(path: &Path) -> Result<(String, u64)> {
    let mut input = File::open(path)?;
    let mut hash = Sha256::new();
    let mut bytes = 0;
    let mut block = [0_u8; 65_536];
    loop {
        let n = input.read(&mut block)?;
        if n == 0 {
            break;
        }
        hash.update(&block[..n]);
        bytes += n as u64;
    }
    Ok((hex::encode(hash.finalize()), bytes))
}
