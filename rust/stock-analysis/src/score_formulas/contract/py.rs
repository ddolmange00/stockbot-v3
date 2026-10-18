//! The Python the contract checks run on, over a stored JSON value: the exception a check raises
//! ([`Fail`] — the class decides which `except` catches it and whether the refusal's text is a
//! `CompanyAnalysisContractError`'s), the module helpers (`_text`, `_optional_text`, `_iso`,
//! `_finite`, `_calendar_date`, `_array`) and the built-ins the checks lean on: `isinstance` on JSON
//! types (a `bool` is an `int`), `==` across `int`/`float`/`bool`, `in` on a set (an unhashable
//! `list`/`dict` raises `TypeError`) and on a tuple, `tuple(value)`, `repr`, `date.fromisoformat`,
//! `math.isclose`.

use chrono::NaiveDate;
use serde_json::{Map, Value};
use stock_data::bars_ingest::pyrepr::str_repr;

use super::super::fromisoformat;
use crate::py_compat::{PyValue, py_strip};

/// The exception a check raises, with its `str()`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Fail {
    /// `CompanyAnalysisContractError` (a `ValueError`): the refusal the score job logs verbatim.
    Contract(String),
    /// Another `ValueError` (the evidence, daily-basis and US-research modules' own, a built-in's).
    Value(String),
    /// `TypeError` (a value of the wrong Python type reached an operation; also the
    /// `AttributeError` / `KeyError` a missing method or key raises — none of them is a
    /// `ValueError`, so no `except ValueError` catches them).
    Type(String),
}

impl Fail {
    /// `str(exc)`.
    pub(crate) fn message(&self) -> &str {
        match self {
            Fail::Contract(text) | Fail::Value(text) | Fail::Type(text) => text,
        }
    }

    /// `type(exc).__name__` (an `AttributeError` / `KeyError` is named `TypeError`).
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Fail::Contract(_) => "CompanyAnalysisContractError",
            Fail::Value(_) => "ValueError",
            Fail::Type(_) => "TypeError",
        }
    }
}

/// A check's outcome.
pub(crate) type Py<T> = std::result::Result<T, Fail>;

/// `CompanyAnalysisContractError(message)`.
pub(crate) fn ca(message: impl Into<String>) -> Fail {
    Fail::Contract(message.into())
}

/// `ValueError(message)`.
pub(crate) fn value_error(message: impl Into<String>) -> Fail {
    Fail::Value(message.into())
}

/// `TypeError(message)`.
pub(crate) fn type_error(message: impl Into<String>) -> Fail {
    Fail::Type(message.into())
}

// ── types ──────────────────────────────────────────────────────────────────────────────────

/// `type(value).__name__` of a stored value (`None` when absent).
pub(crate) fn type_name(value: Option<&Value>) -> &'static str {
    match value {
        None | Some(Value::Null) => "NoneType",
        Some(Value::Bool(_)) => "bool",
        Some(Value::Number(number)) if number.is_i64() || number.is_u64() => "int",
        Some(Value::Number(_)) => "float",
        Some(Value::String(_)) => "str",
        Some(Value::Array(_)) => "list",
        Some(Value::Object(_)) => "dict",
    }
}

/// `value is None` (absent or `null`).
pub(crate) fn is_none(value: Option<&Value>) -> bool {
    value.is_none_or(Value::is_null)
}

/// `isinstance(value, int)` — a `bool` is one (`True` = 1).
pub(crate) fn py_int(value: Option<&Value>) -> Option<i128> {
    match value {
        Some(Value::Bool(flag)) => Some(i128::from(*flag)),
        _ => strict_int(value),
    }
}

/// `type(value) is int` (equally `not isinstance(value, bool) and isinstance(value, int)`).
pub(crate) fn strict_int(value: Option<&Value>) -> Option<i128> {
    let Some(Value::Number(number)) = value else {
        return None;
    };
    if let Some(i) = number.as_i64() {
        Some(i128::from(i))
    } else {
        number.as_u64().map(i128::from)
    }
}

/// `not isinstance(value, bool) and isinstance(value, (int, float))` as a float (a JSON number is
/// always finite).
pub(crate) fn number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(number)) => number.as_f64(),
        _ => None,
    }
}

/// Python truthiness (`None` for an absent key).
pub(crate) fn truthy(value: Option<&Value>) -> bool {
    super::super::truthy(value)
}

/// `a == b` as Python compares two stored values: numbers by value across `int`, `float` and
/// `bool`, a `dict` regardless of order (an absent value is `None`).
pub(crate) fn py_eq(a: Option<&Value>, b: Option<&Value>) -> bool {
    let null = Value::Null;
    PyValue::from(a.unwrap_or(&null)).py_eq(&PyValue::from(b.unwrap_or(&null)))
}

/// `repr(value)`.
pub(crate) fn repr(value: Option<&Value>) -> String {
    match value {
        None => "None".to_string(),
        Some(found) => PyValue::from(found).py_repr(),
    }
}

/// `repr(text)`.
pub(crate) fn repr_text(text: &str) -> String {
    str_repr(text)
}

/// `value in {texts}` for a set of `str`: a `list` or `dict` is unhashable (`TypeError`); any
/// other non-`str` is hashable and never equal to one.
pub(crate) fn in_text_set(value: Option<&Value>, set: &[&str]) -> Py<bool> {
    match value {
        Some(Value::String(text)) => Ok(set.contains(&text.as_str())),
        Some(found @ (Value::Array(_) | Value::Object(_))) => Err(type_error(format!(
            "unhashable type: '{}'",
            type_name(Some(found))
        ))),
        _ => Ok(false),
    }
}

/// `tuple(value)` of a stored value: a `list`'s items, a `str`'s characters, a `dict`'s keys;
/// anything else is not iterable (`TypeError`).
pub(crate) fn py_tuple(value: &Value) -> Py<Vec<Value>> {
    match value {
        Value::Array(items) => Ok(items.clone()),
        Value::String(text) => Ok(text
            .chars()
            .map(|ch| Value::String(ch.to_string()))
            .collect()),
        Value::Object(map) => Ok(map.keys().map(|key| Value::String(key.clone())).collect()),
        other => Err(type_error(format!(
            "'{}' object is not iterable",
            type_name(Some(other))
        ))),
    }
}

/// `tuple(raw.get(name, ()))`.
pub(crate) fn tuple_or_empty(raw: &Map<String, Value>, name: &str) -> Py<Vec<Value>> {
    match raw.get(name) {
        None => Ok(Vec::new()),
        Some(value) => py_tuple(value),
    }
}

/// `len(set(items)) != len(items)` for hashable items (`TypeError` for a `list` or `dict` among
/// them); equal numbers across `int`/`float`/`bool` are one member.
pub(crate) fn has_duplicates(items: &[Value]) -> Py<bool> {
    for item in items {
        if matches!(item, Value::Array(_) | Value::Object(_)) {
            return Err(type_error(format!(
                "unhashable type: '{}'",
                type_name(Some(item))
            )));
        }
    }
    Ok(items
        .iter()
        .enumerate()
        .any(|(i, item)| items[..i].iter().any(|seen| py_eq(Some(seen), Some(item)))))
}

/// `any(not isinstance(item, str) or not item.strip() for item in items)`.
pub(crate) fn any_blank(items: &[Value]) -> bool {
    items
        .iter()
        .any(|item| !matches!(item, Value::String(text) if !py_strip(text).is_empty()))
}

/// `math.isclose(a, b, rel_tol=rel, abs_tol=abs)`.
pub(crate) fn isclose(a: f64, b: f64, rel: f64, abs: f64) -> bool {
    if a == b {
        return true;
    }
    if a.is_infinite() || b.is_infinite() {
        return false;
    }
    let diff = (b - a).abs();
    diff <= (rel * b.abs()).max(rel * a.abs()) || diff <= abs
}

// ── the module helpers ────────────────────────────────────────────────────────────────────

/// `isinstance(value, str) and value.strip()`.
pub(crate) fn nonblank(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::String(text)) if !py_strip(text).is_empty() => Some(text.as_str()),
        _ => None,
    }
}

/// `_text(value, name)`.
pub(crate) fn text<'a>(value: Option<&'a Value>, name: &str) -> Py<&'a str> {
    nonblank(value).ok_or_else(|| ca(format!("{name} must be a non-empty string")))
}

/// `_optional_text(value, name)`.
pub(crate) fn optional_text<'a>(value: Option<&'a Value>, name: &str) -> Py<Option<&'a str>> {
    if is_none(value) {
        Ok(None)
    } else {
        text(value, name).map(Some)
    }
}

/// Why a text is not an aware instant.
pub(crate) enum Aware {
    /// `datetime.fromisoformat` refused it.
    Unreadable,
    /// It holds no offset.
    Naive,
}

/// `datetime.fromisoformat(text.replace("Z", "+00:00"))` of an aware instant, µs since the epoch.
pub(crate) fn aware_instant(text: &str) -> std::result::Result<i64, Aware> {
    match fromisoformat(&text.replace('Z', "+00:00")) {
        None => Err(Aware::Unreadable),
        Some((_, None)) => Err(Aware::Naive),
        Some((local, Some(offset))) => local.checked_sub(offset).ok_or(Aware::Unreadable),
    }
}

/// `_iso(value, name)` → the instant.
pub(crate) fn iso(value: Option<&Value>, name: &str) -> Py<i64> {
    let text = text(value, name)?;
    aware_instant(text).map_err(|why| match why {
        Aware::Unreadable => ca(format!("{name} must be ISO-8601")),
        Aware::Naive => ca(format!("{name} must include timezone")),
    })
}

/// `_finite(value, name)`.
pub(crate) fn finite(value: Option<&Value>, name: &str) -> Py<Option<f64>> {
    if is_none(value) {
        return Ok(None);
    }
    number(value)
        .map(Some)
        .ok_or_else(|| ca(format!("{name} must be finite when present")))
}

/// `_finite(value, name, positive=True)`.
pub(crate) fn positive(value: Option<&Value>, name: &str) -> Py<Option<f64>> {
    let found = finite(value, name)?;
    if found.is_some_and(|x| x <= 0.0) {
        return Err(ca(format!("{name} must be positive")));
    }
    Ok(found)
}

/// `datetime.strptime(text, "%Y-%m-%d")`: four digits, a month `1[0-2]|0[1-9]|[1-9]`, a day
/// `3[01]|[12]\d|0[1-9]|[1-9]| [1-9]`, a real calendar date from year 1.
pub(crate) fn strptime_date(text: &str) -> Option<NaiveDate> {
    let mut parts = text.split('-');
    let (year, month, day) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let all_digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    let day = day
        .strip_prefix(' ')
        .filter(|d| d.len() == 1)
        .unwrap_or(day);
    if year.len() != 4
        || !all_digits(year)
        || !(1..=2).contains(&month.len())
        || !all_digits(month)
        || !(1..=2).contains(&day.len())
        || !all_digits(day)
    {
        return None;
    }
    let (y, m, d): (i32, u32, u32) = (year.parse().ok()?, month.parse().ok()?, day.parse().ok()?);
    if y < 1 || m == 0 || d == 0 {
        return None;
    }
    NaiveDate::from_ymd_opt(y, m, d)
}

/// `_calendar_date(value, name)`.
pub(crate) fn calendar_date<'a>(value: Option<&'a Value>, name: &str) -> Py<&'a str> {
    let text = text(value, name)?;
    let Some(day) = strptime_date(text) else {
        return Err(ca(format!("{name} must be YYYY-MM-DD")));
    };
    if day.format("%Y-%m-%d").to_string() != text {
        return Err(ca(format!("{name} must be canonical")));
    }
    Ok(text)
}

/// `_array(raw, name)`.
pub(crate) fn array<'a>(raw: &'a Map<String, Value>, name: &str) -> Py<&'a [Value]> {
    raw.get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or_else(|| ca(format!("{name} must be an array")))
}

/// Digits only, as a number.
fn digits(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `date.fromisoformat(text)` (CPython 3.12): `YYYY-MM-DD`, `YYYYMMDD` or an ISO week date
/// (`YYYY-Www-D` · `YYYYWwwD`); a text of that shape whose fields are out of range raises the
/// field's own `ValueError` (year, then month, then day), any other text `Invalid isoformat string`.
pub(crate) fn date_from_text(text: &str) -> Py<NaiveDate> {
    let invalid = || value_error(format!("Invalid isoformat string: {}", repr_text(text)));
    if !text.is_ascii() {
        return Err(invalid());
    }
    let bytes = text.as_bytes();
    let week = match bytes.len() {
        10 if bytes[4] == b'-' && bytes[5] == b'W' && bytes[8] == b'-' => {
            Some((&text[0..4], &text[6..8], &text[9..10]))
        }
        8 if bytes[4] == b'W' => Some((&text[0..4], &text[5..7], &text[7..8])),
        _ => None,
    };
    if let Some((year, number, weekday)) = week {
        let (Some(year), Some(number), Some(weekday)) =
            (digits(year), digits(number), digits(weekday))
        else {
            return Err(invalid());
        };
        let weekday = match weekday {
            1 => chrono::Weekday::Mon,
            2 => chrono::Weekday::Tue,
            3 => chrono::Weekday::Wed,
            4 => chrono::Weekday::Thu,
            5 => chrono::Weekday::Fri,
            6 => chrono::Weekday::Sat,
            7 => chrono::Weekday::Sun,
            _ => return Err(invalid()),
        };
        let year = i32::try_from(year).map_err(|_| invalid())?;
        return NaiveDate::from_isoywd_opt(year, number, weekday).ok_or_else(invalid);
    }
    let fields = match bytes.len() {
        10 if bytes[4] == b'-' && bytes[7] == b'-' => (
            digits(&text[0..4]),
            digits(&text[5..7]),
            digits(&text[8..10]),
        ),
        8 => (
            digits(&text[0..4]),
            digits(&text[4..6]),
            digits(&text[6..8]),
        ),
        _ => return Err(invalid()),
    };
    let (Some(year), Some(month), Some(day)) = fields else {
        return Err(invalid());
    };
    if year == 0 {
        return Err(value_error("year 0 is out of range"));
    }
    if !(1..=12).contains(&month) {
        return Err(value_error("month must be in 1..12"));
    }
    let year = i32::try_from(year).map_err(|_| invalid())?;
    NaiveDate::from_ymd_opt(year, month, day)
        .ok_or_else(|| value_error("day is out of range for month"))
}

/// `date.fromisoformat(value)` of a stored value (a non-`str` is a `TypeError`).
pub(crate) fn date_fromisoformat(value: Option<&Value>) -> Py<NaiveDate> {
    match value {
        Some(Value::String(text)) => date_from_text(text),
        _ => Err(type_error("fromisoformat: argument must be str")),
    }
}

/// The `ValueError` `datetime.fromisoformat(text)` raises for a text it refuses: its date part's
/// own error ([`date_from_text`]) where that part fails, else `Invalid isoformat string`. (CPython
/// names an out-of-range clock field too — `hour must be in 0..23` — which no stored instant has.)
pub(crate) fn datetime_refusal(text: &str) -> Fail {
    let head: String = text.chars().take(10).collect();
    match date_from_text(&head) {
        Err(Fail::Value(why)) if !why.starts_with("Invalid isoformat") => value_error(why),
        _ => value_error(format!("Invalid isoformat string: {}", repr_text(text))),
    }
}

/// The object of a stored value, or the `isinstance(raw, dict)` refusal `message`.
pub(crate) fn object<'a>(value: Option<&'a Value>, message: &str) -> Py<&'a Map<String, Value>> {
    value.and_then(Value::as_object).ok_or_else(|| ca(message))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn python_value_rules() {
        assert_eq!(py_int(Some(&json!(true))), Some(1));
        assert_eq!(strict_int(Some(&json!(true))), None);
        assert!(py_eq(Some(&json!(1)), Some(&json!(1.0))));
        assert!(py_eq(Some(&json!(true)), Some(&json!(1))));
        assert!(py_eq(None, Some(&json!(null))));
        assert_eq!(repr(Some(&json!(true))), "True");
        assert_eq!(repr(Some(&json!(["a"]))), "['a']");
        assert!(matches!(
            in_text_set(Some(&json!(["a"])), &["a"]),
            Err(Fail::Type(_))
        ));
        assert_eq!(in_text_set(Some(&json!(1)), &["a"]), Ok(false));
        assert_eq!(
            py_tuple(&json!("ab")).unwrap(),
            vec![json!("a"), json!("b")]
        );
        assert!(py_tuple(&json!(null)).is_err());
        assert_eq!(has_duplicates(&[json!(1), json!(1.0)]), Ok(true));
        assert!(isclose(1.0, 1.0 + 1e-12, 1e-9, 1e-6));
        assert!(!isclose(1.0, 1.1, 1e-9, 1e-6));
        assert!(strptime_date("2026-1-5").is_some());
        assert!(strptime_date("2026-01- 5").is_some());
        assert!(strptime_date("0000-01-01").is_none());
        assert!(strptime_date("2026-02-30").is_none());
        assert_eq!(
            calendar_date(Some(&json!("2026-1-5")), "d"),
            Err(ca("d must be canonical"))
        );
        assert_eq!(
            date_fromisoformat(Some(&json!("2026-13-01"))),
            Err(value_error("month must be in 1..12"))
        );
    }
}
