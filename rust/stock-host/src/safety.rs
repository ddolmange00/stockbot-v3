//! Host-only safety contracts. Observations are inputs, never inferred from PID
//! existence, a configuration declaration, or an unexecuted external checklist.
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

use serde::{Deserialize, Serialize};
use stock_domain::sqlite;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::release::{ReleaseBundle, ReleaseBundleIdentity, RollbackPlan};

use crate::service::{HostError, Result};

pub const RUST_MARKER: &str = "rust-authority.v1";
const MARKER_PREAMBLE: &str = "stockbot.rust-authority.v1\nNO_PYTHON_FALLBACK\n";

/// The exact bytes the marker must carry for this deployment. Recording the state directory
/// binds one authority root to one SQLite home: a second service pointing a different
/// state directory at the same authority root reads a body it cannot match and fails closed.
fn marker_body(state_directory: &Path) -> Vec<u8> {
    format!(
        "{MARKER_PREAMBLE}state_directory={}\n",
        state_directory.display()
    )
    .into_bytes()
}

/// The cutover write, issued by the deployment step in `crate::cutover` AFTER its refusal
/// gates — never by `HostService::open`, because the marker (like the first SQLite file) is
/// what latches the Python fence, and latching it while a legacy daemon still runs kills both
/// authorities at once. `authority_root` is the Python SSOT state root
/// (`stockbot/shared/paths.py` `DATA_STATE_DIR`), which may differ from `state_directory`.
/// A partial or foreign marker is a refusal, never deleted or auto-repaired.
pub fn select_rust(authority_root: &Path, state_directory: &Path) -> Result<()> {
    let path = authority_root.join(RUST_MARKER);
    let body = marker_body(state_directory);
    match File::create_new(&path) {
        Ok(mut file) => {
            file.write_all(&body)?;
            file.sync_all()?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(&path)?.file_type().is_symlink() || fs::read(&path)? != body {
                return Err(HostError::Contract(
                    "invalid Rust authority marker; fail closed",
                ));
            }
        }
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthorityProcess {
    pub pid: u32,
    pub role: AuthorityRole,
}

/// Only normalized roles cross the observation boundary; command lines (which
/// may contain credentials) are never part of a snapshot or error.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum AuthorityRole {
    LegacyTrading,
    Runtime,
    Execd,
    DataResearch,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColdBootInventory {
    pub observed_at_ns: i64,
    pub complete: bool,
    pub processes: Vec<AuthorityProcess>,
    /// Observed service/task configuration, not a requested configuration.
    pub old_autostart_enabled: Option<bool>,
}

impl ColdBootInventory {
    pub fn verify(&self, now_ns: i64, max_age_ns: i64) -> Result<()> {
        // Separated from the rest so an operator can tell "this machine was not fully
        // observed" from "this machine was observed and is wrong": the first needs a scan
        // that can run, the second needs an autostart entry removed.
        if !self.complete {
            return Err(HostError::Contract(
                "cold boot inventory is incomplete; part of this machine went unobserved",
            ));
        }
        if self.old_autostart_enabled != Some(false)
            || max_age_ns <= 0
            || self.observed_at_ns < 0
            || now_ns < self.observed_at_ns
            || now_ns - self.observed_at_ns > max_age_ns
        {
            return Err(HostError::Contract(
                "cold boot inventory missing, stale or autostart enabled",
            ));
        }
        let mut pids = BTreeSet::new();
        let (mut runtime, mut execd) = (0, 0);
        for process in &self.processes {
            if process.pid == 0 || !pids.insert(process.pid) {
                return Err(HostError::Contract("ambiguous process inventory"));
            }
            match process.role {
                AuthorityRole::LegacyTrading => {
                    return Err(HostError::Contract("old Python daemon count must be zero"));
                }
                AuthorityRole::Runtime => runtime += 1,
                AuthorityRole::Execd => execd += 1,
                AuthorityRole::DataResearch => (),
            }
        }
        if runtime > 1 || execd > 1 {
            return Err(HostError::Contract("duplicate trading authority"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Compatibility {
    pub release_identity: String,
    pub runtime_schema: i64,
    pub execution_schema: i64,
    pub protocol: u16,
}

impl Compatibility {
    pub fn for_release(release: &ReleaseBundle) -> Self {
        Self {
            release_identity: release.identity().as_str().into(),
            runtime_schema: sqlite::RUNTIME_SCHEMA_VERSION,
            execution_schema: sqlite::EXECUTION_SCHEMA_VERSION,
            protocol: stock_ipc::PROTOCOL_VERSION,
        }
    }

    /// Observed post-migration DB versions and peer bundle/protocol must match
    /// the selected artifact. No forward/downgrade interpretation or fallback.
    pub fn verify(&self, selected: &Self) -> Result<()> {
        ReleaseBundleIdentity::new(self.release_identity.clone())
            .map_err(|_| HostError::Contract("invalid release identity"))?;
        if self != selected
            || self.runtime_schema != sqlite::RUNTIME_SCHEMA_VERSION
            || self.execution_schema != sqlite::EXECUTION_SCHEMA_VERSION
            || self.protocol != stock_ipc::PROTOCOL_VERSION
        {
            return Err(HostError::Contract(
                "schema/protocol/ReleaseBundle mismatch",
            ));
        }
        Ok(())
    }
}

/// Declares ownership without containing a credential value. Service identity
/// installation/ACL/rotation are external evidence, never implied by this type.
///
/// The isolated service identity protects the broker credentials execd owns, so
/// it is required exactly when execd holds them. A Shadow deployment's execd holds
/// none (its venue is the Shadow book; nothing reaches a broker) and states
/// `execd_has_broker_credentials: false` with `isolated_service_identity: false`
/// honestly (owner decision 2026-09-26). The declaration is overruled by what the
/// process measures about itself (`cutover.rs`): an execd that carries a credential
/// variable is treated as holding credentials and then needs the isolation. A
/// document that omits the field is read as holding them — the stricter reading.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialOwnership {
    pub broker_owner: ServiceKind,
    pub runtime_has_broker_credentials: bool,
    pub surface_has_broker_credentials: bool,
    #[serde(default = "held")]
    pub execd_has_broker_credentials: bool,
    pub isolated_service_identity: bool,
}

const fn held() -> bool {
    true
}

impl CredentialOwnership {
    /// The ownership of an execd that opened paper venues (`shadow_config.v1`
    /// `paper`, `crate::shadow_config::PaperVenueDecl`): such an execd read the
    /// paper credential file and keeps the keys, so it **holds** broker
    /// credentials whatever the manifest declared, and [`Self::verify`] then
    /// requires the isolated service identity. There is no paper exemption
    /// (`ARCHITECTURE.md` execd paper key boundary). The judgment follows what
    /// the process holds: execd reads no paper env file without the isolated
    /// identity (`Deployment::permits_paper_credentials`) — its venues are
    /// then disabled and Shadow runs — and one that opened none keeps the
    /// declaration as it is.
    #[must_use]
    pub fn with_paper_venues(mut self, opened: bool) -> Self {
        if opened {
            self.execd_has_broker_credentials = true;
        }
        self
    }

    pub fn verify(&self) -> Result<()> {
        if self.broker_owner != ServiceKind::Execd
            || self.runtime_has_broker_credentials
            || self.surface_has_broker_credentials
            || (self.execd_has_broker_credentials && !self.isolated_service_identity)
        {
            return Err(HostError::Contract("broker credential ownership violation"));
        }
        Ok(())
    }
}

/// Complete current sample. Missing disk/corruption/service evidence blocks
/// Ready/new risk while the host retains its read, drain and reconcile methods.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostObservation {
    pub inventory: ColdBootInventory,
    pub compatibility: Compatibility,
    pub credentials: CredentialOwnership,
    pub available_disk_bytes: Option<u64>,
    pub minimum_disk_bytes: u64,
    pub database_integrity_ok: bool,
    pub execution_service_healthy: bool,
}

impl HostObservation {
    pub fn verify(&self, selected: &Compatibility, now_ns: i64, max_age_ns: i64) -> Result<()> {
        self.inventory.verify(now_ns, max_age_ns)?;
        self.compatibility.verify(selected)?;
        self.credentials.verify()?;
        if self.minimum_disk_bytes == 0
            || !self
                .available_disk_bytes
                .is_some_and(|n| n >= self.minimum_disk_bytes)
            || !self.database_integrity_ok
            || !self.execution_service_healthy
        {
            return Err(HostError::Contract(
                "host storage or execution health unavailable",
            ));
        }
        Ok(())
    }
}

/// A rollback only selects the prior immutable bundle. The caller must still
/// complete RollbackPlan's drain/reconcile/CAS/restart sequence. No build API.
pub fn verify_rollback_selection(
    plan: &RollbackPlan,
    previous: &ReleaseBundle,
    observed: &Compatibility,
    artifacts: &[(&str, &[u8])],
) -> Result<()> {
    use sha2::{Digest, Sha256};
    if previous.release_bundle_id() != plan.previous_release_bundle_id() || previous.is_dirty() {
        return Err(HostError::Contract(
            "rollback requires the previous clean ReleaseBundle",
        ));
    }
    observed.verify(&Compatibility::for_release(previous))?;
    let expected = [
        ("stock-runtime", previous.rust().stock_runtime_sha256()),
        ("stock-execd", previous.rust().stock_execd_sha256()),
    ];
    if artifacts.len() != expected.len() {
        return Err(HostError::Contract(
            "rollback requires both prior service artifacts",
        ));
    }
    for (name, digest) in expected {
        let matches: Vec<_> = artifacts.iter().filter(|(n, _)| *n == name).collect();
        if matches.len() != 1 || hex::encode(Sha256::digest(matches[0].1)) != digest {
            return Err(HostError::Contract(
                "rollback artifact missing or checksum mismatch",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ownership(execd_holds: bool, isolated: bool) -> CredentialOwnership {
        CredentialOwnership {
            broker_owner: ServiceKind::Execd,
            runtime_has_broker_credentials: false,
            surface_has_broker_credentials: false,
            execd_has_broker_credentials: execd_holds,
            isolated_service_identity: isolated,
        }
    }

    #[test]
    fn the_isolated_identity_is_required_exactly_when_execd_holds_broker_credentials() {
        assert!(ownership(true, true).verify().is_ok());
        assert!(ownership(true, false).verify().is_err());
        assert!(ownership(false, false).verify().is_ok());
        assert!(ownership(false, true).verify().is_ok());
        let mut runtime_holds = ownership(false, false);
        runtime_holds.runtime_has_broker_credentials = true;
        assert!(runtime_holds.verify().is_err());
    }

    /// A declared paper venue makes execd a credential holder: without the
    /// isolated identity the boot is refused, whatever execd was declared
    /// as; the Shadow-only deployment (no paper, nothing held, no isolated
    /// identity) is unchanged.
    #[test]
    fn a_declared_paper_venue_needs_the_isolated_identity() {
        assert!(
            ownership(false, false)
                .with_paper_venues(true)
                .verify()
                .is_err(),
            "declared credential-free, paper declared, not isolated"
        );
        assert!(
            ownership(true, false)
                .with_paper_venues(true)
                .verify()
                .is_err()
        );
        let isolated = ownership(false, true).with_paper_venues(true);
        assert!(isolated.execd_has_broker_credentials);
        assert!(isolated.verify().is_ok());
        let shadow = ownership(false, false).with_paper_venues(false);
        assert!(!shadow.execd_has_broker_credentials);
        assert!(shadow.verify().is_ok(), "the Shadow deployment boots");
    }

    #[test]
    fn a_document_without_the_execd_field_reads_as_holding_credentials() {
        let document = r#"{"broker_owner":"STOCK_EXECD","runtime_has_broker_credentials":false,
            "surface_has_broker_credentials":false,"isolated_service_identity":false}"#;
        let parsed: CredentialOwnership = serde_json::from_str(document).expect("parses");
        assert!(parsed.execd_has_broker_credentials);
        assert!(parsed.verify().is_err());
    }
}
