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

pub mod attestation;
pub mod config;
pub mod health;
pub mod legacy;
pub mod lock;
// Also read by the legacy importer's runner liveness rule (`legacy_import::rules`).
pub(crate) mod os;

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};
use stock_runtime::lifecycle::ServiceKind;
use stock_runtime::reaper::{ChildRecord, ChildRecordWire, CommandHash, LeaseId, Pid};

use crate::service::Request;
use config::Config;
use health::{ChildHealth, ChildMeta, Phase, SupervisorHealth};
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

const fn exe_name(kind: ServiceKind) -> &'static str {
    match kind {
        ServiceKind::Runtime => "stock-runtime.exe",
        ServiceKind::Execd => "stock-execd.exe",
        ServiceKind::Surface => "stock-surface.exe",
    }
}

/// A live child process and its control pipe.
struct Running {
    child: Child,
    stdin: ChildStdin,
}

/// One supervised service.
struct Managed {
    kind: ServiceKind,
    exe: PathBuf,
    args: Vec<String>,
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
    drain_observed: bool,
    exit_code: Option<i32>,
    fault: Option<String>,
    unrecognised_output: u64,
    last_health: Option<Instant>,
    /// `STOP` has been written to this child. Nothing else is written to its
    /// stdin afterwards: a health probe racing the child's shutdown reads back
    /// as a closing pipe (`os error 232`) and would be recorded as a fault the
    /// child never had.
    stop_requested: bool,
    restart_at: Option<Instant>,
    /// Whether the restart budget is spent and this child is no longer being
    /// brought back. Set for a service the supervisor has given up on but whose
    /// death does not end the platform ([`Supervisor::supervise_children`]).
    exhausted: bool,
}

impl Managed {
    fn new(kind: ServiceKind, exe: PathBuf, args: Vec<String>) -> Managed {
        // The digest, not the argument vector: `IMP-CODE-RULES` §9 keeps command
        // lines — which is where a credential ends up — out of published state.
        let mut digest = Sha256::new();
        digest.update(exe.as_os_str().as_encoded_bytes());
        for argument in &args {
            digest.update([0]);
            digest.update(argument.as_bytes());
        }
        Managed {
            kind,
            exe,
            args,
            command_hash: hex::encode(digest.finalize()),
            running: None,
            lines: None,
            snapshot: None,
            last_snapshot_ns: None,
            started_at_ns: None,
            pid: None,
            start_time_ns: None,
            restarts: 0,
            drain_observed: false,
            exit_code: None,
            fault: None,
            unrecognised_output: 0,
            last_health: None,
            stop_requested: false,
            restart_at: None,
            exhausted: false,
        }
    }

    fn spawn(&mut self, state_dir: &Path, now_ns: i64) -> Result<()> {
        let mut child = Command::new(&self.exe)
            .arg(state_dir)
            .args(&self.args)
            .current_dir(state_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| {
                SupervisorError::Refused(format!("start {}: {error}", self.exe.display()))
            })?;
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
        self.lines = Some(lines);
        self.running = Some(Running { child, stdin });
        // A fresh child accepts controls again, whatever its predecessor was told.
        self.stop_requested = false;
        self.exhausted = false;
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
            }
            // COMMON_TRUTH replies and anything else are not health.
            Ok(_) | Err(_) => self.unrecognised_output += 1,
        }
    }

    /// Consumes everything the child said and notices that it has exited.
    fn pump(&mut self, now_ns: i64) {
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
        }
    }

    /// Writes one request on the child's own stdin control channel, in the
    /// vocabulary the child itself defines ([`Request`]).
    fn send(&mut self, request: &Request) {
        let Some(running) = self.running.as_mut() else {
            return;
        };
        if self.stop_requested {
            // The child is shutting down on our own instruction; a later probe
            // proves nothing and its write error is not the child's fault.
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
        let written = running
            .stdin
            .write_all(payload.as_bytes())
            .and_then(|()| running.stdin.flush());
        if let Err(error) = written {
            // A STOP that finds the pipe already closing (ERROR_NO_DATA 232 /
            // broken pipe) has nothing left to do: the child is leaving, which
            // is what was asked. Any other request, or any other error, is a
            // control channel failure and is recorded.
            let closing =
                error.kind() == std::io::ErrorKind::BrokenPipe || error.raw_os_error() == Some(232);
            if !(matches!(request, Request::Stop) && closing) {
                self.fault = Some(format!("{} control write: {error}", request.code()));
            }
        }
    }

    fn field(&self, name: &str) -> Option<&Value> {
        self.snapshot.as_ref().and_then(|s| s.get(name))
    }

    fn lifecycle_state(&self) -> Option<&str> {
        self.field("lifecycle_state").and_then(Value::as_str)
    }

    fn execution_connected(&self) -> bool {
        self.field("execution_connected") == Some(&Value::Bool(true))
    }

    /// [`health::owns_execution_state`] for this child.
    const fn owns_execution_state(&self) -> bool {
        health::owns_execution_state(self.kind)
    }

    /// Whether the child reports no pending order, no capital reservation and
    /// no unacknowledged frame — `ARCHITECTURE.md` §9-4's "graceful shutdown 이
    /// pending order/capital reservation 을 깨뜨리지 않음".
    fn settled(&self) -> bool {
        if self.running.is_none() {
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
        self.running.is_some()
            && matches!(
                self.lifecycle_state(),
                Some("STARTING" | "RECOVERING" | "READY" | "DEGRADED")
            )
    }

    fn record(&self, supervisor_pid: u32) -> Option<std::result::Result<ChildRecordWire, String>> {
        let pid = self.pid?;
        let start_time_ns = self.start_time_ns?;
        let heartbeat_ns = self
            .last_snapshot_ns
            .unwrap_or(start_time_ns)
            .max(start_time_ns);
        let built = (|| -> Result<ChildRecordWire> {
            Ok(ChildRecord::new(
                self.kind,
                Pid::new(pid)?,
                start_time_ns,
                LeaseId::new(format!("stockctl-{supervisor_pid}-{}", self.kind.code()))?,
                heartbeat_ns,
                CommandHash::new(self.command_hash.clone())?,
            )?
            .into())
        })();
        Some(built.map_err(|error| error.to_string()))
    }

    fn meta(&self, supervisor_pid: u32, now_ns: i64, stale_after_ms: u64) -> ChildMeta {
        let stale = match self.last_snapshot_ns {
            Some(seen) => {
                now_ns.saturating_sub(seen)
                    > i64::try_from(stale_after_ms).unwrap_or(i64::MAX) * 1_000_000
            }
            None => self.running.is_some(),
        };
        ChildMeta {
            supervisor_pid,
            pid: self.pid,
            start_time_ns: self.start_time_ns,
            started_at_ns: self.started_at_ns,
            last_snapshot_ns: self.last_snapshot_ns,
            observed_at_ns: now_ns,
            running: self.running.is_some(),
            restarts: self.restarts,
            health_stale: stale,
            drain_observed: self.drain_observed,
            unrecognised_output: self.unrecognised_output,
            exit_code: self.exit_code,
            fault: self.fault.clone(),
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
    published: BTreeMap<String, (String, Instant)>,
    children_written: Option<Instant>,
    stop_sent: bool,
    shutdown_deadline: Option<Instant>,
    relink_deadline: Option<Instant>,
    interrupt: Arc<AtomicBool>,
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
        let (lock, reaped) = Lock::acquire(state_dir, started_at_ns)?;
        let runtime_exe = match &config.runtime_exe {
            Some(path) => path.clone(),
            None => sibling_exe(exe_name(ServiceKind::Runtime))?,
        };
        let execd_exe = match &config.execd_exe {
            Some(path) => path.clone(),
            None => sibling_exe(exe_name(ServiceKind::Execd))?,
        };
        let surface_exe = match &config.surface_exe {
            Some(path) => path.clone(),
            None => sibling_exe(exe_name(ServiceKind::Surface))?,
        };
        // Start order. Everything that walks the services in reverse — the
        // shutdown mirror, the reaper — takes it from this vector.
        let services = vec![
            Managed::new(
                ServiceKind::Runtime,
                runtime_exe,
                config.runtime_args.clone(),
            ),
            Managed::new(ServiceKind::Execd, execd_exe, config.execd_args.clone()),
            Managed::new(
                ServiceKind::Surface,
                surface_exe,
                config.surface_args.clone(),
            ),
        ];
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
            boot_report: reaped,
            published: BTreeMap::new(),
            children_written: None,
            stop_sent: false,
            shutdown_deadline: None,
            relink_deadline: None,
            interrupt: Arc::new(AtomicBool::new(false)),
        })
    }

    /// Lines describing what the orphan reaper decided during boot.
    pub fn boot_report(&self) -> &[String] {
        &self.boot_report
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

    /// Whether every service bound by the execution handshake reports it.
    ///
    /// The read model is excluded by [`Managed::owns_execution_state`], not by
    /// an index, so a fourth service joins the right side of this gate by
    /// declaring what it owns.
    fn execution_linked(&self) -> bool {
        self.services
            .iter()
            .filter(|service| service.owns_execution_state())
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
        self.wait_until(deadline, "the runtime did not start serving", |s| {
            s.services[0].serving()
        })?;
        let now = now_ns()?;
        self.execd().spawn(&state_dir, now)?;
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
            s.services
                .iter()
                .filter(|service| !service.owns_execution_state())
                .all(Managed::serving)
        })?;
        self.phase = Phase::Serving;
        self.publish(true);
        Ok(())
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
            self.request_health();
            self.publish(false);
            if condition(self) {
                return Ok(());
            }
            if let Some(service) = self
                .services
                .iter()
                .find(|s| s.started_at_ns.is_some() && s.running.is_none())
            {
                let message = format!(
                    "{} exited with code {:?} during boot",
                    service.kind.code(),
                    service.exit_code
                );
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
                            s.kind.code(),
                            s.lifecycle_state().unwrap_or("NO_SNAPSHOT"),
                            s.execution_connected()
                        )
                    })
                    .collect();
                let message = format!(
                    "{failure} within {}ms [{}]",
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
        for service in &mut self.services {
            if service.running.is_none() {
                continue;
            }
            if service
                .last_health
                .is_none_or(|at| at.elapsed() >= interval)
            {
                service.last_health = Some(Instant::now());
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
            self.supervise_children()?;
            self.advance_shutdown()?;
            self.request_health();
            self.publish(false);
            if matches!(self.phase, Phase::Draining | Phase::Stopping)
                && self.services.iter().all(|s| s.running.is_none())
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
    fn follow_runtime(&mut self) {
        match self.services[0].lifecycle_state() {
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
        self.scan_legacy();
        if self.legacy.is_fail() {
            // Health FAIL, not an automatic shutdown: tearing a running platform
            // down would itself break the pending work §9-4 protects. The
            // refusal is published and `stockctl health` exits non-zero.
            self.fault = Some(self.legacy.refusal());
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
        let mut restart = Vec::new();
        for (index, service) in self.services.iter_mut().enumerate() {
            if service.running.is_some() || service.exhausted {
                continue;
            }
            match service.restart_at {
                Some(at) if Instant::now() >= at => {
                    service.restart_at = None;
                    service.restarts += 1;
                    restart.push(index);
                }
                Some(_) => {}
                None => {
                    if service.restarts >= limit {
                        let message = format!(
                            "{} exited with code {:?} after {} restart(s); limit is {limit}",
                            service.kind.code(),
                            service.exit_code,
                            service.restarts
                        );
                        service.fault = Some(message.clone());
                        if !service.owns_execution_state() {
                            service.exhausted = true;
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
        for index in restart {
            let now = now_ns()?;
            let state_dir = self.state_dir.clone();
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
        self.execd().send(&Request::Drain);
        self.publish(true);
    }

    /// `STOP` for every service that owns no execution state, in reverse start
    /// order — today that is the read model alone.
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
            self.execd().send(&Request::Drain);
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
                    self.fault = Some(format!(
                        "pending work did not settle within {}ms; STOP issued and the services \
                         keep refusing to release until it does",
                        self.config.stop_timeout_ms
                    ));
                }
                // Only execd: the runtime stops on its own audited command, and
                // this sequence is entered because it already did; the read
                // model was told at the head of the sequence
                // ([`Supervisor::stop_read_models`]).
                self.execd().send(&Request::Stop);
                self.stop_sent = true;
                self.shutdown_deadline =
                    Some(Instant::now() + Duration::from_millis(self.config.stop_timeout_ms));
            }
            return Ok(());
        }
        if expired && self.services.iter().any(|s| s.running.is_some()) {
            let stuck: Vec<&str> = self
                .services
                .iter()
                .filter(|s| s.running.is_some())
                .map(|s| s.kind.code())
                .collect();
            let message = format!(
                "{} did not exit within {}ms of STOP",
                stuck.join(", "),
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
        if self.services.iter().all(|s| s.running.is_none()) {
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
            if self.services.iter().all(|s| s.running.is_none()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(self.config.tick_ms));
        }
        let budget = self.config.stop_timeout_ms;
        for service in &mut self.services {
            if service.running.is_none() {
                continue;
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
        let mut documents: Vec<(String, String, String)> = Vec::new();
        for service in &self.services {
            let document = ChildHealth {
                service: service.kind.code().to_string(),
                supervisor: service.meta(supervisor_pid, now, stale_after),
                snapshot: service.snapshot.clone(),
            };
            match serde_json::to_string_pretty(&document) {
                Ok(body) => documents.push((
                    health::file_name(service.kind).to_string(),
                    signature(&body, "observed_at_ns"),
                    body,
                )),
                Err(error) => eprintln!("health {}: {error}", service.kind.code()),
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
                .map(|s| s.kind.code().to_string())
                .collect(),
            fault: self.fault.clone(),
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
                Some(Err(error)) => eprintln!("child record {}: {error}", service.kind.code()),
                None => {}
            }
        }
        match lock::write_children(&self.state_dir, &wires) {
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
