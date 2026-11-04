//! Thin process boundary: clock, stdin/Ctrl-C, local named pipes, and — with
//! `--shadow-config` — one bounded step per loop of the Shadow runner
//! (runtime) or the Shadow venue's driver (execd), both built by
//! `crate::shadow_config`.
//!
//! `--execd-role live` (`crate::live_config`, "The live execd") makes an execd
//! the live accounts' own: it runs as `stock-execd-live.exe` alone, keeps its
//! execution file in its own state directory and reads the runtime's
//! (`--shared-state`) for kills, HOT demand, the owner's ON and the lots its
//! backup stops protect. The default role is the Shadow/paper execd, unchanged.
//! The runtime reaches it over a second pipe (`--live-pipe NAMESPACE
//! --live-execd-sid SID`): its own durable session (`EXECUTION_LIVE`), the live
//! accounts' frames alone; without the option nothing of it exists.
//!
//! The live execd runs as its own principal, so its scheduled task starts it
//! (`--stockctl-config <stockctl.toml>`, `live_config::adopted_argv`) and
//! stockctl adopts it: its requests and health travel the control pipe — the
//! telemetry endpoint of its pipe namespace, served to the runtime's principal
//! alone ([`control_pipe`]) — instead of stdin/stdout, and its stderr goes to
//! rotated files in its own state directory (`logs/live-execd.log`). A
//! deployment declaring the isolated service identity starts the Shadow /
//! paper execd the same way (owner decision 7: `stock-execd.exe
//! --stockctl-config`, `[execd_task]`, `logs/paper-execd.log`), and that execd
//! opens no paper venue unless its token and command line are the principals
//! `host_deployment.json` pins (`PAPER_IDENTITY_MISMATCH`) and its inputs are
//! written by the trusted principals alone (`PAPER_INPUT_WRITABLE`), and reads
//! a paper env file only when it is private to it (`PAPER_ENV_EXPOSED`). Its
//! execution pipe then admits the runtime's principal alone, and the runtime's
//! end admits execd's alone, as the live execd's do (`execution_peer`). Either
//! adopted execd's cold-boot inventory is the one the elevated stockctl took
//! and handed down before it ran the task (`supervisor::handoff`,
//! `EXECD_INVENTORY_HANDOFF_*`): its own account cannot list the
//! scheduled-task store.
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stock_domain::sqlite::LeasePolicy;
use stock_runtime::lifecycle::{
    ConditionStatement, PendingWork, ServiceFsm, ServiceKind, ServiceState, ShutdownStep,
};
use tokio::sync::mpsc;

use crate::composition::runner::{Pump, Runner, TickBudget};
use crate::composition::{BootInputs, RuntimeComposition, RuntimeInput};
use crate::cutover::Deployment;
use crate::live_config::{
    ExecdRole, HeldLotsReader, LiveProtectionReader, LiveStatusFile, LiveVenueLog,
};
use crate::service::{
    Clock, HostError, HostService, ReadinessSource, Request, Result, StopSource, Time,
};
use crate::shadow_config::{
    ExecdLog, KisPaperOpener, PAPER_ISOLATION_REQUIRED, PAPER_ORDER_FEATURE_ABSENT,
    PAPER_ORDER_LINKED, PaperBrokerOpener, PaperOpenRefused, PaperStatusFile, PaperVenueLog,
    RefusingPaperOpener, ShadowConfig, ShadowExecd, VenueReadiness,
};

const TICK: Duration = Duration::from_millis(50);
/// The execution session id a service uses without `--session`; the live
/// execd's is it with `live_config::LIVE_SESSION_SUFFIX`.
pub const DEFAULT_SESSION_ID: &str = "stock-host.execution.v1";
const IPC_TIMEOUT_NS: i64 = 2_000_000_000;

/// How long one transport visit may take events off a connection (RUNNER-LOOP-1020 A1): every
/// event that arrives while the loop is away is taken at the next visit, within this bound.
const TRANSPORT_VISIT_BUDGET: Duration = Duration::from_millis(200);

/// How long one pump inside a runner tick may take events off the primary link (A2).
const MID_TICK_TRANSPORT_BUDGET: Duration = Duration::from_millis(50);
/// IMP-90 §11: soak metrics every 1~5 minutes; the lower bound is taken. The
/// external clock measurement runs on the same cadence
/// (`clock_sync::MEASUREMENT_INTERVAL_NS`).
const SAMPLE_INTERVAL_NS: u64 = crate::clock_sync::MEASUREMENT_INTERVAL_NS.unsigned_abs();
/// IN-0011 §18 names a 24h drift; the SLA window follows it.
const SLA_WINDOW_NS: i64 = 24 * 60 * 60 * 1_000_000_000;

/// The runtime writer's telemetry (OPS-15): the sampler, the alerter, and this boot's soak
/// samples of the last [`SLA_WINDOW_NS`], oldest first. The window is memory only (FIX-1025 B7:
/// `soak_samples` is not kept): the SLA report reads one boot's series anyway (`session:boot`),
/// so a restart starts a new window as it always did, and at one sample a measurement interval
/// a day of samples is a few thousand.
type Telemetry = (
    crate::observability::Sampler,
    crate::observability::SlaAlerter,
    std::collections::VecDeque<stock_runtime::soak::SoakSample>,
);

/// How far back the OS wall clock may step and still be held at the newest reading this process
/// gave ([`held_wall`]): the deployment's clock skew budget (`clock_sync::DEFAULT_SKEW_BUDGET_NS`,
/// 1 s). A longer step back is passed through and refused downstream as before (a clock that went
/// backwards is an incident: `RuntimeError::ClockRegression`).
const WALL_HOLD_NS: i64 = crate::clock_sync::DEFAULT_SKEW_BUDGET_NS;

/// The newest wall-clock reading any [`OsClock`] of this process gave, ns since the epoch.
static WALL_HIGH_NS: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(i64::MIN);

/// `raw` (the OS wall clock now) as the host stamps it: never before the newest reading given
/// (`high`) when the OS stepped back by at most [`WALL_HOLD_NS`] — the instant is held there until
/// the clock passes it — and `raw` itself otherwise (2026-10-30 07:12–08:35, after a reboot: the
/// time service stepped the wall clock back by 1–2 µs and 63 ms; each step stamped a condition
/// statement before the one it replaced, `ConditionStatement.observed_at_ns` refused it as a
/// regression and the runtime or execd exited, five restarts in 83 minutes).
fn held_wall(high: &std::sync::atomic::AtomicI64, raw: i64) -> i64 {
    let before = high.fetch_max(raw, std::sync::atomic::Ordering::AcqRel);
    if raw < before && before - raw <= WALL_HOLD_NS {
        before
    } else {
        raw
    }
}

struct OsClock(Instant);
impl Clock for OsClock {
    fn sample(&mut self) -> Result<Time> {
        let raw = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| HostError::Contract("system clock before epoch"))?
                .as_nanos(),
        )
        .map_err(|_| HostError::Contract("system clock overflow"))?;
        Ok(Time {
            monotonic_ns: i64::try_from(self.0.elapsed().as_nanos())
                .map_err(|_| HostError::Contract("monotonic clock overflow"))?,
            unix_ns: held_wall(&WALL_HIGH_NS, raw),
        })
    }
}

/// The host's readiness source: the Shadow runner (runtime, `--shadow-config`),
/// the Shadow venues' books (execd, `--shadow-config`), the pinned boot
/// composition alone (`--boot`), or neither.
enum Evidence {
    Absent,
    Boot(Box<RuntimeComposition>),
    Runner {
        runner: Box<Runner>,
        budget: TickBudget,
    },
    Venue(VenueReadiness),
}
impl ReadinessSource for Evidence {
    fn observe(&mut self, kind: ServiceKind, now: Time) -> Result<Vec<ConditionStatement>> {
        match self {
            Evidence::Boot(runtime) => runtime.observe(kind, now),
            Evidence::Runner { runner, .. } => runner.observe(kind, now),
            Evidence::Venue(venue) if kind == ServiceKind::Execd => venue.statements(now),
            // absent config cannot satisfy readiness
            Evidence::Venue(_) | Evidence::Absent => Ok(Vec::new()),
        }
    }
}

/// How often the loop's heavy work runs while it is idle ([`IdlePacer`], DESK-1101 P3-1): the
/// runner's tick and the composition's readiness sweep in the runtime, the venue step in execd.
/// Everything else of an iteration — the host step's peer and frame timeouts, the human and
/// control commands, both transport pumps with their pings, the health document — stays on
/// every [`TICK`]. Ten seconds (lead, 11-02): once a second still kept ~34 % of a core on a
/// weekend (a ~300 ms tick and a ~39 ms sweep each run); ten keeps it near 3 %, the plan's < 5 %,
/// inside every interval it meets — the trade plan lease (30 s), the desk's stale mark (30 s) —
/// while the health document goes out every iteration as before.
const IDLE_HEAVY_INTERVAL_NS: i64 = 10_000_000_000;

/// What the loop knows of an instant when it decides whether the heavy work runs
/// ([`IdlePacer::due`]).
#[derive(Clone, Copy, Debug, Default)]
struct IdleFacts {
    /// The service is `READY`, `DEGRADED` or `RECOVERING`, unfenced: not starting, draining or
    /// stopped. `RECOVERING` counts: a runtime booted while every market is closed may not see
    /// its truth healthy before the next open, and the sweep it is waiting on still runs once
    /// per [`IDLE_HEAVY_INTERVAL_NS`].
    steady: bool,
    /// Every market the service's accounts trade is `CLOSED` by its calendar — no regular,
    /// pre-, after-market or NXT session in which an order works or a fill comes. A calendar
    /// with no verdict is open.
    sessions_closed: bool,
    /// Work arrived since the heavy work last ran: a frame other than the keepalive or a broker
    /// cash heartbeat that restates the held copy ([`crate::service::brings_work`]), a
    /// connection opened or dropped, a human or a control command other than a health probe.
    arrived: bool,
    /// Something is in flight: an order working or awaiting the broker, a frame unacknowledged,
    /// a reconcile asked — or, in the runtime, a lot with a sell working, an exit decided and
    /// not sent, a protective re-issue waiting out its backoff, or execution facts deferred.
    in_flight: bool,
}

impl IdleFacts {
    /// Idle: steady, every session closed, nothing arrived, nothing in flight.
    const fn idle(self) -> bool {
        self.steady && self.sessions_closed && !self.arrived && !self.in_flight
    }
}

/// When the loop's heavy work runs (DESK-1101 P3-1, performance audit 11-01: the runtime used
/// ~96 % of a core on a Sunday, its runner tick and readiness sweep run back to back every
/// [`TICK`] whatever arrived; execd stepped 1,180 times a minute): every iteration, as before,
/// unless the service is idle ([`IdleFacts::idle`]); then once per [`IDLE_HEAVY_INTERVAL_NS`].
/// An arrival, an open session, an order or a protective action in flight runs it at the very
/// next iteration.
#[derive(Debug, Default)]
struct IdlePacer {
    /// Monotonic instant the heavy work was last let run.
    last_mono: Option<i64>,
}

impl IdlePacer {
    /// Whether the heavy work runs at `now_mono`; a `true` is recorded as its run.
    fn due(&mut self, now_mono: i64, facts: IdleFacts) -> bool {
        let due = !facts.idle()
            || self
                .last_mono
                .is_none_or(|at| now_mono.saturating_sub(at) >= IDLE_HEAVY_INTERVAL_NS);
        if due {
            self.last_mono = Some(now_mono);
        }
        due
    }
}

/// [`IdleFacts::steady`] and the host's half of [`IdleFacts::in_flight`], off its snapshot.
fn host_idle_facts(snapshot: &crate::service::Snapshot) -> (bool, bool) {
    host_facts(
        snapshot.lifecycle_state,
        snapshot.fenced,
        snapshot.pending,
        snapshot.unacked_frames,
        snapshot.reconcile_requests,
    )
}

/// [`host_idle_facts`] of the snapshot's fields: steady = `READY`, `DEGRADED` or `RECOVERING` and
/// unfenced; in flight = an order working or awaiting its broker, a frame unacknowledged, a
/// reconcile asked.
const fn host_facts(
    state: ServiceState,
    fenced: bool,
    pending: PendingWork,
    unacked_frames: u64,
    reconcile_requests: u64,
) -> (bool, bool) {
    let steady = !fenced
        && matches!(
            state,
            ServiceState::Ready | ServiceState::Degraded | ServiceState::Recovering
        );
    let in_flight = pending.pending_orders > 0 || unacked_frames > 0 || reconcile_requests > 0;
    (steady, in_flight)
}

/// The runtime's [`IdleFacts`] at `now`.
fn runner_idle_facts(host: &HostService, runner: &Runner, now: Time, arrived: bool) -> IdleFacts {
    let (steady, in_flight) = host_idle_facts(&host.snapshot());
    IdleFacts {
        steady,
        sessions_closed: runner.sessions_closed(now),
        arrived,
        in_flight: in_flight || runner.protective_in_flight(),
    }
}

/// The readiness source the runtime's host step reads: the runner's statements, or — while the
/// pacer holds the sweep ([`IdlePacer`]) — the statements it made last, at most
/// [`IDLE_HEAVY_INTERVAL_NS`] old, each with the instant it was made at. A source that failed
/// holds nothing, so the next step asks it again.
struct PacedReadiness<'a> {
    evidence: &'a mut Evidence,
    held: &'a mut Option<Vec<ConditionStatement>>,
    reuse: bool,
}

impl ReadinessSource for PacedReadiness<'_> {
    fn observe(&mut self, kind: ServiceKind, now: Time) -> Result<Vec<ConditionStatement>> {
        if self.reuse
            && let Some(statements) = self.held.as_ref()
        {
            return Ok(statements.clone());
        }
        let observed = self.evidence.observe(kind, now);
        *self.held = observed.as_ref().ok().cloned();
        observed
    }
}

/// Marks `transport` as having taken work unless `event` is a frame that brings none — the
/// keepalive, or a broker cash heartbeat restating the copy `host` holds
/// ([`crate::service::brings_work`], [`IdleFacts::arrived`]). Judged before the host takes the
/// frame.
fn note_work(transport: &mut PipeWorker, event: &PipeEvent, host: &HostService) {
    if !matches!(event, PipeEvent::Frame(_, frame)
        if !crate::service::brings_work(frame, |account| host.broker_cash(account)))
    {
        transport.work_arrived = true;
    }
}

struct Stop(bool);
impl StopSource for Stop {
    fn stop_requested(&mut self) -> bool {
        self.0
    }
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum Command {
    Control(Request),
    Data(DataCommand),
}

#[derive(serde::Deserialize)]
#[serde(
    tag = "request",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
enum DataCommand {
    Data { input: RuntimeInput },
}

const USAGE: &str = "usage: <service> <state-directory> --deployment MANIFEST [--authority-root PATH] [--session ID] [--pipe NAMESPACE --runtime-sid SID --execd-sid SID] [--shadow-config PATH --shadow-config-sha256 HASH] [--execd-role SHADOW|LIVE --shared-state PATH] [--live-pipe NAMESPACE --live-execd-sid SID] | stock-execd-live --stockctl-config <stockctl.toml>";

struct Options {
    directory: PathBuf,
    /// Python fence SSOT (`stockbot/shared/paths.py` `DATA_STATE_DIR`). Defaults to the state
    /// directory; an explicit value is what lets the SQLite home live somewhere else without
    /// leaving the legacy boundary open.
    authority_root: PathBuf,
    deployment: PathBuf,
    session: String,
    pipe: Option<PipeOptions>,
    #[cfg(windows)]
    human: Option<crate::human_ipc::windows::HumanPipeOptions>,
    boot: Option<(PathBuf, String)>,
    /// `shadow_config.v1` and the digest its bytes must hash to
    /// (`crate::shadow_config`): the runtime and execd are started with the
    /// same pair.
    shadow: Option<(PathBuf, String)>,
    /// Which accounts an execd owns (`--execd-role`); `SHADOW` by default.
    execd_role: ExecdRole,
    /// The live execd's read of the runtime's state directory
    /// (`--shared-state`), required with the live role and refused without it.
    shared_state: Option<PathBuf>,
    /// The runtime's second pipe, to the live execd (`--live-pipe`,
    /// `--live-execd-sid`, with the runtime's own `--runtime-sid`).
    live_pipe: Option<PipeOptions>,
    /// Started by its scheduled task (`--stockctl-config`): an execd stockctl
    /// adopts — the live execd, or the isolated paper execd (owner decision 7)
    /// — control pipe, stderr to its own files.
    adopted: bool,
    /// The `stockctl.toml` an adopted execd's task names: an input whose
    /// writers it judges before any venue opens (re-audit 1b).
    stockctl_config: Option<PathBuf>,
}
struct PipeOptions {
    namespace: String,
    runtime_sid: String,
    execd_sid: String,
}

fn options() -> Result<Options> {
    // An execd task's one argument names stockctl.toml (re-audit 1b).
    let named_config = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [flag, path] if flag == "--stockctl-config" => Some(PathBuf::from(path)),
        _ => None,
    };
    // Which table that file is read for: the image's role (`[live_execd]` for
    // stock-execd-live.exe, `[execd_task]` for stock-execd.exe).
    let live_image = named_config.is_some() && crate::live_config::running_live_image()?;
    let refused_event = if live_image {
        "LIVE_EXECD_TASK_REFUSED"
    } else {
        "PAPER_EXECD_TASK_REFUSED"
    };
    let (argv, adopted) =
        crate::live_config::adopted_argv(std::env::args().skip(1).collect(), live_image)
            .inspect_err(|error| {
                eprintln!(
                    "{}",
                    serde_json::json!({"event": refused_event, "detail": error.to_string()})
                );
            })?;
    let mut args = argv.into_iter();
    let directory = PathBuf::from(args.next().ok_or(HostError::Contract(USAGE))?);
    let mut session = DEFAULT_SESSION_ID.to_string();
    let mut namespace = None;
    let mut runtime_sid = None;
    let mut execd_sid = None;
    let mut human_namespace = None;
    let mut human_sid = None;
    // Repeated once per account the deployment opened (one per market).
    let mut human_accounts: Vec<String> = Vec::new();
    let mut boot_path = None;
    let mut boot_hash = None;
    let mut deployment = None;
    let mut authority_root = None;
    let mut shadow_path = None;
    let mut shadow_hash = None;
    let mut execd_role = None;
    let mut shared_state = None;
    let mut live_namespace = None;
    let mut live_execd_sid = None;
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or(HostError::Contract("option requires value"))?;
        let slot = match flag.as_str() {
            "--session" => {
                session = value;
                continue;
            }
            "--pipe" => &mut namespace,
            "--runtime-sid" => &mut runtime_sid,
            "--execd-sid" => &mut execd_sid,
            "--human-pipe" => &mut human_namespace,
            "--human-sid" => &mut human_sid,
            "--human-account" => {
                if human_accounts.contains(&value) {
                    return Err(HostError::Contract("duplicate service option"));
                }
                human_accounts.push(value);
                continue;
            }
            "--boot" => &mut boot_path,
            "--boot-sha256" => &mut boot_hash,
            "--deployment" => &mut deployment,
            "--authority-root" => &mut authority_root,
            "--shadow-config" => &mut shadow_path,
            "--shadow-config-sha256" => &mut shadow_hash,
            "--execd-role" => &mut execd_role,
            "--shared-state" => &mut shared_state,
            "--live-pipe" => &mut live_namespace,
            "--live-execd-sid" => &mut live_execd_sid,
            _ => return Err(HostError::Contract("unknown service option")),
        };
        if slot.replace(value).is_some() {
            return Err(HostError::Contract("duplicate service option"));
        }
    }
    #[cfg(windows)]
    let human = match (
        human_namespace,
        human_sid,
        human_accounts.is_empty(),
        runtime_sid.clone(),
    ) {
        (None, None, true, _) => None,
        (Some(namespace), Some(operator_sid), false, Some(runtime_sid)) => {
            Some(crate::human_ipc::windows::HumanPipeOptions {
                namespace,
                operator_sid,
                runtime_sid,
                accounts: human_accounts
                    .into_iter()
                    .map(stock_surface::AccountId::new)
                    .collect::<std::result::Result<_, _>>()?,
            })
        }
        _ => {
            return Err(HostError::Contract(
                "human pipe requires runtime/operator SIDs and at least one explicit account",
            ));
        }
    };
    #[cfg(not(windows))]
    if human_namespace.is_some() || human_sid.is_some() || !human_accounts.is_empty() {
        return Err(HostError::Contract(
            "authenticated human pipe requires Windows",
        ));
    }
    // The live execd's pipe: its own namespace and identity, the runtime's own
    // identity on this end.
    let live_pipe = match (live_namespace, live_execd_sid, runtime_sid.clone()) {
        (None, None, _) => None,
        (Some(namespace), Some(execd_sid), Some(runtime_sid)) => Some(PipeOptions {
            namespace,
            runtime_sid,
            execd_sid,
        }),
        _ => {
            return Err(HostError::Contract(
                "the live pipe requires --live-pipe, --live-execd-sid and --runtime-sid",
            ));
        }
    };
    let pipe = match (namespace, runtime_sid, execd_sid) {
        (None, None, None) => None,
        #[cfg(windows)]
        (None, Some(_), None) if human.is_some() => None,
        (Some(namespace), Some(runtime_sid), Some(execd_sid)) => Some(PipeOptions {
            namespace,
            runtime_sid,
            execd_sid,
        }),
        _ => {
            return Err(HostError::Contract(
                "pipe requires both explicit Windows identities",
            ));
        }
    };
    // Fail-closed rather than starting a service whose host-owned readiness can never be met:
    // without a deployment manifest there is no selected ReleaseBundle and no cutover gate.
    let deployment = deployment.ok_or(HostError::Contract(
        "--deployment MANIFEST is required; a service without it can never reach READY",
    ))?;
    let boot = match (boot_path, boot_hash) {
        (None, None) => None,
        (Some(path), Some(hash)) => Some((path.into(), hash)),
        _ => {
            return Err(HostError::Contract(
                "boot path and sha256 are both required",
            ));
        }
    };
    let shadow = match (shadow_path, shadow_hash) {
        (None, None) => None,
        (Some(path), Some(hash)) => Some((path.into(), hash)),
        _ => {
            return Err(HostError::Contract(
                "shadow config path and sha256 are both required",
            ));
        }
    };
    // The shadow config pins the boot document the runner runs on; a second
    // one beside it would be a second source of the same truth.
    if boot.is_some() && shadow.is_some() {
        return Err(HostError::Contract(
            "the shadow config pins the boot document; --boot is refused beside it",
        ));
    }
    let execd_role = match execd_role.as_deref() {
        None => ExecdRole::Shadow,
        Some(value) => {
            ExecdRole::parse(value).ok_or(HostError::Contract("--execd-role is SHADOW or LIVE"))?
        }
    };
    let shared_state = match (execd_role, shared_state) {
        (ExecdRole::Live, Some(path)) => Some(PathBuf::from(path)),
        (ExecdRole::Live, None) => {
            return Err(HostError::Contract(
                "the live execd role reads the runtime's state directory: --shared-state PATH",
            ));
        }
        // The Shadow / paper execd in its own state directory (item A,
        // `deploy::PAPER_EXECD_STATE_DIR`): the runtime's, read only. Refused
        // for any other service in `run`.
        (ExecdRole::Shadow, Some(path)) => Some(PathBuf::from(path)),
        (ExecdRole::Shadow, None) => None,
    };
    if execd_role == ExecdRole::Live && shadow.is_none() {
        return Err(HostError::Contract(
            "the live execd role opens the shadow config's live accounts: --shadow-config is required",
        ));
    }
    // Its own principal is the one its pipe declares (`--execd-sid`), checked
    // against the process token before any venue opens (HIGH-1).
    if execd_role == ExecdRole::Live && pipe.is_none() {
        return Err(HostError::Contract(
            "the live execd role serves the runtime's live pipe under its own principal: \
             --pipe, --runtime-sid and --execd-sid are required",
        ));
    }
    // An adopted execd runs its image's role: the live execd's task its
    // `[live_execd]` arguments, the isolated paper execd's task (owner decision
    // 7) its `[execd_task]` ones — a file without that table was refused above
    // (`live_config::adopted_argv`): a deployment that does not declare the
    // isolation spawns execd, and its task starts nothing.
    if adopted && (execd_role == ExecdRole::Live) != live_image {
        return Err(HostError::Contract(
            "--stockctl-config starts the role of the image it is given to",
        ));
    }
    Ok(Options {
        authority_root: authority_root.map_or_else(|| directory.clone(), PathBuf::from),
        directory,
        deployment: deployment.into(),
        session,
        pipe,
        #[cfg(windows)]
        human,
        boot,
        shadow,
        execd_role,
        shared_state,
        live_pipe,
        adopted,
        stockctl_config: named_config.filter(|_| adopted),
    })
}

pub fn main_for(kind: ServiceKind) -> ExitCode {
    let result = options().and_then(|options| {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(run(kind, options))
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // A refusal must name its own reason: one fixed sentence for every failure hid
            // cutover, bundle and lease faults behind the same line. `Contract` messages are
            // fixed host-authored strings with no input echo, so they print verbatim; parser,
            // SQLite and I/O errors can embed hostile field values and stay a typed code.
            eprintln!(
                "host startup/runtime refused; no Python fallback: {}",
                code(&error)
            );
            // A composition refusal carries the kernels' own host-authored
            // diagnostic (`detail`); the code alone names no stage.
            if matches!(error, HostError::Composition(_) | HostError::Lifecycle(_)) {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "HOST_COMPOSITION_REFUSED", "detail": detail(&error),
                    })
                );
            }
            ExitCode::FAILURE
        }
    }
}

/// OS-assigned machine name, asked of the OS itself (GPT-0054): a shell
/// environment variable is not a frozen IN-0045 fingerprint field and must not
/// be a boot gate.
#[cfg(windows)]
fn os_host_name() -> Option<String> {
    use windows_sys::Win32::System::WindowsProgramming::GetComputerNameW;

    let mut buffer = [0_u16; 256];
    let mut length = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `buffer` is writable for `length` UTF-16 units and `length` is a
    // live in/out pointer, as GetComputerNameW requires.
    let ok = unsafe { GetComputerNameW(buffer.as_mut_ptr(), &mut length) };
    if ok == 0 || length == 0 {
        return None;
    }
    String::from_utf16(&buffer[..usize::try_from(length).ok()?])
        .ok()
        .filter(|name| !name.trim().is_empty())
}

#[cfg(not(windows))]
fn os_host_name() -> Option<String> {
    std::env::var("HOSTNAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
}

/// Collector host identity for soak samples, and the host a legacy attestation
/// is sealed to (`supervisor::attestation`). The compiled target is always
/// present; the OS machine name enriches attribution when the OS answers and is
/// never a boot gate. The sampler still refuses an empty fingerprint.
pub(crate) fn host_fingerprint() -> String {
    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    match os_host_name() {
        Some(name) => format!("{name}:{platform}"),
        None => platform,
    }
}

/// A loop stage that held the tick thread for a second or more, on stderr
/// (`SHADOW_SLOW_STEP`). Observation only: the writer lease is renewed off
/// this thread ([`HostService::keep_lease`]), so a slow stage costs latency,
/// not authority.
fn slow_step(stage: &str, started: Instant) {
    let elapsed = started.elapsed();
    if elapsed >= Duration::from_secs(1) {
        eprintln!(
            "{}",
            serde_json::json!({
                "event": "SHADOW_SLOW_STEP", "stage": stage, "ms": elapsed.as_millis(),
            })
        );
    }
}

/// A loop section of either service that held the loop past a second — the
/// span in which its own pipe traffic waited (`SHADOW_SLOW_STEP` with the
/// service named, since both services write one log).
fn slow_section(kind: ServiceKind, stage: &str, started: Instant) {
    let elapsed = started.elapsed();
    if elapsed >= Duration::from_secs(1) {
        eprintln!(
            "{}",
            serde_json::json!({
                "event": "SHADOW_SLOW_STEP", "service": kind, "stage": stage,
                "ms": elapsed.as_millis(),
            })
        );
    }
}

/// One loop section's duration into the OPS-15 stage timings
/// (`Sampler::note_stage`, stage `loop.<name>`), in the process that samples:
/// the same `Instant` span `slow_section` / `slow_step` judge, every tick and
/// not only past a second.
fn loop_stage(telemetry: &mut Option<Telemetry>, stage: &'static str, started: Instant) {
    if let Some((sampler, _, _)) = telemetry.as_mut() {
        sampler.note_stage(
            stage,
            u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX),
        );
    }
}

/// A daily feed's generation on stderr (`SHADOW_DAILY_FEED`,
/// `shadow_config::daily_feed_log`): what it reads and what its universe left
/// out. Observation only.
fn daily_feed_line(name: &str, provenance: &crate::composition::SourceProvenance) {
    match crate::shadow_config::daily_feed_log(name, provenance) {
        Ok(line) => eprintln!("{line}"),
        Err(_) => eprintln!("shadow daily feed log line refused"),
    }
}

/// The process's working set now (`observability::OsProbe`), or why it cannot
/// be read.
fn working_set() -> std::result::Result<crate::observability::ProcessMemory, &'static str> {
    use crate::observability::{Measured, OsProbe, ProcessProbe};
    match OsProbe.memory() {
        Measured::Value(memory) => Ok(memory),
        Measured::Unavailable(why) => Err(why),
    }
}

/// A boot or open stage line's memory (lead 46 2026-10-13: the boot peak by
/// stage, so the largest stages can be cut): the working set at the mark, its
/// growth since the previous mark (`last`, updated), the process's peak working
/// set so far and its private commit, in bytes. A probe that fails says why
/// (`memory_unavailable`) instead of a zero. Observation only.
fn stage_memory(line: &mut serde_json::Value, last: &mut std::result::Result<u64, &'static str>) {
    let Some(fields) = line.as_object_mut() else {
        return;
    };
    match working_set() {
        Ok(memory) => {
            let rss = i64::try_from(memory.rss_bytes).unwrap_or(i64::MAX);
            fields.insert("rss_bytes".into(), memory.rss_bytes.into());
            match *last {
                Ok(before) => {
                    let before = i64::try_from(before).unwrap_or(i64::MAX);
                    fields.insert("rss_delta_bytes".into(), rss.saturating_sub(before).into());
                }
                Err(why) => {
                    fields.insert("rss_delta_unavailable".into(), why.into());
                }
            }
            fields.insert("peak_rss_bytes".into(), memory.peak_rss_bytes.into());
            fields.insert(
                "private_commit_bytes".into(),
                memory.private_commit_bytes.into(),
            );
            *last = Ok(memory.rss_bytes);
        }
        Err(why) => {
            fields.insert("memory_unavailable".into(), why.into());
            *last = Err(why);
        }
    }
}

/// The Shadow runner's boot timeline on stderr, one `SHADOW_BOOT_STAGE` line
/// per stage as it completes: the stage's own milliseconds and the process's
/// (from the origin of its monotonic frame), with its memory
/// ([`stage_memory`]). Observation only.
struct BootStages {
    origin: Instant,
    last: Instant,
    last_rss: std::result::Result<u64, &'static str>,
}
impl BootStages {
    fn new(origin: Instant) -> Self {
        Self {
            origin,
            last: Instant::now(),
            last_rss: working_set().map(|memory| memory.rss_bytes),
        }
    }
    fn mark(&mut self, stage: &str) {
        let now = Instant::now();
        let mut line = serde_json::json!({
            "event": "SHADOW_BOOT_STAGE", "stage": stage,
            "stage_ms": now.duration_since(self.last).as_millis(),
            "process_ms": now.duration_since(self.origin).as_millis(),
        });
        stage_memory(&mut line, &mut self.last_rss);
        eprintln!("{line}");
        self.last = now;
    }
}

/// The host's open timeline on stderr, one `HOST_OPEN_STAGE` line per stage
/// of the deployment load and cutover (`host_cutover`) and of
/// `HostService::open_keeping_lease` (`host_claim` … `host_open`) as it
/// completes, with the service named since both write one log. Observation
/// only: the 2026-09-29 boots spent up to ~45 s before the runner's first
/// stage with nothing saying where.
struct HostOpenStages {
    service: ServiceKind,
    last: Instant,
    last_rss: std::result::Result<u64, &'static str>,
}
impl HostOpenStages {
    fn new(service: ServiceKind) -> Self {
        Self {
            service,
            last: Instant::now(),
            last_rss: working_set().map(|memory| memory.rss_bytes),
        }
    }
    fn mark(&mut self, stage: &str) {
        let now = Instant::now();
        let mut line = serde_json::json!({
            "event": "HOST_OPEN_STAGE", "service": self.service, "stage": stage,
            "stage_ms": now.duration_since(self.last).as_millis(),
        });
        stage_memory(&mut line, &mut self.last_rss);
        eprintln!("{line}");
        self.last = now;
    }
}

/// Secret-free refusal code. Only `Contract` carries a host-authored literal.
fn code(error: &HostError) -> &'static str {
    match error {
        HostError::Contract(reason) => reason,
        HostError::Domain(_) => "DURABLE_STATE_FAILED",
        HostError::Ipc(_) => "EXECUTION_TRANSPORT_FAILED",
        HostError::Lifecycle(_) => "LIFECYCLE_REFUSED",
        HostError::Io(_) => "HOST_IO_FAILED",
        HostError::Json(_) => "HOST_DOCUMENT_INVALID",
        HostError::Surface(_) => "HUMAN_COMMAND_KERNEL_REFUSED",
        HostError::Composition(_) => "RUNTIME_COMPOSITION_REFUSED",
        HostError::Fenced => "HOST_WRITER_FENCED",
    }
}

/// What a Shadow log line says about `error`: `Contract` and `Composition`
/// carry host-authored messages (the runner's and the kernels' own
/// diagnostics) and are printed; every other error stays its code.
fn detail(error: &HostError) -> String {
    match error {
        HostError::Contract(reason) => (*reason).to_owned(),
        HostError::Composition(message) => message.clone(),
        // The lifecycle kernel's refusals are its own sentences about its own state (a
        // transition, a field of its own record); 2026-09-29 three boots died on the bare
        // code with nothing to tell them apart.
        HostError::Lifecycle(error) => error.to_string(),
        // 2026-10-13 the driver failed EXECUTION_TRANSPORT_FAILED every tick for six
        // hours and the line never said it was an oversized frame.
        HostError::Ipc(error) => error.to_string(),
        other => code(other).to_owned(),
    }
}

/// A Shadow boot that refused (the runner's or the venue's): the reason is
/// logged with its detail before the process refuses to start, since the
/// startup line prints the code alone.
fn shadow_boot<T>(stage: &str, built: Result<T>) -> Result<T> {
    built.inspect_err(|error| {
        eprintln!(
            "{}",
            serde_json::json!({
                "event": "SHADOW_BOOT_REFUSED", "stage": stage, "code": code(error),
                "detail": detail(error),
            })
        );
    })
}

/// A Shadow step's failure (the runner's tick, execd's rollover or driver
/// tick). A fenced writer or a durable failure is returned: the process stops
/// and its supervisor restarts it. Anything else is logged once per episode
/// and the next tick starts over (the runner restores from `runtime.sqlite`
/// first; a rollover that failed leaves the old venue working).
fn shadow_failure(error: HostError, stage: &str, logged: &mut Option<String>) -> Result<()> {
    if matches!(error, HostError::Fenced | HostError::Domain(_)) {
        return Err(error);
    }
    let line = serde_json::json!({
        "event": "SHADOW_STEP_FAILED", "stage": stage, "code": code(&error),
        "detail": detail(&error),
    })
    .to_string();
    if logged.as_deref() != Some(line.as_str()) {
        eprintln!("{line}");
        *logged = Some(line);
    }
    Ok(())
}

// Detached stdin thread cannot hold up Ctrl-C shutdown waiting on Tokio's
// blocking stdin pool. Input and delivery are bounded; EOF is not a stop signal.
// The live link's key line (F25 LIVE-5, `crate::live_link`) is taken here first and never
// forwarded or echoed; a refused one is named by its code alone.
fn commands() -> mpsc::Receiver<Command> {
    let (send, receive) = mpsc::channel(16);
    std::thread::spawn(move || {
        use std::io::{BufRead, Read};
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            let result = stdin.by_ref().take(1_048_577).read_until(b'\n', &mut line);
            match result {
                Ok(0) | Err(_) => break,
                Ok(_) if line.len() > 1_048_576 => {
                    eprintln!("request exceeds 1048576 bytes");
                    break;
                }
                Ok(_) => match crate::live_link::slot().take_line(&line) {
                    Ok(true) => {}
                    Err(code) => eprintln!("{}", serde_json::json!({ "event": code })),
                    Ok(false) => match serde_json::from_slice::<Command>(&line) {
                        Ok(request) => {
                            if send.blocking_send(request).is_err() {
                                break;
                            }
                        }
                        Err(_) => eprintln!("invalid control request"),
                    },
                },
            }
        }
    });
    receive
}

async fn run(kind: ServiceKind, options: Options) -> Result<()> {
    // A task starts an execd and nothing else (`--stockctl-config`).
    if options.adopted && kind != ServiceKind::Execd {
        return Err(HostError::Contract(
            "--stockctl-config starts an execd only",
        ));
    }
    // The read model owns no database, no lease and no transport, so it shares
    // none of the machinery below: `HostService::open` refuses this service
    // outright (`crate::service`) because `DurableExecution` has no file for it.
    if kind == ServiceKind::Surface {
        return surface(options).await;
    }
    // An execd its task started has no console: its stderr goes to rotated
    // files in its own state directory before anything is said
    // (`logs/live-execd.log`, `logs/paper-execd.log`).
    #[cfg(windows)]
    let _stderr = if options.adopted {
        let role = match options.execd_role {
            ExecdRole::Live => crate::supervisor::adopt::AdoptedRole::Live,
            ExecdRole::Shadow => crate::supervisor::adopt::AdoptedRole::Primary,
        };
        Some(crate::supervisor::log_capture::install(
            &crate::supervisor::config::LogConfig {
                dir: options.directory.join("logs"),
                stem: role.log_stem().to_owned(),
                max_bytes: 64 * 1024 * 1024,
                keep: 14,
            },
        )?)
    } else {
        None
    };
    // A task starts at below-normal CPU, I/O and memory priority (a loop so
    // started stalled before, `supervisor::scheduling`): raised to normal, as
    // stockctl raises its own before its children inherit it.
    if options.adopted {
        eprintln!("{}", crate::supervisor::scheduling::normalize());
    }
    // The runner's lake / SQLite opens and the kernel pool, once a minute, into its stderr log
    // (DESK-1101-RUN P3-6).
    if kind == ServiceKind::Runtime {
        crate::open_census::start("stock-runtime", crate::open_census::to_stderr);
    }
    // The live role is execd's, under the live image alone — and that image
    // runs nothing else: the cold-boot inventory tells the two execds apart by
    // image name (`safety::AuthorityRole::LiveExecd`).
    if kind == ServiceKind::Execd {
        crate::live_config::role_for_image(
            options.execd_role,
            crate::live_config::running_live_image()?,
        )?;
    } else if options.execd_role == ExecdRole::Live {
        return Err(HostError::Contract("the live role is execd's"));
    }
    if kind != ServiceKind::Execd && options.shared_state.is_some() {
        return Err(HostError::Contract("--shared-state belongs to execd"));
    }
    // The Shadow / paper execd in its own state directory (item A): the runtime's
    // is another, and the install's execution file was moved out of it — an execd
    // that opened an empty file beside the unmoved one would run without its
    // book. Checked before anything is created or opened.
    if kind == ServiceKind::Execd
        && options.execd_role == ExecdRole::Shadow
        && let Some(shared) = &options.shared_state
    {
        if *shared == options.directory {
            return Err(HostError::Contract(
                "--shared-state is execd's own state directory: it names the runtime's",
            ));
        }
        let unmoved = crate::deploy::unmoved_execd_files(shared);
        if !unmoved.is_empty() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": crate::deploy::EXECD_STATE_NOT_MOVED,
                    "detail": format!(
                        "{} still in the runtime's state directory; execd's own is {} - \
                         deploy-20261006.ps1 step p moves them (stack stopped)",
                        unmoved
                            .iter()
                            .map(|path| path.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", "),
                        options.directory.display()
                    ),
                })
            );
            return Err(HostError::Contract(
                "EXECD_STATE_NOT_MOVED: execd's execution file still lies in the runtime's \
                 state directory",
            ));
        }
    }
    #[cfg(windows)]
    let mut human = match options.human {
        Some(config) if kind == ServiceKind::Runtime => {
            Some(crate::human_ipc::windows::HumanServer::start(config)?)
        }
        Some(_) => return Err(HostError::Contract("human commands belong to runtime")),
        None => None,
    };
    // Load and verify every input before opening databases or any transport.
    let boot = match options.boot {
        Some((path, hash)) => {
            if kind != ServiceKind::Runtime {
                return Err(HostError::Contract("boot inputs belong to runtime"));
            }
            Some(
                BootInputs::load(&std::fs::read(path)?, &hash)
                    .map_err(|e| HostError::Composition(e.to_string()))?,
            )
        }
        None => None,
    };
    // The Shadow composition both execution services build from one file,
    // validated here with the boot document it pins (`crate::shadow_config`).
    // The morning refresh's diff beside the shadow config (C1-4, `deploy::UNIVERSE_DIFF_FILE`).
    let universe_diff_file = options.shadow.as_ref().and_then(|(path, _)| {
        path.parent()
            .map(|dir| dir.join(crate::deploy::UNIVERSE_DIFF_FILE))
    });
    // Its path stays: the live execd judges its writers (re-audit 1b).
    let shadow_path = options.shadow.as_ref().map(|(path, _)| path.clone());
    let shadow = match options.shadow {
        Some((path, hash)) => Some(ShadowConfig::load(&path, &hash)?),
        None => None,
    };
    // The origin of this process's monotonic frame. The clock-sync worker dates
    // its measurements, and the pipe worker its frames' arrivals, from the same
    // origin, so their age is comparable with the `Time` the service ticks on.
    let origin = Instant::now();
    // The live execd's declared own principal (`--execd-sid`), checked against
    // the process token before any venue opens (HIGH-1).
    let live_role = kind == ServiceKind::Execd && options.execd_role == ExecdRole::Live;
    let live_sid = options
        .pipe
        .as_ref()
        .filter(|_| live_role)
        .map(|pipe| (pipe.execd_sid.clone(), pipe.runtime_sid.clone()));
    // The Shadow / paper execd's declared own principal and the runtime's, its
    // pipe's two (`--execd-sid`, `--runtime-sid`): where the deployment declares
    // the isolated service identity, a paper venue opens only if the process
    // token is the former (item A, `shadow_config::paper_identity`).
    let paper_sids = options
        .pipe
        .as_ref()
        .filter(|_| kind == ServiceKind::Execd && !live_role)
        .map(|pipe| (pipe.execd_sid.clone(), pipe.runtime_sid.clone()));
    // An adopted execd's control channel (the live execd's, the isolated paper
    // execd's): its own pipe's principals on the telemetry endpoint of its
    // namespace.
    let control = options
        .pipe
        .as_ref()
        .filter(|_| kind == ServiceKind::Execd && options.adopted)
        .map(|pipe| PipeOptions {
            namespace: pipe.namespace.clone(),
            runtime_sid: pipe.runtime_sid.clone(),
            execd_sid: pipe.execd_sid.clone(),
        });
    if options.adopted && control.is_none() {
        return Err(HostError::Contract(
            "an adopted execd needs its pipe for its control channel",
        ));
    }
    // The deployment manifest, read before any transport: whether it isolates
    // execd decides whom the runtime's execution pipe talks to (below). A read
    // only — no state is created and nothing is claimed.
    let mut open_stages = HostOpenStages::new(kind);
    let deployment = Deployment::load(
        &options.directory,
        &options.authority_root,
        &options.deployment,
        kind,
    )?;
    // Validate ACL/endpoints before creating state or claiming ownership. The
    // live execd's pipe serves the runtime's principal alone, by the OS's
    // word for the connected peer, not the ACL alone (HIGH-1); so does an
    // adopted execd's (`[execd_task]`), and the runtime then talks only to a
    // server running as execd's own principal (safety audit 4 LOW-5,
    // [`execution_peer`]). Without the isolation: the pipe's ACL alone, as
    // before.
    // Under 정민님's same-principal release (`safety::LiveSamePrincipal`, §9-5) the live
    // link's two ends are one user: the live execd's pipe and the runtime's live pipe name
    // the pinned runtime principal twice, and only those two do — the primary pipe keeps two.
    let same_principal_live = |pipe: &PipeOptions| {
        deployment.live_identity_pin().is_some_and(|pin| {
            pin.same_principal()
                && pipe.runtime_sid == pin.runtime_sid
                && pipe.execd_sid == pin.live_execd_sid
        })
    };
    let transport = match options.pipe {
        Some(pipe) => {
            let peer = execution_peer(
                kind,
                live_role || options.adopted,
                deployment.isolated_service_identity(),
                shadow.is_some(),
                &pipe,
            );
            let one = live_role && same_principal_live(&pipe);
            Some(pipe_worker(kind, pipe, origin, peer, one)?)
        }
        None => None,
    };
    // The runtime's second pipe, to the live execd (§9-5): a client of the
    // live execd's server, as the primary is of execd's — talking only to a
    // server that runs as the live execd's principal.
    let live_transport = match options.live_pipe {
        Some(pipe) if kind == ServiceKind::Runtime => {
            let peer = Some(pipe.execd_sid.clone());
            let one = same_principal_live(&pipe);
            Some(pipe_worker(kind, pipe, origin, peer, one)?)
        }
        Some(_) => return Err(HostError::Contract("the live pipe is the runtime's")),
        None => None,
    };
    let mut clock = OsClock(origin);
    let now = clock.sample()?;
    // The measured credential ownership, before the cutover and before any database
    // opens: a broker credential variable in this process's own environment is judged
    // here (`Deployment::with_paper_venues`). A declared paper venue changes nothing yet —
    // execd holds paper credentials only once it opened one, and opens one only where the
    // deployment has the isolated service identity or 대표님's paper identity exemption
    // (`permits_paper_credentials`);
    // otherwise its venues are DISABLED and Shadow runs (`shadow_config`, "Paper venues").
    let paper_declared = kind == ServiceKind::Execd
        && options.execd_role == ExecdRole::Shadow
        && shadow
            .as_ref()
            .is_some_and(|config| !config.paper_venues().is_empty());
    let deployment = deployment.with_paper_venues(false)?;
    // A task-started Shadow / paper execd (owner decision 7) belongs to a deployment that
    // declares the isolated service identity: a stockctl.toml carrying `[execd_task]` beside a
    // manifest without it is refused, so a task never runs execd under the paper exemption.
    if options.adopted
        && options.execd_role == ExecdRole::Shadow
        && !deployment.paper_identity_required()
    {
        return Err(HostError::Contract(
            "--stockctl-config starts the Shadow / paper execd only where host_deployment.json \
             declares the isolated service identity",
        ));
    }
    let paper_permitted = paper_declared && deployment.permits_paper_credentials();
    // An adopted execd — the live execd, the isolated paper execd: one rule over both roles —
    // runs as its own account, which cannot list the scheduled-task store, so its cold-boot
    // inventory is the one the elevated stockctl took and handed down into the runtime's state
    // directory before it ran this task (`supervisor::handoff`): judged by the same verify and
    // the same observation_max_age_ns at the cutover below and on every host sample, written
    // by the runtime principal host_deployment.json pins (or SYSTEM, Administrators,
    // TrustedInstaller) alone, taken on this host. Absent, incomplete, stale, foreign or
    // writable refuses the boot at the cutover below with EXECD_INVENTORY_HANDOFF_<reason>; it
    // never falls back to its own scan. A spawned execd takes its own scan, as it always has.
    let deployment = if options.adopted {
        let runtime_state = options.shared_state.as_deref().ok_or(HostError::Contract(
            "an adopted execd's cold-boot inventory is handed down into the runtime's state \
             directory: --shared-state PATH",
        ))?;
        let runtime_sid = match options.execd_role {
            ExecdRole::Live => deployment
                .live_identity_pin()
                .map(|pin| pin.runtime_sid.clone()),
            ExecdRole::Shadow => deployment
                .paper_identity_pin()
                .map(|pin| pin.runtime_sid.clone()),
        };
        deployment.with_inventory_handoff(runtime_state, runtime_sid)?
    } else {
        deployment
    };
    deployment.verify_rollback()?;
    // THE cutover step, before any SQLite file exists: a live legacy daemon, an autostart
    // residue or an unflat legacy book refuses the boot instead of latching the Python fence
    // out from under a running old runner. Already cut over = the marker matches = no-op.
    deployment.cutover(now.unix_ns)?;
    open_stages.mark("host_cutover");
    // The lease heartbeat runs on its own thread from the instant the lease is
    // claimed, on this process's monotonic frame: the open's own integrity and
    // recovery reads, the runner's boot and a heavy tick hold this loop for
    // seconds, and a lease renewed only between two loop steps aged past the
    // self-fence while the process still held it (`LEASE_HEALTH_FAILED` at the
    // first real cutover, 2026-09-27; after the 2026-09-29 reboot the open
    // alone was long enough, so the keeper no longer waits for it to return).
    let mut host = HostService::open_keeping_lease(
        &options.directory,
        kind,
        &options.session,
        now,
        LeasePolicy::DEFAULT,
        IPC_TIMEOUT_NS,
        OsClock(origin),
        &mut |stage| open_stages.mark(stage),
    )?;
    host.select_release(deployment.compatibility())?;
    // The whole-file integrity read on its own thread and read-only connection
    // (`service/integrity.rs`): run on every host sample on this loop it held the
    // loop 5 s warm and 100-125 s cold on the 2.19 GB execd file (2026-09-30/10-01),
    // and the peer timed out behind it. A failed check still fences; a check that
    // has not passed recently enough withdraws readiness without fencing.
    host.watch_integrity(OsClock(origin))?;
    // The live execd's durable session, before its first connection.
    if live_transport.is_some() {
        let at = clock.sample()?;
        host.enable_live_link(at)?;
    }
    // A failing first sample is NOT a startup failure: an absent execd, a shrinking disk or a
    // rollback whose procedure is unproven must leave the service running, read-only and not
    // READY. The refusal code is on the snapshot (`fault`), which is why it is not returned.
    // OPS-17 / IN-0014 P0-6: the authoritative time source. It runs on its own
    // thread from the boot onward — the first measurement is taken immediately
    // and then once per sample interval — because a blocking socket read must
    // never be on the tick that renews the lease and that OPS-15 measures. Until
    // the first answer arrives the clock is UNKNOWN and new risk is blocked;
    // that is the boot-with-stable-skew gate and it is deliberately fail-closed.
    //
    // Only the runtime runs it: `submit_execution_plan` is the one admission
    // point for new risk and it belongs to the runtime. Execd drives intents
    // that are already durably admitted and reserved, so gating it would strand
    // them, which is exactly what the admission-point block exists to avoid.
    let clock_sync = deployment.clock_sync().clone();
    let clock_sync_worker = match kind {
        ServiceKind::Runtime => Some(crate::clock_sync::ClockSyncWorker::spawn(
            crate::clock_sync::ClockSyncProbe::new(clock_sync.clone()),
            origin,
        )),
        ServiceKind::Execd | ServiceKind::Surface => None,
    };
    let mut observed_at = now.monotonic_ns;
    let _ = observe(&mut host, &deployment, now);
    let mut observed_connected = host.snapshot().execution_connected;
    let resample_ns = (deployment.max_age_ns() / 4).max(TICK.as_nanos() as i64);
    // An adopted live execd's requests and health travel its control pipe;
    // every other process keeps stdin/stdout.
    let (mut input, control_output) = match &control {
        Some(control) => {
            let (input, output) = control_pipe(control)?;
            (input, Some(output))
        }
        None => (commands(), None),
    };
    // The runtime's declared paper accounts (`shadow_config::RunnerPaper`),
    // stepped before each runner tick; `None` for a Shadow-only deployment.
    let mut runner_paper: Option<crate::shadow_config::RunnerPaper> = None;
    // The Shadow runner (runtime) or venue (execd), after open, cutover and
    // the clock-sync worker, at a fresh instant: every host call so far was
    // made at `now`, and the host refuses a monotonic step back.
    let mut evidence = match (&shadow, boot) {
        (Some(config), _) if kind == ServiceKind::Runtime => {
            let at = clock.sample()?;
            let release = deployment.compatibility().release_identity;
            let mut stage = BootStages::new(origin);
            // The declared paper accounts (`shadow_config::RunnerPaper`): those
            // whose ledger is open are planned from the boot; the others are left
            // out with their reason until the broker's first usable cash opens
            // them. A Shadow-only deployment declares none: the boot is
            // `Runner::boot_traced`'s.
            let mut paper = None;
            let mut runner = shadow_boot(
                "runner",
                config.initialize_accounts(&mut host, at).and_then(|()| {
                    stage.mark("accounts");
                    let declared = config.runner_paper(&host, &options.directory, at)?;
                    let mut runner_config = config.runner_config(&release, at)?;
                    // The past sessions' regular totals are cached beside the
                    // runtime's state (`composition::regular_sessions`).
                    runner_config.derivations.regular_cache =
                        Some(options.directory.join("regular_sessions"));
                    stage.mark("config");
                    let booted = Runner::boot_with_paper(
                        &mut host,
                        runner_config,
                        declared.boot_accounts(),
                        at,
                        &mut |name| {
                            stage.mark(name);
                        },
                    )?;
                    paper = Some(declared);
                    Ok(booted)
                }),
            )?;
            // The display valuation only: the decision side keeps attributing
            // an instrument by the views it arrived on.
            runner.place_instruments(config.instrument_markets());
            // The deployment's universe and its morning refresh (C1-4): the ranked names outside
            // it name the session it was resolved through, and a refresh the restart has not
            // taken is reported (`UNIVERSE_REFRESH_PENDING`).
            if let Some(diff_file) = universe_diff_file.clone() {
                runner.set_universe_refresh(crate::composition::runner::UniverseRefresh {
                    as_of: config.universe_as_of().clone(),
                    diff_file,
                    booted_sha256: config.sha256().to_owned(),
                });
            }
            // The gate preview the candidates' day rows keep for the desk
            // (`composition::gate_preview`, parity 5; FIX-1025 E9): never a decision;
            // off when the file says `runner.gate_preview_every_s = 0`.
            runner.set_gate_preview(config.gate_preview()?);
            // The planning pass's selection (FIX-1021 A3, `runner.resting`).
            runner.set_resting_policy(config.resting_policy().clone());
            // The daily loss limit (owner 2026-10-21, `runner.daily_loss_limit_pct`).
            runner.set_daily_loss_limit(config.daily_loss_ppm());
            // Every graded card, A to D, into the analysis lake's `card_day` (정민님 2026-11-03):
            // this serving runner's only, never a probe's.
            runner.keep_card_day();
            // SB-47 part 2: why a name's minute lane is missing — the collector's
            // placement beside the runtime's health; the tape's minutes where the lanes
            // take the tape, the socket's coverage in the book's lake elsewhere.
            runner.set_lane_causes(crate::composition::lane_cause::LaneCauseSources {
                collector_health: options
                    .directory
                    .join(crate::observability::HEALTH_DIR)
                    .join(crate::supervisor::health::COLLECTOR_FILE),
                coverage: config.quotes_lake(),
                tape_markets: config.tape_lane_markets(),
            });
            // The declared live accounts (`[[live]]`, STAGE-BOUNDARIES §9-1, §9-5): planned and
            // declared live only with the live link open — without it a live account's plans
            // would go to the execd that holds no live venue. Each is admitted alone: one
            // refused is said on the boot line, never the boot's nor another's.
            let mut live_admitted: Vec<String> = Vec::new();
            let mut live_refused: Vec<serde_json::Value> = Vec::new();
            if host.live_link_enabled() {
                let at = clock.sample()?;
                for (account_id, prepared) in config.runner_live(&mut host, at) {
                    match prepared.and_then(|account| runner.admit_live(&host, account, at)) {
                        Ok(()) => live_admitted.push(account_id),
                        Err(error) => live_refused.push(serde_json::json!({
                            "account_id": account_id, "reason": error.to_string(),
                        })),
                    }
                }
                host.declare_live_accounts(live_admitted.iter().cloned());
                // Their ON terms (§9-2): a `LIVE_ENABLE` of an account not admitted here is
                // refused `LIVE_ACCOUNT_UNDECLARED`.
                host.declare_live_on(
                    config
                        .live_venues()
                        .iter()
                        .filter(|live| live_admitted.contains(&live.account_id))
                        .filter_map(|live| {
                            let declared = crate::live_on::LiveDeclared {
                                venue: live.venue.clone(),
                                declaration_sha256: live.declaration_sha256()?,
                                cash_validity_ns: i64::try_from(live.cash_validity_ms)
                                    .ok()?
                                    .checked_mul(1_000_000)?,
                                market: live.market,
                            };
                            Some((live.account_id.clone(), declared))
                        }),
                );
            }
            // Each broker account's cost schedule (owner 2026-10-28): its handoffs carry it, so
            // an unnamed step of its orders — shares only the broker's daily-order row counted
            // — is charged the schedule's fee, as its venue charges a named fill.
            host.declare_account_fees(runner.broker_account_fees());
            let mut booted = serde_json::json!({
                "event": "SHADOW_RUNNER_BOOTED", "config_sha256": config.sha256(),
                "release_identity": release, "tick_seq": runner.tick_seq(),
                "issued_seq": runner.issued_seq(),
                "daily_restated": runner.restated_daily(),
            });
            if !config.live_venues().is_empty() {
                // `linked: false` = LIVE_ACCOUNTS_UNLINKED: declared, neither planned nor declared.
                booted["live"] = serde_json::json!({
                    "linked": host.live_link_enabled(),
                    "admitted": live_admitted, "refused": live_refused,
                });
            }
            if let Some(paper) = paper.as_ref().filter(|paper| paper.declared()) {
                let statuses = paper.statuses();
                booted["paper"] = serde_json::json!(
                    statuses
                        .iter()
                        .filter(|status| status.reason_code.is_none())
                        .map(|status| &status.account_id)
                        .collect::<Vec<_>>()
                );
                booted["paper_excluded"] = serde_json::json!(
                    statuses
                        .iter()
                        .filter_map(|status| status.reason_code.map(|code| serde_json::json!({
                            "account_id": status.account_id, "reason_code": code,
                        })))
                        .collect::<Vec<_>>()
                );
            }
            eprintln!("{booted}");
            runner_paper = paper.filter(crate::shadow_config::RunnerPaper::active);
            for (name, provenance) in runner.daily_feeds() {
                daily_feed_line(&name, &provenance);
            }
            Evidence::Runner {
                runner: Box::new(runner),
                budget: config.budget(),
            }
        }
        // Execd's broker conditions, from the venues' books once the venue
        // has stepped (`VenueReadiness`).
        (Some(_), _) if kind == ServiceKind::Execd => Evidence::Venue(VenueReadiness::new()),
        (_, Some(boot)) => Evidence::Boot(Box::new(
            RuntimeComposition::new(boot, now)
                .map_err(|e| HostError::Composition(e.to_string()))?,
        )),
        _ => Evidence::Absent,
    };
    // The runner's display facts for the desk — heartbeat, marks and
    // valuation, No-Trade forward outcomes (`composition::valuation`).
    let mut display = matches!(evidence, Evidence::Runner { .. })
        .then(|| crate::composition::valuation::DisplayPublisher::new(std::process::id()));
    // The runner's HOT demand, for the collector (`composition::hot_set`).
    let mut hot_demand = matches!(evidence, Evidence::Runner { .. }).then(|| {
        crate::composition::hot_set::HotSetPublisher::new(
            &options.directory,
            format!("stock-runtime:{}", std::process::id()),
        )
    });
    let mut paper_log = PaperVenueLog::new();
    let mut paper_file = None;
    // The live role's status file, log and backup-stop producer
    // (`crate::live_config`); `None` in every other process.
    let mut live_log = LiveVenueLog::new();
    let mut live_file: Option<LiveStatusFile> = None;
    let mut live_protection: Option<LiveProtectionReader> = None;
    // T2.3: the disabled paper accounts' runtime lots (`ShadowExecd::note_disabled_paper_lots`).
    let mut paper_lots: Option<HeldLotsReader> = None;
    let mut shadow_execd = match shadow {
        Some(config) if kind == ServiceKind::Execd && options.execd_role == ExecdRole::Live => {
            let config_sha256 = config.sha256().to_owned();
            // The runtime's state directory, read only: its kill rows, its HOT
            // demand, the owner's ON (`human.sqlite`) and the lots the backup
            // stops protect. This execd's own directory holds its execution
            // file, its lock and its status file, and nothing of the runtime's.
            let shared = options.shared_state.clone().ok_or(HostError::Contract(
                "the live execd role reads the runtime's state directory: --shared-state PATH",
            ))?;
            // A Toss env file is read only where the deployment declares the
            // isolated service identity or 정민님's same-principal release — the
            // paper exemption alone never covers live keys — and only by a
            // build with the client; otherwise every
            // live venue is DISABLED with that code and nothing is read.
            let ownership_ok = deployment.permits_live_credentials();
            // Declared is not held (HIGH-1): no venue opens unless the process
            // token is the live execd's own principal — the one the command line
            // names and host_deployment.json pins (re-audit 1c).
            let identity = crate::live_config::live_identity(
                live_sid.as_ref().map(|(execd_sid, runtime_sid)| {
                    crate::live_config::DeclaredLiveIdentity {
                        execd_sid: execd_sid.as_str(),
                        runtime_sid: runtime_sid.as_str(),
                    }
                }),
                deployment.live_identity_pin(),
            );
            if let Err(why) = &identity {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": crate::live_config::LIVE_IDENTITY_MISMATCH, "detail": why,
                    })
                );
            }
            // Re-audit 1b: every input that decides what this process does may
            // be written by SYSTEM, Administrators, TrustedInstaller and the
            // runtime principal host_deployment.json pins alone — its own image
            // and directory, stockctl.toml, the shadow config, the manifest, the
            // runtime's human.sqlite and runtime.sqlite and their directory —
            // or no venue opens (LIVE_INPUT_WRITABLE, the path and principal
            // named).
            let inputs = match (deployment.live_identity_pin(), shadow_path.as_deref()) {
                (Some(pin), Some(shadow_file)) => std::env::current_exe()
                    .map_err(|error| format!("this process's image cannot be named: {error}"))
                    .and_then(|image| {
                        crate::live_config::live_inputs_unwritable(
                            &crate::live_config::live_inputs(
                                &image,
                                options.stockctl_config.as_deref(),
                                shadow_file,
                                &options.deployment,
                                &shared,
                            ),
                            &pin.runtime_sid,
                        )
                    }),
                _ => Err(
                    "no live_identity pin or no shadow config: the inputs cannot be judged"
                        .to_string(),
                ),
            };
            if let Err(why) = &inputs {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": crate::live_config::LIVE_INPUT_WRITABLE, "detail": why,
                    })
                );
            }
            // The release 정민님 recorded (live and runtime one user) is stamped on every
            // live declaration: a declaration apart from the manifest opens nothing.
            let release = crate::live_config::same_principal_bound(
                deployment.live_same_principal(),
                config.live_venues(),
            );
            let mut opener = crate::live_config::live_opener(
                ownership_ok,
                release,
                identity,
                inputs,
                crate::live_config::LiveOpenerContext {
                    runtime_sid: deployment
                        .live_identity_pin()
                        .map(|pin| pin.runtime_sid.clone()),
                    state_dir: Some(options.directory.clone()),
                },
            );
            // An ON is ON for the declaration it was given for (safety audit
            // MED): the reader knows each live account's as this execd runs it.
            let declarations: Vec<(String, String)> = config
                .live_venues()
                .iter()
                .filter_map(|live| {
                    live.declaration_sha256()
                        .map(|digest| (live.account_id.clone(), digest))
                })
                .collect();
            let approval: std::sync::Arc<dyn crate::execution::live_approval::LiveApprovalSource> =
                std::sync::Arc::new(
                    crate::execution::live_approval::HumanApprovalReader::in_state_dir(&shared)
                        .with_declarations(declarations),
                );
            // Check 1 reads each live account's kill from the runtime's rows,
            // as the Shadow and paper accounts' are read.
            let kills: std::sync::Arc<dyn crate::execution::KillSource> =
                std::sync::Arc::new(crate::execution::RuntimeKillReader::new(
                    shared.join(crate::packages::RUNTIME_DATABASE),
                ));
            let accounts: Vec<String> = config
                .live_venues()
                .iter()
                .map(|live| live.account_id.clone())
                .collect();
            // Broker holdings are reconciled across the capital actions of the same
            // committed ledger the runtime applies to its lots (LIVE-12), as the paper
            // execd's are: a live account at each action's ex-date (the Shadow book's
            // boundary, no settlement entry) — when the Toss holding moves is not
            // observed yet, and a skew is named (`CA_NOT_YET_REBASED`) and fail-closed
            // for adds. An unreadable lake is `CA_LEDGER_UNREADABLE`, never a pass.
            host.enable_share_actions(
                config.lake_root().to_path_buf(),
                std::collections::BTreeMap::new(),
            );
            let at = clock.sample()?;
            let execd = shadow_boot(
                "venue",
                ShadowExecd::open_live(config, &host, at, opener.as_mut(), &approval, ownership_ok),
            )?
            .following_demand(&shared)
            .reading_kills(kills);
            drop(opener);
            let statuses = execd.live_status(at);
            let (live, disabled): (Vec<_>, Vec<_>) = statuses
                .iter()
                .partition(|status| status.reason_code.is_none());
            if let Evidence::Venue(readiness) = &mut evidence {
                readiness.mode_loaded(format!(
                    "LIVE_VENUE_OPENED config {config_sha256}: session {:?}, live {:?}, live disabled {:?}",
                    execd.session(),
                    live.iter().map(|status| &status.account_id).collect::<Vec<_>>(),
                    disabled
                        .iter()
                        .map(|status| (&status.account_id, status.reason_code))
                        .collect::<Vec<_>>(),
                ));
            }
            host.note_broker_write(statuses.iter().any(|status| status.order_capability));
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "LIVE_EXECD_OPENED", "config_sha256": config_sha256,
                    "session": execd.session(),
                    "live": live.iter().map(|status| &status.account_id).collect::<Vec<_>>(),
                    "live_disabled": disabled
                        .iter()
                        .map(|status| serde_json::json!({
                            "account_id": status.account_id, "reason_code": status.reason_code,
                        }))
                        .collect::<Vec<_>>(),
                })
            );
            let lines = live_log.step(&statuses, at).unwrap_or_else(|_| {
                eprintln!("live venue status log line refused");
                Vec::new()
            });
            lines.iter().for_each(|line| eprintln!("{line}"));
            let mut file = LiveStatusFile::new(&options.directory);
            if let Some(line) = file.step(&statuses, true, at) {
                eprintln!("{line}");
            }
            // Re-audit 4: what a forced stop left working is stated once; the
            // venues restate every working order from its own row (seat).
            if let Some(line) =
                crate::live_config::adopt_forced_stop(&options.directory, at.unix_ns)
            {
                eprintln!("{line}");
            }
            live_file = Some(file);
            live_protection = Some(LiveProtectionReader::new(
                shared.join(crate::packages::RUNTIME_DATABASE),
                accounts,
            ));
            Some(execd)
        }
        Some(config) if kind == ServiceKind::Execd => {
            let config_sha256 = config.sha256().to_owned();
            // Every declared paper venue's broker I/O is opened here — its env file read by
            // the path the config names, nothing else — and nowhere else. A build without
            // the order sender, or a deployment with neither the isolated service identity
            // nor 대표님's paper identity exemption, reads no env file: every declared venue
            // is DISABLED with that code.
            let mut refusing;
            // Declared is not held (item A, the live execd's HIGH-1 rule): where the
            // deployment declares the isolated service identity, a paper venue opens
            // only if this process runs as execd's own declared principal - never as
            // the runtime's - and its command line names the principals
            // host_deployment.json pins (owner decision 7: its task starts it as that
            // account, stockctl adopts it).
            let paper_identity =
                (paper_permitted && deployment.paper_identity_required()).then(|| {
                    crate::shadow_config::paper_identity(
                        paper_sids.as_ref().map(|(execd_sid, _)| execd_sid.as_str()),
                        paper_sids
                            .as_ref()
                            .map(|(_, runtime_sid)| runtime_sid.as_str()),
                        deployment.paper_identity_pin(),
                    )
                });
            if let Some(Err(why)) = &paper_identity {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": crate::shadow_config::PAPER_IDENTITY_MISMATCH, "detail": why,
                    })
                );
            }
            // Held, the isolation's opener reads an env file only when it is private to
            // that principal, SYSTEM and Administrators (PAPER_ENV_EXPOSED, the live execd's
            // env_file_private) - at every open, not only at step p. Without the isolation
            // (the paper identity exemption) the opener is the one it always was.
            let mut kis = match &paper_identity {
                Some(Ok(execd_sid)) => KisPaperOpener::private_to(execd_sid.clone()),
                _ => KisPaperOpener::new(),
            };
            // The runtime's directory: `--shared-state` when execd runs in its own
            // (item A), else execd's, the same one.
            let runtime_state = options
                .shared_state
                .clone()
                .unwrap_or_else(|| options.directory.clone());
            // And its inputs (owner decision 7, the live execd's re-audit 1b rule and
            // check): its image and directory, the stockctl.toml its task names, the
            // shadow config, the manifest, runtime.sqlite and the runtime's directory
            // writable by SYSTEM, Administrators, TrustedInstaller and the pinned
            // runtime principal alone, or no paper venue opens (PAPER_INPUT_WRITABLE,
            // the path and principal named). Held where the isolation is declared.
            let paper_inputs =
                (paper_permitted && deployment.paper_identity_required()).then(|| {
                    match (deployment.paper_identity_pin(), shadow_path.as_deref()) {
                        (Some(pin), Some(shadow_file)) => std::env::current_exe()
                            .map_err(|error| {
                                format!("this process's image cannot be named: {error}")
                            })
                            .and_then(|image| {
                                crate::live_config::live_inputs_unwritable(
                                    &crate::live_config::paper_inputs(
                                        &image,
                                        options.stockctl_config.as_deref(),
                                        shadow_file,
                                        &options.deployment,
                                        &runtime_state,
                                    ),
                                    &pin.runtime_sid,
                                )
                            }),
                        _ => Err("no paper_identity pin or no shadow config: the inputs \
                                  cannot be judged"
                            .to_string()),
                    }
                });
            if let Some(Err(why)) = &paper_inputs {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": crate::shadow_config::PAPER_INPUT_WRITABLE, "detail": why,
                    })
                );
            }
            let opener: &mut dyn PaperBrokerOpener = if !PAPER_ORDER_LINKED {
                refusing = RefusingPaperOpener(PaperOpenRefused::new(
                    PAPER_ORDER_FEATURE_ABSENT,
                    "this stock-execd was built without the kis-paper-order feature",
                ));
                &mut refusing
            } else if !paper_permitted {
                refusing = RefusingPaperOpener(PaperOpenRefused::new(
                    PAPER_ISOLATION_REQUIRED,
                    "the deployment declares neither the isolated service identity a \
                     credential-holding execd needs nor the paper identity exemption",
                ));
                &mut refusing
            } else if let Some(Err(why)) = &paper_identity {
                refusing = RefusingPaperOpener(PaperOpenRefused::new(
                    crate::shadow_config::PAPER_IDENTITY_MISMATCH,
                    why.clone(),
                ));
                &mut refusing
            } else if let Some(Err(why)) = &paper_inputs {
                refusing = RefusingPaperOpener(PaperOpenRefused::new(
                    crate::shadow_config::PAPER_INPUT_WRITABLE,
                    why.clone(),
                ));
                &mut refusing
            } else {
                &mut kis
            };
            // Broker holdings are reconciled across the capital actions of the same
            // committed ledger the runtime applies to its lots (LIVE-12) — a paper
            // account's on its contest's settlement profile, by its market's calendar
            // (readiness follow-up ⑥).
            let mut settlements = std::collections::BTreeMap::new();
            for paper in config.paper_venues() {
                // An account in no contest (US paper) settles no capital action here: its
                // holdings are the broker's own (`[U]` KIS 모의 US corporate actions).
                let Some(contest) = paper.contest.as_deref() else {
                    continue;
                };
                let profile = crate::execution::kis_venue::contest_settlement(contest)
                    .ok_or(HostError::Contract(
                        "a paper account's contest states no capital-action settlement",
                    ))?;
                let calendar = config
                    .market_calendar(paper.market)
                    .ok_or(HostError::Contract(
                        "a paper account's market has no calendar to settle capital actions by",
                    ))?;
                settlements.insert(
                    paper.account_id.clone(),
                    crate::execution::share_actions::AccountSettlement { profile, calendar },
                );
            }
            host.enable_share_actions(config.lake_root().to_path_buf(), settlements);
            let at = clock.sample()?;
            // Check 1 re-reads each account's kill switch from the runtime's own
            // rows right before a send (ARCHITECTURE §5-2: one row per account,
            // written by the runtime alone) — the paper accounts' as the Shadow
            // ones' (plan/LIVE.md LIVE-13), in the runtime's directory above.
            let kills: std::sync::Arc<dyn crate::execution::KillSource> =
                std::sync::Arc::new(crate::execution::RuntimeKillReader::new(
                    runtime_state.join(crate::packages::RUNTIME_DATABASE),
                ));
            let execd = shadow_boot("venue", ShadowExecd::open(config, &host, at, opener))?
                .following_demand(&runtime_state)
                .reading_kills(kills)
                .keeping_paper_day_cash(&options.directory);
            drop(kis);
            let statuses = execd.paper_status(at);
            let (paper, disabled): (Vec<_>, Vec<_>) = statuses
                .iter()
                .partition(|status| status.reason_code.is_none());
            // SB-48 D-6: the execution modes are loaded — execd may become READY.
            if let Evidence::Venue(readiness) = &mut evidence {
                readiness.mode_loaded(format!(
                    "SHADOW_VENUE_OPENED config {config_sha256}: session {:?}, paper {:?}, paper disabled {:?}",
                    execd.session(),
                    paper.iter().map(|status| &status.account_id).collect::<Vec<_>>(),
                    disabled
                        .iter()
                        .map(|status| (&status.account_id, status.reason_code))
                        .collect::<Vec<_>>(),
                ));
            }
            host.note_broker_write(statuses.iter().any(|status| status.order_capability));
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "SHADOW_VENUE_OPENED", "config_sha256": config_sha256,
                    "session": execd.session(), "watched": execd.driver().watched().len(),
                    "paper": paper.iter().map(|status| &status.account_id).collect::<Vec<_>>(),
                    "paper_disabled": disabled
                        .iter()
                        .map(|status| serde_json::json!({
                            "account_id": status.account_id, "reason_code": status.reason_code,
                        }))
                        .collect::<Vec<_>>(),
                })
            );
            let lines = paper_log.step(&statuses, at).unwrap_or_else(|_| {
                eprintln!("paper venue status log line refused");
                Vec::new()
            });
            lines.iter().for_each(|line| eprintln!("{line}"));
            let mut file = PaperStatusFile::new(&options.directory, paper_declared);
            if let Some(line) = file.step(&statuses, at) {
                eprintln!("{line}");
            }
            paper_file = Some(file);
            // T2.3: a disabled paper venue's account — the runtime's open lots of
            // it, read every few seconds from its rows as the live role's are,
            // state what no protective sell of this execd can reach.
            let unprotected = execd.disabled_paper_accounts();
            if !unprotected.is_empty() {
                paper_lots = Some(HeldLotsReader::held(
                    runtime_state.join(crate::packages::RUNTIME_DATABASE),
                    unprotected,
                ));
            }
            Some(execd)
        }
        _ => None,
    };
    // What execd holds from here on: an opened paper venue keeps its credentials, and the
    // ownership is judged so in every host sample (`CredentialOwnership::with_paper_venues`).
    let deployment = deployment
        .with_paper_venues(shadow_execd.as_ref().is_some_and(ShadowExecd::paper_opened))?
        .with_live_venues(shadow_execd.as_ref().is_some_and(ShadowExecd::live_opened))?;
    // The last failure logged per Shadow stage, and the last rollover: each is
    // logged once per episode.
    let (mut runner_fault, mut rollover_fault, mut driver_fault) = (None, None, None);
    // The §2 gates' verdicts already in the log: each once.
    let mut runner_log_memo = crate::shadow_config::RunnerLogMemo::default();
    // When execd's driver stall was last logged (monotonic ns), while it lasts.
    let mut stall_logged_mono: Option<i64> = None;
    let mut paper_fault = None;
    let mut last_rollover = None;
    let mut execd_log = ExecdLog::new();
    let mut stop = Stop(false);
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    let mut transport = transport;
    let mut generation = None;
    let mut parked: Option<PipeEvent> = None;
    // The live execd's connection (§9-5), beside the primary's.
    let mut live_transport = live_transport;
    let mut live_generation = None;
    let mut live_parked: Option<PipeEvent> = None;
    let mut live_sent_through = 0;
    let mut live_last_ping = now.monotonic_ns;
    let mut sent_through = 0;
    let mut last_ping = now.monotonic_ns;
    let mut transport_visit = Instant::now();
    let mut previous = String::new();
    let output = match control_output {
        Some(output) => output,
        None => health_output(),
    };
    // OPS-15: only the runtime writer owns telemetry. Every process boot is its own
    // sample series (`session:boot`): the soak reducer requires one boot with
    // sequence numbers from zero, monotonic time restarts with the process, and a
    // release upgrade or host move must never refuse a boot. Alert dedup state is
    // durable and restored across boots.
    let mut telemetry: Option<Telemetry> = match kind {
        ServiceKind::Runtime => {
            let release = deployment.compatibility().release_identity;
            let boot_id = format!("{}-{}", std::process::id(), now.unix_ns);
            let sampler = crate::observability::Sampler::new(
                &options.directory,
                &format!("{}:{boot_id}", options.session),
                &release,
                &host_fingerprint(),
                &boot_id,
                SAMPLE_INTERVAL_NS,
            )?;
            let mut alerter = crate::observability::SlaAlerter::new();
            alerter.restore(&host.alerts()?)?;
            Some((sampler, alerter, std::collections::VecDeque::new()))
        }
        ServiceKind::Execd | ServiceKind::Surface => None,
    };
    // DESK-1101 P3-1: the heavy work's pacers — the runner's tick, the readiness sweep it holds
    // the statements of, execd's venue step — and whether work arrived since the heavy work last
    // ran.
    let (mut tick_pacer, mut sweep_pacer, mut venue_pacer) = (
        IdlePacer::default(),
        IdlePacer::default(),
        IdlePacer::default(),
    );
    let mut held_readiness: Option<Vec<ConditionStatement>> = None;
    let mut work_arrived = false;
    loop {
        tokio::select! {
            result = &mut signal, if !stop.0 => { result?; stop.0 = true; },
            _ = interval.tick() => {},
        }
        // A late interval tick is ready at once, so back-to-back long steps
        // (a runner catching up on the full board) never gave the tasks on this
        // thread a turn. The execution pipe worker (`pipe_worker`) and the human
        // pipe's listener (`HumanServer::start`) have their own threads; this
        // loop only takes what they queued.
        tokio::task::yield_now().await;
        // Frames the pipe worker took off the connection while this loop was
        // busy wait in its queue, and the step below judges the peer timeout
        // before the transport block takes them: their arrival is the peer's
        // liveness, not the instant this loop gets to them.
        if let (Some(transport), Some(epoch)) = (transport.as_ref(), generation)
            && let Some(arrived) = transport.arrived(epoch)
        {
            host.note_peer_traffic(arrived);
        }
        if let (Some(live), Some(epoch)) = (live_transport.as_ref(), live_generation)
            && let Some(arrived) = live.arrived(epoch)
        {
            host.note_live_peer_traffic(arrived);
        }
        let step_started = Instant::now();
        // The runner's readiness sweep (the composition's whole-board freshness tick) is paced
        // with the runner's tick; the host step itself runs every iteration.
        let sweep = match &evidence {
            Evidence::Runner { runner, .. } => {
                let at = clock.sample()?;
                sweep_pacer.due(
                    at.monotonic_ns,
                    runner_idle_facts(&host, runner, at, work_arrived),
                )
            }
            _ => true,
        };
        let stepped = host.step(
            &mut clock,
            &mut stop,
            &mut PacedReadiness {
                evidence: &mut evidence,
                held: &mut held_readiness,
                reuse: !sweep,
            },
        );
        slow_section(kind, "host_step", step_started);
        loop_stage(&mut telemetry, "loop.host_step", step_started);
        let snapshot = match stepped {
            Ok(snapshot) => snapshot,
            Err(error) => {
                output.publish(serde_json::to_string(&host.snapshot())?);
                return Err(error);
            }
        };
        if snapshot.lifecycle_state == ServiceState::Stopped {
            output.publish(serde_json::to_string(&snapshot)?);
            return Ok(());
        }
        let mut now = clock.sample()?;
        // Consume whatever the SNTP thread produced since the last tick. A
        // failure carries its reason code onto the health document; it does not
        // discard the held measurement, which ages into STALE by itself.
        if let Some(worker) = clock_sync_worker.as_ref()
            && let Some(sample) = worker.latest()
        {
            if let Err(reason) = &sample {
                eprintln!("clock sync unavailable: {reason}");
            }
            host.note_clock_sync(sample, &clock_sync, now);
        }
        let telemetry_started = Instant::now();
        if let Some((sampler, alerter, window)) = telemetry.as_mut() {
            let step_elapsed_ns =
                u64::try_from(step_started.elapsed().as_nanos()).unwrap_or(u64::MAX);
            // The runtime's own counts and trace stages, every tick: the
            // stages land in the interval they happened in. An intent still
            // unanswered past the execution deadline is a miss now.
            host.tally_mut().sweep_execution_deadlines(now.monotonic_ns);
            sampler.absorb_host(host.tally_mut());
            if let Some(sample) = sampler.observe(now, &snapshot, step_elapsed_ns) {
                // Observation never stops trading: a failed sample is dropped and the
                // next interval retries. A durable-state failure has already fenced
                // the writer through `storage_result` and shows in the snapshot.
                let from_ns = now.unix_ns - SLA_WINDOW_NS;
                window.push_back(sample);
                while window.front().is_some_and(|s| s.wall_time_ns < from_ns) {
                    window.pop_front();
                }
                let window: &[_] = window.make_contiguous();
                let outcome: Result<()> = (|| {
                    let report = stock_runtime::sla::evaluate_with_producers(
                        window,
                        &stock_runtime::sla::SlaBudget::v3(),
                        &sampler.measured(),
                        &sampler.producers(),
                        now.unix_ns,
                    )
                    .map_err(|e| HostError::Composition(e.to_string()))?;
                    for record in alerter.raise(&report, now.unix_ns)? {
                        host.record_alert(&record)?;
                    }
                    // Execd's driver failing tick after tick, as its health
                    // document states it (lead 46 2026-10-13).
                    if let Some(evidence) =
                        crate::observability::execd_driver_stall(&options.directory)
                    {
                        for record in alerter.raise_fault(
                            crate::observability::EXECD_DRIVER_STALLED,
                            &evidence,
                            now.unix_ns,
                        )? {
                            host.record_alert(&record)?;
                        }
                    }
                    // O-30: risk-reducing broker orders execd has held unsent past a
                    // minute, as its health document states them.
                    if let Some(evidence) =
                        crate::observability::execd_exits_held(&options.directory)
                    {
                        for record in alerter.raise_fault(
                            crate::observability::EXECD_EXITS_HELD,
                            &evidence,
                            now.unix_ns,
                        )? {
                            host.record_alert(&record)?;
                        }
                    }
                    // Paper orders handed to an operator, as execd's paper
                    // status file lists them (SB-48 3(b), lead 46 2026-10-13).
                    if let Some(evidence) =
                        crate::observability::paper_manual_intervention(&options.directory)
                    {
                        for record in alerter.raise_fault(
                            crate::observability::EXECD_PAPER_MANUAL_INTERVENTION,
                            &evidence,
                            now.unix_ns,
                        )? {
                            host.record_alert(&record)?;
                        }
                    }
                    sampler.publish(&options.directory, &report)?;
                    Ok(())
                })();
                if let Err(error) = outcome {
                    eprintln!("telemetry sample dropped: {}", code(&error));
                }
            }
        }
        slow_section(kind, "telemetry", telemetry_started);
        loop_stage(&mut telemetry, "loop.telemetry", telemetry_started);
        #[cfg(windows)]
        if let Some(server) = human.as_mut() {
            // At most one command per tick: console load cannot starve leases.
            // The listener waits `LOOP_REPLY_WAIT` for this answer, which is
            // what bounds how long one tick may take for a console to be
            // answered (`human_ipc::windows`).
            if let Ok(incoming) = server.incoming.try_recv() {
                work_arrived = true;
                server.handle(incoming, &mut host, now)?;
            }
        }
        // Host evidence EXPIRES (`observation_max_age_ns`). Re-sampling well inside that window
        // keeps a stale inventory from passing as current; re-sampling the moment the execution
        // peer connects or drops is what makes the runtime's execution health a live fact rather
        // than whatever it happened to be at boot. A refused sample only withdraws evidence
        // and publishes why on the snapshot; the next accepted one clears that code.
        let connected = host.snapshot().execution_connected;
        if now.monotonic_ns - observed_at >= resample_ns || connected != observed_connected {
            observed_at = now.monotonic_ns;
            observed_connected = connected;
            let observe_started = Instant::now();
            let _ = observe(&mut host, &deployment, now);
            slow_section(kind, "host_observe", observe_started);
            loop_stage(&mut telemetry, "loop.host_observe", observe_started);
        }
        // Every queued HEALTH probe is answered by one snapshot, then at most
        // one other local command per tick: a control flood cannot starve
        // lease/IPC. Taking one command of any kind per tick left the
        // supervisor's 500 ms probes queueing behind a slow loop (1-10 s steps,
        // 2026-09-28): the bounded queue filled, the stdin thread stopped
        // reading, the pipe filled, and stockctl's blocking write to this
        // stdin held its whole main loop — no health, no restarts.
        let mut health_asked = false;
        let mut next = None;
        while let Ok(command) = input.try_recv() {
            if matches!(command, Command::Control(Request::Health)) {
                health_asked = true;
            } else {
                next = Some(command);
                break;
            }
        }
        if health_asked {
            match host.request(Request::Health, now) {
                Ok(snapshot) => output.publish(serde_json::to_string(&snapshot)?),
                Err(_) => eprintln!("control request refused"),
            }
        }
        if let Some(command) = next {
            work_arrived = true;
            match command {
                Command::Control(Request::Reconcile { .. }) => {
                    eprintln!("use stock-human HumanCommand for audited reconciliation");
                }
                Command::Control(request) => match host.request(request, now) {
                    Ok(snapshot) => output.publish(serde_json::to_string(&snapshot)?),
                    Err(_) => eprintln!("control request refused"),
                },
                Command::Data(DataCommand::Data { input }) => match &mut evidence {
                    Evidence::Boot(runtime) => {
                        let refused = runtime
                            .apply(input, now)
                            .map_err(|e| HostError::Composition(e.to_string()))?;
                        // The process consumes exactly the same common-truth
                        // path as the runner; no surface-specific state.
                        let views = runtime
                            .drain(now)
                            .map_err(|e| HostError::Composition(e.to_string()))?;
                        output.publish(serde_json::to_string(&serde_json::json!({
                            "type":"COMMON_TRUTH", "config_hash":runtime.config_hash().map_err(|e| HostError::Composition(e.to_string()))?,
                            "views":views,"backpressured":refused
                        }))?);
                    }
                    // The runner journals every input it applies; a console
                    // input would enter common truth outside the journal.
                    Evidence::Runner { .. } => {
                        eprintln!("data refused: the Shadow runner owns common truth");
                    }
                    Evidence::Venue(_) | Evidence::Absent => {
                        eprintln!("data refused: pinned runtime boot inputs are required");
                    }
                },
            }
        }
        // How long this loop was away from the transport since its last visit:
        // the runner's tick and everything else a step does in between.
        let loop_gap_ms = transport_visit.elapsed().as_millis() as u64;
        transport_visit = Instant::now();
        let transport_started = transport_visit;
        if let Some(transport) = transport.as_mut()
            && let Some(at) = pump_primary(
                &mut PrimaryLink {
                    transport,
                    generation: &mut generation,
                    sent_through: &mut sent_through,
                    last_ping: &mut last_ping,
                    parked: &mut parked,
                },
                &mut host,
                &mut clock,
                TRANSPORT_VISIT_BUDGET,
                false,
                loop_gap_ms,
            )?
        {
            now = at;
        }
        // The live execd's connection, the same protocol on its own session: a
        // refusal or a silence drops this connection alone.
        if let Some(live) = live_transport.as_mut()
            && let Some(at) = pump_live(
                &mut PrimaryLink {
                    transport: live,
                    generation: &mut live_generation,
                    sent_through: &mut live_sent_through,
                    last_ping: &mut live_last_ping,
                    parked: &mut live_parked,
                },
                &mut host,
                &mut clock,
                TRANSPORT_VISIT_BUDGET,
                false,
                loop_gap_ms,
            )?
        {
            now = at;
        }
        slow_section(kind, "transport", transport_started);
        loop_stage(&mut telemetry, "loop.transport", transport_started);
        for link in [transport.as_mut(), live_transport.as_mut()]
            .into_iter()
            .flatten()
        {
            work_arrived |= std::mem::take(&mut link.work_arrived);
        }
        // The Shadow runner's one bounded tick, last: it samples the clock
        // itself, after every host call this iteration made at `now`, and the
        // frames it commits go out on the next iteration's transport step.
        // DESK-1101 P3-1: every iteration unless idle, then once per `IDLE_HEAVY_INTERVAL_NS`.
        if let Evidence::Runner { runner, budget } = &mut evidence
            && tick_pacer.due(
                now.monotonic_ns,
                runner_idle_facts(&host, runner, now, work_arrived),
            )
        {
            work_arrived = false;
            // The paper accounts left out are judged on the newest broker cash
            // first, at a fresh instant: one that opens is planned by this tick.
            if let Some(paper) = runner_paper.as_mut() {
                let at = clock.sample()?;
                match paper.step(&mut host, runner, at) {
                    Ok(lines) => {
                        lines.iter().for_each(|line| eprintln!("{line}"));
                        paper_fault = None;
                    }
                    Err(error) => {
                        if let Err(error) =
                            shadow_failure(error, "paper_accounts", &mut paper_fault)
                        {
                            output.publish(serde_json::to_string(&host.snapshot())?);
                            return Err(error);
                        }
                    }
                }
            }
            let tick_started = Instant::now();
            // The primary execution link pumped inside the tick (RUNNER-LOOP-1020 A2): acks,
            // broker truth and pings keep flowing while the tick runs; the live link waits for
            // the next visit.
            let ticked = runner.tick_with_pump(
                &mut host,
                &mut clock,
                *budget,
                &mut |host: &mut HostService, clock: &mut dyn Clock| {
                    pump_links(
                        &mut Links {
                            primary: transport.as_mut(),
                            primary_state: (
                                &mut generation,
                                &mut sent_through,
                                &mut last_ping,
                                &mut parked,
                            ),
                            live: live_transport.as_mut(),
                            live_state: (
                                &mut live_generation,
                                &mut live_sent_through,
                                &mut live_last_ping,
                                &mut live_parked,
                            ),
                        },
                        host,
                        clock,
                        true,
                    )
                },
            );
            slow_step("runner_tick", tick_started);
            loop_stage(&mut telemetry, "loop.runner_tick", tick_started);
            // Safety audit #7 F3: how the tick ended is what the live
            // take-profit lease is renewed on — the next pings carry it, and
            // a refused or failed tick, or held live frames, renew nothing; nor
            // does a tick whose live account's management call was refused
            // (G3 8th audit A-1 F-C).
            host.note_runner_tick(matches!(
                &ticked,
                Ok(report) if report.refused.is_none() && !report.live_manage_refused
            ))?;
            match ticked {
                Ok(report) => {
                    if let Some((sampler, _, _)) = telemetry.as_mut() {
                        for &elapsed in &report.reaction_ns {
                            sampler.note_reaction(elapsed);
                        }
                        for &elapsed in &report.position_ns {
                            sampler.note_position(elapsed);
                        }
                        for &(stage, elapsed) in &report.stage_ns {
                            sampler.note_stage(stage, elapsed);
                        }
                    }
                    match runner_log_memo.line(&report) {
                        Ok(Some(line)) => eprintln!("{line}"),
                        Ok(None) => {}
                        Err(_) => eprintln!("shadow runner tick log line refused"),
                    }
                    for (name, provenance) in &report.daily_opened {
                        daily_feed_line(name, provenance);
                    }
                    runner_fault = None;
                    if let Some(publisher) = hot_demand.as_mut()
                        && let Some(reason) = publisher.publish(runner, now.unix_ns)
                    {
                        eprintln!("{reason}");
                    }
                    // After the tick and at a fresh instant: the host refuses
                    // a clock that steps back behind the tick's commit.
                    if let Some(display) = display.as_mut() {
                        let at = clock.sample()?;
                        let display_started = Instant::now();
                        // The primary link pumped between the passes (RUNNER-LOOP-1020 A2):
                        // a pass of tens of seconds (the first one after a boot) left execd's
                        // reconnect unanswered.
                        let between: &mut Pump<'_> =
                            &mut |host: &mut HostService, clock: &mut dyn Clock| {
                                pump_links(
                                    &mut Links {
                                        primary: transport.as_mut(),
                                        primary_state: (
                                            &mut generation,
                                            &mut sent_through,
                                            &mut last_ping,
                                            &mut parked,
                                        ),
                                        live: live_transport.as_mut(),
                                        live_state: (
                                            &mut live_generation,
                                            &mut live_sent_through,
                                            &mut live_last_ping,
                                            &mut live_parked,
                                        ),
                                    },
                                    host,
                                    clock,
                                    false,
                                )
                            };
                        for line in display.step_with_pump(
                            runner,
                            &mut host,
                            at,
                            Some((&mut clock as &mut dyn Clock, between)),
                        ) {
                            eprintln!("{line}");
                        }
                        slow_step("display", display_started);
                        loop_stage(&mut telemetry, "loop.display", display_started);
                    }
                }
                Err(error) => {
                    if let Err(error) = shadow_failure(error, "runner", &mut runner_fault) {
                        output.publish(serde_json::to_string(&host.snapshot())?);
                        return Err(error);
                    }
                }
            }
        }
        // Execd's Shadow venue, after the transport work, at the transport's
        // instant: a new session's venue first — a rollover that fails leaves
        // the old venue working — then the driver's bounded step.
        // DESK-1101 P3-1: every iteration unless idle — every market of execd's venues closed,
        // nothing arrived, no order working or awaiting its broker, no frame unacknowledged, no
        // reconcile asked — then once per `IDLE_HEAVY_INTERVAL_NS`.
        if let Some(execd) = shadow_execd.as_mut()
            && venue_pacer.due(now.monotonic_ns, {
                let (steady, in_flight) = host_idle_facts(&host.snapshot());
                IdleFacts {
                    steady,
                    sessions_closed: execd.sessions_closed(now),
                    arrived: work_arrived,
                    in_flight,
                }
            })
        {
            work_arrived = false;
            let venue_started = Instant::now();
            // Re-audit 4: a draining live execd cancels its working BUYs first
            // (protective SELLs keep working), before any stop can end its task
            // — and its take-profit touch orders with them (safety audit #6
            // MED-2): nothing will watch their line, and while they work the
            // lot's backup stop stays reduced.
            if live_role && host.snapshot().lifecycle_state == ServiceState::Draining {
                execd.begin_live_drain();
            }
            // The live role's backup stops: the runtime's lots of each live
            // account, read every few seconds (`LiveProtectionReader`).
            if let Some(reader) = live_protection.as_mut() {
                let (lots, line) = reader.step(now);
                if let Some(line) = line {
                    eprintln!("{line}");
                }
                for (account, lots) in lots {
                    execd.set_live_protection(&account, lots);
                }
            }
            if let Some(reader) = paper_lots.as_mut() {
                let (lots, line) = reader.step(now);
                if let Some(line) = line {
                    eprintln!("{line}");
                }
                for (account, lots) in lots {
                    execd.note_disabled_paper_lots(&account, &lots);
                }
            }
            let rolled = match execd.roll(&host, now) {
                Ok(rollover) => {
                    if let Some(rollover) = rollover
                        && last_rollover.as_ref() != Some(&rollover)
                    {
                        match crate::shadow_config::rollover_log(&rollover) {
                            Ok(line) => eprintln!("{line}"),
                            Err(_) => eprintln!("shadow venue rollover log line refused"),
                        }
                        last_rollover = Some(rollover);
                    }
                    rollover_fault = None;
                    Ok(())
                }
                Err(error) => shadow_failure(error, "venue_rollover", &mut rollover_fault),
            };
            let stepped = rolled.and_then(|()| match execd.tick(&mut host, now) {
                Ok(report) => {
                    // O-30: risk-reducing orders held unsent past a minute, on the health
                    // document for the desk's system status and `execd.exits_held`.
                    host.note_exits_held(report.exits_held.clone());
                    match execd_log.step(&report, now) {
                        Ok(lines) => lines.iter().for_each(|line| eprintln!("{line}")),
                        Err(_) => eprintln!("shadow execd tick log line refused"),
                    }
                    // Each paper venue's own readiness, on change: never part of
                    // the Shadow venues' conditions below.
                    let statuses = execd.paper_status(now);
                    // The live venues' own readiness (the live role's; none in
                    // the Shadow role's execd).
                    let live = execd.live_status(now);
                    host.note_broker_write(
                        statuses.iter().any(|status| status.order_capability)
                            || live.iter().any(|status| status.order_capability),
                    );
                    if let Some(file) = live_file.as_mut() {
                        // The file is restated on its own change test (it keeps the rate), the
                        // line written on what the status says (DESK-1101 P3-5).
                        let changed = match live_log.step_with_file(&live, now) {
                            Ok((lines, changed)) => {
                                lines.iter().for_each(|line| eprintln!("{line}"));
                                changed
                            }
                            Err(_) => {
                                eprintln!("live venue status log line refused");
                                false
                            }
                        };
                        if let Some(line) = file.step(&live, changed, now) {
                            eprintln!("{line}");
                        }
                    }
                    match paper_log.step(&statuses, now) {
                        Ok(lines) => lines.iter().for_each(|line| eprintln!("{line}")),
                        Err(_) => eprintln!("paper venue status log line refused"),
                    }
                    // The file at every read, the line on a change only (FIX-1025 B1(a)).
                    if let Some(line) = paper_file
                        .as_mut()
                        .and_then(|file| file.step(&statuses, now))
                    {
                        eprintln!("{line}");
                    }
                    if stall_logged_mono.take().is_some() {
                        eprintln!(
                            "{}",
                            serde_json::json!({"event": "SHADOW_DRIVER_RECOVERED", "at_ns": now.unix_ns})
                        );
                    }
                    host.note_driver_step(None, now);
                    driver_fault = None;
                    Ok(())
                }
                Err(error) => {
                    // A failure repeated tick after tick is logged once by
                    // `shadow_failure`; the stall is said again every minute
                    // and stands on the health document (2026-10-13).
                    host.note_driver_step(Some((code(&error), detail(&error))), now);
                    if let Some(stall) = host.snapshot().driver_stall.filter(|stall| stall.stalled)
                        && stall_logged_mono.is_none_or(|at| {
                            now.monotonic_ns.saturating_sub(at)
                                >= crate::service::DRIVER_STALL_AFTER_NS
                        })
                    {
                        stall_logged_mono = Some(now.monotonic_ns);
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "event": "SHADOW_DRIVER_STALLED", "code": stall.code,
                                "detail": stall.detail, "since_ns": stall.since_unix_ns,
                                "failed_ticks": stall.failed_ticks, "at_ns": now.unix_ns,
                            })
                        );
                    }
                    shadow_failure(error, "execd_driver", &mut driver_fault)
                }
            });
            slow_section(kind, "execd_venue", venue_started);
            if let Err(error) = stepped {
                output.publish(serde_json::to_string(&host.snapshot())?);
                return Err(error);
            }
            // After the step, so the venues' books hold every answer it gave:
            // execd's whole book against theirs, the evidence of its broker
            // conditions and of the §10 reconcile (every step while draining).
            if let Evidence::Venue(readiness) = &mut evidence {
                let draining = host.snapshot().lifecycle_state == ServiceState::Draining;
                if readiness.due(now, draining) {
                    let book_started = Instant::now();
                    match readiness.note(now, execd.reconcile_book(&host)) {
                        Ok(Some(line)) => eprintln!("{line}"),
                        Ok(None) => {}
                        Err(_) => eprintln!("shadow book reconcile log line refused"),
                    }
                    slow_section(kind, "book_reconcile", book_started);
                }
            }
        }
        let encoded = serde_json::to_string(&host.snapshot())?;
        if encoded != previous {
            output.publish(encoded.clone());
            previous = encoded;
        }
    }
}

/// What `stock-surface.exe` publishes, one JSON document per line, on change
/// and on every `HEALTH` request.
///
/// It carries no timestamp of its own: the document would then change on every
/// tick and "on change" would mean "twenty times a second". When the document
/// was seen is the reader's fact, and `crate::supervisor` already stamps it
/// (`ChildMeta::last_snapshot_ns`).
///
/// Deliberately NOT [`crate::service::Snapshot`]: that document's fields are
/// statements about a durable writer, an execution peer, a lease token and a
/// readiness set this process has none of. Publishing them as `false`/`0` would
/// describe machinery that is absent as machinery that is idle.
#[derive(serde::Serialize)]
struct SurfaceSnapshot {
    /// Always `STOCK_SURFACE`.
    service: ServiceKind,
    /// §8 state. Never `READY` — see [`surface`].
    lifecycle_state: ServiceState,
    /// Whether §8 declares readiness conditions for this service. Read from
    /// [`ServiceKind::required_conditions`] rather than asserted, so wiring
    /// conditions for the surface changes this document by itself.
    readiness_declared: bool,
    /// Identity of the `ReleaseBundle` this process serves.
    release_identity: String,
    /// No broker client is constructed here, and [`Deployment::load`] runs
    /// `CredentialOwnership::verify`, which refuses a manifest that grants this
    /// service broker credentials.
    broker_write_capable: bool,
    /// No execution transport exists for this service: `--pipe` is refused, so
    /// no `crate::service::Wire` frame can reach this process at all.
    execution_connected: bool,
    /// Address of the HTTP/WS read model, or `null` when none is served. Always
    /// `null` for the supervised service: the §14 server runs only as the
    /// standalone `stock-surface serve` mode (`crate::surface_http`), and saying
    /// so is the point of the field.
    read_model_endpoint: Option<String>,
    /// The §10 step this process owes next, once it is draining.
    next_shutdown_step: Option<ShutdownStep>,
}

/// `stock-surface.exe`: the human read model process (`IMP-60` §1).
///
/// It serves one deployment read-only, holds the §10 surface lifecycle
/// ([`ServiceKind::shutdown_steps`]) and publishes one document per change on
/// stdout — the same stdout/stdin contract the other two services use, so
/// `crate::supervisor`'s existing reader consumes it unchanged.
///
/// # What it is not, and why each is a refusal rather than an omission
///
/// * **No durable writer.** `DurableExecution::open` has no file for this
///   service and `HostService::open` refuses it, so no SQLite database is
///   opened and no writer lease is taken. The §10 `RELEASE_LEASE` step
///   therefore completes with nothing to release; when the `human.sqlite`
///   writer is wired, that step gains its content.
/// * **No execution transport.** `--pipe` is refused here, so no execution
///   frame can be addressed to this process.
/// * **No broker capability.** [`Deployment::load`] verifies the manifest's
///   `CredentialOwnership`, which refuses `surface_has_broker_credentials`.
/// * **No cutover.** Latching the Python fence is the authority write of the
///   services that own the databases; a read model must never perform it. This
///   process writes nothing under the authority root.
/// * **No HTTP/WS read model here.** The §14 server is the standalone
///   `stock-surface serve` mode (`crate::surface_http`, selected by the first
///   argument in `bin/stock-surface.rs`); this supervised service binds no
///   endpoint and [`SurfaceSnapshot::read_model_endpoint`] is `null`. An
///   unknown option — `--listen` included — is refused by [`options`], so
///   asking this service for a server fails the boot instead of being ignored.
///
/// READY is unreachable by construction: §8 declares no readiness conditions
/// for this service and `ServiceFsm::observe` refuses to answer for it, so the
/// state stays `STARTING` until an operator drains it. "프로세스 떴음을 Ready
/// 로 간주 금지" is exactly what that refusal exists to enforce.
///
/// Unlike [`run`], the document is written synchronously: the reason the health
/// sink may drop documents there is that a slow reader must never backpressure
/// the tick that renews a lease and drives execution. This process has neither,
/// so nothing here is worth losing a document for.
async fn surface(options: Options) -> Result<()> {
    #[cfg(windows)]
    if options.human.is_some() {
        return Err(HostError::Contract("human commands belong to runtime"));
    }
    if options.boot.is_some() {
        return Err(HostError::Contract("boot inputs belong to runtime"));
    }
    if options.shadow.is_some() {
        return Err(HostError::Contract(
            "the shadow config belongs to runtime and execd",
        ));
    }
    if options.pipe.is_some() {
        return Err(HostError::Contract(
            "the read model has no execution transport",
        ));
    }
    let mut clock = OsClock(Instant::now());
    // Load and verify the deployment, then stop: no cutover, no marker, no file.
    let deployment = Deployment::load(
        &options.directory,
        &options.authority_root,
        &options.deployment,
        ServiceKind::Surface,
    )?;
    // The read model has no host sample to judge its credentials on: it is measured once,
    // here — a broker credential variable (`KIS_PAPER_*` included) in its environment
    // refuses the boot.
    deployment.verify_credentials()?;
    deployment.verify_rollback()?;
    let release_identity = deployment.compatibility().release_identity;
    let readiness_declared = !ServiceKind::Surface.required_conditions().is_empty();
    let mut fsm = ServiceFsm::new(ServiceKind::Surface);
    let mut input = commands();
    let mut interval = tokio::time::interval(TICK);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let signal = tokio::signal::ctrl_c();
    tokio::pin!(signal);
    let mut stopping = false;
    let mut previous = String::new();
    loop {
        let mut asked = false;
        tokio::select! {
            result = &mut signal, if !stopping => { result?; stopping = true; },
            _ = interval.tick() => {},
        }
        let now = clock.sample()?;
        // At most one command per tick, as in every other service loop.
        if let Ok(command) = input.try_recv() {
            match command {
                Command::Control(Request::Health) => asked = true,
                Command::Control(Request::Drain | Request::Stop) => stopping = true,
                Command::Control(Request::Reconcile { .. }) => {
                    eprintln!("the read model reconciles nothing");
                }
                Command::Data(_) => eprintln!("the read model consumes no runtime input"),
            }
        }
        if stopping {
            if fsm.state() != ServiceState::Draining {
                fsm.begin_drain(now.monotonic_ns)?;
            }
            // One §10 step per tick, in the plan's order; the last one stops.
            if let Some(step) = fsm.plan().and_then(|plan| plan.next_step()) {
                fsm.complete_step(step, PendingWork::NONE, now.monotonic_ns)?;
            }
        }
        let document = serde_json::to_string(&SurfaceSnapshot {
            service: ServiceKind::Surface,
            lifecycle_state: fsm.state(),
            readiness_declared,
            release_identity: release_identity.clone(),
            broker_write_capable: false,
            execution_connected: false,
            read_model_endpoint: None,
            next_shutdown_step: fsm.plan().and_then(|plan| plan.next_step()),
        })?;
        if asked || document != previous {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "{document}")?;
            stdout.flush()?;
            previous = document;
        }
        if fsm.state() == ServiceState::Stopped {
            return Ok(());
        }
    }
}

/// One complete host sample: the schema/integrity verdict (the generation read here, the
/// whole-file read the integrity monitor's), the live peer state and the OS inventory. `observe_host` withdraws the previous PASS when this one fails, so a refused
/// sample can only lose readiness, never keep a stale one.
///
/// Both refusal points — the deployment's own (an unproven rollback, an inventory that
/// would not complete) and the host's verification of the sample — are reported through
/// `note_host_sample`, so the reason lands on the snapshot the operator reads instead of
/// only in the `Result` the caller discards.
fn observe(host: &mut HostService, deployment: &Deployment, now: Time) -> Result<()> {
    let storage_verified = host.verify_storage(now).is_ok();
    let connected = host.snapshot().execution_connected;
    let sample = deployment
        .observe(now.unix_ns, connected, storage_verified)
        .and_then(|observation| host.observe_host(observation, now, deployment.max_age_ns()));
    host.note_host_sample(sample.as_ref().err().map(code));
    sample
}

// An absent/slow/broken health consumer cannot backpressure the execution loop.
// Only observational snapshots may be dropped; IPC/outbox never uses this sink.
enum HealthOutput {
    /// stdout, the spawning supervisor's pipe.
    Stdout(std::sync::mpsc::SyncSender<String>),
    /// The adopted live execd's control pipe ([`control_pipe`]).
    Control(mpsc::Sender<String>),
}
impl HealthOutput {
    fn publish(&self, value: String) {
        match self {
            HealthOutput::Stdout(sink) => {
                let _ = sink.try_send(value);
            }
            HealthOutput::Control(sink) => {
                let _ = sink.try_send(value);
            }
        }
    }
}
fn health_output() -> HealthOutput {
    let (send, receive) = std::sync::mpsc::sync_channel::<String>(1);
    std::thread::spawn(move || {
        use std::io::Write;
        // Write through a duplicated OS handle, not Rust's global stdout lock:
        // even process-exit flushing must not wait for a blocked surface sink.
        #[cfg(windows)]
        let handle = {
            use std::os::windows::io::AsHandle;
            std::io::stdout().as_handle().try_clone_to_owned()
        };
        #[cfg(unix)]
        let handle = {
            use std::os::fd::AsFd;
            std::io::stdout().as_fd().try_clone_to_owned()
        };
        let Ok(handle) = handle else {
            return;
        };
        let mut stdout = std::fs::File::from(handle);
        for value in receive {
            if writeln!(stdout, "{value}")
                .and_then(|_| stdout.flush())
                .is_err()
            {
                break;
            }
        }
    });
    HealthOutput::Stdout(send)
}

/// The adopted live execd's control channel (module doc): the telemetry
/// endpoint of its pipe namespace, under the two principals of its execution
/// pipe, carrying the stdin/stdout line protocol one line per frame — a
/// supervisor request in, a health snapshot out. The client must run as the
/// runtime's principal (stockctl's), read by impersonation once it has
/// written (HIGH-1): nothing it sent is taken, and nothing is answered,
/// before. A snapshot too large for a frame is dropped (the sink is
/// observational, as stdout's is); a broken connection is served again.
#[cfg(windows)]
fn control_pipe(options: &PipeOptions) -> Result<(mpsc::Receiver<Command>, HealthOutput)> {
    use stock_ipc::{
        Channel, DecodeEvent, Frame, Telemetry,
        windows::{Endpoint, PipeIdentities},
    };
    let endpoint = Endpoint::<Telemetry>::new(&options.namespace)?;
    let identities = PipeIdentities::from_sids(&options.runtime_sid, &options.execd_sid)?;
    let expected = options.runtime_sid.clone();
    let (commands, input) = mpsc::channel(16);
    let (output, mut snapshots) = mpsc::channel::<String>(1);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("control-pipe".into())
        .spawn(move || {
            runtime.block_on(async move {
                let write_deadline = Duration::from_nanos(IPC_TIMEOUT_NS as u64);
                let mut sequence = 0_u64;
                let mut refused_named = false;
                while !commands.is_closed() {
                    let Ok(mut pipe) = endpoint.bind(&identities, IPC_TIMEOUT_NS) else {
                        tokio::time::sleep(TICK).await;
                        continue;
                    };
                    if pipe.connect().await.is_err() {
                        tokio::time::sleep(TICK).await;
                        continue;
                    }
                    let mut verified = false;
                    loop {
                        tokio::select! {
                            decoded = pipe.read() => {
                                let Ok(decoded) = decoded else { break; };
                                if !verified {
                                    let principal = pipe
                                        .raw_handle()
                                        .ok_or_else(|| {
                                            std::io::Error::from(std::io::ErrorKind::NotConnected)
                                        })
                                        .and_then(stock_ipc::windows::pipe_client_user_sid);
                                    if !principal.is_ok_and(|sid| sid == expected) {
                                        if !refused_named {
                                            refused_named = true;
                                            eprintln!(
                                                "{}",
                                                serde_json::json!({
                                                    "event": "CONTROL_PEER_REFUSED",
                                                    "detail": "the control pipe's client does not \
                                                               run as the runtime's principal; \
                                                               not served",
                                                })
                                            );
                                        }
                                        break;
                                    }
                                    verified = true;
                                    refused_named = false;
                                }
                                let mut rejected = false;
                                for event in decoded {
                                    match event {
                                        DecodeEvent::Frame(frame) => {
                                            match serde_json::from_slice::<Command>(frame.payload()) {
                                                Ok(command) => {
                                                    if commands.send(command).await.is_err() {
                                                        return;
                                                    }
                                                }
                                                Err(_) => eprintln!(
                                                    "{}",
                                                    serde_json::json!({
                                                        "event": "CONTROL_REQUEST_REFUSED",
                                                    })
                                                ),
                                            }
                                        }
                                        DecodeEvent::Reject(_) => {
                                            rejected = true;
                                            break;
                                        }
                                    }
                                }
                                if rejected {
                                    break;
                                }
                            }
                            snapshot = snapshots.recv() => {
                                let Some(snapshot) = snapshot else { return; };
                                if !verified {
                                    continue;
                                }
                                sequence = sequence.saturating_add(1);
                                let Ok(frame) =
                                    Frame::new(Channel::Telemetry, sequence, snapshot.as_bytes())
                                else {
                                    continue;
                                };
                                let written =
                                    tokio::time::timeout(write_deadline, pipe.write_frame(&frame))
                                        .await;
                                if !matches!(written, Ok(Ok(()))) {
                                    break;
                                }
                            }
                        }
                    }
                }
            });
        })?;
    Ok((input, HealthOutput::Control(output)))
}

#[cfg(not(windows))]
fn control_pipe(_: &PipeOptions) -> Result<(mpsc::Receiver<Command>, HealthOutput)> {
    Err(HostError::Contract(
        "the live execd's control pipe requires Windows",
    ))
}

enum PipeEvent {
    Connected(u64),
    Frame(u64, stock_ipc::Frame),
    Disconnected(u64),
}
enum PipeCommand {
    Send(u64, stock_ipc::Frame),
    /// A ping for `epoch`: written like [`PipeCommand::Send`] and kept as that
    /// connection's keepalive (`serve_pipe`).
    Ping(u64, stock_ipc::Frame),
    /// Drop `epoch`'s connection: the host's reason and how long the service
    /// loop had been away from the transport when it decided (`loop_gap_ms`),
    /// both logged on the connection's `EXECUTION_PIPE_CLOSED` line.
    Close(u64, &'static str, u64),
}
/// Room of the worker's two queues, in frames. Above the protocol's own
/// window — at most `MAX_UNACKED` (64) unacknowledged data frames each way,
/// one ack per data frame, a ping per quarter timeout and its pong — so a
/// burst the protocol admits (execd's reconcile over the full board) never
/// meets a full queue. With 32, that burst's acks overflowed the command
/// queue and refused the process (`execution pipe backpressure`, first real
/// cutover 2026-09-27); read with the loop's room check, a full event queue
/// then held the worker in a send while its commands waited behind it.
const PIPE_QUEUE: usize = 256;

/// How long the pipe worker keeps a connection alive for a loop that has not
/// commanded it. A busy loop (a long runner tick, a starved step) is covered;
/// a loop that stays away longer is treated as hung: the keepalive stops, the
/// peer's own timeout drops the connection, and the gap shows on both sides.
/// Below `stockctl`'s child health staleness (15 s in the deployed config).
const KEEPALIVE_COVER: Duration = Duration::from_secs(10);

/// The newest whole frame the worker took off a connection: its epoch and the
/// instant, on the service's monotonic frame (`OsClock`), it arrived.
type Arrival = std::sync::Arc<std::sync::Mutex<Option<(u64, i64)>>>;

struct PipeWorker {
    commands: mpsc::Sender<PipeCommand>,
    events: mpsc::Receiver<PipeEvent>,
    arrival: Arrival,
    /// A pass judged an event other than the keepalive since the loop last took this flag
    /// ([`IdlePacer`], DESK-1101 P3-1): a frame of work, a connection opened or dropped.
    work_arrived: bool,
}
impl PipeWorker {
    fn send(&self, epoch: u64, frame: stock_ipc::Frame) -> Result<()> {
        self.command(PipeCommand::Send(epoch, frame))
    }
    fn ping(&self, epoch: u64, frame: stock_ipc::Frame) -> Result<()> {
        self.command(PipeCommand::Ping(epoch, frame))
    }
    fn command(&self, command: PipeCommand) -> Result<()> {
        self.commands
            .try_send(command)
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(_) => {
                    HostError::Contract("execution pipe backpressure")
                }
                mpsc::error::TrySendError::Closed(_) => {
                    HostError::Contract("execution pipe worker stopped")
                }
            })
    }
    /// Asks the worker to drop `epoch`'s connection. A full queue is not a
    /// refusal: the worker is then inside a write that the IPC deadline
    /// bounds, and that deadline drops the connection by itself.
    fn close(&self, epoch: u64, reason: &'static str, loop_gap_ms: u64) -> Result<()> {
        match self
            .commands
            .try_send(PipeCommand::Close(epoch, reason, loop_gap_ms))
        {
            Ok(()) | Err(mpsc::error::TrySendError::Full(_)) => Ok(()),
            Err(mpsc::error::TrySendError::Closed(_)) => {
                Err(HostError::Contract("execution pipe worker stopped"))
            }
        }
    }
    /// When the newest whole frame of `epoch` arrived, if one did.
    fn arrived(&self, epoch: u64) -> Option<i64> {
        let arrival = *self.arrival.lock().ok()?;
        arrival.and_then(|(id, at)| (id == epoch).then_some(at))
    }
}

/// The one principal the other end of the execution pipe `pipe` may run as —
/// [`pipe_worker`]'s `peer` — for a service of `kind`:
///
/// * execd's server, when execd runs as its own account (`execd_own_account`:
///   the live execd, HIGH-1, or one adopted through `[execd_task]`, owner
///   decision 7): the runtime's principal (`--runtime-sid`) alone — safety
///   audit 4 LOW-5, the live execd's rule;
/// * the runtime's client, when the deployment adopts execd (the isolated
///   service identity and a Shadow config: `deploy::adopts_execd`, the same
///   decision `deploy init` renders `[execd_task]` by): a server running as
///   execd's principal (`--execd-sid`) alone, as the live link talks only to
///   the live execd's. The first boot's file has no Shadow config and spawns
///   execd as the deploy user, so it is not held to it.
///
/// `None` otherwise — every deployment without the isolation, exactly as
/// before: the pipe's ACL alone.
fn execution_peer(
    kind: ServiceKind,
    execd_own_account: bool,
    isolated_service_identity: bool,
    shadow_config: bool,
    pipe: &PipeOptions,
) -> Option<String> {
    match kind {
        ServiceKind::Execd if execd_own_account => Some(pipe.runtime_sid.clone()),
        ServiceKind::Runtime
            if crate::deploy::adopts_execd(isolated_service_identity, !shadow_config) =>
        {
            Some(pipe.execd_sid.clone())
        }
        _ => None,
    }
}

/// How long a pipe client waits before it opens a server again whose
/// principal it refused (`EXECUTION_PEER_REFUSED`).
#[cfg(windows)]
const PEER_REFUSED_BACKOFF: Duration = Duration::from_secs(5);

#[cfg(not(windows))]
fn pipe_worker(
    _: ServiceKind,
    _: PipeOptions,
    _: Instant,
    _: Option<String>,
    _: bool,
) -> Result<PipeWorker> {
    Err(HostError::Contract("named pipes require Windows"))
}

/// The primary execution link's state the transport passes share ([`pump_primary`]).
struct PrimaryLink<'a> {
    transport: &'a mut PipeWorker,
    generation: &'a mut Option<u64>,
    sent_through: &'a mut u64,
    last_ping: &'a mut i64,
    /// An execution event a pass inside a runner tick left for the loop's own visit.
    parked: &'a mut Option<PipeEvent>,
}

/// One pass over the primary execution link: the events execd sent, within `budget` (a wall-clock
/// bound, RUNNER-LOOP-1020 A1 — sixteen events a visit, execd's pings among them, left truth
/// queued behind a slow loop until it had lapsed), each judged at a fresh instant of `clock`;
/// then the replay of unacknowledged frames, the ping and the peer timeout. `mid_tick` (a runner
/// tick's pump, A2) stops at an execution event and parks it: the tick has read the execution
/// events already, and frames apply in sequence. Only events of the current connection (and a
/// new connection's `Connected`) are judged; a dropped connection's leftovers are discarded.
/// Returns the last instant the host was handed — the caller's host calls after the pass are
/// made at that instant or later (the host refuses a monotonic step back).
fn pump_primary(
    link: &mut PrimaryLink<'_>,
    host: &mut HostService,
    clock: &mut dyn Clock,
    budget: Duration,
    mid_tick: bool,
    loop_gap_ms: u64,
) -> Result<Option<Time>> {
    let mut now = clock.sample()?;
    let until = Instant::now() + budget;
    while Instant::now() < until {
        // A frame is taken off the pipe only while its reply and the ping still fit the command
        // queue: the peer is then held back by the pipe itself instead of the queue overflowing.
        if link.transport.commands.capacity() < 2 {
            break;
        }
        let event = match link.parked.take() {
            Some(event) => event,
            None => match link.transport.events.try_recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        let current = match &event {
            PipeEvent::Connected(_) => true,
            PipeEvent::Frame(epoch, _) | PipeEvent::Disconnected(epoch) => {
                *link.generation == Some(*epoch)
            }
        };
        if !current {
            continue;
        }
        if mid_tick
            && let PipeEvent::Frame(_, frame) = &event
            && crate::service::carries_execution_update(frame)
        {
            *link.parked = Some(event);
            break;
        }
        note_work(link.transport, &event, host);
        // The pipe worker reads on its own thread, so this event may have been read after `now`
        // was sampled: a reconcile observed after a stale `now` would read as evidence from the
        // future ("invalid reconcile evidence") and fence the writer.
        now = clock.sample()?;
        match event {
            PipeEvent::Connected(epoch) => {
                *link.generation = Some(epoch);
                *link.sent_through = 0;
                let hello = host.begin_connection(now)?;
                link.transport.send(epoch, hello)?;
                // Behind the Hello, so the peer holds this session before it reads the ping; it
                // also arms the worker's keepalive from the connection's first instant.
                link.transport.ping(epoch, host.ping()?)?;
            }
            PipeEvent::Frame(epoch, frame) if *link.generation == Some(epoch) => {
                match host.receive_frame(frame, now) {
                    Ok(Some(reply)) => link.transport.send(epoch, reply)?,
                    Ok(None) => {}
                    Err(error) => {
                        // Which refusal: a frame of a connection the host already dropped
                        // reads "isolated" here.
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "event": "EXECUTION_FRAME_REFUSED", "epoch": epoch,
                                "code": code(&error), "detail": error.to_string(),
                            })
                        );
                        link.transport
                            .close(epoch, "EXECUTION_PROTOCOL_REJECTED", loop_gap_ms)?;
                        host.disconnect(now, "EXECUTION_PROTOCOL_REJECTED")?;
                        *link.generation = None;
                    }
                }
            }
            PipeEvent::Disconnected(epoch) if *link.generation == Some(epoch) => {
                host.disconnect(now, "EXECUTION_PEER_UNAVAILABLE")?;
                *link.generation = None;
            }
            _ => {}
        }
    }
    if let Some(epoch) = *link.generation {
        if host.snapshot().execution_connected {
            for frame in host
                .replay(now)?
                .into_iter()
                .filter(|f| f.header().seq > *link.sent_through)
                .take(link.transport.commands.capacity().saturating_sub(2).min(8))
                .collect::<Vec<_>>()
            {
                let seq = frame.header().seq;
                link.transport.send(epoch, frame)?;
                *link.sent_through = seq;
            }
            // Only into room: a ping skipped now is sent next pass.
            if now.monotonic_ns - *link.last_ping >= IPC_TIMEOUT_NS / 4
                && link.transport.commands.capacity() > 0
            {
                link.transport.ping(epoch, host.ping()?)?;
                *link.last_ping = now.monotonic_ns;
            }
        } else if let Some(reason @ "EXECUTION_PEER_TIMEOUT") = host.snapshot().fault {
            link.transport.close(epoch, reason, loop_gap_ms)?;
            *link.generation = None;
        }
    }
    Ok(Some(now))
}

/// The state a link's passes share besides its worker: generation, sent-through, last ping,
/// parked event ([`PrimaryLink`]).
type LinkState<'a> = (
    &'a mut Option<u64>,
    &'a mut u64,
    &'a mut i64,
    &'a mut Option<PipeEvent>,
);

/// Both execution links as a pump inside a runner tick or between display passes takes them
/// ([`pump_links`]).
struct Links<'a> {
    primary: Option<&'a mut PipeWorker>,
    primary_state: LinkState<'a>,
    live: Option<&'a mut PipeWorker>,
    live_state: LinkState<'a>,
}

/// One pump of both links within [`MID_TICK_TRANSPORT_BUDGET`] each (RUNNER-LOOP-1020 A2):
/// the primary first, then the live execd's; the latest instant either handed the host.
fn pump_links(
    links: &mut Links<'_>,
    host: &mut HostService,
    clock: &mut dyn Clock,
    mid_tick: bool,
) -> Result<Option<Time>> {
    let mut latest: Option<Time> = None;
    let mut later = |at: Option<Time>| {
        if let Some(at) = at
            && latest.is_none_or(|held| at.monotonic_ns > held.monotonic_ns)
        {
            latest = Some(at);
        }
    };
    if let Some(transport) = links.primary.as_deref_mut() {
        let (generation, sent_through, last_ping, parked) = &mut links.primary_state;
        later(pump_primary(
            &mut PrimaryLink {
                transport,
                generation,
                sent_through,
                last_ping,
                parked,
            },
            host,
            clock,
            MID_TICK_TRANSPORT_BUDGET,
            mid_tick,
            0,
        )?);
    }
    if let Some(transport) = links.live.as_deref_mut() {
        let (generation, sent_through, last_ping, parked) = &mut links.live_state;
        later(pump_live(
            &mut PrimaryLink {
                transport,
                generation,
                sent_through,
                last_ping,
                parked,
            },
            host,
            clock,
            MID_TICK_TRANSPORT_BUDGET,
            mid_tick,
            0,
        )?);
    }
    Ok(latest)
}

/// [`pump_primary`] on the live execd's link (§9-5): its own session, Hello, frames, replay and
/// ping; a refusal or a silence drops this connection alone. Pumped inside a tick and between
/// display passes as the primary is (RUNNER-LOOP-1020 A2).
fn pump_live(
    link: &mut PrimaryLink<'_>,
    host: &mut HostService,
    clock: &mut dyn Clock,
    budget: Duration,
    mid_tick: bool,
    loop_gap_ms: u64,
) -> Result<Option<Time>> {
    let mut now = clock.sample()?;
    let until = Instant::now() + budget;
    while Instant::now() < until {
        if link.transport.commands.capacity() < 2 {
            break;
        }
        let event = match link.parked.take() {
            Some(event) => event,
            None => match link.transport.events.try_recv() {
                Ok(event) => event,
                Err(_) => break,
            },
        };
        let current = match &event {
            PipeEvent::Connected(_) => true,
            PipeEvent::Frame(epoch, _) | PipeEvent::Disconnected(epoch) => {
                *link.generation == Some(*epoch)
            }
        };
        if !current {
            continue;
        }
        if mid_tick
            && let PipeEvent::Frame(_, frame) = &event
            && crate::service::carries_execution_update(frame)
        {
            *link.parked = Some(event);
            break;
        }
        note_work(link.transport, &event, host);
        now = clock.sample()?;
        match event {
            PipeEvent::Connected(epoch) => {
                *link.generation = Some(epoch);
                *link.sent_through = 0;
                let hello = host.begin_live_connection(now)?;
                link.transport.send(epoch, hello)?;
                link.transport.ping(epoch, host.live_ping()?)?;
            }
            PipeEvent::Frame(epoch, frame) if *link.generation == Some(epoch) => {
                match host.receive_live_frame(frame, now) {
                    Ok(Some(reply)) => link.transport.send(epoch, reply)?,
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "event": "EXECUTION_FRAME_REFUSED", "link": "LIVE",
                                "epoch": epoch, "code": code(&error),
                                "detail": error.to_string(),
                            })
                        );
                        link.transport
                            .close(epoch, "EXECUTION_PROTOCOL_REJECTED", loop_gap_ms)?;
                        *link.generation = None;
                    }
                }
            }
            PipeEvent::Disconnected(epoch) if *link.generation == Some(epoch) => {
                host.disconnect_live(now, "EXECUTION_PEER_UNAVAILABLE");
                *link.generation = None;
            }
            _ => {}
        }
    }
    if let Some(epoch) = *link.generation {
        if host.live_connected() {
            for frame in host
                .replay_live(now)?
                .into_iter()
                .filter(|f| f.header().seq > *link.sent_through)
                .take(link.transport.commands.capacity().saturating_sub(2).min(8))
                .collect::<Vec<_>>()
            {
                let seq = frame.header().seq;
                link.transport.send(epoch, frame)?;
                *link.sent_through = seq;
            }
            if now.monotonic_ns - *link.last_ping >= IPC_TIMEOUT_NS / 4
                && link.transport.commands.capacity() > 0
            {
                link.transport.ping(epoch, host.live_ping()?)?;
                *link.last_ping = now.monotonic_ns;
            }
        } else if let Some(reason @ "EXECUTION_PEER_TIMEOUT") = host.live_fault() {
            link.transport.close(epoch, reason, loop_gap_ms)?;
            *link.generation = None;
        }
    }
    Ok(Some(now))
}

/// The execution pipe's worker, on its own OS thread and Tokio runtime.
///
/// It used to be a task on the service loop's single-threaded runtime, so it
/// ran only while that loop awaited: a runner tick or any other step that held
/// the loop for ~2 s (SHADOW_SLOW_STEP runner_tick 1.7~2.4 s; a Task Scheduler
/// start at below-normal CPU, low I/O and low memory priority stalled execd's
/// loop the same way) wrote no ping, answered no ping and read nothing. The
/// peer then saw a silent connection and closed it as EXECUTION_PEER_TIMEOUT
/// (`CLOSED_BY_HOST` on its side, `READ_FAILED`/`WRITE_FAILED` on this one), a
/// frame half-written before the stall aged past the reader's half-frame
/// deadline (`FRAME_REJECTED`), and the stalled side itself judged the peer's
/// queued frames as silence. On its own thread the worker writes whole frames,
/// reads, keeps the connection alive and stamps arrivals whatever the loop is
/// doing; every protocol decision — handshake, ACK, replay, the timeout itself
/// — stays the host's, on the loop.
///
/// `peer`: the only principal the other end may run as (the live pipe's,
/// HIGH-1; an isolated execd's pipe, [`execution_peer`]), by the OS's word
/// rather than its process token, which a process of
/// another account may not open: the server impersonates its client once it
/// has read from it, before anything the client sent reaches the host
/// (`PEER_REFUSED` closes the connection); the client reads the pipe object's
/// owner — the server's principal — before it serves (another is dropped
/// unserved and named once, `EXECUTION_PEER_REFUSED`). `None`: the pipe's ACL
/// alone, as before.
#[cfg(windows)]
fn pipe_worker(
    kind: ServiceKind,
    options: PipeOptions,
    origin: Instant,
    peer: Option<String>,
    same_principal: bool,
) -> Result<PipeWorker> {
    use stock_ipc::{
        Execution,
        windows::{Endpoint, PipeIdentities},
    };
    let endpoint = Endpoint::<Execution>::new(&options.namespace)?;
    // The live link under the same-principal release names one user on both ends (the
    // caller checked the pin); every other pipe keeps two distinct principals.
    let identities = if same_principal {
        PipeIdentities::for_same_principal(&options.runtime_sid)?
    } else {
        PipeIdentities::from_sids(&options.runtime_sid, &options.execd_sid)?
    };
    let (send, commands) = mpsc::channel(PIPE_QUEUE);
    let (events, receive) = mpsc::channel(PIPE_QUEUE);
    let arrival = Arrival::default();
    let stamp = std::sync::Arc::clone(&arrival);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    std::thread::Builder::new()
        .name("execution-pipe".into())
        .spawn(move || {
            // The thread is tiny and mostly parked in I/O; above its process's
            // other threads, a busy or deprioritized process still answers.
            // A refusal leaves it at the default, which is only slower.
            // SAFETY: the pseudo-handle of the calling thread, no ownership.
            unsafe {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
                };
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            }
            runtime.block_on(async move {
                let mut commands = commands;
                let mut epoch = 0_u64;
                let mut refused_named = false;
                // The connected peer is the expected principal, or nothing is
                // served (named once until a peer is admitted again).
                let mut admitted = |sid: std::io::Result<String>| -> bool {
                    let Some(expected) = peer.as_deref() else {
                        return true;
                    };
                    if sid.as_deref().is_ok_and(|sid| sid == expected) {
                        refused_named = false;
                        return true;
                    }
                    if !refused_named {
                        refused_named = true;
                        eprintln!(
                            "{}",
                            serde_json::json!({
                                "event": "EXECUTION_PEER_REFUSED",
                                "detail": "the pipe's other end does not run as the expected \
                                           principal; not served",
                            })
                        );
                    }
                    false
                };
                // F25 LIVE-5: the live link under the same-principal release is proven per
                // boot (`crate::live_link`); said once while the key is not here yet.
                let mut key_absent_said = false;
                let mut server_refused_said = false;
                while !events.is_closed() {
                    epoch += 1;
                    let link_key = if same_principal {
                        match crate::live_link::slot().key() {
                            Some(key) => Some(key),
                            None => {
                                if !key_absent_said {
                                    key_absent_said = true;
                                    eprintln!(
                                        "{}",
                                        serde_json::json!({
                                            "event": crate::live_link::LIVE_PIPE_KEY_ABSENT,
                                            "detail": "stockctl has not handed this process the \
                                                       live link's key: the live pipe is not \
                                                       served or opened",
                                        })
                                    );
                                }
                                tokio::time::sleep(TICK).await;
                                continue;
                            }
                        }
                    } else {
                        None
                    };
                    key_absent_said = false;
                    if kind == ServiceKind::Execd {
                        match endpoint.bind(&identities, IPC_TIMEOUT_NS) {
                            Ok(mut pipe) => {
                                // Its own thread, so an absent client never stalls core heartbeat.
                                if pipe.connect().await.is_ok() {
                                    let admitted = match link_key {
                                        Some(key) => admit_runtime(&mut pipe, &key).await,
                                        None => Ok(()),
                                    };
                                    match admitted {
                                        Ok(()) => {
                                            serve_pipe(
                                                &mut pipe,
                                                epoch,
                                                &events,
                                                &mut commands,
                                                &stamp,
                                                origin,
                                                peer.as_deref(),
                                            )
                                            .await;
                                        }
                                        // Refused before the host saw a connection: named,
                                        // dropped, the listener bound again.
                                        Err((code, client_pid)) => {
                                            eprintln!(
                                                "{}",
                                                serde_json::json!({
                                                    "event": code,
                                                    "client_pid": client_pid,
                                                    "detail": "the live pipe's client is not the \
                                                               runtime stockctl started, proven \
                                                               by the live link's key; dropped",
                                                })
                                            );
                                            drop(pipe);
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                let _ = events.send(PipeEvent::Disconnected(epoch)).await;
                            }
                        }
                    } else if let Ok(mut pipe) = endpoint.open(IPC_TIMEOUT_NS) {
                        let owner = pipe
                            .raw_handle()
                            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotConnected))
                            .and_then(stock_ipc::windows::pipe_owner_sid);
                        if admitted(owner) {
                            let proven = match link_key {
                                Some(key) => prove_server(&mut pipe, &key).await,
                                None => Ok(()),
                            };
                            match proven {
                                Ok(()) => {
                                    server_refused_said = false;
                                    serve_pipe(
                                        &mut pipe,
                                        epoch,
                                        &events,
                                        &mut commands,
                                        &stamp,
                                        origin,
                                        None,
                                    )
                                    .await;
                                }
                                Err(code) => {
                                    // A server without the key, or one that refused this
                                    // runtime: named once per episode, not reopened at the
                                    // loop's pace.
                                    if !server_refused_said {
                                        server_refused_said = true;
                                        eprintln!(
                                            "{}",
                                            serde_json::json!({
                                                "event": code,
                                                "detail": "the live pipe's server did not prove \
                                                           the live link's key (or refused this \
                                                           runtime); not served",
                                            })
                                        );
                                    }
                                    drop(pipe);
                                    tokio::time::sleep(PEER_REFUSED_BACKOFF).await;
                                }
                            }
                        } else {
                            // A refused server is not reopened at the loop's
                            // pace: each open is a connection the other end
                            // logs (HIGH-1).
                            drop(pipe);
                            tokio::time::sleep(PEER_REFUSED_BACKOFF).await;
                        }
                    }
                    tokio::time::sleep(TICK).await;
                }
            });
        })?;
    Ok(PipeWorker {
        commands: send,
        events: receive,
        arrival,
        work_arrived: false,
    })
}

/// How long each step of the live link's proof may take ([`admit_runtime`], [`prove_server`]).
#[cfg(windows)]
const LINK_PROOF_DEADLINE: Duration = Duration::from_secs(2);

/// The live execd's half of the live link's proof (F25 LIVE-5, `crate::live_link`): the client
/// is the runtime stockctl named — its pid as the OS reports it and that process's start instant
/// — and it answers the challenge under the key; then the confirmation. `Err` = the code and the
/// client's pid when read. Nothing reaches the host before it passes.
#[cfg(windows)]
async fn admit_runtime(
    pipe: &mut stock_ipc::windows::Server<stock_ipc::Execution>,
    key: &crate::live_link::Key,
) -> std::result::Result<(), (&'static str, Option<u32>)> {
    use crate::live_link as link;
    let pid = pipe
        .peer_process_id()
        .map_err(|_| (link::LIVE_PIPE_PEER_UNKNOWN, None))?;
    let started = stock_process::identity(pid)
        .ok()
        .and_then(stock_process::Identity::start_time_ns);
    link::judge_peer(link::slot().runtime(), pid, started).map_err(|code| (code, Some(pid)))?;
    let unproven = |_| (link::LIVE_PIPE_PEER_UNPROVEN, Some(pid));
    let server = link::random_32();
    let mut answer = [0_u8; link::RESPONSE_LEN];
    pipe.exchange_raw(&link::challenge(&server), &mut answer, LINK_PROOF_DEADLINE)
        .await
        .map_err(unproven)?;
    let client = link::verify_response(key, &server, &answer)
        .ok_or((link::LIVE_PIPE_PEER_UNPROVEN, Some(pid)))?;
    pipe.exchange_raw(
        &link::confirm(key, &server, &client),
        &mut [],
        LINK_PROOF_DEADLINE,
    )
    .await
    .map_err(unproven)
}

/// The runtime's half of the live link's proof: the server's challenge answered under the key,
/// its confirmation checked — a process of the user squatting on the pipe's name has no key.
/// `Err` = [`crate::live_link::LIVE_PIPE_SERVER_UNPROVEN`].
#[cfg(windows)]
async fn prove_server(
    pipe: &mut stock_ipc::windows::Client<stock_ipc::Execution>,
    key: &crate::live_link::Key,
) -> std::result::Result<(), &'static str> {
    use crate::live_link as link;
    let refused = |_| link::LIVE_PIPE_SERVER_UNPROVEN;
    let mut sent = [0_u8; link::CHALLENGE_LEN];
    pipe.exchange_raw(&[], &mut sent, LINK_PROOF_DEADLINE)
        .await
        .map_err(refused)?;
    let server = link::parse_challenge(&sent).ok_or(link::LIVE_PIPE_SERVER_UNPROVEN)?;
    let client = link::random_32();
    let mut confirmed = [0_u8; link::CONFIRM_LEN];
    pipe.exchange_raw(
        &link::response(key, &server, &client),
        &mut confirmed,
        LINK_PROOF_DEADLINE,
    )
    .await
    .map_err(refused)?;
    if link::verify_confirm(key, &server, &client, &confirmed) {
        Ok(())
    } else {
        Err(link::LIVE_PIPE_SERVER_UNPROVEN)
    }
}

/// One whole frame within the IPC deadline, or why not.
#[cfg(windows)]
async fn write_within<P: tokio::io::AsyncWrite + Unpin>(
    pipe: &mut stock_ipc::windows::Pipe<stock_ipc::Execution, P>,
    frame: &stock_ipc::Frame,
) -> std::result::Result<(), &'static str> {
    let deadline = Duration::from_nanos(IPC_TIMEOUT_NS as u64);
    match tokio::time::timeout(deadline, pipe.write_frame(frame)).await {
        Ok(Ok(())) => Ok(()),
        Ok(Err(_)) => Err("WRITE_FAILED"),
        Err(_) => Err("WRITE_DEADLINE"),
    }
}

#[cfg(windows)]
async fn serve_pipe<
    P: tokio::io::AsyncRead + tokio::io::AsyncWrite + std::os::windows::io::AsRawHandle + Unpin,
>(
    pipe: &mut stock_ipc::windows::Pipe<stock_ipc::Execution, P>,
    epoch: u64,
    events: &mpsc::Sender<PipeEvent>,
    commands: &mut mpsc::Receiver<PipeCommand>,
    arrival: &Arrival,
    origin: Instant,
    client_peer: Option<&str>,
) {
    use stock_ipc::DecodeEvent;
    // The principal the client must run as (a server's check, HIGH-1), read
    // once it has written: nothing it sent reaches the host before.
    let mut client_peer = client_peer;
    if events.send(PipeEvent::Connected(epoch)).await.is_err() {
        return;
    }
    // The host's own cadence, a quarter of the timeout: the keepalive only
    // fills a gap the host's pings left, so a responsive loop sends all of them.
    let keepalive_every = Duration::from_nanos(IPC_TIMEOUT_NS as u64 / 4);
    // The host's ping, once it sent one on this connection — the first right
    // behind its Hello, which is what makes it valid for the peer to answer
    // (the peer reads the Hello first). The same bytes every time: a control
    // frame carries no sequence (seq 1) and names only the session.
    let mut keepalive: Option<stock_ipc::Frame> = None;
    let (mut last_read, mut last_write) = (Instant::now(), Instant::now());
    // The loop's last command of any kind — it pings every quarter timeout
    // while connected, so a live loop keeps this fresh (`KEEPALIVE_COVER`).
    let mut commanded = Instant::now();
    let mut host = None;
    let cause = loop {
        // Never cancel a partial write to service a tick/read. Deadline failure
        // drops the whole connection; durable outbox drives the next replay.
        // Waiting for reads must not impose a tick delay on every write. This
        // select cancels reads (and the keepalive's sleep) safely; writes run
        // to completion or timeout.
        let idle_until = tokio::time::Instant::from_std(last_write + keepalive_every);
        tokio::select! {
            command = commands.recv() => match command.inspect(|_| commanded = Instant::now()) {
                Some(PipeCommand::Close(id, reason, gap)) if id == epoch => {
                    host = Some((reason, gap));
                    break "CLOSED_BY_HOST";
                }
                Some(PipeCommand::Send(id, frame)) if id == epoch => {
                    if let Err(cause) = write_within(pipe, &frame).await {
                        break cause;
                    }
                    last_write = Instant::now();
                },
                Some(PipeCommand::Ping(id, frame)) if id == epoch => {
                    if let Err(cause) = write_within(pipe, &frame).await {
                        break cause;
                    }
                    last_write = Instant::now();
                    keepalive = Some(frame);
                },
                None => break "HOST_GONE",
                _ => {},
            },
            () = tokio::time::sleep_until(idle_until),
                if keepalive.is_some() && commanded.elapsed() < KEEPALIVE_COVER => {
                if let Some(frame) = keepalive.as_ref() {
                    if let Err(cause) = write_within(pipe, frame).await {
                        break cause;
                    }
                    last_write = Instant::now();
                }
            },
            decoded = pipe.read() => {
                let Ok(decoded) = decoded else { break "READ_FAILED"; };
                if let Some(expected) = client_peer.take() {
                    let principal = pipe
                        .raw_handle()
                        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotConnected))
                        .and_then(stock_ipc::windows::pipe_client_user_sid);
                    if !principal.is_ok_and(|sid| sid == expected) {
                        break "PEER_REFUSED";
                    }
                }
                let mut rejected = false;
                for event in decoded {
                    match event {
                        DecodeEvent::Frame(frame) => {
                            if events.send(PipeEvent::Frame(epoch, frame)).await.is_err() {
                                return;
                            }
                            // After the frame is queued: an arrival names a
                            // frame the host will take.
                            last_read = Instant::now();
                            let at = i64::try_from(origin.elapsed().as_nanos()).unwrap_or(i64::MAX);
                            if let Ok(mut newest) = arrival.lock() {
                                *newest = Some((epoch, at));
                            }
                        }
                        DecodeEvent::Reject(_) => {
                            rejected = true;
                            break;
                        }
                    }
                }
                if rejected {
                    break "FRAME_REJECTED";
                }
            },
        }
        if events.is_closed() {
            return;
        }
    };
    // Why a connection ended, once per connection: the health document says
    // only that the peer went away. `since_read_ms`/`since_write_ms`: the last
    // whole frame this worker took off / wrote to the pipe — a peer that kept
    // talking while the host judged it silent shows here, beside the host's
    // reason and its loop gap.
    let (host_reason, loop_gap_ms) = host.unzip();
    eprintln!(
        "{}",
        serde_json::json!({
            "event": "EXECUTION_PIPE_CLOSED", "epoch": epoch, "cause": cause,
            "host_reason": host_reason, "loop_gap_ms": loop_gap_ms,
            "since_read_ms": last_read.elapsed().as_millis(),
            "since_write_ms": last_write.elapsed().as_millis(),
        })
    );
    let _ = events.send(PipeEvent::Disconnected(epoch)).await;
}

#[cfg(test)]
mod tests {
    use super::{PipeOptions, execution_peer};
    use stock_runtime::lifecycle::ServiceKind;

    const RUNTIME_SID: &str = "S-1-5-21-1-2-3-1001";
    const EXECD_SID: &str = "S-1-5-21-1-2-3-1002";

    /// 2026-10-30: a wall clock the time service steps back by up to the skew budget is held at
    /// the newest reading (no condition statement before the one it replaces); a longer step back
    /// passes through, to be refused as the incident it is; a clock moving forward is read as is.
    #[test]
    fn a_small_step_back_of_the_wall_clock_is_held_and_a_long_one_is_not() {
        use super::{WALL_HOLD_NS, held_wall};
        use std::sync::atomic::AtomicI64;
        let high = AtomicI64::new(i64::MIN);
        assert_eq!(held_wall(&high, 1_000_000_000_000), 1_000_000_000_000);
        // 63 ms and 2 µs back (07:12–08:35 2026-10-30): held at the newest reading.
        assert_eq!(
            held_wall(&high, 1_000_000_000_000 - 63_000_000),
            1_000_000_000_000
        );
        assert_eq!(
            held_wall(&high, 1_000_000_000_000 - 2_000),
            1_000_000_000_000
        );
        // Forward again: read as is, and it is the new high.
        assert_eq!(held_wall(&high, 1_000_000_000_500), 1_000_000_000_500);
        // Exactly the budget back: held; past it: passed through (refused downstream).
        assert_eq!(
            held_wall(&high, 1_000_000_000_500 - WALL_HOLD_NS),
            1_000_000_000_500
        );
        let far = 1_000_000_000_500 - WALL_HOLD_NS - 1;
        assert_eq!(held_wall(&high, far), far);
    }

    /// Safety audit 4 LOW-5: where execd runs as its own account, its execution
    /// pipe admits the runtime's principal alone — the live execd's (HIGH-1)
    /// and an adopted execd's (`[execd_task]`) alike — and the runtime talks
    /// only to a server running as execd's principal where the deployment
    /// adopts execd (the isolation and a Shadow config). The first boot under
    /// the isolation (no Shadow config: execd spawned as the deploy user) and
    /// every deployment without it keep the pipe's ACL alone, as before.
    #[test]
    fn the_execution_pipe_is_held_to_one_principal_only_where_execd_is_isolated() {
        let pipe = PipeOptions {
            namespace: "stockbot-test".to_owned(),
            runtime_sid: RUNTIME_SID.to_owned(),
            execd_sid: EXECD_SID.to_owned(),
        };
        let runtime = Some(RUNTIME_SID.to_owned());
        let execd = Some(EXECD_SID.to_owned());
        for isolated in [true, false] {
            for shadow in [true, false] {
                // Execd's server: an execd of its own account admits the
                // runtime alone; a spawned one, the ACL alone.
                assert_eq!(
                    execution_peer(ServiceKind::Execd, true, isolated, shadow, &pipe),
                    runtime,
                    "own account, isolated {isolated}, shadow {shadow}"
                );
                assert_eq!(
                    execution_peer(ServiceKind::Execd, false, isolated, shadow, &pipe),
                    None,
                    "spawned, isolated {isolated}, shadow {shadow}"
                );
                // The read model has no execution transport to hold.
                assert_eq!(
                    execution_peer(ServiceKind::Surface, true, isolated, shadow, &pipe),
                    None
                );
            }
        }
        // The runtime's client: the isolated Shadow deployment's execd.
        assert_eq!(
            execution_peer(ServiceKind::Runtime, false, true, true, &pipe),
            execd
        );
        // The first boot under the isolation: execd spawned, not held.
        assert_eq!(
            execution_peer(ServiceKind::Runtime, false, true, false, &pipe),
            None
        );
        // No isolation: exactly as before.
        assert_eq!(
            execution_peer(ServiceKind::Runtime, false, false, true, &pipe),
            None
        );
        assert_eq!(
            execution_peer(ServiceKind::Runtime, false, false, false, &pipe),
            None
        );
    }

    /// DESK-1101 P3-1 (a): every session closed, steady, nothing arrived and nothing in flight —
    /// the heavy work runs once per interval however many iterations fall inside it, and again
    /// once the interval has passed.
    #[test]
    fn an_idle_loop_runs_the_heavy_work_once_per_interval() {
        use super::{IDLE_HEAVY_INTERVAL_NS, IdleFacts, IdlePacer, TICK};
        let tick = i64::try_from(TICK.as_nanos()).unwrap();
        let idle = IdleFacts {
            steady: true,
            sessions_closed: true,
            arrived: false,
            in_flight: false,
        };
        let mut pacer = IdlePacer::default();
        let start = 7_000_000_000;
        // The first iteration runs it: nothing has run yet.
        let per_interval = IDLE_HEAVY_INTERVAL_NS / tick;
        let runs = (0..per_interval)
            .filter(|i| pacer.due(start + i * tick, idle))
            .count();
        assert_eq!(runs, 1, "{per_interval} iterations of 50 ms inside one interval");
        assert!(pacer.due(start + IDLE_HEAVY_INTERVAL_NS, idle));
        assert!(!pacer.due(start + IDLE_HEAVY_INTERVAL_NS + tick, idle));
        // Ten intervals of 50 ms iterations: ten runs.
        let mut pacer = IdlePacer::default();
        let runs = (0..10 * per_interval)
            .filter(|i| pacer.due(start + i * tick, idle))
            .count();
        assert_eq!(runs, 10);
    }

    /// DESK-1101 P3-1 (b): an arrival, an open session, or a service not steady runs the heavy
    /// work at every iteration — today's behaviour — and an arrival inside an idle interval runs
    /// it at once.
    #[test]
    fn an_arrival_an_open_session_or_an_unsteady_service_runs_it_every_iteration() {
        use super::{IdleFacts, IdlePacer, TICK};
        let tick = i64::try_from(TICK.as_nanos()).unwrap();
        let idle = IdleFacts {
            steady: true,
            sessions_closed: true,
            arrived: false,
            in_flight: false,
        };
        for busy in [
            IdleFacts {
                arrived: true,
                ..idle
            },
            IdleFacts {
                sessions_closed: false,
                ..idle
            },
            IdleFacts {
                steady: false,
                ..idle
            },
        ] {
            let mut pacer = IdlePacer::default();
            assert!(
                (0..40).all(|i| pacer.due(i * tick, busy)),
                "{busy:?} runs every iteration"
            );
        }
        // Idle, then work arrives 100 ms into the interval: it runs on that iteration, not at
        // the interval's end.
        let mut pacer = IdlePacer::default();
        assert!(pacer.due(0, idle));
        assert!(!pacer.due(tick, idle));
        assert!(pacer.due(
            2 * tick,
            IdleFacts {
                arrived: true,
                ..idle
            }
        ));
        assert!(!pacer.due(3 * tick, idle));
    }

    /// DESK-1101 P3-1 (c): a protective action in flight — a sell working, an exit decided and
    /// not sent, a re-issue waiting, an order awaiting its broker — keeps the heavy work on
    /// every iteration even with every session closed and nothing arriving.
    #[test]
    fn a_protective_action_in_flight_is_never_paced() {
        use super::{IdleFacts, IdlePacer, TICK};
        let tick = i64::try_from(TICK.as_nanos()).unwrap();
        let in_flight = IdleFacts {
            steady: true,
            sessions_closed: true,
            arrived: false,
            in_flight: true,
        };
        let mut pacer = IdlePacer::default();
        assert!((0..40).all(|i| pacer.due(i * tick, in_flight)));
    }

    /// DESK-1101 P3-1: the host's own facts — a working or unanswered order, an unacknowledged
    /// frame, a reconcile asked — are in flight; a starting, draining, stopped or fenced service
    /// is not steady.
    #[test]
    fn the_hosts_pending_work_is_in_flight_and_a_starting_draining_or_fenced_service_is_not_steady()
    {
        use super::host_facts;
        use stock_runtime::lifecycle::{PendingWork, ServiceState};
        let clear = PendingWork::NONE;
        assert_eq!(
            host_facts(ServiceState::Ready, false, clear, 0, 0),
            (true, false)
        );
        assert_eq!(
            host_facts(ServiceState::Degraded, false, clear, 0, 0),
            (true, false)
        );
        assert_eq!(
            host_facts(ServiceState::Recovering, false, clear, 0, 0),
            (true, false)
        );
        for state in [
            ServiceState::Starting,
            ServiceState::Draining,
            ServiceState::Stopped,
        ] {
            assert!(!host_facts(state, false, clear, 0, 0).0, "{state:?}");
        }
        assert!(!host_facts(ServiceState::Ready, true, clear, 0, 0).0);
        assert!(host_facts(ServiceState::Ready, false, PendingWork::new(1, 0), 0, 0).1);
        assert!(host_facts(ServiceState::Ready, false, clear, 1, 0).1);
        assert!(host_facts(ServiceState::Ready, false, clear, 0, 1).1);
        // A capital reservation alone is not counted: what is in flight is the order.
        assert!(!host_facts(ServiceState::Ready, false, PendingWork::new(0, 3), 0, 0).1);
    }

    /// DESK-1101 P3-1: the keepalive is not work; every other frame is.
    #[test]
    fn only_the_keepalive_is_not_work() {
        use crate::service::{Wire, is_keepalive};
        let ping = Wire::Ping {
            session_id: "s".into(),
            steered: Some(3),
        }
        .control_frame()
        .unwrap();
        let pong = Wire::Pong {
            session_id: "s".into(),
        }
        .control_frame()
        .unwrap();
        let ack = Wire::Ack {
            session_id: "s".into(),
            seq: 1,
        }
        .control_frame()
        .unwrap();
        // A data frame's payload is the same wire (the durable outbox frames it with its seq).
        let cancel = stock_ipc::Frame::new(
            stock_ipc::Channel::Execution,
            7,
            &serde_json::to_vec(&Wire::Cancel {
                intent_id: "i".into(),
                reason: "r".into(),
                attempt: 1,
            })
            .unwrap(),
        )
        .unwrap();
        let junk = stock_ipc::Frame::new(stock_ipc::Channel::Execution, 1, b"not a wire").unwrap();
        assert!(is_keepalive(&ping));
        assert!(is_keepalive(&pong));
        assert!(!is_keepalive(&ack));
        assert!(!is_keepalive(&cancel));
        assert!(!is_keepalive(&junk));
    }

    /// A KIS 모의 KR cash observation of `account` at `at_ns`, both reads answered then, holding
    /// one name — what execd's heartbeat restates every ~10 s while the broker says the same.
    fn cash_at(account: &str, at_ns: i64) -> crate::execution::BrokerCashObservation {
        use stock_domain::numeric::Money;
        let money = |raw: i64| Money::new(raw, 0).unwrap();
        crate::execution::BrokerCashObservation {
            account_id: account.to_owned(),
            market: stock_domain::market::MarketId::Kr,
            venue: "KIS_PAPER".to_owned(),
            orderable_cash: Some(money(42_000_000)),
            deposit: Some(money(50_000_000)),
            as_of_ns: Some(at_ns),
            observed_at_ns: at_ns,
            valid_until_ns: at_ns + 60_000_000_000,
            source_tr: "VTTC8908R".to_owned(),
            quality: stock_domain::quality::Quality::Healthy,
            reason: None,
            balance: Some(crate::execution::BrokerBalanceFacts {
                source_tr: "VTTC8434R".to_owned(),
                as_of_ns: at_ns - 1_000,
                held_instruments: Some(1),
                total_eval: Some(money(100_000_000)),
                fees_today: None,
                buy_amount_today: None,
                sell_amount_today: None,
                unfilled_buy_amount: None,
                unsettled_cash: None,
                account_totals: std::collections::BTreeMap::new(),
                holdings: vec![crate::execution::BrokerHoldingFacts {
                    symbol: "005930".to_owned(),
                    instrument_id: Some("005930".to_owned()),
                    qty: Some(10),
                    orderable_qty: Some(10),
                    avg_price: Some("70000".to_owned()),
                    price: Some("71000".to_owned()),
                    purchase_amount: Some("700000".to_owned()),
                    eval_amount: Some("710000".to_owned()),
                    pnl: Some("10000".to_owned()),
                    pnl_rate_pct: Some("1.43".to_owned()),
                }],
                active_after: Vec::new(),
                orders_read: Some(crate::execution::BrokerOrdersRead {
                    as_of_ns: at_ns - 2_000,
                    filled: Vec::new(),
                }),
            }),
            reads: Some(crate::execution::BrokerReadStatus {
                balance_at_ns: Some(at_ns - 1_000),
                orders_at_ns: Some(at_ns - 2_000),
                ok: true,
                fresh_until_ns: Some(at_ns - 2_000 + 30_000_000_000),
            }),
            daily_new_risk_sent: None,
        }
    }

    /// `observation` as the data frame execd's outbox sends it.
    fn cash_frame(observation: crate::execution::BrokerCashObservation) -> stock_ipc::Frame {
        stock_ipc::Frame::new(
            stock_ipc::Channel::Execution,
            9,
            &serde_json::to_vec(&crate::service::Wire::BrokerCash {
                observation: Box::new(observation),
            })
            .unwrap(),
        )
        .unwrap()
    }

    /// DESK-1101 P3-1 (11-02): a broker cash heartbeat that restates the held copy but its
    /// instants is not work — the runner's tick ran at every one (11 a minute with every market
    /// closed, the idle cadence is 6). A copy moved in anything but its instants, and the first
    /// copy of an account, are work; so is every frame `only_the_keepalive_is_not_work` counts.
    #[test]
    fn a_cash_heartbeat_restating_the_held_copy_is_not_work() {
        use crate::execution::BrokerCashObservation;
        use crate::service::{Wire, brings_work};
        let held = cash_at("KR-PAPER-1", 1_000_000_000_000);
        let holding = |account: &str| (account == "KR-PAPER-1").then_some(&held);
        // Ten seconds on: every instant moved, nothing else.
        let renewed = cash_at("KR-PAPER-1", 1_010_000_000_000);
        assert_ne!(renewed, held);
        assert!(renewed.restates(&held));
        assert!(!brings_work(&cash_frame(renewed.clone()), holding));
        // No copy held of the account: work.
        assert!(brings_work(&cash_frame(renewed.clone()), |_| None));
        assert!(brings_work(
            &cash_frame(cash_at("US-PAPER-1", 1_010_000_000_000)),
            holding
        ));
        // Each substance moved alone is work.
        type Change = Box<dyn Fn(&mut BrokerCashObservation)>;
        let moved: Vec<Change> = vec![
            Box::new(|cash: &mut BrokerCashObservation| cash.orderable_cash = None),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.deposit = Some(stock_domain::numeric::Money::new(1, 0).unwrap())
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.quality = stock_domain::quality::Quality::Stale
            }),
            Box::new(|cash: &mut BrokerCashObservation| cash.reason = Some("STALE".to_owned())),
            Box::new(|cash: &mut BrokerCashObservation| cash.as_of_ns = None),
            Box::new(|cash: &mut BrokerCashObservation| cash.reads.as_mut().unwrap().ok = false),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.reads.as_mut().unwrap().fresh_until_ns = None
            }),
            Box::new(|cash: &mut BrokerCashObservation| cash.reads = None),
            Box::new(|cash: &mut BrokerCashObservation| cash.balance = None),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance.as_mut().unwrap().held_instruments = Some(2)
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance.as_mut().unwrap().total_eval = None
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance.as_mut().unwrap().holdings[0].qty = Some(9)
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance.as_mut().unwrap().holdings[0].price = Some("70500".to_owned());
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance
                    .as_mut()
                    .unwrap()
                    .account_totals
                    .insert("tot_asst_amt".to_owned(), "1".to_owned());
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance.as_mut().unwrap().active_after = vec!["005930".to_owned()];
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance.as_mut().unwrap().orders_read = None
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.balance
                    .as_mut()
                    .unwrap()
                    .orders_read
                    .as_mut()
                    .unwrap()
                    .filled
                    .push(crate::execution::BrokerOrderFilled {
                        intent_id: "i".to_owned(),
                        instrument_id: "005930".to_owned(),
                        filled_qty: 1,
                    });
            }),
            Box::new(|cash: &mut BrokerCashObservation| {
                cash.daily_new_risk_sent = Some(stock_domain::numeric::Money::new(1, 0).unwrap())
            }),
        ];
        for (index, change) in moved.iter().enumerate() {
            let mut cash = cash_at("KR-PAPER-1", 1_010_000_000_000);
            change(&mut cash);
            assert!(!cash.restates(&held), "change {index}");
            assert!(brings_work(&cash_frame(cash), holding), "change {index}");
        }
        // The keepalive is still not work, and an acknowledgement still is.
        let ping = Wire::Ping {
            session_id: "s".into(),
            steered: None,
        }
        .control_frame()
        .unwrap();
        let ack = Wire::Ack {
            session_id: "s".into(),
            seq: 1,
        }
        .control_frame()
        .unwrap();
        assert!(!brings_work(&ping, holding));
        assert!(brings_work(&ack, holding));
        let junk = stock_ipc::Frame::new(stock_ipc::Channel::Execution, 1, b"not a wire").unwrap();
        assert!(brings_work(&junk, holding));
    }
}
