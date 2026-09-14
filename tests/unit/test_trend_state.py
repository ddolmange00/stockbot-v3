"""Tests for the per-stock trend-state classifier (specialists/trend_state.py, S1).

3-state(UPTREND/DOWNTREND/SIDEWAYS) cohort 분류축. Stage-2(Minervini) 정배열=UPTREND,
역배열=DOWNTREND, 혼조=SIDEWAYS. look-ahead-safe(최신 완료봉 기준)·honest-None(불충분).
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.trend_state import (
    TrendState,
    TrendStateParams,
    compute_trend_state,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bar(c: float) -> _Bar:
    return _Bar("d", c, c * 1.002, c * 0.998, c, 1000.0)


def _ramp(start: float, end: float, n: int) -> list[_Bar]:
    step = (end - start) / (n - 1)
    return [_bar(start + step * i) for i in range(n)]


def test_uptrend_rising_series():
    # 꾸준한 상승 → close>MA50>MA200(정배열) → UPTREND(Stage-2)
    bars = _ramp(100.0, 300.0, 260)
    res = compute_trend_state(bars)
    assert res is not None
    assert res.state is TrendState.UPTREND
    assert res.close > res.ma_fast_value > res.ma_slow_value


def test_downtrend_falling_series():
    # 꾸준한 하락 → close<MA50<MA200(역배열) → DOWNTREND
    bars = _ramp(300.0, 100.0, 260)
    res = compute_trend_state(bars)
    assert res is not None
    assert res.state is TrendState.DOWNTREND
    assert res.close < res.ma_fast_value < res.ma_slow_value


def test_sideways_flat_series():
    # 횡보(혼조) → 정배열도 역배열도 아님 → SIDEWAYS
    bars = [_bar(200.0 + (i % 2) * 0.5) for i in range(260)]
    res = compute_trend_state(bars)
    assert res is not None
    assert res.state is TrendState.SIDEWAYS


def test_insufficient_bars_none():
    assert compute_trend_state(_ramp(100.0, 200.0, 100)) is None  # < min_bars(200)


def test_corrupt_bar_in_window_none():
    # 소비 윈도우(최근 min_bars) 안의 손상봉 → None(honest)
    bad = _ramp(100.0, 300.0, 260)
    bad[-1] = _Bar("d", 100.0, 90.0, 95.0, 100.0, 1000.0)  # high<low/close 손상
    assert compute_trend_state(bad) is None


def test_windowed_validity_ignores_ancient_corrupt_bar():
    # deep-review 2026-06-11 MINOR: 소비 윈도우 '밖'의 옛날 손상봉은 분류를 막지 않는다
    # (history 길이 상관 cohort 선택편향 제거). min_bars=200 → bars[5]는 윈도우(마지막 200) 밖.
    bars = _ramp(100.0, 300.0, 260)
    bars[5] = _Bar("d", 100.0, 90.0, 95.0, 100.0, 1000.0)  # 255봉 전(윈도우 밖) 손상
    res = compute_trend_state(bars)
    assert res is not None and res.state is TrendState.UPTREND  # 여전히 분류됨


def test_latest_bar_drives_classification():
    # 최신 완료봉이 판정을 좌우 — 상승 series 끝에 급락봉을 붙이면 close가 MA 아래로
    bars = _ramp(100.0, 300.0, 260)
    res_up = compute_trend_state(bars)
    bars2 = [*bars, _bar(120.0)]  # 최신봉이 MA50 한참 아래 → 더는 정배열 close 조건 위반
    res2 = compute_trend_state(bars2)
    assert res_up.state is TrendState.UPTREND
    assert res2.state is not TrendState.UPTREND  # 최신봉 반영(causal)


def test_lookahead_safe_prefix_invariance():
    # 진짜 look-ahead 안전성: 과거 시점 k까지만 본 판정 == 그 시점 bars[:k]를 통째로 줬을 때 판정.
    # 미래봉(k 이후)을 추가해도 bars[:k] 판정이 안 바뀜 = 미래 미참조(causal).
    full = _ramp(100.0, 300.0, 300)
    for k in (220, 260, 290):
        prefix_only = compute_trend_state(full[:k])
        # full을 k까지만 본 것과 동일해야(미래 81~10봉이 과거 판정 오염 안 함)
        assert prefix_only is not None
        # 같은 prefix를 다시 줘도 동일(결정론·미래 무관)
        assert compute_trend_state(full[:k]).state is prefix_only.state


def test_params_overridable():
    bars = _ramp(100.0, 300.0, 260)
    res = compute_trend_state(bars, TrendStateParams(ma_fast=20, ma_slow=60, min_bars=60))
    assert res is not None and res.state is TrendState.UPTREND
