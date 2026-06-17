"""Candidate lifecycle state contract shared by observe/dashboard/measurement."""
from __future__ import annotations

from common.contracts.candidate_lifecycle import (
    CandidateState,
    candidate_state_from_entry_action,
    candidate_state_from_observe_eval,
    is_entry_eligible_state,
)
from common.contracts.entry_decision_schema import EntryAction


def test_candidate_state_values_are_dashboard_strings():
    assert [s.value for s in CandidateState] == [
        "INVALIDATED",
        "BLOCKED",
        "ENTRY_ELIGIBLE",
        "ARMED",
        "WATCHING",
    ]


def test_entry_action_maps_to_lifecycle_state():
    assert candidate_state_from_entry_action(EntryAction.BLOCK.value) is CandidateState.BLOCKED
    assert candidate_state_from_entry_action(EntryAction.ENTER_NOW.value) is CandidateState.ENTRY_ELIGIBLE
    assert candidate_state_from_entry_action(EntryAction.ENTER_SMALL.value) is CandidateState.ENTRY_ELIGIBLE
    assert candidate_state_from_entry_action(EntryAction.ENTER_LIMIT_PULLBACK.value) is CandidateState.ENTRY_ELIGIBLE
    assert candidate_state_from_entry_action(EntryAction.WATCH_TRIGGER.value) is CandidateState.ARMED
    assert candidate_state_from_entry_action(EntryAction.QUEUE_PULLBACK.value) is CandidateState.ARMED
    assert candidate_state_from_entry_action(EntryAction.REJECT.value) is CandidateState.WATCHING


def test_observe_eval_maps_to_lifecycle_state():
    assert candidate_state_from_observe_eval(
        invalidated=True, gate_allowed=True, would_trigger=True, activated=True,
    ) is CandidateState.INVALIDATED
    assert candidate_state_from_observe_eval(
        invalidated=False, gate_allowed=False, would_trigger=True, activated=True,
    ) is CandidateState.BLOCKED
    assert candidate_state_from_observe_eval(
        invalidated=False, gate_allowed=True, would_trigger=True, activated=True,
    ) is CandidateState.ENTRY_ELIGIBLE
    assert candidate_state_from_observe_eval(
        invalidated=False, gate_allowed=True, would_trigger=False, activated=True,
    ) is CandidateState.ARMED
    assert candidate_state_from_observe_eval(
        invalidated=False, gate_allowed=True, would_trigger=False, activated=False,
    ) is CandidateState.WATCHING


def test_entry_eligible_predicate_accepts_enum_and_string():
    assert is_entry_eligible_state(CandidateState.ENTRY_ELIGIBLE)
    assert is_entry_eligible_state("ENTRY_ELIGIBLE")
    assert not is_entry_eligible_state(CandidateState.ARMED)
    assert not is_entry_eligible_state(None)
