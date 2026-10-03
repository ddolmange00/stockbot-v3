"""Export must agree with the Rust calendar before replacing any output file."""

from __future__ import annotations

import json
import sys
from datetime import date
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "python"))

from stockbot_io.jobs.export_calendar import build_calendar_document, main
from stockbot_io.normalize.sessions import SessionError


def phases() -> dict[str, int]:
    # Test phase policy; not an exchange announcement for extended/auction hours.
    return {"pre_open": 480, "open_auction": 590, "regular_open": 600,
            "close_auction": 920, "after_hours": 940, "closed": 1200, "session_complete": 930}


def test_special_open_requires_explicit_phase_source_and_matches_regular_bounds() -> None:
    start = end = date(2026, 1, 2)
    with pytest.raises(SessionError, match="explicit sourced phase table"):
        build_calendar_document(start, end)
    with pytest.raises(SessionError, match="source revision"):
        build_calendar_document(start, end, kr_phase_hours={start.isoformat(): phases()})
    result = build_calendar_document(start, end,
        kr_phase_hours={start.isoformat(): phases()}, phase_revision="fixture-phases-v1")
    assert result["kr"] == ["2026-01-02"]
    assert result["kr_session_hours"] == {"2026-01-02": phases()}
    assert result["source_revisions"]["kr_phases"] == "fixture-phases-v1"


def test_early_close_and_measured_kr_closures_are_preserved() -> None:
    result = build_calendar_document(date(2026, 11, 26), date(2026, 11, 28))
    assert result["us"] == ["2026-11-27"]
    assert result["us_early_closes"] == ["2026-11-27"]
    assert result["kr_session_hours"] == {}
    assert build_calendar_document(date(2026, 6, 3), date(2026, 6, 3))["kr"] == []


@pytest.mark.parametrize("day", ["2026-01-01", "2026-01-05"])
def test_closed_or_uncovered_override_is_refused(day: str) -> None:
    with pytest.raises(SessionError, match="closed or uncovered"):
        build_calendar_document(date(2026, 1, 2), date(2026, 1, 2),
            kr_phase_hours={day: phases()}, phase_revision="fixture")


def test_export_failure_preserves_existing_file_and_success_is_loader_shaped(tmp_path: Path) -> None:
    out = tmp_path / "calendar.json"
    out.write_text("previous", encoding="utf-8")
    argv = ["--start", "2026-01-02", "--end", "2026-01-02", "--output", str(out)]
    with pytest.raises(SystemExit) as failure:
        main(argv)
    assert failure.value.code == 2
    assert out.read_text(encoding="utf-8") == "previous"
    source = tmp_path / "phase-hours.json"
    source.write_text(json.dumps({"2026-01-02": phases()}), encoding="utf-8")
    assert main([*argv, "--kr-phase-hours", str(source), "--phase-revision", "fixture"]) == 0
    document = json.loads(out.read_text(encoding="utf-8"))
    assert set(document) == {"kr", "us", "kr_early_closes", "us_early_closes",
                             "kr_session_hours", "source_revisions"}
    assert document["kr_session_hours"]["2026-01-02"]["regular_open"] == 600
    assert not list(tmp_path.glob("*.tmp"))
