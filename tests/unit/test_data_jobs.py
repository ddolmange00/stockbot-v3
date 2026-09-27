"""Desk data jobs (``scripts/ops/data_jobs``) — the producers keep running after the Rust cutover.

The contract under test: a data job imports no retired legacy module and runs while
``STOCKBOT_TRADING_AUTHORITY=rust`` (the post-cutover fence), never holds a trading credential,
hands a collector only the names it needs, and repeats nothing it already produced.
"""
from __future__ import annotations

import copy
import importlib.util
import json
import os
import subprocess
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.shared.legacy_retirement import RETIRED_MODULES

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import _common  # noqa: E402

#: job -> the modules its run imports lazily (the surface export, the collector, the worker slots…)
_JOB_IMPORTS = {
    "surface_refresh": (
        "stockbot.surface.surface_export",
        "stockbot.analysis.refresh_desk_market_data",
        "stockbot.markets.kr.sources.kr_earnings_calendar",
    ),
    "company_analysis": ("stockbot.analysis.analyze_symbol_jobs", "stockbot.shared.watchlist"),
    "us_scan": ("stockbot.app.us_scan_runner",),
    "market_context": ("stockbot_io.jobs.ingest_market_context",),
    "owner_requests": (),
    "data_completeness": (),
}
#: job -> a loader it runs at call time (analyze_stock / the worker / run_data_completeness)
_JOB_LOADERS = {
    "company_analysis": "module.load_analyze_stock()",
    "us_scan": "_common.load_worker_slots()",
    "owner_requests": "_common.load_worker_slots()",
    "data_completeness": (
        "s = importlib.util.spec_from_file_location('rdc', _common.REPO / 'scripts' / "
        "'run_data_completeness.py'); m = importlib.util.module_from_spec(s); "
        "s.loader.exec_module(m)"
    ),
}


def _rust_env(tmp_path: Path) -> dict[str, str]:
    env = {key: os.environ[key] for key in ("SYSTEMROOT", "PATH", "TEMP", "TMP") if key in os.environ}
    env.update(
        PYTHONPATH=os.pathsep.join([str(_REPO / "python"), str(_REPO)]),
        PYTHONDONTWRITEBYTECODE="1",
        PYTHONUTF8="1",
        STOCKBOT_TRADING_AUTHORITY="rust",
        DATA_STATE_DIR=str(tmp_path / "data" / "state"),
    )
    return env


def _load(job: str):
    spec = importlib.util.spec_from_file_location(f"data_job_{job}", _JOBS / f"{job}.py")
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


@pytest.fixture
def in_process(monkeypatch, tmp_path):
    """In-process job runs share ``sys.modules`` with other tests: fence only the job's own imports."""
    monkeypatch.chdir(tmp_path)  # restored at teardown; the jobs chdir to --cwd
    monkeypatch.setattr(_common, "FENCE_BASELINE", frozenset(_common.retired_modules_loaded()))
    return tmp_path


def _env_file(path: Path, values: dict[str, str]) -> Path:
    path.write_text("".join(f"{key}={value}\n" for key, value in values.items()), encoding="utf-8")
    return path


# ------------------------------------------------------------------- the fence


@pytest.mark.parametrize("job", sorted(_JOB_IMPORTS))
def test_every_job_loads_under_rust_authority_without_a_retired_module(job, tmp_path):
    """Before this campaign ``surface_export`` imported the retired control-request module at
    module level, so the surface export, ``analyze_stock`` and the Toss consumer could not even be
    imported once the Rust marker existed. Every job and everything it loads must survive it."""
    code = "\n".join([
        "import importlib, importlib.util, sys",
        f"sys.path.insert(0, {str(_JOBS)!r})",
        "import _common",
        f"spec = importlib.util.spec_from_file_location('job', {str(_JOBS / (job + '.py'))!r})",
        "module = importlib.util.module_from_spec(spec); spec.loader.exec_module(module)",
        *(f"importlib.import_module({name!r})" for name in _JOB_IMPORTS[job]),
        _JOB_LOADERS.get(job, "pass"),
        "from stockbot.shared.legacy_retirement import RETIRED_MODULES, rust_selected",
        "assert rust_selected()",
        "loaded = sorted(m for m in RETIRED_MODULES if m in sys.modules)",
        "assert not loaded, loaded",
    ])
    result = subprocess.run(
        [sys.executable, "-c", code], cwd=tmp_path, env=_rust_env(tmp_path),
        capture_output=True, text=True, timeout=120,
    )
    assert result.returncode == 0, result.stderr[-2000:]


def test_surface_refresh_exports_under_rust_authority_and_leaves_the_briefs_alone(tmp_path):
    result = subprocess.run(
        [
            sys.executable, str(_JOBS / "surface_refresh.py"), "--cwd", str(tmp_path),
            "--env-file", str(tmp_path / "absent.env"), "--no-market-data", "--no-network",
        ],
        cwd=tmp_path, env=_rust_env(tmp_path), capture_output=True, text=True, timeout=300,
    )
    assert result.returncode == 0, result.stdout[-2000:] + result.stderr[-2000:]
    snapshot = json.loads(
        (tmp_path / "data" / "observe" / "surface_snapshot.json").read_text(encoding="utf-8")
    )
    runtime = snapshot["system"]["runtime"]
    # After cutover the legacy control ledger is not read and says why — never "0 pending".
    assert runtime["pending_control_requests"] == []
    assert "retired" in runtime["control_error"]
    # The session-report archive belongs to the brief producer; this job does not write it.
    assert not (tmp_path / "data" / "state" / "market_briefs").exists()
    log = next((tmp_path / "data" / "state" / "logs" / "surface_refresh").glob("*.log"))
    assert "done exit=0" in log.read_text(encoding="utf-8")


def test_a_retired_import_during_a_run_is_a_fenced_exit(in_process):
    victim = sorted(RETIRED_MODULES - set(sys.modules))
    if not victim:
        pytest.skip("every retired module is already loaded in this process")
    name = victim[0]

    def body(log):
        sys.modules[name] = type(sys)(name)  # what an import of it leaves behind
        return 0

    try:
        assert _common.run_job("probe", in_process / "state", body) == _common.EXIT_FENCED
    finally:
        sys.modules.pop(name, None)


def test_a_second_run_while_one_holds_the_lock_is_a_logged_skip(in_process):
    state = in_process / "state"
    calls = []
    with _common.single_run(state, "probe") as held:
        assert held
        code = _common.run_job("probe", state, lambda log: calls.append(1) or 0)
    assert code == _common.EXIT_OK and calls == []
    log = next((state / "logs" / "probe").glob("*.log")).read_text(encoding="utf-8")
    assert "skip — another run holds the lock" in log


# ------------------------------------------------------------ credentials


def test_producer_settings_hold_no_trading_name_and_keep_the_quote_firewall(tmp_path):
    env = _env_file(tmp_path / "trade.env", {
        "KIS_APP_KEY": "main-key", "KIS_APP_SECRET": "main-secret", "KIS_ACCOUNT_NO": "12345678",
        "KIS_BASE_URL": "https://openapi.koreainvestment.com:9443", "KIS_ENV": "prod",
        "TOSS_API_KEY": "t", "ENABLE_TRADING": "true", "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
        "KIS_QUOTE_APP_KEY": "q", "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
        "DART_API_KEY": "d", "DATA_STATE_DIR": str(tmp_path / "state"),
    })
    settings, missing = _common.producer_settings(env)
    assert missing is None
    assert sorted(settings.keys()) == [
        "DART_API_KEY", "DATA_STATE_DIR", "KIS_ENV", "KIS_QUOTE_APP_KEY",
        "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV",
    ]
    from stockbot.shared.kis.config import KisConfigError, from_trader_quote_settings

    assert from_trader_quote_settings(settings) is not None
    # An account name smuggled into the quote namespace is kept so the split's own check refuses.
    armed, _ = _common.producer_settings(
        _env_file(tmp_path / "armed.env", {"KIS_QUOTE_APP_KEY": "q", "KIS_QUOTE_ACCOUNT_NO": "1"})
    )
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(armed)


def test_the_log_never_carries_a_query_string_or_a_key_value(tmp_path):
    text = _common.redact(
        "GET https://opendart.fss.or.kr/api/list.json?crtfc_key=SECRET1&corp=1 failed; "
        "app_key=SECRET2 token: SECRET3"
    )
    assert "SECRET" not in text and "opendart.fss.or.kr/api/list.json" in text


# ------------------------------------------------------------ market context


def _collector(calls):
    def run(argv, *, environ):
        calls.append((list(argv), dict(environ)))
        return 0
    return run


@pytest.mark.parametrize(
    ("phase", "expected_argv", "expected_names"),
    [
        (
            "intraday",
            ["--provider", "kis", "--set", "intraday", "--derive", "kr_fear_greed"],
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
        ),
        ("krx", ["--provider", "krx", "--derive", "kr_fear_greed"], ["KRX_OPENAPI_KEY"]),
        ("ecos", ["--provider", "ecos", "--derive", "kr_fear_greed"], ["BOK_API_KEY"]),
        ("cnn", ["--provider", "cnn"], []),
    ],
)
def test_market_context_hands_the_collector_only_its_phase_names(
    in_process, phase, expected_argv, expected_names,
):
    module = _load("market_context")
    env = _env_file(in_process / "trade.env", {
        "KIS_APP_KEY": "main", "KIS_ACCOUNT_NO": "1", "KIS_QUOTE_APP_KEY": "q",
        "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
        "KRX_OPENAPI_KEY": "k", "BOK_API_KEY": "b",
    })
    calls: list = []
    state = in_process / "state"
    code = module.main(
        ["--phase", phase, "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(state), "--lake-root", str(in_process / "lake" / "features")],
        collector=_collector(calls),
    )
    assert code == 0
    [(argv, environ)] = calls
    assert argv[: len(expected_argv)] == expected_argv
    assert argv[-1] == "--commit"
    assert ("--token-cache-dir" in argv) == (phase == "intraday")
    assert sorted(environ) == expected_names


@pytest.mark.parametrize(
    ("kst", "phase"),
    [
        ("2026-09-28T08:29:00", None),
        ("2026-09-28T08:30:00", "preopen"),
        ("2026-09-28T09:00:30", None),       # the expected-open window ends; continuous not yet
        ("2026-09-28T09:01:00", "intraday"),
        ("2026-09-28T15:40:00", "intraday"),
        ("2026-09-28T15:41:00", None),
        ("2026-09-26T10:00:00", None),       # Saturday
    ],
)
def test_the_session_phase_follows_the_dat22_windows(kst, phase):
    module = _load("market_context")
    moment = datetime.fromisoformat(kst).replace(tzinfo=module.KST)
    assert module.session_phase(moment) == phase


def test_a_five_minute_kr_phase_skips_while_another_kr_phase_commits(in_process):
    module = _load("market_context")
    state = in_process / "state"
    calls: list = []
    with _common.single_run(state, "market_context-KR"):
        code = module.main(
            ["--phase", "cnn", "--cwd", str(in_process), "--state-dir", str(state)],
            collector=_collector(calls),
        )
        assert code == 0 and len(calls) == 1     # US partition: its own lock
        code = module.main(
            ["--phase", "preopen", "--cwd", str(in_process), "--state-dir", str(state),
             "--env-file", str(_env_file(in_process / "e.env", {"KIS_QUOTE_APP_KEY": "q"}))],
            collector=_collector(calls),
        )
    assert code == 0 and len(calls) == 1         # the KR run skipped, it did not race


# ------------------------------------------------------------ company analysis


def _analysis(observe: Path, market: str, symbol: str, cutoff: datetime) -> None:
    path = observe / "company_analysis" / f"{market}_{symbol}.json"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"pit_cutoff": cutoff.isoformat()}), encoding="utf-8")


def test_company_analysis_refreshes_only_stale_names_once_per_day(in_process):
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore
    from stockbot.shared.paths import watchlist_path
    from stockbot.shared.watchlist import WatchlistCurationStore, add_registration

    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    records: dict = {}
    for symbol in ("005930", "000660", "035420"):
        records = add_registration(records, symbol, "manual", "test", on_date="2026-09-25")
    WatchlistCurationStore(watchlist_path(state)).save(records)
    now = datetime(2026, 9, 28, 0, 30, tzinfo=UTC)
    _analysis(observe, "KR", "005930", now - timedelta(hours=1))    # fresh
    _analysis(observe, "KR", "000660", now - timedelta(hours=30))   # stale
    #                        035420 has none
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
        "DASHBOARD_STATE_DIR": str(state), "KIS_APP_KEY": "main",
    })
    store = AnalyzeSymbolJobStore(state)
    ran: list[str] = []

    def fail(request_id: str) -> None:        # the producer's own failure path: FAILED + reason
        ran.append(request_id)
        store.start(request_id, started_at=now.isoformat())
        store.fail(request_id, completed_at=now.isoformat(), detail="ANALYSIS_FAILED: test")
        raise RuntimeError("provider down")

    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--limit", "5"]
    assert module.main(argv, now=now, runner=fail) == _common.EXIT_PROVIDER
    assert ran == ["data-analyze-kr-000660-20260928", "data-analyze-kr-035420-20260928"]
    job = store.load("data-analyze-kr-035420-20260928")
    assert job is not None and job.actor == "data_jobs" and job.market == "KR"
    # Same trading day again: today's failed requests are terminal — no retry storm, no id clash.
    ran.clear()
    assert module.main(argv, now=now + timedelta(minutes=30), runner=fail) == _common.EXIT_OK
    assert ran == []


def test_company_analysis_respects_the_batch_limit(in_process):
    from stockbot.shared.paths import watchlist_path
    from stockbot.shared.watchlist import WatchlistCurationStore, add_registration

    module = _load("company_analysis")
    state = in_process / "state"
    records: dict = {}
    for symbol in ("AAPL", "MSFT", "NVDA"):
        records = add_registration(records, symbol, "manual", "test", on_date="2026-09-25")
    WatchlistCurationStore(watchlist_path(state)).save(records)
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(in_process / "observe"),
        "US_DATA_STATE_DIR": str(state), "US_DATA_OBSERVE_DIR": str(in_process / "us_observe"),
    })
    ran: list[str] = []
    code = module.main(
        ["--market", "US", "--cwd", str(in_process), "--env-file", str(env), "--limit", "2"],
        now=datetime(2026, 9, 28, 14, 0, tzinfo=UTC), runner=ran.append,
    )
    assert code == 0 and len(ran) == 2


def test_company_analysis_sec_refill_reruns_only_non_sec_financials(in_process):
    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    now = datetime(2026, 9, 28, 14, 0, tzinfo=UTC)

    def stored(symbol: str, source: str | None, age_h: int) -> None:
        path = observe / "company_analysis" / f"US_{symbol}.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        sections = [{"section": "fundamentals", "source": source}] if source else []
        path.write_text(json.dumps({
            "pit_cutoff": (now - timedelta(hours=age_h)).isoformat(),
            "evidence": {"sections": sections},
        }), encoding="utf-8")

    stored("AAPL", "sec_edgar_companyfacts", 90)
    stored("GRAL", "finnhub_basic_financials", 50)
    stored("BRUN", "fundamentals_provider", 20)  # fresh, still not SEC
    stored("GEMI", "finnhub_basic_financials", 70)
    stored("RY", "finnhub_basic_financials", 1)  # produced after the fix: a real gap, not a re-run
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
        "US_DATA_STATE_DIR": str(state), "US_DATA_OBSERVE_DIR": str(in_process / "us_observe"),
    })
    ran: list[str] = []
    argv = ["--market", "US", "--cwd", str(in_process), "--env-file", str(env), "--limit", "5"]
    assert module.main(argv, now=now, runner=ran.append) == 0
    assert ran == []  # without the flag nothing stored is re-run
    assert module.main([*argv, "--sec-refill-before", "2026-09-28"], now=now, runner=ran.append) == 0
    assert ran == [
        "data-analyze-us-GEMI-20260928",
        "data-analyze-us-GRAL-20260928",
        "data-analyze-us-BRUN-20260928",
    ]


def test_company_analysis_technicals_refill_fills_stored_analyses_without_any_run(in_process):
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_analyze_stock_script import _long_series
    from tests.unit.test_refill_company_technicals import _produce

    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    series = _long_series()
    ChartSeriesStore(observe).save(series)
    stored = _produce(observe, series, with_chart=False)
    assert stored.technicals is None
    # No KIS/DART credential in the file: the refill mode needs none.
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
    })

    def never(request_id: str) -> None:
        raise AssertionError(f"refill mode ran an analysis: {request_id}")

    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--technicals-refill"]
    assert module.main([*argv, "--dry-run"], runner=never) == 0
    assert CompanyAnalysisStore(observe).load("KR", "005930").technicals is None
    assert module.main(argv, runner=never) == 0
    refilled = CompanyAnalysisStore(observe).load("KR", "005930")
    assert refilled.technicals is not None and refilled.technicals.rsi14 is not None
    assert refilled.technicals.bar_revision == series.bar_set_id
    log = next((state / "logs" / "company_analysis").glob("*.log")).read_text(encoding="utf-8")
    assert "KR technicals_refill (dry run) examined=1 already_present=0 refilled=1" in log
    assert "KR technicals_refill examined=1 already_present=0 refilled=1 skipped=0" in log


# ------------------------------------------------------------ US scan


def _us_candidate(path: Path, *, mode: str, trading_date: str) -> None:
    from tests.conftest import VALID_CANDIDATE_DOC

    doc = copy.deepcopy(VALID_CANDIDATE_DOC)
    doc.update(
        scan_mode=mode, trading_date=trading_date, observed_trading_date=trading_date,
        created_at_utc=f"{trading_date}T15:05:00+00:00",
        expires_at="2999-01-01T00:00:00+00:00",
    )
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(doc), encoding="utf-8")


def test_us_scan_runs_a_due_slot_once_and_marks_it(in_process):
    module = _load("us_scan")
    observe, state = in_process / "us_observe", in_process / "us_state"
    env = _env_file(in_process / "trade.env", {
        "US_DATA_OBSERVE_DIR": str(observe), "US_DATA_STATE_DIR": str(state),
        "DATA_STATE_DIR": str(in_process / "state"), "US_SCAN_INTRADAY_SLOTS": "10:00,11:30,14:00",
    })
    now = datetime(2026, 9, 29, 15, 10, tzinfo=UTC)   # Tue 11:10 ET: slot 10:00 is due
    artifact = observe / "candidates" / "US_INTRADAY_2026-09-29.json"
    scans: list = []

    def scan(settings, *, slot):
        scans.append(slot)
        assert "KIS_APP_KEY" not in settings
        _us_candidate(artifact, mode="INTRADAY", trading_date="2026-09-29")
        return 0

    argv = ["--cwd", str(in_process), "--env-file", str(env)]
    assert module.main(argv, scan=scan, now=now) == 0
    assert scans == ["1000"]
    assert (state / "scan_markers" / "us_scan.INTRADAY.2026-09-29.1000.done").is_file()
    assert module.main(argv, scan=scan, now=now + timedelta(minutes=15)) == 0
    assert scans == ["1000"]                        # produced: not repeated
    assert module.main(argv, scan=scan, now=datetime(2026, 9, 27, 15, 10, tzinfo=UTC)) == 0
    assert scans == ["1000"]                        # Sunday: nothing due
