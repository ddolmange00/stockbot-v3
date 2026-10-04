"""Exchange session boundaries shared by ingestion and scheduling.

No network or state writes. The installed calendar is cached per market;
unknown/out-of-range/closed dates are errors, never invented regular sessions.

KR days whose hours a cited source states (``KR_SPECIAL_SESSIONS`` — the CSAT
days and the years' first sessions from the KRX press releases) take the
regular open and completion from that table: the same file the deploy
calendar export reads (``stockbot_io.jobs.export_calendar``), so collector
labels, "before close" guards and the deploy calendar agree. The installed
exchange calendar must either state the same bounds for such a day or still
carry its era's regular hours (it lacks the day — exchange_calendars 4.13.2
knows the CSAT days only through 2020); any third value is a conflict between
the two sources and is refused, not resolved. A day the file names only as
``pending`` (special status announced, hours not yet) keeps the exchange
calendar's bounds.
"""

from __future__ import annotations

import json
from datetime import date, datetime, timedelta
from functools import lru_cache
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.markets.kr.calendar.kr_calendar import KR_AD_HOC_CLOSURES

_CALENDARS = {"KR": "XKRX", "US": "XNYS"}

#: The cited KR special-session table (one file; the deploy calendar export reads it too).
KR_SPECIAL_SESSIONS = (
    Path(__file__).resolve().parents[2]
    / "python" / "stockbot_io" / "normalize" / "kr_special_sessions.v1.json"
)
_SPECIAL_SCHEMA = "stockbot_kr_special_sessions.v1"
#: The seven phase minutes of a stated day (validated in full by the Rust calendar on export).
KR_PHASES = ("pre_open", "open_auction", "regular_open", "close_auction", "after_hours", "closed",
             "session_complete")
_KST = ZoneInfo("Asia/Seoul")


class SessionError(ValueError):
    """The calendar cannot supply a completed trading session."""


def load_kr_special_sessions(path: Path = KR_SPECIAL_SESSIONS) -> dict[str, Any]:
    """The cited special-session file, shape-checked; hours are validated by Rust on export."""
    try:
        document = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        raise SessionError(f"{path.name}: unreadable: {exc}") from exc
    if not isinstance(document, dict) or document.get("schema") != _SPECIAL_SCHEMA:
        raise SessionError(f"{path.name}: not a {_SPECIAL_SCHEMA} document")
    revision = document.get("revision")
    sources = document.get("sources")
    sessions = document.get("sessions")
    pending = document.get("pending", {})
    if not isinstance(revision, str) or not revision.strip():
        raise SessionError(f"{path.name}: blank revision")
    if not all(isinstance(part, dict) for part in (sources, sessions, pending)):
        raise SessionError(f"{path.name}: sources, sessions and pending must be objects")
    if set(sessions) & set(pending):
        raise SessionError(f"{path.name}: dates both stated and pending: {sorted(set(sessions) & set(pending))}")
    for day, entry in [*sessions.items(), *pending.items()]:
        try:
            valid = date.fromisoformat(day).isoformat() == day
        except ValueError:
            valid = False
        if not valid:
            raise SessionError(f"{path.name}: {day!r} is not YYYY-MM-DD")
        cited = entry.get("sources") if isinstance(entry, dict) else None
        if not cited or not isinstance(cited, list) or any(name not in sources for name in cited):
            raise SessionError(f"{path.name}: {day} must cite known sources")
    for day, entry in sessions.items():
        hours = entry.get("hours")
        if (not isinstance(hours, dict) or set(hours) != set(KR_PHASES)
                or not all(type(value) is int for value in hours.values())):
            raise SessionError(f"{path.name}: {day} needs all seven integer phase minutes")
        if not 0 <= hours["regular_open"] < hours["session_complete"] < 24 * 60:
            raise SessionError(f"{path.name}: {day} regular open must precede completion")
    for day, entry in pending.items():
        if "hours" in entry:
            raise SessionError(f"{path.name}: pending {day} must not carry hours")
    return document


@lru_cache(maxsize=1)
def _kr_stated_bounds() -> dict[str, tuple[int, int]]:
    """Checked-in table → date → (regular_open, session_complete) local minutes."""
    document = load_kr_special_sessions()
    return {
        day: (entry["hours"]["regular_open"], entry["hours"]["session_complete"])
        for day, entry in document["sessions"].items()
    }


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


def _parse_day(date_iso: str) -> date:
    day = date.fromisoformat(date_iso)
    if day.isoformat() != date_iso:
        raise ValueError("date must be YYYY-MM-DD")
    return day


def _kst_ns(day: date, minute: int) -> int:
    local = datetime(day.year, day.month, day.day, tzinfo=_KST) + timedelta(minutes=minute)
    return int(local.timestamp()) * 10**9


def _era_minute(times: Any, day: date) -> int:
    """The exchange calendar's regular time of ``day``'s era, in local minutes."""
    current = None
    for start, at in times:
        if start is None or start.date() <= day:
            current = at
    if current is None:
        raise SessionError(f"no exchange regular time covers {day}")
    return current.hour * 60 + current.minute


def _kr_bounds(calendar: Any, day: date, raw: tuple[int, int]) -> tuple[int, int]:
    """A cited KR day's bounds, or the exchange calendar's when the file does not state it."""
    stated = _kr_stated_bounds().get(day.isoformat())
    if stated is None:
        return raw
    cited = (_kst_ns(day, stated[0]), _kst_ns(day, stated[1]))
    lacking = (
        _kst_ns(day, _era_minute(calendar.open_times, day)),
        _kst_ns(day, _era_minute(calendar.close_times, day)),
    )
    if raw not in (cited, lacking):
        raise SessionError(
            f"KR {day}: the exchange calendar's regular bounds disagree with the cited special "
            f"session {stated[0] // 60:02d}:{stated[0] % 60:02d}-"
            f"{stated[1] // 60:02d}:{stated[1] % 60:02d} ({KR_SPECIAL_SESSIONS.name})"
        )
    return cited


@lru_cache(maxsize=1024)
def exchange_bounds_ns(market: str, date_iso: str) -> tuple[int, int]:
    """The installed exchange calendar's own regular open/close, before any cited table."""
    try:
        _parse_day(date_iso)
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
def session_bounds_ns(market: str, date_iso: str) -> tuple[int, int]:
    """Actual regular open/close: special opens, cited KR special sessions, DST and early closes."""
    raw = exchange_bounds_ns(market, date_iso)
    if market != "KR":
        return raw
    return _kr_bounds(exchange_calendar(market), _parse_day(date_iso), raw)


@lru_cache(maxsize=1024)
def session_close_on_or_before_ns(market: str, date_iso: str) -> int:
    """Range ingestion may end on a holiday; its last session must have closed."""
    try:
        _parse_day(date_iso)
        calendar = exchange_calendar(market)
        session = calendar.date_to_session(date_iso, direction="previous")
        while not is_trading_session(market, session.date().isoformat()):
            session = calendar.previous_session(session)
    except (ValueError, KeyError, ImportError) as exc:
        raise SessionError(f"{market} {date_iso}: calendar unavailable: {exc}") from exc
    return session_bounds_ns(market, session.date().isoformat())[1]


def exchange_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    """Trading dates and actual UTC close, in ascending order; no weekday fallback."""
    calendar = exchange_calendar(market)
    stated = _kr_stated_bounds() if market == "KR" else {}
    out = []
    for session in calendar.sessions_in_range(start.isoformat(), end.isoformat()):
        day = session.date()
        if not is_trading_session(market, day.isoformat()):
            continue
        close = int(calendar.session_close(session).value)
        if day.isoformat() in stated:
            raw = (int(calendar.session_open(session).value), close)
            close = _kr_bounds(calendar, day, raw)[1]
        out.append((day, close))
    return out
