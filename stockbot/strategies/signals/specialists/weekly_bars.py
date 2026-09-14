"""Pure weekly-bar aggregator + Multi-Timeframe (daily ∧ weekly) trend confluence.

V3 has NO weekly-bar producer, so a multi-timeframe alignment check could not exist (V2's
``engine/mtf_confluence.py`` used live 1h/15m/5m tech dicts — infrastructure V3 does not have
on the daily scan path). This module provides the missing producer and revives the concept as
a DAILY-structure soft signal: aggregate completed daily bars into weekly OHLC, then confirm
the daily uptrend AND the weekly uptrend AGREE (Bagnoli-Slone-Stein 2006, Carr 2010 — higher-TF
agreement raises win-rate / cuts false signals).

Two parts:
  (a) ``aggregate_weekly`` — resample completed daily bars → weekly OHLC. Grouping = ISO week
      (year, ISO-week-number) so a week runs Mon→Sun (V2 used pandas ``W-FRI``; ISO-week is the
      pure, dependency-free equivalent — same Mon-anchored week, Friday is the last trading day).
      The CURRENT (latest) week is DROPPED unless it is known-complete, because an in-progress
      week's OHLC would change as more daily bars arrive = look-ahead. Completeness is inferred
      from the daily-bar dates only (no wall clock): the last week is kept only if a later week
      also exists in the data — i.e. we only ever trust a week once a subsequent week has begun.
  (b) ``compute_mtf_confluence`` — daily trend (close > MA(daily_fast) > MA(daily_slow)) AND
      weekly trend (weekly close > MA(weekly_fast) on weekly closes, weekly slope up). Both true
      → ALIGNED; daily-only true → DAILY_ONLY; neither → NONE.

V3 discipline (mirrors ``specialists/vcp.py`` / ``rs_rating.py``):
  - pure, no I/O, duck-typed bars; thresholds in frozen dataclasses (no magic numbers).
  - honest-None for insufficient/invalid data (never a fabricated alignment).
  - look-ahead safe: incomplete current week dropped; all MAs trailing-only.

family_scores 무관 (펀넬 vote = adapters, 측정후가중 V3 ⑤).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field
from datetime import date
from typing import Literal

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

MtfGrade = Literal["ALIGNED", "DAILY_ONLY", "NONE"]


@dataclass(frozen=True)
class WeeklyBar:
    """One aggregated weekly OHLCV bar, keyed by ISO (year, week)."""

    iso_year: int
    iso_week: int
    open: float
    high: float
    low: float
    close: float
    volume: float


@dataclass(frozen=True)
class WeeklyAggParams:
    """Aggregation thresholds."""

    min_daily_bars: int = 60       # need enough daily history for >= a few months of weeks
    drop_incomplete_week: bool = True  # never trust the in-progress latest week (look-ahead)


@dataclass(frozen=True)
class MtfParams:
    """Multi-timeframe trend thresholds (defaults = conventional MA pairs)."""

    daily_fast: int = 20           # daily MA fast
    daily_slow: int = 50           # daily MA slow
    weekly_fast: int = 10          # weekly MA on weekly closes (~10 weeks ≈ 50 daily)
    weekly_slope_lookback: int = 4  # weekly close vs this-many-weeks-ago for slope-up
    min_weeks: int = 12            # need at least this many COMPLETE weekly bars


@dataclass(frozen=True)
class MtfResult:
    """Multi-timeframe confluence facts + grade."""

    grade: MtfGrade
    is_aligned: bool               # grade == ALIGNED (daily ∧ weekly trend agree)
    daily_trend_up: bool
    weekly_trend_up: bool
    daily_close: float
    daily_ma_fast: float
    daily_ma_slow: float
    weekly_close: float
    weekly_ma_fast: float
    n_weeks: int
    reasons: list[str] = field(default_factory=list)


def _parse_date(d: str) -> date | None:
    """Parse a ``YYYYMMDD`` (or ``YYYY-MM-DD``) trading-date string. None on malformed."""
    s = d.strip().replace("-", "")
    if len(s) != 8 or not s.isdigit():
        return None
    try:
        return date(int(s[0:4]), int(s[4:6]), int(s[6:8]))
    except ValueError:
        return None


def aggregate_weekly(
    bars: Sequence[DailyBarLike], params: WeeklyAggParams | None = None
) -> list[WeeklyBar] | None:
    """Aggregate completed daily ``bars`` (oldest first) into weekly OHLC bars.

    Grouping = ISO (year, week): open = first day's open, high/low = week extremes, close = last
    day's close, volume = sum. The latest week present in the data is ALWAYS dropped when
    ``drop_incomplete_week`` (default) — a pure detector has no market calendar / as-of clock, so
    it cannot know whether the final week is genuinely complete (Friday after close) or still
    in-progress (a mid-week run). Dropping it unconditionally is the conservative look-ahead gate
    the funnel requires: it can only ever cost us one already-completed week (a false-negative,
    never a fabricated/peeking weekly bar). This DELIBERATELY differs from V2's pandas
    ``W-FRI`` + ``dropna()``, which keeps the final week unconditionally and would therefore emit
    a PARTIAL in-progress week on a mid-week scan = exactly the look-ahead we must avoid. Pass
    ``drop_incomplete_week=False`` only when the caller has already guaranteed the last bar is a
    week-closing (Friday) bar.

    Returns ``None`` for invalid/insufficient data (corrupt bar, too few bars, unparseable
    dates). The daily bars must already be the COMPLETED history (caller drops today's partial
    bar); this never reads a wall clock.
    """
    p = params or WeeklyAggParams()
    if len(bars) < p.min_daily_bars or not bars_finite_valid(bars):
        return None

    # group preserving chronological order of first appearance
    groups: dict[tuple[int, int], list[DailyBarLike]] = {}
    order: list[tuple[int, int]] = []
    for b in bars:
        d = _parse_date(b.date)
        if d is None:
            return None  # malformed date -> cannot bucket honestly
        iso = d.isocalendar()
        key = (iso.year, iso.week)
        if key not in groups:
            groups[key] = []
            order.append(key)
        groups[key].append(b)

    if not order:
        return None

    weekly: list[WeeklyBar] = []
    last_key = order[-1]
    for key in order:
        # drop the latest week unless a later week already exists (it is the last in `order`,
        # so it is by definition in-progress relative to the data we hold).
        if p.drop_incomplete_week and key == last_key:
            continue
        wk = groups[key]
        weekly.append(
            WeeklyBar(
                iso_year=key[0],
                iso_week=key[1],
                open=wk[0].open,
                high=max(x.high for x in wk),
                low=min(x.low for x in wk),
                close=wk[-1].close,
                volume=sum(x.volume for x in wk),
            )
        )
    return weekly


def _sma(values: Sequence[float], window: int) -> float | None:
    if window < 1 or len(values) < window:
        return None
    m = sum(values[-window:]) / window
    return m if math.isfinite(m) and m > 0 else None


def compute_mtf_confluence(
    bars: Sequence[DailyBarLike],
    *,
    agg_params: WeeklyAggParams | None = None,
    mtf_params: MtfParams | None = None,
) -> MtfResult | None:
    """Daily ∧ weekly trend confluence over COMPLETED daily ``bars`` (oldest first).

    Daily trend up = close > MA(daily_fast) > MA(daily_slow). Weekly trend up = weekly close >
    MA(weekly_fast) of weekly closes AND weekly close > the weekly close ``weekly_slope_lookback``
    weeks ago (slope up). ALIGNED = both; DAILY_ONLY = daily only; NONE = otherwise.

    Returns ``None`` for invalid/insufficient data (too few daily bars or fewer than
    ``min_weeks`` complete weekly bars, or degenerate MAs). look-ahead safe: weekly aggregation
    drops the in-progress week and all MAs are trailing.
    """
    mp = mtf_params or MtfParams()
    weekly = aggregate_weekly(bars, agg_params)
    if weekly is None or len(weekly) < mp.min_weeks:
        return None

    closes = [b.close for b in bars]
    daily_ma_fast = _sma(closes, mp.daily_fast)
    daily_ma_slow = _sma(closes, mp.daily_slow)
    if daily_ma_fast is None or daily_ma_slow is None:
        return None
    daily_close = closes[-1]

    weekly_closes = [w.close for w in weekly]
    weekly_ma_fast = _sma(weekly_closes, mp.weekly_fast)
    if weekly_ma_fast is None or len(weekly_closes) <= mp.weekly_slope_lookback:
        return None
    weekly_close = weekly_closes[-1]
    weekly_ref = weekly_closes[-1 - mp.weekly_slope_lookback]

    daily_trend_up = daily_close > daily_ma_fast > daily_ma_slow
    weekly_trend_up = weekly_close > weekly_ma_fast and weekly_close > weekly_ref

    if daily_trend_up and weekly_trend_up:
        grade: MtfGrade = "ALIGNED"
    elif daily_trend_up:
        grade = "DAILY_ONLY"
    else:
        grade = "NONE"

    reasons: list[str] = []
    if not daily_trend_up:
        reasons.append("daily_trend_not_up")
    if not weekly_trend_up:
        reasons.append("weekly_trend_not_up")

    return MtfResult(
        grade=grade,
        is_aligned=grade == "ALIGNED",
        daily_trend_up=daily_trend_up,
        weekly_trend_up=weekly_trend_up,
        daily_close=daily_close,
        daily_ma_fast=daily_ma_fast,
        daily_ma_slow=daily_ma_slow,
        weekly_close=weekly_close,
        weekly_ma_fast=weekly_ma_fast,
        n_weeks=len(weekly),
        reasons=reasons,
    )


__all__ = [
    "MtfGrade",
    "MtfParams",
    "MtfResult",
    "WeeklyAggParams",
    "WeeklyBar",
    "aggregate_weekly",
    "compute_mtf_confluence",
]
