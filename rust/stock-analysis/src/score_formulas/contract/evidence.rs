//! `parse_instrument_evidence` (`stockbot/shared/contracts/instrument_evidence.py`) — its
//! `EvidenceContractError`s, which `parse_company_analysis` re-raises as the analysis's own with the
//! same text, in that module's words (`… must be an ISO-8601 datetime`, `… must include a timezone`).

use serde_json::Value;

use super::py::{
    Aware, Py, any_blank, aware_instant, ca, has_duplicates, in_text_set, is_none, nonblank,
    number, repr, repr_text, strict_int, tuple_or_empty,
};

/// `INSTRUMENT_SCHEMA_VERSION`.
const SCHEMA_VERSION: &str = "instrument_evidence.v1";
/// `_MARKETS`.
pub(crate) const MARKETS: [&str; 3] = ["KR", "US", "CRYPTO"];
/// `EvidenceHealth`.
const HEALTHS: [&str; 6] = ["LIVE", "STALE", "EMPTY", "BROKEN", "OFFLINE", "UNSUPPORTED"];

/// `_required_text(value, field_name)`.
fn required_text<'a>(value: Option<&'a Value>, name: &str) -> Py<&'a str> {
    nonblank(value).ok_or_else(|| ca(format!("{name} must be a non-empty string")))
}

/// `_iso(value, field_name)` of this module → the instant.
fn evidence_iso(value: Option<&Value>, name: &str) -> Py<i64> {
    let found = required_text(value, name)?;
    aware_instant(found).map_err(|why| match why {
        Aware::Unreadable => ca(format!("{name} must be an ISO-8601 datetime")),
        Aware::Naive => ca(format!("{name} must include a timezone")),
    })
}

/// One `SourceEvidence` as the pins read it.
pub(crate) struct Source<'a> {
    /// `section`.
    pub(crate) section: Option<&'a str>,
    /// `source`.
    pub(crate) source: &'a str,
    /// `revision`.
    pub(crate) revision: Option<&'a str>,
    /// `health`.
    pub(crate) health: &'a str,
    /// `as_of`, µs.
    pub(crate) as_of: Option<i64>,
    /// `member_revisions`.
    pub(crate) members: Vec<String>,
}

/// `SourceEvidence.from_dict` + `__post_init__`.
fn source_evidence(raw: &Value) -> Py<Source<'_>> {
    let Some(doc) = raw.as_object() else {
        return Err(ca("source evidence must be an object"));
    };
    let health = match doc.get("health") {
        Some(Value::String(health)) if HEALTHS.contains(&health.as_str()) => health.as_str(),
        other => return Err(ca(format!("unknown evidence health: {}", repr(other)))),
    };
    // `tuple(doc.get("member_revisions", ()))`, an argument of the constructor.
    let members = tuple_or_empty(doc, "member_revisions")?;
    let source = required_text(doc.get("source"), "source")?;
    let section = if is_none(doc.get("section")) {
        None
    } else {
        Some(required_text(doc.get("section"), "section")?)
    };
    let revision = if is_none(doc.get("revision")) {
        None
    } else {
        Some(required_text(doc.get("revision"), "revision")?)
    };
    let as_of = if is_none(doc.get("as_of")) {
        None
    } else {
        Some(evidence_iso(doc.get("as_of"), "as_of")?)
    };
    if !is_none(doc.get("coverage"))
        && !number(doc.get("coverage")).is_some_and(|c| (0.0..=1.0).contains(&c))
    {
        return Err(ca("coverage must be finite and between 0 and 1"));
    }
    if !is_none(doc.get("latency_ms"))
        && !strict_int(doc.get("latency_ms")).is_some_and(|ms| ms >= 0)
    {
        return Err(ca("latency_ms must be a non-negative integer"));
    }
    for name in ["blank_reason", "error_code"] {
        if !is_none(doc.get(name)) {
            required_text(doc.get(name), name)?;
        }
    }
    if has_duplicates(&members)? || any_blank(&members) {
        return Err(ca(
            "member_revisions must be a unique tuple of non-empty revisions",
        ));
    }
    if !members.is_empty() && revision.is_none() {
        return Err(ca("member_revisions require a manifest revision"));
    }
    if health == "LIVE" && as_of.is_none() {
        return Err(ca("LIVE source evidence requires as_of"));
    }
    if matches!(health, "EMPTY" | "BROKEN" | "OFFLINE" | "UNSUPPORTED")
        && is_none(doc.get("blank_reason"))
        && is_none(doc.get("error_code"))
    {
        return Err(ca(format!(
            "{health} source evidence requires blank_reason or error_code"
        )));
    }
    Ok(Source {
        section,
        source,
        revision,
        health,
        as_of,
        members: members
            .iter()
            .filter_map(|member| member.as_str().map(str::to_string))
            .collect(),
    })
}

/// `parse_instrument_evidence` as the analysis reads it.
pub(crate) struct Evidence<'a> {
    /// `symbol`.
    pub(crate) symbol: &'a str,
    /// `market`.
    pub(crate) market: &'a str,
    /// `pit_cutoff`, as stored.
    pub(crate) pit_cutoff: &'a str,
    /// `sections`.
    pub(crate) sections: Vec<Source<'a>>,
}

/// `parse_instrument_evidence` + `InstrumentEvidence.__post_init__`.
pub(crate) fn parse_evidence(raw: Option<&Value>) -> Py<Evidence<'_>> {
    let Some(doc) = raw.and_then(Value::as_object) else {
        return Err(ca("instrument evidence must be an object"));
    };
    let Some(raw_sections) = doc.get("sections").and_then(Value::as_array) else {
        return Err(ca("sections must be a list"));
    };
    let sections = raw_sections
        .iter()
        .map(source_evidence)
        .collect::<Py<Vec<_>>>()?;
    required_text(doc.get("evidence_set_id"), "evidence_set_id")?;
    let symbol = required_text(doc.get("symbol"), "symbol")?;
    if !in_text_set(doc.get("market"), &MARKETS)? {
        return Err(ca(format!(
            "unsupported market: {}",
            repr(doc.get("market"))
        )));
    }
    let market = doc
        .get("market")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let pit_cutoff = required_text(doc.get("pit_cutoff"), "pit_cutoff")?;
    let cutoff = evidence_iso(doc.get("pit_cutoff"), "pit_cutoff")?;
    if sections.is_empty() {
        return Err(ca("sections must contain at least one source receipt"));
    }
    if sections.iter().any(|item| item.section.is_none()) {
        return Err(ca("instrument source receipts require section"));
    }
    for (i, item) in sections.iter().enumerate() {
        if sections[..i]
            .iter()
            .any(|seen| seen.section == item.section)
        {
            return Err(ca("instrument section names must be unique"));
        }
    }
    for item in &sections {
        if item.as_of.is_some_and(|as_of| as_of > cutoff) {
            return Err(ca(format!(
                "section {} as_of cannot exceed pit_cutoff",
                repr_text(item.section.unwrap_or_default())
            )));
        }
    }
    if doc.get("schema_version").and_then(Value::as_str) != Some(SCHEMA_VERSION) {
        return Err(ca(format!(
            "schema_version must be {}",
            repr_text(SCHEMA_VERSION)
        )));
    }
    Ok(Evidence {
        symbol,
        market,
        pit_cutoff,
        sections,
    })
}
