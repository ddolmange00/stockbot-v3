//! What the ledger, **as known at one instant**, says of a provider ticker at
//! another: listed, closed (with the event that closed it), continued under
//! another ticker, or not stated (T4.6, 2026-10-18).
//!
//! # Why
//!
//! A collector that walks a fixed list of tickers — the M1 backfill reads the
//! monthly US universe edition — meets names whose listing ended after the list
//! was written (QRVO, BLFS, WBD, PSKY and CCO in the 2026-10-06 edition). "The
//! roster has no exchange for it" is the wrong answer for them: the ledger
//! already holds the event that closed each window, with its source and its
//! clocks. [`KnownListings::state`] reads it, so a closed listing is reported as
//! closed with its evidence and only an unexplained one stays an anomaly.
//!
//! # As known at `known_at_ns`
//!
//! A closing restates its window's record key with a higher revision
//! ([`crate::master`]), so a reader asking as of `known_at_ns` must not see a
//! restatement nobody had then. An event counts when both its
//! `available_at_ns` (the evidence's own clock — a filing's acceptance, a
//! directory's date) and its `ingested_at_ns` are at or before `known_at_ns`.
//! Of the counted listing events of one provider, each record key keeps its
//! highest revision, and a key whose kept event a counted correction supersedes
//! is dropped — the [`SymbolMaster::replay`] rule applied to the known part of
//! the ledger. For a job asking about a past session "now", every committed
//! event counts.
//!
//! # The verdicts
//!
//! Over the ticker's listing windows (venue aliases only — issuer, class and
//! security aliases never answer a ticker):
//!
//! * [`ListingState::Open`] — exactly one window is in force at `at_ns`;
//! * [`ListingState::Ambiguous`] — windows of several instruments (or two
//!   windows of one) are in force, or ended together last;
//! * otherwise the window that ended last at or before `at_ns` decides:
//!   * its instrument is listed at `at_ns` under another ticker or venue →
//!     [`ListingState::Continued`] (a rename: PSKY → SKYD);
//!   * its end was stated by a closing event ([`ends_listing`]) →
//!     [`ListingState::Closed`];
//!   * else [`ListingState::EndedUnstated`] — a window imported with its end
//!     already set (a history source cut at the bootstrap, a "last seen" date)
//!     says when it stopped, not that the listing closed;
//! * no window of the ticker began at or before `at_ns` →
//!   [`ListingState::Unknown`].
//!
//! The ledger is the only input and every instant is an argument; nothing here
//! reads a clock or mints an id.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::event::{EventKind, ListingEvent, RecordKind};
use crate::id::CanonicalId;
use crate::master::SymbolMaster;

/// One listing window, as the verdict names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Window {
    /// Instrument the window belongs to.
    pub instrument: CanonicalId,
    /// Venue code (the alias namespace, `NAS`, `KRX` …).
    pub venue: String,
    /// The ticker.
    pub symbol: String,
    /// Inclusive start.
    pub valid_from_ns: i64,
    /// Exclusive end; `None` = still current.
    pub valid_to_ns: Option<i64>,
}

/// The event that installed a window, with its source and clocks — the
/// evidence a closed or ended window is reported with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    /// What the event says happened.
    pub kind: EventKind,
    /// Ledger id of the event.
    pub event_id: String,
    /// Revision of the record the event installed.
    pub revision: u32,
    /// Upstream source (`sec-8k`, `us-identity-archive`, `krx-board-appearance` …).
    pub source_id: String,
    /// Upstream revision (`sec-8k:<accession>`, `us_identity_archive@<day>#…`).
    pub source_revision: String,
    /// When the market event happened.
    pub occurred_at_ns: i64,
    /// When the evidence became knowable.
    pub available_at_ns: i64,
    /// When the ledger received it.
    pub ingested_at_ns: i64,
}

/// A listing window of the same instrument in force at the asked instant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Successor {
    /// The ticker the instrument trades under at the asked instant.
    pub symbol: String,
    /// Its venue code.
    pub venue: String,
    /// Start of that window.
    pub valid_from_ns: i64,
}

/// The verdict of [`KnownListings::state`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ListingState {
    /// Exactly one window of the ticker is in force.
    Open {
        /// That window.
        window: Window,
    },
    /// Several instruments claim the ticker at the instant (or ended it
    /// together last), or one instrument holds two windows of it at once — a
    /// contradiction the caller reports, never a winner it picks.
    Ambiguous {
        /// The instruments, sorted.
        instruments: Vec<CanonicalId>,
    },
    /// No window is in force; the last one ended at or before the instant by a
    /// closing event, and the instrument is listed nowhere at the instant.
    Closed {
        /// The window that ended.
        window: Window,
        /// The event that ended it.
        closing: Evidence,
    },
    /// No window of the ticker is in force, and the instrument of the one that
    /// ended last is listed at the instant under another ticker or venue.
    Continued {
        /// The window that ended.
        window: Window,
        /// The event that installed it.
        closing: Evidence,
        /// The instrument's windows in force at the instant, sorted.
        successors: Vec<Successor>,
    },
    /// The last window ended at or before the instant, but no closing event
    /// says the listing closed (a window imported with its end already set).
    EndedUnstated {
        /// The window that ended.
        window: Window,
        /// The event that installed it.
        ending: Evidence,
    },
    /// The ledger, as known, holds no window of the ticker begun at or before
    /// the instant.
    Unknown,
}

impl ListingState {
    /// Stable code for reports and counters.
    pub const fn code(&self) -> &'static str {
        match self {
            ListingState::Open { .. } => "OPEN",
            ListingState::Ambiguous { .. } => "AMBIGUOUS",
            ListingState::Closed { .. } => "CLOSED",
            ListingState::Continued { .. } => "CONTINUED",
            ListingState::EndedUnstated { .. } => "ENDED_UNSTATED",
            ListingState::Unknown => "UNKNOWN",
        }
    }

    /// Whether the ticker has no listing at the instant **by the ledger's own
    /// statement** — closed by a closing event, or continued under another
    /// ticker. [`ListingState::EndedUnstated`] and [`ListingState::Unknown`] are
    /// not: the ledger does not say the listing ended.
    pub const fn is_closed(&self) -> bool {
        matches!(
            self,
            ListingState::Closed { .. } | ListingState::Continued { .. }
        )
    }

    /// The window the verdict names, when it names one.
    pub const fn window(&self) -> Option<&Window> {
        match self {
            ListingState::Open { window }
            | ListingState::Closed { window, .. }
            | ListingState::Continued { window, .. }
            | ListingState::EndedUnstated { window, .. } => Some(window),
            ListingState::Ambiguous { .. } | ListingState::Unknown => None,
        }
    }

    /// The event that ended the window, when the verdict names an ended one.
    pub const fn evidence(&self) -> Option<&Evidence> {
        match self {
            ListingState::Closed { closing, .. } | ListingState::Continued { closing, .. } => {
                Some(closing)
            }
            ListingState::EndedUnstated { ending, .. } => Some(ending),
            ListingState::Open { .. } | ListingState::Ambiguous { .. } | ListingState::Unknown => {
                None
            }
        }
    }

    /// A sentence for a report or a job log. Never the whole ledger.
    pub fn reason(&self, provider_id: &str, symbol: &str, at_ns: i64) -> String {
        match self {
            ListingState::Open { window } => format!(
                "{provider_id}/{symbol} is listed on {} at {at_ns} ({} from {})",
                window.venue, window.instrument, window.valid_from_ns
            ),
            ListingState::Ambiguous { instruments } => format!(
                "{provider_id}/{symbol} at {at_ns} is claimed by {} instrument(s) at once ({}); \
                 the master has to settle it",
                instruments.len(),
                instruments
                    .iter()
                    .map(CanonicalId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ListingState::Closed { window, closing } => format!(
                "{provider_id}/{symbol} on {} ({}) closed at {} by {} {} \
                 (available {})",
                window.venue,
                window.instrument,
                window.valid_to_ns.unwrap_or_default(),
                closing.kind.code(),
                closing.source_revision,
                closing.available_at_ns
            ),
            ListingState::Continued {
                window,
                closing,
                successors,
            } => format!(
                "{provider_id}/{symbol} on {} ({}) ended at {} ({} {}); the instrument trades \
                 as {} at {at_ns}",
                window.venue,
                window.instrument,
                window.valid_to_ns.unwrap_or_default(),
                closing.kind.code(),
                closing.source_revision,
                successors
                    .iter()
                    .map(|s| format!("{}@{}", s.symbol, s.venue))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            ListingState::EndedUnstated { window, ending } => format!(
                "{provider_id}/{symbol} on {} ({}) has no window at {at_ns}: the last ended at {} \
                 as imported ({} {}), and no closing event says the listing closed",
                window.venue,
                window.instrument,
                window.valid_to_ns.unwrap_or_default(),
                ending.kind.code(),
                ending.source_revision
            ),
            ListingState::Unknown => format!(
                "{provider_id}/{symbol} has no listing window begun at or before {at_ns} in the \
                 ledger as known"
            ),
        }
    }
}

/// Whether a window's end is a **statement that the listing closed**.
///
/// `DELISTED`, `EXTINGUISHED` and `VENUE_REMOVED` say it by their kind. A
/// `RENAMED` says it only as a **restatement** — the event that closed an
/// existing window (`restated`: an earlier revision of the same record key is
/// in the ledger); a `RENAMED` window imported with its end already set names
/// how the window began, and its end is the import's cut, not a closing. Every
/// other kind (`LISTED`, `VENUE_ADDED`, a correction) is the same: the end was
/// carried, not stated.
pub const fn ends_listing(kind: EventKind, restated: bool) -> bool {
    match kind {
        EventKind::Delisted | EventKind::Extinguished | EventKind::VenueRemoved => true,
        EventKind::Renamed => restated,
        _ => false,
    }
}

/// One provider's listing windows as known at an instant
/// ([`SymbolMaster::listings_known_at`]).
#[derive(Debug)]
pub struct KnownListings<'a> {
    /// Ticker → its windows (the kept event of each record key, and whether the
    /// key was restated).
    by_symbol: BySymbol<'a>,
    /// Instrument → its windows, for the successor of a rename.
    by_instrument: ByInstrument<'a>,
}

/// Ticker → `(kept event, restated)` of each of its record keys.
type BySymbol<'a> = HashMap<&'a str, Vec<(&'a ListingEvent, bool)>>;
/// Instrument → the kept event of each of its record keys.
type ByInstrument<'a> = HashMap<&'a str, Vec<&'a ListingEvent>>;

/// Record key of a listing event: `(alias, namespace, instrument, valid_from_ns)`
/// — the master's key without the provider, which is fixed per reader.
type Key<'a> = (&'a str, &'a str, &'a str, i64);

impl SymbolMaster {
    /// `provider_id`'s listing windows as the ledger stood at `known_at_ns` —
    /// the reader [`KnownListings::state`] answers from (module docs).
    pub fn listings_known_at(&self, provider_id: &str, known_at_ns: i64) -> KnownListings<'_> {
        let counts = |event: &ListingEvent| {
            event.pit().available_at_ns() <= known_at_ns
                && event.pit().ingested_at_ns() <= known_at_ns
        };
        let superseded: HashSet<&str> = self
            .events()
            .iter()
            .filter(|&event| counts(event))
            .filter_map(ListingEvent::supersedes)
            .collect();
        // Highest revision per key; of equal revisions the later ledger key (the replay's last
        // install). `seen` counts the key's counted events, so a closing restatement is told
        // apart from a window imported with its end.
        let mut kept: BTreeMap<Key<'_>, (&ListingEvent, usize)> = BTreeMap::new();
        for event in self.events() {
            if event.provider_id() != provider_id
                || event.record_kind() != RecordKind::Listing
                || !counts(event)
            {
                continue;
            }
            let key = (
                event.alias().value(),
                event.alias().namespace(),
                event.instrument().as_str(),
                event.valid_from_ns(),
            );
            kept.entry(key)
                .and_modify(|(held, seen)| {
                    *seen += 1;
                    if (event.revision(), event.ledger_key()) > (held.revision(), held.ledger_key())
                    {
                        *held = event;
                    }
                })
                .or_insert((event, 1));
        }
        let mut by_symbol: BySymbol<'_> = HashMap::new();
        let mut by_instrument: ByInstrument<'_> = HashMap::new();
        for ((symbol, _, instrument, _), (event, seen)) in kept {
            if superseded.contains(event.event_id()) {
                continue;
            }
            by_symbol.entry(symbol).or_default().push((event, seen > 1));
            by_instrument.entry(instrument).or_default().push(event);
        }
        KnownListings {
            by_symbol,
            by_instrument,
        }
    }
}

impl KnownListings<'_> {
    /// What the known ledger says of `symbol` at `at_ns` (module docs).
    pub fn state(&self, symbol: &str, at_ns: i64) -> ListingState {
        let Some(windows) = self.by_symbol.get(symbol) else {
            return ListingState::Unknown;
        };
        let live: Vec<&ListingEvent> = windows
            .iter()
            .map(|(event, _)| *event)
            .filter(|event| event.is_valid_at(at_ns))
            .collect();
        if !live.is_empty() {
            return match live.as_slice() {
                [one] => ListingState::Open {
                    window: window_of(one),
                },
                _ => ListingState::Ambiguous {
                    instruments: instruments_of(&live),
                },
            };
        }
        let Some(end) = windows
            .iter()
            .filter_map(|(event, _)| event.valid_to_ns())
            .filter(|to| *to <= at_ns)
            .max()
        else {
            return ListingState::Unknown;
        };
        let ended: Vec<(&ListingEvent, bool)> = windows
            .iter()
            .copied()
            .filter(|(event, _)| event.valid_to_ns() == Some(end))
            .collect();
        let instruments = instruments_of(&ended.iter().map(|(e, _)| *e).collect::<Vec<_>>());
        if instruments.len() != 1 {
            return ListingState::Ambiguous { instruments };
        }
        // One instrument; its windows on several venues may end together — a stated closing wins
        // over a carried end, then the record key order (venue code) decides, so the answer is the
        // same in every process.
        let (event, restated) = ended
            .iter()
            .copied()
            .find(|(event, restated)| ends_listing(event.kind(), *restated))
            .unwrap_or(ended[0]);
        let window = window_of(event);
        let evidence = evidence_of(event);
        let successors = self.successors(event.instrument(), symbol, at_ns);
        if !successors.is_empty() {
            return ListingState::Continued {
                window,
                closing: evidence,
                successors,
            };
        }
        if ends_listing(event.kind(), restated) {
            ListingState::Closed {
                window,
                closing: evidence,
            }
        } else {
            ListingState::EndedUnstated {
                window,
                ending: evidence,
            }
        }
    }

    /// The instrument's listing windows in force at `at_ns` under another ticker than `symbol`.
    fn successors(&self, instrument: &CanonicalId, symbol: &str, at_ns: i64) -> Vec<Successor> {
        let mut out: Vec<Successor> = self
            .by_instrument
            .get(instrument.as_str())
            .into_iter()
            .flatten()
            .filter(|event| event.alias().value() != symbol && event.is_valid_at(at_ns))
            .map(|event| Successor {
                symbol: event.alias().value().to_string(),
                venue: event.alias().namespace().to_string(),
                valid_from_ns: event.valid_from_ns(),
            })
            .collect();
        out.sort_by(|a, b| (&a.symbol, &a.venue).cmp(&(&b.symbol, &b.venue)));
        out.dedup();
        out
    }
}

fn window_of(event: &ListingEvent) -> Window {
    Window {
        instrument: event.instrument().clone(),
        venue: event.alias().namespace().to_string(),
        symbol: event.alias().value().to_string(),
        valid_from_ns: event.valid_from_ns(),
        valid_to_ns: event.valid_to_ns(),
    }
}

fn evidence_of(event: &ListingEvent) -> Evidence {
    Evidence {
        kind: event.kind(),
        event_id: event.event_id().to_string(),
        revision: event.revision(),
        source_id: event.source_id().to_string(),
        source_revision: event.source_revision().to_string(),
        occurred_at_ns: event.pit().occurred_at_ns(),
        available_at_ns: event.pit().available_at_ns(),
        ingested_at_ns: event.pit().ingested_at_ns(),
    }
}

fn instruments_of(events: &[&ListingEvent]) -> Vec<CanonicalId> {
    let mut out: Vec<CanonicalId> = events
        .iter()
        .map(|event| event.instrument().clone())
        .collect();
    out.sort();
    out.dedup();
    out
}
