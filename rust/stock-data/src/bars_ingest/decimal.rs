//! Exact decimals the way Python's `decimal.Decimal` holds them.
//!
//! The collectors parse source text into `Decimal` (that parse stays in Python — it is the source
//! format); what crosses into Rust is the `str()` of each value, and what has to come back out is
//! the same numbers: the same price scale (the exponent is **not** normalised — `"1.50"` keeps two
//! places), the same integer ticks, the same comparisons, and, where a value is printed into a
//! message, the same text (`Decimal.__str__`, the to-scientific-string rule).
//!
//! The coefficient is a `u128` (38 decimal digits). Python's context precision is 28 digits: an
//! arithmetic result wider than that is rounded there; here it is refused instead
//! ([`DecimalError::Precision`]) — a bar value never has that many digits, and refusing keeps every
//! number this module produces exact.

use std::cmp::Ordering;
use std::fmt;

/// Python's default context precision (`decimal.getcontext().prec`).
pub const PY_PRECISION: u32 = 28;

/// A decimal value: finite (`sign × coefficient × 10^exponent`), infinite, or NaN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dec {
    /// A finite number. `negative` is kept for zero too (`Decimal("-0")` prints `-0`).
    Finite {
        /// Sign.
        negative: bool,
        /// Coefficient, without leading zeros (`0` for zero).
        coefficient: u128,
        /// Exponent.
        exponent: i32,
    },
    /// `Infinity` / `-Infinity`.
    Infinite {
        /// Sign.
        negative: bool,
    },
    /// `NaN` / `sNaN` (a payload, if any, is kept for printing).
    NaN {
        /// Sign.
        negative: bool,
        /// Signalling NaN.
        signaling: bool,
        /// Diagnostic payload digits (`NaN123`), empty when none.
        payload: u128,
    },
}

/// Why a decimal operation could not be done exactly.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecimalError {
    /// The text is not a decimal number.
    Syntax(String),
    /// More digits than the exact representation holds, or a result wider than
    /// [`PY_PRECISION`] (Python would round it; this module does not).
    Precision(String),
    /// Python raises `decimal.InvalidOperation` here (a NaN compared, `inf - inf`).
    InvalidOperation,
}

impl fmt::Display for DecimalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DecimalError::Syntax(text) => write!(f, "decimal text is not a number: {text:?}"),
            DecimalError::Precision(what) => write!(f, "decimal precision exceeded: {what}"),
            DecimalError::InvalidOperation => f.write_str("[<class 'decimal.InvalidOperation'>]"),
        }
    }
}

impl std::error::Error for DecimalError {}

fn digits_of(value: u128) -> u32 {
    if value == 0 { 1 } else { value.ilog10() + 1 }
}

fn pow10(exp: u32) -> Option<u128> {
    10u128.checked_pow(exp)
}

impl Dec {
    /// A finite value from an integer.
    pub fn from_i128(value: i128) -> Dec {
        Dec::Finite {
            negative: value < 0,
            coefficient: value.unsigned_abs(),
            exponent: 0,
        }
    }

    /// Parse decimal text the way `Decimal(text)` does for numeric strings: an optional sign,
    /// digits with an optional point, an optional exponent; `Infinity`/`Inf`, `NaN`, `sNaN`
    /// (case-insensitive). Leading zeros of the coefficient are dropped, the exponent is kept.
    ///
    /// # Errors
    ///
    /// [`DecimalError::Syntax`] for anything else, [`DecimalError::Precision`] past 38 digits.
    pub fn parse(text: &str) -> Result<Dec, DecimalError> {
        let syntax = || DecimalError::Syntax(text.to_string());
        let (negative, body) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        let lower = body.to_ascii_lowercase();
        if lower == "inf" || lower == "infinity" {
            return Ok(Dec::Infinite { negative });
        }
        for (prefix, signaling) in [("snan", true), ("nan", false)] {
            if let Some(rest) = lower.strip_prefix(prefix) {
                if !rest.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(syntax());
                }
                let trimmed = rest.trim_start_matches('0');
                let payload = if trimmed.is_empty() {
                    0
                } else {
                    trimmed.parse::<u128>().map_err(|_| syntax())?
                };
                return Ok(Dec::NaN {
                    negative,
                    signaling,
                    payload,
                });
            }
        }
        let (mantissa, exponent_text) = match body.find(['e', 'E']) {
            Some(at) => (&body[..at], Some(&body[at + 1..])),
            None => (body, None),
        };
        let (int_part, frac_part) = match mantissa.find('.') {
            Some(at) => (&mantissa[..at], &mantissa[at + 1..]),
            None => (mantissa, ""),
        };
        let digit_ok = |s: &str| s.bytes().all(|b| b.is_ascii_digit() || b == b'_');
        if (int_part.is_empty() && frac_part.is_empty())
            || !digit_ok(int_part)
            || !digit_ok(frac_part)
        {
            return Err(syntax());
        }
        let mut exponent: i64 = match exponent_text {
            None => 0,
            Some(e) => {
                let (neg, digits) = match e.as_bytes().first() {
                    Some(b'-') => (true, &e[1..]),
                    Some(b'+') => (false, &e[1..]),
                    _ => (false, e),
                };
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(syntax());
                }
                let magnitude: i64 = digits.parse().map_err(|_| syntax())?;
                if neg { -magnitude } else { magnitude }
            }
        };
        let digits: String = int_part
            .chars()
            .chain(frac_part.chars())
            .filter(|c| *c != '_')
            .collect();
        exponent -= frac_part.chars().filter(|c| *c != '_').count() as i64;
        let significant = digits.trim_start_matches('0');
        let coefficient = if significant.is_empty() {
            0
        } else {
            if significant.len() > 38 {
                return Err(DecimalError::Precision(format!(
                    "{text} has more than 38 digits"
                )));
            }
            significant.parse::<u128>().map_err(|_| syntax())?
        };
        let exponent = i32::try_from(exponent)
            .map_err(|_| DecimalError::Precision(format!("{text}: exponent out of range")))?;
        Ok(Dec::Finite {
            negative,
            coefficient,
            exponent,
        })
    }

    /// `Decimal.is_finite()`.
    pub fn is_finite(&self) -> bool {
        matches!(self, Dec::Finite { .. })
    }

    /// `Decimal.is_nan()` (quiet or signalling).
    pub fn is_nan(&self) -> bool {
        matches!(self, Dec::NaN { .. })
    }

    /// The exponent of a finite value.
    pub fn exponent(&self) -> Option<i32> {
        match self {
            Dec::Finite { exponent, .. } => Some(*exponent),
            _ => None,
        }
    }

    /// `str(Decimal)` — the to-scientific-string rule (`_pydecimal.Decimal.__str__`).
    pub fn to_py_string(&self) -> String {
        match *self {
            Dec::Infinite { negative } => format!("{}Infinity", if negative { "-" } else { "" }),
            Dec::NaN {
                negative,
                signaling,
                payload,
            } => {
                let mut out = String::new();
                if negative {
                    out.push('-');
                }
                out.push_str(if signaling { "sNaN" } else { "NaN" });
                if payload != 0 {
                    out.push_str(&payload.to_string());
                }
                out
            }
            Dec::Finite {
                negative,
                coefficient,
                exponent,
            } => {
                let digits = coefficient.to_string();
                let len = digits.len() as i64;
                let exp = i64::from(exponent);
                let leftdigits = exp + len;
                let dotplace = if exp <= 0 && leftdigits > -6 {
                    leftdigits
                } else {
                    1
                };
                let (intpart, fracpart) = if dotplace <= 0 {
                    (
                        "0".to_string(),
                        format!(".{}{}", "0".repeat((-dotplace) as usize), digits),
                    )
                } else if dotplace >= len {
                    (
                        format!("{}{}", digits, "0".repeat((dotplace - len) as usize)),
                        String::new(),
                    )
                } else {
                    (
                        digits[..dotplace as usize].to_string(),
                        format!(".{}", &digits[dotplace as usize..]),
                    )
                };
                let exp_text = if leftdigits == dotplace {
                    String::new()
                } else {
                    format!("E{:+}", leftdigits - dotplace)
                };
                format!(
                    "{}{intpart}{fracpart}{exp_text}",
                    if negative { "-" } else { "" }
                )
            }
        }
    }

    /// The nearest `f64` — `float(Decimal)` (correctly rounded, through the decimal text).
    pub fn to_f64(&self) -> f64 {
        match *self {
            Dec::Infinite { negative } => {
                if negative {
                    f64::NEG_INFINITY
                } else {
                    f64::INFINITY
                }
            }
            Dec::NaN { .. } => f64::NAN,
            Dec::Finite {
                negative,
                coefficient,
                exponent,
            } => {
                let text = format!(
                    "{}{}e{}",
                    if negative { "-" } else { "" },
                    coefficient,
                    exponent
                );
                text.parse::<f64>().unwrap_or(f64::NAN)
            }
        }
    }

    /// Value comparison (`<`, `==` …). Python raises `InvalidOperation` for an ordering
    /// comparison that involves a NaN; so does this.
    ///
    /// # Errors
    ///
    /// [`DecimalError::InvalidOperation`] when either side is a NaN.
    pub fn cmp_value(&self, other: &Dec) -> Result<Ordering, DecimalError> {
        if self.is_nan() || other.is_nan() {
            return Err(DecimalError::InvalidOperation);
        }
        Ok(compare(self, other))
    }

    /// `self <= 0` etc. as a value comparison with zero.
    ///
    /// # Errors
    ///
    /// As [`Dec::cmp_value`].
    pub fn cmp_zero(&self) -> Result<Ordering, DecimalError> {
        self.cmp_value(&Dec::from_i128(0))
    }

    /// `Decimal.__eq__` by value: NaN equals nothing (no signal).
    pub fn value_eq(&self, other: &Dec) -> bool {
        !self.is_nan() && !other.is_nan() && compare(self, other) == Ordering::Equal
    }

    /// `self - other` exactly (Python's result for any operand that fits the context
    /// precision: aligned to the smaller exponent, never normalised).
    ///
    /// # Errors
    ///
    /// [`DecimalError::InvalidOperation`] for `inf - inf` and a signalling NaN,
    /// [`DecimalError::Precision`] when the exact result needs more than 28 digits.
    pub fn sub(&self, other: &Dec) -> Result<Dec, DecimalError> {
        match (*self, *other) {
            (
                Dec::NaN {
                    signaling: true, ..
                },
                _,
            )
            | (
                _,
                Dec::NaN {
                    signaling: true, ..
                },
            ) => Err(DecimalError::InvalidOperation),
            (nan @ Dec::NaN { .. }, _) => Ok(nan),
            (_, nan @ Dec::NaN { .. }) => Ok(nan),
            (Dec::Infinite { negative: a }, Dec::Infinite { negative: b }) => {
                if a == b {
                    Err(DecimalError::InvalidOperation)
                } else {
                    Ok(Dec::Infinite { negative: a })
                }
            }
            (inf @ Dec::Infinite { .. }, _) => Ok(inf),
            (_, Dec::Infinite { negative }) => Ok(Dec::Infinite {
                negative: !negative,
            }),
            (
                Dec::Finite {
                    negative: an,
                    coefficient: ac,
                    exponent: ae,
                },
                Dec::Finite {
                    negative: bn,
                    coefficient: bc,
                    exponent: be,
                },
            ) => {
                let exponent = ae.min(be);
                let too_wide = || {
                    DecimalError::Precision(format!(
                        "{} - {}",
                        self.to_py_string(),
                        other.to_py_string()
                    ))
                };
                let align = |c: u128, e: i32| -> Result<u128, DecimalError> {
                    pow10((e - exponent) as u32)
                        .and_then(|p| c.checked_mul(p))
                        .ok_or_else(too_wide)
                };
                let a = align(ac, ae)?;
                let b = align(bc, be)?;
                // a·(−1)^an − b·(−1)^bn
                let (negative, coefficient) = match (an, !bn) {
                    (x, y) if x == y => (x, a.checked_add(b).ok_or_else(too_wide)?),
                    (x, _) => {
                        if a >= b {
                            (x, a - b)
                        } else {
                            (!x, b - a)
                        }
                    }
                };
                if coefficient != 0 && digits_of(coefficient) > PY_PRECISION {
                    return Err(too_wide());
                }
                // A zero result is +0 unless both terms were negative (round-half-even rule).
                let negative = if coefficient == 0 {
                    an && !bn
                } else {
                    negative
                };
                Ok(Dec::Finite {
                    negative,
                    coefficient,
                    exponent,
                })
            }
        }
    }

    /// `self / divisor` for a positive integer divisor, rounded to 28 significant digits
    /// half-even — exactly `Decimal.__truediv__` in the default context.
    ///
    /// # Errors
    ///
    /// [`DecimalError::InvalidOperation`] for a signalling NaN.
    pub fn div_int(&self, divisor: u64) -> Result<Dec, DecimalError> {
        match *self {
            Dec::NaN {
                signaling: true, ..
            } => Err(DecimalError::InvalidOperation),
            nan @ Dec::NaN { .. } => Ok(nan),
            inf @ Dec::Infinite { .. } => Ok(inf),
            Dec::Finite {
                negative,
                coefficient,
                exponent,
            } => {
                let divisor_u = u128::from(divisor);
                let ideal_exp = exponent;
                if coefficient == 0 {
                    return Ok(Dec::Finite {
                        negative,
                        coefficient: 0,
                        exponent: ideal_exp,
                    });
                }
                let len_a = digits_of(coefficient) as i64;
                let len_b = digits_of(divisor_u) as i64;
                let shift = len_b - len_a + i64::from(PY_PRECISION) + 1;
                let mut exp = i64::from(exponent) - shift;
                // Long division of coefficient·10^shift (or coefficient / 10^-shift) by divisor,
                // digit by digit: the remainder stays below the divisor (< 2^64).
                let (mut quotient, remainder) = if shift >= 0 {
                    long_div_shifted(coefficient, shift as u32, divisor_u)
                } else {
                    let scaled = pow10((-shift) as u32)
                        .and_then(|p| divisor_u.checked_mul(p))
                        .ok_or_else(|| DecimalError::Precision("division".into()))?;
                    (coefficient / scaled, coefficient % scaled)
                };
                if remainder != 0 {
                    if quotient % 5 == 0 {
                        quotient += 1;
                    }
                } else {
                    while exp < i64::from(ideal_exp) && quotient % 10 == 0 {
                        quotient /= 10;
                        exp += 1;
                    }
                }
                // `_fix`: round to the context precision, half-even.
                let digits = digits_of(quotient);
                if digits > PY_PRECISION {
                    let drop = digits - PY_PRECISION;
                    let scale = pow10(drop).expect("drop <= 10");
                    let mut kept = quotient / scale;
                    let rest = quotient % scale;
                    let half = scale / 2;
                    if rest > half || (rest == half && kept % 2 == 1) {
                        kept += 1;
                    }
                    quotient = kept;
                    exp += i64::from(drop);
                }
                let exponent = i32::try_from(exp)
                    .map_err(|_| DecimalError::Precision("division exponent".into()))?;
                Ok(Dec::Finite {
                    negative,
                    coefficient: quotient,
                    exponent,
                })
            }
        }
    }
}

/// `(a · 10^shift) divmod b`, digit by digit (the quotient has at most 30 digits here).
fn long_div_shifted(a: u128, shift: u32, b: u128) -> (u128, u128) {
    let mut quotient: u128 = 0;
    let mut remainder: u128 = 0;
    let digits = a.to_string();
    for byte in digits
        .bytes()
        .chain(std::iter::repeat_n(b'0', shift as usize))
    {
        remainder = remainder * 10 + u128::from(byte - b'0');
        quotient = quotient * 10 + remainder / b;
        remainder %= b;
    }
    (quotient, remainder)
}

/// Total order of two non-NaN values.
fn compare(a: &Dec, b: &Dec) -> Ordering {
    let rank = |d: &Dec| match d {
        Dec::Infinite { negative: true } => 0,
        Dec::Finite { .. } => 1,
        Dec::Infinite { negative: false } => 2,
        Dec::NaN { .. } => unreachable!("NaN is screened by the caller"),
    };
    match (a, b) {
        (
            Dec::Finite {
                negative: an,
                coefficient: ac,
                exponent: ae,
            },
            Dec::Finite {
                negative: bn,
                coefficient: bc,
                exponent: be,
            },
        ) => {
            let a_zero = *ac == 0;
            let b_zero = *bc == 0;
            let sign_a = if a_zero {
                0
            } else if *an {
                -1
            } else {
                1
            };
            let sign_b = if b_zero {
                0
            } else if *bn {
                -1
            } else {
                1
            };
            if sign_a != sign_b {
                return sign_a.cmp(&sign_b);
            }
            if sign_a == 0 {
                return Ordering::Equal;
            }
            let magnitude = compare_magnitude(*ac, *ae, *bc, *be);
            if sign_a < 0 {
                magnitude.reverse()
            } else {
                magnitude
            }
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Compare `ac·10^ae` with `bc·10^be`, both coefficients non-zero.
fn compare_magnitude(ac: u128, ae: i32, bc: u128, be: i32) -> Ordering {
    let adjusted_a = i64::from(ae) + i64::from(digits_of(ac)) - 1;
    let adjusted_b = i64::from(be) + i64::from(digits_of(bc)) - 1;
    if adjusted_a != adjusted_b {
        return adjusted_a.cmp(&adjusted_b);
    }
    // Same leading power of ten: pad the shorter coefficient to the longer one's digit count
    // (at most 38 digits, so it fits).
    let (da, db) = (digits_of(ac), digits_of(bc));
    let width = da.max(db);
    let pa = ac * pow10(width - da).expect("<= 38 digits");
    let pb = bc * pow10(width - db).expect("<= 38 digits");
    pa.cmp(&pb)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(text: &str) -> Dec {
        Dec::parse(text).unwrap()
    }

    #[test]
    fn str_round_trips_python_forms() {
        for text in [
            "71500",
            "71500.0",
            "1.50",
            "0.0001",
            "1E+3",
            "1.20E+3",
            "-5",
            "0",
            "-0",
            "0E-8",
            "5E-8",
            "0.0000012",
            "1E-7",
            "0.000",
            "Infinity",
            "-Infinity",
            "NaN",
            "sNaN",
            "-NaN12",
        ] {
            assert_eq!(d(text).to_py_string(), text);
        }
        assert_eq!(d("1e3").to_py_string(), "1E+3");
        assert_eq!(d("007.10").to_py_string(), "7.10");
        assert_eq!(d(".5").to_py_string(), "0.5");
        assert_eq!(d("inf").to_py_string(), "Infinity");
    }

    #[test]
    fn values_compare_across_exponents() {
        assert!(d("7150").value_eq(&d("7150.0")));
        assert_eq!(d("0.1").cmp_value(&d("0.10000")).unwrap(), Ordering::Equal);
        assert_eq!(d("-1").cmp_value(&d("-0.5")).unwrap(), Ordering::Less);
        assert_eq!(d("1E+3").cmp_value(&d("999.9")).unwrap(), Ordering::Greater);
        assert_eq!(d("-0").cmp_value(&d("0")).unwrap(), Ordering::Equal);
        assert!(d("NaN").cmp_value(&d("1")).is_err());
    }

    #[test]
    fn subtraction_and_division_follow_the_default_context() {
        assert_eq!(
            d("1000.50").sub(&d("500")).unwrap().to_py_string(),
            "500.50"
        );
        assert_eq!(d("5.0").sub(&d("5")).unwrap().to_py_string(), "0.0");
        assert_eq!(
            d("1").div_int(3).unwrap().to_py_string(),
            "0.3333333333333333333333333333"
        );
        assert_eq!(d("2296.5").div_int(10).unwrap().to_py_string(), "229.65");
        assert_eq!(d("7150000").div_int(100).unwrap().to_py_string(), "71500");
        assert_eq!(
            d("2").div_int(3).unwrap().to_py_string(),
            "0.6666666666666666666666666667"
        );
        assert_eq!(d("0.00").div_int(7).unwrap().to_py_string(), "0.00");
    }
}
