"""stockbot/markets/kr/sources/bok_mpc_schedule.py — 손으로 선언한 금통위 일정 표 → 캐시(날짜만, 만료는 사유와 함께)."""

from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.markets.kr.sources.bok_mpc_schedule import (
    BOK_MPC_CACHE_FILENAME,
    BOK_MPC_TABLE,
    build_schedule,
    refresh_bok_mpc_schedule,
)

_TABLE = {
    "schema": "bok_mpc_meetings.v1",
    "source_url": "https://www.bok.or.kr/portal/singl/crncyPolicyDrcMtg/listYear.do?mtgSe=A&menuNo=200755&pYear=2026",
    "checked_on": "2026-10-18",
    "meetings": [{"date": "2026-10-22"}, {"date": "2026-11-26"}, {"date": "2026-01-15"}],
    "next_year": {"year": 2027, "status": "NOT_PUBLISHED", "checked_on": "2026-10-18"},
}


def test_rows_are_dates_only_with_the_announcement_and_no_invented_time() -> None:
    doc = build_schedule(_TABLE, today_kst="2026-10-18")
    assert doc["status"] == "OK" and doc["blank_reason"] is None
    assert [row["scheduled_at_kst"] for row in doc["rows"]] == ["2026-01-15", "2026-10-22", "2026-11-26"]
    row = doc["rows"][1]
    assert row["event_id"] == "KR:BOK:BOK_MPC:2026-10-22"
    assert row["scheduled_at_utc"] is None and "시각" in row["scheduled_at_utc_blank_reason"]
    assert row["source_url"].startswith("https://www.bok.or.kr/") and row["quality"] == "DECLARED_SCHEDULE"
    assert doc["last_meeting"] == "2026-11-26"


def test_a_table_past_its_last_meeting_expires_with_the_cause() -> None:
    doc = build_schedule(_TABLE, today_kst="2026-11-27")
    assert doc["status"] == "TABLE_EXPIRED"
    assert "2026-11-26" in doc["blank_reason"] and "2027" in doc["blank_reason"] and "갱신" in doc["blank_reason"]


@pytest.mark.parametrize(
    "broken",
    [
        {**_TABLE, "schema": "x"},
        {**_TABLE, "source_url": "https://example.com/"},
        {**_TABLE, "meetings": []},
        {**_TABLE, "meetings": [{"date": "2026-13-01"}]},
    ],
)
def test_a_table_outside_its_contract_is_refused(broken) -> None:
    with pytest.raises(ValueError):
        build_schedule(broken, today_kst="2026-10-18")


def test_the_repository_table_reads_and_refresh_writes_the_cache(tmp_path) -> None:
    root = Path(__file__).resolve().parents[2]
    table = json.loads((root / BOK_MPC_TABLE).read_text(encoding="utf-8"))
    assert build_schedule(table, today_kst="2026-10-18")["status"] == "OK"
    result = refresh_bok_mpc_schedule(tmp_path, project_root=root, now=datetime(2026, 10, 18, 3, tzinfo=UTC))
    assert result["status"] == "OK" and result["row_count"] == len(table["meetings"])
    cached = json.loads((tmp_path / BOK_MPC_CACHE_FILENAME).read_text(encoding="utf-8"))
    assert cached["schema"] == "bok_mpc_schedule.v1" and cached["kst_date"] == "2026-10-18"
