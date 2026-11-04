"""Desk data jobs (``scripts/ops/data_jobs``) — the producers keep running after the Rust cutover.

The contract under test: a data job imports no retired legacy module and runs while
``STOCKBOT_TRADING_AUTHORITY=rust`` (the post-cutover fence), never holds a trading credential,
hands a collector only the names it needs, and repeats nothing it already produced.
"""
from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
from datetime import UTC, date, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.shared.legacy_retirement import RETIRED_MODULES

_REPO = Path(__file__).resolve().parents[2]
_JOBS = _REPO / "scripts" / "ops" / "data_jobs"
sys.path.insert(0, str(_JOBS))

import _common  # noqa: E402

#: job -> the modules its run imports lazily (the surface export, the collector, the worker slots…)
_JOB_IMPORTS = {
    "desk_sections": (
        "stockbot.surface.desk_sections.build",
        "stockbot.analysis.refresh_desk_market_data",
    ),
    "desk_sections_seed": ("stockbot.surface.desk_sections.seed",),
    "probe_price_limits": ("stockbot.markets.kr.sources.kis_quote_feed", "stockbot.shared.paths"),
    "surface_refresh": (),
    "company_analysis": (
        "stockbot.analysis.analyze_symbol_jobs",
        "stockbot.shared.watchlist",
        "stockbot.analysis.holding_events",
    ),
    "us_market_daily": ("stockbot.markets.us.sources.us_market_daily",),
    "market_context": ("stockbot_io.jobs.ingest_market_context",),
    "kr_events": ("stockbot_io.jobs.ingest_kr_events",),
    "corporate_actions": (
        "stockbot_io.jobs.commit_corporate_actions",
        "stockbot_io.jobs.backfill_corporate_actions",
    ),
    "symbol_features": ("stockbot_io.jobs.ingest_symbol_features",),
    "runner_inputs": (
        "stockbot_io.jobs.collect_fomc_schedule",
        "stockbot.market_data.macro_release_store",
        "stockbot_io.jobs.ingest_macro_schedule",
        "stockbot_io.jobs.poll_adverse_disclosures",
    ),
    "open_data": (
        "stockbot_io.jobs.ingest_open_data",
        "stockbot.markets.us.sources.alpha_vantage",
        "stockbot.analysis.holding_events",
    ),
    "owner_requests": (),
    "krx_cap_backfill": ("stockbot_io.providers.kr.krx_daily", "stockbot_io.normalize.sessions"),
    "options_chain": (
        "stockbot_io.providers.kr.krx_daily",
        "stockbot_io.normalize.sessions",
        "stockbot_io.jobs._open_commit",
        "stockbot_io.manifest",
    ),
    "kr_index_membership": ("stockbot_io.jobs.collect_kr_index_membership",),
    "data_completeness": (),
    "index_cache_revise": (
        "stockbot.markets.kr.market_context.krx_index_history",
        "stockbot.markets.kr.sources.desk_collectors",
    ),
    "analysis_requests": ("stockbot.shared.paths",),
    "outlook_summaries": ("stockbot.analysis.outlook_summary", "stockbot.analysis.llm_runtime"),
    "sector_flow": (
        "scripts.run_eod_sector_flow",
        "stockbot.markets.kr.sources.kis_quote_feed",
        "stockbot.markets.kr.sources.kis_sector_master",
        "stockbot.markets.kr.sources.investor_flows_dataset",
    ),
}
#: job -> a loader it runs at call time (the worker / run_data_completeness)
_JOB_LOADERS = {
    "owner_requests": "_common.load_worker_slots()",
    # the batch job's step helpers (the assemblers and the scorer are their own processes)
    "analysis_requests": "import company_analysis",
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
    module level, so the surface export, the analysis script and the Toss consumer could not even be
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


def test_surface_refresh_is_retired_and_writes_nothing(tmp_path):
    result = subprocess.run(
        [
            sys.executable, str(_JOBS / "surface_refresh.py"), "--cwd", str(tmp_path),
            "--env-file", str(tmp_path / "absent.env"), "--no-market-data", "--no-network",
        ],
        cwd=tmp_path, env=_rust_env(tmp_path), capture_output=True, text=True, timeout=120,
    )
    assert result.returncode == _common.EXIT_USAGE
    assert "desk_sections.py" in result.stdout
    assert not (tmp_path / "data" / "observe").exists()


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


def test_the_sector_flow_job_hands_the_refresh_only_the_producer_view(in_process):
    env = _env_file(in_process / "trade.env", {
        "KIS_APP_KEY": "main-key", "KIS_ACCOUNT_NO": "12345678", "TOSS_API_KEY": "t",
        "ENABLE_TRADING": "true", "KIS_QUOTE_APP_KEY": "q", "KIS_QUOTE_APP_SECRET": "qs",
    })
    seen: list = []

    def refresh(settings, **kwargs):
        seen.append((sorted(settings.keys()), kwargs["data_date"], kwargs["canonical_lake"]))
        kwargs["emit"]("covered 0")
        return 2

    job = _load("sector_flow")
    argv = ["--cwd", str(in_process), "--env-file", str(env), "--date", "2026-10-07"]
    assert job.main(argv, refresh=refresh) == 2  # an unloaded session keeps last-good, retried next run
    assert seen == [(["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET"], "2026-10-07", "data/lake/canonical")]
    log = next((in_process / "data" / "state" / "logs" / "sector_flow").glob("*.log"))
    assert "[sector_flow] covered 0" in log.read_text(encoding="utf-8")

    seen.clear()
    missing = ["--cwd", str(in_process), "--env-file", str(in_process / "absent.env")]
    assert job.main(missing, refresh=refresh) == _common.EXIT_USAGE and seen == []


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
        (
            "kis_obs_kr",
            ["--provider", "kis_obs", "--set", "program_daily", "--set", "market_funds"],
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
        ),
        (
            "kis_obs_us",
            ["--provider", "kis_obs", "--set", "overseas_index"],
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
        ),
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
    assert ("--token-cache-dir" in argv) == (phase in ("intraday", "kis_obs_kr", "kis_obs_us"))
    assert sorted(environ) == expected_names


def test_kr_breadth_follows_the_krx_collector_and_runs_alone_keyless(in_process):
    """The KR market breadth (lake D1 → features MKT:KR, CLEAN-5) runs after the krx collector under
    the same KR lock whatever the collector returned; ``kr_breadth`` runs it alone with no credential."""
    module = _load("market_context")
    state = in_process / "state"
    env = _env_file(in_process / "trade.env", {"KRX_OPENAPI_KEY": "k"})
    order: list[str] = []

    def collector(argv, *, environ):
        order.append("collector")
        return 2

    def breadth(args, log, now):
        order.append(f"breadth:{args.bars_root}:{args.analysis_root}:{args.lake_root}")
        return 0

    code = module.main(
        ["--phase", "krx", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(state)],
        collector=collector, breadth=breadth,
    )
    assert code == 2  # the worse of the two
    assert order == [
        "collector", "breadth:data/lake/canonical:data/lake/analysis:data/lake/features"
    ]
    order.clear()
    code = module.main(
        ["--phase", "kr_breadth", "--cwd", str(in_process), "--state-dir", str(state),
         "--env-file", str(in_process / "absent.env")],
        collector=collector, breadth=breadth,
    )
    assert code == 0 and order == [
        "breadth:data/lake/canonical:data/lake/analysis:data/lake/features"
    ]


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
    env = str(_env_file(in_process / "e.env", {"KIS_QUOTE_APP_KEY": "q"}))
    with _common.single_run(state, "market_context-KR"):
        code = module.main(
            ["--phase", "kis_obs_us", "--cwd", str(in_process), "--state-dir", str(state),
             "--env-file", env],
            collector=_collector(calls),
        )
        assert code == 0 and len(calls) == 1     # US partition: its own lock
        code = module.main(
            ["--phase", "preopen", "--cwd", str(in_process), "--state-dir", str(state),
             "--env-file", str(_env_file(in_process / "e.env", {"KIS_QUOTE_APP_KEY": "q"}))],
            collector=_collector(calls),
        )
    assert code == 0 and len(calls) == 1         # the KR run skipped, it did not race


# ------------------------------------------------------------ KR events (DAT-24)


@pytest.mark.parametrize(
    ("phase", "expected_names", "token_cache"),
    [
        ("dart_ds005", ["DART_API_KEY"], False),
        (
            "kis_ksd",
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
            True,
        ),
        (
            "kis_vi",
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
            True,
        ),
        (
            "kis_us_rights",
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
            True,
        ),
    ],
)
def test_kr_events_hands_the_collector_only_its_phase_names(
    in_process, phase, expected_names, token_cache,
):
    module = _load("kr_events")
    env = _env_file(in_process / "trade.env", {
        "KIS_APP_KEY": "main", "KIS_ACCOUNT_NO": "1", "KIS_QUOTE_APP_KEY": "q",
        "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
        "DART_API_KEY": "d", "KRX_OPENAPI_KEY": "k", "POLYGON_API_KEY": "p",
    })  # fmt: skip
    calls: list = []
    code = module.main(
        ["--phase", phase, "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state")],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, environ)] = calls
    assert argv[:2] == ["--provider", phase] and argv[-1] == "--commit"
    assert argv[argv.index("--symbol-master") + 1] == "data/lake/canonical"
    assert ("--token-cache-dir" in argv) == token_cache
    assert ("--split-filings" in argv) == (phase == "dart_ds005")
    assert ("--dividend-filings" in argv) == (phase == "dart_ds005")  # DAT-13 배당결정 원문
    # 예탁원: 확정발행가·변경상장일은 기준일 뒤에 채워진다 — 뒤 창이 그 행을 다시 받을 만큼 길어야 한다(DAT-13c).
    assert (argv[argv.index("--back-days") + 1] if "--back-days" in argv else None) == (
        "90" if phase == "kis_ksd" else None
    )
    # 예탁원: 예산이 끊긴 자리를 다음 실행이 이어 받는 커서 — 상태 폴더 아래(리드 2026-10-08).
    assert (argv[argv.index("--cursor") + 1] if "--cursor" in argv else None) == (
        str(in_process / "state" / "kis_ksd" / "cursor.json") if phase == "kis_ksd" else None
    )
    assert sorted(environ) == expected_names


def test_kr_events_forwards_the_vi_recollection_window(in_process, capsys):
    """kis_vi 재수집(2026-10-04): 날짜 창 · 원장 · 호출 상한을 수집기에 그대로 넘긴다 — 다른 phase 는 거부."""
    module = _load("kr_events")
    env = _env_file(in_process / "trade.env", {
        "KIS_QUOTE_APP_KEY": "q", "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
    })  # fmt: skip
    common = ["--cwd", str(in_process), "--env-file", str(env), "--state-dir", str(in_process / "state")]
    calls: list = []
    code = module.main(
        ["--phase", "kis_vi", *common, "--vi-from", "2026-09-14", "--vi-to", "2026-10-02",
         "--vi-ledger", "data/state/kis_vi_backfill/kis_vi.json", "--max-calls", "400", "--dry-run"],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, _environ)] = calls
    assert argv[argv.index("--from") + 1] == "2026-09-14" and argv[argv.index("--to") + 1] == "2026-10-02"
    assert argv[argv.index("--ledger") + 1] == "data/state/kis_vi_backfill/kis_vi.json"
    assert argv[argv.index("--max-calls") + 1] == "400" and argv[-1] == "--dry-run"
    code = module.main(["--phase", "kis_ksd", *common, "--vi-from", "2026-09-14"], collector=_collector(calls))
    assert code != 0 and len(calls) == 1 and "kis_vi only" in capsys.readouterr().err


def test_corporate_actions_commit_needs_no_credential_and_takes_its_own_lock(in_process):
    """DAT-13: the ledger commit reads only the lake — no env file, no names, its own per-market lock."""
    module = _load("corporate_actions")
    calls: list = []

    def run(argv):
        calls.append(list(argv))
        return 0

    state = in_process / "state"
    code = module.main(
        ["--phase", "commit", "--market", "US", "--cwd", str(in_process),
         "--env-file", str(in_process / "missing.env"), "--state-dir", str(state)],
        collector=run,
    )  # fmt: skip
    assert code == 0
    assert calls == [["--market", "US", "--lake-root", "data/lake/canonical", "--commit"]]
    assert (state / "data_jobs" / "corporate_actions-US.lock").exists()
    assert module.main(["--phase", "commit", "--cwd", str(in_process)], collector=run) == 1


@pytest.mark.parametrize(
    ("source", "names", "lock"),
    [
        ("dart_ds005", ["DART_API_KEY"], "kr_events-KR"),
        (
            "kis_ksd",
            ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL", "KIS_QUOTE_ENV"],
            "kr_events-KR",
        ),
        ("tiingo_actions", ["TIINGO_API_KEY"], "kr_events-US"),
    ],
)
def test_corporate_actions_backfill_hands_only_its_source_names(in_process, source, names, lock):
    module = _load("corporate_actions")
    env = _env_file(in_process / "trade.env", {
        "KIS_APP_KEY": "main", "KIS_ACCOUNT_NO": "1", "KIS_QUOTE_APP_KEY": "q",
        "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
        "DART_API_KEY": "d", "POLYGON_API_KEY": "p", "TIINGO_API_KEY": "t",
    })  # fmt: skip
    calls: list = []
    state = in_process / "state"
    code = module.main(
        ["--phase", "backfill", "--source", source, "--from", "2023-08-01", "--cwd", str(in_process),
         "--env-file", str(env), "--state-dir", str(state)],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, environ)] = calls
    assert argv[:2] == ["--source", source] and argv[-1] == "--commit"
    assert argv[argv.index("--ledger") + 1] == str(state / "ca_backfill" / f"{source}.json")
    assert argv[argv.index("--from") + 1] == "2023-08-01"
    assert ("--token-cache-dir" in argv) == (source == "kis_ksd")
    assert sorted(environ) == names
    # The backfill writes the events partitions the kr_events collectors write: their lock.
    assert (state / "data_jobs" / f"{lock}.lock").exists()


def test_corporate_actions_backfill_ledger_tag_starts_a_fresh_ledger(in_process):
    # DAT-13d: 예탁원 행 판정 규칙이 바뀌어 같은 기간을 다시 받는다 — 기존 원장(전부 DONE)은 그대로 두고 새 원장으로.
    module = _load("corporate_actions")
    env = _env_file(in_process / "trade.env", {
        "KIS_QUOTE_APP_KEY": "q", "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443",
    })  # fmt: skip
    calls: list = []
    state = in_process / "state"
    assert module.main(
        ["--phase", "backfill", "--source", "kis_ksd", "--from", "2010-01-04", "--cwd", str(in_process),
         "--env-file", str(env), "--state-dir", str(state), "--ledger-tag", "resolve-at-event"],
        collector=_collector(calls),
    ) == 0  # fmt: skip
    [(argv, _environ)] = calls
    assert argv[argv.index("--ledger") + 1] == str(state / "ca_backfill" / "kis_ksd.resolve-at-event.json")


@pytest.mark.parametrize(
    ("phase", "sets", "universe"),
    [("kr_est", ["kr_est"], True), ("kr_flow", ["kr_pgm_stk", "kr_trdvol"], True),
     ("kr_short", ["kr_loan", "kr_ssts"], True), ("us_rank", ["us_rank", "us_ind"], False)],
)
def test_symbol_features_hands_the_collector_only_the_quote_names(in_process, phase, sets, universe):
    module = _load("symbol_features")
    env = _env_file(in_process / "trade.env", {
        "KIS_APP_KEY": "main", "KIS_ACCOUNT_NO": "1", "KIS_QUOTE_APP_KEY": "q",
        "KIS_QUOTE_APP_SECRET": "qs", "KIS_QUOTE_ENV": "prod",
        "KIS_QUOTE_BASE_URL": "https://openapi.koreainvestment.com:9443", "DART_API_KEY": "d",
    })  # fmt: skip
    calls: list = []
    code = module.main(
        ["--phase", phase, "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state")],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, environ)] = calls
    assert [argv[i + 1] for i, a in enumerate(argv) if a == "--set"] == sets
    assert argv[argv.index("--symbol-master") + 1] == "data/lake/canonical"
    assert argv[argv.index("--lake-root") + 1] == "data/lake/features"
    assert ("--universe" in argv) == universe and argv[-1] == "--commit"
    assert "--history-sessions" not in argv  # the daily slot keeps the collector default
    assert sorted(environ) == ["KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_BASE_URL",
                               "KIS_QUOTE_ENV"]  # fmt: skip


def test_symbol_features_backfill_passes_the_history_window():
    module = _load("symbol_features")
    argv = module.collector_argv(
        "kr_short", lake_root="L", symbol_master="M", universe="U", state_dir="S", dry_run=False,
        history_sessions=25,
    )  # fmt: skip
    assert argv[argv.index("--history-sessions") + 1] == "25" and argv[-1] == "--commit"


def test_symbol_features_symbols_replace_the_universe_for_a_sample_run(in_process):
    module = _load("symbol_features")
    env = _env_file(in_process / "trade.env", {"KIS_QUOTE_APP_KEY": "q", "KIS_QUOTE_APP_SECRET": "qs"})
    calls: list = []
    assert module.main(
        ["--phase", "kr_status", "--symbols", "088260,950130", "--dry-run", "--cwd", str(in_process),
         "--env-file", str(env), "--state-dir", str(in_process / "state")],
        collector=_collector(calls),
    ) == 0  # fmt: skip
    [(argv, _environ)] = calls
    assert argv[argv.index("--symbols") + 1] == "088260,950130"
    assert "--universe" not in argv and argv[-1] == "--dry-run"
    with pytest.raises(ValueError, match="hot-demand"):
        module.collector_argv(
            "kr_status_hot", lake_root="L", symbol_master="M", universe="U", state_dir="S",
            dry_run=True, hot_demand="H", symbols="088260",
        )  # fmt: skip


def test_symbol_features_daily_kr_status_reads_the_status_dictionary_too():
    """Readiness follow-up ② (lead 2026-10-11): the daily kr_status phase hands the collector the symbol
    dictionary beside the universe; the other per-symbol phases do not."""
    module = _load("symbol_features")
    kwargs = {"lake_root": "L", "symbol_master": "M", "universe": "U", "state_dir": "S", "dry_run": False}
    argv = module.collector_argv("kr_status", **kwargs)
    assert argv[argv.index("--universe") + 1] == "U"
    assert argv[argv.index("--status-dictionary") + 1].replace("\\", "/") == "S/symbol_dictionary.json"
    assert "--status-dictionary" not in module.collector_argv("kr_est", **kwargs)


@pytest.mark.parametrize(
    ("phase", "env_values", "expected_names", "expected_flags"),
    [
        ("us_trackers", None, [], []),
        ("kr_kofia", {"CUSTOMS_API_KEY": "portal", "KIS_APP_KEY": "main", "TOSS_KEY": "t"},
         ["CUSTOMS_API_KEY"], ["--api-key-env", "CUSTOMS_API_KEY"]),
        ("kr_ksd_slb", {"DATA_GO_KR_API_KEY": "portal", "CUSTOMS_API_KEY": "old", "KRX_OPENAPI_KEY": "k"},
         ["CUSTOMS_API_KEY", "DATA_GO_KR_API_KEY", "KRX_OPENAPI_KEY"],
         ["--api-key-env", "DATA_GO_KR_API_KEY", "--krx-isin"]),
        ("us_fsds", {"SEC_USER_AGENT": "ops x@example.invalid", "KIS_ACCOUNT_NO": "1"},
         ["SEC_USER_AGENT"], ["--period", "2026q2"]),
    ],
)
def test_open_data_hands_each_source_only_its_names(in_process, phase, env_values, expected_names, expected_flags):
    module = _load("open_data")
    argv = ["--phase", phase, "--cwd", str(in_process), "--state-dir", str(in_process / "state")]
    if env_values is not None:
        argv += ["--env-file", str(_env_file(in_process / "trade.env", env_values))]
    if phase == "us_fsds":
        argv += ["--period", "2026q2"]
    calls: list = []
    assert module.main(argv, collector=_collector(calls), process_env={}) == 0
    [(collector_argv, environ)] = calls
    assert collector_argv[:2] == ["--source", module.PHASES[phase][0][0]]
    assert collector_argv[collector_argv.index("--canonical-root") + 1] == "data/lake/canonical"
    assert collector_argv[collector_argv.index("--features-root") + 1] == "data/lake/features"
    assert collector_argv[-1] == "--commit"
    for flag in expected_flags:
        assert flag in collector_argv
    assert sorted(environ) == expected_names


def _binary(calls, code=0, output='{"producer": "sec-nport", "exit": 0}'):
    def run(argv, env, timeout_s):
        calls.append((list(argv), dict(env)))
        return code, output
    return run


def test_open_data_sec_phase_leaves_the_quarter_to_the_collector(in_process):
    """DAT-24d: the wrapper used to pass "the quarter before today" (2026q3 on 2026-10-03 = HTTP 404,
    not yet published). Without ``--period`` it now passes none; the collector reads the SEC list."""
    module = _load("open_data")
    calls: list = []
    base = ["--phase", "us_fsds", "--cwd", str(in_process), "--state-dir", str(in_process / "state")]
    process = {"SEC_USER_AGENT": "ops x@example.invalid"}
    assert module.main(base, collector=_collector(calls), process_env=process) == 0
    assert "--period" not in calls[0][0] and "--backfill-quarters" not in calls[0][0]
    calls.clear()
    assert module.main([*base, "--backfill-quarters", "12", "--max-quarters", "3"],
                       collector=_collector(calls), process_env=process) == 0  # fmt: skip
    argv = calls[0][0]
    assert argv[argv.index("--backfill-quarters") + 1] == "12"
    assert argv[argv.index("--max-quarters") + 1] == "3" and "--period" not in argv


def test_open_data_nport_runs_the_rust_producer(in_process):
    """us_nport = ``stock-filings sec-nport`` (lead 6e 2026-10-15): the quarter flags as given, the
    User-Agent in the child's environment (never its command line), the child's lines in the job log, its exit
    code the phase's; no executable = nothing read (2)."""
    module = _load("open_data")
    calls: list = []
    agent = "ops-contact x@example.invalid"
    base = ["--phase", "us_nport", "--cwd", str(in_process), "--state-dir", str(in_process / "state"),
            "--env-file", str(in_process / "missing.env")]  # fmt: skip
    process = {"SEC_USER_AGENT": agent, "PATH": "p"}
    assert module.main(base, binary=_binary(calls), process_env=process) == 0
    # The year partitions' move first (a no-op once recorded), then the producer (P0-7, 11-03).
    [(migrate, _), (argv, env)] = calls
    assert migrate[1:] == ["nport-quarters", "migrate", "--data-root", "data"]
    assert argv[1:4] == ["sec-nport", "--data-root", "data"]
    assert "--period" not in argv and "--dry-run" not in argv
    assert env["SEC_USER_AGENT"] == agent and env["PATH"] == "p"
    assert agent not in " ".join(argv)
    calls.clear()
    args = [*base, "--period", "2026q3", "--max-quarters", "2", "--dry-run", "--data-root", "D"]
    codes = iter([0, 3])

    def producer_fails(argv, env, timeout_s):
        calls.append((list(argv), dict(env)))
        return next(codes), '{"producer": "sec-nport", "exit": 0}'

    assert module.main(args, binary=producer_fails, process_env=process) == 3
    assert calls[0][0][1:] == ["nport-quarters", "migrate", "--data-root", "D", "--dry-run"]
    argv = calls[1][0]
    assert argv[argv.index("--period") + 1] == "2026q3" and argv[argv.index("--data-root") + 1] == "D"
    assert argv[argv.index("--max-quarters") + 1] == "2" and argv[-1] == "--dry-run"
    [log] = (in_process / "state" / "logs" / "open_data").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert '{"producer": "sec-nport", "exit": 0}' in text and "sec-nport exit=3" in text
    # A move not proven (2) stops the phase with its code: the producer is not run, never `retire`.
    calls.clear()
    assert module.main(base, binary=_binary(calls, code=2), process_env=process) == 2
    [(only, _)] = calls
    assert only[1:3] == ["nport-quarters", "migrate"]
    assert "NPORT_QUARTER_MIGRATION_FAILED: exit=2" in log.read_text(encoding="utf-8")
    assert agent not in text
    missing = [*base, "--filings-bin", str(in_process / "no.exe")]
    assert module.main(missing, process_env=process) == 2
    assert "executable not found" in log.read_text(encoding="utf-8")


def test_open_data_shint_runs_the_rust_producer(in_process):
    """us_shint = ``stock-filings finra-shint`` (company_analysis US port, 8f 2026-10-15): no names, the data root
    and the dry run as given, the child's lines in the job log, its exit code the phase's."""
    module = _load("open_data")
    calls: list = []
    base = ["--phase", "us_shint", "--cwd", str(in_process), "--state-dir", str(in_process / "state")]  # fmt: skip
    output = '{"producer": "finra-shint", "rows": 0}'
    assert module.main(base, binary=_binary(calls, output=output), process_env={"PATH": "p"}) == 0
    [(argv, env)] = calls
    assert argv[1:] == ["finra-shint", "--data-root", "data"]
    assert env == {"PATH": "p"}
    calls.clear()
    args = [*base, "--dry-run", "--data-root", "D"]
    assert module.main(args, binary=_binary(calls, code=2, output=output), process_env={}) == 2
    assert calls[0][0][1:] == ["finra-shint", "--data-root", "D", "--dry-run"]
    [log] = (in_process / "state" / "logs" / "open_data").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert "us_shint/finra_shint:" in text and "finra-shint exit=2" in text


def test_open_data_regsho_runs_the_rust_producer(in_process):
    """us_regsho = ``stock-filings finra-regsho`` (2026-10-15: the ``us_shvol`` dump never reached the lake): no names,
    the data root and the dry run as given, its exit code the phase's."""
    module = _load("open_data")
    calls: list = []
    base = ["--phase", "us_regsho", "--cwd", str(in_process), "--state-dir", str(in_process / "state")]  # fmt: skip
    output = '{"producer": "finra-regsho", "rows": 0}'
    assert module.main(base, binary=_binary(calls, output=output), process_env={}) == 0
    assert calls[0][0][1:] == ["finra-regsho", "--data-root", "data"]
    calls.clear()
    args = [*base, "--dry-run"]
    assert module.main(args, binary=_binary(calls, code=3, output=output), process_env={}) == 3
    assert calls[0][0][1:] == ["finra-regsho", "--data-root", "data", "--dry-run"]


@pytest.mark.parametrize(
    ("phase", "command"), [("us_treasury", "treasury-yields"), ("us_macro", "public-macro")]
)
def test_open_data_macro_phases_run_the_rust_producer(in_process, phase, command):
    """us_treasury / us_macro = ``stock-filings treasury-yields`` / ``public-macro`` (DESK-1018 §5.5, f1 2026-10-18):
    keyless, no names, the data root and the dry run as given, the child's exit code the phase's."""
    module = _load("open_data")
    calls: list = []
    base = ["--phase", phase, "--cwd", str(in_process), "--state-dir", str(in_process / "state")]  # fmt: skip
    output = '{"producer": "%s"}' % command
    assert module.main(base, binary=_binary(calls, output=output), process_env={"PATH": "p"}) == 0
    [(argv, env)] = calls
    assert argv[1:] == [command, "--data-root", "data"]
    assert env == {"PATH": "p"}
    calls.clear()
    args = [*base, "--dry-run"]
    assert module.main(args, binary=_binary(calls, code=2, output=output), process_env={}) == 2
    assert calls[0][0][1:] == [command, "--data-root", "data", "--dry-run"]


def test_open_data_official_runs_the_rust_producer_with_the_user_agent_only(in_process):
    """us_official = ``stock-filings official-records`` (company_analysis US port, 8f 2026-10-15): SEC_USER_AGENT
    (the User-Agent) only in the child's environment, never on its command line; without it the phase stops."""
    module = _load("open_data")
    agent = "ops-contact x@example.invalid"
    calls: list = []
    base = ["--phase", "us_official", "--cwd", str(in_process), "--state-dir", str(in_process / "state"),
            "--env-file", str(in_process / "missing.env")]  # fmt: skip
    output = '{"producer": "official-records", "rows": 0}'
    process = {"SEC_USER_AGENT": agent}
    assert module.main(base, binary=_binary(calls, output=output), process_env=process) == 0
    [(argv, env)] = calls
    assert argv[1:] == ["official-records", "--data-root", "data"]
    assert env["SEC_USER_AGENT"] == agent and agent not in " ".join(argv)
    calls.clear()
    code = module.main(base, binary=_binary(calls, output=output), process_env={})
    assert code == module.EXIT_USAGE
    assert calls == []


def test_open_data_kr_filings_runs_the_rust_producer_with_the_dart_key_only(in_process):
    """kr_filings = ``stock-filings dart-filings`` (company_analysis KR port, lead 6e 2026-10-15): DART_API_KEY only
    in the child's environment, never on its command line, and a ``--deadline-ns`` the job's timeout less the margin
    away (10-19..10-24 the producer was killed at 3,600 s every run, its last reads and summary lost); without the key
    the phase stops before any call."""
    import time

    module = _load("open_data")
    key = "dart-key-value-not-printed"
    calls: list = []
    base = ["--phase", "kr_filings", "--cwd", str(in_process), "--state-dir", str(in_process / "state"),
            "--env-file", str(in_process / "missing.env")]  # fmt: skip
    output = '{"producer": "dart-filings", "planned": 0}'
    process = {"DART_API_KEY": key}
    before = time.time_ns()
    assert module.main(base, binary=_binary(calls, output=output), process_env=process) == 0
    after = time.time_ns()
    [(argv, env)] = calls
    assert argv[1:4] == ["dart-filings", "--data-root", "data"]
    _, timeout_s = module.FILINGS_PHASES["kr_filings"]
    window = int((timeout_s - module.FILINGS_MARGIN_S) * 1_000_000_000)
    assert argv[4] == "--deadline-ns" and len(argv) == 6
    assert before + window <= int(argv[5]) <= after + window
    assert env["DART_API_KEY"] == key and key not in " ".join(argv)
    calls.clear()
    code = module.main(base, binary=_binary(calls, output=output), process_env={})
    assert code == module.EXIT_USAGE
    assert calls == []


def test_open_data_keeps_what_a_killed_producer_printed():
    """A producer killed at the job's timeout: what it printed until then reaches the job log ahead of the timeout line
    (10-19..10-24 every kr_filings run logged only ``timed out after 3600s`` — the ``*_TRANSPORT kind=…`` lines the
    producer printed were dropped with the kill)."""
    import time

    module = _load("open_data")
    child = (
        "import sys, time\n"
        'print(\'{"producer": "dart-filings", "planned": 3}\', flush=True)\n'
        "print('DISCLOSURE_DART_STATEMENTS_TRANSPORT kind=redirect: error following redirect: too many redirects',"
        " file=sys.stderr, flush=True)\n"
        "time.sleep(60)\n"
    )
    started = time.monotonic()
    code, output = module.run_binary([sys.executable, "-c", child], dict(os.environ), 5.0)
    assert time.monotonic() - started < 50
    assert code == -1
    assert output.splitlines() == [
        '{"producer": "dart-filings", "planned": 3}',
        "DISCLOSURE_DART_STATEMENTS_TRANSPORT kind=redirect: error following redirect: too many redirects",
        "timed out after 5s",
    ]


def test_finnhub_job_runs_the_pass_then_earnings_then_consensus_before_the_deadline(tmp_path):
    """company_analysis US port (8f 2026-10-15), moved to the evening (정민님 2026-10-28 17:2x): one daily Finnhub run
    from 18:00 KST — the earnings first on their own budget (lead 2026-10-29 ce878b306: start + 20 min, the runner's
    priority names, --max-calls 960), then the pass (with the interest scope when the runner pairs are given), then the
    consensus commit. The pass stops at its fetch limit (its start + 85 min) or ``--deadline-kst`` 20:40 less the
    produce margin (20:37), the earlier, so the consensus commit lands before the US story run (20:45 KST under EDT)
    even when both reads ran to their deadline (10-21..27 it never ran); a run started inside the KR session (a
    caught-up start) or past the deadline reads nothing."""
    from datetime import UTC, datetime

    module = _load("finnhub")
    bins = {name: tmp_path / f"{name}.exe" for name in ("surface", "filings", "compute")}
    for path in bins.values():
        path.write_text("", encoding="utf-8")
    calls: list[list[str]] = []
    now = {"at": datetime(2026, 10, 15, 9, 0, tzinfo=UTC)}  # 2026-10-15 18:00 KST

    def step(command, kind, log):
        calls.append(list(command))
        if kind == "fetch" and "--deadline-ns" in command:
            # A read that ran to its deadline: the clock is at the fetch deadline when it returns.
            stop = int(command[command.index("--deadline-ns") + 1])
            now["at"] = max(now["at"], datetime.fromtimestamp(stop / 1e9, tz=UTC))
        return 0

    def ns(hour: int, minute: int) -> str:
        return str(int(datetime(2026, 10, 15, hour, minute, tzinfo=UTC).timestamp()) * 1_000_000_000)

    base = ["--env-file", str(tmp_path / "trade.env"), "--data-root", str(tmp_path / "data"),
            "--surface-bin", str(bins["surface"]), "--filings-bin", str(bins["filings"]),
            "--compute-bin", str(bins["compute"]), "--deadline-kst", "20:40"]  # fmt: skip
    at = now["at"]
    paired = [*base, "--runtime-state", "S", "--shadow-config", "C"]
    assert module.main(paired, clock=lambda: now["at"], step=step) == 0
    steps = ["interest-symbols", "finnhub-earnings", "finnhub-pass", "consensus"]
    assert [c[1] for c in calls] == steps
    earnings_call, pass_call = calls[1], calls[2]
    assert earnings_call[earnings_call.index("--deadline-ns") + 1] == ns(9, 20)  # 18:20 KST: its own 20-min budget
    assert earnings_call[earnings_call.index("--priority-file") + 1].endswith("priority_US.txt")
    assert earnings_call[earnings_call.index("--max-calls") + 1] == str(module.EARNINGS_MAX_CALLS)
    assert "--symbols-file" not in earnings_call
    assert pass_call[pass_call.index("--deadline-ns") + 1] == ns(10, 45)  # 19:45 KST: its start + the fetch limit
    assert pass_call[pass_call.index("--symbols-file") + 1].endswith("scope_US.txt")
    # Both reads ran to their deadline and the consensus still committed — before 20:40.
    assert now["at"] == datetime(2026, 10, 15, 10, 45, tzinfo=UTC)
    calls.clear()
    now["at"] = at
    assert module.main(base, clock=lambda: now["at"], step=step) == 0
    assert [c[1] for c in calls] == ["finnhub-earnings", "finnhub-pass", "consensus"]
    assert "--symbols-file" not in calls[1] and "--priority-file" not in calls[0]
    calls.clear()
    in_session = datetime(2026, 10, 15, 3, 0, tzinfo=UTC)  # 12:00 KST: the analysis lake takes no writes
    assert module.main(base, clock=lambda: in_session, step=step) == 0
    late = datetime(2026, 10, 15, 11, 45, tzinfo=UTC)  # 20:45 KST: past the deadline
    assert module.main(base, clock=lambda: late, step=step) == 0
    assert calls == []


def _grade_item(item, known=False, cause=None, fetch=None, not_fetched=None, weight=150000):
    return {"item": item, "weight_ppm": weight, "known": known, "cause": cause, "fetch": fetch,
            "not_fetched": not_fetched}  # fmt: skip


def _grade_doc(names, **header):
    """A ``stock-analysis grade-inputs`` plan document (``grade_inputs.v1``) of ``names``: (symbol, sources, items, grade)."""
    doc = {"schema": "grade_inputs.v1", "names": [], **header}
    for symbol, sources, items, grade in names:
        doc["names"].append({"symbol": symbol, "sources": sources, "items": items, "coverage_ppm": 600000,
                             "grade": grade, "ungraded": None if grade else "STORY_COVERAGE_LOW"})  # fmt: skip
    return doc


class _GradeBinaries:
    """The grade fill's binaries stood in: the plan writes its document and one symbols file per producer (as
    ``stock-analysis grade-inputs --out`` does), the fetches answer with their summary line, the record step writes the
    after document (with the record file it reports) and keeps the outcomes it was handed."""

    def __init__(self, tmp_path, before, files, after, fetch_exits=None, summaries=None):
        self.bins = {name: tmp_path / f"{name}.exe" for name in ("compute", "filings", "surface")}
        for path in self.bins.values():
            path.write_text("", encoding="utf-8")
        self.before, self.files, self.after = before, files, after
        self.fetch_exits, self.summaries = fetch_exits or {}, summaries or {}
        self.calls: list[tuple[str, list[str]]] = []
        self.passed: dict[str, list[str]] = {}
        self.outcomes: dict | None = None

    def argv(self):
        return ["--compute-bin", str(self.bins["compute"]), "--filings-bin", str(self.bins["filings"]),
                "--surface-bin", str(self.bins["surface"])]  # fmt: skip

    def step(self, command, kind, log):
        self.calls.append((kind, list(command)))
        if kind == "plan":
            Path(command[command.index("--json") + 1]).write_text(json.dumps(self.before), encoding="utf-8")
            out = Path(command[command.index("--out") + 1])
            for code in ("FINNHUB_EARNINGS", "FINNHUB_NEWS", "NAVER_NEWS", "DART_STATEMENTS"):
                (out / f"{code}.txt").write_text("".join(f"{s}\n" for s in self.files.get(code, [])), encoding="utf-8")
            return 0, ['{"producer": "grade-inputs"}']
        if kind == "fetch":
            verb = command[1]
            names = Path(command[command.index("--grade-fill") + 1])
            self.passed[verb] = names.read_text(encoding="utf-8").split()
            summary = {"producer": verb, **self.summaries.get(verb, {})}
            return self.fetch_exits.get(verb, 0), [json.dumps(summary)]
        if kind == "record":
            self.outcomes = json.loads(Path(command[command.index("--outcomes") + 1]).read_text(encoding="utf-8"))
            after = {**self.after, "records_file": "data/state/grade_inputs/X.records.json", "records_bytes": 1234}
            Path(command[command.index("--json") + 1]).write_text(json.dumps(after), encoding="utf-8")
            return 0, []
        return 0, []


def _grade_history(data_root: Path, market: str) -> dict:
    path = next((data_root / "state" / "grade_inputs").glob(f"{market}-*.jsonl"))
    lines = path.read_text(encoding="utf-8").splitlines()
    return json.loads(lines[-1])


def test_grade_inputs_job_fetches_the_survivors_missing_inputs_only(tmp_path):
    """정민님 2026-10-28: the funnel's survivors only, only what they lack. The plan (``stock-analysis grade-inputs`` on the
    runner's names) lists per producer the names it can read; each producer is run on exactly that file (never another
    name), the earnings reads produced into consensus; the record step judges the plan's names again (``--before``) and
    writes their grade records with each producer's outcome. A fetched input is known after; a failed fetch leaves its
    item missing with its cause and the producer's outcome; an item no one-name producer reads is recorded with why. On
    the New York clock the deadline is minutes from the start (``--deadline-after-min``)."""
    from datetime import UTC, datetime

    module = _load("grade_inputs")
    t = _grade_item
    before = _grade_doc([
        ("AAPL", ["CANDIDATE_DAY"], [t("earn_growth", known=True), t("earn_surprise", cause="NO_SURPRISE_ROW",
                                                                     fetch="FINNHUB_EARNINGS"),
                                     t("news_tone", cause="READ_STALE", fetch="FINNHUB_NEWS"),
                                     t("theme_lead", cause="SOURCE_NOT_ACTIVE", not_fetched="NO_NAME_PRODUCER")], None),
        ("MSFT", ["HELD"], [t("earn_growth", known=True), t("news_tone", known=True)], "A"),
    ], names_from="RUNTIME", candidate_session="2026-10-28")  # fmt: skip
    after = _grade_doc([
        ("AAPL", ["CANDIDATE_DAY"], [t("earn_growth", known=True), t("earn_surprise", known=True),
                                     t("news_tone", cause="READ_STALE", fetch="FINNHUB_NEWS"),
                                     t("theme_lead", cause="SOURCE_NOT_ACTIVE", not_fetched="NO_NAME_PRODUCER")], "A"),
        ("MSFT", ["HELD"], [t("earn_growth", known=True), t("news_tone", known=True)], "A"),
    ])  # fmt: skip
    bins = _GradeBinaries(tmp_path, before, {"FINNHUB_EARNINGS": ["AAPL"], "FINNHUB_NEWS": ["AAPL"]}, after,
                          fetch_exits={"finnhub-pass": 2},
                          summaries={"finnhub-earnings": {"kept": 1}, "finnhub-pass": {"stopped": "FINNHUB_RATE_LIMITED"}})  # fmt: skip
    data_root = tmp_path / "data"
    at = datetime(2026, 10, 28, 12, 0, tzinfo=UTC)  # 21:00 KST (08:00 ET): outside the KR session
    argv = ["--market", "US", "--data-root", str(data_root), "--runtime-state", "C:/stock/state",
            "--env-file", "env/trade.env", "--deadline-after-min", "20", *bins.argv()]  # fmt: skip
    assert module.main(argv, clock=lambda: at, step=bins.step) == 3  # the news read stopped short
    kinds = [kind for kind, _ in bins.calls]
    assert kinds == ["plan", "fetch", "fetch", "produce", "record"]
    plan = bins.calls[0][1]
    assert plan[plan.index("--runtime-state") + 1] == "C:/stock/state" and "--symbols-file" not in plan
    # Each producer got the plan's file of its names — the survivors that lack its input, nobody else.
    assert bins.passed == {"finnhub-earnings": ["AAPL"], "finnhub-pass": ["AAPL"]}
    deadline = int(datetime(2026, 10, 28, 12, 20, tzinfo=UTC).timestamp()) * 1_000_000_000
    for _kind, command in bins.calls[1:3]:
        assert command[command.index("--deadline-ns") + 1] == str(deadline)
        assert command[command.index("--env-file") + 1] == "env/trade.env"  # the path, never its values
    assert bins.calls[3][1][1:3] == ["consensus", "--market"]
    record = bins.calls[4][1]
    assert record[record.index("--before") + 1].endswith("before.json")
    assert record[record.index("--trigger") + 1] == "batch"
    assert "--mode" not in record  # a record, nothing in the lakes
    assert bins.outcomes == {"FINNHUB_EARNINGS": "EXIT_0", "FINNHUB_NEWS": "EXIT_2:FINNHUB_RATE_LIMITED"}
    history = _grade_history(data_root, "US")
    assert history["trigger"] == "batch" and history["candidate_session"] == "2026-10-28"
    assert history["records_bytes"] == 1234 and history["record_exit"] == 0
    aapl = next(n for n in history["names"] if n["symbol"] == "AAPL")
    items = {row["item"]: row for row in aapl["items"]}
    assert items["earn_surprise"] == {"item": "earn_surprise", "before": "NO_SURPRISE_ROW", "asked": "FINNHUB_EARNINGS",
                                      "not_fetched": None, "outcome": "EXIT_0", "after": "KNOWN"}  # fmt: skip
    assert items["news_tone"]["outcome"] == "EXIT_2:FINNHUB_RATE_LIMITED"
    assert items["news_tone"]["after"] == "READ_STALE"
    assert items["theme_lead"]["asked"] is None and items["theme_lead"]["not_fetched"] == "NO_NAME_PRODUCER"
    assert aapl["fetched_now"] == ["earn_surprise"]
    assert aapl["still_missing"] == ["news_tone", "theme_lead"]
    assert aapl["grade_before"] == "UNGRADED:STORY_COVERAGE_LOW" and aapl["grade_after"] == "A"
    assert history["summary"] == {"names": 2, "fetched_now": 1, "graded_before": 1, "graded_after": 2}


def test_grade_inputs_us_batch_asks_nothing_on_a_day_new_york_does_not_trade(tmp_path):
    """DESK-1101-RUN P1-6 (11-03): the US batch runs on the session's own morning (08:00 ET, Mon-Fri); on a weekend day or an
    NYSE holiday it plans and asks nothing (``US_NOT_A_SESSION_DAY``, exit 0) — the next session's morning run fills its
    names. A desk request (``--symbol``) is not gated."""
    from datetime import UTC, datetime

    module = _load("grade_inputs")
    calls: list = []

    def step(argv, kind, log):
        calls.append(kind)
        return 2, None

    data_root = tmp_path / "data"
    argv = ["--market", "US", "--data-root", str(data_root), "--runtime-state", "C:/stock/state",
            "--deadline-after-min", "20", "--compute-bin", str(tmp_path / "none.exe")]  # fmt: skip
    for at in (datetime(2026, 11, 7, 13, 0, tzinfo=UTC), datetime(2026, 11, 26, 13, 0, tzinfo=UTC)):  # Sat · Thanksgiving
        assert module.main(argv, clock=lambda at=at: at, step=step) == 0
    assert calls == []
    log = "\n".join(p.read_text(encoding="utf-8") for p in (data_root / "state" / "logs" / "grade_inputs").glob("*.log"))
    assert "US_NOT_A_SESSION_DAY: 2026-11-07 은 주말" in log and "US_NOT_A_SESSION_DAY: 2026-11-26 은 뉴욕 휴장일" in log
    # A trading day goes on (here to the missing executable: nothing planned without it).
    assert module.main(argv, clock=lambda: datetime(2026, 11, 9, 13, 0, tzinfo=UTC), step=step) == 2
    assert module.us_closed_day(datetime(2026, 11, 27, 13, 0, tzinfo=UTC)) is None  # the half day trades


def test_grade_inputs_job_asks_nothing_inside_the_kr_session_and_records_a_request(tmp_path):
    """The analysis lake takes no writes in the KR session (08:25~15:40 KST): a run inside it asks no producer and
    records why (``KR_SESSION_NO_LAKE_WRITES``), the item staying missing with its cause — and prunes nothing either;
    the grade record is still written (the stores as they are). A desk request (``--symbol``) plans that one name.
    Outside the session a KR run prunes the KR news first (terms K1), then reads the news and the DART statements of the
    names that lack them (the statements capped at the key's share)."""
    from datetime import UTC, datetime

    module = _load("grade_inputs")
    t = _grade_item
    doc = _grade_doc([("005930", ["REQUESTED"], [t("news_tone", cause="NOT_IN_COVERAGE", fetch="NAVER_NEWS"),
                                                 t("earn_growth", cause="PERIOD_BASE_MISSING",
                                                   fetch="DART_STATEMENTS")], None)])  # fmt: skip
    bins = _GradeBinaries(tmp_path, doc, {"NAVER_NEWS": ["005930"], "DART_STATEMENTS": ["005930"]}, doc)
    data_root = tmp_path / "data"
    inside = datetime(2026, 10, 28, 1, 0, tzinfo=UTC)  # 10:00 KST
    argv = ["--market", "KR", "--data-root", str(data_root), "--symbol", "005930", *bins.argv()]
    assert module.main(argv, clock=lambda: inside, step=bins.step) == 0
    assert [kind for kind, _ in bins.calls] == ["plan", "record"]
    plan = bins.calls[0][1]
    requested = Path(plan[plan.index("--symbols-file") + 1])
    assert requested.read_text(encoding="utf-8").split() == ["005930"]
    assert bins.calls[1][1][bins.calls[1][1].index("--trigger") + 1] == "request"
    assert bins.outcomes == {"NAVER_NEWS": "NOT_RUN:KR_SESSION_NO_LAKE_WRITES",
                             "DART_STATEMENTS": "NOT_RUN:KR_SESSION_NO_LAKE_WRITES"}  # fmt: skip
    history = _grade_history(data_root, "KR")
    assert history["trigger"] == "request" and history["fetch_blocked"] == "KR_SESSION_NO_LAKE_WRITES"
    item = history["names"][0]["items"][0]
    assert item["outcome"] == "NOT_RUN:KR_SESSION_NO_LAKE_WRITES" and item["after"] == "NOT_IN_COVERAGE"
    # Outside the session: the 21-day prune first, then the one-name reads, then the record.
    bins.calls.clear()
    outside = datetime(2026, 10, 27, 22, 40, tzinfo=UTC)  # 07:40 KST
    kr_argv = [*argv, "--deadline-kst", "08:12"]
    assert module.main(kr_argv, clock=lambda: outside, step=bins.step) == 0
    assert [kind for kind, _ in bins.calls] == ["plan", "prune", "fetch", "fetch", "record"]
    assert bins.calls[1][1][1:3] == ["prune-news", "--market"]
    news, statements = bins.calls[2][1], bins.calls[3][1]
    assert news[1] == "kr-company-news" and news[news.index("--producer-env-file") + 1] == "env/trade.env"
    assert statements[1] == "dart-statements" and statements[statements.index("--max-calls") + 1] == "300"
    deadline = int(datetime(2026, 10, 27, 23, 12, tzinfo=UTC).timestamp()) * 1_000_000_000  # 08:12 KST
    assert statements[statements.index("--deadline-ns") + 1] == str(deadline)
    assert bins.passed == {"kr-company-news": ["005930"], "dart-statements": ["005930"]}
    assert _grade_history(data_root, "KR")["kr_news_prune_exit"] == 0
    # A plan that did not run asks nothing and records nothing.

    def failing(command, kind, log):
        return 2, []

    assert module.main(argv, clock=lambda: outside, step=failing) == 2


def test_kr_company_news_job_runs_the_pass_outside_the_kr_session(tmp_path):
    """company_analysis KR port (lead 6e 2026-10-15): the 21-day prune first (G2-T4 2026-10-19), the scope (when
    the runner pairs are given), then ``stock-surface kr-company-news`` with the producer env file and the next 08:25 KST
    as its deadline; a run started inside the KR session writes nothing (the analysis lake takes no writes in it)."""
    from datetime import UTC, datetime

    module = _load("kr_company_news")
    surface = tmp_path / "surface.exe"
    surface.write_text("", encoding="utf-8")
    calls: list[list[str]] = []

    def step(command, kind, log):
        calls.append(list(command))
        return 0

    producer = str(tmp_path / "producer.env")
    compute = tmp_path / "compute.exe"
    compute.write_text("", encoding="utf-8")
    base = ["--producer-env-file", producer, "--data-root", str(tmp_path / "data"),
            "--surface-bin", str(surface), "--compute-bin", str(compute)]  # fmt: skip
    at = datetime(2026, 10, 15, 7, 10, tzinfo=UTC)  # 2026-10-15 16:10 KST
    next_open = datetime(2026, 10, 15, 23, 25, tzinfo=UTC)  # 2026-10-16 08:25 KST
    limit = int(at.timestamp()) * 1_000_000_000 + (module.TIMEOUTS["fetch"] - module.FETCH_MARGIN_S) * 1_000_000_000
    deadline = str(min(int(next_open.timestamp()) * 1_000_000_000, limit))  # the fetch limit: 16 h before the open
    paired = [*base, "--runtime-state", "S", "--shadow-config", "C"]
    assert module.main(paired, clock=lambda: at, step=step) == 0
    assert [c[1] for c in calls] == ["prune-news", "interest-symbols", "kr-company-news"]
    news = calls[2]
    assert news[news.index("--deadline-ns") + 1] == deadline
    assert news[news.index("--producer-env-file") + 1] == producer
    assert news[news.index("--symbols-file") + 1].endswith("scope_KR.txt")
    calls.clear()
    assert module.main(base, clock=lambda: at, step=step) == 0
    assert [c[1] for c in calls] == ["prune-news", "kr-company-news"]
    assert "--symbols-file" not in calls[1]
    calls.clear()
    session = datetime(2026, 10, 15, 1, 0, tzinfo=UTC)  # 10:00 KST
    assert module.main(base, clock=lambda: session, step=step) == 0
    assert calls == []
    # The 21-day prune (Naver terms K1) runs first, every stored item judged (no floor).
    assert module.main(base, clock=lambda: at, step=step) == 0
    prune = calls[0]
    assert prune[1] == "prune-news"
    assert prune[prune.index("--mode") + 1] == "commit"
    assert not any(flag.startswith("--first-stored") for flag in prune)
    # Without the compute binary the prune cannot run: a partial run, never a skipped step.
    calls.clear()
    missing = [*base, "--compute-bin", str(tmp_path / "absent.exe")]
    assert module.main(missing, clock=lambda: at, step=step) == module.rd.EXIT_PARTIAL
    assert [c[1] for c in calls] == ["kr-company-news"]
    # No stock-surface, or a scope that fails: the prune has run all the same.
    calls.clear()
    no_surface = [*base, "--surface-bin", str(tmp_path / "absent-surface.exe")]
    assert module.main(no_surface, clock=lambda: at, step=step) == module.rd.EXIT_SOURCE
    assert [c[1] for c in calls] == ["prune-news"]
    calls.clear()

    def scope_fails(command, kind, log):
        calls.append(list(command))
        return 2 if kind == "scope" else 0

    assert module.main(paired, clock=lambda: at, step=scope_fails) == module.rd.EXIT_SOURCE
    assert [c[1] for c in calls] == ["prune-news", "interest-symbols"]
    # A prune that could not write is the run's write failure whatever the pass did.
    calls.clear()

    def prune_fails(command, kind, log):
        calls.append(list(command))
        return 2 if kind == "prune" else 0

    assert module.main(base, clock=lambda: at, step=prune_fails) == module.rd.EXIT_WRITE
    assert [c[1] for c in calls] == ["prune-news", "kr-company-news"]


def test_open_data_13f_and_ftd_run_the_rust_producers(in_process):
    """us_13f / us_ftd = ``stock-filings sec-13f`` / ``sec-ftd`` (lead 6e 2026-10-15) as us_nport: their
    window/half flags as given, the User-Agent in the child's environment only, the exit code the phase's."""
    module = _load("open_data")
    agent = "ops-contact x@example.invalid"
    process = {"SEC_USER_AGENT": agent}
    for phase, command, flag in (("us_13f", "sec-13f", "--windows"), ("us_ftd", "sec-ftd", "--halves")):
        calls: list = []
        base = ["--phase", phase, "--cwd", str(in_process), "--state-dir", str(in_process / "state"),
                "--env-file", str(in_process / "missing.env")]  # fmt: skip
        assert module.main(base, binary=_binary(calls), process_env=process) == 0
        [(argv, env)] = calls
        assert argv[1:4] == [command, "--data-root", "data"] and flag not in argv
        assert env["SEC_USER_AGENT"] == agent and agent not in " ".join(argv)
        calls.clear()
        assert module.main([*base, flag, "2", "--dry-run"], binary=_binary(calls, code=2), process_env=process) == 2
        argv = calls[0][0]
        assert argv[argv.index(flag) + 1] == "2" and argv[-1] == "--dry-run"
    text = "".join(log.read_text(encoding="utf-8") for log in (in_process / "state" / "logs" / "open_data").glob("*.log"))
    assert "sec-13f exit=0" in text and "sec-ftd exit=2" in text and agent not in text


def test_open_data_us_filings_runs_the_rust_producer_with_its_own_deadline(in_process):
    """us_filings = ``stock-filings sec-filings`` (FINAL-FORM T4.3, FLOW-1018 §1-1): the User-Agent in the child's
    environment only, a ``--deadline-ns`` the job's timeout less the margin away (the producer stops and commits what it
    read before the job is killed); without the User-Agent the phase stops before any call."""
    import time

    module = _load("open_data")
    agent = "ops-contact x@example.invalid"
    calls: list = []
    base = ["--phase", "us_filings", "--cwd", str(in_process), "--state-dir", str(in_process / "state"),
            "--env-file", str(in_process / "missing.env")]  # fmt: skip
    output = '{"producer": "sec-filings", "planned": 0}'
    before = time.time_ns()
    assert module.main(base, binary=_binary(calls, output=output), process_env={"SEC_USER_AGENT": agent}) == 0
    after = time.time_ns()
    [(argv, env)] = calls
    assert argv[1:4] == ["sec-filings", "--data-root", "data"]
    _, timeout_s = module.FILINGS_PHASES["us_filings"]
    window = int((timeout_s - module.FILINGS_MARGIN_S) * 1_000_000_000)
    deadline = int(argv[argv.index("--deadline-ns") + 1])
    assert before + window <= deadline <= after + window
    assert env["SEC_USER_AGENT"] == agent and agent not in " ".join(argv)
    calls.clear()
    assert module.main(base, binary=_binary(calls, output=output), process_env={}) == module.EXIT_USAGE
    assert calls == []


def test_open_data_takes_a_name_the_file_lacks_from_the_process_environment(in_process):
    """2026-10-03 첫 실행: ``us_fsds``/``us_nport`` 가 ``names loaded []`` 로 SEC_USER_AGENT 없이 돌았다 — 그 이름은
    ``trade.env`` 줄이 아니라 사용자 환경변수였고(기존 SEC 수집기는 ``os.environ`` + env-file 로 읽는다), 래퍼는 파일만 봤다."""
    module = _load("open_data")
    env = _env_file(in_process / "trade.env", {"DART_API_KEY": "d", "KIS_APP_KEY": "main"})
    calls: list = []
    agent = "ops-contact x@example.invalid"
    code = module.main(
        ["--phase", "us_fsds", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state"), "--period", "2026q2"],
        collector=_collector(calls),
        process_env={"SEC_USER_AGENT": agent, "KIS_APP_KEY": "proc", "ALPHA_VANTAGE_API_KEY": "x"},
    )  # fmt: skip
    assert code == 0
    [(_argv, environ)] = calls
    assert environ == {"SEC_USER_AGENT": agent}  # 단계가 쓰는 이름만 — 거래 이름·다른 원천 키는 넘기지 않는다
    [log] = (in_process / "state" / "logs" / "open_data").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert "names loaded ['SEC_USER_AGENT'] (env-file [] · process env ['SEC_USER_AGENT'])" in text
    assert agent not in text
    # 파일에 값이 있으면 파일이 앞선다.
    env = _env_file(in_process / "trade2.env", {"SEC_USER_AGENT": "from-file y@example.invalid"})
    calls.clear()
    assert module.main(
        ["--phase", "us_fsds", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state"), "--period", "2026q2"],
        collector=_collector(calls), process_env={"SEC_USER_AGENT": agent},
    ) == 0  # fmt: skip
    assert calls[0][1] == {"SEC_USER_AGENT": "from-file y@example.invalid"}


def test_open_data_stops_before_the_collector_without_a_required_name(in_process):
    module = _load("open_data")
    calls: list = []
    code = module.main(
        ["--phase", "us_fsds", "--cwd", str(in_process), "--env-file", str(in_process / "missing.env"),
         "--state-dir", str(in_process / "state"), "--period", "2026q2"],
        collector=_collector(calls), process_env={},
    )  # fmt: skip
    assert code == 1 and calls == []
    [log] = (in_process / "state" / "logs" / "open_data").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert "credential file not found" in text
    assert "required name missing — SEC_USER_AGENT" in text


def test_open_data_av_phase_orders_holdings_first_and_uses_the_existing_ledger(in_process):
    from tests.unit._runner_store import runner_store, shadow_config

    module = _load("open_data")
    state, us_state = in_process / "state", in_process / "us_state"
    state.mkdir()
    us_state.mkdir()
    # The runner's US interest (lead 6e 2026-10-14): a held lot, then an open candidate; a lot holding
    # nothing and a KR lot are not in it. The legacy US_*.json candidate file is not read.
    runner = in_process / "runner"
    runner_store(
        runner,
        lots=[("p-1", "US", "US:TSLA", 3, 10), ("p-2", "US", "US:INTC", 0, 5), ("p-3", "KR", "KR:005930", 1, 1)],
        candidates=[("US:AMD", "SCENARIO_READY", 20)],
        heartbeats=[("stock-runtime", 1_791_898_266_394_814_000)],
    )
    config = shadow_config(in_process / "shadow_config.json", [
        ("US:TSLA", "US", "TSLA"), ("US:INTC", "US", "INTC"), ("US:AMD", "US", "AMD"), ("KR:005930", "KR", "005930"),
    ])
    legacy = in_process / "data" / "us" / "observe" / "candidates"
    legacy.mkdir(parents=True)
    (legacy / "US_2026-10-01.json").write_text(json.dumps({"candidates": [{"symbol": "ZZZZ"}]}), encoding="utf-8")
    # The Toss account = the broker-view store (toss_account.sqlite), read-only.
    import sqlite3

    store = sqlite3.connect(state / "toss_account.sqlite")
    store.executescript(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);"
        "CREATE TABLE snapshot_latest (id INTEGER PRIMARY KEY, doc TEXT NOT NULL);"
        "CREATE TABLE orders (order_id TEXT PRIMARY KEY, doc TEXT NOT NULL);"
        "INSERT INTO meta VALUES ('schema', 'toss_account.v1');"
    )
    positions = [{"symbol": "MSFT", "market": "US"}, {"symbol": "005930", "market": "KR"}]
    store.execute(
        "INSERT INTO snapshot_latest VALUES (1, ?)",
        (json.dumps({"observed_at": "2026-10-04T00:00:00Z", "positions": positions}),),
    )
    store.commit()
    store.close()
    env = _env_file(in_process / "trade.env", {"ALPHA_VANTAGE_API_KEY": "av-secret"})
    seen: list = []

    def collector(argv, *, environ, ledger):
        seen.append((list(argv), dict(environ), ledger))
        allowed, _ = ledger.reserve("EARNINGS_ESTIMATES")
        ledger.settle("EARNINGS_ESTIMATES", "OK")
        assert allowed
        return 0

    code = module.main(
        ["--phase", "us_av_est", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(state), "--us-state-dir", str(us_state), "--av-daily-cap", "3",
         "--runtime-state", str(runner), "--shadow-config", str(config)],
        collector=collector,
    )  # fmt: skip
    assert code == 0
    [(argv, environ, _ledger)] = seen
    symbols = argv[argv.index("--symbols") + 1].split(",")
    assert symbols[:3] == ["MSFT", "TSLA", "AMD"]           # 보유 → 러너 US 관심(보유 → 후보) → … → 유니버스
    assert "005930" not in symbols and "AAPL" in symbols and "ZZZZ" not in symbols
    [log] = (state / "logs" / "open_data").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert "러너 US 관심 OK 보유 1 · 후보 1 · as-of 2026-10-13T13:31:06.394814+00:00" in text
    assert "'runner': 2" in text
    assert sorted(environ) == ["ALPHA_VANTAGE_API_KEY"]
    budget = json.loads((us_state / "alpha_vantage_budget.json").read_text(encoding="utf-8"))
    assert budget["used"] == 1 and budget["cap"] == 3
    assert budget["calls"][-1] == {**budget["calls"][-1], "function": "EARNINGS_ESTIMATES", "outcome": "OK"}
    assert "av-secret" not in json.dumps(budget)


def test_kr_events_logs_why_the_collector_failed(in_process):
    """2026-10-03: the dated log said only ``collector exit=2`` — the reason (every DS005 filing
    before the symbol master's valid_from was UNKNOWN) reached the scheduler console only."""
    module = _load("kr_events")
    env = _env_file(in_process / "trade.env", {"DART_API_KEY": "secret-dart-value"})
    manifest = {
        "partition": "", "rows": 0, "committed": False, "generation": None, "exit_code": 2,
        "unresolved_symbols": [f"{n:06d}:UNKNOWN" for n in range(20)],
        "skipped": ["dart_ds005 세부 호출 3/3000회", "비상장 1건"],
        "error": "ProviderError: 사건 20건을 영구 id 로 판정하지 못했다 — symbol master 확인",
    }  # fmt: skip

    def collector(argv, *, environ):
        print(json.dumps(manifest, ensure_ascii=False))
        print("[ingest_kr_events] " + manifest["error"], file=sys.stderr)
        return 2

    state = in_process / "state"
    code = module.main(
        ["--phase", "dart_ds005", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(state), "--dry-run"],
        collector=collector,
    )  # fmt: skip
    assert code == 2
    [log] = (state / "logs" / "kr_events").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert "rows=0 committed=False" in text and "unresolved=20 (000000:UNKNOWN" in text
    assert "skipped: dart_ds005 세부 호출 3/3000회" in text
    assert "stderr: [ingest_kr_events] ProviderError: 사건 20건" in text
    assert "collector exit=2" in text and "secret-dart-value" not in text


def test_a_commit_line_brings_its_manifest_into_the_log(in_process):
    module = _load("market_context")
    state = in_process / "state"
    written = in_process / "lake" / "jobs" / "job-1.json"
    written.parent.mkdir(parents=True)
    written.write_text(
        json.dumps({"partition": "market=US/scope=MARKET/period=2026-10", "rows": 3,
                    "committed": True, "generation": 4, "exit_code": 0,
                    "skipped": ["재관측 7행 — 같은 값, 첫 수신 유지"]}),
        encoding="utf-8",
    )  # fmt: skip

    def collector(argv, *, environ):
        print(f"[ingest_market_context] market=US rows=3 generation=4 exit=0 manifest={written}")
        return 0

    code = module.main(
        ["--phase", "kis_obs_us", "--cwd", str(in_process), "--state-dir", str(state),
         "--env-file", str(_env_file(in_process / "e.env", {"KIS_QUOTE_APP_KEY": "q"}))],
        collector=collector,
    )
    assert code == 0
    [log] = (state / "logs" / "market_context").glob("*.log")
    text = log.read_text(encoding="utf-8")
    assert "committed=True generation=4 exit=0" in text
    assert "skipped: 재관측 7행" in text and "done exit=0" in text


# ------------------------------------------------------------ company analysis


def _analysis(observe: Path, market: str, symbol: str, cutoff: datetime) -> None:
    from tests.unit._analysis_lake import store_raw_analysis

    store_raw_analysis(observe, market, symbol, pit_cutoff=cutoff.isoformat())


def _kr_steps(batches: list[list[str]], rows_of=None, fetched: list[tuple[list[str], int]] | None = None):
    """Stand-ins for the KR batch's two steps (``dart-documents`` · ``company-kr --json``): the
    pre-fetch records its names, the assembler its names and writes a receipt whose row of each
    name is ``rows_of(symbol)`` (default: stored)."""

    def stored(symbol: str) -> dict:
        return {"symbol": symbol, "analysis_id": f"analysis_{symbol}", "evidence_set_id": f"evidence_{symbol}",
                "analysis_revision": "company_analysis:stock_analysis.company_kr.v1",
                "pit_cutoff": "2026-09-28T00:30:01+00:00", "written": "added", "name": f"회사{symbol}"}  # fmt: skip

    def prefetch(symbols_file: Path, names: int) -> int:
        if fetched is not None:
            fetched.append((symbols_file.read_text(encoding="utf-8").split(), names))
        return 0

    def assemble(symbols_file: Path, receipt: Path) -> int:
        symbols = symbols_file.read_text(encoding="utf-8").split()
        batches.append(symbols)
        rows = [(rows_of or stored)(s) for s in symbols]
        receipt.write_text(_receipt(rows, schema="company_kr_receipt.v2"), encoding="utf-8")
        return 0

    return prefetch, assemble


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
        "DASHBOARD_STATE_DIR": str(state), "DART_API_KEY": "dart",
    })
    store = AnalyzeSymbolJobStore(state)
    batches: list[list[str]] = []
    # The assembler's own failure path: an error row, the job FAILED with it.
    prefetch, assemble = _kr_steps(batches, lambda s: {"symbol": s, "error": "invalid lake data"})

    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--limit", "5"]
    assert module.main(argv, now=now, prefetch=prefetch, assemble=assemble) == _common.EXIT_PROVIDER
    assert batches == [["000660", "035420"]]
    job = store.load("data-analyze-kr-035420-20260928")
    assert job is not None and job.actor == "data_jobs" and job.market == "KR"
    assert job.detail == "ANALYSIS_FAILED: company-kr invalid lake data"
    # Same trading day again: today's failed requests are terminal — no retry storm, no id clash.
    assert module.main(argv, now=now + timedelta(minutes=30), prefetch=prefetch, assemble=assemble) == _common.EXIT_OK
    assert batches == [["000660", "035420"]]


def test_company_analysis_preferred_share_is_not_a_provider_failure(in_process):
    """A class share without its issuer's filings (company-kr's not_analyzed row) closes FAILED with
    its reason and does not turn the batch exit into EXIT_PROVIDER; a real failure still does; a
    stored name whose consensus is empty is asked for broker reports (advisory)."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus, AnalyzeSymbolJobStore
    from stockbot.shared.paths import watchlist_path
    from stockbot.shared.watchlist import WatchlistCurationStore, add_registration

    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    records: dict = {}
    for symbol in ("005930", "005935"):
        records = add_registration(records, symbol, "manual", "test", on_date="2026-09-25")
    WatchlistCurationStore(watchlist_path(state)).save(records)
    now = datetime(2026, 9, 28, 0, 30, tzinfo=UTC)
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
        "DASHBOARD_STATE_DIR": str(state), "DART_API_KEY": "dart",
    })
    store = AnalyzeSymbolJobStore(state)
    broken: set[str] = set()
    asked: list[tuple[str, str]] = []

    def row(symbol: str) -> dict:
        if symbol == "005935":
            return {"symbol": symbol, "not_analyzed": "005935: 발행사 보통주 005930 의 공시 연결 없음"}
        if symbol in broken:
            return {"symbol": symbol, "error": "invalid lake data"}
        return {"symbol": symbol, "analysis_id": "a", "analysis_revision": "r", "evidence_set_id": "e",
                "written": "added", "name": "삼성전자", "health": [["consensus", "EMPTY"]]}  # fmt: skip

    def discover(symbol: str, name: str) -> list:
        asked.append((symbol, name))
        return []

    prefetch, assemble = _kr_steps([], row)
    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--limit", "5"]
    assert module.main(argv, now=now, prefetch=prefetch, assemble=assemble, discover=discover) == _common.EXIT_OK
    preferred = store.load("data-analyze-kr-005935-20260928")
    assert preferred is not None and preferred.status is AnalyzeSymbolJobStatus.FAILED
    assert (preferred.detail or "").startswith("ANALYSIS_FAILED: PreferredShareNotAnalyzed; ")
    assert "005930" in (preferred.detail or "")
    assert asked == [("005930", "삼성전자")]
    # The next trading day, a failure beside the class share is still EXIT_PROVIDER.
    broken.add("005930")
    later = now + timedelta(days=1)
    assert module.main(argv, now=later, prefetch=prefetch, assemble=assemble, discover=discover) == _common.EXIT_PROVIDER


def test_company_analysis_refreshes_the_current_population_within_the_daily_budget(in_process):
    """10-04 audit: the KR batch saw only the watchlist (candidate files stopped 09-25) and the log
    always said left=0. Now: runner holdings → live candidates → desk demand → watchlist → … →
    stored backlog (retired path first), at most --limit per run and --daily-budget per day, and
    the log says how many due names are left."""
    import sqlite3

    from stockbot.shared.paths import watchlist_path
    from stockbot.shared.watchlist import WatchlistCurationStore, add_registration
    from tests.unit._analysis_lake import store_raw_analysis

    module = _load("company_analysis")
    requests_job = _load("analysis_requests")
    state, observe = in_process / "state", in_process / "observe"
    now = datetime(2026, 10, 5, 0, 30, tzinfo=UTC)
    # runner (holding_events.read_runner_interest over the golden-DDL store): one lot with a quantity, a lot
    # holding nothing, a SCENARIO_READY and an OBSERVING candidate and its heartbeat
    from tests.unit._runner_store import runner_store, shadow_config

    runner = in_process / "runner"
    runner_store(
        runner,
        lots=[("p1", "KR", "i100", 1, 1), ("p2", "KR", "i400", 0, 2)],
        candidates=[("i300", "OBSERVING", 9), ("i200", "SCENARIO_READY", 5)],
        heartbeats=[("stock-runtime", 1_791_898_266_394_814_000)],
    )
    config = shadow_config(
        in_process / "shadow_config.json", [(f"i{n}", "KR", f"000{n}") for n in (100, 200, 300, 400)],
    )
    # desk demand: one request 2 days ago, one 40 days ago (out of the window)
    state.mkdir(parents=True, exist_ok=True)
    conn = sqlite3.connect(state / "analysis_requests.sqlite")
    conn.executescript(requests_job.DDL)
    for rid, symbol, days in (("r1", "000500", 2), ("r2", "000600", 40)):
        conn.execute(
            "INSERT INTO requests (request_id, market, symbol, state, requested_at_us) VALUES (?, 'KR', ?, 'DONE', ?)",
            (rid, symbol, int((now - timedelta(days=days)).timestamp() * 1_000_000)),
        )
    conn.commit()
    conn.close()
    records: dict = {}
    for symbol in ("005930", "000660"):
        records = add_registration(records, symbol, "manual", "test", on_date="2026-09-25")
    WatchlistCurationStore(watchlist_path(state)).save(records)
    _analysis(observe, "KR", "005930", now - timedelta(hours=1))      # watchlist, fresh
    _analysis(observe, "KR", "000660", now - timedelta(hours=30))     # watchlist, stale
    store_raw_analysis(observe, "KR", "000700", {"evidence": {"sections": [   # the retired producer's
        {"section": "investor_flow", "blank_reason": "investor_flow provider not configured"},
    ]}}, pit_cutoff=(now - timedelta(days=20)).isoformat())
    _analysis(observe, "KR", "000800", now - timedelta(hours=50))     # stored only, inside 120 h
    _analysis(observe, "KR", "000900", now - timedelta(hours=200))    # stored only, past 120 h
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe), "DASHBOARD_STATE_DIR": str(state),
    })
    batches: list[list[str]] = []
    prefetch, assemble = _kr_steps(batches)

    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--limit", "4",
            "--daily-budget", "6", "--runtime-state", str(runner), "--shadow-config", str(config)]
    assert module.main(argv, now=now, prefetch=prefetch, assemble=assemble) == _common.EXIT_OK
    assert batches == [["000100", "000200", "000300", "000500"]]   # holding → ready → observing → desk demand
    # (000400's lot holds nothing: not a holding)
    batches.clear()
    assert module.main(argv, now=now + timedelta(minutes=5), prefetch=prefetch, assemble=assemble) == _common.EXIT_OK
    assert batches == [["000660", "000700"]]                        # watchlist stale → retired path; budget 6 spent
    batches.clear()
    assert module.main(argv, now=now + timedelta(minutes=10), prefetch=prefetch, assemble=assemble) == _common.EXIT_OK
    assert batches == []
    [log] = (state / "logs" / "company_analysis").glob("*.log")
    text = log.read_text(encoding="utf-8")
    lefts = [line.rsplit("left=", 1)[1] for line in text.splitlines() if " left=" in line]
    assert lefts == ["3", "1", "1"]   # 000660 000700 000900 → 000900 → 000900 (budget spent, not run)
    assert "COVERAGE 읽지 못함" in text                         # no lake here: said, not silently empty
    assert "today ran=6 budget=6" in text
    # The runner tiers' statement and its as-of are logged; no candidate file is consulted.
    assert "러너 KR 관심 OK 보유 1 · 후보 2 · as-of 2026-10-13T13:31:06.394814+00:00" in text
    assert "runner_as_of=2026-10-13T13:31:06.394814+00:00" in text
    assert "candidates_file" not in text


def _receipt(rows: list[dict], *, done: bool = True, failed: int = 0, schema: str = "company_us_receipt.v2") -> str:
    """A ``company-<m> --json`` receipt as ``analysis_receipt.rs`` writes it: JSON lines — a start
    line, one row a ticker, a ``done`` line only when the batch ran through."""
    lines = [{"kind": "start", "schema": schema, "cutoff_ns": 1, "mode": "commit"}]
    lines += [{**row, "kind": "document"} for row in rows]
    if done:
        lines.append({"kind": "done", "documents": len(rows), "failed": failed})
    return "".join(json.dumps(line, ensure_ascii=False) + "\n" for line in lines)


def _us_steps(batches: list[list[str]], fetched: list[tuple[list[str], int]] | None = None):
    """Stand-ins for the US batch's two steps: the pre-fetch records its names, the assembler its
    names and writes a receipt that stores every document (``company-us --json`` rows)."""

    def prefetch(symbols_file: Path, names: int) -> int:
        if fetched is not None:
            fetched.append((symbols_file.read_text(encoding="utf-8").split(), names))
        return 0

    def assemble(symbols_file: Path, receipt: Path) -> int:
        symbols = symbols_file.read_text(encoding="utf-8").split()
        batches.append(symbols)
        rows = [{"symbol": s, "analysis_id": f"analysis_{s.lower()}", "evidence_set_id": f"evidence_{s.lower()}",
                 "analysis_revision": "company_analysis:stock_analysis.company_us.v1",
                 "pit_cutoff": "2026-09-28T14:00:01+00:00", "written": "added"} for s in symbols]  # fmt: skip
        receipt.write_text(_receipt(rows), encoding="utf-8")
        return 0

    return prefetch, assemble


def test_company_analysis_respects_the_batch_limit(in_process):
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus, AnalyzeSymbolJobStore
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
    batches: list[list[str]] = []
    fetched: list[tuple[list[str], int]] = []
    prefetch, assemble = _us_steps(batches, fetched)
    code = module.main(
        ["--market", "US", "--cwd", str(in_process), "--env-file", str(env), "--limit", "2"],
        now=datetime(2026, 9, 28, 14, 0, tzinfo=UTC), prefetch=prefetch, assemble=assemble,
    )
    # One batch of --limit names: pre-fetched, then assembled, each job closed from its row.
    assert code == 0 and [len(b) for b in batches] == [2] and fetched == [(batches[0], 2)]
    job = AnalyzeSymbolJobStore(state).load(module.request_id_for("US", batches[0][0], "2026-09-28"))
    assert job is not None and job.status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert job.analysis_revision == "company_analysis:stock_analysis.company_us.v1"


def test_company_analysis_sec_refill_reruns_only_non_sec_financials(in_process):
    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    now = datetime(2026, 9, 28, 14, 0, tzinfo=UTC)

    def stored(symbol: str, source: str | None, age_h: int, blank: str | None = None) -> None:
        from tests.unit._analysis_lake import store_raw_analysis

        section = {"section": "fundamentals", "source": source}
        if blank:
            section["blank_reason"] = blank
        sections = [section] if source else []
        store_raw_analysis(
            observe, "US", symbol, {"evidence": {"sections": sections}},
            pit_cutoff=(now - timedelta(hours=age_h)).isoformat(),
        )

    lake_sec = "lake_fundamental_periods(sec_edgar_companyfacts)"
    stored("AAPL", "sec_edgar_companyfacts", 90)
    stored("ORCL", lake_sec, 95)  # the Rust assembler's SEC periods: SEC
    stored("GRAL", "finnhub_basic_financials", 50)
    stored("BRUN", "fundamentals_provider", 20)  # fresh, still not SEC
    stored("GEMI", "finnhub_basic_financials", 70)
    stored("DELL", lake_sec, 60, blank="fundamentals provider failed (LakeReadError)")  # read nothing
    stored("RY", "finnhub_basic_financials", 1)  # produced after the fix: a real gap, not a re-run
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
        "US_DATA_STATE_DIR": str(state), "US_DATA_OBSERVE_DIR": str(in_process / "us_observe"),
    })
    batches: list[list[str]] = []
    prefetch, assemble = _us_steps(batches)
    argv = ["--market", "US", "--cwd", str(in_process), "--env-file", str(env), "--limit", "5"]
    assert module.main(argv, now=now, prefetch=prefetch, assemble=assemble) == 0
    assert batches == []  # without the flag nothing stored is re-run
    assert module.main([*argv, "--sec-refill-before", "2026-09-28"], now=now,
                       prefetch=prefetch, assemble=assemble) == 0
    assert batches == [["GEMI", "DELL", "GRAL", "BRUN"]]


def _us_jobs(module, state: Path, now: datetime, symbols: tuple[str, ...]) -> dict[str, str]:
    from stockbot.analysis.analyze_symbol_jobs import submit_analyze_symbol

    day = now.date().isoformat()
    return {
        symbol: submit_analyze_symbol(
            state, symbol=symbol, fallback_name=symbol, actor="data_jobs", market="US",
            request_id=module.request_id_for("US", symbol, day), requested_at=now.isoformat(),
        ).request_id
        for symbol in symbols
    }


def test_company_analysis_us_batch_closes_each_job_from_the_assembler_receipt(tmp_path):
    """T4.1-B: one pre-fetch and one ``company-us`` run for the batch's names (a name asked twice is
    assembled once and answers both jobs); stored rows → SUCCEEDED with the document's identity, every
    other answer → FAILED with that answer; a partial pre-fetch is not a failure."""
    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        submit_analyze_symbol,
    )
    from stockbot.shared.paths import surface_snapshot_path

    module = _load("company_analysis")
    state, observe = tmp_path / "state", tmp_path / "observe"
    now = datetime(2026, 10, 18, 13, 0, tzinfo=UTC)
    ids = _us_jobs(module, state, now, ("AAPL", "MSFT", "NVDA", "TSLA", "META"))
    desk = submit_analyze_symbol(state, symbol="aapl", fallback_name="Apple", actor="desk", market="US",
                                 requested_at=now.isoformat()).request_id  # fmt: skip
    store = AnalyzeSymbolJobStore(state)
    seen: dict[str, object] = {}
    stale = state / "company_analysis" / "us_batch.receipt.json"
    stale.parent.mkdir(parents=True)
    stale.write_text(_receipt([{"symbol": "META", "written": "added", "analysis_id": "old",
                                "analysis_revision": "r", "evidence_set_id": "e"}]), encoding="utf-8")  # fmt: skip

    def prefetch(symbols_file: Path, names: int) -> int:
        seen["fetch"] = (symbols_file.read_text(encoding="utf-8"), names)
        assert store.load(ids["AAPL"]).status is AnalyzeSymbolJobStatus.RUNNING  # started before the fetch
        return 3  # partial: sec-documents stopped at its deadline

    def assemble(symbols_file: Path, receipt: Path) -> int:
        seen["assemble"] = symbols_file.read_text(encoding="utf-8")
        assert not receipt.exists()  # an earlier run's receipt never closes today's jobs
        ident = {"analysis_revision": "company_analysis:stock_analysis.company_us.v1",
                 "pit_cutoff": "2026-10-18T13:00:05+00:00"}  # fmt: skip
        rows = [
            {"symbol": "AAPL", "analysis_id": "analysis_a", "evidence_set_id": "evidence_a", **ident,
             "written": "added", "not_assembled": []},
            {"symbol": "MSFT", "analysis_id": "analysis_m", "evidence_set_id": "evidence_m", **ident,
             "written": "unchanged"},
            {"symbol": "NVDA", "analysis_id": "analysis_n", "evidence_set_id": "evidence_n", **ident,
             "written": "not stored: not assembled us_research.capital_quality"},
            {"symbol": "TSLA", "error": "invalid lake data: sec_facts"},
        ]  # META: no row  # fmt: skip
        receipt.write_text(_receipt(rows, failed=1), encoding="utf-8")
        return 3

    lines: list[str] = []
    batch = module.run_batch(
        "US", [desk, *ids.values()], store=store, state_dir=state, observe_dir=observe, prefetch=prefetch,
        assemble=assemble, log=lines.append, clock=lambda: now,
    )
    assert batch == module.Batch(succeeded=3, failed=3, prefetch_exit=3, assemble_exit=3)
    assert not batch.prefetch_failed
    assert seen["fetch"] == ("AAPL\nMSFT\nNVDA\nTSLA\nMETA\n", 5)
    assert seen["assemble"] == "AAPL\nMSFT\nNVDA\nTSLA\nMETA\n"
    for request_id, analysis_id in ((desk, "analysis_a"), (ids["AAPL"], "analysis_a"), (ids["MSFT"], "analysis_m")):
        job = store.load(request_id)
        assert job.status is AnalyzeSymbolJobStatus.SUCCEEDED and job.analysis_id == analysis_id
        assert job.analysis_revision == "company_analysis:stock_analysis.company_us.v1"
        assert job.evidence_set_id.startswith("evidence_")
        assert job.surface_snapshot == str(surface_snapshot_path(observe))
    details = {s: store.load(ids[s]).detail for s in ("NVDA", "TSLA", "META")}
    assert details == {
        "NVDA": "ANALYSIS_FAILED: company-us not stored: not assembled us_research.capital_quality",
        "TSLA": "ANALYSIS_FAILED: company-us invalid lake data: sec_facts",
        "META": "ANALYSIS_FAILED: company-us no receipt row",
    }
    assert all(store.load(ids[s]).status is AnalyzeSymbolJobStatus.FAILED for s in details)


def test_company_analysis_kr_batch_closes_each_job_from_the_company_kr_receipt(tmp_path):
    """T4.1-KR: the KR batch is the US one with its own steps — one ``dart-documents`` pre-fetch and
    one ``company-kr`` run; stored rows → SUCCEEDED, a class share's ``not_analyzed`` row → FAILED
    ``PreferredShareNotAnalyzed`` without failing the run, an error → FAILED; a stored name whose
    consensus is EMPTY is asked for broker reports with its name (a discovery failure is logged,
    the job stays SUCCEEDED); a receipt cut off → interrupted under ``company-kr``."""
    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        submit_analyze_symbol,
    )

    module = _load("company_analysis")
    state, observe = tmp_path / "state", tmp_path / "observe"
    now = datetime(2026, 10, 19, 0, 30, tzinfo=UTC)
    day = "2026-10-19"
    ids = {
        symbol: submit_analyze_symbol(
            state, symbol=symbol, fallback_name=symbol, actor="data_jobs", market="KR",
            request_id=module.request_id_for("KR", symbol, day), requested_at=now.isoformat(),
        ).request_id
        for symbol in ("005930", "000660", "005935", "035420", "068270")
    }
    store = AnalyzeSymbolJobStore(state)
    asked: list[tuple[str, str]] = []

    def discover(symbol: str, name: str) -> list:
        asked.append((symbol, name))
        if symbol == "000660":
            raise RuntimeError("naver down")
        return ["report"]

    def assemble(symbols_file: Path, receipt: Path) -> int:
        assert symbols_file.name == "kr_batch.txt"
        assert receipt.name == "kr_batch.receipt.json"
        ident = {"analysis_revision": "company_analysis:stock_analysis.company_kr.v1",
                 "pit_cutoff": "2026-10-19T00:30:05+00:00"}  # fmt: skip
        rows = [
            {"symbol": "005930", "analysis_id": "analysis_s", "evidence_set_id": "evidence_s", **ident,
             "written": "added", "name": "삼성전자", "health": [["consensus", "LIVE"]]},
            {"symbol": "000660", "analysis_id": "analysis_h", "evidence_set_id": "evidence_h", **ident,
             "written": "unchanged", "name": "SK하이닉스", "health": [["consensus", "EMPTY"]]},
            {"symbol": "005935", "not_analyzed": "005935: 발행사 보통주의 DART 고유번호 없음"},
            {"symbol": "035420", "error": "invalid lake data: dart_filings"},
        ]  # 068270: no row, the receipt cut off  # fmt: skip
        receipt.write_text(_receipt(rows, done=False, schema="company_kr_receipt.v2"), encoding="utf-8")
        return -1

    lines: list[str] = []
    batch = module.run_batch(
        "KR", list(ids.values()), store=store, state_dir=state, observe_dir=observe,
        prefetch=lambda _f, _n: 2, assemble=assemble, log=lines.append, discover=discover,
        clock=lambda: now,
    )
    assert batch == module.Batch(succeeded=2, failed=2, prefetch_exit=2, assemble_exit=-1,
                                 interrupted=1, not_analyzed=1, market="KR")  # fmt: skip
    assert not batch.prefetch_failed  # dart-documents 2 = partial: what was fetched stays
    assert store.load(ids["005930"]).status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert store.load(ids["000660"]).analysis_id == "analysis_h"
    assert asked == [("000660", "SK하이닉스")]
    assert any("broker-report discovery failed — RuntimeError" in line for line in lines)
    preferred = store.load(ids["005935"])
    assert preferred.status is AnalyzeSymbolJobStatus.FAILED
    assert preferred.detail == "ANALYSIS_FAILED: PreferredShareNotAnalyzed; 005935: 발행사 보통주의 DART 고유번호 없음"
    assert store.load(ids["035420"]).detail == "ANALYSIS_FAILED: company-kr invalid lake data: dart_filings"
    cut = store.load(ids["068270"])
    assert cut.detail == "ANALYSIS_FAILED: company-kr 시간 초과/중단(-1)" and module.is_interrupted(cut)
    # The interrupted KR name is asked for again the same day, under the next attempt id.
    assert module.interrupted_today(store.load_all().jobs, "KR", day) == ["068270"]
    assert module.todays_request(store, "KR", "068270", day)[0] == module.request_id_for("KR", "068270", day, 2)


def test_company_analysis_kr_steps_run_dart_documents_then_company_kr(tmp_path, monkeypatch):
    """The KR steps as subprocesses: ``stock-filings dart-documents`` over the batch's symbols file
    within 14 requests a name, then ``stock-analysis company-kr`` committing with its receipt."""
    module = _load("company_analysis")
    calls: list[list[str]] = []

    def fake_run(command, **kwargs):
        calls.append(list(command))
        assert kwargs["timeout"] in (module.PREFETCH_TIMEOUT_SECONDS["KR"], module.ASSEMBLE_TIMEOUT_SECONDS["KR"])
        return subprocess.CompletedProcess(command, 0, stdout='{"producer": "dart-documents"}\n', stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    args = module.build_parser().parse_args([
        "--market", "KR", "--env-file", "env/x.env", "--compute-bin", "bin/stock-analysis.exe",
        "--filings-bin", "bin/stock-filings.exe",
    ])
    data_root, observe = tmp_path / "data", tmp_path / "data" / "observe"
    lines: list[str] = []
    prefetch, assemble = module.live_steps("KR", args, data_root=data_root, observe_dir=observe, log=lines.append)
    symbols_file, receipt = tmp_path / "kr_batch.txt", tmp_path / "kr_batch.receipt.json"
    assert prefetch(symbols_file, 3) == 0
    assert calls[0] == ["bin/stock-filings.exe", "dart-documents", "--data-root", str(data_root),
                        "--env-file", "env/x.env", "--symbols-file", str(symbols_file),
                        "--max-calls", str(3 * module.PREFETCH_CALLS_PER_NAME["KR"])]  # fmt: skip
    assert any("dart-documents" in line and "producer" in line for line in lines)  # its line is logged
    assert assemble(symbols_file, receipt) == 0
    assert calls[1][:6] == ["bin/stock-analysis.exe", "company-kr", "--market", "KR", "--symbols-file",
                            str(symbols_file)]  # fmt: skip
    assert calls[1][-4:] == ["--mode", "commit", "--json", str(receipt)]


def test_company_analysis_us_batch_cut_off_keeps_the_rows_written_and_fails_the_rest_as_interrupted(tmp_path):
    """Lead 2026-10-18: the assembler writes its receipt row by row. A receipt without its ``done``
    line (the 1800 s bound, a crash): every row written stands (stored → SUCCEEDED, an answer →
    FAILED with it), each name without a row → FAILED ``시간 초과/중단(<exit>)`` = interrupted; a
    line cut by the kill is skipped and said."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus, AnalyzeSymbolJobStore

    module = _load("company_analysis")
    state = tmp_path / "state"
    now = datetime(2026, 10, 18, 13, 0, tzinfo=UTC)
    ids = _us_jobs(module, state, now, ("AAPL", "TSLA", "MSFT", "NVDA"))
    store = AnalyzeSymbolJobStore(state)

    def assemble(_symbols_file: Path, receipt: Path) -> int:
        rows = [{"symbol": "AAPL", "analysis_id": "analysis_a", "analysis_revision": "r",
                 "evidence_set_id": "e", "written": "added"},
                {"symbol": "TSLA", "error": "invalid lake data: sec_facts"}]  # fmt: skip
        cut_line = '{"kind": "document", "symbol": "MS'
        receipt.write_text(_receipt(rows, done=False) + cut_line, encoding="utf-8")
        return -1  # run_step's time-out

    lines: list[str] = []
    batch = module.run_batch(
        "US", list(ids.values()), store=store, state_dir=state, observe_dir=tmp_path / "observe",
        prefetch=lambda _f, _n: 0, assemble=assemble, log=lines.append, clock=lambda: now,
    )
    assert batch == module.Batch(succeeded=1, failed=3, prefetch_exit=0, assemble_exit=-1, interrupted=2)
    assert store.load(ids["AAPL"]).status is AnalyzeSymbolJobStatus.SUCCEEDED
    assert store.load(ids["TSLA"]).detail == "ANALYSIS_FAILED: company-us invalid lake data: sec_facts"
    for symbol in ("MSFT", "NVDA"):
        job = store.load(ids[symbol])
        assert job.status is AnalyzeSymbolJobStatus.FAILED
        assert job.detail == "ANALYSIS_FAILED: company-us 시간 초과/중단(-1)"
        assert module.is_interrupted(job)
    assert not module.is_interrupted(store.load(ids["TSLA"]))  # an answer, not an interruption
    assert any("1 receipt lines unreadable" in line for line in lines)
    assert any("no done line (exit -1): 2 of 4 names answered" in line for line in lines)


def test_company_analysis_us_batch_without_a_receipt_is_interrupted(tmp_path):
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus, AnalyzeSymbolJobStore

    module = _load("company_analysis")
    state = tmp_path / "state"
    now = datetime(2026, 10, 18, 13, 0, tzinfo=UTC)
    ids = _us_jobs(module, state, now, ("AAPL", "MSFT"))
    store = AnalyzeSymbolJobStore(state)
    lines: list[str] = []
    batch = module.run_batch(
        "US", list(ids.values()), store=store, state_dir=state, observe_dir=tmp_path / "observe",
        prefetch=lambda _f, _n: 2, assemble=lambda _f, _r: 1, log=lines.append, clock=lambda: now,
    )
    assert batch == module.Batch(succeeded=0, failed=2, prefetch_exit=2, assemble_exit=1, interrupted=2)
    assert batch.prefetch_failed  # the pre-fetch did not run: said, and the job exit is 2
    assert any("pre-fetch did not run through (exit 2)" in line for line in lines)
    for request_id in ids.values():
        job = store.load(request_id)
        assert job.status is AnalyzeSymbolJobStatus.FAILED
        assert job.detail == "ANALYSIS_FAILED: company-us 시간 초과/중단(1)"

    # Terminal jobs are not started again: nothing to assemble, no step runs (the retry is a new
    # attempt id the planner makes — the test after this one).
    def never(*_args):
        raise AssertionError("a step ran for terminal jobs")

    again = module.run_batch("US", list(ids.values()), store=store, state_dir=state, observe_dir=tmp_path / "observe",
                                prefetch=never, assemble=never, log=lines.append, clock=lambda: now)  # fmt: skip
    assert again == module.Batch(succeeded=0, failed=2, prefetch_exit=None, assemble_exit=None)


def test_company_analysis_us_interrupted_names_are_asked_for_again_the_same_day(tmp_path):
    """The planner's side: an interrupted attempt is not the day's answer — the next attempt id
    (``-a2``, ``-a3`` before the date, so the day's budget counts it), at most three a day; today's
    interrupted names (any actor) come first; an answer (SUCCEEDED, or FAILED with a reason) ends
    the day for that name."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore, submit_analyze_symbol

    module = _load("company_analysis")
    state = tmp_path / "state"
    now = datetime(2026, 10, 18, 13, 0, tzinfo=UTC)  # New York 09:00, trading date 2026-10-18
    day = "2026-10-18"
    store = AnalyzeSymbolJobStore(state)
    assert module.request_id_for("US", "BRK.B", day, 2) == "data-analyze-us-BRK_B-a2-20261018"

    def close(request_id: str, *, detail: str | None = None, at: datetime = now) -> None:
        store.start(request_id, started_at=at.isoformat())
        if detail is None:
            store.succeed(request_id, completed_at=at.isoformat(), analysis_id="a", analysis_revision="r",
                          evidence_set_id="e", surface_snapshot="s")  # fmt: skip
        else:
            store.fail(request_id, completed_at=at.isoformat(), detail=detail)

    def submit(symbol: str, request_id: str, actor: str = "data_jobs") -> str:
        return submit_analyze_symbol(state, symbol=symbol, fallback_name=symbol, actor=actor, market="US",
                                     request_id=request_id, requested_at=now.isoformat()).request_id  # fmt: skip

    cut = "ANALYSIS_FAILED: company-us 시간 초과/중단(-1)"
    # MSFT: interrupted once → its next attempt is -a2, not created yet.
    close(submit("MSFT", module.request_id_for("US", "MSFT", day)), detail=cut)
    assert module.todays_request(store, "US", "MSFT", day) == ("data-analyze-us-MSFT-a2-20261018", None)
    # NVDA: interrupted three times → the third attempt is final for today.
    for attempt in (1, 2, 3):
        close(submit("NVDA", module.request_id_for("US", "NVDA", day, attempt)), detail=cut)
    final_id, final = module.todays_request(store, "US", "NVDA", day)
    assert final_id == "data-analyze-us-NVDA-a3-20261018" and final is not None and module.is_interrupted(final)
    # TSLA: an answer (FAILED with its reason) ends the day; AAPL: stored.
    close(submit("TSLA", module.request_id_for("US", "TSLA", day)), detail="ANALYSIS_FAILED: company-us x")
    close(submit("AAPL", module.request_id_for("US", "AAPL", day)))
    assert module.todays_request(store, "US", "TSLA", day)[0] == "data-analyze-us-TSLA-20261018"
    assert module.todays_request(store, "US", "AAPL", day)[0] == "data-analyze-us-AAPL-20261018"
    # A desk job interrupted today, and one interrupted yesterday (not today's).
    close(submit("AMD", "desk-amd-1", actor="desk"), detail=cut, at=now + timedelta(minutes=1))
    close(submit("INTC", "desk-intc-1", actor="desk"), detail=cut, at=now - timedelta(days=1))
    jobs = store.load_all().jobs
    assert module.interrupted_today(jobs, "US", day) == ["MSFT", "NVDA", "AMD"]
    assert module.interrupted_today(jobs, "KR", day) == []
    # Every attempt is a run of the day in the budget count (MSFT 1 + NVDA 3 + TSLA 1 + AAPL 1).
    assert module.refresh_runs_today(state, "US", day) == 6


def test_company_analysis_us_run_after_a_cut_off_asks_for_the_unanswered_names_first(in_process):
    """main(): the run cut off stores what it answered; the next run the same day asks for the
    names without a row first, under their -a2 attempt, and stores them."""
    from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStatus, AnalyzeSymbolJobStore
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
    batches: list[list[str]] = []

    def cut_after_first(symbols_file: Path, receipt: Path) -> int:
        symbols = symbols_file.read_text(encoding="utf-8").split()
        batches.append(symbols)
        row = {"symbol": symbols[0], "analysis_id": "analysis_1", "analysis_revision": "r",
               "evidence_set_id": "e", "written": "added"}  # fmt: skip
        receipt.write_text(_receipt([row], done=False), encoding="utf-8")
        return -1

    argv = ["--market", "US", "--cwd", str(in_process), "--env-file", str(env), "--limit", "3"]
    now = datetime(2026, 9, 28, 14, 0, tzinfo=UTC)
    assert module.main(argv, now=now, prefetch=lambda _f, _n: 0, assemble=cut_after_first) == _common.EXIT_PROVIDER
    first, *unanswered = batches[0]
    store = AnalyzeSymbolJobStore(state)
    assert store.load(module.request_id_for("US", first, "2026-09-28")).status is AnalyzeSymbolJobStatus.SUCCEEDED
    later_batches: list[list[str]] = []
    prefetch, assemble = _us_steps(later_batches)
    assert module.main(argv, now=now + timedelta(hours=1), prefetch=prefetch, assemble=assemble) == 0
    assert len(later_batches) == 1 and sorted(later_batches[0]) == sorted(unanswered)
    for symbol in unanswered:
        job = store.load(module.request_id_for("US", symbol, "2026-09-28", 2))
        assert job is not None and job.status is AnalyzeSymbolJobStatus.SUCCEEDED
    log = next((state / "logs" / "company_analysis").glob("*.log")).read_text(encoding="utf-8")
    assert "retried=2 interrupted=0" in log and "interrupted=2" in log


def test_company_analysis_recover_running_closes_a_dead_runs_jobs_as_interrupted(tmp_path):
    """G2-T4: a job left RUNNING by a run that died (reboot, kill, low-memory reaping) — any actor's —
    is closed by the next run of its market under the market lock: FAILED interrupted (``실행 사라짐``),
    so today's retry takes the name (the desk's / Toss poller's name first, this job's own under its
    next attempt id); another market's RUNNING job and a PENDING one are left alone."""
    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        submit_analyze_symbol,
    )

    module = _load("company_analysis")
    state = tmp_path / "state"
    started = datetime(2026, 10, 18, 13, 0, tzinfo=UTC)
    now = started + timedelta(hours=2)
    day = "2026-10-18"
    store = AnalyzeSymbolJobStore(state)

    def job(symbol: str, market: str, actor: str, request_id: str, *, run: bool = True) -> str:
        made = submit_analyze_symbol(state, symbol=symbol, fallback_name=symbol, actor=actor, market=market,
                                     request_id=request_id, requested_at=started.isoformat())  # fmt: skip
        if run:
            store.start(made.request_id, started_at=started.isoformat())
        return made.request_id

    desk = job("AMD", "US", "desk", "desk-amd-1")
    toss = job("TSLA", "US", "toss_holdings", "toss-tsla-1")
    own = job("NVDA", "US", "data_jobs", module.request_id_for("US", "NVDA", day))
    waiting = job("META", "US", "desk", "desk-meta-1", run=False)
    korea = job("005930", "KR", "desk", "desk-005930-1")
    lines: list[str] = []
    closed = module.recover_running(store, store.load_all().jobs, "US", now=now, log=lines.append)
    assert closed == 3
    for request_id in (desk, toss, own):
        done = store.load(request_id)
        assert done.status is AnalyzeSymbolJobStatus.FAILED and module.is_interrupted(done)
        assert done.detail == (f"ANALYSIS_FAILED: company-us 시간 초과/중단(실행 사라짐 — {started.isoformat()} 시작, "
                               "시장 잠금을 쥔 실행 없음)")  # fmt: skip
        assert done.completed_at == now.isoformat()
    assert store.load(waiting).status is AnalyzeSymbolJobStatus.PENDING
    assert store.load(korea).status is AnalyzeSymbolJobStatus.RUNNING  # the KR run's lock, not ours
    assert sum("with no live run — interrupted" in line for line in lines) == 3
    jobs = store.load_all().jobs
    assert sorted(module.interrupted_today(jobs, "US", day)) == ["AMD", "NVDA", "TSLA"]
    assert module.todays_request(store, "US", "NVDA", day) == ("data-analyze-us-NVDA-a2-20261018", None)
    assert module.todays_request(store, "US", "AMD", day) == ("data-analyze-us-AMD-20261018", None)
    # Nothing RUNNING is left: a second pass closes nothing.
    assert module.recover_running(store, store.load_all().jobs, "US", now=now, log=lines.append) == 0


def test_company_analysis_run_closes_a_dead_runs_job_and_asks_for_it_again(in_process):
    """main(): under the market lock the dead run's RUNNING desk job is closed interrupted and its
    name assembled in this run (RETRY first, under the data job's id of the day); while another run
    holds the lock nothing is touched (the run is a logged skip)."""
    from stockbot.analysis.analyze_symbol_jobs import (
        AnalyzeSymbolJobStatus,
        AnalyzeSymbolJobStore,
        submit_analyze_symbol,
    )

    module = _load("company_analysis")
    state = in_process / "state"
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(in_process / "observe"),
        "US_DATA_STATE_DIR": str(state), "US_DATA_OBSERVE_DIR": str(in_process / "us_observe"),
    })
    now = datetime(2026, 9, 28, 14, 0, tzinfo=UTC)
    store = AnalyzeSymbolJobStore(state)
    desk = submit_analyze_symbol(state, symbol="AMD", fallback_name="AMD", actor="desk", market="US",
                                 request_id="desk-amd-1", requested_at=(now - timedelta(hours=1)).isoformat())  # fmt: skip
    store.start(desk.request_id, started_at=(now - timedelta(minutes=50)).isoformat())
    argv = ["--market", "US", "--cwd", str(in_process), "--env-file", str(env), "--limit", "3"]
    batches: list[list[str]] = []
    prefetch, assemble = _us_steps(batches)
    with _common.single_run(state, "company_analysis-US") as held:
        assert held
        assert module.main(argv, now=now, prefetch=prefetch, assemble=assemble) == _common.EXIT_OK
    assert batches == [] and store.load(desk.request_id).status is AnalyzeSymbolJobStatus.RUNNING
    assert module.main(argv, now=now, prefetch=prefetch, assemble=assemble) == _common.EXIT_OK
    closed = store.load(desk.request_id)
    assert closed.status is AnalyzeSymbolJobStatus.FAILED and module.is_interrupted(closed)
    assert batches == [["AMD"]]
    retried = store.load(module.request_id_for("US", "AMD", "2026-09-28"))
    assert retried is not None and retried.status is AnalyzeSymbolJobStatus.SUCCEEDED
    log = next((state / "logs" / "company_analysis").glob("*.log")).read_text(encoding="utf-8")
    assert "desk-amd-1 (desk US:AMD) RUNNING since" in log and "retried=1" in log
    assert "skip — another run holds the lock (company_analysis-US)" in log


def test_company_analysis_us_steps_run_the_ownership_prefetch_then_the_assembler(tmp_path, monkeypatch):
    """The live US steps: ``ownership.py --symbols-file … --fetch-only`` (env file, data root, the
    collector, a call budget per name; its lines stay in the ownership log), then ``stock-analysis
    company-us`` over the analysis lake the desk reads, committing, receipt at ``--json``, no cutoff
    argument (the assembler's own now, after the fetch)."""
    from stockbot.shared.paths import analysis_lake_dir

    module = _load("company_analysis")
    calls: list[list[str]] = []

    def fake_run(command, **kwargs):
        calls.append(list(command))
        assert kwargs["timeout"] in (module.PREFETCH_TIMEOUT_SECONDS["US"], module.ASSEMBLE_TIMEOUT_SECONDS["US"])
        return subprocess.CompletedProcess(command, 0, stdout="company-us 2 documents, 0 failed\n", stderr="")

    monkeypatch.setattr(module.subprocess, "run", fake_run)
    args = module.build_parser().parse_args([
        "--market", "US", "--env-file", "env/x.env", "--compute-bin", "bin/stock-analysis.exe",
        "--filings-bin", "bin/stock-filings.exe",
    ])
    data_root, observe = tmp_path / "data", tmp_path / "data" / "observe"
    lines: list[str] = []
    prefetch, assemble = module.live_steps("US", args, data_root=data_root, observe_dir=observe, log=lines.append)
    batch_file, receipt = tmp_path / "us_batch.txt", tmp_path / "us_batch.receipt.json"
    assert prefetch(batch_file, 2) == 0 and assemble(batch_file, receipt) == 0
    assert calls[0][1:-2] == [
        str(module.OWNERSHIP_JOB), "--market", "US", "--symbols-file", str(batch_file), "--fetch-only",
        "--env-file", "env/x.env", "--data-root", str(data_root), "--filings-bin", "bin/stock-filings.exe",
        "--max-calls", str(2 * module.PREFETCH_CALLS_PER_NAME["US"]),
    ]
    assert calls[0][-2] == "--deadline-ns"
    deadline = calls[1].index("--deadline-ns")
    assert calls[1][:deadline] + calls[1][deadline + 2:] == [
        "bin/stock-analysis.exe", "company-us", "--market", "US", "--symbols-file", str(batch_file),
        "--data-root", str(data_root), "--lake-root", str(analysis_lake_dir(observe)), "--mode", "commit",
        "--json", str(receipt),
    ]
    assert "--as-of-ns" not in calls[1]
    assert not any("2 documents" in line and "pre-fetch" in line for line in lines)  # pre-fetch not echoed
    assert any(line.endswith("US company-us: company-us 2 documents, 0 failed") for line in lines)


def test_company_analysis_technicals_refill_fills_stored_analyses_without_any_run(in_process):
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.analysis.daily_analysis_basis import completed_daily_series
    from tests.unit._daily_bars import _long_series
    from tests.unit.test_refill_company_technicals import _produce

    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    series, basis = completed_daily_series(_long_series())
    ChartSeriesStore(observe).save(series)
    stored = _produce(observe, series, with_chart=False, basis=basis)
    assert stored.technicals is None
    # No KIS/DART credential in the file: the refill mode needs none.
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
    })

    def never(*args) -> int:
        raise AssertionError(f"refill mode ran an analysis step: {args}")

    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--technicals-refill"]
    assert module.main([*argv, "--dry-run"], prefetch=never, assemble=never) == 0
    assert CompanyAnalysisStore(observe).load("KR", "005930").technicals is None
    assert module.main(argv, prefetch=never, assemble=never) == 0
    refilled = CompanyAnalysisStore(observe).load("KR", "005930")
    assert refilled.technicals is not None and refilled.technicals.rsi14 is not None
    assert refilled.technicals.bar_revision == series.bar_set_id
    log = next((state / "logs" / "company_analysis").glob("*.log")).read_text(encoding="utf-8")
    assert "KR technicals_refill (dry run) examined=1 already_present=0 refilled=1" in log
    assert "KR technicals_refill examined=1 already_present=0 refilled=1 skipped=0" in log


def test_company_analysis_completed_daily_mode_appends_correction_without_running_producer(in_process):
    from stockbot.analysis.chart_series_store import ChartSeriesStore
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit._daily_bars import _long_series
    from tests.unit.test_refill_company_technicals import _produce

    module = _load("company_analysis")
    state, observe = in_process / "state", in_process / "observe"
    raw = _long_series(as_of="2026-07-29T01:00:00Z")
    ChartSeriesStore(observe).save(raw)
    parent = _produce(observe, raw, with_chart=True)
    store = CompanyAnalysisStore(observe)
    original = store.load_text("KR", "005930")
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe),
    })
    def never(*args):
        raise AssertionError("offline reprocessing ran a provider")
    argv = ["--market", "KR", "--cwd", str(in_process), "--env-file", str(env), "--completed-daily-reprocess"]
    now = datetime(2026, 10, 1, 2, tzinfo=UTC)
    assert module.main([*argv, "--dry-run"], now=now, prefetch=never, assemble=never) == 0
    assert store.load_text("KR", "005930") == original
    assert module.main(argv, now=now, prefetch=never, assemble=never) == 0
    child = store.load("KR", "005930")
    assert child.reprocessing.parent_analysis_id == parent.analysis_id
    assert child.market_snapshot.daily_basis.completed_through == "2026-07-28"
    assert store.load_text("KR", "005930", analysis_id=parent.analysis_id) == original
    assert ChartSeriesStore(observe).load("KR", "005930", "1d").bar_set_id == raw.bar_set_id


# ------------------------------------------------------------ US market daily


def test_us_market_daily_derives_a_collected_session_once(in_process):
    """The job derives the US market internals from the lake's US D1 into features MKT:US for a
    recent completed session the lake holds as a cross-section; once committed the trigger is a
    no-op (the task may fire repeatedly). No yfinance, no per-date JSON."""
    pytest.importorskip("stockcore")
    import stockcore

    if not hasattr(stockcore, "bars_breadth_internals"):
        pytest.skip("installed stockcore predates bars_breadth_internals")
    from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
    from tests.unit._us_lake import seed_us_d1

    module = _load("us_market_daily")
    observe = in_process / "us_observe"
    env = _env_file(in_process / "trade.env", {
        "US_DATA_OBSERVE_DIR": str(observe), "DATA_STATE_DIR": str(in_process / "state"),
    })
    days = UsTradingCalendar().trading_days_between(date(2025, 8, 1), date(2026, 9, 29))[-260:]
    closes = {f"S{i:02d}": {d: (10.0 + i) * (1.01 if i % 2 else 0.995) ** k for k, d in enumerate(days)}
              for i in range(24)}
    seed_us_d1(in_process / "data" / "lake" / "canonical", closes, pit_ns=int(
        datetime(2026, 9, 29, 22, 0, tzinfo=UTC).timestamp()) * 10**9)
    now = datetime(2026, 9, 29, 22, 30, tzinfo=UTC)   # Tue 18:30 ET: 09-29 is completed
    sectors: list = []

    def load_sectors():
        sectors.append(1)
        from stockbot.markets.us.sources.us_sector_provider import UsSectorMap

        return UsSectorMap(rows={}, counts={})

    argv = ["--cwd", str(in_process), "--env-file", str(env), "--catch-up", "1"]
    assert module.main(argv, now=now, load_sectors=load_sectors) == 0
    partition = stockcore.market_features_partition("US", int(now.timestamp()) * 10**9)
    features = in_process / "data" / "lake" / "features"
    rows = stockcore.lake_read_features(str(features), partition)["rows"]
    advances = [r for r in rows if r["feature_id"] == "us_breadth_advances"]
    assert [(r["value_raw"], r["feature_version"]) for r in advances] == [(12, "2.0.0")]
    generation = stockcore.lake_current_generation(str(features), "features", partition)
    assert module.main(argv, now=now + timedelta(minutes=15), load_sectors=load_sectors) == 0
    assert stockcore.lake_current_generation(str(features), "features", partition) == generation
    assert len(sectors) == 2                          # the screener cache is refreshed every run
    assert not (in_process / "us_state").exists()     # no per-date JSON ledger anywhere


# ------------------------------------------------------------ desk analysis requests

#: The queue schema ``stock-surface`` applies (``analysis_request.rs`` ``DDL``), pinned by its test.
_SCHEMA_GOLDEN = (
    _REPO / "rust" / "stock-host" / "tests" / "fixtures" / "analysis_request" / "golden"
    / "analysis_requests_schema.sql"
)
_FIXTURE_ANALYSES = (
    _REPO / "rust" / "stock-host" / "tests" / "fixtures" / "analysis" / "sources" / "company_analysis"
)
_NOW = datetime(2026, 9, 27, 12, 0, tzinfo=UTC)


def _us(moment: datetime) -> int:
    return int(moment.timestamp() * 1_000_000)


def _desk_request(module, state: Path, market: str, symbol: str, at: datetime) -> str:
    """A request as the desk server queues it (its INSERT, on the schema either side applies)."""
    conn = module.open_queue(state)
    request_id = f"desk-analyze-{market.lower()}-{symbol}-{at.strftime('%Y%m%dT%H%M%S%fZ')}"
    conn.execute(
        "INSERT INTO requests (request_id, market, symbol, state, requested_at_us) "
        "VALUES (?, ?, ?, 'QUEUED', ?)",
        (request_id, market, symbol, _us(at)),
    )
    conn.close()
    return request_id


def _rows(module, state: Path) -> dict[str, tuple]:
    conn = module.open_queue(state)
    rows = conn.execute(
        "SELECT request_id, state, detail, analysis_id, started_at_us, completed_at_us FROM requests"
    ).fetchall()
    conn.close()
    return {row[0]: row[1:] for row in rows}


def _worker(module, state: Path) -> tuple | None:
    conn = module.open_queue(state)
    row = conn.execute(
        "SELECT checked_at_us, current_request_id, watch_until_us FROM worker WHERE id = 1"
    ).fetchone()
    conn.close()
    return row


def _requests_env(in_process: Path) -> tuple[Path, Path, list[str]]:
    state, observe = in_process / "state", in_process / "observe"
    env = _env_file(in_process / "trade.env", {
        "DATA_STATE_DIR": str(state), "DATA_OBSERVE_DIR": str(observe), "KIS_APP_KEY": "main",
    })
    return state, observe, ["--cwd", str(in_process), "--env-file", str(env)]


def test_the_job_and_the_desk_server_share_one_queue_schema():
    module = _load("analysis_requests")
    assert _SCHEMA_GOLDEN.read_text(encoding="utf-8").replace("\r\n", "\n") == module.DDL


def test_analysis_requests_with_an_empty_queue_record_only_their_check(in_process):
    module = _load("analysis_requests")
    state, _observe, argv = _requests_env(in_process)

    def never(market: str):
        raise AssertionError(f"an empty queue built a {market} analyzer")

    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=never) == _common.EXIT_OK
    assert _worker(module, state) == (_us(_NOW), None, None)
    assert not (state / "logs" / "analysis_requests").exists()   # no log line for nothing to do
    conn = module.open_queue(state)
    assert conn.execute("PRAGMA journal_mode").fetchone()[0] == "wal"
    conn.close()


def test_analysis_requests_answer_one_request_and_score_that_instrument(in_process):
    module = _load("analysis_requests")
    state, observe, argv = _requests_env(in_process)
    nvda = _desk_request(module, state, "US", "NVDA", _NOW - timedelta(minutes=1))
    old = _desk_request(module, state, "US", "AAPL", _NOW - timedelta(days=4))
    built: list[str] = []

    def analyzer_for(market: str):
        built.append(market)

        def analyze(market: str, symbol: str, now: datetime) -> str:   # the producer stores it
            from stockbot.analysis.produce_company_analysis import SECTION_TIMINGS
            from tests.unit._analysis_lake import store_raw_analysis

            doc = json.loads((_FIXTURE_ANALYSES / "US_NVDA.json").read_text(encoding="utf-8"))
            doc["identity"]["symbol"] = symbol
            store_raw_analysis(observe, market, symbol, doc)
            SECTION_TIMINGS.get()["price_bars"] = 2.5  # as the producer's concurrent loaders record
            return "analysis-us-nvda-1"

        return analyze

    fetched: list[tuple[str, str]] = []
    scored: list[tuple[str, str]] = []

    def score(market: str, symbol: str) -> str:   # the Rust scorer's outcome word
        scored.append((market, symbol))
        return "written"

    filled: list[tuple[str, str]] = []
    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=analyzer_for, score_for=score,
                       ownership_for=lambda market, symbol: fetched.append((market, symbol)),
                       grade_fill_for=lambda market, symbol: filled.append((market, symbol))) == _common.EXIT_OK
    assert built == ["US"]
    assert fetched == [("US", "NVDA")]  # the answered instrument's ownership filings (RPT-N5)
    assert filled == [("US", "NVDA")]   # then its stock-grade inputs, that one name (정민님 2026-10-28)
    assert scored == [("US", "NVDA")]   # that one instrument's scores, after its analysis
    rows = _rows(module, state)
    assert rows[nvda][:2] == ("DONE", None) and rows[nvda][2] == "analysis-us-nvda-1"
    assert rows[nvda][3] == _us(_NOW) and rows[nvda][4] == _us(_NOW)
    assert rows[old][0] == "EXPIRED"                              # never started within 72 h
    assert _worker(module, state)[1] is None                       # nothing in progress now
    log = next((state / "logs" / "analysis_requests").glob("*.log")).read_text(encoding="utf-8")
    assert "US:NVDA done" in log and "US:NVDA scores written" in log
    # Where the request's time went: the analysis with its sections, then the scores.
    assert "US:NVDA time analyze " in log and "(sections at once: price_bars 2.5s)" in log and " · scores " in log


@pytest.mark.skipif(sys.platform != "win32", reason="the stand-in binary is a .cmd script")
def test_analysis_requests_score_through_the_rust_scorer(tmp_path):
    """``score_instrument`` runs ``stock-analysis scores --symbols`` for the one instrument over the
    analysis lake the producer stored it in, keeps its lines in this job's log and answers with the
    word of its ``outcome`` line; no binary or no outcome line is a failure, never an exception."""
    module = _load("analysis_requests")
    from stockbot.shared.paths import analysis_lake_dir

    data_root = tmp_path / "data"
    fake = tmp_path / "bin" / "stock-analysis.cmd"
    fake.parent.mkdir(parents=True)
    fake.write_text("@echo off\r\necho ARGS %*\r\necho outcome KR:005930 written\r\nexit /b 0\r\n",
                    encoding="ascii")
    lines: list[str] = []
    assert module.score_instrument(fake, data_root, "KR", "005930", lines.append) == "written"
    args_line = next(line for line in lines if "ARGS" in line)
    lake = analysis_lake_dir(data_root / "observe")
    assert (f"ARGS scores --markets KR --symbols 005930 --data-root {data_root} --lake-root {lake} "
            "--mode commit") in args_line
    assert not any("outcome" in line for line in lines)   # the outcome is the answer, not a log line

    silent = tmp_path / "bin" / "silent.cmd"
    silent.write_text("@echo off\r\nexit /b 3\r\n", encoding="ascii")
    assert module.score_instrument(silent, data_root, "KR", "005930", lines.append) == "failed (exit 3)"
    missing = tmp_path / "bin" / "stock-analysis.exe"
    assert module.score_instrument(missing, data_root, "KR", "005930", lines.append).startswith(
        "failed (no scorer")


def test_analysis_requests_record_the_failure_reason_once(in_process):
    module = _load("analysis_requests")
    state, _observe, argv = _requests_env(in_process)
    kr = _desk_request(module, state, "KR", "005930", _NOW - timedelta(minutes=2))
    us = _desk_request(module, state, "US", "INTC", _NOW - timedelta(minutes=1))

    def analyzer_for(market: str):
        if market == "US":   # no assembler installed: nothing runs, the reason stays
            raise module.Unavailable("미장 분석 조립기(stock-analysis)가 설치되지 않음")

        def analyze(market: str, symbol: str, now: datetime) -> str:
            raise RuntimeError("provider down")

        return analyze

    fetched: list[tuple[str, str]] = []
    filled: list[tuple[str, str]] = []
    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=analyzer_for,
                       ownership_for=lambda market, symbol: fetched.append((market, symbol)),
                       grade_fill_for=lambda market, symbol: filled.append((market, symbol))) == _common.EXIT_PROVIDER
    assert fetched == [] and filled == []  # a failed request fetches nothing
    rows = _rows(module, state)
    assert rows[kr][:2] == ("FAILED", "원천 조회·저장 중 멈춤(RuntimeError)")
    assert rows[us][:2] == ("FAILED", "미장 분석 조립기(stock-analysis)가 설치되지 않음")
    # Terminal: the next run has nothing to do (no retry storm).
    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=analyzer_for) == _common.EXIT_OK


def test_analysis_requests_us_runs_the_prefetch_then_the_assembler_for_one_name(tmp_path, monkeypatch):
    """T4.1-B: a US request = the batch job's two steps for that name — ``ownership.py --symbol <S>
    --fetch-only``, then ``stock-analysis company-us --symbol <S>``; the receipt row's analysis id is the
    answer, any other row is the request's reason, a receipt cut off before the row is
    ``시간 초과/중단(<exit>)``; no assembler installed = Unavailable."""
    from stockbot.shared.utils.env_loader import Settings

    module = _load("analysis_requests")
    rows: dict[str, dict] = {}
    calls: list[list[str]] = []

    def fake_run(command, **_kwargs):
        calls.append(list(command))
        if command[1] == "company-us":
            symbol = command[command.index("--symbol") + 1]
            receipt = Path(command[command.index("--json") + 1])
            if symbol not in rows:  # killed before the row (as run_step's time-out)
                receipt.write_text(_receipt([], done=False), encoding="utf-8")
                raise subprocess.TimeoutExpired(command, 1)
            receipt.write_text(_receipt([rows[symbol]]), encoding="utf-8")
        return subprocess.CompletedProcess(command, 0, stdout="", stderr="")

    monkeypatch.setattr(subprocess, "run", fake_run)
    lines: list[str] = []
    stages: list[str] = []
    data = tmp_path / "data"
    analyze = module.assembler_analyzer("US", compute_bin="bin/stock-analysis.exe", env_file="env/x.env", data_root=data,
                                 observe_dir=data / "observe", state_dir=data / "state", log=lines.append,
                                 stage=stages.append)  # fmt: skip
    rows["NVDA"] = {"symbol": "NVDA", "analysis_id": "analysis_n", "analysis_revision": "r",
                    "evidence_set_id": "e", "written": "added"}  # fmt: skip
    assert analyze("US", "NVDA", _NOW) == "analysis_n"
    assert stages == ["사전 수집(ownership.py)", "조립(company-us)"]  # where a run that dies stopped
    assert calls[0][2:-2] == ["--market", "US", "--symbol", "NVDA", "--fetch-only", "--env-file", "env/x.env",
                              "--data-root", str(data), "--filings-bin", r"C:\stock\bin\stock-filings.exe",
                              "--max-calls", "300"]  # fmt: skip
    assert calls[0][-2] == "--deadline-ns"  # ownership.py ends its steps before the request's limit
    left_s = (int(calls[0][-1]) - __import__("time").time_ns()) / 1e9
    assert left_s > module.OWNERSHIP_TIMEOUT_SECONDS - module.OWNERSHIP_MARGIN_S - 30
    assert calls[1][:6] == ["bin/stock-analysis.exe", "company-us", "--market", "US", "--symbol", "NVDA"]
    rows["INTC"] = {"symbol": "INTC", "written": "refused: company-us INTC: the store refused the document (x)"}
    with pytest.raises(module.AnalysisNotStored) as refused:
        analyze("US", "INTC", _NOW)
    assert refused.value.desk_reason == (
        "미장 분석 문서를 저장하지 못함 — company-us refused: company-us INTC: the store refused the document (x)"
    )
    with pytest.raises(module.AnalysisNotStored) as cut:
        analyze("US", "AMD", _NOW)
    assert cut.value.desk_reason == "미장 분석 문서를 저장하지 못함 — company-us 시간 초과/중단(-1)"
    build = module.live_analyzer_for(Settings({}, source="test"), None, lines.append,
                                     compute_bin=tmp_path / "absent.exe", env_file="env/x.env")  # fmt: skip
    with pytest.raises(module.Unavailable, match="조립기"):
        build("US")


def test_analysis_requests_close_a_request_whose_runs_die_three_times(in_process):
    """Lead 2026-10-19: a request whose run dies (kill, reboot, low-memory reaping) is taken again by
    the next run — at most three runs (the batch job's MAX_ATTEMPTS_PER_DAY); each run's attempt and
    step are on its RUNNING row (``시도 n/3 · 단계 · 시작``, the desk shows detail only for FAILED);
    after the third the request is FAILED with the last step, the analyzer is not run again, and the
    desk sees why."""
    module = _load("analysis_requests")
    company = _load("company_analysis")
    assert module.MAX_ATTEMPTS == company.MAX_ATTEMPTS_PER_DAY == 3
    state, _observe, argv = _requests_env(in_process)
    nvda = _desk_request(module, state, "US", "NVDA", _NOW - timedelta(minutes=5))
    calls: list[str] = []

    def dies(market: str):
        def analyze(market: str, symbol: str, now: datetime) -> str:
            calls.append(symbol)
            raise KeyboardInterrupt  # the process ends here: nothing after it runs
        return analyze

    started = _NOW.isoformat()
    for attempt in (1, 2, 3):
        with pytest.raises(KeyboardInterrupt):
            module.main(argv, now_fn=lambda: _NOW, analyzer_for=dies)
        row = _rows(module, state)[nvda]
        assert row[0] == "RUNNING" and row[1] == f"시도 {attempt}/3 · 분석 · {started}"
    assert calls == ["NVDA"] * 3
    fetched: list[tuple[str, str]] = []
    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=dies,
                       ownership_for=lambda market, symbol: fetched.append((market, symbol))) == _common.EXIT_PROVIDER
    assert calls == ["NVDA"] * 3 and fetched == []  # closed without a fourth run
    row = _rows(module, state)[nvda]
    assert row[:2] == ("FAILED", f"같은 요청이 실행을 3번 끝내지 못함 — 마지막 시도: 분석 단계에서 실행 사라짐({started} 시작)")
    log = next((state / "logs" / "analysis_requests").glob("*.log")).read_text(encoding="utf-8")
    assert "again — its run died (분석 단계에서 실행 사라짐" in log and "attempt 3/3" in log
    # Terminal: the next run has nothing to do.
    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=dies) == _common.EXIT_OK and len(calls) == 3


def test_analysis_requests_a_request_that_died_once_is_answered_and_its_record_cleared(in_process):
    """One dead run, then the answer: the row is DONE with no detail left; a RUNNING row from before
    attempts were recorded counts as one attempt."""
    module = _load("analysis_requests")
    state, _observe, argv = _requests_env(in_process)
    aapl = _desk_request(module, state, "US", "AAPL", _NOW - timedelta(minutes=5))
    old = _desk_request(module, state, "KR", "005930", _NOW - timedelta(minutes=4))
    conn = module.open_queue(state)
    conn.execute("UPDATE requests SET state = 'RUNNING', started_at_us = ? WHERE request_id = ?",
                 (_us(_NOW - timedelta(minutes=3)), old))  # fmt: skip
    conn.close()
    seen: list[str] = []
    first = True

    def analyzer_for(market: str):
        def analyze(market: str, symbol: str, now: datetime) -> str:
            nonlocal first
            seen.append(symbol)
            if symbol == "AAPL" and first:
                first = False
                raise KeyboardInterrupt
            return f"analysis-{symbol}"
        return analyze

    with pytest.raises(KeyboardInterrupt):  # 005930 (RUNNING, no record) first, then AAPL dies
        module.main(argv, now_fn=lambda: _NOW, analyzer_for=analyzer_for)
    rows = _rows(module, state)
    assert rows[old][:3] == ("DONE", None, "analysis-005930")
    assert rows[aapl][:2] == ("RUNNING", f"시도 1/3 · 분석 · {_NOW.isoformat()}")
    assert module.main(argv, now_fn=lambda: _NOW, analyzer_for=analyzer_for) == _common.EXIT_OK
    assert _rows(module, state)[aapl][:3] == ("DONE", None, "analysis-AAPL")
    assert seen == ["005930", "AAPL", "AAPL"]
    log = next((state / "logs" / "analysis_requests").glob("*.log")).read_text(encoding="utf-8")
    assert "005930 again — its run died (단계 기록 없음), attempt 2/3" in log
    assert "AAPL again — its run died (분석 단계에서 실행 사라짐" in log


def test_analysis_requests_watch_mode_imports_the_producer_while_it_waits(in_process, monkeypatch):
    """A watch run imports the producer in the background of its first empty poll; a one-pass run
    with nothing to do never does (it ends at once)."""
    import threading

    module = _load("analysis_requests")
    _state, _observe, argv = _requests_env(in_process)
    warmed = threading.Event()
    monkeypatch.setattr(module, "_import_producer", warmed.set)

    assert module.main(argv, now_fn=lambda: _NOW) == _common.EXIT_OK
    assert not warmed.wait(0.2)

    clock = {"t": 0.0}

    def sleep(seconds: float) -> None:
        clock["t"] += seconds

    code = module.main([*argv, "--watch-seconds", "6", "--poll-seconds", "3"], now_fn=lambda: _NOW,
                       sleep=sleep, monotonic=lambda: clock["t"])
    assert code == _common.EXIT_OK
    assert warmed.wait(5)


def test_analysis_requests_watch_mode_takes_a_request_that_arrives_while_polling(in_process):
    module = _load("analysis_requests")
    state, _observe, argv = _requests_env(in_process)
    clock = {"t": 0.0}
    arrived: list[str] = []

    def sleep(seconds: float) -> None:          # a desk request arrives during the first wait
        clock["t"] += seconds
        if not arrived:
            arrived.append(_desk_request(module, state, "KR", "005930", _NOW))

    def analyzer_for(market: str):
        def analyze(market: str, symbol: str, now: datetime) -> str:
            return "analysis-kr-1"
        return analyze

    code = module.main(
        [*argv, "--watch-seconds", "10", "--poll-seconds", "3"],
        now_fn=lambda: _NOW, analyzer_for=analyzer_for, sleep=sleep,
        monotonic=lambda: clock["t"],
    )
    assert code == _common.EXIT_OK
    assert _rows(module, state)[arrived[0]][0] == "DONE"
    assert clock["t"] >= 10                          # it kept watching until the window ended
    assert _worker(module, state)[2] == _us(_NOW) + 10_000_000


def test_desk_sections_publishes_under_rust_authority_without_the_legacy_export(tmp_path):
    """The desk job writes the section store, never the 143 MB legacy export, and its process
    never imports ``surface_export`` (the graph the 2-minute job used to drag in)."""
    result = subprocess.run(
        [
            sys.executable, "-c",
            "\n".join([
                "import runpy, sys",
                f"sys.argv = ['desk_sections.py', '--cwd', {str(tmp_path)!r}, '--env-file', "
                f"{str(tmp_path / 'absent.env')!r}, '--no-market-data']",
                "try:",
                f"    runpy.run_path({str(_JOBS / 'desk_sections.py')!r}, run_name='__main__')",
                "except SystemExit as exc:",
                "    code = exc.code",
                "assert 'stockbot.surface.surface_export' not in sys.modules",
                # v2: the job collects only — the Python projection is the Rust desk's now.
                "assert 'stockbot.surface.desk_sections.readers' not in sys.modules",
                "assert 'stockbot.surface.desk_sections.reference' not in sys.modules",
                "sys.exit(code)",
            ]),
        ],
        cwd=tmp_path, env=_rust_env(tmp_path), capture_output=True, text=True, timeout=300,
    )
    assert result.returncode == 0, result.stdout[-2000:] + result.stderr[-2000:]
    assert not (tmp_path / "data" / "observe" / "surface_snapshot.json").exists()
    import sqlite3

    store = tmp_path / "data" / "observe" / "desk_sections.sqlite"
    with sqlite3.connect(store) as conn:
        meta = dict(conn.execute("SELECT key, value FROM meta"))
        facts = json.loads(
            conn.execute("SELECT payload FROM observation WHERE name = 'job_facts'").fetchone()[0]
        )
        projected = conn.execute("SELECT COUNT(*) FROM section").fetchone()[0]
    conn.close()
    assert meta["schema"] == "desk_sections.v2"
    assert meta["surface_schema"] == "surface_snapshot.v1"
    # The job collects; the Rust desk projects (no section row is written by a run).
    assert projected == 0
    assert facts["order_capability"] == {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"}
    # The facts are stamped with the run's own time (the desk's `system` section reads it).
    assert facts["fetched_at_utc"] == meta["generated_at_utc.python"]
    # The session-report archive belongs to the brief producer; this job does not write it.
    assert not (tmp_path / "data" / "state" / "market_briefs").exists()
    log = next((tmp_path / "data" / "state" / "logs" / "desk_sections").glob("*.log"))
    assert "done exit=0" in log.read_text(encoding="utf-8")


@pytest.mark.parametrize(
    ("phase", "names", "market"),
    [("disclosures_kr", ["DART_API_KEY"], "KR"), ("disclosures_us", ["SEC_USER_AGENT"], "US")],
)
def test_runner_inputs_disclosure_poll_gets_only_its_name(in_process, monkeypatch, phase, names, market):
    module = _load("runner_inputs")
    monkeypatch.delenv("SEC_USER_AGENT", raising=False)
    env = _env_file(in_process / "trade.env", {
        "KIS_APP_KEY": "main", "KIS_ACCOUNT_NO": "1", "DART_API_KEY": "d", "SEC_USER_AGENT": "Bot b@x",
    })  # fmt: skip
    calls: list = []
    code = module.main(
        ["--phase", phase, "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state"), "--hot-demand", "hd.json"],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, environ)] = calls
    assert sorted(environ) == names
    assert argv[:2] == ["--market", market] and argv[argv.index("--hot-demand") + 1] == "hd.json"
    assert argv[-1] == "--commit"
    # Without the hot demand file the poll has no targets to read: refused before any call.
    calls.clear()
    assert module.main(
        ["--phase", phase, "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state")],
        collector=_collector(calls),
    ) != 0  # fmt: skip
    assert calls == []


def test_runner_inputs_sec_filings_us_reads_the_universe(in_process, monkeypatch):
    """The universe-wide SEC record: the universe file, not the hot demand, names the targets."""
    module = _load("runner_inputs")
    monkeypatch.delenv("SEC_USER_AGENT", raising=False)
    env = _env_file(in_process / "trade.env", {"KIS_APP_KEY": "main", "SEC_USER_AGENT": "Bot b@x"})
    calls: list = []
    code = module.main(
        ["--phase", "sec_filings_us", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state"), "--universe", "US_LIQUIDITY_FLOOR@2026-10-06.json"],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, environ)] = calls
    assert sorted(environ) == ["SEC_USER_AGENT"]
    assert argv[:2] == ["--market", "US"]
    assert argv[argv.index("--universe") + 1] == "US_LIQUIDITY_FLOOR@2026-10-06.json"
    assert "--hot-demand" not in argv and argv[argv.index("--us-since-days") + 1] == "100"
    assert argv[-1] == "--commit"
    calls.clear()
    assert module.main(
        ["--phase", "sec_filings_us", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state")],
        collector=_collector(calls),
    ) != 0  # fmt: skip
    assert calls == []


def test_runner_inputs_merger_reread_us_reads_every_hot_filer_since_the_date(in_process, monkeypatch):
    """O-30c one-off: the hot-demand filers' 8-Ks since --us-since, every filer (no rotation)."""
    module = _load("runner_inputs")
    monkeypatch.delenv("SEC_USER_AGENT", raising=False)
    env = _env_file(in_process / "trade.env", {"KIS_APP_KEY": "main", "SEC_USER_AGENT": "Bot b@x"})
    calls: list = []
    code = module.main(
        ["--phase", "merger_reread_us", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state"), "--hot-demand", "hd.json", "--us-since", "2026-01-01"],
        collector=_collector(calls),
    )  # fmt: skip
    assert code == 0
    [(argv, environ)] = calls
    assert sorted(environ) == ["SEC_USER_AGENT"]
    assert argv[:2] == ["--market", "US"] and argv[argv.index("--hot-demand") + 1] == "hd.json"
    assert argv[argv.index("--us-since") + 1] == "2026-01-01"
    assert argv[argv.index("--us-near-per-run") + 1] == "0"
    assert argv[argv.index("--reread-per-run") + 1] == "0", "every kept reading of an older reader read again"
    assert argv[-1] == "--commit"
    calls.clear()
    assert module.main(
        ["--phase", "merger_reread_us", "--cwd", str(in_process), "--env-file", str(env),
         "--state-dir", str(in_process / "state")],
        collector=_collector(calls),
    ) != 0  # fmt: skip
    assert calls == []


def test_runner_inputs_macro_schedule_reads_the_state_ledger(in_process):
    module = _load("runner_inputs")
    calls: list = []

    def run(argv):
        calls.append(list(argv))
        return 0

    assert module.main(["--phase", "macro_schedule", "--cwd", str(in_process),
                        "--state-dir", "data/state", "--dry-run"], collector=run) == 0  # fmt: skip
    [argv] = calls
    assert argv[argv.index("--ledger") + 1].replace("\\", "/").endswith("data/state/macro_releases.sqlite3")
    assert argv[-1] == "--dry-run"


def test_runner_inputs_fomc_schedule_writes_the_state_ledger(in_process):
    module = _load("runner_inputs")
    calls: list = []

    def run(argv):
        calls.append(list(argv))
        return 0

    assert module.main(["--phase", "fomc_schedule", "--cwd", str(in_process),
                        "--state-dir", "data/state"], collector=run) == 0  # fmt: skip
    [argv] = calls
    assert argv[0] == "--ledger" and argv[1].replace("\\", "/").endswith("data/state/macro_releases.sqlite3")
    assert argv[-1] == "--commit" and "--lake-root" not in argv
def test_a_run_removes_its_jobs_dated_logs_past_the_retention_and_nothing_else(in_process):
    """Audit 2026-10-04: the per-day job logs only grew. A run keeps its job's last 90 days of
    dated files (by the date in the name) and leaves every other name and job alone."""
    from _logkeep import KEEP_DAYS

    state = in_process / "state"
    logs = state / "logs" / "probe_job"
    other = state / "logs" / "other_job"
    logs.mkdir(parents=True)
    other.mkdir(parents=True)
    today = datetime.now(UTC).date()
    old, edge = today - timedelta(days=KEEP_DAYS + 1), today - timedelta(days=KEEP_DAYS)
    names = [f"{old}.log", f"KR-{old}.log", f"{edge}.log", "run.log", f"{old}.log.bak"]
    for name in names:
        (logs / name).write_text("x\n", encoding="utf-8")
    (other / f"{old}.log").write_text("x\n", encoding="utf-8")

    assert _common.run_job("probe_job", state, lambda log: 0) == 0
    left = sorted(p.name for p in logs.iterdir())
    assert left == sorted([f"{edge}.log", "run.log", f"{old}.log.bak", f"{today}.log"])
    assert (other / f"{old}.log").exists()
    text = (logs / f"{today}.log").read_text(encoding="utf-8")
    assert f"dated logs older than {KEEP_DAYS} days removed: 2" in text
