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
from stockbot_io.normalize.sessions import exchange_sessions, session_close_on_or_before_ns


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
