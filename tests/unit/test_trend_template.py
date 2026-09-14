"""Minervini Trend Template(SEPA 7기준) specialist 테스트.

PASS(7/7)·NEAR(near_min~6)·FAIL(<near_min) 3-state + honest-None(봉 부족·손상·degenerate) +
look-ahead-safety(MA200 상승추세=과거 비교·52주 윈도우) + 개별 기준(52주 저점/고점 거리).
"""
from __future__ import annotations

import types

import pytest

from stockbot.strategies.signals.specialists.trend_template import (
    TrendTemplateGrade,
    TrendTemplateParams,
    compute_trend_template,
)


def _bar(close, *, high=None, low=None):
    h = high if high is not None else close * 1.01
    lo = low if low is not None else close * 0.99
    return types.SimpleNamespace(date="2026-01-01", open=close, high=h, low=lo, close=close, volume=1000)


def _uptrend(n=252, base=100.0, slope=0.4):
    """선형 상승 종가 시리즈 → 정배열·MA200 상승·close 52주 고점 근접 → PASS 후보."""
    return [_bar(base + i * slope) for i in range(n)]


# --------------------------------------------------------------------------- #
# honest-None
# --------------------------------------------------------------------------- #
def test_too_few_bars_none():
    assert compute_trend_template(_uptrend(n=200)) is None   # 200 < min_bars 252


def test_corrupt_bar_none():
    bars = _uptrend()
    bars[-1] = types.SimpleNamespace(date="x", open=1, high=1, low=9, close=1, volume=1)  # high<low
    assert compute_trend_template(bars) is None


def test_degenerate_flat_low_none_or_fail():
    # 전 봉 동일가(무범위) → 52주 high==low가 아니면 통과하나, 완전 동일가면 degenerate→None.
    flat = [_bar(150.0, high=150.0, low=150.0) for _ in range(252)]
    assert compute_trend_template(flat) is None   # high_52w==low_52w → degenerate


# --------------------------------------------------------------------------- #
# 3-state grade
# --------------------------------------------------------------------------- #
def test_pass_clean_uptrend():
    r = compute_trend_template(_uptrend())
    assert r is not None
    assert r.grade is TrendTemplateGrade.PASS
    assert r.criteria_met == 7
    assert r.ma_fast_value > r.ma_mid_value > r.ma_slow_value   # 완전 정배열
    assert r.pct_above_52w_low > 30.0 and r.pct_below_52w_high <= 25.0


def test_fail_downtrend_series():
    # 하락추세: 역배열·MA200 하락·close가 MA 아래·52주 고점서 멀음 → 전 기준 실패 → FAIL.
    down = [_bar(200.0 - i * 0.4) for i in range(252)]
    r = compute_trend_template(down)
    assert r is not None
    assert r.grade is TrendTemplateGrade.FAIL
    assert r.criteria_met < TrendTemplateParams().near_min


def test_near_one_criterion_short():
    # PASS 상승에 초기 봉(MA 윈도우 밖) 고가 spike → 52주 고점 멀어짐(c7 fail)만 추가, 나머지 6 충족 → NEAR.
    bars = _uptrend()
    bars[10] = _bar(bars[10].close, high=5000.0)   # index 10: MA50/150/200 윈도우(52~251) 밖, 52주엔 포함
    r = compute_trend_template(bars)
    assert r is not None
    assert r.criteria_met == 6                      # 52주 고점 거리만 실패
    assert r.grade is TrendTemplateGrade.NEAR


def test_fail_close_too_near_52w_low():
    # 상승 후 52주 저점 근처로 급락 → close가 저점+30% 미만(c6 fail) + 정배열 붕괴 → FAIL.
    bars = _uptrend(n=230) + [_bar(101.0) for _ in range(22)]  # 끝 22봉 급락(저점 근처)
    r = compute_trend_template(bars)
    assert r is not None
    assert r.pct_above_52w_low < 30.0               # 저점 근처
    assert r.grade is TrendTemplateGrade.FAIL


# --------------------------------------------------------------------------- #
# look-ahead-safety: 결정론 + 윈도우 외 옛 glitch 무해(windowed validity)
# --------------------------------------------------------------------------- #
def test_deterministic():
    assert compute_trend_template(_uptrend()) == compute_trend_template(_uptrend())


def test_old_glitch_outside_window_is_harmless():
    # min_bars(252) 윈도우 밖(앞쪽)의 손상봉은 분류에 영향 없음(trend_state 동형 windowed validity).
    glitch = types.SimpleNamespace(date="x", open=1, high=1, low=9, close=1, volume=1)  # high<low
    bars = [glitch, *_uptrend()]   # 253봉: 맨 앞 glitch는 윈도우(최근 252) 밖
    r = compute_trend_template(bars)
    assert r is not None and r.grade is TrendTemplateGrade.PASS


def test_high_lookback_param_is_actually_used():
    # 회귀가드: 52주 고/저는 high_lookback 윈도우만 본다(window 전체 아님).
    bars = _uptrend()
    bars[50] = _bar(bars[50].close, high=5000.0)   # index 50 고가 spike
    # high_lookback=100 → 52주 윈도우=최근 100봉(index 152~251)이라 index 50 spike 제외 → close 고점 근접
    r_small = compute_trend_template(bars, TrendTemplateParams(high_lookback=100))
    assert r_small.pct_below_52w_high < 25.0
    # high_lookback=252(전체) → spike 포함 → close가 고점서 멀어짐(param이 실제로 영향=dead 아님)
    r_full = compute_trend_template(bars, TrendTemplateParams(high_lookback=252))
    assert r_full.pct_below_52w_high > 25.0


def test_param_validation():
    with pytest.raises(ValueError):
        TrendTemplateParams(near_min=0)
    with pytest.raises(ValueError):
        TrendTemplateParams(near_min=7)
    with pytest.raises(ValueError):              # MA200+trend window > min_bars
        TrendTemplateParams(ma_slow=240, ma_slow_trend_window=22, min_bars=252)
    with pytest.raises(ValueError):              # 비유한/비양수 threshold
        TrendTemplateParams(low_above_pct=0.0)
    TrendTemplateParams(near_min=4)  # 유효
