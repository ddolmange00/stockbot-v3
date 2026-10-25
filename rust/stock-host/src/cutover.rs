//! Deployment step: OS measurement, the Python->Rust cutover gate and the host observation.
//!
//! Nothing here is inferred from a checklist or a PID's mere existence. Processes come from a
//! ToolHelp snapshot plus `QueryFullProcessImageName`; autostart comes from the Start Menu
//! Startup folders and the Run/RunOnce registry values; the legacy holdings count comes from
//! the legacy `RuntimeStateStore` file itself. Command lines are never read: they can carry
//! credentials and need debug rights, so a legacy interpreter is identified by the deployment
//! tree its image lives in and by the PID the legacy runner recorded for itself — with the
//! creation time it recorded, when it did, so a later process holding a reused PID is not it.
//!
//! The only write is the authority marker, and only after every gate passed. Order matters:
//! the marker (and the first SQLite file) is what latches the Python fence
//! (`stockbot/shared/legacy_retirement.py`), so it must never be written while a legacy
//! trading daemon is still alive — that window kills both authorities at once.
//!
//! Scheduled-task registrations ARE part of this inventory, through the same function the
//! supervisor's legacy scan calls (`crate::supervisor::legacy::observe_task_store`), which
//! walks `%SystemRoot%\System32\Tasks` as a store. A service started by hand, without
//! `stockctl`, is therefore asked the same question as one the supervisor started, and a
//! store that could not be observed — with no administrator seal accounting for what was
//! refused — makes this inventory incomplete and refuses the boot. Neither path spawns
//! `schtasks`/PowerShell, and a manual query is development evidence, never the completion
//! authority stage 95 asks for.
//!
//! One process takes no inventory of its own: an execd its scheduled task starts (an adopted
//! execd — the live execd, the isolated paper execd) runs as an account that cannot list the
//! scheduled-task store, so its inventory is the one an elevated `stockctl` took with
//! [`Deployment::cold_boot_inventory`] and handed down into the runtime's state directory
//! (`crate::supervisor::handoff`, [`Deployment::with_inventory_handoff`]). It is judged by the
//! same `ColdBootInventory::verify` and the same `observation_max_age_ns`, at the cutover and on
//! every host sample; nothing is skipped and nothing falls back to a scan that could not
//! complete. Every other process — a spawned execd included — takes its own, as before.
//!
//! Every enumeration here refuses rather than reads short: a Startup folder that cannot be
//! listed, a registry hive that cannot be opened, a value that does not fit the inspection
//! bound and an enumeration that ends with anything other than "no more items" are all
//! errors, because an autostart entry that was never read is not an autostart entry that is
//! absent.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_runtime::error::ReleaseError;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::promotion::ReleaseBundleId;
use stock_runtime::release::verification::decode;
use stock_runtime::release::{
    ArtifactEvidence, ArtifactName, DeploymentRevision, ReleaseBundle, ReleaseBundleDraft,
    RollbackAction, RollbackPlan, RollbackStep,
};
use stock_surface::{HumanCommandKind, RiskReducing};

use crate::safety::{
    self, AuthorityProcess, AuthorityRole, ColdBootInventory, Compatibility, CredentialOwnership,
    HostObservation,
};
use crate::service::{HostError, Result};
use crate::supervisor::{config, handoff, health, legacy, lock, os};

/// This release's service images. A process running one of them is a Rust authority, never a
/// legacy candidate, even when the binary lives inside the legacy deployment tree.
pub const RUNTIME_IMAGE: &str = "stock-runtime.exe";
pub const EXECD_IMAGE: &str = "stock-execd.exe";
/// The live accounts' execd (`crate::live_config`, "The live execd"): a byte copy
/// of [`EXECD_IMAGE`] under its own name, so the inventory counts it apart
/// ([`AuthorityRole::LiveExecd`]) without reading a command line, and only it
/// may run the live role.
pub const LIVE_EXECD_IMAGE: &str = "stock-execd-live.exe";
const INTERPRETERS: [&str; 5] = [
    "python.exe",
    "pythonw.exe",
    "python3.exe",
    "pythonw3.exe",
    "py.exe",
];
/// The legacy runner's own authority record (`stockbot/app/runtime/runtime_manifest.py`).
const LEGACY_MANIFEST: &str = "active_runtime.json";
/// The legacy `RuntimeStateStore` file (`stockbot/position/position_store.py`).
const LEGACY_STATE: &str = "runtime_state.json";
const DEPLOYMENT_SCHEMA: &str = "host_deployment.v1";

/// External deployment evidence: the selected artifact, the legacy deployment being replaced
/// and the service-identity facts that only an installer can know. Everything else is measured.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeploymentManifest {
    pub schema: String,
    /// The immutable `ReleaseBundle` manifest this process is allowed to serve.
    pub release_bundle: PathBuf,
    /// Root of the legacy Python deployment (the repository that owns `.venv` and `data/`).
    pub legacy_root: PathBuf,
    pub credentials: CredentialOwnership,
    /// Task Scheduler's definition store. Absent means this machine's own
    /// `%SystemRoot%\System32\Tasks`. It names where the store is, never what
    /// is looked for or what may be skipped: an unobserved store refuses this
    /// deployment whichever path it points at.
    #[serde(default)]
    pub legacy_task_store: Option<PathBuf>,
    /// Where authoritative time comes from and what counts as agreement with it
    /// (OPS-17, IN-0014 P0-6). Absent means the defaults in
    /// [`crate::clock_sync::ClockSyncPolicy`]; it can never mean "do not check",
    /// because an unmeasured clock blocks new risk.
    #[serde(default)]
    pub clock_sync: crate::clock_sync::ClockSyncPolicy,
    pub minimum_disk_bytes: u64,
    pub observation_max_age_ns: i64,
    /// Set only for a rollback boot: the revision being restored. The running binaries are
    /// then checksummed against the previous bundle before anything is selected.
    #[serde(default)]
    pub rollback_from_revision: Option<u64>,
    /// The receipt proving `IMP-95-100-RELEASE.md` §3's seven steps ran for that revision.
    /// Required whenever `rollback_from_revision` is set; meaningless otherwise.
    #[serde(default)]
    pub rollback_receipt: Option<RollbackReceiptRef>,
    /// The principals a live deployment pins (`deploy.rs` `host_deployment`, written while
    /// `[[live]]` is declared; re-audit 1c). Absent in every other deployment.
    #[serde(default)]
    pub live_identity: Option<LiveIdentityPin>,
    /// The principals an isolated deployment pins for the Shadow / paper execd (`deploy.rs`
    /// `host_deployment`, written while `isolated_service_identity = true`; owner decision 7,
    /// 2026-10-15). Absent in every other deployment.
    #[serde(default)]
    pub paper_identity: Option<PaperIdentityPin>,
}

/// Whether `first` and `second` are two different numeric Windows SIDs (`S-1-…`): the rule both
/// identity pins are held to.
fn two_numeric_sids(first: &str, second: &str) -> bool {
    numeric_sid(first) && numeric_sid(second) && first != second
}

/// Whether `sid` is a numeric Windows SID (`S-1-…`).
fn numeric_sid(sid: &str) -> bool {
    sid.strip_prefix("S-1-").is_some_and(|rest| {
        !rest.is_empty() && rest.bytes().all(|c| c.is_ascii_digit() || c == b'-')
    })
}

/// The Windows principals of an isolated deployment's Shadow / paper execd, pinned in
/// `host_deployment.json` beside the command line that names them (the live execd's
/// [`LiveIdentityPin`] rule): that execd compares its `--execd-sid` and its own process token
/// with [`PaperIdentityPin::execd_sid`] and its `--runtime-sid` with
/// [`PaperIdentityPin::runtime_sid`] (`shadow_config::paper_identity`), and admits the
/// runtime's principal among the writers of its inputs (`live_config::live_inputs_unwritable`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaperIdentityPin {
    /// `identities.runtime_sid`: the runtime's (and the platform owner's) principal.
    pub runtime_sid: String,
    /// `identities.execd_sid`: the isolated paper execd's own account.
    pub execd_sid: String,
}

impl PaperIdentityPin {
    /// Both numeric Windows SIDs (`S-1-…`), and two different ones.
    fn verify(&self) -> Result<()> {
        if !two_numeric_sids(&self.runtime_sid, &self.execd_sid) {
            return Err(HostError::Contract(
                "deployment paper_identity: two different numeric Windows SIDs are required",
            ));
        }
        Ok(())
    }
}

/// The Windows principals of a live deployment, pinned in `host_deployment.json` beside the
/// command line that names them: the live execd compares its `--execd-sid` and its own
/// process token with [`LiveIdentityPin::live_execd_sid`] and its `--runtime-sid` with
/// [`LiveIdentityPin::runtime_sid`] (`live_config::live_identity`), and admits the runtime's
/// principal among the writers of its inputs (`live_config::live_inputs_unwritable`).
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiveIdentityPin {
    /// `identities.runtime_sid`: the runtime's (and the platform owner's) principal.
    pub runtime_sid: String,
    /// `identities.live_execd_sid`: the live execd's own principal.
    pub live_execd_sid: String,
}

impl LiveIdentityPin {
    /// Both numeric Windows SIDs (`S-1-…`), and two different ones — or, under 정민님's
    /// recorded same-principal release (`same_principal`, `safety::LiveSamePrincipal`), one and
    /// the same: the live execd then runs as the runtime's own user, and a pin naming another
    /// principal beside the release is refused as a pin that releases nothing.
    fn verify(&self, same_principal: bool) -> Result<()> {
        if same_principal {
            if !numeric_sid(&self.runtime_sid) || self.runtime_sid != self.live_execd_sid {
                return Err(HostError::Contract(
                    "deployment live_identity: under the live same-principal release the live \
                     execd's SID is the runtime's (one numeric Windows SID)",
                ));
            }
            return Ok(());
        }
        if !two_numeric_sids(&self.runtime_sid, &self.live_execd_sid) {
            return Err(HostError::Contract(
                "deployment live_identity: two different numeric Windows SIDs are required",
            ));
        }
        Ok(())
    }

    /// Whether the live execd runs as the runtime's own principal (the pin names one SID
    /// twice — only a manifest recording the same-principal release loads so).
    pub fn same_principal(&self) -> bool {
        self.runtime_sid == self.live_execd_sid
    }
}

/// `host_deployment.json` pins both identities and they cross (safety audit 4 LOW-4): the
/// isolated paper execd's account is the live execd's — one account could then read both the
/// paper env file and the Toss env file — or the runtime's, the live execd's account is the
/// runtime's, or the two pins name two runtime principals (the runtime is one process, and
/// each execd admits its pin's runtime among the writers of its inputs). Deploy init refuses
/// the same at install (`deploy.rs` `live_identity`, `paper_execd_identity`); a document
/// edited by hand is refused at load, by every service.
pub const DEPLOYMENT_IDENTITY_PINS_CONFLICT: &str = "DEPLOYMENT_IDENTITY_PINS_CONFLICT";

/// The two pins held apart ([`DEPLOYMENT_IDENTITY_PINS_CONFLICT`]): each pin keeps its own two
/// principals apart ([`PaperIdentityPin::verify`], [`LiveIdentityPin::verify`]); this keeps the
/// three of both apart — one runtime, two execd accounts that are neither it nor each other.
fn identity_pins_apart(paper: &PaperIdentityPin, live: &LiveIdentityPin) -> Result<()> {
    if paper.execd_sid == live.live_execd_sid {
        return Err(HostError::Contract(
            "DEPLOYMENT_IDENTITY_PINS_CONFLICT: paper_identity.execd_sid is \
             live_identity.live_execd_sid - one account would read both the paper env file and \
             the Toss env file",
        ));
    }
    if paper.execd_sid == live.runtime_sid {
        return Err(HostError::Contract(
            "DEPLOYMENT_IDENTITY_PINS_CONFLICT: paper_identity.execd_sid is \
             live_identity.runtime_sid - the paper execd's account is the runtime's",
        ));
    }
    if live.live_execd_sid == paper.runtime_sid {
        return Err(HostError::Contract(
            "DEPLOYMENT_IDENTITY_PINS_CONFLICT: live_identity.live_execd_sid is \
             paper_identity.runtime_sid - the live execd's account is the runtime's",
        ));
    }
    if paper.runtime_sid != live.runtime_sid {
        return Err(HostError::Contract(
            "DEPLOYMENT_IDENTITY_PINS_CONFLICT: paper_identity and live_identity pin two runtime \
             principals - the runtime is one",
        ));
    }
    Ok(())
}

/// Where the rollback receipt is and what its bytes must hash to.
///
/// The digest is what makes the receipt content-addressed: a deployment names one exact
/// document, so substituting a more agreeable one after the fact changes the hash and the
/// rollback stops being proven.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackReceiptRef {
    /// Path to the `host_rollback_receipt.v1` document.
    pub path: PathBuf,
    /// Lower-case SHA-256 of that document's bytes.
    pub sha256: String,
}

/// One loaded, path-resolved deployment. Construction performs no cutover and no write.
pub struct Deployment {
    manifest: DeploymentManifest,
    release: ReleaseBundle,
    authority_root: PathBuf,
    state_directory: PathBuf,
    kind: ServiceKind,
    /// Why this rollback boot is not proven, when it is not. Judged once, at load: the
    /// receipt is an immutable document, so re-reading it every host sample would only
    /// create a window in which the answer could change.
    rollback_fault: Option<&'static str>,
    /// This execd opened paper venues ([`Deployment::with_paper_venues`]): it holds broker
    /// credentials whatever the manifest declared.
    paper_venues: bool,
    /// This execd opened live venues ([`Deployment::with_live_venues`]): it holds real-money
    /// broker credentials, which only the isolated identity covers.
    live_venues: bool,
    /// Where this process's cold-boot inventory comes from
    /// ([`Deployment::with_inventory_handoff`]).
    inventory_source: InventorySource,
    /// The last handed-down inventory refusal said on stderr: a sample every resample
    /// interval says one refusal once, not once per sample.
    handoff_said: std::sync::Mutex<Option<String>>,
}

/// Where a process's cold-boot inventory comes from.
enum InventorySource {
    /// Its own scan of the machine ([`Deployment::cold_boot_inventory`]): every process but an
    /// adopted execd, exactly as before.
    OwnScan,
    /// The inventory an elevated `stockctl` took and handed down (`supervisor::handoff`): an
    /// adopted execd's, read from the runtime's state directory and written by the allowed
    /// principals alone (the runtime's pinned one beside `SYSTEM`, `Administrators` and
    /// `TrustedInstaller`).
    Handoff {
        /// The runtime's state directory (`--shared-state`).
        runtime_state: PathBuf,
        /// The runtime principal `host_deployment.json` pins; `None` judges nothing and
        /// refuses.
        runtime_sid: Option<String>,
    },
}

impl Deployment {
    pub fn load(
        state_directory: &Path,
        authority_root: &Path,
        manifest_path: &Path,
        kind: ServiceKind,
    ) -> Result<Self> {
        let manifest: DeploymentManifest = decode(&fs::read(manifest_path)?)
            .map_err(|_| HostError::Contract("deployment manifest is not host_deployment.v1"))?;
        if manifest.schema != DEPLOYMENT_SCHEMA
            || manifest.minimum_disk_bytes == 0
            || manifest.observation_max_age_ns <= 0
        {
            return Err(HostError::Contract(
                "deployment manifest fields out of contract",
            ));
        }
        manifest.clock_sync.verify()?;
        if let Some(pin) = &manifest.live_identity {
            pin.verify(manifest.credentials.live_same_principal.is_some())?;
        }
        if let Some(pin) = &manifest.paper_identity {
            pin.verify()?;
        }
        if let (Some(paper), Some(live)) = (&manifest.paper_identity, &manifest.live_identity) {
            identity_pins_apart(paper, live)?;
        }
        let release = ReleaseBundle::try_from(
            decode::<ReleaseBundleDraft>(&fs::read(&manifest.release_bundle)?)
                .map_err(|_| HostError::Contract("release bundle manifest is not decodable"))?,
        )
        .map_err(|_| HostError::Contract("release bundle manifest failed its own contract"))?;
        if release.is_dirty() {
            return Err(HostError::Contract("a dirty ReleaseBundle is never served"));
        }
        manifest.credentials.verify()?;
        // The legacy tree is the needle of every cutover gate (interpreters under it,
        // autostart entries naming it). A root that does not resolve would silently turn
        // every gate into a pass, which is the exact hole the cutover exists to close.
        fs::canonicalize(&manifest.legacy_root).map_err(|_| {
            HostError::Contract("deployment legacy_root does not resolve; cutover cannot inventory")
        })?;
        let rollback_fault = unproven_rollback(state_directory, &manifest, &release);
        Ok(Self {
            manifest,
            release,
            authority_root: authority_root.to_path_buf(),
            state_directory: state_directory.to_path_buf(),
            kind,
            rollback_fault,
            paper_venues: false,
            live_venues: false,
            inventory_source: InventorySource::OwnScan,
            handoff_said: std::sync::Mutex::new(None),
        })
    }

    /// An adopted execd's deployment (`local.rs`, `--stockctl-config`): its cold-boot
    /// inventory, at the cutover and on every host sample, is the one `stockctl` handed down
    /// into `runtime_state` (`supervisor::handoff`) — never its own scan, which cannot list the
    /// scheduled-task store as its account, and never a fallback to it. The document must be
    /// written by `SYSTEM`, `Administrators`, `TrustedInstaller` and `runtime_sid` (the runtime
    /// principal `host_deployment.json` pins) alone, be `execd_inventory_handoff.v1` and come
    /// from this host; then [`ColdBootInventory::verify`] judges it with
    /// `observation_max_age_ns`, as it judges an own scan. A refusal is
    /// `EXECD_INVENTORY_HANDOFF_<reason>` and refuses the cutover, so the boot, exactly where
    /// an own scan's refusal does.
    ///
    /// # Errors
    ///
    /// Any process but execd: only an adopted execd is handed an inventory.
    pub fn with_inventory_handoff(
        mut self,
        runtime_state: &Path,
        runtime_sid: Option<String>,
    ) -> Result<Self> {
        if self.kind != ServiceKind::Execd {
            return Err(HostError::Contract(
                "a handed-down cold-boot inventory is an adopted execd's alone",
            ));
        }
        self.inventory_source = InventorySource::Handoff {
            runtime_state: runtime_state.to_path_buf(),
            runtime_sid,
        };
        Ok(self)
    }

    /// Whether this deployment's inventory is the one `stockctl` handed down
    /// ([`Deployment::with_inventory_handoff`]) rather than its own scan.
    pub fn inventory_handed_down(&self) -> bool {
        matches!(self.inventory_source, InventorySource::Handoff { .. })
    }

    /// Execd with the live venues it **opened** (`CredentialOwnership::with_live_venues`):
    /// from here on it is judged as holding live broker credentials, refused without the
    /// isolated service identity. A live execd asks [`Deployment::permits_live_credentials`]
    /// before it reads a Toss env file and opens none without it (the venues are then
    /// `DISABLED`, `LIVE_ISOLATION_REQUIRED`), so this refusal is the backstop, not the
    /// path. `opened = false` changes nothing.
    pub fn with_live_venues(mut self, opened: bool) -> Result<Self> {
        if opened && self.kind != ServiceKind::Execd {
            return Err(HostError::Contract("live venues belong to execd"));
        }
        self.live_venues = opened;
        self.credentials()?;
        Ok(self)
    }

    /// Whether this process may hold live venue credentials: an execd whose ownership,
    /// judged as holding them, verifies — the isolated service identity declared, the
    /// paper identity exemption counting for nothing. Asked before any Toss env file is
    /// read; changes nothing.
    pub fn permits_live_credentials(&self) -> bool {
        self.kind == ServiceKind::Execd
            && self.credentials_with_live(self.paper_venues, true).is_ok()
    }

    /// Execd with the paper venues it **opened** — their credentials read and kept
    /// (`CredentialOwnership::with_paper_venues`): from here on it is judged as holding
    /// broker credentials, and a deployment without the isolated service identity is
    /// refused. Execd asks [`Deployment::permits_paper_credentials`] before it reads a paper
    /// env file and opens none without it (the venues are then `DISABLED`,
    /// `PAPER_ISOLATION_REQUIRED`, and Shadow runs), so this refusal is the backstop, not
    /// the path. `opened = false` changes nothing.
    pub fn with_paper_venues(mut self, opened: bool) -> Result<Self> {
        if opened && self.kind != ServiceKind::Execd {
            return Err(HostError::Contract("paper venues belong to execd"));
        }
        self.paper_venues = opened;
        self.credentials()?;
        Ok(self)
    }

    /// Whether this process may hold paper credentials: an execd whose ownership, judged
    /// as holding broker credentials, verifies — the isolated service identity declared.
    /// Asked before any paper env file is read; changes nothing.
    pub fn permits_paper_credentials(&self) -> bool {
        self.kind == ServiceKind::Execd && self.credentials_with(true).is_ok()
    }

    /// Whether execd must hold the isolated service identity it declares before a
    /// paper venue opens: the deployment declares `isolated_service_identity` (item A,
    /// `shadow_config::paper_identity`). An exempted deployment
    /// (`PaperIdentityExemption`, isolation `false`) holds execd to nothing more.
    pub fn paper_identity_required(&self) -> bool {
        self.kind == ServiceKind::Execd && self.manifest.credentials.isolated_service_identity
    }

    /// Whether the deployment declares `isolated_service_identity`, whatever service this is:
    /// the runtime asks it to know whether execd runs as its own account behind the execution
    /// pipe (`deploy::adopts_execd`, `local.rs` `execution_peer`; safety audit 4 LOW-5).
    pub fn isolated_service_identity(&self) -> bool {
        self.manifest.credentials.isolated_service_identity
    }

    /// The ownership this process is held to, measured (see `credentials`), refused when
    /// violated. The read model calls it once at boot: it has no host sample that would.
    pub fn verify_credentials(&self) -> Result<()> {
        self.credentials().map(|_| ())
    }

    pub fn max_age_ns(&self) -> i64 {
        self.manifest.observation_max_age_ns
    }

    /// The principals a live deployment pins ([`LiveIdentityPin`]); `None` in any other.
    pub fn live_identity_pin(&self) -> Option<&LiveIdentityPin> {
        self.manifest.live_identity.as_ref()
    }

    /// 정민님's recorded same-principal release (`credentials.live_same_principal`, the
    /// live execd and the runtime one user); `None` in any other deployment.
    pub fn live_same_principal(&self) -> Option<&crate::safety::LiveSamePrincipal> {
        self.manifest.credentials.live_same_principal.as_ref()
    }

    /// The principals an isolated deployment pins for the Shadow / paper execd
    /// ([`PaperIdentityPin`]); `None` in any other.
    pub fn paper_identity_pin(&self) -> Option<&PaperIdentityPin> {
        self.manifest.paper_identity.as_ref()
    }

    /// The declared authoritative time source. `local.rs` runs the SNTP producer
    /// from it and `HostService` judges every measurement against it.
    pub fn clock_sync(&self) -> &crate::clock_sync::ClockSyncPolicy {
        &self.manifest.clock_sync
    }

    pub fn compatibility(&self) -> Compatibility {
        Compatibility::for_release(&self.release)
    }

    /// A rollback boot may only serve the previous bundle's OWN binaries. The artifacts are
    /// this process's image and its sibling service image — what the installer actually left
    /// on disk — not a declared digest.
    ///
    /// This is §3's *old artifact 존재/checksum* line and nothing more. Whether the other six
    /// steps ran is `unproven_rollback`'s question, answered at load and enforced by
    /// [`Deployment::observe`].
    pub fn verify_rollback(&self) -> Result<()> {
        let Some(revision) = self.manifest.rollback_from_revision else {
            return Ok(());
        };
        let plan = RollbackPlan::new(
            DeploymentRevision::new(revision),
            self.release.release_bundle_id().clone(),
        );
        let executable = std::env::current_exe()?;
        let directory = executable
            .parent()
            .ok_or(HostError::Contract("service image has no directory"))?;
        let runtime = fs::read(directory.join(RUNTIME_IMAGE))?;
        let execd = fs::read(directory.join(EXECD_IMAGE))?;
        // The live execd runs a copy of the execd image under its own name: a rollback
        // serves it only when it is that image byte for byte.
        if is_live_execd_image(&executable) && fs::read(&executable)? != execd {
            return Err(HostError::Contract(
                "rollback artifact missing or checksum mismatch",
            ));
        }
        safety::verify_rollback_selection(
            &plan,
            &self.release,
            &self.compatibility(),
            &[("stock-runtime", &runtime), ("stock-execd", &execd)],
        )
    }

    /// ① live legacy daemons ② autostart residue ③ legacy holdings, and only then the marker.
    /// A refusal leaves the authority root exactly as it was.
    pub fn cutover(&self, now_unix_ns: i64) -> Result<()> {
        let inventory = self.inventory(now_unix_ns)?;
        inventory.verify(now_unix_ns, self.manifest.observation_max_age_ns)?;
        let positions = legacy_open_positions(&self.authority_root)?;
        if positions != 0 {
            return Err(HostError::Contract(
                "legacy holdings are not flat; hand the positions over before cutover",
            ));
        }
        fs::create_dir_all(&self.authority_root)?;
        safety::select_rust(&self.authority_root, &self.state_directory)
    }

    /// Complete current sample. `execution_connected` is the live peer state this tick and
    /// `storage_verified` is the result of the caller's `verify_storage` — neither is declared.
    ///
    /// A rollback boot whose receipt does not replay §3's seven steps produces no sample at
    /// all: `host_safety_verified` stays false, the service keeps serving read-only and
    /// `READY` is unreachable (`GPT-AUTO-CHECK-0056` P1-4). Refusing READY rather than the
    /// process is the point — a rollback that has not finished its procedure is exactly the
    /// state an operator still has to drive, and killing the service would take away the
    /// health, drain and reconcile it is driven with.
    pub fn observe(
        &self,
        now_unix_ns: i64,
        execution_connected: bool,
        storage_verified: bool,
    ) -> Result<HostObservation> {
        if let Some(fault) = self.rollback_fault {
            return Err(HostError::Contract(fault));
        }
        if self.manifest.rollback_from_revision.is_some() {
            ready_now(&self.state_directory, now_unix_ns).map_err(HostError::Contract)?;
        }
        Ok(HostObservation {
            inventory: self.inventory(now_unix_ns)?,
            compatibility: self.compatibility(),
            credentials: self.credentials()?,
            available_disk_bytes: available_disk_bytes(&self.state_directory),
            minimum_disk_bytes: self.manifest.minimum_disk_bytes,
            database_integrity_ok: storage_verified,
            // The runtime's execution service is its execd peer; execd IS that service, and
            // this sample only exists because its own storage verified in the same tick.
            execution_service_healthy: match self.kind {
                ServiceKind::Runtime => execution_connected,
                _ => storage_verified,
            },
        })
    }

    /// The installer's declaration, overruled by what this process can measure about itself:
    /// a runtime that actually carries broker credentials is a violation regardless of a file,
    /// and an execd that carries them holds them — so it needs the isolated identity even when
    /// the manifest declared a credential-free (Shadow) execd.
    fn credentials(&self) -> Result<CredentialOwnership> {
        self.credentials_with_live(self.paper_venues, self.live_venues)
    }

    fn credentials_with(&self, paper_venues: bool) -> Result<CredentialOwnership> {
        self.credentials_with_live(paper_venues, self.live_venues)
    }

    fn credentials_with_live(
        &self,
        paper_venues: bool,
        live_venues: bool,
    ) -> Result<CredentialOwnership> {
        let mut credentials = self
            .manifest
            .credentials
            .clone()
            .with_paper_venues(paper_venues)
            .with_live_venues(live_venues);
        let carries = this_process_has_broker_credentials();
        match self.kind {
            ServiceKind::Runtime if carries => credentials.runtime_has_broker_credentials = true,
            ServiceKind::Execd if carries => credentials.execd_has_broker_credentials = true,
            ServiceKind::Surface if carries => credentials.surface_has_broker_credentials = true,
            _ => {}
        }
        credentials.verify()?;
        Ok(credentials)
    }

    /// This process's cold-boot inventory: its own scan, or for an adopted execd the one
    /// `stockctl` handed down ([`Deployment::with_inventory_handoff`]).
    fn inventory(&self, now_unix_ns: i64) -> Result<ColdBootInventory> {
        match &self.inventory_source {
            InventorySource::OwnScan => self.cold_boot_inventory(now_unix_ns),
            InventorySource::Handoff {
                runtime_state,
                runtime_sid,
            } => self.handed_down(runtime_state, runtime_sid.as_deref(), now_unix_ns),
        }
    }

    /// The handed-down inventory (`supervisor::handoff::read`), refused with its own code
    /// when it is absent, unreadable, not this schema, from another host or writable by a
    /// principal outside the allowlist — and when [`ColdBootInventory::verify`], with this
    /// deployment's `observation_max_age_ns`, refuses it as incomplete or out of its window.
    /// What verify refuses as observed (a legacy daemon, an autostart, two authorities) is
    /// returned as observed: the caller's verify refuses it in its own words, as it refuses an
    /// own scan's. Each refusal is said once on stderr with what it met.
    fn handed_down(
        &self,
        runtime_state: &Path,
        runtime_sid: Option<&str>,
        now_unix_ns: i64,
    ) -> Result<ColdBootInventory> {
        let max_age_ns = self.manifest.observation_max_age_ns;
        let refused = match handoff::read(runtime_state, runtime_sid) {
            Err(refused) => refused,
            Ok(inventory) => {
                let named = handoff::classify(&inventory, now_unix_ns, max_age_ns)
                    .zip(inventory.verify(now_unix_ns, max_age_ns).err());
                match named {
                    None => {
                        self.say_handoff(None);
                        return Ok(inventory);
                    }
                    Some((refusal, error)) => handoff::Refused {
                        refusal,
                        detail: format!(
                            "{error}; taken at {} ns, observation_max_age_ns {max_age_ns}",
                            inventory.observed_at_ns
                        ),
                    },
                }
            }
        };
        self.say_handoff(Some(&refused));
        Err(HostError::Contract(refused.refusal.message()))
    }

    /// Says a handed-down inventory refusal on stderr (`{"event": <code>, "detail": …}`) when
    /// it is not the one said last; `None` (accepted) forgets it, so a recurrence is said again.
    fn say_handoff(&self, refused: Option<&handoff::Refused>) {
        let Ok(mut said) = self.handoff_said.lock() else {
            return;
        };
        let line = refused.map(|refused| {
            serde_json::json!({ "event": refused.refusal.code(), "detail": refused.detail })
                .to_string()
        });
        if let Some(text) = line.as_deref()
            && said.as_deref() != Some(text)
        {
            eprintln!("{text}");
        }
        *said = line;
    }

    /// This process's own cold-boot inventory of the machine at `now_unix_ns`: the processes
    /// by image, the legacy runner's record, the Startup folders, the Run keys and the
    /// scheduled-task store. Every process judges its own — except an adopted execd, whose
    /// account cannot list the store and which is handed this one, taken by an elevated
    /// `stockctl` (`supervisor::handoff::take`).
    ///
    /// # Errors
    ///
    /// A legacy root that no longer resolves, a process snapshot refused, a Startup folder or
    /// Run key that would not read: a store that would not be read is never read as empty.
    pub fn cold_boot_inventory(&self, now_unix_ns: i64) -> Result<ColdBootInventory> {
        let legacy_root = canonical(&self.manifest.legacy_root).ok_or(HostError::Contract(
            "deployment legacy_root no longer resolves; refusing to inventory blind",
        ))?;
        let installation = installation_directory();
        let processes = snapshot_processes()?;
        let mut roles: Vec<AuthorityProcess> = Vec::new();
        let mut seen = BTreeSet::new();
        for process in &processes {
            if let Some(role) = role_of(process, Some(&legacy_root), installation.as_deref())
                && seen.insert(process.pid)
            {
                roles.push(AuthorityProcess {
                    pid: process.pid,
                    role,
                });
            }
        }
        if let Some(recorded) = legacy_manifest(&self.authority_root)? {
            let alive = processes.iter().find(|process| process.pid == recorded.pid);
            // A recorded runner whose PID is alive and is not one of OUR images counts. A pid
            // and a creation time name one process for as long as it lives, so a live pid the
            // OS created at another instant than the recorded one is a later process holding a
            // reused number: the recorded runner has exited (`LegacyManifest::may_be`). Without
            // a recorded time, or when the live process's own cannot be read, PID reuse counts
            // as before — the pid alone cannot prove the old runner died.
            if let Some(process) = alive
                && !is_service_image(&process.name)
                && recorded.may_be(os::identity(recorded.pid))
                && seen.insert(recorded.pid)
            {
                roles.push(AuthorityProcess {
                    pid: recorded.pid,
                    role: AuthorityRole::LegacyTrading,
                });
            }
        }
        let autostart = self.autostart_references_legacy(&legacy_root)?;
        // The scheduled-task store, through the SAME function the supervisor's scan uses
        // (`GPT-AUTO-CHECK-0056` P0-6): a service started by hand, without `stockctl`, must
        // not be asked a weaker question than one the supervisor started. A store that could
        // not be observed — and that no administrator seal accounts for — leaves this
        // inventory incomplete, which `ColdBootInventory::verify` refuses.
        let tasks = legacy::observe_task_store(
            &self.task_store()?,
            &config::default_markers(),
            &self.state_directory,
        );
        Ok(ColdBootInventory {
            observed_at_ns: now_unix_ns,
            // Every other store this inventory reads either answered or refused: an
            // unreadable process, Startup folder, registry hive or enumeration is an `Err`
            // above, not a quiet zero.
            complete: tasks.errors.is_empty(),
            processes: roles,
            old_autostart_enabled: Some(autostart || !tasks.autostart.is_empty()),
        })
    }

    /// Where Task Scheduler keeps its definitions for this deployment.
    fn task_store(&self) -> Result<PathBuf> {
        match &self.manifest.legacy_task_store {
            Some(path) => Ok(path.clone()),
            None => std::env::var_os("SystemRoot")
                .map(|root| PathBuf::from(root).join("System32").join("Tasks"))
                .ok_or(HostError::Contract(
                    "SystemRoot is not set, so the scheduled-task store cannot be located",
                )),
        }
    }

    fn autostart_references_legacy(&self, legacy_root: &Path) -> Result<bool> {
        for directory in startup_directories() {
            if directory_references(&directory, legacy_root)? {
                return Ok(true);
            }
        }
        registry_autostart_references(legacy_root)
    }
}

const ROLLBACK_RECEIPT_SCHEMA: &str = "host_rollback_receipt.v1";

/// The durable record of one executed rollback.
///
/// It is not a second state machine: every ordering, identity and checksum rule below is
/// `stock_runtime::release::RollbackPlan`'s, replayed step by step. The receipt only carries
/// what the procedure produced, because the seven steps span a drain, a pointer swap, a
/// restart and a broker reconcile — nothing a booting process can perform for itself.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackReceipt {
    schema: String,
    /// The deployment revision restored (§2 `revision`, §3's only input).
    previous_revision: u64,
    /// The bundle that revision shipped, which is the bundle this boot serves.
    previous_release_bundle_id: String,
    /// The bundle rolled back FROM. Restoring the bundle already running is not a rollback.
    superseded_release_bundle_id: String,
    /// §3's steps, in the order they were completed.
    steps: Vec<RollbackReceiptStep>,
}

/// One completed step and the evidence it produced.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackReceiptStep {
    /// A `RollbackStep` contract string.
    step: String,
    /// Address of this step's [`RollbackEvidence`] object under
    /// [`evidence_directory`]: the SHA-256 of that object's own bytes.
    evidence_sha256: String,
    /// `ARTIFACT_CHECKSUM` only: which artifact was checked, under which bundle, and the two
    /// digests that had to agree.
    #[serde(default)]
    artifact: Option<String>,
    #[serde(default)]
    release_bundle_id: Option<String>,
    #[serde(default)]
    expected_sha256: Option<String>,
    #[serde(default)]
    observed_sha256: Option<String>,
}

fn is_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ── §3 step evidence (GPT-AUTO-CHECK-0059 P1) ────────────────────────────────

/// Schema of one completed step's evidence object.
pub const ROLLBACK_EVIDENCE_SCHEMA: &str = "rollback_step_evidence.v1";

/// `<state-dir>/rollback/evidence` — one object per completed step, named by the
/// SHA-256 of its own bytes, which is what the receipt step carries.
pub fn evidence_directory(state_directory: &Path) -> PathBuf {
    state_directory.join("rollback").join("evidence")
}

/// Which durable record a step's evidence was derived from.
///
/// One kind per step, because §3's steps leave different records behind: a
/// receipt that points the drain step at a reconcile row is not a receipt for
/// that step. Every kind names something the platform **already** writes; none
/// of them is a new producer, and the verifier re-derives each one from the
/// live record rather than believing the digest in the object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RollbackSourceKind {
    /// `human.sqlite::human_commands` — the audited command that stopped new
    /// risk. Immutable: `human_control.sql` refuses deletes and identity edits.
    #[serde(rename = "HUMAN_COMMAND_RECEIPT")]
    HumanCommandReceipt,
    /// [`Compatibility`] over the restored bundle and the `PRAGMA user_version`
    /// the live state databases actually carry.
    #[serde(rename = "STATE_COMPATIBILITY")]
    StateCompatibility,
    /// The restored `ReleaseBundle` manifest's own artifact digest.
    #[serde(rename = "RELEASE_BUNDLE_ARTIFACT")]
    ReleaseBundleArtifact,
    /// `runtime.sqlite::active_pointer` joined to its `deployment_set` row —
    /// the single UPDATE that *is* §2's compare-and-swap.
    #[serde(rename = "DEPLOYMENT_ACTIVE_POINTER")]
    DeploymentActivePointer,
    /// `<state-dir>/stockctl.owner.json` — the supervisor generation that owns
    /// this directory, written once when it took the lock.
    #[serde(rename = "SUPERVISOR_LOCK_RECORD")]
    SupervisorLockRecord,
    /// `execution.sqlite::execution_reconcile` — the broker observation.
    #[serde(rename = "EXECUTION_RECONCILE_OBSERVATION")]
    ExecutionReconcileObservation,
    /// `<state-dir>/health/stockctl.json` — the published document, read for
    /// the identity of the supervisor that published it.
    #[serde(rename = "PUBLISHED_HEALTH")]
    PublishedHealth,
}

impl RollbackSourceKind {
    /// The one record kind §3's step leaves behind.
    pub const fn for_step(step: RollbackStep) -> RollbackSourceKind {
        match step {
            RollbackStep::NewRiskDrain => RollbackSourceKind::HumanCommandReceipt,
            RollbackStep::CompatibilityReconcile => RollbackSourceKind::StateCompatibility,
            RollbackStep::ArtifactChecksum => RollbackSourceKind::ReleaseBundleArtifact,
            RollbackStep::ActivePointerSwap => RollbackSourceKind::DeploymentActivePointer,
            RollbackStep::ServiceRestartIfRequired => RollbackSourceKind::SupervisorLockRecord,
            RollbackStep::BrokerReconcile => RollbackSourceKind::ExecutionReconcileObservation,
            RollbackStep::Ready => RollbackSourceKind::PublishedHealth,
        }
    }
}

/// The durable record one step points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackSource {
    /// Which store the record lives in.
    pub kind: RollbackSourceKind,
    /// Identity of the record inside that store: a command id, a release
    /// identity, an artifact name, a deployment revision, a supervisor pid, a
    /// reconcile id, or a published document name.
    #[serde(rename = "ref")]
    pub reference: String,
    /// SHA-256 over the canonical rendering of that record. The verifier
    /// recomputes it from the live store; it never takes this value on trust.
    pub digest: String,
}

/// The deployment facts every step's evidence repeats, so an object lifted from
/// another rollback cannot be replayed into this one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollbackBinding {
    /// The deployment revision being restored.
    pub previous_revision: u64,
    /// The bundle that revision shipped.
    pub previous_release_bundle_id: String,
    /// The bundle rolled back FROM.
    pub superseded_release_bundle_id: String,
}

/// What one completed §3 step left behind, addressed by its own digest.
///
/// This is not a second rollback state machine: the order, identity and
/// checksum rules stay `stock_runtime::release::RollbackPlan`'s. It is the
/// missing half of the receipt — `GPT-AUTO-CHECK-0059` P1 — so that a step is
/// bound to a record the platform wrote rather than to 64 arbitrary hex
/// characters.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollbackEvidence {
    /// [`ROLLBACK_EVIDENCE_SCHEMA`].
    pub schema: String,
    /// The `RollbackStep` contract string this object proves.
    pub step: String,
    /// [`RollbackBinding::previous_revision`].
    pub previous_revision: u64,
    /// [`RollbackBinding::previous_release_bundle_id`].
    pub previous_release_bundle_id: String,
    /// [`RollbackBinding::superseded_release_bundle_id`].
    pub superseded_release_bundle_id: String,
    /// When the step completed, Unix nanoseconds. §3's order is also a time
    /// order, so the verifier requires these to rise strictly.
    pub produced_at_ns: i64,
    /// The durable record this step produced.
    pub source: RollbackSource,
    /// The record as it was read, for a human reading the receipt afterwards.
    /// It is never the authority: [`RollbackSource::digest`] is re-derived from
    /// the live store.
    pub payload: serde_json::Value,
}

/// The `human_commands` row an audited drain/stop/pause leaves behind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HumanCommandReceipt {
    /// `human_commands.command_id`.
    pub command_id: String,
    /// `human_commands.kind` — one of [`NEW_RISK_DRAIN_KINDS`].
    pub kind: String,
    /// `human_commands.issued_by`.
    pub issued_by: String,
    /// `human_commands.state`; only `APPLIED` proves the step ran.
    pub state: String,
    /// `human_commands.issued_at_ns`.
    pub issued_at_ns: i64,
    /// `human_commands.applied_at_ns`.
    pub applied_at_ns: Option<i64>,
}

/// The commands that stop authorizing new risk. §3's first step is satisfied by
/// any of them, and by nothing else — vocabulary taken from the producer
/// (`stock_surface::HumanCommandKind::code`), never spelled out here.
pub const NEW_RISK_DRAIN_KINDS: [HumanCommandKind; 3] = [
    HumanCommandKind::RiskReducing(RiskReducing::Drain),
    HumanCommandKind::RiskReducing(RiskReducing::Stop),
    HumanCommandKind::RiskReducing(RiskReducing::PauseNewRisk),
];

/// `runtime.sqlite::active_pointer` joined to the immutable `deployment_set`
/// row it points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ActiveDeployment {
    /// `active_pointer.revision`.
    pub revision: u64,
    /// `deployment_set.release_bundle_id`.
    pub release_bundle_id: Option<String>,
    /// `deployment_set.config_hash`.
    pub config_hash: Option<String>,
    /// `deployment_set.created_at_ns`.
    pub created_at_ns: i64,
    /// `deployment_set.actor`.
    pub actor: String,
    /// `deployment_set.reason`.
    pub reason: String,
}

/// One `execution.sqlite::execution_reconcile` row: the broker read execd
/// recorded after the restore — what `BROKER_RECONCILE` proves (FIX-1025 A12,
/// 정민님 2026-10-25: the step is "복원 뒤 증권사 조회 기록됨", not the broker
/// agreeing with the book). Only the row's fixed columns: its verdict and
/// resolution move after the step (a finding resolved later), and a record
/// that moved would refuse a receipt that was true when written.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReconcileObservationRecord {
    /// `execution_reconcile.reconcile_id`.
    pub reconcile_id: String,
    /// `execution_reconcile.account_id`.
    pub account_id: String,
    /// `execution_reconcile.instrument_id`.
    pub instrument_id: String,
    /// `execution_reconcile.order_id`, NULL for a position-level observation.
    pub order_id: Option<String>,
    /// `execution_reconcile.opened_at_ns`: when the read was recorded — the
    /// step's completion.
    pub opened_at_ns: i64,
}

/// The identity a published health document carries for as long as one
/// supervisor owns the directory: which document, which process, and when that
/// process started. `observed_at_ns` moves every publication, so the bytes of
/// the document are not an address — these three fields are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PublishedHealthIdentity {
    /// File name under `<state-dir>/health`.
    pub document: String,
    /// `SupervisorHealth::pid`.
    pub pid: u32,
    /// `SupervisorHealth::start_time_ns`.
    pub start_time_ns: i64,
}

/// SHA-256 over a record's canonical JSON. Struct fields serialize in
/// declaration order, so producer and verifier cannot disagree about the bytes.
fn record_digest(record: &impl Serialize) -> Result<String> {
    Ok(hex::encode(Sha256::digest(serde_json::to_vec(record)?)))
}

impl RollbackEvidence {
    fn bind(
        step: RollbackStep,
        binding: &RollbackBinding,
        produced_at_ns: i64,
        kind: RollbackSourceKind,
        reference: String,
        digest: String,
        payload: serde_json::Value,
    ) -> RollbackEvidence {
        RollbackEvidence {
            schema: ROLLBACK_EVIDENCE_SCHEMA.to_string(),
            step: step.code().to_string(),
            previous_revision: binding.previous_revision,
            previous_release_bundle_id: binding.previous_release_bundle_id.clone(),
            superseded_release_bundle_id: binding.superseded_release_bundle_id.clone(),
            produced_at_ns,
            source: RollbackSource {
                kind,
                reference,
                digest,
            },
            payload,
        }
    }

    /// `NEW_RISK_DRAIN` from the `human_commands` row the audited command left.
    ///
    /// # Errors
    ///
    /// Serialization of the record.
    pub fn from_human_receipt(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        receipt: &HumanCommandReceipt,
    ) -> Result<RollbackEvidence> {
        Ok(RollbackEvidence::bind(
            RollbackStep::NewRiskDrain,
            binding,
            produced_at_ns,
            RollbackSourceKind::HumanCommandReceipt,
            receipt.command_id.clone(),
            record_digest(receipt)?,
            serde_json::to_value(receipt)?,
        ))
    }

    /// `COMPATIBILITY_RECONCILE` from the compatibility the restored set was
    /// judged with — the restored bundle's identity beside the generation the
    /// live state databases carry.
    ///
    /// # Errors
    ///
    /// Serialization of the record.
    pub fn from_state_compatibility(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        compatibility: &Compatibility,
    ) -> Result<RollbackEvidence> {
        Ok(RollbackEvidence::bind(
            RollbackStep::CompatibilityReconcile,
            binding,
            produced_at_ns,
            RollbackSourceKind::StateCompatibility,
            compatibility.release_identity.clone(),
            record_digest(compatibility)?,
            serde_json::to_value(compatibility)?,
        ))
    }

    /// `ARTIFACT_CHECKSUM` from the digest the restored bundle recorded for one
    /// of its own service artifacts.
    pub fn from_release_artifact(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        artifact: &str,
        recorded_sha256: &str,
    ) -> RollbackEvidence {
        RollbackEvidence::bind(
            RollbackStep::ArtifactChecksum,
            binding,
            produced_at_ns,
            RollbackSourceKind::ReleaseBundleArtifact,
            artifact.to_string(),
            recorded_sha256.to_string(),
            serde_json::Value::Null,
        )
    }

    /// `ACTIVE_POINTER_SWAP` from the row the compare-and-swap moved to.
    ///
    /// # Errors
    ///
    /// Serialization of the record.
    pub fn from_active_deployment(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        deployment: &ActiveDeployment,
    ) -> Result<RollbackEvidence> {
        Ok(RollbackEvidence::bind(
            RollbackStep::ActivePointerSwap,
            binding,
            produced_at_ns,
            RollbackSourceKind::DeploymentActivePointer,
            deployment.revision.to_string(),
            record_digest(deployment)?,
            serde_json::to_value(deployment)?,
        ))
    }

    /// `SERVICE_RESTART_IF_REQUIRED` from the supervisor generation that owns
    /// the state directory after the restart.
    ///
    /// # Errors
    ///
    /// Serialization of the record.
    pub fn from_supervisor_lock(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        record: &lock::LockRecord,
    ) -> Result<RollbackEvidence> {
        Ok(RollbackEvidence::bind(
            RollbackStep::ServiceRestartIfRequired,
            binding,
            produced_at_ns,
            RollbackSourceKind::SupervisorLockRecord,
            record.pid.to_string(),
            record_digest(record)?,
            serde_json::to_value(record)?,
        ))
    }

    /// `BROKER_RECONCILE` from the row of the broker read execd recorded after
    /// the restore.
    ///
    /// # Errors
    ///
    /// Serialization of the record.
    pub fn from_reconcile_observation(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        observation: &ReconcileObservationRecord,
    ) -> Result<RollbackEvidence> {
        Ok(RollbackEvidence::bind(
            RollbackStep::BrokerReconcile,
            binding,
            produced_at_ns,
            RollbackSourceKind::ExecutionReconcileObservation,
            observation.reconcile_id.clone(),
            record_digest(observation)?,
            serde_json::to_value(observation)?,
        ))
    }

    /// `READY` from the health document the restored platform published.
    ///
    /// # Errors
    ///
    /// Serialization of the record.
    pub fn from_published_health(
        binding: &RollbackBinding,
        produced_at_ns: i64,
        identity: &PublishedHealthIdentity,
    ) -> Result<RollbackEvidence> {
        Ok(RollbackEvidence::bind(
            RollbackStep::Ready,
            binding,
            produced_at_ns,
            RollbackSourceKind::PublishedHealth,
            identity.document.clone(),
            record_digest(identity)?,
            serde_json::to_value(identity)?,
        ))
    }

    /// The object's bytes.
    ///
    /// # Errors
    ///
    /// Serialization.
    pub fn object(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }

    /// The address those bytes have, which is what a receipt step carries.
    ///
    /// # Errors
    ///
    /// Serialization.
    pub fn address(&self) -> Result<String> {
        Ok(hex::encode(Sha256::digest(self.object()?)))
    }

    /// Writes the object under [`evidence_directory`] and returns its address.
    ///
    /// The write is a temporary file, an fsync and a rename, so a reader never
    /// sees a half-written object at an address that claims to be its digest.
    ///
    /// # Errors
    ///
    /// Serialization, or the OS error from creating, writing, syncing or
    /// renaming.
    pub fn publish(&self, state_directory: &Path) -> Result<String> {
        use std::io::Write;
        let bytes = self.object()?;
        let address = hex::encode(Sha256::digest(&bytes));
        let directory = evidence_directory(state_directory);
        fs::create_dir_all(&directory)?;
        let staging = directory.join(format!(".{address}.tmp-{}", std::process::id()));
        {
            let mut file = fs::File::create(&staging)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&staging, directory.join(&address))?;
        Ok(address)
    }
}

/// The artifact evidence `ARTIFACT_CHECKSUM` carries, refused unless it names one of the
/// previous bundle's own service artifacts with the digest that bundle recorded.
fn receipt_artifact(
    entry: &RollbackReceiptStep,
    previous: &ReleaseBundle,
) -> Option<ArtifactEvidence> {
    let name = entry.artifact.as_deref()?;
    let recorded = match name {
        "stock-runtime" => previous.rust().stock_runtime_sha256(),
        "stock-execd" => previous.rust().stock_execd_sha256(),
        _ => return None,
    };
    let expected = entry.expected_sha256.as_deref()?;
    let observed = entry.observed_sha256.as_deref()?;
    // A receipt that supplies its own "expected" digest would be checking itself.
    if expected != recorded {
        return None;
    }
    ArtifactEvidence::new(
        ArtifactName::new(name).ok()?,
        ReleaseBundleId::new(entry.release_bundle_id.clone()?).ok()?,
        expected,
        observed,
    )
    .ok()
}

/// The supervisor's own published document (`supervisor.rs::publish`). It is the
/// only health document that carries `pid`/`start_time_ns` at the top level, and
/// naming it by constant is also what keeps a receipt from reaching outside
/// `<state-dir>/health` with a relative path.
const SUPERVISOR_HEALTH: &str = "stockctl.json";

/// Opens a state database read-only. A file that is not there recorded nothing.
fn open_state_database(path: &Path) -> std::result::Result<Connection, &'static str> {
    if !path.is_file() {
        return Err("rollback step evidence names a state database this host does not have");
    }
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|_| "rollback step evidence names a state database that cannot be read")
}

fn user_version(path: &Path) -> std::result::Result<i64, &'static str> {
    open_state_database(path)?
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|_| "rollback step evidence names a state database that cannot be read")
}

/// What the live store says about the record one step names.
struct ObservedRecord {
    /// SHA-256 of the record's canonical rendering.
    digest: String,
    /// When the record says the step itself completed: the drain command's
    /// `applied_at_ns`, the broker read's `opened_at_ns`. §3's order is read
    /// from these, never from the evidence object's own `produced_at_ns`
    /// (GPT-AUTO-CHECK 0068 P0-1).
    completed_at_ns: Option<i64>,
    /// When the record came into existence, for records whose time is not the
    /// step's completion (a deployment set created before the rollback, the
    /// supervisor generation's boot). Evidence cannot predate it.
    exists_since_ns: Option<i64>,
}

impl ObservedRecord {
    fn untimed(digest: String) -> ObservedRecord {
        ObservedRecord {
            digest,
            completed_at_ns: None,
            exists_since_ns: None,
        }
    }
}

/// Re-derives, from the live store, the digest of the record a step names.
///
/// Nothing here reads the evidence object's own `digest`: the caller compares
/// the two. A record that is absent, that names another rollback, or that says
/// the step did not actually happen (a command that was never applied, a
/// reconcile that did not match) is a refusal, never an unchecked step.
fn observed_record(
    state_directory: &Path,
    release: &ReleaseBundle,
    revision: u64,
    source: &RollbackSource,
) -> std::result::Result<ObservedRecord, &'static str> {
    let unrenderable = |_| "rollback step evidence record could not be rendered";
    match source.kind {
        RollbackSourceKind::HumanCommandReceipt => {
            let connection = open_state_database(&state_directory.join("human.sqlite"))?;
            let row: (String, String, String, i64, Option<i64>) = connection
                .query_row(
                    "SELECT kind,issued_by,state,issued_at_ns,applied_at_ns \
                     FROM human_commands WHERE command_id=?1",
                    [source.reference.as_str()],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                        ))
                    },
                )
                .map_err(|_| "rollback NEW_RISK_DRAIN names no human command on this host")?;
            let receipt = HumanCommandReceipt {
                command_id: source.reference.clone(),
                kind: row.0,
                issued_by: row.1,
                state: row.2,
                issued_at_ns: row.3,
                applied_at_ns: row.4,
            };
            if receipt.state != "APPLIED" {
                return Err("rollback NEW_RISK_DRAIN names a human command that was never applied");
            }
            if !NEW_RISK_DRAIN_KINDS
                .iter()
                .any(|kind| kind.code() == receipt.kind)
            {
                return Err("rollback NEW_RISK_DRAIN names a command that does not stop new risk");
            }
            Ok(ObservedRecord {
                digest: record_digest(&receipt).map_err(unrenderable)?,
                completed_at_ns: Some(receipt.applied_at_ns.ok_or(
                    "rollback NEW_RISK_DRAIN names a human command that was never applied",
                )?),
                exists_since_ns: None,
            })
        }
        RollbackSourceKind::StateCompatibility => {
            let observed = Compatibility {
                release_identity: release.identity().as_str().into(),
                runtime_schema: user_version(&state_directory.join("runtime.sqlite"))?,
                // Execd's file, in its own directory once deploy moved it (item A).
                execution_schema: user_version(
                    &crate::deploy::execd_state_dir(state_directory).join("execution.sqlite"),
                )?,
                protocol: stock_ipc::PROTOCOL_VERSION,
            };
            if source.reference != observed.release_identity {
                return Err("rollback COMPATIBILITY_RECONCILE names another release identity");
            }
            record_digest(&observed)
                .map(ObservedRecord::untimed)
                .map_err(unrenderable)
        }
        RollbackSourceKind::ReleaseBundleArtifact => match source.reference.as_str() {
            "stock-runtime" => Ok(ObservedRecord::untimed(
                release.rust().stock_runtime_sha256().to_string(),
            )),
            "stock-execd" => Ok(ObservedRecord::untimed(
                release.rust().stock_execd_sha256().to_string(),
            )),
            _ => Err("rollback ARTIFACT_CHECKSUM names no artifact of the previous bundle"),
        },
        RollbackSourceKind::DeploymentActivePointer => {
            let connection = open_state_database(&state_directory.join("runtime.sqlite"))?;
            let row: (i64, Option<String>, Option<String>, i64, String, String) = connection
                .query_row(
                    "SELECT s.revision,s.release_bundle_id,s.config_hash,s.created_at_ns,\
                     s.actor,s.reason FROM active_pointer p \
                     JOIN deployment_set s ON s.revision=p.revision WHERE p.id=1",
                    [],
                    |row| {
                        Ok((
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                        ))
                    },
                )
                .map_err(
                    |_| "rollback ACTIVE_POINTER_SWAP names no active deployment on this host",
                )?;
            let deployment = ActiveDeployment {
                revision: u64::try_from(row.0)
                    .map_err(|_| "the active deployment pointer names an invalid revision")?,
                release_bundle_id: row.1,
                config_hash: row.2,
                created_at_ns: row.3,
                actor: row.4,
                reason: row.5,
            };
            // The swap is only done when the pointer names the revision being restored,
            // and that revision may not have shipped a different bundle.
            if deployment.revision != revision || source.reference != revision.to_string() {
                return Err("the active deployment pointer does not name the restored revision");
            }
            if deployment
                .release_bundle_id
                .as_deref()
                .is_some_and(|id| id != release.release_bundle_id().as_str())
            {
                return Err("the restored revision shipped another ReleaseBundle");
            }
            // `active_pointer` keeps no swap time; the set it points at only
            // bounds the evidence from below.
            Ok(ObservedRecord {
                digest: record_digest(&deployment).map_err(unrenderable)?,
                completed_at_ns: None,
                exists_since_ns: Some(deployment.created_at_ns),
            })
        }
        RollbackSourceKind::SupervisorLockRecord => {
            let record = lock::read_record(state_directory).map_err(|_| {
                "rollback SERVICE_RESTART_IF_REQUIRED names no supervisor of this state directory"
            })?;
            if source.reference != record.pid.to_string() {
                return Err("rollback SERVICE_RESTART_IF_REQUIRED names another supervisor");
            }
            // A restart *if required*: a supervisor that did not need to restart
            // booted before the drain, so its boot is not a step time.
            Ok(ObservedRecord {
                digest: record_digest(&record).map_err(unrenderable)?,
                completed_at_ns: None,
                exists_since_ns: Some(record.boot_unix_ns),
            })
        }
        RollbackSourceKind::ExecutionReconcileObservation => {
            let connection = open_state_database(
                &crate::deploy::execd_state_dir(state_directory).join("execution.sqlite"),
            )?;
            let row: (String, String, Option<String>, i64) = connection
                .query_row(
                    "SELECT account_id,instrument_id,order_id,opened_at_ns \
                     FROM execution_reconcile WHERE reconcile_id=?1",
                    [source.reference.as_str()],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .map_err(
                    |_| "rollback BROKER_RECONCILE names no broker read recorded on this host",
                )?;
            let observation = ReconcileObservationRecord {
                reconcile_id: source.reference.clone(),
                account_id: row.0,
                instrument_id: row.1,
                order_id: row.2,
                opened_at_ns: row.3,
            };
            // The step is the broker read recorded after the restore (FIX-1025
            // A12): what the broker said is the broker's truth and execd's to
            // follow, not a gate on the rollback — a finding or a divergence
            // left open no longer holds the restored platform NOT READY. A human
            // handoff that never reached the execution service still does.
            let runtime = open_state_database(&state_directory.join("runtime.sqlite"))?;
            let unhandled: i64 = runtime
                .query_row(
                    "SELECT count(*) FROM human_execution_handoffs WHERE enqueued = 0",
                    [],
                    |row| row.get(0),
                )
                .map_err(|_| "rollback BROKER_RECONCILE could not read the human handoffs")?;
            if unhandled != 0 {
                return Err(
                    "rollback BROKER_RECONCILE leaves a human handoff that was never applied",
                );
            }
            Ok(ObservedRecord {
                digest: record_digest(&observation).map_err(unrenderable)?,
                completed_at_ns: Some(observation.opened_at_ns),
                exists_since_ns: None,
            })
        }
        RollbackSourceKind::PublishedHealth => {
            if source.reference != SUPERVISOR_HEALTH {
                return Err("rollback READY names no supervisor health document");
            }
            let document = health::read(state_directory, SUPERVISOR_HEALTH).map_err(
                |_| "rollback READY names a health document this host has not published",
            )?;
            let identity = PublishedHealthIdentity {
                document: SUPERVISOR_HEALTH.to_string(),
                pid: document
                    .get("pid")
                    .and_then(serde_json::Value::as_u64)
                    .and_then(|pid| u32::try_from(pid).ok())
                    .ok_or("the published health document carries no supervisor identity")?,
                start_time_ns: document
                    .get("start_time_ns")
                    .and_then(serde_json::Value::as_i64)
                    .ok_or("the published health document carries no supervisor identity")?,
            };
            // The document has to be THIS directory's supervisor: `observed_at_ns` moves
            // with every publication, so the identity of the publisher is what a later
            // boot can still check.
            let owner = lock::read_record(state_directory)
                .map_err(|_| "rollback READY names no supervisor of this state directory")?;
            if owner.pid != identity.pid || owner.start_time_ns != identity.start_time_ns {
                return Err("the published health document is not this directory's supervisor");
            }
            // Whether that supervisor is serving *now* is a question for the
            // sample, not for load: see [`ready_now`].
            record_digest(&identity)
                .map(ObservedRecord::untimed)
                .map_err(unrenderable)
        }
    }
}

/// `READY`, asked of the published document at sample time (GPT-AUTO-CHECK
/// 0068 P0-3). The receipt's evidence proves *which* supervisor published it;
/// only the current document can say that supervisor is serving: phase
/// `SERVING`, no fault, no legacy daemon, autostart or incomplete scan, both
/// execution services named, published by this directory's owner and not older
/// than the staleness window it declares. Asked at every sample rather than at
/// load, because the supervisor is still `STARTING` while a service loads.
fn ready_now(state_directory: &Path, now_unix_ns: i64) -> std::result::Result<(), &'static str> {
    let document = health::read(state_directory, SUPERVISOR_HEALTH)
        .map_err(|_| "rollback READY: this host has not published supervisor health")?;
    let owner = lock::read_record(state_directory)
        .map_err(|_| "rollback READY names no supervisor of this state directory")?;
    let int = |key: &str| document.get(key).and_then(serde_json::Value::as_i64);
    if document.get("pid").and_then(serde_json::Value::as_u64) != Some(u64::from(owner.pid))
        || int("start_time_ns") != Some(owner.start_time_ns)
    {
        return Err("the published health document is not this directory's supervisor");
    }
    if document.get("phase").and_then(serde_json::Value::as_str) != Some("SERVING") {
        return Err("rollback READY: the supervisor is not serving");
    }
    if !document
        .get("fault")
        .is_some_and(serde_json::Value::is_null)
    {
        return Err("rollback READY: the supervisor reports a fault");
    }
    for flag in [
        "legacy_daemon_detected",
        "legacy_autostart_detected",
        "legacy_scan_incomplete",
    ] {
        if document.get(flag).and_then(serde_json::Value::as_bool) != Some(false) {
            return Err("rollback READY: the legacy scan is not clean");
        }
    }
    let services: Vec<&str> = document
        .get("services")
        .and_then(serde_json::Value::as_array)
        .map(|names| names.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    if !["STOCK_RUNTIME", "STOCK_EXECD"]
        .iter()
        .all(|name| services.contains(name))
    {
        return Err("rollback READY: the supervisor does not serve both execution services");
    }
    let (Some(observed), Some(stale_after_ms)) =
        (int("observed_at_ns"), int("health_stale_after_ms"))
    else {
        return Err("rollback READY: the published health document carries no freshness");
    };
    let age = now_unix_ns.saturating_sub(observed);
    if age < 0 || stale_after_ms <= 0 || age > stale_after_ms.saturating_mul(1_000_000) {
        return Err("rollback READY: the published health document is stale");
    }
    Ok(())
}

/// The running §3 clock of one receipt replay.
#[derive(Default)]
struct StepClock {
    /// The previous step's evidence time; evidence times rise strictly.
    produced_at_ns: i64,
    /// The latest completion time a durable record of an earlier step carries.
    completed_floor_ns: i64,
}

/// Why this step's evidence does not prove the step, or `None` when it does.
fn unproven_step(
    state_directory: &Path,
    release: &ReleaseBundle,
    binding: &RollbackBinding,
    step: RollbackStep,
    entry: &RollbackReceiptStep,
    clock: &mut StepClock,
) -> Option<&'static str> {
    let Ok(bytes) = fs::read(evidence_directory(state_directory).join(&entry.evidence_sha256))
    else {
        return Some("rollback receipt step names an evidence object this host does not hold");
    };
    if hex::encode(Sha256::digest(&bytes)) != entry.evidence_sha256 {
        return Some("rollback step evidence object is not the object its address names");
    }
    let Ok(evidence) = decode::<RollbackEvidence>(&bytes) else {
        return Some("rollback step evidence is not rollback_step_evidence.v1");
    };
    if evidence.schema != ROLLBACK_EVIDENCE_SCHEMA || evidence.step != entry.step {
        return Some("rollback step evidence is not this step of this procedure");
    }
    if evidence.previous_revision != binding.previous_revision
        || evidence.previous_release_bundle_id != binding.previous_release_bundle_id
        || evidence.superseded_release_bundle_id != binding.superseded_release_bundle_id
    {
        return Some("rollback step evidence belongs to another rollback");
    }
    // §3's order is a time order as well: a step cannot have been completed before the
    // step it depends on, and an object reused from an earlier attempt shows up here.
    if evidence.produced_at_ns <= clock.produced_at_ns {
        return Some("rollback step evidence is not later than the step before it");
    }
    clock.produced_at_ns = evidence.produced_at_ns;
    if evidence.source.kind != RollbackSourceKind::for_step(step) {
        return Some("rollback step evidence names the wrong kind of durable record");
    }
    if !is_sha256(&evidence.source.digest) {
        return Some("rollback step evidence carries no content-addressed source digest");
    }
    // The one step §3 already gave a precondition to keeps it: the artifact the receipt
    // checksums and the artifact the evidence names must be the same one.
    if step == RollbackStep::ArtifactChecksum
        && (entry.artifact.as_deref() != Some(evidence.source.reference.as_str())
            || entry.expected_sha256.as_deref() != Some(evidence.source.digest.as_str()))
    {
        return Some("rollback ARTIFACT_CHECKSUM receipt and evidence name different artifacts");
    }
    let observed = match observed_record(
        state_directory,
        release,
        binding.previous_revision,
        &evidence.source,
    ) {
        Ok(observed) if observed.digest == evidence.source.digest => observed,
        Ok(_) => return Some("rollback step evidence disagrees with the durable record it names"),
        Err(reason) => return Some(reason),
    };
    // The order is the records' own (GPT-AUTO-CHECK 0068 P0-1). Evidence
    // cannot be written before the record it names existed or completed, nor
    // before an earlier step's record says that step completed; and a step's
    // own completion cannot precede an earlier step's.
    if observed
        .completed_at_ns
        .or(observed.exists_since_ns)
        .is_some_and(|recorded| recorded > evidence.produced_at_ns)
    {
        return Some("rollback step evidence predates the durable record it names");
    }
    if evidence.produced_at_ns < clock.completed_floor_ns {
        return Some("rollback step evidence predates an earlier step's durable record");
    }
    if let Some(completed) = observed.completed_at_ns {
        if completed < clock.completed_floor_ns {
            return Some("rollback step records complete out of §3's order");
        }
        clock.completed_floor_ns = completed;
    }
    None
}

/// Why this rollback boot is unproven, or `None` when it is proven — or is not a rollback.
///
/// `IMP-95-100-RELEASE.md` §3 and `IN-0074`: a rollback is the seven-step procedure, not the
/// selection of an older artifact. `Deployment::verify_rollback` proves the selection; this
/// proves the procedure, by replaying the receipt through the frozen plan. Missing, partial,
/// duplicated, reordered, foreign-bundle and mismatched-digest receipts all refuse, each
/// through the rule `RollbackPlan` already owns.
///
/// Each step additionally has to produce a [`RollbackEvidence`] object that this host can
/// re-derive from the record the step left behind (`GPT-AUTO-CHECK-0059` P1). Before that,
/// six of the seven steps only had to carry 64 hex characters, so a self-consistent JSON
/// receipt could reach READY without any of those actions having happened.
fn unproven_rollback(
    state_directory: &Path,
    manifest: &DeploymentManifest,
    release: &ReleaseBundle,
) -> Option<&'static str> {
    let revision = manifest.rollback_from_revision?;
    let Some(reference) = &manifest.rollback_receipt else {
        return Some("rollback receipt is absent; the seven-step rollback procedure is unproven");
    };
    let Ok(bytes) = fs::read(&reference.path) else {
        return Some("rollback receipt could not be read");
    };
    if !is_sha256(&reference.sha256) || hex::encode(Sha256::digest(&bytes)) != reference.sha256 {
        return Some("rollback receipt is not the document this deployment addresses");
    }
    let Ok(receipt) = decode::<RollbackReceipt>(&bytes) else {
        return Some("rollback receipt is not host_rollback_receipt.v1");
    };
    if receipt.schema != ROLLBACK_RECEIPT_SCHEMA
        || receipt.previous_revision != revision
        || receipt.previous_release_bundle_id != release.release_bundle_id().as_str()
        || receipt.superseded_release_bundle_id.trim().is_empty()
        || receipt.superseded_release_bundle_id == receipt.previous_release_bundle_id
    {
        return Some("rollback receipt does not bind this deployment revision and ReleaseBundle");
    }
    let Ok(bundle) = ReleaseBundleId::new(receipt.previous_release_bundle_id.clone()) else {
        return Some("rollback receipt does not bind this deployment revision and ReleaseBundle");
    };
    let binding = RollbackBinding {
        previous_revision: revision,
        previous_release_bundle_id: receipt.previous_release_bundle_id.clone(),
        superseded_release_bundle_id: receipt.superseded_release_bundle_id.clone(),
    };
    let mut plan = RollbackPlan::new(DeploymentRevision::new(revision), bundle);
    let mut clock = StepClock::default();
    for entry in &receipt.steps {
        let Ok(step) = RollbackStep::from_code(&entry.step) else {
            return Some("rollback receipt names a step outside the frozen procedure");
        };
        if !is_sha256(&entry.evidence_sha256) {
            return Some("rollback receipt step carries no content-addressed evidence");
        }
        let action = match step {
            RollbackStep::NewRiskDrain => RollbackAction::NewRiskDrain,
            RollbackStep::CompatibilityReconcile => RollbackAction::CompatibilityReconcile,
            RollbackStep::ArtifactChecksum => match receipt_artifact(entry, release) {
                Some(evidence) => RollbackAction::ArtifactChecksum(evidence),
                None => {
                    return Some(
                        "rollback receipt does not checksum an artifact of the previous bundle",
                    );
                }
            },
            RollbackStep::ActivePointerSwap => RollbackAction::ActivePointerSwap,
            RollbackStep::ServiceRestartIfRequired => RollbackAction::ServiceRestartIfRequired,
            RollbackStep::BrokerReconcile => RollbackAction::BrokerReconcile,
            RollbackStep::Ready => RollbackAction::Ready,
        };
        // Each refusal keeps the plan's own reason: "this step is not next" and "this artifact
        // belongs to another bundle" are different failures for an operator to act on.
        match plan.complete(action) {
            Ok(_) => {}
            Err(ReleaseError::ForeignBundle { .. }) => {
                return Some("rollback receipt checksums an artifact of another ReleaseBundle");
            }
            Err(ReleaseError::ChecksumMismatch { .. }) => {
                return Some("rollback receipt artifact digests disagree");
            }
            Err(_) => {
                return Some("rollback receipt steps are missing, duplicated or out of §3's order");
            }
        }
        // Order is the plan's question and is answered first, so a duplicated or
        // reordered receipt keeps its own refusal. Whether the step *happened* is
        // this one's, and it is the half the receipt used to assert for free.
        if let Some(reason) =
            unproven_step(state_directory, release, &binding, step, entry, &mut clock)
        {
            return Some(reason);
        }
    }
    if !plan.is_ready() {
        return Some("rollback receipt does not complete §3's seven-step procedure");
    }
    None
}

/// Legacy `RuntimeStateStore` holdings under the authority root and under each mode partition.
/// A missing file is zero. An unreadable or malformed file is a refusal, never zero.
pub fn legacy_open_positions(authority_root: &Path) -> Result<u64> {
    let mut candidates = vec![authority_root.join(LEGACY_STATE)];
    if let Ok(entries) = fs::read_dir(authority_root) {
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                candidates.push(entry.path().join(LEGACY_STATE));
            }
        }
    }
    let mut open = 0_u64;
    for path in candidates {
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let state: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|_| HostError::Contract("legacy runtime_state.json is unparsable"))?;
        // Holdings and every in-flight order marker the legacy runner persists right
        // before a broker call: a marker with no position is exactly the order whose
        // fate nobody would own after a cutover.
        for field in [
            "positions",
            "open_buys",
            "pyramid_add_markers",
            "ladder_leg2_markers",
            "ladder_triggers",
        ] {
            match state.get(field) {
                None => {}
                Some(serde_json::Value::Object(map)) => open += map.len() as u64,
                Some(_) => {
                    return Err(HostError::Contract(
                        "legacy runtime_state.json holdings are not an object",
                    ));
                }
            }
        }
    }
    Ok(open)
}

/// True when any regular file directly inside `directory` contains the legacy root path, in
/// ASCII or UTF-16LE. A Windows shortcut stores its target path verbatim in one of the two.
/// Largest startup entry this inventory will read; a shortcut or launcher script is
/// kilobytes, and an unbounded read on the tick thread is the wrong place to find out.
pub const STARTUP_ENTRY_BOUND: u64 = 1 << 20;

pub fn directory_references(directory: &Path, legacy_root: &Path) -> Result<bool> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        // Only an absent startup folder carries nothing. One this account cannot read may
        // still hold a shortcut that runs at logon, so it is refused, never read as empty.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(HostError::Io(error)),
    };
    for entry in entries {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        if metadata.len() > STARTUP_ENTRY_BOUND {
            return Err(HostError::Contract(
                "startup entry exceeds the autostart inspection bound",
            ));
        }
        let bytes = fs::read(entry.path())?;
        if bytes_reference(&bytes, legacy_root) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// One spelling for both sides of the comparison: lowercase, backslashes, and no `\\?\`
/// extended prefix. `fs::canonicalize` returns the extended form on Windows while a shortcut
/// or a registry command stores the plain one, so without this the needle never matched.
fn comparable(value: &str) -> String {
    let lowered = value.to_lowercase().replace('/', "\\");
    lowered
        .replace("\\\\?\\unc\\", "\\\\")
        .replace("\\\\?\\", "")
}

fn bytes_reference(bytes: &[u8], legacy_root: &Path) -> bool {
    let needle = comparable(&legacy_root.to_string_lossy());
    if needle.is_empty() {
        return false;
    }
    if comparable(&String::from_utf8_lossy(bytes)).contains(&needle) {
        return true;
    }
    let wide: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    comparable(&String::from_utf16_lossy(&wide)).contains(&needle)
}

fn canonical(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

fn is_service_image(name: &str) -> bool {
    name.eq_ignore_ascii_case(RUNTIME_IMAGE)
        || name.eq_ignore_ascii_case(EXECD_IMAGE)
        || name.eq_ignore_ascii_case(LIVE_EXECD_IMAGE)
}

/// Whether `path` names this release's live execd image ([`LIVE_EXECD_IMAGE`]).
pub fn is_live_execd_image(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(LIVE_EXECD_IMAGE))
}

/// This release's installed image directory. Service processes are only counted as a trading
/// authority when they ARE these binaries: a different installation is a different deployment,
/// and two instances over one state directory are already refused by the exclusive directory
/// lock plus the SQLite writer lease, not by a host-wide image-name count.
fn installation_directory() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let directory = executable.parent()?;
    fs::canonicalize(directory).ok()
}

fn role_of(
    process: &ObservedProcess,
    legacy_root: Option<&Path>,
    installation: Option<&Path>,
) -> Option<AuthorityRole> {
    if is_service_image(&process.name) {
        let ours = match (&process.image, installation) {
            (Some(image), Some(installation)) => image.parent() == Some(installation),
            _ => false,
        };
        if !ours {
            return None;
        }
        return Some(if process.name.eq_ignore_ascii_case(RUNTIME_IMAGE) {
            AuthorityRole::Runtime
        } else if process.name.eq_ignore_ascii_case(LIVE_EXECD_IMAGE) {
            AuthorityRole::LiveExecd
        } else {
            AuthorityRole::Execd
        });
    }
    if !INTERPRETERS
        .iter()
        .any(|image| process.name.eq_ignore_ascii_case(image))
    {
        return None;
    }
    match (&process.image, legacy_root) {
        // An interpreter inside the deployment being replaced is a legacy candidate. There is
        // no allow list: a read-only poller of that deployment must be stopped for cutover too.
        (Some(image), Some(root)) if image.starts_with(root) => Some(AuthorityRole::LegacyTrading),
        // Exited since the snapshot: neither readable nor running, so it does not count.
        (None, _) if process.gone => None,
        // An unreadable interpreter cannot be ruled out, so it counts.
        (None, _) => Some(AuthorityRole::LegacyTrading),
        _ => None,
    }
}

/// The legacy runner's record of itself (`active_runtime.json`): its pid and, from
/// `active_runtime.v2` on, `process_started_at_utc` — the OS creation time of that process as
/// `psutil.Process(pid).create_time()` read it (`stockbot/shared/utils/process_probe.py`),
/// printed by `datetime.isoformat()` with microseconds.
struct LegacyManifest {
    pid: u32,
    /// The recorded creation time, Unix nanoseconds; `None` when the record has none or it does
    /// not parse as RFC 3339.
    started_at_ns: Option<i64>,
}

/// How far the recorded creation time may sit from the one the OS reports for the same process:
/// the record is a float of seconds printed with microseconds, so the two differ by about a
/// microsecond. A reused pid belongs to a process created after the recorded one exited.
const MANIFEST_START_TOLERANCE_NS: u64 = 1_000_000;

impl LegacyManifest {
    /// Whether the live process at the recorded pid may still be the recorded runner. Only a
    /// readable creation time that differs from a recorded one rules it out (the supervisor's
    /// own pid-reuse rule, `supervisor::os` "pid **and** start time"); an exit since the
    /// snapshot does too. Anything unreadable keeps it counted.
    fn may_be(&self, identity: std::io::Result<os::Identity>) -> bool {
        let Some(recorded) = self.started_at_ns else {
            return true;
        };
        match identity {
            Ok(os::Identity::Alive { start_time_ns }) => {
                start_time_ns.abs_diff(recorded) <= MANIFEST_START_TOLERANCE_NS
            }
            Ok(os::Identity::Gone) => false,
            Ok(os::Identity::Opaque) | Err(_) => true,
        }
    }
}

fn legacy_manifest(authority_root: &Path) -> Result<Option<LegacyManifest>> {
    let bytes = match fs::read(authority_root.join(LEGACY_MANIFEST)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    #[derive(Deserialize)]
    struct Manifest {
        pid: i64,
        // Any JSON value: a record whose time is missing, null or not a string still names its
        // pid, which then counts as it did before the time was read.
        #[serde(default)]
        process_started_at_utc: Option<serde_json::Value>,
    }
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|_| HostError::Contract("legacy active_runtime.json is unparsable"))?;
    let Some(pid) = u32::try_from(manifest.pid).ok().filter(|pid| *pid != 0) else {
        return Ok(None);
    };
    let started_at_ns = manifest
        .process_started_at_utc
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .and_then(|text| chrono::DateTime::parse_from_rfc3339(text).ok())
        .and_then(|at| at.timestamp_nanos_opt());
    Ok(Some(LegacyManifest { pid, started_at_ns }))
}

/// The Toss live credential keys (`stock_broker_toss::config::KEY_CLIENT_ID` /
/// `KEY_CLIENT_SECRET`, spelled here because that crate is linked only under the
/// `toss-live` feature): they belong in the `[[live]]` env file the live execd reads by
/// its declared path (`live_config`), never in any process environment (8th audit part B,
/// LOW).
const TOSS_CREDENTIAL_KEYS: [&str; 2] = ["TOSS_CLIENT_ID", "TOSS_CLIENT_SECRET"];

fn this_process_has_broker_credentials() -> bool {
    carries_broker_credentials(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// Whether any broker credential variable is `present` (non-empty) — the rule of
/// [`this_process_has_broker_credentials`] over a reader of its own.
fn carries_broker_credentials(present: impl Fn(&str) -> bool) -> bool {
    // Value-free: only the presence of a credential variable in THIS process is read. The
    // paper keys (`stock_broker_kis::config::ALLOWED_KEYS`, `KIS_PAPER_*`) belong in the one
    // env file execd reads by its declared path — never in any process environment — and
    // so do the Toss live keys ([`TOSS_CREDENTIAL_KEYS`]).
    [
        "KIS_APP_KEY",
        "KIS_APP_SECRET",
        "KIS_QUOTE_APP_KEY",
        "KIS_QUOTE_APP_SECRET",
    ]
    .iter()
    .chain(stock_broker_kis::config::ALLOWED_KEYS.iter())
    .chain(TOSS_CREDENTIAL_KEYS.iter())
    .any(|name| present(name))
}

struct ObservedProcess {
    pid: u32,
    name: String,
    image: Option<PathBuf>,
    /// The PID no longer named a process when its image was queried: it exited between
    /// the snapshot and the query, so it is nothing this inventory can count.
    gone: bool,
}

#[cfg(not(windows))]
fn snapshot_processes() -> Result<Vec<ObservedProcess>> {
    Err(HostError::Contract(
        "cutover process inventory requires Windows",
    ))
}

#[cfg(not(windows))]
fn startup_directories() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(not(windows))]
fn registry_autostart_references(_legacy_root: &Path) -> Result<bool> {
    Err(HostError::Contract(
        "cutover autostart inventory requires Windows",
    ))
}

#[cfg(not(windows))]
fn available_disk_bytes(_directory: &Path) -> Option<u64> {
    None
}

#[cfg(windows)]
fn wide(value: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    let mut encoded: Vec<u16> = value.as_os_str().encode_wide().collect();
    encoded.push(0);
    encoded
}

#[cfg(windows)]
fn available_disk_bytes(directory: &Path) -> Option<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path = wide(directory);
    if path.iter().rev().skip(1).any(|unit| *unit == 0) {
        return None;
    }
    let mut free = 0_u64;
    // SAFETY: `path` is NUL-terminated and outlives the call; `free` is a valid out pointer.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(windows)]
fn startup_directories() -> Vec<PathBuf> {
    ["APPDATA", "ProgramData"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|root| PathBuf::from(root).join("Microsoft/Windows/Start Menu/Programs/Startup"))
        .collect()
}

#[cfg(windows)]
fn snapshot_processes() -> Result<Vec<ObservedProcess>> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };

    // SAFETY: a process-only snapshot of the whole session; no pointer is retained.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
        return Err(HostError::Contract("process inventory snapshot refused"));
    }
    let mut entry = PROCESSENTRY32W {
        dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>())
            .map_err(|_| HostError::Contract("process entry size overflow"))?,
        ..Default::default()
    };
    let mut observed = Vec::new();
    // SAFETY: `entry` is a live, correctly sized PROCESSENTRY32W for the whole walk.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) } != 0;
    while more {
        let length = entry
            .szExeFile
            .iter()
            .position(|unit| *unit == 0)
            .unwrap_or(entry.szExeFile.len());
        let name = String::from_utf16_lossy(&entry.szExeFile[..length]);
        let mut image = image_path(entry.th32ProcessID);
        let mut gone = image.is_none() && process_gone(entry.th32ProcessID);
        // An interpreter that is exiting sits for a few milliseconds where its
        // image can no longer be queried but the PID is not yet released. That
        // window is an exit, not a refusal to be inspected, so it is re-asked a
        // bounded number of times before it is allowed to count as a legacy
        // daemon. A process that stays unreadable and alive still counts.
        if image.is_none() && !gone && INTERPRETERS.iter().any(|i| name.eq_ignore_ascii_case(i)) {
            for _ in 0..EXIT_RACE_REQUERIES {
                std::thread::sleep(EXIT_RACE_PAUSE);
                image = image_path(entry.th32ProcessID);
                gone = image.is_none() && process_gone(entry.th32ProcessID);
                if image.is_some() || gone {
                    break;
                }
            }
        }
        observed.push(ObservedProcess {
            pid: entry.th32ProcessID,
            name,
            image,
            gone,
        });
        // SAFETY: same live entry; the snapshot handle is still open.
        more = unsafe { Process32NextW(snapshot, &mut entry) } != 0;
    }
    // SAFETY: the snapshot handle was created above and is not used afterwards.
    unsafe { CloseHandle(snapshot) };
    if observed.is_empty() {
        return Err(HostError::Contract("process inventory came back empty"));
    }
    Ok(observed)
}

/// How many times an unreadable, still-present interpreter is re-asked before it counts.
const EXIT_RACE_REQUERIES: u32 = 3;
/// Pause between those re-queries; three of them cover a process teardown, not a hang.
const EXIT_RACE_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);

/// True only when the OS says the PID names no process at all (ERROR_INVALID_PARAMETER).
/// Access denied means it exists and stays counted; any other answer also stays counted.
#[cfg(windows)]
fn process_gone(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GetLastError};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    if pid == 0 {
        return false;
    }
    // SAFETY: a query-only handle for one PID; a null handle carries the reason in GetLastError.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        // SAFETY: reads the calling thread's last-error value.
        return unsafe { GetLastError() } == ERROR_INVALID_PARAMETER;
    }
    // SAFETY: the handle came from OpenProcess above and is not used afterwards.
    unsafe { CloseHandle(process) };
    false
}

#[cfg(windows)]
fn image_path(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };

    if pid == 0 {
        return None;
    }
    // SAFETY: a query-only handle for one PID; failure is reported as a null handle.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return None;
    }
    let mut buffer = [0_u16; 32_768];
    let mut length = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `buffer`/`length` describe the same live buffer for the duration of the call.
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length) };
    // SAFETY: the handle came from OpenProcess above and is not used afterwards.
    unsafe { CloseHandle(process) };
    if ok == 0 {
        return None;
    }
    let length = usize::try_from(length).ok()?.min(buffer.len());
    let path = PathBuf::from(String::from_utf16_lossy(&buffer[..length]));
    fs::canonicalize(&path).ok().or(Some(path))
}

#[cfg(windows)]
fn registry_autostart_references(legacy_root: &Path) -> Result<bool> {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumValueW,
        RegOpenKeyExW,
    };

    const RUN_KEYS: [&str; 2] = [
        "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        "Software\\Microsoft\\Windows\\CurrentVersion\\RunOnce",
    ];
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        for subkey in RUN_KEYS {
            let path = wide(Path::new(subkey));
            let mut key: HKEY = std::ptr::null_mut();
            // SAFETY: `path` is NUL-terminated; `key` is a valid out pointer.
            let opened = unsafe { RegOpenKeyExW(hive, path.as_ptr(), 0, KEY_READ, &mut key) };
            if opened == ERROR_FILE_NOT_FOUND {
                continue;
            }
            if opened != ERROR_SUCCESS {
                // Run/RunOnce are world-readable; an unreadable one is refused, not read as empty.
                return Err(HostError::Contract(
                    "autostart registry hive is not readable",
                ));
            }
            let mut index = 0_u32;
            loop {
                let mut name = [0_u16; 16_384];
                let mut name_length = u32::try_from(name.len())
                    .map_err(|_| HostError::Contract("registry name buffer overflow"))?;
                let mut data = [0_u8; 8_192];
                let mut data_length = u32::try_from(data.len())
                    .map_err(|_| HostError::Contract("registry data buffer overflow"))?;
                // SAFETY: every pointer refers to a live local buffer with its own length.
                let status = unsafe {
                    RegEnumValueW(
                        key,
                        index,
                        name.as_mut_ptr(),
                        &mut name_length,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                        data.as_mut_ptr(),
                        &mut data_length,
                    )
                };
                if status == ERROR_MORE_DATA {
                    // A truncated value cannot be judged; refusing beats matching half of it.
                    // SAFETY: `key` came from RegOpenKeyExW above.
                    unsafe { RegCloseKey(key) };
                    return Err(HostError::Contract(
                        "autostart registry value exceeds the inspection bound",
                    ));
                }
                // Only "there are no more values" ends a clean walk. Any other
                // status is the enumeration failing part way through, which would
                // otherwise be indistinguishable from a hive that carried nothing.
                if status == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if status != ERROR_SUCCESS {
                    // SAFETY: `key` came from RegOpenKeyExW above.
                    unsafe { RegCloseKey(key) };
                    return Err(HostError::Contract(
                        "autostart registry enumeration failed before it ended",
                    ));
                }
                let read = usize::try_from(data_length).unwrap_or(0).min(data.len());
                if bytes_reference(&data[..read], legacy_root) {
                    // SAFETY: `key` came from RegOpenKeyExW above.
                    unsafe { RegCloseKey(key) };
                    return Ok(true);
                }
                index += 1;
            }
            // SAFETY: `key` came from RegOpenKeyExW above and is not used afterwards.
            unsafe { RegCloseKey(key) };
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::{TOSS_CREDENTIAL_KEYS, carries_broker_credentials};

    /// 8th audit part B (LOW): a Toss live credential in a process's environment counts as a
    /// broker credential the process carries, as a KIS one does — the Toss keys belong in the
    /// `[[live]]` env file alone.
    #[test]
    fn a_toss_credential_in_the_environment_is_a_broker_credential() {
        for key in TOSS_CREDENTIAL_KEYS {
            assert!(carries_broker_credentials(|name| name == key), "{key}");
        }
        assert!(carries_broker_credentials(|name| name == "KIS_APP_KEY"));
        assert!(carries_broker_credentials(
            |name| name == "KIS_PAPER_APP_KEY"
        ));
        assert!(!carries_broker_credentials(
            |name| name == "TOSS_UNRELATED_SETTING"
        ));
        assert!(!carries_broker_credentials(|_| false));
    }

    /// T2.2 item 7: the spelled keys are the Toss crate's own (`config::KEY_CLIENT_ID` /
    /// `KEY_CLIENT_SECRET`) — pinned wherever that crate is linked (`toss-live`); without the
    /// feature it is not a dependency, so the literals cannot name its constants.
    #[cfg(feature = "toss-live")]
    #[test]
    fn the_spelled_toss_keys_are_the_toss_crates_own() {
        assert_eq!(
            TOSS_CREDENTIAL_KEYS,
            [
                stock_broker_toss::config::KEY_CLIENT_ID,
                stock_broker_toss::config::KEY_CLIENT_SECRET,
            ]
        );
    }
}
