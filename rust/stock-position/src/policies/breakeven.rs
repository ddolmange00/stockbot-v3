//! ③.5 본절 arm — the raise-only invariant and the break-even lock.
//!
//! Port of `stockbot/position/stop_manager.py`: `raise_only`, `breakeven_stop`,
//! `breakeven_lock_level` and `arm_breakeven_stop`, with the meaning unchanged
//! and the arithmetic moved from `f64` to integer ticks.
//!
//! `raise_only` is the whole safety rule in one line, and everything in this
//! crate's policy layer that produces a stop goes through it. The reducer checks
//! the same rule again on the finished transition
//! ([`crate::safety::check_invariants`]); the duplication is deliberate, because
//! the invariant must hold for policies this file has never seen.

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::policies::Ratio;

/// The new stop, never below the current one (`stop_manager.raise_only`).
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] when the two prices are not on the same
/// scale — comparing raw values across scales is how a stop ends up a hundred
/// times too low.
pub fn raise_only(current: Price, candidate: Price) -> Result<Price, PositionError> {
    same_scale("breakeven.raise_only", current, candidate)?;
    Ok(if candidate.raw() > current.raw() {
        candidate
    } else {
        current
    })
}

/// Move the stop to break-even (entry) — but only if that raises it
/// (`stop_manager.breakeven_stop`).
///
/// Infallible on matching scales, and the two prices always match here: both
/// come out of one [`crate::PositionState`]. A mismatch returns `current`, which
/// is the no-op, because refusing to raise is never a stop lowering.
pub fn breakeven_stop(current: Price, entry: Price) -> Price {
    match raise_only(current, entry) {
        Ok(stop) => stop,
        Err(_) => current,
    }
}

/// The level a break-even arm locks in: `entry + lock_r × R`
/// (`stop_manager.breakeven_lock_level`).
///
/// The `R` term is rounded **up**, so the locked level is never below what
/// §7-1 asks for. With the canonical `lock_r = 0` the term is exactly zero and
/// this is entry.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// when the sum leaves `i64`.
pub fn breakeven_lock_level(
    entry: Price,
    per_share_risk: Price,
    lock_r: Ratio,
) -> Result<Price, PositionError> {
    same_scale("breakeven.lock_level", entry, per_share_risk)?;
    let offset = lock_r.mul_ceil(per_share_risk.raw())?;
    let raw = entry
        .raw()
        .checked_add(offset)
        .ok_or(PositionError::Overflow("breakeven.lock_level"))?;
    Ok(Price::new(raw, entry.scale())?)
}

/// Inputs to [`arm_breakeven_stop`], named so a mark and an entry cannot swap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmInputs {
    /// Stop in force.
    pub current_stop: Price,
    /// Cost basis.
    pub entry: Price,
    /// `entry − initial_stop`, always positive.
    pub per_share_risk: Price,
    /// `high_water − entry`, floored at zero. `None` = the excursion is unknown
    /// this tick, which is a no-op: a stop is never raised on absent data.
    pub mfe_numerator: Option<i64>,
    /// Excursion that arms the lock, in R.
    pub arm_r: Ratio,
    /// How far above entry the lock sits, in R.
    pub lock_r: Ratio,
    /// Current mark. The arm is deferred while the lock level is not strictly
    /// below it.
    pub mark: Price,
}

/// Pre-TP1 give-back protection: once `MFE` reaches `arm_r` R, raise the stop to
/// `entry + lock_r × R` (`stop_manager.arm_breakeven_stop`).
///
/// Three refusals, all of them returning `current_stop` unchanged:
///
/// * `mfe_numerator` is `None` — unknown excursion, never arm on absent data;
/// * `MFE < arm_r` — the threshold is not reached;
/// * the lock level is **not strictly below the mark** — arming there does not
///   protect break-even, it guarantees an exit on the next tick at a price worse
///   than the level (DK-18 S1-3; the deterministic churn that burned US PAA on
///   2026-09-02). Deferring costs nothing: the plan stop keeps protecting and
///   the arm fires on any later tick whose mark clears the level.
///
/// The result is [`raise_only`]-clamped, so none of the three can lower a stop
/// and neither can a successful arm.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// on integer overflow, and [`PositionError::invalid_field`] when `lock_r` sits
/// outside `[0, arm_r]` — below zero it would lock in a loss, above `arm_r` it
/// would place the stop above the excursion that armed it (the Python
/// fail-loud contract, kept).
pub fn arm_breakeven_stop(inputs: &ArmInputs) -> Result<Price, PositionError> {
    same_scale("breakeven.arm", inputs.entry, inputs.per_share_risk)?;
    same_scale("breakeven.arm", inputs.entry, inputs.current_stop)?;
    same_scale("breakeven.arm", inputs.entry, inputs.mark)?;
    if inputs.per_share_risk.raw() <= 0 {
        return Err(PositionError::invalid_field(
            "breakeven.arm.per_share_risk",
            "must be positive",
        ));
    }
    if inputs.arm_r.num() == 0 {
        return Err(PositionError::invalid_field(
            "breakeven.arm.arm_r",
            "must be > 0",
        ));
    }
    // lock_r <= arm_r, compared as exact fractions.
    let lock_above_arm = i128::from(inputs.lock_r.num()) * i128::from(inputs.arm_r.den())
        > i128::from(inputs.arm_r.num()) * i128::from(inputs.lock_r.den());
    if lock_above_arm {
        return Err(PositionError::invalid_field(
            "breakeven.arm.lock_r",
            "must be within [0, arm_r]",
        ));
    }

    let Some(mfe) = inputs.mfe_numerator else {
        return Ok(inputs.current_stop);
    };
    if mfe < 0 {
        return Err(PositionError::invalid_field(
            "breakeven.arm.mfe_numerator",
            "must be >= 0",
        ));
    }
    if !inputs.arm_r.at_or_above(mfe, inputs.per_share_risk.raw())? {
        return Ok(inputs.current_stop);
    }
    let candidate = breakeven_lock_level(inputs.entry, inputs.per_share_risk, inputs.lock_r)?;
    if candidate.raw() >= inputs.mark.raw() {
        return Ok(inputs.current_stop);
    }
    raise_only(inputs.current_stop, candidate)
}

pub(crate) fn same_scale(
    field: &'static str,
    left: Price,
    right: Price,
) -> Result<(), PositionError> {
    if left.scale() == right.scale() {
        return Ok(());
    }
    Err(PositionError::ScaleMismatch(field))
}
