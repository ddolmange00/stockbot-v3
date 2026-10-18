//! `UsResearchSnapshot` (`stockbot/shared/contracts/us_research.py`: components, records,
//! metrics) and the `XbrlDimensionEvidence` a record may carry
//! (`stockbot/shared/contracts/xbrl_dimension.py`). Their refusals are `ValueError`s (the module's
//! `UsResearchContractError`, the evidence's plain ones, a date parser's) that
//! `parse_company_analysis` re-raises as `US research source evidence is invalid: <text>`; a
//! `TypeError` passes through as it is.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use super::py::{
    Aware, Fail, Py, aware_instant, date_from_text, date_fromisoformat, datetime_refusal,
    in_text_set, is_none, number, py_eq, repr, value_error,
};
use crate::py_compat::{is_py_space, py_strip};

/// `US_RESEARCH_COMPONENT_KEYS`.
const COMPONENT_KEYS: [&str; 7] = [
    "capital_quality",
    "equity_supply",
    "segment_facts",
    "earnings_history",
    "fails_to_deliver",
    "sector_official",
    "fund_holdings",
];
/// `_HEALTH`.
const HEALTHS: [&str; 5] = ["LIVE", "STALE", "BROKEN", "OFFLINE", "UNSUPPORTED"];
/// `EXTRACTOR_REVISION`.
const EXTRACTOR_REVISION: &str = "sec-dimension.v2.units_and_context";

// ── the module's helpers ───────────────────────────────────────────────────────────────────

fn us_text<'a>(value: Option<&'a Value>, name: &str) -> Py<&'a str> {
    match value {
        Some(Value::String(found)) if !py_strip(found).is_empty() => Ok(found.as_str()),
        _ => Err(value_error(format!("{name} must be a non-empty string"))),
    }
}

fn us_optional_text<'a>(value: Option<&'a Value>, name: &str) -> Py<Option<&'a str>> {
    if is_none(value) {
        Ok(None)
    } else {
        us_text(value, name).map(Some)
    }
}

fn us_iso(value: Option<&Value>, name: &str) -> Py<()> {
    let found = us_text(value, name)?;
    match aware_instant(found) {
        Ok(_) => Ok(()),
        Err(Aware::Unreadable) => Err(value_error(format!("{name} must be ISO-8601"))),
        Err(Aware::Naive) => Err(value_error(format!("{name} must include timezone"))),
    }
}

/// `_period`: a text whose first ten characters are a `date.fromisoformat` date.
fn us_period<'a>(value: Option<&'a Value>, name: &str) -> Py<&'a str> {
    let found = us_text(value, name)?;
    let head: String = found.chars().take(10).collect();
    if date_from_text(&head).is_err() {
        return Err(value_error(format!("{name} must start with YYYY-MM-DD")));
    }
    Ok(found)
}

fn us_mapping<'a>(value: &'a Value, name: &str) -> Py<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| value_error(format!("{name} must be an object")))
}

/// `_scalar(value, name)`.
fn us_scalar(value: Option<&Value>, name: &str) -> Py<()> {
    match value {
        Some(Value::String(found)) if py_strip(found).is_empty() => {
            Err(value_error(format!("{name} string must be non-empty")))
        }
        Some(Value::String(_) | Value::Number(_)) => Ok(()),
        _ => Err(value_error(format!(
            "{name} must be a string or finite number"
        ))),
    }
}

/// `row.get(name, ())` that must be a list (`None` = it is not).
fn sequence<'a>(row: &'a Map<String, Value>, name: &str) -> Option<&'a [Value]> {
    match row.get(name) {
        None => Some(&[][..]),
        Some(Value::Array(items)) => Some(items.as_slice()),
        Some(_) => None,
    }
}

// ── XBRL dimension evidence ────────────────────────────────────────────────────────────────

/// `expanded_name(name, bindings)`.
fn expanded_name(name: &str, bindings: &BTreeMap<String, Value>) -> Option<String> {
    let lexical = |part: &str| {
        let mut chars = part.chars();
        chars
            .next()
            .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
            && chars.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | '-'))
    };
    let (prefix, local) = name.split_once(':')?;
    if !lexical(prefix) || !lexical(local) {
        return None;
    }
    let uri = bindings.get(prefix)?.as_str()?;
    if uri.is_empty()
        || uri
            .chars()
            .any(|ch| matches!(ch, '{' | '}') || is_py_space(ch))
    {
        return None;
    }
    Some(format!("{{{uri}}}{local}"))
}

/// The pieces of a checked evidence a record compares against.
struct Proof<'a> {
    period_start: Option<&'a Value>,
    period_end: &'a Value,
    observed: bool,
    unit_measures: Vec<&'a str>,
    decoded_value: Option<&'a Value>,
}

/// `re.fullmatch(r"\{http://www.xbrl.org/2003/iso4217\}[A-Z]{3}|\{http://www.xbrl.org/2003/instance\}(?:shares|pure)", unit)`.
fn supported_unit(unit: &str) -> bool {
    if let Some(code) = unit.strip_prefix("{http://www.xbrl.org/2003/iso4217}") {
        return code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
    }
    matches!(
        unit.strip_prefix("{http://www.xbrl.org/2003/instance}"),
        Some("shares" | "pure")
    )
}

/// The wall-clock date of an aware instant text (`accepted.date()`).
fn local_date(text: &str) -> Option<chrono::NaiveDate> {
    let (local, _) = super::super::fromisoformat(&text.replace('Z', "+00:00"))?;
    chrono::DateTime::from_timestamp_micros(local).map(|at| at.date_naive())
}

/// `XbrlDimensionEvidence.from_dict` + `__post_init__`.
fn xbrl_evidence(raw: &Value) -> Py<Proof<'_>> {
    let Some(doc) = raw.as_object().filter(|doc| {
        doc.get("schema").and_then(Value::as_str) == Some("xbrl_dimension_evidence.v1")
    }) else {
        return Err(value_error("XBRL source evidence schema unsupported"));
    };
    if doc.get("extractor_revision").and_then(Value::as_str) != Some(EXTRACTOR_REVISION)
        || doc.get("publication_clock_basis").and_then(Value::as_str)
            != Some("SEC_ACCEPTANCE_METADATA_ONLY")
        || doc.get("document_capture_status").and_then(Value::as_str)
            != Some("NOT_PROVIDED_BY_BYTES_LOADER")
    {
        return Err(value_error("XBRL source evidence policy unsupported"));
    }
    let Some(dimensions) = doc
        .get("dimensions")
        .and_then(Value::as_array)
        .filter(|rows| rows.iter().all(Value::is_object))
    else {
        return Err(value_error("XBRL source dimensions require an array"));
    };
    let pairs: Vec<(Option<&Value>, Option<&Value>)> = dimensions
        .iter()
        .map(|row| (row.get("axis"), row.get("member")))
        .collect();
    let Some(measures) = doc
        .get("unit_measures")
        .and_then(Value::as_array)
        .filter(|items| items.iter().all(Value::is_string))
    else {
        return Err(value_error("XBRL source unit measures require an array"));
    };
    let unit_measures: Vec<&str> = measures.iter().filter_map(Value::as_str).collect();
    let mut bindings: Option<BTreeMap<String, Value>> = None;
    if let Some(resolution) = doc.get("qname_resolution") {
        let recipe = resolution.as_object().filter(|r| {
            r.len() == 5
                && ["schema", "basis", "bindings", "concept", "dimensions"]
                    .iter()
                    .all(|key| r.contains_key(*key))
                && r.get("schema").and_then(Value::as_str) == Some("xbrl_source_qnames.v1")
                && r.get("basis").and_then(Value::as_str) == Some("ELEMENT_NAMESPACE_DECLARATIONS")
        });
        let Some(found) = recipe
            .and_then(|r| r.get("bindings"))
            .and_then(Value::as_object)
        else {
            return Err(value_error(
                "QName resolution requires the source declaration recipe",
            ));
        };
        bindings = Some(found.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
    }
    // `__post_init__`.
    let sha_ok = doc
        .get("document_sha256")
        .and_then(Value::as_str)
        .is_some_and(|sha| {
            sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'a'..=b'f' | b'0'..=b'9'))
        });
    if !sha_ok {
        return Err(value_error("XBRL source document requires SHA256"));
    }
    for name in ["accession_number", "context_id", "locator", "concept"] {
        if !doc
            .get(name)
            .and_then(Value::as_str)
            .is_some_and(|v| !v.is_empty())
        {
            return Err(value_error(format!("XBRL {name} requires text")));
        }
    }
    for name in ["raw_text", "scale", "sign", "accepted_at"] {
        if !doc.get(name).is_some_and(Value::is_string) {
            return Err(value_error(format!("XBRL {name} requires text")));
        }
    }
    for name in [
        "entity_identifier",
        "entity_scheme",
        "fact_id",
        "unit_ref",
        "format",
        "decimals",
        "exclusion_reason",
    ] {
        if !is_none(doc.get(name)) && !doc.get(name).is_some_and(Value::is_string) {
            return Err(value_error(format!("XBRL {name} requires text or null")));
        }
    }
    let accepted_text = doc
        .get("accepted_at")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match aware_instant(accepted_text) {
        Ok(_) => {}
        Err(Aware::Naive) => {
            return Err(value_error("XBRL acceptance metadata requires timezone"));
        }
        Err(Aware::Unreadable) => return Err(datetime_refusal(accepted_text)),
    }
    let start = doc.get("period_start").filter(|v| !v.is_null());
    let end_value = doc.get("period_end");
    if !end_value.is_some_and(Value::is_string) || start.is_some_and(|s| !s.is_string()) {
        return Err(value_error(
            "XBRL reporting period requires explicit context date text",
        ));
    }
    let end = date_fromisoformat(end_value)?;
    let kind = doc.get("period_kind");
    let mismatched = !in_text_set(kind, &["DURATION", "INSTANT"])?
        || (kind.and_then(Value::as_str) == Some("DURATION")) != start.is_some()
        || local_date(accepted_text).is_some_and(|accepted| end > accepted)
        || match start {
            Some(found) => date_fromisoformat(Some(found))? > end,
            None => false,
        };
    if mismatched {
        return Err(value_error(
            "XBRL reporting period requires matching context dates",
        ));
    }
    let dims_ok = !pairs.is_empty()
        && pairs.iter().all(|(axis, member)| {
            [axis, member].iter().all(|part| {
                part.and_then(Value::as_str)
                    .is_some_and(|text| !text.is_empty())
            })
        });
    if !dims_ok {
        return Err(value_error(
            "XBRL dimensions require exact axis/member pairs",
        ));
    }
    let status = doc.get("value_status");
    if !in_text_set(status, &["OBSERVED", "NOT_READY"])? {
        return Err(value_error("XBRL value status unsupported"));
    }
    let not_ready = status.and_then(Value::as_str) == Some("NOT_READY");
    let has_reason = doc
        .get("exclusion_reason")
        .and_then(Value::as_str)
        .is_some_and(|reason| !reason.is_empty());
    if not_ready != has_reason {
        return Err(value_error("XBRL excluded value requires its reason"));
    }
    let decoded = doc.get("decoded_value").filter(|v| !v.is_null());
    if decoded.is_some() && number(decoded).is_none() {
        return Err(value_error("XBRL decoded value requires finite number"));
    }
    let observed = !not_ready;
    if observed && (decoded.is_none() || unit_measures.is_empty()) {
        return Err(value_error("XBRL observed value requires unit definition"));
    }
    if unit_measures.iter().any(|unit| unit.is_empty()) {
        return Err(value_error("XBRL unit measures require a tuple of text"));
    }
    let text_of = |name: &str| {
        doc.get(name)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    if observed
        && (unit_measures.len() != 1
            || text_of("unit_ref").is_none()
            || text_of("entity_identifier").is_none()
            || doc.get("entity_scheme").and_then(Value::as_str) != Some("http://www.sec.gov/CIK")
            || !supported_unit(unit_measures[0]))
    {
        return Err(value_error(
            "XBRL observed value requires supported unit and SEC entity",
        ));
    }
    let concept = doc
        .get("concept")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if let Some(bindings) = &bindings {
        let names = std::iter::once(concept).chain(pairs.iter().flat_map(|(axis, member)| {
            [axis, member]
                .into_iter()
                .map(|part| part.and_then(Value::as_str).unwrap_or_default())
        }));
        let resolves = names
            .collect::<Vec<_>>()
            .iter()
            .all(|name| expanded_name(name, bindings).is_some());
        if !resolves {
            return Err(value_error(
                "QName source bindings must resolve every concept/axis/member",
            ));
        }
    }
    // `result.to_dict().get("qname_resolution") != raw.get("qname_resolution")`.
    let rebuilt = bindings.as_ref().map(|bindings| {
        let expand = |part: Option<&Value>| {
            part.and_then(Value::as_str)
                .and_then(|name| expanded_name(name, bindings))
                .map_or(Value::Null, Value::String)
        };
        let mut map = Map::new();
        map.insert("schema".into(), Value::from("xbrl_source_qnames.v1"));
        map.insert(
            "basis".into(),
            Value::from("ELEMENT_NAMESPACE_DECLARATIONS"),
        );
        map.insert(
            "bindings".into(),
            Value::Object(
                bindings
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            ),
        );
        map.insert(
            "concept".into(),
            expanded_name(concept, bindings).map_or(Value::Null, Value::String),
        );
        map.insert(
            "dimensions".into(),
            Value::Array(
                pairs
                    .iter()
                    .map(|(axis, member)| {
                        let mut row = Map::new();
                        row.insert("axis".into(), expand(*axis));
                        row.insert("member".into(), expand(*member));
                        Value::Object(row)
                    })
                    .collect(),
            ),
        );
        Value::Object(map)
    });
    if !py_eq(rebuilt.as_ref(), doc.get("qname_resolution")) {
        return Err(value_error(
            "QName resolution differs from its retained lexical names and bindings",
        ));
    }
    Ok(Proof {
        period_start: start,
        period_end: end_value.unwrap_or(&Value::Null),
        observed,
        unit_measures,
        decoded_value: decoded,
    })
}

// ── records, components, the snapshot ──────────────────────────────────────────────────────

/// `UsResearchMetric.from_dict` + `__post_init__` → `(key, value, unit)`.
fn metric(raw: &Value) -> Py<(&str, Option<&Value>, Option<&Value>)> {
    let row = us_mapping(raw, "metric")?;
    let key = us_text(row.get("key"), "metric.key")?;
    us_text(row.get("label"), "metric.label")?;
    us_scalar(row.get("value"), "metric.value")?;
    us_optional_text(row.get("unit"), "metric.unit")?;
    Ok((key, row.get("value"), row.get("unit")))
}

/// `UsResearchRecord.from_dict` + `__post_init__` → its `record_id`.
fn record(raw: &Value) -> Py<&str> {
    let row = us_mapping(raw, "research record")?;
    let Some(items) = sequence(row, "metrics") else {
        return Err(value_error("record.metrics must be an array"));
    };
    let metrics = items.iter().map(metric).collect::<Py<Vec<_>>>()?;
    let proof = match row.get("xbrl_evidence").filter(|v| !v.is_null()) {
        Some(found) => Some(xbrl_evidence(found)?),
        None => None,
    };
    let id = us_text(row.get("record_id"), "record_id")?;
    us_text(row.get("kind"), "record.kind")?;
    us_text(row.get("title"), "record.title")?;
    us_period(row.get("period"), "record.period")?;
    if !us_text(row.get("source_url"), "record.source_url")?.starts_with("https://") {
        return Err(value_error("record.source_url must be https"));
    }
    let keys: Vec<&str> = metrics.iter().map(|(key, _, _)| *key).collect();
    if keys
        .iter()
        .enumerate()
        .any(|(i, key)| keys[..i].contains(key))
    {
        return Err(value_error("record metric keys must be unique"));
    }
    us_optional_text(row.get("note"), "record.note")?;
    if let Some(proof) = proof {
        let values: Vec<_> = metrics
            .iter()
            .filter(|(key, _, _)| *key == "value")
            .collect();
        let starts: Vec<Option<&Value>> = metrics
            .iter()
            .filter(|(key, _, _)| *key == "period_start")
            .map(|(_, value, _)| *value)
            .collect();
        let starts_match = match proof.period_start {
            Some(start) => starts.len() == 1 && py_eq(starts[0], Some(start)),
            None => starts.is_empty(),
        };
        if !py_eq(row.get("period"), Some(proof.period_end)) || !starts_match {
            return Err(value_error(
                "XBRL reporting period must match its source context",
            ));
        }
        if proof.observed {
            let expected_unit = (proof.unit_measures.len() == 1).then(|| {
                let unit = proof.unit_measures[0];
                Value::String(
                    unit.rsplit_once('}')
                        .map_or(unit, |(_, tail)| tail)
                        .to_string(),
                )
            });
            let matches = match values.as_slice() {
                [(_, value, unit)] => {
                    py_eq(*value, proof.decoded_value) && py_eq(*unit, expected_unit.as_ref())
                }
                _ => false,
            };
            if !matches {
                return Err(value_error(
                    "XBRL value must match its source evidence and unit",
                ));
            }
        } else if !values.is_empty() {
            return Err(value_error(
                "NOT_READY XBRL cannot expose a usable value metric",
            ));
        }
    }
    Ok(id)
}

/// One checked component as the analysis's pins read it.
pub(crate) struct Component<'a> {
    /// `key`.
    pub(crate) key: &'a str,
    /// `health`.
    pub(crate) health: &'a str,
    /// `revision`.
    pub(crate) revision: Option<&'a str>,
}

/// `UsResearchStoppedSource.from_dict` + `__post_init__`: its `(code, part)` — the part
/// `"<code>: <text>"` its component's `blank_reason` states.
fn stopped_source(raw: &Value) -> Py<(&str, String)> {
    let row = us_mapping(raw, "stopped source")?;
    us_text(row.get("source"), "stopped_source.source")?;
    let code = us_text(row.get("code"), "stopped_source.code")?;
    let text = us_text(row.get("text"), "stopped_source.text")?;
    Ok((code, format!("{code}: {text}")))
}

/// `UsResearchComponent.from_dict` + `__post_init__`.
fn component(raw: &Value) -> Py<Component<'_>> {
    let row = us_mapping(raw, "research component")?;
    let Some(items) = sequence(row, "records") else {
        return Err(value_error("component.records must be an array"));
    };
    let Some(stopped_items) = sequence(row, "stopped_sources") else {
        return Err(value_error("component.stopped_sources must be an array"));
    };
    let ids = items.iter().map(record).collect::<Py<Vec<_>>>()?;
    let stopped = stopped_items
        .iter()
        .map(stopped_source)
        .collect::<Py<Vec<_>>>()?;
    let key = match row.get("key") {
        Some(Value::String(key)) if COMPONENT_KEYS.contains(&key.as_str()) => key.as_str(),
        other => {
            return Err(value_error(format!(
                "unknown US research component: {}",
                repr(other)
            )));
        }
    };
    us_text(row.get("label"), "component.label")?;
    us_text(row.get("source"), "component.source")?;
    us_text(row.get("cadence"), "component.cadence")?;
    let health_value = row.get("health");
    if !in_text_set(health_value, &HEALTHS)? {
        return Err(value_error("component.health is unsupported"));
    }
    let health = health_value.and_then(Value::as_str).unwrap_or_default();
    if !is_none(row.get("as_of")) {
        us_iso(row.get("as_of"), "component.as_of")?;
    }
    let revision = us_optional_text(row.get("revision"), "component.revision")?;
    let blank = us_optional_text(row.get("blank_reason"), "component.blank_reason")?;
    if ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id)) {
        return Err(value_error("component record ids must be unique"));
    }
    if matches!(health, "LIVE" | "STALE") {
        if is_none(row.get("as_of")) || revision.is_none() {
            return Err(value_error("usable component requires as_of and revision"));
        }
    } else if !ids.is_empty() {
        return Err(value_error("unusable component cannot contain records"));
    }
    if matches!(health, "BROKEN" | "OFFLINE" | "UNSUPPORTED") && blank.is_none() {
        return Err(value_error("unusable component requires blank_reason"));
    }
    if !is_none(row.get("coverage"))
        && !number(row.get("coverage")).is_some_and(|c| (0.0..=1.0).contains(&c))
    {
        return Err(value_error("component.coverage must be between 0 and 1"));
    }
    if stopped
        .iter()
        .enumerate()
        .any(|(i, (code, _))| stopped[..i].iter().any(|(other, _)| other == code))
    {
        return Err(value_error("component stopped source codes must be unique"));
    }
    let parts: Vec<&str> = blank.unwrap_or("").split("; ").collect();
    if stopped
        .iter()
        .any(|(_, part)| !parts.contains(&part.as_str()))
    {
        return Err(value_error("stopped source must be stated in blank_reason"));
    }
    Ok(Component {
        key,
        health,
        revision,
    })
}

/// A checked `UsResearchSnapshot` as the analysis reads it.
pub(crate) struct UsResearch<'a> {
    /// `source_revision`.
    pub(crate) source_revision: &'a str,
    /// `components`.
    pub(crate) components: Vec<Component<'a>>,
}

/// `UsResearchSnapshot.from_dict` + `__post_init__`.
fn snapshot(raw: &Value) -> Py<UsResearch<'_>> {
    let row = us_mapping(raw, "us_research")?;
    let Some(items) = sequence(row, "components") else {
        return Err(value_error("us_research.components must be an array"));
    };
    let components = items.iter().map(component).collect::<Py<Vec<_>>>()?;
    us_iso(row.get("observed_at"), "us_research.observed_at")?;
    let source_revision = us_text(row.get("source_revision"), "us_research.source_revision")?;
    let keys: Vec<&str> = components.iter().map(|item| item.key).collect();
    if keys
        .iter()
        .enumerate()
        .any(|(i, key)| keys[..i].contains(key))
    {
        return Err(value_error("us_research component keys must be unique"));
    }
    let canonical: Vec<&str> = COMPONENT_KEYS
        .iter()
        .copied()
        .filter(|key| keys.contains(key))
        .collect();
    if keys != canonical {
        return Err(value_error(
            "us_research components must use canonical order",
        ));
    }
    Ok(UsResearch {
        source_revision,
        components,
    })
}

/// `UsResearchSnapshot.from_dict(raw)` as `parse_company_analysis` calls it: a `ValueError` becomes
/// the analysis's refusal `US research source evidence is invalid: <text>`.
pub(crate) fn us_research(raw: &Value) -> Py<UsResearch<'_>> {
    snapshot(raw).map_err(|fail| match fail {
        Fail::Type(_) => fail,
        other => Fail::Contract(format!(
            "US research source evidence is invalid: {}",
            other.message()
        )),
    })
}
