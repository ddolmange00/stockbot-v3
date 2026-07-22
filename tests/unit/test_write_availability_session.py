from __future__ import annotations

from datetime import time

import pytest
from scripts.write_availability_session import build_session_authority


def test_build_session_authority_classifies_every_date_and_converts_kst_to_utc():
    authority = build_session_authority(
        open_by_date={
            "2026-07-17": False,
            "2026-07-18": False,
            "2026-07-19": False,
            "2026-07-20": True,
        },
        coverage_start="2026-07-17",
        coverage_end="2026-07-20",
        authority="KRX rule + KIS CTCA0903R",
        standard_open=time(9, 0),
        standard_close=time(15, 30),
        overrides={},
    )
    assert authority.complete is True
    assert authority.closed_dates == ("2026-07-17", "2026-07-18", "2026-07-19")
    assert len(authority.sessions) == 1
    assert authority.sessions[0].open_at_utc == "2026-07-20T00:00:00+00:00"
    assert authority.sessions[0].close_at_utc == "2026-07-20T06:30:00+00:00"


def test_build_session_authority_uses_explicit_special_hours_override():
    authority = build_session_authority(
        open_by_date={"2026-11-12": True},
        coverage_start="2026-11-12",
        coverage_end="2026-11-12",
        authority="KRX special-hours notice",
        standard_open=time(9, 0),
        standard_close=time(15, 30),
        overrides={"2026-11-12": (time(10, 0), time(16, 30))},
    )
    assert authority.sessions[0].open_at_utc == "2026-11-12T01:00:00+00:00"
    assert authority.sessions[0].close_at_utc == "2026-11-12T07:30:00+00:00"


def test_build_session_authority_rejects_missing_calendar_classification():
    with pytest.raises(ValueError, match="missing KIS calendar dates"):
        build_session_authority(
            open_by_date={"2026-07-20": True},
            coverage_start="2026-07-20",
            coverage_end="2026-07-21",
            authority="KRX rule + KIS CTCA0903R",
            standard_open=time(9, 0),
            standard_close=time(15, 30),
            overrides={},
        )
