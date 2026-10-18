//! `DailyAnalysisBasis` (`stockbot/shared/contracts/daily_analysis_basis.py`, whose refusals are
//! plain `ValueError`s / `TypeError`s) and `AnalysisReprocessingReceipt` — the two receipts the
//! analysis pins by revision.

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::super::horizon::daily_basis_dict;
use super::py::{
    Aware, Fail, Py, aware_instant, ca, date_fromisoformat, is_none, iso, nonblank, strict_int,
    text, truthy, type_error, value_error,
};
use crate::py_compat::{Dumps, Layout, PyValue};

/// `DailyAnalysisBasis` fields (`from_dict` passes every stored key but `exclusions` as a keyword).
const BASIS_FIELDS: [&str; 12] = [
    "market",
    "cutoff",
    "source_bar_revision",
    "completed_bar_revision",
    "calendar_revision",
    "calendar_source",
    "completed_through",
    "completed_at",
    "included_count",
    "status",
    "blank_reason",
    "schema_version",
];
/// Its fields without a default.
const BASIS_REQUIRED: [&str; 10] = [
    "market",
    "cutoff",
    "source_bar_revision",
    "completed_bar_revision",
    "calendar_revision",
    "calendar_source",
    "completed_through",
    "completed_at",
    "included_count",
    "status",
];
/// The exclusion reasons.
const EXCLUSION_REASONS: [&str; 5] = [
    "FORMING",
    "PRE_SESSION",
    "FUTURE",
    "CLOSED_SESSION",
    "CALENDAR_UNKNOWN",
];

/// A checked `DailyAnalysisBasis`.
pub(crate) struct Basis<'a> {
    /// The stored receipt.
    pub(crate) raw: &'a Value,
    /// `market`.
    pub(crate) market: &'a str,
    /// `cutoff`, µs.
    pub(crate) cutoff: i64,
    /// `status`.
    pub(crate) status: &'a str,
    /// `included_count`.
    pub(crate) included_count: &'a Value,
    /// `completed_through` (`None` = `null`).
    pub(crate) completed_through: &'a Value,
    /// `completed_bar_revision` (as stored).
    pub(crate) completed_bar: &'a Value,
    /// `completed_bar_revision or source_bar_revision`.
    pub(crate) expected_bar: &'a Value,
    /// `revision`.
    pub(crate) revision: String,
}

/// `date.fromisoformat(day).isoformat() == day` (`False` for a refusal: the check raises either way).
fn canonical_day(day: &Value) -> bool {
    date_fromisoformat(Some(day))
        .is_ok_and(|parsed| day.as_str() == Some(parsed.format("%Y-%m-%d").to_string().as_str()))
}

/// `datetime.fromisoformat(value.replace("Z", "+00:00"))` of a basis clock; `None` = no offset; `Err`
/// = the call raised (a non-`str` has no `.replace`, an unreadable text is a `ValueError`).
fn basis_clock(value: Option<&Value>) -> Py<Option<i64>> {
    match value {
        Some(Value::String(found)) => match aware_instant(found) {
            Ok(at) => Ok(Some(at)),
            Err(Aware::Naive) => Ok(None),
            Err(Aware::Unreadable) => Err(value_error(format!(
                "Invalid isoformat string: {}",
                super::py::repr_text(found)
            ))),
        },
        other => Err(Fail::Type(format!(
            "'{}' object has no attribute 'replace'",
            super::py::type_name(other)
        ))),
    }
}

/// `DailyAnalysisBasis.from_dict` + `__post_init__`.
pub(crate) fn parse_daily_basis(raw: &Value) -> Py<Basis<'_>> {
    let shape = "daily analysis basis must be an object with exclusions";
    let Some(doc) = raw.as_object() else {
        return Err(value_error(shape));
    };
    let Some(exclusions) = doc.get("exclusions").and_then(Value::as_array) else {
        return Err(value_error(shape));
    };
    let mut days: Vec<(&Value, &Value)> = Vec::with_capacity(exclusions.len());
    for row in exclusions {
        match (row.get("date"), row.get("reason")) {
            (Some(day), Some(reason)) if row.is_object() => days.push((day, reason)),
            _ => {
                return Err(type_error(
                    "daily basis exclusion rows require date and reason",
                ));
            }
        }
    }
    if let Some(key) = doc
        .keys()
        .find(|key| *key != "exclusions" && !BASIS_FIELDS.contains(&key.as_str()))
    {
        return Err(type_error(format!(
            "DailyAnalysisBasis.__init__() got an unexpected keyword argument '{key}'"
        )));
    }
    if let Some(key) = BASIS_REQUIRED.iter().find(|key| !doc.contains_key(**key)) {
        return Err(type_error(format!(
            "DailyAnalysisBasis.__init__() missing 1 required positional argument: '{key}'"
        )));
    }
    let unsupported = || value_error("unsupported daily analysis basis");
    let schema_ok = doc
        .get("schema_version")
        .is_none_or(|schema| schema.as_str() == Some("daily_analysis_basis.v1"));
    let market = match doc.get("market") {
        Some(Value::String(market)) if schema_ok && matches!(market.as_str(), "KR" | "US") => {
            market.as_str()
        }
        Some(Value::Array(_) | Value::Object(_)) if schema_ok => {
            return Err(type_error("unhashable daily basis market"));
        }
        _ => return Err(unsupported()),
    };
    let source_bar = doc.get("source_bar_revision");
    for name in [
        "source_bar_revision",
        "calendar_revision",
        "calendar_source",
    ] {
        if nonblank(doc.get(name)).is_none() {
            return Err(value_error(
                "daily analysis basis requires source/calendar revisions",
            ));
        }
    }
    let Some(cutoff) = basis_clock(doc.get("cutoff"))? else {
        return Err(value_error("daily basis cutoff must include timezone"));
    };
    let Some(count) = strict_int(doc.get("included_count")).filter(|count| *count >= 0) else {
        return Err(value_error(
            "daily basis included_count must be nonnegative",
        ));
    };
    let status = match doc.get("status") {
        Some(Value::String(status))
            if matches!(status.as_str(), "READY" | "PARTIAL" | "NOT_READY") =>
        {
            status.as_str()
        }
        Some(Value::Array(_) | Value::Object(_)) => {
            return Err(type_error("unhashable daily basis status"));
        }
        _ => return Err(value_error("invalid daily basis status")),
    };
    let mut previous = String::new();
    for (day, reason) in &days {
        let Some(day_text) = day.as_str() else {
            return Err(type_error("fromisoformat: argument must be str"));
        };
        let parsed = date_fromisoformat(Some(*day))?;
        if parsed.format("%Y-%m-%d").to_string() != day_text || day_text <= previous.as_str() {
            return Err(value_error(
                "daily basis exclusion dates must be canonical and ordered",
            ));
        }
        match reason.as_str() {
            Some(found) if EXCLUSION_REASONS.contains(&found) => {}
            _ if matches!(reason, Value::Array(_) | Value::Object(_)) => {
                return Err(type_error("unhashable daily basis exclusion reason"));
            }
            _ => return Err(value_error("invalid daily basis exclusion reason")),
        }
        previous = day_text.to_string();
    }
    let ready = matches!(status, "READY" | "PARTIAL");
    if ready != (count > 0) {
        return Err(value_error("daily basis readiness/count mismatch"));
    }
    let completed_bar = doc.get("completed_bar_revision").unwrap_or(&Value::Null);
    let through = doc.get("completed_through").unwrap_or(&Value::Null);
    if ready {
        if !truthy(Some(completed_bar))
            || !truthy(Some(through))
            || !truthy(doc.get("completed_at"))
        {
            return Err(value_error(
                "ready daily basis requires completed set/date/clock",
            ));
        }
        let through_text = through
            .as_str()
            .ok_or_else(|| type_error("fromisoformat: argument must be str"))?;
        if !canonical_day(through) {
            date_fromisoformat(Some(through))?;
            return Err(value_error("daily basis completed date must be canonical"));
        }
        match basis_clock(doc.get("completed_at"))? {
            Some(closed) if closed <= cutoff => {}
            _ => {
                return Err(value_error(
                    "daily basis completion must be known by cutoff",
                ));
            }
        }
        if days.iter().any(|(day, reason)| {
            day.as_str().is_some_and(|day| day <= through_text)
                && matches!(
                    reason.as_str(),
                    Some("FORMING" | "PRE_SESSION" | "FUTURE" | "CALENDAR_UNKNOWN")
                )
        }) {
            return Err(value_error(
                "daily basis has unproved rows inside completed set",
            ));
        }
    } else if [
        "completed_bar_revision",
        "completed_through",
        "completed_at",
    ]
    .iter()
    .any(|name| !is_none(doc.get(*name)))
    {
        return Err(value_error(
            "not-ready daily basis cannot claim a completed set",
        ));
    }
    if status != "READY" && !truthy(doc.get("blank_reason")) {
        return Err(value_error("incomplete daily basis requires reason"));
    }
    let canonical = Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::from(&daily_basis_dict(raw)));
    let digest = hex::encode(Sha256::digest(canonical.as_bytes()));
    let expected_bar = if truthy(Some(completed_bar)) {
        completed_bar
    } else {
        source_bar.unwrap_or(&Value::Null)
    };
    Ok(Basis {
        raw,
        market,
        cutoff,
        status,
        included_count: doc.get("included_count").unwrap_or(&Value::Null),
        completed_through: through,
        completed_bar,
        expected_bar,
        revision: format!("daily_basis_{}", &digest[..24]),
    })
}

/// Two bases as the dataclasses compare them (`to_dict` equality; `None` = no basis).
pub(crate) fn same_basis(left: Option<&Basis<'_>>, right: Option<&Basis<'_>>) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => super::py::py_eq(
            Some(&daily_basis_dict(left.raw)),
            Some(&daily_basis_dict(right.raw)),
        ),
        _ => false,
    }
}

// ── the reprocessing receipt ───────────────────────────────────────────────────────────────

/// A checked `AnalysisReprocessingReceipt`.
pub(crate) struct Reprocessing<'a> {
    /// `parent_analysis_id`.
    pub(crate) parent_analysis_id: &'a str,
    /// `reprocessed_at`, µs.
    pub(crate) reprocessed_at: i64,
    /// `basis_revision`.
    pub(crate) basis_revision: &'a str,
    /// `schema_version`.
    pub(crate) schema_version: &'a str,
}

/// `AnalysisReprocessingReceipt.from_dict` + `__post_init__`.
pub(crate) fn parse_reprocessing(raw: &Map<String, Value>) -> Py<Reprocessing<'_>> {
    for name in [
        "parent_analysis_id",
        "reprocessed_at",
        "policy_revision",
        "basis_revision",
        "benchmark_status",
        "interpretation",
        "schema_version",
    ] {
        if !raw.contains_key(name) {
            return Err(ca(format!("reprocessing requires {name}")));
        }
    }
    let parent_analysis_id = text(raw.get("parent_analysis_id"), "parent_analysis_id")?;
    let policy = text(raw.get("policy_revision"), "policy_revision")?;
    let basis_revision = text(raw.get("basis_revision"), "basis_revision")?;
    let reprocessed_at = iso(raw.get("reprocessed_at"), "reprocessed_at")?;
    let schema_version = match raw.get("schema_version") {
        Some(Value::String(schema))
            if matches!(
                schema.as_str(),
                "analysis_reprocessing.v1" | "analysis_reprocessing.v2"
            ) =>
        {
            schema.as_str()
        }
        Some(Value::Array(_) | Value::Object(_)) => {
            return Err(type_error("unhashable reprocessing schema_version"));
        }
        _ => return Err(ca("unsupported analysis reprocessing receipt")),
    };
    if raw.get("interpretation").and_then(Value::as_str) != Some("RETROSPECTIVE_CORRECTION")
        || raw.get("benchmark_status").and_then(Value::as_str)
            != Some("NOT_REPROCESSED_NO_PIT_RECEIPT")
    {
        return Err(ca("unsupported analysis reprocessing receipt"));
    }
    if schema_version == "analysis_reprocessing.v1" {
        if !is_none(raw.get("parent_document_sha256")) || !is_none(raw.get("corrected_section")) {
            return Err(ca(
                "v1 reprocessing cannot claim source restoration metadata",
            ));
        }
    } else {
        let parent_sha = raw
            .get("parent_document_sha256")
            .and_then(Value::as_str)
            .filter(|sha| {
                sha.len() == 64 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            });
        if policy != "sec_dimension_context_restoration.v1"
            || raw.get("corrected_section").and_then(Value::as_str) != Some("us_research")
            || parent_sha.is_none()
        {
            return Err(ca(
                "source restoration requires exact policy/section/parent SHA256",
            ));
        }
    }
    Ok(Reprocessing {
        parent_analysis_id,
        reprocessed_at,
        basis_revision,
        schema_version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_basis_revision_is_the_python_hash() {
        // `DailyAnalysisBasis.from_dict(...).revision` — computed in CPython 3.12 for this exact
        // basis (2026-10-18, this tree).
        let basis = json!({
            "market": "KR", "cutoff": "2026-10-14T06:30:00+00:00", "source_bar_revision": "bars0",
            "completed_bar_revision": "bars1", "calendar_revision": "cal1", "calendar_source": "XKRX",
            "completed_through": "2026-10-13", "completed_at": "2026-10-13T06:30:00+00:00",
            "included_count": 250, "exclusions": [{"date": "2026-10-14", "reason": "FORMING"}],
            "status": "READY",
        });
        let checked = parse_daily_basis(&basis).expect("a valid basis");
        assert_eq!(checked.expected_bar.as_str(), Some("bars1"));
        assert_eq!(checked.revision, "daily_basis_dcc2c85c13b2e3f2c65e194d");
        let mut late = basis.clone();
        late["completed_at"] = json!("2026-10-14T07:00:00+00:00");
        assert_eq!(
            parse_daily_basis(&late).err(),
            Some(value_error(
                "daily basis completion must be known by cutoff"
            ))
        );
    }
}
