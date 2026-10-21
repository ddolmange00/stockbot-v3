"""``scripts/ops/data_jobs/business_reports.py`` — 받기 → 생산 순서와 멈춤 규칙(실행 파일은 가짜)."""

from __future__ import annotations

import importlib.util
import subprocess
from pathlib import Path

import pytest

_JOB = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs" / "business_reports.py"


def _load():
    spec = importlib.util.spec_from_file_location("data_job_business_reports", _JOB)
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
        return subprocess.CompletedProcess(command, codes.get(command[1], 0), stdout="{}\n", stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    argv = ["--data-root", str(tmp_path / "data"), "--env-file", str(tmp_path / "x.env"),
            "--filings-bin", bins["stock-filings.exe"], "--compute-bin", bins["stock-analysis.exe"]]  # fmt: skip
    return module, calls, codes, argv, tmp_path


def test_a_run_fetches_market_wide_then_produces_the_three_ledgers(job):
    module, calls, _codes, argv, tmp_path = job
    assert module.main([*argv, "--max-calls", "300", "--max-mb", "200"]) == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["dart-business", "relations", "segments", "risk-factors"]
    assert "--symbols-file" not in calls[0]
    assert calls[0][-4:] == ["--max-calls", "300", "--max-mb", "200"]
    for produce in calls[1:]:
        assert produce[2:] == ["--market", "KR", "--data-root", str(tmp_path / "data"), "--mode", "commit"]


def test_a_partial_fetch_still_produces(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-business"] = 2
    assert module.main(argv) == module.rd.EXIT_PARTIAL
    assert [c[1] for c in calls] == ["dart-business", "relations", "segments", "risk-factors"]


def test_a_cache_write_failure_stops_before_producing(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-business"] = 3
    assert module.main(argv) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["dart-business"]


def test_a_refused_commit_stops_the_rest(job):
    module, calls, codes, argv, _tmp = job
    codes["relations"] = 3
    assert module.main(argv) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["dart-business", "relations"]


def test_without_the_binaries_nothing_runs(job, tmp_path):
    module, calls, _codes, argv, _tmp = job
    argv = [a if not a.endswith("stock-filings.exe") else str(tmp_path / "missing.exe") for a in argv]
    assert module.main(argv) == module.rd.EXIT_SOURCE
    assert calls == []


def test_the_us_run_fetches_every_10k_then_produces_the_us_ledgers(job):
    module, calls, _codes, argv, tmp_path = job
    assert module.main([*argv, "--market", "US", "--max-mb", "3000"]) == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["sec-10k", "relations", "segments", "risk-factors"]
    assert "--all" in calls[0] and "--symbols-file" not in calls[0]
    assert calls[0][-2:] == ["--max-mb", "3000"]
    for produce in calls[1:]:
        assert produce[2:] == ["--market", "US", "--data-root", str(tmp_path / "data"), "--mode", "commit"]


def test_a_timed_out_fetch_keeps_what_it_printed(job, monkeypatch):
    module, calls, _codes, argv, tmp_path = job
    line = "DISCLOSURE_DART_STATEMENTS_TRANSPORT kind=tls: error sending request: handshake failure"

    def timing_out(command, **kwargs):
        calls.append(list(command))
        if command[1] == "dart-business":
            raise subprocess.TimeoutExpired(command, kwargs["timeout"], output="", stderr=line + "\n")
        return subprocess.CompletedProcess(command, 0, stdout="{}\n", stderr="")

    monkeypatch.setattr(module.subprocess, "run", timing_out)
    assert module.main(argv) == module.rd.EXIT_PARTIAL
    logged = "".join(p.read_text(encoding="utf-8") for p in (tmp_path / "data" / "state" / "logs").rglob("*.log"))
    assert line in logged and "fetch: 시간 초과(7200s)" in logged
