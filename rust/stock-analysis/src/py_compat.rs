//! The CPython behaviour a ported Python producer's output depends on, in one place — so a document
//! or ledger this crate now writes is the bytes the Python producer wrote.
//!
//! * [`PyValue`]: a JSON value as Python's `json` module holds it — `dict` insertion order kept,
//!   `int` and `float` kept apart (`5` and `5.0` print differently). `serde_json::Value` cannot stand
//!   in: this workspace builds `serde_json` without `preserve_order` (turning it on would reorder every
//!   other crate's maps), so an object read through it comes back sorted.
//! * [`Dumps`]: `json.dumps` text — the default separators, the compact ones, `indent=2`, `sort_keys`,
//!   `ensure_ascii=False`, floats as `repr`, and `write_json`'s NaN/Inf → `null`.
//! * The float rules: [`py_round`] (`round(x, n)`, ties to even on the exact binary value),
//!   [`py_fixed`] (`format(x, '.Nf')`), [`py_sum`] (the built-in `sum` — Neumaier-compensated since
//!   3.12, not `math.fsum`), [`median`], [`fmean`] and [`stdev`] (`statistics`, the last in exact
//!   rational arithmetic and one correctly rounded square root, as CPython computes it).
//!
//! Known differences, none reachable by the files this crate reads: an integer literal beyond `u64`
//! is read as a float (`serde_json` hands it over as one), and `NaN`/`Infinity` literals — which
//! Python's `json.loads` accepts and no writer here produces — are refused.

use std::cmp::Ordering;
use std::fmt;

use chrono::{DateTime, Utc};
use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use stock_data::bars_ingest::pyrepr::{float_repr, str_repr};
use stock_data::quant::numeric::fsum;
use stock_data::rows_merge::scalar::json_str;

/// One JSON value as Python's `json` module holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum PyValue {
    /// `None`.
    Null,
    /// `bool`.
    Bool(bool),
    /// `int` (within `i64`).
    Int(i64),
    /// `float`.
    Float(f64),
    /// `str`.
    Str(String),
    /// `list`.
    List(Vec<PyValue>),
    /// `dict`, insertion order kept.
    Dict(PyDict),
}

/// A `dict`: entries in insertion order; setting a key that is present replaces its value in place
/// (Python's `d[k] = v`, and the last of duplicate keys `json.loads` reads).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PyDict(Vec<(String, PyValue)>);

impl PyDict {
    /// An empty `dict`.
    pub fn new() -> PyDict {
        PyDict(Vec::new())
    }

    /// `d.get(key)`.
    pub fn get(&self, key: &str) -> Option<&PyValue> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// `d[key] = value` — in place when present, appended otherwise.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<PyValue>) {
        let key = key.into();
        let value = value.into();
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }

    /// The entries in order.
    pub fn entries(&self) -> &[(String, PyValue)] {
        &self.0
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// No entries.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<bool> for PyValue {
    fn from(value: bool) -> PyValue {
        PyValue::Bool(value)
    }
}

impl From<i64> for PyValue {
    fn from(value: i64) -> PyValue {
        PyValue::Int(value)
    }
}

impl From<usize> for PyValue {
    fn from(value: usize) -> PyValue {
        i64::try_from(value).map_or(PyValue::Float(value as f64), PyValue::Int)
    }
}

impl From<f64> for PyValue {
    fn from(value: f64) -> PyValue {
        PyValue::Float(value)
    }
}

impl From<Option<f64>> for PyValue {
    fn from(value: Option<f64>) -> PyValue {
        value.map_or(PyValue::Null, PyValue::Float)
    }
}

impl From<&str> for PyValue {
    fn from(value: &str) -> PyValue {
        PyValue::Str(value.to_string())
    }
}

impl From<String> for PyValue {
    fn from(value: String) -> PyValue {
        PyValue::Str(value)
    }
}

impl From<Vec<PyValue>> for PyValue {
    fn from(value: Vec<PyValue>) -> PyValue {
        PyValue::List(value)
    }
}

impl From<PyDict> for PyValue {
    fn from(value: PyDict) -> PyValue {
        PyValue::Dict(value)
    }
}

impl From<&serde_json::Value> for PyValue {
    /// A `serde_json` value (keys in its sorted order). An integer that fits `i64` stays an `int`; a
    /// number `serde_json` holds as a float stays a `float`.
    fn from(value: &serde_json::Value) -> PyValue {
        match value {
            serde_json::Value::Null => PyValue::Null,
            serde_json::Value::Bool(b) => PyValue::Bool(*b),
            serde_json::Value::Number(n) => match n.as_i64() {
                Some(i) => PyValue::Int(i),
                None => PyValue::Float(n.as_f64().unwrap_or(f64::NAN)),
            },
            serde_json::Value::String(s) => PyValue::Str(s.clone()),
            serde_json::Value::Array(items) => {
                PyValue::List(items.iter().map(PyValue::from).collect())
            }
            serde_json::Value::Object(map) => PyValue::Dict(PyDict(
                map.iter()
                    .map(|(k, v)| (k.clone(), PyValue::from(v)))
                    .collect(),
            )),
        }
    }
}

impl PyValue {
    /// A `list` of `str`.
    pub fn str_list<S: AsRef<str>>(items: &[S]) -> PyValue {
        PyValue::List(
            items
                .iter()
                .map(|s| PyValue::Str(s.as_ref().to_string()))
                .collect(),
        )
    }

    /// The text when this is a `str`.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            PyValue::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The `dict` when this is one.
    pub fn as_dict(&self) -> Option<&PyDict> {
        match self {
            PyValue::Dict(d) => Some(d),
            _ => None,
        }
    }

    /// The `list` when this is one.
    pub fn as_list(&self) -> Option<&[PyValue]> {
        match self {
            PyValue::List(items) => Some(items),
            _ => None,
        }
    }

    /// `isinstance(v, (int, float)) and not isinstance(v, bool)` → the value as a float.
    pub fn as_number(&self) -> Option<f64> {
        match self {
            PyValue::Int(i) => Some(*i as f64),
            PyValue::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// `bool(v)`.
    pub fn truthy(&self) -> bool {
        match self {
            PyValue::Null => false,
            PyValue::Bool(b) => *b,
            PyValue::Int(i) => *i != 0,
            PyValue::Float(f) => *f != 0.0,
            PyValue::Str(s) => !s.is_empty(),
            PyValue::List(items) => !items.is_empty(),
            PyValue::Dict(d) => !d.is_empty(),
        }
    }

    /// `str(v)`.
    pub fn py_str(&self) -> String {
        match self {
            PyValue::Str(s) => s.clone(),
            other => other.py_repr(),
        }
    }

    /// `repr(v)`.
    pub fn py_repr(&self) -> String {
        match self {
            PyValue::Null => "None".to_string(),
            PyValue::Bool(true) => "True".to_string(),
            PyValue::Bool(false) => "False".to_string(),
            PyValue::Int(i) => i.to_string(),
            PyValue::Float(f) => float_repr(*f),
            PyValue::Str(s) => str_repr(s),
            PyValue::List(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(PyValue::py_repr)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            PyValue::Dict(d) => format!(
                "{{{}}}",
                d.entries()
                    .iter()
                    .map(|(k, v)| format!("{}: {}", str_repr(k), v.py_repr()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    fn number_for_eq(&self) -> Option<Num> {
        match self {
            PyValue::Bool(b) => Some(Num::Int(i64::from(*b))),
            PyValue::Int(i) => Some(Num::Int(*i)),
            PyValue::Float(f) => Some(Num::Float(*f)),
            _ => None,
        }
    }

    /// Python `==` (numbers across `bool`/`int`/`float` by exact value, `dict` regardless of order).
    pub fn py_eq(&self, other: &PyValue) -> bool {
        if let (Some(a), Some(b)) = (self.number_for_eq(), other.number_for_eq()) {
            return a.same(b);
        }
        match (self, other) {
            (PyValue::Null, PyValue::Null) => true,
            (PyValue::Str(a), PyValue::Str(b)) => a == b,
            (PyValue::List(a), PyValue::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.py_eq(y))
            }
            (PyValue::Dict(a), PyValue::Dict(b)) => {
                a.len() == b.len()
                    && a.entries()
                        .iter()
                        .all(|(k, v)| b.get(k).is_some_and(|w| v.py_eq(w)))
            }
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    fn same(self, other: Num) -> bool {
        match (self, other) {
            (Num::Int(a), Num::Int(b)) => a == b,
            (Num::Float(a), Num::Float(b)) => a == b,
            (Num::Int(i), Num::Float(f)) | (Num::Float(f), Num::Int(i)) => {
                // Python compares an int and a float exactly, never through a rounded float.
                f.is_finite()
                    && f.fract() == 0.0
                    && (-9.223_372_036_854_775_808e18..9.223_372_036_854_775_808e18).contains(&f)
                    && f as i64 == i
            }
        }
    }
}

struct PyValueVisitor;

impl<'de> Visitor<'de> for PyValueVisitor {
    type Value = PyValue;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E: de::Error>(self, v: bool) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Bool(v))
    }

    fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Int(v))
    }

    fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<PyValue, E> {
        Ok(i64::try_from(v).map_or(PyValue::Float(v as f64), PyValue::Int))
    }

    fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Float(v))
    }

    fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Str(v.to_string()))
    }

    fn visit_string<E: de::Error>(self, v: String) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Str(v))
    }

    fn visit_unit<E: de::Error>(self) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Null)
    }

    fn visit_none<E: de::Error>(self) -> std::result::Result<PyValue, E> {
        Ok(PyValue::Null)
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> std::result::Result<PyValue, D::Error> {
        PyValue::deserialize(d)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<PyValue, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<PyValue>()? {
            items.push(item);
        }
        Ok(PyValue::List(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<PyValue, A::Error> {
        let mut dict = PyDict::new();
        while let Some((key, value)) = map.next_entry::<String, PyValue>()? {
            dict.set(key, value);
        }
        Ok(PyValue::Dict(dict))
    }
}

impl<'de> Deserialize<'de> for PyValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<PyValue, D::Error> {
        d.deserialize_any(PyValueVisitor)
    }
}

/// `json.loads(text)` keeping key order and the `int`/`float` distinction.
///
/// # Errors
///
/// Text that is not one JSON value.
pub fn loads(text: &str) -> std::result::Result<PyValue, serde_json::Error> {
    serde_json::from_str(text)
}

/// The separators of [`Dumps`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// `json.dumps(v)`: `", "` and `": "`, one line.
    Default,
    /// `separators=(",", ":")`.
    Compact,
    /// `indent=2`: `","` and a new line per item, `": "`.
    Indent2,
}

/// `json.dumps(…, ensure_ascii=False)` with the given layout.
#[derive(Clone, Copy, Debug)]
pub struct Dumps {
    /// Separators and indentation.
    pub layout: Layout,
    /// `sort_keys=True` (every `dict`, nested ones too).
    pub sort_keys: bool,
    /// `write_json`'s `_drop_non_finite`: NaN/±Inf written `null` (otherwise `NaN`/`Infinity`).
    pub non_finite_null: bool,
}

impl Dumps {
    /// `json.dumps(v, ensure_ascii=False)`.
    pub const DEFAULT: Dumps = Dumps {
        layout: Layout::Default,
        sort_keys: false,
        non_finite_null: false,
    };
    /// `write_json(path, v)`'s text: `indent=2`, NaN/Inf → `null` (the trailing new line is the
    /// caller's).
    pub const WRITE_JSON: Dumps = Dumps {
        layout: Layout::Indent2,
        sort_keys: false,
        non_finite_null: true,
    };

    /// The text of `value`.
    pub fn text(&self, value: &PyValue) -> String {
        let mut out = String::new();
        self.write(value, 0, &mut out);
        out
    }

    fn write(&self, value: &PyValue, level: usize, out: &mut String) {
        match value {
            PyValue::Null => out.push_str("null"),
            PyValue::Bool(true) => out.push_str("true"),
            PyValue::Bool(false) => out.push_str("false"),
            PyValue::Int(i) => out.push_str(&i.to_string()),
            PyValue::Float(f) if f.is_finite() => out.push_str(&float_repr(*f)),
            PyValue::Float(f) => out.push_str(if self.non_finite_null {
                "null"
            } else if f.is_nan() {
                "NaN"
            } else if *f > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            }),
            PyValue::Str(s) => out.push_str(&json_str(s)),
            PyValue::List(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    self.separate(i, level + 1, out);
                    self.write(item, level + 1, out);
                }
                self.close(level, out);
                out.push(']');
            }
            PyValue::Dict(dict) => {
                if dict.is_empty() {
                    out.push_str("{}");
                    return;
                }
                let mut entries: Vec<&(String, PyValue)> = dict.entries().iter().collect();
                if self.sort_keys {
                    entries.sort_by(|a, b| a.0.cmp(&b.0));
                }
                out.push('{');
                for (i, (key, item)) in entries.into_iter().enumerate() {
                    self.separate(i, level + 1, out);
                    out.push_str(&json_str(key));
                    out.push_str(if self.layout == Layout::Compact {
                        ":"
                    } else {
                        ": "
                    });
                    self.write(item, level + 1, out);
                }
                self.close(level, out);
                out.push('}');
            }
        }
    }

    /// The separator before item `index` at `level`.
    fn separate(&self, index: usize, level: usize, out: &mut String) {
        match self.layout {
            Layout::Default if index > 0 => out.push_str(", "),
            Layout::Compact if index > 0 => out.push(','),
            Layout::Indent2 => {
                if index > 0 {
                    out.push(',');
                }
                out.push('\n');
                out.push_str(&" ".repeat(2 * level));
            }
            _ => {}
        }
    }

    fn close(&self, level: usize, out: &mut String) {
        if self.layout == Layout::Indent2 {
            out.push('\n');
            out.push_str(&" ".repeat(2 * level));
        }
    }
}

/// [`Dumps`] text as `json.dumps` writes it with its default `ensure_ascii=True`: every non-ASCII
/// character as `\uXXXX` (lower-case hex, a UTF-16 surrogate pair above U+FFFF). JSON text holds
/// non-ASCII only inside strings, so escaping the whole text is escaping the strings.
pub fn ascii_escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut units = [0_u16; 2];
    for c in text.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            for unit in c.encode_utf16(&mut units).iter() {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

// ── float rules ──────────────────────────────────────────────────────────────────────────

/// Python `round(value, ndigits)` for a float: the decimal expansion of the double rounded half to
/// even (`_Py_dg_dtoa` mode 3), then read back. Rust's fixed-precision formatting emits that same
/// correctly rounded decimal, so formatting and parsing reproduces CPython bit for bit.
pub fn py_round(value: f64, ndigits: usize) -> f64 {
    if !value.is_finite() {
        return value;
    }
    format!("{value:.ndigits$}").parse().unwrap_or(value)
}

/// Python `format(value, f".{ndigits}f")`.
pub fn py_fixed(value: f64, ndigits: usize) -> String {
    if value.is_nan() {
        return "nan".to_string();
    }
    format!("{value:.ndigits$}")
}

/// CPython's built-in `sum()` over floats (3.12+): `0 + x0`, then the Neumaier-compensated float
/// path, the compensation added at the end when non-zero and finite. `0.0` for no value (Python
/// would answer the `int` `0`; no caller here sums an empty sequence).
pub fn py_sum(values: &[f64]) -> f64 {
    let Some((&first, rest)) = values.split_first() else {
        return 0.0;
    };
    let mut total = 0.0 + first;
    let mut compensation = 0.0f64;
    for &x in rest {
        let t = total + x;
        if total.abs() >= x.abs() {
            compensation += (total - t) + x;
        } else {
            compensation += (x - t) + total;
        }
        total = t;
    }
    if compensation != 0.0 && compensation.is_finite() {
        total += compensation;
    }
    total
}

/// `statistics.median` of floats: Python's stable sort, the middle value or the mean of the two
/// middle ones. `None` for no value (`StatisticsError`).
pub fn median(values: &[f64]) -> Option<f64> {
    let mut data = values.to_vec();
    data.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
    let n = data.len();
    if n == 0 {
        return None;
    }
    if n % 2 == 1 {
        Some(data[n / 2])
    } else {
        Some((data[n / 2 - 1] + data[n / 2]) / 2.0)
    }
}

/// `statistics.fmean`: `math.fsum(data) / n`. `None` for no value.
pub fn fmean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| fsum(values) / values.len() as f64)
}

/// `statistics.stdev` of finite floats, computed as CPython does: the sum of squared deviations
/// as an exact rational (`_ss`), divided by `n - 1`, and its square root correctly rounded
/// (`_float_sqrt_of_frac`, round-to-odd over 109 bits). `None` with fewer than two values or a
/// non-finite one.
pub fn stdev(values: &[f64]) -> Option<f64> {
    let n = values.len();
    if n < 2 || values.iter().any(|v| !v.is_finite()) {
        return None;
    }
    let parts: Vec<(bool, u64, i64)> = values.iter().map(|v| float_parts(*v)).collect();
    // Common scale: every value is an integer multiple of 2^-scale.
    let scale = parts
        .iter()
        .filter(|(_, m, _)| *m != 0)
        .map(|(_, _, e)| -*e)
        .max()
        .unwrap_or(0)
        .max(0);
    let mut positive = Big::zero();
    let mut negative = Big::zero();
    let mut squares = Big::zero();
    for (neg, mantissa, exponent) in &parts {
        if *mantissa == 0 {
            continue;
        }
        let a = Big::from_u128(u128::from(*mantissa))
            .shifted_left(u64::try_from(exponent + scale).ok()?);
        squares = squares.plus(&a.times(&a));
        if *neg {
            negative = negative.plus(&a);
        } else {
            positive = positive.plus(&a);
        }
    }
    let sum = if positive.compare(&negative) == Ordering::Less {
        negative.minus(&positive)
    } else {
        positive.minus(&negative)
    };
    let count = u64::try_from(n).ok()?;
    // n·Σa² − (Σa)² over n·(n−1)·4^scale is the sample variance.
    let numerator = squares
        .times(&Big::from_u128(u128::from(count)))
        .minus(&sum.times(&sum));
    if numerator.is_zero() {
        return Some(0.0);
    }
    let k = count.checked_mul(count - 1)?;
    let k_bits = u64::from(64 - k.leading_zeros());
    let denominator_bits = i64::try_from(k_bits).ok()? + 2 * scale;
    let numerator_bits = i64::try_from(numerator.bits()).ok()?;
    let q = (numerator_bits - denominator_bits - SQRT_BIT_WIDTH).div_euclid(2);
    // floor(N / (k · 2^(2·scale + 2q))) — the shifts and the small division nest exactly.
    let shift = 2 * scale + 2 * q;
    let shifted = if shift >= 0 {
        numerator.shifted_right(u64::try_from(shift).ok()?)
    } else {
        numerator.shifted_left(u64::try_from(-shift).ok()?)
    };
    let t = shifted.div_small(k).to_u128()?;
    let a = t.isqrt();
    let lhs = Big::from_u128(a * a).times(&Big::from_u128(u128::from(k)));
    let exact = if shift >= 0 {
        lhs.shifted_left(u64::try_from(shift).ok()?) == numerator
    } else {
        lhs == numerator.shifted_left(u64::try_from(-shift).ok()?)
    };
    let odd = a | u128::from(!exact);
    Some(scale_by_power_of_two(odd as f64, q))
}

/// `2 * sys.float_info.mant_dig + 3`.
const SQRT_BIT_WIDTH: i64 = 109;

/// `(negative, mantissa, exponent)` with `|x| = mantissa · 2^exponent`.
fn float_parts(x: f64) -> (bool, u64, i64) {
    let bits = x.to_bits();
    let negative = bits >> 63 == 1;
    let exponent = ((bits >> 52) & 0x7ff) as i64;
    let fraction = bits & ((1u64 << 52) - 1);
    if exponent == 0 {
        (negative, fraction, -1074)
    } else {
        (negative, fraction | (1u64 << 52), exponent - 1075)
    }
}

/// `x · 2^exponent`, exact while the result stays a normal double.
fn scale_by_power_of_two(mut x: f64, mut exponent: i64) -> f64 {
    while exponent > 1000 {
        x *= 2f64.powi(1000);
        exponent -= 1000;
    }
    while exponent < -1000 {
        x *= 2f64.powi(-1000);
        exponent += 1000;
    }
    x * 2f64.powi(exponent as i32)
}

/// A non-negative integer of any size (little-endian 32-bit limbs, no high zero limb) — only what
/// [`stdev`] needs.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Big(Vec<u32>);

impl Big {
    fn zero() -> Big {
        Big(Vec::new())
    }

    fn from_u128(mut value: u128) -> Big {
        let mut limbs = Vec::new();
        while value > 0 {
            limbs.push(value as u32);
            value >>= 32;
        }
        Big(limbs)
    }

    fn trimmed(mut self) -> Big {
        while self.0.last() == Some(&0) {
            self.0.pop();
        }
        self
    }

    fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    fn bits(&self) -> u64 {
        match self.0.last() {
            None => 0,
            Some(top) => (self.0.len() as u64 - 1) * 32 + u64::from(32 - top.leading_zeros()),
        }
    }

    fn compare(&self, other: &Big) -> Ordering {
        self.0
            .len()
            .cmp(&other.0.len())
            .then_with(|| self.0.iter().rev().cmp(other.0.iter().rev()))
    }

    fn plus(&self, other: &Big) -> Big {
        let n = self.0.len().max(other.0.len());
        let mut out = Vec::with_capacity(n + 1);
        let mut carry = 0u64;
        for i in 0..n {
            let sum = u64::from(self.0.get(i).copied().unwrap_or(0))
                + u64::from(other.0.get(i).copied().unwrap_or(0))
                + carry;
            out.push(sum as u32);
            carry = sum >> 32;
        }
        if carry > 0 {
            out.push(carry as u32);
        }
        Big(out).trimmed()
    }

    /// `self − other`, `self >= other`.
    fn minus(&self, other: &Big) -> Big {
        let mut out = Vec::with_capacity(self.0.len());
        let mut borrow = 0i64;
        for (i, &limb) in self.0.iter().enumerate() {
            let mut diff =
                i64::from(limb) - i64::from(other.0.get(i).copied().unwrap_or(0)) - borrow;
            borrow = 0;
            if diff < 0 {
                diff += 1i64 << 32;
                borrow = 1;
            }
            out.push(diff as u32);
        }
        Big(out).trimmed()
    }

    fn times(&self, other: &Big) -> Big {
        if self.is_zero() || other.is_zero() {
            return Big::zero();
        }
        let mut out = vec![0u32; self.0.len() + other.0.len()];
        for (i, &a) in self.0.iter().enumerate() {
            let mut carry = 0u64;
            for (j, &b) in other.0.iter().enumerate() {
                let cur = u64::from(out[i + j]) + u64::from(a) * u64::from(b) + carry;
                out[i + j] = cur as u32;
                carry = cur >> 32;
            }
            let mut k = i + other.0.len();
            while carry > 0 {
                let cur = u64::from(out[k]) + carry;
                out[k] = cur as u32;
                carry = cur >> 32;
                k += 1;
            }
        }
        Big(out).trimmed()
    }

    fn shifted_left(&self, bits: u64) -> Big {
        if self.is_zero() {
            return Big::zero();
        }
        let limbs = (bits / 32) as usize;
        let rest = (bits % 32) as u32;
        let mut out = vec![0u32; limbs];
        let mut carry = 0u32;
        for &limb in &self.0 {
            if rest == 0 {
                out.push(limb);
            } else {
                out.push((limb << rest) | carry);
                carry = limb >> (32 - rest);
            }
        }
        if carry > 0 {
            out.push(carry);
        }
        Big(out).trimmed()
    }

    fn shifted_right(&self, bits: u64) -> Big {
        let limbs = (bits / 32) as usize;
        if limbs >= self.0.len() {
            return Big::zero();
        }
        let rest = (bits % 32) as u32;
        let src = &self.0[limbs..];
        let mut out = Vec::with_capacity(src.len());
        for (i, &limb) in src.iter().enumerate() {
            let low = limb >> rest;
            let high = if rest == 0 {
                0
            } else {
                src.get(i + 1).map_or(0, |next| next << (32 - rest))
            };
            out.push(low | high);
        }
        Big(out).trimmed()
    }

    /// `floor(self / divisor)`, `divisor > 0`.
    fn div_small(&self, divisor: u64) -> Big {
        let d = u128::from(divisor);
        let mut out = vec![0u32; self.0.len()];
        let mut rem = 0u128;
        for (slot, &limb) in out.iter_mut().zip(&self.0).rev() {
            let cur = (rem << 32) | u128::from(limb);
            *slot = (cur / d) as u32;
            rem = cur % d;
        }
        Big(out).trimmed()
    }

    fn to_u128(&self) -> Option<u128> {
        if self.0.len() > 4 {
            return None;
        }
        Some(
            self.0
                .iter()
                .rev()
                .fold(0u128, |acc, &limb| (acc << 32) | u128::from(limb)),
        )
    }
}

// ── text ─────────────────────────────────────────────────────────────────────────────────

/// `datetime.isoformat()` of a UTC instant: `YYYY-MM-DDTHH:MM:SS[.ffffff]+00:00`, microseconds only
/// when non-zero (the instant is truncated to the microsecond, as a `datetime` holds it).
pub fn isoformat_utc(ns: i64) -> String {
    let secs = ns.div_euclid(1_000_000_000);
    let micros = ns.rem_euclid(1_000_000_000) / 1_000;
    let Some(at) = DateTime::<Utc>::from_timestamp(secs, 0) else {
        return format!("@{ns}");
    };
    let base = at.format("%Y-%m-%dT%H:%M:%S").to_string();
    if micros == 0 {
        format!("{base}+00:00")
    } else {
        format!("{base}.{micros:06}+00:00")
    }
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

/// `str.strip()`.
pub fn py_strip(text: &str) -> &str {
    text.trim_matches(is_py_space)
}

/// `float(text)` for the text Python accepts: Rust's grammar plus `_` between digits.
pub fn py_float(text: &str) -> Option<f64> {
    let text = py_strip(text);
    if text.contains('_') {
        let chars: Vec<char> = text.chars().collect();
        let valid = chars.iter().enumerate().all(|(i, c)| {
            *c != '_'
                || (i > 0
                    && i + 1 < chars.len()
                    && chars[i - 1].is_ascii_digit()
                    && chars[i + 1].is_ascii_digit())
        });
        if !valid {
            return None;
        }
        return text.replace('_', "").parse().ok();
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumps_keeps_python_order_and_layouts() {
        let doc =
            loads(r#"{"b": 1, "a": [1.0, 2, {"z": null, "y": "é\n"}], "e": {}, "f": []}"#).unwrap();
        assert_eq!(
            Dumps::DEFAULT.text(&doc),
            r#"{"b": 1, "a": [1.0, 2, {"z": null, "y": "é\n"}], "e": {}, "f": []}"#
        );
        let sorted = Dumps {
            layout: Layout::Compact,
            sort_keys: true,
            non_finite_null: false,
        };
        assert_eq!(
            sorted.text(&doc),
            r#"{"a":[1.0,2,{"y":"é\n","z":null}],"b":1,"e":{},"f":[]}"#
        );
        assert_eq!(
            Dumps::WRITE_JSON.text(&doc),
            "{\n  \"b\": 1,\n  \"a\": [\n    1.0,\n    2,\n    {\n      \"z\": null,\n      \
             \"y\": \"é\\n\"\n    }\n  ],\n  \"e\": {},\n  \"f\": []\n}"
        );
        assert_eq!(Dumps::WRITE_JSON.text(&PyValue::Float(f64::NAN)), "null");
    }

    #[test]
    fn duplicate_keys_keep_the_first_place_and_the_last_value() {
        let doc = loads(r#"{"a": 1, "b": 2, "a": 3}"#).unwrap();
        assert_eq!(Dumps::DEFAULT.text(&doc), r#"{"a": 3, "b": 2}"#);
    }

    #[test]
    fn equality_is_pythons() {
        assert!(PyValue::Int(21).py_eq(&PyValue::Float(21.0)));
        assert!(PyValue::Bool(true).py_eq(&PyValue::Int(1)));
        assert!(!PyValue::Str("1".into()).py_eq(&PyValue::Int(1)));
        assert!(
            !PyValue::Int(9_007_199_254_740_993).py_eq(&PyValue::Float(9_007_199_254_740_992.0))
        );
    }

    #[test]
    fn str_and_truthiness_are_pythons() {
        assert_eq!(PyValue::Null.py_str(), "None");
        assert_eq!(PyValue::Float(100.0).py_str(), "100.0");
        assert_eq!(
            loads(r#"["a", {"k": true}]"#).unwrap().py_str(),
            "['a', {'k': True}]"
        );
        assert!(!PyValue::Float(0.0).truthy() && PyValue::Int(2).truthy());
    }

    #[test]
    fn stdev_handles_zero_spread_and_exponent_spread() {
        assert_eq!(stdev(&[0.1, 0.1, 0.1]), Some(0.0));
        assert_eq!(stdev(&[1.0]), None);
        assert_eq!(stdev(&[1.0, 3.0]), Some(2f64.sqrt()));
        assert!(stdev(&[1e-300, 2e-300, 3e-300]).is_some_and(|s| s > 0.0));
    }

    #[test]
    fn floats_parse_like_python() {
        assert_eq!(py_float("1_000.5"), Some(1000.5));
        assert_eq!(py_float("1__0"), None);
        assert_eq!(py_float(" 2.5 "), Some(2.5));
        assert_eq!(py_float("abc"), None);
    }
}
