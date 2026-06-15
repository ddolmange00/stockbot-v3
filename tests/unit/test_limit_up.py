"""상한가 거리(KR ±30% 하드 천장) 디텍터 테스트.

분기표: NEAR(상한가 임박)/MID/FAR(여유) + honest-None(봉<2·손상·비유한·비표준 제한폭·dist<0) +
measure-first 불변(순수·결정론). base=bars[-2].close·price=인자(=bars[-1].close)·완료봉만.
"""
from __future__ import annotations

import math
import types

import pytest

from v3_discord.scanner.specialists.limit_up import (
    LIMIT_UP_FAR,
    LIMIT_UP_MID,
    LIMIT_UP_NEAR,
    LimitUpParams,
    compute_limit_up_distance,
)


def _bar(close):
    return types.SimpleNamespace(
        date="d", open=close, high=close * 1.001, low=close * 0.999, close=close, volume=1000.0
    )


def _bars(closes):
    return [_bar(c) for c in closes]


def _flat(prior_close, n=22):
    """직전종가 prior_close로 끝나는 평탄 history(close-to-close 0% → 비표준 게이트 통과)."""
    return _bars([prior_close] * n)


# --------------------------------------------------------------------------- #
# 버킷 (prior_close=100 → 상한가=130; dist=(130-price)/price)
# --------------------------------------------------------------------------- #
def test_near_close_to_limit():
    bars = _bars([100.0] * 20 + [100.0, 125.0])  # bars[-2]=100, bars[-1]=125(25% 이동, 표준)
    r = compute_limit_up_distance(bars, price=125.0)  # dist=(130-125)/125=0.04 ≤0.05
    assert r is not None
    assert r.bucket == LIMIT_UP_NEAR
    assert r.limit_up_price == 130.0
    assert r.dist_pct == pytest.approx(0.04)


def test_mid_distance():
    bars = _bars([100.0] * 20 + [100.0, 118.0])
    r = compute_limit_up_distance(bars, price=118.0)  # dist=(130-118)/118=0.1017
    assert r is not None and r.bucket == LIMIT_UP_MID


def test_far_room():
    bars = _bars([100.0] * 20 + [100.0, 110.0])
    r = compute_limit_up_distance(bars, price=110.0)  # dist=(130-110)/110=0.18 >0.15
    assert r is not None and r.bucket == LIMIT_UP_FAR


# --------------------------------------------------------------------------- #
# honest-None
# --------------------------------------------------------------------------- #
def test_too_few_bars_none():
    assert compute_limit_up_distance(_bars([100.0]), price=100.0) is None


def test_corrupt_bar_none():
    bars = _flat(100.0)
    bars[-1] = types.SimpleNamespace(date="x", open=100, high=90, low=110, close=100, volume=100)  # high<low
    assert compute_limit_up_distance(bars, price=100.0) is None


@pytest.mark.parametrize("price", [math.nan, 0.0, -1.0])
def test_nonfinite_price_none(price):
    assert compute_limit_up_distance(_flat(100.0), price=price) is None


# --------------------------------------------------------------------------- #
# 비표준 제한폭(ETF/ETN/신규상장) — None
# --------------------------------------------------------------------------- #
def test_nonstandard_close_jump_none():
    # 최근 봉 close-to-close 40% (>30.5%) = ±30% 제한 아님 → None
    bars = _bars([100.0] * 20 + [100.0, 140.0])
    assert compute_limit_up_distance(bars, price=140.0) is None


def test_price_above_limit_none():
    # price가 상한가(130) 위 = ±30% 초과 backstop → None (close-to-close는 평탄이라 게이트 통과)
    bars = _flat(100.0)  # 전부 100 → 비표준 게이트 통과
    assert compute_limit_up_distance(bars, price=135.0) is None  # dist<0


def test_at_limit_dist_zero_is_near():
    """Codex MAJOR 회귀: 상한가 도달(price==limit_up·dist==0)은 None 아닌 NEAR(상한가 마감 빈번)."""
    bars = _flat(100.0)  # prior_close=100 → 상한가=130
    r = compute_limit_up_distance(bars, price=130.0)
    assert r is not None
    assert r.bucket == LIMIT_UP_NEAR
    assert r.dist_pct == 0.0
    assert r.limit_up_price == 130.0


# --------------------------------------------------------------------------- #
# 호가단위 내림 + 결정론
# --------------------------------------------------------------------------- #
def test_limit_up_tick_floored():
    # prior_close 49,900 → x1.30 = 64,870 → 호가단위(5만~20만=100원) 내림 = 64,800
    bars = _bars([49900.0] * 21 + [49900.0])
    r = compute_limit_up_distance(bars, price=60000.0)
    assert r is not None
    assert r.limit_up_price == 64800.0  # round_to_kr_tick(64870, down) = 64800 (tick 100)


def test_deterministic_pure():
    bars = _bars([100.0] * 20 + [100.0, 125.0])
    assert compute_limit_up_distance(bars, price=125.0) == compute_limit_up_distance(bars, price=125.0)


# --------------------------------------------------------------------------- #
# params
# --------------------------------------------------------------------------- #
@pytest.mark.parametrize("bad", [-1.0, 0.0, math.nan, math.inf])
def test_params_reject_invalid(bad):
    with pytest.raises(ValueError):
        LimitUpParams(near_dist_pct=bad)


def test_params_reject_near_ge_far():
    with pytest.raises(ValueError):
        LimitUpParams(near_dist_pct=0.20, far_dist_pct=0.15)


def test_params_reject_consistency_bars_float():
    with pytest.raises(ValueError):
        LimitUpParams(consistency_bars=1.5)  # type: ignore[arg-type]
