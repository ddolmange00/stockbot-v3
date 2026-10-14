//! An execd adopted rather than spawned: the live execd
//! (`config::LiveExecdConfig`) and, in a deployment declaring the isolated
//! service identity, the Shadow / paper execd (`config::ExecdTaskConfig`,
//! owner decision 7, 2026-10-15) — one machinery over both roles
//! ([`AdoptedRole`]), which differ in their codes, their status file and
//! whether they gate the boot.
//!
//! Each runs as its own Windows principal (safety audit HIGH-1), which `stockctl`
//! — the runtime's principal — cannot start a process as. Its scheduled task
//! does (registered at install with that account's credentials, typed by the
//! owner; nothing here handles a password), and `stockctl`:
//!
//! * runs the task to start it ([`run_task`]) and ends the task as the last
//!   resort of a stop ([`end_task`]) — `schtasks.exe` against the task's own
//!   security descriptor, which grants the runtime's principal read and
//!   execute; the process itself is never opened, signalled or terminated;
//! * speaks to it over its control pipe ([`Adoption`]): the telemetry endpoint
//!   of its pipe namespace, owned by its declared principal or not used
//!   (`EXECUTION_PEER_REFUSED`'s rule, the pipe object's owner), carrying the
//!   requests and the health snapshots its stdin/stdout would, one line per
//!   frame.
//!
//! Up = the control pipe connected. A pipe that drops is the process gone
//! (or the pipe broken): judged like an exit, and the task is run again under
//! the restart budget. A live execd that never comes up, or uses its budget
//! up, is a red health row with its code — never a refused boot, never a
//! failed platform: Shadow and paper run without it, and the live accounts
//! stay unavailable. The Shadow / paper execd is the boot gate a spawned execd
//! is: a task that does not run, or a control pipe that does not come (or the
//! handshake behind it) within `start_timeout_ms`, refuses the boot with its
//! code, and a spent restart budget fails the platform.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Running the live execd's task failed (missing, access denied, Task
/// Scheduler down): `schtasks /Run`'s own answer follows.
pub const LIVE_EXECD_TASK_RUN_FAILED: &str = "LIVE_EXECD_TASK_RUN_FAILED";
/// Its task was run and no control pipe came within `start_timeout_ms`.
pub const LIVE_EXECD_NOT_ADOPTED: &str = "LIVE_EXECD_NOT_ADOPTED";
/// A control pipe answered whose owner is not the live execd's principal:
/// not used.
pub const LIVE_EXECD_PIPE_REFUSED: &str = "LIVE_EXECD_PIPE_REFUSED";
/// The control pipe closed without the live execd having said `STOPPED`.
pub const LIVE_EXECD_PIPE_CLOSED: &str = "LIVE_EXECD_PIPE_CLOSED";
/// Running the Shadow / paper execd's task (`[execd_task]`) failed — not
/// registered, disabled, access denied, Task Scheduler down: `schtasks /Run`'s
/// own answer follows. The boot is refused, as a spawn that fails is.
pub const PAPER_EXECD_TASK_RUN_FAILED: &str = "PAPER_EXECD_TASK_RUN_FAILED";
/// Its task was run and no control pipe came within `start_timeout_ms`: the
/// boot is refused (or, serving, the task is run again under the budget).
pub const PAPER_EXECD_NOT_ADOPTED: &str = "PAPER_EXECD_NOT_ADOPTED";
/// A control pipe answered whose owner is not the paper execd's declared
/// principal (`identities.execd_sid`): not used.
pub const PAPER_EXECD_PIPE_REFUSED: &str = "PAPER_EXECD_PIPE_REFUSED";
/// Its control pipe closed without it having said `STOPPED`.
pub const PAPER_EXECD_PIPE_CLOSED: &str = "PAPER_EXECD_PIPE_CLOSED";

/// Which execd an [`Adoption`] adopts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdoptedRole {
    /// The Shadow / paper execd (`[execd_task]`): the boot gate execd always is.
    Primary,
    /// The live execd (`[live_execd]`): never a gate.
    Live,
}

impl AdoptedRole {
    /// Whether it gates the boot and the execution handshake, and a spent
    /// restart budget fails the platform — the Shadow / paper execd's rule,
    /// whether it is spawned or adopted. The live execd gates nothing.
    pub const fn gates_boot(self) -> bool {
        matches!(self, AdoptedRole::Primary)
    }

    /// Its task did not run.
    pub const fn task_run_failed(self) -> &'static str {
        match self {
            AdoptedRole::Primary => PAPER_EXECD_TASK_RUN_FAILED,
            AdoptedRole::Live => LIVE_EXECD_TASK_RUN_FAILED,
        }
    }

    /// No control pipe within `start_timeout_ms` of its task's run.
    pub const fn not_adopted(self) -> &'static str {
        match self {
            AdoptedRole::Primary => PAPER_EXECD_NOT_ADOPTED,
            AdoptedRole::Live => LIVE_EXECD_NOT_ADOPTED,
        }
    }

    /// A control pipe owned by another principal.
    pub const fn pipe_refused(self) -> &'static str {
        match self {
            AdoptedRole::Primary => PAPER_EXECD_PIPE_REFUSED,
            AdoptedRole::Live => LIVE_EXECD_PIPE_REFUSED,
        }
    }

    /// Its control pipe closed without `STOPPED`.
    pub const fn pipe_closed(self) -> &'static str {
        match self {
            AdoptedRole::Primary => PAPER_EXECD_PIPE_CLOSED,
            AdoptedRole::Live => LIVE_EXECD_PIPE_CLOSED,
        }
    }

    /// How a fault names it.
    pub const fn named(self) -> &'static str {
        match self {
            AdoptedRole::Primary => "the paper execd",
            AdoptedRole::Live => "the live execd",
        }
    }

    /// The status file it keeps in its own state directory.
    pub const fn status_file(self) -> &'static str {
        match self {
            AdoptedRole::Primary => crate::shadow_config::PAPER_STATUS_FILE,
            AdoptedRole::Live => crate::live_config::LIVE_STATUS_FILE,
        }
    }

    /// The stem of its rotated stderr files in its own state directory's
    /// `logs` (a task-started process has no console).
    pub const fn log_stem(self) -> &'static str {
        match self {
            AdoptedRole::Primary => "paper-execd",
            AdoptedRole::Live => "live-execd",
        }
    }
}

/// One `schtasks.exe` verb against a task's full path: [`run_task`],
/// [`end_task`], or a test's stand-in.
pub type TaskCommand = fn(&str) -> Result<(), String>;

/// How long one `schtasks.exe` call may take.
const SCHTASKS_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a refused or absent control pipe is left before it is opened again.
const REOPEN_AFTER: Duration = Duration::from_secs(1);
/// After a pipe owner was refused.
const REFUSED_BACKOFF: Duration = Duration::from_secs(5);
/// Half-frame and write deadline on the control pipe, ns.
const FRAME_TIMEOUT_NS: i64 = 5_000_000_000;

/// An adopted execd's connection: one thread that keeps the control pipe
/// open, forwards every snapshot line to the supervisor and writes its
/// requests.
#[derive(Debug)]
pub struct Adoption {
    role: AdoptedRole,
    task: String,
    pipe_namespace: String,
    sid: String,
    /// The state directory its status file is in.
    state_dir: PathBuf,
    /// `schtasks /Run` ([`run_task`]).
    run: TaskCommand,
    /// `schtasks /End` ([`end_task`]).
    end: TaskCommand,
    requests: Option<tokio::sync::mpsc::Sender<String>>,
    connected: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
    note: Arc<Mutex<Option<String>>>,
}

impl Adoption {
    /// Nothing started yet: [`Adoption::open`] starts the connection.
    pub fn new(
        role: AdoptedRole,
        task: String,
        pipe_namespace: String,
        sid: String,
        state_dir: PathBuf,
    ) -> Adoption {
        Adoption {
            role,
            task,
            pipe_namespace,
            sid,
            state_dir,
            run: run_task,
            end: end_task,
            requests: None,
            connected: Arc::new(AtomicBool::new(false)),
            pid: Arc::new(AtomicU32::new(0)),
            note: Arc::new(Mutex::new(None)),
        }
    }

    /// Which execd it adopts.
    pub fn role(&self) -> AdoptedRole {
        self.role
    }

    /// The task's full path.
    pub fn task(&self) -> &str {
        &self.task
    }

    /// Runs its task (`schtasks /Run`).
    ///
    /// # Errors
    ///
    /// `schtasks`' own answer: the task missing, access denied, a timeout.
    pub fn run_task(&self) -> Result<(), String> {
        (self.run)(&self.task)
    }

    /// Ends its task (`schtasks /End`) — a stop's last resort.
    ///
    /// # Errors
    ///
    /// `schtasks`' own answer.
    pub fn end_task(&self) -> Result<(), String> {
        (self.end)(&self.task)
    }

    /// Starts the connection thread once; its snapshot lines go to `lines`.
    /// Returns the receiving end when it was started now.
    pub fn open(&mut self) -> Option<mpsc::Receiver<String>> {
        if self.requests.is_some() {
            return None;
        }
        let (lines, received) = mpsc::channel();
        let (requests, queued) = tokio::sync::mpsc::channel(16);
        self.requests = Some(requests);
        connect(
            self.role,
            self.pipe_namespace.clone(),
            self.sid.clone(),
            lines,
            queued,
            Arc::clone(&self.connected),
            Arc::clone(&self.pid),
            Arc::clone(&self.note),
        );
        Some(received)
    }

    /// Whether the control pipe is connected now.
    pub fn connected(&self) -> bool {
        self.connected.load(Ordering::SeqCst)
    }

    /// The connected process's id as the pipe reports it (display only).
    pub fn pid(&self) -> Option<u32> {
        Some(self.pid.load(Ordering::SeqCst)).filter(|pid| *pid != 0)
    }

    /// What the connection last met (a refused owner, an endpoint that does
    /// not open), when it is not connected.
    pub fn note(&self) -> Option<String> {
        self.note.lock().ok().and_then(|note| note.clone())
    }

    /// Queues one request line; `false` when it cannot be (not connected, the
    /// queue full, the thread gone).
    pub fn send(&self, line: String) -> bool {
        self.connected()
            && self
                .requests
                .as_ref()
                .is_some_and(|requests| requests.try_send(line).is_ok())
    }

    /// Age of its status file ([`AdoptedRole::status_file`]), ms; `None`
    /// when it cannot be read.
    pub fn status_file_age_ms(&self) -> Option<i64> {
        let modified = std::fs::metadata(self.state_dir.join(self.role.status_file()))
            .and_then(|meta| meta.modified())
            .ok()?;
        let age = std::time::SystemTime::now().duration_since(modified).ok()?;
        i64::try_from(age.as_millis()).ok()
    }

    /// Stands in for `schtasks` (tests).
    #[cfg(test)]
    pub(crate) fn with_task_commands(mut self, run: TaskCommand, end: TaskCommand) -> Adoption {
        self.run = run;
        self.end = end;
        self
    }

    /// The connection's channels without its thread (tests): what
    /// [`Adoption::open`] gives, not connected yet ([`Adoption::connect_for_test`]).
    /// Returns the supervisor's end of the snapshot lines, where the test
    /// writes the lines the execd says, and where it reads the requests the
    /// supervisor wrote. [`Adoption::open`] then starts nothing.
    #[cfg(test)]
    pub(crate) fn channels_for_test(
        &mut self,
    ) -> (
        mpsc::Receiver<String>,
        mpsc::Sender<String>,
        tokio::sync::mpsc::Receiver<String>,
    ) {
        let (lines, received) = mpsc::channel();
        let (requests, queued) = tokio::sync::mpsc::channel(16);
        self.requests = Some(requests);
        (received, lines, queued)
    }

    /// The control pipe connects, served by the process `pid` (tests).
    #[cfg(test)]
    pub(crate) fn connect_for_test(&self, pid: u32) {
        self.pid.store(pid, Ordering::SeqCst);
        self.connected.store(true, Ordering::SeqCst);
    }

    /// The control pipe drops (tests).
    #[cfg(test)]
    pub(crate) fn disconnect_for_test(&self) {
        self.connected.store(false, Ordering::SeqCst);
        self.pid.store(0, Ordering::SeqCst);
    }
}

fn noted(note: &Mutex<Option<String>>, said: Option<String>) {
    if let Ok(mut note) = note.lock() {
        *note = said;
    }
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn connect(
    role: AdoptedRole,
    namespace: String,
    sid: String,
    lines: mpsc::Sender<String>,
    mut requests: tokio::sync::mpsc::Receiver<String>,
    connected: Arc<AtomicBool>,
    pid: Arc<AtomicU32>,
    note: Arc<Mutex<Option<String>>>,
) {
    use stock_ipc::{Channel, DecodeEvent, Frame, Telemetry, windows::Endpoint};
    std::thread::spawn(move || {
        let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            noted(
                &note,
                Some("the control pipe's runtime did not start".to_owned()),
            );
            return;
        };
        runtime.block_on(async move {
            let endpoint = match Endpoint::<Telemetry>::new(&namespace) {
                Ok(endpoint) => endpoint,
                Err(error) => {
                    noted(&note, Some(format!("control pipe {namespace}: {error}")));
                    return;
                }
            };
            let deadline = Duration::from_nanos(FRAME_TIMEOUT_NS as u64);
            let mut sequence = 0_u64;
            loop {
                let mut pipe = match endpoint.open(FRAME_TIMEOUT_NS) {
                    Ok(pipe) => pipe,
                    Err(_) => {
                        // Nothing serves it (yet): requests meanwhile are moot.
                        while requests.try_recv().is_ok() {}
                        if requests.is_closed() {
                            return;
                        }
                        tokio::time::sleep(REOPEN_AFTER).await;
                        continue;
                    }
                };
                // The server must run as the adopted execd's principal: the pipe
                // object's owner, readable by a client of another account.
                let owner = pipe
                    .raw_handle()
                    .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotConnected))
                    .and_then(stock_ipc::windows::pipe_owner_sid);
                if !owner.as_deref().is_ok_and(|owner| owner == sid) {
                    noted(
                        &note,
                        Some(format!(
                            "{}: the control pipe's owner is {} - not {}'s principal",
                            role.pipe_refused(),
                            owner.unwrap_or_else(|error| error.to_string()),
                            role.named()
                        )),
                    );
                    drop(pipe);
                    tokio::time::sleep(REFUSED_BACKOFF).await;
                    continue;
                }
                pid.store(pipe.peer_process_id().unwrap_or(0), Ordering::SeqCst);
                noted(&note, None);
                connected.store(true, Ordering::SeqCst);
                loop {
                    tokio::select! {
                        decoded = pipe.read() => {
                            let Ok(decoded) = decoded else { break; };
                            let mut rejected = false;
                            for event in decoded {
                                match event {
                                    DecodeEvent::Frame(frame) => {
                                        let line = String::from_utf8_lossy(frame.payload())
                                            .into_owned();
                                        if lines.send(line).is_err() {
                                            connected.store(false, Ordering::SeqCst);
                                            return;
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
                        request = requests.recv() => {
                            let Some(request) = request else {
                                connected.store(false, Ordering::SeqCst);
                                return;
                            };
                            sequence = sequence.saturating_add(1);
                            let Ok(frame) = Frame::new(
                                Channel::Telemetry,
                                sequence,
                                request.trim_end().as_bytes(),
                            ) else {
                                continue;
                            };
                            let written =
                                tokio::time::timeout(deadline, pipe.write_frame(&frame)).await;
                            if !matches!(written, Ok(Ok(()))) {
                                break;
                            }
                        }
                    }
                }
                connected.store(false, Ordering::SeqCst);
                pid.store(0, Ordering::SeqCst);
                tokio::time::sleep(REOPEN_AFTER).await;
            }
        });
    });
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn connect(
    role: AdoptedRole,
    _namespace: String,
    _sid: String,
    _lines: mpsc::Sender<String>,
    _requests: tokio::sync::mpsc::Receiver<String>,
    _connected: Arc<AtomicBool>,
    _pid: Arc<AtomicU32>,
    note: Arc<Mutex<Option<String>>>,
) {
    noted(
        &note,
        Some(format!("{}'s control pipe requires Windows", role.named())),
    );
}

/// `schtasks.exe` from the system directory (never one found on `PATH`).
fn schtasks_exe() -> PathBuf {
    std::env::var_os("SystemRoot").map_or_else(
        || PathBuf::from("schtasks.exe"),
        |root| PathBuf::from(root).join("System32").join("schtasks.exe"),
    )
}

/// One `schtasks.exe` call, bounded by [`SCHTASKS_TIMEOUT`].
fn schtasks(args: &[&str]) -> Result<(), String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(schtasks_exe())
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("schtasks {}: {error}", args.join(" ")))?;
    let deadline = Instant::now() + SCHTASKS_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "schtasks {} did not answer within {} s",
                    args.join(" "),
                    SCHTASKS_TIMEOUT.as_secs()
                ));
            }
            Err(error) => return Err(format!("schtasks {}: {error}", args.join(" "))),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|error| format!("schtasks {}: {error}", args.join(" ")))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "schtasks {} exit {:?}: {}",
            args.join(" "),
            output.status.code(),
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

/// Runs an adopted execd's task (`schtasks /Run`). Harmless while it runs:
/// the task's `MultipleInstancesPolicy` is `IgnoreNew`.
///
/// # Errors
///
/// `schtasks`' own answer: the task missing, access denied, a timeout.
pub fn run_task(task: &str) -> Result<(), String> {
    schtasks(&["/Run", "/TN", task])
}

/// Ends an adopted execd's task (`schtasks /End`) — a stop's last resort,
/// after `STOP` over the control pipe was not followed within
/// `stop_timeout_ms`.
///
/// # Errors
///
/// `schtasks`' own answer.
pub fn end_task(task: &str) -> Result<(), String> {
    schtasks(&["/End", "/TN", task])
}
