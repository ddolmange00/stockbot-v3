"""Tests for common.utils.time_utils -- focus on market-local trading dates.

The KR premarket window (KST 00:00-09:00) is the prior UTC day; a UTC-based trading date would
reject same-day candidate files. market_trading_date converts into the exchange timezone first.
"""
from __future__ import annotations

from datetime import UTC, datetime
from zoneinfo import ZoneInfo

import pytest

from common.utils.time_utils import is_kr_continuous_session, market_trading_date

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
