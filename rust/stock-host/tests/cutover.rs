//! The cutover gate: a live legacy daemon, an autostart residue or unflat legacy holdings must
//! refuse BEFORE the authority marker (which latches the Python fence) is written.
use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use stock_host::cutover::{Deployment, directory_references, legacy_open_positions};
use stock_host::safety::RUST_MARKER;
use stock_runtime::lifecycle::ServiceKind as K;

#[path = "support/deployment.rs"]
mod support;

const NOW_NS: i64 = 1_800_000_000_000_000_000;

/// The inventory observes the whole machine, and an interpreter that is being killed reports an
/// unreadable image — which this gate must treat as a legacy candidate. Tests that take a
/// snapshot therefore run one at a time instead of racing each other's daemons.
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

/// The bundle `support::write_release_bundle` names.
const PREVIOUS_BUNDLE: &str = "rb-host-deployment";
/// The revision a rollback fixture restores.
const ROLLBACK_REVISION: u64 = 7;

impl Fixture {
    /// Loads this deployment with `receipt` attached, addressed by its own digest.
    fn with_receipt(&self, tag: &str, receipt: &serde_json::Value) -> Deployment {
        let path = self.temp.0.join(format!("rollback-receipt-{tag}.json"));
        fs::write(&path, serde_json::to_vec_pretty(receipt).unwrap()).unwrap();
        self.attach(
            tag,
            Some(serde_json::json!({
                "path": path, "sha256": support::sha256_of(&path)
            })),
        )
    }

    /// Loads this deployment with an arbitrary `rollback_receipt` value (or none).
    fn attach(&self, tag: &str, reference: Option<serde_json::Value>) -> Deployment {
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&self.deployment).unwrap()).unwrap();
        if let Some(reference) = reference {
            document["rollback_receipt"] = reference;
        }
        let path = self.temp.0.join(format!("deployment-{tag}.json"));
        fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        Deployment::load(&self.temp.0, &self.temp.0, &path, K::Runtime).unwrap()
    }
}

/// §3's seven steps in order, each with the evidence digest it produced.
fn seven_steps() -> Vec<serde_json::Value> {
    let evidence = "a".repeat(64);
    // `support::write_release_bundle` records `stock-runtime` as this digest.
    let digest = "1".repeat(64);
    vec![
        serde_json::json!({"step": "NEW_RISK_DRAIN", "evidence_sha256": evidence}),
        serde_json::json!({"step": "COMPATIBILITY_RECONCILE", "evidence_sha256": evidence}),
        serde_json::json!({"step": "ARTIFACT_CHECKSUM", "evidence_sha256": evidence,
            "artifact": "stock-runtime", "release_bundle_id": PREVIOUS_BUNDLE,
            "expected_sha256": digest, "observed_sha256": digest}),
        serde_json::json!({"step": "ACTIVE_POINTER_SWAP", "evidence_sha256": evidence}),
        serde_json::json!({"step": "SERVICE_RESTART_IF_REQUIRED", "evidence_sha256": evidence}),
        serde_json::json!({"step": "BROKER_RECONCILE", "evidence_sha256": evidence}),
        serde_json::json!({"step": "READY", "evidence_sha256": evidence}),
    ]
}

fn receipt_of(steps: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "schema": "host_rollback_receipt.v1",
        "previous_revision": ROLLBACK_REVISION,
        "previous_release_bundle_id": PREVIOUS_BUNDLE,
        "superseded_release_bundle_id": "rb-host-deployment-2",
        "steps": steps,
    })
}

/// `GPT-AUTO-CHECK-0056` P1-4: selecting the previous artifact is one line of
/// `IMP-95-100-RELEASE.md` §3, not the procedure. A rollback boot is host-verified only when a
/// content-addressed receipt replays all seven steps, in order, bound to this revision and to
/// the previous and superseded bundles; anything less leaves the service running and NOT READY.
#[test]
fn rollback_ready_requires_all_seven_existing_steps() {
    let _serial = serial();
    let fixture = Fixture::new(Some(ROLLBACK_REVISION));

    // No receipt at all: the artifact selection says nothing about the procedure.
    let refusal = fixture
        .attach("absent", None)
        .observe(NOW_NS, true, true)
        .unwrap_err()
        .to_string();
    assert_eq!(
        refusal,
        "host contract: rollback receipt is absent; the seven-step rollback procedure is unproven"
    );

    // The complete receipt is the only one that verifies.
    let proven = fixture.with_receipt("complete", &receipt_of(seven_steps()));
    proven
        .observe(NOW_NS, true, true)
        .unwrap()
        .verify(&proven.compatibility(), NOW_NS, 60_000_000_000)
        .unwrap();

    // Partial, reordered, duplicated and truncated sequences are all refused by the frozen
    // plan's own ordering rule — there is no second state machine here.
    let mut without_ready = seven_steps();
    without_ready.pop();
    let mut without_reconcile = seven_steps();
    without_reconcile.remove(1);
    let mut duplicated = seven_steps();
    duplicated.insert(1, seven_steps()[0].clone());
    let mut reordered = seven_steps();
    reordered.swap(3, 4);
    let mut foreign = seven_steps();
    foreign[2]["release_bundle_id"] = serde_json::json!("rb-freshly-built");
    let mut mismatched = seven_steps();
    mismatched[2]["observed_sha256"] = serde_json::json!("2".repeat(64));
    let mut invented = seven_steps();
    invented[2]["expected_sha256"] = serde_json::json!("3".repeat(64));
    invented[2]["observed_sha256"] = serde_json::json!("3".repeat(64));
    let mut unknown_step = seven_steps();
    unknown_step[5]["step"] = serde_json::json!("BROKER_RECONCILE_AGAIN");
    let mut no_evidence = seven_steps();
    no_evidence[4]["evidence_sha256"] = serde_json::json!("not-a-digest");
    let mut wrong_artifact = seven_steps();
    wrong_artifact[2]["artifact"] = serde_json::json!("stock-surface");

    for (tag, steps, reason) in [
        ("empty", Vec::new(), "does not complete"),
        ("without-ready", without_ready, "does not complete"),
        ("without-reconcile", without_reconcile, "out of §3's order"),
        ("duplicated", duplicated, "out of §3's order"),
        ("reordered", reordered, "out of §3's order"),
        ("foreign", foreign, "artifact of another ReleaseBundle"),
        ("mismatched", mismatched, "artifact digests disagree"),
        ("invented", invented, "artifact of the previous bundle"),
        (
            "wrong-artifact",
            wrong_artifact,
            "artifact of the previous bundle",
        ),
        ("unknown-step", unknown_step, "outside the frozen procedure"),
        ("no-evidence", no_evidence, "content-addressed evidence"),
    ] {
        let error = fixture
            .with_receipt(tag, &receipt_of(steps))
            .observe(NOW_NS, true, true)
            .unwrap_err()
            .to_string();
        assert!(error.contains(reason), "{tag}: {error}");
    }

    // The binding: revision, previous bundle, and a superseded bundle that is a different one.
    for (tag, field, value) in [
        ("other-revision", "previous_revision", serde_json::json!(8)),
        (
            "other-bundle",
            "previous_release_bundle_id",
            serde_json::json!("rb-other"),
        ),
        (
            "self-supersede",
            "superseded_release_bundle_id",
            serde_json::json!(PREVIOUS_BUNDLE),
        ),
        (
            "blank-supersede",
            "superseded_release_bundle_id",
            serde_json::json!("  "),
        ),
        (
            "other-schema",
            "schema",
            serde_json::json!("host_rollback_receipt.v2"),
        ),
    ] {
        let mut document = receipt_of(seven_steps());
        document[field] = value;
        let error = fixture
            .with_receipt(tag, &document)
            .observe(NOW_NS, true, true)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("does not bind this deployment"),
            "{tag}: {error}"
        );
    }

    // Content addressing: the deployment names one exact document.
    let swapped = fixture.temp.0.join("rollback-receipt-swapped.json");
    fs::write(
        &swapped,
        serde_json::to_vec_pretty(&receipt_of(seven_steps())).unwrap(),
    )
    .unwrap();
    let error = fixture
        .attach(
            "tampered",
            Some(serde_json::json!({"path": swapped, "sha256": "b".repeat(64)})),
        )
        .observe(NOW_NS, true, true)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("not the document this deployment addresses"),
        "{error}"
    );
    let error = fixture
        .attach(
            "missing-file",
            Some(serde_json::json!({
                "path": fixture.temp.0.join("never-written.json"), "sha256": "c".repeat(64)
            })),
        )
        .observe(NOW_NS, true, true)
        .unwrap_err()
        .to_string();
    assert!(error.contains("could not be read"), "{error}");

    // A deployment that is not a rollback needs no receipt at all.
    let forward = Fixture::new(None);
    forward.load().observe(NOW_NS, true, true).unwrap();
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
