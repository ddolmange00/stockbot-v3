//! `stockctl` against real processes on this machine.
//!
//! Every test starts the actual supervisor executable, which starts the actual
//! `stock-runtime.exe`, `stock-execd.exe` and `stock-surface.exe` — the first two
//! over real Named Pipes — and then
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
/// The read model the supervisor resolves as its own sibling. Named here so this
/// test target builds it, and asserted to be that sibling below.
const SURFACE: &str = env!("CARGO_BIN_EXE_stock-surface");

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
    "--human-account", "US",
]
execd_args = [
    "--deployment", '{deployment}',
    "--session", "{namespace}",
    "--pipe", "{namespace}",
    "--runtime-sid", "{sid}",
    "--execd-sid", "{service}",
]
# The read model serves the same deployment and takes nothing else: no pipe, no
# human pipe, no session-scoped database.
surface_args = ["--deployment", '{deployment}']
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

/// The runtime's published SLA verdict for `metric`, once there is one.
fn sla_verdict(setup: &Setup, metric: &str) -> Option<Value> {
    setup.document("sla.json").and_then(|report| {
        report["verdicts"]
            .as_array()?
            .iter()
            .find(|verdict| verdict["metric"] == metric)
            .cloned()
    })
}

/// Unix nanoseconds now.
fn unix_now_ns() -> i64 {
    i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap()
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
    assert_eq!(
        overview["services"],
        json!(["STOCK_RUNTIME", "STOCK_EXECD", "STOCK_SURFACE"]),
        "{overview:#}"
    );

    // `health` agrees, in both shapes.
    let health = setup.run("health", &["--json"]);
    assert!(health.status.success(), "{health:?}");
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["ok"], true, "{report:#}");
    assert_eq!(report["rows"][0]["status"], "SERVING", "{report:#}");
    assert_eq!(report["rows"][1]["status"], "RUNNING", "{report:#}");
    assert_eq!(report["rows"][2]["status"], "RUNNING", "{report:#}");
    // The read model declares no §8 readiness conditions, so its own state is
    // its status and it never fails the report for not being READY.
    assert_eq!(report["rows"][3]["status"], "STARTING", "{report:#}");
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

    // An account the runtime's human pipe does not serve is refused before
    // anything is taken in: the pipe answers only for its own accounts.
    let unserved = setup.run(
        "reconcile",
        &[
            "--namespace",
            &setup.namespace,
            "--runtime-sid",
            &setup.sid,
            "--account",
            "JP",
        ],
    );
    assert!(!unserved.status.success(), "{unserved:?}");

    // STOP is platform-wide: the second served account records it just as
    // well, and the whole platform goes down.
    let stop = setup.run(
        "stop",
        &[
            "--namespace",
            &setup.namespace,
            "--runtime-sid",
            &setup.sid,
            "--account",
            "US",
        ],
    );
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

/// The account brakes refuse an incomplete invocation before anything durable
/// is written: a release (`release`, `resume`) needs the revision the operator
/// read and `--confirm`, and its refusal says it is 정민님's call; a brake takes
/// no revision. The usage names the verbs and the approval rule.
#[test]
fn the_account_brakes_refuse_an_incomplete_invocation_before_anything_is_taken_in() {
    let root = Temp::new("stockctl-brake-args");
    let sid = windows::current_user_sid().unwrap();
    for (verb, extra, expect) in [
        (
            "release",
            vec!["--confirm"],
            "`--expected-revision` is required",
        ),
        (
            "resume",
            vec!["--confirm"],
            "`--expected-revision` is required",
        ),
        (
            "release",
            vec!["--expected-revision", "3"],
            "needs --confirm",
        ),
        (
            "resume",
            vec!["--expected-revision", "3"],
            "needs --confirm",
        ),
        (
            "release",
            vec!["--expected-revision", "x", "--confirm"],
            "--expected-revision `x`",
        ),
        // A complete release whose revision cannot be read is not sent.
        (
            "release",
            vec!["--expected-revision", "3", "--confirm"],
            "the control revision of KR-PAPER-1 does not read",
        ),
        ("kill", vec!["--expected-revision", "3"], "unknown option"),
        ("pause", vec!["--confirm", "yes"], "unknown option"),
        ("kill", vec!["--timeout-ms", "5"], "unknown option"),
    ] {
        let output = Command::new(STOCKCTL)
            .arg(verb)
            .arg(root.path())
            .args(["--namespace", "absent-namespace"])
            .args(["--runtime-sid", &sid])
            .args(["--account", "KR-PAPER-1"])
            .args(&extra)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{verb} {extra:?}: {output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expect), "{verb} {extra:?}: {stderr}");
        if expect == "needs --confirm" {
            assert!(stderr.contains("정민님"), "{verb}: {stderr}");
        }
        assert!(!root.path().join("human.sqlite").exists(), "{verb}");
        assert!(
            !root.path().join("runtime.sqlite").exists(),
            "{verb}: nothing created"
        );
    }
    let output = Command::new(STOCKCTL)
        .arg("sniff")
        .arg(root.path())
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    for said in [
        "stockctl kill",
        "stockctl pause",
        "stockctl release",
        "stockctl resume",
        "AGENTS.md §2",
    ] {
        assert!(stderr.contains(said), "{said}: {stderr}");
    }
}

/// The account brakes ride the audited path `reconcile` rides (`plan/LIVE.md`
/// LIVE-13: a paper account, which the desk does not address, is braked by
/// these verbs): `kill` engages the named account's own control row in
/// `runtime.sqlite` and no other account's; `release` says it is 정민님's call,
/// is refused by the ledger against a revision that moved, and with the
/// current one turns the kill off while the pause it carried stays until
/// `resume`.
#[test]
fn the_account_brakes_engage_and_release_one_account_through_the_audited_path() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-brakes");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);
    let brake = |verb: &str, account: &str, extra: &[&str]| {
        let mut args = vec![
            "--namespace",
            setup.namespace.as_str(),
            "--runtime-sid",
            setup.sid.as_str(),
            "--account",
            account,
        ];
        args.extend_from_slice(extra);
        let output = setup.run(verb, &args);
        let record: Value = serde_json::from_slice(output.stdout.trim_ascii())
            .unwrap_or_else(|_| panic!("{verb}: no record: {output:?}"));
        (output, record)
    };
    // (kill engaged, paused, revision) of `account`, or `None` without rows.
    let control = |account: &str| -> Option<(i64, bool, i64)> {
        let runtime = Connection::open_with_flags(
            setup.path().join("runtime.sqlite"),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        runtime
            .query_row(
                "SELECT k.engaged, c.paused, c.revision FROM kill_switch k \
                 JOIN human_account_control c ON c.account_id = k.account_id \
                 WHERE k.account_id = ?1",
                [account],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .ok()
    };

    // What execd's preflight reads, from the rows the runtime's apply_human
    // writes (the production reader over this very database).
    let kills = stock_host::execution::RuntimeKillReader::new(setup.path().join("runtime.sqlite"));
    let kill_of = |account: &str| stock_host::execution::KillSource::kill(&kills, account);
    assert_eq!(kill_of("KR"), stock_host::execution::KillRead::Clear);

    let (kill, record) = brake("kill", "KR", &[]);
    assert!(kill.status.success(), "{kill:?}");
    assert_eq!(record["state"], "APPLIED", "{record:#}");
    assert_eq!(record["command"]["kind"], "KILL_ACTIVATE", "{record:#}");
    assert_eq!(
        control("KR"),
        Some((1, true, 1)),
        "the kill carries the pause"
    );
    assert_eq!(control("US"), None, "another account's kill is not engaged");
    assert_eq!(
        kill_of("KR"),
        stock_host::execution::KillRead::Engaged,
        "execd reads the kill the runtime wrote"
    );
    assert_eq!(kill_of("US"), stock_host::execution::KillRead::Clear);

    // A release naming a revision that is not the one the rows state now is
    // refused before anything is sent (stockctl reads the revision — the
    // release's state refresh); the kill stays on.
    let stale = setup.run(
        "release",
        &[
            "--namespace",
            setup.namespace.as_str(),
            "--runtime-sid",
            setup.sid.as_str(),
            "--account",
            "KR",
            "--expected-revision",
            "0",
            "--confirm",
        ],
    );
    assert!(!stale.status.success(), "{stale:?}");
    assert!(
        stale.stdout.trim_ascii().is_empty(),
        "no command record: {stale:?}"
    );
    let said = String::from_utf8_lossy(&stale.stderr);
    assert!(
        said.contains("not sent") && said.contains("control revision is 1, not the stated"),
        "{stale:?}"
    );
    assert!(
        said.contains("정민님"),
        "the release says whose call it is: {stale:?}"
    );
    assert_eq!(control("KR"), Some((1, true, 1)));
    assert_eq!(kill_of("KR"), stock_host::execution::KillRead::Engaged);

    // Against the revision the operator read: the kill goes off, the pause it
    // carried stays until a resume names the next revision.
    let (release, record) = brake("release", "KR", &["--expected-revision", "1", "--confirm"]);
    assert!(release.status.success(), "{release:?}");
    assert_eq!(record["state"], "APPLIED", "{record:#}");
    assert_eq!(record["command"]["kind"], "KILL_RELEASE", "{record:#}");
    assert_eq!(control("KR"), Some((0, true, 2)));
    assert_eq!(
        kill_of("KR"),
        stock_host::execution::KillRead::Clear,
        "execd reads the release (the pause is the runtime's admission, not execd's re-check)"
    );
    let (resume, record) = brake("resume", "KR", &["--expected-revision", "2", "--confirm"]);
    assert!(resume.status.success(), "{resume:?}");
    assert_eq!(record["state"], "APPLIED", "{record:#}");
    assert_eq!(control("KR"), Some((0, false, 3)));

    // A pause is a brake of its own, on the account it names only.
    let (pause, record) = brake("pause", "US", &[]);
    assert!(pause.status.success(), "{pause:?}");
    assert_eq!(record["state"], "APPLIED", "{record:#}");
    assert_eq!(control("US"), Some((0, true, 1)));
    assert_eq!(control("KR"), Some((0, false, 3)));

    let stop = setup.control("stop");
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);
}

/// `IMP-60` §1's third service under the supervisor: `stockctl start` brings the
/// read model up after the execution pair and takes it down before them.
///
/// * start order is the supervisor's own vector — runtime, execd, then the read
///   model — proven by the `started_at_ns` it stamps on each child;
/// * the read model is gated on *serving*, never on READY, and its own document
///   is republished verbatim (`STARTING`, `readiness_declared=false`,
///   `execution_connected=false`);
/// * one audited `stop` takes all three out, each through its own §10 plan: no
///   supervisor fault, no termination, exit code 0 and a finished plan.
/// * the read model leaves **first**: its last published word is stamped before
///   execd's, because it is told to stop at the head of the sequence while the
///   core still has a drain and a settle to finish (`IMP-60` §10, *"surface 먼저
///   죽어도 core 는 계속 가능"*).
#[test]
fn cold_boot_supervises_all_three_services_and_stops_them_in_reverse() {
    let _serial = serial();
    // The default the supervisor resolves: `stock-surface.exe` beside `stockctl`.
    assert_eq!(Path::new(SURFACE).parent(), Path::new(STOCKCTL).parent());
    assert!(Path::new(SURFACE).is_file(), "{SURFACE}");

    let setup = Setup::isolated("stockctl-three");
    let mut started = Started::spawn(&setup);
    let overview = serving(&setup, &mut started);
    assert_eq!(
        overview["services"],
        json!(["STOCK_RUNTIME", "STOCK_EXECD", "STOCK_SURFACE"]),
        "{overview:#}"
    );
    let document = |name: &str| setup.document(name).expect(name);
    let started_at = |name: &str| {
        document(name)["supervisor"]["started_at_ns"]
            .as_i64()
            .expect("the supervisor stamps every child it starts")
    };
    assert!(
        started_at("stock-runtime.json") <= started_at("stock-execd.json"),
        "the runtime starts before execd"
    );
    assert!(
        started_at("stock-execd.json") <= started_at("stock-surface.json"),
        "the read model starts last"
    );

    let surface = document("stock-surface.json");
    assert_eq!(surface["service"], "STOCK_SURFACE", "{surface:#}");
    assert_eq!(surface["supervisor"]["running"], true, "{surface:#}");
    assert_eq!(surface["supervisor"]["health_stale"], false, "{surface:#}");
    assert_eq!(surface["supervisor"]["restarts"], 0, "{surface:#}");
    assert_eq!(
        surface["supervisor"]["unrecognised_output"], 0,
        "{surface:#}"
    );
    assert!(surface["supervisor"]["pid"].is_u64(), "{surface:#}");
    assert!(
        surface["supervisor"]["start_time_ns"].as_i64().unwrap() > 0,
        "{surface:#}"
    );
    // Its own words, unmodified: never READY, no transport, no broker.
    assert_eq!(
        surface["snapshot"]["lifecycle_state"], "STARTING",
        "{surface:#}"
    );
    assert_eq!(
        surface["snapshot"]["readiness_declared"], false,
        "{surface:#}"
    );
    assert_eq!(
        surface["snapshot"]["execution_connected"], false,
        "{surface:#}"
    );
    assert_eq!(
        surface["snapshot"]["broker_write_capable"], false,
        "{surface:#}"
    );
    assert_eq!(
        surface["snapshot"]["read_model_endpoint"],
        Value::Null,
        "{surface:#}"
    );

    let health = setup.run("health", &["--json"]);
    assert!(health.status.success(), "{health:?}");
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["ok"], true, "{report:#}");
    assert_eq!(
        report["rows"][3]["document"], "stock-surface.json",
        "{report:#}"
    );
    assert_eq!(report["rows"][3]["status"], "STARTING", "{report:#}");
    assert!(
        report["documents"]["stock-surface"].is_object(),
        "{report:#}"
    );

    let stop = setup.control("stop");
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);

    let overview = document("stockctl.json");
    assert_eq!(overview["phase"], "STOPPED", "{overview:#}");
    // A fault here would be a deadline waited out or a child terminated, which
    // is exactly what commanding the read model prevents.
    assert_eq!(overview["fault"], Value::Null, "{overview:#}");
    for name in [
        "stock-runtime.json",
        "stock-execd.json",
        "stock-surface.json",
    ] {
        let child = document(name);
        assert_eq!(child["supervisor"]["running"], false, "{child:#}");
        assert_eq!(child["supervisor"]["exit_code"], 0, "{child:#}");
        assert_eq!(child["supervisor"]["fault"], Value::Null, "{child:#}");
        assert_eq!(child["supervisor"]["drain_observed"], true, "{child:#}");
        assert_eq!(child["snapshot"]["lifecycle_state"], "STOPPED", "{child:#}");
    }
    // The §10 plan ran to its end rather than being cut short.
    assert_eq!(
        document("stock-surface.json")["snapshot"]["next_shutdown_step"],
        Value::Null,
        "the read model finished its own shutdown plan"
    );
    let last_word = |name: &str| {
        document(name)["supervisor"]["last_snapshot_ns"]
            .as_i64()
            .expect("every child published at least once")
    };
    assert!(
        last_word("stock-surface.json") < last_word("stock-execd.json"),
        "the read model must have finished while execd was still working: surface={} execd={}",
        last_word("stock-surface.json"),
        last_word("stock-execd.json")
    );
}

/// The collector as a supervised child: `stock-stream.exe` in its supervised
/// mode, started after the read model, published as its own health row, kept
/// up by the same restart policy, told `STOP` first and gone before the core.
///
/// Its calendar knows today and no session in reach, so it idles and never
/// opens a socket — nothing here reaches a network. The executable is the
/// sibling `stockctl` resolves by default, which `cargo test -p stock-host`
/// does not build: build it first (`cargo build -p stock-stream`).
#[test]
fn a_supervised_collector_idles_restarts_and_stops_first() {
    let _serial = serial();
    let collector_exe = Path::new(STOCKCTL).with_file_name("stock-stream.exe");
    assert!(
        collector_exe.is_file(),
        "{} is missing: run `cargo build -p stock-stream` before this golden",
        collector_exe.display()
    );
    let inputs = Temp::new("stockctl-collector-inputs");
    // An account-less paper credential that is never used: no window opens.
    let env = inputs.path().join("stream.env");
    std::fs::write(
        &env,
        "KIS_ENV=paper\nKIS_APP_KEY=not-a-key\nKIS_APP_SECRET=not-a-secret\n",
    )
    .unwrap();
    // The runtime's boot document shape, calendar section only: a KR table
    // that covers today and lists no open day, so the plan is idle and known.
    let today = chrono::DateTime::from_timestamp(
        i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs(),
        )
        .unwrap(),
        0,
    )
    .unwrap()
    .date_naive();
    let calendar = inputs.path().join("boot.json");
    std::fs::write(
        &calendar,
        serde_json::to_vec(&json!({
            "calendar": {
                "kr": {
                    "revision": "test",
                    "start": (today - chrono::Days::new(40)).to_string(),
                    "end": (today + chrono::Days::new(40)).to_string(),
                    "open_days": [],
                },
                "us_revision": "test",
            }
        }))
        .unwrap(),
    )
    .unwrap();
    let overrides = format!(
        "restart_backoff_ms = 300\n[collector]\nexe = '{}'\nargs = [\"--env-file\", '{}', \
         \"--market\", \"KR\", \"--calendar\", '{}', \"--dry-run\"]\n",
        collector_exe.display(),
        env.display(),
        calendar.display()
    );
    let marker = unique("legacy-marker");
    let setup = Setup::new("stockctl-collector", &[&marker], &overrides);
    let mut started = Started::spawn(&setup);
    let overview = serving(&setup, &mut started);
    assert_eq!(
        overview["services"],
        json!([
            "STOCK_RUNTIME",
            "STOCK_EXECD",
            "STOCK_SURFACE",
            "STOCK_STREAM"
        ]),
        "{overview:#}"
    );
    let document = |name: &str| setup.document(name).expect(name);
    let collector = document("stock-stream.json");
    assert_eq!(collector["service"], "STOCK_STREAM", "{collector:#}");
    assert_eq!(collector["supervisor"]["running"], true, "{collector:#}");
    // Logs go to stderr: every stdout line was a snapshot.
    assert_eq!(
        collector["supervisor"]["unrecognised_output"], 0,
        "{collector:#}"
    );
    assert_eq!(
        collector["snapshot"]["lifecycle_state"], "STARTING",
        "{collector:#}"
    );
    assert_eq!(
        collector["snapshot"]["collector_state"], "IDLE",
        "{collector:#}"
    );
    assert_eq!(
        collector["snapshot"]["broker_write_capable"], false,
        "{collector:#}"
    );
    assert_eq!(
        collector["snapshot"]["session"],
        Value::Null,
        "{collector:#}"
    );
    let started_at = |name: &str| {
        document(name)["supervisor"]["started_at_ns"]
            .as_i64()
            .expect("started")
    };
    assert!(
        started_at("stock-surface.json") <= started_at("stock-stream.json"),
        "the collector starts after the read model"
    );

    let report = |setup: &Setup| -> Value {
        serde_json::from_slice(&setup.run("health", &["--json"]).stdout).unwrap()
    };
    let health = report(&setup);
    assert_eq!(health["ok"], true, "{health:#}");
    assert_eq!(
        health["rows"][4]["document"], "stock-stream.json",
        "{health:#}"
    );
    assert_eq!(health["rows"][4]["status"], "IDLE", "{health:#}");

    // A crash is restarted under the same budget, and the core never noticed.
    let pid = collector["supervisor"]["pid"].as_u64().unwrap();
    kill(u32::try_from(pid).unwrap());
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let current = document("stock-stream.json");
        if current["supervisor"]["restarts"] == 1
            && current["supervisor"]["running"] == true
            && current["snapshot"]["collector_state"] == "IDLE"
        {
            break;
        }
        assert!(Instant::now() < deadline, "not restarted: {current:#}");
        assert!(
            started.alive(),
            "the supervisor must survive a collector crash"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(lock_collector_record(setup.path()).is_some());

    let stop = setup.control("stop");
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);
    let overview = document("stockctl.json");
    assert_eq!(overview["phase"], "STOPPED", "{overview:#}");
    assert_eq!(overview["fault"], Value::Null, "{overview:#}");
    let collector = document("stock-stream.json");
    assert_eq!(collector["supervisor"]["running"], false, "{collector:#}");
    assert_eq!(collector["supervisor"]["exit_code"], 0, "{collector:#}");
    assert_eq!(
        collector["supervisor"]["fault"],
        Value::Null,
        "{collector:#}"
    );
    assert_eq!(
        collector["snapshot"]["lifecycle_state"], "STOPPED",
        "{collector:#}"
    );
    let last_word = |name: &str| {
        document(name)["supervisor"]["last_snapshot_ns"]
            .as_i64()
            .expect("published")
    };
    assert!(
        last_word("stock-stream.json") < last_word("stock-execd.json"),
        "the collector is told to stop before execd finishes"
    );
}

/// The collector's reaper record, when one was written.
fn lock_collector_record(state_dir: &Path) -> Option<Value> {
    let bytes = std::fs::read(state_dir.join("stockctl.collector.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// `IMP-60` §10: *"surface 먼저 죽어도 core 는 계속 가능"*. A read model that will
/// not stay up is a failed child, not a failed platform — the core keeps serving,
/// `stockctl health` refuses to call it green, and an audited stop still works.
///
/// `restart_limit = 0` spends the budget on the first observed exit, so the
/// give-up path is reached without waiting out a restart backoff.
#[test]
fn a_read_model_that_will_not_stay_up_does_not_take_the_core_down() {
    let _serial = serial();
    let marker = unique("legacy-marker");
    let setup = Setup::new("stockctl-surface-dead", &[&marker], "restart_limit = 0");
    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);

    let pid = setup.document("stock-surface.json").unwrap()["supervisor"]["pid"]
        .as_u64()
        .expect("read model pid");
    kill(u32::try_from(pid).unwrap());

    let overview = started.wait(&setup, 60, |_| {
        setup
            .document("stock-surface.json")
            .is_some_and(|document| document["supervisor"]["running"] == false)
    });
    // The core did not follow it down, and the supervisor did not restart it.
    assert_eq!(overview["phase"], "SERVING", "{overview:#}");
    assert!(started.alive());
    let surface = setup.document("stock-surface.json").unwrap();
    assert_eq!(surface["supervisor"]["restarts"], 0, "{surface:#}");
    assert!(
        surface["supervisor"]["fault"]
            .as_str()
            .is_some_and(|fault| fault.contains("STOCK_SURFACE") && fault.contains("limit is 0")),
        "the give-up reason must be published: {surface:#}"
    );
    for name in ["stock-runtime.json", "stock-execd.json"] {
        let child = setup.document(name).unwrap();
        assert_eq!(child["supervisor"]["running"], true, "{child:#}");
        assert_eq!(child["snapshot"]["execution_connected"], true, "{child:#}");
    }

    // Not green either: the row is EXITED and carries the reason.
    let health = setup.run("health", &["--json"]);
    assert!(!health.status.success(), "{health:?}");
    let report: Value = serde_json::from_slice(&health.stdout).unwrap();
    assert_eq!(report["ok"], false, "{report:#}");
    assert_eq!(report["rows"][3]["status"], "EXITED", "{report:#}");
    assert!(
        report["rows"][3]["detail"]
            .as_str()
            .unwrap()
            .contains("limit is 0"),
        "{report:#}"
    );
    // FIX-1025 F3: the overview names it too, on the supervisor's own line.
    let overview = setup.document("stockctl.json").unwrap();
    let degraded = overview["degraded_children"].as_array().expect("published");
    assert!(
        degraded
            .iter()
            .any(|child| child["service"] == "STOCK_SURFACE" && child["exhausted"] == true),
        "{overview:#}"
    );
    assert!(
        report["rows"][0]["detail"]
            .as_str()
            .unwrap()
            .contains("degraded=STOCK_SURFACE:EXHAUSTED"),
        "{report:#}"
    );

    // FIX-1025 F5: a restart request brings it back without restarting the
    // stack; a request for execd is refused and removed.
    let execd_request = setup.path().join("stockctl.restart-stock-execd.request");
    std::fs::write(&execd_request, "stockctl test").unwrap();
    std::fs::write(
        setup.path().join("stockctl.restart-stock-surface.request"),
        "stockctl test",
    )
    .unwrap();
    started.wait(&setup, 60, |_| {
        setup
            .document("stock-surface.json")
            .is_some_and(|document| document["supervisor"]["running"] == true)
    });
    assert!(!execd_request.exists(), "the execd request is consumed");
    let execd = setup.document("stock-execd.json").unwrap();
    assert_eq!(execd["supervisor"]["restarts"], 0, "{execd:#}");
    assert_eq!(
        setup.document("stockctl.json").unwrap()["phase"],
        "SERVING"
    );

    // The audited stop still applies, and the platform still leaves cleanly.
    let stop = setup.control("stop");
    assert!(stop.status.success(), "{stop:?}");
    assert_eq!(started.wait_exit(90), 0);
    let overview = setup.document("stockctl.json").unwrap();
    assert_eq!(overview["phase"], "STOPPED", "{overview:#}");
}

/// The read model's row in `stockctl health`: `STARTING` is its honest steady
/// state and not a failure, while **absence** is one — missing, unreadable,
/// stale, exited or an unparseable state all fail the report, exactly as they do
/// for the execution pair. The asymmetry is only `execution_connected`, which the
/// read model has no machinery to report.
///
/// Judged against hand-written documents: the supervisor republishes every tick,
/// so a live platform cannot hold one doctored document still while everything
/// else stays green.
#[test]
fn surface_health_is_reported_starting_never_ready_and_missing_is_a_failure() {
    let root = Temp::new("stockctl-surface-health");
    let health = root.path().join("health");
    std::fs::create_dir(&health).unwrap();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap();
    // A live owner: this test process, named the way the supervisor names itself.
    std::fs::write(
        root.path().join("stockctl.owner.json"),
        serde_json::to_vec(&json!({
            "pid": std::process::id(),
            "start_time_ns": start_time_of(std::process::id()),
            "boot_unix_ns": now,
        }))
        .unwrap(),
    )
    .unwrap();
    let publish = |name: &str, body: &Value| {
        std::fs::write(health.join(name), serde_json::to_vec_pretty(body).unwrap()).unwrap();
    };
    publish(
        "stockctl.json",
        &json!({
            "pid": std::process::id(),
            "start_time_ns": start_time_of(std::process::id()),
            "started_at_ns": now,
            "observed_at_ns": now,
            "phase": "SERVING",
            "state_dir": root.path(),
            "health_stale_after_ms": 5_000,
            "legacy_daemon_detected": false,
            "legacy_autostart_detected": false,
            "legacy_scan_incomplete": false,
            "legacy": {"attested": {"status": "NOT_NEEDED", "files": 0}},
            "services": ["STOCK_RUNTIME", "STOCK_EXECD", "STOCK_SURFACE"],
            "fault": Value::Null,
        }),
    );
    let child = |service: &str, lifecycle: &str, connected: bool| {
        json!({
            "service": service,
            "supervisor": {
                "running": true, "health_stale": false, "restarts": 0,
                "observed_at_ns": now, "fault": Value::Null,
            },
            "snapshot": {"lifecycle_state": lifecycle, "execution_connected": connected},
        })
    };
    publish("stock-runtime.json", &child("STOCK_RUNTIME", "READY", true));
    publish("stock-execd.json", &child("STOCK_EXECD", "READY", true));
    let surface = child("STOCK_SURFACE", "STARTING", false);
    publish("stock-surface.json", &surface);

    let report = |root: &Temp| -> (bool, Value) {
        let output = Command::new(STOCKCTL)
            .arg("health")
            .arg(root.path())
            .arg("--json")
            .output()
            .unwrap();
        let document: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.success(), document)
    };

    // A `STARTING` read model with no transport is a healthy platform.
    let (green, document) = report(&root);
    assert!(green, "{document:#}");
    assert_eq!(document["ok"], true, "{document:#}");
    assert_eq!(document["rows"][3]["status"], "STARTING", "{document:#}");
    assert!(
        document["rows"][3]["detail"]
            .as_str()
            .unwrap()
            .contains("execution_connected=false"),
        "{document:#}"
    );

    // The same `execution_connected=false` on a service that owns the transport
    // is a degradation, which is why the rule is per service and not global.
    publish("stock-execd.json", &child("STOCK_EXECD", "READY", false));
    let (green, document) = report(&root);
    assert!(!green, "{document:#}");
    assert_eq!(document["rows"][2]["status"], "DEGRADED", "{document:#}");
    publish("stock-execd.json", &child("STOCK_EXECD", "READY", true));

    // Absence, in each shape the reader can meet it.
    for (label, doctored, expected) in [
        ("missing", Value::Null, "MISSING"),
        (
            "stale",
            {
                let mut stale = surface.clone();
                stale["supervisor"]["health_stale"] = json!(true);
                stale
            },
            "STALE",
        ),
        (
            "exited",
            {
                let mut exited = surface.clone();
                exited["supervisor"]["running"] = json!(false);
                exited
            },
            "EXITED",
        ),
        (
            "no snapshot",
            {
                let mut silent = surface.clone();
                silent["snapshot"] = Value::Null;
                silent
            },
            "NO_SNAPSHOT",
        ),
        (
            "unknown state",
            {
                let mut invented = surface.clone();
                invented["snapshot"]["lifecycle_state"] = json!("SERVING");
                invented
            },
            "UNKNOWN_STATE",
        ),
    ] {
        if doctored.is_null() {
            std::fs::remove_file(health.join("stock-surface.json")).unwrap();
        } else {
            publish("stock-surface.json", &doctored);
        }
        let (green, document) = report(&root);
        assert!(!green, "{label} must fail the report: {document:#}");
        assert_eq!(document["ok"], false, "{label}: {document:#}");
        assert_eq!(
            document["rows"][3]["status"], expected,
            "{label}: {document:#}"
        );
    }
}

/// GPT-AUTO-CHECK A-0070/B-0072: `stockctl health` is green only while every
/// supervised child is actually serving. A parsed state is not enough: a read
/// model that is recovering, degraded, draining or stopped, a runtime or execd
/// that lost a condition or is leaving, and a collector whose feed is not
/// delivering all fail the report — each with its own state as the status, so
/// the operator reads why.
///
/// Hand-written documents, for the reason given above.
#[test]
fn health_is_green_only_while_every_child_serves() {
    let root = Temp::new("stockctl-serving-health");
    let health = root.path().join("health");
    std::fs::create_dir(&health).unwrap();
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
    )
    .unwrap();
    std::fs::write(
        root.path().join("stockctl.owner.json"),
        serde_json::to_vec(&json!({
            "pid": std::process::id(),
            "start_time_ns": start_time_of(std::process::id()),
            "boot_unix_ns": now,
        }))
        .unwrap(),
    )
    .unwrap();
    let publish = |name: &str, body: &Value| {
        std::fs::write(health.join(name), serde_json::to_vec_pretty(body).unwrap()).unwrap();
    };
    publish(
        "stockctl.json",
        &json!({
            "pid": std::process::id(),
            "start_time_ns": start_time_of(std::process::id()),
            "started_at_ns": now,
            "observed_at_ns": now,
            "phase": "SERVING",
            "state_dir": root.path(),
            "health_stale_after_ms": 5_000,
            "legacy_daemon_detected": false,
            "legacy_autostart_detected": false,
            "legacy_scan_incomplete": false,
            "legacy": {"attested": {"status": "NOT_NEEDED", "files": 0}},
            "services": ["STOCK_RUNTIME", "STOCK_EXECD", "STOCK_SURFACE", "STOCK_STREAM"],
            "fault": Value::Null,
        }),
    );
    let child = |service: &str, snapshot: Value| {
        json!({
            "service": service,
            "supervisor": {
                "running": true, "health_stale": false, "restarts": 0,
                "observed_at_ns": now, "fault": Value::Null,
            },
            "snapshot": snapshot,
        })
    };
    let service = |service: &str, lifecycle: &str, connected: bool| {
        child(
            service,
            json!({"lifecycle_state": lifecycle, "execution_connected": connected}),
        )
    };
    let collector = |lifecycle: &str, state: Option<&str>| {
        child(
            "STOCK_STREAM",
            json!({
                "service": "STOCK_STREAM", "lifecycle_state": lifecycle,
                "readiness_declared": false, "execution_connected": false,
                "collector_state": state,
            }),
        )
    };
    let report = |root: &Temp| -> (bool, Value) {
        let output = Command::new(STOCKCTL)
            .arg("health")
            .arg(root.path())
            .arg("--json")
            .output()
            .unwrap();
        let document: Value = serde_json::from_slice(&output.stdout).unwrap();
        (output.status.success(), document)
    };
    let green = || {
        publish(
            "stock-runtime.json",
            &service("STOCK_RUNTIME", "RECOVERING", true),
        );
        publish(
            "stock-execd.json",
            &service("STOCK_EXECD", "STARTING", true),
        );
        publish(
            "stock-surface.json",
            &service("STOCK_SURFACE", "STARTING", false),
        );
        publish("stock-stream.json", &collector("STARTING", Some("IDLE")));
    };

    // The baseline: every child serving, the collector idle between sessions.
    green();
    let (ok, document) = report(&root);
    assert!(ok, "{document:#}");
    assert_eq!(document["rows"][1]["status"], "RUNNING", "{document:#}");
    assert_eq!(document["rows"][4]["document"], "stock-stream.json");
    assert_eq!(document["rows"][4]["status"], "IDLE", "{document:#}");
    publish(
        "stock-stream.json",
        &collector("STARTING", Some("STREAMING")),
    );
    assert!(report(&root).0, "a streaming collector serves");

    // One child at a time out of service; everything else stays green.
    let cases: Vec<(&str, &str, Value, &str)> = vec![
        (
            "surface recovering",
            "stock-surface.json",
            service("STOCK_SURFACE", "RECOVERING", false),
            "RECOVERING",
        ),
        (
            "surface degraded",
            "stock-surface.json",
            service("STOCK_SURFACE", "DEGRADED", false),
            "DEGRADED",
        ),
        (
            "surface draining",
            "stock-surface.json",
            service("STOCK_SURFACE", "DRAINING", false),
            "DRAINING",
        ),
        (
            "surface stopped",
            "stock-surface.json",
            service("STOCK_SURFACE", "STOPPED", false),
            "STOPPED",
        ),
        (
            "surface ready without declared readiness",
            "stock-surface.json",
            service("STOCK_SURFACE", "READY", false),
            "READY",
        ),
        (
            "runtime degraded",
            "stock-runtime.json",
            service("STOCK_RUNTIME", "DEGRADED", true),
            "DEGRADED",
        ),
        (
            "runtime draining",
            "stock-runtime.json",
            service("STOCK_RUNTIME", "DRAINING", true),
            "DRAINING",
        ),
        (
            "runtime stopped",
            "stock-runtime.json",
            service("STOCK_RUNTIME", "STOPPED", true),
            "STOPPED",
        ),
        (
            "execd draining",
            "stock-execd.json",
            service("STOCK_EXECD", "DRAINING", true),
            "DRAINING",
        ),
        (
            "execd stopped",
            "stock-execd.json",
            service("STOCK_EXECD", "STOPPED", true),
            "STOPPED",
        ),
        (
            "collector feed stale",
            "stock-stream.json",
            collector("STARTING", Some("FEED_STALE")),
            "FEED_STALE",
        ),
        (
            "collector without demand",
            "stock-stream.json",
            collector("STARTING", Some("DEMAND_MISSING")),
            "DEMAND_MISSING",
        ),
        (
            "collector capacity breach",
            "stock-stream.json",
            collector("STARTING", Some("CAPACITY_BREACH")),
            "CAPACITY_BREACH",
        ),
        (
            "collector calendar blind",
            "stock-stream.json",
            collector("STARTING", Some("CALENDAR_UNKNOWN")),
            "CALENDAR_UNKNOWN",
        ),
        (
            "collector without a verdict",
            "stock-stream.json",
            collector("STARTING", None),
            "NO_COLLECTOR_STATE",
        ),
        (
            "collector draining",
            "stock-stream.json",
            collector("DRAINING", Some("IDLE")),
            "DRAINING",
        ),
    ];
    let row = |name: &str| match name {
        "stock-runtime.json" => 1,
        "stock-execd.json" => 2,
        "stock-surface.json" => 3,
        _ => 4,
    };
    for (label, name, body, expected) in cases {
        green();
        publish(name, &body);
        let (ok, document) = report(&root);
        assert!(!ok, "{label} must fail the report: {document:#}");
        assert_eq!(document["ok"], false, "{label}: {document:#}");
        assert_eq!(
            document["rows"][row(name)]["status"],
            expected,
            "{label}: {document:#}"
        );
    }

    // The read model's READY is green only where readiness is declared.
    green();
    publish(
        "stock-surface.json",
        &child(
            "STOCK_SURFACE",
            json!({"lifecycle_state": "READY", "readiness_declared": true,
                   "execution_connected": false}),
        ),
    );
    assert!(report(&root).0, "a declared-ready read model serves");

    // A collector the supervisor manages is judged even when it published
    // nothing: absence is not health.
    green();
    std::fs::remove_file(health.join("stock-stream.json")).unwrap();
    let (ok, document) = report(&root);
    assert!(!ok, "{document:#}");
    assert_eq!(document["rows"][4]["status"], "MISSING", "{document:#}");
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
    // OPS-15: the never-reset count beside the budget count, and the runtime's
    // SLA report reads it from the supervisor that parents it — the restart
    // the runtime survived is a measured RESTARTS breach, with its producer.
    assert_eq!(execd["supervisor"]["restarts_total"], 1, "{execd:#}");
    assert_eq!(runtime["supervisor"]["restarts_total"], 0, "{runtime:#}");
    let restarts = |setup: &Setup| {
        setup.document("sla.json").and_then(|report| {
            report["verdicts"]
                .as_array()?
                .iter()
                .find(|verdict| verdict["metric"] == "RESTARTS")
                .cloned()
        })
    };
    started.wait(&setup, 150, |_| {
        restarts(&setup).is_some_and(|verdict| verdict["observed"] == 1)
    });
    let verdict = restarts(&setup).unwrap();
    assert_eq!(verdict["status"], "FAIL", "{verdict:#}");
    assert!(verdict["producer"].is_string(), "{verdict:#}");
    // OPS-15, the clean side: a supervisor that inherited no leftover child
    // counts zero orphans, and two execd processes that never saw a second
    // broker order id publish zero duplicates between them. Both are measured
    // zeros with their producers, not absent axes.
    let overview = setup.document("stockctl.json").unwrap();
    assert_eq!(overview["orphan_count"], 0, "{overview:#}");
    assert_eq!(overview["orphans"], json!([]), "{overview:#}");
    let execd = setup.document("stock-execd.json").unwrap();
    assert_eq!(execd["snapshot"]["duplicate_orders"], 0, "{execd:#}");
    started.wait(&setup, 150, |_| {
        ["ORPHAN_COUNT", "DUPLICATE_ORDERS"].iter().all(|metric| {
            sla_verdict(&setup, metric).is_some_and(|verdict| verdict["status"] == "PASS")
        })
    });
    for metric in ["ORPHAN_COUNT", "DUPLICATE_ORDERS"] {
        let verdict = sla_verdict(&setup, metric).unwrap();
        assert_eq!(verdict["observed"], 0, "{verdict:#}");
        assert!(verdict["producer"].is_string(), "{verdict:#}");
    }
    let health = setup.run("health", &["--json"]);
    assert!(health.status.success(), "{health:?}");

    assert!(setup.control("stop").status.success());
    assert_eq!(started.wait_exit(90), 0);
}

/// A child a crashed supervisor left behind, still running: the boot reaper
/// keeps it while its lease is live, and from then on the new supervisor
/// judges it on its health cadence with the reaper's own rule — and only
/// counts it. Once the lease has expired it is an orphan in `stockctl.json`
/// and a measured ORPHAN_COUNT breach in the runtime's SLA report, and it is
/// still alive: detection signals nothing. When it exits the reading goes
/// back to zero.
#[test]
fn an_orphan_a_dead_supervisor_left_is_counted_and_never_signalled() {
    let _serial = serial();
    let setup = Setup::isolated("stockctl-orphan");
    // The leftover: a real process that lives long enough, and that nothing
    // in this platform would ever start.
    let mut leftover = Reaped(
        Command::new("ping")
            .args(["-n", "600", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let pid = leftover.0.id();
    // A crashed supervisor's files: an owner that is not alive (never a
    // Windows pid, as in the stale-lock test) and the child it recorded, heard
    // from just now, so the boot reaper keeps it inside its lease.
    std::fs::write(
        setup.path().join("stockctl.owner.json"),
        br#"{"pid":4294967295,"start_time_ns":1,"boot_unix_ns":1}"#,
    )
    .unwrap();
    let heartbeat_ns = unix_now_ns();
    let children = json!([{
        "owner_service": "STOCK_SURFACE",
        "pid": pid,
        "start_time_ns": start_time_of(pid),
        "lease_id": "stockctl-4294967295-STOCK_SURFACE",
        "heartbeat_ns": heartbeat_ns,
        "command_hash": "0".repeat(64),
    }]);
    std::fs::write(
        setup.path().join("stockctl.children.json"),
        serde_json::to_vec(&children).unwrap(),
    )
    .unwrap();

    let mut started = Started::spawn(&setup);
    serving(&setup, &mut started);
    let overview = started.wait(&setup, 120, |document| document["orphan_count"] == 1);
    // Not before its lease expired: a leftover inside it is kept, as the boot
    // reaper keeps it.
    assert!(
        unix_now_ns() - heartbeat_ns > 30_000_000_000,
        "counted inside the lease: {overview:#}"
    );
    let line = overview["orphans"][0].as_str().unwrap_or_default();
    assert!(
        line.contains(&format!("pid {pid}")) && line.contains("ORPHAN"),
        "{overview:#}"
    );
    assert!(
        leftover.0.try_wait().unwrap().is_none(),
        "detection must not signal the leftover"
    );
    started.wait(&setup, 150, |_| {
        sla_verdict(&setup, "ORPHAN_COUNT").is_some_and(|verdict| verdict["observed"] == 1)
    });
    let verdict = sla_verdict(&setup, "ORPHAN_COUNT").unwrap();
    assert_eq!(verdict["status"], "FAIL", "{verdict:#}");
    assert_eq!(verdict["budget"], 0, "{verdict:#}");
    assert!(verdict["producer"].is_string(), "{verdict:#}");
    assert!(
        leftover.0.try_wait().unwrap().is_none(),
        "still alive after being sampled"
    );

    // The leftover exits: the reading is of now, not of the past.
    leftover.0.kill().unwrap();
    leftover.0.wait().unwrap();
    let overview = started.wait(&setup, 30, |document| document["orphan_count"] == 0);
    assert_eq!(overview["orphans"], json!([]), "{overview:#}");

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

/// Owner decision 7: a platform whose `stockctl.toml` adopts execd
/// (`[execd_task]`, an isolated deployment) and whose task is not registered
/// does not boot, as a platform whose execd does not start does not: the
/// runtime comes up, the task's run fails, the boot is refused with
/// `PAPER_EXECD_TASK_RUN_FAILED` and `schtasks`' own answer, the runtime is
/// stopped and `stockctl` exits non-zero; execd's health row names its task.
/// It runs `schtasks /Run` against a task name no machine has (nothing is
/// registered, run or changed).
#[test]
fn an_unregistered_execd_task_refuses_the_boot_with_its_code() {
    let _serial = serial();
    let marker = unique("legacy-marker");
    let execd_state = Temp::new("stockctl-execd-task-state");
    let task = format!("\\STOCK-TEST\\{}", unique("no-such-paper-execd"));
    let setup = Setup::new(
        "stockctl-execd-task",
        &[&marker],
        &format!(
            "execd_state_dir = '{state}'\n\n[execd_task]\ntask = '{task}'\n\
             pipe_namespace = '{namespace}'\nsid = '{sid}'\n",
            state = execd_state.path().display(),
            namespace = unique("stockctl-execd-task-ns"),
            sid = windows::DEDICATED_SERVICE_SID,
        ),
    );
    let refused = setup.start().output().unwrap();
    assert!(!refused.status.success(), "{refused:?}");
    let message = String::from_utf8_lossy(&refused.stderr);
    assert!(message.contains("PAPER_EXECD_TASK_RUN_FAILED"), "{message}");
    let overview = setup
        .document("stockctl.json")
        .expect("a refusal is published, not only printed");
    assert_eq!(overview["phase"], "FAILED", "{overview:#}");
    let fault = overview["fault"].as_str().unwrap_or_default();
    assert!(
        fault.starts_with("PAPER_EXECD_TASK_RUN_FAILED") && fault.contains(&task),
        "{overview:#}"
    );
    // Execd's row: adopted through its task, never started by this supervisor.
    let execd = setup.document("stock-execd.json").expect("execd's row");
    assert_eq!(execd["supervisor"]["adopted"]["task"], task, "{execd:#}");
    assert_eq!(execd["supervisor"]["running"], false, "{execd:#}");
    assert_eq!(execd["supervisor"]["pid"], Value::Null, "{execd:#}");
    // The runtime was started first and stopped with the refused boot.
    let runtime = setup
        .document("stock-runtime.json")
        .expect("the runtime's row");
    assert_eq!(runtime["supervisor"]["running"], false, "{runtime:#}");
    // Before its task was run, stockctl handed the execd its cold-boot
    // inventory (`supervisor::handoff`): taken against the runtime's deployment
    // with the services' own function, complete, this host's, in the runtime's
    // state directory and never in execd's own.
    let handed: Value = serde_json::from_slice(
        &std::fs::read(stock_host::supervisor::handoff::path(setup.path()))
            .expect("handed down before the task's run"),
    )
    .unwrap();
    assert_eq!(
        handed["schema"],
        stock_host::supervisor::handoff::SCHEMA,
        "{handed:#}"
    );
    assert_eq!(handed["inventory"]["complete"], true, "{handed:#}");
    assert_eq!(
        handed["inventory"]["old_autostart_enabled"], false,
        "{handed:#}"
    );
    assert!(
        handed["host_fingerprint"]
            .as_str()
            .is_some_and(|host| !host.is_empty()),
        "{handed:#}"
    );
    assert!(
        !stock_host::supervisor::handoff::path(execd_state.path()).exists(),
        "never in execd's own directory"
    );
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
    for index in 0..4 {
        assert_eq!(report["rows"][index]["status"], "MISSING", "{report:#}");
    }
    for document in ["stockctl", "stock-runtime", "stock-execd", "stock-surface"] {
        assert_eq!(report["documents"][document], Value::Null, "{report:#}");
    }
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
