"""Tests for the entry-block ∧ exit-allow gate.

The headline invariant: EXIT is NEVER blocked, under any condition.
"""
from __future__ import annotations

import pytest

from stockbot.risk.entry_freeze_gate import (
    GateAction,
    evaluate_gate,
    union_blocked_symbols,
)


def _entry(symbol="005930", *, kill=False, blocked=(), external=()):
    return evaluate_gate(action=GateAction.ENTRY, symbol=symbol,
                         kill_switch_active=kill, blocked_symbols=blocked,
                         external_symbols=external)


# -- entry gating ------------------------------------------------------------

def test_entry_allowed_when_clean():
    d = _entry()
    assert d.allowed
    assert d.reasons == ()


def test_entry_blocked_by_kill_switch():
    d = _entry(kill=True)
    assert not d.allowed
    assert "kill_switch_active" in d.reasons


def test_entry_blocked_by_blocked_symbol():
    d = _entry(symbol="005930", blocked={"005930"})
    assert not d.allowed
    assert "symbol_blocked" in d.reasons


def test_entry_blocked_by_external_symbol():
    d = _entry(symbol="005180", external={"005180"})
    assert not d.allowed
    assert "external_position" in d.reasons


def test_entry_reasons_accumulate():
    d = _entry(symbol="005180", kill=True, blocked={"005180"}, external={"005180"})
    assert not d.allowed
    assert set(d.reasons) == {"kill_switch_active", "symbol_blocked", "external_position"}


def test_entry_other_symbol_not_blocked():
    d = _entry(symbol="000660", blocked={"005930"}, external={"005180"})
    assert d.allowed


# -- exit invariant: NEVER blocked ------------------------------------------

@pytest.mark.parametrize("kill", [True, False])
def test_exit_always_allowed(kill):
    # Even with kill switch active AND the symbol blocked AND external, an EXIT
    # must be allowed — a gate that traps a position is more dangerous than none.
    d = evaluate_gate(
        action=GateAction.EXIT, symbol="005180",
        kill_switch_active=kill, blocked_symbols={"005180"}, external_symbols={"005180"},
    )
    assert d.allowed
    assert d.reasons == ()


# -- union helper ------------------------------------------------------------

def test_union_blocked_symbols():
    u = union_blocked_symbols({"A", "B"}, {"B", "C"}, frozenset({"D"}))
    assert u == frozenset({"A", "B", "C", "D"})


def test_union_ignores_blank():
    u = union_blocked_symbols({"A", ""}, {"  ", "B"})
    assert u == frozenset({"A", "B"})


def test_union_empty():
    assert union_blocked_symbols() == frozenset()


# -- operator entry pause (조작 레이어 B-2, 2026-07-19) -----------------------

def test_entry_paused_blocks_entry_with_distinct_reason():
    d = evaluate_gate(
        action=GateAction.ENTRY, symbol="005930",
        kill_switch_active=False, blocked_symbols=(), entry_paused=True,
    )
    assert not d.allowed
    assert d.reasons == ("operator_entry_pause",)  # kill 과 구분되는 측정 사유


def test_entry_paused_default_false_backward_compatible():
    d = evaluate_gate(
        action=GateAction.ENTRY, symbol="005930",
        kill_switch_active=False, blocked_symbols=(),
    )
    assert d.allowed


def test_entry_paused_exit_still_unconditional():
    # pause 는 EXIT 를 절대 게이트하지 않는다(불변식 — kill 동형).
    d = evaluate_gate(
        action=GateAction.EXIT, symbol="005930",
        kill_switch_active=True, blocked_symbols={"005930"}, entry_paused=True,
    )
    assert d.allowed and d.reasons == ()


def test_entry_paused_and_kill_both_reported():
    d = evaluate_gate(
        action=GateAction.ENTRY, symbol="005930",
        kill_switch_active=True, blocked_symbols=(), entry_paused=True,
    )
    assert not d.allowed
    assert set(d.reasons) == {"kill_switch_active", "operator_entry_pause"}
