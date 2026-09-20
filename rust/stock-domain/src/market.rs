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
