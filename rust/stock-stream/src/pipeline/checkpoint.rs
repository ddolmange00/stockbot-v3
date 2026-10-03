//! Whole pipeline proof. Only validated owner DTOs construct mutable state.
use super::*;
use crate::quotes::QuoteSecondsCheckpoint;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use stock_feed::sequence::SequenceCheckpoint;
use stock_provider::aggregate::AggregationCheckpoint;
use stock_provider::quote::QuoteCheckpoint;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// Validated owner projections at a pipeline capture boundary.
pub struct PipelineCheckpoint {
    schema: String,
    configuration_hash: String,
    captured_at_ns: i64,
    aggregators: Vec<AggregationState>,
    quotes: Vec<(String, QuoteCheckpoint)>,
    prints: Vec<(String, LastPrint)>,
    quote_seconds: QuoteSecondsCheckpoint,
    dedup: Vec<u8>,
    sequence: SequenceCheckpoint,
    pending: Vec<PendingState>,
    pending_since_ns: Option<i64>,
    last_now_ns: Option<i64>,
    last_evict_second: Option<i64>,
    counters: PipelineCounters,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AggregationState {
    instrument: String,
    tr_id: String,
    price_scale: u8,
    state: AggregationCheckpoint,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingState {
    bar: LiveBar,
    observed_at_ns: i64,
    tr_id: String,
}

fn invalid(reason: &str) -> StreamError {
    StreamError::Checkpoint {
        reason: reason.into(),
    }
}

pub(crate) fn checkpoint_identity(
    id: &str,
    market: MarketId,
    scheme: IdScheme,
) -> Result<(), StreamError> {
    InstrumentId::new(id)?;
    if scheme == IdScheme::Canonical {
        let canonical = stock_symbol::CanonicalId::parse(id)
            .map_err(|_| invalid("invalid canonical identity"))?;
        if canonical.market() != market {
            return Err(invalid("canonical namespace disagrees with stream market"));
        }
    }
    Ok(())
}

fn trade_tr(tr: &str, market: MarketId) -> Result<&'static str, StreamError> {
    match (market, tr) {
        (MarketId::Kr, TRADE_TR_ID) => Ok(TRADE_TR_ID),
        (MarketId::Us, OVERSEAS_TRADE_TR_ID) => Ok(OVERSEAS_TRADE_TR_ID),
        _ => Err(invalid(
            "aggregation source is not this market's admitted trade TR",
        )),
    }
}

impl PipelineConfig {
    fn checkpoint_hash(&self) -> Result<String, StreamError> {
        let ledger_hash = match &self.resolver {
            None => None,
            Some(resolver) => {
                let ledger = resolver
                    .checkpoint_ledger()
                    .ok_or_else(|| invalid("resolver has no replayable checkpoint provenance"))?;
                let mut ordered: Vec<_> = ledger.iter().collect();
                ordered.sort_by(|a, b| a.ledger_key().cmp(&b.ledger_key()));
                let encoded = serde_json::to_vec(&("resolver_ledger.v1", ordered))
                    .map_err(|_| invalid("resolver ledger encoding failed"))?;
                Some(hex::encode(Sha256::digest(encoded)))
            }
        };
        let policy: Vec<_> = stock_data::calendar::session::SessionState::ALL
            .into_iter()
            .filter(|state| self.rules.policy.admits(*state))
            .map(stock_data::calendar::session::SessionState::code)
            .collect();
        let encoded = serde_json::to_vec(&(
            "pipeline_config.v1",
            (
                self.session.market(),
                self.session.date_iso(),
                self.session.midnight_ns(),
                self.session.is_trading_day(),
                self.session.early_close(),
                self.session.hours(),
                policy,
            ),
            (
                self.late_grace_ns,
                self.feed_sla_ns,
                self.quote_sla_ns,
                self.persist_quotes,
                self.stale_after_ns,
                self.dedup_ttl_ns,
                self.batch_rows,
                self.batch_interval_ns,
                self.bucket_count,
                &self.provider_id,
                self.id_scheme(),
                ledger_hash,
            ),
        ))
        .map_err(|_| invalid("pipeline configuration encoding failed"))?;
        Ok(hex::encode(Sha256::digest(encoded)))
    }
}

impl PipelineCheckpoint {
    /// Capture receipt boundary, never a new frame or successful observation.
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }
}

impl Pipeline {
    /// Captures the current owner states without flushing pending output.
    /// This whole-state API is not a per-tick durable delta writer.
    pub fn checkpoint(&self, captured_at_ns: i64) -> Result<PipelineCheckpoint, StreamError> {
        let saved = PipelineCheckpoint {
            schema: "stream_pipeline.v1".into(),
            configuration_hash: self.config.checkpoint_hash()?,
            captured_at_ns,
            aggregators: self
                .aggregators
                .iter()
                .map(|(instrument, entry)| {
                    Ok(AggregationState {
                        instrument: instrument.clone(),
                        tr_id: entry.tr_id.into(),
                        price_scale: entry.aggregator.price_scale(),
                        state: entry.aggregator.checkpoint(captured_at_ns)?,
                    })
                })
                .collect::<Result<Vec<_>, StreamError>>()?,
            quotes: self
                .quotes
                .iter()
                .map(|(id, quote)| {
                    Ok((
                        id.clone(),
                        quote.checkpoint(captured_at_ns, self.config.quote_sla_ns)?,
                    ))
                })
                .collect::<Result<Vec<_>, StreamError>>()?,
            prints: self
                .prints
                .iter()
                .map(|(id, print)| (id.clone(), *print))
                .collect(),
            quote_seconds: self.quote_seconds.checkpoint(),
            dedup: self.dedup.snapshot()?,
            sequence: self.sequence.checkpoint(captured_at_ns)?,
            pending: self
                .pending
                .iter()
                .map(|p| PendingState {
                    bar: p.bar.clone(),
                    observed_at_ns: p.observed_at_ns,
                    tr_id: p.tr_id.into(),
                })
                .collect(),
            pending_since_ns: self.pending_since_ns,
            last_now_ns: self.last_now_ns,
            last_evict_second: self.last_evict_second,
            counters: self.counters,
        };
        Self::restore_checkpoint(&saved, self.config.clone(), captured_at_ns)?;
        Ok(saved)
    }

    /// Builds a new pipeline only after validating the complete saved batch.
    /// The next real frame/idle/flush owns all clock and feed transitions.
    pub fn restore_checkpoint(
        saved: &PipelineCheckpoint,
        config: PipelineConfig,
        now_ns: i64,
    ) -> Result<Self, StreamError> {
        let mut restored = Self::new(config)?;
        if saved.schema != "stream_pipeline.v1"
            || saved.captured_at_ns < 0
            || saved.captured_at_ns > now_ns
            || saved.configuration_hash != restored.config.checkpoint_hash()?
        {
            return Err(invalid(
                "pipeline schema, configuration or capture boundary differs",
            ));
        }
        let clock = saved.last_now_ns;
        let beyond = |at: i64| at < 0 || clock.is_none_or(|now| at > now);
        if clock.is_some_and(|at| at < 0 || at > saved.captured_at_ns)
            || saved.pending.is_empty() != saved.pending_since_ns.is_none()
            || saved.pending_since_ns.is_some_and(beyond)
            || saved.last_evict_second.is_some_and(|second| {
                second < 0 || clock.is_none_or(|at| second > at.div_euclid(NS_PER_SEC))
            })
        {
            return Err(invalid(
                "pipeline clock or pending boundary is inconsistent",
            ));
        }
        let scheme = restored.config.id_scheme();
        let market = restored.config.session.market();
        let dedup = DedupStore::restore_as(&saved.dedup, scheme)?;
        if dedup.ttl_by_class() != restored.dedup.ttl_by_class()
            || dedup.clock_ns().is_some_and(beyond)
            || saved.counters.dedup_slots != dedup.len() as u64
        {
            return Err(invalid(
                "dedup configuration, receipt or slot count differs",
            ));
        }
        if saved.sequence.captured_at_ns() != saved.captured_at_ns {
            return Err(invalid("sequence capture differs"));
        }
        let sequence = SeqTracker::restore_checkpoint(
            &saved.sequence,
            restored.config.stale_after_ns,
            stock_feed::sequence::MAX_BUFFERED_DELTAS,
            now_ns,
        )?;
        if sequence.clock_ns().is_some_and(beyond) {
            return Err(invalid("sequence event exceeds pipeline clock"));
        }
        let mut previous: Option<&str> = None;
        for row in &saved.aggregators {
            checkpoint_identity(&row.instrument, market, scheme)?;
            if previous.is_some_and(|id| id >= row.instrument.as_str())
                || row.state.captured_at_ns() != saved.captured_at_ns
                || row.state.ingest_watermark_ns().is_some_and(beyond)
                || row
                    .state
                    .instrument()
                    .is_none_or(|(id, m)| id.as_str() != row.instrument || m != market)
                || (market == MarketId::Kr
                    && row.price_scale != stock_provider::kis::frame::KRX_PRICE_SCALE)
            {
                return Err(invalid(
                    "aggregation identity, unit, order or receipt differs",
                ));
            }
            let tr_id = trade_tr(&row.tr_id, market)?;
            let aggregator = TickAggregator::restore_checkpoint(
                &row.state,
                Timeframe::S1,
                restored.config.late_grace_ns,
                restored.config.feed_sla_ns,
                row.price_scale,
                restored.config.rules,
                now_ns,
            )?;
            restored.aggregators.insert(
                row.instrument.clone(),
                InstrumentAggregator { aggregator, tr_id },
            );
            previous = Some(&row.instrument);
        }
        previous = None;
        for (id, saved_quote) in &saved.quotes {
            checkpoint_identity(id, market, scheme)?;
            if previous.is_some_and(|old| old >= id.as_str())
                || saved_quote.captured_at_ns() != saved.captured_at_ns
            {
                return Err(invalid("quote order or capture differs"));
            }
            let quote = CanonicalQuote::restore_checkpoint(
                saved_quote,
                restored.config.quote_sla_ns,
                now_ns,
            )?;
            if beyond(quote.pit().ingested_at_ns()) {
                return Err(invalid("quote receipt exceeds pipeline clock"));
            }
            let expected_venue = match market {
                MarketId::Kr => VENUE_KRX,
                MarketId::Us => VENUE_OVERSEAS,
            };
            if quote.venue().as_str() != expected_venue {
                return Err(invalid("quote venue differs from stream market"));
            }
            let expected = match &restored.config.resolver {
                None => quote.instrument_id().as_str().to_string(),
                Some(resolver) => resolver
                    .resolve(&ResolveQuery {
                        provider_id: &restored.config.provider_id,
                        venue: if market == MarketId::Kr {
                            Some(SymbolVenue::Krx)
                        } else {
                            None
                        },
                        symbol: quote.instrument_id().as_str(),
                        at_ns: quote.pit().occurred_at_ns(),
                    })
                    .instrument()
                    .ok_or_else(|| invalid("saved book is unresolved under active ledger"))?
                    .as_str()
                    .to_string(),
            };
            if &expected != id {
                return Err(invalid(
                    "quote key disagrees with original symbol resolution",
                ));
            }
            restored.quotes.insert(id.clone(), quote);
            previous = Some(id);
        }
        previous = None;
        for (id, print) in &saved.prints {
            checkpoint_identity(id, market, scheme)?;
            Fixed::new(print.price, print.price_scale)?;
            if previous.is_some_and(|old| old >= id.as_str())
                || print.price <= 0
                || print.occurred_at_ns < 0
                || print.occurred_at_ns > print.received_ns
                || beyond(print.received_ns)
                || !restored.aggregators.contains_key(id)
            {
                return Err(invalid("last print lacks identity or receipt proof"));
            }
            restored.prints.insert(id.clone(), *print);
            previous = Some(id);
        }
        restored.quote_seconds = QuoteSeconds::restore_checkpoint(
            &saved.quote_seconds,
            market,
            scheme,
            restored.config.persist_quotes,
            clock,
            restored.config.quote_sla_ns,
        )?;
        let mut keys = BTreeSet::new();
        let mut last_receipt = None;
        for row in &saved.pending {
            let bar = &row.bar;
            checkpoint_identity(bar.instrument_id().as_str(), market, scheme)?;
            if bar.market() != market
                || bar.tf() != Timeframe::S1
                || bar.status() != BarStatus::Traded
                || bar.interval_end_ns() > row.observed_at_ns
                || beyond(row.observed_at_ns)
                || last_receipt.is_some_and(|at| at > row.observed_at_ns)
                || !restored.config.rules.admits_ns(bar.interval_start_ns())
                || !restored
                    .aggregators
                    .contains_key(bar.instrument_id().as_str())
                || !keys.insert((
                    bar.instrument_id().as_str(),
                    bar.interval_start_ns(),
                    bar.revision(),
                ))
            {
                return Err(invalid(
                    "pending bar lacks source, interval or publication proof",
                ));
            }
            restored.pending.push(PendingBar {
                bar: bar.clone(),
                observed_at_ns: row.observed_at_ns,
                tr_id: trade_tr(&row.tr_id, market)?,
            });
            last_receipt = Some(row.observed_at_ns);
        }
        if saved.pending.first().map(|p| p.observed_at_ns) != saved.pending_since_ns {
            return Err(invalid("oldest pending bar disagrees with batching clock"));
        }
        restored.dedup = dedup;
        restored.sequence = sequence;
        restored.pending_since_ns = saved.pending_since_ns;
        restored.last_now_ns = clock;
        restored.last_evict_second = saved.last_evict_second;
        restored.counters = saved.counters;
        Ok(restored)
    }
}
