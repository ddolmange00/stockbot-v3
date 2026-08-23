from __future__ import annotations

import json
from datetime import UTC, datetime

import pytest
from trade.infra.macro_release_store import MacroReleaseStore

from us_trade.observe.providers.official_macro_releases import (
    MacroSourceConfig,
    collect_macro_releases,
    merge_release_rows,
    parse_bls_calendar,
    parse_bls_calendar_detail,
)


def _calendar(*events: str) -> str:
    return "\r\n".join(("BEGIN:VCALENDAR", *events, "END:VCALENDAR"))


def test_official_actual_wins_without_erasing_pre_release_consensus() -> None:
    merged = merge_release_rows(
        official=[{
            "event_id": "US:BLS:CPI:2026-07",
            "actual": 2.7,
            "actual_source": "BLS",
        }],
        supplemental=[{
            "event_id": "US:BLS:CPI:2026-07",
            "survey_consensus": 2.8,
            "consensus_captured_at_utc": "2026-08-12T11:55:00Z",
        }],
        release_time="2026-08-12T12:30:00Z",
    )

    assert merged[0]["actual"] == 2.7
    assert merged[0]["survey_consensus"] == 2.8
    assert merged[0]["quality"] == "OFFICIAL_ACTUAL_SUPPLEMENTAL_CONSENSUS"


def test_post_release_forecast_is_rejected() -> None:
    rows = merge_release_rows(
        official=[{"event_id": "US:BLS:CPI:2026-07", "actual": 2.7}],
        supplemental=[{
            "event_id": "US:BLS:CPI:2026-07",
            "survey_consensus": 2.7,
            "consensus_captured_at_utc": "2026-08-12T12:31:00Z",
        }],
        release_time="2026-08-12T12:30:00Z",
    )

    assert rows[0]["survey_consensus"] is None
    assert rows[0]["consensus_rejected_reason"] == "CAPTURED_AFTER_RELEASE"


def test_bls_ics_parser_keeps_only_allowlisted_releases_and_utc_time() -> None:
    rows = parse_bls_calendar(
        "\r\n".join((
            "BEGIN:VCALENDAR",
            "BEGIN:VEVENT",
            "DTSTART:20260812T123000Z",
            "SUMMARY:Consumer Price Index",
            "URL:https://www.bls.gov/news.release/cpi.nr0.htm",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART:20260813T123000Z",
            "SUMMARY:Unrelated weekly release",
            "END:VEVENT",
            "END:VCALENDAR",
        )),
        now=datetime(2026, 8, 1, tzinfo=UTC),
    )

    assert rows == [{
        "schema": "macro_release.v1",
        "event_id": "US:BLS:CPI:2026-08-12",
        "kind": "CPI",
        "country": "US",
        "scheduled_at_utc": "2026-08-12T12:30:00Z",
        "source_type": "FACT",
        "schedule_source": "BLS",
        "source_url": "https://www.bls.gov/news.release/cpi.nr0.htm",
        "quality": "OFFICIAL_SCHEDULE",
    }]


def test_macro_store_is_append_only_and_restart_safe(tmp_path) -> None:
    path = tmp_path / "macro.sqlite3"
    row = {
        "schema": "macro_release.v1",
        "event_id": "US:BLS:CPI:2026-07",
        "actual": 2.7,
        "received_at_utc": "2026-08-12T12:30:21Z",
    }
    store = MacroReleaseStore(path)
    store.capture([row], [{
        "event_id": row["event_id"],
        "captured_at_utc": row["received_at_utc"],
        "source_type": "FACT",
        "raw_sha256": "a" * 64,
    }])
    store.capture([row], [{
        "event_id": row["event_id"],
        "captured_at_utc": row["received_at_utc"],
        "source_type": "FACT",
        "raw_sha256": "a" * 64,
    }])

    assert MacroReleaseStore(path).latest(None, None) == [row]
    with pytest.raises(ValueError, match="immutable snapshot conflict"):
        store.capture([{**row, "actual": 2.8}], [{
            "event_id": row["event_id"],
            "captured_at_utc": row["received_at_utc"],
            "source_type": "FACT",
            "raw_sha256": "b" * 64,
        }])


def _macro_receipt(event_id: str, captured_at: str, source_type: str, sha: str) -> dict[str, str]:
    return {
        "event_id": event_id,
        "captured_at_utc": captured_at,
        "source_type": source_type,
        "raw_sha256": sha,
    }


def test_schedule_only_capture_cannot_erase_a_published_actual(tmp_path) -> None:
    path = tmp_path / "macro.sqlite3"
    event_id = "US:BLS:CPI:2026-07"
    store = MacroReleaseStore(path)
    store.capture(
        [{
            "schema": "macro_release.v1", "event_id": event_id,
            "scheduled_at_utc": "2026-08-12T12:30:00Z", "actual": 2.7,
            "received_at_utc": "2026-08-12T12:30:21Z",
        }],
        [_macro_receipt(event_id, "2026-08-12T12:30:21Z", "FACT", "a" * 64)],
    )
    store.capture(
        [{
            "schema": "macro_release.v1", "event_id": event_id,
            "scheduled_at_utc": "2026-08-12T12:30:00Z", "actual": None,
            "received_at_utc": "2026-08-13T00:00:00Z",
        }],
        [_macro_receipt(event_id, "2026-08-13T00:00:00Z", "SCHEDULE", "b" * 64)],
    )

    rows = MacroReleaseStore(path).latest(None, None)
    # A later schedule-only capture must not delete the measurement the desk already saw.
    assert [row["actual"] for row in rows] == [2.7]
    assert rows[0]["received_at_utc"] == "2026-08-13T00:00:00Z"

    # as-of cutoff reconstructs what was known at a point in time.
    assert MacroReleaseStore(path).latest(None, None, as_of_utc="2026-08-12T12:00:00Z") == []
    known_at_release = MacroReleaseStore(path).latest(
        None, None, as_of_utc="2026-08-12T12:30:21Z"
    )
    assert known_at_release[0]["received_at_utc"] == "2026-08-12T12:30:21Z"


def test_row_without_any_event_time_is_excluded_from_a_windowed_read(tmp_path) -> None:
    path = tmp_path / "macro.sqlite3"
    event_id = "US:BLS:UNDATED"
    MacroReleaseStore(path).capture(
        [{"schema": "macro_release.v1", "event_id": event_id}],
        [_macro_receipt(event_id, "2026-08-12T12:30:21Z", "FACT", "c" * 64)],
    )

    store = MacroReleaseStore(path)
    assert len(store.latest(None, None)) == 1
    assert store.latest("2026-08-01T00:00:00Z", "2026-08-31T00:00:00Z") == []


def test_supplemental_failure_does_not_erase_official_bls_rows() -> None:
    ics = "\r\n".join((
        "BEGIN:VCALENDAR", "BEGIN:VEVENT", "DTSTART:20260812T123000Z",
        "SUMMARY:Consumer Price Index", "END:VEVENT", "END:VCALENDAR",
    ))

    def fetch(url: str) -> str:
        if url.endswith("bls.ics"):
            return ics
        raise RuntimeError("429")

    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_supplemental_consensus=True),
    )
    assert [row["kind"] for row in rows] == ["CPI"]
    assert any(
        receipt.get("source") == "FAIRECONOMY_WEEKLY_EXPORT"
        and receipt.get("status") == "ERROR"
        for receipt in receipts
    )


def test_malformed_bls_calendar_returns_source_error_not_exception() -> None:
    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(fetch_text=lambda _url: "not an ics"),
    )
    assert rows == []
    assert receipts[0]["source"] == "BLS"
    assert receipts[0]["status"] == "ERROR"


def test_bls_live_tzid_format_is_parsed_with_daylight_saving() -> None:
    """실물 BLS 형식(`DTSTART;TZID=US-Eastern:` — 2026-08-23 probe)이 그대로 승격된다."""
    rows, stats = parse_bls_calendar_detail(
        _calendar(
            "BEGIN:VEVENT",
            "DTSTART;TZID=US-Eastern:20250110T083000",
            "SUMMARY:Employment Situation for December 2024",
            "URL:https://www.bls.gov/news.release/empsit.nr0.htm",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART;TZID=US-Eastern:20250710T083000",
            "SUMMARY:Consumer Price Index for June 2025",
            "END:VEVENT",
        )
    )

    assert [row["event_id"] for row in rows] == [
        "US:BLS:NFP:2025-01-10", "US:BLS:CPI:2025-07-10",
    ]
    # 겨울 EST(UTC-5) 08:30 → 13:30Z · 여름 EDT(UTC-4) 08:30 → 12:30Z
    assert rows[0]["scheduled_at_utc"] == "2025-01-10T13:30:00Z"
    assert rows[1]["scheduled_at_utc"] == "2025-07-10T12:30:00Z"
    assert stats["row_count"] == 2 and stats["dropped_counts"] == {}


def test_unknown_tzid_and_naive_stay_dropped_with_receipt_counts() -> None:
    rows, stats = parse_bls_calendar_detail(
        _calendar(
            "BEGIN:VEVENT",
            "DTSTART;TZID=Mars/Olympus:20250110T083000",
            "SUMMARY:Consumer Price Index",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART:20250210T083000",
            "SUMMARY:Producer Price Index",
            "END:VEVENT",
            "BEGIN:VEVENT",
            "DTSTART;TZID=US-Eastern:20250310",
            "SUMMARY:Gross Domestic Product",
            "END:VEVENT",
        )
    )

    assert rows == []
    assert stats["dropped_counts"] == {
        "UNKNOWN_TZID": 1, "NAIVE_NO_TZ": 1, "DATE_ONLY": 1,
    }
    assert stats["unknown_tzids"] == ["Mars/Olympus"]
    assert stats["kind_matched_count"] == 3


def test_total_drop_is_reported_as_parsed_none_not_ok_zero_rows() -> None:
    text = _calendar(
        "BEGIN:VEVENT",
        "DTSTART;TZID=Mars/Olympus:20250110T083000",
        "SUMMARY:Consumer Price Index",
        "END:VEVENT",
    )
    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC), MacroSourceConfig(fetch_text=lambda _url: text)
    )

    assert rows == []
    assert receipts[0]["status"] == "PARSED_NONE"
    assert receipts[0]["reason"] == "ALL_ROWS_DROPPED:UNKNOWN_TZID"
    assert receipts[0]["parse_stats"]["dropped_counts"] == {"UNKNOWN_TZID": 1}


def test_supplemental_only_event_never_claims_the_bls_namespace() -> None:
    ics = _calendar(
        "BEGIN:VEVENT",
        "DTSTART;TZID=US-Eastern:20260812T083000",
        "SUMMARY:Consumer Price Index for July 2026",
        "END:VEVENT",
    )
    supplemental = json.dumps([
        {"title": "Consumer Price Index m/m", "country": "USD",
         "date": "2026-08-12T12:30:00+00:00", "forecast": "2.8%", "previous": "2.7%"},
        {"title": "Producer Price Index m/m", "country": "USD",
         "date": "2026-08-14T12:30:00+00:00", "forecast": "0.2%", "previous": "0.1%"},
    ])

    rows, _receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(
            fetch_text=lambda url: ics if url.endswith("bls.ics") else supplemental,
            include_supplemental_consensus=True,
        ),
    )

    by_id = {row["event_id"]: row for row in rows}
    # BLS 일정이 있는 CPI 만 공식 id 로 합쳐지고, 일정에 없는 PPI 는 보조 네임스페이스로 남는다.
    assert by_id["US:BLS:CPI:2026-08-12"]["survey_consensus"] == "2.8%"
    assert by_id["US:BLS:CPI:2026-08-12"]["quality"] == "OFFICIAL_SCHEDULE_SUPPLEMENTAL_CONSENSUS"
    assert "US:BLS:PPI:2026-08-14" not in by_id
    ppi = by_id["US:FAIRECONOMY_WEEKLY_EXPORT:PPI:2026-08-14"]
    assert ppi["quality"] == "SUPPLEMENTAL_CONSENSUS_ONLY"
    assert ppi["schedule_source"] == "FAIRECONOMY_WEEKLY_EXPORT"


def test_row_source_status_follows_the_actual_source_state() -> None:
    supplemental = json.dumps([
        {"title": "Consumer Price Index m/m", "country": "USD",
         "date": "2026-08-12T12:30:00+00:00", "forecast": "2.8%"},
    ])

    def fetch(url: str) -> str:
        if url.endswith("bls.ics"):
            raise RuntimeError("503")
        return supplemental

    rows, receipts = collect_macro_releases(
        datetime(2026, 8, 1, tzinfo=UTC),
        MacroSourceConfig(fetch_text=fetch, include_supplemental_consensus=True),
    )

    assert [receipt["status"] for receipt in receipts[:2]] == ["ERROR", "OK"]
    # BLS 가 죽은 회차의 행이 공식 일정·LIVE_OK 를 참칭하지 않는다.
    assert all(not row["event_id"].startswith("US:BLS:") for row in rows)
    assert rows[0]["source_status"] == "LIVE_OK"
    assert rows[0]["quality"] == "SUPPLEMENTAL_CONSENSUS_ONLY"
