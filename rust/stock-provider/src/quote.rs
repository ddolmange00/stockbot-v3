//! Quote normalization (`plan/DAT.md` IN-0056, `plan/impl/IMP-50-DATA.md` §12,
//! GPT-PROPOSAL-0001 §5).
//!
//! A [`CanonicalQuote`] never repairs a book. A locked, crossed or one-sided
//! frame keeps its published prices and sizes and is labelled
//! [`QuoteQuality`]; downstream price-dependent logic reads the label and
//! decides for itself. The two failure modes this module exists to prevent are
//! a fabricated spread over a zero price and a `0` size presented as liquidity.
//!
//! # Quality precedence
//!
//! Data conditions are judged first and outrank staleness:
//!
//! `Empty > Crossed > Locked > OneSided > Normal`, and only a quote that
//! would otherwise be `Normal` can become [`QuoteQuality::Stale`]. A crossed
//! book that is also old stays `Crossed`: the more dangerous fact wins, and
//! losing it behind a staleness flag would let it be retried as merely late.
//!
//! # An empty book is a quote, not an error
//!
//! A frame with liquidity on neither side (pre-open, halt, delisting) is
//! [`QuoteQuality::Empty`]: it really was published and its clocks are real.
//! **The consumer folds `Empty` into capability `MISSING`**
//! (`stock_domain::quality::Quality::Missing`) — there is no price to act on,
//! and turning that into a `0` or into "the previous quote still holds" is the
//! exact failure `STRATEGY.md` §9 forbids.

use stock_domain::instrument::InstrumentId;
use stock_domain::numeric::Fixed;

use crate::error::ProviderError;
use crate::kis::frame::{
    DEPTH_LEVELS, KisQuoteFrame, KisTradeFrame, OverseasQuoteFrame, OverseasTradeFrame, RawLevel,
    StreamPit,
};

mod checkpoint;
pub use checkpoint::QuoteCheckpoint;

provider_enum! {
    /// Which side of the book a fact belongs to.
    pub enum Side {
        /// Buy side.
        Bid => "BID",
        /// Sell side.
        Ask => "ASK",
    }
}

/// Trading venue the book was published by (`KRX`, `NXT`, ...).
///
/// A free-form validated string rather than an enum: the venue list is a
/// provider-registry fact that grows without a code change, and an unknown
/// venue must not be silently folded into a known one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
pub struct Venue(String);

impl Venue {
    /// Rejects a blank venue: an unattributed book cannot be compared with
    /// another venue's book.
    pub fn new(name: impl Into<String>) -> Result<Venue, ProviderError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(ProviderError::BlankRegistryField {
                capability: "<quote>".to_string(),
                field: "venue",
            });
        }
        Ok(Venue(name))
    }

    /// The validated name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Display for Venue {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A price level that carries real liquidity.
///
/// Both fields are strictly positive by construction: a `0` price or a `0`
/// size is an absent level, represented by `None`, never by a zero-valued
/// `Level`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Level {
    price: Fixed,
    size: Fixed,
}

impl Level {
    /// Builds a level, refusing non-positive price or size.
    pub fn new(price: Fixed, size: Fixed) -> Result<Level, ProviderError> {
        if price.raw() <= 0 {
            return Err(ProviderError::NonPositive {
                what: "quote level price",
                value: price.raw(),
            });
        }
        if size.raw() <= 0 {
            return Err(ProviderError::NonPositive {
                what: "quote level size",
                value: size.raw(),
            });
        }
        Ok(Level { price, size })
    }

    /// Level price.
    pub const fn price(self) -> Fixed {
        self.price
    }

    /// Resting size.
    pub const fn size(self) -> Fixed {
        self.size
    }

    /// Lifts a published level.
    ///
    /// Negative prices and sizes never reach here — [`crate::kis::frame`]
    /// refuses them on the wire — so exactly `0` means "the venue padded this
    /// slot". A zero size is absence (`Ok(None)`); a zero price carrying a
    /// non-zero size is not padding and not liquidity either, so it is
    /// refused rather than folded into one of the two.
    fn from_raw(raw: RawLevel) -> Result<Option<Level>, ProviderError> {
        if raw.size.raw() == 0 {
            return Ok(None);
        }
        if raw.price.raw() == 0 {
            return Err(ProviderError::NonPositive {
                what: "quote level has size at price 0",
                value: raw.size.raw(),
            });
        }
        Ok(Some(Level {
            price: raw.price,
            size: raw.size,
        }))
    }
}

provider_enum! {
    /// Book condition at normalization time.
    pub enum QuoteQualityKind {
        /// Two-sided book with `bid < ask`.
        Normal => "NORMAL",
        /// `bid == ask`.
        Locked => "LOCKED",
        /// `bid > ask`.
        Crossed => "CROSSED",
        /// One side has no liquidity at all.
        OneSided => "ONE_SIDED",
        /// Neither side has liquidity. Consumers fold this into capability
        /// `MISSING`.
        Empty => "EMPTY",
        /// Otherwise normal, but older than the quote SLA.
        Stale => "STALE",
    }
}

/// Book condition, with the missing side named when the book is one-sided.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(tag = "kind")]
pub enum QuoteQuality {
    /// Two-sided book with `bid < ask`.
    Normal,
    /// `bid == ask` — no spread to cross.
    Locked,
    /// `bid > ask` — the book is inconsistent; not a tradeable quote.
    Crossed,
    /// One side is absent. The missing side stays missing.
    OneSided {
        /// The side with no liquidity.
        missing: Side,
    },
    /// Neither side has liquidity. A real published state (pre-open, halt),
    /// which the consumer folds into capability `MISSING`.
    Empty,
    /// Otherwise normal, but `ingested_at - occurred_at` exceeded the SLA.
    Stale,
}

impl QuoteQuality {
    /// The contract string for this condition.
    pub const fn kind(self) -> QuoteQualityKind {
        match self {
            QuoteQuality::Normal => QuoteQualityKind::Normal,
            QuoteQuality::Locked => QuoteQualityKind::Locked,
            QuoteQuality::Crossed => QuoteQualityKind::Crossed,
            QuoteQuality::OneSided { .. } => QuoteQualityKind::OneSided,
            QuoteQuality::Empty => QuoteQualityKind::Empty,
            QuoteQuality::Stale => QuoteQualityKind::Stale,
        }
    }
}

/// A venue-neutral order book snapshot.
///
/// Fields are private and every constructor path runs the scale and liquidity
/// checks, so a quote with a zero-priced level or with two sides quoted at
/// different decimal scales cannot exist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalQuote {
    instrument_id: InstrumentId,
    venue: Venue,
    bid: Option<Level>,
    ask: Option<Level>,
    depth: Vec<(Option<Level>, Option<Level>)>,
    pit: StreamPit,
    source_seq: Option<u64>,
    quality: QuoteQuality,
    revision: u32,
    /// The venue's stated total resting bid size (KR `TOTAL_BIDP_RSQN`);
    /// `None` when the feed states none (US level 1).
    total_bid_size: Option<Fixed>,
    /// The venue's stated total resting ask size (KR `TOTAL_ASKP_RSQN`).
    total_ask_size: Option<Fixed>,
}

/// Basis on which [`CanonicalQuote::spread_bps`] is measured.
///
/// Fixed at mid by IN-0056 ("spread 기준(mid/last) 고정"); the constant exists
/// so the choice is greppable rather than buried in the arithmetic.
pub const SPREAD_BASIS: &str = "MID";

/// Decimal scale of the value returned by [`CanonicalQuote::spread_bps`]
/// (basis points with two decimals).
pub const SPREAD_BPS_SCALE: u8 = 2;

impl CanonicalQuote {
    /// Permanent instrument identity.
    pub const fn instrument_id(&self) -> &InstrumentId {
        &self.instrument_id
    }

    /// Publishing venue.
    pub const fn venue(&self) -> &Venue {
        &self.venue
    }

    /// Best bid, or `None` when that side is empty.
    pub const fn bid(&self) -> Option<Level> {
        self.bid
    }

    /// Best ask, or `None` when that side is empty.
    pub const fn ask(&self) -> Option<Level> {
        self.ask
    }

    /// Full published depth, best first. Each entry is `(bid, ask)` and either
    /// member may be `None`; a padded venue slot is absence, not a zero-price
    /// level.
    pub fn depth(&self) -> &[(Option<Level>, Option<Level>)] {
        &self.depth
    }

    /// The three stream clocks. `decision_at` is added by the decision layer
    /// through [`StreamPit::at_decision`].
    pub const fn pit(&self) -> StreamPit {
        self.pit
    }

    /// Provider sequence number, when the provider publishes one.
    pub const fn source_seq(&self) -> Option<u64> {
        self.source_seq
    }

    /// Book condition.
    pub const fn quality(&self) -> QuoteQuality {
        self.quality
    }

    /// Revision of this quote for this instant; a correction increments it.
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// The venue's stated total resting bid size, when the feed states one.
    pub const fn total_bid_size(&self) -> Option<Fixed> {
        self.total_bid_size
    }

    /// The venue's stated total resting ask size, when the feed states one.
    pub const fn total_ask_size(&self) -> Option<Fixed> {
        self.total_ask_size
    }

    /// This quote with the venue's stated total resting sizes. A total is a
    /// size: a negative one is refused, a zero is a stated empty side.
    ///
    /// # Errors
    ///
    /// A negative total.
    pub fn with_totals(
        mut self,
        bid: Option<Fixed>,
        ask: Option<Fixed>,
    ) -> Result<CanonicalQuote, ProviderError> {
        for (what, total) in [("quote total bid size", bid), ("quote total ask size", ask)] {
            if total.is_some_and(|t| t.raw() < 0) {
                return Err(ProviderError::NonPositive {
                    what,
                    value: total.map_or(0, Fixed::raw),
                });
            }
        }
        self.total_bid_size = bid;
        self.total_ask_size = ask;
        Ok(self)
    }

    /// Relative spread in basis points against the mid, at scale
    /// [`SPREAD_BPS_SCALE`].
    ///
    /// `Ok(None)` means the spread is genuinely not defined: a side is absent,
    /// or the mid is not strictly positive. There is no zero-denominator
    /// branch and no fabricated value. A crossed book yields a negative number
    /// rather than an absolute value, so the inversion cannot be laundered
    /// into a tight spread. Arithmetic that leaves range is an `Err`, never a
    /// silent `None` — "no spread" and "we could not compute the spread" are
    /// different answers.
    pub fn spread_bps(&self) -> Result<Option<Fixed>, ProviderError> {
        let (Some(bid), Some(ask)) = (self.bid, self.ask) else {
            return Ok(None);
        };
        // `new` already proved both sides share one scale.
        let sum = i128::from(bid.price.raw()) + i128::from(ask.price.raw());
        if sum <= 0 {
            return Ok(None);
        }
        let diff = i128::from(ask.price.raw()) - i128::from(bid.price.raw());
        // bps = (ask - bid) / mid * 10_000, mid = (ask + bid) / 2
        //     = 2 * (ask - bid) * 10_000 / (ask + bid)
        // scaled by 10^SPREAD_BPS_SCALE and rounded half away from zero.
        let scale = 10_i128
            .checked_pow(u32::from(SPREAD_BPS_SCALE))
            .ok_or(ProviderError::Overflow("spread_bps scale"))?;
        let numerator = diff
            .checked_mul(2 * 10_000 * scale)
            .ok_or(ProviderError::Overflow("spread_bps numerator"))?;
        let quotient = numerator / sum;
        let remainder = numerator % sum;
        let rounded = if remainder.abs() * 2 >= sum {
            quotient + if numerator.is_negative() { -1 } else { 1 }
        } else {
            quotient
        };
        let rounded =
            i64::try_from(rounded).map_err(|_| ProviderError::Overflow("spread_bps result"))?;
        Ok(Some(Fixed::new(rounded, SPREAD_BPS_SCALE)?))
    }

    /// Assembles a quote from already-lifted levels.
    ///
    /// Enforces four things before a quote can exist:
    ///
    /// * every price shares one decimal scale, otherwise no comparison
    ///   between the two sides is meaningful;
    /// * `bid`/`ask` are exactly the best present level of `depth`, so the top
    ///   of book and the ladder can never disagree;
    /// * each ladder side is monotone (bids descending, asks ascending) with
    ///   no hole above a present level;
    /// * a correction (`revision > 0`) carries a `source_seq`, so the
    ///   correction chain is addressable (`plan/impl/IMP-50-DATA.md` §13
    ///   restatement, IN-0053 dedup key).
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        instrument_id: InstrumentId,
        venue: Venue,
        bid: Option<Level>,
        ask: Option<Level>,
        depth: Vec<(Option<Level>, Option<Level>)>,
        pit: StreamPit,
        source_seq: Option<u64>,
        revision: u32,
        now_ns: i64,
        sla_ns: i64,
    ) -> Result<CanonicalQuote, ProviderError> {
        if sla_ns < 0 {
            return Err(ProviderError::NegativeWindow {
                what: "quote sla_ns",
                value: sla_ns,
            });
        }
        if pit.ingested_at_ns() > now_ns {
            return Err(ProviderError::TimestampFromFuture {
                what: "quote ingested_at_ns",
                at_ns: pit.ingested_at_ns(),
                now_ns,
            });
        }
        if depth.is_empty() {
            return Err(ProviderError::InconsistentQuote {
                reason: "a quote must carry at least one depth level".to_string(),
            });
        }
        if revision > 0 && source_seq.is_none() {
            return Err(ProviderError::InconsistentQuote {
                reason: format!(
                    "revision {revision} has no source_seq to attach the correction to"
                ),
            });
        }
        check_scales(bid, ask, &depth)?;
        check_ladder(&depth)?;
        check_top_of_book(bid, ask, &depth)?;

        let data_quality = match (bid, ask) {
            (Some(b), Some(a)) => {
                if b.price.raw() > a.price.raw() {
                    QuoteQuality::Crossed
                } else if b.price.raw() == a.price.raw() {
                    QuoteQuality::Locked
                } else {
                    QuoteQuality::Normal
                }
            }
            (Some(_), None) => QuoteQuality::OneSided { missing: Side::Ask },
            (None, Some(_)) => QuoteQuality::OneSided { missing: Side::Bid },
            // A real published state, not an error: the consumer folds it
            // into capability MISSING (see the module docs).
            (None, None) => QuoteQuality::Empty,
        };

        // Staleness never overrides a data condition, and never edits a value.
        let age_ns = pit
            .ingested_at_ns()
            .checked_sub(pit.occurred_at_ns())
            .ok_or(ProviderError::Overflow("CanonicalQuote::age"))?;
        let quality = if data_quality == QuoteQuality::Normal && age_ns > sla_ns {
            QuoteQuality::Stale
        } else {
            data_quality
        };

        Ok(CanonicalQuote {
            instrument_id,
            venue,
            bid,
            ask,
            depth,
            pit,
            source_seq,
            quality,
            revision,
            total_bid_size: None,
            total_ask_size: None,
        })
    }
}

fn check_scales(
    bid: Option<Level>,
    ask: Option<Level>,
    depth: &[(Option<Level>, Option<Level>)],
) -> Result<(), ProviderError> {
    let mut reference: Option<u8> = None;
    let mut check = |level: Option<Level>| -> Result<(), ProviderError> {
        let Some(level) = level else { return Ok(()) };
        match reference {
            None => reference = Some(level.price.scale()),
            Some(scale) if scale == level.price.scale() => {}
            Some(scale) => {
                return Err(ProviderError::InconsistentScale {
                    what: "quote price",
                    left: scale,
                    right: level.price.scale(),
                });
            }
        }
        Ok(())
    };
    check(bid)?;
    check(ask)?;
    for (b, a) in depth {
        check(*b)?;
        check(*a)?;
    }
    Ok(())
}

/// Each side of the ladder must be monotone away from the touch, with no hole
/// above a present level: a venue that pads level 3 but publishes level 4 is
/// not describing a book this crate can reason about.
fn check_ladder(depth: &[(Option<Level>, Option<Level>)]) -> Result<(), ProviderError> {
    let mut previous_bid: Option<Fixed> = None;
    let mut previous_ask: Option<Fixed> = None;
    let mut bid_ended = false;
    let mut ask_ended = false;
    for (index, (bid, ask)) in depth.iter().enumerate() {
        match bid {
            None => bid_ended = true,
            Some(level) => {
                if bid_ended {
                    return Err(ProviderError::InconsistentQuote {
                        reason: format!("bid level {index} sits above an empty slot"),
                    });
                }
                if let Some(previous) = previous_bid
                    && level.price.raw() >= previous.raw()
                {
                    return Err(ProviderError::InconsistentQuote {
                        reason: format!("bid level {index} does not descend"),
                    });
                }
                previous_bid = Some(level.price);
            }
        }
        match ask {
            None => ask_ended = true,
            Some(level) => {
                if ask_ended {
                    return Err(ProviderError::InconsistentQuote {
                        reason: format!("ask level {index} sits above an empty slot"),
                    });
                }
                if let Some(previous) = previous_ask
                    && level.price.raw() <= previous.raw()
                {
                    return Err(ProviderError::InconsistentQuote {
                        reason: format!("ask level {index} does not ascend"),
                    });
                }
                previous_ask = Some(level.price);
            }
        }
    }
    Ok(())
}

/// The published top of book must be the best level of the ladder.
fn check_top_of_book(
    bid: Option<Level>,
    ask: Option<Level>,
    depth: &[(Option<Level>, Option<Level>)],
) -> Result<(), ProviderError> {
    let best_bid = depth.iter().find_map(|(level, _)| *level);
    let best_ask = depth.iter().find_map(|(_, level)| *level);
    if bid != best_bid {
        return Err(ProviderError::InconsistentQuote {
            reason: "bid is not the best bid of the depth ladder".to_string(),
        });
    }
    if ask != best_ask {
        return Err(ProviderError::InconsistentQuote {
            reason: "ask is not the best ask of the depth ladder".to_string(),
        });
    }
    Ok(())
}

/// Normalizes a KIS `H0STASP0` frame into a [`CanonicalQuote`].
///
/// Published zero-padded depth slots become `None`; nothing else about the
/// frame is altered. `now_ns` is the instant the normalization runs at and is
/// only used to refuse a frame from the future — the staleness judgement is
/// the SLA rule on `ingested_at - occurred_at`, exactly as GPT-PROPOSAL-0001
/// §5 states it, so replaying a tape at any wall-clock time gives the same
/// quality.
pub fn normalize(
    frame: &KisQuoteFrame,
    venue: &Venue,
    source_seq: Option<u64>,
    revision: u32,
    now_ns: i64,
    sla_ns: i64,
) -> Result<CanonicalQuote, ProviderError> {
    let mut depth = Vec::with_capacity(DEPTH_LEVELS);
    for level in 0..DEPTH_LEVELS {
        depth.push((
            Level::from_raw(frame.bids()[level])?,
            Level::from_raw(frame.asks()[level])?,
        ));
    }
    let bid = depth.iter().find_map(|(b, _)| *b);
    let ask = depth.iter().find_map(|(_, a)| *a);

    CanonicalQuote::new(
        frame.instrument_id().clone(),
        venue.clone(),
        bid,
        ask,
        depth,
        frame.pit(),
        source_seq,
        revision,
        now_ns,
        sla_ns,
    )?
    .with_totals(Some(frame.total_bid_size()), Some(frame.total_ask_size()))
}

/// The top of book a KIS `H0STCNT0` print carries ([`KisTradeFrame::top_of_book`]) as a
/// one-level [`CanonicalQuote`], by the rules of [`normalize`]: a zero size is an absent side, a
/// zero price under a non-zero size is refused, staleness is the SLA rule on the print's clocks.
/// The book of an instrument the collector carries on the trade feed alone (FIX-1021 §2-5: the
/// ten-level `H0STASP0` is a held name's).
pub fn normalize_trade_top(
    frame: &KisTradeFrame,
    venue: &Venue,
    now_ns: i64,
    sla_ns: i64,
) -> Result<CanonicalQuote, ProviderError> {
    let (bid, ask) = frame.top_of_book()?;
    let (bid, ask) = (Level::from_raw(bid)?, Level::from_raw(ask)?);
    CanonicalQuote::new(
        frame.instrument_id().clone(),
        venue.clone(),
        bid,
        ask,
        vec![(bid, ask)],
        frame.pit(),
        None,
        0,
        now_ns,
        sla_ns,
    )
}

/// [`normalize_trade_top`] for a KIS `HDFSCNT0` print ([`OverseasTradeFrame::top_of_book`]):
/// prices at the frame's own `ZDIV`.
pub fn normalize_overseas_trade_top(
    frame: &OverseasTradeFrame,
    venue: &Venue,
    now_ns: i64,
    sla_ns: i64,
) -> Result<CanonicalQuote, ProviderError> {
    let (bid, ask) = frame.top_of_book()?;
    let (bid, ask) = (Level::from_raw(bid)?, Level::from_raw(ask)?);
    CanonicalQuote::new(
        frame.instrument_id().clone(),
        venue.clone(),
        bid,
        ask,
        vec![(bid, ask)],
        frame.pit(),
        None,
        0,
        now_ns,
        sla_ns,
    )
}

/// Normalizes a KIS `HDFSASP0` frame (US level 1) into a [`CanonicalQuote`]
/// with a one-level ladder, by the same rules as [`normalize`]: a zero size is
/// an absent side, a zero price under a non-zero size is refused, both prices
/// keep the frame's own `zdiv` scale, and staleness is the SLA rule on the
/// frame's clocks.
pub fn normalize_overseas(
    frame: &OverseasQuoteFrame,
    venue: &Venue,
    source_seq: Option<u64>,
    revision: u32,
    now_ns: i64,
    sla_ns: i64,
) -> Result<CanonicalQuote, ProviderError> {
    let bid = Level::from_raw(frame.bid())?;
    let ask = Level::from_raw(frame.ask())?;
    CanonicalQuote::new(
        frame.instrument_id().clone(),
        venue.clone(),
        bid,
        ask,
        vec![(bid, ask)],
        frame.pit(),
        source_seq,
        revision,
        now_ns,
        sla_ns,
    )
}
