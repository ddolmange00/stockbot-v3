"""주봉 스윙 지지/저항 레벨(멀티TF 레벨 맵 L-1) 테스트.

분기표: 정상 산출(현재가 아래 swing-low=support·위 swing-high=resistance) · honest-None(price 무효·
손상 봉·주봉<min_weeks·스윙 전무) · 부분 방출(한쪽만) · look-ahead(진행중 주 드롭·확정 스윙만) ·
env 검증(WeeklyLevelParams). 순수·결정론.
"""
from __future__ import annotations

import math
import types
from datetime import date, timedelta

import pytest

from stockbot.structure.producers.weekly_levels import (
    WeeklyLevelParams,
    compute_weekly_levels,
)


def _bar(d: str, o: float, h: float, low: float, c: float, v: float = 100000.0):
    return types.SimpleNamespace(date=d, open=o, high=h, low=low, close=c, volume=v)


def _series(closes: list[float], *, start: date = date(2025, 1, 1)):
    """일 단위 캘린더 봉(주말 포함 — ISO week 그룹핑은 aggregate_weekly가 담당)."""
    bars = []
    for i, c in enumerate(closes):
        o = closes[i - 1] if i else c
        hi = max(o, c) + 30.0
        lo = min(o, c) - 30.0
        bars.append(_bar((start + timedelta(days=i)).strftime("%Y%m%d"), o, hi, lo, c))
    return bars


def _oscillating(n: int, base: float, amp: float, drift: float):
    """swing high/low 를 만드는 진동+드리프트 종가 시퀀스."""
    return [base + drift * i + amp * math.sin(i / 7.0) for i in range(n)]


def test_emits_support_and_resistance_in_range():
    # 진동 시퀀스 → 여러 주봉 swing-high/low. price 를 중간값으로 두면 양방향 레벨.
    closes = _oscillating(220, base=10000.0, amp=600.0, drift=3.0)
    bars = _series(closes)
    mid = (max(closes) + min(closes)) / 2.0
    r = compute_weekly_levels(bars, price=mid)
    assert r is not None
    assert r.n_weeks >= 20
    if r.support is not None:
        assert r.support < mid
    if r.resistance is not None:
        assert r.resistance > mid
    assert (r.support is not None) or (r.resistance is not None)


def test_support_below_resistance_above():
    closes = _oscillating(260, base=10000.0, amp=800.0, drift=0.0)
    bars = _series(closes)
    mid = (max(closes) + min(closes)) / 2.0
    r = compute_weekly_levels(bars, price=mid)
    assert r is not None
    if r.support is not None:
        assert r.support < mid
    if r.resistance is not None:
        assert r.resistance > mid


def test_none_when_too_few_weeks():
    closes = _oscillating(60, base=10000.0, amp=400.0, drift=2.0)  # ~8 weeks < 20
    bars = _series(closes)
    assert compute_weekly_levels(bars, price=10000.0) is None


def test_none_on_invalid_price():
    bars = _series(_oscillating(220, 10000.0, 600.0, 2.0))
    for bad in (0.0, -1.0, float("nan"), float("inf")):
        assert compute_weekly_levels(bars, price=bad) is None
    assert compute_weekly_levels(bars, price=True) is None  # bool 거부


def test_none_on_corrupt_bar():
    bars = _series(_oscillating(220, 10000.0, 600.0, 2.0))
    bars[100].high = float("nan")  # 손상 봉 → bars_finite_valid 실패
    assert compute_weekly_levels(bars, price=10000.0) is None


def test_partial_only_support_in_pure_uptrend():
    # 단조 상승 → 현재가 위 주봉 swing-high 없음 → resistance=None, support 는 가능.
    closes = [10000.0 + 20.0 * i + 300.0 * math.sin(i / 6.0) for i in range(240)]
    bars = _series(closes)
    px = closes[-1] + 500.0  # 현재가를 최근 고점 위로 → 위 저항 없음
    r = compute_weekly_levels(bars, price=px)
    assert r is not None
    assert r.resistance is None


def test_look_ahead_current_week_dropped():
    # 마지막 in-progress 주가 드롭되는지: 마지막 봉이 극단이어도 레벨에 반영 안 됨.
    closes = _oscillating(220, 10000.0, 600.0, 2.0)
    bars = _series(closes)
    r_base = compute_weekly_levels(bars, price=11000.0)
    # 마지막 봉을 거대한 스파이크로 바꿔도(같은 ISO주=드롭 대상) 결과 동일.
    bars_spike = list(bars)
    last = bars_spike[-1]
    bars_spike[-1] = _bar(last.date, last.open, last.high + 99999.0, last.low, last.close + 99999.0)
    r_spike = compute_weekly_levels(bars_spike, price=11000.0)
    assert (r_base is None) == (r_spike is None)
    if r_base is not None and r_spike is not None:
        assert r_base.support == r_spike.support
        assert r_base.resistance == r_spike.resistance


def test_params_reject_non_positive():
    with pytest.raises(ValueError):
        WeeklyLevelParams(swing_n=0)
    with pytest.raises(ValueError):
        WeeklyLevelParams(min_weeks=0)
    with pytest.raises(ValueError):
        WeeklyLevelParams(swing_n=True)  # bool 거부


def test_deterministic():
    bars = _series(_oscillating(230, 10000.0, 700.0, 1.5))
    r1 = compute_weekly_levels(bars, price=10500.0)
    r2 = compute_weekly_levels(bars, price=10500.0)
    assert r1 == r2
