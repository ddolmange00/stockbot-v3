use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

const RUNTIME: &str = env!("CARGO_BIN_EXE_stock-runtime");
const EXECD: &str = env!("CARGO_BIN_EXE_stock-execd");
#[cfg(windows)]
const HUMAN: &str = env!("CARGO_BIN_EXE_stock-human");

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-process-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

struct Process {
    child: Child,
    snapshots: mpsc::Receiver<Value>,
}
impl Process {
    fn start(binary: &str, root: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(binary)
            .arg(root)
            .args(args)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let stdout = child.stdout.take().unwrap();
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else {
                    break;
                };
                let value = serde_json::from_str(&line).expect("JSON health output");
                if send.send(value).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            snapshots: receive,
        }
    }
    fn request(&mut self, value: Value) {
        writeln!(self.child.stdin.as_mut().unwrap(), "{value}").unwrap();
        self.child.stdin.as_mut().unwrap().flush().unwrap();
    }
    fn health(&mut self, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Ok(value) = self.snapshots.recv_timeout(Duration::from_millis(100))
                && predicate(&value)
            {
                return value;
            }
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "service exited before health condition"
            );
            self.request(json!({"request":"HEALTH"}));
        }
        panic!("health deadline exceeded");
    }
    fn stop(&mut self) {
        self.request(json!({"request":"STOP"}));
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("service did not drain");
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_none() {
            self.child.kill().unwrap();
        }
        self.child.wait().unwrap();
    }
}

fn db(root: &Path, filename: &str) -> Connection {
    Connection::open_with_flags(root.join(filename), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}

#[test]
fn binaries_stay_running_fail_closed_then_drain_and_restart() {
    for (binary, filename, other) in [
        (RUNTIME, "runtime.sqlite", "execution.sqlite"),
        (EXECD, "execution.sqlite", "runtime.sqlite"),
    ] {
        let temp = Temp::new();
        for token in 1..=2 {
            let mut process = Process::start(binary, &temp.0, &[]);
            let value = process.health(|_| true);
            assert_ne!(value["lifecycle_state"], "READY");
            assert_eq!(value["broker_write_capable"], false);
            assert_eq!(value["new_risk_blocked"], true);
            assert_eq!(value["dirty_restart"], false);
            assert_eq!(value["lease_token"], token);
            assert!(process.child.try_wait().unwrap().is_none());
            assert!(!temp.0.join(other).exists());
            process.stop();
            let conn = db(&temp.0, filename);
            let pid: i64 = conn
                .query_row("SELECT pid FROM writer_lease", [], |r| r.get(0))
                .unwrap();
            assert_eq!(pid, 0);
        }
    }
}

#[test]
fn missing_or_closed_surface_and_stdin_eof_do_not_stop_core() {
    let temp = Temp::new();
    let mut process = Process::start(EXECD, &temp.0, &[]);
    process.health(|_| true);
    process.child.stdin.take(); // EOF is not a shutdown request
    std::thread::sleep(Duration::from_millis(250));
    assert!(process.child.try_wait().unwrap().is_none());
    drop(process);
    let other = Temp::new();
    let child = Command::new(RUNTIME)
        .arg(&other.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (_send, receive) = mpsc::channel();
    let mut process = Process {
        child,
        snapshots: receive,
    };
    std::thread::sleep(Duration::from_millis(250));
    assert!(process.child.try_wait().unwrap().is_none());
    process.stop();
}

#[test]
fn second_process_cannot_take_over_owned_service_directory() {
    let temp = Temp::new();
    let mut owner = Process::start(RUNTIME, &temp.0, &[]);
    owner.health(|_| true);
    let output = Command::new(RUNTIME).arg(&temp.0).output().unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    owner.health(|s| s["fenced"] == false);
    owner.stop();
}

#[test]
fn unread_health_pipe_cannot_block_core_or_controlled_exit() {
    let temp = Temp::new();
    let child = Command::new(RUNTIME)
        .arg(&temp.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (_send, receive) = mpsc::channel();
    let mut process = Process {
        child,
        snapshots: receive,
    };
    // Retain stdout without reading it. Enough snapshots to exceed a pipe's
    // small default buffer; the execution/lease loop must still consume STOP.
    for _ in 0..40 {
        process.request(json!({"request":"HEALTH"}));
    }
    std::thread::sleep(Duration::from_millis(500));
    assert!(process.child.try_wait().unwrap().is_none());
    process.stop();
}

#[test]
fn invalid_cli_and_incomplete_acl_fail_before_state_creation() {
    let temp = Temp::new();
    let target = temp.0.join("not-created");
    for binary in [RUNTIME, EXECD] {
        let absent = Command::new(binary).output().unwrap();
        assert!(!absent.status.success());
        for args in [
            vec!["unexpected"],
            vec!["--pipe", "missing-identities"],
            vec!["--unknown", "x"],
        ] {
            let output = Command::new(binary)
                .arg(&target)
                .args(args)
                .output()
                .unwrap();
            assert!(!output.status.success());
            assert!(output.stdout.is_empty());
        }
    }
    assert!(!target.exists());
}

#[cfg(windows)]
#[path = "../../stock-ipc/tests/support/windows.rs"]
mod windows;

/// stock-human persists the command in human.sqlite, reads the runtime
/// revision over the authenticated pipe, dispatches Apply and finishes from the
/// runtime receipt. The runtime then hands the reconcile to execd via the outbox.
#[cfg(windows)]
fn human_reconcile(root: &Path, namespace: &str, sid: &str) {
    use stock_surface::{
        ActorId, CommandId, EntityId, EntityKind, EntityRef, HumanCommand, HumanCommandKind,
        HumanPayload, RiskApproval, RiskReducing,
    };
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap();
    let command = HumanCommand::new(
        CommandId::new("process-reconcile").unwrap(),
        ActorId::new(sid).unwrap(),
        HumanCommandKind::RiskReducing(RiskReducing::RequestReconcile),
        EntityRef::new(EntityKind::System, EntityId::new("KR").unwrap()).unwrap(),
        0,
        now,
        now + 60_000_000_000,
        HumanPayload::empty(),
    )
    .unwrap();
    let submission = json!({
        "account": "KR",
        "command": command,
        "approval": RiskApproval::none(),
    });
    let mut child = Command::new(HUMAN)
        .arg(root)
        .arg(namespace)
        .arg(sid)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    {
        let mut stdin = child.stdin.take().unwrap();
        writeln!(stdin, "{submission}").unwrap();
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stock-human must apply the audited reconcile"
    );
    let record: Value = serde_json::from_slice(output.stdout.trim_ascii()).unwrap();
    assert_eq!(record["state"], "APPLIED", "{record}");
}

#[cfg(windows)]
#[test]
fn real_named_pipe_services_reconnect_and_persist_reconcile_receipt() {
    let temp = Temp::new();
    let namespace = temp.0.file_name().unwrap().to_str().unwrap();
    let sid = windows::current_user_sid().unwrap();
    // Simulate a crashed runtime with the maximum durable backlog. Its old
    // Unix-epoch lease is expired when the real process starts. This catches
    // relays which send eight frames per tick but drain only one, filling the
    // bounded pipe queue and exiting before replay completes.
    {
        use stock_host::service::{HostService, Request, Time, Wire};
        use stock_ipc::{Handshake, PROTOCOL_VERSION};
        use stock_runtime::lifecycle::ServiceKind;
        let time = Time {
            monotonic_ns: 0,
            unix_ns: 0,
        };
        let mut seed = HostService::open(
            &temp.0,
            ServiceKind::Runtime,
            namespace,
            time,
            stock_domain::sqlite::LeasePolicy::DEFAULT,
            2_000_000_000,
        )
        .unwrap();
        seed.begin_connection(time).unwrap();
        seed.receive_frame(
            Wire::Hello {
                service: ServiceKind::Execd,
                handshake: Handshake::new(namespace, 0, PROTOCOL_VERSION).unwrap(),
            }
            .control_frame()
            .unwrap(),
            time,
        )
        .unwrap();
        for index in 0..64 {
            seed.request(
                Request::Reconcile {
                    request_id: format!("restart-{index}"),
                },
                time,
            )
            .unwrap();
        }
    }
    let args = [
        "--pipe",
        namespace,
        "--runtime-sid",
        &sid,
        "--execd-sid",
        windows::DEDICATED_SERVICE_SID,
        "--session",
        namespace,
    ];
    // Only the runtime binds the authenticated human pipe; execd refuses it.
    let human_args = [
        "--human-pipe",
        namespace,
        "--human-sid",
        &sid,
        "--human-account",
        "KR",
    ];
    let runtime_args: Vec<&str> = args.iter().chain(human_args.iter()).copied().collect();
    // Runtime starts first; it must keep serving health while execd is absent.
    let mut runtime = Process::start(RUNTIME, &temp.0, &runtime_args);
    runtime.health(|s| s["execution_connected"] == false);
    let mut execd = Process::start(EXECD, &temp.0, &args);
    runtime.health(|s| s["execution_connected"] == true);
    execd.health(|s| s["execution_connected"] == true);
    // 64 reconcile requests were seeded before boot; the outbox drains them all.
    execd.health(|s| s["reconcile_requests"] == 64);
    // A raw console RECONCILE is refused; reconcile is an audited HumanCommand.
    runtime.request(json!({"request":"RECONCILE","request_id":"process-reconcile"}));
    human_reconcile(&temp.0, namespace, &sid);
    execd.health(|s| s["reconcile_requests"] == 65);
    runtime.health(|s| s["unacked_frames"] == 0 && s["reconcile_requests"] == 65);
    execd.stop();
    runtime.health(|s| s["execution_connected"] == false && s["broker_truth_healthy"] == false);
    drop(execd);
    let mut execd = Process::start(EXECD, &temp.0, &args);
    execd.health(|s| s["execution_connected"] == true && s["reconcile_requests"] == 65);
    runtime.health(|s| s["execution_connected"] == true && s["unacked_frames"] == 0);
    runtime.stop();
    execd.stop();
    let count: i64 = db(&temp.0, "execution.sqlite")
        .query_row(
            "SELECT count(*) FROM idempotency_keys WHERE outcome='RECONCILE_REQUESTED'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 65);
}
