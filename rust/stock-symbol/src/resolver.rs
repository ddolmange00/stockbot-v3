//! `(provider, venue, symbol, instant) -> instrument`, and its verdict type.
//!
//! # Unknown and Ambiguous are answers, not failures
//!
//! A parser that meets a symbol the master does not know must **not** invent an
//! id — two processes doing that give one security two permanent identities
//! (GPT-PROPOSAL-0003 §1 *"A realtime KIS parser must not invent a fresh opaque
//! id when it sees an unknown symbol; ambiguous/unresolved mapping is
//! fail-honest"*). So the resolver returns a verdict and the caller decides:
//! the stream counts it and produces no bar, the migration reports it as
//! `SKIPPED`. Neither path writes a canonical row it could not justify.
//!
//! # Why the venue is optional
//!
//! A KRX print carries its venue; a KIS overseas print carries the tag
//! `OVERSEAS`, which is the feed, not the venue. Asking for a venue that the
//! frame does not have would make every US print unresolvable, and guessing one
//! would point at another listing. With `venue: None` the resolver searches
//! every venue of that provider, and a ticker that two venues give to two
//! different securities comes back [`Resolution::Ambiguous`] — which is the
//! truth.

use crate::event::Alias;
use crate::id::CanonicalId;
use crate::master::Listing;
use crate::venue::{IssuerScheme, Venue};

/// What a lookup asks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolveQuery<'a> {
    /// Provider whose naming is being resolved (`kis`, `krx`, `dart`, ...).
    pub provider_id: &'a str,
    /// Venue the symbol was printed on, when the caller knows it.
    pub venue: Option<Venue>,
    /// The symbol exactly as the provider published it.
    pub symbol: &'a str,
    /// Instant the mapping has to have been valid at. Event time, not now.
    pub at_ns: i64,
}

impl<'a> ResolveQuery<'a> {
    /// A lookup that knows the venue.
    pub const fn at_venue(
        provider_id: &'a str,
        venue: Venue,
        symbol: &'a str,
        at_ns: i64,
    ) -> ResolveQuery<'a> {
        ResolveQuery {
            provider_id,
            venue: Some(venue),
            symbol,
            at_ns,
        }
    }

    /// A lookup whose feed does not say which venue printed the symbol.
    pub const fn any_venue(provider_id: &'a str, symbol: &'a str, at_ns: i64) -> ResolveQuery<'a> {
        ResolveQuery {
            provider_id,
            venue: None,
            symbol,
            at_ns,
        }
    }
}

/// The verdict of a lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    /// Exactly one instrument, with the window that proves it.
    Resolved {
        /// The canonical id.
        instrument: CanonicalId,
        /// The mapping window that matched.
        listing: Listing,
    },
    /// Several instruments claim the symbol at that instant, sorted.
    Ambiguous(Vec<CanonicalId>),
    /// The master has no window for that symbol at that instant.
    Unknown,
}

impl Resolution {
    /// Stable code for counters and reports.
    pub const fn code(&self) -> &'static str {
        match self {
            Resolution::Resolved { .. } => "RESOLVED",
            Resolution::Ambiguous(_) => "AMBIGUOUS",
            Resolution::Unknown => "UNKNOWN",
        }
    }

    /// The id, when there is exactly one.
    pub const fn instrument(&self) -> Option<&CanonicalId> {
        match self {
            Resolution::Resolved { instrument, .. } => Some(instrument),
            Resolution::Ambiguous(_) | Resolution::Unknown => None,
        }
    }

    /// The window that matched, when there is exactly one.
    pub const fn listing(&self) -> Option<&Listing> {
        match self {
            Resolution::Resolved { listing, .. } => Some(listing),
            Resolution::Ambiguous(_) | Resolution::Unknown => None,
        }
    }

    /// The alias that matched, when there is exactly one.
    pub fn alias(&self) -> Option<&Alias> {
        self.listing().map(Listing::alias)
    }

    /// A sentence for a report or a skip reason. Never the whole ledger.
    pub fn reason(&self, query: &ResolveQuery<'_>) -> String {
        let venue = query
            .venue
            .map_or_else(|| "any venue".to_string(), |venue| venue.code().to_string());
        match self {
            Resolution::Resolved { instrument, .. } => {
                format!(
                    "{} resolves {}/{venue}/{} at {} to {instrument}",
                    query.provider_id, query.provider_id, query.symbol, query.at_ns
                )
            }
            Resolution::Ambiguous(ids) => format!(
                "{}/{venue}/{} at {} is claimed by {} instruments ({}); a canonical row may not \
                 pick one",
                query.provider_id,
                query.symbol,
                query.at_ns,
                ids.len(),
                ids.iter()
                    .map(CanonicalId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Resolution::Unknown => format!(
                "{}/{venue}/{} has no mapping valid at {}; the symbol master has to resolve it \
                 before a canonical row exists",
                query.provider_id, query.symbol, query.at_ns
            ),
        }
    }
}

/// Everything a consumer needs from the symbol master.
///
/// A trait rather than the concrete
/// [`SymbolMaster`](crate::master::SymbolMaster) so the adapters
/// (`stock-stream`, `stock-migrate`) hold a resolver without holding a whole
/// ledger, and so "no resolver configured" stays an explicit `Option` instead
/// of a hidden identity mapping.
pub trait Resolver: core::fmt::Debug + Send + Sync {
    /// Exact immutable event ledger that determines this resolver's answers.
    /// A resolver without replayable provenance cannot resume saved stream state.
    fn checkpoint_ledger(&self) -> Option<&[crate::event::ListingEvent]> {
        None
    }

    /// `(provider, venue, symbol, instant) -> instrument`.
    fn resolve(&self, query: &ResolveQuery<'_>) -> Resolution;

    /// The reverse direction: which ticker an instrument was printed as.
    ///
    /// `None` when the master has no window, or more than one, for that
    /// instrument on that venue at that instant.
    fn venue_symbol(
        &self,
        provider_id: &str,
        venue: Venue,
        instrument: &CanonicalId,
        at_ns: i64,
    ) -> Option<String>;

    /// Instruments an issuer code covered at `at_ns`, sorted.
    fn issuer_instruments(
        &self,
        provider_id: &str,
        scheme: IssuerScheme,
        issuer_code: &str,
        at_ns: i64,
    ) -> Vec<CanonicalId>;
}
