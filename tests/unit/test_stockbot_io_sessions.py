"""Calendar boundaries must agree across normalization and daily scheduling."""

from __future__ import annotations

import sys
from datetime import UTC, date, datetime
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.normalize.bars import (
    NormalizeError,
    session_close_ns,
    session_open_ns,
)
from stockbot_io.normalize.sessions import (
    KR_SPECIAL_SESSIONS,
    SessionError,
    exchange_bounds_ns,
    exchange_sessions,
    session_bounds_ns,
    session_close_on_or_before_ns,
)

from stockbot.shared import calendar_sessions


def ns(text: str) -> int:
    return int(datetime.fromisoformat(text).replace(tzinfo=UTC).timestamp()) * 10**9


def test_early_close_is_the_same_boundary_used_by_daily_scheduling() -> None:
    day = date(2026, 11, 27)
    assert session_open_ns("US", day.isoformat()) == ns("2026-11-27T14:30:00")
    close = session_close_ns("US", day.isoformat())
    assert close == ns("2026-11-27T18:00:00")
    assert exchange_sessions("US", day, day) == [(day, close)]
    assert ns("2026-11-27T18:30:00") >= close


@pytest.mark.parametrize(
    ("day", "opening", "closing"),
    [
        ("2026-03-06", "14:30", "21:00"),
        ("2026-03-09", "13:30", "20:00"),
        ("2026-10-30", "13:30", "20:00"),
        ("2026-11-02", "14:30", "21:00"),
    ],
)
def test_us_dst_boundaries(day: str, opening: str, closing: str) -> None:
    assert session_open_ns("US", day) == ns(f"{day}T{opening}:00")
    assert session_close_ns("US", day) == ns(f"{day}T{closing}:00")


@pytest.mark.parametrize("day", ["2026-11-26", "2026-11-28", "1990-01-02", "2026-9-21"])
def test_closed_unknown_or_malformed_date_has_no_invented_boundary(day: str) -> None:
    with pytest.raises(NormalizeError):
        session_close_ns("US", day)


def test_kr_new_year_special_open_is_not_labelled_at_nine() -> None:
    assert session_open_ns("KR", "2026-01-02") == ns("2026-01-02T01:00:00")
    assert session_close_ns("KR", "2026-01-02") == ns("2026-01-02T06:30:00")


def test_history_range_can_end_on_a_closed_day_without_inventing_a_bar() -> None:
    assert session_close_on_or_before_ns("US", "2026-11-28") == ns("2026-11-27T18:00:00")


@pytest.mark.parametrize("day", [date(2026, 6, 3), date(2026, 7, 17)])
def test_existing_measured_kr_closures_are_preserved(day: date) -> None:
    with pytest.raises(NormalizeError):
        session_open_ns("KR", day.isoformat())
    assert exchange_sessions("KR", day, day) == []
    assert session_close_on_or_before_ns("KR", day.isoformat()) < ns(f"{day}T00:00:00")


# ── cited KR special sessions (python/stockbot_io/normalize/kr_special_sessions.v1.json) ──

CSAT_DAYS = ["2021-11-18", "2022-11-17", "2023-11-16", "2024-11-14", "2025-11-13"]


@pytest.mark.parametrize("day", CSAT_DAYS)
def test_cited_csat_days_label_and_guard_with_the_krx_hours(day: str) -> None:
    # exchange_calendars 4.13.2 still has these days at 09:00-15:30; the KRX releases state
    # 10:00-16:30. Collector labels (session_open_ns) and "before close" guards (exchange_sessions
    # closes, session_close_on_or_before_ns) read the cited table.
    assert exchange_bounds_ns("KR", day) == (ns(f"{day}T00:00:00"), ns(f"{day}T06:30:00"))
    assert session_open_ns("KR", day) == ns(f"{day}T01:00:00")
    close = session_close_ns("KR", day)
    assert close == ns(f"{day}T07:30:00")
    one = date.fromisoformat(day)
    assert exchange_sessions("KR", one, one) == [(one, close)]
    assert session_close_on_or_before_ns("KR", day) == close


def test_a_daily_collection_window_does_not_close_a_csat_day_at_the_standard_hour() -> None:
    # 2025-11-13: a run at 16:00 KST (standard close + 30 min settle) must not take the session
    # as closed; at 17:00 KST (16:30 + 30 min) it may.
    day = date(2025, 11, 13)
    settle = 30 * 60 * 10**9
    closes = dict(exchange_sessions("KR", day, day))
    assert closes[day] + settle > ns("2025-11-13T07:00:00")
    assert closes[day] + settle <= ns("2025-11-13T08:00:00")


def test_cited_days_agreeing_with_the_exchange_are_unchanged() -> None:
    # 2020-12-03 (the exchange calendar already 10:00-16:30) and the 2026-01-02 first session agree.
    assert session_open_ns("KR", "2020-12-03") == ns("2020-12-03T01:00:00")
    assert session_close_ns("KR", "2020-12-03") == ns("2020-12-03T07:30:00")
    assert session_bounds_ns("KR", "2026-01-02") == exchange_bounds_ns("KR", "2026-01-02")
    # Neighbouring days are untouched.
    assert session_open_ns("KR", "2025-11-12") == ns("2025-11-12T00:00:00")


def test_the_provisional_csat_day_labels_and_guards_with_its_pattern_hours() -> None:
    # 2026-11-19: KRX hours not announced; the provisional [U] row (cited 2017-2025 pattern)
    # gives the collector 10:00-16:30, not the exchange calendar's standard 09:00-15:30.
    assert exchange_bounds_ns("KR", "2026-11-19") == (ns("2026-11-19T00:00:00"),
                                                      ns("2026-11-19T06:30:00"))
    assert session_open_ns("KR", "2026-11-19") == ns("2026-11-19T01:00:00")
    close = session_close_ns("KR", "2026-11-19")
    assert close == ns("2026-11-19T07:30:00")
    day = date(2026, 11, 19)
    assert exchange_sessions("KR", day, day) == [(day, close)]
    assert session_close_on_or_before_ns("KR", "2026-11-19") == close
    assert session_open_ns("KR", "2026-11-20") == ns("2026-11-20T00:00:00")


def test_a_pending_day_keeps_the_exchange_bounds(monkeypatch: pytest.MonkeyPatch) -> None:
    # Were 2026-11-19 still only announced (`pending`, no hours): the exchange calendar's bounds.
    document = calendar_sessions.load_kr_special_sessions()
    row = document["provisional"].pop("2026-11-19")
    document["pending"]["2026-11-19"] = {"kind": row["kind"], "sources": row["sources"]}
    monkeypatch.setattr(calendar_sessions, "load_kr_special_sessions", lambda: document)
    calendar_sessions._kr_stated_bounds.cache_clear()
    session_bounds_ns.cache_clear()
    try:
        assert session_bounds_ns("KR", "2026-11-19") == exchange_bounds_ns("KR", "2026-11-19")
    finally:
        calendar_sessions._kr_stated_bounds.cache_clear()
        session_bounds_ns.cache_clear()
        session_close_on_or_before_ns.cache_clear()


def test_a_cited_day_the_exchange_states_differently_is_a_conflict_not_a_choice(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    # The exchange calendar states 10:00-16:30 on 2020-12-03 — neither the era's 09:00-15:30
    # (lacking the day) nor this table's 10:00-17:00: the sources disagree, no bound is returned.
    monkeypatch.setattr(calendar_sessions, "_kr_stated_bounds", lambda: {"2020-12-03": (600, 1020)})
    session_bounds_ns.cache_clear()
    try:
        with pytest.raises(SessionError, match="disagree with the cited special session"):
            session_bounds_ns("KR", "2020-12-03")
        with pytest.raises(SessionError, match="disagree"):
            exchange_sessions("KR", date(2020, 12, 3), date(2020, 12, 3))
    finally:
        session_bounds_ns.cache_clear()
        session_close_on_or_before_ns.cache_clear()


def test_the_table_is_the_one_the_calendar_export_reads() -> None:
    from stockbot_io.jobs import export_calendar

    assert export_calendar.KR_SPECIAL_SESSIONS == calendar_sessions.KR_SPECIAL_SESSIONS
    assert export_calendar.load_kr_special_sessions is calendar_sessions.load_kr_special_sessions
    assert KR_SPECIAL_SESSIONS.is_file()
