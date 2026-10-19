//! Exchange tick grids — KRX 호가가격단위 (KR) and SEC Rule 612 (US).
//!
//! Port of `stockbot/markets/kr/kr_tick.py` and `stockbot/markets/us/us_tick.py`
//! with the meaning unchanged. The Python originals carry the source research in
//! their module docstrings (KRX 2023-01-25 개편 table; 17 CFR 242.612 two-band
//! grid, the 2024-09 $0.005 amendment deferred to 2027-11); this module carries
//! the arithmetic.
//!
//! Differences from Python, all of them a refusal replacing a silent value:
//!
//! * prices are integer ticks ([`Price`] = `stock_domain::numeric::Fixed`), never
//!   `f64`, so the `Decimal(str(price))` dance the US port needs has no analogue
//!   here — the grid is exact by construction;
//! * a price whose scale cannot represent its own tick (a US price at scale 0
//!   sitting on a `$0.01` grid) is [`KernelError::InvalidParameter`], because
//!   rounding it would have to invent a digit;
//! * [`is_tick_aligned`] returns `Err` for `price <= 0` where Python returns
//!   `False`. On the order path a non-positive price is malformed input, and a
//!   plain `false` reads as "just round it", which is the wrong repair.
//!
//! Band selection follows the **input** price in both ports: `$0.9999` rounded
//! up reaches `$1.0000` (a valid point on both grids) and never jumps onto the
//! `$0.01` grid above the boundary. Every KR boundary is a common multiple of the
//! two adjacent ticks (20,000 = lcm-compatible with 10 and 50, 200,000 with 100
//! and 500, 500,000 with 500 and 1,000), so rounding across a boundary always
//! lands on a valid quote.

use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, RoundMode};

use crate::error::KernelError;

/// KRX common-stock tick bands: `(upper_exclusive_won, tick_won)`, lower-inclusive.
///
/// `None` is the open-ended top band (>= 500,000 KRW). This table is the only
/// place the band numbers appear; nothing below re-states a threshold.
const KR_STOCK_TICK_BANDS: [(Option<i64>, i64); 7] = [
    (Some(2_000), 1),
    (Some(5_000), 5),
    (Some(20_000), 10),
    (Some(50_000), 50),
    (Some(200_000), 100),
    (Some(500_000), 500),
    (None, 1_000),
];

/// SEC Rule 612 bands: `(upper_exclusive_dollars, tick_decimals)`, lower-inclusive.
///
/// `tick_decimals` is the decimal exponent of the tick: 4 is `$0.0001`, 2 is
/// `$0.01`. `None` is the open-ended band at and above `$1.00`.
const US_TICK_BANDS: [(Option<i64>, u8); 2] = [(Some(1), 4), (None, 2)];

/// Scale the US bands are compared at: `$0.0001`, the finer of the two grids.
const US_BAND_SCALE: u8 = 4;

/// Tick size that applies to `price` on `market`, expressed **at the scale of
/// `price`** so it can be fed straight to [`Fixed::round_to_tick`].
///
/// KR 71,500 at scale 0 yields raw `100` (100 KRW); the same price at scale 2
/// yields raw `10_000`. US $150.03 at scale 4 yields raw `100` (`$0.01`).
///
/// # Errors
///
/// * [`KernelError::InvalidParameter`] when `price <= 0`, or when the US band
///   for `price` needs more decimals than `price.scale()` has;
/// * [`KernelError::Overflow`] / [`KernelError::Domain`] when re-expressing the
///   price or the tick at the comparison scale leaves `i64`.
pub fn tick_size(market: MarketId, price: Price) -> Result<Fixed, KernelError> {
    require_positive(price)?;
    match market {
        MarketId::Kr => kr_tick_size(price),
        MarketId::Us => us_tick_size(price),
    }
}

/// Snaps `price` onto the tick grid of `market`.
///
/// `RoundMode::Down` is the conservative buy-limit direction (floor),
/// `RoundMode::Up` the sell-limit/take-profit direction (ceiling), and
/// `RoundMode::Nearest` breaks an exact half away from zero — which, for the
/// positive prices this function accepts, is Python's `floor(q + 0.5)` /
/// `ROUND_HALF_UP`.
///
/// # Errors
///
/// Everything [`tick_size`] refuses, plus [`KernelError::Domain`] if the rounded
/// value leaves `i64`.
pub fn round_to_market_tick(
    market: MarketId,
    price: Price,
    mode: RoundMode,
) -> Result<Price, KernelError> {
    let tick = tick_size(market, price)?;
    Ok(price.round_to_tick(tick.raw(), mode)?)
}

/// Whether `price` already sits on the tick grid of `market`.
///
/// A KR price carrying sub-KRW digits (scale 2 raw `7_150_050`) is not aligned:
/// the smallest KR tick is 1 KRW, so any fractional remainder fails the modulo —
/// the same verdict Python reaches through its `price != int(price)` check.
///
/// # Errors
///
/// Everything [`tick_size`] refuses. Note this includes `price <= 0`, where
/// Python returns `False`; see the module docs.
pub fn is_tick_aligned(market: MarketId, price: Price) -> Result<bool, KernelError> {
    let tick = tick_size(market, price)?;
    Ok(price.raw() % tick.raw() == 0)
}

/// The KR bands are stated in whole KRW (band scale 0), so both the comparison
/// and the tick are expressed at the price's own scale — no rescale of the price
/// is needed, and none is done.
fn kr_tick_size(price: Price) -> Result<Fixed, KernelError> {
    let factor = pow10(price.scale())?;

    for (upper_won, tick_won) in KR_STOCK_TICK_BANDS {
        if !below_band_upper(price.raw(), upper_won, factor) {
            continue;
        }
        let raw = tick_won.checked_mul(factor).ok_or(KernelError::Overflow)?;
        return Ok(Fixed::new(raw, price.scale())?);
    }
    // Unreachable: the last band is open-ended. Mirrors the defensive fall-through
    // of `kr_tick_size` in Python, but refuses instead of guessing a tick.
    Err(KernelError::InvalidParameter {
        name: "price",
        reason: "no KR tick band matched".to_string(),
    })
}

fn us_tick_size(price: Price) -> Result<Fixed, KernelError> {
    let cmp_scale = price.scale().max(US_BAND_SCALE);
    let cmp = price.normalize_to(cmp_scale)?;
    let band_factor = pow10(cmp_scale)?;

    for (upper_dollars, tick_decimals) in US_TICK_BANDS {
        if !below_band_upper(cmp.raw(), upper_dollars, band_factor) {
            continue;
        }
        let Some(headroom) = price.scale().checked_sub(tick_decimals) else {
            return Err(KernelError::InvalidParameter {
                name: "price",
                reason: format!(
                    "scale {} cannot represent the 1e-{} US tick grid",
                    price.scale(),
                    tick_decimals
                ),
            });
        };
        return Ok(Fixed::new(pow10(headroom)?, price.scale())?);
    }
    // Unreachable: the last band is open-ended (see `kr_tick_size`).
    Err(KernelError::InvalidParameter {
        name: "price",
        reason: "no US tick band matched".to_string(),
    })
}

/// One band of a market's tick grid as a table states it: every price at or above `from` (up to
/// the next band's `from`) steps by `step` ([`tick_bands`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickBand {
    /// The band's lower bound, inclusive.
    pub from: Price,
    /// Its tick.
    pub step: Fixed,
}

/// The tick grid of `market` as a table, lowest band first, at the market's price scale
/// ([`MarketId::price_scale`]): the KRX 호가가격단위 (NXT quotes on the same grid) from 0, the SEC
/// Rule 612 two bands ($0.0001 under $1, $0.01 at and above it) — the same two tables
/// [`tick_size`] reads, restated by none (owner ticket design 2026-10-19: the desk's price
/// steppers read it from the order preview).
///
/// # Errors
///
/// [`KernelError::Overflow`] / [`KernelError::Domain`] when a bound leaves `i64` at the scale.
pub fn tick_bands(market: MarketId) -> Result<Vec<TickBand>, KernelError> {
    let scale = market.price_scale();
    let factor = pow10(scale)?;
    let at = |raw: i64| -> Result<Fixed, KernelError> { Ok(Fixed::new(raw, scale)?) };
    let mut out = Vec::new();
    match market {
        MarketId::Kr => {
            let mut from = 0_i64;
            for (upper_won, tick_won) in KR_STOCK_TICK_BANDS {
                out.push(TickBand {
                    from: at(from.checked_mul(factor).ok_or(KernelError::Overflow)?)?,
                    step: at(tick_won.checked_mul(factor).ok_or(KernelError::Overflow)?)?,
                });
                if let Some(upper) = upper_won {
                    from = upper;
                }
            }
        }
        MarketId::Us => {
            let mut from = 0_i64;
            for (upper_dollars, tick_decimals) in US_TICK_BANDS {
                let headroom = scale.checked_sub(tick_decimals).ok_or_else(|| {
                    KernelError::InvalidParameter {
                        name: "scale",
                        reason: format!(
                            "scale {scale} cannot represent the 1e-{tick_decimals} US tick grid"
                        ),
                    }
                })?;
                out.push(TickBand {
                    from: at(from.checked_mul(factor).ok_or(KernelError::Overflow)?)?,
                    step: at(pow10(headroom)?)?,
                });
                if let Some(upper) = upper_dollars {
                    from = upper;
                }
            }
        }
    }
    Ok(out)
}

/// Whether `price_raw` (already at the comparison scale) is below a band's
/// exclusive upper bound.
///
/// `None` is the open-ended top band. A bound that leaves `i64` once re-expressed
/// at the comparison scale is above every price that fits in `i64`, so the band
/// matches — no bound is ever silently clamped.
fn below_band_upper(price_raw: i64, upper_units: Option<i64>, factor: i64) -> bool {
    match upper_units {
        None => true,
        Some(upper) => match upper.checked_mul(factor) {
            None => true,
            Some(upper_raw) => price_raw < upper_raw,
        },
    }
}

fn require_positive(price: Price) -> Result<(), KernelError> {
    if price.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "price",
            reason: format!(
                "must be > 0, got raw {} at scale {}",
                price.raw(),
                price.scale()
            ),
        });
    }
    Ok(())
}

/// `10^exp`, refusing rather than wrapping when it leaves `i64`.
fn pow10(exp: u8) -> Result<i64, KernelError> {
    10_i64
        .checked_pow(u32::from(exp))
        .ok_or(KernelError::Overflow)
}
