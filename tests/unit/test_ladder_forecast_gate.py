"""M-U7: VOLUME_GONE · leg2 forecast 게이트 순수 분기표."""
from __future__ import annotations

from stockbot.position.exit_forecast import ForecastLean
from stockbot.position.ladder_forecast_gate import (
    evaluate_ladder_forecast,
    should_allow_ladder_leg_add,
    should_reap_volume_gone_forecast,
)
from stockbot.position.models import Position, PositionState
from stockbot.shared.quant.limit_reaper import ReapTrigger


def test_volume_gone_exit_lean_reaps():
    d = should_reap_volume_gone_forecast(
        rvol=0.4, rvol_floor=1.0, lean=ForecastLean.EXIT, n_axes=3, forecast_gated=True,
    )
    assert d.should_reap and d.trigger is ReapTrigger.VOLUME_GONE


def test_volume_gone_add_lean_keeps():
    d = should_reap_volume_gone_forecast(
        rvol=0.4, rvol_floor=1.0, lean=ForecastLean.ADD, n_axes=3, forecast_gated=True,
    )
    assert d.should_reap is False


def test_volume_gone_hold_multi_axis_keeps():
    d = should_reap_volume_gone_forecast(
        rvol=0.4, rvol_floor=1.0, lean=ForecastLean.HOLD, n_axes=2, forecast_gated=True,
    )
    assert d.should_reap is False


def test_volume_gone_hold_no_axes_legacy_reap():
    d = should_reap_volume_gone_forecast(
        rvol=0.4, rvol_floor=1.0, lean=ForecastLean.HOLD, n_axes=1, forecast_gated=True,
    )
    assert d.should_reap and d.trigger is ReapTrigger.VOLUME_GONE


def test_volume_gone_gate_off_legacy():
    d = should_reap_volume_gone_forecast(
        rvol=0.4, rvol_floor=1.0, lean=ForecastLean.ADD, n_axes=3, forecast_gated=False,
    )
    assert d.should_reap


def test_volume_present_never_reaps():
    d = should_reap_volume_gone_forecast(
        rvol=2.0, rvol_floor=1.0, lean=ForecastLean.EXIT, n_axes=3, forecast_gated=True,
    )
    assert d.should_reap is False


def test_allow_leg_add_blocks_exit_only():
    assert should_allow_ladder_leg_add(lean=ForecastLean.EXIT, forecast_gated=True) is False
    assert should_allow_ladder_leg_add(lean=ForecastLean.HOLD, forecast_gated=True) is True
    assert should_allow_ladder_leg_add(lean=ForecastLean.ADD, forecast_gated=True) is True
    assert should_allow_ladder_leg_add(lean=None, forecast_gated=True) is True
    assert should_allow_ladder_leg_add(lean=ForecastLean.EXIT, forecast_gated=False) is True


def test_evaluate_with_structure_and_dryup_hold():
    # 저 rvol + structure 위 홀드 → 다축 HOLD (volume 단독 EXIT 아님)
    pos = Position(
        run_id="t", symbol="005930", entry_price=100.0, initial_stop=90.0,
        per_share_risk=10.0, qty_initial=10, qty_open=10, current_stop=90.0,
        high_water_price=100.0, state=PositionState.INITIAL_RISK, structure_lo=95.0,
    )
    fc = evaluate_ladder_forecast(price=100.0, rvol=0.4, position=pos, vwap=98.0)
    assert fc is not None
    assert fc.n_axes_present >= 2
    assert fc.lean is not ForecastLean.EXIT  # dryup soft + structure hold
