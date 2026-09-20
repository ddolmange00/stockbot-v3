//! Discovery axis — "what am I looking at" (`STRATEGY.md` §3-5).
//!
//! Deliberately separate from [`crate::family::Family`] ("what is price doing now").
//! `QUALITY` is an axis and is never a Family value.

code_enum! {
    /// The three discovery axes a strategy package may declare.
    pub enum DiscoveryAxis {
        /// Chart structure driven discovery.
        Structural => "STRUCTURAL",
        /// Business quality driven discovery (HIDDEN_GEM / ACCUMULATE).
        Quality => "QUALITY",
        /// Anomaly Radar. Has no entry authority on its own.
        Anomaly => "ANOMALY",
    }
}
