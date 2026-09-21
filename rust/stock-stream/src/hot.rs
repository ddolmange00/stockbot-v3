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
//! KIS caps **subscriptions**, and one KR instrument is three of them
//! (`H0STCNT0` + `H0NXCNT0` + `H0STASP0`); a US one is two. The allocator's
//! `limit` is therefore in wire units, and [`HotSet::apply`] fills each
//! [`Demand::weight`](stock_feed::alloc::Demand::weight) from
//! [`HotConfig::subscriptions_for`] rather than trusting the caller — the cost
//! is a property of the instrument and this config, not of whoever raised the
//! demand. Every successful cycle then re-checks
//! `targets.len() <= limit` at runtime: if that ever fails the diff is refused
//! here instead of being discovered as a KIS refusal with capital unwatched.
//!
//! [`HotUpdate::capacity_breach`] is the one outcome that is not routine: it
//! means capital is at risk with no live feed behind it. It is logged at `error`
//! and returned to the caller, never folded into the eviction list.
//!
//! # One bad demand does not stop the cycle
//!
//! A demand this config cannot turn into a KIS identity is isolated into
//! [`HotUpdate::unsupported`] and the rest of the cycle proceeds. Refusing the
//! whole allocation would let one malformed id drop the feed of every open
//! position. The allocation itself runs on a **clone** of the allocator and is
//! only adopted once the wire-unit invariant holds, so a refused cycle leaves
//! no half-applied state behind.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;
use stock_feed::alloc::{Allocation, Allocator, CapacityBreach, Demand};

use crate::error::StreamError;
use crate::session::Subscription;

/// KRX trade feed.
pub const TR_KRX_TRADE: &str = "H0STCNT0";
/// NXT trade feed (same instrument, different venue).
pub const TR_NXT_TRADE: &str = "H0NXCNT0";
/// KRX order book feed.
pub const TR_KRX_QUOTE: &str = "H0STASP0";
/// Overseas trade feed.
pub const TR_OVERSEAS_TRADE: &str = "HDFSCNT0";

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
    /// Also hold the KRX order book feed.
    pub include_quote: bool,
    /// Venue per US instrument. A US instrument absent from this map is refused
    /// rather than guessed — the wrong venue letter subscribes to another
    /// listing.
    pub us_venues: BTreeMap<String, UsVenue>,
}

impl HotConfig {
    /// KR defaults: trade on both venues, book **off**.
    ///
    /// `H0STASP0` costs a third of every instrument's wire budget and its
    /// consumers (execution limit placement, the desk book widget) are not
    /// wired yet, so it is opt-in until something reads it.
    pub fn kr() -> HotConfig {
        HotConfig {
            market: MarketId::Kr,
            include_nxt: true,
            include_quote: false,
            us_venues: BTreeMap::new(),
        }
    }

    /// US defaults: the two overseas feeds, no book (KIS publishes no
    /// `H0STASP0` equivalent on this channel).
    pub fn us(us_venues: BTreeMap<String, UsVenue>) -> HotConfig {
        HotConfig {
            market: MarketId::Us,
            include_nxt: false,
            include_quote: false,
            us_venues,
        }
    }

    /// The feeds one instrument needs.
    ///
    /// Mirrors the identity validation of the Python reference implementation:
    /// a KR key is exactly six digits, a US symbol is alphanumeric with `.`/`-`
    /// and must have a known venue. Anything else is
    /// [`StreamError::UnsupportedTarget`], never a best guess.
    pub fn subscriptions_for(
        &self,
        instrument_id: &InstrumentId,
    ) -> Result<Vec<Subscription>, StreamError> {
        let code = instrument_id.as_str().trim().to_ascii_uppercase();
        match self.market {
            MarketId::Kr => {
                if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(StreamError::UnsupportedTarget {
                        reason: format!("KR tr_key must be six digits, got {code:?}"),
                    });
                }
                let mut out = vec![Subscription::new(TR_KRX_TRADE, &code)?];
                if self.include_nxt {
                    out.push(Subscription::new(TR_NXT_TRADE, &code)?);
                }
                if self.include_quote {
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
                Ok(vec![
                    Subscription::new(
                        TR_OVERSEAS_TRADE,
                        format!("D{}{code}", venue.realtime_code()),
                    )?,
                    Subscription::new(TR_OVERSEAS_TRADE, format!("R{}{code}", venue.day_code()))?,
                ])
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
}

impl HotSet {
    /// Builds a HOT set over a subscription limit and an eviction cooldown.
    pub fn new(config: HotConfig, limit: usize, cooldown_ns: i64) -> Result<HotSet, StreamError> {
        Ok(HotSet {
            allocator: Allocator::new(limit, cooldown_ns)?,
            config,
            targets: BTreeSet::new(),
        })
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
        for demand in demands {
            match self.config.subscriptions_for(&demand.instrument_id) {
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

        // Trial run: the allocator carries cooldown and subscription memory, so
        // a cycle that fails validation must not leave half of it applied.
        let mut trial = self.allocator.clone();
        let allocation = trial.allocate(&priced, now_ns)?;

        let mut wanted: BTreeSet<Subscription> = BTreeSet::new();
        for subscription in &allocation.subscribed {
            for feed in self.config.subscriptions_for(&subscription.instrument_id)? {
                wanted.insert(feed);
            }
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
