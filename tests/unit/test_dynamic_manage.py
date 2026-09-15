"""#6 역신호 · #16/#17 동적 TP — 순수 + manage 배선(STR-3: DAY→SWING 승격 경로 폐기)."""
from __future__ import annotations

from stockbot.position.dynamic_manage import (
    modulate_tp_ladder,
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


def _pos(**over) -> Position:
    base = {
        "run_id": "t", "symbol": "005930", "entry_price": 100.0, "initial_stop": 90.0,
        "per_share_risk": 10.0, "qty_initial": 100, "qty_open": 100,
        "current_stop": 90.0, "high_water_price": 100.0, "state": PositionState.INITIAL_RISK,
        "structure_lo": 98.0, "style_at_entry": "SWING",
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
