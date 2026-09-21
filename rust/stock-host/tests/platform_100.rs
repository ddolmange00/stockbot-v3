//! Executable-level hostile inputs, using the existing supply-chain producer fixture.
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_runtime::release::verification::registry_template;
use stock_runtime::release::{ReleaseBundle, ReleaseBundleDraft};

const BIN: &str = env!("CARGO_BIN_EXE_verify_platform_100");
const REPO: &str = "P100.PLATFORM_100.VERIFY_REPO_PASS";
const DRY: &str = "P100.PLATFORM_100.LIVE_READY_DRY_PASS";

struct Fixture {
    root: PathBuf,
    bundle: Value,
    registry: Value,
    objects: BTreeMap<String, Vec<u8>>,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "p100-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let data: Value =
            serde_json::from_str(include_str!("../../../tests/fixtures/supply_chain.json"))
                .unwrap();
        let hash = "1".repeat(64);
        let bundle = json!({
            "release_bundle_id": "rb-cli-test", "source": data["source"],
            "rust": {"toolchain": "1.97.1", "cargo_lock_sha256": data["locks"]["cargo"],
                "stock_runtime_sha256": hash, "stock_execd_sha256": hash, "stock_surface_sha256": hash},
            "python": {"version": "3.12", "uv_lock_sha256": data["locks"]["python"], "stockcore_wheel_sha256": hash},
            "ui": {"pnpm_lock_sha256": data["locks"]["pnpm"], "asset_manifest_sha256": hash},
            "schemas": {"semantic_abi_sha256": hash, "strategy_package_schema_sha256": hash, "proto_sha256": hash},
            "broker_error_taxonomy_identity": format!("broker-error.v1:sha256:{hash}"),
            "supply_chain": data["binding"], "package_set_hash": hash, "config_schema_hash": hash,
            "built_at_ns": 10, "target": "x86_64-pc-windows-msvc"
        });
        let release = ReleaseBundle::try_from(
            serde_json::from_value::<ReleaseBundleDraft>(bundle.clone()).unwrap(),
        )
        .unwrap();
        let registry = serde_json::to_value(registry_template(&release)).unwrap();
        let objects = data["objects"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(sha, bytes)| (sha.clone(), bytes.as_str().unwrap().as_bytes().to_vec()))
            .collect();
        Self {
            root,
            bundle,
            registry,
            objects,
        }
    }

    fn put(&mut self, value: &Value) -> String {
        let bytes = serde_json::to_vec(value).unwrap();
        let sha = hex::encode(Sha256::digest(&bytes));
        self.objects.insert(sha.clone(), bytes);
        format!("sha256/{sha}")
    }

    fn row(&mut self, id: &str) -> &mut Value {
        self.registry["checks"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|row| row["check_id"] == id)
            .unwrap()
    }

    fn report(&self) -> Value {
        json!({
            "schema": "verify_repo.v1", "git_commit": self.bundle["source"]["git_commit"],
            "dirty": false, "started_at": "2026-09-22T00:00:00+00:00", "overall": "PASS",
            "supply_chain": self.bundle["supply_chain"],
            "steps": (1..=8).map(|id| json!({"id": id, "name": "fixture command", "status": "PASS", "duration_s": 0.125, "command": ["fixture"], "stdout_tail": "", "stderr_tail": "", "reason": null})).collect::<Vec<_>>()
        })
    }

    fn attest(&mut self, id: &str, attachment: String) {
        let row = self.row(id).clone();
        let mut evidence = json!({"schema": "platform_check.v1", "check_id": id,
            "release_bundle_identity": row["release_bundle_identity"], "status": row["status"],
            "owner": row["owner"], "verified_at_ns": row["last_verified_at_ns"],
            "attachments": [attachment]});
        if id == DRY {
            evidence["real_submit_count"] = 0.into();
        }
        let reference = self.put(&evidence);
        self.row(id)["evidence_refs"] = json!([reference]);
    }

    fn pass(&mut self) {
        let payload =
            self.put(&json!({"fixture_observation": "external evidence, never a real run"}));
        let repo = self.put(&self.report());
        let ids: Vec<_> = self.registry["checks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["check_id"].as_str().unwrap().to_owned())
            .collect();
        for id in ids {
            let row = self.row(&id);
            row["status"] = "PASS".into();
            row["owner"] = "test-only-producer".into();
            row["test_ids"] = json!(["fixture-observation"]);
            row["last_verified_at_ns"] = 20.into();
            self.attest(
                &id,
                if id == REPO {
                    repo.clone()
                } else {
                    payload.clone()
                },
            );
        }
    }

    fn save(&self) {
        fs::write(
            self.root.join("bundle.json"),
            serde_json::to_vec(&self.bundle).unwrap(),
        )
        .unwrap();
        fs::write(
            self.root.join("registry.json"),
            serde_json::to_vec(&self.registry).unwrap(),
        )
        .unwrap();
        fs::create_dir_all(self.root.join("sha256")).unwrap();
        for (sha, bytes) in &self.objects {
            fs::write(self.root.join("sha256").join(sha), bytes).unwrap();
        }
    }

    fn run(&self, name: &str, extra: &[&str]) -> Output {
        self.save();
        Command::new(BIN)
            .current_dir(&self.root)
            .args([
                "--release",
                "rb-cli-test",
                "--bundle",
                "bundle.json",
                "--registry",
                "registry.json",
                "--evidence-root",
                ".",
                "--output-dir",
                name,
            ])
            .args(extra)
            .output()
            .unwrap()
    }

    fn acceptance(&self, name: &str) -> Value {
        serde_json::from_slice(
            &fs::read(self.root.join(name).join("platform_acceptance.v1.json")).unwrap(),
        )
        .unwrap()
    }

    fn assert_fail(&self, output: &Output, row_id: &str, status: &str) {
        assert_eq!(
            output.status.code(),
            Some(1),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = self.acceptance("out");
        assert_eq!(report["status"], "FAIL");
        let row = report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_id"] == row_id)
            .unwrap();
        assert_eq!(row["status"], status);
    }

    fn mutate_attestation(&mut self, id: &str, change: impl FnOnce(&mut Value)) {
        let reference = self.row(id)["evidence_refs"][0]
            .as_str()
            .unwrap()
            .to_string();
        let mut evidence: Value = serde_json::from_slice(&self.objects[&reference[7..]]).unwrap();
        change(&mut evidence);
        let replacement = self.put(&evidence);
        self.row(id)["evidence_refs"] = json!([replacement]);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        assert_eq!(self.root.parent(), Some(std::env::temp_dir().as_path()));
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn executable_pass_is_bound_and_reverifiable() {
    let mut fixture = Fixture::new();
    fixture.pass();
    let output = fixture.run("out", &[]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fixture.acceptance("out")["status"], "PASS");
    let receipt: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .root
                .join("out/platform_verification_inputs.v1.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let bytes = fs::read(fixture.root.join("out/platform_acceptance.v1.json")).unwrap();
    assert_eq!(
        receipt["platform_acceptance_sha256"],
        hex::encode(Sha256::digest(bytes))
    );
    assert!(
        fixture
            .run(
                "verified",
                &["--verify-report", "out/platform_acceptance.v1.json"]
            )
            .status
            .success()
    );
    assert_eq!(fs::read_dir(fixture.root.join("out")).unwrap().count(), 3);
}

#[test]
fn unexecuted_template_emits_fail_with_not_run_and_no_fake_evidence() {
    let fixture = Fixture::new();
    fixture.assert_fail(&fixture.run("out", &[]), REPO, "NOT_RUN");
    for row in fixture.acceptance("out")["checks"].as_array().unwrap() {
        assert_eq!(row["status"], "NOT_RUN");
        assert_eq!(row["evidence"], json!([]));
    }
}

#[test]
fn missing_evidence_never_passes() {
    let mut fixture = Fixture::new();
    fixture.pass();
    let reference = fixture.row(REPO)["evidence_refs"][0]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.objects.remove(&reference[7..]);
    fixture.assert_fail(&fixture.run("out", &[]), REPO, "NOT_RUN");
}

#[test]
fn recorded_failure_is_preserved_when_its_evidence_is_missing() {
    let mut fixture = Fixture::new();
    fixture.pass();
    let reference = fixture.row(REPO)["evidence_refs"][0]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.row(REPO)["status"] = "FAIL".into();
    fixture.objects.remove(&reference[7..]);
    fixture.assert_fail(&fixture.run("out", &[]), REPO, "FAIL");
}

#[test]
fn tampered_evidence_is_fail_not_not_run() {
    let mut fixture = Fixture::new();
    fixture.pass();
    let reference = fixture.row(REPO)["evidence_refs"][0]
        .as_str()
        .unwrap()
        .to_owned();
    fixture.objects.get_mut(&reference[7..]).unwrap().push(b' ');
    fixture.assert_fail(&fixture.run("out", &[]), REPO, "FAIL");
}

#[test]
fn same_label_rebuilt_bundle_cannot_reuse_evidence() {
    let mut fixture = Fixture::new();
    fixture.pass();
    fixture.bundle["rust"]["stock_runtime_sha256"] = "2".repeat(64).into();
    fixture.assert_fail(&fixture.run("out", &[]), REPO, "NOT_RUN");
    assert_eq!(
        fixture.acceptance("out")["checks"][0]["evidence"],
        json!([])
    );
}

#[test]
fn stale_and_foreign_attestations_block() {
    for stale in [true, false] {
        let mut fixture = Fixture::new();
        fixture.pass();
        if stale {
            fixture.row(REPO)["last_verified_at_ns"] = 1.into();
            fixture.mutate_attestation(REPO, |e| e["verified_at_ns"] = 1.into());
        } else {
            fixture.mutate_attestation(REPO, |e| {
                e["release_bundle_identity"] = "f".repeat(64).into()
            });
        }
        fixture.assert_fail(
            &fixture.run("out", &[]),
            REPO,
            if stale { "STALE" } else { "FAIL" },
        );
    }
}

#[test]
fn dirty_release_and_dirty_verify_repo_block() {
    for manifest in [true, false] {
        let mut fixture = Fixture::new();
        fixture.pass();
        if manifest {
            fixture.bundle["source"]["dirty"] = true.into();
        } else {
            let mut report = fixture.report();
            report["dirty"] = true.into();
            let reference = fixture.put(&report);
            fixture.attest(REPO, reference);
        }
        let output = fixture.run("out", &[]);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(fixture.acceptance("out")["status"], "FAIL");
    }
}

#[test]
fn verify_repo_structured_states_and_forged_overall() {
    for (step, overall, expected) in [
        ("NOT_RUN", "NOT_RUN", "NOT_RUN"),
        ("FAIL", "FAIL", "FAIL"),
        ("FAIL", "PASS", "FAIL"),
    ] {
        let mut fixture = Fixture::new();
        fixture.pass();
        let mut report = fixture.report();
        report["steps"][2]["status"] = step.into();
        report["overall"] = overall.into();
        report["steps"][2]["stdout_tail"] = "everything PASS".into();
        let reference = fixture.put(&report);
        fixture.attest(REPO, reference);
        fixture.assert_fail(&fixture.run("out", &[]), REPO, expected);
    }
}

#[test]
fn verify_repo_missing_observation_cannot_hide_a_later_failure() {
    for reverse in [false, true] {
        let mut fixture = Fixture::new();
        fixture.pass();
        let mut references = Vec::new();
        for status in ["NOT_RUN", "FAIL"] {
            let mut report = fixture.report();
            report["steps"][2]["status"] = status.into();
            report["overall"] = status.into();
            let attachment = fixture.put(&report);
            fixture.attest(REPO, attachment);
            references.push(fixture.row(REPO)["evidence_refs"][0].clone());
        }
        if reverse {
            references.reverse();
        }
        fixture.row(REPO)["evidence_refs"] = references.into();
        fixture.assert_fail(&fixture.run("out", &[]), REPO, "FAIL");
    }
}

#[test]
fn verify_repo_rejects_foreign_missing_duplicate_and_unknown_step_fields() {
    for variant in 0..8 {
        let mut fixture = Fixture::new();
        fixture.pass();
        let mut report = fixture.report();
        match variant {
            0 => report["git_commit"] = "foreign".into(),
            1 => {
                report["steps"].as_array_mut().unwrap().pop();
            }
            2 => report["steps"][0]["id"] = 2.into(),
            3 => report["steps"][0]["override"] = true.into(),
            4 => report["overall"] = "UNKNOWN".into(),
            5 => report["supply_chain"] = Value::Null,
            6 => report["supply_chain"]["sha256"] = "0".repeat(64).into(),
            _ => report["supply_chain"]["summary"]["component_count"] = 0.into(),
        }
        let reference = fixture.put(&report);
        fixture.attest(REPO, reference);
        fixture.assert_fail(&fixture.run("out", &[]), REPO, "FAIL");
    }
}

#[test]
fn manual_gate_cannot_claim_missing_payload_or_real_submits() {
    for variant in 0..3 {
        let mut fixture = Fixture::new();
        fixture.pass();
        fixture.mutate_attestation(DRY, |e| match variant {
            0 => e["real_submit_count"] = 1.into(),
            1 => {
                e.as_object_mut().unwrap().remove("real_submit_count");
            }
            _ => e["attachments"] = json!([format!("sha256/{}", "0".repeat(64))]),
        });
        fixture.assert_fail(
            &fixture.run("out", &[]),
            DRY,
            if variant == 0 { "FAIL" } else { "NOT_RUN" },
        );
    }
}

#[test]
fn unknown_fields_and_weakened_registry_refuse_without_publication() {
    for variant in 0..7 {
        let mut fixture = Fixture::new();
        fixture.pass();
        match variant {
            0 => fixture.bundle["override"] = true.into(),
            1 => fixture.registry["override"] = true.into(),
            2 => fixture.row(REPO)["override"] = true.into(),
            3 => fixture.row(REPO)["required"] = false.into(),
            4 => {
                fixture.registry["checks"].as_array_mut().unwrap().pop();
            }
            5 => {
                let row = fixture.row(REPO).clone();
                fixture.registry["checks"].as_array_mut().unwrap().push(row);
            }
            _ => fixture.row(REPO)["ladder_stage"] = "10_CONTRACT".into(),
        }
        let output = fixture.run("out", &[]);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!fixture.root.join("out").exists());
        if variant == 3 || variant == 6 {
            assert!(String::from_utf8_lossy(&output.stderr).contains("declaration weakened"));
        }
    }
}

#[test]
fn unknown_attestation_fields_and_path_traversal_are_fail() {
    for path in [false, true] {
        let mut fixture = Fixture::new();
        fixture.pass();
        if path {
            fixture.row(REPO)["evidence_refs"] = json!(["../outside.json"]);
        } else {
            fixture.mutate_attestation(REPO, |e| e["override"] = true.into());
        }
        fixture.assert_fail(&fixture.run("out", &[]), REPO, "FAIL");
    }
}

#[test]
fn tampered_report_refuses_without_partial_pass() {
    let mut fixture = Fixture::new();
    fixture.pass();
    assert!(fixture.run("first", &[]).status.success());
    let mut report = fixture.acceptance("first");
    report["checks"][0]["status"] = "FAIL".into();
    fs::write(
        fixture.root.join("tampered.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    assert_eq!(
        fixture
            .run("out", &["--verify-report", "tampered.json"])
            .status
            .code(),
        Some(2)
    );
    assert!(!fixture.root.join("out").exists());
}

#[test]
fn output_is_immutable_and_failed_publication_leaves_no_report() {
    let mut fixture = Fixture::new();
    fixture.pass();
    assert!(fixture.run("out", &[]).status.success());
    let original = fs::read(fixture.root.join("out/platform_acceptance.v1.json")).unwrap();
    assert_eq!(fixture.run("out", &[]).status.code(), Some(2));
    assert_eq!(
        fs::read(fixture.root.join("out/platform_acceptance.v1.json")).unwrap(),
        original
    );
    fs::write(fixture.root.join("not-a-directory"), b"block").unwrap();
    assert_eq!(
        fixture.run("not-a-directory/out", &[]).status.code(),
        Some(2)
    );
    assert!(!fixture.root.join("not-a-directory/out").exists());
    assert!(
        !fs::read_dir(&fixture.root).unwrap().any(|e| e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains(".tmp-"))
    );
}

#[test]
fn missing_supply_chain_and_unknown_report_fields_cannot_pass() {
    let mut fixture = Fixture::new();
    fixture.pass();
    fixture
        .objects
        .remove(fixture.bundle["supply_chain"]["sha256"].as_str().unwrap());
    assert_eq!(fixture.run("out", &[]).status.code(), Some(1));
    let mut report = fixture.acceptance("out");
    report["override"] = true.into();
    fs::write(
        fixture.root.join("unknown.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    assert_eq!(
        fixture
            .run("second", &["--verify-report", "unknown.json"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
fn pass_requires_real_traceability_links() {
    for variant in 0..3 {
        let mut fixture = Fixture::new();
        fixture.pass();
        match variant {
            0 => fixture.row(REPO)["implementation_paths"] = json!([]),
            1 => fixture.row(REPO)["test_ids"] = json!([]),
            _ => fixture.row(REPO)["test_ids"] = json!(["external:unassigned"]),
        }
        fixture.assert_fail(&fixture.run("out", &[]), REPO, "FAIL");
    }
}

#[test]
fn invalidation_preserves_stale_original_pass_observation() {
    let mut fixture = Fixture::new();
    fixture.pass();
    let evidence = fixture.row(REPO)["evidence_refs"].clone();
    fixture.row(REPO)["status"] = "STALE".into();
    fixture.assert_fail(&fixture.run("out", &[]), REPO, "STALE");
    let report = fixture.acceptance("out");
    let row = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["check_id"] == REPO)
        .unwrap();
    assert_eq!(row["evidence"], evidence);
}
