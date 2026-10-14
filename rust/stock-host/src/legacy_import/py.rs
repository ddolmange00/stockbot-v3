//! Python value semantics the ported projection rules depend on.
//!
//! The legacy readers are Python; their rules lean on Python behaviour that
//! Rust does not share by default: truthiness (`x or y`), `str(x)` of an
//! arbitrary JSON value, `str.strip()`'s whitespace set, `str.splitlines()`'s
//! line boundaries, `round(x, n)`, float `repr`, and the lenient
//! `datetime.fromisoformat`. Each helper here is the one place that behaviour
//! is reproduced, so a projection reads like the Python it ports.
//!
//! Known, documented divergences (hostile input only — no producer writes it):
//! a dict's `repr` follows `serde_json`'s key order rather than insertion
//! order, an integer beyond `u64`/`i64` is read as a float, and ISO week dates
//! (`2026-W39-2`) are not parsed (Python parses them; here they are unknown,
//! which is the fail-safe direction for every freshness rule that reads them).

use serde_json::{Number, Value};

/// Python `bool(value)`.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number_truthy(number),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

fn number_truthy(number: &Number) -> bool {
    if let Some(int) = number.as_i64() {
        int != 0
    } else if let Some(int) = number.as_u64() {
        int != 0
    } else {
        number.as_f64().is_some_and(|float| float != 0.0)
    }
}

/// Python truthiness of `mapping.get(key)` (absent = `None` = falsy).
pub fn truthy_opt(value: Option<&Value>) -> bool {
    value.is_some_and(truthy)
}

/// Python `a or b`: the first truthy operand, else the last one.
pub fn or<'a>(first: Option<&'a Value>, second: Option<&'a Value>) -> Option<&'a Value> {
    if truthy_opt(first) { first } else { second }
}

/// Python `str(value)`.
pub fn py_str(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => py_repr(other),
    }
}

/// Python `str(value)` where an absent key reads as `None`.
pub fn py_str_opt(value: Option<&Value>) -> String {
    value.map_or_else(|| "None".to_string(), py_str)
}

/// Python `repr(value)`.
pub fn py_repr(value: &Value) -> String {
    match value {
        Value::Null => "None".to_string(),
        Value::Bool(true) => "True".to_string(),
        Value::Bool(false) => "False".to_string(),
        Value::Number(number) => number_repr(number),
        Value::String(text) => py_str_repr(text),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(py_repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(key, item)| format!("{}: {}", py_str_repr(key), py_repr(item)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn number_repr(number: &Number) -> String {
    if number.is_i64() || number.is_u64() {
        number.to_string()
    } else {
        number
            .as_f64()
            .map_or_else(|| number.to_string(), py_float_repr)
    }
}

/// Python `repr(str)`: single quotes unless the text holds `'` and no `"`.
/// Printable non-ASCII characters are kept as-is, as CPython does for the
/// common scripts; C0/C1 controls are escaped.
pub fn py_str_repr(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(text.len() + 2);
    out.push(quote);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c == quote => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 0x20 || (0x7f..0xa0).contains(&(c as u32)) => {
                out.push_str(&format!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push(quote);
    out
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
    // `{:e}` is Rust's shortest round-trip rendering: "-1.2345e-7".
    let scientific = format!("{value:e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return scientific;
    };
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    // value = 0.d1d2…dn × 10^decpt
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

/// Python `round(value, ndigits)` for a float: correctly rounded, ties to even
/// on the exact binary value. Rust's fixed-precision formatting rounds the same
/// way, so the decimal string is the rounding and parsing it back is exact.
pub fn py_round(value: f64, ndigits: usize) -> f64 {
    if !value.is_finite() {
        return value;
    }
    format!("{value:.ndigits$}").parse().unwrap_or(value)
}

/// Python `f"{value:.{ndigits}f}"`.
pub fn py_fixed(value: f64, ndigits: usize) -> String {
    format!("{value:.ndigits$}")
}

/// `str.isspace()` for one character.
pub fn is_py_space(ch: char) -> bool {
    matches!(
        ch,
        '\t'..='\r'
            | '\u{1c}'..='\u{1f}'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
    )
}

/// Python `str.strip()`.
pub fn py_strip(text: &str) -> &str {
    text.trim_matches(is_py_space)
}

/// Python `int(text)` for ASCII digits: surrounding whitespace, one sign, `_` between digits.
pub fn py_int(text: &str) -> Option<i64> {
    let text = text.trim_matches(is_py_space);
    let (negative, digits) = match text.as_bytes().first()? {
        b'-' => (true, &text[1..]),
        b'+' => (false, &text[1..]),
        _ => (false, text),
    };
    let bytes = digits.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() || !bytes[bytes.len() - 1].is_ascii_digit() {
        return None;
    }
    let mut value: i64 = 0;
    let mut previous_underscore = false;
    for byte in bytes {
        if *byte == b'_' {
            if previous_underscore {
                return None;
            }
            previous_underscore = true;
            continue;
        }
        if !byte.is_ascii_digit() {
            return None;
        }
        previous_underscore = false;
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    Some(if negative { -value } else { value })
}

/// Python `str.splitlines()` (line boundaries only; the separators are dropped).
pub fn py_splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, ch)) = chars.next() {
        let boundary = matches!(
            ch,
            '\n' | '\r'
                | '\u{0b}'
                | '\u{0c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if !boundary {
            continue;
        }
        lines.push(&text[start..index]);
        let mut next = index + ch.len_utf8();
        if ch == '\r'
            && let Some(&(_, '\n')) = chars.peek()
        {
            chars.next();
            next += 1;
        }
        start = next;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Python `text[:limit]` (code points, not bytes).
pub fn py_clip(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// A JSON number as `f64`, refusing `bool` (Python `isinstance(v, (int, float))`
/// with `bool` excluded). Strings are *not* numbers here.
pub fn finite_strict(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64().filter(|float| float.is_finite()),
        _ => None,
    }
}

/// Python `float(value)` accepted only when finite: numbers and numeric
/// strings, never `bool` (ops_reader `_finite_number`, vix `_finite`).
pub fn finite_lenient(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64().filter(|float| float.is_finite()),
        Value::String(text) => py_strip(text)
            .parse::<f64>()
            .ok()
            .filter(|float| float.is_finite()),
        _ => None,
    }
}

/// Python `isinstance(value, str) and value` → the text.
pub fn nonempty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
}

/// `stockbot.shared.utils.time_utils.parse_iso_or_none`: a non-empty string,
/// stripped, trailing `Z` read as UTC, parsed by `datetime.fromisoformat`, a
/// naive result read as UTC. Returns microseconds since the Unix epoch.
pub fn parse_iso_or_none(value: Option<&Value>) -> Option<i64> {
    let text = value?.as_str()?;
    if text.is_empty() {
        return None;
    }
    parse_iso_text(text)
}

/// [`parse_iso_or_none`] for text that is already a string.
pub fn parse_iso_text(text: &str) -> Option<i64> {
    let raw = py_strip(text);
    let owned;
    let raw = match raw.strip_suffix('Z') {
        Some(head) => {
            owned = format!("{head}+00:00");
            owned.as_str()
        }
        None => raw,
    };
    let (local_us, offset_us) = fromisoformat(raw)?;
    local_us.checked_sub(offset_us.unwrap_or(0))
}

/// `vix_term_structure._parse_iso`: `str(value or "")`, every `Z` replaced,
/// naive = UTC.
pub fn parse_iso_vix(value: Option<&Value>) -> Option<i64> {
    let text = if truthy_opt(value) {
        py_str(value?)
    } else {
        String::new()
    };
    let text = py_strip(&text);
    if text.is_empty() {
        return None;
    }
    let replaced = text.replace('Z', "+00:00");
    let (local_us, offset_us) = fromisoformat(&replaced)?;
    local_us.checked_sub(offset_us.unwrap_or(0))
}

const MICROS_PER_SECOND: i64 = 1_000_000;

/// The subset of Python 3.12 `datetime.fromisoformat` every producer writes:
/// `YYYY-MM-DD` or `YYYYMMDD`, optionally one separator character, then
/// `HH[:MM[:SS[.f…]]]` (or the basic `HHMMSS`), then `Z` / `±HH[:MM[:SS[.f]]]`
/// / `±HHMM[SS]`. Returns (local wall time as µs since epoch, offset µs).
fn fromisoformat(text: &str) -> Option<(i64, Option<i64>)> {
    if !text.is_ascii() {
        return None;
    }
    let bytes = text.as_bytes();
    let (date, rest) = if bytes.len() >= 10 && bytes[4] == b'-' {
        if bytes[5] == b'W' {
            return None; // ISO week date — documented divergence
        }
        if bytes[7] != b'-' {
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
    let day = chrono::NaiveDate::from_ymd_opt(
        i32::try_from(date.0).ok()?,
        u32::try_from(date.1).ok()?,
        u32::try_from(date.2).ok()?,
    )?;
    if date.0 < 1 {
        return None;
    }
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)?;
    let days = day.signed_duration_since(epoch).num_days();
    let midnight_us = days.checked_mul(86_400 * MICROS_PER_SECOND)?;
    if rest.is_empty() {
        return Some((midnight_us, None));
    }
    // One separator character of any kind, then the time.
    let mut separator = rest.chars();
    separator.next()?;
    let time = separator.as_str();
    let (clock, offset) = split_offset(time);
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

fn split_offset(time: &str) -> (&str, Option<&str>) {
    match time.find(['+', '-', 'Z']) {
        Some(index) => (&time[..index], Some(&time[index..])),
        None => (time, None),
    }
}

/// `HH[:MM[:SS[.f…]]]` or `HH[MM[SS[.f…]]]` → µs after midnight.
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

/// `Z` / `±HH` / `±HH:MM[:SS[.f]]` / `±HHMM[SS]` → signed µs east of UTC.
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

/// µs since epoch → RFC 3339 UTC with microseconds (`2026-09-23T03:12:20.219509Z`).
pub fn rfc3339_micros(micros: i64) -> Option<String> {
    let moment = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(micros)?;
    Some(moment.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string())
}

/// `datetime.fromisoformat(text.replace("Z", "+00:00"))` — every `Z`
/// replaced, nothing stripped (`fromisoformat` refuses spaces): the instant
/// (a naive time read as UTC) and whether the text carried an offset
/// (`MarketBrief._aware_iso`, the candidate contract's `_validate_iso_datetime`).
pub fn fromisoformat_utc(text: &str) -> Option<(i64, bool)> {
    let replaced = text.replace('Z', "+00:00");
    let (local_us, offset_us) = fromisoformat(&replaced)?;
    Some((
        local_us.checked_sub(offset_us.unwrap_or(0))?,
        offset_us.is_some(),
    ))
}

/// The producers' `normalized(value)` date rule (`build_briefing_session_section`,
/// `build_market_flow_analysis`): `str(value or "").strip()`, then `YYYYMMDD` →
/// `YYYY-MM-DD`, a full `YYYY-MM-DD` as-is, anything else `None`.
pub fn normalized_date(value: Option<&Value>) -> Option<String> {
    let raw = match value {
        Some(value) if truthy(value) => py_str(value),
        _ => return None,
    };
    let raw = py_strip(&raw);
    let bytes = raw.as_bytes();
    if bytes.len() == 8 && bytes.iter().all(u8::is_ascii_digit) {
        return Some(format!("{}-{}-{}", &raw[0..4], &raw[4..6], &raw[6..8]));
    }
    let dashed = bytes.len() == 10
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    dashed.then(|| raw.to_string())
}

/// `time_utils.is_expired(expires_at, now)`: `now > expires_at` (a naive stamp
/// read as UTC), and an unparseable stamp is expired (the fail-safe direction).
pub fn is_expired(expires_at: &str, now_us: i64) -> bool {
    fromisoformat_utc(expires_at).is_none_or(|(expiry, _)| now_us > expiry)
}

/// Korea Standard Time (UTC+9, no daylight saving) of an instant.
fn kst(micros: i64) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    let moment = chrono::DateTime::<chrono::Utc>::from_timestamp_micros(micros)?;
    Some(moment.with_timezone(&chrono::FixedOffset::east_opt(9 * 3600)?))
}

/// The KST calendar date of an instant (`YYYY-MM-DD`) — the partition key of
/// the dated ledgers and `today_kst` of the §15 models.
pub fn kst_date(micros: i64) -> Option<String> {
    Some(kst(micros)?.format("%Y-%m-%d").to_string())
}

/// An instant as an absolute KST wall time for reason sentences
/// (`2026-09-23 18:33:05 KST`) — a published sentence never says "N분 전",
/// which would change every minute (plan/UI.md §15).
pub fn kst_text(micros: i64) -> Option<String> {
    Some(kst(micros)?.format("%Y-%m-%d %H:%M:%S KST").to_string())
}

/// [`kst_text`], or the stored value itself when it is no instant chrono's calendar holds — a
/// reason sentence names the value it could not convert, never a blank "time unknown" (SB-62).
pub fn kst_text_or_raw(micros: i64) -> String {
    kst_text(micros).unwrap_or_else(|| format!("변환할 수 없는 시각 값 {micros}µs"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn truthiness_matches_python() {
        for (value, expected) in [
            (json!(null), false),
            (json!(0), false),
            (json!(0.0), false),
            (json!(""), false),
            (json!([]), false),
            (json!({}), false),
            (json!(false), false),
            (json!(-1), true),
            (json!(0.5), true),
            (json!(" "), true),
            (json!([0]), true),
            (json!({"a": null}), true),
        ] {
            assert_eq!(truthy(&value), expected, "{value}");
        }
    }

    #[test]
    fn str_and_repr_match_python() {
        assert_eq!(py_str(&json!("x")), "x");
        assert_eq!(py_str(&json!(null)), "None");
        assert_eq!(py_str(&json!(true)), "True");
        assert_eq!(py_str(&json!(12)), "12");
        assert_eq!(py_str(&json!(1.5)), "1.5");
        assert_eq!(py_str(&json!(1.0)), "1.0");
        assert_eq!(py_str(&json!(["a", 1])), "['a', 1]");
        assert_eq!(py_str(&json!({"k": "it's"})), "{'k': \"it's\"}");
    }

    #[test]
    fn float_repr_matches_python() {
        for (value, expected) in [
            (1e16, "1e+16"),
            (1_234_567_890_123_456.0, "1234567890123456.0"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (37.5, "37.5"),
            (100.0, "100.0"),
            (-2.5e-7, "-2.5e-07"),
            (1.5e300, "1.5e+300"),
            (0.1, "0.1"),
            (36.0, "36.0"),
        ] {
            assert_eq!(py_float_repr(value), expected, "{value}");
        }
    }

    #[test]
    fn round_ties_to_even_on_the_binary_value() {
        // Values probed against CPython 3.12: round(5.05,1)=5.0, round(2.675,2)=2.67,
        // round(0.25,1)=0.2, round(0.35,1)=0.3, round(302/60,1)=5.0, round(303/60,1)=5.0.
        assert_eq!(py_round(5.05, 1), 5.0);
        assert_eq!(py_round(2.675, 2), 2.67);
        assert_eq!(py_round(0.25, 1), 0.2);
        assert_eq!(py_round(0.35, 1), 0.3);
        assert_eq!(py_round(302.0 / 60.0, 1), 5.0);
        assert_eq!(py_round(303.0 / 60.0, 1), 5.0);
        assert_eq!(py_round(37.46, 1), 37.5);
        assert_eq!(py_fixed(0.5, 0), "0");
        assert_eq!(py_fixed(1.5, 0), "2");
        assert_eq!(py_fixed(-0.5, 0), "-0");
    }

    #[test]
    fn strip_and_splitlines_match_python() {
        assert_eq!(py_strip("\u{1c}\u{3000} a b\u{85}\t"), "a b");
        assert_eq!(
            py_splitlines("a\nb\r\nc\rd\u{2028}e\u{1c}f\n"),
            vec!["a", "b", "c", "d", "e", "f"]
        );
        assert_eq!(py_splitlines(""), Vec::<&str>::new());
        assert_eq!(py_splitlines("x"), vec!["x"]);
    }

    #[test]
    fn iso_parsing_covers_what_producers_write() {
        let base = parse_iso_text("2026-09-23T03:12:20+00:00").unwrap();
        assert_eq!(parse_iso_text("2026-09-23T03:12:20Z"), Some(base));
        assert_eq!(parse_iso_text(" 2026-09-23T03:12:20 "), Some(base));
        assert_eq!(parse_iso_text("2026-09-23 03:12:20"), Some(base));
        assert_eq!(parse_iso_text("2026-09-23x03:12:20"), Some(base));
        assert_eq!(parse_iso_text("20260923T031220Z"), Some(base));
        assert_eq!(parse_iso_text("2026-09-23T12:12:20+09:00"), Some(base));
        assert_eq!(parse_iso_text("2026-09-23T12:12:20+0900"), Some(base));
        assert_eq!(
            parse_iso_text("2026-09-23T03:12:20.2195+00:00"),
            Some(base + 219_500)
        );
        assert_eq!(
            parse_iso_text("2026-09-23T03:12:20.219509123+00:00"),
            Some(base + 219_509)
        );
        assert_eq!(
            parse_iso_text("2026-09-23T03:12:20,5+00:00"),
            Some(base + 500_000)
        );
        assert_eq!(
            parse_iso_text("2026-09-23"),
            Some(base - (3 * 3600 + 12 * 60 + 20) * MICROS_PER_SECOND)
        );
        assert_eq!(parse_iso_text("2026-09-23T24:00:00"), None);
        assert_eq!(parse_iso_text("2026-13-01"), None);
        assert_eq!(parse_iso_text("not a date"), None);
        assert_eq!(parse_iso_text(""), None);
        assert_eq!(parse_iso_or_none(Some(&json!(5))), None);
        assert_eq!(
            rfc3339_micros(base + 219_509).as_deref(),
            Some("2026-09-23T03:12:20.219509Z")
        );
    }

    #[test]
    fn contract_time_and_date_rules() {
        let base = parse_iso_text("2026-09-23T03:12:20+00:00").unwrap();
        assert_eq!(
            fromisoformat_utc("2026-09-23T12:12:20+09:00"),
            Some((base, true))
        );
        assert_eq!(
            fromisoformat_utc("2026-09-23T03:12:20Z"),
            Some((base, true))
        );
        assert_eq!(
            fromisoformat_utc("2026-09-23T03:12:20"),
            Some((base, false))
        );
        // fromisoformat does not strip.
        assert_eq!(fromisoformat_utc(" 2026-09-23T03:12:20Z"), None);
        assert!(is_expired("2026-09-23T03:12:19Z", base));
        assert!(
            !is_expired("2026-09-23T03:12:20Z", base),
            "now > expiry, not >="
        );
        assert!(is_expired("garbage", base), "unparseable = expired");
        assert_eq!(
            normalized_date(Some(&json!("20260922"))).as_deref(),
            Some("2026-09-22")
        );
        assert_eq!(
            normalized_date(Some(&json!(" 2026-09-22 "))).as_deref(),
            Some("2026-09-22")
        );
        assert_eq!(
            normalized_date(Some(&json!(20260922))).as_deref(),
            Some("2026-09-22")
        );
        assert_eq!(normalized_date(Some(&json!("2026-09-22T00:00:00Z"))), None);
        assert_eq!(normalized_date(Some(&json!(""))), None);
        assert_eq!(normalized_date(None), None);
        assert_eq!(kst_date(base).as_deref(), Some("2026-09-23"));
        assert_eq!(kst_text(base).as_deref(), Some("2026-09-23 12:12:20 KST"));
    }
}
