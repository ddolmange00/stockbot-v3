//! `release_bundle` — the §1 manifest producer, against real git trees.
//!
//! The binary's whole job is to turn a checkout into the document
//! `verify_platform_100` consumes, so every test here runs the executable over
//! a git repository it built itself. Four properties carry the section:
//! determinism (same tree, same arguments, same bytes), refusal of a dirty tree
//! (§1 *dirty build는 promotion 불가*), refusal of an axis this repository has
//! no producer for (rather than a placeholder), and "nothing is written unless
//! the consumer's own constructor accepted it".

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use sha2::{Digest, Sha256};

const BIN: &str = env!("CARGO_BIN_EXE_release_bundle");
const VERIFY: &str = env!("CARGO_BIN_EXE_verify_platform_100");

/// A git checkout shaped like this repository's manifest inputs, plus the build
/// outputs the operator has to hand in from outside the tree.
struct Fixture {
    root: PathBuf,
    repo: PathBuf,
    artifacts: PathBuf,
}

impl Fixture {
    /// `locks` selects which repository-derived files exist, so a test can ask
    /// for a tree that is missing exactly one of them.
    fn new(uv_lock: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "rb-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let repo = root.join("repo");
        let artifacts = root.join("artifacts");
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&artifacts).unwrap();

        write(
            &repo.join("rust/rust-toolchain.toml"),
            b"[toolchain]\nchannel = \"1.97.1\"\ncomponents = [\"rustfmt\"]\n",
        );
        write(&repo.join("rust/Cargo.lock"), b"version = 4\n");
        if uv_lock {
            write(&repo.join("uv.lock"), b"version = 1\n");
        }
        write(
            &repo.join("stockbot/surface/dashboard/v2/pnpm-lock.yaml"),
            b"lockfileVersion: '9.0'\n",
        );
        write(
            &repo.join("strategies/schema/semantic_abi.v1.json"),
            b"{\"schema_version\":\"semantic_abi.v1\"}\n",
        );
        write(
            &repo.join("strategies/schema/strategy_package.v1.json"),
            b"{\"$id\":\"strategy_package.v1\"}\n",
        );
        write(
            &repo.join("rust/stock-domain/proto/stock_ipc.v1.proto"),
            b"package stock.ipc.v1;\n",
        );
        write(
            &repo.join("rust/stock-strategy/proto/stock_strategy.v1.proto"),
            b"package stock.strategy.v1;\n",
        );
        write(
            &repo.join("strategies/packages/S04/1.0.0/strategy.toml"),
            b"id = \"S04\"\n",
        );
        write(&repo.join("config/external_context_policy.json"), b"{}\n");

        // Build outputs live outside the tree, which is why they are arguments.
        write(&artifacts.join("stock-runtime.exe"), b"runtime bytes");
        write(&artifacts.join("stock-execd.exe"), b"execd bytes");
        write(&artifacts.join("stock-surface.exe"), b"surface bytes");
        write(&artifacts.join("stockcore-0.1.0.whl"), b"wheel bytes");
        write(
            &artifacts.join("asset-manifest.json"),
            b"{\"index.html\":\"x\"}\n",
        );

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
                "fixture",
            ],
        );
        Self {
            root,
            repo,
            artifacts,
        }
    }

    /// Every argument the producer needs, so a test can drop exactly one.
    fn arguments(&self, out: &Path) -> Vec<String> {
        let artifact = |name: &str| self.artifacts.join(name).display().to_string();
        let source = |name: &str| self.repo.join(name).display().to_string();
        vec![
            "--repo".into(),
            self.repo.display().to_string(),
            "--target".into(),
            "x86_64-pc-windows-msvc".into(),
            "--out".into(),
            out.display().to_string(),
            "--built-at-ns".into(),
            "1758500000000000000".into(),
            "--artifact-dir".into(),
            self.artifacts.display().to_string(),
            "--python-version".into(),
            "3.12.7".into(),
            "--stockcore-wheel".into(),
            artifact("stockcore-0.1.0.whl"),
            "--asset-manifest".into(),
            artifact("asset-manifest.json"),
            "--proto".into(),
            source("rust/stock-domain/proto/stock_ipc.v1.proto"),
            "--proto".into(),
            source("rust/stock-strategy/proto/stock_strategy.v1.proto"),
            "--package-set".into(),
            source("strategies/packages/S04/1.0.0/strategy.toml"),
        ]
    }

    /// Commits everything in the worktree, so a test can change what the tree
    /// holds and produce a second manifest from the same fixture.
    fn commit(&self, message: &str) {
        git(&self.repo, &["add", "-A"]);
        git(
            &self.repo,
            &[
                "-c",
                "user.email=release@example.invalid",
                "-c",
                "user.name=release",
                "commit",
                "-q",
                "-m",
                message,
            ],
        );
    }

    fn run(&self, arguments: &[String]) -> Output {
        Command::new(BIN).args(arguments).output().unwrap()
    }

    fn produce(&self, out: &Path) -> Output {
        self.run(&self.arguments(out))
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

fn sha256(path: &Path) -> String {
    hex::encode(Sha256::digest(fs::read(path).unwrap()))
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Every argument except the given flag and its values.
fn without(arguments: Vec<String>, dropped: &str) -> Vec<String> {
    let mut trimmed = Vec::new();
    let mut skip = false;
    for argument in arguments {
        if skip {
            skip = false;
            continue;
        }
        if argument == dropped {
            skip = true;
            continue;
        }
        trimmed.push(argument);
    }
    trimmed
}

/// Dropping one argument must refuse, name the axis, and leave no file.
fn refuses_without(dropped: &str, expected: &str) {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    let trimmed = without(fixture.arguments(&out), dropped);
    let output = fixture.run(&trimmed);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(message.contains(expected), "{message}");
    assert!(!out.exists(), "a refused run must write nothing");
}

#[test]
fn the_same_tree_and_arguments_produce_the_same_manifest() {
    let fixture = Fixture::new(true);
    let first = fixture.root.join("first.json");
    let second = fixture.root.join("second.json");
    for out in [&first, &second] {
        let output = fixture.produce(out);
        assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    }
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());

    let manifest: Value = serde_json::from_slice(&fs::read(&first).unwrap()).unwrap();
    assert_eq!(manifest["source"]["dirty"], Value::Bool(false));
    assert_eq!(manifest["rust"]["toolchain"], "1.97.1");
    assert_eq!(manifest["python"]["version"], "3.12.7");
    assert_eq!(manifest["target"], "x86_64-pc-windows-msvc");
    assert_eq!(manifest["built_at_ns"], 1_758_500_000_000_000_000_i64);
    // `release_bundle_id` defaults to the commit it describes, so the label is
    // a fact about the tree rather than a timestamp the operator invented.
    let commit = manifest["source"]["git_commit"].as_str().unwrap();
    assert_eq!(
        manifest["release_bundle_id"],
        format!("rb-{}", &commit[..12])
    );
    assert_eq!(manifest["supply_chain"], Value::Null);
}

#[test]
fn lock_axes_are_the_raw_file_digests_the_supply_chain_compares() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    assert_eq!(fixture.produce(&out).status.code(), Some(0));
    let manifest: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    for (axis, pointer, relative) in [
        ("cargo", "/rust/cargo_lock_sha256", "rust/Cargo.lock"),
        ("python", "/python/uv_lock_sha256", "uv.lock"),
        (
            "pnpm",
            "/ui/pnpm_lock_sha256",
            "stockbot/surface/dashboard/v2/pnpm-lock.yaml",
        ),
    ] {
        assert_eq!(
            manifest.pointer(pointer).unwrap().as_str().unwrap(),
            sha256(&fixture.repo.join(relative)),
            "{axis} lock digest must equal the bytes the inventory was taken from"
        );
    }
    // A declared file set of two protos is neither of their digests.
    let proto = manifest.pointer("/schemas/proto_sha256").unwrap();
    for relative in [
        "rust/stock-domain/proto/stock_ipc.v1.proto",
        "rust/stock-strategy/proto/stock_strategy.v1.proto",
    ] {
        assert_ne!(
            proto.as_str().unwrap(),
            sha256(&fixture.repo.join(relative))
        );
    }
}

#[test]
fn a_dirty_tree_is_refused_before_any_digest_is_taken() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    fs::write(fixture.repo.join("uncommitted.txt"), b"work in progress").unwrap();
    let output = fixture.produce(&out);
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(message.contains("dirty"), "{message}");
    assert!(!out.exists());
}

#[test]
fn a_missing_lock_is_refused_by_path() {
    let fixture = Fixture::new(false);
    let out = fixture.root.join("manifest.json");
    let output = fixture.produce(&out);
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(message.contains("uv.lock"), "{message}");
    assert!(message.contains("python.uv_lock_sha256"), "{message}");
    assert!(!out.exists());
}

/// GPT-AUTO-CHECK 0065-A P1-3: the lock is resolved for CPython 3.12 only, so
/// the manifest may only name a 3.12 patch release.
#[test]
fn a_python_version_outside_3_12_is_refused() {
    let fixture = Fixture::new(true);
    for version in ["3.11.9", "3.13.0", "3.12", ">=3.11", "3.12.x"] {
        let out = fixture.root.join("manifest.json");
        let mut arguments = fixture.arguments(&out);
        let at = arguments
            .iter()
            .position(|argument| argument == "--python-version")
            .unwrap();
        arguments[at + 1] = version.to_string();
        let output = fixture.run(&arguments);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{version}: {}",
            stderr(&output)
        );
        assert!(stderr(&output).contains("3.12.x"), "{version}");
        assert!(!out.exists(), "{version}: a refused run must write nothing");
    }
}

#[test]
fn axes_without_a_producer_are_refused_by_name() {
    refuses_without("--stockcore-wheel", "python.stockcore_wheel_sha256");
    refuses_without("--asset-manifest", "ui.asset_manifest_sha256");
    refuses_without("--python-version", "--python-version");
    refuses_without("--artifact-dir", "rust.stock_runtime_sha256");
}

/// The two tree-derived axes are functions of the checkout, not of the flags:
/// a member's bytes, and the set of members itself, are what move them.
#[test]
fn the_tree_derived_axes_follow_the_committed_tree() {
    let fixture = Fixture::new(true);
    let first = fixture.root.join("first.json");
    assert_eq!(fixture.produce(&first).status.code(), Some(0));
    let before: Value = serde_json::from_slice(&fs::read(&first).unwrap()).unwrap();

    // One byte of one proto: the proto axis moves, the package axis does not.
    write(
        &fixture
            .repo
            .join("rust/stock-domain/proto/stock_ipc.v1.proto"),
        b"package stock.ipc.v1;
// one comment
",
    );
    fixture.commit("edit a proto");
    let second = fixture.root.join("second.json");
    assert_eq!(fixture.produce(&second).status.code(), Some(0));
    let edited: Value = serde_json::from_slice(&fs::read(&second).unwrap()).unwrap();
    assert_ne!(
        edited.pointer("/schemas/proto_sha256"),
        before.pointer("/schemas/proto_sha256")
    );
    assert_eq!(edited["package_set_hash"], before["package_set_hash"]);

    // A second strategy package joins the set without any new flag.
    write(
        &fixture
            .repo
            .join("strategies/packages/ACC/1.0.0/strategy.toml"),
        b"id = \"ACC\"
",
    );
    fixture.commit("add a package");
    let third = fixture.root.join("third.json");
    // No new flag: the declaration is dropped and the tree supplies the set.
    let grown_arguments = without(fixture.arguments(&third), "--package-set");
    let output = fixture.run(&grown_arguments);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let grown: Value = serde_json::from_slice(&fs::read(&third).unwrap()).unwrap();
    assert_ne!(grown["package_set_hash"], edited["package_set_hash"]);
    assert_eq!(
        grown.pointer("/schemas/proto_sha256"),
        edited.pointer("/schemas/proto_sha256")
    );
    for manifest in [&before, &edited, &grown] {
        for pointer in ["/schemas/proto_sha256", "/package_set_hash"] {
            assert_eq!(
                manifest.pointer(pointer).unwrap().as_str().map(str::len),
                Some(64)
            );
        }
    }
}

/// `config_schema_hash` is the boot contract in code, not a file: IN-0044's
/// configuration schema exists only as `stock_runtime::config`, so the axis is
/// that kernel's own identity. Three properties carry it — the axis equals the
/// kernel's digest, a policy *data* file under `config/` does not move it, and
/// the retired `--config-schema` flag is refused by name instead of overriding
/// it.
#[test]
fn the_config_schema_axis_is_the_boot_contract_in_code() {
    let identity = stock_runtime::config::current_config_schema_identity().unwrap();
    let fixture = Fixture::new(true);
    let first = fixture.root.join("first.json");
    assert_eq!(fixture.produce(&first).status.code(), Some(0));
    let before: Value = serde_json::from_slice(&fs::read(&first).unwrap()).unwrap();
    assert_eq!(before["config_schema_hash"], identity.digest());
    assert_eq!(identity.schema(), "runtime-config.v2");
    assert_ne!(
        before["config_schema_hash"].as_str().unwrap(),
        sha256(&fixture.repo.join("config/external_context_policy.json")),
        "the axis must not be a file digest"
    );

    // Policy data changes; the configuration *schema* did not.
    write(
        &fixture.repo.join("config/external_context_policy.json"),
        b"{\"weight\": 1}\n",
    );
    fixture.commit("edit policy data");
    let second = fixture.root.join("second.json");
    assert_eq!(fixture.produce(&second).status.code(), Some(0));
    let edited: Value = serde_json::from_slice(&fs::read(&second).unwrap()).unwrap();
    assert_eq!(edited["config_schema_hash"], identity.digest());

    // The retired flag cannot declare the axis, and refuses before anything is
    // written.
    let third = fixture.root.join("third.json");
    let mut arguments = fixture.arguments(&third);
    arguments.push("--config-schema".into());
    arguments.push(
        fixture
            .repo
            .join("config/external_context_policy.json")
            .display()
            .to_string(),
    );
    let output = fixture.run(&arguments);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(message.contains("config_schema_hash"), "{message}");
    assert!(message.contains("retired"), "{message}");
    assert!(!third.exists());
}

/// The set flags are assertions about the checkout. Declaring a set the tree
/// does not hold means the operator and the checkout disagree about what this
/// release contains, and the manifest is refused rather than quietly produced
/// from the tree's own membership.
#[test]
fn a_membership_assertion_that_disagrees_with_the_tree_is_refused() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");

    // One member left out of the declaration.
    let full = fixture.arguments(&out);
    let dropped = fixture
        .repo
        .join("rust/stock-strategy/proto/stock_strategy.v1.proto");
    let mut trimmed = Vec::new();
    let mut index = 0;
    while index < full.len() {
        if full[index] == "--proto" && full[index + 1] == dropped.display().to_string() {
            index += 2;
            continue;
        }
        trimmed.push(full[index].clone());
        index += 1;
    }
    let output = fixture.run(&trimmed);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let message = stderr(&output);
    assert!(message.contains("schemas.proto_sha256"), "{message}");
    assert!(message.contains("--proto declared"), "{message}");
    assert!(!out.exists());

    // One member too many.
    let mut extra = fixture.arguments(&out);
    extra.push("--package-set".into());
    extra.push(fixture.repo.join("uv.lock").display().to_string());
    let output = fixture.run(&extra);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("package_set_hash"),
        "{}",
        stderr(&output)
    );
    assert!(!out.exists());

    // A declared member that is not in the checkout at all.
    let mut outside = fixture.arguments(&out);
    outside.push("--proto".into());
    outside.push(
        fixture
            .artifacts
            .join("stock-runtime.exe")
            .display()
            .to_string(),
    );
    let output = fixture.run(&outside);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("outside --repo"),
        "{}",
        stderr(&output)
    );
    assert!(!out.exists());
}

#[test]
fn a_manifest_the_constructor_rejects_is_never_written() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    let mut arguments = fixture.arguments(&out);
    let target = arguments.iter().position(|a| a == "--target").unwrap() + 1;
    arguments[target] = "   ".into();
    let output = fixture.run(&arguments);
    assert_eq!(output.status.code(), Some(2));
    let message = stderr(&output);
    assert!(message.contains("release_bundle.target"), "{message}");
    assert!(
        !out.exists(),
        "validation failure must not leave bytes behind"
    );
    assert_eq!(
        fs::read_dir(&fixture.root)
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_type().unwrap().is_file())
            .count(),
        0,
        "no staging file may survive either"
    );
}

#[test]
fn an_existing_manifest_is_never_overwritten() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    assert_eq!(fixture.produce(&out).status.code(), Some(0));
    let original = fs::read(&out).unwrap();
    let output = fixture.produce(&out);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("never overwritten"));
    assert_eq!(fs::read(&out).unwrap(), original);
}

#[test]
fn a_supply_chain_binding_is_read_out_of_a_verify_repo_report() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    let binding = serde_json::json!({
        "sha256": "a".repeat(64),
        "summary": {"status": "NOT_VERIFIED", "component_count": 0, "vulnerability_count": 0},
    });
    let report = fixture.root.join("verify_repo.latest.json");
    fs::write(
        &report,
        serde_json::to_vec(&serde_json::json!({
            "schema": "verify_repo.v1", "supply_chain": binding,
        }))
        .unwrap(),
    )
    .unwrap();
    let mut arguments = fixture.arguments(&out);
    arguments.push("--supply-chain".into());
    arguments.push(report.display().to_string());
    let output = fixture.run(&arguments);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let manifest: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(manifest["supply_chain"], binding);
}

#[test]
fn the_produced_manifest_is_what_verify_platform_100_reads() {
    let fixture = Fixture::new(true);
    let out = fixture.root.join("manifest.json");
    assert_eq!(fixture.produce(&out).status.code(), Some(0));
    let output = Command::new(VERIFY)
        .args(["--bundle", &out.display().to_string(), "--init-registry"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let registry: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(registry["schema"], "platform_check_registry.v1");
    let manifest: Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    let checks = registry["checks"].as_array().unwrap();
    assert!(!checks.is_empty());
    for check in checks {
        assert_eq!(check["release_bundle_id"], manifest["release_bundle_id"]);
        // Every row starts NOT_RUN: a manifest is not evidence.
        assert_eq!(check["status"], "NOT_RUN");
    }
}
