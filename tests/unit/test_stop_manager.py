"""Tests for arm_breakeven_stop (v3_trader/position/stop_manager.py).

Pre-TP1 giveback protection: once MFE reaches arm_r, raise the stop toward breakeven (raise-only).
The other stop_manager primitives (raise_only/breakeven_stop/trail_stop) are covered via
test_position_manager.py; this file pins the new arming function and its contract guards.
"""
from __future__ import annotations

import math

import pytest

from v3_trader.position.stop_manager import arm_breakeven_stop

# A canonical long: entry 100, initial stop 90 -> per_share_risk (R) = 10.
_ENTRY = 100.0
_R = 10.0
_INIT_STOP = 90.0


def _arm(mfe_r, *, current=_INIT_STOP, arm_r=0.8, lock_r=0.0):
    return arm_breakeven_stop(current, _ENTRY, _R, mfe_r, arm_r, lock_r)


# --- arming behavior ------------------------------------------------------------------------------

def test_below_threshold_is_noop():
    # MFE 0.5R < arm_r 0.8 -> stop unchanged (still the initial entry-R stop).
    assert _arm(0.5) == _INIT_STOP


def test_at_threshold_arms_to_breakeven():
    # MFE exactly 0.8R == arm_r -> arm. lock_r=0 -> stop moves to breakeven (entry).
    assert _arm(0.8) == _ENTRY


def test_above_threshold_arms():
    assert _arm(1.5) == _ENTRY


def test_lock_r_locks_partial_profit():
    # arm_r 0.5, lock_r 0.3 -> stop = entry + 0.3*R = 100 + 3 = 103 (locks +0.3R).
    assert _arm(0.9, arm_r=0.5, lock_r=0.3) == _ENTRY + 0.3 * _R


def test_lock_r_equal_arm_r_allowed():
    # boundary lock_r == arm_r: stop = entry + arm_r*R, below the high-water that armed it.
    assert _arm(0.9, arm_r=0.5, lock_r=0.5) == _ENTRY + 0.5 * _R


def test_raise_only_never_lowers():
    # Already-raised stop (e.g. 105) must not be dragged down by a breakeven-arm to entry (100).
    assert arm_breakeven_stop(105.0, _ENTRY, _R, 1.0, 0.8, 0.0) == 105.0


def test_returns_stop_level_only_not_price_aware():
    # The function computes only the stop LEVEL from entry/R/MFE; it has NO notion of "current price".
    # Whether an armed stop triggers an exit is the wiring's protective-stop check, not here.
    assert _arm(1.0) == _ENTRY


def test_int_typed_inputs_accepted():
    # int-typed valid params must be accepted (not rejected as non-float): entry 100, R 10, arm 1 -> BE.
    assert arm_breakeven_stop(90, 100, 10, 1, 1, 0) == 100


# --- contract guards ------------------------------------------------------------------------------

def test_none_mfe_is_noop():
    # Absent excursion data must NEVER raise a live stop.
    assert _arm(None) == _INIT_STOP


@pytest.mark.parametrize("bad", [True, -0.1, math.nan, math.inf, -math.inf])
def test_invalid_mfe_fails_loud(bad):
    with pytest.raises(ValueError):
        _arm(bad)


@pytest.mark.parametrize("bad", [0.0, -1.0, math.nan, math.inf, True])
def test_invalid_arm_r_fails_loud(bad):
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, bad, 0.0)


@pytest.mark.parametrize("bad", [-0.1, math.nan, math.inf, True])
def test_invalid_lock_r_fails_loud(bad):
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, 0.8, bad)


def test_lock_r_above_arm_r_fails_loud():
    # lock_r > arm_r would place the stop above the excursion that armed it.
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, 0.5, 0.6)


def test_bad_config_fails_loud_even_with_none_mfe():
    # Config (arm_r/lock_r) is validated UNCONDITIONALLY: a misconfiguration must raise even on a
    # tick with no MFE data, not lurk until the first MFE-present tick (Codex review).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, None, math.nan, 0.0)
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, None, 0.5, 0.9)  # lock_r > arm_r


@pytest.mark.parametrize("bad", [0.0, -10.0, math.nan, math.inf, -math.inf, True])
def test_invalid_per_share_risk_fails_loud(bad):
    # per_share_risk SCALES the armed stop: a corrupt R must fail loud, never silently no-op
    # (raise_only(max(stop, NaN))==stop) nor arm a +inf / loss-locking (negative-R) stop (deep-review).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, bad, 1.0, 0.8, 0.5)


@pytest.mark.parametrize("bad", [math.nan, math.inf, -math.inf, True])
def test_invalid_entry_price_fails_loud(bad):
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, bad, _R, 1.0, 0.8, 0.0)


def test_corrupt_geometry_fails_loud_even_with_none_mfe():
    # Geometry (entry/R) is validated unconditionally too -> corrupt R fails loud even on a no-MFE tick,
    # not just on MFE-present ticks (would otherwise lurk as a silent no-op).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, math.nan, None, 0.8, 0.0)
