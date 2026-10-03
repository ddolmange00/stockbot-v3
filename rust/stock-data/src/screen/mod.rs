//! The daily screen tags the §3-1 `SCREENER` source and the §3-3 candidate
//! grade read (`STRATEGY.md` §3-1 · §3-3) — ports of the legacy specialists
//! that emit them, over **completed** daily bars only:
//!
//! | module | legacy | tags |
//! |---|---|---|
//! | [`trend_template`] | `stockbot/strategies/signals/specialists/trend_template.py` | `TREND_TEMPLATE_PASS` · `_NEAR` · `_FAIL` |
//! | [`trend_state`] | `stockbot/strategies/signals/specialists/trend_state.py` | `STOCK_TREND_UPTREND` · `_DOWNTREND` · `_SIDEWAYS` |
//! | [`rs_rating`] | `stockbot/strategies/signals/factors/rs_rating.py` + the pool rule of `stockbot/markets/kr/sources/krx_rs_provider.py` | `RS_LEADER` · `RS_LAGGARD` |
//! | [`screeners`] | `stockbot/strategies/ranking/screeners.py` (SWING_QUALITY · SEPA_STAGE2 · MEGA_MULTIDAY) | `SCREENER_*` and the `SCREENER_*_DIED_AT_*` receipts |
//!
//! Every price comparison of the first two is exact integer arithmetic on the
//! closes at one scale (the legacy compares float means; the two agree except
//! on an exact float tie, which the integers decide exactly). The RS rating is
//! a cross-sectional `f64` statistic and keeps the legacy float arithmetic in
//! its order. Nothing here reads a clock, a file or the environment: the caller
//! chooses which bars were knowable.

pub mod rs_rating;
pub mod screeners;
pub mod trend_state;
pub mod trend_template;

use crate::bar::Bar;
use crate::error::KernelError;

/// The closes, highs and lows of `bars` at their widest price scale, as raw
/// integers; `Err` when a price cannot be rescaled. `None` when a price is not
/// positive — the legacy `bars_finite_valid` refuses the window then.
pub(crate) fn raw_window(bars: &[Bar]) -> Result<Option<RawWindow>, KernelError> {
    let scale = bars.iter().map(Bar::price_scale).max().unwrap_or(0);
    let mut out = RawWindow {
        close: Vec::with_capacity(bars.len()),
        high: Vec::with_capacity(bars.len()),
        low: Vec::with_capacity(bars.len()),
    };
    for bar in bars {
        let at = |p: stock_domain::numeric::Price| -> Result<i128, KernelError> {
            Ok(i128::from(p.normalize_to(scale)?.raw()))
        };
        let (open, high, low, close) = (
            at(bar.open())?,
            at(bar.high())?,
            at(bar.low())?,
            at(bar.close())?,
        );
        if open <= 0 || high <= 0 || low <= 0 || close <= 0 {
            return Ok(None);
        }
        out.close.push(close);
        out.high.push(high);
        out.low.push(low);
    }
    Ok(Some(out))
}

/// [`raw_window`]'s answer.
#[derive(Clone, Debug)]
pub(crate) struct RawWindow {
    pub close: Vec<i128>,
    pub high: Vec<i128>,
    pub low: Vec<i128>,
}

impl RawWindow {
    /// Σ of the closes in `from..to`.
    pub fn sum(&self, from: usize, to: usize) -> i128 {
        self.close[from..to].iter().sum()
    }
}
