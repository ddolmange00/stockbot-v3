//! Typed aggregation proof, validated before constructing engine state.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AggregationCheckpoint {
    schema: String,
    configuration_hash: String,
    captured_at_ns: i64,
    instrument: Option<(InstrumentId, MarketId)>,
    session_start_ns: Option<i64>,
    excluded_by_policy: u64,
    observed_price_scale: Option<u8>,
    observed_size_scale: Option<u8>,
    current_start_ns: Option<i64>,
    current: Option<AccumulatorState>,
    closed: Vec<ClosedState>,
    last_event_ns: Option<i64>,
    outages: Vec<(i64, i64)>,
    ingest_watermark_ns: Option<i64>,
    next_close_start_ns: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccumulatorState {
    open: Fixed,
    high: Fixed,
    low: Fixed,
    close: Fixed,
    volume: Fixed,
    turnover: Fixed,
    first_ts_ns: i64,
    last_ts_ns: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ClosedState {
    start_ns: i64,
    accumulator: Option<AccumulatorState>,
    observed: bool,
    coverage_gap: bool,
    revision: u32,
    finalized_at_ns: i64,
}

fn invalid(reason: &str) -> ProviderError {
    ProviderError::InvalidAggregationCheckpoint {
        reason: reason.into(),
    }
}

impl AccumulatorState {
    fn of(a: &Accumulator) -> Self {
        Self {
            open: a.open,
            high: a.high,
            low: a.low,
            close: a.close,
            volume: a.volume,
            turnover: a.turnover,
            first_ts_ns: a.first_ts_ns,
            last_ts_ns: a.last_ts_ns,
        }
    }

    fn restore(
        &self,
        start: i64,
        interval: i64,
        capture: i64,
    ) -> Result<Accumulator, ProviderError> {
        let end = start
            .checked_add(interval)
            .ok_or_else(|| invalid("interval end overflows"))?;
        let prices = [self.open, self.high, self.low, self.close];
        if self.first_ts_ns < start
            || self.last_ts_ns < self.first_ts_ns
            || self.last_ts_ns >= end
            || self.last_ts_ns > capture
            || prices
                .iter()
                .any(|p| p.raw() <= 0 || p.scale() != self.open.scale())
            || self.low.raw() > self.open.raw().min(self.close.raw())
            || self.high.raw() < self.open.raw().max(self.close.raw())
            || self.low.raw() > self.high.raw()
            || self.volume.raw() <= 0
            || self.turnover.raw() <= 0
            || self.turnover.scale() != self.open.scale()
        {
            return Err(invalid("invalid accumulator geometry, unit or event clock"));
        }
        Ok(Accumulator {
            open: self.open,
            high: self.high,
            low: self.low,
            close: self.close,
            volume: self.volume,
            turnover: self.turnover,
            first_ts_ns: self.first_ts_ns,
            last_ts_ns: self.last_ts_ns,
        })
    }
}

impl AggregationCheckpoint {
    /// Latest feed receipt retained by this aggregation owner.
    pub const fn ingest_watermark_ns(&self) -> Option<i64> {
        self.ingest_watermark_ns
    }

    /// Actual capture boundary, never a fabricated feed observation.
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }

    /// Bound instrument and market, if the stream has supplied an identity.
    pub fn instrument(&self) -> Option<(&InstrumentId, MarketId)> {
        self.instrument
            .as_ref()
            .map(|(instrument, market)| (instrument, *market))
    }
}

impl TickAggregator {
    fn configuration_hash(&self) -> Result<String, ProviderError> {
        let policy: Vec<_> = SessionState::ALL
            .into_iter()
            .filter(|state| self.rules.policy.admits(*state))
            .map(SessionState::code)
            .collect();
        let data = serde_json::to_vec(&(
            "aggregation_config.v1",
            self.tf,
            self.late_grace_ns,
            self.feed_sla_ns,
            self.price_scale,
            policy,
            self.rules.session.market,
            self.rules.session.is_trading_day,
            self.rules.session.early_close,
            self.rules.session.hours(),
        ))
        .map_err(|_| invalid("configuration could not be encoded"))?;
        Ok(hex::encode(Sha256::digest(data)))
    }

    /// Captures forming bars, revisable bars and event-time coverage without
    /// touching their clocks, grace windows or revisions.
    pub fn checkpoint(&self, captured_at_ns: i64) -> Result<AggregationCheckpoint, ProviderError> {
        let saved = AggregationCheckpoint {
            schema: "tick_aggregation.v1".into(),
            configuration_hash: self.configuration_hash()?,
            captured_at_ns,
            instrument: self.instrument.clone(),
            session_start_ns: self.session_start_ns,
            excluded_by_policy: self.excluded_by_policy,
            observed_price_scale: self.observed_price_scale,
            observed_size_scale: self.observed_size_scale,
            current_start_ns: self.current_start_ns,
            current: self.current.as_ref().map(AccumulatorState::of),
            closed: self
                .closed
                .iter()
                .map(|(start, bar)| ClosedState {
                    start_ns: *start,
                    accumulator: bar.accumulator.as_ref().map(AccumulatorState::of),
                    observed: bar.observed,
                    coverage_gap: bar.coverage_gap,
                    revision: bar.revision,
                    finalized_at_ns: bar.finalized_at_ns,
                })
                .collect(),
            last_event_ns: self.last_event_ns,
            outages: self.outages.clone(),
            ingest_watermark_ns: self.ingest_watermark_ns,
            next_close_start_ns: self.next_close_start_ns,
        };
        // The producer uses the same validator as the reader.
        Self::restore_checkpoint(
            &saved,
            self.tf,
            self.late_grace_ns,
            self.feed_sla_ns,
            self.price_scale,
            self.rules,
            captured_at_ns,
        )?;
        Ok(saved)
    }

    /// Restores only under an explicitly supplied active aggregation contract.
    /// All state is staged; no incoming event is synthesized to bind identity.
    pub fn restore_checkpoint(
        saved: &AggregationCheckpoint,
        tf: Timeframe,
        late_grace_ns: i64,
        feed_sla_ns: i64,
        price_scale: u8,
        rules: SessionRules,
        now_ns: i64,
    ) -> Result<Self, ProviderError> {
        let mut restored = Self::new(tf, late_grace_ns, feed_sla_ns, price_scale, rules)?;
        if saved.schema != "tick_aggregation.v1"
            || saved.captured_at_ns < 0
            || saved.captured_at_ns > now_ns
            || saved.configuration_hash != restored.configuration_hash()?
        {
            return Err(invalid("schema, configuration or capture boundary differs"));
        }
        let capture = saved.captured_at_ns;
        if saved
            .ingest_watermark_ns
            .is_some_and(|at| at < 0 || at > capture)
            || saved.last_event_ns.is_some_and(|at| {
                at < 0 || saved.ingest_watermark_ns.is_none_or(|ingest| at > ingest)
            })
            || saved.session_start_ns.is_some_and(|at| at < 0)
            || saved
                .instrument
                .as_ref()
                .is_some_and(|(_, market)| *market != rules.session.market)
            || saved.current_start_ns.is_some() != saved.current.is_some()
            || (saved.instrument.is_none()
                && (saved.session_start_ns.is_some()
                    || saved.current.is_some()
                    || !saved.closed.is_empty()
                    || saved.next_close_start_ns.is_some()))
        {
            return Err(invalid("invalid identity or receipt/event memory"));
        }
        for scale in [saved.observed_price_scale, saved.observed_size_scale]
            .into_iter()
            .flatten()
        {
            Fixed::new(0, scale).map_err(|_| invalid("invalid observed scale"))?;
        }
        if saved.observed_price_scale.is_some() != saved.observed_size_scale.is_some()
            || (saved.observed_price_scale.is_some() && saved.last_event_ns.is_none())
        {
            return Err(invalid("observed scales lack a print receipt"));
        }
        let aligned = |start: i64| start >= 0 && start % restored.interval_ns == 0;
        if saved.next_close_start_ns.is_some_and(|start| {
            !aligned(start)
                || (start > capture && (saved.last_event_ns.is_some() || !saved.closed.is_empty()))
        }) || saved.current_start_ns.is_some_and(|start| {
            !aligned(start) || saved.next_close_start_ns != Some(start) || !rules.admits_ns(start)
        }) {
            return Err(invalid("invalid forming or close watermark"));
        }
        if let (Some(start), Some(a)) = (saved.current_start_ns, &saved.current) {
            if saved.last_event_ns.is_none_or(|last| a.last_ts_ns > last) {
                return Err(invalid("forming accumulator exceeds feed event proof"));
            }
            restored.current = Some(a.restore(start, restored.interval_ns, capture)?);
        }
        let mut previous = None;
        for row in &saved.closed {
            if !aligned(row.start_ns)
                || !rules.admits_ns(row.start_ns)
                || previous.is_some_and(|start| start >= row.start_ns)
                || saved
                    .next_close_start_ns
                    .is_none_or(|next| row.start_ns >= next)
                || row
                    .start_ns
                    .checked_add(restored.interval_ns)
                    .is_none_or(|end| end > capture)
                || row.finalized_at_ns < 0
                || row.finalized_at_ns > saved.ingest_watermark_ns.unwrap_or(0)
                || (row.accumulator.is_some() && !row.observed)
                || (row.accumulator.is_none()
                    && (row.revision != 0 || (row.observed && row.coverage_gap)))
                || row
                    .accumulator
                    .as_ref()
                    .is_some_and(|a| saved.last_event_ns.is_none_or(|last| a.last_ts_ns > last))
                || (row.observed
                    && row.accumulator.is_none()
                    && saved.last_event_ns.is_none_or(|last| {
                        row.start_ns
                            .checked_add(restored.interval_ns)
                            .is_none_or(|end| last < end)
                    }))
            {
                return Err(invalid("invalid, repeated or unproven closed interval"));
            }
            let accumulator = row
                .accumulator
                .as_ref()
                .map(|a| a.restore(row.start_ns, restored.interval_ns, capture))
                .transpose()?;
            restored.closed.insert(
                row.start_ns,
                ClosedBar {
                    accumulator,
                    observed: row.observed,
                    coverage_gap: row.coverage_gap,
                    revision: row.revision,
                    finalized_at_ns: row.finalized_at_ns,
                },
            );
            previous = Some(row.start_ns);
        }
        let mut previous_to = None;
        for (from, to) in &saved.outages {
            if *from < 0
                || from >= to
                || saved.last_event_ns.is_none_or(|last| *to > last)
                || previous_to.is_some_and(|previous| previous > *from)
            {
                return Err(invalid("invalid or overlapping outage proof"));
            }
            previous_to = Some(*to);
        }
        if (saved.current.is_some() || saved.closed.iter().any(|bar| bar.accumulator.is_some()))
            && (saved.last_event_ns.is_none()
                || saved.ingest_watermark_ns.is_none()
                || saved.observed_price_scale.is_none())
        {
            return Err(invalid("traded aggregate lacks actual feed proof"));
        }
        restored.instrument = saved.instrument.clone();
        restored.session_start_ns = saved.session_start_ns;
        restored.excluded_by_policy = saved.excluded_by_policy;
        restored.observed_price_scale = saved.observed_price_scale;
        restored.observed_size_scale = saved.observed_size_scale;
        restored.current_start_ns = saved.current_start_ns;
        restored.last_event_ns = saved.last_event_ns;
        restored.outages = saved.outages.clone();
        restored.ingest_watermark_ns = saved.ingest_watermark_ns;
        restored.next_close_start_ns = saved.next_close_start_ns;
        Ok(restored)
    }
}
