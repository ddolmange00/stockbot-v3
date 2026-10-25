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
    /// The live accounts' execd (`crate::live_config`, "The live execd"):
    /// this release's `stock-execd-live.exe` (`crate::cutover::LIVE_EXECD_IMAGE`),
    /// the same binary under its own image name so the inventory can tell it
    /// from the Shadow/paper execd without reading a command line.
    LiveExecd,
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
        let (mut runtime, mut execd, mut live_execd) = (0, 0, 0);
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
                AuthorityRole::LiveExecd => live_execd += 1,
                AuthorityRole::DataResearch => (),
            }
        }
        // Two execds at most, and only as one Shadow/paper execd beside one
        // live execd: each owns its own accounts and its own execution file.
        if runtime > 1 || execd > 1 || live_execd > 1 {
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
///
/// The one exception is 대표님's, and it is narrow ([`PaperIdentityExemption`]):
/// the credentials of KIS 모의투자 (paper) venues alone may be held by an execd
/// that runs as the runtime's own user. [`Self::execd_has_broker_credentials`]
/// then states every *other* broker credential execd holds, and any of them —
/// declared, or carried in the process's own environment — still needs the
/// isolated identity; the paper venues' are judged from what execd opens
/// ([`Self::with_paper_venues`], [`Self::execd_paper_credentials`]).
///
/// The live (Toss) credentials of the live execd need the isolated identity
/// too — unless 정민님 recorded the release that `plan/impl/STAGE-BOUNDARIES.md`
/// §9-5 reserves to them ([`LiveSamePrincipal`], 2026-10-25): the live execd
/// then runs as the runtime's own Windows user. It stays its own process (no
/// paper key, no Shadow account in it — `live_config`, "The live execd"); the
/// release covers the live execd's principal alone, never a credential of any
/// other process.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialOwnership {
    pub broker_owner: ServiceKind,
    pub runtime_has_broker_credentials: bool,
    pub surface_has_broker_credentials: bool,
    #[serde(default = "held")]
    pub execd_has_broker_credentials: bool,
    pub isolated_service_identity: bool,
    /// 대표님's exemption for paper venue credentials, when granted. Omitted
    /// when absent, so a document without it reads and writes as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paper_identity_exemption: Option<PaperIdentityExemption>,
    /// 정민님's release of the live execd's own principal, when recorded
    /// ([`LiveSamePrincipal`]). Omitted when absent, so a document without it
    /// reads and writes as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_same_principal: Option<LiveSamePrincipal>,
    /// Whether execd opened paper venues and holds their credentials
    /// ([`Self::with_paper_venues`]): measured by the process, never declared,
    /// never written.
    #[serde(skip)]
    pub execd_paper_credentials: bool,
    /// Whether execd opened live (Toss) venues and holds their credentials
    /// ([`Self::with_live_venues`]): measured, never declared, never written.
    #[serde(skip)]
    pub execd_live_credentials: bool,
}

/// 대표님's decision that execd may hold KIS 모의투자 (paper) venue credentials
/// without the isolated service identity — named and dated, and nothing more:
/// it covers no other broker credential, and an isolated deployment needs none.
///
/// Mock-account keys move no real money, while stockctl starts execd as the
/// runtime's own user (`supervisor.rs`); the exemption states that choice
/// instead of an isolation the host does not have.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperIdentityExemption {
    /// Who decided it; non-blank.
    pub approved_by: String,
    /// When, `YYYY-MM-DD`.
    pub decided_on: String,
}

impl PaperIdentityExemption {
    /// Whether it names its approver and a valid date.
    pub fn is_stated(&self) -> bool {
        !self.approved_by.trim().is_empty()
            && chrono::NaiveDate::parse_from_str(&self.decided_on, "%Y-%m-%d").is_ok()
    }
}

/// 정민님's release of the live execd's own Windows principal
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-5 "계약을 풀지는 정민님만 정함";
/// 2026-10-25 "계정추가없이 그냥 데스크에 연결"): the live execd may run as
/// the runtime's own user instead of an isolated service account — named and
/// dated, and nothing more. What it does not release: the live execd stays a
/// process of its own that holds no paper key and books no Shadow account,
/// every account stays OFF until its `LIVE_ENABLE`, and the declaration digest
/// an ON is bound to carries the release (`live_config::LiveVenueDecl`), so
/// recording or withdrawing it turns every earlier ON off.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveSamePrincipal {
    /// Who released it; non-blank.
    pub approved_by: String,
    /// When, `YYYY-MM-DD`.
    pub decided_on: String,
}

impl LiveSamePrincipal {
    /// Whether it names its approver and a valid date.
    pub fn is_stated(&self) -> bool {
        !self.approved_by.trim().is_empty()
            && chrono::NaiveDate::parse_from_str(&self.decided_on, "%Y-%m-%d").is_ok()
    }
}

const fn held() -> bool {
    true
}

impl CredentialOwnership {
    /// The ownership of an execd that opened paper venues (`shadow_config.v1`
    /// `paper`, `crate::shadow_config::PaperVenueDecl`): such an execd read the
    /// paper credential file and keeps the keys, so it **holds** paper venue
    /// credentials whatever the manifest declared, and [`Self::verify`] then
    /// requires the isolated service identity — or 대표님's
    /// [`PaperIdentityExemption`], which covers these keys and no others
    /// (`ARCHITECTURE.md` execd paper key boundary). The judgment follows what
    /// the process holds: execd reads no paper env file without one of the two
    /// (`Deployment::permits_paper_credentials`) — its venues are then disabled
    /// and Shadow runs — and one that opened none keeps the declaration as it
    /// is.
    #[must_use]
    pub fn with_paper_venues(mut self, opened: bool) -> Self {
        if opened {
            self.execd_paper_credentials = true;
        }
        self
    }

    /// The ownership of an execd that opened live venues
    /// (`crate::live_config`, `[[live]]`): it holds real-money broker
    /// credentials, which only the isolated service identity covers — or
    /// 정민님's recorded [`LiveSamePrincipal`] release; the paper identity
    /// exemption never does (`plan/impl/STAGE-BOUNDARIES.md` §9-5).
    #[must_use]
    pub fn with_live_venues(mut self, opened: bool) -> Self {
        if opened {
            self.execd_live_credentials = true;
        }
        self
    }

    pub fn verify(&self) -> Result<()> {
        if let Some(release) = &self.live_same_principal {
            if !release.is_stated() {
                return Err(HostError::Contract(
                    "live same-principal release must name its approver and date",
                ));
            }
            if self.isolated_service_identity {
                return Err(HostError::Contract(
                    "live same-principal release beside the isolated service identity: state \
                     one of the two",
                ));
            }
        }
        if self.execd_live_credentials
            && !self.isolated_service_identity
            && self.live_same_principal.is_none()
        {
            return Err(HostError::Contract("broker credential ownership violation"));
        }
        if self.broker_owner != ServiceKind::Execd
            || self.runtime_has_broker_credentials
            || self.surface_has_broker_credentials
            || (self.execd_has_broker_credentials && !self.isolated_service_identity)
        {
            return Err(HostError::Contract("broker credential ownership violation"));
        }
        if self
            .paper_identity_exemption
            .as_ref()
            .is_some_and(|exemption| !exemption.is_stated())
        {
            return Err(HostError::Contract(
                "paper identity exemption must name its approver and date",
            ));
        }
        if self.execd_paper_credentials
            && !self.isolated_service_identity
            && self.paper_identity_exemption.is_none()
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
            paper_identity_exemption: None,
            live_same_principal: None,
            execd_paper_credentials: false,
            execd_live_credentials: false,
        }
    }

    fn released(ownership: CredentialOwnership) -> CredentialOwnership {
        CredentialOwnership {
            live_same_principal: Some(LiveSamePrincipal {
                approved_by: "정민".to_owned(),
                decided_on: "2026-10-25".to_owned(),
            }),
            ..ownership
        }
    }

    fn exempted(execd_holds: bool, isolated: bool) -> CredentialOwnership {
        CredentialOwnership {
            paper_identity_exemption: Some(PaperIdentityExemption {
                approved_by: "대표님".to_owned(),
                decided_on: "2026-10-05".to_owned(),
            }),
            ..ownership(execd_holds, isolated)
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
        assert!(isolated.execd_paper_credentials);
        assert!(isolated.verify().is_ok());
        let shadow = ownership(false, false).with_paper_venues(false);
        assert!(!shadow.execd_paper_credentials);
        assert!(shadow.verify().is_ok(), "the Shadow deployment boots");
    }

    /// 대표님's paper exemption lets execd hold the paper venues' keys as the
    /// runtime's user — those and no others: a declared or carried broker
    /// credential still needs the isolated identity, and an exemption that
    /// names no approver or date is refused.
    #[test]
    fn the_paper_exemption_covers_paper_venue_credentials_alone() {
        assert!(
            exempted(false, false)
                .with_paper_venues(true)
                .verify()
                .is_ok()
        );
        assert!(
            exempted(true, false)
                .with_paper_venues(true)
                .verify()
                .is_err(),
            "another broker credential is not exempted"
        );
        assert!(exempted(true, false).verify().is_err());
        let mut nameless = exempted(false, false);
        if let Some(exemption) = nameless.paper_identity_exemption.as_mut() {
            exemption.approved_by = " ".to_owned();
        }
        assert!(nameless.with_paper_venues(true).verify().is_err());
        let mut undated = exempted(false, false);
        if let Some(exemption) = undated.paper_identity_exemption.as_mut() {
            exemption.decided_on = "2026-13-01".to_owned();
        }
        assert!(undated.verify().is_err());
    }

    /// The exemption is written only when granted, and read back as written;
    /// the measured paper flag is never written.
    #[test]
    fn the_paper_exemption_round_trips_and_the_measured_flag_is_never_written() {
        let plain = serde_json::to_value(ownership(false, false).with_paper_venues(true))
            .expect("serializes");
        assert!(plain.get("paper_identity_exemption").is_none(), "{plain}");
        assert!(plain.get("execd_paper_credentials").is_none(), "{plain}");
        let text = serde_json::to_string(&exempted(false, false)).expect("serializes");
        let parsed: CredentialOwnership = serde_json::from_str(&text).expect("parses");
        assert_eq!(
            parsed.paper_identity_exemption,
            exempted(false, false).paper_identity_exemption
        );
        assert!(!parsed.execd_paper_credentials);
    }

    /// Live venue keys need the isolated identity unless 정민님's same-principal
    /// release is recorded: the paper exemption never covers them, the release
    /// covers live keys alone (another declared broker credential is still
    /// refused), it must be named and dated, and it never stands beside the
    /// isolation. It is written only when recorded.
    #[test]
    fn live_venue_credentials_need_the_isolation_unless_the_same_principal_release_is_recorded() {
        assert!(
            released(ownership(false, false))
                .with_live_venues(true)
                .verify()
                .is_ok()
        );
        assert!(
            released(exempted(false, false))
                .with_paper_venues(true)
                .with_live_venues(true)
                .verify()
                .is_ok(),
            "beside the paper exemption: each covers its own keys"
        );
        assert!(
            released(ownership(true, false))
                .with_live_venues(true)
                .verify()
                .is_err(),
            "another broker credential is not released"
        );
        assert!(
            released(ownership(false, true))
                .with_live_venues(true)
                .verify()
                .is_err(),
            "the release beside the isolation is refused: state one"
        );
        let mut nameless = released(ownership(false, false));
        if let Some(release) = nameless.live_same_principal.as_mut() {
            release.approved_by = " ".to_owned();
        }
        assert!(nameless.verify().is_err());
        let mut undated = released(ownership(false, false));
        if let Some(release) = undated.live_same_principal.as_mut() {
            release.decided_on = "2026-10-32".to_owned();
        }
        assert!(undated.with_live_venues(true).verify().is_err());
        let plain = serde_json::to_value(ownership(false, false)).expect("serializes");
        assert!(plain.get("live_same_principal").is_none(), "{plain}");
        let text = serde_json::to_string(&released(ownership(false, false))).expect("serializes");
        let parsed: CredentialOwnership = serde_json::from_str(&text).expect("parses");
        assert_eq!(
            parsed.live_same_principal,
            released(ownership(false, false)).live_same_principal
        );
    }

    /// Live venue keys need the isolated identity, whatever else is declared,
    /// while no same-principal release is recorded: the paper exemption never
    /// covers them.
    #[test]
    fn live_venue_credentials_need_the_isolated_identity_and_no_exemption_covers_them() {
        assert!(
            ownership(true, true)
                .with_live_venues(true)
                .verify()
                .is_ok()
        );
        assert!(
            ownership(false, false)
                .with_live_venues(true)
                .verify()
                .is_err()
        );
        assert!(
            exempted(false, false)
                .with_live_venues(true)
                .verify()
                .is_err(),
            "the paper exemption does not cover live keys"
        );
        assert!(
            ownership(false, false)
                .with_live_venues(false)
                .verify()
                .is_ok()
        );
        let written =
            serde_json::to_value(ownership(true, true).with_live_venues(true)).expect("serializes");
        assert!(written.get("execd_live_credentials").is_none(), "{written}");
    }

    /// One Shadow/paper execd and one live execd may run together; a second
    /// of either is a duplicate authority.
    #[test]
    fn one_execd_of_each_role_and_no_more() {
        let inventory = |roles: &[AuthorityRole]| ColdBootInventory {
            observed_at_ns: 10,
            complete: true,
            processes: roles
                .iter()
                .enumerate()
                .map(|(index, role)| AuthorityProcess {
                    pid: u32::try_from(index + 1).expect("pid"),
                    role: *role,
                })
                .collect(),
            old_autostart_enabled: Some(false),
        };
        use AuthorityRole::{Execd, LiveExecd, Runtime};
        assert!(
            inventory(&[Runtime, Execd, LiveExecd])
                .verify(11, 5)
                .is_ok()
        );
        assert!(inventory(&[Runtime, LiveExecd]).verify(11, 5).is_ok());
        assert!(
            inventory(&[Runtime, Execd, LiveExecd, LiveExecd])
                .verify(11, 5)
                .is_err()
        );
        assert!(inventory(&[Runtime, Execd, Execd]).verify(11, 5).is_err());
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
