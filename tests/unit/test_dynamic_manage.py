"""#6 역신호 · #16/#17 동적 TP — 순수 + manage 배선(STR-3: DAY→SWING 승격 경로 폐기)."""
from __future__ import annotations

from stockbot.position.dynamic_manage import (
    modulate_tp_ladder,
    should_reverse_signal_exit,
)
from stockbot.position.exit_forecast import ForecastLean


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








