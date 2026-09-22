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

#[path = "support/clock_source.rs"]
mod clock_source;
#[path = "support/deployment.rs"]
mod support;

const RUNTIME: &str = env!("CARGO_BIN_EXE_stock-runtime");
const EXECD: &str = env!("CARGO_BIN_EXE_stock-execd");
const SURFACE: &str = env!("CARGO_BIN_EXE_stock-surface");
#[cfg(windows)]
const HUMAN: &str = env!("CARGO_BIN_EXE_stock-human");

/// The cutover inventory observes the OS, so two services of THIS installation running at once
/// is a real duplicate-authority condition. These tests therefore run one deployment at a time
/// (`real_named_pipe_...` holds a single guard for its runtime+execd pair).
#[path = "support/machine_lock.rs"]
mod machine_lock;

/// One platform at a time, across every test binary and worktree on this machine
/// (see `support/machine_lock.rs`).
fn serial() -> machine_lock::MachineGuard {
    machine_lock::serial()
}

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

    /// The deployment inputs live under `.deploy/` so the state directory itself still only
    /// receives what the services create.
    fn deployment(&self, digests: (String, String), rollback: Option<u64>) -> PathBuf {
        let configuration = self.0.join(".deploy");
        std::fs::create_dir_all(&configuration).unwrap();
        let legacy = support::empty_legacy_root(&configuration);
        let bundle = support::write_release_bundle(&configuration, digests);
        support::write_deployment(&configuration, &bundle, &legacy, rollback)
    }

    fn deployed(&self) -> PathBuf {
        self.deployment(("1".repeat(64), "2".repeat(64)), None)
    }

    /// The standard deployment with its scheduled-task store pointed elsewhere.
    fn deployment_with_task_store(&self, store: &Path) -> PathBuf {
        let path = self.deployed();
        let mut document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        document["legacy_task_store"] = json!(store);
        std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        path
    }

    /// The standard deployment pointed at a time source that actually answers.
    /// The fixture's default is a loopback address nothing is bound to.
    fn deployment_with_time_source(&self, server: &str) -> PathBuf {
        let path = self.deployed();
        let mut document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        document["clock_sync"]["servers"] = json!([server]);
        std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        path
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
    fn start(binary: &str, root: &Path, deployment: &Path, args: &[&str]) -> Self {
        let mut child = Command::new(binary)
            .arg(root)
            .arg("--deployment")
            .arg(deployment)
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
    let _serial = serial();
    for (binary, filename, other, host_verified) in [
        (RUNTIME, "runtime.sqlite", "execution.sqlite", false),
        (EXECD, "execution.sqlite", "runtime.sqlite", true),
    ] {
        let temp = Temp::new();
        let deployment = temp.deployed();
        for token in 1..=2 {
            let mut process = Process::start(binary, &temp.0, &deployment, &[]);
            let value = process.health(|_| true);
            assert_ne!(value["lifecycle_state"], "READY");
            assert_eq!(value["broker_write_capable"], false);
            assert_eq!(value["new_risk_blocked"], true);
            assert_eq!(value["dirty_restart"], false);
            assert_eq!(value["lease_token"], token);
            // The deployment adapter really ran: a bundle is selected, and the host sample is
            // verified for the service whose execution health it can actually observe. The
            // runtime's execution service is its absent execd peer, so it stays unverified.
            assert_eq!(value["release_identity"].as_str().map(str::len), Some(64));
            let verified = process.health(|s| s["host_safety_verified"] == host_verified);
            assert_eq!(verified["host_safety_verified"], host_verified);
            assert!(process.child.try_wait().unwrap().is_none());
            assert!(!temp.0.join(other).exists());
            assert!(temp.0.join("rust-authority.v1").exists(), "cutover marker");
            process.stop();
            let conn = db(&temp.0, filename);
            let pid: i64 = conn
                .query_row("SELECT pid FROM writer_lease", [], |r| r.get(0))
                .unwrap();
            assert_eq!(pid, 0);
        }
    }
}

/// `IMP-95-100-RELEASE` §1 names `rust.stock_surface_sha256`, so `stock-surface.exe` has to
/// exist — and a binary that only exists to be checksummed is not a service. This is what
/// the process actually is in this slice, asserted through its own stdout contract:
///
/// * it serves one deployment read-only — no SQLite file, no cutover marker, nothing written
///   into the state directory at all;
/// * it never reaches READY, because §8 declares no readiness conditions for the surface and
///   the kernel refuses to answer a question nobody wrote conditions for;
/// * it carries no order capability: no broker client, no execution transport, and `--pipe`
///   (the only way an execution frame could arrive) is refused outright;
/// * STOP drives the two §10 surface steps — `RELEASE_LEASE`, then `STOP` — in that order.
#[test]
fn the_surface_service_serves_one_deployment_read_only_and_stops() {
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
    let refused = Command::new(SURFACE)
        .arg(&temp.0)
        .arg("--deployment")
        .arg(&deployment)
        .args([
            "--pipe",
            "surface",
            "--runtime-sid",
            "S-1-5-18",
            "--execd-sid",
            "S-1-5-18",
        ])
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("no execution transport"),
        "{refused:?}"
    );

    let mut process = Process::start(SURFACE, &temp.0, &deployment, &[]);
    let value = process.health(|_| true);
    assert_eq!(value["service"], "STOCK_SURFACE");
    assert_eq!(value["lifecycle_state"], "STARTING");
    assert_eq!(value["readiness_declared"], false);
    assert_eq!(value["broker_write_capable"], false);
    assert_eq!(value["execution_connected"], false);
    assert_eq!(
        value["read_model_endpoint"],
        Value::Null,
        "no server is wired"
    );
    assert_eq!(
        value["release_identity"].as_str().map(str::len),
        Some(64),
        "the deployment adapter really ran"
    );
    for name in [
        "runtime.sqlite",
        "execution.sqlite",
        "human.sqlite",
        "rust-authority.v1",
    ] {
        assert!(!temp.0.join(name).exists(), "{name} must not be created");
    }

    process.stop();
    // Everything the process published after STOP, read to the end of its stdout.
    let mut documents = Vec::new();
    while let Ok(value) = process.snapshots.recv_timeout(Duration::from_secs(2)) {
        documents.push(value);
    }
    let states: Vec<&str> = documents
        .iter()
        .filter_map(|value| value["lifecycle_state"].as_str())
        .collect();
    assert_eq!(states.last(), Some(&"STOPPED"), "{documents:?}");
    let draining = documents
        .iter()
        .find(|value| value["lifecycle_state"] == "DRAINING")
        .expect("a DRAINING document precedes STOPPED");
    assert_eq!(
        draining["next_shutdown_step"], "STOP",
        "RELEASE_LEASE completed first"
    );
    assert_eq!(
        documents.last().unwrap()["next_shutdown_step"],
        Value::Null,
        "the plan is finished"
    );
}

/// The cutover gate is part of startup: legacy holdings that were never handed over refuse the
/// boot, and the refusal leaves no marker and no SQLite file behind.
#[test]
fn a_refused_cutover_never_starts_the_service_or_latches_the_python_fence() {
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
    std::fs::write(
        temp.0.join("runtime_state.json"),
        br#"{"version":3,"positions":{"005930|S04_TREND_PULLBACK":{"qty":10}}}"#,
    )
    .unwrap();
    for binary in [RUNTIME, EXECD] {
        let output = Command::new(binary)
            .arg(&temp.0)
            .arg("--deployment")
            .arg(&deployment)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("legacy holdings are not flat"), "{stderr}");
        assert!(!temp.0.join("rust-authority.v1").exists());
        assert!(!temp.0.join("runtime.sqlite").exists());
        assert!(!temp.0.join("execution.sqlite").exists());
    }
}

/// `GPT-AUTO-CHECK-0056` P0-6, the hand-start hole: `stockctl start` answers the
/// scheduled-task question before it spawns anything, but a service an operator starts
/// himself has no supervisor to have asked it. The cold-boot inventory therefore observes
/// the store itself, through the same function the supervisor's scan uses, and refuses
/// when it cannot — before the marker that latches the Python fence is written.
///
/// A store that will not enumerate is the strongest form of the condition: no administrator
/// seal covers it, because enumerating the store IS the observation.
#[test]
fn hand_started_runtime_refuses_without_task_store_observation() {
    let _serial = serial();
    let temp = Temp::new();
    // The declared store is a regular file, so `read_dir` refuses it. Nothing else about the
    // deployment changes: the same fixture boots in every other test in this file.
    let unobservable = temp.0.join(".deploy").join("not-a-task-store");
    let deployment = temp.deployment_with_task_store(&unobservable);
    std::fs::write(&unobservable, b"this is not a directory").unwrap();
    for binary in [RUNTIME, EXECD] {
        let output = Command::new(binary)
            .arg(&temp.0)
            .arg("--deployment")
            .arg(&deployment)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("cold boot inventory is incomplete"),
            "{stderr}"
        );
        assert!(!temp.0.join("rust-authority.v1").exists(), "cutover marker");
        assert!(!temp.0.join("runtime.sqlite").exists());
        assert!(!temp.0.join("execution.sqlite").exists());
    }
    // The same deployment against an enumerable store boots and writes the marker, so the
    // refusal above is the store observation and not the fixture.
    std::fs::remove_file(&unobservable).unwrap();
    std::fs::create_dir(&unobservable).unwrap();
    let mut runtime = Process::start(RUNTIME, &temp.0, &deployment, &[]);
    runtime.health(|_| true);
    assert!(temp.0.join("rust-authority.v1").exists(), "cutover marker");
    runtime.stop();
}

/// `GPT-AUTO-CHECK-0058`/`0059` P0-1 end to end, in the real binary: OPS-17
/// clock health is only as good as the time source that answers.
///
/// This is the hand-start hole for the clock. The service composes its own SNTP
/// producer from the deployment manifest, off the tick thread, and until that
/// producer has an answer the health document says `UNKNOWN` and refuses new
/// risk. No local comparison can substitute: the process's wall and monotonic
/// clocks agree with each other perfectly the whole time (`local_healthy` is
/// true in both halves below), which is exactly the state an initially skewed
/// machine is in.
///
/// Neither half reaches the network. The refusing half names a loopback address
/// nothing is bound to; the healthy half starts a loopback SNTP responder inside
/// this test process.
#[test]
fn a_hand_started_runtime_reports_unknown_clock_when_no_time_source_answers() {
    let _serial = serial();
    let temp = Temp::new();
    let mut process = Process::start(RUNTIME, &temp.0, &temp.deployed(), &[]);
    let value = process.health(|s| s["clock"]["sync_fault"].is_string());
    assert_eq!(value["clock"]["status"], "UNKNOWN");
    assert_eq!(value["clock"]["healthy"], false);
    assert_eq!(
        value["clock"]["local_healthy"], true,
        "the local axis is self-consistent and says nothing about the truth"
    );
    assert_eq!(
        value["clock"]["external"],
        Value::Null,
        "no number invented"
    );
    assert_eq!(value["new_risk_blocked"], true);
    process.stop();

    // The same binary, the same state directory, one field changed: a time
    // source that answers makes the clock healthy and names itself.
    let source = clock_source::TimeSource::start(clock_source::Answer::SYNCHRONIZED);
    let deployment = temp.deployment_with_time_source(source.address());
    let mut synced = Process::start(RUNTIME, &temp.0, &deployment, &[]);
    let value = synced.health(|s| s["clock"]["status"] == "HEALTHY");
    assert_eq!(value["clock"]["healthy"], true);
    assert_eq!(value["clock"]["sync_fault"], Value::Null);
    assert_eq!(value["clock"]["external"]["source"], source.address());
    assert!(
        value["clock"]["external"]["offset_ns"]
            .as_i64()
            .expect("a measured offset")
            .abs()
            < 1_000_000_000,
        "the responder agrees with this machine: {value}"
    );
    synced.stop();
}

/// A rollback boot may only serve the previous bundle's own binaries. The checksum is taken
/// from what the installer actually left on disk, so a mismatched bundle refuses.
#[test]
fn rollback_boot_requires_the_previous_bundles_own_service_binaries() {
    let _serial = serial();
    let temp = Temp::new();
    let mismatched = temp.deployment(("1".repeat(64), "2".repeat(64)), Some(7));
    let output = Command::new(RUNTIME)
        .arg(&temp.0)
        .arg("--deployment")
        .arg(&mismatched)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("rollback artifact missing or checksum mismatch"),
        "{stderr}"
    );
    assert!(!temp.0.join("rust-authority.v1").exists());

    let installed = Temp::new();
    let digests = (
        support::sha256_of(Path::new(RUNTIME)),
        support::sha256_of(Path::new(EXECD)),
    );
    let matching = installed.deployment(digests, Some(7));
    let mut process = Process::start(RUNTIME, &installed.0, &matching, &[]);
    process.health(|s| s["release_identity"].as_str().map(str::len) == Some(64));
    process.stop();
}

/// `GPT-AUTO-CHECK-0056` residue: a rollback that passes the artifact checksum but carries no
/// receipt keeps the service alive and unverified — that is the policy and it does not change
/// here. What it may not do is keep the reason to itself. The deployment's refusal is what the
/// operator has to act on, so it is published on the snapshot the service already writes, and
/// `stockctl health` prints it verbatim.
#[test]
fn an_unproven_rollback_names_its_reason_in_the_health_document() {
    let _serial = serial();
    let installed = Temp::new();
    // The installed binaries ARE the previous bundle's, so `verify_rollback` passes and the
    // boot gets as far as sampling. Nothing supplies a `rollback_receipt`.
    let digests = (
        support::sha256_of(Path::new(RUNTIME)),
        support::sha256_of(Path::new(EXECD)),
    );
    let deployment = installed.deployment(digests, Some(7));
    let mut process = Process::start(RUNTIME, &installed.0, &deployment, &[]);

    let value = process.health(|s| s["fault"].is_string());
    assert_eq!(
        value["fault"],
        "rollback receipt is absent; the seven-step rollback procedure is unproven"
    );
    // Policy unchanged: no host sample, no READY, and the process is still serving.
    assert_eq!(value["host_safety_verified"], false);
    assert_ne!(value["lifecycle_state"], "READY");
    assert_eq!(value["new_risk_blocked"], true);
    assert!(process.child.try_wait().unwrap().is_none());
    // The fault survives the ticks between host samples: an operator polling health at any
    // moment reads the reason, not an empty field between re-samples.
    let later = process.health(|s| s["fault"].is_string());
    assert_eq!(later["fault"], value["fault"]);
    process.stop();
}

#[test]
fn missing_or_closed_surface_and_stdin_eof_do_not_stop_core() {
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
    let mut process = Process::start(EXECD, &temp.0, &deployment, &[]);
    process.health(|_| true);
    process.child.stdin.take(); // EOF is not a shutdown request
    std::thread::sleep(Duration::from_millis(250));
    assert!(process.child.try_wait().unwrap().is_none());
    drop(process);
    let other = Temp::new();
    let other_deployment = other.deployed();
    let child = Command::new(RUNTIME)
        .arg(&other.0)
        .arg("--deployment")
        .arg(&other_deployment)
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
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
    let mut owner = Process::start(RUNTIME, &temp.0, &deployment, &[]);
    owner.health(|_| true);
    // A live second instance of this installation is now refused by the cutover inventory,
    // one gate earlier than the exclusive directory lock (which tests/service.rs still covers
    // directly at `HostService::open`). Either way the owner keeps its lease unfenced.
    let output = Command::new(RUNTIME)
        .arg(&temp.0)
        .arg("--deployment")
        .arg(&deployment)
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("duplicate trading authority"), "{stderr}");
    owner.health(|s| s["fenced"] == false);
    owner.stop();
}

#[test]
fn unread_health_pipe_cannot_block_core_or_controlled_exit() {
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
    let child = Command::new(RUNTIME)
        .arg(&temp.0)
        .arg("--deployment")
        .arg(&deployment)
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
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
    let target = temp.0.join("not-created");
    for binary in [RUNTIME, EXECD] {
        let absent = Command::new(binary).output().unwrap();
        assert!(!absent.status.success());
        for (args, reason) in [
            // No deployment manifest: refuse instead of running a service whose host-owned
            // readiness can never be met.
            (vec![], "--deployment MANIFEST is required"),
            (vec!["unexpected"], "option requires value"),
            (vec!["--deployment"], "option requires value"),
            (vec!["--pipe", "missing-identities"], "pipe requires"),
            (vec!["--unknown", "x"], "unknown service option"),
            (
                vec!["--deployment", "absent-manifest.json"],
                "HOST_IO_FAILED",
            ),
        ] {
            let output = Command::new(binary)
                .arg(&target)
                .args(&args)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{args:?}");
            assert!(output.stdout.is_empty());
            // S2-7: each refusal names itself instead of one fixed sentence for everything.
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(stderr.contains(reason), "{args:?}: {stderr}");
        }
        // A complete CLI with an incomplete ACL still fails before state creation.
        let output = Command::new(binary)
            .arg(&target)
            .arg("--deployment")
            .arg(&deployment)
            .args(["--pipe", "namespace-without-identities"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("pipe requires"),
            "incomplete ACL"
        );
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
    let _serial = serial();
    let temp = Temp::new();
    let deployment = temp.deployed();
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
                // The seeding host never selected a release, so the fake peer
                // carries no compatibility claim either: None matches None.
                compatibility: None,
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
    let mut runtime = Process::start(RUNTIME, &temp.0, &deployment, &runtime_args);
    runtime.health(|s| s["execution_connected"] == false);
    let mut execd = Process::start(EXECD, &temp.0, &deployment, &args);
    runtime.health(|s| s["execution_connected"] == true);
    execd.health(|s| s["execution_connected"] == true);
    // With both services up the host sample verifies and SCHEMA_MIGRATION_DONE stops being
    // missing — the host half of READY is no longer structurally unreachable. What remains
    // missing (CALENDAR_LOADED / COMMON_TRUTH_HEALTH, and execd's broker conditions) has no
    // producer in this slice, so the process still refuses READY rather than faking evidence.
    let verified = runtime.health(|s| s["host_safety_verified"] == true);
    let missing: Vec<&str> = verified["missing"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["condition"].as_str().unwrap())
        .collect();
    assert!(!missing.contains(&"SCHEMA_MIGRATION_DONE"), "{missing:?}");
    assert!(missing.contains(&"CALENDAR_LOADED"), "{missing:?}");
    assert_ne!(verified["lifecycle_state"], "READY");
    execd.health(|s| s["host_safety_verified"] == true);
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
    let mut execd = Process::start(EXECD, &temp.0, &deployment, &args);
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
