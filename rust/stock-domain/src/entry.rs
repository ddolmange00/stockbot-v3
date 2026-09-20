//! Entry FSM — owned by the runtime, never by a strategy weapon
//! (`STRATEGY.md` §3-5 "common Entry FSM is Runtime owned").

use crate::error::DomainError;

code_enum! {
    /// Entry lifecycle for one candidate.
    pub enum EntryState {
        /// Watching; the arm condition is not met.
        Watch => "WATCH",
        /// Arm condition met, waiting for the trigger.
        Armed => "ARMED",
        /// Trigger touched; risk check next.
        Triggered => "TRIGGERED",
        /// An order intent is outstanding.
        OrderPending => "ORDER_PENDING",
        /// A position is open under this entry.
        Active => "ACTIVE",
    }
}

impl EntryState {
    /// `WATCH -> ARMED -> TRIGGERED -> ORDER_PENDING -> ACTIVE`, one step at a
    /// time. The only backward edge is a full reset to `WATCH` (invalidation),
    /// so a partially satisfied setup can never decay into a looser state that
    /// still looks progressed.
    pub const fn can_transition(self, to: EntryState) -> bool {
        matches!(
            (self, to),
            (EntryState::Watch, EntryState::Armed)
                | (EntryState::Armed, EntryState::Triggered)
                | (EntryState::Triggered, EntryState::OrderPending)
                | (EntryState::OrderPending, EntryState::Active)
                | (EntryState::Armed, EntryState::Watch)
                | (EntryState::Triggered, EntryState::Watch)
                | (EntryState::OrderPending, EntryState::Watch)
                | (EntryState::Active, EntryState::Watch)
        )
    }

    /// Rejects an illegal transition instead of silently ignoring it.
    pub fn transition(self, to: EntryState) -> Result<EntryState, DomainError> {
        if self.can_transition(to) {
            Ok(to)
        } else {
            Err(DomainError::InvalidTransition)
        }
    }
}
