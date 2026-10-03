//! Golden: `stock_strategy::wait_better` against the Python original's own
//! outputs (`tests/fixtures/wait_better_parity.json`, written by
//! `gen_wait_better_parity.py` from real calls). Floats are compared bit for
//! bit through their `repr` text.

use std::collections::BTreeMap;

use serde_json::Value;
use stock_strategy::wait_better::{
    KNOWN_SIGNALS, WaitPolicy, evaluate, policy_for_family, score_atr_ext, score_level_gap,
    score_rvol_decay, score_time_min,
};

fn fixture() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/wait_better_parity.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A recorded `repr(float)` (or `None`).
fn f(value: &Value) -> Option<f64> {
    value.as_str().map(|text| text.parse::<f64>().unwrap())
}

fn same(a: Option<f64>, b: Option<f64>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.to_bits() == y.to_bits() || (x.is_nan() && y.is_nan()),
        _ => false,
    }
}

/// A fixture feature value as the typed hint the Rust API takes: numbers and
/// the NaN/inf markers become `f64`; `null`, booleans and strings are not
/// numeric hints (the Python gave them 0) and are left out.
fn features(raw: &Value) -> Option<BTreeMap<String, f64>> {
    let map = raw.as_object()?;
    Some(
        map.iter()
            .filter_map(|(k, v)| {
                let value = match v {
                    Value::Number(n) => n.as_f64(),
                    Value::Object(o) => o
                        .get("$float")
                        .and_then(Value::as_str)
                        .map(|t| t.parse().unwrap()),
                    _ => None,
                }?;
                Some((k.clone(), value))
            })
            .collect(),
    )
}

#[test]
fn family_priors_match_the_python() {
    let doc = fixture();
    assert_eq!(serde_json::json!(KNOWN_SIGNALS), doc["known_signals"]);
    for (family, want) in doc["policies"].as_object().unwrap() {
        let family = (family != "None").then_some(family.as_str());
        let policy = policy_for_family(family);
        assert_eq!(policy.family(), want["family"], "{family:?}");
        assert_eq!(policy.enabled(), want["enabled"], "{family:?}");
        assert_eq!(Some(policy.thr()), f(&want["thr"]), "{family:?}");
        let ids: Vec<&str> = policy.signals().iter().map(|s| s.0).collect();
        assert_eq!(serde_json::json!(ids), want["signal_ids"], "{family:?}");
        let weights: Vec<Option<f64>> = policy.signals().iter().map(|s| Some(s.1)).collect();
        let want_w: Vec<Option<f64>> = want["weights"].as_array().unwrap().iter().map(f).collect();
        assert_eq!(weights, want_w, "{family:?}");
    }
}

#[test]
fn evaluations_match_the_python_bit_for_bit() {
    let doc = fixture();
    let cases = doc["evaluations"].as_array().unwrap();
    assert!(cases.len() > 100);
    for case in cases {
        let policy = policy_for_family(case["family"].as_str());
        let feats = features(&case["features"]);
        let v = evaluate(feats.as_ref(), &policy);
        let label = format!("{case}");
        assert!(same(Some(v.score), f(&case["score"])), "{label}");
        assert_eq!(v.wait_better, case["wait_better"], "{label}");
        assert_eq!(v.loose_fill, case["loose_fill"], "{label}");
        assert!(same(Some(v.thr), f(&case["thr"])), "{label}");
        assert_eq!(v.family, case["family_out"], "{label}");
        let want = case["contributions"].as_array().unwrap();
        assert_eq!(v.contributions.len(), want.len(), "{label}");
        for (got, want) in v.contributions.iter().zip(want) {
            assert_eq!(got.0, want[0], "{label}");
            assert!(same(Some(got.1), f(&want[1])), "{label}");
            assert!(same(Some(got.2), f(&want[2])), "{label}");
        }
    }
}

#[test]
fn scalers_match_the_python_bit_for_bit() {
    let doc = fixture();
    for row in doc["score_rvol_decay"].as_array().unwrap() {
        let got = score_rvol_decay(f(&row[0]), f(&row[1]), f(&row[2]).unwrap()).unwrap();
        assert!(same(got, f(&row[3])), "{row}");
    }
    for row in doc["score_level_gap"].as_array().unwrap() {
        let got = score_level_gap(f(&row[0]), f(&row[1]), f(&row[2]).unwrap()).unwrap();
        assert!(same(got, f(&row[3])), "{row}");
    }
    for row in doc["score_atr_ext"].as_array().unwrap() {
        let got = score_atr_ext(f(&row[0]), f(&row[1]), f(&row[2]), f(&row[3]).unwrap()).unwrap();
        assert!(same(got, f(&row[4])), "{row}");
    }
    for row in doc["score_time_min"].as_array().unwrap() {
        let got = score_time_min(f(&row[0]), f(&row[1]).unwrap()).unwrap();
        assert!(same(got, f(&row[2])), "{row}");
    }
}

#[test]
fn refused_parameters_carry_the_python_messages() {
    let doc = fixture();
    let errors: BTreeMap<&str, &str> = doc["scaler_errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap(), e["error"].as_str().unwrap()))
        .collect();
    assert_eq!(
        score_rvol_decay(Some(0.5), Some(1.0), 0.0).unwrap_err().0,
        errors["rvol_k_zero"]
    );
    assert_eq!(
        score_rvol_decay(Some(0.5), Some(1.0), 1.5).unwrap_err().0,
        errors["rvol_k_high"]
    );
    assert_eq!(
        score_level_gap(Some(100.0), Some(100.0), 0.0)
            .unwrap_err()
            .0,
        errors["gap_eps_zero"]
    );
    assert_eq!(
        score_atr_ext(Some(100.0), Some(100.0), Some(1.0), -1.0)
            .unwrap_err()
            .0,
        errors["atr_thr_neg"]
    );
    assert_eq!(
        score_time_min(Some(10.0), 0.0).unwrap_err().0,
        errors["time_t0_zero"]
    );

    let policy: BTreeMap<&str, &str> = doc["policy_errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["name"].as_str().unwrap(), e["error"].as_str().unwrap()))
        .collect();
    let refuse = |family: &str, ids: &[&str], w: &[f64], thr: f64| {
        WaitPolicy::new(family, ids, w, thr, true).unwrap_err().0
    };
    assert_eq!(refuse("  ", &[], &[], 0.5), policy["blank_family"]);
    assert_eq!(refuse("X", &["WB-HOLD-N"], &[], 0.5), policy["length"]);
    assert_eq!(
        refuse("X", &["WB-NOPE"], &[1.0], 0.5),
        policy["unknown_signal"]
    );
    assert_eq!(
        refuse("X", &["WB-HOLD-N"], &[-0.1], 0.5),
        policy["negative_weight"]
    );
    assert_eq!(refuse("X", &[], &[], f64::NAN), policy["nan_thr"]);
}
