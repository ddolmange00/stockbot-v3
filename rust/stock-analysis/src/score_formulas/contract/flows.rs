//! The flow sections: `ConsensusSnapshot` (`ConsensusOpinion`, `RecommendationTrend`),
//! `InvestorFlowSeries` (`InvestorFlowRow`), `ShortFlowSeries` (`ShortSaleRow`, `LoanBalanceRow`)
//! and `CreditBalanceSeries` (`CreditBalanceRow`) — each `from_dict` + `__post_init__`.

use serde_json::{Map, Value};

use super::py::{
    Py, any_blank, ca, calendar_date, finite, has_duplicates, in_text_set, is_none, iso, number,
    object, optional_text, positive, py_eq, strict_int, text, truthy, tuple_or_empty,
};

/// `INVESTOR_FLOW_METRIC_FIELDS`.
const INVESTOR_FLOW_METRICS: [&str; 28] = [
    "foreign_net_qty",
    "foreign_net_value",
    "foreign_registered_net_qty",
    "foreign_registered_net_value",
    "foreign_unregistered_net_qty",
    "foreign_unregistered_net_value",
    "individual_net_qty",
    "individual_net_value",
    "institution_net_qty",
    "institution_net_value",
    "securities_net_qty",
    "securities_net_value",
    "investment_trust_net_qty",
    "investment_trust_net_value",
    "private_fund_net_qty",
    "private_fund_net_value",
    "bank_net_qty",
    "bank_net_value",
    "insurance_net_qty",
    "insurance_net_value",
    "merchant_bank_net_qty",
    "merchant_bank_net_value",
    "pension_net_qty",
    "pension_net_value",
    "other_corporation_net_qty",
    "other_corporation_net_value",
    "other_financial_net_qty",
    "other_financial_net_value",
];

/// `items != sorted(items, reverse=True)` of checked date texts.
fn newest_first(items: &[&str]) -> bool {
    items.windows(2).all(|pair| pair[0] >= pair[1])
}

/// `items == sorted(items) and len(set(items)) == len(items)` of checked date texts.
fn strictly_ascending(items: &[&str]) -> bool {
    items.windows(2).all(|pair| pair[0] < pair[1])
}

/// `any(not isinstance(value, str) or not value.strip() for value in sources) or
/// len(set(sources)) != len(sources)` → the sources are not unique non-empty strings.
fn bad_sources(sources: &[Value]) -> Py<bool> {
    Ok(any_blank(sources) || has_duplicates(sources)?)
}

/// A count field: `isinstance(value, bool) or not isinstance(value, int) or value < 0` fails.
fn count_ok(value: Option<&Value>) -> bool {
    strict_int(value).is_some_and(|count| count >= 0)
}

// ── consensus ──────────────────────────────────────────────────────────────────────────────

/// `ConsensusOpinion.from_dict` + `__post_init__` → its `date`.
fn consensus_opinion(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "consensus opinion must be an object")?;
    let date = calendar_date(doc.get("date"), "consensus opinion date")?;
    text(doc.get("firm"), "consensus opinion firm")?;
    text(doc.get("opinion"), "consensus opinion")?;
    let change = doc.get("change");
    if !in_text_set(change, &["NEW", "MAINTAINED", "CHANGED"])? {
        return Err(ca(
            "consensus opinion change must be one of ['CHANGED', 'MAINTAINED', 'NEW']",
        ));
    }
    for name in [
        "opinion_code",
        "prior_opinion",
        "prior_opinion_code",
        "source_tr",
    ] {
        optional_text(doc.get(name), &format!("consensus opinion {name}"))?;
    }
    let prior = doc.get("prior_opinion");
    let change = change.and_then(Value::as_str).unwrap_or_default();
    if change == "NEW" && !is_none(prior) {
        return Err(ca("NEW consensus opinion cannot carry a prior opinion"));
    }
    if change != "NEW" && is_none(prior) {
        return Err(ca(
            "MAINTAINED/CHANGED consensus opinion requires a prior opinion",
        ));
    }
    let same = py_eq(prior, doc.get("opinion"));
    if change == "MAINTAINED" && !same {
        return Err(ca("MAINTAINED requires an identical prior opinion"));
    }
    if change == "CHANGED" && same {
        return Err(ca("CHANGED requires a different prior opinion"));
    }
    positive(doc.get("target_price"), "consensus target_price")?;
    positive(doc.get("close_price"), "consensus close_price")?;
    finite(doc.get("divergence_pct"), "consensus divergence_pct")?;
    finite(
        doc.get("nday_divergence_pct"),
        "consensus nday_divergence_pct",
    )?;
    Ok(date)
}

/// `RecommendationTrend.from_dict` + `__post_init__` → its `period`: a count is a non-negative
/// integer or null (absent = null), a null count needs a `blank_reason` and a `blank_reason` a null
/// count.
fn recommendation(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "recommendation trend must be an object")?;
    let period = calendar_date(doc.get("period"), "recommendation period")?;
    let mut missing = false;
    for name in ["strong_buy", "buy", "hold", "sell", "strong_sell"] {
        match doc.get(name) {
            None | Some(Value::Null) => missing = true,
            value if !count_ok(value) => {
                return Err(ca(format!(
                    "recommendation {name} must be a non-negative integer"
                )));
            }
            _ => {}
        }
    }
    let reason = optional_text(doc.get("blank_reason"), "recommendation blank_reason")?;
    if missing && reason.is_none() {
        return Err(ca("recommendation counts left null need a blank_reason"));
    }
    if !missing && reason.is_some() {
        return Err(ca("recommendation blank_reason requires a null count"));
    }
    Ok(period)
}

/// `ConsensusSnapshot.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn consensus(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "consensus must be an object")?;
    let Some(opinions) = doc.get("opinions").and_then(Value::as_array) else {
        return Err(ca("consensus opinions must be an array"));
    };
    let recommendations: &[Value] = match doc.get("recommendations") {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(_) => return Err(ca("consensus recommendations must be an array")),
    };
    let dates = opinions
        .iter()
        .map(consensus_opinion)
        .collect::<Py<Vec<_>>>()?;
    let sources = tuple_or_empty(doc, "sources")?;
    let periods = recommendations
        .iter()
        .map(recommendation)
        .collect::<Py<Vec<_>>>()?;
    iso(doc.get("as_of"), "consensus as_of")?;
    let revision = text(doc.get("source_revision"), "consensus source_revision")?;
    let start = calendar_date(doc.get("window_start"), "consensus window_start")?;
    let end = calendar_date(doc.get("window_end"), "consensus window_end")?;
    if start > end {
        return Err(ca("consensus window_start must not follow window_end"));
    }
    if dates.is_empty()
        && periods.is_empty()
        && is_none(doc.get("aggregate_opinion_score"))
        && is_none(doc.get("target_price_avg"))
    {
        return Err(ca(
            "consensus snapshot requires at least one opinion or recommendation trend or aggregate consensus data",
        ));
    }
    if !newest_first(&dates) {
        return Err(ca("consensus opinions must be newest-first"));
    }
    if !newest_first(&periods) {
        return Err(ca("consensus recommendations must be newest-first"));
    }
    if bad_sources(&sources)? {
        return Err(ca("consensus sources must be unique non-empty strings"));
    }
    for name in ["latest_date", "target_latest_date", "target_oldest_date"] {
        if !is_none(doc.get(name)) {
            calendar_date(doc.get(name), &format!("consensus {name}"))?;
        }
    }
    // `raw.get("changed_count", 0)`.
    if doc.contains_key("changed_count") && !count_ok(doc.get("changed_count")) {
        return Err(ca("consensus changed_count must be a non-negative integer"));
    }
    for name in [
        "target_firm_count",
        "recency_window_days",
        "adopted_target_firm_count",
        "history_target_firm_count",
        "firm_count",
        "target_price_sample",
    ] {
        if !is_none(doc.get(name)) && !count_ok(doc.get(name)) {
            return Err(ca(format!(
                "consensus {name} must be a non-negative integer"
            )));
        }
    }
    optional_text(
        doc.get("target_summary_revision"),
        "consensus target_summary_revision",
    )?;
    if let Some(adopted) = strict_int(doc.get("adopted_target_firm_count"))
        && strict_int(doc.get("target_price_sample")).is_none_or(|sample| adopted > sample)
    {
        return Err(ca("adopted target firms must not exceed adopted samples"));
    }
    for name in [
        "target_price_avg",
        "target_price_median",
        "target_price_high",
        "target_price_low",
    ] {
        positive(doc.get(name), &format!("consensus {name}"))?;
    }
    finite(
        doc.get("aggregate_opinion_score"),
        "consensus aggregate_opinion_score",
    )?;
    if let (Some(low), Some(high)) = (
        number(doc.get("target_price_low")),
        number(doc.get("target_price_high")),
    ) && low > high
    {
        return Err(ca("consensus target_price_low must not exceed high"));
    }
    if truthy(doc.get("targets_stale")) && !is_none(doc.get("target_price_avg")) {
        return Err(ca(
            "consensus targets_stale must not carry target price statistics",
        ));
    }
    Ok(revision)
}

// ── investor flow ──────────────────────────────────────────────────────────────────────────

/// `InvestorFlowRow.from_dict` + `__post_init__` → its `date`.
fn investor_flow_row(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "investor flow row must be an object")?;
    let date = calendar_date(doc.get("date"), "investor flow date")?;
    positive(doc.get("close"), "investor flow close")?;
    finite(doc.get("volume"), "investor flow volume")?;
    finite(doc.get("trade_value"), "investor flow trade_value")?;
    for name in INVESTOR_FLOW_METRICS {
        finite(doc.get(name), &format!("investor flow {name}"))?;
    }
    Ok(date)
}

/// `InvestorFlowSeries.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn investor_flow(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "investor_flow must be an object")?;
    let Some(rows) = doc.get("rows").and_then(Value::as_array) else {
        return Err(ca("investor flow rows must be an array"));
    };
    let dates = rows.iter().map(investor_flow_row).collect::<Py<Vec<_>>>()?;
    iso(doc.get("as_of"), "investor flow as_of")?;
    let revision = text(doc.get("source_revision"), "investor flow source_revision")?;
    text(doc.get("source"), "investor flow source")?;
    if dates.is_empty() {
        return Err(ca("investor flow series requires at least one row"));
    }
    if !strictly_ascending(&dates) {
        return Err(ca(
            "investor flow rows must be strictly ascending unique dates",
        ));
    }
    // `raw.get("value_unit", "KIS_TR_PBMN")`.
    if doc.contains_key("value_unit")
        && !in_text_set(doc.get("value_unit"), &["KIS_TR_PBMN", "KRW"])?
    {
        return Err(ca("unsupported investor flow value_unit"));
    }
    if doc.contains_key("qty_unit") && doc.get("qty_unit").and_then(Value::as_str) != Some("SHARES")
    {
        return Err(ca("unsupported investor flow qty_unit"));
    }
    Ok(revision)
}

// ── short flow ─────────────────────────────────────────────────────────────────────────────

/// `ShortSaleRow.from_dict` + `__post_init__` → its `date`.
fn short_sale_row(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "short sale row must be an object")?;
    let date = calendar_date(doc.get("date"), "short sale date")?;
    positive(doc.get("close"), "short sale close")?;
    positive(doc.get("short_avg_price"), "short sale short_avg_price")?;
    for name in [
        "short_qty",
        "short_value",
        "short_volume_ratio_pct",
        "short_value_ratio_pct",
        "accum_short_qty",
        "accum_short_ratio_pct",
        "volume",
        "trade_value",
    ] {
        if finite(doc.get(name), &format!("short sale {name}"))?.is_some_and(|v| v < 0.0) {
            return Err(ca(format!("short sale {name} must be non-negative")));
        }
    }
    Ok(date)
}

/// `LoanBalanceRow.from_dict` + `__post_init__` → its `date`.
fn loan_balance_row(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "loan balance row must be an object")?;
    let date = calendar_date(doc.get("date"), "loan balance date")?;
    positive(doc.get("close"), "loan balance close")?;
    finite(
        doc.get("balance_change_qty"),
        "loan balance balance_change_qty",
    )?;
    for name in ["new_qty", "redeem_qty", "balance_qty", "balance_value"] {
        if finite(doc.get(name), &format!("loan balance {name}"))?.is_some_and(|v| v < 0.0) {
            return Err(ca(format!("loan balance {name} must be non-negative")));
        }
    }
    Ok(date)
}

/// `raw.get(name, [])` of a short-flow row array (`None` = not an array).
fn rows_of<'a>(doc: &'a Map<String, Value>, name: &str) -> Option<&'a [Value]> {
    match doc.get(name) {
        None => Some(&[][..]),
        Some(Value::Array(items)) => Some(items.as_slice()),
        Some(_) => None,
    }
}

/// `ShortFlowSeries.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn short_flow(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "short_flow must be an object")?;
    let (Some(sale_rows), Some(loan_rows)) = (rows_of(doc, "sale_rows"), rows_of(doc, "loan_rows"))
    else {
        return Err(ca("short flow rows must be arrays"));
    };
    let sale = sale_rows
        .iter()
        .map(short_sale_row)
        .collect::<Py<Vec<_>>>()?;
    let loan = loan_rows
        .iter()
        .map(loan_balance_row)
        .collect::<Py<Vec<_>>>()?;
    let sources = tuple_or_empty(doc, "sources")?;
    iso(doc.get("as_of"), "short flow as_of")?;
    let revision = text(doc.get("source_revision"), "short flow source_revision")?;
    if sale.is_empty() && loan.is_empty() {
        return Err(ca("short flow series requires at least one row"));
    }
    for (label, dates) in [("sale", &sale), ("loan", &loan)] {
        if !strictly_ascending(dates) {
            return Err(ca(format!(
                "short flow {label}_rows must be strictly ascending unique dates"
            )));
        }
    }
    if bad_sources(&sources)? {
        return Err(ca("short flow sources must be unique non-empty strings"));
    }
    Ok(revision)
}

// ── credit balance ─────────────────────────────────────────────────────────────────────────

/// `CreditBalanceRow.from_dict` + `__post_init__` → its `date`.
fn credit_balance_row(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "credit balance row must be an object")?;
    let date = calendar_date(doc.get("date"), "credit balance date")?;
    if !is_none(doc.get("settlement_date")) {
        calendar_date(doc.get("settlement_date"), "credit balance settlement_date")?;
    }
    positive(doc.get("close"), "credit balance close")?;
    for name in [
        "loan_new_qty",
        "loan_redeem_qty",
        "loan_balance_qty",
        "loan_new_amount",
        "loan_redeem_amount",
        "loan_balance_amount",
        "loan_balance_ratio_pct",
        "loan_offer_ratio_pct",
        "short_loan_new_qty",
        "short_loan_redeem_qty",
        "short_loan_balance_qty",
        "short_loan_balance_ratio_pct",
        "short_loan_offer_ratio_pct",
    ] {
        if finite(doc.get(name), &format!("credit balance {name}"))?.is_some_and(|v| v < 0.0) {
            return Err(ca(format!("credit balance {name} must be non-negative")));
        }
    }
    Ok(date)
}

/// `CreditBalanceSeries.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn credit_balance(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "credit_balance must be an object")?;
    let Some(rows) = doc.get("rows").and_then(Value::as_array) else {
        return Err(ca("credit balance rows must be an array"));
    };
    let dates = rows
        .iter()
        .map(credit_balance_row)
        .collect::<Py<Vec<_>>>()?;
    iso(doc.get("as_of"), "credit balance as_of")?;
    let revision = text(doc.get("source_revision"), "credit balance source_revision")?;
    text(doc.get("source"), "credit balance source")?;
    if dates.is_empty() {
        return Err(ca("credit balance series requires at least one row"));
    }
    if !strictly_ascending(&dates) {
        return Err(ca(
            "credit balance rows must be strictly ascending unique dates",
        ));
    }
    // `raw.get("amount_unit", "KIS_RAW")`.
    if doc.contains_key("amount_unit")
        && doc.get("amount_unit").and_then(Value::as_str) != Some("KIS_RAW")
    {
        return Err(ca("unsupported credit balance amount_unit"));
    }
    Ok(revision)
}
