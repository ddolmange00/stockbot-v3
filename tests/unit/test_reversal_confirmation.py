"""Tests for falling-knife / reversal confirmation (specialists/reversal_confirmation.py, S4).

reversal_candle = 최신 완료봉 양봉(close>open) ∧ close>직전 종가. capitulation = 최근 윈도우 최대
거래량/직전 평균 ≥ 배수. look-ahead-safe·windowed validity·honest-None.
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.strategies.signals.specialists.reversal_confirmation import (
    ReversalSignalParams,
    compute_reversal_signal,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _bar(c: float, *, o: float | None = None, vol: float = 1000.0) -> _Bar:
    o = c if o is None else o
    return _Bar("d", o, max(o, c) * 1.002, min(o, c) * 0.998, c, vol)


def _base(n: int = 30, *, close: float = 100.0, vol: float = 1000.0) -> list[_Bar]:
    return [_bar(close, vol=vol) for _ in range(n)]


def test_reversal_candle_confirmed():
    # 최신봉 양봉(open 98 < close 102) ∧ close(102) > 직전 종가(100)
    bars = _base(30, close=100.0)
    bars[-1] = _bar(102.0, o=98.0)
    r = compute_reversal_signal(bars)
    assert r is not None and r.is_reversal_candle is True


def test_no_reversal_when_red_candle():
    # 음봉(close<open) → 반등봉 아님
    bars = _base(30, close=100.0)
    bars[-1] = _bar(98.0, o=101.0)  # 음봉
    r = compute_reversal_signal(bars)
    assert r is not None and r.is_reversal_candle is False


def test_no_reversal_when_below_prior_close():
    # 양봉이지만 close가 직전 종가보다 낮음 → 반등 미확정
    bars = _base(30, close=100.0)
    bars[-1] = _bar(99.5, o=99.0)  # 양봉이나 close 99.5 < prior 100
    r = compute_reversal_signal(bars)
    assert r is not None and r.is_reversal_candle is False


def test_capitulation_volume_detected():
    # 직전 평균 1000, 최근 5봉 중 하나 3000(3x ≥ 2.0) → 항복거래량
    bars = _base(30, close=100.0, vol=1000.0)
    bars[-1] = _bar(102.0, o=98.0, vol=3000.0)
    r = compute_reversal_signal(bars)
    assert r is not None
    assert r.has_capitulation is True
    assert r.capitulation_vrat >= 2.0


def test_no_capitulation_when_normal_volume():
    bars = _base(30, close=100.0, vol=1000.0)
    bars[-1] = _bar(102.0, o=98.0, vol=1100.0)  # 1.1x < 2.0
    r = compute_reversal_signal(bars)
    assert r is not None and r.has_capitulation is False


def test_insufficient_bars_none():
    assert compute_reversal_signal(_base(10)) is None  # < min_bars(26)


def test_windowed_validity_ignores_ancient_corrupt_bar():
    # S1 동형: 소비 윈도우 밖 옛날 손상봉은 None 만들지 않음
    bars = _base(40, close=100.0)
    bars[-1] = _bar(102.0, o=98.0)
    bars[2] = _Bar("d", 100.0, 90.0, 95.0, 100.0, 1000.0)  # 윈도우(마지막 26) 밖 손상
    r = compute_reversal_signal(bars)
    assert r is not None and r.is_reversal_candle is True


def test_corrupt_bar_in_window_none():
    bars = _base(30, close=100.0)
    bars[-1] = _Bar("d", 100.0, 90.0, 95.0, 102.0, 1000.0)  # high<low/close 손상(윈도우 안)
    assert compute_reversal_signal(bars) is None


def test_params_overridable():
    bars = _base(30, close=100.0, vol=1000.0)
    bars[-1] = _bar(102.0, o=98.0, vol=1600.0)  # 1.6x
    # 기본 2.0이면 미달, 1.5로 낮추면 capitulation
    assert compute_reversal_signal(bars).has_capitulation is False
    r = compute_reversal_signal(bars, ReversalSignalParams(capitulation_vrat_min=1.5))
    assert r.has_capitulation is True


def test_capitulation_baseline_excludes_recent_window():
    # deep-review S4: baseline(cap window 직전 평균)에 큰 거래량이 새면 분모↑ → vrat 희석.
    # 항복일이 baseline에 안 들어가야(window[:-cap_lookback]) vrat이 정직하다는 걸 검증.
    bars = _base(30, close=100.0, vol=1000.0)
    bars[-1] = _bar(102.0, o=98.0, vol=3000.0)  # 단독이면 vrat 3.0 (has_cap True)
    bars[-7].volume = 20000.0  # baseline 윈도우 안(cap window 밖) → 분모 상승
    r = compute_reversal_signal(bars)
    assert r is not None
    assert r.has_capitulation is False  # 분모 희석으로 vrat<2 (제외 로직 없으면 안 바뀜)


def test_capitulation_max_over_cap_window_not_just_last_bar():
    # deep-review S4: capitulation은 cap window의 MAX 거래량 — 마지막 봉이 아닌 봉의 spike도 잡힘
    bars = _base(30, close=100.0, vol=1000.0)
    bars[-1] = _bar(102.0, o=98.0, vol=1000.0)  # 최신봉은 정상 거래량
    bars[-3].volume = 5000.0  # cap window(마지막5) 안, 비-최신 spike
    r = compute_reversal_signal(bars)
    assert r is not None
    assert r.has_capitulation is True  # max(cap)=5000/baseline 1000 = 5 ≥ 2
