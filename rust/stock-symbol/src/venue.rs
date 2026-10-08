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
//!
//! [`SecurityScheme`] names **one tradable security** across its tickers and
//! venues (a FIGI): unlike an issuer code it never covers two instruments at one
//! instant, and unlike a ticker it survives a rename. It is still an alias with
//! its own window, never the id — a security can trade before its FIGI is
//! known, and the id must not split when it is learned (`plan/DAT.md` DAT-30).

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
        /// Texas Stock Exchange (nasdaqtrader otherlisted code `F`; ET, SUN, SUNC, USAC and DDS
        /// moved their primary listing NYSE→TXSE at the 2026-10-05 open). KIS quotes it under
        /// `AMS` (read-only probe 2026-10-09); its order exchange code is unverified.
        Txse => "TXSE",
    }
}

impl Venue {
    /// Market the venue belongs to. A listing's venue and its instrument's
    /// namespace must agree, and [`crate::event::ListingEvent`] enforces it.
    pub const fn market(self) -> MarketId {
        match self {
            Venue::Krx | Venue::Nxt => MarketId::Kr,
            Venue::Nas | Venue::Nys | Venue::Ams | Venue::Arca | Venue::Bats | Venue::Txse => {
                MarketId::Us
            }
        }
    }

    /// Parses a venue as a universe or provider file spells it.
    ///
    /// The long names are what `data/state/us_universe_master.json`
    /// (`NASDAQ`/`NYSE`/`AMEX`/`ARCA`/`BATS`/`TXSE`) and the KR board columns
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
            "TXSE" | "TEXAS STOCK EXCHANGE" => Ok(Venue::Txse),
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

symbol_enum! {
    /// Namespace of a security identifier.
    pub enum SecurityScheme {
        /// OpenFIGI share-class FIGI — one class of one issuer, across venues
        /// and countries.
        FigiShareClass => "FIGI_SHARE_CLASS",
        /// OpenFIGI composite FIGI — one security in one country, across that
        /// country's venues.
        FigiComposite => "FIGI_COMPOSITE",
    }
}
