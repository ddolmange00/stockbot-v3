//! HOT subscription allocation (`plan/S8.md` §E, IN-0065).
//!
//! The KIS websocket grants a small, fixed number of concurrent subscriptions
//! per app key, while the engine can want many more. This kernel decides, at
//! one instant, which instruments hold that scarce capacity.
//!
//! # The limit is counted in wire subscriptions, not instruments
//!
//! A provider caps **subscriptions**, and one instrument is rarely one
//! subscription: a KR instrument needs `H0STCNT0` + `H0NXCNT0` + `H0STASP0`
//! (three), a US one needs the `D` and `R` overseas feeds (two). Counting
//! instruments against a subscription cap therefore over-commits the connection
//! by 2-3x and the excess is discovered as a provider refusal, after capital is
//! already unwatched. Every [`Demand`] carries the [`weight`](Demand::weight) —
//! the wire cost of that instrument — and [`Allocator::new`]'s `limit`,
//! [`CapacityBreach`] and the cooldown/eviction bookkeeping are all in those
//! same units. A caller whose instruments each cost one wire subscription
//! passes `weight: 1` and gets the previous behaviour exactly.
//!
//! Rules it enforces, all from IN-0065:
//!
//! * priority is `OPEN_POSITION > PENDING_ORDER > ENTRY_NEAR_CANDIDATE >
//!   ON_DEMAND_UI > SETUP_WATCH` — the temperature model of `ARCHITECTURE.md`
//!   §6, where HOT means held, order-pending or near an entry line. Every
//!   candidate is one claim class (FIX-1021 §2-5, 정민님 2026-10-21): the
//!   entry is a limit resting at `E`, so what decides which candidate the
//!   socket carries is how near its price is to `E` — the caller's
//!   [`Demand::urgency`] — never the movement of its entry state machine
//!   (the `PENDING_ENTRY` class that measured 219 of 555 claims on 10-21 and
//!   took 60 of the 64 candidate slots while 38 names within 0.1 ATR of `E`
//!   were left on REST is gone, and so is `STARTER_ENTRY`);
//! * a demand that is not [`Demand::socket`] — a candidate farther than one
//!   ATR from its line, or one whose distance is unknown — never takes a
//!   subscription: it is listed in [`Allocation::rest_only`], neither refused
//!   nor degraded (its facts come from the REST tape by design), and a held
//!   slot it had is released as `DEMAND_CLEARED`;
//! * several strategies wanting the same instrument share **one** subscription;
//!   the holders are the union and the priority is the strongest claim;
//! * ordering is `(rank, cooldown, urgency, requested_at_ns, instrument_id)`,
//!   so the result does not depend on the order the demands were collected
//!   in; `urgency` is the caller's optional in-rank precedence (a trigger
//!   distance), with a held claim credited [`Allocator::with_hysteresis`]'s
//!   margin so two crossing urgencies do not swap the slot every cycle, and a
//!   demand that states none keeps the FIFO of `requested_at_ns` exactly;
//! * a UI on-demand request can never take capacity a trading claim wanted.
//!   Three rules together make that airtight: protective claims are exempt from
//!   the cooldown, a non-protective cooldown only applies while the slots are
//!   actually contended, and **if any trading demand was refused in a cycle, no
//!   UI request is granted in that cycle at all**;
//! * an evicted instrument is held off for `cooldown_ns` against the same or a
//!   weaker claim so two competing candidates cannot flap the subscription
//!   every cycle — but only while there is contention to flap over, and never
//!   against an open position or a working order;
//! * every trading demand that ends the cycle without a subscription is
//!   reported as [`CapabilityDegradation`] carrying
//!   [`Quality::Degraded`](stock_domain::quality::Quality::Degraded), because
//!   "we are no longer watching this" must reach the capability state instead
//!   of leaving a last-known price looking healthy;
//! * any protective instrument left unsubscribed raises [`CapacityBreach`]:
//!   capital at risk is going unwatched because the connection cannot carry it,
//!   and that may not pass as an ordinary eviction.
//!
//! [`Allocator::snapshot`] / [`Allocator::restore`] carry the live subscription
//! set, its reasons and the cooldown deadlines across a restart, so a replay
//! resumes with the same subscriptions rather than re-racing for them. The
//! snapshot also states its [`IdScheme`](crate::IdScheme): the held set is keyed
//! by instrument id, and a raw-symbol snapshot restored into a canonical-id
//! process would hold subscriptions on instruments nobody asked for.
//!
//! What this module does **not** do: talk to a broker, count bytes, or decide
//! when to reconnect. It is a pure function of (demands, now, its own cooldown
//! and current subscription memory).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use stock_domain::instrument::InstrumentId;
use stock_domain::quality::Quality;

use crate::error::FeedError;
use crate::{IdScheme, advance_clock};

/// Concurrent-subscription ceiling used as a starting point for KIS.
///
/// Source: the vendor sample client
/// `koreainvestment/open-trading-api` `examples_llm/kis_auth.py`, which states
/// "Subscription's max is 40". The official API contract has **not** been
/// confirmed to carry this number, so it is a default, not a fact about the
/// venue: the `limit` argument of [`Allocator::new`] always wins.
pub const KIS_WS_SUBSCRIPTION_CAP_DEFAULT: usize = 40;

/// Snapshot format version written by [`Allocator::snapshot`].
///
/// `2` added the per-instrument wire `weight`; a v1 snapshot counted instruments
/// against a subscription cap and cannot be reinterpreted. `3` adds
/// [`IdScheme`]: a held subscription is keyed by an instrument id, and the same
/// string means a different security under the other spelling, so a snapshot
/// that does not say which scheme it holds cannot be restored at all. `4`
/// inserts `PENDING_ENTRY` at rank 3: `ENTRY_NEAR_CANDIDATE`
/// and `ON_DEMAND_UI` moved to ranks 4 and 5, so a v3 cooldown's
/// `evicted_rank` would be read as another reason. `5` inserts
/// `STARTER_ENTRY` at rank 4 (`ENTRY_NEAR_CANDIDATE` and
/// `ON_DEMAND_UI` move to 5 and 6) for the same reason: [`Allocator::restore`]
/// refuses a v4 snapshot, and a restarted caller allocates afresh — the
/// demands of its first cycle say again what is wanted. `6` appends
/// [`DemandReason::SetupWatch`] at rank 7 (B v1, lead 46 2026-10-13): the earlier ranks keep
/// their numbers, but a v5 reader would refuse a rank-7 cooldown, so the version says which set
/// of reasons a snapshot was written under. `7` removes `PENDING_ENTRY` and `STARTER_ENTRY`
/// (FIX-1021 §2-5): `ENTRY_NEAR_CANDIDATE`, `ON_DEMAND_UI` and `SETUP_WATCH` move to ranks 3, 4
/// and 5, so a v6 cooldown's rank would name another reason.
pub const SNAPSHOT_VERSION: u16 = 7;

feed_enum! {
    /// Why something wants an instrument streamed HOT. Declaration order is
    /// priority order (IN-0065); [`DemandReason::rank`] is the 1-based index.
    pub enum DemandReason {
        /// An open position is being protected.
        OpenPosition => "OPEN_POSITION",
        /// A working order is waiting for a fill, or a person's order is about
        /// to be placed.
        PendingOrder => "PENDING_ORDER",
        /// A candidate waiting at its entry line: ranked inside the class by
        /// its distance to `E` in ATR ([`Demand::urgency`]), and on the socket
        /// only within one ATR of it ([`Demand::socket`]). Not protective: no
        /// capital is at risk yet, so it is cooled and evicted like any
        /// candidate.
        EntryNearCandidate => "ENTRY_NEAR_CANDIDATE",
        /// A human opened the instrument on the desk (`ON-DEMAND HOT`).
        OnDemandUi => "ON_DEMAND_UI",
        /// A name the intraday setups watch (B v1, lead 46 2026-10-13): a WATCH pair of its judged
        /// day within reach, or a ranked name with a setup pair — its minutes, mostly from the
        /// REST tape's tail, feed `STRUCTURE.SETUPS_M15`. Below the desk's claims and not a
        /// trading claim: never degraded, never a capacity breach.
        SetupWatch => "SETUP_WATCH",
    }
}

impl DemandReason {
    /// 1-based priority rank; lower wins.
    pub const fn rank(self) -> u8 {
        match self {
            DemandReason::OpenPosition => 1,
            DemandReason::PendingOrder => 2,
            DemandReason::EntryNearCandidate => 3,
            DemandReason::OnDemandUi => 4,
            DemandReason::SetupWatch => 5,
        }
    }

    /// Whether losing this subscription costs the trading loop information.
    /// `ON_DEMAND_UI` is human-facing and `SETUP_WATCH` a watch list's: neither.
    pub const fn is_trading(self) -> bool {
        !matches!(self, DemandReason::OnDemandUi | DemandReason::SetupWatch)
    }

    /// Whether this claim protects capital already at risk — an open position
    /// or a working order. Protective claims are exempt from the cooldown and
    /// they are the ones that raise [`CapacityBreach`].
    pub const fn is_protective(self) -> bool {
        matches!(
            self,
            DemandReason::OpenPosition | DemandReason::PendingOrder
        )
    }
}

feed_enum! {
    /// Why a live subscription was given up.
    pub enum EvictReason {
        /// A stronger claim took the slot while the limit was full.
        LimitPressure => "LIMIT_PRESSURE",
        /// Nothing asks for this instrument any more (position closed, order
        /// filled, candidate cooled). Released without a cooldown.
        DemandCleared => "DEMAND_CLEARED",
    }
}

feed_enum! {
    /// Why a demand did not receive a subscription.
    pub enum RejectReason {
        /// A trading demand did not fit under the limit.
        LimitExceeded => "LIMIT_EXCEEDED",
        /// A UI on-demand request found no capacity a trading claim had not
        /// already wanted. It may never push a trading subscription out, nor
        /// take a slot in a cycle where a trading demand was refused (IN-0065).
        LimitReservedForTrading => "LIMIT_RESERVED_FOR_TRADING",
        /// The instrument is inside the cooldown left by its eviction, the new
        /// claim is not stronger than the one it was evicted on, and the slots
        /// are contended.
        Cooldown => "COOLDOWN",
    }
}

/// One caller's wish for one instrument to be streamed HOT.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Demand {
    /// Canonical instrument identity.
    pub instrument_id: InstrumentId,
    /// What creates the need.
    pub reason: DemandReason,
    /// Strategy that holds the claim; `None` for engine-wide or human demands.
    pub strategy_id: Option<String>,
    /// When the claim was raised. Used as the FIFO tie-break inside one rank.
    pub requested_at_ns: i64,
    /// Wire subscriptions this instrument consumes if it is granted (KR = 3,
    /// US = 2, a single-feed venue = 1). Must be at least 1, and every demand
    /// for the same instrument must agree: the cost belongs to the instrument,
    /// not to the caller.
    pub weight: u16,
    /// How urgently the claim needs the wire **inside its rank**, lower first
    /// ([`Allocator::with_hysteresis`]). [`NO_URGENCY`] — the default, and what
    /// a demand that states nothing carries — leaves the rank's order the FIFO
    /// of `requested_at_ns` exactly as before the field existed.
    #[serde(default = "no_urgency")]
    pub urgency: u64,
    /// Whether the claim may take a subscription at all (FIX-1021 §2-5). A
    /// candidate farther than one ATR from its line — or one whose distance is
    /// unknown — is `false`: its facts come from the REST tape, and it is
    /// listed in [`Allocation::rest_only`] instead of ranked. Several demands
    /// for one instrument: any `true` makes the instrument eligible (a lot on
    /// it is always eligible). Defaults to `true`.
    #[serde(default = "socket_default")]
    pub socket: bool,
}

const fn socket_default() -> bool {
    true
}

/// [`Demand::urgency`] of a claim that states none: it sorts after every
/// stated urgency of its rank and is never given the incumbent's margin.
pub const NO_URGENCY: u64 = u64::MAX;

const fn no_urgency() -> u64 {
    NO_URGENCY
}

/// One granted subscription, shared by every demand for that instrument.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    /// Instrument that is streamed.
    pub instrument_id: InstrumentId,
    /// Every reason behind the subscription, strongest first.
    pub reasons: Vec<DemandReason>,
    /// Every strategy holding a claim, sorted; empty when all claims were
    /// engine-wide or human.
    pub holders: Vec<String>,
    /// Wire subscriptions this grant consumes. The sum over
    /// [`Allocation::subscribed`] never exceeds [`Allocator::limit`].
    pub weight: u16,
}

/// A subscription that existed in the previous cycle and does not in this one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Eviction {
    /// Instrument that lost its stream.
    pub instrument_id: InstrumentId,
    /// Why it lost it.
    pub reason: EvictReason,
    /// Instant the cooldown ends. Equal to `now_ns` for
    /// [`EvictReason::DemandCleared`], which carries no cooldown.
    pub until_ns: i64,
}

/// A demand that was refused a subscription in this cycle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rejection {
    /// Instrument that was not subscribed.
    pub instrument_id: InstrumentId,
    /// Why it was refused.
    pub reason: RejectReason,
}

/// A capability whose backing stream was lost in this cycle. The caller applies
/// it to the capability state immediately (`plan/S8.md` §E: a lost subscription
/// is reflected as capability DEGRADED/STALE at once); escalation to
/// [`Quality::Stale`](stock_domain::quality::Quality::Stale) belongs to the
/// freshness layer that owns the tolerance (E-3), not here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityDegradation {
    /// Instrument whose live coverage was lost.
    pub instrument_id: InstrumentId,
    /// Quality term from `STRATEGY.md` §9; always `DEGRADED` here.
    pub state: Quality,
}

/// Capital already at risk is going unwatched.
///
/// Raised whenever a protective instrument (open position or working order)
/// ends the cycle without a subscription. `needed` and `limit` describe the
/// pressure; the list is the part that matters. The caller must widen capacity,
/// split the app key, or reduce exposure — it may not treat this as a routine
/// eviction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapacityBreach {
    /// Wire subscriptions the protective demand of this cycle needs — the sum
    /// of the weights, not a count of instruments.
    pub needed: usize,
    /// Concurrent wire-subscription ceiling.
    pub limit: usize,
    /// Protective instruments left without a subscription, sorted by id.
    pub unsubscribed: Vec<InstrumentId>,
}

/// The full outcome of one allocation cycle.
#[derive(Clone, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Allocation {
    /// Granted subscriptions, in `(rank, cooldown, requested_at_ns, id)` order.
    pub subscribed: Vec<Subscription>,
    /// Subscriptions given up, sorted by instrument id.
    pub evicted: Vec<Eviction>,
    /// Refused demands, sorted by instrument id.
    pub rejected: Vec<Rejection>,
    /// Capability states the caller must degrade, sorted by instrument id.
    pub degraded: Vec<CapabilityDegradation>,
    /// Set when a protective instrument was left unsubscribed.
    pub capacity_breach: Option<CapacityBreach>,
    /// Instruments whose every demand is not [`Demand::socket`]: never ranked
    /// for a subscription, never refused, never degraded — REST by design.
    /// Sorted by id.
    #[serde(default)]
    pub rest_only: Vec<InstrumentId>,
}

impl Allocation {
    /// Wire subscriptions the granted set consumes.
    ///
    /// The invariant a caller asserts against its provider limit: this is what
    /// the connection will actually hold open.
    pub fn granted_weight(&self) -> usize {
        self.subscribed
            .iter()
            .map(|subscription| usize::from(subscription.weight))
            .sum()
    }
}

/// Cooldown left behind by an eviction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cooldown {
    /// Rank the instrument held when it was evicted.
    ///
    /// Until `until_ns`, a claim of this rank or weaker (numerically greater or
    /// equal) is refused — but only if it is **not protective** and only while
    /// the trading claims outnumber the slots. A promotion to a stronger rank,
    /// or an uncontended cycle, lets the instrument back in at once.
    evicted_rank: u8,
    /// Instant of the eviction that opened this cooldown.
    last_evicted_at_ns: i64,
    /// Instant the hold-off ends.
    until_ns: i64,
}

/// A slot the allocator currently holds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    instrument_id: InstrumentId,
    /// Strongest reason behind the slot in the most recent cycle.
    reason: DemandReason,
    /// Instant the instrument entered its current uninterrupted subscription.
    subscribed_at_ns: i64,
    /// Wire subscriptions the slot holds open.
    weight: u16,
}

/// One instrument's merged demand for this cycle.
#[derive(Clone, Debug)]
struct Claim {
    instrument_id: InstrumentId,
    /// Strongest reason among the merged demands.
    top_reason: DemandReason,
    /// Wire cost, identical across every demand for this instrument.
    weight: u16,
    /// `1` when the allocator still holds a cooldown record for this
    /// instrument, `0` otherwise. Part of the sort key, so an instrument that
    /// was recently evicted queues behind an equally ranked instrument that was
    /// not.
    cooldown_flag: u8,
    /// Earliest `requested_at_ns` among the demands carrying the top reason —
    /// the instant the strongest claim was raised.
    claimed_at_ns: i64,
    /// Lowest urgency among the demands carrying the top reason, with the
    /// incumbent's margin applied once the cycle knows the held set
    /// ([`Allocator::with_hysteresis`]).
    urgency: u64,
    /// Any of the merged demands is [`Demand::socket`].
    socket: bool,
    reasons: BTreeSet<DemandReason>,
    holders: BTreeSet<String>,
}

impl Claim {
    fn key(&self) -> &str {
        self.instrument_id.as_str()
    }

    fn rank(&self) -> u8 {
        self.top_reason.rank()
    }

    fn sort_key(&self) -> (u8, u8, u64, i64, &str) {
        (
            self.top_reason.rank(),
            self.cooldown_flag,
            self.urgency,
            self.claimed_at_ns,
            self.instrument_id.as_str(),
        )
    }

    fn into_subscription(self) -> Subscription {
        Subscription {
            instrument_id: self.instrument_id,
            reasons: self.reasons.into_iter().collect(),
            holders: self.holders.into_iter().collect(),
            weight: self.weight,
        }
    }
}

/// Wire shape of an allocator snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AllocatorSnapshot {
    version: u16,
    id_scheme: IdScheme,
    limit: usize,
    cooldown_ns: i64,
    clock_ns: Option<i64>,
    held: Vec<HeldRecord>,
    cooldowns: Vec<CooldownRecord>,
}

/// One live subscription on the wire.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeldRecord {
    instrument_id: InstrumentId,
    reason: DemandReason,
    /// Redundant with `reason`, written so a tampered snapshot is detected
    /// rather than silently reinterpreted.
    rank: u8,
    subscribed_at_ns: i64,
    weight: u16,
}

/// One cooldown on the wire.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CooldownRecord {
    instrument_id: InstrumentId,
    evicted_rank: u8,
    last_evicted_at_ns: i64,
    cooldown_until_ns: i64,
}

/// Deterministic HOT subscription allocator.
///
/// The allocator remembers two things between cycles: which instruments are
/// currently subscribed (so it can report evictions) and which are in cooldown.
/// Given the same construction arguments and the same sequence of
/// `(demands, now_ns)` calls it produces the same sequence of [`Allocation`]s,
/// whatever order the demands appear in inside each call.
#[derive(Clone, Debug)]
pub struct Allocator {
    limit: usize,
    id_scheme: IdScheme,
    cooldown_ns: i64,
    /// Margin a held claim's stated urgency is credited with
    /// ([`Allocator::with_hysteresis`]); `0` = none.
    hysteresis: u64,
    current: BTreeMap<String, Held>,
    cooldown: BTreeMap<String, Cooldown>,
    clock: Option<i64>,
}

impl Allocator {
    /// Builds an allocator for `limit` concurrent **wire subscriptions**.
    ///
    /// `limit` is the venue/app-key ceiling (see
    /// [`KIS_WS_SUBSCRIPTION_CAP_DEFAULT`]) counted the way the provider counts
    /// it — subscriptions, not instruments. With KR instruments at
    /// [`Demand::weight`] 3, a limit of 40 holds 13 instruments and leaves one
    /// unit spare. Zero is refused because it can never subscribe anything.
    /// `cooldown_ns` may be `0` (eviction with no hold-off) but not negative.
    pub fn new(limit: usize, cooldown_ns: i64) -> Result<Allocator, FeedError> {
        Allocator::with_id_scheme(limit, cooldown_ns, IdScheme::Raw)
    }

    /// [`Allocator::new`] for a caller that has cut over to a different
    /// [`IdScheme`].
    ///
    /// The allocator does not interpret instrument ids, but its snapshot
    /// carries them, so the scheme travels with the state rather than being
    /// assumed by whoever restores it.
    pub fn with_id_scheme(
        limit: usize,
        cooldown_ns: i64,
        id_scheme: IdScheme,
    ) -> Result<Allocator, FeedError> {
        if limit == 0 {
            return Err(FeedError::InvalidLimit);
        }
        if cooldown_ns < 0 {
            return Err(FeedError::InvalidCooldown(cooldown_ns));
        }
        Ok(Allocator {
            limit,
            id_scheme,
            cooldown_ns,
            hysteresis: 0,
            current: BTreeMap::new(),
            cooldown: BTreeMap::new(),
            clock: None,
        })
    }

    /// Credits a claim that holds its subscription with `margin` of
    /// [`Demand::urgency`] when it is ranked against the others of its rank.
    ///
    /// Urgency (a distance to a trigger, a readiness tier) moves every cycle;
    /// ranking on it raw would hand a slot back and forth between two claims
    /// whose urgencies cross and recross, each swap a subscribe burst and a
    /// feed gap. With the margin a challenger displaces an incumbent only
    /// when it is more urgent by more than `margin`. It applies to stated
    /// urgencies only: a claim that states none ([`NO_URGENCY`]) keeps the
    /// rank's FIFO exactly, held or not. Not in the snapshot: it is
    /// configuration, restated by whoever builds the allocator.
    pub const fn with_hysteresis(mut self, margin: u64) -> Allocator {
        self.hysteresis = margin;
        self
    }

    /// How the instrument ids in this allocator's state are spelled.
    pub const fn id_scheme(&self) -> IdScheme {
        self.id_scheme
    }

    /// Concurrent wire-subscription ceiling.
    pub const fn limit(&self) -> usize {
        self.limit
    }

    /// Hold-off applied to an evicted instrument.
    pub const fn cooldown_ns(&self) -> i64 {
        self.cooldown_ns
    }

    /// Instruments currently subscribed, sorted by id.
    pub fn subscribed_ids(&self) -> Vec<InstrumentId> {
        self.current
            .values()
            .map(|held| held.instrument_id.clone())
            .collect()
    }

    /// Instant `instrument_id` entered its current uninterrupted subscription.
    pub fn subscribed_at(&self, instrument_id: &InstrumentId) -> Option<i64> {
        self.current
            .get(instrument_id.as_str())
            .map(|held| held.subscribed_at_ns)
    }

    /// Instant the cooldown on `instrument_id` ends, if one is live.
    pub fn cooldown_until(&self, instrument_id: &InstrumentId) -> Option<i64> {
        self.cooldown
            .get(instrument_id.as_str())
            .map(|cool| cool.until_ns)
    }

    /// Instant `instrument_id` was last evicted, while its cooldown is live.
    pub fn last_evicted_at(&self, instrument_id: &InstrumentId) -> Option<i64> {
        self.cooldown
            .get(instrument_id.as_str())
            .map(|cool| cool.last_evicted_at_ns)
    }

    /// Resolves one cycle of demand into subscriptions, evictions, rejections,
    /// capability degradations and, if capital at risk went unwatched, a
    /// [`CapacityBreach`].
    ///
    /// Every input is validated before the allocator touches its own state, so
    /// a refused cycle changes nothing. Errors when a demand is dated after
    /// `now_ns`, when a `strategy_id` is blank, when the clock goes backwards,
    /// or when the cooldown deadline overflows `i64`.
    pub fn allocate(&mut self, demands: &[Demand], now_ns: i64) -> Result<Allocation, FeedError> {
        let mut claims = Self::merge(demands, now_ns)?;
        advance_clock(&mut self.clock, now_ns)?;
        self.cooldown.retain(|_, cool| now_ns < cool.until_ns);
        // REST by design (`Demand::socket`): set aside before anything is ranked,
        // so it is not demanded — a slot it held is released as cleared, uncooled.
        // A protective claim is always eligible.
        let rest_only: Vec<InstrumentId> = claims
            .values()
            .filter(|claim| !claim.socket && !claim.top_reason.is_protective())
            .map(|claim| claim.instrument_id.clone())
            .collect();
        for instrument in &rest_only {
            claims.remove(instrument.as_str());
        }

        let demanded: BTreeMap<String, u8> = claims
            .iter()
            .map(|(id, claim)| (id.clone(), claim.rank()))
            .collect();
        let protective: BTreeMap<String, (InstrumentId, u16)> = claims
            .values()
            .filter(|claim| claim.top_reason.is_protective())
            .map(|claim| {
                (
                    claim.key().to_string(),
                    (claim.instrument_id.clone(), claim.weight),
                )
            })
            .collect();

        let mut ordered: Vec<Claim> = claims.into_values().collect();
        for claim in &mut ordered {
            claim.cooldown_flag = u8::from(self.cooldown.contains_key(claim.key()));
            if claim.urgency != NO_URGENCY && self.current.contains_key(claim.key()) {
                claim.urgency = claim.urgency.saturating_sub(self.hysteresis);
            }
        }
        ordered.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));

        let mut rejected: BTreeMap<String, Rejection> = BTreeMap::new();
        let (trading, ui): (Vec<Claim>, Vec<Claim>) = ordered
            .into_iter()
            .partition(|claim| claim.top_reason.is_trading());

        // A cooldown exists to stop two candidates flapping over one slot. With
        // spare capacity there is nothing to flap over, and an open position is
        // never made to wait, so the hold-off narrows to exactly that case.
        let trading_contended = total_weight(&trading) > self.limit;
        let mut granted: Vec<Claim> = Vec::new();
        let mut survivors: Vec<Claim> = Vec::new();
        for claim in trading {
            if trading_contended && !claim.top_reason.is_protective() && self.is_cooling(&claim) {
                Self::refuse(&mut rejected, claim, RejectReason::Cooldown);
            } else {
                survivors.push(claim);
            }
        }
        let mut used = 0_usize;
        let overflow = Self::fit(survivors, self.limit, &mut used, &mut granted);
        for claim in overflow {
            Self::refuse(&mut rejected, claim, RejectReason::LimitExceeded);
        }

        // If any trading demand went unserved this cycle, the desk does not get
        // a stream out of the same connection.
        let trading_refused = !rejected.is_empty();
        let spare = self.limit - used;
        if trading_refused {
            for claim in ui {
                Self::refuse(&mut rejected, claim, RejectReason::LimitReservedForTrading);
            }
        } else {
            let ui_contended = total_weight(&ui) > spare;
            let mut ui_survivors: Vec<Claim> = Vec::new();
            for claim in ui {
                if ui_contended && self.is_cooling(&claim) {
                    Self::refuse(&mut rejected, claim, RejectReason::Cooldown);
                } else {
                    ui_survivors.push(claim);
                }
            }
            let ui_overflow = Self::fit(ui_survivors, self.limit, &mut used, &mut granted);
            for claim in ui_overflow {
                Self::refuse(&mut rejected, claim, RejectReason::LimitReservedForTrading);
            }
        }

        // Only a claim that actually took a slot clears its cooldown: a
        // promotion that still lost the race must not launder the hold-off.
        for claim in &granted {
            self.cooldown.remove(claim.key());
        }
        let granted_keys: BTreeSet<String> = granted
            .iter()
            .map(|claim| claim.key().to_string())
            .collect();

        let mut evicted: BTreeMap<String, Eviction> = BTreeMap::new();
        for (key, held) in &self.current {
            if granted_keys.contains(key) {
                continue;
            }
            match demanded.get(key) {
                Some(&rank) => {
                    let until_ns = now_ns
                        .checked_add(self.cooldown_ns)
                        .ok_or(FeedError::Overflow("allocator cooldown deadline"))?;
                    evicted.insert(
                        key.clone(),
                        Eviction {
                            instrument_id: held.instrument_id.clone(),
                            reason: EvictReason::LimitPressure,
                            until_ns,
                        },
                    );
                    self.cooldown.insert(
                        key.clone(),
                        Cooldown {
                            evicted_rank: rank,
                            last_evicted_at_ns: now_ns,
                            until_ns,
                        },
                    );
                }
                None => {
                    evicted.insert(
                        key.clone(),
                        Eviction {
                            instrument_id: held.instrument_id.clone(),
                            reason: EvictReason::DemandCleared,
                            until_ns: now_ns,
                        },
                    );
                }
            }
        }

        // Trading coverage that was wanted and not granted, whether it was
        // pushed out, kept out by the limit or held back by a cooldown.
        let mut degraded: BTreeMap<String, CapabilityDegradation> = BTreeMap::new();
        for (key, rejection) in &rejected {
            // A claim below the trading ranks (the desk's, the watch list's) degrades nothing.
            if demanded
                .get(key)
                .copied()
                .is_none_or(|rank| rank < DemandReason::OnDemandUi.rank())
            {
                degraded.insert(
                    key.clone(),
                    CapabilityDegradation {
                        instrument_id: rejection.instrument_id.clone(),
                        state: Quality::Degraded,
                    },
                );
            }
        }
        for (key, eviction) in &evicted {
            if eviction.reason != EvictReason::LimitPressure {
                continue;
            }
            if demanded
                .get(key)
                .copied()
                .is_some_and(|rank| rank >= DemandReason::OnDemandUi.rank())
            {
                continue;
            }
            degraded.insert(
                key.clone(),
                CapabilityDegradation {
                    instrument_id: eviction.instrument_id.clone(),
                    state: Quality::Degraded,
                },
            );
        }

        let unsubscribed: Vec<InstrumentId> = protective
            .iter()
            .filter(|(key, _)| !granted_keys.contains(*key))
            .map(|(_, (id, _))| id.clone())
            .collect();
        let capacity_breach = if unsubscribed.is_empty() {
            None
        } else {
            Some(CapacityBreach {
                // Wire units, because that is the ceiling that refused them.
                needed: protective
                    .values()
                    .map(|(_, weight)| usize::from(*weight))
                    .sum(),
                limit: self.limit,
                unsubscribed,
            })
        };

        let previous = std::mem::take(&mut self.current);
        self.current = granted
            .iter()
            .map(|claim| {
                let key = claim.key().to_string();
                let subscribed_at_ns = previous
                    .get(&key)
                    .map_or(now_ns, |held| held.subscribed_at_ns);
                (
                    key,
                    Held {
                        instrument_id: claim.instrument_id.clone(),
                        reason: claim.top_reason,
                        subscribed_at_ns,
                        weight: claim.weight,
                    },
                )
            })
            .collect();

        Ok(Allocation {
            subscribed: granted.into_iter().map(Claim::into_subscription).collect(),
            evicted: evicted.into_values().collect(),
            rejected: rejected.into_values().collect(),
            degraded: degraded.into_values().collect(),
            capacity_breach,
            rest_only,
        })
    }

    /// Serializes the live subscription set and the cooldown table.
    pub fn snapshot(&self) -> Result<Vec<u8>, FeedError> {
        let wire = AllocatorSnapshot {
            version: SNAPSHOT_VERSION,
            id_scheme: self.id_scheme,
            limit: self.limit,
            cooldown_ns: self.cooldown_ns,
            clock_ns: self.clock,
            held: self
                .current
                .values()
                .map(|held| HeldRecord {
                    instrument_id: held.instrument_id.clone(),
                    reason: held.reason,
                    rank: held.reason.rank(),
                    subscribed_at_ns: held.subscribed_at_ns,
                    weight: held.weight,
                })
                .collect(),
            cooldowns: self
                .cooldown
                .iter()
                .map(|(key, cool)| {
                    Ok(CooldownRecord {
                        instrument_id: InstrumentId::new(key.clone())?,
                        evicted_rank: cool.evicted_rank,
                        last_evicted_at_ns: cool.last_evicted_at_ns,
                        cooldown_until_ns: cool.until_ns,
                    })
                })
                .collect::<Result<Vec<CooldownRecord>, FeedError>>()?,
        };
        serde_json::to_vec(&wire).map_err(|err| FeedError::SnapshotWriteFailed(err.to_string()))
    }

    /// Rebuilds an allocator from [`Allocator::snapshot`] bytes.
    ///
    /// Every failure — unparseable JSON, an unknown field, an unknown version,
    /// an impossible limit or cooldown, a rank that disagrees with its reason,
    /// more held slots than the limit, a duplicate instrument, an instrument
    /// both held and cooling, a cooldown that ends before the eviction that
    /// opened it, a missing or rewound `clock_ns` — is
    /// [`FeedError::AllocatorStateCorrupt`]. There is no empty fallback:
    /// silently forgetting the live set would drop every subscription without
    /// reporting one eviction.
    pub fn restore(bytes: &[u8]) -> Result<Allocator, FeedError> {
        Allocator::restore_as(bytes, IdScheme::Raw)
    }

    /// [`Allocator::restore`] for a caller running under `expected` ids.
    ///
    /// A snapshot written under the other scheme is
    /// [`FeedError::AllocatorStateCorrupt`], not a re-read: the held set is
    /// keyed by instrument id, and the same string names a different security
    /// under the other spelling, so reusing it would hold subscriptions on
    /// instruments nobody asked for.
    pub fn restore_as(bytes: &[u8], expected: IdScheme) -> Result<Allocator, FeedError> {
        let wire: AllocatorSnapshot = serde_json::from_slice(bytes)
            .map_err(|err| FeedError::AllocatorStateCorrupt(err.to_string()))?;
        if wire.version != SNAPSHOT_VERSION {
            return Err(FeedError::AllocatorStateCorrupt(format!(
                "snapshot version {} is not {SNAPSHOT_VERSION}",
                wire.version
            )));
        }
        if wire.id_scheme != expected {
            return Err(FeedError::AllocatorStateCorrupt(format!(
                "snapshot holds {} instrument ids but this allocator runs on {};                  the same string names a different security under the other scheme",
                wire.id_scheme, expected
            )));
        }
        if wire.limit == 0 {
            return Err(FeedError::AllocatorStateCorrupt(
                "limit must be at least 1".to_string(),
            ));
        }
        if wire.cooldown_ns < 0 {
            return Err(FeedError::AllocatorStateCorrupt(format!(
                "cooldown_ns must not be negative: {}",
                wire.cooldown_ns
            )));
        }
        let held_weight: usize = wire
            .held
            .iter()
            .map(|record| usize::from(record.weight))
            .sum();
        if held_weight > wire.limit {
            return Err(FeedError::AllocatorStateCorrupt(format!(
                "{held_weight} held wire subscriptions exceed limit {}",
                wire.limit
            )));
        }

        let mut latest_observed_ns: Option<i64> = None;
        let mut current: BTreeMap<String, Held> = BTreeMap::new();
        for record in wire.held {
            if record.weight == 0 {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{} holds weight 0; a subscription costs at least 1 wire unit",
                    record.instrument_id
                )));
            }
            if record.rank != record.reason.rank() {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{} holds rank {} but reason {}",
                    record.instrument_id, record.rank, record.reason
                )));
            }
            latest_observed_ns = latest_observed_ns.max(Some(record.subscribed_at_ns));
            let key = record.instrument_id.as_str().to_string();
            let held = Held {
                instrument_id: record.instrument_id,
                reason: record.reason,
                subscribed_at_ns: record.subscribed_at_ns,
                weight: record.weight,
            };
            if current.insert(key.clone(), held).is_some() {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{key} is held twice"
                )));
            }
        }

        let mut cooldown: BTreeMap<String, Cooldown> = BTreeMap::new();
        for record in wire.cooldowns {
            if record.evicted_rank == 0 || record.evicted_rank > DemandReason::ALL.len() as u8 {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{} has evicted_rank {}, outside 1..={}",
                    record.instrument_id,
                    record.evicted_rank,
                    DemandReason::ALL.len()
                )));
            }
            if record.cooldown_until_ns < record.last_evicted_at_ns {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{} cooldown ends before the eviction that opened it",
                    record.instrument_id
                )));
            }
            latest_observed_ns = latest_observed_ns.max(Some(record.last_evicted_at_ns));
            let key = record.instrument_id.as_str().to_string();
            if current.contains_key(&key) {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{key} is both held and in cooldown"
                )));
            }
            let cool = Cooldown {
                evicted_rank: record.evicted_rank,
                last_evicted_at_ns: record.last_evicted_at_ns,
                until_ns: record.cooldown_until_ns,
            };
            if cooldown.insert(key.clone(), cool).is_some() {
                return Err(FeedError::AllocatorStateCorrupt(format!(
                    "{key} is in cooldown twice"
                )));
            }
        }

        // State without the instant it was observed at cannot be aged.
        if let Some(latest) = latest_observed_ns {
            match wire.clock_ns {
                None => {
                    return Err(FeedError::AllocatorStateCorrupt(
                        "clock_ns is required once the allocator holds state".to_string(),
                    ));
                }
                Some(clock_ns) if clock_ns < latest => {
                    return Err(FeedError::AllocatorStateCorrupt(format!(
                        "clock_ns {clock_ns} predates the latest recorded instant {latest}"
                    )));
                }
                Some(_) => {}
            }
        }

        Ok(Allocator {
            limit: wire.limit,
            id_scheme: wire.id_scheme,
            cooldown_ns: wire.cooldown_ns,
            hysteresis: 0,
            current,
            cooldown,
            clock: wire.clock_ns,
        })
    }

    /// Grants claims in priority order until one does not fit, and returns the
    /// rest.
    ///
    /// **Stops at the first claim that does not fit** instead of skipping it to
    /// pack a lighter one in behind it. Packing would let a cheaper, weaker
    /// claim take capacity a stronger one was refused, which is the priority
    /// inversion IN-0065 exists to prevent; the cost is at most `weight - 1`
    /// unused wire units.
    fn fit(
        ordered: Vec<Claim>,
        limit: usize,
        used: &mut usize,
        granted: &mut Vec<Claim>,
    ) -> Vec<Claim> {
        let mut overflow = Vec::new();
        let mut full = false;
        for claim in ordered {
            let cost = usize::from(claim.weight);
            if full || *used + cost > limit {
                full = true;
                overflow.push(claim);
                continue;
            }
            *used += cost;
            granted.push(claim);
        }
        overflow
    }

    /// Whether a live cooldown outranks this claim.
    fn is_cooling(&self, claim: &Claim) -> bool {
        self.cooldown
            .get(claim.key())
            .is_some_and(|cool| claim.rank() >= cool.evicted_rank)
    }

    /// Files a refusal, keyed by instrument so the list stays sorted and
    /// single-entry.
    fn refuse(rejected: &mut BTreeMap<String, Rejection>, claim: Claim, reason: RejectReason) {
        rejected.insert(
            claim.key().to_string(),
            Rejection {
                instrument_id: claim.instrument_id,
                reason,
            },
        );
    }

    /// Merges the raw demands into one claim per instrument, validating each.
    /// Runs before any state change, so a refusal leaves the allocator intact.
    fn merge(demands: &[Demand], now_ns: i64) -> Result<BTreeMap<String, Claim>, FeedError> {
        let mut claims: BTreeMap<String, Claim> = BTreeMap::new();
        for demand in demands {
            if demand.requested_at_ns > now_ns {
                return Err(FeedError::DemandFromFuture {
                    instrument_id: demand.instrument_id.as_str().to_string(),
                    requested_at_ns: demand.requested_at_ns,
                    now_ns,
                });
            }
            let holder = match &demand.strategy_id {
                Some(id) if id.trim().is_empty() => {
                    return Err(FeedError::BlankField("Demand::strategy_id"));
                }
                Some(id) => Some(id.clone()),
                None => None,
            };
            if demand.weight == 0 {
                return Err(FeedError::InvalidWeight {
                    instrument_id: demand.instrument_id.as_str().to_string(),
                });
            }
            let key = demand.instrument_id.as_str().to_string();
            match claims.get_mut(&key) {
                Some(claim) => {
                    if claim.weight != demand.weight {
                        return Err(FeedError::ConflictingDemandWeight {
                            instrument_id: key,
                            first: claim.weight,
                            second: demand.weight,
                        });
                    }
                    if demand.reason.rank() < claim.rank() {
                        claim.top_reason = demand.reason;
                        claim.claimed_at_ns = demand.requested_at_ns;
                        claim.urgency = demand.urgency;
                    } else if demand.reason == claim.top_reason {
                        claim.claimed_at_ns = claim.claimed_at_ns.min(demand.requested_at_ns);
                        claim.urgency = claim.urgency.min(demand.urgency);
                    }
                    claim.socket |= demand.socket;
                    claim.reasons.insert(demand.reason);
                    if let Some(holder) = holder {
                        claim.holders.insert(holder);
                    }
                }
                None => {
                    let mut reasons = BTreeSet::new();
                    reasons.insert(demand.reason);
                    let mut holders = BTreeSet::new();
                    if let Some(holder) = holder {
                        holders.insert(holder);
                    }
                    claims.insert(
                        key,
                        Claim {
                            instrument_id: demand.instrument_id.clone(),
                            top_reason: demand.reason,
                            weight: demand.weight,
                            cooldown_flag: 0,
                            claimed_at_ns: demand.requested_at_ns,
                            urgency: demand.urgency,
                            socket: demand.socket,
                            reasons,
                            holders,
                        },
                    );
                }
            }
        }
        Ok(claims)
    }
}

/// Wire subscriptions a set of claims would consume.
fn total_weight(claims: &[Claim]) -> usize {
    claims.iter().map(|claim| usize::from(claim.weight)).sum()
}
