"""KIS daily-bar response parser (inquire-daily-itemchartprice, FHKST03010100).

Parses the ``output2`` daily-OHLCV block into chronological ``DailyBar`` rows for the
indicator feed (ATR / RVOL baseline). Field names are the V2-confirmed KIS keys:

  output2[].stck_bsop_date  -> date (YYYYMMDD, trading day)
           .stck_oprc       -> open
           .stck_hgpr       -> high
           .stck_lwpr       -> low
           .stck_clpr       -> close
           .acml_vol        -> volume (full-day cumulative)

KIS returns output2 newest-first; this parser sorts ascending so ``bars[-1]`` is the
most recent bar (the indicator math expects chronological order).

Robustness contract: a daily bar is BASELINE data, not cost-basis — a malformed or
incomplete row is SKIPPED (logged) rather than raised, and an empty/garbage payload
yields ``[]``. The indicator feed then returns None for that symbol (the honest
no-entry path) instead of crashing the loop. This differs from the holdings parser,
where a bad row corrupts real P&L and must fail loud (BalanceParseError).
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass

from v3_trader.execution.kis_order_records import _to_float

logger = logging.getLogger(__name__)


@dataclass(frozen=True)
class DailyBar:
    """One completed (or, for today, partial) daily OHLCV bar from KIS output2."""

    date: str       # stck_bsop_date, YYYYMMDD
    open: float     # stck_oprc
    high: float     # stck_hgpr
    low: float      # stck_lwpr
    close: float    # stck_clpr
    volume: float   # acml_vol


def _finite_positive(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def parse_daily_bars(payload: dict) -> list[DailyBar]:
    """Parse output2 daily bars, chronological (oldest first). Skips malformed rows.

    A row is kept only when its date and all OHLC prices are finite and positive and
    its volume is finite and non-negative. Anything else is skipped with a log line —
    no fabricated bar enters the indicator window.
    """
    rows = payload.get("output2") or []
    if not isinstance(rows, list):
        return []

    bars: list[DailyBar] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        if len(date) != 8 or not date.isdigit():
            continue
        o = _finite_positive(_to_float(row.get("stck_oprc")))
        h = _finite_positive(_to_float(row.get("stck_hgpr")))
        low = _finite_positive(_to_float(row.get("stck_lwpr")))
        c = _finite_positive(_to_float(row.get("stck_clpr")))
        vol = _to_float(row.get("acml_vol"))
        if o is None or h is None or low is None or c is None:
            logger.warning("kis daily bar %s has unusable OHLC, skipping", date)
            continue
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            logger.warning("kis daily bar %s has unusable volume, skipping", date)
            continue
        bars.append(DailyBar(date=date, open=o, high=h, low=low, close=c, volume=vol))

    bars.sort(key=lambda b: b.date)  # KIS returns newest-first -> chronological
    return bars
