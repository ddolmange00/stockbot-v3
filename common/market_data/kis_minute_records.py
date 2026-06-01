"""KIS minute-bar response parser (inquire-time-itemchartprice, FHKST03010200).

Parses the ``output2`` 1-minute OHLCV block into chronological ``MinuteBar`` rows.
The first consumer is the discord scanner's reject_tracker forward verdict (2차 분봉
정밀 판정), which needs tz-aware bars; this parser therefore lives in ``common/`` so
**both** processes can import it (v3_discord cannot import v3_trader). This is the
documented "read-only KIS 1차요소(records) → common 승격" path (architecture.md).

Field names are LIVE-confirmed (2026-06-01 KST paper probe, principle A — not guessed):

  output2[].stck_bsop_date  -> date  (YYYYMMDD)
           .stck_cntg_hour  -> time  (HHMMSS, KST)
           .stck_oprc       -> open
           .stck_hgpr       -> high
           .stck_lwpr       -> low
           .stck_prpr       -> close (minute close = 현재가 at that minute; NO stck_clpr key)
           .cntg_vol        -> volume (PER-MINUTE, not cumulative)

Probe facts: output2 is a list of 30 bars/call, **NEWEST-FIRST**; this parser builds a
tz-aware KST ``timestamp`` from date+time and sorts ascending so ``bars[-1]`` is the most
recent (forward.compute_forward_windows expects chronological + tz-aware). Full-day
09:00-15:30 (390 bars) requires ~13 paginated calls (step FID_INPUT_HOUR_1 back); this
parser handles one page; the caller concatenates pages then parses (or parses each).

Robustness contract (mirrors kis_daily_records): a minute bar is BASELINE data, not
cost-basis — a malformed/unparseable row is SKIPPED (logged), an empty/garbage payload
yields ``[]``. No fabricated bar enters the window. A zero-volume minute (no trades) is
KEPT (volume>=0) since it is a legitimate illiquid minute, not corruption.

``MinuteBar`` satisfies the ``MinuteBarLike`` protocol in
v3_discord/scanner/reject_tracker/forward.py (timestamp / high / low).
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass
from datetime import datetime
from zoneinfo import ZoneInfo

from common.utils.time_utils import MARKET_TIMEZONES

logger = logging.getLogger(__name__)


@dataclass(frozen=True)
class MinuteBar:
    """One 1-minute OHLCV bar from KIS output2, with a tz-aware KST timestamp."""

    timestamp: datetime  # tz-aware (exchange-local), bar's minute
    open: float          # stck_oprc
    high: float          # stck_hgpr
    low: float           # stck_lwpr
    close: float         # stck_prpr
    volume: float        # cntg_vol (per-minute)


def _to_float(value: object) -> float | None:
    if value is None:
        return None
    s = str(value).replace(",", "").strip()
    if not s:
        return None
    try:
        return float(s)
    except ValueError:
        return None


def _finite_positive(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def _parse_timestamp(date: str, hhmmss: str, tz: ZoneInfo) -> datetime | None:
    """Build a tz-aware datetime from YYYYMMDD + HHMMSS, or None if either is malformed."""
    if len(date) != 8 or not date.isdigit():
        return None
    if len(hhmmss) != 6 or not hhmmss.isdigit():
        return None
    try:
        return datetime(
            int(date[0:4]), int(date[4:6]), int(date[6:8]),
            int(hhmmss[0:2]), int(hhmmss[2:4]), int(hhmmss[4:6]),
            tzinfo=tz,
        )
    except ValueError:
        return None  # e.g. hour 24, month 13 — skip rather than fabricate


def parse_minute_bars(payload: dict, *, market: str = "KR") -> list[MinuteBar]:
    """Parse output2 minute bars, chronological (oldest first). Skips malformed rows.

    A row is kept only when its timestamp (date+time) parses, all OHLC prices are finite
    and positive, and volume is finite and non-negative (0 = legitimate no-trade minute).
    Anything else is skipped with a log line.
    """
    tz_name = MARKET_TIMEZONES.get(market)
    if tz_name is None:
        raise ValueError(f"unknown market {market!r} (no timezone)")
    tz = ZoneInfo(tz_name)

    rows = payload.get("output2") or []
    if not isinstance(rows, list):
        return []

    bars: list[MinuteBar] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        hhmmss = str(row.get("stck_cntg_hour", "")).strip()
        ts = _parse_timestamp(date, hhmmss, tz)
        if ts is None:
            logger.warning("kis minute bar %s %s has unparseable timestamp, skipping",
                           date, hhmmss)
            continue
        o = _finite_positive(_to_float(row.get("stck_oprc")))
        h = _finite_positive(_to_float(row.get("stck_hgpr")))
        low = _finite_positive(_to_float(row.get("stck_lwpr")))
        c = _finite_positive(_to_float(row.get("stck_prpr")))
        vol = _to_float(row.get("cntg_vol"))
        if o is None or h is None or low is None or c is None:
            logger.warning("kis minute bar %s %s has unusable OHLC, skipping", date, hhmmss)
            continue
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            logger.warning("kis minute bar %s %s has unusable volume, skipping", date, hhmmss)
            continue
        bars.append(MinuteBar(timestamp=ts, open=o, high=h, low=low, close=c, volume=vol))

    bars.sort(key=lambda b: b.timestamp)  # KIS returns newest-first -> chronological

    # Dedupe by timestamp. A single page has no dupes, but a caller that concatenates
    # the 13 paginated output2 lists (FID_INPUT_HOUR_1 stepping) can repeat a boundary
    # minute; the same (date,time) is the same bar, so keep the first and drop repeats —
    # otherwise downstream bar_count (forward window degraded check) would inflate.
    deduped: list[MinuteBar] = []
    seen: set[datetime] = set()
    for bar in bars:
        if bar.timestamp in seen:
            continue
        seen.add(bar.timestamp)
        deduped.append(bar)
    return deduped


__all__ = ["MinuteBar", "parse_minute_bars"]
