//! Deployment step: OS measurement, the Python->Rust cutover gate and the host observation.
//!
//! Nothing here is inferred from a checklist or a PID's mere existence. Processes come from a
//! ToolHelp snapshot plus `QueryFullProcessImageName`; autostart comes from the Start Menu
//! Startup folders and the Run/RunOnce registry values; the legacy holdings count comes from
//! the legacy `RuntimeStateStore` file itself. Command lines are never read: they can carry
//! credentials and need debug rights, so a legacy interpreter is identified by the deployment
//! tree its image lives in and by the PID the legacy runner recorded for itself.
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
//! Every enumeration here refuses rather than reads short: a Startup folder that cannot be
//! listed, a registry hive that cannot be opened, a value that does not fit the inspection
//! bound and an enumeration that ends with anything other than "no more items" are all
//! errors, because an autostart entry that was never read is not an autostart entry that is
//! absent.
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use stock_runtime::error::ReleaseError;
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::promotion::ReleaseBundleId;
use stock_runtime::release::verification::decode;
use stock_runtime::release::{
    ArtifactEvidence, ArtifactName, DeploymentRevision, ReleaseBundle, ReleaseBundleDraft,
    RollbackAction, RollbackPlan, RollbackStep,
};

use crate::safety::{
    self, AuthorityProcess, AuthorityRole, ColdBootInventory, Compatibility, CredentialOwnership,
    HostObservation,
};
use crate::service::{HostError, Result};
use crate::supervisor::{config, legacy};

/// This release's service images. A process running one of them is a Rust authority, never a
/// legacy candidate, even when the binary lives inside the legacy deployment tree.
pub const RUNTIME_IMAGE: &str = "stock-runtime.exe";
pub const EXECD_IMAGE: &str = "stock-execd.exe";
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
        let rollback_fault = unproven_rollback(&manifest, &release);
        Ok(Self {
            manifest,
            release,
            authority_root: authority_root.to_path_buf(),
            state_directory: state_directory.to_path_buf(),
            kind,
            rollback_fault,
        })
    }

    pub fn max_age_ns(&self) -> i64 {
        self.manifest.observation_max_age_ns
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
    /// a runtime that actually carries broker credentials is a violation regardless of a file.
    fn credentials(&self) -> Result<CredentialOwnership> {
        let mut credentials = self.manifest.credentials.clone();
        if self.kind == ServiceKind::Runtime && this_process_has_broker_credentials() {
            credentials.runtime_has_broker_credentials = true;
        }
        credentials.verify()?;
        Ok(credentials)
    }

    fn inventory(&self, now_unix_ns: i64) -> Result<ColdBootInventory> {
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
        if let Some(pid) = legacy_manifest_pid(&self.authority_root)? {
            let alive = processes.iter().find(|process| process.pid == pid);
            // A recorded runner whose PID is alive and is not one of OUR images counts, PID
            // reuse included: a reused PID cannot prove the old runner died.
            if let Some(process) = alive
                && !is_service_image(&process.name)
                && seen.insert(pid)
            {
                roles.push(AuthorityProcess {
                    pid,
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
    /// Digest of what this step left behind (drain record, swap log, reconcile report).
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

/// Why this rollback boot is unproven, or `None` when it is proven — or is not a rollback.
///
/// `IMP-95-100-RELEASE.md` §3 and `IN-0074`: a rollback is the seven-step procedure, not the
/// selection of an older artifact. `Deployment::verify_rollback` proves the selection; this
/// proves the procedure, by replaying the receipt through the frozen plan. Missing, partial,
/// duplicated, reordered, foreign-bundle and mismatched-digest receipts all refuse, each
/// through the rule `RollbackPlan` already owns.
fn unproven_rollback(
    manifest: &DeploymentManifest,
    release: &ReleaseBundle,
) -> Option<&'static str> {
    use sha2::{Digest, Sha256};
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
    let mut plan = RollbackPlan::new(DeploymentRevision::new(revision), bundle);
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
    name.eq_ignore_ascii_case(RUNTIME_IMAGE) || name.eq_ignore_ascii_case(EXECD_IMAGE)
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

fn legacy_manifest_pid(authority_root: &Path) -> Result<Option<u32>> {
    let bytes = match fs::read(authority_root.join(LEGACY_MANIFEST)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    #[derive(Deserialize)]
    struct Manifest {
        pid: i64,
    }
    let manifest: Manifest = serde_json::from_slice(&bytes)
        .map_err(|_| HostError::Contract("legacy active_runtime.json is unparsable"))?;
    Ok(u32::try_from(manifest.pid).ok().filter(|pid| *pid != 0))
}

fn this_process_has_broker_credentials() -> bool {
    // Value-free: only the presence of a credential variable in THIS process is read.
    [
        "KIS_APP_KEY",
        "KIS_APP_SECRET",
        "KIS_QUOTE_APP_KEY",
        "KIS_QUOTE_APP_SECRET",
    ]
    .iter()
    .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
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
        let image = image_path(entry.th32ProcessID);
        let gone = image.is_none() && process_gone(entry.th32ProcessID);
        observed.push(ObservedProcess {
            pid: entry.th32ProcessID,
            name: String::from_utf16_lossy(&entry.szExeFile[..length]),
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
