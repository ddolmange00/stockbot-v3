from __future__ import annotations

import importlib.util
import json
import signal
import socket
from pathlib import Path

import pytest
import requests

from dashboard.improvement_reader import ImprovementReader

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

    rc = mod.main(["--date", "2026-07-21", "--env-file", "/opaque/discord.env"])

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
        "--env-file", "/opaque/discord.env",
        "--kis-env-file", "/opaque/trade.env",
    ])

    assert rc == 0
    assert captured[captured.index("--env-file") + 1] == "/opaque/discord.env"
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

    assert mod.main(["--date", "2026-07-21", "--env-file", "/opaque/discord.env"]) == 0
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
        "--date", "2026-07-21", "--env-file", "/opaque/discord.env",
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
        "--date", "2026-07-21", "--env-file", "/opaque/discord.env",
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
        "--date", "2026-07-21", "--env-file", "/opaque/discord.env",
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
        "--date", "2026-07-21", "--env-file", "/opaque/discord.env",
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

    assert mod.main(["--date", "2026-07-21", "--env-file", "/opaque/discord.env"]) == 0
    state = ImprovementReader(tmp_path / mod.improvement_dir()).state()

    assert state["data_status"] == "live"
    assert state["latest"]["source_file"] == "KR_improvement_2026-07-21.json"
    assert state["latest"]["label"] == "improve-2026-07-21"
