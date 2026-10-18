//! The stored `company_analysis_scores.v1` document of one analysis (`analysis_scores.py`
//! `score_document`, retired): the three formula blocks ([`super::score_blocks`]) and the verdict
//! block ([`super::metric_evaluations`]) next to the input identity — `analysis_id`, `revision`,
//! `evidence_set_id` and `pit_cutoff` of the document laid over stage 1, the sha256 of the stored
//! deep text (`file_sha256`, the desk's `_source_document_sha256`) and of the scored text
//! (`document_sha256`) — and the two formula revisions.
//!
//! The document must pass [`super::contract::check`] first: a refusal is the document's failure.

use std::sync::LazyLock;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::contract;
use super::metric_evaluations::{PeerSummary, evaluate_indexed};
use super::score_blocks;
use crate::error::{Result, invalid};
use crate::evaluate::SectorIndex;
use crate::py_compat::{Dumps, PyValue};

/// `SCHEMA`.
pub const SCHEMA: &str = "company_analysis_scores.v1";

/// What the formula revision fingerprints. Bump the date/serial when a rule of `horizon`,
/// `filing_assessment`, `sleeves` or `metric_evaluations` (or the `evaluate` engine) changes what
/// a document holds: the next batch then recomputes every document (the batch key and the
/// per-document skip compare it). Also when the laying over stage 1 changes
/// (`read::lay_over` / `merge_deep` / `deep_alone`): the kept peers ([`super::peers`]) are
/// summaries of laid texts and are read again only when this revision, the stage-1 key or a
/// bucket moves.
pub const FORMULA_LABEL: &str = "score-formulas.rust.2026-10-18.1";
/// What the financial-comparison revision fingerprints (bump it when `fin_compare` changes).
pub const FINANCIAL_COMPARISON_LABEL: &str = "financial-comparison.rust.2026-10-18.1";

static FORMULA_REVISION: LazyLock<String> =
    LazyLock::new(|| hex::encode(Sha256::digest(FORMULA_LABEL.as_bytes()))[..16].to_string());
static FINANCIAL_COMPARISON_REVISION: LazyLock<String> =
    LazyLock::new(|| hex::encode(Sha256::digest(FINANCIAL_COMPARISON_LABEL.as_bytes())));

/// `formula_revision` — 16 hex digits (the Python job's shape: the first 16 of a sha256), here of
/// [`FORMULA_LABEL`].
pub fn formula_revision() -> &'static str {
    &FORMULA_REVISION
}

/// `financial_comparison_revision` — a whole sha256 (64 hex digits: the desk's financials tab
/// refuses anything else, `stock-host` `analysis/financials.rs`), here of
/// [`FINANCIAL_COMPARISON_LABEL`].
pub fn financial_comparison_revision() -> &'static str {
    &FINANCIAL_COMPARISON_REVISION
}

/// The `formula` block: what computed each block, with the document's arguments.
pub fn formula() -> Value {
    json!({
        "horizon_decision_scores": "stock_analysis::score_formulas::horizon::build_horizon_decision_scores(analysis, decision_cutoff=pit_cutoff)",
        "investment_sleeves": "stock_analysis::score_formulas::sleeves::classify_investment_sleeves(analysis, decision_cutoff=pit_cutoff)",
        "metric_evaluations": "stock_analysis::score_formulas::metric_evaluations::evaluate(analysis, peers=같은 시장 저장 정본 전부)",
        "financial_comparison": "stock_analysis::score_formulas::fin_compare::build_financial_comparison(analysis)",
        "same_as": "stockbot horizon_scoring · investment_sleeves · metric_evaluations · financial_comparison 의 규칙 그대로(context 없음) — Python 판과의 동일성은 tests/scores_parity.rs · tests/scores_metric_evaluations.rs",
    })
}

/// `evaluate_metrics(raw, peers)`: the verdict block of a parsed document against the market's
/// peers (`index` = [`SectorIndex::new`] of `peers`, built once per market).
///
/// # Errors
///
/// A document that is not a JSON object (the Python `evaluate` failed on it: "판정 불가").
pub fn evaluate_metrics(doc: &Value, peers: &[PeerSummary], index: &SectorIndex) -> Result<Value> {
    if !doc.is_object() {
        return Err(invalid("company analysis must be an object"));
    }
    Ok(evaluate_indexed(doc, peers, index))
}

/// The two fingerprints of one scored document.
#[derive(Clone, Copy, Debug)]
pub struct Fingerprints<'a> {
    /// sha256 of the stored deep text (the score's `file_sha256`).
    pub file_sha256: &'a str,
    /// sha256 of the scored text, the deep text laid over stage 1 (`document_sha256`).
    pub document_sha256: &'a str,
}

/// `score_document(raw, now, revision, evaluations, source_sha256=...)` over the parsed scored
/// document `doc`; `generated_at_utc` = the run's clock (`rd.utc_iso`, [`crate::time::iso_utc`]).
///
/// # Errors
///
/// The contract refusal ([`contract::check`]) or a formula's (each block's own errors), as
/// [`crate::AnalysisError::Invalid`] ("계산 불가").
pub fn score_document(
    doc: &Value,
    fingerprints: Fingerprints<'_>,
    generated_at_utc: &str,
    evaluations: Value,
) -> Result<Value> {
    contract::check(doc).map_err(invalid)?;
    let blocks = score_blocks(doc)?;
    let field = |key: &str| doc.get(key).cloned().unwrap_or(Value::Null);
    let identity = doc.get("identity").cloned().unwrap_or(Value::Null);
    let cutoff = field("pit_cutoff");
    let mut out = Map::new();
    out.insert("schema".into(), json!(SCHEMA));
    out.insert("market".into(), identity["market"].clone());
    out.insert("symbol".into(), identity["symbol"].clone());
    out.insert("generated_at_utc".into(), json!(generated_at_utc));
    out.insert(
        "analysis".into(),
        json!({
            "analysis_id": field("analysis_id"),
            "revision": field("revision"),
            "evidence_set_id": doc["evidence"]["evidence_set_id"].clone(),
            "pit_cutoff": cutoff.clone(),
            "file_sha256": fingerprints.file_sha256,
            "document_sha256": fingerprints.document_sha256,
        }),
    );
    out.insert("decision_cutoff".into(), cutoff);
    out.insert("formula".into(), formula());
    out.insert("formula_revision".into(), json!(formula_revision()));
    out.insert(
        "financial_comparison_revision".into(),
        json!(financial_comparison_revision()),
    );
    if let Value::Object(blocks) = blocks {
        out.extend(blocks);
    }
    out.insert("metric_evaluations".into(), evaluations);
    Ok(Value::Object(out))
}

/// `json_document_text(document)`: two-space indent, UTF-8 kept, floats as CPython's `repr`, NaN /
/// Inf as `null`, a final newline — the text the lake stores (keys in `serde_json`'s sorted order,
/// where the Python kept insertion order: equal JSON, other bytes).
pub fn document_text(document: &Value) -> String {
    let mut text = Dumps::WRITE_JSON.text(&PyValue::from(document));
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revisions_have_the_shapes_their_readers_check() {
        assert_eq!(formula_revision().len(), 16);
        assert_eq!(financial_comparison_revision().len(), 64);
        assert!(
            financial_comparison_revision()
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        );
        assert!(formula_revision().bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn the_document_text_has_the_write_json_layout() {
        let text = document_text(&json!({"b": [1, 2.5], "a": "한"}));
        assert_eq!(
            text,
            "{\n  \"a\": \"한\",\n  \"b\": [\n    1,\n    2.5\n  ]\n}\n"
        );
    }
}
