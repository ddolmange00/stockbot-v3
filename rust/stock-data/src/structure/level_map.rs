//! Multi-timeframe confluence level map — the Rust port of
//! `stockbot/structure/level_map.py`.
//!
//! One instrument's *confirmed* level scalars (weekly swings, daily structure,
//! volume profile, moving averages, trendlines, patterns, fibonacci, intraday)
//! are merged into one zone map:
//!
//! ```text
//! strength = Σ member source_weight  +  diversity_bonus × (distinct families - 1)
//! ```
//!
//! Every weight, tolerance and bonus is a literature *prior* carried over from
//! the Python original and exposed on [`LevelMapParams`] — none of them is a
//! hard-coded verdict.
//!
//! The merge is pure and order-independent: the collected levels are sorted by
//! `(price, source name)` and clustered with the shared first-value greedy
//! primitive ([`crate::structure::cluster::cluster_levels`]), so any input order
//! yields the same zones. Zero collected levels yields zero zones — never a
//! fabricated one.
//!
//! `limit_up_price` and `prior_close` are **not** zones: the first is returned
//! as a hard ceiling (KR +30% clamp) and the second as the static-VI upward
//! trigger (`prior_close × 1.10`, a de-facto trading-halt wall). Both are
//! advisory levels that take no part in merging, strength or side judgement.
//!
//! # Numeric contract
//!
//! Prices are integer ticks ([`Price`]) at one shared scale; weights, strength
//! and tolerances are `f64` statistics. Where the Python original does float
//! arithmetic that lands back on a price coordinate — the weighted `center`, the
//! symmetric min-width padding, the VI multiplier — this port keeps the
//! pre-rounding `f64` next to the rounded [`Price`] (`*_stat`), so a parity
//! fixture can compare the statistic exactly and the tick grid explicitly.
//!
//! Padding rounds **outward** (`lo` floor, `hi` ceil) rather than through
//! [`LevelMapParams::price_round`]: the Python comment pins the invariant
//! "new lo <= lo, new hi >= hi — never raise a stop floor or lower a resistance
//! ceiling", and a nearest-rounding could violate it by up to half a tick.

use serde::{Deserialize, Serialize};
use stock_domain::numeric::{Fixed, MAX_SCALE, Price, RoundMode};

use crate::bar::{Bar, check_series, scale_factor, to_f64};
use crate::error::KernelError;
use crate::indicators::AtrValue;
use crate::structure::cluster::cluster_levels;
use crate::structure::swings::{Swing, SwingParams, detect_swings};

// ── source → timeframe weight priors (research/03 §7 Step3 initial values) ──
// Literature `tf_weight{W:3.0, D:2.0, 60m:1.3, 30m:1.0, 5m:0.7}` mapped onto the
// V3 `KeyLevels` fields. Every value is a prior to be corrected by shadow
// forward measurement, not an assertion.
const DEFAULT_WEIGHT_WEEKLY: f64 = 3.0;
const DEFAULT_WEIGHT_DAILY_STRUCT: f64 = 2.0;
const DEFAULT_WEIGHT_VOLUME: f64 = 2.0;
const DEFAULT_WEIGHT_MA: f64 = 1.5;
const DEFAULT_WEIGHT_TRENDLINE: f64 = 1.5;
const DEFAULT_WEIGHT_PATTERN: f64 = 1.5;
const DEFAULT_WEIGHT_FIB: f64 = 1.0;
const DEFAULT_WEIGHT_INTRADAY: f64 = 1.0;

/// Zone merge tolerance as an ATR multiple (§7 Step2 "half an ATR").
const DEFAULT_MERGE_ATR: f64 = 0.5;
/// Diversity bonus coefficient (§7 Step3: 3 sources = strong, 5+ = exceptional).
const DEFAULT_DIVERSITY_BONUS: f64 = 0.5;
/// Minimum zone width as an ATR multiple. A single-source level is a degenerate
/// point (`lo == hi`); a zero-width "zone" puts a retest/stop anchor on one tick.
/// The prior is half the merge tolerance, so a padded zone still cannot reach a
/// neighbour and re-trigger merging.
const DEFAULT_ZONE_MIN_WIDTH_ATR: f64 = 0.25;

/// KR static-VI upward trigger multiplier: `prior_close × 1.10` is the point
/// where a 2-minute single-price auction halts trading — a de-facto hard wall.
/// A regulated constant (KRX), not an estimate.
const STATIC_VI_UP_MULT: f64 = 1.10;

/// `f64` bounds of the `i64` range, for the one float → tick conversion below.
const I64_MIN_F64: f64 = -9_223_372_036_854_775_808.0;
/// `i64::MAX + 1` is exactly representable in `f64`; the check is exclusive.
const I64_BOUND_F64: f64 = 9_223_372_036_854_775_808.0;

/// Source timeframe of a level coordinate.
///
/// A label only: it takes no part in merging, strength or side judgement. Which
/// timeframe a *consumer* acts on is the strategy matrix's call, not this
/// kernel's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Timeframe {
    /// Weekly.
    Weekly,
    /// Daily.
    Daily,
    /// Intraday (one minute), i.e. same-session levels.
    Minute1,
}

impl Timeframe {
    /// Wire label as the Python original writes it (`"W"`, `"D"`, `"1m"`).
    pub const fn label(self) -> &'static str {
        match self {
            Timeframe::Weekly => "W",
            Timeframe::Daily => "D",
            Timeframe::Minute1 => "1m",
        }
    }

    /// Precedence when a zone mixes timeframes — the longest one wins.
    const fn rank(self) -> u8 {
        match self {
            Timeframe::Weekly => 3,
            Timeframe::Daily => 2,
            Timeframe::Minute1 => 1,
        }
    }
}

/// Source family — the unit the diversity bonus counts.
///
/// Several levels of the same family count as diversity 1: three moving
/// averages stacked at one price are one kind of evidence, not three.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LevelFamily {
    /// Weekly swing support/resistance.
    Weekly,
    /// Daily structural support/resistance and confluence zones.
    DailyStruct,
    /// Volume profile (POC/VAH/VAL) and overhead supply.
    Volume,
    /// Moving-average support/resistance.
    Ma,
    /// Diagonal trendline support/resistance.
    Trendline,
    /// Chart-pattern measured-move target.
    Pattern,
    /// Fibonacci retracement/extension.
    Fib,
    /// Same-session levels (prior high/low, ORB, VWAP).
    Intraday,
}

impl LevelFamily {
    /// Wire label as the Python original writes it.
    pub const fn label(self) -> &'static str {
        match self {
            LevelFamily::Weekly => "weekly",
            LevelFamily::DailyStruct => "daily_struct",
            LevelFamily::Volume => "volume",
            LevelFamily::Ma => "ma",
            LevelFamily::Trendline => "trendline",
            LevelFamily::Pattern => "pattern",
            LevelFamily::Fib => "fib",
            LevelFamily::Intraday => "intraday",
        }
    }

    /// Source timeframe of this family (`_FAMILY_TF` in the Python original).
    pub const fn timeframe(self) -> Timeframe {
        match self {
            LevelFamily::Weekly => Timeframe::Weekly,
            LevelFamily::DailyStruct
            | LevelFamily::Volume
            | LevelFamily::Ma
            | LevelFamily::Trendline
            | LevelFamily::Pattern
            | LevelFamily::Fib => Timeframe::Daily,
            LevelFamily::Intraday => Timeframe::Minute1,
        }
    }

    /// This family's weight under `params`.
    const fn weight(self, params: &LevelMapParams) -> f64 {
        match self {
            LevelFamily::Weekly => params.weight_weekly,
            LevelFamily::DailyStruct => params.weight_daily_struct,
            LevelFamily::Volume => params.weight_volume,
            LevelFamily::Ma => params.weight_ma,
            LevelFamily::Trendline => params.weight_trendline,
            LevelFamily::Pattern => params.weight_pattern,
            LevelFamily::Fib => params.weight_fib,
            LevelFamily::Intraday => params.weight_intraday,
        }
    }
}

/// One collectable [`KeyLevels`] coordinate.
///
/// The variant *is* the Python attribute name ([`LevelSource::name`]), which is
/// also the deterministic tie-break key when two sources share a price — so the
/// ordering is lexicographic on those names, exactly as in Python.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LevelSource {
    /// `weekly_support`.
    WeeklySupport,
    /// `weekly_resistance`.
    WeeklyResistance,
    /// `support`.
    Support,
    /// `resistance`.
    Resistance,
    /// `support_zone_lo`.
    SupportZoneLo,
    /// `support_zone_hi`.
    SupportZoneHi,
    /// `resistance_zone_lo`.
    ResistanceZoneLo,
    /// `resistance_zone_hi`.
    ResistanceZoneHi,
    /// `vp_poc`.
    VpPoc,
    /// `vp_vah`.
    VpVah,
    /// `vp_val`.
    VpVal,
    /// `supply_zone_lo`.
    SupplyZoneLo,
    /// `supply_zone_hi`.
    SupplyZoneHi,
    /// `ma_support`.
    MaSupport,
    /// `ma_resistance`.
    MaResistance,
    /// `trendline_support`.
    TrendlineSupport,
    /// `trendline_resistance`.
    TrendlineResistance,
    /// `pattern_target`.
    PatternTarget,
    /// `fib_support`.
    FibSupport,
    /// `fib_resistance`.
    FibResistance,
    /// `prior_high`.
    PriorHigh,
    /// `prior_low`.
    PriorLow,
    /// `orb_high`.
    OrbHigh,
    /// `orb_low`.
    OrbLow,
    /// `vwap`.
    Vwap,
}

/// Collection order (`spec` in the Python `_collect`). The order does not affect
/// the result — the levels are re-sorted by `(price, name)` before clustering —
/// but keeping it identical makes the two implementations diffable.
const COLLECT_ORDER: [LevelSource; 25] = [
    LevelSource::WeeklySupport,
    LevelSource::WeeklyResistance,
    LevelSource::Support,
    LevelSource::Resistance,
    LevelSource::SupportZoneLo,
    LevelSource::SupportZoneHi,
    LevelSource::ResistanceZoneLo,
    LevelSource::ResistanceZoneHi,
    LevelSource::VpPoc,
    LevelSource::VpVah,
    LevelSource::VpVal,
    LevelSource::SupplyZoneLo,
    LevelSource::SupplyZoneHi,
    LevelSource::MaSupport,
    LevelSource::MaResistance,
    LevelSource::TrendlineSupport,
    LevelSource::TrendlineResistance,
    LevelSource::PatternTarget,
    LevelSource::FibSupport,
    LevelSource::FibResistance,
    LevelSource::PriorHigh,
    LevelSource::PriorLow,
    LevelSource::OrbHigh,
    LevelSource::OrbLow,
    LevelSource::Vwap,
];

impl LevelSource {
    /// The `KeyLevels` attribute name this source reads — also the sort key.
    pub const fn name(self) -> &'static str {
        match self {
            LevelSource::WeeklySupport => "weekly_support",
            LevelSource::WeeklyResistance => "weekly_resistance",
            LevelSource::Support => "support",
            LevelSource::Resistance => "resistance",
            LevelSource::SupportZoneLo => "support_zone_lo",
            LevelSource::SupportZoneHi => "support_zone_hi",
            LevelSource::ResistanceZoneLo => "resistance_zone_lo",
            LevelSource::ResistanceZoneHi => "resistance_zone_hi",
            LevelSource::VpPoc => "vp_poc",
            LevelSource::VpVah => "vp_vah",
            LevelSource::VpVal => "vp_val",
            LevelSource::SupplyZoneLo => "supply_zone_lo",
            LevelSource::SupplyZoneHi => "supply_zone_hi",
            LevelSource::MaSupport => "ma_support",
            LevelSource::MaResistance => "ma_resistance",
            LevelSource::TrendlineSupport => "trendline_support",
            LevelSource::TrendlineResistance => "trendline_resistance",
            LevelSource::PatternTarget => "pattern_target",
            LevelSource::FibSupport => "fib_support",
            LevelSource::FibResistance => "fib_resistance",
            LevelSource::PriorHigh => "prior_high",
            LevelSource::PriorLow => "prior_low",
            LevelSource::OrbHigh => "orb_high",
            LevelSource::OrbLow => "orb_low",
            LevelSource::Vwap => "vwap",
        }
    }

    /// Diversity-counting family this source belongs to.
    pub const fn family(self) -> LevelFamily {
        match self {
            LevelSource::WeeklySupport | LevelSource::WeeklyResistance => LevelFamily::Weekly,
            LevelSource::Support
            | LevelSource::Resistance
            | LevelSource::SupportZoneLo
            | LevelSource::SupportZoneHi
            | LevelSource::ResistanceZoneLo
            | LevelSource::ResistanceZoneHi => LevelFamily::DailyStruct,
            LevelSource::VpPoc
            | LevelSource::VpVah
            | LevelSource::VpVal
            | LevelSource::SupplyZoneLo
            | LevelSource::SupplyZoneHi => LevelFamily::Volume,
            LevelSource::MaSupport | LevelSource::MaResistance => LevelFamily::Ma,
            LevelSource::TrendlineSupport | LevelSource::TrendlineResistance => {
                LevelFamily::Trendline
            }
            LevelSource::PatternTarget => LevelFamily::Pattern,
            LevelSource::FibSupport | LevelSource::FibResistance => LevelFamily::Fib,
            LevelSource::PriorHigh
            | LevelSource::PriorLow
            | LevelSource::OrbHigh
            | LevelSource::OrbLow
            | LevelSource::Vwap => LevelFamily::Intraday,
        }
    }

    /// Whether this source is *support-family* evidence
    /// (`_SUPPORT_FAMILY_SOURCES`).
    ///
    /// A zone that straddles price only counts as immediate support if support
    /// evidence actually sits in it. A straddling zone built purely of
    /// resistance sources means "pinned under a ceiling that has not broken",
    /// which is not a reason to buy. `vwap` is excluded from the set in both
    /// directions because it is direction-neutral.
    pub const fn is_support_family(self) -> bool {
        matches!(
            self,
            LevelSource::WeeklySupport
                | LevelSource::Support
                | LevelSource::SupportZoneLo
                | LevelSource::SupportZoneHi
                | LevelSource::MaSupport
                | LevelSource::TrendlineSupport
                | LevelSource::FibSupport
                | LevelSource::PriorLow
                | LevelSource::OrbLow
                | LevelSource::VpVal
        )
    }
}

/// Merge parameters. [`Default`] reproduces the Python defaults exactly, which
/// are that module's SSOT (the scanner process does not propagate settings, so
/// there is no env wiring to mirror).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LevelMapParams {
    /// Weekly swing support/resistance weight.
    pub weight_weekly: f64,
    /// Daily structural support/resistance weight.
    pub weight_daily_struct: f64,
    /// Volume profile / overhead supply weight.
    pub weight_volume: f64,
    /// Moving-average weight.
    pub weight_ma: f64,
    /// Diagonal trendline weight.
    pub weight_trendline: f64,
    /// Chart-pattern measured-move weight.
    pub weight_pattern: f64,
    /// Fibonacci weight.
    pub weight_fib: f64,
    /// Intraday (prior high/low, ORB, VWAP) weight.
    pub weight_intraday: f64,
    /// Merge tolerance as an ATR multiple.
    pub merge_atr_mult: f64,
    /// `strength += diversity_bonus × (distinct families - 1)`. A linear
    /// approximation of the literature's accelerating curve.
    pub diversity_bonus: f64,
    /// Minimum zone width as an ATR multiple, applied **after** merging so the
    /// padding cannot trigger further merging.
    pub zone_min_width_atr: f64,
    /// Rounding used where a `f64` coordinate becomes a [`Price`] with no
    /// directional invariant of its own: the weighted `center` and
    /// `vi_static_up`. Zone padding is not covered — it always rounds outward.
    pub price_round: RoundMode,
}

impl Default for LevelMapParams {
    fn default() -> Self {
        LevelMapParams {
            weight_weekly: DEFAULT_WEIGHT_WEEKLY,
            weight_daily_struct: DEFAULT_WEIGHT_DAILY_STRUCT,
            weight_volume: DEFAULT_WEIGHT_VOLUME,
            weight_ma: DEFAULT_WEIGHT_MA,
            weight_trendline: DEFAULT_WEIGHT_TRENDLINE,
            weight_pattern: DEFAULT_WEIGHT_PATTERN,
            weight_fib: DEFAULT_WEIGHT_FIB,
            weight_intraday: DEFAULT_WEIGHT_INTRADAY,
            merge_atr_mult: DEFAULT_MERGE_ATR,
            diversity_bonus: DEFAULT_DIVERSITY_BONUS,
            zone_min_width_atr: DEFAULT_ZONE_MIN_WIDTH_ATR,
            price_round: RoundMode::Nearest,
        }
    }
}

impl LevelMapParams {
    /// Refuses a non-finite parameter.
    ///
    /// A NaN weight would silently poison `strength` and the zone ordering; a
    /// NaN tolerance would make every merge comparison false and split every
    /// zone into singletons. Both are indistinguishable from a real result, so
    /// they are refused rather than propagated.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in [
            ("weight_weekly", self.weight_weekly),
            ("weight_daily_struct", self.weight_daily_struct),
            ("weight_volume", self.weight_volume),
            ("weight_ma", self.weight_ma),
            ("weight_trendline", self.weight_trendline),
            ("weight_pattern", self.weight_pattern),
            ("weight_fib", self.weight_fib),
            ("weight_intraday", self.weight_intraday),
            ("merge_atr_mult", self.merge_atr_mult),
            ("diversity_bonus", self.diversity_bonus),
            ("zone_min_width_atr", self.zone_min_width_atr),
        ] {
            if !value.is_finite() {
                return Err(KernelError::InvalidParameter {
                    name: "LevelMapParams",
                    reason: format!("{name} must be finite, got {value}"),
                });
            }
        }
        Ok(())
    }
}

/// The confirmed level scalars of one instrument — the Rust form of
/// `stockbot.shared.contracts.candidate_schema.KeyLevels`.
///
/// Every price field is an [`Option<Price>`] at the one `scale` fixed by
/// [`KeyLevels::new`]: absence is `None`, never `0`. Counts are `u32` and
/// strengths/durations are `f64` statistics.
///
/// Unlike the Python original, a *present* price that is not strictly positive
/// is refused by [`KeyLevels::validate`] instead of being silently skipped:
/// `Option` already carries absence, so a non-positive `Some` is malformed
/// input, not a missing level.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyLevels {
    scale: u8,
    /// Previous session high.
    pub prior_high: Option<Price>,
    /// Previous session low.
    pub prior_low: Option<Price>,
    /// Pre-market high.
    pub premarket_high: Option<Price>,
    /// Pre-market low.
    pub premarket_low: Option<Price>,
    /// Plain structural support.
    pub support: Option<Price>,
    /// Plain structural resistance.
    pub resistance: Option<Price>,
    /// Session VWAP.
    pub vwap: Option<Price>,
    /// 5-minute opening-range high (the trigger SSOT).
    pub orb_high: Option<Price>,
    /// 5-minute opening-range low.
    pub orb_low: Option<Price>,
    /// 15-minute opening-range high (measurement only, not a trigger).
    pub orb_high_15m: Option<Price>,
    /// 15-minute opening-range low (measurement only).
    pub orb_low_15m: Option<Price>,
    /// Support confluence zone lower bound.
    pub support_zone_lo: Option<Price>,
    /// Support confluence zone upper bound.
    pub support_zone_hi: Option<Price>,
    /// Independent supports stacked in that zone.
    pub support_zone_count: Option<u32>,
    /// Resistance (break-above) confluence zone lower bound.
    pub resistance_zone_lo: Option<Price>,
    /// Resistance confluence zone upper bound.
    pub resistance_zone_hi: Option<Price>,
    /// Independent resistances stacked in that zone.
    pub resistance_zone_count: Option<u32>,
    /// Overhead supply zone lower bound.
    pub supply_zone_lo: Option<Price>,
    /// Overhead supply zone upper bound.
    pub supply_zone_hi: Option<Price>,
    /// Supply mass as a fraction of window volume, in `(0, 1]`. A *thickness*,
    /// not a count — which is why it is a statistic and not a `u32`.
    pub supply_zone_strength: Option<f64>,
    /// KR daily limit-up price (hard +30% ceiling).
    pub limit_up_price: Option<Price>,
    /// Previous completed session close — the base of both the limit-up and the
    /// static-VI bands. Carried explicitly because the limit-up price is tick-
    /// floored and cannot be inverted back to its base without error.
    pub prior_close: Option<Price>,
    /// Weekly swing support.
    pub weekly_support: Option<Price>,
    /// Weekly swing resistance.
    pub weekly_resistance: Option<Price>,
    /// Moving-average support.
    pub ma_support: Option<Price>,
    /// Moving-average resistance.
    pub ma_resistance: Option<Price>,
    /// Fibonacci support.
    pub fib_support: Option<Price>,
    /// Fibonacci resistance.
    pub fib_resistance: Option<Price>,
    /// Diagonal trendline support (as-of projection).
    pub trendline_support: Option<Price>,
    /// Diagonal trendline resistance (as-of projection).
    pub trendline_resistance: Option<Price>,
    /// Nearest confirmed entry-timeframe swing low below price.
    pub intraday_swing_low: Option<Price>,
    /// Age of the latest confirmed news item, in seconds. A duration, not a
    /// price.
    pub catalyst_age_sec: Option<f64>,
    /// Chart-pattern measured-move target.
    pub pattern_target: Option<Price>,
    /// Volume-profile point of control.
    pub vp_poc: Option<Price>,
    /// Volume-profile value-area high.
    pub vp_vah: Option<Price>,
    /// Volume-profile value-area low.
    pub vp_val: Option<Price>,
}

impl KeyLevels {
    /// An empty level set pinned to `scale`; every field starts absent.
    pub fn new(scale: u8) -> Result<KeyLevels, KernelError> {
        if scale > MAX_SCALE {
            return Err(KernelError::InvalidParameter {
                name: "scale",
                reason: format!("scale {scale} exceeds MAX_SCALE {MAX_SCALE}"),
            });
        }
        Ok(KeyLevels {
            scale,
            prior_high: None,
            prior_low: None,
            premarket_high: None,
            premarket_low: None,
            support: None,
            resistance: None,
            vwap: None,
            orb_high: None,
            orb_low: None,
            orb_high_15m: None,
            orb_low_15m: None,
            support_zone_lo: None,
            support_zone_hi: None,
            support_zone_count: None,
            resistance_zone_lo: None,
            resistance_zone_hi: None,
            resistance_zone_count: None,
            supply_zone_lo: None,
            supply_zone_hi: None,
            supply_zone_strength: None,
            limit_up_price: None,
            prior_close: None,
            weekly_support: None,
            weekly_resistance: None,
            ma_support: None,
            ma_resistance: None,
            fib_support: None,
            fib_resistance: None,
            trendline_support: None,
            trendline_resistance: None,
            intraday_swing_low: None,
            catalyst_age_sec: None,
            pattern_target: None,
            vp_poc: None,
            vp_vah: None,
            vp_val: None,
        })
    }

    /// The scale every present price must share.
    pub const fn scale(&self) -> u8 {
        self.scale
    }

    /// Every price field paired with its name, for validation and lookup.
    const fn price_fields(&self) -> [(&'static str, Option<Price>); 32] {
        [
            ("prior_high", self.prior_high),
            ("prior_low", self.prior_low),
            ("premarket_high", self.premarket_high),
            ("premarket_low", self.premarket_low),
            ("support", self.support),
            ("resistance", self.resistance),
            ("vwap", self.vwap),
            ("orb_high", self.orb_high),
            ("orb_low", self.orb_low),
            ("orb_high_15m", self.orb_high_15m),
            ("orb_low_15m", self.orb_low_15m),
            ("support_zone_lo", self.support_zone_lo),
            ("support_zone_hi", self.support_zone_hi),
            ("resistance_zone_lo", self.resistance_zone_lo),
            ("resistance_zone_hi", self.resistance_zone_hi),
            ("supply_zone_lo", self.supply_zone_lo),
            ("supply_zone_hi", self.supply_zone_hi),
            ("limit_up_price", self.limit_up_price),
            ("prior_close", self.prior_close),
            ("weekly_support", self.weekly_support),
            ("weekly_resistance", self.weekly_resistance),
            ("ma_support", self.ma_support),
            ("ma_resistance", self.ma_resistance),
            ("fib_support", self.fib_support),
            ("fib_resistance", self.fib_resistance),
            ("trendline_support", self.trendline_support),
            ("trendline_resistance", self.trendline_resistance),
            ("intraday_swing_low", self.intraday_swing_low),
            ("pattern_target", self.pattern_target),
            ("vp_poc", self.vp_poc),
            ("vp_vah", self.vp_vah),
            ("vp_val", self.vp_val),
        ]
    }

    /// Checks that every present price shares [`KeyLevels::scale`] and is
    /// strictly positive, and that the two `f64` fields are finite.
    ///
    /// This is the gate every entry point in this module calls before reading a
    /// level, so the merge below never has to re-check a coordinate.
    pub fn validate(&self) -> Result<(), KernelError> {
        for (name, value) in self.price_fields() {
            let Some(price) = value else { continue };
            if price.scale() != self.scale {
                return Err(KernelError::MixedScale {
                    left: self.scale,
                    right: price.scale(),
                });
            }
            if price.raw() <= 0 {
                return Err(KernelError::InvalidParameter {
                    name: "KeyLevels",
                    reason: format!("{name} must be a positive price, got raw {}", price.raw()),
                });
            }
        }
        for (name, value) in [
            ("supply_zone_strength", self.supply_zone_strength),
            ("catalyst_age_sec", self.catalyst_age_sec),
        ] {
            if let Some(v) = value
                && !v.is_finite()
            {
                return Err(KernelError::InvalidParameter {
                    name: "KeyLevels",
                    reason: format!("{name} must be finite, got {v}"),
                });
            }
        }
        Ok(())
    }

    /// The coordinate `source` reads, if present.
    const fn level(&self, source: LevelSource) -> Option<Price> {
        match source {
            LevelSource::WeeklySupport => self.weekly_support,
            LevelSource::WeeklyResistance => self.weekly_resistance,
            LevelSource::Support => self.support,
            LevelSource::Resistance => self.resistance,
            LevelSource::SupportZoneLo => self.support_zone_lo,
            LevelSource::SupportZoneHi => self.support_zone_hi,
            LevelSource::ResistanceZoneLo => self.resistance_zone_lo,
            LevelSource::ResistanceZoneHi => self.resistance_zone_hi,
            LevelSource::VpPoc => self.vp_poc,
            LevelSource::VpVah => self.vp_vah,
            LevelSource::VpVal => self.vp_val,
            LevelSource::SupplyZoneLo => self.supply_zone_lo,
            LevelSource::SupplyZoneHi => self.supply_zone_hi,
            LevelSource::MaSupport => self.ma_support,
            LevelSource::MaResistance => self.ma_resistance,
            LevelSource::TrendlineSupport => self.trendline_support,
            LevelSource::TrendlineResistance => self.trendline_resistance,
            LevelSource::PatternTarget => self.pattern_target,
            LevelSource::FibSupport => self.fib_support,
            LevelSource::FibResistance => self.fib_resistance,
            LevelSource::PriorHigh => self.prior_high,
            LevelSource::PriorLow => self.prior_low,
            LevelSource::OrbHigh => self.orb_high,
            LevelSource::OrbLow => self.orb_low,
            LevelSource::Vwap => self.vwap,
        }
    }
}

/// One collected raw level: coordinate, source, family, weight and timeframe.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RawLevel {
    /// The level coordinate.
    pub price: Price,
    /// Which `KeyLevels` field it came from.
    pub source: LevelSource,
    /// Diversity-counting family.
    pub family: LevelFamily,
    /// Timeframe weight contributed to `strength`.
    pub weight: f64,
    /// Source timeframe label.
    pub tf: Timeframe,
}

/// Where a zone sits relative to the current price.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZoneSide {
    /// Entirely below price.
    Below,
    /// Entirely above price.
    Above,
    /// Straddling price (or price unusable, which is judged neutrally).
    At,
}

impl ZoneSide {
    /// Wire label as the Python original writes it.
    pub const fn label(self) -> &'static str {
        match self {
            ZoneSide::Below => "below",
            ZoneSide::Above => "above",
            ZoneSide::At => "at",
        }
    }
}

/// Which role a zone is currently playing.
///
/// Staged schema, exactly as in Python: this kernel rebuilds the map statelessly
/// on every scan, so it only ever emits [`ZoneRole::Auto`]. The close-confirmed
/// role-transition state machine that will set the other two lives in the
/// scenario layer, not here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ZoneRole {
    /// Acting as support.
    Support,
    /// Acting as resistance.
    Resistance,
    /// Unassigned.
    #[default]
    Auto,
}

impl ZoneRole {
    /// Wire label as the Python original writes it.
    pub const fn label(self) -> &'static str {
        match self {
            ZoneRole::Support => "support",
            ZoneRole::Resistance => "resistance",
            ZoneRole::Auto => "auto",
        }
    }
}

/// One merged level zone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LevelZone {
    /// Zone lower bound after min-width padding, on the tick grid.
    pub lo: Price,
    /// Zone upper bound after min-width padding, on the tick grid.
    pub hi: Price,
    /// Unrounded `lo` in price units — the parity coordinate.
    pub lo_stat: f64,
    /// Unrounded `hi` in price units — the parity coordinate.
    pub hi_stat: f64,
    /// Weight-average confluence anchor, on the tick grid.
    pub center: Price,
    /// Unrounded `center` in price units — the parity coordinate and the
    /// tie-break key of the zone ordering.
    pub center_stat: f64,
    /// `Σ member weight + diversity_bonus × (distinct families - 1)`.
    pub strength: f64,
    /// Member sources in `(price, name)` order.
    pub sources: Vec<LevelSource>,
    /// Position relative to the current price.
    pub side: ZoneSide,
    /// Longest member timeframe (`W > D > 1m`).
    pub tf: Timeframe,
    /// Staged role schema; always [`ZoneRole::Auto`] here.
    pub role: ZoneRole,
    /// Staged stable identity for the role-transition state machine; always
    /// `None` here.
    pub zone_id: Option<String>,
    /// Merge bound **before** min-width padding — a coordinate that actually
    /// exists. "Which structure is nearer" must be ranked on this, not on the
    /// padded `lo`/`hi`, or a degenerate single-source zone inflates its way
    /// past a declared one.
    pub raw_lo: Price,
    /// Merge upper bound before padding.
    pub raw_hi: Price,
    /// Completed bars that touched `[lo, hi]`, counted as *events* (a run of
    /// consecutive touching bars is one event). `None` = not measured.
    pub touch_count: Option<u32>,
    /// Completed bars since the level formed (first confirmed swing inside the
    /// zone, else first touching bar). `None` = no anchor, or not measured.
    pub age_bars: Option<u32>,
    /// `touch_count == 0`, i.e. the current approach is the first. `None` = not
    /// measured.
    pub is_first_touch: Option<bool>,
}

/// A multi-timeframe level zone map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LevelMap {
    /// Zones by descending `strength`, ties by ascending `center_stat`.
    pub zones: Vec<LevelZone>,
    /// KR limit-up price. Not a zone — a hard clamp ceiling.
    pub hard_ceiling: Option<Price>,
    /// Static-VI upward trigger (`prior_close × 1.10`) on the tick grid. Not a
    /// zone — an advisory wall.
    pub vi_static_up: Option<Price>,
    /// Unrounded `vi_static_up` in price units — the parity coordinate.
    pub vi_static_up_stat: Option<f64>,
}

/// Which authority produced a selected support zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AuthoritySource {
    /// The cross-engine flat level map.
    Flat,
    /// The playbook-paired level map.
    Paired,
}

/// Provenance of a [`SupportZoneSelection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ZoneAuthority {
    /// Flat or paired levels.
    pub source: AuthoritySource,
    /// `true` when the coordinates came from a *declared* `support_zone_lo/hi`
    /// rather than from the merged map.
    pub explicit: bool,
}

impl ZoneAuthority {
    /// Wire label as the Python original writes it (`"flat"`, `"paired"`,
    /// `"flat.explicit"`, `"paired.explicit"`).
    pub const fn label(self) -> &'static str {
        match (self.source, self.explicit) {
            (AuthoritySource::Flat, false) => "flat",
            (AuthoritySource::Flat, true) => "flat.explicit",
            (AuthoritySource::Paired, false) => "paired",
            (AuthoritySource::Paired, true) => "paired.explicit",
        }
    }
}

/// The one support zone chosen for scanner and watcher.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SupportZoneSelection {
    /// Zone lower bound (stop floor).
    pub lo: Price,
    /// Zone upper bound (entry anchor).
    pub hi: Price,
    /// Where it came from.
    pub authority: ZoneAuthority,
}

/// Exactly-compensated summation, matching Python's `math.fsum` closely enough
/// that a weight/center parity fixture agrees to the last bits.
///
/// A plain `f64` accumulation would drift in the low bits against Python and
/// turn a parity assertion into a tolerance negotiation.
fn fsum(values: impl Iterator<Item = f64>) -> f64 {
    let mut sum = 0.0f64;
    let mut compensation = 0.0f64;
    for value in values {
        let t = sum + value;
        if sum.abs() >= value.abs() {
            compensation += (sum - t) + value;
        } else {
            compensation += (value - t) + sum;
        }
        sum = t;
    }
    sum + compensation
}

/// Converts a price-unit `f64` onto the tick grid of `scale` with an explicit
/// rounding mode.
///
/// This is the module's only `f64 -> Price` path. It is deliberately not
/// [`AtrValue::to_price_delta`]: that type means "an ATR", refuses non-positive
/// values, and a level coordinate is neither.
fn round_price(value: f64, scale: u8, mode: RoundMode) -> Result<Price, KernelError> {
    let scaled = value * scale_factor(scale);
    if !scaled.is_finite() {
        return Err(KernelError::NonFinite("level price"));
    }
    let rounded = match mode {
        RoundMode::Down => scaled.floor(),
        RoundMode::Up => scaled.ceil(),
        RoundMode::Nearest => scaled.round(),
    };
    if !(I64_MIN_F64..I64_BOUND_F64).contains(&rounded) {
        return Err(KernelError::Overflow);
    }
    Fixed::new(rounded as i64, scale).map_err(KernelError::from)
}

/// Collects every present level with its family, weight and timeframe.
///
/// Callers have already run [`KeyLevels::validate`], so every coordinate here is
/// positive and on one scale.
fn collect(kl: &KeyLevels, params: &LevelMapParams) -> Vec<RawLevel> {
    let mut out: Vec<RawLevel> = Vec::new();
    for source in COLLECT_ORDER {
        if let Some(price) = kl.level(source) {
            let family = source.family();
            out.push(RawLevel {
                price,
                source,
                family,
                weight: family.weight(params),
                tf: family.timeframe(),
            });
        }
    }
    out
}

/// Every present `KeyLevels` coordinate with its family, weight and timeframe —
/// the very collection [`build_level_map`] merges, validated first.
///
/// Exposed so another zone builder ([`crate::structure::zones`]) can attach the
/// same sources without enumerating the `KeyLevels` fields a second time.
pub fn collect_levels(
    kl: &KeyLevels,
    params: Option<&LevelMapParams>,
) -> Result<Vec<RawLevel>, KernelError> {
    let resolved = params.copied().unwrap_or_default();
    resolved.validate()?;
    kl.validate()?;
    Ok(collect(kl, &resolved))
}

/// Zone position relative to `price`, judged on the whole zone.
///
/// A price that is not strictly positive cannot decide anything, so the verdict
/// is the neutral [`ZoneSide::At`] — consumers that filter on `side` then keep
/// the zone instead of silently dropping it.
fn side_of(lo: Price, hi: Price, price: Price) -> ZoneSide {
    if price.raw() <= 0 {
        return ZoneSide::At;
    }
    if hi.raw() < price.raw() {
        ZoneSide::Below
    } else if lo.raw() > price.raw() {
        ZoneSide::Above
    } else {
        ZoneSide::At
    }
}

/// `(touch_count, age_bars, is_first_touch)` of `[lo, hi]` against completed
/// bars.
///
/// A bar touches the zone iff `[low, high] ∩ [lo, hi] != ∅`, i.e.
/// `high >= lo && low <= hi`. Touch *quality* (through / close-in / wick) is the
/// consumer's business; this counts facts only. Consecutive touching bars are
/// one event — price has to leave and come back for a new touch.
fn touch_evidence(
    lo: Price,
    hi: Price,
    bars: &[Bar],
    swings: &[Swing],
) -> Result<(u32, Option<u32>, bool), KernelError> {
    let n = bars.len();
    let mut count: u32 = 0;
    let mut first_touch: Option<usize> = None;
    let mut previous = false;
    for (i, bar) in bars.iter().enumerate() {
        let touched = bar.high().raw() >= lo.raw() && bar.low().raw() <= hi.raw();
        if touched && !previous {
            count = count.checked_add(1).ok_or(KernelError::Overflow)?;
            if first_touch.is_none() {
                first_touch = Some(i);
            }
        }
        previous = touched;
    }
    // Formation anchor = the first confirmed swing inside the zone (swings are
    // ascending by index); otherwise the first touching bar. Reusing the causal
    // detector instead of inventing a second pivot rule keeps the anchor
    // look-ahead-safe.
    let formation = swings
        .iter()
        .find(|s| lo.raw() <= s.price.raw() && s.price.raw() <= hi.raw())
        .map(|s| s.idx);
    let anchor = formation.or(first_touch);
    let age = match anchor {
        Some(a) => Some(u32::try_from(n - 1 - a).map_err(|_| KernelError::Overflow)?),
        None => None,
    };
    Ok((count, age, count == 0))
}

/// Merges collected levels into strength-ordered zones.
///
/// Independent of the input order: the levels are stably sorted by
/// `(price, source name)` first, so any collection order gives the same zones.
fn zones_from_raws(
    raws: &[RawLevel],
    price: Price,
    daily_atr: Option<AtrValue>,
    params: &LevelMapParams,
    bars: Option<&[Bar]>,
    scale: u8,
) -> Result<Vec<LevelZone>, KernelError> {
    let mut ordered: Vec<RawLevel> = raws.to_vec();
    ordered.sort_by(|a, b| {
        a.price
            .raw()
            .cmp(&b.price.raw())
            .then_with(|| a.source.name().cmp(b.source.name()))
    });

    // An absent or non-positive ATR collapses the tolerance to 0 (only exactly
    // equal levels merge) rather than guessing one — same as the Python guard.
    let atr_stat = daily_atr.map_or(0.0, |a| a.stat());
    let tol = atr_stat * params.merge_atr_mult;
    let min_width = atr_stat * params.zone_min_width_atr;

    let clusters = cluster_levels(&ordered, tol, |r| to_f64(r.price));

    // The swing pass runs once over the history and is reused by every zone.
    let stamped = bars.filter(|b| !b.is_empty());
    let swings = match stamped {
        Some(b) => detect_swings(b, &SwingParams::default(), None)?,
        None => Vec::new(),
    };

    let mut zones: Vec<LevelZone> = Vec::with_capacity(clusters.len());
    for cluster in &clusters {
        let Some(first) = cluster.first() else {
            continue;
        };
        let last = cluster.last().unwrap_or(first);
        let raw_lo = first.price;
        let raw_hi = last.price;

        let wsum = fsum(cluster.iter().map(|m| m.weight));
        let center_stat = if wsum > 0.0 {
            fsum(cluster.iter().map(|m| to_f64(m.price) * m.weight)) / wsum
        } else {
            to_f64(raw_lo)
        };

        // Min-width padding happens after merging, so it cannot pull a
        // neighbouring zone in. It expands symmetrically **outward** about the
        // geometric midpoint: a stop floor is never raised and a resistance
        // ceiling never lowered.
        let (mut lo, mut hi) = (raw_lo, raw_hi);
        let (mut lo_stat, mut hi_stat) = (to_f64(raw_lo), to_f64(raw_hi));
        if min_width > hi_stat - lo_stat {
            let mid = (lo_stat + hi_stat) / 2.0;
            let half = min_width / 2.0;
            lo_stat = mid - half;
            hi_stat = mid + half;
            lo = round_price(lo_stat, scale, RoundMode::Down)?;
            hi = round_price(hi_stat, scale, RoundMode::Up)?;
        }

        let mut families: Vec<LevelFamily> = Vec::with_capacity(cluster.len());
        for m in cluster {
            if !families.contains(&m.family) {
                families.push(m.family);
            }
        }
        let diversity = params.diversity_bonus * (families.len() as f64 - 1.0);
        let strength = wsum + diversity;

        let sources: Vec<LevelSource> = cluster.iter().map(|m| m.source).collect();
        // Longest member timeframe; the first maximum wins, which is what
        // Python's `max(..., key=rank)` does.
        let mut tf = first.tf;
        for m in cluster {
            if m.tf.rank() > tf.rank() {
                tf = m.tf;
            }
        }

        let (touch_count, age_bars, is_first_touch) = match stamped {
            Some(b) => {
                let (c, a, f) = touch_evidence(lo, hi, b, &swings)?;
                (Some(c), a, Some(f))
            }
            None => (None, None, None),
        };

        zones.push(LevelZone {
            lo,
            hi,
            lo_stat,
            hi_stat,
            center: round_price(center_stat, scale, params.price_round)?,
            center_stat,
            strength,
            sources,
            side: side_of(lo, hi, price),
            tf,
            role: ZoneRole::Auto,
            zone_id: None,
            raw_lo,
            raw_hi,
            touch_count,
            age_bars,
            is_first_touch,
        });
    }

    // Descending strength, ties by ascending center. Stable, so equal keys keep
    // their merge order.
    zones.sort_by(|a, b| {
        b.strength
            .total_cmp(&a.strength)
            .then_with(|| a.center_stat.total_cmp(&b.center_stat))
    });
    Ok(zones)
}

/// Checks that `price`, `daily_atr` and `bars` all live on `kl`'s scale.
fn check_scales(
    kl: &KeyLevels,
    price: Price,
    daily_atr: Option<AtrValue>,
    bars: Option<&[Bar]>,
) -> Result<(), KernelError> {
    let scale = kl.scale();
    if price.scale() != scale {
        return Err(KernelError::MixedScale {
            left: scale,
            right: price.scale(),
        });
    }
    if let Some(atr) = daily_atr
        && atr.price_scale() != scale
    {
        return Err(KernelError::MixedScale {
            left: scale,
            right: atr.price_scale(),
        });
    }
    if let Some(b) = bars {
        check_series(b)?;
        if let Some(first) = b.first()
            && first.price_scale() != scale
        {
            return Err(KernelError::MixedScale {
                left: scale,
                right: first.price_scale(),
            });
        }
    }
    Ok(())
}

/// Confirmed level scalars → a multi-timeframe confluence zone map.
///
/// Collection takes every present `KeyLevels` coordinate with its family weight
/// and timeframe. Merging sorts by price and greedily clusters within
/// `merge_atr_mult × ATR` of the cluster's first value. Each zone scores
/// `Σ weight + diversity_bonus × (distinct families - 1)`, anchors on the
/// weighted `center`, and is labelled `below`/`above`/`at` relative to `price`.
///
/// An absent `daily_atr` collapses the tolerance to zero (exact matches only)
/// instead of inventing one. Zero collected levels gives zero zones.
///
/// `bars` (optional completed daily history) stamps each zone with touch
/// evidence; without it that evidence is `None` (= *not measured*, never `0`).
/// Strength, center, side and the merge itself do not depend on `bars`.
pub fn build_level_map(
    kl: &KeyLevels,
    price: Price,
    daily_atr: Option<AtrValue>,
    params: Option<&LevelMapParams>,
    bars: Option<&[Bar]>,
) -> Result<LevelMap, KernelError> {
    let resolved = params.copied().unwrap_or_default();
    resolved.validate()?;
    kl.validate()?;
    check_scales(kl, price, daily_atr, bars)?;

    let hard_ceiling = kl.limit_up_price;
    // Static-VI upward trigger. The base is carried explicitly: inverting the
    // tick-floored limit-up price would be off by up to ~4 ticks.
    let vi_static_up_stat = kl.prior_close.map(|pc| to_f64(pc) * STATIC_VI_UP_MULT);
    let vi_static_up = match vi_static_up_stat {
        Some(stat) => Some(round_price(stat, kl.scale(), resolved.price_round)?),
        None => None,
    };

    let raws = collect(kl, &resolved);
    let zones = if raws.is_empty() {
        Vec::new()
    } else {
        zones_from_raws(&raws, price, daily_atr, &resolved, bars, kl.scale())?
    };
    Ok(LevelMap {
        zones,
        hard_ceiling,
        vi_static_up,
        vi_static_up_stat,
    })
}

/// Confirmed structural levels below `anchor`, nearest first, de-duplicated.
///
/// The single source of the dynamic ladder's `structures_below` input.
/// Collection is delegated to the same routine [`build_level_map`] uses, so the
/// `KeyLevels` fields are never enumerated twice. Resistance-namespace levels
/// count too when they sit below the anchor: price has already risen through
/// them, so on a pullback they act as support.
///
/// An absent or non-positive `anchor` gives an empty list.
pub fn build_structures_below(
    kl: &KeyLevels,
    anchor: Option<Price>,
    params: Option<&LevelMapParams>,
) -> Result<Vec<Price>, KernelError> {
    let Some(anchor) = anchor.filter(|a| a.raw() > 0) else {
        return Ok(Vec::new());
    };
    let resolved = params.copied().unwrap_or_default();
    resolved.validate()?;
    kl.validate()?;
    if anchor.scale() != kl.scale() {
        return Err(KernelError::MixedScale {
            left: kl.scale(),
            right: anchor.scale(),
        });
    }
    let mut below: Vec<Price> = collect(kl, &resolved)
        .into_iter()
        .filter(|r| r.price.raw() < anchor.raw())
        .map(|r| r.price)
        .collect();
    below.sort_by_key(|p| core::cmp::Reverse(p.raw()));
    below.dedup_by_key(|p| p.raw());
    Ok(below)
}

/// Nearest support zone below `price`, or `None`.
///
/// The generic support authority: not the setup-dependent plain
/// `support`/`resistance` scalars but the merged multi-timeframe map, picking
/// the zone whose top (`hi`) is closest to `price` — the pullback's "level to
/// lean on". The returned `hi` is the entry anchor and `lo` the stop floor.
///
/// `include_at`: when true, a zone that *straddles* price also competes, but
/// only if it actually contains support-family evidence
/// ([`LevelSource::is_support_family`]). Such a zone has `hi >= price`, so it
/// always wins the `max(hi)` tie-break — no explicit priority branch needed.
/// A purely-resistance straddling zone means "pinned under an unbroken
/// ceiling", which is not support.
///
/// `price` validity is the caller's check ([`nearest_support_zone_below`] and
/// [`select_pullback_support_zone`] do it); this function only builds and picks.
pub fn nearest_support_zone(
    kl: &KeyLevels,
    price: Price,
    daily_atr: Option<AtrValue>,
    params: Option<&LevelMapParams>,
    include_at: bool,
) -> Result<Option<LevelZone>, KernelError> {
    let map = build_level_map(kl, price, daily_atr, params, None)?;
    let mut candidates: Vec<&LevelZone> = map
        .zones
        .iter()
        .filter(|z| z.side == ZoneSide::Below)
        .collect();
    if include_at {
        candidates.extend(
            map.zones.iter().filter(|z| {
                z.side == ZoneSide::At && z.sources.iter().any(|s| s.is_support_family())
            }),
        );
    }
    // Closest to price = largest `hi`; a tie goes to the larger `lo` (the
    // shallower zone, i.e. the more conservative stop). The first maximum wins,
    // matching Python's `max`.
    let mut best: Option<&LevelZone> = None;
    for zone in candidates {
        let key = (zone.hi.raw(), zone.lo.raw());
        if best.is_none_or(|b| key > (b.hi.raw(), b.lo.raw())) {
            best = Some(zone);
        }
    }
    Ok(best.cloned())
}

/// `(lo, hi)` of the nearest support zone below `price`; contract as
/// [`nearest_support_zone`].
pub fn nearest_support_zone_below(
    kl: &KeyLevels,
    price: Price,
    daily_atr: Option<AtrValue>,
    params: Option<&LevelMapParams>,
    include_at: bool,
) -> Result<Option<(Price, Price)>, KernelError> {
    if price.raw() <= 0 {
        return Ok(None);
    }
    Ok(nearest_support_zone(kl, price, daily_atr, params, include_at)?.map(|z| (z.lo, z.hi)))
}

/// Entry anchor of a selected support zone.
///
/// When the zone straddles price (`hi >= price`) there is nothing to wait for —
/// price is already on the level, so the anchor is the current price. When the
/// zone is strictly below, the anchor is the zone top: wait for the retest.
/// Scanner and watcher must share this one function or their coordinates drift
/// apart.
pub fn zone_entry_price(hi: Price, price: Price) -> Result<Price, KernelError> {
    if hi.scale() != price.scale() {
        return Err(KernelError::MixedScale {
            left: price.scale(),
            right: hi.scale(),
        });
    }
    Ok(if hi.raw() >= price.raw() { price } else { hi })
}

/// Chooses one support zone for scanner and watcher.
///
/// The flat map is the cross-engine authority; a playbook-paired map also
/// competes because a thesis-specific level can be missing from the flat
/// projection. The nearest zone wins, an exact tie prefers the declared
/// (`explicit`) coordinates and then the paired authority. No candidate means an
/// honest `None`.
///
/// The ranking key is the **pre-padding** `raw_hi`, not the padded `hi`: padding
/// exists to turn a point into a band for display and containment, not to make a
/// degenerate single-source level look nearer than a structure the setup
/// actually declared.
pub fn select_pullback_support_zone(
    flat_kl: &KeyLevels,
    paired_kl: Option<&KeyLevels>,
    price: Price,
    daily_atr: Option<AtrValue>,
) -> Result<Option<SupportZoneSelection>, KernelError> {
    type RankKey = (i64, bool, bool, core::cmp::Reverse<i64>);
    let mut best: Option<(RankKey, SupportZoneSelection)> = None;
    let mut offer = |rank_hi: Price, selection: SupportZoneSelection| {
        let key: RankKey = (
            rank_hi.raw(),
            selection.authority.explicit,
            selection.authority.source == AuthoritySource::Paired,
            core::cmp::Reverse(selection.lo.raw()),
        );
        if best.as_ref().is_none_or(|(current, _)| key > *current) {
            best = Some((key, selection));
        }
    };

    for (source, levels) in [
        (AuthoritySource::Flat, Some(flat_kl)),
        (AuthoritySource::Paired, paired_kl),
    ] {
        let Some(levels) = levels else { continue };
        levels.validate()?;
        check_scales(levels, price, daily_atr, None)?;

        if let (Some(lo), Some(hi)) = (levels.support_zone_lo, levels.support_zone_hi)
            && lo.raw() <= hi.raw()
            && hi.raw() < price.raw()
        {
            offer(
                hi,
                SupportZoneSelection {
                    lo,
                    hi,
                    authority: ZoneAuthority {
                        source,
                        explicit: true,
                    },
                },
            );
        }

        let zone = if price.raw() > 0 {
            nearest_support_zone(levels, price, daily_atr, None, true)?
        } else {
            None
        };
        if let Some(z) = zone {
            offer(
                z.raw_hi,
                SupportZoneSelection {
                    lo: z.lo,
                    hi: z.hi,
                    authority: ZoneAuthority {
                        source,
                        explicit: false,
                    },
                },
            );
        }
    }
    Ok(best.map(|(_, selection)| selection))
}
