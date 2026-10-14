//! The machines' states and memory as the lot keeps them — the one place the judgment layer reads
//! and writes the lot's sidecar (design §12-1 C, preservation map §L). While the S6 slices land
//! the sidecar is still the `ManageMemory` document; when the last slice lands these accessors
//! read and write `JudgeMemory` (`stock_judge::migrate`) instead, and nothing else changes.

use stock_judge::machines::{ExitState, ExtendedState};

use super::super::{Cause, ManagedLot};

/// The exit machine's state (map §L: `x_exit`, `ladder.exit_wanted`).
pub(super) fn exit_state(lot: &ManagedLot) -> ExitState {
    match lot.memory.x_exit {
        Some(Cause::ExitByAvgStopLoss) => ExitState::XBrokenLoss,
        Some(Cause::ExitByAvgTakeProfit) => ExitState::XBrokenProfit,
        _ if lot
            .memory
            .ladder
            .as_ref()
            .is_some_and(|ladder| ladder.exit_wanted) =>
        {
            ExitState::StarterExitWanted
        }
        _ => ExitState::Holding,
    }
}

/// Moves the exit machine to `state`.
pub(super) fn set_exit_state(lot: &mut ManagedLot, state: ExitState) {
    let wanted = state == ExitState::StarterExitWanted;
    lot.memory.x_exit = match state {
        ExitState::XBrokenLoss => Some(Cause::ExitByAvgStopLoss),
        ExitState::XBrokenProfit => Some(Cause::ExitByAvgTakeProfit),
        ExitState::Holding | ExitState::StarterExitWanted => None,
    };
    if let Some(ladder) = lot.memory.ladder.as_mut() {
        ladder.exit_wanted = wanted;
    }
}

/// The extended machine's state (D6: `ext_unorderable`).
pub(super) fn extended_state(lot: &ManagedLot) -> ExtendedState {
    if lot.memory.ext_unorderable {
        ExtendedState::BreachedUnorderable
    } else {
        ExtendedState::Quiet
    }
}

/// Moves the extended machine to `state`.
pub(super) fn set_extended_state(lot: &mut ManagedLot, state: ExtendedState) {
    lot.memory.ext_unorderable = state == ExtendedState::BreachedUnorderable;
}
