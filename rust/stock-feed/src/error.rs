//! Single error type for the three feed kernels.
//!
//! Every variant is a refusal. None of them has a "use this instead" value:
//! a subscription that could not be granted, an event whose dedup class is
//! unknown, a delta that cannot be applied and a dedup store that will not
//! parse are all reported to the caller. The one thing this crate must never
//! do is continue as if the feed were intact — that is how a gap becomes a
//! silently wrong book and an evicted HOT symbol becomes a stale price that
//! still looks HEALTHY.

use stock_domain::error::DomainError;
use thiserror::Error;

/// Failure of a feed kernel. Never substituted by a default value.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FeedError {
    /// A `stock-domain` contract violation surfaced through this crate.
    #[error(transparent)]
    Domain(#[from] DomainError),

    /// `Allocator::new` was given a limit of zero, which can never subscribe.
    #[error("subscription limit must be at least 1")]
    InvalidLimit,

    /// A negative cooldown would let an evicted instrument re-enter in the past.
    #[error("cooldown_ns must not be negative: {0}")]
    InvalidCooldown(i64),

    /// A demand claimed zero wire subscriptions. Every instrument costs at
    /// least one, so a zero would let the allocator grant free capacity.
    #[error("{instrument_id} declared weight 0; a subscription costs at least 1 wire unit")]
    InvalidWeight {
        /// Instrument the demand names.
        instrument_id: String,
    },

    /// Two demands for one instrument disagree about how many wire
    /// subscriptions it costs. The cost is a property of the instrument and the
    /// venue, not of the caller, so the disagreement is a bug rather than
    /// something to resolve by taking the larger.
    #[error(
        "{instrument_id} is claimed with weight {first} and weight {second};          one instrument has one wire cost"
    )]
    ConflictingDemandWeight {
        /// Instrument the demands name.
        instrument_id: String,
        /// Weight seen first.
        first: u16,
        /// Weight that contradicted it.
        second: u16,
    },

    /// A non-positive staleness tolerance would mark every feed stale at once.
    #[error("stale_after_ns must be at least 1: {0}")]
    InvalidStaleAfter(i64),

    /// `now_ns` went backwards between calls. Cooldown windows, TTL expiry and
    /// staleness are all elapsed-time judgements, so a backwards clock makes
    /// them wrong rather than merely imprecise (`ARCHITECTURE.md` OPS-17
    /// monotonic clock).
    #[error("clock went backwards: now_ns {now_ns} precedes previous {previous_ns}")]
    ClockWentBackward {
        /// Instant supplied by this call.
        now_ns: i64,
        /// Latest instant this object had already observed.
        previous_ns: i64,
    },

    /// A demand claims to have been requested after the instant it is being
    /// allocated at, so its FIFO tie-break position is not knowable.
    #[error("demand for {instrument_id} was requested at {requested_at_ns}, after now_ns {now_ns}")]
    DemandFromFuture {
        /// Instrument the demand refers to.
        instrument_id: String,
        /// Instant carried by the demand.
        requested_at_ns: i64,
        /// Instant the allocation runs at.
        now_ns: i64,
    },

    /// A required identifier was present but empty or whitespace.
    #[error("field {0} must be non-blank")]
    BlankField(&'static str),

    /// An event without `source_event_id` carried a `revision`. The content
    /// fingerprint key has no revision slot, so honouring the field is
    /// impossible and ignoring it would silently drop a correction.
    #[error("revision requires source_event_id (source {source_id}, kind {semantic_kind})")]
    RevisionWithoutEventId {
        /// Declaring source.
        source_id: String,
        /// Semantic class of the event.
        semantic_kind: String,
    },

    /// A content-fingerprinted event had an empty canonical payload: every such
    /// event would hash alike and collapse into one key.
    #[error(
        "content fingerprint needs a non-empty payload (source {source_id}, kind {semantic_kind})"
    )]
    EmptyFingerprintPayload {
        /// Declaring source.
        source_id: String,
        /// Semantic class of the event.
        semantic_kind: String,
    },

    /// The event's semantic class has no TTL entry. A missing class is a
    /// registry gap, not a licence to pick a default retention.
    #[error("semantic kind {0} has no TTL class entry")]
    UnknownDedupClass(String),

    /// A TTL entry was negative (`0` means "keep forever", nothing below it).
    #[error("ttl for class {class} must be >= 0 (0 = forever): {ttl_ns}")]
    NegativeTtl {
        /// Semantic class.
        class: String,
        /// Refused value.
        ttl_ns: i64,
    },

    /// A ledger-retention class (order / fill / corporate action) was given a
    /// finite TTL. Those events must stay deduplicated for as long as the
    /// ledger keeps them (`plan/DAT.md` IN-0053).
    #[error("ledger class {class} must keep ttl 0 (forever), got {ttl_ns}")]
    LedgerClassTtlNotInfinite {
        /// Semantic class.
        class: String,
        /// Refused value.
        ttl_ns: i64,
    },

    /// An event declared `supersedes` without naming itself, so the correction
    /// chain would have a nameless link.
    #[error("supersedes requires source_event_id (source {source_id})")]
    SupersedesWithoutEventId {
        /// Declaring source.
        source_id: String,
    },

    /// An event declared that it supersedes itself.
    #[error("event {source_event_id} from {source_id} supersedes itself")]
    SelfSupersedingEvent {
        /// Declaring source.
        source_id: String,
        /// Identifier that appeared on both sides of the relation.
        source_event_id: String,
    },

    /// A dedup snapshot could not be parsed or violated its own invariants.
    /// The caller must repair or rebuild it; falling back to an empty store
    /// would re-admit every event it was holding back.
    #[error("dedup store snapshot is corrupt: {0}")]
    DedupStoreCorrupt(String),

    /// Sequence checkpoint violates its configuration, clocks or phase proof.
    #[error("sequence checkpoint is corrupt: {0}")]
    SequenceCheckpointCorrupt(String),

    /// An allocator snapshot could not be parsed or violated its own
    /// invariants. Restoring an empty allocator instead would drop every live
    /// subscription without reporting a single eviction.
    #[error("allocator snapshot is corrupt: {0}")]
    AllocatorStateCorrupt(String),

    /// The in-memory dedup store could not be serialized.
    #[error("dedup store snapshot could not be written: {0}")]
    SnapshotWriteFailed(String),

    /// A resync snapshot is older than the sequence already applied, so it
    /// would roll the book backwards.
    #[error("snapshot last_seq {snapshot_last_seq} is behind applied seq {applied_seq}")]
    StaleSnapshot {
        /// `last_seq_in_snapshot` offered by the caller.
        snapshot_last_seq: u64,
        /// Sequence the tracker has already applied.
        applied_seq: u64,
    },

    /// Snapshot revisions must not go backwards.
    #[error("snapshot revision went backwards: {received} after {previous}")]
    SnapshotRevisionBackward {
        /// Revision of the previous snapshot.
        previous: u64,
        /// Revision offered now.
        received: u64,
    },

    /// The out-of-order delta buffer hit its cap. Dropping the oldest buffered
    /// delta would hide the very gap the buffer exists to close, so the caller
    /// is told to tear down and resync instead.
    #[error("buffered delta capacity {capacity} exceeded; a snapshot resync is required")]
    BufferOverflow {
        /// Capacity that was exceeded.
        capacity: usize,
    },

    /// A buffer capacity of zero can hold no out-of-order delta at all.
    #[error("max_buffered must be at least 1: {0}")]
    InvalidBufferCapacity(usize),

    /// The conflict evidence log is full. Overwriting an older clash to make
    /// room would destroy the record the operator needs, so the caller is told
    /// instead.
    #[error("conflict evidence log is full at {capacity} distinct clashes")]
    ConflictEvidenceFull {
        /// Capacity that was reached.
        capacity: usize,
    },

    /// Integer arithmetic on nanosecond instants or sequence numbers left its
    /// range.
    #[error("arithmetic overflowed in {0}")]
    Overflow(&'static str),

    /// A contract string did not match any known variant.
    #[error("unknown contract code: {0}")]
    UnknownCode(String),
}
