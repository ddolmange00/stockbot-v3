//! The ideal arm — the optimistic bound (`IMP-80` §9 `IDEAL`).
//!
//! No latency, no impact, no queue, no size limit: the whole order fills at the
//! first instant the tape shows a price it could have filled at. That makes it
//! useful for exactly one thing — bounding how much of a Shadow result is
//! *decision* quality — and useless for promotion, which `STRATEGY.md` §11
//! reads from the realistic and stressed arms.
//!
//! # What this arm still refuses
//!
//! Optimistic is not the same as fictional. `IMP-80` §5 bans calling a
//! quote-less fill exact, so this arm **degrades the precision label** rather
//! than its prices: a tape of prints reports
//! [`TradeOnly`](super::PrecisionTier::TradeOnly) and a tape of bars
//! [`BarOnly`](super::PrecisionTier::BarOnly), with the matching
//! [`Reason`] note, even though the arm is `IDEAL`. And it obeys every
//! structural rule the other arms do: no fill inside a halt or price lock; no
//! continuous fill inside a VI call, whose match it takes at the same stand-in
//! print as the other arms, without impact (module doc of [`super`], "A KRX
//! VI call"); no fill in an auction without an auction price; no fill from a
//! closed session's print (`IMP-80` §6).
//!
//! It reads a quote only when it is usable — the same test the realistic arm
//! applies: without one a MARKET order fills at the point's print
//! ([`Reason::MarketWithoutQuote`]) and a LIMIT order bands off that print
//! ([`Reason::LimitWithoutQuote`]), and the precision drops to the print's
//! tier. Pricing the ideal arm off a quote the realistic arm refused would let
//! the bound sit on the wrong side of the arm it bounds. It has no impact term,
//! so it needs no liquidity hint, and a point the realistic arm cannot price
//! for want of one is still a price here — the bound stays a bound.

use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_position::Side;

use super::market_path::{MarketPath, MarketPoint, PrecisionTier, opposite_touch};
use super::{
    Arm, CancelCause, FillContext, FillIntent, FillKind, FillModel, FillModelError, FillOutcome,
    Reason, Remainder, SessionPhase, SimFill, ViCall, ViStep, WalkEnd, accepts_single_price,
    degrade_precision, note_precision, push_note, resolve_remainder, shares, tick_nearest,
    usable_quote,
};
use crate::order::TimeInForce;

/// The optimistic arm.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct IdealFillModel;

impl IdealFillModel {
    /// Builds the model. It is stateless — there is nothing to configure,
    /// which is part of what makes it a bound rather than a calibration.
    pub const fn new() -> IdealFillModel {
        IdealFillModel
    }
}

impl FillModel for IdealFillModel {
    fn arm(&self) -> Arm {
        Arm::Ideal
    }

    fn evaluate(
        &self,
        intent: &FillIntent,
        path: &MarketPath,
        ctx: &FillContext,
    ) -> Result<FillOutcome, FillModelError> {
        let mut precision = path.precision_tier();
        let mut notes = Vec::new();
        note_precision(&mut notes, precision);

        let market = ctx.fees().market();
        let (deadline, _) = ctx.deadline();
        // The ideal arm pays no latency: the order is effective the instant the
        // strategy released it.
        let effective_at = intent.submitted_at_ns();

        let mut fills: Vec<SimFill> = Vec::new();
        let mut remaining = intent.qty().raw();
        let mut saw_point = false;
        let mut terminal: Option<Remainder> = None;
        let mut call = ViCall::Off;

        for point in path.points() {
            if point.at_ns() < effective_at {
                call.pass(point);
                continue;
            }
            if point.at_ns() > deadline {
                break;
            }
            saw_point = true;

            let price = match call.step(point, &mut notes) {
                ViStep::NotVi => {
                    executable_price(intent, point, market, &mut precision, &mut notes)?
                }
                ViStep::Wait => None,
                ViStep::Uncross(trade) => {
                    let price = trade.price();
                    if accepts_single_price(intent, price) {
                        degrade_precision(
                            &mut precision,
                            &mut notes,
                            trade.origin().precision_tier(),
                        );
                        push_note(&mut notes, Reason::AuctionSizeUnknown);
                        Some(price)
                    } else {
                        None
                    }
                }
            };
            let immediate = matches!(intent.tif(), TimeInForce::Ioc | TimeInForce::Fok);

            if let Some(price) = price {
                let qty = shares(remaining)?;
                let fee = ctx.fees().fill_fee(intent.side(), price, qty)?;
                fills.push(SimFill::new(point.at_ns(), qty, price, fee)?);
                remaining = 0;
            }

            if immediate {
                // `IOC`/`FOK` resolve at the first point at or after the
                // effective instant, executable or not: that is what
                // "immediate" means (`IMP-80` §7). The ideal arm never leaves a
                // partial remainder, so the only two outcomes are full and none.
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

            if remaining == 0 {
                break;
            }
        }

        let end = WalkEnd {
            remaining,
            terminal,
            saw_point,
            carry_exhausted: false,
            effective_at,
        };
        let remainder = resolve_remainder(&end, path, ctx, &mut notes);
        FillOutcome::new(intent.qty(), fills, remainder, precision, Arm::Ideal, notes)
    }
}

/// The one price this arm would fill at, or [`None`] when the point is not
/// executable.
///
/// # Errors
///
/// Arithmetic refusals from the mid and the tick grid. An auction the tape
/// gives no price for is not one: it is [`None`], with
/// [`Reason::AuctionUnobserved`].
fn executable_price(
    intent: &FillIntent,
    point: &MarketPoint,
    market: MarketId,
    precision: &mut PrecisionTier,
    notes: &mut Vec<Reason>,
) -> Result<Option<Price>, FillModelError> {
    let session = point.session();

    if session.is_suspended() {
        push_note(notes, Reason::TradingSuspended);
        return Ok(None);
    }
    if session.is_auction() {
        // Optimistic is not fictional: an auction whose price the tape does not
        // carry is a match nobody observed, and the book is not its stand-in.
        let Some(auction) = point.auction_price() else {
            push_note(notes, Reason::AuctionUnobserved);
            return Ok(None);
        };
        return Ok(auction_fill(intent, auction, notes));
    }
    if matches!(session, SessionPhase::Regular | SessionPhase::AfterMarket)
        && !session.matches(intent.session())
    {
        // A continuous point of the other session (정민님 결정 ⑦).
        push_note(notes, Reason::OtherSessionIgnored);
        return Ok(None);
    }
    if !session.matches(intent.session()) {
        // Pre-open and closed. A closed-session point may well carry the day's
        // closing print; `IMP-80` §6 forbids treating it as a fillable price,
        // and the note says so out loud so a reader does not look for the fill.
        push_note(
            notes,
            match session {
                SessionPhase::PreOpen => Reason::PreOpenNotExecutable,
                _ => Reason::ClosedSessionIgnored,
            },
        );
        return Ok(None);
    }

    // Continuous matching. Neither a quote nor a print gives this arm a size
    // limit.
    match intent.kind() {
        FillKind::Market => {
            // Mid where there is a usable book, the print where there is not.
            // The mid floors before snapping to the nearest tick, so the pair
            // (floor, nearest) is a single documented rule rather than two
            // roundings that could disagree across arms.
            if let Some(quote) = usable_quote(point) {
                let mid = (i128::from(quote.bid().raw()) + i128::from(quote.ask().raw())) / 2;
                let raw = i64::try_from(mid).map_err(|_| FillModelError::Overflow("ideal.mid"))?;
                return Ok(Some(tick_nearest(
                    market,
                    Price::new(raw, quote.ask().scale())?,
                )?));
            }
            push_note(notes, Reason::MarketWithoutQuote);
            let Some(trade) = point.trade() else {
                return Ok(None);
            };
            degrade_precision(precision, notes, trade.origin().precision_tier());
            Ok(Some(trade.price()))
        }
        FillKind::Limit { limit } => {
            // A usable book gives a band; without one a lone print is a band
            // of one point, and a fill off it stands at the print's precision.
            if let Some(quote) = usable_quote(point) {
                return Ok(limit_fill(
                    intent.side(),
                    limit,
                    quote.bid(),
                    quote.ask(),
                    opposite_touch(intent.side(), quote),
                    notes,
                ));
            }
            push_note(notes, Reason::LimitWithoutQuote);
            let Some(trade) = point.trade() else {
                return Ok(None);
            };
            let print = trade.price();
            let fill = limit_fill(intent.side(), limit, print, print, print, notes);
            if fill.is_some() {
                degrade_precision(precision, notes, trade.origin().precision_tier());
            }
            Ok(fill)
        }
    }
}

/// Auction fill: the single auction price, taken in full, if the limit allows.
fn auction_fill(intent: &FillIntent, auction: Price, notes: &mut Vec<Reason>) -> Option<Price> {
    if !accepts_single_price(intent, auction) {
        return None;
    }
    push_note(notes, Reason::AuctionFill);
    push_note(notes, Reason::AuctionSizeUnknown);
    Some(auction)
}

/// Where a limit order fills on a continuous point, under the arm's optimistic
/// reading.
///
/// Three cases, in order:
///
/// 1. **marketable** — the opposite touch is already at the limit or better, so
///    the order crosses and takes that better price;
/// 2. **inside the band** — the limit sits between bid and ask, and this arm
///    assumes the queue came to us: filled at the limit. This is the
///    `low <= limit <= high` reading that `IMP-80` §5 permits for `IDEAL` and
///    forbids everywhere else;
/// 3. **away** — the band never reached the limit: no fill.
fn limit_fill(
    side: Side,
    limit: Price,
    low: Price,
    high: Price,
    opposite: Price,
    notes: &mut Vec<Reason>,
) -> Option<Price> {
    let marketable = match side {
        Side::Buy => opposite.raw() <= limit.raw(),
        Side::Sell => opposite.raw() >= limit.raw(),
    };
    if marketable {
        push_note(notes, Reason::LimitCrossedSpread);
        return Some(opposite);
    }
    if low.raw() <= limit.raw() && limit.raw() <= high.raw() {
        return Some(limit);
    }
    push_note(notes, Reason::PriceMovedAway);
    None
}
