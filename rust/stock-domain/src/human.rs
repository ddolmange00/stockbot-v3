//! Human intake lifecycle (`ARCHITECTURE.md` §2, `STRATEGY.md` §14 Human
//! Decision Ledger).
//!
//! Durable-before-action: a command is persisted as `RECEIVED` before anything
//! acts on it, so a crash between "the owner clicked" and "the runtime applied"
//! is recoverable instead of ambiguous. These codes are the same strings the
//! `human_commands.state` CHECK constraint in `migrations/human.sql` accepts.

code_enum! {
    /// Lifecycle of one `HumanCommand`.
    pub enum HumanCommandState {
        /// Persisted, not yet handed to the runtime.
        Received => "RECEIVED",
        /// Handed over, outcome unknown.
        Dispatched => "DISPATCHED",
        /// Applied by the owning writer.
        Applied => "APPLIED",
        /// Refused; `reject_reason` says why.
        Rejected => "REJECTED",
    }
}
