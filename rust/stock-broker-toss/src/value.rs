//! Toss decimal strings, read exactly.
//!
//! Every price, quantity, amount and rate in the Toss API is a JSON **string**
//! with `format: decimal` (`#/components/schemas/Order/properties/price`:
//! `"70000"`, `"185.5"`, `"0.5"`, `"0.00015"`). [`TossDecimal`] holds one as an
//! integer mantissa and a scale — no float is ever involved (AGENTS.md §3) —
//! and writes it back with the same digits, so a request body says exactly
//! what the caller meant and a response re-serializes unchanged.
//!
//! A string that is not a finite decimal (`""`, `"1e5"`, `"nan"`, a comma) is
//! refused, never read as `0`.

use std::cmp::Ordering;
use std::fmt;

/// The largest scale accepted: 18, the `stock-domain` `numeric::MAX_SCALE`, so
/// every value converts to a `Fixed` without rounding ([`TossDecimal::to_fixed_parts`]).
/// The spec's finest documented scale is 6 (fractional US quantities,
/// `#/components/schemas/OrderCreateRequest/oneOf/0/properties/quantity`).
pub const MAX_SCALE: u8 = 18;

/// An exact decimal: `units / 10^scale`. Equality and hashing compare the
/// literal `(units, scale)`, so `"10"` and `"10.0"` are different values of
/// this type; [`TossDecimal::same_value`] compares numbers.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TossDecimal {
    units: i128,
    scale: u8,
}

fn pow10(exp: u8) -> Option<i128> {
    10_i128.checked_pow(u32::from(exp))
}

impl TossDecimal {
    /// Parses a Toss decimal string: an optional `-`, digits, and an optional
    /// `.` followed by digits. No `+`, no thousands separator, no exponent, no
    /// surrounding blank; more than [`MAX_SCALE`] places or an `i128` overflow
    /// is `None`.
    pub fn parse(raw: &str) -> Option<TossDecimal> {
        let (negative, body) = match raw.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, raw),
        };
        let (whole, fraction, has_point) = match body.split_once('.') {
            Some((whole, fraction)) => (whole, fraction, true),
            None => (body, "", false),
        };
        if whole.is_empty() || (has_point && fraction.is_empty()) {
            return None;
        }
        if !whole.bytes().all(|b| b.is_ascii_digit())
            || !fraction.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let scale = u8::try_from(fraction.len()).ok()?;
        if scale > MAX_SCALE {
            return None;
        }
        let mut units: i128 = 0;
        for digit in whole.bytes().chain(fraction.bytes()) {
            units = units
                .checked_mul(10)?
                .checked_add(i128::from(digit - b'0'))?;
        }
        if negative {
            units = -units;
        }
        Some(TossDecimal { units, scale })
    }

    /// `units / 10^scale`; `None` for a scale above [`MAX_SCALE`].
    pub const fn from_parts(units: i128, scale: u8) -> Option<TossDecimal> {
        if scale > MAX_SCALE {
            return None;
        }
        Some(TossDecimal { units, scale })
    }

    /// A whole number.
    pub const fn from_int(value: i64) -> TossDecimal {
        TossDecimal {
            units: value as i128,
            scale: 0,
        }
    }

    /// The mantissa.
    pub const fn units(self) -> i128 {
        self.units
    }

    /// Digits after the point, as written.
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// Greater than zero.
    pub const fn is_positive(self) -> bool {
        self.units > 0
    }

    /// Zero (at any scale).
    pub const fn is_zero(self) -> bool {
        self.units == 0
    }

    /// The same number with no trailing fractional zero (`"10.50"` → `"10.5"`,
    /// `"10.0"` → `"10"`).
    pub const fn normalized(self) -> TossDecimal {
        let mut units = self.units;
        let mut scale = self.scale;
        while scale > 0 && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        TossDecimal { units, scale }
    }

    /// Significant digits after the point (`"0.500"` → 1, `"10.0"` → 0).
    pub const fn fraction_digits(self) -> u8 {
        self.normalized().scale
    }

    /// No significant fraction.
    pub const fn is_integer(self) -> bool {
        self.fraction_digits() == 0
    }

    /// The value as a whole number when it has no significant fraction.
    pub const fn whole(self) -> Option<i128> {
        let normalized = self.normalized();
        if normalized.scale == 0 {
            Some(normalized.units)
        } else {
            None
        }
    }

    /// `(raw, scale)` for `stock_domain::numeric::Fixed::new` — the literal
    /// scale kept — when the mantissa fits `i64`; `None` otherwise (never a
    /// truncated value).
    pub fn to_fixed_parts(self) -> Option<(i64, u8)> {
        Some((i64::try_from(self.units).ok()?, self.scale))
    }

    /// Numeric order, whatever the two scales.
    pub fn cmp_value(&self, other: &TossDecimal) -> Ordering {
        let (a, b) = (self.normalized(), other.normalized());
        match a.scale.cmp(&b.scale) {
            Ordering::Equal => a.units.cmp(&b.units),
            Ordering::Less => match pow10(b.scale - a.scale).and_then(|f| a.units.checked_mul(f)) {
                Some(scaled) => scaled.cmp(&b.units),
                // |a| · 10^k overflowed i128, so |a| is the larger magnitude.
                None if a.units < 0 => Ordering::Less,
                None => Ordering::Greater,
            },
            Ordering::Greater => other.cmp_value(self).reverse(),
        }
    }

    /// The same number (`"10"` and `"10.00"`).
    pub fn same_value(&self, other: &TossDecimal) -> bool {
        self.cmp_value(other) == Ordering::Equal
    }
}

impl fmt::Display for TossDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.units < 0 { "-" } else { "" };
        let digits = self.units.unsigned_abs().to_string();
        if self.scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let scale = usize::from(self.scale);
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (whole, fraction) = padded.split_at(padded.len() - scale);
        write!(f, "{sign}{whole}.{fraction}")
    }
}

impl fmt::Debug for TossDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TossDecimal({self})")
    }
}

impl serde::Serialize for TossDecimal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

struct DecimalVisitor;

impl serde::de::Visitor<'_> for DecimalVisitor {
    type Value = TossDecimal;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a decimal string")
    }

    fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<TossDecimal, E> {
        TossDecimal::parse(value).ok_or_else(|| E::custom("not a decimal string"))
    }
}

impl<'de> serde::Deserialize<'de> for TossDecimal {
    /// A JSON string only: the spec types every decimal as `string`, so a JSON
    /// number is a contract break, not a value.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_str(DecimalVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(raw: &str) -> TossDecimal {
        TossDecimal::parse(raw).expect(raw)
    }

    #[test]
    fn exact_parse_round_trips_the_text() {
        for raw in [
            "70000",
            "185.5",
            "0.5",
            "0.00015",
            "1771.43",
            "-50000",
            "0",
            "3000000000",
            "1500.00",
            "0.000001",
        ] {
            assert_eq!(d(raw).to_string(), raw);
        }
        assert_eq!((d("185.50").units(), d("185.50").scale()), (18_550, 2));
        for bad in [
            "", " 1", "1 ", "+1", "1,000", "1e5", "nan", "-nan", "inf", ".5", "1.", "-", "1.2.3",
            "0x10", "１",
        ] {
            assert_eq!(TossDecimal::parse(bad), None, "{bad:?}");
        }
        assert_eq!(
            TossDecimal::parse("0.0000000000000000001"),
            None,
            "scale 19"
        );
        assert!(TossDecimal::parse(&"9".repeat(38)).is_some());
        assert_eq!(TossDecimal::parse(&"9".repeat(40)), None, "i128 overflow");
    }

    #[test]
    fn numeric_comparison_ignores_the_written_scale() {
        assert!(d("10").same_value(&d("10.00")));
        assert_ne!(d("10"), d("10.00"), "literal equality keeps the scale");
        assert_eq!(d("185.5").cmp_value(&d("185.49")), Ordering::Greater);
        assert_eq!(d("-1").cmp_value(&d("0.5")), Ordering::Less);
        assert_eq!(d("10.50").normalized().to_string(), "10.5");
        assert_eq!(d("10.0").fraction_digits(), 0);
        assert!(d("10.0").is_integer());
        assert_eq!(d("0.500").fraction_digits(), 1);
        assert_eq!(d("12.000").whole(), Some(12));
        assert_eq!(d("0.5").whole(), None);
        assert_eq!(d("70000").to_fixed_parts(), Some((70_000, 0)));
        assert_eq!(d(&"9".repeat(30)).to_fixed_parts(), None);
        let huge = d(&"9".repeat(37));
        let tiny = d("0.000000000000000001");
        assert_eq!(huge.cmp_value(&tiny), Ordering::Greater);
        assert_eq!(tiny.cmp_value(&huge), Ordering::Less);
    }

    #[test]
    fn serde_reads_strings_only() {
        let value: TossDecimal = serde_json::from_str("\"185.5\"").expect("string");
        assert_eq!(value, d("185.5"));
        assert_eq!(serde_json::to_string(&value).expect("ser"), "\"185.5\"");
        assert!(
            serde_json::from_str::<TossDecimal>("185.5").is_err(),
            "a JSON number"
        );
        assert!(serde_json::from_str::<TossDecimal>("\"abc\"").is_err());
        let none: Option<TossDecimal> = serde_json::from_str("null").expect("null");
        assert_eq!(none, None);
    }
}
