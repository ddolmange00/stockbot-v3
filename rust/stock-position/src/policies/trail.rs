//! ③.43 구조 트레일 and ⑥ 트레일 — the raise-only runner stop.
//!
//! Port of `stockbot/position/stop_manager.py` (`trail_stop`,
//! `structure_trail_lo`), `stockbot/position/conviction_modulate.py`
//! (`structure_lo_raise_candidate`) and `stockbot/position/trail_defer.py`
//! (`should_defer_trail_raise`).
//!
//! `STRATEGY.md` §7-1 트레일 states the stop as
//! `max(고정 1.0R, 고점 − 3.0 × ATR(진입 시), 확정 스윙 저 − 0.3 ATR)`, raise-only.
//! Because the three candidates are max-combined and then clamped, dropping a
//! term (no ATR stamped, no confirmed swing low, a swing low at or above the
//! mark) can only leave the stop where the remaining terms put it — never lower
//! it. That is why every refusal below returns "term not evaluated" rather than
//! an error: a runner trail must not fail loud on a missing ATR while the
//! fixed-R leg is still protecting.

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::policies::breakeven::{raise_only, same_scale};
use crate::policies::{ForecastLean, Ratio};

/// The confirmed swing low a structure term may consume, or `None`
/// (`stop_manager.structure_trail_lo`).
///
/// One rule, one place: **a stop must never be placed above the market.** The
/// live swing low is uncapped, so a low sitting at or above the mark yields a
/// structure candidate that exceeds the mark; arming it protects nothing and
/// guarantees an exit on the next tick at a price worse than the level.
///
/// Returns the swing low only when it is positive and **strictly** below a
/// positive mark. Anything else is `None`, and refusing is never a stop
/// lowering: the caller max-combines and raise-only clamps, so dropping a term
/// can only keep the stop where it is. An unknown mark refuses too — fail
/// closed, no silent bypass.
pub fn structure_trail_lo(swing_low: Option<Price>, mark: Option<Price>) -> Option<Price> {
    let low = swing_low?;
    let mark = mark?;
    if low.raw() <= 0 || mark.raw() <= 0 {
        return None;
    }
    if low.scale() != mark.scale() {
        return None;
    }
    (low.raw() < mark.raw()).then_some(low)
}

/// Inputs to [`trail_stop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrailInputs {
    /// Stop in force.
    pub current_stop: Price,
    /// Highest mark seen, current tick included.
    pub high_water: Price,
    /// `entry − initial_stop`.
    pub per_share_risk: Price,
    /// Fixed leg distance in R.
    pub trail_r: Ratio,
    /// Daily ATR frozen at entry. `None`, or non-positive, drops the chandelier
    /// and structure terms.
    pub atr_at_entry: Option<Price>,
    /// Chandelier ATR multiple. `None` drops that term.
    pub chandelier_mult: Option<Ratio>,
    /// Confirmed swing low, already filtered through [`structure_trail_lo`].
    pub structure_lo: Option<Price>,
    /// ATR-scaled buffer below the swing low. `None` drops that term.
    pub structure_buffer_atr_mult: Option<Ratio>,
}

/// `max(fixed-R, chandelier, structure)`, raise-only clamped
/// (`stop_manager.trail_stop`).
///
/// Every subtrahend is rounded **up**, which puts each candidate at or below its
/// exact level — the direction that cannot tighten a stop past its geometry.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// on integer overflow.
pub fn trail_stop(inputs: &TrailInputs) -> Result<Price, PositionError> {
    same_scale("trail.high_water", inputs.current_stop, inputs.high_water)?;
    same_scale(
        "trail.per_share_risk",
        inputs.current_stop,
        inputs.per_share_risk,
    )?;
    let scale = inputs.current_stop.scale();

    let mut candidate = sub_ceil(
        "trail.fixed_r",
        inputs.high_water.raw(),
        inputs.trail_r,
        inputs.per_share_risk.raw(),
    )?;

    let atr = inputs
        .atr_at_entry
        .filter(|atr| atr.raw() > 0 && atr.scale() == scale);

    if let (Some(atr), Some(mult)) = (atr, inputs.chandelier_mult)
        && mult.num() > 0
    {
        let chandelier = sub_ceil("trail.chandelier", inputs.high_water.raw(), mult, atr.raw())?;
        candidate = candidate.max(chandelier);
    }

    if let (Some(atr), Some(low), Some(mult)) =
        (atr, inputs.structure_lo, inputs.structure_buffer_atr_mult)
        && low.raw() > 0
        && low.scale() == scale
    {
        let structure = sub_ceil("trail.structure", low.raw(), mult, atr.raw())?;
        candidate = candidate.max(structure);
    }

    raise_only(inputs.current_stop, Price::new(candidate, scale)?)
}

/// ③.43: the stop a confirmed swing low supports, or `None`
/// (`conviction_modulate.structure_lo_raise_candidate`).
///
/// The candidate is `swing_low × (1 − stop_below)`, computed as
/// `swing_low − ceil(swing_low × stop_below)` so it lands on the same integer
/// the Python `math.floor` of the float product does. The offset exists because
/// a stop placed **on** the structural level is taken out by a mere touch of it,
/// and because a live ladder leg resting at that price would be dismantled by
/// its own stop.
///
/// `None` when there is no usable swing low, when the mark has not held above it
/// (`mark >= swing_low`), or when the candidate does not raise the stop.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// on integer overflow.
pub fn structure_lo_raise_candidate(
    current_stop: Price,
    structure_lo: Option<Price>,
    mark: Price,
    stop_below: Ratio,
) -> Result<Option<Price>, PositionError> {
    let Some(low) = structure_lo else {
        return Ok(None);
    };
    same_scale("trail.structure_raise", current_stop, mark)?;
    same_scale("trail.structure_raise", current_stop, low)?;
    if low.raw() <= 0 || mark.raw() <= 0 || current_stop.raw() <= 0 {
        return Ok(None);
    }
    if stop_below.num() == 0 || stop_below.num() >= stop_below.den() {
        return Err(PositionError::invalid_field(
            "trail.stop_below",
            "must be in (0, 1)",
        ));
    }
    // `hold_buffer_frac` is the Python prior 0.0: the mark must have held at or
    // above the level, a touch included.
    if mark.raw() < low.raw() {
        return Ok(None);
    }
    let target = sub_ceil("trail.structure_raise", low.raw(), stop_below, low.raw())?;
    if target <= current_stop.raw() {
        return Ok(None);
    }
    Ok(Some(Price::new(target, current_stop.scale())?))
}

/// Inputs to [`should_defer_trail_raise`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferInputs {
    /// Multi-axis lean. `None` = unknown, and an unknown lean never defers.
    pub lean: Option<ForecastLean>,
    /// The stop the trail would move to.
    pub candidate_stop: Price,
    /// Stop in force.
    pub current_stop: Price,
    /// Current mark.
    pub mark: Price,
    /// `entry − initial_stop`.
    pub per_share_risk: Price,
    /// Width of the danger band above the stop, in R.
    pub danger_r: Ratio,
}

/// `true` = hold this tick's trail raise (`trail_defer.should_defer_trail_raise`).
///
/// A winner needs room to breathe, so an `ADD` lean may skip one tightening —
/// but never inside the danger band just above the stop, where skipping would
/// leave the position one wick from a stop-out with a stale stop. Deferring
/// never lowers a stop: the candidate is simply not applied, which is the
/// raise-only no-op.
///
/// All four conditions must hold: the candidate actually raises, the lean is
/// `ADD`, the geometry is known, and the mark is **strictly** above
/// `current_stop + danger_r × R`.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// on integer overflow.
pub fn should_defer_trail_raise(inputs: &DeferInputs) -> Result<bool, PositionError> {
    same_scale("trail.defer", inputs.current_stop, inputs.candidate_stop)?;
    same_scale("trail.defer", inputs.current_stop, inputs.mark)?;
    same_scale("trail.defer", inputs.current_stop, inputs.per_share_risk)?;
    if inputs.candidate_stop.raw() <= inputs.current_stop.raw() {
        return Ok(false);
    }
    if inputs.lean != Some(ForecastLean::Add) {
        return Ok(false);
    }
    if inputs.mark.raw() <= 0 || inputs.per_share_risk.raw() <= 0 {
        // Geometry unknown -> never defer (fail closed on the protective side).
        return Ok(false);
    }
    let headroom = inputs
        .mark
        .raw()
        .checked_sub(inputs.current_stop.raw())
        .ok_or(PositionError::Overflow("trail.defer"))?;
    // `headroom > danger_r × R`, as the exact cross-product.
    let left = i128::from(headroom)
        .checked_mul(i128::from(inputs.danger_r.den()))
        .ok_or(PositionError::Overflow("trail.defer"))?;
    let right = i128::from(inputs.per_share_risk.raw())
        .checked_mul(i128::from(inputs.danger_r.num()))
        .ok_or(PositionError::Overflow("trail.defer"))?;
    Ok(left > right)
}

/// `base − ceil(multiplier × factor)`, refusing rather than wrapping.
fn sub_ceil(
    field: &'static str,
    base: i64,
    multiplier: Ratio,
    factor: i64,
) -> Result<i64, PositionError> {
    let offset = multiplier.mul_ceil(factor)?;
    base.checked_sub(offset)
        .ok_or(PositionError::Overflow(field))
}
