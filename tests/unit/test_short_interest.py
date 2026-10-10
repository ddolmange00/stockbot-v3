"""공매도 잔고 시그널 테스트 (Phase 1-B P2).

분기 테이블(원칙 H):
- 빈/단일 → honest-None
- 잔고 비중 급감(커버) → cover_drop+ · cover_meets
- 잔고 비중 급증 → surge_risk
- flat → 둘 다 아님
- prior<=0 / 비유한 → rel None
- lookback > 보유일 → honest-None(가장 오래된 것과 비교하지 않음, 2026-10-10)
- params 임계 보정 + 검증
- balance_qty 전달/NaN→None
"""
from __future__ import annotations

import math

import pytest

from stockbot.strategies.signals.flow_signals.short_interest import (
    ShortBalanceDay,
    ShortInterestParams,
    compute_short_signal,
)


def _d(date: str, ratio: float, qty: float = 0.0) -> ShortBalanceDay:
    return ShortBalanceDay(date=date, short_ratio_pct=ratio, balance_qty=qty)


def test_empty_all_none():
    sig = compute_short_signal([])
    assert sig.current_ratio_pct is None
    assert sig.rel_change is None
    assert sig.cover_drop is None
    assert sig.cover_meets is False
    assert sig.surge_risk is False
    assert sig.latest_balance_qty is None


def test_single_day_current_set_rel_none():
    sig = compute_short_signal([_d("20250523", 2.0, 1000.0)])
    assert sig.current_ratio_pct == 2.0
    assert sig.prior_ratio_pct is None
    assert sig.rel_change is None
    assert sig.latest_balance_qty == 1000.0


def test_cover_drop_meets_threshold():
    # 비중 5.0 → 3.0 (lookback 5): cover_drop=(5-3)/5=0.40 >= 0.30
    days = [
        _d("20250516", 5.0),
        _d("20250519", 4.5),
        _d("20250520", 4.0),
        _d("20250521", 3.5),
        _d("20250522", 3.2),
        _d("20250523", 3.0),
    ]
    sig = compute_short_signal(days)
    assert sig.prior_ratio_pct == 5.0
    assert sig.current_ratio_pct == 3.0
    assert sig.cover_drop == pytest.approx(0.40)
    assert sig.rel_change == pytest.approx(-0.40)
    assert sig.cover_meets is True
    assert sig.surge_risk is False


def test_surge_risk_on_rising_short():
    # 비중 2.0 → 3.0 (lookback 5): rel_change=(3-2)/2=0.50 >= 0.30
    days = [
        _d("20250516", 2.0),
        _d("20250519", 2.2),
        _d("20250520", 2.5),
        _d("20250521", 2.7),
        _d("20250522", 2.9),
        _d("20250523", 3.0),
    ]
    sig = compute_short_signal(days)
    assert sig.rel_change == pytest.approx(0.50)
    assert sig.surge_risk is True
    assert sig.cover_meets is False
    assert sig.cover_drop == pytest.approx(-0.50)


def test_flat_neither():
    days = [_d("20250522", 3.0), _d("20250523", 3.0)]
    sig = compute_short_signal(days, ShortInterestParams(lookback_days=1))
    assert sig.rel_change == 0.0
    assert sig.cover_meets is False
    assert sig.surge_risk is False


def test_prior_zero_rel_none():
    days = [_d("20250522", 0.0), _d("20250523", 3.0)]
    sig = compute_short_signal(days, ShortInterestParams(lookback_days=1))
    assert sig.current_ratio_pct == 3.0
    assert sig.prior_ratio_pct == 0.0  # 0.0 은 유한값이라 정직 노출
    assert sig.rel_change is None  # prior<=0 → 나눗셈 불가
    assert sig.cover_meets is False


def test_non_finite_current_ratio_none():
    days = [_d("20250522", 3.0), _d("20250523", float("nan"))]
    sig = compute_short_signal(days)
    assert sig.current_ratio_pct is None
    assert sig.rel_change is None


def test_lookback_exceeds_available_is_undecided():
    # lookback 5 지만 3일만 보유 → 가장 오래된 것과 비교하지 않는다(대표님 2026-10-10, 정직 None)
    days = [_d("20250521", 4.0), _d("20250522", 3.5), _d("20250523", 2.0)]
    sig = compute_short_signal(days)  # default lookback 5
    assert sig.current_ratio_pct == 2.0
    assert sig.prior_ratio_pct is None
    assert sig.rel_change is None
    assert sig.cover_meets is False
    assert sig.data_as_of == "20250523"


def test_balance_qty_nan_to_none():
    days = [
        _d("20250522", 3.0, 0.0),
        ShortBalanceDay("20250523", 2.0, float("nan")),
    ]
    sig = compute_short_signal(days, ShortInterestParams(lookback_days=1))
    assert sig.latest_balance_qty is None


def test_custom_threshold():
    days = [_d("20250522", 4.0), _d("20250523", 3.6)]
    # cover_drop=(4-3.6)/4=0.10. 기본 0.30 미달, 0.05 임계면 충족
    sig_default = compute_short_signal(days, ShortInterestParams(lookback_days=1))
    assert sig_default.cover_meets is False
    sig_loose = compute_short_signal(
        days, ShortInterestParams(lookback_days=1, cover_drop_threshold=0.05)
    )
    assert sig_loose.cover_meets is True


def test_params_validation():
    with pytest.raises(ValueError):
        ShortInterestParams(lookback_days=0)
    with pytest.raises(ValueError):
        ShortInterestParams(cover_drop_threshold=0.0)
    with pytest.raises(ValueError):
        ShortInterestParams(surge_threshold=-1.0)


def test_rel_change_finite_when_computed():
    days = [_d("20250522", 4.0), _d("20250523", 3.0)]
    sig = compute_short_signal(days, ShortInterestParams(lookback_days=1))
    assert sig.rel_change is not None and math.isfinite(sig.rel_change)
