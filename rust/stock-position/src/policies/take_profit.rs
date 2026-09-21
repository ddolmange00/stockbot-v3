//! ④ TP1 and ⑤ TP2 — target levels and scale-out quantities.
//!
//! Port of `stockbot/position/take_profit_manager.py`: `tp_target`,
//! `tp1_target_price` and `scale_out_qty`.
//!
//! Targets are `entry + k × R` and the scale-out is a fraction of the shares
//! **open at the moment the level fires**, floored to whole shares. A fraction
//! that floors to zero shares means "nothing to scale here" and the lattice
//! falls through to the next rung — never a sub-one-share order.

use stock_domain::numeric::{Price, Qty};

use crate::error::PositionError;
use crate::policies::breakeven::same_scale;
use crate::policies::{Ratio, Tp1Anchor};
use crate::state::whole_shares;

/// Price at which a take-profit level fires: `entry + r_multiple × R`
/// (`take_profit_manager.tp_target`).
///
/// The `R` term is rounded **up**: a target rounded down would fire the ladder
/// earlier than §7-1 asks for, and taking profit early is the one direction this
/// port must not drift in (the measurement cohort compares realised R).
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] on mixed scales, [`PositionError::Overflow`]
/// when the sum leaves `i64`.
pub fn tp_target(
    entry: Price,
    per_share_risk: Price,
    r_multiple: Ratio,
) -> Result<Price, PositionError> {
    same_scale("take_profit.tp_target", entry, per_share_risk)?;
    let offset = r_multiple.mul_ceil(per_share_risk.raw())?;
    let raw = entry
        .raw()
        .checked_add(offset)
        .ok_or(PositionError::Overflow("take_profit.tp_target"))?;
    Ok(Price::new(raw, entry.scale())?)
}

/// Inputs to [`tp1_target_price`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tp1Inputs {
    /// Cost basis.
    pub entry: Price,
    /// `entry − initial_stop`.
    pub per_share_risk: Price,
    /// TP1 distance in R.
    pub tp1_r: Ratio,
    /// Which level TP1 fires at.
    pub anchor: Tp1Anchor,
    /// Entry-frozen structure target (nearest resistance above entry).
    pub target_at_entry: Option<Price>,
}

/// The effective TP1 fire price (`take_profit_manager.tp1_target_price`).
///
/// [`Tp1Anchor::RMultiple`] is the pure R ladder. [`Tp1Anchor::StructureTarget`]
/// takes `min(R target, target_at_entry)`, so the entry-frozen structure target
/// takes the profit earlier when it is **closer** than the R target; when the R
/// target is closer the two are identical. The result is therefore never above
/// the R target — TP1 only ever fires the same or sooner, and never relaxes a
/// stop or an exit.
///
/// Fallback to the pure R target when `target_at_entry` is absent or not above
/// entry: the entry fill may exceed the scan-time target, and a target at or
/// below entry would place TP1 at or below entry and defeat the ladder.
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] when `target_at_entry` is on another scale,
/// plus whatever [`tp_target`] refuses.
pub fn tp1_target_price(inputs: &Tp1Inputs) -> Result<Price, PositionError> {
    let r_target = tp_target(inputs.entry, inputs.per_share_risk, inputs.tp1_r)?;
    if inputs.anchor != Tp1Anchor::StructureTarget {
        return Ok(r_target);
    }
    let Some(structure) = inputs.target_at_entry else {
        return Ok(r_target);
    };
    same_scale("take_profit.target_at_entry", inputs.entry, structure)?;
    if structure.raw() <= inputs.entry.raw() {
        return Ok(r_target);
    }
    Ok(if structure.raw() < r_target.raw() {
        structure
    } else {
        r_target
    })
}

/// Whole shares to sell at a take-profit level: `floor(qty_open × fraction)`,
/// clamped to `[0, qty_open]` (`take_profit_manager.scale_out_qty`).
///
/// # Errors
///
/// [`PositionError::InvalidField`] when `qty_open` is not whole shares or is
/// negative, and [`PositionError::Overflow`] on an out-of-range product.
pub fn scale_out_qty(qty_open: Qty, fraction: Ratio) -> Result<Qty, PositionError> {
    whole_shares("take_profit.scale_out_qty", qty_open)?;
    if qty_open.raw() < 0 {
        return Err(PositionError::invalid_field(
            "take_profit.scale_out_qty",
            "open quantity must not be negative",
        ));
    }
    let taken = fraction.mul_floor(qty_open.raw())?;
    Ok(Qty::new(taken.clamp(0, qty_open.raw()), qty_open.scale())?)
}
