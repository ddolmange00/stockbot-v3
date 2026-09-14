"""운영 화면의 프로세스·pidfile·heartbeat 진실 판정 회귀 테스트."""
from __future__ import annotations

import json
import os
import time
from datetime import UTC, datetime
from pathlib import Path
from subprocess import CompletedProcess

from fastapi.testclient import TestClient

ROOT = Path(__file__).resolve().parents[2]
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
    parents: dict[int, int] | None = None,
    ports: dict[int, list[int]] | None = None,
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
            if argv[-1] == "command=":
                return _cp(f"{row[0]}\n")
            return _cp(f"{row[2]} {row[3]}\n")
        if argv[:2] == ["/usr/sbin/lsof", "-a"]:
            pid = int(argv[3])
            cwd = by_pid.get(pid, ("", "", "", ""))[1]
            return _cp(f"p{pid}\nfcwd\nn{cwd}\n" if cwd else "", returncode=0 if cwd else 1)
        raise AssertionError(f"unexpected command: {argv}")

    monkeypatch.setattr("stockbot.surface.dashboard.ops_reader._run_command", run)
    monkeypatch.setattr(
        "stockbot.surface.dashboard.ops_reader._proc_parent_pid", lambda pid: (parents or {}).get(pid)
    )
    monkeypatch.setattr(
        "stockbot.surface.dashboard.ops_reader._proc_listen_ports", lambda pid: (ports or {}).get(pid, [])
    )


def _reader(
    tmp_path: Path, monkeypatch, rows, *, fail_scan: bool = False,
    self_pid: int | None = None, parents: dict[int, int] | None = None,
    ports: dict[int, list[int]] | None = None,
):
    from stockbot.surface.dashboard.ops_reader import OpsReader

    _fake_ps(monkeypatch, rows, fail_scan=fail_scan, parents=parents, ports=ports)
    state = tmp_path / "state"
    state.mkdir()
    return OpsReader(
        tmp_path, state_dir=state, now_fn=lambda: NOW, self_pid=self_pid
    ), state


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
        (6138, "/opt/homebrew/bin/python -m stockbot.surface.dashboard.app", str(tmp_path), "01:20", "Tue Jul 21 08:00:00 2026"),
        (26673, f"/usr/bin/python3 -m stockbot.surface.dashboard.app --root {tmp_path}", "/tmp", "00:40", "Tue Jul 21 08:40:00 2026"),
    ]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    dashboard = next(r for r in reader.snapshot()["processes"]["roles"] if r["role"] == "dashboard")

    assert dashboard["duplicate"] is True
    assert [p["pid"] for p in dashboard["processes"]] == [6138, 26673]
    assert all(p["ownership"]["matched"] for p in dashboard["processes"])


def test_windows_venv_parent_child_is_one_instance_and_residual_server_is_found(
    tmp_path, monkeypatch
):
    current = (
        f"{tmp_path}/.venv/Scripts/python.exe -m stockbot.surface.dashboard.app"
    )
    residual = (
        f'{tmp_path}/.venv/Scripts/python.exe -c "import uvicorn; '
        'from stockbot.surface.dashboard.app import create_app; uvicorn.run(create_app(), port=9127)"'
    )
    worker = f"{tmp_path}/.venv/Scripts/pythonw.exe scripts/ops/stock_analysis_worker.py"
    rows = [
        (100, current, str(tmp_path), "10:00", "Tue Jul 21 08:50:00 2026"),
        (101, current, str(tmp_path), "10:00", "Tue Jul 21 08:50:00 2026"),
        (200, residual, str(tmp_path), "03:00", "Tue Jul 21 08:57:00 2026"),
        (201, residual, str(tmp_path), "03:00", "Tue Jul 21 08:57:00 2026"),
        (300, worker, str(tmp_path), "09:59", "Tue Jul 21 08:50:01 2026"),
    ]
    reader, _ = _reader(
        tmp_path, monkeypatch, rows, self_pid=101,
        parents={101: 100, 201: 200}, ports={101: [9101], 201: [9127]},
    )

    data = reader.snapshot()
    by_role = {row["role"]: row for row in data["processes"]["roles"]}
    dashboards = by_role["dashboard"]

    assert dashboards["instance_count"] == 2
    assert dashboards["duplicate"] is True
    assert [row["member_pids"] for row in dashboards["instances"]] == [
        [100, 101], [200, 201],
    ]
    assert dashboards["instances"][0]["current"] is True
    assert dashboards["instances"][0]["residual"] is False
    assert dashboards["instances"][1]["residual"] is True
    assert by_role["analysis_worker"]["instance_count"] == 1
    worker_runtime = next(
        row for row in data["runtime"]["rows"] if row["role"] == "analysis_worker"
    )
    assert worker_runtime["pid"] == 300
    assert worker_runtime["alive"] is True
    assert data["diagnosis"]["status"] == "CRITICAL"
    assert any(
        issue["code"] == "RESIDUAL_DASHBOARD"
        and "9127" in issue["detail"]
        for issue in data["diagnosis"]["issues"]
    )


def test_single_windows_venv_chain_is_not_a_duplicate(tmp_path, monkeypatch):
    command = f"{tmp_path}/.venv/Scripts/python.exe -m stockbot.surface.dashboard.app"
    worker = f"{tmp_path}/.venv/Scripts/pythonw.exe scripts/ops/stock_analysis_worker.py"
    rows = [
        (10, command, str(tmp_path), "01:00", "Tue Jul 21 08:59:00 2026"),
        (11, command, str(tmp_path), "01:00", "Tue Jul 21 08:59:00 2026"),
        (12, worker, str(tmp_path), "00:59", "Tue Jul 21 08:59:01 2026"),
    ]
    reader, _ = _reader(
        tmp_path, monkeypatch, rows, self_pid=11, parents={11: 10}, ports={11: [9101]},
    )

    data = reader.snapshot()
    dashboard = next(
        row for row in data["processes"]["roles"] if row["role"] == "dashboard"
    )

    assert dashboard["instance_count"] == 1
    assert dashboard["duplicate"] is False
    assert not any(
        issue["code"] == "RESIDUAL_DASHBOARD"
        for issue in data["diagnosis"]["issues"]
    )


def test_stale_pidfile_is_explicit(tmp_path, monkeypatch):
    reader, _ = _reader(tmp_path, monkeypatch, [])
    (tmp_path / ".run").mkdir()
    (tmp_path / ".run" / "trade_runner.pid").write_text("40404")

    row = reader.snapshot()["pidfiles"]["rows"][0]

    assert row["name"] == "trade_runner"
    assert row["status"] == "STALE"
    assert row["process_found"] is False


def test_process_without_pidfile_is_orphan(tmp_path, monkeypatch):
    rows = [(77, "/venv/python -m stockbot.app.runner", str(tmp_path), "02:00", "Tue Jul 21 07:00:00 2026")]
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
    rows = [(91, "/usr/bin/python3 -m stockbot.surface.dashboard.app", "/Users/ljm/CRYPTO_PROJECT", "01:00", "Tue Jul 21 08:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    processes = reader.snapshot()["processes"]

    assert sum(len(role["processes"]) for role in processes["roles"]) == 0
    assert processes["rejected"][0]["pid"] == 91
    assert processes["rejected"][0]["ownership"]["matched"] is False


def test_ops_api_response_schema(tmp_path, monkeypatch):
    _fake_ps(monkeypatch, [])
    from stockbot.surface.dashboard.app import create_app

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
    assert body["schema_version"] == "ops_status.v2"
    assert set(body) >= {
        "generated_at_utc", "processes", "pidfiles", "heartbeats", "runtime",
        "runner_boot", "launchd", "diagnosis",
    }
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
    rows = [(444, f"/usr/bin/rg stockbot.surface.dashboard.app {tmp_path}", str(tmp_path), "00:01", "Tue Jul 21 08:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)

    assert all(not role["processes"] for role in reader.snapshot()["processes"]["roles"])


def test_process_that_exits_after_scan_is_not_alive_or_pidfile_match(tmp_path, monkeypatch):
    from stockbot.surface.dashboard.ops_reader import OpsReader

    rows = [(555, "/venv/python -m stockbot.app.runner", str(tmp_path), "", "")]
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
    rows = [(666, "/venv/python -m stockbot.app.runner", str(tmp_path), "01:00", "Tue Jul 21 08:00:00 2026")]
    reader, _ = _reader(tmp_path, monkeypatch, rows)
    (tmp_path / ".run").mkdir()
    (tmp_path / ".run" / "unrelated.pid").write_text("666")

    data = reader.snapshot()["pidfiles"]

    assert data["rows"][0]["status"] == "UNSUPPORTED"
    assert [(r["role"], r["pid"]) for r in data["orphans"]] == [("trade_runner", 666)]


def test_argv_summary_masks_broad_secret_names():
    from stockbot.surface.dashboard.ops_reader import _argv_summary

    out = _argv_summary(
        "API_KEY=abc123 python -m stockbot.surface.dashboard.app --client-secret hush123 "
        "--access-token=tok123 --env-file /Users/ljm/STOCKBOT_V3/env/trade.env"
    )

    assert "abc123" not in out and "hush123" not in out and "tok123" not in out
    assert "/Users/ljm/STOCKBOT_V3/env/trade.env" in out


def test_per_pid_ps_failure_stays_unknown_and_does_not_count_duplicate(tmp_path, monkeypatch):
    from stockbot.surface.dashboard.ops_reader import OpsReader

    rows = [
        (700, "/venv/python -m stockbot.app.runner", str(tmp_path), "01:00", "Tue Jul 21 08:00:00 2026"),
        (701, "/venv/python -m stockbot.app.runner", str(tmp_path), "", ""),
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
    from stockbot.surface.dashboard.ops_reader import OpsReader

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
    from stockbot.surface.dashboard.ops_reader import OpsReader

    _fake_ps(monkeypatch, [])
    state = tmp_path / "state"
    state.mkdir()
    (state / "heartbeat_observe.json").write_text(json.dumps({
        "loop": "observe", "status": "running", "pid": 99999,
        "at_utc": "2026-06-17T00:00:00+00:00",
    }))

    data = OpsReader(tmp_path, state_dir=state, now_fn=lambda: NOW).snapshot()
    assert data["heartbeats"]["rows"][0]["expected"] is None


# ── SH-8.14-B: 가동 런타임(누가·언제부터·어떤 코드로) ────────────────────────────────
# 2026-07-22 실사고 회귀: 대시보드가 19시간 낡은 코드로 떠 있어 새 라우트가 404 였는데
# 화면 어디에도 그 사실이 없었다. 아래는 "재기동 필요"가 실제로 산출되는지의 고정 테스트다.


def _runtime_rows(reader) -> dict[str, dict]:
    return {row["role"]: row for row in reader.snapshot()["runtime"]["rows"]}


def test_parse_etime_covers_every_ps_format():
    from stockbot.surface.dashboard.ops_reader import _parse_etime

    assert _parse_etime("01:20") == 80.0                  # mm:ss
    assert _parse_etime("10:01:20") == 36080.0            # hh:mm:ss
    assert _parse_etime("2-10:01:20") == 208880.0         # dd-hh:mm:ss
    assert _parse_etime(" 01:20 ") == 80.0                # ps 는 우측 정렬 공백을 붙인다
    # 형식 미상은 0 으로 강등하지 않는다(0 이면 "방금 기동"이라는 거짓이 된다).
    assert _parse_etime("garbage") is None
    assert _parse_etime(None) is None


def test_dashboard_row_reports_own_pid_without_argv_matching(tmp_path):
    """자기 PID 는 os.getpid() 가 1차 출처다 — argv 모듈 대조로 '내가 내가 아니다'가 되면 안 된다.

    이 테스트 프로세스는 pytest 라 argv 에 ``-m dashboard.app`` 이 없다. 그래도 alive 여야 한다.
    """
    from stockbot.surface.dashboard.ops_reader import OpsReader

    state = tmp_path / "state"
    state.mkdir()
    row = _runtime_rows(OpsReader(tmp_path, state_dir=state))["dashboard"]

    assert row["pid"] == os.getpid()
    assert row["alive"] is True
    assert "os.getpid()" in row["pid_source"]
    assert row["started_at_utc"] is not None


def test_source_newer_than_boot_is_flagged_stale(tmp_path):
    """기동 이후 소스가 바뀌면 stale=True + 사유. 이것이 '재기동 필요' 화면 경고의 원천이다."""
    from stockbot.surface.dashboard.ops_reader import OpsReader

    state = tmp_path / "state"
    state.mkdir()
    (tmp_path / "stockbot" / "surface" / "dashboard").mkdir(parents=True)
    changed = tmp_path / "stockbot" / "surface" / "dashboard" / "app.py"
    changed.write_text("x = 1", encoding="utf-8")
    future = time.time() + 3600          # 이 프로세스 기동보다 확실히 나중
    os.utime(changed, (future, future))

    row = _runtime_rows(OpsReader(tmp_path, state_dir=state))["dashboard"]

    assert row["code"]["stale"] is True
    assert row["code"]["newest_file"] == "stockbot/surface/dashboard/app.py"
    assert "재기동" in row["code"]["stale_reason"]


def test_source_older_than_boot_is_not_stale(tmp_path):
    from stockbot.surface.dashboard.ops_reader import OpsReader

    state = tmp_path / "state"
    state.mkdir()
    (tmp_path / "stockbot" / "surface" / "dashboard").mkdir(parents=True)
    old = tmp_path / "stockbot" / "surface" / "dashboard" / "app.py"
    old.write_text("x = 1", encoding="utf-8")
    past = time.time() - 86400
    os.utime(old, (past, past))

    row = _runtime_rows(OpsReader(tmp_path, state_dir=state))["dashboard"]

    assert row["code"]["stale"] is False
    assert row["code"]["stale_reason"] is None


def test_missing_runner_pidfile_is_honest_not_silent(tmp_path):
    """런처 pidfile 이 없으면 ps 전역 스캔으로 추측하지 않고 미확인 + 사유로 남긴다."""
    from stockbot.surface.dashboard.ops_reader import OpsReader

    state = tmp_path / "state"
    state.mkdir()
    row = _runtime_rows(OpsReader(tmp_path, state_dir=state))["trade_runner"]

    assert row["pid"] is None
    assert row["alive"] is None
    assert "trade_runner.pid 없음" in row["reason"]
    assert row["code"]["stale"] is None            # 판정 불가를 '최신'으로 강등하지 않는다
    assert row["code"]["stale_reason"] is not None


def test_runner_pidfile_pointing_at_foreign_process_is_rejected(tmp_path, monkeypatch):
    """PID 가 살아있어도 argv 가 러너 모듈이 아니면 채택하지 않는다(PID 재사용·타 프로젝트 오인 방어)."""
    from stockbot.surface.dashboard.ops_reader import OpsReader

    state = tmp_path / "state"
    state.mkdir()
    run_dir = tmp_path / ".run"
    run_dir.mkdir()
    (run_dir / "trade_runner.pid").write_text("4321", encoding="utf-8")

    def fake(argv):
        if argv[:2] == ["/bin/ps", "-p"] and argv[-1] == "etime=,lstart=":
            return _cp("00:30 Tue Jul 21 08:00:00 2026\n")
        if argv[:2] == ["/bin/ps", "-p"] and argv[-1] == "command=":
            return _cp("/usr/bin/python -m some.other.project\n")
        return _cp(returncode=1)

    monkeypatch.setattr("stockbot.surface.dashboard.ops_reader._run_command", fake)
    row = _runtime_rows(OpsReader(tmp_path, state_dir=state))["trade_runner"]

    assert row["alive"] is False
    assert "PID 재사용" in row["reason"]
    assert row["started_at_utc"] is None


def test_api_ops_serves_runtime_pid_and_freshness(tmp_path):
    """라우트 계약: PID·기동시각·코드 신선도가 실제로 /api/ops 응답에 실려 나온다."""
    from stockbot.surface.dashboard.app import create_app

    state = tmp_path / "state"
    logs = tmp_path / "logs"
    state.mkdir()
    logs.mkdir()
    (tmp_path / "stockbot" / "surface" / "dashboard").mkdir(parents=True)
    source = tmp_path / "stockbot" / "surface" / "dashboard" / "app.py"
    source.write_text("x = 1", encoding="utf-8")
    # 이 테스트 프로세스(pytest)는 이미 돌고 있으므로, 방금 쓴 파일은 기동보다 **나중**이다.
    # 신선도 계약을 그대로 검증하려면 소스 시각을 명시적으로 기동 이전으로 놓아야 한다.
    past = time.time() - 86400
    os.utime(source, (past, past))
    app = create_app(
        state, logs, surface_snapshot_path=tmp_path / "surface.json", ops_root=tmp_path,
    )

    runtime = TestClient(app).get("/api/ops").json()["runtime"]
    rows = {row["role"]: row for row in runtime["rows"]}

    assert runtime["available"] is True
    assert {"dashboard", "analysis_worker", "trade_runner"} == set(rows)
    dash = rows["dashboard"]
    assert dash["pid"] == os.getpid()          # 대시보드 자기 PID 가 화면까지 나간다
    assert dash["started_at_utc"] is not None
    assert dash["code"]["stale"] is False      # 방금 만든 소스 < 프로세스 기동
    for row in rows.values():                  # 모든 행이 신선도 계약을 갖는다
        assert {"stale", "stale_reason", "newest_file", "newest_mtime_utc"} <= set(row["code"])


# ── W9 러너 워치독 구획(관측 전용) ────────────────────────────────────────────
# 러너가 죽어 있을 때도 읽혀야 하는 축이라 러너 스냅샷이 아니라 **워커가 observe 루트에 직접 쓴**
# 파일 3개를 읽는다: 매 주기 스탬프 · 사건 원장 마지막 행 · breaker 회계.


def _watchdog_reader(tmp_path: Path, monkeypatch):
    from stockbot.surface.dashboard.ops_reader import OpsReader

    _fake_ps(monkeypatch, [])
    state, observe = tmp_path / "state", tmp_path / "observe"
    state.mkdir()
    observe.mkdir()
    return OpsReader(
        tmp_path, state_dir=state, observe_dir=observe, now_fn=lambda: NOW
    ), state, observe


def test_runner_watchdog_reads_the_refresh_stamp_ledger_and_breaker(tmp_path, monkeypatch):
    """세 파일이 각각 다른 질문에 답한다 — 점검 시각(스탬프)·마지막 사건(원장)·재기동 회계(breaker)."""
    reader, state, observe = _watchdog_reader(tmp_path, monkeypatch)
    (observe / "runner_watchdog_refresh.json").write_text(json.dumps({
        "schema_version": "runner_watchdog_refresh.v1",
        "checked_at_utc": "2026-07-21T00:00:00+00:00", "at_utc": "2026-07-21T00:00:00+00:00",
        "action": "healthy", "reason": "runner alive", "window": "KR",
        "runner_alive": True, "heartbeat_age_sec": 12.5, "check_interval_sec": 300.0,
    }), encoding="utf-8")
    (observe / "runner_watchdog.jsonl").write_text(
        json.dumps({"at_utc": "2026-07-20T10:00:00+00:00", "action": "start",
                    "reason": "dead runtime restart attempted"}) + "\n"
        + json.dumps({"at_utc": "2026-07-20T23:00:00+00:00", "action": "healthy",
                      "reason": "runner alive"}) + "\n",
        encoding="utf-8",
    )
    (state / "runtime_watchdog.json").write_text(json.dumps({
        "schema": "runtime_watchdog.v1",
        "attempts": ["2026-07-20T10:00:00+00:00", "2026-07-20T10:20:00+00:00"],
        "halted": False, "last_result": "restarted",
        "updated_at_utc": "2026-07-20T10:20:00+00:00",
    }), encoding="utf-8")

    w = reader.snapshot()["runner_watchdog"]

    assert w["available"] is True and w["source"] == "refresh_stamp"
    assert w["last_check_at"] == "2026-07-21T00:00:00+00:00"
    assert w["verdict"] == "healthy" and w["reason"] == "runner alive"
    assert w["window"] == "KR" and w["runner_alive"] is True
    assert w["heartbeat_age_sec"] == 12.5 and w["check_interval_sec"] == 300.0
    # 원장은 **마지막 행**만 읽는다(사건 시각은 점검 시각과 다른 축이라 따로 낸다).
    assert w["last_event_at"] == "2026-07-20T23:00:00+00:00"
    assert w["breaker"] == {
        "halted": False, "attempts_in_window": 2, "last_result": "restarted",
        "updated_at_utc": "2026-07-20T10:20:00+00:00", "blank_reason": None,
    }
    assert w["blank_reason"] is None and w["errors"] == []


def test_runner_watchdog_absent_files_are_a_reason_not_a_healthy_zero(tmp_path, monkeypatch):
    """슬롯 미가동은 "정상"이 아니다 — available=False + 사유. breaker 부재도 사유를 갖는다."""
    reader, _state, _observe = _watchdog_reader(tmp_path, monkeypatch)

    w = reader.snapshot()["runner_watchdog"]

    assert w["available"] is False and w["verdict"] is None and w["last_check_at"] is None
    assert w["blank_reason"] == "워커 watchdog 슬롯 미가동 또는 첫 검사 전"
    assert w["breaker"]["halted"] is None and w["breaker"]["blank_reason"]


def test_runner_watchdog_falls_back_to_the_event_ledger_and_says_so(tmp_path, monkeypatch):
    """스탬프가 없으면 원장 마지막 행으로 내려가되 그 값이 '마지막 사건'임을 source 로 밝힌다."""
    reader, _state, observe = _watchdog_reader(tmp_path, monkeypatch)
    (observe / "runner_watchdog.jsonl").write_text(
        json.dumps({"at_utc": "2026-07-20T23:00:00+00:00", "action": "halted",
                    "reason": "restart breaker open (3/3 in window)"}) + "\n",
        encoding="utf-8",
    )

    w = reader.snapshot()["runner_watchdog"]

    assert w["source"] == "event_ledger" and w["verdict"] == "halted"
    assert w["last_check_at"] == "2026-07-20T23:00:00+00:00"
    assert w["check_interval_sec"] is None      # 스탬프가 없으면 주기를 지어내지 않는다


def test_runner_watchdog_corrupt_files_surface_as_errors(tmp_path, monkeypatch):
    """손상은 부재와 다르다 — 조용히 빈 값으로 강등하지 않고 파일별 사유를 낸다."""
    reader, state, observe = _watchdog_reader(tmp_path, monkeypatch)
    (observe / "runner_watchdog_refresh.json").write_text("{oops", encoding="utf-8")
    (observe / "runner_watchdog.jsonl").write_text("{not json\n", encoding="utf-8")
    (state / "runtime_watchdog.json").write_text("[]", encoding="utf-8")

    w = reader.snapshot()["runner_watchdog"]

    assert w["available"] is False
    assert len(w["errors"]) == 3
    assert any("runner_watchdog_refresh.json" in e for e in w["errors"])
    assert any("runner_watchdog.jsonl" in e for e in w["errors"])
    assert any("runtime_watchdog.json" in e for e in w["errors"])
    assert w["blank_reason"] and "미가동" not in w["blank_reason"]


def test_runner_watchdog_non_finite_heartbeat_age_never_reaches_json(tmp_path, monkeypatch):
    """NaN 이 그대로 나가면 JSONResponse(allow_nan=False)가 /api/ops 전체를 500 으로 만든다."""
    reader, _state, observe = _watchdog_reader(tmp_path, monkeypatch)
    (observe / "runner_watchdog_refresh.json").write_text(
        '{"checked_at_utc": "2026-07-21T00:00:00+00:00", "action": "healthy",'
        ' "reason": "ok", "heartbeat_age_sec": NaN}',
        encoding="utf-8",
    )

    w = reader.snapshot()["runner_watchdog"]

    assert w["heartbeat_age_sec"] is None
    json.dumps(w, allow_nan=False)
