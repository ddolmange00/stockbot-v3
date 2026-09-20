//! Reconciliation state between expected state and broker-observed state
//! (`STRATEGY.md` §14 Reconciliation FSM).
//!
//! Re-firing an order from a diverged-unknown state is forbidden; the execution
//! FSM enforces that side of the rule in [`crate::execution::OrderState`].

code_enum! {
    /// Agreement between our ledger and the broker.
    pub enum ReconcileState {
        /// Expected and observed agree.
        Matched => "MATCHED",
        /// Observed trails expected but no contradiction yet.
        Lagging => "LAGGING",
        /// They differ and the cause is identified.
        DivergedKnown => "DIVERGED_KNOWN",
        /// They differ and the cause is unknown. No new risk.
        DivergedUnknown => "DIVERGED_UNKNOWN",
        /// Actively re-deriving truth from the broker.
        Recovering => "RECOVERING",
        /// Automation gave up; a human must act.
        ManualInterventionRequired => "MANUAL_INTERVENTION_REQUIRED",
    }
}
