//! `DerivedMetrics` (with `DrawdownFromHigh`, `PreferredSpread`, `MarketCapStanding`) and
//! `PiotroskiSnapshot` — each `from_dict` + `__post_init__`.

use serde_json::{Map, Value};
use stock_lake::analysis_schema::PIOTROSKI_CRITERIA;

use super::py::{
    Py, any_blank, ca, calendar_date, finite, in_text_set, is_none, iso, nonblank, number, object,
    optional_text, positive, py_tuple, strict_int, text, truthy, type_error,
};

/// `PIOTROSKI_MAX_SCORE`.
const PIOTROSKI_MAX_SCORE: i128 = 9;
/// The derived blocks, in the check's order.
const BLOCKS: [&str; 3] = ["drawdown", "preferred_spread", "market_cap"];

/// `tuple(item) if isinstance(item, (list, tuple)) else item` — `Some(parts)` for a pair-like item.
fn as_tuple(item: &Value) -> Option<&[Value]> {
    item.as_array().map(Vec::as_slice)
}

/// A `(text, text)` pair of non-blank `str`s.
fn text_pair(item: &Value) -> Option<(&str, &str)> {
    match as_tuple(item)? {
        [a, b] => Some((nonblank(Some(a))?, nonblank(Some(b))?)),
        _ => None,
    }
}

/// `DrawdownFromHigh.from_dict` + `__post_init__`.
fn drawdown(raw: &Value) -> Py<()> {
    let doc = object(Some(raw), "drawdown must be an object")?;
    if !strict_int(doc.get("lookback_bars")).is_some_and(|bars| bars >= 1) {
        return Err(ca("lookback_bars must be a positive integer"));
    }
    let mut dates: Vec<&str> = Vec::with_capacity(4);
    for name in [
        "window_start_date",
        "window_end_date",
        "peak_close_date",
        "peak_high_date",
    ] {
        dates.push(calendar_date(doc.get(name), &format!("drawdown {name}"))?);
    }
    let (start, end) = (dates[0], dates[1]);
    if start > end {
        return Err(ca(
            "drawdown window_start_date must not follow window_end_date",
        ));
    }
    for (name, day) in [("peak_close_date", dates[2]), ("peak_high_date", dates[3])] {
        if !(start <= day && day <= end) {
            return Err(ca(format!("drawdown {name} must fall inside the window")));
        }
    }
    for name in ["price", "peak_close", "peak_high"] {
        positive(doc.get(name), &format!("drawdown {name}"))?;
    }
    match (number(doc.get("peak_high")), number(doc.get("peak_close"))) {
        (Some(high), Some(close)) if high < close => {
            return Err(ca("peak_high must not be below peak_close"));
        }
        (Some(_), Some(_)) => {}
        _ => return Err(type_error("'<' not supported between instances")),
    }
    for name in ["drawdown_from_close_pct", "drawdown_from_high_pct"] {
        finite(doc.get(name), &format!("drawdown {name}"))?;
    }
    // `raw.get("peak_scope", PEAK_SCOPE_LOOKBACK_WINDOW)`.
    let scope_ok = match doc.get("peak_scope") {
        None => true,
        found => in_text_set(found, &["LOOKBACK_WINDOW"])?,
    };
    if !scope_ok {
        return Err(ca("drawdown peak_scope must be one of ['LOOKBACK_WINDOW']"));
    }
    Ok(())
}

/// `PreferredSpread.from_dict` + `__post_init__`.
fn preferred_spread(raw: &Value) -> Py<()> {
    let doc = object(Some(raw), "preferred_spread must be an object")?;
    let mut names: Vec<&str> = Vec::with_capacity(4);
    for name in [
        "common_symbol",
        "preferred_symbol",
        "preferred_name",
        "source",
    ] {
        names.push(text(doc.get(name), &format!("preferred spread {name}"))?);
    }
    if names[0] == names[1] {
        return Err(ca("preferred symbol must differ from the common symbol"));
    }
    positive(doc.get("common_price"), "preferred spread common_price")?;
    positive(
        doc.get("preferred_price"),
        "preferred spread preferred_price",
    )?;
    iso(
        doc.get("preferred_price_as_of"),
        "preferred spread preferred_price_as_of",
    )?;
    finite(doc.get("discount_pct"), "preferred spread discount_pct")?;
    if !strict_int(doc.get("candidate_count")).is_some_and(|count| count >= 1) {
        return Err(ca("preferred spread candidate_count must be positive"));
    }
    Ok(())
}

/// `MarketCapStanding.from_dict` + `__post_init__`.
fn market_cap(raw: &Value) -> Py<()> {
    let doc = object(Some(raw), "market_cap must be an object")?;
    positive(doc.get("market_cap_krw"), "market cap market_cap_krw")?;
    text(
        doc.get("market_cap_revision"),
        "market cap market_cap_revision",
    )?;
    optional_text(doc.get("sector"), "market cap sector")?;
    optional_text(doc.get("rank_blank_reason"), "market cap rank_blank_reason")?;
    optional_text(doc.get("rank_asof"), "market cap rank_asof")?;
    for name in ["sector_rank", "sector_peer_count"] {
        if !is_none(doc.get(name)) && !strict_int(doc.get(name)).is_some_and(|v| v >= 1) {
            return Err(ca(format!("market cap {name} must be a positive integer")));
        }
    }
    let rank = strict_int(doc.get("sector_rank"));
    let count = strict_int(doc.get("sector_peer_count"));
    if rank.is_some() || count.is_some() {
        let (Some(rank), Some(count)) = (rank, count) else {
            return Err(ca(
                "sector rank and peer count must be all present or absent",
            ));
        };
        if rank > count {
            return Err(ca("sector_rank must not exceed sector_peer_count"));
        }
        if !truthy(doc.get("rank_asof")) {
            return Err(ca("sector rank requires rank_asof"));
        }
    } else if is_none(doc.get("rank_blank_reason")) {
        return Err(ca("missing sector rank requires rank_blank_reason"));
    }
    Ok(())
}

/// A checked `DerivedMetrics` as the analysis reads it.
pub(crate) struct Derived<'a> {
    /// `source_revision`.
    pub(crate) source_revision: &'a str,
    /// `bar_revision`.
    pub(crate) bar_revision: &'a str,
    /// `drawdown` (checked).
    pub(crate) drawdown: Option<&'a Map<String, Value>>,
}

/// `DerivedMetrics.from_dict` + `__post_init__`.
pub(crate) fn derived_metrics(raw: &Value) -> Py<Derived<'_>> {
    let doc = object(Some(raw), "derived_metrics must be an object")?;
    // `raw.get("blank_reasons") or []`, checked before the blocks are parsed.
    let blank: &[Value] = match doc.get("blank_reasons") {
        Some(Value::Array(items)) => items,
        found if !truthy(found) => &[],
        _ => return Err(ca("derived metrics blank_reasons must be an array")),
    };
    let parsed: [Option<&Value>; 3] = BLOCKS.map(|name| doc.get(name).filter(|v| !v.is_null()));
    if let Some(found) = parsed[0] {
        drawdown(found)?;
    }
    if let Some(found) = parsed[1] {
        preferred_spread(found)?;
    }
    if let Some(found) = parsed[2] {
        market_cap(found)?;
    }
    iso(doc.get("as_of"), "derived metrics as_of")?;
    let source_revision = text(
        doc.get("source_revision"),
        "derived metrics source_revision",
    )?;
    let bar_revision = text(doc.get("bar_revision"), "derived metrics bar_revision")?;
    let mut blocks: Vec<&str> = Vec::with_capacity(blank.len());
    for item in blank {
        let Some((block, _)) = text_pair(item) else {
            return Err(ca(
                "derived metrics blank_reasons must be (block, reason) string pairs",
            ));
        };
        blocks.push(block);
    }
    if blocks
        .iter()
        .enumerate()
        .any(|(i, block)| blocks[..i].contains(block))
    {
        return Err(ca("derived metrics blank_reasons blocks must be unique"));
    }
    for (name, found) in BLOCKS.iter().zip(parsed) {
        if found.is_none() && !blocks.contains(name) {
            return Err(ca(format!(
                "derived metrics {name} is absent without a blank_reason"
            )));
        }
        if found.is_some() && blocks.contains(name) {
            return Err(ca(format!(
                "derived metrics {name} is present but also carries a blank_reason"
            )));
        }
    }
    Ok(Derived {
        source_revision,
        bar_revision,
        drawdown: parsed[0].and_then(Value::as_object),
    })
}

// ── Piotroski ──────────────────────────────────────────────────────────────────────────────

/// `PiotroskiSnapshot.from_dict` + `__post_init__` → the stored section.
pub(crate) fn piotroski(raw: &Value) -> Py<&Map<String, Value>> {
    let doc = object(Some(raw), "piotroski must be an object")?;
    let components: &[Value] = match doc.get("components") {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(_) => return Err(ca("piotroski components must be an array")),
    };
    for name in ["missing_components", "component_reasons"] {
        if doc.contains_key(name) && !doc.get(name).is_some_and(Value::is_array) {
            return Err(ca(format!("piotroski {name} must be an array")));
        }
    }
    let missing: Vec<Value> = match doc.get("missing_components") {
        Some(found) => py_tuple(found)?,
        None => Vec::new(),
    };
    let reasons: Vec<Value> = match doc.get("component_reasons") {
        Some(found) => py_tuple(found)?,
        None => Vec::new(),
    };
    for name in ["f_score", "coverage"] {
        if !strict_int(doc.get(name)).is_some_and(|v| (0..=PIOTROSKI_MAX_SCORE).contains(&v)) {
            return Err(ca(format!(
                "piotroski {name} must be an integer within [0, {PIOTROSKI_MAX_SCORE}]"
            )));
        }
    }
    let f_score = strict_int(doc.get("f_score")).unwrap_or_default();
    let coverage = strict_int(doc.get("coverage")).unwrap_or_default();
    if f_score > coverage {
        return Err(ca("piotroski f_score cannot exceed coverage"));
    }
    let mut texts: Vec<&str> = Vec::with_capacity(4);
    for name in [
        "source",
        "fundamentals_revision",
        "current_period",
        "prior_period",
    ] {
        texts.push(text(doc.get(name), &format!("piotroski {name}"))?);
    }
    if texts[2] == texts[3] {
        return Err(ca("piotroski periods must differ"));
    }
    // `raw.get("cfo_proxy_used", False)`.
    if !matches!(doc.get("cfo_proxy_used"), None | Some(Value::Bool(_))) {
        return Err(ca("piotroski cfo_proxy_used must be boolean"));
    }
    let mut pairs: Vec<(&str, bool)> = Vec::with_capacity(components.len());
    for item in components {
        match as_tuple(item) {
            Some([Value::String(name), Value::Bool(ok)])
                if !crate::py_compat::py_strip(name).is_empty() =>
            {
                pairs.push((name.as_str(), *ok));
            }
            _ => {
                return Err(ca("piotroski components must be (name, bool) pairs"));
            }
        }
    }
    let names: Vec<&str> = pairs.iter().map(|(name, _)| *name).collect();
    if names
        .iter()
        .enumerate()
        .any(|(i, name)| names[..i].contains(name))
    {
        return Err(ca("piotroski component names must be unique"));
    }
    let missing_texts: Vec<&str> = missing.iter().filter_map(Value::as_str).collect();
    if any_blank(&missing)
        || missing_texts
            .iter()
            .enumerate()
            .any(|(i, name)| missing_texts[..i].contains(name))
    {
        return Err(ca(
            "piotroski missing_components must be unique non-empty strings",
        ));
    }
    let met = i128::try_from(pairs.iter().filter(|(_, ok)| *ok).count()).unwrap_or(i128::MAX);
    if !pairs.is_empty() && met != f_score {
        return Err(ca("piotroski components do not add up to f_score"));
    }
    let prior = doc.get("prior_fundamentals_revision");
    if !is_none(prior) {
        text(prior, "piotroski prior_fundamentals_revision")?;
    }
    let rule = doc.get("rule_version");
    if !is_none(rule) {
        let basis_ok = in_text_set(
            doc.get("period_basis"),
            &[
                "REPORTED_ACCOUNT_DURATIONS",
                "PARTIAL_ACCOUNT_DURATIONS",
                "LEGACY_UNVERIFIED_ACCOUNT_PERIODS",
            ],
        );
        let unsupported = rule.and_then(Value::as_str) != Some(crate::piotroski::RULE_VERSION)
            || is_none(prior)
            || !basis_ok?;
        if unsupported {
            return Err(ca("unsupported piotroski period validation"));
        }
        let same_set = names.len() == PIOTROSKI_CRITERIA.len()
            && PIOTROSKI_CRITERIA
                .iter()
                .all(|criterion| names.contains(criterion));
        let missing_known = missing_texts.iter().all(|name| names.contains(name));
        let covered =
            i128::try_from(names.len() - missing_texts.len().min(names.len())).unwrap_or(i128::MAX);
        if !same_set
            || !missing_known
            || coverage != covered
            || pairs
                .iter()
                .any(|(name, ok)| *ok && missing_texts.contains(name))
        {
            return Err(ca("piotroski availability differs from component coverage"));
        }
    } else if !is_none(doc.get("period_basis")) || !reasons.is_empty() || !is_none(prior) {
        return Err(ca("piotroski period metadata requires a rule version"));
    }
    let mut reason_names: Vec<&str> = Vec::with_capacity(reasons.len());
    let reasons_differ = "piotroski component reasons differ from exclusions";
    for item in &reasons {
        match as_tuple(item) {
            Some([Value::String(name), Value::String(reason)])
                if !crate::py_compat::py_strip(reason).is_empty() =>
            {
                reason_names.push(name.as_str());
            }
            _ => return Err(ca(reasons_differ)),
        }
    }
    let distinct = reason_names
        .iter()
        .enumerate()
        .all(|(i, name)| !reason_names[..i].contains(name));
    let same_as_missing = reason_names.iter().all(|name| missing_texts.contains(name))
        && missing_texts.iter().all(|name| reason_names.contains(name));
    if !distinct || (!is_none(rule) && !same_as_missing) {
        return Err(ca(reasons_differ));
    }
    Ok(doc)
}
