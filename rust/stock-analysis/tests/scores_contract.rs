//! `score_formulas::contract` against the Python contract it ports
//! (`stockbot/shared/contracts/company_analysis.py` `parse_company_analysis`, which stays — the
//! producers build documents through it):
//!
//! * every `tests/fixtures/scores/*.json` input — documents the Python parsed when their
//!   expectations were generated — passes;
//! * every case of `tests/fixtures/contract/contract_cases.json` (an edit of one of those inputs and
//!   what the Python said of it, written by `tests/fixtures/contract/gen_contract_cases.py`) gives the
//!   same outcome: accepted, or refused with the same exception class (`check_class`; an
//!   `AttributeError` / `KeyError` is a `TypeError` there) and — for a
//!   `CompanyAnalysisContractError` or a `ValueError` — the same message (a `TypeError`'s own text
//!   is not compared). The cases edit every section's rules and the nested receipts, at least one
//!   document per rule.

use std::path::{Path, PathBuf};

use serde_json::Value;
use stock_analysis::score_formulas::contract;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(path: &Path) -> Value {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn input_of(base: &str) -> Value {
    read(&fixtures().join("scores").join(format!("{base}.json")))["input"].clone()
}

/// `(parent pointer, last key)` of a JSON pointer.
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// The generator's edit operations: `set` · `del` · `append` · `copy` (`from` another pointer).
fn apply(doc: &mut Value, edits: &[Value]) {
    for edit in edits {
        let path = edit["path"].as_str().expect("edit path");
        let op = edit["op"].as_str().expect("edit op");
        if op == "append" {
            doc.pointer_mut(path)
                .and_then(Value::as_array_mut)
                .unwrap_or_else(|| panic!("append target {path}"))
                .push(edit["value"].clone());
            continue;
        }
        let value = match op {
            "set" => Some(edit["value"].clone()),
            "copy" => Some(
                doc.pointer(edit["from"].as_str().expect("copy source"))
                    .unwrap_or_else(|| panic!("copy source of {path}"))
                    .clone(),
            ),
            "del" => None,
            other => panic!("unknown edit op {other}"),
        };
        let (parent, key) = split(path);
        match doc.pointer_mut(parent) {
            Some(Value::Object(map)) => match value {
                Some(value) => {
                    map.insert(key.to_string(), value);
                }
                None => {
                    map.remove(key);
                }
            },
            Some(Value::Array(items)) => {
                let index: usize = key.parse().expect("array index");
                match value {
                    Some(value) => items[index] = value,
                    None => {
                        items.remove(index);
                    }
                }
            }
            _ => panic!("edit parent {parent} of {path}"),
        }
    }
}

#[test]
fn every_document_the_python_parsed_passes() {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(fixtures().join("scores"))
        .expect("fixture directory")
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 40, "found {} fixtures", paths.len());
    let refused: Vec<String> = paths
        .iter()
        .filter_map(|path| {
            let fixture = read(path);
            contract::check(&fixture["input"])
                .err()
                .map(|why| format!("{}: {why}", path.display()))
        })
        .collect();
    assert!(refused.is_empty(), "refused:\n{}", refused.join("\n"));
}

#[test]
fn the_contract_refuses_what_the_python_refuses() {
    let golden = read(&fixtures().join("contract").join("contract_cases.json"));
    let cases = golden["cases"].as_array().expect("cases");
    assert!(cases.len() >= 900, "fixture shrank: {} cases", cases.len());
    let mut differences: Vec<String> = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        let mut doc = input_of(case["base"].as_str().expect("base"));
        apply(&mut doc, case["edits"].as_array().expect("edits"));
        let got = contract::check_class(&doc);
        let refusal = &case["refusal"];
        match (refusal.is_null(), &got) {
            (true, Ok(())) => {}
            (true, Err((class, why))) => differences.push(format!(
                "{name}: Python accepts, Rust refused ({class}): {why}"
            )),
            (false, Ok(())) => differences.push(format!(
                "{name}: Python refused ({}), Rust accepted",
                refusal["message"]
            )),
            (false, Err((class, why))) => {
                let message = refusal["message"].as_str().unwrap_or_default();
                let python = refusal["type"].as_str().unwrap_or_default();
                let expected = match python {
                    "AttributeError" | "KeyError" => "TypeError",
                    other => other,
                };
                if *class != expected {
                    differences.push(format!(
                        "{name}: Python {python} '{message}', Rust {class} '{why}'"
                    ));
                } else if expected != "TypeError" && why != message {
                    differences.push(format!("{name}: Python '{message}', Rust '{why}'"));
                }
            }
        }
    }
    assert!(
        differences.is_empty(),
        "{} difference(s):\n{}",
        differences.len(),
        differences.join("\n")
    );
}
