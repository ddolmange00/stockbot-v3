//! Daily breakout detectors — the two v1 detectors of the discovery policy
//! `D1_BREAKOUT_DETECTORS_V1` (S-4b, `WAVE4_CONTRACT` C14), ported from
//! `stockbot/strategies/signals/specialists/momentum.py` and
//! `stockbot/strategies/signals/specialists/rectangle_breakout.py` with their
//! meaning unchanged.
//!
//! Both read **completed** daily bars, oldest first (the caller drops today's
//! partial bar), and judge the **latest** of them: its close is the only "now"
//! input, and every window that defines the structure excludes it, so the bar
//! being judged never becomes its own reference.
//!
//! # What a detection carries
//!
//! * `breakout_level` — the level the legacy adapter stamps as the candidate's
//!   `resistance`, which the scenario later tick-rounds into its trigger
//!   (`stockbot/scenario/trade_plan.py:790,830`, trigger chain
//!   `("resistance", "prior_high")` at `stockbot/strategies/strategy_spec.py:385`):
//!   the 52-week high for [`Detector::Momentum52w`]
//!   (`stockbot/strategies/signals/specialists/adapters/breakout_volume.py:136-138`)
//!   and the box top for [`Detector::Rectangle`]
//!   (`stockbot/strategies/signals/specialists/adapters/chart_patterns.py:119`,
//!   stamped by `_helpers.py:76-77`). A rectangle breakout's close is above
//!   `box_top × 1.005`; a 52-week breakout's close may still sit up to 1 %
//!   **under** its level (`momentum.py:99`) — the level is the breakout
//!   reference, not necessarily one the close has already crossed.
//! * `base_low` — the detector's **own** base floor, the `support` the legacy
//!   adapter stamps: the box bottom for a rectangle (`chart_patterns.py:119`,
//!   `_helpers.py:78-79`; the module doc of `rectangle_breakout.py:31-33` names a
//!   close back below it the invalidation). The 52-week detector stamps **no**
//!   support (`breakout_volume.py:136-138`), so its `base_low` is `None` rather
//!   than a floor the legacy never had. The S04 stop structure itself
//!   ("돌파 = base_low(멀티TF 최근접 지지존 하단)", `STRATEGY.md` §4) is not a
//!   detector output in either port: it is the multi-timeframe level map's
//!   nearest support zone below the entry anchor,
//!   [`crate::structure::key_levels::resolve_base_low`]
//!   (`trade_plan.py:225-262`), for which a detection's two levels are two of
//!   the inputs.
//!
//! # Exactness
//!
//! Every threshold that the legacy code evaluates in `f64` is evaluated here in
//! exact integer arithmetic on the ticks (fractions become basis points, a mean
//! stays the ratio [`ExactMean`]), so each boundary is the exact decimal one —
//! the same contract as [`crate::structure::breakout_geometry`]. For whole-tick
//! prices the two agree everywhere the fixtures probe except one boundary the
//! float code gets wrong by construction: `1.0 + 0.005` is
//! `1.00499999999999989…` in binary, so the legacy rectangle confirms a close
//! **equal** to `box_top × 1.005` (e.g. `10_050` over a `10_000` top) as a
//! breakout; here a close must exceed that level, as the parameter's own comment
//! states (`rectangle_breakout.py:69`). The statistics a detection reports
//! (`base_cv`, `vrat`, dispersions, widths) are `f64` and follow the legacy
//! operation order.
//!
//! # Warmup and refusals
//!
//! Too little history is `Ok(None)` (the legacy `None`, "not evaluated"). A bar
//! with a non-positive price, an unordered or mixed-scale series, or a parameter
//! that could never evaluate is `Err`: the legacy folds corrupt bars into its
//! `None`, and this crate keeps malformed input apart from a quiet market.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, Price, RoundMode};

use crate::bar::{Bar, check_series, scale_factor, to_f64};
use crate::error::KernelError;
use crate::quant::numeric::{fmean, stdev};
use crate::structure::swings::{Swing, SwingKind, SwingParams, detect_swings};

/// Basis points per unit (`10 000 bp = 100 %`).
const BP_PER_UNIT: i64 = 10_000;

/// Bars the 52-week detector needs before it evaluates
/// (`MomentumParams.breakout_min_bars`, `momentum.py:30`).
pub const MOMENTUM_52W_MIN_BARS: usize = 252;

/// Bars the rectangle detector needs before it evaluates
/// (`RectangleParams.min_bars`, `rectangle_breakout.py:55`).
pub const RECTANGLE_MIN_BARS: usize = 60;

/// Trailing window the rectangle's box is read from
/// (`RectangleParams.base_window`, `rectangle_breakout.py:56`).
pub const RECTANGLE_BASE_WINDOW: usize = 80;

/// A breakout entry this far below the latest price is stale: 1 000 bp = 10 %
/// (`STALE_BREAKOUT_PCT_SWING`, `stockbot/scenario/scenario_template.py:253`).
/// `SWING_BREAKOUT` maps to template T01, which carries no override
/// (`scenario_template.py:124-127,163`).
pub const STALE_BREAKOUT_BP: i64 = 1_000;

// ── detection ────────────────────────────────────────────────────────────────

/// Which v1 detector fired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Detector {
    /// 52-week-high breakout (Minervini) — `detect_52w_breakout`.
    #[serde(rename = "MOMENTUM_52W")]
    Momentum52w,
    /// Horizontal box breakout — `detect_rectangle_breakout`.
    #[serde(rename = "RECTANGLE")]
    Rectangle,
}

impl Detector {
    /// Every detector, in code order.
    pub const ALL: [Detector; 2] = [Detector::Momentum52w, Detector::Rectangle];

    /// Wire code (`STRUCTURE.BREAKOUT.breakout_detector`).
    pub const fn code(self) -> &'static str {
        match self {
            Detector::Momentum52w => "MOMENTUM_52W",
            Detector::Rectangle => "RECTANGLE",
        }
    }
}

/// One confirmed breakout on the latest completed daily bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Detection {
    /// Which detector fired.
    pub detector: Detector,
    /// The level the legacy adapter stamps as `resistance` (module doc), on the
    /// bars' tick grid.
    pub breakout_level: Price,
    /// The detector's own base floor, the `support` the legacy adapter stamps;
    /// `None` when the detector defines none (module doc).
    pub base_low: Option<Price>,
    /// Index of the judged (latest) bar in the input series.
    pub bar_index: usize,
    /// Timestamp of the judged bar as the series carries it; whether that is the
    /// bar's start or end is the series' `BarLabel`, not this module's call.
    pub bar_ts_ns: i64,
}

// ── exact mean ───────────────────────────────────────────────────────────────

/// The arithmetic mean of integer-tick prices, kept as the exact ratio
/// `sum / count` so thresholds on it stay exact and rounding onto the tick
/// grid happens once, in a mode the caller names.
///
/// [`ExactMean::of`] is the only way in, so `count >= 1` always holds (which is
/// why the type is deliberately not deserializable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExactMean {
    sum: i64,
    count: u32,
    scale: u8,
}

impl ExactMean {
    /// Mean of `prices`, which must be non-empty and share one scale.
    pub fn of(prices: &[Price]) -> Result<ExactMean, KernelError> {
        let first = prices
            .first()
            .ok_or_else(|| KernelError::InvalidParameter {
                name: "prices",
                reason: "a mean needs at least one price".to_string(),
            })?;
        let scale = first.scale();
        let mut sum: i64 = 0;
        for price in prices {
            if price.scale() != scale {
                return Err(KernelError::MixedScale {
                    left: scale,
                    right: price.scale(),
                });
            }
            sum = sum.checked_add(price.raw()).ok_or(KernelError::Overflow)?;
        }
        let count = u32::try_from(prices.len()).map_err(|_| KernelError::Overflow)?;
        Ok(ExactMean { sum, count, scale })
    }

    /// Sum of the member prices, in ticks.
    pub const fn sum_raw(&self) -> i64 {
        self.sum
    }

    /// Number of member prices.
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// Scale of the member prices.
    pub const fn scale(&self) -> u8 {
        self.scale
    }

    /// The mean in price units as a statistic: `sum / (count × 10^scale)`,
    /// rounded once. At scale 0 this is the correctly rounded mean, i.e. what
    /// `statistics.mean` returns for whole-number float prices.
    pub fn stat(&self) -> f64 {
        self.sum as f64 / (f64::from(self.count) * scale_factor(self.scale))
    }

    /// The mean placed on its own tick grid under `mode`, computed from the
    /// exact ratio (`Nearest` breaks an exact half away from zero, like
    /// [`Fixed::round_to_tick`]).
    pub fn to_price(&self, mode: RoundMode) -> Result<Price, KernelError> {
        let raw = round_ratio(i128::from(self.sum), i128::from(self.count), mode);
        let raw = i64::try_from(raw).map_err(|_| KernelError::Overflow)?;
        Ok(Fixed::new(raw, self.scale)?)
    }
}

/// `num / den` (`den > 0`) rounded to an integer under `mode`.
fn round_ratio(num: i128, den: i128, mode: RoundMode) -> i128 {
    let quotient = num.div_euclid(den);
    let remainder = num.rem_euclid(den);
    if remainder == 0 {
        return quotient;
    }
    let up = match mode {
        RoundMode::Down => false,
        RoundMode::Up => true,
        RoundMode::Nearest => {
            let doubled = remainder * 2;
            doubled > den || (doubled == den && num >= 0)
        }
    };
    if up { quotient + 1 } else { quotient }
}

// ── shared input checks ──────────────────────────────────────────────────────

/// Refuses a bar with a non-positive price. `Bar::new` already pins
/// `low <= min(open, close)`, `high >= max(open, close)` and a non-negative
/// volume, so a positive low is all that is left of the legacy
/// `bars_finite_valid` (`specialists/_util.py:20-34`).
pub(crate) fn check_positive_prices(bars: &[Bar]) -> Result<(), KernelError> {
    for bar in bars {
        if bar.low().raw() <= 0 {
            return Err(KernelError::InvalidBar(format!(
                "non-positive low {} at ts {}",
                bar.low().raw(),
                bar.ts_ns()
            )));
        }
    }
    Ok(())
}

/// A basis-point fraction that must lie in `(0, 10 000]`.
fn check_unit_bp(name: &'static str, value: i64) -> Result<(), KernelError> {
    if !(1..=BP_PER_UNIT).contains(&value) {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be in 1..=10000 bp, got {value}"),
        });
    }
    Ok(())
}

/// A window that must hold at least `min` bars.
fn check_window(name: &'static str, value: usize, min: usize) -> Result<(), KernelError> {
    if value < min {
        return Err(KernelError::InvalidParameter {
            name,
            reason: format!("must be >= {min}, got {value}"),
        });
    }
    Ok(())
}

/// `a × b`, refusing an overflow instead of wrapping it.
fn mul(a: i128, b: i128) -> Result<i128, KernelError> {
    a.checked_mul(b).ok_or(KernelError::Overflow)
}

// ── 52-week momentum breakout ────────────────────────────────────────────────

/// Thresholds of the 52-week breakout — the A2 block of `MomentumParams`
/// (`momentum.py:29-36`), fractions in basis points. [`Default`] is the legacy
/// value of every field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Momentum52wParams {
    /// History needed before the detector evaluates (`breakout_min_bars`, 252).
    pub min_bars: usize,
    /// The 52-week high is the highest high of `bars[-high_window:-1]`, i.e.
    /// the `high_window - 1` bars before the judged one (`high_window`, 252).
    pub high_window: usize,
    /// `close >= high × proximity` (`breakout_proximity` 0.99 = 9 900 bp).
    pub proximity_bp: i64,
    /// The base is the closes of the `base_window` bars before the judged one
    /// (`base_window`, 30).
    pub base_window: usize,
    /// Tight base: sample `stdev / mean < base_max_cv` (`base_max_cv` 0.06 =
    /// 600 bp).
    pub base_max_cv_bp: i64,
    /// The volume baseline is the mean of the `vrat_window` volumes before the
    /// judged bar (`vrat_window`, 20).
    pub vrat_window: usize,
    /// `volume / baseline >= min_vrat` (`breakout_min_vrat` 2.0 = 20 000 bp).
    pub min_vrat_bp: i64,
}

impl Default for Momentum52wParams {
    fn default() -> Self {
        Momentum52wParams {
            min_bars: MOMENTUM_52W_MIN_BARS,
            high_window: 252,
            proximity_bp: 9_900,
            base_window: 30,
            base_max_cv_bp: 600,
            vrat_window: 20,
            min_vrat_bp: 20_000,
        }
    }
}

impl Momentum52wParams {
    /// Refuses a parameter that could never evaluate. Python returns `None` for
    /// a base window under two closes and raises on an empty volume window;
    /// both are configuration errors here.
    pub fn validate(&self) -> Result<(), KernelError> {
        check_window("min_bars", self.min_bars, 2)?;
        check_window("high_window", self.high_window, 2)?;
        check_window("base_window", self.base_window, 2)?;
        check_window("vrat_window", self.vrat_window, 1)?;
        check_unit_bp("proximity_bp", self.proximity_bp)?;
        check_unit_bp("base_max_cv_bp", self.base_max_cv_bp)?;
        if self.min_vrat_bp <= 0 {
            return Err(KernelError::InvalidParameter {
                name: "min_vrat_bp",
                reason: format!("must be positive, got {}", self.min_vrat_bp),
            });
        }
        Ok(())
    }
}

/// What the 52-week detector measured on the latest bar — the Rust form of
/// `Breakout52wResult` (`momentum.py:44-51`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Momentum52wFacts {
    /// All four conditions hold.
    pub is_breakout: bool,
    /// Close of the judged bar.
    pub close: Price,
    /// Highest high of the window before the judged bar.
    pub high_52w: Price,
    /// Sample standard deviation over mean of the base closes (statistic).
    pub base_cv: f64,
    /// Judged volume over the mean of the preceding window (statistic).
    pub vrat: f64,
    /// `close >= high_52w × proximity`.
    pub near_high: bool,
    /// `close > open` (a high-volume down bar is distribution, not a breakout).
    pub bullish: bool,
    /// `base_cv < base_max_cv`.
    pub tight_base: bool,
    /// `vrat >= min_vrat`.
    pub volume_ok: bool,
    /// Index of the judged bar.
    pub bar_index: usize,
    /// Timestamp of the judged bar.
    pub bar_ts_ns: i64,
}

impl Momentum52wFacts {
    /// The legacy `reasons` in their legacy order (`momentum.py:103-111`); empty
    /// exactly when [`Momentum52wFacts::is_breakout`].
    pub fn reasons(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.near_high {
            out.push("below_52w_proximity");
        }
        if !self.bullish {
            out.push("not_bullish_close");
        }
        if !self.tight_base {
            out.push("base_too_wide");
        }
        if !self.volume_ok {
            out.push("volume_insufficient");
        }
        out
    }

    /// The detection, when the breakout is confirmed.
    pub fn detection(&self) -> Option<Detection> {
        self.is_breakout.then_some(Detection {
            detector: Detector::Momentum52w,
            breakout_level: self.high_52w,
            base_low: None,
            bar_index: self.bar_index,
            bar_ts_ns: self.bar_ts_ns,
        })
    }
}

/// 52-week-high breakout on the latest completed bar, legacy defaults.
///
/// `Ok(None)` = not evaluated (fewer than [`MOMENTUM_52W_MIN_BARS`] bars, or no
/// positive volume baseline) **or** evaluated without a breakout; use
/// [`momentum_52w_facts`] to tell the two apart.
pub fn momentum_52w(d1: &[Bar]) -> Result<Option<Detection>, KernelError> {
    Ok(momentum_52w_facts(d1, None)?.and_then(|facts| facts.detection()))
}

/// The measured facts behind [`momentum_52w`] — `detect_52w_breakout`
/// (`momentum.py:78-116`).
///
/// * the 52-week high is the highest high of `bars[-252:-1]`, the 251 bars
///   before the judged one (`:86`, the V2 formula `High[-252:-1]`);
/// * the base is the 30 closes before the judged bar (`:89`), tight when their
///   sample standard deviation is under 6 % of their mean (`:95,101`) — decided
///   exactly as `10^8·n·(n·Σx² − (Σx)²) < cv²·(n−1)·(Σx)²` with `cv` in bp;
/// * the volume ratio divides the judged volume by the mean of the 20 volumes
///   before it (`:64-75`), confirmed at `>= 2.0` (`:102`) — exactly
///   `v·w·10^4 >= min_vrat_bp·Σv`.
///
/// `Ok(None)` when the history is shorter than `min_bars`, the base holds fewer
/// than two closes, or the volume baseline is not positive (`:83,90,96-98`).
pub fn momentum_52w_facts(
    d1: &[Bar],
    params: Option<&Momentum52wParams>,
) -> Result<Option<Momentum52wFacts>, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(d1)?;
    check_positive_prices(d1)?;
    let n = d1.len();
    if n < p.min_bars {
        return Ok(None);
    }
    let today = &d1[n - 1];
    let close = today.close();

    // `bars[-high_window:-1]`: never empty, because `min_bars >= 2`.
    let high_52w = d1[n.saturating_sub(p.high_window)..n - 1]
        .iter()
        .map(Bar::high)
        .max_by_key(|h| h.raw())
        .ok_or(KernelError::InvalidWindow)?;

    let base: Vec<Price> = d1[n.saturating_sub(p.base_window + 1)..n - 1]
        .iter()
        .map(Bar::close)
        .collect();
    if base.len() < 2 {
        return Ok(None);
    }

    if n < p.vrat_window + 1 {
        return Ok(None);
    }
    let mut baseline: i128 = 0;
    for bar in &d1[n - 1 - p.vrat_window..n - 1] {
        baseline += i128::from(bar.volume());
    }
    if baseline <= 0 {
        return Ok(None);
    }

    let near_high = mul(i128::from(close.raw()), i128::from(BP_PER_UNIT))?
        >= mul(i128::from(high_52w.raw()), i128::from(p.proximity_bp))?;
    let bullish = close.raw() > today.open().raw();
    let tight_base = cv_below(&base, p.base_max_cv_bp)?;
    let window = i128::try_from(p.vrat_window).map_err(|_| KernelError::Overflow)?;
    let volume_ok = mul(
        mul(i128::from(today.volume()), window)?,
        i128::from(BP_PER_UNIT),
    )? >= mul(i128::from(p.min_vrat_bp), baseline)?;

    let base_f: Vec<f64> = base.iter().map(|c| to_f64(*c)).collect();
    let base_cv = stdev(&base_f)? / fmean(&base_f)?;
    let vrat = today.volume() as f64 / (baseline as f64 / p.vrat_window as f64);

    Ok(Some(Momentum52wFacts {
        is_breakout: near_high && bullish && tight_base && volume_ok,
        close,
        high_52w,
        base_cv,
        vrat,
        near_high,
        bullish,
        tight_base,
        volume_ok,
        bar_index: n - 1,
        bar_ts_ns: today.ts_ns(),
    }))
}

/// Whether the sample coefficient of variation of `closes` (at least two, one
/// scale, positive) is strictly below `cv_bp` basis points, decided exactly.
fn cv_below(closes: &[Price], cv_bp: i64) -> Result<bool, KernelError> {
    let n = i128::try_from(closes.len()).map_err(|_| KernelError::Overflow)?;
    let mut sum: i128 = 0;
    let mut sum_sq: i128 = 0;
    for close in closes {
        let x = i128::from(close.raw());
        sum = sum.checked_add(x).ok_or(KernelError::Overflow)?;
        sum_sq = sum_sq
            .checked_add(mul(x, x)?)
            .ok_or(KernelError::Overflow)?;
    }
    // n·SS = n·Σx² − (Σx)² >= 0; stdev/mean < cv  <=>  10^8·n·(n·SS) < cv²·(n−1)·(Σx)².
    let n_ss = mul(n, sum_sq)?
        .checked_sub(mul(sum, sum)?)
        .ok_or(KernelError::Overflow)?;
    let unit_sq = mul(i128::from(BP_PER_UNIT), i128::from(BP_PER_UNIT))?;
    let lhs = mul(mul(unit_sq, n)?, n_ss)?;
    let cv = i128::from(cv_bp);
    let rhs = mul(mul(mul(cv, cv)?, n - 1)?, mul(sum, sum)?)?;
    Ok(lhs < rhs)
}

// ── rectangle breakout ───────────────────────────────────────────────────────

/// Thresholds of the rectangle detector — `RectangleParams`
/// (`rectangle_breakout.py:50-76`), fractions in basis points. [`Default`] is
/// the legacy value of every field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectangleParams {
    /// History needed before the detector evaluates (`min_bars`, 60).
    pub min_bars: usize,
    /// Trailing window the box is read from (`base_window`, 80).
    pub base_window: usize,
    /// Stage-filter moving average over the whole series (`ma_trend`, 50).
    pub ma_trend: usize,
    /// When false the moving-average test is skipped (`use_trend_filter`).
    pub use_trend_filter: bool,
    /// Swings a rail needs (`min_touches_per_rail`, 2).
    pub min_touches_per_rail: usize,
    /// A swing belongs to a rail within this fraction of it (`level_tol` 0.04 =
    /// 400 bp).
    pub level_tol_bp: i64,
    /// `(top − bottom) / bottom` must be at least this (`min_range_pct` 0.04 =
    /// 400 bp).
    pub min_range_bp: i64,
    /// … and at most this (`max_range_pct` 0.35 = 3 500 bp).
    pub max_range_bp: i64,
    /// The close must exceed the top by this fraction (`confirm_pct` 0.005 =
    /// 50 bp).
    pub confirm_bp: i64,
    /// A close within this fraction under the top is `near_top`
    /// (`near_breakout_pct` 0.03 = 300 bp).
    pub near_breakout_bp: i64,
    /// Zigzag thresholds (`atr_period`, `reversal_min_pct`,
    /// `reversal_atr_mult`, `min_leg_bars` = 14 / 0.04 / 2.0 / 3, i.e.
    /// [`SwingParams::default`]).
    pub swing: SwingParams,
}

impl Default for RectangleParams {
    fn default() -> Self {
        RectangleParams {
            min_bars: RECTANGLE_MIN_BARS,
            base_window: RECTANGLE_BASE_WINDOW,
            ma_trend: 50,
            use_trend_filter: true,
            min_touches_per_rail: 2,
            level_tol_bp: 400,
            min_range_bp: 400,
            max_range_bp: 3_500,
            confirm_bp: 50,
            near_breakout_bp: 300,
            swing: SwingParams::default(),
        }
    }
}

impl RectangleParams {
    /// Refuses a parameter that could never evaluate or that inverts a band.
    pub fn validate(&self) -> Result<(), KernelError> {
        check_window("min_bars", self.min_bars, 2)?;
        check_window("base_window", self.base_window, 2)?;
        check_window("ma_trend", self.ma_trend, 1)?;
        check_window("min_touches_per_rail", self.min_touches_per_rail, 1)?;
        check_unit_bp("level_tol_bp", self.level_tol_bp)?;
        check_unit_bp("near_breakout_bp", self.near_breakout_bp)?;
        for (name, value) in [
            ("min_range_bp", self.min_range_bp),
            ("max_range_bp", self.max_range_bp),
            ("confirm_bp", self.confirm_bp),
        ] {
            if value < 0 {
                return Err(KernelError::InvalidParameter {
                    name,
                    reason: format!("must be non-negative, got {value}"),
                });
            }
        }
        if self.min_range_bp > self.max_range_bp {
            return Err(KernelError::InvalidParameter {
                name: "min_range_bp",
                reason: format!(
                    "min_range_bp {} exceeds max_range_bp {}",
                    self.min_range_bp, self.max_range_bp
                ),
            });
        }
        Ok(())
    }
}

/// Where the latest close sits against the box (`rectangle_breakout.py:248-262`).
/// Mutually exclusive, checked in this precedence order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RectangleState {
    /// Cleared the confirm level.
    BrokeOut,
    /// Over the top, not yet confirmed.
    AboveBox,
    /// Within `near_breakout` under the top.
    NearTop,
    /// Between the rails.
    InBox,
    /// Anything else.
    BelowBox,
}

impl RectangleState {
    /// Wire label as the Python original writes it.
    pub const fn label(self) -> &'static str {
        match self {
            RectangleState::BrokeOut => "broke_out",
            RectangleState::AboveBox => "above_box",
            RectangleState::NearTop => "near_top",
            RectangleState::InBox => "in_box",
            RectangleState::BelowBox => "below_box",
        }
    }
}

/// What the rectangle detector measured — the Rust form of `RectangleResult`
/// (`rectangle_breakout.py:79-107`).
#[derive(Clone, Debug, PartialEq)]
pub struct RectangleFacts {
    /// The full structure-and-breakout verdict: no reason fired.
    pub is_rectangle_breakout: bool,
    /// `state == NearTop`. The legacy grants `SWING_BREAKOUT` on this too
    /// (`RECTANGLE_NEAR_BREAKOUT`, `stockbot/shared/contracts/strategy_catalog.py:128`);
    /// a [`Detection`] is only ever the confirmed breakout.
    pub near_breakout: bool,
    /// Where the close sits against the box.
    pub state: RectangleState,
    /// Top rail: exact mean of its swing highs (the breakout reference).
    pub box_top: ExactMean,
    /// Bottom rail: exact mean of its swing lows.
    pub box_bottom: ExactMean,
    /// `(top − bottom) / bottom` (statistic).
    pub box_width: f64,
    /// First rail touch to last rail touch, in bars.
    pub box_length_bars: usize,
    /// Swing highs in the top rail.
    pub top_touches: usize,
    /// Swing lows in the bottom rail.
    pub bottom_touches: usize,
    /// The top rail's highest member swing high — the box's top as its members printed it
    /// (`scan-setups` rule `.4`, A2's entry line; the verdict reads the mean).
    pub top_high: Price,
    /// The bottom rail's lowest member swing low — the box's floor as its members printed it
    /// (`scan-setups` rule `.4`, A2's and D1's invalidation line; the verdict reads the mean).
    pub bottom_low: Price,
    /// Largest `|price − top| / top` over the top rail (statistic).
    pub top_dispersion: f64,
    /// Largest `|price − bottom| / bottom` over the bottom rail (statistic).
    pub bottom_dispersion: f64,
    /// Rail touches alternate high/low in time.
    pub alternation_ok: bool,
    /// Close of the judged bar.
    pub close: Price,
    /// `(close − top) / top` (statistic).
    pub close_vs_top: f64,
    /// `(close − top × (1 + confirm)) / top` (statistic).
    pub breakout_margin: f64,
    /// The stage-filter moving average; `None` when fewer bars than its period.
    pub ma_trend: Option<f64>,
    /// Reasons in the legacy order (`rectangle_breakout.py:227-245`).
    pub reasons: Vec<&'static str>,
    /// Index of the judged bar.
    pub bar_index: usize,
    /// Timestamp of the judged bar.
    pub bar_ts_ns: i64,
}

impl RectangleFacts {
    /// The detection, when the breakout is confirmed: the top rail rounded to
    /// the nearest tick of the bars' grid (it becomes a trigger, which the
    /// legacy rounds to the nearest valid price, `trade_plan.py:830`) and the
    /// bottom rail rounded down (a floor is never raised, the level map's
    /// padding rule).
    ///
    /// Rounding the mean to the bars' grid first and to the exchange grid later
    /// can differ from the legacy's single rounding of the float mean by one
    /// exchange tick when the mean lies within half a grid unit under a tick
    /// midpoint: for whole-won highs on the KRX grid that needs an odd rail of
    /// eleven or more swings in the 10-won band, but off-grid (adjusted) highs
    /// reach it with two. [`RectangleFacts::box_top`] keeps the exact ratio for
    /// a caller that must round once.
    pub fn detection(&self) -> Result<Option<Detection>, KernelError> {
        if !self.is_rectangle_breakout {
            return Ok(None);
        }
        Ok(Some(Detection {
            detector: Detector::Rectangle,
            breakout_level: self.box_top.to_price(RoundMode::Nearest)?,
            base_low: Some(self.box_bottom.to_price(RoundMode::Down)?),
            bar_index: self.bar_index,
            bar_ts_ns: self.bar_ts_ns,
        }))
    }
}

/// Rectangle (box) breakout on the latest completed bar, legacy defaults.
///
/// `Ok(None)` = not evaluated (fewer than [`RECTANGLE_MIN_BARS`] bars, or no
/// swing high or no swing low to build a rail from) **or** evaluated without a
/// confirmed breakout; use [`rectangle_facts`] to tell them apart.
pub fn rectangle(d1: &[Bar]) -> Result<Option<Detection>, KernelError> {
    match rectangle_facts(d1, None)? {
        Some(facts) => facts.detection(),
        None => Ok(None),
    }
}

/// The measured facts behind [`rectangle`] — `detect_rectangle_breakout`
/// (`rectangle_breakout.py:157-283`).
///
/// 1. The box is read from the last `base_window` bars (all of them when
///    fewer); its rails come from the causal zigzag over that window **minus**
///    the judged bar, so the latest close can never confirm a rail pivot
///    (`:183-198`).
/// 2. Each rail is the largest cluster of like-kind swings seeded at some swing
///    and re-filtered against its running mean until every member lies within
///    `level_tol` of it; more members win, then the tighter dispersion, then
///    the earlier seed (`_cluster_rail`, `:110-154`). Membership and the
///    dispersion order are exact ratios.
/// 3. Verdict (`:226-246`): close above the stage MA (whole series, judged close
///    included), `>= min_touches_per_rail` on both rails, width inside
///    `[min_range, max_range]`, touches alternating in time, and
///    `close > top × (1 + confirm)`.
///
/// `Ok(None)` when the history is shorter than `min_bars`, the MA is
/// unavailable while the trend filter is on, or either rail has no swing.
pub fn rectangle_facts(
    d1: &[Bar],
    params: Option<&RectangleParams>,
) -> Result<Option<RectangleFacts>, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(d1)?;
    check_positive_prices(d1)?;
    let n = d1.len();
    if n < p.min_bars {
        return Ok(None);
    }
    let base = &d1[n.saturating_sub(p.base_window)..];
    let today = &d1[n - 1];
    let close = today.close();

    let ma = if n >= p.ma_trend {
        let tail: Vec<Price> = d1[n - p.ma_trend..].iter().map(Bar::close).collect();
        Some(ExactMean::of(&tail)?)
    } else {
        None
    };
    if p.use_trend_filter && ma.is_none() {
        return Ok(None);
    }

    let swings = detect_swings(&base[..base.len() - 1], &p.swing, None)?;
    let highs: Vec<Swing> = swings
        .iter()
        .filter(|s| s.kind == SwingKind::High)
        .copied()
        .collect();
    let lows: Vec<Swing> = swings
        .iter()
        .filter(|s| s.kind == SwingKind::Low)
        .copied()
        .collect();
    let (Some(top), Some(bottom)) = (
        cluster_rail(&highs, p.level_tol_bp)?,
        cluster_rail(&lows, p.level_tol_bp)?,
    ) else {
        return Ok(None);
    };
    // The rails' extreme members (reported only; a rail always holds one).
    let (Some(top_high), Some(bottom_low)) = (
        top.members.iter().map(|s| s.price).max_by_key(|p| p.raw()),
        bottom
            .members
            .iter()
            .map(|s| s.price)
            .min_by_key(|p| p.raw()),
    ) else {
        return Ok(None);
    };

    let (top_sum, top_count) = (i128::from(top.mean.sum), i128::from(top.mean.count));
    let (bottom_sum, bottom_count) = (i128::from(bottom.mean.sum), i128::from(bottom.mean.count));
    let unit = i128::from(BP_PER_UNIT);
    let c = i128::from(close.raw());

    // width = (top − bottom) / bottom = (St·cb − Sb·ct) / (Sb·ct), exactly.
    let width_num = mul(top_sum, bottom_count)?
        .checked_sub(mul(bottom_sum, top_count)?)
        .ok_or(KernelError::Overflow)?;
    let width_den = mul(bottom_sum, top_count)?;
    let too_narrow = mul(width_num, unit)? < mul(i128::from(p.min_range_bp), width_den)?;
    let too_wide = mul(width_num, unit)? > mul(i128::from(p.max_range_bp), width_den)?;

    let mut rail_idxs: Vec<usize> = top.members.iter().map(|s| s.idx).collect();
    rail_idxs.extend(bottom.members.iter().map(|s| s.idx));
    let box_length_bars = match (rail_idxs.iter().min(), rail_idxs.iter().max()) {
        (Some(lo), Some(hi)) => hi - lo + 1,
        _ => 0,
    };
    // Rail marks in time; a swing high and a swing low never share a bar.
    let mut marks: Vec<(usize, SwingKind)> = top
        .members
        .iter()
        .chain(bottom.members.iter())
        .map(|s| (s.idx, s.kind))
        .collect();
    marks.sort_by_key(|&(idx, kind)| (idx, kind == SwingKind::Low));
    let alternation_ok = marks.windows(2).all(|pair| pair[0].1 != pair[1].1);

    // close > top × (1 + confirm)  <=>  close·ct·10^4 > St·(10^4 + confirm_bp).
    let confirmed = mul(mul(c, top_count)?, unit)? > mul(top_sum, unit + i128::from(p.confirm_bp))?;
    let above_top = mul(c, top_count)? > top_sum;
    let near_top =
        mul(mul(c, top_count)?, unit)? >= mul(top_sum, unit - i128::from(p.near_breakout_bp))?;
    let in_box = mul(c, bottom_count)? >= bottom_sum && mul(c, top_count)? <= top_sum;
    let below_trend = match ma {
        Some(ma) if p.use_trend_filter => mul(c, i128::from(ma.count))? <= i128::from(ma.sum),
        _ => false,
    };

    let mut reasons: Vec<&'static str> = Vec::new();
    if below_trend {
        reasons.push("close_below_trend");
    }
    if top.members.len() < p.min_touches_per_rail {
        reasons.push("too_few_top_touches");
    }
    if bottom.members.len() < p.min_touches_per_rail {
        reasons.push("too_few_bottom_touches");
    }
    if too_narrow {
        reasons.push("box_too_narrow");
    }
    if too_wide {
        reasons.push("box_too_wide");
    }
    if !alternation_ok {
        reasons.push("touches_not_alternating");
    }
    if !confirmed {
        reasons.push("no_breakout");
    }

    let state = if confirmed {
        RectangleState::BrokeOut
    } else if above_top {
        RectangleState::AboveBox
    } else if near_top {
        RectangleState::NearTop
    } else if in_box {
        RectangleState::InBox
    } else {
        RectangleState::BelowBox
    };

    // Reported statistics, in the legacy operation order.
    let (top_f, bottom_f, close_f) = (top.mean.stat(), bottom.mean.stat(), to_f64(close));
    let confirm_f = top_f * (1.0 + p.confirm_bp as f64 / BP_PER_UNIT as f64);
    Ok(Some(RectangleFacts {
        is_rectangle_breakout: reasons.is_empty(),
        near_breakout: state == RectangleState::NearTop,
        state,
        box_top: top.mean,
        box_bottom: bottom.mean,
        box_width: (top_f - bottom_f) / bottom_f,
        box_length_bars,
        top_touches: top.members.len(),
        bottom_touches: bottom.members.len(),
        top_high,
        bottom_low,
        top_dispersion: top.dispersion,
        bottom_dispersion: bottom.dispersion,
        alternation_ok,
        close,
        close_vs_top: (close_f - top_f) / top_f,
        breakout_margin: (close_f - confirm_f) / top_f,
        ma_trend: ma.map(|m| m.stat()),
        reasons,
        bar_index: n - 1,
        bar_ts_ns: today.ts_ns(),
    }))
}

/// One rail: its member swings, their exact mean, and the dispersion both as
/// the exact largest deviation `max |count·price − sum|` (over `sum`) and as
/// the reported statistic.
struct Rail {
    members: Vec<Swing>,
    mean: ExactMean,
    spread: i128,
    dispersion: f64,
}

/// `|price − sum/count| <= tol × sum/count`, i.e.
/// `|count·price − sum| · 10^4 <= tol_bp · sum`, exactly.
fn within(price: Price, sum: i128, count: i128, tol_bp: i64) -> Result<bool, KernelError> {
    let deviation = mul(count, i128::from(price.raw()))?
        .checked_sub(sum)
        .ok_or(KernelError::Overflow)?
        .abs();
    Ok(mul(deviation, i128::from(BP_PER_UNIT))? <= mul(i128::from(tol_bp), sum)?)
}

/// The largest rail among like-kind `pts` (`_cluster_rail`,
/// `rectangle_breakout.py:110-154`); `None` when `pts` is empty.
fn cluster_rail(pts: &[Swing], tol_bp: i64) -> Result<Option<Rail>, KernelError> {
    let mut best: Option<Rail> = None;
    for anchor in pts {
        let seed = i128::from(anchor.price.raw());
        if seed <= 0 {
            continue;
        }
        let mut members: Vec<Swing> = Vec::new();
        for s in pts {
            if within(s.price, seed, 1, tol_bp)? {
                members.push(*s);
            }
        }
        // Re-filter against the running mean until stable; the set only
        // shrinks, so this terminates.
        let mut mean: Option<ExactMean> = None;
        while !members.is_empty() {
            let prices: Vec<Price> = members.iter().map(|s| s.price).collect();
            let current = ExactMean::of(&prices)?;
            mean = Some(current);
            if current.sum <= 0 {
                break;
            }
            let (sum, count) = (i128::from(current.sum), i128::from(current.count));
            let mut refined: Vec<Swing> = Vec::with_capacity(members.len());
            for s in &members {
                if within(s.price, sum, count, tol_bp)? {
                    refined.push(*s);
                }
            }
            if refined.len() == members.len() {
                break;
            }
            members = refined;
        }
        let Some(mean) = mean else { continue };
        if members.is_empty() || mean.sum <= 0 {
            continue;
        }
        let (sum, count) = (i128::from(mean.sum), i128::from(mean.count));
        let level = mean.stat();
        let mut spread: i128 = 0;
        let mut dispersion = 0.0f64;
        for s in &members {
            let deviation = mul(count, i128::from(s.price.raw()))?
                .checked_sub(sum)
                .ok_or(KernelError::Overflow)?
                .abs();
            spread = spread.max(deviation);
            dispersion = dispersion.max((to_f64(s.price) - level).abs() / level);
        }
        let better = match &best {
            None => true,
            Some(b) => {
                members.len() > b.members.len()
                    || (members.len() == b.members.len()
                        && mul(spread, i128::from(b.mean.sum))?
                            < mul(b.spread, i128::from(mean.sum))?)
            }
        };
        if better {
            best = Some(Rail {
                members,
                mean,
                spread,
                dispersion,
            });
        }
    }
    Ok(best)
}

// ── stale breakout ───────────────────────────────────────────────────────────

/// Has price already run so far past a breakout entry that waiting for it is a
/// fake scenario? `(last − level) / last > 10 %`, exactly
/// (`is_stale_breakout`, `scenario_template.py:274-311`; applied to breakout
/// setups only, `trade_plan.py:849-856`).
///
/// The legacy passes the **tick-rounded** entry as `level`
/// (`trade_plan.py:830`). `last <= level` is never stale: the setup is still
/// waiting. The two prices may carry different scales; both are widened to the
/// larger one (never rounded). A non-positive price is malformed input, where
/// the legacy answers `False`.
pub fn breakout_is_stale(last_price: Price, level: Price) -> Result<bool, KernelError> {
    for (name, value) in [("last_price", last_price), ("level", level)] {
        if value.raw() <= 0 {
            return Err(KernelError::InvalidParameter {
                name,
                reason: format!("a breakout price must be positive, got raw {}", value.raw()),
            });
        }
    }
    let scale = last_price.scale().max(level.scale());
    let last = i128::from(last_price.normalize_to(scale)?.raw());
    let entry = i128::from(level.normalize_to(scale)?.raw());
    if last <= entry {
        return Ok(false);
    }
    Ok(mul(last - entry, i128::from(BP_PER_UNIT))? > mul(i128::from(STALE_BREAKOUT_BP), last)?)
}
