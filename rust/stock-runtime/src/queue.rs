//! Bounded priority queues (`plan/impl/IMP-40-LIFECYCLE.md` §3,
//! `plan/OPS.md` OPS-15 "bounded backpressure", `IMP-CODE-RULES` §8).
//!
//! # The six classes and what happens when one is full
//!
//! | class | capacity | overload policy | can an event be discarded? |
//! |---|---|---|---|
//! | [`P0 safety`](PriorityClass::Safety) | [`CAPACITY_SAFETY`] | [`Backpressure`](OverloadPolicy::Backpressure) | no |
//! | [`P1 execution`](PriorityClass::Execution) | [`CAPACITY_EXECUTION`] | [`Backpressure`](OverloadPolicy::Backpressure) | no |
//! | [`P2 position`](PriorityClass::Position) | [`CAPACITY_POSITION`] | [`Backpressure`](OverloadPolicy::Backpressure) | no |
//! | [`P3 hot-market`](PriorityClass::HotMarket) | [`CAPACITY_HOT_MARKET`] | [`Coalesce`](OverloadPolicy::Coalesce) | yes — whichever of the two ticks is older, never a pinned revision |
//! | [`P4 scan`](PriorityClass::Scan) | [`CAPACITY_SCAN`] | [`Defer`](OverloadPolicy::Defer) | no — the deferred event is handed back |
//! | [`P5 research`](PriorityClass::Research) | — | — | no in-process queue at all |
//!
//! # Why P0~P2 cannot drop, structurally
//!
//! There is no constructor that takes an [`OverloadPolicy`].
//! [`BoundedQueue::for_class`] and [`BoundedQueue::with_capacity`] both derive
//! the policy from the class through the `const fn`
//! [`QueuePolicy::for_class`], so a safety, execution or position queue that
//! coalesces or defers cannot be built — not by configuration, not by a test
//! helper, not by a future caller. Capacity is tunable (OPS-15 ties queue bytes
//! to the resource budget); the policy is not.
//!
//! Every refusal hands the envelope back inside [`Overload`], so a caller that
//! hits backpressure still owns its event and can do what `IMP-40` §3 asks:
//! slow the producer down, or block new risk.
//!
//! # Coalescing is an overload behaviour, not a default
//!
//! A P3 queue with room keeps every tick. Only when admission would otherwise
//! overflow does it replace the entry with the same
//! [`CoalesceIdentity`] — `IMP-40` §3 "symbol/revision 기준 최신값 coalesce",
//! `OPS-15` "같은 symbol market delta 는 최신값 coalesce". This keeps full
//! fidelity under normal load and degrades only under pressure, which is the
//! same shape as the [`crate::pressure`] ladder.
//!
//! Coalescing keeps the **latest** value, and which of the two is latest is
//! decided rather than assumed from arrival order: `source_revision` first,
//! then the ordering key. A reconnect or an out-of-order delivery that presents
//! an older tick does not overwrite a newer queued one — the older tick is the
//! one that goes ([`Admit::Superseded`], counted in
//! [`QueueStats::stale_dropped`]). Without that comparison "최신값 coalesce"
//! would hold only when the network happened to deliver in order.
//!
//! The one thing coalescing may never touch is a revision a decision snapshot
//! is standing on (`IMP-40` §3 "decision snapshot 에 사용된 revision 은 보존").
//! Those are registered with [`BoundedQueue::pin_revision`]; a pinned entry is
//! never replaced and a *newer* incoming tick gets
//! [`BackpressureReason::PinnedRevision`] instead. A *stale* incoming tick is
//! discarded before the pin is consulted at all: it was never going to replace
//! anything.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::instrument::InstrumentId;
use stock_domain::time::OrderingKey;

use crate::error::RuntimeError;
use crate::event::{EngineEvent, SourceRevision};

/// P0 safety queue capacity (`IMP-40` §3).
pub const CAPACITY_SAFETY: usize = 256;
/// P1 execution queue capacity (`IMP-40` §3).
pub const CAPACITY_EXECUTION: usize = 1024;
/// P2 position queue capacity (`IMP-40` §3).
pub const CAPACITY_POSITION: usize = 2048;
/// P3 hot-market queue capacity (`IMP-40` §3).
pub const CAPACITY_HOT_MARKET: usize = 8192;
/// P4 scan queue capacity (`IMP-40` §3).
pub const CAPACITY_SCAN: usize = 4096;

/// The six scheduling classes of `IN-0021`, highest priority first.
///
/// The discriminant is the `u8` that
/// [`stock_domain::time::OrderingKey::priority_class`] carries, so the class an
/// envelope declares and the class it sorts by are the same number.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum PriorityClass {
    /// P0 — kill, capability degradation, operator break-glass.
    #[serde(rename = "P0_SAFETY")]
    Safety,
    /// P1 — broker/execution reports.
    #[serde(rename = "P1_EXECUTION")]
    Execution,
    /// P2 — position management, scenario revisions, timers.
    #[serde(rename = "P2_POSITION")]
    Position,
    /// P3 — hot market deltas.
    #[serde(rename = "P3_HOT_MARKET")]
    HotMarket,
    /// P4 — full scan / candidate production.
    #[serde(rename = "P4_SCAN")]
    Scan,
    /// P5 — research. Runs out of process (`IMP-40` §3).
    #[serde(rename = "P5_RESEARCH")]
    Research,
}

impl PriorityClass {
    /// Every class, highest priority first.
    pub const ALL: [PriorityClass; 6] = [
        PriorityClass::Safety,
        PriorityClass::Execution,
        PriorityClass::Position,
        PriorityClass::HotMarket,
        PriorityClass::Scan,
        PriorityClass::Research,
    ];

    /// The five classes that own an in-process queue, highest priority first.
    /// P5 is absent by design (`IMP-40` §3).
    pub const IN_PROCESS: [PriorityClass; 5] = [
        PriorityClass::Safety,
        PriorityClass::Execution,
        PriorityClass::Position,
        PriorityClass::HotMarket,
        PriorityClass::Scan,
    ];

    /// Number of classes.
    pub const COUNT: usize = 6;

    /// Position in [`PriorityClass::ALL`]; also the `OrderingKey` discriminant.
    pub const fn index(self) -> usize {
        self.as_u8() as usize
    }

    /// The `u8` [`stock_domain::time::OrderingKey`] carries.
    pub const fn as_u8(self) -> u8 {
        match self {
            PriorityClass::Safety => 0,
            PriorityClass::Execution => 1,
            PriorityClass::Position => 2,
            PriorityClass::HotMarket => 3,
            PriorityClass::Scan => 4,
            PriorityClass::Research => 5,
        }
    }

    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            PriorityClass::Safety => "P0_SAFETY",
            PriorityClass::Execution => "P1_EXECUTION",
            PriorityClass::Position => "P2_POSITION",
            PriorityClass::HotMarket => "P3_HOT_MARKET",
            PriorityClass::Scan => "P4_SCAN",
            PriorityClass::Research => "P5_RESEARCH",
        }
    }

    /// Parses a contract string. Unknown input is an error, never a default.
    pub fn from_code(code: &str) -> Result<PriorityClass, RuntimeError> {
        PriorityClass::ALL
            .into_iter()
            .find(|class| class.code() == code)
            .ok_or_else(|| RuntimeError::UnknownCode(code.to_string()))
    }
}

impl core::fmt::Display for PriorityClass {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// What a queue does when admission would exceed its bound.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum OverloadPolicy {
    /// Refuse and hand the envelope back. The caller slows the producer down or
    /// blocks new risk (`IMP-40` §3). Nothing is ever discarded.
    #[serde(rename = "BACKPRESSURE")]
    Backpressure,
    /// Replace the queued entry that has the same [`CoalesceIdentity`] with the
    /// newer one. The superseded entry is discarded; a pinned one never is.
    #[serde(rename = "COALESCE")]
    Coalesce,
    /// Evict the oldest queued entry and hand it back to the caller to retry.
    #[serde(rename = "DEFER")]
    Defer,
}

/// The bound and the overload behaviour of one class.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum QueuePolicy {
    /// A bounded in-process queue.
    InProcess {
        /// Maximum number of queued envelopes (`IMP-40` §3).
        capacity_messages: usize,
        /// What happens at the bound.
        overload: OverloadPolicy,
    },
    /// No in-process queue: P5 research runs as its own process/job.
    OutOfProcess,
}

impl QueuePolicy {
    /// The policy of a class. This is the only place the class → policy mapping
    /// exists, and it is a `const fn` with no configuration input, which is what
    /// makes "P0~P2 drop 금지" a property of the code rather than of a config
    /// file.
    pub const fn for_class(class: PriorityClass) -> QueuePolicy {
        match class {
            PriorityClass::Safety => QueuePolicy::InProcess {
                capacity_messages: CAPACITY_SAFETY,
                overload: OverloadPolicy::Backpressure,
            },
            PriorityClass::Execution => QueuePolicy::InProcess {
                capacity_messages: CAPACITY_EXECUTION,
                overload: OverloadPolicy::Backpressure,
            },
            PriorityClass::Position => QueuePolicy::InProcess {
                capacity_messages: CAPACITY_POSITION,
                overload: OverloadPolicy::Backpressure,
            },
            PriorityClass::HotMarket => QueuePolicy::InProcess {
                capacity_messages: CAPACITY_HOT_MARKET,
                overload: OverloadPolicy::Coalesce,
            },
            PriorityClass::Scan => QueuePolicy::InProcess {
                capacity_messages: CAPACITY_SCAN,
                overload: OverloadPolicy::Defer,
            },
            PriorityClass::Research => QueuePolicy::OutOfProcess,
        }
    }

    /// The overload behaviour, or `None` for an out-of-process class.
    pub const fn overload(self) -> Option<OverloadPolicy> {
        match self {
            QueuePolicy::InProcess { overload, .. } => Some(overload),
            QueuePolicy::OutOfProcess => None,
        }
    }

    /// Whether this policy has any code path that discards an event.
    pub const fn may_discard(self) -> bool {
        matches!(
            self,
            QueuePolicy::InProcess {
                overload: OverloadPolicy::Coalesce,
                ..
            }
        )
    }
}

/// What makes two market updates "the same update", for coalescing.
///
/// `IMP-40` §3 keys it on symbol; the free-form `key` narrows that to one
/// stream per instrument (`QUOTE`, `TRADE`, `BOOK`, `BAR_1S`, …) so a book
/// update never supersedes a trade print.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CoalesceIdentity {
    instrument: InstrumentId,
    key: String,
}

impl CoalesceIdentity {
    /// Rejects a blank stream key.
    pub fn new(instrument: InstrumentId, key: impl Into<String>) -> Result<Self, RuntimeError> {
        let key = key.into();
        if key.trim().is_empty() {
            return Err(RuntimeError::invalid("CoalesceIdentity.key", "blank"));
        }
        Ok(CoalesceIdentity { instrument, key })
    }

    /// The instrument this stream belongs to.
    pub fn instrument(&self) -> &InstrumentId {
        &self.instrument
    }

    /// The stream key.
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl Ord for CoalesceIdentity {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.instrument
            .as_str()
            .cmp(other.instrument.as_str())
            .then_with(|| self.key.cmp(&other.key))
    }
}

impl PartialOrd for CoalesceIdentity {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// The `(instrument, revision)` pairs a decision snapshot is standing on.
///
/// `IMP-40` §3: a market update may be coalesced away *unless* a decision was
/// taken against that revision. Pinning is per instrument as well as per
/// revision because a revision counter from one source says nothing about
/// another instrument's stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PinnedRevisions(BTreeSet<(String, u64)>);

impl PinnedRevisions {
    /// An empty pin set.
    pub fn new() -> PinnedRevisions {
        PinnedRevisions(BTreeSet::new())
    }

    /// Registers a revision a decision snapshot used. Idempotent.
    pub fn pin(&mut self, instrument: &InstrumentId, revision: SourceRevision) {
        self.0
            .insert((instrument.as_str().to_string(), revision.get()));
    }

    /// Releases a pin once the decision it backed is complete.
    /// Returns whether the pin existed.
    pub fn release(&mut self, instrument: &InstrumentId, revision: SourceRevision) -> bool {
        self.0
            .remove(&(instrument.as_str().to_string(), revision.get()))
    }

    /// Whether this pair is pinned.
    pub fn contains(&self, instrument: &InstrumentId, revision: SourceRevision) -> bool {
        self.0
            .contains(&(instrument.as_str().to_string(), revision.get()))
    }

    /// Number of pinned pairs.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether nothing is pinned.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// Which kind of collision an [`Overload::Duplicate`] was.
///
/// Both are refused — the queue holds one entry per ordering key either way —
/// but they mean different things to the caller: a replay is what a restart
/// re-reading its own tape looks like, while an ambiguity is a producer that
/// issued two distinct events at one causal position and needs to be escalated,
/// not retried.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum DuplicateKind {
    /// Same ordering key, same event id: the identical event, seen twice.
    #[serde(rename = "REPLAY")]
    Replay,
    /// Same ordering key, different event id: two distinct events claiming one
    /// causal position.
    #[serde(rename = "AMBIGUOUS")]
    Ambiguous,
}

impl DuplicateKind {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            DuplicateKind::Replay => "REPLAY",
            DuplicateKind::Ambiguous => "AMBIGUOUS",
        }
    }
}

impl core::fmt::Display for DuplicateKind {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// Why an admission was refused with backpressure.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum BackpressureReason {
    /// The message bound is reached and the policy may not discard.
    #[serde(rename = "QUEUE_FULL")]
    QueueFull,
    /// The byte budget would be exceeded.
    #[serde(rename = "BYTE_BUDGET")]
    ByteBudget,
    /// This single envelope is larger than the whole byte budget, so no amount
    /// of draining will ever admit it. Reported separately because retrying is
    /// pointless: the producer must split or shrink the payload.
    #[serde(rename = "OVERSIZED")]
    Oversized,
    /// The only entry that could have been coalesced away is standing under a
    /// decision snapshot (`IMP-40` §3).
    #[serde(rename = "PINNED_REVISION")]
    PinnedRevision,
}

impl BackpressureReason {
    /// Stable contract string.
    pub const fn code(self) -> &'static str {
        match self {
            BackpressureReason::QueueFull => "QUEUE_FULL",
            BackpressureReason::ByteBudget => "BYTE_BUDGET",
            BackpressureReason::Oversized => "OVERSIZED",
            BackpressureReason::PinnedRevision => "PINNED_REVISION",
        }
    }
}

impl core::fmt::Display for BackpressureReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

/// A successful admission.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admit<P> {
    /// Queued as a new entry.
    Queued,
    /// Queued by replacing the entry with the same [`CoalesceIdentity`]. The
    /// superseded market tick is discarded — that is the point of coalescing —
    /// and counted in both [`QueueStats::coalesced`] and [`QueueStats::dropped`].
    Coalesced,
    /// Not queued: the queue already holds a **newer** value for this
    /// [`CoalesceIdentity`], so the incoming tick is the one discarded
    /// ([`QueueStats::stale_dropped`]).
    ///
    /// An `Ok` outcome, not a refusal. There is nothing for the caller to retry
    /// and nothing to escalate: what it wanted — the latest value being in the
    /// queue — is already true.
    Superseded,
    /// Queued after evicting the oldest scan entry, which is handed back here
    /// so the caller can retry it later. Nothing is lost.
    Deferred(EngineEvent<P>),
}

/// A refused admission. Every variant carries the envelope back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Overload<P> {
    /// The caller must apply producer backpressure or block new risk.
    Backpressure {
        /// The refused envelope, unchanged.
        event: EngineEvent<P>,
        /// Why.
        reason: BackpressureReason,
    },
    /// P4 only: the incoming scan event was itself the oldest, so evicting
    /// anything for it would have been pointless. The queue is unchanged and
    /// the caller retries later.
    Deferred {
        /// The refused envelope, unchanged.
        event: EngineEvent<P>,
    },
    /// An envelope with this exact [`OrderingKey`] is already queued.
    ///
    /// Refused rather than merged or re-sorted. `IN-0021` freezes the
    /// same-priority order to the ordering key alone, so a second event at one
    /// causal position has no defined place: ordering it by anything else —
    /// arrival, event id — would invent the second scheduler axis the contract
    /// forbids, and would let an upstream duplicate or replay through as two
    /// ordinary events.
    Duplicate {
        /// The refused envelope, unchanged.
        event: EngineEvent<P>,
        /// Whether the queued envelope is the same event
        /// ([`DuplicateKind::Replay`]) or a different one
        /// ([`DuplicateKind::Ambiguous`]).
        kind: DuplicateKind,
    },
    /// The envelope's class is not this queue's class.
    WrongClass {
        /// The refused envelope, unchanged.
        event: EngineEvent<P>,
        /// The class this queue serves.
        expected: PriorityClass,
    },
    /// P5 research has no in-process queue (`IMP-40` §3).
    OutOfProcess {
        /// The refused envelope, unchanged.
        event: EngineEvent<P>,
    },
}

impl<P> Overload<P> {
    /// The refused envelope.
    pub fn event(&self) -> &EngineEvent<P> {
        match self {
            Overload::Backpressure { event, .. }
            | Overload::Deferred { event }
            | Overload::Duplicate { event, .. }
            | Overload::WrongClass { event, .. }
            | Overload::OutOfProcess { event } => event,
        }
    }

    /// Takes the refused envelope back.
    pub fn into_event(self) -> EngineEvent<P> {
        match self {
            Overload::Backpressure { event, .. }
            | Overload::Deferred { event }
            | Overload::Duplicate { event, .. }
            | Overload::WrongClass { event, .. }
            | Overload::OutOfProcess { event } => event,
        }
    }
}

/// The OPS-15 queue metrics: depth, high-water, drop, coalesce.
///
/// [`QueueStats::dropped`] counts envelopes the queue removed from its own
/// custody without handing them either to a consumer ([`BoundedQueue::pop`]) or
/// back to the caller. Only [`OverloadPolicy::Coalesce`] has such a path, so on
/// a P0/P1/P2 queue the counter is structurally zero — there is no API that can
/// raise it. It splits exactly two ways, and the split is what an operator
/// needs in order to read a reconnect storm:
/// `dropped == coalesced + stale_dropped`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct QueueStats {
    /// Envelopes currently queued.
    pub depth: usize,
    /// Highest `depth` ever observed.
    pub high_water: usize,
    /// Bytes currently queued (as declared by the producer at push time).
    pub bytes_depth: u64,
    /// Highest `bytes_depth` ever observed.
    pub bytes_high_water: u64,
    /// Envelopes discarded by the queue, from either coalesce path. Non-zero
    /// only under [`OverloadPolicy::Coalesce`].
    pub dropped: u64,
    /// Admissions that replaced an older queued entry with a newer one.
    pub coalesced: u64,
    /// Incoming ticks discarded because the queue already held a newer value
    /// for the same [`CoalesceIdentity`] — out-of-order or reconnect delivery.
    /// P3 only: no other class has a code path that can raise it.
    pub stale_dropped: u64,
    /// Envelopes handed back for the caller to retry under
    /// [`OverloadPolicy::Defer`] — whether the evicted one or the incoming one.
    pub deferred: u64,
    /// Admissions refused with [`Overload::Backpressure`].
    pub backpressured: u64,
    /// Admissions refused because the sequence key was already queued.
    pub duplicate: u64,
}

/// Whether `incoming` is a fresher value than `queued` for one coalesce
/// identity.
///
/// `IMP-40` §3 keys freshness on "symbol/revision", so the source revision
/// decides first and the ordering key breaks a tie — two ticks at one revision
/// are still causally ordered. Arrival order is deliberately not consulted:
/// that is precisely what a reconnect scrambles.
///
/// Equality is unreachable from the admission path: an identical ordering key
/// is refused as [`Overload::Duplicate`] before coalescing is considered.
fn is_fresher(
    incoming: (SourceRevision, &OrderingKey),
    queued: (SourceRevision, &OrderingKey),
) -> bool {
    match incoming.0.cmp(&queued.0) {
        core::cmp::Ordering::Greater => true,
        core::cmp::Ordering::Less => false,
        core::cmp::Ordering::Equal => incoming.1 > queued.1,
    }
}

struct Entry<P> {
    event: EngineEvent<P>,
    bytes: u64,
    coalesce: Option<CoalesceIdentity>,
}

/// One bounded, deterministically ordered queue.
///
/// Entries are kept in a `BTreeMap` keyed by [`OrderingKey`], so [`pop`] always
/// returns the minimum ordering key regardless of the order things were pushed
/// in, and a second entry at one ordering key cannot exist at all. That, and
/// nothing else, is what makes "같은 priority 내부 ordering 은 OrderingKey 로만
/// 결정" true (`IN-0021`).
///
/// [`pop`]: BoundedQueue::pop
pub struct BoundedQueue<P> {
    class: PriorityClass,
    capacity_messages: usize,
    capacity_bytes: Option<u64>,
    overload: OverloadPolicy,
    items: BTreeMap<OrderingKey, Entry<P>>,
    coalesce_index: BTreeMap<CoalesceIdentity, OrderingKey>,
    pinned: PinnedRevisions,
    stats: QueueStats,
}

impl<P> BoundedQueue<P> {
    /// Builds the queue for `class` with the capacity `IMP-40` §3 declares.
    ///
    /// Fails for [`PriorityClass::Research`], which has no in-process queue.
    pub fn for_class(class: PriorityClass) -> Result<BoundedQueue<P>, RuntimeError> {
        match QueuePolicy::for_class(class) {
            QueuePolicy::InProcess {
                capacity_messages,
                overload,
            } => Ok(BoundedQueue {
                class,
                capacity_messages,
                capacity_bytes: None,
                overload,
                items: BTreeMap::new(),
                coalesce_index: BTreeMap::new(),
                pinned: PinnedRevisions::new(),
                stats: QueueStats::default(),
            }),
            QueuePolicy::OutOfProcess => Err(RuntimeError::OutOfProcess(class.code())),
        }
    }

    /// Builds the queue for `class` with a tuned bound (OPS-15 ties queue bytes
    /// to the resource budget). The overload policy still comes from the class
    /// and cannot be chosen here.
    ///
    /// A capacity of zero — messages or bytes — is refused: a queue that can
    /// never admit anything is a silent outage, not a configuration.
    pub fn with_capacity(
        class: PriorityClass,
        capacity_messages: usize,
        capacity_bytes: Option<u64>,
    ) -> Result<BoundedQueue<P>, RuntimeError> {
        if capacity_messages == 0 {
            return Err(RuntimeError::invalid(
                "BoundedQueue.capacity_messages",
                "must be greater than zero",
            ));
        }
        if capacity_bytes == Some(0) {
            return Err(RuntimeError::invalid(
                "BoundedQueue.capacity_bytes",
                "must be greater than zero when set",
            ));
        }
        let mut queue = BoundedQueue::for_class(class)?;
        queue.capacity_messages = capacity_messages;
        queue.capacity_bytes = capacity_bytes;
        Ok(queue)
    }

    /// The class this queue serves.
    pub const fn class(&self) -> PriorityClass {
        self.class
    }

    /// The effective policy, including any tuned capacity.
    pub const fn policy(&self) -> QueuePolicy {
        QueuePolicy::InProcess {
            capacity_messages: self.capacity_messages,
            overload: self.overload,
        }
    }

    /// The byte budget, if one is set.
    pub const fn capacity_bytes(&self) -> Option<u64> {
        self.capacity_bytes
    }

    /// Current metrics.
    pub const fn stats(&self) -> QueueStats {
        self.stats
    }

    /// Envelopes currently queued.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the queue is empty.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The envelope [`BoundedQueue::pop`] would return next.
    pub fn peek(&self) -> Option<&EngineEvent<P>> {
        self.items.first_key_value().map(|(_, entry)| &entry.event)
    }

    /// Registers a revision a decision snapshot is standing on, so coalescing
    /// may not replace it (`IMP-40` §3).
    pub fn pin_revision(&mut self, instrument: &InstrumentId, revision: SourceRevision) {
        self.pinned.pin(instrument, revision);
    }

    /// Releases a pin. Returns whether it existed.
    pub fn release_revision(
        &mut self,
        instrument: &InstrumentId,
        revision: SourceRevision,
    ) -> bool {
        self.pinned.release(instrument, revision)
    }

    /// The pinned `(instrument, revision)` pairs.
    pub const fn pinned(&self) -> &PinnedRevisions {
        &self.pinned
    }

    /// Admits an envelope that cannot be coalesced.
    ///
    /// `bytes` is the producer's declared size of the payload; it feeds the
    /// byte budget and the OPS-15 byte metrics. Pass `0` when the caller does
    /// not track payload size.
    pub fn push(&mut self, event: EngineEvent<P>, bytes: u64) -> Result<Admit<P>, Overload<P>> {
        self.admit(event, bytes, None)
    }

    /// Admits an envelope that may supersede an earlier one with the same
    /// identity.
    ///
    /// The identity is used **only** by a [`OverloadPolicy::Coalesce`] queue and
    /// only when the queue is at its bound. On any other class this behaves
    /// exactly like [`BoundedQueue::push`] — which is the negative control for
    /// "P0~P2 는 drop 하지 않는다": handing a safety queue a coalesce identity
    /// does not give it a discard path.
    pub fn push_coalescible(
        &mut self,
        event: EngineEvent<P>,
        bytes: u64,
        identity: CoalesceIdentity,
    ) -> Result<Admit<P>, Overload<P>> {
        self.admit(event, bytes, Some(identity))
    }

    /// Removes and returns the minimum `(OrderingKey, EventId)`.
    pub fn pop(&mut self) -> Option<EngineEvent<P>> {
        let (key, entry) = self.items.pop_first()?;
        self.stats.depth = self.items.len();
        self.stats.bytes_depth = self.stats.bytes_depth.saturating_sub(entry.bytes);
        self.forget_coalesce(entry.coalesce.as_ref(), &key);
        Some(entry.event)
    }

    fn admit(
        &mut self,
        event: EngineEvent<P>,
        bytes: u64,
        identity: Option<CoalesceIdentity>,
    ) -> Result<Admit<P>, Overload<P>> {
        if event.priority_class() != self.class {
            return Err(Overload::WrongClass {
                event,
                expected: self.class,
            });
        }
        let key = event.ordering().clone();
        if let Some(queued) = self.items.get(&key) {
            let kind = if queued.event.event_id() == event.event_id() {
                DuplicateKind::Replay
            } else {
                DuplicateKind::Ambiguous
            };
            self.stats.duplicate += 1;
            return Err(Overload::Duplicate { event, kind });
        }
        if let Some(budget) = self.capacity_bytes
            && bytes > budget
        {
            return Err(self.backpressure(event, BackpressureReason::Oversized));
        }
        if self.fits(bytes, 0, false) {
            self.insert(key, event, bytes, identity);
            return Ok(Admit::Queued);
        }
        match self.overload {
            OverloadPolicy::Backpressure => Err(self.backpressure(event, self.bound_reason())),
            OverloadPolicy::Coalesce => self.admit_by_coalesce(key, event, bytes, identity),
            OverloadPolicy::Defer => self.admit_by_defer(key, event, bytes, identity),
        }
    }

    fn admit_by_coalesce(
        &mut self,
        key: OrderingKey,
        event: EngineEvent<P>,
        bytes: u64,
        identity: Option<CoalesceIdentity>,
    ) -> Result<Admit<P>, Overload<P>> {
        let Some(identity) = identity else {
            return Err(self.backpressure(event, self.bound_reason()));
        };
        let Some(victim_key) = self.coalesce_index.get(&identity).cloned() else {
            return Err(self.backpressure(event, self.bound_reason()));
        };
        let Some((victim_revision, freed)) = self
            .items
            .get(&victim_key)
            .map(|victim| (victim.event.source_revision(), victim.bytes))
        else {
            return Err(self.backpressure(event, self.bound_reason()));
        };
        // "최신값 coalesce" (OPS-15, `IMP-40` §3): the queued value gives way to
        // a newer one and to nothing else. A reconnect that replays an older
        // tick would otherwise regress the queue to a stale fact and hand it to
        // the runtime as the current one.
        if !is_fresher(
            (event.source_revision(), &key),
            (victim_revision, &victim_key),
        ) {
            self.stats.stale_dropped += 1;
            self.stats.dropped += 1;
            return Ok(Admit::Superseded);
        }
        if self.pinned.contains(identity.instrument(), victim_revision) {
            return Err(self.backpressure(event, BackpressureReason::PinnedRevision));
        }
        if !self.fits(bytes, freed, true) {
            return Err(self.backpressure(event, BackpressureReason::ByteBudget));
        }
        if self.remove(&victim_key).is_none() {
            return Err(self.backpressure(event, BackpressureReason::QueueFull));
        }
        self.stats.dropped += 1;
        self.stats.coalesced += 1;
        self.insert(key, event, bytes, Some(identity));
        Ok(Admit::Coalesced)
    }

    fn admit_by_defer(
        &mut self,
        key: OrderingKey,
        event: EngineEvent<P>,
        bytes: u64,
        identity: Option<CoalesceIdentity>,
    ) -> Result<Admit<P>, Overload<P>> {
        let Some((oldest_key, freed)) = self
            .items
            .first_key_value()
            .map(|(oldest_key, oldest)| (oldest_key.clone(), oldest.bytes))
        else {
            // Nothing queued yet the bound is already hit: the envelope alone
            // exceeds the byte budget.
            return Err(self.backpressure(event, BackpressureReason::ByteBudget));
        };
        if key < oldest_key {
            // The incoming scan is itself the stalest work. Evicting anything
            // for it would replace fresher work with older work, so it is the
            // one that waits.
            self.stats.deferred += 1;
            return Err(Overload::Deferred { event });
        }
        if !self.fits(bytes, freed, true) {
            return Err(self.backpressure(event, BackpressureReason::ByteBudget));
        }
        let Some(evicted) = self.remove(&oldest_key) else {
            return Err(self.backpressure(event, BackpressureReason::QueueFull));
        };
        self.insert(key, event, bytes, identity);
        self.stats.deferred += 1;
        Ok(Admit::Deferred(evicted.event))
    }

    /// Whether `bytes` more fits once `freed_bytes` and, when `freed_slot`, one
    /// message slot are released.
    fn fits(&self, bytes: u64, freed_bytes: u64, freed_slot: bool) -> bool {
        let slots_used = if freed_slot {
            self.items.len().saturating_sub(1)
        } else {
            self.items.len()
        };
        if slots_used >= self.capacity_messages {
            return false;
        }
        match self.capacity_bytes {
            Some(budget) => {
                let used = self.stats.bytes_depth.saturating_sub(freed_bytes);
                used.saturating_add(bytes) <= budget
            }
            None => true,
        }
    }

    /// Which bound was hit, for the backpressure reason.
    fn bound_reason(&self) -> BackpressureReason {
        if self.items.len() >= self.capacity_messages {
            BackpressureReason::QueueFull
        } else {
            BackpressureReason::ByteBudget
        }
    }

    fn backpressure(&mut self, event: EngineEvent<P>, reason: BackpressureReason) -> Overload<P> {
        self.stats.backpressured += 1;
        Overload::Backpressure { event, reason }
    }

    fn insert(
        &mut self,
        key: OrderingKey,
        event: EngineEvent<P>,
        bytes: u64,
        identity: Option<CoalesceIdentity>,
    ) {
        if let Some(identity) = identity.as_ref() {
            // The index names the entry a later tick would supersede, so it has
            // to name the freshest one. If an older tick was queued alongside
            // (there was room, so nothing had to give way) it must not become
            // the victim and push the fresher value out.
            let indexed = self.coalesce_index.get(identity).cloned();
            let supersedes = match indexed {
                Some(indexed_key) => match self.items.get(&indexed_key) {
                    Some(entry) => is_fresher(
                        (event.source_revision(), &key),
                        (entry.event.source_revision(), &indexed_key),
                    ),
                    None => true,
                },
                None => true,
            };
            if supersedes {
                self.coalesce_index.insert(identity.clone(), key.clone());
            }
        }
        self.items.insert(
            key,
            Entry {
                event,
                bytes,
                coalesce: identity,
            },
        );
        self.stats.depth = self.items.len();
        self.stats.bytes_depth = self.stats.bytes_depth.saturating_add(bytes);
        self.stats.high_water = self.stats.high_water.max(self.stats.depth);
        self.stats.bytes_high_water = self.stats.bytes_high_water.max(self.stats.bytes_depth);
    }

    fn remove(&mut self, key: &OrderingKey) -> Option<Entry<P>> {
        let entry = self.items.remove(key)?;
        self.stats.depth = self.items.len();
        self.stats.bytes_depth = self.stats.bytes_depth.saturating_sub(entry.bytes);
        self.forget_coalesce(entry.coalesce.as_ref(), key);
        Some(entry)
    }

    /// Drops the coalesce index entry, but only while it still points at the
    /// key being removed — a newer entry may already own that identity.
    fn forget_coalesce(&mut self, identity: Option<&CoalesceIdentity>, key: &OrderingKey) {
        if let Some(identity) = identity
            && self.coalesce_index.get(identity) == Some(key)
        {
            self.coalesce_index.remove(identity);
        }
    }
}
