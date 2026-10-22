//! Offline hostile producer tests, plus the authority lock the retention
//! decision is taken under. Actual file deletion is `stock_lake::gc`, exercised
//! through stockcore and the existing Python job input path.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use stock_domain::sqlite::research::{self, EvidenceRows};
use stock_domain::sqlite::{self, WriterConnection, WriterId};
use stock_runtime::lake_pins::{self, LakeGenerationRef, LakePinEvidence, produce_lake_pins};
use stock_runtime::replay;
use stock_runtime::{ReproCapsule, TrialRegistry, TrialSpec, TrialSpecHash};

const PARTITION: &str = "market=KR/tf=D1/period=2026-09";
const FIXTURE: &str = include_str!("fixtures/lake_pin_evidence.json");
const RECORDED_AT_NS: i64 = 1_700_000_000_000_000_000;
/// The generations that exist on disk in the concurrency tests. Which of them a
/// retention pass may remove is the whole question those tests ask.
const LOCAL_GENERATIONS: [u64; 3] = [1, 2, 3];

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).unwrap()
}

fn reference(dataset: &str, partition: &str, generation: u64) -> String {
    LakeGenerationRef::new(dataset, partition, generation)
        .unwrap()
        .generation_id()
        .unwrap()
}

fn registry(trials: &Value) -> TrialRegistry {
    let mut registry = TrialRegistry::new();
    for trial in trials.as_array().unwrap() {
        registry.register(serde_json::from_value(trial.clone()).unwrap());
    }
    registry
}

fn capsule(trial: &Value) -> Value {
    let spec: TrialSpec = serde_json::from_value(trial.clone()).unwrap();
    json!({
        "release_bundle_id": "release-1",
        "trial_spec_hash": TrialSpecHash::derive(&spec).as_str(),
        "package_set_hash": "b".repeat(64), "config_hash": "c".repeat(64),
        "dataset_generation_ids": trial["data_generations"], "dataset_restores": [],
        "input_snapshot": "FIXED", "universe_snapshot_id": trial["universe_snapshot"],
        "calendar_revision": trial["calendar_revision"],
        "corporate_action_revision": trial["corporate_action_revision"],
        "fill_model_version": "fill-1", "cost_model_version": trial["cost_model_version"],
        "seed": 42, "rng_algorithm_version": "chacha20.v1",
        "stream_partition_version": "stream.v1", "replay_mode": "SHADOW_REPLAY",
        "decision_tape_hash": "d".repeat(64), "terminal_accounting_hash": "e".repeat(64),
    })
}

/// The restore reference IN-0098 requires before a generation may be deleted
/// locally: an immutable archive location and the checksum of what is there.
fn restore(generation_id: &str, location: &str) -> Value {
    json!({"generation_id": generation_id, "location": location, "sha256": "a".repeat(64)})
}

fn rejected(body: Value) {
    let result = serde_json::from_value::<LakePinEvidence>(body);
    assert!(result.is_err() || result.unwrap().produce().is_err());
}

#[test]
fn exact_existing_schema_and_unknown_partition_is_not_empty_permission() {
    let evidence: LakePinEvidence = serde_json::from_str(FIXTURE).unwrap();
    let pins = evidence.produce().unwrap();
    assert_eq!(
        pins.canonical_json().unwrap(),
        r#"{"schema_version":"lake_pins.v1","entries":[{"dataset":"bars","partition":"market=KR/tf=D1/period=2026-09","pinned_generations":[1]}]}"#
    );
    assert_eq!(pins.pinned("bars", PARTITION), Some([1].as_slice()));
    assert_eq!(pins.pinned("events", PARTITION), None);
    assert_eq!(pins.pinned("bars", "market=US/tf=D1/period=2026-09"), None);
    let wire: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(
        wire["trials"][0]["data_generations"][0],
        reference("bars", PARTITION, 1)
    );
}

#[test]
fn empty_refs_and_opaque_legacy_mapping_fail_closed() {
    assert!(produce_lake_pins(&TrialRegistry::new(), &[]).is_err());
    for refs in [json!([]), json!(["gen-bars-7"]), json!(["1"]), json!([""])] {
        let mut body = fixture();
        body["trials"][0]["data_generations"] = refs;
        rejected(body);
    }
    let mut body = fixture();
    body["capsules"] = json!([capsule(&body["trials"][0])]);
    body["capsules"][0]["dataset_generation_ids"] = json!([]);
    rejected(body);
}

#[test]
fn deterministic_order_duplicate_refs_and_partition_scoped_generations() {
    let mut body = fixture();
    body["trials"][0]["data_generations"] = json!([
        reference("bars", PARTITION, 10),
        reference("bars", PARTITION, 2),
        reference("bars", PARTITION, 2),
        reference("events", "period=2026-09", 2),
        reference("bars", "market=US/tf=D1/period=2026-09", 2),
    ]);
    let mut second = body["trials"][0].clone();
    second["trial_id"] = json!("trial-pins-2");
    body["trials"].as_array_mut().unwrap().push(second);
    let c1: ReproCapsule = serde_json::from_value(capsule(&body["trials"][0])).unwrap();
    let c2: ReproCapsule = serde_json::from_value(capsule(&body["trials"][1])).unwrap();
    let first = produce_lake_pins(&registry(&body["trials"]), &[c1.clone(), c2.clone()]).unwrap();
    body["trials"].as_array_mut().unwrap().reverse();
    let second = produce_lake_pins(&registry(&body["trials"]), &[c2, c1.clone(), c1]).unwrap();
    assert_eq!(
        first.canonical_json().unwrap(),
        second.canonical_json().unwrap()
    );
    assert_eq!(first.binding_sha256(), second.binding_sha256());
    assert_eq!(first.pinned("bars", PARTITION), Some([2, 10].as_slice()));
    assert_eq!(
        first.pinned("events", "period=2026-09"),
        Some([2].as_slice())
    );
    let out: Value = serde_json::from_str(&first.canonical_json().unwrap()).unwrap();
    assert_eq!(out["entries"][0]["partition"], PARTITION);
    assert_eq!(out["entries"][2]["dataset"], "events");
}

#[test]
fn malformed_generation_and_missing_mapping_are_rejected() {
    let valid = reference("bars", PARTITION, 1);
    for value in [
        json!(0),
        json!(-1),
        json!(true),
        json!(1.5),
        json!("2"),
        Value::Null,
    ] {
        let mut raw: Value = serde_json::from_str(&valid).unwrap();
        raw["generation"] = value;
        assert!(LakeGenerationRef::parse(&raw.to_string()).is_err());
    }
    assert!(LakeGenerationRef::parse(&valid.replace(":1}", ":18446744073709551616}")).is_err());
    for (dataset, partition) in [
        ("", PARTITION),
        ("bars", ""),
        ("bars", "*"),
        ("bars", "../x"),
        ("bars", "a//b"),
        ("bars", "a\\b"),
        ("bars", "/root"),
        ("bars", "bars/x"),
        ("bars", "_manifests/x"),
        ("bars", "x."),
        ("bars", "C:/x"),
        ("NUL", "x"),
        ("bars", "COM1.txt"),
        ("bars", "GEN-1/x"),
    ] {
        assert!(LakeGenerationRef::new(dataset, partition, 1).is_err());
    }
    assert!(
        LakeGenerationRef::parse(&valid.replace("lake_generation.v1", "lake_generation.v2"))
            .is_err()
    );
    assert!(
        LakeGenerationRef::parse(&valid.replace("\"generation\":1", "\"typo\":1,\"generation\":1"))
            .is_err()
    );
    assert!(
        LakeGenerationRef::parse(
            &valid.replace("\"generation\":1", "\"generation\":1,\"generation\":2")
        )
        .is_err()
    );
    assert!(LakeGenerationRef::parse(&format!(" {valid}")).is_err());
    let max = reference("bars", PARTITION, u64::MAX);
    assert!(LakeGenerationRef::parse(&max).is_ok());
}

#[test]
fn case_aliases_cannot_split_pins_of_one_windows_partition() {
    let mut body = fixture();
    body["trials"][0]["data_generations"] = json!([
        reference("bars", PARTITION, 1),
        reference("bars", &PARTITION.to_ascii_lowercase(), 2),
    ]);
    rejected(body);
}

#[test]
fn capsule_conflicting_partition_unrelated_or_omitted_generation_fails() {
    for refs in [
        json!([reference("bars", "market=US/tf=D1/period=2026-09", 1)]),
        json!([reference("bars", PARTITION, 2)]),
        json!([
            reference("bars", PARTITION, 1),
            reference("bars", PARTITION, 2)
        ]),
    ] {
        let mut body = fixture();
        let mut cap = capsule(&body["trials"][0]);
        cap["dataset_generation_ids"] = refs;
        body["capsules"] = json!([cap]);
        rejected(body);
    }
}

#[test]
fn foreign_stale_capsules_and_conflicting_shared_axes_fail() {
    for (field, value) in [
        ("trial_spec_hash", json!("f".repeat(64))),
        ("universe_snapshot_id", json!("stale-universe")),
        ("calendar_revision", json!("stale-calendar")),
        ("corporate_action_revision", json!("stale-ca")),
        ("cost_model_version", json!("stale-cost")),
        ("seed", json!(43)),
        ("rng_algorithm_version", json!("other-rng")),
        ("stream_partition_version", json!("other-stream")),
    ] {
        let mut body = fixture();
        let mut cap = capsule(&body["trials"][0]);
        cap[field] = value;
        body["capsules"] = json!([cap]);
        rejected(body);
    }
    let mut body = fixture();
    body["capsules"] = json!([capsule(&body["trials"][0])]);
    body["trials"][0]["feature_revision"] = json!("new-feature");
    rejected(body);
}

/// A trial that declares no seed pairs only with the no-randomness capsule
/// triple (`replay::NO_RNG_*`): any other triple is refused, the exact one is
/// accepted.
#[test]
fn a_trial_without_a_seed_pairs_only_with_the_no_randomness_capsule() {
    let unseeded = || {
        let mut body = fixture();
        for axis in [
            "random_seed",
            "rng_algorithm_version",
            "stream_partition_version",
        ] {
            body["trials"][0][axis] = Value::Null;
        }
        body
    };
    let mut body = unseeded();
    body["capsules"] = json!([capsule(&body["trials"][0])]);
    rejected(body);

    let no_rng = |body: &Value| {
        let mut cap = capsule(&body["trials"][0]);
        cap["seed"] = json!(replay::NO_RNG_SEED);
        cap["rng_algorithm_version"] = json!(replay::NO_RNG_ALGORITHM);
        cap["stream_partition_version"] = json!(replay::NO_RNG_STREAM_PARTITION);
        cap
    };
    for (field, value) in [
        ("seed", json!(1)),
        ("rng_algorithm_version", json!("chacha20.v1")),
        ("stream_partition_version", json!("stream.v1")),
    ] {
        let mut body = unseeded();
        let mut cap = no_rng(&body);
        cap[field] = value;
        body["capsules"] = json!([cap]);
        rejected(body);
    }
    let mut body = unseeded();
    body["capsules"] = json!([no_rng(&body)]);
    let evidence: LakePinEvidence = serde_json::from_value(body).unwrap();
    assert!(evidence.produce().is_ok(), "the exact triple pairs");
}

/// A trial that declares RNG never pairs with a capsule claiming none — not
/// even one whose trial names the no-randomness generator as its own.
#[test]
fn a_capsule_claiming_no_randomness_is_refused_for_a_seeded_trial() {
    let mut body = fixture();
    body["trials"][0]["rng_algorithm_version"] = json!(replay::NO_RNG_ALGORITHM);
    let mut cap = capsule(&body["trials"][0]);
    cap["rng_algorithm_version"] = json!(replay::NO_RNG_ALGORITHM);
    body["capsules"] = json!([cap]);
    rejected(body);
}

#[test]
fn unknown_evidence_schema_fields_and_duplicate_json_keys_fail() {
    for pointer in ["/typo", "/trials/0/typo"] {
        let mut body = fixture();
        if pointer == "/typo" {
            body["typo"] = json!(1);
        } else {
            body["trials"][0]["typo"] = json!(1);
        }
        rejected(body);
    }
    let mut body = fixture();
    body["schema_version"] = json!("lake_pin_evidence.v2");
    rejected(body);
    let mut body = fixture();
    let mut cap = capsule(&body["trials"][0]);
    cap["typo"] = json!(1);
    body["capsules"] = json!([cap]);
    rejected(body);
    let duplicate = FIXTURE.replace("\"capsules\": []", "\"capsules\": [], \"capsules\": []");
    assert!(serde_json::from_str::<LakePinEvidence>(&duplicate).is_err());
}

#[test]
fn export_tampering_and_stale_binding_are_rejected() {
    let body = fixture();
    let authority = registry(&body["trials"]);
    let cap: ReproCapsule = serde_json::from_value(capsule(&body["trials"][0])).unwrap();
    let pins = produce_lake_pins(&authority, &[cap]).unwrap();
    let export = pins.canonical_json().unwrap();
    pins.verify_export(&export, pins.binding_sha256()).unwrap();
    for forged in [
        export.replace("[1]", "[]"),
        export.replace("[1]", "[2]"),
        export.replace("lake_pins.v1", "lake_pins.v2"),
        export.replace("\"entries\"", "\"typo\""),
        export.replace("\"dataset\"", "\"typo\""),
        format!("{export}\n"),
    ] {
        assert!(pins.verify_export(&forged, pins.binding_sha256()).is_err());
    }
    assert!(pins.verify_export(&export, &"0".repeat(64)).is_err());
    // Same pins, different authoritative trial identity still invalidates export.
    let mut changed = body.clone();
    changed["trials"][0]["trial_id"] = json!("new-trial");
    let fresh = produce_lake_pins(&registry(&changed["trials"]), &[]).unwrap();
    assert_eq!(fresh.canonical_json().unwrap(), export);
    assert!(fresh.verify_export(&export, pins.binding_sha256()).is_err());
    // Axes not shared with TrialSpec must also be bound, not silently dropped.
    for field in [
        "config_hash",
        "package_set_hash",
        "decision_tape_hash",
        "terminal_accounting_hash",
    ] {
        let mut changed = capsule(&body["trials"][0]);
        changed[field] = json!("f".repeat(64));
        let fresh =
            produce_lake_pins(&authority, &[serde_json::from_value(changed).unwrap()]).unwrap();
        assert!(fresh.verify_export(&export, pins.binding_sha256()).is_err());
    }
}

/// Nothing about a generation being *referenced* releases it. A trial with no
/// capsule at all, and a capsule that records no restore location, are the same
/// answer: keep the local copy, because there is no evidence the archive can
/// give it back (`IN-0098`, `ARCHITECTURE.md` §6 ⓔ — verified archive first,
/// local deletion after).
#[test]
fn unrestored_generation_stays_pinned() {
    let body = fixture();
    let id = reference("bars", PARTITION, 1);
    let authority = registry(&body["trials"]);
    let uncapsuled = produce_lake_pins(&authority, &[]).unwrap();
    assert_eq!(uncapsuled.pinned("bars", PARTITION), Some([1].as_slice()));

    let unrestored: ReproCapsule = serde_json::from_value(capsule(&body["trials"][0])).unwrap();
    assert!(unrestored.retention_may_delete(&id).is_err());
    let pins = produce_lake_pins(&authority, std::slice::from_ref(&unrestored)).unwrap();
    assert_eq!(pins.pinned("bars", PARTITION), Some([1].as_slice()));
    assert_eq!(
        pins.canonical_json().unwrap(),
        uncapsuled.canonical_json().unwrap(),
        "a capsule without restore evidence pins exactly what no capsule pins"
    );
}

/// GPT-AUTO-CHECK 0065-A P0-1: a well-formed restore reference is a claim, not
/// a verified archive. `ARCHITECTURE.md` §6 ⓒ/ⓔ makes local deletion follow a
/// recomputed checksum and a restore-test that replays the same decision; no
/// producer of that evidence exists yet, so an invented URI with an invented
/// hash — the shape a missing or corrupt archive also has — keeps the
/// generation pinned exactly as no reference does. The capsule is still bound:
/// adding the claim moves the evidence digest without moving the pins.
#[test]
fn format_only_restore_metadata_keeps_the_generation_pinned() {
    let body = fixture();
    let id = reference("bars", PARTITION, 1);
    let authority = registry(&body["trials"]);
    let mut cap = capsule(&body["trials"][0]);
    let before =
        produce_lake_pins(&authority, &[serde_json::from_value(cap.clone()).unwrap()]).unwrap();
    for location in [
        "archive://verified",
        "archive://missing/never-uploaded.tar.zst",
        "C:/archive/corrupt.tar.zst",
    ] {
        cap["dataset_restores"] = json!([restore(&id, location)]);
        let claimed: ReproCapsule = serde_json::from_value(cap.clone()).unwrap();
        assert!(claimed.restore_ref(&id).is_some());
        assert!(
            claimed.retention_may_delete(&id).is_err(),
            "{location}: a location and checksum is not a verified restore"
        );

        let after = produce_lake_pins(&authority, std::slice::from_ref(&claimed)).unwrap();
        assert_eq!(after.pinned("bars", PARTITION), Some([1].as_slice()));
        assert_eq!(
            after.canonical_json().unwrap(),
            before.canonical_json().unwrap()
        );
        assert_eq!(after.pinned("events", PARTITION), None);
        assert_ne!(before.binding_sha256(), after.binding_sha256());
        let transport = LakePinEvidence::new(&authority, vec![claimed]);
        let roundtrip: LakePinEvidence =
            serde_json::from_str(&serde_json::to_string(&transport).unwrap()).unwrap();
        assert_eq!(
            roundtrip.produce().unwrap().binding_sha256(),
            after.binding_sha256()
        );
    }
}

/// Release is a conjunction over every reader and every capsule. One trial that
/// never archived it, one replay mode whose capsule has no reference, or one
/// generation left out of an otherwise complete restore list all keep the data.
#[test]
fn one_unrestored_reference_keeps_the_generation_pinned() {
    let first = reference("bars", PARTITION, 1);
    let second = reference("bars", PARTITION, 2);

    // Two replay modes of one trial; only one of them has been archived.
    let body = fixture();
    let authority = registry(&body["trials"]);
    let mut shadow = capsule(&body["trials"][0]);
    shadow["dataset_restores"] = json!([restore(&first, "archive://shadow")]);
    let mut delivery = capsule(&body["trials"][0]);
    delivery["replay_mode"] = json!("DELIVERY_REPLAY");
    let pins = produce_lake_pins(
        &authority,
        &[
            serde_json::from_value(shadow.clone()).unwrap(),
            serde_json::from_value(delivery.clone()).unwrap(),
        ],
    )
    .unwrap();
    assert_eq!(pins.pinned("bars", PARTITION), Some([1].as_slice()));
    // Claims on both modes are still claims: nothing is released.
    delivery["dataset_restores"] = json!([restore(&first, "archive://delivery")]);
    let pins = produce_lake_pins(
        &authority,
        &[
            serde_json::from_value(shadow).unwrap(),
            serde_json::from_value(delivery).unwrap(),
        ],
    )
    .unwrap();
    assert_eq!(pins.pinned("bars", PARTITION), Some([1].as_slice()));

    // Two trials on one generation; one of them never archived it.
    let mut body = fixture();
    let mut other = body["trials"][0].clone();
    other["trial_id"] = json!("trial-pins-2");
    body["trials"].as_array_mut().unwrap().push(other);
    let authority = registry(&body["trials"]);
    let mut archived = capsule(&body["trials"][0]);
    archived["dataset_restores"] = json!([restore(&first, "archive://one")]);
    let bare = capsule(&body["trials"][1]);
    let pins = produce_lake_pins(
        &authority,
        &[
            serde_json::from_value(archived).unwrap(),
            serde_json::from_value(bare).unwrap(),
        ],
    )
    .unwrap();
    assert_eq!(pins.pinned("bars", PARTITION), Some([1].as_slice()));

    // One trial, two generations, one restore reference: the other stays.
    let mut body = fixture();
    body["trials"][0]["data_generations"] = json!([first, second]);
    let authority = registry(&body["trials"]);
    let mut partial = capsule(&body["trials"][0]);
    partial["dataset_restores"] = json!([restore(&first, "archive://one")]);
    let pins = produce_lake_pins(&authority, &[serde_json::from_value(partial).unwrap()]).unwrap();
    assert_eq!(pins.pinned("bars", PARTITION), Some([1, 2].as_slice()));
}

#[test]
fn duplicate_trials_dedupe_but_conflicting_identity_is_rejected() {
    let mut body = fixture();
    let trial = body["trials"][0].clone();
    let original: LakePinEvidence = serde_json::from_value(body.clone()).unwrap();
    body["trials"].as_array_mut().unwrap().push(trial);
    let duplicate: LakePinEvidence = serde_json::from_value(body.clone()).unwrap();
    assert_eq!(
        original.produce().unwrap().binding_sha256(),
        duplicate.produce().unwrap().binding_sha256()
    );
    body["trials"][1]["feature_revision"] = json!("conflict");
    rejected(body);
}

#[test]
fn conflicting_capsule_axes_are_not_resolved_by_input_order() {
    for field in [
        "config_hash",
        "package_set_hash",
        "decision_tape_hash",
        "terminal_accounting_hash",
    ] {
        let mut body = fixture();
        let first = capsule(&body["trials"][0]);
        let mut second = first.clone();
        second[field] = json!("f".repeat(64));
        body["capsules"] = json!([first, second]);
        rejected(body.clone());
        body["capsules"].as_array_mut().unwrap().reverse();
        rejected(body);
    }
}

#[test]
fn capsule_reference_and_restore_order_is_not_authority_identity() {
    let mut body = fixture();
    let a = reference("bars", PARTITION, 1);
    let b = reference("bars", PARTITION, 2);
    body["trials"][0]["data_generations"] = json!([a, b]);
    let mut first = capsule(&body["trials"][0]);
    first["dataset_restores"] = json!([
        {"generation_id": a, "location": "archive://one", "sha256": "a".repeat(64)},
        {"generation_id": b, "location": "archive://two", "sha256": "b".repeat(64)},
    ]);
    let mut second = first.clone();
    second["dataset_generation_ids"] = json!([b, a, b]);
    second["dataset_restores"].as_array_mut().unwrap().reverse();
    let registry = registry(&body["trials"]);
    let first: ReproCapsule = serde_json::from_value(first).unwrap();
    let second: ReproCapsule = serde_json::from_value(second).unwrap();
    let single = produce_lake_pins(&registry, std::slice::from_ref(&first)).unwrap();
    let duplicate = produce_lake_pins(&registry, &[second, first]).unwrap();
    assert_eq!(single.binding_sha256(), duplicate.binding_sha256());
}

#[test]
fn root_bound_checkpoint_rejects_foreign_stale_and_incomplete_evidence() {
    let mut body = fixture();
    let one: LakePinEvidence = serde_json::from_value(body.clone()).unwrap();
    let old = one.produce().unwrap();
    let mut trial = body["trials"][0].clone();
    trial["trial_id"] = json!("trial-2");
    body["trials"].as_array_mut().unwrap().push(trial);
    let two: LakePinEvidence = serde_json::from_value(body).unwrap();
    let current = two.produce().unwrap();
    let binding = current.binding_for_root("/authority/lake").unwrap();
    current
        .verify_binding_for_root("/authority/lake", &binding)
        .unwrap();
    assert!(
        current
            .verify_binding_for_root("/foreign/lake", &binding)
            .is_err()
    );
    assert!(
        old.verify_binding_for_root("/authority/lake", &binding)
            .is_err()
    );
    assert!(
        current
            .verify_binding_for_root("/authority/lake", "")
            .is_err()
    );
    assert!(current.binding_for_root(" ").is_err());
    assert_eq!(
        old.canonical_json().unwrap(),
        current.canonical_json().unwrap()
    );
}

/// The durable projection and the file fixture are the same evidence.
///
/// This is the seam the producer was missing: `trial_row` / `capsule_row`
/// decompose exactly what the kernel already validated, `from_rows` reads the
/// stored documents back, and the pins that come out are the fixture's pins,
/// byte for byte and digest for digest. A projection that dropped or widened an
/// axis would move the binding even when the generation list happened to match.
#[test]
fn exported_lake_pin_evidence_matches_the_fixture_shape_and_is_deterministic() {
    let body = fixture();
    let spec: TrialSpec = serde_json::from_value(body["trials"][0].clone()).unwrap();
    let repro: ReproCapsule = serde_json::from_value(capsule(&body["trials"][0])).unwrap();
    let trial = lake_pins::trial_row(&spec, 1_700_000_000_000_000_000).unwrap();
    let stored = lake_pins::capsule_row(&repro, 1_700_000_000_000_000_000).unwrap();

    assert_eq!(trial.trial_spec_hash, TrialSpecHash::derive(&spec).as_str());
    assert_eq!(trial.execution_spec_hash, spec.execution_hash().as_str());
    assert_eq!(trial.trial_id, "trial-pins-1");
    assert_eq!(trial.holdout_id, None);
    assert_eq!(trial.label_generator_version, "label-pins.v1");
    assert_eq!(trial.label_price_basis, "ADJUSTED");
    assert_eq!(trial.pins.len(), 1);
    assert_eq!(trial.pins[0].generation_id, reference("bars", PARTITION, 1));
    assert_eq!(trial.pins[0].dataset, "bars");
    assert_eq!(trial.pins[0].partition_key, PARTITION);
    assert_eq!(trial.pins[0].generation, 1);
    assert_eq!(stored.trial_spec_hash, trial.trial_spec_hash);
    assert_eq!(stored.replay_mode, "SHADOW_REPLAY");
    assert_eq!(stored.input_snapshot, "FIXED");
    assert_eq!(stored.decision_tape_hash, "d".repeat(64));
    assert_eq!(stored.terminal_accounting_hash, "e".repeat(64));

    let rows = EvidenceRows {
        trials: vec![trial.spec_json.clone()],
        capsules: vec![stored.capsule_json.clone()],
        runner_carry: None,
    };
    let from_storage = LakePinEvidence::from_rows(&rows)
        .unwrap()
        .produce()
        .unwrap();
    let from_file = produce_lake_pins(&registry(&body["trials"]), &[repro]).unwrap();
    assert_eq!(
        from_storage.canonical_json().unwrap(),
        from_file.canonical_json().unwrap()
    );
    assert_eq!(from_storage.binding_sha256(), from_file.binding_sha256());
    assert_eq!(from_storage.pinned("bars", PARTITION), Some([1].as_slice()));
    // Deterministic: the same rows produce the same bytes and the same binding.
    let again = LakePinEvidence::from_rows(&rows)
        .unwrap()
        .produce()
        .unwrap();
    assert_eq!(again.binding_sha256(), from_storage.binding_sha256());
    // And the stored documents are the values themselves, not a summary.
    assert_eq!(
        serde_json::from_str::<TrialSpec>(&trial.spec_json).unwrap(),
        spec
    );
}

/// A stored row this build can no longer parse refuses the whole snapshot: the
/// difference between skipping a trial and deleting the data it ran on. An
/// empty ledger read whole from storage is "no trial read anything" — nothing
/// pinned (정민님 2026-10-23); the typed producer still refuses an empty one.
#[test]
fn stored_rows_that_no_longer_parse_refuse_the_whole_snapshot() {
    let body = fixture();
    let spec: TrialSpec = serde_json::from_value(body["trials"][0].clone()).unwrap();
    let trial = lake_pins::trial_row(&spec, 0).unwrap();
    let repro: ReproCapsule = serde_json::from_value(capsule(&body["trials"][0])).unwrap();
    let stored = lake_pins::capsule_row(&repro, 0).unwrap();

    let empty = LakePinEvidence::from_rows(&EvidenceRows::default())
        .unwrap()
        .produce()
        .expect("an empty stored registry pins nothing");
    assert_eq!(empty.pinned("bars", PARTITION), None);
    for document in [
        trial
            .spec_json
            .replace("\"variants_tested\":1", "\"variants_tested\":0"),
        trial
            .spec_json
            .replace("\"trial_id\"", "\"trial_identifier\""),
        trial
            .spec_json
            .replace("\"random_seed\":42", "\"random_seed\":null"),
        "{".to_owned(),
    ] {
        let rows = EvidenceRows {
            trials: vec![document, trial.spec_json.clone()],
            capsules: Vec::new(),
            runner_carry: None,
        };
        assert!(
            LakePinEvidence::from_rows(&rows).is_err(),
            "a row that no longer validates must not be skipped"
        );
    }
    let rows = EvidenceRows {
        trials: vec![trial.spec_json.clone()],
        capsules: vec![stored.capsule_json.replace("SHADOW_REPLAY", "LIVE")],
        runner_carry: None,
    };
    assert!(LakePinEvidence::from_rows(&rows).is_err());
    // A carry that names a generation id it cannot spell is refused too: a
    // read the runner holds is never skipped.
    let valid = reference("bars", PARTITION, 2);
    for carry in [
        "{".to_owned(),
        json!({"runs": {"r": {"generations": [valid.replace(":2}", ":0}")]}}}).to_string(),
    ] {
        let rows = EvidenceRows {
            trials: vec![trial.spec_json.clone()],
            capsules: Vec::new(),
            runner_carry: Some(carry),
        };
        assert!(LakePinEvidence::from_rows(&rows).is_err());
    }

    // A clock reading that is not an instant is refused, not clamped.
    assert!(lake_pins::trial_row(&spec, -1).is_err());
    assert!(lake_pins::capsule_row(&repro, -1).is_err());
}

// ── the authority lock ──────────────────────────────────────────────────────
//
// The producer above is pure, so the question these two tests ask is not what
// it computes but *what it computed it from*: a registry snapshot that a
// concurrent registration could not have changed between the read and the
// deletion it justifies. The exclusion is
// `stock_domain::sqlite::research::with_retention_lock`, and the counterpart it
// excludes is `record_trial` inside `WriterConnection::write_transaction` —
// both `BEGIN IMMEDIATE` on `runtime.sqlite`, which SQLite grants to one
// connection at a time. No operator step takes part.

/// Session-scoped scratch `runtime.sqlite`; removed on drop with its siblings.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        Scratch(std::env::temp_dir().join(format!(
            "stock-runtime-pins-{tag}-{}-{nanos}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn open(&self) -> WriterConnection {
        sqlite::open_with_wal(
            self.path(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl applies and the lease is free")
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

/// One trial, built from the fixture with its identity and lake addresses
/// replaced. Everything else stays the fixture's, so the twenty-two axes are a
/// real `TrialSpec` rather than a shape invented here.
fn spec_of(trial_id: &str, generations: &[String]) -> TrialSpec {
    let mut body = fixture();
    body["trials"][0]["trial_id"] = json!(trial_id);
    body["trials"][0]["data_generations"] = json!(generations);
    serde_json::from_value(body["trials"][0].clone()).expect("a valid trial spec")
}

/// Registers a trial through the fenced writer, exactly as a host does.
fn register(writer: &mut WriterConnection, spec: &TrialSpec) -> research::Recorded {
    let row = lake_pins::trial_row(spec, RECORDED_AT_NS).expect("mapped generations");
    writer
        .write_transaction(|tx| research::record_trial(tx, &row))
        .expect("the registration commits")
}

/// One retention decision, taken under the authority's own write lock:
/// `(the trial documents the snapshot held, the pins produced, the local
/// generations those pins do not cover)`. The third value is what
/// `stock_lake::gc` would be allowed to remove — it applies this pin list and
/// adds only CURRENT and the grace window, neither of which this test varies.
///
/// `during` runs inside the lock, after the snapshot has been read.
fn decide_with(path: &Path, during: impl FnOnce()) -> (Vec<String>, Vec<u64>, Vec<u64>) {
    research::with_retention_lock(path, Duration::from_secs(5), |rows| {
        let pins = LakePinEvidence::from_rows(rows)?.produce()?;
        let pinned = pins
            .pinned("bars", PARTITION)
            .expect("the partition is named by the registry")
            .to_vec();
        let collected: Vec<u64> = LOCAL_GENERATIONS
            .iter()
            .copied()
            .filter(|generation| !pinned.contains(generation))
            .collect();
        during();
        Ok::<_, lake_pins::LakePinsError>((rows.trials.clone(), pinned, collected))
    })
    .expect("the authority opens and the lock is granted")
    .expect("the snapshot produces pins")
}

/// A trial registered while a retention decision is running cannot have its
/// inputs collected by that decision, and no operator was asked to stop
/// registering trials.
///
/// The decision takes the lock first here. The registration that follows blocks
/// on it — `committed` is stored before the commit, so a writer that saw the
/// lock released must observe it — and lands afterwards, against a generation
/// the snapshot already pinned. There is no interleaving in which the deletion
/// list is computed from a registry that is neither the one before nor the one
/// after the registration.
#[test]
fn registration_concurrent_with_gc_cannot_lose_a_pin() {
    let scratch = Scratch::new("gc-race");
    let mut writer = scratch.open();
    register(
        &mut writer,
        &spec_of("trial-pins-1", &[reference("bars", PARTITION, 1)]),
    );
    let late = spec_of("trial-pins-2", &[reference("bars", PARTITION, 1)]);
    let path = scratch.path().to_owned();
    let (locked, wait_for_lock) = mpsc::channel();
    let (attempting, wait_for_attempt) = mpsc::channel();
    let committed = AtomicBool::new(false);

    let fenced = &committed;
    let (snapshot, pinned, collected) = std::thread::scope(|scope| {
        let job = scope.spawn(move || {
            decide_with(&path, move || {
                locked.send(()).expect("the test thread is listening");
                wait_for_attempt.recv().expect("a registration was issued");
                // Long enough for that registration to be waiting on the write
                // lock, and far inside the 5s busy timeout it waits under.
                std::thread::sleep(Duration::from_millis(250));
                fenced.store(true, Ordering::SeqCst);
            })
        });
        wait_for_lock.recv().expect("the decision took the lock");
        attempting.send(()).expect("the decision is listening");
        assert_eq!(register(&mut writer, &late), research::Recorded::Inserted);
        assert!(
            committed.load(Ordering::SeqCst),
            "the registration committed while the retention decision held the lock"
        );
        job.join().expect("the decision thread")
    });

    assert_eq!(
        snapshot.len(),
        1,
        "the snapshot is the registry as committed when the lock was taken"
    );
    assert_eq!(pinned, vec![1]);
    assert_eq!(collected, vec![2, 3]);
    assert!(
        !collected.contains(&1),
        "the generation the waiting trial declared was never collectible"
    );

    // The next decision sees the trial that waited — the authority converged
    // without anyone re-running a snapshot by hand.
    let (snapshot, pinned, collected) = decide_with(scratch.path(), || {});
    assert_eq!(snapshot.len(), 2);
    assert_eq!((pinned, collected), (vec![1], vec![2, 3]));
}

/// The same two operations with nothing coordinating them at all.
///
/// `plan/OPS.md` OPS-17 (hidden manual step 0) does not allow "the owner
/// excludes trial registration until GC completes" to be the mechanism, so the
/// only acceptable outcome is that both succeed and the decision is one of the
/// two serial registry states — never a torn one.
#[test]
fn manual_quiesce_is_not_a_prerequisite() {
    let scratch = Scratch::new("gc-unsynchronized");
    let mut writer = scratch.open();
    register(
        &mut writer,
        &spec_of("trial-pins-1", &[reference("bars", PARTITION, 1)]),
    );
    let late = spec_of("trial-pins-2", &[reference("bars", PARTITION, 2)]);
    let path = scratch.path().to_owned();

    let (recorded, (snapshot, pinned, collected)) = std::thread::scope(|scope| {
        let registration = scope.spawn(move || {
            let mut writer = writer;
            register(&mut writer, &late)
        });
        let job = scope.spawn(|| decide_with(&path, || {}));
        (
            registration.join().expect("the registration thread"),
            job.join().expect("the decision thread"),
        )
    });
    assert_eq!(recorded, research::Recorded::Inserted);

    match snapshot.len() {
        // The registration won the lock: its generation is pinned by the very
        // decision that raced it.
        2 => assert_eq!((pinned, collected), (vec![1, 2], vec![3])),
        // The decision won: generation 2 was declared by no registered trial at
        // that instant, and nothing else named it. The authority can only
        // defend what it has been told — which is why a runner's reads are in
        // its committed carry long before its trial registers (next test).
        1 => assert_eq!((pinned, collected), (vec![1], vec![2, 3])),
        other => panic!("a torn snapshot of {other} trials"),
    }

    let (snapshot, pinned, collected) = decide_with(scratch.path(), || {});
    assert_eq!(snapshot.len(), 2);
    assert_eq!((pinned, collected), (vec![1, 2], vec![3]));
}

/// Appends one `runner_journal` entry through the fenced writer, as the
/// runner's commit does.
fn append_journal(writer: &mut WriterConnection, seq: i64, record: &Value) {
    let sql = format!(
        "INSERT INTO runner_journal (journal_seq, recorded_at_ns, recorded_json) \
         VALUES ({seq}, 1, '{}')",
        record.to_string().replace('\'', "''")
    );
    writer
        .write_transaction(|tx| Ok(tx.execute(&sql, [])?))
        .expect("the journal entry commits");
}

/// GPT-AUTO-CHECK 0065-B P0-1: the Shadow runner registers its trial when the
/// run seals, hours after it read the generations — the GC-first interleaving
/// above, stretched over a trading day. What an open run has read is in the
/// runner's carry (the newest `runner_journal` entry, same file) from the first
/// commit after the read, and the retention decision pins it under the same
/// lock. Only the newest entry is the runner's state: a generation an older
/// carry named and the current one does not is not held by the runner.
#[test]
fn a_read_the_runner_committed_is_pinned_before_its_trial_registers() {
    let scratch = Scratch::new("gc-carry");
    let mut writer = scratch.open();
    register(
        &mut writer,
        &spec_of("trial-pins-1", &[reference("bars", PARTITION, 1)]),
    );
    let read = reference("bars", PARTITION, 2);
    let carry = |generations: Vec<String>| {
        json!({"kind": "CARRY", "state": {"runs": {"run-1": {
            "generations": generations, "trials": []}}}})
    };
    append_journal(
        &mut writer,
        1,
        &carry(vec![reference("bars", PARTITION, 3)]),
    );
    append_journal(&mut writer, 2, &carry(vec![read.clone()]));
    let (snapshot, pinned, collected) = decide_with(scratch.path(), || {});
    assert_eq!(snapshot.len(), 1, "no trial has registered generation 2");
    assert_eq!((pinned, collected), (vec![1, 2], vec![3]));

    // The run seals: its trial takes the read over, and the next carry no
    // longer names it. The pin never lapsed in between.
    register(
        &mut writer,
        &spec_of("trial-pins-2", std::slice::from_ref(&read)),
    );
    append_journal(
        &mut writer,
        3,
        &json!({"kind": "CARRY", "state": {"runs": {}}}),
    );
    let (snapshot, pinned, collected) = decide_with(scratch.path(), || {});
    assert_eq!(snapshot.len(), 2);
    assert_eq!((pinned, collected), (vec![1, 2], vec![3]));
}
