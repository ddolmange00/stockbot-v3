//! Parity of the company-analysis score formulas ([`stock_analysis::score_formulas`]) with the
//! unchanged Python modules (`horizon_scoring`, `filing_intelligence`'s assessment,
//! `investment_sleeves`, `financial_comparison`).
//!
//! Every `tests/fixtures/scores/*.json` holds one stored analysis document (`input`), the decision
//! cutoff the Python was called with (`decision_cutoff`, `null` = none) and the Python output of the
//! blocks that case varies (`expected`), written by `tests/fixtures/scores/gen_expected.py`:
//!
//! ```text
//! C:\stock\venv-dev\Scripts\python.exe -X utf8 rust/stock-analysis/tests/fixtures/scores/gen_expected.py
//! ```
//!
//! Equality is exact on JSON values — an `int` is not a `float`, key order does not matter, list
//! order does. Tolerances: none. The formulas' one libm call is the revenue CAGR's `pow`
//! (`_long_term_axes`, `growth_durability` and its `annual_revenue_cagr_pct=` evidence): Python's
//! `float ** float` and Rust's `f64::powf` both call the C runtime's `pow` on the Windows target,
//! and the value reaches the output only through `round(x, 1)` and `.2f`; were a fixture to differ
//! there by the last digit, that field is the one to give a tolerance.

use std::path::{Path, PathBuf};

use serde_json::Value;
use stock_analysis::score_formulas::{fin_compare, horizon, score_blocks, sleeves};

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scores")
}

fn fixtures() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(fixture_dir())
        .expect("fixture directory")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    paths
}

/// The first path at which `actual` differs from `expected`.
fn difference(expected: &Value, actual: &Value, path: &str) -> Option<String> {
    match (expected, actual) {
        (Value::Object(want), Value::Object(got)) => {
            for key in want.keys() {
                let at = format!("{path}.{key}");
                match got.get(key) {
                    None => return Some(format!("{at}: missing (expected {})", want[key])),
                    Some(value) => {
                        if let Some(found) = difference(&want[key], value, &at) {
                            return Some(found);
                        }
                    }
                }
            }
            got.keys()
                .find(|key| !want.contains_key(*key))
                .map(|key| format!("{path}.{key}: unexpected {}", got[key]))
        }
        (Value::Array(want), Value::Array(got)) => {
            for (index, (w, g)) in want.iter().zip(got).enumerate() {
                if let Some(found) = difference(w, g, &format!("{path}[{index}]")) {
                    return Some(found);
                }
            }
            (want.len() != got.len())
                .then(|| format!("{path}: {} items, expected {}", got.len(), want.len()))
        }
        _ => (expected != actual).then(|| format!("{path}: expected {expected}, got {actual}")),
    }
}

fn check(
    failures: &mut Vec<String>,
    name: &str,
    block: &str,
    expected: &Value,
    actual: stock_analysis::error::Result<Value>,
) {
    match actual {
        Ok(got) => {
            if let Some(found) = difference(expected, &got, block) {
                failures.push(format!("{name}: {found}"));
            }
        }
        Err(err) => failures.push(format!("{name}: {block} refused: {err}")),
    }
}

#[test]
fn score_formulas_match_the_python_modules() {
    let paths = fixtures();
    assert!(
        paths.len() >= 40,
        "expected the generated fixtures in {}, found {}",
        fixture_dir().display(),
        paths.len()
    );
    let mut failures: Vec<String> = Vec::new();
    for path in &paths {
        let text = std::fs::read_to_string(path).expect("fixture text");
        let fixture: Value = serde_json::from_str(&text).expect("fixture JSON");
        let name = fixture["name"].as_str().unwrap_or("?").to_string();
        let input = &fixture["input"];
        let cutoff = fixture["decision_cutoff"].as_str();
        let expected = &fixture["expected"];

        if let Some(want) = expected.get("horizon_decision_scores") {
            check(
                &mut failures,
                &name,
                "horizon_decision_scores",
                want,
                horizon::build_horizon_decision_scores(input, cutoff),
            );
        }
        if let Some(want) = expected.get("investment_sleeves") {
            check(
                &mut failures,
                &name,
                "investment_sleeves",
                want,
                sleeves::classify_investment_sleeves(input, cutoff),
            );
        }
        if let Some(reason) = expected.get("investment_sleeves_error")
            && let Ok(got) = sleeves::classify_investment_sleeves(input, cutoff)
        {
            failures.push(format!(
                "{name}: investment_sleeves should be refused ({reason}), got {got}"
            ));
        }
        if let Some(want) = expected.get("financial_comparison") {
            check(
                &mut failures,
                &name,
                "financial_comparison",
                want,
                fin_compare::build_financial_comparison(input),
            );
        }
        // `score_document`'s call: all three blocks with the analysis's own cutoff.
        let default_cutoff = cutoff.is_some() && cutoff == input["pit_cutoff"].as_str();
        let blocks = [
            "financial_comparison",
            "horizon_decision_scores",
            "investment_sleeves",
        ];
        if default_cutoff && blocks.iter().all(|block| expected.get(*block).is_some()) {
            let want: serde_json::Map<String, Value> = blocks
                .iter()
                .map(|block| ((*block).to_string(), expected[*block].clone()))
                .collect();
            check(
                &mut failures,
                &name,
                "score_blocks",
                &Value::Object(want),
                score_blocks(input),
            );
        }
    }
    assert!(
        failures.is_empty(),
        "{} difference(s) over {} fixtures:\n{}",
        failures.len(),
        paths.len(),
        failures.join("\n")
    );
}
