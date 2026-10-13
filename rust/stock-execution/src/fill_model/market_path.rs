//! The market evidence a fill is allowed to be derived from (`IMP-80` §3–§6).
//!
//! A [`MarketPath`] is a time-ordered tape of what the market *showed*: a quote,
//! a print, an auction price, a session phase. It is the only input a
//! [`FillModel`](super::FillModel) may read, and it carries no clock — the
//! "now" of a simulation is [`MarketPoint::at_ns`], nothing else
//! (`IMP-CODE-RULES.md` §4).
//!
//! # Why the tape carries its own precision
//!
//! `IMP-80` §5 forbids calling a fill "EXACT" when the history behind it never
//! had a quote, and `STRATEGY.md` §11 requires engine precision and evidence
//! precision to be reported separately. [`PrecisionTier`] is that second number:
//! it is **derived** from the tape (see [`MarketPath::precision_tier`]), never
//! asserted by a caller, and it travels on every
//! [`FillOutcome`](super::FillOutcome). An arm may only lower it, when a fill
//! rests on weaker evidence than the tape as a whole: a fill priced or
//! triggered by a point's print because the point had no usable quote rests on
//! the print's tier, and a resting limit filled by a bar close rests on
//! `BAR_ONLY`. There is deliberately no `EXACT` variant to promote a result to.
//!
//! # Why `SessionPhase` is declared here
//!
//! `stock_data::calendar::SessionState` is the calendar's vocabulary and cannot
//! express the three states that matter most to a fill: a trading halt,
//! a KRX 변동성완화장치 (VI) interruption, and a price-limit lock. Those are
//! exchange events, not times of day — the calendar's own docs say `Halted` is
//! unreachable from a calendar. [`SessionPhase`] is therefore the fill model's
//! phase vocabulary, with the three no-fill states named, and `AfterHours`
//! deliberately absent: KR after-hours matching is a different venue with its
//! own book, and folding it into the regular book would invent fills.

use stock_domain::numeric::{Price, Qty};
use stock_domain::quality::Quality;

use super::{FillModelError, Ppm};

code_enum! {
    /// What the venue was doing at a [`MarketPoint`].
    ///
    /// Only [`SessionPhase::Regular`] matches continuously; the two auctions
    /// match at a single price that must arrive as
    /// [`MarketPoint::auction_price`]; a [`SessionPhase::Vi`] call ends in a
    /// single-price match the fill models approximate
    /// ([`SessionPhase::is_vi_call`]); the remaining three never produce a
    /// fill.
    pub enum SessionPhase {
        /// Before the opening auction. Orders may rest; nothing matches.
        PreOpen => "PRE_OPEN",
        /// Single-price opening auction.
        OpeningAuction => "OPENING_AUCTION",
        /// Continuous matching.
        Regular => "REGULAR",
        /// Single-price closing auction. **Not** the daily close print
        /// (`IMP-80` §6): a [`SessionPhase::Closed`] point carrying the
        /// day's closing trade never fills.
        ClosingAuction => "CLOSING_AUCTION",
        /// Outside every session, or not a trading day.
        Closed => "CLOSED",
        /// Trading suspended by the exchange.
        Halt => "HALT",
        /// KRX 변동성완화장치 — a volatility interruption call.
        Vi => "VI",
        /// The instrument is locked at its price limit (상한가/하한가).
        PriceLock => "PRICE_LOCK",
        /// Continuous matching in an extended session — the KRX after-market
        /// (16:00–20:00 KST), the US pre- and after-market — inside the hours
        /// the broker takes orders (정민님 결정 ⑦). Only an order for an
        /// extended session matches here ([`SessionPhase::matches`]); a
        /// regular order never does.
        AfterMarket => "AFTER_MARKET",
    }
}

impl SessionPhase {
    /// Whether the continuous book is matching.
    pub const fn is_continuous(self) -> bool {
        matches!(self, SessionPhase::Regular)
    }

    /// Whether this phase matches at a single auction price.
    pub const fn is_auction(self) -> bool {
        matches!(
            self,
            SessionPhase::OpeningAuction | SessionPhase::ClosingAuction
        )
    }

    /// Whether the exchange has suspended matching (`IMP-80` §6): a halt or a
    /// price-limit lock.
    ///
    /// Distinct from [`SessionPhase::Closed`] and [`SessionPhase::PreOpen`],
    /// which are ordinary times of day: a suspension is an event, and a resting
    /// order survives it. Resumption carries no modelled delay — the order is
    /// executable again at the first [`SessionPhase::Regular`] point after the
    /// suspension, because no datum in the tape supports a longer one.
    ///
    /// A VI is not a suspension: the venue keeps taking orders through it and
    /// ends it with one single-price match ([`SessionPhase::is_vi_call`]).
    pub const fn is_suspended(self) -> bool {
        matches!(self, SessionPhase::Halt | SessionPhase::PriceLock)
    }

    /// Whether an order for `session` matches continuously at a point of this
    /// phase: a regular order in [`SessionPhase::Regular`], an extended-session
    /// order in [`SessionPhase::AfterMarket`], and nothing else.
    pub const fn matches(self, session: crate::OrderSession) -> bool {
        match self {
            SessionPhase::Regular => session.is_regular(),
            SessionPhase::AfterMarket => !session.is_regular(),
            _ => false,
        }
    }

    /// Whether a KRX VI single-price call is in force: the continuous book is
    /// not matching, orders are still taken (new, amended and cancelled), and
    /// the call ends in one match at a single price — 2 minutes plus a random
    /// end of up to 30 s (KRX 업무규정; 121–149 s observed). How the fill models
    /// price that match is [`Reason::ViUncrossApproximated`](super::Reason).
    pub const fn is_vi_call(self) -> bool {
        matches!(self, SessionPhase::Vi)
    }
}

code_enum! {
    /// How precise the evidence behind a fill was (`IMP-80` §5).
    ///
    /// Ordered worst-last by [`PrecisionTier::rank`]. There is no `EXACT`.
    pub enum PrecisionTier {
        /// A two-sided quote with displayed sizes was available.
        Quote => "QUOTE",
        /// Only prints (trade ticks or an auction price) were available.
        TradeOnly => "TRADE_ONLY",
        /// Only bar-derived prices were available.
        BarOnly => "BAR_ONLY",
    }
}

impl PrecisionTier {
    /// Rank, ascending from the most precise. Used to take a worst-of.
    pub const fn rank(self) -> u8 {
        match self {
            PrecisionTier::Quote => 0,
            PrecisionTier::TradeOnly => 1,
            PrecisionTier::BarOnly => 2,
        }
    }

    /// The less precise of the two.
    pub const fn worse_of(self, other: PrecisionTier) -> PrecisionTier {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}

code_enum! {
    /// Where a [`Trade`] price came from.
    ///
    /// The distinction is the whole of [`PrecisionTier::TradeOnly`] versus
    /// [`PrecisionTier::BarOnly`]: a tick is a real print at a real instant, a
    /// bar close is a summary of an interval, and `IMP-80` §5 forbids treating
    /// the second as the first.
    pub enum TradeOrigin {
        /// A single printed trade.
        Tick => "TICK",
        /// A price taken from an aggregated bar.
        BarClose => "BAR_CLOSE",
    }
}

impl TradeOrigin {
    /// The precision a price of this origin supports: a tick is a print, a bar
    /// close is a bar.
    pub(crate) const fn precision_tier(self) -> PrecisionTier {
        match self {
            TradeOrigin::Tick => PrecisionTier::TradeOnly,
            TradeOrigin::BarClose => PrecisionTier::BarOnly,
        }
    }
}

/// Best bid and offer with displayed sizes.
///
/// Fields are private and [`QuoteSnapshot::new`] is the one way in, so a
/// crossed or negative book cannot reach a fill model. There is no `as_of_ns`:
/// a quote's instant is its [`MarketPoint::at_ns`], and carrying a second
/// timestamp would let the two disagree.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct QuoteSnapshot {
    bid: Price,
    ask: Price,
    bid_size: Qty,
    ask_size: Qty,
    quality: Quality,
}

impl QuoteSnapshot {
    /// Builds a quote, refusing a book that cannot be true.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for a non-positive price, a negative
    /// size, a fractional size or a crossed book (`bid > ask`); a crossed book
    /// is refused rather than repaired, because inventing a mid is exactly the
    /// fabrication `STRATEGY.md` §14 forbids.
    /// [`FillModelError::MixedScale`] when the two sides, or the two sizes,
    /// disagree on scale.
    pub fn new(
        bid: Price,
        ask: Price,
        bid_size: Qty,
        ask_size: Qty,
        quality: Quality,
    ) -> Result<QuoteSnapshot, FillModelError> {
        super::require_positive_price("quote.bid", bid)?;
        super::require_positive_price("quote.ask", ask)?;
        if bid.scale() != ask.scale() {
            return Err(FillModelError::MixedScale("quote.bid/quote.ask"));
        }
        if bid.raw() > ask.raw() {
            return Err(FillModelError::invalid_field(
                "quote",
                format!(
                    "crossed book: bid raw {} > ask raw {}",
                    bid.raw(),
                    ask.raw()
                ),
            ));
        }
        super::require_whole_shares("quote.bid_size", bid_size)?;
        super::require_whole_shares("quote.ask_size", ask_size)?;
        if bid_size.raw() < 0 || ask_size.raw() < 0 {
            return Err(FillModelError::invalid_field(
                "quote",
                "displayed sizes must not be negative".to_string(),
            ));
        }
        Ok(QuoteSnapshot {
            bid,
            ask,
            bid_size,
            ask_size,
            quality,
        })
    }

    /// Best bid.
    pub const fn bid(self) -> Price {
        self.bid
    }

    /// Best offer.
    pub const fn ask(self) -> Price {
        self.ask
    }

    /// Displayed size at the bid.
    pub const fn bid_size(self) -> Qty {
        self.bid_size
    }

    /// Displayed size at the offer.
    pub const fn ask_size(self) -> Qty {
        self.ask_size
    }

    /// Quality of the quote datum; never downgraded to "healthy".
    pub const fn quality(self) -> Quality {
        self.quality
    }

    /// `ask - bid`, always non-negative because the book cannot be crossed.
    ///
    /// # Errors
    ///
    /// [`FillModelError::Overflow`] if the subtraction leaves `i64`.
    pub fn spread(self) -> Result<Price, FillModelError> {
        let raw = self
            .ask
            .raw()
            .checked_sub(self.bid.raw())
            .ok_or(FillModelError::Overflow("quote.spread"))?;
        Ok(Price::new(raw, self.ask.scale())?)
    }
}

/// A printed trade.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Trade {
    price: Price,
    size: Qty,
    origin: TradeOrigin,
}

impl Trade {
    /// Builds a print, refusing a non-positive price or size.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for a non-positive price or size,
    /// or a fractional size.
    pub fn new(price: Price, size: Qty, origin: TradeOrigin) -> Result<Trade, FillModelError> {
        super::require_positive_price("trade.price", price)?;
        super::require_whole_shares("trade.size", size)?;
        if size.raw() <= 0 {
            return Err(FillModelError::invalid_field(
                "trade.size",
                "must be greater than zero".to_string(),
            ));
        }
        Ok(Trade {
            price,
            size,
            origin,
        })
    }

    /// Printed price.
    pub const fn price(self) -> Price {
        self.price
    }

    /// Printed size.
    pub const fn size(self) -> Qty {
        self.size
    }

    /// Whether this is a tick or a bar summary.
    pub const fn origin(self) -> TradeOrigin {
        self.origin
    }
}

/// One instant of market evidence.
///
/// Every field is what the tape *had*; nothing is filled in. A missing quote is
/// [`None`], not an invented one (`STRATEGY.md` §9 quality vocabulary, project
/// principle D).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MarketPoint {
    at_ns: i64,
    quote: Option<QuoteSnapshot>,
    trade: Option<Trade>,
    session: SessionPhase,
    auction_price: Option<Price>,
    volume_hint: Option<Qty>,
    volatility_hint: Option<Ppm>,
}

impl MarketPoint {
    /// Builds a point.
    ///
    /// `volume_hint` is the liquidity denominator of the square-root impact law
    /// (see [`impact_ppm`](super::realistic::impact_ppm)) in the **same unit as
    /// order quantity** — shares. `volatility_hint` is a per-period standard
    /// deviation in parts per million of price (20,000 ppm = 2%). Both are
    /// [`Option`] because a tape that never carried them must say so rather
    /// than hand the impact model a zero.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for a non-positive `auction_price` or a
    /// non-positive `volume_hint`; [`FillModelError::MixedScale`] when the
    /// quote, the print and the auction price do not all share one price scale.
    pub fn new(
        at_ns: i64,
        quote: Option<QuoteSnapshot>,
        trade: Option<Trade>,
        session: SessionPhase,
        auction_price: Option<Price>,
        volume_hint: Option<Qty>,
        volatility_hint: Option<Ppm>,
    ) -> Result<MarketPoint, FillModelError> {
        if let Some(price) = auction_price {
            super::require_positive_price("point.auction_price", price)?;
        }
        if let Some(volume) = volume_hint {
            super::require_whole_shares("point.volume_hint", volume)?;
            if volume.raw() <= 0 {
                return Err(FillModelError::invalid_field(
                    "point.volume_hint",
                    "must be greater than zero when present".to_string(),
                ));
            }
        }

        let mut scale: Option<u8> = None;
        for candidate in [
            quote.map(|q| q.ask().scale()),
            trade.map(|t| t.price().scale()),
            auction_price.map(|p| p.scale()),
        ]
        .into_iter()
        .flatten()
        {
            match scale {
                None => scale = Some(candidate),
                Some(seen) if seen != candidate => {
                    return Err(FillModelError::MixedScale("market_point.prices"));
                }
                Some(_) => {}
            }
        }

        Ok(MarketPoint {
            at_ns,
            quote,
            trade,
            session,
            auction_price,
            volume_hint,
            volatility_hint,
        })
    }

    /// The instant this evidence is stamped at. This is the model's only clock.
    pub const fn at_ns(self) -> i64 {
        self.at_ns
    }

    /// Two-sided quote, when the tape had one.
    pub const fn quote(self) -> Option<QuoteSnapshot> {
        self.quote
    }

    /// Printed trade, when the tape had one.
    pub const fn trade(self) -> Option<Trade> {
        self.trade
    }

    /// Venue phase at this instant.
    pub const fn session(self) -> SessionPhase {
        self.session
    }

    /// Single auction price, required before any auction fill (`IMP-80` §6).
    pub const fn auction_price(self) -> Option<Price> {
        self.auction_price
    }

    /// Traded volume over the impact model's reference window, in shares.
    pub const fn volume_hint(self) -> Option<Qty> {
        self.volume_hint
    }

    /// Volatility in ppm of price over the same window.
    pub const fn volatility_hint(self) -> Option<Ppm> {
        self.volatility_hint
    }

    /// Price scale this point states its prices at, when it states any.
    pub fn price_scale(self) -> Option<u8> {
        self.quote
            .map(|q| q.ask().scale())
            .or_else(|| self.trade.map(|t| t.price().scale()))
            .or_else(|| self.auction_price.map(|p| p.scale()))
    }

    /// Precision of this point's evidence, or [`None`] when it carries no price
    /// at all (a halt or a closed-session marker).
    pub fn precision_tier(self) -> Option<PrecisionTier> {
        if self.quote.is_some() {
            return Some(PrecisionTier::Quote);
        }
        if let Some(trade) = self.trade {
            return Some(trade.origin().precision_tier());
        }
        self.auction_price.map(|_| PrecisionTier::TradeOnly)
    }
}

/// A time-ordered tape of [`MarketPoint`]s.
///
/// Strictly ascending in `at_ns`: two points sharing an instant would make the
/// fill order depend on vector position, and `STRATEGY.md` §11 requires the
/// same tape to produce the same result every time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketPath {
    points: Vec<MarketPoint>,
}

impl MarketPath {
    /// Builds a path, refusing an empty tape, a non-ascending instant or two
    /// points that state prices at different scales.
    ///
    /// # Errors
    ///
    /// [`FillModelError::InvalidField`] for an empty tape,
    /// [`FillModelError::NonMonotonicPath`] at the first non-ascending index,
    /// [`FillModelError::MixedScale`] when two points disagree on price scale.
    pub fn new(points: Vec<MarketPoint>) -> Result<MarketPath, FillModelError> {
        let Some(first) = points.first() else {
            return Err(FillModelError::invalid_field(
                "market_path.points",
                "a path must carry at least one point".to_string(),
            ));
        };

        let mut previous = first.at_ns();
        let mut scale = first.price_scale();
        for (index, point) in points.iter().enumerate().skip(1) {
            if point.at_ns() <= previous {
                return Err(FillModelError::NonMonotonicPath { index });
            }
            previous = point.at_ns();
            match (scale, point.price_scale()) {
                (Some(seen), Some(found)) if seen != found => {
                    return Err(FillModelError::MixedScale("market_path.prices"));
                }
                (None, found @ Some(_)) => scale = found,
                _ => {}
            }
        }

        Ok(MarketPath { points })
    }

    /// The tape, in ascending instant order.
    pub fn points(&self) -> &[MarketPoint] {
        &self.points
    }

    /// Instant of the last point — how far the tape covers.
    pub fn last_at_ns(&self) -> i64 {
        // `new` refuses an empty tape, so the slice always has a last element.
        match self.points.last() {
            Some(point) => point.at_ns(),
            None => i64::MIN,
        }
    }

    /// The worst precision any priced point on this tape offers.
    ///
    /// Worst-of, not best-of: a path that shows a quote for one minute and bars
    /// for the rest is a bar-precision path, and reporting it as
    /// [`PrecisionTier::Quote`] is the overstatement `IMP-80` §5 forbids. A
    /// tape with no priced point at all reports [`PrecisionTier::BarOnly`],
    /// the most conservative label available.
    pub fn precision_tier(&self) -> PrecisionTier {
        self.points
            .iter()
            .filter_map(|point| point.precision_tier())
            .fold(None::<PrecisionTier>, |worst, tier| {
                Some(match worst {
                    None => tier,
                    Some(seen) => seen.worse_of(tier),
                })
            })
            .unwrap_or(PrecisionTier::BarOnly)
    }

    /// Price scale shared by every priced point, when the tape has one.
    pub fn price_scale(&self) -> Option<u8> {
        self.points.iter().find_map(|point| point.price_scale())
    }
}

/// The opposite side of the book for `side`: a buy lifts the offer, a sell hits
/// the bid.
pub(crate) const fn opposite_touch(side: stock_position::Side, quote: QuoteSnapshot) -> Price {
    match side {
        stock_position::Side::Buy => quote.ask,
        stock_position::Side::Sell => quote.bid,
    }
}

/// Displayed size resting on the side this order would take.
pub(crate) const fn opposite_size(side: stock_position::Side, quote: QuoteSnapshot) -> Qty {
    match side {
        stock_position::Side::Buy => quote.ask_size,
        stock_position::Side::Sell => quote.bid_size,
    }
}

/// The best price on the order's own side: the bid a buy would queue behind,
/// the offer a sell would.
pub(crate) const fn own_touch(side: stock_position::Side, quote: QuoteSnapshot) -> Price {
    match side {
        stock_position::Side::Buy => quote.bid,
        stock_position::Side::Sell => quote.ask,
    }
}

/// Displayed size at [`own_touch`] — the queue a limit at that price joins.
pub(crate) const fn own_size(side: stock_position::Side, quote: QuoteSnapshot) -> Qty {
    match side {
        stock_position::Side::Buy => quote.bid_size,
        stock_position::Side::Sell => quote.ask_size,
    }
}
