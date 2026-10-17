"""``scripts/ops/data_jobs/statements.py`` — 받기 → 생산 순서와 멈춤 규칙(실행 파일은 가짜)."""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

import pytest

_JOB = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs" / "statements.py"


def _load():
    spec = importlib.util.spec_from_file_location("data_job_statements", _JOB)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@pytest.fixture
def job(tmp_path, monkeypatch):
    module = _load()
    bins = {}
    for name in ("stock-filings.exe", "stock-analysis.exe"):
        path = tmp_path / "bin" / name
        path.parent.mkdir(exist_ok=True)
        path.write_bytes(b"")
        bins[name] = str(path)
    calls: list[list[str]] = []
    codes: dict[str, int] = {}

    def fake_run(command, **_kwargs):
        calls.append(list(command))
        code = codes.get(command[1], 0)
        return subprocess.CompletedProcess(command, code, stdout="{}\n", stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    argv = ["--data-root", str(tmp_path / "data"), "--env-file", str(tmp_path / "x.env"),
            "--filings-bin", bins["stock-filings.exe"], "--compute-bin", bins["stock-analysis.exe"]]  # fmt: skip
    return module, calls, codes, argv, tmp_path


def test_a_kr_run_fetches_the_dart_statements_then_produces(job):
    """Lead 6e 2026-10-15 (c): dart-statements with the 8,000-call share of the key, then statements --mode commit."""
    module, calls, _codes, argv, tmp_path = job
    assert module.main(argv) == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["dart-statements", "statements"]
    assert calls[0][2:] == ["--data-root", str(tmp_path / "data"), "--env-file", str(tmp_path / "x.env"),
                            "--max-calls", "8000"]  # fmt: skip
    assert calls[1][2:] == [
        "--market",
        "KR",
        "--data-root",
        str(tmp_path / "data"),
        "--mode",
        "commit",
    ]


def test_the_us_run_fetches_the_sec_facts_then_produces(job):
    module, calls, _codes, argv, _tmp = job
    assert module.main([*argv, "--market", "US", "--max-calls", "500"]) == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["sec-facts", "statements"]
    assert calls[0][-2:] == ["--max-calls", "500"]
    assert calls[1][2:4] == ["--market", "US"]


def test_a_partial_fetch_still_produces(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-statements"] = 2
    assert module.main(argv) == module.rd.EXIT_PARTIAL
    assert [c[1] for c in calls] == ["dart-statements", "statements"]


def test_a_cache_write_failure_stops_before_producing(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-statements"] = 3
    assert module.main(argv) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["dart-statements"]


def test_a_refused_commit_is_a_write_failure(job):
    module, calls, codes, argv, _tmp = job
    codes["statements"] = 3
    assert module.main(argv) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["dart-statements", "statements"]


def test_without_the_binaries_nothing_runs(job, tmp_path):
    module, calls, _codes, argv, _tmp = job
    argv = [
        a if not a.endswith("stock-analysis.exe") else str(tmp_path / "missing.exe") for a in argv
    ]
    assert module.main(argv) == module.rd.EXIT_SOURCE
    assert calls == []
