//! A saved book is reconstructed by the same normalizer value contract.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
/// An exact saved book, reconstructed only through the quote value contract.
pub struct QuoteCheckpoint {
    schema: String,
    captured_at_ns: i64,
    sla_ns: i64,
    instrument_id: InstrumentId,
    venue: String,
    bid: Option<LevelState>,
    ask: Option<LevelState>,
    depth: Vec<(Option<LevelState>, Option<LevelState>)>,
    occurred_at_ns: i64,
    available_at_ns: i64,
    ingested_at_ns: i64,
    source_seq: Option<u64>,
    revision: u32,
    quality: QuoteQualityKind,
    /// The stated totals; a checkpoint saved before they were kept has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    total_bid_size: Option<Fixed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    total_ask_size: Option<Fixed>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LevelState {
    price: Fixed,
    size: Fixed,
}

impl LevelState {
    fn of(level: Level) -> Self {
        Self {
            price: level.price(),
            size: level.size(),
        }
    }
    fn restore(self) -> Result<Level, ProviderError> {
        Level::new(self.price, self.size)
    }
}

impl QuoteCheckpoint {
    /// Receipt boundary of this saved book.
    pub const fn captured_at_ns(&self) -> i64 {
        self.captured_at_ns
    }
}

impl CanonicalQuote {
    /// Retains the actual book and its receipt clocks, including unusable books.
    pub fn checkpoint(
        &self,
        captured_at_ns: i64,
        sla_ns: i64,
    ) -> Result<QuoteCheckpoint, ProviderError> {
        let saved = QuoteCheckpoint {
            schema: "canonical_quote.v1".into(),
            captured_at_ns,
            sla_ns,
            instrument_id: self.instrument_id.clone(),
            venue: self.venue.as_str().into(),
            bid: self.bid.map(LevelState::of),
            ask: self.ask.map(LevelState::of),
            depth: self
                .depth
                .iter()
                .map(|(b, a)| (b.map(LevelState::of), a.map(LevelState::of)))
                .collect(),
            occurred_at_ns: self.pit.occurred_at_ns(),
            available_at_ns: self.pit.available_at_ns(),
            ingested_at_ns: self.pit.ingested_at_ns(),
            source_seq: self.source_seq,
            revision: self.revision,
            quality: self.quality.kind(),
            total_bid_size: self.total_bid_size,
            total_ask_size: self.total_ask_size,
        };
        Self::restore_checkpoint(&saved, sla_ns, captured_at_ns)?;
        Ok(saved)
    }

    /// Restoration is not a new quote receipt and cannot refresh a stale book.
    pub fn restore_checkpoint(
        saved: &QuoteCheckpoint,
        sla_ns: i64,
        now_ns: i64,
    ) -> Result<Self, ProviderError> {
        let invalid = |reason: &str| ProviderError::InvalidQuoteCheckpoint {
            reason: reason.into(),
        };
        if saved.schema != "canonical_quote.v1"
            || saved.captured_at_ns < 0
            || saved.captured_at_ns > now_ns
            || saved.sla_ns != sla_ns
        {
            return Err(invalid("schema, quote SLA or capture boundary differs"));
        }
        let pit = StreamPit::restore_saved(
            saved.occurred_at_ns,
            saved.available_at_ns,
            saved.ingested_at_ns,
            saved.captured_at_ns,
        )?;
        let quote = Self::new(
            saved.instrument_id.clone(),
            Venue::new(saved.venue.clone())?,
            saved.bid.map(LevelState::restore).transpose()?,
            saved.ask.map(LevelState::restore).transpose()?,
            saved
                .depth
                .iter()
                .map(|(b, a)| {
                    Ok((
                        b.map(LevelState::restore).transpose()?,
                        a.map(LevelState::restore).transpose()?,
                    ))
                })
                .collect::<Result<Vec<_>, ProviderError>>()?,
            pit,
            saved.source_seq,
            saved.revision,
            saved.captured_at_ns,
            sla_ns,
        )?
        .with_totals(saved.total_bid_size, saved.total_ask_size)?;
        if quote.quality.kind() != saved.quality {
            return Err(invalid(
                "book quality disagrees with original receipt and levels",
            ));
        }
        Ok(quote)
    }
}
