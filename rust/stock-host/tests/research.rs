//! Durable research registration through the host's fenced runtime writer.
//!
//! The question here is the one `GPT-AUTO-CHECK-0062` P0-2 asked: the storage
//! APIs and the kernel projection both existed, and nothing composed them, so a
//! normal runtime left `trial_registry` and `repro_capsules` empty and the
//! DB-authority pin path failed closed on an empty ledger. What follows writes
//! through `stock_host::research`, restarts the process's connection, and
//! checks that the pins produced from disk are the pins produced from the
//! in-memory `TrialRegistry` — byte for byte and digest for digest.
//!
//! The fixture is `stock-runtime`'s canonical lake-pin evidence document. It is
//! included rather than restated so a change to the twenty-two `TrialSpec` axes
//! cannot leave two disagreeing copies behind.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use stock_domain::sqlite::research::{self, Recorded};
use stock_domain::sqlite::{self, WriterConnection, WriterId};
use stock_host::research::{ResearchError, record_capsule, record_trial};
use stock_runtime::lake_pins::{LakePinEvidence, produce_lake_pins};
use stock_runtime::{ReproCapsule, TrialRegistry, TrialSpec, TrialSpecHash};

const PARTITION: &str = "market=KR/tf=D1/period=2026-09";
const RECORDED_AT_NS: i64 = 1_700_000_000_000_000_000;
const FIXTURE: &str = include_str!("../../stock-runtime/tests/fixtures/lake_pin_evidence.json");

/// Session-scoped scratch database; removed on drop with its WAL siblings.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-host-research-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

/// The same open the host's durable execution performs for `runtime.sqlite`.
fn runtime_writer(path: &Path) -> WriterConnection {
    sqlite::open_with_wal(
        path,
        WriterId::StockRuntime,
        sqlite::RUNTIME_DDL,
        sqlite::RUNTIME_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockRuntime),
    )
    .expect("runtime ddl applies and the lease is free")
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture is lake_pin_evidence.v1")
}

fn spec() -> TrialSpec {
    serde_json::from_value(fixture()["trials"][0].clone()).expect("a valid trial spec")
}

/// A capsule for the fixture trial, agreeing with it on every shared axis.
fn capsule(spec: &TrialSpec) -> ReproCapsule {
    let trial = fixture()["trials"][0].clone();
    serde_json::from_value(json!({
        "release_bundle_id": "release-1",
        "trial_spec_hash": TrialSpecHash::derive(spec).as_str(),
        "package_set_hash": "b".repeat(64),
        "config_hash": "c".repeat(64),
        "dataset_generation_ids": trial["data_generations"],
        "dataset_restores": [],
        "input_snapshot": "FIXED",
        "universe_snapshot_id": trial["universe_snapshot"],
        "calendar_revision": trial["calendar_revision"],
        "corporate_action_revision": trial["corporate_action_revision"],
        "fill_model_version": "fill-1",
        "cost_model_version": trial["cost_model_version"],
        "seed": 42,
        "rng_algorithm_version": "chacha20.v1",
        "stream_partition_version": "stream.v1",
        "replay_mode": "SHADOW_REPLAY",
        "decision_tape_hash": "d".repeat(64),
        "terminal_accounting_hash": "e".repeat(64),
    }))
    .expect("a valid repro capsule")
}

/// What was registered through the writer is what a restarted process produces
/// pins from, and it equals what the in-memory authority produces.
#[test]
fn recorded_trials_survive_restart_and_export_identically() {
    let scratch = Scratch::new("restart");
    let spec = spec();
    let capsule = capsule(&spec);

    {
        let mut writer = runtime_writer(scratch.path());
        assert_eq!(
            record_trial(&mut writer, &spec, RECORDED_AT_NS).expect("the trial is registered"),
            Recorded::Inserted
        );
        // A replayed registration is not a second experiment (`STRATEGY.md` §11
        // counts registered specifications).
        assert_eq!(
            record_trial(&mut writer, &spec, RECORDED_AT_NS).expect("the retry is a no-op"),
            Recorded::AlreadyRecorded
        );
        assert_eq!(
            record_capsule(&mut writer, &capsule, RECORDED_AT_NS).expect("the capsule is stored"),
            Recorded::Inserted
        );
        writer.release_lease().expect("an orderly release");
    }

    let writer = runtime_writer(scratch.path());
    let rows = writer
        .read(research::export_lake_pin_evidence)
        .expect("the complete ledger");
    assert_eq!(rows.trials.len(), 1, "one specification, not one per call");
    assert_eq!(rows.capsules.len(), 1);

    let from_disk = LakePinEvidence::from_rows(&rows)
        .expect("stored documents still validate")
        .produce()
        .expect("pins");
    let mut registry = TrialRegistry::new();
    registry.register(spec);
    let in_memory =
        produce_lake_pins(&registry, std::slice::from_ref(&capsule)).expect("pins in memory");

    assert_eq!(
        from_disk.canonical_json().unwrap(),
        in_memory.canonical_json().unwrap()
    );
    assert_eq!(from_disk.binding_sha256(), in_memory.binding_sha256());
    assert_eq!(from_disk.pinned("bars", PARTITION), Some([1].as_slice()));
}

/// Two refusals that keep a half-written authority from existing: a database
/// that has no research tables, and a capsule whose specification was never
/// registered.
#[test]
fn research_evidence_is_refused_without_its_owner_or_its_trial() {
    let execution = Scratch::new("execd");
    let mut execd = sqlite::open_with_wal(
        execution.path(),
        WriterId::StockExecd,
        sqlite::EXECUTION_DDL,
        sqlite::EXECUTION_SCHEMA_VERSION,
        sqlite::durability_for(WriterId::StockExecd),
    )
    .expect("execution ddl applies");
    let spec = spec();
    match record_trial(&mut execd, &spec, RECORDED_AT_NS) {
        Err(ResearchError::ForeignWriter(writer)) => assert_eq!(writer, "STOCK_EXECD"),
        other => panic!("expected a refused writer, got {other:?}"),
    }

    let runtime = Scratch::new("orphan-capsule");
    let mut writer = runtime_writer(runtime.path());
    let capsule = capsule(&spec);
    assert!(
        matches!(
            record_capsule(&mut writer, &capsule, RECORDED_AT_NS),
            Err(ResearchError::Storage(_))
        ),
        "a capsule without its specification pins generations nobody can account for"
    );
    assert!(
        record_trial(&mut writer, &spec, -1).is_err(),
        "a clock reading that is not an instant is refused, not clamped"
    );
    let rows = writer
        .read(research::export_lake_pin_evidence)
        .expect("the ledger reads");
    assert!(rows.trials.is_empty() && rows.capsules.is_empty());
}
