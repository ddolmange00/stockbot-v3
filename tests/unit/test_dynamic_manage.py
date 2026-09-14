"""#6 역신호 · #16/#17 동적 TP · #20 승격 — 순수 + manage 배선."""
from __future__ import annotations

from stockbot.position.dynamic_manage import (
    modulate_tp_ladder,
    should_promote_to_swing,
    should_reverse_signal_exit,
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


def test_reverse_requires_exit_lean_structure_and_loser():
    assert should_reverse_signal_exit(
        lean=ForecastLean.EXIT, mfe_r=0.1, structure_broken=True, n_axes=2,
    )
    assert not should_reverse_signal_exit(
        lean=ForecastLean.EXIT, mfe_r=1.0, structure_broken=True, n_axes=2,
    )  # winner protected
    assert not should_reverse_signal_exit(
        lean=ForecastLean.HOLD, mfe_r=0.1, structure_broken=True, n_axes=2,
    )
    assert not should_reverse_signal_exit(
        lean=ForecastLean.EXIT, mfe_r=0.1, structure_broken=False, n_axes=2,
    )


def test_modulate_tp_add_delays_and_trims_less():
    m = modulate_tp_ladder(
        lean=ForecastLean.ADD,
        tp1_r=1.0, tp1_fraction=0.4, tp2_r=2.0, tp2_fraction=0.5, arm_r=0.35,
    )
    assert m.tp1_r > 1.0
    assert m.tp1_fraction < 0.4
    assert m.tp2_r > 2.0
    assert m.tp1_r > 0.35


def test_modulate_tp_exit_earlier_more_trim():
    m = modulate_tp_ladder(
        lean=ForecastLean.EXIT,
        tp1_r=1.0, tp1_fraction=0.4, tp2_r=2.0, tp2_fraction=0.5, arm_r=0.35,
    )
    assert m.tp1_r < 1.0
    assert m.tp1_fraction > 0.4
    assert m.tp1_r > 0.35  # arm 불변


def test_promote_day_winner_add_only():
    # 당일(bars_held=0) 승격 허용 — 단타 EOD 前 밤넘김 경로
    assert should_promote_to_swing(
        style_at_entry="DAY", mfe_r=1.2, lean=ForecastLean.ADD, bars_held=0,
    )
    assert should_promote_to_swing(
        style_at_entry="DAY", mfe_r=1.2, lean=ForecastLean.ADD, bars_held=2,
    )
    assert not should_promote_to_swing(
        style_at_entry="DAY", mfe_r=0.5, lean=ForecastLean.ADD, bars_held=0,
    )
    assert not should_promote_to_swing(
        style_at_entry="SWING", mfe_r=1.2, lean=ForecastLean.ADD, bars_held=0,
    )
    assert not should_promote_to_swing(
        style_at_entry="DAY", mfe_r=1.2, lean=ForecastLean.HOLD, bars_held=0,
    )
    # bars_held 미배선(None) = fail-closed (유령 승격 금지)
    assert not should_promote_to_swing(
        style_at_entry="DAY", mfe_r=1.2, lean=ForecastLean.ADD, bars_held=None,
    )
    # min_bars_held=1 이면 진입일 차단(구 거동 재현)
    assert not should_promote_to_swing(
        style_at_entry="DAY", mfe_r=1.2, lean=ForecastLean.ADD, bars_held=0,
        min_bars_held=1,
    )


def _pos(**over) -> Position:
    base = {
        "run_id": "t", "symbol": "005930", "entry_price": 100.0, "initial_stop": 90.0,
        "per_share_risk": 10.0, "qty_initial": 100, "qty_open": 100,
        "current_stop": 90.0, "high_water_price": 100.0, "state": PositionState.INITIAL_RISK,
        "structure_lo": 98.0, "style_at_entry": "DAY",
    }
    base.update(over)
    return Position(**base)


def _pm(**over) -> PositionManager:
    base = {
        "winner_conviction_modulated": True,
        "pyramid_conviction_gated": False,
        "pyramid_max_adds": 0,
        "structure_lo_raise_enabled": False,
        "reverse_signal_enabled": True,
        "dynamic_tp_enabled": True,
        "promote_to_swing_enabled": True,
        "arm_r": 0.35,
    }
    base.update(over)
    return PositionManager(ManageParams(**base))


def test_manage_reverse_signal_exits_loser():
    # price under structure_lo, low mfe, EXIT lean via weak axes
    pos = _pos(high_water_price=100.5)  # mfe 0.05R
    ctx = ManageContext(
        last_price=97.0, data_ok=True,
        rvol=0.3, rsi=25.0, vwap=102.0, day_high=101.0, day_low=96.0,
    )
    res = _pm().manage(pos, ctx)
    assert res.action is PositionAction.FULL_EXIT
    assert res.reason == "reverse_signal"


def test_manage_reverse_skips_winner():
    pos = _pos(high_water_price=115.0)  # mfe 1.5R winner
    ctx = ManageContext(
        last_price=97.0, data_ok=True,  # under structure but was winner
        rvol=0.3, rsi=25.0, vwap=102.0, day_high=116.0, day_low=96.0,
    )
    res = _pm().manage(pos, ctx)
    assert res.reason != "reverse_signal"


def test_manage_promote_to_swing():
    # already BE-armed stop → arm 분기 no-op · TP1 미만 · ADD lean · 당일 bars_held=0
    pos = _pos(
        high_water_price=115.0, style_at_entry="DAY", current_stop=100.0,
        strategy_id="S01_orb",
    )
    ctx = ManageContext(
        last_price=105.0, data_ok=True, bars_held=0,
        rvol=3.0, rsi=75.0, vwap=102.0, day_high=116.0, day_low=100.0,
    )
    res = _pm(promote_min_mfe_r=1.0, giveback_frac=0.9, structure_lo_raise_enabled=False).manage(
        pos, ctx,
    )
    assert res.action is PositionAction.PROMOTE_TO_SWING
    assert res.new_style == "SWING"
    assert res.new_strategy_id == "S04_swing_breakout"
    assert res.exit_qty == 0
