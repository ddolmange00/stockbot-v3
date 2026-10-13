"""Completed KRX 1-minute sessions from the canonical lake (``bars/market=KR/tf=M1/date=<D>``).

The minute backfill (``scripts/ops/backfill_minute_bars.py`` → ``stockbot_io.providers.kis_minute``)
pages the same KIS TR the analysis pages for a past session — ``FHKST03010230`` with
``FID_COND_MRKT_DIV_CODE=J``, ``FID_PW_DATA_INCU_YN=Y``, ``FID_FAKE_TICK_INCU_YN=N``, 15:30 anchor,
cursor = earliest label - 1 minute, the requested day's rows only — and writes a symbol's day **only
when it received the whole day** (a half day is ``incomplete``, not rows). So a symbol's rows in a
day partition are that session's complete bar set, and the analysis can read them instead of paging
KIS again (4 calls a session).

Same bars, checked (2026-09-28, 005930 · 068930, sessions 09-17..09-23): every 1-minute label,
open/high/low/close and volume equal what the analysis' own KIS pager stored. Two definitional
differences, neither reaching the analysis' bars:

* the lake drops a zero-volume row (not a bar). The analysis pager asks with fake ticks excluded,
  and KIS returned no zero-volume row in the sessions compared, so both sides hold the same labels;
* ``turnover`` = the day's cumulative ``acml_tr_pbmn`` differenced per minute (the analysis'
  ``MinuteBar`` has no turnover — it is not read here).

Point in time: a row is used only when it was available at the analysis cut-off
(``pit_available_at_ns``); of several revisions of one minute the newest available one is used.
A session with any minute not yet available at the cut-off is not served from the lake (the caller
pages KIS for it, as before) — the lake never shortens a session.

Not served (``None``, the caller pages KIS): no committed partition for the day, the symbol is not
in it, a quarantined file in the partition, or the lake reader (``stockcore``) is not importable.

Only the symbol's rows cross into Python (``stockcore.lake_read_bars_instrument``: the files verified
as a whole-partition read verifies them, row groups that cannot hold the symbol left undecoded).
"""
from __future__ import annotations

import logging
from dataclasses import dataclass
from datetime import datetime
from decimal import Decimal
from pathlib import Path
from zoneinfo import ZoneInfo

from stockbot.markets.kr.feed.kis_minute_records import MinuteBar

logger = logging.getLogger(__name__)

_KST = ZoneInfo("Asia/Seoul")
_DATASET = "bars"
_NS = 1_000_000_000


@dataclass(frozen=True)
class LakeMinuteSession:
    """One symbol's completed session as the lake holds it."""

    date: str                      # YYYYMMDD (KRX trading date)
    bars: tuple[MinuteBar, ...]    # chronological, bar-start timestamps in KST
    revision: str                  # ``lake:bars/market=KR/tf=M1/date=<D>@gen<N>`` — the provenance


def _price(raw: int, scale: int) -> float:
    # Decimal → float is the correctly rounded value of the decimal price, the same float the KIS
    # pager gets from parsing the price text (KR prices are integers: scale 0).
    return float(Decimal(int(raw)).scaleb(-int(scale)))


def read_lake_minute_session(
    lake_root: str | Path, symbol: str, date_yyyymmdd: str, *, cutoff: datetime,
) -> LakeMinuteSession | None:
    """``symbol``'s 1-minute bars of the KRX session ``date_yyyymmdd`` from the lake, or ``None``."""
    if cutoff.tzinfo is None or cutoff.utcoffset() is None:
        raise ValueError("cutoff must include timezone")
    try:
        import stockcore  # the PyO3 lake reader
    except ImportError:
        logger.info("lake reader (stockcore) not importable; minute sessions come from KIS")
        return None
    day = f"{date_yyyymmdd[:4]}-{date_yyyymmdd[4:6]}-{date_yyyymmdd[6:8]}"
    partition = f"market=KR/tf=M1/date={day}"
    root = str(lake_root)
    try:
        if stockcore.lake_current_generation(root, _DATASET, partition) is None:
            return None
        # This symbol's rows only (row groups pruned by instrument_id in Rust): reading the whole day
        # (~600k rows as dicts) peaked at 1,111 MB for one session (af 2026-10-13, lead 46 inventory #1).
        outcome = stockcore.lake_read_bars_instrument(root, "KR", "M1", day, symbol)
    except Exception as exc:  # the reader's error types are its own; any of them = not served
        logger.warning("lake %s unreadable (%r); minute session comes from KIS", partition, exc)
        return None
    if outcome["quarantined"]:
        logger.warning(
            "lake %s has quarantined files %s; minute session comes from KIS",
            partition, outcome["quarantined"][:3],
        )
        return None
    cutoff_ns = int(cutoff.timestamp()) * _NS + cutoff.microsecond * 1_000
    newest: dict[int, dict] = {}
    for row in outcome["rows"]:
        if row["instrument_id"] != symbol:
            continue
        if int(row["pit_available_at_ns"]) > cutoff_ns:
            return None  # part of this session was not known at the cut-off
        held = newest.get(int(row["ts_ns"]))
        if held is None or int(row["revision"]) > int(held["revision"]):
            newest[int(row["ts_ns"])] = row
    if not newest:
        return None
    bars = tuple(
        MinuteBar(
            timestamp=datetime.fromtimestamp(ts_ns // _NS, _KST),
            open=_price(row["open"], row["price_scale"]),
            high=_price(row["high"], row["price_scale"]),
            low=_price(row["low"], row["price_scale"]),
            close=_price(row["close"], row["price_scale"]),
            volume=float(row["volume"]),
        )
        for ts_ns, row in sorted(newest.items())
    )
    if any(bar.timestamp.strftime("%Y%m%d") != date_yyyymmdd for bar in bars):
        logger.warning("lake %s holds rows of another date for %s; ignored", partition, symbol)
        return None
    return LakeMinuteSession(
        date=date_yyyymmdd,
        bars=bars,
        revision=f"lake:{_DATASET}/{partition}@gen{outcome['generation']}",
    )


__all__ = ["LakeMinuteSession", "read_lake_minute_session"]
