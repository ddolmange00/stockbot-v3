//! Original inputs of the native valuation calculation, captured in its branch. This is
//! explanatory evidence, never a recommendation or proof of historical availability.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::{Result, invalid};
use crate::staging::{PeriodRow, ReferenceRow};
use crate::time::date_label;

/// Rule identifies the source/denominator and finite/currency guards, not strategy weights.
pub const RULE: &str = "valuation-inputs.v1.native_periods";

/// Metric name, numeric outcome, actual branch trace and exclusion reason.
pub type MetricOutcome<'a> = (&'a str, Option<f64>, Option<Value>, Option<String>);

/// A selected original reference column, including its own clock and restatement identity.
pub fn reference(row: &ReferenceRow, field: &str) -> Value {
    let field_date = match field {
        "listed_shares" => row.shares_as_of,
        "book_equity" => row.equity_as_of,
        _ => None,
    };
    json!({"kind":"REFERENCE_COLUMN", "instrument_id":row.instrument_id, "market":row.market,
        "field":field, "value":row.number(field), "source_id":row.source_id,
        "source_revision":row.source_revision, "lake_revision":row.revision,
        "row_as_of":date_label(row.as_of_date), "currency":row.text("currency"),
        "field_as_of_state":if field_date.is_some() { "SOURCE_REPORTED_REFERENCE_V2" } else { "NOT_PRESERVED_SEPARATELY_BY_REFERENCE_V1" },
        "field_as_of":field_date.map(date_label),
        "shares_basis":if field == "listed_shares" { row.shares_basis.as_deref() } else { None },
        "shares_basis_state":if field == "listed_shares" { Some(if row.shares_basis.is_some() { "SOURCE_REPORTED_REFERENCE_V2" } else { "NOT_PRESERVED_BY_REFERENCE_V1" }) } else { None },
        "available_at_ns":row.available_at_ns,
        "ingested_at_ns":row.ingested_at_ns, "quality":row.quality,
        "availability":"SOURCE_CLOCK_ONLY_NOT_HISTORICAL_SYSTEM_PROOF"})
}

/// A selected original financial column, including the exact field duration when retained.
pub fn period(row: &PeriodRow, field: &str) -> Value {
    let flow = row
        .flow_receipt
        .as_ref()
        .and_then(|r| r.value()["fields"].get(field))
        .map(|f| {
            json!({"basis":f["basis"], "start":f["start"], "end":f["end"],
            "method":f["method"], "reason":f["reason"]})
        });
    json!({"kind":"FINANCIAL_COLUMN", "instrument_id":row.instrument_id, "market":row.market,
        "field":field, "value":row.number(field), "period":row.period, "period_type":row.period_type,
        "fiscal_year":row.fiscal_year, "fiscal_quarter":row.fiscal_quarter,
        "statement_scope":row.statement_scope, "currency":row.currency, "unit":row.unit,
        "source_id":row.source_id, "source_revision":row.source_revision, "lake_revision":row.revision,
        "available_date":row.available_date.map(date_label), "ingested_at_ns":row.ingested_at_ns,
        "quality":row.quality, "flow_period":flow,
        "flow_receipt_sha256":row.flow_receipt.as_ref().map(|r| r.sha256()),
        "availability":"FILING_DATE_NOT_HISTORICAL_SYSTEM_PROOF"})
}

/// The calculation method and original inputs of a metric, before its outcome is attached.
pub fn method(name: &str, inputs: Vec<Value>) -> Value {
    json!({"method":name, "inputs":inputs})
}

/// Seal the actual numeric outcomes with their original branch inputs.
pub fn seal(
    symbol: &str,
    market: &str,
    quote: Value,
    metrics: &[MetricOutcome<'_>],
) -> Result<(String, String)> {
    let mut records = serde_json::Map::new();
    for (name, result, trace, reason) in metrics {
        if result.is_some_and(|v| !v.is_finite()) {
            return Err(invalid(format!("valuation {name} nonfinite outcome")));
        }
        let mut record = trace
            .clone()
            .unwrap_or_else(|| method("NO_USABLE_INPUT", vec![]));
        record["value"] = json!(result);
        record["state"] = json!(if result.is_some() {
            "OBSERVED"
        } else {
            "NOT_READY"
        });
        record["reason"] = json!(reason);
        records.insert((*name).to_string(), record);
    }
    let source = serde_json::to_string(
        &json!({"schema":"valuation_input_receipt.v1", "rule_version":RULE,
        "instrument_id":symbol, "market":market, "quote":quote, "metrics":records}),
    )
    .map_err(|e| invalid(format!("valuation receipt: {e}")))?;
    let hash = hex::encode(Sha256::digest(source.as_bytes()));
    Ok((source, hash))
}

/// Validate exact persisted bytes and bind every displayed outcome to its own receipt.
/// This does not independently authenticate provider inputs or replay the entire formula.
pub fn decode(
    source: &str,
    hash: &str,
    symbol: &str,
    market: &str,
    outcomes: &[(&str, Option<f64>)],
) -> Result<Value> {
    if hex::encode(Sha256::digest(source.as_bytes())) != hash {
        return Err(invalid("valuation input receipt hash mismatch"));
    }
    let value: Value =
        serde_json::from_str(source).map_err(|e| invalid(format!("valuation receipt: {e}")))?;
    if value["schema"] != "valuation_input_receipt.v1"
        || value["rule_version"] != RULE
        || value["instrument_id"] != symbol
        || value["market"] != market
    {
        return Err(invalid("valuation input receipt identity mismatch"));
    }
    for (name, outcome) in outcomes {
        let metric = &value["metrics"][*name];
        if metric.get("value").is_none()
            || if outcome.is_some() {
                metric["value"].as_f64() != *outcome
            } else {
                !metric["value"].is_null()
            }
            || metric["state"]
                != if outcome.is_some() {
                    "OBSERVED"
                } else {
                    "NOT_READY"
                }
            || metric["method"].as_str().is_none_or(str::is_empty)
            || !metric["inputs"].is_array()
        {
            return Err(invalid(format!(
                "valuation {name} differs from retained receipt"
            )));
        }
    }
    Ok(value)
}
