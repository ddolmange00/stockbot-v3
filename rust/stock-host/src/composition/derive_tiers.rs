//! The `STRUCTURE.TIERS` fact (STR-32 §0-3 1): the short, middle and long
//! structure of one instrument and how they line up, published by
//! `derive.rs` beside the confluence bands — the long tiers (W1, D1) at each
//! completed day, the lower ones (H1, M15) from the store's lanes through the
//! anchor bar at the day's close and at each completed `M15` or `H1` bar.
//! Kernel: `stock_data::structure::tiers`.
//!
//! # Keys
//!
//! Per tier `<p>` of `w1`, `d1`, `h1`, `m15`:
//!
//! * code `<p>_structure` — `UP` | `DOWN` | `RANGE`; why not otherwise: too few
//!   pivots (`피벗 부족: 고점 h/2 · 저점 l/2`) or no lane in the store (the `M15`
//!   lane is kept for the tape's HOT names) — never a blank;
//! * values `<p>_pivot_run`, `<p>_slope_ppm`, `<p>_s1_atr` and `<p>_r1_atr`
//!   (scale 3) when the kernel has them;
//! * code `<p>_last_break` — `BOS_BULL` | `BOS_BEAR` | `CHOCH_BULL` | `CHOCH_BEAR`.
//!
//! Codes `tiers_alignment` (`ALIGNED_UP` | `PULLBACK_IN_UPTREND` |
//! `COUNTER_TREND` | `RANGE`, or why none), `tiers_basis` (the tiers that took
//! part, `D1+H1+M15`) and `tiers_rule`. Statistics for display, ordering and
//! the score's components (STR-32 §0-2, §0-3 4); no gate reads them.

use std::collections::BTreeMap;

use stock_data::bar::Bar;
use stock_data::structure::swings::PivotTimeframe;
use stock_data::structure::tiers::{self, TIERS_RULE, Tier};
use stock_domain::numeric::Fixed;

use super::{CompositionError, Result};

/// `STRUCTURE.TIERS`: the alignment code, or why none.
pub const TIERS_ALIGNMENT: &str = "tiers_alignment";
/// `STRUCTURE.TIERS`: the one value of [`TIERS_ALIGNMENT`] that is not an
/// alignment code — neither D1 nor W1 has a state (too few pivots). Consumers
/// match it by this constant (c2).
pub const TIERS_NOT_READY: &str = "장기 구조 미판정: D1·W1 모두 피벗 부족";
/// `STRUCTURE.TIERS`: the tiers the alignment read, longest first.
pub const TIERS_BASIS: &str = "tiers_basis";
/// `STRUCTURE.TIERS`: the kernel's rule label.
pub const TIERS_RULE_KEY: &str = "tiers_rule";
/// Scale of a tier's ATR distances.
pub const TIERS_DISTANCE_SCALE: u8 = 3;

/// The key of `field` of the tier `prefix` (`d1`, `m15` …).
pub fn tier_key(prefix: &str, field: &str) -> String {
    format!("{prefix}_{field}")
}

/// What one completed day gave the tiers: the long tiers an hour or a
/// quarter reads again beside its own.
#[derive(Clone, Debug)]
pub(super) struct DailyTiers {
    pub(super) w1: Tier,
    pub(super) d1: Tier,
    /// Start of the daily lane's first bar: a lower bar before it lies before
    /// the lane's last price cut and is not read.
    pub(super) lane_from_ns: i64,
}

/// The long tiers of `lane` (the day's completed daily bars) and `weeks` (the
/// completed weeks before the day's own).
pub(super) fn daily_tiers(lane: &[Bar], weeks: &[Bar], lane_from_ns: i64) -> Result<DailyTiers> {
    Ok(DailyTiers {
        w1: tiers::tier(PivotTimeframe::W1, weeks)?,
        d1: tiers::tier(PivotTimeframe::D1, lane)?,
        lane_from_ns,
    })
}

/// A lower tier: read from its lane, or the store keeps no such lane for the
/// instrument (or none of it lies after the daily lane's last cut).
#[derive(Clone, Debug)]
pub(super) enum Lower {
    Read(Tier),
    NoLane,
}

impl Lower {
    fn tier(&self) -> Option<&Tier> {
        match self {
            Lower::Read(tier) => Some(tier),
            Lower::NoLane => None,
        }
    }
}

/// The values and codes of the fact (module doc, "Keys").
pub(super) fn tiers_keys(
    daily: &DailyTiers,
    h1: &Lower,
    m15: &Lower,
) -> Result<(BTreeMap<String, Fixed>, BTreeMap<String, String>)> {
    let mut values = BTreeMap::new();
    let mut codes = BTreeMap::from([(TIERS_RULE_KEY.to_string(), TIERS_RULE.to_string())]);
    for (prefix, tier) in [
        ("w1", Some(&daily.w1)),
        ("d1", Some(&daily.d1)),
        ("h1", h1.tier()),
        ("m15", m15.tier()),
    ] {
        let Some(tier) = tier else {
            codes.insert(
                tier_key(prefix, "structure"),
                format!(
                    "봉 없음: 저장소가 이 종목의 {} 레인을 두지 않음(M15 는 상주 종목만)",
                    prefix.to_ascii_uppercase()
                ),
            );
            continue;
        };
        codes.insert(
            tier_key(prefix, "structure"),
            match tier.state {
                Some(state) => state.code().to_string(),
                None => format!("피벗 부족: 고점 {}/2 · 저점 {}/2", tier.highs, tier.lows),
            },
        );
        values.insert(
            tier_key(prefix, "pivot_run"),
            fixed(i64::from(tier.pivot_run), 0)?,
        );
        if let Some(ppm) = tier.slope_ppm {
            values.insert(tier_key(prefix, "slope_ppm"), fixed(ppm, 0)?);
        }
        for (field, distance) in [("s1_atr", tier.s1_atr), ("r1_atr", tier.r1_atr)] {
            if let Some(distance) = distance {
                values.insert(tier_key(prefix, field), distance_value(distance)?);
            }
        }
        if let Some((kind, direction)) = tier.last_break {
            codes.insert(
                tier_key(prefix, "last_break"),
                format!("{}_{}", kind.code(), direction.code()),
            );
        }
    }
    match tiers::alignment(Some(&daily.w1), Some(&daily.d1), h1.tier(), m15.tier()) {
        Some((reading, basis)) => {
            codes.insert(TIERS_ALIGNMENT.to_string(), reading.code().to_string());
            let basis: Vec<&str> = basis.iter().map(|tf| tf.code()).collect();
            codes.insert(TIERS_BASIS.to_string(), basis.join("+"));
        }
        None => {
            codes.insert(TIERS_ALIGNMENT.to_string(), TIERS_NOT_READY.to_string());
        }
    }
    Ok((values, codes))
}

/// An ATR distance at [`TIERS_DISTANCE_SCALE`], half to even.
fn distance_value(distance: f64) -> Result<Fixed> {
    let raw = (distance * 10f64.powi(i32::from(TIERS_DISTANCE_SCALE))).round_ties_even();
    if !raw.is_finite() || raw.abs() >= i64::MAX as f64 {
        return Err(contract(format!(
            "a tier distance {distance} is not a number"
        )));
    }
    fixed(raw as i64, TIERS_DISTANCE_SCALE)
}

fn fixed(raw: i64, scale: u8) -> Result<Fixed> {
    Fixed::new(raw, scale).map_err(|error| contract(error.to_string()))
}

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}
