"""US market clock tests (U2 glue — calendar → session kernel 배선).

분기 테이블(원칙 H):
- us_phase: 정규일 4상 · 단축장 13:00 경계(REGULAR→AFTER) · 휴장일 CLOSED ·
  is_open_day=None → 주중 fallback(평일/주말) · early_close 메서드 없는 Protocol 캘린더 =
  전일장 가정 · naive datetime ValueError
- latest_completed_session: 단축장 당일 13:00 경과 = 완료 · 미경과 = 전 거래일(휴일 건너뜀) ·
  주말은 직전 완료 거래일
"""
from __future__ import annotations

from datetime import date, datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.calendar.us_session import UsSessionPhase
from stockbot.markets.us.us_market_clock import latest_completed_session, us_phase

ET = ZoneInfo("America/New_York")
KST = ZoneInfo("Asia/Seoul")
_CAL = UsTradingCalendar()


def _et(y, m, d, hh, mm) -> datetime:
    return datetime(y, m, d, hh, mm, tzinfo=ET)


# ── us_phase ─────────────────────────────────────────────────────────────────────


def test_phase_regular_trading_day_all_windows():
    day = (2026, 7, 6)  # Monday after the July-4th weekend
    assert us_phase(_et(*day, 5, 0), _CAL) is UsSessionPhase.PRE
    assert us_phase(_et(*day, 10, 0), _CAL) is UsSessionPhase.REGULAR
    assert us_phase(_et(*day, 15, 59), _CAL) is UsSessionPhase.REGULAR
    assert us_phase(_et(*day, 16, 0), _CAL) is UsSessionPhase.AFTER
    assert us_phase(_et(*day, 21, 0), _CAL) is UsSessionPhase.CLOSED


def test_phase_early_close_day_boundary():
    # 2026-12-24 (Thu) = 13:00 ET early close.
    assert us_phase(_et(2026, 12, 24, 12, 59), _CAL) is UsSessionPhase.REGULAR
    assert us_phase(_et(2026, 12, 24, 13, 0), _CAL) is UsSessionPhase.AFTER


def test_phase_holiday_closed():
    assert us_phase(_et(2026, 7, 3, 10, 0), _CAL) is UsSessionPhase.CLOSED


def test_phase_kst_instant_resolves_et_date():
    # KST 2026-07-07 00:00 = ET 2026-07-06 11:00 — the ET date (7/6, Monday) governs.
    assert us_phase(datetime(2026, 7, 7, 0, 0, tzinfo=KST), _CAL) is UsSessionPhase.REGULAR


class _UnknownCalendar:
    """Protocol-only calendar: always unknown, no early-close method."""

    def is_open_day(self, yyyymmdd: str):
        return None


def test_phase_none_verdict_falls_back_to_weekday_only():
    cal = _UnknownCalendar()
    assert us_phase(_et(2026, 7, 3, 10, 0), cal) is UsSessionPhase.REGULAR  # Friday, unknown
    assert us_phase(_et(2026, 7, 4, 10, 0), cal) is UsSessionPhase.CLOSED   # Saturday


class _OpenNoEarlyClose:
    def is_open_day(self, yyyymmdd: str):
        return True


def test_phase_calendar_without_early_close_method_assumes_full_session():
    assert us_phase(_et(2026, 12, 24, 13, 30), _OpenNoEarlyClose()) is UsSessionPhase.REGULAR


def test_phase_naive_datetime_rejected():
    with pytest.raises(ValueError):
        us_phase(datetime(2026, 7, 6, 10, 0), _CAL)


# ── latest_completed_session ─────────────────────────────────────────────────────


def test_latest_completed_early_close_day_completes_at_1300():
    # 2026-11-27 (Black Friday, early close). 11/26 = Thanksgiving holiday.
    assert latest_completed_session(_et(2026, 11, 27, 13, 5), _CAL) == date(2026, 11, 27)
    assert latest_completed_session(_et(2026, 11, 27, 12, 0), _CAL) == date(2026, 11, 25)


def test_latest_completed_weekend_skips_holiday():
    # Saturday 7/4/2026; 7/3 = holiday → latest completed = Thursday 7/2.
    assert latest_completed_session(_et(2026, 7, 4, 10, 0), _CAL) == date(2026, 7, 2)


def test_latest_completed_regular_day_before_close_is_previous_day():
    assert latest_completed_session(_et(2026, 7, 6, 15, 0), _CAL) == date(2026, 7, 2)
    assert latest_completed_session(_et(2026, 7, 6, 16, 0), _CAL) == date(2026, 7, 6)


def test_latest_completed_naive_rejected():
    with pytest.raises(ValueError):
        latest_completed_session(datetime(2026, 7, 6, 10, 0), _CAL)
