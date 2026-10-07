//! Daily indicator kernels — the Rust port of
//! `stockbot/market_data/indicators/daily_indicators.py`.
//!
//! The Python "honest-None" contract is carried over unchanged: insufficient
//! data is `Ok(None)`, never `0` and never a fabricated value. What Python had to
//! check at runtime (`math.isfinite` on every price) is here a *type* guarantee —
//! [`Bar`] holds integer-tick prices, so a NaN/inf price cannot exist; the
//! matching refusals become [`KernelError`] (mixed scale, integer overflow).
//!
//! Float discipline (`plan/impl/IMP-CODE-RULES.md` §3): the true range is exact
//! integer-tick arithmetic, while the Wilder average is a *statistic* and so is
//! `f64`. [`AtrValue`] keeps the two apart — the statistic never turns back into a
//! price except through [`AtrValue::to_price_delta`], which demands an explicit
//! rounding mode.

use stock_domain::numeric::{Fixed, MAX_SCALE, Price, RoundMode};

use crate::bar::{Bar, check_series, scale_factor, to_f64};
use crate::error::KernelError;

/// `i64::MIN` as an exact `f64` (`-2^63`); an `f64` at or below this cannot be
/// converted to `i64` without saturating.
const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
/// `2^63` as an exact `f64`. `i64::MAX` is not representable, so the upper bound
/// is exclusive against this value.
const I64_BOUND_F64: f64 = 9_223_372_036_854_775_808.0;

/// Wilder ATR as a statistic, tagged with the price scale it was measured on.
///
/// The value is intentionally *not* a [`Price`]: an ATR is a smoothed average, it
/// has no place on the tick grid until a caller says how it should be rounded.
/// Keeping the scale next to the statistic is what makes that later conversion
/// ([`AtrValue::to_price_delta`]) possible without re-deriving it from bars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AtrValue {
    stat: f64,
    price_scale: u8,
}

impl AtrValue {
    /// Builds an ATR statistic, rejecting a non-finite or non-positive value and
    /// an out-of-contract scale.
    ///
    /// Non-positive is refused for the same reason the Python original returns
    /// `None` on it: a zero ATR cannot place a stop, and letting it through would
    /// turn into a hidden divide-by-zero at sizing time.
    pub fn new(stat: f64, price_scale: u8) -> Result<AtrValue, KernelError> {
        if !stat.is_finite() {
            return Err(KernelError::NonFinite("atr"));
        }
        if stat <= 0.0 {
            return Err(KernelError::InvalidParameter {
                name: "stat",
                reason: format!("atr must be positive, got {stat}"),
            });
        }
        if price_scale > MAX_SCALE {
            return Err(KernelError::InvalidParameter {
                name: "price_scale",
                reason: format!("scale {price_scale} exceeds MAX_SCALE {MAX_SCALE}"),
            });
        }
        Ok(AtrValue { stat, price_scale })
    }

    /// The smoothed average true range, in price units (not ticks).
    pub const fn stat(&self) -> f64 {
        self.stat
    }

    /// Scale of the bars this ATR was measured on.
    pub const fn price_scale(&self) -> u8 {
        self.price_scale
    }

    /// Converts the statistic into an integer-tick price *delta*.
    ///
    /// This is the only `f64 -> Fixed` path in the crate and it is deliberately
    /// explicit: the caller states the rounding direction, because widening or
    /// narrowing a stop distance by one tick is a risk decision, not a formatting
    /// detail. `RoundMode::Nearest` breaks an exact half away from zero, matching
    /// [`Fixed::round_to_tick`].
    pub fn to_price_delta(&self, mode: RoundMode) -> Result<Fixed, KernelError> {
        let scaled = self.stat * scale_factor(self.price_scale);
        if !scaled.is_finite() {
            return Err(KernelError::NonFinite("atr price delta"));
        }
        let rounded = match mode {
            RoundMode::Down => scaled.floor(),
            RoundMode::Up => scaled.ceil(),
            RoundMode::Nearest => scaled.round(),
        };
        if !(I64_MIN_F64..I64_BOUND_F64).contains(&rounded) {
            return Err(KernelError::Overflow);
        }
        Fixed::new(rounded as i64, self.price_scale).map_err(KernelError::from)
    }
}

/// True range of `bar` against `prev_close`: `max(H-L, |H-PC|, |L-PC|)`.
///
/// Exact integer-tick arithmetic — no rounding can enter here. `prev_close` must
/// share the bar's scale (comparing two grids is meaningless, so it is refused
/// rather than normalized behind the caller's back).
pub fn true_range(prev_close: Price, bar: &Bar) -> Result<Fixed, KernelError> {
    let scale = bar.price_scale();
    if prev_close.scale() != scale {
        return Err(KernelError::MixedScale {
            left: scale,
            right: prev_close.scale(),
        });
    }
    let (high, low, pc) = (bar.high().raw(), bar.low().raw(), prev_close.raw());
    let hl = high.checked_sub(low).ok_or(KernelError::Overflow)?;
    let hpc = high
        .checked_sub(pc)
        .ok_or(KernelError::Overflow)?
        .checked_abs()
        .ok_or(KernelError::Overflow)?;
    let lpc = low
        .checked_sub(pc)
        .ok_or(KernelError::Overflow)?
        .checked_abs()
        .ok_or(KernelError::Overflow)?;
    Fixed::new(hl.max(hpc).max(lpc), scale).map_err(KernelError::from)
}

/// Wilder ATR over chronological `bars` (oldest first).
///
/// `Ok(None)` when there are fewer than `period + 1` bars (the first bar only
/// supplies a prior close, so `period` true ranges need `period + 1` bars), or
/// when the smoothed result is non-positive — both are the Python original's
/// `None`, i.e. `MISSING_WARMUP` / "no fabricated ATR" at the caller, not `0`.
///
/// Operation order matches the Python line for line: exact integer true ranges,
/// each converted once to `f64`; an SMA seed over the first `period` of them
/// summed left to right; then the recursive Wilder RMA
/// `(atr * (period - 1) + tr) / period`.
pub fn wilder_atr(bars: &[Bar], period: usize) -> Result<Option<AtrValue>, KernelError> {
    if period == 0 {
        return Err(KernelError::InvalidWindow);
    }
    check_series(bars)?;
    if bars.len() < period + 1 {
        return Ok(None);
    }

    let mut true_ranges: Vec<f64> = Vec::with_capacity(bars.len() - 1);
    for (prev, cur) in bars.iter().zip(bars.iter().skip(1)) {
        true_ranges.push(to_f64(true_range(prev.close(), cur)?));
    }

    let divisor = period as f64;
    let mut atr = true_ranges[..period].iter().sum::<f64>() / divisor;
    for tr in &true_ranges[period..] {
        atr = (atr * (divisor - 1.0) + tr) / divisor;
    }

    if !atr.is_finite() || atr <= 0.0 {
        return Ok(None);
    }
    let price_scale = bars[0].price_scale();
    Ok(Some(AtrValue::new(atr, price_scale)?))
}

/// Every prefix ATR of `bars` in one forward pass:
/// `out[i] == wilder_atr(&bars[..=i], period)`, and `out.len() == bars.len()`.
///
/// This exists because a per-bar consumer ([`crate::structure::swings::detect_swings`])
/// otherwise re-runs [`wilder_atr`] on a growing prefix at every bar — quadratic
/// work and one `Vec<f64>` per bar.
///
/// **The values are bit-identical to the per-prefix calls, not merely close.**
/// The Wilder RMA is a recurrence, so the from-scratch computation at prefix `i`
/// replays exactly the arithmetic that produced prefix `i - 1` and then applies
/// one more step. Carrying that state forward reproduces the same `f64`
/// operations in the same order: the same left-to-right seed sum over the same
/// `period` true ranges (a true range depends only on its own bar pair, never on
/// the prefix length), then the same `(atr * (period - 1) + tr) / period` per
/// step. The running state is the *unfiltered* recurrence value, because
/// [`wilder_atr`] filters only what it reports — a non-finite or non-positive ATR
/// is `Ok(None)` at that index but still feeds the next step, exactly as the
/// from-scratch call would recompute it.
///
/// One deliberate divergence, in refusals only: a bar pair whose true range
/// overflows makes this call `Err` for the whole series, where the per-prefix
/// call would still answer for prefixes that end before the offending pair. A
/// refusal is a refusal either way and the per-bar consumer reaches the same
/// `Err`; no value is substituted in either direction.
pub fn wilder_atr_prefixes(
    bars: &[Bar],
    period: usize,
) -> Result<Vec<Option<AtrValue>>, KernelError> {
    if period == 0 {
        return Err(KernelError::InvalidWindow);
    }
    check_series(bars)?;
    let mut out: Vec<Option<AtrValue>> = vec![None; bars.len()];
    if bars.len() < period + 1 {
        return Ok(out);
    }

    let mut true_ranges: Vec<f64> = Vec::with_capacity(bars.len() - 1);
    for (prev, cur) in bars.iter().zip(bars.iter().skip(1)) {
        true_ranges.push(to_f64(true_range(prev.close(), cur)?));
    }

    let divisor = period as f64;
    let price_scale = bars[0].price_scale();
    // `bars[..=period]` holds exactly `period` true ranges, so prefix `period` is
    // the SMA seed and every later prefix adds one RMA step.
    let mut atr = true_ranges[..period].iter().sum::<f64>() / divisor;
    out[period] = reportable_atr(atr, price_scale)?;
    for (step, tr) in true_ranges[period..].iter().enumerate() {
        atr = (atr * (divisor - 1.0) + tr) / divisor;
        out[period + 1 + step] = reportable_atr(atr, price_scale)?;
    }
    Ok(out)
}

/// The tail of [`wilder_atr`]: a non-finite or non-positive smoothed value is
/// `Ok(None)` (honest-None, never `0`), anything else becomes an [`AtrValue`].
///
/// Kept byte-for-byte in step with [`wilder_atr`]'s own tail; the golden
/// equivalence test pins every prefix of a 500-bar fixture against it.
fn reportable_atr(atr: f64, price_scale: u8) -> Result<Option<AtrValue>, KernelError> {
    if !atr.is_finite() || atr <= 0.0 {
        return Ok(None);
    }
    Ok(Some(AtrValue::new(atr, price_scale)?))
}

/// Mean of the trailing `window` bar volumes — the RVOL denominator baseline.
///
/// `Ok(None)` on fewer than `window` bars or on a non-positive mean (a zero
/// baseline is not a denominator). Volumes are integers and [`Bar`] already
/// refuses a negative one, so the summation is exact; only the final division is
/// floating point.
pub fn avg_volume(bars: &[Bar], window: usize) -> Result<Option<f64>, KernelError> {
    if window == 0 {
        return Err(KernelError::InvalidWindow);
    }
    check_series(bars)?;
    if bars.len() < window {
        return Ok(None);
    }
    let mut total: i64 = 0;
    for bar in &bars[bars.len() - window..] {
        total = total
            .checked_add(bar.volume())
            .ok_or(KernelError::Overflow)?;
    }
    let mean = total as f64 / window as f64;
    if !mean.is_finite() || mean <= 0.0 {
        return Ok(None);
    }
    Ok(Some(mean))
}

/// Wilder RSI over chronological `closes`, in `[0, 100]`.
///
/// `Ok(None)` on fewer than `period + 1` closes. A zero average loss is a real
/// bound, not a fabrication: an unbroken up-run is `100.0` and a flat run is
/// `50.0`, exactly as in the Python original.
pub fn wilder_rsi(closes: &[Price], period: usize) -> Result<Option<f64>, KernelError> {
    if period == 0 {
        return Err(KernelError::InvalidWindow);
    }
    let Some(scale) = single_scale(closes)? else {
        return Ok(None);
    };
    if closes.len() < period + 1 {
        return Ok(None);
    }

    let factor = scale_factor(scale);
    let mut gains: Vec<f64> = Vec::with_capacity(closes.len() - 1);
    let mut losses: Vec<f64> = Vec::with_capacity(closes.len() - 1);
    for (prev, cur) in closes.iter().zip(closes.iter().skip(1)) {
        let delta_raw = cur
            .raw()
            .checked_sub(prev.raw())
            .ok_or(KernelError::Overflow)?;
        let delta = delta_raw as f64 / factor;
        gains.push(delta.max(0.0));
        losses.push((-delta).max(0.0));
    }

    let divisor = period as f64;
    let mut avg_gain = gains[..period].iter().sum::<f64>() / divisor;
    let mut avg_loss = losses[..period].iter().sum::<f64>() / divisor;
    for (g, l) in gains[period..].iter().zip(losses[period..].iter()) {
        avg_gain = (avg_gain * (divisor - 1.0) + g) / divisor;
        avg_loss = (avg_loss * (divisor - 1.0) + l) / divisor;
    }

    if avg_loss <= 0.0 {
        return Ok(Some(if avg_gain > 0.0 { 100.0 } else { 50.0 }));
    }
    let rsi = 100.0 - 100.0 / (1.0 + avg_gain / avg_loss);
    Ok(if rsi.is_finite() { Some(rsi) } else { None })
}

/// [`wilder_rsi`] at every bar in one pass — `out[i]` is `wilder_rsi(&closes[..=i], period)`
/// (pinned by a test at every index), `None` before `period + 1` closes.
///
/// Same arithmetic in the same order as the single-value function (seed = mean of the first
/// `period` gains/losses, then Wilder smoothing), only kept running instead of restarted, so a
/// chart of thousands of bars costs O(n), not O(n²).
pub fn wilder_rsi_series(closes: &[Price], period: usize) -> Result<Vec<Option<f64>>, KernelError> {
    if period == 0 {
        return Err(KernelError::InvalidWindow);
    }
    let mut out = vec![None; closes.len()];
    let Some(scale) = single_scale(closes)? else {
        return Ok(out);
    };
    if closes.len() < period + 1 {
        return Ok(out);
    }
    let factor = scale_factor(scale);
    let mut gains: Vec<f64> = Vec::with_capacity(closes.len() - 1);
    let mut losses: Vec<f64> = Vec::with_capacity(closes.len() - 1);
    for (prev, cur) in closes.iter().zip(closes.iter().skip(1)) {
        let delta_raw = cur
            .raw()
            .checked_sub(prev.raw())
            .ok_or(KernelError::Overflow)?;
        let delta = delta_raw as f64 / factor;
        gains.push(delta.max(0.0));
        losses.push((-delta).max(0.0));
    }
    let divisor = period as f64;
    let mut avg_gain = gains[..period].iter().sum::<f64>() / divisor;
    let mut avg_loss = losses[..period].iter().sum::<f64>() / divisor;
    let value = |g: f64, l: f64| -> Option<f64> {
        if l <= 0.0 {
            return Some(if g > 0.0 { 100.0 } else { 50.0 });
        }
        let rsi = 100.0 - 100.0 / (1.0 + g / l);
        rsi.is_finite().then_some(rsi)
    };
    out[period] = value(avg_gain, avg_loss);
    for (k, (g, l)) in gains[period..]
        .iter()
        .zip(losses[period..].iter())
        .enumerate()
    {
        avg_gain = (avg_gain * (divisor - 1.0) + g) / divisor;
        avg_loss = (avg_loss * (divisor - 1.0) + l) / divisor;
        out[period + 1 + k] = value(avg_gain, avg_loss);
    }
    Ok(out)
}

/// Mean of the trailing `window` closes (the current SMA value).
///
/// `Ok(None)` on fewer than `window` closes or on a non-positive mean — a price
/// average must be a real positive price, same as the Python original.
pub fn sma(closes: &[Price], window: usize) -> Result<Option<f64>, KernelError> {
    if window == 0 {
        return Err(KernelError::InvalidWindow);
    }
    if single_scale(closes)?.is_none() || closes.len() < window {
        return Ok(None);
    }
    let mean = mean_of_tail(closes, window);
    if !mean.is_finite() || mean <= 0.0 {
        return Ok(None);
    }
    Ok(Some(mean))
}

/// Bollinger Bands over `closes`: `(lower, mid, upper)`.
///
/// `mid` is the `window`-period SMA and the bands sit `num_std` **population**
/// standard deviations away (n divisor, the classic definition). `Ok(None)` on
/// fewer than `window` closes or a non-finite result.
///
/// Unlike [`sma`], a non-positive `mid` is *not* refused here — the Python
/// original does not refuse it either, and the bands stay well defined.
pub fn bollinger_bands(
    closes: &[Price],
    window: usize,
    num_std: f64,
) -> Result<Option<(f64, f64, f64)>, KernelError> {
    if window == 0 {
        return Err(KernelError::InvalidWindow);
    }
    if !num_std.is_finite() || num_std < 0.0 {
        return Err(KernelError::InvalidParameter {
            name: "num_std",
            reason: format!("must be finite and non-negative, got {num_std}"),
        });
    }
    if single_scale(closes)?.is_none() || closes.len() < window {
        return Ok(None);
    }

    let mid = mean_of_tail(closes, window);
    let variance = closes[closes.len() - window..]
        .iter()
        .map(|c| {
            let d = to_f64(*c) - mid;
            d * d
        })
        .sum::<f64>()
        / window as f64;
    if !mid.is_finite() || !variance.is_finite() || variance < 0.0 {
        return Ok(None);
    }
    let std = variance.sqrt();
    let (lower, upper) = (mid - num_std * std, mid + num_std * std);
    if !(lower.is_finite() && mid.is_finite() && upper.is_finite()) {
        return Ok(None);
    }
    Ok(Some((lower, mid, upper)))
}

/// Exponential moving average of `closes` at every bar, `None` before the
/// average exists.
///
/// Seeded with the simple mean of the first `window` closes at bar
/// `window - 1`, then `ema = prev + 2 / (window + 1) * (close - prev)` — the
/// usual charting definition (TradingView `ta.ema`). Each point reads only the
/// closes up to its own bar. The series ends (`None` onward) at the first
/// non-finite or non-positive value, which a real price average cannot be.
pub fn ema_series(closes: &[Price], window: usize) -> Result<Vec<Option<f64>>, KernelError> {
    if window == 0 {
        return Err(KernelError::InvalidWindow);
    }
    let mut out = vec![None; closes.len()];
    if single_scale(closes)?.is_none() || closes.len() < window {
        return Ok(out);
    }
    let alpha = 2.0 / (window as f64 + 1.0);
    let mut ema = mean_of_tail(&closes[..window], window);
    for (i, slot) in out.iter_mut().enumerate().skip(window - 1) {
        if i >= window {
            ema += alpha * (to_f64(closes[i]) - ema);
        }
        if !ema.is_finite() || ema <= 0.0 {
            break;
        }
        *slot = Some(ema);
    }
    Ok(out)
}

/// [`ema_series`] over plain values that may be negative or missing — for a
/// series derived from prices (a MACD line's signal), not prices themselves.
///
/// Same definition as [`ema_series`]: seeded with the left-to-right mean of the
/// first `window` present values, then `ema = prev + 2 / (window + 1) * (v - prev)`.
/// Leading `None` (an input still warming up) is skipped; a `None` or
/// non-finite value after the start ends the series (`None` onward). On positive
/// inputs it equals [`ema_series`] (pinned by a test).
pub fn ema_series_values(
    values: &[Option<f64>],
    window: usize,
) -> Result<Vec<Option<f64>>, KernelError> {
    if window == 0 {
        return Err(KernelError::InvalidWindow);
    }
    let mut out = vec![None; values.len()];
    let Some(start) = values.iter().position(Option::is_some) else {
        return Ok(out);
    };
    if values.len() - start < window
        || values[start..start + window]
            .iter()
            .any(|v| !v.is_some_and(f64::is_finite))
    {
        return Ok(out);
    }
    let alpha = 2.0 / (window as f64 + 1.0);
    let mut ema = values[start..start + window]
        .iter()
        .map(|v| v.unwrap_or(f64::NAN))
        .sum::<f64>()
        / window as f64;
    for (i, (slot, value)) in out
        .iter_mut()
        .zip(values)
        .enumerate()
        .skip(start + window - 1)
    {
        if i >= start + window {
            match *value {
                Some(v) if v.is_finite() => ema += alpha * (v - ema),
                _ => break,
            }
        }
        if !ema.is_finite() {
            break;
        }
        *slot = Some(ema);
    }
    Ok(out)
}

/// Mean of the last `window` closes, summed left to right like the Python
/// original. Callers must have checked `closes.len() >= window >= 1`.
fn mean_of_tail(closes: &[Price], window: usize) -> f64 {
    closes[closes.len() - window..]
        .iter()
        .map(|c| to_f64(*c))
        .sum::<f64>()
        / window as f64
}

/// The one scale shared by `closes`, or `Ok(None)` when the slice is empty.
///
/// A mixed slice is [`KernelError::MixedScale`], never silently normalized: two
/// scales in one series means two different price grids were merged upstream.
fn single_scale(closes: &[Price]) -> Result<Option<u8>, KernelError> {
    let Some(first) = closes.first() else {
        return Ok(None);
    };
    let scale = first.scale();
    for c in closes {
        if c.scale() != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: c.scale(),
            });
        }
    }
    Ok(Some(scale))
}
