"""피보나치 되돌림/확장 지지·저항 레벨(멀티TF 레벨 맵 L-3) 테스트.

분기표: 정상 산출(임펄스→되돌림 support·확장 resistance) · 진폭 게이트(<min_impulse_atr → None) ·
honest-None(price/atr 무효·손상·임펄스 미형성) · look-ahead(확정 스윙만) · env 검증. 순수·결정론.
"""
from __future__ import annotations

import types
from datetime import date, timedelta

import pytest

from stockbot.market_data.indicators.daily_indicators import wilder_atr
from stockbot.structure.producers.fibonacci_levels import (
    FibLevelParams,
    compute_fibonacci_levels,
)


def _bar(d: str, o: float, h: float, low: float, c: float):
    return types.SimpleNamespace(date=d, open=o, high=h, low=low, close=c, volume=100000.0)


def _series(closes: list[float]):
    bars = []
    start = date(2025, 1, 1)
    for i, c in enumerate(closes):
        o = closes[i - 1] if i else c
        hi = max(o, c) + 30.0
        lo = min(o, c) - 30.0
        bars.append(_bar((start + timedelta(days=i)).strftime("%Y%m%d"), o, hi, lo, c))
    return bars


def _impulse_then_pullback():
    """flat 베이스(swing-low) → 강한 임펄스 상승(swing-high) → 되돌림(price 중간)."""
    seq: list[float] = []
    p = 10000.0
    for i in range(60):   # 진동 flat → 베이스 저점 확정
        seq.append(p)
        p += 5 if i % 2 else -5
    for _ in range(40):   # 임펄스 상승 → 고점 확정
        seq.append(p)
        p += 60
    for _ in range(15):   # 되돌림 → 현재가가 fib 사이
        seq.append(p)
        p -= 45
    return seq


def test_emits_retracement_support_and_extension_resistance():
    bars = _series(_impulse_then_pullback())
    px = bars[-1].close
    atr = wilder_atr(bars, 14)
    r = compute_fibonacci_levels(bars, price=px, atr=atr)
    assert r is not None
    assert r.swing_low < r.swing_high
    if r.support is not None:
        assert r.support < px          # 되돌림 지지는 현재가 아래
    if r.resistance is not None:
        assert r.resistance > px       # 되돌림/확장 저항은 현재가 위
    assert r.all_levels                # 산출 레벨 존재


def test_none_when_impulse_too_small():
    # 사소한 진폭 임펄스: min_impulse_atr 를 크게 하면 게이트 미달 → None.
    bars = _series(_impulse_then_pullback())
    px = bars[-1].close
    atr = wilder_atr(bars, 14)
    r = compute_fibonacci_levels(bars, price=px, atr=atr,
                                 params=FibLevelParams(min_impulse_atr=1000.0))
    assert r is None


def test_none_when_no_impulse():
    # 단조 하락 → 상승 임펄스(low→high) 없음.
    bars = _series([10000.0 - 30.0 * i for i in range(120)])
    atr = wilder_atr(bars, 14)
    r = compute_fibonacci_levels(bars, price=bars[-1].close, atr=atr)
    assert r is None


def test_none_on_invalid_price_or_atr():
    bars = _series(_impulse_then_pullback())
    for bad in (0.0, -1.0, float("nan"), float("inf")):
        assert compute_fibonacci_levels(bars, price=bad, atr=50.0) is None
        assert compute_fibonacci_levels(bars, price=10000.0, atr=bad) is None


def test_none_on_corrupt_bar():
    bars = _series(_impulse_then_pullback())
    bars[80].low = float("nan")
    assert compute_fibonacci_levels(bars, price=bars[-1].close, atr=50.0) is None


def test_look_ahead_last_bar_not_a_pivot():
    # 마지막 봉을 극단 스파이크로 만들어도(trailing active leg = 미확정) 임펄스 스윙은 불변.
    bars = _series(_impulse_then_pullback())
    px = bars[-1].close
    atr = wilder_atr(bars, 14)
    r_base = compute_fibonacci_levels(bars, price=px, atr=atr)
    bars2 = list(bars)
    last = bars2[-1]
    bars2[-1] = _bar(last.date, last.open, last.high + 5000.0, last.low, last.close)
    r2 = compute_fibonacci_levels(bars2, price=px, atr=atr)
    assert (r_base is None) == (r2 is None)
    if r_base is not None and r2 is not None:
        assert r_base.swing_high == r2.swing_high  # 마지막 봉 극값이 임펄스 끝을 오염 안 함
        assert r_base.swing_low == r2.swing_low


def test_params_validation():
    with pytest.raises(ValueError):
        FibLevelParams(retracements=())
    with pytest.raises(ValueError):
        FibLevelParams(retracements=(0.382, 0.0))
    with pytest.raises(ValueError):
        FibLevelParams(min_impulse_atr=0.0)
    with pytest.raises(ValueError):
        FibLevelParams(extensions=(float("inf"),))


def test_deterministic():
    bars = _series(_impulse_then_pullback())
    atr = wilder_atr(bars, 14)
    r1 = compute_fibonacci_levels(bars, price=bars[-1].close, atr=atr)
    r2 = compute_fibonacci_levels(bars, price=bars[-1].close, atr=atr)
    assert r1 == r2
