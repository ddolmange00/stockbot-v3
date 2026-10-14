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

/// Rank of a canonical state, worst last.
///
/// | rank | state |
/// |---|---|
/// | 0 | `HEALTHY` |
/// | 1 | `DEGRADED` |
/// | 2 | `STALE` |
/// | 3 | `MISSING`, `UNSUPPORTED` (same rank, never overwrite each other) |
/// | 4 | `CONFLICTED` |
///
/// The vocabulary's own order: the provider health machine
/// (`stock_provider::orchestrator::health`, which re-exports it) and the feature layer's lanes
/// both fold qualities with it.
pub const fn severity(state: Quality) -> u8 {
    match state {
        Quality::Healthy => 0,
        Quality::Degraded => 1,
        Quality::Stale => 2,
        Quality::Missing | Quality::Unsupported => 3,
        Quality::Conflicted => 4,
    }
}

/// The worse of two states. Equal ranks keep `current`, so `MISSING` is not
/// silently relabelled `UNSUPPORTED` (or the other way round) by a later fault.
pub fn worse_of(current: Quality, candidate: Quality) -> Quality {
    if severity(candidate) > severity(current) {
        candidate
    } else {
        current
    }
}
