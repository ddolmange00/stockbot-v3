//! The machines' states and memory as the lot keeps them — the one place the judgment layer reads
//! and writes the lot's sidecar (design §12-1 C, preservation map §L). While the S6 slices land
//! the sidecar is still the `ManageMemory` document; when the last slice lands these accessors
//! read and write `JudgeMemory` (`stock_judge::migrate`) instead, and nothing else changes.

use stock_judge::Machine;
use stock_judge::machines::{
    ExitState, ExtendedState, LadderRearmState, ScenarioState, Tp1, Tp1State, ZoneAddState,
    ZoneResistState, ZoneSupportState,
};
use stock_strategy::playbook::pm::ZONE_ADD_RETEST_CODE;

use super::super::{Cause, ManageError, ManagedLot, RearmOff};

/// The exit machine's state (map §L: `x_exit`, `ladder.exit_wanted`).
pub(super) fn exit_state(lot: &ManagedLot) -> ExitState {
    match lot.memory.x_exit {
        Some(Cause::ExitByAvgStopLoss) => ExitState::XBrokenLoss,
        Some(Cause::ExitByAvgTakeProfit) => ExitState::XBrokenProfit,
        // FLOW-1018 §1-7 '프로필': a strong band's rejection decided the whole lot's take-profit.
        Some(Cause::BandRejectTakeProfit) => ExitState::BandRejected,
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
        ExitState::BandRejected => Some(Cause::BandRejectTakeProfit),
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

/// The zone machine's resistance side (map §L: `zone.watch`, `zone.touched`): Idle while no band
/// is watched.
pub(super) fn zone_resist_state(lot: &ManagedLot) -> ZoneResistState {
    match lot
        .memory
        .zone
        .as_ref()
        .and_then(|zone| zone.watch.as_ref().map(|_| zone.touched))
    {
        None => ZoneResistState::Idle,
        Some(false) => ZoneResistState::Watching,
        Some(true) => ZoneResistState::Touched,
    }
}

/// The zone machine's support side (`zone.broken`, `zone.retested`).
pub(super) fn zone_support_state(lot: &ManagedLot) -> ZoneSupportState {
    match lot.memory.zone.as_ref() {
        Some(zone) if zone.broken.is_some() => {
            if zone.retested {
                ZoneSupportState::Retested
            } else {
                ZoneSupportState::Broken
            }
        }
        _ => ZoneSupportState::None,
    }
}

/// The add a zone event asks for (`zone.pending_add`).
pub(super) fn zone_add_state(lot: &ManagedLot) -> ZoneAddState {
    match lot
        .memory
        .zone
        .as_ref()
        .and_then(|zone| zone.pending_add.as_deref())
    {
        None => ZoneAddState::None,
        Some(ZONE_ADD_RETEST_CODE) => ZoneAddState::PendingRetest,
        Some(_) => ZoneAddState::PendingBreakout,
    }
}

/// FLOW-1018 §1-7: the TP1 machine's state — `Unset` until the lot's TP lines are drawn
/// (`TpMemory::state` after).
pub(super) fn tp1_state(lot: &ManagedLot) -> Result<Tp1State, ManageError> {
    let Some(tp) = lot.memory.tp.as_ref() else {
        return Ok(Tp1State::Unset);
    };
    Tp1::states()
        .iter()
        .find(|(name, _)| *name == tp.state)
        .map(|(_, state)| *state)
        .ok_or(ManageError::Internal("the TP memory names no pm.tp1 state"))
}

/// Writes the TP1 machine's state to a lot whose TP lines are drawn.
pub(super) fn set_tp1_state(lot: &mut ManagedLot, state: Tp1State) {
    if let (Some(tp), Some((name, _))) = (
        lot.memory.tp.as_mut(),
        Tp1::states().iter().find(|(_, each)| *each == state),
    ) {
        (*name).clone_into(&mut tp.state);
    }
}

/// A held lot's scenario (design appendix E): revised to the band a zone breakout broke
/// (`zone.broken`), else as composed — a held lot's scenario is never closed under it.
pub(super) fn scenario_state(lot: &ManagedLot) -> ScenarioState {
    if lot
        .memory
        .zone
        .as_ref()
        .is_some_and(|zone| zone.broken.is_some())
    {
        ScenarioState::Support
    } else {
        ScenarioState::Own
    }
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
