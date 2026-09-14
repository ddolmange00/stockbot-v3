"""Tests for arm_breakeven_stop (trade/manage/stop_manager.py).

Pre-TP1 giveback protection: once MFE reaches arm_r, raise the stop toward breakeven (raise-only).
The other stop_manager primitives (raise_only/breakeven_stop/trail_stop) are covered via
test_position_manager.py; this file pins the new arming function and its contract guards.
"""
from __future__ import annotations

import math

import pytest

from stockbot.position.stop_manager import arm_breakeven_stop, breakeven_lock_level

# A canonical long: entry 100, initial stop 90 -> per_share_risk (R) = 10.
_ENTRY = 100.0
_R = 10.0
_INIT_STOP = 90.0
# DK-18 S1-3: the arm is now mark-aware. A mark far above every lock level used below keeps the
# pre-existing arming assertions on their original semantics (guard inert).
_MARK = 200.0


def _arm(mfe_r, *, current=_INIT_STOP, arm_r=0.8, lock_r=0.0, mark=_MARK):
    return arm_breakeven_stop(current, _ENTRY, _R, mfe_r, arm_r, lock_r, mark_price=mark)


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
    assert arm_breakeven_stop(105.0, _ENTRY, _R, 1.0, 0.8, 0.0, mark_price=_MARK) == 105.0


# --- DK-18 S1-3: mark guard (never arm a protective stop at/above the mark) -----------------------

def test_lock_level_below_mark_still_arms():
    # The guard is inert whenever the lock level is genuinely below the market.
    assert _arm(1.0, mark=_ENTRY + 0.01) == _ENTRY


def test_lock_level_above_mark_defers_arm():
    # Threshold reached, but entry(100) sits ABOVE the mark(97) -> arming would place the stop above
    # the market and force a next-tick exit at a price WORSE than the lock level, booked BREAKEVEN.
    assert _arm(1.0, mark=97.0) == _INIT_STOP


def test_lock_level_equal_to_mark_defers_arm():
    # Boundary: stop == mark is an immediate stop-out, not a "breakeven lock" -> defer.
    assert _arm(1.0, mark=_ENTRY) == _INIT_STOP


def test_deferred_arm_fires_on_a_later_tick_that_clears_the_lock():
    # Deferral is not a cancellation: the same geometry arms once the mark recovers above the lock.
    assert _arm(1.0, mark=99.0) == _INIT_STOP
    assert _arm(1.0, mark=101.0) == _ENTRY


def test_ladder_second_fill_shrinks_r_and_the_guard_blocks_the_churn():
    """사다리 2차 체결 재현: 평단이 내려가 R 이 줄면 MFE_R 이 문턱을 넘지만 잠금 레벨은 마크 위다.

    leg1 10,000 / leg2 9,500 동수량 -> 평단 9,750, plan_stop 9,400 -> R = 350.
    허구가 아닌 실제 고점 10,000 이어도 MFE_R = 250/350 = 0.714 >= arm_r 0.35 이고 lock_r 0.35 면
    잠금 레벨 = 9,750 + 0.35*350 = 9,872.5 > 현재 마크 9,600 -> arm 하면 다음 틱 강제손실.
    """
    avg, plan_stop, mark, high = 9_750.0, 9_400.0, 9_600.0, 10_000.0
    r = avg - plan_stop
    mfe_r = (high - avg) / r
    assert mfe_r >= 0.35
    lock = breakeven_lock_level(avg, r, 0.35)
    assert lock > mark  # 잠금 레벨이 시장 위 = 본전 잠금이 아니라 확정 손실 예약
    assert arm_breakeven_stop(
        plan_stop, avg, r, mfe_r, 0.35, 0.35, mark_price=mark,
    ) == plan_stop


def test_breakeven_lock_level_is_the_level_the_arm_uses():
    # 호출부 진단이 쓰는 레벨 SSOT 가 실제 armed 스톱과 같은 값이어야 한다(이원화 금지).
    lock = breakeven_lock_level(_ENTRY, _R, 0.3)
    assert _arm(0.9, arm_r=0.5, lock_r=0.3, mark=lock + 1.0) == lock


@pytest.mark.parametrize("bad", [0.0, -1.0, math.nan, math.inf, -math.inf, True])
def test_invalid_mark_price_fails_loud(bad):
    # A corrupt mark must never silently disable the guard (that is the defect this closes).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, 0.8, 0.0, mark_price=bad)


def test_mark_price_is_required_keyword():
    with pytest.raises(TypeError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, 0.8, 0.0)  # type: ignore[call-arg]


def test_int_typed_inputs_accepted():
    # int-typed valid params must be accepted (not rejected as non-float): entry 100, R 10, arm 1 -> BE.
    assert arm_breakeven_stop(90, 100, 10, 1, 1, 0, mark_price=200) == 100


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
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, bad, 0.0, mark_price=_MARK)


@pytest.mark.parametrize("bad", [-0.1, math.nan, math.inf, True])
def test_invalid_lock_r_fails_loud(bad):
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, 0.8, bad, mark_price=_MARK)


def test_lock_r_above_arm_r_fails_loud():
    # lock_r > arm_r would place the stop above the excursion that armed it.
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, 1.0, 0.5, 0.6, mark_price=_MARK)


def test_bad_config_fails_loud_even_with_none_mfe():
    # Config (arm_r/lock_r) is validated UNCONDITIONALLY: a misconfiguration must raise even on a
    # tick with no MFE data, not lurk until the first MFE-present tick (Codex review).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, None, math.nan, 0.0, mark_price=_MARK)
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, _R, None, 0.5, 0.9, mark_price=_MARK)  # lock_r > arm_r


@pytest.mark.parametrize("bad", [0.0, -10.0, math.nan, math.inf, -math.inf, True])
def test_invalid_per_share_risk_fails_loud(bad):
    # per_share_risk SCALES the armed stop: a corrupt R must fail loud, never silently no-op
    # (raise_only(max(stop, NaN))==stop) nor arm a +inf / loss-locking (negative-R) stop (deep-review).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, bad, 1.0, 0.8, 0.5, mark_price=_MARK)


@pytest.mark.parametrize("bad", [math.nan, math.inf, -math.inf, True])
def test_invalid_entry_price_fails_loud(bad):
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, bad, _R, 1.0, 0.8, 0.0, mark_price=_MARK)


def test_corrupt_geometry_fails_loud_even_with_none_mfe():
    # Geometry (entry/R) is validated unconditionally too -> corrupt R fails loud even on a no-MFE tick,
    # not just on MFE-present ticks (would otherwise lurk as a silent no-op).
    with pytest.raises(ValueError):
        arm_breakeven_stop(_INIT_STOP, _ENTRY, math.nan, None, 0.8, 0.0, mark_price=_MARK)
