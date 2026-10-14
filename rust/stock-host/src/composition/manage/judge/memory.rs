//! The machines' states and memory as the lot keeps them — the one place the judgment layer reads
//! and writes the lot's sidecar (design §12-1 C, preservation map §L). While the S6 slices land
//! the sidecar is still the `ManageMemory` document; when the last slice lands these accessors
//! read and write `JudgeMemory` (`stock_judge::migrate`) instead, and nothing else changes.

use stock_judge::machines::{ExitState, ExtendedState, LadderRearmState};

use super::super::{Cause, ManagedLot, RearmOff};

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

/// The re-arm latch's state (map §L: `ladder.rearm_off`); a lot without a ladder plan has none.
pub(super) fn rearm_state(lot: &ManagedLot) -> Option<LadderRearmState> {
    lot.memory
        .ladder
        .as_ref()
        .map(|ladder| match ladder.rearm_off {
            None => LadderRearmState::On,
            Some(RearmOff::Kill) => LadderRearmState::OffKill,
            Some(RearmOff::ScenarioClosed) => LadderRearmState::OffScenarioClosed,
        })
}

/// Moves the re-arm latch to `state` (a lot without a ladder plan has none to move).
pub(super) fn set_rearm_state(lot: &mut ManagedLot, state: LadderRearmState) {
    if let Some(ladder) = lot.memory.ladder.as_mut() {
        ladder.rearm_off = match state {
            LadderRearmState::On => None,
            LadderRearmState::OffKill => Some(RearmOff::Kill),
            LadderRearmState::OffScenarioClosed => Some(RearmOff::ScenarioClosed),
        };
    }
}
