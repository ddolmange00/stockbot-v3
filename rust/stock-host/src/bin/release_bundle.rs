//! Offline `ReleaseBundle` manifest producer (`plan/impl/IMP-95-100-RELEASE.md` §1).
//!
//! `verify_platform_100` verifies a manifest; nothing in this repository wrote
//! one outside test fixtures, so §1's *"이 빌드가 이 증거로 검증됐다"* had no
//! first input. This binary is that input: it reads the axes §1 names from the
//! tree they actually live in, refuses the ones this repository has no
//! canonical producer for instead of inventing them, and writes only bytes that
//! already round-tripped through `ReleaseBundleDraft` → [`ReleaseBundle`].
//!
//! # Which axis comes from where
//!
//! Derived from the repository, and refused by name when absent — a manifest
//! that describes an absent lock or schema describes no build:
//!
//! | manifest axis | producer |
//! |---|---|
//! | `source.git_commit` / `git_tree` / `dirty` | `git rev-parse` / `git status --porcelain` |
//! | `rust.toolchain` | `rust/rust-toolchain.toml` `[toolchain] channel` |
//! | `rust.cargo_lock_sha256` | `rust/Cargo.lock` |
//! | `python.uv_lock_sha256` | `uv.lock` |
//! | `ui.pnpm_lock_sha256` | `stockbot/surface/dashboard/v2/pnpm-lock.yaml` |
//! | `schemas.semantic_abi_sha256` | `strategies/schema/semantic_abi.v1.json` |
//! | `schemas.strategy_package_schema_sha256` | `strategies/schema/strategy_package.v1.json` |
//! | `broker_error_taxonomy_identity` | `stock_execution::current_broker_error_taxonomy_identity` |
//!
//! The three lock digests are the **raw file digests** on purpose:
//! `stock_runtime::supply_chain` compares each of them against the digest of
//! the very bytes the supply-chain inventory was taken from, so any other
//! encoding would make every manifest NOT_VERIFIED.
//!
//! Supplied by the operator, because this repository contains no canonical
//! producer for them and guessing one would be exactly the *"대충 다 됨"* §1
//! forbids:
//!
//! - `rust.stock_runtime_sha256`, `rust.stock_execd_sha256`,
//!   `rust.stock_surface_sha256` — build outputs, not tree contents
//!   (`--stock-runtime` / `--stock-execd` / `--stock-surface`, or
//!   `--artifact-dir` holding all three). `stock-surface` has no `[[bin]]` in
//!   this workspace at all, so it has no default even when the others do.
//! - `python.version`, `python.stockcore_wheel_sha256` — `pyproject.toml` pins
//!   a range (`>=3.11`), not a version, and the `stockcore` wheel is a maturin
//!   output.
//! - `ui.asset_manifest_sha256` — the desk build is `vite-plugin-singlefile`
//!   and emits no asset manifest.
//! - `schemas.proto_sha256` — two proto contracts exist
//!   (`stock-domain/proto/stock_ipc.v1.proto`,
//!   `stock-strategy/proto/stock_strategy.v1.proto`) and no rule anywhere says
//!   how one digest covers both, so the operator declares the membership.
//! - `package_set_hash`, `config_schema_hash` — no file or function in the tree
//!   produces either.
//!
//! A file-set axis given exactly one path is that file's digest. Given several,
//! it is a domain-separated fold over the bytes in the declared order
//! ([`file_set_digest`]) — never over path names, so the digest does not depend
//! on where the operator keeps the inputs.
//!
//! # What this binary deliberately does not decide
//!
//! [`ReleaseBundle::promotable`] is not called. It needs the supply-chain
//! evidence objects resolved from bytes, which is `verify_platform_100`'s job;
//! calling it here would report `NOT_VERIFIED` on every run and teach nothing.
//! A dirty tree is refused before any digest is taken instead (§1 *dirty
//! build는 promotion 불가*), because a dirty tree's bytes match no commit and
//! no evidence taken against them can be re-derived.

use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use stock_runtime::release::verification::decode;
use stock_runtime::release::{ReleaseBundle, ReleaseBundleDraft};

const USAGE: &str = concat!(
    "release_bundle --repo ROOT --target TRIPLE --out NEW_MANIFEST\n",
    "  [--release-id ID] [--built-at-ns NS] [--supply-chain JSON]\n",
    "  [--artifact-dir DIR] [--stock-runtime FILE] [--stock-execd FILE] [--stock-surface FILE]\n",
    "  --python-version VERSION --stockcore-wheel FILE --asset-manifest FILE\n",
    "  --proto FILE... --package-set FILE... --config-schema FILE...\n",
    "Exit 0: manifest written; 2: refused (nothing written)."
);

/// Domain separator of the multi-input file-set encoding.
const FILE_SET_DOMAIN: &[u8] = b"stockbot.release-bundle.file-set.v1\0";

/// `[toolchain] channel` lives here; `rust.toolchain` is that string.
const TOOLCHAIN: &str = "rust/rust-toolchain.toml";

/// Repository-derived axes: (manifest field, path).
const CARGO_LOCK: (&str, &str) = ("rust.cargo_lock_sha256", "rust/Cargo.lock");
const UV_LOCK: (&str, &str) = ("python.uv_lock_sha256", "uv.lock");
const PNPM_LOCK: (&str, &str) = (
    "ui.pnpm_lock_sha256",
    "stockbot/surface/dashboard/v2/pnpm-lock.yaml",
);
const SEMANTIC_ABI: (&str, &str) = (
    "schemas.semantic_abi_sha256",
    "strategies/schema/semantic_abi.v1.json",
);
const PACKAGE_SCHEMA: (&str, &str) = (
    "schemas.strategy_package_schema_sha256",
    "strategies/schema/strategy_package.v1.json",
);

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Debug, Default)]
struct Args {
    repo: Option<PathBuf>,
    target: Option<String>,
    out: Option<PathBuf>,
    release_id: Option<String>,
    built_at_ns: Option<i64>,
    supply_chain: Option<PathBuf>,
    artifact_dir: Option<PathBuf>,
    stock_runtime: Option<PathBuf>,
    stock_execd: Option<PathBuf>,
    stock_surface: Option<PathBuf>,
    python_version: Option<String>,
    stockcore_wheel: Option<PathBuf>,
    asset_manifest: Option<PathBuf>,
    proto: Vec<PathBuf>,
    package_set: Vec<PathBuf>,
    config_schema: Vec<PathBuf>,
}

fn once<T>(slot: &mut Option<T>, key: &str, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(format!("duplicate argument {key}").into());
    }
    Ok(())
}

/// Parses the command line, rejecting unknown and repeated single-value keys.
///
/// `Ok(None)` means `--help` was asked for and printed.
fn parse(input: impl Iterator<Item = String>) -> Result<Option<Args>> {
    let mut args = Args::default();
    let mut input = input;
    while let Some(key) = input.next() {
        if key == "--help" {
            println!("{USAGE}");
            return Ok(None);
        }
        let value = input
            .next()
            .ok_or_else(|| format!("missing value for {key}\n{USAGE}"))?;
        let path = PathBuf::from(&value);
        match key.as_str() {
            "--repo" => once(&mut args.repo, &key, path)?,
            "--target" => once(&mut args.target, &key, value)?,
            "--out" => once(&mut args.out, &key, path)?,
            "--release-id" => once(&mut args.release_id, &key, value)?,
            "--built-at-ns" => {
                let parsed = value
                    .parse::<i64>()
                    .map_err(|error| format!("--built-at-ns: {error}"))?;
                once(&mut args.built_at_ns, &key, parsed)?;
            }
            "--supply-chain" => once(&mut args.supply_chain, &key, path)?,
            "--artifact-dir" => once(&mut args.artifact_dir, &key, path)?,
            "--stock-runtime" => once(&mut args.stock_runtime, &key, path)?,
            "--stock-execd" => once(&mut args.stock_execd, &key, path)?,
            "--stock-surface" => once(&mut args.stock_surface, &key, path)?,
            "--python-version" => once(&mut args.python_version, &key, value)?,
            "--stockcore-wheel" => once(&mut args.stockcore_wheel, &key, path)?,
            "--asset-manifest" => once(&mut args.asset_manifest, &key, path)?,
            "--proto" => args.proto.push(path),
            "--package-set" => args.package_set.push(path),
            "--config-schema" => args.config_schema.push(path),
            _ => return Err(format!("unknown argument {key}\n{USAGE}").into()),
        }
    }
    Ok(Some(args))
}

fn required<T>(slot: Option<T>, key: &str) -> Result<T> {
    slot.ok_or_else(|| format!("missing {key}\n{USAGE}").into())
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn read(path: &Path, axis: &str) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| format!("{axis}: {}: {error}", path.display()).into())
}

/// One declared input is its own digest; several are folded, length-prefixed,
/// in the declared order. Path names are excluded so the same bytes produce the
/// same axis on any machine.
fn file_set_digest(paths: &[PathBuf], axis: &str, flag: &str) -> Result<String> {
    let [first, rest @ ..] = paths else {
        return Err(format!(
            "{axis} has no canonical producer in this repository; declare its inputs with {flag} FILE (repeatable)"
        )
        .into());
    };
    let first = read(first, axis)?;
    if rest.is_empty() {
        return Ok(digest(&first));
    }
    let mut hash = Sha256::new();
    hash.update(FILE_SET_DOMAIN);
    hash.update((paths.len() as u64).to_be_bytes());
    for bytes in std::iter::once(Ok(first)).chain(rest.iter().map(|path| read(path, axis))) {
        let bytes = bytes?;
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(&bytes);
    }
    Ok(hex::encode(hash.finalize()))
}

/// A single operator-declared file. Absent means refused by axis name, so the
/// message says which axis this repository cannot derive and how to supply it.
fn operator_digest(path: Option<&PathBuf>, axis: &str, flag: &str) -> Result<String> {
    let path = path.ok_or_else(|| {
        format!("{axis} has no canonical producer in this repository; supply it with {flag} FILE")
    })?;
    Ok(digest(&read(path, axis)?))
}

/// A repository-derived axis. Absent means refused, never defaulted.
fn repo_digest(repo: &Path, (axis, relative): (&str, &str)) -> Result<String> {
    let path = repo.join(relative);
    if !path.is_file() {
        return Err(format!("{axis}: {relative} is missing from {}", repo.display()).into());
    }
    Ok(digest(&read(&path, axis)?))
}

/// A build output. `--artifact-dir` accepts the executable with or without the
/// Windows suffix; neither present is refused by axis name.
fn artifact_digest(
    explicit: Option<&PathBuf>,
    dir: Option<&PathBuf>,
    name: &str,
    axis: &str,
    flag: &str,
) -> Result<String> {
    if let Some(path) = explicit {
        return Ok(digest(&read(path, axis)?));
    }
    if let Some(dir) = dir {
        for candidate in [dir.join(format!("{name}.exe")), dir.join(name)] {
            if candidate.is_file() {
                return Ok(digest(&read(&candidate, axis)?));
            }
        }
        return Err(format!(
            "{axis}: neither {name} nor {name}.exe is in {}; pass {flag} FILE",
            dir.display()
        )
        .into());
    }
    Err(
        format!("{axis}: build output, not a tree file; pass {flag} FILE or --artifact-dir DIR")
            .into(),
    )
}

fn git(repo: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(arguments)
        .output()
        .map_err(|error| format!("git {}: {error}", arguments.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )
        .into());
    }
    String::from_utf8(output.stdout)
        .map_err(|error| format!("git {}: {error}", arguments.join(" ")).into())
}

/// `[toolchain] channel`, the one place this workspace states its toolchain.
fn toolchain(repo: &Path) -> Result<String> {
    let path = repo.join(TOOLCHAIN);
    let text = String::from_utf8(read(&path, "rust.toolchain")?)
        .map_err(|error| format!("rust.toolchain: {}: {error}", path.display()))?;
    let document: toml::Value =
        toml::from_str(&text).map_err(|error| format!("rust.toolchain: {error}"))?;
    document
        .get("toolchain")
        .and_then(|table| table.get("channel"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            format!("rust.toolchain: {TOOLCHAIN} declares no [toolchain] channel").into()
        })
}

/// `verify_repo.py` writes the only supply-chain binding this repository
/// produces, inside its report; a bare binding document is accepted too.
fn supply_chain(path: &Path) -> Result<Value> {
    let bytes = read(path, "supply_chain")?;
    let document: Value = serde_json::from_slice(&bytes)
        .map_err(|error| format!("supply_chain: {}: {error}", path.display()))?;
    if document.get("schema") == Some(&Value::String("verify_repo.v1".into())) {
        return Ok(document.get("supply_chain").cloned().unwrap_or(Value::Null));
    }
    Ok(document)
}

/// Writes through a sibling temporary file. The destination must not exist:
/// a manifest is the identity of one build, so overwriting one silently
/// re-labels evidence taken against the bytes it used to describe.
fn publish(destination: &Path, bytes: &[u8]) -> Result<()> {
    if destination.try_exists()? {
        return Err(format!(
            "{} already exists; a release manifest is never overwritten",
            destination.display()
        )
        .into());
    }
    let name = destination
        .file_name()
        .ok_or("--out needs a file name")?
        .to_string_lossy()
        .into_owned();
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let staging = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    let result = (|| -> Result<()> {
        let mut file = File::create_new(&staging)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&staging, destination)?;
        Ok(())
    })();
    if result.is_err() {
        fs::remove_file(&staging).ok();
    }
    result
}

fn run() -> Result<u8> {
    let Some(args) = parse(std::env::args().skip(1))? else {
        return Ok(0);
    };
    let repo = required(args.repo, "--repo")?;
    let target = required(args.target, "--target")?;
    let out = required(args.out, "--out")?;
    if out.try_exists()? {
        return Err(format!(
            "{} already exists; a release manifest is never overwritten",
            out.display()
        )
        .into());
    }

    let commit = git(&repo, &["rev-parse", "HEAD"])?.trim().to_owned();
    let tree = git(&repo, &["rev-parse", "HEAD^{tree}"])?.trim().to_owned();
    if !git(&repo, &["status", "--porcelain"])?.trim().is_empty() {
        return Err(format!(
            "{} is dirty; a dirty build corresponds to no commit and cannot be promoted \
             (IMP-95-100-RELEASE §1)",
            repo.display()
        )
        .into());
    }

    let release_id = match args.release_id {
        Some(id) => id,
        None => format!("rb-{}", &commit[..commit.len().min(12)]),
    };
    let clock_built_at = args.built_at_ns.is_none();
    let built_at_ns = match args.built_at_ns {
        Some(value) => value,
        None => i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos())
            .map_err(|error| format!("--built-at-ns: host clock out of range: {error}"))?,
    };
    let taxonomy = stock_execution::current_broker_error_taxonomy_identity()
        .map_err(|error| format!("broker_error_taxonomy_identity: {error}"))?;

    let manifest = json!({
        "release_bundle_id": release_id,
        "source": {"git_tree": tree, "git_commit": commit, "dirty": false},
        "rust": {
            "toolchain": toolchain(&repo)?,
            "cargo_lock_sha256": repo_digest(&repo, CARGO_LOCK)?,
            "stock_runtime_sha256": artifact_digest(
                args.stock_runtime.as_ref(), args.artifact_dir.as_ref(),
                "stock-runtime", "rust.stock_runtime_sha256", "--stock-runtime")?,
            "stock_execd_sha256": artifact_digest(
                args.stock_execd.as_ref(), args.artifact_dir.as_ref(),
                "stock-execd", "rust.stock_execd_sha256", "--stock-execd")?,
            "stock_surface_sha256": artifact_digest(
                args.stock_surface.as_ref(), args.artifact_dir.as_ref(),
                "stock-surface", "rust.stock_surface_sha256", "--stock-surface")?,
        },
        "python": {
            "version": required(args.python_version, "--python-version")?,
            "uv_lock_sha256": repo_digest(&repo, UV_LOCK)?,
            "stockcore_wheel_sha256": operator_digest(
                args.stockcore_wheel.as_ref(),
                "python.stockcore_wheel_sha256", "--stockcore-wheel")?,
        },
        "ui": {
            "pnpm_lock_sha256": repo_digest(&repo, PNPM_LOCK)?,
            "asset_manifest_sha256": operator_digest(
                args.asset_manifest.as_ref(),
                "ui.asset_manifest_sha256", "--asset-manifest")?,
        },
        "schemas": {
            "semantic_abi_sha256": repo_digest(&repo, SEMANTIC_ABI)?,
            "strategy_package_schema_sha256": repo_digest(&repo, PACKAGE_SCHEMA)?,
            "proto_sha256": file_set_digest(&args.proto, "schemas.proto_sha256", "--proto")?,
        },
        "broker_error_taxonomy_identity": taxonomy.as_str(),
        "supply_chain": match args.supply_chain.as_deref() {
            Some(path) => supply_chain(path)?,
            None => Value::Null,
        },
        "package_set_hash": file_set_digest(
            &args.package_set, "package_set_hash", "--package-set")?,
        "config_schema_hash": file_set_digest(
            &args.config_schema, "config_schema_hash", "--config-schema")?,
        "built_at_ns": built_at_ns,
        "target": target,
    });

    let mut bytes = serde_json::to_vec_pretty(&manifest)?;
    bytes.push(b'\n');
    // Only bytes the consumer's own decoder and constructor accept are written.
    let release = ReleaseBundle::try_from(decode::<ReleaseBundleDraft>(&bytes)?)?;
    publish(&out, &bytes)?;
    println!(
        "release_bundle {} identity={} out={} built_at_ns={built_at_ns}{}",
        release.release_bundle_id(),
        release.identity().as_str(),
        out.display(),
        if clock_built_at {
            " (host clock; not a deterministic axis)"
        } else {
            ""
        }
    );
    Ok(0)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(error) => {
            eprintln!("release_bundle: {error}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_declared_input_is_its_own_file_digest() {
        let directory = std::env::temp_dir().join(format!("rb-unit-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("one.bin");
        fs::write(&path, b"payload").unwrap();
        assert_eq!(
            file_set_digest(std::slice::from_ref(&path), "axis", "--flag").unwrap(),
            digest(b"payload")
        );
        let two = file_set_digest(&[path.clone(), path.clone()], "axis", "--flag").unwrap();
        assert_ne!(two, digest(b"payload"));
        assert_ne!(two, digest(b"payloadpayload"));
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn an_undeclared_file_set_names_its_axis_and_flag() {
        let error = file_set_digest(&[], "package_set_hash", "--package-set")
            .expect_err("no producer exists");
        let message = error.to_string();
        assert!(message.contains("package_set_hash"), "{message}");
        assert!(message.contains("--package-set"), "{message}");
    }

    #[test]
    fn repeated_single_value_arguments_are_refused() {
        let error = parse(
            ["--repo", "a", "--repo", "b"]
                .into_iter()
                .map(str::to_owned),
        )
        .expect_err("duplicate --repo");
        assert!(error.to_string().contains("duplicate argument --repo"));
    }
}
