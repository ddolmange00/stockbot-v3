//! The cutover gate: a live legacy daemon, an autostart residue or unflat legacy holdings must
//! refuse BEFORE the authority marker (which latches the Python fence) is written.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use rusqlite::params;
use stock_domain::sqlite::{self, LeasePolicy, WriterId, durability_for, open_with_wal_at};
use stock_host::cutover::{
    ActiveDeployment, Deployment, HumanCommandReceipt, PublishedHealthIdentity,
    ReconcileObservationRecord, RollbackBinding, RollbackEvidence, directory_references,
    evidence_directory, legacy_open_positions,
};
use stock_host::safety::{ColdBootInventory, RUST_MARKER};
use stock_host::supervisor::handoff;
use stock_host::supervisor::health::{self, Phase, SupervisorHealth};
use stock_host::supervisor::lock::{self, LockRecord};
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

/// The bundle rolled back FROM.
const SUPERSEDED_BUNDLE: &str = "rb-host-deployment-2";
/// The audited command that stopped new risk.
const DRAIN_COMMAND: &str = "stockctl-drain-1800000000000000000";
/// The broker observation the reconcile step wrote.
const RECONCILE_ID: &str = "rc-rollback-1";
/// The supervisor generation that restarted the services.
const SUPERVISOR_PID: u32 = 4_242;
const SUPERVISOR_START_NS: i64 = 1_799_000_000_000_000_000;

fn binding() -> RollbackBinding {
    RollbackBinding {
        previous_revision: ROLLBACK_REVISION,
        previous_release_bundle_id: PREVIOUS_BUNDLE.to_string(),
        superseded_release_bundle_id: SUPERSEDED_BUNDLE.to_string(),
    }
}

/// `human_commands` is the surface's file, `deployment_set`/`active_pointer` the
/// runtime's and `execution_reconcile` the execd's, so each fixture record is
/// written through that writer's own lease rather than into a hand-made table.
fn state_database(directory: &Path, writer: WriterId) -> stock_domain::sqlite::WriterConnection {
    let (name, ddl, version) = match writer {
        WriterId::StockRuntime => (
            "runtime.sqlite",
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
        ),
        WriterId::StockExecd => (
            "execution.sqlite",
            sqlite::EXECUTION_DDL,
            sqlite::EXECUTION_SCHEMA_VERSION,
        ),
        WriterId::StockSurface => (
            "human.sqlite",
            sqlite::HUMAN_DDL,
            sqlite::HUMAN_SCHEMA_VERSION,
        ),
    };
    open_with_wal_at(
        &directory.join(name),
        writer,
        ddl,
        version,
        durability_for(writer),
        NOW_NS,
        LeasePolicy::DEFAULT,
    )
    .unwrap()
}

impl Fixture {
    /// Writes the durable records §3's seven steps leave behind — the audited
    /// drain, the live schema generations, the restored bundle's own artifact
    /// digest, the active pointer, the supervisor that owns this directory, the
    /// matched broker observation and the published health document — and
    /// returns the evidence objects derived from them, in §3's order.
    ///
    /// `GPT-AUTO-CHECK-0059` P1: before this, six of the seven steps carried
    /// nothing but 64 arbitrary hex characters, so the receipt below could be
    /// written without any of these records existing.
    fn completed_procedure(&self) -> Vec<RollbackEvidence> {
        self.completed_procedure_resolved_at(NOW_NS - 400)
    }

    /// [`Fixture::completed_procedure`] with the broker read recorded at
    /// `read_at_ns` — the one step time a hostile order test moves.
    fn completed_procedure_resolved_at(&self, read_at_ns: i64) -> Vec<RollbackEvidence> {
        let directory = &self.temp.0;
        let binding = binding();
        let compatibility = self.load().compatibility();

        let mut human = state_database(directory, WriterId::StockSurface);
        let receipt = HumanCommandReceipt {
            command_id: DRAIN_COMMAND.to_string(),
            kind: "DRAIN".to_string(),
            issued_by: "S-1-5-21-fixture".to_string(),
            state: "APPLIED".to_string(),
            issued_at_ns: NOW_NS - 1_000,
            applied_at_ns: Some(NOW_NS - 900),
        };
        human
            .write_transaction(|tx| {
                tx.execute(
                    "INSERT INTO human_commands (command_id,kind,issued_by,payload_json,state,\
                     reject_reason,issued_at_ns,applied_at_ns) VALUES (?1,?2,?3,'{}',?4,NULL,?5,?6)",
                    params![
                        receipt.command_id,
                        receipt.kind,
                        receipt.issued_by,
                        receipt.state,
                        receipt.issued_at_ns,
                        receipt.applied_at_ns
                    ],
                )?;
                Ok(())
            })
            .unwrap();

        let deployment = ActiveDeployment {
            revision: ROLLBACK_REVISION,
            release_bundle_id: Some(PREVIOUS_BUNDLE.to_string()),
            config_hash: None,
            created_at_ns: NOW_NS - 10_000,
            actor: "operator".to_string(),
            reason: "rollback".to_string(),
        };
        let mut runtime = state_database(directory, WriterId::StockRuntime);
        runtime
            .write_transaction(|tx| {
                tx.execute(
                    "INSERT INTO deployment_set (revision,created_at_ns,actor,reason,config_hash,\
                     release_bundle_id) VALUES (?1,?2,?3,?4,NULL,?5)",
                    params![
                        i64::try_from(deployment.revision).unwrap(),
                        deployment.created_at_ns,
                        deployment.actor,
                        deployment.reason,
                        deployment.release_bundle_id
                    ],
                )?;
                tx.execute(
                    "INSERT INTO active_pointer (id,revision) VALUES (1,?1)",
                    params![i64::try_from(deployment.revision).unwrap()],
                )?;
                Ok(())
            })
            .unwrap();

        let observation = ReconcileObservationRecord {
            reconcile_id: RECONCILE_ID.to_string(),
            account_id: "KR-PAPER".to_string(),
            instrument_id: "005930".to_string(),
            order_id: None,
            opened_at_ns: read_at_ns,
        };
        let mut execution = state_database(directory, WriterId::StockExecd);
        execution
            .write_transaction(|tx| {
                tx.execute(
                    "INSERT INTO execution_reconcile VALUES (?1,?2,?3,NULL,?4,'{}','{}',\
                     'rollback reconcile',?5,?6)",
                    params![
                        observation.reconcile_id,
                        observation.account_id,
                        observation.instrument_id,
                        "MATCHED",
                        observation.opened_at_ns,
                        observation.opened_at_ns
                    ],
                )?;
                Ok(())
            })
            .unwrap();

        let supervisor = LockRecord {
            pid: SUPERVISOR_PID,
            start_time_ns: SUPERVISOR_START_NS,
            boot_unix_ns: NOW_NS - 60_000,
        };
        fs::write(
            lock::record_path(directory),
            serde_json::to_vec(&supervisor).unwrap(),
        )
        .unwrap();
        let published = SupervisorHealth {
            pid: supervisor.pid,
            start_time_ns: supervisor.start_time_ns,
            started_at_ns: supervisor.boot_unix_ns,
            observed_at_ns: NOW_NS,
            phase: Phase::Serving,
            state_dir: directory.clone(),
            health_stale_after_ms: 10_000,
            legacy_daemon_detected: false,
            legacy_autostart_detected: false,
            legacy_scan_incomplete: false,
            legacy: Default::default(),
            services: vec!["STOCK_RUNTIME".into(), "STOCK_EXECD".into()],
            fault: None,
            orphan_count: Some(0),
            orphans: Vec::new(),
            degraded_children: Some(Vec::new()),
        };
        health::publish(
            directory,
            "stockctl.json",
            &serde_json::to_vec_pretty(&published).unwrap(),
        )
        .unwrap();

        // Each object is written after the record it names (GPT-AUTO-CHECK 0068
        // P0-1): the drain applied at -900 and the reconcile resolved at -400.
        let at = |step: i64| NOW_NS - 300 + step * 10;
        vec![
            RollbackEvidence::from_human_receipt(&binding, at(0), &receipt).unwrap(),
            RollbackEvidence::from_state_compatibility(&binding, at(1), &compatibility).unwrap(),
            // `support::write_release_bundle` records `stock-runtime` as this digest.
            RollbackEvidence::from_release_artifact(
                &binding,
                at(2),
                "stock-runtime",
                &"1".repeat(64),
            ),
            RollbackEvidence::from_active_deployment(&binding, at(3), &deployment).unwrap(),
            RollbackEvidence::from_supervisor_lock(&binding, at(4), &supervisor).unwrap(),
            RollbackEvidence::from_reconcile_observation(&binding, at(5), &observation).unwrap(),
            RollbackEvidence::from_published_health(
                &binding,
                at(6),
                &PublishedHealthIdentity {
                    document: "stockctl.json".to_string(),
                    pid: supervisor.pid,
                    start_time_ns: supervisor.start_time_ns,
                },
            )
            .unwrap(),
        ]
    }

    /// Publishes each evidence object and returns the receipt steps that
    /// address them.
    fn steps_of(&self, evidence: &[RollbackEvidence]) -> Vec<serde_json::Value> {
        evidence
            .iter()
            .map(|object| {
                let address = object.publish(&self.temp.0).unwrap();
                let mut step = serde_json::json!({
                    "step": object.step, "evidence_sha256": address
                });
                if object.step == "ARTIFACT_CHECKSUM" {
                    step["artifact"] = serde_json::json!(object.source.reference);
                    step["release_bundle_id"] = serde_json::json!(PREVIOUS_BUNDLE);
                    step["expected_sha256"] = serde_json::json!(object.source.digest);
                    step["observed_sha256"] = serde_json::json!(object.source.digest);
                }
                step
            })
            .collect()
    }

    /// A complete receipt whose `index`-th step addresses `object` instead.
    fn substitute(
        &self,
        complete: &[serde_json::Value],
        index: usize,
        object: &RollbackEvidence,
        publish: bool,
    ) -> Vec<serde_json::Value> {
        let address = if publish {
            object.publish(&self.temp.0).unwrap()
        } else {
            object.address().unwrap()
        };
        let mut steps = complete.to_vec();
        steps[index]["evidence_sha256"] = serde_json::json!(address);
        if object.step == "ARTIFACT_CHECKSUM" {
            steps[index]["artifact"] = serde_json::json!(object.source.reference);
            steps[index]["expected_sha256"] = serde_json::json!(object.source.digest);
            steps[index]["observed_sha256"] = serde_json::json!(object.source.digest);
        }
        steps
    }

    /// The refusal this receipt produces, which must never be a host sample.
    fn refusal(&self, tag: &str, steps: Vec<serde_json::Value>) -> String {
        self.with_receipt(tag, &receipt_of(steps))
            .observe(NOW_NS, true, true)
            .unwrap_err()
            .to_string()
    }
}

/// Republishes the supervisor's health document with one change.
fn republish(directory: &Path, change: impl FnOnce(&mut SupervisorHealth)) {
    let mut published: SupervisorHealth =
        serde_json::from_value(health::read(directory, "stockctl.json").unwrap()).unwrap();
    change(&mut published);
    health::publish(
        directory,
        "stockctl.json",
        &serde_json::to_vec_pretty(&published).unwrap(),
    )
    .unwrap();
}

/// GPT-AUTO-CHECK 0068 P0-1: §3's order is the order the durable records say
/// the steps completed in, not the order the evidence objects claim. A broker
/// reconcile resolved before the drain was applied, and reconcile evidence
/// written before the reconcile resolved, are both refused even though every
/// `produced_at_ns` still rises.
#[test]
fn rollback_order_comes_from_the_durable_records() {
    let _serial = serial();
    for (tag, resolved_at_ns, reason) in [
        (
            "reconcile-before-drain",
            NOW_NS - 950,
            "complete out of §3's order",
        ),
        (
            "evidence-before-resolved",
            NOW_NS - 245,
            "predates the durable record it names",
        ),
    ] {
        let fixture = Fixture::new(Some(ROLLBACK_REVISION));
        let complete = fixture.steps_of(&fixture.completed_procedure_resolved_at(resolved_at_ns));
        let error = fixture.refusal(tag, complete);
        assert!(error.contains(reason), "{tag}: {error}");
    }
}

fn receipt_of(steps: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "schema": "host_rollback_receipt.v1",
        "previous_revision": ROLLBACK_REVISION,
        "previous_release_bundle_id": PREVIOUS_BUNDLE,
        "superseded_release_bundle_id": SUPERSEDED_BUNDLE,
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

    // The complete receipt is the only one that verifies, and it verifies because every
    // step names a durable record this state directory actually holds.
    let evidence = fixture.completed_procedure();
    let complete = fixture.steps_of(&evidence);
    let proven = fixture.with_receipt("complete", &receipt_of(complete.clone()));
    proven
        .observe(NOW_NS, true, true)
        .unwrap()
        .verify(&proven.compatibility(), NOW_NS, 60_000_000_000)
        .unwrap();

    // Partial, reordered, duplicated and truncated sequences are all refused by the frozen
    // plan's own ordering rule — there is no second state machine here.
    let mut without_ready = complete.clone();
    without_ready.pop();
    let mut without_reconcile = complete.clone();
    without_reconcile.remove(1);
    let mut duplicated = complete.clone();
    duplicated.insert(1, complete[0].clone());
    let mut reordered = complete.clone();
    reordered.swap(3, 4);
    let mut foreign = complete.clone();
    foreign[2]["release_bundle_id"] = serde_json::json!("rb-freshly-built");
    let mut mismatched = complete.clone();
    mismatched[2]["observed_sha256"] = serde_json::json!("2".repeat(64));
    let mut invented = complete.clone();
    invented[2]["expected_sha256"] = serde_json::json!("3".repeat(64));
    invented[2]["observed_sha256"] = serde_json::json!("3".repeat(64));
    let mut unknown_step = complete.clone();
    unknown_step[5]["step"] = serde_json::json!("BROKER_RECONCILE_AGAIN");
    let mut no_evidence = complete.clone();
    no_evidence[4]["evidence_sha256"] = serde_json::json!("not-a-digest");
    let mut wrong_artifact = complete.clone();
    wrong_artifact[2]["artifact"] = serde_json::json!("stock-surface");
    // The receipt that `GPT-AUTO-CHECK-0059` P1 showed was accepted: seven well-formed
    // steps, each carrying 64 hex characters that address nothing.
    let mut fabricated = complete.clone();
    for step in &mut fabricated {
        step["evidence_sha256"] = serde_json::json!("a".repeat(64));
    }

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
        (
            "fabricated",
            fabricated,
            "evidence object this host does not hold",
        ),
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
        let mut document = receipt_of(complete.clone());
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
        serde_json::to_vec_pretty(&receipt_of(complete.clone())).unwrap(),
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

/// `GPT-AUTO-CHECK-0059` P1: each step's evidence object is content-addressed and is
/// re-derived from the durable record it names, so a receipt cannot assert a step into
/// existence. Every case below is a document an operator could write; none of them is a
/// record the platform produced.
#[test]
fn rollback_step_evidence_is_re_derived_from_the_record_it_names() {
    let _serial = serial();
    let fixture = Fixture::new(Some(ROLLBACK_REVISION));
    let evidence = fixture.completed_procedure();
    let complete = fixture.steps_of(&evidence);

    // An object that was never written: the address is well formed and resolves to nothing.
    let mut orphan = evidence[0].clone();
    orphan.payload = serde_json::json!("never published");
    let steps = fixture.substitute(&complete, 0, &orphan, false);
    let error = fixture.refusal("orphan", steps);
    assert!(
        error.contains("evidence object this host does not hold"),
        "{error}"
    );

    // An object replaced after the receipt addressed it. It is published under its own
    // address so that the complete procedure's own object stays intact.
    let mut tampered = evidence[1].clone();
    tampered.payload = serde_json::json!("about to be replaced");
    let address = tampered.publish(&fixture.temp.0).unwrap();
    let steps = fixture.substitute(&complete, 1, &tampered, false);
    fs::write(
        evidence_directory(&fixture.temp.0).join(&address),
        b"{\"schema\":\"rollback_step_evidence.v1\"}",
    )
    .unwrap();
    let error = fixture.refusal("tampered-object", steps);
    assert!(
        error.contains("not the object its address names"),
        "{error}"
    );

    let mut other_revision = evidence[0].clone();
    other_revision.previous_revision = ROLLBACK_REVISION + 1;
    let mut other_bundle = evidence[6].clone();
    other_bundle.superseded_release_bundle_id = "rb-somewhere-else".to_string();
    // §3's order is a time order: an object reused from an earlier attempt is not later
    // than the step before it.
    let mut backwards = evidence[5].clone();
    backwards.produced_at_ns = evidence[4].produced_at_ns;
    let mut wrong_kind = evidence[6].clone();
    wrong_kind.source.kind = evidence[4].source.kind;
    // The digest is the whole point: a receipt may not supply its own.
    let mut invented_digest = evidence[0].clone();
    invented_digest.source.digest = "b".repeat(64);
    let mut unknown_command = evidence[0].clone();
    unknown_command.source.reference = "stockctl-drain-that-never-ran".to_string();
    let mut other_pointer = evidence[3].clone();
    other_pointer.source.reference = (ROLLBACK_REVISION + 1).to_string();
    let mut other_identity = evidence[1].clone();
    other_identity.source.reference = "rb-host-deployment:sha256:0".to_string();
    let mut other_supervisor = evidence[4].clone();
    other_supervisor.source.reference = (SUPERVISOR_PID + 1).to_string();
    let mut child_document = evidence[6].clone();
    child_document.source.reference = "stock-runtime.json".to_string();

    for (tag, index, object, reason) in [
        (
            "other-revision",
            0,
            other_revision,
            "belongs to another rollback",
        ),
        (
            "other-bundle",
            6,
            other_bundle,
            "belongs to another rollback",
        ),
        (
            "backwards",
            5,
            backwards,
            "not later than the step before it",
        ),
        ("wrong-kind", 6, wrong_kind, "wrong kind of durable record"),
        (
            "invented-digest",
            0,
            invented_digest,
            "disagrees with the durable record it names",
        ),
        (
            "unknown-command",
            0,
            unknown_command,
            "names no human command on this host",
        ),
        (
            "other-pointer",
            3,
            other_pointer,
            "does not name the restored revision",
        ),
        (
            "other-identity",
            1,
            other_identity,
            "names another release identity",
        ),
        (
            "other-supervisor",
            4,
            other_supervisor,
            "names another supervisor",
        ),
        (
            "child-document",
            6,
            child_document,
            "names no supervisor health document",
        ),
    ] {
        let steps = fixture.substitute(&complete, index, &object, true);
        let error = fixture.refusal(tag, steps);
        assert!(error.contains(reason), "{tag}: {error}");
    }

    // The receipt and its evidence must checksum the same artifact: here the evidence is
    // derived from `stock-execd` while the receipt still checksums `stock-runtime`, and
    // both digests are ones the previous bundle really recorded.
    let execd = RollbackEvidence::from_release_artifact(
        &binding(),
        evidence[2].produced_at_ns,
        "stock-execd",
        &"2".repeat(64),
    );
    let address = execd.publish(&fixture.temp.0).unwrap();
    let mut steps = complete.clone();
    steps[2]["evidence_sha256"] = serde_json::json!(address);
    let error = fixture.refusal("artifact-cross-check", steps);
    assert!(error.contains("name different artifacts"), "{error}");
}

/// The receipt is not self-sufficient: the same document that verified a moment ago is
/// refused once the record it names stops saying the step happened. A rollback that was
/// never driven to the end therefore cannot be re-published as one that was.
#[test]
fn a_receipt_is_refused_when_its_durable_record_no_longer_proves_the_step() {
    let _serial = serial();
    for (tag, damage, reason) in [
        (
            "drain-rejected",
            &(|directory: &Path| {
                state_database(directory, WriterId::StockSurface)
                    .write_transaction(|tx| {
                        tx.execute(
                            "UPDATE human_commands SET state='REJECTED',reject_reason='x' \
                             WHERE command_id=?1",
                            params![DRAIN_COMMAND],
                        )?;
                        Ok(())
                    })
                    .unwrap();
            }) as &dyn Fn(&Path),
            "was never applied",
        ),
        (
            "read-removed",
            &|directory: &Path| {
                state_database(directory, WriterId::StockExecd)
                    .write_transaction(|tx| {
                        tx.execute(
                            "DELETE FROM execution_reconcile WHERE reconcile_id=?1",
                            params![RECONCILE_ID],
                        )?;
                        Ok(())
                    })
                    .unwrap();
            },
            "names no broker read recorded on this host",
        ),
        (
            "pointer-moved",
            &|directory: &Path| {
                state_database(directory, WriterId::StockRuntime)
                    .write_transaction(|tx| {
                        tx.execute(
                            "INSERT INTO deployment_set (revision,created_at_ns,actor,reason,\
                             config_hash,release_bundle_id) VALUES (?1,1,'operator','forward',\
                             NULL,'rb-host-deployment-2')",
                            params![i64::try_from(ROLLBACK_REVISION).unwrap() + 1],
                        )?;
                        tx.execute(
                            "UPDATE active_pointer SET revision=?1 WHERE id=1",
                            params![i64::try_from(ROLLBACK_REVISION).unwrap() + 1],
                        )?;
                        Ok(())
                    })
                    .unwrap();
            },
            "does not name the restored revision",
        ),
        (
            "human-removed",
            &|directory: &Path| {
                fs::remove_file(directory.join("human.sqlite")).unwrap();
            },
            "state database this host does not have",
        ),
        (
            "supervisor-replaced",
            &|directory: &Path| {
                fs::write(
                    lock::record_path(directory),
                    serde_json::to_vec(&LockRecord {
                        pid: SUPERVISOR_PID + 1,
                        start_time_ns: SUPERVISOR_START_NS + 1,
                        boot_unix_ns: NOW_NS,
                    })
                    .unwrap(),
                )
                .unwrap();
            },
            "names another supervisor",
        ),
        (
            "handoff-never-applied",
            &|directory: &Path| {
                state_database(directory, WriterId::StockRuntime)
                    .write_transaction(|tx| {
                        tx.execute(
                            "INSERT INTO human_runtime_receipts VALUES \
                             ('protect-1','KR-PAPER','{}','{}')",
                            [],
                        )?;
                        tx.execute(
                            "INSERT INTO human_execution_handoffs VALUES \
                             ('protect-1','KR-PAPER','{}',0)",
                            [],
                        )?;
                        Ok(())
                    })
                    .unwrap();
            },
            "human handoff that was never applied",
        ),
        // GPT-AUTO-CHECK 0068 P0-3: READY is the supervisor serving now, not
        // merely the same supervisor.
        (
            "supervisor-draining",
            &|directory: &Path| republish(directory, |health| health.phase = Phase::Draining),
            "the supervisor is not serving",
        ),
        (
            "supervisor-fault",
            &|directory: &Path| {
                republish(directory, |health| {
                    health.fault = Some("child exited".into())
                });
            },
            "the supervisor reports a fault",
        ),
        (
            "legacy-scan-incomplete",
            &|directory: &Path| republish(directory, |health| health.legacy_scan_incomplete = true),
            "the legacy scan is not clean",
        ),
        (
            "health-stale",
            &|directory: &Path| {
                republish(directory, |health| {
                    health.observed_at_ns = NOW_NS - 11_000_000_000
                });
            },
            "the published health document is stale",
        ),
    ] {
        let fixture = Fixture::new(Some(ROLLBACK_REVISION));
        let complete = fixture.steps_of(&fixture.completed_procedure());
        let proven = fixture.with_receipt("before", &receipt_of(complete.clone()));
        proven.observe(NOW_NS, true, true).unwrap();
        damage(&fixture.temp.0);
        let error = fixture.refusal(tag, complete);
        assert!(error.contains(reason), "{tag}: {error}");
    }
}

/// FIX-1025 A12 (정민님 2026-10-25): `BROKER_RECONCILE` is the broker read
/// recorded after the restore, not the broker agreeing with the book. The
/// named read turning out divergent, another finding left open and a pair's
/// truth diverged do not refuse the rollback: what the broker said is execd's
/// to follow.
#[test]
fn a_rollbacks_broker_read_proves_the_step_whatever_the_broker_said() {
    let _serial = serial();
    let fixture = Fixture::new(Some(ROLLBACK_REVISION));
    let complete = fixture.steps_of(&fixture.completed_procedure());
    state_database(&fixture.temp.0, WriterId::StockExecd)
        .write_transaction(|tx| {
            tx.execute(
                "UPDATE execution_reconcile SET state='DIVERGED_UNKNOWN',resolved_at_ns=NULL                  WHERE reconcile_id=?1",
                params![RECONCILE_ID],
            )?;
            tx.execute(
                "INSERT INTO execution_reconcile VALUES ('rc-other','KR-PAPER',                 '000660',NULL,'DIVERGED_UNKNOWN','{}','{}','open finding',?1,NULL)",
                params![NOW_NS - 350],
            )?;
            tx.execute(
                "INSERT INTO execution_truth VALUES ('KR-PAPER','000660','obs-1',                 'DIVERGED_UNKNOWN',?1,?1,'{}')",
                params![NOW_NS - 350],
            )?;
            Ok(())
        })
        .unwrap();
    let proven = fixture.with_receipt("diverged", &receipt_of(complete));
    proven
        .observe(NOW_NS, true, true)
        .unwrap()
        .verify(&proven.compatibility(), NOW_NS, 60_000_000_000)
        .unwrap();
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

/// Process creation time of a live pid, in Unix nanoseconds (the helper of `tests/stockctl.rs`).
#[cfg(windows)]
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

/// `active_runtime.v2` as the legacy runner wrote it: `process_started_at_utc` is Python's
/// `datetime.isoformat()` of `psutil.Process.create_time()` — microseconds and `+00:00`.
#[cfg(windows)]
fn manifest_with_start(pid: u32, started_at: &str) -> String {
    format!(
        "{{\"schema\":\"active_runtime.v2\",\"pid\":{pid},\"process_started_at_utc\":\"{started_at}\"}}"
    )
}

#[cfg(windows)]
fn isoformat(unix_ns: i64) -> String {
    chrono::DateTime::from_timestamp_nanos(unix_ns)
        .format("%Y-%m-%dT%H:%M:%S%.6f+00:00")
        .to_string()
}

#[cfg(windows)]
#[test]
fn the_recorded_runner_at_its_recorded_creation_time_still_refuses() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    // This test process, recorded with its own creation time: exactly the runner the manifest
    // names, still alive.
    let pid = std::process::id();
    fs::write(
        fixture.temp.0.join("active_runtime.json"),
        manifest_with_start(pid, &isoformat(start_time_of(pid))),
    )
    .unwrap();
    let error = fixture.load().cutover(NOW_NS).unwrap_err();
    assert_eq!(
        error.to_string(),
        "host contract: old Python daemon count must be zero"
    );
    assert!(!fixture.marker().exists());
}

#[cfg(windows)]
#[test]
fn a_recorded_pid_now_held_by_a_later_process_is_not_the_legacy_runner() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    // The record names this pid with a creation time an hour before this test process was
    // created: the OS handed the number to a later process, so the recorded runner exited
    // (the operating host's 2026-09-25 manifest against whatever holds pid 13252 today).
    let pid = std::process::id();
    let recorded = start_time_of(pid) - 3_600_000_000_000;
    fs::write(
        fixture.temp.0.join("active_runtime.json"),
        manifest_with_start(pid, &isoformat(recorded)),
    )
    .unwrap();
    fixture
        .load()
        .cutover(NOW_NS)
        .expect("a reused pid is not the recorded runner");
    assert!(fixture.marker().exists());
}

#[cfg(windows)]
#[test]
fn a_recorded_time_that_does_not_parse_leaves_the_pid_counted() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    fs::write(
        fixture.temp.0.join("active_runtime.json"),
        manifest_with_start(std::process::id(), "25 September 2026"),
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

/// Safety audit 4 LOW-4: the two identity pins are held apart at load, not only by deploy
/// init. A `host_deployment.json` edited by hand whose paper execd is the live execd's account
/// (one account reading both the paper env file and the Toss env file) or the runtime's, whose
/// live execd is the runtime's, or whose two pins name two runtimes is refused with
/// `DEPLOYMENT_IDENTITY_PINS_CONFLICT`, by every service; three different principals load, and
/// so does either pin alone.
#[test]
fn identity_pins_that_cross_are_refused_at_load() {
    use stock_host::cutover::DEPLOYMENT_IDENTITY_PINS_CONFLICT;
    let fixture = Fixture::new(None);
    let runtime = "S-1-5-21-1-2-3-1001";
    let paper = "S-1-5-21-1-2-3-1002";
    let live = "S-1-5-21-1-2-3-1003";
    // `paper_pin` = (runtime_sid, execd_sid), `live_pin` = (runtime_sid, live_execd_sid).
    let write = |tag: &str, paper_pin: Option<(&str, &str)>, live_pin: Option<(&str, &str)>| {
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
        if let Some((runtime_sid, execd_sid)) = paper_pin {
            document["paper_identity"] =
                serde_json::json!({"runtime_sid": runtime_sid, "execd_sid": execd_sid});
        }
        if let Some((runtime_sid, live_execd_sid)) = live_pin {
            document["live_identity"] =
                serde_json::json!({"runtime_sid": runtime_sid, "live_execd_sid": live_execd_sid});
        }
        let path = fixture.temp.0.join(format!("deployment-pins-{tag}.json"));
        fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        path
    };
    let load =
        |path: &Path, kind: K| Deployment::load(&fixture.temp.0, &fixture.temp.0, path, kind);
    let apart = write("apart", Some((runtime, paper)), Some((runtime, live)));
    for kind in [K::Runtime, K::Execd, K::Surface] {
        let loaded = load(&apart, kind).unwrap_or_else(|error| panic!("{kind:?}: {error}"));
        assert_eq!(
            loaded
                .paper_identity_pin()
                .map(|pin| pin.execd_sid.as_str()),
            Some(paper)
        );
        assert_eq!(
            loaded
                .live_identity_pin()
                .map(|pin| pin.live_execd_sid.as_str()),
            Some(live)
        );
    }
    assert!(
        load(
            &write("paper-alone", Some((runtime, paper)), None),
            K::Execd
        )
        .is_ok()
    );
    assert!(load(&write("live-alone", None, Some((runtime, live))), K::Execd).is_ok());
    let crossed = [
        ("one-execd-account", (runtime, paper), (runtime, paper)),
        (
            "paper-execd-is-the-runtime",
            (live, runtime),
            (runtime, paper),
        ),
        (
            "live-execd-is-the-runtime",
            (runtime, paper),
            (live, runtime),
        ),
        (
            "two-runtimes",
            (runtime, paper),
            ("S-1-5-21-1-2-3-1004", live),
        ),
    ];
    for (tag, paper_pin, live_pin) in crossed {
        let path = write(tag, Some(paper_pin), Some(live_pin));
        for kind in [K::Runtime, K::Execd, K::Surface] {
            let refused = match load(&path, kind) {
                Ok(_) => panic!("{tag} {kind:?}: loaded"),
                Err(error) => error.to_string(),
            };
            assert!(
                refused.contains(DEPLOYMENT_IDENTITY_PINS_CONFLICT),
                "{tag} {kind:?}: {refused}"
            );
        }
    }
}

/// 정민님's live same-principal release (2026-10-25, STAGE-BOUNDARIES §9-5): a live pin naming
/// the runtime's own SID twice loads only beside the recorded release, which then lets execd
/// hold live credentials beside the paper exemption — no isolated identity; without the
/// release one SID twice is refused, and the release with two SIDs is a pin that releases
/// nothing, refused. The release beside the isolated identity is refused (state one of two).
#[test]
fn the_live_same_principal_release_admits_one_principal_and_nothing_else() {
    let fixture = Fixture::new(None);
    let runtime = "S-1-5-21-1-2-3-1001";
    let write = |tag: &str, release: bool, live_execd_sid: &str, isolated: bool| {
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
        document["credentials"]["execd_has_broker_credentials"] = serde_json::json!(false);
        document["credentials"]["isolated_service_identity"] = serde_json::json!(isolated);
        document["credentials"]["paper_identity_exemption"] =
            serde_json::json!({"approved_by": "대표님", "decided_on": "2026-10-05"});
        if release {
            document["credentials"]["live_same_principal"] =
                serde_json::json!({"approved_by": "정민", "decided_on": "2026-10-25"});
        }
        document["live_identity"] =
            serde_json::json!({"runtime_sid": runtime, "live_execd_sid": live_execd_sid});
        let path = fixture.temp.0.join(format!("deployment-same-{tag}.json"));
        fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        path
    };
    let load =
        |path: &Path, kind: K| Deployment::load(&fixture.temp.0, &fixture.temp.0, path, kind);
    let released = write("released", true, runtime, false);
    let execd = load(&released, K::Execd).unwrap_or_else(|error| panic!("{error}"));
    assert!(
        execd
            .live_identity_pin()
            .is_some_and(stock_host::cutover::LiveIdentityPin::same_principal)
    );
    assert!(
        execd.permits_live_credentials(),
        "the live execd may hold Toss keys as the runtime's user"
    );
    assert!(execd.with_live_venues(true).is_ok());
    assert!(
        load(&released, K::Runtime)
            .unwrap()
            .with_live_venues(true)
            .is_err(),
        "live venues stay execd's"
    );
    for (tag, release, sid, isolated) in [
        ("one-sid-no-release", false, runtime, false),
        ("release-two-sids", true, "S-1-5-21-1-2-3-1003", false),
        ("release-beside-isolation", true, runtime, true),
    ] {
        let path = write(tag, release, sid, isolated);
        assert!(load(&path, K::Execd).is_err(), "{tag}: loaded");
    }
    // Without the release, the exemption alone never permits live keys.
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&released).unwrap()).unwrap();
    document["credentials"]
        .as_object_mut()
        .unwrap()
        .remove("live_same_principal");
    document
        .as_object_mut()
        .unwrap()
        .remove("live_identity");
    let path = fixture.temp.0.join("deployment-same-exempted-only.json");
    fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
    assert!(!load(&path, K::Execd).unwrap().permits_live_credentials());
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

/// An execd whose shadow config declares paper venues holds broker
/// credentials: the Shadow deployment's manifest (execd declared
/// credential-free, no isolated identity) boots as it always did without
/// paper and is refused with it; under the isolated identity it boots. Paper
/// venues are execd's alone.
#[test]
fn declared_paper_venues_need_the_isolated_identity_at_execd_boot() {
    let fixture = Fixture::new(None);
    let write = |tag: &str, isolated: bool| {
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
        document["credentials"]["execd_has_broker_credentials"] = serde_json::json!(false);
        document["credentials"]["isolated_service_identity"] = serde_json::json!(isolated);
        let path = fixture.temp.0.join(format!("deployment-{tag}.json"));
        fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        path
    };
    let load = |path: &Path, kind: K| {
        Deployment::load(&fixture.temp.0, &fixture.temp.0, path, kind).unwrap()
    };
    let shadow = write("shadow", false);
    assert!(
        load(&shadow, K::Execd).with_paper_venues(false).is_ok(),
        "the Shadow deployment boots unchanged"
    );
    assert!(
        load(&shadow, K::Execd).with_paper_venues(true).is_err(),
        "paper declared without the isolated identity"
    );
    let isolated = write("isolated", true);
    assert!(load(&isolated, K::Execd).with_paper_venues(true).is_ok());
    assert!(
        load(&isolated, K::Runtime).with_paper_venues(true).is_err(),
        "paper venues belong to execd"
    );
    // What execd asks before it reads a paper env file: without the isolated
    // identity it opens none (its venues DISABLED) and boots on Shadow.
    assert!(!load(&shadow, K::Execd).permits_paper_credentials());
    assert!(load(&isolated, K::Execd).permits_paper_credentials());
    assert!(!load(&isolated, K::Runtime).permits_paper_credentials());
}

/// 대표님's paper identity exemption stands in for the isolated identity for
/// the paper venues' keys alone: execd may open them and boots; an execd also
/// declared to hold other broker credentials is still refused; and the
/// exemption belongs to execd as the paper venues do.
#[test]
fn the_paper_identity_exemption_permits_paper_venues_and_nothing_else() {
    let fixture = Fixture::new(None);
    let write = |tag: &str, held: bool| {
        let mut document: serde_json::Value =
            serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
        document["credentials"]["execd_has_broker_credentials"] = serde_json::json!(held);
        document["credentials"]["isolated_service_identity"] = serde_json::json!(false);
        document["credentials"]["paper_identity_exemption"] =
            serde_json::json!({"approved_by": "대표님", "decided_on": "2026-10-05"});
        let path = fixture.temp.0.join(format!("deployment-{tag}.json"));
        fs::write(&path, serde_json::to_vec(&document).unwrap()).unwrap();
        path
    };
    let load = |path: &Path, kind: K| {
        Deployment::load(&fixture.temp.0, &fixture.temp.0, path, kind).unwrap()
    };
    let exempted = write("exempted", false);
    assert!(load(&exempted, K::Execd).permits_paper_credentials());
    assert!(load(&exempted, K::Execd).with_paper_venues(true).is_ok());
    assert!(!load(&exempted, K::Runtime).permits_paper_credentials());
    let holding = write("holding", true);
    assert!(
        Deployment::load(&fixture.temp.0, &fixture.temp.0, &holding, K::Execd).is_err(),
        "another broker credential is not exempted: the manifest is refused at load"
    );
}

/// `deployment.json` with `change` applied, beside it as `deployment-<tag>.json`.
#[cfg(windows)]
fn manifest_with(
    fixture: &Fixture,
    tag: &str,
    change: impl FnOnce(&mut serde_json::Value),
) -> PathBuf {
    let mut document: serde_json::Value =
        serde_json::from_slice(&fs::read(&fixture.deployment).unwrap()).unwrap();
    change(&mut document);
    let path = fixture.temp.0.join(format!("deployment-{tag}.json"));
    fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// A complete inventory of nothing, taken at `observed_at_ns`.
#[cfg(windows)]
fn clean_inventory(observed_at_ns: i64) -> ColdBootInventory {
    ColdBootInventory {
        observed_at_ns,
        complete: true,
        processes: Vec::new(),
        old_autostart_enabled: Some(false),
    }
}

#[cfg(windows)]
fn icacls(path: &Path, args: &[&str]) {
    let status = Command::new("icacls")
        .arg(path)
        .args(args)
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "icacls {} {args:?}", path.display());
}

/// The runtime's state directory an adopted execd reads its handed-down inventory from, held
/// as step p holds `C:\stock\state` against the live execd's input rule: inheritance off, and
/// only this process's principal - the runtime's, pinned - beside the trusted ones may write.
#[cfg(windows)]
fn runtime_state(fixture: &Fixture, own: &str) -> PathBuf {
    let dir = fixture.temp.0.join("runtime-state");
    fs::create_dir_all(&dir).unwrap();
    icacls(&dir, &["/inheritance:r"]);
    icacls(&dir, &["/grant:r", &format!("*{own}:(OI)(CI)F")]);
    icacls(&dir, &["/setowner", &format!("*{own}")]);
    dir
}

/// The handoff (lead 6e, 2026-10-15): an adopted execd's cold-boot inventory is the one stockctl
/// took - the services' own function, the runtime's deployment - and handed down. It cuts over
/// and samples on it, judged by the same `verify` and the manifest's `observation_max_age_ns`, and
/// refuses with its own code when the document is absent, out of that window, incomplete, from
/// another host, not this schema, or writable by another principal (or that cannot be judged).
/// It never falls back to its own scan - nothing handed down is refused though its own scan would
/// pass - and never takes one: a scheduled-task store it could not list changes nothing.
#[cfg(windows)]
#[test]
fn an_adopted_execd_cuts_over_on_the_inventory_stockctl_handed_down() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    let own = stock_ipc::windows::process_user_sid(None).unwrap();
    let state = runtime_state(&fixture, &own);
    let adopted_on = |manifest: &Path, sid: Option<String>| {
        Deployment::load(&fixture.temp.0, &fixture.temp.0, manifest, K::Execd)
            .unwrap()
            .with_inventory_handoff(&state, sid)
            .unwrap()
    };
    let adopted = || adopted_on(&fixture.deployment, Some(own.clone()));
    assert!(adopted().inventory_handed_down());

    // Nothing handed down: refused, though its own scan (an empty, listable store) would pass.
    let error = adopted().cutover(NOW_NS).unwrap_err().to_string();
    assert!(
        error.contains(handoff::EXECD_INVENTORY_HANDOFF_ABSENT),
        "{error}"
    );
    assert!(!fixture.marker().exists(), "a refusal writes no marker");

    // stockctl's side: the runtime deployment's own inventory, handed down.
    let taken = fixture.load().cold_boot_inventory(NOW_NS).unwrap();
    assert!(taken.complete);
    handoff::write(&state, taken).unwrap();
    let deployment = adopted();
    deployment.cutover(NOW_NS).unwrap();
    deployment
        .observe(NOW_NS + 1, true, true)
        .unwrap()
        .verify(&deployment.compatibility(), NOW_NS + 1, 60_000_000_000)
        .unwrap();

    // The manifest's observation_max_age_ns (60 s) and nothing else: at the edge it stands, one
    // nanosecond past it - or dated ahead of this clock - it is stale.
    deployment
        .observe(NOW_NS + 60_000_000_000, true, true)
        .unwrap();
    for now in [NOW_NS + 60_000_000_001, NOW_NS - 1] {
        let error = deployment.observe(now, true, true).unwrap_err().to_string();
        assert!(
            error.contains(handoff::EXECD_INVENTORY_HANDOFF_STALE),
            "{now}: {error}"
        );
    }

    // The documents stockctl never writes, each refused with its own code.
    let written: serde_json::Value =
        serde_json::from_slice(&fs::read(handoff::path(&state)).unwrap()).unwrap();
    let host = written["host_fingerprint"].as_str().unwrap().to_owned();
    let raw = |host: &str, inventory: &ColdBootInventory| {
        let document = serde_json::json!({
            "schema": handoff::SCHEMA, "host_fingerprint": host, "inventory": inventory,
        });
        fs::write(
            handoff::path(&state),
            serde_json::to_vec_pretty(&document).unwrap(),
        )
        .unwrap();
    };
    let mut incomplete = clean_inventory(NOW_NS);
    incomplete.complete = false;
    raw(&host, &incomplete);
    let error = adopted().cutover(NOW_NS).unwrap_err().to_string();
    assert!(
        error.contains(handoff::EXECD_INVENTORY_HANDOFF_INCOMPLETE),
        "{error}"
    );
    raw("ELSEWHERE:windows-x86_64", &clean_inventory(NOW_NS));
    let error = adopted().cutover(NOW_NS).unwrap_err().to_string();
    assert!(
        error.contains(handoff::EXECD_INVENTORY_HANDOFF_FOREIGN_HOST),
        "{error}"
    );
    fs::write(handoff::path(&state), b"{ not json").unwrap();
    let error = adopted().cutover(NOW_NS).unwrap_err().to_string();
    assert!(
        error.contains(handoff::EXECD_INVENTORY_HANDOFF_INVALID),
        "{error}"
    );

    // What was observed and is wrong stays today's refusal, in verify's own words.
    let mut autostart = clean_inventory(NOW_NS);
    autostart.old_autostart_enabled = Some(true);
    raw(&host, &autostart);
    let error = adopted().cutover(NOW_NS).unwrap_err().to_string();
    assert_eq!(
        error,
        "host contract: cold boot inventory missing, stale or autostart enabled"
    );

    // Another principal may write it: refused before it is believed. No pinned runtime
    // principal: nothing can be judged.
    raw(&host, &clean_inventory(NOW_NS));
    adopted().cutover(NOW_NS).unwrap();
    icacls(&handoff::path(&state), &["/grant", "*S-1-1-0:M"]);
    let error = adopted().cutover(NOW_NS).unwrap_err().to_string();
    assert!(
        error.contains(handoff::EXECD_INVENTORY_HANDOFF_WRITABLE),
        "{error}"
    );
    icacls(&handoff::path(&state), &["/remove:g", "*S-1-1-0"]);
    adopted().cutover(NOW_NS).unwrap();
    let error = adopted_on(&fixture.deployment, None)
        .cutover(NOW_NS)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains(handoff::EXECD_INVENTORY_HANDOFF_WRITABLE),
        "{error}"
    );

    // It never takes its own scan: a store its account could not list does not enter it.
    let unlistable = manifest_with(&fixture, "unlistable-store", |document| {
        document["legacy_task_store"] =
            serde_json::json!(fixture.temp.0.join("no-such-task-store"));
    });
    adopted_on(&unlistable, Some(own.clone()))
        .cutover(NOW_NS)
        .unwrap();
}

/// Acceptance pin (lead 6e, 2026-10-15): a spawned execd - every execd not started by its task,
/// step o's first boot included - keeps exactly today's path. It takes its own scan, reads no
/// handed-down document (a corrupt one beside it changes nothing), and its own scan decides: a
/// store it cannot list refuses it as incomplete, a valid handoff notwithstanding. A handoff is
/// an execd's alone.
#[cfg(windows)]
#[test]
fn a_spawned_execd_keeps_its_own_scan_and_reads_no_handoff() {
    let _serial = serial();
    let fixture = Fixture::new(None);
    let spawned = |manifest: &Path| {
        Deployment::load(&fixture.temp.0, &fixture.temp.0, manifest, K::Execd).unwrap()
    };
    assert!(!spawned(&fixture.deployment).inventory_handed_down());
    fs::write(handoff::path(&fixture.temp.0), b"{ not json").unwrap();
    spawned(&fixture.deployment).cutover(NOW_NS).unwrap();
    spawned(&fixture.deployment)
        .observe(NOW_NS, true, true)
        .unwrap();

    let unlistable = manifest_with(&fixture, "unlistable-store", |document| {
        document["legacy_task_store"] =
            serde_json::json!(fixture.temp.0.join("no-such-task-store"));
    });
    fs::remove_file(handoff::path(&fixture.temp.0)).unwrap();
    handoff::write(&fixture.temp.0, clean_inventory(NOW_NS)).unwrap();
    let error = spawned(&unlistable)
        .cutover(NOW_NS)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("cold boot inventory is incomplete"),
        "its own scan decides: {error}"
    );
    assert!(
        fixture
            .load()
            .with_inventory_handoff(&fixture.temp.0, None)
            .is_err(),
        "the runtime is never handed an inventory"
    );
}
