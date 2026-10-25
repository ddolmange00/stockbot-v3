"""``scripts/ops/data_jobs/ownership.py`` — 범위 → 받기 → 생산 순서와 멈춤 규칙(실행 파일은 가짜)."""

from __future__ import annotations

import importlib.util
import subprocess
import time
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
                        "--shadow-config", "C1"], stored_symbols=lambda _root, _market: [])  # fmt: skip
    assert code == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["interest-symbols", "dart-ownership", "dart-company", "dart-dilution",
                                     "dart-risk", "ownership", "dilution", "risk-factors"]  # fmt: skip
    scope = str(tmp_path / "data" / "state" / "ownership" / "scope_KR.txt")
    assert calls[0][calls[0].index("--out") + 1] == scope
    assert calls[0].count("--runtime-state") == 2 and "C1" in calls[0]
    for fetch in calls[1:5]:
        assert fetch[fetch.index("--symbols-file") + 1] == scope
    assert calls[5][-4:] == ["--data-root", str(tmp_path / "data"), "--mode", "commit"]
    assert calls[7][:4] == [calls[7][0], "risk-factors", "--market", "KR"]


def test_the_scope_adds_the_stored_analyses(job, monkeypatch):
    """company_analysis port (lead 6e 2026-10-15): the scope = the interest plus the market's stored analyses — the
    interest order first, no repeats; a lake that cannot be read leaves the interest scope and a partial run."""
    module, calls, _codes, argv, tmp_path = job
    scope = tmp_path / "data" / "state" / "ownership" / "scope_KR.txt"
    original = module.subprocess.run

    def interest_writes(command, **kwargs):
        if command[1] == "interest-symbols":
            out = Path(command[command.index("--out") + 1])
            out.write_text("005930\n000660\n", encoding="utf-8")
        return original(command, **kwargs)

    monkeypatch.setattr(module.subprocess, "run", interest_writes)
    asked: list[tuple[Path, str]] = []

    def stored(data_root, market):
        asked.append((data_root, market))
        return ["000660", "035720", " 035720 ", "", "247540"]

    run = [*argv, "--market", "KR", "--runtime-state", "S", "--shadow-config", "C"]
    assert module.main(run, stored_symbols=stored) == module.rd.EXIT_OK
    assert asked == [(tmp_path / "data", "KR")]
    assert scope.read_text(encoding="utf-8") == "005930\n000660\n035720\n247540\n"
    assert calls[1][calls[1].index("--symbols-file") + 1] == str(scope)

    def unreadable(_data_root, _market):
        raise RuntimeError("lake")

    calls.clear()
    assert module.main(run, stored_symbols=unreadable) == module.rd.EXIT_PARTIAL
    assert scope.read_text(encoding="utf-8") == "005930\n000660\n"
    assert [c[1] for c in calls][:2] == ["interest-symbols", "dart-ownership"]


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
    assert [c[1] for c in calls] == ["sec-form4", "sec-10k", "sec-documents", "ownership", "risk-factors",
                                     "segments", "relations"]  # fmt: skip
    # sec-documents stops itself within the request's budget; the other fetchers take no deadline.
    documents = next(c for c in calls if c[1] == "sec-documents")
    left_s = (int(documents[documents.index("--deadline-ns") + 1]) - time.time_ns()) / 1e9
    assert 0 < left_s <= module.REQUEST_DEADLINE_SECONDS
    assert "--deadline-ns" not in next(c for c in calls if c[1] == "sec-form4")
    request = tmp_path / "data" / "state" / "ownership" / "scope_US_request.txt"
    assert request.read_text(encoding="utf-8") == "AAPL\n"


def test_a_callers_symbols_file_is_the_scope_and_fetch_only_produces_nothing(job):
    """T4.1-B: ``company_analysis.py`` US pre-fetches its batch — ``--symbols-file`` is the scope as given
    (no interest scope, no surface binary needed), ``--fetch-only`` runs the fetch steps only (no compute
    binary needed) and the sec-documents deadline grows per name past the first."""
    module, calls, codes, argv, tmp_path = job
    names = tmp_path / "us_batch.txt"
    names.write_text("AAPL\nMSFT\nNVDA\n", encoding="utf-8")
    surface, compute = argv[argv.index("--surface-bin") + 1], argv[argv.index("--compute-bin") + 1]
    Path(surface).unlink()
    Path(compute).unlink()
    code = module.main([*argv, "--market", "US", "--symbols-file", str(names), "--fetch-only"])
    assert code == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["sec-form4", "sec-10k", "sec-documents"]
    for fetch in calls:
        assert fetch[fetch.index("--symbols-file") + 1] == str(names)
    assert names.read_text(encoding="utf-8") == "AAPL\nMSFT\nNVDA\n"  # the caller's file, untouched
    documents = next(c for c in calls if c[1] == "sec-documents")
    left_s = (int(documents[documents.index("--deadline-ns") + 1]) - time.time_ns()) / 1e9
    budget = module.REQUEST_DEADLINE_SECONDS + 2 * module.LIST_DEADLINE_SECONDS_PER_NAME
    assert module.REQUEST_DEADLINE_SECONDS < left_s <= budget
    # A partial fetch is a partial run; still nothing is produced.
    calls.clear()
    codes["sec-10k"] = 2
    assert module.main([*argv, "--market", "US", "--symbols-file", str(names), "--fetch-only"]) == module.rd.EXIT_PARTIAL
    assert [c[1] for c in calls] == ["sec-form4", "sec-10k", "sec-documents"]


def test_a_symbols_file_without_fetch_only_produces_like_a_request(job):
    module, calls, _codes, argv, tmp_path = job
    names = tmp_path / "names.txt"
    names.write_text("AAPL\n", encoding="utf-8")
    assert module.main([*argv, "--market", "US", "--symbols-file", str(names)]) == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["sec-form4", "sec-10k", "sec-documents", "ownership", "risk-factors",
                                     "segments", "relations"]  # fmt: skip


def test_a_long_symbols_file_keeps_the_scheduled_deadline_cap(job):
    module, calls, _codes, argv, tmp_path = job
    names = tmp_path / "names.txt"
    names.write_text("".join(f"N{i:03d}\n" for i in range(200)), encoding="utf-8")
    assert module.main([*argv, "--market", "US", "--symbols-file", str(names), "--fetch-only"]) == module.rd.EXIT_OK
    documents = next(c for c in calls if c[1] == "sec-documents")
    left_s = (int(documents[documents.index("--deadline-ns") + 1]) - time.time_ns()) / 1e9
    assert module.TIMEOUTS["fetch"] - 360 < left_s <= module.TIMEOUTS["fetch"] - 300


def test_an_unreadable_symbols_file_fetches_nothing(job):
    module, calls, _codes, argv, tmp_path = job
    code = module.main([*argv, "--market", "US", "--symbols-file", str(tmp_path / "absent.txt"), "--fetch-only"])
    assert code == module.rd.EXIT_USAGE and calls == []
    with pytest.raises(SystemExit):
        module.main([*argv, "--market", "US", "--symbol", "AAPL", "--symbols-file", str(tmp_path / "x.txt")])


def test_a_cache_write_failure_stops_before_producing(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-ownership"] = 3
    assert module.main([*argv, "--market", "KR", "--symbol", "005930"]) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["dart-ownership"]


def test_a_partial_kr_fetch_still_produces_every_ledger(job):
    module, calls, codes, argv, _tmp = job
    codes["dart-dilution"] = 2
    assert module.main([*argv, "--market", "KR", "--symbol", "005930"]) == module.rd.EXIT_PARTIAL
    assert [c[1] for c in calls] == ["dart-ownership", "dart-company", "dart-dilution", "dart-risk", "ownership",
                                     "dilution", "risk-factors"]  # fmt: skip


def test_an_answered_request_runs_the_ownership_job_for_its_symbol(tmp_path, monkeypatch):
    """``analysis_requests.fetch_ownership``: ``ownership.py --symbol`` with the request's market, the
    env file and data root, the market's call budget; no env file = skipped; a failure is logged."""
    spec = importlib.util.spec_from_file_location(
        "data_job_analysis_requests", _JOB.parent / "analysis_requests.py"
    )
    assert spec is not None and spec.loader is not None
    requests = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(requests)
    calls: list[list[str]] = []
    lines: list[str] = []

    def fake_run(command, **_kwargs):
        calls.append(list(command))
        return subprocess.CompletedProcess(command, 2, stdout="", stderr="")

    monkeypatch.setattr(requests.subprocess, "run", fake_run)
    requests.fetch_ownership("KR", "005930", "env/x.env", tmp_path, lines.append)
    assert calls[0][1] == str(_JOB)
    assert calls[0][2:-2] == ["--market", "KR", "--symbol", "005930", "--env-file", "env/x.env",
                              "--data-root", str(tmp_path), "--max-calls", "50"]  # fmt: skip
    # ownership.py ends its steps before this job's limit (F25 report 2026-10-25: no step outlives a kill).
    assert calls[0][-2] == "--deadline-ns"
    left_s = (int(calls[0][-1]) - time.time_ns()) / 1e9
    limit = requests.OWNERSHIP_TIMEOUT_SECONDS - requests.OWNERSHIP_MARGIN_S
    assert limit - 30 < left_s <= limit
    assert lines[-1].endswith("KR:005930 ownership exit=2")
    requests.fetch_ownership("US", "AAPL", None, tmp_path, lines.append)
    assert len(calls) == 1 and "skipped" in lines[-1]

    def timeout(command, **_kwargs):
        raise subprocess.TimeoutExpired(command, 1)

    monkeypatch.setattr(requests.subprocess, "run", timeout)
    requests.fetch_ownership("US", "AAPL", "e", tmp_path, lines.append)
    assert lines[-1].endswith(f"ownership not fetched — timeout ({requests.OWNERSHIP_TIMEOUT_SECONDS}s)")


def test_a_scheduled_us_run_leaves_the_10k_ledgers_to_the_market_wide_job(job):
    module, calls, _codes, argv, _tmp = job
    code = module.main([*argv, "--market", "US", "--runtime-state", "S", "--shadow-config", "C"],
                       stored_symbols=lambda _root, _market: [])  # fmt: skip
    assert code == module.rd.EXIT_OK
    assert [c[1] for c in calls] == ["interest-symbols", "sec-form4", "sec-10k", "sec-documents",
                                     "ownership"]  # fmt: skip
    # The scheduled run's sec-documents stops 5 min before the fetch step's timeout.
    documents = next(c for c in calls if c[1] == "sec-documents")
    left_s = (int(documents[documents.index("--deadline-ns") + 1]) - time.time_ns()) / 1e9
    assert module.REQUEST_DEADLINE_SECONDS < left_s <= module.TIMEOUTS["fetch"] - 300
