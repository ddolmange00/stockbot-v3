//! `stockbot/analysis/horizon_scoring.py` `build_horizon_decision_scores(analysis,
//! decision_cutoff=...)` — the intraday, swing and long-term research scores of one analysis, three
//! independent receipts that never roll up into one number.
//!
//! Ported for the callers' arguments: no `context` (`analysis_scores.py` `score_document` passes
//! `decision_cutoff=pit_cutoff`, `toss_account_ledger` passes nothing). Without a context the price
//! receipt is the analysis snapshot (`stale: True`) and the candidate block is empty, so the context
//! branches (a quote receipt, candidate liquidity, approach facts, candidate scores, risk flags,
//! sector relative strength) are not ported. `summarize_horizon_decision_scores` has no caller and
//! is not ported either.

use chrono::NaiveDate;
use serde_json::{Map, Value};

use super::filing_assessment::{
    FILING_DIGEST_PROMPT_REVISION, FILING_EXTRACTION_REVISION, GATE_MAX_AGE_DAYS,
    deterministic_filing_gate, filing_finding_assessment, filing_sector_key, finding_to_dict,
};
use super::{
    PyNum, clamp, dedupe, field, format_g, iso_date, items, num, object, opt_float, opt_int_str,
    or_default, py_builtin_sum, py_min, py_str, raw, seoul_date, str_list, text, truthy, utc_date,
    utc_micros, utc_micros_text,
};
use crate::error::{Result, invalid};
use crate::py_compat::{py_fixed, py_float, py_round, py_strip, py_sum};

/// `SCHEMA_VERSION`.
pub const SCHEMA_VERSION: &str = "horizon_decision_scores.v2";
/// `AUTHORITY`: research only, never an execution input.
pub const AUTHORITY: &str = "RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION";
/// `STATUS_SCORED`.
pub const STATUS_SCORED: &str = "SCORED";
/// `STATUS_INSUFFICIENT_DATA`.
pub const STATUS_INSUFFICIENT_DATA: &str = "INSUFFICIENT_DATA";
/// `STATUS_BLOCKED`.
pub const STATUS_BLOCKED: &str = "BLOCKED";
/// `STATUS_FUTURE_DATA_BLOCKED`.
pub const STATUS_FUTURE_DATA_BLOCKED: &str = "FUTURE_DATA_BLOCKED";

const GRADE_A: f64 = 80.0;
const GRADE_B: f64 = 60.0;
/// `_finalize`'s `grade_a_coverage` (no caller overrides it).
const GRADE_A_COVERAGE: f64 = 0.75;

/// One axis receipt (`_axis`).
struct Axis {
    score: Option<f64>,
    weight: f64,
    evidence: Vec<String>,
    missing: Vec<String>,
}

/// The axes of a horizon in their (dict) order.
type Axes = Vec<(&'static str, Axis)>;

/// `_axis(score, weight, evidence=..., missing=...)`: the score clamped to [0, 100] and rounded to
/// one decimal, evidence and missing de-duplicated.
fn axis(score: Option<f64>, weight: f64, evidence: Vec<String>, missing: Vec<String>) -> Axis {
    Axis {
        score: score.map(|value| py_round(clamp(0.0, 100.0, value), 1)),
        weight,
        evidence: dedupe(evidence),
        missing: dedupe(missing),
    }
}

impl Axis {
    fn json(&self) -> Value {
        object([
            ("score", opt_float(self.score)),
            ("weight", Value::from(self.weight)),
            ("evidence", str_list(&self.evidence)),
            ("missing", str_list(&self.missing)),
        ])
    }
}

/// A score cap.
struct Cap {
    max_score: f64,
    reason: &'static str,
}

fn cap(max_score: f64, reason: &'static str) -> Cap {
    Cap { max_score, reason }
}

/// `_finalize`'s inputs.
struct Horizon<'a> {
    horizon: &'static str,
    axes: Axes,
    minimum_coverage: f64,
    hard_gates: &'a [String],
    eligibility_gates: Vec<String>,
    caps: Vec<Cap>,
    warnings: Vec<String>,
}

fn grade(score: f64) -> &'static str {
    if score >= GRADE_A {
        "A"
    } else if score >= GRADE_B {
        "B"
    } else {
        "C"
    }
}

/// `_finalize`: coverage-weighted mean of the observed axes, hard gates → `BLOCKED`, eligibility
/// gates or short coverage → `INSUFFICIENT_DATA`, otherwise the capped score (grade A needs
/// coverage ≥ 0.75).
fn finalize(horizon: Horizon<'_>) -> Value {
    let weights: Vec<f64> = horizon.axes.iter().map(|(_, row)| row.weight).collect();
    let total_weight = py_sum(&weights);
    let observed: Vec<&Axis> = horizon
        .axes
        .iter()
        .map(|(_, row)| row)
        .filter(|row| row.score.is_some())
        .collect();
    let observed_weight = py_sum(&observed.iter().map(|row| row.weight).collect::<Vec<_>>());
    let coverage = if total_weight != 0.0 {
        observed_weight / total_weight
    } else {
        0.0
    };
    let base_score = (observed_weight != 0.0).then(|| {
        let weighted: Vec<f64> = observed
            .iter()
            .map(|row| row.score.unwrap_or(0.0) * row.weight)
            .collect();
        py_sum(&weighted) / observed_weight
    });
    let mut caps: Vec<(f64, &'static str)> = horizon
        .caps
        .iter()
        .filter(|row| !row.reason.is_empty())
        .map(|row| (row.max_score, row.reason))
        .collect();
    let cap_value = caps.iter().map(|row| row.0).reduce(py_min).unwrap_or(100.0);
    let gates = dedupe(horizon.hard_gates.iter().cloned());
    let eligibility = dedupe(horizon.eligibility_gates);
    let (status, score, letter) = if !gates.is_empty() {
        (STATUS_BLOCKED, None, None)
    } else {
        match base_score {
            // `coverage < minimum` is INSUFFICIENT_DATA; coverage is never NaN (weights > 0).
            Some(base) if eligibility.is_empty() && coverage >= horizon.minimum_coverage => {
                let mut score = py_min(base, cap_value);
                if coverage < GRADE_A_COVERAGE {
                    score = py_min(score, GRADE_A - 0.1);
                    caps.push((
                        GRADE_A - 0.1,
                        "GRADE_A_REQUIRES_BROADER_INDEPENDENT_EVIDENCE",
                    ));
                }
                let score = py_round(score, 1);
                (STATUS_SCORED, Some(score), Some(grade(score)))
            }
            _ => (STATUS_INSUFFICIENT_DATA, None, None),
        }
    };
    let missing = dedupe(
        horizon
            .axes
            .iter()
            .flat_map(|(_, row)| row.missing.iter().cloned()),
    );
    let mut axes = Map::new();
    for (name, row) in &horizon.axes {
        axes.insert((*name).to_string(), row.json());
    }
    object([
        ("horizon", Value::from(horizon.horizon)),
        ("status", Value::from(status)),
        ("score", opt_float(score)),
        ("grade", letter.map_or(Value::Null, Value::from)),
        ("coverage", Value::from(py_round(coverage, 3))),
        ("minimum_coverage", Value::from(horizon.minimum_coverage)),
        ("axes", Value::Object(axes)),
        ("hard_gates", str_list(&gates)),
        ("eligibility_gates", str_list(&eligibility)),
        (
            "caps",
            Value::Array(
                caps.iter()
                    .map(|(max_score, reason)| {
                        object([
                            ("max_score", Value::from(*max_score)),
                            ("reason", Value::from(*reason)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("warnings", str_list(&dedupe(horizon.warnings))),
        ("missing_evidence", str_list(&missing)),
    ])
}

/// `_number(value)`: a finite number, or a numeric text (`,` separators allowed); never a `bool`.
fn number(value: Option<&Value>) -> Option<f64> {
    let parsed = match value {
        Some(Value::String(s)) => {
            let normalized = py_strip(s).replace(',', "");
            if normalized.is_empty() {
                return None;
            }
            py_float(&normalized)?
        }
        Some(Value::Number(_)) => PyNum::of(value)?.f(),
        _ => return None,
    };
    parsed.is_finite().then_some(parsed)
}

/// `_positive_number(value)`.
fn positive_number(value: Option<&Value>) -> Option<f64> {
    number(value).filter(|x| *x > 0.0)
}

/// `_latest_periods(analysis, period_type)`: newest first by (fiscal year, quarter or 0, period).
fn latest_periods<'a>(analysis: &'a Value, period_type: &str) -> Vec<&'a Value> {
    let mut rows: Vec<&Value> = items(analysis, "financial_periods")
        .iter()
        .filter(|row| text(row, "period_type") == Some(period_type))
        .collect();
    rows.sort_by(|a, b| period_key(b).cmp(&period_key(a)));
    rows
}

fn period_key(row: &Value) -> (i64, i64, &str) {
    (
        row.get("fiscal_year").and_then(Value::as_i64).unwrap_or(0),
        row.get("fiscal_quarter")
            .and_then(Value::as_i64)
            .unwrap_or(0),
        text(row, "period").unwrap_or_default(),
    )
}

/// `_price_receipt(analysis, None)`: the analysis snapshot, marked stale.
fn price_receipt(analysis: &Value) -> Map<String, Value> {
    let mut receipt = Map::new();
    let Some(snapshot) = field(analysis, "market_snapshot") else {
        return receipt;
    };
    receipt.insert("value".into(), raw(snapshot, "price"));
    receipt.insert("as_of".into(), raw(snapshot, "price_as_of"));
    receipt.insert(
        "source".into(),
        or_default(
            snapshot.get("price_source"),
            "company_analysis.market_snapshot",
        ),
    );
    receipt.insert("session".into(), raw(snapshot, "price_session"));
    receipt.insert("expected_session".into(), raw(snapshot, "expected_session"));
    receipt.insert(
        "status".into(),
        or_default(snapshot.get("price_status"), "ANALYSIS_SNAPSHOT"),
    );
    receipt.insert("stale".into(), Value::Bool(true));
    receipt
}

/// `_session_gap(analysis, receipt)`: the receipt price against the regular close (else the
/// snapshot price), in percent to two decimals.
fn session_gap(analysis: &Value, receipt: &Map<String, Value>) -> Option<f64> {
    let current = positive_number(receipt.get("value"))?;
    let snapshot = field(analysis, "market_snapshot")?;
    let reference = match positive_number(receipt.get("regular_close")) {
        Some(close) => close,
        None if truthy(snapshot.get("regular_close")) => num(snapshot, "regular_close")?.f(),
        None => num(snapshot, "price")?.f(),
    };
    if reference <= 0.0 {
        return None;
    }
    Some(py_round((current / reference - 1.0) * 100.0, 2))
}

/// `_filing_risk(analysis)`: the deterministic gate, the strongest confirmed adverse rank (1 when
/// only resolved facts exist), and up to eight rank ≥ 3 evidence lines.
fn filing_risk(analysis: &Value, disclosures: &[Value]) -> (Value, Option<i64>, Vec<String>) {
    let gate =
        deterministic_filing_gate(disclosures, text(analysis, "pit_cutoff"), GATE_MAX_AGE_DAYS);
    let mut strongest: Option<i64> = None;
    let mut evidence: Vec<String> = Vec::new();
    for disclosure in disclosures {
        for finding in items(disclosure, "findings") {
            let assessment = filing_finding_assessment(finding);
            let rank = assessment.risk_rank();
            if rank != 0 && strongest.is_none_or(|top| rank > top) {
                strongest = Some(rank);
            } else if strongest.is_none() && assessment.confirmation_status == "RESOLVED" {
                strongest = Some(1);
            }
            if rank >= 3 {
                evidence.push(format!(
                    "risk_rank={rank}:{}:{}",
                    py_str(finding.get("category")),
                    py_str(finding.get("finding_id"))
                ));
            }
        }
    }
    evidence.truncate(8);
    (gate, strongest, evidence)
}

/// `FilingDigest.to_dict()`.
fn digest_to_dict(digest: &Value) -> Value {
    let mut map = Map::new();
    map.insert("summary".into(), raw(digest, "summary"));
    map.insert(
        "keywords".into(),
        Value::Array(items(digest, "keywords").to_vec()),
    );
    for key in [
        "model",
        "prompt_revision",
        "source_doc_fingerprint",
        "created_at",
    ] {
        map.insert(key.into(), raw(digest, key));
    }
    let cited = items(digest, "cited_finding_ids");
    if !cited.is_empty() {
        map.insert("cited_finding_ids".into(), Value::Array(cited.to_vec()));
    }
    Value::Object(map)
}

/// `_filing_surface(analysis)`: each filing's findings with the producer's assessment next to the
/// original, the adverse risk level, and the stored digest only while it is current.
fn filing_surface(analysis: &Value, disclosures: &[Value]) -> Value {
    let mut surface_items: Vec<Value> = Vec::new();
    for disclosure in disclosures {
        let found = items(disclosure, "findings");
        let mut findings: Vec<Value> = Vec::new();
        // `max(ranked, default=(0, None), key=rank)`: the first finding of the highest rank.
        let mut adverse: Option<(i64, Value)> = None;
        for finding in found {
            let assessment = filing_finding_assessment(finding);
            let mut row = finding_to_dict(finding);
            row.insert("original_category".into(), raw(finding, "category"));
            row.extend(assessment.to_json());
            let rank = assessment.risk_rank();
            if adverse.as_ref().is_none_or(|(top, _)| rank > *top) {
                adverse = Some((rank, row.get("risk_level").cloned().unwrap_or(Value::Null)));
            }
            findings.push(Value::Object(row));
        }
        let (adverse_rank, adverse_level) = adverse.unwrap_or((0, Value::Null));
        let block_reasons = items(disclosure, "deterministic_block_reasons");
        let risk_level = if adverse_rank != 0 {
            adverse_level
        } else if !block_reasons.is_empty() {
            raw(disclosure, "risk_level")
        } else {
            Value::Null
        };
        let digest = field(disclosure, "llm_digest");
        let ids: Vec<&str> = found
            .iter()
            .filter_map(|finding| text(finding, "finding_id"))
            .collect();
        let current = digest.is_some_and(|digest| {
            text(digest, "prompt_revision") == Some(FILING_DIGEST_PROMPT_REVISION)
                && items(digest, "cited_finding_ids")
                    .iter()
                    .all(|id| id.as_str().is_some_and(|id| ids.contains(&id)))
        });
        let summary_status = if current {
            "CURRENT"
        } else if digest.is_some() {
            "STALE_FACTS_OR_POLICY"
        } else {
            "NOT_GENERATED"
        };
        surface_items.push(object([
            ("receipt_no", raw(disclosure, "receipt_no")),
            ("source_revision", raw(disclosure, "source_revision")),
            ("findings", Value::Array(findings)),
            ("risk_level", risk_level),
            ("original_risk_level", raw(disclosure, "risk_level")),
            (
                "deterministic_block_reasons",
                Value::Array(block_reasons.to_vec()),
            ),
            ("summary_status", Value::from(summary_status)),
            (
                "summary",
                match digest {
                    Some(digest) if current => digest_to_dict(digest),
                    _ => Value::Null,
                },
            ),
        ]));
    }
    object([
        ("schema_version", Value::from("filing_surface.v1")),
        (
            "assessment_revision",
            Value::from(FILING_EXTRACTION_REVISION),
        ),
        (
            "digest_prompt_revision",
            Value::from(FILING_DIGEST_PROMPT_REVISION),
        ),
        ("analysis_id", raw(analysis, "analysis_id")),
        ("items", Value::Array(surface_items)),
    ])
}

/// `85 / 60 / 25` of an RSI(14): inside 45–68, inside 30–75, else.
fn rsi_score(rsi: f64) -> f64 {
    if (45.0..=68.0).contains(&rsi) {
        85.0
    } else if (30.0..=75.0).contains(&rsi) {
        60.0
    } else {
        25.0
    }
}

/// Mean of the parts (`sum(parts) / len(parts)`), `None` when there is none.
fn mean(parts: &[f64]) -> Option<f64> {
    (!parts.is_empty()).then(|| py_sum(parts) / parts.len() as f64)
}

/// `missing` when nothing was observed.
fn missing_if_empty(parts: &[f64], missing: &str) -> Vec<String> {
    if parts.is_empty() {
        vec![missing.to_string()]
    } else {
        Vec::new()
    }
}

/// `_trend_axis(analysis, decision_price)`: price above the moving averages, +5 when they stack.
fn trend_axis(analysis: &Value, decision_price: Option<f64>) -> Axis {
    let Some(tech) = field(analysis, "technicals") else {
        return axis(None, 0.30, Vec::new(), vec!["technicals".into()]);
    };
    let price = match decision_price {
        Some(price) if price > 0.0 => price,
        _ => num(tech, "price").map_or(f64::NAN, PyNum::f),
    };
    let moving: Vec<(&str, Option<PyNum>)> = ["sma5", "sma20", "sma60", "sma120", "sma240"]
        .into_iter()
        .map(|name| (name, num(tech, name)))
        .collect();
    let observed: Vec<f64> = moving
        .iter()
        .filter_map(|(_, value)| value.map(PyNum::f))
        .collect();
    let bar_count = format!("bar_count={}", py_str(tech.get("bar_count")));
    if observed.len() < 2 {
        return axis(
            None,
            0.30,
            vec![bar_count],
            vec!["at_least_two_moving_averages".into()],
        );
    }
    let above = observed.iter().filter(|value| price >= **value).count();
    let mut score = 20.0 + 75.0 * above as f64 / observed.len() as f64;
    if observed.len() >= 3 && observed.windows(2).all(|pair| pair[0] >= pair[1]) {
        score += 5.0;
    }
    axis(
        Some(score),
        0.30,
        vec![
            format!("decision_price={}", format_g(price)),
            format!("above_moving_averages={above}/{}", observed.len()),
            bar_count,
        ],
        moving
            .iter()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| (*name).to_string())
            .collect(),
    )
}

/// `_intraday_axes`' output.
struct Intraday {
    axes: Axes,
    gates: Vec<String>,
    caps: Vec<Cap>,
    warnings: Vec<String>,
}

/// `_intraday_axes(analysis, None, receipt, filing_rank)` — the candidate block is empty.
fn intraday_axes(
    analysis: &Value,
    receipt: &Map<String, Value>,
    filing_rank: Option<i64>,
) -> Intraday {
    let price = positive_number(receipt.get("value"));
    let stale = receipt.get("stale") != Some(&Value::Bool(false));
    let session = if truthy(receipt.get("session")) {
        py_str(receipt.get("session"))
    } else {
        "UNKNOWN".to_string()
    };
    let expected = if truthy(receipt.get("expected_session")) {
        py_str(receipt.get("expected_session"))
    } else {
        String::new()
    };
    let price_ok = price.is_some() && !stale;
    let price_score = if price_ok && (expected.is_empty() || session == expected) {
        Some(95.0)
    } else if price_ok {
        Some(75.0)
    } else {
        None
    };
    let price_axis = axis(
        price_score,
        0.25,
        vec![
            price.map_or_else(String::new, |p| format!("price={}", format_g(p))),
            format!("session={session}"),
            if expected.is_empty() {
                String::new()
            } else {
                format!("expected_session={expected}")
            },
            if truthy(receipt.get("source")) {
                format!("source={}", py_str(receipt.get("source")))
            } else {
                String::new()
            },
        ],
        if price_ok {
            Vec::new()
        } else {
            vec!["fresh_session_aware_price".into()]
        },
    );

    // No candidate context: neither a trade value nor a volume.
    let liquidity = axis(
        None,
        0.30,
        Vec::new(),
        vec!["intraday_trade_value_or_volume".into()],
    );

    let tech = field(analysis, "technicals");
    let timing = match (tech, price) {
        (Some(tech), Some(price)) => {
            let mut components: Vec<f64> = Vec::new();
            let mut evidence: Vec<String> = Vec::new();
            if let Some(sma5) = num(tech, "sma5").map(PyNum::f) {
                components.push(if price >= sma5 { 80.0 } else { 35.0 });
                evidence.push(format!(
                    "price_vs_sma5_pct={}",
                    py_fixed((price / sma5 - 1.0) * 100.0, 2)
                ));
            }
            if let Some(sma20) = num(tech, "sma20").map(PyNum::f) {
                components.push(if price >= sma20 { 75.0 } else { 35.0 });
                evidence.push(format!(
                    "price_vs_sma20_pct={}",
                    py_fixed((price / sma20 - 1.0) * 100.0, 2)
                ));
            }
            if let Some(rsi) = num(tech, "rsi14").map(PyNum::f) {
                components.push(rsi_score(rsi));
                evidence.push(format!("rsi14={}", format_g(rsi)));
            }
            let missing = missing_if_empty(&components, "sma5_sma20_or_rsi14");
            axis(mean(&components), 0.25, evidence, missing)
        }
        _ => axis(
            None,
            0.25,
            Vec::new(),
            vec!["technicals_and_fresh_price".into()],
        ),
    };

    let risk_score = filing_rank.map(|rank| {
        if rank <= 1 {
            75.0
        } else if rank == 2 {
            55.0
        } else {
            30.0
        }
    });
    let news = items(analysis, "news");
    let (event_score, event_evidence) =
        if !news.is_empty() || !items(analysis, "disclosures").is_empty() {
            (
                risk_score,
                vec![
                    format!("filing_risk_rank={}", opt_int_str(filing_rank)),
                    format!("news_count={}", news.len()),
                ],
            )
        } else {
            (None, Vec::new())
        };
    let mut event_missing: Vec<String> = Vec::new();
    if event_score.is_none() {
        event_missing.push("candidate_catalyst_or_filing_evidence".into());
    }
    if filing_rank.is_none() {
        event_missing.push("filing_risk_assessment".into());
    }
    let event_risk = axis(event_score, 0.20, event_evidence, event_missing);

    let mut gates: Vec<String> = Vec::new();
    let mut caps: Vec<Cap> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    if !price_ok {
        gates.push("FRESH_SESSION_PRICE_REQUIRED".into());
    }
    gates.push("INTRADAY_LIQUIDITY_EVIDENCE_REQUIRED".into());
    if timing.score.is_none() {
        gates.push("INTRADAY_TIMING_EVIDENCE_REQUIRED".into());
    }
    if let (Some(tech), Some(price)) = (tech, price)
        && let Some(atr) = num(tech, "atr14")
    {
        let atr_pct = atr.f() / price * 100.0;
        warnings.push(format!("atr14_pct={}", py_fixed(atr_pct, 2)));
        if atr_pct >= 12.0 {
            caps.push(cap(59.9, "EXTREME_ATR_RELATIVE_TO_PRICE"));
        }
    }
    Intraday {
        axes: vec![
            ("price_integrity", price_axis),
            ("liquidity", liquidity),
            ("timing", timing),
            ("event_and_filing_risk", event_risk),
        ],
        gates,
        caps,
        warnings,
    }
}

/// `_swing_axes(analysis, None, decision_price, filing_rank)`.
fn swing_axes(analysis: &Value, decision_price: Option<f64>, filing_rank: Option<i64>) -> Axes {
    let trend = trend_axis(analysis, decision_price);
    let momentum = match field(analysis, "technicals") {
        None => axis(None, 0.20, Vec::new(), vec!["technicals".into()]),
        Some(tech) => {
            let mut components: Vec<f64> = Vec::new();
            let mut evidence: Vec<String> = Vec::new();
            if let Some(rsi) = num(tech, "rsi14").map(PyNum::f) {
                components.push(rsi_score(rsi));
                evidence.push(format!("rsi14={}", format_g(rsi)));
            }
            if let Some(vol) = num(tech, "realized_vol_annual_pct").map(PyNum::f) {
                components.push(if vol <= 35.0 {
                    85.0
                } else if vol <= 60.0 {
                    65.0
                } else {
                    30.0
                });
                evidence.push(format!("realized_vol_annual_pct={}", format_g(vol)));
            }
            if let (Some(price), Some(high), Some(low)) =
                (decision_price, num(tech, "high_252"), num(tech, "low_252"))
            {
                let span = high.minus(low);
                if span.f() > 0.0 {
                    let position = (price - low.f()) / span.f();
                    components.push(if (0.45..=0.90).contains(&position) {
                        80.0
                    } else if (0.20..=1.0).contains(&position) {
                        55.0
                    } else {
                        30.0
                    });
                    evidence.push(format!("position_in_252d_range={}", py_fixed(position, 3)));
                }
            }
            let missing = missing_if_empty(&components, "rsi_volatility_or_252d_range");
            axis(mean(&components), 0.20, evidence, missing)
        }
    };

    let mut flow_parts: Vec<f64> = Vec::new();
    let mut flow_evidence: Vec<String> = Vec::new();
    let mut flow_missing: Vec<String> = Vec::new();
    let flow = field(analysis, "investor_flow");
    let rows: &[Value] = match flow {
        Some(flow) => items(flow, "rows"),
        None => &[],
    };
    if let Some(flow) = flow.filter(|_| !rows.is_empty()) {
        let flow_as_of = utc_micros(flow.get("as_of"));
        let analysis_cutoff = utc_micros(analysis.get("pit_cutoff"));
        let local_day = flow_as_of
            .and_then(seoul_date)
            .map(|day| day.format("%Y-%m-%d").to_string());
        let market = field(analysis, "identity").and_then(|identity| text(identity, "market"));
        let settled = market == Some("KR")
            && local_day.is_some()
            && matches!((flow_as_of, analysis_cutoff), (Some(at), Some(cutoff)) if at <= cutoff);
        let mut visible: Vec<&Value> = rows
            .iter()
            .filter(|row| {
                settled
                    && local_day
                        .as_deref()
                        .is_some_and(|day| text(row, "date").unwrap_or_default() < day)
            })
            .collect();
        visible.sort_by(|a, b| text(b, "date").cmp(&text(a, "date")));
        let recent: Vec<&Value> = visible.into_iter().take(5).collect();
        // Partial actors/dates are missing evidence, never a fabricated zero net purchase.
        let quantities: Vec<PyNum> = recent
            .iter()
            .filter_map(|row| {
                Some(num(row, "foreign_net_qty")?.plus(num(row, "institution_net_qty")?))
            })
            .collect();
        if recent.len() == 5 && quantities.len() == 5 {
            let total = py_builtin_sum(&quantities);
            let sign = total.f();
            flow_parts.push(if sign > 0.0 {
                80.0
            } else if sign < 0.0 {
                35.0
            } else {
                50.0
            });
            flow_evidence.extend([
                format!(
                    "recent5_observations_foreign_plus_institution_net_qty={}",
                    format_g(total.f())
                ),
                format!(
                    "flow_source_revision={}",
                    py_str(flow.get("source_revision"))
                ),
                format!("flow_as_of={}", py_str(flow.get("as_of"))),
                format!(
                    "flow_window={}/{}",
                    py_str(recent[4].get("date")),
                    py_str(recent[0].get("date"))
                ),
                "flow_qty_unit=SHARES".to_string(),
                "flow_projection_revision=analysis_settled_flow.v1".to_string(),
            ]);
            flow_missing.push("trading_session_coverage_not_verified".into());
        } else {
            flow_missing.push("five_complete_foreign_and_institution_observations".into());
        }
    } else {
        flow_missing.push("investor_flow".into());
    }
    // No context: no sector relative strength.
    flow_missing.push("sector_relative_strength".into());
    let participation = axis(mean(&flow_parts), 0.20, flow_evidence, flow_missing);

    let annual = latest_periods(analysis, "ANNUAL");
    let mut fundamental_parts: Vec<f64> = Vec::new();
    let mut fundamental_evidence: Vec<String> = Vec::new();
    if let Some(latest) = annual.first() {
        if let Some(value) = num(latest, "revenue_yoy_pct").map(PyNum::f) {
            fundamental_parts.push(clamp(10.0, 95.0, 50.0 + value));
            fundamental_evidence.push(format!("annual_revenue_yoy_pct={}", format_g(value)));
        }
        if let Some(value) = num(latest, "operating_profit_yoy_pct").map(PyNum::f) {
            fundamental_parts.push(clamp(10.0, 95.0, 50.0 + value / 2.0));
            fundamental_evidence.push(format!(
                "annual_operating_profit_yoy_pct={}",
                format_g(value)
            ));
        }
    }
    let fundamental_missing = missing_if_empty(&fundamental_parts, "annual_growth_rates");
    let fundamentals = axis(
        mean(&fundamental_parts),
        0.15,
        fundamental_evidence,
        fundamental_missing,
    );
    let risk = axis(
        filing_rank.map(|rank| {
            if rank <= 1 {
                90.0
            } else if rank == 2 {
                65.0
            } else {
                25.0
            }
        }),
        0.15,
        vec![format!("filing_risk_rank={}", opt_int_str(filing_rank))],
        if filing_rank.is_some() {
            Vec::new()
        } else {
            vec!["filing_risk_assessment".into()]
        },
    );
    vec![
        ("trend_structure", trend),
        ("momentum_and_volatility", momentum),
        ("participation_and_relative_strength", participation),
        ("fundamental_catalyst", fundamentals),
        ("filing_risk_resilience", risk),
    ]
}

/// The governance rows of axis `name` filed 0–730 days before the cutoff's UTC date
/// (`_long_term_axes.recent`).
fn recent_rows<'a>(
    governance: Option<&'a Value>,
    name: &str,
    cutoff_day: Option<NaiveDate>,
) -> Vec<&'a Value> {
    let (Some(governance), Some(cutoff)) = (governance, cutoff_day) else {
        return Vec::new();
    };
    items(governance, name)
        .iter()
        .filter(|row| {
            text(row, "filed_date")
                .and_then(iso_date)
                .is_some_and(|filed| {
                    (0..=730).contains(&cutoff.signed_duration_since(filed).num_days())
                })
        })
        .collect()
}

/// `_long_term_axes(analysis, filing_rank)`: the axes and the long-term caps.
fn long_term_axes(analysis: &Value, filing_rank: Option<i64>) -> (Axes, Vec<Cap>) {
    let annual = latest_periods(analysis, "ANNUAL");
    let latest = annual.first().copied();

    let mut quality_parts: Vec<f64> = Vec::new();
    let mut quality_evidence: Vec<String> = Vec::new();
    let mut quality_missing: Vec<String> = Vec::new();
    if let Some(piotroski) = field(analysis, "piotroski") {
        let coverage = num(piotroski, "coverage").map_or(0.0, PyNum::f);
        if coverage >= 6.0 {
            // Coverage is not the denominator: 1/1 is a lower bound, not a perfect F-Score.
            quality_parts.push(num(piotroski, "f_score").map_or(0.0, PyNum::f) / 9.0 * 100.0);
            quality_evidence.push(format!(
                "piotroski={}/{}",
                py_str(piotroski.get("f_score")),
                py_str(piotroski.get("coverage"))
            ));
            if coverage < 9.0 {
                quality_missing.push("piotroski_unobserved_components".into());
            }
        } else {
            quality_missing.push("piotroski_coverage_below_6_of_9".into());
        }
    }
    if let Some(latest) = latest {
        if let Some(fcf) = num(latest, "free_cash_flow").map(PyNum::f) {
            quality_parts.push(if fcf > 0.0 { 85.0 } else { 20.0 });
            quality_evidence.push(format!("free_cash_flow={}", format_g(fcf)));
        }
        if let Some(roa) = num(latest, "roa_pct").map(PyNum::f) {
            quality_parts.push(clamp(10.0, 95.0, 50.0 + roa * 5.0));
            quality_evidence.push(format!("roa_pct={}", format_g(roa)));
        }
        if let (Some(ocf), Some(net_income)) = (
            num(latest, "operating_cash_flow"),
            num(latest, "net_income"),
        ) && net_income.f() != 0.0
        {
            let conversion = ocf.over(net_income.abs());
            quality_parts.push(if conversion >= 1.0 {
                90.0
            } else if conversion >= 0.6 {
                65.0
            } else {
                25.0
            });
            quality_evidence.push(format!("ocf_to_abs_net_income={}", py_fixed(conversion, 3)));
        }
    }
    if quality_parts.is_empty() {
        quality_missing.push("piotroski_fcf_roa_or_cash_conversion".into());
    }
    let quality = axis(
        mean(&quality_parts),
        0.25,
        quality_evidence,
        quality_missing,
    );

    let mut growth_parts: Vec<f64> = Vec::new();
    let mut growth_evidence: Vec<String> = Vec::new();
    if let Some(latest) = latest {
        for name in [
            "revenue_yoy_pct",
            "operating_profit_yoy_pct",
            "net_income_yoy_pct",
        ] {
            if let Some(value) = num(latest, name).map(PyNum::f) {
                growth_parts.push(clamp(5.0, 95.0, 50.0 + value / 2.0));
                growth_evidence.push(format!("{name}={}", format_g(value)));
            }
        }
    }
    let revenue_rows: Vec<&Value> = match latest {
        None => Vec::new(),
        Some(latest) => annual
            .iter()
            .take(5)
            .copied()
            .filter(|row| {
                raw(row, "statement_scope") == raw(latest, "statement_scope")
                    && raw(row, "currency") == raw(latest, "currency")
                    && num(row, "unit") == num(latest, "unit")
            })
            .filter(|row| num(row, "revenue").is_some_and(|revenue| revenue.f() > 0.0))
            .collect(),
    };
    if revenue_rows.len() >= 3 {
        let newest = revenue_rows[0];
        let oldest = revenue_rows[revenue_rows.len() - 1];
        let years = newest
            .get("fiscal_year")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            - oldest
                .get("fiscal_year")
                .and_then(Value::as_i64)
                .unwrap_or(0);
        if let (true, Some(new_revenue), Some(old_revenue)) =
            (years > 0, num(newest, "revenue"), num(oldest, "revenue"))
        {
            // libm `pow` (Python `float ** float` and Rust `powf` both call the CRT's).
            let cagr = (new_revenue.over(old_revenue).powf(1.0 / years as f64) - 1.0) * 100.0;
            let ordered: Vec<f64> = revenue_rows
                .iter()
                .rev()
                .filter_map(|row| num(row, "revenue").map(PyNum::f))
                .collect();
            let positive_steps = ordered.windows(2).filter(|pair| pair[1] >= pair[0]).count();
            let steps = ordered.len() - 1;
            let consistency = positive_steps as f64 / steps.max(1) as f64;
            growth_parts.push(clamp(5.0, 95.0, 50.0 + cagr * 1.5));
            growth_parts.push(25.0 + 70.0 * consistency);
            growth_evidence.extend([
                format!("annual_revenue_cagr_pct={}", py_fixed(cagr, 2)),
                format!("nondeclining_revenue_years={positive_steps}/{steps}"),
            ]);
        }
    }
    let growth_missing = missing_if_empty(&growth_parts, "annual_growth_rates");
    let growth = axis(mean(&growth_parts), 0.20, growth_evidence, growth_missing);

    let mut balance_parts: Vec<f64> = Vec::new();
    let mut balance_evidence: Vec<String> = Vec::new();
    let identity = field(analysis, "identity");
    let sector_key = filing_sector_key(
        identity.and_then(|identity| text(identity, "sector")),
        identity.and_then(|identity| text(identity, "industry")),
    );
    if let Some(latest) = latest {
        if sector_key == "FINANCE" {
            if let (Some(assets), Some(equity)) =
                (num(latest, "total_assets"), num(latest, "total_equity"))
                && assets.f() != 0.0
            {
                let equity_assets = equity.over(assets) * 100.0;
                balance_parts.push(if equity_assets >= 10.0 {
                    85.0
                } else if equity_assets >= 7.0 {
                    65.0
                } else {
                    30.0
                });
                balance_evidence.push(format!(
                    "financial_equity_to_assets_pct={}",
                    py_fixed(equity_assets, 2)
                ));
            }
        } else {
            if let Some(debt) = num(latest, "debt_ratio_pct").map(PyNum::f) {
                balance_parts.push(if debt <= 80.0 {
                    90.0
                } else if debt <= 150.0 {
                    70.0
                } else {
                    35.0
                });
                balance_evidence.push(format!("debt_ratio_pct={}", format_g(debt)));
            }
            if let Some(current) = num(latest, "current_ratio_pct").map(PyNum::f) {
                balance_parts.push(if current >= 150.0 {
                    90.0
                } else if current >= 100.0 {
                    70.0
                } else {
                    30.0
                });
                balance_evidence.push(format!("current_ratio_pct={}", format_g(current)));
            }
            if let Some(net_debt) = num(latest, "net_debt").map(PyNum::f) {
                balance_parts.push(if net_debt <= 0.0 { 85.0 } else { 55.0 });
                balance_evidence.push(format!("net_debt={}", format_g(net_debt)));
            }
        }
    }
    let balance_missing = missing_if_empty(&balance_parts, "debt_current_ratio_or_net_debt");
    let balance = axis(
        mean(&balance_parts),
        0.20,
        balance_evidence,
        balance_missing,
    );

    let mut valuation_parts: Vec<f64> = Vec::new();
    let mut valuation_evidence: Vec<String> = Vec::new();
    if let Some(valuation) = field(analysis, "valuation") {
        if let Some(per) = num(valuation, "per").map(PyNum::f) {
            valuation_parts.push(if per <= 0.0 {
                10.0
            } else if per <= 12.0 {
                90.0
            } else if per <= 20.0 {
                75.0
            } else if per <= 35.0 {
                50.0
            } else {
                25.0
            });
            valuation_evidence.push(format!("per={}", format_g(per)));
        }
        if let Some(pbr) = num(valuation, "pbr").map(PyNum::f) {
            valuation_parts.push(if pbr <= 0.0 {
                10.0
            } else if pbr <= 1.2 {
                90.0
            } else if pbr <= 2.5 {
                75.0
            } else if pbr <= 5.0 {
                45.0
            } else {
                25.0
            });
            valuation_evidence.push(format!("pbr={}", format_g(pbr)));
        }
    }
    let valuation_missing = missing_if_empty(&valuation_parts, "positive_per_or_pbr");
    let valuation = axis(
        mean(&valuation_parts),
        0.15,
        valuation_evidence,
        valuation_missing,
    );

    let governance = field(analysis, "governance");
    let cutoff_day = utc_micros(analysis.get("pit_cutoff")).and_then(utc_date);
    let dilution = recent_rows(governance, "dilution_events", cutoff_day);
    let dilution_proxies = recent_rows(governance, "dilution_proxies", cutoff_day);
    let repurchases = recent_rows(governance, "repurchase_periods", cutoff_day);
    let material_dilution = dilution.iter().any(|row| {
        let share = if truthy(row.get("shares_vs_total_pct")) {
            num(row, "shares_vs_total_pct").map_or(0.0, PyNum::f)
        } else {
            0.0
        };
        truthy(row.get("refix")) || share >= 5.0
    }) || dilution_proxies
        .iter()
        .any(|row| num(row, "dilution_pct").is_some_and(|pct| pct.f() >= 5.0));
    let dilution_present = !dilution.is_empty() || !dilution_proxies.is_empty();
    let capital_score = governance.map(|_| {
        if material_dilution {
            20.0
        } else if dilution_present {
            40.0
        } else if !repurchases.is_empty() {
            85.0
        } else {
            60.0
        }
    });
    let capital = axis(
        capital_score,
        0.10,
        if governance.is_some() {
            vec![
                format!("recent_dilution_events={}", dilution.len()),
                format!("recent_dilution_proxies={}", dilution_proxies.len()),
                format!("recent_repurchase_periods={}", repurchases.len()),
            ]
        } else {
            Vec::new()
        },
        if governance.is_some() {
            Vec::new()
        } else {
            vec!["governance_and_capital_events".into()]
        },
    );

    let business_facts = items(analysis, "business_facts");
    let (business_score, business_evidence) = if !business_facts.is_empty() || filing_rank.is_some()
    {
        (
            Some(match filing_rank {
                Some(rank) if rank > 2 => 20.0,
                Some(2) => 45.0,
                _ => 65.0,
            }),
            vec![
                format!("business_facts={}", business_facts.len()),
                format!("disclosures={}", items(analysis, "disclosures").len()),
                format!("filing_risk_rank={}", opt_int_str(filing_rank)),
            ],
        )
    } else {
        (None, Vec::new())
    };
    let business = axis(
        business_score,
        0.10,
        business_evidence,
        if business_score.is_some() {
            Vec::new()
        } else {
            vec!["business_or_filing_evidence".into()]
        },
    );
    let mut caps: Vec<Cap> = Vec::new();
    if material_dilution {
        caps.push(cap(59.9, "RECENT_MATERIAL_DILUTION_OR_REFIX"));
    } else if dilution_present {
        caps.push(cap(79.9, "RECENT_DILUTION_REQUIRES_CAPITAL_RAISE_REVIEW"));
    }
    if filing_rank.is_some_and(|rank| rank >= 4) {
        caps.push(cap(59.9, "CRITICAL_EXTRACTIVE_FILING_FINDING"));
    }
    (
        vec![
            ("financial_quality", quality),
            ("growth_durability", growth),
            ("balance_sheet", balance),
            ("valuation", valuation),
            ("capital_allocation", capital),
            ("business_and_filing_evidence", business),
        ],
        caps,
    )
}

/// `DailyAnalysisBasis.to_dict()` of a stored basis (`from_dict` defaults filled in) — also what
/// its `revision` hashes ([`super::contract`]).
pub(super) fn daily_basis_dict(basis: &Value) -> Value {
    let mut map = Map::new();
    map.insert(
        "schema_version".into(),
        basis
            .get("schema_version")
            .cloned()
            .unwrap_or_else(|| Value::from("daily_analysis_basis.v1")),
    );
    for key in [
        "market",
        "cutoff",
        "source_bar_revision",
        "completed_bar_revision",
        "calendar_revision",
        "calendar_source",
        "completed_through",
        "completed_at",
        "included_count",
    ] {
        map.insert(key.into(), raw(basis, key));
    }
    map.insert(
        "exclusions".into(),
        Value::Array(
            items(basis, "exclusions")
                .iter()
                .map(|row| object([("date", raw(row, "date")), ("reason", raw(row, "reason"))]))
                .collect(),
        ),
    );
    map.insert("status".into(), raw(basis, "status"));
    map.insert("blank_reason".into(), raw(basis, "blank_reason"));
    Value::Object(map)
}

/// `AnalysisReprocessingReceipt.to_dict()`: its fields that are not `None`.
fn reprocessing_dict(receipt: &Value) -> Value {
    let mut map = Map::new();
    for key in [
        "parent_analysis_id",
        "reprocessed_at",
        "policy_revision",
        "basis_revision",
        "benchmark_status",
        "interpretation",
        "schema_version",
        "parent_document_sha256",
        "corrected_section",
    ] {
        if let Some(value) = field(receipt, key) {
            map.insert(key.into(), value.clone());
        }
    }
    Value::Object(map)
}

/// `build_horizon_decision_scores(analysis, decision_cutoff=decision_cutoff)` (no context).
///
/// A decision cutoff that does not parse as an aware instant, or that precedes the analysis's
/// `pit_cutoff`, blocks all three horizons (`FUTURE_DATA_BLOCKED`); `None` checks nothing.
///
/// # Errors
///
/// A document without a `pit_cutoff` text.
pub fn build_horizon_decision_scores(
    analysis: &Value,
    decision_cutoff: Option<&str>,
) -> Result<Value> {
    let pit_cutoff = text(analysis, "pit_cutoff")
        .ok_or_else(|| invalid("company analysis pit_cutoff must be a string"))?;
    let decision = decision_cutoff.map_or(Value::Null, Value::from);
    if let Some(decision_text) = decision_cutoff {
        let cutoff = utc_micros_text(decision_text);
        let analysis_cutoff = utc_micros_text(pit_cutoff);
        let blocked = match (cutoff, analysis_cutoff) {
            (Some(cutoff), Some(analysis_cutoff)) => analysis_cutoff > cutoff,
            _ => true,
        };
        if blocked {
            let mut scores = Map::new();
            for (horizon, minimum) in [("INTRADAY", 0.75), ("SWING", 0.60), ("LONG_TERM", 0.60)] {
                scores.insert(
                    horizon.into(),
                    object([
                        ("horizon", Value::from(horizon)),
                        ("status", Value::from(STATUS_FUTURE_DATA_BLOCKED)),
                        ("score", Value::Null),
                        ("grade", Value::Null),
                        ("coverage", Value::from(0.0)),
                        ("minimum_coverage", Value::from(minimum)),
                        ("axes", Value::Object(Map::new())),
                        (
                            "hard_gates",
                            Value::Array(vec![Value::from("ANALYSIS_PIT_AFTER_DECISION_CUTOFF")]),
                        ),
                        ("eligibility_gates", Value::Array(Vec::new())),
                        ("caps", Value::Array(Vec::new())),
                        ("warnings", Value::Array(Vec::new())),
                        ("missing_evidence", Value::Array(Vec::new())),
                    ]),
                );
            }
            return Ok(object([
                ("schema_version", Value::from(SCHEMA_VERSION)),
                ("analysis_id", raw(analysis, "analysis_id")),
                ("analysis_revision", raw(analysis, "revision")),
                ("pit_cutoff", raw(analysis, "pit_cutoff")),
                ("decision_cutoff", decision),
                ("scores", Value::Object(scores)),
                (
                    "aggregation_rule",
                    Value::from("NO_CROSS_HORIZON_OVERALL_SCORE"),
                ),
                ("authority", Value::from(AUTHORITY)),
            ]));
        }
    }

    let receipt = price_receipt(analysis);
    let decision_price = number(receipt.get("value"));
    let disclosures = items(analysis, "disclosures");
    let (gate, filing_rank, filing_evidence) = filing_risk(analysis, disclosures);
    let common_gates: Vec<String> = if truthy(gate.get("hard_block")) {
        items(&gate, "reasons")
            .iter()
            .map(|reason| py_str(Some(reason)))
            .collect()
    } else {
        Vec::new()
    };
    let mut intraday = intraday_axes(analysis, &receipt, filing_rank);
    let swing = swing_axes(analysis, decision_price, filing_rank);
    let (long_axes, long_caps) = long_term_axes(analysis, filing_rank);

    let mut swing_caps: Vec<Cap> = Vec::new();
    if let Some(gap) = session_gap(analysis, &receipt) {
        intraday.warnings.push(format!(
            "decision_price_vs_regular_reference_pct={}",
            py_fixed(gap, 2)
        ));
        if gap <= -8.0 {
            intraday
                .caps
                .push(cap(39.9, "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT"));
            swing_caps.push(cap(59.9, "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT"));
        } else if gap <= -4.0 {
            intraday
                .caps
                .push(cap(59.9, "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_4PCT"));
            swing_caps.push(cap(79.9, "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_4PCT"));
        }
    }
    if filing_rank.is_some_and(|rank| rank >= 4) && common_gates.is_empty() {
        intraday
            .caps
            .push(cap(39.9, "CRITICAL_EXTRACTIVE_FILING_FINDING"));
        swing_caps.push(cap(59.9, "CRITICAL_EXTRACTIVE_FILING_FINDING"));
    }

    let mut intraday_warnings = intraday.warnings;
    intraday_warnings.extend(filing_evidence.iter().cloned());
    let mut scores = Map::new();
    scores.insert(
        "INTRADAY".into(),
        finalize(Horizon {
            horizon: "INTRADAY",
            axes: intraday.axes,
            minimum_coverage: 0.75,
            hard_gates: &common_gates,
            eligibility_gates: intraday.gates,
            caps: intraday.caps,
            warnings: intraday_warnings,
        }),
    );
    scores.insert(
        "SWING".into(),
        finalize(Horizon {
            horizon: "SWING",
            axes: swing,
            minimum_coverage: 0.60,
            hard_gates: &common_gates,
            eligibility_gates: Vec::new(),
            caps: swing_caps,
            warnings: filing_evidence.clone(),
        }),
    );
    scores.insert(
        "LONG_TERM".into(),
        finalize(Horizon {
            horizon: "LONG_TERM",
            axes: long_axes,
            minimum_coverage: 0.60,
            hard_gates: &common_gates,
            eligibility_gates: Vec::new(),
            caps: long_caps,
            warnings: filing_evidence,
        }),
    );

    let mut assessments: Vec<Value> = Vec::new();
    for disclosure in disclosures {
        for finding in items(disclosure, "findings") {
            let mut row = Map::new();
            row.insert("receipt_no".into(), raw(disclosure, "receipt_no"));
            row.insert("source_revision".into(), raw(disclosure, "source_revision"));
            row.insert("finding_id".into(), raw(finding, "finding_id"));
            row.insert("source_locator".into(), raw(finding, "source_locator"));
            row.extend(filing_finding_assessment(finding).to_json());
            assessments.push(Value::Object(row));
        }
    }
    let snapshot = field(analysis, "market_snapshot");
    Ok(object([
        ("schema_version", Value::from(SCHEMA_VERSION)),
        ("analysis_id", raw(analysis, "analysis_id")),
        ("analysis_revision", raw(analysis, "revision")),
        ("pit_cutoff", raw(analysis, "pit_cutoff")),
        ("decision_cutoff", decision),
        ("price_receipt", Value::Object(receipt)),
        (
            "daily_basis",
            snapshot
                .and_then(|snapshot| field(snapshot, "daily_basis"))
                .map_or(Value::Null, daily_basis_dict),
        ),
        (
            "analysis_reprocessing",
            field(analysis, "reprocessing").map_or(Value::Null, reprocessing_dict),
        ),
        ("filing_assessments", Value::Array(assessments)),
        (
            "filing_risk_status",
            Value::from(if filing_rank.is_some() {
                "ASSESSED"
            } else {
                "UNKNOWN"
            }),
        ),
        ("filing_surface", filing_surface(analysis, disclosures)),
        ("scores", Value::Object(scores)),
        (
            "aggregation_rule",
            Value::from("NO_CROSS_HORIZON_OVERALL_SCORE"),
        ),
        (
            "cutoffs",
            object([
                ("A", Value::from(">=80")),
                ("B", Value::from("60-79.9")),
                ("C", Value::from("<60")),
            ]),
        ),
        ("authority", Value::from(AUTHORITY)),
    ]))
}
