//! Offline hostile producer tests. Actual file deletion is `stock_lake::gc`, exercised through
//! stockcore and the existing Python job input path. No store holds trials since runtime
//! generation 29, so the evidence is the `lake_pin_evidence.v1` document alone.

use serde_json::{Value, json};
use stock_runtime::lake_pins::{LakeGenerationRef, LakePinEvidence, produce_lake_pins};
use stock_runtime::replay;
use stock_runtime::{ReproCapsule, TrialRegistry, TrialSpec, TrialSpecHash};

const PARTITION: &str = "market=KR/tf=D1/period=2026-09";
const FIXTURE: &str = include_str!("fixtures/lake_pin_evidence.json");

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
