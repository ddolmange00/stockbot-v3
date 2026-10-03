//! Roll-up projection only: pipelines, canonical history and derived facts
//! have separate owners and must join this before Runner recovery is enabled.
use super::*;
use crate::composition::bars::checkpoint::{BarLanesCheckpoint, WeeklyCheckpoint};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RollupCheckpoint {
    schema: String,
    semantic_config_hash: String,
    captured_at_ns: i64,
    layout_hash: String,
    bars: Vec<BarRowCheckpoint>,
    weekly: Vec<WeeklyRowCheckpoint>,
    closed_sessions: Vec<(MarketId, i64)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BarRowCheckpoint {
    route: String,
    provider: ProviderId,
    instrument: String,
    state: BarLanesCheckpoint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WeeklyRowCheckpoint {
    route: String,
    provider: ProviderId,
    instrument: String,
    state: WeeklyCheckpoint,
}

impl RollupCheckpoint {
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }
}

impl RuntimeComposition {
    fn rollup_layout_hash(&self) -> Result<String> {
        let bars = self.bar_lanes.as_ref().map(|bars| {
            let routes: Vec<_> = bars
                .routes
                .iter()
                .map(|(route, source)| (route, source.market, source.tape, &source.targets))
                .collect();
            (bars.spec.declared(), bars.spec.policy_key(), routes)
        });
        let weekly = self.weekly.as_ref().map(|weekly| &weekly.routes);
        Ok(digest(&serde_json::to_vec(&(
            "rollup_layout.v1",
            bars,
            weekly,
        ))?))
    }

    /// Captures drained roll-up state. This deliberately makes no claim about
    /// stream pipeline or derivation recovery, and is not a tick write payload.
    pub fn rollup_checkpoint(&self) -> Result<RollupCheckpoint> {
        if !self.queue.is_empty() {
            return Err(contract("roll-up checkpoint requires a drained queue"));
        }
        let bars = self
            .bar_lanes
            .as_ref()
            .map(|bars| {
                bars.lanes
                    .iter()
                    .map(|((route, provider, instrument), lane)| BarRowCheckpoint {
                        route: route.clone(),
                        provider: provider.clone(),
                        instrument: instrument.clone(),
                        state: lane.checkpoint(&bars.spec),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let weekly = self
            .weekly
            .as_ref()
            .map(|weekly| {
                weekly
                    .lanes
                    .iter()
                    .map(
                        |((route, provider, instrument), lane)| WeeklyRowCheckpoint {
                            route: route.clone(),
                            provider: provider.clone(),
                            instrument: instrument.clone(),
                            state: lane.checkpoint(),
                        },
                    )
                    .collect()
            })
            .unwrap_or_default();
        let closed_sessions = MarketId::ALL
            .into_iter()
            .filter_map(|market| {
                self.closed_sessions
                    .get(market.code())
                    .map(|close| (market, *close))
            })
            .collect();
        Ok(RollupCheckpoint {
            schema: "rollup_checkpoint.v1".into(),
            semantic_config_hash: self.boot.config.semantic_hash()?,
            captured_at_ns: self.last_time.unix_ns,
            layout_hash: self.rollup_layout_hash()?,
            bars,
            weekly,
            closed_sessions,
        })
    }

    fn rollup_identity(
        &self,
        route: &str,
        provider: &ProviderId,
        instrument: &str,
    ) -> Result<MarketId> {
        if instrument.trim().is_empty() || instrument.len() > 256 {
            return Err(contract("invalid roll-up instrument"));
        }
        let binding = self.binding(route)?;
        let registered = self.boot.registry.route(route)?;
        if registered.primary != *provider && !registered.fallback.contains(provider) {
            return Err(contract("foreign roll-up provider"));
        }
        Ok(binding.market)
    }

    /// Validates the entire batch before assigning any state. Call after all
    /// declarations, on empty roll-ups, with the same capture boundary as the
    /// other engine projections. It does not restore delivery/health proof.
    pub fn restore_rollup_checkpoint(&mut self, saved: &RollupCheckpoint) -> Result<()> {
        if !self.queue.is_empty()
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
            || saved.schema != "rollup_checkpoint.v1"
            || saved.semantic_config_hash != self.boot.config.semantic_hash()?
            || saved.layout_hash != self.rollup_layout_hash()?
            || saved.captured_at_ns < 0
            || saved.captured_at_ns > self.last_time.unix_ns
        {
            return Err(contract(
                "invalid roll-up checkpoint boundary or nonempty destination",
            ));
        }
        let mut bars = BTreeMap::new();
        for row in &saved.bars {
            let market = self.rollup_identity(&row.route, &row.provider, &row.instrument)?;
            let declared = self
                .bar_lanes
                .as_ref()
                .ok_or_else(|| contract("undeclared roll-up"))?;
            let source = declared
                .routes
                .get(&row.route)
                .ok_or_else(|| contract("foreign roll-up route"))?;
            if source.market != market {
                return Err(contract("foreign roll-up market"));
            }
            let key = (
                row.route.clone(),
                row.provider.clone(),
                row.instrument.clone(),
            );
            let lane = BarLanes::restore_checkpoint(
                &row.state,
                &declared.spec,
                self.boot.calendar(market),
                saved.captured_at_ns,
            )
            .map_err(|e| contract(e.to_string()))?;
            if bars.insert(key, lane).is_some() {
                return Err(contract("repeated roll-up lane"));
            }
        }
        let mut weekly = BTreeMap::new();
        for row in &saved.weekly {
            let market = self.rollup_identity(&row.route, &row.provider, &row.instrument)?;
            if !self
                .weekly
                .as_ref()
                .is_some_and(|weekly| weekly.routes.contains_key(&row.route))
            {
                return Err(contract("undeclared weekly route"));
            }
            let key = (
                row.route.clone(),
                row.provider.clone(),
                row.instrument.clone(),
            );
            let lane = WeeklyLane::restore_checkpoint(
                &row.state,
                self.boot.calendar(market),
                saved.captured_at_ns,
            )
            .map_err(|e| contract(e.to_string()))?;
            if weekly.insert(key, lane).is_some() {
                return Err(contract("repeated weekly lane"));
            }
        }
        let mut closed = BTreeMap::new();
        for (market, close) in &saved.closed_sessions {
            let date = local_datetime(*close, market_tz(*market)).date_naive();
            if *close < 0
                || *close > saved.captured_at_ns
                || !session_interval(Timeframe::D1, self.boot.calendar(*market), date)?
                    .is_some_and(|session| session.end_ns == *close)
                || closed.insert(market.code(), *close).is_some()
            {
                return Err(contract("invalid or repeated roll-up session close"));
            }
        }
        if let Some(declared) = self.bar_lanes.as_mut() {
            declared.lanes = bars;
        }
        if let Some(declared) = self.weekly.as_mut() {
            declared.lanes = weekly;
        }
        self.closed_sessions = closed;
        Ok(())
    }
}
