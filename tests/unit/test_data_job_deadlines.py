"""Data jobs' child processes and time limits (F25 report 2026-10-25).

10-20..10-24 ``company_analysis`` logged hundreds of ``timeout (1800s)`` lines and nothing else: the child's output was
dropped with the kill (seven places), and no layer told its child when it would be killed — the US pre-fetch
(``ownership.py``, 3,600 s) ran three SEC steps each with its own 3,600 s limit, was killed, and left its
``stock-filings sec-documents`` grandchild writing ``sec_documents`` into the assembly window (10-24 17:43:18 kill →
61 commits until 17:57:27; the assembler's first row 17:56:55), and the assembler got a fixed 1,800 s for 100 names at
14-29 s a name (lake commit instants, 10-22..10-24). Here: every killed child's lines reach the job log, every producer
that takes ``--deadline-ns`` gets one before its kill, and a deadline-stopped assembler's unreached names are asked for
again (interrupted), not failed.
"""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import time
from datetime import UTC, datetime
from pathlib import Path
from types import SimpleNamespace

_JOBS = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "data_jobs"

#: A child that prints a line to each stream, then hangs past its parent's limit.
_HANGING_CHILD = (
    "import sys, time\n"
    "print('company-us AAPL analysis_a - added', flush=True)\n"
    "print('fetch failed https://data.sec.gov/x?api_key=SECRETVALUE', file=sys.stderr, flush=True)\n"
    "time.sleep(60)\n"
)


def _load(job: str):
    spec = importlib.util.spec_from_file_location(f"data_job_deadline_{job}", _JOBS / f"{job}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _timeout(command, timeout: float, stdout: str, stderr: str):
    """What ``subprocess.run`` raises at a kill: the output read until then rides on the exception."""
    raise subprocess.TimeoutExpired(command, timeout, output=stdout, stderr=stderr)


def _deadline_left_s(argv: list[str]) -> float:
    return (int(argv[argv.index("--deadline-ns") + 1]) - time.time_ns()) / 1e9


# ── company_analysis ─────────────────────────────────────────────────────────────────────────────


def test_company_analysis_run_step_keeps_what_a_killed_step_printed():
    """A step killed at its limit: what it printed (stdout, then stderr, redacted) reaches the log under its label, then
    the timeout line — 10-20..10-24 only ``timeout (1800s)`` was logged."""
    module = _load("company_analysis")
    lines: list[str] = []
    started = time.monotonic()
    code = module.run_step([sys.executable, "-c", _HANGING_CHILD], label="[x] US company-us", timeout=5, log=lines.append)
    assert time.monotonic() - started < 50
    assert code == -1
    assert lines == [
        "[x] US company-us: company-us AAPL analysis_a - added",
        "[x] US company-us: fetch failed https://data.sec.gov/x?<redacted>",
        "[x] US company-us: timeout (5s)",
    ]
    # A step whose lines live in its own job log (the US pre-fetch, ``echo=False``) adds only the timeout line.
    quiet: list[str] = []
    module.run_step([sys.executable, "-c", _HANGING_CHILD], label="[x] pre", timeout=5, log=quiet.append, echo=False)
    assert quiet == ["[x] pre: timeout (5s)"]


def test_company_analysis_steps_stop_themselves_before_their_kill(tmp_path, monkeypatch):
    """US: ``ownership.py`` and ``company-us`` each get ``--deadline-ns`` = their limit less the margin; KR:
    ``company-kr`` too (``dart-documents`` takes none). The assembler's limit covers the measured pace (100 names at up to
    29 s median a name, 10-22..10-24) and its margin the slowest single name (298.7 s, 10-23)."""
    module = _load("company_analysis")
    assert module.ASSEMBLE_TIMEOUT_SECONDS == {"KR": 3600, "US": 3600}
    assert module.ASSEMBLE_MARGIN_S >= 300
    calls: list[tuple[list[str], float]] = []

    def fake_run(command, **kwargs):
        calls.append((list(command), kwargs["timeout"]))
        return subprocess.CompletedProcess(command, 0, stdout="", stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    for market in ("US", "KR"):
        calls.clear()
        args = module.build_parser().parse_args([
            "--market", market, "--env-file", "env/x.env", "--compute-bin", "bin/stock-analysis.exe",
            "--filings-bin", "bin/stock-filings.exe",
        ])
        prefetch, assemble = module.live_steps(market, args, data_root=tmp_path, observe_dir=tmp_path / "observe",
                                               log=lambda _line: None)  # fmt: skip
        assert prefetch(tmp_path / "b.txt", 2) == 0 and assemble(tmp_path / "b.txt", tmp_path / "r.json") == 0
        (fetch, fetch_limit), (build, build_limit) = calls
        assert fetch_limit == module.PREFETCH_TIMEOUT_SECONDS[market]
        assert build_limit == module.ASSEMBLE_TIMEOUT_SECONDS[market]
        if market == "US":
            left = _deadline_left_s(fetch)
            assert fetch_limit - module.PREFETCH_MARGIN_S - 30 < left <= fetch_limit - module.PREFETCH_MARGIN_S
        else:
            assert "--deadline-ns" not in fetch
        left = _deadline_left_s(build)
        assert build_limit - module.ASSEMBLE_MARGIN_S - 30 < left <= build_limit - module.ASSEMBLE_MARGIN_S
        assert build[-6:-4] == ["--mode", "commit"] or build[-4:-2] == ["--mode", "commit"]


def test_company_analysis_assembler_stopped_at_its_deadline_asks_for_the_rest_again(tmp_path):
    """A receipt that ends with the assembler's ``stopped`` line (its deadline): the rows stand, every name without a
    row is interrupted (asked for again today), and the log says it stopped itself — not a kill."""
    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        submit_analyze_symbol,
    )

    module = _load("company_analysis")
    state = tmp_path / "state"
    now = datetime(2026, 10, 25, 13, 0, tzinfo=UTC)
    day = now.date().isoformat()
    ids = {}
    for s in ("AAPL", "MSFT", "NVDA"):
        job = submit_analyze_symbol(state, symbol=s, fallback_name=s, actor="data_jobs", market="US",
                                    request_id=module.request_id_for("US", s, day), requested_at=now.isoformat())
        ids[s] = job.request_id
    store = AnalyzeSymbolJobStore(state)

    def assemble(_symbols_file: Path, receipt: Path) -> int:
        lines = [
            {"kind": "start", "schema": "company_us_receipt.v2", "cutoff_ns": 1, "mode": "commit"},
            {"kind": "document", "symbol": "AAPL", "analysis_id": "analysis_a", "analysis_revision": "r",
             "evidence_set_id": "e", "written": "added"},
            {"kind": "stopped", "reason": "deadline", "documents": 1, "unreached": ["MSFT", "NVDA"]},
        ]  # fmt: skip
        receipt.write_text("".join(json.dumps(line) + "\n" for line in lines), encoding="utf-8")
        return 0

    lines: list[str] = []
    batch = module.run_batch(
        "US", list(ids.values()), store=store, state_dir=state, observe_dir=tmp_path / "observe",
        prefetch=lambda _f, _n: 0, assemble=assemble, log=lines.append, clock=lambda: now,
    )
    assert batch == module.Batch(succeeded=1, failed=2, prefetch_exit=0, assemble_exit=0, interrupted=2)
    assert store.load(ids["AAPL"]).status is AnalyzeSymbolJobStatus.SUCCEEDED
    for symbol in ("MSFT", "NVDA"):
        job = store.load(ids[symbol])
        assert job.detail == "ANALYSIS_FAILED: company-us 시간 초과/중단(마감 전 정지)"
        assert module.is_interrupted(job)
    assert module.interrupted_today(store.load_all().jobs, "US", day) == ["MSFT", "NVDA"]
    assert any("stopped at its deadline: 1 of 3 names answered" in line for line in lines)
    assert not any("no done line" in line for line in lines)


# ── ownership.py ────────────────────────────────────────────────────────────────────────────────


def _ownership(tmp_path, monkeypatch, killed: tuple[str, ...] = ()):
    """ownership.py with stand-in steps; a step in ``killed`` runs to its limit (the clock moves on by it) and is
    ended there, its lines on the exception."""
    module = _load("ownership")
    filings = tmp_path / "bin" / "stock-filings.exe"
    filings.parent.mkdir(exist_ok=True)
    filings.write_bytes(b"")
    calls: list[tuple[list[str], float]] = []
    moved = [0]
    clock = SimpleNamespace(monotonic=time.monotonic, time_ns=lambda: time.time_ns() + moved[0])
    monkeypatch.setattr(module, "time", clock)

    def fake_run(command, **kwargs):
        calls.append((list(command), kwargs["timeout"]))
        if command[1] in killed:
            moved[0] += int(kwargs["timeout"] * 1_000_000_000)
            _timeout(command, kwargs["timeout"], f"{command[1]} read 10 filers\n", "SEC_TRANSPORT kind=timeout\n")
        return subprocess.CompletedProcess(command, 0, stdout="{}\n", stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    names = tmp_path / "us_batch.txt"
    names.write_text("".join(f"N{i:03d}\n" for i in range(100)), encoding="utf-8")
    argv = ["--market", "US", "--data-root", str(tmp_path / "data"), "--env-file", str(tmp_path / "x.env"),
            "--filings-bin", str(filings), "--symbols-file", str(names), "--fetch-only"]  # fmt: skip
    return module, calls, argv, tmp_path


def test_ownership_steps_end_before_the_callers_deadline(tmp_path, monkeypatch):
    """``--deadline-ns`` (the caller's kill less its margin): each fetch step's limit is the time left to it, so
    ownership.py ends its own children (no orphan) and returns before its caller kills it; sec-documents stops itself
    :data:`STEP_MARGIN_S` before it."""
    module, calls, argv, _tmp = _ownership(tmp_path, monkeypatch)
    deadline = time.time_ns() + 1200 * 1_000_000_000
    assert module.main([*argv, "--deadline-ns", str(deadline)]) == module.rd.EXIT_OK
    assert [c[1] for c, _ in calls] == ["sec-form4", "sec-10k", "sec-documents"]
    for _command, limit in calls:
        assert 1100 < limit <= 1200
    documents = calls[2][0]
    assert int(documents[documents.index("--deadline-ns") + 1]) == deadline - int(module.STEP_MARGIN_S * 1e9)
    # Without a caller's deadline nothing changes: the scheduled limits and the sec-documents budget.
    calls.clear()
    assert module.main(argv) == module.rd.EXIT_OK
    assert all(limit == module.TIMEOUTS["fetch"] for _command, limit in calls)
    assert module.TIMEOUTS["fetch"] - 360 < _deadline_left_s(calls[2][0]) <= module.TIMEOUTS["fetch"] - 300


def test_ownership_stops_at_the_callers_deadline_and_keeps_the_killed_steps_lines(tmp_path, monkeypatch):
    """sec-form4 (no deadline flag of its own) reaching the caller's deadline: ownership.py ends it, logs what it
    printed, starts no further step and returns partial (3 — the pre-fetch's accepted partial exit)."""
    module, calls, argv, tmp = _ownership(tmp_path, monkeypatch, killed=("sec-form4",))
    deadline = time.time_ns() + 600 * 1_000_000_000
    code = module.main([*argv, "--deadline-ns", str(deadline)])
    assert code == module.rd.EXIT_PARTIAL
    assert [c[1] for c, _ in calls] == ["sec-form4"]
    log = next((tmp / "data" / "state" / "logs" / "ownership").glob("US-*.log")).read_text(encoding="utf-8")
    assert "sec-form4 read 10 filers" in log and "SEC_TRANSPORT kind=timeout" in log
    assert "sec-10k: 마감" in log and "sec-documents: 마감" in log


def test_ownership_request_produce_steps_end_before_the_callers_deadline(tmp_path, monkeypatch):
    """A desk request (``analysis_requests.fetch_ownership``: ``--symbol``, fetch then four produce steps under a
    900 s kill): the produce steps are bounded by the deadline too — a produce step reaching it is ended by
    ownership.py itself, and none starts past it (10-24 one ``produce ownership`` took 127 s)."""
    module, calls, argv, tmp = _ownership(tmp_path, monkeypatch, killed=("ownership",))
    compute = tmp / "bin" / "stock-analysis.exe"
    compute.write_bytes(b"")
    request = [a for a in argv if a not in ("--fetch-only",)]
    request = [*request[: request.index("--symbols-file")], "--symbol", "AAPL", "--compute-bin", str(compute)]
    deadline = time.time_ns() + 840 * 1_000_000_000
    code = module.main([*request, "--deadline-ns", str(deadline)])
    assert code == module.rd.EXIT_SOURCE  # the produce step ended at the deadline
    assert [c[1] for c, _ in calls] == ["sec-form4", "sec-10k", "sec-documents", "ownership"]
    for _command, limit in calls:
        assert 740 < limit <= 840
    calls.clear()
    late = time.time_ns() + 10 * 1_000_000_000  # less than MIN_STEP_S left: nothing more starts
    assert module.main([*request, "--deadline-ns", str(late)]) == module.rd.EXIT_PARTIAL
    assert calls == []
    log = next((tmp / "data" / "state" / "logs" / "ownership").glob("US-*.log")).read_text(encoding="utf-8")
    assert "ownership: 마감까지" in log and "생산하지 않는다" in log


# ── the other drop-on-timeout sites ─────────────────────────────────────────────────────────────


def _filings_bins(tmp_path):
    bins = {name: tmp_path / f"{name}.exe" for name in ("surface", "filings", "compute")}
    for path in bins.values():
        path.write_text("", encoding="utf-8")
    return bins


def test_finnhub_step_keeps_a_killed_steps_lines_and_each_fetch_stops_before_its_limit(tmp_path, monkeypatch):
    module = _load("finnhub")
    lines: list[str] = []
    monkeypatch.setattr(module.subprocess, "run",
                        lambda command, **kw: _timeout(command, kw["timeout"], "pass read 40\n", "FINNHUB_429\n"))
    assert module.run_step(["finnhub.exe", "finnhub-pass"], "fetch", lines.append) == -1
    assert lines == ["pass read 40", "FINNHUB_429", f"fetch: 시간 초과({module.TIMEOUTS['fetch']}s)"]
    # A run that starts early: its 08:25 KST deadline lies past the fetch limit — each fetch gets the limit less margin.
    bins = _filings_bins(tmp_path)
    calls: list[list[str]] = []

    def step(command, kind, log):
        calls.append(list(command))
        return 0

    at = datetime(2026, 10, 14, 19, 0, tzinfo=UTC)  # 04:00 KST, 4 h 25 min before 08:25
    base = ["--env-file", str(tmp_path / "t.env"), "--data-root", str(tmp_path / "data"),
            "--filings-bin", str(bins["filings"]), "--compute-bin", str(bins["compute"])]  # fmt: skip
    assert module.main(base, clock=lambda: at, step=step) == 0
    started_ns = int(at.timestamp()) * 1_000_000_000
    cap = started_ns + int((module.TIMEOUTS["fetch"] - module.FETCH_MARGIN_S) * 1e9)
    # The surprise fetch runs first on its own budget (ce878b306, lead 2026-10-29 ①: 20 min), the pass gets the cap.
    earnings, pass_ = calls[:2]
    assert earnings[1] == "finnhub-earnings" and pass_[1] == "finnhub-pass"
    assert int(earnings[earnings.index("--deadline-ns") + 1]) == started_ns + module.EARNINGS_BUDGET_S * 1_000_000_000
    assert int(pass_[pass_.index("--deadline-ns") + 1]) == cap


def test_kr_company_news_fetch_stops_before_its_limit_and_keeps_a_killed_steps_lines(tmp_path, monkeypatch):
    module = _load("kr_company_news")
    lines: list[str] = []
    monkeypatch.setattr(module.subprocess, "run",
                        lambda command, **kw: _timeout(command, kw["timeout"], "news read 12\n", "NAVER_429\n"))
    assert module.run_step(["surface.exe", "kr-company-news"], "fetch", lines.append) == -1
    assert lines == ["news read 12", "NAVER_429", f"fetch: 시간 초과({module.TIMEOUTS['fetch']}s)"]
    surface, compute = tmp_path / "surface.exe", tmp_path / "compute.exe"
    surface.write_text("", encoding="utf-8")
    compute.write_text("", encoding="utf-8")
    calls: list[list[str]] = []

    def step(command, kind, log):
        calls.append(list(command))
        return 0

    at = datetime(2026, 10, 15, 7, 10, tzinfo=UTC)  # 16:10 KST: the next session (08:25) is 16 h away
    base = ["--producer-env-file", str(tmp_path / "p.env"), "--data-root", str(tmp_path / "data"),
            "--surface-bin", str(surface), "--compute-bin", str(compute)]  # fmt: skip
    assert module.main(base, clock=lambda: at, step=step) == 0
    news = next(c for c in calls if c[1] == "kr-company-news")
    started_ns = int(at.timestamp()) * 1_000_000_000
    assert int(news[news.index("--deadline-ns") + 1]) == started_ns + int(
        (module.TIMEOUTS["fetch"] - module.FETCH_MARGIN_S) * 1e9
    )


def test_analysis_requests_scorer_and_ownership_keep_a_killed_childs_lines(tmp_path, monkeypatch):
    module = _load("analysis_requests")
    binary = tmp_path / "stock-analysis.exe"
    binary.write_text("", encoding="utf-8")
    lines: list[str] = []
    seen: list[list[str]] = []

    def killed(command, **kw):
        seen.append(list(command))
        _timeout(command, kw["timeout"], "scores reading KR\n", "lake busy\n")

    monkeypatch.setattr(module.subprocess, "run", killed)
    word = module.score_instrument(binary, tmp_path / "data", "KR", "005930", lines.append)
    assert word == f"failed (timeout {module.SCORES_TIMEOUT_SECONDS}s)"
    assert lines == ["[analysis_requests] KR:005930 scorer: scores reading KR",
                     "[analysis_requests] KR:005930 scorer: lake busy"]  # fmt: skip
    lines.clear()
    module.fetch_ownership("US", "AAPL", "env/x.env", tmp_path / "data", lines.append)
    assert lines == [
        "[analysis_requests] US:AAPL ownership: scores reading KR",
        "[analysis_requests] US:AAPL ownership: lake busy",
        f"[analysis_requests] US:AAPL ownership not fetched — timeout ({module.OWNERSHIP_TIMEOUT_SECONDS}s)",
    ]
    # ownership.py stops itself before this job's limit.
    left = _deadline_left_s(seen[-1])
    margin = module.OWNERSHIP_MARGIN_S
    assert module.OWNERSHIP_TIMEOUT_SECONDS - margin - 30 < left <= module.OWNERSHIP_TIMEOUT_SECONDS - margin


def test_mover_capture_keeps_a_killed_captures_lines(tmp_path):
    module = _load("mover_capture")
    binary = tmp_path / "stock-analysis.exe"
    binary.write_text("", encoding="utf-8")

    def runner(command, **kw):
        _timeout(command, kw["timeout"], "capture KR 2026-10-23 read 300\n", "minute lake busy\n")

    at = datetime(2026, 10, 23, 9, 0, tzinfo=UTC)
    code = module.main(["--market", "KR", "--data-root", str(tmp_path / "data"), "--compute-bin", str(binary),
                        "--sessions", "1"], now=at, runner=runner)  # fmt: skip
    assert code == module.rd.EXIT_SOURCE
    log = next((tmp_path / "data" / "state" / "logs" / "mover_capture").glob("KR-*.log")).read_text(encoding="utf-8")
    assert "capture KR 2026-10-23 read 300" in log and "minute lake busy" in log
    assert f"시간 초과({module.TIMEOUT_SECONDS}s)" in log


def test_screen_inputs_keeps_a_killed_computes_lines(monkeypatch):
    module = _load("screen_inputs")
    lines: list[str] = []
    monkeypatch.setattr(module.subprocess, "run",
                        lambda command, **kw: _timeout(command, kw["timeout"], "fund 4000 rows\n", "flow lake busy\n"))
    code = module.run_compute(["stock-analysis.exe", "screen-inputs", "--market", "KR"], lines.append)
    assert code == module.rd.EXIT_SOURCE
    assert lines == ["fund 4000 rows", "flow lake busy", f"stock-analysis screen-inputs 시간 초과({module.TIMEOUT_SECONDS}s)"]


def test_no_data_job_drops_a_killed_childs_output():
    """The class lock: every handler of ``subprocess.TimeoutExpired`` in the data jobs reads what the child printed
    (``timed_out_lines(exc)`` in its body) — a bare ``except subprocess.TimeoutExpired:``, or one that binds the
    exception and logs only its type name (``analysis_requests.fetch_ownership`` before), drops it."""
    offenders = []
    checked = 0
    for path in sorted(_JOBS.glob("*.py")):
        lines = path.read_text(encoding="utf-8").splitlines()
        for number, line in enumerate(lines, start=1):
            stripped = line.strip()
            if not (stripped.startswith("except") and "TimeoutExpired" in stripped):
                continue
            checked += 1
            indent = len(line) - len(line.lstrip())
            body = []
            for following in lines[number:]:
                if following.strip() and len(following) - len(following.lstrip()) <= indent:
                    break
                body.append(following)
            if "timed_out_lines(" not in "\n".join(body):
                offenders.append(f"{path.name}:{number}: {stripped}")
    assert checked >= 10  # the seven sites, open_data, ownership, business_reports, statements
    assert offenders == []

