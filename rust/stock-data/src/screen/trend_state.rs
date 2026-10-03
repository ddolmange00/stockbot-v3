//! The instrument's own trend state — `compute_trend_state`
//! (`stockbot/strategies/signals/specialists/trend_state.py`,
//! `TrendStateParams` defaults: MA50, MA200, 200 bars), over the latest
//! [`MIN_BARS`] completed daily bars:
//!
//! * `UPTREND` — close > MA50 ∧ close > MA200 ∧ MA50 > MA200;
//! * `DOWNTREND` — close < MA50 ∧ close < MA200 ∧ MA50 < MA200;
//! * `SIDEWAYS` — anything else.
//!
//! The tag is `STOCK_TREND_<state>` (`adapters/cohort.py`). Fewer bars or a
//! non-positive price: no reading.

use serde::Serialize;

use super::raw_window;
use crate::bar::{Bar, check_series};
use crate::error::KernelError;

/// `ma_fast`.
pub const MA_FAST: usize = 50;
/// `ma_slow` = `min_bars`.
pub const MIN_BARS: usize = 200;

/// The three states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum TrendState {
    #[serde(rename = "UPTREND")]
    Uptrend,
    #[serde(rename = "DOWNTREND")]
    Downtrend,
    #[serde(rename = "SIDEWAYS")]
    Sideways,
}

impl TrendState {
    /// The legacy cohort tag.
    pub const fn tag(self) -> &'static str {
        match self {
            TrendState::Uptrend => "STOCK_TREND_UPTREND",
            TrendState::Downtrend => "STOCK_TREND_DOWNTREND",
            TrendState::Sideways => "STOCK_TREND_SIDEWAYS",
        }
    }
}

/// The state over the latest [`MIN_BARS`] of `d1` (completed, oldest first).
///
/// # Errors
///
/// A series out of order or a price that cannot be rescaled.
pub fn trend_state(d1: &[Bar]) -> Result<Option<TrendState>, KernelError> {
    check_series(d1)?;
    if d1.len() < MIN_BARS {
        return Ok(None);
    }
    let Some(w) = raw_window(&d1[d1.len() - MIN_BARS..])? else {
        return Ok(None);
    };
    let n = w.close.len();
    let s50 = w.sum(n - MA_FAST, n);
    let s200 = w.sum(0, n);
    let c = w.close[n - 1];
    // MA50 = Σ50/50, MA200 = Σ200/200; MA50 vs MA200 ⟺ 4·Σ50 vs Σ200.
    let (fast, slow, cross) = (
        (50 * c).cmp(&s50),
        (200 * c).cmp(&s200),
        (4 * s50).cmp(&s200),
    );
    use core::cmp::Ordering::{Greater, Less};
    Ok(Some(match (fast, slow, cross) {
        (Greater, Greater, Greater) => TrendState::Uptrend,
        (Less, Less, Less) => TrendState::Downtrend,
        _ => TrendState::Sideways,
    }))
}
