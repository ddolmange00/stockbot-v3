//! The canonical opaque instrument id.
//!
//! `KR-000000123` / `US-000000123` — a namespace and a zero-padded sequence,
//! and **nothing else**. The two-letter prefix is an immutable namespace, not a
//! routing fact: KRX and NXT listings of one security share one id, a ticker
//! rename does not move it, and a reused ticker gets a different one
//! (GPT-PROPOSAL-0003 §1). Anything that can change during the life of a
//! security — venue, ticker, issuer code — is a mapping *around* the id and
//! lives in the event ledger.
//!
//! [`CanonicalId`] is the only type in the workspace that enforces the shape.
//! `stock_domain::instrument::InstrumentId` still accepts any non-blank string,
//! because the raw-symbol generation of the lake is still readable and tightening
//! it is a separate, explicit migration. The conversion is therefore one-way:
//! [`CanonicalId::to_instrument_id`] always succeeds, and coming back needs
//! [`CanonicalId::parse`], which can refuse.

use core::cmp::Ordering;

use stock_domain::instrument::InstrumentId;
use stock_domain::market::MarketId;

use crate::error::SymbolError;

/// Digits after the namespace separator.
pub const SEQUENCE_DIGITS: usize = 9;

/// Largest sequence [`SEQUENCE_DIGITS`] can hold.
pub const MAX_SEQUENCE: u32 = 999_999_999;

/// Human rendering of the accepted shape, repeated in every refusal.
pub const CANONICAL_SHAPE: &str = "^(KR|US)-[0-9]{9}$";

/// A permanent, opaque instrument id.
///
/// **There is exactly one public way to obtain a new id**:
/// [`SymbolMaster::mint`](crate::master::SymbolMaster::mint). The numeric
/// constructor below is `pub(crate)` precisely so that it is not a second one —
/// a caller who can turn a bare `u32` into a `CanonicalId` can hand the same
/// permanent id to two securities without the ledger ever hearing about it,
/// which is the failure GPT-PROPOSAL-0003 §1 names ("Otherwise two processes
/// can assign different permanent ids to the same security"). Outside this
/// crate the only entry point is [`CanonicalId::parse`], which *restores* an id
/// that was already issued and cannot invent one.
///
/// The fields are private and serde routes through `TryFrom<String>`, so a raw
/// ticker cannot enter as a canonical id from a JSON payload or a struct
/// literal either.
///
/// The domain [`InstrumentId`] is built **once**, at construction, so handing
/// the id to a downstream store is an infallible clone rather than a conversion
/// that could fail in the middle of a hot path.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct CanonicalId {
    instrument: InstrumentId,
    market: MarketId,
    sequence: u32,
}

impl CanonicalId {
    /// Builds the id for `market` and `sequence`.
    ///
    /// `pub(crate)`: the *choice* of a number belongs to the master's per-market
    /// counter. Two callers choosing their own numbers is how one security ends
    /// up with two permanent ids, and a `pub` constructor taking a raw `u32` is
    /// exactly that capability. Inside the crate it has two users —
    /// [`SymbolMaster::mint`](crate::master::SymbolMaster::mint), which owns the
    /// counter, and [`CanonicalId::parse`], which restores an id that already
    /// exists.
    pub(crate) fn mint(market: MarketId, sequence: u32) -> Result<CanonicalId, SymbolError> {
        if sequence > MAX_SEQUENCE {
            return Err(SymbolError::SequenceExhausted {
                market: market.code(),
                max: MAX_SEQUENCE,
            });
        }
        let text = format!("{}-{sequence:0SEQUENCE_DIGITS$}", market.code());
        Ok(CanonicalId {
            instrument: InstrumentId::new(text)?,
            market,
            sequence,
        })
    }

    /// Parses an existing canonical id, refusing anything else.
    pub fn parse(value: impl Into<String>) -> Result<CanonicalId, SymbolError> {
        let text = value.into();
        let invalid = || SymbolError::InvalidCanonicalId {
            value: text.clone(),
            expected: CANONICAL_SHAPE,
        };
        // `KR` + `-` + nine digits = twelve ASCII bytes, so the split below is
        // on a character boundary.
        if text.len() != 3 + SEQUENCE_DIGITS || !text.is_ascii() {
            return Err(invalid());
        }
        let (prefix, rest) = text.split_at(2);
        let Some(digits) = rest.strip_prefix('-') else {
            return Err(invalid());
        };
        if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        let market = MarketId::from_code(prefix).map_err(|_| invalid())?;
        let sequence: u32 = digits.parse().map_err(|_| invalid())?;
        CanonicalId::mint(market, sequence)
    }

    /// The id as written.
    pub fn as_str(&self) -> &str {
        self.instrument.as_str()
    }

    /// Namespace the id was minted in. **Not** a venue and not a routing hint.
    pub const fn market(&self) -> MarketId {
        self.market
    }

    /// Sequence inside the namespace.
    pub const fn sequence(&self) -> u32 {
        self.sequence
    }

    /// The domain id every downstream store keys on.
    pub fn to_instrument_id(&self) -> InstrumentId {
        self.instrument.clone()
    }

    /// The domain id, consuming `self`.
    pub fn into_instrument_id(self) -> InstrumentId {
        self.instrument
    }
}

impl TryFrom<String> for CanonicalId {
    type Error = SymbolError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        CanonicalId::parse(value)
    }
}

impl From<CanonicalId> for String {
    fn from(value: CanonicalId) -> String {
        value.instrument.as_str().to_string()
    }
}

impl core::fmt::Display for CanonicalId {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Ordering is lexicographic on the id text, which is also numeric inside a
/// namespace because the sequence is zero padded. Report and index order is
/// therefore stable across processes.
impl Ord for CanonicalId {
    fn cmp(&self, other: &CanonicalId) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for CanonicalId {
    fn partial_cmp(&self, other: &CanonicalId) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
