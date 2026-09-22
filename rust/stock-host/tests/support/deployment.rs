//! Shared deployment fixture: a real `ReleaseBundle` manifest plus a `host_deployment.v1`
//! document, so the deployment adapter is exercised through its actual inputs.
#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

/// Writes `release-bundle.json` under `root` and returns its path. `digests` supplies the
/// service artifact hashes (a rollback boot checksums the installed binaries against them).
pub fn write_release_bundle(root: &Path, digests: (String, String)) -> PathBuf {
    let data: Value =
        serde_json::from_str(include_str!("../../../../tests/fixtures/supply_chain.json")).unwrap();
    let hash = "1".repeat(64);
    let bundle = json!({
        "release_bundle_id": "rb-host-deployment", "source": data["source"],
        "rust": {"toolchain": "1.97.1", "cargo_lock_sha256": data["locks"]["cargo"],
            "stock_runtime_sha256": digests.0, "stock_execd_sha256": digests.1,
            "stock_surface_sha256": hash},
        "python": {"version": "3.12", "uv_lock_sha256": data["locks"]["python"],
            "stockcore_wheel_sha256": hash},
        "ui": {"pnpm_lock_sha256": data["locks"]["pnpm"], "asset_manifest_sha256": hash},
        "schemas": {"semantic_abi_sha256": hash, "strategy_package_schema_sha256": hash,
            "proto_sha256": hash},
        "broker_error_taxonomy_identity": format!("broker-error.v1:sha256:{hash}"),
        "supply_chain": data["binding"], "package_set_hash": hash, "config_schema_hash": hash,
        "built_at_ns": 10, "target": "x86_64-pc-windows-msvc"
    });
    let path = root.join("release-bundle.json");
    fs::write(&path, serde_json::to_vec_pretty(&bundle).unwrap()).unwrap();
    path
}

pub fn sha256_of(path: &Path) -> String {
    hex::encode(Sha256::digest(fs::read(path).unwrap()))
}

/// A clean deployment document: an empty legacy root (no live daemon, no autostart residue,
/// no legacy holdings) and the credential ownership an installer attests to.
///
/// `legacy_task_store` names an empty directory under `root`. The cold-boot inventory walks
/// the scheduled-task store, and a test must not read this machine's real
/// `%SystemRoot%\System32\Tasks` — its result would depend on whatever Windows happens to
/// have registered, and on whether the test runner is an administrator.
pub fn write_deployment(
    root: &Path,
    release_bundle: &Path,
    legacy_root: &Path,
    rollback_from_revision: Option<u64>,
) -> PathBuf {
    let task_store = empty_task_store(root);
    let document = json!({
        "schema": "host_deployment.v1",
        "release_bundle": release_bundle,
        "legacy_root": legacy_root,
        "legacy_task_store": task_store,
        "credentials": {
            "broker_owner": "STOCK_EXECD",
            "runtime_has_broker_credentials": false,
            "surface_has_broker_credentials": false,
            "isolated_service_identity": true
        },
        "minimum_disk_bytes": 1_024,
        "observation_max_age_ns": 60_000_000_000_i64,
        // A test must never reach a real time server: the answer would depend on
        // this machine's network and on the internet. The declared source is a
        // loopback address nothing is listening on, so the host measures nothing,
        // reports `clock.status = UNKNOWN` and fail-closes new risk — which is
        // what every fixture here already asserts through `new_risk_blocked`. A
        // golden that wants a healthy clock starts its own responder and
        // rewrites this field.
        "clock_sync": {
            "servers": [unanswered_address()],
            "timeout_ns": 200_000_000,
            "max_rtt_ns": 250_000_000,
            "skew_budget_ns": 1_000_000_000_i64,
            "max_age_ns": 300_000_000_000_i64
        },
        "rollback_from_revision": rollback_from_revision
    });
    let path = root.join("deployment.json");
    fs::write(&path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    path
}

/// A loopback `host:port` nothing is bound to. The socket is opened only to
/// learn a free port and is closed again, so a datagram sent there is refused
/// instead of answered.
pub fn unanswered_address() -> String {
    std::net::UdpSocket::bind(("127.0.0.1", 0))
        .and_then(|socket| socket.local_addr())
        .expect("a loopback UDP port")
        .to_string()
}

/// An isolated, enumerable and empty scheduled-task store.
pub fn empty_task_store(root: &Path) -> PathBuf {
    let store = root.join("task-store");
    fs::create_dir_all(&store).unwrap();
    store
}

/// An empty legacy Python deployment tree: it exists (so the observation is meaningful) and
/// holds no interpreter, no autostart reference and no `runtime_state.json`.
pub fn empty_legacy_root(root: &Path) -> PathBuf {
    let legacy = root.join("legacy-deployment");
    fs::create_dir_all(legacy.join(".venv/Scripts")).unwrap();
    legacy
}
