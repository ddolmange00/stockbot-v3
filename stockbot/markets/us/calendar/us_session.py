"""US (NYSE/NASDAQ) market session calendar — ET-anchored mirror of ``market_session.py`` (U1).

The US system needs to know, for any instant, WHICH session phase is live and which trading
session is the latest COMPLETED one. Sessions (America/New_York, exchange schedule — the KIS
retail windows in ``us_flow/research.md §7-1`` are the KST projection of these same anchors):

  - pre-market      04:00-09:30 ET
  - regular         09:30-16:00 ET  (early-close days: 09:30-13:00 — 2026: Nov 27, Dec 24 only)
  - after-market    16:00-20:00 ET

DST is NOT hardcoded: all boundaries are ET wall-clock times and ``zoneinfo`` resolves the
UTC offset per-date (2026: DST 03-08~11-01 — pinned by tests, not by code).

This module is PURE (mirrors the KR module contract): it classifies a tz-aware instant and
picks the latest completed trading day from CALLER-SUPPLIED trading days / early-close days.
It never fetches a calendar itself — the holiday/early-close calendar provider is a separate
concern (U2) injected via the shared ``TradingDayCalendar`` Protocol
(``stockbot.markets.kr.calendar.market_session.TradingDayCalendar`` — reused, not redefined).
"""
from __future__ import annotations

from collections.abc import Iterable
from datetime import date, datetime
from datetime import time as dtime
from enum import StrEnum
from typing import Protocol
from zoneinfo import ZoneInfo

_ET = ZoneInfo("America/New_York")

# US exchange timezone SSOT — consumers must not re-declare ``ZoneInfo("America/New_York")``
# literals (drift path; same rule as ``market_session.KST``). Equal to ``MARKET_TIMEZONES["US"]``.
ET = _ET

# ── Canonical US session-time SSOT (ET wall-clock). Other modules import these public
# constants — literal re-declaration is forbidden (KR session-time SSOT rule, mirrored). ──
US_PRE_OPEN = dtime(4, 0)         # pre-market opens
US_REGULAR_OPEN = dtime(9, 30)    # regular session opens
US_REGULAR_CLOSE = dtime(16, 0)   # regular session closes -> today's daily bar is final
US_EARLY_CLOSE = dtime(13, 0)     # early-close days: regular closes here instead
US_AFTER_CLOSE = dtime(20, 0)     # after-market closes


class UsSessionPhase(StrEnum):
    """Where the US market is right now (scan/entry-relevant phases)."""

    PRE = "pre"            # 04:00-09:30 ET pre-market
    REGULAR = "regular"    # 09:30-16:00 ET (or -13:00 on early-close days)
    AFTER = "after"        # 16:00-20:00 ET (early-close days: 13:00-20:00)
    CLOSED = "closed"      # outside any session / non-trading day


def _to_et(now: datetime) -> datetime:
    if now.tzinfo is None:
        raise ValueError("us_session requires a timezone-aware datetime")
    return now.astimezone(_ET)


def _regular_close(early_close: bool) -> dtime:
    return US_EARLY_CLOSE if early_close else US_REGULAR_CLOSE


def us_session_phase(
    now: datetime, *, is_trading_day: bool, early_close: bool = False
) -> UsSessionPhase:
    """Classify a tz-aware instant into a UsSessionPhase. Non-trading day/weekend -> CLOSED.

    ``is_trading_day`` / ``early_close`` are the caller's verdicts for the ET date of ``now``
    (from the injected calendar) — this module does not know the holiday calendar on its own.
    On early-close days the regular session ends 13:00 ET and the after-market window starts
    there (exchange after-hours trading runs from the early close).
    """
    e = _to_et(now)
    if not is_trading_day:
        return UsSessionPhase.CLOSED
    t = e.time()
    close = _regular_close(early_close)
    if US_PRE_OPEN <= t < US_REGULAR_OPEN:
        return UsSessionPhase.PRE
    if US_REGULAR_OPEN <= t < close:
        return UsSessionPhase.REGULAR
    if close <= t < US_AFTER_CLOSE:
        return UsSessionPhase.AFTER
    return UsSessionPhase.CLOSED


def latest_completed_us_session(
    now: datetime,
    trading_days: Iterable[date],
    *,
    early_close_days: frozenset[date] | set[date] = frozenset(),
) -> date | None:
    """The most recent COMPLETED US trading day at ``now``, from injected ``trading_days``.

    Today (ET) counts as completed only once the regular session close has passed — 16:00 ET,
    or 13:00 ET when today is in ``early_close_days`` — AND today is in ``trading_days``;
    otherwise the latest trading day strictly before today. None if no eligible day.
    (Mirror of ``market_session.latest_completed_session``; after-market activity does not
    reopen the daily bar — the regular close finalizes it, same as the KRX closing auction.)
    """
    e = _to_et(now)
    today = e.date()
    today_complete = e.time() >= _regular_close(today in early_close_days)
    eligible = [d for d in trading_days if d < today or (d == today and today_complete)]
    return max(eligible) if eligible else None


# ── Display session (KIS 주간거래 included) ──────────────────────────────────────────────
# KIS daytime trading of US stocks is a distinct venue on the KST wall clock (10:00-16:00 KST on
# a US trading day). Moved here from the retired quote poll loop (``analysis/quote_poll.py``,
# STR-25 S3 2026-10-03) — the company analysis is its only consumer.
_KST = ZoneInfo("Asia/Seoul")
US_DAY_OPEN_KST = dtime(10, 0)
US_DAY_CLOSE_KST = dtime(16, 0)


class UsDisplayCalendar(Protocol):
    """The two calendar verdicts :func:`expected_us_display_session` needs (``UsTradingCalendar``)."""

    def is_trading_day(self, day: date) -> bool: ...

    def is_early_close_day(self, day: date) -> bool: ...


def expected_us_display_session(now: datetime, calendar: UsDisplayCalendar) -> str:
    """Return the only US session that may be labelled current at ``now``.

    KIS daytime trading is a distinct 10:00-16:00 KST venue. PRE/REGULAR/AFTER/CLOSED
    come from the shared ET calendar, including holidays and early closes.
    """
    if now.tzinfo is None or now.utcoffset() is None:
        raise ValueError("now must include timezone")
    kst = now.astimezone(_KST)
    if (
        US_DAY_OPEN_KST <= kst.time().replace(tzinfo=None) < US_DAY_CLOSE_KST
        and calendar.is_trading_day(kst.date())
    ):
        return "DAY"
    et_now = now.astimezone(ET)
    return us_session_phase(
        now,
        is_trading_day=calendar.is_trading_day(et_now.date()),
        early_close=calendar.is_early_close_day(et_now.date()),
    ).name
