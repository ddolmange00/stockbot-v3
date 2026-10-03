"""P-DYN-1: conviction 레버 변조 + structure_lo raise + manage 배선."""
from __future__ import annotations

from stockbot.position.conviction_modulate import (
    modulate_levers,
    structure_lo_raise_candidate,
)
from stockbot.position.exit_forecast import ForecastLean
from stockbot.position.models import (
    ManageParams,
)


def test_modulate_add_widens_trail_and_delays_arm():
    m = modulate_levers(
        lean=ForecastLean.ADD,
        trail_r=1.0, chandelier_mult=3.0, arm_r=0.35, tp1_r=1.0,
        giveback_frac=0.4, time_stop_stall_bars=5,
    )
    assert m.trail_r > 1.0
    assert m.chandelier_mult is not None and m.chandelier_mult > 3.0
    assert m.arm_r > 0.35
    assert m.arm_r < 1.0
    assert m.giveback_frac > 0.4
    assert m.time_stop_stall_bars > 5


def test_modulate_exit_tightens_protects():
    m = modulate_levers(
        lean=ForecastLean.EXIT,
        trail_r=1.0, chandelier_mult=3.0, arm_r=0.35, tp1_r=1.0,
        giveback_frac=0.4, time_stop_stall_bars=5,
    )
    assert m.trail_r < 1.0
    assert m.chandelier_mult is not None and m.chandelier_mult < 3.0
    assert m.arm_r < 0.35
    assert m.giveback_frac < 0.4
    assert m.time_stop_stall_bars < 5


def test_modulate_hold_is_identity():
    m = modulate_levers(
        lean=ForecastLean.HOLD,
        trail_r=1.0, chandelier_mult=3.0, arm_r=0.35, tp1_r=1.0,
        giveback_frac=0.4, time_stop_stall_bars=5,
    )
    assert m.trail_r == 1.0
    assert m.chandelier_mult == 3.0
    assert m.arm_r == 0.35
    assert m.giveback_frac == 0.4
    assert m.time_stop_stall_bars == 5


def test_structure_lo_raise_candidate():
    cand = structure_lo_raise_candidate(
        current_stop=90.0, structure_lo=95.0, price=100.0,
    )
    assert cand is not None
    assert 90.0 < cand < 95.0  # below structure (ladder leg2 충돌 방지)
    assert structure_lo_raise_candidate(
        current_stop=96.0, structure_lo=95.0, price=100.0,
    ) is None  # already above target
    assert structure_lo_raise_candidate(
        current_stop=90.0, structure_lo=95.0, price=94.0,
    ) is None  # price below structure








def test_w2_ladder_leg_source_reproduces_9_4_ledger_stops():
    """순수 함수는 정상이었다 — 결함은 **무엇을 구조로 넘겼나**(호출부 position_manager 3.43)였다.

    9/4 실원장 STOP_MOVED 두 값이, '진입 동결 좌표(사다리 leg/계획 구조)를 소스로 준' 계산과
    byte-일치한다(62,037.9 = 62,100 x 0.999 · 156,663.18 = 156,820 x 0.999). 지금 그 배선은 제거됐고
    (position_manager 는 ctx.live_swing_low 만 넘긴다) 이 테스트는 기하 자체를 고정한다.
    """
    assert structure_lo_raise_candidate(
        current_stop=51_463.96748404835, structure_lo=62_100.0, price=63_000.0,
    ) == 62_037.9
    assert structure_lo_raise_candidate(
        current_stop=151_196.40905842383, structure_lo=156_820.0, price=160_700.0,
    ) == 156_663.18




def test_default_arm_r_is_mu9_prior():
    assert ManageParams().arm_r == 0.35
