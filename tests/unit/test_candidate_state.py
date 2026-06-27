"""Tests for the derived runtime_candidate_state reducer (S-B1) + observe delegation invariance."""
from __future__ import annotations

import itertools
from types import SimpleNamespace

from engine.orchestration.runtime.candidate_state import (
    RuntimeCandidateState,
    derive_runtime_candidate_state,
)
from engine.orchestration.runtime.observe_loop import _observe_decision


def _derive(gate_allowed, would_trigger, invalidated, activated, expired=False):
    return derive_runtime_candidate_state(
        gate_allowed=gate_allowed,
        would_trigger=would_trigger,
        invalidated=invalidated,
        activated=activated,
        expired=expired,
    )


def test_expired_dominates_everything() -> None:
    # RETIRED is highest precedence — an expired candidate is retired no matter what else is true.
    assert _derive(True, True, False, True, expired=True) is RuntimeCandidateState.RETIRED
    assert _derive(False, False, True, False, expired=True) is RuntimeCandidateState.RETIRED


def test_blocked_when_gate_closed() -> None:
    # gate refusal beats would_trigger/activated (but not expiry).
    assert _derive(False, True, False, True) is RuntimeCandidateState.BLOCKED
    assert _derive(False, False, False, False) is RuntimeCandidateState.BLOCKED


def test_invalidated_only_when_would_trigger() -> None:
    # invalidated matters only once ready; an un-ready candidate is never INVALIDATED.
    assert _derive(True, True, True, True) is RuntimeCandidateState.INVALIDATED
    assert _derive(True, False, True, True) is RuntimeCandidateState.ARMED
    assert _derive(True, False, True, False) is RuntimeCandidateState.WATCHING


def test_entry_eligible() -> None:
    assert _derive(True, True, False, True) is RuntimeCandidateState.ENTRY_ELIGIBLE


def test_armed_vs_watching() -> None:
    assert _derive(True, False, False, True) is RuntimeCandidateState.ARMED      # activated, not firing
    assert _derive(True, False, False, False) is RuntimeCandidateState.WATCHING  # precursors unmet


def test_reducer_total_and_deterministic() -> None:
    # exhaustive: every boolean combo yields exactly one valid state (no crash, no None).
    for gate, wt, inv, act, exp in itertools.product([True, False], repeat=5):
        state = _derive(gate, wt, inv, act, expired=exp)
        assert isinstance(state, RuntimeCandidateState)


def _legacy_observe_decision(gate_allowed, would_trigger, invalidated, activated, trigger_intent):
    """The inline logic _observe_decision had BEFORE delegating to the reducer (the oracle)."""
    if not gate_allowed:
        return "BLOCKED"
    if would_trigger and invalidated:
        return "INVALIDATED"
    if would_trigger:
        return "READY_ENTER"
    if activated:
        return f"WATCH:{trigger_intent}"
    return "OBSERVING"


def test_observe_decision_is_byte_identical_after_delegation() -> None:
    """The S-B1 refactor (delegate to reducer) must NOT change any dashboard string — behavior-
    invariant. Assert _observe_decision == the pre-refactor oracle for every input combination.
    """
    for gate, wt, inv, act in itertools.product([True, False], repeat=4):
        for intent in ("IMMEDIATE", "PULLBACK_LIMIT", "WATCH_TRIGGER"):
            ev = SimpleNamespace(
                would_trigger=wt, invalidated=inv, activated=act, trigger_intent=intent
            )
            assert _observe_decision(ev, gate) == _legacy_observe_decision(
                gate, wt, inv, act, intent
            ), f"drift at gate={gate} wt={wt} inv={inv} act={act} intent={intent}"


def test_state_enum_membership_is_pinned() -> None:
    """Pin the state set so adding/removing a state forces a deliberate review of its consumers
    (Codex S-B1 follow-up). _observe_decision maps the 5 observe-reachable states; RETIRED's
    dashboard string is defined when S-B1b wires `expired` into the observe pass.
    """
    assert {s.value for s in RuntimeCandidateState} == {
        "RETIRED",
        "BLOCKED",
        "INVALIDATED",
        "ENTRY_ELIGIBLE",
        "ARMED",
        "WATCHING",
    }
