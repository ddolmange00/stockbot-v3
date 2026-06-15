"""매물대(overhead supply / daily-OHLCV imputed VAP) 디텍터 테스트.

분기표: HEAVY(현재가 위 두꺼운 매물 가까움)·LIGHT(얇거나 멂)·CLEAR(머리 위 매물 없음) +
honest-None(봉 부족·손상·비유한 price/atr·무범위) + measure-first 불변(순수·결정론).
"""
from __future__ import annotations

import math
import types

import pytest

from v3_discord.scanner.specialists.overhead_supply import (
    OVERHEAD_SUPPLY_CLEAR,
    OVERHEAD_SUPPLY_HEAVY,
    OVERHEAD_SUPPLY_LIGHT,
    OverheadSupplyParams,
    compute_overhead_supply,
)


def _bar(lo, hi, vol, *, close=None):
    c = close if close is not None else (lo + hi) / 2.0
    return types.SimpleNamespace(date="2026-01-01", open=c, high=hi, low=lo, close=c, volume=vol)


def _bars(spec, n_each):
    """spec=[(lo,hi,vol),...] 각 n_each회 반복 → 일봉 리스트."""
    out = []
    for lo, hi, vol in spec:
        out.extend(_bar(lo, hi, vol) for _ in range(n_each))
    return out


# --------------------------------------------------------------------------- #
# honest-None
# --------------------------------------------------------------------------- #
def test_too_few_bars_none():
    bars = _bars([(99, 101, 100)], 10)  # 10 < min_bars 60
    assert compute_overhead_supply(bars, price=100.0, atr=2.0) is None


def test_corrupt_bar_none():
    bars = _bars([(99, 101, 100)], 60)
    bars.append(types.SimpleNamespace(date="x", open=100, high=90, low=110, close=100, volume=100))  # high<low
    assert compute_overhead_supply(bars, price=100.0, atr=2.0) is None


@pytest.mark.parametrize("price,atr", [(math.nan, 2.0), (0.0, 2.0), (100.0, math.nan), (100.0, 0.0)])
def test_nonfinite_price_or_atr_none(price, atr):
    bars = _bars([(99, 101, 100)], 60)
    assert compute_overhead_supply(bars, price=price, atr=atr) is None


def test_no_price_range_none():
    # 전 봉이 동일 단일가 → range_hi == range_lo → None
    bars = _bars([(100.0, 100.0, 100)], 60)
    assert compute_overhead_supply(bars, price=99.0, atr=2.0) is None


# --------------------------------------------------------------------------- #
# HEAVY — 현재가 바로 위 두꺼운 매물벽
# --------------------------------------------------------------------------- #
def test_heavy_thick_supply_near_above():
    # 현재가 100, atr 2(bin_width=1). 매물 대부분 [101,103](가까운 위), 소량 [99,100](아래).
    bars = _bars([(101.0, 103.0, 1000)], 40) + _bars([(99.0, 100.0, 100)], 20)
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None
    assert r.bucket == OVERHEAD_SUPPLY_HEAVY
    assert r.zone_lo is not None and r.zone_lo >= 100.0  # 천장은 현재가 위
    assert r.zone_strength is not None and r.zone_strength > 0.5
    assert r.dist_atr is not None and r.dist_atr <= 1.0


# --------------------------------------------------------------------------- #
# LIGHT — 매물이 멀거나(거리) 얇음(strength)
# --------------------------------------------------------------------------- #
def test_light_supply_far_above():
    # 매물 [120,122](현재가 100 위 멀리), atr 2 → dist=(120-100)/2=10 ATR > 1 → LIGHT
    bars = _bars([(120.0, 122.0, 1000)], 40) + _bars([(99.0, 100.0, 100)], 20)
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None
    assert r.bucket == OVERHEAD_SUPPLY_LIGHT
    assert r.dist_atr is not None and r.dist_atr > 1.0


def test_supply_wall_directly_above_not_false_clear():
    """Codex MAJOR 회귀: 현재가 바로 아래 대량거래가 바로 위 매물벽을 가려 false CLEAR 되면 안 됨.
    [99,100] 대량 + [100,102] 매물·price=100 → 위 매물 인식(non-CLEAR), zone은 현재가 위."""
    bars = _bars([(100.0, 102.0, 800)], 40) + _bars([(99.0, 100.0, 1000)], 25)
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None
    assert r.bucket != OVERHEAD_SUPPLY_CLEAR
    assert r.zone_lo is not None and r.zone_lo >= 100.0


def test_single_session_spike_not_heavy():
    """Codex MEDIUM: 단일 봉 이상거래(1-session zone)는 HEAVY 격하(min_zone_sessions=3 미달)."""
    bars = _bars([(101.0, 104.0, 100)], 60)            # 위에 얇게 퍼진 매물
    bars.append(_bar(105.0, 105.0, 1_000_000))         # 단일 spike(high==low·거대 vol)
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None
    assert r.bucket != OVERHEAD_SUPPLY_HEAVY


def test_boundary_touch_bars_not_counted_as_sessions():
    """Codex 재확인: zone 경계만 닿는(overlap 0) 봉은 세션 미집계 → 단일 대량봉이 HEAVY 안 됨.
    [100,101] 단일 대량봉 + [99,100] 59봉(high==zone_lo 경계 touch만)·price=100 → not HEAVY."""
    bars = [_bar(100.0, 101.0, 1_000_000), *_bars([(99.0, 100.0, 500)], 59)]
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None
    assert r.bucket != OVERHEAD_SUPPLY_HEAVY


def test_params_reject_heavy_strength_gt_one():
    with pytest.raises(ValueError):
        OverheadSupplyParams(heavy_strength=1.5)


def test_params_reject_min_zone_sessions_float():
    with pytest.raises(ValueError):
        OverheadSupplyParams(min_zone_sessions=1.5)  # type: ignore[arg-type]


# --------------------------------------------------------------------------- #
# CLEAR — 머리 위 유의 매물 없음
# --------------------------------------------------------------------------- #
def test_clear_price_above_all():
    # 현재가 110 이 윈도우 전체 위(매물 [90,95]) → overhead 0 → CLEAR
    bars = _bars([(90.0, 95.0, 1000)], 60)
    r = compute_overhead_supply(bars, price=110.0, atr=2.0)
    assert r is not None
    assert r.bucket == OVERHEAD_SUPPLY_CLEAR
    assert r.zone_lo is None and r.zone_strength is None and r.dist_atr is None


def test_clear_no_prominent_peak_above():
    # 현재가 위 거래량이 두껍지 않고 균등하게 얇게 퍼짐 → prominence-peak 없음 → CLEAR
    spec = [(100.0 + i, 101.0 + i, 100) for i in range(20)]  # [100,120] 균등 얇게
    bars = _bars(spec, 4)  # 80봉
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None
    assert r.bucket == OVERHEAD_SUPPLY_CLEAR


# --------------------------------------------------------------------------- #
# single-price 봉(high==low) — div-by-zero 회피
# --------------------------------------------------------------------------- #
def test_single_price_bars_handled():
    # high==low 단일가 봉 다수 + 범위 형성용 봉 → 크래시 없이 산출
    bars = _bars([(105.0, 105.0, 1000)], 40) + _bars([(99.0, 101.0, 100)], 20)
    r = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert r is not None  # 단일가 봉을 close bin에 전량 배분(크래시 없음)


# --------------------------------------------------------------------------- #
# 결정론·params
# --------------------------------------------------------------------------- #
def test_deterministic_pure():
    bars = _bars([(101.0, 103.0, 1000)], 40) + _bars([(99.0, 100.0, 100)], 20)
    a = compute_overhead_supply(bars, price=100.0, atr=2.0)
    b = compute_overhead_supply(bars, price=100.0, atr=2.0)
    assert a == b


@pytest.mark.parametrize("bad", [-1.0, 0.0, math.nan, math.inf])
def test_params_reject_invalid(bad):
    with pytest.raises(ValueError):
        OverheadSupplyParams(heavy_strength=bad)


def test_params_reject_bool():
    with pytest.raises(ValueError):
        OverheadSupplyParams(bin_atr_mult=True)  # type: ignore[arg-type]


def test_params_lookback_lt_minbars_rejected():
    with pytest.raises(ValueError):
        OverheadSupplyParams(lookback_days=30, min_bars=60)


def test_custom_heavy_threshold_flips_bucket():
    # 같은 매물이라도 heavy_strength 임계를 1.0(불가능)로 올리면 HEAVY 탈락 → LIGHT
    bars = _bars([(101.0, 103.0, 1000)], 40) + _bars([(99.0, 100.0, 100)], 20)
    params = OverheadSupplyParams(heavy_strength=0.99, heavy_dist_atr=1.0)
    r = compute_overhead_supply(bars, price=100.0, atr=2.0, params=params)
    assert r is not None and r.bucket == OVERHEAD_SUPPLY_LIGHT  # strength<0.99
