//! The cutover gate: a live legacy daemon, an autostart residue or unflat legacy holdings must
//! refuse BEFORE the authority marker (which latches the Python fence) is written.
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};

use stock_host::cutover::{Deployment, directory_references, legacy_open_positions};
use stock_host::safety::RUST_MARKER;
use stock_runtime::lifecycle::ServiceKind as K;

#[path = "support/deployment.rs"]
mod support;

const NOW_NS: i64 = 1_800_000_000_000_000_000;

/// The inventory observes the whole machine, and an interpreter that is being killed reports an
/// unreadable image — which this gate must treat as a legacy candidate. Tests that take a
/// snapshot therefore run one at a time instead of racing each other's daemons.
fn serial() -> MutexGuard<'static, ()> {
    static SERIAL: Mutex<()> = Mutex::new(());
    SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "host-cutover-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(&self.0).unwrap();
    }
}

/// A child process that is killed even when an assertion unwinds.
struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Fixture {
    temp: Temp,
    legacy: PathBuf,
    deployment: PathBuf,
}

impl Fixture {
    fn new(rollback: Option<u64>) -> Self {
        let temp = Temp::new();
        let legacy = support::empty_legacy_root(&temp.0);
        let bundle = support::write_release_bundle(&temp.0, ("1".repeat(64), "2".repeat(64)));
        let deployment = support::write_deployment(&temp.0, &bundle, &legacy, rollback);
        Self {
            temp,
            legacy,
            deployment,
        }
    }

    fn load(&self) -> Deployment {
        Deployment::load(&self.temp.0, &self.temp.0, &self.deployment, K::Runtime).unwrap()
    }

    fn marker(&self) -> PathBuf {
        self.temp.0.join(RUST_MARKER)
    }
}

/// The legacy tree is the needle of every cutover gate. A manifest whose `legacy_root`
/// does not resolve must be refused at load: with a missing needle every gate would pass
/// and the marker would land on top of a live legacy daemon.
#[test]
fn a_manifest_whose_legacy_root_does_not_resolve_is_refused_before_any_gate() {
    let _serial = serial();
    let temp = Temp::new();
    let bundle = support::write_release_bundle(&temp.0, ("1".repeat(64), "2".repeat(64)));
    let missing = temp.0.join("legacy-that-was-never-mounted");
    let deployment = support::write_deployment(&temp.0, &bundle, &missing, None);
    let refused = Deployment::load(&temp.0, &temp.0, &deployment, K::Runtime)
        .err()
        .map(|error| error.to_string());
    assert!(
        refused
            .as_deref()
            .is_some_and(|reason| reason.contains("legacy_root")),
        "{refused:?}"
    );
    assert!(!temp.0.join(RUST_MARKER).exists());
}

#[test]
fn clean_deployment_cuts_over_once_and_repeats_without_rewriting() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    let deployment = fixture.load();
    deployment.cutover(NOW_NS).unwrap();
    let body = fs::read(fixture.marker()).unwrap();
    deployment
        .cutover(NOW_NS + 1)
        .expect("an already cut over root is a no-op");
    assert_eq!(fs::read(fixture.marker()).unwrap(), body);
    assert!(String::from_utf8_lossy(&body).contains("NO_PYTHON_FALLBACK"));
}

#[test]
fn a_live_interpreter_inside_the_legacy_deployment_refuses_before_the_marker() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    let interpreter = fixture.legacy.join(".venv/Scripts/python.exe");
    let shell = PathBuf::from(std::env::var_os("SYSTEMROOT").unwrap()).join("System32/cmd.exe");
    fs::copy(&shell, &interpreter).unwrap();
    // `pause` blocks on a piped stdin that is never closed, so the daemon stays alive.
    let _daemon = Daemon(
        Command::new(&interpreter)
            .args(["/c", "pause"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deployment = fixture.load();
    let mut refused = None;
    // The snapshot is taken inside `cutover`; give the spawned image a moment to appear.
    for _ in 0..50 {
        match deployment.cutover(NOW_NS) {
            Err(error) => {
                refused = Some(error.to_string());
                break;
            }
            Ok(()) => std::thread::sleep(std::time::Duration::from_millis(40)),
        }
    }
    assert_eq!(
        refused.as_deref(),
        Some("host contract: old Python daemon count must be zero")
    );
    assert!(
        !fixture.marker().exists(),
        "a refused cutover writes nothing"
    );
}

#[test]
fn a_live_pid_recorded_by_the_legacy_runner_refuses_even_outside_the_tree() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    // This test process: alive, not one of our service images, exactly what a stale-but-running
    // legacy runner looks like from the manifest's point of view.
    fs::write(
        fixture.temp.0.join("active_runtime.json"),
        format!(
            "{{\"schema\":\"active_runtime.v2\",\"pid\":{}}}",
            std::process::id()
        ),
    )
    .unwrap();
    let error = fixture.load().cutover(NOW_NS).unwrap_err();
    assert_eq!(
        error.to_string(),
        "host contract: old Python daemon count must be zero"
    );
    assert!(!fixture.marker().exists());
}

#[test]
fn an_unparsable_legacy_manifest_refuses_instead_of_reading_as_absent() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    fs::write(fixture.temp.0.join("active_runtime.json"), b"{not json").unwrap();
    let error = fixture.load().cutover(NOW_NS).unwrap_err();
    assert_eq!(
        error.to_string(),
        "host contract: legacy active_runtime.json is unparsable"
    );
    assert!(!fixture.marker().exists());
}

#[test]
fn legacy_holdings_and_in_flight_buys_refuse_cutover_per_mode_partition() {
    let _serial = serial();
    for (partition, field) in [
        ("", "positions"),
        ("shadow", "open_buys"),
        ("live", "positions"),
    ] {
        let fixture = Fixture::new(None);
        let directory = if partition.is_empty() {
            fixture.temp.0.clone()
        } else {
            let directory = fixture.temp.0.join(partition);
            fs::create_dir(&directory).unwrap();
            directory
        };
        fs::write(
            directory.join("runtime_state.json"),
            format!("{{\"version\":3,\"{field}\":{{\"005930|S04\":{{\"qty\":10}}}}}}"),
        )
        .unwrap();
        assert_eq!(legacy_open_positions(&fixture.temp.0).unwrap(), 1);
        let error = fixture.load().cutover(NOW_NS).unwrap_err();
        assert_eq!(
            error.to_string(),
            "host contract: legacy holdings are not flat; hand the positions over before cutover"
        );
        assert!(!fixture.marker().exists());
    }
}

#[test]
fn an_unparsable_legacy_state_file_is_never_counted_as_flat() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    fs::write(
        fixture.temp.0.join("runtime_state.json"),
        b"{\"positions\": [\"list\"]",
    )
    .unwrap();
    assert!(legacy_open_positions(&fixture.temp.0).is_err());
    assert!(fixture.load().cutover(NOW_NS).is_err());
    assert!(!fixture.marker().exists());
    fs::write(
        fixture.temp.0.join("runtime_state.json"),
        b"{\"positions\": [\"list\"]}",
    )
    .unwrap();
    assert!(
        legacy_open_positions(&fixture.temp.0).is_err(),
        "a non-object holdings map"
    );
}

#[test]
fn an_absent_legacy_state_file_is_flat() {
    let fixture = Fixture::new(None);
    assert_eq!(legacy_open_positions(&fixture.temp.0).unwrap(), 0);
    fs::write(
        fixture.temp.0.join("runtime_state.json"),
        b"{\"version\":3,\"positions\":{}}",
    )
    .unwrap();
    assert_eq!(legacy_open_positions(&fixture.temp.0).unwrap(), 0);
}

#[test]
fn a_startup_entry_pointing_at_the_legacy_deployment_is_observed_in_both_encodings() {
    let temp = Temp::new();
    let legacy = temp.0.join("stockbot-deployment");
    fs::create_dir(&legacy).unwrap();
    let startup = temp.0.join("Startup");
    fs::create_dir(&startup).unwrap();
    assert!(!directory_references(&startup, &legacy).unwrap());
    // A Windows shortcut stores its target as UTF-16; a .cmd stub stores it as bytes.
    let target = legacy.join("scripts/restart_bot.py");
    fs::write(
        startup.join("desk.lnk"),
        target
            .to_string_lossy()
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>(),
    )
    .unwrap();
    assert!(directory_references(&startup, &legacy).unwrap());
    // The inventory hands over a canonicalized root (`\\?\C:\...` on Windows) while a shortcut
    // stores the plain path: both spellings must match the same deployment.
    assert!(directory_references(&startup, &fs::canonicalize(&legacy).unwrap()).unwrap());
    fs::remove_file(startup.join("desk.lnk")).unwrap();
    fs::write(
        startup.join("desk.cmd"),
        format!("start {}", target.display()),
    )
    .unwrap();
    assert!(directory_references(&startup, &legacy).unwrap());
    assert!(!directory_references(&startup, &temp.0.join("other-deployment")).unwrap());
    assert!(!directory_references(&temp.0.join("absent"), &legacy).unwrap());
}

#[test]
fn deployment_documents_out_of_contract_are_refused_before_any_observation() {
    let fixture = Fixture::new(None);
    let bundle = fixture.temp.0.join("release-bundle.json");
    let cases: [(&str, serde_json::Value); 5] = [
        ("schema", serde_json::json!("host_deployment.v2")),
        ("minimum_disk_bytes", serde_json::json!(0)),
        ("observation_max_age_ns", serde_json::json!(0)),
        (
            "credentials",
            serde_json::json!({"broker_owner": "STOCK_RUNTIME",
                "runtime_has_broker_credentials": true,
                "surface_has_broker_credentials": false, "isolated_service_identity": true}),
        ),
        ("release_bundle", serde_json::json!("absent-manifest.json")),
    ];
    for (field, value) in cases {
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
        document[field] = value;
        let path = fixture.temp.0.join("broken-deployment.json");
        fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        assert!(
            Deployment::load(&fixture.temp.0, &fixture.temp.0, &path, K::Runtime).is_err(),
            "{field}"
        );
    }
    // An unknown field is a refusal too: a typo must not read as a default.
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
    document["minimum_disc_bytes"] = serde_json::json!(1);
    let path = fixture.temp.0.join("typo-deployment.json");
    fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
    assert!(Deployment::load(&fixture.temp.0, &fixture.temp.0, &path, K::Runtime).is_err());
    assert!(bundle.exists());
}

#[test]
fn a_clean_sample_reports_measured_disk_and_the_selected_bundle() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    let deployment = fixture.load();
    let observation = deployment.observe(NOW_NS, false, true).unwrap();
    assert_eq!(observation.compatibility, deployment.compatibility());
    assert!(
        observation
            .available_disk_bytes
            .is_some_and(|free| free > 0)
    );
    assert_eq!(observation.minimum_disk_bytes, 1_024);
    assert!(observation.database_integrity_ok);
    // Runtime health IS the execution peer connection, so a disconnected sample cannot verify.
    assert!(!observation.execution_service_healthy);
    assert!(
        observation
            .verify(&deployment.compatibility(), NOW_NS, 60_000_000_000)
            .is_err()
    );
    let connected = deployment.observe(NOW_NS, true, true).unwrap();
    connected
        .verify(&deployment.compatibility(), NOW_NS, 60_000_000_000)
        .unwrap();
    // Stale evidence never passes, however clean the sample was when it was taken.
    assert!(
        connected
            .verify(
                &deployment.compatibility(),
                NOW_NS + 60_000_000_001,
                60_000_000_000
            )
            .is_err()
    );
    assert!(
        !deployment
            .observe(NOW_NS, true, false)
            .unwrap()
            .database_integrity_ok
    );
}
