"""US funnel gates v1 — data quality (look-ahead cut + bar integrity) and liquidity (U3).

Mirrors the KR gate ROLES (data_quality_gate / universe_filter) without importing them
(layer boundary — us_trade consumes trade.shared only). Thresholds are USD and injected
(env-sourced in the runner): hard gates stay minimal per the soft-gate philosophy — only
data garbage and true illiquidity are cut here; everything strategic is soft scoring.

L3 closure (us_flow/observe/research.md §4): the U2 parsers drop close<=0 rows only; this
gate additionally rejects pathological partial-zero rows (open/low<=0, high<low, non-finite)
so range/ATR math downstream never sees a fabricated-looking bar.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import date
from itertools import pairwise

from stockbot.shared.contracts.daily_bar import DailyBar


@dataclass(frozen=True)
class UsBarsVerdict:
    """Quality verdict over a symbol's daily history.

    ``bars`` = the usable COMPLETED-bar series (ascending, partial今日 bar cut). A failed
    verdict carries the reason — callers log it; nothing is silently dropped.
    """

    ok: bool
    bars: tuple[DailyBar, ...]
    reason: str | None = None


def _bar_is_sane(bar: DailyBar) -> bool:
    vals = (bar.open, bar.high, bar.low, bar.close)
    if not all(isinstance(v, (int, float)) and math.isfinite(v) and v > 0 for v in vals):
        return False
    if bar.high < bar.low:
        return False
    return (
        isinstance(bar.volume, (int, float))
        and math.isfinite(bar.volume)
        and bar.volume >= 0
    )


def check_us_bars_quality(
    bars: list[DailyBar],
    *,
    latest_completed: date,
    min_bars: int,
    max_stale_sessions_gap: int = 5,
) -> UsBarsVerdict:
    """Integrity + freshness verdict on a daily history.

    - LOOK-AHEAD CUT: bars dated after ``latest_completed`` (the newest COMPLETED US
      session at scan time — us_market_clock) are dropped; a partial today-bar must never
      feed momentum/RVOL math (DailyBar contract hazard, consumer-side duty).
    - INTEGRITY (L3): non-finite / non-positive / high<low rows fail the symbol (a broken
      row means the feed is lying — better to drop the symbol than to "fix" its data).
    - FRESHNESS: the newest completed bar must be ``latest_completed`` itself (KIS daily
      history has no holes for a live listing; a lagging tail = stale/halted symbol).
    - DEPTH: fewer than ``min_bars`` completed bars = insufficient history (honest
      insufficient-data verdict; scout treats absent signals as neutral, not as failure).
    """
    cutoff = latest_completed.strftime("%Y%m%d")
    completed = [b for b in bars if b.date <= cutoff]
    if not completed:
        return UsBarsVerdict(ok=False, bars=(), reason="no_completed_bars")
    for bar in completed:
        if not _bar_is_sane(bar):
            return UsBarsVerdict(
                ok=False, bars=(), reason=f"corrupt_bar:{bar.date}"
            )
    dates = [b.date for b in completed]
    if dates != sorted(set(dates)):
        return UsBarsVerdict(ok=False, bars=(), reason="unsorted_or_duplicate_dates")
    if completed[-1].date != cutoff:
        return UsBarsVerdict(
            ok=False, bars=tuple(completed), reason=f"stale_tail:{completed[-1].date}"
        )
    if len(completed) < min_bars:
        return UsBarsVerdict(
            ok=False, bars=tuple(completed), reason=f"short_history:{len(completed)}"
        )
    # max_stale_sessions_gap is a guard against pathological mid-series holes: any single
    # calendar gap wider than ~a week of sessions (halt/relisting) fails the symbol.
    for prev, cur in pairwise(completed):
        d0 = date(int(prev.date[:4]), int(prev.date[4:6]), int(prev.date[6:]))
        d1 = date(int(cur.date[:4]), int(cur.date[4:6]), int(cur.date[6:]))
        if (d1 - d0).days > max_stale_sessions_gap + 4:  # +weekend/holiday slack
            return UsBarsVerdict(
                ok=False, bars=tuple(completed), reason=f"history_hole:{prev.date}->{cur.date}"
            )
    return UsBarsVerdict(ok=True, bars=tuple(completed))


@dataclass(frozen=True)
class UsLiquidityVerdict:
    ok: bool
    adv20_usd: float | None = None  # 20-day average daily dollar volume (close*volume)
    reason: str | None = None


def check_us_liquidity(
    bars: tuple[DailyBar, ...],
    *,
    min_price_usd: float,
    min_adv_usd: float,
) -> UsLiquidityVerdict:
    """Local liquidity re-check on COMPLETED bars (server-side screen filters are
    point-in-time; this one is a 20-day average — the durable illiquidity cut).

    close*volume is an imputed dollar volume (official turnover units unconfirmed —
    research §6 P-U3-2), which is exactly what the KR filter does when the official
    turnover column is absent (universe_filter fallback pattern).
    """
    if not bars:
        return UsLiquidityVerdict(ok=False, reason="no_bars")
    last = bars[-1]
    if last.close < min_price_usd:
        return UsLiquidityVerdict(ok=False, reason=f"price_below_min:{last.close}")
    window = bars[-20:]
    adv = sum(b.close * b.volume for b in window) / len(window)
    if adv < min_adv_usd:
        return UsLiquidityVerdict(ok=False, adv20_usd=adv, reason=f"adv_below_min:{adv:.0f}")
    return UsLiquidityVerdict(ok=True, adv20_usd=adv)
