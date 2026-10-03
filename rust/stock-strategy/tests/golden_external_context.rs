//! Golden: `stock_strategy::external_context` against the Python originals'
//! own outputs (`tests/fixtures/external_context_parity.json`, written by
//! `gen_external_context_parity.py` from real calls).
//!
//! Every bundle is compared as the persisted JSON text — byte for byte, so the
//! bundle id (a SHA-256 over that canonical text minus the id), every rounded
//! float and every reason code agree — and every eligibility, entry and exit
//! decision field by field. Policy and input refusals carry the Python's
//! messages.

use serde_json::Value;
use stock_strategy::external_context::{
    Expected, Sources, build_bundle, decide_entry, decide_exit, eligibility, validate_policy,
};

fn fixture() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/external_context_parity.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn sources(value: &Value) -> Sources {
    value
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_array().unwrap().clone()))
        .collect()
}

#[test]
fn bundles_match_the_python_byte_for_byte() {
    let doc = fixture();
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() >= 10);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let input = &case["input"];
        let policy = validate_policy(&input["policy"]).unwrap();
        let bundle = build_bundle(
            input["symbol"].as_str().unwrap(),
            input["market"].as_str().unwrap(),
            input["pit_cutoff"].as_str().unwrap(),
            &sources(&input["sources"]),
            &policy,
        )
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            bundle.to_json(),
            case["bundle_json"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            bundle.bundle_id,
            case["bundle_id"].as_str().unwrap(),
            "{name}"
        );

        let e = eligibility(&bundle);
        let want = &case["eligibility"];
        assert_eq!(e.scan, want["scan"], "{name}");
        assert_eq!(e.analysis, want["analysis"], "{name}");
        assert_eq!(e.rank, want["rank"], "{name}");
        assert_eq!(e.watchlist, want["watchlist"], "{name}");
        assert_eq!(e.entry, want["entry"], "{name}");
        assert_eq!(
            serde_json::json!(e.reason_codes),
            want["reason_codes"],
            "{name}"
        );

        for entry in case["entries"].as_array().unwrap() {
            let exp = &entry["expected"];
            let expected = Expected {
                symbol: exp.get("symbol").and_then(Value::as_str),
                market: exp.get("market").and_then(Value::as_str),
                bundle_id: exp.get("bundle_id").and_then(Value::as_str),
            };
            let decision = decide_entry(
                &bundle,
                entry["mode"].as_str().unwrap(),
                entry["invalidated"].as_bool().unwrap(),
                &expected,
            );
            let label = format!("{name} {entry}");
            assert_eq!(decision.allowed, entry["allowed"], "{label}");
            assert_eq!(
                decision.applied_to_entry, entry["applied_to_entry"],
                "{label}"
            );
            assert_eq!(
                decision.counterfactual_allowed, entry["counterfactual_allowed"],
                "{label}"
            );
            assert_eq!(
                decision.size_multiplier,
                entry["size_multiplier"]
                    .as_str()
                    .unwrap()
                    .parse::<f64>()
                    .unwrap(),
                "{label}"
            );
            assert_eq!(
                serde_json::json!(decision.reason_codes),
                entry["reason_codes"],
                "{label}"
            );
            let exits: Vec<Vec<&str>> = [true, false]
                .into_iter()
                .map(|protective| vec![decide_exit(&decision, protective).1])
                .collect();
            assert_eq!(serde_json::json!(exits), entry["exit_reasons"], "{label}");
            assert!(
                [true, false]
                    .into_iter()
                    .all(|p| decide_exit(&decision, p).0)
            );
        }
    }
}

#[test]
fn refused_policies_and_inputs_carry_the_python_messages() {
    let doc = fixture();
    for case in doc["policy_errors"].as_array().unwrap() {
        let error = validate_policy(&case["policy"]).expect_err(case["name"].as_str().unwrap());
        assert_eq!(error.0, case["error"].as_str().unwrap(), "{}", case["name"]);
    }
    let policy = validate_policy(&doc["cases"][0]["input"]["policy"]).unwrap();
    for case in doc["input_errors"].as_array().unwrap() {
        let error = build_bundle(
            case["symbol"].as_str().unwrap(),
            "KR",
            case["pit_cutoff"].as_str().unwrap(),
            &Sources::new(),
            &policy,
        )
        .expect_err(case["name"].as_str().unwrap());
        assert_eq!(error.0, case["error"].as_str().unwrap(), "{}", case["name"]);
    }
}

/// The deployed policy stays Shadow-only until the owner approves otherwise:
/// raising `authority` to PAPER/LIVE, loosening the LLM delta bound or the
/// minimum coverage is a change of the order boundary, so a one-line config
/// edit must turn this red. A bundle built under it can rank in Shadow but
/// never enter.
#[test]
fn the_repository_policy_is_shadow_only() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../config/external_context_policy.json");
    let raw: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let policy = validate_policy(&raw).unwrap();
    assert_eq!(policy.authority.code(), "SHADOW_DECISION");
    assert!(policy.llm_max_abs_delta <= 10.0);
    assert!(policy.min_entry_coverage >= 0.75);
    assert!(
        raw["note"]
            .as_str()
            .is_some_and(|note| note.to_lowercase().contains("not approved"))
    );
    let bundle = build_bundle(
        "005930",
        "KR",
        "2026-08-21T00:00:00Z",
        &Sources::new(),
        &policy,
    )
    .unwrap();
    assert!(!eligibility(&bundle).entry);
    let decision = decide_entry(&bundle, "live", false, &Expected::default());
    assert!(decision.allowed && !decision.applied_to_entry);
}
