//! Original inputs of the native valuation calculation, captured in its branch. This is
//! explanatory evidence, never a recommendation or proof of historical availability.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::error::{Result, invalid};
use crate::staging::{PeriodRow, ReferenceRow};
use crate::time::date_label;

/// Rule identifies the source/denominator and finite/currency guards, not strategy weights.
pub const RULE: &str = "valuation-inputs.v1.native_periods";

/// The metrics a receipt seals, all of them, each once.
pub const METRICS: [&str; 4] = ["per", "pbr", "bps", "eps"];

/// The treasury count input of a KR BPS (G4: the listed shares less the company's own).
pub const TREASURY_KIND: &str = "STATEMENTS_TREASURY_SHARES";

/// The share basis of a per-share count of common listed shares less the treasury count.
pub const LISTED_LESS_TREASURY: &str = "COMMON_LISTED_LESS_TREASURY";

/// The `shares_basis_state` of a reference row that did not preserve the share kind.
const BASIS_NOT_PRESERVED: &str = "NOT_PRESERVED_BY_REFERENCE_V1";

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
    if !value["quote"].is_object()
        || value["metrics"]
            .as_object()
            .is_none_or(|m| m.len() != METRICS.len() || METRICS.iter().any(|k| !m.contains_key(*k)))
    {
        return Err(invalid(
            "valuation input receipt is not a quote and the four metrics",
        ));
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
            || !(metric["reason"].is_null() || metric["reason"].is_string())
        {
            return Err(invalid(format!(
                "valuation {name} differs from retained receipt"
            )));
        }
    }
    Ok(value)
}

/// The per-share count and its basis a BPS outcome divides by, read from its receipt's inputs
/// (the one check of the BPS denominator — the Python contract no longer repeats it, lead 6e
/// 2026-10-14): `[book, listed shares]`, or `[book, listed shares, treasury]` (KR, G4). The book
/// input states its kind and a finite value; the listed shares are a positive count of a declared
/// kind (`staging::SHARES_BASES`) — or, where the reference did not preserve the kind, its source
/// id stands as the basis (never a kind inferred); a treasury count is subtracted from common
/// listed shares only, its basis [`LISTED_LESS_TREASURY`].
pub fn bps_denominator(receipt: &Value) -> Result<(f64, String)> {
    let refuse = |why: &str| invalid(format!("valuation BPS receipt: {why}"));
    let finite = |node: &Value| node["value"].as_f64().filter(|v| v.is_finite());
    let inputs = receipt["metrics"]["bps"]["inputs"]
        .as_array()
        .ok_or_else(|| refuse("no inputs"))?;
    let (book, shares, treasury) = match inputs.as_slice() {
        [book, shares] => (book, shares, None),
        [book, shares, treasury] if treasury["kind"] == TREASURY_KIND => {
            (book, shares, Some(treasury))
        }
        _ => {
            return Err(refuse(
                "inputs are not [book, shares] or [book, shares, treasury]",
            ));
        }
    };
    if book["kind"].as_str().is_none_or(str::is_empty) || finite(book).is_none() {
        return Err(refuse("the book input has no kind or no finite value"));
    }
    if shares["field"] != "listed_shares" {
        return Err(refuse("the second input is not the listed shares"));
    }
    let listed = finite(shares)
        .filter(|v| *v > 0.0)
        .ok_or_else(|| refuse("the listed shares are not a positive count"))?;
    let declared = shares["shares_basis"].as_str();
    if declared.is_some_and(|kind| !crate::staging::SHARES_BASES.contains(&kind)) {
        return Err(refuse("the listed shares are of an unknown kind"));
    }
    match treasury {
        Some(treasury) => {
            let held = finite(treasury)
                .filter(|v| *v >= 0.0 && *v < listed)
                .ok_or_else(|| refuse("the treasury count is not a count under the listed"))?;
            if declared.is_some_and(|kind| kind != "COMMON_LISTED") {
                return Err(refuse(
                    "a treasury count taken from shares not common listed",
                ));
            }
            Ok((listed - held, LISTED_LESS_TREASURY.to_owned()))
        }
        None => match declared {
            Some(kind) => Ok((listed, kind.to_owned())),
            None if shares["shares_basis_state"] == BASIS_NOT_PRESERVED => shares["source_id"]
                .as_str()
                .filter(|source| !source.is_empty())
                .map(|source| (listed, source.to_owned()))
                .ok_or_else(|| refuse("listed shares without a kind or a source")),
            None => Err(refuse("listed shares without a kind")),
        },
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{LISTED_LESS_TREASURY, TREASURY_KIND, bps_denominator};

    fn receipt(inputs: Value) -> Value {
        json!({"metrics": {"bps": {"inputs": inputs}}})
    }

    fn book() -> Value {
        json!({"kind": "STATEMENTS_EQUITY_CONTROLLING", "value": 1.0e12})
    }

    fn listed(basis: Option<&str>) -> Value {
        json!({"kind": "REFERENCE_COLUMN", "field": "listed_shares", "value": 1.0e6,
            "source_id": "krx_openapi_daily", "shares_basis": basis,
            "shares_basis_state": if basis.is_some() { "SOURCE_REPORTED_REFERENCE_V2" }
                else { "NOT_PRESERVED_BY_REFERENCE_V1" }})
    }

    fn treasury(value: f64) -> Value {
        json!({"kind": TREASURY_KIND, "field": "treasury_shares_common", "value": value})
    }

    /// The denominator a receipt states: a declared kind, the source id where the reference kept
    /// none, the common listed count less the treasury count (G4).
    #[test]
    fn the_bps_denominator_is_the_receipts() {
        assert_eq!(
            bps_denominator(&receipt(json!([book(), listed(Some("COMMON_LISTED"))]))).unwrap(),
            (1.0e6, "COMMON_LISTED".to_owned())
        );
        assert_eq!(
            bps_denominator(&receipt(json!([book(), listed(None)]))).unwrap(),
            (1.0e6, "krx_openapi_daily".to_owned())
        );
        for basis in [None, Some("COMMON_LISTED")] {
            assert_eq!(
                bps_denominator(&receipt(json!([book(), listed(basis), treasury(4.0e4)]))).unwrap(),
                (9.6e5, LISTED_LESS_TREASURY.to_owned())
            );
        }
    }

    /// Any other shape refuses: a kind outside the declared set, a third input not the treasury
    /// count, a treasury count from shares not common listed or not under them, a book without a
    /// value, a second input not the listed shares.
    #[test]
    fn a_bps_receipt_of_another_shape_refuses() {
        let mut no_book = book();
        no_book["value"] = Value::Null;
        let mut not_listed = listed(Some("COMMON_LISTED"));
        not_listed["field"] = json!("market_cap");
        for inputs in [
            json!([book(), listed(Some("SHARES_GUESSED"))]),
            json!([book(), listed(None), book()]),
            json!([book(), listed(Some("SEC_DILUTED_WAVG")), treasury(10.0)]),
            json!([book(), listed(None), treasury(1.0e6)]),
            json!([no_book, listed(None)]),
            json!([book(), not_listed]),
            json!([book()]),
        ] {
            assert!(
                bps_denominator(&receipt(inputs.clone())).is_err(),
                "{inputs}"
            );
        }
    }
}
