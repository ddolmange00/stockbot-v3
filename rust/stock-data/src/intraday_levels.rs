//! Intraday levels of the playbooks (`plan/impl/STR-32-playbooks.md` §1-1 "장중 레벨", §2 PB-BRK;
//! rule [`INTRADAY_LEVELS_RULE`]): the time-of-day RVOL, the session VWAP and its σ bands, and the
//! opening ranges — computed from the session's bars, not from "a few M15 bars". Pure: no clock,
//! no calendar lookup, no I/O; the caller states the session's start and how far its completed bars
//! reach.
//!
//! The other intraday levels of §1-1 are not here: the developing volume profile is
//! `structure::volume_profile` (af, WP4 E2) (one accumulation kernel with the W1/D1 windows), and the
//! M15 swings with BOS / CHoCH are [`crate::structure::market_structure::build_market_structure`]
//! run on the M15 lane with the swing thresholds of
//! [`crate::structure::swings::pivot_params`]`(PivotTimeframe::M15)` (af's one per-TF table: ATR14 ×
//! 2.0, floor 0.6 %, legs of 3 bars — its `Swing` depth is the ATR-proportional zigzag).
//!
//! **Input.** `bars` = the caller's **completed** bars of one regular session (M1 for the VWAP and
//! the ranges), oldest first, one price scale; `session_start_ns` = the session's open; `through_ns`
//! = the end of the last completed bar (the instant the answer is knowable). A bar is read when it
//! **began** in the window asked.
//!
//! **Time-of-day RVOL** ([`rvol_time_of_day`]): the session's cumulative volume up to an elapsed
//! offset over the **mean cumulative volume at the same offset** of the past sessions the caller
//! read (lead 46 2026-10-13: N = 20 [U], a sample floor at the open) — not the linear pace of
//! [`crate::intraday::rvol_pace`], which divides a full-day average by the elapsed share and so
//! overstates the open (the open's volume is not a share of the day). `None` = not measurable:
//! inside the opening floor, fewer past sessions than asked, a past mean of zero.
//!
//! **VWAP and bands** ([`session_vwap`]): the volume-weighted mean of each bar's typical price
//! `(H + L + C) / 3` over the session so far, and σ = the volume-weighted standard deviation of the
//! typical prices around it; bands at ±1σ and ±2σ. Statistics (`f64`), not prices — the caller puts
//! a level on the tick where it orders at it.
//!
//! **Opening ranges** ([`opening_range`]): the high and low of the bars that began in
//! `[open, open + width)`, `complete` once `through_ns ≥ open + width`; a range still forming is
//! stated as forming, never as final.

use stock_domain::numeric::Fixed;

use crate::bar::{Bar, check_series, to_f64};
use crate::error::KernelError;

/// Rule version of this module (bump on any change of a rule).
pub const INTRADAY_LEVELS_RULE: &str = "intraday-levels.2026-10-13.1";

/// Scale of [`rvol_time_of_day`]'s ratio (`crate::intraday::RVOL_SCALE`).
pub const TOD_RVOL_SCALE: u8 = crate::intraday::RVOL_SCALE;

/// The session's cumulative volume of the bars that began before `session_start_ns + offset_ns`.
pub fn cumulative_volume_until(
    bars: &[Bar],
    session_start_ns: i64,
    offset_ns: i64,
) -> Result<i64, KernelError> {
    check_series(bars)?;
    let end = session_start_ns
        .checked_add(offset_ns)
        .ok_or(KernelError::Overflow)?;
    bars.iter()
        .filter(|bar| bar.ts_ns() >= session_start_ns && bar.ts_ns() < end)
        .try_fold(0_i64, |sum, bar| {
            sum.checked_add(bar.volume()).ok_or(KernelError::Overflow)
        })
}

/// Time-of-day RVOL (module doc): `cumulative / mean(past_same_offset)` at [`TOD_RVOL_SCALE`],
/// rounded half to even once. `elapsed_ns` = the offset the cumulative volumes were taken at;
/// `opening_floor_ns` = the offset before which nothing is stated (the open's sample floor);
/// `min_sessions` = the past sessions needed (`past_same_offset` holds one cumulative volume per
/// past session at the same offset — the caller's last N).
pub fn rvol_time_of_day(
    cumulative: i64,
    past_same_offset: &[i64],
    elapsed_ns: i64,
    opening_floor_ns: i64,
    min_sessions: usize,
) -> Result<Option<Fixed>, KernelError> {
    if cumulative < 0 || past_same_offset.iter().any(|v| *v < 0) {
        return Err(KernelError::InvalidParameter {
            name: "volume",
            reason: "a cumulative volume cannot be negative".to_owned(),
        });
    }
    if min_sessions == 0 {
        return Err(KernelError::InvalidParameter {
            name: "min_sessions",
            reason: "at least one past session".to_owned(),
        });
    }
    if elapsed_ns < opening_floor_ns || past_same_offset.len() < min_sessions {
        return Ok(None);
    }
    let sum: i128 = past_same_offset.iter().map(|v| i128::from(*v)).sum();
    if sum == 0 {
        return Ok(None);
    }
    // cumulative / (sum / n) = cumulative · n / sum, at scale 4.
    let n = i128::try_from(past_same_offset.len()).map_err(|_| KernelError::Overflow)?;
    let numerator = i128::from(cumulative)
        .checked_mul(n)
        .and_then(|v| v.checked_mul(10_i128.pow(u32::from(TOD_RVOL_SCALE))))
        .ok_or(KernelError::Overflow)?;
    let raw =
        i64::try_from(div_round_half_even(numerator, sum)).map_err(|_| KernelError::Overflow)?;
    Ok(Some(Fixed::new(raw, TOD_RVOL_SCALE)?))
}

/// The session VWAP and its σ bands (module doc).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VwapBands {
    /// Volume-weighted mean typical price.
    pub vwap: f64,
    /// Volume-weighted standard deviation of the typical prices around it.
    pub sigma: f64,
    /// `vwap ± σ`, `vwap ± 2σ`.
    pub upper_1: f64,
    pub lower_1: f64,
    pub upper_2: f64,
    pub lower_2: f64,
    /// Bars read (those that began at or after the open).
    pub bars: usize,
    /// Their total volume.
    pub volume: i64,
}

/// [`VwapBands`] over the bars that began at or after `session_start_ns`; `None` while their volume
/// is zero (no trade, no mean).
pub fn session_vwap(bars: &[Bar], session_start_ns: i64) -> Result<Option<VwapBands>, KernelError> {
    check_series(bars)?;
    let read: Vec<&Bar> = bars
        .iter()
        .filter(|bar| bar.ts_ns() >= session_start_ns)
        .collect();
    let volume = read.iter().try_fold(0_i64, |sum, bar| {
        sum.checked_add(bar.volume()).ok_or(KernelError::Overflow)
    })?;
    if volume == 0 {
        return Ok(None);
    }
    let typical = |bar: &Bar| (to_f64(bar.high()) + to_f64(bar.low()) + to_f64(bar.close())) / 3.0;
    let total = volume as f64;
    let vwap = read
        .iter()
        .map(|bar| typical(bar) * bar.volume() as f64)
        .sum::<f64>()
        / total;
    let variance = read
        .iter()
        .map(|bar| {
            let d = typical(bar) - vwap;
            d * d * bar.volume() as f64
        })
        .sum::<f64>()
        / total;
    let sigma = variance.max(0.0).sqrt();
    Ok(Some(VwapBands {
        vwap,
        sigma,
        upper_1: vwap + sigma,
        lower_1: vwap - sigma,
        upper_2: vwap + 2.0 * sigma,
        lower_2: vwap - 2.0 * sigma,
        bars: read.len(),
        volume,
    }))
}

/// One opening range (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpeningRange {
    /// The window's width, ns (5, 15, 30 minutes).
    pub width_ns: i64,
    /// The highest high and the lowest low of the bars that began in the window.
    pub high: stock_domain::numeric::Price,
    pub low: stock_domain::numeric::Price,
    /// `through_ns ≥ open + width`: the range is final.
    pub complete: bool,
}

/// The opening range of `width_ns`, or `None` while no bar of the window is held.
pub fn opening_range(
    bars: &[Bar],
    session_start_ns: i64,
    width_ns: i64,
    through_ns: i64,
) -> Result<Option<OpeningRange>, KernelError> {
    check_series(bars)?;
    if width_ns <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "width_ns",
            reason: format!("a positive window, got {width_ns}"),
        });
    }
    let end = session_start_ns
        .checked_add(width_ns)
        .ok_or(KernelError::Overflow)?;
    let mut range: Option<(stock_domain::numeric::Price, stock_domain::numeric::Price)> = None;
    for bar in bars
        .iter()
        .filter(|bar| bar.ts_ns() >= session_start_ns && bar.ts_ns() < end)
    {
        range = Some(match range {
            None => (bar.high(), bar.low()),
            Some((high, low)) => (
                if bar.high().raw() > high.raw() {
                    bar.high()
                } else {
                    high
                },
                if bar.low().raw() < low.raw() {
                    bar.low()
                } else {
                    low
                },
            ),
        });
    }
    Ok(range.map(|(high, low)| OpeningRange {
        width_ns,
        high,
        low,
        complete: through_ns >= end,
    }))
}

/// `num / den` rounded half to even (`den > 0`).
fn div_round_half_even(num: i128, den: i128) -> i128 {
    let q = num.div_euclid(den);
    let r = num.rem_euclid(den);
    match (2 * r).cmp(&den) {
        std::cmp::Ordering::Less => q,
        std::cmp::Ordering::Greater => q + 1,
        std::cmp::Ordering::Equal => q + (q & 1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::numeric::Price;

    const MIN: i64 = 60_000_000_000;
    const OPEN: i64 = 1_000 * MIN;

    fn p(raw: i64) -> Price {
        Price::new(raw, 0).expect("a price")
    }

    /// `(minute after the open, high, low, close, volume)`.
    fn bars(rows: &[(i64, i64, i64, i64, i64)]) -> Vec<Bar> {
        rows.iter()
            .map(|&(m, h, l, c, v)| {
                Bar::new(OPEN + m * MIN, p(c.clamp(l, h)), p(h), p(l), p(c), v).expect("a bar")
            })
            .collect()
    }

    #[test]
    fn the_time_of_day_rvol_divides_by_the_mean_at_the_same_offset() {
        // 300 now against 100, 200, 300 at the same offset: 300 / 200 = 1.5.
        let r = rvol_time_of_day(300, &[100, 200, 300], 10 * MIN, 5 * MIN, 3).unwrap();
        assert_eq!(r, Some(Fixed::new(15_000, 4).unwrap()));
        // 1 / 3 → 0.3333 (half to even at the fifth digit).
        let r = rvol_time_of_day(1, &[3, 3, 3], 10 * MIN, 5 * MIN, 3).unwrap();
        assert_eq!(r, Some(Fixed::new(3_333, 4).unwrap()));
        // Inside the opening floor, too few sessions, a zero mean: not measurable.
        assert_eq!(
            rvol_time_of_day(300, &[100, 200, 300], 4 * MIN, 5 * MIN, 3),
            Ok(None)
        );
        assert_eq!(
            rvol_time_of_day(300, &[100, 200], 10 * MIN, 5 * MIN, 3),
            Ok(None)
        );
        assert_eq!(
            rvol_time_of_day(300, &[0, 0, 0], 10 * MIN, 5 * MIN, 3),
            Ok(None)
        );
        assert!(rvol_time_of_day(-1, &[1], 10 * MIN, 0, 1).is_err());
        assert!(rvol_time_of_day(1, &[1], 10 * MIN, 0, 0).is_err());
    }

    #[test]
    fn the_cumulative_volume_reads_the_bars_that_began_before_the_offset() {
        let b = bars(&[(0, 10, 9, 10, 5), (1, 10, 9, 10, 7), (2, 10, 9, 10, 11)]);
        assert_eq!(cumulative_volume_until(&b, OPEN, 2 * MIN), Ok(12));
        assert_eq!(cumulative_volume_until(&b, OPEN, 3 * MIN), Ok(23));
        assert_eq!(cumulative_volume_until(&b, OPEN + MIN, 1), Ok(7));
    }

    #[test]
    fn the_vwap_is_the_volume_weighted_typical_price_and_sigma_its_spread() {
        // Typical prices 100 (vol 1) and 106 (vol 3): VWAP 104.5, σ² = (1·4.5² + 3·1.5²)/4 = 6.75.
        let b = bars(&[(0, 103, 97, 100, 1), (1, 109, 103, 106, 3)]);
        let v = session_vwap(&b, OPEN).unwrap().expect("traded");
        assert!((v.vwap - 104.5).abs() < 1e-12);
        assert!((v.sigma - 6.75_f64.sqrt()).abs() < 1e-12);
        assert!((v.upper_2 - (104.5 + 2.0 * 6.75_f64.sqrt())).abs() < 1e-12);
        assert_eq!((v.bars, v.volume), (2, 4));
        // A bar before the open is not read; no volume, no VWAP.
        assert_eq!(session_vwap(&b, OPEN + 2 * MIN), Ok(None));
    }

    #[test]
    fn an_opening_range_is_final_only_once_its_window_has_passed() {
        let b = bars(&[
            (0, 105, 100, 102, 1),
            (3, 108, 101, 107, 1),
            (5, 120, 99, 110, 1),
        ]);
        let five = opening_range(&b, OPEN, 5 * MIN, OPEN + 4 * MIN)
            .unwrap()
            .expect("bars");
        assert_eq!(
            (five.high, five.low, five.complete),
            (p(108), p(100), false)
        );
        let five = opening_range(&b, OPEN, 5 * MIN, OPEN + 5 * MIN)
            .unwrap()
            .expect("bars");
        assert!(five.complete);
        // The bar of minute 5 belongs to the 15-minute range, not the 5-minute one.
        let fifteen = opening_range(&b, OPEN, 15 * MIN, OPEN + 6 * MIN)
            .unwrap()
            .expect("bars");
        assert_eq!(
            (fifteen.high, fifteen.low, fifteen.complete),
            (p(120), p(99), false)
        );
        assert_eq!(
            opening_range(&b, OPEN + 30 * MIN, 5 * MIN, OPEN + 40 * MIN),
            Ok(None)
        );
        assert!(opening_range(&b, OPEN, 0, OPEN).is_err());
    }
}
