//! IMP-60 composition; time, stop and readiness are explicit inputs.
//! Transport receipt is never evidence of broker reconciliation.
pub(crate) mod drain_left;
pub(crate) mod durable;
pub mod integrity;
mod lease_keeper;

use std::fs::{File, OpenOptions};
use std::path::Path;

use serde::{Deserialize, Serialize};
use stock_domain::{error::DomainError, sqlite::LeasePolicy};
use stock_ipc::{Channel, DecodeEvent, Execution, Frame, FrameDecoder, Handshake};
use stock_runtime::alert::EvidenceRef;
use stock_runtime::lifecycle::{
    ConditionStatement, ConditionStatus, MissingCondition, PendingWork, ReadyCondition,
    ReadyEvidence, ServiceFsm, ServiceKind, ServiceState, ShutdownStep,
};

use crate::execution::{
    CapitalView, CrashPoint, ExecutionAdapter, ExecutionEventRecord, ExecutionPlan,
    ExecutionUpdate, IntentHandoff, OpenLot, ProtectHandoff, ReconcileObservation, RunnerState,
    TickCommit, TickReceipt, WorkingOrder,
};
use crate::safety::{Compatibility, HostObservation};
use durable::{DurableExecution, Link};

#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error(transparent)]
    Domain(#[from] DomainError),
    #[error(transparent)]
    Ipc(#[from] stock_ipc::IpcError),
    #[error(transparent)]
    Lifecycle(#[from] stock_runtime::error::RuntimeError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Surface(#[from] stock_surface::SurfaceError),
    #[error("host contract: {0}")]
    Contract(&'static str),
    #[error("runtime composition: {0}")]
    Composition(String),
    #[error("host writer is permanently fenced")]
    Fenced,
}

pub type Result<T> = std::result::Result<T, HostError>;

/// Evidence reference of the `STATE_RECOVERED` statement the runner produces.
const STATE_RECOVERED_BY_RUNNER: &str = "runner state rebuilt from runtime.sqlite";

/// One OS-boundary sample. Durations use monotonic time, SQLite uses Unix time.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Time {
    pub monotonic_ns: i64,
    pub unix_ns: i64,
}

pub trait Clock {
    fn sample(&mut self) -> Result<Time>;
}

/// The keeper clock of a service opened without a keeper: there is none.
enum NoKeeper {}
impl Clock for NoKeeper {
    fn sample(&mut self) -> Result<Time> {
        match *self {}
    }
}

/// What this process knows about the operating system's wall clock right now
/// (`plan/OPS.md` OPS-17 "clock health", `IN-0014` P0-6).
///
/// OPS-17 splits the two clocks and this type is that split made observable:
/// *durations, deadlines and retries are monotonic*, while *the four PIT
/// instants are wall time recorded together with clock health*. The host
/// therefore never asks the wall clock how much time has passed; it asks it
/// what time it is.
///
/// It asks two different things, and both have to answer before the clock is
/// healthy:
///
/// 1. **Local self-consistency** — the wall reading compared with the monotonic
///    projection of the instant this process claimed its lease. This catches a
///    *step*: an NTP correction, an operator edit, a resume from sleep.
/// 2. **External agreement** ([`ClockSyncStatus`]) — the offset an authoritative
///    time source measured (`crate::clock_sync`, RFC 4330 SNTP), judged against
///    the deployment's declared skew budget and age limit. This catches what
///    axis 1 provably cannot: a host that boots stably ten minutes wrong and
///    then advances both of its clocks together reports a local offset of
///    exactly zero forever, which is how a wrong clock used to certify itself.
///
/// The second axis is fail-closed, never fail-quiet: `UNKNOWN` (never measured),
/// `STALE` (measured too long ago) and `SKEWED` (measured outside the budget)
/// all block new risk exactly as an unhealthy local offset does. An absent time
/// source is not permission to trade.
///
/// The consequence of an unhealthy verdict is bounded on purpose: it blocks
/// **new risk** ([`ClockHealth::blocks_new_risk`]) and leaves protective and
/// reconcile work callable. A skewed OS clock is not evidence that this writer
/// lost its lease, and treating it as such used to fence the writer — which
/// disconnects durable execution and drains the service, i.e. removes the exits
/// exactly when the host is degraded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClockHealth {
    /// Wall reading minus the monotonic projection of the boot anchor,
    /// nanoseconds. Positive = the OS clock jumped forward, negative = back.
    pub offset_ns: i64,
    /// Largest absolute `offset_ns` still called self-consistent.
    pub budget_ns: i64,
    /// Whether `offset_ns` is inside `budget_ns`. **Necessary, not sufficient**:
    /// this axis is blind to an error the machine has carried since boot.
    pub local_healthy: bool,
    /// The authoritative time source's verdict.
    pub status: ClockSyncStatus,
    /// The last accepted external measurement. Absent only while `status` is
    /// `UNKNOWN`, i.e. before the first one ever arrives.
    pub external: Option<ExternalClock>,
    /// Largest absolute external offset still called `HEALTHY` (`[U]` — declared
    /// in the deployment manifest, not measured). Zero before any policy is
    /// supplied, which is itself `UNKNOWN`.
    pub skew_budget_ns: i64,
    /// Oldest external measurement still called current.
    pub max_age_ns: i64,
    /// Why the last measurement attempt failed, when one did. A held
    /// measurement stays current through a transient failure and ages into
    /// `STALE` on its own; the code says why it is not being refreshed.
    pub sync_fault: Option<&'static str>,
    /// `local_healthy` AND `status == HEALTHY`. The single fact every consumer
    /// reads (`observability.rs` `clock_healthy`, `Snapshot::clock`).
    pub healthy: bool,
}

/// The authoritative time source axis of [`ClockHealth`]. Three of the four
/// values block new risk; only `Healthy` does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClockSyncStatus {
    /// Measured inside both the skew budget and the age limit.
    Healthy,
    /// No external measurement has ever been accepted by this process.
    Unknown,
    /// Measured outside the declared skew budget.
    Skewed,
    /// The newest accepted measurement is older than the age limit.
    Stale,
}

/// One accepted external measurement as the health document publishes it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalClock {
    /// The time server that answered, as the deployment declared it.
    pub source: String,
    /// Authoritative time minus this host's wall clock. Positive = this host is
    /// behind.
    pub offset_ns: i64,
    /// Round-trip delay of the exchange that produced `offset_ns`.
    pub rtt_ns: i64,
    /// How long ago the measurement was taken, on the monotonic clock.
    pub age_ns: i64,
}

impl ClockHealth {
    /// Whether the host must refuse to take on new risk.
    ///
    /// Risk reduction is never blocked: `stock_position::Purpose::is_new_risk`
    /// is the classifier, and everything else — protective exit, reduce,
    /// discretionary exit, reconcile, kill, drain — stays callable.
    pub const fn blocks_new_risk(&self) -> bool {
        !self.healthy
    }
}

/// Complete current snapshot, not accumulated flags. Producers must withdraw
/// expired evidence. Host-owned schema/handshake statements cannot be injected.
pub trait ReadinessSource {
    fn observe(&mut self, kind: ServiceKind, now: Time) -> Result<Vec<ConditionStatement>>;
}

pub trait StopSource {
    fn stop_requested(&mut self) -> bool;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "request",
    rename_all = "SCREAMING_SNAKE_CASE",
    deny_unknown_fields
)]
pub enum Request {
    Health,
    Drain,
    Stop,
    Reconcile { request_id: String },
}

impl Request {
    /// The contract string this request serializes as, for the messages a
    /// supervisor prints about it.
    pub const fn code(&self) -> &'static str {
        match self {
            Request::Health => "HEALTH",
            Request::Drain => "DRAIN",
            Request::Stop => "STOP",
            Request::Reconcile { .. } => "RECONCILE",
        }
    }
}

/// Only read/safety control traffic exists in this slice. There is no order
/// submit variant, broker adapter, credential loader or live-mode switch.
// A person's ticket (legs, stop and TP lines) makes `HumanHandoff` the largest variant; a frame is
// built once per command and the execd evidence path matches through it, so it stays unboxed.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE", deny_unknown_fields)]
pub enum Wire {
    Hello {
        service: ServiceKind,
        handshake: Handshake,
        compatibility: Option<Compatibility>,
    },
    Ack {
        session_id: String,
        seq: u64,
    },
    Ping {
        session_id: String,
        /// Runtime → execd: management's progress as the live venue's
        /// take-profit lease reads it (safety audit #7 F3,
        /// `toss_venue::TP_LEASE_NS`) — the number of the runner's last tick
        /// that completed with its commit accepted (or nothing to commit)
        /// while the outbox its live accounts' frames travel had room
        /// ([`HostService::note_runner_tick`]); absent while the newest tick
        /// did not, before any, and from execd. Execd renews the lease when
        /// the number moves ([`HostService::runtime_steered_at`]): the pipe
        /// worker's keepalive repeats the same bytes, and renews nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        steered: Option<u64>,
    },
    Pong {
        session_id: String,
    },
    Reconcile {
        request_id: String,
    },
    Intent {
        handoff: Box<IntentHandoff>,
    },
    ExecutionUpdate {
        update: Box<ExecutionUpdate>,
    },
    /// Execd → runtime: one pair's broker answer. Execd sends none since
    /// FIX-1025 A11 (its truth is its own; the runtime judges new risk by the
    /// account's broker reads, `BrokerCash`); the runtime still takes one an
    /// older release left in the outbox, until B7 retires the frame.
    ExecutionTruth {
        observation: Box<ReconcileObservation>,
    },
    /// Execd → runtime: answers that each repeat the answer the runtime holds
    /// for their pair, renewed under new names and instants
    /// (`crate::execution::TruthRenewal`). A restatement like
    /// `ExecutionTruth`, carried many to a frame; not sent since FIX-1025 A11
    /// either.
    ExecutionTruthRenewal {
        renewal: Box<crate::execution::TruthRenewal>,
    },
    HumanHandoff {
        handoff: stock_runtime::human::HumanHandoff,
    },
    /// Runtime → execd: cancel the working order `intent_id` became (`IMP-40`
    /// §13, §17). A request, never a release: execd moves the order to
    /// `PENDING_CANCEL`, the venue answers at a drive, and only a broker
    /// `CancelAck` releases capital. `attempt` numbers the requests for one
    /// order from 1; the runtime sends the next only after the venue refused
    /// the last (`CancelRejected`), and each attempt is its own durable
    /// request, so a replayed frame is recognised and a new attempt is not.
    Cancel {
        intent_id: String,
        reason: String,
        attempt: u32,
    },
    /// Execd → runtime: one broker account's spendable cash, as the broker
    /// last stated it (`crate::execution::BrokerCashObservation`). A
    /// restatement of broker truth like `ExecutionTruth` — the same receipt
    /// class and retention — that the runtime keeps as the newest per account
    /// (`HostService::broker_cash`). Absence and age travel in the value; the
    /// runtime never reads a missing figure as zero.
    BrokerCash {
        observation: Box<crate::execution::BrokerCashObservation>,
    },
}

impl Wire {
    /// Control frames do not consume durable data sequences. Their envelope
    /// distinguishes them before Session::receive; data goes through the session.
    pub fn control_frame(&self) -> Result<Frame> {
        if matches!(
            self,
            Self::Reconcile { .. }
                | Self::Intent { .. }
                | Self::ExecutionUpdate { .. }
                | Self::ExecutionTruth { .. }
                | Self::ExecutionTruthRenewal { .. }
                | Self::HumanHandoff { .. }
                | Self::Cancel { .. }
                | Self::BrokerCash { .. }
        ) {
            return Err(HostError::Contract("data must be durably enqueued"));
        }
        Ok(Frame::new(
            Channel::Execution,
            1,
            &serde_json::to_vec(self)?,
        )?)
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Snapshot {
    pub service: ServiceKind,
    pub lifecycle_state: ServiceState,
    pub missing: Vec<MissingCondition>,
    pub readiness: Vec<ConditionStatement>,
    pub fenced: bool,
    pub fault: Option<&'static str>,
    /// SB-48 D-6: the service may write to a broker now — execd `READY`,
    /// not fenced, and a paper venue whose broker takes orders
    /// ([`HostService::note_broker_write`]). Never for the runtime.
    pub broker_write_capable: bool,
    /// SB-48 D-6: new risk is refused now — fenced, not `READY`, or the clock
    /// unhealthy ([`ClockHealth::blocks_new_risk`]).
    pub new_risk_blocked: bool,
    /// OPS-17 clock health at the last accepted sample. Recorded beside every
    /// wall-clock instant this host publishes, never inferred from one.
    pub clock: ClockHealth,
    pub execution_connected: bool,
    pub broker_truth_healthy: bool,
    pub dirty_restart: bool,
    pub host_safety_verified: bool,
    pub release_identity: Option<String>,
    pub lease_token: u64,
    pub next_shutdown_step: Option<ShutdownStep>,
    /// Why `next_shutdown_step` did not complete at the last drain step — the
    /// outstanding orders, the unacknowledged handoff, or the broker condition
    /// that is not met, with its evidence (a named divergence included).
    /// `None` when no step is held.
    pub shutdown_hold: Option<String>,
    pub pending: PendingWork,
    pub unacked_frames: u64,
    pub reconcile_requests: u64,
    /// The storage integrity monitor's newest checks — start, length and
    /// verdict — when one runs (`HostService::watch_integrity`).
    pub storage_integrity: Option<integrity::StorageIntegrity>,
    /// OPS-15 duplicate orders this process observed since it started: broker
    /// order ids presented for an intent whose record already held another
    /// (`observability::HostTally::note_broker_identity`). Execd has no
    /// sampler, so this is how its count reaches the runtime's: the supervisor
    /// publishes the snapshot verbatim in `health/stock-execd.json`.
    pub duplicate_orders: u64,
    /// Broker-truth divergence episodes this process judged since it started
    /// (`observability::HostTally::reconcile_divergences`): execd's verdicts
    /// stay in execd (FIX-1025 A11), so its count reaches the runtime's sampler
    /// the way `duplicate_orders` does.
    pub reconcile_divergences: u64,
    /// Execd: its Shadow driver failing tick after tick
    /// ([`HostService::note_driver_step`]); absent while the driver steps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_stall: Option<DriverStall>,
    /// Execd: risk-reducing broker orders held unsent past a minute
    /// ([`HostService::note_exits_held`], O-30); absent while none is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exits_held: Option<ExitsHeld>,
    /// Runtime: whether the live execd's link is connected
    /// (`plan/impl/STAGE-BOUNDARIES.md` §9-5, [`HostService::enable_live_link`]);
    /// absent without a live link — every deployment without a live account.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_execution_connected: Option<bool>,
}

/// The runtime's second execution connection (§9-5): to the live accounts'
/// execd, on its own pipe and durable session. It answers for its own frames
/// only — the runtime's readiness rests on the primary link alone, and a live
/// link that is down holds back no frame of the primary's.
#[derive(Debug, Default)]
struct LiveLink {
    connection_open: bool,
    peer_seen_mono: Option<i64>,
    /// A frame of the peer arrived on the open connection ([`HANDSHAKE_GRACE`]).
    peer_heard: bool,
    /// Why the link last went down, while it is down.
    fault: Option<&'static str>,
}

/// A storage error's kind for the log: the variant's name, and for SQLite its own message (the
/// engine's words — "database is locked", a constraint's name — never a field value). An
/// `InvalidField` names its field and the check's reason (the code's own labels): 2026-10-20 and
/// 10-21 the bare "InvalidField" left the failing check unnamed for two sessions.
fn durable_error_kind(error: &DomainError) -> String {
    match error {
        DomainError::Sqlite(message) => {
            format!("Sqlite: {}", message.chars().take(160).collect::<String>())
        }
        DomainError::InvalidField { field, reason } => format!(
            "InvalidField: {}: {}",
            field.chars().take(80).collect::<String>(),
            reason.chars().take(160).collect::<String>()
        ),
        other => {
            let debug = format!("{other:?}");
            debug.split(['(', '{', ' ']).next().unwrap_or("").to_owned()
        }
    }
}

/// Whether `frame` is the link's keepalive ([`Wire::Ping`], [`Wire::Pong`]) and nothing else:
/// what the service loop does not count as work arriving (DESK-1101 P3-1, `local.rs`
/// `IdlePacer`) — both ends ping every half second whatever happens. Only the wire's tag is
/// read; a frame that is not a wire at all is not a keepalive — it counts as work.
pub fn is_keepalive(frame: &Frame) -> bool {
    #[derive(Deserialize)]
    struct Tag {
        #[serde(rename = "type")]
        kind: String,
    }
    serde_json::from_slice::<Tag>(frame.payload())
        .is_ok_and(|tag| tag.kind == "PING" || tag.kind == "PONG")
}

/// Whether `frame`, taken now, is work for the service loop's heavy work (DESK-1101 P3-1,
/// `local.rs` `IdlePacer`): every frame but the keepalive ([`is_keepalive`]) and a
/// [`Wire::BrokerCash`] that restates the copy already held for its account
/// ([`crate::execution::BrokerCashObservation::restates`]) — execd's heartbeat, sent every
/// ~10 s per account while the broker says the same thing (11-02 06:45–07:25, every market
/// closed: 197 cash frames in 10 min from four accounts, all but 6 differing only in their
/// instants; each one ran the runner's tick at once — 11 ticks a minute instead of the idle 6).
/// `held` is the host's copy of an account's cash ([`HostService::broker_cash`]) before this
/// frame is taken; the host still takes the frame and renews its copy, which the next heavy run
/// reads, within the idle interval. A cash frame of an account with no copy held, or one that
/// moves a figure, the quality, a holding or the reads' outcome, is work. Only the wire's tag
/// is read of any other frame; a frame that is not a wire at all is work (the host judges it).
pub fn brings_work<'held>(
    frame: &Frame,
    held: impl FnOnce(&str) -> Option<&'held crate::execution::BrokerCashObservation>,
) -> bool {
    #[derive(Deserialize)]
    struct Tag {
        #[serde(rename = "type")]
        kind: String,
    }
    let Ok(tag) = serde_json::from_slice::<Tag>(frame.payload()) else {
        return true;
    };
    match tag.kind.as_str() {
        "PING" | "PONG" => false,
        "BROKER_CASH" => match serde_json::from_slice::<Wire>(frame.payload()) {
            Ok(Wire::BrokerCash { observation }) => {
                held(&observation.account_id).is_none_or(|held| !observation.restates(held))
            }
            _ => true,
        },
        _ => true,
    }
}

/// Whether `frame` carries an execution event ([`Wire::ExecutionUpdate`]): what a transport
/// pass inside a runner tick stops at (RUNNER-LOOP-1020 A2, `local.rs` `pump_primary`). Only the
/// wire's tag is read; a frame that is not a wire at all is not one — the host judges it.
pub fn carries_execution_update(frame: &Frame) -> bool {
    #[derive(Deserialize)]
    struct Tag {
        #[serde(rename = "type")]
        kind: String,
    }
    serde_json::from_slice::<Tag>(frame.payload()).is_ok_and(|tag| tag.kind == "EXECUTION_UPDATE")
}

/// How many peer timeouts a newly opened connection waits for the peer's first
/// frame. The opening side's Hello is a decision of its service loop, which a
/// runner tick holds for 1.2–2 s; the pipe worker's keepalive covers a busy
/// loop only once that loop has sent its first ping on the connection. With the
/// plain timeout, execd dropped every connection whose Hello the runtime had
/// not reached within 2 s (2026-10-20 10:22–10:40: 81 runtime-side closes, the
/// runtime silent ≥ 2,019 ms on 90 % of them), broker truth was never renewed
/// and every triggered entry was refused as `TRUTH_LAPSED`. Once a frame has
/// arrived the plain timeout applies again, so a peer that falls silent
/// mid-session is still dropped after one timeout; before the first frame no
/// session exists and nothing can be in flight on the connection.
pub const HANDSHAKE_GRACE: i64 = 5;

/// Execd's Shadow driver failing tick after tick (lead 46 2026-10-13).
///
/// 2026-10-13 the driver failed `EXECUTION_TRANSPORT_FAILED` every tick from
/// 08:16 to 14:48 — no truth restated, no intent driven — and said so in one
/// log line, since a repeated failure is logged only when it changes. The
/// health document carries it while it lasts, the runtime raises it as an
/// alert once `stalled`, and `stockctl health`, the desk and the first-hour
/// check read it red.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DriverStall {
    /// The failure's code (`local.rs` `code`).
    pub code: String,
    /// The failure's own text.
    pub detail: String,
    /// The first failed tick of this run, Unix ns.
    pub since_unix_ns: i64,
    /// Ticks failed in a row.
    pub failed_ticks: u64,
    /// Failing [`DRIVER_STALL_AFTER_TICKS`] ticks in a row or for
    /// [`DRIVER_STALL_AFTER_NS`]: red everywhere it is read.
    pub stalled: bool,
}

/// Execd (O-30): the broker orders that add no risk — protective exits, stops, take-profits —
/// its driver has held unsent past [`crate::execution::driver::EXITS_HELD_AFTER_NS`], each
/// refused or deferred on every tick since: on 11-03 LXP's exit was refused 145,088 times and
/// GCT's and OMCL's stops deferred until the close while the desk read "안전 점검 통과". The
/// health document carries it while it lasts; the desk's system status reads it red and the
/// runtime raises `execd.exits_held` ([`crate::observability::execd_exits_held`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExitsHeld {
    /// How many such orders.
    pub count: u64,
    /// When the longest-held one was first held, Unix ns.
    pub since_unix_ns: i64,
    /// Why the longest-held one is held now: the driver's refusal (`PREFLIGHT_UNOBSERVED: …`),
    /// or `DEFERRED` when another order took the tick's send.
    pub reason: String,
    /// The instruments of up to three of them, longest-held first.
    pub instruments: Vec<String>,
}

/// Failed driver ticks in a row that make a [`DriverStall`] `stalled`.
pub const DRIVER_STALL_AFTER_TICKS: u64 = 20;
/// How long a run of failed driver ticks makes a [`DriverStall`] `stalled`
/// whatever the tick rate (a slow loop may tick a few times a minute).
pub const DRIVER_STALL_AFTER_NS: i64 = 60_000_000_000;

pub struct HostService {
    directory: std::path::PathBuf,
    // Exclusive OS file ownership supplements (does not replace) the SQLite
    // fencing token. PID reuse cannot bypass it; a crash releases the OS lock.
    _process_lock: File,
    durable: DurableExecution,
    fsm: ServiceFsm,
    evidence: ReadyEvidence,
    decoder: FrameDecoder<Execution>,
    timeout_ns: i64,
    last_time: Time,
    /// The wall/monotonic pair this process claimed its lease at. Every lease
    /// and deadline instant is projected from it, so an OS clock step moves
    /// [`HostService::clock`] and nothing else.
    anchor: Time,
    clock: ClockHealth,
    /// The newest accepted external measurement and the policy it is judged
    /// under. Both absent until the deployment's clock-sync producer delivers
    /// one, which is why a fresh process starts at `UNKNOWN` and refuses new
    /// risk until an authoritative source has actually answered.
    clock_sync: Option<crate::clock_sync::ClockSyncVerdict>,
    clock_sync_policy: Option<crate::clock_sync::ClockSyncPolicy>,
    clock_sync_fault: Option<&'static str>,
    last_heartbeat_mono: i64,
    /// The lease's heartbeat on its own thread ([`HostService::keep_lease`]).
    /// While it runs, [`HostService::guard`] judges the lease by the keeper's
    /// last renewal and never renews on the loop's thread itself.
    keeper: Option<lease_keeper::KeeperHandle>,
    /// The storage integrity read on its own thread ([`HostService::watch_integrity`]).
    /// While it runs, `verify_storage` judges its newest result instead of
    /// walking the file on the calling thread.
    integrity: Option<integrity::IntegrityHandle>,
    peer_seen_mono: Option<i64>,
    /// A frame of the peer arrived on the open connection: the silence
    /// timeout runs from then on; before it, the handshake's
    /// [`HANDSHAKE_GRACE`].
    peer_heard: bool,
    connection_open: bool,
    fenced: bool,
    fault: Option<&'static str>,
    /// The refusal reason of the last host sample, or `None` when it was accepted.
    /// Tracked apart from [`Self::fault`] so an accepted sample clears only the code
    /// it published and never an unrelated incident's.
    host_sample_fault: Option<&'static str>,
    dirty_restart: bool,
    pending: PendingWork,
    unacked_frames: u64,
    reconcile_requests: u64,
    /// [`Snapshot::shutdown_hold`].
    shutdown_hold: Option<String>,
    /// How long a drain waits for the cancels it sent at its start (SB-48 3(a)).
    drain_cancel_window_ns: i64,
    /// Execd: the live venues' backup stops waiting to be placed again after
    /// a take-profit touch order of theirs ended, by `(account, symbol)`, as
    /// the driver last stated them
    /// ([`HostService::note_backup_restore_pending`]), each with the
    /// monotonic instant it was first stated at (safety audit #7 F1).
    backup_restore: std::collections::BTreeMap<
        (String, String),
        (i64, crate::execution::toss_venue::BackupRestoreWait),
    >,
    /// How long a drain holds on each of them
    /// ([`crate::live_config::LIVE_BUY_CANCEL_GRACE`]).
    drain_restore_grace_ns: i64,
    /// Runtime: the runner's accepted ticks numbered so far
    /// ([`HostService::note_runner_tick`], safety audit #7 F3).
    management_ticks: u64,
    /// Runtime: the number of the runner's last tick if it steered — accepted,
    /// with room in the live accounts' outbox — what every ping carries;
    /// `None` while the newest tick did not.
    management_steered: Option<u64>,
    /// Execd: the last steered number a runtime ping carried, and the Unix
    /// instant it first arrived ([`HostService::runtime_steered_at`]).
    runtime_steered: Option<(u64, i64)>,
    /// Runtime: the newest broker cash observation per account execd sent
    /// (`Wire::BrokerCash`). A process's own memory: a restarted runtime holds
    /// none until execd's next restatement, and a runner reads that absence
    /// as `NOT_READY`, never as zero cash.
    broker_cash: std::collections::BTreeMap<String, crate::execution::BrokerCashObservation>,
    selected: Option<Compatibility>,
    host_observation: Option<(HostObservation, i64)>,
    /// `verify_storage` ran since the last `observe_host`; the sample reuses that check
    /// instead of running `quick_check` twice on the tick thread.
    storage_checked: bool,
    /// The runner reported that it rebuilt its state from this file
    /// ([`HostService::note_state_recovered`]). A fact of this process's life:
    /// a restart is a new process that has recovered nothing yet.
    state_recovered: bool,
    /// SB-48 D-6: execd's paper venues as last stated — one of them takes
    /// orders ([`HostService::note_broker_write`]).
    broker_write_open: bool,
    /// Execd: the run of failed driver ticks in progress, with its first
    /// tick's monotonic instant ([`HostService::note_driver_step`]).
    driver_stall: Option<(i64, DriverStall)>,
    /// Execd: the driver's last tick's held risk-reducing orders
    /// ([`HostService::note_exits_held`]).
    exits_held: Option<ExitsHeld>,
    /// Runtime: the live execd's link ([`HostService::enable_live_link`]);
    /// `None` without one.
    live_link: Option<LiveLink>,
    /// Runtime: each declared live account's ON terms
    /// ([`HostService::declare_live_on`]); empty without the live link.
    live_on: std::collections::BTreeMap<String, crate::live_on::LiveDeclared>,
    /// Runtime: where each declared live account's ON is read ([`HostService::live_off`]) —
    /// `human.sqlite`'s ledger against the declared terms, set with them
    /// ([`HostService::declare_live_on`]); `None` without them: every account OFF.
    live_approval: Option<std::sync::Arc<dyn crate::execution::live_approval::LiveApprovalSource>>,
    /// Runtime: the zone a person's playbook runs on at each instrument, as the runner's views
    /// last stated it ([`HostService::state_playbook_bands`]); empty without a runner.
    playbook_bands: std::collections::BTreeMap<String, crate::composition::human::PlaybookBand>,
}

impl HostService {
    /// Opens the owned service directory. This does NOT write the Rust authority marker and
    /// does not by itself make READY reachable: the deployment adapter (`crate::cutover`,
    /// driven by `crate::local::main_for`) performs the cutover, then supplies
    /// `select_release` and `observe_host`. Without those two, host-owned readiness stays
    /// NotMet forever, by design.
    ///
    /// No lease keeper runs: the loop renews the lease itself between host calls
    /// (the deterministic drivers), or [`HostService::keep_lease`] starts one
    /// after this returns. A process whose open can take seconds uses
    /// [`HostService::open_keeping_lease`].
    pub fn open(
        directory: &Path,
        kind: ServiceKind,
        session_id: &str,
        now: Time,
        policy: LeasePolicy,
        timeout_ns: i64,
    ) -> Result<Self> {
        Self::open_inner::<NoKeeper>(
            directory,
            kind,
            session_id,
            now,
            policy,
            timeout_ns,
            None,
            &mut |_| {},
        )
    }

    /// [`HostService::open`] with the lease heartbeat on its own thread from
    /// the instant the lease is claimed (`lease_keeper.rs`), not from after
    /// `open` returns.
    ///
    /// Everything `open` does once it holds the lease — an integrity read over
    /// the whole file (twice until 2026-10-03, once since) and the recovery of every recorded intent — grows
    /// with the file (~600 MB each on 2026-09-29, where the same integrity read
    /// took 1.6–5.6 s a sample in a running loop). A keeper started after
    /// `open` returned renewed first one interval later, judged from the
    /// claim: past ~10 s of open, a loop step before that renewal saw a lease
    /// three heartbeats old (`LEASE_HEALTH_FAILED`, `HOST_WRITER_FENCED`);
    /// past ~25 s, the renewal itself found the lease lapsed. The boots after that day's reboot, with
    /// a cold file cache and the desk reading beside them, spent up to ~45 s
    /// before the runner's first stage. Here the keeper exists before the
    /// first of those reads, so their length costs latency and never
    /// authority. The fencing rules are [`HostService::keep_lease`]'s.
    ///
    /// `clock` must sample the monotonic frame `now` was taken on. `trace`
    /// names each open stage as it completes (`host_migrate`, `host_claim`,
    /// `host_integrity`, `host_recover`, `host_verify`, `host_open`); the lease is
    /// claimed at an instant `clock` samples after the migration.
    #[allow(clippy::too_many_arguments)]
    pub fn open_keeping_lease(
        directory: &Path,
        kind: ServiceKind,
        session_id: &str,
        now: Time,
        policy: LeasePolicy,
        timeout_ns: i64,
        clock: impl Clock + Send + 'static,
        trace: &mut dyn FnMut(&str),
    ) -> Result<Self> {
        Self::open_inner(
            directory,
            kind,
            session_id,
            now,
            policy,
            timeout_ns,
            Some(clock),
            trace,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_inner<C: Clock + Send + 'static>(
        directory: &Path,
        kind: ServiceKind,
        session_id: &str,
        now: Time,
        policy: LeasePolicy,
        timeout_ns: i64,
        keeper_clock: Option<C>,
        trace: &mut dyn FnMut(&str),
    ) -> Result<Self> {
        if kind == ServiceKind::Surface || now.monotonic_ns < 0 || now.unix_ns < 0 {
            return Err(HostError::Contract("invalid service or clock"));
        }
        let decoder = FrameDecoder::new(timeout_ns)?;
        Handshake::new(session_id, 0, stock_ipc::PROTOCOL_VERSION)?;
        std::fs::create_dir_all(directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(format!("{}.lock", kind.code())))?;
        lock.try_lock()
            .map_err(|_| HostError::Contract("service directory is already owned"))?;
        // A schema migration runs before the lease is claimed, and over a grown
        // file it runs long: `execution.sqlite` 5 → 6 took 28.9 s over 2.76 M
        // outbox rows (rehearsal on a copy of the 2026-10-01 file). A lease
        // claimed at the instant sampled before it was born that much older, and
        // the keeper's first renewal found it past the TTL (`LEASE_HEARTBEAT_FAILED`
        // right after the open). The migration runs first and the claim takes a
        // fresh instant from the keeper's clock, the process's own frame. Without
        // a keeper clock (the deterministic drivers) the caller's instant stands.
        DurableExecution::migrate(directory, kind, policy)?;
        trace("host_migrate");
        let mut keeper_clock = keeper_clock;
        let now = match keeper_clock.as_mut() {
            Some(clock) => {
                let fresh = clock.sample()?;
                if fresh.monotonic_ns < now.monotonic_ns || fresh.unix_ns < 0 {
                    return Err(HostError::Contract("invalid service or clock"));
                }
                fresh
            }
            None => now,
        };
        // The keeper starts inside the open, the moment the lease is held. The
        // lease was claimed at `now`, so `now` is both its anchor and its last
        // renewal. Should the open fail after the claim, dropping the handle
        // stops it and the lease lapses, as it does for any failed boot.
        let mut keeper = None;
        let (durable, dirty_restart) = DurableExecution::open(
            directory,
            kind,
            session_id,
            now,
            policy,
            &mut |writer| {
                if let Some(clock) = keeper_clock.take() {
                    keeper = Some(lease_keeper::KeeperHandle::spawn(
                        writer.keeper()?,
                        clock,
                        now,
                        now.monotonic_ns,
                    )?);
                }
                Ok(())
            },
            trace,
        )?;
        // SCHEMA_MIGRATION_DONE must rest on an executed schema/integrity read, not on the
        // fact that a file opened. The open's `quick_check` (`host_integrity`) is that read;
        // this confirms the generation it judged is this build's. A second whole-file walk
        // here added as long again to every boot (96 s cold beside the first's 91 s,
        // 2026-10-01); between the two only this process's own transactions (the IPC
        // checkpoint, the chain recovery) touch a file the first walk had just proved, and
        // the next read judges the file after them: inline at the first host sample, or the
        // monitor's first check, which starts the moment it is watched (`watch_integrity`).
        durable.verify_schema()?;
        trace("host_verify");
        let mut host = Self {
            directory: directory.to_path_buf(),
            _process_lock: lock,
            durable,
            fsm: ServiceFsm::new(kind),
            evidence: ReadyEvidence::new(kind),
            decoder,
            timeout_ns,
            last_time: now,
            anchor: now,
            // A fresh process has measured nothing external yet, so it starts
            // UNKNOWN and therefore unhealthy. This is the boot-with-stable-skew
            // gate: the wall clock is not certified by the fact that a process
            // just read it.
            clock: ClockHealth {
                offset_ns: 0,
                budget_ns: policy.heartbeat_ns(),
                local_healthy: true,
                status: ClockSyncStatus::Unknown,
                external: None,
                skew_budget_ns: 0,
                max_age_ns: 0,
                sync_fault: None,
                healthy: false,
            },
            clock_sync: None,
            clock_sync_policy: None,
            clock_sync_fault: None,
            last_heartbeat_mono: now.monotonic_ns,
            keeper,
            integrity: None,
            peer_seen_mono: None,
            peer_heard: false,
            connection_open: false,
            fenced: false,
            fault: None,
            host_sample_fault: None,
            dirty_restart,
            pending: PendingWork::NONE,
            unacked_frames: 0,
            reconcile_requests: 0,
            shutdown_hold: None,
            drain_cancel_window_ns: drain_left::DRAIN_CANCEL_WINDOW_NS,
            backup_restore: std::collections::BTreeMap::new(),
            drain_restore_grace_ns: i64::try_from(
                crate::live_config::LIVE_BUY_CANCEL_GRACE.as_nanos(),
            )
            .unwrap_or(i64::MAX),
            management_ticks: 0,
            management_steered: None,
            runtime_steered: None,
            selected: None,
            host_observation: None,
            storage_checked: false,
            state_recovered: false,
            broker_write_open: false,
            driver_stall: None,
            exits_held: None,
            broker_cash: std::collections::BTreeMap::new(),
            live_link: None,
            live_on: std::collections::BTreeMap::new(),
            live_approval: None,
            playbook_bands: std::collections::BTreeMap::new(),
        };
        host.refresh_counts()?;
        host.observe(Vec::new(), now)?;
        // SB-48 3(a): the orders the last drain left working, taken back by
        // this boot's book — stated once on the log.
        if kind == ServiceKind::Execd {
            let durable = &host.durable;
            drain_left::adopt(directory, durable.session_id(), now.unix_ns, |id| {
                durable.knows_order(id).unwrap_or(false)
            });
        }
        trace("host_open");
        Ok(host)
    }

    /// The deployment adapter supplies the selected immutable ReleaseBundle.
    /// Rebinding an already-open process is forbidden; restart selects a bundle.
    pub fn select_release(&mut self, selected: Compatibility) -> Result<()> {
        selected.verify(&selected)?;
        if self.selected.is_some() {
            return Err(HostError::Contract(
                "release already selected; restart required",
            ));
        }
        self.selected = Some(selected);
        Ok(())
    }

    /// The drain's cancel window (SB-48 3(a)): `drain_left::DRAIN_CANCEL_WINDOW_NS`
    /// (60 s) unless a driver states another — the deterministic drivers and
    /// their tests run on nanosecond clocks.
    pub fn set_drain_cancel_window_ns(&mut self, window_ns: i64) {
        self.drain_cancel_window_ns = window_ns.max(0);
    }

    /// How long a drain holds on a live backup stop waiting to be placed again
    /// (safety audit #7 F1): [`crate::live_config::LIVE_BUY_CANCEL_GRACE`]
    /// (60 s) unless a driver states another — the deterministic drivers and
    /// their tests run on nanosecond clocks.
    pub fn set_drain_restore_grace_ns(&mut self, grace_ns: i64) {
        self.drain_restore_grace_ns = grace_ns.max(0);
    }

    /// Execd: the live venues' backup stops waiting to be placed again after
    /// a cancel of theirs ended a take-profit touch order
    /// (`TossLiveVenue::backup_restore_waits`, safety audit #7 F1), stated by
    /// the driver at every tick — the venue-side flag a drain holds on. Each
    /// keeps the instant it was first stated while it stays stated; one no
    /// longer stated (its backup stands again, or no lot is left) is
    /// forgotten.
    ///
    /// A drain holds on each for at most [`Self::set_drain_restore_grace_ns`]
    /// from that instant or from the drain's start, whichever is later
    /// (`DurableExecution::drain_counts`) — never unbounded, whatever
    /// reached the drain (a supervisor's `DRAIN` or `STOP`, a fence) — and the
    /// ones it stopped waiting on are written down with their lots when it
    /// ends (`drain_left`, `DRAIN_BACKUP_RESTORE_TIMEOUT`).
    pub fn note_backup_restore_pending(
        &mut self,
        waits: Vec<crate::execution::toss_venue::BackupRestoreWait>,
        now: Time,
    ) {
        let mut stated = std::collections::BTreeMap::new();
        for wait in waits {
            let key = (wait.account_id.clone(), wait.symbol.clone());
            let since = self
                .backup_restore
                .get(&key)
                .map_or(now.monotonic_ns, |(since, _)| *since);
            stated.insert(key, (since, wait));
        }
        self.backup_restore = stated;
    }

    /// Execd: the backup stops a drain still holds on at `now`, as
    /// `account:symbol` — each stated pending for no longer than the grace,
    /// counted from when it was first stated or from the drain's start,
    /// whichever is later (safety audit #7 F1).
    fn backup_restore_held(&self, now: Time) -> Vec<String> {
        let started = self
            .fsm
            .plan()
            .map_or(now.monotonic_ns, |plan| plan.started_at_ns());
        self.backup_restore
            .iter()
            .filter(|(_, (since, _))| {
                now.monotonic_ns.saturating_sub((*since).max(started))
                    <= self.drain_restore_grace_ns
            })
            .map(|((account, symbol), _)| format!("{account}:{symbol}"))
            .collect()
    }

    /// Moves the lease heartbeat off the calling thread (`lease_keeper.rs`).
    ///
    /// From here on a keeper thread renews the lease at the policy's interval
    /// on its own connection, so a long boot or tick on the service loop no
    /// longer ages a lease the process holds. `clock` must sample the same
    /// monotonic frame as every `Time` this service is given (the process
    /// uses one origin for both). The fencing rules are unchanged: a renewal
    /// the row refuses (another writer's, released or lapsed) is final and
    /// the next guard fences with `LEASE_HEARTBEAT_FAILED`; no renewal for
    /// three intervals fences with `LEASE_HEALTH_FAILED`; fencing and the
    /// shutdown's lease release stop the keeper first. Once only; refused on
    /// a fenced or stopped service.
    pub fn keep_lease(&mut self, clock: impl Clock + Send + 'static) -> Result<()> {
        if self.fenced {
            return Err(HostError::Fenced);
        }
        if self.keeper.is_some() || self.fsm.state() == ServiceState::Stopped {
            return Err(HostError::Contract(
                "the lease keeper starts once, on a running service",
            ));
        }
        let keeper = self.durable.lease_keeper()?;
        self.keeper = Some(lease_keeper::KeeperHandle::spawn(
            keeper,
            clock,
            self.anchor,
            self.last_heartbeat_mono,
        )?);
        Ok(())
    }

    /// Moves the storage integrity read off the calling thread
    /// (`service/integrity.rs`), with [`integrity::IntegrityPolicy::DEFAULT`].
    ///
    /// From here on a monitor thread runs `user_version` + `quick_check` on its
    /// own read-only connection, and [`HostService::verify_storage`] judges its
    /// newest result: a failed check fences exactly as the inline read did
    /// (`DURABLE_STATE_FAILED`, now at the next guard); no passing check
    /// within `max_age_ns` refuses the host sample (`STORAGE_INTEGRITY_STALE`,
    /// readiness lost, no fence). `clock` must sample the service's monotonic
    /// frame. Once only; refused on a fenced or stopped service.
    pub fn watch_integrity(&mut self, clock: impl Clock + Send + 'static) -> Result<()> {
        let probe = integrity::sqlite_probe(self.durable.schema_version());
        let service = self.fsm.kind().code();
        self.watch_integrity_with(
            clock,
            integrity::IntegrityPolicy::DEFAULT,
            probe,
            Some(service),
        )
    }

    /// [`HostService::watch_integrity`] with an explicit policy and check — a
    /// test's slow or failing read wraps [`integrity::sqlite_probe`]. `log`
    /// names the service on each check's `HOST_INTEGRITY_CHECK` stderr line.
    pub fn watch_integrity_with(
        &mut self,
        clock: impl Clock + Send + 'static,
        policy: integrity::IntegrityPolicy,
        probe: integrity::IntegrityProbe,
        log: Option<&'static str>,
    ) -> Result<()> {
        if self.fenced {
            return Err(HostError::Fenced);
        }
        if self.integrity.is_some() || self.fsm.state() == ServiceState::Stopped {
            return Err(HostError::Contract(
                "the integrity monitor starts once, on a running service",
            ));
        }
        let connection = self.durable.integrity_reader()?;
        self.integrity = Some(integrity::IntegrityHandle::spawn(
            connection,
            probe,
            clock,
            policy,
            self.durable.boot_integrity(),
            log,
        )?);
        Ok(())
    }

    /// The monitor's state, when one runs (also on the snapshot).
    pub fn storage_integrity(&self) -> Option<integrity::StorageIntegrity> {
        self.integrity
            .as_ref()
            .map(integrity::IntegrityHandle::status)
    }

    /// The schema/integrity read behind SCHEMA_MIGRATION_DONE, exposed so the deployment
    /// adapter can fill `HostObservation::database_integrity_ok` from an executed check
    /// instead of a declaration. A `DomainError` fences the writer.
    ///
    /// With a monitor ([`HostService::watch_integrity`]) the whole-file read is the
    /// monitor's and this reads the generation and judges the monitor's newest result
    /// at `now`; without one it runs the whole read here, as it always did.
    pub fn verify_storage(&mut self, now: Time) -> Result<()> {
        let result = self.storage_verdict(now);
        self.storage_result(result)?;
        self.storage_checked = true;
        Ok(())
    }

    fn storage_verdict(&self, now: Time) -> Result<()> {
        let Some(monitor) = &self.integrity else {
            return self.durable.verify_storage();
        };
        self.durable.verify_schema()?;
        match monitor.judge(now) {
            integrity::Judgement::Verified => Ok(()),
            // Not verified, not damaged: the sample is refused and readiness
            // lost; the writer is not fenced.
            integrity::Judgement::Stale => Err(HostError::Contract("STORAGE_INTEGRITY_STALE")),
            integrity::Judgement::Failed(reason) => {
                Err(HostError::Domain(DomainError::InvalidField {
                    field: "host durable execution".into(),
                    reason: format!("host SQLite schema/integrity changed: {reason}"),
                }))
            }
        }
    }

    /// OPS-15 telemetry, runtime writer only: SLA alerts are durable rows in runtime.sqlite
    /// (durable-before-notify), never a second writer. Execd refuses them by contract.
    pub fn record_alert(&mut self, record: &stock_runtime::alert::AlertRecord) -> Result<()> {
        let result = self.durable.record_alert(record);
        self.storage_result(result)
    }
    pub fn alerts(&self) -> Result<Vec<stock_runtime::alert::AlertRecord>> {
        self.durable.alerts()
    }

    /// Records one NAV point (`runtime_nav_point`, generation 20), runtime
    /// writer only; `true` when a row was written, `false` for the identical
    /// point already on record (`composition::nav_history`).
    pub fn record_nav_point(
        &mut self,
        point: &crate::composition::nav_history::NavPoint,
    ) -> Result<bool> {
        let result = self.durable.record_nav_point(point);
        self.storage_result(result)
    }

    /// The account's latest NAV point: its session date and cumulative flow.
    pub fn latest_nav_point(&self, account_id: &str) -> Result<Option<(String, i64)>> {
        self.durable.latest_nav_point(account_id)
    }

    /// `DurableExecution::nav_close_before`: the daily loss limit's opening.
    ///
    /// # Errors
    ///
    /// As `DurableExecution::nav_close_before`.
    pub fn nav_close_before(
        &self,
        account_id: &str,
        session_date: &str,
    ) -> Result<Option<(Option<String>, i64, i64)>> {
        self.durable.nav_close_before(account_id, session_date)
    }

    /// `DurableExecution::broker_close_before`: the broker's close the daily loss limit's opening
    /// is held against.
    ///
    /// # Errors
    ///
    /// As `DurableExecution::broker_close_before`.
    pub fn broker_close_before(
        &self,
        account_id: &str,
        session_date: &str,
    ) -> Result<Option<(i64, u8)>> {
        self.durable.broker_close_before(account_id, session_date)
    }

    /// `DurableExecution::control_changed_at`: the daily loss limit's acknowledgement.
    ///
    /// # Errors
    ///
    /// As `DurableExecution::control_changed_at`.
    pub fn control_changed_at(&self, account_id: &str) -> Result<Option<(i64, bool)>> {
        self.durable.control_changed_at(account_id)
    }

    /// Restates this runtime's `runtime_heartbeat` row with the service's
    /// lifecycle state as its phase and the runner's execution mode.
    pub fn write_runtime_heartbeat(
        &mut self,
        pid: u32,
        sequence: u64,
        mode: stock_domain::exec_mode::ExecutionMode,
        now: Time,
    ) -> Result<()> {
        let phase = self.fsm.state();
        let result = self
            .durable
            .write_heartbeat(pid, sequence, mode, phase, now.unix_ns);
        self.storage_result(result)
    }

    /// The instant execd reported each of `fill_ids` of the runtime's intents
    /// `intent_ids`, read-only; a fill not found is absent from the map.
    pub fn fill_instants(
        &self,
        intent_ids: &[String],
    ) -> Result<std::collections::BTreeMap<String, i64>> {
        self.durable.fill_instants(intent_ids)
    }

    /// Publishes the runner's display facts (`composition::runner_facts`,
    /// generation 17): each given market's section with its members, the zone
    /// set when given, and the session floors when given — each a snapshot
    /// replacing the one before. No decision reads the tables.
    /// Runtime: applies one capital action (a split, reverse split or bonus issue of a
    /// held instrument) to the execution lots of `account` × `instrument` — the lot
    /// book, the open position rows, capital and the pair's truth together
    /// (`plan/LIVE.md` LIVE-12). A refusal writes nothing and says why.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_corporate_action(
        &mut self,
        account: &str,
        instrument: &stock_domain::instrument::InstrumentId,
        action_id: &str,
        revision: u32,
        ex_date: &str,
        factor: stock_position::QtyFactor,
        now_ns: i64,
    ) -> Result<crate::execution::LotActionOutcome> {
        let result = self.durable.apply_corporate_action(
            account, instrument, action_id, revision, ex_date, factor, now_ns,
        );
        self.storage_result(result)
    }

    /// Runtime: takes `account`'s broker statements into its ledger (FIX-1025 A9/A10;
    /// 정민님 2026-10-25 "보유·평단·현금의 정답은 증권사 조회 값") — a lot's book set to the
    /// broker's holding of its pair, a fill's fee to its share of the broker's day of fees, the
    /// free cash to the broker's orderable cash — each written as an `execution_restatements`
    /// row only where the ledger states otherwise, the account identity kept by the rows' own
    /// term. A statement the ledger refuses is reported and skipped; a storage failure fences.
    pub fn restate(
        &mut self,
        account: &str,
        statements: &[crate::execution::Restatement],
        observed_at_ns: i64,
        source: &str,
        now_ns: i64,
    ) -> Result<crate::execution::Restated> {
        let result = self
            .durable
            .restate(account, statements, observed_at_ns, source, now_ns);
        self.storage_result(result)
    }

    /// Runtime: declares the accounts whose plans may be handed off in
    /// `LIMITED_LIVE` — the operator file's `[[live]]` entries
    /// (`plan/impl/STAGE-BOUNDARIES.md` §9-1), replacing any earlier set. A
    /// plan of any other account in a live mode is refused at `commit_tick`
    /// and `submit_execution_plan` as it always was; a declared account's
    /// order still leaves only under its ON evidence (execd preflight check 5).
    pub fn declare_live_accounts(&mut self, accounts: impl IntoIterator<Item = String>) {
        self.durable
            .declare_live_accounts(accounts.into_iter().collect());
    }

    /// Runtime: the cost schedule each account's venue books its fills with (the runner's
    /// accounts' `fees`), replacing any earlier set. Every handoff of an account's plans from
    /// now on carries it (`IntentHandoff::fees`), so an unnamed step of the order — shares only
    /// the broker's daily-order row counted — is charged the schedule's fee of its shares at its
    /// price, as a named fill of the venue is, not the plan's fee budget (owner 2026-10-28;
    /// KR-PAPER-1 10-22·23, US-PAPER-1 10-21..23). An account without one keeps the budget.
    pub fn declare_account_fees(
        &mut self,
        fees: impl IntoIterator<Item = (String, stock_execution::FeeSchedule)>,
    ) {
        let fees = fees
            .into_iter()
            .map(|(account, schedule)| (account, crate::execution::HandoffFees::of(&schedule)))
            .collect();
        self.durable.declare_account_fees(fees);
    }

    /// Runtime: the ON terms of each declared live account (§9-2) — its venue,
    /// its declaration's sha256 and its cash validity — replacing any earlier
    /// set. A `LIVE_ENABLE` of an account not here is refused
    /// `LIVE_ACCOUNT_UNDECLARED`; one here is evaluated against the live execd's
    /// status file beside this runtime, deny-only (`crate::live_on`). The
    /// deployment states them with the live link open, as it declares the
    /// accounts ([`HostService::declare_live_accounts`]).
    ///
    /// The accounts' ON is then read from this runtime's `human.sqlite` against these
    /// declarations, as the live execd reads it ([`HostService::live_off`], audit #3 LOW-4).
    pub fn declare_live_on(
        &mut self,
        accounts: impl IntoIterator<Item = (String, crate::live_on::LiveDeclared)>,
    ) {
        self.live_on = accounts.into_iter().collect();
        let declarations: Vec<(String, String)> = self
            .live_on
            .iter()
            .map(|(account, declared)| (account.clone(), declared.declaration_sha256.clone()))
            .collect();
        self.live_approval = Some(std::sync::Arc::new(
            crate::execution::live_approval::HumanApprovalReader::in_state_dir(&self.directory)
                .with_declarations(declarations),
        ));
    }

    /// Runtime: reads the declared live accounts' ON from `source` instead (a scripted one, as
    /// a test states it); the declared terms stay ([`HostService::declare_live_on`]).
    pub fn read_live_approvals_from(
        &mut self,
        source: std::sync::Arc<dyn crate::execution::live_approval::LiveApprovalSource>,
    ) {
        self.live_approval = Some(source);
    }

    /// Runtime: why `account` may not take new risk now as a live account (audit #3 LOW-4):
    /// `LIVE_OFF: …` when it is not ON as the live execd reads it
    /// ([`crate::live_on::off_reason`]), or has no declared terms here (no live link); `None`
    /// when ON. The runner plans no new risk of an OFF account — its entries, a person's
    /// included, and its adds — so an ON later the same day finds the day's room as it was.
    pub fn live_off(&self, account: &str) -> Option<String> {
        use crate::live_on::LIVE_OFF;
        let (Some(declared), Some(source)) = (self.live_on.get(account), &self.live_approval)
        else {
            return Some(format!(
                "{LIVE_OFF}: {account} has no declared ON terms in this runtime (the live link \
                 is not open)"
            ));
        };
        crate::live_on::off_reason(source.as_ref(), &self.directory, account, declared)
    }

    /// Runtime: what the runner's views stated of each instrument's playbook zone
    /// (`plan/impl/STAGE-BOUNDARIES.md` §9-3 X3, [`crate::composition::human::playbook_band`]) —
    /// `Some` states one, `None` withdraws it; an instrument not named keeps its last statement.
    /// A `NEW_ENTRY` that chose a playbook is refused at evaluate when its instrument has no zone,
    /// or the zone's `X` is not above its stop line ([`crate::composition::human::playbook_x`]).
    pub fn state_playbook_bands(
        &mut self,
        bands: impl IntoIterator<Item = (String, Option<crate::composition::human::PlaybookBand>)>,
    ) {
        for (instrument, band) in bands {
            match band {
                Some(band) => {
                    self.playbook_bands.insert(instrument, band);
                }
                None => {
                    self.playbook_bands.remove(&instrument);
                }
            }
        }
    }

    /// The playbook zone the runner last stated of `instrument`
    /// ([`HostService::state_playbook_bands`]).
    pub fn playbook_band(
        &self,
        instrument: &str,
    ) -> Option<&crate::composition::human::PlaybookBand> {
        self.playbook_bands.get(instrument)
    }

    /// What a `LIVE_ENABLE` or `LIVE_DISABLE` of `request`'s account is evaluated
    /// with ([`stock_runtime::human::LiveOn`]): its declared terms and — for an
    /// ON alone — the first refusal the live execd's status file states at
    /// `now` (deny-only, `crate::live_on`). `None` = not a declared live account,
    /// or another command.
    fn live_on_of(
        &self,
        request: &stock_runtime::human::HumanRequest,
        now: Time,
    ) -> Option<stock_runtime::human::LiveOn> {
        use stock_surface::{HumanCommandKind, RiskIncreasing, RiskReducing};
        let enable = match request.command.kind() {
            HumanCommandKind::RiskIncreasing(RiskIncreasing::LiveEnable) => true,
            HumanCommandKind::RiskReducing(RiskReducing::LiveDisable) => false,
            _ => return None,
        };
        let account = request.account.as_str();
        let declared = self.live_on.get(account)?;
        Some(stock_runtime::human::LiveOn {
            venue: declared.venue.clone(),
            declaration_sha256: declared.declaration_sha256.clone(),
            market: declared.market,
            // An ON already in force for this declaration first, then the live execd's status.
            refused: enable
                .then(|| {
                    crate::live_on::already_on(&self.directory, account, declared).or_else(|| {
                        crate::live_on::refusal(
                            &crate::live_on::status_file(&self.directory),
                            account,
                            declared,
                            now.unix_ns,
                        )
                    })
                })
                .flatten(),
        })
    }

    /// Execd: reconcile broker holdings across the capital actions of the canonical lake
    /// at `root` (`plan/LIVE.md` LIVE-12) — the deployment's lake root, which execd reads
    /// already. The accounts of `settlements` (the paper contest accounts) take them on
    /// their venue's settlement profile; every other account at the ex-date.
    pub fn enable_share_actions(
        &mut self,
        root: std::path::PathBuf,
        settlements: std::collections::BTreeMap<
            String,
            crate::execution::share_actions::AccountSettlement,
        >,
    ) {
        self.durable.enable_share_actions(root, settlements);
    }

    /// Execd: the share actions of `instrument` that `account`'s holding has begun at
    /// `now` — with a factor or without — as `(identity, boundary_ns)`, oldest first, read
    /// from the same lake ledger the runtime applies to its lots (8th audit part B: what the
    /// live venue holds its lots' rebases against before a backup stop stands across one);
    /// `Err` = the ledger did not read; `None` = no lake named
    /// ([`HostService::enable_share_actions`]).
    pub fn share_actions_begun(
        &mut self,
        account: &str,
        market: stock_domain::market::MarketId,
        instrument: &str,
        now: Time,
    ) -> Option<std::result::Result<Vec<(String, i64)>, String>> {
        self.durable
            .share_actions_begun(account, market, instrument, now.unix_ns)
    }

    pub fn publish_runner_facts(
        &mut self,
        sections: &[&crate::composition::runner_facts::SectionPublication],
        zones: Option<&[stock_strategy::runner_facts::RunnerZoneDoc]>,
        floors: Option<&[stock_strategy::runner_facts::RunnerSessionFloorDoc]>,
        confluences: Option<&[stock_strategy::runner_facts::RunnerConfluenceDoc]>,
    ) -> Result<()> {
        let result = self
            .durable
            .publish_runner_facts(sections, zones, floors, confluences);
        self.storage_result(result)
    }

    /// Replace the current host sample; a failed observation WITHDRAWS earlier
    /// evidence. Callers cannot retain a previous PASS through a failed probe.
    pub fn observe_host(
        &mut self,
        observation: HostObservation,
        now: Time,
        max_age_ns: i64,
    ) -> Result<()> {
        self.host_observation = None;
        // The executed check behind SCHEMA_MIGRATION_DONE: run here unless the caller just
        // ran it for this very sample (the deployment adapter does, once per sample).
        if !std::mem::take(&mut self.storage_checked) {
            let storage = self.storage_verdict(now);
            self.storage_result(storage)?;
        }
        let result = self
            .selected
            .as_ref()
            .ok_or(HostError::Contract("ReleaseBundle not selected"))
            .and_then(|selected| observation.verify(selected, now.unix_ns, max_age_ns));
        if result.is_ok() {
            self.host_observation = Some((observation, max_age_ns));
        }
        self.observe(Vec::new(), now)?;
        result
    }

    /// Publish the outcome of one complete host sample, refusal reason included.
    ///
    /// The policy is unchanged: a refused sample only withdraws evidence, the service
    /// keeps running read-only and READY stays unreachable. What changes is that the
    /// reason reaches the health document instead of being dropped at the call site —
    /// an unproven rollback, a shrinking disk or an inventory that would not complete
    /// each name themselves. The next accepted sample clears the code it published,
    /// and a fence's own fault outranks it and is never overwritten or cleared here.
    pub fn note_host_sample(&mut self, refusal: Option<&'static str>) {
        if self.fenced {
            return;
        }
        // Clear only what this channel published: an execution disconnect or a failed
        // readiness source may have written a different, still-current code since.
        if refusal.is_some() || self.fault == self.host_sample_fault {
            self.fault = refusal;
        }
        self.host_sample_fault = refusal;
    }

    fn host_verified(&self, now: Time) -> bool {
        match (&self.selected, &self.host_observation) {
            (Some(selected), Some((observation, max_age))) => {
                observation.verify(selected, now.unix_ns, *max_age).is_ok()
            }
            _ => false,
        }
    }

    /// Execd (O-30): the risk-reducing broker orders the driver's last tick held past a minute
    /// (`DriverReport::exits_held`), replacing the last; `None` when none is.
    pub fn note_exits_held(&mut self, held: Option<ExitsHeld>) {
        self.exits_held = held;
    }

    /// Execd: the Shadow driver's step at `now` — `None` when it stepped,
    /// else its failure's code and text. A run of failures is a
    /// [`DriverStall`] on the snapshot; a step clears it. `true` the step the
    /// run became `stalled`.
    pub fn note_driver_step(&mut self, failure: Option<(&str, String)>, now: Time) -> bool {
        let Some((code, detail)) = failure else {
            self.driver_stall = None;
            return false;
        };
        let stall = self.driver_stall.get_or_insert_with(|| {
            (
                now.monotonic_ns,
                DriverStall {
                    code: code.to_owned(),
                    detail: detail.clone(),
                    since_unix_ns: now.unix_ns,
                    failed_ticks: 0,
                    stalled: false,
                },
            )
        });
        let was = stall.1.stalled;
        stall.1.code = code.to_owned();
        stall.1.detail = detail;
        stall.1.failed_ticks = stall.1.failed_ticks.saturating_add(1);
        stall.1.stalled = stall.1.failed_ticks >= DRIVER_STALL_AFTER_TICKS
            || now.monotonic_ns.saturating_sub(stall.0) >= DRIVER_STALL_AFTER_NS;
        stall.1.stalled && !was
    }

    /// SB-48 D-6: whether one of execd's paper venues takes orders now
    /// (`PaperVenueStatus::order_capability`), as the venue last stated it —
    /// [`Snapshot::broker_write_capable`] reads it beside `READY`.
    pub fn note_broker_write(&mut self, capable: bool) {
        self.broker_write_open = capable;
    }

    pub fn snapshot(&self) -> Snapshot {
        let ready = self.fsm.state() == ServiceState::Ready;
        Snapshot {
            service: self.fsm.kind(),
            lifecycle_state: self.fsm.state(),
            missing: self.evidence.missing(),
            readiness: ReadyCondition::ALL
                .iter()
                .filter_map(|c| self.evidence.statement(*c).cloned())
                .collect(),
            fenced: self.fenced,
            fault: self.fault,
            broker_write_capable: ready
                && !self.fenced
                && self.fsm.kind() == ServiceKind::Execd
                && self.broker_write_open,
            new_risk_blocked: self.fenced || !ready || self.clock.blocks_new_risk(),
            clock: self.clock.clone(),
            execution_connected: !self.fenced && self.durable.connected(),
            broker_truth_healthy: !self.fenced
                && self.durable.connected()
                && self.met(if self.fsm.kind() == ServiceKind::Runtime {
                    ReadyCondition::CommonTruthHealth
                } else {
                    ReadyCondition::BrokerRead
                })
                && (self.fsm.kind() != ServiceKind::Execd || self.met(ReadyCondition::Reconcile)),
            dirty_restart: self.dirty_restart,
            host_safety_verified: self.host_verified(self.last_time),
            release_identity: self.selected.as_ref().map(|s| s.release_identity.clone()),
            lease_token: self.durable.token(),
            next_shutdown_step: self.fsm.plan().and_then(|p| p.next_step()),
            shutdown_hold: self.shutdown_hold.clone(),
            pending: self.pending,
            unacked_frames: self.unacked_frames,
            reconcile_requests: self.reconcile_requests,
            storage_integrity: self.storage_integrity(),
            duplicate_orders: self.durable.tally().duplicate_orders(),
            reconcile_divergences: self.durable.tally().reconcile_divergences(),
            driver_stall: self.driver_stall.as_ref().map(|(_, stall)| stall.clone()),
            exits_held: self.exits_held.clone(),
            live_execution_connected: self
                .live_link
                .as_ref()
                .map(|_| !self.fenced && self.durable.connected_on(Link::Live)),
        }
    }

    /// `DurableExecution::kill_never_engaged`: the ladder latch release's read.
    ///
    /// # Errors
    ///
    /// A non-runtime service.
    pub fn kill_never_engaged(&self, account_id: &str) -> Result<bool> {
        self.durable.kill_never_engaged(account_id)
    }

    /// Account-scoped read from runtime.sqlite. Missing/corrupt state returns
    /// an error; callers must retain the block and may never consult a file.
    pub fn account_control(
        &mut self,
        account: &stock_surface::AccountId,
        now: Time,
    ) -> Result<stock_runtime::human::AccountControl> {
        self.guard(now)?;
        self.durable.control(account)
    }

    pub fn human_revision(
        &mut self,
        request: &stock_runtime::human::HumanRequest,
        now: Time,
    ) -> Result<u64> {
        self.guard(now)?;
        self.durable.human_revision(request)
    }

    /// The receipt the runtime already wrote for `request`, if any. A stored
    /// request that differs from `request` under the same command id is an
    /// error, not "no receipt".
    pub fn human_receipt(
        &mut self,
        request: &stock_runtime::human::HumanRequest,
        now: Time,
    ) -> Result<Option<stock_runtime::human::HumanReceipt>> {
        self.guard(now)?;
        self.durable.human_receipt(request)
    }

    pub fn apply_human(
        &mut self,
        request: &stock_runtime::human::HumanRequest,
        peer: &stock_surface::ActorAuth,
        now: Time,
    ) -> Result<stock_runtime::human::HumanReceipt> {
        self.guard(now)?;
        if self.fsm.state() == ServiceState::Draining {
            // A receipt already written is returned, never withheld: an ACK
            // lost before this drain must not read as a command the runtime
            // refused. Only a command it never took is refused now.
            if let Some(receipt) = self.durable.human_receipt(request)? {
                return Ok(receipt);
            }
            return Err(HostError::Contract("runtime is draining"));
        }
        crate::human::read_dispatched(&self.directory.join("human.sqlite"), request)?;
        let live = self.live_on_of(request, now);
        let result =
            self.durable
                .apply_human(request, peer, live.as_ref(), &self.playbook_bands, now);
        let receipt = self.storage_result(result)?;
        // Durable-before-action: the receipt above is committed, so the audited
        // shutdown starts only once the evidence of who asked for it exists.
        // DRAIN and STOP enter the one canonical shutdown plan; what separates
        // them is the command the ledger recorded, not a second code path.
        if matches!(
            receipt.result,
            Ok(stock_runtime::human::HumanEffect::Drain | stock_runtime::human::HumanEffect::Stop)
        ) {
            self.begin_drain(now)?;
        }
        Ok(receipt)
    }

    /// Deterministic driver; the OS loop supplies implementations, tests supply
    /// scripted clocks/evidence/stop sources. Source failure withdraws evidence.
    pub fn step(
        &mut self,
        clock: &mut impl Clock,
        stop: &mut impl StopSource,
        readiness: &mut impl ReadinessSource,
    ) -> Result<Snapshot> {
        let now = match clock.sample() {
            Ok(now) => now,
            Err(e) => {
                self.fence("CLOCK_SOURCE_FAILED");
                return Err(e);
            }
        };
        let observations = match readiness.observe(self.fsm.kind(), now) {
            Ok(evidence) => evidence,
            Err(_) => {
                self.fault = Some("READINESS_SOURCE_FAILED");
                Vec::new()
            }
        };
        self.tick(now, observations, stop.stop_requested())
    }

    pub fn tick(
        &mut self,
        now: Time,
        observations: Vec<ConditionStatement>,
        stop: bool,
    ) -> Result<Snapshot> {
        if self.fsm.state() == ServiceState::Stopped {
            return Ok(self.snapshot());
        }
        self.guard(now)?;
        if let Some(seen) = self.peer_seen_mono
            && now.monotonic_ns - seen >= self.silence_limit(self.peer_heard)
        {
            self.disconnect(now, "EXECUTION_PEER_TIMEOUT")?;
        }
        // The live execd's link (§9-5) times out on its own: only its own
        // connection drops.
        if self.live_link.as_ref().is_some_and(|link| {
            link.peer_seen_mono
                .is_some_and(|seen| now.monotonic_ns - seen >= self.silence_limit(link.peer_heard))
        }) {
            self.disconnect_live(now, "EXECUTION_PEER_TIMEOUT");
        }
        // Also drives half-frame timeout when no bytes arrive.
        if self
            .decoder
            .push(&[], now.monotonic_ns)
            .iter()
            .any(|e| matches!(e, DecodeEvent::Reject(_)))
        {
            self.disconnect(now, "EXECUTION_FRAME_REJECTED")?;
        }
        if let Err(error) = self.observe(observations, now) {
            self.fence("READINESS_OBSERVATION_FAILED");
            return Err(error);
        }
        let pump = self.durable.pump_human(now);
        self.storage_result(pump)?;
        self.refresh_counts_or_fence()?;
        if stop {
            self.begin_drain(now)?;
        }
        if self.fsm.state() == ServiceState::Draining {
            self.advance_shutdown(now)?;
        }
        Ok(self.snapshot())
    }

    pub fn request(&mut self, request: Request, now: Time) -> Result<Snapshot> {
        self.guard(now)?;
        match request {
            Request::Health => {}
            Request::Drain | Request::Stop => self.begin_drain(now)?,
            Request::Reconcile { request_id } => {
                if self.fsm.state() == ServiceState::Draining {
                    return Err(HostError::Contract("service is draining"));
                }
                let result = if self.fsm.kind() == ServiceKind::Runtime {
                    self.durable.enqueue_reconcile(&request_id, now)
                } else {
                    self.durable.local_reconcile(&request_id, now)
                };
                self.storage_result(result)?;
            }
        }
        self.refresh_counts_or_fence()?;
        Ok(self.snapshot())
    }

    /// The silence an open connection is allowed: the peer timeout once a frame
    /// of the peer has arrived on it, [`HANDSHAKE_GRACE`] timeouts before.
    fn silence_limit(&self, heard: bool) -> i64 {
        if heard {
            self.timeout_ns
        } else {
            self.timeout_ns.saturating_mul(HANDSHAKE_GRACE)
        }
    }

    /// Called only for a newly authenticated local connection. Poison cannot
    /// be reset by supplying a late tail on the old connection.
    pub fn begin_connection(&mut self, now: Time) -> Result<Frame> {
        self.guard(now)?;
        self.disconnect(now, "AWAITING_EXECUTION_HANDSHAKE")?;
        self.decoder.reset();
        self.connection_open = true;
        self.peer_seen_mono = Some(now.monotonic_ns);
        self.peer_heard = false;
        Wire::Hello {
            service: self.fsm.kind(),
            handshake: self.durable.handshake(),
            compatibility: self.selected.clone(),
        }
        .control_frame()
    }

    pub fn ping(&self) -> Result<Frame> {
        Wire::Ping {
            session_id: self.durable.session_id().into(),
            steered: self.management_steered,
        }
        .control_frame()
    }

    /// Runtime: states how the runner's tick that just ran ended — `accepted`
    /// when it completed with its commit accepted or with nothing to commit,
    /// not when its commit was refused (`TickReport::refused`) or it failed —
    /// as evidence that management still steers the live account's orders
    /// (safety audit #7 F3). An accepted tick while the outbox the live
    /// accounts' frames travel has room (the live link's when it is open,
    /// else the primary's — `DurableExecution::link_for_account`) numbers a
    /// new steered tick; any other leaves none until the next. Every ping then
    /// carries it ([`Wire::Ping`]'s `steered`), and execd renews a take-profit
    /// touch order's lease only on a number that moves
    /// (`toss_venue::TP_LEASE_NS`): a runtime whose ticks are refused, whose
    /// frames are held (`LIVE_OUTBOX_FULL`) or whose loop stalls behind a
    /// connected pipe renews nothing.
    ///
    /// # Errors
    ///
    /// The outbox room could not be read.
    pub fn note_runner_tick(&mut self, accepted: bool) -> Result<()> {
        let room = if self.live_link.is_some() {
            self.live_outbox_room()?.unwrap_or(0)
        } else {
            self.outbox_room()?
        };
        if accepted && room > 0 {
            self.management_ticks = self.management_ticks.saturating_add(1);
            self.management_steered = Some(self.management_ticks);
        } else {
            self.management_steered = None;
        }
        Ok(())
    }

    /// Execd: when the runtime last renewed the take-profit lease — the Unix
    /// instant, on this process's clock, a ping arrived whose `steered`
    /// number moved ([`HostService::note_runner_tick`], safety audit #7 F3);
    /// `None` before one did. What the live venue's lease is judged on
    /// (`TossLiveVenue::note_runtime_renewal`).
    pub fn runtime_steered_at(&self) -> Option<i64> {
        self.runtime_steered.map(|(_, at)| at)
    }

    /// Runtime: opens the live execd's link (`plan/impl/STAGE-BOUNDARIES.md`
    /// §9-5) — its durable session (`EXECUTION_LIVE`, `<session>.live`) and
    /// the connection state its pipe drives. Once, before its first
    /// connection; a deployment declaring no live account never calls it.
    pub fn enable_live_link(&mut self, now: Time) -> Result<()> {
        self.guard(now)?;
        if self.fsm.kind() != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "the live execution link is the runtime's",
            ));
        }
        if self.live_link.is_some() {
            return Err(HostError::Contract(
                "the live execution link is already open",
            ));
        }
        let result = self.durable.open_live_link(now);
        self.storage_result(result)?;
        self.live_link = Some(LiveLink::default());
        self.refresh_counts_or_fence()
    }

    /// Whether the live execd's link is open.
    pub fn live_link_enabled(&self) -> bool {
        self.live_link.is_some()
    }

    /// Whether the live execd is connected now.
    pub fn live_connected(&self) -> bool {
        self.live_link.is_some() && !self.fenced && self.durable.connected_on(Link::Live)
    }

    /// Why the live execd's link last went down, while it is down.
    pub fn live_fault(&self) -> Option<&'static str> {
        self.live_link.as_ref().and_then(|link| link.fault)
    }

    /// [`HostService::begin_connection`] for the live execd's newly
    /// authenticated connection: its Hello.
    pub fn begin_live_connection(&mut self, now: Time) -> Result<Frame> {
        self.guard(now)?;
        if self.live_link.is_none() {
            return Err(HostError::Contract("no live execution link"));
        }
        self.disconnect_live(now, "AWAITING_EXECUTION_HANDSHAKE");
        if let Some(link) = self.live_link.as_mut() {
            link.connection_open = true;
            link.peer_seen_mono = Some(now.monotonic_ns);
            link.peer_heard = false;
        }
        Wire::Hello {
            service: self.fsm.kind(),
            handshake: self.durable.handshake_on(Link::Live)?,
            compatibility: self.selected.clone(),
        }
        .control_frame()
    }

    /// [`HostService::ping`] on the live link.
    pub fn live_ping(&self) -> Result<Frame> {
        Wire::Ping {
            session_id: self.durable.session_id_on(Link::Live)?.into(),
            steered: self.management_steered,
        }
        .control_frame()
    }

    /// [`HostService::note_peer_traffic`] on the live link.
    pub fn note_live_peer_traffic(&mut self, arrived_mono: i64) {
        if let Some(link) = self.live_link.as_mut()
            && link.connection_open
            && let Some(seen) = link.peer_seen_mono
        {
            link.peer_seen_mono = Some(seen.max(arrived_mono));
            link.peer_heard = true;
        }
    }

    /// [`HostService::receive_frame`] on the live link: the live execd's
    /// Hello, acknowledgements, pings and execution frames (events, truths,
    /// broker cash) — committed to the same book as the primary's, on the live
    /// session. A refused frame drops the live connection alone.
    pub fn receive_live_frame(&mut self, frame: Frame, now: Time) -> Result<Option<Frame>> {
        self.guard(now)?;
        if !self
            .live_link
            .as_ref()
            .is_some_and(|link| link.connection_open)
        {
            return Err(HostError::Contract("live execution connection isolated"));
        }
        let result = self.receive_live_inner(frame, now);
        if result.is_err() {
            self.disconnect_live(now, "EXECUTION_PROTOCOL_REJECTED");
        }
        result
    }

    fn receive_live_inner(&mut self, frame: Frame, now: Time) -> Result<Option<Frame>> {
        if frame.header().channel != Channel::Execution {
            return Err(HostError::Contract("execution channel required"));
        }
        let check = |durable: &DurableExecution, id: &str| -> Result<()> {
            if !durable.connected_on(Link::Live) || id != durable.session_id_on(Link::Live)? {
                return Err(HostError::Contract("unconnected or mismatched session"));
            }
            Ok(())
        };
        let wire: Wire = serde_json::from_slice(frame.payload())?;
        let reply = match wire {
            Wire::Hello {
                service,
                handshake,
                compatibility,
            } => {
                if service != ServiceKind::Execd {
                    return Err(HostError::Contract("wrong execution peer role"));
                }
                if compatibility != self.selected {
                    return Err(HostError::Contract(
                        "execution peer ReleaseBundle/schema mismatch",
                    ));
                }
                let result = self.durable.connect_on(Link::Live, &handshake, now);
                self.storage_result(result)?;
                if let Some(link) = self.live_link.as_mut() {
                    link.fault = None;
                }
                None
            }
            Wire::Ack { session_id, seq } => {
                check(&self.durable, &session_id)?;
                let result = self.durable.acknowledge_peer_on(Link::Live, seq, now);
                self.storage_result(result)?;
                None
            }
            // The live execd's ping carries no steering of its own.
            Wire::Ping { session_id, .. } => {
                check(&self.durable, &session_id)?;
                Some(Wire::Pong { session_id }.control_frame()?)
            }
            Wire::Pong { session_id } => {
                check(&self.durable, &session_id)?;
                None
            }
            // The runtime consumes execution events and broker truth; the
            // requests are its own to send.
            Wire::Reconcile { .. }
            | Wire::Intent { .. }
            | Wire::HumanHandoff { .. }
            | Wire::Cancel { .. } => {
                return Err(HostError::Contract(
                    "execution wire addressed to the other service",
                ));
            }
            Wire::ExecutionUpdate { .. }
            | Wire::ExecutionTruth { .. }
            | Wire::ExecutionTruthRenewal { .. }
            | Wire::BrokerCash { .. } => {
                let result = self.durable.receive_on(Link::Live, frame, now);
                let seq = self.storage_result(result)?;
                if let Wire::BrokerCash { observation } = wire {
                    self.note_broker_cash(*observation);
                }
                Some(
                    Wire::Ack {
                        session_id: self.durable.session_id_on(Link::Live)?.into(),
                        seq,
                    }
                    .control_frame()?,
                )
            }
        };
        if let Some(link) = self.live_link.as_mut() {
            link.peer_seen_mono = Some(now.monotonic_ns);
            link.peer_heard = true;
        }
        self.refresh_counts_or_fence()?;
        Ok(reply)
    }

    /// [`HostService::replay`] on the live link.
    pub fn replay_live(&mut self, now: Time) -> Result<Vec<Frame>> {
        self.guard(now)?;
        let result = self.durable.replay_on(Link::Live);
        self.storage_result(result)
    }

    /// Drops the live execd's connection with `reason`; the primary and the
    /// runtime's readiness are untouched.
    pub fn disconnect_live(&mut self, now: Time, reason: &'static str) {
        self.durable.disconnected_on(Link::Live, now.monotonic_ns);
        if let Some(link) = self.live_link.as_mut() {
            link.peer_seen_mono = None;
            link.peer_heard = false;
            link.connection_open = false;
            link.fault = Some(reason);
        }
    }

    /// Runtime: the new risk of `account`'s live `BUY`s handed off on today's KST trade date
    /// (`DurableExecution::live_new_risk_today`, the Toss venue's measure).
    pub fn live_new_risk_today(&self, account: &str, money_scale: u8, now: Time) -> Result<i128> {
        self.durable.live_new_risk_today(account, money_scale, now)
    }

    /// Frames the live link's outbox still admits (§9-5); `None` without one.
    pub fn live_outbox_room(&self) -> Result<Option<u64>> {
        self.durable.live_outbox_room()
    }

    /// Execd: writes a live account's backup stop to its ledger
    /// (`toss_backup_stops`, safety audit CRIT-1) — before the conditional
    /// write it precedes. A failed write is returned (the venue then sends
    /// nothing) and, being a durable failure, fences like any other.
    pub fn put_backup_stop(
        &mut self,
        account_id: &str,
        stop: &crate::execution::toss_venue::BackupStop,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.put_backup_stop(account_id, stop, now);
        self.storage_result(result)
    }

    /// Execd: removes a live account's backup-stop row (nothing of ours stands
    /// on the symbol).
    pub fn remove_backup_stop(&mut self, account_id: &str, symbol: &str, now: Time) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.remove_backup_stop(account_id, symbol);
        self.storage_result(result)
    }

    /// Execd: a live account's backup-stop rows, as the ledger holds them.
    pub fn backup_stops(
        &self,
        account_id: &str,
    ) -> Result<Vec<crate::execution::toss_venue::BackupStop>> {
        self.durable.backup_stops(account_id)
    }

    /// The transport's evidence that the open connection is not silent: a
    /// whole frame of it arrived at `arrived_mono` (this process's monotonic
    /// frame) and waits in the transport's queue. The frame itself is still
    /// judged — and a bad one still drops the connection — when the loop takes
    /// it; this only keeps a loop that was busy past the peer timeout (a long
    /// runner tick) from reading its own queued backlog as a silent peer.
    /// Nothing when no connection is open; an older arrival changes nothing.
    pub fn note_peer_traffic(&mut self, arrived_mono: i64) {
        if !self.connection_open {
            return;
        }
        if let Some(seen) = self.peer_seen_mono {
            self.peer_seen_mono = Some(seen.max(arrived_mono));
            self.peer_heard = true;
        }
    }

    pub fn receive_bytes(&mut self, bytes: &[u8], now: Time) -> Result<Vec<Frame>> {
        self.guard(now)?;
        let events = self.decoder.push(bytes, now.monotonic_ns);
        let mut replies = Vec::new();
        for event in events {
            match event {
                DecodeEvent::Frame(frame) => {
                    if let Some(reply) = self.receive_frame(frame, now)? {
                        replies.push(reply);
                    }
                }
                DecodeEvent::Reject(error) => {
                    self.disconnect(now, "EXECUTION_FRAME_REJECTED")?;
                    return Err(error.into());
                }
            }
        }
        Ok(replies)
    }

    pub fn receive_frame(&mut self, frame: Frame, now: Time) -> Result<Option<Frame>> {
        self.guard(now)?;
        if !self.connection_open {
            return Err(HostError::Contract("execution connection isolated"));
        }
        let result = self.receive_inner(frame, now);
        if result.is_err() {
            self.durable.disconnected(now.monotonic_ns);
            self.peer_seen_mono = None;
            self.connection_open = false;
            if !self.fenced {
                self.fault = Some("EXECUTION_PROTOCOL_REJECTED");
            }
            self.withdraw_peer(now)?;
        }
        result
    }

    fn receive_inner(&mut self, frame: Frame, now: Time) -> Result<Option<Frame>> {
        if frame.header().channel != Channel::Execution {
            return Err(HostError::Contract("execution channel required"));
        }
        let wire: Wire = serde_json::from_slice(frame.payload())?;
        let reply = match wire {
            Wire::Hello {
                service,
                handshake,
                compatibility,
            } => {
                if service == self.fsm.kind() || service == ServiceKind::Surface {
                    return Err(HostError::Contract("wrong execution peer role"));
                }
                if compatibility != self.selected {
                    return Err(HostError::Contract(
                        "execution peer ReleaseBundle/schema mismatch",
                    ));
                }
                let result = self.durable.connect(&handshake, now);
                self.storage_result(result)?;
                self.fault = None;
                None
            }
            Wire::Ack { session_id, seq } => {
                self.check_peer(&session_id)?;
                let result = self.durable.acknowledge_peer(seq, now);
                self.storage_result(result)?;
                None
            }
            Wire::Ping {
                session_id,
                steered,
            } => {
                self.check_peer(&session_id)?;
                // Safety audit #7 F3: a steered number that moved renews the
                // take-profit lease, at this process's own instant; the same
                // number again (the pipe worker's keepalive) renews nothing.
                if self.fsm.kind() == ServiceKind::Execd
                    && let Some(number) = steered
                    && self.runtime_steered.is_none_or(|(seen, _)| seen != number)
                {
                    self.runtime_steered = Some((number, now.unix_ns));
                }
                Some(Wire::Pong { session_id }.control_frame()?)
            }
            Wire::Pong { session_id } => {
                self.check_peer(&session_id)?;
                None
            }
            Wire::Reconcile { .. }
            | Wire::Intent { .. }
            | Wire::ExecutionUpdate { .. }
            | Wire::ExecutionTruth { .. }
            | Wire::ExecutionTruthRenewal { .. }
            | Wire::HumanHandoff { .. }
            | Wire::Cancel { .. }
            | Wire::BrokerCash { .. } => {
                // Execd consumes reconcile, intents, cancels and human handoffs;
                // the runtime consumes execution events and broker truth. Nothing
                // crosses over.
                if matches!(
                    wire,
                    Wire::Reconcile { .. }
                        | Wire::Intent { .. }
                        | Wire::HumanHandoff { .. }
                        | Wire::Cancel { .. }
                ) != (self.fsm.kind() == ServiceKind::Execd)
                {
                    return Err(HostError::Contract(
                        "execution wire addressed to the other service",
                    ));
                }
                let result = self.durable.receive(frame, now);
                let seq = self.storage_result(result)?;
                // The request is durable; the order takes it now if it can.
                // If it cannot (the outbox is full), the receipt stays open and
                // `drive_queue` lists the order until a drive applies it — so a
                // failure here is not a reason to refuse a frame that is already
                // committed, or to drop the session. A storage failure still
                // fences, as every durable failure does.
                if let Wire::Cancel { intent_id, .. } = &wire
                    && let Err(error @ HostError::Domain(_)) =
                        self.durable.advance_cancel(intent_id, now)
                {
                    self.storage_result(Err::<(), _>(error))?;
                }
                if let Wire::BrokerCash { observation } = wire {
                    self.note_broker_cash(*observation);
                }
                Some(
                    Wire::Ack {
                        session_id: self.durable.session_id().into(),
                        seq,
                    }
                    .control_frame()?,
                )
            }
        };
        self.peer_seen_mono = Some(now.monotonic_ns);
        self.peer_heard = true;
        if self.fsm.kind() == ServiceKind::Runtime
            && self.fsm.state().accepts_readiness_observation()
        {
            self.evidence.record(statement(
                ReadyCondition::ExecdHandshake,
                true,
                "authenticated execution session",
                self.host_instant(now),
            )?)?;
            self.fsm.observe(&self.evidence, now.monotonic_ns)?;
        }
        self.refresh_counts_or_fence()?;
        Ok(reply)
    }

    /// Exact committed bytes only; peer ACK is persisted before replay narrows.
    pub fn replay(&mut self, now: Time) -> Result<Vec<Frame>> {
        self.guard(now)?;
        let result = self.durable.replay();
        self.storage_result(result)
    }

    /// Runtime owner only. Opening cash is immutable and explicitly supplied.
    pub fn initialize_execution_account(
        &mut self,
        account: &stock_execution::AccountKey,
        opening: stock_domain::numeric::Money,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.initialize_account(account, opening);
        self.storage_result(result)
    }

    /// Production runtime producer seam; reservation and outbox commit together.
    ///
    /// This is the admission point for new risk, so it is where degraded clock
    /// health stops: a plan whose `purpose` adds risk is refused while the OS
    /// clock is outside its skew budget (OPS-17), and a protective exit, reduce
    /// or discretionary exit is not. The block is at admission rather than at
    /// `drive_execution`, because an intent that is already durably committed
    /// and capital-reserved has to be driven to a terminal state; refusing to
    /// drive it would strand it. The reserve preconditions (capital, revision,
    /// kill, pause, fresh broker truth, an owned lot for a sell) are judged
    /// before the write too, so each refusal is a `HostError::Contract` with no
    /// row written and the writer not fenced.
    pub fn submit_execution_plan(
        &mut self,
        plan: ExecutionPlan,
        mode: stock_domain::exec_mode::ExecutionMode,
        now: Time,
        fault: CrashPoint,
    ) -> Result<String> {
        self.guard(now)?;
        if self.fsm.state() == ServiceState::Draining {
            return Err(HostError::Contract("service is draining"));
        }
        if plan.purpose.is_new_risk() && self.clock.blocks_new_risk() {
            return Err(HostError::Contract(
                "clock health degraded: new risk is blocked",
            ));
        }
        let result = self.durable.submit_plan(plan, mode, now, fault);
        let id = self.storage_result(result)?;
        self.refresh_counts_or_fence()?;
        Ok(id)
    }

    /// Runtime: hands off `plan` as a broker order that already happened
    /// (`crate::paper_adopt`, `IntentHandoff::adopted`): capital is reserved and
    /// the intent registered as [`HostService::submit_execution_plan`] does, but
    /// no new-risk gate stands before it — clock, kill, pause, broker truth: the
    /// broker already holds what it bought. Execd records `adopted` instead of
    /// sending ([`HostService::apply_adopted`]). A `PAPER` plan only.
    pub fn submit_adopted_plan(
        &mut self,
        plan: ExecutionPlan,
        adopted: crate::execution::AdoptedOrder,
        now: Time,
    ) -> Result<String> {
        self.guard(now)?;
        if self.fsm.state() == ServiceState::Draining {
            return Err(HostError::Contract("service is draining"));
        }
        let result = self.durable.submit_adopted(
            plan,
            stock_domain::exec_mode::ExecutionMode::Paper,
            adopted,
            now,
        );
        let id = self.storage_result(result)?;
        self.refresh_counts_or_fence()?;
        Ok(id)
    }

    /// Execd: records an adopted order's broker events in place of a send
    /// (`DurableExecution::apply_adopted`); a second call records nothing new.
    pub fn apply_adopted(&mut self, intent_id: &str, now: Time) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.apply_adopted(intent_id, now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Releases the writer lease of a process that ran no loop — an offline
    /// operator command over a stopped platform (`crate::paper_adopt`), which
    /// leaves no order working — so the platform's next boot claims the file at
    /// once. The service takes no further call.
    pub fn release_offline(&mut self, now: Time) -> Result<()> {
        self.guard(now)?;
        if let Some(mut keeper) = self.keeper.take() {
            keeper.stop_and_join();
        }
        if let Some(mut monitor) = self.integrity.take() {
            monitor.stop_and_join();
        }
        let result = self.durable.release();
        self.storage_result(result)?;
        self.fenced = true;
        Ok(())
    }

    /// Execd-only adapter driver. This interface has no physical submit method.
    pub fn drive_execution(
        &mut self,
        intent_id: &str,
        adapter: &mut impl ExecutionAdapter,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.drive(intent_id, adapter, now, fault);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Execd only: the intents `drive_execution` still owes a call at `now`, in
    /// id order — never submitted, waiting for the venue's answer to a cancel
    /// (no sooner than the re-drive interval after the venue was last asked),
    /// or holding a cancel attempt their state now admits. This is how the
    /// execd loop learns what a received `Intent` or `Cancel` frame asked of it.
    pub fn drive_queue(&self, now: Time) -> Result<Vec<String>> {
        self.durable.drive_queue(now)
    }

    /// Execd only: the working orders (`ACK`/`PARTIAL`) the venue is due to be
    /// asked about at `now`, in id order. `drive_execution` on one asks the
    /// venue what became of it (`ExecutionAdapter::progress`); listed apart
    /// from `drive_queue` so new intents and cancels can go first.
    pub fn progress_queue(&self, now: Time) -> Result<Vec<String>> {
        self.durable.progress_queue(now)
    }

    // ── runner seam (Shadow runner wave 2) ──────────────────────────────────

    /// One account's capital and every new-risk gate, read-only
    /// ([`CapitalView`]). Never fences: a refused or failed read is returned
    /// and the writer is untouched. `now` is the instant the clock and the
    /// account's broker reads are judged at: an account execd states broker
    /// reads for (`Wire::BrokerCash`, [`crate::execution::BrokerReadStatus`])
    /// admits new risk in no instrument while they are not fresh (FIX-1025 D2)
    /// — the one rule; no instrument's own broker row refuses it. While new
    /// risk is admitted, an instrument whose row does not admit it on its own
    /// (none, lapsed, diverged, recovering) is stamped `MATCHED` at the reads'
    /// instant — the older of the two reads, valid to their freshness bound; a
    /// Shadow account, which has no broker, at `now` — with no broker quantity
    /// (`position_qty` `None`: nothing the broker stated is claimed). A Shadow
    /// row that admits it on its own keeps its stamp and its stated quantity.
    ///
    /// FIX-1025 A10 (정민님 2026-10-25: the broker's holding is the answer): a
    /// broker account's stamps are built from execd's last balance answer alone
    /// — the file's `execution_truth` rows are not read for it — each with the
    /// holding the answer states of the instrument
    /// ([`crate::execution::BrokerBalanceFacts::holding_qty`]), observed at the
    /// answer's instant, unless the instrument's orders are unsettled since
    /// ([`Self::instruments_unsettled_since`]): then no quantity is claimed.
    /// A venue that keeps no periodic reads but states a balance (Toss: its
    /// `realtime-order` channel stands in for the open-orders read, LIVE-3)
    /// is stamped from that balance the same way, each stamp observed at
    /// `now` — no reads to judge, so new risk is not refused by the stamp's
    /// age — and valid while the venue's cash answer is.
    pub fn capital_view(
        &self,
        account: &stock_execution::AccountKey,
        now: Time,
    ) -> Result<CapitalView> {
        self.capital_view_at(account, now, now)
    }

    /// [`Self::capital_view`] whose broker reads are judged fresh at `reads_at`, not at `now`
    /// (OVERHAUL-1103 item 2): the runner's tick decides at its start, while the reads it judges
    /// are the latest execd delivered — some during the tick, after its start (a pump between
    /// its stages). Judged at the start, such a read was "−N ms ago" and refused as stale (11-03:
    /// 357 such refusals, the instruments' truth cleared with them). `reads_at` is a clock
    /// sample taken after the reads were delivered, so a read's age is its true age; a read
    /// still after it is out of clock order and not fresh. Everything else is at `now`.
    pub fn capital_view_at(
        &self,
        account: &stock_execution::AccountKey,
        now: Time,
        reads_at: Time,
    ) -> Result<CapitalView> {
        let mut view = self.durable.capital_view(account)?;
        view.clock_blocks_new_risk = self.clock_health(now).blocks_new_risk();
        view.draining = !self.fsm.state().accepts_readiness_observation();
        // FIX-1025 A9: the broker's total of a fresh balance, at the account's scale.
        view.broker_equity = self
            .broker_cash(account.account_id())
            .filter(|cash| cash.market == account.market())
            .and_then(|cash| cash.balance.as_ref())
            .and_then(|balance| balance.total_eval)
            .filter(|total| total.scale() == view.scale);
        let reads = self
            .broker_cash(account.account_id())
            .and_then(|cash| cash.reads);
        // A balance of this market from a venue that states no reads (Toss).
        let balance_validity = self
            .broker_cash(account.account_id())
            .filter(|cash| reads.is_none() && cash.market == account.market())
            .filter(|cash| cash.balance.is_some())
            .map(|cash| cash.valid_until_ns);
        let stamp = match (reads, balance_validity) {
            (Some(reads), _) if !reads.fresh_at(reads_at.unix_ns) => None,
            (Some(reads), _) => reads
                .balance_at_ns
                .zip(reads.orders_at_ns)
                .map(|(balance, orders)| balance.min(orders))
                .zip(reads.fresh_until_ns),
            (None, Some(valid_until_ns)) => Some((now.unix_ns, valid_until_ns)),
            (None, None) => Some((now.unix_ns, now.unix_ns)),
        };
        let Some((observed_at_ns, valid_until_ns)) = stamp else {
            view.fresh_instruments.clear();
            return Ok(view);
        };
        if reads.is_some() || balance_validity.is_some() {
            let balance = self
                .broker_cash(account.account_id())
                .filter(|cash| cash.market == account.market())
                .and_then(|cash| cash.balance.as_ref());
            let unsettled = match balance {
                Some(balance) => self.durable.instruments_unsettled_since(account, balance)?,
                None => std::collections::BTreeSet::new(),
            };
            let rows = view
                .fresh_instruments
                .iter()
                .map(|instrument| {
                    let settled = balance.filter(|_| !unsettled.contains(instrument));
                    let held = settled.and_then(|balance| {
                        balance
                            .holding_qty(instrument)
                            .map(|qty| (qty, balance.as_of_ns))
                    });
                    (
                        instrument.clone(),
                        crate::execution::BrokerTruthStamp {
                            state: "MATCHED".to_owned(),
                            observed_at_ns: held.map_or(observed_at_ns, |(_, at)| at),
                            valid_until_ns,
                            position_qty: held.map(|(qty, _)| qty),
                            market_value: settled
                                .filter(|_| held.is_some())
                                .and_then(|balance| balance.holding_value(instrument, view.scale)),
                            position_cost: settled
                                .filter(|_| held.is_some())
                                .and_then(|balance| balance.holding_cost(instrument, view.scale)),
                        },
                    )
                })
                .collect();
            view.broker_truth = Some(rows);
            return Ok(view);
        }
        if let Some(rows) = view.broker_truth.as_mut() {
            for instrument in &view.fresh_instruments {
                let admits = rows.get(instrument).is_some_and(|row| {
                    stock_features::truth_admits_new_risk(
                        &row.state,
                        row.observed_at_ns,
                        now.unix_ns,
                    )
                });
                if !admits {
                    rows.insert(
                        instrument.clone(),
                        crate::execution::BrokerTruthStamp {
                            state: "MATCHED".to_owned(),
                            observed_at_ns,
                            valid_until_ns,
                            position_qty: None,
                            market_value: None,
                            position_cost: None,
                        },
                    );
                }
            }
        }
        Ok(view)
    }

    /// Runtime: the instruments of `account` whose holding the broker answer
    /// `balance` may not state as the ledger counts it — a fill received since,
    /// or an order the broker's newer count does not confirm (FIX-1025 A10).
    /// Read-only.
    pub fn instruments_unsettled_since(
        &self,
        account: &stock_execution::AccountKey,
        balance: &crate::execution::BrokerBalanceFacts,
    ) -> Result<std::collections::BTreeSet<String>> {
        self.durable.instruments_unsettled_since(account, balance)
    }

    /// Runtime: what `account`'s live BUY reservations created after
    /// `as_of_ns` hold — the buys a broker answer as of then cannot count yet
    /// (FIX-1025 A9). Read-only.
    pub fn buys_reserved_after(
        &self,
        account: &stock_execution::AccountKey,
        as_of_ns: i64,
    ) -> Result<i64> {
        self.durable.buys_reserved_after(account, as_of_ns)
    }

    /// Every open lot of `account` ([`OpenLot`]), read-only.
    pub fn open_lots(&self, account: &stock_execution::AccountKey) -> Result<Vec<OpenLot>> {
        self.durable.open_lots(account)
    }

    /// Every non-terminal order of `account` ([`WorkingOrder`]), read-only.
    pub fn working_orders(
        &self,
        account: &stock_execution::AccountKey,
    ) -> Result<Vec<WorkingOrder>> {
        self.durable.working_orders(account)
    }

    /// Execution events the runtime applied after `cursor`, in its commit
    /// order, at most `limit` (`1..=1024`) — the input of the runner's
    /// `manage.on_execution` step. Read-only.
    pub fn execution_events_after(
        &self,
        cursor: u64,
        limit: usize,
    ) -> Result<Vec<ExecutionEventRecord>> {
        self.durable.execution_events_after(cursor, limit)
    }

    /// The latest `ReconcileResolved` event the runtime applied for `intent_id`, as the
    /// runner's step ④ would read it, or `None` — read-only.
    pub fn latest_reconcile_of(&self, intent_id: &str) -> Result<Option<ExecutionEventRecord>> {
        self.durable.latest_reconcile_of(intent_id)
    }

    /// OVERHAUL-1103 O-24b: the reason of the latest `PreflightDenied` or `Rejected` event of
    /// `intent_id` (as execd stated it), or `None` — read-only.
    pub fn latest_refusal_of(&self, intent_id: &str) -> Result<Option<String>> {
        self.durable.latest_refusal_of(intent_id)
    }

    /// Human protective handoffs nothing has discharged yet, read-only.
    pub fn unresolved_protect_handoffs(&self) -> Result<Vec<ProtectHandoff>> {
        self.durable.unresolved_protect_handoffs()
    }

    /// A person's order handoffs no tick has resolved yet (§9-3), read-only, in the order
    /// they were accepted.
    pub fn unresolved_order_handoffs(&self) -> Result<Vec<stock_runtime::human::HumanHandoff>> {
        self.durable.unresolved_order_handoffs()
    }

    /// A person's order of intent `intent_id` as an `ORDER` command reads it, with its state and
    /// time in force (§9-3 U8), read-only.
    pub(crate) fn human_order(
        &self,
        intent_id: &str,
    ) -> Result<Option<crate::service::durable::control::HumanOrderRow>> {
        self.durable.human_order(intent_id)
    }

    /// The person's `NEW_ENTRY` or `ADD` handoff that placed the order `intent_id`, through every
    /// correction that replaced it (§9-3 U8), read-only.
    pub fn placing_handoff(
        &self,
        intent_id: &str,
    ) -> Result<Option<stock_runtime::human::HumanHandoff>> {
        self.durable.placing_handoff(intent_id)
    }

    /// What a person's held-back order handoffs wait on now, by command (lead 6e 10-15,
    /// `human_handoff_waits`), read-only.
    pub fn human_handoff_waits(
        &self,
    ) -> Result<std::collections::BTreeMap<String, crate::execution::HumanWait>> {
        self.durable.human_handoff_waits()
    }

    /// Runtime: every human protective handoff whose own `expires_at_ns` has passed at
    /// `now` stops holding its lot — the durable `EXPIRY` resolution the account's next
    /// protective command would write — in one write transaction; how many it resolved.
    /// The runner sweeps every tick (lead 6e 10-14), so an expired handoff no longer holds
    /// its lot until a later command happens to arrive: while it is unresolved a capital
    /// action of its instrument is refused (`execution::apply_corporate_action`). Refused
    /// on a fenced writer; a durable failure fences.
    pub fn expire_protect_handoffs(&mut self, now: Time) -> Result<usize> {
        if self.fenced {
            return Err(HostError::Fenced);
        }
        let result = self.durable.expire_protect_handoffs(now.unix_ns);
        self.storage_result(result)
    }

    /// The OPS-15 counts of what this process's commits and receipts decided,
    /// for `observability::Sampler::absorb_host` (which also takes the trace
    /// stages out of it).
    pub fn tally_mut(&mut self) -> &mut crate::observability::HostTally {
        self.durable.tally_mut()
    }

    /// Commits one runner tick in one `runtime.sqlite` transaction
    /// ([`TickCommit`]).
    ///
    /// The last recorded tick handed in again byte for byte is answered first,
    /// with its receipt and nothing written, whatever changed since. Every
    /// refusal is decided before the transaction and costs nothing: no row, no
    /// frame, no fence — `HostError::Contract`. The host's own gates come next:
    /// while draining only `PROTECTIVE_EXIT` plans are admitted, and a plan
    /// that adds risk is refused while clock health blocks new risk. Cancels
    /// are not gated by purpose: a cancel changes no position and releases
    /// capital only on the broker's `CancelAck`, but cancelling a protective
    /// exit leaves its lot unprotected, which is the runner's decision to own.
    /// A failure inside the transaction is a defect and fences the writer like
    /// any durable failure.
    pub fn commit_tick(
        &mut self,
        commit: TickCommit,
        mode: stock_domain::exec_mode::ExecutionMode,
        now: Time,
        fault: CrashPoint,
    ) -> Result<TickReceipt> {
        self.commit_tick_with_modes(commit, mode, &std::collections::BTreeMap::new(), now, fault)
    }

    /// [`HostService::commit_tick`] with the plans of the accounts in
    /// `account_modes` handed off in that account's mode instead of `mode`
    /// (`plan/LIVE.md` LIVE-13 U4: a runner's paper account beside its Shadow
    /// account, one tick, one transaction). Only `PAPER` may be named, and
    /// only beside a `SHADOW` tick; anything else is refused. An empty map is
    /// [`HostService::commit_tick`] exactly — the same digest, so a tick
    /// recorded before is still recognised.
    pub fn commit_tick_with_modes(
        &mut self,
        commit: TickCommit,
        mode: stock_domain::exec_mode::ExecutionMode,
        account_modes: &std::collections::BTreeMap<String, stock_domain::exec_mode::ExecutionMode>,
        now: Time,
        fault: CrashPoint,
    ) -> Result<TickReceipt> {
        self.guard(now)?;
        if self.fsm.kind() != ServiceKind::Runtime {
            return Err(HostError::Contract("only the runtime commits ticks"));
        }
        let replayed = self.durable.replayed_tick(&commit, mode, account_modes);
        if let Some(receipt) = self.storage_result(replayed)? {
            return Ok(receipt);
        }
        let draining = !self.fsm.state().accepts_readiness_observation();
        for plan in &commit.plans {
            if draining && plan.purpose != stock_position::Purpose::ProtectiveExit {
                return Err(HostError::Contract(
                    "service is draining: only protective exits are admitted",
                ));
            }
            if plan.purpose.is_new_risk() && self.clock.blocks_new_risk() {
                return Err(HostError::Contract(
                    "clock health degraded: new risk is blocked",
                ));
            }
        }
        let result = self
            .durable
            .commit_tick(&commit, mode, account_modes, now, fault);
        let receipt = self.storage_result(result)?;
        self.refresh_counts_or_fence()?;
        Ok(receipt)
    }

    /// Everything a restarted runner continues from ([`RunnerState`]),
    /// read-only: the engine sequence, candidate records, Families, position
    /// states, unsealed runs and the last journal number.
    pub fn runner_state(&self) -> Result<RunnerState> {
        self.durable.runner_state()
    }

    /// Execution frames (plans and cancels) the outbox still admits before
    /// `commit_tick` refuses a whole tick for backpressure. Read-only; never
    /// fences.
    pub fn outbox_room(&self) -> Result<u64> {
        self.durable.outbox_room()
    }

    /// The active strategy set, each member re-verified under `ctx` — the
    /// context the packages were registered under (`crate::packages::context`).
    /// Revision 0 with no member when nothing was ever activated. Read-only;
    /// never fences: a refused or failed read is returned as it failed.
    pub fn active_set(
        &self,
        ctx: &stock_strategy::ir::CompileContext<'_>,
    ) -> Result<stock_strategy::registry::store::ActiveSet> {
        self.durable.active_set(ctx)
    }

    /// The runner's `STATE_RECOVERED` statement (`IMP-60` §8): it has rebuilt
    /// its state from this file, so a runtime whose domain is not empty can
    /// become READY. Until it says so, only an empty domain counts as
    /// recovered. Runtime only; the statement holds for the rest of this
    /// process's life.
    pub fn note_state_recovered(&mut self, now: Time) -> Result<()> {
        self.guard(now)?;
        if self.fsm.kind() != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "only the runtime recovers runner state",
            ));
        }
        self.state_recovered = true;
        if self.fsm.state().accepts_readiness_observation() {
            self.evidence.record(statement(
                ReadyCondition::StateRecovered,
                true,
                STATE_RECOVERED_BY_RUNNER,
                self.host_instant(now),
            )?)?;
            self.fsm.observe(&self.evidence, now.monotonic_ns)?;
        }
        Ok(())
    }

    pub fn intake_execution(
        &mut self,
        event_id: &str,
        intent_id: &str,
        event: stock_execution::OrderEvent,
        now: Time,
        fault: CrashPoint,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.intake(event_id, intent_id, event, now, fault);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    /// Runtime: the newest broker cash observation execd sent for
    /// `account_id` (`Wire::BrokerCash`), when one arrived in this process's
    /// life. `None` is "not known" — a runner holds new risk on the account
    /// (`NOT_READY`) — and a present one may still be stale or past its
    /// validity (`BrokerCashObservation::usable_at`).
    pub fn broker_cash(
        &self,
        account_id: &str,
    ) -> Option<&crate::execution::BrokerCashObservation> {
        self.broker_cash.get(account_id)
    }

    /// Runtime: every account's newest broker cash observation, in account order.
    pub fn broker_cash_all(
        &self,
    ) -> impl Iterator<Item = &crate::execution::BrokerCashObservation> {
        self.broker_cash.values()
    }

    /// Keeps `observation` when it is the newest for its account: a replayed
    /// or reordered older one never replaces a newer one.
    fn note_broker_cash(&mut self, observation: crate::execution::BrokerCashObservation) {
        let newer = self
            .broker_cash
            .get(&observation.account_id)
            .is_none_or(|held| held.observed_at_ns < observation.observed_at_ns);
        if newer {
            self.broker_cash
                .insert(observation.account_id.clone(), observation);
        }
    }

    pub fn reconcile_execution(
        &mut self,
        observation: ReconcileObservation,
        now: Time,
    ) -> Result<()> {
        self.guard(now)?;
        let result = self.durable.reconcile_observation(observation, now);
        self.storage_result(result)?;
        self.refresh_counts_or_fence()
    }

    pub fn disconnect(&mut self, now: Time, reason: &'static str) -> Result<()> {
        self.durable.disconnected(now.monotonic_ns);
        self.peer_seen_mono = None;
        self.peer_heard = false;
        self.connection_open = false;
        self.fault = Some(reason);
        self.withdraw_peer(now)
    }

    fn withdraw_peer(&mut self, now: Time) -> Result<()> {
        if self.fsm.kind() == ServiceKind::Runtime {
            self.evidence.record(statement(
                ReadyCondition::ExecdHandshake,
                false,
                "execution peer unavailable",
                self.host_instant(now),
            )?)?;
            self.evidence.record(statement(
                ReadyCondition::CommonTruthHealth,
                false,
                "broker truth unavailable",
                self.host_instant(now),
            )?)?;
        }
        if self.fsm.state().accepts_readiness_observation() {
            self.fsm.observe(&self.evidence, now.monotonic_ns)?;
        }
        Ok(())
    }

    fn check_peer(&self, id: &str) -> Result<()> {
        if !self.durable.connected() || id != self.durable.session_id() {
            return Err(HostError::Contract("unconnected or mismatched session"));
        }
        Ok(())
    }

    fn met(&self, condition: ReadyCondition) -> bool {
        self.evidence
            .statement(condition)
            .is_some_and(|s| s.status() == ConditionStatus::Met)
    }

    fn observe(&mut self, observations: Vec<ConditionStatement>, now: Time) -> Result<()> {
        let mut evidence = ReadyEvidence::new(self.fsm.kind());
        // The host's own statements below may restate a condition a producer stated in this
        // batch (StateRecovered). Producers stamp the wall reading, the host its monotonic
        // projection; when the OS slews the wall clock ahead of the projection (2026-09-29, the
        // time service unsynchronised after a reboot: 100 ns) the host's restatement read as
        // older and the evidence refused it — four boots failed on it. The host stamps no
        // earlier than the newest accepted producer statement (never later than `now`, which
        // every accepted statement is at or before).
        let mut produced_through = i64::MIN;
        for observation in observations {
            if matches!(
                observation.condition(),
                ReadyCondition::SchemaMigrationDone | ReadyCondition::ExecdHandshake
            ) {
                self.fence("INVALID_READINESS_EVIDENCE");
                return Err(HostError::Contract(
                    "invalid or host-owned readiness condition",
                ));
            }
            if observation.observed_at_ns() > now.unix_ns {
                // Evidence stamped after the current wall reading. Against a
                // healthy clock that instant cannot exist, so it is a fabricated
                // observation and fences. Against a degraded one the jump itself
                // explains it, and the answer is to refuse the evidence, not the
                // writer: an unusable statement is an absent statement, which
                // leaves the condition NotMet and the service short of READY.
                if self.clock.healthy {
                    self.fence("INVALID_READINESS_EVIDENCE");
                    return Err(HostError::Contract(
                        "invalid or host-owned readiness condition",
                    ));
                }
                continue;
            }
            produced_through = produced_through.max(observation.observed_at_ns());
            evidence.record(observation)?;
        }
        let host_at = {
            let projected = self.host_instant(now);
            Time {
                unix_ns: projected.unix_ns.max(produced_through),
                ..projected
            }
        };
        if self.fsm.kind() == ServiceKind::Runtime {
            evidence.record(statement(
                ReadyCondition::SchemaMigrationDone,
                self.host_verified(now),
                "user_version+quick_check read; host inventory, compatibility, health required",
                host_at,
            )?)?;
            // Empty local domain state is fully recovered by reading it; existing
            // positions/orders require the runner's assertion that it rebuilt
            // them (`note_state_recovered`).
            if self.state_recovered {
                evidence.record(statement(
                    ReadyCondition::StateRecovered,
                    true,
                    STATE_RECOVERED_BY_RUNNER,
                    host_at,
                )?)?;
            } else if self.durable.empty_domain()? {
                evidence.record(statement(
                    ReadyCondition::StateRecovered,
                    true,
                    "empty domain; durable IPC checkpoint restored",
                    host_at,
                )?)?;
            }
            evidence.record(statement(
                ReadyCondition::ExecdHandshake,
                self.durable.connected(),
                "execution session health",
                host_at,
            )?)?;
            if !self.durable.connected() {
                evidence.record(statement(
                    ReadyCondition::CommonTruthHealth,
                    false,
                    "execd unavailable",
                    host_at,
                )?)?;
            }
        }
        if self.fsm.kind() == ServiceKind::Execd && !self.host_verified(now) {
            // The host's refusal overrides whatever a producer stated about
            // credentials. It is stamped no older than that statement: the set
            // refuses an older observation replacing a newer one, and the
            // producer stamps with the wall reading while the host projects
            // from its anchor, so a wall clock that ran ahead of the projection
            // would otherwise turn this override into a fence.
            let mut at = self.host_instant(now);
            if let Some(stated) = evidence.statement(ReadyCondition::CredentialHealth) {
                at.unix_ns = at.unix_ns.max(stated.observed_at_ns());
            }
            evidence.record(statement(
                ReadyCondition::CredentialHealth,
                false,
                "host inventory, compatibility and credential ownership unverified",
                at,
            )?)?;
        }
        self.evidence = evidence;
        if self.fsm.state().accepts_readiness_observation() {
            self.fsm.observe(&self.evidence, now.monotonic_ns)?;
        }
        Ok(())
    }

    /// The unix instant the lease clock is at, projected from the boot anchor
    /// over monotonic time.
    ///
    /// The `writer_lease` row stores a unix instant because a contender in
    /// another process has to compare it with its own clock. What the row must
    /// *not* inherit is this host's OS clock steps: a lease is an elapsed-time
    /// contract, and OPS-17 puts elapsed time on the monotonic clock. Projecting
    /// keeps the row advancing at the true rate through an NTP step, so a jump
    /// can no longer age a lease this process is in fact still renewing.
    ///
    /// Fencing is untouched by this. Ownership, role, pid and token are compared
    /// exactly as before, a row that no longer names us is still `LeaseLost`, and
    /// a contender still judges liveness on its own clock: if our anchor is the
    /// wrong one, the takeover happens and our next renewal fails closed.
    fn lease_time(&self, now: Time) -> Time {
        Time {
            monotonic_ns: now.monotonic_ns,
            // Saturating: the anchor is a real unix instant and the elapsed
            // monotonic time added to it overflows i64 no earlier than year
            // 2262, which no process reaches.
            unix_ns: now
                .monotonic_ns
                .checked_sub(self.anchor.monotonic_ns)
                .and_then(|elapsed| self.anchor.unix_ns.checked_add(elapsed))
                .unwrap_or(i64::MAX),
        }
    }

    /// The instant host-authored readiness evidence is stamped with.
    ///
    /// The same monotonic projection the lease uses, for the same reason: these
    /// statements live in one accumulating [`ReadyEvidence`], which refuses an
    /// observation older than the one it replaces. Stamping them with the raw
    /// wall reading made a backwards OS step refuse the host's own evidence and
    /// fence the service — a clock incident turned into a lifecycle failure.
    /// Evidence supplied by a producer keeps the producer's own instant.
    fn host_instant(&self, now: Time) -> Time {
        self.lease_time(now)
    }

    /// Publishes one external clock measurement (`crate::clock_sync`).
    ///
    /// This is the producer seam IN-0014 P0-6 asks for. The local axis of
    /// [`ClockHealth`] cannot supply it: it is anchored on the very clock it
    /// judges, so it certifies a machine that has been stably wrong since boot.
    ///
    /// A failed attempt does **not** discard the held measurement. Ordinary
    /// packet loss must not block trading, and the age limit — five sample
    /// intervals — is exactly that tolerance: a source that has genuinely gone
    /// away ages its last answer into `STALE` and blocks new risk on its own,
    /// while the fault code says why nothing newer arrived. A measurement older
    /// than the one already held is not an update; out-of-order delivery may not
    /// rewind freshness.
    pub fn note_clock_sync(
        &mut self,
        sample: std::result::Result<crate::clock_sync::ClockSyncVerdict, &'static str>,
        policy: &crate::clock_sync::ClockSyncPolicy,
        now: Time,
    ) {
        self.clock_sync_policy = Some(policy.clone());
        match sample {
            Ok(verdict) => {
                if self
                    .clock_sync
                    .as_ref()
                    .is_none_or(|held| verdict.measured_mono_ns >= held.measured_mono_ns)
                {
                    self.clock_sync = Some(verdict);
                }
                self.clock_sync_fault = None;
            }
            Err(code) => self.clock_sync_fault = Some(code),
        }
        self.clock = self.clock_health(now);
    }

    /// The two-axis OPS-17 verdict.
    ///
    /// **Local axis.** The OS wall reading compared with the monotonic
    /// projection of the anchor. The budget is the lease heartbeat interval,
    /// derived rather than chosen: the heartbeat is the time scale on which this
    /// host's durable authority is judged, so a wall/monotonic divergence of a
    /// whole heartbeat is exactly the size of skew that can flip another
    /// process's liveness verdict about us. The offset is cumulative from the
    /// anchor, so it does not self-heal: an NTP correction larger than the
    /// budget keeps new risk blocked until the service is restarted and
    /// re-anchored — a deliberate operator act, not a silent re-baseline.
    ///
    /// **External axis.** The authoritative offset, judged against the declared
    /// skew budget and age limit. Freshness is decided first: a measurement that
    /// is too old says nothing about the clock *now*, whatever it said then.
    ///
    /// Both must pass. That conjunction is the whole of `GPT-AUTO-CHECK-0058`
    /// P0-1: local self-consistency is not evidence of Windows Time/NTP health
    /// and is never allowed to stand in for it.
    fn clock_health(&self, now: Time) -> ClockHealth {
        let budget_ns = self.durable.policy().heartbeat_ns();
        let offset_ns = now
            .unix_ns
            .checked_sub(self.lease_time(now).unix_ns)
            .unwrap_or(i64::MAX);
        let local_healthy = offset_ns.saturating_abs() <= budget_ns;
        let (skew_budget_ns, max_age_ns) = self
            .clock_sync_policy
            .as_ref()
            .map_or((0, 0), |policy| (policy.skew_budget_ns, policy.max_age_ns));
        let (status, external) = match &self.clock_sync {
            None => (ClockSyncStatus::Unknown, None),
            Some(verdict) => {
                let age_ns = now.monotonic_ns.saturating_sub(verdict.measured_mono_ns);
                let status = if age_ns > max_age_ns {
                    ClockSyncStatus::Stale
                } else if verdict.offset_ns.saturating_abs() > skew_budget_ns {
                    ClockSyncStatus::Skewed
                } else {
                    ClockSyncStatus::Healthy
                };
                (
                    status,
                    Some(ExternalClock {
                        source: verdict.source.clone(),
                        offset_ns: verdict.offset_ns,
                        rtt_ns: verdict.rtt_ns,
                        age_ns,
                    }),
                )
            }
        };
        ClockHealth {
            offset_ns,
            budget_ns,
            local_healthy,
            status,
            external,
            skew_budget_ns,
            max_age_ns,
            sync_fault: self.clock_sync_fault,
            healthy: local_healthy && matches!(status, ClockSyncStatus::Healthy),
        }
    }

    fn guard(&mut self, now: Time) -> Result<()> {
        if self.fenced {
            return Err(HostError::Fenced);
        }
        if self.fsm.state() == ServiceState::Stopped {
            return Err(HostError::Contract("service stopped"));
        }
        // A damaged file found off the loop fences at the next host call, the
        // same fault the inline read raised (`storage_result`).
        if self
            .integrity
            .as_ref()
            .is_some_and(integrity::IntegrityHandle::failed)
        {
            self.fence("DURABLE_STATE_FAILED");
            return Err(HostError::Fenced);
        }
        // The monotonic clock is the one every duration, deadline and lease age
        // is measured on. A regression there means the duration source itself is
        // broken and no elapsed time can be trusted: still a hard fence.
        if now.monotonic_ns < self.last_time.monotonic_ns {
            self.fence("MONOTONIC_REGRESSION");
            return Err(HostError::Fenced);
        }
        // A wall-clock step (NTP correction, operator edit, resume from sleep)
        // is an OS clock incident, not a loss of writer authority. It degrades
        // clock health and blocks new risk; protective and reconcile paths stay
        // callable, which is what the fault contract requires and what fencing
        // on a backwards `unix_ns` used to take away.
        self.clock = self.clock_health(now);
        let lease_now = self.lease_time(now);
        let policy = self.durable.policy();
        if let Some(keeper) = &self.keeper {
            // The keeper renews; the loop judges. Its renewal may be newer
            // than the `now` this call was handed (it runs concurrently), so
            // the age is floored at zero — never read as a clock regression.
            if keeper.lost() {
                self.fence("LEASE_HEARTBEAT_FAILED");
                return Err(HostError::Fenced);
            }
            let renewed = keeper.renewed_mono().min(now.monotonic_ns);
            let health = policy.health(renewed, now.monotonic_ns)?;
            if health.self_fence_recommended() || !matches!(self.durable.holds_lease(), Ok(true)) {
                self.fence("LEASE_HEALTH_FAILED");
                return Err(HostError::Fenced);
            }
            self.last_heartbeat_mono = renewed;
        } else {
            self.renew_on_loop(now, lease_now)?;
        }
        self.last_time = now;
        if !self.host_verified(now) && self.fsm.state().accepts_readiness_observation() {
            self.evidence.record(statement(
                if self.fsm.kind() == ServiceKind::Runtime {
                    ReadyCondition::SchemaMigrationDone
                } else {
                    ReadyCondition::CredentialHealth
                },
                false,
                "host safety evidence absent or expired",
                self.host_instant(now),
            )?)?;
            self.fsm.observe(&self.evidence, now.monotonic_ns)?;
        }
        Ok(())
    }

    /// The loop's own heartbeat, for a service without a keeper (the
    /// deterministic drivers the goldens use): judged on the loop's last
    /// renewal and the row, renewed once an interval has passed.
    fn renew_on_loop(&mut self, now: Time, lease_now: Time) -> Result<()> {
        let policy = self.durable.policy();
        let monotonic_health = policy.health(self.last_heartbeat_mono, now.monotonic_ns)?;
        let health = self.durable.lease_health(lease_now);
        if monotonic_health.self_fence_recommended()
            || !matches!(health, Ok(h) if !h.self_fence_recommended())
        {
            self.fence("LEASE_HEALTH_FAILED");
            return Err(HostError::Fenced);
        }
        if monotonic_health.age_ns >= policy.heartbeat_ns() {
            if self.durable.heartbeat(lease_now).is_err() {
                self.fence("LEASE_HEARTBEAT_FAILED");
                return Err(HostError::Fenced);
            }
            self.last_heartbeat_mono = now.monotonic_ns;
        }
        Ok(())
    }

    fn fence(&mut self, reason: &'static str) {
        // A fenced writer stops renewing and lets its lease lapse.
        if let Some(keeper) = &self.keeper {
            keeper.stop();
        }
        if let Some(monitor) = &self.integrity {
            monitor.stop();
        }
        self.fenced = true;
        self.fault = Some(reason);
        self.durable.disconnected(self.last_time.monotonic_ns);
        self.durable
            .disconnected_on(Link::Live, self.last_time.monotonic_ns);
        if self.fsm.state().accepts_readiness_observation() {
            // Last accepted time cannot regress. No lease release on fencing.
            let _ = self.fsm.begin_drain(self.last_time.monotonic_ns);
        }
    }

    fn storage_result<T>(&mut self, result: Result<T>) -> Result<T> {
        if let Err(HostError::Domain(error)) = &result {
            // Which storage error fenced the writer — the variant, and SQLite's own message
            // (no field values): 2026-10-20 execd fenced DURABLE_STATE_FAILED twelve times and
            // the exit line named only the code.
            if !self.fenced {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "DURABLE_STATE_FAILED",
                        "service": format!("{:?}", self.fsm.kind()),
                        "error": durable_error_kind(error),
                    })
                );
            }
            self.fence("DURABLE_STATE_FAILED");
        }
        result
    }

    fn refresh_counts(&mut self) -> Result<()> {
        let (pending, unacked, requests) = self.durable.counts()?;
        self.pending = pending;
        self.unacked_frames = unacked;
        self.reconcile_requests = requests;
        Ok(())
    }

    fn refresh_counts_or_fence(&mut self) -> Result<()> {
        let result = self.refresh_counts();
        self.storage_result(result)
    }

    fn begin_drain(&mut self, now: Time) -> Result<()> {
        if self.fsm.state().accepts_readiness_observation() {
            self.fsm.begin_drain(now.monotonic_ns)?;
        }
        Ok(())
    }

    fn advance_shutdown(&mut self, now: Time) -> Result<()> {
        let Some(step) = self.fsm.plan().and_then(|p| p.next_step()) else {
            self.shutdown_hold = None;
            return Ok(());
        };
        // SB-48 3(a): what the drain must still finish — working sells and,
        // past the cancel window, unanswered cancels are left at the broker.
        let cancel_window_over = self.fsm.plan().is_some_and(|plan| {
            now.monotonic_ns.saturating_sub(plan.started_at_ns()) > self.drain_cancel_window_ns
        });
        // Safety audit #7 F1: a live backup stop still to be placed again
        // after a touch order's end holds the drain, within its grace only.
        let restores = self.backup_restore_held(now);
        let result = self.durable.drain_counts(
            cancel_window_over,
            u32::try_from(restores.len()).unwrap_or(u32::MAX),
        );
        let pending = self.storage_result(result)?;
        self.shutdown_hold = self.shutdown_hold_for(step, pending, &restores)?;
        if self.shutdown_hold.is_some() {
            return Ok(());
        }
        // Written right before the lease goes: nothing after it can send or
        // take an order, so the record is the drain's last word (a failed step
        // writes it again on the next tick, over the same drain's file).
        if step == ShutdownStep::ReleaseLease && self.fsm.kind() == ServiceKind::Execd {
            self.record_drain_left(cancel_window_over, now);
        }
        match step {
            ShutdownStep::FlushDurable | ShutdownStep::PersistState => {
                // This process's own readers of the file go first: a read under
                // way holds an older snapshot and the FULL checkpoint answers
                // busy. The handle stays, so a sample judges its last check
                // (stale, never fenced) until the lease goes.
                self.quiet_background_readers();
                let result = self.durable.flush();
                if !self.storage_result(result)? {
                    // Not damage: the WAL holds every commit, fsynced.
                    eprintln!(
                        "{}",
                        serde_json::json!({
                            "event": "DURABLE_FLUSH_CHECKPOINT_BUSY",
                            "service": format!("{:?}", self.fsm.kind()),
                            "step": format!("{step:?}"),
                        })
                    );
                }
            }
            ShutdownStep::ReleaseLease => {
                // Nothing may renew what is being relinquished.
                if let Some(mut keeper) = self.keeper.take() {
                    keeper.stop_and_join();
                }
                // The monitor's connection closes with the service's authority.
                if let Some(mut monitor) = self.integrity.take() {
                    monitor.stop_and_join();
                }
                let result = self.durable.release();
                self.storage_result(result)?;
            }
            _ => {}
        }
        self.fsm.complete_step(step, pending, now.monotonic_ns)?;
        // Stop is pure; complete it immediately after release so the next tick
        // never tries to renew a lease which we deliberately relinquished.
        if step == ShutdownStep::ReleaseLease {
            self.fsm
                .complete_step(ShutdownStep::Stop, pending, now.monotonic_ns)?;
        }
        Ok(())
    }

    /// Stops this process's background readers of its own file before the
    /// drain's checkpoint and waits for them (their connections closed): the
    /// integrity monitor, whose thread also runs the WAL keeper (F6).
    fn quiet_background_readers(&mut self) {
        if let Some(monitor) = self.integrity.as_mut() {
            monitor.stop_and_join();
        }
    }

    /// SB-48 3(a): the orders this drain leaves working, written down for a
    /// person and the next boot (`drain_left`). Never holds the drain. With
    /// them, every live backup stop still not placed again — the drain
    /// stopped waiting on it past its grace (safety audit #7 F1) — with its
    /// lots.
    fn record_drain_left(&self, cancel_window_over: bool, now: Time) {
        let (orders, failed) = match self.durable.drain_left_working(cancel_window_over) {
            Ok(orders) => (orders, None),
            Err(error) => (Vec::new(), Some(error.to_string())),
        };
        let restores: Vec<crate::execution::toss_venue::BackupRestoreWait> = self
            .backup_restore
            .values()
            .map(|(_, wait)| wait.clone())
            .collect();
        let started = self.fsm.plan().map_or(now.unix_ns, |plan| {
            now.unix_ns
                .saturating_sub(now.monotonic_ns.saturating_sub(plan.started_at_ns()))
        });
        let left = drain_left::DrainLeft {
            schema: drain_left::DRAIN_LEFT_SCHEMA.to_owned(),
            session_id: self.durable.session_id().to_owned(),
            drain_started_at_ns: started,
            drain_ended_at_ns: now.unix_ns,
            result: match failed {
                Some(error) => format!("{}: {error}", drain_left::DRAIN_LEFT_READ_FAILED),
                None => drain_left::result_of(&orders, &restores),
            },
            protection_gaps: orders.iter().filter(|order| order.protection_gap).count(),
            orders,
            backup_restore_pending: restores,
            broker_reads: self
                .broker_cash
                .values()
                .filter_map(|cash| {
                    let reads = cash.reads?;
                    let age =
                        |at: Option<i64>| at.map(|at| now.unix_ns.saturating_sub(at) / 1_000_000);
                    Some(drain_left::BrokerReadAge {
                        account_id: cash.account_id.clone(),
                        balance_age_ms: age(reads.balance_at_ns),
                        orders_age_ms: age(reads.orders_at_ns),
                        ok: reads.ok,
                    })
                })
                .collect(),
            adoption: None,
        };
        drain_left::record(&self.directory, &left, now.unix_ns);
    }

    /// Why `step` cannot complete now, named; `None` when it can.
    ///
    /// A step that clears pending work, and the lease release, wait for no
    /// outstanding order or capital reservation — nor a live backup stop still
    /// to be placed again within its grace (`restores`, counted in `pending`
    /// and named) — and for the peer to have acknowledged the handoff
    /// ([`Self::unacked_handoff`]). Nothing else: the broker's readiness
    /// statements and its reconcile findings never hold a drain (FIX-1025 A2,
    /// 2026-10-25) — what rests at the broker is the broker's, and the drain's
    /// record names it with the last broker reads (`drain_left`).
    fn shutdown_hold_for(
        &self,
        step: ShutdownStep,
        pending: PendingWork,
        restores: &[String],
    ) -> Result<Option<String>> {
        if step.clears_pending_orders() || step == ShutdownStep::ReleaseLease {
            if !pending.is_clear() {
                let restoring = if restores.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; {}: the backup stop of {} is not yet placed again (held at most {} s)",
                        crate::execution::toss_venue::DRAIN_BACKUP_RESTORE_PENDING,
                        restores.join(", "),
                        self.drain_restore_grace_ns / 1_000_000_000
                    )
                };
                return Ok(Some(format!(
                    "PENDING_WORK: {} orders, {} capital reservations outstanding{restoring}",
                    pending.pending_orders, pending.capital_reservations
                )));
            }
            let unacked = self.unacked_handoff()?;
            if unacked != 0 {
                return Ok(Some(format!(
                    "UNACKED_HANDOFF: {unacked} execution frames the peer has not acknowledged"
                )));
            }
        }
        Ok(None)
    }

    /// The unacknowledged execution frames that hold a step clearing pending
    /// work.
    ///
    /// Every one of them while the peer is connected: it is there to take them.
    /// Execd with no runtime connected is held only by frames that carry more
    /// than a broker-truth restatement: the runtime drains and stops before
    /// execd does (the supervisor mirrors its drain), so a restatement that
    /// was in flight when it left can never be acknowledged. It is durable in
    /// the outbox, is replayed at the next handshake like every frame of a
    /// lost connection, and is superseded there by the next reconcile; it is
    /// no order, fill or request left in flight. An execution event, a cancel
    /// or any frame that cannot be read back still holds the step.
    fn unacked_handoff(&self) -> Result<u64> {
        if self.unacked_frames == 0
            || self.fsm.kind() != ServiceKind::Execd
            || self.durable.connected()
        {
            return Ok(self.unacked_frames);
        }
        self.durable.unacked_beyond_truth()
    }
}

fn statement(
    condition: ReadyCondition,
    met: bool,
    reference: &str,
    now: Time,
) -> Result<ConditionStatement> {
    Ok(ConditionStatement::new(
        condition,
        if met {
            ConditionStatus::Met
        } else {
            ConditionStatus::NotMet
        },
        EvidenceRef::new(reference)?,
        now.unix_ns,
    )?)
}

/// Optional supervisor predicate only. No process killing is implemented here.
/// PID/start identity must match before invoking the canonical owner/lease rule.
pub fn may_reap(
    child: &stock_runtime::reaper::ChildRecord,
    owner: ServiceKind,
    pid: stock_runtime::reaper::Pid,
    start_ns: i64,
    parent_alive: bool,
    now_ns: i64,
    ttl_ns: i64,
) -> Result<bool> {
    Ok(child.matches_observed(pid, start_ns)
        && stock_runtime::reaper::decide(child, owner, parent_alive, now_ns, ttl_ns)?.is_reap())
}
