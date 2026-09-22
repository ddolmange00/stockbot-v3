use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::{Price, Qty};
use stock_domain::time::OrderingKey;
use stock_execution::{
    IdempotencyKey, OrderEvent, OrderIntent, OrderKind, OrderRecord, PackagePin, ScenarioPin,
    TimeInForce, reduce_order,
};
use stock_runtime::release::{EvidenceRef, ReleaseBundle, ReleaseBundleDraft};

pub fn evidence(value: &str) -> EvidenceRef {
    EvidenceRef::new(value).unwrap()
}

pub fn release() -> ReleaseBundle {
    let h = "a".repeat(64);
    let draft: ReleaseBundleDraft = serde_json::from_value(serde_json::json!({
        "release_bundle_id": "offline-fault-soak",
        "source": { "git_commit": "offline-fixture", "git_tree": "offline-tree", "dirty": false },
        "rust": { "toolchain": "1.97.1", "cargo_lock_sha256": h,
            "stock_runtime_sha256": h, "stock_execd_sha256": h, "stock_surface_sha256": h },
        "python": { "version": "3.12", "uv_lock_sha256": h, "stockcore_wheel_sha256": h },
        "ui": { "pnpm_lock_sha256": h, "asset_manifest_sha256": h },
        "schemas": { "semantic_abi_sha256": h, "strategy_package_schema_sha256": h, "proto_sha256": h },
        "broker_error_taxonomy_identity": stock_execution::current_broker_error_taxonomy_identity()
            .expect("the kernel renders a canonical taxonomy identity")
            .as_str(),
        "supply_chain": null, "package_set_hash": h, "config_schema_hash": h,
        "built_at_ns": 1, "target": "offline-fixture"
    })).unwrap();
    ReleaseBundle::try_from(draft).unwrap()
}

pub fn order() -> OrderRecord {
    let instrument = InstrumentId::new("KRX:005930").unwrap();
    let intent = OrderIntent::new(
        "offline-intent",
        IdempotencyKey::derive("offline-account", &instrument, "offline-intent", 1).unwrap(),
        "offline-account",
        instrument,
        serde_json::from_str("\"BUY\"").unwrap(),
        OrderKind::Limit,
        TimeInForce::Day,
        Qty::new(10, 0).unwrap(),
        Some(Price::new(100, 0).unwrap()),
        0,
        ScenarioPin::new("offline-scenario", 1).unwrap(),
        PackagePin::new("offline-package", "a".repeat(64)).unwrap(),
        "offline-decision",
    )
    .unwrap();
    let record = OrderRecord::new(intent).unwrap();
    let record = reduce_order(&record, &OrderEvent::PreflightPassed)
        .unwrap()
        .next;
    let record = reduce_order(
        &record,
        &OrderEvent::Submitted {
            order_id: serde_json::from_str("\"offline-broker-order\"").unwrap(),
        },
    )
    .unwrap()
    .next;
    reduce_order(&record, &OrderEvent::Ack).unwrap().next
}

pub fn ordering(sequence: u64) -> OrderingKey {
    OrderingKey {
        engine_delivery_seq: sequence,
        priority_class: 2,
        source_seq: sequence,
        stable_id: format!("fixture-{sequence}"),
    }
}

/// Atomically allocates an owned temp fixture; no time, external process or network.
pub struct Scratch {
    pub root: PathBuf,
}

impl Scratch {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let root = std::env::temp_dir().join(format!(
                "stock-fault-soak-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match std::fs::create_dir(&root) {
                Ok(()) => {
                    let root = root.canonicalize().unwrap();
                    std::fs::create_dir(root.join("restored")).unwrap();
                    return Self { root };
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("temp fixture creation: {e}"),
            }
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Only explicit files owned by this fixture; never recursively delete.
        for dir in [&self.root, &self.root.join("restored")] {
            for name in [
                "state.sqlite",
                "state.sqlite-wal",
                "state.sqlite-shm",
                "backup.sqlite",
            ] {
                let _ = std::fs::remove_file(dir.join(name));
            }
        }
        let _ = std::fs::remove_dir(self.root.join("restored"));
        let _ = std::fs::remove_dir(&self.root);
    }
}
