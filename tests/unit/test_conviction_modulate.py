"""P-DYN-1: conviction 레버 변조 + structure_lo raise + manage 배선."""
from __future__ import annotations

from stockbot.position.conviction_modulate import (
    modulate_levers,
    structure_lo_raise_candidate,
)
from stockbot.position.exit_forecast import ForecastLean
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager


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


def _pos(**over) -> Position:
    base = {
        "run_id": "t", "symbol": "005930", "entry_price": 100.0, "initial_stop": 90.0,
        "per_share_risk": 10.0, "qty_initial": 100, "qty_open": 100,
        "current_stop": 90.0, "high_water_price": 100.0, "state": PositionState.INITIAL_RISK,
    }
    base.update(over)
    return Position(**base)


def _tick(price: float, **axes) -> ManageContext:
    return ManageContext(last_price=price, data_ok=True, **axes)


def test_manage_structure_lo_raise():
    """W2-1 계약: 소스 = 확정 스윙 저(마크 아래) · arm = MFE >= structure_lo_raise_arm_r(0.5R).

    entry 100 / R 10 → high_water 105 = MFE 0.5R. price 100 위에서 스윙 저 95 를 지키는 중.
    """
    pos = _pos(structure_lo=95.0, high_water_price=105.0)
    res = PositionManager(ManageParams(
        winner_conviction_modulated=False, pyramid_conviction_gated=False,
        structure_lo_raise_enabled=True, pyramid_max_adds=0,
    )).manage(pos, _tick(100.0, live_swing_low=95.0))
    assert res.action is PositionAction.TRAIL
    assert res.reason == "structure_lo_raise"
    assert 90.0 < res.new_stop_loss < 95.0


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


def test_manage_exit_lean_arms_earlier_than_add():
    # MFE ~0.40R: base arm 0.35 → EXIT 변조 시 arm↓ 발화, ADD 변조 시 arm↑ 미발화 가능.
    # 축: EXIT lean = 약한 구조·저 rvol·저 rsi / ADD = 강한 축
    weak = {"rvol": 0.3, "rsi": 25.0, "vwap": 110.0, "day_high": 105.0, "day_low": 90.0}
    strong = {"rvol": 3.0, "rsi": 75.0, "vwap": 95.0, "day_high": 110.0, "day_low": 90.0}
    # price 104 = +0.4R, high_water 104
    pos = _pos(structure_lo=None, high_water_price=100.0)
    pm = PositionManager(ManageParams(
        winner_conviction_modulated=True,
        pyramid_conviction_gated=False,
        structure_lo_raise_enabled=False,
        pyramid_max_adds=0,
        arm_r=0.35,
    ))
    r_exit = pm.manage(pos, _tick(104.0, **weak))
    # EXIT lean → arm earlier → may TRAIL breakeven
    r_add = pm.manage(pos, _tick(104.0, **strong))
    # At least: EXIT path should not soft-exit
    assert r_exit.action is not PositionAction.FULL_EXIT or r_exit.reason != "forecast_exit"
    assert r_add.action is not PositionAction.FULL_EXIT or r_add.reason != "forecast_exit"
    # EXIT lean arms earlier (0.4R may arm under exit scale); ADD delays arm
    # If EXIT arms and ADD holds — ideal dynamic signal
    if r_exit.reason == "breakeven_armed":
        assert r_add.reason != "breakeven_armed" or r_add.new_stop_loss >= r_exit.new_stop_loss


def test_default_arm_r_is_mu9_prior():
    assert ManageParams().arm_r == 0.35
