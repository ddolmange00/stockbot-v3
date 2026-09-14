"""신용잔고 급감 시그널 순수 함수 (V2 kr_credit_balance_drop 포팅) — known-value 테스트."""
from __future__ import annotations

import math

import pytest

from stockbot.strategies.signals.flow_signals.credit_balance import (
    CreditBalanceDay,
    CreditBalanceParams,
    compute_credit_balance_signal,
)


def _series(*balances: float) -> list[CreditBalanceDay]:
    """오름차순(오래된→최신) 시계열. date는 임의(판정 무관)."""
    return [CreditBalanceDay(date=f"2026060{i}", balance=b) for i, b in enumerate(balances)]


def test_empty_series_is_honest_none():
    sig = compute_credit_balance_signal([])
    assert sig.current_balance is None
    assert sig.prev_balance is None
    assert sig.drop_pct is None
    assert sig.drop_streak == 0
    assert sig.qualifies is False


def test_single_day_is_honest_none():
    sig = compute_credit_balance_signal(_series(100.0))
    assert sig.current_balance == 100.0
    assert sig.prev_balance is None
    assert sig.drop_pct is None
    assert sig.qualifies is False


def test_drop_pct_hand_computed():
    # prev=100, current=90 → drop_pct = (100-90)/100 = 0.10 (-10% 급감)
    sig = compute_credit_balance_signal(_series(100.0, 90.0))
    assert sig.current_balance == 90.0
    assert sig.prev_balance == 100.0
    assert sig.drop_pct == pytest.approx(0.10)
    assert sig.qualifies is True  # 0.10 >= default 0.05


def test_below_threshold_not_qualifying():
    # prev=100, current=97 → drop_pct = 0.03 < 0.05 → not qualifies
    sig = compute_credit_balance_signal(_series(100.0, 97.0))
    assert sig.drop_pct == pytest.approx(0.03)
    assert sig.qualifies is False


def test_balance_increase_is_negative_drop():
    # prev=100, current=110 → drop_pct = (100-110)/100 = -0.10 (증가) → not qualifies
    sig = compute_credit_balance_signal(_series(100.0, 110.0))
    assert sig.drop_pct == pytest.approx(-0.10)
    assert sig.qualifies is False


def test_drop_streak_counts_consecutive_declines():
    # 100 → 95 → 90 → 80: 최신부터 80<90, 90<95, 95<100 = 3 연속 감소
    sig = compute_credit_balance_signal(_series(100.0, 95.0, 90.0, 80.0))
    assert sig.drop_streak == 3


def test_drop_streak_breaks_on_increase():
    # 100 → 90 → 95 (최신): 95>90 이면 streak 0 (최신일이 감소 아님)
    sig = compute_credit_balance_signal(_series(100.0, 90.0, 95.0))
    assert sig.drop_streak == 0


def test_drop_streak_stops_at_first_increase():
    # 100 → 110 → 95 → 90 (최신): 90<95 (1), 95<110 (2), 110>100 → stop. streak=2
    sig = compute_credit_balance_signal(_series(100.0, 110.0, 95.0, 90.0))
    assert sig.drop_streak == 2


def test_non_finite_prev_is_honest_none():
    sig = compute_credit_balance_signal(_series(math.nan, 90.0))
    assert sig.drop_pct is None
    assert sig.qualifies is False


def test_zero_prev_is_honest_none():
    # prev=0 → 나눗셈 불가 → honest None (날조 금지)
    sig = compute_credit_balance_signal(_series(0.0, 90.0))
    assert sig.drop_pct is None
    assert sig.qualifies is False


def test_custom_params_threshold():
    p = CreditBalanceParams(min_drop_pct=0.15)
    # drop_pct 0.10 < 0.15 → not qualifies under stricter threshold
    sig = compute_credit_balance_signal(_series(100.0, 90.0), p)
    assert sig.drop_pct == pytest.approx(0.10)
    assert sig.qualifies is False


def test_params_reject_out_of_range():
    with pytest.raises(ValueError):
        CreditBalanceParams(min_drop_pct=0.0)
    with pytest.raises(ValueError):
        CreditBalanceParams(min_drop_pct=1.0)
    with pytest.raises(ValueError):
        CreditBalanceParams(streak_cap=0)
