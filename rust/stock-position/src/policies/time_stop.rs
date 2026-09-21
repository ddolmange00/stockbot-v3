//! ⑧ time-stop — the dead-money exit, lowest precedence in the §7-1 lattice.
//!
//! Port of `stockbot/position/time_stop.py::compute_time_stop`.
//!
//! The protective stop owns losers and the trail owns winners; neither addresses
//! the middle — a lot that filled, sat for many bars, never reached a meaningful
//! favourable excursion and is now just occupying capital. This is the live
//! analogue of the vertical barrier in a triple-barrier label, made
//! **conditional**: the horizon fires only for dead money, never for a position
//! that actually moved.
//!
//! Three design invariants, all of them refusals:
//!
//! * `INITIAL_RISK` only. A lot that reached TP1 or the runner has proven it can
//!   move and is owned by the raise-only trail.
//! * `bars_held` unknown is a hold. Never act on the absence of a datum.
//! * `MFE ≥ min_mfe_r` is a hold, even past the horizon. The excursion gate, not
//!   the calendar, decides.

use stock_domain::numeric::Price;

use crate::error::PositionError;
use crate::policies::{LadderStage, Ratio};

/// Inputs to [`should_time_stop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeStopInputs {
    /// Where the lot sits on the take-profit ladder.
    pub stage: LadderStage,
    /// Completed bars since entry. `None` = unknown -> hold.
    pub bars_held: Option<u32>,
    /// `max(0, high_water − entry)`.
    pub mfe_numerator: i64,
    /// `entry − initial_stop`.
    pub per_share_risk: Price,
    /// Bars of stall before the horizon opens.
    pub stall_bars: u32,
    /// Excursion strictly below which the lot is dead money.
    pub min_mfe_r: Ratio,
}

/// `true` = flush the lot as dead money (`time_stop.compute_time_stop`'s
/// `TIME_EXIT`).
///
/// # Errors
///
/// [`PositionError::invalid_field`] when `stall_bars` is zero or `min_mfe_r` is
/// zero — with either, the stall test is unreachable and the governor is
/// silently disabled, which is the one failure mode this rule must not have.
/// [`PositionError::Overflow`] on integer overflow.
pub fn should_time_stop(inputs: &TimeStopInputs) -> Result<bool, PositionError> {
    if inputs.stall_bars == 0 {
        return Err(PositionError::invalid_field(
            "time_stop.stall_bars",
            "must be >= 1",
        ));
    }
    if inputs.min_mfe_r.num() == 0 {
        return Err(PositionError::invalid_field(
            "time_stop.min_mfe_r",
            "must be > 0 — zero makes the stall trigger unreachable",
        ));
    }
    if inputs.stage != LadderStage::InitialRisk {
        return Ok(false);
    }
    let Some(bars) = inputs.bars_held else {
        return Ok(false);
    };
    if bars < inputs.stall_bars {
        return Ok(false);
    }
    if inputs.per_share_risk.raw() <= 0 {
        return Ok(false);
    }
    inputs
        .min_mfe_r
        .strictly_above(inputs.mfe_numerator, inputs.per_share_risk.raw())
}
