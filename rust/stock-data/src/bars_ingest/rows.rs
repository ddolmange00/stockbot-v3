//! Exact decimals → a `bars` row's integer ticks and its `price_scale`.
//!
//! Prices are integer ticks plus the row's own `price_scale` — the smallest number of decimal
//! places that represents open/high/low/close (and a decimal turnover) exactly. No float is on
//! this path: the rounding a float introduces could not be traced back to the source.

use super::IngestError;
use super::decimal::Dec;

/// The turnover a builder is handed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnoverIn {
    /// Unknown.
    None,
    /// Already an integer at the row's scale (KRX won, scale 0) — it does not take part in the
    /// scale.
    Ticks(i128),
    /// A decimal amount (US dollars): it takes part in the scale and is written at it.
    Decimal(Dec),
}

/// The numeric columns of a built row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ticks {
    /// `open`, `high`, `low`, `close` ticks.
    pub prices: [i128; 4],
    /// `price_scale`.
    pub price_scale: i32,
    /// `turnover` at `price_scale`.
    pub turnover: Option<i128>,
}

/// The smallest scale that writes every value as an integer (`price_scale_of`).
///
/// # Errors
///
/// A value that is not finite (`가격이 유한수가 아니다: <value>`), at the first one in order.
pub fn price_scale_of(values: &[Dec]) -> Result<i32, IngestError> {
    let mut scale = 0i32;
    for value in values {
        let Some(exponent) = value.exponent() else {
            return Err(IngestError::Normalize(format!(
                "가격이 유한수가 아니다: {}",
                value.to_py_string()
            )));
        };
        scale = scale.max(if exponent < 0 { -exponent } else { 0 });
    }
    Ok(scale)
}

/// `value` as integer ticks at `scale` (`raw_at_scale`; the scale is never short here, it comes
/// from [`price_scale_of`] over the same values).
///
/// # Errors
///
/// A non-finite value, a scale that leaves a fraction, or ticks past 38 digits.
pub fn raw_at_scale(value: &Dec, scale: i32, what: &str) -> Result<i128, IngestError> {
    let Dec::Finite {
        negative,
        coefficient,
        exponent,
    } = *value
    else {
        return Err(IngestError::Normalize(format!(
            "가격이 유한수가 아니다: {}",
            value.to_py_string()
        )));
    };
    let shift = i64::from(exponent) + i64::from(scale);
    let magnitude = if shift >= 0 {
        u32::try_from(shift)
            .ok()
            .and_then(|s| 10u128.checked_pow(s))
            .and_then(|p| coefficient.checked_mul(p))
    } else {
        let divisor = u32::try_from(-shift)
            .ok()
            .and_then(|s| 10u128.checked_pow(s));
        match divisor {
            Some(d) if coefficient % d == 0 => Some(coefficient / d),
            _ if coefficient == 0 => Some(0),
            _ => {
                return Err(IngestError::Normalize(format!(
                    "{what} 가 scale {scale} 에서 정수가 아니다: {}",
                    value.to_py_string()
                )));
            }
        }
    };
    let magnitude = magnitude
        .and_then(|m| i128::try_from(m).ok())
        .ok_or_else(|| {
            IngestError::Normalize(format!(
                "{what} 가 정수 틱 범위를 넘는다: {}",
                value.to_py_string()
            ))
        })?;
    Ok(if negative { -magnitude } else { magnitude })
}

/// `bars_row`'s numbers: the scale of open/high/low/close (+ a decimal turnover) and the ticks.
///
/// # Errors
///
/// As [`price_scale_of`] / [`raw_at_scale`].
pub fn bar_ticks(
    instrument_id: &str,
    prices: &[Dec; 4],
    turnover: &TurnoverIn,
) -> Result<Ticks, IngestError> {
    let mut scaled: Vec<Dec> = prices.to_vec();
    if let TurnoverIn::Decimal(t) = turnover {
        scaled.push(*t);
    }
    let scale = price_scale_of(&scaled)?;
    let turnover = match turnover {
        TurnoverIn::None => None,
        TurnoverIn::Ticks(t) => Some(*t),
        TurnoverIn::Decimal(t) => Some(raw_at_scale(
            t,
            scale,
            &format!("{instrument_id} turnover"),
        )?),
    };
    let names = ["open", "high", "low", "close"];
    let mut ticks = [0i128; 4];
    for (slot, (value, name)) in ticks.iter_mut().zip(prices.iter().zip(names)) {
        *slot = raw_at_scale(value, scale, &format!("{instrument_id} {name}"))?;
    }
    Ok(Ticks {
        prices: ticks,
        price_scale: scale,
        turnover,
    })
}
