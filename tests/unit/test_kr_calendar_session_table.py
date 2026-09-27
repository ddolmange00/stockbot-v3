"""The stored XKRX session table answers exactly as the package calendar it was built from."""
from __future__ import annotations

from datetime import date, timedelta

import pytest

from stockbot.markets.kr.calendar import kr_calendar


def _verdict(calendar, yyyymmdd: str) -> bool | None:
    try:
        return bool(calendar.is_open_day(yyyymmdd))
    except Exception:
        return None


def test_table_equals_the_calendar_on_every_day_and_is_what_the_next_process_reads(
    tmp_path, monkeypatch,
) -> None:
    calendar = kr_calendar.xkrx_calendar_or_none()
    if calendar is None:
        pytest.skip("exchange_calendars not installed")
    path = tmp_path / "sessions.sqlite3"
    version = kr_calendar._package_version()
    bounds = kr_calendar._bounds_key(date.today())
    kr_calendar._store_session_table(path, version, bounds, calendar)
    table = kr_calendar._load_session_table(path, version, bounds)
    assert table is not None

    cal = calendar._cal
    day = cal.first_session.date() - timedelta(days=5)
    end = cal.last_session.date() + timedelta(days=5)
    while day <= end:  # the whole range, both out-of-bounds edges, weekends and holidays
        key = day.strftime("%Y%m%d")
        assert _verdict(table, key) == _verdict(calendar, key), key
        day += timedelta(days=1)
    for closure in kr_calendar.KR_AD_HOC_CLOSURES:
        assert table.is_open_day(closure) is False
    assert _verdict(table, "2026-9-28") is None  # malformed = unknown, as the calendar says

    # another day's bounds or another package version is not this table
    assert kr_calendar._load_session_table(path, version, "1999-01-01..2000-01-01") is None
    assert kr_calendar._load_session_table(path, "0.0.0", bounds) is None

    # a later process of the day reads the table and never builds the calendar
    monkeypatch.setattr(kr_calendar, "_TABLE_PATH", path)
    monkeypatch.setattr(kr_calendar, "xkrx_calendar_or_none", lambda: pytest.fail("rebuilt"))
    kr_calendar._build_calendar.cache_clear()
    try:
        assert isinstance(kr_calendar._build_calendar(), kr_calendar.XkrxSessionTable)
    finally:
        kr_calendar._build_calendar.cache_clear()


def test_bounds_follow_the_packages_default_year_offsets() -> None:
    assert kr_calendar._bounds_key(date(2026, 9, 28)) == "2006-09-28..2027-09-28"
    assert kr_calendar._bounds_key(date(2028, 2, 29)) == "2008-02-29..2029-02-28"
