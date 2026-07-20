"""운영 화면의 프로세스·pidfile·heartbeat 진실 판정 회귀 테스트."""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path
from subprocess import CompletedProcess

from fastapi.testclient import TestClient

ROOT = Path("/Users/ljm/STOCKBOT_V3")
NOW = datetime(2026, 7, 21, 0, 0, tzinfo=UTC)


def _cp(stdout: str = "", *, returncode: int = 0, stderr: str = "") -> CompletedProcess[str]:
    return CompletedProcess([], returncode, stdout, stderr)


def _fake_ps(
    monkeypatch,
    rows: list[tuple[int, str, str, str, str]],
    *,
    fail_scan: bool = False,
    dead_uptime: set[int] | None = None,
    unknown_uptime: set[int] | None = None,
):
    """rows=(pid, argv, cwd, etime, lstart). 실제 ps/pgrep 호출은 전혀 하지 않는다."""
    by_pid = {pid: (argv, cwd, etime, lstart) for pid, argv, cwd, etime, lstart in rows}

    def run(argv: list[str]):
        if argv[:3] == ["/bin/ps", "-axo", "pid=,command="]:
            if fail_scan:
                raise OSError("ps unavailable")
            return _cp("\n".join(f"{pid} {row[0]}" for pid, row in by_pid.items()))
        if argv[:2] == ["/bin/ps", "-p"]:
            pid = int(argv[2])
            if pid in (unknown_uptime or set()):
                raise OSError("per-pid ps denied")
            if pid not in by_pid or pid in (dead_uptime or set()):
                return _cp(returncode=1)
            row = by_pid[pid]
            return _cp(f"{row[2]} {row[3]}\n")
        if argv[:2] == ["/usr/sbin/lsof", "-a"]:
            pid = int(argv[3])
            cwd = by_pid.get(pid, ("", "", "", ""))[1]
            return _cp(f"p{pid}\nfcwd\nn{cwd}\n" if cwd else "", returncode=0 if cwd else 1)
        raise AssertionError(f"unexpected command: {argv}")

    monkeypatch.setattr("dashboard.ops_reader._run_command", run)


def _reader(tmp_path: Path, monkeypatch, rows, *, fail_scan: bool = False):
    from dashboard.ops_reader import OpsReader

    _fake_ps(monkeypatch, rows, fail_scan=fail_scan)
    state = tmp_path / "state"
    state.mkdir()
    return OpsReader(tmp_path, state_dir=state, now_fn=lambda: NOW), state


def test_dead_pid_heartbeat_is_corrected_to_dead(tmp_path, monkeypatch):
    reader, state = _reader(tmp_path, monkeypatch, [])
    (state / "heartbeat_order.json").write_text(json.dumps({
        "loop": "order", "status": "running", "pid": 20257,
        "at_utc": "2026-06-17T00:00:00+00:00",
    }))

    row = reader.snapshot()["heartbeats"]["rows"][0]

    assert row["reported_status"] == "running"
    assert row["liveness"] == "DEAD"
    assert row["age_seconds"] == 34 * 86400


def test_duplicate_processes_include_every_instance(tmp_path, monkeypatch):
    rows = [
        (6138, "/opt/homebrew/bin/python -m dashboard.app", str(tmp_path), "01:20", "Tue Jul 21 08:00:00 2026"),
        (26673, f"/usr/bin/python3 -m dashboard.app --root {tmp_path}", "/tmp", "00:40", "Tue Jul 21 08:40:00 2026"),
    ]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    dashboard = next(r for r in reader.snapshot()["processes"]["roles"] if r["role"] == "dashboard")

    assert dashboard["duplicate"] is True
    assert [p["pid"] for p in dashboard["processes"]] == [6138, 26673]
    assert all(p["ownership"]["matched"] for p in dashboard["processes"])


def test_stale_pidfile_is_explicit(tmp_path, monkeypatch):
    reader, _ = _reader(tmp_path, monkeypatch, [])
    (tmp_path / ".run").mkdir()
    (tmp_path / ".run" / "trade_runner.pid").write_text("40404")

    row = reader.snapshot()["pidfiles"]["rows"][0]

    assert row["name"] == "trade_runner"
    assert row["status"] == "STALE"
    assert row["process_found"] is False


def test_process_without_pidfile_is_orphan(tmp_path, monkeypatch):
    rows = [(77, "/venv/python -m trade.infra.runner", str(tmp_path), "02:00", "Tue Jul 21 07:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    orphans = reader.snapshot()["pidfiles"]["orphans"]

    assert [(r["role"], r["pid"]) for r in orphans] == [("trade_runner", 77)]


def test_ps_failure_is_fail_soft_and_does_not_fabricate_dead(tmp_path, monkeypatch):
    reader, state = _reader(tmp_path, monkeypatch, [], fail_scan=True)
    (state / "heartbeat_observe.json").write_text(json.dumps({
        "loop": "observe", "status": "running", "pid": 88,
        "at_utc": "2026-07-20T23:59:00+00:00",
    }))

    data = reader.snapshot()

    assert data["processes"]["available"] is False
    assert "ps unavailable" in data["processes"]["reason"]
    assert data["heartbeats"]["available"] is True
    assert data["heartbeats"]["rows"][0]["liveness"] == "UNKNOWN"
    assert data["pidfiles"]["available"] is True


def test_foreign_project_process_is_not_misattributed(tmp_path, monkeypatch):
    rows = [(91, "/usr/bin/python3 -m dashboard.app", "/Users/ljm/CRYPTO_PROJECT", "01:00", "Tue Jul 21 08:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    processes = reader.snapshot()["processes"]

    assert sum(len(role["processes"]) for role in processes["roles"]) == 0
    assert processes["rejected"][0]["pid"] == 91
    assert processes["rejected"][0]["ownership"]["matched"] is False


def test_ops_api_response_schema(tmp_path, monkeypatch):
    _fake_ps(monkeypatch, [])
    from dashboard.app import create_app

    state = tmp_path / "state"
    logs = tmp_path / "logs"
    state.mkdir()
    logs.mkdir()
    app = create_app(
        state, logs, surface_snapshot_path=tmp_path / "surface.json", ops_root=tmp_path,
    )

    response = TestClient(app).get("/api/ops")
    body = response.json()

    assert response.status_code == 200
    assert body["schema_version"] == "ops_status.v1"
    assert set(body) >= {"generated_at_utc", "processes", "pidfiles", "heartbeats", "runner_boot", "launchd"}
    for section in ("processes", "pidfiles", "heartbeats", "runner_boot", "launchd"):
        assert "available" in body[section]
        assert "reason" in body[section]


def test_live_unrelated_pid_is_foreign_not_dead(tmp_path, monkeypatch):
    rows = [(333, "/usr/bin/sleep 999", "/tmp", "01:00", "Tue Jul 21 08:00:00 2026")]
    reader, state = _reader(tmp_path, monkeypatch, rows)
    (state / "heartbeat_order.json").write_text(json.dumps({
        "loop": "order", "status": "running", "pid": 333,
        "at_utc": "2026-07-20T23:59:00+00:00",
    }))

    assert reader.snapshot()["heartbeats"]["rows"][0]["liveness"] == "FOREIGN"


def test_non_runtime_command_mentioning_module_is_rejected(tmp_path, monkeypatch):
    rows = [(444, f"/usr/bin/rg dashboard.app {tmp_path}", str(tmp_path), "00:01", "Tue Jul 21 08:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    assert all(not role["processes"] for role in reader.snapshot()["processes"]["roles"])


def test_process_that_exits_after_scan_is_not_alive_or_pidfile_match(tmp_path, monkeypatch):
    from dashboard.ops_reader import OpsReader

    rows = [(555, "/venv/python -m trade.infra.runner", str(tmp_path), "", "")]
    _fake_ps(monkeypatch, rows, dead_uptime={555})
    state = tmp_path / "state"
    state.mkdir()
    (tmp_path / ".run").mkdir()
    (tmp_path / ".run" / "trade_runner.pid").write_text("555")
    (state / "heartbeat_order.json").write_text(json.dumps({
        "loop": "order", "status": "running", "pid": 555,
        "at_utc": "2026-07-20T23:59:00+00:00",
    }))

    data = OpsReader(tmp_path, state_dir=state, now_fn=lambda: NOW).snapshot()

    assert data["processes"]["roles"][0]["processes"][0]["alive"] is False
    assert data["pidfiles"]["rows"][0]["status"] == "STALE"
    assert data["heartbeats"]["rows"][0]["liveness"] == "DEAD"


def test_unknown_pidfile_cannot_hide_launcher_orphan(tmp_path, monkeypatch):
    rows = [(666, "/venv/python -m trade.infra.runner", str(tmp_path), "01:00", "Tue Jul 21 08:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)
    (tmp_path / ".run").mkdir()
    (tmp_path / ".run" / "unrelated.pid").write_text("666")

    data = reader.snapshot()["pidfiles"]

    assert data["rows"][0]["status"] == "UNSUPPORTED"
    assert [(r["role"], r["pid"]) for r in data["orphans"]] == [("trade_runner", 666)]


def test_argv_summary_masks_broad_secret_names():
    from dashboard.ops_reader import _argv_summary

    out = _argv_summary(
        "API_KEY=abc123 python -m dashboard.app --client-secret hush123 "
        "--access-token=tok123 --env-file /Users/ljm/STOCKBOT_V3/env/trade.env"
    )

    assert "abc123" not in out and "hush123" not in out and "tok123" not in out
    assert "/Users/ljm/STOCKBOT_V3/env/trade.env" in out


def test_ops_ui_invalidates_stale_cache_and_surfaces_heartbeat_failure():
    html = (ROOT / "dashboard" / "templates" / "index.html").read_text(encoding="utf-8")

    assert "if (byPath[API.ops] !== undefined) latestOps = byPath[API.ops];" in html
    assert "if (!hbSec.available)" in html


def test_per_pid_ps_failure_stays_unknown_and_does_not_count_duplicate(tmp_path, monkeypatch):
    from dashboard.ops_reader import OpsReader

    rows = [
        (700, "/venv/python -m trade.infra.runner", str(tmp_path), "01:00", "Tue Jul 21 08:00:00 2026"),
        (701, "/venv/python -m trade.infra.runner", str(tmp_path), "", ""),
    ]
    _fake_ps(monkeypatch, rows, unknown_uptime={701})
    state = tmp_path / "state"
    state.mkdir()
    (tmp_path / ".run").mkdir()
    (tmp_path / ".run" / "trade_runner.pid").write_text("701")
    (state / "heartbeat_order.json").write_text(json.dumps({
        "loop": "order", "status": "running", "pid": 701,
        "at_utc": "2026-07-20T23:59:00+00:00",
    }))

    data = OpsReader(tmp_path, state_dir=state, now_fn=lambda: NOW).snapshot()
    role = data["processes"]["roles"][0]

    assert role["duplicate"] is False
    assert next(p for p in role["processes"] if p["pid"] == 701)["liveness"] == "UNKNOWN"
    assert data["pidfiles"]["rows"][0]["status"] == "UNKNOWN"
    assert data["heartbeats"]["rows"][0]["liveness"] == "UNKNOWN"
    assert [r["pid"] for r in data["runner_boot"]["rows"]] == [700]


# --------------------------------------------------------------------------- #
# 오경보 방지: 현재 모드에서 안 도는 루프의 DEAD heartbeat 는 사고가 아니다
# (2026-07-21 owner 화면에서 shadow 모드인데 order 루프 DEAD 가 CRITICAL 로 떴다)
# --------------------------------------------------------------------------- #

def test_heartbeat_carries_expected_flag_from_surface_snapshot(tmp_path, monkeypatch):
    """expected 는 surface_export(모드→루프) 가 SSOT — 대시보드가 TRADE_MODE 를 재해석하면 이원화."""
    from dashboard.ops_reader import OpsReader

    _fake_ps(monkeypatch, [])
    state = tmp_path / "state"
    state.mkdir()
    (state / "heartbeat_order.json").write_text(json.dumps({
        "loop": "order", "status": "running", "pid": 99999,
        "at_utc": "2026-06-17T00:00:00+00:00",
    }))
    obs = tmp_path / "data" / "observe"
    obs.mkdir(parents=True)
    (obs / "surface_snapshot.json").write_text(json.dumps({
        "system": {"loops": {"order": {"expected": False}, "observe": {"expected": True}}}
    }))

    data = OpsReader(tmp_path, state_dir=state, now_fn=lambda: NOW).snapshot()
    row = data["heartbeats"]["rows"][0]
    assert row["loop"] == "order"
    assert row["expected"] is False, "미가동 루프가 기대됨으로 표기 — 영구 오경보의 원인"


def test_missing_snapshot_yields_unknown_expected_not_false(tmp_path, monkeypatch):
    """스냅샷 부재는 '기대 안 함'이 아니라 **판정 불가**다. false 로 뭉개면 진짜 사고를 info 로 숨긴다."""
    from dashboard.ops_reader import OpsReader

    _fake_ps(monkeypatch, [])
    state = tmp_path / "state"
    state.mkdir()
    (state / "heartbeat_observe.json").write_text(json.dumps({
        "loop": "observe", "status": "running", "pid": 99999,
        "at_utc": "2026-06-17T00:00:00+00:00",
    }))

    data = OpsReader(tmp_path, state_dir=state, now_fn=lambda: NOW).snapshot()
    assert data["heartbeats"]["rows"][0]["expected"] is None
