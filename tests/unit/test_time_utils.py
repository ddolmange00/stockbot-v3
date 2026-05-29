"""Tests for common.utils.time_utils -- focus on market-local trading dates.

The KR premarket window (KST 00:00-09:00) is the prior UTC day; a UTC-based trading date would
reject same-day candidate files. market_trading_date converts into the exchange timezone first.
"""
from __future__ import annotations

from datetime import UTC, datetime

import pytest

from common.utils.time_utils import market_trading_date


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
