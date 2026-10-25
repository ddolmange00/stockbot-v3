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
//! # What the tape may be missing
//!
//! A *usable* quote is one whose quality is `HEALTHY`. The walk never refuses
//! for want of a datum: it prices what the tape supports and leaves the rest of
//! the order live.
//!
//! * **MARKET without a usable quote.** A market order does not wait for a
//!   book; it trades against whatever trades. It takes the point's **print** in
//!   place of the touch: the same impact term on the print price, the same
//!   rounding against the order, the print's size in place of displayed size,
//!   the same carry. A point that printed nothing gives it nothing, and the
//!   outcome's precision drops to the print's tier
//!   ([`Reason::MarketWithoutQuote`]).
//! * **MARKET without the impact hints.** Every MARKET price carries the impact
//!   term, and a missing volume or volatility is not a zero: the point fills
//!   nothing and the order stays live for the next point that has them
//!   ([`Reason::LiquidityHintMissing`]).
//! * **LIMIT without a usable quote.** Nothing says the limit could have
//!   crossed, so it rests, and the point shows nothing about the queue at its
//!   price ([`Reason::LimitWithoutQuote`]). Until a usable quote shows that
//!   price at the best, only a print through the limit fills it.
//! * **An auction without its price.** An auction matches at one price; without
//!   it nothing about the match was observed, and `IMP-80` §6 forbids reading
//!   it off the regular book. The point fills nothing and the order stays live
//!   ([`Reason::AuctionUnobserved`]).
//!
//! * **A VI call's price.** A KRX VI call ends in one match whose price the
//!   tape does not carry; the first print at or after the call began stands
//!   in for it (`ViCall`, [`Reason::ViUncrossApproximated`], `[U]`). Nothing
//!   fills continuously inside the call; at the stand-in a LIMIT the print
//!   satisfies fills at the print, a MARKET at the print plus impact, each for
//!   its whole remainder (`uncross_step`).
//!
//! A tape that never supplies what a fill needs leaves the order open, or
//! cancelled at its deadline — an honest non-fill, never an invented price. A
//! protective market sell that preflight passed without a usable quote, and a
//! limit replayed off bars alone, end as fills or open orders, never as
//! refusals.
//!
//! # Resting limits — [`REALISTIC_FILL_RULE_ID`]
//!
//! `touch = fill` is banned (`IMP-80` §5), and a hypothetical limit fill is a
//! poor proxy for a real one (Lo–MacKinlay–Zhang). The rule is KRX price-time
//! priority (가격·시간 우선, 업무규정 제22조②) read off an L1 tape, with the
//! queue kept the way hftbacktest's risk-averse queue model keeps it:
//!
//! 1. **Join.** The first continuous point the order meets fixes where it
//!    stands: the displayed size on its own side when the limit equals that
//!    side's best price, `0` when the limit improves on it, *unobservable* when
//!    it sits deeper or the point has no usable quote — an L1 tape never shows
//!    the size there. A print on the join point itself is not counted
//!    ([`Reason::PrintAtArrivalIgnored`]): the tape cannot say whether it came
//!    before the order arrived, so the tie goes against the order. The same
//!    reading makes a non-marketable IOC or FOK fill nothing, as it must.
//! 2. **Through.** A later print through the limit — below a buy, above a sell
//!    — means the order's price level was emptied first: the order fills at
//!    its limit up to that print's size, and nothing is queued ahead of it any
//!    more ([`Reason::LimitTradedThrough`]). This is the through-print reading
//!    of LEAN, hftbacktest and Moallemi–Yuan. A fill that rests on a bar
//!    close, or on a print at a point with no usable quote, drops the
//!    outcome's precision to that print's tier.
//! 3. **At the limit.** A later tick print at the limit goes to the queue ahead
//!    first, and the order takes only the excess
//!    ([`Reason::QueueAheadConsumed`]).
//! 4. **Unobservable.** A print at the limit fills nothing while the queue has
//!    never been shown ([`Reason::QueueUnobservable`]), and a bar summary at
//!    the limit fills nothing at all ([`Reason::BarPrintAtLimit`]): an
//!    interval cannot be ordered against a queue.
//! 5. **Update.** After the point's print, its usable quote is read at the
//!    limit's price. Showing that price as the best caps the queue at the size
//!    shown; showing a best worse than the limit caps it at `0`, because nobody
//!    else rests at the limit; a queue never shown until now is set to the
//!    size first shown — all of it assumed ahead, the conservative end. A size
//!    that grows never lengthens the queue: whoever arrived after the order
//!    stands behind it. The print goes first because a quote taken after it
//!    already reflects it, and reading the quote first would let one print
//!    shorten the queue twice.
//!
//! A resting fill is always at the order's own limit: a passive order does not
//! receive a print's price improvement.
//!
//! # Constants, and what backs them
//!
//! | constant | value | basis |
//! |---|---|---|
//! | [`TAKER_IMPACT_PPM`] | 100 ppm (1.0 bp) | `stock_data::quant::slippage::DEFAULT_TAKER_IMPACT_BPS` = 1.0 |
//! | [`BOUCHAUD_Y_PPM`] | 500,000 (0.5) | `stock_data::quant::slippage::DEFAULT_BOUCHAUD_Y` = 0.5 |
//! | [`MAX_CARRY_POINTS`] | 5 | **declared prior, `[U]`** — a modelling budget, not a venue rule |
//!
//! The first two are read off the existing size-aware slippage model rather
//! than invented here, so the two models cannot drift. The third is a prior in
//! the sense of `STRATEGY.md` §15: stated, not measured. The resting-limit rule
//! has no tuned number, but its assumptions — the queue read at the join point,
//! advanced by prints and capped by the size shown, the arrival tie against the
//! order, a point's print taken before its quote, no aggressor side on a print
//! — are not measured either. `IMP-80` §8 is where live-dry observation checks
//! them; until then no result that depends on them may be called calibrated.

use stock_domain::market::MarketId;
use stock_domain::numeric::{Price, Qty};
use stock_position::Side;

use super::market_path::{
    MarketPath, MarketPoint, PrecisionTier, QuoteSnapshot, Trade, TradeOrigin, opposite_size,
    opposite_touch, own_size, own_touch,
};
use super::{
    Arm, CancelCause, FillContext, FillIntent, FillKind, FillModel, FillModelError, FillOutcome,
    PPM, Ppm, Reason, Remainder, SessionPhase, SimFill, ViCall, ViStep, WalkEnd,
    accepts_single_price, ceil_div_i128, degrade_precision, note_precision, push_note,
    resolve_remainder, scale_ppm_ceil, shares, tick_against, usable_quote,
};
use crate::order::TimeInForce;

/// Identity of the rule this arm — and the stressed arm, which runs the same
/// walk — prices a fill by: the resting-limit queue rule and the missing-datum
/// rules documented on this module, on top of the touch, impact, rounding and
/// carry rules.
///
/// Two Shadow results are comparable only when they were priced under the same
/// id; a result stamped with any other id was priced by a different rule.
///
/// # Where it is stamped
///
/// It is the `fill_model_version` of all three arms of a triple (the ideal arm
/// has no tunable rule of its own), and every stamp below is made by the
/// caller that composes the run — nothing in this module writes it:
///
/// 1. `ModelVersions::new(REALISTIC_FILL_RULE_ID, cost_model_version)`
///    (`crate::shadow`) → `ShadowTradeResult::fill_model_version`;
/// 2. `stock-host`'s `ShadowVenue` carries those versions into the venue's three-arm
///    result (`ArmResults`, the process's own since execution generation 10 keeps none);
/// 3. `stock-runtime`, which cannot depend on this crate, receives the same
///    string as the replay hash and capsule `fill_model_version`, the trial
///    `execution_model_version` and the promotion evidence
///    `fill_model_calibration.execution_model_version`.
pub const REALISTIC_FILL_RULE_ID: &str = "realistic_fill.v3";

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

/// How many market points a MARKET remainder may be carried across.
///
/// A modelling budget, not a venue rule: past this the tape is being asked to
/// describe depth it never showed, so the remainder is reported as
/// [`CancelCause::CarryExhausted`] instead of being filled anyway. A point
/// counts once it fills, whether the fill came off the touch or off a print.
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
    /// Divisor of every size the order may take — displayed size, a print a
    /// quote-less MARKET order takes, a resting limit's take from a print;
    /// `PPM` is "as shown".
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

/// Where a limit order stands at its own price, once it has met the book.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Queue {
    /// At most this many shares are ahead of the order.
    Ahead(i64),
    /// No point has shown the limit's price at the best yet: an L1 tape has
    /// no size for it.
    Unobservable,
}

impl Queue {
    /// Where an order first stands, given what its first point showed at the
    /// limit's price.
    fn seen(shown: Option<i64>) -> Queue {
        shown.map_or(Queue::Unobservable, Queue::Ahead)
    }

    /// The risk-averse update: a size shown at the limit's price caps the queue
    /// and never lengthens it, and a queue never shown takes the first size
    /// shown, all of it ahead.
    fn update(self, shown: Option<i64>) -> Queue {
        match (self, shown) {
            (Queue::Ahead(ahead), Some(size)) => Queue::Ahead(ahead.min(size)),
            (Queue::Unobservable, Some(size)) => Queue::Ahead(size),
            (queue, None) => queue,
        }
    }
}

/// What a usable quote shows at a limit's own price: the displayed size there
/// when the limit is the best on its side, `0` when the limit is better than
/// that best (nobody else rests at it), and [`None`] when it sits deeper, where
/// an L1 book shows nothing.
fn shown_at(side: Side, limit: Price, quote: QuoteSnapshot) -> Option<i64> {
    let best = own_touch(side, quote).raw();
    let better = match side {
        Side::Buy => limit.raw() > best,
        Side::Sell => limit.raw() < best,
    };
    if limit.raw() == best {
        Some(own_size(side, quote).raw())
    } else if better {
        Some(0)
    } else {
        None
    }
}

/// What the walk carries from one point to the next, besides the quantity.
struct Walk {
    /// Notes, in the order they were reached.
    notes: Vec<Reason>,
    /// Precision of the evidence the outcome rests on so far.
    precision: PrecisionTier,
    /// A limit order's place at its price; [`None`] until it meets the book.
    queue: Option<Queue>,
    /// Where the order stands against a VI call.
    vi: ViCall,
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
    let mut walk = Walk {
        notes: Vec::new(),
        precision,
        queue: None,
        vi: ViCall::Off,
    };
    note_precision(&mut walk.notes, precision);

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
            walk.vi.pass(point);
            continue;
        }
        if point.at_ns() > deadline {
            break;
        }
        saw_point = true;

        if let (Some(before), Some(quote)) = (submit_touch, point.quote())
            && before != opposite_touch(intent.side(), quote)
        {
            push_note(&mut walk.notes, Reason::LatencyMove);
        }

        let step = step_at(intent, point, market, knobs, remaining, &mut walk)?;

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
    let remainder = resolve_remainder(&end, path, ctx, &mut walk.notes);
    FillOutcome::new(
        intent.qty(),
        fills,
        remainder,
        walk.precision,
        arm,
        walk.notes,
    )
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
    walk: &mut Walk,
) -> Result<Option<Step>, FillModelError> {
    let session = point.session();

    match walk.vi.step(point, &mut walk.notes) {
        ViStep::NotVi => {}
        ViStep::Wait => return Ok(None),
        ViStep::Uncross(trade) => {
            return uncross_step(intent, point, trade, market, remaining, walk);
        }
    }
    if session.is_suspended() {
        push_note(&mut walk.notes, Reason::TradingSuspended);
        return Ok(None);
    }
    if session.is_auction() {
        // No price, no observed match: `IMP-80` §6 forbids the regular book as
        // a stand-in, so the point fills nothing and the order stays live.
        let Some(auction) = point.auction_price() else {
            push_note(&mut walk.notes, Reason::AuctionUnobserved);
            return Ok(None);
        };
        if !accepts_single_price(intent, auction) {
            return Ok(None);
        }
        // An auction prints one price and no depth. Filling the remainder is an
        // assumption, and both notes say which one.
        push_note(&mut walk.notes, Reason::AuctionFill);
        push_note(&mut walk.notes, Reason::AuctionSizeUnknown);
        return Ok(Some(Step {
            price: auction,
            available: remaining,
        }));
    }
    if matches!(session, SessionPhase::Regular | SessionPhase::AfterMarket)
        && !session.matches(intent.session())
    {
        // A continuous point of the other session (정민님 결정 ⑦).
        push_note(&mut walk.notes, Reason::OtherSessionIgnored);
        return Ok(None);
    }
    if !session.matches(intent.session()) {
        push_note(
            &mut walk.notes,
            match session {
                SessionPhase::PreOpen => Reason::PreOpenNotExecutable,
                _ => Reason::ClosedSessionIgnored,
            },
        );
        return Ok(None);
    }

    match intent.kind() {
        FillKind::Market => market_step(intent.side(), point, market, knobs, remaining, walk),
        FillKind::Limit { limit } => limit_step(intent.side(), limit, point, market, knobs, walk),
    }
}

/// What a MARKET order prices off at one point.
enum Reference {
    /// The usable book: the opposite touch and its displayed size.
    Book(QuoteSnapshot),
    /// The point's print, where the book is missing or not usable.
    Print(Trade),
}

/// A MARKET order at a continuous point: the opposite touch and its displayed
/// size where the point has a usable quote, the print and its size where it
/// does not, nothing where it has neither. The impact term and the rounding
/// against the order are the same either way, so a point without the impact
/// hints prices nothing.
fn market_step(
    side: Side,
    point: &MarketPoint,
    market: MarketId,
    knobs: Knobs,
    remaining: i64,
    walk: &mut Walk,
) -> Result<Option<Step>, FillModelError> {
    let reference = match usable_quote(point) {
        Some(quote) => Reference::Book(quote),
        None => {
            push_note(&mut walk.notes, Reason::MarketWithoutQuote);
            let Some(trade) = point.trade() else {
                return Ok(None);
            };
            Reference::Print(trade)
        }
    };
    // A missing datum is not a zero: this point cannot be priced, and the
    // order stays live for the next one.
    let (Some(volume), Some(volatility)) = (point.volume_hint(), point.volatility_hint()) else {
        push_note(&mut walk.notes, Reason::LiquidityHintMissing);
        return Ok(None);
    };

    let (reference, size) = match reference {
        Reference::Book(quote) => (
            widen(
                side,
                opposite_touch(side, quote),
                quote.spread()?,
                knobs,
                &mut walk.notes,
            )?,
            opposite_size(side, quote).raw(),
        ),
        Reference::Print(trade) => {
            degrade_precision(
                &mut walk.precision,
                &mut walk.notes,
                trade.origin().precision_tier(),
            );
            (trade.price(), trade.size().raw())
        }
    };
    let available = reduce(size, knobs, &mut walk.notes)?;
    let price = impacted(
        side,
        reference,
        remaining,
        (volume, volatility),
        market,
        &mut walk.notes,
    )?;
    Ok(Some(Step { price, available }))
}

/// `reference` moved against the order by the square-root impact of `qty`
/// shares, then snapped onto the grid against the order.
fn impacted(
    side: Side,
    reference: Price,
    qty: i64,
    (volume, volatility): (Qty, Ppm),
    market: MarketId,
    notes: &mut Vec<Reason>,
) -> Result<Price, FillModelError> {
    let impact = impact_ppm(shares(qty)?, volume, volatility)?;
    let delta = ceil_div_i128(
        i128::from(reference.raw())
            .checked_mul(i128::from(impact.get()))
            .ok_or(FillModelError::Overflow("impact.delta"))?,
        i128::from(PPM),
    )?;
    let delta = i64::try_from(delta).map_err(|_| FillModelError::Overflow("impact.delta"))?;
    if delta > 0 {
        push_note(notes, Reason::MarketImpactApplied);
    }
    let raw = against(side, reference.raw(), delta)?;
    tick_against(market, side, Price::new(raw, reference.scale())?)
}

/// The match of a VI call the order was live through, at `trade` — the first
/// print at or after the call began, standing in for the call's single price
/// (`ViCall`, [`Reason::ViUncrossApproximated`], `[U]`).
///
/// A LIMIT the print satisfies fills at the print; a MARKET fills at the
/// print moved against it by the square-root impact of the remainder, the
/// rule a quote-less MARKET order is priced by — and, as there, a point
/// without the impact hints prices nothing ([`Reason::LiquidityHintMissing`]),
/// so the order goes on to the continuous book. Either way the whole
/// remainder fills ([`Reason::AuctionSizeUnknown`]): a single-price match
/// states no depth. The fill rests on the print's precision.
fn uncross_step(
    intent: &FillIntent,
    point: &MarketPoint,
    trade: Trade,
    market: MarketId,
    remaining: i64,
    walk: &mut Walk,
) -> Result<Option<Step>, FillModelError> {
    let print = trade.price();
    if !accepts_single_price(intent, print) {
        return Ok(None);
    }
    let price = match intent.kind() {
        FillKind::Limit { .. } => print,
        FillKind::Market => {
            let (Some(volume), Some(volatility)) = (point.volume_hint(), point.volatility_hint())
            else {
                push_note(&mut walk.notes, Reason::LiquidityHintMissing);
                return Ok(None);
            };
            impacted(
                intent.side(),
                print,
                remaining,
                (volume, volatility),
                market,
                &mut walk.notes,
            )?
        }
    };
    degrade_precision(
        &mut walk.precision,
        &mut walk.notes,
        trade.origin().precision_tier(),
    );
    push_note(&mut walk.notes, Reason::AuctionSizeUnknown);
    Ok(Some(Step {
        price,
        available: remaining,
    }))
}

/// A LIMIT order at a continuous point.
///
/// With a usable quote it crosses when the (widened) touch is at or inside the
/// limit. Without one nothing says it could have crossed, so it rests
/// ([`Reason::LimitWithoutQuote`]). Either way the point is then read for the
/// queue at the limit — after its print, step 5 of [`REALISTIC_FILL_RULE_ID`].
fn limit_step(
    side: Side,
    limit: Price,
    point: &MarketPoint,
    market: MarketId,
    knobs: Knobs,
    walk: &mut Walk,
) -> Result<Option<Step>, FillModelError> {
    let quote = usable_quote(point);
    let step = match quote {
        Some(quote) => {
            let widened = widen(
                side,
                opposite_touch(side, quote),
                quote.spread()?,
                knobs,
                &mut walk.notes,
            )?;
            let displayed = reduce(opposite_size(side, quote).raw(), knobs, &mut walk.notes)?;
            let crossing = tick_against(market, side, widened)?;
            let marketable = match side {
                Side::Buy => crossing.raw() <= limit.raw(),
                Side::Sell => crossing.raw() >= limit.raw(),
            };
            if marketable {
                // Crossing the spread takes the displayed price and no more
                // than the displayed size, so no impact term is added on top:
                // the size cap already stops the order walking the book.
                push_note(&mut walk.notes, Reason::LimitCrossedSpread);
                Some(Step {
                    price: crossing,
                    available: displayed,
                })
            } else {
                rest(side, limit, point, true, knobs, walk)?
            }
        }
        None => {
            push_note(&mut walk.notes, Reason::LimitWithoutQuote);
            rest(side, limit, point, false, knobs, walk)?
        }
    };

    let shown = quote.and_then(|quote| shown_at(side, limit, quote));
    walk.queue = Some(match walk.queue {
        None => Queue::seen(shown),
        Some(queue) => queue.update(shown),
    });
    Ok(step)
}

/// A limit that did not cross, at one continuous point — steps 1 to 4 of
/// [`REALISTIC_FILL_RULE_ID`] in the module docs. `quoted` says whether the
/// point had a usable quote: a fill at a point without one rests on its print
/// alone.
fn rest(
    side: Side,
    limit: Price,
    point: &MarketPoint,
    quoted: bool,
    knobs: Knobs,
    walk: &mut Walk,
) -> Result<Option<Step>, FillModelError> {
    let print = point.trade().filter(|trade| match side {
        Side::Buy => trade.price().raw() <= limit.raw(),
        Side::Sell => trade.price().raw() >= limit.raw(),
    });

    let Some(queue) = walk.queue else {
        // Step 1: the first point the order meets is a tie the order loses.
        push_note(
            &mut walk.notes,
            if print.is_some() {
                Reason::PrintAtArrivalIgnored
            } else {
                Reason::PriceMovedAway
            },
        );
        return Ok(None);
    };
    let Some(trade) = print else {
        push_note(&mut walk.notes, Reason::PriceMovedAway);
        return Ok(None);
    };

    let size = trade.size().raw();
    let reached = if trade.price().raw() != limit.raw() {
        // Step 2.
        push_note(&mut walk.notes, Reason::LimitTradedThrough);
        walk.queue = Some(Queue::Ahead(0));
        size
    } else if trade.origin() == TradeOrigin::BarClose {
        // Step 4, a bar summary: the queue is left as it was.
        push_note(&mut walk.notes, Reason::BarPrintAtLimit);
        0
    } else {
        match queue {
            // Step 3.
            Queue::Ahead(ahead) => {
                push_note(&mut walk.notes, Reason::QueueAheadConsumed);
                let consumed = ahead.min(size);
                walk.queue = Some(Queue::Ahead(ahead - consumed));
                size - consumed
            }
            // Step 4, a queue no point has shown yet.
            Queue::Unobservable => {
                push_note(&mut walk.notes, Reason::QueueUnobservable);
                0
            }
        }
    };
    if reached == 0 {
        return Ok(None);
    }

    // A bar close is a trade somewhere inside an interval, and a print at a
    // point with no usable quote is all the evidence there is: the fill stands
    // on that tier.
    let evidence = match (quoted, trade.origin()) {
        (_, TradeOrigin::BarClose) => PrecisionTier::BarOnly,
        (true, TradeOrigin::Tick) => PrecisionTier::Quote,
        (false, TradeOrigin::Tick) => PrecisionTier::TradeOnly,
    };
    degrade_precision(&mut walk.precision, &mut walk.notes, evidence);

    let available = reduce(reached, knobs, &mut walk.notes)?;
    if available > 0 && knobs.adverse {
        push_note(&mut walk.notes, Reason::AdverseSelectionAssumed);
    }
    Ok(Some(Step {
        price: limit,
        available,
    }))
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

/// Divides a size the order may take by `liquidity_div_ppm`, rounding **down**.
fn reduce(size: i64, knobs: Knobs, notes: &mut Vec<Reason>) -> Result<i64, FillModelError> {
    if knobs.liquidity_div_ppm <= PPM {
        return Ok(size);
    }
    push_note(notes, Reason::LiquidityReduced);
    let reduced = i128::from(size)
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
