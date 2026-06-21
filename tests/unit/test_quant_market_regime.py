"""market_regime (flow/03 2단계 ①) — index trend_state 분류 + 신규 지표(SMA/ADX/Donchian)."""

from __future__ import annotations

import datetime
import math

import pytest

from common.market_data.daily_bar import DailyBar
from common.quant.market_regime import (
    TrendMetrics,
    _adx,
    _donchian_pos,
    _sma,
    compute_trend_state,
)


def _date(i: int) -> str:
    return (datetime.date(2024, 1, 1) + datetime.timedelta(days=i)).strftime("%Y%m%d")


def _bars(start: float, step: float, n: int, *, atr_pct: float = 0.008) -> list[DailyBar]:
    """선형 추세 합성봉: step>0 상승·<0 하락·=0 횡보. high/low = open/close ± atr_pct."""
    bars = []
    p = start
    for i in range(n):
        o = p
        c = p + step
        hi = max(o, c) * (1 + atr_pct)
        lo = min(o, c) * (1 - atr_pct)
        bars.append(DailyBar(date=_date(i), open=o, high=hi, low=lo, close=c, volume=1_000_000.0))
        p = c
    return bars


def test_uptrend_is_bull():
    res = compute_trend_state(_bars(1000.0, 2.0, 300))
    assert res is not None
    state, m = res
    assert state == "bull"
    assert m.vote >= 3
    assert m.adx_14 is not None and m.adx_14 >= 20.0
    assert m.ma200_dist_pct is not None and m.ma200_dist_pct > 0


def test_downtrend_is_bear():
    res = compute_trend_state(_bars(2000.0, -2.0, 300))
    assert res is not None
    state, m = res
    assert state == "bear"
    assert m.vote <= -3
    assert m.adx_14 is not None and m.adx_14 >= 20.0


def test_flat_is_sideways():
    res = compute_trend_state(_bars(1500.0, 0.0, 300))
    assert res is not None
    state, m = res
    assert state == "sideways"
    assert m.vote == 0
    # 무방향 → ADX 약함(추세 강도 낮음)
    assert m.adx_14 is None or m.adx_14 < 20.0


def test_insufficient_bars_none():
    assert compute_trend_state(_bars(1000.0, 2.0, 263)) is None  # < 264


def test_nonfinite_close_none():
    bars = _bars(1000.0, 2.0, 300)
    bars[-1] = DailyBar(date=_date(299), open=1.0, high=1.0, low=1.0, close=math.nan, volume=1e6)
    assert compute_trend_state(bars) is None


def test_corrupt_high_low_none():
    # high < low → 손상 OHLC → None (Codex MAJOR: corrupt를 state로 변환 금지)
    bars = _bars(1000.0, 2.0, 300)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=b.low * 0.9, low=b.low, close=b.close, volume=b.volume)
    assert compute_trend_state(bars) is None


def test_close_outside_high_low_none():
    bars = _bars(1000.0, 2.0, 300)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=b.high, low=b.low, close=b.high * 2.0, volume=b.volume)
    assert compute_trend_state(bars) is None


def test_nonfinite_high_none():
    bars = _bars(1000.0, 2.0, 300)
    b = bars[-1]
    bars[-1] = DailyBar(date=b.date, open=b.open, high=math.nan, low=b.low, close=b.close, volume=b.volume)
    assert compute_trend_state(bars) is None


def test_metrics_to_dict_keys():
    _, m = compute_trend_state(_bars(1000.0, 2.0, 300))
    assert set(m.to_dict()) == {
        "ma200_dist_pct", "ma50_200_spread_pct", "ma200_slope_20d_pct",
        "ret_63d_pct", "donchian_60_pos", "adx_14", "vote",
    }
    assert isinstance(m, TrendMetrics)


# ── 지표 단위 테스트 ──────────────────────────────────────────────


def test_sma_basic():
    closes = [float(i) for i in range(1, 11)]  # 1..10
    assert _sma(closes, 5) == pytest.approx(8.0)  # mean(6,7,8,9,10)
    assert _sma(closes, 20) is None  # 부족


def test_donchian_pos_range():
    bars = _bars(1000.0, 5.0, 80)  # 상승 → close 최고 근처
    pos = _donchian_pos(bars, 60)
    assert pos is not None and 0.0 <= pos <= 1.0
    assert pos > 0.66  # 상승추세 끝 = 상단


def test_adx_strong_in_trend_weak_in_range():
    adx_trend = _adx(_bars(1000.0, 3.0, 120), 14)
    adx_flat = _adx(_bars(1500.0, 0.0, 120), 14)
    assert adx_trend is not None and adx_trend >= 20.0  # 단조추세 = 강
    # 횡보는 방향성 약 → ADX 낮음(or None)
    assert adx_flat is None or adx_flat < 20.0


def test_adx_insufficient_none():
    assert _adx(_bars(1000.0, 2.0, 20), 14) is None  # < 2*14+1
