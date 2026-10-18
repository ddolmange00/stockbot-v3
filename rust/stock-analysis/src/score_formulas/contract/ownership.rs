//! The ownership sections: `GovernanceEvents` (`InsiderTrade`, `MajorHolderChange`,
//! `TreasuryEvent`, `DilutionEvent`, `RepurchasePeriod`, `DilutionProxy`),
//! `InstitutionalOwnershipSnapshot` (`InstitutionalManagerHolding`, `InstitutionalManagerChange`)
//! and `UpcomingEarningsEvent` — each `from_dict` + `__post_init__`.

use serde_json::{Map, Value};

use super::py::{
    Py, any_blank, ca, calendar_date, finite, has_duplicates, in_text_set, is_none, isclose, iso,
    nonblank, number, object, optional_text, py_int, py_tuple, text, truthy, tuple_or_empty,
    type_error,
};

/// `GovernanceEvents._AXES`.
const AXES: [&str; 4] = [
    "insider_trades",
    "major_holders",
    "treasury_events",
    "dilution_events",
];

/// A non-negative finite amount (`_finite`, then `< 0` refused with `message`).
fn non_negative(value: Option<&Value>, name: &str, message: String) -> Py<Option<f64>> {
    let found = finite(value, name)?;
    if found.is_some_and(|x| x < 0.0) {
        return Err(ca(message));
    }
    Ok(found)
}

/// `value is not None and _calendar_date(value, name)`.
fn optional_date(value: Option<&Value>, name: &str) -> Py<()> {
    if !is_none(value) {
        calendar_date(value, name)?;
    }
    Ok(())
}

// ── governance events ──────────────────────────────────────────────────────────────────────

/// `InsiderTrade.from_dict` + `__post_init__` → its `filed_date`.
fn insider_trade(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "insider trade must be an object")?;
    let filed = calendar_date(doc.get("filed_date"), "insider trade filed_date")?;
    text(doc.get("receipt_no"), "insider trade receipt_no")?;
    text(doc.get("reporter"), "insider trade reporter")?;
    for name in ["officer_role", "registration", "major_shareholder"] {
        optional_text(doc.get(name), &format!("insider trade {name}"))?;
    }
    for name in [
        "shares_after",
        "shares_change",
        "ownership_pct",
        "ownership_change_pct",
        "transaction_price",
    ] {
        finite(doc.get(name), &format!("insider trade {name}"))?;
    }
    optional_date(
        doc.get("transaction_date"),
        "insider trade transaction_date",
    )?;
    for name in ["transaction_code", "security_title"] {
        optional_text(doc.get(name), &format!("insider trade {name}"))?;
    }
    let nature = doc.get("ownership_nature");
    if !is_none(nature) && !in_text_set(nature, &["DIRECT", "INDIRECT"])? {
        return Err(ca(
            "insider trade ownership_nature must be DIRECT or INDIRECT",
        ));
    }
    if !is_none(doc.get("derivative")) && !matches!(doc.get("derivative"), Some(Value::Bool(_))) {
        return Err(ca("insider trade derivative must be boolean"));
    }
    Ok(filed)
}

/// `MajorHolderChange.from_dict` + `__post_init__` → its `filed_date`.
fn major_holder(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "major holder change must be an object")?;
    let filed = calendar_date(doc.get("filed_date"), "major holder filed_date")?;
    text(doc.get("receipt_no"), "major holder receipt_no")?;
    text(doc.get("reporter"), "major holder reporter")?;
    for name in [
        "report_type",
        "reason",
        "cusip",
        "security_title",
        "previous_accession",
        "rule",
    ] {
        optional_text(doc.get(name), &format!("major holder {name}"))?;
    }
    for name in [
        "shares",
        "shares_change",
        "holding_pct",
        "holding_pct_change",
        "contract_shares",
        "contract_pct",
        "sole_voting_power",
        "shared_voting_power",
        "sole_dispositive_power",
        "shared_dispositive_power",
    ] {
        finite(doc.get(name), &format!("major holder {name}"))?;
    }
    optional_date(doc.get("event_date"), "major holder event_date")?;
    let cik = doc.get("issuer_cik");
    if !is_none(cik) && !py_int(cik).is_some_and(|cik| cik > 0) {
        return Err(ca("major holder issuer_cik must be positive integer"));
    }
    Ok(filed)
}

/// `TreasuryEvent.from_dict` + `__post_init__` → its `filed_date`.
fn treasury_event(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "treasury event must be an object")?;
    if !in_text_set(doc.get("kind"), &["ACQUISITION", "DISPOSAL"])? {
        return Err(ca(
            "treasury kind must be one of ['ACQUISITION', 'DISPOSAL']",
        ));
    }
    let filed = calendar_date(doc.get("filed_date"), "treasury filed_date")?;
    text(doc.get("receipt_no"), "treasury receipt_no")?;
    for name in ["common_shares", "preferred_shares", "amount_krw"] {
        non_negative(
            doc.get(name),
            &format!("treasury {name}"),
            format!("treasury {name} must be non-negative"),
        )?;
    }
    for name in ["decided_date", "period_start", "period_end"] {
        optional_date(doc.get(name), &format!("treasury {name}"))?;
    }
    for name in ["purpose", "method"] {
        optional_text(doc.get(name), &format!("treasury {name}"))?;
    }
    Ok(filed)
}

/// `DilutionEvent.from_dict` + `__post_init__` → its `filed_date`.
fn dilution_event(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "dilution event must be an object")?;
    if !in_text_set(
        doc.get("kind"),
        &["CONVERTIBLE_BOND", "WARRANT_BOND", "RIGHTS_OFFERING"],
    )? {
        return Err(ca(
            "dilution kind must be one of ['CONVERTIBLE_BOND', 'RIGHTS_OFFERING', 'WARRANT_BOND']",
        ));
    }
    let filed = calendar_date(doc.get("filed_date"), "dilution filed_date")?;
    text(doc.get("receipt_no"), "dilution receipt_no")?;
    for name in [
        "new_shares",
        "shares_vs_total_pct",
        "conversion_price",
        "refix_floor_price",
        "face_amount_krw",
    ] {
        non_negative(
            doc.get(name),
            &format!("dilution {name}"),
            format!("dilution {name} must be non-negative"),
        )?;
    }
    // `bool(raw.get("refix", False))`.
    if !is_none(doc.get("refix_floor_price")) && !truthy(doc.get("refix")) {
        return Err(ca("dilution refix_floor_price requires refix=True"));
    }
    optional_date(doc.get("decided_date"), "dilution decided_date")?;
    for name in ["issue_method", "security_kind", "funding_purpose"] {
        optional_text(doc.get(name), &format!("dilution {name}"))?;
    }
    Ok(filed)
}

/// The three dates of a period row (`start`, `end`, `filed`), each `_calendar_date`-checked.
fn period_dates<'a>(doc: &'a Map<String, Value>, label: &str) -> Py<[&'a str; 3]> {
    let start = calendar_date(doc.get("period_start"), &format!("{label} period_start"))?;
    let end = calendar_date(doc.get("period_end"), &format!("{label} period_end"))?;
    let filed = calendar_date(doc.get("filed_date"), &format!("{label} filed_date"))?;
    Ok([start, end, filed])
}

/// `RepurchasePeriod.from_dict` + `__post_init__` → its `filed_date`.
fn repurchase_period(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "repurchase period must be an object")?;
    let [start, end, filed] = period_dates(doc, "repurchase")?;
    if start > end {
        return Err(ca("repurchase period_start must not follow end"));
    }
    text(doc.get("accession_number"), "repurchase accession_number")?;
    // `cls(**{name: raw.get(name) ...})`: an absent currency is `None`, not the default.
    text(doc.get("currency"), "repurchase currency")?;
    let mut amounts = [None, None];
    for (i, name) in ["amount", "shares"].iter().enumerate() {
        amounts[i] = non_negative(
            doc.get(*name),
            &format!("repurchase {name}"),
            format!("repurchase {name} must be non-negative"),
        )?;
    }
    if amounts.iter().all(Option::is_none) {
        return Err(ca("repurchase requires amount or shares"));
    }
    for name in ["amount_tag", "shares_tag"] {
        optional_text(doc.get(name), &format!("repurchase {name}"))?;
    }
    Ok(filed)
}

/// `DilutionProxy.from_dict` + `__post_init__` → its `filed_date`.
fn dilution_proxy(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "dilution proxy must be an object")?;
    let [start, end, filed] = period_dates(doc, "dilution proxy")?;
    if start > end {
        return Err(ca("dilution proxy start must not follow end"));
    }
    text(
        doc.get("accession_number"),
        "dilution proxy accession_number",
    )?;
    for name in [
        "basic_weighted_average_shares",
        "diluted_weighted_average_shares",
        "incremental_dilutive_shares",
        "dilution_pct",
        "antidilutive_excluded_shares",
    ] {
        non_negative(
            doc.get(name),
            &format!("dilution proxy {name}"),
            format!("dilution proxy {name} must be non-negative"),
        )?;
    }
    match (
        number(doc.get("diluted_weighted_average_shares")),
        number(doc.get("basic_weighted_average_shares")),
    ) {
        (Some(diluted), Some(basic)) if diluted < basic => {
            Err(ca("diluted shares must not be below basic shares"))
        }
        (Some(_), Some(_)) => Ok(filed),
        _ => Err(type_error("'<' not supported between instances")),
    }
}

/// `raw.get(name) or []` of a governance axis → its rows, or why not.
fn axis_rows<'a>(doc: &'a Map<String, Value>, name: &str) -> Py<&'a [Value]> {
    match doc.get(name) {
        Some(Value::Array(items)) => Ok(items.as_slice()),
        found if !truthy(found) => Ok(&[]),
        _ => Err(ca(format!("governance {name} must be an array"))),
    }
}

/// `GovernanceEvents.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn governance(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "governance must be an object")?;
    let blank: &[Value] = match doc.get("blank_reasons") {
        Some(Value::Array(items)) => items,
        found if !truthy(found) => &[],
        _ => return Err(ca("governance blank_reasons must be an array")),
    };
    type Parser = fn(&Value) -> Py<&str>;
    let parsers: [(&str, Parser); 6] = [
        ("insider_trades", insider_trade),
        ("major_holders", major_holder),
        ("treasury_events", treasury_event),
        ("dilution_events", dilution_event),
        ("repurchase_periods", repurchase_period),
        ("dilution_proxies", dilution_proxy),
    ];
    let mut axes_dates: Vec<(&str, Vec<&str>)> = Vec::with_capacity(parsers.len());
    for (name, parser) in parsers {
        let rows = axis_rows(doc, name)?;
        axes_dates.push((name, rows.iter().map(parser).collect::<Py<Vec<_>>>()?));
    }
    let sources = tuple_or_empty(doc, "sources")?;
    iso(doc.get("as_of"), "governance as_of")?;
    let revision = text(doc.get("source_revision"), "governance source_revision")?;
    for (name, dates) in &axes_dates {
        if !dates.windows(2).all(|pair| pair[0] >= pair[1]) {
            return Err(ca(format!("governance {name} must be newest-first")));
        }
    }
    let start = doc.get("window_start");
    let end = doc.get("window_end");
    optional_date(start, "governance window_start")?;
    optional_date(end, "governance window_end")?;
    if let (Some(Value::String(start)), Some(Value::String(end))) = (start, end)
        && start > end
    {
        return Err(ca("governance window_start must not follow window_end"));
    }
    if any_blank(&sources) || has_duplicates(&sources)? {
        return Err(ca("governance sources must be unique non-empty"));
    }
    let mut axes: Vec<&str> = Vec::with_capacity(blank.len());
    for item in blank {
        let pair = item.as_array().map(Vec::as_slice);
        match pair {
            Some([axis, reason])
                if nonblank(Some(reason)).is_some() && nonblank(Some(axis)).is_some() =>
            {
                axes.push(axis.as_str().unwrap_or_default());
            }
            _ => {
                return Err(ca(
                    "governance blank_reasons must be (axis, reason) string pairs",
                ));
            }
        }
    }
    if axes
        .iter()
        .enumerate()
        .any(|(i, axis)| axes[..i].contains(axis))
    {
        return Err(ca("governance blank_reasons axes must be unique"));
    }
    if axes.iter().any(|axis| !AXES.contains(axis)) {
        return Err(ca(
            "governance blank_reasons axis must be one of ['insider_trades', 'major_holders', 'treasury_events', 'dilution_events']",
        ));
    }
    for (name, dates) in axes_dates.iter().take(AXES.len()) {
        let blanked = axes.contains(name);
        if !dates.is_empty() && blanked {
            return Err(ca(format!(
                "governance {name} has rows but also carries a blank_reason"
            )));
        }
        if dates.is_empty() && !blanked {
            return Err(ca(format!(
                "governance {name} is empty without a blank_reason"
            )));
        }
    }
    Ok(revision)
}

// ── institutional ownership ────────────────────────────────────────────────────────────────

/// `InstitutionalManagerHolding.from_dict` + `__post_init__` → its `reported_shares`.
fn manager_holding(raw: &Value) -> Py<Option<f64>> {
    let doc = object(Some(raw), "institutional manager must be an object")?;
    if !py_int(doc.get("manager_cik")).is_some_and(|cik| cik > 0) {
        return Err(ca("institutional manager_cik must be positive"));
    }
    text(doc.get("manager_name"), "institutional manager_name")?;
    let shares = non_negative(
        doc.get("reported_shares"),
        "institutional reported_shares",
        "institutional reported_shares must be non-negative".to_string(),
    )?;
    non_negative(
        doc.get("reported_value_usd"),
        "institutional reported_value_usd",
        "institutional reported_value_usd must be non-negative".to_string(),
    )?;
    Ok(shares)
}

/// `InstitutionalManagerChange.from_dict` + `__post_init__` → its `shares_change`.
fn manager_change(raw: &Value) -> Py<f64> {
    let doc = object(Some(raw), "institutional manager change must be an object")?;
    if !py_int(doc.get("manager_cik")).is_some_and(|cik| cik > 0) {
        return Err(ca("institutional change manager_cik must be positive"));
    }
    text(doc.get("manager_name"), "institutional change manager_name")?;
    let current = finite(
        doc.get("current_shares"),
        "institutional change current_shares",
    )?;
    let previous = finite(
        doc.get("previous_shares"),
        "institutional change previous_shares",
    )?;
    let change = finite(
        doc.get("shares_change"),
        "institutional change shares_change",
    )?;
    let pct = finite(
        doc.get("shares_change_pct"),
        "institutional change shares_change_pct",
    )?;
    let (Some(current), Some(previous), Some(change)) = (current, previous, change) else {
        return Err(ca("institutional change shares are required"));
    };
    if current < 0.0 || previous < 0.0 {
        return Err(ca(
            "institutional change position shares must be non-negative",
        ));
    }
    if !isclose(change, current - previous, 1e-9, 1e-6) {
        return Err(ca(
            "institutional shares_change must equal current minus previous",
        ));
    }
    if !in_text_set(
        doc.get("status"),
        &["NEW", "INCREASED", "REDUCED", "EXITED"],
    )? {
        return Err(ca("unknown institutional change status"));
    }
    let expected = if previous == 0.0 && current > 0.0 {
        "NEW"
    } else if previous > 0.0 && current == 0.0 {
        "EXITED"
    } else if change > 0.0 {
        "INCREASED"
    } else {
        "REDUCED"
    };
    if doc.get("status").and_then(Value::as_str) != Some(expected) || change == 0.0 {
        return Err(ca(
            "institutional change status does not match position change",
        ));
    }
    if previous == 0.0 && pct.is_some() {
        return Err(ca(
            "new institutional positions must not fabricate a percentage change",
        ));
    }
    if previous > 0.0 {
        let expected_pct = change / previous * 100.0;
        if !pct.is_some_and(|pct| isclose(pct, expected_pct, 1e-9, 1e-6)) {
            return Err(ca(
                "institutional shares_change_pct does not match prior shares",
            ));
        }
    }
    Ok(change)
}

/// `raw.get(name) or []` of a manager array (`None` = not an array).
fn manager_rows<'a>(doc: &'a Map<String, Value>, name: &str) -> Option<&'a [Value]> {
    match doc.get(name) {
        Some(Value::Array(items)) => Some(items.as_slice()),
        found if !truthy(found) => Some(&[][..]),
        _ => None,
    }
}

/// `str(value)` of a stored value.
fn py_str(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => super::py::repr(Some(other)),
    }
}

/// `InstitutionalOwnershipSnapshot.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn institutional_ownership(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "institutional ownership must be an object")?;
    let (Some(rows), Some(increases), Some(decreases)) = (
        manager_rows(doc, "top_managers"),
        manager_rows(doc, "top_increases"),
        manager_rows(doc, "top_decreases"),
    ) else {
        return Err(ca("institutional manager rows must be arrays"));
    };
    let holdings = rows.iter().map(manager_holding).collect::<Py<Vec<_>>>()?;
    let ups = increases
        .iter()
        .map(manager_change)
        .collect::<Py<Vec<_>>>()?;
    let downs = decreases
        .iter()
        .map(manager_change)
        .collect::<Py<Vec<_>>>()?;
    // `tuple(str(period) for period in raw.get("withheld_periods") or ())`.
    let withheld: Vec<String> = match doc.get("withheld_periods") {
        found if !truthy(found) => Vec::new(),
        Some(found) => py_tuple(found)?.iter().map(py_str).collect(),
        None => Vec::new(),
    };
    let report = calendar_date(doc.get("report_period"), "institutional report_period")?;
    for period in &withheld {
        calendar_date(
            Some(&Value::String(period.clone())),
            "institutional withheld_period",
        )?;
    }
    iso(
        doc.get("published_through"),
        "institutional published_through",
    )?;
    text(doc.get("cusip"), "institutional cusip")?;
    let revision = text(doc.get("source_revision"), "institutional source_revision")?;
    if !py_int(doc.get("manager_count")).is_some_and(|count| count >= 0) {
        return Err(ca("institutional manager_count must be non-negative"));
    }
    let shares = finite(doc.get("reported_shares"), "institutional reported_shares")?;
    let value = finite(
        doc.get("reported_value_usd"),
        "institutional reported_value_usd",
    )?;
    if !shares.is_some_and(|shares| shares >= 0.0) || value.is_some_and(|value| value < 0.0) {
        return Err(ca("institutional totals must be non-negative"));
    }
    if holdings.len() > 1 {
        let mut ordered = true;
        for pair in holdings.windows(2) {
            let (Some(a), Some(b)) = (pair[0], pair[1]) else {
                return Err(type_error("'<' not supported between instances"));
            };
            ordered &= a >= b;
        }
        if !ordered {
            return Err(ca("institutional top_managers must be shares-desc"));
        }
    }
    optional_text(doc.get("quality_note"), "institutional quality_note")?;
    // `raw.get("cadence", "QUARTERLY")`.
    if doc.contains_key("cadence")
        && doc.get("cadence").and_then(Value::as_str) != Some("QUARTERLY")
    {
        return Err(ca("institutional cadence must be QUARTERLY"));
    }
    if !is_none(doc.get("previous_report_period")) {
        let previous = calendar_date(
            doc.get("previous_report_period"),
            "institutional previous_report_period",
        )?;
        if previous >= report {
            return Err(ca(
                "institutional previous period must precede current period",
            ));
        }
    }
    if !is_none(doc.get("previous_published_through")) {
        iso(
            doc.get("previous_published_through"),
            "institutional previous_published_through",
        )?;
    }
    for name in ["previous_manager_count", "comparison_manager_count"] {
        if !is_none(doc.get(name)) && !py_int(doc.get(name)).is_some_and(|count| count >= 0) {
            return Err(ca(format!(
                "institutional {name} must be a non-negative integer"
            )));
        }
    }
    if finite(
        doc.get("comparison_coverage_pct"),
        "institutional comparison_coverage_pct",
    )?
    .is_some_and(|coverage| !(0.0..=100.0).contains(&coverage))
    {
        return Err(ca(
            "institutional comparison coverage must be between 0 and 100",
        ));
    }
    let current = finite(
        doc.get("comparable_current_shares"),
        "institutional comparable_current_shares",
    )?;
    let previous = finite(
        doc.get("comparable_previous_shares"),
        "institutional comparable_previous_shares",
    )?;
    let change = finite(
        doc.get("comparable_shares_change"),
        "institutional comparable_shares_change",
    )?;
    let pct = finite(
        doc.get("comparable_shares_change_pct"),
        "institutional comparable_shares_change_pct",
    )?;
    if current.is_some() || previous.is_some() || change.is_some() || pct.is_some() {
        let (Some(current), Some(previous), Some(change)) = (current, previous, change) else {
            return Err(ca(
                "institutional comparable totals must be supplied together",
            ));
        };
        if current < 0.0 || previous < 0.0 {
            return Err(ca("institutional comparable totals must be non-negative"));
        }
        if !isclose(change, current - previous, 1e-9, 1e-6) {
            return Err(ca(
                "institutional comparable change must equal current minus previous",
            ));
        }
        if previous == 0.0 && pct.is_some() {
            return Err(ca(
                "institutional comparable percentage needs a non-zero prior total",
            ));
        }
        if previous > 0.0
            && !pct.is_some_and(|pct| isclose(pct, change / previous * 100.0, 1e-9, 1e-6))
        {
            return Err(ca(
                "institutional comparable percentage does not match totals",
            ));
        }
    }
    if ups.iter().any(|change| *change <= 0.0) {
        return Err(ca("institutional increases must be positive"));
    }
    if downs.iter().any(|change| *change >= 0.0) {
        return Err(ca("institutional decreases must be negative"));
    }
    if !ups.windows(2).all(|pair| pair[0] >= pair[1]) {
        return Err(ca("institutional increases must be change-desc"));
    }
    if !downs.windows(2).all(|pair| pair[0] <= pair[1]) {
        return Err(ca("institutional decreases must be change-asc"));
    }
    Ok(revision)
}

/// `UpcomingEarningsEvent.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn upcoming_earnings(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "upcoming earnings must be an object")?;
    calendar_date(doc.get("event_date"), "earnings event_date")?;
    iso(doc.get("observed_at"), "earnings observed_at")?;
    let revision = text(doc.get("source_revision"), "earnings source_revision")?;
    let hour = doc.get("hour");
    if !is_none(hour) && !in_text_set(hour, &["bmo", "amc", "dmh"])? {
        return Err(ca("unknown earnings event hour"));
    }
    finite(doc.get("eps_estimate"), "earnings eps_estimate")?;
    if finite(doc.get("revenue_estimate"), "earnings revenue_estimate")?.is_some_and(|v| v < 0.0) {
        return Err(ca("earnings revenue_estimate must be non-negative"));
    }
    Ok(revision)
}
