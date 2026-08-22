from __future__ import annotations

from datetime import UTC, datetime

import pytest
from trade.infra.macro_release_store import MacroReleaseStore

from us_trade.observe.providers.official_macro_releases import (
    MacroSourceConfig,
    collect_macro_releases,
    merge_release_rows,
    parse_bls_calendar,
)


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
