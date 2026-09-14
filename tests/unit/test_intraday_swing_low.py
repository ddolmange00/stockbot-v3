"""S-U1 (plan_stop_placement) — entry-TF swing-low producer for structure stops.

검증 축: detect_swings 재사용(분봉 주입)·현재가 아래 최근접 confirmed swing-low 선택·
look-ahead 없음(미확정 leg 미방출)·honest-None(무스윙/손상/세션부족)·intraday_vote stamp 배선.
입력 = common MinuteBar(tz-aware KST + OHLCV); detect_swings 는 .high/.low/.close 만 읽는다.
"""
from __future__ import annotations

from datetime import datetime
from zoneinfo import ZoneInfo

from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
from stockbot.strategies.signals.enrich.intraday import intraday_vote
from stockbot.strategies.signals.specialists.intraday_signals import (
    IntradayParams,
    compute_intraday_swing_low,
)

_KST = ZoneInfo("Asia/Seoul")


def _b(mm: int, close: float, *, high: float | None = None,
       low: float | None = None, hh: int = 9, vol: float = 1_000_000.0) -> MinuteBar:
    hi = high if high is not None else close + 0.5
    lo = low if low is not None else close - 0.5
    return MinuteBar(
        timestamp=datetime(2026, 6, 4, hh, mm, tzinfo=_KST),
        open=close, high=hi, low=lo, close=close, volume=vol,
    )


def _v_shape() -> list[MinuteBar]:
    """Down-leg to a clear trough (low 94.0 at 09:06) then a confirmed up-reversal.

    detect_swings confirms a swing LOW at the trough once a later close clears
    ext_low*(1+threshold) with the leg spanning >= min_leg_bars. Last close (99) sits above
    the trough, so the producer returns 94.0 (nearest structural support below price).
    """
    return [
        _b(0, 100.0, high=100.5, low=99.5),
        _b(1, 99.0), _b(2, 98.0), _b(3, 97.0), _b(4, 96.0), _b(5, 95.0),
        _b(6, 94.2, high=95.0, low=94.0),   # trough: lowest low = 94.0
        _b(7, 95.0), _b(8, 95.5), _b(9, 96.0), _b(10, 96.5),
        _b(11, 97.0),   # (11-6)=5 legs, close 97 >= 94*1.015 -> confirm swing LOW @ idx6
        _b(12, 97.5), _b(13, 98.0), _b(14, 98.5), _b(15, 99.0),
    ]


def test_swing_low_detected_below_price():
    res = compute_intraday_swing_low(_v_shape())
    assert res is not None
    assert res == 94.0   # the confirmed trough low, below the 99.0 last close


def test_look_ahead_unconfirmed_leg_not_emitted():
    """Truncating BEFORE the reversal confirms nothing → None (no future bar fabricates a pivot)."""
    bars = _v_shape()[:8]   # trough formed but up-leg has not yet cleared the threshold+min_leg
    assert compute_intraday_swing_low(bars) is None


def test_none_when_no_swing_low_below_price():
    """Monotonic decline confirms only a swing HIGH; no swing low exists → honest None."""
    bars = [_b(i, 100.0 - i) for i in range(16)]   # 100 -> 85, strictly falling
    assert compute_intraday_swing_low(bars) is None


def test_none_on_corrupt_session_bar():
    bars = _v_shape()
    bars[9] = MinuteBar(
        timestamp=datetime(2026, 6, 4, 9, 9, tzinfo=_KST),
        open=96.0, high=95.0, low=96.5, close=96.0, volume=1.0,   # high < low: corrupt
    )
    assert compute_intraday_swing_low(bars) is None


def test_none_when_too_few_session_bars():
    assert compute_intraday_swing_low([_b(0, 100.0)]) is None
    assert compute_intraday_swing_low([]) is None


def test_none_when_all_bars_after_hours():
    """NXT after-hours bars (16:xx) are outside the regular session → filtered to <2 → None."""
    bars = [_b(i, 100.0 - (i % 5), hh=16) for i in range(16)]
    assert compute_intraday_swing_low(bars) is None


def test_intraday_vote_stamps_swing_low():
    vote = intraday_vote(_v_shape())
    assert vote is not None
    assert vote.key_levels.get("intraday_swing_low") == 94.0


def test_swing_params_tunable_via_intraday_params():
    """A prohibitive reversal_min_pct suppresses the (small) intraday swing → None (prior surface)."""
    strict = IntradayParams(swing_reversal_min_pct=0.50)   # 50% reversal never happens intraday
    assert compute_intraday_swing_low(_v_shape(), strict) is None
