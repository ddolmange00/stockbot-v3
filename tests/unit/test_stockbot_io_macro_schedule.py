"""STRATEGY §9 macro event window — schedule ledger → lake ``events`` (`ingest_macro_schedule`).

The ledger rows copy the shape of the real ``macro_releases.sqlite3`` (``macro_release_snapshots``,
read-only 2026-10-04): BLS schedule and actual-value snapshots of one release alternate ``quality``
(OFFICIAL_SCHEDULE ↔ OFFICIAL_CURRENT_SERIES) — that must not make revisions; a moved date must.
"""

from __future__ import annotations

import json
import sqlite3
from pathlib import Path

import pytest
import stockcore
from stockbot_io.jobs import ingest_macro_schedule as job

NOW = 1_791_114_000_000_000_000  # 2026-10-04


def _ledger(path: Path, rows: list[tuple[str, str, str, dict]]) -> Path:
    conn = sqlite3.connect(path)
    conn.execute(
        "CREATE TABLE macro_release_snapshots (event_id TEXT NOT NULL, captured_at_utc TEXT NOT NULL, "
        "source_type TEXT NOT NULL, payload_json TEXT NOT NULL, raw_sha256 TEXT NOT NULL, "
        "PRIMARY KEY (event_id, captured_at_utc, source_type))"
    )
    for event_id, captured, source_type, payload in rows:
        conn.execute(
            "INSERT INTO macro_release_snapshots VALUES (?, ?, ?, ?, ?)",
            (event_id, captured, source_type, json.dumps(payload), "0" * 64),
        )
    conn.commit()
    conn.close()
    return path


def _ppi(scheduled: str, received: str, quality: str) -> dict:
    return {
        "country": "US", "event_id": "US:BLS:PPI:2026-12-15", "kind": "PPI", "quality": quality,
        "received_at_utc": received, "schedule_source": "BLS", "scheduled_at_utc": scheduled,
        "schema": "macro_release.v1", "source_status": "LIVE_OK", "source_type": "FACT",
        "source_url": "https://www.bls.gov/schedule/news_release/",
    }


def _rows(lake: Path) -> list[dict]:
    out: list[dict] = []
    root = lake / "events"
    for partition in sorted(p for p in root.glob("market=*/source=*/period=*") if p.is_dir()):
        rel = partition.relative_to(root).as_posix()
        out.extend(stockcore.lake_read_rows(str(lake), "events", rel)["rows"])
    return out


def test_schedule_rows_collapse_recaptures_and_revise_moves(tmp_path: Path) -> None:
    ledger = _ledger(
        tmp_path / "macro_releases.sqlite3",
        [
            ("US:BLS:PPI:2026-12-15", "2026-09-01T13:00:02Z", "FACT",
             _ppi("2026-12-15T13:30:00Z", "2026-09-01T13:00:02Z", "OFFICIAL_SCHEDULE")),
            ("US:BLS:PPI:2026-12-15", "2026-09-02T13:00:02Z", "FACT",
             _ppi("2026-12-15T13:30:00Z", "2026-09-02T13:00:02Z", "OFFICIAL_CURRENT_SERIES")),
            ("KR:MODS:CPI:2026-11-03", "2026-09-03T06:00:01Z", "FACT",
             {"country": "KR", "kind": "CPI", "scheduled_at_utc": "2026-11-02T23:00:00Z",
              "received_at_utc": "2026-09-03T06:00:01Z", "source_type": "FACT"}),
            ("EU:X:ZEW:2026-10-13", "2026-09-03T06:00:01Z", "SURVEY_CONSENSUS",
             {"country": "EUR", "kind": "ZEW_ECONOMIC_SENTIMENT", "scheduled_at_utc": "2026-10-13T09:00:00Z"}),
            ("US:BEA:GDP:2026-10-29", "2026-09-04T13:00:00Z", "SURVEY_CONSENSUS",
             {"country": "US", "kind": "GDP", "scheduled_at_utc": "2026-10-29T08:30:00"}),
        ],
    )
    lake = tmp_path / "lake" / "canonical"
    assert job.main(["--ledger", str(ledger), "--lake-root", str(lake), "--commit", "--no-gc"],
                    now_ns=lambda: NOW) == 0
    rows = _rows(lake)
    schedule = [r for r in rows if r["event_kind"] == job.EVENT_KIND]
    assert len(schedule) == 3  # PPI once (quality flip is not a revision), KR CPI, GDP; EUR skipped
    ppi = next(r for r in schedule if r["source_event_id"] == "US:BLS:PPI:2026-12-15")
    payload = json.loads(ppi["payload_json"])
    assert payload == {
        "country": "US", "kind": "PPI", "ledger_event_id": "US:BLS:PPI:2026-12-15",
        "scheduled_at_utc": "2026-12-15T13:30:00Z", "scheduled_at_utc_ns": 1_797_341_400_000_000_000,
    }
    assert ppi["availability_policy"] == "EXACT"
    assert ppi["available_at_ns"] == job.instant_ns("2026-09-01T13:00:02Z")
    assert ppi["instrument_id"] is None
    gdp = next(r for r in schedule if r["source_event_id"] == "US:BLS:GDP:2026-10-29"
               or r["source_event_id"] == "US:BEA:GDP:2026-10-29")
    assert json.loads(gdp["payload_json"])["scheduled_at_utc_ns"] is None  # naive: not assumed UTC
    assert gdp["quality"] == "DEGRADED"
    capture = [r for r in rows if r["event_kind"] == job.CAPTURE_KIND]
    assert len(capture) == 1
    assert capture[0]["available_at_ns"] == job.instant_ns("2026-09-04T13:00:00Z")

    # Same ledger again: nothing new.
    assert job.main(["--ledger", str(ledger), "--lake-root", str(lake), "--commit", "--no-gc"],
                    now_ns=lambda: NOW + 1) == 0
    assert len(_rows(lake)) == len(rows)

    # The PPI date moves: next revision, from its own receipt.
    conn = sqlite3.connect(ledger)
    conn.execute(
        "INSERT INTO macro_release_snapshots VALUES (?, ?, ?, ?, ?)",
        ("US:BLS:PPI:2026-12-15", "2026-10-01T13:00:02Z", "FACT",
         json.dumps(_ppi("2026-12-16T13:30:00Z", "2026-10-01T13:00:02Z", "OFFICIAL_SCHEDULE")), "1" * 64),
    )
    conn.commit()
    conn.close()
    assert job.main(["--ledger", str(ledger), "--lake-root", str(lake), "--commit", "--no-gc"],
                    now_ns=lambda: NOW + 2) == 0
    ppis = sorted((r for r in _rows(lake) if r["source_event_id"] == "US:BLS:PPI:2026-12-15"),
                  key=lambda r: r["revision"])
    assert [r["revision"] for r in ppis] == [0, 1]
    assert ppis[1]["supersedes"] == ppis[0]["event_id"]
    assert json.loads(ppis[1]["payload_json"])["scheduled_at_utc"] == "2026-12-16T13:30:00Z"
    captures = [r for r in _rows(lake) if r["event_kind"] == job.CAPTURE_KIND]
    assert max(r["available_at_ns"] for r in captures) == job.instant_ns("2026-10-01T13:00:02Z")


def test_missing_ledger_is_a_source_failure(tmp_path: Path) -> None:
    assert job.main(["--ledger", str(tmp_path / "none.sqlite3"), "--lake-root", str(tmp_path)]) == 2


@pytest.mark.parametrize(
    ("text", "expected"),
    [("2026-12-15T13:30:00Z", 1_797_341_400_000_000_000), ("2026-12-15T22:30:00+09:00", 1_797_341_400_000_000_000),
     ("2026-12-15T13:30:00", None), ("", None), (None, None), ("not a date", None)],
)
def test_instant_ns(text, expected) -> None:
    assert job.instant_ns(text) == expected
