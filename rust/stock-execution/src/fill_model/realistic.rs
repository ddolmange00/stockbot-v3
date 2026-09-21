//! The realistic arm — and the book walk the stressed arm reuses
//! (`IMP-80` §4, §5, §7).
//!
//! This is the arm `STRATEGY.md` §11 makes a promotion headline, so every
//! number it produces has to come from something the tape showed:
//!
//! * **latency** — the order becomes effective at
//!   `submitted_at + decision_latency + submit_latency`, and the model then
//!   reads the *first point at or after that instant*. The price move during
//!   the latency window is therefore not an extra additive term; it is the
//!   difference between the quote at submission and the quote the order
//!   actually met, and it enters by construction. [`Reason::LatencyMove`]
//!   records when the two differ;
//! * **spread** — a buy pays the offer, a sell hits the bid. On a two-sided
//!   book the opposite touch *is* `mid ± spread/2` exactly, with no division
//!   and no invented mid;
//! * **impact** — [`impact_ppm`], a size-aware term in integer ppm;
//! * **rounding** — the result is snapped to the exchange tick grid **against**
//!   the order (buy up, sell down), so rounding never flatters a fill;
//! * **size** — only the displayed opposite size fills at a point. The rest
//!   carries to the next point, up to [`MAX_CARRY_POINTS`];
//! * **fees** — per fill, from `stock_data::cost` (`STRATEGY.md` §10).
//!
//! A resting limit is the case `IMP-80` §5 singles out: `touch = fill` is
//! banned. Here a resting limit fills **only when a print occurs at or through
//! its price**, and then takes only [`QUEUE_SHARE_PPM`] of that print, because
//! the displayed size at our own price is the queue *ahead* of us, not ours.
//!
//! # Constants, and what backs them
//!
//! | constant | value | basis |
//! |---|---|---|
//! | [`TAKER_IMPACT_PPM`] | 100 ppm (1.0 bp) | `stock_data::quant::slippage::DEFAULT_TAKER_IMPACT_BPS` = 1.0 |
//! | [`BOUCHAUD_Y_PPM`] | 500,000 (0.5) | `stock_data::quant::slippage::DEFAULT_BOUCHAUD_Y` = 0.5 |
//! | [`QUEUE_SHARE_PPM`] | 250,000 (25%) | **declared prior, `[U]`** — no KR queue-position measurement exists yet |
//! | [`MAX_CARRY_POINTS`] | 5 | **declared prior, `[U]`** — a modelling budget, not a venue rule |
//!
//! The first two are read off the existing size-aware slippage model rather
//! than invented here, so the two models cannot drift. The last two are priors
//! in the sense of `STRATEGY.md` §15: they are stated, not measured, and
//! `IMP-80` §8 is where live-dry observation replaces them. Until then no
//! result that depends on them may be called calibrated.

use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, Qty};
use stock_position::Side;

use super::market_path::{MarketPath, MarketPoint, opposite_size, opposite_touch};
use super::{
    Arm, CancelCause, FillContext, FillIntent, FillKind, FillModel, FillModelError, FillOutcome,
    PPM, Ppm, Reason, Remainder, SessionPhase, SimFill, WalkEnd, ceil_div_i128, note_precision,
    push_note, resolve_remainder, scale_ppm_ceil, shares, tick_against,
};
use crate::order::TimeInForce;

/// Almgren-Chriss temporary taker impact, in ppm of price.
///
/// 100 ppm is 1.0 basis point — the value
/// `stock_data::quant::slippage::DEFAULT_TAKER_IMPACT_BPS` already carries.
pub const TAKER_IMPACT_PPM: i64 = 100;

/// Bouchaud square-root-law coefficient `Y`, in ppm (500,000 = 0.5).
///
/// The same coefficient as
/// `stock_data::quant::slippage::DEFAULT_BOUCHAUD_Y`, restated as an integer so
/// no price ever passes through an `f64` (`IMP-CODE-RULES.md` §3).
pub const BOUCHAUD_Y_PPM: i64 = 500_000;

/// Share of a print a resting limit at that price is assumed to receive
/// (250,000 ppm = 25%).
///
/// A **declared prior**, not a measurement. `IMP-80` §8 replaces it with an
/// observed partial-fill ratio; until then a limit-heavy Shadow result carries
/// this assumption and says so through [`Reason::QueueShareApplied`].
pub const QUEUE_SHARE_PPM: i64 = 250_000;

/// How many market points a MARKET remainder may be carried across.
///
/// A modelling budget, not a venue rule: past this the tape is being asked to
/// describe depth it never showed, so the remainder is reported as
/// [`CancelCause::CarryExhausted`] instead of being filled anyway.
pub const MAX_CARRY_POINTS: usize = 5;

/// Size-aware impact, in ppm of the reference price.
///
/// ```text
/// participation_ppm = ceil(qty * 1e6 / volume)
/// sqrt_ppm          = isqrt(participation_ppm * 1e6)          // = sqrt(participation) * 1e6
/// impact_ppm        = TAKER_IMPACT_PPM
///                   + ceil(BOUCHAUD_Y_PPM * volatility_ppm * sqrt_ppm / 1e12)
/// ```
///
/// The second term is the Bouchaud square-root law `Y · σ · sqrt(Q/V)`: double
/// the size and impact grows by `sqrt(2)`, not by 2. Every division rounds
/// **up**, so the modelled cost is never understated by a truncation.
///
/// All-integer on purpose. `stock_data::quant::slippage` computes the same law
/// in `f64` because it returns a basis-point *statistic*; this one returns a
/// number that becomes a price, and `IMP-CODE-RULES.md` §3 draws the line
/// there.
///
/// # Errors
///
/// [`FillModelError::InvalidField`] for a non-positive quantity or volume,
/// [`FillModelError::Overflow`] when the product leaves `i128`.
pub fn impact_ppm(qty: Qty, volume: Qty, volatility: Ppm) -> Result<Ppm, FillModelError> {
    if qty.raw() <= 0 {
        return Err(FillModelError::invalid_field(
            "impact.qty",
            "must be greater than zero".to_string(),
        ));
    }
    if volume.raw() <= 0 {
        return Err(FillModelError::invalid_field(
            "impact.volume",
            "must be greater than zero".to_string(),
        ));
    }
    let participation_ppm = ceil_div_i128(
        i128::from(qty.raw())
            .checked_mul(i128::from(PPM))
            .ok_or(FillModelError::Overflow("impact.participation"))?,
        i128::from(volume.raw()),
    )?;
    let sqrt_ppm = participation_ppm
        .checked_mul(i128::from(PPM))
        .ok_or(FillModelError::Overflow("impact.sqrt"))?
        .isqrt();
    let bouchaud = ceil_div_i128(
        i128::from(BOUCHAUD_Y_PPM)
            .checked_mul(i128::from(volatility.get()))
            .and_then(|term| term.checked_mul(sqrt_ppm))
            .ok_or(FillModelError::Overflow("impact.bouchaud"))?,
        i128::from(PPM)
            .checked_mul(i128::from(PPM))
            .ok_or(FillModelError::Overflow("impact.bouchaud"))?,
    )?;
    let total = bouchaud
        .checked_add(i128::from(TAKER_IMPACT_PPM))
        .ok_or(FillModelError::Overflow("impact.total"))?;
    Ppm::new(i64::try_from(total).map_err(|_| FillModelError::Overflow("impact.total"))?)
}

/// The realistic arm.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RealisticFillModel;

impl RealisticFillModel {
    /// Builds the model. Its constants are module-level and documented above;
    /// there is nothing per-instance to set, so two realistic arms can never
    /// disagree.
    pub const fn new() -> RealisticFillModel {
        RealisticFillModel
    }
}

impl FillModel for RealisticFillModel {
    fn arm(&self) -> Arm {
        Arm::Realistic
    }

    fn evaluate(
        &self,
        intent: &FillIntent,
        path: &MarketPath,
        ctx: &FillContext,
    ) -> Result<FillOutcome, FillModelError> {
        evaluate_book(intent, path, ctx, Knobs::neutral(), Arm::Realistic)
    }
}

/// The three multipliers that turn the realistic walk into the stressed one.
///
/// [`Knobs::neutral`] is the identity, so `RealisticFillModel` and
/// `StressedFillModel` run the *same* code with different numbers — the two
/// arms cannot drift apart in behaviour, only in severity.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Knobs {
    /// Quoted spread multiplier; `PPM` is "as quoted".
    pub spread_mult_ppm: i64,
    /// Displayed-size divisor; `PPM` is "as displayed".
    pub liquidity_div_ppm: i64,
    /// Latency multiplier; `PPM` is "as measured".
    pub latency_mult_ppm: i64,
    /// Whether a resting-limit fill carries the adverse-selection note.
    pub adverse: bool,
}

impl Knobs {
    /// No stress at all.
    pub(crate) const fn neutral() -> Knobs {
        Knobs {
            spread_mult_ppm: PPM,
            liquidity_div_ppm: PPM,
            latency_mult_ppm: PPM,
            adverse: false,
        }
    }
}

/// One point's verdict: a price and how much of it is ours.
struct Step {
    price: Price,
    available: i64,
}

/// The book walk shared by the realistic and stressed arms.
pub(crate) fn evaluate_book(
    intent: &FillIntent,
    path: &MarketPath,
    ctx: &FillContext,
    knobs: Knobs,
    arm: Arm,
) -> Result<FillOutcome, FillModelError> {
    let precision = path.precision_tier();
    let mut notes = Vec::new();
    note_precision(&mut notes, precision);

    let market = ctx.fees().market();
    let (deadline, _) = ctx.deadline();
    let latency = scale_ppm_ceil(ctx.total_latency_ns()?, knobs.latency_mult_ppm)?;
    let effective_at = intent
        .submitted_at_ns()
        .checked_add(latency)
        .ok_or(FillModelError::Overflow("effective_at"))?;

    let mut fills: Vec<SimFill> = Vec::new();
    let mut remaining = intent.qty().raw();
    let mut saw_point = false;
    let mut carry_exhausted = false;
    let mut terminal: Option<Remainder> = None;
    let mut points_used = 0usize;
    let mut submit_touch: Option<Price> = None;

    for point in path.points() {
        if point.at_ns() < effective_at {
            // Last quote the order could have seen before it became effective.
            if let Some(quote) = point.quote() {
                submit_touch = Some(opposite_touch(intent.side(), quote));
            }
            continue;
        }
        if point.at_ns() > deadline {
            break;
        }
        saw_point = true;

        if let (Some(before), Some(quote)) = (submit_touch, point.quote())
            && before != opposite_touch(intent.side(), quote)
        {
            push_note(&mut notes, Reason::LatencyMove);
        }

        let step = step_at(intent, point, market, knobs, remaining, arm, &mut notes)?;

        if matches!(intent.tif(), TimeInForce::Ioc | TimeInForce::Fok) {
            // `IMP-80` §7: both resolve at the first point at or after the
            // effective instant, whether or not that point is executable.
            let take = step
                .as_ref()
                .map_or(0, |step| step.available.min(remaining));
            if intent.tif() == TimeInForce::Fok && take < remaining {
                terminal = Some(Remainder::Cancelled(CancelCause::Fok));
                break;
            }
            if let (Some(step), true) = (step, take > 0) {
                fills.push(fill_at(intent, ctx, point.at_ns(), take, step.price)?);
                remaining -= take;
            }
            terminal = Some(if remaining == 0 {
                Remainder::Filled
            } else {
                Remainder::Cancelled(match intent.tif() {
                    TimeInForce::Fok => CancelCause::Fok,
                    _ => CancelCause::Ioc,
                })
            });
            break;
        }

        let Some(step) = step else { continue };
        let take = step.available.min(remaining);
        if take <= 0 {
            continue;
        }
        fills.push(fill_at(intent, ctx, point.at_ns(), take, step.price)?);
        remaining -= take;
        points_used += 1;

        if remaining == 0 {
            break;
        }
        if intent.kind() == FillKind::Market && points_used >= MAX_CARRY_POINTS {
            carry_exhausted = true;
            break;
        }
    }

    let end = WalkEnd {
        remaining,
        terminal,
        saw_point,
        carry_exhausted,
        effective_at,
    };
    let remainder = resolve_remainder(&end, path, ctx, &mut notes);
    FillOutcome::new(intent.qty(), fills, remainder, precision, arm, notes)
}

/// Builds one [`SimFill`], charging the schedule's per-fill cost.
fn fill_at(
    intent: &FillIntent,
    ctx: &FillContext,
    at_ns: i64,
    qty_raw: i64,
    price: Price,
) -> Result<SimFill, FillModelError> {
    let qty = shares(qty_raw)?;
    let fee = ctx.fees().fill_fee(intent.side(), price, qty)?;
    SimFill::new(at_ns, qty, price, fee)
}

/// What this point offers the order, or [`None`] when it offers nothing.
fn step_at(
    intent: &FillIntent,
    point: &MarketPoint,
    market: MarketId,
    knobs: Knobs,
    remaining: i64,
    arm: Arm,
    notes: &mut Vec<Reason>,
) -> Result<Option<Step>, FillModelError> {
    let session = point.session();

    if session.is_suspended() {
        push_note(notes, Reason::TradingSuspended);
        return Ok(None);
    }
    if session.is_auction() {
        let Some(auction) = point.auction_price() else {
            return Err(FillModelError::NoAuctionData {
                at_ns: point.at_ns(),
            });
        };
        let allowed = match intent.kind() {
            FillKind::Market => true,
            FillKind::Limit { limit } => match intent.side() {
                Side::Buy => auction.raw() <= limit.raw(),
                Side::Sell => auction.raw() >= limit.raw(),
            },
        };
        if !allowed {
            return Ok(None);
        }
        // An auction prints one price and no depth. Filling the remainder is an
        // assumption, and both notes say which one.
        push_note(notes, Reason::AuctionFill);
        push_note(notes, Reason::AuctionSizeUnknown);
        return Ok(Some(Step {
            price: auction,
            available: remaining,
        }));
    }
    if !session.is_continuous() {
        push_note(
            notes,
            match session {
                SessionPhase::PreOpen => Reason::PreOpenNotExecutable,
                _ => Reason::ClosedSessionIgnored,
            },
        );
        return Ok(None);
    }

    // Continuous matching. Displayed size is this arm's entire size model, so a
    // point without a quote is a refusal, not a no-fill (`IMP-80` §5).
    let Some(quote) = point.quote() else {
        return Err(FillModelError::QuoteRequired {
            at_ns: point.at_ns(),
            arm,
        });
    };

    let touch = opposite_touch(intent.side(), quote);
    let widened = widen(intent.side(), touch, quote.spread()?, knobs, notes)?;
    let displayed = reduce(opposite_size(intent.side(), quote).raw(), knobs, notes)?;

    match intent.kind() {
        FillKind::Market => {
            let (Some(volume), Some(volatility)) = (point.volume_hint(), point.volatility_hint())
            else {
                return Err(FillModelError::MissingLiquidityHint {
                    at_ns: point.at_ns(),
                });
            };
            let impact = impact_ppm(shares(remaining)?, volume, volatility)?;
            let delta = ceil_div_i128(
                i128::from(widened.raw())
                    .checked_mul(i128::from(impact.get()))
                    .ok_or(FillModelError::Overflow("impact.delta"))?,
                i128::from(PPM),
            )?;
            let delta =
                i64::try_from(delta).map_err(|_| FillModelError::Overflow("impact.delta"))?;
            if delta > 0 {
                push_note(notes, Reason::MarketImpactApplied);
            }
            let raw = against(intent.side(), widened.raw(), delta)?;
            let price = tick_against(market, intent.side(), Price::new(raw, widened.scale())?)?;
            Ok(Some(Step {
                price,
                available: displayed,
            }))
        }
        FillKind::Limit { limit } => {
            let crossing = tick_against(market, intent.side(), widened)?;
            let marketable = match intent.side() {
                Side::Buy => crossing.raw() <= limit.raw(),
                Side::Sell => crossing.raw() >= limit.raw(),
            };
            if marketable {
                // Crossing the spread takes the displayed price and no more
                // than the displayed size, so no impact term is added on top:
                // the size cap already stops the order walking the book.
                push_note(notes, Reason::LimitCrossedSpread);
                return Ok(Some(Step {
                    price: crossing,
                    available: displayed,
                }));
            }

            // Resting. `touch = fill` is banned (`IMP-80` §5): a print at or
            // through our price is the only evidence that the queue reached us.
            let Some(trade) = point.trade().filter(|trade| match intent.side() {
                Side::Buy => trade.price().raw() <= limit.raw(),
                Side::Sell => trade.price().raw() >= limit.raw(),
            }) else {
                push_note(notes, Reason::PriceMovedAway);
                return Ok(None);
            };
            // Our share of that print, then the stress divisor. `PPM` cancels,
            // so the two ratios are one integer division and round down once.
            let available = i128::from(trade.size().raw())
                .checked_mul(i128::from(QUEUE_SHARE_PPM))
                .ok_or(FillModelError::Overflow("queue.share"))?
                / i128::from(knobs.liquidity_div_ppm);
            push_note(notes, Reason::QueueShareApplied);
            if knobs.adverse {
                push_note(notes, Reason::AdverseSelectionAssumed);
            }
            Ok(Some(Step {
                price: limit,
                available: i64::try_from(available)
                    .map_err(|_| FillModelError::Overflow("queue.share"))?,
            }))
        }
    }
}

/// Moves the opposite touch away from the mid so that the *paid* half-spread is
/// multiplied by `spread_mult_ppm`.
///
/// `paid = spread/2` as quoted, so `paid * k = spread/2 + spread * (k - 1) / 2`:
/// the added term is `ceil(spread * (k - PPM) / (2 * PPM))`, applied to the
/// taken side only. Rounding up keeps the stress from being softened by a
/// truncation.
fn widen(
    side: Side,
    touch: Price,
    spread: Price,
    knobs: Knobs,
    notes: &mut Vec<Reason>,
) -> Result<Price, FillModelError> {
    if knobs.spread_mult_ppm <= PPM {
        return Ok(touch);
    }
    let extra = ceil_div_i128(
        i128::from(spread.raw())
            .checked_mul(i128::from(knobs.spread_mult_ppm - PPM))
            .ok_or(FillModelError::Overflow("spread.widen"))?,
        i128::from(PPM)
            .checked_mul(2)
            .ok_or(FillModelError::Overflow("spread.widen"))?,
    )?;
    let extra = i64::try_from(extra).map_err(|_| FillModelError::Overflow("spread.widen"))?;
    if extra > 0 {
        push_note(notes, Reason::SpreadWidened);
    }
    Ok(Price::new(
        against(side, touch.raw(), extra)?,
        touch.scale(),
    )?)
}

/// Divides displayed size by `liquidity_div_ppm`, rounding **down**.
fn reduce(displayed: i64, knobs: Knobs, notes: &mut Vec<Reason>) -> Result<i64, FillModelError> {
    if knobs.liquidity_div_ppm <= PPM {
        return Ok(displayed);
    }
    push_note(notes, Reason::LiquidityReduced);
    let reduced = i128::from(displayed)
        .checked_mul(i128::from(PPM))
        .ok_or(FillModelError::Overflow("liquidity.reduce"))?
        / i128::from(knobs.liquidity_div_ppm);
    i64::try_from(reduced).map_err(|_| FillModelError::Overflow("liquidity.reduce"))
}

/// `base + delta` for a buy, `base - delta` for a sell: always the direction
/// that costs the order money.
fn against(side: Side, base: i64, delta: i64) -> Result<i64, FillModelError> {
    match side {
        Side::Buy => base.checked_add(delta),
        Side::Sell => base.checked_sub(delta),
    }
    .ok_or(FillModelError::Overflow("price.adjust"))
}
