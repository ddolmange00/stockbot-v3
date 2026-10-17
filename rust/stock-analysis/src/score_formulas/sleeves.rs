//! `stockbot/strategies/ranking/investment_sleeves.py` `classify_investment_sleeves(analysis,
//! decision_cutoff=...)` — three watch-only research lenses (Buffett core, ARK innovation, Burry
//! contrarian) over the point-in-time facts of one analysis, each with its observed signals, counter
//! evidence and the capabilities it still lacks. A list of `InvestmentSleeveAssessment.to_dict()`.

use serde_json::Value;

use super::{PyNum, dedupe, field, items, num, object, raw, str_list, text, utc_micros_text};
use crate::error::{Result, invalid};
use crate::py_compat::py_round;

/// `SLEEVE_BUFFETT_CORE`.
pub const SLEEVE_BUFFETT_CORE: &str = "BUFFETT_CORE";
/// `SLEEVE_ARK_INNOVATION`.
pub const SLEEVE_ARK_INNOVATION: &str = "ARK_INNOVATION";
/// `SLEEVE_BURRY_CONTRARIAN`.
pub const SLEEVE_BURRY_CONTRARIAN: &str = "BURRY_CONTRARIAN";
/// `STATUS_RESEARCH_WATCH`.
pub const STATUS_RESEARCH_WATCH: &str = "RESEARCH_WATCH";
/// `STATUS_NO_MATCH`.
pub const STATUS_NO_MATCH: &str = "NO_MATCH";
/// `STATUS_INSUFFICIENT_DATA`.
pub const STATUS_INSUFFICIENT_DATA: &str = "INSUFFICIENT_DATA";
/// `STATUS_FUTURE_DATA_BLOCKED`.
pub const STATUS_FUTURE_DATA_BLOCKED: &str = "FUTURE_DATA_BLOCKED";

const CAPITAL_RISK: &str = "corporate_action_or_critical_disclosure_risk";

/// `_as_utc(value)`: an aware instant, or the `ValueError` the Python raises.
fn as_utc(value: &str) -> Result<i64> {
    utc_micros_text(value).ok_or_else(|| {
        invalid(format!(
            "investment sleeve cutoff must include timezone: {value}"
        ))
    })
}

/// One `InvestmentSleeveAssessment.to_dict()`.
fn assessment(
    analysis: &Value,
    sleeve: &str,
    status: &str,
    score: Option<f64>,
    observed: &[&str],
    counter: &[&str],
    missing: &[&str],
) -> Value {
    object([
        ("sleeve", Value::from(sleeve)),
        ("status", Value::from(status)),
        ("score", score.map_or(Value::Null, Value::from)),
        ("observed_signals", str_list(observed)),
        ("counter_evidence", str_list(counter)),
        (
            "missing_capabilities",
            str_list(&dedupe(missing.iter().map(|item| (*item).to_string()))),
        ),
        ("source_analysis_revision", raw(analysis, "revision")),
        ("source_pit_cutoff", raw(analysis, "pit_cutoff")),
        ("authority", Value::from("WATCH_ONLY")),
        ("short_capability", Value::Bool(false)),
    ])
}

/// `_score(hits, expected)`: percent of the expected signals, two decimals.
fn score(hits: usize, expected: usize) -> Option<f64> {
    Some(py_round(hits as f64 / expected as f64 * 100.0, 2))
}

/// `_latest_annual(analysis)`: the first annual period of the highest fiscal year.
fn latest_annual(analysis: &Value) -> Option<&Value> {
    let mut best: Option<(&Value, i64)> = None;
    for row in items(analysis, "financial_periods") {
        if text(row, "period_type") != Some("ANNUAL") {
            continue;
        }
        let year = row.get("fiscal_year").and_then(Value::as_i64).unwrap_or(0);
        if best.is_none_or(|(_, top)| year > top) {
            best = Some((row, year));
        }
    }
    best.map(|(row, _)| row)
}

/// The number of a field as a float.
fn value(row: Option<&Value>, key: &str) -> Option<f64> {
    row.and_then(|row| num(row, key)).map(PyNum::f)
}

/// `classify_investment_sleeves(analysis, decision_cutoff=decision_cutoff)`.
///
/// # Errors
///
/// A `pit_cutoff` or decision cutoff that is not an ISO instant with an offset (the Python raises
/// `ValueError`), checked only when a decision cutoff is given.
pub fn classify_investment_sleeves(
    analysis: &Value,
    decision_cutoff: Option<&str>,
) -> Result<Value> {
    let pit_cutoff = text(analysis, "pit_cutoff")
        .ok_or_else(|| invalid("company analysis pit_cutoff must be a string"))?;
    if let Some(decision) = decision_cutoff {
        let analysis_at = as_utc(pit_cutoff)?;
        let decision_at = as_utc(decision)?;
        if analysis_at > decision_at {
            return Ok(Value::Array(
                [
                    SLEEVE_BUFFETT_CORE,
                    SLEEVE_ARK_INNOVATION,
                    SLEEVE_BURRY_CONTRARIAN,
                ]
                .into_iter()
                .map(|sleeve| {
                    assessment(
                        analysis,
                        sleeve,
                        STATUS_FUTURE_DATA_BLOCKED,
                        None,
                        &[],
                        &["analysis_pit_cutoff_after_decision_cutoff"],
                        &[],
                    )
                })
                .collect(),
            ));
        }
    }

    let annual = latest_annual(analysis);
    let valuation = field(analysis, "valuation");
    let technicals = field(analysis, "technicals");
    let piotroski = field(analysis, "piotroski");
    let drawdown =
        field(analysis, "derived_metrics").and_then(|metrics| field(metrics, "drawdown"));
    let dilution = field(analysis, "governance")
        .is_some_and(|governance| !items(governance, "dilution_events").is_empty());
    let severe_disclosure = items(analysis, "disclosures")
        .iter()
        .any(|row| matches!(text(row, "risk_level"), Some("RISK" | "CRITICAL")));
    let capital_risk = dilution || severe_disclosure;
    let counter: &[&str] = if capital_risk { &[CAPITAL_RISK] } else { &[] };
    let piotroski_coverage = value(piotroski, "coverage");
    let piotroski_score = value(piotroski, "f_score");
    let per = value(valuation, "per");
    let pbr = value(valuation, "pbr");

    // Buffett lens: quality, cash conversion, conservative leverage and a non-extreme multiple.
    let mut buffett_hits: Vec<&str> = Vec::new();
    let mut buffett_missing: Vec<&str> = Vec::new();
    match (piotroski_coverage, piotroski_score) {
        (Some(coverage), Some(f_score)) if coverage >= 9.0 => {
            if f_score >= 7.0 {
                buffett_hits.push("piotroski_f_score_gte_7_of_9");
            }
        }
        _ => buffett_missing.push("full_piotroski_coverage"),
    }
    match annual {
        None => buffett_missing.extend(["annual_financials", "free_cash_flow", "return_on_assets"]),
        Some(_) => {
            match value(annual, "free_cash_flow") {
                None => buffett_missing.push("free_cash_flow"),
                Some(fcf) if fcf > 0.0 => buffett_hits.push("positive_free_cash_flow"),
                Some(_) => {}
            }
            match value(annual, "roa_pct") {
                None => buffett_missing.push("return_on_assets"),
                Some(roa) if roa >= 5.0 => buffett_hits.push("roa_gte_5pct"),
                Some(_) => {}
            }
            match value(annual, "debt_ratio_pct") {
                None => buffett_missing.push("debt_ratio"),
                Some(debt) if debt <= 100.0 => buffett_hits.push("debt_ratio_lte_100pct"),
                Some(_) => {}
            }
        }
    }
    match per {
        None => buffett_missing.push("positive_earnings_multiple"),
        Some(per) if per > 0.0 && per <= 25.0 => buffett_hits.push("per_between_0_and_25"),
        Some(_) => {}
    }
    // Not in the analysis today: kept visible instead of inferred from margins or one year.
    buffett_missing.extend(["durable_moat_evidence", "capital_allocation_history"]);
    let buffett_status = if annual.is_none() && piotroski.is_none() {
        STATUS_INSUFFICIENT_DATA
    } else if buffett_hits.len() >= 4 && !capital_risk {
        STATUS_RESEARCH_WATCH
    } else {
        STATUS_NO_MATCH
    };

    // ARK lens: accounting growth plus price confirmation is only an innovation proxy.
    let mut ark_hits: Vec<&str> = Vec::new();
    let mut ark_missing: Vec<&str> = Vec::new();
    match value(annual, "revenue_yoy_pct") {
        None => ark_missing.push("annual_revenue_growth"),
        Some(growth) if growth >= 20.0 => ark_hits.push("revenue_growth_gte_20pct"),
        Some(_) => {}
    }
    match value(technicals, "sma60") {
        None => ark_missing.push("sma60_price_confirmation"),
        Some(sma60) => {
            if value(technicals, "price").is_some_and(|price| price > sma60) {
                ark_hits.push("price_above_sma60");
            }
        }
    }
    match value(annual, "gross_margin_pct") {
        None => ark_missing.push("gross_margin"),
        Some(margin) if margin >= 30.0 => ark_hits.push("gross_margin_gte_30pct"),
        Some(_) => {}
    }
    ark_missing.extend(["rd_intensity", "product_adoption", "tam_and_unit_economics"]);
    let ark_status = if annual.is_none() && technicals.is_none() {
        STATUS_INSUFFICIENT_DATA
    } else if ark_hits.len() >= 2 && !capital_risk {
        STATUS_RESEARCH_WATCH
    } else {
        STATUS_NO_MATCH
    };

    // Burry lens: a real drawdown plus cheap valuation and surviving fundamentals (long only).
    let mut burry_hits: Vec<&str> = Vec::new();
    let mut burry_missing: Vec<&str> = Vec::new();
    match drawdown {
        None => burry_missing.push("lookback_drawdown"),
        Some(_) => {
            if value(drawdown, "drawdown_from_high_pct").is_some_and(|pct| pct <= -25.0) {
                burry_hits.push("drawdown_from_high_lte_minus_25pct");
            }
        }
    }
    if valuation.is_none() || (per.is_none() && pbr.is_none()) {
        burry_missing.push("per_or_pbr");
    } else if per.is_some_and(|per| per > 0.0 && per <= 12.0)
        || pbr.is_some_and(|pbr| pbr > 0.0 && pbr <= 1.5)
    {
        burry_hits.push("per_lte_12_or_pbr_lte_1_5");
    }
    match value(annual, "free_cash_flow") {
        None => burry_missing.push("free_cash_flow"),
        Some(fcf) if fcf > 0.0 => burry_hits.push("positive_free_cash_flow"),
        Some(_) => {}
    }
    match (piotroski_coverage, piotroski_score) {
        (Some(coverage), Some(f_score)) if coverage >= 7.0 => {
            if f_score >= 5.0 {
                burry_hits.push("piotroski_f_score_gte_5");
            }
        }
        _ => burry_missing.push("piotroski_survival_check"),
    }
    let burry_status = if drawdown.is_none() && valuation.is_none() {
        STATUS_INSUFFICIENT_DATA
    } else if burry_hits.len() >= 3 && !capital_risk {
        STATUS_RESEARCH_WATCH
    } else {
        STATUS_NO_MATCH
    };

    Ok(Value::Array(vec![
        assessment(
            analysis,
            SLEEVE_BUFFETT_CORE,
            buffett_status,
            score(buffett_hits.len(), 5),
            &buffett_hits,
            counter,
            &buffett_missing,
        ),
        assessment(
            analysis,
            SLEEVE_ARK_INNOVATION,
            ark_status,
            score(ark_hits.len(), 3),
            &ark_hits,
            counter,
            &ark_missing,
        ),
        assessment(
            analysis,
            SLEEVE_BURRY_CONTRARIAN,
            burry_status,
            score(burry_hits.len(), 4),
            &burry_hits,
            counter,
            &burry_missing,
        ),
    ]))
}
