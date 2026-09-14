"""Tests for trade.shared.utils.time_utils -- focus on market-local trading dates.

The KR premarket window (KST 00:00-09:00) is the prior UTC day; a UTC-based trading date would
reject same-day candidate files. market_trading_date converts into the exchange timezone first.
"""
from __future__ import annotations

from datetime import UTC, datetime
from zoneinfo import ZoneInfo

import pytest

from stockbot.shared.utils.time_utils import (
    is_expired,
    is_kr_continuous_session,
    is_kr_manage_session,
    market_trading_date,
)

_KST = ZoneInfo("Asia/Seoul")
# Verified weekdays: 2026-05-27 Wed, 2026-05-29 Fri, 2026-05-30 Sat, 2026-05-31 Sun.


def _kst(y, mo, d, h, mi, s=0):
    return datetime(y, mo, d, h, mi, s, tzinfo=_KST)


def test_kr_premarket_utc_prev_day_is_kst_today():
    # 2026-05-28 22:55 UTC == 2026-05-29 07:55 KST (premarket)
    dt = datetime(2026, 5, 28, 22, 55, tzinfo=UTC)
    assert market_trading_date("KR", dt) == "2026-05-29"


def test_kr_during_session_matches_utc_date():
    # KST 10:00 on 2026-05-29 == 01:00 UTC same calendar day
    dt = datetime(2026, 5, 29, 1, 0, tzinfo=UTC)
    assert market_trading_date("KR", dt) == "2026-05-29"


def test_us_timezone_differs_from_kr():
    # 2026-05-29 02:00 UTC: KST = 11:00 (29th), New York = 22:00 prev day (28th)
    dt = datetime(2026, 5, 29, 2, 0, tzinfo=UTC)
    assert market_trading_date("KR", dt) == "2026-05-29"
    assert market_trading_date("US", dt) == "2026-05-28"


def test_unknown_market_raises():
    with pytest.raises(KeyError):
        market_trading_date("CRYPTO")  # not in MARKET_TIMEZONES yet


# -- is_kr_continuous_session (S3 entry gate) --------------------------------

def test_mid_session_is_true():
    assert is_kr_continuous_session(_kst(2026, 5, 27, 12, 0)) is True  # Wed 12:00


def test_open_boundary_inclusive():
    # 09:00:00 sharp == first continuous moment (after the 08:30-09:00 opening auction).
    assert is_kr_continuous_session(_kst(2026, 5, 29, 9, 0, 0)) is True


def test_just_before_open_is_false():
    assert is_kr_continuous_session(_kst(2026, 5, 29, 8, 59, 59)) is False


def test_continuous_close_boundary_exclusive():
    # 15:20:00 sharp == closing call auction begins -> NOT continuous (excluded).
    assert is_kr_continuous_session(_kst(2026, 5, 29, 15, 20, 0)) is False


def test_just_before_close_is_true():
    assert is_kr_continuous_session(_kst(2026, 5, 29, 15, 19, 59)) is True


def test_pre_open_auction_is_false():
    assert is_kr_continuous_session(_kst(2026, 5, 27, 8, 45)) is False


def test_closing_auction_is_false():
    assert is_kr_continuous_session(_kst(2026, 5, 27, 15, 25)) is False


def test_after_close_is_false():
    assert is_kr_continuous_session(_kst(2026, 5, 27, 16, 0)) is False


def test_saturday_is_false():
    assert is_kr_continuous_session(_kst(2026, 5, 30, 12, 0)) is False  # Sat


def test_sunday_is_false():
    assert is_kr_continuous_session(_kst(2026, 5, 31, 12, 0)) is False  # Sun


def test_utc_instant_in_session_converted_to_kst():
    # 2026-05-27 03:00 UTC == 12:00 KST (Wed) -> in session
    assert is_kr_continuous_session(datetime(2026, 5, 27, 3, 0, tzinfo=UTC)) is True


def test_utc_instant_out_of_session_converted_to_kst():
    # 2026-05-27 06:30 UTC == 15:30 KST (Wed) -> closing auction, out
    assert is_kr_continuous_session(datetime(2026, 5, 27, 6, 30, tzinfo=UTC)) is False


def test_naive_datetime_raises():
    with pytest.raises(ValueError):
        is_kr_continuous_session(datetime(2026, 5, 27, 12, 0))  # no tzinfo


def test_default_now_returns_bool():
    # exercises the default (utc_now) branch without asserting a wall-clock-dependent value.
    assert isinstance(is_kr_continuous_session(), bool)


# --- R6-C: optional holiday-calendar injection (default None = weekday-only byte-identical) ---


class _StubCalendar:
    """Minimal TradingDayCalendar duck-type: fixed is_open_day verdict."""

    def __init__(self, verdict):  # bool | None
        self._verdict = verdict
        self.seen: list[str] = []

    def is_open_day(self, yyyymmdd: str):
        self.seen.append(yyyymmdd)
        return self._verdict


def test_calendar_none_is_byte_identical_default():
    # A trading weekday in-window: with no calendar and with calendar=None, verdict is True.
    assert is_kr_continuous_session(_kst(2026, 5, 27, 12, 0)) is True
    assert is_kr_continuous_session(_kst(2026, 5, 27, 12, 0), calendar=None) is True


def test_calendar_confirmed_holiday_blocks_entry():
    # Weekday, in-window, but the injected calendar says NOT an open day -> False.
    cal = _StubCalendar(False)
    assert is_kr_continuous_session(_kst(2026, 5, 27, 12, 0), calendar=cal) is False
    assert cal.seen == ["20260527"]  # queried with YYYYMMDD (holiday_calendar format)


def test_calendar_open_day_still_time_gated():
    # is_open_day True does not bypass the time window: pre-open is still False.
    cal_true = _StubCalendar(True)
    assert is_kr_continuous_session(_kst(2026, 5, 27, 8, 59), calendar=cal_true) is False
    assert is_kr_continuous_session(_kst(2026, 5, 27, 12, 0), calendar=cal_true) is True


def test_calendar_unknown_falls_back_to_weekday_only():
    # is_open_day None (API unavailable) must not fabricate a holiday -> weekday-only verdict.
    cal_unknown = _StubCalendar(None)
    assert is_kr_continuous_session(_kst(2026, 5, 27, 12, 0), calendar=cal_unknown) is True


def test_calendar_not_queried_on_weekend():
    # Weekend short-circuits before the calendar; no query wasted (parity with legacy).
    cal = _StubCalendar(True)
    assert is_kr_continuous_session(_kst(2026, 5, 30, 12, 0), calendar=cal) is False
    assert cal.seen == []


# --- is_kr_manage_session (SH-10, 2026-08-03 자정 오청산 수리) -------------------------------
# 관리·청산·bars_held 집계는 거래소에 체결이 존재할 수 있는 창(거래일 09:00-15:40 KST)에서만.
# 실사고 재현: 일요일 자정 직후(월요일 00:01 KST) 동결 가격 틱이 유령 거래일을 가산해
# TIME_STOP 을 오발화시켰다 — 이 창 밖은 전부 False 여야 한다.


def test_manage_session_midnight_incident_time_is_closed():
    # 실사고 시각: 2026-08-03(월) 00:01 KST — 평일이지만 세션 밖 = False (자정 오청산 차단).
    assert is_kr_manage_session(_kst(2026, 8, 3, 0, 1)) is False


def test_manage_session_weekend_closed():
    assert is_kr_manage_session(_kst(2026, 5, 30, 12, 0)) is False  # 토
    assert is_kr_manage_session(_kst(2026, 5, 31, 12, 0)) is False  # 일


def test_manage_session_window_boundaries():
    # [09:00, 15:40): 개장 전 False · 09:00 True · 15:39 True(마감 print 관측 마진) · 15:40 False.
    assert is_kr_manage_session(_kst(2026, 5, 27, 8, 59)) is False
    assert is_kr_manage_session(_kst(2026, 5, 27, 9, 0)) is True
    assert is_kr_manage_session(_kst(2026, 5, 27, 15, 39)) is True
    assert is_kr_manage_session(_kst(2026, 5, 27, 15, 40)) is False


def test_manage_session_covers_closing_auction_unlike_entry_gate():
    # 15:20-15:30 마감 동시호가: 진입 게이트는 닫혀도 관리 창은 열려 있다(보호 스톱은 세션 내 무게이트).
    t = _kst(2026, 5, 27, 15, 25)
    assert is_kr_continuous_session(t) is False
    assert is_kr_manage_session(t) is True


def test_manage_session_is_superset_of_entry_gate():
    # 불변식: 진입 창 ⊂ 관리 창 — 관리 창이 닫히면 진입 창도 반드시 닫혀 있어, _run_shadow_step
    # 조기 반환이 진입 의미론을 바꾸지 않는다. 대표 시각 격자로 검증.
    for h in range(0, 24):
        for m in (0, 15, 30, 45):
            t = _kst(2026, 5, 27, h, m)
            if is_kr_continuous_session(t):
                assert is_kr_manage_session(t) is True


def test_manage_session_holiday_calendar_closes():
    cal = _StubCalendar(False)
    assert is_kr_manage_session(_kst(2026, 5, 27, 12, 0), calendar=cal) is False
    assert cal.seen == ["20260527"]


def test_manage_session_calendar_unknown_falls_back_to_weekday_only():
    assert is_kr_manage_session(_kst(2026, 5, 27, 12, 0), calendar=_StubCalendar(None)) is True


def test_manage_session_naive_datetime_raises():
    with pytest.raises(ValueError):
        is_kr_manage_session(datetime(2026, 5, 27, 12, 0))


# --- is_expired: fail-safe in every input mode (Codex safety audit CRITICAL) ---
# is_expired gates ENTRY only; it is called per-tick inside order_tick AFTER the protective-SELL
# pass, so any raise here would crash the loop and freeze trailing stops. It must therefore NEVER
# raise and must default to "expired" (entry blocked) on bad input.

_REF = datetime(2026, 5, 29, 5, 0, tzinfo=UTC)  # aware reference clock (like order_tick effective_now)


def test_is_expired_aware_past_is_expired():
    assert is_expired("2026-05-29T04:00:00+00:00", _REF) is True


def test_is_expired_aware_future_is_not_expired():
    assert is_expired("2026-05-29T06:00:00+00:00", _REF) is False


def test_is_expired_naive_past_does_not_raise_and_is_expired():
    # naive ISO (no offset) compared against an aware clock must NOT raise TypeError — the bug that
    # could crash order_tick. Interpreted as UTC: 04:00 < 05:00 ref -> expired.
    assert is_expired("2026-05-29T04:00:00", _REF) is True


def test_is_expired_naive_future_does_not_raise_and_is_not_expired():
    # naive future: 06:00 UTC > 05:00 ref -> not expired, and crucially no TypeError.
    assert is_expired("2026-05-29T06:00:00", _REF) is False


def test_is_expired_z_suffix_parsed():
    assert is_expired("2026-05-29T04:00:00Z", _REF) is True


def test_is_expired_unparseable_is_failsafe_expired():
    assert is_expired("not-a-datetime", _REF) is True
    assert is_expired("", _REF) is True


def test_is_expired_naive_now_does_not_raise():
    # Defensive: even a naive reference clock is coerced to UTC rather than raising.
    assert is_expired("2026-05-29T04:00:00+00:00", datetime(2026, 5, 29, 5, 0)) is True


def test_is_expired_default_now_returns_bool():
    # default (now=None -> utc_now) branch: a long-past expiry is always expired, no wall-clock flake.
    assert is_expired("2000-01-01T00:00:00+00:00") is True


# --- CompositeTradingDayCalendar (SH-10 B1: KIS 모름 → XKRX 폴백 합성) ------------------------


def test_composite_calendar_primary_verdict_wins():
    from stockbot.shared.kis.holiday_calendar import CompositeTradingDayCalendar
    c = CompositeTradingDayCalendar(_StubCalendar(False), _StubCalendar(True))
    assert c.is_open_day("20260527") is False  # 1차 확정(휴장)이 2차를 가린다


def test_composite_calendar_unknown_falls_to_secondary():
    from stockbot.shared.kis.holiday_calendar import CompositeTradingDayCalendar
    c = CompositeTradingDayCalendar(_StubCalendar(None), _StubCalendar(False))
    assert c.is_open_day("20260527") is False  # 1차 모름 → 2차 확정 휴장


def test_composite_calendar_exception_degrades_to_unknown():
    from stockbot.shared.kis.holiday_calendar import CompositeTradingDayCalendar

    class _Boom:
        def is_open_day(self, d):
            raise RuntimeError("calendar down")

    assert CompositeTradingDayCalendar(_Boom(), _StubCalendar(True)).is_open_day("20260527") is True
    assert CompositeTradingDayCalendar(_Boom(), _StubCalendar(None)).is_open_day("20260527") is None
    assert CompositeTradingDayCalendar(None, None).is_open_day("20260527") is None
