//! Process supervisor: the parent of `stock-runtime.exe`, `stock-execd.exe`
//! and `stock-surface.exe`.
//!
//! `PLAN.md` OPS-17 and `ARCHITECTURE.md` §9-4 ask for a supervisor with child
//! lease/heartbeat, an orphan reaper, a boot dependency order, a graceful
//! shutdown that does not break pending orders or capital reservations, and a
//! runbook with zero hidden manual steps. This module is that supervisor;
//! `bin/stockctl.rs` is its command line.
//!
//! # Who may stop the platform, and who only follows
//!
//! A drain or a stop is an operator action, so it travels the one authenticated
//! path this project has: `stockctl drain|stop` → `HumanCommand` → `stock-human`
//! → the runtime's authenticated human pipe → a durable APPLIED/REJECTED
//! receipt (IN-0019, IN-0037, IN-0093). The supervisor takes **no** shutdown
//! request from anybody. It reads the runtime's published `lifecycle_state`,
//! and when the runtime has begun to drain it mirrors that decision onto execd,
//! which has no human pipe of its own. A supervisor that accepted a request
//! file would be a second, unauthenticated way to stop trading.
//!
//! A service's entire control channel is its own stdin/stdout
//! (`local.rs::commands` and `HostService::snapshot`), and only the process that
//! spawned it holds those handles. That is what the supervisor uses to pass the
//! mirrored `DRAIN`/`STOP` to execd and the surface, and to poll every child for
//! health; no new socket, named pipe or wire protocol is introduced.
//!
//! # Boot dependency order
//!
//! `IN-0041` defines runtime READY as *"migration·state recovery·calendar·execd
//! handshake 뒤"*, so the runtime is by construction **not** READY before execd
//! exists. The pre-execd gate is therefore "the runtime is serving and has not
//! begun to shut down", and the real handshake gate is applied afterwards:
//! both services must report `execution_connected == true`. Exceeding
//! `start_timeout_ms` at either gate terminates the children and exits non-zero.
//!
//! The read model starts **last** and its gate is that it is serving — never
//! that it is READY. `IMP-60` §8 declares no readiness conditions for it and the
//! lifecycle kernel refuses to answer readiness for a service nobody wrote
//! conditions for, so `STARTING` is its honest steady state
//! (`local.rs::surface`). The handshake gate is not applied to it either: it has
//! no execution transport at all, so `execution_connected` there would be the
//! absence of machinery rather than a link that failed.
//!
//! Shutdown is the reverse: the read model is the first service told to leave
//! and the core finishes afterwards, which is `IMP-60` §10's *"surface 먼저
//! 죽어도 core 는 계속 가능"* in the one order that is always safe.
//!
//! # The collector
//!
//! With a `[collector]` table in `stockctl.toml` the supervisor also parents
//! `stock-stream.exe` in its supervised mode ([`health::Child::Collector`]): it
//! starts after the read model and on the same gate (serving; it declares no
//! readiness), is told `STOP` first at shutdown, is restarted under the same
//! budget, and — owning no execution state — never takes the core down when
//! that budget is spent. Its orphan record is `stockctl.collector.json`
//! ([`lock::CollectorRecord`]).
//!
//! # The Toss account reader
//!
//! With a `[broker_view]` table the supervisor parents `stock-broker-view.exe`
//! ([`health::Child::BrokerView`]) on the collector's terms: started after it
//! (gated on serving), told `STOP` before it, restarted under the same budget,
//! and never the reason the core goes down — it owns no execution state and
//! can only read the Toss account (GET) into its own store. Its orphan record
//! is `stockctl.broker_view.json`.
//!
//! # The live execd
//!
//! With a `[live_execd]` table (a deployment declaring `[[live]]`,
//! `crate::live_config`) the supervisor also **adopts** `stock-execd-live.exe`
//! ([`health::Child::LiveExecd`], [`adopt`]). It runs as its own principal
//! (safety audit HIGH-1), so its scheduled task starts it and the supervisor
//! never spawns, opens or terminates it: right after execd it runs the task,
//! and speaks to the process over its control pipe — requests in, health out,
//! the stdin/stdout protocol one line per frame, the pipe owned by the live
//! execd's principal or not used. It owns execution state, so it is told
//! `DRAIN` with execd and `STOP` with it once settled (a working protective
//! sell keeps working, `AGENTS.md` §2), and a stop it does not follow ends its
//! task. But it is no boot gate and never fails the platform: not up, or its
//! restart budget (the task run again) spent, it is a red health row with its
//! code while Shadow and paper run and the live accounts stay unavailable. It
//! leaves no orphan record (it is not this supervisor's child). Without the
//! table nothing changes.
//!
//! Under 정민님's same-principal release (2026-10-25, `safety::LiveSamePrincipal`)
//! the live execd runs as the runtime's own user, and `[live_execd]` names no
//! task and no principal (`config::LiveExecdConfig::spawned`): the supervisor
//! then **spawns** it, right after execd, as its own child in its own state
//! directory — its control channel stdin/stdout, its orphan record
//! `stockctl.live_execd.json` — on the same terms otherwise: told `DRAIN` with
//! execd and `STOP` with it once settled, never a boot gate (an exit or a start
//! that fails during boot refuses nothing), and a spent restart budget only
//! stops its restarts (a red health row; Shadow and paper keep running). A
//! process left running past its stop is terminated after the forced-stop
//! record is written, as the adopted one's task is ended.
//!
//! Its pipe's DACL then names one user, so the link is proven per boot instead
//! (F25 LIVE-5, [`crate::live_link`]): this supervisor draws a key when it
//! boots, writes it on the runtime's stdin and — with the pid and start instant
//! of the runtime it spawned — on the live execd's, after every spawn of either
//! ([`Supervisor::hand_live_link`]); the live execd serves only that runtime
//! process, and only after a mutual challenge under the key. The key is held
//! here, never in a [`Managed`] field, a fault, a record or a health row.
//!
//! # The adopted execd
//!
//! A deployment declaring `isolated_service_identity = true` runs execd — the
//! Shadow venues' and the paper venues' — as its own Windows principal too
//! (owner decision 7, 2026-10-15: turning live ON must not turn paper off), so
//! `stockctl.toml` carries `[execd_task]` and execd is **adopted** like the
//! live execd ([`adopt`], [`adopt::AdoptedRole::Primary`]): its task is run
//! where it would have been spawned, it is spoken to over its control pipe,
//! ended through its task, and never recorded or terminated. It stays the boot
//! gate execd always was — the runtime and execd must complete the execution
//! handshake inside `start_timeout_ms`; a task that does not run refuses the
//! boot at once (`PAPER_EXECD_TASK_RUN_FAILED`), a control pipe that does not
//! come (`PAPER_EXECD_NOT_ADOPTED`, or `PAPER_EXECD_PIPE_REFUSED` when another
//! principal serves it) or drops (`PAPER_EXECD_PIPE_CLOSED`) refuses it with
//! that code, the way an execd that does not start or exits during boot does;
//! serving, it is brought back by its task under the restart budget and a
//! spent budget fails the platform. The one decision between the two ways is
//! [`Supervisor::new`]'s: without `[execd_task]` — every deployment that does
//! not declare the isolation — execd is spawned exactly as before.
//!
//! An adopted execd's account cannot list the scheduled-task store, so it
//! takes no cold-boot inventory of its own: this supervisor — elevated, the
//! runtime's principal — takes the runtime deployment's with the services' own
//! function and hands it down into its state directory ([`handoff`]) before
//! every run of an adopted execd's task, and renews it while it runs; the
//! task is not run when the handoff cannot be written
//! (`EXECD_INVENTORY_HANDOFF_NOT_WRITTEN`, at boot the role's boot refusal as a
//! failed run is). Serving, an adopted execd that went down and whose handoff
//! cannot be written is held down instead — no run, no restart budget spent —
//! while the renewal retries the write on its cadence, and its task runs once
//! one is written (`EXECD_INVENTORY_HANDOFF_PENDING`, its health row's reason
//! meanwhile; safety audit 4 LOW-6). A spawned execd is handed nothing.

pub mod adopt;
pub mod attestation;
pub mod config;
pub mod handoff;
pub mod health;
pub mod legacy;
pub mod lock;
pub mod log_capture;
pub mod scheduling;
pub mod stack;
pub mod standalone;
// Also read by the legacy importer's runner liveness rule (`legacy_import::rules`).
pub(crate) mod os;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child as Process, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::reaper::{ChildRecord, ChildRecordWire, CommandHash, LeaseId, Pid};

use crate::service::Request;
use config::Config;
use health::{Child, ChildHealth, ChildMeta, Phase, SupervisorHealth};
use legacy::LegacyScan;
use lock::Lock;

/// Why the supervisor stopped.
#[derive(Debug, thiserror::Error)]
pub enum SupervisorError {
    /// An operating-system call failed.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The state directory could not be owned.
    #[error("{0}")]
    Lock(#[from] lock::LockError),
    /// A boot condition was not met, or the machine refused the boot.
    #[error("{0}")]
    Refused(String),
    /// A value the supervisor derived was not a valid domain value.
    #[error("child record: {0}")]
    Record(#[from] stock_runtime::error::RuntimeError),
    /// A document could not be serialized.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

/// Result of a supervisor operation.
pub type Result<T> = std::result::Result<T, SupervisorError>;

/// Measured Unix nanoseconds. Never assumed, never cached.
///
/// # Errors
///
/// [`SupervisorError::Refused`] when the system clock is before the Unix epoch
/// or beyond `i64` nanoseconds; such a clock cannot timestamp anything.
pub fn now_ns() -> Result<i64> {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| SupervisorError::Refused(format!("system clock before epoch: {error}")))?;
    i64::try_from(since.as_nanos())
        .map_err(|error| SupervisorError::Refused(format!("system clock overflow: {error}")))
}

/// Default executable for a service, resolved next to the running `stockctl`.
///
/// # Errors
///
/// [`SupervisorError::Refused`] when the current executable has no directory.
pub fn sibling_exe(name: &str) -> Result<PathBuf> {
    let current = std::env::current_exe()?;
    let directory = current.parent().ok_or_else(|| {
        SupervisorError::Refused(format!("{} has no parent directory", current.display()))
    })?;
    Ok(directory.join(name))
}

const fn exe_name(child: Child) -> &'static str {
    match child {
        Child::Service(ServiceKind::Runtime) => "stock-runtime.exe",
        Child::Service(ServiceKind::Execd) => "stock-execd.exe",
        Child::Service(ServiceKind::Surface) => "stock-surface.exe",
        Child::Collector => "stock-stream.exe",
        Child::BrokerView => "stock-broker-view.exe",
        Child::LiveExecd => crate::cutover::LIVE_EXECD_IMAGE,
    }
}

/// `<state-dir>/stockctl.restart-<child>.request`, `<child>` = its health file's
/// stem (`stock-stream`, `stock-surface`, `stock-broker-view`): a request to
/// restart that one child while the stack keeps serving (FIX-1025 F5). Any text
/// in it — who asked — is logged. Honoured only for a child that owns no
/// execution state ([`Supervisor`] removes and refuses the others).
pub fn restart_request_path(state_dir: &Path, child: Child) -> PathBuf {
    let name = child.file_name();
    let stem = name.strip_suffix(".json").unwrap_or(name);
    state_dir.join(format!("stockctl.restart-{stem}.request"))
}

/// Whether a write error means the reading end of the pipe is already gone
/// (`ERROR_NO_DATA` 232 on Windows, `EPIPE` elsewhere): the child is exiting.
fn pipe_closing(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::BrokenPipe || error.raw_os_error() == Some(232)
}

/// A live child process and its control pipe.
struct Running {
    child: Process,
    stdin: ChildStdin,
}

/// One supervised child.
struct Managed {
    child: Child,
    exe: PathBuf,
    args: Vec<String>,
    /// The child's own state directory, when it is not the supervisor's (the
    /// live execd's).
    own_state_dir: Option<PathBuf>,
    command_hash: String,
    running: Option<Running>,
    /// Kept across the child's exit: the reader thread can still deliver the
    /// final `STOPPED` snapshot after the process has gone.
    lines: Option<mpsc::Receiver<String>>,
    snapshot: Option<Value>,
    last_snapshot_ns: Option<i64>,
    started_at_ns: Option<i64>,
    pid: Option<u32>,
    start_time_ns: Option<i64>,
    restarts: u32,
    /// Every restart since this supervisor booted. Never given back, unlike
    /// `restarts` (the burst budget `restart_reset_after_ms` resets): the
    /// OPS-15 restart count reads it, and a restart may not vanish from it.
    restarts_total: u64,
    drain_observed: bool,
    exit_code: Option<i32>,
    fault: Option<String>,
    unrecognised_output: u64,
    last_health: Option<Instant>,
    /// A `HEALTH` probe written and not yet answered by a snapshot line. No
    /// second probe is written while one is outstanding (until it is
    /// `health_stale_after_ms` old): a probe only asks for a document, and a
    /// child whose loop is slow reads its stdin slowly — 500 ms probes behind
    /// 1-10 s steps (2026-09-28) filled its control queue and then the pipe,
    /// and the blocking write held this supervisor's whole loop.
    probe_outstanding: Option<Instant>,
    /// `STOP` has been written to this child. Nothing else is written to its
    /// stdin afterwards: a health probe racing the child's shutdown reads back
    /// as a closing pipe (`os error 232`) and would be recorded as a fault the
    /// child never had.
    stop_requested: bool,
    /// A control write found the pipe already closing (`os error 232` / broken
    /// pipe) while the child had not yet been seen to exit — the race
    /// GPT-AUTO-CHECK B-0071 found: a child that stops **on its own** (the
    /// runtime after an audited `STOP`, which the supervisor never sends it)
    /// publishes `STOPPED` and exits between two supervisor ticks, and the
    /// next `HEALTH` probe meets its closed stdin before its last snapshot has
    /// been read. A closing pipe is what an exiting child looks like from the
    /// writing end, so it is not judged at the write: it is held here and
    /// judged when the exit is observed ([`Managed::pump`]). A child that ended
    /// cleanly (`STOPPED`, or exit code 0) leaves no fault; one that did not is
    /// recorded, with the write that found it gone. Nothing else is written to
    /// the pipe meanwhile.
    closing_write: Option<String>,
    restart_at: Option<Instant>,
    /// Whether the restart budget is spent and this child is no longer being
    /// brought back. Set for a service the supervisor has given up on but whose
    /// death does not end the platform ([`Supervisor::supervise_children`]).
    exhausted: bool,
    /// When the budget was spent (Unix ns): a child that owns no execution
    /// state is given it back `restart_rest_ms` later (FIX-1025 F2), and the
    /// health overview names it from then (`degraded_children`).
    exhausted_at_ns: Option<i64>,
    /// An adopted execd's adoption ([`adopt`]): `Some` for a child this
    /// supervisor does not spawn, which is up while its control pipe is.
    adoption: Option<adopt::Adoption>,
    /// The adopted child's control pipe was connected at the last pump.
    adopted_up: bool,
    /// Until when a task just run may take to connect its control pipe.
    adopt_deadline: Option<Instant>,
    /// Since when this adopted child, down, is held for its cold-boot inventory
    /// (`EXECD_INVENTORY_HANDOFF_PENDING`, safety audit 4 LOW-6): its task is
    /// not run and no restart is counted until the renewal writes one after
    /// this instant ([`Supervisor::refresh_handoff`]).
    handoff_held: Option<Instant>,
}

impl Managed {
    fn new(child: Child, exe: PathBuf, args: Vec<String>) -> Managed {
        // The digest, not the argument vector: `IMP-CODE-RULES` §9 keeps command
        // lines — which is where a credential ends up — out of published state.
        let mut digest = Sha256::new();
        digest.update(exe.as_os_str().as_encoded_bytes());
        for argument in &args {
            digest.update([0]);
            digest.update(argument.as_bytes());
        }
        Managed {
            child,
            exe,
            args,
            own_state_dir: None,
            command_hash: hex::encode(digest.finalize()),
            running: None,
            lines: None,
            snapshot: None,
            last_snapshot_ns: None,
            started_at_ns: None,
            pid: None,
            start_time_ns: None,
            restarts: 0,
            restarts_total: 0,
            drain_observed: false,
            exit_code: None,
            fault: None,
            unrecognised_output: 0,
            last_health: None,
            probe_outstanding: None,
            stop_requested: false,
            closing_write: None,
            restart_at: None,
            exhausted: false,
            exhausted_at_ns: None,
            adoption: None,
            adopted_up: false,
            adopt_deadline: None,
            handoff_held: None,
        }
    }

    /// The child adopted through `adoption` rather than spawned ([`adopt`]).
    fn adopting(mut self, adoption: adopt::Adoption) -> Managed {
        self.adoption = Some(adoption);
        self
    }

    /// Up: a spawned child's process is running, or an adopted one's control
    /// pipe is connected.
    fn up(&self) -> bool {
        self.running.is_some() || self.adopted_up
    }

    /// The role this child was adopted in, when it was ([`adopt::AdoptedRole`]).
    fn adopted_role(&self) -> Option<adopt::AdoptedRole> {
        self.adoption.as_ref().map(adopt::Adoption::role)
    }

    /// Whether this child is bound by the execution handshake and gates the
    /// boot: it owns execution state and is not the live execd — the Shadow /
    /// paper execd whether spawned or adopted ([`adopt::AdoptedRole::gates_boot`]).
    fn gates_handshake(&self) -> bool {
        self.owns_execution_state()
            && self.gates_boot()
            && self
                .adopted_role()
                .is_none_or(adopt::AdoptedRole::gates_boot)
    }

    /// Whether this child can refuse the boot or fail the platform: every child
    /// but the live execd, spawned or adopted (module doc, "The live execd").
    fn gates_boot(&self) -> bool {
        self.child != Child::LiveExecd
    }

    /// An adopted live execd still up whose status file states a `BUY` whose
    /// cancel is in flight (re-audit 4), or a take-profit touch order whose
    /// cancel is in flight or a backup stop not yet placed again after one
    /// (safety audit #6 MED-2, lead 2026-10-15): its task is not ended yet.
    fn live_cancel_in_flight(&self) -> bool {
        self.up()
            && self.child == Child::LiveExecd
            && self.own_state_dir.as_deref().is_some_and(|dir| {
                crate::live_config::live_buy_cancel_in_flight(dir)
                    || crate::live_config::live_touch_cancel_in_flight(dir)
            })
    }

    /// Runs the adopted child's task and gives it `start_timeout` to connect
    /// its control pipe (opened once, kept for the supervisor's life) —
    /// `handed_down` being the cold-boot inventory handed down for it just before
    /// ([`Supervisor::hand_down`]). Without it the task is not run: the execd
    /// would only refuse its boot on an absent or stale inventory. A handoff
    /// not written (`EXECD_INVENTORY_HANDOFF_NOT_WRITTEN`) or a task that does
    /// not run (its role's code) is recorded as this child's fault; whether
    /// that refuses the boot is the caller's ([`Supervisor::start_execd`]).
    fn start_adopted(
        &mut self,
        start_timeout: Duration,
        handed_down: std::result::Result<(), String>,
    ) {
        let Some(adoption) = self.adoption.as_mut() else {
            return;
        };
        if let Some(lines) = adoption.open() {
            self.lines = Some(lines);
        }
        let ran = handed_down
            .map_err(|why| format!("{}: {why}", handoff::EXECD_INVENTORY_HANDOFF_NOT_WRITTEN))
            .and_then(|()| {
                adoption
                    .run_task()
                    .map_err(|why| format!("{}: {why}", adoption.role().task_run_failed()))
            });
        if let Err(fault) = ran {
            self.fault = Some(fault);
        }
        self.adopt_deadline = Some(Instant::now() + start_timeout);
    }

    /// Holds this adopted child down, serving, because its cold-boot inventory
    /// could not be written (`why`, safety audit 4 LOW-6): its task is not run
    /// and no restart is counted — the restart that brought it here is counted
    /// when its task does run — and its health row says so
    /// ([`handoff::EXECD_INVENTORY_HANDOFF_PENDING`]) until the renewal, every
    /// `every`, writes one. Said once per hold.
    fn hold_for_handoff(&mut self, why: &str, every: Duration) {
        let task = self.adoption.as_ref().map_or("", adopt::Adoption::task);
        let fault = format!(
            "{}: {task} is not run and no restart is counted until its cold-boot inventory is \
             written (retried every {}ms) - {}: {why}",
            handoff::EXECD_INVENTORY_HANDOFF_PENDING,
            every.as_millis(),
            handoff::EXECD_INVENTORY_HANDOFF_NOT_WRITTEN,
        );
        if self.handoff_held.is_none() {
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": handoff::EXECD_INVENTORY_HANDOFF_PENDING,
                    "service": self.child.code(),
                    "detail": fault,
                })
            );
        }
        self.handoff_held = Some(Instant::now());
        self.adopt_deadline = None;
        self.restart_at = None;
        self.fault = Some(fault);
    }

    /// Why a boot-gating adopted child ([`Managed::gates_handshake`]) is not
    /// up, with its role's code: its task's failed run or its dropped pipe
    /// (its fault), a pipe another principal serves (its connection's note),
    /// or no pipe yet. `None` when it is up, or it is not adopted, or it gates
    /// nothing, or its task has not been run yet (the boot has not reached it).
    fn adoption_shortfall(&self) -> Option<String> {
        let adoption = self.adoption.as_ref()?;
        if self.up() || !adoption.role().gates_boot() {
            return None;
        }
        if self.adopt_deadline.is_none() && self.started_at_ns.is_none() {
            return None;
        }
        let role = adoption.role();
        Some(match (&self.fault, adoption.note()) {
            (Some(fault), _) => fault.clone(),
            (None, Some(note)) => note,
            (None, None) if self.started_at_ns.is_some() => format!(
                "{}: {}'s control pipe closed in state {}",
                role.pipe_closed(),
                role.named(),
                self.lifecycle_state().unwrap_or("NO_SNAPSHOT")
            ),
            (None, None) => format!(
                "{}: no control pipe from the process {} starts",
                role.not_adopted(),
                adoption.task()
            ),
        })
    }

    /// Whether a boot-gating adopted child has failed the boot already: its
    /// pipe came and dropped (an execd that exited during boot), or its task
    /// was run `start_timeout_ms` ago and no pipe came.
    fn adoption_failed_boot(&self) -> bool {
        self.adoption_shortfall().is_some()
            && (self.started_at_ns.is_some()
                || self
                    .adopt_deadline
                    .is_some_and(|deadline| Instant::now() >= deadline))
    }

    /// The child with its own state directory.
    fn in_own_state_dir(mut self, state_dir: PathBuf) -> Managed {
        let mut digest = Sha256::new();
        digest.update(self.command_hash.as_bytes());
        digest.update([0]);
        digest.update(state_dir.as_os_str().as_encoded_bytes());
        self.command_hash = hex::encode(digest.finalize());
        self.own_state_dir = Some(state_dir);
        self
    }

    /// The command [`Managed::spawn`] starts: the image, its state directory
    /// (its own when it has one, else the supervisor's `state_dir`) and then
    /// its arguments, in that directory, stdin and stdout piped.
    fn command(&self, state_dir: &Path) -> Command {
        let state_dir = self.own_state_dir.as_deref().unwrap_or(state_dir);
        let mut command = Command::new(&self.exe);
        command
            .arg(state_dir)
            .args(&self.args)
            .current_dir(state_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        command
    }

    /// [`Managed::spawn`] for a child that gates nothing (the spawned live
    /// execd): a start that fails is recorded as its fault — counted as a run
    /// that went down, restarted under the budget — and refuses nothing.
    fn spawn_ungated(&mut self, state_dir: &Path, now_ns: i64) {
        if let Err(error) = self.spawn(state_dir, now_ns) {
            self.fault = Some(error.to_string());
            self.started_at_ns.get_or_insert(now_ns);
        }
    }

    fn spawn(&mut self, state_dir: &Path, now_ns: i64) -> Result<()> {
        if let Some(own) = &self.own_state_dir {
            std::fs::create_dir_all(own)?;
        }
        let child = self.command(state_dir).spawn().map_err(|error| {
            SupervisorError::Refused(format!("start {}: {error}", self.exe.display()))
        })?;
        self.adopt(child, now_ns)
    }

    /// Takes a freshly started process with piped stdin/stdout as this child.
    fn adopt(&mut self, mut child: Process, now_ns: i64) -> Result<()> {
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| SupervisorError::Refused("child stdout was not piped".to_string()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| SupervisorError::Refused("child stdin was not piped".to_string()))?;
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let pid = child.id();
        self.pid = Some(pid);
        self.start_time_ns = os::identity(pid)?.start_time_ns();
        self.started_at_ns = Some(now_ns);
        self.exit_code = None;
        self.snapshot = None;
        self.last_snapshot_ns = None;
        self.last_health = None;
        self.probe_outstanding = None;
        self.lines = Some(lines);
        self.running = Some(Running { child, stdin });
        // A fresh child accepts controls again, whatever its predecessor was told.
        self.stop_requested = false;
        self.closing_write = None;
        self.exhausted = false;
        self.exhausted_at_ns = None;
        Ok(())
    }

    fn ingest(&mut self, line: &str, now_ns: i64) {
        match serde_json::from_str::<Value>(line) {
            Ok(value) if value.get("lifecycle_state").is_some() => {
                if matches!(
                    value["lifecycle_state"].as_str(),
                    Some("DRAINING" | "STOPPED")
                ) {
                    self.drain_observed = true;
                }
                self.snapshot = Some(value);
                self.last_snapshot_ns = Some(now_ns);
                self.probe_outstanding = None;
            }
            // COMMON_TRUTH replies and anything else are not health.
            Ok(_) | Err(_) => self.unrecognised_output += 1,
        }
    }

    /// Consumes everything the child said and notices that it has exited.
    fn pump(&mut self, now_ns: i64) {
        // An adopted child is up while its control pipe is: a pipe that comes
        // is a (re)adopted process, one that goes is judged like an exit.
        if let Some(adoption) = self.adoption.as_ref() {
            let connected = adoption.connected();
            if connected && !self.adopted_up {
                self.adopted_up = true;
                self.pid = adoption.pid();
                self.started_at_ns = Some(now_ns);
                self.exit_code = None;
                self.snapshot = None;
                self.last_snapshot_ns = None;
                self.last_health = None;
                self.probe_outstanding = None;
                self.stop_requested = false;
                self.closing_write = None;
                self.exhausted = false;
                self.exhausted_at_ns = None;
                self.adopt_deadline = None;
                self.fault = None;
            } else if !connected && self.adopted_up {
                self.adopted_up = false;
                if !self.ended_cleanly() {
                    self.fault = Some(format!(
                        "{}: {}'s control pipe closed in state {}",
                        adoption.role().pipe_closed(),
                        adoption.role().named(),
                        self.lifecycle_state().unwrap_or("NO_SNAPSHOT")
                    ));
                }
            }
        }
        let mut received = Vec::new();
        if let Some(lines) = self.lines.as_ref() {
            while let Ok(line) = lines.try_recv() {
                received.push(line);
            }
        }
        let mut exited = None;
        if let Some(running) = self.running.as_mut() {
            match running.child.try_wait() {
                Ok(status) => exited = status,
                Err(error) => self.fault = Some(format!("wait: {error}")),
            }
        }
        if exited.is_some() {
            // The reader thread may still hold the final snapshot. Its stdout is
            // closed, so this drains and then sees a disconnected channel; it
            // cannot wait on a live process.
            if let Some(lines) = self.lines.as_ref() {
                while let Ok(line) = lines.recv_timeout(Duration::from_millis(50)) {
                    received.push(line);
                }
            }
        }
        for line in received {
            self.ingest(&line, now_ns);
        }
        if let Some(status) = exited {
            self.exit_code = status.code();
            self.running = None;
            // Every exit, said once: a child killed without a word (out of memory, a kill)
            // leaves this line, and `log_capture` copies it into the launcher's unrotated file
            // beside a panic's text ([`log_capture::Mirror`]).
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": log_capture::CHILD_EXITED,
                    "service": self.child.code(),
                    "code": self.exit_code,
                    "state": self.lifecycle_state(),
                    "clean": self.ended_cleanly(),
                })
            );
            // A write that met the closing pipe is judged now that the exit it
            // announced is known ([`Managed::closing_write`]).
            if let Some(write) = self.closing_write.take()
                && !self.ended_cleanly()
            {
                self.fault = Some(format!(
                    "{write}; the child then exited with code {:?} in state {}",
                    self.exit_code,
                    self.lifecycle_state().unwrap_or("NO_SNAPSHOT")
                ));
            }
        }
    }

    /// Whether the child's exit was its own orderly end: its last snapshot said
    /// `STOPPED`, or the process reported success. The runtime returns success
    /// only from `STOPPED`, and its last snapshot can be lost — the health sink
    /// drops a document a slow reader has not taken (`local.rs::HealthOutput`) —
    /// so either fact is enough and neither is required.
    fn ended_cleanly(&self) -> bool {
        self.lifecycle_state() == Some("STOPPED") || self.exit_code == Some(0)
    }

    /// Writes `line` — the live link's key (F25 LIVE-5) — on a spawned child's
    /// stdin, under [`Managed::send`]'s guards (up, not told to stop, its pipe
    /// not found closing). No fault or message ever quotes it: a failed write
    /// records the error's kind alone. `false` when nothing was written (owed
    /// again at the next pass); an adopted child is never handed one.
    fn send_secret_line(&mut self, line: &str) -> bool {
        if !self.up()
            || self.adoption.is_some()
            || self.stop_requested
            || self.closing_write.is_some()
        {
            return false;
        }
        let Some(running) = self.running.as_mut() else {
            return false;
        };
        let written = running
            .stdin
            .write_all(line.as_bytes())
            .and_then(|()| running.stdin.flush());
        match written {
            Ok(()) => true,
            Err(error) => {
                if !pipe_closing(&error) {
                    self.fault = Some(format!(
                        "LIVE_LINK control write failed ({:?})",
                        error.kind()
                    ));
                }
                false
            }
        }
    }

    /// Writes one request on the child's own stdin control channel, in the
    /// vocabulary the child itself defines ([`Request`]).
    fn send(&mut self, request: &Request) {
        if !self.up() {
            return;
        }
        if self.stop_requested || self.closing_write.is_some() {
            // The child is shutting down on our own instruction, or its pipe
            // was already found closing; a later probe proves nothing and its
            // write error is not the child's fault.
            return;
        }
        if matches!(request, Request::Health)
            && self
                .snapshot
                .as_ref()
                .and_then(|s| s.get("lifecycle_state"))
                .and_then(Value::as_str)
                == Some("STOPPED")
        {
            // The child said it has stopped: its sequence is over, and it
            // publishes nothing more to ask for. It is about to exit, and a
            // probe would only race its closing stdin.
            return;
        }
        if matches!(request, Request::Stop) {
            self.stop_requested = true;
        }
        let payload = match serde_json::to_string(request) {
            Ok(payload) => format!("{payload}\n"),
            Err(error) => {
                self.fault = Some(format!("{} control encode: {error}", request.code()));
                return;
            }
        };
        // An adopted child's control channel is its pipe ([`adopt`]): a
        // request that cannot be queued is recorded; its health goes stale.
        if let Some(adoption) = self.adoption.as_ref() {
            if !adoption.send(payload) {
                self.fault = Some(format!(
                    "{} control write: {}'s control pipe did not take it",
                    request.code(),
                    adoption.role().named()
                ));
            }
            return;
        }
        let Some(running) = self.running.as_mut() else {
            return;
        };
        let written = running
            .stdin
            .write_all(payload.as_bytes())
            .and_then(|()| running.stdin.flush());
        if let Err(error) = written {
            if !pipe_closing(&error) {
                // Any error other than a closing pipe is a control channel
                // failure, recorded as it happens.
                self.fault = Some(format!("{} control write: {error}", request.code()));
            } else if !matches!(request, Request::Stop) {
                // A closing pipe (ERROR_NO_DATA 232 / broken pipe) is an
                // exiting child seen from the writing end. Whether that exit
                // was a fault is decided when it is observed, not here. A STOP
                // that meets it has nothing left to do: the child is leaving,
                // which is what was asked.
                self.closing_write = Some(format!("{} control write: {error}", request.code()));
            }
        }
    }

    fn field(&self, name: &str) -> Option<&Value> {
        self.snapshot.as_ref().and_then(|s| s.get(name))
    }

    fn lifecycle_state(&self) -> Option<&str> {
        self.field("lifecycle_state").and_then(Value::as_str)
    }

    /// Where the child stands in its §10 shutdown, from its last snapshot:
    /// `CODE next STEP held: why` (`Snapshot::shutdown_hold`), or its state
    /// when it owes no step.
    fn shutdown_position(&self) -> String {
        let mut said = self.child.code().to_string();
        if let Some(step) = self.field("next_shutdown_step").and_then(Value::as_str) {
            said.push_str(" next ");
            said.push_str(step);
        } else if let Some(state) = self.lifecycle_state() {
            said.push(' ');
            said.push_str(state);
        }
        if let Some(hold) = self.field("shutdown_hold").and_then(Value::as_str) {
            said.push_str(" held: ");
            said.push_str(hold);
        }
        said
    }

    fn execution_connected(&self) -> bool {
        self.field("execution_connected") == Some(&Value::Bool(true))
    }

    /// [`health::owns_execution_state`] for this child.
    const fn owns_execution_state(&self) -> bool {
        self.child.owns_execution_state()
    }

    /// Whether the child reports no pending order, no capital reservation and
    /// no unacknowledged frame — `ARCHITECTURE.md` §9-4's "graceful shutdown 이
    /// pending order/capital reservation 을 깨뜨리지 않음".
    fn settled(&self) -> bool {
        if !self.up() {
            return true;
        }
        // The read model holds no order, no capital reservation and no
        // unacknowledged frame, and it publishes no `pending` object rather than
        // publishing zeros for machinery it does not have
        // (`local.rs::SurfaceSnapshot`). Reading that absence as "not settled"
        // would make every stop wait out `stop_timeout_ms`.
        if !self.owns_execution_state() {
            return true;
        }
        let clear = |name: &str| self.field(name).and_then(Value::as_u64) == Some(0);
        let pending = self.field("pending");
        pending
            .and_then(|p| p.get("pending_orders"))
            .and_then(Value::as_u64)
            == Some(0)
            && pending
                .and_then(|p| p.get("capital_reservations"))
                .and_then(Value::as_u64)
                == Some(0)
            && clear("unacked_frames")
    }

    /// The child is serving and has not begun to shut down.
    fn serving(&self) -> bool {
        self.up()
            && matches!(
                self.lifecycle_state(),
                Some("STARTING" | "RECOVERING" | "READY" | "DEGRADED")
            )
    }

    fn heartbeat_ns(&self, start_time_ns: i64) -> i64 {
        self.last_snapshot_ns
            .unwrap_or(start_time_ns)
            .max(start_time_ns)
    }

    /// The reaper record of a §1 service. `None` for the collector and the
    /// account reader, whose records are [`Managed::aux_record`].
    fn record(&self, supervisor_pid: u32) -> Option<std::result::Result<ChildRecordWire, String>> {
        let kind = self.child.service()?;
        let pid = self.pid?;
        let start_time_ns = self.start_time_ns?;
        let heartbeat_ns = self.heartbeat_ns(start_time_ns);
        let built = (|| -> Result<ChildRecordWire> {
            Ok(ChildRecord::new(
                kind,
                Pid::new(pid)?,
                start_time_ns,
                LeaseId::new(format!("stockctl-{supervisor_pid}-{}", self.child.code()))?,
                heartbeat_ns,
                CommandHash::new(self.command_hash.clone())?,
            )?
            .into())
        })();
        Some(built.map_err(|error| error.to_string()))
    }

    /// The reaper record of the collector or the account reader: the same
    /// identity axes as a §1 child's (pid, start time, heartbeat, command hash)
    /// without the service and lease axes they do not have
    /// ([`lock::CollectorRecord`]).
    fn aux_record(&self) -> Option<lock::CollectorRecord> {
        // An adopted child is not this supervisor's to reap.
        if self.child.service().is_some() || self.adoption.is_some() {
            return None;
        }
        let pid = self.pid?;
        let start_time_ns = self.start_time_ns?;
        Some(lock::CollectorRecord {
            pid,
            start_time_ns,
            heartbeat_ns: self.heartbeat_ns(start_time_ns),
            command_hash: self.command_hash.clone(),
        })
    }

    /// Spends nothing more on this child: its budget is gone (`at` = now).
    fn exhaust(&mut self, at_ns: i64) {
        self.exhausted = true;
        self.exhausted_at_ns = Some(at_ns);
    }

    /// Whether this exhausted child is due its budget back at `now_ns`: it owns
    /// no execution state and has been out of budget for `rest_ns`.
    fn rested(&self, now_ns: i64, rest_ns: i64) -> bool {
        self.exhausted
            && !self.owns_execution_state()
            && self
                .exhausted_at_ns
                .is_some_and(|at| now_ns.saturating_sub(at) >= rest_ns)
    }

    /// Gives a child that owns no execution state its budget back and makes
    /// its restart due after `backoff` (`restart_backoff_ms`: a child that died
    /// may still hold its writer lease until the TTL runs out); the restart
    /// itself is the ordinary one in [`Supervisor::supervise_children`]. The
    /// fault that spent the budget is cleared — `STOCKCTL_CHILD_REARMED` /
    /// `STOCKCTL_RESTART_REQUESTED` already said it.
    fn rearm(&mut self, backoff: Duration) {
        self.exhausted = false;
        self.exhausted_at_ns = None;
        self.restarts = 0;
        self.fault = None;
        self.restart_at = Some(Instant::now() + backoff);
    }

    /// This child's line in `stockctl.json`'s `degraded_children` while the
    /// platform serves: down since its start, budget spent, or a recorded
    /// fault. `None` for a child that is up with no fault, or was never started.
    fn degraded(&self) -> Option<health::ChildFault> {
        let down = self.started_at_ns.is_some() && !self.up();
        if !(down || self.exhausted || self.fault.is_some()) {
            return None;
        }
        Some(health::ChildFault {
            service: self.child.code().to_string(),
            running: self.up(),
            exhausted: self.exhausted,
            exhausted_at_ns: self.exhausted_at_ns,
            restarts: self.restarts,
            exit_code: self.exit_code,
            fault: self.fault.clone(),
        })
    }

    fn meta(&self, supervisor_pid: u32, now_ns: i64, stale_after_ms: u64) -> ChildMeta {
        let stale = match self.last_snapshot_ns {
            Some(seen) => {
                now_ns.saturating_sub(seen)
                    > i64::try_from(stale_after_ms).unwrap_or(i64::MAX) * 1_000_000
            }
            None => self.up(),
        };
        ChildMeta {
            supervisor_pid,
            pid: self.pid,
            start_time_ns: self.start_time_ns,
            started_at_ns: self.started_at_ns,
            last_snapshot_ns: self.last_snapshot_ns,
            observed_at_ns: now_ns,
            running: self.up(),
            restarts: self.restarts,
            restarts_total: Some(self.restarts_total),
            health_stale: stale,
            drain_observed: self.drain_observed,
            unrecognised_output: self.unrecognised_output,
            exit_code: self.exit_code,
            fault: self.fault.clone().or_else(|| {
                // Not up and nothing recorded: what its connection last met.
                self.adoption
                    .as_ref()
                    .filter(|_| !self.adopted_up)
                    .and_then(adopt::Adoption::note)
            }),
            adopted: self.adoption.as_ref().map(|adoption| health::AdoptedMeta {
                task: adoption.task().to_owned(),
                control_connected: self.adopted_up,
                status_file_age_ms: adoption.status_file_age_ms(),
            }),
        }
    }
}

/// The supervisor.
pub struct Supervisor {
    state_dir: PathBuf,
    config: Config,
    lock: Option<Lock>,
    services: Vec<Managed>,
    phase: Phase,
    started_at_ns: i64,
    legacy: LegacyScan,
    legacy_scanned: Instant,
    fault: Option<String>,
    boot_report: Vec<String>,
    /// Every child record a previous supervisor of this directory left
    /// ([`lock::Boot::leftovers`]), re-judged by [`Supervisor::scan_orphans`]
    /// until it is gone.
    leftovers: Vec<lock::Leftover>,
    /// The last [`Supervisor::scan_orphans`] count, `None` when a leftover
    /// could not be judged.
    orphan_count: Option<u64>,
    /// The leftovers that were orphans or could not be judged at that scan.
    orphans: Vec<String>,
    /// When the leftovers were last judged.
    orphans_scanned: Option<Instant>,
    published: BTreeMap<String, (String, Instant)>,
    children_written: Option<Instant>,
    stop_sent: bool,
    shutdown_deadline: Option<Instant>,
    relink_deadline: Option<Instant>,
    interrupt: Arc<AtomicBool>,
    /// The cold-boot inventory scan handed down to an adopted execd
    /// ([`handoff::take`]; a test's stand-in).
    take: handoff::Take,
    /// When the handoff was last written or last refused, and how often it is
    /// renewed ([`handoff::Taken::renew_every`], known once one was taken).
    handoff_at: Option<Instant>,
    handoff_every: Option<Duration>,
    /// When the handoff was last written: an adopted child held for it
    /// ([`Managed::hold_for_handoff`]) has its task run once one is written
    /// after its hold began.
    handoff_written_at: Option<Instant>,
    /// The last renewal refusal said on stderr, said once.
    handoff_said: Option<String>,
    /// The live link's per-boot key and what was handed whom (F25 LIVE-5,
    /// [`crate::live_link`]): `Some` with a spawned live execd alone.
    live_link: Option<(crate::live_link::Key, crate::live_link::Handed)>,
}

/// Re-publishes an unchanged document at least this often, so `observed_at_ns`
/// and the file mtime stay a usable liveness signal.
const REPUBLISH: Duration = Duration::from_secs(1);

impl Supervisor {
    /// Takes ownership of `state_dir` and prepares both services.
    ///
    /// # Errors
    ///
    /// [`SupervisorError::Lock`] when another supervisor owns the directory, and
    /// the OS error for anything else.
    pub fn new(state_dir: &Path, config: Config) -> Result<Supervisor> {
        let started_at_ns = now_ns()?;
        let (lock, boot) = Lock::acquire(state_dir, started_at_ns)?;
        let exe = |configured: &Option<PathBuf>, child: Child| -> Result<PathBuf> {
            match configured {
                Some(path) => Ok(path.clone()),
                None => sibling_exe(exe_name(child)),
            }
        };
        let runtime = Child::Service(ServiceKind::Runtime);
        let execd = Child::Service(ServiceKind::Execd);
        let surface = Child::Service(ServiceKind::Surface);
        // Start order. Everything that walks the services in reverse — the
        // shutdown mirror, the reaper — takes it from this vector. The indices
        // are fixed: runtime 0, execd 1, read model 2; then the collector and
        // the Toss account reader, each when configured.
        // Execd in its own state directory when the file names one (item A,
        // `deploy::PAPER_EXECD_STATE_DIR`): never the supervisor's own.
        let mut execd_service = Managed::new(
            execd,
            exe(&config.execd_exe, execd)?,
            config.execd_args.clone(),
        );
        if let Some(dir) = &config.execd_state_dir {
            if dir == state_dir {
                return Err(SupervisorError::Refused(
                    "execd_state_dir is the supervisor's own state directory: name execd's own"
                        .to_string(),
                ));
            }
            execd_service = execd_service.in_own_state_dir(dir.clone());
        }
        // THE decision between execd's two ways up (module doc, "The adopted
        // execd"). No `[execd_task]` — every deployment without
        // `isolated_service_identity = true` — and execd is the child built above,
        // spawned as it always was. With it, the same child is adopted: its task
        // starts it as its own account, in its own state directory.
        if config.execd_task.is_some() {
            let task = config.adopted(adopt::AdoptedRole::Primary).ok_or_else(|| {
                SupervisorError::Refused(
                    "[execd_task] needs execd_state_dir: the task's execd runs in its own state \
                     directory"
                        .to_string(),
                )
            })?;
            execd_service = execd_service.adopting(adopt::Adoption::new(
                adopt::AdoptedRole::Primary,
                task.task,
                task.pipe_namespace,
                task.sid,
                task.state_dir,
            ));
        }
        let mut services = vec![
            Managed::new(
                runtime,
                exe(&config.runtime_exe, runtime)?,
                config.runtime_args.clone(),
            ),
            execd_service,
            Managed::new(
                surface,
                exe(&config.surface_exe, surface)?,
                config.surface_args.clone(),
            ),
        ];
        if let Some(collector) = &config.collector {
            services.push(Managed::new(
                Child::Collector,
                exe(&collector.exe, Child::Collector)?,
                collector.args.clone(),
            ));
        }
        if let Some(reader) = &config.broker_view {
            services.push(Managed::new(
                Child::BrokerView,
                exe(&reader.exe, Child::BrokerView)?,
                reader.args.clone(),
            ));
        }
        // The live execd last in the vector — the indices above stay fixed —
        // though it is started right after execd ([`Supervisor::boot`]).
        // Adopted through its task ([`adopt`]), or — the same-principal release,
        // no task in the table — spawned as this supervisor's own child.
        let mut leftovers = boot.leftovers;
        if let Some(live) = &config.live_execd {
            if live.state_dir == state_dir {
                return Err(SupervisorError::Refused(
                    "[live_execd] state_dir is the supervisor's own: two execds never share \
                     one directory"
                        .to_string(),
                ));
            }
            let managed = Managed::new(
                Child::LiveExecd,
                exe(&live.exe, Child::LiveExecd)?,
                live.args.clone(),
            )
            .in_own_state_dir(live.state_dir.clone());
            match config.adopted(adopt::AdoptedRole::Live) {
                Some(task) => {
                    services.push(managed.adopting(adopt::Adoption::new(
                        adopt::AdoptedRole::Live,
                        task.task,
                        task.pipe_namespace,
                        task.sid,
                        task.state_dir,
                    )));
                    // A record a spawning release left names no child of ours now.
                    leftovers.retain(|leftover| {
                        !matches!(leftover, lock::Leftover::Aux(Child::LiveExecd, _))
                    });
                    let _ = std::fs::remove_file(lock::live_execd_path(state_dir));
                }
                None => services.push(managed),
            }
        }
        // F25 LIVE-5: a spawned live execd (the same-principal release) is linked under a
        // per-boot key; an adopted one runs as its own principal and keeps the pipe's DACL.
        let live_link = services
            .iter()
            .any(|service| service.child == Child::LiveExecd && service.adoption.is_none())
            .then(|| {
                (
                    crate::live_link::Key::fresh(),
                    crate::live_link::Handed::default(),
                )
            });
        Ok(Supervisor {
            state_dir: state_dir.to_path_buf(),
            config,
            lock: Some(lock),
            services,
            phase: Phase::Starting,
            started_at_ns,
            legacy: LegacyScan::default(),
            legacy_scanned: Instant::now(),
            fault: None,
            boot_report: boot.report,
            leftovers,
            orphan_count: None,
            orphans: Vec::new(),
            orphans_scanned: None,
            published: BTreeMap::new(),
            children_written: None,
            stop_sent: false,
            shutdown_deadline: None,
            relink_deadline: None,
            interrupt: Arc::new(AtomicBool::new(false)),
            take: handoff::take,
            handoff_at: None,
            handoff_every: None,
            handoff_written_at: None,
            handoff_said: None,
            live_link,
        })
    }

    /// Hands the live link's key to whichever child is owed it now
    /// ([`crate::live_link::due`]): the runtime once per process, the live execd
    /// once per pair of its process and the runtime's — with that runtime's pid
    /// and start instant — so a respawn of either is handed again. Called after
    /// each boot spawn and on every serving pass. A line that cannot be written
    /// is owed again at the next pass. Nothing without a spawned live execd.
    fn hand_live_link(&mut self) {
        let Supervisor {
            live_link,
            services,
            ..
        } = self;
        let Some((key, handed)) = live_link.as_mut() else {
            return;
        };
        let runtime = services.first().and_then(|runtime| {
            let (Some(pid), Some(start_time_ns)) = (runtime.pid, runtime.start_time_ns) else {
                return None;
            };
            (runtime.up() && runtime.adoption.is_none())
                .then_some(crate::live_link::Peer { pid, start_time_ns })
        });
        let live_index = services
            .iter()
            .position(|service| service.child == Child::LiveExecd && service.adoption.is_none());
        let live_pid = live_index.and_then(|index| {
            let live = &services[index];
            live.pid.filter(|_| live.up())
        });
        let (to_runtime, to_live) = crate::live_link::due(runtime, live_pid, handed);
        if to_runtime && services[0].send_secret_line(&crate::live_link::line(key, None)) {
            handed.runtime = runtime;
        }
        if let (true, Some(index), Some(pid), Some(runtime)) =
            (to_live, live_index, live_pid, runtime)
            && services[index].send_secret_line(&crate::live_link::line(key, Some(runtime)))
        {
            handed.live = Some((pid, runtime));
        }
    }

    /// Whether a child is adopted (`[execd_task]`, `[live_execd]`): the
    /// children a cold-boot inventory is handed down to ([`handoff`]).
    fn adopts(&self) -> bool {
        self.services
            .iter()
            .any(|service| service.adoption.is_some())
    }

    /// Takes the cold-boot inventory ([`handoff::take`]) and writes it into
    /// the runtime's state directory — this supervisor's — for an adopted
    /// execd to read in place of its own scan. Only ever when the scan this
    /// supervisor gates its own boot on (its legacy scan, the latest one) is
    /// complete, and only a complete inventory ([`handoff::write`] refuses any
    /// other): what went unobserved is never handed down as observed.
    ///
    /// # Errors
    ///
    /// Why it was not written; the caller runs no task on it.
    fn hand_down(&mut self) -> std::result::Result<(), String> {
        if self.legacy.is_incomplete() {
            return Err(format!(
                "stockctl's own legacy scan is incomplete, so no inventory is handed down: {}",
                self.legacy.refusal()
            ));
        }
        let now = now_ns().map_err(|error| error.to_string())?;
        let taken = (self.take)(&self.config, &self.state_dir, now)?;
        let every = taken.renew_every();
        handoff::write(&self.state_dir, taken.inventory)
            .map_err(|error| format!("{}: {error}", handoff::path(&self.state_dir).display()))?;
        let written = Instant::now();
        self.handoff_at = Some(written);
        self.handoff_written_at = Some(written);
        self.handoff_every = Some(every);
        self.handoff_said = None;
        Ok(())
    }

    /// How often the handed-down inventory is renewed, or a refused one retried
    /// ([`Supervisor::refresh_handoff`]): a service's resample cadence once one was
    /// taken, the legacy scan's interval until then.
    fn handoff_cadence(&self) -> Duration {
        self.handoff_every
            .unwrap_or(Duration::from_millis(self.config.legacy_scan_interval_ms))
    }

    /// Renews the handed-down inventory while an adopted execd may be reading
    /// it: an execd judges its inventory on every host sample, so a handoff
    /// written once would age out of its window. On the cadence a service
    /// resamples its own ([`handoff::Taken::renew_every`]; the legacy scan's
    /// interval until one was taken). A renewal that fails is said once and
    /// retried at the same cadence; the execd then reads the older document
    /// out of its window (`EXECD_INVENTORY_HANDOFF_STALE`) and loses
    /// readiness, as it would on an own scan that would not complete.
    fn refresh_handoff(&mut self) {
        if !self.adopts() {
            return;
        }
        let every = self.handoff_cadence();
        if self.handoff_at.is_some_and(|at| at.elapsed() < every) {
            return;
        }
        if let Err(why) = self.hand_down() {
            self.handoff_at = Some(Instant::now());
            if self.handoff_said.as_deref() != Some(why.as_str()) {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": handoff::EXECD_INVENTORY_HANDOFF_NOT_WRITTEN,
                        "detail": why,
                    })
                );
                self.handoff_said = Some(why);
            }
        }
    }

    /// Lines describing what the orphan reaper decided during boot.
    pub fn boot_report(&self) -> &[String] {
        &self.boot_report
    }

    /// OPS-15 orphans: judges every child a previous supervisor left, on the
    /// health cadence, with the boot reaper's own rule and without acting on
    /// it ([`lock::judge_leftover`]). The boot reaper is the only thing that
    /// reaps; this only says what it would decide now.
    ///
    /// The count is what that rule calls REAP: still the recorded process,
    /// lease expired, parent gone, owned. A leftover still inside its lease is
    /// not counted yet, one that is gone is dropped, and one that cannot be
    /// judged makes the count `None` — published as `null`, never as zero. A
    /// supervisor that inherited nothing has nothing to judge and counts zero.
    fn scan_orphans(&mut self) {
        let interval = Duration::from_millis(self.config.health_interval_ms);
        if self
            .orphans_scanned
            .is_some_and(|at| at.elapsed() < interval)
        {
            return;
        }
        self.orphans_scanned = Some(Instant::now());
        let Ok(now) = now_ns() else {
            self.orphan_count = None;
            return;
        };
        let mut count = Some(0_u64);
        let mut orphans = Vec::new();
        self.leftovers.retain(|leftover| {
            let state = lock::judge_leftover(leftover, now);
            let named = match leftover {
                lock::Leftover::Service(owner, record) => {
                    format!("pid {} ({})", record.pid().get(), owner.code())
                }
                lock::Leftover::Aux(child, record) => {
                    format!("pid {} ({})", record.pid, child.code())
                }
                lock::Leftover::Unreadable(why) => why.clone(),
            };
            match state {
                lock::LeftoverState::Gone => return false,
                lock::LeftoverState::Kept => {}
                lock::LeftoverState::Orphan => {
                    count = count.map(|count| count.saturating_add(1));
                    orphans.push(format!("{named}: ORPHAN"));
                }
                lock::LeftoverState::Unknown => {
                    count = None;
                    orphans.push(format!("{named}: CANNOT_JUDGE"));
                }
            }
            true
        });
        self.orphan_count = count;
        self.orphans = orphans;
    }

    fn runtime(&mut self) -> &mut Managed {
        &mut self.services[0]
    }

    fn execd(&mut self) -> &mut Managed {
        &mut self.services[1]
    }

    fn surface(&mut self) -> &mut Managed {
        &mut self.services[2]
    }

    /// The live execd, when one is configured.
    fn live_execd(&mut self) -> Option<&mut Managed> {
        self.services
            .iter_mut()
            .find(|service| service.child == Child::LiveExecd)
    }

    /// `request` to execd and to the live execd, when there is one: the two
    /// owners of execution state the supervisor carries the runtime's decision
    /// to.
    fn send_execds(&mut self, request: &Request) {
        self.execd().send(request);
        if let Some(live) = self.live_execd() {
            live.send(request);
        }
    }

    /// Whether every service bound by the execution handshake reports it.
    ///
    /// The read model is excluded by [`Managed::owns_execution_state`], not by
    /// an index, so a fourth service joins the right side of this gate by
    /// declaring what it owns.
    fn execution_linked(&self) -> bool {
        self.services
            .iter()
            // The adopted live execd is no gate: it never holds Shadow up. The
            // Shadow / paper execd is one, spawned or adopted.
            .filter(|service| service.gates_handshake())
            .all(Managed::execution_connected)
    }

    /// Installs the Ctrl-C handler. The console signal reaches every process in
    /// the group, so the children begin their own drains; this flag is what
    /// stops the supervisor from restarting them and bounds the wait.
    fn watch_interrupt(&self) {
        let flag = Arc::clone(&self.interrupt);
        std::thread::spawn(move || {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            if runtime.block_on(tokio::signal::ctrl_c()).is_ok() {
                flag.store(true, Ordering::SeqCst);
            }
        });
    }

    /// Runs the legacy scan and refuses the boot when it fails.
    fn scan_legacy(&mut self) {
        self.legacy = legacy::scan(&self.config, &self.state_dir);
        self.legacy_scanned = Instant::now();
    }

    /// Brings both services up in dependency order.
    ///
    /// # Errors
    ///
    /// [`SupervisorError::Refused`] when a retired daemon is present, a service
    /// fails to start, or a gate is not met inside `start_timeout_ms`.
    pub fn boot(&mut self) -> Result<()> {
        self.watch_interrupt();
        self.scan_legacy();
        if self.legacy.is_fail() {
            let refusal = self.legacy.refusal();
            self.fault = Some(refusal.clone());
            self.phase = Phase::Failed;
            self.publish(true);
            return Err(SupervisorError::Refused(refusal));
        }
        let deadline = Instant::now() + Duration::from_millis(self.config.start_timeout_ms);
        let state_dir = self.state_dir.clone();
        let now = now_ns()?;
        self.runtime().spawn(&state_dir, now)?;
        // F25 LIVE-5: the live link's key first on its stdin.
        self.hand_live_link();
        self.wait_until(deadline, "the runtime did not start serving", |s| {
            s.services[0].serving()
        })?;
        let now = now_ns()?;
        self.start_execd(&state_dir, now)?;
        // The live execd beside it — no gate: adopted when its control pipe
        // comes, or spawned; a red row (never a refused boot) while it is not up.
        let start_timeout = Duration::from_millis(self.config.start_timeout_ms);
        let live_adopted = self.live_execd().map(|live| live.adoption.is_some());
        match live_adopted {
            Some(true) => {
                // Its own handed-down inventory, fresh for its own task's run.
                let handed_down = self.hand_down();
                if let Some(live) = self.live_execd() {
                    live.start_adopted(start_timeout, handed_down);
                }
            }
            Some(false) => {
                let now = now_ns()?;
                if let Some(live) = self.live_execd() {
                    live.spawn_ungated(&state_dir, now);
                }
                // F25 LIVE-5: its key and the runtime it serves.
                self.hand_live_link();
            }
            None => {}
        }
        self.wait_until(
            deadline,
            "the runtime and execd did not complete the execution handshake",
            Supervisor::execution_linked,
        )?;
        // Last, and gated on serving rather than on READY: §8 declares no
        // readiness conditions for the read model, so waiting for READY here
        // would wait for a state that cannot arrive. A read model that never
        // starts refuses the whole cold boot — nothing is pending yet, and a
        // one-command boot that reported SERVING with a service missing would be
        // the hidden manual step OPS-17 forbids. Once the platform is serving the
        // answer is the opposite; see [`Supervisor::supervise_children`].
        let now = now_ns()?;
        let state_dir = self.state_dir.clone();
        self.surface().spawn(&state_dir, now)?;
        self.wait_until(deadline, "the read model did not start serving", |s| {
            s.services[2].serving()
        })?;
        // The collector, when configured, after the read model and on the same
        // terms: gated on serving (its lifecycle declares no readiness), and a
        // collector that never starts refuses the cold boot. Whether its feed
        // is delivering is its health, not a boot gate — outside a session it
        // is idle by design.
        // The account reader after it, on the same terms: serving (its
        // lifecycle), not its sync verdict — a Toss outage is its health, not a
        // reason to refuse the platform.
        for index in 3..self.services.len() {
            // Started with execd above.
            if self.services[index].child == Child::LiveExecd {
                continue;
            }
            let now = now_ns()?;
            self.services[index].spawn(&state_dir, now)?;
            let failure = format!(
                "{} did not start serving",
                match self.services[index].child {
                    Child::BrokerView => "the Toss account reader",
                    _ => "the collector",
                }
            );
            self.wait_until(deadline, &failure, |s| s.services[index].serving())?;
        }
        self.phase = Phase::Serving;
        self.publish(true);
        Ok(())
    }

    /// Brings execd up the way [`Supervisor::new`] decided: spawned — exactly
    /// as always, a start that fails refusing the boot — or, adopted
    /// (`[execd_task]`), its task run, a run that fails refusing the boot the
    /// same way (`PAPER_EXECD_TASK_RUN_FAILED`, `schtasks`' own answer). The
    /// gate after it is the one execd always had: the execution handshake
    /// inside `start_timeout_ms` ([`Supervisor::wait_until`] names an adopted
    /// execd's code when its pipe does not come).
    ///
    /// # Errors
    ///
    /// [`SupervisorError::Refused`] when execd cannot be started.
    fn start_execd(&mut self, state_dir: &Path, now_ns: i64) -> Result<()> {
        if self.services[1].adoption.is_none() {
            return self.execd().spawn(state_dir, now_ns);
        }
        let start_timeout = Duration::from_millis(self.config.start_timeout_ms);
        // Its cold-boot inventory first, every time its task is run.
        let handed_down = self.hand_down();
        self.execd().start_adopted(start_timeout, handed_down);
        match self.services[1].fault.clone() {
            Some(fault) => {
                self.fault = Some(fault.clone());
                Err(SupervisorError::Refused(fault))
            }
            None => Ok(()),
        }
    }

    /// Pumps children and health until `condition` holds or `deadline` passes.
    fn wait_until(
        &mut self,
        deadline: Instant,
        failure: &str,
        condition: impl Fn(&Supervisor) -> bool,
    ) -> Result<()> {
        loop {
            let now = now_ns()?;
            for service in &mut self.services {
                service.pump(now);
            }
            // A boot can outlast the handed-down inventory's window.
            self.refresh_handoff();
            self.request_health();
            self.publish(false);
            if condition(self) {
                return Ok(());
            }
            if let Some(service) = self.services.iter().find(|s| {
                s.adoption.is_none()
                    && s.gates_boot()
                    && s.started_at_ns.is_some()
                    && s.running.is_none()
            }) {
                let message = format!(
                    "{} exited with code {:?} during boot",
                    service.child.code(),
                    service.exit_code
                );
                self.fault = Some(message.clone());
                return Err(SupervisorError::Refused(message));
            }
            // An adopted execd that gates the boot: its pipe came and dropped (it
            // exited), or never came within `start_timeout_ms` of its task's run.
            if let Some(message) = self
                .services
                .iter()
                .filter(|s| s.adoption_failed_boot())
                .find_map(Managed::adoption_shortfall)
            {
                self.fault = Some(message.clone());
                return Err(SupervisorError::Refused(message));
            }
            if Instant::now() >= deadline {
                let states: Vec<String> = self
                    .services
                    .iter()
                    .map(|s| {
                        format!(
                            "{}={} execution_connected={}",
                            s.child.code(),
                            s.lifecycle_state().unwrap_or("NO_SNAPSHOT"),
                            s.execution_connected()
                        )
                    })
                    .collect();
                // An adopted gating execd not up names its code first.
                let adopted: Vec<String> = self
                    .services
                    .iter()
                    .filter_map(Managed::adoption_shortfall)
                    .map(|why| format!("{why}; "))
                    .collect();
                let message = format!(
                    "{}{failure} within {}ms [{}]",
                    adopted.concat(),
                    self.config.start_timeout_ms,
                    states.join("; ")
                );
                self.fault = Some(message.clone());
                return Err(SupervisorError::Refused(message));
            }
            std::thread::sleep(Duration::from_millis(self.config.tick_ms));
        }
    }

    /// Issues a `HEALTH` request to each child whose turn has come.
    ///
    /// The child only prints a snapshot when it changes or when asked, so this
    /// is also the child heartbeat: a service that stops answering becomes
    /// `health_stale` after `health_stale_after_ms`.
    fn request_health(&mut self) {
        let interval = Duration::from_millis(self.config.health_interval_ms);
        let unanswered = Duration::from_millis(self.config.health_stale_after_ms);
        for service in &mut self.services {
            if !service.up() {
                continue;
            }
            if service
                .probe_outstanding
                .is_some_and(|at| at.elapsed() < unanswered)
            {
                continue;
            }
            if service
                .last_health
                .is_none_or(|at| at.elapsed() >= interval)
            {
                service.last_health = Some(Instant::now());
                service.probe_outstanding = service.last_health;
                service.send(&Request::Health);
            }
        }
    }

    /// Serves until a drain/stop finishes or the supervisor fails.
    ///
    /// # Errors
    ///
    /// [`SupervisorError::Refused`] when a child could not be kept running or a
    /// shutdown exceeded `stop_timeout_ms`.
    pub fn serve(&mut self) -> Result<()> {
        loop {
            let now = now_ns()?;
            for service in &mut self.services {
                service.pump(now);
            }
            if self.interrupt.swap(false, Ordering::SeqCst) {
                self.begin_stop();
            }
            self.follow_runtime();
            self.rescan_legacy();
            self.refresh_handoff();
            self.take_restart_requests();
            self.supervise_children()?;
            // F25 LIVE-5: a respawned runtime or live execd is handed the link again.
            self.hand_live_link();
            self.advance_shutdown()?;
            self.request_health();
            self.publish(false);
            if matches!(self.phase, Phase::Draining | Phase::Stopping)
                && self.services.iter().all(|s| !s.up())
            {
                self.phase = Phase::Stopped;
                self.publish(true);
                return Ok(());
            }
            if self.phase == Phase::Failed {
                return Err(SupervisorError::Refused(
                    self.fault
                        .clone()
                        .unwrap_or_else(|| "supervisor failed".to_string()),
                ));
            }
            std::thread::sleep(Duration::from_millis(self.config.tick_ms));
        }
    }

    /// Follows the runtime's own audited lifecycle.
    ///
    /// The runtime enters `DRAINING` because an authenticated `HumanCommand`
    /// (`DRAIN`/`STOP`) was applied against its command ledger, because the
    /// console interrupted it, or because it fenced itself. Whichever it was,
    /// the decision and its evidence are the runtime's; the supervisor's job is
    /// to carry it to execd, which has no human pipe, and to stop restarting
    /// children that are on their way out.
    ///
    /// A snapshot that never arrives is not a missed shutdown: the child's
    /// health sink may drop an intermediate snapshot under load, so `STOPPED`
    /// alone is enough to complete the sequence.
    ///
    /// And `STOPPED` itself can be the snapshot that was lost: the runtime
    /// exits with success only after reaching it, so a runtime that is gone
    /// with exit code 0 has stopped on its own decision and is followed the
    /// same way — never restarted against the command that stopped it.
    fn follow_runtime(&mut self) {
        let runtime = &self.services[0];
        if runtime.running.is_none() && runtime.started_at_ns.is_some() && runtime.ended_cleanly() {
            self.begin_stop();
            return;
        }
        match runtime.lifecycle_state() {
            Some("DRAINING") => self.begin_drain(),
            Some("STOPPED") => self.begin_stop(),
            _ => {}
        }
    }

    fn rescan_legacy(&mut self) {
        if self.legacy_scanned.elapsed()
            < Duration::from_millis(self.config.legacy_scan_interval_ms)
        {
            return;
        }
        let previous = self.legacy.is_fail().then(|| self.legacy.refusal());
        self.scan_legacy();
        if self.legacy.is_fail() {
            // Health FAIL, not an automatic shutdown: tearing a running platform
            // down would itself break the pending work §9-4 protects. The
            // refusal is published and `stockctl health` exits non-zero.
            self.fault = Some(self.legacy.refusal());
            self.publish(true);
        } else if previous.is_some() && self.fault == previous {
            // The daemon that was seen is gone (a short-lived process whose
            // command line carried a marker): the fault this scan raised is
            // withdrawn by the scan that no longer observes it, so health does
            // not report a machine state that has ended. A fault from anything
            // else is left as it is.
            self.fault = None;
            self.publish(true);
        }
    }

    /// Restarts a child that died while serving, up to `restart_limit`.
    ///
    /// Exhausting the budget ends the platform only for a service that owns
    /// execution state. A read model that will not stay up is published as a
    /// failed child — its health row is `EXITED` with the reason, so `stockctl
    /// health` exits non-zero — and the core keeps running: `IMP-60` §10 says the
    /// core survives losing the surface, and tearing a live platform down for a
    /// dead read model would break exactly the pending work `ARCHITECTURE.md`
    /// §9-4 protects.
    fn supervise_children(&mut self) -> Result<()> {
        if self.phase != Phase::Serving {
            return Ok(());
        }
        let limit = self.config.restart_limit;
        let backoff = Duration::from_millis(self.config.restart_backoff_ms);
        let reset_after_ns = i64::try_from(self.config.restart_reset_after_ms)
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000_000);
        let rest_ns = i64::try_from(self.config.restart_rest_ms)
            .unwrap_or(i64::MAX)
            .saturating_mul(1_000_000);
        let now = now_ns()?;
        let start_timeout = Duration::from_millis(self.config.start_timeout_ms);
        let mut restart = Vec::new();
        let mut rerun = Vec::new();
        let handoff_written_at = self.handoff_written_at;
        for (index, service) in self.services.iter_mut().enumerate() {
            if service.exhausted {
                // A child that owns no execution state gets its budget back
                // after a rest, as the standalone collector does (FIX-1025 F2):
                // a spent budget used to keep the collector down until stockctl
                // itself restarted (2026-10-23 18:38 until 10-25 03:31).
                // Execution children never: theirs failed the platform above.
                if !service.rested(now, rest_ns) {
                    continue;
                }
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "STOCKCTL_CHILD_REARMED",
                        "service": service.child.code(),
                        "restarts": service.restarts,
                        "rested_ms": now.saturating_sub(service.exhausted_at_ns.unwrap_or(now)) / 1_000_000,
                        "fault": service.fault,
                    })
                );
                service.rearm(backoff);
            }
            // An adopted execd: brought back by running its task again, under
            // the same budget. For the live execd a spent budget only stops
            // that, never the platform; the Shadow / paper execd's fails the
            // platform, as a spawned execd's does.
            if let Some(role) = service.adopted_role()
                && !service.up()
            {
                // Held for its inventory (safety audit 4 LOW-6): no run and no
                // restart counted until the renewal (`refresh_handoff`, on its own
                // cadence) writes one after the hold began; then its task runs.
                if let Some(since) = service.handoff_held {
                    if handoff_written_at.is_some_and(|written| written > since) {
                        service.handoff_held = None;
                        service.fault = None;
                        rerun.push(index);
                    }
                    continue;
                }
                if let Some(deadline) = service.adopt_deadline {
                    if Instant::now() < deadline {
                        continue;
                    }
                    service.adopt_deadline = None;
                    if service.fault.is_none() {
                        service.fault = Some(format!(
                            "{}: no control pipe within {}ms of running {}",
                            role.not_adopted(),
                            self.config.start_timeout_ms,
                            service.adoption.as_ref().map_or("", adopt::Adoption::task)
                        ));
                    }
                }
                match service.restart_at {
                    Some(at) if Instant::now() >= at => {
                        service.restart_at = None;
                        // Counted below, when its task is run: a run its inventory
                        // holds back spends no budget (safety audit 4 LOW-6).
                        rerun.push(index);
                    }
                    Some(_) => {}
                    None if service.restarts >= limit => {
                        let message = format!(
                            "{} not up after {} run(s) of its task; limit is {limit} [{}]",
                            service.child.code(),
                            service.restarts,
                            service.fault.clone().unwrap_or_default()
                        );
                        service.fault = Some(message.clone());
                        if role.gates_boot() {
                            self.fault = Some(message);
                            self.phase = Phase::Failed;
                            return Ok(());
                        }
                        service.exhaust(now);
                    }
                    None => service.restart_at = Some(Instant::now() + backoff),
                }
                continue;
            }
            if service.up() {
                // Running `restart_reset_after_ms` since its last start: the budget comes back.
                if reset_after_ns > 0
                    && service.restarts > 0
                    && service
                        .started_at_ns
                        .is_some_and(|at| now.saturating_sub(at) >= reset_after_ns)
                {
                    eprintln!(
                        "{}",
                        serde_json::json!({
                            "event": "STOCKCTL_RESTART_BUDGET_RESET",
                            "service": service.child.code(),
                            "restarts": service.restarts,
                            "running_ms": now.saturating_sub(service.started_at_ns.unwrap_or(now)) / 1_000_000,
                        })
                    );
                    service.restarts = 0;
                }
                continue;
            }
            match service.restart_at {
                Some(at) if Instant::now() >= at => {
                    service.restart_at = None;
                    service.restarts += 1;
                    service.restarts_total = service.restarts_total.saturating_add(1);
                    restart.push(index);
                }
                Some(_) => {}
                None => {
                    if service.restarts >= limit {
                        let message = format!(
                            "{} exited with code {:?} after {} restart(s); limit is {limit}",
                            service.child.code(),
                            service.exit_code,
                            service.restarts
                        );
                        service.fault = Some(message.clone());
                        // The live execd is no gate either way: a spent budget
                        // only stops its restarts (module doc, "The live execd").
                        if !service.owns_execution_state() || !service.gates_boot() {
                            service.exhaust(now);
                            continue;
                        }
                        self.fault = Some(message);
                        self.phase = Phase::Failed;
                        return Ok(());
                    }
                    service.restart_at = Some(Instant::now() + backoff);
                }
            }
        }
        for index in rerun {
            // A restart is a start: a fresh inventory before its task runs again.
            // One that cannot be written holds the execd down instead - its task
            // not run, no restart counted - and the renewal retries the write on
            // its cadence (safety audit 4 LOW-6): a handoff stockctl cannot write
            // neither exhausts the live execd nor fails the platform.
            if let Err(why) = self.hand_down() {
                let every = self.handoff_cadence();
                self.handoff_at = Some(Instant::now());
                self.services[index].hold_for_handoff(&why, every);
                self.handoff_said = Some(why);
                continue;
            }
            let service = &mut self.services[index];
            service.restarts += 1;
            service.restarts_total = service.restarts_total.saturating_add(1);
            service.start_adopted(start_timeout, Ok(()));
            // The adopted Shadow / paper execd must re-establish the execution
            // handshake inside the cold boot's budget, as a respawned execd
            // must. No relink deadline for the live execd: it is no gate.
            if self.services[index].gates_handshake() {
                self.relink_deadline = Some(Instant::now() + start_timeout);
            }
        }
        for index in restart {
            let now = now_ns()?;
            let state_dir = self.state_dir.clone();
            // The spawned live execd: a start that fails is its fault and the
            // next restart's turn, never the platform's.
            if !self.services[index].gates_boot() {
                self.services[index].spawn_ungated(&state_dir, now);
                continue;
            }
            self.services[index].spawn(&state_dir, now)?;
            // A restarted child must re-establish the execution handshake inside
            // the same budget the cold boot had, or the platform is not linked.
            self.relink_deadline =
                Some(Instant::now() + Duration::from_millis(self.config.start_timeout_ms));
        }
        if let Some(deadline) = self.relink_deadline {
            if self.execution_linked() {
                self.relink_deadline = None;
            } else if Instant::now() >= deadline {
                let message = format!(
                    "the execution handshake was not re-established within {}ms of a restart",
                    self.config.start_timeout_ms
                );
                self.fault = Some(message);
                self.phase = Phase::Failed;
            }
        }
        Ok(())
    }

    /// Consumes `<state>/stockctl.restart-<child>.request` files
    /// ([`restart_request_path`], FIX-1025 F5) while serving: one restart of a
    /// child that owns no execution state, without restarting the stack. Up, it
    /// is sent `STOP` with its budget given back, and the ordinary restart path
    /// brings it back; down or exhausted, it is re-armed (started after the
    /// restart backoff). A
    /// request for execd or the runtime is removed and refused: those restart
    /// only by an operator's command. The file's text (who asked) is logged,
    /// never interpreted; the file is removed before anything is done, so one
    /// request is one restart.
    fn take_restart_requests(&mut self) {
        if self.phase != Phase::Serving {
            return;
        }
        let state_dir = self.state_dir.clone();
        let booted_ns = self.started_at_ns;
        let backoff = Duration::from_millis(self.config.restart_backoff_ms);
        for service in &mut self.services {
            let path = restart_request_path(&state_dir, service.child);
            let Ok(body) = std::fs::read_to_string(&path) else {
                continue;
            };
            let requester: String = body.trim().chars().take(200).collect();
            let written_ns = std::fs::metadata(&path)
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .and_then(|at| i64::try_from(at.as_nanos()).ok());
            if let Err(error) = std::fs::remove_file(&path) {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "STOCKCTL_RESTART_REQUEST_REFUSED",
                        "service": service.child.code(),
                        "requester": requester,
                        "reason": format!("the request could not be removed: {error}"),
                    })
                );
                continue;
            }
            if service.owns_execution_state() {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "STOCKCTL_RESTART_REQUEST_REFUSED",
                        "service": service.child.code(),
                        "requester": requester,
                        "reason": "it owns execution state: restarted only by an operator's command",
                    })
                );
                continue;
            }
            // A request left from before this supervisor booted asked about a
            // child that has since been started fresh.
            if written_ns.is_some_and(|at| at < booted_ns) {
                eprintln!(
                    "{}",
                    serde_json::json!({
                        "event": "STOCKCTL_RESTART_REQUEST_REFUSED",
                        "service": service.child.code(),
                        "requester": requester,
                        "reason": "written before this supervisor started",
                    })
                );
                continue;
            }
            let up = service.up();
            eprintln!(
                "{}",
                serde_json::json!({
                    "event": "STOCKCTL_RESTART_REQUESTED",
                    "service": service.child.code(),
                    "requester": requester,
                    "up": up,
                    "exhausted": service.exhausted,
                    "restarts": service.restarts,
                })
            );
            if up {
                service.restarts = 0;
                service.send(&Request::Stop);
            } else {
                service.rearm(backoff);
            }
        }
    }

    /// Mirrors a runtime drain onto execd. The runtime is already draining by
    /// its own audited decision — the producer stopped first, so execd settles
    /// what it holds with nothing new arriving.
    fn begin_drain(&mut self) {
        if !matches!(self.phase, Phase::Starting | Phase::Serving) {
            return;
        }
        self.phase = Phase::Draining;
        self.shutdown_deadline =
            Some(Instant::now() + Duration::from_millis(self.config.stop_timeout_ms));
        self.stop_read_models();
        self.send_execds(&Request::Drain);
        self.publish(true);
    }

    /// `STOP` for every child that owns no execution state, in reverse start
    /// order — the account reader and the collector, when there are, then the
    /// read model.
    ///
    /// The collector's `STOP` is its whole shutdown: it closes the socket,
    /// closes its open second and commits what it holds (`stock-stream`'s
    /// supervised mode), and nothing it holds is pending execution work.
    ///
    /// It is `STOP` and not `DRAIN` because §10 gives the surface no drain of its
    /// own: its whole sequence is `RELEASE_LEASE` then `STOP`
    /// (`ServiceKind::shutdown_steps`), and `local.rs::surface` runs that same
    /// sequence for either request. So `DRAIN` would stop it while claiming
    /// otherwise, and saying `STOP` is the honest mirror. It goes first because
    /// it started last and because §10 says the core survives losing it.
    fn stop_read_models(&mut self) {
        for service in self
            .services
            .iter_mut()
            .rev()
            .filter(|service| !service.owns_execution_state())
        {
            service.send(&Request::Stop);
        }
    }

    fn begin_stop(&mut self) {
        if matches!(self.phase, Phase::Stopping | Phase::Stopped | Phase::Failed) {
            return;
        }
        if self.phase != Phase::Draining {
            // The DRAINING snapshot was never seen; execd still has to drain
            // before it is told to stop, and the read model still leaves first.
            self.stop_read_models();
            self.send_execds(&Request::Drain);
        }
        self.phase = Phase::Stopping;
        self.stop_sent = false;
        self.shutdown_deadline =
            Some(Instant::now() + Duration::from_millis(self.config.stop_timeout_ms));
        self.publish(true);
    }

    /// Sends `STOP` once the drained children have settled, then enforces the
    /// shutdown deadline.
    fn advance_shutdown(&mut self) -> Result<()> {
        let Some(deadline) = self.shutdown_deadline else {
            return Ok(());
        };
        let expired = Instant::now() >= deadline;
        if self.phase == Phase::Stopping && !self.stop_sent {
            let settled = self.services.iter().all(Managed::settled);
            if settled || expired {
                if !settled {
                    let unsettled: Vec<String> = self
                        .services
                        .iter()
                        .filter(|s| !s.settled())
                        .map(Managed::shutdown_position)
                        .collect();
                    self.fault = Some(format!(
                        "pending work did not settle within {}ms; STOP issued and the services \
                         keep refusing to release until it does [{}]",
                        self.config.stop_timeout_ms,
                        unsettled.join("; ")
                    ));
                }
                // Only the execds: the runtime stops on its own audited command,
                // and this sequence is entered because it already did; the read
                // model was told at the head of the sequence
                // ([`Supervisor::stop_read_models`]).
                self.send_execds(&Request::Stop);
                self.stop_sent = true;
                self.shutdown_deadline =
                    Some(Instant::now() + Duration::from_millis(self.config.stop_timeout_ms));
            }
            return Ok(());
        }
        if expired && self.services.iter().any(Managed::up) {
            let stuck: Vec<String> = self
                .services
                .iter()
                .filter(|s| s.up())
                .map(Managed::shutdown_position)
                .collect();
            let message = format!(
                "{} did not exit within {}ms of STOP",
                stuck.join("; "),
                self.config.stop_timeout_ms
            );
            self.fault = Some(message);
            self.phase = Phase::Failed;
        }
        Ok(())
    }

    /// Orphan reaper for this supervisor's own children: `STOP`, wait, and only
    /// then terminate the exact recorded process.
    ///
    /// This runs when the supervisor itself is leaving — after a failure, a
    /// refused boot or a console interrupt — and it is the last thing between a
    /// child and `TerminateProcess`. It is not a control plane: a parent can
    /// always end its own child, and asking it to shut down first is what keeps
    /// the durable state intact. Nothing outside this process can reach it.
    pub fn shutdown(&mut self) {
        if self.services.iter().all(|s| !s.up()) {
            return;
        }
        // Reverse start order, the same direction `stop_read_models` and
        // `advance_shutdown` use.
        for index in (0..self.services.len()).rev() {
            self.services[index].send(&Request::Stop);
        }
        let deadline = Instant::now() + Duration::from_millis(self.config.stop_timeout_ms);
        while Instant::now() < deadline {
            let now = now_ns().unwrap_or(self.started_at_ns);
            for service in &mut self.services {
                service.pump(now);
            }
            if self.services.iter().all(|s| !s.up()) {
                return;
            }
            // An adopted execd settling what it holds still samples its inventory.
            self.refresh_handoff();
            std::thread::sleep(Duration::from_millis(self.config.tick_ms));
        }
        // Re-audit 4: a live BUY whose cancel is in flight (the live execd
        // drains its BUYs first) is waited for, bounded, before the task is
        // ended — one left working may fill while nothing watches it. So is a
        // take-profit touch order's cancel the drain sent with them, and the
        // backup stop it gives back (safety audit #6 MED-2): left working, the
        // touch order keeps its lot's backup reduced while nothing watches.
        let grace = Instant::now() + crate::live_config::LIVE_BUY_CANCEL_GRACE;
        while Instant::now() < grace && self.services.iter().any(Managed::live_cancel_in_flight) {
            let now = now_ns().unwrap_or(self.started_at_ns);
            for service in &mut self.services {
                service.pump(now);
            }
            if self.services.iter().all(|s| !s.up()) {
                return;
            }
            self.refresh_handoff();
            std::thread::sleep(Duration::from_millis(self.config.tick_ms));
        }
        let budget = self.config.stop_timeout_ms;
        for service in &mut self.services {
            if !service.up() {
                continue;
            }
            // An adopted child is never signalled: its task is ended.
            if let Some(adoption) = service.adoption.as_ref() {
                // Re-audit 4: what the live execd may leave working is stated
                // loudly and recorded for the next boot before the task ends.
                if adoption.role() == adopt::AdoptedRole::Live
                    && let Some(dir) = service.own_state_dir.as_deref()
                {
                    let now = now_ns().unwrap_or(self.started_at_ns);
                    eprintln!(
                        "{}",
                        crate::live_config::record_forced_stop(dir, "stockctl", now)
                    );
                }
                service.fault = Some(match adoption.end_task() {
                    Ok(()) => format!("did not exit within {budget}ms of STOP; its task was ended"),
                    Err(why) => format!(
                        "did not exit within {budget}ms of STOP; ending its task failed: {why}"
                    ),
                });
                service.adopted_up = false;
                continue;
            }
            // The spawned live execd: what it may leave working is stated and
            // recorded for the next boot before it is terminated (re-audit 4).
            if service.child == Child::LiveExecd
                && let Some(dir) = service.own_state_dir.as_deref()
            {
                let now = now_ns().unwrap_or(self.started_at_ns);
                eprintln!(
                    "{}",
                    crate::live_config::record_forced_stop(dir, "stockctl", now)
                );
            }
            let (Some(pid), Some(start_time_ns)) = (service.pid, service.start_time_ns) else {
                service.fault = Some(
                    "child identity was never readable, so it cannot be terminated safely"
                        .to_string(),
                );
                continue;
            };
            // Identity is re-checked inside terminate: a recycled pid is never
            // signalled just because a record still names it.
            match os::terminate(pid, start_time_ns) {
                Ok(true) => {
                    service.fault = Some(format!(
                        "did not exit within {budget}ms of STOP and was terminated"
                    ));
                }
                Ok(false) => {}
                Err(error) => service.fault = Some(format!("terminate: {error}")),
            }
            if let Some(running) = service.running.as_mut() {
                match running.child.wait() {
                    Ok(status) => service.exit_code = status.code(),
                    Err(error) => service.fault = Some(format!("wait: {error}")),
                }
            }
            service.running = None;
        }
    }

    /// Releases directory ownership. The lock record is left behind so a reader
    /// can tell "stopped cleanly" from "never ran".
    pub fn release(&mut self) {
        let Some(lock) = self.lock.take() else {
            return;
        };
        let path = lock.path().display().to_string();
        if let Err(error) = lock.release() {
            self.fault = Some(format!("release {path}: {error}"));
        }
    }

    /// Writes the health documents and the child record, atomically.
    ///
    /// Publication never fails the supervisor: a failure is recorded in the
    /// next document it manages to write, and in the operator's stderr.
    pub fn publish(&mut self, force: bool) {
        let Ok(now) = now_ns() else {
            return;
        };
        let supervisor_pid = self.lock.as_ref().map_or(0, |lock| lock.record().pid);
        let stale_after = self.config.health_stale_after_ms;
        self.scan_orphans();
        let mut documents: Vec<(String, String, String)> = Vec::new();
        for service in &self.services {
            let document = ChildHealth {
                service: service.child.code().to_string(),
                supervisor: service.meta(supervisor_pid, now, stale_after),
                snapshot: service.snapshot.clone(),
            };
            match serde_json::to_string_pretty(&document) {
                Ok(body) => documents.push((
                    service.child.file_name().to_string(),
                    signature(&body, "observed_at_ns"),
                    body,
                )),
                Err(error) => eprintln!("health {}: {error}", service.child.code()),
            }
        }
        let overview = SupervisorHealth {
            pid: supervisor_pid,
            start_time_ns: self.lock.as_ref().map_or(0, |l| l.record().start_time_ns),
            started_at_ns: self.started_at_ns,
            observed_at_ns: now,
            phase: self.phase,
            state_dir: self.state_dir.clone(),
            health_stale_after_ms: stale_after,
            legacy_daemon_detected: !self.legacy.daemons.is_empty(),
            legacy_autostart_detected: !self.legacy.autostart.is_empty(),
            legacy_scan_incomplete: self.legacy.is_incomplete(),
            legacy: self.legacy.clone(),
            services: self
                .services
                .iter()
                .map(|s| s.child.code().to_string())
                .collect(),
            fault: self.fault.clone(),
            orphan_count: self.orphan_count,
            orphans: self.orphans.clone(),
            degraded_children: Some(if self.phase == Phase::Serving {
                self.services.iter().filter_map(Managed::degraded).collect()
            } else {
                Vec::new()
            }),
        };
        match serde_json::to_string_pretty(&overview) {
            Ok(body) => documents.push((
                "stockctl.json".to_string(),
                signature(&body, "observed_at_ns"),
                body,
            )),
            Err(error) => eprintln!("health stockctl: {error}"),
        }
        for (name, signature, body) in documents {
            let stale = self
                .published
                .get(&name)
                .is_none_or(|(seen, at)| force || *seen != signature || at.elapsed() >= REPUBLISH);
            if !stale {
                continue;
            }
            match health::publish(&self.state_dir, &name, body.as_bytes()) {
                Ok(()) => {
                    self.published.insert(name, (signature, Instant::now()));
                }
                Err(error) => eprintln!("health {name}: {error}"),
            }
        }
        self.write_children(supervisor_pid, force);
    }

    fn write_children(&mut self, supervisor_pid: u32, force: bool) {
        if !force
            && self
                .children_written
                .is_some_and(|at| at.elapsed() < REPUBLISH)
        {
            return;
        }
        let mut wires = Vec::new();
        for service in &self.services {
            match service.record(supervisor_pid) {
                Some(Ok(wire)) => wires.push(wire),
                Some(Err(error)) => eprintln!("child record {}: {error}", service.child.code()),
                None => {}
            }
        }
        let written = lock::write_children(&self.state_dir, &wires).and_then(|()| {
            self.services
                .iter()
                .try_for_each(|service| match service.aux_record() {
                    Some(record) => lock::write_aux(&self.state_dir, service.child, &record),
                    None => Ok(()),
                })
        });
        match written {
            Ok(()) => self.children_written = Some(Instant::now()),
            Err(error) => eprintln!("child record: {error}"),
        }
    }
}

/// A document's content with one volatile field blanked, so an unchanged
/// document is not rewritten every tick.
fn signature(body: &str, volatile: &str) -> String {
    body.lines()
        .filter(|line| !line.trim_start().starts_with(&format!("\"{volatile}\"")))
        .collect()
}

/// Runs a foreground supervisor until it drains, stops or fails.
///
/// # Errors
///
/// Everything [`Supervisor::boot`] and [`Supervisor::serve`] refuse. The
/// children are always stopped and the directory always released first.
pub fn run(state_dir: &Path, config: Config) -> Result<()> {
    // Before the first child: they inherit it (`scheduling`).
    eprintln!("{}", scheduling::normalize());
    let mut supervisor = Supervisor::new(state_dir, config)?;
    for line in supervisor.boot_report() {
        eprintln!("orphan reaper: {line}");
    }
    let result = supervisor.boot().and_then(|()| supervisor.serve());
    if let Err(error) = &result {
        supervisor.fault = Some(error.to_string());
        supervisor.phase = Phase::Failed;
    }
    supervisor.shutdown();
    supervisor.publish(true);
    supervisor.release();
    result
}

/// The spawned live execd's place among the children (module doc, "The live
/// execd"): every platform, no process identity read.
#[cfg(test)]
mod live_spawn_tests {
    use super::*;

    fn live(state_dir: &Path, exe: &str) -> Managed {
        Managed::new(Child::LiveExecd, PathBuf::from(exe), Vec::new())
            .in_own_state_dir(state_dir.join("live-execd"))
    }

    /// Spawned (no adoption), it owns execution state and gates nothing, and
    /// keeps the orphan record a spawned child keeps; execd still gates.
    #[test]
    fn a_spawned_live_execd_gates_nothing_and_keeps_an_orphan_record() {
        let dir = std::env::temp_dir().join(format!("live-spawn-{}", std::process::id()));
        let mut managed = live(&dir, "stock-execd-live.exe");
        assert!(managed.adoption.is_none());
        assert!(managed.owns_execution_state());
        assert!(!managed.gates_boot());
        assert!(!managed.gates_handshake());
        managed.pid = Some(42);
        managed.start_time_ns = Some(7);
        assert!(managed.aux_record().is_some());
        let execd = Managed::new(
            Child::Service(ServiceKind::Execd),
            PathBuf::from("stock-execd.exe"),
            Vec::new(),
        );
        assert!(execd.gates_boot() && execd.gates_handshake());
    }

    /// A spawned live execd whose image cannot start is its own fault, down
    /// since that instant (its restart's turn) — never an error of the boot.
    #[test]
    fn a_spawned_live_execd_that_cannot_start_is_its_fault() {
        let dir = std::env::temp_dir().join(format!("live-spawn-fail-{}", std::process::id()));
        let mut managed = live(&dir, "/no/such/stock-execd-live.exe");
        managed.spawn_ungated(&dir, 5);
        assert!(
            managed
                .fault
                .as_deref()
                .is_some_and(|f| f.contains("start"))
        );
        assert_eq!(managed.started_at_ns, Some(5));
        assert!(!managed.up());
        assert!(managed.degraded().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The supervisor's side of a child that stops on its own (GPT-AUTO-CHECK
/// B-0071). Windows only: child identity is read through the Win32 process
/// API, which is the one platform the supervisor runs on.
#[cfg(all(test, windows))]
mod tests {
    use std::os::windows::process::CommandExt;

    use super::*;

    /// A child that prints `line` on stdout and exits with `code` straight
    /// away — the shape of a runtime that published its last snapshot and left.
    fn exiting_child(line: &str, code: i32) -> Process {
        Command::new("cmd")
            .raw_arg(format!("/C echo {line}& exit /b {code}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("cmd starts")
    }

    /// Waits until the adopted process has exited **without** pumping it, so
    /// the supervisor has not yet read the last snapshot or seen the exit —
    /// the exact window in which the next tick's `HEALTH` probe is written.
    fn wait_exited(managed: &mut Managed) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let running = managed.running.as_mut().expect("adopted");
            if running.child.try_wait().expect("wait").is_some() {
                return;
            }
            assert!(Instant::now() < deadline, "the child did not exit");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn runtime() -> Managed {
        Managed::new(
            Child::Service(ServiceKind::Runtime),
            PathBuf::from("stock-runtime.exe"),
            Vec::new(),
        )
    }

    fn probe_after_exit(line: &str, code: i32) -> Managed {
        let mut managed = runtime();
        managed
            .adopt(exiting_child(line, code), 1)
            .expect("adopt the child");
        wait_exited(&mut managed);
        // The probe meets the closed stdin: the race, forced every time.
        managed.send(&Request::Health);
        managed.pump(2);
        assert!(managed.running.is_none(), "the exit was observed");
        managed
    }

    /// Every round forces the race rather than hoping for it: the child has
    /// published and exited before the probe is written, and its last line has
    /// not been read. A clean self-stop — `STOPPED` read afterwards, or only a
    /// success exit code because the snapshot was lost — is never a fault.
    #[test]
    fn a_probe_racing_a_self_stopped_child_is_not_a_fault() {
        for round in 0..25 {
            let stopped = probe_after_exit(r#"{"lifecycle_state":"STOPPED"}"#, 0);
            assert_eq!(stopped.fault, None, "round {round}: STOPPED + exit 0");
            assert_eq!(stopped.lifecycle_state(), Some("STOPPED"), "round {round}");

            let lost = probe_after_exit(r#"{"lifecycle_state":"DRAINING"}"#, 0);
            assert_eq!(lost.fault, None, "round {round}: STOPPED lost, exit 0");
        }
    }

    /// The same closing pipe on a child that did **not** end cleanly is still
    /// recorded — the write is judged at the exit, not excused.
    #[test]
    fn a_probe_that_meets_a_crashed_child_is_still_recorded() {
        for round in 0..10 {
            let crashed = probe_after_exit(r#"{"lifecycle_state":"READY"}"#, 3);
            let fault = crashed.fault.as_deref().unwrap_or_default();
            assert!(
                fault.contains("HEALTH control write") && fault.contains("Some(3)"),
                "round {round}: {fault:?}"
            );
        }
    }

    /// A state directory of one test, removed when it ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Scratch {
            let path = std::env::temp_dir().join(format!("stockctl-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("scratch directory");
            Scratch(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const EXECD_ARGS: [&str; 8] = [
        "--deployment",
        r"C:\stock\deploy\host_deployment.json",
        "--pipe",
        "stockbot-test",
        "--runtime-sid",
        "S-1-5-21-1-2-3-1001",
        "--execd-sid",
        "S-1-5-21-1-2-3-1002",
    ];

    /// The deployed `stockctl.toml`'s shape: execd in its own state directory,
    /// with `[execd_task]` when `adopted`.
    fn stockctl_toml(state_dir: &Path, adopted: bool) -> Config {
        Config {
            runtime_exe: Some(PathBuf::from(r"C:\stock\bin\stock-runtime.exe")),
            execd_exe: Some(PathBuf::from(r"C:\stock\bin\stock-execd.exe")),
            surface_exe: Some(PathBuf::from(r"C:\stock\bin\stock-surface.exe")),
            runtime_args: vec!["--pipe".to_owned(), "stockbot-test".to_owned()],
            execd_args: EXECD_ARGS.iter().map(|arg| (*arg).to_owned()).collect(),
            execd_state_dir: Some(state_dir.join("paper-execd")),
            execd_task: adopted.then(|| config::ExecdTaskConfig {
                task: r"\STOCK\STOCK Paper execd".to_owned(),
                pipe_namespace: "stockbot-test".to_owned(),
                sid: "S-1-5-21-1-2-3-1002".to_owned(),
            }),
            tick_ms: 5,
            stop_timeout_ms: 50,
            ..Config::default()
        }
    }

    fn task_missing(task: &str) -> std::result::Result<(), String> {
        Err(format!(
            "schtasks /Run /TN {task} exit Some(1): ERROR: The system cannot find the file \
             specified."
        ))
    }

    fn task_runs(_: &str) -> std::result::Result<(), String> {
        Ok(())
    }

    static TASK_ENDED: AtomicBool = AtomicBool::new(false);

    fn task_ends(_: &str) -> std::result::Result<(), String> {
        TASK_ENDED.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// A complete inventory taken now: the elevated scan stood in for.
    fn taken_now(_: &Config, _: &Path, now: i64) -> std::result::Result<handoff::Taken, String> {
        Ok(handoff::Taken {
            inventory: crate::safety::ColdBootInventory {
                observed_at_ns: now,
                complete: true,
                processes: Vec::new(),
                old_autostart_enabled: Some(false),
            },
            max_age_ns: 60_000_000_000,
        })
    }

    /// The adopted execd's connection stood in for: a task that runs (or, with
    /// `run`, the given answer), a control pipe the test drives, and the
    /// elevated scan its inventory is handed down from.
    fn stand_in(
        supervisor: &mut Supervisor,
        run: adopt::TaskCommand,
    ) -> (mpsc::Sender<String>, tokio::sync::mpsc::Receiver<String>) {
        supervisor.take = taken_now;
        let execd = &mut supervisor.services[1];
        let mut adoption = execd
            .adoption
            .take()
            .expect("adopted")
            .with_task_commands(run, task_ends);
        // Not connected until the test says so.
        let (lines, said, requests) = adoption.channels_for_test();
        execd.lines = Some(lines);
        execd.adoption = Some(adoption);
        (said, requests)
    }

    /// The adopted execd's control pipe as the test sets it: connected or not.
    fn pipe(supervisor: &Supervisor, connected: bool) {
        let adoption = supervisor.services[1].adoption.as_ref().expect("adopted");
        if connected {
            adoption.connect_for_test(4242);
        } else {
            adoption.disconnect_for_test();
        }
    }

    /// Owner decision 7: without `[execd_task]` — every deployment without
    /// `isolated_service_identity = true`, today's install — execd is the
    /// child it always was, spawned with the same command: its image, its own
    /// state directory, then its arguments in order, in that directory. And so
    /// is every other child.
    #[test]
    fn without_an_execd_task_execd_is_spawned_with_the_same_command() {
        let scratch = Scratch::new("spawn-pin");
        let mut supervisor = Supervisor::new(&scratch.0, stockctl_toml(&scratch.0, false))
            .expect("owns the directory");
        let execd = &supervisor.services[1];
        assert_eq!(execd.child, Child::Service(ServiceKind::Execd));
        assert!(execd.adoption.is_none(), "spawned, not adopted");
        assert!(execd.gates_handshake(), "the boot gate it always was");
        let own = scratch.0.join("paper-execd");
        let command = execd.command(&scratch.0);
        assert_eq!(
            command.get_program(),
            std::ffi::OsStr::new(r"C:\stock\bin\stock-execd.exe")
        );
        let mut expected = vec![own.as_os_str().to_owned()];
        expected.extend(EXECD_ARGS.iter().map(std::ffi::OsString::from));
        let args: Vec<std::ffi::OsString> = command.get_args().map(ToOwned::to_owned).collect();
        assert_eq!(
            args, expected,
            "state directory first, then execd_args as written"
        );
        assert_eq!(command.get_current_dir(), Some(own.as_path()));
        // The runtime: the supervisor's own directory, its arguments after it.
        let runtime = supervisor.services[0].command(&scratch.0);
        let args: Vec<&std::ffi::OsStr> = runtime.get_args().collect();
        assert_eq!(
            args,
            [
                scratch.0.as_os_str(),
                std::ffi::OsStr::new("--pipe"),
                std::ffi::OsStr::new("stockbot-test"),
            ]
        );
        assert_eq!(runtime.get_current_dir(), Some(scratch.0.as_path()));
        supervisor.release();
    }

    /// Owner decision 7: with `[execd_task]` execd is adopted, not spawned — up
    /// while its control pipe is, its health read from that pipe and its
    /// requests written to it — and it gates the execution handshake as the
    /// spawned execd does (the live execd still does not).
    #[test]
    fn an_execd_task_adopts_execd_and_its_pipes_health_gates_the_handshake() {
        let scratch = Scratch::new("adopt-health");
        let mut supervisor = Supervisor::new(&scratch.0, stockctl_toml(&scratch.0, true))
            .expect("owns the directory");
        assert_eq!(
            supervisor.services[1].adopted_role(),
            Some(adopt::AdoptedRole::Primary)
        );
        assert!(supervisor.services[1].gates_handshake());
        assert!(
            supervisor.services[0].adoption.is_none(),
            "the runtime is spawned"
        );
        assert!(
            supervisor.services[2].adoption.is_none(),
            "the read model is spawned"
        );
        let (said, mut requests) = stand_in(&mut supervisor, task_runs);
        // Before its task is run (the runtime still booting) it names no shortfall.
        assert_eq!(supervisor.services[1].adoption_shortfall(), None);
        let state_dir = scratch.0.clone();
        supervisor
            .start_execd(&state_dir, 1)
            .expect("its task runs: no refusal");
        assert!(!supervisor.services[1].up(), "no control pipe yet");
        assert!(!supervisor.execution_linked());
        // Its pipe connects: adopted, and its snapshots are its health.
        pipe(&supervisor, true);
        supervisor.services[1].pump(2);
        assert!(supervisor.services[1].up(), "up while its control pipe is");
        assert_eq!(supervisor.services[1].pid, Some(4242));
        said.send(r#"{"lifecycle_state":"READY","execution_connected":true}"#.to_owned())
            .expect("a snapshot line");
        supervisor.services[1].pump(3);
        assert!(supervisor.services[1].execution_connected());
        assert!(
            !supervisor.execution_linked(),
            "the runtime has not linked yet"
        );
        supervisor.services[0].ingest(
            r#"{"lifecycle_state":"READY","execution_connected":true}"#,
            3,
        );
        assert!(
            supervisor.execution_linked(),
            "the gate holds on the pipe's health"
        );
        // Requests travel the pipe.
        supervisor.services[1].send(&Request::Health);
        let probe = requests.try_recv().expect("a HEALTH request on the pipe");
        assert!(probe.contains("HEALTH"), "{probe}");
        supervisor.begin_drain();
        let drain = requests.try_recv().expect("a DRAIN request on the pipe");
        assert!(drain.contains("DRAIN"), "{drain}");
        // Its health row says it was adopted, and by which task.
        let meta = supervisor.services[1].meta(0, 4, 5_000);
        let adopted = meta.adopted.expect("adopted meta");
        assert_eq!(adopted.task, r"\STOCK\STOCK Paper execd");
        assert!(adopted.control_connected);
        // A stop it does not follow ends its task - never a terminate - and no
        // live execd's forced-stop record is written into its directory.
        TASK_ENDED.store(false, Ordering::SeqCst);
        supervisor.shutdown();
        assert!(TASK_ENDED.load(Ordering::SeqCst), "its task was ended");
        let fault = supervisor.services[1].fault.clone().unwrap_or_default();
        assert!(fault.contains("its task was ended"), "{fault}");
        assert!(
            !scratch
                .0
                .join("paper-execd")
                .join(crate::live_config::LIVE_FORCED_STOP_FILE)
                .exists()
        );
        supervisor.release();
    }

    /// Owner decision 7: an adopted execd whose task does not run (not
    /// registered) refuses the boot at once with its code, as a spawn that
    /// fails does; a task that runs and no control pipe within
    /// `start_timeout_ms` refuses it with `PAPER_EXECD_NOT_ADOPTED`, and a
    /// pipe that came and dropped with `PAPER_EXECD_PIPE_CLOSED`.
    #[test]
    fn an_adopted_execd_that_does_not_come_up_refuses_the_boot_with_its_code() {
        // One state directory per supervisor: a directory this process owned
        // once is refused to it again (its record names a live owner).
        let scratch = Scratch::new("adopt-unregistered");
        let state_dir = scratch.0.clone();
        // Not registered.
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
            .expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_missing);
        let refused = supervisor
            .start_execd(&state_dir, 1)
            .expect_err("a task that does not run");
        let refused = refused.to_string();
        assert!(
            refused.starts_with(adopt::PAPER_EXECD_TASK_RUN_FAILED),
            "{refused}"
        );
        assert!(
            refused.contains("cannot find"),
            "schtasks' own answer: {refused}"
        );
        assert_eq!(supervisor.fault.as_deref(), Some(refused.as_str()));
        supervisor.release();
        drop(supervisor);

        // Run, and no control pipe within start_timeout_ms.
        let scratch = Scratch::new("adopt-no-pipe");
        let state_dir = scratch.0.clone();
        let mut quick = stockctl_toml(&state_dir, true);
        quick.start_timeout_ms = 1;
        let mut supervisor = Supervisor::new(&state_dir, quick).expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_runs);
        supervisor
            .start_execd(&state_dir, 1)
            .expect("its task runs");
        std::thread::sleep(Duration::from_millis(20));
        let refused = supervisor
            .wait_until(
                Instant::now() + Duration::from_secs(30),
                "the runtime and execd did not complete the execution handshake",
                Supervisor::execution_linked,
            )
            .expect_err("no control pipe")
            .to_string();
        assert!(
            refused.starts_with(adopt::PAPER_EXECD_NOT_ADOPTED),
            "{refused}"
        );
        assert!(refused.contains(r"\STOCK\STOCK Paper execd"), "{refused}");
        supervisor.release();
        drop(supervisor);

        // Its pipe came and dropped before the handshake: an execd that exited.
        let scratch = Scratch::new("adopt-pipe-closed");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
            .expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_runs);
        supervisor
            .start_execd(&state_dir, 1)
            .expect("its task runs");
        pipe(&supervisor, true);
        supervisor.services[1].pump(2);
        assert!(supervisor.services[1].up());
        pipe(&supervisor, false);
        let refused = supervisor
            .wait_until(
                Instant::now() + Duration::from_secs(30),
                "the runtime and execd did not complete the execution handshake",
                Supervisor::execution_linked,
            )
            .expect_err("its pipe dropped during boot")
            .to_string();
        assert!(
            refused.starts_with(adopt::PAPER_EXECD_PIPE_CLOSED),
            "{refused}"
        );
        supervisor.release();
    }

    /// The state directory [`task_sees_handoff`] looks in.
    static HANDOFF_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
    /// Whether the handed-down inventory was on disk when the task ran.
    static HANDED_DOWN_AT_RUN: AtomicBool = AtomicBool::new(false);

    /// A task that runs, noting whether the inventory was handed down first.
    fn task_sees_handoff(_: &str) -> std::result::Result<(), String> {
        let dir = HANDOFF_DIR
            .lock()
            .expect("the directory")
            .clone()
            .expect("the test names its directory");
        HANDED_DOWN_AT_RUN.store(handoff::path(&dir).exists(), Ordering::SeqCst);
        Ok(())
    }

    fn task_must_not_run(task: &str) -> std::result::Result<(), String> {
        panic!("{task} was run without its handed-down inventory");
    }

    fn taken_incomplete(
        config: &Config,
        state_dir: &Path,
        now: i64,
    ) -> std::result::Result<handoff::Taken, String> {
        let mut taken = taken_now(config, state_dir, now)?;
        taken.inventory.complete = false;
        Ok(taken)
    }

    fn take_refused(_: &Config, _: &Path, _: i64) -> std::result::Result<handoff::Taken, String> {
        Err("the cold-boot inventory was not taken: autostart registry hive is not readable".into())
    }

    fn take_must_not_run(
        _: &Config,
        _: &Path,
        _: i64,
    ) -> std::result::Result<handoff::Taken, String> {
        panic!("a spawned execd is handed no inventory");
    }

    /// When the inventory in `state_dir` was taken.
    fn handed_down_at(state_dir: &Path) -> i64 {
        handoff::read_judged(state_dir, &|_| Ok(()))
            .expect("a handed-down inventory")
            .observed_at_ns
    }

    /// The handoff: before its task is run — at the start and at a restart —
    /// stockctl writes a complete inventory into the runtime's state directory
    /// (its own), never execd's; and when it cannot (its own legacy scan
    /// incomplete, the inventory taken incomplete, not taken at all) the task
    /// is not run and the boot is refused with
    /// `EXECD_INVENTORY_HANDOFF_NOT_WRITTEN`, nothing written.
    #[test]
    fn an_adopted_execd_is_handed_its_inventory_before_each_run_of_its_task() {
        let scratch = Scratch::new("handoff-before-run");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
            .expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_sees_handoff);
        *HANDOFF_DIR.lock().expect("the directory") = Some(state_dir.clone());
        HANDED_DOWN_AT_RUN.store(false, Ordering::SeqCst);
        supervisor
            .start_execd(&state_dir, 1)
            .expect("handed down, then run");
        assert!(
            HANDED_DOWN_AT_RUN.load(Ordering::SeqCst),
            "on disk before the task ran"
        );
        let read = handoff::read_judged(&state_dir, &|_| Ok(())).expect("the inventory");
        assert!(read.complete);
        assert!(
            !handoff::path(&state_dir.join("paper-execd")).exists(),
            "the runtime's directory, never execd's own"
        );
        // A restart is a start (`supervise_children`'s rerun): a fresh one
        // before the task runs again.
        let first = read.observed_at_ns;
        std::thread::sleep(Duration::from_millis(5));
        std::fs::remove_file(handoff::path(&state_dir)).expect("removed");
        HANDED_DOWN_AT_RUN.store(false, Ordering::SeqCst);
        let handed_down = supervisor.hand_down();
        supervisor.services[1].start_adopted(Duration::from_secs(30), handed_down);
        assert!(HANDED_DOWN_AT_RUN.load(Ordering::SeqCst));
        assert!(handed_down_at(&state_dir) > first, "renewed for the rerun");
        supervisor.release();
        drop(supervisor);

        // stockctl's own legacy scan — the one its boot is gated on — is
        // incomplete: nothing is handed down and the task is not run.
        let scratch = Scratch::new("handoff-legacy-incomplete");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
            .expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_must_not_run);
        supervisor.legacy.errors.push(
            "scheduled tasks C:\\Windows\\System32\\Tasks: Access is denied. (os error 5)"
                .to_owned(),
        );
        let refused = supervisor
            .start_execd(&state_dir, 1)
            .expect_err("no inventory, no run")
            .to_string();
        assert!(
            refused.starts_with(handoff::EXECD_INVENTORY_HANDOFF_NOT_WRITTEN),
            "{refused}"
        );
        assert!(refused.contains("legacy scan is incomplete"), "{refused}");
        assert_eq!(supervisor.fault.as_deref(), Some(refused.as_str()));
        assert!(!handoff::path(&state_dir).exists());
        supervisor.release();
        drop(supervisor);

        // The inventory taken incomplete, or not taken: the same refusal.
        for (tag, take) in [
            (
                "handoff-taken-incomplete",
                taken_incomplete as handoff::Take,
            ),
            ("handoff-not-taken", take_refused as handoff::Take),
        ] {
            let scratch = Scratch::new(tag);
            let state_dir = scratch.0.clone();
            let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
                .expect("owns the directory");
            let _pipe = stand_in(&mut supervisor, task_must_not_run);
            supervisor.take = take;
            let refused = supervisor
                .start_execd(&state_dir, 1)
                .expect_err("no inventory, no run")
                .to_string();
            assert!(
                refused.starts_with(handoff::EXECD_INVENTORY_HANDOFF_NOT_WRITTEN),
                "{tag}: {refused}"
            );
            assert!(!handoff::path(&state_dir).exists(), "{tag}");
            supervisor.release();
        }
    }

    /// Owner decision 7, the spawned way up pinned: without `[execd_task]` no
    /// inventory is taken or handed down — a spawned execd takes its own, as
    /// it always has.
    #[test]
    fn a_spawned_execd_is_handed_no_inventory() {
        let scratch = Scratch::new("handoff-spawned");
        let state_dir = scratch.0.clone();
        let mut spawned = stockctl_toml(&state_dir, false);
        // An image that does not exist: the spawn fails here, after whatever
        // came before it, and no real execd starts.
        spawned.execd_exe = Some(state_dir.join("no-such-stock-execd.exe"));
        let mut supervisor = Supervisor::new(&state_dir, spawned).expect("owns the directory");
        supervisor.take = take_must_not_run;
        assert!(!supervisor.adopts());
        supervisor.refresh_handoff();
        assert!(supervisor.start_execd(&state_dir, 1).is_err(), "no image");
        assert!(!handoff::path(&state_dir).exists());
        assert!(!handoff::path(&state_dir.join("paper-execd")).exists());
        supervisor.release();
    }

    /// The handed-down inventory is renewed on a service's resample cadence
    /// (`max_age / 4`) while an adopted execd may read it, not taken again
    /// inside it, and not renewed — said once, the older one left to age out —
    /// while stockctl's own legacy scan is incomplete.
    #[test]
    fn the_handed_down_inventory_is_renewed_while_an_adopted_execd_runs() {
        let scratch = Scratch::new("handoff-renewed");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
            .expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_runs);
        supervisor.refresh_handoff();
        let first = handed_down_at(&state_dir);
        assert_eq!(supervisor.handoff_every, Some(Duration::from_secs(15)));
        std::thread::sleep(Duration::from_millis(5));
        supervisor.refresh_handoff();
        assert_eq!(handed_down_at(&state_dir), first, "inside the cadence");
        supervisor.handoff_at = Instant::now().checked_sub(Duration::from_secs(16));
        supervisor.refresh_handoff();
        let renewed = handed_down_at(&state_dir);
        assert!(renewed > first, "past the cadence");
        supervisor.legacy.errors.push(
            "scheduled tasks C:\\Windows\\System32\\Tasks: Access is denied. (os error 5)"
                .to_owned(),
        );
        supervisor.handoff_at = Instant::now().checked_sub(Duration::from_secs(16));
        supervisor.refresh_handoff();
        assert_eq!(handed_down_at(&state_dir), renewed, "not renewed");
        assert!(
            supervisor
                .handoff_said
                .as_deref()
                .is_some_and(|said| said.contains("legacy scan is incomplete")),
            "{:?}",
            supervisor.handoff_said
        );
        supervisor.release();
    }

    /// How often [`task_counts_runs`] ran.
    static HELD_TASK_RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    /// A task that runs, counted.
    fn task_counts_runs(_: &str) -> std::result::Result<(), String> {
        HELD_TASK_RUNS.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// Safety audit 4 LOW-6: serving, an adopted execd that went down whose
    /// handoff cannot be written is held — its task not run and no restart
    /// counted however long it lasts, so its budget (one run here) is never
    /// spent and the platform never fails on it — its health row saying
    /// `EXECD_INVENTORY_HANDOFF_PENDING`; the renewal retries the write on its
    /// cadence, and once one is written the task runs, the restart counted then,
    /// once.
    #[test]
    fn an_execd_whose_handoff_cannot_be_written_is_held_without_spending_its_budget() {
        let scratch = Scratch::new("handoff-held");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, true))
            .expect("owns the directory");
        let _pipe = stand_in(&mut supervisor, task_counts_runs);
        HELD_TASK_RUNS.store(0, Ordering::SeqCst);
        // Serving; the other children are not this test's.
        supervisor.phase = Phase::Serving;
        supervisor.services[0].exhausted = true;
        supervisor.services[2].exhausted = true;
        assert_eq!(supervisor.config.restart_limit, 1);
        // Execd went down and its restart is due; its inventory cannot be taken.
        supervisor.services[1].restart_at = Some(Instant::now());
        supervisor.take = take_refused;
        for _ in 0..5 {
            supervisor.supervise_children().expect("serving");
            // The renewal's own retry on its cadence fails too.
            supervisor.handoff_at = None;
            supervisor.refresh_handoff();
        }
        assert_eq!(supervisor.phase, Phase::Serving, "{:?}", supervisor.fault);
        assert_eq!(
            HELD_TASK_RUNS.load(Ordering::SeqCst),
            0,
            "its task is not run"
        );
        let execd = &supervisor.services[1];
        assert!(execd.handoff_held.is_some());
        assert!(!execd.exhausted);
        assert_eq!((execd.restarts, execd.restarts_total), (0, 0));
        assert_eq!(execd.adopt_deadline, None);
        let reason = execd
            .meta(0, 1, 1_000)
            .fault
            .expect("its health row's reason");
        assert!(
            reason.starts_with(handoff::EXECD_INVENTORY_HANDOFF_PENDING),
            "{reason}"
        );
        assert!(
            reason.contains(handoff::EXECD_INVENTORY_HANDOFF_NOT_WRITTEN)
                && reason.contains("autostart registry hive"),
            "{reason}"
        );
        assert!(!handoff::path(&state_dir).exists());
        assert_eq!(supervisor.relink_deadline, None);

        // The inventory can be taken again: the renewal writes it, and the task
        // runs right after - the restart counted then, once.
        supervisor.take = taken_now;
        supervisor.handoff_at = None;
        supervisor.refresh_handoff();
        assert!(handoff::path(&state_dir).exists());
        supervisor.supervise_children().expect("serving");
        assert_eq!(HELD_TASK_RUNS.load(Ordering::SeqCst), 1, "its task runs");
        let execd = &supervisor.services[1];
        assert_eq!(execd.handoff_held, None);
        assert_eq!((execd.restarts, execd.restarts_total), (1, 1));
        assert!(execd.adopt_deadline.is_some());
        assert_eq!(execd.fault, None);
        assert!(
            supervisor.relink_deadline.is_some(),
            "the boot gate's relink"
        );
        assert_eq!(supervisor.phase, Phase::Serving);
        supervisor.release();
    }

    /// The live execd stays what it was: adopted, and no gate.
    #[test]
    fn the_adopted_live_execd_still_gates_nothing() {
        let scratch = Scratch::new("adopt-live");
        let mut with_live = stockctl_toml(&scratch.0, true);
        with_live.live_execd = Some(config::LiveExecdConfig {
            exe: Some(PathBuf::from(r"C:\stock\bin\stock-execd-live.exe")),
            state_dir: scratch.0.join("live-execd"),
            args: Vec::new(),
            task: Some(r"\STOCK\STOCK Live execd".to_owned()),
            pipe_namespace: "stockbot-test-live".to_owned(),
            sid: Some("S-1-5-21-1-2-3-1003".to_owned()),
        });
        let mut supervisor = Supervisor::new(&scratch.0, with_live).expect("owns the directory");
        let live = supervisor.live_execd().expect("the live execd");
        assert_eq!(live.adopted_role(), Some(adopt::AdoptedRole::Live));
        assert!(!live.gates_handshake());
        assert_eq!(live.adoption_shortfall(), None, "never a boot refusal");
        assert!(supervisor.services[1].gates_handshake());
        supervisor.release();
    }

    /// 정민님's same-principal release: `[live_execd]` without a task is
    /// spawned — nothing adopted — and still gates nothing: a spent restart
    /// budget exhausts it while the platform keeps serving.
    #[test]
    fn the_spawned_live_execd_gates_nothing_and_its_spent_budget_fails_nothing() {
        let scratch = Scratch::new("spawn-live");
        let mut with_live = stockctl_toml(&scratch.0, false);
        with_live.live_execd = Some(config::LiveExecdConfig {
            exe: Some(PathBuf::from(r"C:\stock\bin\stock-execd-live.exe")),
            state_dir: scratch.0.join("live-execd"),
            args: Vec::new(),
            task: None,
            pipe_namespace: "stockbot-test-live".to_owned(),
            sid: None,
        });
        let mut supervisor = Supervisor::new(&scratch.0, with_live).expect("owns the directory");
        let live = supervisor.live_execd().expect("the live execd");
        assert!(live.adoption.is_none(), "spawned, not adopted");
        assert!(!live.gates_handshake());
        assert!(!live.gates_boot());
        assert!(supervisor.services[1].gates_handshake());
        supervisor.phase = Phase::Serving;
        let limit = supervisor.config.restart_limit;
        let live = supervisor.live_execd().expect("the live execd");
        live.started_at_ns = Some(1);
        live.restarts = limit;
        live.exit_code = Some(3);
        let index = supervisor.services.len() - 1;
        // The other children up enough not to be restarted here.
        for service in &mut supervisor.services[..index] {
            service.exhausted = true;
        }
        supervisor.supervise_children().expect("serving");
        assert_eq!(
            supervisor.phase,
            Phase::Serving,
            "the platform keeps serving"
        );
        assert!(supervisor.services[index].exhausted);
        assert!(supervisor.fault.is_none());
        supervisor.release();
    }

    /// A child whose own snapshot already says `STOPPED` is not probed at all.
    #[test]
    fn a_child_that_said_stopped_is_not_probed() {
        let mut managed = runtime();
        managed
            .adopt(exiting_child(r#"{"lifecycle_state":"STOPPED"}"#, 0), 1)
            .expect("adopt the child");
        wait_exited(&mut managed);
        managed.ingest(r#"{"lifecycle_state":"STOPPED"}"#, 2);
        managed.send(&Request::Health);
        assert_eq!(managed.closing_write, None);
        assert_eq!(managed.fault, None);
    }

    /// FIX-1025 F2: a child that owns no execution state is given its budget
    /// back once it has been out of it for `restart_rest_ms`, and its restart
    /// is then due at once; an execution child never is, however long.
    #[test]
    fn an_exhausted_read_model_is_rearmed_after_its_rest_and_execd_never() {
        let scratch = Scratch::new("rearm");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, false))
            .expect("owns the directory");
        let rest_ns = 1_800_000 * 1_000_000;
        let now = now_ns().expect("clock");
        for index in [1, 2] {
            supervisor.services[index].exhaust(now - rest_ns - 1);
            supervisor.services[index].restarts = 10;
        }
        let surface = &supervisor.services[2];
        assert!(!surface.rested(now - 2, rest_ns), "not yet");
        assert!(surface.rested(now, rest_ns), "rested");
        assert!(
            !supervisor.services[1].rested(now, rest_ns),
            "execd is never re-armed"
        );
        let degraded = surface.degraded().expect("an exhausted child is degraded");
        assert!(degraded.exhausted && !degraded.running);
        assert_eq!(degraded.exhausted_at_ns, Some(now - rest_ns - 1));

        let surface = &mut supervisor.services[2];
        surface.fault = Some("STOCK_SURFACE exited".to_owned());
        surface.rearm(Duration::from_millis(31_000));
        assert!(!surface.exhausted);
        assert_eq!(surface.exhausted_at_ns, None);
        assert_eq!(surface.restarts, 0);
        assert_eq!(surface.fault, None);
        assert!(
            surface
                .restart_at
                .is_some_and(|at| at > Instant::now() + Duration::from_secs(30)),
            "the lease backoff is kept"
        );
        supervisor.release();
    }

    /// FIX-1025 F5: a restart request file is consumed once; for a child that
    /// owns no execution state it re-arms a down child, for execd or the
    /// runtime it is removed and refused.
    #[test]
    fn a_restart_request_rearms_a_read_model_and_is_refused_for_execd() {
        let scratch = Scratch::new("restart-request");
        let state_dir = scratch.0.clone();
        let mut supervisor = Supervisor::new(&state_dir, stockctl_toml(&state_dir, false))
            .expect("owns the directory");
        supervisor.phase = Phase::Serving;
        let now = now_ns().expect("clock");
        supervisor.services[1].exhaust(now);
        supervisor.services[2].exhaust(now);
        let execd = restart_request_path(&state_dir, supervisor.services[1].child);
        let surface = restart_request_path(&state_dir, supervisor.services[2].child);
        assert!(
            surface
                .file_name()
                .is_some_and(|name| name == "stockctl.restart-stock-surface.request"),
            "{}",
            surface.display()
        );
        std::fs::write(&execd, "test").expect("execd request");
        std::fs::write(&surface, "test").expect("surface request");

        supervisor.take_restart_requests();
        assert!(
            !execd.exists() && !surface.exists(),
            "each request is consumed"
        );
        assert!(supervisor.services[1].exhausted, "execd is not restarted");
        assert_eq!(supervisor.services[1].restart_at, None);
        let read_model = &supervisor.services[2];
        assert!(!read_model.exhausted);
        assert_eq!(read_model.restarts, 0);
        assert!(read_model.restart_at.is_some());

        // Not serving: a request waits for the platform to serve.
        supervisor.phase = Phase::Draining;
        std::fs::write(&surface, "test").expect("surface request");
        supervisor.take_restart_requests();
        assert!(surface.exists());
        supervisor.release();
    }
}
