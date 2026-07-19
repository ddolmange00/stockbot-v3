"""Hand-checkable SH-7.4 promotion metric examples."""
from __future__ import annotations

import pytest
from trade.learn.measurement.promotion_metrics import (
    cost_cushion,
    losing_streak_expectation,
    max_losing_streak,
    max_positive_trade_dominance,
    net_r_drawdown_metrics,
    pnl_concentration,
    promotion_metrics,
)

# 1. Losing streak -----------------------------------------------------------

def test_losing_streak_gsw_hand_computed_w04_n100():
    result = losing_streak_expectation(0.4, 100)
    assert result is not None
    # p=.6, q=.4:
    # E = ln(40)/ln(5/3) + .5772156649/ln(5/3) - .5
    # x95 = ln(40/ln(20/19))/ln(5/3)
    assert result.expected_streak == pytest.approx(7.8513726026)
    assert result.x95 == pytest.approx(13.0359057834)


def test_observed_losing_streak_zero_breaks_run():
    # Runs are [-1,-2] => 2, [-3] => 1, [-4,-5,-6] => 3.
    assert max_losing_streak([1, -1, -2, 0, -3, 2, -4, -5, -6]) == 3


def test_losing_streak_degenerate_win_rates_are_none():
    assert losing_streak_expectation(0.0, 100) is None
    assert losing_streak_expectation(1.0, 100) is None
    assert max_losing_streak([]) is None


# 2. Positive/negative HHI ---------------------------------------------------

def test_pnl_concentration_hand_computed():
    result = pnl_concentration([1, 2, 3, -1, -1, -2])

    # Positive weights = 1/6, 2/6, 3/6.
    # Σw² = 14/36 = 7/18.
    # h+ = (7/18 - 1/3)/(1 - 1/3) = 1/12.
    # effective N+ = 1/(7/18) = 18/7.
    assert result.positive_hhi == pytest.approx(1 / 12)
    assert result.effective_positive_n == pytest.approx(18 / 7)

    # Negative magnitudes = 1,1,2; weights = 1/4,1/4,1/2.
    # Σw² = 3/8; h- = (3/8 - 1/3)/(2/3) = 1/16.
    # effective N- = 8/3.
    assert result.negative_hhi == pytest.approx(1 / 16)
    assert result.effective_negative_n == pytest.approx(8 / 3)


def test_pnl_concentration_uniform_and_insufficient_sides():
    uniform = pnl_concentration([2, 2, 2])
    assert uniform.positive_hhi == pytest.approx(0.0)
    assert uniform.effective_positive_n == pytest.approx(3.0)
    assert uniform.negative_hhi is None

    insufficient = pnl_concentration([1, 2, -1, -2])
    assert insufficient.positive_hhi is None
    assert insufficient.negative_hhi is None


# 3. Maximum positive-trade dominance ---------------------------------------

def test_max_positive_trade_dominance_hand_computed():
    # largest positive / total positive = 3/(1+2+3) = 1/2.
    assert max_positive_trade_dominance([1, 2, 3, -100]) == pytest.approx(0.5)


def test_max_positive_trade_dominance_no_positive_and_single_positive():
    assert max_positive_trade_dominance([-1, 0, -2]) is None
    assert max_positive_trade_dominance([-1, 4, 0]) == pytest.approx(1.0)


# 4. Cost cushion ------------------------------------------------------------

def test_cost_cushion_hand_computed():
    # mean(|.33|,|-.66|,|0|) = .33 percentage points.
    # .33 / .33 default round trip = 1.0.
    assert cost_cushion([0.33, -0.66, 0.0]) == pytest.approx(1.0)


def test_cost_cushion_missing_or_empty_is_none():
    assert cost_cushion(None) is None
    assert cost_cushion([]) is None


# 5. Net-R MDD ---------------------------------------------------------------

def test_net_r_drawdown_hand_computed():
    # Cumulative curve including origin:
    # [0, 1, .5, -.5, 1.5, 1.25].
    # Deepest peak-to-trough = 1 -> -.5 = 1.5R.
    # sample stdev([1,-.5,-1,2,-.25]) = sqrt(1.5) = 1.2247448714.
    # E[MDD] = 1.2533 * sqrt(1.5) * sqrt(5) = 3.4323034066R.
    result = net_r_drawdown_metrics([1, -0.5, -1, 2, -0.25])
    assert result.observed_max_drawdown_r == pytest.approx(1.5)
    assert result.sample_stdev_r == pytest.approx(1.2247448714)
    assert result.expected_max_drawdown_r == pytest.approx(3.4323034066)
    assert result.observed_to_expected == pytest.approx(0.4370243018)


def test_net_r_drawdown_zero_variance_has_no_ratio():
    result = net_r_drawdown_metrics([1, 1])
    assert result.observed_max_drawdown_r == pytest.approx(0.0)
    assert result.expected_max_drawdown_r == pytest.approx(0.0)
    assert result.observed_to_expected is None


def test_aggregator_is_measure_only_and_honest_on_empty():
    result = promotion_metrics([])
    assert result["n"] == 0
    assert result["win_rate"] is None
    assert result["losing_streak"]["observed_max_losing_streak"] is None
    assert result["max_positive_trade_dominance"] is None
    assert result["cost_cushion"] is None
    assert result["net_r_drawdown"]["observed_max_drawdown_r"] is None
    assert not ({"passed", "failed", "verdict", "tier"} & set(result))


def test_aggregator_rejects_misaligned_gross_inputs():
    with pytest.raises(ValueError, match="one-to-one"):
        promotion_metrics([1.0, -1.0], gross_return_pcts=[0.5])
