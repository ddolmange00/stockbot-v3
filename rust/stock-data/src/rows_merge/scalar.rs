//! A row cell as Python compared it — the merges compare whole rows column by column with `!=`, so the
//! cell type keeps Python's equality (`1 == 1.0 == True`, `nan != nan`, a string equals only a string).
//!
//! Also the canonical JSON the DART `fact_id` hashes (`json.dumps(sort_keys=True,
//! separators=(",", ":"), ensure_ascii=False)` of str / int / float / bool / None cells).

use std::cmp::Ordering;

use crate::bars_ingest::pyrepr::float_repr;

/// One cell.
#[derive(Clone, Debug)]
pub enum Scalar {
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
}

impl Scalar {
    fn number(&self) -> Option<f64> {
        match self {
            Scalar::Bool(b) => Some(f64::from(u8::from(*b))),
            Scalar::Int(i) => Some(*i as f64),
            Scalar::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// The text, when the cell is a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Scalar::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The integer, when the cell is an `int` (a `bool` is not taken for one here).
    pub fn as_int(&self) -> Option<i64> {
        match self {
            Scalar::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// Python `<` between two cells of comparable types (`str`/`str`, numbers), else `None`
    /// (Python would raise `TypeError`).
    pub fn py_cmp(&self, other: &Scalar) -> Option<Ordering> {
        match (self, other) {
            (Scalar::Str(a), Scalar::Str(b)) => Some(a.cmp(b)),
            (Scalar::Int(a), Scalar::Int(b)) => Some(a.cmp(b)),
            _ => match (self.number(), other.number()) {
                (Some(a), Some(b)) => a.partial_cmp(&b),
                _ => None,
            },
        }
    }

    /// The cell as Python's `json.dumps` writes it.
    pub fn json(&self) -> String {
        match self {
            Scalar::Null => "null".to_string(),
            Scalar::Bool(true) => "true".to_string(),
            Scalar::Bool(false) => "false".to_string(),
            Scalar::Int(i) => i.to_string(),
            Scalar::Float(f) if f.is_nan() => "NaN".to_string(),
            Scalar::Float(f) if f.is_infinite() => {
                if *f > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
            }
            Scalar::Float(f) => float_repr(*f),
            Scalar::Str(s) => json_str(s),
        }
    }
}

impl PartialEq for Scalar {
    /// Python `==`: numbers across `bool`/`int`/`float` by value (`nan` equals nothing), strings by
    /// text, `None` only to `None`.
    fn eq(&self, other: &Scalar) -> bool {
        match (self, other) {
            (Scalar::Null, Scalar::Null) => true,
            (Scalar::Str(a), Scalar::Str(b)) => a == b,
            (Scalar::Int(a), Scalar::Int(b)) => a == b,
            _ => match (self.number(), other.number()) {
                (Some(a), Some(b)) => a == b,
                _ => false,
            },
        }
    }
}

/// `json.dumps(str, ensure_ascii=False)`: `"` and `\` escaped, the C0 controls as `\n \r \t \b \f`
/// or `\u00XX`, everything else as it is.
pub fn json_str(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `json.dumps(dict, sort_keys=True, separators=(",", ":"), ensure_ascii=False)`.
pub fn canonical_json(entries: &[(&str, &Scalar)]) -> String {
    let mut sorted: Vec<&(&str, &Scalar)> = entries.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    let body: Vec<String> = sorted
        .iter()
        .map(|(k, v)| format!("{}:{}", json_str(k), v.json()))
        .collect();
    format!("{{{}}}", body.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equality_is_pythons() {
        assert_eq!(Scalar::Int(1), Scalar::Float(1.0));
        assert_eq!(Scalar::Bool(true), Scalar::Int(1));
        assert_ne!(Scalar::Float(f64::NAN), Scalar::Float(f64::NAN));
        assert_ne!(Scalar::Str("1".into()), Scalar::Int(1));
        assert_ne!(Scalar::Null, Scalar::Int(0));
    }

    #[test]
    fn canonical_json_is_pythons() {
        let a = Scalar::Str("가\"\n".into());
        let b = Scalar::Int(3);
        let c = Scalar::Null;
        assert_eq!(
            canonical_json(&[("b", &b), ("a", &a), ("c", &c)]),
            "{\"a\":\"가\\\"\\n\",\"b\":3,\"c\":null}"
        );
        assert_eq!(Scalar::Float(1e16).json(), "1e+16");
        assert_eq!(json_str("\u{1}"), "\"\\u0001\"");
    }
}
