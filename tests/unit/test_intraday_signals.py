"""Intraday signals (SCAN-6 slice 3) — ORB / VWAP / RVOL-pace 테스트.

검증 축: V2 ORB 식 1:1 · VWAP 공식 grounded · 정규장 세션 필터(UN 애프터/프리봉 제외) ·
look-ahead 없음 · honest-None(불충분/손상/degenerate) · 매직넘버는 IntradayParams.
입력은 common MinuteBar(tz-aware KST + OHLCV); 빌더가 OHLC 불변식(high>={o,c}>=low)을 지킨다.
"""
from __future__ import annotations

from datetime import datetime
from zoneinfo import ZoneInfo

from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
from stockbot.strategies.signals.specialists.intraday_signals import (
    IntradayParams,
    compute_orb,
    compute_premarket_low,
    compute_rvol_pace,
    compute_vwap,
    session_elapsed_frac,
)

_KST = ZoneInfo("Asia/Seoul")

# Structural/session-filter tests use a relaxed turnover floor so they isolate range /
# breakout / filtering. test_orb_detected_basic keeps the REAL default floor (₩5B) with
# realistic volumes to prove the production thresholds actually pass.
_P0 = IntradayParams(orb_min_turnover_krw=0.0)


def _bar(hh: int, mm: int, close: float, *, vol: float = 1000.0,
         open_: float | None = None, high: float | None = None,
         low: float | None = None, day: int = 4) -> MinuteBar:
    o = open_ if open_ is not None else close
    hi = high if high is not None else max(o, close)
    lo = low if low is not None else min(o, close)
    return MinuteBar(
        timestamp=datetime(2026, 6, day, hh, mm, tzinfo=_KST),
        open=o, high=hi, low=lo, close=close, volume=vol,
    )


# --------------------------------------------------------------------------- #
# session filtering (UN after/pre exclusion)
# --------------------------------------------------------------------------- #

def _opening_15(vol: float = 1000.0) -> list[MinuteBar]:
    """09:00-09:14 = 15 one-minute opening-range bars around 100 (range 99-101)."""
    bars = []
    for i in range(15):
        bars.append(_bar(9, i, 100.0, high=101.0, low=99.0, vol=vol))
    return bars


def test_orb_detected_basic():
    # Realistic KR volumes so the REAL ₩5B turnover floor is cleared:
    # ~29 bars * 100 * 2e6 + breakout ≈ 6.4e9 >> 5e9.
    bars = _opening_15(vol=2_000_000.0)
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.5, vol=2_000_000.0))
    # breakout bar: close above range_high (101) + volume surge 3x
    bars.append(_bar(9, 30, 102.0, high=102.0, vol=6_000_000.0))
    res = compute_orb(bars)
    assert res is not None
    assert res.range_high == 101.0 and res.range_low == 99.0
    assert res.broken is True
    assert res.vol_ratio is not None and res.vol_ratio >= 2.0
    assert res.vol_surge is True
    assert res.turnover_krw >= 5_000_000_000.0
    assert res.turnover_ok is True
    assert res.is_orb is True
    assert res.reasons == ()


def test_orb_turnover_floor_blocks():
    bars = _opening_15(vol=1000.0)
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.5, vol=1.0))   # tiny volume → tiny turnover
    bars.append(_bar(9, 30, 102.0, high=102.0, vol=3.0))
    res = compute_orb(bars)   # default params → real ₩5B floor
    assert res is not None
    assert res.broken is True
    assert res.vol_surge is True   # 3 / avg(1) = 3x → surge isolated from turnover
    assert res.turnover_ok is False
    assert res.is_orb is False
    assert "turnover_below_floor" in res.reasons


def test_orb_not_broken():
    bars = _opening_15()
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.0, vol=1000.0))
    bars.append(_bar(9, 30, 100.5, vol=3000.0))   # close 100.5 < range_high 101
    res = compute_orb(bars, _P0)
    assert res is not None
    assert res.broken is False
    assert res.is_orb is False
    assert "range_not_broken" in res.reasons


def test_orb_after_hours_bars_excluded():
    """UN 애프터봉(16:00+)이 opening range나 breakout에 새지 않는다."""
    bars = _opening_15()
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.5, vol=1000.0))
    bars.append(_bar(9, 30, 102.0, high=102.0, vol=3000.0))
    # NXT after-hours bar with a wild price/volume — must be filtered out (16:00)
    bars.append(_bar(16, 0, 200.0, high=250.0, low=180.0, vol=999999.0))
    res = compute_orb(bars, _P0)
    assert res is not None
    # range/breakout unaffected by the after-hours bar (latest session bar = 09:30, not 16:00)
    assert res.range_high == 101.0
    assert res.broken is True
    assert res.is_orb is True


def test_orb_pre_market_bars_excluded():
    """NXT 프리봉(08:xx)은 정규 opening range에 포함되지 않는다."""
    bars = [_bar(8, 30, 50.0, high=60.0, low=40.0, vol=5000.0)]  # NXT pre, wild
    bars += _opening_15()
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.5, vol=1000.0))
    bars.append(_bar(9, 30, 102.0, high=102.0, vol=3000.0))
    res = compute_orb(bars, _P0)
    assert res is not None
    assert res.range_low == 99.0   # 40.0 pre-market low excluded


def test_orb_range_window_incomplete_none():
    """09:15 전 = opening range 미완성 → None(판정 불가)."""
    bars = [_bar(9, i, 100.0, high=101.0, low=99.0) for i in range(10)]  # only up to 09:09
    assert compute_orb(bars) is None


def test_orb_no_session_bars_none():
    """정규장 봉이 전혀 없음(애프터만) → None."""
    bars = [_bar(16, i, 100.0) for i in range(20)]
    assert compute_orb(bars) is None


def test_orb_degenerate_range_none():
    """opening range high==low(평평) → None, 0-size range 날조 금지."""
    bars = [_bar(9, i, 100.0, high=100.0, low=100.0) for i in range(15)]
    bars.append(_bar(9, 30, 100.0))
    assert compute_orb(bars) is None


def test_orb_corrupt_bar_none():
    bars = _opening_15()
    bars.append(_bar(9, 30, 102.0))
    bad = MinuteBar(timestamp=datetime(2026, 6, 4, 9, 31, tzinfo=_KST),
                    open=10.0, high=5.0, low=20.0, close=10.0, volume=1.0)  # high<low
    bars.append(bad)
    assert compute_orb(bars) is None


def test_orb_insufficient_vol_history():
    """vol lookback 봉 부족 → vol_ratio None, vol_surge False, reason."""
    bars = _opening_15()
    bars.append(_bar(9, 30, 102.0, high=102.0, vol=3000.0))  # only 1 post-open, <15 session
    # session = 16 bars; lookback default 14 → needs 15; 16>=15 ok... reduce to force shortfall
    p = IntradayParams(orb_vol_lookback=30)
    res = compute_orb(bars, p)
    assert res is not None
    assert res.vol_ratio is None
    assert res.vol_surge is False
    assert "insufficient_vol_history" in res.reasons


def test_orb_empty_none():
    assert compute_orb([]) is None


def test_orb_closing_auction_bar_excluded_from_breakout():
    """마감 단일가 봉(15:20-15:30)은 breakout 최신봉이 아니다 (continuous 15:20 경계)."""
    bars = _opening_15()
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.5, vol=1000.0))
    bars.append(_bar(11, 0, 102.0, high=102.0, vol=3000.0))  # continuous breakout
    # closing call auction bar with a wild print — must NOT become the breakout latest
    bars.append(_bar(15, 25, 50.0, high=50.0, low=50.0, vol=10.0))
    res = compute_orb(bars, _P0)
    assert res is not None
    assert res.broken is True   # evaluated on 11:00 continuous bar (102 > 101), not 15:25 (50)
    # but turnover still includes the auction bar (full-day cutoff)
    assert res.turnover_krw == sum(b.close * b.volume for b in bars
                                   if b.timestamp.hour < 15 or
                                   (b.timestamp.hour == 15 and b.timestamp.minute < 30))


def test_orb_vol_baseline_is_post_open_only():
    """vol surge 기준선은 post-open 봉만 — opening range 거래량이 분모에 섞이지 않는다."""
    # opening bars carry HUGE volume; if they leaked into the baseline the ratio would collapse.
    bars = _opening_15(vol=1_000_000.0)
    for i in range(14):
        bars.append(_bar(9, 15 + i, 100.5, vol=1000.0))   # calm post-open baseline ~1000
    bars.append(_bar(9, 30, 102.0, high=102.0, vol=3000.0))  # 3x the post-open baseline
    res = compute_orb(bars, _P0)
    assert res is not None
    assert res.vol_ratio is not None
    assert abs(res.vol_ratio - 3.0) < 1e-9   # 3000 / mean(1000) — opening 1e6 excluded
    assert res.vol_surge is True


# --------------------------------------------------------------------------- #
# VWAP
# --------------------------------------------------------------------------- #

def test_vwap_basic_above():
    # all bars TP=100 (flat), last close 105 → above vwap, dev > 0
    bars = [_bar(9, i, 100.0, high=100.0, low=100.0, vol=1000.0) for i in range(10)]
    bars.append(_bar(9, 30, 105.0, high=105.0, low=100.0, vol=1000.0))
    res = compute_vwap(bars)
    assert res is not None
    assert res.above_vwap is True
    assert res.vwap_dev_pct > 0
    assert res.n_bars == 11


def test_vwap_formula_exact():
    """VWAP = Σ(TP·V)/ΣV, TP=(H+L+C)/3. 2봉 손계산 대조."""
    # bar1: H=110 L=90 C=100 → TP=100, V=1000 ; bar2: H=120 L=100 C=110 → TP=110, V=1000
    b1 = _bar(9, 0, 100.0, high=110.0, low=90.0, vol=1000.0)
    b2 = _bar(9, 1, 110.0, high=120.0, low=100.0, vol=1000.0)
    res = compute_vwap([b1, b2])
    assert res is not None
    # vwap = (100*1000 + 110*1000)/2000 = 105
    assert abs(res.vwap_price - 105.0) < 1e-9
    # dev = (110 - 105)/105*100
    assert abs(res.vwap_dev_pct - (5.0 / 105.0 * 100.0)) < 1e-9


def test_vwap_reclaim():
    """장중 vwap 아래로 갔다가(저가<vwap) 종가가 위로 회복 → reclaimed."""
    bars = [_bar(9, i, 100.0, high=100.0, low=100.0, vol=1000.0) for i in range(5)]
    # dip bar: low well below vwap(~100)
    bars.append(_bar(9, 10, 95.0, high=100.0, low=90.0, vol=1000.0))
    # recover: close above vwap
    bars.append(_bar(9, 30, 108.0, high=108.0, low=100.0, vol=1000.0))
    res = compute_vwap(bars)
    assert res is not None
    assert res.above_vwap is True
    assert res.reclaimed is True


def test_vwap_below_not_reclaimed():
    bars = [_bar(9, i, 100.0, high=100.0, low=100.0, vol=1000.0) for i in range(10)]
    bars.append(_bar(9, 30, 90.0, high=100.0, low=90.0, vol=1000.0))  # close below vwap
    res = compute_vwap(bars)
    assert res is not None
    assert res.above_vwap is False
    assert res.reclaimed is False
    assert res.vwap_dev_pct < 0


def test_vwap_zero_volume_none():
    bars = [_bar(9, i, 100.0, vol=0.0) for i in range(10)]
    assert compute_vwap(bars) is None


def test_vwap_no_session_bars_none():
    bars = [_bar(16, i, 100.0, vol=1000.0) for i in range(10)]  # after-hours only
    assert compute_vwap(bars) is None


def test_vwap_corrupt_none():
    bad = MinuteBar(timestamp=datetime(2026, 6, 4, 9, 0, tzinfo=_KST),
                    open=10.0, high=5.0, low=1.0, close=10.0, volume=1.0)  # high<close
    assert compute_vwap([bad]) is None


def test_vwap_empty_none():
    assert compute_vwap([]) is None


# --------------------------------------------------------------------------- #
# RVOL pace
# --------------------------------------------------------------------------- #

def test_rvol_pace_raw_when_no_frac():
    # 5000 / 10000 = 0.5 raw (no normalization)
    assert compute_rvol_pace(5000.0, 10000.0, None) == 0.5


def test_rvol_pace_normalized():
    # half the session elapsed (0.5): partial 0.5 ratio → full-day pace 1.0
    assert compute_rvol_pace(5000.0, 10000.0, 0.5) == 1.0


def test_rvol_pace_early_session_floor():
    """장초반 tiny frac은 floor(0.05)로 cap되어 폭발하지 않는다."""
    # frac 0.001 < floor 0.05 → divide by 0.05, not 0.001
    val = compute_rvol_pace(100.0, 10000.0, 0.001)
    assert val is not None
    assert abs(val - (100.0 / 10000.0 / 0.05)) < 1e-9


def test_rvol_pace_baseline_zero_none():
    assert compute_rvol_pace(5000.0, 0.0, 0.5) is None
    assert compute_rvol_pace(5000.0, -1.0, 0.5) is None


def test_rvol_pace_nonfinite_none():
    assert compute_rvol_pace(float("nan"), 10000.0, 0.5) is None
    assert compute_rvol_pace(5000.0, float("inf"), 0.5) is None


def test_rvol_pace_negative_vol_none():
    assert compute_rvol_pace(-1.0, 10000.0, 0.5) is None


def test_rvol_pace_nonpositive_frac_none():
    assert compute_rvol_pace(5000.0, 10000.0, 0.0) is None
    assert compute_rvol_pace(5000.0, 10000.0, -0.5) is None


def test_rvol_pace_frac_above_one_capped():
    """injected frac > 1 은 1.0으로 cap (raw 비율보다 낮게 나누지 않음)."""
    # frac 2.0 capped to 1.0 → rvol = 5000/10000 / 1.0 = 0.5 (== raw)
    assert compute_rvol_pace(5000.0, 10000.0, 2.0) == 0.5


# --------------------------------------------------------------------------- #
# session_elapsed_frac
# --------------------------------------------------------------------------- #

def test_elapsed_frac_midsession():
    now = datetime(2026, 6, 4, 12, 15, tzinfo=_KST)  # 09:00→12:15 = 195 min
    frac = session_elapsed_frac(now)
    assert frac is not None
    assert abs(frac - 195.0 / 390.0) < 1e-9


def test_elapsed_frac_before_open_none():
    assert session_elapsed_frac(datetime(2026, 6, 4, 8, 30, tzinfo=_KST)) is None


def test_elapsed_frac_after_close_none():
    assert session_elapsed_frac(datetime(2026, 6, 4, 16, 0, tzinfo=_KST)) is None


def test_elapsed_frac_weekend_none():
    # 2026-06-06 is a Saturday
    assert session_elapsed_frac(datetime(2026, 6, 6, 12, 0, tzinfo=_KST)) is None


def test_elapsed_frac_caps_at_one():
    now = datetime(2026, 6, 4, 15, 20, tzinfo=_KST)  # 380 min < 390, still <1
    frac = session_elapsed_frac(now)
    assert frac is not None and frac <= 1.0


def test_elapsed_frac_uses_session_open_param():
    """elapsed는 하드코드 09:00이 아니라 params.session_open 기준."""
    from datetime import time as _time
    p = IntradayParams(session_open=_time(10, 0))  # shifted open
    now = datetime(2026, 6, 4, 11, 0, tzinfo=_KST)  # 60 min after the 10:00 open
    frac = session_elapsed_frac(now, p)
    assert frac is not None
    assert abs(frac - 60.0 / 390.0) < 1e-9


# --- R6-C: optional holiday-calendar injection (default None = byte-identical) ---


class _StubCalendar:
    def __init__(self, verdict):  # bool | None
        self._verdict = verdict
        self.seen: list[str] = []

    def is_open_day(self, yyyymmdd: str):
        self.seen.append(yyyymmdd)
        return self._verdict


def test_elapsed_frac_calendar_none_byte_identical():
    now = datetime(2026, 6, 4, 12, 15, tzinfo=_KST)
    assert session_elapsed_frac(now, calendar=None) == session_elapsed_frac(now)


def test_elapsed_frac_confirmed_holiday_none():
    now = datetime(2026, 6, 4, 12, 15, tzinfo=_KST)  # Thu in-window
    cal = _StubCalendar(False)
    assert session_elapsed_frac(now, calendar=cal) is None
    assert cal.seen == ["20260604"]


def test_elapsed_frac_unknown_calendar_falls_back():
    now = datetime(2026, 6, 4, 12, 15, tzinfo=_KST)
    assert session_elapsed_frac(now, calendar=_StubCalendar(None)) == session_elapsed_frac(now)


# --------------------------------------------------------------------------- #
# premarket_low (S3·G6) — 프리마켓 세션 저가 = EVENT_GAP_FILL 트리거
# --------------------------------------------------------------------------- #

def test_premarket_low_detected():
    # 08:00-08:50 프리마켓 봉(최저 low 97) + 09:xx 정규봉 → premarket_low = 97.
    bars = [_bar(8, i, 100.0, high=101.0, low=98.0 - (i == 30)) for i in (0, 15, 30, 45)]
    # 08:30 봉 low = 97, 나머지 98
    bars += [_bar(9, i, 100.0) for i in range(5)]
    assert compute_premarket_low(bars) == 97.0


def test_premarket_low_none_without_premarket_bars():
    # 현 provider 거동(09:00~만) — 프리마켓 봉 부재 → None(fail-soft·support 폴백 유지).
    bars = [_bar(9, i, 100.0) for i in range(10)]
    assert compute_premarket_low(bars) is None


def test_premarket_low_empty_none():
    assert compute_premarket_low([]) is None


def test_premarket_low_ignores_regular_and_after():
    # 정규장(09:xx)·프리 없음 → None. 프리마켓 저가만 잡고 정규장 저가는 무시.
    pre = [_bar(8, 10, 100.0, high=101.0, low=95.0)]
    reg = [_bar(9, 30, 100.0, high=101.0, low=90.0)]  # 정규장 더 낮으나 프리마켓만
    assert compute_premarket_low(pre + reg) == 95.0
