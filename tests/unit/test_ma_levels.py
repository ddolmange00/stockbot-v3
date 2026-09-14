"""이동평균(MA) 동적 지지/저항 레벨(멀티TF 레벨 맵 L-2) 테스트.

분기표: 정상 산출(아래 최근접 MA=support·위=resistance) · 근접 게이트(원거리 MA 제외) · honest-None
(price/atr 무효·손상·근접 MA 전무) · 데이터 부족 MA 스킵 · env 검증. 순수·결정론.
"""
from __future__ import annotations

import math
import types

import pytest

from stockbot.structure.producers.ma_levels import (
    MaLevelParams,
    compute_ma_levels,
)


def _bar(c: float):
    return types.SimpleNamespace(date="d", open=c, high=c + 1.0, low=c - 1.0, close=c, volume=1000.0)


def _bars(closes: list[float]):
    return [_bar(c) for c in closes]


def test_support_below_resistance_above():
    # 200봉: 대부분 낮은 가격 → MA 들이 현재가 아래(support 후보), 마지막에 하락시켜 위 MA 생성.
    closes = [10000.0] * 200
    # 최근 5봉을 살짝 낮춰 price < ma20 (위 저항) & price > ma5? 명확히 만들기 위해 구성:
    # 전체 10000 평탄에서 마지막 봉만 조정하면 SMA 들이 ~10000. price 를 9950 으로 주면 모든 MA 가 위.
    r = compute_ma_levels(_bars(closes), price=9950.0, atr=50.0)
    assert r is not None
    # 모든 근접 MA(=10000)가 price 위 → resistance=10000, support=None
    assert r.resistance == pytest.approx(10000.0)
    assert r.support is None


def test_support_when_price_above_mas():
    closes = [10000.0] * 200
    r = compute_ma_levels(_bars(closes), price=10050.0, atr=50.0)
    assert r is not None
    assert r.support == pytest.approx(10000.0)  # 모든 근접 MA 가 price 아래
    assert r.resistance is None


def test_proximity_gate_excludes_far_ma():
    # 강한 상승: ma5 는 price 근처(lag ~2.5봉=75원), ma224 는 수천원 아래.
    # atr=200·max_dist=1.0 → gate=200원: ma5(75원 이내) 통과, ma224(수천원 밖) 제외.
    closes = [10000.0 + 30.0 * i for i in range(240)]
    price = closes[-1]
    atr = 200.0
    r = compute_ma_levels(_bars(closes), price=price, atr=atr,
                          params=MaLevelParams(max_dist_atr=1.0))
    assert r is not None
    # ma5 는 price 근처(통과), ma224 는 수천원 아래(gate 밖 → 제외)
    assert 224 not in r.near_periods
    assert 5 in r.near_periods


def test_none_when_no_near_ma():
    closes = [10000.0 + 30.0 * i for i in range(240)]
    price = closes[-1]
    # max_dist 매우 작게 → 어떤 MA 도 근접 아님(단 ma5 는 근접할 수 있어 아주 작은 atr·dist)
    r = compute_ma_levels(_bars(closes), price=price + 100000.0, atr=1.0,
                          params=MaLevelParams(max_dist_atr=0.5))
    assert r is None  # price 가 전 MA 에서 수만원 밖


def test_short_period_ma_skipped_not_fabricated():
    # 30봉만 → ma5/ma20 가능하나 ma60/120/224 는 None → 스킵(날조 아님).
    # price 는 MA(10000) 살짝 위 — 정확 일치는 strict 경계(F2)로 별도 테스트.
    closes = [10000.0] * 30
    r = compute_ma_levels(_bars(closes), price=10050.0, atr=50.0)
    assert r is not None
    assert all(p in (5, 20) for p in r.near_periods)


def test_exact_equality_excluded_both_sides():
    # 검수 F2: 평탄 시계열 price == 전 MA(정확 일치) → 지지도 저항도 아님(strict <,>) → None.
    closes = [10000.0] * 200
    assert compute_ma_levels(_bars(closes), price=10000.0, atr=50.0) is None


def test_none_on_invalid_price_or_atr():
    closes = [10000.0] * 200
    for bad in (0.0, -1.0, float("nan"), float("inf")):
        assert compute_ma_levels(_bars(closes), price=bad, atr=50.0) is None
        assert compute_ma_levels(_bars(closes), price=10000.0, atr=bad) is None


def test_none_on_corrupt_bar():
    closes = [10000.0] * 200
    bars = _bars(closes)
    bars[50] = types.SimpleNamespace(date="d", open=10000.0, high=float("nan"),
                                     low=9999.0, close=10000.0, volume=1000.0)
    assert compute_ma_levels(bars, price=10000.0, atr=50.0) is None


def test_params_validation():
    with pytest.raises(ValueError):
        MaLevelParams(periods=())
    with pytest.raises(ValueError):
        MaLevelParams(periods=(5, 0))
    with pytest.raises(ValueError):
        MaLevelParams(max_dist_atr=0.0)
    with pytest.raises(ValueError):
        MaLevelParams(max_dist_atr=float("inf"))


def test_deterministic():
    closes = [10000.0 + 5.0 * math.sin(i / 4.0) for i in range(200)]
    r1 = compute_ma_levels(_bars(closes), price=10000.0, atr=20.0)
    r2 = compute_ma_levels(_bars(closes), price=10000.0, atr=20.0)
    assert r1 == r2
