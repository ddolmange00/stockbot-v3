//! Closed-lot aggregates and the drawdown of a sealed equity curve
//! (`plan/UI.md` §18 R2 · P2, `STRATEGY.md` §11 measurement).
//!
//! What a reader of the ledger asks after the fact — how often a closed lot
//! made money, what it made in units of the risk it was opened with, how the
//! money won compares with the money lost, and how far the book fell from a
//! peak — computed from the ledger's own numbers and nothing else. Nothing
//! here feeds a decision: the answers are measurements, and `STRATEGY.md` §11
//! makes a measurement produce a label (`HOLD` below 30 closed lots,
//! `REVIEW` from 30 on) and never an adjustment.
//!
//! Rules, each chosen so a number cannot look better than the ledger:
//!
//! * **No sample, no aggregate.** An empty slice is `None`, never a zero win
//!   rate or a zero drawdown.
//! * **Integer money.** Every amount is summed at the widest scale the inputs
//!   carry, in `i128`, so nothing is rounded before a ratio is taken. A ratio is
//!   in basis points and floors toward negative infinity (`div_euclid`): a loss
//!   rounds to the larger loss.
//! * **R only where the lot carries its 1R.** `initial_risk_1r` is the budget
//!   frozen at entry (`stock_position::PositionState::initial_risk_1r`); a lot
//!   without one (an ACCUMULATE lot has no R — `STRATEGY.md` §11 keeps it out of
//!   the net-R cohort) or with a non-positive one is counted as excluded, not
//!   given a denominator.
//! * **Profit factor is undefined without a loss.** Gross profit over a zero
//!   gross loss is `None`, not infinity and not a large number.
//! * **The mean is never alone.** §11 forbids an average headline; the R block
//!   always carries the sample size and the median beside the mean.

use stock_domain::numeric::Money;
use thiserror::Error;

/// Identity of the rules above, for a reader to cite.
pub const PERFORMANCE_RULE_ID: &str = "closed_lot_aggregates.v1";

/// Closed lots from which `STRATEGY.md` §11 labels a measurement `REVIEW`
/// rather than `HOLD`.
pub const REVIEW_MIN_CLOSED: u64 = 30;

/// Basis points in one whole (a rate) or in one R.
pub const BP: i128 = 10_000;

/// Why an aggregate could not be computed.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum PerformanceError {
    /// An amount left `i128`/`i64`, or a scale left the numeric contract.
    #[error("performance arithmetic overflowed at {0}")]
    Overflow(&'static str),
}

/// An exact amount: `raw` at `scale` decimal places.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Amount {
    /// Integer value at [`Amount::scale`].
    pub raw: i128,
    /// Decimal places.
    pub scale: u8,
}

/// One closed lot, as the ledger states it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ClosedLot {
    /// Realized P&L net of every fee the lot paid (`PositionLot::realized_pnl`).
    pub realized_pnl: Money,
    /// The 1R budget frozen at entry, when the lot has one.
    pub initial_risk_1r: Option<Money>,
}

/// The R multiples of the lots that carry a positive 1R.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RStats {
    /// Lots in the R sample.
    pub n: u64,
    /// Lots of the aggregate left out of it (no 1R, or a non-positive one).
    pub excluded: u64,
    /// Mean R, in basis points of R, floored.
    pub mean_bp: i64,
    /// Median R in basis points (the floored mean of the middle two for an
    /// even sample).
    pub median_bp: i64,
    /// Smallest R in the sample.
    pub min_bp: i64,
    /// Largest R in the sample.
    pub max_bp: i64,
}

/// Aggregates of a non-empty set of closed lots.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ClosedLotAggregates {
    /// Closed lots.
    pub closed: u64,
    /// Lots whose realized P&L is above zero.
    pub wins: u64,
    /// Lots whose realized P&L is below zero.
    pub losses: u64,
    /// Lots whose realized P&L is exactly zero.
    pub breakeven: u64,
    /// `wins / closed`, in basis points, floored.
    pub win_rate_bp: i64,
    /// Sum of the positive realized P&L.
    pub gross_profit: Amount,
    /// Sum of the negative realized P&L, as a magnitude (never negative).
    pub gross_loss: Amount,
    /// Sum of every realized P&L.
    pub net: Amount,
    /// `gross_profit / gross_loss` in basis points, floored; `None` when there
    /// is no loss.
    pub profit_factor_bp: Option<i64>,
    /// The R block; `None` when no lot carries a positive 1R.
    pub r: Option<RStats>,
    /// `HOLD` below [`REVIEW_MIN_CLOSED`] closed lots, `REVIEW` from it on.
    pub evidence_label: &'static str,
}

/// The largest fall from a running peak of an equity curve.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Drawdown {
    /// Points on the curve.
    pub points: u64,
    /// The largest peak-to-trough fall (zero when the curve never fell).
    pub max_drawdown: Amount,
    /// That fall in basis points of its peak, floored toward the larger fall;
    /// `None` when the peak is not positive.
    pub max_drawdown_bp: Option<i64>,
    /// Index of the peak the largest fall started from.
    pub peak_index: usize,
    /// Index of the trough it reached.
    pub trough_index: usize,
}

fn widest(values: impl Iterator<Item = u8>) -> u8 {
    values.max().unwrap_or(0)
}

fn at_scale(value: Money, scale: u8) -> Result<i128, PerformanceError> {
    let widen = 10_i128
        .checked_pow(u32::from(scale.saturating_sub(value.scale())))
        .ok_or(PerformanceError::Overflow("scale"))?;
    i128::from(value.raw())
        .checked_mul(widen)
        .ok_or(PerformanceError::Overflow("widen"))
}

fn add(a: i128, b: i128, field: &'static str) -> Result<i128, PerformanceError> {
    a.checked_add(b).ok_or(PerformanceError::Overflow(field))
}

fn ratio_bp(
    numerator: i128,
    denominator: i128,
    field: &'static str,
) -> Result<i64, PerformanceError> {
    let scaled = numerator
        .checked_mul(BP)
        .ok_or(PerformanceError::Overflow(field))?;
    i64::try_from(scaled.div_euclid(denominator)).map_err(|_| PerformanceError::Overflow(field))
}

/// The aggregates of `lots` (module doc), or `None` for no lot.
///
/// # Errors
///
/// [`PerformanceError::Overflow`] when a sum or a ratio leaves the integer
/// range.
pub fn aggregate(lots: &[ClosedLot]) -> Result<Option<ClosedLotAggregates>, PerformanceError> {
    if lots.is_empty() {
        return Ok(None);
    }
    let scale = widest(
        lots.iter()
            .flat_map(|lot| [Some(lot.realized_pnl), lot.initial_risk_1r])
            .flatten()
            .map(Money::scale),
    );
    let (mut wins, mut losses, mut breakeven) = (0_u64, 0_u64, 0_u64);
    let (mut profit, mut loss, mut net) = (0_i128, 0_i128, 0_i128);
    let mut r_values: Vec<i64> = Vec::new();
    let mut excluded = 0_u64;
    for lot in lots {
        let pnl = at_scale(lot.realized_pnl, scale)?;
        net = add(net, pnl, "net")?;
        match pnl.signum() {
            1 => {
                wins += 1;
                profit = add(profit, pnl, "gross_profit")?;
            }
            -1 => {
                losses += 1;
                loss = add(loss, -pnl, "gross_loss")?;
            }
            _ => breakeven += 1,
        }
        match lot.initial_risk_1r {
            Some(risk) if risk.raw() > 0 => {
                r_values.push(ratio_bp(pnl, at_scale(risk, scale)?, "r_multiple")?);
            }
            _ => excluded += 1,
        }
    }
    let closed = u64::try_from(lots.len()).map_err(|_| PerformanceError::Overflow("closed"))?;
    let win_rate_bp = ratio_bp(i128::from(wins), i128::from(closed), "win_rate")?;
    let profit_factor_bp = if loss == 0 {
        None
    } else {
        Some(ratio_bp(profit, loss, "profit_factor")?)
    };
    let r = if r_values.is_empty() {
        None
    } else {
        r_values.sort_unstable();
        let n = r_values.len();
        let sum = r_values
            .iter()
            .try_fold(0_i128, |acc, value| add(acc, i128::from(*value), "r_sum"))?;
        let count = i128::try_from(n).map_err(|_| PerformanceError::Overflow("r_n"))?;
        let mean = i64::try_from(sum.div_euclid(count))
            .map_err(|_| PerformanceError::Overflow("r_mean"))?;
        let median = if n % 2 == 1 {
            r_values[n / 2]
        } else {
            let pair = i128::from(r_values[n / 2 - 1]) + i128::from(r_values[n / 2]);
            i64::try_from(pair.div_euclid(2)).map_err(|_| PerformanceError::Overflow("r_median"))?
        };
        Some(RStats {
            n: u64::try_from(n).map_err(|_| PerformanceError::Overflow("r_n"))?,
            excluded,
            mean_bp: mean,
            median_bp: median,
            min_bp: r_values[0],
            max_bp: r_values[n - 1],
        })
    };
    Ok(Some(ClosedLotAggregates {
        closed,
        wins,
        losses,
        breakeven,
        win_rate_bp,
        gross_profit: Amount { raw: profit, scale },
        gross_loss: Amount { raw: loss, scale },
        net: Amount { raw: net, scale },
        profit_factor_bp,
        r,
        evidence_label: if closed < REVIEW_MIN_CLOSED {
            "HOLD"
        } else {
            "REVIEW"
        },
    }))
}

/// The maximum drawdown of `curve`, oldest point first, or `None` for an
/// empty curve.
///
/// # Errors
///
/// [`PerformanceError::Overflow`] when a difference or the ratio leaves the
/// integer range.
pub fn max_drawdown(curve: &[Money]) -> Result<Option<Drawdown>, PerformanceError> {
    if curve.is_empty() {
        return Ok(None);
    }
    let scale = widest(curve.iter().map(|point| point.scale()));
    let values = curve
        .iter()
        .map(|point| at_scale(*point, scale))
        .collect::<Result<Vec<i128>, _>>()?;
    let (mut peak, mut peak_at) = (values[0], 0_usize);
    let (mut worst, mut worst_peak, mut worst_peak_at, mut worst_at) = (0_i128, values[0], 0, 0);
    for (index, value) in values.iter().copied().enumerate() {
        if value > peak {
            peak = value;
            peak_at = index;
        }
        let fall = peak
            .checked_sub(value)
            .ok_or(PerformanceError::Overflow("drawdown"))?;
        if fall > worst {
            worst = fall;
            worst_peak = peak;
            worst_peak_at = peak_at;
            worst_at = index;
        }
    }
    let max_drawdown_bp = if worst_peak > 0 {
        // A fall is a loss: floor the negated ratio, then report its magnitude,
        // so a fractional basis point rounds to the larger fall.
        Some(-ratio_bp(-worst, worst_peak, "drawdown_bp")?)
    } else {
        None
    };
    Ok(Some(Drawdown {
        points: u64::try_from(values.len()).map_err(|_| PerformanceError::Overflow("points"))?,
        max_drawdown: Amount { raw: worst, scale },
        max_drawdown_bp,
        peak_index: worst_peak_at,
        trough_index: worst_at,
    }))
}
