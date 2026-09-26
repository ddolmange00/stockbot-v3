//! Market identity. KR and US share one engine and differ only by adapter
//! (`ARCHITECTURE.md` §4, `STRATEGY.md` §3-5 "KR/US strategy code duplication is banned").

code_enum! {
    /// Which market an instrument trades on.
    pub enum MarketId {
        /// Korea (KRX / NXT).
        Kr => "KR",
        /// United States.
        Us => "US",
    }
}

impl MarketId {
    /// The one price scale every price-bearing lane of this market is read
    /// at — bars (`open` `high` `low` `close`, and `turnover`, which the lake
    /// keeps at the price scale) and book prices — and the scale the market's
    /// account money is kept at.
    ///
    /// The lake stores each row at the smallest scale that is exact for it
    /// (`python/stockbot_io/normalize/bars.py` `price_scale_of`,
    /// `stock-migrate` `MAX_PRICE_SCALE`), so one US instrument's rows arrive
    /// at scale 2 and another's at 4; a reader brings every row up to this
    /// scale with `Fixed::normalize_to` and never rounds one down
    /// (`stock-host` `composition/source.rs`, "One price scale per market",
    /// owns the read rule). KR = 0 (KRX quotes whole won); US = 4 (KIS
    /// overseas prices go to four decimals for sub-dollar names).
    pub const fn price_scale(self) -> u8 {
        match self {
            MarketId::Kr => 0,
            MarketId::Us => 4,
        }
    }
}
