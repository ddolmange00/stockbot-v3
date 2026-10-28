//! plan/UI.md §22 — the operator-command routes of `stock-surface serve`
//! (`GET|POST /api/v1/commands`, `GET /api/v1/commands/receipt`).
//!
//! The state directory is a real runtime's: `HostService` (ServiceKind::Runtime)
//! owns `runtime.sqlite`, both paper (모의투자) accounts are opened through
//! `initialize_execution_account`, the supervisor owner record is a real
//! `supervisor::lock::Lock` held by this test process, and the health documents
//! are the real `supervisor::health` types carrying the runtime's own
//! `snapshot()`.
//!
//! The audited path is harnessed in-process: [`HarnessDoor`] runs
//! `stock-human`'s own sequence (src/bin/stock-human.rs — runtime revision read,
//! durable intake in `human.sqlite`, prepare, runtime apply, finish) against
//! `HumanStore` and the runtime's `human_revision` / `apply_human`, as
//! `human_control.rs` does. No pipe and no process: the Windows pipe and the
//! `stock-human` child are `StockHumanDoor`'s, covered by the process goldens.
//!
//! Goldens live in `tests/fixtures/commands/golden/` (the desk's vitest and its
//! FIXTURE mode read them); `STOCK_HOST_UPDATE_GOLDEN=1` rewrites them. Paths
//! become `<state>`, the token `<token>`, instants one fixed instant.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{Value, json};
use stock_domain::market::MarketId;
use stock_domain::numeric::Money;
use stock_domain::sqlite::LeasePolicy;
use stock_execution::AccountKey;
use stock_host::human::{HumanStore, HumanSubmission};
use stock_host::live_on::LiveDeclared;
use stock_host::service::{HostService, Time};
use stock_host::supervisor::health::{self, ChildHealth, ChildMeta, Phase, SupervisorHealth};
use stock_host::supervisor::legacy::LegacyScan;
use stock_host::supervisor::lock::Lock;
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::command::{
    CommandConfig, Gate, HumanDoor, OrderAccount, PeerIdentity, PeerProcess, TailnetOperator,
};
use stock_host::surface_http::runtime::{self, RuntimeConfig, RuntimeRead};
use stock_host::surface_http::{ServeConfig, parse_bind, start_with_commands};
use stock_runtime::human::HumanRequest;
use stock_runtime::lifecycle::{ServiceKind, ServiceState};
use stock_surface::{
    AccountId, ActorAuth, ActorId, AuthMethod, CommandId, CommandRecord, EntityId, EntityKind,
    EntityRef, HumanCommand, HumanCommandKind, HumanPayload, RiskApproval, RiskReducing,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

const PRINCIPAL: &str = "S-1-5-21-TEST-OPERATOR";
const PIPE_ACCOUNT: &str = "KR-PAPER-1";
const US_ACCOUNT: &str = "US-PAPER-1";
const RETIRED_ACCOUNT: &str = "KR-RETIRED-0";
/// A declared live (`[[live]]`, TOSS) KR account the pipe serves.
const LIVE_ACCOUNT: &str = "KR-LIVE-1";
const FIXED_AT: &str = "2026-09-26T00:00:00.000000Z";

fn now_ns() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap()
}

struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "surface-command-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

// ── the harnessed audited path ─────────────────────────────────────────────

/// `stock-human`'s sequence, in-process (see the module doc).
struct HarnessDoor {
    dir: PathBuf,
    runtime: Mutex<HostService>,
    epoch: Instant,
    calls: AtomicUsize,
    /// The runtime's human pipe does not answer.
    pipe_down: AtomicBool,
    /// The next submission dies mid-way (a thread that never answers).
    panic_next: AtomicBool,
}

impl HarnessDoor {
    fn time(&self) -> Time {
        Time {
            monotonic_ns: 1 + i64::try_from(self.epoch.elapsed().as_nanos()).unwrap(),
            unix_ns: now_ns(),
        }
    }

    fn run(&self, submission: &HumanSubmission) -> Result<CommandRecord, String> {
        let e = |error: &dyn std::fmt::Display| error.to_string();
        let mut runtime = self.runtime.lock().unwrap();
        let at = self.time();
        let mut store =
            HumanStore::open(&self.dir, at.unix_ns, LeasePolicy::DEFAULT).map_err(|x| e(&x))?;
        let peer = ActorAuth::new(
            ActorId::new(PRINCIPAL).unwrap(),
            AuthMethod::WindowsSid,
            PRINCIPAL,
            at.unix_ns,
        )
        .unwrap();
        let id = submission.command.command_id().clone();
        let existing = store.request(&id).map_err(|x| e(&x))?;
        let request = match existing.clone() {
            Some(old) => {
                if old.command != submission.command || old.account != submission.account {
                    return Err("command id conflict".into());
                }
                old
            }
            None => {
                let mut request = HumanRequest {
                    account: submission.account.clone(),
                    command: submission.command.clone(),
                    evidence: submission.approval.clone().with_actor_auth(peer.clone()),
                    received_at_ns: at.unix_ns,
                    intake_revision: 0,
                };
                request.intake_revision = runtime
                    .human_revision(&request, self.time())
                    .map_err(|x| e(&x))?;
                request.received_at_ns = self.time().unix_ns;
                request
            }
        };
        let intake_at = if existing.is_some() {
            at.unix_ns
        } else {
            request.received_at_ns
        };
        store
            .receive(request.clone(), &peer, intake_at)
            .map_err(|x| e(&x))?;
        // recover(): Inspect, prepare, Apply, finish — stock-human's own order.
        let record = store.record(&id).map_err(|x| e(&x))?.unwrap();
        if !matches!(record.state().code(), "APPLIED" | "REJECTED") {
            let t = self.time();
            store.renew(t.unix_ns).map_err(|x| e(&x))?;
            let revision = if record.state().code() == "DISPATCHED" {
                0
            } else {
                runtime.human_revision(&request, t).map_err(|x| e(&x))?
            };
            if let Some(dispatched) = store.prepare(&id, t.unix_ns, revision).map_err(|x| e(&x))? {
                let receipt = runtime
                    .apply_human(&dispatched, &peer, self.time())
                    .map_err(|x| e(&x))?;
                store.finish(&receipt).map_err(|x| e(&x))?;
            }
        }
        let record = store.record(&id).map_err(|x| e(&x))?.unwrap();
        store.release().map_err(|x| e(&x))?;
        Ok(record)
    }
}

impl HumanDoor for HarnessDoor {
    fn principal(&self) -> Result<String, String> {
        Ok(PRINCIPAL.to_string())
    }

    fn submit(&self, submission: &HumanSubmission) -> Result<CommandRecord, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.panic_next.swap(false, Ordering::SeqCst) {
            panic!("the forward died before any answer");
        }
        if self.pipe_down.load(Ordering::SeqCst) {
            // stock-human reads the runtime revision over the pipe before the
            // durable intake: an unreachable pipe leaves no ledger row.
            return Err("human runtime pipe unavailable".into());
        }
        self.run(submission)
    }
}

/// The OS answer for the client end of a connection, scripted.
struct FakePeer(Result<&'static str, &'static str>);

impl PeerIdentity for FakePeer {
    fn peer_sid(&self, _peer: SocketAddr, _server: SocketAddr) -> Result<String, String> {
        self.0.map(str::to_string).map_err(str::to_string)
    }
}

/// The Tailscale daemon (LocalSystem, its installed image) as the owner of every client end.
struct TailscaledPeer;

impl PeerIdentity for TailscaledPeer {
    fn peer_sid(&self, _peer: SocketAddr, _server: SocketAddr) -> Result<String, String> {
        Ok("S-1-5-18".into())
    }

    fn peer_process(&self, peer: SocketAddr, server: SocketAddr) -> Result<PeerProcess, String> {
        Ok(PeerProcess {
            sid: self.peer_sid(peer, server)?,
            image: Ok(r"C:\Program Files\Tailscale\tailscaled.exe".into()),
        })
    }
}

/// Shares one door between the gate and the test's assertions.
struct Shared(Arc<HarnessDoor>);

impl HumanDoor for Shared {
    fn principal(&self) -> Result<String, String> {
        self.0.principal()
    }

    fn submit(&self, submission: &HumanSubmission) -> Result<CommandRecord, String> {
        self.0.submit(submission)
    }
}

// ── the fixture ─────────────────────────────────────────────────────────────

struct Fixture {
    temp: Temp,
    door: Arc<HarnessDoor>,
    _lock: Option<Lock>,
    _repo: Temp,
}

impl Fixture {
    fn state(&self) -> &Path {
        &self.temp.0
    }

    fn config(&self) -> CommandConfig {
        CommandConfig {
            state_dir: self.state().to_path_buf(),
            namespace: "stockbot-test".into(),
            runtime_sid: PRINCIPAL.into(),
            operator_sid: PRINCIPAL.into(),
            accounts: vec![PIPE_ACCOUNT.into(), US_ACCOUNT.into()],
            order_accounts_blank_reason: None,
            order_accounts: [(PIPE_ACCOUNT, "KR"), (US_ACCOUNT, "US")]
                .into_iter()
                .map(|(account, market)| OrderAccount {
                    lane: "PAPER",
                    venue: "KIS_PAPER",
                    market: market.into(),
                    account_id: account.into(),
                    live_terms: None,
                })
                .collect(),
            human_exe: PathBuf::from("stock-human.exe"),
        }
    }

    fn runtime_db(&self) -> Connection {
        Connection::open(self.state().join("runtime.sqlite")).unwrap()
    }

    /// The supervisor documents `stockctl` publishes, from the real types and
    /// the runtime's own snapshot, observed now.
    fn publish_health(&self, runtime_running: bool) {
        let dir = self.state().to_path_buf();
        let observed = now_ns();
        let supervisor = SupervisorHealth {
            pid: std::process::id(),
            start_time_ns: observed - 3_600_000_000_000,
            started_at_ns: observed - 3_600_000_000_000,
            observed_at_ns: observed,
            phase: Phase::Serving,
            state_dir: dir.clone(),
            health_stale_after_ms: 600_000,
            legacy_daemon_detected: false,
            legacy_autostart_detected: false,
            legacy_scan_incomplete: false,
            legacy: LegacyScan::default(),
            services: vec!["STOCK_RUNTIME".into()],
            fault: None,
            orphan_count: Some(0),
            orphans: Vec::new(),
            degraded_children: Some(Vec::new()),
        };
        health::publish(
            &dir,
            "stockctl.json",
            &serde_json::to_vec(&supervisor).unwrap(),
        )
        .unwrap();
        let snapshot = serde_json::to_value(self.door.runtime.lock().unwrap().snapshot()).unwrap();
        let child = ChildHealth {
            service: "STOCK_RUNTIME".into(),
            supervisor: ChildMeta {
                supervisor_pid: std::process::id(),
                pid: Some(4101),
                start_time_ns: Some(observed - 3_600_000_000_000),
                started_at_ns: Some(observed - 3_600_000_000_000),
                last_snapshot_ns: Some(observed - 1_000_000_000),
                observed_at_ns: observed,
                running: runtime_running,
                restarts: 0,
                restarts_total: Some(0),
                health_stale: false,
                drain_observed: false,
                unrecognised_output: 0,
                exit_code: if runtime_running { None } else { Some(3) },
                fault: None,
                adopted: None,
            },
            snapshot: Some(snapshot),
        };
        health::publish(
            &dir,
            "stock-runtime.json",
            &serde_json::to_vec(&child).unwrap(),
        )
        .unwrap();
    }
}

/// A runtime over a fresh state directory with the KR and US paper accounts
/// open. `supervised` = a live supervisor owner record and a running runtime
/// in the published health.
fn fixture(tag: &str, supervised: bool) -> Fixture {
    let temp = Temp::new(tag);
    let epoch = Instant::now();
    let time = Time {
        monotonic_ns: 1,
        unix_ns: now_ns(),
    };
    let mut runtime = HostService::open(
        &temp.0,
        ServiceKind::Runtime,
        "surface-command-test",
        time,
        LeasePolicy::DEFAULT,
        10_000,
    )
    .unwrap();
    for (account, market, opening) in [
        (PIPE_ACCOUNT, MarketId::Kr, 20_000_000),
        (US_ACCOUNT, MarketId::Us, 15_000),
    ] {
        runtime
            .initialize_execution_account(
                &AccountKey::new(account, market).unwrap(),
                Money::new(opening, 0).unwrap(),
                Time {
                    monotonic_ns: 2,
                    unix_ns: now_ns(),
                },
            )
            .unwrap();
    }
    let door = Arc::new(HarnessDoor {
        dir: temp.0.clone(),
        runtime: Mutex::new(runtime),
        epoch,
        calls: AtomicUsize::new(0),
        pipe_down: AtomicBool::new(false),
        panic_next: AtomicBool::new(false),
    });
    let lock = supervised.then(|| Lock::acquire(&temp.0, now_ns()).unwrap().0);
    let fx = Fixture {
        temp,
        door,
        _lock: lock,
        _repo: Temp::new(&format!("{tag}-repo")),
    };
    fx.publish_health(supervised);
    fx
}

async fn serve(fx: &Fixture) -> stock_host::surface_http::Running {
    serve_as(fx, Ok(PRINCIPAL)).await
}

/// The server, with the OS naming `peer` as the owner of every client end.
async fn serve_as(
    fx: &Fixture,
    peer: Result<&'static str, &'static str>,
) -> stock_host::surface_http::Running {
    serve_with(fx, fx.config(), peer).await
}

/// The server over `config`.
async fn serve_with(
    fx: &Fixture,
    config: CommandConfig,
    peer: Result<&'static str, &'static str>,
) -> stock_host::surface_http::Running {
    let gate = Gate::new(
        config,
        Arc::new(Shared(Arc::clone(&fx.door))),
        Arc::new(FakePeer(peer)),
    );
    start_with_commands(
        ServeConfig {
            bind: parse_bind("127.0.0.1:0").unwrap(),
            repo_root: fx._repo.0.clone(),
            assets: fx._repo.0.join("dist"),
            poll: Duration::from_millis(500),
            runtime: runtime_over(fx),
        },
        gate,
    )
    .await
    .unwrap()
}

/// The runner adapter over the fixture's state directory: the desk's tick reads the controls
/// the command surface serves (FIX-1025 E17).
fn runtime_over(fx: &Fixture) -> RuntimeConfig {
    RuntimeConfig {
        state_dirs: vec![fx.state().to_path_buf()],
        shadow_configs: Vec::new(),
    }
}

// ── HTTP ─────────────────────────────────────────────────────────────────────

struct Reply {
    status: u16,
    body: Vec<u8>,
}

impl Reply {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|error| {
            panic!(
                "not JSON ({error}): {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn code(&self) -> String {
        self.json()["error_code"].as_str().unwrap_or("").to_string()
    }
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let end = data.windows(2).position(|w| w == b"\r\n").unwrap();
        let size = std::str::from_utf8(&data[..end]).unwrap();
        let size = usize::from_str_radix(size.split(';').next().unwrap().trim(), 16).unwrap();
        data = &data[end + 2..];
        if size == 0 {
            return out;
        }
        out.extend_from_slice(&data[..size]);
        data = &data[size + 2..];
    }
}

async fn http(
    addr: SocketAddr,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> Reply {
    // A `Host` among `headers` replaces the loopback one (a request `tailscale serve` hands on).
    let host = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map_or_else(|| addr.to_string(), |(_, value)| (*value).to_string());
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("host") {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    request.push_str("\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        body = dechunk(&body);
    }
    Reply { status, body }
}

/// The command surface as read after this call: its controls are the desk tick's read
/// (`generated_at`, FIX-1025 E17), so a read from before the call — before what the test just
/// wrote — is asked again until a tick after it (the poll is 500 ms).
async fn availability(addr: SocketAddr) -> Value {
    let asked_us = now_ns() / 1_000;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let reply = http(addr, "GET", "/api/v1/commands", &[], b"").await;
        assert_eq!(
            reply.status,
            200,
            "{}",
            String::from_utf8_lossy(&reply.body)
        );
        let envelope = reply.json();
        assert_eq!(envelope["schema"], "ui.human_command.v1");
        assert_eq!(envelope["source"]["kind"], "RUNTIME");
        let read_us = chrono::DateTime::parse_from_rfc3339(
            envelope["generated_at"].as_str().unwrap(),
        )
        .unwrap()
        .timestamp_micros();
        if read_us >= asked_us {
            return envelope;
        }
        assert!(
            Instant::now() < deadline,
            "no tick read after the call: {envelope}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn token(envelope: &Value) -> String {
    envelope["data"]["csrf_token"].as_str().unwrap().to_string()
}

/// A POST as the desk page sends it.
async fn post(addr: SocketAddr, token: &str, body: &Value) -> Reply {
    let origin = format!("http://{addr}");
    http(
        addr,
        "POST",
        "/api/v1/commands",
        &[
            ("Origin", origin.as_str()),
            ("Content-Type", "application/json"),
            ("X-Desk-Token", token),
            ("Sec-Fetch-Site", "same-origin"),
        ],
        body.to_string().as_bytes(),
    )
    .await
}

fn command(id: &str, kind: &str, revision: u64, reason: &str) -> Value {
    json!({
        "command_id": id,
        "kind": kind,
        "target": {"kind": "SYSTEM", "id": PIPE_ACCOUNT},
        "expected_revision": revision,
        "reason": reason,
    })
}

/// Follows the receipt until the door has answered.
async fn settled(addr: SocketAddr, id: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let reply = http(
            addr,
            "GET",
            &format!("/api/v1/commands/receipt?id={id}"),
            &[],
            b"",
        )
        .await;
        assert_eq!(
            reply.status,
            200,
            "{}",
            String::from_utf8_lossy(&reply.body)
        );
        let envelope = reply.json();
        assert_eq!(envelope["schema"], "ui.human_command_receipt.v1");
        if envelope["data"]["settled"] == true {
            return envelope["data"].clone();
        }
        assert!(Instant::now() < deadline, "command {id} never settled");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ── goldens ─────────────────────────────────────────────────────────────────

fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/commands/golden")
}

/// `<state>` for the temp directory, `<token>` for the token, one fixed
/// instant for every RFC 3339 value: the golden pins shape and facts.
fn normalized(value: &Value, state: &Path) -> Value {
    let text = state.display().to_string();
    let escaped = text.replace('\\', "\\\\");
    let raw = serde_json::to_string(value).unwrap();
    let raw = raw.replace(&escaped, "<state>").replace(&text, "<state>");
    let mut out: Value = serde_json::from_str(&raw).unwrap();
    scrub(&mut out, None);
    out
}

fn scrub(value: &mut Value, key: Option<&str>) {
    match value {
        Value::String(text) => {
            if key == Some("csrf_token") {
                *text = "<token>".into();
            } else if matches!(key, Some("date" | "session"))
                && text.len() == 10
                && text.as_bytes()[4] == b'-'
            {
                // `today.date` (and the `pnl` block's `realized_today.session`) is the wall-clock
                // trading date of the run.
                *text = "<today>".into();
            } else if text.starts_with("<state>") {
                *text = text.replace('\\', "/");
            } else if key.is_some_and(|k| k == "at" || k == "as_of" || k.ends_with("_at"))
                && text.len() >= 20
                && text.as_bytes()[4] == b'-'
                && text.ends_with('Z')
            {
                *text = FIXED_AT.into();
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                scrub(v, Some(k));
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| scrub(item, key)),
        _ => {}
    }
}

fn golden(name: &str, envelope: &Value, state: &Path) {
    let actual = normalized(
        &json!({"data": envelope["data"], "files": envelope["source"]["files"]}),
        state,
    );
    let path = golden_dir().join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, expected, "golden {name} differs");
}

fn ledger_rows(state: &Path) -> i64 {
    let path = state.join("human.sqlite");
    if !path.is_file() {
        return 0;
    }
    Connection::open(path)
        .unwrap()
        .query_row("SELECT count(*) FROM human_commands", [], |r| r.get(0))
        .unwrap()
}

/// The `kind` row of the `index`th order account (0 = KR, 1 = US).
fn command_row<'a>(envelope: &'a Value, index: usize, kind: &str) -> &'a Value {
    envelope["data"]["order_accounts"][index]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == kind)
        .unwrap()
}

/// The `kind` row of the platform scope (the shutdowns).
fn platform_row<'a>(envelope: &'a Value, kind: &str) -> &'a Value {
    assert_eq!(envelope["data"]["scopes"][0]["scope"], "PLATFORM");
    envelope["data"]["scopes"][0]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == kind)
        .unwrap()
}

/// Engages `account`'s kill as the runtime or `stockctl kill` does — the desk
/// sends none (정민님 2026-10-21) — through the same audited sequence, outside
/// the door's call count.
fn engage_kill(fx: &Fixture, id: &str, account: &str, revision: u64) {
    let at = now_ns();
    let command = HumanCommand::new(
        CommandId::new(id).unwrap(),
        ActorId::new(PRINCIPAL).unwrap(),
        HumanCommandKind::RiskReducing(RiskReducing::KillActivate),
        EntityRef::new(EntityKind::System, EntityId::new(account).unwrap()).unwrap(),
        revision,
        at,
        at + 60_000_000_000,
        HumanPayload::empty(),
    )
    .unwrap();
    let record = fx
        .door
        .run(&HumanSubmission {
            account: AccountId::new(account).unwrap(),
            command,
            approval: RiskApproval::none(),
        })
        .unwrap();
    assert_eq!(record.state().code(), "APPLIED");
}

// ── tests ────────────────────────────────────────────────────────────────────

/// What the runtime allows now: each order account carries its 자동매매
/// switch (정민님 2026-10-21) — from the open state it may be paused and
/// reconciled, its kill release is offered only under a kill, and its resume
/// (the switch's ON, which also acknowledges a daily loss hold) whether or not
/// it is paused; the desk sends no kill. Drain/stop need the live supervisor.
/// The token is handed out by the same-origin GET.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_desk_is_told_what_the_runtime_allows_and_why_not() {
    let fx = fixture("ready", true);
    let running = serve(&fx).await;
    let envelope = availability(running.addr).await;
    let data = &envelope["data"];
    assert_eq!(data["configured"], true);
    assert_eq!(token(&envelope).len(), 64);
    assert_eq!(data["platform"]["runtime_alive"], true);
    assert_eq!(data["platform"]["supervisor_live"], true);
    assert_eq!(
        data["scopes"].as_array().unwrap().len(),
        1,
        "the platform only"
    );
    let kr = &data["order_accounts"][0];
    assert_eq!(kr["market"], "KR");
    assert_eq!(kr["lane"], "PAPER");
    assert_eq!(kr["account_id"], PIPE_ACCOUNT);
    assert_eq!(kr["revision"], 0);
    for kind in ["PAUSE_NEW_RISK", "REQUEST_RECONCILE", "RESUME_NEW_RISK"] {
        assert_eq!(command_row(&envelope, 0, kind)["allowed"], true, "{kind}");
    }
    assert_eq!(command_row(&envelope, 0, "KILL_RELEASE")["allowed"], false);
    assert_eq!(
        command_row(&envelope, 0, "KILL_RELEASE")["risk_class"],
        "RISK_INCREASING"
    );
    assert!(
        kr["commands"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["kind"] != "KILL_ACTIVATE"),
        "the desk sends no kill"
    );
    for kind in ["PAUSE_NEW_RISK", "REQUEST_RECONCILE"] {
        assert_eq!(
            command_row(&envelope, 0, kind)["notice"],
            Value::Null,
            "{kind}"
        );
    }
    let us = &data["order_accounts"][1];
    assert_eq!(us["account_id"], US_ACCOUNT);
    assert_eq!(us["revision"], 0);
    assert_eq!(command_row(&envelope, 1, "PAUSE_NEW_RISK")["allowed"], true);
    for kind in ["DRAIN", "STOP"] {
        assert_eq!(platform_row(&envelope, kind)["allowed"], true, "{kind}");
    }
    golden("human_command_ready", &envelope, fx.state());
    running.stop().await.unwrap();
}

/// A POST from anywhere but this server's own page — or without the JSON
/// type, the token, a bounded body, an offered brake, the pipe's target or a
/// reason — is refused before anything is written or forwarded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_foreign_or_malformed_post_never_reaches_the_ledger() {
    let fx = fixture("refuse", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    let good = command("desk-refused-0001", "PAUSE_NEW_RISK", 0, "점검");
    let origin = format!("http://{addr}");
    let send = |headers: Vec<(&'static str, String)>, body: Vec<u8>| async move {
        let pairs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        http(addr, "POST", "/api/v1/commands", &pairs, &body).await
    };
    let base = |origin: &str, kind: &str, token: &str| {
        vec![
            ("Origin", origin.to_string()),
            ("Content-Type", kind.to_string()),
            ("X-Desk-Token", token.to_string()),
        ]
    };
    let body = good.to_string().into_bytes();

    // Origin: another site, another loopback port, none at all, a cross-site fetch.
    for other in ["http://evil.example", "http://127.0.0.1:1", "null"] {
        let reply = send(base(other, "application/json", &token), body.clone()).await;
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (403, "ORIGIN_REFUSED"),
            "{other}"
        );
    }
    let mut no_origin = base(&origin, "application/json", &token);
    no_origin.remove(0);
    let reply = send(no_origin, body.clone()).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (403, "ORIGIN_REFUSED")
    );
    let mut cross_site = base(&origin, "application/json", &token);
    cross_site.push(("Sec-Fetch-Site", "cross-site".into()));
    assert_eq!(send(cross_site, body.clone()).await.status, 403);

    // A form post (no preflight) and a missing or wrong token.
    let reply = send(base(&origin, "text/plain", &token), body.clone()).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (415, "CONTENT_TYPE_REFUSED")
    );
    let mut no_token = base(&origin, "application/json", &token);
    no_token.pop();
    let reply = send(no_token, body.clone()).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (403, "TOKEN_REFUSED")
    );
    let reply = send(base(&origin, "application/json", "0000"), body.clone()).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (403, "TOKEN_REFUSED")
    );

    // Past the headers (each counts toward the rate): body size, shape, id,
    // kind, target, reason.
    let reply = post(addr, &token, &json!({"pad": "x".repeat(5000)})).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (413, "BODY_TOO_LARGE")
    );
    // A brake takes no order fields (§9-6: only the order kinds carry them).
    let mut extra = good.clone();
    extra["payload"] = json!({"qty": "1"});
    assert_eq!(
        post(addr, &token, &extra).await.code(),
        "DESK_PAYLOAD_NOT_ACCEPTED"
    );
    let reply = post(
        addr,
        &token,
        &command("stockctl-drain-1", "DRAIN", 0, "점검"),
    )
    .await;
    assert_eq!(reply.code(), "INVALID_COMMAND_ID");
    // A person's orders go to a declared order account only (a lot's kinds name
    // their lot): an account the deployment does not declare is no target.
    for kind in ["NEW_ENTRY", "ADD", "REDUCE", "EXIT"] {
        let mut body = command("desk-refused-0002", kind, 0, "점검");
        body["target"]["id"] = json!(RETIRED_ACCOUNT);
        let reply = post(addr, &token, &body).await;
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (422, "TARGET_REFUSED"),
            "{kind}"
        );
    }
    // A live account's ON is offered (§9-2), but only to a live account: a
    // paper account is not one.
    let reply = post(
        addr,
        &token,
        &command("desk-refused-0004", "LIVE_ENABLE", 0, "점검"),
    )
    .await;
    assert_eq!((reply.status, reply.code().as_str()), (409, "NOT_ALLOWED"));
    let mut elsewhere = good.clone();
    elsewhere["target"]["id"] = json!("SOMEONE-ELSES-ACCOUNT");
    assert_eq!(
        post(addr, &token, &elsewhere).await.code(),
        "TARGET_REFUSED"
    );
    assert_eq!(
        post(
            addr,
            &token,
            &command("desk-refused-0003", "PAUSE_NEW_RISK", 0, "   ")
        )
        .await
        .code(),
        "REASON_REQUIRED"
    );

    // Ten POSTs a minute: the eleventh is refused whatever it carries.
    let reply = post(addr, &token, &good).await;
    assert_eq!((reply.status, reply.code().as_str()), (429, "RATE_LIMITED"));

    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    assert_eq!(ledger_rows(fx.state()), 0);
    assert!(!fx.state().join("desk_command_reasons.jsonl").exists());
    running.stop().await.unwrap();
}

/// A pause (the switch's OFF) goes through the ledger to the runtime's control
/// row; the same id again answers the first verdict without a second dispatch;
/// the same id with another reason is a conflict; the desk then sees the pause
/// as in effect. The desk sends no kill: `KILL_ACTIVATE` is no offered kind.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pause_is_applied_once_and_the_same_id_answers_the_first_verdict() {
    let fx = fixture("kill", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    // Padded on purpose: the journal keeps the trimmed reason and the resend
    // below is compared with that same trimmed reason.
    let body = command(
        "desk-kill-0000001",
        "PAUSE_NEW_RISK",
        0,
        "  장 급변 — 신규 진입 막기 \n",
    );
    let kill = post(
        addr,
        &token,
        &command("desk-kill-0000000", "KILL_ACTIVATE", 0, "킬"),
    )
    .await;
    assert_eq!(
        (kill.status, kill.code().as_str()),
        (422, "KIND_NOT_OFFERED")
    );

    let first = post(addr, &token, &body).await;
    assert_eq!(
        first.status,
        202,
        "{}",
        String::from_utf8_lossy(&first.body)
    );
    let receipt = settled(addr, "desk-kill-0000001").await;
    assert_eq!(receipt["phase"], "APPLIED");
    assert_eq!(receipt["ledger"]["intake"], "ACCEPTED");
    assert_eq!(receipt["reason"], "장 급변 — 신규 진입 막기");
    let paused: i64 = fx
        .runtime_db()
        .query_row(
            "SELECT paused FROM human_account_control WHERE account_id = ?1",
            [PIPE_ACCOUNT],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(paused, 1);

    let again = post(addr, &token, &body).await;
    assert_eq!(again.status, 200);
    assert_eq!(again.json()["data"]["phase"], "APPLIED");
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1);
    let mut other = body.clone();
    other["reason"] = json!("다른 사유");
    let conflict = post(addr, &token, &other).await;
    assert_eq!(
        (conflict.status, conflict.code().as_str()),
        (409, "COMMAND_ID_CONFLICT")
    );
    assert_eq!(ledger_rows(fx.state()), 1);

    // The runtime's own state now says the pause is on; the switch's ON stays
    // offered.
    fx.publish_health(true);
    let envelope = availability(addr).await;
    assert_eq!(envelope["data"]["order_accounts"][0]["revision"], 1);
    assert_eq!(
        envelope["data"]["order_accounts"][0]["control"]["paused"],
        true
    );
    assert_eq!(
        command_row(&envelope, 0, "PAUSE_NEW_RISK")["allowed"],
        false
    );
    assert_eq!(
        command_row(&envelope, 0, "RESUME_NEW_RISK")["allowed"],
        true
    );
    assert_eq!(
        envelope["data"]["recent"][0]["command_id"],
        "desk-kill-0000001"
    );
    let refused = post(
        addr,
        &token,
        &command("desk-kill-0000002", "PAUSE_NEW_RISK", 1, "다시"),
    )
    .await;
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (409, "NOT_ALLOWED")
    );
    running.stop().await.unwrap();
}

/// IN-0037: a brake names a revision the target has moved past; the ledger
/// lets it through and records the waiver — the receipt carries it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_brake_on_a_moved_revision_passes_and_the_waiver_is_on_the_receipt() {
    let fx = fixture("stale", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    let reply = post(
        addr,
        &token,
        &command(
            "desk-stale-0000001",
            "PAUSE_NEW_RISK",
            7,
            "화면이 낡았어도 멈춘다",
        ),
    )
    .await;
    assert_eq!(reply.status, 202);
    settled(addr, "desk-stale-0000001").await;
    let envelope = http(
        addr,
        "GET",
        "/api/v1/commands/receipt?id=desk-stale-0000001",
        &[],
        b"",
    )
    .await
    .json();
    let data = &envelope["data"];
    assert_eq!(data["phase"], "APPLIED");
    assert_eq!(data["ledger"]["intake"], "ACCEPTED_STALE");
    assert_eq!(data["ledger"]["stale_observed"][0]["expected_revision"], 7);
    assert_eq!(data["ledger"]["stale_observed"][0]["current_revision"], 0);
    golden("human_command_receipt_stale", &envelope, fx.state());
    // A pause on an account with no control rows starts from the open state:
    // the kill stays off (no more UNINITIALIZED_FAIL_CLOSED).
    let engaged: Option<i64> = fx
        .runtime_db()
        .query_row(
            "SELECT engaged FROM kill_switch WHERE account_id = ?1",
            [PIPE_ACCOUNT],
            |r| r.get(0),
        )
        .ok();
    assert_ne!(engaged, Some(1));
    running.stop().await.unwrap();
}

fn control_row(fx: &Fixture) -> (i64, i64, i64) {
    let conn = fx.runtime_db();
    let (revision, paused): (i64, i64) = conn
        .query_row(
            "SELECT revision, paused FROM human_account_control WHERE account_id = ?1",
            [PIPE_ACCOUNT],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let engaged: i64 = conn
        .query_row(
            "SELECT engaged FROM kill_switch WHERE account_id = ?1",
            [PIPE_ACCOUNT],
            |r| r.get(0),
        )
        .unwrap();
    (revision, engaged, paused)
}

/// STRATEGY §8 해제 수동 — the switch's ON on a paper account (정민님
/// 2026-10-21: the desk releases a paper account's kill): after a kill (the
/// runtime's or `stockctl`'s), the desk offers the kill release (not the
/// resume, the kill still being on); a release that names a revision the
/// operator did not see now is refused before anything is written; the
/// release on the current revision goes through with all five §4 axes and
/// keeps the pause; then the resume lifts it. A release with no kill on, or a
/// resume under an engaged kill, is refused; a resume with nothing paused is
/// still offered (it also acknowledges a daily loss hold).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_kill_is_released_and_new_risk_resumed_only_by_current_revision_manual_commands() {
    let fx = fixture("release", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    let early = post(
        addr,
        &token,
        &command("desk-rel-00000000", "KILL_RELEASE", 0, "킬 없음"),
    )
    .await;
    assert_eq!((early.status, early.code().as_str()), (409, "NOT_ALLOWED"));

    engage_kill(&fx, "stockctl-rel-00000001", PIPE_ACCOUNT, 0);
    assert_eq!(control_row(&fx), (1, 1, 1));

    fx.publish_health(true);
    let envelope = availability(addr).await;
    assert_eq!(command_row(&envelope, 0, "KILL_RELEASE")["allowed"], true);
    assert!(
        command_row(&envelope, 0, "KILL_RELEASE")["notice"]
            .as_str()
            .unwrap()
            .contains("일시정지는 남는다")
    );
    golden("human_command_killed", &envelope, fx.state());
    assert_eq!(
        command_row(&envelope, 0, "RESUME_NEW_RISK")["allowed"],
        false
    );
    let resume_under_kill = post(
        addr,
        &token,
        &command("desk-rel-00000002", "RESUME_NEW_RISK", 1, "재개"),
    )
    .await;
    assert_eq!(
        (resume_under_kill.status, resume_under_kill.code().as_str()),
        (409, "NOT_ALLOWED")
    );
    let calls = fx.door.calls.load(Ordering::SeqCst);
    let stale = post(
        addr,
        &token,
        &command("desk-rel-00000003", "KILL_RELEASE", 0, "낡은 화면"),
    )
    .await;
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (409, "STALE_REVISION")
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), calls);

    let release = post(
        addr,
        &token,
        &command("desk-rel-00000004", "KILL_RELEASE", 1, "장 안정 — 킬 해제"),
    )
    .await;
    assert_eq!(
        release.status,
        202,
        "{}",
        String::from_utf8_lossy(&release.body)
    );
    let receipt = settled(addr, "desk-rel-00000004").await;
    assert_eq!(receipt["phase"], "APPLIED", "{receipt}");
    assert_eq!(receipt["ledger"]["intake"], "ACCEPTED");
    // The kill is off and the pause the kill carried stays.
    assert_eq!(control_row(&fx), (2, 0, 1));
    let released = http(
        addr,
        "GET",
        "/api/v1/commands/receipt?id=desk-rel-00000004",
        &[],
        b"",
    )
    .await
    .json();
    golden("human_command_receipt_kill_release", &released, fx.state());

    fx.publish_health(true);
    let envelope = availability(addr).await;
    assert_eq!(command_row(&envelope, 0, "KILL_RELEASE")["allowed"], false);
    assert_eq!(
        command_row(&envelope, 0, "RESUME_NEW_RISK")["allowed"],
        true
    );
    let resume = post(
        addr,
        &token,
        &command("desk-rel-00000005", "RESUME_NEW_RISK", 2, "신규 진입 재개"),
    )
    .await;
    assert_eq!(resume.status, 202);
    assert_eq!(settled(addr, "desk-rel-00000005").await["phase"], "APPLIED");
    assert_eq!(control_row(&fx), (3, 0, 0));
    let resumed = http(
        addr,
        "GET",
        "/api/v1/commands/receipt?id=desk-rel-00000005",
        &[],
        b"",
    )
    .await
    .json();
    golden("human_command_receipt_resume", &resumed, fx.state());

    let again = post(
        addr,
        &token,
        &command("desk-rel-00000006", "KILL_RELEASE", 3, "또"),
    )
    .await;
    assert_eq!((again.status, again.code().as_str()), (409, "NOT_ALLOWED"));
    fx.publish_health(true);
    let envelope = availability(addr).await;
    assert_eq!(
        command_row(&envelope, 0, "RESUME_NEW_RISK")["allowed"],
        true,
        "the ON is offered with nothing paused"
    );
    running.stop().await.unwrap();
}

/// A drain moves the runtime's lifecycle; after it the desk offers neither
/// drain nor stop again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_drain_takes_the_runtime_out_of_service_and_closes_the_platform_buttons() {
    let fx = fixture("drain", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    let reply = post(
        addr,
        &token,
        &command("desk-drain-0000001", "DRAIN", 0, "장 마감 정리"),
    )
    .await;
    assert_eq!(reply.status, 202);
    assert_eq!(
        settled(addr, "desk-drain-0000001").await["phase"],
        "APPLIED"
    );
    assert_eq!(
        fx.door.runtime.lock().unwrap().snapshot().lifecycle_state,
        ServiceState::Draining
    );
    fx.publish_health(true);
    let envelope = availability(addr).await;
    assert_eq!(envelope["data"]["platform"]["lifecycle_state"], "DRAINING");
    for kind in ["DRAIN", "STOP"] {
        assert_eq!(platform_row(&envelope, kind)["allowed"], false, "{kind}");
    }
    running.stop().await.unwrap();
}

/// No supervisor and health saying the runtime is not running. A shutdown is
/// refused NOT_RUNNING (as `stockctl drain|stop` refuses it); a brake is not
/// held back by that reading — it carries the reading as a notice, is
/// forwarded, and the pipe answers truthfully: here it does not answer, the
/// receipt says so, and the ledger has no row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_brake_is_forwarded_whatever_the_health_says_and_a_shutdown_needs_the_supervisor() {
    let fx = fixture("down", false);
    fx.door.pipe_down.store(true, Ordering::SeqCst);
    let running = serve(&fx).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    assert_eq!(envelope["data"]["platform"]["runtime_alive"], false);
    assert_eq!(envelope["data"]["platform"]["supervisor_live"], false);
    let pause = command_row(&envelope, 0, "PAUSE_NEW_RISK");
    assert_eq!(pause["allowed"], true);
    assert!(pause["notice"].as_str().unwrap().contains("표면 판정"));
    // A release adds risk: it is offered only on a runtime confirmed running.
    assert_eq!(
        command_row(&envelope, 0, "RESUME_NEW_RISK")["block"],
        "NOT_RUNNING"
    );
    assert_eq!(platform_row(&envelope, "STOP")["block"], "NOT_RUNNING");
    golden("human_command_not_running", &envelope, fx.state());
    let token = token(&envelope);

    let stop = post(
        addr,
        &token,
        &command("desk-down-00000002", "STOP", 0, "멈춤 확인"),
    )
    .await;
    assert_eq!((stop.status, stop.code().as_str()), (503, "NOT_RUNNING"));
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);

    let pause = post(
        addr,
        &token,
        &command("desk-down-00000001", "PAUSE_NEW_RISK", 0, "멈춤 확인"),
    )
    .await;
    assert_eq!(
        pause.status,
        202,
        "{}",
        String::from_utf8_lossy(&pause.body)
    );
    let receipt = settled(addr, "desk-down-00000001").await;
    assert_eq!(receipt["phase"], "FAILED");
    assert_eq!(receipt["door_error"], "human runtime pipe unavailable");
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1);
    assert_eq!(ledger_rows(fx.state()), 0);
    running.stop().await.unwrap();
}

/// §22 peer rule: the token is readable by any local process, so a POST is
/// taken only when the OS names the operator as the owner of the connection's
/// client end. Another user, or an owner the OS cannot name, is refused before
/// anything is written or forwarded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_post_from_a_process_that_is_not_the_operators_is_refused() {
    let fx = fixture("peer", true);
    let mut refusals = serde_json::Map::new();
    for (name, peer) in [
        ("other_user", Ok("S-1-5-21-SOMEONE-ELSE")),
        ("owner_unknown", Err("접속을 가진 프로세스를 찾지 못함")),
    ] {
        let running = serve_as(&fx, peer).await;
        let addr = running.addr;
        let token = token(&availability(addr).await);
        let reply = post(
            addr,
            &token,
            &command("desk-peer-00000001", "PAUSE_NEW_RISK", 0, "점검"),
        )
        .await;
        assert_eq!(
            (reply.status, reply.code().as_str()),
            (403, "PEER_REFUSED"),
            "{name}"
        );
        refusals.insert(name.into(), reply.json());
        running.stop().await.unwrap();
    }
    let envelope = json!({"data": refusals, "source": {"files": []}});
    golden("human_command_peer_refused", &envelope, fx.state());
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    assert_eq!(ledger_rows(fx.state()), 0);
    assert!(!fx.state().join("desk_command_reasons.jsonl").exists());
}

/// 정민님 2026-10-22: the owner's phone through `tailscale serve` — the daemon (LocalSystem,
/// its installed image) owns the connection and carries the configured tailnet login — sends
/// the desk's commands; the reason line and the receipt say it came through the tailnet. The
/// same daemon without the login (a Funnel request, a tagged node) or with another tailnet
/// user's is refused before anything is written or forwarded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tailnet_operators_phone_through_tailscale_serve_is_taken_and_recorded() {
    const NAME: &str = "desk-host.example.ts.net";
    const HOST: &str = "desk-host.example.ts.net:8445";
    const ORIGIN: &str = "https://desk-host.example.ts.net:8445";
    // The tailnet name the desk is served under (`--allow-host`), once for this test binary.
    let _ = stock_host::surface_http::server::allow_hosts(vec![NAME.into()]);
    // Unsupervised: a brake is forwarded whatever the supervisor says (and this runs off Windows too).
    let fx = fixture("tailnet", false);
    let gate = Gate::new(
        fx.config(),
        Arc::new(Shared(Arc::clone(&fx.door))),
        Arc::new(TailscaledPeer),
    )
    .with_tailnet(Some(
        TailnetOperator::new("owner@example.com", None).unwrap(),
    ));
    let running = start_with_commands(
        ServeConfig {
            bind: parse_bind("127.0.0.1:0").unwrap(),
            repo_root: fx._repo.0.clone(),
            assets: fx._repo.0.join("dist"),
            poll: Duration::from_millis(500),
            runtime: runtime_over(&fx),
        },
        gate,
    )
    .await
    .unwrap();
    let addr = running.addr;
    let token = token(&availability(addr).await);
    let through = async |login: &str, body: Value| {
        let mut headers = vec![
            ("Host", HOST),
            ("Origin", ORIGIN),
            ("Content-Type", "application/json"),
            ("X-Desk-Token", token.as_str()),
            ("Sec-Fetch-Site", "same-origin"),
            // TEST-NET-1: another device, never an address of this machine.
            ("X-Forwarded-For", "192.0.2.10"),
        ];
        if !login.is_empty() {
            headers.push(("Tailscale-User-Login", login));
        }
        http(
            addr,
            "POST",
            "/api/v1/commands",
            &headers,
            body.to_string().as_bytes(),
        )
        .await
    };
    let refused = through("", command("desk-ts-000000001", "PAUSE_NEW_RISK", 0, "폰")).await;
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (403, "PEER_REFUSED")
    );
    let other = through(
        "someone@example.com",
        command("desk-ts-000000001", "PAUSE_NEW_RISK", 0, "폰"),
    )
    .await;
    assert_eq!((other.status, other.code().as_str()), (403, "PEER_REFUSED"));
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    assert!(!fx.state().join("desk_command_reasons.jsonl").exists());

    let sent = through(
        "Owner@Example.com",
        command(
            "desk-ts-000000002",
            "PAUSE_NEW_RISK",
            0,
            "폰에서 신규 진입 막기",
        ),
    )
    .await;
    assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
    let receipt = settled(addr, "desk-ts-000000002").await;
    assert_eq!(receipt["phase"], "APPLIED");
    assert_eq!(receipt["via"], "tailscale:owner@example.com");
    let journal = std::fs::read_to_string(fx.state().join("desk_command_reasons.jsonl")).unwrap();
    assert!(
        journal.contains(r#""via":"tailscale:owner@example.com""#),
        "{journal}"
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1);
    running.stop().await.unwrap();
}

/// §22 reason journal: a line that does not parse is reported on the model,
/// not dropped silently; a journal that cannot be read refuses the POST.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reason_journal_is_reported_and_an_unreadable_one_refuses() {
    let fx = fixture("journal", true);
    let journal = fx.state().join("desk_command_reasons.jsonl");
    std::fs::write(&journal, "{\"command_id\":\"desk-cut\n").unwrap();
    let running = serve(&fx).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let log = &envelope["data"]["reason_log"];
    assert_eq!(log["status"], "DEFECTS");
    assert_eq!(log["defects"][0]["line"], 1);
    let token = token(&envelope);

    std::fs::remove_file(&journal).unwrap();
    std::fs::create_dir(&journal).unwrap();
    let reply = post(
        addr,
        &token,
        &command("desk-journal-0001", "PAUSE_NEW_RISK", 0, "점검"),
    )
    .await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (503, "REASONS_UNREADABLE")
    );
    assert_eq!(
        availability(addr).await["data"]["reason_log"]["status"],
        "UNREADABLE"
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    running.stop().await.unwrap();
}

/// The Windows lookup itself: the owner of a real loopback connection made by
/// this process is this process's user; an endpoint pair with no connection
/// has no owner.
#[cfg(windows)]
#[test]
fn the_os_names_the_user_behind_a_loopback_connection() {
    use stock_host::surface_http::command::tcp_peer_sid;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = listener.local_addr().unwrap();
    let client = std::net::TcpStream::connect(server).unwrap();
    let (_accepted, _) = listener.accept().unwrap();
    let me = stock_ipc::windows::process_user_sid(None).unwrap();
    assert_eq!(
        tcp_peer_sid(client.local_addr().unwrap(), server).unwrap(),
        me
    );
    let nobody: SocketAddr = "127.0.0.1:1".parse().unwrap();
    assert!(tcp_peer_sid(nobody, server).is_err());
}

/// Without `--stockctl-config` the routes still answer: nothing is offered,
/// the reason says how commands are turned on, and a POST is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_command_path_everything_is_off_with_the_reason() {
    let repo = Temp::new("off-repo");
    let running = stock_host::surface_http::start(ServeConfig {
        bind: parse_bind("127.0.0.1:0").unwrap(),
        repo_root: repo.0.clone(),
        assets: repo.0.join("dist"),
        poll: Duration::from_millis(500),
        runtime: Default::default(),
    })
    .await
    .unwrap();
    let envelope = availability(running.addr).await;
    assert_eq!(envelope["data"]["configured"], false);
    assert_eq!(envelope["data"]["csrf_token"], Value::Null);
    assert!(
        envelope["data"]["blank_reason"]
            .as_str()
            .unwrap()
            .contains("--stockctl-config")
    );
    let reply = post(
        running.addr,
        "x",
        &command("desk-off-00000001", "STOP", 0, "x"),
    )
    .await;
    assert_eq!(reply.status, 403);
    running.stop().await.unwrap();
}

// ── audit 2 ────────────────────────────────────────────────────────────────

/// #3: the desk shows the runtime's own reading of the control rows. A pair
/// the runtime cannot read (here: the kill row lost behind an applied
/// receipt) is UNREADABLE — no flags, no revision (never a coerced 0), every
/// account command refused with the reason — on the command model and on the
/// §16 market model alike.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rows_the_runtime_cannot_read_are_shown_unreadable_never_open() {
    let fx = fixture("unreadable", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    engage_kill(&fx, "stockctl-unr-00000001", PIPE_ACCOUNT, 0);
    // One side of the pair goes missing: the runtime's reader refuses it.
    fx.runtime_db()
        .execute(
            "DELETE FROM kill_switch WHERE account_id = ?1",
            [PIPE_ACCOUNT],
        )
        .unwrap();

    let envelope = availability(addr).await;
    let kr = &envelope["data"]["order_accounts"][0];
    assert_eq!(kr["control"]["state"], "UNREADABLE");
    assert_eq!(kr["control"]["kill_engaged"], Value::Null);
    assert_eq!(kr["revision"], Value::Null);
    for kind in ["PAUSE_NEW_RISK", "KILL_RELEASE", "RESUME_NEW_RISK"] {
        let row = command_row(&envelope, 0, kind);
        assert_eq!(row["allowed"], false, "{kind}");
        assert!(
            row["blank_reason"].as_str().unwrap().contains("판독 불가"),
            "{kind}"
        );
    }
    golden("human_command_unreadable", &envelope, fx.state());
    let refused = post(
        addr,
        &token,
        &command("desk-unr-00000002", "KILL_RELEASE", 1, "해제"),
    )
    .await;
    assert_eq!(
        (refused.status, refused.code().as_str()),
        (409, "NOT_ALLOWED")
    );

    // The §16 market model reads the same rows the same way.
    let read = RuntimeRead::poll(
        &RuntimeConfig {
            state_dirs: vec![fx.state().to_path_buf()],
            shadow_configs: Vec::new(),
        },
        now_ns() / 1_000,
    );
    let names = NameIndex::default();
    let auto = runtime::auto(&read, "KR", &names);
    let control = &auto.data["control"];
    assert_eq!(control["state"], "UNREADABLE", "{control}");
    assert_eq!(control["revision"], Value::Null);
    assert_eq!(control["kill"]["engaged"], Value::Null);
    assert_eq!(control["paused"], Value::Null);
    golden(
        "runtime_auto_kr_unreadable",
        &json!({"data": auto.data, "source": {"files": []}}),
        fx.state(),
    );
    running.stop().await.unwrap();
}

/// #4: an account command is addressed to a declared order account only, not
/// any `execution_accounts` row (a retired KR account — a Shadow account's
/// rows — sorts first here); the deployment's files decide: its `paper` and
/// `live` declarations ∩ the pipe's `--human-account`, its retired `accounts`
/// never read.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_account_command_is_addressed_to_a_declared_order_account_only() {
    let fx = fixture("declared", true);
    // A retired KR account the deployment no longer declares; it sorts first,
    // which is exactly the row a "first account of the market" mapping picks.
    fx.door
        .runtime
        .lock()
        .unwrap()
        .initialize_execution_account(
            &AccountKey::new(RETIRED_ACCOUNT, MarketId::Kr).unwrap(),
            Money::new(1_000, 0).unwrap(),
            fx.door.time(),
        )
        .unwrap();
    let running = serve(&fx).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    assert_eq!(
        envelope["data"]["order_accounts"][0]["account_id"],
        PIPE_ACCOUNT
    );
    assert_eq!(
        envelope["data"]["order_accounts"][0]["target"]["id"],
        PIPE_ACCOUNT
    );
    let token = token(&envelope);
    let mut retired = command("desk-dec-00000001", "PAUSE_NEW_RISK", 0, "옛 계좌");
    retired["target"]["id"] = json!(RETIRED_ACCOUNT);
    let reply = post(addr, &token, &retired).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (422, "TARGET_REFUSED")
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);

    // The deployment's own files decide the mapping: shadow_config paper ·
    // live ∩ the pipe's --human-account; the retired accounts list is not read.
    let dir = Temp::new("declared-config");
    let shadow = dir.0.join("shadow_config.json");
    std::fs::write(
        &shadow,
        json!({
            "accounts": [{"market": "KR", "account_id": RETIRED_ACCOUNT}],
            "paper": [
                {"market": "KR", "account_id": PIPE_ACCOUNT},
                {"market": "US", "account_id": US_ACCOUNT},
            ],
        })
        .to_string(),
    )
    .unwrap();
    let stockctl = dir.0.join("stockctl.toml");
    let shadow_text = shadow.display().to_string();
    let args = [
        "--pipe",
        "p",
        "--runtime-sid",
        PRINCIPAL,
        "--execd-sid",
        "S-1-5-80-X",
        "--human-pipe",
        "p",
        "--human-sid",
        PRINCIPAL,
        "--human-account",
        PIPE_ACCOUNT,
        "--human-account",
        RETIRED_ACCOUNT,
        "--shadow-config",
        shadow_text.as_str(),
    ];
    let toml_args: Vec<String> = args.iter().map(|a| format!("'{a}'")).collect();
    std::fs::write(
        &stockctl,
        format!(
            "human_exe = 'stock-human.exe'\nruntime_args = [{}]\n",
            toml_args.join(", ")
        ),
    )
    .unwrap();
    let config = CommandConfig::from_stockctl(fx.state(), &stockctl).unwrap();
    let declared: Vec<(&str, &str, &str)> = config
        .order_accounts
        .iter()
        .map(|o| (o.lane, o.market.as_str(), o.account_id.as_str()))
        .collect();
    assert_eq!(declared, [("PAPER", "KR", PIPE_ACCOUNT)]);
    assert_eq!(config.desk_targets(), vec![PIPE_ACCOUNT.to_string()]);
    assert!(
        config
            .order_accounts_blank_reason
            .as_deref()
            .unwrap()
            .contains(RETIRED_ACCOUNT)
    );
    running.stop().await.unwrap();
}

/// A deployment without Shadow accounts (정민님 2026-10-21): an empty
/// `accounts` list is no error, the order accounts are the declared `paper`
/// then `live` entries the pipe serves, in declaration order, and the desk
/// names exactly them.
#[test]
fn the_order_accounts_are_the_declared_paper_and_live_ones() {
    let dir = Temp::new("paper-config");
    let shadow = dir.0.join("shadow_config.json");
    std::fs::write(
        &shadow,
        json!({
            "accounts": [],
            "paper": [
                {"account_id": PIPE_ACCOUNT, "market": "KR"},
                {"account_id": US_ACCOUNT, "market": "US"},
            ],
            "live": [{"account_id": LIVE_ACCOUNT, "market": "KR"}],
        })
        .to_string(),
    )
    .unwrap();
    let stockctl = dir.0.join("stockctl.toml");
    let shadow_text = shadow.display().to_string();
    let args = [
        "--pipe",
        "p",
        "--runtime-sid",
        PRINCIPAL,
        "--execd-sid",
        "S-1-5-80-X",
        "--human-pipe",
        "p",
        "--human-sid",
        PRINCIPAL,
        "--human-account",
        PIPE_ACCOUNT,
        "--human-account",
        US_ACCOUNT,
        "--human-account",
        LIVE_ACCOUNT,
        "--shadow-config",
        shadow_text.as_str(),
    ];
    let toml_args: Vec<String> = args.iter().map(|a| format!("'{a}'")).collect();
    std::fs::write(
        &stockctl,
        format!(
            "human_exe = 'stock-human.exe'\nruntime_args = [{}]\n",
            toml_args.join(", ")
        ),
    )
    .unwrap();
    let config = CommandConfig::from_stockctl(&dir.0, &stockctl).unwrap();
    let declared: Vec<(&str, &str, &str)> = config
        .order_accounts
        .iter()
        .map(|o| (o.lane, o.venue, o.account_id.as_str()))
        .collect();
    assert_eq!(
        declared,
        [
            ("PAPER", "KIS_PAPER", PIPE_ACCOUNT),
            ("PAPER", "KIS_PAPER", US_ACCOUNT),
            ("LIVE", "TOSS", LIVE_ACCOUNT),
        ]
    );
    assert_eq!(config.order_accounts_blank_reason, None, "{config:?}");
    assert_eq!(
        config.desk_targets(),
        vec![
            PIPE_ACCOUNT.to_string(),
            US_ACCOUNT.to_string(),
            LIVE_ACCOUNT.to_string()
        ],
    );
}

/// 정민님 2026-10-21 (reversing the 10-11 "a paper account's brakes and release
/// are `stockctl`'s only"): the desk's one switch per account works on a
/// paper account — its OFF pauses it, its ON releases the kill the runtime or
/// `stockctl` engaged and resumes — while the kill itself is never the desk's
/// (`KILL_ACTIVATE` is no offered kind).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_desk_switches_a_paper_account_off_and_on_but_never_kills_it() {
    let fx = fixture("paper-target", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    let kill = post(
        addr,
        &token,
        &command("desk-paper-00000001", "KILL_ACTIVATE", 0, "모의 계좌"),
    )
    .await;
    assert_eq!(
        (kill.status, kill.code().as_str()),
        (422, "KIND_NOT_OFFERED")
    );
    let off = post(
        addr,
        &token,
        &command("desk-paper-00000002", "PAUSE_NEW_RISK", 0, "자동매매 OFF"),
    )
    .await;
    assert_eq!(off.status, 202, "{}", String::from_utf8_lossy(&off.body));
    assert_eq!(
        settled(addr, "desk-paper-00000002").await["phase"],
        "APPLIED"
    );
    engage_kill(&fx, "stockctl-paper-00000003", PIPE_ACCOUNT, 1);
    fx.publish_health(true);
    let envelope = availability(addr).await;
    let revision = envelope["data"]["order_accounts"][0]["revision"]
        .as_u64()
        .unwrap();
    let release = post(
        addr,
        &token,
        &command(
            "desk-paper-00000004",
            "KILL_RELEASE",
            revision,
            "자동매매 ON",
        ),
    )
    .await;
    assert_eq!(
        release.status,
        202,
        "{}",
        String::from_utf8_lossy(&release.body)
    );
    assert_eq!(
        settled(addr, "desk-paper-00000004").await["phase"],
        "APPLIED"
    );
    let resume = post(
        addr,
        &token,
        &command(
            "desk-paper-00000005",
            "RESUME_NEW_RISK",
            revision + 1,
            "자동매매 ON",
        ),
    )
    .await;
    assert_eq!(
        resume.status,
        202,
        "{}",
        String::from_utf8_lossy(&resume.body)
    );
    assert_eq!(
        settled(addr, "desk-paper-00000005").await["phase"],
        "APPLIED"
    );
    let (_, engaged, paused) = control_row(&fx);
    assert_eq!((engaged, paused), (0, 0));
    running.stop().await.unwrap();
}

/// #5: the forward belongs to no request. A forward that dies without an
/// answer ends "in flight" (the receipt says so) and the next command is not
/// BUSY; a client that hangs up right after sending leaves nothing stuck.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forward_that_dies_or_a_client_that_hangs_up_leaves_nothing_in_flight() {
    let fx = fixture("inflight", true);
    let running = serve(&fx).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);

    fx.door.panic_next.store(true, Ordering::SeqCst);
    let died = post(
        addr,
        &token,
        &command("desk-inf-00000001", "PAUSE_NEW_RISK", 0, "죽는 전달"),
    )
    .await;
    assert_eq!(died.status, 202);
    let receipt = settled(addr, "desk-inf-00000001").await;
    assert_eq!(receipt["phase"], "FAILED");
    assert!(
        receipt["door_error"]
            .as_str()
            .unwrap()
            .contains("답 없이 끝남")
    );

    // A client that sends a whole command and hangs up at once.
    let origin = format!("http://{addr}");
    let body = command("desk-inf-00000002", "REQUEST_RECONCILE", 0, "끊긴 요청").to_string();
    let request = format!(
        "POST /api/v1/commands HTTP/1.1\r\nHost: {addr}\r\nOrigin: {origin}\r\nContent-Type: application/json\r\nX-Desk-Token: {token}\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    {
        let mut stream = TcpStream::connect(addr).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let reply = http(
            addr,
            "GET",
            "/api/v1/commands/receipt?id=desk-inf-00000002",
            &[],
            b"",
        )
        .await;
        if reply.status == 404 || (reply.status == 200 && reply.json()["data"]["settled"] == true) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the hung-up command never settled"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let next = post(
        addr,
        &token,
        &command("desk-inf-00000003", "PAUSE_NEW_RISK", 0, "다음 명령"),
    )
    .await;
    assert_eq!(next.status, 202, "{}", String::from_utf8_lossy(&next.body));
    assert_eq!(settled(addr, "desk-inf-00000003").await["phase"], "APPLIED");
    running.stop().await.unwrap();
}

/// #8: after a surface restart, a command asked (its reason on disk) but with
/// no ledger row and no answer this process saw is UNKNOWN, not "not sent" —
/// the stock-human child can outlive the surface; an id nobody recorded is
/// answered as unknown too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_a_restart_an_unanswered_command_is_unknown_not_unsent() {
    let fx = fixture("restart", true);
    fx.door.pipe_down.store(true, Ordering::SeqCst);
    let first = serve(&fx).await;
    let token = token(&availability(first.addr).await);
    let reply = post(
        first.addr,
        &token,
        &command("desk-rst-00000001", "PAUSE_NEW_RISK", 0, "재기동 전"),
    )
    .await;
    assert_eq!(reply.status, 202);
    assert_eq!(
        settled(first.addr, "desk-rst-00000001").await["phase"],
        "FAILED"
    );
    first.stop().await.unwrap();

    let second = serve(&fx).await;
    let envelope = http(
        second.addr,
        "GET",
        "/api/v1/commands/receipt?id=desk-rst-00000001",
        &[],
        b"",
    )
    .await
    .json();
    assert_eq!(envelope["data"]["phase"], "UNKNOWN");
    assert_eq!(envelope["data"]["door_error"], Value::Null);
    golden("human_command_receipt_unknown", &envelope, fx.state());
    let never = http(
        second.addr,
        "GET",
        "/api/v1/commands/receipt?id=desk-rst-99999999",
        &[],
        b"",
    )
    .await;
    assert_eq!(
        (never.status, never.code().as_str()),
        (404, "RECEIPT_UNKNOWN")
    );
    assert!(
        never.json()["error"]
            .as_str()
            .unwrap()
            .contains("결과 기록 없음")
    );
    second.stop().await.unwrap();
}

// ── a live account's ON / OFF (§9-2) ────────────────────────────────────────

/// The fixture's configuration with [`LIVE_ACCOUNT`] served by the pipe and
/// declared live after the paper accounts, its ON terms as the runtime derives
/// them.
fn live_config(fx: &Fixture, terms: &LiveDeclared) -> CommandConfig {
    let mut config = fx.config();
    config.accounts.push(LIVE_ACCOUNT.into());
    config.accounts.sort();
    config.order_accounts.push(OrderAccount {
        lane: "LIVE",
        venue: "TOSS",
        market: "KR".into(),
        account_id: LIVE_ACCOUNT.into(),
        live_terms: Some(Ok(terms.clone())),
    });
    config
}

/// The live execd's status file: [`LIVE_ACCOUNT`]'s venue opened, written
/// now, with `blockers`.
fn live_status(fx: &Fixture, blockers: &[&str]) {
    let path = stock_host::live_on::status_file(fx.state());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let document = json!({
        "schema": "live_venue_status.v1",
        "produced_at_ns": now_ns(),
        "producer": "stock-execd-live:1",
        "venues": [{
            "account_id": LIVE_ACCOUNT, "venue": "TOSS", "state": "ENABLED",
            "reason_code": null, "on_blockers": blockers,
        }],
    });
    std::fs::write(path, serde_json::to_vec(&document).unwrap()).unwrap();
}

/// The `kind` row of [`LIVE_ACCOUNT`]'s order account.
fn live_row(envelope: &Value, kind: &str) -> Value {
    let account = envelope["data"]["order_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["account_id"] == LIVE_ACCOUNT)
        .unwrap();
    account["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == kind)
        .unwrap()
        .clone()
}

fn live_command(id: &str, kind: &str, revision: u64, reason: &str) -> Value {
    json!({
        "command_id": id,
        "kind": kind,
        "target": {"kind": "SYSTEM", "id": LIVE_ACCOUNT},
        "expected_revision": revision,
        "reason": reason,
    })
}

/// §9-3 U8 (de 38b23f63c): a held lot's stop raise is on every order
/// account's row — a live one too — and goes to that account, never refused as
/// a market command, with its new stop alone. The fixture's runtime holds no
/// lot, so the runtime refuses it: the door asked it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lots_stop_raise_goes_to_its_order_account_with_its_new_stop_alone() {
    let fx = fixture("stop-raise", true);
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    let running = serve_with(&fx, live_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = token(&envelope);
    let row = live_row(&envelope, "STOP_RAISE");
    assert_eq!(row["allowed"], true, "{row}");
    assert_eq!(row["risk_class"], "RISK_REDUCING");
    let raise = |id: &str, payload: Value| {
        json!({
            "command_id": id,
            "kind": "STOP_RAISE",
            "target": {"kind": "POSITION", "id": "POS-1"},
            "expected_revision": 7,
            "reason": "손절 올림",
            "account": LIVE_ACCOUNT,
            "payload": payload,
        })
    };
    for (id, payload, code) in [
        ("desk-raise-0000001", json!({}), "DESK_ORDER_FIELD_MISSING"),
        (
            "desk-raise-0000002",
            json!({"stop": "70000", "qty": "1"}),
            "DESK_ORDER_FIELD_INVALID",
        ),
        (
            "desk-raise-0000003",
            json!({"stop": "70000.5"}),
            "DESK_ORDER_FIELD_INVALID",
        ),
    ] {
        let reply = post(addr, &token, &raise(id, payload)).await;
        assert_eq!((reply.status, reply.code().as_str()), (422, code), "{id}");
    }
    // A lot names its account; the account itself is not its target.
    let mut system = raise("desk-raise-0000004", json!({"stop": "70000"}));
    system["target"] = json!({"kind": "SYSTEM", "id": LIVE_ACCOUNT});
    system.as_object_mut().unwrap().remove("account");
    let reply = post(addr, &token, &system).await;
    assert_eq!(
        (reply.status, reply.code().as_str()),
        (422, "TARGET_REFUSED")
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0, "nothing sent yet");
    let sent = post(
        addr,
        &token,
        &raise("desk-raise-0000005", json!({"stop": "70000"})),
    )
    .await;
    assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
    let receipt = settled(addr, "desk-raise-0000005").await;
    assert_eq!(receipt["kind"], "STOP_RAISE", "{receipt}");
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1, "{receipt}");
    running.stop().await.unwrap();
}

/// §9-3 U8 (de 78079c97a, lead 10-15): a person's cancel and correction are
/// offered on the order account's row as risk increases — only on a runtime
/// confirmed running (the stop raise beside them, a brake, is offered either
/// way), sent only against the account's control revision the operator saw,
/// with no runtime health notice; a correction names what it changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_cancel_and_correction_are_risk_increases_on_their_order_account() {
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    let order = |id: &str, kind: &str, revision: u64, payload: Option<Value>| {
        let mut body = json!({
            "command_id": id,
            "kind": kind,
            "target": {"kind": "ORDER", "id": "buy:CMD-1"},
            "expected_revision": revision,
            "reason": "주문 고침",
            "account": LIVE_ACCOUNT,
        });
        if let Some(payload) = payload {
            body["payload"] = payload;
        }
        body
    };

    // A runtime not confirmed running: the cancel and the correction are held
    // back, nothing is sent; the stop raise is not.
    let idle = fixture("order-idle", false);
    let running = serve_with(&idle, live_config(&idle, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = token(&envelope);
    for kind in ["ORDER_CANCEL", "ORDER_MODIFY"] {
        let row = live_row(&envelope, kind);
        assert_eq!(
            (&row["allowed"], &row["block"], &row["risk_class"]),
            (
                &json!(false),
                &json!("NOT_RUNNING"),
                &json!("RISK_INCREASING")
            ),
            "{row}"
        );
    }
    assert_eq!(live_row(&envelope, "STOP_RAISE")["allowed"], true);
    let held = post(
        addr,
        &token,
        &order("desk-ord-00000001", "ORDER_CANCEL", 0, None),
    )
    .await;
    assert_eq!((held.status, held.code().as_str()), (503, "NOT_RUNNING"));
    assert_eq!(idle.door.calls.load(Ordering::SeqCst), 0);
    running.stop().await.unwrap();

    // Running: offered without a notice; a moved revision and a correction that
    // changes nothing are refused before the pipe; the current revision goes.
    let fx = fixture("order-run", true);
    let running = serve_with(&fx, live_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = crate::token(&envelope);
    for kind in ["ORDER_CANCEL", "ORDER_MODIFY"] {
        let row = live_row(&envelope, kind);
        assert_eq!(row["allowed"], true, "{row}");
        assert!(row["notice"].is_null(), "{row}");
    }
    let revision = order_revision(&envelope, LIVE_ACCOUNT);
    let stale = post(
        addr,
        &token,
        &order("desk-ord-00000002", "ORDER_CANCEL", revision + 7, None),
    )
    .await;
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (409, "STALE_REVISION")
    );
    let flag_only = post(
        addr,
        &token,
        &order(
            "desk-ord-00000003",
            "ORDER_MODIFY",
            revision,
            Some(json!({"confirm_high_value": true})),
        ),
    )
    .await;
    assert_eq!(
        (flag_only.status, flag_only.code().as_str()),
        (422, "DESK_ORDER_FIELD_MISSING")
    );
    let with_payload = post(
        addr,
        &token,
        &order(
            "desk-ord-00000004",
            "ORDER_CANCEL",
            revision,
            Some(json!({"qty": "1"})),
        ),
    )
    .await;
    assert_eq!(
        (with_payload.status, with_payload.code().as_str()),
        (422, "DESK_PAYLOAD_NOT_ACCEPTED")
    );
    // T2.6 follow-up (lead): a correction is of a working LIMIT order of this runtime only — one
    // whose type the door cannot read (no such order here) is refused before the pipe, its
    // distance confirmation notwithstanding.
    let not_limit = post(
        addr,
        &token,
        &order(
            "desk-ord-00000006",
            "ORDER_MODIFY",
            revision,
            Some(json!({"limit_price": "70100", "confirm_deviation": true})),
        ),
    )
    .await;
    assert_eq!(
        (not_limit.status, not_limit.code().as_str()),
        (409, "DESK_ORDER_MODIFY_NOT_LIMIT"),
        "{}",
        String::from_utf8_lossy(&not_limit.body)
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0, "nothing sent yet");
    let sent = post(
        addr,
        &token,
        &order("desk-ord-00000005", "ORDER_CANCEL", revision, None),
    )
    .await;
    assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
    let receipt = settled(addr, "desk-ord-00000005").await;
    assert_eq!(receipt["kind"], "ORDER_CANCEL", "{receipt}");
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1, "{receipt}");
    running.stop().await.unwrap();
}

/// The fixture's [`live_config`]: a person's orders on the KR paper account
/// (§9-6) beside the live one.
fn order_config(fx: &Fixture, terms: &LiveDeclared) -> CommandConfig {
    live_config(fx, terms)
}

/// The `kind` row of `account`'s order account.
fn order_row(envelope: &Value, account: &str, kind: &str) -> Value {
    envelope["data"]["order_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["account_id"] == account)
        .unwrap()["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == kind)
        .unwrap()
        .clone()
}

fn order_revision(envelope: &Value, account: &str) -> u64 {
    envelope["data"]["order_accounts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["account_id"] == account)
        .unwrap()["revision"]
        .as_u64()
        .unwrap()
}

/// A new entry's fields with the window's second confirmation of its distance from the market
/// (`confirm_deviation`, lead T2.6 follow-up item 2): this fixture serves no quote, so a limit
/// without it cannot be measured and is refused.
fn entry_payload() -> Value {
    json!({"instrument_id": "005930", "side": "BUY", "order_type": "LIMIT", "qty": "10",
        "limit_price": "71200", "tif": "DAY", "stop_line": "68000", "confirm_deviation": true})
}

/// lead 10-15: a person's new entry and add are risk increases on their order
/// account — held back on a runtime not confirmed running, sent only against
/// the revision the runtime compares (the account's control revision for an
/// entry, the lot's `state_revision` for an add, read as the runtime reads it:
/// a lot the runtime does not hold has none), with their fields; no health
/// notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_entry_and_add_are_risk_increases_on_their_order_account() {
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    let entry = |id: &str, revision: u64, payload: Value| {
        json!({
            "command_id": id, "kind": "NEW_ENTRY",
            "target": {"kind": "SYSTEM", "id": PIPE_ACCOUNT},
            "expected_revision": revision, "reason": "신규 진입", "payload": payload,
        })
    };
    let add = |id: &str, revision: u64, payload: Value| {
        json!({
            "command_id": id, "kind": "ADD",
            "target": {"kind": "POSITION", "id": "KR-PAPER-1:LOT-404"},
            "expected_revision": revision, "reason": "추가 매수", "account": PIPE_ACCOUNT,
            "payload": payload,
        })
    };

    // Not confirmed running: both held back, nothing sent.
    let idle = fixture("entry-idle", false);
    let running = serve_with(&idle, order_config(&idle, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = token(&envelope);
    for kind in ["NEW_ENTRY", "ADD"] {
        let row = order_row(&envelope, PIPE_ACCOUNT, kind);
        assert_eq!(
            (&row["allowed"], &row["block"], &row["risk_class"]),
            (
                &json!(false),
                &json!("NOT_RUNNING"),
                &json!("RISK_INCREASING")
            ),
            "{row}"
        );
    }
    let held = post(
        addr,
        &token,
        &entry("desk-ent-00000001", 0, entry_payload()),
    )
    .await;
    assert_eq!((held.status, held.code().as_str()), (503, "NOT_RUNNING"));
    assert_eq!(idle.door.calls.load(Ordering::SeqCst), 0);
    running.stop().await.unwrap();

    // Running: offered without a notice; refusals before the pipe; then sent.
    let fx = fixture("entry-run", true);
    let running = serve_with(&fx, order_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = crate::token(&envelope);
    for kind in ["NEW_ENTRY", "ADD"] {
        let row = order_row(&envelope, PIPE_ACCOUNT, kind);
        assert_eq!(row["allowed"], true, "{row}");
        assert!(row["notice"].is_null(), "{row}");
    }
    let revision = order_revision(&envelope, PIPE_ACCOUNT);
    let stale = post(
        addr,
        &token,
        &entry("desk-ent-00000002", revision + 7, entry_payload()),
    )
    .await;
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (409, "STALE_REVISION")
    );
    let mut no_stop = entry_payload();
    no_stop.as_object_mut().unwrap().remove("stop_line");
    let missing = post(addr, &token, &entry("desk-ent-00000003", revision, no_stop)).await;
    assert_eq!(
        (missing.status, missing.code().as_str()),
        (422, "DESK_ORDER_FIELD_MISSING")
    );
    // An add is compared with its lot's revision: a lot the runtime does not
    // hold has none, so it is stale whatever the screen says.
    let lot_unknown = post(
        addr,
        &token,
        &add(
            "desk-ent-00000004",
            revision,
            json!({"order_type": "LIMIT", "qty": "3", "limit_price": "72000", "tif": "DAY"}),
        ),
    )
    .await;
    assert_eq!(
        (lot_unknown.status, lot_unknown.code().as_str()),
        (409, "STALE_REVISION")
    );
    assert!(
        lot_unknown.json()["error"]
            .as_str()
            .unwrap()
            .contains("로트가 없음")
    );
    let add_stop = post(
        addr,
        &token,
        &add(
            "desk-ent-00000005",
            1,
            json!({"order_type": "LIMIT", "qty": "3", "limit_price": "72000", "tif": "DAY",
                   "stop_line": "68000"}),
        ),
    )
    .await;
    assert_eq!(
        (add_stop.status, add_stop.code().as_str()),
        (422, "DESK_ORDER_FIELD_INVALID")
    );
    // T2.6: limit orders only — a market entry is refused by its own code.
    let mut market = entry_payload();
    market["order_type"] = json!("MARKET");
    market.as_object_mut().unwrap().remove("limit_price");
    let market = post(addr, &token, &entry("desk-ent-00000007", revision, market)).await;
    assert_eq!(
        (market.status, market.code().as_str()),
        (422, "DESK_ORDER_MARKET_REMOVED")
    );
    // A share of the cash is sized by the door at acceptance; a fee schedule it cannot read
    // (this server serves no deployment config) leaves the cash net of the fee unknown, so it
    // is refused with that cause — never sent as a guessed quantity.
    let mut share = entry_payload();
    share.as_object_mut().unwrap().remove("qty");
    share["qty_basis"] = json!("CASH_PCT");
    share["pct_bp"] = json!(5000);
    let not_sized = post(addr, &token, &entry("desk-ent-00000008", revision, share)).await;
    assert_eq!(
        (not_sized.status, not_sized.code().as_str()),
        (409, "CASH_UNKNOWN")
    );
    // Lead T2.6 follow-up item 2: a limit whose distance from the best ask the door cannot
    // measure (no quote of the instrument here) goes only with the window's confirmation — not
    // `false`, not absent.
    for (id, confirm) in [
        ("desk-ent-00000009", Some(false)),
        ("desk-ent-00000010", None),
    ] {
        let mut unconfirmed = entry_payload();
        match confirm {
            Some(flag) => unconfirmed["confirm_deviation"] = json!(flag),
            None => {
                unconfirmed
                    .as_object_mut()
                    .unwrap()
                    .remove("confirm_deviation");
            }
        }
        let refused = post(addr, &token, &entry(id, revision, unconfirmed)).await;
        assert_eq!(
            (refused.status, refused.code().as_str()),
            (409, "DESK_ORDER_CONFIRM_REQUIRED"),
            "{id}: {}",
            String::from_utf8_lossy(&refused.body)
        );
        assert!(
            refused.json()["error"]
                .as_str()
                .unwrap()
                .contains("confirm_deviation"),
            "{id}"
        );
    }
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0, "nothing sent yet");
    let sent = post(
        addr,
        &token,
        &entry("desk-ent-00000006", revision, entry_payload()),
    )
    .await;
    assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
    let receipt = settled(addr, "desk-ent-00000006").await;
    assert_eq!(receipt["kind"], "NEW_ENTRY", "{receipt}");
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1, "{receipt}");
    running.stop().await.unwrap();
}

/// lead 10-15, AGENTS.md §2: a person's reduction and exit are protective — a
/// moved revision passes them and neither the runtime's health nor an engaged
/// kill holds them back (a new-risk state never blocks a protective sell);
/// only their fields are refused at the door.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_persons_reduce_and_exit_pass_a_kill_a_moved_revision_and_the_health() {
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    let sell = |id: &str, kind: &str, payload: Option<Value>| {
        let mut body = json!({
            "command_id": id, "kind": kind,
            "target": {"kind": "POSITION", "id": "KR-PAPER-1:LOT-404"},
            "expected_revision": 9_999, "reason": "보호 매도", "account": PIPE_ACCOUNT,
        });
        if let Some(payload) = payload {
            body["payload"] = payload;
        }
        body
    };

    // Not confirmed running: still offered (the health notice beside them).
    let idle = fixture("sell-idle", false);
    let running = serve_with(&idle, order_config(&idle, &terms), Ok(PRINCIPAL)).await;
    let envelope = availability(running.addr).await;
    for kind in ["REDUCE", "EXIT"] {
        let row = order_row(&envelope, PIPE_ACCOUNT, kind);
        assert_eq!(
            (&row["allowed"], &row["risk_class"]),
            (&json!(true), &json!("RISK_REDUCING")),
            "{row}"
        );
    }
    running.stop().await.unwrap();

    // Running, kill engaged on the account: still offered and sent on a moved
    // revision; only malformed fields are refused.
    let fx = fixture("sell-run", true);
    let running = serve_with(&fx, order_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let token = token(&availability(addr).await);
    engage_kill(&fx, "stockctl-sel-00000001", PIPE_ACCOUNT, 0);
    let envelope = availability(addr).await;
    for kind in ["REDUCE", "EXIT"] {
        assert_eq!(
            order_row(&envelope, PIPE_ACCOUNT, kind)["allowed"],
            true,
            "{kind} under a kill"
        );
    }
    let calls = fx.door.calls.load(Ordering::SeqCst);
    let no_qty = post(addr, &token, &sell("desk-sel-00000002", "REDUCE", None)).await;
    assert_eq!(
        (no_qty.status, no_qty.code().as_str()),
        (422, "DESK_ORDER_FIELD_MISSING")
    );
    // T2.6: a person's sale is a limit order too — no fields (the old marketable default,
    // now the break-glass console's only) and MARKET are refused at the door.
    let no_type = post(addr, &token, &sell("desk-sel-00000006", "EXIT", None)).await;
    assert_eq!(
        (no_type.status, no_type.code().as_str()),
        (422, "DESK_ORDER_FIELD_MISSING")
    );
    let market = post(
        addr,
        &token,
        &sell(
            "desk-sel-00000007",
            "EXIT",
            Some(json!({"order_type": "MARKET"})),
        ),
    )
    .await;
    assert_eq!(
        (market.status, market.code().as_str()),
        (422, "DESK_ORDER_MARKET_REMOVED")
    );
    // A share of the lot's sellable shares is sized on the runtime's book at acceptance; a
    // lot the book does not hold is refused with that cause, never sold as zero.
    let share = post(
        addr,
        &token,
        &sell(
            "desk-sel-00000008",
            "REDUCE",
            Some(json!({"order_type": "LIMIT", "limit_price": "70000",
                        "qty_basis": "CASH_PCT", "pct_bp": 5000, "confirm_deviation": true})),
        ),
    )
    .await;
    assert_eq!(
        (share.status, share.code().as_str()),
        (409, "SELLABLE_UNKNOWN")
    );
    let exit_qty = post(
        addr,
        &token,
        &sell("desk-sel-00000003", "EXIT", Some(json!({"qty": "3"}))),
    )
    .await;
    assert_eq!(
        (exit_qty.status, exit_qty.code().as_str()),
        (422, "DESK_ORDER_FIELD_INVALID")
    );
    // Lead T2.6 follow-up item 2: a sale's limit is measured against the best bid the same way —
    // a lot the book does not hold (no instrument, no quote) cannot be measured, so it goes only
    // with the window's confirmation; nothing else about a protective sale changes.
    let unconfirmed = post(
        addr,
        &token,
        &sell(
            "desk-sel-00000009",
            "EXIT",
            Some(json!({"order_type": "LIMIT", "limit_price": "69900", "tif": "DAY"})),
        ),
    )
    .await;
    assert_eq!(
        (unconfirmed.status, unconfirmed.code().as_str()),
        (409, "DESK_ORDER_CONFIRM_REQUIRED"),
        "{}",
        String::from_utf8_lossy(&unconfirmed.body)
    );
    assert_eq!(
        fx.door.calls.load(Ordering::SeqCst),
        calls,
        "nothing sent yet"
    );
    for (id, kind, payload) in [
        (
            "desk-sel-00000004",
            "REDUCE",
            Some(
                json!({"qty": "3", "order_type": "LIMIT", "limit_price": "70000",
                        "confirm_deviation": true}),
            ),
        ),
        (
            "desk-sel-00000005",
            "EXIT",
            Some(
                json!({"order_type": "LIMIT", "limit_price": "69900", "tif": "DAY",
                        "confirm_deviation": true}),
            ),
        ),
    ] {
        let sent = post(addr, &token, &sell(id, kind, payload)).await;
        assert_eq!(
            sent.status,
            202,
            "{kind}: {}",
            String::from_utf8_lossy(&sent.body)
        );
        let receipt = settled(addr, id).await;
        assert_eq!(receipt["kind"], kind, "{receipt}");
    }
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), calls + 2);
    running.stop().await.unwrap();
}

/// de ad3a37ca5 (lead 10-15): a lot's take-profit line is a brake on that lot —
/// on every order account's row, sent on a moved revision; its line alone, or
/// none to retire it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lots_take_profit_line_is_a_brake_on_its_order_account() {
    let fx = fixture("tp-line", true);
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    let running = serve_with(&fx, live_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = token(&envelope);
    let row = live_row(&envelope, "TP_LINE");
    assert_eq!(
        (&row["allowed"], &row["risk_class"]),
        (&json!(true), &json!("RISK_REDUCING")),
        "{row}"
    );
    let line = |id: &str, payload: Option<Value>| {
        let mut body = json!({
            "command_id": id, "kind": "TP_LINE",
            "target": {"kind": "POSITION", "id": "POS-1"},
            "expected_revision": 9_999, "reason": "익절선", "account": LIVE_ACCOUNT,
        });
        if let Some(payload) = payload {
            body["payload"] = payload;
        }
        body
    };
    let extra = post(
        addr,
        &token,
        &line(
            "desk-tpl-00000001",
            Some(json!({"tp": "82000", "qty": "1"})),
        ),
    )
    .await;
    assert_eq!(
        (extra.status, extra.code().as_str()),
        (422, "DESK_ORDER_FIELD_INVALID")
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    for (id, payload) in [
        ("desk-tpl-00000002", Some(json!({"tp": "82000"}))),
        ("desk-tpl-00000003", None),
    ] {
        let sent = post(addr, &token, &line(id, payload)).await;
        assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
        assert_eq!(settled(addr, id).await["kind"], "TP_LINE");
    }
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 2);
    running.stop().await.unwrap();
}

/// Owner ticket design 2026-10-19 (lead 10-19): a lot's ticket lines are one batch — a brake on
/// that lot, on every order account's row, sent on a moved revision. The door hands on the
/// sections as asked (the stop lines, the take-profit lines — `[]` removes them —, the
/// invalidation line or `NONE`), refuses what no ticket can say (no section, too many lines, a
/// single-line key beside them), and the batch is idempotent: the same id with the same body
/// answers the first verdict and sends nothing again, with another body it is `409`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lots_ticket_lines_are_one_idempotent_batch_on_its_order_account() {
    let fx = fixture("lot-lines", true);
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    let running = serve_with(&fx, live_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;
    let envelope = availability(addr).await;
    let token = token(&envelope);
    let row = live_row(&envelope, "LOT_LINES");
    assert_eq!(
        (&row["allowed"], &row["risk_class"]),
        (&json!(true), &json!("RISK_REDUCING")),
        "{row}"
    );
    let lines = |id: &str, payload: Value| {
        json!({
            "command_id": id, "kind": "LOT_LINES",
            "target": {"kind": "POSITION", "id": "POS-1"},
            "expected_revision": 9_999, "reason": "손절선 나눔", "account": LIVE_ACCOUNT,
            "payload": payload,
        })
    };
    for (id, payload, code) in [
        ("desk-lln-00000001", json!({}), "DESK_ORDER_FIELD_MISSING"),
        (
            "desk-lln-00000002",
            json!({"stop_lines": [
                {"price": "65000", "qty": "1"}, {"price": "64000", "qty": "1"},
                {"price": "63000", "qty": "1"}, {"price": "62000", "qty": "1"}]}),
            "DESK_TICKET_LINES_INVALID",
        ),
        (
            "desk-lln-00000003",
            json!({"stop_lines": [{"price": "65000", "qty": "1.5"}]}),
            "DESK_ORDER_FIELD_INVALID",
        ),
        (
            "desk-lln-00000004",
            json!({"tp": "82000", "tp_lines": []}),
            "DESK_ORDER_FIELD_INVALID",
        ),
    ] {
        let refused = post(addr, &token, &lines(id, payload)).await;
        assert_eq!(
            (refused.status, refused.code().as_str()),
            (422, code),
            "{id}"
        );
    }
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    let batch = lines(
        "desk-lln-00000010",
        json!({
            "stop_lines": [{"price": "66000", "qty": "4"}, {"price": "64000", "qty": "6"}],
            "tp_lines": [],
            "invalidation_line": "NONE",
        }),
    );
    let sent = post(addr, &token, &batch).await;
    assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
    let receipt = settled(addr, "desk-lln-00000010").await;
    assert_eq!(receipt["kind"], "LOT_LINES", "{receipt}");
    let again = post(addr, &token, &batch).await;
    assert_eq!(
        again.status, 200,
        "the same batch answers its first verdict"
    );
    assert_eq!(
        fx.door.calls.load(Ordering::SeqCst),
        1,
        "and sends nothing again"
    );
    let mut other = batch.clone();
    other["payload"]["invalidation_line"] = json!("63000");
    let conflict = post(addr, &token, &other).await;
    assert_eq!(
        (conflict.status, conflict.code().as_str()),
        (409, "COMMAND_ID_CONFLICT")
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 1);
    running.stop().await.unwrap();
}

fn approval_rows(state: &Path) -> i64 {
    Connection::open(state.join("human.sqlite"))
        .unwrap()
        .query_row("SELECT count(*) FROM live_account_approvals", [], |r| {
            r.get(0)
        })
        .unwrap()
}

/// §9-2 (de f2f55d9ab · 9d8aec6d6): a declared live account's row offers its
/// ON and OFF. The ON is held back — nothing sent — while the live execd's
/// status file refuses it (absent; a prerequisite blocked: the file's own
/// code), each time with the runtime's own refusal sentence, and on a moved
/// revision. Once the file states the venue opened, current and unblocked it
/// goes with all five axes and the runtime applies it (the approval row execd
/// reads); a second ON is then held back (LIVE_ALREADY_ON). The OFF is a
/// brake: sent on a moved revision, applied with the waiver on the receipt,
/// and the ON is offered again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_account_is_turned_on_only_while_its_execd_allows_it_and_off_always() {
    let fx = fixture("live-on", true);
    let terms = LiveDeclared {
        venue: "TOSS".into(),
        declaration_sha256: "b".repeat(64),
        cash_validity_ns: 60_000_000_000,
        market: stock_domain::market::MarketId::Kr,
    };
    fx.door
        .runtime
        .lock()
        .unwrap()
        .declare_live_on([(LIVE_ACCOUNT.to_owned(), terms.clone())]);
    let running = serve_with(&fx, live_config(&fx, &terms), Ok(PRINCIPAL)).await;
    let addr = running.addr;

    // No status file: the ON is held back with the runtime's refusal, the OFF
    // is offered.
    let envelope = availability(addr).await;
    let token = token(&envelope);
    let on = live_row(&envelope, "LIVE_ENABLE");
    assert_eq!(on["allowed"], false, "{on}");
    assert_eq!(on["risk_class"], "RISK_INCREASING");
    assert!(
        on["blank_reason"]
            .as_str()
            .unwrap()
            .starts_with("LIVE_STATUS_ABSENT"),
        "{on}"
    );
    let off = live_row(&envelope, "LIVE_DISABLE");
    assert_eq!(off["allowed"], true, "{off}");
    assert_eq!(off["risk_class"], "RISK_REDUCING");
    let held = post(
        addr,
        &token,
        &live_command("desk-live-0000001", "LIVE_ENABLE", 0, "켜기"),
    )
    .await;
    assert_eq!((held.status, held.code().as_str()), (409, "NOT_ALLOWED"));
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);
    assert_eq!(ledger_rows(fx.state()), 0);

    // A prerequisite blocked: the live execd's own code.
    live_status(&fx, &["LIVE_RECONCILE_OPEN"]);
    let on = live_row(&availability(addr).await, "LIVE_ENABLE");
    assert!(
        on["blank_reason"]
            .as_str()
            .unwrap()
            .starts_with("LIVE_RECONCILE_OPEN"),
        "{on}"
    );

    // Opened, current, unblocked: offered — and still refused here on a moved
    // revision.
    live_status(&fx, &[]);
    let envelope = availability(addr).await;
    assert_eq!(
        live_row(&envelope, "LIVE_ENABLE")["allowed"],
        true,
        "{envelope}"
    );
    let revision = order_revision(&envelope, LIVE_ACCOUNT);
    let stale = post(
        addr,
        &token,
        &live_command("desk-live-0000002", "LIVE_ENABLE", revision + 7, "켜기"),
    )
    .await;
    assert_eq!(
        (stale.status, stale.code().as_str()),
        (409, "STALE_REVISION")
    );
    assert_eq!(fx.door.calls.load(Ordering::SeqCst), 0);

    let sent = post(
        addr,
        &token,
        &live_command("desk-live-0000003", "LIVE_ENABLE", revision, "실거래 켜기"),
    )
    .await;
    assert_eq!(sent.status, 202, "{}", String::from_utf8_lossy(&sent.body));
    let receipt = settled(addr, "desk-live-0000003").await;
    assert_eq!(receipt["phase"], "APPLIED", "{receipt}");
    assert_eq!(receipt["ledger"]["intake"], "ACCEPTED");
    assert_eq!(approval_rows(fx.state()), 1);
    // ON for this declaration: a second ON is held back (it would restart the
    // ON's "since"), with the runtime's own refusal.
    let again = live_row(&availability(addr).await, "LIVE_ENABLE");
    assert_eq!(again["allowed"], false, "{again}");
    assert!(
        again["blank_reason"]
            .as_str()
            .unwrap()
            .starts_with("LIVE_ALREADY_ON"),
        "{again}"
    );

    // The OFF: a brake, on a moved revision, with the waiver on the receipt.
    let off = post(
        addr,
        &token,
        &live_command("desk-live-0000004", "LIVE_DISABLE", revision + 7, "끄기"),
    )
    .await;
    assert_eq!(off.status, 202, "{}", String::from_utf8_lossy(&off.body));
    let receipt = settled(addr, "desk-live-0000004").await;
    assert_eq!(receipt["phase"], "APPLIED", "{receipt}");
    assert_eq!(receipt["ledger"]["intake"], "ACCEPTED_STALE");
    assert_eq!(approval_rows(fx.state()), 2);
    // OFF again: the ON is offered again.
    assert_eq!(
        live_row(&availability(addr).await, "LIVE_ENABLE")["allowed"],
        true
    );

    // A paper account is no live account.
    let shadow = post(
        addr,
        &token,
        &command("desk-live-0000005", "LIVE_DISABLE", 0, "끄기"),
    )
    .await;
    assert_eq!(
        (shadow.status, shadow.code().as_str()),
        (409, "NOT_ALLOWED")
    );
    running.stop().await.unwrap();
}
