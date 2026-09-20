//! Market regime kernels — the Rust port of `stockbot/market_data/market_regime.py`.
//!
//! Four independent classifications over one index's completed daily bars, plus
//! the market-wide investor-flow classification:
//!
//! * [`compute_trend_state`] — long anchor (SMA200 / 63d / Donchian / ADX) vote;
//! * [`compute_market_posture`] — long trend x short direction behaviour label;
//! * [`compute_volatility_state`] — realized-vol percentile, with a KOSPI-only
//!   absolute fallback;
//! * [`compute_composite_regime`] — the `trend_vol` cohort label;
//! * [`compute_kr_flow_state`] — foreign/institution net-buy z-score.
//!
//! Semantics are carried over unchanged, down to operation order: every sum is
//! accumulated left to right, every variance uses the same `ddof`, and every
//! "insufficient / degenerate" branch stays an honest `None` instead of a
//! fabricated `0` or a neutral label. What Python spelled as a bare string
//! (`"bull"`, `"panic"`, `"foreign_distrib"`, ...) is an enum here; the literals
//! survive byte-identically in [`TrendState::code`] and friends, which is the one
//! place they exist.
//!
//! Float discipline: prices arrive as integer ticks ([`Bar`]) and are converted
//! once through [`to_f64`] because every output of this module is a *statistic*
//! (a percentage, a percentile, a z-score) — never a price. The Python
//! `_bar_ok` finite/coherence gate is therefore mostly a type guarantee here; see
//! [`bar_ok`] for the one check that survives.
//!
//! Sources: `stockbot/market_data/market_regime.py`, `plan/impl/IMP-20-KERNEL.md`.

use serde::{Deserialize, Serialize};
use stock_domain::error::DomainError;
use stock_domain::numeric::Price;

use crate::bar::{Bar, check_series, to_f64};
use crate::error::KernelError;
use crate::indicators::wilder_atr;

// ───────────────────────────────── constants ─────────────────────────────────
// Python module constants, value for value. They are thresholds for *labels*,
// never gates on an order path, so they live as consts rather than env.

/// `_MIN_TREND_BARS` — SMA200 + ret63(`close[-64]`) + slope20 needs 264 bars.
pub const MIN_TREND_BARS: usize = 264;
/// `_MA200_DIST_TH` — |close/SMA200 - 1| in % above which the vote fires.
pub const MA200_DIST_TH: f64 = 1.0;
/// `_MA50_200_TH` — SMA50 vs SMA200 spread threshold, %.
pub const MA50_200_TH: f64 = 0.5;
/// `_SLOPE_TH` — 20-bar SMA200 slope threshold, %.
pub const SLOPE_TH: f64 = 0.5;
/// `_RET63_TH` — 63-bar return threshold, %.
pub const RET63_TH: f64 = 3.0;
/// `_DONCH_HI` — Donchian(60) position above which the vote is +1.
pub const DONCH_HI: f64 = 0.66;
/// `_DONCH_LO` — Donchian(60) position below which the vote is -1.
pub const DONCH_LO: f64 = 0.34;
/// `_ADX_TREND_MIN` — ADX(14) below this means "no trend strength".
pub const ADX_TREND_MIN: f64 = 20.0;
/// ADX period used by [`compute_trend_state`].
pub const TREND_ADX_PERIOD: usize = 14;
/// Donchian window used by [`compute_trend_state`].
pub const TREND_DONCHIAN_WINDOW: usize = 60;

/// `_MIN_POSTURE_BARS` — 60-day high + MA20 + 20-day return.
pub const MIN_POSTURE_BARS: usize = 61;
/// `_POSTURE_RET20_DOWN` — 20-day return (%) at or below this is a short-term drop.
pub const POSTURE_RET20_DOWN: f64 = -10.0;
/// `_POSTURE_DD60_DOWN` — drawdown (%) from the 60-day high marking a deep correction.
pub const POSTURE_DD60_DOWN: f64 = -15.0;
/// `_POSTURE_RET20_UP` — 20-day return (%) at or above this, plus price over MA20.
pub const POSTURE_RET20_UP: f64 = 5.0;

/// Trading days per year behind `_ANNUALIZE = math.sqrt(252.0)`.
pub const ANNUALIZATION_TRADING_DAYS: f64 = 252.0;
/// `_MIN_VOL_BARS` — rv60 needs 60 log-returns, i.e. 61 closes.
pub const MIN_VOL_BARS: usize = 61;
/// `_MIN_HISTORY_PCTILE` — rv20 samples (~1 year) before the percentile rule activates.
pub const MIN_HISTORY_PCTILE: usize = 252;
/// `_VOV_WINDOW` — vol-of-vol z-score lookback.
pub const VOV_WINDOW: usize = 20;
/// `_RV_KOSPI_ABS` — `(calm, normal, elevated)` absolute rv20 cuts, KOSPI only.
pub const RV_KOSPI_ABS: (f64, f64, f64) = (12.0, 22.0, 35.0);
/// Realized-vol window behind `rv20`.
pub const RV_SHORT_WINDOW: usize = 20;
/// Realized-vol window behind `rv60`.
pub const RV_LONG_WINDOW: usize = 60;
/// ATR period used by [`compute_volatility_state`].
pub const VOL_ATR_PERIOD: usize = 14;
/// Zero-dispersion guard on the rv/ATR percentile series (`max - min > 1e-9`).
pub const PCTILE_DISPERSION_EPS: f64 = 1e-9;
/// Zero-dispersion guard on a standard deviation (`> 1e-12`).
pub const STDDEV_EPS: f64 = 1e-12;

/// `_KR_FLOW_WINDOW` — investor-flow z-score lookback (inclusive of today).
pub const KR_FLOW_WINDOW: usize = 20;
/// `_KR_FLOW_Z_THRESHOLD` — |z| at or beyond which flow is accumulation/distribution.
pub const KR_FLOW_Z_THRESHOLD: f64 = 1.0;
/// Short cumulative-flow window reported in [`KrFlowMetrics::foreign_cum5_krw`].
pub const KR_FLOW_CUM_SHORT: usize = 5;
/// Long cumulative-flow window reported in [`KrFlowMetrics::foreign_cum20_krw`].
pub const KR_FLOW_CUM_LONG: usize = 20;

// ─────────────────────────────────── enums ───────────────────────────────────

/// Long-horizon trend label — Python `"bull" | "sideways" | "bear"`.
///
/// `code()` is the byte-identical contract string; serde round-trips through it
/// (pinned by a test), so a serialized regime stays readable by the Python side.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrendState {
    /// Vote >= +3 with ADX(14) >= 20.
    #[serde(rename = "bull")]
    Bull,
    /// Everything else, including "trend too weak to call".
    #[serde(rename = "sideways")]
    Sideways,
    /// Vote <= -3 with ADX(14) >= 20.
    #[serde(rename = "bear")]
    Bear,
}

impl TrendState {
    /// Every variant, in declaration order.
    pub const ALL: [TrendState; 3] = [TrendState::Bull, TrendState::Sideways, TrendState::Bear];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            TrendState::Bull => "bull",
            TrendState::Sideways => "sideways",
            TrendState::Bear => "bear",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<TrendState, KernelError> {
        match code {
            "bull" => Ok(TrendState::Bull),
            "sideways" => Ok(TrendState::Sideways),
            "bear" => Ok(TrendState::Bear),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }
}

/// Short-horizon direction — Python `PostureMetrics.short_state`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShortState {
    /// 20-day return >= +5% while price is above MA20.
    #[serde(rename = "up")]
    Up,
    /// 20-day return <= -10%, or 60-day drawdown <= -15%.
    #[serde(rename = "down")]
    Down,
    /// Neither.
    #[serde(rename = "flat")]
    Flat,
}

impl ShortState {
    /// Every variant, in declaration order.
    pub const ALL: [ShortState; 3] = [ShortState::Up, ShortState::Down, ShortState::Flat];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            ShortState::Up => "up",
            ShortState::Down => "down",
            ShortState::Flat => "flat",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<ShortState, KernelError> {
        match code {
            "up" => Ok(ShortState::Up),
            "down" => Ok(ShortState::Down),
            "flat" => Ok(ShortState::Flat),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }
}

/// Behaviour label from (long trend x short direction) — Python `_POSTURE_MATRIX`
/// values. Display/briefing only; it is never a ranking or entry gate.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Posture {
    /// bull + down — long trend alive, short drop: wait at support, do not chase.
    #[serde(rename = "correction_in_uptrend")]
    CorrectionInUptrend,
    /// bull + up — trend running.
    #[serde(rename = "uptrend_run")]
    UptrendRun,
    /// bull + flat — pause inside the trend.
    #[serde(rename = "uptrend_pause")]
    UptrendPause,
    /// bear + down — downtrend in progress.
    #[serde(rename = "downtrend")]
    Downtrend,
    /// bear + up — bounce inside a downtrend.
    #[serde(rename = "bear_rally")]
    BearRally,
    /// bear + flat — base building.
    #[serde(rename = "basing_watch")]
    BasingWatch,
    /// sideways + down.
    #[serde(rename = "range_break_down_watch")]
    RangeBreakDownWatch,
    /// sideways + up.
    #[serde(rename = "range_break_up_watch")]
    RangeBreakUpWatch,
    /// sideways + flat.
    #[serde(rename = "range")]
    Range,
}

impl Posture {
    /// Every variant, in declaration order.
    pub const ALL: [Posture; 9] = [
        Posture::CorrectionInUptrend,
        Posture::UptrendRun,
        Posture::UptrendPause,
        Posture::Downtrend,
        Posture::BearRally,
        Posture::BasingWatch,
        Posture::RangeBreakDownWatch,
        Posture::RangeBreakUpWatch,
        Posture::Range,
    ];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            Posture::CorrectionInUptrend => "correction_in_uptrend",
            Posture::UptrendRun => "uptrend_run",
            Posture::UptrendPause => "uptrend_pause",
            Posture::Downtrend => "downtrend",
            Posture::BearRally => "bear_rally",
            Posture::BasingWatch => "basing_watch",
            Posture::RangeBreakDownWatch => "range_break_down_watch",
            Posture::RangeBreakUpWatch => "range_break_up_watch",
            Posture::Range => "range",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<Posture, KernelError> {
        match code {
            "correction_in_uptrend" => Ok(Posture::CorrectionInUptrend),
            "uptrend_run" => Ok(Posture::UptrendRun),
            "uptrend_pause" => Ok(Posture::UptrendPause),
            "downtrend" => Ok(Posture::Downtrend),
            "bear_rally" => Ok(Posture::BearRally),
            "basing_watch" => Ok(Posture::BasingWatch),
            "range_break_down_watch" => Ok(Posture::RangeBreakDownWatch),
            "range_break_up_watch" => Ok(Posture::RangeBreakUpWatch),
            "range" => Ok(Posture::Range),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }

    /// The `_POSTURE_MATRIX` lookup, as a compiler-checked total table.
    ///
    /// Python stored the nine pairs in a `dict` and indexed it with
    /// `_POSTURE_MATRIX[(trend_state, short)]`, which raises `KeyError` on a hole.
    /// A `const` array here would need a fallible linear scan and therefore an
    /// `unwrap` at the call site (forbidden, `IMP-CODE-RULES.md` §10); an
    /// exhaustive `match` is the same table with the hole made impossible at
    /// compile time.
    pub const fn of(trend: TrendState, short: ShortState) -> Posture {
        match (trend, short) {
            (TrendState::Bull, ShortState::Down) => Posture::CorrectionInUptrend,
            (TrendState::Bull, ShortState::Up) => Posture::UptrendRun,
            (TrendState::Bull, ShortState::Flat) => Posture::UptrendPause,
            (TrendState::Bear, ShortState::Down) => Posture::Downtrend,
            (TrendState::Bear, ShortState::Up) => Posture::BearRally,
            (TrendState::Bear, ShortState::Flat) => Posture::BasingWatch,
            (TrendState::Sideways, ShortState::Down) => Posture::RangeBreakDownWatch,
            (TrendState::Sideways, ShortState::Up) => Posture::RangeBreakUpWatch,
            (TrendState::Sideways, ShortState::Flat) => Posture::Range,
        }
    }
}

/// Volatility label — Python `"calm" | "normal" | "elevated" | "panic"`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VolatilityState {
    /// rv percentile <= 20 and (no ATR percentile, or ATR percentile <= 30).
    #[serde(rename = "calm")]
    Calm,
    /// Neither calm nor elevated nor panic.
    #[serde(rename = "normal")]
    Normal,
    /// rv percentile >= 75, or ATR percentile >= 80.
    #[serde(rename = "elevated")]
    Elevated,
    /// rv percentile >= 95, or vol-of-vol z >= 2 with rv percentile >= 75.
    #[serde(rename = "panic")]
    Panic,
}

impl VolatilityState {
    /// Every variant, in declaration order.
    pub const ALL: [VolatilityState; 4] = [
        VolatilityState::Calm,
        VolatilityState::Normal,
        VolatilityState::Elevated,
        VolatilityState::Panic,
    ];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            VolatilityState::Calm => "calm",
            VolatilityState::Normal => "normal",
            VolatilityState::Elevated => "elevated",
            VolatilityState::Panic => "panic",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<VolatilityState, KernelError> {
        match code {
            "calm" => Ok(VolatilityState::Calm),
            "normal" => Ok(VolatilityState::Normal),
            "elevated" => Ok(VolatilityState::Elevated),
            "panic" => Ok(VolatilityState::Panic),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }
}

/// KR investor-flow label — Python `"foreign_accum" | "foreign_distrib" | "neutral"`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FlowState {
    /// Foreign net-buy z >= +threshold.
    #[serde(rename = "foreign_accum")]
    ForeignAccum,
    /// Foreign net-buy z <= -threshold.
    #[serde(rename = "foreign_distrib")]
    ForeignDistrib,
    /// In between.
    #[serde(rename = "neutral")]
    Neutral,
}

impl FlowState {
    /// Every variant, in declaration order.
    pub const ALL: [FlowState; 3] = [
        FlowState::ForeignAccum,
        FlowState::ForeignDistrib,
        FlowState::Neutral,
    ];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            FlowState::ForeignAccum => "foreign_accum",
            FlowState::ForeignDistrib => "foreign_distrib",
            FlowState::Neutral => "neutral",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<FlowState, KernelError> {
        match code {
            "foreign_accum" => Ok(FlowState::ForeignAccum),
            "foreign_distrib" => Ok(FlowState::ForeignDistrib),
            "neutral" => Ok(FlowState::Neutral),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }
}

/// Index board whose absolute-volatility fallback applies — Python `_VALID_BOARDS`.
///
/// Python raised `ValueError` for anything else; here the type makes an invalid
/// board unrepresentable, so that refusal has no runtime equivalent.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Board {
    /// KOSPI — absolute rv20 cuts allowed when percentile history is short.
    #[serde(rename = "KOSPI")]
    Kospi,
    /// KOSDAQ — structurally high volatility, so absolute cuts are refused.
    #[serde(rename = "KOSDAQ")]
    Kosdaq,
}

impl Board {
    /// Every variant, in declaration order.
    pub const ALL: [Board; 2] = [Board::Kospi, Board::Kosdaq];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            Board::Kospi => "KOSPI",
            Board::Kosdaq => "KOSDAQ",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<Board, KernelError> {
        match code {
            "KOSPI" => Ok(Board::Kospi),
            "KOSDAQ" => Ok(Board::Kosdaq),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }
}

/// An axis that demoted `bull` to `sideways` — Python `effective_demote_axes` items.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DemoteAxis {
    /// Elevated/panic volatility.
    #[serde(rename = "vol")]
    Vol,
    /// Foreign distribution.
    #[serde(rename = "flow")]
    Flow,
}

impl DemoteAxis {
    /// Every variant, in declaration order.
    pub const ALL: [DemoteAxis; 2] = [DemoteAxis::Vol, DemoteAxis::Flow];

    /// Stable contract string, identical to the Python literal.
    pub const fn code(self) -> &'static str {
        match self {
            DemoteAxis::Vol => "vol",
            DemoteAxis::Flow => "flow",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<DemoteAxis, KernelError> {
        match code {
            "vol" => Ok(DemoteAxis::Vol),
            "flow" => Ok(DemoteAxis::Flow),
            other => Err(DomainError::UnknownCode(other.to_string()).into()),
        }
    }
}

// ───────────────────────────────── demote table ──────────────────────────────

/// Volatility states that demote `bull` to `sideways` (`effective_demote_axes`).
pub const DEMOTE_VOL_STATES: [VolatilityState; 2] =
    [VolatilityState::Elevated, VolatilityState::Panic];
/// The single flow state that demotes `bull` to `sideways`.
pub const DEMOTE_FLOW_STATE: FlowState = FlowState::ForeignDistrib;

// ──────────────────────────────── metric structs ─────────────────────────────
// Plain value objects, exactly like the frozen Python dataclasses: they carry
// frozen provenance for forward measurement and enforce no invariant of their
// own, so the fields stay public and constructible by a test.

/// Raw inputs behind [`compute_trend_state`]; `None` = not computable.
///
/// Field names match the Python `to_dict()` keys, so serde output is the same
/// JSON object.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrendMetrics {
    /// `(close / SMA200 - 1) * 100`.
    pub ma200_dist_pct: Option<f64>,
    /// `(SMA50 / SMA200 - 1) * 100`.
    pub ma50_200_spread_pct: Option<f64>,
    /// `(SMA200 / SMA200 20 bars ago - 1) * 100`.
    pub ma200_slope_20d_pct: Option<f64>,
    /// `(close / close[-64] - 1) * 100`.
    pub ret_63d_pct: Option<f64>,
    /// `(close - low60) / (high60 - low60)`.
    pub donchian_60_pos: Option<f64>,
    /// Wilder ADX(14) — trend strength, not direction.
    pub adx_14: Option<f64>,
    /// Sum of the five `vote_one` contributions, in `[-5, 5]`.
    pub vote: i32,
}

/// Raw inputs behind [`compute_market_posture`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PostureMetrics {
    /// `(close / close[-21] - 1) * 100`.
    pub ret_20d_pct: Option<f64>,
    /// `(close / max(high) over the last 60 bars - 1) * 100`.
    pub dd_from_high_60d_pct: Option<f64>,
    /// `(close / MA20 - 1) * 100`.
    pub ma20_dist_pct: Option<f64>,
    /// `(close / MA50 - 1) * 100`.
    pub ma50_dist_pct: Option<f64>,
    /// Short-horizon direction this posture was built from.
    pub short_state: ShortState,
}

/// Raw inputs behind [`compute_volatility_state`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct VolMetrics {
    /// Annualized 20-day realized volatility, %.
    pub rv20_annual_pct: Option<f64>,
    /// Annualized 60-day realized volatility, %.
    pub rv60_annual_pct: Option<f64>,
    /// `ATR(14) / close * 100`.
    pub atr_pct: Option<f64>,
    /// Mid-rank percentile (0-100) of today's rv20 in its own history.
    pub rv20_percentile: Option<f64>,
    /// Mid-rank percentile (0-100) of today's ATR% in its own history.
    pub atr_percentile: Option<f64>,
    /// z-score of today's rv20 against the last 20 rv20 values.
    pub vol_of_vol_z: Option<f64>,
}

/// Raw inputs behind [`compute_kr_flow_state`].
///
/// The KRW amounts are `f64` because every one of them is a *statistic input* —
/// a z-score numerator or a reported sum for the briefing surface — never a
/// settlement, fee or reconciliation amount. `IMP-CODE-RULES.md` §3 bans `f64`
/// for the latter; keeping the Python `float` here is also what makes the
/// z-score bit-comparable against the original.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct KrFlowMetrics {
    /// Foreign net-buy z-score over the parameter window.
    pub foreign_net_z20: Option<f64>,
    /// Institution net-buy z-score over the same window.
    pub inst_net_z20: Option<f64>,
    /// Sum of the last 5 foreign net-buy values.
    pub foreign_cum5_krw: Option<f64>,
    /// Sum of the last 20 foreign net-buy values.
    pub foreign_cum20_krw: Option<f64>,
}

/// Window and threshold for [`compute_kr_flow_state`] — the Python keyword
/// arguments, validated once instead of on every call.
///
/// Fields are private so the `window >= 2` / finite-non-negative-threshold checks
/// (Python's inline `raise ValueError`) cannot be bypassed.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct KrFlowParams {
    window: usize,
    z_threshold: f64,
}

impl KrFlowParams {
    /// Builds parameters, refusing `window < 2` and a non-finite or negative
    /// threshold — the two `ValueError`s of the Python original.
    pub fn new(window: usize, z_threshold: f64) -> Result<KrFlowParams, KernelError> {
        if window < 2 {
            return Err(KernelError::InvalidParameter {
                name: "window",
                reason: format!("must be >= 2, got {window}"),
            });
        }
        if !z_threshold.is_finite() || z_threshold < 0.0 {
            return Err(KernelError::InvalidParameter {
                name: "z_threshold",
                reason: format!("must be finite and >= 0, got {z_threshold}"),
            });
        }
        Ok(KrFlowParams {
            window,
            z_threshold,
        })
    }

    /// z-score lookback, inclusive of the latest value.
    pub const fn window(self) -> usize {
        self.window
    }

    /// |z| at or beyond which flow is accumulation/distribution.
    pub const fn z_threshold(self) -> f64 {
        self.z_threshold
    }
}

impl Default for KrFlowParams {
    /// `window=20`, `z_threshold=1.0` — the Python defaults.
    fn default() -> KrFlowParams {
        KrFlowParams {
            window: KR_FLOW_WINDOW,
            z_threshold: KR_FLOW_Z_THRESHOLD,
        }
    }
}

// ─────────────────────────────── shared helpers ──────────────────────────────

/// `math.sqrt(252.0)` — Python's precomputed `_ANNUALIZE`.
///
/// Kept as a function because `f64::sqrt` is not `const`; the value is the same
/// IEEE double Python holds, so no literal is transcribed by hand.
fn annualize() -> f64 {
    ANNUALIZATION_TRADING_DAYS.sqrt()
}

/// The OHLC coherence gate `_bar_ok`, reduced to what is not already a type
/// guarantee.
///
/// Python checked four things: every price finite, `low > 0`, and open/close
/// inside `[low, high]`. [`Bar::new`] already refuses `low > min(open, close)`,
/// `high < max(open, close)` and `low > high`, and an integer-tick [`Price`]
/// cannot be NaN or infinite — so only the positivity check survives. A
/// non-positive low is still rejected here rather than upstream because it is a
/// *regime* precondition (ratios and log-returns need a positive price), not a
/// bar-shape violation: a zero-priced bar is a legal `Bar`.
fn bar_ok(b: &Bar) -> bool {
    b.low().raw() > 0
}

/// Python truthiness of a `float | None` (`if sma200: ...`): `None` and `0.0`
/// are both falsy, and a negative value is truthy.
fn truthy(v: Option<f64>) -> Option<f64> {
    v.filter(|x| *x != 0.0)
}

/// The one scale shared by `prices`, or `None` when the slice is empty; a mixed
/// slice is refused rather than silently normalized.
fn single_scale(prices: &[Price]) -> Result<Option<u8>, KernelError> {
    let Some(first) = prices.first() else {
        return Ok(None);
    };
    let scale = first.scale();
    for p in prices {
        if p.scale() != scale {
            return Err(KernelError::MixedScale {
                left: scale,
                right: p.scale(),
            });
        }
    }
    Ok(Some(scale))
}

/// Python `_sma`: mean of the last `n` values, or `None` when there are fewer
/// than `n`.
///
/// **Not** [`crate::indicators::sma`], deliberately. That function additionally
/// returns `None` for a non-positive mean and `Err` for `window == 0`, while the
/// regime module's `_sma` returns whatever the arithmetic produces. The
/// difference is observable: the call sites here guard with Python truthiness
/// (`if sma200:`), which treats exactly `0.0` as missing but a *negative* mean
/// as present. Reusing `indicators::sma` would silently move that boundary, so
/// the regime-local variant is kept and the divergence documented here.
///
/// `n == 0` is `None`; Python would raise `ZeroDivisionError`, and no call site
/// passes it (200 / 50 / 20 only).
fn sma_local(values: &[f64], n: usize) -> Option<f64> {
    if n == 0 || values.len() < n {
        return None;
    }
    Some(values[values.len() - n..].iter().sum::<f64>() / n as f64)
}

/// Closes of `bars` as statistics inputs, in order.
fn closes_f64(bars: &[Bar]) -> Vec<f64> {
    bars.iter().map(|b| to_f64(b.close())).collect()
}

// ─────────────────────────────── trend kernels ───────────────────────────────

/// Python `_vote_one`: `+1` above `hi`, `-1` below `lo`, `0` otherwise.
///
/// `None` contributes `0` — a missing axis abstains, it does not vote against.
/// Note `hi`/`lo` are independent bounds, not a symmetric band: the Donchian
/// axis passes `(0.66, 0.34)`.
pub fn vote_one(value: Option<f64>, hi: f64, lo: f64) -> i32 {
    match value {
        None => 0,
        Some(v) if v > hi => 1,
        Some(v) if v < lo => -1,
        Some(_) => 0,
    }
}

/// Python `_donchian_pos`: `(close - low_n) / (high_n - low_n)` over the last
/// `n` bars, in `[0, 1]` for a close inside the channel.
///
/// `Ok(None)` when there are fewer than `n` bars or the channel is degenerate
/// (`high_n - low_n <= 0`) — a flat channel has no position to report, and
/// substituting `0.5` would fabricate a neutral vote.
///
/// `n == 0` is [`KernelError::InvalidWindow`]. Python's `bars[-0:]` silently
/// widened to the *whole* series there; that is a latent bug and unreachable —
/// the only call site passes [`TREND_DONCHIAN_WINDOW`].
pub fn donchian_pos(bars: &[Bar], n: usize) -> Result<Option<f64>, KernelError> {
    if n == 0 {
        return Err(KernelError::InvalidWindow);
    }
    check_series(bars)?;
    if bars.len() < n {
        return Ok(None);
    }
    let window = &bars[bars.len() - n..];
    // Python's `max(b.high for b in window)` / `min(b.low ...)` over floats;
    // `n >= 1` here, so the seeds are always replaced by a real price.
    let hi = window
        .iter()
        .map(|b| to_f64(b.high()))
        .fold(f64::NEG_INFINITY, f64::max);
    let lo = window
        .iter()
        .map(|b| to_f64(b.low()))
        .fold(f64::INFINITY, f64::min);
    let rng = hi - lo;
    if !(hi.is_finite() && lo.is_finite()) || rng <= 0.0 {
        return Ok(None);
    }
    let last_close = to_f64(bars[bars.len() - 1].close());
    let pos = (last_close - lo) / rng;
    Ok(if pos.is_finite() { Some(pos) } else { None })
}

/// Python `_wilder_smooth`: seed = sum of the first `period` values, then
/// `prior - prior/period + current`.
///
/// Note the seed is a **sum**, not a mean — the ADX ratios below divide the
/// smoothed +DM/-DM by the smoothed TR, so the constant factor cancels. Returns
/// an empty vector when there is not enough input (Python's `[]`).
fn wilder_smooth(vals: &[f64], period: usize) -> Vec<f64> {
    if period == 0 || vals.len() < period {
        return Vec::new();
    }
    let mut smoothed = Vec::with_capacity(vals.len() - period + 1);
    smoothed.push(vals[..period].iter().sum::<f64>());
    for v in &vals[period..] {
        let prior = smoothed[smoothed.len() - 1];
        smoothed.push(prior - prior / period as f64 + v);
    }
    smoothed
}

/// Wilder ADX over `bars` — trend **strength**, not direction.
///
/// TR / +DM / -DM per bar → Wilder smoothing → +DI/-DI → `DX = 100·|+DI - -DI| /
/// (+DI + -DI)` → ADX = Wilder RMA of DX. Standard Wilder (1978).
///
/// `Ok(None)` when `period == 0`, when there are fewer than `2·period + 1` bars,
/// or when fewer than `period` DX values survive. A smoothed-TR of zero (a
/// no-movement stretch) makes DX undefined and that bar is **skipped**, never
/// counted as `0` — the Python original's `continue`.
///
/// Unlike [`crate::indicators::true_range`], the true range here is computed in
/// `f64` after converting the prices: this function must reproduce the Python
/// operation order exactly, and the exact-integer TR would be a different
/// (if usually equal) sequence of roundings.
pub fn adx(bars: &[Bar], period: usize) -> Result<Option<f64>, KernelError> {
    // Python: `if period < 1 ... return None` — an honest None, not an error.
    // This deliberately differs from `indicators::wilder_atr`, which refuses a
    // zero period with `InvalidWindow`.
    if period == 0 || bars.len() < 2 * period + 1 {
        return Ok(None);
    }
    check_series(bars)?;

    let n = bars.len();
    let mut trs: Vec<f64> = Vec::with_capacity(n - 1);
    let mut plus_dms: Vec<f64> = Vec::with_capacity(n - 1);
    let mut minus_dms: Vec<f64> = Vec::with_capacity(n - 1);
    for i in 1..n {
        let (h, lo) = (to_f64(bars[i].high()), to_f64(bars[i].low()));
        let c_prev = to_f64(bars[i - 1].close());
        let (h_prev, lo_prev) = (to_f64(bars[i - 1].high()), to_f64(bars[i - 1].low()));
        // Python's `_all_finite` guard has no runtime equivalent: an integer-tick
        // Price cannot be NaN/inf, so the branch it protected is unreachable.
        let tr = (h - lo).max((h - c_prev).abs()).max((lo - c_prev).abs());
        let up = h - h_prev;
        let down = lo_prev - lo;
        plus_dms.push(if up > down && up > 0.0 { up } else { 0.0 });
        minus_dms.push(if down > up && down > 0.0 { down } else { 0.0 });
        trs.push(tr);
    }

    let atr_s = wilder_smooth(&trs, period);
    let plus_s = wilder_smooth(&plus_dms, period);
    let minus_s = wilder_smooth(&minus_dms, period);
    if atr_s.is_empty() {
        return Ok(None);
    }

    let mut dxs: Vec<f64> = Vec::with_capacity(atr_s.len());
    for ((a, p), m) in atr_s.iter().zip(plus_s.iter()).zip(minus_s.iter()) {
        if *a <= 0.0 {
            continue; // no-movement stretch — DX undefined, skipped (never 0).
        }
        let plus_di = 100.0 * p / a;
        let minus_di = 100.0 * m / a;
        let denom = plus_di + minus_di;
        dxs.push(if denom <= 0.0 {
            0.0
        } else {
            100.0 * (plus_di - minus_di).abs() / denom
        });
    }
    if dxs.len() < period {
        return Ok(None);
    }

    let divisor = period as f64;
    let mut value = dxs[..period].iter().sum::<f64>() / divisor;
    for dx in &dxs[period..] {
        value = (value * (divisor - 1.0) + dx) / divisor;
    }
    Ok(if value.is_finite() { Some(value) } else { None })
}

/// Index completed bars → `(trend_state, TrendMetrics)`, or `Ok(None)` when the
/// history is too short or a bar is non-positive.
///
/// `bull` = vote >= +3 **and** ADX(14) >= 20; `bear` = vote <= -3 and the same
/// ADX floor; everything else (including "ADX too weak to call") is `sideways`.
/// Every raw metric is preserved for forward measurement even when it did not
/// change the label.
pub fn compute_trend_state(
    bars: &[Bar],
) -> Result<Option<(TrendState, TrendMetrics)>, KernelError> {
    check_series(bars)?;
    if bars.len() < MIN_TREND_BARS {
        return Ok(None);
    }
    // Data-honest: a corrupt bar makes the classification `None`, never a quiet
    // "sideways".
    if !bars.iter().all(bar_ok) {
        return Ok(None);
    }
    let closes = closes_f64(bars);

    let sma200 = sma_local(&closes, 200);
    let sma50 = sma_local(&closes, 50);
    let sma200_prev = sma_local(&closes[..closes.len() - 20], 200);
    let close = closes[closes.len() - 1];
    let prev63 = closes[closes.len() - 64];

    let ma200_dist = truthy(sma200).map(|s| (close / s - 1.0) * 100.0);
    let ma50_200 = match (truthy(sma50), truthy(sma200)) {
        (Some(a), Some(b)) => Some((a / b - 1.0) * 100.0),
        _ => None,
    };
    let slope = match (truthy(sma200), truthy(sma200_prev)) {
        (Some(a), Some(b)) => Some((a / b - 1.0) * 100.0),
        _ => None,
    };
    let ret63 = if prev63 > 0.0 {
        Some((close / prev63 - 1.0) * 100.0)
    } else {
        None
    };
    let donch = donchian_pos(bars, TREND_DONCHIAN_WINDOW)?;
    let adx_14 = adx(bars, TREND_ADX_PERIOD)?;

    let vote = vote_one(ma200_dist, MA200_DIST_TH, -MA200_DIST_TH)
        + vote_one(ma50_200, MA50_200_TH, -MA50_200_TH)
        + vote_one(slope, SLOPE_TH, -SLOPE_TH)
        + vote_one(ret63, RET63_TH, -RET63_TH)
        + vote_one(donch, DONCH_HI, DONCH_LO);

    let adx_strong = adx_14.is_some_and(|a| a >= ADX_TREND_MIN);
    let state = if vote >= 3 && adx_strong {
        TrendState::Bull
    } else if vote <= -3 && adx_strong {
        TrendState::Bear
    } else {
        TrendState::Sideways
    };

    Ok(Some((
        state,
        TrendMetrics {
            ma200_dist_pct: ma200_dist,
            ma50_200_spread_pct: ma50_200,
            ma200_slope_20d_pct: slope,
            ret_63d_pct: ret63,
            donchian_60_pos: donch,
            adx_14,
            vote,
        },
    )))
}

// ────────────────────────────── posture kernels ──────────────────────────────

/// Index completed bars + a long trend label → `(posture, PostureMetrics)`.
///
/// `trend_state = None` (long horizon unclassified) yields `Ok(None)`: half a
/// label would be a fabrication. Short direction: `down` when the 20-day return
/// is <= -10% **or** the 60-day drawdown is <= -15%; `up` when the 20-day return
/// is >= +5% **and** price is above MA20; otherwise `flat`.
///
/// Display/briefing only — a soft cohort axis with no ranking or gate effect.
pub fn compute_market_posture(
    bars: &[Bar],
    trend_state: Option<TrendState>,
) -> Result<Option<(Posture, PostureMetrics)>, KernelError> {
    // The trend gate comes first, exactly as in Python: with no long label there
    // is nothing to combine, and the bars are never touched.
    let Some(trend) = trend_state else {
        return Ok(None);
    };
    check_series(bars)?;
    if bars.len() < MIN_POSTURE_BARS {
        return Ok(None);
    }
    if !bars.iter().all(bar_ok) {
        return Ok(None);
    }
    let closes = closes_f64(bars);
    let close = closes[closes.len() - 1];
    let prev20 = closes[closes.len() - 21];
    let ret20 = if prev20 > 0.0 {
        Some((close / prev20 - 1.0) * 100.0)
    } else {
        None
    };
    let tail = &bars[bars.len() - 60..];
    let hi60 = tail
        .iter()
        .map(|b| to_f64(b.high()))
        .fold(f64::NEG_INFINITY, f64::max);
    let dd60 = if hi60 > 0.0 {
        Some((close / hi60 - 1.0) * 100.0)
    } else {
        None
    };
    let ma20 = sma_local(&closes, 20);
    let ma50 = sma_local(&closes, 50);
    let ma20_dist = truthy(ma20).map(|m| (close / m - 1.0) * 100.0);
    let ma50_dist = truthy(ma50).map(|m| (close / m - 1.0) * 100.0);

    let short = if ret20.is_some_and(|r| r <= POSTURE_RET20_DOWN)
        || dd60.is_some_and(|d| d <= POSTURE_DD60_DOWN)
    {
        ShortState::Down
    } else if ret20.is_some_and(|r| r >= POSTURE_RET20_UP) && ma20_dist.is_some_and(|d| d > 0.0) {
        ShortState::Up
    } else {
        ShortState::Flat
    };

    Ok(Some((
        Posture::of(trend, short),
        PostureMetrics {
            ret_20d_pct: ret20,
            dd_from_high_60d_pct: dd60,
            ma20_dist_pct: ma20_dist,
            ma50_dist_pct: ma50_dist,
            short_state: short,
        },
    )))
}

/// Effective regime injected into manage/decider — long trend combined with
/// volatility and flow.
///
/// `bull` demoted to `sideways` when any axis in [`effective_demote_axes`] fires
/// (risk-reducing, demote-only). `bear` is kept whatever the volatility, so an
/// EXIT-sensitive direction is never softened; an unobserved axis is fail-open
/// (a missing measurement is not a penalty).
///
/// Consumption boundary: **manage/decider injection only.** The cohort
/// measurement stamp keeps the pure trend label, or past cohorts become
/// incomparable.
pub fn effective_manage_regime(
    trend_state: Option<TrendState>,
    volatility_state: Option<VolatilityState>,
    flow_state: Option<FlowState>,
) -> Option<TrendState> {
    let trend = trend_state?;
    if effective_demote_axes(Some(trend), volatility_state, flow_state).is_empty() {
        Some(trend)
    } else {
        Some(TrendState::Sideways)
    }
}

/// The axes that cause [`effective_manage_regime`]'s `bull` → `sideways`
/// demotion — the **single owner** of that condition.
///
/// An empty vector means no demotion, so the two functions cannot drift apart.
/// The surface projection ("why am I reasoning as sideways?") is the second
/// consumer. `accum` / `neutral` / `None` have no effect, and `bear` / `sideways`
/// are never demoted.
pub fn effective_demote_axes(
    trend_state: Option<TrendState>,
    volatility_state: Option<VolatilityState>,
    flow_state: Option<FlowState>,
) -> Vec<DemoteAxis> {
    if trend_state != Some(TrendState::Bull) {
        return Vec::new();
    }
    let mut axes = Vec::new();
    if volatility_state.is_some_and(|v| DEMOTE_VOL_STATES.contains(&v)) {
        axes.push(DemoteAxis::Vol);
    }
    if flow_state == Some(DEMOTE_FLOW_STATE) {
        axes.push(DemoteAxis::Flow);
    }
    axes
}

// ───────────────────────────── volatility kernels ────────────────────────────

/// Annualized realized volatility (%) over the last `window` log-returns.
///
/// `Ok(None)` when `window < 2`, when there are fewer than `window + 1` closes,
/// or when any close in the window is non-positive — a log-return needs a
/// positive ratio and there is no honest substitute. The dispersion is the
/// **sample** standard deviation (`ddof = 1`), annualized by
/// `sqrt(252)` and expressed in percent.
pub fn realized_vol(closes: &[Price], window: usize) -> Result<Option<f64>, KernelError> {
    single_scale(closes)?;
    let values: Vec<f64> = closes.iter().map(|c| to_f64(*c)).collect();
    Ok(realized_vol_f64(&values, window))
}

/// [`realized_vol`] on already-converted statistics inputs.
fn realized_vol_f64(closes: &[f64], window: usize) -> Option<f64> {
    if window < 2 || closes.len() < window + 1 {
        return None;
    }
    let seg = &closes[closes.len() - (window + 1)..];
    let mut rets: Vec<f64> = Vec::with_capacity(window);
    for i in 1..seg.len() {
        let (prev, cur) = (seg[i - 1], seg[i]);
        if !(prev > 0.0 && cur > 0.0) || !(prev.is_finite() && cur.is_finite()) {
            return None;
        }
        let ratio = cur / prev;
        if !(ratio > 0.0 && ratio.is_finite()) {
            return None;
        }
        let r = ratio.ln();
        if !r.is_finite() {
            return None;
        }
        rets.push(r);
    }
    let n = rets.len();
    if n < 2 {
        return None;
    }
    let mean = rets.iter().sum::<f64>() / n as f64;
    let var = rets.iter().map(|r| (r - mean) * (r - mean)).sum::<f64>() / (n - 1) as f64;
    Some(var.sqrt() * annualize() * 100.0)
}

/// Python `_rv_series`: the realized-vol value as of every bar that has enough
/// history, oldest first. Non-computable points are dropped, not zero-filled.
fn rv_series(closes: &[f64], window: usize) -> Vec<f64> {
    let mut out = Vec::new();
    if closes.len() < window + 1 {
        return out;
    }
    for t in (window + 1)..=closes.len() {
        if let Some(rv) = realized_vol_f64(&closes[..t], window) {
            out.push(rv);
        }
    }
    out
}

/// Mid-rank percentile (0-100) of `value` inside `series`:
/// `(#(x < value) + #(x <= value)) / (2N) · 100`.
///
/// Ties are placed in the middle on purpose: with strict `<=` a constant series
/// would score 100 and be misclassified as `panic`. A fully zero-dispersion
/// series has no discriminating power at all, and the caller drops it separately
/// (see [`PCTILE_DISPERSION_EPS`]). Empty series → `None`.
pub fn percentile_rank(series: &[f64], value: f64) -> Option<f64> {
    if series.is_empty() {
        return None;
    }
    let n = series.len();
    let below = series.iter().filter(|x| **x < value).count();
    let at_or_below = series.iter().filter(|x| **x <= value).count();
    Some((below + at_or_below) as f64 / (2 * n) as f64 * 100.0)
}

/// Python `_atr_pct_series`: `ATR(period)/close · 100` as of every bar with
/// enough history. `O(N²·period)` exactly as in Python — run once per scan.
fn atr_pct_series(bars: &[Bar], period: usize) -> Result<Vec<f64>, KernelError> {
    let mut out = Vec::new();
    let start = 2 * period + 1;
    if bars.len() < start {
        return Ok(out);
    }
    for t in start..=bars.len() {
        let atr = wilder_atr(&bars[..t], period)?;
        let c = to_f64(bars[t - 1].close());
        if let Some(a) = atr
            && c > 0.0
        {
            out.push(a.stat() / c * 100.0);
        }
    }
    Ok(out)
}

/// Python `_classify_vol`: percentile rule first, board absolute fallback second.
///
/// `panic` = rv percentile >= 95, or vol-of-vol z >= 2 with rv percentile >= 75;
/// `elevated` = rv percentile >= 75, or ATR percentile >= 80; `calm` = rv
/// percentile <= 20 and (ATR percentile absent or <= 30); otherwise `normal`.
/// The ATR percentile is a secondary axis — absent, it simply does not vote.
///
/// With no rv percentile the absolute cuts apply to **KOSPI only**; KOSDAQ is
/// structurally high-volatility, so an absolute cut there would mislabel, and the
/// answer stays an honest `None`.
pub fn classify_vol(
    rv20: Option<f64>,
    rv_pctile: Option<f64>,
    atr_pctile: Option<f64>,
    vov_z: Option<f64>,
    board: Board,
) -> Option<VolatilityState> {
    if let Some(p) = rv_pctile {
        if p >= 95.0 || (vov_z.is_some_and(|z| z >= 2.0) && p >= 75.0) {
            return Some(VolatilityState::Panic);
        }
        if p >= 75.0 || atr_pctile.is_some_and(|a| a >= 80.0) {
            return Some(VolatilityState::Elevated);
        }
        if p <= 20.0 && atr_pctile.is_none_or(|a| a <= 30.0) {
            return Some(VolatilityState::Calm);
        }
        return Some(VolatilityState::Normal);
    }
    if board == Board::Kospi
        && let Some(rv) = rv20
    {
        let (calm, normal, elevated) = RV_KOSPI_ABS;
        if rv >= elevated {
            return Some(VolatilityState::Panic);
        }
        if rv >= normal {
            return Some(VolatilityState::Elevated);
        }
        if rv < calm {
            return Some(VolatilityState::Calm);
        }
        return Some(VolatilityState::Normal);
    }
    None
}

/// Index completed bars → `(volatility_state, VolMetrics)`.
///
/// Percentile rule first (needs ~1 year of rv20 samples), board absolute fallback
/// second. `Ok(None)` when the history is short, a bar is non-positive, or the
/// board admits no fallback. Raw metrics are preserved even when they did not
/// decide the label.
pub fn compute_volatility_state(
    bars: &[Bar],
    board: Board,
) -> Result<Option<(VolatilityState, VolMetrics)>, KernelError> {
    // Python raised `ValueError` for an unknown board string; `Board` makes that
    // input unrepresentable, so the refusal has no runtime equivalent here.
    check_series(bars)?;
    if bars.len() < MIN_VOL_BARS {
        return Ok(None);
    }
    if !bars.iter().all(bar_ok) {
        return Ok(None);
    }
    let closes = closes_f64(bars);

    let rv20 = realized_vol_f64(&closes, RV_SHORT_WINDOW);
    let rv60 = realized_vol_f64(&closes, RV_LONG_WINDOW);
    let atr = wilder_atr(bars, VOL_ATR_PERIOD)?;
    let last_close = closes[closes.len() - 1];
    let atr_pct = match atr {
        Some(a) if last_close > 0.0 => Some(a.stat() / last_close * 100.0),
        _ => None,
    };

    let rvs = rv_series(&closes, RV_SHORT_WINDOW);
    let mut pctile: Option<f64> = None;
    let mut atr_pctile: Option<f64> = None;
    let mut vov_z: Option<f64> = None;
    if rvs.len() >= MIN_HISTORY_PCTILE && rv20.is_some() {
        // Zero-dispersion guard: a constant rv history has no discriminating
        // power, so no percentile is reported (and a constant series is not
        // allowed to read as `panic`).
        if let (Some(mx), Some(mn)) = (
            rvs.iter().copied().reduce(f64::max),
            rvs.iter().copied().reduce(f64::min),
        ) && mx - mn > PCTILE_DISPERSION_EPS
        {
            pctile = percentile_rank(&rvs, rvs[rvs.len() - 1]);
        }
        let recent = &rvs[rvs.len().saturating_sub(VOV_WINDOW)..];
        if recent.len() >= 2 {
            let vm = recent.iter().sum::<f64>() / recent.len() as f64;
            let vs = (recent.iter().map(|x| (x - vm) * (x - vm)).sum::<f64>()
                / (recent.len() - 1) as f64)
                .sqrt();
            vov_z = if vs > STDDEV_EPS {
                Some((rvs[rvs.len() - 1] - vm) / vs)
            } else {
                None
            };
        }
    }
    let atrs = atr_pct_series(bars, VOL_ATR_PERIOD)?;
    if atrs.len() >= MIN_HISTORY_PCTILE
        && atr_pct.is_some()
        && let (Some(mx), Some(mn)) = (
            atrs.iter().copied().reduce(f64::max),
            atrs.iter().copied().reduce(f64::min),
        )
        && mx - mn > PCTILE_DISPERSION_EPS
    {
        atr_pctile = percentile_rank(&atrs, atrs[atrs.len() - 1]);
    }

    let Some(state) = classify_vol(rv20, pctile, atr_pctile, vov_z, board) else {
        return Ok(None);
    };
    Ok(Some((
        state,
        VolMetrics {
            rv20_annual_pct: rv20,
            rv60_annual_pct: rv60,
            atr_pct,
            rv20_percentile: pctile,
            atr_percentile: atr_pctile,
            vol_of_vol_z: vov_z,
        },
    )))
}

/// `trend x volatility` → the composite cohort **label** (`"bull_calm"`, ...).
///
/// Either side missing → `None`. This is a soft measurement axis, never a hard
/// gate.
pub fn compute_composite_regime(
    trend_state: Option<TrendState>,
    volatility_state: Option<VolatilityState>,
) -> Option<String> {
    let (t, v) = (trend_state?, volatility_state?);
    Some(format!("{}_{}", t.code(), v.code()))
}

// ─────────────────────────────── flow kernels ────────────────────────────────

/// z-score of the last value against the trailing `window` values
/// (`(v[-1] - mean) / stddev`, sample `ddof = 1`).
///
/// `Ok(None)` when there is less history than `window`, when a value is not
/// finite, or when the dispersion is at or below [`STDDEV_EPS`] — a constant
/// series carries no signal and a near-zero denominator would manufacture an
/// extreme z.
///
/// `window < 2` is [`KernelError::InvalidParameter`] (the `ddof = 1` denominator
/// would be zero); Python reached the same point as a `ZeroDivisionError` only
/// because its caller had already validated the window.
pub fn zscore_last(vals: &[f64], window: usize) -> Result<Option<f64>, KernelError> {
    if window < 2 {
        return Err(KernelError::InvalidParameter {
            name: "window",
            reason: format!("must be >= 2, got {window}"),
        });
    }
    if vals.len() < window {
        return Ok(None);
    }
    let seg = &vals[vals.len() - window..];
    if !seg.iter().all(|x| x.is_finite()) {
        return Ok(None);
    }
    let n = seg.len();
    let m = seg.iter().sum::<f64>() / n as f64;
    let s = (seg.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / (n - 1) as f64).sqrt();
    if s <= STDDEV_EPS {
        return Ok(None);
    }
    let z = (seg[n - 1] - m) / s;
    Ok(if z.is_finite() { Some(z) } else { None })
}

/// Python `_sum_last`: sum of the trailing `n` values, `None` on short history
/// or a non-finite member.
///
/// `n == 0` is `None` here; Python's `vals[-0:]` would have summed the *whole*
/// series, a latent bug that is unreachable (the only call sites pass 5 and 20).
fn sum_last(vals: &[f64], n: usize) -> Option<f64> {
    if n == 0 || vals.len() < n {
        return None;
    }
    let seg = &vals[vals.len() - n..];
    if seg.iter().all(|x| x.is_finite()) {
        Some(seg.iter().sum::<f64>())
    } else {
        None
    }
}

/// Market-wide foreign/institution net buying (signed KRW) → `(flow_state,
/// KrFlowMetrics)`.
///
/// Centred on the **foreign** net-buy z-score over `params.window` days,
/// inclusive of today: `z >= +threshold` is accumulation, `z <= -threshold` is
/// distribution, in between is neutral. The institution z-score and the 5/20-day
/// cumulative sums are reported as raw context only.
///
/// `Ok(None)` when the foreign z-score cannot be computed (short history,
/// non-finite input, zero dispersion) — a missing measurement is not `neutral`.
///
/// Inputs are `f64` because they are z-score raw material and briefing sums, not
/// ledger money; see [`KrFlowMetrics`].
pub fn compute_kr_flow_state(
    foreign_nets: &[f64],
    inst_nets: &[f64],
    params: KrFlowParams,
) -> Result<Option<(FlowState, KrFlowMetrics)>, KernelError> {
    let Some(fz) = zscore_last(foreign_nets, params.window())? else {
        return Ok(None);
    };
    let iz = zscore_last(inst_nets, params.window())?;
    let metrics = KrFlowMetrics {
        foreign_net_z20: Some(fz),
        inst_net_z20: iz,
        foreign_cum5_krw: sum_last(foreign_nets, KR_FLOW_CUM_SHORT),
        foreign_cum20_krw: sum_last(foreign_nets, KR_FLOW_CUM_LONG),
    };
    let state = if fz >= params.z_threshold() {
        FlowState::ForeignAccum
    } else if fz <= -params.z_threshold() {
        FlowState::ForeignDistrib
    } else {
        FlowState::Neutral
    };
    Ok(Some((state, metrics)))
}
