//! `release_bundle` → `verify_platform_100`, through the real executables.
//!
//! `GPT-AUTO-CHECK-0063` P0-1: `scripts/verify_repo.py` used to hand the binary its own
//! `verify_repo.v1` report as `--verify-report`, which the binary decodes as
//! `platform_acceptance.v1`. Every real run therefore died in that decode and published no
//! acceptance document at all, and the Python side could not see it because its tests never
//! run the executables. These do: one produced manifest, one canonical registry, one
//! published verdict, and the two things `--verify-report` can be handed — a prior
//! acceptance document (accepted) and a `verify_repo.v1` report (refused, nothing written).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

const PRODUCER: &str = env!("CARGO_BIN_EXE_release_bundle");
const VERIFIER: &str = env!("CARGO_BIN_EXE_verify_platform_100");

/// A committed checkout with every §1 input, plus the build outputs an operator hands in.
struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    artifacts: PathBuf,
    evidence: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "p100-interop-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = root.join("repo");
        let artifacts = root.join("artifacts");
        let evidence = root.join("evidence");
        fs::create_dir_all(&artifacts).unwrap();
        // An evidence root with no `sha256` directory is an empty object store, which is
        // exactly the honest state before any producer has attested anything.
        fs::create_dir_all(&evidence).unwrap();

        for (relative, bytes) in [
            (
                "rust/rust-toolchain.toml",
                "[toolchain]\nchannel = \"1.97.1\"\ncomponents = [\"rustfmt\"]\n",
            ),
            ("rust/Cargo.lock", "version = 4\n"),
            ("uv.lock", "version = 1\n"),
            (
                "stockbot/surface/dashboard/v2/pnpm-lock.yaml",
                "lockfileVersion: '9.0'\n",
            ),
            (
                "strategies/schema/semantic_abi.v1.json",
                "{\"schema_version\":\"semantic_abi.v1\"}\n",
            ),
            (
                "strategies/schema/strategy_package.v1.json",
                "{\"$id\":\"strategy_package.v1\"}\n",
            ),
            (
                "rust/stock-domain/proto/stock_ipc.v1.proto",
                "package stock.ipc.v1;\n",
            ),
            (
                "strategies/packages/S04/1.0.0/strategy.toml",
                "id = \"S04\"\n",
            ),
            ("config/external_context_policy.json", "{}\n"),
        ] {
            write(&repo.join(relative), bytes.as_bytes());
        }
        for (name, bytes) in [
            ("stock-runtime.exe", "runtime bytes"),
            ("stock-execd.exe", "execd bytes"),
            ("stock-surface.exe", "surface bytes"),
            ("stockcore-0.1.0.whl", "wheel bytes"),
            ("asset-manifest.json", "{\"index.html\":\"x\"}\n"),
        ] {
            write(&artifacts.join(name), bytes.as_bytes());
        }

        git(&repo, &["init", "-q"]);
        git(&repo, &["add", "-A"]);
        git(
            &repo,
            &[
                "-c",
                "user.email=release@example.invalid",
                "-c",
                "user.name=release",
                "commit",
                "-q",
                "-m",
                "interop fixture",
            ],
        );
        Self {
            root,
            repo,
            artifacts,
            evidence,
        }
    }

    /// Runs the §1 producer and returns the manifest it wrote.
    fn manifest(&self) -> PathBuf {
        let out = self.root.join("release-bundle.json");
        let artifact = |name: &str| self.artifacts.join(name).display().to_string();
        let source = |name: &str| self.repo.join(name).display().to_string();
        let output = Command::new(PRODUCER)
            .args([
                "--repo",
                &self.repo.display().to_string(),
                "--target",
                "x86_64-pc-windows-msvc",
                "--out",
                &out.display().to_string(),
                "--built-at-ns",
                "1758500000000000000",
                "--artifact-dir",
                &self.artifacts.display().to_string(),
                "--python-version",
                "3.12.7",
                "--stockcore-wheel",
                &artifact("stockcore-0.1.0.whl"),
                "--asset-manifest",
                &artifact("asset-manifest.json"),
                "--proto",
                &source("rust/stock-domain/proto/stock_ipc.v1.proto"),
                "--package-set",
                &source("strategies/packages/S04/1.0.0/strategy.toml"),
                "--config-schema",
                &source("config/external_context_policy.json"),
            ])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        out
    }

    /// `--init-registry`: the canonical registry template, every row NOT_RUN.
    fn registry(&self, manifest: &Path) -> PathBuf {
        let output = Command::new(VERIFIER)
            .args(["--bundle", &manifest.display().to_string()])
            .arg("--init-registry")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
        let path = self.root.join("registry.json");
        fs::write(&path, &output.stdout).unwrap();
        path
    }

    /// One verdict into a fresh output directory.
    fn judge(&self, manifest: &Path, registry: &Path, run: &str, extra: &[String]) -> Output {
        let destination = self.root.join(run);
        let mut arguments = vec![
            "--release".to_string(),
            release_id(manifest),
            "--bundle".to_string(),
            manifest.display().to_string(),
            "--registry".to_string(),
            registry.display().to_string(),
            "--evidence-root".to_string(),
            self.evidence.display().to_string(),
            "--output-dir".to_string(),
            destination.display().to_string(),
        ];
        arguments.extend_from_slice(extra);
        Command::new(VERIFIER).args(&arguments).output().unwrap()
    }

    fn acceptance(&self, run: &str) -> Value {
        read(&self.root.join(run).join("platform_acceptance.v1.json"))
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).ok();
    }
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn git(repo: &Path, arguments: &[&str]) {
    fs::create_dir_all(repo).unwrap();
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(arguments)
        .output()
        .expect("git is required to build a release manifest fixture");
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn release_id(manifest: &Path) -> String {
    read(manifest)["release_bundle_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The path `scripts/verify_repo.py` drives: produce the manifest, take the canonical
/// registry template from the binary itself, then publish a verdict. Without evidence the
/// verdict is a published FAIL whose rows are NOT_RUN — §5's *NOT_RUN != PASS* as a document,
/// not an aborted run.
#[test]
fn a_produced_manifest_publishes_an_honest_acceptance_document() {
    let fixture = Fixture::new();
    let manifest = fixture.manifest();
    let registry = fixture.registry(&manifest);

    let output = fixture.judge(&manifest, &registry, "fresh", &[]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));

    let acceptance = fixture.acceptance("fresh");
    assert_eq!(acceptance["release_bundle_id"], release_id(&manifest));
    assert_eq!(acceptance["status"], "FAIL");
    let checks = acceptance["checks"].as_array().unwrap();
    assert!(!checks.is_empty());
    for check in checks {
        assert_eq!(check["status"], "NOT_RUN", "{check}");
        assert!(check["evidence"].as_array().is_none_or(Vec::is_empty));
    }
    // The run leaves the human report and the exact input receipt beside the verdict.
    for name in [
        "platform_acceptance.txt",
        "platform_verification_inputs.v1.json",
    ] {
        assert!(fixture.root.join("fresh").join(name).is_file(), "{name}");
    }
    let receipt = read(
        &fixture
            .root
            .join("fresh")
            .join("platform_verification_inputs.v1.json"),
    );
    assert_eq!(receipt["schema"], "platform_verification_inputs.v1");
}

/// `--verify-report` re-judges a prior `platform_acceptance.v1`. Handed the document the
/// previous run published, the binary reaches the same verdict and publishes it again;
/// handed a `verify_repo.v1` report — the wiring `GPT-AUTO-CHECK-0063` P0-1 found — it
/// refuses in the decode and writes nothing at all.
#[test]
fn verify_report_takes_a_prior_acceptance_and_refuses_a_verify_repo_report() {
    let fixture = Fixture::new();
    let manifest = fixture.manifest();
    let registry = fixture.registry(&manifest);
    assert_eq!(
        fixture
            .judge(&manifest, &registry, "first", &[])
            .status
            .code(),
        Some(1)
    );
    let prior = fixture
        .root
        .join("first")
        .join("platform_acceptance.v1.json");

    let output = fixture.judge(
        &manifest,
        &registry,
        "second",
        &["--verify-report".to_string(), prior.display().to_string()],
    );
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(fixture.acceptance("second"), fixture.acceptance("first"));

    // The type mismatch: a verify_repo.v1 report is not a platform_acceptance.v1 document.
    let report = fixture.root.join("verify_repo.latest.json");
    fs::write(
        &report,
        serde_json::to_vec_pretty(&serde_json::json!({
            "schema": "verify_repo.v1", "git_commit": null, "dirty": false,
            "started_at": "2026-09-23T00:00:00+00:00", "steps": [], "overall": "NOT_RUN",
            "supply_chain": null,
        }))
        .unwrap(),
    )
    .unwrap();
    let output = fixture.judge(
        &manifest,
        &registry,
        "typed",
        &["--verify-report".to_string(), report.display().to_string()],
    );
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        !fixture.root.join("typed").exists(),
        "a refused run publishes nothing"
    );
}
