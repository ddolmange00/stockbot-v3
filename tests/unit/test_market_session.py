"""MarketSessionCalendar (SCAN-1) tests — pure phase classification + latest completed session."""
from __future__ import annotations

from datetime import date, datetime, timezone
from zoneinfo import ZoneInfo

import pytest

from engine.shared.market_data.market_session import (
    KST,
    ScanProfile,
    SessionPhase,
    latest_completed_session,
    resolve_scan_profile,
    session_phase,
)
from engine.shared.utils.time_utils import MARKET_TIMEZONES

UTC = timezone.utc  # noqa: UP017


def _at(h: int, m: int, *, day: int = 4) -> datetime:
    """2026-06-{day} HH:MM KST expressed as a UTC instant (KST = UTC+9)."""
    # KST HH:MM -> UTC is HH-9 (same day if h>=9, prev day otherwise). Keep it simple: build KST.
    from zoneinfo import ZoneInfo
    return datetime(2026, 6, day, h, m, tzinfo=ZoneInfo("Asia/Seoul"))


# --------------------------------------------------------------------------- #
# session_phase
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize(
    "h,m,expected",
    [
        (7, 30, SessionPhase.CLOSED),       # before NXT pre
        (8, 0, SessionPhase.NXT_PRE),       # NXT pre opens
        (8, 30, SessionPhase.NXT_PRE),      # launchd premarket scan time
        (8, 50, SessionPhase.PRE_OPEN),     # KRX call auction tail
        (9, 0, SessionPhase.CONTINUOUS),    # continuous opens
        (12, 0, SessionPhase.CONTINUOUS),   # midday
        (15, 19, SessionPhase.CONTINUOUS),  # just before continuous close
        (15, 20, SessionPhase.CLOSING),     # KRX closing auction
        (15, 35, SessionPhase.CLOSING),     # handoff window
        (15, 40, SessionPhase.NXT_AFTER),   # NXT after opens
        (19, 59, SessionPhase.NXT_AFTER),   # last after-market minute
        (20, 0, SessionPhase.CLOSED),       # NXT after closes
        (22, 0, SessionPhase.CLOSED),       # night
    ],
)
def test_session_phase_boundaries(h, m, expected):
    assert session_phase(_at(h, m), is_trading_day=True) is expected


def test_non_trading_day_always_closed():
    for h, m in [(8, 30), (10, 0), (15, 40)]:
        assert session_phase(_at(h, m), is_trading_day=False) is SessionPhase.CLOSED


def test_naive_datetime_raises():
    with pytest.raises(ValueError, match="timezone-aware"):
        session_phase(datetime(2026, 6, 4, 10, 0), is_trading_day=True)


def test_utc_instant_converted_to_kst():
    # 2026-06-04 05:00 UTC = 14:00 KST -> CONTINUOUS
    assert session_phase(datetime(2026, 6, 4, 5, 0, tzinfo=UTC), is_trading_day=True) is SessionPhase.CONTINUOUS


# --------------------------------------------------------------------------- #
# resolve_scan_profile
# --------------------------------------------------------------------------- #

@pytest.mark.parametrize(
    "h,m,expected",
    [
        (8, 30, ScanProfile.NXT_PRE),
        (8, 50, ScanProfile.PREMARKET_DAILY),
        (10, 0, ScanProfile.INTRADAY_HOT),
        (15, 25, ScanProfile.CLOSE_REVIEW),
        (16, 0, ScanProfile.NXT_AFTER),
        (22, 0, ScanProfile.OFF),
    ],
)
def test_resolve_scan_profile(h, m, expected):
    assert resolve_scan_profile(_at(h, m), is_trading_day=True) is expected


def test_resolve_off_on_non_trading_day():
    assert resolve_scan_profile(_at(10, 0), is_trading_day=False) is ScanProfile.OFF


# --------------------------------------------------------------------------- #
# latest_completed_session
# --------------------------------------------------------------------------- #

_DAYS = [date(2026, 6, 1), date(2026, 6, 2), date(2026, 6, 4)]  # 06-03 holiday (선거)


def test_latest_before_close_is_prior_day():
    # 06-04 14:00 (continuous, not yet 15:30) -> today not complete -> latest = 06-02
    assert latest_completed_session(_at(14, 0), _DAYS) == date(2026, 6, 2)


def test_latest_after_close_includes_today():
    # 06-04 16:00 (after 15:30) and 06-04 is a trading day -> today complete
    assert latest_completed_session(_at(16, 0), _DAYS) == date(2026, 6, 4)


def test_latest_at_exactly_1530_includes_today():
    assert latest_completed_session(_at(15, 30), _DAYS) == date(2026, 6, 4)


def test_latest_today_not_a_trading_day_falls_back():
    # 06-03 (holiday, not in _DAYS) 16:00 -> today not in set -> latest = 06-02
    assert latest_completed_session(_at(16, 0, day=3), _DAYS) == date(2026, 6, 2)


def test_latest_empty_trading_days_none():
    assert latest_completed_session(_at(16, 0), []) is None


def test_latest_naive_raises():
    with pytest.raises(ValueError, match="timezone-aware"):
        latest_completed_session(datetime(2026, 6, 4, 16, 0), _DAYS)


# --- R6-A: public KST tz SSOT (consumers import instead of re-declaring ZoneInfo) ---


def test_public_kst_equals_asia_seoul():
    assert ZoneInfo("Asia/Seoul") == KST


def test_public_kst_matches_market_timezones_kr():
    # The value consumers were re-declaring as ZoneInfo(MARKET_TIMEZONES["KR"]).
    assert ZoneInfo(MARKET_TIMEZONES["KR"]) == KST
