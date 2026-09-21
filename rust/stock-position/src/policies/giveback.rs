//! ③.4 giveback and ③.42 역신호 — the two profit-protection exits.
//!
//! Port of the `STRATEGY.md` §7-1 giveback row and
//! `stockbot/position/dynamic_manage.py::should_reverse_signal_exit`. Both sit
//! between the protective stop (③) and the take-profit ladder (④/⑤): a
//! give-back or an invalidation is an exit, and `P1 EXIT` preempts every
//! `P2 PARTIAL` and `P3 TIGHTEN` below it.
//!
//! The two are deliberately asymmetric. Giveback protects a **winner** — it arms
//! only after the excursion reached `giveback_arm_r` R. The reverse signal
//! flushes a **loser** — it refuses at or above `reverse_signal_min_mfe_r`,
//! because a soft exit on a winner measured −0.062R against the baseline over
//! 2,571 KR trades (the reason the multi-axis forecast was retargeted from
//! exits to the pyramiding gate).

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::policies::breakeven::same_scale;
use crate::policies::{ForecastLean, Ratio};

/// Inputs to [`should_giveback_exit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GivebackInputs {
    /// Cost basis.
    pub entry: Price,
    /// `entry − initial_stop`.
    pub per_share_risk: Price,
    /// Highest mark seen, current tick included.
    pub high_water: Price,
    /// Current mark.
    pub mark: Price,
    /// Excursion that arms the rule, in R.
    pub arm_r: Ratio,
    /// Handed-back fraction of that excursion which fires it.
    pub frac: Ratio,
}

/// §7-1 giveback: `MFE ≥ arm_r R` and then `frac` of the excursion handed back.
///
/// The denominator is `high_water − entry`. When it is not positive the lot has
/// never traded above its cost basis, there is no excursion to give back, and
/// the rule is **not evaluated** — the Python branch guards the same division.
///
/// Both tests are exact integer cross-products, so "exactly 40% handed back" is
/// a fire on every machine rather than a coin flip on the last bit of a float
/// division.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// on integer overflow.
pub fn should_giveback_exit(inputs: &GivebackInputs) -> Result<bool, PositionError> {
    same_scale("giveback.high_water", inputs.entry, inputs.high_water)?;
    same_scale("giveback.mark", inputs.entry, inputs.mark)?;
    same_scale(
        "giveback.per_share_risk",
        inputs.entry,
        inputs.per_share_risk,
    )?;
    if inputs.per_share_risk.raw() <= 0 {
        return Ok(false);
    }
    let excursion = inputs
        .high_water
        .raw()
        .checked_sub(inputs.entry.raw())
        .ok_or(PositionError::Overflow("giveback.excursion"))?;
    if excursion <= 0 {
        return Ok(false);
    }
    if !inputs
        .arm_r
        .at_or_above(excursion, inputs.per_share_risk.raw())?
    {
        return Ok(false);
    }
    let handed_back = inputs
        .high_water
        .raw()
        .checked_sub(inputs.mark.raw())
        .ok_or(PositionError::Overflow("giveback.handed_back"))?;
    inputs.frac.at_or_above(handed_back, excursion)
}

/// Inputs to [`should_reverse_signal_exit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReverseSignalInputs {
    /// Multi-axis lean. `None` = unknown, which never fires.
    pub lean: Option<ForecastLean>,
    /// `max(0, high_water − entry)`.
    pub mfe_numerator: i64,
    /// `entry − initial_stop`.
    pub per_share_risk: Price,
    /// Whether the mark is below the entry-frozen structural level.
    pub structure_broken: bool,
    /// How many forecast axes were present.
    pub forecast_axes: u8,
    /// Excursion at or above which the rule refuses (winner protection).
    pub min_mfe_r: Ratio,
    /// How many axes must be present.
    pub min_axes: u8,
}

/// ③.42: `EXIT` lean ∧ structure broken ∧ loser ∧ enough axes
/// (`dynamic_manage.should_reverse_signal_exit`).
///
/// A winner never leaves through this path: `MFE` at or above `min_mfe_r` R
/// refuses, strictly.
///
/// # Errors
///
/// [`PositionError::Overflow`] on integer overflow in the excursion comparison.
pub fn should_reverse_signal_exit(inputs: &ReverseSignalInputs) -> Result<bool, PositionError> {
    if inputs.lean != Some(ForecastLean::Exit) {
        return Ok(false);
    }
    if !inputs.structure_broken {
        return Ok(false);
    }
    if inputs.per_share_risk.raw() <= 0 {
        return Ok(false);
    }
    if !inputs
        .min_mfe_r
        .strictly_above(inputs.mfe_numerator, inputs.per_share_risk.raw())?
    {
        return Ok(false);
    }
    Ok(inputs.forecast_axes >= inputs.min_axes)
}
