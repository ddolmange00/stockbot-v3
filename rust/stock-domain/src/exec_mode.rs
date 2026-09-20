//! Execution authority mode (`STRATEGY.md` §14).
//!
//! The mode is a runtime-profile property, not something a strategy may pick.

code_enum! {
    /// How far an execution path is allowed to go.
    pub enum ExecutionMode {
        /// Historical replay; no broker at all.
        Replay => "REPLAY",
        /// Live data, zero orders, counterfactual fills.
        Shadow => "SHADOW",
        /// Live data, real order path exercised but not submitted.
        LiveDryRun => "LIVE_DRY_RUN",
        /// Real orders under a restricted budget.
        LimitedLive => "LIMITED_LIVE",
        /// Full live trading.
        ProductionLive => "PRODUCTION_LIVE",
    }
}
