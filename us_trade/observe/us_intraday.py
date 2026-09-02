"""Pure US regular-session evidence for bounded intraday scan enrichment.

The full US universe remains a cheap completed-daily-bar scan.  This module only evaluates the
small shortlist selected by that pass, and it accepts already-fetched KIS minute bars so tests and
signal math have no network side effects.

KIS labels overseas minute bars on the exchange-local ET axis.  The newest row can still be
forming, therefore every calculation below first removes rows whose minute has not completed at
``now``.  Missing opening bars or insufficient history produce ``None`` rather than a guessed
opening price or time-adjusted volume.
"""
from __future__ import annotations

import hashlib
import math
from dataclasses import dataclass
from datetime import datetime, timedelta

from trade.shared.us_session import ET, US_REGULAR_OPEN

from us_trade.observe.providers.kis_us_quote_feed import UsMinuteBar

_REGULAR_SESSION_MINUTES = 390
_MIN_COMPLETED_BARS = 15


@dataclass(frozen=True)
class UsIntradayRequest:
    """Completed-session context required to evaluate one live US symbol."""

    symbol: str
    prior_close: float
    prior_high: float
    prior_low: float
    average_daily_volume20: float
    excd: str | None = None


@dataclass(frozen=True)
class UsIntradayThresholds:
    """Prior-first shadow thresholds; all values are observable raw-unit cuts."""

    gap_up_pct: float = 2.0
    gap_hold_buffer_pct: float = 1.0
    momentum_from_open_pct: float = 2.0
    projected_rvol: float = 2.0
    near_session_high_pct: float = 1.0

    def __post_init__(self) -> None:
        for name in (
            "gap_up_pct",
            "gap_hold_buffer_pct",
            "momentum_from_open_pct",
            "projected_rvol",
            "near_session_high_pct",
        ):
            value = getattr(self, name)
            if (
                isinstance(value, bool)
                or not isinstance(value, (int, float))
                or not math.isfinite(value)
                or value < 0
            ):
                raise ValueError(f"UsIntradayThresholds.{name} must be finite and >= 0")


@dataclass(frozen=True)
class UsIntradayEvidence:
    """One symbol's complete-minute regular-session facts."""

    symbol: str
    as_of: str
    open: float
    last: float
    session_high: float
    session_low: float
    volume: float
    vwap: float | None
    orb_high: float
    orb_low: float
    orb_high_15m: float
    orb_low_15m: float
    gap_pct: float
    return_from_open_pct: float
    projected_rvol: float
    near_session_high_pct: float
    completed_bars: int
    bar_revision: str


def _minute_start(bar: UsMinuteBar) -> datetime | None:
    try:
        return datetime.strptime(bar.date + bar.time, "%Y%m%d%H%M%S").replace(tzinfo=ET)
    except ValueError:
        return None


def _completed_regular_bars(
    bars: list[UsMinuteBar] | tuple[UsMinuteBar, ...], *, now: datetime,
) -> list[tuple[datetime, UsMinuteBar]]:
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("US intraday evidence requires a timezone-aware now")
    et_now = now.astimezone(ET)
    today = et_now.strftime("%Y%m%d")
    current_minute = et_now.replace(second=0, microsecond=0)
    out: list[tuple[datetime, UsMinuteBar]] = []
    for bar in bars:
        start = _minute_start(bar)
        if start is None or bar.date != today or start.time() < US_REGULAR_OPEN:
            continue
        # A label denotes that minute's start.  It is complete only after the next minute starts.
        if start + timedelta(minutes=1) > current_minute:
            continue
        out.append((start, bar))
    out.sort(key=lambda row: row[0])
    return out


def build_us_intraday_evidence(
    request: UsIntradayRequest,
    bars: list[UsMinuteBar] | tuple[UsMinuteBar, ...],
    *,
    now: datetime,
) -> UsIntradayEvidence | None:
    """Derive actual-open and time-adjusted-volume facts from completed regular bars.

    The 09:30 bar is mandatory: without it ``open`` and opening gap are unsupported.  At least
    15 complete rows are required so the 5m/15m opening ranges and a non-trivial elapsed-volume
    denominator exist.  Sparse later rows are allowed, but elapsed time rather than row count is
    used in the RVOL denominator so a halt cannot inflate projected volume.
    """
    for value in (
        request.prior_close,
        request.prior_high,
        request.prior_low,
        request.average_daily_volume20,
    ):
        if not math.isfinite(value) or value <= 0:
            return None
    completed = _completed_regular_bars(bars, now=now)
    if len(completed) < _MIN_COMPLETED_BARS:
        return None
    if completed[0][0].strftime("%H%M%S") != "093000":
        return None

    first_start = completed[0][0]
    latest_start = completed[-1][0]
    first5 = [bar for start, bar in completed if start < first_start + timedelta(minutes=5)]
    first15 = [bar for start, bar in completed if start < first_start + timedelta(minutes=15)]
    # ORB fields are exact wall-clock ranges, not "first N rows". A missing opening minute makes
    # the opening-range evidence incomplete, so the symbol is omitted from this enrichment pass.
    if len(first5) != 5 or len(first15) != 15:
        return None
    rows = [bar for _, bar in completed]
    elapsed_minutes = min(
        _REGULAR_SESSION_MINUTES,
        max(1, int((latest_start - first_start).total_seconds() // 60) + 1),
    )
    session_volume = math.fsum(max(0.0, bar.volume) for bar in rows)
    expected_volume = (
        request.average_daily_volume20 * elapsed_minutes / _REGULAR_SESSION_MINUTES
    )
    if session_volume <= 0 or expected_volume <= 0:
        return None

    opening = rows[0].open
    last = rows[-1].close
    if opening <= 0 or last <= 0:
        return None
    session_high = max(bar.high for bar in rows)
    session_low = min(bar.low for bar in rows)
    amounts = [
        bar.amount
        for bar in rows
        if bar.amount is not None and math.isfinite(bar.amount) and bar.amount >= 0
    ]
    # KIS eamt is the executed-notional numerator.  If any minute lacks it, do not stamp a
    # close-price proxy as VWAP; candidate type detection does not require VWAP.
    notional = math.fsum(amounts)
    vwap = (
        notional / session_volume
        if len(amounts) == len(rows) and notional > 0
        else None
    )
    gap_pct = (opening / request.prior_close - 1.0) * 100.0
    return_from_open_pct = (last / opening - 1.0) * 100.0
    near_high_pct = (session_high - last) / session_high * 100.0

    revision_payload = "|".join(
        f"{bar.date}{bar.time}:{bar.open}:{bar.high}:{bar.low}:{bar.close}:{bar.volume}"
        for bar in rows
    )
    return UsIntradayEvidence(
        symbol=request.symbol,
        as_of=latest_start.isoformat(),
        open=opening,
        last=last,
        session_high=session_high,
        session_low=session_low,
        volume=session_volume,
        vwap=vwap,
        orb_high=max(bar.high for bar in first5),
        orb_low=min(bar.low for bar in first5),
        orb_high_15m=max(bar.high for bar in first15),
        orb_low_15m=min(bar.low for bar in first15),
        gap_pct=gap_pct,
        return_from_open_pct=return_from_open_pct,
        projected_rvol=session_volume / expected_volume,
        near_session_high_pct=near_high_pct,
        completed_bars=len(rows),
        bar_revision="us-intraday-kis-" + hashlib.sha256(
            revision_payload.encode()
        ).hexdigest()[:24],
    )


def intraday_candidate_types(
    evidence: UsIntradayEvidence,
    *,
    prior_high: float,
    corporate_action_suspected: bool,
    thresholds: UsIntradayThresholds,
) -> tuple[str, ...]:
    """Map complete-minute facts to the shared candidate-type vocabulary."""
    types: list[str] = []
    if (
        not corporate_action_suspected
        and evidence.gap_pct >= thresholds.gap_up_pct
        and evidence.last >= prior_high
        and evidence.last >= evidence.open * (1.0 - thresholds.gap_hold_buffer_pct / 100.0)
    ):
        types.append("GAP_FOLLOW")
    if (
        not corporate_action_suspected
        and evidence.return_from_open_pct >= thresholds.momentum_from_open_pct
        and evidence.projected_rvol >= thresholds.projected_rvol
        and evidence.near_session_high_pct <= thresholds.near_session_high_pct
    ):
        types.append("INTRADAY_MOMENTUM")
    return tuple(types)


__all__ = [
    "UsIntradayEvidence",
    "UsIntradayRequest",
    "UsIntradayThresholds",
    "build_us_intraday_evidence",
    "intraday_candidate_types",
]
