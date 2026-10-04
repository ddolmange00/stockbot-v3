//! The daily screen tags the §3-1 `SCREENER` source and the §3-3 candidate
//! grade read (`STRATEGY.md` §3-1 · §3-3) — ports of the legacy specialists
//! that emit them, over **completed** daily bars only:
//!
//! | module | legacy | tags |
//! |---|---|---|
//! | [`trend_template`] | `stockbot/strategies/signals/specialists/trend_template.py` | `TREND_TEMPLATE_PASS` · `_NEAR` · `_FAIL` |
//! | [`trend_state`] | `stockbot/strategies/signals/specialists/trend_state.py` | `STOCK_TREND_UPTREND` · `_DOWNTREND` · `_SIDEWAYS` |
//! | [`rs_rating`] | `stockbot/strategies/signals/factors/rs_rating.py` + the pool rule of `stockbot/markets/kr/sources/krx_rs_provider.py` | `RS_LEADER` · `RS_LAGGARD` |
//! | [`screeners`] | `stockbot/strategies/ranking/screeners.py` (all 13 `_SPECS`, numeric gates included) | `SCREENER_*` and the `SCREENER_*_DIED_AT_*` receipts |
//! | [`engines`] · [`patterns`] | the daily specialists (`specialists/*.py`) through their adapters (`specialists/adapters/*.py`) | `VCP_DETECTED` · `CUP_HANDLE_DETECTED` · `MOMENTUM_52W_BREAKOUT_DETECTED` · `VOLUME_DRYUP_PULLBACK_DETECTED` · `VOLUME_MONEY_SURGE_DETECTED` · `MPL_T*` · … and every engine's `support` / `resistance` |
//! | [`context`] | `overhead_supply.py` · `markets/kr/signals/limit_up.py` · `flow_signals/close_strength.py` | `OVERHEAD_SUPPLY_*` · `LIMIT_UP_*` · `CLOSE_STRONG` |
//! | [`confluence`] | `structure/producers/level_confluence.py` · `classify/candidate_type_classifier.py` (+ the scout's level proximity) | `LEVEL_CONFLUENCE_n` · the candidate types |
//! | [`inputs`] | `signals/enrich/fundamentals.py` · `signals/enrich/flow.py` (+ `sue_pead.py` · `supply_flow.py` · `short_interest.py`) | `FUND_QUALITY_STRONG` · `SUE_EARNINGS_PREMIUM` · `SUPPLY_FOREIGN_INST_STREAK` · `SUPPLY_ACCELERATING` · `SHORT_COVER_CANDIDATE` (the theme tags have no source) |
//!
//! Every price comparison of the trend template and state is exact integer
//! arithmetic on the closes at one scale (the legacy compares float means; the
//! two agree except on an exact float tie, which the integers decide exactly).
//! The RS rating, the engines and the context tags are float code in the
//! legacy, and are ported as float code in its order ([`pyf`]: CPython 3.12
//! `sum()`, the same doubles for the same prices) — parity-pinned bit for bit
//! (`tests/golden_screen_engines.rs`). Nothing here reads a clock, a file or
//! the environment: the caller chooses which bars were knowable.

pub mod confluence;
pub mod context;
pub mod engines;
pub mod inputs;
pub mod patterns;
pub mod pyf;
pub mod rs_rating;
pub mod screeners;
pub mod setups;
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
