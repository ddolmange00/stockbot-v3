//! Key-level sources for the multi-timeframe level map, and the breakout stop
//! structure read off it (S-4b, `WAVE4_CONTRACT`).
//!
//! [`build_key_levels`] fills the existing
//! [`KeyLevels`](crate::structure::level_map::KeyLevels) from completed daily
//! bars, the completed weekly bars the caller derives from them, and the
//! breakout detections of the latest bar — the v1 subset of the legacy
//! assembly in `stockbot/app/scan/candidate_writer.py:357-414`:
//!
//! | `KeyLevels` field | legacy producer | here |
//! |---|---|---|
//! | `prior_high` / `prior_low` | `bar.prior_*` = the completed bar **before** the latest one (`stockbot/markets/kr/sources/krx_bar_provider.py:382-399`) | [`prior_levels`] |
//! | `prior_close` | `limit_up_engine`: `hist[-2].close` (`stockbot/markets/kr/signals/limit_up.py:79-125`) | [`prior_levels`] |
//! | `weekly_support` / `weekly_resistance` | `weekly_levels_engine` (`stockbot/structure/producers/weekly_levels.py:79-123`) | [`weekly_swing_levels`] |
//! | `ma_support` / `ma_resistance` | `ma_levels_engine` (`stockbot/structure/producers/ma_levels.py:69-117`) | [`ma_levels`] |
//! | `trendline_support` / `trendline_resistance` | `trendline_levels_engine` (`stockbot/strategies/signals/specialists/adapters/cohort.py:383-411`) | [`compute_trendlines`] |
//! | `support` / `resistance` | the firing detectors' stamps, merged buy-below **min** / break-above **max** (`stockbot/strategies/ranking/candidate_ranker.py:269-276,814-817`) | [`Detection`] |
//!
//! Every legacy engine above judges against `price = hist[-1].close` and, where
//! it needs one, `atr = wilder_atr(hist, 14)` (`cohort.py:300,327,389`); here
//! both are explicit inputs so a caller can also re-derive the relation at a
//! later price.
//!
//! **Not covered in v1** (each field stays `None`): `fib_support` /
//! `fib_resistance` (`fibonacci_levels.py`), `vp_poc` / `vp_vah` / `vp_val` and
//! `supply_zone_*` (`overhead_supply.py`), `support_zone_*` /
//! `resistance_zone_*` (the ranker's confluence clusters, `level_confluence.py`
//! — they re-state coordinates of levels the merge clusters anyway, so they
//! move a zone's strength rather than its bounds), `pattern_target` (a
//! measured-move target, above any breakout anchor), `limit_up_price`, the
//! support/resistance of the other fourteen breakout detectors (VCP, cup and
//! handle, …), and the intraday or news fields (`vwap`, `orb_*`,
//! `premarket_*`, `intraday_swing_low`, `catalyst_age_sec`). Fibonacci, volume
//! profile and the other detectors can place a support zone nearer than the v1
//! sources do, so the v1 base low is at least as deep as the legacy one would
//! have been with them.
//!
//! [`resolve_base_low`] is the legacy `resolve_structure_stop_floor` for
//! `stop_structure = base_low` (`stockbot/scenario/trade_plan.py:164-177,
//! 225-262`): the nearest support zone strictly below the entry anchor, kept
//! only when it is at most `3.0 × ATR` deep, with the provenance that says why
//! it was or was not kept. The stop arithmetic on top of that floor belongs to
//! the scenario factory.
//!
//! Prices are integer ticks on the bars' one scale. Levels that are averages
//! (moving averages) are rounded **outward** onto that grid — a support down, a
//! resistance up — so a floor is never raised and a ceiling never lowered, the
//! rule the level map's own padding follows; the unrounded statistic is kept
//! beside the price for parity.

use stock_domain::numeric::{Price, RoundMode};

use crate::bar::{Bar, check_series, to_f64};
use crate::error::KernelError;
use crate::indicators::AtrValue;
use crate::structure::breakout::{Detection, ExactMean, check_positive_prices};
use crate::structure::level_map::{KeyLevels, LevelZone, nearest_support_zone};
use crate::structure::swings::{SwingKind, SwingParams, detect_swings};
use crate::structure::trendline::{TrendlineParams, compute_trendlines};

/// Completed weekly bars below which weekly levels are undefined
/// (`WeeklyLevelParams.min_weeks`, `weekly_levels.py:42`).
pub const WEEKLY_MIN_WEEKS: usize = 20;

/// Completed daily bars below which the legacy weekly aggregation refuses to
/// run at all (`WeeklyAggParams.min_daily_bars`, `weekly_bars.py:59`).
/// [`build_key_levels`] applies it to its daily input.
pub const WEEKLY_AGG_MIN_DAILY_BARS: usize = 60;

/// Korean HTS standard moving averages (`_DEFAULT_MA_PERIODS`, `ma_levels.py:36`).
pub const MA_LEVEL_PERIODS: [usize; 5] = [5, 20, 60, 120, 224];

/// A moving average is a level only within this many ATRs of price
/// (`MaLevelParams.max_dist_atr`, `ma_levels.py:45`).
pub const MA_LEVEL_MAX_DIST_ATR: f64 = 2.0;

/// Deepest base accepted below the entry anchor, in ATRs
/// (`BREAKOUT_BASE_MAX_ATR`, `trade_plan.py:169`; an UNMEASURED prior there).
pub const BREAKOUT_BASE_MAX_ATR: f64 = 3.0;

// ── prior session ────────────────────────────────────────────────────────────

/// High, low and close of the completed bar before the latest one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PriorLevels {
    /// `prior_high`.
    pub high: Price,
    /// `prior_low`.
    pub low: Price,
    /// `prior_close`.
    pub close: Price,
}

/// Prior-session levels of `d1` (completed daily bars, oldest first): the bar
/// before the latest, as the legacy scan stamps them (`krx_bar_provider.py:
/// 382-399`, `limit_up.py:99`). `Ok(None)` with fewer than two bars.
///
/// One deliberate difference: the legacy stamps `prior_close` only through the
/// limit-up engine, which skips a non-standard price band (`limit_up.py:103-108`).
/// It is carried unconditionally here — `prior_close` is not a zone (it only
/// feeds the static-VI advisory level), so no support zone can move because of it.
pub fn prior_levels(d1: &[Bar]) -> Result<Option<PriorLevels>, KernelError> {
    check_series(d1)?;
    check_positive_prices(d1)?;
    let n = d1.len();
    if n < 2 {
        return Ok(None);
    }
    let prior = &d1[n - 2];
    Ok(Some(PriorLevels {
        high: prior.high(),
        low: prior.low(),
        close: prior.close(),
    }))
}

// ── weekly swings ────────────────────────────────────────────────────────────

/// Weekly-level thresholds (`WeeklyLevelParams`, `weekly_levels.py:37-48`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeeklyLevelParams {
    /// Completed weeks needed (`min_weeks`, 20).
    pub min_weeks: usize,
    /// Weekly zigzag; the legacy sets only `min_leg_bars = swing_n = 3`, which
    /// is [`SwingParams::default`] (`weekly_levels.py:41,113`).
    pub swing: SwingParams,
}

impl Default for WeeklyLevelParams {
    fn default() -> Self {
        WeeklyLevelParams {
            min_weeks: WEEKLY_MIN_WEEKS,
            swing: SwingParams::default(),
        }
    }
}

/// Nearest weekly swing low below and swing high above a price.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeeklyLevels {
    /// Highest confirmed weekly swing low strictly below price.
    pub support: Option<Price>,
    /// Lowest confirmed weekly swing high strictly above price.
    pub resistance: Option<Price>,
    /// Completed weekly bars that were read.
    pub n_weeks: usize,
}

/// Weekly swing support/resistance — `compute_weekly_levels`
/// (`weekly_levels.py:79-123`) minus its aggregation step.
///
/// `w1` are **completed** weekly bars, oldest first, derived by the caller
/// (`WAVE4_CONTRACT` C10: a D1 → W1 roll-up). The legacy aggregates ISO weeks
/// of the daily history and drops the latest week **unconditionally**, even
/// when it is complete, because it has no calendar (`weekly_bars.py:102-122`);
/// a caller that witnesses a week's completion may include it, and to
/// reproduce the legacy exactly it must drop that week.
///
/// The zigzag runs over the whole of `w1`, and a zigzag depends on where its
/// series starts (the first extreme is bar 0), so the weekly levels depend on
/// how much history the caller passes — the legacy scan read 420-450 calendar
/// days of daily bars (`krx_bar_provider.py:122`, `live_providers.py:1159`).
///
/// `Ok(None)` when fewer than `min_weeks` weeks or no confirmed swing at all;
/// otherwise each side is present only if such a swing exists (`strict <`/`>`).
pub fn weekly_swing_levels(
    w1: &[Bar],
    price: Price,
    params: Option<&WeeklyLevelParams>,
) -> Result<Option<WeeklyLevels>, KernelError> {
    let p = params.copied().unwrap_or_default();
    if p.min_weeks < 1 {
        return Err(KernelError::InvalidParameter {
            name: "min_weeks",
            reason: "must be >= 1".to_string(),
        });
    }
    check_series(w1)?;
    check_positive_prices(w1)?;
    check_price(price)?;
    check_bar_scale(w1, price)?;
    if w1.len() < p.min_weeks {
        return Ok(None);
    }
    let swings = detect_swings(w1, &p.swing, None)?;
    if swings.is_empty() {
        return Ok(None);
    }
    let support = swings
        .iter()
        .filter(|s| s.kind == SwingKind::Low && s.price.raw() < price.raw())
        .map(|s| s.price)
        .max_by_key(|level| level.raw());
    let resistance = swings
        .iter()
        .filter(|s| s.kind == SwingKind::High && s.price.raw() > price.raw())
        .map(|s| s.price)
        .min_by_key(|level| level.raw());
    Ok(Some(WeeklyLevels {
        support,
        resistance,
        n_weeks: w1.len(),
    }))
}

// ── moving averages ──────────────────────────────────────────────────────────

/// Moving-average level thresholds (`MaLevelParams`, `ma_levels.py:39-57`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaLevelParams {
    /// Close-SMA periods (`periods`, [`MA_LEVEL_PERIODS`]).
    pub periods: &'static [usize],
    /// Proximity gate `|price − MA| <= max_dist_atr × ATR`
    /// ([`MA_LEVEL_MAX_DIST_ATR`]).
    pub max_dist_atr: f64,
}

impl Default for MaLevelParams {
    fn default() -> Self {
        MaLevelParams {
            periods: &MA_LEVEL_PERIODS,
            max_dist_atr: MA_LEVEL_MAX_DIST_ATR,
        }
    }
}

impl MaLevelParams {
    /// Refuses what the legacy `__post_init__` refuses (`ma_levels.py:47-57`).
    pub fn validate(&self) -> Result<(), KernelError> {
        if self.periods.is_empty() || self.periods.contains(&0) {
            return Err(KernelError::InvalidParameter {
                name: "periods",
                reason: format!("must be non-empty periods >= 1, got {:?}", self.periods),
            });
        }
        if !self.max_dist_atr.is_finite() || self.max_dist_atr <= 0.0 {
            return Err(KernelError::InvalidParameter {
                name: "max_dist_atr",
                reason: format!("must be finite > 0, got {}", self.max_dist_atr),
            });
        }
        Ok(())
    }
}

/// One moving-average level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MaLevel {
    /// The level on the tick grid (support rounded down, resistance up).
    pub value: Price,
    /// The moving average itself, in price units — the parity coordinate.
    pub value_stat: f64,
    /// Its period.
    pub period: usize,
}

/// Nearest moving averages below and above a price.
#[derive(Clone, Debug, PartialEq)]
pub struct MaLevels {
    /// Highest near MA strictly below price.
    pub support: Option<MaLevel>,
    /// Lowest near MA strictly above price.
    pub resistance: Option<MaLevel>,
    /// Periods that passed the proximity gate on either side, in period order.
    pub near_periods: Vec<usize>,
}

/// Moving-average support/resistance — `compute_ma_levels`
/// (`ma_levels.py:69-117`).
///
/// Each period's close SMA (skipped while the history is shorter) is a level
/// only when `|price − MA| <= max_dist_atr × ATR`; an MA exactly at price is
/// neither side. The support is the highest such MA below price and the
/// resistance the lowest above it (a tie between periods resolves as the
/// legacy tuple `max`/`min` does: larger period below, smaller above).
///
/// The SMA is the exact mean of the closes; its statistic is the legacy float
/// (`sum(closes[-w:]) / w`, bit-identical for whole-tick prices). `Ok(None)`
/// when no MA passes the gate.
pub fn ma_levels(
    d1: &[Bar],
    price: Price,
    atr: AtrValue,
    params: Option<&MaLevelParams>,
) -> Result<Option<MaLevels>, KernelError> {
    let p = params.copied().unwrap_or_default();
    p.validate()?;
    check_series(d1)?;
    check_positive_prices(d1)?;
    check_price(price)?;
    check_bar_scale(d1, price)?;
    check_atr_scale(atr, price)?;

    let closes: Vec<Price> = d1.iter().map(Bar::close).collect();
    let price_f = to_f64(price);
    let max_dist = p.max_dist_atr * atr.stat();
    let mut below: Option<(f64, usize, ExactMean)> = None;
    let mut above: Option<(f64, usize, ExactMean)> = None;
    let mut near_periods: Vec<usize> = Vec::new();
    for &period in p.periods {
        if closes.len() < period {
            continue;
        }
        let mean = ExactMean::of(&closes[closes.len() - period..])?;
        let ma = mean.stat();
        if (price_f - ma).abs() > max_dist {
            continue;
        }
        if ma < price_f {
            near_periods.push(period);
            if below.is_none_or(|(b, bp, _)| ma > b || (ma == b && period > bp)) {
                below = Some((ma, period, mean));
            }
        } else if ma > price_f {
            near_periods.push(period);
            if above.is_none_or(|(a, ap, _)| ma < a || (ma == a && period < ap)) {
                above = Some((ma, period, mean));
            }
        }
    }
    if below.is_none() && above.is_none() {
        return Ok(None);
    }
    let level = |side: Option<(f64, usize, ExactMean)>, mode: RoundMode| {
        side.map(|(stat, period, mean)| {
            Ok::<MaLevel, KernelError>(MaLevel {
                value: mean.to_price(mode)?,
                value_stat: stat,
                period,
            })
        })
        .transpose()
    };
    Ok(Some(MaLevels {
        support: level(below, RoundMode::Down)?,
        resistance: level(above, RoundMode::Up)?,
        near_periods,
    }))
}

// ── assembly ─────────────────────────────────────────────────────────────────

/// Everything [`build_key_levels`] reads.
#[derive(Clone, Copy, Debug)]
pub struct KeyLevelInputs<'a> {
    /// Completed daily bars, oldest first; the last one is the latest session.
    pub d1: &'a [Bar],
    /// Completed weekly bars derived from the daily lane (see
    /// [`weekly_swing_levels`]).
    pub w1: &'a [Bar],
    /// Price the levels are sided against; the legacy engines use the latest
    /// completed daily close.
    pub price: Price,
    /// Daily ATR(14); without it the moving-average and trendline sources are
    /// not evaluated, as in the legacy engines (`cohort.py:333-335,395-397`).
    pub atr: Option<AtrValue>,
    /// The latest bar's breakout detections.
    pub detections: &'a [Detection],
}

/// Parameters of every v1 source; [`Default`] is the legacy value throughout.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyLevelParams {
    /// Weekly swing levels.
    pub weekly: WeeklyLevelParams,
    /// Moving-average levels.
    pub ma: MaLevelParams,
    /// Trendline levels (the existing kernel's defaults).
    pub trendline: TrendlineParams,
}

/// One instrument's v1 [`KeyLevels`] (module doc for the source table and what
/// v1 leaves out).
///
/// A source that cannot evaluate leaves its fields `None`: fewer than two daily
/// bars (prior levels), fewer than [`WEEKLY_AGG_MIN_DAILY_BARS`] daily bars or
/// [`WEEKLY_MIN_WEEKS`] weeks (weekly levels), no ATR (moving averages and
/// trendlines). Detections merge as the legacy ranker merges specialist stamps:
/// `resistance` is the highest breakout level, `support` the lowest detector
/// base floor. Every input must share `price`'s scale.
pub fn build_key_levels(
    inputs: &KeyLevelInputs<'_>,
    params: Option<&KeyLevelParams>,
) -> Result<KeyLevels, KernelError> {
    let p = params.copied().unwrap_or_default();
    let price = inputs.price;
    check_price(price)?;
    for bars in [inputs.d1, inputs.w1] {
        check_series(bars)?;
        check_positive_prices(bars)?;
        check_bar_scale(bars, price)?;
    }
    if let Some(atr) = inputs.atr {
        check_atr_scale(atr, price)?;
    }
    for detection in inputs.detections {
        check_level_scale(detection.breakout_level, price)?;
        if let Some(low) = detection.base_low {
            check_level_scale(low, price)?;
        }
    }

    let mut kl = KeyLevels::new(price.scale())?;
    if let Some(prior) = prior_levels(inputs.d1)? {
        kl.prior_high = Some(prior.high);
        kl.prior_low = Some(prior.low);
        kl.prior_close = Some(prior.close);
    }
    if inputs.d1.len() >= WEEKLY_AGG_MIN_DAILY_BARS
        && let Some(weekly) = weekly_swing_levels(inputs.w1, price, Some(&p.weekly))?
    {
        kl.weekly_support = weekly.support;
        kl.weekly_resistance = weekly.resistance;
    }
    if let Some(atr) = inputs.atr {
        if let Some(ma) = ma_levels(inputs.d1, price, atr, Some(&p.ma))? {
            kl.ma_support = ma.support.map(|l| l.value);
            kl.ma_resistance = ma.resistance.map(|l| l.value);
        }
        if let Some(lines) = compute_trendlines(inputs.d1, price, atr, Some(&p.trendline))? {
            kl.trendline_support = lines.support;
            kl.trendline_resistance = lines.resistance;
        }
    }
    for detection in inputs.detections {
        let level = detection.breakout_level;
        kl.resistance = Some(match kl.resistance {
            Some(current) if current.raw() >= level.raw() => current,
            _ => level,
        });
        if let Some(low) = detection.base_low {
            kl.support = Some(match kl.support {
                Some(current) if current.raw() <= low.raw() => current,
                _ => low,
            });
        }
    }
    kl.validate()?;
    Ok(kl)
}

// ── breakout base low ────────────────────────────────────────────────────────

/// Why a breakout's structure floor is what it is — the legacy `FLOOR_SOURCE_*`
/// vocabulary for `stop_structure = base_low` (`trade_plan.py:172-177`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BaseLowProvenance {
    /// A support zone within the depth cap: its low is the floor.
    Found,
    /// No support zone strictly below the anchor: fall back to the declared level.
    Absent,
    /// The nearest zone is deeper than the cap: fall back to the declared level.
    TooDeep,
    /// No usable anchor or ATR, so nothing was measured: fall back to the
    /// declared level.
    NoInput,
}

impl BaseLowProvenance {
    /// Wire label, verbatim from the legacy vocabulary (`trade_plan.py:174-177`;
    /// the found case is `"base_low"`).
    pub const fn label(self) -> &'static str {
        match self {
            BaseLowProvenance::Found => "base_low",
            BaseLowProvenance::Absent => "base_low_absent",
            BaseLowProvenance::TooDeep => "base_low_too_deep",
            BaseLowProvenance::NoInput => "base_low_no_input",
        }
    }
}

/// The outcome of [`resolve_base_low`].
#[derive(Clone, Debug, PartialEq)]
pub struct BaseLowResolution {
    /// Why.
    pub provenance: BaseLowProvenance,
    /// The zone that was measured: present for [`BaseLowProvenance::Found`]
    /// and [`BaseLowProvenance::TooDeep`] (the evidence of the refusal), absent
    /// otherwise.
    pub zone: Option<LevelZone>,
}

impl BaseLowResolution {
    /// The structure floor: the zone's low when found, else `declared` — for
    /// S04 the candidate's flat `resistance`, its `stop_source`
    /// (`strategy_spec.py:379`, read by `resolve_stop_source_level`,
    /// `strategy_spec.py:739-761`), exactly as the legacy falls back.
    pub fn floor(&self, declared: Option<Price>) -> Option<Price> {
        match (self.provenance, &self.zone) {
            (BaseLowProvenance::Found, Some(zone)) => Some(zone.lo),
            _ => declared,
        }
    }
}

/// The breakout base low — `resolve_structure_stop_floor` for
/// `stop_structure = base_low` (`trade_plan.py:225-262`).
///
/// 1. No positive `anchor` or no ATR → [`BaseLowProvenance::NoInput`]
///    (`:250-253`). The legacy anchor is the **planned entry**, the
///    tick-rounded trigger (`trade_plan.py:830,875-877`), never a fill price.
/// 2. The nearest support zone strictly below the anchor — the same selection
///    as [`nearest_support_zone_below`](crate::structure::level_map::nearest_support_zone_below)
///    with `include_at = false`, the legacy default (`:254`), read through
///    [`nearest_support_zone`] so the zone's unrounded bounds come along. None,
///    or a low that is not a positive price below the anchor →
///    [`BaseLowProvenance::Absent`] (`:255-259`).
/// 3. `anchor − lo > max_depth_atr × ATR` → [`BaseLowProvenance::TooDeep`]
///    (`:260-261`), measured on the zone's tick `lo` — the floor this function
///    hands out — with the expression `SWING_SCENARIO_FACTORY_V1` uses
///    (`stock_strategy::lifecycle::factory`), so the two never disagree. The
///    legacy measures its float low; a padded zone's tick `lo` sits under its
///    unrounded bound by less than one tick.
/// 4. Otherwise [`BaseLowProvenance::Found`].
///
/// `max_depth_atr` is [`BREAKOUT_BASE_MAX_ATR`] for the legacy behaviour; a
/// non-finite or non-positive value is refused (the legacy env override falls
/// back to the default instead, `trade_plan.py:213-222`).
pub fn resolve_base_low(
    kl: &KeyLevels,
    anchor: Option<Price>,
    atr: Option<AtrValue>,
    max_depth_atr: f64,
) -> Result<BaseLowResolution, KernelError> {
    if !max_depth_atr.is_finite() || max_depth_atr <= 0.0 {
        return Err(KernelError::InvalidParameter {
            name: "max_depth_atr",
            reason: format!("must be finite > 0, got {max_depth_atr}"),
        });
    }
    kl.validate()?;
    let (Some(anchor), Some(atr)) = (anchor.filter(|a| a.raw() > 0), atr) else {
        return Ok(BaseLowResolution {
            provenance: BaseLowProvenance::NoInput,
            zone: None,
        });
    };
    let Some(zone) = nearest_support_zone(kl, anchor, Some(atr), None, false)? else {
        return Ok(BaseLowResolution {
            provenance: BaseLowProvenance::Absent,
            zone: None,
        });
    };
    if zone.lo.raw() <= 0 || zone.lo.raw() >= anchor.raw() {
        return Ok(BaseLowResolution {
            provenance: BaseLowProvenance::Absent,
            zone: None,
        });
    }
    let provenance = if to_f64(anchor) - to_f64(zone.lo) > max_depth_atr * atr.stat() {
        BaseLowProvenance::TooDeep
    } else {
        BaseLowProvenance::Found
    };
    Ok(BaseLowResolution {
        provenance,
        zone: Some(zone),
    })
}

// ── input checks ─────────────────────────────────────────────────────────────

fn check_price(price: Price) -> Result<(), KernelError> {
    if price.raw() <= 0 {
        return Err(KernelError::InvalidParameter {
            name: "price",
            reason: format!("must be a positive price, got raw {}", price.raw()),
        });
    }
    Ok(())
}

fn check_bar_scale(bars: &[Bar], price: Price) -> Result<(), KernelError> {
    match bars.first() {
        Some(first) if first.price_scale() != price.scale() => Err(KernelError::MixedScale {
            left: price.scale(),
            right: first.price_scale(),
        }),
        _ => Ok(()),
    }
}

fn check_atr_scale(atr: AtrValue, price: Price) -> Result<(), KernelError> {
    if atr.price_scale() != price.scale() {
        return Err(KernelError::MixedScale {
            left: price.scale(),
            right: atr.price_scale(),
        });
    }
    Ok(())
}

fn check_level_scale(level: Price, price: Price) -> Result<(), KernelError> {
    if level.scale() != price.scale() {
        return Err(KernelError::MixedScale {
            left: price.scale(),
            right: level.scale(),
        });
    }
    Ok(())
}
