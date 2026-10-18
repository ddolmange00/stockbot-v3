//! ⑥.5 피라미딩 — the add-to-winner decision.
//!
//! Port of the decision half of the Python pyramid
//! (`stockbot/position/position_manager.py::_maybe_pyramid`, deleted with the
//! Python decider in STR-25 S3, and `stop_manager.pyramid_new_stop`), held to
//! `STRATEGY.md` §7-1 불타기:
//!
//! > MFE ≥ 1.0R arm · 최대 3회 · 직전 leg × 0.5 축소 · conviction ≥ 1.2 게이트 ·
//! > 추가 후 stop = new_avg − 총1R/new_qty (총손실 ≤ 최초 1R) … 추가는 신고가 갱신
//! > ∧ MFE ≥ 1R ∧ count < 3 (전부 AND), 손실 중 추가 구조적 불가.
//!
//! [`propose_pyramid`] only **decides**. It sends nothing and moves no stop:
//! the add becomes an order through `PositionEvent::PyramidRequested`, which
//! the reducer validates again against the lot's own books (count, size, the
//! plan's unfilled rungs, the frozen 1R) and whose fills carry the mandatory
//! raise `new_stop = new_avg − 1R / new_qty` (`reducer.rs` `on_fill`).
//!
//! # Gates, in the Python order
//!
//! | # | refusal | rule |
//! |---|---|---|
//! | 1 | [`PyramidRefusal::MaxAddsReached`] | adds that bought or are live `≥ max_adds` (3) |
//! | 2 | [`PyramidRefusal::NoNewHigh`] | the decision price is not strictly above every earlier mark |
//! | 3 | [`PyramidRefusal::InsufficientMfe`] | `(price − entry) < arm_r × R` (1.0R) |
//! | 4 | [`PyramidRefusal::ConvictionNotAdd`] | the forecast lean is not `ADD` (`score ≥ 1.2` on ≥ 2 axes) |
//! | 5 | [`PyramidRefusal::AddQtyBelowOne`] | `floor(previous leg × size_ratio)` is below one share |
//! | 6 | [`PyramidRefusal::NewAverageNotAboveStop`] | the new average would sit at or below the stop |
//! | 7 | [`PyramidRefusal::NewStopNotBelowAverage`] | the raised stop would sit at or above the new average |
//!
//! The Python's LLM veto (`interpretation_add_veto_enabled` ∧
//! `interpretation_add_caution`, between 1 and 2) is not ported: `AGENTS.md`
//! §3 gives an LLM no say in an order. The Python sized
//! `max(1, floor(prev × 0.5))`, adding one share when the halving floors to
//! zero; `STRATEGY.md` §7-1 calls that case a contract violation
//! (`pyramid_add_qty_below_one`) and "직전 leg × 0.5 축소" cannot be met by
//! an equal leg, so gate 5 refuses it.
//!
//! # Numbers
//!
//! Exact integers throughout: `MFE ≥ 1R` is a cross-product, the new average is
//! the rational `cost' / qty'` compared by cross-multiplication, and the
//! projected stop is the reducer's own `ceil((cost' − 1R) / qty')` rounded up
//! onto the market's tick grid, so the stop this proposal promises is the one a
//! whole fill at the limit applies — and gate 7 judges that grid level.

use stock_data::tick::round_to_market_tick;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Money, Price, Qty, RoundMode};

use crate::error::PositionError;
use crate::policies::breakeven::same_scale;
use crate::policies::{ForecastLean, Ratio};
use crate::state::{MAX_PYRAMID_ADDS, ceil_div};

/// `STRATEGY.md` §7-1 불타기 parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PyramidParams {
    /// MFE at which an add arms, in R. §7-1: `1.0R`.
    pub arm_r: Ratio,
    /// Adds per lot. §7-1: `최대 3회`.
    pub max_adds: u32,
    /// Each add as a fraction of the previous leg. §7-1: `× 0.5`.
    pub size_ratio: Ratio,
}

impl PyramidParams {
    /// `STRATEGY.md` §7-1 as written (= the Python `ManageParams` defaults
    /// `pyramid_arm_r = 1.0`, `pyramid_max_adds = 3`, `pyramid_size_ratio = 0.5`).
    ///
    /// # Errors
    ///
    /// Only through [`Ratio::new`]; every literal is in range.
    pub fn canonical() -> Result<PyramidParams, PositionError> {
        Ok(PyramidParams {
            arm_r: Ratio::new(1, 1)?,
            max_adds: MAX_PYRAMID_ADDS as u32,
            size_ratio: Ratio::new(1, 2)?,
        })
    }
}

/// Everything one pyramid decision reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PyramidInputs {
    /// Whose tick grid the raised stop lands on (rounded up, as the reducer
    /// raises it).
    pub market: MarketId,
    /// The decision price — a completed bar's close — and the add's limit.
    pub mark: Price,
    /// The highest mark seen **before** this decision; the lot's average when
    /// nothing was seen yet (the Python opens `high_water_price` at entry).
    pub prior_high_water: Price,
    /// Cost basis per share.
    pub entry: Price,
    /// The R the lot is managed in: `entry − risk anchor`.
    pub per_share_risk: Price,
    /// Stop in force.
    pub current_stop: Price,
    /// Shares held.
    pub qty_open: Qty,
    /// Exact cost of the shares held.
    pub cost_basis: Money,
    /// The frozen 1R.
    pub risk_1r: Money,
    /// Shares the lot bought before any add — the first add's "previous leg"
    /// (the Python `qty_initial`).
    pub base_qty: Qty,
    /// Shares the latest add bought, once one has.
    pub last_add_qty: Option<Qty>,
    /// Adds that bought or are still live.
    pub adds_taken: u32,
    /// The forecast lean; `None` = unknown, which never adds.
    pub lean: Option<ForecastLean>,
}

code_enum! {
    /// Why no add was proposed (the Python `_reject("pyramid", …)` reasons).
    pub enum PyramidRefusal {
        /// Three adds already bought or are live.
        MaxAddsReached => "max_adds_reached",
        /// The price is not a new high.
        NoNewHigh => "no_new_high",
        /// The excursion is below the arm.
        InsufficientMfe => "insufficient_mfe",
        /// The forecast lean is not `ADD`.
        ConvictionNotAdd => "conviction_not_add",
        /// The halved leg floors below one share.
        AddQtyBelowOne => "pyramid_add_qty_below_one",
        /// The new average would not clear the stop.
        NewAverageNotAboveStop => "new_average_not_above_stop",
        /// The raised stop would not sit below the new average.
        NewStopNotBelowAverage => "new_stop_not_below_average",
        /// §7-1b (`SWING_PM_V4`): the stop is below the average — the lot could
        /// still lose, so it is not added to.
        StopBelowAverage => "stop_below_average",
        /// §7-1b: the daily close is above `EMA20 + overheat × ATR`.
        Overheated => "overheated",
        /// §7-1b: EMA20 or the daily ATR is unknown.
        OverheatUnknown => "overheat_unknown",
        /// §7-1b: the stop the add brings would not sit below the add's price.
        StopNotBelowPrice => "stop_not_below_price",
        /// FLOW-1018 §1-7 (정민님 '추가 뒤 손절 ≥ 평단'): even one share would lift the lot's
        /// average over the stop in force.
        LiftsAverageOverStop => "pyramid_lifts_average_over_stop",
    }
}

/// What [`propose_pyramid`] decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PyramidVerdict {
    /// Add `qty` at `limit`; once it fills the stop is at least `projected_stop`.
    Add {
        /// Shares to buy.
        qty: Qty,
        /// The order's limit: the decision price.
        limit: Price,
        /// `max(stop, ceil((cost' − 1R) / qty'))` if the whole add fills at
        /// `limit` — the reducer's own raise.
        projected_stop: Price,
    },
    /// No add, and why.
    Refused(PyramidRefusal),
}

/// The projected stop after `add` shares at `limit`: `max(current,
/// tick_ceil(ceil((cost + add·limit − 1R) / (qty + add))))` — the reducer's
/// raise, on the market's grid — and the new cost and quantity.
pub(crate) fn projection(
    inputs: &PyramidInputs,
    add: i64,
) -> Result<(i128, i128, i128), PositionError> {
    let new_qty = i128::from(inputs.qty_open.raw()) + i128::from(add);
    let new_cost =
        i128::from(inputs.cost_basis.raw()) + i128::from(add) * i128::from(inputs.mark.raw());
    let numerator = new_cost - i128::from(inputs.risk_1r.raw());
    let numerator =
        i64::try_from(numerator).map_err(|_| PositionError::Overflow("pyramid.projected_stop"))?;
    let qty = i64::try_from(new_qty).map_err(|_| PositionError::Overflow("pyramid.new_qty"))?;
    let mut required = ceil_div(numerator, qty);
    if required > 0 {
        required = round_to_market_tick(
            inputs.market,
            Price::new(required, inputs.mark.scale())?,
            RoundMode::Up,
        )
        .map_err(|err| PositionError::invalid_field("pyramid.tick_ceil", &err.to_string()))?
        .raw();
    }
    let stop = i128::from(required).max(i128::from(inputs.current_stop.raw()));
    Ok((stop, new_cost, new_qty))
}

/// ⑥.5: whether to add to this winner now, how much, and the stop that add
/// brings (module doc).
///
/// # Errors
///
/// [`PositionError::ScaleMismatch`] when the prices or the money are not on
/// one scale, [`PositionError::Overflow`] on integer overflow.
pub fn propose_pyramid(
    inputs: &PyramidInputs,
    params: &PyramidParams,
) -> Result<PyramidVerdict, PositionError> {
    let scale = inputs.entry.scale();
    same_scale("pyramid.mark", inputs.entry, inputs.mark)?;
    same_scale(
        "pyramid.prior_high_water",
        inputs.entry,
        inputs.prior_high_water,
    )?;
    same_scale(
        "pyramid.per_share_risk",
        inputs.entry,
        inputs.per_share_risk,
    )?;
    same_scale("pyramid.current_stop", inputs.entry, inputs.current_stop)?;
    if inputs.cost_basis.scale() != scale || inputs.risk_1r.scale() != scale {
        return Err(PositionError::ScaleMismatch("pyramid.money"));
    }
    let refuse = |reason| Ok(PyramidVerdict::Refused(reason));

    // 1 — depth.
    if inputs.adds_taken >= params.max_adds {
        return refuse(PyramidRefusal::MaxAddsReached);
    }
    // 2 — a new high: strictly above every earlier mark.
    if inputs.mark.raw() <= inputs.prior_high_water.raw() {
        return refuse(PyramidRefusal::NoNewHigh);
    }
    // 3 — MFE ≥ arm_r R, measured at the new high (= the decision price).
    if inputs.per_share_risk.raw() <= 0 {
        return refuse(PyramidRefusal::InsufficientMfe);
    }
    let excursion = inputs
        .mark
        .raw()
        .checked_sub(inputs.entry.raw())
        .ok_or(PositionError::Overflow("pyramid.excursion"))?;
    if !params
        .arm_r
        .at_or_above(excursion, inputs.per_share_risk.raw())?
    {
        return refuse(PyramidRefusal::InsufficientMfe);
    }
    // 4 — conviction ≥ 1.2: the forecast's ADD lean.
    if inputs.lean != Some(ForecastLean::Add) {
        return refuse(PyramidRefusal::ConvictionNotAdd);
    }
    // 5 — the previous leg, halved.
    let previous = inputs.last_add_qty.unwrap_or(inputs.base_qty);
    let add = params.size_ratio.mul_floor(previous.raw())?;
    if add < 1 {
        return refuse(PyramidRefusal::AddQtyBelowOne);
    }
    // 6 — the new average must clear the stop: cost' > stop × qty'.
    let (projected, new_cost, new_qty) = projection(inputs, add)?;
    if new_cost <= i128::from(inputs.current_stop.raw()) * new_qty {
        return refuse(PyramidRefusal::NewAverageNotAboveStop);
    }
    // 7 — and the raised stop must stay below it: stop' × qty' < cost'.
    if projected * new_qty >= new_cost {
        return refuse(PyramidRefusal::NewStopNotBelowAverage);
    }
    let projected =
        i64::try_from(projected).map_err(|_| PositionError::Overflow("pyramid.projected_stop"))?;
    Ok(PyramidVerdict::Add {
        qty: Qty::new(add, 0)?,
        limit: inputs.mark,
        projected_stop: Price::new(projected, scale)?,
    })
}
