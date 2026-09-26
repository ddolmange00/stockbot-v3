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
//! | `schemas.proto_sha256` | every tracked `*.proto` ([`PROTO_SET`]) |
//! | `package_set_hash` | every tracked file under `strategies/packages` ([`PACKAGE_SET`]) |
//! | `broker_error_taxonomy_identity` | `stock_execution::current_broker_error_taxonomy_identity` |
//! | `config_schema_hash` | `stock_runtime::config::current_config_schema_identity` |
//!
//! The three lock digests are the **raw file digests** on purpose:
//! `stock_runtime::supply_chain` compares each of them against the digest of
//! the very bytes the supply-chain inventory was taken from, so any other
//! encoding would make every manifest NOT_VERIFIED.
//!
//! # The two tree-derived sets
//!
//! §1 names `proto_sha256` and `package_set_hash` and defines neither, so the
//! rule is derived from where those contracts actually live rather than
//! invented:
//!
//! * `schemas.proto_sha256` sits beside `semantic_abi_sha256` and
//!   `strategy_package_schema_sha256`, and both of those are the digest of a
//!   schema *file*. The proto axis is the same thing for the schema that has
//!   two files: `rust/stock-domain/proto/stock_ipc.v1.proto` and
//!   `rust/stock-strategy/proto/stock_strategy.v1.proto`. §1 never says
//!   "descriptor set", and producing one would need `protoc`, which this
//!   repository's build does not have as an input.
//! * `package_set_hash` is the identity of the strategy packages a release
//!   carries. Their canonical form in this tree is the authoring source under
//!   `strategies/packages/<ID>/<VERSION>/`. The compiled `package_hash`
//!   (`stock_domain::package::package_hash`) would be the stronger identity;
//!   it is a function of the compiler and engine versions
//!   (`stock_strategy::COMPILER_VERSION`/`ENGINE_VERSION`), and moving this
//!   axis onto it would change every release identity, so it stays a
//!   separate release-manifest revision.
//!
//! Both fold **path and bytes**: the members are repository paths, and a proto
//! moved to another package or a package published under a different id/version
//! is a different contract set even when the bytes are identical.
//!
//! `--proto` and `--package-set` remain accepted, as **membership assertions**:
//! the declared files must be exactly the set the tree holds, so a proto added
//! or removed without the operator noticing refuses the manifest instead of
//! silently changing the axis.
//!
//! # The two code-derived identities
//!
//! `broker_error_taxonomy_identity` and `config_schema_hash` are computed from
//! **declared behavior**, not from a file. Neither contract exists as a document
//! in this tree: the broker-error classes and their next-action policy are the
//! `stock-execution` kernel, and IN-0044's configuration schema is
//! `stock_runtime::config::RuntimeConfigSnapshot` — whose contract string is
//! `CONFIG_SCHEMA = "runtime-config.v2"` — with no schema document anywhere and
//! nothing under `config/` but policy *data*. Digesting a source file would put
//! its comments into the release identity; digesting a bare version string would
//! pin a label instead of a contract. So each kernel renders its own identity
//! from what it declares and this binary copies it. `config_schema_hash` is
//! `ConfigSchemaIdentity::digest`, the 64-hex `ReleaseBundle` requires; the
//! `runtime-config.v2` generation it was taken over is inside that digest and is
//! printed on the success line.
//!
//! Supplied by the operator, because this repository contains no canonical
//! producer for them and guessing one would be exactly the *"대충 다 됨"* §1
//! forbids:
//!
//! - `rust.stock_runtime_sha256`, `rust.stock_execd_sha256`,
//!   `rust.stock_surface_sha256` — build outputs, not tree contents
//!   (`--stock-runtime` / `--stock-execd` / `--stock-surface`, or
//!   `--artifact-dir` holding all three). All three services now have a
//!   `[[bin]]` in `stock-host`, so one `--artifact-dir` covers them.
//! - `python.version`, `python.stockcore_wheel_sha256` — `pyproject.toml` pins
//!   the minor (`>=3.12,<3.13`), not the patch release, so the operator names
//!   it and anything but `3.12.N` is refused; the `stockcore` wheel is a
//!   maturin output.
//! - `ui.asset_manifest_sha256` — the desk build is `vite-plugin-singlefile`
//!   and emits no asset manifest.
//!
//! Each operator-declared axis is the digest of the one file declared for it.
//! `--config-schema` is **retired** and refused by name: that axis is derived
//! from the boot contract in code now, and accepting a file for it would let a
//! release claim a configuration schema this build does not implement.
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
    "  [--proto FILE...] [--package-set FILE...]  (assert the tree's membership)\n",
    "Exit 0: manifest written; 2: refused (nothing written)."
);

/// A manifest axis derived from every tracked file matching one pathspec.
struct TreeSet {
    /// Manifest field this produces.
    axis: &'static str,
    /// Flag that asserts its membership.
    flag: &'static str,
    /// `git ls-files` pathspec naming the members.
    pathspec: &'static str,
    /// Domain separator of this axis's encoding. Distinct per axis, so the same
    /// bytes under two axes never produce the same digest.
    domain: &'static [u8],
}

/// Both proto contracts of the workspace.
const PROTO_SET: TreeSet = TreeSet {
    axis: "schemas.proto_sha256",
    flag: "--proto",
    pathspec: "*.proto",
    domain: b"stockbot.release-bundle.proto-set.v1\0",
};

/// The authoring source of every strategy package the release carries.
const PACKAGE_SET: TreeSet = TreeSet {
    axis: "package_set_hash",
    flag: "--package-set",
    pathspec: "strategies/packages",
    domain: b"stockbot.release-bundle.package-set.v1\0",
};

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
    /// Membership assertion for [`PROTO_SET`]; the digest is the tree's.
    proto: Vec<PathBuf>,
    /// Membership assertion for [`PACKAGE_SET`]; the digest is the tree's.
    package_set: Vec<PathBuf>,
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
            // Named rather than swept up by the unknown-argument arm below: an
            // older runbook has to be told why the flag is gone, not only that
            // it is.
            "--config-schema" => {
                return Err(format!(
                    "{key} is retired: config_schema_hash is derived from the boot contract in \
                     code (stock_runtime::config::current_config_schema_identity), and no schema \
                     document exists to declare\n{USAGE}"
                )
                .into());
            }
            _ => return Err(format!("unknown argument {key}\n{USAGE}").into()),
        }
    }
    Ok(Some(args))
}

fn required<T>(slot: Option<T>, key: &str) -> Result<T> {
    slot.ok_or_else(|| format!("missing {key}\n{USAGE}").into())
}

/// The interpreter the release runs on, as `python --version` prints it.
///
/// `pyproject.toml` pins `requires-python = ">=3.12,<3.13"` and `uv.lock`
/// resolves `==3.12.*` (GPT-AUTO-CHECK 0065-A P1-3), so a bundle may only
/// record a 3.12 patch release: `3.12.N`. Anything else — 3.11, 3.13, a bare
/// `3.12` or a range — is a manifest that names an interpreter the lock was
/// not resolved for.
fn python_version(value: String) -> Result<String> {
    let patch = value.strip_prefix("3.12.").unwrap_or_default();
    if patch.is_empty() || !patch.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!(
            "--python-version {value:?}: this release is pinned to CPython 3.12.x \
             (pyproject.toml requires-python, uv.lock)"
        )
        .into());
    }
    Ok(value)
}

fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn read(path: &Path, axis: &str) -> Result<Vec<u8>> {
    fs::read(path).map_err(|error| format!("{axis}: {}: {error}", path.display()).into())
}

/// The members of a tree-derived set, repository-relative and sorted.
///
/// `git ls-files` is the membership, so an untracked file cannot enter an axis
/// and a tracked one cannot be left out of it by forgetting a flag.
fn members(repo: &Path, set: &TreeSet) -> Result<Vec<String>> {
    let listed = git(repo, &["ls-files", "-z", "--", set.pathspec])?;
    let mut members: Vec<String> = listed
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    members.sort();
    if members.is_empty() {
        return Err(format!(
            "{}: no tracked file matches {} in {}",
            set.axis,
            set.pathspec,
            repo.display()
        )
        .into());
    }
    Ok(members)
}

/// Refuses unless the operator declared exactly the set the tree holds.
///
/// The flags are assertions, not inputs: the digest is the tree's either way,
/// so a declaration that disagrees means the operator and the checkout disagree
/// about what this release contains, and that is the moment to stop.
fn assert_membership(
    repo: &Path,
    set: &TreeSet,
    declared: &[PathBuf],
    tree: &[String],
) -> Result<()> {
    let root = fs::canonicalize(repo).map_err(|error| format!("{}: {error}", set.axis))?;
    let mut given = Vec::new();
    for path in declared {
        let resolved = fs::canonicalize(path)
            .map_err(|error| format!("{}: {}: {error}", set.axis, path.display()))?;
        let relative = resolved.strip_prefix(&root).map_err(|_| {
            format!(
                "{}: {} is outside --repo; this axis is derived from the tree",
                set.axis,
                path.display()
            )
        })?;
        given.push(relative.to_string_lossy().replace('\\', "/"));
    }
    given.sort();
    if given != tree {
        return Err(format!(
            "{}: {} declared {given:?}, but {} holds {tree:?}",
            set.axis, set.flag, set.pathspec
        )
        .into());
    }
    Ok(())
}

/// A tree-derived axis: a domain-separated fold over every member's repository
/// path and bytes, both length-prefixed, in sorted path order.
///
/// The path is inside the digest because it is the member's identity: a proto
/// moved into another package, or a package published under a different
/// id/version, is a different contract set even with identical bytes.
fn tree_set_digest(repo: &Path, set: &TreeSet, declared: &[PathBuf]) -> Result<String> {
    let tree = members(repo, set)?;
    if !declared.is_empty() {
        assert_membership(repo, set, declared, &tree)?;
    }
    let mut hash = Sha256::new();
    hash.update(set.domain);
    hash.update((tree.len() as u64).to_be_bytes());
    for member in &tree {
        let bytes = read(&repo.join(member), set.axis)?;
        hash.update((member.len() as u64).to_be_bytes());
        hash.update(member.as_bytes());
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
    let config_schema = stock_runtime::config::current_config_schema_identity()
        .map_err(|error| format!("config_schema_hash: {error}"))?;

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
            "version": python_version(required(args.python_version, "--python-version")?)?,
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
            "proto_sha256": tree_set_digest(&repo, &PROTO_SET, &args.proto)?,
        },
        "broker_error_taxonomy_identity": taxonomy.as_str(),
        "supply_chain": match args.supply_chain.as_deref() {
            Some(path) => supply_chain(path)?,
            None => Value::Null,
        },
        "package_set_hash": tree_set_digest(&repo, &PACKAGE_SET, &args.package_set)?,
        "config_schema_hash": config_schema.digest(),
        "built_at_ns": built_at_ns,
        "target": target,
    });

    let mut bytes = serde_json::to_vec_pretty(&manifest)?;
    bytes.push(b'\n');
    // Only bytes the consumer's own decoder and constructor accept are written.
    let release = ReleaseBundle::try_from(decode::<ReleaseBundleDraft>(&bytes)?)?;
    publish(&out, &bytes)?;
    println!(
        "release_bundle {} identity={} config_schema={} out={} built_at_ns={built_at_ns}{}",
        release.release_bundle_id(),
        release.identity().as_str(),
        config_schema.schema(),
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
    fn a_declared_operator_input_is_its_own_file_digest() {
        let directory = std::env::temp_dir().join(format!("rb-unit-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let path = directory.join("one.bin");
        fs::write(&path, b"payload").unwrap();
        assert_eq!(
            operator_digest(Some(&path), "axis", "--flag").unwrap(),
            digest(b"payload")
        );
        fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn an_undeclared_operator_axis_names_its_axis_and_flag() {
        let error = operator_digest(None, "ui.asset_manifest_sha256", "--asset-manifest")
            .expect_err("no producer exists");
        let message = error.to_string();
        assert!(message.contains("ui.asset_manifest_sha256"), "{message}");
        assert!(message.contains("--asset-manifest"), "{message}");
    }

    /// The retired flag is refused by name, naming the producer that replaced it.
    #[test]
    fn the_retired_config_schema_flag_is_refused_by_name() {
        let error = parse(
            ["--config-schema", "config/external_context_policy.json"]
                .into_iter()
                .map(str::to_owned),
        )
        .expect_err("--config-schema is retired");
        let message = error.to_string();
        assert!(message.contains("config_schema_hash"), "{message}");
        assert!(
            message.contains("current_config_schema_identity"),
            "{message}"
        );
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
