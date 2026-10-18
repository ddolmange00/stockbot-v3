//! The document arrays' items: `AnalysisFact` (business facts), `DisclosureFact` with its
//! `FilingFinding`s and `FilingDigest`, and `NewsFact` — each `from_dict` + `__post_init__`.

use serde_json::{Map, Value};

use super::py::{
    Py, any_blank, ca, in_text_set, is_none, iso, object, optional_text, text, type_error,
    type_name,
};

/// `_RISK_LEVELS`.
pub(crate) const RISK_LEVELS: [&str; 5] = ["INFO", "CAUTION", "RISK", "CRITICAL", "UNKNOWN"];

/// `len(value)` of a stored value (a `str`'s characters); `None` = it has no length (`TypeError`).
pub(crate) fn py_len(value: &Value) -> Option<usize> {
    match value {
        Value::String(text) => Some(text.chars().count()),
        Value::Array(items) => Some(items.len()),
        Value::Object(map) => Some(map.len()),
        _ => None,
    }
}

/// The `TypeError` of an operation a value of this type does not support.
fn unsupported(value: &Value) -> super::py::Fail {
    type_error(format!(
        "operation not supported on '{}'",
        type_name(Some(value))
    ))
}

/// `value.startswith(("https://", "http://"))` of a checked text.
pub(crate) fn http(text: &str) -> bool {
    text.starts_with("https://") || text.starts_with("http://")
}

/// `tuple(raw.get(name, ())) if isinstance(raw.get(name, ()), list) else raw.get(name, ())` →
/// `Some(items)` when that is a tuple (an array, or `()` for an absent key), `None` when the stored
/// value is kept as it is (and is no tuple).
pub(crate) fn listed<'a>(raw: &'a Map<String, Value>, name: &str) -> Option<&'a [Value]> {
    match raw.get(name) {
        None => Some(&[][..]),
        Some(Value::Array(items)) => Some(items.as_slice()),
        Some(_) => None,
    }
}

/// The items of a checked text tuple hold no repeat.
pub(crate) fn unique_texts(items: &[Value]) -> bool {
    items
        .iter()
        .enumerate()
        .all(|(i, item)| !items[..i].contains(item))
}

/// A text tuple: `Some(items)` of non-blank `str`s, or `Err(message)`.
fn text_tuple<'a>(items: Option<&'a [Value]>, message: &str) -> Py<&'a [Value]> {
    match items {
        Some(items) if !any_blank(items) => Ok(items),
        _ => Err(ca(message)),
    }
}

/// `AnalysisFact.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn business_fact(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "business fact must be an object")?;
    text(doc.get("text"), "fact text")?;
    let revision = text(doc.get("source_revision"), "fact source_revision")?;
    if let Some(receipt) = doc.get("receipt_no").filter(|v| !v.is_null()) {
        let Some(length) = py_len(receipt) else {
            return Err(unsupported(receipt));
        };
        match receipt {
            Value::String(found) if length == 14 && found.bytes().all(|b| b.is_ascii_digit()) => {}
            Value::String(_) => return Err(ca("fact receipt_no must be fourteen digits")),
            _ if length != 14 => return Err(ca("fact receipt_no must be fourteen digits")),
            other => return Err(unsupported(other)),
        }
    }
    if let Some(accession) = doc.get("accession_number").filter(|v| !v.is_null()) {
        let Some(length) = py_len(accession) else {
            return Err(unsupported(accession));
        };
        let syntax = "fact accession_number must use SEC syntax";
        match accession {
            Value::String(found) => {
                let chars: Vec<char> = found.chars().collect();
                let ok = length == 20 && chars[10] == '-' && chars[13] == '-' && {
                    let stripped: String = chars.iter().filter(|ch| **ch != '-').collect();
                    !stripped.is_empty() && stripped.bytes().all(|b| b.is_ascii_digit())
                };
                if !ok {
                    return Err(ca(syntax));
                }
            }
            _ if length != 20 => return Err(ca(syntax)),
            Value::Array(items) if items[10] != "-" || items[13] != "-" => {
                return Err(ca(syntax));
            }
            other => return Err(unsupported(other)),
        }
    }
    optional_text(doc.get("form_type"), "fact form_type")?;
    if !is_none(doc.get("filed_at")) {
        iso(doc.get("filed_at"), "fact filed_at")?;
    }
    if !is_none(doc.get("source_url")) && !http(text(doc.get("source_url"), "fact source_url")?) {
        return Err(ca("fact source_url must be HTTP(S)"));
    }
    Ok(revision)
}

/// `FilingFinding.from_dict` + `__post_init__` → its `finding_id`.
fn filing_finding(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "filing finding must be an object")?;
    let id = text(doc.get("finding_id"), "filing finding_id")?;
    if !id.starts_with("F-") {
        return Err(ca("filing finding_id must start with F-"));
    }
    text(doc.get("category"), "filing finding category")?;
    if !in_text_set(
        doc.get("importance"),
        &["CRITICAL", "HIGH", "MEDIUM", "INFO"],
    )? {
        return Err(ca("unknown filing finding importance"));
    }
    text(doc.get("text"), "filing finding text")?;
    optional_text(doc.get("filing_item"), "filing finding item")?;
    optional_text(doc.get("source_locator"), "filing finding source_locator")?;
    let risk = doc.get("risk_level");
    if !is_none(risk) && !in_text_set(risk, &RISK_LEVELS)? {
        return Err(ca("unknown filing finding risk_level"));
    }
    let confirmation = doc.get("confirmation_status");
    if !is_none(confirmation)
        && !in_text_set(
            confirmation,
            &["CONFIRMED", "REFERENCE", "RESOLVED", "NEGATED", "UNKNOWN"],
        )?
    {
        return Err(ca("unknown filing finding confirmation_status"));
    }
    let impact = doc.get("impact_direction");
    if !is_none(impact) && !in_text_set(impact, &["ADVERSE", "FAVORABLE", "MIXED", "UNKNOWN"])? {
        return Err(ca("unknown filing finding impact_direction"));
    }
    if in_text_set(risk, &["CRITICAL", "RISK", "CAUTION"])?
        && (confirmation.and_then(Value::as_str) != Some("CONFIRMED")
            || !in_text_set(impact, &["ADVERSE", "MIXED"])?)
    {
        return Err(ca(
            "adverse filing risk requires confirmed adverse evidence",
        ));
    }
    for name in ["extraction_revision", "source_fingerprint"] {
        optional_text(doc.get(name), &format!("filing finding {name}"))?;
    }
    let basis = doc.get("evidence_basis");
    if !is_none(basis) && !in_text_set(basis, &["BODY", "METADATA", "STRUCTURED"])? {
        return Err(ca("unknown filing finding evidence_basis"));
    }
    Ok(id)
}

/// `FilingDigest.from_dict` + `__post_init__`.
fn filing_digest(raw: &Value) -> Py<()> {
    let doc = object(Some(raw), "filing digest must be an object")?;
    let summary = text(doc.get("summary"), "filing digest summary")?;
    if summary.chars().count() > 600 {
        return Err(ca("filing digest summary must be <= 600 chars"));
    }
    let keywords = text_tuple(
        listed(doc, "keywords"),
        "filing digest keywords must be a text tuple",
    )?;
    if !(1..=8).contains(&keywords.len()) {
        return Err(ca("filing digest keywords must hold 1..8 items"));
    }
    if keywords
        .iter()
        .any(|item| item.as_str().is_some_and(|word| word.chars().count() > 40))
    {
        return Err(ca("filing digest keyword must be <= 40 chars"));
    }
    if !unique_texts(keywords) {
        return Err(ca("filing digest keywords must be unique"));
    }
    let cited = text_tuple(
        listed(doc, "cited_finding_ids"),
        "filing digest cited_finding_ids must be a text tuple",
    )?;
    if !unique_texts(cited) {
        return Err(ca("filing digest cited_finding_ids must be unique"));
    }
    text(doc.get("model"), "filing digest model")?;
    text(doc.get("prompt_revision"), "filing digest prompt_revision")?;
    text(
        doc.get("source_doc_fingerprint"),
        "filing digest source_doc_fingerprint",
    )?;
    iso(doc.get("created_at"), "filing digest created_at")?;
    Ok(())
}

/// `DisclosureFact.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn disclosure(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "disclosure must be an object")?;
    // The constructor's arguments, in order: the findings, then the digest, are parsed first.
    let findings: Option<Vec<&str>> = match doc.get("findings") {
        Some(Value::Array(items)) => {
            Some(items.iter().map(filing_finding).collect::<Py<Vec<_>>>()?)
        }
        None => Some(Vec::new()),
        Some(_) => None,
    };
    if let Some(digest) = doc.get("llm_digest").filter(|v| !v.is_null()) {
        filing_digest(digest)?;
    }
    text(doc.get("receipt_no"), "receipt_no")?;
    text(doc.get("title"), "disclosure title")?;
    iso(doc.get("filed_at"), "filed_at")?;
    if !in_text_set(doc.get("risk_level"), &RISK_LEVELS)? {
        return Err(ca("unknown disclosure risk_level"));
    }
    let revision = text(doc.get("source_revision"), "disclosure source_revision")?;
    optional_text(doc.get("form_type"), "disclosure form_type")?;
    let items = text_tuple(
        listed(doc, "filing_items"),
        "disclosure filing_items must be a text tuple",
    )?;
    if !unique_texts(items) {
        return Err(ca("disclosure filing_items must be unique"));
    }
    if !is_none(doc.get("source_url"))
        && !http(text(doc.get("source_url"), "disclosure source_url")?)
    {
        return Err(ca("disclosure source_url must be HTTP(S)"));
    }
    optional_text(doc.get("summary_line"), "disclosure summary_line")?;
    let status = doc.get("document_status");
    if !is_none(status)
        && !in_text_set(
            status,
            &[
                "PARSED",
                "STRUCTURED",
                "METADATA_ONLY",
                "FETCH_FAILED",
                "NOT_REQUESTED",
            ],
        )?
    {
        return Err(ca("unknown disclosure document_status"));
    }
    let lenses = text_tuple(
        listed(doc, "analysis_lenses"),
        "analysis_lenses must be a text tuple",
    )?;
    if !unique_texts(lenses) {
        return Err(ca("analysis_lenses must be unique"));
    }
    let Some(ids) = findings else {
        return Err(ca("findings must be a FilingFinding tuple"));
    };
    if ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
        return Err(ca("filing finding ids must be unique"));
    }
    let reasons = text_tuple(
        listed(doc, "deterministic_block_reasons"),
        "deterministic_block_reasons must be a text tuple",
    )?;
    if !unique_texts(reasons) {
        return Err(ca("deterministic_block_reasons must be unique"));
    }
    Ok(revision)
}

/// `NewsFact.from_dict` + `__post_init__` → its `source_revision`.
pub(crate) fn news_fact(raw: &Value) -> Py<&str> {
    let doc = object(Some(raw), "news fact must be an object")?;
    text(doc.get("title"), "news title")?;
    iso(doc.get("published_at"), "published_at")?;
    text(doc.get("source"), "news source")?;
    if !http(text(doc.get("url"), "news url")?) {
        return Err(ca("news url must be HTTP(S)"));
    }
    text(doc.get("source_revision"), "news source_revision")
}
