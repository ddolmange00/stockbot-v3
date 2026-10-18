//! `FinancialPeriod` and its two nested receipts: `FinancialFlowReceipt` (the SEC duration inputs
//! of a US period, every check of its `__post_init__` — whose refusals all become
//! `invalid financial flow receipt: <the inner exception's text>`) and `CashFlowDerivation` with its
//! `CashFlowInput`s (a KR quarter's cash flows as the difference of two cumulative inputs).

use chrono::{Datelike, Duration, NaiveDate};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::super::PyNum;
use super::py::{
    Py, ca, date_fromisoformat, finite, has_duplicates, in_text_set, is_none, number, py_eq,
    py_int, strict_int, text, truthy, type_error, value_error,
};
use crate::py_compat::{Dumps, Layout, PyValue};

/// `FINANCIAL_METRIC_FIELDS`.
pub(crate) const METRIC_FIELDS: [&str; 17] = [
    "revenue",
    "operating_profit",
    "net_income",
    "total_assets",
    "total_liabilities",
    "total_equity",
    "capital_stock",
    "operating_cash_flow",
    "free_cash_flow",
    "eps",
    "roa_pct",
    "debt_ratio_pct",
    "current_ratio_pct",
    "gross_margin_pct",
    "revenue_yoy_pct",
    "operating_profit_yoy_pct",
    "net_income_yoy_pct",
];
/// `FINANCIAL_BALANCE_FIELDS`.
const BALANCE_FIELDS: [&str; 8] = [
    "cash_and_equivalents",
    "short_term_financial_assets",
    "short_term_borrowings",
    "bonds_payable",
    "long_term_borrowings",
    "interest_paid",
    "interest_coverage",
    "net_debt",
];
/// `PERIOD_BASES`.
const PERIOD_BASES: [&str; 3] = ["ANNUAL", "QUARTER_3M", "YTD_CUMULATIVE"];
/// `StatementScope`.
const SCOPES: [&str; 3] = ["CONSOLIDATED", "SEPARATE", "UNKNOWN"];
/// `FinancialFlowReceipt.FIELDS`.
const FLOW_FIELDS: [&str; 8] = [
    "revenue",
    "operating_profit",
    "net_income",
    "gross_profit",
    "operating_cash_flow",
    "capital_expenditure",
    "eps",
    "interest_paid",
];
/// `FinancialFlowReceipt.RULE` (the current rule; the fiscal-calendar YoY match needs it).
const FLOW_RULE: &str = "sec-financial-flow.v3.fiscal_calendar_yoy";
/// `FinancialFlowReceipt.RULES`.
const FLOW_RULES: [&str; 2] = ["sec-financial-flow.v2.exact_duration", FLOW_RULE];
/// The receipt's keys.
const RECEIPT_KEYS: [&str; 11] = [
    "schema",
    "rule_version",
    "publication_clock",
    "cik",
    "fiscal_year",
    "fiscal_quarter",
    "currency",
    "unit",
    "fields",
    "prior_year_fields",
    "derived_fields",
];
/// A flow row's keys.
const FLOW_ROW_KEYS: [&str; 8] = [
    "value",
    "basis",
    "start",
    "end",
    "method",
    "reason",
    "inputs",
    "excluded_predecessor",
];
/// An SEC source fact's keys.
const SOURCE_KEYS: [&str; 14] = [
    "start",
    "end",
    "val",
    "fy",
    "fp",
    "form",
    "filed",
    "frame",
    "accn",
    "first_filed",
    "amended",
    "taxonomy",
    "concept",
    "unit",
];
/// The prior-year fields.
const PRIOR_YEAR_FIELDS: [&str; 3] = ["revenue", "operating_profit", "net_income"];
/// The derived fields.
const DERIVED_FIELDS: [&str; 6] = [
    "free_cash_flow",
    "interest_coverage",
    "gross_margin_pct",
    "revenue_yoy_pct",
    "operating_profit_yoy_pct",
    "net_income_yoy_pct",
];
/// A derived row's keys.
const DERIVED_ROW_KEYS: [&str; 4] = ["value", "reason", "method", "input_fields"];
/// The exclusion reasons of a derived value.
const DERIVED_REASONS: [&str; 7] = [
    "INPUT_MISSING",
    "FLOW_DURATION_MISMATCH",
    "FLOW_BASIS_MISMATCH",
    "ZERO_DENOMINATOR",
    "NON_POSITIVE_DENOMINATOR",
    "PRIOR_YEAR_DURATION_MISMATCH",
    "NONFINITE_ARITHMETIC",
];
/// `PRIOR_YEAR_SAME_DURATION`.
const PRIOR_YEAR_SAME_DURATION: &str = "SAME_FLOW_DURATION_PRIOR_YEAR";
/// `PRIOR_YEAR_FISCAL_CALENDAR`.
const PRIOR_YEAR_FISCAL_CALENDAR: &str = "FISCAL_CALENDAR_PRIOR_YEAR";
/// `FISCAL_CALENDAR_TOLERANCE_DAYS`.
const FISCAL_CALENDAR_TOLERANCE_DAYS: i64 = 7;
/// `CashFlowDerivation.rule_version`.
const CASH_FLOW_RULE: &str = "quarterly-cash-flow.v2.scope_basis";
/// `CashFlowInput` fields, in declaration order.
const CASH_INPUT_FIELDS: [&str; 14] = [
    "source_revision",
    "original_period_sha256",
    "period",
    "fiscal_year",
    "fiscal_quarter",
    "statement_scope",
    "currency",
    "unit",
    "income_basis",
    "cash_flow_basis",
    "operating_profit",
    "operating_cash_flow",
    "free_cash_flow",
    "interest_paid",
];

/// `json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))`.
fn canonical_json(value: &Value) -> String {
    Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::from(value))
}

/// `set(map) == {keys}`.
fn keys_are(map: &Map<String, Value>, keys: &[&str]) -> bool {
    map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key))
}

/// `float_value == number` as Python compares a `float` with an `int` or a `float` (exactly).
fn float_equals(x: f64, number: PyNum) -> bool {
    match number {
        PyNum::Float(y) => x == y,
        PyNum::Int(i) => x.is_finite() && x.fract() == 0.0 && x.abs() < 1.7e38 && x as i128 == i,
    }
}

/// `_iso_currency(value)`: three upper-case ASCII letters, not `XXX`.
fn iso_currency(value: Option<&Value>) -> bool {
    value.and_then(Value::as_str).is_some_and(|code| {
        code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase()) && code != "XXX"
    })
}

// ── the flow receipt ───────────────────────────────────────────────────────────────────────

/// `date.fromisoformat(a) - date.fromisoformat(b)` in days.
fn days_between(later: &Value, earlier: &Value) -> Py<i64> {
    Ok((date_fromisoformat(Some(later))? - date_fromisoformat(Some(earlier))?).num_days())
}

/// `day.replace(year=day.year - 1)`, the 29th of February to the 28th.
fn year_earlier(day: NaiveDate) -> Py<NaiveDate> {
    let year = day.year() - 1;
    if year < 1 {
        return Err(value_error(format!("year {year} is out of range")));
    }
    day.with_year(year)
        .or_else(|| NaiveDate::from_ymd_opt(year, day.month(), 28))
        .ok_or_else(|| value_error("day is out of range for month"))
}

/// `prior_year_match(current, prior, rule)`.
fn prior_year_match(
    current: &Map<String, Value>,
    prior: &Map<String, Value>,
    rule: &Value,
) -> Py<Option<&'static str>> {
    if [current, prior]
        .iter()
        .any(|side| ["start", "end"].iter().any(|key| is_none(side.get(*key))))
    {
        return Ok(None);
    }
    let mut pairs: Vec<(NaiveDate, NaiveDate)> = Vec::with_capacity(2);
    for boundary in ["start", "end"] {
        let day = date_fromisoformat(current.get(boundary))?;
        let expected = year_earlier(day)?;
        pairs.push((expected, date_fromisoformat(prior.get(boundary))?));
    }
    if pairs.iter().all(|(expected, actual)| expected == actual) {
        return Ok(Some(PRIOR_YEAR_SAME_DURATION));
    }
    if rule.as_str() != Some(FLOW_RULE) {
        return Ok(None);
    }
    let length = |side: &Map<String, Value>| -> Py<i64> {
        let end = date_fromisoformat(side.get("end"))?;
        let start = date_fromisoformat(side.get("start"))?;
        Ok((end - start).num_days())
    };
    let lengths = [length(current)?, length(prior)?];
    let within = pairs.iter().all(|(expected, actual)| {
        (*actual - *expected).num_days().abs() <= FISCAL_CALENDAR_TOLERANCE_DAYS
    });
    if within && (lengths[0] - lengths[1]).abs() <= FISCAL_CALENDAR_TOLERANCE_DAYS {
        return Ok(Some(PRIOR_YEAR_FISCAL_CALENDAR));
    }
    Ok(None)
}

/// One SEC source fact of a flow row.
fn check_source(name: &str, source: &Value, currency: &Value) -> Py<()> {
    let Some(fact) = source
        .as_object()
        .filter(|fact| keys_are(fact, &SOURCE_KEYS))
    else {
        return Err(value_error("invalid SEC source fact"));
    };
    // `raw["currency"]` is a checked ISO code by now.
    let unit_expected = if name == "eps" {
        Value::String(format!("{}/shares", currency.as_str().unwrap_or_default()))
    } else {
        currency.clone()
    };
    let taxonomy = fact.get("taxonomy");
    let taxonomy_ok = taxonomy
        .and_then(Value::as_str)
        .is_some_and(|t| matches!(t, "us-gaap" | "ifrs-full"));
    let concept_ok = fact
        .get("concept")
        .and_then(Value::as_str)
        .is_some_and(|concept| !crate::py_compat::py_strip(concept).is_empty());
    if !taxonomy_ok || !concept_ok || !py_eq(fact.get("unit"), Some(&unit_expected)) {
        return Err(value_error("unverified SEC source concept/unit"));
    }
    if finite(fact.get("val"), "SEC source value")?.is_none() {
        return Err(value_error("missing SEC source value"));
    }
    if date_fromisoformat(fact.get("start"))? >= date_fromisoformat(fact.get("end"))? {
        return Err(value_error("invalid SEC source duration"));
    }
    for clock in ["filed", "first_filed"] {
        let found = fact.get(clock);
        if !is_none(found) && found.and_then(Value::as_str) != Some("") {
            date_fromisoformat(found)?;
        }
    }
    if !matches!(fact.get("amended"), Some(Value::Bool(_))) {
        return Err(value_error("invalid SEC amendment"));
    }
    Ok(())
}

/// The value of an SEC source fact (checked by [`check_source`]).
fn source_val(source: &Value) -> PyNum {
    PyNum::of(source.get("val")).unwrap_or(PyNum::Float(f64::NAN))
}

/// One row of `fields` / `prior_year_fields`.
fn check_flow_row(name: &str, row: &Value, raw: &Map<String, Value>) -> Py<()> {
    let Some(row) = row.as_object().filter(|row| keys_are(row, &FLOW_ROW_KEYS)) else {
        return Err(value_error("invalid flow shape"));
    };
    let value = finite(row.get("value"), &format!("flow receipt {name}"))?;
    let inputs = match row.get("inputs") {
        Some(Value::Array(inputs)) if inputs.len() <= 2 => inputs,
        _ => return Err(value_error("invalid selected sources")),
    };
    let excluded = row.get("excluded_predecessor").filter(|v| !v.is_null());
    let currency = raw.get("currency").unwrap_or(&Value::Null);
    for source in inputs.iter().chain(excluded) {
        check_source(name, source, currency)?;
    }
    let method = row.get("method").unwrap_or(&Value::Null);
    let method_text = method.as_str();
    if excluded.is_some() && (method_text != Some("YTD_UNRESOLVED") || name == "eps") {
        return Err(value_error("invalid excluded predecessor"));
    }
    if method_text == Some("YTD_UNRESOLVED") {
        let Some(current) = inputs.first() else {
            return Err(value_error("unresolved YTD requires its retained source"));
        };
        let rejection = match excluded {
            None => Some("COMPATIBLE_PREDECESSOR_YTD_MISSING"),
            Some(excluded) if !py_eq(excluded.get("start"), current.get("start")) => {
                Some("YTD_START_MISMATCH")
            }
            Some(excluded) => {
                let gap = days_between(
                    current.get("end").unwrap_or(&Value::Null),
                    excluded.get("end").unwrap_or(&Value::Null),
                )?;
                if !(80..=100).contains(&gap) {
                    Some("YTD_DURATION_MISMATCH")
                } else if !source_val(current).minus(source_val(excluded)).is_finite() {
                    Some("NONFINITE_ARITHMETIC")
                } else {
                    None
                }
            }
        };
        match rejection {
            Some(reason) if row.get("reason").and_then(Value::as_str) == Some(reason) => {}
            _ => return Err(value_error("invalid YTD exclusion reason")),
        }
    }
    if method_text == Some("INPUT_MISSING") {
        if !inputs.is_empty()
            || value.is_some()
            || ["basis", "start", "end"]
                .iter()
                .any(|key| !is_none(row.get(*key)))
            || row.get("reason").and_then(Value::as_str) != Some("INPUT_MISSING")
        {
            return Err(value_error("missing input was normalised"));
        }
        return Ok(());
    }
    if inputs.is_empty() || !in_text_set(row.get("basis"), &PERIOD_BASES)? {
        return Err(value_error("flow basis is missing"));
    }
    let current = &inputs[0];
    let mut expected_start = current.get("start").cloned().unwrap_or(Value::Null);
    let expected_end = current.get("end").cloned().unwrap_or(Value::Null);
    let mut expected_value = source_val(current);
    if method_text == Some("YTD_DIFFERENCE") {
        let ordered = |a: Option<&Value>, b: Option<&Value>| -> bool {
            matches!((a.and_then(Value::as_str), b.and_then(Value::as_str)), (Some(a), Some(b)) if a >= b)
        };
        if name == "eps"
            || inputs.len() != 2
            || !py_eq(current.get("start"), inputs[1].get("start"))
            || ordered(inputs[1].get("end"), current.get("end"))
            || row.get("basis").and_then(Value::as_str) != Some("QUARTER_3M")
        {
            return Err(value_error("incompatible YTD difference"));
        }
        let previous_end = date_fromisoformat(inputs[1].get("end"))?;
        let next = previous_end
            .checked_add_signed(Duration::days(1))
            .ok_or_else(|| value_error("date value out of range"))?;
        expected_start = Value::String(next.format("%Y-%m-%d").to_string());
        expected_value = expected_value.minus(source_val(&inputs[1]));
    } else if !in_text_set(
        Some(method),
        &[
            "DIRECT_ANNUAL",
            "DIRECT_QUARTER",
            "YTD_UNRESOLVED",
            "NON_ADDITIVE_EPS",
        ],
    )? || inputs.len() != 1
    {
        return Err(value_error("unsupported flow method"));
    }
    let expected_basis = match method_text {
        Some("DIRECT_ANNUAL") => "ANNUAL",
        Some("YTD_UNRESOLVED" | "NON_ADDITIVE_EPS") => "YTD_CUMULATIVE",
        _ => "QUARTER_3M",
    };
    if row.get("basis").and_then(Value::as_str) != Some(expected_basis)
        || !py_eq(row.get("start"), Some(&expected_start))
        || !py_eq(row.get("end"), Some(&expected_end))
    {
        return Err(value_error("flow duration differs from sources"));
    }
    let duration = days_between(&expected_end, &expected_start)?;
    let quarter = raw.get("fiscal_quarter").filter(|q| !q.is_null());
    // The identity check made it `None` or an `int` 1..4.
    let mid_year = strict_int(quarter).is_some_and(|q| q == 2 || q == 3);
    let contradicts = match method_text {
        Some("DIRECT_ANNUAL") => quarter.is_some() || !(350..=385).contains(&duration),
        Some("DIRECT_QUARTER" | "YTD_DIFFERENCE") => {
            quarter.is_none() || !(79..=100).contains(&duration)
        }
        Some("YTD_UNRESOLVED" | "NON_ADDITIVE_EPS") => {
            !mid_year || !((165..=200).contains(&duration) || (255..=295).contains(&duration))
        }
        _ => false,
    };
    if contradicts {
        return Err(value_error("flow basis contradicts duration"));
    }
    if method_text == Some("NON_ADDITIVE_EPS") {
        if name != "eps"
            || value.is_some()
            || row.get("reason").and_then(Value::as_str) != Some("EPS_DENOMINATOR_NOT_ADDITIVE")
        {
            return Err(value_error("invalid EPS exclusion"));
        }
    } else if !value.is_some_and(|x| float_equals(x, expected_value)) || !expected_value.is_finite()
    {
        return Err(value_error("flow value differs from selected sources"));
    } else if (method_text == Some("YTD_UNRESOLVED")
        && !matches!(row.get("reason"), Some(Value::String(_))))
        || (method_text != Some("YTD_UNRESOLVED") && !is_none(row.get("reason")))
    {
        return Err(value_error("flow explanation is inconsistent"));
    }
    Ok(())
}

/// A checked flow row of the receipt (an object by now; `empty` otherwise).
fn as_row<'a>(found: Option<&'a Value>, empty: &'a Map<String, Value>) -> &'a Map<String, Value> {
    found.and_then(Value::as_object).unwrap_or(empty)
}

/// The derived rows (`derived_fields`) against the original inputs.
fn check_derived(raw: &Map<String, Value>) -> Py<()> {
    let fields = raw.get("fields").and_then(Value::as_object);
    let prior = raw.get("prior_year_fields").and_then(Value::as_object);
    let (Some(fields), Some(prior)) = (fields, prior) else {
        return Err(value_error("invalid identity"));
    };
    let Some(derived) = raw
        .get("derived_fields")
        .and_then(Value::as_object)
        .filter(|derived| keys_are(derived, &DERIVED_FIELDS))
    else {
        return Err(value_error("invalid derived flow fields"));
    };
    for (name, row) in derived {
        let Some(row) = row
            .as_object()
            .filter(|row| keys_are(row, &DERIVED_ROW_KEYS))
        else {
            return Err(value_error("invalid derived field shape"));
        };
        let value = finite(row.get("value"), &format!("derived flow {name}"))?;
        if value.is_none() {
            if !in_text_set(row.get("reason"), &DERIVED_REASONS)? {
                return Err(value_error("derived flow needs exclusion reason"));
            }
        } else if !is_none(row.get("reason")) {
            return Err(value_error("derived value contradicts exclusion"));
        }
        let empty = Map::new();
        let (top, bottom, method, input_fields, compatible, valid_denominator) =
            if let Some(field_name) = name.strip_suffix("_yoy_pct") {
                let top = as_row(fields.get(field_name), &empty);
                let bottom = as_row(prior.get(field_name), &empty);
                let rule = raw.get("rule_version").unwrap_or(&Value::Null);
                let matched = prior_year_match(top, bottom, rule)?;
                let compatible = py_eq(top.get("basis"), bottom.get("basis")) && matched.is_some();
                let valid = !is_none(bottom.get("value"))
                    && PyNum::of(bottom.get("value")).is_some_and(|b| b.f() > 0.0);
                (
                    top,
                    bottom,
                    matched.unwrap_or(PRIOR_YEAR_SAME_DURATION),
                    vec![
                        field_name.to_string(),
                        format!("prior_year_fields/{field_name}"),
                    ],
                    compatible,
                    valid,
                )
            } else {
                let (numerator, denominator, rule) = match name.as_str() {
                    "free_cash_flow" => (
                        "operating_cash_flow",
                        "capital_expenditure",
                        "OCF_MINUS_ABSOLUTE_CAPEX",
                    ),
                    "interest_coverage" => (
                        "operating_profit",
                        "interest_paid",
                        "OPERATING_PROFIT_OVER_CASH_INTEREST_PAID_PROXY",
                    ),
                    _ => ("gross_profit", "revenue", "SAME_FLOW_DURATION_GROSS_MARGIN"),
                };
                let top = as_row(fields.get(numerator), &empty);
                let bottom = as_row(fields.get(denominator), &empty);
                let compatible = !is_none(top.get("basis"))
                    && ["basis", "start", "end"]
                        .iter()
                        .all(|key| py_eq(top.get(*key), bottom.get(*key)));
                let valid = name == "free_cash_flow"
                    || !(is_none(bottom.get("value"))
                        || PyNum::of(bottom.get("value")).is_some_and(|b| b.f() == 0.0));
                (
                    top,
                    bottom,
                    rule,
                    vec![numerator.to_string(), denominator.to_string()],
                    compatible,
                    valid,
                )
            };
        let mut expected: Option<PyNum> = None;
        if let (true, Some(a), Some(b), true) = (
            compatible,
            PyNum::of(top.get("value")),
            PyNum::of(bottom.get("value")),
            valid_denominator,
        ) {
            let found = if name.ends_with("_yoy_pct") {
                PyNum::Float(a.minus(b).over(b) * 100.0)
            } else if name == "free_cash_flow" {
                a.minus(b.abs())
            } else if name == "interest_coverage" {
                PyNum::Float(a.over(b.abs()))
            } else {
                PyNum::Float(a.over(b) * 100.0)
            };
            expected = found.is_finite().then_some(found);
        }
        let value_matches = match (value, expected) {
            (None, None) => true,
            (Some(x), Some(e)) => float_equals(x, e),
            _ => false,
        };
        let fields_match = row
            .get("input_fields")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items.len() == input_fields.len()
                    && items
                        .iter()
                        .zip(&input_fields)
                        .all(|(item, want)| item.as_str() == Some(want.as_str()))
            });
        if !value_matches
            || row.get("method").and_then(Value::as_str) != Some(method)
            || !fields_match
        {
            return Err(value_error("derived flow differs from original inputs"));
        }
    }
    Ok(())
}

/// `FinancialFlowReceipt.__post_init__`'s checks, before its wrapping.
fn flow_receipt_checks(raw: &Value) -> Py<()> {
    let invalid = || value_error("invalid identity");
    let Some(doc) = raw.as_object() else {
        return Err(invalid());
    };
    let quarter = doc.get("fiscal_quarter");
    let quarter_listed = match quarter {
        None | Some(Value::Null) => true,
        Some(Value::Array(_) | Value::Object(_) | Value::String(_)) => false,
        found => {
            py_int(found).is_some_and(|q| (1..=4).contains(&q))
                || number(found).is_some_and(|x| x.fract() == 0.0 && (1.0..=4.0).contains(&x))
        }
    };
    let identity_ok = doc.get("schema").and_then(Value::as_str)
        == Some("financial_flow_receipt.v1")
        && keys_are(doc, &RECEIPT_KEYS)
        && doc
            .get("rule_version")
            .and_then(Value::as_str)
            .is_some_and(|rule| FLOW_RULES.contains(&rule))
        && doc.get("publication_clock").and_then(Value::as_str)
            == Some("SEC_FILED_DATE_NOT_SYSTEM_AVAILABILITY")
        && strict_int(doc.get("cik")).is_some_and(|cik| cik > 0)
        && strict_int(doc.get("fiscal_year")).is_some_and(|year| year >= 1900)
        && quarter_listed
        && (is_none(quarter) || strict_int(quarter).is_some())
        && iso_currency(doc.get("currency"))
        && strict_int(doc.get("unit")) == Some(1)
        && doc
            .get("fields")
            .and_then(Value::as_object)
            .is_some_and(|fields| keys_are(fields, &FLOW_FIELDS))
        && doc
            .get("prior_year_fields")
            .and_then(Value::as_object)
            .is_some_and(|prior| keys_are(prior, &PRIOR_YEAR_FIELDS));
    if !identity_ok {
        return Err(invalid());
    }
    let fields = doc
        .get("fields")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    let prior = doc
        .get("prior_year_fields")
        .and_then(Value::as_object)
        .ok_or_else(invalid)?;
    for (name, row) in fields.iter().chain(prior.iter()) {
        check_flow_row(name, row, doc)?;
    }
    check_derived(doc)
}

/// A checked flow receipt: the stored dict and the sha256 of its canonical JSON.
pub(crate) struct FlowReceipt<'a> {
    /// The receipt (`to_dict()`).
    raw: &'a Map<String, Value>,
    /// `sha256`.
    sha256: String,
}

/// `FinancialFlowReceipt.from_dict(raw)`.
fn flow_receipt(raw: &Value) -> Py<FlowReceipt<'_>> {
    flow_receipt_checks(raw).map_err(|inner| {
        ca(format!(
            "invalid financial flow receipt: {}",
            inner.message()
        ))
    })?;
    let doc = raw
        .as_object()
        .ok_or_else(|| ca("invalid financial flow receipt: invalid identity"))?;
    Ok(FlowReceipt {
        raw: doc,
        sha256: hex::encode(Sha256::digest(canonical_json(raw).as_bytes())),
    })
}

// ── the cash-flow derivation ───────────────────────────────────────────────────────────────

/// `CashFlowInput.from_dict(raw)` + `__post_init__` (every refusal there is
/// `invalid cash flow input`).
fn cash_flow_input(raw: &Value) -> Py<&Map<String, Value>> {
    let Some(doc) = raw.as_object() else {
        return Err(ca("cash flow input must be an object"));
    };
    let invalid = || ca("invalid cash flow input");
    if !doc
        .get("statement_scope")
        .and_then(Value::as_str)
        .is_some_and(|s| SCOPES.contains(&s))
    {
        return Err(invalid());
    }
    let sha_ok = doc
        .get("original_period_sha256")
        .and_then(Value::as_str)
        .is_some_and(|sha| {
            sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
    let income_ok = match doc.get("income_basis") {
        Some(Value::String(basis)) => basis.is_empty() || PERIOD_BASES.contains(&basis.as_str()),
        _ => false,
    };
    let ok = text(doc.get("source_revision"), "x").is_ok()
        && sha_ok
        && text(doc.get("period"), "x").is_ok()
        && text(doc.get("currency"), "x").is_ok()
        && strict_int(doc.get("fiscal_year")).is_some_and(|year| year >= 1900)
        && strict_int(doc.get("fiscal_quarter")).is_some_and(|q| (1..=4).contains(&q))
        && strict_int(doc.get("unit")).is_some_and(|unit| unit > 0)
        && doc.get("cash_flow_basis").and_then(Value::as_str) == Some("YTD_CUMULATIVE")
        && income_ok
        && [
            "operating_profit",
            "operating_cash_flow",
            "free_cash_flow",
            "interest_paid",
        ]
        .iter()
        .all(|name| finite(doc.get(*name), name).is_ok());
    if ok { Ok(doc) } else { Err(invalid()) }
}

/// A checked `CashFlowDerivation`.
struct Derivation<'a> {
    inputs: Vec<&'a Map<String, Value>>,
    revision: String,
}

impl Derivation<'_> {
    /// `value(name)`: the current input's amount less the prior one's (`0.0` for a Q1 identity);
    /// `None` when either is missing or the difference is not finite.
    fn value(&self, name: &str) -> Option<PyNum> {
        let current = PyNum::of(self.inputs[0].get(name))?;
        let prior = match self.inputs.get(1) {
            Some(prior) => PyNum::of(prior.get(name))?,
            None => PyNum::Float(0.0),
        };
        let result = current.minus(prior);
        result.is_finite().then_some(result)
    }
}

/// `CashFlowDerivation.from_dict(raw)` + `__post_init__`.
fn cash_flow_derivation(raw: &Value) -> Py<Derivation<'_>> {
    let Some(doc) = raw.as_object().filter(|doc| {
        doc.get("schema").and_then(Value::as_str) == Some("financial_cash_flow_derivation.v1")
    }) else {
        return Err(ca("invalid cash flow derivation receipt"));
    };
    let Some(rows) = doc.get("inputs").and_then(Value::as_array) else {
        return Err(ca("cash flow derivation inputs must be an array"));
    };
    let inputs = rows.iter().map(cash_flow_input).collect::<Py<Vec<_>>>()?;
    if doc.get("rule_version").and_then(Value::as_str) != Some(CASH_FLOW_RULE)
        || !matches!(inputs.len(), 1 | 2)
    {
        return Err(ca("unsupported cash flow derivation"));
    }
    let current = inputs[0];
    let field =
        |row: &Map<String, Value>, name: &str| row.get(name).cloned().unwrap_or(Value::Null);
    if inputs.len() == 1 {
        if strict_int(current.get("fiscal_quarter")) != Some(1) {
            return Err(ca("only Q1 cumulative has quarterly identity"));
        }
    } else {
        let prior = inputs[1];
        let next_quarter = strict_int(prior.get("fiscal_quarter")).map(|q| q + 1);
        if !py_eq(current.get("fiscal_year"), prior.get("fiscal_year"))
            || strict_int(current.get("fiscal_quarter")) != next_quarter
            || current.get("statement_scope").and_then(Value::as_str) == Some("UNKNOWN")
            || ["statement_scope", "currency", "unit"]
                .iter()
                .any(|name| !py_eq(Some(&field(current, name)), Some(&field(prior, name))))
        {
            return Err(ca(
                "cash flow difference must use compatible consecutive inputs",
            ));
        }
    }
    let method = if inputs.len() == 1 {
        "Q1_IDENTITY"
    } else {
        "YTD_DIFFERENCE"
    };
    let consistent = doc.len() == 5
        && doc.get("method").and_then(Value::as_str) == Some(method)
        && doc.get("input_publication_clocks").and_then(Value::as_str)
            == Some("NOT_RECONSTRUCTED_FROM_ANALYSIS_CUTOFF")
        && doc.contains_key("rule_version")
        && inputs.iter().all(|row| keys_are(row, &CASH_INPUT_FIELDS));
    if !consistent {
        return Err(ca("cash flow derivation receipt is inconsistent"));
    }
    let digest = hex::encode(Sha256::digest(canonical_json(raw).as_bytes()));
    Ok(Derivation {
        inputs,
        revision: format!("cashflow_v2_{}", &digest[..24]),
    })
}

// ── the period ─────────────────────────────────────────────────────────────────────────────

/// A checked `FinancialPeriod` as the analysis reads it.
pub(crate) struct Period<'a> {
    /// `period`.
    pub(crate) period: &'a str,
    /// `period_type`.
    pub(crate) period_type: &'a str,
    /// `source_revision`.
    pub(crate) source_revision: &'a str,
    /// It carries a flow receipt.
    pub(crate) has_flow_receipt: bool,
}

/// `raw.get(name) or ""` — the period's basis label.
fn basis_label<'a>(raw: &'a Map<String, Value>, name: &str) -> &'a Value {
    static EMPTY: Value = Value::String(String::new());
    match raw.get(name) {
        Some(found) if truthy(Some(found)) => found,
        _ => &EMPTY,
    }
}

/// `FinancialPeriod.from_dict(raw)` + `__post_init__`.
pub(crate) fn parse_period(raw: &Value) -> Py<Period<'_>> {
    let Some(doc) = raw.as_object() else {
        return Err(ca("financial period must be an object"));
    };
    let scope = match doc.get("statement_scope") {
        Some(Value::String(scope)) if SCOPES.contains(&scope.as_str()) => scope.as_str(),
        _ => return Err(ca("unknown statement_scope")),
    };
    let derivation = match doc.get("cash_flow_derivation").filter(|v| !v.is_null()) {
        Some(found) => Some(cash_flow_derivation(found)?),
        None => None,
    };
    let receipt = match doc.get("flow_receipt").filter(|v| !v.is_null()) {
        Some(found) => Some(flow_receipt(found)?),
        None => None,
    };
    let period = text(doc.get("period"), "period")?;
    let period_type = match doc.get("period_type") {
        Some(Value::String(kind)) if matches!(kind.as_str(), "ANNUAL" | "QUARTERLY") => {
            kind.as_str()
        }
        found @ Some(Value::Array(_) | Value::Object(_)) => {
            return Err(type_error(format!(
                "unhashable type: '{}'",
                super::py::type_name(found)
            )));
        }
        _ => return Err(ca("period_type must be ANNUAL or QUARTERLY")),
    };
    let Some(year) = strict_int(doc.get("fiscal_year")).filter(|year| *year >= 1900) else {
        return Err(ca("fiscal_year must be a valid year"));
    };
    let quarter = doc.get("fiscal_quarter").filter(|q| !q.is_null());
    if period_type == "ANNUAL" && quarter.is_some() {
        return Err(ca("annual period cannot have fiscal_quarter"));
    }
    if period_type == "QUARTERLY" && !strict_int(quarter).is_some_and(|q| (1..=4).contains(&q)) {
        return Err(ca("quarterly period requires fiscal_quarter 1..4"));
    }
    let currency = text(doc.get("currency"), "currency")?;
    let Some(unit) = strict_int(doc.get("unit")).filter(|unit| *unit > 0) else {
        return Err(ca("unit must be a positive integer"));
    };
    let source_revision = text(doc.get("source_revision"), "source_revision")?;
    if !number(doc.get("coverage")).is_some_and(|c| (0.0..=1.0).contains(&c)) {
        return Err(ca("coverage must be finite and between 0 and 1"));
    }
    let proxies = "proxy_fields must be a unique tuple of known financial metric names";
    match doc.get("proxy_fields") {
        Some(Value::Array(items)) => {
            if has_duplicates(items)?
                || items.iter().any(|item| {
                    !item
                        .as_str()
                        .is_some_and(|name| METRIC_FIELDS.contains(&name))
                })
            {
                return Err(ca(proxies));
            }
        }
        _ => return Err(ca(proxies)),
    }
    for name in METRIC_FIELDS.iter().chain(BALANCE_FIELDS.iter()) {
        finite(doc.get(*name), name)?;
    }
    if let Some(receipt) = &receipt {
        let r = receipt.raw;
        let label = if quarter.is_none() {
            "FY".to_string()
        } else {
            format!("Q{}", strict_int(quarter).unwrap_or_default())
        };
        let prefix = format!(
            "sec:{}:{year}:{label}:",
            strict_int(r.get("cik")).unwrap_or_default()
        );
        if !py_eq(r.get("fiscal_year"), doc.get("fiscal_year"))
            || !py_eq(r.get("fiscal_quarter"), quarter)
            || r.get("currency").and_then(Value::as_str) != Some(currency)
            || strict_int(r.get("unit")) != Some(unit)
            || scope != "CONSOLIDATED"
            || !source_revision.starts_with(&prefix)
            || !source_revision.ends_with(&format!(":flow_v2={}", receipt.sha256))
        {
            return Err(ca("flow receipt identity differs from financial period"));
        }
        let fields = r.get("fields").and_then(Value::as_object);
        for name in [
            "revenue",
            "operating_profit",
            "net_income",
            "operating_cash_flow",
            "eps",
            "interest_paid",
        ] {
            let stored = fields
                .and_then(|f| f.get(name))
                .and_then(|row| row.get("value"));
            if !py_eq(doc.get(name), stored) {
                return Err(ca("financial flow value differs from original receipt"));
            }
        }
        if let Some(derived) = r.get("derived_fields").and_then(Value::as_object) {
            for (name, row) in derived {
                if !py_eq(doc.get(name.as_str()), row.get("value")) {
                    return Err(ca("derived financial value differs from flow receipt"));
                }
            }
        }
    }
    let income = basis_label(doc, "income_basis");
    let cash = basis_label(doc, "cash_flow_basis");
    for (name, value) in [("income_basis", income), ("cash_flow_basis", cash)] {
        let ok = value
            .as_str()
            .is_some_and(|label| label.is_empty() || PERIOD_BASES.contains(&label));
        if !ok {
            return Err(ca(format!(
                "{name} must be '' (unlabelled) or one of ['ANNUAL', 'QUARTER_3M', 'YTD_CUMULATIVE']"
            )));
        }
    }
    if period_type == "ANNUAL"
        && (income.as_str() == Some("QUARTER_3M") || cash.as_str() == Some("QUARTER_3M"))
    {
        return Err(ca("annual period cannot carry a quarterly basis"));
    }
    if let Some(derivation) = &derivation {
        let current = derivation.inputs[0];
        let same = |name: &str| py_eq(doc.get(name), current.get(name));
        if period_type != "QUARTERLY"
            || cash.as_str() != Some("QUARTER_3M")
            || current.get("period").and_then(Value::as_str) != Some(period)
            || !py_eq(Some(income), current.get("income_basis"))
            || !same("operating_profit")
            || !same("fiscal_year")
            || !py_eq(quarter, current.get("fiscal_quarter"))
            || current.get("statement_scope").and_then(Value::as_str) != Some(scope)
            || current.get("currency").and_then(Value::as_str) != Some(currency)
            || strict_int(current.get("unit")) != Some(unit)
            || source_revision != derivation.revision
        {
            return Err(ca("cash flow derivation does not match the period"));
        }
        for name in ["operating_cash_flow", "free_cash_flow", "interest_paid"] {
            let stored = PyNum::of(doc.get(name));
            let matches = match (stored, derivation.value(name)) {
                (None, None) => is_none(doc.get(name)),
                (Some(a), Some(b)) => match (a, b) {
                    (PyNum::Int(x), PyNum::Int(y)) => x == y,
                    (PyNum::Float(x), other) | (other, PyNum::Float(x)) => float_equals(x, other),
                },
                _ => false,
            };
            if !matches {
                return Err(ca("cash flow amounts do not match original inputs"));
            }
        }
    }
    Ok(Period {
        period,
        period_type,
        source_revision,
        has_flow_receipt: receipt.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_float_equals_an_int_exactly() {
        assert!(float_equals(3.0, PyNum::Int(3)));
        assert!(!float_equals(3.5, PyNum::Int(3)));
        assert!(float_equals(1e20, PyNum::Int(100_000_000_000_000_000_000)));
        assert!(float_equals(0.1, PyNum::Float(0.1)));
    }

    #[test]
    fn a_prior_year_is_a_calendar_year_earlier() {
        let leap = NaiveDate::from_ymd_opt(2024, 2, 29).unwrap();
        assert_eq!(
            year_earlier(leap).unwrap(),
            NaiveDate::from_ymd_opt(2023, 2, 28).unwrap()
        );
        let day = NaiveDate::from_ymd_opt(1, 6, 1).unwrap();
        assert!(matches!(
            year_earlier(day),
            Err(super::super::py::Fail::Value(_))
        ));
    }
}
