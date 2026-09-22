//! `stockctl` against real processes on this machine.
//!
//! Every test starts the actual supervisor executable, which starts the actual
//! `stock-runtime.exe` and `stock-execd.exe` over real Named Pipes, and then
//! drives it the way an operator would: audited `HumanCommand`s over the real
//! authenticated human pipe, and published health read back from disk. Nothing
//! is stubbed and no test is `#[ignore]`d.
//!
//! Hermetic by construction: each test owns a temporary directory, its own pipe
//! namespace, its own autostart directory and its own legacy marker string, so
//! two tests running in parallel — and whatever else happens to be running on
//! the machine — cannot decide another one's result.

#![cfg(windows)]

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

const STOCKCTL: &str = env!("CARGO_BIN_EXE_stockctl");
const HUMAN: &str = env!("CARGO_BIN_EXE_stock-human");

#[path = "support/deployment.rs"]
mod support;

/// The services' cutover inventory observes the OS: two supervised platforms of THIS
/// installation running at once is a real duplicate-authority condition and refuses the
/// boot. Every test that starts services therefore runs one platform at a time.
#[path = "support/machine_lock.rs"]
mod machine_lock;

/// One platform at a time, across every test binary and worktree on this machine
/// (see `support/machine_lock.rs`).
fn serial() -> machine_lock::MachineGuard {
    machine_lock::serial()
}
#[path = "../../stock-ipc/tests/support/windows.rs"]
mod windows;

fn unique(tag: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{tag}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A temporary directory that must contain no live process when it is dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let path = std::env::temp_dir().join(unique(tag));
        std::fs::create_dir(&path).unwrap();
        Temp(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        // A handle a just-exited child held can take a moment to be released.
        for attempt in 0..100 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => return,
                Err(error) if attempt == 99 => {
                    panic!("could not clean {}: {error}", self.0.display())
                }
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

/// A child this test must not leak, whatever else fails.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        if self.0.try_wait().unwrap().is_none() {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

/// One configured platform: state directory, pipe namespace, autostart folder
/// and `stockctl.toml`.
struct Setup {
    root: Temp,
    autostart: Temp,
    /// The scheduled-task store this platform observes: always scanned, so a test
    /// platform points it at an empty directory of its own instead of the machine's.
    /// Held only for its lifetime; the configuration names the path.
    _task_store: Temp,
    namespace: String,
    marker: String,
    sid: String,
    config: PathBuf,
}

impl Setup {
    /// `markers` is exactly what this platform's legacy scan looks for, and
    /// `overrides` is appended TOML.
    fn new(tag: &str, markers: &[&str], overrides: &str) -> Setup {
        let root = Temp::new(tag);
        let autostart = Temp::new(&format!("{tag}-autostart"));
        let task_store = Temp::new(&format!("{tag}-tasks"));
        let namespace = root
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let sid = windows::current_user_sid().unwrap();
        // The services refuse to boot without an explicit deployment: a release bundle, a
        // legacy tree to inventory and the credential ownership contract. They live under
        // `.deploy/` so the state directory itself carries only what the host writes.
        let deploy = root.path().join(".deploy");
        std::fs::create_dir_all(&deploy).unwrap();
        let legacy = support::empty_legacy_root(&deploy);
        let bundle = support::write_release_bundle(&deploy, ("1".repeat(64), "2".repeat(64)));
        let deployment = support::write_deployment(&deploy, &bundle, &legacy, None)
            .to_string_lossy()
            .into_owned();
        let quoted: Vec<String> = markers.iter().map(|m| format!("\"{m}\"")).collect();
        let body = format!(
            r#"runtime_args = [
    "--deployment", '{deployment}',
    "--session", "{namespace}",
    "--pipe", "{namespace}",
    "--runtime-sid", "{sid}",
    "--execd-sid", "{service}",
    "--human-pipe", "{namespace}",
    "--human-sid", "{sid}",
    "--human-account", "KR",
]
execd_args = [
    "--deployment", '{deployment}',
    "--session", "{namespace}",
    "--pipe", "{namespace}",
    "--runtime-sid", "{sid}",
    "--execd-sid", "{service}",
]
tick_ms = 50
health_interval_ms = 200
health_stale_after_ms = 4000
start_timeout_ms = 45000
stop_timeout_ms = 25000
legacy_scan_interval_ms = 500
# Inert on this machine unless a test starts its own decoy: the only
# `stock-human.exe` processes here are the ones these tests spawn.
legacy_process_images = ["stock-human"]
legacy_markers = [{markers}]
legacy_autostart_dirs = ['{autostart}']
legacy_task_store = '{task_store}'
{overrides}
"#,
            service = windows::DEDICATED_SERVICE_SID,
            markers = quoted.join(", "),
            autostart = autostart.path().display(),
            task_store = task_store.path().display(),
        );
        let config = root.path().join("stockctl.toml");
        std::fs::write(&config, body).unwrap();
        Setup {
            root,
            autostart,
            _task_store: task_store,
            namespace,
            marker: markers.first().unwrap_or(&"").to_string(),
            sid,
            config,
        }
    }

    /// A platform whose legacy scan looks only for a marker unique to this test.
    fn isolated(tag: &str) -> Setup {
        let marker = unique("legacy-marker");
        Setup::new(tag, &[&marker], "")
    }

    fn path(&self) -> &Path {
        self.root.path()
    }

    fn start(&self) -> Command {
        let mut command = Command::new(STOCKCTL);
        command
            .arg("start")
            .arg(self.path())
            .arg("--config")
            .arg(&self.config);
        command
    }

    fn run(&self, verb: &str, args: &[&str]) -> std::process::Output {
        Command::new(STOCKCTL)
            .arg(verb)
            .arg(self.path())
            .args(args)
            .output()
            .unwrap()
    }

    /// An audited operator verb (`drain`, `stop`, `reconcile`) with exactly the
    /// arguments an operator types: the human pipe of this platform and the one
    /// account it serves. The actor is not an argument — `stockctl` reads it
    /// from the OS.
    fn control(&self, verb: &str) -> std::process::Output {
        self.run(
            verb,
            &[
                "--namespace",
                &self.namespace,
                "--runtime-sid",
                &self.sid,
                "--account",
                "KR",
            ],
        )
    }

    fn document(&self, name: &str) -> Option<Value> {
        let bytes = std::fs::read(self.path().join("health").join(name)).ok()?;
        Some(serde_json::from_slice(&bytes).unwrap())
    }
}

/// A running `stockctl start`.
struct Started {
    child: Child,
    root: PathBuf,
    namespace: String,
    sid: String,
}

impl Started {
    fn spawn(setup: &Setup) -> Started {
        let child = setup
            .start()
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        Started {
            child,
            root: setup.path().to_path_buf(),
            namespace: setup.namespace.clone(),
            sid: setup.sid.clone(),
        }
    }

    fn alive(&mut self) -> bool {
        self.child.try_wait().unwrap().is_none()
    }

    /// Waits for a supervisor state that satisfies `predicate`.
    fn wait(&mut self, setup: &Setup, seconds: u64, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut last = Value::Null;
        while Instant::now() < deadline {
            if let Some(document) = setup.document("stockctl.json") {
                if predicate(&document) {
                    return document;
                }
                last = document;
            }
            if let Some(status) = self.child.try_wait().unwrap() {
                panic!("supervisor exited with {status}; last document = {last:#}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("condition not met in {seconds}s; last document = {last:#}");
    }

    fn wait_exit(&mut self, seconds: u64) -> i32 {
        let deadline = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < deadline {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().expect("Windows always reports an exit code");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("supervisor did not exit in {seconds}s");
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        if self.child.try_wait().unwrap().is_some() {
            return;
        }
        // Ask for a graceful stop before killing: a failing test must not leave
        // two services holding the temporary directory open.
        let _ = Command::new(STOCKCTL)
            .arg("stop")
            .arg(&self.root)
            .arg("--namespace")
            .arg(&self.namespace)
            .arg("--runtime-sid")
            .arg(&self.sid)
            .arg("--account")
            .arg("KR")
            .output();
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            if self.child.try_wait().unwrap().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn serving(setup: &Setup, started: &mut Started) -> Value {
    started.wait(setup, 90, |document| document["phase"] == "SERVING")
}

/// Terminates a pid without a shell, the way a crash would.
fn kill(pid: u32) {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
    // SAFETY: OpenProcess takes no pointers and reports failure with null.
    let handle = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
    assert!(!handle.is_null(), "OpenProcess({pid}) failed");
    // SAFETY: a successful OpenProcess transfers one owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    // SAFETY: the handle carries PROCESS_TERMINATE.
    assert_ne!(
        unsafe { TerminateProcess(handle.as_raw_handle(), 1) },
        0,
        "TerminateProcess({pid}) failed"
    );
}

/// Process creation time of a live pid, in Unix nanoseconds.
fn start_time_of(pid: u32) -> i64 {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: OpenProcess takes no pointers and reports failure with null.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    assert!(!handle.is_null(), "OpenProcess({pid}) failed");
    // SAFETY: a successful OpenProcess transfers one owned handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut creation = FILETIME::default();
    let mut exit = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: live handle and four writable, correctly typed outputs.
    assert_ne!(
        unsafe {
            GetProcessTimes(
                handle.as_raw_handle(),
                &mut creation,
                &mut exit,
                &mut kernel,
                &mut user,
            )
        },
        0,
        "GetProcessTimes({pid}) failed"
    );
    let ticks = (i64::from(creation.dwHighDateTime) << 32) | i64::from(creation.dwLowDateTime);
    (ticks - 116_444_736_000_000_000) * 100
}

#[test]
fn cold_boot_publishes_health_reconciles_and_stop_releases_the_directory() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-boot");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);

    // Every document exists, and each child's own words were republished intact.
    for (name, service) in [
        ("stock-runtime.json", "STOCK_RUNTIME"),
        ("stock-execd.json", "STOCK_EXECD"),
    ] {
        let document = setup.document(name).expect(name);
        assert_eq!(document["service"], service, "{document:#}");
        assert_eq!(document["supervisor"]["running"], true, "{document:#}");
        assert_eq!(
            document["supervisor"]["health_stale"], false,
            "{document:#}"
        );
        assert_eq!(document["supervisor"]["restarts"], 0, "{document:#}");
        // Every stdout line the service printed was a health snapshot.
        assert_eq!(
            document["supervisor"]["unrecognised_output"], 0,
            "{document:#}"
        );
        assert!(document["supervisor"]["pid"].is_u64(), "{document:#}");
        assert!(
            document["supervisor"]["start_time_ns"].as_i64().unwrap() > 0,
            "{document:#}"
        );
        assert_eq!(
            document["snapshot"]["execution_connected"], true,
            "{document:#}"
        );
        assert_eq!(
            document["snapshot"]["broker_write_capable"], false,
            "{document:#}"
        );
        assert_eq!(
            document["snapshot"]["new_risk_blocked"], true,
            "{document:#}"
        );
        assert!(document["snapshot"]["lease_token"].is_u64(), "{document:#}");
    }
    let overview = setup.document("stockctl.json").unwrap();
    assert_eq!(overview["legacy_daemon_detected"], false, "{overview:#}");
    assert_eq!(overview["legacy_autostart_detected"], false, "{overview:#}");
    assert_eq!(overview["fault"], Value::Null, "{overview:#}");
    assert_eq!(overview["services"][0], "STOCK_RUNTIME", "{overview:#}");
    assert_eq!(overview["services"][1], "STOCK_EXECD", "{overview:#}");

    // `health` agrees, in both shapes.
    let health = setup.run("health", &["--json"]);
    assert!(health.status.success(), "{health:?}");
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["ok"], true, "{report:#}");
    assert_eq!(report["rows"][0]["status"], "SERVING", "{report:#}");
    assert_eq!(report["rows"][1]["status"], "RUNNING", "{report:#}");
    assert_eq!(report["rows"][2]["status"], "RUNNING", "{report:#}");
    let table = setup.run("health", &[]);
    assert!(table.status.success(), "{table:?}");
    assert!(String::from_utf8_lossy(&table.stdout).contains("ok = true"));

    // The audited reconcile path, driven by stockctl instead of by hand.
    let reconcile = setup.run(
        "reconcile",
        &[
            "--namespace",
            &setup.namespace,
            "--runtime-sid",
            &setup.sid,
            "--account",
            "KR",
        ],
    );
    assert!(reconcile.status.success(), "{reconcile:?}");
    let record: Value = serde_json::from_slice(reconcile.stdout.trim_ascii()).unwrap();
    assert_eq!(record["state"], "APPLIED", "{record:#}");
    started.wait(&setup, 60, |_| {
        setup
            .document("stock-execd.json")
            .is_some_and(|document| document["snapshot"]["reconcile_requests"] == 1)
    });

    // An incomplete reconcile is refused rather than completed with a default.
    let refused = setup.run("reconcile", &["--namespace", &setup.namespace]);
    assert!(!refused.status.success(), "{refused:?}");
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains("--runtime-sid"),
        "{refused:?}"
    );

    let stop = setup.control("stop");
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);

    let overview = setup.document("stockctl.json").unwrap();
    assert_eq!(overview["phase"], "STOPPED", "{overview:#}");
    assert_eq!(overview["fault"], Value::Null, "{overview:#}");
    for name in ["stock-runtime.json", "stock-execd.json"] {
        let document = setup.document(name).unwrap();
        assert_eq!(document["supervisor"]["running"], false, "{document:#}");
        assert_eq!(
            document["supervisor"]["drain_observed"], true,
            "{document:#}"
        );
        assert_eq!(document["supervisor"]["exit_code"], 0, "{document:#}");
        assert_eq!(
            document["snapshot"]["lifecycle_state"], "STOPPED",
            "{document:#}"
        );
        // Graceful: nothing was left pending or unacknowledged.
        assert_eq!(
            document["snapshot"]["pending"]["pending_orders"], 0,
            "{document:#}"
        );
        assert_eq!(
            document["snapshot"]["pending"]["capital_reservations"], 0,
            "{document:#}"
        );
        assert_eq!(document["snapshot"]["unacked_frames"], 0, "{document:#}");
    }
    // The lock record stays behind, and `health` refuses to call this healthy.
    assert!(setup.path().join("stockctl.lock").exists());
    assert!(setup.path().join("stockctl.owner.json").exists());
    let health = setup.run("health", &["--json"]);
    assert!(
        !health.status.success(),
        "a stopped platform is not healthy"
    );
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["ok"], false, "{report:#}");
    assert_eq!(report["rows"][0]["status"], "NOT_RUNNING", "{report:#}");
}

#[test]
fn an_audited_drain_moves_both_services_out_of_service() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-drain");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);

    let drain = setup.control("drain");
    assert!(drain.status.success(), "{drain:?}");
    // The command that did it, named in the operator's own audit record.
    let line = drain
        .stdout
        .split(|byte| *byte == b'\n')
        .next()
        .expect("record line");
    let record: Value = serde_json::from_slice(line.trim_ascii()).unwrap();
    assert_eq!(record["state"], "APPLIED", "{record:#}");
    assert_eq!(record["command"]["kind"], "DRAIN", "{record:#}");
    assert_eq!(record["command"]["actor"], setup.sid, "{record:#}");
    assert!(
        record["command"]["expires_at_ns"].as_i64().unwrap()
            > record["command"]["issued_at_ns"].as_i64().unwrap(),
        "{record:#}"
    );
    assert_eq!(started.wait_exit(90), 0);

    for name in ["stock-runtime.json", "stock-execd.json"] {
        let document = setup.document(name).unwrap();
        assert_eq!(
            document["supervisor"]["drain_observed"], true,
            "{name} never reported DRAINING: {document:#}"
        );
        assert_eq!(document["supervisor"]["running"], false, "{document:#}");
    }
    // A drain is a shutdown: the §10 sequence runs to the end and the services
    // release their leases, so the supervisor has nothing left to supervise.
    let overview = setup.document("stockctl.json").unwrap();
    assert_eq!(overview["phase"], "STOPPED", "{overview:#}");
    // No file asked for this drain, and none was written to ask for it.
    assert!(!setup.path().join("control").exists());
    // The audit survives the platform it stopped.
    let commands = Connection::open_with_flags(
        setup.path().join("human.sqlite"),
        OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let (kind, actor, state): (String, String, String) = commands
        .query_row(
            "SELECT kind,issued_by,state FROM human_commands",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!((kind.as_str(), state.as_str()), ("DRAIN", "APPLIED"));
    assert_eq!(actor, setup.sid);
}

/// The boundary GPT-0052 found open: a process that can write the state
/// directory must not be able to stop the platform. Nothing here is
/// authenticated, so nothing here is obeyed.
#[test]
fn files_written_into_the_state_directory_cannot_stop_the_platform() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-file-guard");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);

    // Every shape the retired marker channel accepted, plus the one it refused.
    let control = setup.path().join("control");
    std::fs::create_dir_all(&control).unwrap();
    for (name, body) in [
        ("00000000000000000001-guard-0.json", r#"{"request":"STOP"}"#),
        (
            "00000000000000000002-guard-0.json",
            r#"{"request":"DRAIN"}"#,
        ),
        (
            "00000000000000000003-guard-0.json",
            r#"{"request":"STOP","issued_at_ns":1}"#,
        ),
    ] {
        std::fs::write(control.join(name), body).unwrap();
    }
    std::fs::write(
        setup.path().join("outside.json"),
        br#"{"request":"STOP","issued_at_ns":1}"#,
    )
    .unwrap();
    // A forged receipt cannot speak for the runtime either: the human pipe, not
    // a file, is what the runtime answers.
    std::fs::write(
        setup.path().join("human_commands.json"),
        br#"{"state":"APPLIED","command":{"kind":"STOP"}}"#,
    )
    .unwrap();

    // Long enough that several supervisor ticks and legacy rescans have run.
    std::thread::sleep(Duration::from_secs(3));
    let overview = setup.document("stockctl.json").unwrap();
    assert_eq!(overview["phase"], "SERVING", "{overview:#}");
    assert_eq!(overview["fault"], Value::Null, "{overview:#}");
    assert!(started.alive());
    for name in ["stock-runtime.json", "stock-execd.json"] {
        let document = setup.document(name).unwrap();
        assert_eq!(document["supervisor"]["running"], true, "{document:#}");
        assert_eq!(
            document["supervisor"]["drain_observed"], false,
            "{document:#}"
        );
    }
    // The files were never read, so they were never consumed either.
    for name in [
        "00000000000000000001-guard-0.json",
        "00000000000000000002-guard-0.json",
        "00000000000000000003-guard-0.json",
    ] {
        assert!(control.join(name).exists(), "{name} was consumed");
    }
    assert!(!control.join("done").exists());
    assert!(!control.join("rejected").exists());

    // The authenticated path still works on the same platform.
    let stop = setup.control("stop");
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);
}

#[test]
fn a_second_start_cannot_take_over_a_supervised_directory() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-single");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);

    let second = setup.start().output().unwrap();
    assert!(!second.status.success(), "{second:?}");
    let message = String::from_utf8_lossy(&second.stderr);
    assert!(message.contains("already supervised"), "{message}");
    // The first supervisor is untouched.
    assert!(started.alive());
    assert_eq!(setup.document("stockctl.json").unwrap()["phase"], "SERVING");

    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);
}

#[test]
fn a_crashed_supervisors_lock_is_reclaimed_but_a_live_owner_is_not_overridden() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-stale-lock");
    // 4294967295 is not a multiple of four, so it is never a Windows process id
    // and the recorded identity cannot accidentally match a live process.
    std::fs::write(
        setup.path().join("stockctl.owner.json"),
        br#"{"pid":4294967295,"start_time_ns":1,"boot_unix_ns":1}"#,
    )
    .unwrap();
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);
    let record: Value =
        serde_json::from_slice(&std::fs::read(setup.path().join("stockctl.owner.json")).unwrap())
            .unwrap();
    assert_ne!(record["pid"], 4_294_967_295_u32, "{record:#}");
    assert!(record["start_time_ns"].as_i64().unwrap() > 0, "{record:#}");
    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);

    // A record naming a process that really is alive, while the OS lock is free,
    // is a contradiction. The supervisor refuses instead of guessing which is
    // right: this test process is the live owner it names.
    let mine = json!({
        "pid": std::process::id(),
        "start_time_ns": start_time_of(std::process::id()),
        "boot_unix_ns": 1,
    });
    std::fs::write(
        setup.path().join("stockctl.owner.json"),
        serde_json::to_vec(&mine).unwrap(),
    )
    .unwrap();
    let refused = setup.start().output().unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("OS lock is free"), "{message}");
}

#[test]
fn a_crashed_execd_is_restarted_once_and_reconnects() {
    let _serial = serial();
    // The backoff has to outlast the 30s SQLite writer lease that a crash leaves
    // behind; anything shorter would only ever observe `LeaseHeld`.
    let marker = unique("legacy-marker");
    let setup = Setup::new(
        "stockctl-restart",
        &[&marker],
        "restart_limit = 1\nrestart_backoff_ms = 31000",
    );
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);

    let first = setup.document("stock-execd.json").unwrap()["supervisor"]["pid"]
        .as_u64()
        .expect("execd pid");
    kill(u32::try_from(first).unwrap());

    // Both sides, because a reconnect is only complete when both of them say so:
    // the restarted execd binds the pipe and the surviving runtime reopens it,
    // and they publish that a tick apart.
    started.wait(&setup, 150, |_| {
        setup.document("stock-execd.json").is_some_and(|document| {
            document["supervisor"]["restarts"] == 1
                && document["supervisor"]["running"] == true
                && document["snapshot"]["execution_connected"] == true
        }) && setup
            .document("stock-runtime.json")
            .is_some_and(|document| document["snapshot"]["execution_connected"] == true)
    });
    // The runtime survived the crash of its peer; only execd was restarted.
    let runtime = setup.document("stock-runtime.json").unwrap();
    assert_eq!(runtime["supervisor"]["restarts"], 0, "{runtime:#}");
    assert_eq!(runtime["supervisor"]["running"], true, "{runtime:#}");
    let execd = setup.document("stock-execd.json").unwrap();
    assert_ne!(
        execd["supervisor"]["pid"].as_u64().unwrap(),
        first,
        "{execd:#}"
    );
    let health = setup.run("health", &["--json"]);
    assert!(health.status.success(), "{health:?}");

    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);
}

#[test]
fn a_running_legacy_daemon_refuses_the_boot() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-legacy-process");
    // A long-lived process whose command line carries this platform's marker.
    // `stock-human.exe` blocks on stdin, which the test keeps open, so it is
    // still there when the scan runs.
    let decoy_root = Temp::new("stockctl-legacy-decoy");
    let mut spawned = Command::new(HUMAN)
        .arg(decoy_root.path())
        .arg(&setup.marker)
        .arg(&setup.sid)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdin = spawned.stdin.take().unwrap();
    let decoy = Reaped(spawned);

    let refused = setup.start().output().unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("legacy trading daemons"), "{message}");
    assert!(message.contains(&setup.marker), "{message}");

    let overview = setup
        .document("stockctl.json")
        .expect("a refusal is published, not only printed");
    assert_eq!(overview["phase"], "FAILED", "{overview:#}");
    assert_eq!(overview["legacy_daemon_detected"], true, "{overview:#}");
    assert_eq!(
        overview["legacy"]["daemons"][0]["marker"], setup.marker,
        "{overview:#}"
    );
    assert_eq!(
        overview["legacy"]["daemons"][0]["pid"],
        decoy.0.id(),
        "{overview:#}"
    );
    // Not one service was started.
    assert!(!setup.path().join("runtime.sqlite").exists());
    assert!(!setup.path().join("execution.sqlite").exists());
    // `health` refuses as well.
    let health = setup.run("health", &["--json"]);
    assert!(!health.status.success(), "{health:?}");
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["rows"][0]["status"], "NOT_RUNNING", "{report:#}");

    drop(stdin);
    drop(decoy);
}

#[test]
fn the_desk_boot_shortcut_is_not_a_legacy_daemon_but_a_runner_autostart_is() {
    let _serial = serial();
    // The production markers, so the distinction under test is the real one.
    let markers = [
        "stockbot.app.runner",
        "stock_analysis_worker",
        "us_shadow_runner",
        "us_order_runner",
    ];
    // `STOCKBOT Desk Boot.lnk`, with its arguments stored as UTF-16 the way a
    // shortcut stores them.
    let desk: Vec<u8> = "C:\\Windows\\pythonw.exe stock_desk.py --boot"
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();

    let setup = Setup::new("stockctl-autostart", &markers, "");
    std::fs::write(setup.autostart.path().join("STOCKBOT Desk Boot.lnk"), &desk).unwrap();
    let mut started = Started::spawn(&setup);
    let overview = serving(&setup, &mut started);
    assert_eq!(overview["legacy_autostart_detected"], false, "{overview:#}");
    assert!(
        overview["legacy"]["autostart"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{overview:#}"
    );
    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);

    // The same desk shortcut plus one retired runner, on a clean directory.
    let second = Setup::new("stockctl-autostart-fail", &markers, "");
    std::fs::write(
        second.autostart.path().join("STOCKBOT Desk Boot.lnk"),
        &desk,
    )
    .unwrap();
    std::fs::write(
        second.autostart.path().join("legacy-runner.cmd"),
        b"@echo off\r\npython -m stockbot.app.runner\r\n",
    )
    .unwrap();
    let refused = second.start().output().unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    let overview = second.document("stockctl.json").unwrap();
    assert_eq!(overview["legacy_autostart_detected"], true, "{overview:#}");
    let entries = overview["legacy"]["autostart"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{overview:#}");
    assert_eq!(entries[0]["marker"], "stockbot.app.runner", "{overview:#}");
    assert!(
        entries[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("legacy-runner.cmd"),
        "{overview:#}"
    );
}

/// `GPT-AUTO-CHECK-0056` P0-6: an autostart store that could not be enumerated is unknown,
/// not empty. The scan publishes `legacy_scan_incomplete`, the supervisor records the refusal
/// and `stockctl health` refuses — a platform may not report `SERVING` with zero exit while
/// the one question stage 95 asks has no answer.
#[test]
fn legacy_scan_unknown_is_not_serving() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-scan-unknown");
    // The scanned store lives under this platform's own directory so the test owns when it
    // stops being readable.
    let store = setup.path().join("scan-autostart");
    std::fs::create_dir(&store).unwrap();
    let body = std::fs::read_to_string(&setup.config).unwrap();
    let patched = body.replace(
        &format!(
            "legacy_autostart_dirs = ['{}']",
            setup.autostart.path().display()
        ),
        &format!("legacy_autostart_dirs = ['{}']", store.display()),
    );
    assert_ne!(patched, body, "the scanned store must be the patched one");
    std::fs::write(&setup.config, patched).unwrap();

    let mut started = Started::spawn(&setup);
    let overview = serving(&setup, &mut started);
    assert_eq!(overview["legacy_scan_incomplete"], false, "{overview:#}");
    let healthy = setup.run("health", &["--json"]);
    assert!(healthy.status.success(), "{healthy:?}");

    // The store stops being enumerable. Nothing about the machine changed except that the
    // scan can no longer answer, which is exactly the condition under test.
    std::fs::remove_dir(&store).unwrap();
    std::fs::write(&store, b"this is not a directory").unwrap();

    let overview = started.wait(&setup, 30, |document| {
        document["legacy_scan_incomplete"] == true
    });
    // Still serving, and still not green: the platform is not torn down for an unreadable
    // store, but it cannot claim the scan passed either.
    assert_eq!(overview["phase"], "SERVING", "{overview:#}");
    assert_eq!(overview["legacy_daemon_detected"], false, "{overview:#}");
    assert_eq!(overview["legacy_autostart_detected"], false, "{overview:#}");
    assert!(
        !overview["legacy"]["errors"].as_array().unwrap().is_empty(),
        "{overview:#}"
    );
    assert!(
        overview["fault"]
            .as_str()
            .is_some_and(|fault| fault.contains("unresolved")),
        "{overview:#}"
    );

    let health = setup.run("health", &["--json"]);
    assert!(
        !health.status.success(),
        "unknown legacy evidence must exit non-zero: {health:?}"
    );
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["ok"], false, "{report:#}");
    assert_eq!(report["rows"][0]["status"], "LEGACY_UNKNOWN", "{report:#}");
    let detail = report["rows"][0]["detail"].as_str().unwrap();
    assert!(detail.contains("legacy_scan_incomplete=true"), "{report:#}");
    // This platform's scheduled-task store is its own empty directory, so no definition
    // went unread and no seal was consulted. The verdict is published anyway: a document
    // that does not state it is read as `unknown`, never as clean.
    assert!(
        detail.contains("legacy_attestation=not_needed"),
        "{report:#}"
    );

    // The stop still applies and the platform still leaves cleanly; `stockctl` reports the
    // unresolved scan as a non-zero exit rather than swallowing it, which is the point.
    let stop = setup.control("stop");
    assert!(
        String::from_utf8_lossy(&stop.stdout).contains("APPLIED"),
        "{stop:?}"
    );
    assert!(!stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);
}

/// A health document that does not publish `legacy_scan_incomplete` is read as incomplete:
/// a missing field is not evidence that a scan completed.
#[test]
fn health_reads_an_absent_legacy_scan_field_as_unknown() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-scan-field");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);
    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);

    // The supervisor is gone, so its last published document stays put. Strip the field the
    // way an older or foreign writer would leave it out.
    let path = setup.path().join("health").join("stockctl.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(document["legacy_scan_incomplete"].is_boolean());
    document
        .as_object_mut()
        .unwrap()
        .remove("legacy_scan_incomplete");
    std::fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();

    let health = setup.run("health", &["--json"]);
    assert!(!health.status.success(), "{health:?}");
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert!(
        report["rows"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("legacy_scan_incomplete=true"),
        "{report:#}"
    );
}

#[test]
fn health_reports_missing_documents_instead_of_calling_them_healthy() {
    let _serial = serial();
    let root = Temp::new("stockctl-missing");
    let output = Command::new(STOCKCTL)
        .arg("health")
        .arg(root.path())
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "an empty directory is not a healthy platform"
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["ok"], false, "{report:#}");
    assert_eq!(
        report["rows"][0]["document"], "stockctl.owner.json",
        "{report:#}"
    );
    for index in 0..3 {
        assert_eq!(report["rows"][index]["status"], "MISSING", "{report:#}");
    }
    assert_eq!(report["documents"]["stockctl"], Value::Null, "{report:#}");
    assert_eq!(
        report["documents"]["stock-runtime"],
        Value::Null,
        "{report:#}"
    );
    assert_eq!(
        report["documents"]["stock-execd"],
        Value::Null,
        "{report:#}"
    );
    let table = Command::new(STOCKCTL)
        .arg("health")
        .arg(root.path())
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&table.stdout);
    assert!(text.contains("MISSING"), "{text}");
    assert!(text.contains("ok = false"), "{text}");
}

#[test]
fn an_unknown_configuration_key_fails_the_boot_before_anything_is_owned() {
    let _serial = serial();
    let root = Temp::new("stockctl-bad-config");
    let config = root.path().join("stockctl.toml");
    std::fs::write(&config, "tick_ms = 100\nrestart_limitt = 2\n").unwrap();
    let output = Command::new(STOCKCTL)
        .arg("start")
        .arg(root.path())
        .arg("--config")
        .arg(&config)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("restart_limitt"),
        "{output:?}"
    );
    assert!(!root.path().join("stockctl.lock").exists());

    // A staleness budget shorter than the heartbeat would report a healthy child
    // stale, so it is refused rather than quietly corrected.
    std::fs::write(
        &config,
        "health_interval_ms = 5000\nhealth_stale_after_ms = 1000\n",
    )
    .unwrap();
    let output = Command::new(STOCKCTL)
        .arg("start")
        .arg(root.path())
        .arg("--config")
        .arg(&config)
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("health_stale_after_ms"),
        "{output:?}"
    );
    assert!(!root.path().join("stockctl.lock").exists());
}

#[test]
fn drain_and_stop_refuse_when_no_supervisor_owns_the_directory() {
    let _serial = serial();
    let root = Temp::new("stockctl-no-owner");
    let sid = windows::current_user_sid().unwrap();
    for verb in ["drain", "stop"] {
        let output = Command::new(STOCKCTL)
            .arg(verb)
            .arg(root.path())
            .args(["--namespace", "absent-namespace"])
            .args(["--runtime-sid", &sid])
            .args(["--account", "KR"])
            .output()
            .unwrap();
        assert!(!output.status.success(), "{verb}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("no supervisor owns"),
            "{verb}: {output:?}"
        );
        // Refused before anything durable was written: no command was taken in
        // against a platform that does not exist.
        assert!(!root.path().join("human.sqlite").exists(), "{verb}");
        assert!(!root.path().join("control").exists(), "{verb}");
    }

    // The same verbs refuse an incomplete invocation rather than inventing the
    // namespace, the runtime identity or the account.
    for missing in [
        vec!["--namespace", "absent-namespace"],
        vec!["--runtime-sid", &sid],
        vec!["--account", "KR"],
    ] {
        let output = Command::new(STOCKCTL)
            .arg("stop")
            .arg(root.path())
            .args(&missing)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{missing:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("is required"),
            "{missing:?}: {output:?}"
        );
    }
}

#[test]
fn unknown_verbs_and_options_are_refused_with_the_usage() {
    let _serial = serial();
    let root = Temp::new("stockctl-usage");
    for arguments in [
        vec!["sniff".to_string(), root.path().display().to_string()],
        vec!["health".to_string()],
        vec![
            "health".to_string(),
            root.path().display().to_string(),
            "--verbose".to_string(),
            "1".to_string(),
        ],
        vec!["start".to_string(), "--config".to_string()],
    ] {
        let output = Command::new(STOCKCTL).args(&arguments).output().unwrap();
        assert!(!output.status.success(), "{arguments:?}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("stockctl"),
            "{arguments:?}: {output:?}"
        );
    }
}

#[test]
fn verify_platform_100_is_passed_through_with_its_own_failure() {
    let _serial = serial();
    let root = Temp::new("stockctl-verify");
    let output = Command::new(STOCKCTL)
        .arg("verify-platform-100")
        .arg("--")
        .arg("--bundle")
        .arg(root.path().join("absent.json"))
        .output()
        .unwrap();
    assert!(!output.status.success(), "{output:?}");
    // The message is verify_platform_100's own, not a rewrite by stockctl.
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        !message.is_empty(),
        "the underlying failure must be visible"
    );
    assert!(!message.contains("usage:\n  stockctl"), "{message}");
}

#[test]
fn a_health_document_is_written_atomically_and_is_never_half_read() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-atomic");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);
    // Read the document repeatedly while the supervisor republishes it. A
    // temp-file-and-rename publication can only ever be seen whole.
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut reads = 0_u32;
    while Instant::now() < deadline {
        let document = setup
            .document("stock-runtime.json")
            .expect("published document");
        assert_eq!(document["service"], "STOCK_RUNTIME", "{document:#}");
        reads += 1;
    }
    assert!(
        reads > 50,
        "only {reads} reads; the loop did not exercise this"
    );
    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);
    // Staging files never survive a publication. Judged once publishing has
    // stopped: while the supervisor runs, a `.tmp-` file legitimately exists for
    // the instant between its creation and the atomic rename.
    let leftovers: Vec<_> = std::fs::read_dir(setup.path().join("health"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

/// `stockctl legacy-attest`, the owner's decision of 2026-09-23 in operator form.
///
/// Task Scheduler writes a per-task DACL onto every definition it registers, so on this
/// machine 63 of 296 definitions stay unreadable even after the store folder was granted
/// read. The answer is not a hidden allow list: an administrator seals the store once, and
/// an ordinary scan may treat a refused definition as observed only while the seal still
/// accounts for exactly it. This test drives the verb over a store of its own — the real
/// `%SystemRoot%\System32\Tasks` is never touched — and holds one definition open with no
/// sharing, which is a read refusal on a file the enumeration still describes.
#[test]
fn legacy_attest_refuses_when_any_file_is_unreadable() {
    use std::os::windows::fs::OpenOptionsExt;

    let state = Temp::new("stockctl-attest-state");
    let store = Temp::new("stockctl-attest-store");
    std::fs::write(store.path().join("Readable"), b"<Task/>").unwrap();
    std::fs::write(store.path().join("Held"), b"<Task/>").unwrap();
    let config = state.path().join("stockctl.toml");
    std::fs::write(
        &config,
        format!("legacy_task_store = '{}'\n", store.path().display()),
    )
    .unwrap();
    let attest = |state: &Temp| {
        Command::new(STOCKCTL)
            .arg("legacy-attest")
            .arg(state.path())
            .arg("--config")
            .arg(&config)
            .output()
            .unwrap()
    };
    let seal = state.path().join("legacy_attestation.v1.json");

    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(store.path().join("Held"))
        .unwrap();
    let refused = attest(&state);
    assert!(!refused.status.success(), "{refused:?}");
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("1 of 2 definition(s)"), "{message}");
    assert!(message.contains("Held"), "{message}");
    assert!(message.contains("administrator"), "{message}");
    assert!(!seal.exists(), "a partial account must not be sealed");

    // With every definition readable — which is what running as an administrator buys — the
    // seal is written, and it accounts for the whole store rather than a chosen subset.
    drop(held);
    let sealed = attest(&state);
    assert!(sealed.status.success(), "{sealed:?}");
    assert!(
        String::from_utf8_lossy(&sealed.stdout).contains("sealed 2 definition(s)"),
        "{sealed:?}"
    );
    let document: Value = serde_json::from_slice(&std::fs::read(&seal).unwrap()).unwrap();
    assert_eq!(document["schema"], "legacy_attestation.v1", "{document:#}");
    assert_eq!(
        document["files"].as_array().unwrap().len(),
        2,
        "{document:#}"
    );
    assert_eq!(
        document["sealed_sha256"].as_str().map(str::len),
        Some(64),
        "{document:#}"
    );
    assert_eq!(document["task_store"], json!(store.path()), "{document:#}");

    // A definition that carries a retired-daemon marker is sealed with that verdict AND
    // reported as the refusal it is: the bytes were read, so the answer is known.
    std::fs::write(
        store.path().join("Held"),
        b"<Task><Arguments>-m stockbot.app.runner</Arguments></Task>",
    )
    .unwrap();
    let carrying = attest(&state);
    assert!(!carrying.status.success(), "{carrying:?}");
    let message = String::from_utf8_lossy(&carrying.stderr);
    assert!(message.contains("stockbot.app.runner"), "{message}");

    // Declaring `legacy_autostart_dirs` relocates the Startup-folder scan only; the
    // scheduled-task store is still observed and its seal still consulted, so the verb
    // seals under such a configuration instead of refusing (`GPT-AUTO-CHECK-0059` P0-2).
    std::fs::write(store.path().join("Held"), b"<Task/>").unwrap();
    let relocated = state.path().join("relocated.toml");
    std::fs::write(
        &relocated,
        format!(
            "legacy_autostart_dirs = ['{}']
legacy_task_store = '{}'
",
            state.path().display(),
            store.path().display()
        ),
    )
    .unwrap();
    let sealed_state = Temp::new("stockctl-attest-relocated");
    let output = Command::new(STOCKCTL)
        .arg("legacy-attest")
        .arg(sealed_state.path())
        .arg("--config")
        .arg(&relocated)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert!(
        sealed_state
            .path()
            .join("legacy_attestation.v1.json")
            .is_file(),
        "{output:?}"
    );
}
