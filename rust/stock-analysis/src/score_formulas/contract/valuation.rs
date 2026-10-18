//! `ValuationSnapshot` and its `ValuationInputReceipt` (stage 1's exact native inputs: the hash,
//! the receipt's own shape, the stored view against the original bytes, the shown values against
//! the receipt) — each `from_dict` + `__post_init__`.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::market::{SHARES_BASES, SHARES_BASES_TEXT};
use super::py::{
    Py, ca, finite, in_text_set, is_none, iso, nonblank, object, positive, py_eq, text, truthy,
    type_error,
};
use crate::py_compat::{Dumps, PyValue, loads};

/// `_VALUATION_SOURCES`.
const VALUATION_SOURCES: [&str; 4] = ["self", "sec", "finnhub", "kis"];
/// The receipt's four metrics.
const RECEIPT_METRICS: [&str; 4] = ["per", "pbr", "bps", "eps"];

/// A checked valuation as the analysis reads it.
pub(crate) struct Valuation<'a> {
    /// `input_receipt.value()` (the receipt parsed from its original bytes).
    pub(crate) receipt: Option<Value>,
    /// `price_revision`.
    pub(crate) price_revision: &'a Value,
    /// `fundamentals_revision`.
    pub(crate) fundamentals_revision: &'a Value,
}

/// `ValuationInputReceipt.from_dict(raw)` + `__post_init__` → the receipt (`value()`) and its sha256.
fn input_receipt(raw: &Value) -> Py<(Value, &str)> {
    let doc = object(Some(raw), "valuation receipt must be an object")?;
    let source = doc.get("source_utf8").and_then(Value::as_str);
    let sha = doc.get("sha256").and_then(Value::as_str);
    let (Some(source), Some(sha)) = (source, sha) else {
        return Err(ca("valuation input receipt hash mismatch"));
    };
    if hex::encode(Sha256::digest(source.as_bytes())) != sha {
        return Err(ca("valuation input receipt hash mismatch"));
    }
    let Ok(parsed) = serde_json::from_str::<Value>(source) else {
        return Err(ca("invalid valuation input receipt JSON"));
    };
    let unsupported = || ca("unsupported valuation input receipt");
    let Some(receipt) = parsed.as_object() else {
        return Err(unsupported());
    };
    if receipt.get("schema").and_then(Value::as_str) != Some("valuation_input_receipt.v1")
        || receipt.get("rule_version").and_then(Value::as_str)
            != Some("valuation-inputs.v1.native_periods")
    {
        return Err(unsupported());
    }
    if !in_text_set(receipt.get("market"), &["KR", "US"])?
        || !receipt
            .get("instrument_id")
            .and_then(Value::as_str)
            .is_some_and(|id| !id.is_empty())
        || !receipt.get("quote").is_some_and(Value::is_object)
    {
        return Err(unsupported());
    }
    let Some(metrics) = receipt.get("metrics").and_then(Value::as_object) else {
        return Err(unsupported());
    };
    if metrics.len() != RECEIPT_METRICS.len()
        || RECEIPT_METRICS
            .iter()
            .any(|name| !metrics.contains_key(*name))
    {
        return Err(unsupported());
    }
    // `raw["metrics"].items()` in the original text's order (`json.loads` keeps it).
    let order: Vec<String> = loads(source)
        .ok()
        .and_then(|value| {
            value
                .as_dict()
                .and_then(|dict| dict.get("metrics"))
                .and_then(PyValue::as_dict)
                .map(|dict| dict.entries().iter().map(|(key, _)| key.clone()).collect())
        })
        .unwrap_or_else(|| {
            RECEIPT_METRICS
                .iter()
                .map(|name| (*name).to_string())
                .collect()
        });
    for name in &order {
        let Some(row) = metrics
            .get(name)
            .and_then(Value::as_object)
            .filter(|row| row.contains_key("value"))
        else {
            return Err(ca("valuation metric receipt missing"));
        };
        finite(row.get("value"), &format!("valuation receipt {name}"))?;
        let state = if is_none(row.get("value")) {
            "NOT_READY"
        } else {
            "OBSERVED"
        };
        if row.get("state").and_then(Value::as_str) != Some(state)
            || !matches!(row.get("method"), Some(Value::String(method)) if !method.is_empty())
            || !matches!(row.get("inputs"), Some(Value::Array(_)))
            || (!is_none(row.get("reason")) && !matches!(row.get("reason"), Some(Value::String(_))))
        {
            return Err(ca("valuation metric receipt inconsistent"));
        }
    }
    let view_dumps = Dumps {
        sort_keys: true,
        ..Dumps::DEFAULT
    };
    let keys_ok = doc.len() == 3
        && ["source_utf8", "sha256", "receipt"]
            .iter()
            .all(|key| doc.contains_key(*key));
    if !keys_ok
        || view_dumps.text(&PyValue::from(doc.get("receipt").unwrap_or(&Value::Null)))
            != view_dumps.text(&PyValue::from(&parsed))
    {
        return Err(ca("valuation receipt view differs from original input"));
    }
    Ok((parsed, sha))
}

/// `ValuationSnapshot.from_dict` + `__post_init__`.
pub(crate) fn valuation(raw: &Value) -> Py<Valuation<'_>> {
    let doc = object(Some(raw), "valuation must be an object")?;
    let receipt = match doc.get("input_receipt").filter(|v| !v.is_null()) {
        Some(found) => Some(input_receipt(found)?),
        None => None,
    };
    // `tuple(... for metric, gap in (raw.get("basis_gaps") or {}).items() if isinstance(gap, dict))`.
    let gaps: Vec<(&str, &Map<String, Value>)> = match doc.get("basis_gaps") {
        Some(Value::Object(map)) => map
            .iter()
            .filter_map(|(metric, gap)| gap.as_object().map(|gap| (metric.as_str(), gap)))
            .collect(),
        found if truthy(found) => {
            return Err(type_error("basis_gaps has no attribute 'items'"));
        }
        _ => Vec::new(),
    };
    iso(doc.get("as_of"), "valuation as_of")?;
    positive(doc.get("price"), "valuation price")?;
    text(doc.get("price_revision"), "valuation price_revision")?;
    text(
        doc.get("fundamentals_revision"),
        "valuation fundamentals_revision",
    )?;
    for name in ["eps", "per", "pbr", "bps"] {
        finite(doc.get(name), &format!("valuation {name}"))?;
    }
    positive(
        doc.get("shares_outstanding"),
        "valuation shares_outstanding",
    )?;
    for name in [
        "kis_reference_pbr",
        "pbr_reference_deviation_pct",
        "net_debt",
        "interest_coverage",
    ] {
        finite(doc.get(name), &format!("valuation {name}"))?;
    }
    let shares_basis = doc.get("shares_basis");
    if receipt.is_none() && !is_none(shares_basis) && !in_text_set(shares_basis, &SHARES_BASES)? {
        return Err(ca(format!(
            "valuation shares_basis must be one of {SHARES_BASES_TEXT}"
        )));
    }
    if !is_none(shares_basis) && nonblank(shares_basis).is_none() {
        return Err(ca("valuation shares_basis must be non-empty text"));
    }
    if is_none(doc.get("shares_outstanding")) != is_none(shares_basis) {
        return Err(ca(
            "valuation shares_outstanding and shares_basis must be all present or absent",
        ));
    }
    if !is_none(doc.get("bps"))
        && is_none(doc.get("shares_outstanding"))
        && doc.get("bps_source").and_then(Value::as_str) != Some("kis")
    {
        return Err(ca("valuation bps requires shares_outstanding"));
    }
    let deviation = doc.get("pbr_reference_deviation_pct");
    if is_none(deviation) != is_none(doc.get("pbr_reference_mismatch")) {
        return Err(ca(
            "valuation PBR deviation and mismatch must be both present or absent",
        ));
    }
    if !is_none(deviation) && (is_none(doc.get("kis_reference_pbr")) || is_none(doc.get("pbr"))) {
        return Err(ca(
            "valuation PBR deviation requires the KIS reference and this PBR",
        ));
    }
    let mut seen: Vec<&str> = Vec::new();
    for (metric, gap) in &gaps {
        if !RECEIPT_METRICS.contains(metric) || seen.contains(metric) {
            return Err(ca("valuation basis gap must name one figure once"));
        }
        text(gap.get("code"), "valuation basis gap code")?;
        text(gap.get("detail"), "valuation basis gap detail")?;
        if !is_none(doc.get(*metric)) {
            return Err(ca(format!("valuation {metric} has a value and a gap")));
        }
        seen.push(metric);
    }
    for name in ["pbr_source", "bps_source"] {
        let found = doc.get(name);
        if !is_none(found) && !in_text_set(found, &VALUATION_SOURCES)? {
            return Err(ca(format!(
                "valuation {name} must be one of ['finnhub', 'kis', 'sec', 'self']"
            )));
        }
    }
    if let Some((stored, sha)) = &receipt {
        let quote = stored.get("quote");
        let metrics = stored.get("metrics");
        if !py_eq(quote.and_then(|q| q.get("price")), doc.get("price"))
            || !py_eq(
                quote.and_then(|q| q.get("bar_revision")),
                doc.get("price_revision"),
            )
            || doc.get("fundamentals_revision").and_then(Value::as_str)
                != Some(format!("valuation_inputs:{sha}").as_str())
            || RECEIPT_METRICS.iter().any(|name| {
                !py_eq(
                    metrics
                        .and_then(|m| m.get(*name))
                        .and_then(|row| row.get("value")),
                    doc.get(*name),
                )
            })
        {
            return Err(ca("valuation outcome differs from original receipt"));
        }
        if is_none(doc.get("bps"))
            && (!is_none(doc.get("shares_outstanding")) || !is_none(shares_basis))
        {
            return Err(ca("valuation receipt has no BPS share denominator"));
        }
    }
    if !is_none(doc.get("bps_source")) && is_none(doc.get("bps")) {
        return Err(ca("valuation bps_source requires a bps value"));
    }
    if !is_none(doc.get("pbr_source")) && is_none(doc.get("pbr")) {
        return Err(ca("valuation pbr_source requires a pbr value"));
    }
    static NULL: Value = Value::Null;
    Ok(Valuation {
        receipt: receipt.map(|(stored, _)| stored),
        price_revision: doc.get("price_revision").unwrap_or(&NULL),
        fundamentals_revision: doc.get("fundamentals_revision").unwrap_or(&NULL),
    })
}
