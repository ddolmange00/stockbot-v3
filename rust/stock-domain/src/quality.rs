//! Datum quality vocabulary — the six terms in `STRATEGY.md` §9.
//!
//! A missing datum stays `MISSING`; it is never rewritten as `0` or "healthy".

code_enum! {
    /// Quality of a single datum at decision time.
    pub enum Quality {
        /// Fresh and within contract.
        Healthy => "HEALTHY",
        /// Usable but below contract (partial coverage, fallback provider).
        Degraded => "DEGRADED",
        /// Older than the declared tolerance.
        Stale => "STALE",
        /// Not delivered at all.
        Missing => "MISSING",
        /// The provider cannot supply this field for this instrument.
        Unsupported => "UNSUPPORTED",
        /// Providers disagree; no single value may be asserted.
        Conflicted => "CONFLICTED",
    }
}
