//! Published health: what `stockctl health` reads and what an operator or a
//! later acceptance runner can diff.
//!
//! The child snapshot is republished **verbatim**. `HostService::snapshot()` is
//! the service's own statement about itself; a supervisor that re-derived
//! `lifecycle_state` or dropped fields it did not recognise would become a
//! second, disagreeing authority. Everything the supervisor knows and the child
//! cannot — its pid, when it started, when it was last heard from, how many
//! times it was restarted, whether a retired daemon is on the machine — goes in
//! a sibling `supervisor` object.
//!
//! Absence is never health. A child that has published nothing has
//! `snapshot: null` and `stockctl health` prints `MISSING`.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use stock_runtime::lifecycle::ServiceKind;

use super::legacy::LegacyScan;

/// Whether a child's own published state is one in which it serves, for
/// `stockctl health` (GPT-AUTO-CHECK A-0070/B-0072).
///
/// Green only when the child is actually serving:
///
/// * runtime and execd: `STARTING`, `RECOVERING` or `READY` **and** the
///   execution link up — never `DEGRADED` (a condition was lost), `DRAINING`
///   or `STOPPED` (it is leaving);
/// * the read model: `STARTING`, its steady state because §8 declares no
///   readiness conditions for it, or `READY` only if its snapshot says
///   readiness is declared — never `RECOVERING`, `DEGRADED`, `DRAINING` or
///   `STOPPED`;
/// * the collector: lifecycle `STARTING` (it declares no readiness either)
///   and a `collector_state` in [`COLLECTOR_SERVING_STATES`];
/// * the Toss account reader: lifecycle `STARTING` and a `broker_state` in
///   [`BROKER_VIEW_SERVING_STATES`] (its last sync committed);
/// * the live execd: as execd — `STARTING`, `RECOVERING` or `READY` and its
///   link to the runtime's live pipe up.
///
/// `snapshot` is the child's own document, unmodified.
pub fn child_serving(child: Child, snapshot: &serde_json::Value) -> bool {
    use stock_runtime::lifecycle::ServiceState;
    let Some(state) = snapshot
        .get("lifecycle_state")
        .and_then(serde_json::Value::as_str)
        .and_then(|code| ServiceState::from_code(code).ok())
    else {
        return false;
    };
    match child {
        Child::Service(kind) if owns_execution_state(kind) => {
            matches!(
                state,
                ServiceState::Starting | ServiceState::Recovering | ServiceState::Ready
            ) && snapshot.get("execution_connected") == Some(&serde_json::Value::Bool(true))
        }
        Child::Service(_) => match state {
            ServiceState::Starting => true,
            ServiceState::Ready => {
                snapshot.get("readiness_declared") == Some(&serde_json::Value::Bool(true))
            }
            _ => false,
        },
        Child::Collector => {
            state == ServiceState::Starting
                && snapshot
                    .get("collector_state")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|code| COLLECTOR_SERVING_STATES.contains(&code))
        }
        Child::BrokerView => {
            state == ServiceState::Starting
                && snapshot
                    .get("broker_state")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|code| BROKER_VIEW_SERVING_STATES.contains(&code))
        }
        Child::LiveExecd => {
            matches!(
                state,
                ServiceState::Starting | ServiceState::Recovering | ServiceState::Ready
            ) && snapshot.get("execution_connected") == Some(&serde_json::Value::Bool(true))
        }
    }
}

/// Where the supervisor is in its own lifecycle.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Phase {
    /// Bringing the services up in dependency order.
    Starting,
    /// Every service started and each boot gate was met.
    Serving,
    /// The runtime is draining on its own audited decision, and execd was told
    /// to drain with it.
    Draining,
    /// The runtime has stopped; the supervisor exits when the others have gone.
    Stopping,
    /// Everything stopped cleanly.
    Stopped,
    /// The supervisor gave up. Exit code is non-zero.
    Failed,
}

impl Phase {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            Phase::Starting => "STARTING",
            Phase::Serving => "SERVING",
            Phase::Draining => "DRAINING",
            Phase::Stopping => "STOPPING",
            Phase::Stopped => "STOPPED",
            Phase::Failed => "FAILED",
        }
    }
}

/// What the supervisor knows about one child.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ChildMeta {
    /// Supervisor process id.
    pub supervisor_pid: u32,
    /// Child process id, last known. Retained after an exit so the record the
    /// orphan reaper judges keeps naming the same process.
    pub pid: Option<u32>,
    /// Child process creation time, Unix nanoseconds.
    pub start_time_ns: Option<i64>,
    /// When the supervisor started it, Unix nanoseconds.
    pub started_at_ns: Option<i64>,
    /// When the last snapshot arrived, Unix nanoseconds.
    pub last_snapshot_ns: Option<i64>,
    /// When this document was written, Unix nanoseconds.
    pub observed_at_ns: i64,
    /// Whether the child process is running now.
    pub running: bool,
    /// How many times the supervisor restarted it since its restart budget
    /// was last given back (`restart_reset_after_ms`).
    pub restarts: u32,
    /// How many times the supervisor restarted it since the supervisor
    /// booted; never reset. `None` in a document an older supervisor wrote —
    /// absent, never read as zero (OPS-15 restarts).
    #[serde(default)]
    pub restarts_total: Option<u64>,
    /// Whether the last snapshot is older than `health_stale_after_ms`.
    pub health_stale: bool,
    /// Whether a `DRAINING` or `STOPPED` snapshot was ever observed.
    pub drain_observed: bool,
    /// Lines the child printed that were not health snapshots. Published rather
    /// than counted in silence: a rising count means the supervisor and the
    /// service disagree about what stdout carries.
    pub unrecognised_output: u64,
    /// Process exit code, once it has exited.
    pub exit_code: Option<i32>,
    /// Why the supervisor considers this child failed.
    pub fault: Option<String>,
    /// A child the supervisor adopted rather than spawned (the live execd, and
    /// execd under `[execd_task]`, `supervisor::adopt`); absent for every other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adopted: Option<AdoptedMeta>,
}

/// What the supervisor knows of a child it adopted (`supervisor::adopt`): it
/// started the child's task, not the process.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AdoptedMeta {
    /// The scheduled task that starts it.
    pub task: String,
    /// Its control pipe is connected now.
    pub control_connected: bool,
    /// Age of its own status file, ms; `None` when it cannot be read.
    pub status_file_age_ms: Option<i64>,
}

/// `<state-dir>/health/<service>.json`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ChildHealth {
    /// Service contract string, e.g. `STOCK_RUNTIME`.
    pub service: String,
    /// Supervisor-owned metadata.
    pub supervisor: ChildMeta,
    /// The child's own last snapshot, unmodified. `null` means never heard from.
    pub snapshot: Option<serde_json::Value>,
}

/// `<state-dir>/health/stockctl.json`.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SupervisorHealth {
    /// Supervisor process id.
    pub pid: u32,
    /// Supervisor process creation time, Unix nanoseconds.
    pub start_time_ns: i64,
    /// When the supervisor booted, Unix nanoseconds.
    pub started_at_ns: i64,
    /// When this document was written, Unix nanoseconds.
    pub observed_at_ns: i64,
    /// Supervisor phase.
    pub phase: Phase,
    /// State directory it owns.
    pub state_dir: PathBuf,
    /// Staleness budget `stockctl health` must apply to every document.
    pub health_stale_after_ms: u64,
    /// A retired Python trading daemon is running. FAIL.
    pub legacy_daemon_detected: bool,
    /// An autostart entry would bring one back. FAIL.
    pub legacy_autostart_detected: bool,
    /// An interpreter refused inspection or an autostart store could not be
    /// enumerated, so the scan cannot say a retired daemon is absent. Unknown
    /// is not green: `stockctl health` refuses while this is true.
    pub legacy_scan_incomplete: bool,
    /// The scan itself, including the reasons it was incomplete.
    pub legacy: LegacyScan,
    /// Services this supervisor manages, in start order.
    pub services: Vec<String>,
    /// Why the supervisor failed, when it did.
    pub fault: Option<String>,
    /// OPS-15 orphans: children a previous supervisor of this state directory
    /// left that are still the recorded process and that the boot reaper's
    /// own rule judges REAP (lease expired, parent gone, owned), as of the
    /// last health-cadence scan; nothing is signalled to take it. `None` when
    /// one of them could not be judged — and in a document an older
    /// supervisor wrote: absent, never read as zero.
    #[serde(default)]
    pub orphan_count: Option<u64>,
    /// The leftovers behind `orphan_count` that are orphans or could not be
    /// judged, one line each (`pid <n> (<service>): ORPHAN`).
    #[serde(default)]
    pub orphans: Vec<String>,
    /// Children that are down, out of restart budget or carrying a fault while
    /// the platform serves (FIX-1025 F3): the phase stays `SERVING` when only a
    /// child that owns no execution state is lost, so without this the
    /// overview said nothing of a collector that was down all weekend. Empty
    /// outside `SERVING`. `None` in a document an older supervisor wrote —
    /// absent, never read as "none degraded".
    #[serde(default)]
    pub degraded_children: Option<Vec<ChildFault>>,
}

/// One entry of [`SupervisorHealth::degraded_children`].
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ChildFault {
    /// Service contract string, e.g. `STOCK_STREAM`.
    pub service: String,
    /// Whether it is up now (a fault recorded on a running child).
    pub running: bool,
    /// Whether its restart budget is spent; a child that owns no execution
    /// state is re-armed `restart_rest_ms` after `exhausted_at_ns`.
    pub exhausted: bool,
    /// When the budget was spent, Unix nanoseconds.
    pub exhausted_at_ns: Option<i64>,
    /// Restarts since its budget was last given back.
    pub restarts: u32,
    /// Its last exit code, once it exited.
    pub exit_code: Option<i32>,
    /// Why the supervisor considers it failed.
    pub fault: Option<String>,
}

/// `<state-dir>/health`.
pub fn directory(state_dir: &Path) -> PathBuf {
    state_dir.join("health")
}

/// Whether this service owns durable execution state and the transport that
/// carries it.
///
/// The read model owns neither: no database, no writer lease and no pipe
/// (`IMP-60` §1, `local.rs::surface`). Every judgement about that machinery —
/// the boot handshake gate, pending work at shutdown, the `execution_connected`
/// column of `stockctl health` — asks this first, so the absence of a transport
/// is never read as a transport that failed. One spelling, because two would
/// drift.
pub const fn owns_execution_state(kind: ServiceKind) -> bool {
    match kind {
        ServiceKind::Runtime | ServiceKind::Execd => true,
        ServiceKind::Surface => false,
    }
}

/// File name a service publishes under.
pub const fn file_name(kind: ServiceKind) -> &'static str {
    match kind {
        ServiceKind::Runtime => "stock-runtime.json",
        ServiceKind::Execd => "stock-execd.json",
        ServiceKind::Surface => "stock-surface.json",
    }
}

/// Contract string of the market-data collector (`stock-stream.exe`).
pub const COLLECTOR_CODE: &str = "STOCK_STREAM";

/// File the collector's health is published under.
pub const COLLECTOR_FILE: &str = "stock-stream.json";

/// Contract string of the Toss account reader (`stock-broker-view.exe`).
pub const BROKER_VIEW_CODE: &str = "STOCK_BROKER_VIEW";

/// File the Toss account reader's health is published under.
pub const BROKER_VIEW_FILE: &str = "stock-broker-view.json";

/// Contract string of the live accounts' execd (`stock-execd-live.exe`).
pub const LIVE_EXECD_CODE: &str = "STOCK_EXECD_LIVE";

/// File the live execd's health is published under.
pub const LIVE_EXECD_FILE: &str = "stock-execd-live.json";

/// Toss account reader states that mean it is doing its job: the last sync
/// committed. `PENDING` (no cycle yet), `SYNC_FAILED`, `CREDENTIALS_REFUSED`
/// and `STORE_UNAVAILABLE` are a reader that is up and not delivering.
pub const BROKER_VIEW_SERVING_STATES: [&str; 1] = ["SYNCED"];

/// One child the supervisor starts: one of the three `IMP-60` §1 services, or
/// the market-data collector.
///
/// The collector is not a §1 service. It holds no database, no writer lease,
/// no execution transport and no broker credential that can order
/// (`stock-stream` reads the account-less `KIS_QUOTE_*` namespace); it writes
/// the lake the runtime and execd read. So it is not a
/// [`ServiceKind`] — that enum is the lease and readiness identity of §1 and
/// the collector has neither — and the supervisor parents it the way it
/// parents the read model: started last, stopped first, never the reason the
/// core goes down.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Child {
    /// A §1 service.
    Service(ServiceKind),
    /// `stock-stream.exe`, the HOT websocket collector.
    Collector,
    /// `stock-broker-view.exe`, the Toss account reader: GET-only, its own
    /// SQLite store, no execution state and no order capability — parented
    /// exactly like the collector.
    BrokerView,
    /// `stock-execd-live.exe` (`--execd-role live`), the live accounts' execd:
    /// execution state of its own in its own state directory, parented like
    /// execd. Not a §1 [`ServiceKind`] of its own — it is an execd — so its
    /// reaper record is the collector's shape.
    LiveExecd,
}

impl Child {
    /// Contract string, e.g. `STOCK_RUNTIME` or `STOCK_STREAM`.
    pub const fn code(self) -> &'static str {
        match self {
            Child::Service(kind) => kind.code(),
            Child::Collector => COLLECTOR_CODE,
            Child::BrokerView => BROKER_VIEW_CODE,
            Child::LiveExecd => LIVE_EXECD_CODE,
        }
    }

    /// File the child's health is published under.
    pub const fn file_name(self) -> &'static str {
        match self {
            Child::Service(kind) => file_name(kind),
            Child::Collector => COLLECTOR_FILE,
            Child::BrokerView => BROKER_VIEW_FILE,
            Child::LiveExecd => LIVE_EXECD_FILE,
        }
    }

    /// [`owns_execution_state`]; the collector and the account reader own none.
    pub const fn owns_execution_state(self) -> bool {
        match self {
            Child::Service(kind) => owns_execution_state(kind),
            Child::Collector | Child::BrokerView => false,
            Child::LiveExecd => true,
        }
    }

    /// The §1 service, when this child is one.
    pub const fn service(self) -> Option<ServiceKind> {
        match self {
            Child::Service(kind) => Some(kind),
            Child::Collector | Child::BrokerView | Child::LiveExecd => None,
        }
    }
}

/// Collector states that mean it is doing its job: idle between its markets'
/// sessions, or streaming inside one with a live feed. Everything else it
/// publishes (`CONNECTING`, `FEED_STALE`, `CALENDAR_UNKNOWN`, …) is a
/// collector that is up and not delivering.
pub const COLLECTOR_SERVING_STATES: [&str; 2] = ["IDLE", "STREAMING"];

/// Writes `bytes` to `<health>/<name>` with a temp file and a rename.
///
/// A reader that opens the file between two publications sees the previous
/// complete document, never a half-written one.
///
/// # Errors
///
/// The OS error from creating, writing, syncing or renaming.
pub fn publish(state_dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let directory = directory(state_dir);
    std::fs::create_dir_all(&directory)?;
    let staging = directory.join(format!(".{name}.tmp-{}", std::process::id()));
    {
        let mut file = std::fs::File::create(&staging)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&staging, directory.join(name))
}

/// Reads a published document.
///
/// # Errors
///
/// The OS error, including [`io::ErrorKind::NotFound`] when the supervisor has
/// never published. Callers must report that as MISSING, not as healthy.
pub fn read(state_dir: &Path, name: &str) -> io::Result<serde_json::Value> {
    let bytes = std::fs::read(directory(state_dir).join(name))?;
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}
