"""US market clock — wires the calendar into the pure session kernel (U2 glue).

``trade/shared/us_session.py`` is deliberately calendar-blind (it takes the caller's
``is_trading_day``/``early_close`` verdicts); this module is the caller: it resolves the
ET date of an instant, asks the injected calendar, and delegates. Keeping the glue here
(us_trade/observe — the layer that owns data sources) preserves the kernel's purity.
"""
from __future__ import annotations

from datetime import date, datetime, timedelta

from stockbot.markets.kr.calendar.market_session import TradingDayCalendar
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import (
    ET,
    UsSessionPhase,
    latest_completed_us_session,
    us_session_phase,
)


def _to_et(now: datetime) -> datetime:
    if now.tzinfo is None:
        raise ValueError("us_market_clock requires a timezone-aware datetime")
    return now.astimezone(ET)


def us_phase(now: datetime, calendar: TradingDayCalendar) -> UsSessionPhase:
    """Session phase at ``now`` under ``calendar``'s verdict for the ET date.

    Protocol contract honored: ``is_open_day`` may answer ``None`` (unknown) — the consumer
    falls back to weekday-only, never fabricating a holiday verdict. ``early_close`` is taken
    from the calendar's additive ``is_early_close_day`` when present (``UsTradingCalendar``);
    a plain Protocol calendar without it yields the conservative-for-scanning full-session
    assumption (16:00 close).
    """
    et_now = _to_et(now)
    verdict = calendar.is_open_day(et_now.strftime("%Y%m%d"))
    is_trading_day = et_now.weekday() < 5 if verdict is None else verdict
    early_close = False
    early_fn = getattr(calendar, "is_early_close_day", None)
    if is_trading_day and callable(early_fn):
        early_close = bool(early_fn(et_now.date()))
    return us_session_phase(now, is_trading_day=is_trading_day, early_close=early_close)


def latest_completed_session(
    now: datetime, calendar: UsTradingCalendar, *, lookback_days: int = 10
) -> date | None:
    """Most recent COMPLETED US trading day at ``now`` (rule calendar → session kernel).

    ``lookback_days`` bounds the enumeration window; 10 calendar days always contain a
    trading day (the longest NYSE closure span is a 4-day holiday weekend). None only when
    the window truly holds no completed session (e.g. absurdly small ``lookback_days``).
    """
    et_today = _to_et(now).date()
    days = calendar.trading_days_between(et_today - timedelta(days=lookback_days), et_today)
    early = frozenset(d for d in days if calendar.is_early_close_day(d))
    return latest_completed_us_session(now, days, early_close_days=early)
