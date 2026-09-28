//! Python `decimal.Decimal`, the part the Toss follow-up uses.
//!
//! The Python producer keeps every broker amount as a `Decimal` built from the
//! broker's string and writes it back with `str()`, so the text a row carries
//! is Python's *to-scientific-string* of that exact value — trailing zeros and
//! exponent included (`"377500.00"` stays `"377500.00"`, `"1E+2"` stays
//! `"1E+2"`). The sums and products of the follow-up (the market NAV, the
//! capital snapshot, the capital-flow attribution) run under the default
//! context: 28 significant digits, `ROUND_HALF_EVEN`, and the exponent rules of
//! the General Decimal Arithmetic specification (a sum takes the smaller
//! exponent, a product the sum of both).
//!
//! This type is exactly that: a sign, a coefficient of decimal digits of any
//! length and an exponent. Construction from text is exact (as
//! `Decimal(str)`); `+`, `-` and `*` round to 28 digits like the default
//! context. `NaN` and the infinities are refused at the parse — every caller
//! refuses a non-finite amount anyway (`_decimal` · `parse_decimal`).

use std::cmp::Ordering;
use std::fmt;

/// Significant digits of Python's default decimal context.
pub const PRECISION: usize = 28;

/// A finite Python `Decimal`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PyDec {
    negative: bool,
    /// Most significant digit first; no leading zero except the single `0`.
    digits: Vec<u8>,
    exponent: i64,
}

fn trim(mut digits: Vec<u8>) -> Vec<u8> {
    let zeros = digits.iter().take_while(|d| **d == 0).count();
    if zeros == digits.len() {
        return vec![0];
    }
    digits.drain(..zeros);
    digits
}

fn is_zero(digits: &[u8]) -> bool {
    digits.iter().all(|d| *d == 0)
}

fn cmp_mag(a: &[u8], b: &[u8]) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn add_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len().max(b.len()) + 1);
    let (mut i, mut j, mut carry) = (a.len(), b.len(), 0u8);
    while i > 0 || j > 0 || carry > 0 {
        let x = if i > 0 {
            i -= 1;
            a[i]
        } else {
            0
        };
        let y = if j > 0 {
            j -= 1;
            b[j]
        } else {
            0
        };
        let sum = x + y + carry;
        out.push(sum % 10);
        carry = sum / 10;
    }
    out.reverse();
    trim(out)
}

/// `a - b` for `a >= b`.
fn sub_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len());
    let (mut i, mut j, mut borrow) = (a.len(), b.len(), 0i8);
    while i > 0 {
        i -= 1;
        let y = if j > 0 {
            j -= 1;
            b[j] as i8
        } else {
            0
        };
        let mut diff = a[i] as i8 - y - borrow;
        if diff < 0 {
            diff += 10;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push(diff as u8);
    }
    out.reverse();
    trim(out)
}

fn mul_mag(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut acc = vec![0u32; a.len() + b.len()];
    for (i, x) in a.iter().enumerate().rev() {
        for (j, y) in b.iter().enumerate().rev() {
            acc[i + j + 1] += u32::from(*x) * u32::from(*y);
        }
    }
    for k in (1..acc.len()).rev() {
        let carry = acc[k] / 10;
        acc[k] %= 10;
        acc[k - 1] += carry;
    }
    trim(acc.into_iter().map(|d| d as u8).collect())
}

impl PyDec {
    /// `Decimal("0")`.
    pub fn zero() -> PyDec {
        PyDec {
            negative: false,
            digits: vec![0],
            exponent: 0,
        }
    }

    /// `Decimal(text)` for a finite value: surrounding whitespace is ignored,
    /// then `[+-]digits[.digits][(e|E)[+-]digits]` (either side of the point
    /// may be empty, not both). `None` for anything else, `NaN` and the
    /// infinities included.
    pub fn parse(text: &str) -> Option<PyDec> {
        let text = text.trim();
        let (negative, body) = match text.as_bytes().first()? {
            b'-' => (true, &text[1..]),
            b'+' => (false, &text[1..]),
            _ => (false, text),
        };
        let (number, exponent) = match body.find(['e', 'E']) {
            Some(at) => {
                let raw = &body[at + 1..];
                let unsigned = raw.strip_prefix(['+', '-']).unwrap_or(raw);
                if unsigned.is_empty() || !unsigned.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                (&body[..at], raw.parse::<i64>().ok()?)
            }
            None => (body, 0),
        };
        let (int_part, frac_part) = number.split_once('.').unwrap_or((number, ""));
        if (int_part.is_empty() && frac_part.is_empty())
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let digits: Vec<u8> = int_part
            .bytes()
            .chain(frac_part.bytes())
            .map(|b| b - b'0')
            .collect();
        let exponent = exponent.checked_sub(i64::try_from(frac_part.len()).ok()?)?;
        Some(PyDec {
            negative,
            digits: trim(digits),
            exponent,
        })
    }

    /// Whether the value is zero (either sign).
    pub fn is_zero(&self) -> bool {
        is_zero(&self.digits)
    }

    /// Whether the value is below zero (`-0` is not).
    pub fn is_negative(&self) -> bool {
        self.negative && !self.is_zero()
    }

    /// Whether the value is above zero.
    pub fn is_positive(&self) -> bool {
        !self.negative && !self.is_zero()
    }

    /// `abs(self)`.
    pub fn abs(&self) -> PyDec {
        PyDec {
            negative: false,
            ..self.clone()
        }
    }

    fn negated(&self) -> PyDec {
        PyDec {
            negative: !self.negative,
            ..self.clone()
        }
    }

    /// The coefficient scaled to `exponent` (`<= self.exponent`).
    fn scaled(&self, exponent: i64) -> Vec<u8> {
        let shift = usize::try_from(self.exponent - exponent).unwrap_or(0);
        let mut digits = self.digits.clone();
        if !is_zero(&digits) {
            digits.extend(std::iter::repeat_n(0, shift));
        }
        digits
    }

    /// Rounds to [`PRECISION`] digits, half-even (Python `_fix`).
    fn fixed(mut self) -> PyDec {
        if self.digits.len() <= PRECISION {
            return self;
        }
        let drop = self.digits.len() - PRECISION;
        let rest = self.digits.split_off(PRECISION);
        let first = rest[0];
        let tail_nonzero = rest[1..].iter().any(|d| *d != 0);
        let last_odd = self.digits[PRECISION - 1] % 2 == 1;
        let up = first > 5 || (first == 5 && (tail_nonzero || last_odd));
        self.exponent += i64::try_from(drop).unwrap_or(i64::MAX);
        if up {
            self.digits = add_mag(&self.digits, &[1]);
            if self.digits.len() > PRECISION {
                self.digits.pop();
                self.exponent += 1;
            }
        }
        self
    }

    /// `self + other` under the default context.
    pub fn add(&self, other: &PyDec) -> PyDec {
        let exponent = self.exponent.min(other.exponent);
        let a = self.scaled(exponent);
        let b = other.scaled(exponent);
        let (negative, digits) = if self.negative == other.negative {
            (self.negative, add_mag(&a, &b))
        } else {
            match cmp_mag(&a, &b) {
                Ordering::Less => (other.negative, sub_mag(&b, &a)),
                _ => (self.negative, sub_mag(&a, &b)),
            }
        };
        // An exact zero sum is negative only when both operands are
        // (ROUND_HALF_EVEN is not ROUND_FLOOR).
        let negative = if is_zero(&digits) {
            self.negative && other.negative
        } else {
            negative
        };
        PyDec {
            negative,
            digits,
            exponent,
        }
        .fixed()
    }

    /// `self - other` under the default context.
    pub fn sub(&self, other: &PyDec) -> PyDec {
        self.add(&other.negated())
    }

    /// `self * other` under the default context.
    pub fn mul(&self, other: &PyDec) -> PyDec {
        PyDec {
            negative: self.negative != other.negative,
            digits: mul_mag(&self.digits, &other.digits),
            exponent: self.exponent + other.exponent,
        }
        .fixed()
    }

    /// Numeric comparison (`Decimal("1.0") == Decimal("1")`, `-0 == 0`).
    pub fn cmp_value(&self, other: &PyDec) -> Ordering {
        if self.is_zero() && other.is_zero() {
            return Ordering::Equal;
        }
        let sign = |d: &PyDec| -> i8 {
            if d.is_zero() {
                0
            } else if d.negative {
                -1
            } else {
                1
            }
        };
        let (sa, sb) = (sign(self), sign(other));
        if sa != sb {
            return sa.cmp(&sb);
        }
        let exponent = self.exponent.min(other.exponent);
        let magnitude = cmp_mag(&self.scaled(exponent), &other.scaled(exponent));
        if sa < 0 {
            magnitude.reverse()
        } else {
            magnitude
        }
    }

    /// Numeric equality.
    pub fn eq_value(&self, other: &PyDec) -> bool {
        self.cmp_value(other) == Ordering::Equal
    }
}

/// Python `str(Decimal)` — the to-scientific-string of the exact value.
impl fmt::Display for PyDec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits: String = self.digits.iter().map(|d| char::from(b'0' + d)).collect();
        let len = i64::try_from(digits.len()).unwrap_or(i64::MAX);
        let leftdigits = self.exponent + len;
        let dotplace = if self.exponent <= 0 && leftdigits > -6 {
            leftdigits
        } else {
            1
        };
        let (int_part, frac_part) = if dotplace <= 0 {
            (
                "0".to_string(),
                format!(
                    ".{}{digits}",
                    "0".repeat(usize::try_from(-dotplace).unwrap_or(0))
                ),
            )
        } else if dotplace >= len {
            (
                format!(
                    "{digits}{}",
                    "0".repeat(usize::try_from(dotplace - len).unwrap_or(0))
                ),
                String::new(),
            )
        } else {
            let at = usize::try_from(dotplace).unwrap_or(0);
            (digits[..at].to_string(), format!(".{}", &digits[at..]))
        };
        let exp = if leftdigits == dotplace {
            String::new()
        } else {
            format!("E{:+}", leftdigits - dotplace)
        };
        let sign = if self.negative { "-" } else { "" };
        write!(f, "{sign}{int_part}{frac_part}{exp}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> PyDec {
        PyDec::parse(text).unwrap()
    }

    #[test]
    fn str_round_trips_python_text() {
        // Every expectation is CPython 3.12 `str(Decimal(text))`.
        for (text, python) in [
            ("377500.00", "377500.00"),
            ("007.50", "7.50"),
            ("0.00", "0.00"),
            ("-0", "-0"),
            ("1E+2", "1E+2"),
            ("1e2", "1E+2"),
            ("100", "100"),
            ("0.0000001", "1E-7"),
            ("0.000001", "0.000001"),
            ("123.456e-10", "1.23456E-8"),
            (".5", "0.5"),
            ("5.", "5"),
            ("+3", "3"),
            (" 12 ", "12"),
            ("0E+2", "0E+2"),
            (
                "0.12345678901234567890123456789",
                "0.12345678901234567890123456789",
            ),
            (
                "72000.000000000000000000000001",
                "72000.000000000000000000000001",
            ),
        ] {
            assert_eq!(d(text).to_string(), python, "{text}");
        }
        // (Python also accepts `1_000`; no broker writes one, so this port refuses it.)
        for bad in [
            "", "NaN", "Infinity", "-inf", "1.2.3", "1e", "e5", "abc", "1_000", ".",
        ] {
            assert!(PyDec::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn arithmetic_keeps_python_exponents_and_precision() {
        // CPython 3.12, default context.
        assert_eq!(d("0").add(&d("377500.00")).to_string(), "377500.00");
        assert_eq!(d("1500000").add(&d("377500.00")).to_string(), "1877500.00");
        assert_eq!(d("250.75").mul(&d("1387.84")).to_string(), "348000.8800");
        assert_eq!(d("1500000").sub(&d("1500000")).to_string(), "0");
        assert_eq!(d("-1").add(&d("-0")).to_string(), "-1");
        assert_eq!(d("-0").add(&d("-0")).to_string(), "-0");
        assert_eq!(d("-0").add(&d("0")).to_string(), "0");
        assert_eq!(d("0.00").sub(&d("0.00")).to_string(), "0.00");
        assert_eq!(d("1E+2").add(&d("1")).to_string(), "101");
        assert_eq!(d("1E+2").mul(&d("3")).to_string(), "3E+2");
        // 28 digits, half-even: Decimal("1") / 3 is not used; a long sum is.
        assert_eq!(
            d("0.12345678901234567890123456789")
                .add(&d("0"))
                .to_string(),
            "0.1234567890123456789012345679"
        );
        assert_eq!(
            d("9999999999999999999999999999.5").add(&d("0")).to_string(),
            "1.000000000000000000000000000E+28"
        );
        assert_eq!(
            d("72000.000000000000000000000001").mul(&d("2")).to_string(),
            "144000.0000000000000000000000"
        );
        assert!(d("1.0").eq_value(&d("1")));
        assert!(d("-0").eq_value(&d("0")));
        assert_eq!(d("-10000").abs().cmp_value(&d("10000")), Ordering::Equal);
        assert_eq!(d("9999.99").cmp_value(&d("10000")), Ordering::Less);
        assert_eq!(d("-2").cmp_value(&d("-10")), Ordering::Greater);
    }
}
