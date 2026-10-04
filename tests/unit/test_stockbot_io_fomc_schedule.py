"""FOMC meeting schedule → macro ledger (`collect_fomc_schedule`) → lake events (`ingest_macro_schedule`).

The fixture is the Board's calendar page as received 2026-10-04 12:20 UTC (bytes unchanged, sha256 pinned):
https://www.federalreserve.gov/monetarypolicy/fomccalendars.htm
"""

from __future__ import annotations

import hashlib
import importlib
import json
from datetime import UTC, date, datetime
from pathlib import Path

import pytest
from stockbot_io.jobs import collect_fomc_schedule as job
from stockbot_io.jobs import ingest_macro_schedule
from stockbot_io.providers.us import fed_fomc_calendar as fomc

from stockbot.market_data.macro_release_store import MacroReleaseStore

FIXTURE = Path(__file__).resolve().parents[1] / "fixtures" / "fed_fomccalendars_2026_10_04.htm"
FIXTURE_SHA = "a44b4c4c8104a5e497f6e42bae66bbfa19f371fc87e2030ff5c84d3f2d1a6118"
FETCHED_NS = 1_791_116_400_000_000_000  # 2026-10-04T12:20:00Z (the fetch)


def test_recorded_page_parses_every_regular_meeting() -> None:
    body = FIXTURE.read_bytes()
    assert hashlib.sha256(body).hexdigest() == FIXTURE_SHA
    parsed = fomc.parse_fomc_calendar(body)
    stats = parsed.stats
    # Seven year panels (2021-2027) of eight meetings; the 2025-08-22 notation vote is not a meeting;
    # January 25-26, 2028 comes from the page's note sentence.
    assert stats["meetings_per_panel_year"] == {str(y): 8 for y in range(2021, 2028)}
    assert stats["skipped"] == {"NOT_REGULAR:notation_vote": 1}
    assert stats["note_meetings"] == 1 and stats["tentative_note"] is True
    assert len(parsed.meetings) == 57
    by_day = {m.decision: m for m in parsed.meetings}
    # Two-month meetings decide on the second month's day.
    assert by_day[date(2024, 5, 1)].start == date(2024, 4, 30)
    assert by_day[date(2023, 2, 1)].start == date(2023, 1, 31)
    assert by_day[date(2023, 11, 1)].start == date(2023, 10, 31)
    # SEP = the "*" mark: 2026 March, June, September, December.
    sep_2026 = sorted(
        m.decision.month for m in parsed.meetings if m.decision.year == 2026 and m.sep
    )
    assert sep_2026 == [3, 6, 9, 12]
    assert [m.decision for m in parsed.meetings if m.decision.year == 2027] == [
        date(2027, 1, 27), date(2027, 3, 17), date(2027, 4, 28), date(2027, 6, 9),
        date(2027, 7, 28), date(2027, 9, 15), date(2027, 10, 27), date(2027, 12, 8),
    ]  # fmt: skip
    note = by_day[date(2028, 1, 26)]
    assert (note.origin, note.sep, note.start) == ("NOTE", None, date(2028, 1, 25))


def test_statement_time_is_1400_new_york_across_daylight_saving() -> None:
    parsed = fomc.parse_fomc_calendar(FIXTURE.read_bytes())
    by_day = {m.decision: m for m in parsed.meetings}
    assert by_day[date(2026, 10, 28)].scheduled_at_utc == datetime(
        2026, 10, 28, 18, 0, tzinfo=UTC
    )  # EDT
    assert by_day[date(2026, 12, 9)].scheduled_at_utc == datetime(
        2026, 12, 9, 19, 0, tzinfo=UTC
    )  # EST


def test_ledger_rows_keep_recent_and_future_meetings_with_provenance() -> None:
    parsed = fomc.parse_fomc_calendar(FIXTURE.read_bytes())
    captured = datetime(2026, 10, 4, 12, 20, tzinfo=UTC)
    rows, receipts, outside = fomc.ledger_rows(
        parsed.meetings, captured_at=captured, raw_sha256=FIXTURE_SHA
    )
    # 2026-09-16 (18 days back) · 2026-10-28 · 2026-12-09 · eight 2027 · 2028-01-26.
    assert [r["event_id"] for r in rows][:3] == [
        "US:FED:FOMC:2026-09-16", "US:FED:FOMC:2026-10-28", "US:FED:FOMC:2026-12-09",
    ]  # fmt: skip
    assert len(rows) == 12 and outside == 45
    first = rows[1]
    assert first["scheduled_at_utc"] == "2026-10-28T18:00:00Z"
    assert (
        first["kind"] == "FOMC"
        and first["country"] == "US"
        and first["quality"] == "OFFICIAL_SCHEDULE"
    )
    assert first["source_url"] == fomc.PAGE_URL and first["source_sha256"] == FIXTURE_SHA
    assert first["received_at_utc"] == "2026-10-04T12:20:00Z"
    assert first["statement_time_basis"] == fomc.STATEMENT_TIME_BASIS
    assert rows[2]["summary_of_economic_projections"] is True
    assert all(
        r["raw_sha256"] == FIXTURE_SHA and r["captured_at_utc"] == "2026-10-04T12:20:00Z"
        for r in receipts
    )


def test_redesigned_page_is_an_error_not_an_empty_calendar() -> None:
    with pytest.raises(fomc.FomcCalendarError):
        fomc.parse_fomc_calendar(
            b"<html><body><h4>Meeting calendars</h4><p>moved</p></body></html>"
        )
    # A row the parser cannot read is counted, never guessed.
    page = (
        '<h4><a id="1">2030 FOMC Meetings</a></h4>'
        '<div class="fomc-meeting__month"><strong>Smarch</strong></div><div class="fomc-meeting__date">3-4</div>'
        '<div class="fomc-meeting__month"><strong>March</strong></div><div class="fomc-meeting__date">TBD</div>'
        '<div class="fomc-meeting__month"><strong>June</strong></div><div class="fomc-meeting__date">9-10*</div>'
    )
    parsed = fomc.parse_fomc_calendar(page)
    assert [m.decision for m in parsed.meetings] == [date(2030, 6, 10)]
    assert parsed.stats["skipped"] == {"UNREADABLE_DATE_CELL": 1, "UNREADABLE_MONTH_CELL": 1}


def test_job_commits_to_the_ledger_and_ingest_carries_fomc_to_events(
    tmp_path: Path, capsys
) -> None:
    ledger = tmp_path / "state" / "macro_releases.sqlite3"
    # dry-run: nothing written.
    argv = ["--ledger", str(ledger), "--from-file", str(FIXTURE)]
    assert job.main(argv, now_ns=lambda: FETCHED_NS) == 0
    summary = json.loads(capsys.readouterr().out)
    assert summary["dry_run"] is True and summary["rows"] == 12 and not ledger.exists()
    assert summary["next_meeting"] == "2026-10-28T18:00:00Z" and summary["sha256"] == FIXTURE_SHA

    assert job.main([*argv, "--commit"], now_ns=lambda: FETCHED_NS) == 0
    assert json.loads(capsys.readouterr().out)["captured"] == 12
    folded = MacroReleaseStore(ledger, read_only=True).latest(None, None)
    oct28 = next(r for r in folded if r["event_id"] == "US:FED:FOMC:2026-10-28")
    assert (
        oct28["summary_of_economic_projections"] is False
        and oct28["schedule_source"] == "FED_FOMC_CALENDAR"
    )
    # The same page re-run is the same snapshot (immutable store: same key, same payload).
    assert job.main([*argv, "--commit"], now_ns=lambda: FETCHED_NS) == 0
    capsys.readouterr()

    # ingest_macro_schedule reads the ledger: FOMC is a tracked US kind, available = this receipt.
    rows, skipped = ingest_macro_schedule.schedule_rows(
        ingest_macro_schedule.read_snapshots(ledger), now_ns=FETCHED_NS + 1
    )
    fomc_rows = [r for r in rows if r["event_kind"] == "MACRO_RELEASE_SCHEDULED"]
    assert len(fomc_rows) == 12 and not skipped
    payload = json.loads(
        next(r for r in fomc_rows if r["source_event_id"] == "US:FED:FOMC:2026-10-28")[
            "payload_json"
        ]
    )
    assert payload == {
        "country": "US", "kind": "FOMC", "ledger_event_id": "US:FED:FOMC:2026-10-28",
        "scheduled_at_utc": "2026-10-28T18:00:00Z", "scheduled_at_utc_ns": 1_793_210_400_000_000_000,
    }  # fmt: skip
    assert all(r["available_at_ns"] == FETCHED_NS for r in fomc_rows)


def test_job_writes_nothing_when_the_page_reaches_no_future_meeting(tmp_path: Path, capsys) -> None:
    ledger = tmp_path / "macro_releases.sqlite3"
    after_last = 1_893_456_000_000_000_000  # 2030-01-01
    code = job.main(
        ["--ledger", str(ledger), "--from-file", str(FIXTURE), "--commit"],
        now_ns=lambda: after_last,
    )
    assert code == job.EXIT_SOURCE and not ledger.exists()
    assert json.loads(capsys.readouterr().out)["error"].startswith("NO_FUTURE_MEETING")


def test_job_reports_a_fetch_failure_without_writing(tmp_path: Path, capsys) -> None:
    import httpx

    def handler(request: httpx.Request) -> httpx.Response:
        assert str(request.url) == fomc.PAGE_URL
        return httpx.Response(403, text="blocked")

    ledger = tmp_path / "macro_releases.sqlite3"
    with httpx.Client(transport=httpx.MockTransport(handler)) as client:
        code = job.main(
            ["--ledger", str(ledger), "--commit"], http=client, now_ns=lambda: FETCHED_NS
        )
    assert code == job.EXIT_SOURCE and not ledger.exists()
    assert "HTTP 403" in json.loads(capsys.readouterr().out)["error"]


def test_legacy_brief_fallback_leaves_fomc_rows_out(tmp_path: Path, capsys) -> None:
    """The desk's US entry hold reads the ledger only when the official collection failed; FOMC rows there
    would switch that hold on for FOMC days on failure days only (owner decision, not this change)."""
    ledger = tmp_path / "macro_releases.sqlite3"
    assert job.main(["--ledger", str(ledger), "--from-file", str(FIXTURE), "--commit"],
                    now_ns=lambda: FETCHED_NS) == 0  # fmt: skip
    capsys.readouterr()
    bls = {
        "schema": "macro_release.v1", "event_id": "US:BLS:CPI:2026-10-14", "kind": "CPI", "country": "US",
        "scheduled_at_utc": "2026-10-14T12:30:00Z", "source_type": "FACT", "schedule_source": "BLS",
        "quality": "OFFICIAL_SCHEDULE", "received_at_utc": "2026-10-04T12:21:00Z",
    }  # fmt: skip
    MacroReleaseStore(ledger).capture(
        [bls],
        [
            {
                "event_id": bls["event_id"],
                "captured_at_utc": "2026-10-04T12:21:00Z",
                "raw_sha256": "1" * 64,
            }
        ],
    )
    subject = importlib.import_module("stockbot.analysis.refresh_desk_market_data")
    assert [r["event_id"] for r in subject._macro_rows(tmp_path)] == ["US:BLS:CPI:2026-10-14"]
