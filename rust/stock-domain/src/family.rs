//! 8 Core Family + `UNRESOLVED` (`STRATEGY.md` §3-5).
//!
//! `UNRESOLVED` is not a ninth family: it is the explicit "this market is
//! transitional / mixed / structurally insufficient" state that keeps ambiguous
//! tape out of the eight. Entry on `UNRESOLVED` is forbidden unless a weapon
//! declares it in `eligible_families`.

code_enum! {
    /// Primary price-behaviour family for one symbol x structural scope x horizon.
    pub enum Family {
        /// Continuation inside territory already owned.
        F01TrendContinuation => "F01_TREND_CONTINUATION",
        /// Continuation after taking a new boundary.
        F02BreakoutContinuation => "F02_BREAKOUT_CONTINUATION",
        /// A new boundary was attempted and lost.
        F03BreakoutFailure => "F03_BREAKOUT_FAILURE",
        /// Pullback inside an intact structure.
        F04PullbackContinuation => "F04_PULLBACK_CONTINUATION",
        /// Territory that was owned is now lost.
        F05StructuralBreakdown => "F05_STRUCTURAL_BREAKDOWN",
        /// The direction itself turns.
        F06Reversal => "F06_REVERSAL",
        /// Bounded two-sided state.
        F07RangeState => "F07_RANGE_STATE",
        /// Lost territory is recovered.
        F08ReclaimRecovery => "F08_RECLAIM_RECOVERY",
        /// Transitional / mixed / insufficient structure / unresolved shock.
        Unresolved => "UNRESOLVED",
    }
}
