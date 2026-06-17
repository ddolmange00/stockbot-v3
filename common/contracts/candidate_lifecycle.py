"""Shared candidate lifecycle state contract for dashboard and measurement.

This is display/measurement only. It must not decide whether an order is submitted.
"""
from __future__ import annotations

from enum import StrEnum

from common.contracts.entry_decision_schema import EntryAction


class CandidateState(StrEnum):
    INVALIDATED = "INVALIDATED"
    BLOCKED = "BLOCKED"
    ENTRY_ELIGIBLE = "ENTRY_ELIGIBLE"
    ARMED = "ARMED"
    WATCHING = "WATCHING"


def candidate_state_from_observe_eval(
    *,
    invalidated: bool,
    gate_allowed: bool,
    would_trigger: bool,
    activated: bool,
) -> CandidateState:
    """Map one observe dry-run row into the shared lifecycle state."""
    if invalidated:
        return CandidateState.INVALIDATED
    if not gate_allowed:
        return CandidateState.BLOCKED
    if would_trigger:
        return CandidateState.ENTRY_ELIGIBLE
    if activated:
        return CandidateState.ARMED
    return CandidateState.WATCHING


def candidate_state_from_entry_action(decision: str | EntryAction) -> CandidateState:
    """Map an already-produced entry decision action into the shared lifecycle state."""
    action = decision.value if isinstance(decision, EntryAction) else str(decision)
    if action == EntryAction.BLOCK.value:
        return CandidateState.BLOCKED
    if action in {
        EntryAction.ENTER_NOW.value,
        EntryAction.ENTER_SMALL.value,
        EntryAction.ENTER_LIMIT_PULLBACK.value,
    }:
        return CandidateState.ENTRY_ELIGIBLE
    if action in {EntryAction.WATCH_TRIGGER.value, EntryAction.QUEUE_PULLBACK.value}:
        return CandidateState.ARMED
    return CandidateState.WATCHING


def is_entry_eligible_state(state: CandidateState | str | None) -> bool:
    return state == CandidateState.ENTRY_ELIGIBLE or state == CandidateState.ENTRY_ELIGIBLE.value
