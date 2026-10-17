//! Parity of `stock_analysis::score_formulas::metric_evaluations` with the retired Python module
//! `stockbot/analysis/metric_evaluations.py`: `tests/fixtures/metric_evaluations.json` is that
//! module's output (`summarize` and `evaluate`, with the exact text its digest hashed) for the
//! documents the fixture carries — written at `wk/5a-scores` 8bbf585ae by
//! `scripts/ops/data_jobs/score_parity_fixtures.py` and frozen when the Python module was deleted
//! (`metric_evaluations.py` and `rust/stock-analysis/src/evaluate.rs` were unchanged between that
//! commit and the deletion). Same keys, same integer-versus-float typing, every float bit for bit,
//! every reason string exactly.

use serde_json::{Value, json};
use stock_analysis::evaluate::Observation;
use stock_analysis::py_compat::{Dumps, Layout, PyValue};
use stock_analysis::score_formulas::metric_evaluations::{self, PeerSummary};

fn fixture() -> Value {
    let path = format!(
        "{}/tests/fixtures/metric_evaluations.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn observation_json(o: &Observation) -> Value {
    json!({
        "value": o.value,
        "reason": o.reason,
        "as_of": o.as_of,
        "period": o.period,
        "unit": o.unit,
    })
}

fn summary_json(peer: &PeerSummary) -> Value {
    let observations: serde_json::Map<String, Value> = stock_analysis::evaluate::METRICS
        .iter()
        .zip(&peer.observations)
        .map(|(spec, o)| (spec.key.to_string(), observation_json(o)))
        .collect();
    json!({
        "symbol": peer.symbol,
        "sector": peer.sector,
        "pit_cutoff": peer.pit_cutoff,
        "observations": observations,
    })
}

/// `json.dumps(value, sort_keys=True, ensure_ascii=False)`.
fn dumps_sorted(value: &Value) -> String {
    Dumps {
        layout: Layout::Default,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::from(value))
}

#[test]
fn metric_evaluations_match_python() {
    let golden = fixture();
    assert_eq!(
        golden["rule_version"].as_str(),
        Some(stock_analysis::evaluate::RULE_VERSION)
    );
    let cases = golden["cases"].as_array().expect("cases");
    assert!(cases.len() >= 12, "fixture shrank: {} cases", cases.len());
    let (mut ready_sector, mut ready_self, mut docs_checked) = (0usize, 0usize, 0usize);
    for case in cases {
        let name = case["name"].as_str().unwrap_or("?");
        let docs = case["docs"].as_array().expect("docs");
        let peers: Vec<PeerSummary> = docs.iter().map(metric_evaluations::summarize).collect();
        let want_summaries = case["summaries"].as_array().expect("summaries");
        assert_eq!(peers.len(), want_summaries.len(), "{name}");
        for (i, (peer, want)) in peers.iter().zip(want_summaries).enumerate() {
            assert_eq!(&summary_json(peer), want, "{name} summary of doc {i}");
        }
        let index = stock_analysis::evaluate::SectorIndex::new(&peers);
        for result in case["results"].as_array().expect("results") {
            let i = result["index"].as_u64().expect("index") as usize;
            let want = &result["evaluation"];
            let got = metric_evaluations::evaluate_indexed(&docs[i], &peers, &index);
            assert_eq!(got, *want, "{name} evaluation of doc {i}");
            assert_eq!(
                metric_evaluations::evaluate(&docs[i], &peers),
                *want,
                "{name} evaluate() of doc {i}"
            );
            if let Some(input) = result["digest_input"].as_str() {
                let mut bare = got.clone();
                bare.as_object_mut().expect("object").remove("digest");
                assert_eq!(dumps_sorted(&bare), input, "{name} digest input of doc {i}");
                assert_eq!(
                    Some(metric_evaluations::digest_of(&bare).as_str()),
                    want["digest"].as_str(),
                    "{name} digest of doc {i}"
                );
            }
            for metric in got["metrics"].as_array().expect("metrics") {
                ready_sector += usize::from(metric["sector"]["status"] == "READY");
                ready_self += usize::from(metric["self_history"]["status"] == "READY");
            }
            docs_checked += 1;
        }
    }
    // The fixture must exercise the percentile code, not only the NOT_READY reasons.
    assert!(
        ready_sector > 500 && ready_self > 400,
        "fixture too thin: sector READY {ready_sector}, own-history READY {ready_self}"
    );
    assert!(
        docs_checked > 150,
        "fixture too thin: {docs_checked} documents"
    );
}

#[test]
fn utc_normaliser_reads_what_python_reads() {
    for (input, want) in [
        ("2026-09-22T23:17:48Z", Some("2026-09-22T23:17:48Z")),
        (
            "2026-09-22T23:17:48.5Z",
            Some("2026-09-22T23:17:48.500000Z"),
        ),
        (
            "2026-09-22T23:17:48.000000+00:00",
            Some("2026-09-22T23:17:48Z"),
        ),
        ("2026-09-23T08:17:48+09:00", Some("2026-09-22T23:17:48Z")),
        ("2026-09-22T12:00:00-05:30", Some("2026-09-22T17:30:00Z")),
        ("2026-09-22 23:17:48+00:00", Some("2026-09-22T23:17:48Z")),
        ("2026-09-22T23:17:48", None),
        ("2026-09-22", None),
        ("not a time at all", None),
    ] {
        assert_eq!(
            metric_evaluations::utc(Some(&json!(input))).as_deref(),
            want,
            "{input}"
        );
    }
    assert_eq!(metric_evaluations::utc(Some(&json!(20260922))), None);
    assert_eq!(metric_evaluations::utc(None), None);
}
