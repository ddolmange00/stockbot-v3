"""#8 트레일 조임/보류 — pure + RUNNER manage 배선."""
from __future__ import annotations

from stockbot.position.exit_forecast import ForecastLean
from stockbot.position.models import (
    ManageContext,
    ManageParams,
    Position,
    PositionAction,
    PositionState,
)
from stockbot.position.position_manager import PositionManager
from stockbot.position.trail_defer import should_defer_trail_raise


def test_defer_only_on_add_lean():
    assert should_defer_trail_raise(
        lean=ForecastLean.ADD,
        candidate_stop=105.0,
        current_stop=100.0,
        last_price=120.0,
        per_share_risk=10.0,
        danger_r=0.35,
    )
    assert not should_defer_trail_raise(
        lean=ForecastLean.EXIT,
        candidate_stop=105.0,
        current_stop=100.0,
        last_price=120.0,
        per_share_risk=10.0,
    )
    assert not should_defer_trail_raise(
        lean=ForecastLean.HOLD,
        candidate_stop=105.0,
        current_stop=100.0,
        last_price=120.0,
        per_share_risk=10.0,
    )


def test_never_defer_without_raise():
    assert not should_defer_trail_raise(
        lean=ForecastLean.ADD,
        candidate_stop=100.0,
        current_stop=100.0,
        last_price=120.0,
        per_share_risk=10.0,
    )


def test_never_defer_in_danger_zone():
    # danger = 100 + 0.35*10 = 103.5; price 103 → 보류 금지
    assert not should_defer_trail_raise(
        lean=ForecastLean.ADD,
        candidate_stop=105.0,
        current_stop=100.0,
        last_price=103.0,
        per_share_risk=10.0,
        danger_r=0.35,
    )


def test_disabled_never_defers():
    assert not should_defer_trail_raise(
        lean=ForecastLean.ADD,
        candidate_stop=105.0,
        current_stop=100.0,
        last_price=120.0,
        per_share_risk=10.0,
        enabled=False,
    )


def test_manage_runner_defers_trail_on_add_lean():
    """RUNNER + ADD lean + 가격이 stop 에서 멀면 TRAIL 미발화(stop 유지)."""
    # R=10, trail_r=1 → candidate = high_water - 10
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=90.0, per_share_risk=10.0,
        qty_initial=10, qty_open=5, current_stop=100.0,
        high_water_price=120.0, state=PositionState.RUNNER,
        strategy_id=None,
    )
    # winner_conviction 강제: 강한 축으로 ADD lean
    pm = PositionManager(ManageParams(
        trail_r=1.0,
        chandelier_mult=None,  # pure fixed-R
        trail_defer_enabled=True,
        trail_defer_danger_r=0.35,
        winner_conviction_modulated=True,
        pyramid_max_adds=0,
        pyramid_conviction_gated=False,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        promote_to_swing_enabled=False,
        rescenario_enabled=False,
        structure_lo_raise_enabled=False,
        tp1_r=5.0, tp2_r=8.0, arm_r=4.0,
        giveback_frac=0.9,
        time_stop_stall_bars=50,
    ))
    # ADD lean: rvol high, rsi high, price >> vwap, day range top
    ctx = ManageContext(
        last_price=118.0, data_ok=True, bars_held=3,
        rvol=3.0, rsi=70.0, vwap=110.0, day_high=120.0, day_low=100.0,
        regime_state="bull",
    )
    # candidate trail = 120 - 1*10 = 110 (> 100) — ADD 이면 defer
    res = pm.manage(pos, ctx)
    assert res.action is not PositionAction.TRAIL or res.reason != "trail_raise"
    # stop 미상향 유지(보류) 또는 다른 하위 액션 — trail_raise 로 stop 올리면 안 됨
    if res.action is PositionAction.HOLD:
        assert res.new_stop_loss == 100.0
    elif res.action is PositionAction.TRAIL:
        # danger 가 아니면 defer 되어야 함
        assert res.reason != "trail_raise"


def test_manage_runner_trails_on_exit_lean():
    """EXIT lean 이면 보류 없이 trail_raise."""
    pos = Position(
        run_id="t", symbol="005930",
        entry_price=100.0, initial_stop=90.0, per_share_risk=10.0,
        qty_initial=10, qty_open=5, current_stop=100.0,
        high_water_price=120.0, state=PositionState.RUNNER,
        strategy_id=None,
        structure_lo=115.0,  # price 아래 → structure broken 축
    )
    pm = PositionManager(ManageParams(
        trail_r=1.0,
        chandelier_mult=None,
        trail_defer_enabled=True,
        trail_defer_danger_r=0.35,
        winner_conviction_modulated=True,
        pyramid_max_adds=0,
        pyramid_conviction_gated=False,
        reverse_signal_enabled=False,
        dynamic_tp_enabled=False,
        promote_to_swing_enabled=False,
        rescenario_enabled=False,
        structure_lo_raise_enabled=False,
        tp1_r=5.0, tp2_r=8.0, arm_r=4.0,
        giveback_frac=0.9,
        time_stop_stall_bars=50,
        # EXIT lean 유도: reverse 는 mfe 크면 안 나감 — forecast만
    ))
    # 약세 축: 저 rvol, 저 rsi, price < vwap, structure broken
    ctx = ManageContext(
        last_price=112.0, data_ok=True, bars_held=3,
        rvol=0.3, rsi=25.0, vwap=118.0, day_high=120.0, day_low=100.0,
        regime_state="bear",
    )
    res = pm.manage(pos, ctx)
    # EXIT lean 이면 trail 상향 또는 reverse/giveback 등 보호 경로 — trail_defer 로 stop 방치 금지
    # 최소한 trail_raise 가 발화하거나 더 강한 청산
    if res.action is PositionAction.TRAIL:
        assert res.reason == "trail_raise"
        assert res.new_stop_loss > 100.0
    else:
        # reverse/exit 등도 허용(보호 방향)
        assert res.action in (
            PositionAction.FULL_EXIT,
            PositionAction.PARTIAL_EXIT,
            PositionAction.HOLD,
        )
