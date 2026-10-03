//! `stock_data::rows_merge` against `fixtures/rows_merge_parity.json` — the snapshots, counts, lines
//! and errors the Python originals (`normalize/events.py` `merge_events`, `ingest_market_context.py`
//! `merge_rows`, `ingest_events.py` `merge_rows`, `ingest_fundamentals.py` `merge_rows`) produced on
//! the same rows (`fixtures/gen_rows_merge_parity.py`). Whole rows must match.

use serde_json::{Map, Value};
use stock_data::rows_merge::MergeError;
use stock_data::rows_merge::events::{EventRow, EventSlot, Regress, merge_events};
use stock_data::rows_merge::features::{FeatureRow, FeatureSlot, merge_features};
use stock_data::rows_merge::fundamentals::{
    FundamentalRow, FundamentalSlot, dart_fact_id, merge_fundamentals,
};
use stock_data::rows_merge::immutable::{ImmutableRow, ImmutableSlot, merge_immutable};
use stock_data::rows_merge::scalar::Scalar;

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/rows_merge_parity.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json")
}

fn float_of(text: &str) -> f64 {
    match text {
        "nan" => f64::NAN,
        "inf" => f64::INFINITY,
        "-inf" => f64::NEG_INFINITY,
        t => t.parse().expect("float repr"),
    }
}

fn scalar(v: &Value) -> Scalar {
    match v {
        Value::Null => Scalar::Null,
        Value::Bool(b) => Scalar::Bool(*b),
        Value::Number(n) => Scalar::Int(n.as_i64().expect("int")),
        Value::String(s) => Scalar::Str(s.clone()),
        Value::Object(o) => Scalar::Float(float_of(o["f"].as_str().expect("f"))),
        Value::Array(_) => panic!("no list cells"),
    }
}

fn opt_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Null => None,
        Value::Object(o) => Some(float_of(o["f"].as_str().unwrap())),
        Value::Number(n) => n.as_f64(),
        _ => panic!("value"),
    }
}

fn s(v: &Value) -> String {
    v.as_str().expect("str").to_string()
}

fn rows(case: &Value, key: &str) -> Vec<Map<String, Value>> {
    case[key]
        .as_array()
        .expect("rows")
        .iter()
        .map(|r| r.as_object().expect("row").clone())
        .collect()
}

/// Two rows equal as Python dicts (a `{"f": repr}` float compares by its repr text, so `nan` rows match).
fn same_rows(got: &[Map<String, Value>], want: &[Map<String, Value>], label: &str) {
    assert_eq!(got.len(), want.len(), "{label}: row count");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert_eq!(g, w, "{label}: row {i}");
    }
}

// ── events ─────────────────────────────────────────────────────────────────

fn event_row(m: &Map<String, Value>) -> EventRow {
    let payload: Value = serde_json::from_str(m["payload_json"].as_str().unwrap()).unwrap();
    EventRow {
        source_id: s(&m["source_id"]),
        source_event_id: s(&m["source_event_id"]),
        event_kind: s(&m["event_kind"]),
        revision: m["revision"].as_i64().unwrap(),
        payload_sha256: s(&m["payload_sha256"]),
        event_id: s(&m["event_id"]),
        available_date: m["available_date"].as_str().map(str::to_string),
        available_at_ns: m["available_at_ns"].as_i64(),
        detail_status: payload
            .get("detail_status")
            .and_then(Value::as_str)
            .map(str::to_string),
    }
}

fn event_materialize(
    slot: &EventSlot,
    existing: &[Map<String, Value>],
    incoming: &[Map<String, Value>],
) -> Map<String, Value> {
    match slot {
        EventSlot::Existing(i) => existing[*i].clone(),
        EventSlot::Incoming(i) => incoming[*i].clone(),
        EventSlot::Revised {
            incoming: i,
            revision,
            supersedes,
            event_id,
        } => {
            let mut row = incoming[*i].clone();
            row.insert("revision".into(), Value::from(*revision));
            row.insert("supersedes".into(), Value::from(supersedes.clone()));
            row.insert("event_id".into(), Value::from(event_id.clone()));
            row
        }
    }
}

#[test]
fn events_merge_matches_the_python_original() {
    let fx = fixture();
    for case in fx["events"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let existing = rows(case, "existing");
        let incoming = rows(case, "incoming");
        let policy = if case["policy"] == "dart" {
            Regress::DartDetailStatus
        } else {
            Regress::Never
        };
        let ex: Vec<EventRow> = existing.iter().map(event_row).collect();
        let inc: Vec<EventRow> = incoming.iter().map(event_row).collect();
        let merged = merge_events(&ex, &inc, policy);
        let snapshot: Vec<_> = merged
            .rows
            .iter()
            .map(|r| event_materialize(r, &existing, &incoming))
            .collect();
        same_rows(&snapshot, &rows(case, "snapshot"), name);
        let added: Vec<String> = merged
            .added
            .iter()
            .map(|r| s(&event_materialize(r, &existing, &incoming)["event_id"]))
            .collect();
        let want_added: Vec<String> = case["added"].as_array().unwrap().iter().map(s).collect();
        assert_eq!(added, want_added, "{name}: added");
        assert_eq!(
            merged.reobserved as i64,
            case["reobserved"].as_i64().unwrap(),
            "{name}"
        );
        let revised: Vec<String> = case["revised"].as_array().unwrap().iter().map(s).collect();
        assert_eq!(merged.revised, revised, "{name}: revised");
        let held: Vec<String> = case["held"].as_array().unwrap().iter().map(s).collect();
        assert_eq!(merged.held, held, "{name}: held");
    }
}

// ── features ───────────────────────────────────────────────────────────────

fn feature_row(m: &Map<String, Value>) -> FeatureRow {
    FeatureRow {
        instrument_id: s(&m["instrument_id"]),
        ts_ns: m["ts_ns"].as_i64().unwrap(),
        feature_id: s(&m["feature_id"]),
        feature_version: s(&m["feature_version"]),
        value_kind: s(&m["value_kind"]),
        value: opt_f64(&m["value"]),
        value_raw: m["value_raw"].as_i64(),
        value_scale: m["value_scale"].as_i64(),
        quality: s(&m["quality"]),
    }
}

#[test]
fn features_merge_matches_the_python_original() {
    let fx = fixture();
    assert_eq!(
        fx["value_columns"],
        serde_json::json!(["value_kind", "value", "value_raw", "value_scale", "quality"])
    );
    for case in fx["features"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let existing = rows(case, "existing");
        let incoming = rows(case, "incoming");
        let ex: Vec<FeatureRow> = existing.iter().map(feature_row).collect();
        let inc: Vec<FeatureRow> = incoming.iter().map(feature_row).collect();
        let merged = merge_features(&ex, &inc);
        let pick = |slot: &FeatureSlot| match slot {
            FeatureSlot::Existing(i) => existing[*i].clone(),
            FeatureSlot::Incoming(i) => incoming[*i].clone(),
        };
        let snapshot: Vec<_> = merged.rows.iter().map(pick).collect();
        same_rows(&snapshot, &rows(case, "snapshot"), name);
        let added: Vec<_> = merged.added.iter().map(|i| incoming[*i].clone()).collect();
        same_rows(&added, &rows(case, "added"), name);
        assert_eq!(
            merged.reobserved as i64,
            case["reobserved"].as_i64().unwrap(),
            "{name}"
        );
        let conflicts: Vec<String> = case["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .map(s)
            .collect();
        assert_eq!(merged.conflicts, conflicts, "{name}: conflicts");
    }
}

// ── immutable SEC events · DART fundamentals ───────────────────────────────

fn items(m: &Map<String, Value>) -> Vec<(String, Scalar)> {
    m.iter().map(|(k, v)| (k.clone(), scalar(v))).collect()
}

fn error_of(err: &MergeError) -> Vec<String> {
    let class = match err {
        MergeError::Runtime(_) => "RuntimeError",
        MergeError::MissingColumn(_) => "KeyError",
        MergeError::Type(_) => "TypeError",
    };
    vec![class.to_string(), err.to_string()]
}

#[test]
fn immutable_events_merge_matches_the_python_original() {
    let fx = fixture();
    for case in fx["sec_events"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let existing = rows(case, "existing");
        let incoming = rows(case, "incoming");
        let to_row = |m: &Map<String, Value>| ImmutableRow {
            key: (
                s(&m["source_id"]),
                s(&m["source_event_id"]),
                s(&m["event_kind"]),
            ),
            items: items(m),
            available_at_ns: scalar(&m["available_at_ns"]),
        };
        let ex: Vec<_> = existing.iter().map(to_row).collect();
        let inc: Vec<_> = incoming.iter().map(to_row).collect();
        match merge_immutable(&ex, &inc) {
            Ok(merged) => {
                let snapshot: Vec<_> = merged
                    .rows
                    .iter()
                    .map(|slot| match slot {
                        ImmutableSlot::Existing(i) => existing[*i].clone(),
                        ImmutableSlot::Incoming(i) => incoming[*i].clone(),
                    })
                    .collect();
                same_rows(&snapshot, &rows(case, "snapshot"), name);
                assert_eq!(
                    merged.added as i64,
                    case["added"].as_i64().unwrap(),
                    "{name}"
                );
            }
            Err(err) => {
                let want: Vec<String> = case["error"]
                    .as_array()
                    .expect("error case")
                    .iter()
                    .map(s)
                    .collect();
                assert_eq!(error_of(&err), want, "{name}");
            }
        }
    }
}

#[test]
fn fundamentals_merge_matches_the_python_original() {
    let fx = fixture();
    for case in fx["fundamentals"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let existing = rows(case, "existing");
        let incoming = rows(case, "incoming");
        let ex: Vec<_> = existing
            .iter()
            .map(|m| FundamentalRow { items: items(m) })
            .collect();
        let inc: Vec<_> = incoming
            .iter()
            .map(|m| FundamentalRow { items: items(m) })
            .collect();
        for (row, map) in ex.iter().zip(&existing) {
            assert_eq!(
                dart_fact_id(row, None).unwrap(),
                s(&map["fact_id"]),
                "{name}: fact_id"
            );
        }
        match merge_fundamentals(&ex, &inc) {
            Ok(merged) => {
                let snapshot: Vec<_> = merged
                    .rows
                    .iter()
                    .map(|slot| match slot {
                        FundamentalSlot::Existing(i) => existing[*i].clone(),
                        FundamentalSlot::Incoming(i) => incoming[*i].clone(),
                        FundamentalSlot::Revised {
                            incoming: i,
                            revision,
                            supersedes,
                            fact_id,
                        } => {
                            let mut row = incoming[*i].clone();
                            row.insert("revision".into(), Value::from(*revision));
                            row.insert("supersedes".into(), Value::from(supersedes.clone()));
                            row.insert("fact_id".into(), Value::from(fact_id.clone()));
                            row
                        }
                    })
                    .collect();
                same_rows(&snapshot, &rows(case, "snapshot"), name);
                assert_eq!(
                    merged.added as i64,
                    case["added"].as_i64().unwrap(),
                    "{name}"
                );
            }
            Err(err) => {
                let want: Vec<String> = case["error"]
                    .as_array()
                    .expect("error case")
                    .iter()
                    .map(s)
                    .collect();
                assert_eq!(error_of(&err), want, "{name}");
            }
        }
    }
}
