//! The ledger, its derived indexes, and the only place ids are minted.
//!
//! ```text
//!   ListingEvent[]  ──append──▶  SymbolMaster
//!                                    │  records: (provider, alias, namespace, instrument, from) -> Listing
//!                                    │  mints:   why each id exists
//!                                    ▼
//!                       Resolver: (provider, venue?, symbol, at_ns) -> Resolution
//! ```
//!
//! # A record is a window, not a row that gets edited
//!
//! The replacement key is
//! `(provider_id, alias, namespace, instrument, valid_from_ns)`. A `DELISTED`
//! event closes the window it opened by restating the **same** key with a
//! `valid_to_ns` and a higher revision; a `RELISTED` event opens a new key
//! because its window starts somewhere else. That is what keeps a delist/relist
//! pair two windows of one id instead of one window that lost its history.
//! Restating a key with an equal or lower revision is
//! [`SymbolError::StaleRevision`], not a silent overwrite.
//!
//! # Minting
//!
//! [`SymbolMaster::mint`] is the only producer of a [`CanonicalId`]
//! (GPT-PROPOSAL-0003 §1 *"Opaque ids should be minted only by the symbol-master
//! ingestion/registry owner"*). The counter is per market, strictly increasing,
//! and never returns a number the ledger has already seen — [`SymbolMaster::append`]
//! advances it past every id it observes, so a master rebuilt from a committed
//! generation cannot re-issue an id that a previous process handed out.
//!
//! # Replay is deterministic, and it is two passes
//!
//! [`SymbolMaster::replay`] sorts by [`ListingEvent::ledger_key`]
//! (`(ingested_at_ns, revision, event_id)`) before folding, so the same event
//! set in any file order, any batch order and any partition order rebuilds the
//! identical master.
//!
//! Sorting alone is not enough. Two events can share an ingestion instant, and
//! the id that breaks that tie is arbitrary with respect to *meaning*: a
//! correction `a` that supersedes `z` sorts **before** its own target. A
//! one-pass fold would then refuse the whole ledger with
//! [`SymbolError::BadSupersedes`] for a ledger that is perfectly well formed.
//! So replay loads every event first and resolves the supersede links
//! afterwards, in the ledger order of the superseding events. Incremental
//! [`SymbolMaster::append`] keeps the strict rule — a live writer that names a
//! target it has not seen really is out of order.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::market::MarketId;

use crate::class::{CLASS_NAMESPACE, InstrumentClass};
use crate::error::SymbolError;
use crate::event::{Alias, EventKind, ListingEvent, RecordKind};
use crate::id::CanonicalId;
use crate::resolver::{Resolution, ResolveQuery, Resolver};
use crate::venue::{IssuerScheme, SecurityScheme, Venue};

/// One derived mapping window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    instrument: CanonicalId,
    provider_id: String,
    alias: Alias,
    valid_from_ns: i64,
    valid_to_ns: Option<i64>,
    event_id: String,
    revision: u32,
}

impl Listing {
    /// Instrument the window belongs to.
    pub const fn instrument(&self) -> &CanonicalId {
        &self.instrument
    }

    /// Provider that published the alias.
    pub fn provider_id(&self) -> &str {
        &self.provider_id
    }

    /// The alias, with its namespace.
    pub const fn alias(&self) -> &Alias {
        &self.alias
    }

    /// Venue, when this is a listing (not an issuer mapping).
    pub const fn venue(&self) -> Option<Venue> {
        self.alias.venue()
    }

    /// The ticker or issuer code.
    pub fn symbol(&self) -> &str {
        self.alias.value()
    }

    /// Inclusive start of validity.
    pub const fn valid_from_ns(&self) -> i64 {
        self.valid_from_ns
    }

    /// Exclusive end of validity; `None` means still current.
    pub const fn valid_to_ns(&self) -> Option<i64> {
        self.valid_to_ns
    }

    /// Event that installed this window.
    pub fn event_id(&self) -> &str {
        &self.event_id
    }

    /// Revision of the window.
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// Whether the window covered `at_ns`.
    pub fn is_valid_at(&self, at_ns: i64) -> bool {
        at_ns >= self.valid_from_ns && self.valid_to_ns.is_none_or(|to| at_ns < to)
    }
}

/// Why one canonical id exists.
///
/// Kept because an opaque id is unreadable by design: without the reason and
/// the source revision that justified it, a later audit cannot tell a
/// legitimate new issue from a duplicate of a security that already had an id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mint {
    /// The id that was handed out.
    pub instrument: CanonicalId,
    /// Why a new id was needed, in the operator's words.
    pub reason: String,
    /// Upstream revision that justified it.
    pub source_revision: String,
}

/// Record key: `(provider_id, alias, namespace, instrument, valid_from_ns)`.
///
/// `alias` sits **before** `namespace` on purpose — a resolver query that does
/// not know the venue (the KIS overseas feed publishes a symbol and no venue)
/// is then one `BTreeMap` range over the `(provider, alias)` prefix instead of a
/// scan of the whole ledger.
type RecordKey = (String, String, String, String, i64);

/// Instrument index key: `(instrument, namespace, alias, provider_id, valid_from_ns)`.
type InstrumentKey = (String, String, String, String, i64);

/// The append-only ledger plus its derived indexes.
#[derive(Clone, Debug, Default)]
pub struct SymbolMaster {
    events: Vec<ListingEvent>,
    event_ids: BTreeSet<String>,
    superseded: BTreeSet<String>,
    records: BTreeMap<RecordKey, Listing>,
    by_instrument: BTreeMap<InstrumentKey, Listing>,
    next_sequence: BTreeMap<&'static str, u32>,
    mints: Vec<Mint>,
}

impl SymbolMaster {
    /// An empty master.
    pub fn new() -> SymbolMaster {
        SymbolMaster::default()
    }

    /// Rebuilds a master from a set of events, in ledger order.
    ///
    /// The input order does not matter: the events are sorted by
    /// [`ListingEvent::ledger_key`] first, so a generation read back from the
    /// lake rebuilds the same master whatever order its files were read in.
    ///
    /// Two passes — see the module docs. Pass one installs every record; pass
    /// two applies the supersede links, so a correction that happens to sort
    /// before its own target is not mistaken for one that names a target the
    /// ledger does not hold.
    pub fn replay(events: Vec<ListingEvent>) -> Result<SymbolMaster, SymbolError> {
        let mut ordered = events;
        ordered.sort_by(|left, right| left.ledger_key().cmp(&right.ledger_key()));

        let mut master = SymbolMaster::new();
        let mut links: Vec<(String, String)> = Vec::new();
        for event in ordered {
            if let Some(target) = event.supersedes() {
                links.push((event.event_id().to_string(), target.to_string()));
            }
            master.install(event, Supersede::Defer)?;
        }
        for (event_id, target) in links {
            master.apply_supersede(&event_id, &target)?;
        }
        Ok(master)
    }

    /// Appends one event and updates the derived indexes.
    ///
    /// Strict: an event that supersedes something this master has not seen is
    /// [`SymbolError::BadSupersedes`]. A live writer appends in the order it
    /// learns things, so naming an unknown target means the caller is out of
    /// order — only a whole-ledger [`SymbolMaster::replay`] may defer the link.
    pub fn append(&mut self, event: ListingEvent) -> Result<(), SymbolError> {
        self.install(event, Supersede::Now)
    }

    /// The body of [`SymbolMaster::append`], with the supersede link either
    /// applied now or left to the second pass.
    fn install(&mut self, event: ListingEvent, when: Supersede) -> Result<(), SymbolError> {
        if self.event_ids.contains(event.event_id()) {
            return Err(SymbolError::DuplicateEvent {
                event_id: event.event_id().to_string(),
            });
        }
        if when == Supersede::Now
            && let Some(target) = event.supersedes()
        {
            self.check_supersedable(event.event_id(), target)?;
        }

        let listing = Listing {
            instrument: event.instrument().clone(),
            provider_id: event.provider_id().to_string(),
            alias: event.alias().clone(),
            valid_from_ns: event.valid_from_ns(),
            valid_to_ns: event.valid_to_ns(),
            event_id: event.event_id().to_string(),
            revision: event.revision(),
        };
        let key = record_key(&listing);
        if let Some(existing) = self.records.get(&key)
            && existing.event_id != listing.event_id
            && listing.revision <= existing.revision
        {
            return Err(SymbolError::StaleRevision {
                event_id: event.event_id().to_string(),
                record: render_key(&key),
                revision: listing.revision,
                committed: existing.revision,
            });
        }

        // Ordering matters: the superseded record goes first, so a correction
        // that moves a mapping to a different alias does not leave the wrong
        // one behind.
        if when == Supersede::Now
            && let Some(target) = event.supersedes()
        {
            self.remove_record_of(target);
            self.superseded.insert(target.to_string());
        }

        self.by_instrument
            .insert(instrument_key(&listing), listing.clone());
        self.records.insert(key, listing);

        // A replayed id must never be handed out again.
        let market = event.instrument().market();
        let next = event.instrument().sequence().saturating_add(1);
        let slot = self.next_sequence.entry(market.code()).or_insert(0);
        *slot = (*slot).max(next);

        self.event_ids.insert(event.event_id().to_string());
        self.events.push(event);
        Ok(())
    }

    /// Second replay pass: the supersede link of one already-loaded event.
    fn apply_supersede(&mut self, event_id: &str, target: &str) -> Result<(), SymbolError> {
        self.check_supersedable(event_id, target)?;
        self.remove_record_of(target);
        self.superseded.insert(target.to_string());
        Ok(())
    }

    /// Whether `target` is an event this master holds and has not already
    /// replaced.
    fn check_supersedable(&self, event_id: &str, target: &str) -> Result<(), SymbolError> {
        if !self.event_ids.contains(target) {
            return Err(SymbolError::BadSupersedes {
                event_id: event_id.to_string(),
                supersedes: target.to_string(),
                reason: "is not in the ledger",
            });
        }
        if self.superseded.contains(target) {
            return Err(SymbolError::BadSupersedes {
                event_id: event_id.to_string(),
                supersedes: target.to_string(),
                reason: "was already superseded",
            });
        }
        Ok(())
    }

    /// Hands out the next canonical id for `market`.
    ///
    /// The counter never goes back and never repeats, including across a
    /// restart that rebuilt the master from a committed generation.
    pub fn mint(
        &mut self,
        market: MarketId,
        reason: impl Into<String>,
        source_revision: impl Into<String>,
    ) -> Result<CanonicalId, SymbolError> {
        let slot = self.next_sequence.entry(market.code()).or_insert(0);
        let sequence = *slot;
        let instrument = CanonicalId::mint(market, sequence)?;
        *slot = sequence.saturating_add(1);
        self.mints.push(Mint {
            instrument: instrument.clone(),
            reason: reason.into(),
            source_revision: source_revision.into(),
        });
        Ok(instrument)
    }

    /// Next sequence `market` would mint. `0` before anything was issued.
    ///
    /// `pub(crate)`: a bare sequence number is the input the crate-private
    /// [`CanonicalId::mint`](crate::id::CanonicalId::mint) takes, and publishing
    /// the pair would reassemble the allocator outside the master. Callers that
    /// need to say where the counter stands ask
    /// [`SymbolMaster::highest_issued`], which answers with an id that already
    /// exists instead of the next one that does not.
    pub(crate) fn next_sequence(&self, market: MarketId) -> u32 {
        self.next_sequence
            .get(market.code())
            .copied()
            .unwrap_or_default()
    }

    /// The highest id this master has ever seen or issued for `market`, or
    /// `None` when the market has issued nothing.
    ///
    /// The public way to state where the counter stands. It hands back an id
    /// the ledger already holds, so it reports history rather than handing out
    /// the next number — a bootstrap can say "resumed after `KR-000000002`"
    /// without being able to allocate `KR-000000003` itself.
    pub fn highest_issued(&self, market: MarketId) -> Option<CanonicalId> {
        match self.next_sequence(market) {
            0 => None,
            next => CanonicalId::mint(market, next - 1).ok(),
        }
    }

    /// Every event, in ledger order.
    pub fn events(&self) -> &[ListingEvent] {
        &self.events
    }

    /// Every id this master handed out, in issue order.
    pub fn mints(&self) -> &[Mint] {
        &self.mints
    }

    /// Whether a later correction replaced this event.
    pub fn is_superseded(&self, event_id: &str) -> bool {
        self.superseded.contains(event_id)
    }

    /// Live mapping windows, sorted by the record key.
    pub fn records(&self) -> impl Iterator<Item = &Listing> {
        self.records.values()
    }

    /// Every window of one instrument, sorted by `(namespace, alias, provider,
    /// valid_from_ns)`.
    pub fn listings_of(&self, instrument: &CanonicalId) -> Vec<&Listing> {
        let start = (
            instrument.as_str().to_string(),
            String::new(),
            String::new(),
            String::new(),
            i64::MIN,
        );
        self.by_instrument
            .range(start..)
            .take_while(|((id, ..), _)| id == instrument.as_str())
            .map(|(_, listing)| listing)
            .collect()
    }

    /// Instruments an issuer code covered at `at_ns`, sorted.
    ///
    /// One filer legitimately maps to several tradable securities (a common and
    /// a preferred share), so the answer is a list: collapsing it to one would
    /// pick a class at random.
    pub fn issuer_instruments(
        &self,
        provider_id: &str,
        scheme: IssuerScheme,
        issuer_code: &str,
        at_ns: i64,
    ) -> Vec<CanonicalId> {
        let mut found: Vec<CanonicalId> = self
            .alias_windows(provider_id, issuer_code)
            .filter(|listing| listing.alias.namespace() == scheme.code())
            .filter(|listing| listing.is_valid_at(at_ns))
            .map(|listing| listing.instrument.clone())
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Instruments a security code (a FIGI) named at `at_ns`, sorted.
    ///
    /// Exactly one is the answer; none means the code is unknown at that
    /// instant; two at one instant is a contradiction in the master that the
    /// caller reports rather than a winner it picks — the same rule
    /// [`SymbolMaster::instrument_classes`] keeps.
    pub fn security_instruments(
        &self,
        provider_id: &str,
        scheme: SecurityScheme,
        security_code: &str,
        at_ns: i64,
    ) -> Vec<CanonicalId> {
        let mut found: Vec<CanonicalId> = self
            .alias_windows(provider_id, security_code)
            .filter(|listing| listing.alias.namespace() == scheme.code())
            .filter(|listing| listing.is_valid_at(at_ns))
            .map(|listing| listing.instrument.clone())
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Classes `provider_id` stated for `instrument` at `at_ns`, sorted.
    ///
    /// A list for the same reason [`SymbolMaster::issuer_instruments`] is one:
    /// exactly one class is the answer, none means the class is **unstated**
    /// (never "probably a stock"), and two at one instant is a contradiction the
    /// caller reports rather than a winner it picks.
    pub fn instrument_classes(
        &self,
        provider_id: &str,
        instrument: &CanonicalId,
        at_ns: i64,
    ) -> Vec<InstrumentClass> {
        let mut found: Vec<InstrumentClass> = self
            .listings_of(instrument)
            .into_iter()
            .filter(|listing| listing.provider_id == provider_id && listing.is_valid_at(at_ns))
            .filter_map(|listing| listing.alias.class())
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// Instruments `provider_id` stated to be of `class` at `at_ns`, sorted.
    ///
    /// The enumeration a scan over the master starts from: a stock scan asks
    /// for [`InstrumentClass::Stock`] and so never meets an exchange-traded
    /// product, nor an id whose class nobody stated.
    pub fn instruments_of_class(
        &self,
        provider_id: &str,
        class: InstrumentClass,
        at_ns: i64,
    ) -> Vec<CanonicalId> {
        let mut found: Vec<CanonicalId> = self
            .alias_windows(provider_id, class.code())
            .filter(|listing| listing.alias.namespace() == CLASS_NAMESPACE)
            .filter(|listing| listing.is_valid_at(at_ns))
            .map(|listing| listing.instrument.clone())
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// The symbol `instrument` was printed as, on `venue`, at `at_ns`.
    ///
    /// The reverse direction of [`Resolver::resolve`]: a HOT subscription is
    /// keyed by the provider's ticker, not by an opaque id, so a canonical-id
    /// demand has to come back through here before it can reach the wire.
    pub fn venue_symbol_at(
        &self,
        provider_id: &str,
        venue: Venue,
        instrument: &CanonicalId,
        at_ns: i64,
    ) -> Option<String> {
        let mut matches: Vec<&Listing> = self
            .listings_of(instrument)
            .into_iter()
            .filter(|listing| {
                listing.provider_id == provider_id
                    && listing.alias.venue() == Some(venue)
                    && listing.is_valid_at(at_ns)
            })
            .collect();
        // Two live tickers for one instrument on one venue at one instant is a
        // contradiction in the master, not something to pick a winner from.
        match matches.len() {
            1 => matches.pop().map(|listing| listing.symbol().to_string()),
            _ => None,
        }
    }

    /// Every window published by `provider_id` under `alias`, any namespace.
    fn alias_windows(&self, provider_id: &str, alias: &str) -> impl Iterator<Item = &Listing> {
        let start = (
            provider_id.to_string(),
            alias.to_string(),
            String::new(),
            String::new(),
            i64::MIN,
        );
        let provider = provider_id.to_string();
        let alias = alias.to_string();
        self.records
            .range(start..)
            .take_while(move |((p, a, ..), _)| *p == provider && *a == alias)
            .map(|(_, listing)| listing)
    }

    /// Drops the derived window an event installed, leaving the event itself in
    /// the ledger.
    fn remove_record_of(&mut self, event_id: &str) {
        let doomed: Vec<RecordKey> = self
            .records
            .iter()
            .filter(|(_, listing)| listing.event_id == event_id)
            .map(|(key, _)| key.clone())
            .collect();
        for key in doomed {
            if let Some(listing) = self.records.remove(&key) {
                self.by_instrument.remove(&instrument_key(&listing));
            }
        }
    }
}

impl Resolver for SymbolMaster {
    fn checkpoint_ledger(&self) -> Option<&[ListingEvent]> {
        Some(&self.events)
    }

    fn resolve(&self, query: &ResolveQuery<'_>) -> Resolution {
        let live: Vec<&Listing> = self
            .alias_windows(query.provider_id, query.symbol)
            .filter(|listing| match query.venue {
                Some(venue) => listing.alias.venue() == Some(venue),
                None => listing.alias.record_kind() == RecordKind::Listing,
            })
            .filter(|listing| listing.is_valid_at(query.at_ns))
            .collect();

        let mut instruments: Vec<CanonicalId> = live
            .iter()
            .map(|listing| listing.instrument.clone())
            .collect();
        instruments.sort();
        instruments.dedup();

        match instruments.len() {
            0 => Resolution::Unknown,
            1 => match live.as_slice() {
                // One instrument and one window: the only unambiguous case.
                [listing] => Resolution::Resolved {
                    instrument: listing.instrument.clone(),
                    listing: (*listing).clone(),
                },
                // One instrument named by two live windows of the same alias is
                // a contradiction in the master (the same ticker cannot be
                // valid twice at one instant). Reporting it as `Resolved` would
                // hide which window a decision used.
                _ => Resolution::Ambiguous(instruments),
            },
            _ => Resolution::Ambiguous(instruments),
        }
    }

    fn venue_symbol(
        &self,
        provider_id: &str,
        venue: Venue,
        instrument: &CanonicalId,
        at_ns: i64,
    ) -> Option<String> {
        self.venue_symbol_at(provider_id, venue, instrument, at_ns)
    }

    fn issuer_instruments(
        &self,
        provider_id: &str,
        scheme: IssuerScheme,
        issuer_code: &str,
        at_ns: i64,
    ) -> Vec<CanonicalId> {
        SymbolMaster::issuer_instruments(self, provider_id, scheme, issuer_code, at_ns)
    }
}

/// When [`SymbolMaster::install`] resolves an event's supersede link.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Supersede {
    /// Immediately — the incremental path, where out-of-order is an error.
    Now,
    /// In the second replay pass, once every event is loaded.
    Defer,
}

/// Every kind that opens or reopens a window, for report vocabulary.
pub const OPENING_KINDS: [EventKind; 6] = [
    EventKind::Listed,
    EventKind::VenueAdded,
    EventKind::Relisted,
    EventKind::IssuerMapped,
    EventKind::Classified,
    EventKind::SecurityMapped,
];

fn record_key(listing: &Listing) -> RecordKey {
    (
        listing.provider_id.clone(),
        listing.alias.value().to_string(),
        listing.alias.namespace().to_string(),
        listing.instrument.as_str().to_string(),
        listing.valid_from_ns,
    )
}

fn instrument_key(listing: &Listing) -> InstrumentKey {
    (
        listing.instrument.as_str().to_string(),
        listing.alias.namespace().to_string(),
        listing.alias.value().to_string(),
        listing.provider_id.clone(),
        listing.valid_from_ns,
    )
}

fn render_key(key: &RecordKey) -> String {
    let (provider, alias, namespace, instrument, from) = key;
    format!("{provider}/{namespace}/{alias}/{instrument}@{from}")
}
