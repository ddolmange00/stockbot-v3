"""EOD improvement launchd 래퍼 ↔ 코어 CLI 계약 테스트.

DK-18 S8-d: S8-c 가 `improvement_loop` 에서 KRX MDC 로그인용 env 인자를 삭제하고
`--bars-archive` 를 required 로 바꿨는데 래퍼는 그 옛 인자를 계속 넘기고 있었다 → launchd
슬롯이 argparse `SystemExit(2)` 로 죽는다. 아래 마지막 테스트는 코어 main 을 mock 하지 않고
실제로 태워 그 결함을 잠근다(아카이브만 fake ``MarketQuery`` 주입 — 무네트워크·무DB).
"""
from __future__ import annotations

import importlib.util
import json
import signal
import socket
from pathlib import Path

import pytest
import requests

from stockbot.learning.measurement import archive_bar_source as archive_bar_source_module
from stockbot.learning.measurement.archive_bar_source import ArchiveBarSource
from stockbot.surface.dashboard.improvement_reader import ImprovementReader
from tests.unit.test_reject_verdict_runner import _FakeMarketQuery

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "run_eod_improvement.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("run_eod_improvement", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def test_script_noop_when_daily_candidate_input_is_missing(tmp_path, monkeypatch, capsys):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    called = {"n": 0}

    def forbidden_main(argv):
        called["n"] += 1
        raise AssertionError("core must not run without the daily input")

    monkeypatch.setattr(mod, "improvement_main", forbidden_main)

    rc = mod.main(["--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3"])

    assert rc == 0
    assert called["n"] == 0
    assert "no premarket candidates" in capsys.readouterr().out


def test_script_passes_accumulated_inputs_and_kis_opt_in(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    old = candidate_dir / "KR_PREMARKET_2026-07-18.json"
    today = candidate_dir / "KR_PREMARKET_2026-07-21.json"
    future = candidate_dir / "KR_PREMARKET_2026-07-22.json"
    for path in (old, today, future):
        path.write_text("{}", encoding="utf-8")
    captured: list[str] = []

    def fake_main(argv):
        captured.extend(argv)
        return 0

    monkeypatch.setattr(mod, "improvement_main", fake_main)

    rc = mod.main([
        "--date", "2026-07-21",
        "--bars-archive", "/opaque/kr.sqlite3",
        "--kis-env-file", "/opaque/trade.env",
    ])

    assert rc == 0
    assert captured[captured.index("--bars-archive") + 1] == "/opaque/kr.sqlite3"
    assert captured[captured.index("--kis-env-file") + 1] == "/opaque/trade.env"
    files_start = captured.index("--candidates-file") + 1
    files_end = captured.index("--market")
    assert captured[files_start:files_end] == [str(old), str(today)]
    out = Path(captured[captured.index("--out") + 1])
    assert out == tmp_path / mod.improvement_dir() / "KR_improvement_2026-07-21.json"


def test_script_omits_kis_arg_when_not_configured(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")
    captured: list[str] = []
    monkeypatch.setattr(mod, "improvement_main", lambda argv: captured.extend(argv) or 0)

    assert mod.main(["--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3"]) == 0
    assert "--kis-env-file" not in captured


def test_script_bounds_all_core_network_sockets_and_restores_default(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")
    observed: list[float | None] = []
    original = socket.getdefaulttimeout()
    monkeypatch.setattr(mod, "improvement_main", lambda _argv: observed.append(
        socket.getdefaulttimeout()
    ) or 0)

    assert mod.main([
        "--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3",
        "--network-timeout-sec", "17",
    ]) == 0

    assert observed == [17.0]
    assert socket.getdefaulttimeout() == original


def test_script_injects_timeout_into_requests_even_when_library_omits_it(
    tmp_path, monkeypatch,
):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")
    observed: list[float | None] = []

    def fake_request(_self, _method, _url, **kwargs):
        observed.append(kwargs.get("timeout"))
        return object()

    monkeypatch.setattr(requests.sessions.Session, "request", fake_request)
    monkeypatch.setattr(
        mod,
        "improvement_main",
        lambda _argv: (requests.Session().request("GET", "https://example.invalid"), 0)[1],
    )

    assert mod.main([
        "--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3",
        "--network-timeout-sec", "17",
    ]) == 0
    assert observed == [17.0]


@pytest.mark.skipif(not hasattr(signal, "SIGALRM"), reason="POSIX timer-specific assertion")
def test_script_arms_and_restores_total_runtime_deadline(tmp_path, monkeypatch):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")
    observed: list[float] = []

    def fake_main(_argv):
        observed.append(signal.getitimer(signal.ITIMER_REAL)[0])
        return 0

    monkeypatch.setattr(mod, "improvement_main", fake_main)
    assert mod.main([
        "--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3",
        "--max-runtime-sec", "17",
    ]) == 0
    assert 0 < observed[0] <= 17
    assert signal.getitimer(signal.ITIMER_REAL)[0] == 0


@pytest.mark.skipif(not hasattr(signal, "SIGALRM"), reason="POSIX signal-specific assertion")
def test_total_deadline_cannot_be_swallowed_by_nested_exception_handler(
    tmp_path, monkeypatch, capsys,
):
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")

    def nested_library(_argv):
        try:
            signal.getsignal(signal.SIGALRM)(signal.SIGALRM, None)
        except Exception:
            return 99  # requests/urllib3-style broad catch must not swallow the deadline
        return 0

    monkeypatch.setattr(mod, "improvement_main", nested_library)

    assert mod.main([
        "--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3",
        "--max-runtime-sec", "17",
    ]) == 1
    assert "exceeded 17s" in capsys.readouterr().out


def test_eod_output_is_visible_to_dashboard_improvement_reader(tmp_path, monkeypatch):
    """The EOD producer filename contract must be consumed by the dashboard reader."""
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")

    def fake_main(argv: list[str]) -> int:
        out_path = Path(argv[argv.index("--out") + 1])
        out_path.write_text(
            json.dumps({
                "label": "improve-2026-07-21",
                "generated_at_utc": "2026-07-21T07:40:00+00:00",
                "git_sha": "deadbeef",
                "forward_days": 5,
                "n_cohorts": 2,
                "cohort_dates": [],
                "n_configs_tested": 1,
                "significant_tags": ["VCP_DETECTED"],
                "promoted": [],
                "not_promoted": [],
                "insufficient_evidence": True,
                "selection_mode": "held_out",
                "f2_caveat_applies": False,
                "note": "insufficient sample",
            }),
            encoding="utf-8",
        )
        return 0

    monkeypatch.setattr(mod, "improvement_main", fake_main)

    assert mod.main(["--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3"]) == 0
    state = ImprovementReader(tmp_path / mod.improvement_dir()).state()

    assert state["data_status"] == "live"
    assert state["latest"]["source_file"] == "KR_improvement_2026-07-21.json"
    assert state["latest"]["label"] == "improve-2026-07-21"


def test_wrapper_argv_is_accepted_by_the_real_improvement_parser(tmp_path, monkeypatch):
    """mock 없이 코어 `improvement_main` 을 실제로 태운다(argparse 실통과 + 아카이브 배선).

    옛 env 인자 회귀가 있으면 argparse 가 `SystemExit(2)` 를 던져 이 테스트가 즉시 깨진다.
    `improvement_loop.main` 은 ``archive_bar_source`` 를 함수 안에서 import 하므로 원 모듈의
    클래스를 fake query 팩토리로 갈아끼운다.
    """
    mod = _load_script()
    monkeypatch.setattr(mod, "_REPO", tmp_path)
    candidate_dir = tmp_path / mod.candidates_dir()
    candidate_dir.mkdir(parents=True)
    (candidate_dir / "KR_PREMARKET_2026-07-21.json").write_text("{}", encoding="utf-8")

    query = _FakeMarketQuery({"20260721": {"KOSPI": {"005930": (1100.0, 950.0, 1050.0)}}})
    seen: list[str] = []

    def factory(db_path=None, **kwargs):
        seen.append(str(db_path))
        return ArchiveBarSource(query=query)

    monkeypatch.setattr(archive_bar_source_module, "ArchiveBarSource", factory)

    rc = mod.main(["--date", "2026-07-21", "--bars-archive", "/opaque/kr.sqlite3"])

    # 코어가 래퍼의 argv 를 파싱하고 그 경로로 아카이브를 열었다.
    assert seen == ["/opaque/kr.sqlite3"]
    # 후보 파일이 look-ahead 게이트를 통과하지 못하는 빈 문서라 코호트 0 → 정직한 rc=1
    # (측정 불가). argparse 거부(SystemExit 2)가 아님이 이 테스트가 잠그는 지점이다.
    assert rc == 1
