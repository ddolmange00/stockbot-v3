//! Stream owner projection; roll-ups and derived publication have separate owners.
use super::*;
use stock_stream::pipeline::PipelineCheckpoint;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamCheckpoint {
    schema: String,
    semantic_config_hash: String,
    captured_at_ns: i64,
    pipelines: Vec<StreamRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StreamRow {
    route: String,
    provider: ProviderId,
    date: String,
    state: PipelineCheckpoint,
}

impl StreamCheckpoint {
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }
}

impl RuntimeComposition {
    /// Live frames and restored pipelines resolve the same pinned calendar.
    pub(super) fn stream_config(&self, market: MarketId, date: &str) -> Result<PipelineConfig> {
        let base = SessionSpec::resolve(market, date, true, false)?;
        let local_date = local_datetime(base.midnight_ns(), market_tz(market)).date_naive();
        if local_date.to_string() != date {
            return Err(contract("noncanonical stream session date"));
        }
        let calendar = self.boot.calendar(market);
        let day = calendar.trading_day(base.midnight_ns())?;
        let spec = SessionSpec::resolve(
            market,
            date,
            day.is_some(),
            day.is_some_and(|d| d.early_close),
        )?
        .with_session_hours(calendar.session_hours(local_date)?)?;
        Ok(PipelineConfig::for_session(spec))
    }

    /// Captures without flushing a forming bar or manufacturing a frame.
    /// This projection is not a per-tick full-universe durable payload.
    pub fn stream_checkpoint(&self) -> Result<StreamCheckpoint> {
        if !self.queue.is_empty() {
            return Err(contract("stream checkpoint requires a drained queue"));
        }
        let pipelines = self
            .pipelines
            .iter()
            .map(|((route, provider), (date, pipeline))| {
                Ok(StreamRow {
                    route: route.clone(),
                    provider: provider.clone(),
                    date: date.clone(),
                    state: pipeline.checkpoint(self.last_time.unix_ns)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(StreamCheckpoint {
            schema: "composition_stream.v1".into(),
            semantic_config_hash: self.boot.config.semantic_hash()?,
            captured_at_ns: self.last_time.unix_ns,
            pipelines,
        })
    }

    /// Stages every route/provider pipeline before installing any. Declarations
    /// precede this call; it restores neither common-truth health nor history.
    pub fn restore_stream_checkpoint(&mut self, saved: &StreamCheckpoint) -> Result<()> {
        if !self.queue.is_empty()
            || !self.pipelines.is_empty()
            || saved.schema != "composition_stream.v1"
            || saved.semantic_config_hash != self.boot.config.semantic_hash()?
            || saved.captured_at_ns < 0
            || saved.captured_at_ns > self.last_time.unix_ns
        {
            return Err(contract(
                "invalid stream checkpoint boundary or nonempty destination",
            ));
        }
        let mut pipelines = BTreeMap::new();
        let mut previous = None;
        for row in &saved.pipelines {
            let binding = self.binding(&row.route)?;
            let registered = self.boot.registry.route(&row.route)?;
            let key = (row.route.clone(), row.provider.clone());
            if binding.capability != SOURCE_BARS
                || (registered.primary != row.provider
                    && !registered.fallback.contains(&row.provider))
                || previous.as_ref().is_some_and(|old| old >= &key)
                || row.state.captured_at_ns() != saved.captured_at_ns
            {
                return Err(contract("foreign, repeated or inconsistent stream lane"));
            }
            let config = self.stream_config(binding.market, &row.date)?;
            if config.session.midnight_ns() > saved.captured_at_ns {
                return Err(contract("future stream session"));
            }
            let pipeline =
                Pipeline::restore_checkpoint(&row.state, config, self.last_time.unix_ns)?;
            previous = Some(key.clone());
            pipelines.insert(key, (row.date.clone(), pipeline));
        }
        self.pipelines = pipelines;
        Ok(())
    }
}
