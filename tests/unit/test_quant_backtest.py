"""backtest labeling + net-of-cost aggregation (T3/AB-0001 substrate)."""
from __future__ import annotations

import pytest

from common.quant.backtest import (
    SignalPath,
    label_signal,
    run_backtest,
)
from common.quant.cost_model import KrCostModel
from common.quant.triple_barrier import Barriers, TouchLabel

ZERO_COST = KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0)


def _b(upper=5.0, lower=-3.0, max_bars=10):
    return Barriers(upper_pct=upper, lower_pct=lower, max_bars=max_bars)


def test_upper_touch_is_net_win_after_cost():
    p = SignalPath(100.0, highs=[106], lows=[104], closes=[105])
    ls = label_signal(p, _b())  # default KR cost ~0.31
    assert ls.outcome.label is TouchLabel.UPPER
    assert ls.net_return_pct == pytest.approx(5.0 - 0.31)
    assert ls.win is True
    assert ls.evaluable is True


def test_lower_touch_is_loss():
    p = SignalPath(100.0, highs=[101], lows=[96], closes=[97])
    ls = label_signal(p, _b())
    assert ls.outcome.label is TouchLabel.LOWER
    assert ls.net_return_pct == pytest.approx(-3.0 - 0.31)
    assert ls.win is False


def test_small_vertical_gross_gain_is_net_loss():
    # +0.2% gross vertical → net -0.11% after 0.31% cost → NOT a win (the anti-optimism point).
    p = SignalPath(100.0, highs=[101, 102], lows=[99, 99], closes=[100, 100.2])
    ls = label_signal(p, _b())
    assert ls.outcome.label is TouchLabel.VERTICAL
    assert ls.net_return_pct == pytest.approx(0.2 - 0.31)
    assert ls.win is False


def test_none_outcome_excluded_not_counted_as_loss():
    p = SignalPath(100.0, highs=[], lows=[], closes=[])
    ls = label_signal(p, _b())
    assert ls.evaluable is False
    assert ls.win is False
    assert ls.net_return_pct == 0.0


def test_zero_cost_preserves_gross():
    p = SignalPath(100.0, highs=[106], lows=[104], closes=[105])
    ls = label_signal(p, _b(), cost=ZERO_COST)
    assert ls.net_return_pct == pytest.approx(5.0)


def test_run_backtest_aggregates():
    signals = [
        SignalPath(100.0, highs=[106], lows=[104], closes=[105]),    # UPPER win
        SignalPath(100.0, highs=[101], lows=[96], closes=[97]),      # LOWER loss
        SignalPath(100.0, highs=[103], lows=[99], closes=[102]),     # VERTICAL +2% net win
        SignalPath(100.0, highs=[], lows=[], closes=[]),             # NONE (excluded)
    ]
    s = run_backtest(signals, _b(), cost=ZERO_COST)
    assert s.n == 4
    assert s.n_evaluable == 3
    assert s.wins == 2                       # UPPER + VERTICAL(+2%)
    assert s.win_rate == pytest.approx(2 / 3)
    assert s.total_net_return_pct == pytest.approx(5.0 - 3.0 + 2.0)
    assert s.avg_net_return_pct == pytest.approx((5.0 - 3.0 + 2.0) / 3)
    assert s.label_counts == {"upper": 1, "lower": 1, "vertical": 1, "none": 1}


def test_run_backtest_all_none_is_honest_empty():
    signals = [SignalPath(100.0, highs=[], lows=[], closes=[]) for _ in range(3)]
    s = run_backtest(signals, _b())
    assert s.n == 3
    assert s.n_evaluable == 0
    assert s.win_rate is None
    assert s.avg_net_return_pct is None
    assert s.total_net_return_pct == 0.0


def test_cost_makes_marginal_upper_still_win_but_smaller():
    # default cost 0.31 < 5% target, so UPPER stays a win; verify magnitude.
    s = run_backtest([SignalPath(100.0, highs=[106], lows=[104], closes=[105])], _b())
    assert s.wins == 1
    assert s.avg_net_return_pct == pytest.approx(5.0 - 0.31)


def test_to_dict_roundtrip_shape():
    s = run_backtest([SignalPath(100.0, highs=[106], lows=[104], closes=[105])], _b(), cost=ZERO_COST)
    d = s.to_dict()
    assert set(d) == {
        "n", "n_evaluable", "wins", "win_rate",
        "avg_net_return_pct", "total_net_return_pct", "label_counts",
    }
    assert d["label_counts"]["upper"] == 1
