//! The Python spellings the Toss producer's rows carry: `datetime.isoformat()`,
//! `datetime.fromisoformat()`, `repr(float)`, `str(value)` of a JSON scalar and
//! the canonical `json.dumps(…, sort_keys=True, separators=(",", ":"),
//! ensure_ascii=False)` its identities are hashed over.
//!
//! `fromisoformat` and `py_float_repr` are the same subset
//! `stock-host`'s `legacy_import::py` reads (that crate sits above this one, so
//! the functions are repeated rather than imported).

use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use serde_json::Value;

const MICROS_PER_SECOND: i64 = 1_000_000;
/// Korea Standard Time: UTC+9, no daylight saving.
pub const KST_OFFSET_US: i64 = 9 * 3600 * MICROS_PER_SECOND;

/// `datetime.fromtimestamp(us, UTC).isoformat()`:
/// `2026-09-28T05:13:22.123456+00:00`, the fraction omitted when it is zero.
pub fn isoformat_utc(micros: i64) -> Option<String> {
    let moment = DateTime::<Utc>::from_timestamp_micros(micros)?;
    Some(if micros.rem_euclid(MICROS_PER_SECOND) == 0 {
        moment.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
    } else {
        moment.format("%Y-%m-%dT%H:%M:%S%.6f+00:00").to_string()
    })
}

/// The subset of Python 3.12 `datetime.fromisoformat` every producer writes:
/// `YYYY-MM-DD` or `YYYYMMDD`, optionally one separator character, then
/// `HH[:MM[:SS[.f…]]]` (or the basic `HHMMSS`), then `Z` / `±HH[:MM[:SS[.f]]]`
/// / `±HHMM[SS]`. Returns (local wall time as µs since epoch, offset µs).
pub fn fromisoformat(text: &str) -> Option<(i64, Option<i64>)> {
    if !text.is_ascii() {
        return None;
    }
    let bytes = text.as_bytes();
    let (date, rest) = if bytes.len() >= 10 && bytes[4] == b'-' {
        if bytes[5] == b'W' || bytes[7] != b'-' {
            return None;
        }
        (
            (
                digits(&text[0..4])?,
                digits(&text[5..7])?,
                digits(&text[8..10])?,
            ),
            &text[10..],
        )
    } else if bytes.len() >= 8 && bytes[..8].iter().all(u8::is_ascii_digit) {
        (
            (
                digits(&text[0..4])?,
                digits(&text[4..6])?,
                digits(&text[6..8])?,
            ),
            &text[8..],
        )
    } else {
        return None;
    };
    if date.0 < 1 {
        return None;
    }
    let day = NaiveDate::from_ymd_opt(
        i32::try_from(date.0).ok()?,
        u32::try_from(date.1).ok()?,
        u32::try_from(date.2).ok()?,
    )?;
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)?;
    let midnight_us = day
        .signed_duration_since(epoch)
        .num_days()
        .checked_mul(86_400 * MICROS_PER_SECOND)?;
    if rest.is_empty() {
        return Some((midnight_us, None));
    }
    let mut separator = rest.chars();
    separator.next()?;
    let time = separator.as_str();
    let (clock, offset) = match time.find(['+', '-', 'Z']) {
        Some(index) => (&time[..index], Some(&time[index..])),
        None => (time, None),
    };
    let time_us = parse_clock(clock)?;
    let offset_us = match offset {
        None => None,
        Some(text) => Some(parse_offset(text)?),
    };
    Some((midnight_us.checked_add(time_us)?, offset_us))
}

fn digits(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn parse_clock(clock: &str) -> Option<i64> {
    let (whole, fraction) = match clock.find(['.', ',']) {
        Some(index) => (&clock[..index], Some(&clock[index + 1..])),
        None => (clock, None),
    };
    let parts: Vec<&str> = if whole.contains(':') {
        whole.split(':').collect()
    } else {
        whole
            .as_bytes()
            .chunks(2)
            .map(|chunk| std::str::from_utf8(chunk).unwrap_or(""))
            .collect()
    };
    if parts.is_empty() || parts.len() > 3 || parts.iter().any(|part| part.len() != 2) {
        return None;
    }
    let hour = digits(parts[0])?;
    let minute = parts.get(1).map_or(Some(0), |part| digits(part))?;
    let second = parts.get(2).map_or(Some(0), |part| digits(part))?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    if fraction.is_some() && parts.len() != 3 {
        return None;
    }
    let micros = match fraction {
        None => 0,
        Some(text) => {
            if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let mut padded: String = text.chars().take(6).collect();
            while padded.len() < 6 {
                padded.push('0');
            }
            padded.parse::<i64>().ok()?
        }
    };
    Some(((hour * 60 + minute) * 60 + second) * MICROS_PER_SECOND + micros)
}

fn parse_offset(text: &str) -> Option<i64> {
    if text == "Z" {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let magnitude = parse_clock(&text[1..])?;
    if magnitude >= 86_400 * MICROS_PER_SECOND {
        return None;
    }
    Some(sign * magnitude)
}

/// `datetime.fromisoformat(text.replace("Z", "+00:00"))` as an instant:
/// (µs since epoch with a naive time read as UTC, whether it had an offset).
pub fn fromisoformat_utc(text: &str) -> Option<(i64, bool)> {
    let replaced = text.replace('Z', "+00:00");
    let (local_us, offset_us) = fromisoformat(&replaced)?;
    Some((
        local_us.checked_sub(offset_us.unwrap_or(0))?,
        offset_us.is_some(),
    ))
}

/// The KST calendar date of an instant, `YYYY-MM-DD`.
pub fn kst_date(micros: i64) -> Option<String> {
    let moment = DateTime::<Utc>::from_timestamp_micros(micros)?;
    Some(
        moment
            .with_timezone(&FixedOffset::east_opt(9 * 3600)?)
            .format("%Y-%m-%d")
            .to_string(),
    )
}

/// `toss_account_ledger._kst_date(observed_at)`: parse (a naive time is UTC),
/// convert to KST, date.
pub fn kst_date_of(observed_at: &str) -> Option<String> {
    kst_date(fromisoformat_utc(observed_at)?.0)
}

/// Python `repr(float)`: the shortest round-trip digits, fixed notation for a
/// decimal exponent in `-4..16`, otherwise `d.ddde±XX`.
pub fn py_float_repr(value: f64) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "inf" } else { "-inf" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.0"
        } else {
            "0.0"
        }
        .to_string();
    }
    let scientific = format!("{value:e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return scientific;
    };
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let decpt = exponent + 1;
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    if decpt <= -4 || decpt > 16 {
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let shown = decpt - 1;
        out.push('e');
        out.push(if shown < 0 { '-' } else { '+' });
        out.push_str(&format!("{:02}", shown.unsigned_abs()));
    } else if decpt <= 0 {
        out.push_str("0.");
        for _ in 0..decpt.unsigned_abs() {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        let point = decpt.unsigned_abs() as usize;
        if digits.len() <= point {
            out.push_str(&digits);
            for _ in digits.len()..point {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            out.push_str(&digits[..point]);
            out.push('.');
            out.push_str(&digits[point..]);
        }
    }
    out
}

/// Python `str(value)` of a JSON scalar as `json.loads` produced it: a string
/// as is, an integer's digits, a float's `repr`, `True`/`False`/`None`.
/// `None` for an array or an object.
pub fn py_str(value: &Value) -> Option<String> {
    Some(match value {
        Value::String(text) => text.clone(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Null => "None".to_string(),
        Value::Number(number) => {
            if number.is_i64() || number.is_u64() {
                number.to_string()
            } else {
                py_float_repr(number.as_f64()?)
            }
        }
        Value::Array(_) | Value::Object(_) => return None,
    })
}

/// Python truthiness of a JSON value.
pub fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

/// `json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"))`
/// for a document of strings, `null`s, booleans, integers, objects and arrays
/// (the identities the producer hashes carry no float). `serde_json`'s map is
/// ordered by key and its string escapes are Python's set with `ensure_ascii`
/// off (`"`, `\`, the control characters; lower-case `\u00XX`).
pub fn canonical_json(value: &Value) -> String {
    // Map order is key order: this crate's serde_json has no `preserve_order`.
    serde_json::to_string(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn isoformat_matches_python() {
        let at = fromisoformat_utc("2026-09-28T05:13:22.123456+00:00")
            .unwrap()
            .0;
        assert_eq!(
            isoformat_utc(at).unwrap(),
            "2026-09-28T05:13:22.123456+00:00"
        );
        let whole = fromisoformat_utc("2026-09-28T05:13:22+00:00").unwrap().0;
        assert_eq!(isoformat_utc(whole).unwrap(), "2026-09-28T05:13:22+00:00");
        assert_eq!(
            fromisoformat_utc("2026-09-24T09:30:00").unwrap(),
            (fromisoformat_utc("2026-09-24T09:30:00Z").unwrap().0, false)
        );
        assert_eq!(
            kst_date_of("2026-09-27T15:00:00+00:00").unwrap(),
            "2026-09-28"
        );
        assert_eq!(kst_date_of("2026-09-27T14:59:59Z").unwrap(), "2026-09-27");
    }

    #[test]
    fn float_repr_and_str_match_python() {
        for (value, python) in [
            (1390.0, "1390.0"),
            (1387.84, "1387.84"),
            (0.1, "0.1"),
            (1e16, "1e+16"),
            (1.5e-5, "1.5e-05"),
            (123456789012345.6, "123456789012345.6"),
        ] {
            assert_eq!(py_float_repr(value), python);
        }
        assert_eq!(py_str(&json!(12)).unwrap(), "12");
        assert_eq!(py_str(&json!(100.0)).unwrap(), "100.0");
        assert_eq!(py_str(&json!("1.50")).unwrap(), "1.50");
        assert_eq!(py_str(&json!(true)).unwrap(), "True");
    }

    #[test]
    fn canonical_json_is_pythons_sorted_compact_form() {
        let value = json!({"b": ["x", null], "a": {"é": "\"\n"}});
        assert_eq!(
            canonical_json(&value),
            "{\"a\":{\"é\":\"\\\"\\n\"},\"b\":[\"x\",null]}"
        );
    }
}
