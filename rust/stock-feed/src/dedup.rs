//! Event de-duplication (`plan/DAT.md`, IN-0053).
//!
//! One rule for live and replay: the same function, with no mode argument, so a
//! replayed tape cannot accept an event the live path dropped (or the reverse).
//!
//! Identity is `(source_id, semantic_kind, event_scope)` plus what the source
//! itself guarantees:
//!
//! * a source that stamps its events adds `(source_event_id, revision)` — the
//!   revision is part of the key, which is why a **late correction is not a
//!   duplicate**;
//! * a source that stamps nothing adds the fingerprint
//!   `sha256(domain, source_id, semantic_kind, event_scope, source_event_id,
//!   occurred_at_ns, payload_canonical)`.
//!
//! `event_scope` is the instrument the event is about. Two venues, two feeds or
//! two instruments can reuse one event id, and without the scope in the key one
//! of those events would vanish as a "duplicate".
//!
//! The fingerprint deliberately covers **when the event happened**, never when
//! we ingested it: [`EventRef`] has no ingest field at all, so re-feeding the
//! same event later cannot produce a new key. That is the whole point — a
//! replay must reach the same verdict as the live run.
//!
//! Three verdicts are not enough for an honest store, so there are four:
//!
//! * [`Verdict::Accept`] — first sighting;
//! * [`Verdict::Duplicate`] — same slot, nothing new;
//! * [`Verdict::Revision`] — a correction, either a higher `revision` on the
//!   same event id or an explicit `supersedes` link (DART 정정 `rcept`,
//!   SEC `10-K/A`);
//! * [`Verdict::Conflict`] — same identity, **different bytes**, and no
//!   revision marker to order them. The event is not dropped: both fingerprints
//!   and the instants are kept as evidence, because picking a silent winner is
//!   exactly the failure `CONFLICTED` exists to prevent (`STRATEGY.md` §9).
//!
//! Retention is per semantic class. Ledger-backed classes (`order`, `fill`,
//! `corporate_action`) keep TTL `0` = forever, matching ledger retention:
//! re-admitting a six-month-old fill would double-count it. Expiry happens only
//! inside [`DedupStore::evict_expired`], which reports how many entries it
//! removed — nothing disappears from this store without a count.
//!
//! A snapshot that will not parse is [`FeedError::DedupStoreCorrupt`]. Starting
//! empty instead would re-admit every event the store was holding back, so the
//! fallback does not exist.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::FeedError;
use crate::{IdScheme, advance_clock};

/// Semantic classes whose dedup entries must live as long as the ledger does.
/// A finite TTL on these is refused by [`DedupStore::new`] (IN-0053).
pub const LEDGER_RETENTION_CLASSES: [&str; 3] = ["order", "fill", "corporate_action"];

/// Snapshot format version written by [`DedupStore::snapshot`].
///
/// `2` adds [`IdScheme`]: a slot key carries the instrument id, so the same
/// snapshot read under the other spelling would suppress events for a security
/// it never saw and admit ones it did.
pub const SNAPSHOT_VERSION: u16 = 2;

/// How many distinct identity clashes the store keeps before it refuses more.
///
/// Reaching this means a provider is contradicting itself at scale. Overwriting
/// the oldest clash to make room would destroy exactly the record an operator
/// needs, so [`DedupStore::check`] returns
/// [`FeedError::ConflictEvidenceFull`] instead.
pub const MAX_CONFLICT_RECORDS: usize = 1_024;

/// Domain separator mixed into every fingerprint, so a hash from this crate
/// cannot be confused with one from another (the package hash, the plan
/// fingerprint, ...).
const FINGERPRINT_DOMAIN: &[u8] = b"stock-feed/dedup/v1";

/// The default TTL table: the three ledger-retention classes at `0` (forever).
///
/// Every other semantic class must be declared by the caller — this crate does
/// not invent a retention window for a class it has never been told about. The
/// declared TTL must also outlast the replay window, or a replay would accept
/// events the live run had suppressed.
pub fn default_ttl_by_class() -> BTreeMap<String, i64> {
    LEDGER_RETENTION_CLASSES
        .iter()
        .map(|class| ((*class).to_string(), 0_i64))
        .collect()
}

/// Borrowed view of an incoming event, exactly the fields the key needs.
///
/// There is no ingest timestamp here by design (IN-0053): the key must not
/// change because the same event arrived again later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventRef<'a> {
    /// Provider/stream identity (`kis_ws`, `dart`, `sec_edgar`, ...).
    pub source_id: &'a str,
    /// Identifier assigned by the source, when it assigns one.
    pub source_event_id: Option<&'a str>,
    /// Correction counter from the source. Only meaningful together with
    /// `source_event_id`.
    pub revision: Option<u32>,
    /// Identifier of an earlier event this one replaces (`정정공시` rcept,
    /// `10-K/A` → `10-K`). Requires `source_event_id`.
    pub supersedes: Option<&'a str>,
    /// Semantic class of the event; also the TTL class.
    pub semantic_kind: &'a str,
    /// Instrument the event is about, when it is about one. Part of the
    /// identity, so one event id reused across instruments does not collapse.
    pub instrument_id: Option<&'a str>,
    /// When the event happened at the source. Part of the fingerprint.
    pub occurred_at_ns: i64,
    /// Canonical byte encoding of the payload.
    pub payload_canonical: &'a [u8],
}

/// What the key is anchored on.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Identity {
    /// The source named the event, so corrections are observable.
    SourceEvent {
        /// Identifier as the source wrote it.
        source_event_id: String,
        /// Correction counter; `0` when the source sends none.
        revision: u32,
    },
    /// The source named nothing, so identity is the fingerprint itself.
    ContentFingerprint,
}

/// Untrusted on-the-wire shape of a [`DedupKey`]; only reachable through
/// `TryFrom`, so a blank id or a malformed fingerprint cannot be deserialized
/// straight into the store.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DedupKeyWire {
    source_id: String,
    semantic_kind: String,
    event_scope: Option<String>,
    identity: Identity,
    fingerprint_hex: String,
    supersedes: Option<String>,
}

/// Identity of one event for de-duplication purposes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "DedupKeyWire")]
pub struct DedupKey {
    source_id: String,
    semantic_kind: String,
    event_scope: Option<String>,
    identity: Identity,
    fingerprint_hex: String,
    supersedes: Option<String>,
}

impl TryFrom<DedupKeyWire> for DedupKey {
    type Error = FeedError;

    fn try_from(wire: DedupKeyWire) -> Result<DedupKey, FeedError> {
        if wire.source_id.trim().is_empty() {
            return Err(FeedError::BlankField("DedupKey::source_id"));
        }
        if wire.semantic_kind.trim().is_empty() {
            return Err(FeedError::BlankField("DedupKey::semantic_kind"));
        }
        if let Some(scope) = &wire.event_scope
            && scope.trim().is_empty()
        {
            return Err(FeedError::BlankField("DedupKey::event_scope"));
        }
        if !is_sha256_hex(&wire.fingerprint_hex) {
            return Err(FeedError::BlankField("DedupKey::fingerprint_hex"));
        }
        let own_event_id = match &wire.identity {
            Identity::SourceEvent {
                source_event_id, ..
            } => {
                if source_event_id.trim().is_empty() {
                    return Err(FeedError::BlankField("DedupKey::source_event_id"));
                }
                Some(source_event_id.clone())
            }
            Identity::ContentFingerprint => None,
        };
        if let Some(target) = &wire.supersedes {
            if target.trim().is_empty() {
                return Err(FeedError::BlankField("DedupKey::supersedes"));
            }
            match &own_event_id {
                None => {
                    return Err(FeedError::SupersedesWithoutEventId {
                        source_id: wire.source_id,
                    });
                }
                Some(own) if own == target => {
                    return Err(FeedError::SelfSupersedingEvent {
                        source_id: wire.source_id,
                        source_event_id: own.clone(),
                    });
                }
                Some(_) => {}
            }
        }
        Ok(DedupKey {
            source_id: wire.source_id,
            semantic_kind: wire.semantic_kind,
            event_scope: wire.event_scope,
            identity: wire.identity,
            fingerprint_hex: wire.fingerprint_hex,
            supersedes: wire.supersedes,
        })
    }
}

impl DedupKey {
    /// Derives the key from an event.
    ///
    /// Refuses, rather than guesses, the shapes that would silently lose
    /// information: a blank identifier, a `revision` without a
    /// `source_event_id` (a content fingerprint has no revision slot, so the
    /// correction would vanish), a `supersedes` without a `source_event_id`
    /// (a nameless link in the correction chain), an event superseding itself,
    /// and an empty canonical payload on a source that stamps nothing.
    pub fn from_event(event: &EventRef<'_>) -> Result<DedupKey, FeedError> {
        if event.source_id.trim().is_empty() {
            return Err(FeedError::BlankField("EventRef::source_id"));
        }
        if event.semantic_kind.trim().is_empty() {
            return Err(FeedError::BlankField("EventRef::semantic_kind"));
        }
        if let Some(instrument_id) = event.instrument_id
            && instrument_id.trim().is_empty()
        {
            return Err(FeedError::BlankField("EventRef::instrument_id"));
        }
        if let Some(supersedes) = event.supersedes {
            if supersedes.trim().is_empty() {
                return Err(FeedError::BlankField("EventRef::supersedes"));
            }
            match event.source_event_id {
                None => {
                    return Err(FeedError::SupersedesWithoutEventId {
                        source_id: event.source_id.to_string(),
                    });
                }
                Some(own) if own == supersedes => {
                    return Err(FeedError::SelfSupersedingEvent {
                        source_id: event.source_id.to_string(),
                        source_event_id: own.to_string(),
                    });
                }
                Some(_) => {}
            }
        }

        let identity = match event.source_event_id {
            Some(source_event_id) => {
                if source_event_id.trim().is_empty() {
                    return Err(FeedError::BlankField("EventRef::source_event_id"));
                }
                Identity::SourceEvent {
                    source_event_id: source_event_id.to_string(),
                    revision: event.revision.unwrap_or(0),
                }
            }
            None => {
                if event.revision.is_some() {
                    return Err(FeedError::RevisionWithoutEventId {
                        source_id: event.source_id.to_string(),
                        semantic_kind: event.semantic_kind.to_string(),
                    });
                }
                if event.payload_canonical.is_empty() {
                    return Err(FeedError::EmptyFingerprintPayload {
                        source_id: event.source_id.to_string(),
                        semantic_kind: event.semantic_kind.to_string(),
                    });
                }
                Identity::ContentFingerprint
            }
        };

        Ok(DedupKey {
            source_id: event.source_id.to_string(),
            semantic_kind: event.semantic_kind.to_string(),
            event_scope: event.instrument_id.map(str::to_string),
            identity,
            fingerprint_hex: fingerprint_hex(event),
            supersedes: event.supersedes.map(str::to_string),
        })
    }

    /// Provider/stream the event came from.
    pub fn source_id(&self) -> &str {
        &self.source_id
    }

    /// Semantic class, which is also the TTL class.
    pub fn semantic_kind(&self) -> &str {
        &self.semantic_kind
    }

    /// Instrument the event is about, when it is about one.
    pub fn event_scope(&self) -> Option<&str> {
        self.event_scope.as_deref()
    }

    /// What the key is anchored on.
    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    /// Correction counter, present only for source-stamped events.
    pub fn revision(&self) -> Option<u32> {
        match &self.identity {
            Identity::SourceEvent { revision, .. } => Some(*revision),
            Identity::ContentFingerprint => None,
        }
    }

    /// Identifier assigned by the source, if any.
    pub fn source_event_id(&self) -> Option<&str> {
        match &self.identity {
            Identity::SourceEvent {
                source_event_id, ..
            } => Some(source_event_id),
            Identity::ContentFingerprint => None,
        }
    }

    /// Event this one replaces, if the source declared a correction link.
    pub fn supersedes(&self) -> Option<&str> {
        self.supersedes.as_deref()
    }

    /// Lowercase hex sha256 over source, kind, scope, event id, `occurred_at_ns`
    /// and payload. Never covers ingest time.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint_hex
    }

    /// The entry slot this key occupies: the same event at any revision shares
    /// one slot, which is how a later revision is recognised as a correction
    /// instead of a new event.
    fn slot(&self) -> SlotKey {
        SlotKey {
            source_id: self.source_id.clone(),
            semantic_kind: self.semantic_kind.clone(),
            event_scope: self.event_scope.clone(),
            slot: match &self.identity {
                Identity::SourceEvent {
                    source_event_id, ..
                } => Slot::Event {
                    source_event_id: source_event_id.clone(),
                },
                Identity::ContentFingerprint => Slot::Content {
                    fingerprint_hex: self.fingerprint_hex.clone(),
                },
            },
        }
    }

    /// Slot of the event this key supersedes, if any. The correction must come
    /// from the same source, class and scope as the event it replaces.
    fn superseded_slot(&self) -> Option<SlotKey> {
        self.supersedes.as_ref().map(|target| SlotKey {
            source_id: self.source_id.clone(),
            semantic_kind: self.semantic_kind.clone(),
            event_scope: self.event_scope.clone(),
            slot: Slot::Event {
                source_event_id: target.clone(),
            },
        })
    }
}

/// Length-prefixed sha256 over the identifying fields of an event.
///
/// Every component is prefixed with a presence byte and its byte length, so no
/// two different field sets can produce the same preimage and an absent field
/// cannot be confused with an empty one.
fn fingerprint_hex(event: &EventRef<'_>) -> String {
    let mut hasher = Sha256::new();
    let mut absorb = |present: bool, bytes: &[u8]| {
        hasher.update([u8::from(present)]);
        hasher.update((bytes.len() as u64).to_be_bytes());
        hasher.update(bytes);
    };
    absorb(true, FINGERPRINT_DOMAIN);
    absorb(true, event.source_id.as_bytes());
    absorb(true, event.semantic_kind.as_bytes());
    absorb(
        event.instrument_id.is_some(),
        event.instrument_id.unwrap_or_default().as_bytes(),
    );
    absorb(
        event.source_event_id.is_some(),
        event.source_event_id.unwrap_or_default().as_bytes(),
    );
    absorb(true, &event.occurred_at_ns.to_be_bytes());
    absorb(true, event.payload_canonical);
    hex::encode(hasher.finalize())
}

/// Revision-independent half of a [`DedupKey`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
enum Slot {
    Event { source_event_id: String },
    Content { fingerprint_hex: String },
}

/// Store index: one entry per `(source, kind, scope, slot)`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SlotKey {
    source_id: String,
    semantic_kind: String,
    event_scope: Option<String>,
    slot: Slot,
}

feed_enum! {
    /// What the store did with a slot the last time it was touched.
    pub enum Disposition {
        /// First sighting; the event was handed on.
        Accepted => "ACCEPTED",
        /// Seen again with nothing new.
        Duplicate => "DUPLICATE",
        /// A correction arrived and replaced what the slot held.
        Revised => "REVISED",
        /// Two different payloads claim the same identity.
        Conflicted => "CONFLICTED",
        /// A later event declared that it replaces this one.
        Superseded => "SUPERSEDED",
    }
}

/// What the store remembers about one slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenEntry {
    /// Highest revision accepted so far; `None` for content fingerprints.
    pub max_revision: Option<u32>,
    /// Fingerprint of the payload currently attributed to this slot.
    pub fingerprint_hex: String,
    /// First time this slot was accepted.
    pub first_seen_ns: i64,
    /// Most recent sighting, including duplicates. TTL is measured from here,
    /// so a retransmit storm keeps its own guard alive.
    pub last_seen_ns: i64,
    /// Outcome of the most recent sighting.
    pub disposition: Disposition,
    /// Event that declared it replaces this one, if any.
    pub superseded_by: Option<String>,
}

/// Evidence that two different payloads claimed one identity.
///
/// One record per `(slot, previous fingerprint, current fingerprint)`: a
/// provider that repeats the same contradiction increments `count` instead of
/// filling the log.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConflictRecord {
    /// Key the contradicting payload produced.
    pub key: DedupKey,
    /// Fingerprint the store already held.
    pub previous_fingerprint: String,
    /// Fingerprint that arrived.
    pub current_fingerprint: String,
    /// How many times this exact contradiction was observed.
    pub count: u64,
    /// When it was first observed.
    pub first_observed_at_ns: i64,
    /// When it was last observed.
    pub last_observed_at_ns: i64,
}

/// What a correction was measured against.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RevisionOf {
    /// Same event id, higher revision counter.
    SameEvent {
        /// Highest revision accepted before this one.
        previous: u32,
        /// Revision that just arrived.
        current: u32,
    },
    /// A new event id that the source declared replaces an earlier one. There
    /// is no counter relating the two, so none is invented.
    Supersedes {
        /// Identifier of the event being replaced.
        superseded_event_id: String,
    },
}

/// Outcome of a dedup check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    /// First sighting of this slot. Process the event.
    Accept,
    /// Already seen, with nothing new. Drop it idempotently.
    Duplicate,
    /// A correction. Not a duplicate — process it and supersede what the
    /// earlier version said (IN-0053).
    Revision(RevisionOf),
    /// Same identity, different bytes, no revision marker to order them. The
    /// caller must resolve it (`CONFLICTED` in `STRATEGY.md` §9); the store
    /// keeps the evidence and drops nothing.
    Conflict {
        /// Fingerprint the store already held.
        previous_fingerprint: String,
        /// Fingerprint that arrived.
        current_fingerprint: String,
    },
}

impl Verdict {
    /// Stable contract string for logs and snapshots.
    pub const fn code(&self) -> &'static str {
        match self {
            Verdict::Accept => "ACCEPT",
            Verdict::Duplicate => "DUPLICATE",
            Verdict::Revision(_) => "REVISION",
            Verdict::Conflict { .. } => "CONFLICT",
        }
    }
}

/// Wire shape of a store snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DedupSnapshot {
    version: u16,
    id_scheme: IdScheme,
    ttl_by_class: BTreeMap<String, i64>,
    clock_ns: Option<i64>,
    entries: Vec<SnapshotRecord>,
    conflicts: Vec<ConflictRecord>,
}

/// One `(slot, entry)` pair on the wire. A JSON object cannot key on a struct,
/// so the map travels as a list and duplicate slots are a corruption.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotRecord {
    key: SlotKey,
    entry: SeenEntry,
}

/// De-duplication store shared by the live and replay paths.
#[derive(Clone, Debug)]
pub struct DedupStore {
    ttl_by_class: BTreeMap<String, i64>,
    id_scheme: IdScheme,
    seen: BTreeMap<SlotKey, SeenEntry>,
    conflicts: Vec<ConflictRecord>,
    clock: Option<i64>,
}

impl DedupStore {
    /// Builds a store from a per-class TTL table in nanoseconds, where `0`
    /// means "keep forever".
    ///
    /// The table is the registry of known classes: an event whose
    /// `semantic_kind` is absent from it is refused at [`DedupStore::check`]
    /// rather than given an invented retention. Start from
    /// [`default_ttl_by_class`] and add the classes the deployment carries.
    pub fn new(ttl_by_class: BTreeMap<String, i64>) -> Result<DedupStore, FeedError> {
        DedupStore::with_id_scheme(ttl_by_class, IdScheme::Raw)
    }

    /// [`DedupStore::new`] for a caller that has cut over to a different
    /// [`IdScheme`].
    ///
    /// The store does not interpret instrument ids, but every slot key carries
    /// one, so the scheme travels with the state instead of being assumed by
    /// whoever restores it.
    pub fn with_id_scheme(
        ttl_by_class: BTreeMap<String, i64>,
        id_scheme: IdScheme,
    ) -> Result<DedupStore, FeedError> {
        validate_ttl_table(&ttl_by_class)?;
        Ok(DedupStore {
            ttl_by_class,
            id_scheme,
            seen: BTreeMap::new(),
            conflicts: Vec::new(),
            clock: None,
        })
    }

    /// How the instrument ids in this store's slots are spelled.
    pub const fn id_scheme(&self) -> IdScheme {
        self.id_scheme
    }

    /// Latest actual dedup or sweep receipt; reading it never expires a slot.
    pub const fn clock_ns(&self) -> Option<i64> {
        self.clock
    }

    /// Per-class TTL table in nanoseconds (`0` = forever).
    pub fn ttl_by_class(&self) -> &BTreeMap<String, i64> {
        &self.ttl_by_class
    }

    /// Number of live entries.
    pub fn len(&self) -> usize {
        self.seen.len()
    }

    /// Whether the store holds nothing.
    pub fn is_empty(&self) -> bool {
        self.seen.is_empty()
    }

    /// Whether the slot behind `key` is already known, at any revision.
    pub fn contains_slot(&self, key: &DedupKey) -> bool {
        self.seen.contains_key(&key.slot())
    }

    /// What the store remembers about the slot behind `key`.
    pub fn entry(&self, key: &DedupKey) -> Option<&SeenEntry> {
        self.seen.get(&key.slot())
    }

    /// Every distinct identity clash observed so far, oldest first. Kept as
    /// evidence; nothing here was dropped.
    pub fn conflicts(&self) -> &[ConflictRecord] {
        &self.conflicts
    }

    /// Classifies one arrival and records it.
    ///
    /// Identical for live and replay: the verdict depends only on the store's
    /// contents and the key, never on which path called it. The class is
    /// checked before the clock moves, so a refused event leaves the store
    /// exactly as it was.
    pub fn check(&mut self, key: &DedupKey, now_ns: i64) -> Result<Verdict, FeedError> {
        if !self.ttl_by_class.contains_key(&key.semantic_kind) {
            return Err(FeedError::UnknownDedupClass(key.semantic_kind.clone()));
        }
        advance_clock(&mut self.clock, now_ns)?;

        let slot = key.slot();
        let Some(mut entry) = self.seen.get(&slot).cloned() else {
            return Ok(self.admit(key, slot, now_ns));
        };

        entry.last_seen_ns = now_ns;
        let verdict = match (entry.max_revision, key.revision()) {
            (Some(previous), Some(current)) if current > previous => {
                entry.max_revision = Some(current);
                entry.fingerprint_hex = key.fingerprint_hex.clone();
                entry.disposition = Disposition::Revised;
                Verdict::Revision(RevisionOf::SameEvent { previous, current })
            }
            // An older revision arriving late. Its bytes differ from the
            // correction that replaced it, and that is expected — the slot
            // already holds strictly more information.
            (Some(previous), Some(current)) if current < previous => {
                entry.disposition = Disposition::Duplicate;
                Verdict::Duplicate
            }
            // Same revision, or a content fingerprint: identical identity, so
            // the bytes must match too.
            (Some(_), Some(_)) | (None, None) => {
                if entry.fingerprint_hex == key.fingerprint_hex {
                    entry.disposition = Disposition::Duplicate;
                    Verdict::Duplicate
                } else {
                    entry.disposition = Disposition::Conflicted;
                    self.record_conflict(key, &entry.fingerprint_hex, now_ns)?;
                    Verdict::Conflict {
                        previous_fingerprint: entry.fingerprint_hex.clone(),
                        current_fingerprint: key.fingerprint_hex.clone(),
                    }
                }
            }
            // Fail-closed guard: an entry whose revision disagrees with its own
            // slot kind can only come from a snapshot that bypassed
            // `DedupStore::restore`.
            (stored, incoming) => {
                return Err(FeedError::DedupStoreCorrupt(format!(
                    "slot {slot:?} stores revision {stored:?} but the key carries {incoming:?}"
                )));
            }
        };
        self.seen.insert(slot, entry);
        Ok(verdict)
    }

    /// Records a slot seen for the first time and classifies it.
    fn admit(&mut self, key: &DedupKey, slot: SlotKey, now_ns: i64) -> Verdict {
        let superseded = key.superseded_slot();
        let disposition = if superseded.is_some() {
            Disposition::Revised
        } else {
            Disposition::Accepted
        };
        self.seen.insert(
            slot,
            SeenEntry {
                max_revision: key.revision(),
                fingerprint_hex: key.fingerprint_hex.clone(),
                first_seen_ns: now_ns,
                last_seen_ns: now_ns,
                disposition,
                superseded_by: None,
            },
        );

        // `DedupKey` construction guarantees that a key with `supersedes` also
        // carries its own `source_event_id`, so the triple matches together.
        match (superseded, key.supersedes(), key.source_event_id()) {
            (Some(target_slot), Some(target_id), Some(own_id)) => {
                // The link is declared by the source. It holds even if the
                // original never reached this store (started mid-stream, TTL
                // expired); we simply have nothing to mark in that case.
                if let Some(target) = self.seen.get_mut(&target_slot) {
                    target.superseded_by = Some(own_id.to_string());
                    target.disposition = Disposition::Superseded;
                }
                Verdict::Revision(RevisionOf::Supersedes {
                    superseded_event_id: target_id.to_string(),
                })
            }
            _ => Verdict::Accept,
        }
    }

    /// Merges one contradiction into the evidence log, or refuses when the log
    /// is full.
    fn record_conflict(
        &mut self,
        key: &DedupKey,
        previous_fingerprint: &str,
        now_ns: i64,
    ) -> Result<(), FeedError> {
        let slot = key.slot();
        let existing = self.conflicts.iter_mut().find(|record| {
            record.key.slot() == slot
                && record.previous_fingerprint == previous_fingerprint
                && record.current_fingerprint == key.fingerprint_hex
        });
        if let Some(record) = existing {
            record.count = record.count.saturating_add(1);
            record.last_observed_at_ns = now_ns;
            return Ok(());
        }
        if self.conflicts.len() >= MAX_CONFLICT_RECORDS {
            return Err(FeedError::ConflictEvidenceFull {
                capacity: MAX_CONFLICT_RECORDS,
            });
        }
        self.conflicts.push(ConflictRecord {
            key: key.clone(),
            previous_fingerprint: previous_fingerprint.to_string(),
            current_fingerprint: key.fingerprint_hex.clone(),
            count: 1,
            first_observed_at_ns: now_ns,
            last_observed_at_ns: now_ns,
        });
        Ok(())
    }

    /// Removes every entry whose class TTL has elapsed since it was last seen
    /// and returns how many were removed. An entry expires at
    /// `last_seen_ns + ttl_ns` exactly (`age >= ttl`); classes with TTL `0`
    /// never expire.
    ///
    /// This is the only path that deletes entries: `check` never quietly
    /// forgets anything.
    pub fn evict_expired(&mut self, now_ns: i64) -> Result<usize, FeedError> {
        advance_clock(&mut self.clock, now_ns)?;

        let mut expired: Vec<SlotKey> = Vec::new();
        for (slot, entry) in &self.seen {
            let ttl_ns = *self
                .ttl_by_class
                .get(&slot.semantic_kind)
                .ok_or_else(|| FeedError::UnknownDedupClass(slot.semantic_kind.clone()))?;
            if ttl_ns == 0 {
                continue;
            }
            let age_ns = now_ns
                .checked_sub(entry.last_seen_ns)
                .ok_or(FeedError::Overflow("dedup entry age"))?;
            if age_ns >= ttl_ns {
                expired.push(slot.clone());
            }
        }
        for slot in &expired {
            self.seen.remove(slot);
        }
        Ok(expired.len())
    }

    /// Serializes the whole store: TTL table, entries and conflict evidence.
    pub fn snapshot(&self) -> Result<Vec<u8>, FeedError> {
        let wire = DedupSnapshot {
            version: SNAPSHOT_VERSION,
            id_scheme: self.id_scheme,
            ttl_by_class: self.ttl_by_class.clone(),
            clock_ns: self.clock,
            entries: self
                .seen
                .iter()
                .map(|(key, entry)| SnapshotRecord {
                    key: key.clone(),
                    entry: entry.clone(),
                })
                .collect(),
            conflicts: self.conflicts.clone(),
        };
        serde_json::to_vec(&wire).map_err(|err| FeedError::SnapshotWriteFailed(err.to_string()))
    }

    /// Rebuilds a store from [`DedupStore::snapshot`] bytes.
    ///
    /// Every failure — unparseable JSON, an unknown field, an unknown version,
    /// an invalid TTL table, a duplicate slot, an entry that contradicts its
    /// slot kind, a class the table does not declare, a malformed fingerprint,
    /// reversed timestamps, a missing or rewound `clock_ns`, an oversized
    /// evidence log — is [`FeedError::DedupStoreCorrupt`]. There is
    /// deliberately no "start empty" path: that would re-admit everything the
    /// store was suppressing.
    pub fn restore(bytes: &[u8]) -> Result<DedupStore, FeedError> {
        DedupStore::restore_as(bytes, IdScheme::Raw)
    }

    /// [`DedupStore::restore`] for a caller running under `expected` ids.
    ///
    /// A snapshot written under the other scheme is
    /// [`FeedError::DedupStoreCorrupt`], not a re-read: the slots are keyed by
    /// instrument id, so reusing them would suppress events for a security the
    /// store never saw.
    pub fn restore_as(bytes: &[u8], expected: IdScheme) -> Result<DedupStore, FeedError> {
        let wire: DedupSnapshot = serde_json::from_slice(bytes)
            .map_err(|err| FeedError::DedupStoreCorrupt(err.to_string()))?;
        if wire.version != SNAPSHOT_VERSION {
            return Err(FeedError::DedupStoreCorrupt(format!(
                "snapshot version {} is not {SNAPSHOT_VERSION}",
                wire.version
            )));
        }
        if wire.id_scheme != expected {
            return Err(FeedError::DedupStoreCorrupt(format!(
                "snapshot holds {} instrument ids but this store runs on {};                  the same string names a different security under the other scheme",
                wire.id_scheme, expected
            )));
        }
        validate_ttl_table(&wire.ttl_by_class)
            .map_err(|err| FeedError::DedupStoreCorrupt(err.to_string()))?;
        if wire.conflicts.len() > MAX_CONFLICT_RECORDS {
            return Err(FeedError::DedupStoreCorrupt(format!(
                "{} conflict records exceed the {MAX_CONFLICT_RECORDS} cap",
                wire.conflicts.len()
            )));
        }

        let mut latest_observed_ns: Option<i64> = None;
        let mut seen: BTreeMap<SlotKey, SeenEntry> = BTreeMap::new();
        for record in wire.entries {
            let SnapshotRecord { key, entry } = record;
            if !wire.ttl_by_class.contains_key(&key.semantic_kind) {
                return Err(FeedError::DedupStoreCorrupt(format!(
                    "entry class {} is absent from the ttl table",
                    key.semantic_kind
                )));
            }
            if !is_sha256_hex(&entry.fingerprint_hex) {
                return Err(FeedError::DedupStoreCorrupt(format!(
                    "entry {:?} carries a malformed fingerprint",
                    key.slot
                )));
            }
            let kind_matches = match (&key.slot, entry.max_revision) {
                (Slot::Event { .. }, Some(_)) => true,
                (Slot::Content { fingerprint_hex }, None) => {
                    *fingerprint_hex == entry.fingerprint_hex
                }
                (Slot::Event { .. }, None) | (Slot::Content { .. }, Some(_)) => false,
            };
            if !kind_matches {
                return Err(FeedError::DedupStoreCorrupt(format!(
                    "entry {:?} disagrees with its slot kind",
                    key.slot
                )));
            }
            if entry.last_seen_ns < entry.first_seen_ns {
                return Err(FeedError::DedupStoreCorrupt(format!(
                    "entry {:?} was last seen before it was first seen",
                    key.slot
                )));
            }
            latest_observed_ns = latest_observed_ns.max(Some(entry.last_seen_ns));
            if seen.insert(key.clone(), entry).is_some() {
                return Err(FeedError::DedupStoreCorrupt(format!(
                    "slot {:?} appears twice",
                    key.slot
                )));
            }
        }
        for record in &wire.conflicts {
            if record.count == 0 || record.last_observed_at_ns < record.first_observed_at_ns {
                return Err(FeedError::DedupStoreCorrupt(
                    "conflict record contradicts itself".to_string(),
                ));
            }
            latest_observed_ns = latest_observed_ns.max(Some(record.last_observed_at_ns));
        }

        // State without the instant it was observed at cannot be aged.
        if let Some(latest) = latest_observed_ns {
            match wire.clock_ns {
                None => {
                    return Err(FeedError::DedupStoreCorrupt(
                        "clock_ns is required once the store holds state".to_string(),
                    ));
                }
                Some(clock_ns) if clock_ns < latest => {
                    return Err(FeedError::DedupStoreCorrupt(format!(
                        "clock_ns {clock_ns} predates the latest recorded instant {latest}"
                    )));
                }
                Some(_) => {}
            }
        }

        Ok(DedupStore {
            ttl_by_class: wire.ttl_by_class,
            id_scheme: wire.id_scheme,
            seen,
            conflicts: wire.conflicts,
            clock: wire.clock_ns,
        })
    }
}

/// Rejects a TTL table that cannot be honoured.
fn validate_ttl_table(ttl_by_class: &BTreeMap<String, i64>) -> Result<(), FeedError> {
    for (class, ttl_ns) in ttl_by_class {
        if class.trim().is_empty() {
            return Err(FeedError::BlankField("DedupStore ttl class"));
        }
        if *ttl_ns < 0 {
            return Err(FeedError::NegativeTtl {
                class: class.clone(),
                ttl_ns: *ttl_ns,
            });
        }
        if LEDGER_RETENTION_CLASSES.contains(&class.as_str()) && *ttl_ns != 0 {
            return Err(FeedError::LedgerClassTtlNotInfinite {
                class: class.clone(),
                ttl_ns: *ttl_ns,
            });
        }
    }
    Ok(())
}

/// Whether a string is a lowercase 64-character hex sha256 digest.
fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}
