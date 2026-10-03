//! Golden: `stock_data::order_book` against the Python original's own outputs
//! (`tests/fixtures/order_book_parity.json`, written by
//! `gen_order_book_parity.py` from real `compute_obi` calls). Floats are
//! compared bit for bit through their `repr` text.

use serde_json::Value;
use stock_data::order_book::{
    DEFAULT_LEVELS, DEFAULT_THRESHOLD, ObiParams, compute_obi, obi_from_depth,
};

fn fixture() -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/order_book_parity.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn size(value: &Value) -> f64 {
    match value {
        Value::Number(n) => n.as_f64().unwrap(),
        Value::Object(o) => o["$float"].as_str().unwrap().parse().unwrap(),
        other => panic!("size {other}"),
    }
}

fn float(value: &Value) -> f64 {
    value.as_str().unwrap().parse().unwrap()
}

#[test]
fn compute_obi_matches_the_python_bit_for_bit() {
    let doc = fixture();
    assert_eq!(doc["defaults"]["levels"], u64::from(DEFAULT_LEVELS));
    assert_eq!(float(&doc["defaults"]["threshold"]), DEFAULT_THRESHOLD);
    let cases = doc["cases"].as_array().unwrap();
    assert!(cases.len() > 100);
    for case in cases {
        let bids: Vec<f64> = case["bids"].as_array().unwrap().iter().map(size).collect();
        let asks: Vec<f64> = case["asks"].as_array().unwrap().iter().map(size).collect();
        let levels = u8::try_from(case["levels"].as_u64().unwrap()).unwrap();
        let params = ObiParams::new(levels, float(&case["threshold"])).unwrap();
        let got = compute_obi(&bids, &asks, params);
        let want = &case["signal"];
        match got {
            None => assert!(want.is_null(), "{case}"),
            Some(sig) => {
                assert_eq!(sig.obi.to_bits(), float(&want["obi"]).to_bits(), "{case}");
                assert_eq!(sig.bid_depth, float(&want["bid_depth"]), "{case}");
                assert_eq!(sig.ask_depth, float(&want["ask_depth"]), "{case}");
                assert_eq!(
                    u64::from(sig.levels_used),
                    want["levels_used"].as_u64().unwrap()
                );
                assert_eq!(sig.is_bid_heavy, want["is_bid_heavy"], "{case}");
                assert_eq!(sig.is_ask_heavy, want["is_ask_heavy"], "{case}");
                // The persisted depth sums give the same verdict.
                assert_eq!(
                    obi_from_depth(sig.bid_depth, sig.ask_depth, params),
                    Some(sig)
                );
            }
        }
    }
}

#[test]
fn refused_parameters_carry_the_python_messages() {
    let doc = fixture();
    let message = |name: &str| {
        doc["param_errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .unwrap()["error"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        ObiParams::new(0, 0.3).unwrap_err().0,
        message("levels_zero")
    );
    assert_eq!(
        ObiParams::new(11, 0.3).unwrap_err().0,
        message("levels_eleven")
    );
    assert_eq!(
        ObiParams::new(5, 0.0).unwrap_err().0,
        message("threshold_zero")
    );
    assert_eq!(
        ObiParams::new(5, 1.0).unwrap_err().0,
        message("threshold_one")
    );
    assert_eq!(
        ObiParams::new(5, f64::NAN).unwrap_err().0,
        message("threshold_nan")
    );
}
