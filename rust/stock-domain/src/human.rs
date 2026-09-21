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

code_enum! {
    /// Immutable economic ownership. An action never transfers a position's book.
    pub enum EconomicBook {
        /// Simulated positions; never part of a live account.
        Shadow => "SHADOW",
        /// Observed manual Toss positions; never merged with live execution.
        ManualToss => "MANUAL_TOSS",
        /// Positions originated and capitalized by autonomous execution.
        AutoLive => "AUTO_LIVE",
        /// Positions originated and capitalized by a human.
        ManualLive => "MANUAL_LIVE",
    }
}

code_enum! {
    /// Who requested an action, independently of the position's economic owner.
    pub enum ActionActor {
        /// An autonomous action, including management of a manual-origin lot.
        Auto => "AUTO",
        /// A human action, including management of an auto-origin lot.
        Human => "HUMAN",
    }
}

code_enum! {
    /// Whether an auto-origin position's actual path contains human actions.
    pub enum InterventionStatus {
        /// No human action has changed this auto-origin lot.
        Autonomous => "AUTONOMOUS",
        /// At least one human action changed it; sticky through subsequent auto fills.
        HumanIntervened => "HUMAN_INTERVENED",
        /// Not an auto-origin lot, or legacy provenance is unstated.
        NotApplicable => "NOT_APPLICABLE",
    }
}

/// Attribution carried from intent to fill, not inferred from a strategy name.
/// The pin names the originating owner; `actor` names this particular action.
#[derive(Copy, Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionProvenance {
    /// Book the target lot belongs to, fixed by its opening allocation.
    pub book: EconomicBook,
    /// Requesting actor. The intent id identifies the individual action.
    pub actor: ActionActor,
}
