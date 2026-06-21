"""Tests for the time-stop governor (v3_trader/position/time_stop.py).

Pure decider: a CONDITIONAL vertical barrier. It exits ONLY genuine dead money -- an INITIAL_RISK
position held past the stall horizon that never reached a meaningful favorable excursion. Winners
(TP1_LOCKED/RUNNER, OR a high-MFE position still in INITIAL_RISK) are never time-stopped; there is no
MFE-independent calendar flush; contract violations fail loud; absent data HOLDs.
"""
from __future__ import annotations

import math

import pytest

from engine.shared.contracts.trade_journal import ExitReason
from v3_trader.position.models import PositionState
from v3_trader.position.time_stop import (
    REASON_MAKING_PROGRESS,
    REASON_NO_HOLDING_DATA,
    REASON_NO_MFE_DATA,
    REASON_NOT_APPLICABLE,
    REASON_STALL,
    REASON_TOO_EARLY,
    TimeStopAction,
    TimeStopContext,
    TimeStopError,
    TimeStopParams,
    compute_time_stop,
)

_P = TimeStopParams(stall_bars=5, min_mfe_r=0.5)


def _ctx(
    state: PositionState = PositionState.INITIAL_RISK,
    *,
    bars_held: int | None = 7,
    mfe_r: float | None = 0.2,
    current_r: float | None = None,
) -> TimeStopContext:
    return TimeStopContext(state=state, bars_held=bars_held, mfe_r=mfe_r, current_r=current_r)


# --- branch table (principle H) -------------------------------------------------------------------

def test_non_initial_risk_is_never_time_stopped():
    # Winner protection: a runner long past any horizon with a dead MFE still HOLDs -- the raise-only
    # trail owns it; time-stop must not double-jeopardy it.
    for state in (PositionState.TP1_LOCKED, PositionState.RUNNER, PositionState.EXITED):
        d = compute_time_stop(_ctx(state, bars_held=99, mfe_r=0.0), _P)
        assert d.action is TimeStopAction.HOLD
        assert d.reason == REASON_NOT_APPLICABLE
        assert d.exit_reason is None


def test_non_initial_holds_even_with_invalid_inputs():
    # The state gate (always-HOLD priority) runs BEFORE bars_held/mfe_r validation.
    d = compute_time_stop(_ctx(PositionState.RUNNER, bars_held=-5, mfe_r=-9.0), _P)
    assert d.action is TimeStopAction.HOLD
    assert d.reason == REASON_NOT_APPLICABLE


def test_raw_string_state_fails_loud():
    # PositionState is a StrEnum -> a raw "initial_risk" string equals the enum value. The isinstance
    # gate must reject it loud, else it would slip through and reach a live TIME_EXIT (Codex MAJOR).
    with pytest.raises(TimeStopError):
        compute_time_stop(TimeStopContext(state="initial_risk", bars_held=10, mfe_r=0.0), _P)


def test_none_bars_held_holds_never_acts():
    d = compute_time_stop(_ctx(bars_held=None), _P)
    assert d.action is TimeStopAction.HOLD
    assert d.reason == REASON_NO_HOLDING_DATA


@pytest.mark.parametrize("bad", [True, False, -1, 3.0, "7"])
def test_invalid_bars_held_fails_loud(bad):
    with pytest.raises(TimeStopError):
        compute_time_stop(_ctx(bars_held=bad), _P)


def test_inside_horizon_holds():
    d = compute_time_stop(_ctx(bars_held=4, mfe_r=0.0), _P)  # 4 < stall_bars 5
    assert d.action is TimeStopAction.HOLD
    assert d.reason == REASON_TOO_EARLY


def test_horizon_boundary_inclusive():
    # bars_held == stall_bars is INSIDE the evaluation window (>= stall_bars), not too_early.
    d = compute_time_stop(_ctx(bars_held=5, mfe_r=0.1), _P)
    assert d.action is TimeStopAction.TIME_EXIT
    assert d.reason == REASON_STALL


def test_past_horizon_without_mfe_holds_no_calendar_flush():
    # CRITICAL winner-protection pin: past the horizon with NO MFE data, there is NO MFE-independent
    # calendar flush -- it HOLDs (cannot judge dead money). A pure time cap would wrongly exit here.
    d = compute_time_stop(_ctx(bars_held=999, mfe_r=None), _P)
    assert d.action is TimeStopAction.HOLD
    assert d.reason == REASON_NO_MFE_DATA


@pytest.mark.parametrize("bad", [True, -0.1, math.nan, math.inf, -math.inf])
def test_invalid_mfe_past_horizon_fails_loud(bad):
    with pytest.raises(TimeStopError):
        compute_time_stop(_ctx(bars_held=7, mfe_r=bad), _P)


def test_stall_fires_for_dead_money():
    # Held past the horizon, MFE never reached the threshold -> dead money.
    d = compute_time_stop(_ctx(bars_held=7, mfe_r=0.2), _P)  # 0.2 < min_mfe_r 0.5
    assert d.action is TimeStopAction.TIME_EXIT
    assert d.reason == REASON_STALL
    assert d.exit_reason is ExitReason.TIME_STOP


def test_flat_position_is_dead_money():
    # A literally-flat position (mfe_r == 0) is maximally dead -> stall (this is why min_mfe_r>0).
    d = compute_time_stop(_ctx(bars_held=7, mfe_r=0.0), _P)
    assert d.action is TimeStopAction.TIME_EXIT
    assert d.reason == REASON_STALL


def test_stall_boundary_at_threshold_holds():
    # mfe_r exactly == min_mfe_r is NOT dead money (strict <). Boundary pin.
    d = compute_time_stop(_ctx(bars_held=7, mfe_r=0.5), _P)
    assert d.action is TimeStopAction.HOLD
    assert d.reason == REASON_MAKING_PROGRESS


def test_high_mfe_in_initial_risk_past_horizon_is_held_not_flushed():
    # THE Finding-2 regression pin: a high-MFE (5R) position STILL in INITIAL_RISK (entry BUY working
    # / partial could not book) held far past the horizon must be HELD, never flushed. The MFE gate --
    # not the calendar -- decides; a runner/giveback the trail/stop owns is never time-stopped.
    for bars in (5, 50, 999):
        d = compute_time_stop(_ctx(bars_held=bars, mfe_r=5.0, current_r=-3.0), _P)
        assert d.action is TimeStopAction.HOLD, f"high-MFE flushed at bars={bars}"
        assert d.reason == REASON_MAKING_PROGRESS
        assert d.exit_reason is None


def test_current_r_never_changes_decision():
    # current_r is recorded but never branched on (Codex Q2): a giveback (high MFE, deep-negative
    # current_r) is NOT a stall -- still HOLD making_progress.
    d = compute_time_stop(_ctx(bars_held=7, mfe_r=2.0, current_r=-3.0), _P)
    assert d.action is TimeStopAction.HOLD
    assert d.reason == REASON_MAKING_PROGRESS


# --- params validation ----------------------------------------------------------------------------

@pytest.mark.parametrize("bad", [0, -1, True, False, 3.0])
def test_params_reject_bad_stall_bars(bad):
    with pytest.raises(TimeStopError):
        TimeStopParams(stall_bars=bad, min_mfe_r=0.5)


@pytest.mark.parametrize("bad", [0, 0.0, -0.1, math.nan, math.inf, True])
def test_params_reject_bad_min_mfe(bad):
    # 0.0 must be rejected: it makes the stall trigger unreachable (mfe<0 impossible), silently
    # disabling the governor (deep-review Finding 1).
    with pytest.raises(TimeStopError):
        TimeStopParams(stall_bars=5, min_mfe_r=bad)


def test_params_defaults_are_valid():
    p = TimeStopParams()
    assert p.stall_bars >= 1 and p.min_mfe_r > 0


# --- decision record ------------------------------------------------------------------------------

def test_to_dict_exit_maps_time_stop():
    d = compute_time_stop(_ctx(bars_held=7, mfe_r=0.0, current_r=-0.3), _P)
    assert d.to_dict() == {
        "action": "time_exit",
        "reason": REASON_STALL,
        "exit_reason": "TIME_STOP",
        "current_r": -0.3,
    }


def test_current_r_echoed_into_decision_record():
    # current_r never changes the branch but MUST reach the record (SHADOW/cohort giveback-vs-stall).
    d = compute_time_stop(_ctx(bars_held=7, mfe_r=0.2, current_r=1.4), _P)  # stall
    assert d.current_r == 1.4 and d.to_dict()["current_r"] == 1.4
    h = compute_time_stop(_ctx(bars_held=1, current_r=0.9), _P)  # too_early HOLD
    assert h.current_r == 0.9


def test_to_dict_hold_has_null_exit_reason():
    d = compute_time_stop(_ctx(bars_held=1), _P)
    assert d.to_dict()["action"] == "hold"
    assert d.to_dict()["exit_reason"] is None
