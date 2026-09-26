//! Operator commands of `stock-surface serve` — plan/UI.md §22 (stage 8,
//! P-11 `ui.human_command.v1`).
//!
//! | route | answer |
//! |---|---|
//! | `GET /api/v1/commands` | `ui.human_command.v1`: which operator commands the runtime's own state allows now, each target's revision, the anti-CSRF token, the newest receipts |
//! | `POST /api/v1/commands` | one operator command forwarded to the audited human path: `202` + receipt (`SENDING`), or `200` + the first verdict for an id already asked |
//! | `GET /api/v1/commands/receipt?id=` | `ui.human_command_receipt.v1`: where that command is now (the ledger's state) |
//!
//! # Authority — nothing here is a second one
//!
//! * **The ledger decides.** A command is handed to the same audited path
//!   `stockctl drain|stop|reconcile` uses: a `HumanSubmission` on the stdin of
//!   `stock-human` ([`StockHumanDoor`]), which makes it durable in
//!   `human.sqlite`, reads the runtime's revision and dispatches it over the
//!   runtime's human pipe, authenticated by the Windows principal of this
//!   process (the pipe accepts only the deployment's operator SID). TTL,
//!   revision (IN-0037: a brake passes a moved revision and the waiver is
//!   recorded), actor binding and the runtime's own refusal are the
//!   `stock-surface` kernel's and the runtime's — this module re-implements
//!   none of them and reports what the ledger wrote.
//! * **Only brakes are offered.** [`OFFERED`] is five risk-reducing kinds:
//!   engage the kill switch, pause new risk, request a reconcile, drain, stop.
//!   No order, no position command, no risk-increasing command (kill release
//!   and live enable are refused by the runtime anyway), no mode, env or
//!   configuration change can be expressed in a request body.
//! * **Browser safety.** Every request already names a loopback `Host`
//!   (`server::loopback_host`). A POST must also carry `Origin` equal to
//!   `http://<Host>` (the page this server served — exact same origin), an
//!   `application/json` body (a cross-site form cannot send one without a CORS
//!   preflight, which this server never answers), the per-process token a
//!   same-origin GET hands out in `X-Desk-Token`, and at most [`BODY_MAX`]
//!   bytes; [`RATE_MAX`] per [`RATE_WINDOW`], one command in flight.
//! * **Idempotent.** The client names the command id (`desk-…`); the same id
//!   with the same request answers the first verdict and sends nothing again,
//!   the same id with anything else is `409`.
//! * **Not running is an answer.** No live supervisor, or a runtime that is not
//!   running, answers `503 NOT_RUNNING` — the desk starts no process; the
//!   commander center starts the stack.
//!
//! What the runtime's contract has no field for — the operator's reason — is
//! appended to [`REASONS_FILE`] beside `human.sqlite` *before* the command is
//! forwarded (a command is never sent without its reason on disk), keyed by
//! command id. It annotates the ledger; it decides nothing.

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::extract::rejection::QueryRejection;
use axum::extract::{ConnectInfo, Query, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use axum::routing::get;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use stock_surface::{
    AccountId, ActorId, CommandId, CommandOutcome, CommandRecord, EntityId, EntityKind, EntityRef,
    HumanCommand, HumanCommandKind, HumanPayload, RiskApproval, RiskIncreasing, RiskReducing,
};

use super::envelope::{Effort, Published, SourceFile};
use super::materializer::now_us;
use super::runtime::read::{self, HealthDocs};
use super::runtime::runner_facts;
use super::server::{AppState, json_error, respond};
use crate::human::{HumanSubmission, read_recent, read_record};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `GET /api/v1/commands`.
pub const MODEL: &str = "ui.human_command.v1";
/// `GET /api/v1/commands/receipt` and the POST answer.
pub const RECEIPT_MODEL: &str = "ui.human_command_receipt.v1";
/// `source.kind` of both: the runtime's state directory.
const SOURCE_KIND: &str = "RUNTIME";
/// The anti-CSRF header.
pub const TOKEN_HEADER: &str = "x-desk-token";
/// Largest POST body.
pub const BODY_MAX: usize = 4096;
/// POSTs (past the origin, type and token checks) allowed per [`RATE_WINDOW`].
pub const RATE_MAX: usize = 10;
/// The rate window.
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// A command's authority window — the same minute `stockctl` gives its own.
pub const COMMAND_TTL_NS: i64 = 60_000_000_000;
/// Longest reason, in characters.
pub const REASON_MAX_CHARS: usize = 500;
/// The operator's reasons, one JSON line per asked command, beside `human.sqlite`.
pub const REASONS_FILE: &str = "desk_command_reasons.jsonl";
/// Receipts `GET /api/v1/commands` lists.
pub const HISTORY: usize = 20;
/// The id prefix of a desk command (stockctl's are `stockctl-…`).
pub const ID_PREFIX: &str = "desk-";
/// How long one `stock-human` run may take before it is stopped.
#[cfg(windows)]
const DOOR_TIMEOUT: Duration = Duration::from_secs(30);
/// Door answers and failures kept for their receipts.
const KEPT: usize = 64;

const KILL_ACTIVATE: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::KillActivate);
const PAUSE_NEW_RISK: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::PauseNewRisk);
const REQUEST_RECONCILE: HumanCommandKind =
    HumanCommandKind::RiskReducing(RiskReducing::RequestReconcile);
const DRAIN: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::Drain);
const STOP: HumanCommandKind = HumanCommandKind::RiskReducing(RiskReducing::Stop);
const KILL_RELEASE: HumanCommandKind =
    HumanCommandKind::RiskIncreasing(RiskIncreasing::KillRelease);

/// The only kinds a POST may name — every one risk-reducing (IMP-60 §4).
pub const OFFERED: [HumanCommandKind; 5] = [
    KILL_ACTIVATE,
    PAUSE_NEW_RISK,
    REQUEST_RECONCILE,
    DRAIN,
    STOP,
];

// ── configuration ────────────────────────────────────────────────────────────

/// How this server reaches the runtime's human pipe: the deployment's own
/// `stockctl.toml` (the file `stockctl` reads) plus its state directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandConfig {
    /// The state directory (`human.sqlite`, `runtime.sqlite`, `health/`, the
    /// supervisor's owner record).
    pub state_dir: PathBuf,
    /// `--human-pipe` of the runtime.
    pub namespace: String,
    /// `--runtime-sid` of the runtime (the pipe server must be this principal).
    pub runtime_sid: String,
    /// `--human-sid`: the only principal the pipe accepts.
    pub operator_sid: String,
    /// `--human-account`: the one account the pipe serves.
    pub account: String,
    /// `stock-human.exe`.
    pub human_exe: PathBuf,
}

impl CommandConfig {
    /// Reads the human-pipe identities from the runtime arguments of
    /// `stockctl.toml` — the same values the supervisor starts the runtime
    /// with, so this server cannot be pointed at another pipe or account.
    ///
    /// # Errors
    ///
    /// The file cannot be read or parsed, or a flag is missing or repeated.
    pub fn from_stockctl(state_dir: &Path, stockctl: &Path) -> Result<CommandConfig, String> {
        let text = std::fs::read_to_string(stockctl)
            .map_err(|error| format!("{}: {error}", stockctl.display()))?;
        let config = crate::supervisor::config::Config::parse(&text)
            .map_err(|error| format!("{}: {error}", stockctl.display()))?;
        let flag = |name: &str| -> Result<String, String> {
            let values: Vec<&String> = config
                .runtime_args
                .windows(2)
                .filter(|pair| pair[0] == name)
                .map(|pair| &pair[1])
                .collect();
            match values.as_slice() {
                [one] if !one.trim().is_empty() => Ok((*one).clone()),
                [] => Err(format!(
                    "{}: runtime_args 에 {name} 없음 — 러너 human pipe 가 설정되지 않은 배포",
                    stockctl.display()
                )),
                _ => Err(format!(
                    "{}: runtime_args 의 {name} 가 비었거나 둘 이상",
                    stockctl.display()
                )),
            }
        };
        let human_exe = match &config.human_exe {
            Some(path) => path.clone(),
            None => crate::supervisor::sibling_exe("stock-human.exe")
                .map_err(|error| error.to_string())?,
        };
        Ok(CommandConfig {
            state_dir: state_dir.to_path_buf(),
            namespace: flag("--human-pipe")?,
            runtime_sid: flag("--runtime-sid")?,
            operator_sid: flag("--human-sid")?,
            account: flag("--human-account")?,
            human_exe,
        })
    }

    fn human_db(&self) -> PathBuf {
        self.state_dir.join("human.sqlite")
    }

    fn reasons(&self) -> PathBuf {
        self.state_dir.join(REASONS_FILE)
    }
}

/// Takes `--stockctl-config <path>` out of the `serve` arguments (the rest
/// goes to [`super::ServeConfig::from_args`]).
///
/// # Errors
///
/// The flag without a value, or twice.
pub fn take_stockctl_flag(
    args: impl IntoIterator<Item = String>,
) -> Result<(Option<PathBuf>, Vec<String>), String> {
    let mut rest = Vec::new();
    let mut found = None;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--stockctl-config" {
            let value = args
                .next()
                .ok_or_else(|| "--stockctl-config requires a value".to_string())?;
            if found.replace(PathBuf::from(value)).is_some() {
                return Err("duplicate option --stockctl-config".to_string());
            }
        } else {
            rest.push(arg);
        }
    }
    Ok((found, rest))
}

// ── the door to the audited path ─────────────────────────────────────────────

/// The one way a command leaves this server.
pub trait HumanDoor: Send + Sync {
    /// The OS principal commands are authenticated as (every command's
    /// `actor`: the human pipe binds the actor to its peer).
    ///
    /// # Errors
    ///
    /// Why no principal can be established here.
    fn principal(&self) -> Result<String, String>;

    /// Hands one submission to the audited path and returns the record the
    /// ledger holds afterwards.
    ///
    /// # Errors
    ///
    /// Why the path did not finish (the ledger may still hold the command,
    /// recoverable by the next run).
    fn submit(&self, submission: &HumanSubmission) -> Result<CommandRecord, String>;
}

/// `stock-human <state-dir> <namespace> <runtime-sid>`, one submission on
/// stdin — exactly how `stockctl drain|stop|reconcile` issues its commands.
pub struct StockHumanDoor {
    #[cfg_attr(not(windows), allow(dead_code))]
    config: CommandConfig,
}

impl StockHumanDoor {
    /// The door of `config`.
    pub fn new(config: CommandConfig) -> StockHumanDoor {
        StockHumanDoor { config }
    }
}

#[cfg(windows)]
impl HumanDoor for StockHumanDoor {
    fn principal(&self) -> Result<String, String> {
        stock_ipc::windows::process_user_sid(None).map_err(|error| error.to_string())
    }

    fn submit(&self, submission: &HumanSubmission) -> Result<CommandRecord, String> {
        use std::io::Read;
        use std::process::{Command, Stdio};
        let line = serde_json::to_string(submission).map_err(|error| error.to_string())?;
        let exe = &self.config.human_exe;
        let mut child = Command::new(exe)
            .arg(&self.config.state_dir)
            .arg(&self.config.namespace)
            .arg(&self.config.runtime_sid)
            .current_dir(&self.config.state_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{} 시작 실패 — {error}", exe.display()))?;
        {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| "stock-human stdin 없음".to_string())?;
            writeln!(stdin, "{line}")
                .map_err(|error| format!("stock-human 입력 실패 — {error}"))?;
            // Closing stdin ends stock-human's loop after this one command.
        }
        let mut stdout = child.stdout.take();
        let mut stderr = child.stderr.take();
        let out = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stdout.as_mut() {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let err = std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(pipe) = stderr.as_mut() {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        });
        let deadline = Instant::now() + DOOR_TIMEOUT;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break Err(format!(
                        "stock-human 이 {}초 안에 끝나지 않아 멈춤 — 명령은 human.sqlite 에 남아 다음 전달 때 복구됨",
                        DOOR_TIMEOUT.as_secs()
                    ));
                }
                Err(error) => break Err(format!("stock-human 대기 실패 — {error}")),
            }
        };
        let out = out.join().unwrap_or_default();
        let err = err.join().unwrap_or_default();
        let status = status?;
        if !status.success() {
            let last = err
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("");
            let last: String = last.chars().take(300).collect();
            return Err(format!(
                "stock-human 이 끝내지 못함(종료 코드 {}) — {last}",
                status
                    .code()
                    .map_or_else(|| "없음".to_string(), |c| c.to_string())
            ));
        }
        let line = out
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .ok_or_else(|| "stock-human 이 원장 기록을 출력하지 않음".to_string())?;
        serde_json::from_str::<CommandRecord>(line)
            .map_err(|error| format!("stock-human 출력이 원장 기록이 아님 — {error}"))
    }
}

#[cfg(not(windows))]
impl HumanDoor for StockHumanDoor {
    fn principal(&self) -> Result<String, String> {
        Err(NOT_WINDOWS.to_string())
    }

    fn submit(&self, _submission: &HumanSubmission) -> Result<CommandRecord, String> {
        Err(NOT_WINDOWS.to_string())
    }
}

#[cfg(not(windows))]
const NOT_WINDOWS: &str =
    "운영 명령은 Windows 인증 파이프(stock-human)로만 보낸다 — 이 플랫폼에서는 꺼져 있음";

// ── the gate ─────────────────────────────────────────────────────────────────

struct Setup {
    config: CommandConfig,
    door: Arc<dyn HumanDoor>,
    /// The principal commands are issued as, or why commands are off.
    principal: Result<String, String>,
}

#[derive(Default)]
struct Inner {
    posts: VecDeque<Instant>,
    in_flight: Option<String>,
    failed: BTreeMap<String, String>,
    answered: BTreeMap<String, CommandRecord>,
}

/// Everything the three routes share.
pub struct Gate {
    setup: Option<Setup>,
    token: String,
    inner: Mutex<Inner>,
    /// Who owns the client end of a POST's connection.
    peer: Arc<dyn PeerIdentity>,
    /// The bound address — the server end every POST connection names.
    server: OnceLock<SocketAddr>,
    /// `(market, account_id)` as last read from `execution_accounts`. An
    /// account's market never changes once opened, so a brake can still find
    /// its account while `runtime.sqlite` cannot be read right now.
    known_accounts: Mutex<Vec<(String, String)>>,
}

// ── who is on the other end ─────────────────────────────────────────────────

/// The OS user behind a loopback connection. The anti-CSRF token keeps a
/// browser page of another origin out; this keeps every local process that is
/// not the operator's out — they could read the token with a plain GET.
pub trait PeerIdentity: Send + Sync {
    /// The Windows user SID of the process that owns the client end `peer` of
    /// a TCP connection to `server`.
    ///
    /// # Errors
    ///
    /// Why the owner cannot be established — the POST is then refused.
    fn peer_sid(&self, peer: SocketAddr, server: SocketAddr) -> Result<String, String>;
}

/// The operating system's answer ([`tcp_peer_sid`]).
pub struct OsPeer;

impl PeerIdentity for OsPeer {
    fn peer_sid(&self, peer: SocketAddr, server: SocketAddr) -> Result<String, String> {
        tcp_peer_sid(peer, server)
    }
}

/// The user SID of the process owning the client end `peer` of a loopback TCP
/// connection to `server`: the connection's owner PID from the IPv4 TCP table
/// (`GetExtendedTcpTable`, `TCP_TABLE_OWNER_PID_ALL`), then that process's
/// token user (`stock_ipc::windows::process_user_sid`).
///
/// # Errors
///
/// Not IPv4, no row or more than one owner for the endpoint pair, or the
/// process cannot be opened (another user's process usually cannot).
#[cfg(windows)]
pub fn tcp_peer_sid(peer: SocketAddr, server: SocketAddr) -> Result<String, String> {
    let pid = tcp_owner_pid(peer, server)?;
    stock_ipc::windows::process_user_sid(Some(pid))
        .map_err(|error| format!("접속 프로세스(pid {pid})의 사용자를 읽지 못함 — {error}"))
}

/// Not Windows: no owner lookup, so every POST is refused.
///
/// # Errors
///
/// Always.
#[cfg(not(windows))]
pub fn tcp_peer_sid(_peer: SocketAddr, _server: SocketAddr) -> Result<String, String> {
    Err("접속 프로세스의 사용자 확인은 Windows 전용 — 이 플랫폼에서는 명령을 받지 않음".to_string())
}

#[cfg(windows)]
fn tcp_owner_pid(peer: SocketAddr, server: SocketAddr) -> Result<u32, String> {
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        GetExtendedTcpTable, TCP_TABLE_OWNER_PID_ALL,
    };
    const AF_INET: u32 = 2;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    /// `MIB_TCPROW_OWNER_PID`: six `u32` — state, local addr, local port,
    /// remote addr, remote port, owning pid — after the `u32` row count.
    const ROW: usize = 24;
    let (SocketAddr::V4(peer), SocketAddr::V4(server)) = (peer, server) else {
        return Err("IPv4 루프백 접속만 확인한다".to_string());
    };
    let mut size: u32 = 0;
    let mut buffer: Vec<u64> = Vec::new();
    let mut filled = false;
    for _ in 0..4 {
        let table = if buffer.is_empty() {
            std::ptr::null_mut()
        } else {
            buffer.as_mut_ptr().cast()
        };
        // SAFETY: `table` is null with `size` 0 (a size query) or points to
        // `buffer`, whose byte length is at least `size`.
        let status = unsafe {
            GetExtendedTcpTable(table, &mut size, 0, AF_INET, TCP_TABLE_OWNER_PID_ALL, 0)
        };
        match status {
            0 if !buffer.is_empty() => {
                filled = true;
                break;
            }
            0 | ERROR_INSUFFICIENT_BUFFER => {
                buffer = vec![0u64; (size as usize).div_ceil(8) + 1];
                size = u32::try_from(buffer.len() * 8).unwrap_or(u32::MAX);
            }
            other => return Err(format!("TCP 표를 읽지 못함(GetExtendedTcpTable {other})")),
        }
    }
    if !filled {
        return Err("TCP 표가 계속 커져 읽지 못함".to_string());
    }
    // SAFETY: the call succeeded and wrote at most `size` bytes into `buffer`,
    // which is at least that long; the bytes are read as plain integers.
    let bytes: &[u8] = unsafe {
        std::slice::from_raw_parts(
            buffer.as_ptr().cast::<u8>(),
            (size as usize).min(buffer.len() * 8),
        )
    };
    let word = |at: usize| -> Option<u32> {
        bytes
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_ne_bytes)
    };
    let count = word(0).ok_or("TCP 표가 비었음")? as usize;
    let port = |raw: u32| u16::from_be((raw & 0xffff) as u16);
    let mut owners: Vec<u32> = Vec::new();
    for index in 0..count {
        let at = 4 + index * ROW;
        let (Some(local), Some(local_port), Some(remote), Some(remote_port), Some(pid)) = (
            word(at + 4),
            word(at + 8),
            word(at + 12),
            word(at + 16),
            word(at + 20),
        ) else {
            return Err("TCP 표 행이 잘림".to_string());
        };
        if local.to_ne_bytes() == peer.ip().octets()
            && port(local_port) == peer.port()
            && remote.to_ne_bytes() == server.ip().octets()
            && port(remote_port) == server.port()
            && !owners.contains(&pid)
        {
            owners.push(pid);
        }
    }
    match owners.as_slice() {
        [pid] if *pid != 0 => Ok(*pid),
        [] => Err(format!(
            "{peer} → {server} 접속을 가진 프로세스를 찾지 못함"
        )),
        _ => Err(format!(
            "{peer} → {server} 접속의 소유 프로세스가 하나로 정해지지 않음"
        )),
    }
}

/// What the runtime does to an account nobody has put a control on yet.
const FIRST_CONTROL_NOTICE: &str = "이 계좌의 첫 제어 명령 — 러너가 제어 기록 없는 계좌를 '킬 켜짐'으로 초기화(UNINITIALIZED_FAIL_CLOSED)하므로 긴급 차단(킬)도 함께 켜지고, 러너에는 해제 경로가 없음";

/// Why commands are off when no `--stockctl-config` was given.
const NOT_CONFIGURED: &str = "운영 명령 통로 미설정 — stock-surface serve --runtime-state <폴더> --stockctl-config <stockctl.toml>(러너 human pipe 배포)로 켜진다";

impl Gate {
    /// No command path: every command is off, with the reason.
    pub fn disabled() -> Gate {
        Gate {
            setup: None,
            token: fresh_token(),
            inner: Mutex::new(Inner::default()),
            peer: Arc::new(OsPeer),
            server: OnceLock::new(),
            known_accounts: Mutex::new(Vec::new()),
        }
    }

    /// The gate of `config`, forwarding through `door`; a POST is taken only
    /// from a connection whose owning process runs as the operator (`peer`).
    pub fn new(
        config: CommandConfig,
        door: Arc<dyn HumanDoor>,
        peer: Arc<dyn PeerIdentity>,
    ) -> Gate {
        let principal = door.principal().and_then(|principal| {
            if principal == config.operator_sid {
                Ok(principal)
            } else {
                Err("이 표면 프로세스의 사용자가 배포의 운영자 SID(--human-sid)가 아님 — 러너 human pipe 가 이 사용자의 명령을 받지 않음".to_string())
            }
        });
        Gate {
            setup: Some(Setup {
                config,
                door,
                principal,
            }),
            token: fresh_token(),
            inner: Mutex::new(Inner::default()),
            peer,
            server: OnceLock::new(),
            known_accounts: Mutex::new(Vec::new()),
        }
    }

    /// The bound address (set once by `start_with_commands`).
    pub fn bind(&self, server: SocketAddr) {
        let _ = self.server.set(server);
    }

    /// Refuses a POST whose connection is not owned by an operator process.
    fn check_peer(&self, peer: SocketAddr) -> Result<(), Refused> {
        let forbidden = |message: String| Refused(StatusCode::FORBIDDEN, "PEER_REFUSED", message);
        let Some(setup) = &self.setup else {
            return Ok(());
        };
        let server = self.server.get().copied().ok_or_else(|| {
            forbidden("서버 주소를 아직 모름 — 접속 프로세스를 확인할 수 없어 거절".to_string())
        })?;
        let sid = self
            .peer
            .peer_sid(peer, server)
            .map_err(|why| forbidden(format!("접속 프로세스를 확인하지 못해 거절 — {why}")))?;
        if sid != setup.config.operator_sid {
            return Err(forbidden(
                "요청한 프로세스의 사용자가 배포의 운영자가 아님 — 운영 명령은 운영자 사용자의 브라우저에서만".to_string(),
            ));
        }
        Ok(())
    }

    /// Accounts as read now, or — when `runtime.sqlite` cannot be read — as
    /// last read (`accounts_remembered`).
    fn remember_accounts(&self, now: &mut Now) {
        let mut known = self
            .known_accounts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if now.db_reason.is_none() {
            known.clone_from(&now.accounts);
        } else if now.accounts.is_empty() && !known.is_empty() {
            now.accounts.clone_from(&known);
            now.accounts_remembered = true;
        }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Why no command can be sent at all, or `None`.
    fn off(&self) -> Option<String> {
        match &self.setup {
            None => Some(NOT_CONFIGURED.to_string()),
            Some(setup) => setup.principal.as_ref().err().cloned(),
        }
    }
}

/// 256 bits for the per-process anti-CSRF token: SHA-256 over four SipHash
/// outputs whose keys `RandomState` draws from the OS random source, plus the
/// pid and the start instant. The token is not a credential — the OS
/// principal is — it only proves the POST came from a page that could read
/// this server's same-origin GET.
fn fresh_token() -> String {
    use sha2::{Digest, Sha256};
    use std::hash::{BuildHasher, Hasher};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut digest = Sha256::new();
    for salt in 0u64..4 {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(salt);
        hasher.write_u128(nanos);
        hasher.write_u32(std::process::id());
        digest.update(hasher.finish().to_le_bytes());
    }
    digest.update(nanos.to_le_bytes());
    hex::encode(digest.finalize())
}

fn same_bytes(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

// ── what the runtime's own state allows now ─────────────────────────────────

/// One read of the state directory: supervisor, runtime, accounts, control.
struct Now {
    supervisor_live: Option<bool>,
    supervisor_reason: Option<String>,
    runtime_alive: Option<bool>,
    lifecycle: Option<String>,
    runtime_reason: Option<String>,
    runtime_db: read::DbFile,
    db_reason: Option<String>,
    /// `(market, account_id)` from `execution_accounts`.
    accounts: Vec<(String, String)>,
    /// `accounts` is the last successful read, not this one.
    accounts_remembered: bool,
    /// The pipe account's control row.
    control: Control,
}

#[derive(Clone, Copy, Debug, Default)]
struct Control {
    revision: u64,
    kill_engaged: bool,
    paused: bool,
    reconcile_requested: bool,
    recorded: bool,
}

fn read_now(config: &CommandConfig, now_ns: i64) -> Now {
    let (supervisor_live, supervisor_reason) =
        match crate::supervisor::lock::read_record(&config.state_dir) {
            Ok(record) => match record.is_live() {
                Ok(true) => (Some(true), None),
                Ok(false) => (
                    Some(false),
                    Some(format!(
                        "감독기(stockctl, pid {})가 가동 중이 아님",
                        record.pid
                    )),
                ),
                Err(error) => (
                    None,
                    Some(format!("감독기 가동 여부를 읽지 못함 — {error}")),
                ),
            },
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (
                Some(false),
                Some(
                    "감독기 기록(stockctl.owner.json) 없음 — stockctl 이 이 폴더를 감독하지 않음"
                        .to_string(),
                ),
            ),
            Err(error) => (None, Some(format!("감독기 기록을 읽지 못함 — {error}"))),
        };
    let facts = runner_facts(&HealthDocs::read(&config.state_dir), now_ns);
    let (runtime_db, conn) = read::open_checked(
        &config.state_dir,
        read::RUNTIME_DB,
        stock_domain::sqlite::RUNTIME_SCHEMA_VERSION,
    );
    let mut now = Now {
        supervisor_live,
        supervisor_reason,
        runtime_alive: facts.alive,
        lifecycle: facts.lifecycle,
        runtime_reason: facts.reason,
        db_reason: runtime_db.reason.clone(),
        runtime_db,
        accounts: Vec::new(),
        accounts_remembered: false,
        control: Control::default(),
    };
    if let Some(conn) = conn {
        match read_accounts(&conn, &config.account) {
            Ok((accounts, control)) => {
                now.accounts = accounts;
                now.control = control;
            }
            Err(error) => {
                now.db_reason = Some(format!("{} 읽기 실패 — {error}", read::RUNTIME_DB));
            }
        }
    }
    now
}

type AccountsAndControl = (Vec<(String, String)>, Control);

fn read_accounts(
    conn: &rusqlite::Connection,
    account: &str,
) -> rusqlite::Result<AccountsAndControl> {
    use rusqlite::OptionalExtension;
    let tx = conn.unchecked_transaction()?;
    let accounts = {
        let mut stmt = tx.prepare(
            "SELECT market, account_id FROM execution_accounts ORDER BY market, account_id",
        )?;
        stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let human: Option<(i64, i64, i64)> = tx
        .query_row(
            "SELECT revision, paused, reconcile_requested FROM human_account_control WHERE account_id = ?1",
            [account],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let kill: Option<i64> = tx
        .query_row(
            "SELECT engaged FROM kill_switch WHERE account_id = ?1",
            [account],
            |r| r.get(0),
        )
        .optional()?;
    let mut control = Control {
        kill_engaged: kill == Some(1),
        recorded: human.is_some() || kill.is_some(),
        ..Control::default()
    };
    if let Some((revision, paused, reconcile)) = human {
        control.revision = u64::try_from(revision).unwrap_or(0);
        control.paused = paused == 1;
        control.reconcile_requested = reconcile == 1;
    }
    Ok((accounts, control))
}

/// Why one command cannot be sent now.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Block {
    /// The platform (supervisor or runtime) is not running.
    NotRunning(String),
    /// Anything else: not configured, not this account, already in effect.
    NotAllowed(String),
}

impl Block {
    fn reason(&self) -> &str {
        match self {
            Block::NotRunning(reason) | Block::NotAllowed(reason) => reason,
        }
    }
    const fn code(&self) -> &'static str {
        match self {
            Block::NotRunning(_) => "NOT_RUNNING",
            Block::NotAllowed(_) => "NOT_ALLOWED",
        }
    }
}

fn market_word(market: &str) -> &str {
    match market {
        "KR" => "국장",
        "US" => "미장",
        other => other,
    }
}

/// The surface's reading of the runtime's health, as a sentence when it is not
/// "running" — a notice on a brake, never its block: stale health, a
/// supervisor fault or an unreadable database are exactly when a brake is
/// needed, and the pipe and the ledger answer whether it was carried out.
fn runtime_notice(now: &Now) -> Option<String> {
    let why = now.runtime_reason.as_deref().unwrap_or("사유 미제공");
    let health = match now.runtime_alive {
        Some(true) => None,
        Some(false) => Some(format!("표면 판정: 러너 가동 확인 안 됨 — {why}")),
        None => Some(format!("표면 판정: 러너 가동 여부 모름 — {why}")),
    };
    let lifecycle = now
        .lifecycle
        .as_deref()
        .filter(|state| matches!(*state, "DRAINING" | "STOPPING" | "STOPPED"))
        .map(|state| format!("러너 수명 상태 {state}"));
    let db = now.db_reason.as_ref().map(|reason| {
        format!(
            "러너 DB 를 지금 읽지 못함({reason}){}",
            if now.accounts_remembered {
                " — 계좌는 마지막으로 읽은 값"
            } else {
                ""
            }
        )
    });
    let parts: Vec<String> = [health, lifecycle, db].into_iter().flatten().collect();
    (!parts.is_empty()).then(|| {
        format!(
            "{} · 그래도 보내면 러너 파이프·원장이 실제로 받았는지 답한다",
            parts.join(" · ")
        )
    })
}

fn supervisor_block(now: &Now) -> Option<Block> {
    match now.supervisor_live {
        Some(true) => None,
        _ => Some(Block::NotRunning(
            now.supervisor_reason
                .clone()
                .unwrap_or_else(|| "감독기 가동 여부 모름".to_string()),
        )),
    }
}

impl Gate {
    /// The block of `kind` against the pipe account in `now` (`None` = it may
    /// be sent). `market` is the market scope a market command is shown under.
    fn block(&self, kind: HumanCommandKind, market: Option<&str>, now: &Now) -> Option<Block> {
        if let Some(off) = self.off() {
            return Some(Block::NotAllowed(off));
        }
        let setup = self.setup.as_ref()?;
        let pipe = setup.config.account.as_str();
        if kind == KILL_RELEASE {
            return Some(Block::NotAllowed(
                "러너가 받지 않는 명령 — 킬 해제는 위험을 늘리는 명령이라 이 Shadow 러너가 거부함(stock-runtime human::effect). 해제 경로는 백엔드 공백".to_string(),
            ));
        }
        if !OFFERED.contains(&kind) {
            return Some(Block::NotAllowed(format!(
                "데스크가 보내지 않는 명령 {}",
                kind.code()
            )));
        }
        if let Some(market) = market {
            let account = now
                .accounts
                .iter()
                .find(|(m, _)| m == market)
                .map(|(_, a)| a.as_str());
            match account {
                None if now.db_reason.is_some() => {
                    return Some(Block::NotAllowed(format!(
                        "{} 계좌를 모름 — 러너 DB 를 읽지 못했고 이 표면이 아직 한 번도 읽지 못함",
                        market_word(market)
                    )));
                }
                None => {
                    return Some(Block::NotAllowed(format!(
                        "{} Shadow 계좌가 러너에 없음",
                        market_word(market)
                    )));
                }
                Some(account) if account != pipe => {
                    return Some(Block::NotAllowed(format!(
                        "러너 명령 통로(human pipe)가 받는 계좌는 {pipe} 하나 — 이 시장 계좌 {account} 는 통로 밖(배포 identities.human_account)"
                    )));
                }
                Some(_) => {}
            }
        }
        if matches!(kind, DRAIN | STOP) {
            // A shutdown is gated as `stockctl drain|stop` gates it: a live
            // supervisor must own the directory. A runtime already shutting
            // down refuses a second one (`HostService::apply_human`: "runtime is
            // draining"), which would strand a DISPATCHED row — so that stays a
            // block too. Health that is merely stale is a notice.
            if let Some(block) = supervisor_block(now) {
                return Some(block);
            }
            if let Some(state) = now
                .lifecycle
                .as_deref()
                .filter(|state| matches!(*state, "DRAINING" | "STOPPING" | "STOPPED"))
            {
                return Some(Block::NotAllowed(format!(
                    "러너가 이미 종료 절차 중(수명 상태 {state})"
                )));
            }
            return None;
        }
        // A brake is never held back by the surface's health reading
        // (`runtime_notice`). Only a state the runtime's own rows say is
        // already in effect is.
        if now.db_reason.is_some() {
            return None;
        }
        let c = now.control;
        let already = match kind {
            KILL_ACTIVATE if c.kill_engaged => Some("이미 켜져 있음"),
            PAUSE_NEW_RISK if c.paused => Some("이미 일시정지(킬이 켜지면 함께 정지)"),
            REQUEST_RECONCILE if c.reconcile_requested => Some("앞선 대사 요청이 아직 처리 전"),
            _ => None,
        };
        already.map(|reason| Block::NotAllowed(reason.to_string()))
    }

    fn command_rows(
        &self,
        kinds: &[HumanCommandKind],
        market: Option<&str>,
        now: &Now,
    ) -> Vec<Value> {
        let pipe_market = market.is_some_and(|market| {
            self.setup.as_ref().is_some_and(|setup| {
                now.accounts
                    .iter()
                    .any(|(m, a)| m == market && *a == setup.config.account)
            })
        });
        // service/durable/control.rs `apply_human`: an account with no control
        // rows is initialised kill-engaged (`UNINITIALIZED_FAIL_CLOSED`) before
        // any effect, so its first pause or reconcile also engages the kill.
        let first_control = pipe_market && now.db_reason.is_none() && !now.control.recorded;
        let health = runtime_notice(now);
        kinds
            .iter()
            .map(|kind| {
                let block = self.block(*kind, market, now);
                let first = (first_control && matches!(*kind, PAUSE_NEW_RISK | REQUEST_RECONCILE))
                    .then_some(FIRST_CONTROL_NOTICE.to_string());
                let parts: Vec<String> = [first, health.clone()].into_iter().flatten().collect();
                let notice = (block.is_none() && !parts.is_empty()).then(|| parts.join(" · "));
                json!({
                    "kind": kind.code(),
                    "risk_class": kind.risk_class().code(),
                    "allowed": block.is_none(),
                    "block": block.as_ref().map(Block::code),
                    "blank_reason": block.as_ref().map(|b| b.reason().to_string()),
                    "notice": notice,
                })
            })
            .collect()
    }

    /// `ui.human_command.v1` `data` and its files.
    fn availability(&self, now_ns: i64) -> (Value, Vec<SourceFile>) {
        let Some(setup) = &self.setup else {
            return (
                json!({
                    "configured": false,
                    "blank_reason": NOT_CONFIGURED,
                    "csrf_token": null,
                    "pipe": null,
                    "platform": null,
                    "scopes": [],
                    "recent": [],
                    "recent_blank_reason": NOT_CONFIGURED,
                    "reason_log": null,
                    "limits": limits(),
                }),
                Vec::new(),
            );
        };
        let config = &setup.config;
        let mut now = read_now(config, now_ns);
        self.remember_accounts(&mut now);
        let pipe = config.account.as_str();
        let revision = |account: Option<&str>| -> (Value, Option<String>) {
            if now.db_reason.is_some() {
                return (Value::Null, now.db_reason.clone());
            }
            match account {
                Some(a) if a == pipe => (Value::from(now.control.revision), None),
                Some(_) => (
                    Value::Null,
                    Some("명령 통로 밖 계좌 — 이 표면이 revision 을 쓸 일이 없음".to_string()),
                ),
                None => (Value::Null, Some("계좌 없음".to_string())),
            }
        };
        let control = |account: Option<&str>| -> Value {
            match account {
                Some(a) if a == pipe && now.db_reason.is_none() => json!({
                    "kill_engaged": now.control.kill_engaged,
                    "paused": now.control.paused,
                    "reconcile_requested": now.control.reconcile_requested,
                    "blank_reason": (!now.control.recorded).then_some("제어 기록 없음(한 번도 걸린 적 없음)"),
                }),
                _ => Value::Null,
            }
        };
        let mut scopes: Vec<Value> = ["KR", "US"]
            .iter()
            .map(|market| {
                let account = now
                    .accounts
                    .iter()
                    .find(|(m, _)| m == market)
                    .map(|(_, a)| a.as_str());
                let (rev, rev_blank) = revision(account);
                json!({
                    "scope": "MARKET",
                    "market": market,
                    "account_id": account,
                    "target": account.map(|a| json!({"kind": EntityKind::System.code(), "id": a})),
                    "revision": rev,
                    "revision_blank_reason": rev_blank,
                    "control": control(account),
                    "commands": self.command_rows(&[PAUSE_NEW_RISK, KILL_ACTIVATE, KILL_RELEASE, REQUEST_RECONCILE], Some(market), &now),
                    "gaps": [{
                        "field": "resume_new_risk",
                        "reason": "러너 명령 어휘(HumanCommandKind)에 일시정지 해제가 없음 — 재개 경로는 백엔드 공백",
                    }],
                })
            })
            .collect();
        let (rev, rev_blank) = revision(Some(pipe));
        scopes.push(json!({
            "scope": "PLATFORM",
            "market": null,
            "account_id": pipe,
            "target": {"kind": EntityKind::System.code(), "id": pipe},
            "revision": rev,
            "revision_blank_reason": rev_blank,
            "control": null,
            "commands": self.command_rows(&[DRAIN, STOP], None, &now),
            "gaps": [],
        }));
        let db = config.human_db();
        let reasons = config.reasons();
        let journal = read_asked(&reasons);
        let reason_log = match &journal {
            Ok(journal) if journal.defects.is_empty() => json!({
                "status": if reasons.is_file() { "OK" } else { "MISSING" },
                "blank_reason": (!reasons.is_file()).then_some("사유 기록 없음 — 아직 데스크에서 보낸 명령이 없음"),
                "defects": [],
            }),
            Ok(journal) => json!({
                "status": "DEFECTS",
                "blank_reason": format!("사유 기록 {}줄을 읽지 못함 — 그 명령의 사유는 비어 보인다", journal.defects.len()),
                "defects": journal.defects_json(),
            }),
            Err(error) => json!({
                "status": "UNREADABLE",
                "blank_reason": format!("사유 기록을 읽지 못함 — {error} · 이 동안 명령을 받지 않음"),
                "defects": [],
            }),
        };
        let (recent, recent_blank) = match read_recent(&db, HISTORY) {
            Ok(records) => {
                let rows: Vec<Value> = records
                    .iter()
                    .map(|r| {
                        let id = r.command().command_id().as_str();
                        let (asked, blank) = asked_of(&journal, id);
                        receipt_value(id, asked, blank, Some(r), None, false, None)
                    })
                    .collect();
                let blank = rows
                    .is_empty()
                    .then_some("human.sqlite 에 명령 기록 없음".to_string());
                (rows, blank)
            }
            Err(error) => (
                Vec::new(),
                Some(format!("human.sqlite 를 읽지 못함 — {error}")),
            ),
        };
        let data = json!({
            "configured": true,
            "blank_reason": self.off(),
            "csrf_token": self.off().is_none().then(|| self.token.clone()),
            "pipe": {
                "account": pipe,
                "state_dir": config.state_dir.display().to_string(),
            },
            "platform": {
                "supervisor_live": now.supervisor_live,
                "supervisor_blank_reason": now.supervisor_reason,
                "runtime_alive": now.runtime_alive,
                "lifecycle_state": now.lifecycle,
                "runtime_blank_reason": now.runtime_reason,
            },
            "scopes": scopes,
            "recent": recent,
            "recent_blank_reason": recent_blank,
            "reason_log": reason_log,
            "limits": limits(),
        });
        let files = vec![
            SourceFile {
                name: "runtime_db",
                path: now.runtime_db.path.display().to_string(),
                mtime: None,
                status: now.runtime_db.status,
                blank_reason: now.runtime_db.reason.clone(),
            },
            SourceFile {
                name: "human_db",
                path: db.display().to_string(),
                mtime: None,
                status: if db.is_file() {
                    SourceStatus::Ok
                } else {
                    SourceStatus::Missing
                },
                blank_reason: (!db.is_file())
                    .then(|| "human.sqlite 없음 — 아직 한 번도 명령이 기록되지 않음".to_string()),
            },
        ];
        (data, files)
    }
}

fn limits() -> Value {
    json!({
        "ttl_ms": COMMAND_TTL_NS / 1_000_000,
        "rate_max": RATE_MAX,
        "rate_window_ms": RATE_WINDOW.as_millis() as u64,
        "body_max_bytes": BODY_MAX,
        "reason_max_chars": REASON_MAX_CHARS,
        "id_prefix": ID_PREFIX,
    })
}

// ── the asked log (reasons) ─────────────────────────────────────────────────

/// A POST body — and, with `asked_at`, one line of [`REASONS_FILE`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Asked {
    command_id: String,
    kind: String,
    target: Target,
    expected_revision: u64,
    reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asked_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    kind: String,
    id: String,
}

impl Asked {
    /// Same request, ignoring when it was asked.
    fn same(&self, other: &Asked) -> bool {
        self.command_id == other.command_id
            && self.kind == other.kind
            && self.target == other.target
            && self.expected_revision == other.expected_revision
            && self.reason == other.reason
    }
}

/// The reason journal as read: every asked command by id, and the lines that
/// did not parse (reported, never silently dropped).
#[derive(Default)]
struct Journal {
    asked: BTreeMap<String, Asked>,
    /// `(1-based line, why)`.
    defects: Vec<(usize, String)>,
}

impl Journal {
    fn defects_json(&self) -> Vec<Value> {
        self.defects
            .iter()
            .map(|(line, reason)| json!({"line": line, "reason": reason}))
            .collect()
    }
}

/// Reads [`REASONS_FILE`]. A missing file is an empty journal; any other read
/// failure is an error — a journal that cannot be read is not "no reasons".
fn read_asked(path: &Path) -> std::io::Result<Journal> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Journal::default());
        }
        Err(error) => return Err(error),
    };
    let mut journal = Journal::default();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Asked>(line) {
            Ok(asked) => {
                journal.asked.insert(asked.command_id.clone(), asked);
            }
            Err(error) => journal.defects.push((index + 1, error.to_string())),
        }
    }
    Ok(journal)
}

/// Appends one line with a single write (line and newline together), then
/// fsyncs.
fn append_asked(path: &Path, asked: &Asked) -> std::io::Result<()> {
    let mut line = serde_json::to_string(asked).map_err(std::io::Error::other)?;
    line.push('\n');
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())?;
    file.sync_all()
}

// ── receipts ─────────────────────────────────────────────────────────────────

fn ns_text(ns: i64) -> Option<String> {
    rfc3339_micros(ns.div_euclid(1_000))
}

/// The asked line of `id`, or why the receipt has no reason.
fn asked_of<'j>(
    journal: &'j std::io::Result<Journal>,
    id: &str,
) -> (Option<&'j Asked>, Option<String>) {
    match journal {
        Ok(journal) => match journal.asked.get(id) {
            Some(asked) => (Some(asked), None),
            None if journal.defects.is_empty() => (
                None,
                Some("데스크 사유 기록에 없음(데스크 밖에서 보낸 명령)".to_string()),
            ),
            None => (
                None,
                Some(format!(
                    "데스크 사유 기록에 없음 — 읽지 못한 줄 {}개 중 하나일 수 있음",
                    journal.defects.len()
                )),
            ),
        },
        Err(error) => (None, Some(format!("사유 기록을 읽지 못함 — {error}"))),
    }
}

fn receipt_value(
    id: &str,
    asked: Option<&Asked>,
    asked_blank: Option<String>,
    record: Option<&CommandRecord>,
    ledger_blank: Option<String>,
    in_flight: bool,
    door_error: Option<String>,
) -> Value {
    let phase = match (record, in_flight) {
        (Some(record), _) => record.state().code(),
        (None, true) => "SENDING",
        (None, false) => "FAILED",
    };
    // Settled = nothing more will happen without a new action: the door has
    // answered. A row still RECEIVED/DISPATCHED then waits for recovery (the
    // next stock-human run finishes it), which the page shows as such.
    let settled = !in_flight;
    let ledger = record.map(|record| {
        let intake = match record.intake() {
            CommandOutcome::Accepted(_) => "ACCEPTED",
            CommandOutcome::AcceptedStale { .. } => "ACCEPTED_STALE",
            CommandOutcome::Rejected(_) => "REJECTED",
        };
        json!({
            "state": record.state().code(),
            "intake": intake,
            "received_at": ns_text(record.received_at_ns()),
            "applied_at": record.applied_at_ns().and_then(ns_text),
            "expires_at": ns_text(record.command().expires_at_ns()),
            "rejection": record.rejection().map(|r| json!({"reason": r.reason().code(), "detail": r.detail()})),
            "stale_observed": record.stale_observed().iter().map(|s| json!({
                "stage": s.stage().code(),
                "expected_revision": s.expected_revision(),
                "current_revision": s.current_revision(),
                "at": ns_text(s.at_ns()),
            })).collect::<Vec<_>>(),
        })
    });
    let command = record.map(CommandRecord::command);
    let kind = command
        .map(|c| c.kind().code().to_string())
        .or_else(|| asked.map(|a| a.kind.clone()));
    let target = command
        .map(|c| json!({"kind": c.target().kind().code(), "id": c.target().id().as_str()}))
        .or_else(|| asked.map(|a| json!({"kind": a.target.kind, "id": a.target.id})));
    let expected = command
        .map(|c| c.expected_revision())
        .or_else(|| asked.map(|a| a.expected_revision));
    let failure = match (phase, &door_error) {
        ("FAILED", None) => Some("원장에 기록 없음 — 전달 전에 끝남(표면 재시작 등)".to_string()),
        _ => None,
    };
    json!({
        "command_id": id,
        "kind": kind,
        "target": target,
        "expected_revision": expected,
        "reason": asked.map(|a| a.reason.clone()),
        "reason_blank_reason": asked_blank,
        "asked_at": asked.and_then(|a| a.asked_at.clone()),
        "phase": phase,
        "in_flight": in_flight,
        "settled": settled,
        "ledger": ledger,
        "ledger_blank_reason": ledger_blank.or_else(|| record.is_none().then(|| "원장(human.sqlite)에 아직 행이 없음".to_string())),
        "door_error": door_error.or(failure),
    })
}

impl Gate {
    /// The receipt of `id`, or `None` when this server never saw it and the
    /// ledger has no such row.
    fn receipt(&self, id: &str) -> Option<Value> {
        let setup = self.setup.as_ref()?;
        // The door's side first: the door writes the ledger before it answers,
        // and its answer and the end of "in flight" land under one lock — so a
        // snapshot taken before the ledger read can never pair "not in flight"
        // with a ledger that has not been written yet.
        let (in_flight, door_error, answered) = {
            let inner = self.inner();
            (
                inner.in_flight.as_deref() == Some(id),
                inner.failed.get(id).cloned(),
                inner.answered.get(id).cloned(),
            )
        };
        let journal = read_asked(&setup.config.reasons());
        let (asked, asked_blank) = asked_of(&journal, id);
        let ledger = CommandId::new(id)
            .ok()
            .map(|cid| read_record(&setup.config.human_db(), &cid));
        let (record, ledger_blank) = match ledger {
            Some(Ok(Some(record))) => (Some(record), None),
            Some(Ok(None)) => (answered, None),
            Some(Err(error)) => (
                answered,
                Some(format!("human.sqlite 를 읽지 못함 — {error}")),
            ),
            None => (None, None),
        };
        if asked.is_none() && record.is_none() && !in_flight && door_error.is_none() {
            return None;
        }
        Some(receipt_value(
            id,
            asked,
            asked_blank,
            record.as_ref(),
            ledger_blank,
            in_flight,
            door_error,
        ))
    }
}

// ── the POST ─────────────────────────────────────────────────────────────────

/// A refused request: status, error code, message.
struct Refused(StatusCode, &'static str, String);

impl Refused {
    fn response(self) -> Response {
        json_error(self.0, self.1, &self.2)
    }
}

fn unprocessable(code: &'static str, message: impl Into<String>) -> Refused {
    Refused(StatusCode::UNPROCESSABLE_ENTITY, code, message.into())
}

/// Origin, content type, fetch site and token — before the body is read.
fn check_headers(gate: &Gate, headers: &HeaderMap) -> Result<(), Refused> {
    let forbidden = |code, message: &str| Refused(StatusCode::FORBIDDEN, code, message.to_string());
    let host = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| forbidden("HOST_NOT_LOOPBACK", "Host 없음"))?;
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            forbidden(
                "ORIGIN_REFUSED",
                "명령은 이 서버가 준 페이지에서만(Origin 없음)",
            )
        })?;
    if origin != format!("http://{host}") {
        return Err(forbidden(
            "ORIGIN_REFUSED",
            "명령은 이 서버가 준 페이지에서만(Origin 이 이 서버와 다름)",
        ));
    }
    if let Some(site) = headers.get("sec-fetch-site")
        && site.as_bytes() != b"same-origin"
    {
        return Err(forbidden(
            "ORIGIN_REFUSED",
            "같은 출처 요청만(Sec-Fetch-Site)",
        ));
    }
    let json_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"));
    if !json_type {
        return Err(Refused(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "CONTENT_TYPE_REFUSED",
            "Content-Type 은 application/json 만".to_string(),
        ));
    }
    let token_ok = headers
        .get(TOKEN_HEADER)
        .is_some_and(|v| same_bytes(v.as_bytes(), gate.token.as_bytes()));
    if !token_ok {
        return Err(forbidden(
            "TOKEN_REFUSED",
            "데스크 토큰이 없거나 다름 — GET /api/v1/commands 로 새로 받는다",
        ));
    }
    Ok(())
}

fn check_body(bytes: &[u8], pipe: &str) -> Result<(Asked, HumanCommandKind), Refused> {
    let mut asked: Asked = serde_json::from_slice(bytes).map_err(|error| {
        unprocessable("INVALID_BODY", format!("본문이 명령 계약과 다름 — {error}"))
    })?;
    if asked.asked_at.is_some() {
        return Err(unprocessable("INVALID_BODY", "asked_at 은 서버가 적는다"));
    }
    let id = asked.command_id.as_str();
    let id_ok = id.starts_with(ID_PREFIX)
        && (ID_PREFIX.len() + 8..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !id_ok {
        return Err(unprocessable(
            "INVALID_COMMAND_ID",
            format!(
                "command_id 는 `{ID_PREFIX}` 로 시작하는 영숫자·-·_ {}–64자",
                ID_PREFIX.len() + 8
            ),
        ));
    }
    let kind = HumanCommandKind::from_code(&asked.kind)
        .ok()
        .filter(|kind| OFFERED.contains(kind))
        .ok_or_else(|| {
            unprocessable(
                "KIND_NOT_OFFERED",
                format!(
                    "데스크가 보내는 명령은 {} 뿐",
                    OFFERED.map(HumanCommandKind::code).join(", ")
                ),
            )
        })?;
    if asked.target.kind != EntityKind::System.code() || asked.target.id != pipe {
        return Err(unprocessable(
            "TARGET_REFUSED",
            format!("대상은 러너 명령 통로 계좌 SYSTEM:{pipe} 뿐"),
        ));
    }
    let reason = asked.reason.trim();
    if reason.is_empty()
        || reason.chars().count() > REASON_MAX_CHARS
        || reason.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(unprocessable(
            "REASON_REQUIRED",
            format!("사유는 필수 — 공백이 아닌 {REASON_MAX_CHARS}자 이하(제어 문자 없음)"),
        ));
    }
    // From here on the reason is the trimmed one: the journal stores it and
    // every idempotency comparison uses it.
    asked.reason = reason.to_string();
    Ok((asked, kind))
}

/// What the gate decided for one POST.
enum Accepted {
    /// Already asked (or in flight): answer its receipt, send nothing.
    Known,
    /// New: the receipt after this submission is handed to the door.
    Send(Box<HumanSubmission>),
}

impl Gate {
    fn rate(&self) -> Result<(), Refused> {
        let mut inner = self.inner();
        let now = Instant::now();
        while inner
            .posts
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            inner.posts.pop_front();
        }
        if inner.posts.len() >= RATE_MAX {
            return Err(Refused(
                StatusCode::TOO_MANY_REQUESTS,
                "RATE_LIMITED",
                format!("{}초에 {RATE_MAX}번까지", RATE_WINDOW.as_secs()),
            ));
        }
        inner.posts.push_back(now);
        Ok(())
    }

    /// Blocking: idempotency, the runtime's current allowance, the reason on
    /// disk, then the submission to hand on.
    fn accept(&self, asked: Asked, kind: HumanCommandKind) -> Result<Accepted, Refused> {
        let Some(setup) = &self.setup else {
            return Err(Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "COMMANDS_NOT_CONFIGURED",
                NOT_CONFIGURED.to_string(),
            ));
        };
        let config = &setup.config;
        let id = CommandId::new(asked.command_id.clone())
            .map_err(|error| unprocessable("INVALID_COMMAND_ID", error.to_string()))?;
        // The inner lock is held from the idempotency check to the in-flight
        // mark, so two POSTs of one id cannot both reach the door.
        let mut inner = self.inner();
        // A journal that cannot be read is not an empty one: idempotency and
        // the reason-before-action rule both depend on it.
        let mut journal = read_asked(&config.reasons()).map_err(|error| {
            Refused(
                StatusCode::SERVICE_UNAVAILABLE,
                "REASONS_UNREADABLE",
                format!("사유 기록을 읽지 못해 받지 않음 — {error}"),
            )
        })?;
        if inner.in_flight.as_deref() == Some(id.as_str()) {
            let known = journal.asked.remove(id.as_str());
            return match known {
                Some(known) if known.same(&asked) => Ok(Accepted::Known),
                _ => Err(Refused(
                    StatusCode::CONFLICT,
                    "COMMAND_ID_CONFLICT",
                    "같은 id 의 다른 명령이 처리 중".to_string(),
                )),
            };
        }
        if let Some(known) = journal.asked.remove(id.as_str()) {
            return if known.same(&asked) {
                Ok(Accepted::Known)
            } else {
                Err(Refused(
                    StatusCode::CONFLICT,
                    "COMMAND_ID_CONFLICT",
                    "이미 다른 내용으로 보낸 id — 새 명령은 새 id 로".to_string(),
                ))
            };
        }
        match read_record(&config.human_db(), &id) {
            Ok(None) => {}
            Ok(Some(_)) => {
                return Err(Refused(
                    StatusCode::CONFLICT,
                    "COMMAND_ID_CONFLICT",
                    "원장에 이미 있는 id — 새 명령은 새 id 로".to_string(),
                ));
            }
            Err(error) => {
                return Err(Refused(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "LEDGER_UNREADABLE",
                    format!("human.sqlite 를 읽지 못함 — {error}"),
                ));
            }
        }
        if let Some(other) = &inner.in_flight {
            return Err(Refused(
                StatusCode::CONFLICT,
                "BUSY",
                format!("다른 명령({other})이 처리 중 — 끝난 뒤 다시"),
            ));
        }
        let now_ns = now_us().saturating_mul(1_000);
        let mut now = read_now(config, now_ns);
        self.remember_accounts(&mut now);
        let market = match kind {
            DRAIN | STOP => None,
            _ => Some(
                now.accounts
                    .iter()
                    .find(|(_, account)| *account == config.account)
                    .map(|(market, _)| market.clone())
                    .ok_or_else(|| {
                        let message = match &now.db_reason {
                            Some(reason) => format!(
                                "러너 명령 통로 계좌 {} 의 시장을 모름 — 러너 DB 를 읽지 못했고({reason}) 이 표면이 아직 한 번도 읽지 못함",
                                config.account
                            ),
                            None => format!(
                                "러너 명령 통로 계좌 {} 가 어느 시장 Shadow 계좌도 아님 — 킬·일시정지·대사는 시장 계좌에만",
                                config.account
                            ),
                        };
                        Refused(StatusCode::CONFLICT, "NOT_ALLOWED", message)
                    })?,
            ),
        };
        if let Some(block) = self.block(kind, market.as_deref(), &now) {
            let status = match block {
                Block::NotRunning(_) => StatusCode::SERVICE_UNAVAILABLE,
                Block::NotAllowed(_) => StatusCode::CONFLICT,
            };
            return Err(Refused(status, block.code(), block.reason().to_string()));
        }
        let principal = setup
            .principal
            .as_ref()
            .map_err(|off| Refused(StatusCode::CONFLICT, "NOT_ALLOWED", off.clone()))?;
        let field =
            |error: stock_surface::SurfaceError| unprocessable("INVALID_BODY", error.to_string());
        let command = HumanCommand::new(
            id.clone(),
            ActorId::new(principal.as_str()).map_err(field)?,
            kind,
            EntityRef::new(
                EntityKind::System,
                EntityId::new(config.account.as_str()).map_err(field)?,
            )
            .map_err(field)?,
            asked.expected_revision,
            now_ns,
            now_ns.saturating_add(COMMAND_TTL_NS),
            HumanPayload::empty(),
        )
        .map_err(field)?;
        let submission = HumanSubmission {
            account: AccountId::new(config.account.as_str()).map_err(field)?,
            command,
            approval: RiskApproval::none(),
        };
        let line = Asked {
            reason: asked.reason.trim().to_string(),
            asked_at: rfc3339_micros(now_ns / 1_000),
            ..asked
        };
        append_asked(&config.reasons(), &line).map_err(|error| {
            Refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                "REASON_NOT_RECORDED",
                format!("사유를 기록하지 못해 보내지 않음 — {error}"),
            )
        })?;
        inner.in_flight = Some(id.as_str().to_string());
        Ok(Accepted::Send(Box::new(submission)))
    }

    /// Blocking: hands `submission` to the door and records the answer.
    fn send(&self, submission: &HumanSubmission) {
        let Some(setup) = &self.setup else {
            return;
        };
        let id = submission.command.command_id().as_str().to_string();
        let result = setup.door.submit(submission);
        let mut inner = self.inner();
        inner.in_flight = None;
        match result {
            Ok(record) => {
                inner.answered.insert(id, record);
                while inner.answered.len() > KEPT {
                    inner.answered.pop_first();
                }
            }
            Err(error) => {
                inner.failed.insert(id, error);
                while inner.failed.len() > KEPT {
                    inner.failed.pop_first();
                }
            }
        }
    }
}

// ── routes ───────────────────────────────────────────────────────────────────

/// The three routes, merged into the router by `server::router`.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/commands", get(availability).post(post_command))
        .route("/api/v1/commands/receipt", get(receipt))
}

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn envelope(schema: &'static str, data: &Value, files: &[SourceFile]) -> Published {
    Published::build_kind(
        SOURCE_KIND,
        schema,
        data,
        files,
        now_us(),
        String::new(),
        Effort::Dynamic,
    )
}

async fn availability(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let gate = Arc::clone(&state.commands);
    let built = tokio::task::spawn_blocking(move || {
        let (data, files) = gate.availability(now_us().saturating_mul(1_000));
        envelope(MODEL, &data, &files)
    })
    .await;
    match built {
        Ok(published) => no_store(respond(&published, &headers)),
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "COMMAND_TASK_FAILED",
            "command availability task failed",
        ),
    }
}

type QueryPairs = Result<Query<Vec<(String, String)>>, QueryRejection>;

async fn receipt(State(state): State<AppState>, headers: HeaderMap, query: QueryPairs) -> Response {
    let Ok(Query(pairs)) = query else {
        return json_error(
            StatusCode::BAD_REQUEST,
            "INVALID_QUERY",
            "query is not form-encoded",
        );
    };
    let Some(id) = pairs
        .iter()
        .rev()
        .find(|(k, _)| k == "id")
        .map(|(_, v)| v.clone())
    else {
        return json_error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "INVALID_ID",
            "id is required",
        );
    };
    answer_receipt(Arc::clone(&state.commands), id, StatusCode::OK, &headers).await
}

async fn answer_receipt(
    gate: Arc<Gate>,
    id: String,
    status: StatusCode,
    headers: &HeaderMap,
) -> Response {
    let built = tokio::task::spawn_blocking(move || {
        gate.receipt(&id)
            .map(|data| envelope(RECEIPT_MODEL, &data, &[]))
    })
    .await;
    match built {
        Ok(Some(published)) => {
            let mut response = no_store(respond(&published, headers));
            if response.status() == StatusCode::OK {
                *response.status_mut() = status;
            }
            response
        }
        Ok(None) => json_error(StatusCode::NOT_FOUND, "NOT_FOUND", "no such command"),
        Err(_) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "COMMAND_TASK_FAILED",
            "command receipt task failed",
        ),
    }
}

async fn post_command(State(state): State<AppState>, request: Request) -> Response {
    let gate = Arc::clone(&state.commands);
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let (parts, body) = request.into_parts();
    let headers = parts.headers;
    if let Err(refused) = check_headers(&gate, &headers) {
        return refused.response();
    }
    let Some(pipe) = gate.setup.as_ref().map(|s| s.config.account.clone()) else {
        return Refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "COMMANDS_NOT_CONFIGURED",
            NOT_CONFIGURED.to_string(),
        )
        .response();
    };
    // The token keeps other origins out; this keeps other local users' processes
    // out — any of them could read the token with a plain GET.
    let checking = Arc::clone(&gate);
    let peer_ok = match peer {
        None => Err(Refused(
            StatusCode::FORBIDDEN,
            "PEER_REFUSED",
            "접속 주소를 모름 — 접속 프로세스를 확인할 수 없어 거절".to_string(),
        )),
        Some(peer) => tokio::task::spawn_blocking(move || checking.check_peer(peer))
            .await
            .unwrap_or_else(|_| {
                Err(Refused(
                    StatusCode::FORBIDDEN,
                    "PEER_REFUSED",
                    "접속 프로세스 확인 작업 실패 — 거절".to_string(),
                ))
            }),
    };
    if let Err(refused) = peer_ok {
        return refused.response();
    }
    if let Err(refused) = gate.rate() {
        let mut response = refused.response();
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from_static("60"));
        return response;
    }
    let Ok(bytes) = axum::body::to_bytes(body, BODY_MAX).await else {
        return Refused(
            StatusCode::PAYLOAD_TOO_LARGE,
            "BODY_TOO_LARGE",
            format!("본문은 {BODY_MAX}바이트까지"),
        )
        .response();
    };
    let (asked, kind) = match check_body(&bytes, &pipe) {
        Ok(checked) => checked,
        Err(refused) => return refused.response(),
    };
    let id = asked.command_id.clone();
    let deciding = Arc::clone(&gate);
    let decided = tokio::task::spawn_blocking(move || deciding.accept(asked, kind)).await;
    let status = match decided {
        Ok(Ok(Accepted::Known)) => StatusCode::OK,
        Ok(Ok(Accepted::Send(submission))) => {
            let sending = Arc::clone(&gate);
            // Not awaited: the answer is the receipt; the page follows the
            // ledger's state through `/api/v1/commands/receipt`.
            tokio::task::spawn_blocking(move || sending.send(&submission));
            StatusCode::ACCEPTED
        }
        Ok(Err(refused)) => return refused.response(),
        Err(_) => {
            return json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "COMMAND_TASK_FAILED",
                "command task failed",
            );
        }
    };
    answer_receipt(gate, id, status, &headers).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stockctl_flag_is_taken_once() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let (found, rest) =
            take_stockctl_flag(args(&["--repo-root", "r", "--stockctl-config", "s.toml"])).unwrap();
        assert_eq!(found, Some(PathBuf::from("s.toml")));
        assert_eq!(rest, args(&["--repo-root", "r"]));
        assert!(take_stockctl_flag(args(&["--stockctl-config"])).is_err());
        assert!(
            take_stockctl_flag(args(&["--stockctl-config", "a", "--stockctl-config", "b"]))
                .is_err()
        );
    }

    #[test]
    fn only_brakes_are_offered() {
        for kind in OFFERED {
            assert!(kind.fail_safe_when_stale(), "{kind}");
        }
        assert!(!OFFERED.contains(&KILL_RELEASE));
    }
}
