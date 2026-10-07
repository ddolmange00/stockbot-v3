//! The append-only ledger entry.
//!
//! One [`ListingEvent`] states exactly one fact: *"between `valid_from_ns` and
//! `valid_to_ns`, provider `provider_id` called instrument `instrument` by
//! `alias` in namespace `namespace`"*. A rename is two events, a delist closes a
//! window, a relist opens a new one, and a wrong mapping is corrected by a new
//! event that `supersedes` the wrong one. Nothing is ever edited in place
//! (IN-0018: *"symbol master/instrument_id 변경·상장·상폐·venue 이동 =
//! revisioned event"*).
//!
//! # Why one row type for listings and issuer mappings
//!
//! A DART `corp_code → instrument` mapping is structurally the same statement
//! as a venue listing: a time-boxed alias attached to an instrument, from a
//! named provider, with its own revision and provenance. Modelling it as a
//! second table would duplicate the window, revision and supersede machinery and
//! give the resolver two code paths. It is therefore the same event with
//! [`Alias::Issuer`] instead of [`Alias::Venue`], and [`RecordKind`] says which.
//! The distinction is not cosmetic: an issuer alias may resolve to **several**
//! instruments (a common and a preferred share of one issuer), which is exactly
//! the [`Ambiguous`](crate::resolver::Resolution::Ambiguous) verdict, while a
//! venue alias that resolves to several instruments at one instant is a
//! contradiction in the master.
//!
//! The instrument's kind ([`InstrumentClass`]) is the third family for the same
//! reason: a time-boxed statement about one id, from a named source, with its
//! own revision. It is [`Alias::Class`] — namespace
//! [`CLASS_NAMESPACE`](crate::class::CLASS_NAMESPACE), alias = the class code —
//! and the resolver never answers a ticker query with it.
//!
//! # Validation
//!
//! [`ListingEvent::new`] is the only constructor, serde routes through it
//! (`deny_unknown_fields` + `try_from`), and it refuses: a blank id, symbol,
//! provider or source; a window that ends at or before it starts; a PIT order
//! that runs backwards (`occurred <= available <= ingested`, checked by
//! `stock_domain::time::Pit4`); a venue whose market disagrees with the
//! instrument's namespace; a `kind` that does not match its alias; and an event
//! that supersedes itself.

use serde::{Deserialize, Serialize};
use stock_domain::time::Pit4;

use crate::class::{CLASS_NAMESPACE, InstrumentClass};
use crate::error::SymbolError;
use crate::id::CanonicalId;
use crate::venue::{IssuerScheme, SecurityScheme, Venue};

symbol_enum! {
    /// What happened to a mapping.
    pub enum EventKind {
        /// First listing of a security on a venue.
        Listed => "LISTED",
        /// The venue ticker changed; the old window closes and a new one opens.
        Renamed => "RENAMED",
        /// The same security started trading on an additional venue.
        VenueAdded => "VENUE_ADDED",
        /// The security stopped trading on one of its venues.
        VenueRemoved => "VENUE_REMOVED",
        /// The security stopped trading; the window closes.
        Delisted => "DELISTED",
        /// The **same** security started trading again; a new window, same id.
        Relisted => "RELISTED",
        /// The security ceased to exist. A later issue under the same ticker is
        /// a different security and takes a new id.
        Extinguished => "EXTINGUISHED",
        /// A previous mapping was wrong. Carries `supersedes`.
        MappingCorrected => "MAPPING_CORRECTED",
        /// An issuer identifier was attached to an instrument.
        IssuerMapped => "ISSUER_MAPPED",
        /// An issuer identifier stopped applying to an instrument.
        IssuerUnmapped => "ISSUER_UNMAPPED",
        /// A source stated what kind of security the instrument is.
        Classified => "CLASSIFIED",
        /// A class statement stopped applying; the window closes.
        Declassified => "DECLASSIFIED",
        /// A security identifier (a FIGI) was attached to an instrument.
        SecurityMapped => "SECURITY_MAPPED",
        /// A security identifier stopped applying to an instrument.
        SecurityUnmapped => "SECURITY_UNMAPPED",
    }
}

impl EventKind {
    /// The alias shape this kind is a statement about, or `None` when it fits
    /// either.
    ///
    /// Only [`EventKind::MappingCorrected`] is `None`: a correction fixes
    /// whichever mapping was wrong, so it takes the alias it is given rather
    /// than dictating one.
    pub const fn record_kind(self) -> Option<RecordKind> {
        match self {
            EventKind::IssuerMapped | EventKind::IssuerUnmapped => Some(RecordKind::Issuer),
            EventKind::Classified | EventKind::Declassified => Some(RecordKind::Class),
            EventKind::SecurityMapped | EventKind::SecurityUnmapped => Some(RecordKind::Security),
            EventKind::Listed
            | EventKind::Renamed
            | EventKind::VenueAdded
            | EventKind::VenueRemoved
            | EventKind::Delisted
            | EventKind::Relisted
            | EventKind::Extinguished => Some(RecordKind::Listing),
            EventKind::MappingCorrected => None,
        }
    }

    /// Whether this kind is a correction, and therefore must name the event it
    /// replaces.
    ///
    /// A `MAPPING_CORRECTED` with no `supersedes` says "something was wrong"
    /// and leaves the wrong record in the index — the correction installs its
    /// own window and nothing removes the one it was meant to replace, so both
    /// resolve and the lookup turns `AMBIGUOUS` at best.
    pub const fn requires_supersedes(self) -> bool {
        matches!(self, EventKind::MappingCorrected)
    }

    /// Whether this kind must close its window (`valid_to_ns` present).
    ///
    /// "The security stopped trading" with an open-ended window says the
    /// opposite of what the word means, so it is refused rather than stored.
    pub const fn closes_window(self) -> bool {
        matches!(
            self,
            EventKind::VenueRemoved
                | EventKind::Delisted
                | EventKind::Extinguished
                | EventKind::IssuerUnmapped
                | EventKind::Declassified
                | EventKind::SecurityUnmapped
        )
    }
}

symbol_enum! {
    /// Which alias family a row carries.
    pub enum RecordKind {
        /// `(venue, provider symbol)` — a tradable listing.
        Listing => "LISTING",
        /// `(issuer scheme, issuer code)` — a filer identity.
        Issuer => "ISSUER",
        /// `(INSTRUMENT_CLASS, class code)` — what kind of security it is.
        Class => "CLASS",
        /// `(security scheme, security code)` — a FIGI.
        Security => "SECURITY",
    }
}

/// The time-boxed name an event is about.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Alias {
    /// A venue ticker.
    Venue {
        /// Venue the ticker is printed on.
        venue: Venue,
        /// The ticker exactly as the provider publishes it.
        provider_symbol: String,
    },
    /// An issuer identifier.
    Issuer {
        /// Registry the code belongs to.
        scheme: IssuerScheme,
        /// The code exactly as the registry publishes it.
        issuer_code: String,
    },
    /// The kind of security the instrument is.
    Class {
        /// The stated class.
        class: InstrumentClass,
    },
    /// A security identifier (a FIGI).
    Security {
        /// Registry the code belongs to.
        scheme: SecurityScheme,
        /// The code exactly as the registry publishes it.
        security_code: String,
    },
}

impl Alias {
    /// Which family this alias belongs to.
    pub const fn record_kind(&self) -> RecordKind {
        match self {
            Alias::Venue { .. } => RecordKind::Listing,
            Alias::Issuer { .. } => RecordKind::Issuer,
            Alias::Class { .. } => RecordKind::Class,
            Alias::Security { .. } => RecordKind::Security,
        }
    }

    /// Namespace the alias is unique within: the venue code or the issuer
    /// scheme. This is the second component of the resolver key.
    pub const fn namespace(&self) -> &'static str {
        match self {
            Alias::Venue { venue, .. } => venue.code(),
            Alias::Issuer { scheme, .. } => scheme.code(),
            Alias::Class { .. } => CLASS_NAMESPACE,
            Alias::Security { scheme, .. } => scheme.code(),
        }
    }

    /// The alias text itself: the ticker or the issuer code.
    pub fn value(&self) -> &str {
        match self {
            Alias::Venue {
                provider_symbol, ..
            } => provider_symbol,
            Alias::Issuer { issuer_code, .. } => issuer_code,
            Alias::Class { class } => class.code(),
            Alias::Security { security_code, .. } => security_code,
        }
    }

    /// Venue, when this is a listing alias.
    pub const fn venue(&self) -> Option<Venue> {
        match self {
            Alias::Venue { venue, .. } => Some(*venue),
            Alias::Issuer { .. } | Alias::Class { .. } | Alias::Security { .. } => None,
        }
    }

    /// Stated class, when this is a class record.
    pub const fn class(&self) -> Option<InstrumentClass> {
        match self {
            Alias::Class { class } => Some(*class),
            Alias::Venue { .. } | Alias::Issuer { .. } | Alias::Security { .. } => None,
        }
    }

    /// Security scheme, when this is a security record.
    pub const fn security_scheme(&self) -> Option<SecurityScheme> {
        match self {
            Alias::Security { scheme, .. } => Some(*scheme),
            Alias::Venue { .. } | Alias::Issuer { .. } | Alias::Class { .. } => None,
        }
    }

    /// Rebuilds an alias from its wire pair.
    ///
    /// Padding is **refused, not trimmed**: the alias is the resolver key and a
    /// constructor that silently rewrote `" 005930 "` to `"005930"` would make
    /// the value that comes back out of Arrow different from the value that
    /// went in, so a round trip would stop being a round trip and two spellings
    /// of one ticker would resolve to one record.
    pub fn from_wire(
        record_kind: RecordKind,
        namespace: &str,
        value: &str,
    ) -> Result<Alias, SymbolError> {
        exact("alias", value)?;
        match record_kind {
            RecordKind::Listing => Ok(Alias::Venue {
                venue: Venue::from_code(namespace).map_err(|_| {
                    SymbolError::field("namespace", format!("{namespace:?} is not a known venue"))
                })?,
                provider_symbol: value.to_string(),
            }),
            RecordKind::Issuer => Ok(Alias::Issuer {
                scheme: IssuerScheme::from_code(namespace).map_err(|_| {
                    SymbolError::field(
                        "namespace",
                        format!("{namespace:?} is not a known issuer scheme"),
                    )
                })?,
                issuer_code: value.to_string(),
            }),
            RecordKind::Class => {
                if namespace != CLASS_NAMESPACE {
                    return Err(SymbolError::field(
                        "namespace",
                        format!(
                            "{namespace:?} is not {CLASS_NAMESPACE:?}; a class record has one namespace"
                        ),
                    ));
                }
                Ok(Alias::Class {
                    class: InstrumentClass::from_code(value).map_err(|_| {
                        SymbolError::field(
                            "alias",
                            format!("{value:?} is not a known instrument class"),
                        )
                    })?,
                })
            }
            RecordKind::Security => Ok(Alias::Security {
                scheme: SecurityScheme::from_code(namespace).map_err(|_| {
                    SymbolError::field(
                        "namespace",
                        format!("{namespace:?} is not a known security scheme"),
                    )
                })?,
                security_code: value.to_string(),
            }),
        }
    }
}

/// One immutable statement in the symbol-master ledger.
///
/// Every field is private; [`ListingEvent::new`] is the only way in.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "ListingEventWire")]
pub struct ListingEvent {
    event_id: String,
    revision: u32,
    kind: EventKind,
    instrument: CanonicalId,
    provider_id: String,
    alias: Alias,
    valid_from_ns: i64,
    valid_to_ns: Option<i64>,
    source_id: String,
    source_revision: String,
    pit: Pit4,
    supersedes: Option<String>,
}

/// Untrusted on-the-wire shape, and the exact column list of
/// `symbol_master.v1`. Only reachable through `TryFrom`.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListingEventWire {
    /// Ledger-unique id of the event.
    pub event_id: String,
    /// Revision of the record this event installs.
    pub revision: u32,
    /// What happened.
    pub kind: EventKind,
    /// Alias family this row carries.
    pub record_kind: RecordKind,
    /// Instrument the alias belongs to.
    pub instrument_id: String,
    /// Provider that published the alias.
    pub provider_id: String,
    /// Venue code or issuer scheme.
    pub namespace: String,
    /// Ticker or issuer code.
    pub alias: String,
    /// Inclusive start of validity.
    pub valid_from_ns: i64,
    /// Exclusive end of validity; absent means still current.
    pub valid_to_ns: Option<i64>,
    /// Upstream source identity.
    pub source_id: String,
    /// Upstream source revision.
    pub source_revision: String,
    /// When the market event happened.
    pub occurred_at_ns: i64,
    /// When it became knowable.
    pub available_at_ns: i64,
    /// When we received it.
    pub ingested_at_ns: i64,
    /// Event this one replaces, when it is a correction.
    pub supersedes: Option<String>,
}

impl TryFrom<ListingEventWire> for ListingEvent {
    type Error = SymbolError;

    fn try_from(wire: ListingEventWire) -> Result<Self, Self::Error> {
        let alias = Alias::from_wire(wire.record_kind, &wire.namespace, &wire.alias)?;
        ListingEvent::new(NewListingEvent {
            event_id: wire.event_id,
            revision: wire.revision,
            kind: wire.kind,
            instrument: CanonicalId::parse(wire.instrument_id)?,
            provider_id: wire.provider_id,
            alias,
            valid_from_ns: wire.valid_from_ns,
            valid_to_ns: wire.valid_to_ns,
            source_id: wire.source_id,
            source_revision: wire.source_revision,
            occurred_at_ns: wire.occurred_at_ns,
            available_at_ns: wire.available_at_ns,
            ingested_at_ns: wire.ingested_at_ns,
            supersedes: wire.supersedes,
        })
    }
}

impl Serialize for ListingEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_wire().serialize(serializer)
    }
}

/// Arguments of [`ListingEvent::new`].
///
/// A struct rather than sixteen positional arguments: at that width
/// `clippy::too_many_arguments` fires under `-D warnings`, and four adjacent
/// `i64` instants are exactly the call site that gets transposed.
#[derive(Clone, Debug)]
pub struct NewListingEvent {
    /// Ledger-unique id of the event.
    pub event_id: String,
    /// Revision of the record this event installs.
    pub revision: u32,
    /// What happened.
    pub kind: EventKind,
    /// Instrument the alias belongs to.
    pub instrument: CanonicalId,
    /// Provider that published the alias.
    pub provider_id: String,
    /// Ticker or issuer code, with its namespace.
    pub alias: Alias,
    /// Inclusive start of validity.
    pub valid_from_ns: i64,
    /// Exclusive end of validity; `None` means still current.
    pub valid_to_ns: Option<i64>,
    /// Upstream source identity.
    pub source_id: String,
    /// Upstream source revision.
    pub source_revision: String,
    /// When the market event happened.
    pub occurred_at_ns: i64,
    /// When it became knowable.
    pub available_at_ns: i64,
    /// When we received it.
    pub ingested_at_ns: i64,
    /// Event this one replaces, when it is a correction.
    pub supersedes: Option<String>,
}

impl ListingEvent {
    /// Validates and builds one ledger entry.
    pub fn new(draft: NewListingEvent) -> Result<ListingEvent, SymbolError> {
        let event_id = exact("event_id", &draft.event_id)?;
        let provider_id = exact("provider_id", &draft.provider_id)?;
        let source_id = exact("source_id", &draft.source_id)?;
        let source_revision = exact("source_revision", &draft.source_revision)?;
        exact("alias", draft.alias.value())?;

        if let Some(declared) = draft.kind.record_kind()
            && declared != draft.alias.record_kind()
        {
            return Err(SymbolError::field(
                "kind",
                format!(
                    "{} is a {} statement but the alias is {}",
                    draft.kind.code(),
                    declared.code(),
                    draft.alias.record_kind().code()
                ),
            ));
        }
        if let Some(venue) = draft.alias.venue()
            && venue.market() != draft.instrument.market()
        {
            return Err(SymbolError::field(
                "namespace",
                format!(
                    "venue {} trades in {} but {} is a {} instrument",
                    venue.code(),
                    venue.market().code(),
                    draft.instrument,
                    draft.instrument.market().code()
                ),
            ));
        }

        match draft.valid_to_ns {
            Some(to) if to <= draft.valid_from_ns => {
                return Err(SymbolError::field(
                    "valid_to_ns",
                    format!(
                        "{to} does not come after valid_from_ns {}; an empty or reversed window \
                         can never resolve",
                        draft.valid_from_ns
                    ),
                ));
            }
            None if draft.kind.closes_window() => {
                return Err(SymbolError::field(
                    "valid_to_ns",
                    format!(
                        "{} closes a mapping, so the window has to end",
                        draft.kind.code()
                    ),
                ));
            }
            _ => {}
        }

        if draft.supersedes.as_deref() == Some(event_id.as_str()) {
            return Err(SymbolError::field(
                "supersedes",
                "an event cannot supersede itself",
            ));
        }
        if draft.kind.requires_supersedes() && draft.supersedes.is_none() {
            return Err(SymbolError::field(
                "supersedes",
                format!(
                    "{} is a correction and has to name the event it replaces; without it the \
                     wrong record stays in the index beside the right one",
                    draft.kind.code()
                ),
            ));
        }
        let supersedes = match draft.supersedes {
            Some(value) => Some(exact("supersedes", &value)?),
            None => None,
        };

        // `decision_at` is not a clock this ledger has, so the PIT triple is
        // checked by handing `ingested` in twice: the invariant under test is
        // `occurred <= available <= ingested`, and the domain type owns it.
        let pit = Pit4::new(
            draft.occurred_at_ns,
            draft.available_at_ns,
            draft.ingested_at_ns,
            draft.ingested_at_ns,
        )?;

        Ok(ListingEvent {
            event_id,
            revision: draft.revision,
            kind: draft.kind,
            instrument: draft.instrument,
            provider_id,
            alias: draft.alias,
            valid_from_ns: draft.valid_from_ns,
            valid_to_ns: draft.valid_to_ns,
            source_id,
            source_revision,
            pit,
            supersedes,
        })
    }

    /// Ledger-unique id.
    pub fn event_id(&self) -> &str {
        &self.event_id
    }

    /// Revision of the record this event installs.
    pub const fn revision(&self) -> u32 {
        self.revision
    }

    /// What happened.
    pub const fn kind(&self) -> EventKind {
        self.kind
    }

    /// Alias family of this row.
    pub const fn record_kind(&self) -> RecordKind {
        self.alias.record_kind()
    }

    /// Instrument the alias belongs to.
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

    /// Inclusive start of validity.
    pub const fn valid_from_ns(&self) -> i64 {
        self.valid_from_ns
    }

    /// Exclusive end of validity; `None` means still current.
    pub const fn valid_to_ns(&self) -> Option<i64> {
        self.valid_to_ns
    }

    /// Upstream source identity.
    pub fn source_id(&self) -> &str {
        &self.source_id
    }

    /// Upstream source revision.
    pub fn source_revision(&self) -> &str {
        &self.source_revision
    }

    /// The three stream clocks this ledger carries.
    pub const fn pit(&self) -> Pit4 {
        self.pit
    }

    /// Event this one replaces, when it is a correction.
    pub fn supersedes(&self) -> Option<&str> {
        self.supersedes.as_deref()
    }

    /// Lineage entry: `<source_id>@<source_revision>`.
    pub fn lineage(&self) -> String {
        format!("{}@{}", self.source_id, self.source_revision)
    }

    /// Whether this mapping was in force at `at_ns`.
    pub fn is_valid_at(&self, at_ns: i64) -> bool {
        at_ns >= self.valid_from_ns && self.valid_to_ns.is_none_or(|to| at_ns < to)
    }

    /// The wire / Arrow row this event is.
    pub fn to_wire(&self) -> ListingEventWire {
        ListingEventWire {
            event_id: self.event_id.clone(),
            revision: self.revision,
            kind: self.kind,
            record_kind: self.alias.record_kind(),
            instrument_id: self.instrument.as_str().to_string(),
            provider_id: self.provider_id.clone(),
            namespace: self.alias.namespace().to_string(),
            alias: self.alias.value().to_string(),
            valid_from_ns: self.valid_from_ns,
            valid_to_ns: self.valid_to_ns,
            source_id: self.source_id.clone(),
            source_revision: self.source_revision.clone(),
            occurred_at_ns: self.pit.occurred_at_ns(),
            available_at_ns: self.pit.available_at_ns(),
            ingested_at_ns: self.pit.ingested_at_ns(),
            supersedes: self.supersedes.clone(),
        }
    }

    /// Ledger order: the instant we received the event, then its revision, then
    /// its id.
    ///
    /// **Ingestion**, not occurrence: a correction can claim an earlier
    /// `occurred_at_ns` than the event it fixes, and replaying it first would
    /// apply the correction before the thing it corrects.
    ///
    /// `revision` sits between the two because two events can share an instant.
    /// When they also share a record key, the higher revision is the one that
    /// replaces the other, and installing it first would make the original look
    /// like a stale restatement of its own correction
    /// ([`SymbolError::StaleRevision`](crate::error::SymbolError::StaleRevision)).
    /// `event_id` breaks the remaining ties so the order is total and the same
    /// in every process.
    pub fn ledger_key(&self) -> (i64, u32, &str) {
        (self.pit.ingested_at_ns(), self.revision, &self.event_id)
    }
}

/// A contract string that is neither blank nor padded.
///
/// Both halves matter. Blank is refused because a nameless mapping resolves
/// nothing; padded is refused rather than trimmed because trimming is a silent
/// rewrite — the stored value would differ from the value the producer sent,
/// and `" AAPL"` and `"AAPL"` would collapse into one record without anyone
/// being told which spelling the ledger now holds.
fn exact(field: &'static str, value: &str) -> Result<String, SymbolError> {
    if value.is_empty() {
        return Err(SymbolError::field(field, "is blank"));
    }
    if value.trim().is_empty() {
        return Err(SymbolError::field(
            field,
            "is whitespace; a nameless mapping cannot resolve anything",
        ));
    }
    if value.trim() != value {
        return Err(SymbolError::field(
            field,
            format!(
                "{value:?} is padded; padding is refused rather than trimmed, because a trimmed \
                 value is not the value the producer sent"
            ),
        ));
    }
    Ok(value.to_string())
}
