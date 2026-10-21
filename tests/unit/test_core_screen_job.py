"""``scripts/ops/data_jobs/core_screen.py --market US`` — SEC facts first, then ``stock-analysis core-screen`` (Rust)."""

from __future__ import annotations

import sys
from datetime import UTC, datetime
from pathlib import Path

import pytest

_JOBS = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import _refdata as rd  # noqa: E402
import core_screen  # noqa: E402

_NOW = datetime(2026, 10, 14, 0, 30, tzinfo=UTC)


def _fake_bin(tmp_path: Path, code: int) -> Path:
    """A stand-in for stock-analysis.exe: echoes its arguments, exits ``code``."""
    path = tmp_path / "fake-analysis.cmd"
    path.write_text(f"@echo off\r\necho ARGS %*\r\nexit /b {code}\r\n", encoding="ascii")
    return path


def _log(tmp_path: Path) -> str:
    return next((tmp_path / "state" / "logs" / "core_screen").glob("US-*.log")).read_text(encoding="utf-8")


def test_the_us_screen_is_the_rust_binary(tmp_path: Path) -> None:
    code = core_screen.main(
        ["--market", "US", "--data-root", str(tmp_path), "--skip-facts", "--compute-bin", str(_fake_bin(tmp_path, 0))],
        now=_NOW,
    )
    assert code == rd.EXIT_OK
    log = _log(tmp_path)
    assert f"ARGS core-screen --market US --data-root {tmp_path} --print-top 0" in log
    assert "stock-analysis core-screen exit=0" in log


def test_without_the_compute_binary_no_screen_is_made(tmp_path: Path) -> None:
    code = core_screen.main(
        ["--market", "US", "--data-root", str(tmp_path), "--skip-facts", "--compute-bin", str(tmp_path / "absent.exe")],
        now=_NOW,
    )
    assert code == rd.EXIT_SOURCE
    assert "계산기 없음" in _log(tmp_path)


def test_a_lake_failure_is_a_write_failure(tmp_path: Path) -> None:
    code = core_screen.main(
        ["--market", "US", "--data-root", str(tmp_path), "--skip-facts", "--compute-bin", str(_fake_bin(tmp_path, 3))],
        now=_NOW,
    )
    assert code == rd.EXIT_WRITE


def test_unfinished_facts_skip_the_screen(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    from stockbot.markets.us.sources import sec_facts_store

    calls: list[list[str]] = []
    monkeypatch.setattr(sec_facts_store, "main", lambda argv: calls.append(argv) or 1)
    code = core_screen.main(
        ["--market", "US", "--data-root", str(tmp_path), "--compute-bin", str(_fake_bin(tmp_path, 0))], now=_NOW
    )
    assert code == rd.EXIT_PARTIAL
    assert calls and "--refresh-date" in calls[0]
    assert "ARGS" not in _log(tmp_path)


def test_a_kr_refusal_keeps_the_screens_reason_in_the_log(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """2026-10-20 08:19/09:23: KR rc=1 twice and the log held only "rc=1" — the reason (the F2 price-lag gate)
    went to stdout. The screen's own lines are kept now."""

    def refusing(argv: list[str]) -> int:
        print("가격 캐시 마지막 거래일 20261016 이 밸류 마스터 기준일 20261020 보다 거래일 2일 뒤처졌다")
        return 1

    monkeypatch.setattr(core_screen, "_script_main", lambda name: refusing)
    code = core_screen.main(["--market", "KR", "--data-root", str(tmp_path)], now=_NOW)
    assert code == rd.EXIT_SOURCE
    log = next((tmp_path / "state" / "logs" / "core_screen").glob("KR-*.log")).read_text(encoding="utf-8")
    assert "run_core_screen: 가격 캐시 마지막 거래일 20261016" in log
    assert "run_core_screen rc=1" in log
