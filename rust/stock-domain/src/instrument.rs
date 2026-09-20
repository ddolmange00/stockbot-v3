//! Instrument identity.
//!
//! [`InstrumentId`] is the permanent canonical id shared by every store
//! (`ARCHITECTURE.md` §6 "all stores share a canonical entity_id").
//! [`VenueSymbol`] is the *time-boxed* ticker at one venue — tickers get reused,
//! so a symbol without a validity window cannot identify a company.
//!
//! Both types keep their fields private and route serde through their
//! constructors, so a blank id or a backwards validity window cannot enter from
//! a struct literal or a JSON payload.

use crate::error::DomainError;
use crate::market::MarketId;

/// Permanent instrument identity. Never reused, never a display ticker.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String")]
pub struct InstrumentId(String);

impl InstrumentId {
    /// Rejects empty/blank ids.
    pub fn new(id: impl Into<String>) -> Result<InstrumentId, DomainError> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(DomainError::InvalidInstrumentId);
        }
        Ok(InstrumentId(id))
    }

    /// The validated id.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl TryFrom<String> for InstrumentId {
    type Error = DomainError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        InstrumentId::new(value)
    }
}

impl core::fmt::Display for InstrumentId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A venue ticker valid over `[valid_from_ns, valid_to_ns)`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "VenueSymbolWire")]
pub struct VenueSymbol {
    market: MarketId,
    symbol: String,
    valid_from_ns: i64,
    valid_to_ns: Option<i64>,
}

/// Untrusted on-the-wire shape of [`VenueSymbol`]; only reachable through `TryFrom`.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct VenueSymbolWire {
    market: MarketId,
    symbol: String,
    valid_from_ns: i64,
    valid_to_ns: Option<i64>,
}

impl TryFrom<VenueSymbolWire> for VenueSymbol {
    type Error = DomainError;

    fn try_from(wire: VenueSymbolWire) -> Result<Self, Self::Error> {
        VenueSymbol::new(
            wire.market,
            wire.symbol,
            wire.valid_from_ns,
            wire.valid_to_ns,
        )
    }
}

impl VenueSymbol {
    /// Rejects blank symbols and windows that run backwards.
    pub fn new(
        market: MarketId,
        symbol: impl Into<String>,
        valid_from_ns: i64,
        valid_to_ns: Option<i64>,
    ) -> Result<VenueSymbol, DomainError> {
        let symbol = symbol.into();
        if symbol.trim().is_empty() {
            return Err(DomainError::InvalidInstrumentId);
        }
        if let Some(to) = valid_to_ns
            && to < valid_from_ns
        {
            return Err(DomainError::InvalidInstrumentId);
        }
        Ok(VenueSymbol {
            market,
            symbol,
            valid_from_ns,
            valid_to_ns,
        })
    }

    /// Market the ticker belongs to.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Ticker as the venue prints it.
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Inclusive start of validity (ns since unix epoch).
    pub const fn valid_from_ns(&self) -> i64 {
        self.valid_from_ns
    }

    /// Exclusive end of validity; `None` means still current.
    pub const fn valid_to_ns(&self) -> Option<i64> {
        self.valid_to_ns
    }

    /// Whether this ticker mapping was in force at `at_ns`.
    pub fn is_valid_at(&self, at_ns: i64) -> bool {
        at_ns >= self.valid_from_ns && self.valid_to_ns.is_none_or(|to| at_ns < to)
    }
}
