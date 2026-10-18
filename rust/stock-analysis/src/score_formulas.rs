//! The `company_analysis_scores.v1` formula blocks that `scripts/ops/data_jobs/analysis_scores.py`
//! (`score_document`) computed, ported rule for rule from the Python modules it called:
//!
//! * [`horizon`] — `stockbot/analysis/horizon_scoring.py` `build_horizon_decision_scores`;
//! * [`filing_assessment`] — the assessment half of `stockbot/analysis/filing_intelligence.py` that
//!   the horizon scores read (`deterministic_filing_gate`, `filing_finding_assessment`,
//!   `filing_finding_risk_rank`, `filing_sector_key` and the two revisions) — not the document-text
//!   extraction (`build_filing_findings`), which producers run before the analysis is stored;
//! * [`sleeves`] — `stockbot/strategies/ranking/investment_sleeves.py` `classify_investment_sleeves`;
//! * [`fin_compare`] — `stockbot/analysis/financial_comparison.py` `build_financial_comparison`;
//! * [`metric_evaluations`] — `stockbot/analysis/metric_evaluations.py` `summarize` / `evaluate`, the
//!   reading side over the one rule engine [`crate::evaluate`].
//!
//! and the job around them (`analysis_scores.py` and its on-request `score_symbols`, retired):
//! [`contract`] (the `company_analysis.v1` checks a score rests on), [`document`] (the stored
//! `company_analysis_scores.v1` document and the two formula revisions), [`batch`] (the
//! two-pass batch over the analysis lake, the input key, the job log — `stock-analysis scores`) and
//! [`peers`] (the market's comparison peers kept for the request path).
//!
//! Every function takes the analysis document the Python parses with `parse_company_analysis` (the
//! deep document laid over stage 1, `read::merge_deep`) as JSON and returns the JSON value of the
//! Python result: the formulas do not check the contract themselves ([`document`] runs
//! [`contract::check`] before them, as the Python parse did), but the defaults `from_dict` fills in
//! and the `to_dict` projections the formulas emit are mirrored
//! (an `int` stays an `int`, a `float` a `float`). `tests/scores_parity.rs` replays the Python
//! modules' own outputs (`tests/fixtures/scores/gen_expected.py`).
//!
//! The CPython rules the outputs depend on are the crate's ([`crate::py_compat`]: `round`, `sum`,
//! `.Nf`) plus the ones here: `format(x, "g")`, `datetime.fromisoformat`, the built-in `sum` over a
//! mix of `int` and `float`, and Python's word boundary for the filing regexes
//! ([`filing_assessment`]).
//!
//! Known differences, none reachable by a document the producers write: an integer literal beyond
//! `u64` arrives as a float (`serde_json`), integers beyond 2^53 are compared and divided as doubles
//! (Python compares and divides them exactly), and `fromisoformat` reads the subset the producers
//! write (calendar dates with an optional time and offset; no ISO week dates).

use std::sync::LazyLock;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{Map, Value, json};
use stock_data::bars_ingest::pyrepr::float_repr;

use crate::error::{Result, invalid};

pub mod batch;
pub mod contract;
pub mod document;
pub mod filing_assessment;
pub mod fin_compare;
pub mod horizon;
pub mod metric_evaluations;
pub mod peers;
pub mod sleeves;

/// The three blocks `score_document` computes over one merged analysis, with its arguments: the
/// decision cutoff is the analysis's own `pit_cutoff`. Keys are the score document's.
///
/// # Errors
///
/// A document without `pit_cutoff`, or one a formula cannot read (see each function).
pub fn score_blocks(analysis: &Value) -> Result<Value> {
    let cutoff = text(analysis, "pit_cutoff")
        .ok_or_else(|| invalid("company analysis pit_cutoff must be a string"))?;
    Ok(json!({
        "financial_comparison": fin_compare::build_financial_comparison(analysis)?,
        "horizon_decision_scores": horizon::build_horizon_decision_scores(analysis, Some(cutoff))?,
        "investment_sleeves": sleeves::classify_investment_sleeves(analysis, Some(cutoff))?,
    }))
}

// ── JSON access the way the contract reads it ──────────────────────────────────────────────

/// `raw.get(key)` that is not `None`.
fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|item| !item.is_null())
}

/// `raw.get(key)` when it is a `str`.
fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// `raw.get(key)` when it is a `list` (otherwise none — the contract's `raw.get(name) or []`).
fn items<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
}

/// `raw.get(key)` as the stored value (`None` when absent).
fn raw(value: &Value, key: &str) -> Value {
    value.get(key).cloned().unwrap_or(Value::Null)
}

/// `raw.get(key)` when it is a number.
fn num(value: &Value, key: &str) -> Option<PyNum> {
    PyNum::of(value.get(key))
}

/// Python truthiness of a JSON value (`None` for an absent key).
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(list)) => !list.is_empty(),
        Some(Value::Object(map)) => !map.is_empty(),
    }
}

/// `value or default` on a stored value.
fn or_default(value: Option<&Value>, default: &str) -> Value {
    match value {
        Some(found) if truthy(Some(found)) => found.clone(),
        _ => Value::String(default.to_string()),
    }
}

/// `str(value)` of a JSON scalar (an f-string `{value}`): `None`, `True`, an `int`'s digits, a
/// `float`'s `repr`, a `str` itself.
fn py_str(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::Bool(true)) => "True".to_string(),
        Some(Value::Bool(false)) => "False".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(_)) => match PyNum::of(value) {
            Some(PyNum::Int(i)) => i.to_string(),
            Some(PyNum::Float(x)) => float_repr(x),
            None => String::new(),
        },
        Some(other) => other.to_string(),
    }
}

/// `str(rank)` of an optional integer (`None` → `"None"`).
fn opt_int_str(value: Option<i64>) -> String {
    value.map_or_else(|| "None".to_string(), |v| v.to_string())
}

/// A list of `str` as JSON.
fn str_list<S: AsRef<str>>(values: &[S]) -> Value {
    Value::Array(
        values
            .iter()
            .map(|s| Value::String(s.as_ref().to_string()))
            .collect(),
    )
}

/// An optional float as JSON (`None` → `null`).
fn opt_float(value: Option<f64>) -> Value {
    value.map_or(Value::Null, Value::from)
}

/// `list(dict.fromkeys(str(item) for item in values if str(item)))`.
fn dedupe<I: IntoIterator<Item = String>>(values: I) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        if !value.is_empty() && !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

/// A key-ordered JSON object from `(key, value)` pairs.
fn object<I: IntoIterator<Item = (&'static str, Value)>>(pairs: I) -> Value {
    let mut map = Map::new();
    for (key, value) in pairs {
        map.insert(key.to_string(), value);
    }
    Value::Object(map)
}

// ── numbers ────────────────────────────────────────────────────────────────────────────────

/// A JSON number as `json.loads` gives it: an `int` (exact) or a `float`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PyNum {
    /// `int`.
    Int(i128),
    /// `float`.
    Float(f64),
}

impl PyNum {
    /// The number of a JSON value (a `bool` is not one: the contract refuses it).
    fn of(value: Option<&Value>) -> Option<PyNum> {
        let Some(Value::Number(number)) = value else {
            return None;
        };
        if let Some(i) = number.as_i64() {
            Some(PyNum::Int(i128::from(i)))
        } else if let Some(u) = number.as_u64() {
            Some(PyNum::Int(i128::from(u)))
        } else {
            number.as_f64().map(PyNum::Float)
        }
    }

    /// `float(value)` (an `int` correctly rounded, ties to even).
    fn f(self) -> f64 {
        match self {
            PyNum::Int(i) => i as f64,
            PyNum::Float(x) => x,
        }
    }

    /// `a + b`: exact for two `int`s, otherwise in doubles.
    fn plus(self, other: PyNum) -> PyNum {
        match (self, other) {
            (PyNum::Int(a), PyNum::Int(b)) => a
                .checked_add(b)
                .map_or(PyNum::Float(a as f64 + b as f64), PyNum::Int),
            _ => PyNum::Float(self.f() + other.f()),
        }
    }

    /// `a - b`: exact for two `int`s, otherwise in doubles.
    fn minus(self, other: PyNum) -> PyNum {
        match (self, other) {
            (PyNum::Int(a), PyNum::Int(b)) => a
                .checked_sub(b)
                .map_or(PyNum::Float(a as f64 - b as f64), PyNum::Int),
            _ => PyNum::Float(self.f() - other.f()),
        }
    }

    /// `a * b`: exact for two `int`s, otherwise in doubles.
    fn times(self, other: PyNum) -> PyNum {
        match (self, other) {
            (PyNum::Int(a), PyNum::Int(b)) => a
                .checked_mul(b)
                .map_or(PyNum::Float(a as f64 * b as f64), PyNum::Int),
            _ => PyNum::Float(self.f() * other.f()),
        }
    }

    /// `abs(value)`.
    fn abs(self) -> PyNum {
        match self {
            PyNum::Int(i) => PyNum::Int(i.abs()),
            PyNum::Float(x) => PyNum::Float(x.abs()),
        }
    }

    /// `a / b` (true division).
    fn over(self, other: PyNum) -> f64 {
        self.f() / other.f()
    }

    /// `math.isfinite(value)`.
    fn is_finite(self) -> bool {
        match self {
            PyNum::Int(_) => true,
            PyNum::Float(x) => x.is_finite(),
        }
    }
}

/// CPython 3.12's built-in `sum(values)` (start `0`) on Windows, where a C `long` is 32 bits: `int`s
/// add exactly into a `Py_ssize_t` while each fits a `long`; the first `float` turns the total into a
/// `float` that adds further `float`s with Neumaier compensation and `long`-sized `int`s plainly; an
/// `int` that does not fit (in either phase) drops to plain `PyNumber_Add` for the rest.
fn py_builtin_sum(values: &[PyNum]) -> PyNum {
    const LONG: std::ops::RangeInclusive<i128> = (i32::MIN as i128)..=(i32::MAX as i128);
    const SSIZE: std::ops::RangeInclusive<i128> = (i64::MIN as i128)..=(i64::MAX as i128);
    let mut rest = values.iter().copied();
    let mut i_result: i128 = 0;
    let mut generic: Option<PyNum> = None;
    let mut float_start: Option<f64> = None;
    for item in rest.by_ref() {
        match item {
            PyNum::Int(b) if LONG.contains(&b) && SSIZE.contains(&(i_result + b)) => i_result += b,
            _ => {
                match PyNum::Int(i_result).plus(item) {
                    PyNum::Float(x) => float_start = Some(x),
                    exact => generic = Some(exact),
                }
                break;
            }
        }
    }
    if let Some(mut total) = float_start {
        let mut compensation = 0.0f64;
        let mut tail: Option<PyNum> = None;
        for item in rest.by_ref() {
            match item {
                PyNum::Float(x) => {
                    let t = total + x;
                    if total.abs() >= x.abs() {
                        compensation += (total - t) + x;
                    } else {
                        compensation += (x - t) + total;
                    }
                    total = t;
                }
                PyNum::Int(v) if LONG.contains(&v) => total += v as f64,
                PyNum::Int(_) => {
                    if compensation != 0.0 && compensation.is_finite() {
                        total += compensation;
                    }
                    tail = Some(PyNum::Float(total).plus(item));
                    break;
                }
            }
        }
        match tail {
            None => {
                if compensation != 0.0 && compensation.is_finite() {
                    total += compensation;
                }
                return PyNum::Float(total);
            }
            Some(found) => generic = Some(found),
        }
    }
    match generic {
        None => PyNum::Int(i_result),
        Some(mut total) => {
            for item in rest {
                total = total.plus(item);
            }
            total
        }
    }
}

/// `min(a, b)` of floats: `a` unless `b < a`.
fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// `max(a, b)` of floats: `a` unless `b > a`.
fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// `max(lo, min(hi, value))`.
fn clamp(lo: f64, hi: f64, value: f64) -> f64 {
    py_max(lo, py_min(hi, value))
}

/// Python `format(value, "g")` (precision 6) — `stock-host` `legacy_import::desk_projection::pyv`
/// `format_g`, repeated here (that crate sits above this one).
fn format_g(value: f64) -> String {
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
        strip_zeros(&format!("{value:.decimals$}"))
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

// ── text ───────────────────────────────────────────────────────────────────────────────────

/// `re.sub(r"\s+", " ", text)` with Python's `\s` (`str.isspace`, which includes `\x1c`–`\x1f`
/// that a Rust `\s` does not).
fn collapse_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_space = false;
    for ch in text.chars() {
        if crate::py_compat::is_py_space(ch) {
            if !in_space {
                out.push(' ');
            }
            in_space = true;
        } else {
            out.push(ch);
            in_space = false;
        }
    }
    out
}

// ── time ───────────────────────────────────────────────────────────────────────────────────

const MICROS_PER_SECOND: i64 = 1_000_000;
const MICROS_PER_DAY: i64 = 86_400 * MICROS_PER_SECOND;

/// `_utc(value)`: `datetime.fromisoformat(value.replace("Z", "+00:00"))` of a `str` with an offset,
/// as µs since the epoch; `None` for anything else.
fn utc_micros(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::String(s)) => utc_micros_text(s),
        _ => None,
    }
}

/// [`utc_micros`] of a text.
fn utc_micros_text(text: &str) -> Option<i64> {
    let (local, offset) = fromisoformat(&text.replace('Z', "+00:00"))?;
    local.checked_sub(offset?)
}

/// `.date()` of a UTC instant.
fn utc_date(micros: i64) -> Option<NaiveDate> {
    DateTime::<Utc>::from_timestamp_micros(micros).map(|at| at.date_naive())
}

/// The `Asia/Seoul` calendar date of an instant (`astimezone(ZoneInfo("Asia/Seoul")).date()`).
fn seoul_date(micros: i64) -> Option<NaiveDate> {
    DateTime::<Utc>::from_timestamp_micros(micros)
        .map(|at| at.with_timezone(&chrono_tz::Asia::Seoul).date_naive())
}

/// `date.fromisoformat(text)` for `YYYY-MM-DD` and `YYYYMMDD`.
fn iso_date(text: &str) -> Option<NaiveDate> {
    if !text.is_ascii() {
        return None;
    }
    let bytes = text.as_bytes();
    let (y, m, d) = match bytes.len() {
        10 if bytes[4] == b'-' && bytes[7] == b'-' => (&text[0..4], &text[5..7], &text[8..10]),
        8 => (&text[0..4], &text[4..6], &text[6..8]),
        _ => return None,
    };
    NaiveDate::from_ymd_opt(
        i32::try_from(digits(y)?).ok()?,
        u32::try_from(digits(m)?).ok()?,
        u32::try_from(digits(d)?).ok()?,
    )
}

/// The subset of Python 3.12 `datetime.fromisoformat` the producers write: `YYYY-MM-DD` or
/// `YYYYMMDD`, optionally one separator character, then `HH[:MM[:SS[.f…]]]` (or the basic
/// `HHMMSS`), then `+HH[:MM[:SS[.f]]]` / `-…` / `±HHMM[SS]`. Returns (local wall time as µs since
/// the epoch, offset µs). `stock-broker-view` `py::fromisoformat`, repeated here (no dependency
/// between the two crates).
fn fromisoformat(text: &str) -> Option<(i64, Option<i64>)> {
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
    let midnight = day
        .signed_duration_since(epoch)
        .num_days()
        .checked_mul(MICROS_PER_DAY)?;
    if rest.is_empty() {
        return Some((midnight, None));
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
    Some((midnight.checked_add(time_us)?, offset_us))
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
    if magnitude >= MICROS_PER_DAY {
        return None;
    }
    Some(sign * magnitude)
}

/// A regex compiled once (the patterns are constants: a failure is a defect of this file).
fn compile_regex(pattern: &str) -> regex::Regex {
    regex::Regex::new(pattern).unwrap_or_else(|err| panic!("score formula regex {pattern}: {err}"))
}

/// Holder of a lazily compiled constant regex.
type LazyRegex = LazyLock<regex::Regex>;

#[cfg(test)]
mod tests {
    use super::*;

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
            (70100.0, "70100"),
        ] {
            assert_eq!(format_g(value), text, "{value}");
        }
    }

    #[test]
    fn builtin_sum_keeps_ints_exact_and_floats_compensated() {
        let ints = [PyNum::Int(100), PyNum::Int(-100), PyNum::Int(5_000_000_000)];
        assert_eq!(py_builtin_sum(&ints), PyNum::Int(5_000_000_000));
        let floats = [PyNum::Float(0.1), PyNum::Float(0.2), PyNum::Float(0.3)];
        assert_eq!(
            py_builtin_sum(&floats),
            PyNum::Float(crate::py_compat::py_sum(&[0.1, 0.2, 0.3]))
        );
        assert_eq!(
            py_builtin_sum(&[PyNum::Int(1), PyNum::Float(0.5), PyNum::Int(2)]),
            PyNum::Float(3.5)
        );
    }

    #[test]
    fn utc_instants_need_an_offset() {
        assert_eq!(utc_micros_text("1970-01-01T00:00:01Z"), Some(1_000_000));
        assert_eq!(
            utc_micros_text("1970-01-01T09:00:00+09:00"),
            Some(0),
            "offset applied"
        );
        assert_eq!(utc_micros_text("1970-01-01T00:00:00"), None);
        assert_eq!(utc_micros_text("not a time"), None);
    }
}
