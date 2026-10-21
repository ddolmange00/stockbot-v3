//! KIS numeric strings, read exactly.
//!
//! KIS sends every number as a string — `"72600"`, `"72600.0000"`,
//! `"0.83000000"`, blanks, and `"-nan"` for an undefined average (legacy paper
//! fixture `inquire_daily_ccld_open.json`, `pchs_avg_pric`). A value that is
//! not a finite decimal is `None`, never `0` (AGENTS.md §3), and no float is
//! involved: a decimal is held as an integer mantissa and a scale.

use std::fmt;

/// An exact decimal: `units / 10^scale`.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct KisDecimal {
    units: i64,
    scale: u8,
}

/// The largest scale accepted (KIS rates carry eight places).
const MAX_SCALE: u8 = 18;

impl KisDecimal {
    /// Parses a KIS numeric string: optional sign, digits, optional fraction,
    /// thousands commas tolerated. Blank, `nan`, `-nan`, `inf`, a stray
    /// character or an `i64` overflow is `None`.
    pub fn parse(raw: &str) -> Option<KisDecimal> {
        let cleaned: String = raw.trim().chars().filter(|c| *c != ',').collect();
        if cleaned.is_empty() {
            return None;
        }
        let (negative, body) = match cleaned.as_bytes()[0] {
            b'-' => (true, &cleaned[1..]),
            b'+' => (false, &cleaned[1..]),
            _ => (false, cleaned.as_str()),
        };
        let (whole, fraction) = match body.split_once('.') {
            Some((whole, fraction)) => (whole, fraction),
            None => (body, ""),
        };
        if whole.is_empty() && fraction.is_empty() {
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
        let mut units: i64 = 0;
        for digit in whole.bytes().chain(fraction.bytes()) {
            units = units
                .checked_mul(10)?
                .checked_add(i64::from(digit - b'0'))?;
        }
        if negative {
            units = units.checked_neg()?;
        }
        Some(KisDecimal { units, scale })
    }

    /// The mantissa.
    pub const fn units(self) -> i64 {
        self.units
    }

    /// Digits after the point.
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// The value as a whole number when its fraction is zero
    /// (`"72600.0000"` → `72600`); `None` otherwise.
    pub fn whole(self) -> Option<i64> {
        let divisor = 10_i64.checked_pow(u32::from(self.scale))?;
        (self.units % divisor == 0).then_some(self.units / divisor)
    }

    /// `units / 10^scale`, built from a fixed-point figure (a US price at the
    /// account's money scale). `None` past [`MAX_SCALE`].
    pub fn from_units(units: i64, scale: u8) -> Option<KisDecimal> {
        (scale <= MAX_SCALE).then_some(KisDecimal { units, scale })
    }

    /// The mantissa at `scale` when the value is exact there
    /// (`"145.2500"` at 2 → `14525`, `"145.25"` at 4 → `1452500`);
    /// `None` when digits past `scale` are not zero (`"1.23456"` at 4) or the
    /// result leaves `i64`. Never rounds.
    pub fn units_at(self, scale: u8) -> Option<i64> {
        if scale >= self.scale {
            let factor = 10_i64.checked_pow(u32::from(scale - self.scale))?;
            self.units.checked_mul(factor)
        } else {
            let divisor = 10_i64.checked_pow(u32::from(self.scale - scale))?;
            (self.units % divisor == 0).then_some(self.units / divisor)
        }
    }
}

impl fmt::Display for KisDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.scale == 0 {
            return write!(f, "{}", self.units);
        }
        let sign = if self.units < 0 { "-" } else { "" };
        let digits = self.units.unsigned_abs().to_string();
        let scale = usize::from(self.scale);
        let padded = format!("{digits:0>width$}", width = scale + 1);
        let (whole, fraction) = padded.split_at(padded.len() - scale);
        write!(f, "{sign}{whole}.{fraction}")
    }
}

impl fmt::Debug for KisDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "KisDecimal({self})")
    }
}

impl serde::Serialize for KisDecimal {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

/// A whole, non-negative count (`"1"`, `"0"`, `"1,200"`); `None` for blank,
/// negative, fractional-with-remainder or malformed.
pub fn parse_count(raw: &str) -> Option<u64> {
    let decimal = KisDecimal::parse(raw)?;
    u64::try_from(decimal.whole()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_parse_and_honest_none() {
        let avg = KisDecimal::parse("72600.0000").expect("avg");
        assert_eq!((avg.units(), avg.scale()), (726_000_000, 4));
        assert_eq!(avg.whole(), Some(72600));
        assert_eq!(avg.to_string(), "72600.0000");
        let rate = KisDecimal::parse("0.83000000").expect("rate");
        assert_eq!(rate.whole(), None);
        assert_eq!(rate.to_string(), "0.83000000");
        assert_eq!(
            KisDecimal::parse("-0.05").expect("neg").to_string(),
            "-0.05"
        );
        assert_eq!(
            KisDecimal::parse("1,200").expect("comma").whole(),
            Some(1200)
        );
        for bad in [
            "", "   ", "-nan", "nan", "inf", "-", ".", "1.2.3", "12a", "1e5",
        ] {
            assert_eq!(KisDecimal::parse(bad), None, "{bad:?}");
        }
        assert_eq!(KisDecimal::parse("99999999999999999999"), None);
        assert_eq!(parse_count("3"), Some(3));
        assert_eq!(parse_count("-1"), None);
        assert_eq!(parse_count(""), None);
        assert_eq!(parse_count("1.5"), None);
    }

    #[test]
    fn exact_rescaling_never_rounds() {
        let usd = KisDecimal::parse("1234.5600").expect("usd");
        assert_eq!(usd.units_at(4), Some(12_345_600));
        assert_eq!(usd.units_at(2), Some(123_456));
        assert_eq!(usd.units_at(1), None);
        assert_eq!(
            KisDecimal::parse("1234.56000001").expect("x").units_at(4),
            None
        );
        assert_eq!(
            KisDecimal::parse("145").expect("x").units_at(4),
            Some(1_450_000)
        );
        let built = KisDecimal::from_units(1_452_500, 4).expect("built");
        assert_eq!(built.to_string(), "145.2500");
        assert_eq!(KisDecimal::from_units(1, 19), None);
    }
}
