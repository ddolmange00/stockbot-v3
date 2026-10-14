"""``scripts/ops/data_jobs/ownership.py`` — 범위 → 받기 → 생산 순서와 멈춤 규칙(실행 파일은 가짜)."""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

import pytest

_JOB = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs" / "ownership.py"


def _load():
    spec = importlib.util.spec_from_file_location("data_job_ownership", _JOB)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@pytest.fixture
def job(tmp_path, monkeypatch):
    module = _load()
    bins = {}
    for name in ("stock-surface.exe", "stock-filings.exe", "stock-analysis.exe"):
        path = tmp_path / "bin" / name
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(b"")
        bins[name] = str(path)
    calls: list[list[str]] = []
    codes: dict[str, int] = {}

    def fake_run(command, **_kwargs):
        calls.append(list(command))
        return subprocess.CompletedProcess(command, codes.get(command[1], 0), stdout="{}\n", stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    argv = ["--data-root", str(tmp_path / "data"), "--env-file", str(tmp_path / "x.env"),
            "--surface-bin", bins["stock-surface.exe"], "--filings-bin", bins["stock-filings.exe"],
            "--compute-bin", bins["stock-analysis.exe"]]  # fmt: skip
    return module, calls, codes, argv, tmp_path


def test_a_scheduled_run_reads_the_scope_then_fetches_then_produces(job):
    module, calls, _codes, argv, tmp_path = job
    code = module.main([*argv, "--market", "KR", "--runtime-state", "S1", "--runtime-state", "S2",
                        "--shadow-config", "C1"])  # fmt: skip
    assert code == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["interest-symbols", "dart-ownership", "ownership"]
    scope = str(tmp_path / "data" / "state" / "ownership" / "scope_KR.txt")
    assert calls[0][calls[0].index("--out") + 1] == scope
    assert calls[0].count("--runtime-state") == 2 and "C1" in calls[0]
    assert calls[1][calls[1].index("--symbols-file") + 1] == scope
    assert calls[2][-4:] == ["--data-root", str(tmp_path / "data"), "--mode", "commit"]


def test_an_unread_scope_fetches_nothing(job):
    module, calls, codes, argv, _tmp = job
    codes["interest-symbols"] = 2
    code = module.main([*argv, "--market", "KR", "--runtime-state", "S", "--shadow-config", "C"])
    assert code == module.rd.EXIT_SOURCE
    assert [c[1] for c in calls] == ["interest-symbols"]


def test_a_requested_symbol_skips_the_scope_and_a_partial_fetch_still_produces(job):
    module, calls, codes, argv, tmp_path = job
    codes["sec-form4"] = 2
    code = module.main([*argv, "--market", "US", "--symbol", " AAPL "])
    assert code == module.rd.EXIT_PARTIAL
    assert [c[1] for c in calls] == ["sec-form4", "ownership"]
    request = tmp_path / "data" / "state" / "ownership" / "scope_US_request.txt"
    assert request.read_text(encoding="utf-8") == "AAPL\n"


def test_a_cache_write_failure_stops_before_producing(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-ownership"] = 3
    assert module.main([*argv, "--market", "KR", "--symbol", "005930"]) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["dart-ownership"]
