"""Exchange session boundaries shared by ingestion and scheduling.

No network or state writes. The installed calendar is cached per market;
unknown/out-of-range/closed dates are errors, never invented regular sessions.
"""

from __future__ import annotations

from datetime import date
from functools import lru_cache
from typing import Any

from stockbot.markets.kr.calendar.kr_calendar import KR_AD_HOC_CLOSURES

_CALENDARS = {"KR": "XKRX", "US": "XNYS"}


class SessionError(ValueError):
    """The calendar cannot supply a completed trading session."""


@lru_cache(maxsize=2)
def exchange_calendar(market: str) -> Any:
    try:
        name = _CALENDARS[market]
    except KeyError:
        raise SessionError(f"unknown calendar market: {market}") from None
    import exchange_calendars as xc

    return xc.get_calendar(name)


def is_trading_session(market: str, date_iso: str) -> bool:
    """Use the existing measured KR closures until the packaged calendar absorbs them."""
    calendar = exchange_calendar(market)
    return bool(calendar.is_session(date_iso)) and not (
        market == "KR" and date_iso.replace("-", "") in KR_AD_HOC_CLOSURES
    )


@lru_cache(maxsize=1024)
def session_bounds_ns(market: str, date_iso: str) -> tuple[int, int]:
    """Actual regular open/close, including special opens, DST and early closes."""
    try:
        day = date.fromisoformat(date_iso)
        if day.isoformat() != date_iso:
            raise ValueError("date must be YYYY-MM-DD")
        calendar = exchange_calendar(market)
        if not is_trading_session(market, date_iso):
            raise SessionError(f"{market} {date_iso} is not a trading session")
        return (
            int(calendar.session_open(date_iso).value),
            int(calendar.session_close(date_iso).value),
        )
    except SessionError:
        raise
    except (ValueError, KeyError, ImportError) as exc:
        raise SessionError(f"{market} {date_iso}: calendar unavailable: {exc}") from exc


@lru_cache(maxsize=1024)
def session_close_on_or_before_ns(market: str, date_iso: str) -> int:
    """Range ingestion may end on a holiday; its last session must have closed."""
    try:
        day = date.fromisoformat(date_iso)
        if day.isoformat() != date_iso:
            raise ValueError("date must be YYYY-MM-DD")
        calendar = exchange_calendar(market)
        session = calendar.date_to_session(date_iso, direction="previous")
        while not is_trading_session(market, session.date().isoformat()):
            session = calendar.previous_session(session)
        return int(calendar.session_close(session).value)
    except (ValueError, KeyError, ImportError) as exc:
        raise SessionError(f"{market} {date_iso}: calendar unavailable: {exc}") from exc


def exchange_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    """Trading dates and actual UTC close, in ascending order; no weekday fallback."""
    calendar = exchange_calendar(market)
    return [
        (session.date(), int(calendar.session_close(session).value))
        for session in calendar.sessions_in_range(start.isoformat(), end.isoformat())
        if is_trading_session(market, session.date().isoformat())
    ]
