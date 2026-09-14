"""Tests for the weekly-bar aggregator + MTF (daily ∧ weekly) confluence (scanner/weekly_bars.py).

Verifies weekly tiling (daily → weekly OHLC, ISO-week grouping), the look-ahead gate (the
in-progress current week is dropped), MTF alignment true/false cases, and honest-None.
"""
from __future__ import annotations

import datetime as dt
from dataclasses import dataclass

from stockbot.strategies.signals.specialists.weekly_bars import (
    MtfParams,
    WeeklyAggParams,
    aggregate_weekly,
    compute_mtf_confluence,
)


@dataclass
class _Bar:
    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def _weekday_bars(n: int, *, rising: bool = True, start=dt.date(2024, 1, 1)) -> list[_Bar]:
    """`n` weekday daily bars from `start` (a Monday), rising or flat."""
    bars: list[_Bar] = []
    day = start
    while len(bars) < n:
        if day.weekday() < 5:
            c = 100.0 + (len(bars) * 0.2 if rising else 0.0)
            bars.append(_Bar(day.strftime("%Y%m%d"), c - 0.5, c + 1.0, c - 1.0, c, 500.0))
        day += dt.timedelta(days=1)
    return bars


# -- tiling ------------------------------------------------------------------

def test_weekly_tiles_daily_correctly():
    bars = _weekday_bars(120)
    wk = aggregate_weekly(bars, WeeklyAggParams(min_daily_bars=60))
    assert wk is not None
    # first ISO week = first 5 weekday bars (Mon-Fri).
    first5 = bars[:5]
    assert wk[0].open == first5[0].open
    assert wk[0].high == max(b.high for b in first5)
    assert wk[0].low == min(b.low for b in first5)
    assert wk[0].close == first5[4].close
    assert wk[0].volume == sum(b.volume for b in first5)
    assert (wk[0].iso_year, wk[0].iso_week) == (2024, 1)


def test_incomplete_current_week_dropped_lookahead():
    # 120 weekdays span ISO weeks 1..24; the 24th (in-progress) week is dropped -> 23 kept.
    bars = _weekday_bars(120)
    wk = aggregate_weekly(bars, WeeklyAggParams(min_daily_bars=60))
    assert wk is not None
    last_daily_iso = dt.datetime.strptime(bars[-1].date, "%Y%m%d").date().isocalendar()
    # the kept weekly bars must NOT include the latest daily bar's (in-progress) week.
    assert all((w.iso_year, w.iso_week) != (last_daily_iso.year, last_daily_iso.week) for w in wk)


def test_keep_incomplete_week_when_disabled():
    bars = _weekday_bars(120)
    kept = aggregate_weekly(bars, WeeklyAggParams(min_daily_bars=60))
    keep_all = aggregate_weekly(
        bars, WeeklyAggParams(min_daily_bars=60, drop_incomplete_week=False)
    )
    assert kept is not None and keep_all is not None
    assert len(keep_all) == len(kept) + 1  # the in-progress week is retained


# -- MTF alignment -----------------------------------------------------------

def test_mtf_aligned_on_rising_series():
    bars = _weekday_bars(140)
    r = compute_mtf_confluence(bars)
    assert r is not None
    assert r.is_aligned is True
    assert r.grade == "ALIGNED"
    assert r.daily_trend_up and r.weekly_trend_up


def test_mtf_none_on_falling_series():
    # falling daily closes -> daily trend not up -> NONE.
    bars: list[_Bar] = []
    day = dt.date(2024, 1, 1)
    while len(bars) < 140:
        if day.weekday() < 5:
            c = 200.0 - len(bars) * 0.2
            bars.append(_Bar(day.strftime("%Y%m%d"), c + 0.5, c + 1.0, c - 1.0, c, 500.0))
        day += dt.timedelta(days=1)
    r = compute_mtf_confluence(bars)
    assert r is not None
    assert r.is_aligned is False
    assert r.grade == "NONE"
    assert "daily_trend_not_up" in r.reasons


# -- honest-None -------------------------------------------------------------

def test_too_few_daily_bars_none():
    assert aggregate_weekly(_weekday_bars(30), WeeklyAggParams(min_daily_bars=60)) is None
    assert compute_mtf_confluence(_weekday_bars(30)) is None


def test_too_few_weeks_for_mtf_none():
    # enough daily bars to pass aggregation min, but fewer than MtfParams.min_weeks complete weeks.
    bars = _weekday_bars(70)
    r = compute_mtf_confluence(bars, mtf_params=MtfParams(min_weeks=50))
    assert r is None


def test_malformed_date_none():
    bars = _weekday_bars(120)
    bars[10] = _Bar("BADDATE!", 100, 101, 99, 100, 500.0)
    assert aggregate_weekly(bars, WeeklyAggParams(min_daily_bars=60)) is None


def test_corrupt_bar_none():
    bars = _weekday_bars(120)
    bars[10] = _Bar(bars[10].date, 100, 98, 99, 100, 500.0)  # high < low
    assert aggregate_weekly(bars, WeeklyAggParams(min_daily_bars=60)) is None
