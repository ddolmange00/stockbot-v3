"""``scripts/ops/data_jobs/setup_facts.py`` — runs ``stock-analysis setup-facts --mode commit`` and maps its exit code."""

from __future__ import annotations

import sys
from datetime import UTC, datetime
from pathlib import Path

_JOBS = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import _refdata as rd  # noqa: E402
import setup_facts  # noqa: E402

_NOW = datetime(2026, 10, 6, 12, 40, tzinfo=UTC)


def _fake_bin(tmp_path: Path, code: int) -> Path:
    """A stand-in for stock-analysis.exe: echoes its arguments, exits ``code``."""
    path = tmp_path / "fake-analysis.cmd"
    path.write_text(f"@echo off\r\necho ARGS %*\r\nexit /b {code}\r\n", encoding="ascii")
    return path


def test_without_the_compute_binary_no_fact_is_made(tmp_path: Path) -> None:
    code = setup_facts.main(
        ["--market", "KR", "--data-root", str(tmp_path), "--compute-bin", str(tmp_path / "absent.exe")], now=_NOW
    )
    assert code == rd.EXIT_SOURCE


def test_commit_mode_is_called_and_a_lake_failure_is_a_write_failure(tmp_path: Path) -> None:
    code = setup_facts.main(
        ["--market", "US", "--data-root", str(tmp_path), "--compute-bin", str(_fake_bin(tmp_path, 3))], now=_NOW
    )
    assert code == rd.EXIT_WRITE
    log = next((tmp_path / "state" / "logs" / "setup_facts").glob("US-*.log")).read_text(encoding="utf-8")
    assert "ARGS setup-facts --market US --data-root" in log and "--mode commit" in log
    assert "stock-analysis setup-facts exit=3" in log


def test_done_is_ok(tmp_path: Path) -> None:
    code = setup_facts.main(
        ["--market", "KR", "--data-root", str(tmp_path), "--compute-bin", str(_fake_bin(tmp_path, 0))], now=_NOW
    )
    assert code == rd.EXIT_OK


def test_the_events_part_calls_setup_events(tmp_path: Path) -> None:
    code = setup_facts.main(
        ["--market", "KR", "--data-root", str(tmp_path), "--part", "events", "--compute-bin", str(_fake_bin(tmp_path, 0))],
        now=_NOW,
    )
    assert code == rd.EXIT_OK
    log = next((tmp_path / "state" / "logs" / "setup_facts").glob("KR-*.log")).read_text(encoding="utf-8")
    assert "ARGS setup-events --market KR" in log and "--mode commit" in log
