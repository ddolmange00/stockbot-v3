//! Minervini Trend Template — the seven price/MA/52-week criteria of
//! `compute_trend_template` (`stockbot/strategies/signals/specialists/trend_template.py`,
//! `TrendTemplateParams` defaults), over the latest [`MIN_BARS`] completed
//! daily bars:
//!
//! 1. close > MA150 ∧ close > MA200
//! 2. MA150 > MA200
//! 3. MA200 above the MA200 of the closes without the last [`SLOW_TREND_WINDOW`]
//! 4. MA50 > MA150 ∧ MA50 > MA200
//! 5. close > MA50
//! 6. close ≥ the 52-week low + 30 %
//! 7. close ≤ 25 % under the 52-week high
//!
//! 7 of 7 = `TREND_TEMPLATE_PASS`, at least [`NEAR_MIN`] = `_NEAR`, else
//! `_FAIL`. The 52-week high and low are the highest high and lowest low of
//! the window. Fewer than [`MIN_BARS`] bars, a non-positive price, or a window
//! whose low is not positive or whose high is not above its low: no reading
//! (`None`), as the legacy returns `None` — never `FAIL`.
//!
//! The criterion 8 of the original template (RS rating) is not here: the
//! legacy keeps it on the RS axis ([`super::rs_rating`]) and the `SEPA_STAGE2`
//! screener joins the two ([`super::screeners`]).

use serde::Serialize;

use super::raw_window;
use crate::bar::{Bar, check_series};
use crate::error::KernelError;

/// `ma_fast`.
pub const MA_FAST: usize = 50;
/// `ma_mid`.
pub const MA_MID: usize = 150;
/// `ma_slow`.
pub const MA_SLOW: usize = 200;
/// `ma_slow_trend_window`.
pub const SLOW_TREND_WINDOW: usize = 22;
/// `min_bars` = `high_lookback` (52 weeks of sessions).
pub const MIN_BARS: usize = 252;
/// `low_above_pct`.
pub const LOW_ABOVE_PCT: i128 = 30;
/// `high_within_pct`.
pub const HIGH_WITHIN_PCT: i128 = 25;
/// `near_min`.
pub const NEAR_MIN: usize = 5;

/// The template's verdict.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TrendTemplateGrade {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "NEAR")]
    Near,
    #[serde(rename = "FAIL")]
    Fail,
}

impl TrendTemplateGrade {
    /// The legacy engine tag.
    pub const fn tag(self) -> &'static str {
        match self {
            TrendTemplateGrade::Pass => "TREND_TEMPLATE_PASS",
            TrendTemplateGrade::Near => "TREND_TEMPLATE_NEAR",
            TrendTemplateGrade::Fail => "TREND_TEMPLATE_FAIL",
        }
    }

    /// The ordinal `FAIL < NEAR < PASS` (0, 1, 2) the playbook scorer reads.
    pub const fn ordinal(self) -> u8 {
        match self {
            TrendTemplateGrade::Fail => 0,
            TrendTemplateGrade::Near => 1,
            TrendTemplateGrade::Pass => 2,
        }
    }
}

/// One template reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TrendTemplate {
    pub grade: TrendTemplateGrade,
    /// Criteria 1–7, in order.
    pub criteria: [bool; 7],
    /// How many of the seven hold.
    pub criteria_met: u8,
}

/// The template over the latest [`MIN_BARS`] of `d1` (completed daily bars,
/// oldest first).
///
/// # Errors
///
/// A series out of order or a price that cannot be rescaled.
pub fn trend_template(d1: &[Bar]) -> Result<Option<TrendTemplate>, KernelError> {
    check_series(d1)?;
    if d1.len() < MIN_BARS {
        return Ok(None);
    }
    let Some(w) = raw_window(&d1[d1.len() - MIN_BARS..])? else {
        return Ok(None);
    };
    let n = w.close.len();
    let s50 = w.sum(n - MA_FAST, n);
    let s150 = w.sum(n - MA_MID, n);
    let s200 = w.sum(n - MA_SLOW, n);
    let prev = n - SLOW_TREND_WINDOW;
    let s200_prev = w.sum(prev - MA_SLOW, prev);
    let high = w.high.iter().copied().max().unwrap_or(0);
    let low = w.low.iter().copied().min().unwrap_or(0);
    if !(low > 0 && high > low) {
        return Ok(None);
    }
    let c = w.close[n - 1];
    let criteria = [
        // close > Σ150/150 ∧ close > Σ200/200
        150 * c > s150 && 200 * c > s200,
        // Σ150/150 > Σ200/200 ⟺ 4·Σ150 > 3·Σ200
        4 * s150 > 3 * s200,
        s200 > s200_prev,
        // Σ50/50 > Σ150/150 ⟺ 3·Σ50 > Σ150; Σ50/50 > Σ200/200 ⟺ 4·Σ50 > Σ200
        3 * s50 > s150 && 4 * s50 > s200,
        50 * c > s50,
        // (c − low)/low·100 ≥ 30 ⟺ 100·(c − low) ≥ 30·low
        100 * (c - low) >= LOW_ABOVE_PCT * low,
        // (high − c)/high·100 ≤ 25 ⟺ 100·(high − c) ≤ 25·high
        100 * (high - c) <= HIGH_WITHIN_PCT * high,
    ];
    let met = criteria.iter().filter(|held| **held).count();
    let grade = if met == criteria.len() {
        TrendTemplateGrade::Pass
    } else if met >= NEAR_MIN {
        TrendTemplateGrade::Near
    } else {
        TrendTemplateGrade::Fail
    };
    Ok(Some(TrendTemplate {
        grade,
        criteria,
        criteria_met: met as u8,
    }))
}
