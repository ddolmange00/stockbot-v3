"""Hand-checkable SH-7.4 promotion metric examples."""
from __future__ import annotations

import pytest

from stockbot.learning.measurement.promotion_metrics import (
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


# --- quant-review S1: 대낙폭이 None 으로 사라지지 않는다(직접 additive 스캔) ---

def test_mdd_large_additive_drawdown_not_none():
    # 구 exp/log 변환은 ~37R 초과서 None·~20R부터 정밀도 손실. 직접 스캔은 정확·무한.
    assert net_r_drawdown_metrics([-40.0]).observed_max_drawdown_r == pytest.approx(40.0)
    assert net_r_drawdown_metrics([-300.0]).observed_max_drawdown_r == pytest.approx(300.0)
    # 원점(0R)에서 시작 — 전량 손실이면 0 에서 낙폭
    assert net_r_drawdown_metrics([5.0, -50.0]).observed_max_drawdown_r == pytest.approx(50.0)
    assert net_r_drawdown_metrics([-30.0]).observed_max_drawdown_r == pytest.approx(30.0)  # 구=29.9998


# --- quant-review S2: 작은 n·q 에서 음수 대신 honest-None ---

def test_losing_streak_small_nq_is_none_not_negative():
    assert losing_streak_expectation(0.04, 1) is None      # 구 E=-65.21
    assert losing_streak_expectation(0.01, 3) is None      # 구 E=-291.97
    assert losing_streak_expectation(0.4, 1) is None       # 구 E=-1.16
    # 승격 범위(n=155-619)는 무영향 — 정상값 유지
    r = losing_streak_expectation(0.4, 100)
    assert r is not None and r.expected_streak > 0 and r.x95 > 0


# --- quant-review S3: breakeven(0R) 을 손실로 세지 않는다(streak 와 정합) ---

def test_aggregator_breakeven_excluded_and_gsw_consistent():
    result = promotion_metrics([1.0, 0.0, 0.0, 0.0, -1.0, -1.0])  # 승1·breakeven3·손실2
    assert result["win_rate"] == pytest.approx(1 / 3)             # wins/(wins+losses), breakeven 제외
    assert result["losing_streak"]["observed_max_losing_streak"] == 2   # [-1,-1] run(0 이 끊음)
    # GSW p=P(v<0)=2/6 이어야 정합: q=non_loss=4/6 → losing_streak_expectation(4/6, 6) 과 동일
    expected = losing_streak_expectation(4 / 6, 6)
    if expected is not None:
        assert result["losing_streak"]["x95"] == pytest.approx(expected.x95)
