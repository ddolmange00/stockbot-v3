//! Per-capability data role declarations used by a strategy Capability Manifest
//! (`STRATEGY.md` §3-5 data contract, §9 provider registry).

code_enum! {
    /// How much authority a data capability has in a decision.
    pub enum DataAuthority {
        /// Decision cannot be made without it.
        Required => "REQUIRED",
        /// Confirms, never originates.
        Confirmatory => "CONFIRMATORY",
        /// Feeds risk checks only.
        RiskOnly => "RISK_ONLY",
        /// Explanation / display only, zero decision authority.
        ContextOnly => "CONTEXT_ONLY",
        /// Declared but disabled.
        Off => "OFF",
    }
}

code_enum! {
    /// What causes the capability to be refreshed.
    pub enum DataTrigger {
        /// Fixed session checkpoints.
        Scheduled => "SCHEDULED",
        /// Woken by an event that its dependants care about.
        Event => "EVENT",
    }
}
