//! Why a surface value is blank (`plan/UI.md` §14, SB-52 — 정민님 2026-10-13 04:1x: no bare
//! "unknown"; an error says it is an error, with its cause).
//!
//! A `null` value carries its reason in the same object: `<field>_blank_reason` for that field,
//! `blank_reason` for every blank of the row. A reason is a sentence (the form the surfaces wrote
//! before) or a closed-code object `{code, text, …detail}` built here:
//!
//! | code | detail | meaning |
//! |---|---|---|
//! | `ERROR` | `source`, `message`, `at` | reading the source failed |
//! | `STALE` | `as_of` | the last value is older than its limit |
//! | `NOT_READY` | `have`, `need`, `unit` | not produced yet (progress) |
//! | `UNJUDGEABLE` | `input`, `quality` | an input is missing or unfit, so no verdict |
//! | `NOT_APPLICABLE` | — | the field does not apply here (the desk keeps '—') |
//!
//! `text` is always a sentence; a detail the producer does not know is left out, never `null`.
//! [`reasonless_nulls`] is the contract check a surface's golden runs once its blanks are
//! reasoned: no `null` without a reason beside it, no malformed reason.

use serde_json::{Map, Value, json};

/// The closed reason codes.
pub const CODES: [&str; 5] = [
    "ERROR",
    "STALE",
    "NOT_READY",
    "UNJUDGEABLE",
    "NOT_APPLICABLE",
];

fn reason(code: &str, text: impl Into<String>, detail: &[(&str, Value)]) -> Value {
    let mut map = Map::new();
    map.insert("code".into(), json!(code));
    map.insert("text".into(), json!(text.into()));
    for (key, value) in detail {
        if !value.is_null() {
            map.insert((*key).into(), value.clone());
        }
    }
    Value::Object(map)
}

/// `ERROR`: reading `source` failed with `message` (at `at`, RFC 3339, when known).
pub fn error(text: impl Into<String>, source: &str, message: &str, at: Option<&str>) -> Value {
    reason(
        "ERROR",
        text,
        &[
            ("source", json!(source)),
            ("message", json!(message)),
            ("at", json!(at)),
        ],
    )
}

/// `STALE`: the last value is from `as_of` (RFC 3339, when known).
pub fn stale(text: impl Into<String>, as_of: Option<&str>) -> Value {
    reason("STALE", text, &[("as_of", json!(as_of))])
}

/// `NOT_READY`: produced `have` of the `need` it takes (in `unit`), when counted.
pub fn not_ready(
    text: impl Into<String>,
    have: Option<u64>,
    need: Option<u64>,
    unit: &str,
) -> Value {
    let unit = if unit.is_empty() {
        Value::Null
    } else {
        json!(unit)
    };
    reason(
        "NOT_READY",
        text,
        &[("have", json!(have)), ("need", json!(need)), ("unit", unit)],
    )
}

/// `UNJUDGEABLE`: the `input` this value needs is of `quality` (missing, unfit, …).
pub fn unjudgeable(text: impl Into<String>, input: &str, quality: &str) -> Value {
    reason(
        "UNJUDGEABLE",
        text,
        &[("input", json!(input)), ("quality", json!(quality))],
    )
}

/// `NOT_APPLICABLE`: the field does not apply to this row.
pub fn not_applicable(text: impl Into<String>) -> Value {
    reason("NOT_APPLICABLE", text, &[])
}

/// Puts `<key>_blank_reason` = `why(key)` beside each `null` value of the object `row` that has
/// no reason yet (its reason keys excepted): a reason the producer already gave stays, so a
/// caller's pass after the row builder's only fills the cells the caller added. Anything but an
/// object is left as it is.
pub fn reason_nulls(row: &mut Value, why: impl Fn(&str) -> Value) {
    let Value::Object(map) = row else {
        return;
    };
    let empty: Vec<String> = map
        .iter()
        .filter(|(key, value)| {
            value.is_null()
                && key.as_str() != "blank_reason"
                && !key.ends_with("_reason")
                && map
                    .get(&format!("{key}_blank_reason"))
                    .is_none_or(Value::is_null)
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in empty {
        let reason = why(&key);
        map.insert(format!("{key}_blank_reason"), reason);
    }
}

/// The paths (`$.a.b[]`) of `null` values with no reason beside them, and of malformed reasons
/// (`…: malformed reason`). A `null` at `k` is explained by a `k_blank_reason` or a row
/// `blank_reason` in the same object: a non-empty sentence or an object with a closed `code` and a
/// `text`. Reason keys (`blank_reason`, `*_reason`) are not values; blank reasons are checked, not
/// walked.
pub fn reasonless_nulls(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    walk(value, "$", &mut out);
    out
}

enum Given {
    Absent,
    Present,
    Malformed,
}

fn given(value: Option<&Value>) -> Given {
    match value {
        None | Some(Value::Null) => Given::Absent,
        Some(Value::String(text)) if text.trim().is_empty() => Given::Absent,
        Some(Value::String(_)) => Given::Present,
        Some(Value::Object(map))
            if map
                .get("code")
                .and_then(Value::as_str)
                .is_some_and(|code| CODES.contains(&code))
                && map
                    .get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|text| !text.trim().is_empty()) =>
        {
            Given::Present
        }
        Some(_) => Given::Malformed,
    }
}

fn walk(value: &Value, path: &str, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let row = given(map.get("blank_reason"));
            for (key, child) in map {
                let here = format!("{path}.{key}");
                if key == "blank_reason" || key.ends_with("_blank_reason") {
                    if matches!(given(Some(child)), Given::Malformed) {
                        out.push(format!("{here}: malformed reason"));
                    }
                    continue;
                }
                if child.is_null() {
                    let own = given(map.get(&format!("{key}_blank_reason")));
                    if !key.ends_with("_reason")
                        && !matches!(own, Given::Present)
                        && !matches!(row, Given::Present)
                    {
                        out.push(here);
                    }
                    continue;
                }
                walk(child, &here, out);
            }
        }
        Value::Array(items) => {
            let here = format!("{path}[]");
            for item in items {
                walk(item, &here, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_null_needs_its_own_or_its_rows_reason() {
        let value = json!({
            "a": null,
            "b": null, "b_blank_reason": not_applicable("해당 없음"),
            "c": null, "c_blank_reason": "원문 사유",
            "rows": [
                {"d": null, "blank_reason": error("읽기 오류", "runtime.sqlite", "locked", None)},
                {"e": null, "blank_reason": null, "skip_reason": null},
                {"f": null, "f_blank_reason": {"text": "코드 없음"}},
                {"g": 1, "g_blank_reason": []},
            ],
        });
        assert_eq!(
            reasonless_nulls(&value),
            [
                "$.a",
                "$.rows[].e",
                "$.rows[].f",
                "$.rows[].f_blank_reason: malformed reason",
                "$.rows[].g_blank_reason: malformed reason",
            ]
        );
        assert_eq!(
            error("읽기 오류", "runtime.sqlite", "locked", None),
            json!({"code": "ERROR", "text": "읽기 오류", "source": "runtime.sqlite", "message": "locked"})
        );
        // A later pass keeps the reason the builder gave and fills only the new blank.
        let mut row = json!({"a": null, "b": null, "b_blank_reason": "빌더 사유"});
        reason_nulls(&mut row, |_| not_applicable("뒤 사유"));
        assert_eq!(row["a_blank_reason"]["text"], "뒤 사유");
        assert_eq!(row["b_blank_reason"], "빌더 사유");
    }
}
