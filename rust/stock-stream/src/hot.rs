//! HOT set: demands in, subscription targets out.
//!
//! ```text
//!  Demand[]  ─▶ stock_feed::alloc::Allocator ─▶ Allocation
//!                                                  │
//!                          subscription identity   ▼
//!                       (KR: H0STCNT0 + H0NXCNT0)  targets diff ─▶ session
//! ```
//!
//! The scarcity rules — priority order, one subscription per instrument across
//! strategies, deterministic eviction with cooldown, and "UI on-demand may never
//! push a trading subscription out" — all live in
//! [`stock_feed::alloc::Allocator`] (IN-0065). This module adds exactly two
//! things the allocator cannot know: how an instrument becomes a KIS TR
//! id/key pair, and what changed since the last cycle.
//!
//! # The limit is wire subscriptions
//!
//! KIS caps **subscriptions**, and one KR instrument can be three of them
//! (`H0STCNT0` + `H0NXCNT0` + `H0STASP0`); a US one two or three. The allocator's
//! `limit` is therefore in wire units, and [`HotSet::apply`] fills each
//! [`Demand::weight`](stock_feed::alloc::Demand::weight) from
//! [`HotConfig::subscriptions_for`] rather than trusting the caller — the cost
//! is a property of the instrument, this config and whether the instrument is
//! held, not of whoever raised the demand.
//!
//! # The book is for held names (FIX-1021 §2-5)
//!
//! Under [`BookFeed::Held`] (the collector's) only an instrument with an
//! `OPEN_POSITION` claim takes the book feed (`H0STASP0` ten levels,
//! `HDFSASP0` level 1): every other instrument rides the trade feed alone,
//! whose every print carries the best bid and ask with their sizes
//! (`stock_provider::kis::fields` `ASKP1`/`BIDP1`/`ASKP_RSQN1`/`BIDP_RSQN1`,
//! `PBID`/`PASK`/`VBID`/`VASK`) — the pipeline's top of book for it
//! (`crate::pipeline`, "Top of book from the trade feed"). One unit a name
//! instead of two: 40 subscriptions × 2 keys hold up to 80 names.
//! [`HotSet::book_symbols`] names the instruments the book is granted to, so
//! the pipeline keeps one source of the book per name. Every successful cycle then re-checks
//! `targets.len() <= limit` at runtime: if that ever fails the diff is refused
//! here instead of being discovered as a KIS refusal with capital unwatched.
//!
//! [`HotUpdate::capacity_breach`] is the one outcome that is not routine: it
//! means capital is at risk with no live feed behind it. It is logged at `error`
//! and returned to the caller, never folded into the eviction list.
//!
//! # One bad demand does not stop the cycle
//!
//! # A canonical id is not a wire key
//!
//! KIS subscribes by **ticker**: `H0STCNT0`/`005930`, `HDFSCNT0`/`DNASAAPL`. An
//! opaque `KR-000000001` is not a tr_key and never will be, so once demands
//! carry canonical ids (S8 E-5b) the HOT set has to go back through the symbol
//! master to find the ticker that instrument was printed as *at this instant*.
//! That is [`HotConfig::resolver`]; with it absent the ids are the raw provider
//! symbols they are today. An instrument the master cannot name is
//! [`HotUpdate::unsupported`], never a guessed key — the wrong key subscribes to
//! another security, silently, while the position it was meant to watch goes
//! dark.
//!
//! A demand this config cannot turn into a KIS identity is isolated into
//! [`HotUpdate::unsupported`] and the rest of the cycle proceeds. Refusing the
//! whole allocation would let one malformed id drop the feed of every open
//! position. The allocation itself runs on a **clone** of the allocator and is
//! only adopted once the wire-unit invariant holds, so a refused cycle leaves
//! no half-applied state behind.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::IdScheme;
use stock_feed::alloc::{Allocation, Allocator, CapacityBreach, Demand, DemandReason};
use stock_provider::kis::symbols::to_kis_us;
use stock_symbol::CanonicalId;
use stock_symbol::resolver::Resolver;
use stock_symbol::venue::Venue as SymbolVenue;

use crate::error::StreamError;
use crate::pipeline::PROVIDER_ID;
use crate::session::Subscription;

/// KRX trade feed.
pub const TR_KRX_TRADE: &str = "H0STCNT0";
/// NXT trade feed (same instrument, different venue).
pub const TR_NXT_TRADE: &str = "H0NXCNT0";
/// KRX order book feed.
pub const TR_KRX_QUOTE: &str = "H0STASP0";
/// Overseas trade feed.
pub const TR_OVERSEAS_TRADE: &str = "HDFSCNT0";
/// Overseas level-1 book feed (free for US listings; `stock_provider::kis::fields`
/// cites the official source).
pub const TR_OVERSEAS_QUOTE: &str = "HDFSASP0";

/// Whether `code` is a KRX short code (단축코드), the `tr_key` of every KR feed.
///
/// Six characters, ASCII digits and upper-case letters, the first a digit.
/// KRX ran out of all-digit codes and has issued alphanumeric ones to new
/// listings (`0009K0`, `00279K`, `28513K`); they are the same six-character
/// field on the same wire, and refusing them left those instruments without a
/// feed while the runner demanded one. The leading digit holds for every
/// code KRX has issued, numeric or not, and keeps a bare six-letter US ticker
/// from being read as a KR one.
pub fn is_krx_short_code(code: &str) -> bool {
    let bytes = code.as_bytes();
    bytes.len() == 6
        && bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_digit() || byte.is_ascii_uppercase())
}

/// A US venue, in the two spellings KIS uses for it.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UsVenue {
    /// NASDAQ.
    Nas,
    /// NYSE.
    Nys,
    /// NYSE American.
    Ams,
}

impl UsVenue {
    /// Parses the venue name as the universe files spell it.
    pub fn parse(raw: &str) -> Result<UsVenue, StreamError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "NAS" | "NASDAQ" => Ok(UsVenue::Nas),
            "NYS" | "NYSE" => Ok(UsVenue::Nys),
            "AMS" | "AMEX" | "NYSE AMERICAN" => Ok(UsVenue::Ams),
            other => Err(StreamError::UnsupportedTarget {
                reason: format!("{other:?} is not a KIS-supported US venue"),
            }),
        }
    }

    /// Code used in a `D`-prefixed (pre/regular/after) TR key.
    pub const fn realtime_code(self) -> &'static str {
        match self {
            UsVenue::Nas => "NAS",
            UsVenue::Nys => "NYS",
            UsVenue::Ams => "AMS",
        }
    }

    /// Code used in an `R`-prefixed (day market) TR key.
    pub const fn day_code(self) -> &'static str {
        match self {
            UsVenue::Nas => "BAQ",
            UsVenue::Nys => "BAY",
            UsVenue::Ams => "BAA",
        }
    }
}

/// Which instruments take the book feed (`H0STASP0` / `HDFSASP0`) beside their
/// trade feed (module doc, "The book is for held names").
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BookFeed {
    /// None.
    Off,
    /// An instrument with an `OPEN_POSITION` claim only (the collector's).
    Held,
    /// Every instrument (an operator's symbol list).
    Every,
}

/// How an instrument becomes a set of KIS feeds.
#[derive(Clone, Debug)]
pub struct HotConfig {
    /// Market every demand belongs to.
    pub market: MarketId,
    /// Also hold the NXT trade feed for a KR instrument.
    ///
    /// NXT prints are a different venue's tape. They are subscribed because a
    /// KR instrument's liveness is not observable from KRX alone, but they are
    /// **not** merged into a KRX bar (see [`crate::pipeline`]).
    pub include_nxt: bool,
    /// Also hold a US instrument's `R` day-market trade feed (`R<venue><symbol>`).
    ///
    /// The day market trades while the US regular session is closed, so inside the
    /// collector's session window it carries no prints; the runner's collector turns it off
    /// and a US instrument costs one feed less (owner decision 2026-09-29: 13 → 20 instruments
    /// with the book on). The desk's day-market view reads it through the live view instead.
    pub include_day_market: bool,
    /// Which instruments also hold the book: `H0STASP0` (KRX, ten levels) or
    /// `HDFSASP0` (US, level 1).
    pub book: BookFeed,
    /// Venue per US instrument, keyed by the **provider ticker**. A US
    /// instrument absent from this map is refused rather than guessed — the
    /// wrong venue letter subscribes to another listing.
    pub us_venues: BTreeMap<String, UsVenue>,
    /// Provider identity used for symbol-master lookups.
    pub provider_id: String,
    /// Symbol master, when demands carry canonical ids.
    ///
    /// `None` (the default) means a demand's `instrument_id` already *is* the
    /// provider ticker, which is what every producer hands over today.
    pub resolver: Option<Arc<dyn Resolver>>,
}

impl HotConfig {
    /// KR defaults: trade on both venues, book **off** (opt-in with `book`).
    pub fn kr() -> HotConfig {
        HotConfig {
            market: MarketId::Kr,
            include_nxt: true,
            include_day_market: false,
            book: BookFeed::Off,
            us_venues: BTreeMap::new(),
            provider_id: PROVIDER_ID.to_string(),
            resolver: None,
        }
    }

    /// US defaults: the two overseas trade feeds, book **off**. The book is
    /// `HDFSASP0` (level 1, free for US listings), opt-in with `book` as the
    /// KRX book is; it takes the `D<venue><symbol>` key only — the `R`
    /// day-market key has no book.
    pub fn us(us_venues: BTreeMap<String, UsVenue>) -> HotConfig {
        HotConfig {
            market: MarketId::Us,
            include_nxt: false,
            include_day_market: true,
            book: BookFeed::Off,
            us_venues,
            provider_id: PROVIDER_ID.to_string(),
            resolver: None,
        }
    }

    /// How the demands handed to this config spell their instrument ids.
    pub fn id_scheme(&self) -> IdScheme {
        match self.resolver {
            Some(_) => IdScheme::Canonical,
            None => IdScheme::Raw,
        }
    }

    /// The provider ticker a demand names, at `at_ns`.
    ///
    /// Without a resolver the id **is** the ticker. With one, the id has to be a
    /// canonical opaque id and the master has to hold exactly one window for it
    /// on the venue being subscribed at that instant; anything else is
    /// [`StreamError::UnsupportedTarget`], because a guessed ticker subscribes
    /// to a different security.
    pub fn provider_symbol(
        &self,
        instrument_id: &InstrumentId,
        at_ns: i64,
    ) -> Result<String, StreamError> {
        let Some(resolver) = &self.resolver else {
            return Ok(instrument_id.as_str().to_string());
        };
        let canonical = CanonicalId::parse(instrument_id.as_str()).map_err(|err| {
            StreamError::UnsupportedTarget {
                reason: format!(
                    "{} is not a canonical id, but this HOT set runs on canonical ids: {err}",
                    instrument_id
                ),
            }
        })?;
        // The KR wire needs the KRX ticker; the NXT and book feeds use the same
        // six-character short code, so one lookup answers all three. The US wire needs the
        // ticker before the venue map can be consulted at all.
        match self.market {
            MarketId::Kr => resolver
                .venue_symbol(&self.provider_id, SymbolVenue::Krx, &canonical, at_ns)
                .ok_or_else(|| StreamError::UnsupportedTarget {
                    reason: format!(
                        "the symbol master has no single {} ticker for {canonical} at {at_ns}",
                        SymbolVenue::Krx.code()
                    ),
                }),
            // A US security lists on one venue at a time, but which one is a
            // fact of the master, not of this config, so every US venue is
            // asked and two answers is a contradiction rather than a choice.
            MarketId::Us => {
                let mut found: Vec<String> = [
                    SymbolVenue::Nas,
                    SymbolVenue::Nys,
                    SymbolVenue::Ams,
                    SymbolVenue::Arca,
                    SymbolVenue::Bats,
                    SymbolVenue::Txse,
                ]
                .into_iter()
                .filter_map(|venue| {
                    resolver.venue_symbol(&self.provider_id, venue, &canonical, at_ns)
                })
                .collect();
                found.sort();
                found.dedup();
                match found.len() {
                    1 => found.pop().ok_or_else(|| StreamError::UnsupportedTarget {
                        reason: format!("{canonical} lost its ticker between checks"),
                    }),
                    _ => Err(StreamError::UnsupportedTarget {
                        reason: format!(
                            "the symbol master names {} US tickers for {canonical} at {at_ns}; \
                             a subscription needs exactly one",
                            found.len()
                        ),
                    }),
                }
            }
        }
    }

    /// The provider ticker as the wire keys spell it: trimmed, upper case.
    fn wire_code(&self, instrument_id: &InstrumentId, at_ns: i64) -> Result<String, StreamError> {
        Ok(self
            .provider_symbol(instrument_id, at_ns)?
            .trim()
            .to_ascii_uppercase())
    }

    /// Whether an instrument (`held` = it has an `OPEN_POSITION` claim) takes the book.
    pub const fn takes_book(&self, held: bool) -> bool {
        match self.book {
            BookFeed::Off => false,
            BookFeed::Held => held,
            BookFeed::Every => true,
        }
    }

    /// The feeds one instrument needs.
    ///
    /// Follows the identity validation of the Python reference implementation, widened to KRX alphanumeric codes:
    /// a KR key is a six-character KRX short code ([`is_krx_short_code`]), a US symbol is alphanumeric with `.`/`-`
    /// and must have a known venue. Anything else is
    /// [`StreamError::UnsupportedTarget`], never a best guess.
    ///
    /// `held` = the instrument has an `OPEN_POSITION` claim, which decides the
    /// book under [`BookFeed::Held`]. `at_ns` is the instant the mapping has to
    /// hold at. It is unused without a resolver (the id is already the ticker)
    /// and decides which ticker a renamed instrument subscribes under with one.
    pub fn subscriptions_for(
        &self,
        instrument_id: &InstrumentId,
        held: bool,
        at_ns: i64,
    ) -> Result<Vec<Subscription>, StreamError> {
        let code = self.wire_code(instrument_id, at_ns)?;
        let book = self.takes_book(held);
        match self.market {
            MarketId::Kr => {
                if !is_krx_short_code(&code) {
                    return Err(StreamError::UnsupportedTarget {
                        reason: format!(
                            "KR tr_key must be a six-character KRX short code (digits and \
                             upper-case letters, leading digit), got {code:?}"
                        ),
                    });
                }
                let mut out = vec![Subscription::new(TR_KRX_TRADE, &code)?];
                if self.include_nxt {
                    out.push(Subscription::new(TR_NXT_TRADE, &code)?);
                }
                if book {
                    out.push(Subscription::new(TR_KRX_QUOTE, &code)?);
                }
                Ok(out)
            }
            MarketId::Us => {
                if code.is_empty()
                    || !code
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
                {
                    return Err(StreamError::UnsupportedTarget {
                        reason: format!("US symbol {code:?} is not an alphanumeric ticker"),
                    });
                }
                let venue = self.us_venues.get(&code).copied().ok_or_else(|| {
                    StreamError::UnsupportedTarget {
                        reason: format!("US symbol {code:?} has no known venue"),
                    }
                })?;
                // The key spells the ticker KIS's way (`BRK.B` → `BRK/B`,
                // `stock_provider::kis::symbols`); the frames come back under
                // the master's.
                let wire = to_kis_us(&code);
                let realtime_key = format!("D{}{wire}", venue.realtime_code());
                let mut out = vec![Subscription::new(TR_OVERSEAS_TRADE, &realtime_key)?];
                if self.include_day_market {
                    out.push(Subscription::new(
                        TR_OVERSEAS_TRADE,
                        format!("R{}{wire}", venue.day_code()),
                    )?);
                }
                if book {
                    out.push(Subscription::new(TR_OVERSEAS_QUOTE, &realtime_key)?);
                }
                Ok(out)
            }
        }
    }
}

/// One allocation cycle's effect on the session's target set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotUpdate {
    /// Full target set after the cycle, sorted.
    pub targets: Vec<Subscription>,
    /// Feeds to open, sorted.
    pub added: Vec<Subscription>,
    /// Feeds to close, sorted.
    pub removed: Vec<Subscription>,
    /// The allocator's own verdict, carried through unchanged.
    pub allocation: Allocation,
    /// Set when protective demand went unsubscribed.
    pub capacity_breach: Option<CapacityBreach>,
    /// Demands this config could not map to a KIS feed, sorted by instrument.
    /// They never reached the allocator and hold no capacity.
    pub unsupported: Vec<UnsupportedDemand>,
}

/// A demand that could not be turned into a subscription identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedDemand {
    /// Instrument the demand named.
    pub instrument_id: InstrumentId,
    /// Why it could not be mapped, safe to log.
    pub reason: String,
}

impl HotUpdate {
    /// Wire subscriptions the target set holds open.
    pub fn wire_units(&self) -> usize {
        self.targets.len()
    }
}

/// The live HOT set.
#[derive(Debug)]
pub struct HotSet {
    allocator: Allocator,
    config: HotConfig,
    targets: BTreeSet<Subscription>,
    /// Instruments granted in the last cycle (each with whether it is held:
    /// an `OPEN_POSITION` claim), with the instant it ran at.
    granted: Vec<(InstrumentId, bool)>,
    granted_at_ns: i64,
    /// Provider tickers granted the book feed in the last cycle ([`HotSet::book_symbols`]).
    book_symbols: BTreeSet<String>,
    /// Instruments whose feed KIS refused, held out of the allocation until
    /// the instant, with the refused feed — [`HotSet::hold_refused`].
    refused: BTreeMap<String, (i64, Subscription)>,
    /// Every wire feed this set asked for, with the instrument it carries —
    /// kept past a removal, so an unsubscribe's acknowledgement still names
    /// its instrument ([`HotSet::owner_of`], `stream_coverage`).
    owners: BTreeMap<Subscription, InstrumentId>,
}

impl HotSet {
    /// Builds a HOT set over a subscription limit and an eviction cooldown.
    pub fn new(config: HotConfig, limit: usize, cooldown_ns: i64) -> Result<HotSet, StreamError> {
        // The allocator's snapshot is keyed by instrument id, so it has to know
        // which spelling this set runs on or a restart could restore the other
        // one's held set.
        let allocator = Allocator::with_id_scheme(limit, cooldown_ns, config.id_scheme())?;
        Ok(HotSet {
            allocator,
            config,
            targets: BTreeSet::new(),
            granted: Vec::new(),
            granted_at_ns: 0,
            book_symbols: BTreeSet::new(),
            refused: BTreeMap::new(),
            owners: BTreeMap::new(),
        })
    }

    /// Credits a held instrument's stated urgency with `margin` when it is
    /// ranked against its rank's challengers
    /// ([`stock_feed::alloc::Allocator::with_hysteresis`]).
    pub fn with_hysteresis(mut self, margin: u64) -> HotSet {
        self.allocator = self.allocator.with_hysteresis(margin);
        self
    }

    /// The listing venue a US ticker is subscribed under, when one is known.
    pub fn us_venue(&self, ticker: &str) -> Option<UsVenue> {
        self.config
            .us_venues
            .get(&ticker.trim().to_ascii_uppercase())
            .copied()
    }

    /// Market every demand of this set belongs to.
    pub fn market(&self) -> MarketId {
        self.config.market
    }

    /// Declares the listing venue of a US ticker that a demand named it with
    /// (`NAS:AAPL`). A ticker already known under another venue is refused: the
    /// venue letter is part of the wire key, and changing it would move a held
    /// subscription to another listing.
    pub fn declare_us_venue(&mut self, ticker: &str, venue: UsVenue) -> Result<(), StreamError> {
        let ticker = ticker.trim().to_ascii_uppercase();
        match self.config.us_venues.get(&ticker) {
            Some(known) if *known != venue => Err(StreamError::UnsupportedTarget {
                reason: format!(
                    "US symbol {ticker:?} is already subscribed under {} and was named under {}",
                    known.realtime_code(),
                    venue.realtime_code()
                ),
            }),
            Some(_) => Ok(()),
            None => {
                self.config.us_venues.insert(ticker, venue);
                Ok(())
            }
        }
    }

    /// Records that KIS refused one of the feeds granted to an instrument, and
    /// holds that instrument out of every allocation until `until_ns`.
    ///
    /// Without the hold the next cycle would grant the same feed again, KIS
    /// would refuse it again, and a permanently refused key (an entitlement the
    /// account lacks, a code KIS does not list) would be re-requested every few
    /// seconds. While held out, the instrument is reported in
    /// [`HotUpdate::unsupported`] with the refusal — it has no feed and says
    /// why — and its capacity goes to the next claim.
    ///
    /// Returns the instrument, or `None` when the refused feed belongs to no
    /// instrument granted in the last cycle.
    pub fn hold_refused(
        &mut self,
        subscription: &Subscription,
        until_ns: i64,
    ) -> Option<InstrumentId> {
        let at_ns = self.granted_at_ns;
        let (instrument, _) = self.granted.iter().find(|(instrument, held)| {
            self.config
                .subscriptions_for(instrument, *held, at_ns)
                .is_ok_and(|feeds| feeds.contains(subscription))
        })?;
        let instrument = instrument.clone();
        self.targets.remove(subscription);
        self.refused.insert(
            instrument.as_str().to_string(),
            (until_ns, subscription.clone()),
        );
        tracing::error!(
            instrument = %instrument,
            tr_id = %subscription.tr_id,
            tr_key = %subscription.tr_key,
            until_ns,
            "a granted HOT feed was refused by the provider; the instrument is held out"
        );
        Some(instrument)
    }

    /// How the demands this set takes spell their instrument ids.
    pub fn id_scheme(&self) -> IdScheme {
        self.config.id_scheme()
    }

    /// Concurrent instrument ceiling.
    pub fn limit(&self) -> usize {
        self.allocator.limit()
    }

    /// Current target set, sorted.
    pub fn targets(&self) -> Vec<Subscription> {
        self.targets.iter().cloned().collect()
    }

    /// Runs one allocation cycle and diffs the resulting feeds.
    ///
    /// The incoming `weight` is ignored and replaced by this config's feed
    /// count for the instrument: one instrument has one wire cost, and letting
    /// a caller declare a different one is how a connection ends up
    /// over-subscribed.
    ///
    /// Unmappable demands are isolated rather than fatal, and the allocator is
    /// only mutated once the whole cycle has been validated.
    pub fn apply(&mut self, demands: &[Demand], now_ns: i64) -> Result<HotUpdate, StreamError> {
        let mut priced = Vec::with_capacity(demands.len());
        let mut unsupported = Vec::new();
        self.refused.retain(|_, (until_ns, _)| *until_ns > now_ns);
        // The book is a held instrument's (module doc): its every demand is
        // priced with it, so the instrument has one weight.
        let held: BTreeSet<&str> = demands
            .iter()
            .filter(|demand| demand.reason == DemandReason::OpenPosition)
            .map(|demand| demand.instrument_id.as_str())
            .collect();
        for demand in demands {
            if let Some((until_ns, feed)) = self.refused.get(demand.instrument_id.as_str()) {
                unsupported.push(UnsupportedDemand {
                    instrument_id: demand.instrument_id.clone(),
                    reason: format!(
                        "KIS refused its feed {}/{}; held out until {until_ns}",
                        feed.tr_id, feed.tr_key
                    ),
                });
                continue;
            }
            let is_held = held.contains(demand.instrument_id.as_str());
            match self
                .config
                .subscriptions_for(&demand.instrument_id, is_held, now_ns)
            {
                Ok(feeds) => {
                    let weight =
                        u16::try_from(feeds.len()).map_err(|_| StreamError::UnsupportedTarget {
                            reason: format!(
                                "{} maps to {} feeds, more than a subscription weight can hold",
                                demand.instrument_id,
                                feeds.len()
                            ),
                        })?;
                    priced.push(Demand {
                        weight,
                        ..demand.clone()
                    });
                }
                Err(err) => {
                    tracing::error!(
                        instrument = %demand.instrument_id,
                        reason = %err,
                        "HOT demand has no KIS subscription identity"
                    );
                    unsupported.push(UnsupportedDemand {
                        instrument_id: demand.instrument_id.clone(),
                        reason: err.to_string(),
                    });
                }
            }
        }
        unsupported.sort_by(|left, right| {
            left.instrument_id
                .as_str()
                .cmp(right.instrument_id.as_str())
        });
        unsupported.dedup_by(|left, right| left.instrument_id == right.instrument_id);

        // Trial run: the allocator carries cooldown and subscription memory, so
        // a cycle that fails validation must not leave half of it applied.
        let mut trial = self.allocator.clone();
        let allocation = trial.allocate(&priced, now_ns)?;

        let mut wanted: BTreeSet<Subscription> = BTreeSet::new();
        let mut granted = Vec::with_capacity(allocation.subscribed.len());
        let mut book_symbols = BTreeSet::new();
        for subscription in &allocation.subscribed {
            let is_held = subscription.reasons.contains(&DemandReason::OpenPosition);
            for feed in
                self.config
                    .subscriptions_for(&subscription.instrument_id, is_held, now_ns)?
            {
                self.owners
                    .insert(feed.clone(), subscription.instrument_id.clone());
                wanted.insert(feed);
            }
            if self.config.takes_book(is_held) {
                book_symbols.insert(
                    self.config
                        .wire_code(&subscription.instrument_id, now_ns)?,
                );
            }
            granted.push((subscription.instrument_id.clone(), is_held));
        }

        // Runtime, not debug: this is the invariant the provider enforces, and
        // finding out from KIS means a protective feed is already down.
        if wanted.len() > trial.limit() {
            return Err(StreamError::UnsupportedTarget {
                reason: format!(
                    "allocation produced {} wire subscriptions against a limit of {}",
                    wanted.len(),
                    trial.limit()
                ),
            });
        }
        self.allocator = trial;
        self.granted = granted;
        self.granted_at_ns = now_ns;
        self.book_symbols = book_symbols;

        let added: Vec<Subscription> = wanted.difference(&self.targets).cloned().collect();
        let removed: Vec<Subscription> = self.targets.difference(&wanted).cloned().collect();
        self.targets = wanted;

        if let Some(breach) = &allocation.capacity_breach {
            tracing::error!(
                needed = breach.needed,
                limit = breach.limit,
                unsubscribed = breach.unsubscribed.len(),
                "HOT capacity breach: protective demand has no live feed"
            );
        }

        Ok(HotUpdate {
            targets: self.targets.iter().cloned().collect(),
            added,
            removed,
            capacity_breach: allocation.capacity_breach.clone(),
            unsupported,
            allocation,
        })
    }

    /// The provider tickers (trimmed, upper case — the trade frames' spelling)
    /// granted the book feed in the last cycle (module doc, "The book is for
    /// held names"): every other subscribed instrument's top of book is its
    /// trade feed's.
    pub fn book_symbols(&self) -> &BTreeSet<String> {
        &self.book_symbols
    }

    /// The instrument a wire feed this set asked for carries (SB-47).
    pub fn owner_of(&self, subscription: &Subscription) -> Option<&InstrumentId> {
        self.owners.get(subscription)
    }

    /// Records that KIS refused a feed we asked for.
    ///
    /// The target is dropped from the live set so the next cycle re-requests it
    /// instead of believing it is held, and the instrument is returned for the
    /// caller to degrade. Returns `None` when the refusal names a feed this set
    /// never asked for.
    pub fn note_subscribe_rejected(&mut self, subscription: &Subscription) -> Option<Subscription> {
        if self.targets.remove(subscription) {
            tracing::error!(
                tr_id = %subscription.tr_id,
                tr_key = %subscription.tr_key,
                "a granted HOT feed was refused by the provider"
            );
            return Some(subscription.clone());
        }
        None
    }
}

/// The HOT targets of one window spread over the sessions of several keys (SB-42): one websocket per
/// key, each carrying at most `cap` wire subscriptions. Grouped by `tr_key` (a KR instrument's three
/// feeds share one key and so one session); a group stays on the session `previous` had it on when it
/// still fits there, so a cycle that adds or drops an instrument does not move the others between
/// sockets; a new group goes to the first session with room, in `tr_key` order. A group no session
/// has room for is returned in the second list - the allocator's limit is `cap` x sessions, so that
/// happens only when uneven group sizes fragment the room - for the caller to report, never sent.
pub fn split_targets(
    targets: &[Subscription],
    sessions: usize,
    cap: usize,
    previous: &[Vec<Subscription>],
) -> (Vec<Vec<Subscription>>, Vec<Subscription>) {
    let sessions = sessions.max(1);
    let mut groups: BTreeMap<&str, Vec<Subscription>> = BTreeMap::new();
    for subscription in targets {
        groups
            .entry(subscription.tr_key.as_str())
            .or_default()
            .push(subscription.clone());
    }
    let home: BTreeMap<&str, usize> = previous
        .iter()
        .enumerate()
        .flat_map(|(index, held)| held.iter().map(move |s| (s.tr_key.as_str(), index)))
        .collect();
    let mut out: Vec<Vec<Subscription>> = vec![Vec::new(); sessions];
    let mut unplaced = Vec::new();
    let mut fresh = Vec::new();
    for (key, group) in &groups {
        match home.get(key) {
            Some(&index) if index < sessions && out[index].len() + group.len() <= cap => {
                out[index].extend(group.iter().cloned());
            }
            _ => fresh.push(group),
        }
    }
    for group in fresh {
        match out.iter().position(|held| held.len() + group.len() <= cap) {
            Some(index) => out[index].extend(group.iter().cloned()),
            None => unplaced.extend(group.iter().cloned()),
        }
    }
    for held in &mut out {
        held.sort();
    }
    (out, unplaced)
}
