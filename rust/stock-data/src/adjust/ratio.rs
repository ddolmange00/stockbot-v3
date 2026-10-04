//! Exact positive rationals for price factors.
//!
//! A factor is `num / den` with both terms positive and reduced, so `3/2` and
//! `6/4` are the same value and compare equal. Products of several factors grow
//! their terms; a term past [`TERM_LIMIT`] is brought back under it by one
//! deterministic half-even rescale (relative error below `1e-9`: both terms
//! stay at least [`MIN_RESCALED_TERM`]), never by an `f64` round trip.
//!
//! A value the rescale cannot keep — one whose smaller term would fall under
//! [`MIN_RESCALED_TERM`], i.e. a factor past about `10^9` or under `10^-9`
//! whose terms do not reduce — is [`KernelError::FactorOutOfRange`], never a
//! term clamped to one (before 2026-10-04 a term rounded to zero became 1: a
//! change of the value by orders of magnitude, silently).
//! So is a price or a volume a factor would carry past `i64` ([`Ratio::apply`]).
//! The view cuts a series where its chain stops being representable
//! (`super::view`).

use serde::{Deserialize, Serialize};

use crate::error::KernelError;

/// Largest term kept exactly. Share counts are ~1e10 at most, so one or two
/// factors stay exact and only long chains are rescaled.
pub const TERM_LIMIT: i128 = 1_000_000_000_000_000_000;

/// Smallest term a rescale may leave: each term's half-even rounding moves
/// it by at most ½, so both terms `≥ 10^9` keep the value within `10^-9`
/// relative. A rescale that would leave less is out of range, not rounded.
pub const MIN_RESCALED_TERM: i128 = 1_000_000_000;

/// A positive rational in lowest terms.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Ratio {
    num: i128,
    den: i128,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.abs()
}

/// `n / d` rounded half to even, for `n >= 0` and `d > 0`.
pub(crate) fn div_half_even(n: i128, d: i128) -> i128 {
    let q = n / d;
    let r = n % d;
    let twice = r * 2;
    if twice > d || (twice == d && q % 2 == 1) {
        q + 1
    } else {
        q
    }
}

impl Ratio {
    /// One.
    pub const ONE: Ratio = Ratio { num: 1, den: 1 };

    /// `num / den`, both strictly positive, reduced.
    pub fn new(num: i128, den: i128) -> Result<Ratio, KernelError> {
        if num <= 0 || den <= 0 {
            return Err(KernelError::InvalidParameter {
                name: "ratio",
                reason: format!("{num}/{den} is not a positive rational"),
            });
        }
        let g = gcd(num, den);
        Ratio {
            num: num / g,
            den: den / g,
        }
        .bounded()
    }

    /// Numerator (reduced).
    pub const fn num(self) -> i128 {
        self.num
    }

    /// Denominator (reduced).
    pub const fn den(self) -> i128 {
        self.den
    }

    /// `1 / self`.
    pub const fn recip(self) -> Ratio {
        Ratio {
            num: self.den,
            den: self.num,
        }
    }

    /// Whether this is exactly one.
    pub const fn is_one(self) -> bool {
        self.num == 1 && self.den == 1
    }

    /// `self × other`, cross-reduced first so equal factors cancel exactly.
    pub fn checked_mul(self, other: Ratio) -> Result<Ratio, KernelError> {
        let g1 = gcd(self.num, other.den);
        let g2 = gcd(other.num, self.den);
        let num = (self.num / g1)
            .checked_mul(other.num / g2)
            .ok_or(KernelError::Overflow)?;
        let den = (self.den / g2)
            .checked_mul(other.den / g1)
            .ok_or(KernelError::Overflow)?;
        Ratio::new(num, den)
    }

    /// `self / other`.
    pub fn checked_div(self, other: Ratio) -> Result<Ratio, KernelError> {
        self.checked_mul(other.recip())
    }

    /// The value as `f64` — for statistics and messages only.
    pub fn to_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// `|self / other − 1|` in parts per million, rounded up — exact.
    ///
    /// Both cross products stay under `TERM_LIMIT²` (`10^36`, inside `i128`);
    /// `diff × 10^6` may not, so the fraction `diff / base` is expanded one
    /// decimal digit at a time (each step `< 10 × base`, inside `u128`). Only a
    /// difference of more than `~3·10^32` times `other` has no `u128` answer.
    pub fn rel_diff_ppm(self, other: Ratio) -> Result<u128, KernelError> {
        let left = self
            .num
            .checked_mul(other.den)
            .ok_or(KernelError::Overflow)?;
        let right = other
            .num
            .checked_mul(self.den)
            .ok_or(KernelError::Overflow)?;
        let diff = (left - right).unsigned_abs();
        let base = right.unsigned_abs();
        let mut ppm = (diff / base)
            .checked_mul(1_000_000)
            .ok_or(KernelError::Overflow)?;
        let mut rest = diff % base;
        let mut unit: u128 = 1_000_000;
        while unit > 1 {
            unit /= 10;
            rest *= 10;
            ppm += (rest / base) * unit;
            rest %= base;
        }
        if rest > 0 {
            ppm += 1;
        }
        Ok(ppm)
    }

    /// `raw` (ticks at `from_scale`) × self, expressed at `to_scale`, rounded
    /// half to even. `to_scale >= from_scale`; `raw >= 0`.
    pub fn apply(self, raw: i64, from_scale: u8, to_scale: u8) -> Result<i64, KernelError> {
        if to_scale < from_scale {
            return Err(KernelError::InvalidParameter {
                name: "to_scale",
                reason: format!("cannot express scale {from_scale} at the coarser {to_scale}"),
            });
        }
        if raw < 0 {
            return Err(KernelError::InvalidParameter {
                name: "raw",
                reason: format!("negative value {raw} has no price factor"),
            });
        }
        let out_of_range = || {
            KernelError::FactorOutOfRange(format!(
                "{raw} at scale {from_scale} × {self} does not fit i64 at scale {to_scale}"
            ))
        };
        let lift = 10i128
            .checked_pow(u32::from(to_scale - from_scale))
            .ok_or_else(out_of_range)?;
        let n = i128::from(raw)
            .checked_mul(lift)
            .and_then(|v| v.checked_mul(self.num))
            .ok_or_else(out_of_range)?;
        i64::try_from(div_half_even(n, self.den)).map_err(|_| out_of_range())
    }

    /// Keeps both terms under [`TERM_LIMIT`] by one shared half-even rescale;
    /// a term the rescale would round to zero is out of range (module doc).
    fn bounded(self) -> Result<Ratio, KernelError> {
        let top = self.num.max(self.den);
        if top <= TERM_LIMIT {
            return Ok(self);
        }
        let k = top / TERM_LIMIT + 1;
        let num = div_half_even(self.num, k);
        let den = div_half_even(self.den, k);
        if num.min(den) < MIN_RESCALED_TERM {
            return Err(KernelError::FactorOutOfRange(format!(
                "{}/{}: one term past {TERM_LIMIT}, the other too small to keep its value \
                 when rescaled",
                self.num, self.den
            )));
        }
        let g = gcd(num, den);
        Ok(Ratio {
            num: num / g,
            den: den / g,
        })
    }
}

impl std::fmt::Display for Ratio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.num, self.den)
    }
}
