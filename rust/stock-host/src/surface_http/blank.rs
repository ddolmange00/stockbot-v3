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
//!
//! A model may say a repeated reason once: [`intern_reasons`] moves every reason object that
//! occurs more than once into the data's [`REASON_DICT`] (`{"r1": {code, text, …}, …}`) and leaves
//! `{"ref": "r1"}` in each cell (lead 46 2026-10-13: the P-01 drawer's size). A `ref` names an
//! entry of the nearest enclosing object's dictionary (the data's root, also when the data sits in
//! an envelope), or it is malformed.

use std::collections::BTreeMap;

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

/// The key of a model's reason dictionary ([`intern_reasons`]).
pub const REASON_DICT: &str = "reason_dict";

/// Whether `key` holds a blank reason (a row's `blank_reason`, a cell's `<field>_blank_reason`).
fn is_reason_key(key: &str) -> bool {
    key == "blank_reason" || key.ends_with("_blank_reason")
}

/// Says each repeated reason of `data` (a model's data object) once: every reason object that
/// occurs more than once moves into `data[REASON_DICT]` under `r1`, `r2`, … (in the order of
/// first appearance — the data's own key order) and each cell keeps `{"ref": "rN"}`. A sentence
/// reason, and an object reason that occurs once, stay whole. Nothing happens to anything but an
/// object, or to data that already has its dictionary.
pub fn intern_reasons(data: &mut Value) {
    if !data.is_object() || data.get(REASON_DICT).is_some() {
        return;
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    count_reasons(data, &mut counts);
    let mut ids: BTreeMap<String, String> = BTreeMap::new();
    let mut dict = Map::new();
    intern_into(data, &counts, &mut ids, &mut dict);
    if let (Value::Object(map), false) = (data, dict.is_empty()) {
        map.insert(REASON_DICT.into(), Value::Object(dict));
    }
}

fn count_reasons(value: &Value, counts: &mut BTreeMap<String, usize>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                if is_reason_key(key) {
                    if child.is_object() {
                        *counts.entry(child.to_string()).or_default() += 1;
                    }
                } else {
                    count_reasons(child, counts);
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| count_reasons(item, counts)),
        _ => {}
    }
}

fn intern_into(
    value: &mut Value,
    counts: &BTreeMap<String, usize>,
    ids: &mut BTreeMap<String, String>,
    dict: &mut Map<String, Value>,
) {
    match value {
        Value::Object(map) => {
            for (key, child) in map.iter_mut() {
                if !is_reason_key(key) {
                    intern_into(child, counts, ids, dict);
                    continue;
                }
                if !child.is_object() {
                    continue;
                }
                let text = child.to_string();
                if counts.get(&text).copied().unwrap_or(0) < 2 {
                    continue;
                }
                let next = ids.len() + 1;
                let id = ids
                    .entry(text)
                    .or_insert_with(|| format!("r{next}"))
                    .clone();
                dict.entry(id.clone()).or_insert_with(|| child.clone());
                *child = json!({ "ref": id });
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                intern_into(item, counts, ids, dict);
            }
        }
        _ => {}
    }
}

/// The paths (`$.a.b[]`) of `null` values with no reason beside them, and of malformed reasons
/// (`…: malformed reason`). A `null` at `k` is explained by a `k_blank_reason` or a row
/// `blank_reason` in the same object: a non-empty sentence, an object with a closed `code` and a
/// `text`, or a `{"ref"}` to an entry of the nearest enclosing [`REASON_DICT`] that is one. Reason
/// keys (`blank_reason`, `*_reason`) are not values; blank reasons and dictionary entries are
/// checked, not walked.
pub fn reasonless_nulls(value: &Value) -> Vec<String> {
    let mut out = Vec::new();
    walk(value, "$", None, &mut out);
    out
}

enum Given {
    Absent,
    Present,
    Malformed,
}

fn given(value: Option<&Value>, dict: Option<&Map<String, Value>>) -> Given {
    match value {
        None | Some(Value::Null) => Given::Absent,
        Some(Value::String(text)) if text.trim().is_empty() => Given::Absent,
        Some(Value::String(_)) => Given::Present,
        // A dictionary entry is a reason object itself, never another ref.
        Some(Value::Object(map)) if map.len() == 1 && map.contains_key("ref") => {
            match map
                .get("ref")
                .and_then(Value::as_str)
                .and_then(|id| dict?.get(id))
            {
                Some(entry) if entry.get("ref").is_none() => given(Some(entry), None),
                _ => Given::Malformed,
            }
        }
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

fn walk(value: &Value, path: &str, dict: Option<&Map<String, Value>>, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            let dict = map.get(REASON_DICT).and_then(Value::as_object).or(dict);
            let row = given(map.get("blank_reason"), dict);
            for (key, child) in map {
                let here = format!("{path}.{key}");
                if key == REASON_DICT {
                    match child.as_object() {
                        Some(entries) => {
                            for (id, entry) in entries {
                                if !matches!(given(Some(entry), None), Given::Present) {
                                    out.push(format!("{here}.{id}: malformed reason"));
                                }
                            }
                        }
                        None => out.push(format!("{here}: malformed reason")),
                    }
                    continue;
                }
                if is_reason_key(key) {
                    if matches!(given(Some(child), dict), Given::Malformed) {
                        out.push(format!("{here}: malformed reason"));
                    }
                    continue;
                }
                if child.is_null() {
                    let own = given(map.get(&format!("{key}_blank_reason")), dict);
                    if !key.ends_with("_reason")
                        && !matches!(own, Given::Present)
                        && !matches!(row, Given::Present)
                    {
                        out.push(here);
                    }
                    continue;
                }
                walk(child, &here, dict, out);
            }
        }
        Value::Array(items) => {
            let here = format!("{path}[]");
            for item in items {
                walk(item, &here, dict, out);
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
        // The dictionary: a repeated reason is said once, each cell keeps a ref; a ref to no
        // entry is malformed.
        let gone = not_applicable("한 번만 말할 사유");
        let mut model = json!({
            "a": null, "a_blank_reason": gone,
            "rows": [{"b": null, "b_blank_reason": gone}, {"c": null, "c_blank_reason": "문장 사유"}],
            "d": null, "d_blank_reason": not_applicable("한 번 나온 사유"),
        });
        intern_reasons(&mut model);
        assert_eq!(model["a_blank_reason"], json!({"ref": "r1"}));
        assert_eq!(model["rows"][0]["b_blank_reason"], json!({"ref": "r1"}));
        assert_eq!(model[REASON_DICT]["r1"], gone);
        assert_eq!(model["d_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(model["rows"][1]["c_blank_reason"], "문장 사유");
        assert!(reasonless_nulls(&model).is_empty(), "{model}");
        let mut again = model.clone();
        intern_reasons(&mut again);
        assert_eq!(again, model);
        let envelope = json!({"data": model.clone(), "x": null, "x_blank_reason": {"ref": "r1"}});
        assert_eq!(
            reasonless_nulls(&envelope),
            ["$.x", "$.x_blank_reason: malformed reason"]
        );
        let mut bad = model.clone();
        bad[REASON_DICT]["r1"] = json!({"ref": "r1"});
        assert_eq!(
            reasonless_nulls(&bad),
            [
                "$.a",
                "$.a_blank_reason: malformed reason",
                "$.reason_dict.r1: malformed reason",
                "$.rows[].b",
                "$.rows[].b_blank_reason: malformed reason",
            ]
        );
        model["a_blank_reason"] = json!({"ref": "r9"});
        assert_eq!(
            reasonless_nulls(&model),
            ["$.a", "$.a_blank_reason: malformed reason"]
        );
        // A later pass keeps the reason the builder gave and fills only the new blank.
        let mut row = json!({"a": null, "b": null, "b_blank_reason": "빌더 사유"});
        reason_nulls(&mut row, |_| not_applicable("뒤 사유"));
        assert_eq!(row["a_blank_reason"]["text"], "뒤 사유");
        assert_eq!(row["b_blank_reason"], "빌더 사유");
    }
}
