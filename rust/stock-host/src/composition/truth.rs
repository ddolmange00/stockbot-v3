use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, OnceLock};

use serde::{Deserialize, Serialize};
use stock_data::calendar::{MarketCalendar, SessionState, local_datetime, market_tz};
use stock_data::intraday::{session_budget_end_ns, session_elapsed_ns};
use stock_data::resample::{SessionPolicy, session_interval};
use stock_domain::time::Clock;
use stock_domain::{arrow_schema::Timeframe, market::MarketId, quality::Quality};
use stock_provider::orchestrator::checkpoint::HealthCheckpoint;
use stock_provider::orchestrator::fault_profile::{
    DamageScope, FaultKind, FaultProfile, ProviderFaultRow,
};
use stock_provider::orchestrator::health::worse_of;
use stock_provider::orchestrator::registry::ProviderId;
use stock_provider::orchestrator::{ComparisonOutcome, Orchestrator, Serving, compare};
use stock_runtime::config::{CapabilityBinding, digest};
use stock_runtime::lifecycle::{ConditionStatement, ConditionStatus, ReadyCondition, ServiceKind};
use stock_strategy::registry::capability::{CapabilityId, OHLCV_FAMILY, RuntimeCapability};
use stock_stream::facts::NormalizedFact;
use stock_stream::{
    config::SessionSpec,
    pipeline::{BarRow, Pipeline, PipelineConfig, PipelineCounters},
};

use super::bars::{BarLanes, BarRejected, HeldBar, LaneOutput, LaneSpec, WeeklyLane, derived_fact};
use super::{BootInputs, CompositionError, Result};
use crate::service::{HostError, ReadinessSource, Time};

mod rollup_checkpoint;
pub use rollup_checkpoint::RollupCheckpoint;
mod stream_checkpoint;
pub use stream_checkpoint::StreamCheckpoint;

/// The source capability of every derived bar lane.
const SOURCE_BARS: &str = "OHLCV.S1";
/// The provider daily bar the weekly lane rolls up.
const DAILY_BARS: &str = "OHLCV.D1";
/// The weekly bar the weekly lane emits.
const WEEKLY_BARS: &str = "OHLCV.W1";

type Key = (String, String); // route, instrument

/// A lane's covered sessions ([`CommonTruth::covered`]): event instant → (available, ingested).
type CoveredMarks = BTreeMap<i64, (i64, i64)>;

thread_local! {
    /// Whether a [`RuntimeComposition`] built on this thread skips the freshness walks that
    /// cannot change a verdict (`true`, production) or walks every lane at every new instant
    /// (`false`, the walk as it was — DESK-1101 P3-4). The verdicts are the same either way; a
    /// boot test builds one of each and compares them. Per thread, so tests running alongside
    /// never see another test's setting.
    static SWEEP_COALESCE: Cell<bool> = const { Cell::new(true) };
}

/// [`SWEEP_COALESCE`] for the compositions this thread builds next.
pub fn set_sweep_coalesce(on: bool) {
    SWEEP_COALESCE.with(|cell| cell.set(on));
}

/// The disputed source revision a `MaterialConflict` latched on.
///
/// Kept so that clearing the latch has to name the correction that resolved it
/// (`IN-0031` / `IN-0091`): without it the only options are a human flag with
/// no provenance, or auto-clearing on the next ordinary success, which is
/// exactly the silent winner-picking the capability contract forbids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConflictLatch {
    occurred_at_ns: i64,
    revision: u32,
}

struct Lane {
    health: Orchestrator,
    samples: BTreeMap<ProviderId, Arc<NormalizedFact>>,
    /// Each sample's revision digest, computed when the sample is admitted: a view states it
    /// for every binding and every drained fact builds a view (RUNNER-LOOP-1020 B1 — the
    /// serialization and hash ran per binding per view).
    digests: BTreeMap<ProviderId, String>,
    pressure_after: Option<u64>,
    observations: BTreeMap<ProviderId, u32>,
    conflict: Option<ConflictLatch>,
    /// [`Orchestrator::capability_status`] of this lane, cleared on every health change. A view
    /// reads it for every binding (DESK-1101 P3-4); the status does not depend on `now`.
    status_memo: OnceLock<CachedStatus>,
}

/// The part of [`Orchestrator::capability_status`] a view reads.
struct CachedStatus {
    state: Quality,
    recovering: bool,
    serving: Serving,
}

impl Lane {
    /// Health, and the cached status is dropped: the next view reads it again.
    fn health_mut(&mut self) -> &mut Orchestrator {
        self.status_memo.take();
        &mut self.health
    }

    fn note_comparison(&mut self, route: &str, outcome: ComparisonOutcome) -> Result<()> {
        self.status_memo.take();
        self.health.record_comparison(route, outcome)?;
        Ok(())
    }

    fn note_clear_conflict(&mut self, route: &str, now_ns: i64) -> Result<()> {
        self.status_memo.take();
        self.health.clear_conflict(route, now_ns)?;
        Ok(())
    }

    /// [`Lane::status_memo`], read from the health the first time a view asks.
    fn status(&self, route: &str) -> Result<&CachedStatus> {
        if let Some(held) = self.status_memo.get() {
            return Ok(held);
        }
        let status = self.health.capability_status(route)?;
        Ok(self.status_memo.get_or_init(|| CachedStatus {
            state: status.state,
            recovering: status.recovering,
            serving: status.serving,
        }))
    }
}

/// Authoritative state has one writer: `RuntimeComposition`.
#[derive(Default)]
pub struct CommonTruth {
    /// route → instrument → lane. Route then instrument is the order of `(route, instrument)`.
    lanes: BTreeMap<String, BTreeMap<String, Lane>>,
    /// Sessions a source stated it covered without a row, per lane
    /// ([`RuntimeComposition::cover`]): event instant → (available, ingested),
    /// the earliest statement of each kept.
    covered: BTreeMap<String, BTreeMap<String, CoveredMarks>>,
}

impl CommonTruth {
    fn lane(&self, route: &str, instrument: &str) -> Option<&Lane> {
        self.lanes.get(route)?.get(instrument)
    }

    fn lane_mut(&mut self, route: &str, instrument: &str) -> Option<&mut Lane> {
        self.lanes.get_mut(route)?.get_mut(instrument)
    }

    fn lane_key(&self, key: &Key) -> Option<&Lane> {
        self.lane(&key.0, &key.1)
    }

    fn lane_key_mut(&mut self, key: &Key) -> Option<&mut Lane> {
        self.lane_mut(&key.0, &key.1)
    }

    fn insert_lane(&mut self, key: Key, lane: Lane) {
        self.lanes.entry(key.0).or_default().insert(key.1, lane);
    }

    fn covered_of(&self, route: &str, instrument: &str) -> Option<&CoveredMarks> {
        self.covered.get(route)?.get(instrument)
    }

    fn covered_key(&self, key: &Key) -> Option<&CoveredMarks> {
        self.covered_of(&key.0, &key.1)
    }

    fn covered_entry(&mut self, key: Key) -> &mut CoveredMarks {
        self.covered
            .entry(key.0)
            .or_default()
            .entry(key.1)
            .or_default()
    }

    fn insert_covered(&mut self, key: Key, marks: CoveredMarks) {
        self.covered.entry(key.0).or_default().insert(key.1, marks);
    }
}

/// A session a source collected for an instrument and found no trade in —
/// a `D1` generation's `bar-status:…:NO_TRADE` statement
/// (`lake_daily.rs`, "Coverage"). It carries no value: the capability's value
/// is still the instrument's last bar. It carries the three clocks a fact
/// has, so the capability's age can be measured from it on the binding's
/// own clock ([`RuntimeComposition::cover`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoveredSession {
    /// The instrument.
    pub instrument: String,
    /// The session's completion — the event instant a bar of it would have.
    pub occurred_at_ns: i64,
    /// When the statement became knowable.
    pub available_at_ns: i64,
    /// When we received it.
    pub ingested_at_ns: i64,
}

/// Per-lane projection for the runtime writer, not a full engine snapshot.
/// Queues, roll-ups, engine clock and quota ledgers have separate contracts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TruthLaneCheckpoint {
    schema: String,
    semantic_config_hash: String,
    route: String,
    instrument: String,
    captured_at_ns: i64,
    health: Option<HealthCheckpoint>,
    samples: Vec<NormalizedFact>,
    pressure_after: Option<u64>,
    observations: BTreeMap<ProviderId, u32>,
    conflict: Option<ConflictLatch>,
    covered: Vec<CoveredSession>,
}

impl TruthLaneCheckpoint {
    pub fn route(&self) -> &str {
        &self.route
    }

    pub fn instrument(&self) -> &str {
        &self.instrument
    }

    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }

    pub fn semantic_config_hash(&self) -> &str {
        &self.semantic_config_hash
    }

    pub(crate) fn validate_boundary(&self) -> Result<()> {
        if self.schema != "truth_lane.v1"
            || self.route.trim().is_empty()
            || self.instrument.trim().is_empty()
            || self.instrument.len() > 256
            || self.captured_at_ns < 0
            || (self.health.is_none() && self.covered.is_empty())
            || self
                .health
                .as_ref()
                .is_some_and(|h| h.captured_at_ns() != self.captured_at_ns)
            || (self.health.is_none()
                && (!self.samples.is_empty()
                    || !self.observations.is_empty()
                    || self.pressure_after.is_some()
                    || self.conflict.is_some()))
        {
            return Err(contract("invalid common-truth checkpoint lane boundary"));
        }
        let mut providers = BTreeSet::new();
        for sample in &self.samples {
            sample.validate(self.captured_at_ns).map_err(contract)?;
            if sample.route != self.route
                || sample.instrument != self.instrument
                || !providers.insert(&sample.provider)
            {
                return Err(contract(
                    "foreign or repeated common-truth checkpoint sample",
                ));
            }
        }
        if self.observations.keys().any(|p| !providers.contains(p))
            || self
                .conflict
                .is_some_and(|c| c.occurred_at_ns < 0 || c.occurred_at_ns > self.captured_at_ns)
        {
            return Err(contract("invalid common-truth observation/conflict memory"));
        }
        let mut sessions = BTreeSet::new();
        for mark in &self.covered {
            if mark.instrument != self.instrument
                || mark.occurred_at_ns < 0
                || mark.occurred_at_ns > mark.available_at_ns
                || mark.available_at_ns > mark.ingested_at_ns
                || mark.ingested_at_ns > self.captured_at_ns
                || !sessions.insert(mark.occurred_at_ns)
            {
                return Err(contract("invalid common-truth coverage memory"));
            }
        }
        Ok(())
    }
}

/// Changed common-truth lanes at a drained delivery boundary. Stream,
/// roll-up and derivation engines have separate recovery contracts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TruthCheckpointDelta {
    schema: String,
    semantic_config_hash: String,
    captured_at_ns: i64,
    delivery_watermark: u64,
    clock_healthy: bool,
    lanes: Vec<TruthLaneCheckpoint>,
}

impl TruthCheckpointDelta {
    pub fn semantic_config_hash(&self) -> &str {
        &self.semantic_config_hash
    }

    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }

    pub const fn delivery_watermark(&self) -> u64 {
        self.delivery_watermark
    }

    pub fn lanes(&self) -> &[TruthLaneCheckpoint] {
        &self.lanes
    }

    /// Validate identity and batch boundaries before entering a transaction.
    /// The active composition additionally validates provider policy/state.
    pub fn validate(&self) -> Result<()> {
        if self.schema != "truth_delta.v1"
            || self.captured_at_ns < 0
            || self.delivery_watermark == 0
            || self.semantic_config_hash.len() != 64
            || !self
                .semantic_config_hash
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(contract("invalid common-truth checkpoint header"));
        }
        let mut keys = BTreeSet::new();
        for lane in &self.lanes {
            lane.validate_boundary()?;
            if lane.schema != "truth_lane.v1"
                || lane.semantic_config_hash != self.semantic_config_hash
                || lane.captured_at_ns != self.captured_at_ns
                || lane.route.trim().is_empty()
                || lane.instrument.trim().is_empty()
                || lane.instrument.len() > 256
                || lane
                    .pressure_after
                    .is_some_and(|after| after > self.delivery_watermark)
                || !keys.insert((&lane.route, &lane.instrument))
            {
                return Err(contract(
                    "invalid or duplicate common-truth checkpoint lane",
                ));
            }
        }
        Ok(())
    }
}

/// The durable projection as of one committed tick. Lanes retain their own
/// last-change capture instants; the header pins the common journal boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredTruthCheckpoint {
    pub tick_seq: u64,
    pub journal_seq: u64,
    pub header: TruthCheckpointDelta,
    pub lanes: Vec<TruthLaneCheckpoint>,
}

/// The instant of `clock` among a statement's three clocks.
const fn clock_of(clock: Clock, occurred_ns: i64, available_ns: i64, ingested_ns: i64) -> i64 {
    match clock {
        Clock::Event => occurred_ns,
        Clock::Knowledge => available_ns,
        Clock::Engine => ingested_ns,
    }
}

/// Read-only decision input. Never a provider response or dashboard snapshot.
/// [`TruthView::facts`] serialized as the facts themselves (the share is not part of the
/// document).
fn serialize_shared_facts<S: serde::Serializer>(
    facts: &BTreeMap<CapabilityId, Arc<NormalizedFact>>,
    serializer: S,
) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::SerializeMap;
    let mut map = serializer.serialize_map(Some(facts.len()))?;
    for (id, fact) in facts {
        map.serialize_entry(id, fact.as_ref())?;
    }
    map.end()
}

#[derive(Clone, Debug, Serialize)]
pub struct TruthView {
    pub market: MarketId,
    pub instrument: String,
    pub delivery_seq: u64,
    pub decision_at_ns: i64,
    pub session: Option<SessionState>,
    pub calendar_revision: String,
    pub session_revision: String,
    pub semantic_config_hash: String,
    pub clock_healthy: bool,
    pub capabilities: BTreeMap<CapabilityId, RuntimeCapability>,
    /// Shared with common truth's samples (RUNNER-LOOP-1020 B8): each drained fact builds a view
    /// for every binding, and a deep copy of every served fact per view (a confluence fact holds
    /// over a hundred fields) was the drain's largest cost.
    #[serde(serialize_with = "serialize_shared_facts")]
    pub facts: BTreeMap<CapabilityId, Arc<NormalizedFact>>,
    /// The bar lanes' tape fact (the market's `OHLCV.S1` or `OHLCV.M1`,
    /// [`RuntimeComposition::lane_source`]) this view was drained for,
    /// whether or not its lane serves it yet: what the tape's roll-ups read
    /// — the bar lanes take every drained tape fact, and so do the session
    /// totals (`derive.rs`) — never a decision, which reads `facts`. `None`
    /// on every other view. 2026-09-29: the first two minutes of every KR
    /// instrument's tape (`KIS_REST` hysteresis 3), the 09:00 minute among
    /// them, reached the bar lanes and never the session volume.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tape: Option<NormalizedFact>,
}

impl TruthView {
    pub fn semantic_fingerprint(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(self)?))
    }

    /// Instant the execution-critical market data behind this view was last
    /// observed, on each capability's declared freshness clock.
    ///
    /// Only the capabilities `critical` names are read. Ageing execution from
    /// the whole truth bundle lets one optional lane that nobody trades on —
    /// a sector map, a slow fundamentals route — deny an order whose own
    /// inputs are current.
    ///
    /// `None` means not one of them has been observed yet. That is not "fresh":
    /// the same absence makes [`CapabilityGate`] block the requirement and this
    /// view report the capability as `MISSING`, which is what preflight denies
    /// on. The age axis has nothing to say about a datum that never arrived.
    ///
    /// [`CapabilityGate`]: stock_strategy::registry::capability::CapabilityGate
    pub fn execution_market_event_ns(
        &self,
        critical: &std::collections::BTreeSet<CapabilityId>,
    ) -> Option<i64> {
        critical
            .iter()
            .filter(|id| self.facts.contains_key(*id))
            .filter_map(|id| self.capabilities.get(id))
            .map(|capability| capability.observed_at_ns)
            .min()
    }
}

#[derive(Debug)]
pub enum Admission {
    Queued,
    /// Ownership returned to the adapter: retry or journal, never silently drop.
    Backpressured(NormalizedFact),
}

/// One `OHLCV.S1` route the bar lanes derive from.
struct SourceRoute {
    /// Market of the route's binding.
    market: MarketId,
    /// The tape the route carries: `S1` prints or `M1` minutes.
    tape: Timeframe,
    /// Declared timeframe code → the derived route in the same market.
    targets: BTreeMap<&'static str, String>,
}

/// The declared bar derivation ([`RuntimeComposition::with_bar_lanes`]).
struct DerivedBars {
    spec: LaneSpec,
    /// The tape each market's lanes take: `S1` (the socket's prints) or `M1`
    /// (a minute tape, `bars.rs` "Minute intake"); a market absent takes `S1`.
    sources: BTreeMap<&'static str, Timeframe>,
    /// Source route → its market and derived routes.
    routes: BTreeMap<String, SourceRoute>,
    /// Every derived route. Common truth takes derived bars there and nothing
    /// else: a provider's own bars on the same capability would be a second
    /// source of one timeframe (`plan/S8.md` §B IN-0055, "상위 TF SSOT 하나").
    derived: BTreeSet<String>,
    /// One lane set per source route, provider and instrument.
    lanes: BTreeMap<(String, ProviderId, String), BarLanes>,
}

/// The declared weekly roll-up of the provider's daily bars
/// ([`RuntimeComposition::with_weekly_from_daily`]).
struct WeeklyFromDaily {
    /// Provider `D1` route → the `W1` route of the same market.
    routes: BTreeMap<String, String>,
    /// Every `W1` route: weekly bars derived here, nothing else.
    derived: BTreeSet<String>,
    /// One lane per `D1` route, provider and instrument.
    lanes: BTreeMap<(String, ProviderId, String), WeeklyLane>,
}

/// One route that takes the facts the host derives from common truth
/// ([`RuntimeComposition::with_derived_facts`], `derive.rs`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedRoute {
    /// Market of the route's binding.
    pub market: MarketId,
    /// The capability the route is bound to.
    pub capability: CapabilityId,
    /// The route.
    pub route: String,
    /// The route's registered primary provider: the provider every fact
    /// derived onto it carries.
    pub provider: ProviderId,
}

/// What a lake seed of one market's bar lanes needs of the declaration
/// ([`RuntimeComposition::bar_lane_seed_plan`]).
pub(super) struct LaneSeedPlan {
    /// The declared timeframes and their session policy.
    pub(super) spec: LaneSpec,
    /// The market's tape route (`OHLCV.S1` or `OHLCV.M1`).
    pub(super) tape_route: String,
    /// The tape route's registered primary provider: the provider a derived
    /// bar of the tape carries.
    pub(super) provider: ProviderId,
    /// Declared timeframe code → its derived route in the market.
    pub(super) targets: BTreeMap<&'static str, String>,
}

/// What one lane-set output asks of common truth: the declared bars to queue,
/// by derived route, and the derived routes to fault.
struct LanePlan {
    bars: Vec<(String, HeldBar)>,
    /// `(route, kind, the refusal's reason)`.
    faults: Vec<(String, FaultKind, String)>,
}

/// One lane fault common truth applied ([`RuntimeComposition::take_lane_faults`],
/// SB-40 (c)): a derived route's lane left uncorrected by a refusal — the
/// weekly roll-up's included — which reads `DEGRADED` until the provider's
/// recovery streak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneFault {
    pub route: String,
    pub instrument: String,
    pub kind: FaultKind,
    /// The refusal, as the lane stated it.
    pub reason: String,
    pub at_ns: i64,
}

/// How many [`LaneFault`]s common truth keeps between two takes; past it they
/// are counted, not kept ([`RuntimeComposition::take_lane_faults`]).
pub const LANE_FAULTS_KEPT: usize = 4_096;

/// The fault a lane's refusal is on the routes it leaves uncorrected:
/// `PARTIAL_BATCH` for a correction past the lane's window or a day the
/// calendar does not know, `MALFORMED` otherwise.
fn lane_fault(reason: &BarRejected) -> FaultKind {
    match reason {
        BarRejected::RevisionWindowClosed { .. } | BarRejected::CalendarUnknown(_) => {
            FaultKind::PartialBatch
        }
        _ => FaultKind::Malformed,
    }
}

impl LanePlan {
    /// Undeclared intermediates (`M1`, `D1` under `W1`) are not published; a
    /// refusal faults every declared route at or downstream of the lane that
    /// refused ([`lane_fault`]).
    fn of(
        output: &LaneOutput,
        targets: &BTreeMap<&'static str, String>,
        spec: &LaneSpec,
    ) -> LanePlan {
        let bars = output
            .emitted
            .iter()
            .filter_map(|(timeframe, bar)| {
                targets
                    .get(timeframe.code())
                    .map(|route| (route.clone(), *bar))
            })
            .collect();
        let mut faults = Vec::new();
        for (lane, reason) in &output.refused {
            let kind = lane_fault(reason);
            for timeframe in spec.downstream(*lane) {
                if let Some(route) = targets.get(timeframe.code()) {
                    faults.push((route.clone(), kind, reason.to_string()));
                }
            }
        }
        LanePlan { bars, faults }
    }

    /// The weekly lane's output ([`RuntimeComposition::with_weekly_from_daily`]):
    /// every bar it emits is a week, queued on `weekly_route`, and every
    /// refusal — the lane's, or a daily bar the lane could not read — faults
    /// that route.
    fn weekly(output: &LaneOutput, weekly_route: &str) -> LanePlan {
        LanePlan {
            bars: output
                .emitted
                .iter()
                .map(|(_, bar)| (weekly_route.to_string(), *bar))
                .collect(),
            faults: output
                .refused
                .iter()
                .map(|(_, reason)| {
                    (
                        weekly_route.to_string(),
                        lane_fault(reason),
                        reason.to_string(),
                    )
                })
                .collect(),
        }
    }
}

/// One entry of the bounded delivery queue.
enum Queued {
    /// A fact, from an adapter, a stream frame or the bar lanes.
    Fact(NormalizedFact),
    /// A session close for the bar lanes, queued behind the `S1` bars its
    /// flush produced so that the lanes see them first
    /// ([`RuntimeComposition::close_session`]).
    SessionClose {
        market: MarketId,
        close_ns: i64,
        received_ns: i64,
    },
}

pub struct RuntimeComposition {
    pub(super) boot: BootInputs,
    truth: CommonTruth,
    queue: VecDeque<(u64, Queued)>,
    /// The facts `queue` holds, by route: the per-route admission bound
    /// (`queue_capacity`) is read here, not by walking the queue — one enqueue walked it
    /// whole, so a step of N inputs cost N² (2026-10-22: most of the boot's journal replay
    /// at the KR open, and the tick's `inputs.drain`).
    queued_by_route: BTreeMap<String, usize>,
    next_seq: u64,
    last_time: Time,
    clock_healthy: bool,
    pipelines: BTreeMap<(String, ProviderId), (String, Pipeline)>,
    bar_lanes: Option<DerivedBars>,
    weekly: Option<WeeklyFromDaily>,
    /// Derived route → its declaration ([`RuntimeComposition::with_derived_facts`]).
    derived_facts: Option<BTreeMap<String, DerivedRoute>>,
    /// The fault profile a derived route's lane is built with: the boot's
    /// outcomes, one clean fact to be served ([`derived_lane_profile`]).
    derived_profile: Option<FaultProfile>,
    /// Latest session close applied, per market code.
    closed_sessions: BTreeMap<&'static str, i64>,
    /// The instant of the last freshness sweep that only tracked changes
    /// followed — [`RuntimeComposition::enqueue`], [`RuntimeComposition::drain`] and
    /// [`RuntimeComposition::publish_derived`], each lane they change named in
    /// `moved_since_sweep`; `None` once any other entry point touched common truth
    /// ([`RuntimeComposition::tick`]). See `sweep_tracked`.
    swept_at: Option<Time>,
    /// The lanes a tracked change touched since the sweep at `swept_at`.
    moved_since_sweep: BTreeSet<Key>,
    /// Retained until the corresponding tick actually commits.
    dirty_lanes: BTreeSet<Key>,
    /// Coverage is not past proof until its receipt is reached.
    pending_coverage: BTreeMap<i64, BTreeSet<Key>>,
    /// The lane faults applied since the last take (SB-40 (c)), at most
    /// [`LANE_FAULTS_KEPT`]; the rest counted in `lane_faults_dropped`.
    lane_faults: Vec<LaneFault>,
    lane_faults_dropped: usize,
    /// [`RuntimeConfigSnapshot::semantic_hash`] of the boot's configuration, which never changes
    /// after the boot: the hash clones and serializes the whole configuration, and every view
    /// stated it once per binding — 2026-10-20 the drain of one tick took up to 20 s.
    semantic_hash_memo: std::sync::OnceLock<String>,
    /// The boot configuration's hash ([`RuntimeComposition::config_hash`]), computed once: the
    /// configuration never changes after the boot, and readiness states it every host step
    /// (DESK-1101 P3-4 — a serialization and a hash of the whole configuration each time).
    config_hash_memo: std::sync::OnceLock<String>,
    /// Each observation's freshness deadline ([`FreshMemo`]), shared by the sweep and the views.
    fresh_memo: FreshMemo,
    /// Binding ids and their indexes per market, built once: a view named every one.
    binding_slots: std::sync::OnceLock<BindingSlots>,
    /// Every lane holding a fresh sample of a healthy provider, under the soonest deadline of
    /// those samples ([`RuntimeComposition::sweep_tracked`]): a new instant past a deadline sweeps
    /// the lanes under it, and no other lane can be charged then. Rebuilt by every full walk;
    /// a lane may sit under an older, earlier deadline too (it is swept then, and found fresh).
    stale_due: BTreeMap<i64, BTreeSet<Key>>,
    /// Lanes holding a fresh sample of a healthy provider whose deadline the calendar cannot
    /// place: swept at every new instant.
    stale_unknown: BTreeSet<Key>,
    /// Whether [`Self::stale_due`] and [`Self::stale_unknown`] cover every lane: set by a full
    /// walk, cleared when the lanes are replaced wholesale (`restore_lane_checkpoints`).
    stale_index_valid: bool,
    /// [`SWEEP_COALESCE`], copied at construction.
    coalesce_sweeps: bool,
    /// Full lane walks, and new instants that did not need one.
    sweeps_full: u64,
    sweeps_kept: u64,
}

/// Capability ids parallel to `boot.config.bindings`, grouped by market code.
struct BindingSlots {
    ids: Vec<CapabilityId>,
    by_market: BTreeMap<&'static str, Vec<usize>>,
}

impl BindingSlots {
    fn from_bindings(bindings: &[CapabilityBinding]) -> Self {
        let mut ids = Vec::with_capacity(bindings.len());
        let mut by_market: BTreeMap<&'static str, Vec<usize>> = BTreeMap::new();
        for (index, binding) in bindings.iter().enumerate() {
            ids.push(CapabilityId(binding.capability.clone()));
            by_market
                .entry(binding.market.code())
                .or_default()
                .push(index);
        }
        Self { ids, by_market }
    }
}

impl RuntimeComposition {
    /// The boot configuration's semantic hash, computed once ([`Self::semantic_hash_memo`]).
    pub(super) fn semantic_hash(&self) -> Result<String> {
        if let Some(hash) = self.semantic_hash_memo.get() {
            return Ok(hash.clone());
        }
        let hash = self.boot.config.semantic_hash()?;
        let _ = self.semantic_hash_memo.set(hash.clone());
        Ok(hash)
    }

    pub fn new(boot: BootInputs, now: Time) -> Result<Self> {
        if now.unix_ns < 0 || now.monotonic_ns < 0 {
            return Err(contract("invalid boot clock"));
        }
        Ok(Self {
            boot,
            truth: CommonTruth::default(),
            queue: VecDeque::new(),
            queued_by_route: BTreeMap::new(),
            next_seq: 1,
            last_time: now,
            clock_healthy: true,
            pipelines: BTreeMap::new(),
            bar_lanes: None,
            weekly: None,
            derived_facts: None,
            derived_profile: None,
            closed_sessions: BTreeMap::new(),
            swept_at: None,
            moved_since_sweep: BTreeSet::new(),
            dirty_lanes: BTreeSet::new(),
            pending_coverage: BTreeMap::new(),
            lane_faults: Vec::new(),
            lane_faults_dropped: 0,
            semantic_hash_memo: std::sync::OnceLock::new(),
            config_hash_memo: std::sync::OnceLock::new(),
            fresh_memo: FreshMemo::default(),
            binding_slots: std::sync::OnceLock::new(),
            stale_due: BTreeMap::new(),
            stale_unknown: BTreeSet::new(),
            stale_index_valid: false,
            coalesce_sweeps: SWEEP_COALESCE.with(Cell::get),
            sweeps_full: 0,
            sweeps_kept: 0,
        })
    }

    /// Full freshness walks since construction, and new instants whose walk was skipped because
    /// no healthy sample could have gone stale by then ([`RuntimeComposition::sweep_tracked`]).
    pub const fn sweep_counts(&self) -> (u64, u64) {
        (self.sweeps_full, self.sweeps_kept)
    }

    fn binding_slots(&self) -> &BindingSlots {
        if self.binding_slots.get().is_none() {
            let _ = self
                .binding_slots
                .set(BindingSlots::from_bindings(&self.boot.config.bindings));
        }
        self.binding_slots
            .get()
            .expect("binding slots were just stored")
    }

    /// SHA-256 over the common truth a decision reads (DESK-1101 P3-4 — two runs that hold the
    /// same truth state the same digest, one changed field changes it): the engine clock and its
    /// health, the delivery numbering and what is still queued, every lane in route · instrument
    /// order — its provider health as a checkpoint at the engine clock (state, clean streak, last
    /// good, watermark, transient), each sample's revision digest, observation counts, the
    /// conflict latch and the backpressure mark — the sessions sources covered without a row, and
    /// the lanes still dirty. Derived bars and facts are lanes' samples here; the bar lanes'
    /// half-built intervals are not (they publish into these lanes when they complete).
    pub fn decision_fingerprint(&self) -> Result<String> {
        let mut out = Vec::new();
        out.extend(self.last_time.unix_ns.to_le_bytes());
        out.extend(self.last_time.monotonic_ns.to_le_bytes());
        out.push(u8::from(self.clock_healthy));
        out.extend(self.next_seq.to_le_bytes());
        out.extend((self.queue.len() as u64).to_le_bytes());
        let at = self.last_time.unix_ns.max(0);
        for (route, by_inst) in &self.truth.lanes {
            for (instrument, lane) in by_inst {
                push_str(&mut out, route);
                push_str(&mut out, instrument);
                let health = lane.health.health_checkpoint(at)?;
                push_bytes(&mut out, &serde_json::to_vec(&health)?);
                out.extend((lane.digests.len() as u64).to_le_bytes());
                for (provider, digest) in &lane.digests {
                    push_str(&mut out, provider.as_str());
                    push_str(&mut out, digest);
                }
                out.extend((lane.observations.len() as u64).to_le_bytes());
                for (provider, count) in &lane.observations {
                    push_str(&mut out, provider.as_str());
                    out.extend(count.to_le_bytes());
                }
                match lane.conflict {
                    Some(conflict) => {
                        out.push(1);
                        out.extend(conflict.occurred_at_ns.to_le_bytes());
                        out.extend(conflict.revision.to_le_bytes());
                    }
                    None => out.push(0),
                }
                match lane.pressure_after {
                    Some(after) => {
                        out.push(1);
                        out.extend(after.to_le_bytes());
                    }
                    None => out.push(0),
                }
            }
        }
        out.push(b'|');
        for (route, by_inst) in &self.truth.covered {
            for (instrument, marks) in by_inst {
                push_str(&mut out, route);
                push_str(&mut out, instrument);
                out.extend((marks.len() as u64).to_le_bytes());
                for (occurred, (available, ingested)) in marks {
                    out.extend(occurred.to_le_bytes());
                    out.extend(available.to_le_bytes());
                    out.extend(ingested.to_le_bytes());
                }
            }
        }
        out.push(b'|');
        for (route, instrument) in &self.dirty_lanes {
            push_str(&mut out, route);
            push_str(&mut out, instrument);
        }
        Ok(digest(&out))
    }

    /// The lane faults applied since the last take, and how many past
    /// [`LANE_FAULTS_KEPT`] were only counted (SB-40 (c)). A fault changes
    /// nothing here: it is a report of what `publish` already applied.
    pub fn take_lane_faults(&mut self) -> (Vec<LaneFault>, usize) {
        (
            std::mem::take(&mut self.lane_faults),
            std::mem::take(&mut self.lane_faults_dropped),
        )
    }

    /// Whether any input has reached this composition: every declaration
    /// (bar lanes, the weekly lane, derived facts) is made before the first.
    fn started(&self) -> bool {
        self.next_seq != 1
            || !self.truth.lanes.is_empty()
            || !self.truth.covered.is_empty()
            || !self.pipelines.is_empty()
            || !self.closed_sessions.is_empty()
            || self
                .bar_lanes
                .as_ref()
                .is_some_and(|bars| !bars.lanes.is_empty())
            || self
                .weekly
                .as_ref()
                .is_some_and(|weekly| !weekly.lanes.is_empty())
    }

    /// Declares the bar lanes (`bars.rs`, "Derived lanes"): in every market
    /// with an `OHLCV.S1` binding, each drained `S1` bar is rolled up into
    /// `M1` and into every timeframe of `timeframes`, and each of those is
    /// emitted as an `OHLCV.<TF>` fact on the route the boot binds that
    /// capability to in the same market. A derived fact joins the queue behind
    /// everything already queued, with the next engine delivery sequence, so
    /// it is drained — and viewed — after the source fact that produced it and
    /// within the same drain. It skips the per-route admission bound: its
    /// producer is the drain itself, which can neither retry nor drop it, and
    /// one source bar yields at most a first version and a correction per
    /// declared timeframe. A lane that refuses a source is a row-scoped fault
    /// on each derived route it leaves uncorrected (`PARTIAL_BATCH` for a
    /// correction past the lane's window or a day the calendar does not know,
    /// `MALFORMED` otherwise), never a silent skip. A derived route's lane is
    /// served from its first clean bar on (and after a fault, from the next
    /// clean one), as a derived fact's is ([`derived_lane_profile`]): the
    /// provider's clean streak is the source route's to prove, and a streak
    /// counted in derived bars is counted in hours — 2026-09-29, `KIS_WS`
    /// hysteresis 3: no KR `OHLCV.H1` was served before 12:00 (its third bar),
    /// and one late print resetting the streak held a US `H1` from being
    /// served all session.
    ///
    /// `timeframes` is the caller's — the bar capabilities the active packages
    /// declare; nothing else is derived, and a composition that never calls
    /// this derives nothing. `D1`/`W1` in particular are an explicit choice: a
    /// derived daily bar is the continuous-session aggregate, not the
    /// exchange's official bar (`bars.rs`, "Derived lanes"), so the boot binds
    /// `OHLCV.D1`/`W1` to provider routes unless a composition declares them
    /// here — and then their routes take derived bars only. `session_policy`
    /// must be the one the `S1` bars were aggregated under. Refused: a second
    /// declaration, one after the first input, an empty list, `S1`, `D1`/`W1`
    /// under a policy other than `RegularOnly`, `D1`/`W1` next to a declared
    /// weekly lane ([`RuntimeComposition::with_weekly_from_daily`] — a second
    /// source of the week), no `OHLCV.S1` binding at all, a declared timeframe
    /// with no binding next to an `S1` one, and a derived route that does not
    /// admit every provider of its source route.
    pub fn with_bar_lanes(
        self,
        timeframes: &[Timeframe],
        session_policy: SessionPolicy,
    ) -> Result<Self> {
        self.with_bar_lanes_by_market(timeframes, session_policy, &[])
    }

    /// [`RuntimeComposition::with_bar_lanes_by_market`] with one tape for
    /// every market.
    pub fn with_bar_lanes_from(
        self,
        timeframes: &[Timeframe],
        session_policy: SessionPolicy,
        source: Timeframe,
    ) -> Result<Self> {
        let sources: Vec<(MarketId, Timeframe)> = MarketId::ALL
            .into_iter()
            .map(|market| (market, source))
            .collect();
        self.with_bar_lanes_by_market(timeframes, session_policy, &sources)
    }

    /// [`RuntimeComposition::with_bar_lanes`] from a tape chosen per market
    /// (`sources`; a market absent takes `S1`): `S1` is exactly
    /// `with_bar_lanes`; `M1` takes that market's lanes from its `OHLCV.M1`
    /// binding — a minute tape's completed bars (`bars.rs`, "Minute intake")
    /// — and its `OHLCV.S1` route feeds no lane. One tape per instrument: a
    /// lane fed from both would derive one interval twice and latch the two
    /// as a conflict. A declared timeframe that is a market's own tape is not
    /// derived in that market (SB-47: `M1` declared is the US lane rolled from
    /// `S1`, while KR's `M1` is its minute tape itself). Refused besides: a
    /// tape other than `S1`/`M1`, and a declared timeframe no market derives
    /// (it is every bound market's tape).
    pub fn with_bar_lanes_by_market(
        mut self,
        timeframes: &[Timeframe],
        session_policy: SessionPolicy,
        sources: &[(MarketId, Timeframe)],
    ) -> Result<Self> {
        let sources: BTreeMap<&'static str, Timeframe> = sources
            .iter()
            .map(|(market, tape)| (market.code(), *tape))
            .collect();
        for source in sources.values() {
            if !matches!(source, Timeframe::S1 | Timeframe::M1) {
                return Err(contract(format!(
                    "bar lanes take an S1 or an M1 tape, not {}",
                    source.code()
                )));
            }
        }
        let tape_of =
            |market: MarketId| sources.get(market.code()).copied().unwrap_or(Timeframe::S1);
        let source_bars = sources
            .values()
            .map(|tape| tape.code())
            .chain([Timeframe::S1.code()])
            .collect::<BTreeSet<&str>>()
            .into_iter()
            .map(|code| format!("{OHLCV_FAMILY}.{code}"))
            .collect::<Vec<_>>()
            .join("/");
        if self.bar_lanes.is_some() {
            return Err(contract("bar lanes are declared once"));
        }
        if self.started() {
            return Err(contract("bar lanes are declared before the first input"));
        }
        let spec = LaneSpec::new(timeframes, session_policy).map_err(contract)?;
        if self.weekly.is_some() && (spec.declares(Timeframe::D1) || spec.declares(Timeframe::W1)) {
            return Err(contract(
                "D1 and W1 come from the provider's daily bars and the weekly lane here; \
                 bar lanes deriving them from S1 would be a second source",
            ));
        }
        let mut routes = BTreeMap::new();
        let mut derived = BTreeSet::new();
        for source in self.boot.config.bindings.iter().filter(|binding| {
            binding.capability == format!("{OHLCV_FAMILY}.{}", tape_of(binding.market).code())
        }) {
            let source_route = self.boot.registry.route(&source.route)?;
            let mut targets = BTreeMap::new();
            for timeframe in spec.declared() {
                // The market's own tape is not derived from itself (SB-47).
                if *timeframe == tape_of(source.market) {
                    continue;
                }
                let capability = format!("{OHLCV_FAMILY}.{}", timeframe.code());
                let binding = self
                    .boot
                    .config
                    .bindings
                    .iter()
                    .find(|binding| {
                        binding.market == source.market && binding.capability == capability
                    })
                    .ok_or_else(|| {
                        contract(format!(
                            "{capability} is derived from {} but has no {} binding",
                            source.route, source.market
                        ))
                    })?;
                let route = self.boot.registry.route(&binding.route)?;
                let admits = |provider: &ProviderId| {
                    route.primary == *provider || route.fallback.contains(provider)
                };
                if !admits(&source_route.primary) || !source_route.fallback.iter().all(admits) {
                    return Err(contract(format!(
                        "route {} does not admit every provider of {}",
                        binding.route, source.route
                    )));
                }
                targets.insert(timeframe.code(), binding.route.clone());
                derived.insert(binding.route.clone());
            }
            routes.insert(
                source.route.clone(),
                SourceRoute {
                    market: source.market,
                    tape: tape_of(source.market),
                    targets,
                },
            );
        }
        if routes.is_empty() {
            return Err(contract(format!(
                "no {source_bars} binding to derive bars from"
            )));
        }
        if let Some(underived) = spec.declared().iter().find(|timeframe| {
            routes
                .values()
                .all(|source| !source.targets.contains_key(timeframe.code()))
        }) {
            return Err(contract(format!(
                "{} is the tape the lanes take in every bound market, not a derived timeframe",
                underived.code()
            )));
        }
        self.derived_profile = Some(derived_lane_profile(&self.boot.profile)?);
        self.bar_lanes = Some(DerivedBars {
            spec,
            sources: MarketId::ALL
                .into_iter()
                .map(|market| (market.code(), tape_of(market)))
                .collect(),
            routes,
            derived,
            lanes: BTreeMap::new(),
        });
        Ok(self)
    }

    /// Declares the weekly lane (`bars.rs`, "Weekly lane"; `WAVE4_CONTRACT`
    /// C10): in every market that binds both `OHLCV.D1` and `OHLCV.W1`, each
    /// drained `D1` fact — the provider's official daily bar — is rolled up
    /// into its ISO week, and the week is emitted as an `OHLCV.W1` fact on the
    /// `W1` route once a daily bar has witnessed it over: the bar of the week's
    /// last trading day, or a later week's first. Never from `S1`.
    ///
    /// A weekly fact carries the daily bars' provider and joins the queue like
    /// a derived bar ([`RuntimeComposition::with_bar_lanes`]): behind
    /// everything already queued, with the next engine delivery sequence, past
    /// the per-route admission bound — its producer is the drain itself, which
    /// can neither retry nor drop it. Every daily bar reaches the lane before
    /// the duplicate and old-revision checks, so a correction of an older day
    /// revises its week. The `W1` route takes weekly bars derived here and
    /// nothing else. A daily bar the lane refuses is a row-scoped fault on the
    /// `W1` route (`PARTIAL_BATCH` for a correction older than the lane still
    /// corrects or a day the calendar does not know, `MALFORMED` otherwise),
    /// never a silent skip.
    ///
    /// Refused: a second declaration, one after the first input, `D1` or `W1`
    /// declared as a bar lane (a daily bar that is not the exchange's, or a
    /// second source of the week), a market with two `OHLCV.D1` or two
    /// `OHLCV.W1` bindings, no market binding both, and a `W1` route that does
    /// not admit every provider of its market's `D1` route.
    pub fn with_weekly_from_daily(mut self) -> Result<Self> {
        if self.weekly.is_some() {
            return Err(contract("the weekly lane is declared once"));
        }
        if self.started() {
            return Err(contract(
                "the weekly lane is declared before the first input",
            ));
        }
        if self.bar_lanes.as_ref().is_some_and(|lanes| {
            lanes.spec.declares(Timeframe::D1) || lanes.spec.declares(Timeframe::W1)
        }) {
            return Err(contract(
                "the bar lanes derive D1 or W1 from S1; the weekly lane rolls up the provider's \
                 daily bars and would be a second source",
            ));
        }
        let bound = |market: MarketId, capability: &str| -> Vec<&CapabilityBinding> {
            self.boot
                .config
                .bindings
                .iter()
                .filter(|binding| binding.market == market && binding.capability == capability)
                .collect()
        };
        let mut routes = BTreeMap::new();
        let mut derived = BTreeSet::new();
        for market in MarketId::ALL {
            let (daily, weekly) = (bound(market, DAILY_BARS), bound(market, WEEKLY_BARS));
            let (daily, weekly) = match (daily.as_slice(), weekly.as_slice()) {
                ([], _) | (_, []) => continue,
                ([daily], [weekly]) => (*daily, *weekly),
                _ => {
                    return Err(contract(format!(
                        "{market} binds {DAILY_BARS} or {WEEKLY_BARS} more than once; the weekly \
                         lane needs one daily source and one weekly route"
                    )));
                }
            };
            let source = self.boot.registry.route(&daily.route)?;
            let target = self.boot.registry.route(&weekly.route)?;
            let admits = |provider: &ProviderId| {
                target.primary == *provider || target.fallback.contains(provider)
            };
            if !admits(&source.primary) || !source.fallback.iter().all(admits) {
                return Err(contract(format!(
                    "route {} does not admit every provider of {}",
                    weekly.route, daily.route
                )));
            }
            routes.insert(daily.route.clone(), weekly.route.clone());
            derived.insert(weekly.route.clone());
        }
        if routes.is_empty() {
            return Err(contract(format!(
                "no market binds both {DAILY_BARS} and {WEEKLY_BARS}"
            )));
        }
        self.weekly = Some(WeeklyFromDaily {
            routes,
            derived,
            lanes: BTreeMap::new(),
        });
        Ok(self)
    }

    /// Declares the routes that take the facts the host derives from common
    /// truth (`derive.rs`: daily features, breakout and zone structure,
    /// session activity): every binding, in any market, of each capability in
    /// `capabilities`.
    ///
    /// A derived fact enters through [`RuntimeComposition::publish_derived`]
    /// only, carrying its route's registered primary provider — the provider
    /// a deployment registers there is the one whose transport faults and
    /// resyncs the derived datum then shares. It joins the queue like a
    /// derived bar: behind everything already queued, with the next engine
    /// delivery sequence, past the per-route admission bound — its producer
    /// consumes this composition's own drains and can neither retry nor drop
    /// it. The routes take nothing from outside: a provider's fact there would
    /// be a second source of a derived datum. A derived route's lane is served
    /// from its first clean fact on (and after a fault, from the next clean
    /// one): the provider's fault outcomes and resync rule apply to it, its
    /// clean-streak does not ([`derived_lane_profile`]).
    ///
    /// Refused: a second declaration, one after the first input, an empty
    /// list, a capability named twice, a bar capability (`OHLCV.<TF>` — bars
    /// come from providers, the bar lanes or the weekly lane), and a
    /// capability no binding names.
    pub fn with_derived_facts(mut self, capabilities: &[&str]) -> Result<Self> {
        if self.derived_facts.is_some() {
            return Err(contract("derived facts are declared once"));
        }
        if self.started() {
            return Err(contract(
                "derived facts are declared before the first input",
            ));
        }
        if capabilities.is_empty() {
            return Err(contract("derived facts need at least one capability"));
        }
        let mut seen = BTreeSet::new();
        let mut routes = BTreeMap::new();
        for capability in capabilities {
            if !seen.insert(*capability) {
                return Err(contract(format!("{capability} is declared twice")));
            }
            let id = CapabilityId((*capability).to_string());
            if id.split().0 == OHLCV_FAMILY {
                return Err(contract(format!(
                    "{capability} is a bar; bars come from providers, the bar lanes or the \
                     weekly lane"
                )));
            }
            let mut bound = false;
            for binding in self
                .boot
                .config
                .bindings
                .iter()
                .filter(|binding| binding.capability == *capability)
            {
                bound = true;
                let provider = self.boot.registry.route(&binding.route)?.primary.clone();
                routes.insert(
                    binding.route.clone(),
                    DerivedRoute {
                        market: binding.market,
                        capability: id.clone(),
                        route: binding.route.clone(),
                        provider,
                    },
                );
            }
            if !bound {
                return Err(contract(format!(
                    "{capability} has no binding to derive it onto"
                )));
            }
        }
        self.derived_profile = Some(derived_lane_profile(&self.boot.profile)?);
        self.derived_facts = Some(routes);
        Ok(self)
    }

    /// The tape `market`'s declared bar lanes take (`S1` or `M1`); `None`
    /// when no lane is declared.
    pub fn lane_source(&self, market: MarketId) -> Option<Timeframe> {
        self.bar_lanes.as_ref().map(|lanes| {
            lanes
                .sources
                .get(market.code())
                .copied()
                .unwrap_or(Timeframe::S1)
        })
    }

    /// What a lake seed of `market`'s bar lanes rolls up with
    /// (`lake_intraday.rs`): the declared lane spec, the market's tape route,
    /// the provider registered as that route's primary — the provider every
    /// derived bar of the tape carries — and the derived route of each
    /// declared timeframe. `None` when no lane is declared or the market binds
    /// no tape route. Refused: a market whose lanes take two tape routes — a
    /// seeded bar could not say which provider it stands for.
    pub(super) fn bar_lane_seed_plan(&self, market: MarketId) -> Result<Option<LaneSeedPlan>> {
        let Some(lanes) = self.bar_lanes.as_ref() else {
            return Ok(None);
        };
        let mut tapes = lanes
            .routes
            .iter()
            .filter(|(_, source)| source.market == market);
        let Some((route, source)) = tapes.next() else {
            return Ok(None);
        };
        if tapes.next().is_some() {
            return Err(contract(format!(
                "{market} bar lanes take more than one tape route; a seed cannot name its provider"
            )));
        }
        Ok(Some(LaneSeedPlan {
            spec: lanes.spec.clone(),
            tape_route: route.clone(),
            provider: self.boot.registry.route(route)?.primary.clone(),
            targets: source.targets.clone(),
        }))
    }

    /// Hands common truth bars a lake seed rolled up for the derived bar
    /// routes (`lake_intraday.rs`, "Into common truth"): each is queued
    /// behind everything already queued, with the next engine delivery
    /// sequence, and drained like a bar the lanes derived — the caller drains
    /// (the runner's own drain, which observes the views into the bar store
    /// and hands them to the derivation).
    ///
    /// A seed only fills an empty lane: a fact whose `(route, instrument)`
    /// lane already holds a sample, or has a fact queued, is not delivered —
    /// the live tape's bars, or the journal's, are newer than any seed, and a
    /// seed of the same interval could only latch a conflict. Every fact must
    /// be on a declared derived bar route of a fixed-width timeframe, in that
    /// route's market, carry a provider the route admits, and pass the PIT-4
    /// check at `now`; a single one that does not refuses the whole call, and
    /// nothing is queued. Two facts for one lane are refused too. Returns how
    /// many were queued.
    pub fn seed_bar_lanes(&mut self, facts: Vec<NormalizedFact>, now: Time) -> Result<usize> {
        self.tick(now)?;
        let lanes = self
            .bar_lanes
            .as_ref()
            .ok_or_else(|| contract("no bar lanes are declared"))?;
        let mut lanes_named = BTreeSet::new();
        for fact in &facts {
            if !lanes.derived.contains(&fact.route) {
                return Err(contract(format!(
                    "{} is not a derived bar route; a seed fills derived bar lanes only",
                    fact.route
                )));
            }
            let binding = self.binding(&fact.route)?;
            let fixed_width = super::bars::bar_timeframe(&CapabilityId(binding.capability.clone()))
                .and_then(super::bars::interval_ns)
                .is_some();
            if !fixed_width {
                return Err(contract(format!(
                    "{} is not a fixed-width bar route; a seed fills intraday lanes only",
                    fact.route
                )));
            }
            let route = self.boot.registry.route(&fact.route)?;
            if fact.market != binding.market
                || (route.primary != fact.provider && !route.fallback.contains(&fact.provider))
            {
                return Err(contract(format!(
                    "a seeded bar on {} carries {} {}, which the route does not admit",
                    fact.route, fact.market, fact.provider
                )));
            }
            fact.validate(now.unix_ns).map_err(contract)?;
            if !lanes_named.insert((fact.route.as_str(), fact.instrument.as_str())) {
                return Err(contract(format!(
                    "two seeded bars for {} on {}",
                    fact.instrument, fact.route
                )));
            }
        }
        drop(lanes_named);
        let mut queued = 0;
        for fact in facts {
            let held = self
                .truth
                .lane(&fact.route, &fact.instrument)
                .is_some_and(|lane| !lane.samples.is_empty());
            let waiting = self.queue.iter().any(|(_, item)| {
                matches!(item, Queued::Fact(other)
                    if other.route == fact.route && other.instrument == fact.instrument)
            });
            if held || waiting {
                continue;
            }
            self.deliver(Queued::Fact(fact))?;
            queued += 1;
        }
        Ok(queued)
    }

    /// The routes [`RuntimeComposition::with_derived_facts`] declared, in
    /// route order; empty when nothing was declared.
    pub fn derived_routes(&self) -> Vec<DerivedRoute> {
        self.derived_facts
            .as_ref()
            .map(|routes| routes.values().cloned().collect())
            .unwrap_or_default()
    }

    /// The boot calendar of `market`, shared — what a `BarStore` reads its
    /// `D1`/`W1` lanes against (`BarStore::with_calendar`), so the store and
    /// common truth consult one table.
    pub fn calendar_handle(&self, market: MarketId) -> Arc<dyn MarketCalendar + Send + Sync> {
        self.boot.calendar_handle(market)
    }

    pub fn config_hash(&self) -> Result<String> {
        if let Some(hash) = self.config_hash_memo.get() {
            return Ok(hash.clone());
        }
        let hash = self.boot.config.config_hash()?;
        let _ = self.config_hash_memo.set(hash.clone());
        Ok(hash)
    }
    pub fn clock_healthy(&self) -> bool {
        self.clock_healthy
    }

    fn binding(&self, route: &str) -> Result<&CapabilityBinding> {
        self.boot
            .config
            .bindings
            .iter()
            .find(|b| b.route == route)
            .ok_or_else(|| contract(format!("unknown bound route: {route}")))
    }

    fn ensure_lane(&mut self, route: &str, instrument: &str) -> Result<Key> {
        let key = (route.to_string(), instrument.to_string());
        if self.truth.lane_key(&key).is_none() {
            let lane = self.make_lane(route)?;
            self.truth.insert_lane(key.clone(), lane);
            self.dirty_lanes.insert(key.clone());
        }
        Ok(key)
    }

    fn make_lane(&self, route: &str) -> Result<Lane> {
        let binding = self.binding(route)?;
        // A derived fact's route and a derived bar lane's are served from
        // their first clean fact ([`derived_lane_profile`]).
        let derived = self
            .derived_facts
            .as_ref()
            .is_some_and(|routes| routes.contains_key(route))
            || self
                .bar_lanes
                .as_ref()
                .is_some_and(|lanes| lanes.derived.contains(route));
        let profile = match &self.derived_profile {
            Some(profile) if derived => profile.clone(),
            _ => self.boot.profile.clone(),
        };
        let health = Orchestrator::new(
            self.boot.registry.health_route(route)?,
            profile,
            binding.freshness_ns,
            self.last_time.unix_ns,
        )?;
        Ok(Lane {
            health,
            samples: BTreeMap::new(),
            digests: BTreeMap::new(),
            pressure_after: None,
            observations: BTreeMap::new(),
            conflict: None,
            status_memo: OnceLock::new(),
        })
    }

    /// Capture actual samples, receipt/recovery memory and known no-trade
    /// statements. Future coverage is not past proof. Absence is `None`.
    pub fn lane_checkpoint(
        &self,
        route: &str,
        instrument: &str,
    ) -> Result<Option<TruthLaneCheckpoint>> {
        if !self.queue.is_empty() {
            return Err(contract("checkpoint requires a drained delivery queue"));
        }
        self.binding(route)?;
        let key = (route.to_string(), instrument.to_string());
        let lane = self.truth.lane_key(&key);
        let marks = self.truth.covered_key(&key);
        if lane.is_none() && marks.is_none() {
            return Ok(None);
        }
        let at = self.last_time.unix_ns;
        let covered = marks
            .into_iter()
            .flat_map(|marks| marks.iter())
            .filter(|(_, (_, ingested))| *ingested <= at)
            .map(|(occurred, (available, ingested))| CoveredSession {
                instrument: instrument.into(),
                occurred_at_ns: *occurred,
                available_at_ns: *available,
                ingested_at_ns: *ingested,
            })
            .collect::<Vec<_>>();
        if lane.is_none() && covered.is_empty() {
            return Ok(None);
        }
        Ok(Some(TruthLaneCheckpoint {
            schema: "truth_lane.v1".into(),
            semantic_config_hash: self.semantic_hash()?,
            route: route.into(),
            instrument: instrument.into(),
            captured_at_ns: at,
            health: lane
                .map(|lane| lane.health.health_checkpoint(at))
                .transpose()?,
            samples: lane
                .into_iter()
                .flat_map(|lane| lane.samples.values().map(|sample| (**sample).clone()))
                .collect(),
            pressure_after: lane.and_then(|lane| lane.pressure_after),
            observations: lane
                .map(|lane| lane.observations.clone())
                .unwrap_or_default(),
            conflict: lane.and_then(|lane| lane.conflict),
            covered,
        }))
    }

    /// Restore into a fresh, already declared composition, in one atomic
    /// memory replacement. `next_seq` comes from the committed header's
    /// delivery watermark; no new observation/success/replay is performed.
    pub fn restore_lane_checkpoints(
        &mut self,
        saved: &[TruthLaneCheckpoint],
        next_seq: u64,
    ) -> Result<()> {
        if !self.truth.lanes.is_empty()
            || !self.truth.covered.is_empty()
            || !self.queue.is_empty()
            || self.next_seq != 1
            || next_seq == 0
        {
            return Err(contract(
                "truth checkpoint restore requires a fresh composition and a valid delivery watermark",
            ));
        }
        let expected = self.semantic_hash()?;
        let mut staged = CommonTruth::default();
        let mut keys = BTreeSet::new();
        for row in saved {
            row.validate_boundary()?;
            if row.schema != "truth_lane.v1"
                || row.semantic_config_hash != expected
                || row.instrument.trim().is_empty()
                || row.instrument.len() > 256
                || row.captured_at_ns < 0
                || row.captured_at_ns > self.last_time.unix_ns
                || row.pressure_after.is_some_and(|after| after > next_seq)
            {
                return Err(contract(
                    "invalid truth checkpoint identity/configuration/receipt boundary",
                ));
            }
            let key = (row.route.clone(), row.instrument.clone());
            if !keys.insert(key.clone()) {
                return Err(contract("truth checkpoint records a lane twice"));
            }
            let binding = self.binding(&row.route)?;
            let mut lane = self.make_lane(&row.route)?;
            if let Some(health) = &row.health {
                if health.captured_at_ns() != row.captured_at_ns {
                    return Err(contract(
                        "health and truth checkpoint receipt boundaries differ",
                    ));
                }
                lane.health_mut()
                    .restore_health_checkpoint(health, row.captured_at_ns)?;
            } else if !row.samples.is_empty()
                || !row.observations.is_empty()
                || row.pressure_after.is_some()
                || row.conflict.is_some()
            {
                return Err(contract(
                    "truth checkpoint has observations without their health memory",
                ));
            }
            for sample in &row.samples {
                sample.validate(row.captured_at_ns).map_err(contract)?;
                if sample.route != row.route
                    || sample.instrument != row.instrument
                    || sample.market != binding.market
                {
                    return Err(contract(
                        "truth checkpoint sample belongs to another lane/market",
                    ));
                }
                lane.health.health(&sample.provider)?;
                if lane
                    .samples
                    .insert(sample.provider.clone(), Arc::new(sample.clone()))
                    .is_some()
                {
                    return Err(contract("truth checkpoint repeats a serving provider"));
                }
                lane.digests.insert(
                    sample.provider.clone(),
                    digest(&serde_json::to_vec(sample)?),
                );
            }
            for provider in row.observations.keys() {
                if !lane.samples.contains_key(provider) {
                    return Err(contract(
                        "truth checkpoint counts a provider without a sample",
                    ));
                }
            }
            if let Some(conflict) = row.conflict
                && (conflict.occurred_at_ns < 0
                    || conflict.occurred_at_ns > row.captured_at_ns
                    || lane.health.capability_status(&row.route)?.state != Quality::Conflicted)
            {
                return Err(contract(
                    "truth checkpoint conflict provenance disagrees with its health",
                ));
            }
            let mut marks = BTreeMap::new();
            for covered in &row.covered {
                if covered.instrument != row.instrument
                    || covered.occurred_at_ns < 0
                    || covered.occurred_at_ns > covered.available_at_ns
                    || covered.available_at_ns > covered.ingested_at_ns
                    || covered.ingested_at_ns > row.captured_at_ns
                    || marks
                        .insert(
                            covered.occurred_at_ns,
                            (covered.available_at_ns, covered.ingested_at_ns),
                        )
                        .is_some()
                {
                    return Err(contract(
                        "truth checkpoint coverage is duplicated, foreign or outside its PIT boundary",
                    ));
                }
            }
            lane.pressure_after = row.pressure_after;
            lane.observations = row.observations.clone();
            lane.conflict = row.conflict;
            if row.health.is_some() {
                staged.insert_lane(key.clone(), lane);
            }
            if !marks.is_empty() {
                staged.insert_covered(key, marks);
            }
        }
        self.truth = staged;
        self.next_seq = next_seq;
        self.dirty_lanes.clear();
        // Every lane is new: the deadline index is of the old ones, so the next new instant walks
        // every lane (the same instant sweeps what it always swept).
        self.stale_index_valid = false;
        Ok(())
    }

    pub fn truth_checkpoint_delta(&self) -> Result<TruthCheckpointDelta> {
        if !self.queue.is_empty() {
            return Err(contract("checkpoint requires a drained delivery queue"));
        }
        let mut lanes = Vec::with_capacity(self.dirty_lanes.len());
        for (route, instrument) in &self.dirty_lanes {
            if let Some(row) = self.lane_checkpoint(route, instrument)? {
                lanes.push(row);
            }
        }
        let delta = TruthCheckpointDelta {
            schema: "truth_delta.v1".into(),
            semantic_config_hash: self.semantic_hash()?,
            captured_at_ns: self.last_time.unix_ns,
            delivery_watermark: self.next_seq,
            clock_healthy: self.clock_healthy,
            lanes,
        };
        delta.validate()?;
        Ok(delta)
    }

    /// Restore only common-truth/clock protection into a fresh composition.
    /// The runner must separately reconstruct stream/roll-up/derivation state.
    pub fn restore_truth_projection(&mut self, saved: &StoredTruthCheckpoint) -> Result<()> {
        saved.header.validate()?;
        if saved.tick_seq == 0
            || saved.journal_seq == 0
            || !saved.header.lanes.is_empty()
            || saved.header.semantic_config_hash != self.semantic_hash()?
            || saved.header.captured_at_ns > self.last_time.unix_ns
            || saved.lanes.iter().any(|lane| {
                lane.captured_at_ns > saved.header.captured_at_ns
                    || lane
                        .pressure_after
                        .is_some_and(|after| after > saved.header.delivery_watermark)
            })
        {
            return Err(contract(
                "invalid stored truth projection boundary/configuration",
            ));
        }
        self.restore_lane_checkpoints(&saved.lanes, saved.header.delivery_watermark)?;
        self.clock_healthy = saved.header.clock_healthy;
        self.swept_at = None;
        Ok(())
    }

    /// Acknowledge only content the successful tick persisted. A late or
    /// partial acknowledgement cannot discard newer observations/faults.
    pub fn acknowledge_truth_checkpoint(&mut self, saved: &TruthCheckpointDelta) -> Result<()> {
        saved.validate()?;
        if saved.captured_at_ns != self.last_time.unix_ns
            || saved.delivery_watermark != self.next_seq
            || saved.clock_healthy != self.clock_healthy
            || saved.semantic_config_hash != self.semantic_hash()?
        {
            return Ok(());
        }
        for row in &saved.lanes {
            let key = (row.route.clone(), row.instrument.clone());
            if self.dirty_lanes.contains(&key)
                && self.lane_checkpoint(&row.route, &row.instrument)?.as_ref() == Some(row)
            {
                self.dirty_lanes.remove(&key);
            }
        }
        Ok(())
    }

    pub const fn checkpoint_delivery_watermark(&self) -> u64 {
        self.next_seq
    }

    /// Records sessions a source covered on `route` without a row
    /// ([`CoveredSession`]): from the decision instant it received one on,
    /// the capability's age is measured from the newest such session later
    /// than the lane's last fact, on the binding's own freshness clock —
    /// an instrument that did not trade is as current as the session that
    /// said so. Only an age: the value, the quality and the observation
    /// count stay the last fact's, a lane without a fact stays `MISSING`,
    /// and a session a source did not cover (never collected, or collected
    /// and not received) changes nothing.
    ///
    /// Refused: a route the boot binds no capability to, and a statement
    /// that breaks the PIT order `occurred <= available <= ingested`.
    pub fn cover(&mut self, route: &str, sessions: &[CoveredSession]) -> Result<()> {
        self.binding(route)?;
        self.swept_at = None;
        for session in sessions {
            if session.instrument.trim().is_empty()
                || session.occurred_at_ns > session.available_at_ns
                || session.available_at_ns > session.ingested_at_ns
            {
                return Err(contract(format!(
                    "a covered session of {:?} on {route} breaks occurred <= available <=                      ingested ({} {} {})",
                    session.instrument,
                    session.occurred_at_ns,
                    session.available_at_ns,
                    session.ingested_at_ns
                )));
            }
        }
        for session in sessions {
            let key = (route.to_string(), session.instrument.clone());
            let marks = self.truth.covered_entry(key.clone());
            let stated = (session.available_at_ns, session.ingested_at_ns);
            let before = marks.get(&session.occurred_at_ns).copied();
            marks
                .entry(session.occurred_at_ns)
                .and_modify(|held| *held = (*held).min(stated))
                .or_insert(stated);
            if before != marks.get(&session.occurred_at_ns).copied() {
                if session.ingested_at_ns <= self.last_time.unix_ns {
                    self.dirty_lanes.insert(key);
                } else {
                    self.pending_coverage
                        .entry(session.ingested_at_ns)
                        .or_default()
                        .insert(key);
                }
            }
        }
        Ok(())
    }

    /// The last instant [`RuntimeComposition::tick`] accepted: the engine's
    /// present, which no later input may be applied before.
    pub const fn clock(&self) -> Time {
        self.last_time
    }

    /// Time moves in one place, before either data or strategy evaluation.
    /// Clock failure latches for this process; a good next tick cannot erase it.
    pub fn tick(&mut self, now: Time) -> Result<()> {
        // The callers of this full tick go on to change lanes in ways nothing tracks: the next
        // sweep is a full one (cleared first, so a failed sweep leaves no mark either).
        self.swept_at = None;
        self.moved_since_sweep.clear();
        self.advance_clock(now)?;
        self.sweep_freshness(now)
    }

    /// [`RuntimeComposition::tick`] for the tracked entry points (`enqueue`, `drain`,
    /// `publish_derived`): at the instant of the last sweep, only the lanes changed since are
    /// swept again; at a new instant, every lane.
    ///
    /// Exact, not an approximation: a lane no change touched since a sweep at the same `now`
    /// holds the same samples and the same provider health, so the same freshness verdicts —
    /// and a `STALE_CACHE` fault charged again at the same instant changes nothing
    /// (`on_fault`: `worse_of` the same state, the clean streak already 0). The sweep is a pass
    /// over every lane of the board (tens of thousands); one drained step ran it up to six
    /// times at one instant (enqueue, then a drain and a publication per derivation round).
    /// 2026-10-22 `sla.json` (one run, 7,554 drained ticks): `truth.drain` about 0.56 s and
    /// `truth.publish` about 0.25 s a tick — a publication is the sweep plus a check of each
    /// fact, so the sweep is read as most of it (inferred from those totals, not timed alone);
    /// the boot's journal replay repeats every drained step (over 40 min that day).
    ///
    /// DESK-1101 P3-4 (11-03 boot: the seed's 144,498 inputs, each at its receipt instant, walked
    /// the board once per new instant): a new instant sweeps only the lanes that moved since the
    /// last sweep, the lanes whose soonest healthy deadline it is past ([`Self::stale_due`]) and
    /// the lanes without a placeable deadline. Exact too: a lane that did not move holds the
    /// samples and the health the last sweep of it saw; a fault there needs a healthy provider's
    /// sample past its deadline (a provider that is not healthy is never charged, and turns
    /// healthy only through a drained success, which moves the lane), so it is due exactly at the
    /// first new instant past that deadline, where a walk of every lane would charge it. A
    /// cleared mark (`tick`, `cover`, a session close, a restore) walks every lane again.
    fn sweep_tracked(&mut self, now: Time) -> Result<()> {
        self.advance_clock(now)?;
        // Taken while the sweep runs: one that fails leaves no mark, and the next walks every lane.
        let previous = self.swept_at.take();
        let same_instant = previous
            .is_some_and(|at| at.unix_ns == now.unix_ns && at.monotonic_ns == now.monotonic_ns);
        if same_instant {
            let moved = std::mem::take(&mut self.moved_since_sweep);
            self.sweep_lanes(now, moved)?;
            self.swept_at = previous;
            return Ok(());
        }
        let mut due = std::mem::take(&mut self.moved_since_sweep);
        if self.coalesce_sweeps && self.stale_index_valid && previous.is_some() {
            // Deadlines before `now`: a sample there is no longer fresh at `now`.
            let later = self.stale_due.split_off(&now.unix_ns);
            for (_, keys) in std::mem::replace(&mut self.stale_due, later) {
                due.extend(keys);
            }
            due.extend(std::mem::take(&mut self.stale_unknown));
            self.sweep_lanes(now, due)?;
            self.swept_at = Some(now);
            self.sweeps_kept += 1;
            return Ok(());
        }
        self.sweep_freshness(now)?;
        self.swept_at = Some(now);
        self.sweeps_full += 1;
        Ok(())
    }

    /// Files `key` under its lane's soonest healthy deadline (`soonest`), when coalescing.
    fn index_lane(
        coalesce: bool,
        due: &mut BTreeMap<i64, BTreeSet<Key>>,
        unknown: &mut BTreeSet<Key>,
        key: Key,
        soonest: Soonest,
    ) {
        if !coalesce {
            return;
        }
        match soonest {
            Soonest::Unbounded => {}
            Soonest::At(deadline) => {
                due.entry(deadline).or_default().insert(key);
            }
            Soonest::Unknown => {
                unknown.insert(key);
            }
        }
    }

    /// The clock half of [`RuntimeComposition::tick`]: the step's checks and
    /// the latch, then the engine's present moves to `now`.
    fn advance_clock(&mut self, now: Time) -> Result<()> {
        let wall = i128::from(now.unix_ns) - i128::from(self.last_time.unix_ns);
        let mono = i128::from(now.monotonic_ns) - i128::from(self.last_time.monotonic_ns);
        if wall < 0
            || mono < 0
            || (wall - mono).abs() > i128::from(self.boot.config.clock_tolerance_ns)
        {
            self.clock_healthy = false;
            return Err(contract("clock unhealthy"));
        }
        if !self.clock_healthy {
            return Err(contract("clock health is latched"));
        }
        self.last_time = now;
        while self
            .pending_coverage
            .first_key_value()
            .is_some_and(|(at, _)| *at <= now.unix_ns)
        {
            if let Some((_, keys)) = self.pending_coverage.pop_first() {
                self.dirty_lanes.extend(keys);
            }
        }
        Ok(())
    }

    /// The freshness half of [`RuntimeComposition::tick`]: every lane sample
    /// its binding's freshness no longer covers at `now` charges its still
    /// healthy provider a `STALE_CACHE` fault. One pass over every lane.
    fn sweep_freshness(&mut self, now: Time) -> Result<()> {
        let bindings = route_bindings(&self.boot.config.bindings);
        self.stale_due.clear();
        self.stale_unknown.clear();
        for (route, by_inst) in &mut self.truth.lanes {
            for (instrument, lane) in by_inst {
                let soonest = sweep_lane(
                    &self.fresh_memo,
                    &self.boot,
                    &bindings,
                    (route, instrument),
                    lane,
                    &mut self.dirty_lanes,
                    now,
                )?;
                if !matches!(soonest, Soonest::Unbounded) {
                    Self::index_lane(
                        self.coalesce_sweeps,
                        &mut self.stale_due,
                        &mut self.stale_unknown,
                        (route.clone(), instrument.clone()),
                        soonest,
                    );
                }
            }
        }
        self.moved_since_sweep.clear();
        self.stale_index_valid = true;
        Ok(())
    }

    /// [`RuntimeComposition::sweep_freshness`] over the lanes `keys` names (a key no lane
    /// holds is skipped), each filed again under its soonest deadline.
    fn sweep_lanes(&mut self, now: Time, keys: BTreeSet<Key>) -> Result<()> {
        let bindings = route_bindings(&self.boot.config.bindings);
        for key in keys {
            let Some(lane) = self.truth.lane_key_mut(&key) else {
                continue;
            };
            let soonest = sweep_lane(
                &self.fresh_memo,
                &self.boot,
                &bindings,
                (&key.0, &key.1),
                lane,
                &mut self.dirty_lanes,
                now,
            )?;
            Self::index_lane(
                self.coalesce_sweeps,
                &mut self.stale_due,
                &mut self.stale_unknown,
                key,
                soonest,
            );
        }
        Ok(())
    }

    /// All adapters, including replay and live-dry, enter this same bounded queue.
    ///
    /// The freshness sweep runs once per instant for a run of enqueues: a
    /// tick admits up to `queue_capacity` facts at one `now`, and the sweep is
    /// a pass over every lane of the board (tens of thousands with the full KR
    /// board and its derived routes) — it was most of an enqueue's cost, 13 ms
    /// a fact at the 2026-09-27 cutover. Repeating it changes nothing: between
    /// two enqueues at the same instant no sample moves (samples change in
    /// `drain` only), a new lane holds no sample, and a backpressure fault can
    /// only worsen a provider, so the second pass finds nothing the first did
    /// not already charge (a fault at the same instant is idempotent). The
    /// clock checks still run on every call, and any other entry point clears
    /// the mark through `tick`, so the next enqueue sweeps again.
    pub fn enqueue(&mut self, fact: NormalizedFact, now: Time) -> Result<Admission> {
        self.sweep_tracked(now)?;
        if self
            .bar_lanes
            .as_ref()
            .is_some_and(|lanes| lanes.derived.contains(&fact.route))
        {
            return Err(contract(format!(
                "{} carries bars derived from {SOURCE_BARS}; a fact from outside would be a \
                 second source of that timeframe",
                fact.route
            )));
        }
        if self
            .weekly
            .as_ref()
            .is_some_and(|weekly| weekly.derived.contains(&fact.route))
        {
            return Err(contract(format!(
                "{} carries weeks rolled up from the provider's {DAILY_BARS}; a fact from \
                 outside would be a second source of the week",
                fact.route
            )));
        }
        if self
            .derived_facts
            .as_ref()
            .is_some_and(|routes| routes.contains_key(&fact.route))
        {
            return Err(contract(format!(
                "{} carries facts the host derives (publish_derived); a fact from outside \
                 would be a second source of them",
                fact.route
            )));
        }
        let binding = self.binding(&fact.route)?;
        let route = self.boot.registry.route(&fact.route)?;
        if fact.market != binding.market
            || (route.primary != fact.provider && !route.fallback.contains(&fact.provider))
        {
            return Err(contract("fact market/provider is not bound to this route"));
        }
        fact.validate(now.unix_ns).map_err(contract)?;
        let key = self.ensure_lane(&fact.route, &fact.instrument)?;
        if self.queued_by_route.get(&fact.route).copied().unwrap_or(0)
            >= self.boot.config.queue_capacity
        {
            self.dirty_lanes.insert(key.clone());
            self.moved_since_sweep.insert(key.clone());
            let lane = self
                .truth
                .lane_key_mut(&key)
                .ok_or_else(|| contract("lost truth lane"))?;
            lane.pressure_after = Some(self.next_seq);
            lane.health_mut().health_mut(&fact.provider)?.on_fault(
                &self.boot.profile,
                FaultKind::PartialBatch,
                now.unix_ns,
            )?;
            return Ok(Admission::Backpressured(fact));
        }
        self.deliver(Queued::Fact(fact))?;
        Ok(Admission::Queued)
    }

    /// Queues facts the host derived from common truth (`derive.rs`) behind
    /// everything already queued, each under the next engine delivery
    /// sequence, to be drained — and viewed — like any other fact
    /// ([`RuntimeComposition::with_derived_facts`]).
    ///
    /// Every fact must be on a declared derived route, in that route's market,
    /// carry the route's registered provider and pass the PIT-4 check at
    /// `now`; a single one that does not refuses the whole call, and nothing
    /// is queued. No per-route admission bound applies (declaration doc).
    pub fn publish_derived(&mut self, facts: Vec<NormalizedFact>, now: Time) -> Result<()> {
        self.sweep_tracked(now)?;
        let routes = self
            .derived_facts
            .as_ref()
            .ok_or_else(|| contract("no derived facts are declared"))?;
        for fact in &facts {
            let route = routes.get(&fact.route).ok_or_else(|| {
                contract(format!("{} is not a declared derived route", fact.route))
            })?;
            if fact.market != route.market || fact.provider != route.provider {
                return Err(contract(format!(
                    "a derived fact on {} carries {} {}, the route takes {} {}",
                    fact.route, fact.market, fact.provider, route.market, route.provider
                )));
            }
            fact.validate(now.unix_ns).map_err(contract)?;
        }
        for fact in facts {
            self.deliver(Queued::Fact(fact))?;
        }
        Ok(())
    }

    /// Appends to the queue under the next engine delivery sequence.
    fn deliver(&mut self, item: Queued) -> Result<()> {
        let seq = self.next_seq;
        self.next_seq = self
            .next_seq
            .checked_add(1)
            .ok_or_else(|| contract("delivery sequence overflow"))?;
        if let Queued::Fact(fact) = &item {
            *self.queued_by_route.entry(fact.route.clone()).or_insert(0) += 1;
        }
        self.queue.push_back((seq, item));
        Ok(())
    }

    /// Drains in engine delivery order. Exact duplicates neither decide again
    /// nor earn a recovery observation. Old revisions never replace truth.
    ///
    /// Every source bar reaches the declared bar lanes and the weekly lane
    /// first — before the duplicate and old-revision checks, which keep only
    /// the latest sample per provider: a late correction of an older bar is
    /// exactly what a lane has to see ([`RuntimeComposition::with_bar_lanes`],
    /// [`RuntimeComposition::with_weekly_from_daily`]).
    pub fn drain(&mut self, now: Time) -> Result<Vec<TruthView>> {
        self.sweep_tracked(now)?;
        let mut views = Vec::new();
        while let Some((seq, queued)) = self.queue.pop_front() {
            if let Queued::Fact(fact) = &queued
                && let Some(count) = self.queued_by_route.get_mut(&fact.route)
            {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.queued_by_route.remove(&fact.route);
                }
            }
            let fact = match queued {
                Queued::Fact(fact) => fact,
                Queued::SessionClose {
                    market,
                    close_ns,
                    received_ns,
                } => {
                    self.close_bar_lanes(market, close_ns, received_ns, now)?;
                    // Its faults land on lanes `publish` names; the next sweep is a full one anyway.
                    self.swept_at = None;
                    continue;
                }
            };
            self.derive_bars(&fact, now)?;
            self.derive_weekly(&fact, now)?;
            // The lanes' tape: its view carries the fact, served or not
            // ([`TruthView::tape`]).
            let tape = self
                .bar_lanes
                .as_ref()
                .is_some_and(|lanes| lanes.routes.contains_key(&fact.route));
            let binding = self.binding(&fact.route)?.clone();
            let key = self.ensure_lane(&fact.route, &fact.instrument)?;
            let lane = self
                .truth
                .lane_key_mut(&key)
                .ok_or_else(|| contract("lost truth lane"))?;
            if let Some(old) = lane.samples.get(&fact.provider) {
                let old_key = (old.occurred_at_ns, old.revision);
                let new_key = (fact.occurred_at_ns, fact.revision);
                // Datum identity excludes the ingest clock: a datum re-delivered
                // after a reconnect is a duplicate, and keeping the stored copy
                // keeps first receipt as its ingest time.
                if new_key < old_key || old.same_datum(&fact) {
                    continue;
                }
                if new_key == old_key {
                    self.dirty_lanes.insert(key.clone());
                    self.moved_since_sweep.insert(key.clone());
                    lane.note_comparison(&fact.route, ComparisonOutcome::MaterialConflict)?;
                    lane.conflict = Some(ConflictLatch {
                        occurred_at_ns: fact.occurred_at_ns,
                        revision: fact.revision,
                    });
                    views.push(self.view(fact.market, &fact.instrument, seq, now.unix_ns)?);
                    continue;
                }
            }
            // The provider's verdict is judged at the instant the provider
            // handed the fact over (its ingest clock), not at the instant the
            // runner drained it: a backlog the runner delivers late — a
            // restated daily feed catching up over the ticks after a boot —
            // is not a stale provider. 2026-09-29, the 13:21 KST boot: the
            // KR month the lake restated at 09:11 was drained from 13:23 on,
            // when the 09-23 bar had aged past `kr-d1`'s 35,100 s and only
            // the 09-28 bar was still fresh, so `LAKE_D1` (hysteresis 2)
            // never proved a streak and no KR `OHLCV.D1` was served until the
            // next daily bar; at 09:11 both were fresh. The view still judges
            // the served fact's age at the decision instant, and the sweep
            // charges a sample stale at `now` at the next tick.
            self.dirty_lanes.insert(key.clone());
            self.moved_since_sweep.insert(key.clone());
            let fresh = within_freshness(
                &self.fresh_memo,
                self.boot.calendar(binding.market),
                &binding,
                fact.clock_ns(binding.freshness_clock),
                now.unix_ns.min(fact.ingested_at_ns),
            );
            if lane.pressure_after.is_none_or(|after| seq >= after) {
                // A DEGRADED datum is a well-formed observation "usable but
                // below contract" (`Quality::Degraded`), not a malformed body:
                // scoring it as one would turn a bar the aggregator marked for
                // an overlapping outage into a batch fault, and the capability
                // into MISSING with nothing served. The view still reports
                // it DEGRADED (`worse_of` with the fact's own quality below),
                // the capability gate still wants HEALTHY, and only a healthy
                // datum counts as an observation.
                lane.health_mut().health_mut(&fact.provider)?.on_success(
                    &self.boot.profile,
                    fresh,
                    matches!(fact.quality, Quality::Healthy | Quality::Degraded),
                    now.unix_ns,
                )?;
                if lane.health.health(&fact.provider)?.state() == Quality::Healthy {
                    lane.pressure_after = None;
                }
            }
            let route = self.boot.registry.route(&fact.route)?;
            for (provider, other) in &lane.samples {
                // Fallback disagreement is about the same canonical revision,
                // never a price at two different instants.
                if provider != &fact.provider
                    && (provider == &route.primary || fact.provider == route.primary)
                    && other.occurred_at_ns == fact.occurred_at_ns
                    && other.revision == fact.revision
                {
                    let mut outcome = ComparisonOutcome::EquivalentWithinTolerance;
                    if other.values.keys().ne(fact.values.keys())
                        || other.codes.keys().ne(fact.codes.keys())
                        || other.flags.keys().ne(fact.flags.keys())
                    {
                        outcome = ComparisonOutcome::Malformed;
                    } else if other.codes != fact.codes || other.flags != fact.flags {
                        // A category or a flag has no tolerance: two providers
                        // naming different ones disagree, whatever the numbers.
                        outcome = ComparisonOutcome::MaterialConflict;
                    } else {
                        for (name, value) in &fact.values {
                            let comparison =
                                compare(*value, other.values[name], binding.conflict_tolerance);
                            if comparison != ComparisonOutcome::EquivalentWithinTolerance {
                                outcome = comparison;
                                break;
                            }
                        }
                    }
                    lane.status_memo.take();
                    lane.health.record_comparison(&fact.route, outcome)?;
                    if outcome == ComparisonOutcome::MaterialConflict {
                        lane.conflict = Some(ConflictLatch {
                            occurred_at_ns: fact.occurred_at_ns,
                            revision: fact.revision,
                        });
                    }
                }
            }
            let market = fact.market;
            let instrument = fact.instrument.clone();
            if fresh
                && fact.quality == Quality::Healthy
                && lane
                    .samples
                    .get(&fact.provider)
                    .is_none_or(|old| old.occurred_at_ns < fact.occurred_at_ns)
            {
                let count = lane.observations.entry(fact.provider.clone()).or_default();
                *count = count.saturating_add(1);
            }
            let tape = tape.then(|| fact.clone());
            lane.digests
                .insert(fact.provider.clone(), digest(&serde_json::to_vec(&fact)?));
            lane.samples.insert(fact.provider.clone(), Arc::new(fact));
            let mut view = self.view(market, &instrument, seq, now.unix_ns)?;
            view.tape = tape;
            views.push(view);
        }
        Ok(views)
    }

    /// Feeds a drained fact to the bar lanes when its route is a declared
    /// source ([`RuntimeComposition::with_bar_lanes`]): each declared bar the
    /// lanes emit is queued behind everything already queued, with the next
    /// engine delivery sequence, and each lane refusal faults the derived
    /// routes it leaves uncorrected. Nothing here reads a clock but `now`,
    /// the drain's own, and only to stamp the fault and check the facts.
    fn derive_bars(&mut self, fact: &NormalizedFact, now: Time) -> Result<()> {
        let Some(lanes) = self.bar_lanes.as_mut() else {
            return Ok(());
        };
        let Some(source) = lanes.routes.get(&fact.route) else {
            return Ok(());
        };
        let key = (
            fact.route.clone(),
            fact.provider.clone(),
            fact.instrument.clone(),
        );
        let set = lanes
            .lanes
            .entry(key)
            .or_insert_with(|| BarLanes::new(&lanes.spec));
        let calendar = self.boot.calendar(fact.market);
        let tape = source.tape;
        let intake = match tape {
            Timeframe::M1 => {
                HeldBar::from_m1(fact).map(|bar| set.push_minute(bar, &lanes.spec, calendar))
            }
            _ => HeldBar::from_s1(fact).map(|bar| set.push(bar, &lanes.spec, calendar)),
        };
        let output = match intake {
            Ok(output) => output,
            // The intake itself refused: every lane misses this bar.
            Err(reason) => LaneOutput {
                emitted: Vec::new(),
                refused: vec![(tape, reason)],
            },
        };
        let plan = LanePlan::of(&output, &source.targets, &lanes.spec);
        self.publish(plan, &fact.provider, &fact.instrument, fact.market, now)
    }

    /// Feeds a drained fact to the weekly lane when its route is a declared
    /// provider `D1` route ([`RuntimeComposition::with_weekly_from_daily`]):
    /// each week the lane emits is queued on the market's `W1` route behind
    /// everything already queued, and each refusal — the lane's, or a daily
    /// fact that is not a whole bar ending at a session close — faults that
    /// route. As in [`RuntimeComposition::derive_bars`], `now` only stamps the
    /// fault and checks the facts.
    fn derive_weekly(&mut self, fact: &NormalizedFact, now: Time) -> Result<()> {
        let Some(weekly) = self.weekly.as_mut() else {
            return Ok(());
        };
        let Some(weekly_route) = weekly.routes.get(&fact.route) else {
            return Ok(());
        };
        let calendar = self.boot.calendar(fact.market);
        let lane = weekly
            .lanes
            .entry((
                fact.route.clone(),
                fact.provider.clone(),
                fact.instrument.clone(),
            ))
            .or_insert_with(WeeklyLane::new);
        let output = match HeldBar::from_d1(fact, calendar) {
            Ok(day) => lane.push(day, calendar),
            // The daily bar itself is unreadable: its week misses it.
            Err(reason) => LaneOutput {
                emitted: Vec::new(),
                refused: vec![(Timeframe::D1, reason)],
            },
        };
        let plan = LanePlan::weekly(&output, weekly_route);
        self.publish(plan, &fact.provider, &fact.instrument, fact.market, now)
    }

    /// Applies a queued session close to every lane set of `market`, in lane
    /// key order: each interval ending at or before `close_ns` is emitted, and
    /// each one cut there (`bars.rs`, "Session close").
    fn close_bar_lanes(
        &mut self,
        market: MarketId,
        close_ns: i64,
        received_ns: i64,
        now: Time,
    ) -> Result<()> {
        let Some(lanes) = self.bar_lanes.as_mut() else {
            return Ok(());
        };
        let calendar = self.boot.calendar(market);
        let mut plans = Vec::new();
        for ((route, provider, instrument), set) in &mut lanes.lanes {
            let Some(source) = lanes.routes.get(route) else {
                continue;
            };
            if source.market != market {
                continue;
            }
            let output = set.close(close_ns, received_ns, &lanes.spec, calendar);
            plans.push((
                LanePlan::of(&output, &source.targets, &lanes.spec),
                provider.clone(),
                instrument.clone(),
            ));
        }
        for (plan, provider, instrument) in plans {
            self.publish(plan, &provider, &instrument, market, now)?;
        }
        Ok(())
    }

    /// Queues the declared bars of one lane-set output behind everything
    /// already queued, each under the next engine delivery sequence, and
    /// faults the derived routes its refusals left uncorrected. `now` is the
    /// drain's, used only to stamp the fault and check the facts.
    fn publish(
        &mut self,
        plan: LanePlan,
        provider: &ProviderId,
        instrument: &str,
        market: MarketId,
        now: Time,
    ) -> Result<()> {
        for (route, bar) in plan.bars {
            let fact = derived_fact(&bar, provider, instrument, market, &route)
                .map_err(|error| contract(error.to_string()))?;
            // Built from facts common truth already admitted, so a refusal here
            // is a defect in the roll-up, not bad input.
            fact.validate(now.unix_ns).map_err(contract)?;
            self.deliver(Queued::Fact(fact))?;
        }
        for (route, kind, reason) in plan.faults {
            let key = self.ensure_lane(&route, instrument)?;
            self.dirty_lanes.insert(key.clone());
            self.moved_since_sweep.insert(key.clone());
            let lane = self
                .truth
                .lane_key_mut(&key)
                .ok_or_else(|| contract("lost truth lane"))?;
            lane.health_mut().health_mut(provider)?.on_fault_scoped(
                &self.boot.profile,
                kind,
                DamageScope::Row,
                now.unix_ns,
            )?;
            if self.lane_faults.len() < LANE_FAULTS_KEPT {
                self.lane_faults.push(LaneFault {
                    route,
                    instrument: instrument.to_owned(),
                    kind,
                    reason,
                    at_ns: now.unix_ns,
                });
            } else {
                self.lane_faults_dropped += 1;
            }
        }
        Ok(())
    }

    pub fn view(
        &self,
        market: MarketId,
        instrument: &str,
        delivery_seq: u64,
        now_ns: i64,
    ) -> Result<TruthView> {
        let calendar = self.boot.calendar(market);
        let hash = self.semantic_hash()?;
        let mut view = TruthView {
            market,
            instrument: instrument.to_string(),
            delivery_seq,
            decision_at_ns: now_ns,
            session: calendar.session_state(now_ns).ok(),
            calendar_revision: calendar.revision().to_string(),
            session_revision: self.boot.config.session_revision.clone(),
            semantic_config_hash: hash.clone(),
            clock_healthy: self.clock_healthy,
            capabilities: BTreeMap::new(),
            facts: BTreeMap::new(),
            tape: None,
        };
        let slots = self.binding_slots();
        let Some(indexes) = slots.by_market.get(market.code()) else {
            return Ok(view);
        };
        for &index in indexes {
            let binding = &self.boot.config.bindings[index];
            let id = slots.ids[index].clone();
            let mut quality = Quality::Missing;
            let mut observed = now_ns;
            let mut revision = None;
            let mut observations = 0;
            if let Some(lane) = self
                .truth
                .lanes
                .get(&binding.route)
                .and_then(|by| by.get(instrument))
            {
                let cached = lane.status(&binding.route)?;
                quality = cached.state;
                if cached.recovering {
                    quality = worse_of(quality, Quality::Degraded);
                }
                if let Some(provider) = cached.serving.provider()
                    && let Some(fact) = lane.samples.get(provider)
                {
                    quality = worse_of(quality, fact.quality);
                    // Age is measured on the clock this binding declares, so a
                    // late-published fact is not reported as stale for being
                    // about an old event, and a promptly published one is not
                    // reported as fresh when it reached us far too late — and
                    // in session time ([`within_freshness`]), so a daily bar is
                    // not stale over a weekend.
                    observed = fact.clock_ns(binding.freshness_clock);
                    // A later session the source covered without a trade
                    // ([`RuntimeComposition::cover`]), once received.
                    if let Some(marks) = self
                        .truth
                        .covered
                        .get(&binding.route)
                        .and_then(|by| by.get(instrument))
                    {
                        for (occurred, (available, ingested)) in
                            marks.range(fact.occurred_at_ns.saturating_add(1)..)
                        {
                            if *ingested <= now_ns {
                                observed = observed.max(clock_of(
                                    binding.freshness_clock,
                                    *occurred,
                                    *available,
                                    *ingested,
                                ));
                            }
                        }
                    }
                    observations = lane.observations.get(provider).copied().unwrap_or(0);
                    // `ingested` is the latest of the three source clocks, so
                    // this one comparison rejects every future-dated datum.
                    if now_ns < fact.ingested_at_ns {
                        quality = Quality::Missing;
                    } else if !within_freshness(
                        &self.fresh_memo,
                        calendar,
                        binding,
                        observed,
                        now_ns,
                    ) {
                        quality = worse_of(quality, Quality::Stale);
                    }
                    revision = Some(match lane.digests.get(provider) {
                        Some(held) => held.clone(),
                        None => digest(&serde_json::to_vec(fact.as_ref())?),
                    });
                    view.facts.insert(id.clone(), Arc::clone(fact));
                } else {
                    quality = worse_of(quality, Quality::Missing);
                }
            }
            if !self.clock_healthy || view.session.is_none() {
                quality = worse_of(quality, Quality::Missing);
            }
            let revision = revision.unwrap_or_else(|| hash.clone());
            let state = self
                .boot
                .capabilities
                .runtime_state(&id, quality, observed, revision, observations)
                .map_err(contract)?;
            view.capabilities.insert(id, state);
        }
        Ok(view)
    }

    /// Clears a latched `CONFLICTED` capability with an explicit correction.
    ///
    /// A material disagreement is a latch precisely because no automatic winner
    /// may be picked, so the next ordinary success must not clear it. What does
    /// clear it is a correction that (1) names a source revision strictly later
    /// than the disputed one, and (2) has actually been ingested for the same
    /// event — both checked here, so the resolution carries provenance a replay
    /// can reproduce instead of an operator's bare say-so.
    ///
    /// `resolution_id` is that provenance (correction notice, operator record);
    /// it is recorded in the input journal with the rest of the event.
    pub fn resolve_conflict(
        &mut self,
        route: &str,
        instrument: &str,
        resolved_revision: u32,
        resolution_id: &str,
        now: Time,
    ) -> Result<()> {
        self.tick(now)?;
        self.binding(route)?;
        if resolution_id.trim().is_empty() || resolution_id.len() > 256 {
            return Err(contract("conflict resolution needs a provenance id"));
        }
        let lane = self
            .truth
            .lane_mut(route, instrument)
            .ok_or_else(|| contract("unknown truth lane"))?;
        let latch = lane
            .conflict
            .ok_or_else(|| contract("no latched conflict to resolve"))?;
        if resolved_revision <= latch.revision {
            return Err(contract(
                "resolution revision does not supersede the disputed revision",
            ));
        }
        if !lane.samples.values().any(|sample| {
            sample.occurred_at_ns == latch.occurred_at_ns && sample.revision == resolved_revision
        }) {
            return Err(contract(
                "resolution revision has not been ingested for the disputed event",
            ));
        }
        lane.note_clear_conflict(route, now.unix_ns)?;
        lane.conflict = None;
        self.dirty_lanes
            .insert((route.to_string(), instrument.to_string()));
        Ok(())
    }

    /// Transport faults reach only routes actually served by this provider.
    pub fn provider_fault(
        &mut self,
        provider: &ProviderId,
        fault: FaultKind,
        now: Time,
    ) -> Result<()> {
        self.tick(now)?;
        self.boot.registry.budget(provider)?;
        for (route, by_inst) in &mut self.truth.lanes {
            for (instrument, lane) in by_inst {
                if lane.health.registry().budgets().contains_key(provider) {
                    self.dirty_lanes.insert((route.clone(), instrument.clone()));
                    lane.health_mut().health_mut(provider)?.on_fault(
                        &self.boot.profile,
                        fault,
                        now.unix_ns,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// Reconnect is a gap, not a successful market-data observation.
    pub fn reconnect(&mut self, provider: &ProviderId, now: Time) -> Result<()> {
        self.tick(now)?;
        self.boot.registry.budget(provider)?;
        for (route, by_inst) in &mut self.truth.lanes {
            for (instrument, lane) in by_inst {
                if lane.health.registry().budgets().contains_key(provider) {
                    self.dirty_lanes.insert((route.clone(), instrument.clone()));
                    let health = lane.health_mut().health_mut(provider)?;
                    health.on_gap_detected(now.unix_ns)?;
                    health.on_resync_started(now.unix_ns)?;
                }
            }
        }
        Ok(())
    }

    pub fn resync_complete(&mut self, provider: &ProviderId, now: Time) -> Result<()> {
        self.tick(now)?;
        self.boot.registry.budget(provider)?;
        for (route, by_inst) in &mut self.truth.lanes {
            for (instrument, lane) in by_inst {
                if lane.health.registry().budgets().contains_key(provider) {
                    self.dirty_lanes.insert((route.clone(), instrument.clone()));
                    lane.health_mut()
                        .health_mut(provider)?
                        .on_resync_complete(now.unix_ns)?;
                }
            }
        }
        Ok(())
    }

    /// Shared stream entry point. Calendar supplies the session flags; the
    /// adapter cannot override a holiday, DST offset or early close.
    pub fn frame(
        &mut self,
        route: &str,
        provider: ProviderId,
        line: &str,
        now: Time,
    ) -> Result<Vec<Admission>> {
        self.tick(now)?;
        let binding = self.binding(route)?.clone();
        if binding.capability != "OHLCV.S1" {
            return Err(contract("frame route must bind OHLCV.S1"));
        }
        let registered = self.boot.registry.route(route)?;
        if provider != registered.primary && !registered.fallback.contains(&provider) {
            return Err(contract("unrouted frame provider"));
        }
        if line.len() > 1_048_576 {
            return Err(contract("frame exceeds bounded adapter limit"));
        }
        let local_date = local_datetime(now.unix_ns, market_tz(binding.market)).date_naive();
        let date = local_date.to_string();
        let key = (route.to_string(), provider.clone());
        if self
            .pipelines
            .get(&key)
            .is_none_or(|(old_date, _)| old_date != &date)
        {
            let config = self.stream_config(binding.market, &date)?;
            self.pipelines
                .insert(key.clone(), (date, Pipeline::new(config)?));
        }
        let (_, pipeline) = self
            .pipelines
            .get_mut(&key)
            .ok_or_else(|| contract("lost stream pipeline"))?;
        let before = pipeline.counters();
        pipeline.on_frame(line, now.unix_ns)?;
        let after = pipeline.counters();
        let rows = pipeline
            .take_ready(now.unix_ns, true)?
            .into_iter()
            .flat_map(|u| u.rows)
            .collect();
        self.admit_rows(route, &provider, (before, after), rows, now)
    }

    /// Admits the bar rows a stream pipeline made ready, in bar order, as
    /// `OHLCV.S1` facts on `route`; a pipeline that counted a parse, control
    /// or bar error between `counters` is a `MALFORMED` fault on that route.
    fn admit_rows(
        &mut self,
        route: &str,
        provider: &ProviderId,
        counters: (PipelineCounters, PipelineCounters),
        mut rows: Vec<BarRow>,
        now: Time,
    ) -> Result<Vec<Admission>> {
        let (before, after) = counters;
        rows.sort_by_key(|r| (r.ts_ns, r.instrument_id.clone(), r.revision));
        if after.parse_failures > before.parse_failures
            || after.control_rejected > before.control_rejected
            || after.bar_errors > before.bar_errors
            || after.trade_errors > before.trade_errors
        {
            // This feed route alone is affected; a different route using the
            // same provider still has its own observations and recovery streak.
            if let Some(by_inst) = self.truth.lanes.get_mut(route) {
                for (instrument, lane) in by_inst {
                    self.dirty_lanes
                        .insert((route.to_string(), instrument.clone()));
                    lane.health_mut().health_mut(provider)?.on_fault(
                        &self.boot.profile,
                        FaultKind::Malformed,
                        now.unix_ns,
                    )?;
                }
            }
        }
        rows.iter()
            .map(|row| {
                // Ingest time is the instant this process admitted the row, so
                // a journal replay that carries the recorded instant rebuilds
                // the same delivery lag rather than a fresh one.
                let fact =
                    NormalizedFact::from_bar(row, provider.clone(), route.to_string(), now.unix_ns)
                        .map_err(contract)?;
                self.enqueue(fact, now)
            })
            .collect()
    }

    /// Closes `market`'s trading session at `session_close_ns` — a recorded
    /// input (`RuntimeInput::SessionClose`) the runner builds from the
    /// calendar and its clock, so a replay closes exactly where the run did
    /// and never consults a wall clock.
    ///
    /// Without it the tape alone decides, and a session's last bars wait for
    /// the next session's first print: the stream aggregator holds its last
    /// traded second open, and every bar lane its last intervals. The close:
    ///
    /// 1. flushes every stream pipeline of the market up to the close
    ///    (`Pipeline::close_bars_until`) and admits the bars that released —
    ///    the session's last second among them — as `S1` facts, exactly as a
    ///    frame's bars are admitted (one refused under backpressure is
    ///    returned, as always, and re-offered later it reaches the bars it
    ///    belongs to as a correction);
    /// 2. then, when bar lanes are declared, queues the close behind those
    ///    facts, so the lanes see the last second first and then close every
    ///    interval ending at or before `session_close_ns`, and cut there the
    ///    one running past it when nothing after the close could enter it
    ///    (`bars.rs`, "Session close").
    ///
    /// `session_close_ns` must be the session completion of a trading day on
    /// the boot calendar (`stock_data::resample::session_interval`, early
    /// close included) and not after `now`: a close that precedes its own
    /// session's end, or names no session, is refused and changes nothing. A
    /// close at or before the market's latest applied one is a no-op, so the
    /// same input twice closes once.
    pub fn close_session(
        &mut self,
        market: MarketId,
        session_close_ns: i64,
        now: Time,
    ) -> Result<Vec<Admission>> {
        self.tick(now)?;
        if now.unix_ns < session_close_ns {
            return Err(contract(format!(
                "the {market} session closing at {session_close_ns} has not ended at {}",
                now.unix_ns
            )));
        }
        let date = local_datetime(session_close_ns, market_tz(market)).date_naive();
        match session_interval(Timeframe::D1, self.boot.calendar(market), date)? {
            Some(day) if day.end_ns == session_close_ns => {}
            _ => {
                return Err(contract(format!(
                    "{session_close_ns} is not the completion of a {market} session"
                )));
            }
        }
        if self
            .closed_sessions
            .get(market.code())
            .is_some_and(|closed| *closed >= session_close_ns)
        {
            return Ok(Vec::new());
        }
        self.closed_sessions.insert(market.code(), session_close_ns);
        let open: Vec<(String, ProviderId)> = self
            .pipelines
            .keys()
            .filter(|(route, _)| {
                self.binding(route)
                    .is_ok_and(|binding| binding.market == market)
            })
            .cloned()
            .collect();
        let mut admissions = Vec::new();
        for (route, provider) in open {
            let (_, pipeline) = self
                .pipelines
                .get_mut(&(route.clone(), provider.clone()))
                .ok_or_else(|| contract("lost stream pipeline"))?;
            let before = pipeline.counters();
            pipeline.close_bars_until(session_close_ns, now.unix_ns)?;
            let after = pipeline.counters();
            let rows = pipeline
                .take_ready(now.unix_ns, true)?
                .into_iter()
                .flat_map(|u| u.rows)
                .collect();
            admissions.extend(self.admit_rows(&route, &provider, (before, after), rows, now)?);
        }
        if self.bar_lanes.is_some() {
            self.deliver(Queued::SessionClose {
                market,
                close_ns: session_close_ns,
                received_ns: now.unix_ns,
            })?;
        }
        Ok(admissions)
    }

    /// The clock moves and the lanes are swept as the tracked entry points sweep them
    /// ([`RuntimeComposition::sweep_tracked`]: the charges a walk of every lane makes at `now`).
    /// DESK-1101 P3-4: the host reads this every loop, and the 11-01 note names this walk of the
    /// whole board as the cost of `loop.host_step` (p95 54.5 ms on 11-03, budget 10 ms). A
    /// reading changes no lane, so no full walk is owed after it either.
    pub fn readiness(&mut self, now: Time) -> Result<Vec<ConditionStatement>> {
        let clock_ok = self.sweep_tracked(now).is_ok() && self.clock_healthy;
        let calendar_ok = clock_ok
            && self.boot.config.bindings.iter().all(|b| {
                self.boot
                    .calendar(b.market)
                    .session_state(now.unix_ns)
                    .is_ok()
            });
        let mut truth_ok = clock_ok;
        for route in &self.boot.config.common_required {
            let binding = self.binding(route)?;
            let lanes: Vec<&String> = self
                .truth
                .lanes
                .get(route.as_str())
                .map(|by_inst| by_inst.keys().collect())
                .unwrap_or_default();
            if lanes.is_empty() {
                truth_ok = false;
            }
            for instrument in lanes {
                let view = self.view(binding.market, instrument, 0, now.unix_ns)?;
                truth_ok &= view.capabilities[&CapabilityId(binding.capability.clone())].quality
                    == Quality::Healthy;
            }
        }
        let evidence = format!(
            "config:{};calendar:{};session:{};clock:{}",
            self.config_hash()?,
            self.boot.config.calendar_hash,
            self.boot.config.session_revision,
            clock_ok
        );
        [
            (ReadyCondition::CalendarLoaded, calendar_ok),
            (ReadyCondition::CommonTruthHealth, truth_ok),
        ]
        .into_iter()
        .map(|(condition, met)| {
            Ok(ConditionStatement::new(
                condition,
                if met {
                    ConditionStatus::Met
                } else {
                    ConditionStatus::NotMet
                },
                stock_runtime::alert::EvidenceRef::new(evidence.clone())?,
                now.unix_ns,
            )?)
        })
        .collect()
    }
}

impl ReadinessSource for RuntimeComposition {
    fn observe(
        &mut self,
        kind: ServiceKind,
        now: Time,
    ) -> crate::service::Result<Vec<ConditionStatement>> {
        if kind != ServiceKind::Runtime {
            return Err(HostError::Contract(
                "runtime composition used by another service",
            ));
        }
        self.readiness(now)
            .map_err(|e| HostError::Composition(e.to_string()))
    }
}

fn contract(reason: impl Into<String>) -> CompositionError {
    CompositionError::Contract(reason.into())
}

/// `bytes` behind its length ([`RuntimeComposition::decision_fingerprint`]).
fn push_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// `text` behind its length ([`RuntimeComposition::decision_fingerprint`]).
fn push_str(out: &mut Vec<u8>, text: &str) {
    push_bytes(out, text.as_bytes());
}

/// The profile a derived route's lane is built with
/// ([`RuntimeComposition::with_derived_facts`], and the bar lanes' routes,
/// [`RuntimeComposition::with_bar_lanes_by_market`]): every provider's declared
/// fault outcomes and resync rule unchanged, and one clean fact to be served
/// (`hysteresis_n` 1). A derived route has no transport of its own to prove:
/// its facts are computed from inputs that were served by lanes that proved
/// themselves, and a fact carries its inputs' quality. The streak a provider
/// stream needs ("runtime recovery requires at least two clean facts",
/// `boot.rs`) cannot be met by a fact published once per completed daily bar
/// — it would hold every daily derived capability `MISSING` from each boot
/// until the second daily bar after it (2026-09-28: no breakout was served,
/// so nothing was discovered).
fn derived_lane_profile(profile: &FaultProfile) -> Result<FaultProfile> {
    let mut derived = FaultProfile::new();
    for provider in profile.providers() {
        let row = profile.row(provider)?;
        let mut outcomes = BTreeMap::new();
        for kind in FaultKind::ALL {
            outcomes.insert(kind, row.outcome(provider, kind)?);
        }
        derived.insert(
            provider.clone(),
            ProviderFaultRow::new(outcomes, 1, row.requires_resync())?,
        );
    }
    Ok(derived)
}

/// Whether a datum observed at `observed_ns` (on the binding's freshness
/// clock) is within `binding.freshness_ns` at `now_ns`. The age is session
/// time on `calendar`, the boot calendar of the binding's market
/// (`WAVE4_CONTRACT` C12): a night, a weekend or a holiday ages nothing and an
/// early close ends the session early, so a daily bar is not stale over a
/// weekend and goes stale in the session that should have brought the next
/// one. An age the calendar cannot measure — a day it does not know — is not
/// fresh. Every clock this is asked about is at or before `now_ns`
/// (`NormalizedFact::validate`, and the view rejects a later ingest first).
///
/// The answer comes from the observation's deadline ([`session_budget_end_ns`]), kept in `memo`
/// per market · freshness · observed instant: the sweep asks it of every lane on every tick, and
/// walking the sessions from each sample's day each time was ~340 ms a tick at the US board
/// (2026-10-25 scale run). Without a deadline it measures the age itself, as before.
fn within_freshness(
    memo: &FreshMemo,
    calendar: &dyn MarketCalendar,
    binding: &CapabilityBinding,
    observed_ns: i64,
    now_ns: i64,
) -> bool {
    if observed_ns > now_ns {
        return false;
    }
    match memo.deadline(calendar, binding.market, observed_ns, binding.freshness_ns) {
        Some(deadline) => now_ns <= deadline,
        None => session_elapsed_ns(calendar, binding.market, observed_ns, now_ns)
            .is_some_and(|age| age <= binding.freshness_ns),
    }
}

/// Freshness deadlines by (market, freshness, observed instant) — what [`within_freshness`]
/// compares `now` with. One composition's calendars never change after its boot, so a deadline
/// holds for the composition's life; the map is emptied when it grows past [`FreshMemo::CAP`]
/// (a day of minute bars across the boards is far below it).
#[derive(Default)]
struct FreshMemo(std::sync::Mutex<std::collections::HashMap<FreshKey, Option<i64>>>);

/// A [`FreshMemo`] key: the market code, the freshness and the observed instant (ns).
type FreshKey = (&'static str, i64, i64);

impl FreshMemo {
    const CAP: usize = 1 << 20;
    /// How many local dates a deadline is looked for past the observation's.
    const MAX_DAYS: u32 = 400;

    fn deadline(
        &self,
        calendar: &dyn MarketCalendar,
        market: MarketId,
        observed_ns: i64,
        freshness_ns: i64,
    ) -> Option<i64> {
        let key = (market.code(), freshness_ns, observed_ns);
        let mut held = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(deadline) = held.get(&key) {
            return *deadline;
        }
        if held.len() >= Self::CAP {
            held.clear();
        }
        let deadline =
            session_budget_end_ns(calendar, market, observed_ns, freshness_ns, Self::MAX_DAYS);
        held.insert(key, deadline);
        deadline
    }
}

/// Route → its binding, the first one the configuration lists for the route (as
/// `bindings.iter().find` reads it), for one sweep.
fn route_bindings(bindings: &[CapabilityBinding]) -> BTreeMap<&str, &CapabilityBinding> {
    let mut by_route = BTreeMap::new();
    for binding in bindings {
        by_route.entry(binding.route.as_str()).or_insert(binding);
    }
    by_route
}

/// When the next healthy sample can go stale, across the lanes a sweep just saw.
enum Soonest {
    /// No healthy sample in those lanes.
    Unbounded,
    /// The earliest deadline.
    At(i64),
    /// A healthy sample whose deadline the calendar cannot place, or one a charge left healthy:
    /// that lane is swept at every new instant.
    Unknown,
}

impl Soonest {
    const fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown, _) | (_, Self::Unknown) => Self::Unknown,
            (Self::Unbounded, right) => right,
            (left, Self::Unbounded) => left,
            (Self::At(left), Self::At(right)) => Self::At(if left < right { left } else { right }),
        }
    }
}

/// One lane of the freshness sweep ([`RuntimeComposition::sweep_freshness`]): every sample its
/// binding's freshness no longer covers at `now` charges its still healthy provider a
/// `STALE_CACHE` fault, and the lane is dirty. The soonest deadline of a sample that stays
/// healthy is returned so a later instant can skip the walk.
fn sweep_lane(
    memo: &FreshMemo,
    boot: &BootInputs,
    bindings: &BTreeMap<&str, &CapabilityBinding>,
    (route, instrument): (&str, &str),
    lane: &mut Lane,
    dirty: &mut BTreeSet<Key>,
    now: Time,
) -> Result<Soonest> {
    let binding = *bindings
        .get(route)
        .ok_or_else(|| contract("lost binding"))?;
    let calendar = boot.calendar(binding.market);
    let mut soonest = Soonest::Unbounded;
    for (provider, sample) in &lane.samples {
        let observed = sample.clock_ns(binding.freshness_clock);
        let (fresh, deadline) = freshness_of(memo, calendar, binding, observed, now.unix_ns);
        if !fresh {
            // As the walk always read it: the health is asked only of a sample no longer fresh.
            if lane.health.health(provider)?.state() == Quality::Healthy {
                dirty.insert((route.to_string(), instrument.to_string()));
                lane.status_memo.take();
                let after = lane.health.health_mut(provider)?.on_fault(
                    &boot.profile,
                    FaultKind::StaleCache,
                    now.unix_ns,
                )?;
                // A profile whose `STALE_CACHE` leaves the provider healthy is charged again at
                // every new instant, as the walk of every lane did.
                if after == Quality::Healthy {
                    soonest = soonest.join(Soonest::Unknown);
                }
            }
            continue;
        }
        // A fresh sample bounds the next walk only while its provider is healthy: any other
        // provider is never charged here, and it turns healthy only through a drained success,
        // which marks the lane moved.
        let healthy = lane
            .health
            .health(provider)
            .is_ok_and(|health| health.state() == Quality::Healthy);
        if !healthy {
            continue;
        }
        soonest = soonest.join(match deadline {
            Some(deadline) => Soonest::At(deadline),
            None => Soonest::Unknown,
        });
    }
    Ok(soonest)
}

/// [`within_freshness`] plus the deadline it compared, when the memo has one.
fn freshness_of(
    memo: &FreshMemo,
    calendar: &dyn MarketCalendar,
    binding: &CapabilityBinding,
    observed_ns: i64,
    now_ns: i64,
) -> (bool, Option<i64>) {
    if observed_ns > now_ns {
        return (false, None);
    }
    match memo.deadline(calendar, binding.market, observed_ns, binding.freshness_ns) {
        Some(deadline) => (now_ns <= deadline, Some(deadline)),
        None => (
            session_elapsed_ns(calendar, binding.market, observed_ns, now_ns)
                .is_some_and(|age| age <= binding.freshness_ns),
            None,
        ),
    }
}
