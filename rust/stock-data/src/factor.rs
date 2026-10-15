//! Residual & dynamic momentum — the Rust port of
//! `stockbot/market_data/factor_momentum.py`.
//!
//! Two **cross-sectional** academic momentum factors plus the report-facing
//! market-risk summary they share a regression with:
//!
//! * **residual momentum** (Blitz-Huij-Martens 2011): 12-1 momentum measured on
//!   the residuals left after hedging out market beta. Each stock's daily
//!   returns are regressed on the market's with a *rolling* OLS whose `beta_t`
//!   reads only the `beta_window` observations strictly **before** `t`, and the
//!   residual `r_t - (alpha_t + beta_t * r_m,t)` is cumulated over the lookback
//!   window after skipping the most recent `skip_days` (the 12-1 skip-month);
//! * **down-day partition** of those same residuals (sessions where the market
//!   return was negative) — the "역행 강도" axis, ranked as its own
//!   cross-section into the COUNTER_TREND flags;
//! * **dynamic momentum** (Daniel-Moskowitz 2016): raw 12-1 momentum scaled by
//!   `clamp(vol_target / sigma_6m)`, which deleverages in high-vol regimes;
//! * [`compute_market_risk`] — beta/alpha and realized/residual volatility over
//!   a short trailing window, for display and risk reading only.
//!
//! Look-ahead discipline: every window is trailing, the caller supplies
//! completed bars only, and the rolling beta at `t` never sees bar `t`. The one
//! deliberate exception is [`compute_market_risk`], whose beta *includes* the
//! last observation because it reports today's sensitivity and feeds no derived
//! signal — exactly as the Python original documents.
//!
//! Float discipline (`plan/impl/IMP-CODE-RULES.md` §3): closes arrive as
//! integer-tick [`Price`] and become `f64` only through [`to_f64`]; everything
//! this module returns is a *statistic* (a return, a beta, a volatility) or a
//! 1-99 percentile, never a price, a quantity or an amount of money.
//!
//! Three details of the Python original are load-bearing and reproduced exactly:
//!
//! * every sum goes through the module's `py_sum`, the **Neumaier compensated**
//!   summation CPython's builtin `sum()` has used for floats since 3.12
//!   (measured on 3.12.10). Neither a naive left-to-right loop nor
//!   [`crate::quant::numeric::fsum`] (`math.fsum`, exact) reproduces it: the
//!   naive loop differs from Python by 1-2 ulps on a 252-day cumulation, which
//!   is exactly what the parity fixtures caught;
//! * `_percentile_rank` rounds with Python's `round`, i.e. **banker's rounding**
//!   (`round_ties_even`), so a rank landing exactly on `x.5` goes to the even
//!   neighbour;
//! * the degenerate-regression cut compares the **sum** of squared deviations
//!   (not the variance) against `1e-12`.
//!
//! Pure: no provider call, no filesystem, no clock, **no env read**. The Python
//! `_env_min_down_days()` construction-time `os.getenv` lookup becomes the
//! [`ResidualMomentumParams::min_down_days`] field, defaulted to the same prior
//! ([`DOWN_DAYS_MIN_PRIOR`]); injecting it is the caller's job.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_domain::numeric::Price;

use crate::bar::to_f64;
use crate::error::KernelError;

// ── tag vocabulary (engine_votes string SSOT — market neutral) ───────────────
//
// Byte-identical to the Python literals: the same strings are the measurement
// registry's keys (`signal_unit_registry.MOMENTUM_TAGS`) and the evidence lens's
// keys (`strategies.matrix.LEADERSHIP_EVIDENCE`), so a single changed character
// silently splits KR and US into two vocabularies.

/// Cross-sectional leader on the full-window residual momentum.
pub const TAG_RESIDUAL_MOMENTUM_LEADER: &str = "RESIDUAL_MOMENTUM_LEADER";
/// Cross-sectional laggard on the full-window residual momentum.
pub const TAG_RESIDUAL_MOMENTUM_LAGGARD: &str = "RESIDUAL_MOMENTUM_LAGGARD";
/// Cross-sectional leader on volatility-scaled momentum.
pub const TAG_DYNAMIC_MOMENTUM_LEADER: &str = "DYNAMIC_MOMENTUM_LEADER";
/// Cross-sectional laggard on volatility-scaled momentum.
pub const TAG_DYNAMIC_MOMENTUM_LAGGARD: &str = "DYNAMIC_MOMENTUM_LAGGARD";
/// Leader of the **down-day** residual partition ("rose under a falling tape").
///
/// A separate axis from [`TAG_RESIDUAL_MOMENTUM_LEADER`], not a subset of it:
/// the two are different sub-sums of the same residual series and may both be
/// attached. An unmeasurable partition attaches neither flag — "not measurable"
/// is not "laggard".
pub const TAG_COUNTER_TREND_LEADER: &str = "COUNTER_TREND_LEADER";
/// Laggard of the down-day residual partition.
pub const TAG_COUNTER_TREND_LAGGARD: &str = "COUNTER_TREND_LAGGARD";

/// Prior floor for the down-day partition sample (Python `_DOWN_DAYS_MIN_PRIOR`).
///
/// An UNMEASURED_PRIOR: the full-window floor (`min_residual_days = 60`) applied
/// to the down-day subset would kill the axis outright, and a measured anchor
/// (KOSPI: 25 down days out of the last 60 sessions, 2026-09-03) scales to ~105
/// down days over a 252-session window, so 20 is deliberately conservative.
///
/// Python resolved this through the `FACTOR_DOWN_DAYS_MIN` environment variable
/// at dataclass-construction time. A pure kernel does not read the environment,
/// so the value is a parameter here and the caller does the lookup.
pub const DOWN_DAYS_MIN_PRIOR: usize = 20;

/// Trading days in the short beta window used by [`compute_market_risk`].
pub const MARKET_RISK_WINDOW_DAYS: usize = 60;
/// Minimum paired observations before a market-risk beta is reported at all.
pub const MARKET_RISK_MIN_OBS: usize = 30;

/// `sqrt(252)` annualisation, applied as a **separate** multiplication.
///
/// The Python original computes `math.sqrt(var) * math.sqrt(252.0)`, not
/// `math.sqrt(var * 252.0)`; the two differ in the last bits, so the two-step
/// form is kept.
const TRADING_DAYS_PER_YEAR: f64 = 252.0;

// ── params ───────────────────────────────────────────────────────────────────

/// Residual-momentum windows and cross-sectional cuts (Python
/// `ResidualMomentumParams`). Units are trading days.
///
/// Fields are private so the Python `__post_init__` invariants cannot be
/// bypassed; start from [`ResidualMomentumParams::default`] (the V2-confirmed
/// constants) and narrow with the `with_*` builders, each of which re-validates
/// the whole set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ResidualMomentumParams {
    lookback_days: usize,
    skip_days: usize,
    beta_window: usize,
    min_beta_obs: usize,
    min_residual_days: usize,
    leader_pct: u32,
    laggard_pct: u32,
    min_symbols: usize,
    min_down_days: usize,
}

impl Default for ResidualMomentumParams {
    /// The Python dataclass defaults: 12-1 (252/21) momentum, a 126-day rolling
    /// beta, 60 residual days, 80/20 percentile cuts, 20 symbols, and
    /// [`DOWN_DAYS_MIN_PRIOR`] down days.
    fn default() -> ResidualMomentumParams {
        ResidualMomentumParams {
            lookback_days: 252,
            skip_days: 21,
            beta_window: 126,
            min_beta_obs: 20,
            min_residual_days: 60,
            leader_pct: 80,
            laggard_pct: 20,
            min_symbols: 20,
            min_down_days: DOWN_DAYS_MIN_PRIOR,
        }
    }
}

impl ResidualMomentumParams {
    /// Replaces the four window lengths.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant
    /// (see the `__post_init__` checks this type re-runs on every change).
    pub fn with_windows(
        self,
        lookback_days: usize,
        skip_days: usize,
        beta_window: usize,
        min_beta_obs: usize,
    ) -> Result<ResidualMomentumParams, KernelError> {
        ResidualMomentumParams {
            lookback_days,
            skip_days,
            beta_window,
            min_beta_obs,
            ..self
        }
        .validate()
    }

    /// Replaces the three sample floors.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant.
    pub fn with_sample_floors(
        self,
        min_residual_days: usize,
        min_down_days: usize,
        min_symbols: usize,
    ) -> Result<ResidualMomentumParams, KernelError> {
        ResidualMomentumParams {
            min_residual_days,
            min_down_days,
            min_symbols,
            ..self
        }
        .validate()
    }

    /// Replaces the leader/laggard percentile cuts.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant.
    pub fn with_percentile_cuts(
        self,
        laggard_pct: u32,
        leader_pct: u32,
    ) -> Result<ResidualMomentumParams, KernelError> {
        ResidualMomentumParams {
            laggard_pct,
            leader_pct,
            ..self
        }
        .validate()
    }

    /// The Python `__post_init__` checks, transcribed one for one.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] for a zero lookback/skip, a
    /// `beta_window` below `min_beta_obs`, a sample floor below 1, or
    /// percentile cuts outside `1 <= laggard < leader <= 99`.
    fn validate(self) -> Result<ResidualMomentumParams, KernelError> {
        if self.skip_days == 0 || self.lookback_days == 0 {
            return Err(KernelError::InvalidParameter {
                name: "lookback_days",
                reason: "lookback_days and skip_days must be > 0".to_string(),
            });
        }
        if self.beta_window < self.min_beta_obs {
            return Err(KernelError::InvalidParameter {
                name: "beta_window",
                reason: format!(
                    "beta_window must be >= min_beta_obs, got {} < {}",
                    self.beta_window, self.min_beta_obs
                ),
            });
        }
        if self.min_residual_days < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_residual_days",
                reason: "must be >= 1".to_string(),
            });
        }
        if self.min_down_days < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_down_days",
                reason: "must be >= 1".to_string(),
            });
        }
        if !(1 <= self.laggard_pct && self.laggard_pct < self.leader_pct && self.leader_pct <= 99) {
            return Err(KernelError::InvalidParameter {
                name: "laggard_pct",
                reason: format!(
                    "require 1 <= laggard_pct < leader_pct <= 99, got {} and {}",
                    self.laggard_pct, self.leader_pct
                ),
            });
        }
        if self.min_symbols < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_symbols",
                reason: "must be >= 1".to_string(),
            });
        }
        Ok(self)
    }

    /// Residual accumulation window (12 months).
    pub const fn lookback_days(self) -> usize {
        self.lookback_days
    }
    /// Most recent sessions excluded (the 12-1 skip-month).
    pub const fn skip_days(self) -> usize {
        self.skip_days
    }
    /// Rolling OLS beta window.
    pub const fn beta_window(self) -> usize {
        self.beta_window
    }
    /// Minimum paired observations inside one beta window.
    pub const fn min_beta_obs(self) -> usize {
        self.min_beta_obs
    }
    /// Minimum residual days before a value is reported.
    pub const fn min_residual_days(self) -> usize {
        self.min_residual_days
    }
    /// Rating at or above this is a leader.
    pub const fn leader_pct(self) -> u32 {
        self.leader_pct
    }
    /// Rating at or below this is a laggard.
    pub const fn laggard_pct(self) -> u32 {
        self.laggard_pct
    }
    /// Minimum cross-section size before anything is ranked.
    pub const fn min_symbols(self) -> usize {
        self.min_symbols
    }
    /// Minimum down-day sample before the partition is reported.
    pub const fn min_down_days(self) -> usize {
        self.min_down_days
    }
}

/// Volatility-scaled momentum windows (Python `DynamicMomentumParams`).
///
/// Fields are private for the same reason as [`ResidualMomentumParams`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DynamicMomentumParams {
    lookback_days: usize,
    skip_days: usize,
    vol_window: usize,
    vol_target: f64,
    vol_scale_min: f64,
    vol_scale_max: f64,
    min_window_returns: usize,
    leader_pct: u32,
    laggard_pct: u32,
    min_symbols: usize,
}

impl Default for DynamicMomentumParams {
    /// The Python dataclass defaults: 12-1 (252/21) momentum, a 126-day vol
    /// window, a 12% annualised vol target clamped to `[0.25, 4.0]`, 60 window
    /// returns, 80/20 cuts and 20 symbols.
    fn default() -> DynamicMomentumParams {
        DynamicMomentumParams {
            lookback_days: 252,
            skip_days: 21,
            vol_window: 126,
            vol_target: 0.12,
            vol_scale_min: 0.25,
            vol_scale_max: 4.0,
            min_window_returns: 60,
            leader_pct: 80,
            laggard_pct: 20,
            min_symbols: 20,
        }
    }
}

impl DynamicMomentumParams {
    /// Replaces the three window lengths.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant.
    pub fn with_windows(
        self,
        lookback_days: usize,
        skip_days: usize,
        vol_window: usize,
    ) -> Result<DynamicMomentumParams, KernelError> {
        DynamicMomentumParams {
            lookback_days,
            skip_days,
            vol_window,
            ..self
        }
        .validate()
    }

    /// Replaces the vol target and its clamp bounds.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant.
    pub fn with_vol_scaling(
        self,
        vol_target: f64,
        vol_scale_min: f64,
        vol_scale_max: f64,
    ) -> Result<DynamicMomentumParams, KernelError> {
        DynamicMomentumParams {
            vol_target,
            vol_scale_min,
            vol_scale_max,
            ..self
        }
        .validate()
    }

    /// Replaces the two sample floors.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant.
    pub fn with_sample_floors(
        self,
        min_window_returns: usize,
        min_symbols: usize,
    ) -> Result<DynamicMomentumParams, KernelError> {
        DynamicMomentumParams {
            min_window_returns,
            min_symbols,
            ..self
        }
        .validate()
    }

    /// Replaces the leader/laggard percentile cuts.
    ///
    /// # Errors
    ///
    /// [`KernelError::InvalidParameter`] when the result violates an invariant.
    pub fn with_percentile_cuts(
        self,
        laggard_pct: u32,
        leader_pct: u32,
    ) -> Result<DynamicMomentumParams, KernelError> {
        DynamicMomentumParams {
            laggard_pct,
            leader_pct,
            ..self
        }
        .validate()
    }

    /// The Python `__post_init__` checks, transcribed one for one.
    fn validate(self) -> Result<DynamicMomentumParams, KernelError> {
        if self.skip_days == 0 || self.lookback_days == 0 || self.vol_window == 0 {
            return Err(KernelError::InvalidParameter {
                name: "lookback_days",
                reason: "lookback_days, skip_days, vol_window must be > 0".to_string(),
            });
        }
        if !(self.vol_target.is_finite() && self.vol_target > 0.0) {
            return Err(KernelError::InvalidParameter {
                name: "vol_target",
                reason: format!("must be finite > 0, got {}", self.vol_target),
            });
        }
        if !(0.0 < self.vol_scale_min && self.vol_scale_min < self.vol_scale_max) {
            return Err(KernelError::InvalidParameter {
                name: "vol_scale_min",
                reason: format!(
                    "require 0 < vol_scale_min < vol_scale_max, got {} and {}",
                    self.vol_scale_min, self.vol_scale_max
                ),
            });
        }
        if self.min_window_returns < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_window_returns",
                reason: "must be >= 1".to_string(),
            });
        }
        if !(1 <= self.laggard_pct && self.laggard_pct < self.leader_pct && self.leader_pct <= 99) {
            return Err(KernelError::InvalidParameter {
                name: "laggard_pct",
                reason: format!(
                    "require 1 <= laggard_pct < leader_pct <= 99, got {} and {}",
                    self.laggard_pct, self.leader_pct
                ),
            });
        }
        if self.min_symbols < 1 {
            return Err(KernelError::InvalidParameter {
                name: "min_symbols",
                reason: "must be >= 1".to_string(),
            });
        }
        Ok(self)
    }

    /// Raw-momentum accumulation window.
    pub const fn lookback_days(self) -> usize {
        self.lookback_days
    }
    /// Most recent sessions excluded (the 12-1 skip-month).
    pub const fn skip_days(self) -> usize {
        self.skip_days
    }
    /// Trailing realized-volatility window (no skip applied).
    pub const fn vol_window(self) -> usize {
        self.vol_window
    }
    /// Annualised volatility target.
    pub const fn vol_target(self) -> f64 {
        self.vol_target
    }
    /// Lower clamp on the volatility scale.
    pub const fn vol_scale_min(self) -> f64 {
        self.vol_scale_min
    }
    /// Upper clamp on the volatility scale.
    pub const fn vol_scale_max(self) -> f64 {
        self.vol_scale_max
    }
    /// Minimum finite returns inside the 12-1 window.
    pub const fn min_window_returns(self) -> usize {
        self.min_window_returns
    }
    /// Rating at or above this is a leader.
    pub const fn leader_pct(self) -> u32 {
        self.leader_pct
    }
    /// Rating at or below this is a laggard.
    pub const fn laggard_pct(self) -> u32 {
        self.laggard_pct
    }
    /// Minimum cross-section size before anything is ranked.
    pub const fn min_symbols(self) -> usize {
        self.min_symbols
    }
}

// ── value objects ────────────────────────────────────────────────────────────

/// One symbol's close series, oldest first — the Rust stand-in for one entry of
/// the Python `Mapping[str, Sequence[float]]`.
///
/// A vector rather than a map because the Python dict's **insertion order** is
/// the only ordering the original output had, and a `HashMap` would lose it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SymbolCloses {
    /// Venue symbol.
    pub symbol: String,
    /// Completed daily closes, oldest first.
    pub closes: Vec<Price>,
}

impl SymbolCloses {
    /// Convenience constructor for the common `&str` call site.
    pub fn new(symbol: &str, closes: Vec<Price>) -> SymbolCloses {
        SymbolCloses {
            symbol: symbol.to_string(),
            closes,
        }
    }
}

/// One symbol's closes keyed by trading date — input to [`date_align`].
///
/// A `BTreeMap` because the Python original keys by ISO date *string* and relies
/// on `sorted()` being chronological; a date-ordered map makes that ordering a
/// type guarantee instead of a string-format coincidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DatedCloses {
    /// Venue symbol.
    pub symbol: String,
    /// Close per trading date.
    pub closes: BTreeMap<NaiveDate, Price>,
}

/// [`date_align`] output: every symbol projected onto the benchmark date spine,
/// plus the benchmark's own closes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlignedCloses {
    symbols: Vec<SymbolCloses>,
    market: Vec<Price>,
}

impl AlignedCloses {
    /// Aligned per-symbol series, in the caller's input order; symbols with a
    /// leading gap are absent.
    pub fn symbols(&self) -> &[SymbolCloses] {
        &self.symbols
    }

    /// The benchmark closes that define the spine, oldest first.
    pub fn market(&self) -> &[Price] {
        &self.market
    }

    /// Consumes the alignment into `(symbols, market)` for the compute calls.
    pub fn into_parts(self) -> (Vec<SymbolCloses>, Vec<Price>) {
        (self.symbols, self.market)
    }
}

/// One OLS fit: intercept, slope and the sample it was fitted on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OlsFit {
    /// Intercept `alpha`.
    pub alpha: f64,
    /// Slope `beta`.
    pub beta: f64,
    /// Finite pairs the fit consumed.
    pub sample: usize,
}

/// Per-symbol residual momentum — the Python `ResidualMomentumValue` dataclass.
///
/// `down_residual_mom = None` means the down-day sample was below
/// `min_down_days` (or its sum was non-finite): **not measurable**, not zero.
/// `down_days_n` is always the real observation count so the reason is readable.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResidualMomentumValue {
    /// Cumulated residual over the 12-1 window (decimal; `0.10` = +10%).
    pub residual_mom: f64,
    /// Mean rolling beta over the same days (observational).
    pub avg_beta: f64,
    /// Days that actually entered the cumulation.
    pub n_days: usize,
    /// Residual sum restricted to down-market sessions, or `None`.
    pub down_residual_mom: Option<f64>,
    /// Down-market sessions the partition saw.
    pub down_days_n: usize,
}

/// Per-symbol volatility-scaled momentum.
///
/// The Python original returns a bare 4-tuple
/// `(raw_mom, realized_vol, vol_scale, dynamic_mom)`; naming the fields here
/// removes the positional-unpacking hazard without changing any number.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DynamicMomentumValue {
    /// 12-1 cumulative return (sum of the window's simple returns).
    pub raw_mom: f64,
    /// Trailing annualised realized volatility.
    pub realized_vol: f64,
    /// `clamp(vol_target / realized_vol)`.
    pub vol_scale: f64,
    /// `raw_mom * vol_scale`.
    pub dynamic_mom: f64,
}

/// One symbol's residual-momentum row — the Python `ResidualMomentumSignal`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResidualMomentumSignal {
    /// Venue symbol.
    pub symbol: String,
    /// Cumulated residual over the 12-1 window.
    pub residual_mom: f64,
    /// Mean rolling beta.
    pub avg_beta: f64,
    /// Days that entered the cumulation.
    pub n_days: usize,
    /// 1-99 cross-sectional percentile (99 = strongest).
    pub rating: u32,
    /// `rating >= leader_pct`.
    pub is_leader: bool,
    /// `rating <= laggard_pct`.
    pub is_laggard: bool,
    /// Down-day residual sum, or `None` when it could not be measured.
    pub down_residual_mom: Option<f64>,
    /// Down-market sessions the partition saw.
    pub down_days_n: usize,
    /// 1-99 percentile inside the **down-day** cross-section, or `None`.
    pub down_rating: Option<u32>,
    /// `down_rating >= leader_pct` (false when unrated — never fabricated).
    pub is_counter_trend_leader: bool,
    /// `down_rating <= laggard_pct` (false when unrated).
    pub is_counter_trend_laggard: bool,
}

/// One symbol's dynamic-momentum row — the Python `DynamicMomentumSignal`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DynamicMomentumSignal {
    /// Venue symbol.
    pub symbol: String,
    /// 12-1 cumulative return.
    pub raw_mom: f64,
    /// Trailing annualised realized volatility.
    pub realized_vol: f64,
    /// `clamp(vol_target / realized_vol)`.
    pub vol_scale: f64,
    /// `raw_mom * vol_scale`.
    pub dynamic_mom: f64,
    /// 1-99 cross-sectional percentile of `dynamic_mom`.
    pub rating: u32,
    /// `rating >= leader_pct`.
    pub is_leader: bool,
    /// `rating <= laggard_pct`.
    pub is_laggard: bool,
}

/// The residual-momentum cross-section, in the caller's symbol order.
///
/// Stands in for the Python `dict[str, ResidualMomentumSignal]`, whose insertion
/// order was the input order; a vector keeps that determinism.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ResidualMomentumMap {
    rows: Vec<ResidualMomentumSignal>,
}

impl ResidualMomentumMap {
    /// The row for `symbol`, or `None` when it was excluded.
    pub fn get(&self, symbol: &str) -> Option<&ResidualMomentumSignal> {
        self.rows.iter().find(|r| r.symbol == symbol)
    }
    /// Every row, input order preserved.
    pub fn signals(&self) -> &[ResidualMomentumSignal] {
        &self.rows
    }
    /// Number of ranked symbols.
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// Whether the cross-section produced nothing.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// The dynamic-momentum cross-section, in the caller's symbol order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DynamicMomentumMap {
    rows: Vec<DynamicMomentumSignal>,
}

impl DynamicMomentumMap {
    /// The row for `symbol`, or `None` when it was excluded.
    pub fn get(&self, symbol: &str) -> Option<&DynamicMomentumSignal> {
        self.rows.iter().find(|r| r.symbol == symbol)
    }
    /// Every row, input order preserved.
    pub fn signals(&self) -> &[DynamicMomentumSignal] {
        &self.rows
    }
    /// Number of ranked symbols.
    pub fn len(&self) -> usize {
        self.rows.len()
    }
    /// Whether the cross-section produced nothing.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// Short-window market-risk summary — the Python `MarketRiskSignal`.
///
/// `beta` here **includes** the last observation, unlike the causal rolling beta
/// the residual factor uses: the point is to report today's sensitivity, and no
/// derived signal consumes it, so no look-ahead is created.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MarketRiskSignal {
    /// Slope against the market.
    pub beta: f64,
    /// Intercept.
    pub alpha: f64,
    /// Finite pairs the regression consumed.
    pub sample: usize,
    /// Returns in the window the regression was offered.
    pub window_days: usize,
    /// Annualised realized volatility of the stock, or `None`.
    pub realized_vol_annual: Option<f64>,
    /// Annualised volatility of the regression residuals, or `None`.
    pub residual_vol_annual: Option<f64>,
}

// ── primitives ───────────────────────────────────────────────────────────────

/// The one scale shared by `closes`, or `Ok(None)` when the slice is empty.
///
/// A mixed slice is [`KernelError::MixedScale`], never silently normalized —
/// the same boundary check [`crate::indicators`] and [`crate::regime`] make.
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

/// Simple daily returns `r_t = close_t / close_{t-1} - 1` (Python `_pct_changes`).
///
/// A non-positive or non-finite base yields `NaN` **in place**, never a dropped
/// element: the caller's windows are positional, so removing a day would shift
/// every later value by one slot. Downstream code skips the NaN explicitly.
///
/// # Errors
///
/// [`KernelError::MixedScale`] when the series mixes price scales.
pub fn pct_changes(closes: &[Price]) -> Result<Vec<f64>, KernelError> {
    single_scale(closes)?;
    let values: Vec<f64> = closes.iter().map(|c| to_f64(*c)).collect();
    Ok(pct_changes_f64(&values))
}

/// [`pct_changes`] on already-converted statistics inputs.
fn pct_changes_f64(closes: &[f64]) -> Vec<f64> {
    let mut out: Vec<f64> = Vec::with_capacity(closes.len().saturating_sub(1));
    for i in 1..closes.len() {
        let prev = closes[i - 1];
        let cur = closes[i];
        if !(prev.is_finite() && cur.is_finite()) || prev <= 0.0 {
            out.push(f64::NAN);
            continue;
        }
        out.push(cur / prev - 1.0);
    }
    out
}

/// Sample standard deviation of the finite returns, annualised by `sqrt(252)`
/// (Python `_annualized_std`).
///
/// `None` when fewer than `min_obs` finite returns survive, when fewer than two
/// do (the `n - 1` denominator), or when the result is not finite. Non-finite
/// entries are dropped here — unlike [`pct_changes`], this is a pure dispersion
/// statistic with no positional meaning.
///
/// The mean and the squared-deviation sum both go through `py_sum`, because
/// the Python original spells them `sum(vals) / n` and
/// `sum((r - mean) ** 2 …) / (n - 1)` with the builtin `sum()`.
pub fn annualized_std(returns: &[f64], min_obs: usize) -> Option<f64> {
    let vals: Vec<f64> = returns.iter().copied().filter(|r| r.is_finite()).collect();
    let n = vals.len();
    if n < min_obs || n < 2 {
        return None;
    }
    let mean = py_sum(&vals) / n as f64;
    let mut sq = PySum::new();
    for v in &vals {
        sq.push((*v - mean) * (*v - mean));
    }
    let var = sq.finish() / (n - 1) as f64;
    if var < 0.0 {
        return None;
    }
    let std = var.sqrt() * TRADING_DAYS_PER_YEAR.sqrt();
    if std.is_finite() { Some(std) } else { None }
}

/// Cross-sectional percentile of `value` inside `distribution`, as 1-99
/// (Python `_percentile_rank`).
///
/// Self-inclusive: the share of the distribution at or below `value`, times 99,
/// rounded with Python's **banker's rounding** and clamped into `[1, 99]`. An
/// empty distribution scores the neutral 50, exactly as the original does.
///
/// This is `rs_rating._percentile_rank`'s convention, deliberately *not*
/// [`crate::regime::percentile_rank`]'s mid-rank 0-100 convention: ties score at
/// the top here and in the middle there, and the two must not be confused.
pub fn percentile_rank(value: f64, distribution: &[f64]) -> u32 {
    if distribution.is_empty() {
        return 50;
    }
    let n = distribution.len();
    let below = distribution.iter().filter(|v| **v <= value).count();
    let rating = (below as f64 / n as f64 * 99.0).round_ties_even();
    if rating < 1.0 {
        1
    } else if rating > 99.0 {
        99
    } else {
        rating as u32
    }
}

// ── calendar alignment ───────────────────────────────────────────────────────

/// Projects every symbol onto the benchmark's trading-date spine (Python
/// `date_align`).
///
/// Residual momentum regresses stock returns on market returns, so both series
/// must live on the **same calendar**. The benchmark's own dates are that
/// calendar. On a date the symbol traded, its close is used; on a halted or
/// missing date its last known close is carried forward (a zero return that day,
/// paired with the market's real return on the same date). A symbol with a
/// **leading gap** — no close at or before the spine's first date — is dropped
/// rather than given a fabricated opening price. Dates the symbol has but the
/// spine does not are ignored, so they cannot shift later values by a slot.
///
/// Sample floors and dispersion guards are the downstream compute functions'
/// contract, not this one's.
///
/// # Errors
///
/// [`KernelError::MixedScale`] when the benchmark or one symbol mixes price
/// scales, and [`KernelError::InvalidParameter`] on a repeated symbol — a
/// duplicate would double-count one instrument in the cross-section, which the
/// Python `Mapping` made impossible by construction.
pub fn date_align(
    symbol_to_dated: &[DatedCloses],
    benchmark_dated: &BTreeMap<NaiveDate, Price>,
) -> Result<AlignedCloses, KernelError> {
    let market: Vec<Price> = benchmark_dated.values().copied().collect();
    single_scale(&market)?;

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut symbols: Vec<SymbolCloses> = Vec::with_capacity(symbol_to_dated.len());
    for series in symbol_to_dated {
        if !seen.insert(series.symbol.as_str()) {
            return Err(KernelError::InvalidParameter {
                name: "symbol_to_dated",
                reason: format!("duplicate symbol {}", series.symbol),
            });
        }
        let values: Vec<Price> = series.closes.values().copied().collect();
        single_scale(&values)?;

        let mut closes: Vec<Price> = Vec::with_capacity(market.len());
        let mut last: Option<Price> = None;
        let mut leading_gap = false;
        for day in benchmark_dated.keys() {
            if let Some(p) = series.closes.get(day) {
                last = Some(*p);
            }
            match last {
                // The spine starts before this symbol's first trade.
                None => {
                    leading_gap = true;
                    break;
                }
                // Carry-forward on a halted date: a 0-return against the market.
                Some(p) => closes.push(p),
            }
        }
        if !leading_gap && closes.len() == market.len() {
            symbols.push(SymbolCloses {
                symbol: series.symbol.clone(),
                closes,
            });
        }
    }
    Ok(AlignedCloses { symbols, market })
}

// ── regression ───────────────────────────────────────────────────────────────

/// One window's OLS of `y` on `x` (Python `_ols_alpha_beta`).
///
/// Non-finite pairs are dropped before the fit. `Ok(None)` when the surviving
/// sample is below `min_obs`, when the **sum** of squared deviations of `x` is
/// at or below `1e-12` (a degenerate regressor), or when the fit itself comes
/// out non-finite — never a fabricated slope.
///
/// The `1e-12` cut is against the sum, not the variance, exactly as in Python;
/// dividing by `m` first would move the boundary with the sample size.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `y` and `x` differ in length (Python's
/// `zip(..., strict=True)` `ValueError`) or when no finite pair survives — the
/// case where Python divides by `m == 0` and raises `ZeroDivisionError`.
pub fn ols_alpha_beta(
    y_window: &[f64],
    x_window: &[f64],
    min_obs: usize,
) -> Result<Option<OlsFit>, KernelError> {
    if y_window.len() != x_window.len() {
        return Err(KernelError::InvalidParameter {
            name: "y_window",
            reason: format!(
                "y_window and x_window must be the same length, got {} and {}",
                y_window.len(),
                x_window.len()
            ),
        });
    }
    let pairs: Vec<(f64, f64)> = y_window
        .iter()
        .zip(x_window.iter())
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .map(|(a, b)| (*a, *b))
        .collect();
    let m = pairs.len();
    if m < min_obs {
        return Ok(None);
    }
    if m == 0 {
        return Err(KernelError::InvalidParameter {
            name: "min_obs",
            reason: "an empty sample cannot be regressed".to_string(),
        });
    }
    // Four separate `sum(...)` calls in Python, so four separate compensated
    // accumulators here; merging them into one pass would not change the
    // per-accumulator sequence, but keeping them apart keeps the diff readable.
    let mut sum_x = PySum::new();
    let mut sum_y = PySum::new();
    for (a, b) in &pairs {
        sum_y.push(*a);
        sum_x.push(*b);
    }
    let mean_x = sum_x.finish() / m as f64;
    let mean_y = sum_y.finish() / m as f64;
    let mut var_acc = PySum::new();
    for (_, b) in &pairs {
        var_acc.push((*b - mean_x) * (*b - mean_x));
    }
    let var_x = var_acc.finish();
    if var_x <= 1e-12 {
        return Ok(None);
    }
    let mut cov_acc = PySum::new();
    for (a, b) in &pairs {
        cov_acc.push((*b - mean_x) * (*a - mean_y));
    }
    let cov_xy = cov_acc.finish();
    let beta = cov_xy / var_x;
    let alpha = mean_y - beta * mean_x;
    if !(alpha.is_finite() && beta.is_finite()) {
        return Ok(None);
    }
    Ok(Some(OlsFit {
        alpha,
        beta,
        sample: m,
    }))
}

/// Causal rolling OLS (Python `_rolling_ols_beta`): at each `t`, regress `y` on
/// `x` over `[t - window, t)`.
///
/// `beta_t` reads only observations **strictly before** `t`, which is both the
/// no-look-ahead guarantee and the fix against in-sample beta leakage. The
/// output is aligned to the inputs: entries below `window`, and windows whose
/// regressor degenerates, are `None`, and the caller skips that day's residual.
///
/// # Errors
///
/// Propagates [`ols_alpha_beta`]'s refusals; the equal-length branch cannot fire
/// here because both windows are cut from the same index range.
pub fn rolling_beta(
    y_returns: &[f64],
    x_returns: &[f64],
    window: usize,
    min_obs: usize,
) -> Result<Vec<Option<OlsFit>>, KernelError> {
    let n = y_returns.len().min(x_returns.len());
    let mut out: Vec<Option<OlsFit>> = vec![None; n];
    // `n < window + 1`, written to keep `window == usize::MAX` from overflowing.
    if n <= window {
        return Ok(out);
    }
    for t in window..n {
        out[t] = ols_alpha_beta(
            &y_returns[t - window..t],
            &x_returns[t - window..t],
            min_obs,
        )?;
    }
    Ok(out)
}

// ── residual momentum ────────────────────────────────────────────────────────

/// Residual momentum 12-1 for one stock against the market, plus the down-day
/// partition (Python `compute_residual_momentum_value`).
///
/// Both series are oldest-first completed closes and are aligned by **trailing
/// length**: the caller guarantees they come from one fetch window and end on
/// the same session ([`date_align`] is how that is normally arranged).
///
/// `Ok(None)` — honestly insufficient — when the history is shorter than
/// `lookback + skip + beta_window + 2`, when the 12-1 window is shorter than
/// `min_residual_days`, when too few residuals survive, or when a resulting
/// statistic is non-finite.
///
/// The down-day partition is the *same* residual series filtered once more to
/// sessions with `r_m < 0`; because the residual is already beta-hedged it
/// carries no low-beta bias. It cannot change the full-window numbers, which
/// come out of the same single loop.
///
/// # Errors
///
/// [`KernelError::MixedScale`] on a mixed-scale series, [`KernelError::Overflow`]
/// when the window parameters do not fit in a `usize`, and whatever
/// [`rolling_beta`] refuses.
pub fn compute_residual_momentum_value(
    stock_closes: &[Price],
    market_closes: &[Price],
    params: ResidualMomentumParams,
) -> Result<Option<ResidualMomentumValue>, KernelError> {
    let p = params;
    single_scale(stock_closes)?;
    single_scale(market_closes)?;

    // Align by trailing length so both series share the same recent sessions.
    let n = stock_closes.len().min(market_closes.len());
    let windows = p
        .lookback_days
        .checked_add(p.skip_days)
        .and_then(|v| v.checked_add(p.beta_window))
        .ok_or(KernelError::Overflow)?;
    let need = windows.checked_add(2).ok_or(KernelError::Overflow)?;
    if n < need {
        return Ok(None);
    }
    let s: Vec<f64> = stock_closes[stock_closes.len() - n..]
        .iter()
        .map(|c| to_f64(*c))
        .collect();
    let m: Vec<f64> = market_closes[market_closes.len() - n..]
        .iter()
        .map(|c| to_f64(*c))
        .collect();
    let r_s_all = pct_changes_f64(&s);
    let r_m_all = pct_changes_f64(&m);

    let nr = r_s_all.len().min(r_m_all.len());
    if nr < windows {
        return Ok(None);
    }
    let r_s = &r_s_all[r_s_all.len() - nr..];
    let r_m = &r_m_all[r_m_all.len() - nr..];

    // 12-1 window over RETURNS: skip the most recent `skip_days`, take the prior
    // `lookback_days`. `nr >= lookback + skip + beta_window` keeps this in range.
    let end_idx = nr - p.skip_days;
    let start_idx = end_idx.saturating_sub(p.lookback_days);
    if end_idx - start_idx < p.min_residual_days {
        return Ok(None);
    }

    // Rolling beta over the whole return series (causal); residuals only on the
    // 12-1 window.
    let betas_ab = rolling_beta(r_s, r_m, p.beta_window, p.min_beta_obs)?;

    let mut residuals: Vec<f64> = Vec::new();
    let mut betas: Vec<f64> = Vec::new();
    let mut down_residuals: Vec<f64> = Vec::new();
    for i in start_idx..end_idx {
        // `beta_t` not estimable (window or degenerate regressor) → skip this
        // day's residual entirely, as the Python original does.
        let Some(fit) = betas_ab[i] else { continue };
        let r_i = r_s[i];
        let r_mi = r_m[i];
        if !(r_i.is_finite() && r_mi.is_finite()) {
            continue;
        }
        let resid = r_i - (fit.alpha + fit.beta * r_mi);
        residuals.push(resid);
        betas.push(fit.beta);
        if r_mi < 0.0 {
            down_residuals.push(resid);
        }
    }
    if residuals.len() < p.min_residual_days || betas.is_empty() {
        return Ok(None);
    }
    let residual_mom = py_sum(&residuals);
    let avg_beta = py_sum(&betas) / betas.len() as f64;
    if !(residual_mom.is_finite() && avg_beta.is_finite()) {
        return Ok(None);
    }

    // Partition: below the sample floor, or a non-finite sum, is `None` — an
    // honest gap. `down_days_n` always reports the real count so a reader can
    // tell "too few down days" from "the sum blew up".
    let down_days_n = down_residuals.len();
    let mut down_residual_mom: Option<f64> = None;
    if down_days_n >= p.min_down_days {
        let down_sum = py_sum(&down_residuals);
        if down_sum.is_finite() {
            down_residual_mom = Some(down_sum);
        }
    }
    Ok(Some(ResidualMomentumValue {
        residual_mom,
        avg_beta,
        n_days: residuals.len(),
        down_residual_mom,
        down_days_n,
    }))
}

/// Cross-section of residual momentum (Python `compute_residual_momentum_map`).
///
/// Every symbol's value is computed, then the values are ranked into 1-99
/// percentiles. Symbols whose data was insufficient or degenerate are excluded
/// from **both** the distribution and the output — never injected as `None`. A
/// cross-section below `min_symbols`, or one with zero dispersion, produces an
/// empty table rather than fabricated leadership.
///
/// The down-day partition is a **second, independent** cross-section: only the
/// symbols that actually produced a `down_residual_mom` enter it, ranked by the
/// same percentile convention. If that sub-population is too small or has no
/// dispersion, only the down-day axis goes unrated (`down_rating = None`, both
/// COUNTER_TREND flags false) while the full-window axis is still reported — one
/// axis's gap never kills the other.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on a repeated symbol, plus whatever
/// [`compute_residual_momentum_value`] refuses for any member. A malformed
/// member fails the whole cross-section rather than being silently dropped: a
/// dropped symbol would change every other symbol's rank without saying so.
pub fn compute_residual_momentum_map(
    stock_closes: &[SymbolCloses],
    market_closes: &[Price],
    params: ResidualMomentumParams,
) -> Result<ResidualMomentumMap, KernelError> {
    let p = params;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut raw: Vec<(&str, ResidualMomentumValue)> = Vec::new();
    for series in stock_closes {
        if !seen.insert(series.symbol.as_str()) {
            return Err(KernelError::InvalidParameter {
                name: "stock_closes",
                reason: format!("duplicate symbol {}", series.symbol),
            });
        }
        let val = compute_residual_momentum_value(&series.closes, market_closes, p)?;
        if let Some(v) = val
            && v.residual_mom.is_finite()
        {
            raw.push((series.symbol.as_str(), v));
        }
    }
    if raw.len() < p.min_symbols {
        return Ok(ResidualMomentumMap::default());
    }
    let distribution: Vec<f64> = raw.iter().map(|(_, v)| v.residual_mom).collect();
    if max_of(&distribution) == min_of(&distribution) {
        // Zero cross-sectional dispersion → nothing to rank (honest).
        return Ok(ResidualMomentumMap::default());
    }
    // Down-day distribution = only the symbols that produced a value; a missing
    // one is never filled with 0, which would poison the distribution.
    let down_distribution: Vec<f64> = raw
        .iter()
        .filter_map(|(_, v)| v.down_residual_mom)
        .collect();
    let down_rankable = down_distribution.len() >= p.min_symbols
        && max_of(&down_distribution) != min_of(&down_distribution);

    let mut rows: Vec<ResidualMomentumSignal> = Vec::with_capacity(raw.len());
    for (sym, v) in &raw {
        let rating = percentile_rank(v.residual_mom, &distribution);
        let down_rating: Option<u32> = match (down_rankable, v.down_residual_mom) {
            (true, Some(d)) => Some(percentile_rank(d, &down_distribution)),
            _ => None,
        };
        rows.push(ResidualMomentumSignal {
            symbol: (*sym).to_string(),
            residual_mom: v.residual_mom,
            avg_beta: v.avg_beta,
            n_days: v.n_days,
            rating,
            is_leader: rating >= p.leader_pct,
            is_laggard: rating <= p.laggard_pct,
            down_residual_mom: v.down_residual_mom,
            down_days_n: v.down_days_n,
            down_rating,
            is_counter_trend_leader: down_rating.is_some_and(|r| r >= p.leader_pct),
            is_counter_trend_laggard: down_rating.is_some_and(|r| r <= p.laggard_pct),
        });
    }
    Ok(ResidualMomentumMap { rows })
}

// ── dynamic momentum ─────────────────────────────────────────────────────────

/// Volatility-scaled momentum for one stock (Python
/// `compute_dynamic_momentum_value`). Market-independent.
///
/// Raw 12-1 cumulative return (skipping the most recent `skip_days`), trailing
/// `vol_window` realized volatility with **no** skip applied (the latest vol is
/// the point), `vol_scale = clamp(vol_target / realized_vol)` and their product.
///
/// `Ok(None)` when the history is shorter than `skip + vol_window + 2`, when the
/// 12-1 window holds fewer than `min_window_returns` finite returns, when the
/// realized vol is unmeasurable or non-positive, or when any output is
/// non-finite.
///
/// # Errors
///
/// [`KernelError::MixedScale`] on a mixed-scale series, [`KernelError::Overflow`]
/// when the window parameters do not fit in a `usize`.
pub fn compute_dynamic_momentum_value(
    stock_closes: &[Price],
    params: DynamicMomentumParams,
) -> Result<Option<DynamicMomentumValue>, KernelError> {
    let p = params;
    single_scale(stock_closes)?;
    let closes: Vec<f64> = stock_closes.iter().map(|c| to_f64(*c)).collect();
    let rets = pct_changes_f64(&closes);
    let n = rets.len();
    let need = p
        .skip_days
        .checked_add(p.vol_window)
        .and_then(|v| v.checked_add(2))
        .ok_or(KernelError::Overflow)?;
    if n < need {
        return Ok(None);
    }

    // 12-1 window: skip the most recent `skip_days`, take the prior `lookback_days`.
    let end_idx = n - p.skip_days;
    let start_idx = end_idx.saturating_sub(p.lookback_days);
    let window_rets: Vec<f64> = rets[start_idx..end_idx]
        .iter()
        .copied()
        .filter(|r| r.is_finite())
        .collect();
    if window_rets.len() < p.min_window_returns {
        return Ok(None);
    }
    let raw_mom = py_sum(&window_rets);

    let Some(realized_vol) = annualized_std(&rets[n - p.vol_window..], p.min_window_returns) else {
        return Ok(None);
    };
    if realized_vol <= 0.0 {
        return Ok(None);
    }

    // Python's `max(lo, min(hi, x))` nesting, kept literally.
    let vol_scale = p
        .vol_scale_min
        .max(p.vol_scale_max.min(p.vol_target / realized_vol));
    let dynamic_mom = raw_mom * vol_scale;
    if ![raw_mom, realized_vol, vol_scale, dynamic_mom]
        .iter()
        .all(|v| v.is_finite())
    {
        return Ok(None);
    }
    Ok(Some(DynamicMomentumValue {
        raw_mom,
        realized_vol,
        vol_scale,
        dynamic_mom,
    }))
}

/// Cross-section of volatility-scaled momentum (Python
/// `compute_dynamic_momentum_map`), ranked on `dynamic_mom`.
///
/// Insufficient or degenerate symbols are excluded honestly; a cross-section
/// below `min_symbols` or with zero dispersion produces an empty table.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] on a repeated symbol, plus whatever
/// [`compute_dynamic_momentum_value`] refuses for any member.
pub fn compute_dynamic_momentum_map(
    stock_closes: &[SymbolCloses],
    params: DynamicMomentumParams,
) -> Result<DynamicMomentumMap, KernelError> {
    let p = params;
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let mut raw: Vec<(&str, DynamicMomentumValue)> = Vec::new();
    for series in stock_closes {
        if !seen.insert(series.symbol.as_str()) {
            return Err(KernelError::InvalidParameter {
                name: "stock_closes",
                reason: format!("duplicate symbol {}", series.symbol),
            });
        }
        let val = compute_dynamic_momentum_value(&series.closes, p)?;
        if let Some(v) = val
            && v.dynamic_mom.is_finite()
        {
            raw.push((series.symbol.as_str(), v));
        }
    }
    if raw.len() < p.min_symbols {
        return Ok(DynamicMomentumMap::default());
    }
    let distribution: Vec<f64> = raw.iter().map(|(_, v)| v.dynamic_mom).collect();
    if max_of(&distribution) == min_of(&distribution) {
        return Ok(DynamicMomentumMap::default());
    }
    let mut rows: Vec<DynamicMomentumSignal> = Vec::with_capacity(raw.len());
    for (sym, v) in &raw {
        let rating = percentile_rank(v.dynamic_mom, &distribution);
        rows.push(DynamicMomentumSignal {
            symbol: (*sym).to_string(),
            raw_mom: v.raw_mom,
            realized_vol: v.realized_vol,
            vol_scale: v.vol_scale,
            dynamic_mom: v.dynamic_mom,
            rating,
            is_leader: rating >= p.leader_pct,
            is_laggard: rating <= p.laggard_pct,
        });
    }
    Ok(DynamicMomentumMap { rows })
}

// ── market risk ──────────────────────────────────────────────────────────────

/// Beta, alpha and realized/residual volatility over a short trailing window
/// (Python `compute_market_risk`).
///
/// The two series must already be aligned to the **same trading days** — the
/// caller intersects the dates — because matching only the lengths lets a
/// holiday mismatch poison the beta. The volatility goes through
/// [`annualized_std`] and the regression through [`ols_alpha_beta`], so there is
/// exactly one implementation of each.
///
/// `Ok(None)` when fewer than `min_obs + 1` closes are available or the
/// regression declines to fit.
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `window < min_obs` or `min_obs < 2`
/// (Python's `ValueError`), [`KernelError::MixedScale`] on a mixed-scale series,
/// [`KernelError::Overflow`] when `min_obs + 1` does not fit in a `usize`.
pub fn compute_market_risk(
    stock_closes: &[Price],
    market_closes: &[Price],
    window: usize,
    min_obs: usize,
) -> Result<Option<MarketRiskSignal>, KernelError> {
    check_market_risk_params(window, min_obs)?;
    single_scale(stock_closes)?;
    single_scale(market_closes)?;
    let n = stock_closes.len().min(market_closes.len());
    let s: Vec<f64> = stock_closes[stock_closes.len() - n..]
        .iter()
        .map(|c| to_f64(*c))
        .collect();
    let m: Vec<f64> = market_closes[market_closes.len() - n..]
        .iter()
        .map(|c| to_f64(*c))
        .collect();
    compute_market_risk_f64(&s, &m, window, min_obs)
}

fn check_market_risk_params(window: usize, min_obs: usize) -> Result<(), KernelError> {
    if window < min_obs || min_obs < 2 {
        return Err(KernelError::InvalidParameter {
            name: "window",
            reason: format!("require window >= min_obs >= 2, got {window} and {min_obs}"),
        });
    }
    Ok(())
}

/// [`compute_market_risk`] on closes that are statistics already — the
/// capital-adjusted `D1` view's (`stock_analysis::daily_view`), whose factors
/// leave no tick grid to hold them on. The same arithmetic, the same refusals
/// (no scale check: there is no scale).
///
/// # Errors
///
/// [`KernelError::InvalidParameter`] when `window < min_obs` or `min_obs < 2`,
/// [`KernelError::Overflow`] when `min_obs + 1` does not fit in a `usize`.
pub fn compute_market_risk_f64(
    stock_closes: &[f64],
    market_closes: &[f64],
    window: usize,
    min_obs: usize,
) -> Result<Option<MarketRiskSignal>, KernelError> {
    check_market_risk_params(window, min_obs)?;
    let n = stock_closes.len().min(market_closes.len());
    if n < min_obs.checked_add(1).ok_or(KernelError::Overflow)? {
        return Ok(None);
    }
    let s = &stock_closes[stock_closes.len() - n..];
    let m = &market_closes[market_closes.len() - n..];
    let r_s_all = pct_changes_f64(s);
    let r_m_all = pct_changes_f64(m);
    let r_s = &r_s_all[r_s_all.len().saturating_sub(window)..];
    let r_m = &r_m_all[r_m_all.len().saturating_sub(window)..];

    let Some(fit) = ols_alpha_beta(r_s, r_m, min_obs)? else {
        return Ok(None);
    };
    let residuals: Vec<f64> = r_s
        .iter()
        .zip(r_m.iter())
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .map(|(a, b)| *a - (fit.alpha + fit.beta * *b))
        .collect();
    Ok(Some(MarketRiskSignal {
        beta: fit.beta,
        alpha: fit.alpha,
        sample: fit.sample,
        window_days: r_s.len(),
        realized_vol_annual: annualized_std(r_s, min_obs),
        residual_vol_annual: annualized_std(&residuals, min_obs),
    }))
}

// ── helpers ──────────────────────────────────────────────────────────────────

/// CPython's builtin `sum()` over floats, as an accumulator.
///
/// Since 3.12 (`bltinmodule.c`, `builtin_sum_impl`) CPython does **not** add
/// floats left to right: it runs Neumaier's improved Kahan-Babuška compensated
/// summation, carrying a separate error term and folding it in at the end. The
/// start value is the integer `0`, so the first element is added plainly and the
/// compensation only begins with the second. Measured on 3.12.10, a naive Rust
/// loop over a 252-day residual cumulation differed from Python in the last
/// 1-2 ulps; this reproduces `sum()` exactly instead.
///
/// [`crate::quant::numeric::fsum`] is *not* a substitute: that is `math.fsum`,
/// an exact Shewchuk expansion, which the Python original never calls and which
/// rounds differently from the compensated sum in the general case.
#[derive(Clone, Copy, Debug)]
struct PySum {
    started: bool,
    total: f64,
    comp: f64,
}

impl PySum {
    /// A fresh accumulator, equivalent to `sum(iterable)`'s implicit `0` start.
    const fn new() -> PySum {
        PySum {
            started: false,
            total: 0.0,
            comp: 0.0,
        }
    }

    /// Adds one term.
    fn push(&mut self, x: f64) {
        if !self.started {
            // CPython's int → float transition: `(double)0 + x`.
            self.started = true;
            self.total = 0.0 + x;
            return;
        }
        let t = self.total + x;
        if self.total.abs() >= x.abs() {
            self.comp += (self.total - t) + x;
        } else {
            self.comp += (x - t) + self.total;
        }
        self.total = t;
    }

    /// Folds the compensation in and returns the sum.
    ///
    /// The `comp != 0 && comp.is_finite()` guard is CPython's, and it is
    /// load-bearing: it keeps the sign of a negative result and stops the
    /// compensation from turning an infinite sum into a `NaN`.
    fn finish(self) -> f64 {
        if self.comp != 0.0 && self.comp.is_finite() {
            self.total + self.comp
        } else {
            self.total
        }
    }
}

/// [`PySum`] over a whole slice — Python's `sum(values)`.
///
/// An empty slice gives `0.0`, matching `sum([]) == 0`.
fn py_sum(values: &[f64]) -> f64 {
    let mut acc = PySum::new();
    for v in values {
        acc.push(*v);
    }
    acc.finish()
}

/// `max()` over a non-empty slice of **finite** values.
///
/// Every caller filtered non-finite values out already, so the seed can be
/// `NEG_INFINITY` without a NaN ever reaching the comparison.
fn max_of(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::NEG_INFINITY, f64::max)
}

/// `min()` over a non-empty slice of finite values (see [`max_of`]).
fn min_of(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::INFINITY, f64::min)
}
