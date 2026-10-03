//! Python value rules the desk projections are written in (`float()`, `str(x or "")`,
//! `isinstance`, `==` between numbers, `format(x, "g")`, `datetime.isoformat`). Each helper
//! names the Python expression it reproduces; the general ones live in [`super::super::py`].

use serde_json::{Map, Number, Value};

use super::super::py::{fromisoformat_utc, py_str, py_strip, truthy};

/// Python `float(value)` (any result, finite or not): numbers, `bool` (`float(True) == 1.0`)
/// and numeric strings (surrounding whitespace, `_` between digits, `inf`/`nan`); `None` for
/// everything `float()` refuses.
pub fn float_py(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        Value::Number(number) => number.as_f64(),
        Value::String(text) => parse_float_text(py_strip(text)),
        _ => None,
    }
}

fn parse_float_text(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    let cleaned;
    let text = if text.contains('_') {
        // Python accepts one `_` between two digits only.
        let bytes = text.as_bytes();
        for (index, byte) in bytes.iter().enumerate() {
            if *byte == b'_' {
                let before = index.checked_sub(1).map(|i| bytes[i]);
                let after = bytes.get(index + 1).copied();
                if !before.is_some_and(|b| b.is_ascii_digit())
                    || !after.is_some_and(|b| b.is_ascii_digit())
                {
                    return None;
                }
            }
        }
        cleaned = text.replace('_', "");
        cleaned.as_str()
    } else {
        text
    };
    let lower = text.to_ascii_lowercase();
    let unsigned = lower.trim_start_matches(['+', '-']);
    if unsigned.len() + 1 < lower.len() {
        return None; // more than one sign
    }
    match unsigned {
        "inf" | "infinity" => {
            return Some(if lower.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            });
        }
        "nan" => return Some(f64::NAN),
        _ => {}
    }
    // Rust accepts the same decimal grammar for everything else (`1.`, `.5`, `1e5`, `+1`).
    if !unsigned
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'e' | b'+' | b'-'))
    {
        return None;
    }
    text.parse::<f64>().ok()
}

/// `stockbot.surface.desk_sections.common._finite` / `public_figure_digest._finite`:
/// `float(v)` when finite (a `bool` is accepted, as `float()` accepts it).
pub fn finite(value: Option<&Value>) -> Option<f64> {
    float_py(value).filter(|number| number.is_finite())
}

/// `macro_interpretation._number`: like [`finite`] but a `bool` is refused.
pub fn number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Bool(_)) => None,
        other => finite(other),
    }
}

/// A float as a JSON value (`None` → `null`).
pub fn float_value(value: Option<f64>) -> Value {
    value
        .and_then(Number::from_f64)
        .map_or(Value::Null, Value::Number)
}

/// `str(value or "")`.
pub fn str_or_empty(value: Option<&Value>) -> String {
    match value {
        Some(value) if truthy(value) => py_str(value),
        _ => String::new(),
    }
}

/// `str(value or "") or None`.
pub fn text_or_none(value: Option<&Value>) -> Value {
    let text = str_or_empty(value);
    if text.is_empty() {
        Value::Null
    } else {
        Value::String(text)
    }
}

/// `value if isinstance(value, str) else None`.
pub fn str_only(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(text)) => Value::String(text.clone()),
        _ => Value::Null,
    }
}

/// `isinstance(value, int) and not isinstance(value, bool)` (a JSON integer).
pub fn is_int(value: Option<&Value>) -> bool {
    matches!(value, Some(Value::Number(number)) if number.is_i64() || number.is_u64())
}

/// `dict.get(key)` cloned (`None` → `null`).
pub fn get(map: &Map<String, Value>, key: &str) -> Value {
    map.get(key).cloned().unwrap_or(Value::Null)
}

/// `isinstance(value, dict)`.
pub fn as_map(value: Option<&Value>) -> Option<&Map<String, Value>> {
    value.and_then(Value::as_object)
}

/// Python `a == b` for JSON values: numbers compare by value (`300 == 300.0`, `True == 1`),
/// containers element-wise.
pub fn py_eq(a: &Value, b: &Value) -> bool {
    fn numeric(value: &Value) -> Option<f64> {
        match value {
            Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
            Value::Number(number) => number.as_f64(),
            _ => None,
        }
    }
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(x), Some(y)) = (x.as_i64(), y.as_i64()) {
                x == y
            } else if let (Some(x), Some(y)) = (x.as_u64(), y.as_u64()) {
                x == y
            } else {
                x.as_f64() == y.as_f64()
            }
        }
        (Value::Bool(_), Value::Number(_)) | (Value::Number(_), Value::Bool(_)) => {
            numeric(a) == numeric(b)
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| py_eq(x, y))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, value)| y.get(key).is_some_and(|other| py_eq(value, other)))
        }
        _ => a == b,
    }
}

/// `datetime.fromisoformat(str(value).replace("Z", "+00:00"))` kept only when it carries a
/// zone (`macro_interpretation._instant`: a naive time is `None`); µs since the epoch.
pub fn aware_instant(value: Option<&Value>) -> Option<i64> {
    let text = value.map_or_else(|| "None".to_string(), py_str);
    match fromisoformat_utc(&text)? {
        (instant, true) => Some(instant),
        (_, false) => None,
    }
}

/// `str(value or "").strip()` parsed by `fromisoformat` (every `Z` replaced), a naive time
/// read as UTC (`public_figure_digest._instant`, `readers._parse_utc_instant`).
pub fn utc_instant(value: Option<&Value>) -> Option<i64> {
    let text = str_or_empty(value);
    let text = py_strip(&text);
    if text.is_empty() {
        return None;
    }
    fromisoformat_utc(text).map(|(instant, _)| instant)
}

/// `datetime.isoformat()` of a UTC instant (`+00:00`; microseconds only when non-zero).
pub fn isoformat_utc(micros: i64) -> Option<String> {
    let moment = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(micros)?;
    let text = if micros.rem_euclid(1_000_000) == 0 {
        moment.format("%Y-%m-%dT%H:%M:%S+00:00")
    } else {
        moment.format("%Y-%m-%dT%H:%M:%S%.6f+00:00")
    };
    Some(text.to_string())
}

/// `datetime.isoformat(timespec="seconds")` of a UTC instant with `+00:00` → `Z`
/// (`kr_macro_calendar._zulu`).
pub fn zulu_seconds(micros: i64) -> Option<String> {
    let moment = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(micros)?;
    Some(moment.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}

/// `datetime.fromtimestamp(seconds, UTC)` (the C implementation rounds the fraction to the
/// microsecond, half to even) as µs since the epoch.
pub fn from_timestamp(seconds: f64) -> Option<i64> {
    if !seconds.is_finite() {
        return None;
    }
    let whole = seconds.trunc();
    let micros = ((seconds - whole) * 1e6).round_ties_even();
    let total = (whole as i64)
        .checked_mul(1_000_000)?
        .checked_add(micros as i64)?;
    Some(total)
}

/// Python `format(value, "g")` (precision 6).
pub fn format_g(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    // Round to 6 significant digits first; the exponent of the rounded value decides.
    let scientific = format!("{value:.5e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if (-4..6).contains(&exponent) {
        let decimals = usize::try_from(5 - exponent).unwrap_or(0);
        let fixed = format!("{value:.decimals$}");
        strip_zeros(&fixed)
    } else {
        let mantissa = strip_zeros(mantissa);
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{mantissa}e{sign}{:02}", exponent.abs())
    }
}

fn strip_zeros(text: &str) -> String {
    if !text.contains('.') {
        return text.to_string();
    }
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Python `f"{value:+.2f}%"`.
pub fn signed_pct(value: f64) -> String {
    format!("{value:+.2}%")
}

/// `math.isclose(a, b, rel_tol=0, abs_tol=tol)`.
pub fn isclose_abs(a: f64, b: f64, tol: f64) -> bool {
    if a == b {
        return true;
    }
    if a.is_infinite() || b.is_infinite() {
        return false;
    }
    (a - b).abs() <= tol
}

/// `isinstance(value, float) and not math.isfinite(value)` → the reported marker, else the value
/// (`macro_interpretation._reported_scalar`; JSON carries no non-finite float, so this is the value).
pub fn reported_scalar(value: Option<&Value>) -> Value {
    value.cloned().unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn float_follows_python() {
        assert_eq!(float_py(Some(&json!(true))), Some(1.0));
        assert_eq!(float_py(Some(&json!(" 1_000.5 "))), Some(1000.5));
        assert_eq!(float_py(Some(&json!("1__0"))), None);
        assert_eq!(float_py(Some(&json!("abc"))), None);
        assert!(float_py(Some(&json!("NaN"))).unwrap().is_nan());
        assert_eq!(float_py(Some(&json!("-Infinity"))), Some(f64::NEG_INFINITY));
        assert_eq!(finite(Some(&json!("inf"))), None);
        assert_eq!(number(Some(&json!(true))), None);
        assert_eq!(float_py(Some(&json!(null))), None);
    }

    #[test]
    fn format_g_follows_python() {
        for (value, text) in [
            (237.0, "237"),
            (0.4, "0.4"),
            (-0.30000000000000004, "-0.3"),
            (1234567.0, "1.23457e+06"),
            (0.0001, "0.0001"),
            (0.00001234, "1.234e-05"),
            (999999.5, "1e+06"),
            (100000.0, "100000"),
            (2.5, "2.5"),
        ] {
            assert_eq!(format_g(value), text, "{value}");
        }
    }

    #[test]
    fn equality_is_python_equality() {
        assert!(py_eq(&json!(300), &json!(300.0)));
        assert!(py_eq(&json!({"a": [1, true]}), &json!({"a": [1.0, 1]})));
        assert!(!py_eq(&json!("1"), &json!(1)));
    }
}
