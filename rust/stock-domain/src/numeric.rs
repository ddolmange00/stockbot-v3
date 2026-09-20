//! Numeric semantics (`ARCHITECTURE.md` §2-b, `STRATEGY.md` §3-5 `numeric_semantics`).
//!
//! Price, quantity and money are **integer ticks** in [`Fixed`]; only
//! probabilities and statistics may be `f64`, and those go through [`Prob`] so a
//! NaN can never reach a decision.

use crate::error::DomainError;

/// Largest legal decimal scale, matching `numeric_semantics.max_scale` in
/// `strategies/schema/semantic_abi.v1.json` (exposed to Python as
/// `stockcore.max_scale()`). The authoring schema carries no money object
/// (IN-0012 P0-3), so the bound is not in `strategy_package.v1.json`.
///
/// 18 is the point where `10^scale` still fits in `i64`, so every value in
/// contract can be rescaled to any other in-contract scale without a wider type.
pub const MAX_SCALE: u8 = 18;

/// Fixed-point value: the real value is `raw / 10^scale`, with `scale <= MAX_SCALE`.
///
/// Fields are private and serde routes through [`Fixed::new`]: a scale outside
/// the contract cannot arrive from a struct literal, a JSON document or the wire.
///
/// Equality and hashing compare `(raw, scale)` literally, so two representations
/// of the same real number at different scales are **not** equal. Use
/// [`Fixed::normalize_to`] before comparing values from different sources.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "FixedWire")]
pub struct Fixed {
    raw: i64,
    scale: u8,
}

/// Untrusted on-the-wire shape of [`Fixed`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct FixedWire {
    raw: i64,
    scale: u8,
}

impl TryFrom<FixedWire> for Fixed {
    type Error = DomainError;

    fn try_from(wire: FixedWire) -> Result<Self, Self::Error> {
        Fixed::new(wire.raw, wire.scale)
    }
}

/// Price in integer ticks.
pub type Price = Fixed;
/// Quantity in integer units (shares/contracts, scaled if fractional).
pub type Qty = Fixed;
/// Money amount in integer minor units.
pub type Money = Fixed;

code_enum! {
    /// Tick rounding direction.
    ///
    /// `Down`/`Up` are floor/ceiling on the number line (not truncation toward
    /// zero), so a short-side price never drifts the wrong way for negatives.
    pub enum RoundMode {
        /// Toward negative infinity.
        Down => "DOWN",
        /// Toward positive infinity.
        Up => "UP",
        /// Nearest grid point; an exact half goes away from zero.
        Nearest => "NEAREST",
    }
}

impl Fixed {
    /// Builds a value, rejecting a scale outside `0..=MAX_SCALE`.
    pub const fn new(raw: i64, scale: u8) -> Result<Fixed, DomainError> {
        if scale > MAX_SCALE {
            return Err(DomainError::InvalidScale);
        }
        Ok(Fixed { raw, scale })
    }

    /// Value in units of `10^-scale`.
    pub const fn raw(self) -> i64 {
        self.raw
    }

    /// Decimal exponent.
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// Re-expresses the same real number at `scale`.
    ///
    /// Normalizing is a **runtime** responsibility, not the compiler's: a
    /// package declares whatever scale its source used, and only the runtime
    /// knows which scale a given comparison or ledger entry needs. Rescaling
    /// down is refused with [`DomainError::LossyRescale`] when it would drop
    /// digits — silently truncating a price is how a stop ends up on the wrong
    /// side of the tick grid.
    pub fn normalize_to(self, scale: u8) -> Result<Fixed, DomainError> {
        if scale > MAX_SCALE {
            return Err(DomainError::InvalidScale);
        }
        if scale == self.scale {
            return Ok(self);
        }
        if scale > self.scale {
            let factor = pow10(scale - self.scale)?;
            let raw = self
                .raw
                .checked_mul(factor)
                .ok_or(DomainError::NumericOverflow)?;
            return Ok(Fixed { raw, scale });
        }
        let factor = pow10(self.scale - scale)?;
        if self.raw % factor != 0 {
            return Err(DomainError::LossyRescale);
        }
        Ok(Fixed {
            raw: self.raw / factor,
            scale,
        })
    }

    /// Snaps `self` onto the exchange tick grid of `tick_raw` (same `scale`).
    ///
    /// `tick_raw <= 0` is [`DomainError::InvalidTick`] — there is no grid to snap
    /// to, and silently returning the input would let an unaligned order through.
    ///
    /// Only the bound the mode needs is computed. Deriving the ceiling from the
    /// floor would make `Down` fail at `i64::MAX` for an overflow that the
    /// caller never asked for.
    pub fn round_to_tick(self, tick_raw: i64, mode: RoundMode) -> Result<Fixed, DomainError> {
        if tick_raw <= 0 {
            return Err(DomainError::InvalidTick);
        }
        let remainder = self.raw.rem_euclid(tick_raw);
        if remainder == 0 {
            return Ok(self);
        }

        let round_up = match mode {
            RoundMode::Down => false,
            RoundMode::Up => true,
            RoundMode::Nearest => {
                let doubled = i128::from(remainder) * 2;
                let tick = i128::from(tick_raw);
                // An exact half goes away from zero.
                doubled > tick || (doubled == tick && self.raw >= 0)
            }
        };

        let raw = if round_up {
            // `tick_raw - remainder` is in 1..=tick_raw, so it never overflows.
            self.raw.checked_add(tick_raw - remainder)
        } else {
            self.raw.checked_sub(remainder)
        }
        .ok_or(DomainError::NumericOverflow)?;

        Ok(Fixed {
            raw,
            scale: self.scale,
        })
    }
}

/// `10^exp` for `exp <= MAX_SCALE`; always fits in `i64`.
fn pow10(exp: u8) -> Result<i64, DomainError> {
    10_i64
        .checked_pow(u32::from(exp))
        .ok_or(DomainError::NumericOverflow)
}

impl TryFrom<crate::ipc::Fixed> for Fixed {
    type Error = DomainError;

    /// Wire -> domain. An omitted field is an error, not a zero, and a scale
    /// outside the contract is an error, not a truncation.
    fn try_from(wire: crate::ipc::Fixed) -> Result<Self, Self::Error> {
        let raw = wire
            .raw
            .ok_or_else(|| DomainError::MissingField("stock.ipc.v1.Fixed.raw".to_string()))?;
        let scale = wire
            .scale
            .ok_or_else(|| DomainError::MissingField("stock.ipc.v1.Fixed.scale".to_string()))?;
        let scale = u8::try_from(scale).map_err(|_| DomainError::InvalidScale)?;
        Fixed::new(raw, scale)
    }
}

/// A probability in `[0.0, 1.0]`.
///
/// Construction is the only way in, so NaN/inf can never be stored. Serde also
/// validates on the way in via `try_from`.
#[derive(Copy, Clone, Debug, PartialEq, PartialOrd, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Prob(f64);

impl Prob {
    /// Rejects NaN, infinities and anything outside `[0.0, 1.0]`.
    pub fn new(value: f64) -> Result<Prob, DomainError> {
        if !value.is_finite() || !(0.0..=1.0).contains(&value) {
            return Err(DomainError::InvalidProb);
        }
        Ok(Prob(value))
    }

    /// The validated inner value.
    pub const fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Prob {
    type Error = DomainError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Prob::new(value)
    }
}

impl From<Prob> for f64 {
    fn from(prob: Prob) -> f64 {
        prob.0
    }
}
