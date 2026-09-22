use std::collections::{BTreeMap, VecDeque};

use serde::Serialize;
use stock_data::calendar::{SessionState, local_datetime, market_tz};
use stock_domain::{market::MarketId, quality::Quality};
use stock_provider::orchestrator::fault_profile::FaultKind;
use stock_provider::orchestrator::health::worse_of;
use stock_provider::orchestrator::registry::ProviderId;
use stock_provider::orchestrator::{ComparisonOutcome, Orchestrator, compare};
use stock_runtime::config::{CapabilityBinding, digest};
use stock_runtime::lifecycle::{ConditionStatement, ConditionStatus, ReadyCondition, ServiceKind};
use stock_strategy::registry::capability::{CapabilityId, RuntimeCapability};
use stock_stream::facts::NormalizedFact;
use stock_stream::{
    config::SessionSpec,
    pipeline::{Pipeline, PipelineConfig},
};

use super::{BootInputs, CompositionError, Result};
use crate::service::{HostError, ReadinessSource, Time};

type Key = (String, String); // route, instrument

struct Lane {
    health: Orchestrator,
    samples: BTreeMap<ProviderId, NormalizedFact>,
    pressure_after: Option<u64>,
    observations: BTreeMap<ProviderId, u32>,
}

/// Authoritative state has one writer: `RuntimeComposition`.
#[derive(Default)]
pub struct CommonTruth {
    lanes: BTreeMap<Key, Lane>,
}

/// Read-only decision input. Never a provider response or dashboard snapshot.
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
    pub facts: BTreeMap<CapabilityId, NormalizedFact>,
}

impl TruthView {
    pub fn semantic_fingerprint(&self) -> Result<String> {
        Ok(digest(&serde_json::to_vec(self)?))
    }
}

#[derive(Debug)]
pub enum Admission {
    Queued,
    /// Ownership returned to the adapter: retry or journal, never silently drop.
    Backpressured(NormalizedFact),
}

pub struct RuntimeComposition {
    pub(super) boot: BootInputs,
    truth: CommonTruth,
    queue: VecDeque<(u64, NormalizedFact)>,
    next_seq: u64,
    last_time: Time,
    clock_healthy: bool,
    pipelines: BTreeMap<(String, ProviderId), (String, Pipeline)>,
}

impl RuntimeComposition {
    pub fn new(boot: BootInputs, now: Time) -> Result<Self> {
        if now.unix_ns < 0 || now.monotonic_ns < 0 {
            return Err(contract("invalid boot clock"));
        }
        Ok(Self {
            boot,
            truth: CommonTruth::default(),
            queue: VecDeque::new(),
            next_seq: 1,
            last_time: now,
            clock_healthy: true,
            pipelines: BTreeMap::new(),
        })
    }

    pub fn config_hash(&self) -> Result<String> {
        Ok(self.boot.config.config_hash()?)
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
        if !self.truth.lanes.contains_key(&key) {
            let binding = self.binding(route)?;
            let health = Orchestrator::new(
                self.boot.registry.health_route(route)?,
                self.boot.profile.clone(),
                binding.freshness_ns,
                self.last_time.unix_ns,
            )?;
            self.truth.lanes.insert(
                key.clone(),
                Lane {
                    health,
                    samples: BTreeMap::new(),
                    pressure_after: None,
                    observations: BTreeMap::new(),
                },
            );
        }
        Ok(key)
    }

    /// Time moves in one place, before either data or strategy evaluation.
    /// Clock failure latches for this process; a good next tick cannot erase it.
    pub fn tick(&mut self, now: Time) -> Result<()> {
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
        for ((route, _), lane) in &mut self.truth.lanes {
            let binding = self
                .boot
                .config
                .bindings
                .iter()
                .find(|b| b.route == *route)
                .ok_or_else(|| contract("lost binding"))?;
            for (provider, sample) in &lane.samples {
                if now.unix_ns - sample.occurred_at_ns > binding.freshness_ns
                    && lane.health.health(provider)?.state() == Quality::Healthy
                {
                    lane.health.health_mut(provider)?.on_fault(
                        &self.boot.profile,
                        FaultKind::StaleCache,
                        now.unix_ns,
                    )?;
                }
            }
        }
        Ok(())
    }

    /// All adapters, including replay and live-dry, enter this same bounded queue.
    pub fn enqueue(&mut self, fact: NormalizedFact, now: Time) -> Result<Admission> {
        self.tick(now)?;
        let binding = self.binding(&fact.route)?;
        let route = self.boot.registry.route(&fact.route)?;
        if fact.market != binding.market
            || (route.primary != fact.provider && !route.fallback.contains(&fact.provider))
        {
            return Err(contract("fact market/provider is not bound to this route"));
        }
        fact.validate(now.unix_ns).map_err(contract)?;
        let key = self.ensure_lane(&fact.route, &fact.instrument)?;
        if self
            .queue
            .iter()
            .filter(|(_, f)| f.route == fact.route)
            .count()
            >= self.boot.config.queue_capacity
        {
            let lane = self
                .truth
                .lanes
                .get_mut(&key)
                .ok_or_else(|| contract("lost truth lane"))?;
            lane.pressure_after = Some(self.next_seq);
            lane.health.health_mut(&fact.provider)?.on_fault(
                &self.boot.profile,
                FaultKind::PartialBatch,
                now.unix_ns,
            )?;
            return Ok(Admission::Backpressured(fact));
        }
        let seq = self.next_seq;
        self.next_seq = self
            .next_seq
            .checked_add(1)
            .ok_or_else(|| contract("delivery sequence overflow"))?;
        self.queue.push_back((seq, fact));
        Ok(Admission::Queued)
    }

    /// Drains in engine delivery order. Exact duplicates neither decide again
    /// nor earn a recovery observation. Old revisions never replace truth.
    pub fn drain(&mut self, now: Time) -> Result<Vec<TruthView>> {
        self.tick(now)?;
        let mut views = Vec::new();
        while let Some((seq, fact)) = self.queue.pop_front() {
            let binding = self.binding(&fact.route)?.clone();
            let key = self.ensure_lane(&fact.route, &fact.instrument)?;
            let lane = self
                .truth
                .lanes
                .get_mut(&key)
                .ok_or_else(|| contract("lost truth lane"))?;
            if let Some(old) = lane.samples.get(&fact.provider) {
                let old_key = (old.occurred_at_ns, old.revision);
                let new_key = (fact.occurred_at_ns, fact.revision);
                if new_key < old_key || old == &fact {
                    continue;
                }
                if new_key == old_key {
                    lane.health
                        .record_comparison(&fact.route, ComparisonOutcome::MaterialConflict)?;
                    views.push(self.view(fact.market, &fact.instrument, seq, now.unix_ns)?);
                    continue;
                }
            }
            let fresh = now.unix_ns - fact.occurred_at_ns <= binding.freshness_ns;
            if lane.pressure_after.is_none_or(|after| seq >= after) {
                lane.health.health_mut(&fact.provider)?.on_success(
                    &self.boot.profile,
                    fresh,
                    fact.quality == Quality::Healthy,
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
                    if other.values.keys().ne(fact.values.keys()) {
                        outcome = ComparisonOutcome::Malformed;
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
                    lane.health.record_comparison(&fact.route, outcome)?;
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
            lane.samples.insert(fact.provider.clone(), fact);
            views.push(self.view(market, &instrument, seq, now.unix_ns)?);
        }
        Ok(views)
    }

    pub fn view(
        &self,
        market: MarketId,
        instrument: &str,
        delivery_seq: u64,
        now_ns: i64,
    ) -> Result<TruthView> {
        let calendar = self.boot.calendar(market);
        let mut view = TruthView {
            market,
            instrument: instrument.to_string(),
            delivery_seq,
            decision_at_ns: now_ns,
            session: calendar.session_state(now_ns).ok(),
            calendar_revision: calendar.revision().to_string(),
            session_revision: self.boot.config.session_revision.clone(),
            semantic_config_hash: self.boot.config.semantic_hash()?,
            clock_healthy: self.clock_healthy,
            capabilities: BTreeMap::new(),
            facts: BTreeMap::new(),
        };
        for binding in self
            .boot
            .config
            .bindings
            .iter()
            .filter(|b| b.market == market)
        {
            let id = CapabilityId(binding.capability.clone());
            let (mut quality, mut observed, mut revision) =
                (Quality::Missing, now_ns, self.boot.config.semantic_hash()?);
            let mut observations = 0;
            if let Some(lane) = self
                .truth
                .lanes
                .get(&(binding.route.clone(), instrument.to_string()))
            {
                let status = lane.health.capability_status(&binding.route)?;
                quality = status.state;
                if status.transient.is_some() || status.recovering {
                    quality = worse_of(quality, Quality::Degraded);
                }
                if let Some(provider) = status.serving.provider()
                    && let Some(fact) = lane.samples.get(provider)
                {
                    quality = worse_of(quality, fact.quality);
                    observed = fact.occurred_at_ns;
                    observations = lane.observations.get(provider).copied().unwrap_or(0);
                    if now_ns < fact.available_at_ns || now_ns < observed {
                        quality = Quality::Missing;
                    } else if now_ns - observed > binding.freshness_ns {
                        quality = worse_of(quality, Quality::Stale);
                    }
                    revision = digest(&serde_json::to_vec(fact)?);
                    view.facts.insert(id.clone(), fact.clone());
                } else {
                    quality = worse_of(quality, Quality::Missing);
                }
            }
            if !self.clock_healthy || view.session.is_none() {
                quality = worse_of(quality, Quality::Missing);
            }
            let state = self
                .boot
                .capabilities
                .runtime_state(&id, quality, observed, revision, observations)
                .map_err(contract)?;
            view.capabilities.insert(id, state);
        }
        Ok(view)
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
        for lane in self.truth.lanes.values_mut() {
            if lane.health.registry().budgets().contains_key(provider) {
                lane.health.health_mut(provider)?.on_fault(
                    &self.boot.profile,
                    fault,
                    now.unix_ns,
                )?;
            }
        }
        Ok(())
    }

    /// Reconnect is a gap, not a successful market-data observation.
    pub fn reconnect(&mut self, provider: &ProviderId, now: Time) -> Result<()> {
        self.tick(now)?;
        self.boot.registry.budget(provider)?;
        for lane in self.truth.lanes.values_mut() {
            if lane.health.registry().budgets().contains_key(provider) {
                let health = lane.health.health_mut(provider)?;
                health.on_gap_detected(now.unix_ns)?;
                health.on_resync_started(now.unix_ns)?;
            }
        }
        Ok(())
    }

    pub fn resync_complete(&mut self, provider: &ProviderId, now: Time) -> Result<()> {
        self.tick(now)?;
        self.boot.registry.budget(provider)?;
        for lane in self.truth.lanes.values_mut() {
            if lane.health.registry().budgets().contains_key(provider) {
                lane.health
                    .health_mut(provider)?
                    .on_resync_complete(now.unix_ns)?;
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
        let calendar = self.boot.calendar(binding.market);
        let day = calendar.trading_day(now.unix_ns)?;
        let date = local_datetime(now.unix_ns, market_tz(binding.market))
            .date_naive()
            .to_string();
        let key = (route.to_string(), provider.clone());
        if self
            .pipelines
            .get(&key)
            .is_none_or(|(old_date, _)| old_date != &date)
        {
            let spec = SessionSpec::resolve(
                binding.market,
                &date,
                day.is_some(),
                day.is_some_and(|d| d.early_close),
            )?;
            self.pipelines.insert(
                key.clone(),
                (date, Pipeline::new(PipelineConfig::for_session(spec))?),
            );
        }
        let (_, pipeline) = self
            .pipelines
            .get_mut(&key)
            .ok_or_else(|| contract("lost stream pipeline"))?;
        let before = pipeline.counters();
        pipeline.on_frame(line, now.unix_ns)?;
        let after = pipeline.counters();
        let mut rows: Vec<_> = pipeline
            .take_ready(now.unix_ns, true)?
            .into_iter()
            .flat_map(|u| u.rows)
            .collect();
        rows.sort_by_key(|r| (r.ts_ns, r.instrument_id.clone(), r.revision));
        if after.parse_failures > before.parse_failures
            || after.control_rejected > before.control_rejected
            || after.bar_errors > before.bar_errors
        {
            // This feed route alone is affected; a different route using the
            // same provider still has its own observations and recovery streak.
            for ((lane_route, _), lane) in &mut self.truth.lanes {
                if lane_route == route {
                    lane.health.health_mut(&provider)?.on_fault(
                        &self.boot.profile,
                        FaultKind::Malformed,
                        now.unix_ns,
                    )?;
                }
            }
        }
        rows.iter()
            .map(|row| {
                let fact = NormalizedFact::from_bar(row, provider.clone(), route.to_string())
                    .map_err(contract)?;
                self.enqueue(fact, now)
            })
            .collect()
    }

    pub fn readiness(&mut self, now: Time) -> Result<Vec<ConditionStatement>> {
        let clock_ok = self.tick(now).is_ok() && self.clock_healthy;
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
            let lanes: Vec<_> = self
                .truth
                .lanes
                .keys()
                .filter(|(r, _)| r == route)
                .collect();
            if lanes.is_empty() {
                truth_ok = false;
            }
            for (_, instrument) in lanes {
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
