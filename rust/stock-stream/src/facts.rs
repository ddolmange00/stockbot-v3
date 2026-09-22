//! Normalized facts crossing the stream/common-truth boundary.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_domain::{market::MarketId, numeric::Fixed, quality::Quality};
use stock_provider::orchestrator::registry::ProviderId;

/// A source revision, before common truth selects a serving provider.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NormalizedFact {
    /// Registered source, never chosen by the consumer.
    pub provider: ProviderId,
    /// ProviderRegistry capability route.
    pub route: String,
    /// Permanent instrument identity supplied by the stream adapter.
    pub instrument: String,
    /// Exchange calendar to apply.
    pub market: MarketId,
    /// Event timestamp (bar facts use interval end).
    pub occurred_at_ns: i64,
    /// First availability; a replay must not move this earlier.
    pub available_at_ns: i64,
    /// Monotone correction revision within an event timestamp.
    pub revision: u32,
    /// Datum quality, distinct from transport health.
    pub quality: Quality,
    /// Normalized named fixed-point fields. No provider-specific response body.
    pub values: BTreeMap<String, Fixed>,
}

impl NormalizedFact {
    /// Validate even typed/injected inputs before admitting them to truth.
    pub fn validate(&self, now_ns: i64) -> Result<(), String> {
        if self.route.trim().is_empty()
            || self.instrument.trim().is_empty()
            || self.route.len() > 256
            || self.instrument.len() > 256
            || self.occurred_at_ns < 0
            || self.available_at_ns < self.occurred_at_ns
            || self.available_at_ns > now_ns
            || self.values.is_empty()
            || self.values.len() > 128
            || self
                .values
                .keys()
                .any(|key| key.trim().is_empty() || key.len() > 128)
        {
            return Err("invalid normalized fact or PIT clocks".into());
        }
        Ok(())
    }

    /// Consume exactly the bar rows produced by `Pipeline::take_ready`.
    /// No second parser, resampler or dashboard data path exists here.
    pub fn from_bar(
        row: &crate::pipeline::BarRow,
        provider: ProviderId,
        route: String,
    ) -> Result<Self, String> {
        let fixed = |raw| Fixed::new(raw, row.price_scale).map_err(|e| e.to_string());
        let mut values = BTreeMap::from([
            ("open".into(), fixed(row.open)?),
            ("high".into(), fixed(row.high)?),
            ("low".into(), fixed(row.low)?),
            ("close".into(), fixed(row.close)?),
            (
                "volume".into(),
                Fixed::new(row.volume, 0).map_err(|e| e.to_string())?,
            ),
        ]);
        if let Some(turnover) = row.turnover {
            values.insert("turnover".into(), fixed(turnover)?);
        }
        let fact = Self {
            provider,
            route,
            instrument: row.instrument_id.clone(),
            market: MarketId::from_code(&row.market).map_err(|e| e.to_string())?,
            occurred_at_ns: row
                .ts_ns
                .checked_add(1_000_000_000)
                .ok_or("bar end overflow")?,
            available_at_ns: row.pit_available_at_ns,
            revision: row.revision,
            quality: Quality::from_code(&row.quality).map_err(|e| e.to_string())?,
            values,
        };
        fact.validate(row.pit_available_at_ns)?;
        Ok(fact)
    }
}
