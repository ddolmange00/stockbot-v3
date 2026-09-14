"""Momentum 디텍터 (SCAN-8) 테스트 — 52w breakout + pocket pivot, V2 식 1:1 검증.

bars_finite_valid가 high>={open,close}>=low를 강제하므로 빌더가 그 불변식을 지킨다.
look-ahead 금지(오늘 제외 윈도우)·honest-None(불충분/손상)·매직넘버0(params)를 확인.
"""
from __future__ import annotations

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.strategies.signals.specialists.momentum import (
    MomentumParams,
    detect_52w_breakout,
    detect_pocket_pivot,
)


def _bar(close: float, *, vol: float = 1000.0, open_: float | None = None,
         high: float | None = None, low: float | None = None) -> DailyBar:
    o = open_ if open_ is not None else close
    hi = high if high is not None else max(o, close)
    lo = low if low is not None else min(o, close)
    return DailyBar("20260101", o, hi, lo, close, vol)


# --------------------------------------------------------------------------- #
# detect_52w_breakout
# --------------------------------------------------------------------------- #

def _breakout_bars() -> list[DailyBar]:
    """260봉: 옛 구간 저가, 직전 30일 타이트 base(~100), 오늘 신고가 돌파 + 거래량 2x."""
    bars: list[DailyBar] = []
    # 과거 ~230봉: 50~60 (52주 고가가 base보다 낮게 — 오늘이 신고가가 되도록)
    for _ in range(229):
        bars.append(_bar(55.0, vol=1000.0))
    # 직전 30일 타이트 base ~100 (std/mean 작게)
    for i in range(30):
        bars.append(_bar(100.0 + (i % 2) * 0.3, vol=1000.0))  # 미세 변동(cv<6%)
    # 오늘: 신고가 돌파(>= max(prior high)*0.99) + 거래량 2.5x + 양봉(close>open, V2 의무)
    prior_high = max(b.high for b in bars)
    today_close = prior_high * 1.02
    bars.append(_bar(today_close, vol=2500.0, open_=today_close * 0.98, high=today_close))
    return bars


def test_breakout_detected():
    res = detect_52w_breakout(_breakout_bars())
    assert res is not None
    assert res.is_breakout is True
    assert res.vrat >= 2.0
    assert res.base_cv < 0.06


def test_breakout_insufficient_bars_none():
    assert detect_52w_breakout([_bar(100.0)] * 100) is None  # < 252


def test_breakout_wide_base_not_breakout():
    bars = _breakout_bars()
    # 직전 30일을 넓은 변동(base_cv 큼)으로 교체 → tight_base 실패
    for i in range(230, 259):
        bars[i] = _bar(80.0 + (i % 10) * 8.0, vol=1000.0)  # 큰 변동
    res = detect_52w_breakout(bars)
    assert res is not None
    assert res.is_breakout is False
    assert "base_too_wide" in res.reasons


def test_breakout_bearish_close_not_breakout():
    # V2 momentum.py:373-375 양봉 의무 — 음봉(close<open) 신고가 돌파는 distribution 바 → 차단
    bars = _breakout_bars()
    today = bars[-1]
    bars[-1] = _bar(today.close, vol=2500.0, open_=today.close * 1.01, high=today.close * 1.01)
    res = detect_52w_breakout(bars)
    assert res is not None
    assert res.is_breakout is False
    assert "not_bullish_close" in res.reasons


def test_breakout_doji_close_not_breakout():
    # 경계: close == open (도지) → V2 `cur <= last_open` 동형으로 차단
    bars = _breakout_bars()
    today = bars[-1]
    bars[-1] = _bar(today.close, vol=2500.0, high=today.close)  # open_=close 기본
    res = detect_52w_breakout(bars)
    assert res is not None
    assert res.is_breakout is False
    assert "not_bullish_close" in res.reasons


def test_breakout_low_volume_not_breakout():
    bars = _breakout_bars()
    prior_high = max(b.high for b in bars[:-1])
    bars[-1] = _bar(prior_high * 1.02, vol=1000.0, high=prior_high * 1.02)  # 거래량 평소 수준
    res = detect_52w_breakout(bars)
    assert res is not None
    assert res.is_breakout is False
    assert "volume_insufficient" in res.reasons


def test_breakout_corrupt_bar_none():
    bars = _breakout_bars()
    bars[-1] = DailyBar("20260101", 100.0, 90.0, 95.0, 100.0, 2500.0)  # high<low/close 손상
    assert detect_52w_breakout(bars) is None


def test_breakout_vrat_excludes_today():
    # 오늘 거래량이 분모에 안 들어가는지: 직전 20일 평균만으로 vrat 계산
    bars = _breakout_bars()
    res = detect_52w_breakout(bars)
    # 직전 20일 vol=1000, 오늘 2500 → vrat=2.5
    assert abs(res.vrat - 2.5) < 0.01


# --------------------------------------------------------------------------- #
# detect_pocket_pivot
# --------------------------------------------------------------------------- #

def _pocket_bars() -> list[DailyBar]:
    """70봉: 63일 전 대비 +15% 상승, 직전 10일에 음봉(vol 800)들, 오늘 양봉 거래량 1500."""
    bars: list[DailyBar] = []
    bars.append(_bar(100.0, vol=1000.0))  # anchor (63일 전이 되도록 맨 앞 근처)
    for _ in range(58):
        bars.append(_bar(100.0, vol=1000.0))  # anchor 구간 100 → 오늘 115 = +15% (>10%)
    # 직전 10일: 음봉 몇 개(close<open, vol 800)
    for i in range(10):
        if i % 2 == 0:
            bars.append(_bar(110.0, vol=800.0, open_=112.0))  # 음봉(close<open)
        else:
            bars.append(_bar(112.0, vol=900.0, open_=110.0))  # 양봉
    # 오늘: 양봉 + 거래량 1500 (> 음봉 최대 800) + 63일전(100) 대비 +15%
    bars.append(_bar(115.0, vol=1500.0, open_=111.0))
    return bars


def test_pocket_pivot_detected():
    res = detect_pocket_pivot(_pocket_bars())
    assert res is not None
    assert res.is_pocket_pivot is True
    assert res.cur_vol > res.max_down_vol
    assert res.return_3m_pct >= 10.0


def test_pocket_insufficient_bars_none():
    assert detect_pocket_pivot([_bar(100.0)] * 40) is None  # < 63


def test_pocket_not_bullish():
    bars = _pocket_bars()
    bars[-1] = _bar(108.0, vol=1500.0, open_=115.0)  # 음봉(close<open)
    res = detect_pocket_pivot(bars)
    assert res is not None
    assert res.is_pocket_pivot is False
    assert "not_bullish_close" in res.reasons


def test_pocket_volume_not_above_down_max():
    bars = _pocket_bars()
    bars[-1] = _bar(115.0, vol=700.0, open_=111.0)  # 거래량 < 음봉 최대(800)
    res = detect_pocket_pivot(bars)
    assert res is not None
    assert res.is_pocket_pivot is False
    assert "volume_not_above_down_max" in res.reasons


def test_pocket_weak_momentum():
    # anchor 대비 상승 미미 → 3m_momentum_weak
    bars: list[DailyBar] = [_bar(100.0, vol=1000.0)]
    for _ in range(58):
        bars.append(_bar(101.0, vol=1000.0))
    for i in range(10):
        bars.append(_bar(101.0, vol=800.0, open_=102.0) if i % 2 == 0
                    else _bar(102.0, vol=900.0, open_=101.0))
    bars.append(_bar(102.0, vol=1500.0, open_=100.5))  # 100->102 = +2% < 10%
    res = detect_pocket_pivot(bars)
    assert res is not None
    assert res.is_pocket_pivot is False
    assert "3m_momentum_weak" in res.reasons


def test_pocket_no_down_bars_none():
    # 직전 10일 전부 양봉 → 비교할 음봉 없음 → None(honest)
    bars: list[DailyBar] = [_bar(100.0, vol=1000.0)]
    for _ in range(58):
        bars.append(_bar(105.0, vol=1000.0))
    for _ in range(10):
        bars.append(_bar(112.0, vol=900.0, open_=110.0))  # 전부 양봉
    bars.append(_bar(120.0, vol=1500.0, open_=113.0))
    assert detect_pocket_pivot(bars) is None


def test_pocket_custom_params():
    p = MomentumParams(min_3m_return_pct=20.0)  # 더 엄격
    res = detect_pocket_pivot(_pocket_bars(), p)  # +15% < 20% → 미달
    assert res is not None
    assert res.is_pocket_pivot is False
    assert "3m_momentum_weak" in res.reasons


def test_breakout_degenerate_base_window_is_none_not_raise():
    # base_window=1 override → base_closes 길이 1 → statistics.stdev 예외 대신 honest-None.
    p = MomentumParams(base_window=1)
    assert detect_52w_breakout(_breakout_bars(), p) is None
