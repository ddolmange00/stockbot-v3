"""NYSE rule-computed calendar tests (U2).

Pin values = published calendars (nyse.com + ICE press release, cross-checked against the
independent V2 static table — us_flow/observe/research.md §1). 분기 테이블(원칙 H):
- computus: Easter 2026/2027/2028 → Good Friday
- holidays: full-set pins 2026(10)/2027(10)/2028(9 — New Year's Saturday NOT observed)
- observance edges: 7/4=Sat→7/3 holiday(not early close) · 12/25=Sat→12/24 holiday ·
  6/19=Sat→6/18 · 7/4=Sun→7/5 · Juneteenth absent before 2022
- early close: pins 2025/2026/2027/2028 · the three conditions
- UsTradingCalendar: weekday/holiday/ad-hoc/malformed-input · Protocol shape ·
  trading_days_between
"""
from __future__ import annotations

from datetime import date

from stockbot.markets.kr.calendar.market_session import TradingDayCalendar
from stockbot.markets.us.calendar.us_calendar import (
    US_AD_HOC_CLOSURES,
    UsTradingCalendar,
    _easter,
    us_early_close_days,
    us_market_holidays,
)

# ── computus ──────────────────────────────────────────────────────────────────────


def test_easter_pins_published_years():
    assert _easter(2026) == date(2026, 4, 5)
    assert _easter(2027) == date(2027, 3, 28)
    assert _easter(2028) == date(2028, 4, 16)


# ── holiday full-set pins (published calendars) ──────────────────────────────────


def test_holidays_2026_full_set():
    assert us_market_holidays(2026) == frozenset({
        date(2026, 1, 1),    # New Year's (Thu)
        date(2026, 1, 19),   # MLK
        date(2026, 2, 16),   # Washington's Birthday
        date(2026, 4, 3),    # Good Friday
        date(2026, 5, 25),   # Memorial Day
        date(2026, 6, 19),   # Juneteenth
        date(2026, 7, 3),    # Independence Day observed (7/4 = Sat)
        date(2026, 9, 7),    # Labor Day
        date(2026, 11, 26),  # Thanksgiving
        date(2026, 12, 25),  # Christmas
    })


def test_holidays_2027_full_set():
    assert us_market_holidays(2027) == frozenset({
        date(2027, 1, 1),    # New Year's (Fri)
        date(2027, 1, 18),   # MLK
        date(2027, 2, 15),   # Washington's Birthday
        date(2027, 3, 26),   # Good Friday
        date(2027, 5, 31),   # Memorial Day
        date(2027, 6, 18),   # Juneteenth observed (6/19 = Sat)
        date(2027, 7, 5),    # Independence Day observed (7/4 = Sun)
        date(2027, 9, 6),    # Labor Day
        date(2027, 11, 25),  # Thanksgiving
        date(2027, 12, 24),  # Christmas observed (12/25 = Sat)
    })


def test_holidays_2028_new_years_saturday_not_observed():
    # 1/1/2028 = Saturday → Rule 7.2 accounting-period exception: NO New Year's holiday
    # (nyse.com 2028 footnote verbatim). 9 holidays, and 2027-12-31 stays a trading day.
    hol = us_market_holidays(2028)
    assert hol == frozenset({
        date(2028, 1, 17),   # MLK
        date(2028, 2, 21),   # Washington's Birthday
        date(2028, 4, 14),   # Good Friday
        date(2028, 5, 29),   # Memorial Day
        date(2028, 6, 19),   # Juneteenth (Mon)
        date(2028, 7, 4),    # Independence Day (Tue)
        date(2028, 9, 4),    # Labor Day
        date(2028, 11, 23),  # Thanksgiving
        date(2028, 12, 25),  # Christmas (Mon)
    })
    assert date(2027, 12, 31) not in hol and date(2028, 1, 1) not in hol


def test_juneteenth_absent_before_2022():
    assert date(2021, 6, 18) not in us_market_holidays(2021)  # 6/19/2021 = Sat, NOT observed
    assert date(2021, 6, 19) not in us_market_holidays(2021)
    assert date(2022, 6, 20) in us_market_holidays(2022)      # 6/19/2022 = Sun → Mon observed


# ── early-close pins + conditions ────────────────────────────────────────────────


def test_early_close_pins_published_years():
    assert us_early_close_days(2025) == frozenset(
        {date(2025, 7, 3), date(2025, 11, 28), date(2025, 12, 24)}
    )
    assert us_early_close_days(2026) == frozenset({date(2026, 11, 27), date(2026, 12, 24)})
    assert us_early_close_days(2027) == frozenset({date(2027, 11, 26)})  # 12/24 = full holiday
    assert us_early_close_days(2028) == frozenset({date(2028, 7, 3), date(2028, 11, 24)})


def test_july3_saturday_holiday_is_not_early_close():
    # 2026: 7/4=Sat → 7/3 is the OBSERVED FULL HOLIDAY, not a shortened session.
    assert date(2026, 7, 3) in us_market_holidays(2026)
    assert date(2026, 7, 3) not in us_early_close_days(2026)
    cal = UsTradingCalendar()
    assert cal.is_trading_day(date(2026, 7, 3)) is False
    assert cal.is_early_close_day(date(2026, 7, 3)) is False


def test_july4_sunday_leaves_july2_friday_regular():
    # 2027: 7/4=Sun → 7/5 Mon holiday; 7/2 Fri is a REGULAR full session (2021 precedent).
    cal = UsTradingCalendar()
    assert cal.is_trading_day(date(2027, 7, 2)) is True
    assert cal.is_early_close_day(date(2027, 7, 2)) is False
    assert cal.is_trading_day(date(2027, 7, 5)) is False


# ── UsTradingCalendar ────────────────────────────────────────────────────────────


def test_is_open_day_weekday_holiday_weekend():
    cal = UsTradingCalendar()
    assert cal.is_open_day("20260706") is True    # Monday after July-4th weekend
    assert cal.is_open_day("20260703") is False   # observed holiday
    assert cal.is_open_day("20260704") is False   # Saturday
    assert cal.is_open_day("20261127") is True    # early close is still an OPEN day


def test_is_open_day_malformed_input_returns_none_only():
    cal = UsTradingCalendar()
    assert cal.is_open_day("2026-07-06") is None
    assert cal.is_open_day("20261332") is None   # month 13
    assert cal.is_open_day("") is None
    # Well-formed dates NEVER return None — no V2-style unknown-year hole.
    assert cal.is_open_day("20350102") is not None


def test_ad_hoc_closure_override():
    mourning = date(2026, 8, 12)  # a Wednesday
    cal = UsTradingCalendar(ad_hoc_closures=frozenset({mourning}))
    assert cal.is_trading_day(mourning) is False
    assert UsTradingCalendar().is_trading_day(mourning) is True
    # 실측으로 확정된 임시 휴장(W6-f 2026-09-06) — 규칙으로는 개장일로 계산되는 날짜다.
    assert frozenset({date(2018, 12, 5), date(2025, 1, 9)}) == US_AD_HOC_CLOSURES
    default = UsTradingCalendar()
    assert default.is_trading_day(date(2025, 1, 9)) is False
    assert default.is_trading_day(date(2018, 12, 5)) is False
    # 바로 앞뒤 세션은 그대로 개장일이다(과잉 차단 방지).
    assert default.is_trading_day(date(2025, 1, 8)) is True
    assert default.is_trading_day(date(2025, 1, 10)) is True


def test_satisfies_trading_day_calendar_protocol():
    cal: TradingDayCalendar = UsTradingCalendar()  # structural assignment must type-check
    assert cal.is_open_day("20260706") is True


def test_trading_days_between_inclusive_ascending():
    cal = UsTradingCalendar()
    # 2026-07-01(Wed) .. 2026-07-07(Tue): 7/3 holiday, 7/4-7/5 weekend.
    days = cal.trading_days_between(date(2026, 7, 1), date(2026, 7, 7))
    assert days == [date(2026, 7, 1), date(2026, 7, 2), date(2026, 7, 6), date(2026, 7, 7)]
    assert cal.trading_days_between(date(2026, 7, 7), date(2026, 7, 1)) == []
