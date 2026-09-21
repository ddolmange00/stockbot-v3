//! Venue and issuer-registry vocabularies.
//!
//! `MarketId` answers "which engine and which calendar"; it cannot answer "KRX
//! or NXT", and those are two tapes for the same security
//! (GPT-PROPOSAL-0003 §1 *"Current `VenueSymbol` stores `MarketId::Kr`, which is
//! not enough to distinguish KRX from NXT"*). [`Venue`] is that missing
//! dimension. It is a property of a **listing record**, never of the instrument
//! id.
//!
//! [`IssuerScheme`] is the same idea for issuer identity: a DART `corp_code`
//! names a company, not a tradable security, so it is an alias namespace beside
//! the venues rather than a component of the id.

use stock_domain::market::MarketId;

use crate::error::SymbolError;

symbol_enum! {
    /// A trading venue. Declaration order is KR first, then US.
    pub enum Venue {
        /// Korea Exchange.
        Krx => "KRX",
        /// Nextrade — the second KR venue; same securities, its own tape.
        Nxt => "NXT",
        /// NASDAQ.
        Nas => "NAS",
        /// New York Stock Exchange.
        Nys => "NYS",
        /// NYSE American (formerly AMEX).
        Ams => "AMS",
        /// NYSE Arca.
        Arca => "ARCA",
        /// Cboe BZX.
        Bats => "BATS",
    }
}

impl Venue {
    /// Market the venue belongs to. A listing's venue and its instrument's
    /// namespace must agree, and [`crate::event::ListingEvent`] enforces it.
    pub const fn market(self) -> MarketId {
        match self {
            Venue::Krx | Venue::Nxt => MarketId::Kr,
            Venue::Nas | Venue::Nys | Venue::Ams | Venue::Arca | Venue::Bats => MarketId::Us,
        }
    }

    /// Parses a venue as a universe or provider file spells it.
    ///
    /// The long names are what `data/state/us_universe_master.json`
    /// (`NASDAQ`/`NYSE`/`AMEX`/`ARCA`/`BATS`) and the KR board columns
    /// (`KOSPI`/`KOSDAQ`, both Korea Exchange boards) actually carry. An
    /// unrecognised name is refused, never mapped to a default venue: the wrong
    /// venue letter points at another listing.
    pub fn from_universe_code(raw: &str) -> Result<Venue, SymbolError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "KRX" | "KOSPI" | "KOSDAQ" | "KONEX" => Ok(Venue::Krx),
            "NXT" | "NEXTRADE" => Ok(Venue::Nxt),
            "NAS" | "NASDAQ" => Ok(Venue::Nas),
            "NYS" | "NYSE" => Ok(Venue::Nys),
            "AMS" | "AMEX" | "NYSE AMERICAN" => Ok(Venue::Ams),
            "ARCA" | "NYSE ARCA" => Ok(Venue::Arca),
            "BATS" | "CBOE" | "CBOE BZX" => Ok(Venue::Bats),
            other => Err(SymbolError::field(
                "venue",
                format!("{other:?} is not a venue this master knows"),
            )),
        }
    }
}

symbol_enum! {
    /// Namespace of an issuer identifier.
    pub enum IssuerScheme {
        /// DART `corp_code` — a Korean filer, not a security.
        DartCorpCode => "DART_CORP_CODE",
        /// SEC CIK — a US filer, not a security.
        SecCik => "SEC_CIK",
    }
}
