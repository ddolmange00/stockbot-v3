//! What kind of security an id is.
//!
//! The ledger used to hold ordinary shares only, because the universe files it
//! was bootstrapped from were stock-only (`ST` rows of the KIS master, the
//! common-stock filter of the NASDAQ symbol directory). Exchange-traded products
//! need ids too — an N-PORT holding edge starts at a fund, a sector-flow layer
//! starts at a sector ETF — and once they share the ledger, *"this id resolves"*
//! no longer means *"this is a company share"*. A stock scan that enumerated the
//! master would then rank SPY beside AAPL.
//!
//! So the kind is stated, as its own time-boxed record beside the listings
//! (`record_kind = CLASS`, `namespace = INSTRUMENT_CLASS`, `alias` = the class
//! code): a statement with a source, a revision and a window like every other
//! fact the ledger holds, and one an older reader refuses loudly instead of
//! reading as a ticker. An id with no class record is **unstated**, never
//! "probably a stock".
//!
//! The vocabulary carries what the sources actually say and nothing finer:
//! the NASDAQ directory flags exchange-traded products with one `ETF` column
//! that does not split funds from notes, so a US product is [`InstrumentClass::Etp`]
//! rather than a guessed ETF or ETN.

symbol_enum! {
    /// The kind of security an instrument is.
    pub enum InstrumentClass {
        /// A share of an operating issuer: KIS master group `ST`, or a NASDAQ
        /// directory row with `ETF = N` that the common-stock filter kept
        /// (ADRs and class shares included). The only class a stock scan ranks.
        Stock => "STOCK",
        /// An exchange-traded fund (KIS master group `EF`).
        Etf => "ETF",
        /// An exchange-traded note (KIS master group `EN`).
        Etn => "ETN",
        /// An exchange-traded product whose source does not split fund from
        /// note (NASDAQ directory `ETF = Y`).
        Etp => "ETP",
    }
}

impl InstrumentClass {
    /// Whether a stock scan may treat the instrument as a company share.
    ///
    /// A product wrapper is not one, and neither is an id whose class is
    /// unknown — callers ask this of a *stated* class only.
    pub const fn is_stock(self) -> bool {
        matches!(self, InstrumentClass::Stock)
    }
}

/// Namespace of every class record: the second component of its resolver key.
pub const CLASS_NAMESPACE: &str = "INSTRUMENT_CLASS";
