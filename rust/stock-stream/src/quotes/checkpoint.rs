//! Owner validation for open and already-closed book seconds.
use super::*;
use crate::pipeline::checkpoint_identity;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct QuoteSecondsCheckpoint {
    open: Vec<QuoteRow>,
    closed_through: Vec<(String, i64)>,
    pending: Vec<QuoteRow>,
    pending_since_ns: Option<i64>,
}

impl QuoteSeconds {
    pub(crate) fn checkpoint(&self) -> QuoteSecondsCheckpoint {
        QuoteSecondsCheckpoint {
            open: self.open.values().cloned().collect(),
            closed_through: self
                .closed_through
                .iter()
                .map(|(id, at)| (id.clone(), *at))
                .collect(),
            pending: self.pending.clone(),
            pending_since_ns: self.pending_since_ns,
        }
    }

    pub(crate) fn restore_checkpoint(
        saved: &QuoteSecondsCheckpoint,
        market: MarketId,
        scheme: IdScheme,
        enabled: bool,
        clock: Option<i64>,
        quote_sla_ns: i64,
    ) -> Result<Self, StreamError> {
        let invalid = |reason: &str| StreamError::Checkpoint {
            reason: reason.into(),
        };
        if (!enabled
            && (!saved.open.is_empty()
                || !saved.closed_through.is_empty()
                || !saved.pending.is_empty()
                || saved.pending_since_ns.is_some()))
            || saved.pending.is_empty() != saved.pending_since_ns.is_none()
            || saved
                .pending_since_ns
                .is_some_and(|at| at < 0 || clock.is_none_or(|now| at > now))
        {
            return Err(invalid("quote seconds enablement or pending clock differs"));
        }
        let validate = |row: &QuoteRow| -> Result<(), StreamError> {
            row.check()?;
            checkpoint_identity(&row.instrument_id, market, scheme)?;
            let venue = match market {
                MarketId::Kr => "KRX",
                MarketId::Us => "OVERSEAS",
            };
            if row.market != market.code()
                || row.venue != venue
                || row.source_id != SOURCE_ID
                || row.ts_ns < 0
                || row.revision != 0
                || row.pit_available_at_ns != row.ingested_at_ns
                || clock.is_none_or(|now| row.ingested_at_ns > now)
                || (row.quality == QuoteQualityKind::Normal
                    && row.ingested_at_ns.saturating_sub(row.occurred_at_ns) > quote_sla_ns)
                || (row.quality == QuoteQualityKind::Stale
                    && row.ingested_at_ns.saturating_sub(row.occurred_at_ns) <= quote_sla_ns)
            {
                return Err(invalid("quote second identity, source or receipt differs"));
            }
            Ok(())
        };
        let mut restored = Self::default();
        let mut previous: Option<&str> = None;
        for (id, at) in &saved.closed_through {
            checkpoint_identity(id, market, scheme)?;
            if previous.is_some_and(|old| old >= id.as_str())
                || *at < 0
                || at % SECOND_NS != 0
                || clock.is_none_or(|now| *at > now)
            {
                return Err(invalid("invalid or repeated quote close watermark"));
            }
            restored.closed_through.insert(id.clone(), *at);
            previous = Some(id);
        }
        previous = None;
        for row in &saved.open {
            validate(row)?;
            if previous.is_some_and(|old| old >= row.instrument_id.as_str())
                || restored
                    .closed_through
                    .get(&row.instrument_id)
                    .is_some_and(|at| row.ts_ns <= *at)
            {
                return Err(invalid(
                    "open quote precedes closed watermark or repeats identity",
                ));
            }
            previous = Some(&row.instrument_id);
            restored.open.insert(row.instrument_id.clone(), row.clone());
        }
        let mut keys = BTreeSet::new();
        let mut per_instrument = BTreeMap::new();
        if saved.pending.first().is_some_and(|row| {
            saved
                .pending_since_ns
                .is_none_or(|at| at < row.ingested_at_ns)
        }) {
            return Err(invalid("oldest pending quote closed before its receipt"));
        }
        for row in &saved.pending {
            validate(row)?;
            if !keys.insert(row.key())
                || restored
                    .closed_through
                    .get(&row.instrument_id)
                    .is_none_or(|at| row.ts_ns > *at)
                || per_instrument
                    .insert(&row.instrument_id, row.ts_ns)
                    .is_some_and(|old| old >= row.ts_ns)
            {
                return Err(invalid("pending quote repeats or exceeds close proof"));
            }
            restored.pending.push(row.clone());
        }
        restored.pending_since_ns = saved.pending_since_ns;
        Ok(restored)
    }
}
