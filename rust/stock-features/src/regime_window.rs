//! The window a benchmark's daily bars give a decision (the legacy `KospiRegimeFeed`'s): moved
//! from the host's `composition/forecast_inputs.rs` (FEAT-SCORE-READINGS ③, the sector context's
//! regime and stale rule read it) with every step unchanged — the host's forecast inputs and
//! regime basis read these at the switch instead of their own.
//!
//! | step | rule | legacy |
//! |---|---|---|
//! | window | the bars dated in `[today − 420 days, today)`, `today` the market-local date — today's bar never | `_FETCH_CALENDAR_DAYS = 420`, `completed = [b for b in bars if b.date < td]` |
//! | too short | fewer than 21 bars: no regime | `compute_kospi_regime` (`window + 1`) |
//! | stale | the calendar knows every day between the newest bar and today: more than one open day between them (both excluded) is stale; it does not: more than 11 calendar days is | `_is_stale` (`open_days_between`, `max_missed_open_days = 1`; the 11-day fallback) |
//! | trend | `stock_data::regime::compute_trend_state` (264 bars, else none) | `classify_kospi_state` |

use chrono::{Duration, NaiveDate};
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::MarketCalendar;
use stock_data::quant::numeric::fsum;
use stock_data::regime::{TrendState, compute_trend_state};

/// `KospiRegimeFeed._FETCH_CALENDAR_DAYS`: the index history window.
pub const REGIME_WINDOW_DAYS: i64 = 420;
/// `compute_kospi_regime`'s floor: `_MA_WINDOW + 1` completed bars.
pub const REGIME_MIN_BARS: usize = 21;
/// `max_missed_open_days`: open days between the newest bar and today a fresh history may miss.
pub const REGIME_MAX_MISSED_OPEN_DAYS: u32 = 1;
/// `max_bar_staleness_days`: the calendar-day fallback when the calendar does not know a day
/// between them.
pub const REGIME_MAX_STALENESS_DAYS: i64 = 11;
/// `compute_kospi_regime`'s window: the MA and the realized volatility read the last `20` returns
/// of the last `21` closes.
pub const REGIME_NUMBERS_WINDOW: usize = 20;

/// Annualised realized volatility, percent, of the last [`REGIME_NUMBERS_WINDOW`] daily returns
/// of `closes` (oldest first) — `compute_kospi_regime`'s P3 number, step for step: simple returns
/// `cur / prev − 1` of the last `21` closes, their sample standard deviation (`math.fsum` mean,
/// `math.fsum` of squared deviations over `n − 1`), times `√252 × 100`. `None` with fewer than
/// `21` closes or fewer than two returns, as the legacy (`window + 1` closes, else no regime at
/// all).
pub fn realized_vol_annual_pct(closes: &[f64]) -> Option<f64> {
    if closes.len() < REGIME_NUMBERS_WINDOW + 1 {
        return None;
    }
    let tail = &closes[closes.len() - (REGIME_NUMBERS_WINDOW + 1)..];
    if tail.iter().any(|close| !close.is_finite() || *close <= 0.0) {
        return None;
    }
    let returns: Vec<f64> = tail
        .windows(2)
        .map(|pair| pair[1] / pair[0] - 1.0)
        .collect();
    if returns.len() < 2 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let n = returns.len() as f64;
    let mean = fsum(&returns) / n;
    let squares: Vec<f64> = returns
        .iter()
        .map(|ret| {
            let deviation = ret - mean;
            deviation * deviation
        })
        .collect();
    let variance = fsum(&squares) / (n - 1.0);
    let vol = variance.sqrt() * 252.0_f64.sqrt() * 100.0;
    vol.is_finite().then_some(vol)
}

/// Why a benchmark's daily bars give no reading on a day (module doc: the floor and the stale
/// rule).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowRefusal {
    /// Fewer than [`REGIME_MIN_BARS`] bars in the window — `bars` of them, none included.
    Insufficient {
        /// Bars in the window.
        bars: usize,
    },
    /// The window's newest bar, of `newest`, is stale.
    Stale {
        /// Bars in the window.
        bars: usize,
        /// The newest bar's session.
        newest: NaiveDate,
    },
    /// The window reaches `session`, a session whose daily row was refused (the lanes' "Refused
    /// sessions") — `bars` read after it.
    Refused {
        /// Bars read after it.
        bars: usize,
        /// The refused session.
        session: NaiveDate,
    },
}

/// The window a decision on `today` reads (module doc): the bars dated in
/// `[today − 420 days, today)` and the newest one's date — refused below the floor or stale.
///
/// # Errors
///
/// [`WindowRefusal::Insufficient`] below the floor, [`WindowRefusal::Stale`] for a stale newest
/// bar.
pub fn window_of(
    bars: &[(NaiveDate, Bar)],
    today: NaiveDate,
    calendar: &dyn MarketCalendar,
) -> Result<(Vec<Bar>, NaiveDate), WindowRefusal> {
    let earliest = today - Duration::days(REGIME_WINDOW_DAYS);
    let dated: Vec<&(NaiveDate, Bar)> = bars
        .iter()
        .filter(|(date, _)| *date >= earliest && *date < today)
        .collect();
    let window: Vec<Bar> = dated.iter().map(|(_, bar)| *bar).collect();
    let newest = match dated.last() {
        Some((newest, _)) if window.len() >= REGIME_MIN_BARS => *newest,
        _ => {
            return Err(WindowRefusal::Insufficient { bars: window.len() });
        }
    };
    if stale(newest, today, calendar) {
        return Err(WindowRefusal::Stale {
            bars: window.len(),
            newest,
        });
    }
    Ok((window, newest))
}

/// What a regime basis reads of a benchmark's window: its trend label and its realized
/// volatility, each `None` when its kernel could not decide, and the window's size and newest
/// session (the host's `forecast_inputs::BasisRegime`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BasisRegime {
    /// `compute_trend_state` over the window.
    pub trend: Option<TrendState>,
    /// [`realized_vol_annual_pct`] of the window's closes.
    pub realized_vol_annual_pct: Option<f64>,
    /// Bars in the window.
    pub bars: usize,
    /// The newest bar's session: the reading's as-of.
    pub as_of: NaiveDate,
}

/// A regime basis's reading on `today`: the window, the floor, the stale rule, the trend kernel
/// and the realized volatility — with why it is refused (the host's
/// `forecast_inputs::basis_regime_of`).
///
/// # Errors
///
/// The window's refusal ([`window_of`]).
pub fn basis_regime_of(
    bars: &[(NaiveDate, Bar)],
    today: NaiveDate,
    calendar: &dyn MarketCalendar,
) -> Result<BasisRegime, WindowRefusal> {
    let (window, as_of) = window_of(bars, today, calendar)?;
    let trend = compute_trend_state(&window)
        .ok()
        .flatten()
        .map(|(state, _)| state);
    let closes: Vec<f64> = window.iter().map(|bar| to_f64(bar.close())).collect();
    Ok(BasisRegime {
        trend,
        realized_vol_annual_pct: realized_vol_annual_pct(&closes),
        bars: window.len(),
        as_of,
    })
}

/// `_is_stale`: open days strictly between `newest` and `today` beyond the tolerance when the
/// calendar knows each of them, else the calendar-day fallback.
pub fn stale(newest: NaiveDate, today: NaiveDate, calendar: &dyn MarketCalendar) -> bool {
    let mut missed: u32 = 0;
    let mut day = newest;
    loop {
        day = match day.succ_opt() {
            Some(next) => next,
            None => return true,
        };
        if day >= today {
            return missed > REGIME_MAX_MISSED_OPEN_DAYS;
        }
        match calendar.is_open_day(day) {
            Some(true) => missed += 1,
            Some(false) => {}
            None => return (today - newest).num_days() > REGIME_MAX_STALENESS_DAYS,
        }
    }
}
