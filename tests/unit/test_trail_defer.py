"""#8 트레일 조임/보류 — pure + RUNNER manage 배선."""
from __future__ import annotations

from stockbot.position.exit_forecast import ForecastLean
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




