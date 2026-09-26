"""STOCK DESK 런처의 러너 기동 결정 로직(2026-08-03 대표님 개정 지시 반영).

지시: "앱 켜면 그냥 자동매매 배선 없이 그냥 나머지 기능들만 돌아가면서 내가 자동매매 앱에서 on
누르면 그제서야 자동매매 시작하게 하라고 섀도우로." → **앱 기동(`--ensure`)은 러너를 띄우지
않는다.** 러너 수명은 데스크 화면 토글(`POST /api/control/bot`)이 소유한다.

구 2026-08-01 동작(앱 기동 = 데이터 봇 자동 기동)은 `--with-runner` 명시 opt-in 으로 보존했고,
켤 때의 계약은 그대로다: ①러너가 죽어 있으면 공식 런처에 기동 위임 ②이미 살아 있으면 절대 두 번
띄우지 않음 ③신규 진입은 기본 잠금.

이 테스트는 **프로세스를 하나도 띄우지 않는다** — 생사 조회·기동 위임은 전부 주입/차단하고,
결정 로직과 파일 계약만 검증한다. 실기동 확인은 사람이 한다.
"""
from __future__ import annotations

import importlib.util
import json
import os
import sys
from pathlib import Path

import pytest

_REPO_ROOT = Path(__file__).resolve().parents[2]
_LAUNCHER = _REPO_ROOT / "scripts" / "ops" / "stock_desk.py"


def _load_launcher():
    spec = importlib.util.spec_from_file_location("stock_desk_launcher_under_test", _LAUNCHER)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


@pytest.fixture(scope="module")
def desk():
    return _load_launcher()


@pytest.fixture(autouse=True)
def _no_real_processes(monkeypatch, desk):
    """어떤 테스트도 실제 프로세스를 띄우거나 조회하지 못하게 봉인(회귀 시 즉시 red)."""
    def _boom(*args, **kwargs):  # pragma: no cover - 실행되면 그 자체가 실패
        raise AssertionError(f"test spawned a real process: {args!r}")

    monkeypatch.setattr(desk.subprocess, "Popen", _boom)
    monkeypatch.setattr(desk.subprocess, "run", _boom)
    # 실제 data/state 의 Rust 권한 산출물 유무가 테스트 결과를 바꾸지 않게 기본 = legacy 권한.
    monkeypatch.setattr(desk, "_legacy_retired", lambda: (False, ""))
    monkeypatch.setattr(
        desk, "_dashboard_runtime_status_impl", desk._dashboard_runtime_status, raising=False,
    )
    monkeypatch.setattr(
        desk,
        "_dashboard_runtime_status",
        lambda _port: desk.DashboardRuntimeStatus(123, False, True),
    )


# ── 결정 테이블(순수 판정) ─────────────────────────────────────────────────────
@pytest.mark.parametrize(
    ("enabled", "alive", "env_ok", "pause_locked", "expected_attr"),
    [
        (False, False, True, True, "_RUNNER_SKIP_DISABLED"),   # 기본(러너 미기동)이 최우선
        (False, True, True, True, "_RUNNER_SKIP_DISABLED"),
        (True, True, True, True, "_RUNNER_ALIVE"),             # 이중 기동 금지
        (True, True, False, False, "_RUNNER_ALIVE"),           # 살아있으면 다른 사유보다 앞선다
        (True, False, False, True, "_RUNNER_SKIP_NO_ENV"),     # 자격증명 부재 = 러너만 skip
        (True, False, True, False, "_RUNNER_SKIP_NO_PAUSE_LOCK"),  # 잠금 못 걸면 기동 안 함
        (True, False, True, True, "_RUNNER_START"),
    ],
)
def test_runner_decision_table(desk, enabled, alive, env_ok, pause_locked, expected_attr):
    decision = desk.decide_runner_action(
        runner_enabled=enabled, runner_alive=alive,
        trade_env_exists=env_ok, pause_default_locked=pause_locked,
    )
    assert decision.action == getattr(desk, expected_attr)


def test_only_start_decision_is_not_a_problem_and_skips_are_reported(desk):
    start = desk.decide_runner_action(
        runner_enabled=True, runner_alive=False, trade_env_exists=True, pause_default_locked=True)
    no_env = desk.decide_runner_action(
        runner_enabled=True, runner_alive=False, trade_env_exists=False, pause_default_locked=True)
    no_lock = desk.decide_runner_action(
        runner_enabled=True, runner_alive=False, trade_env_exists=True, pause_default_locked=False)
    assert not start.problem and desk._RUNNER_LAUNCHER in start.message
    assert no_env.problem and no_lock.problem  # 조용한 실패 금지 — 사유를 stderr 로 낸다


# ── 러너 생사 판정(공식 런처와 동일 2단 기준) ────────────────────────────────────
def test_read_pid_rejects_missing_garbage_and_nonpositive(desk, tmp_path):
    assert desk.read_pid(tmp_path / "absent.pid") is None
    garbage = tmp_path / "garbage.pid"
    garbage.write_text("not-a-pid\n", encoding="utf-8")
    assert desk.read_pid(garbage) is None
    zero = tmp_path / "zero.pid"
    zero.write_text("0", encoding="utf-8")
    assert desk.read_pid(zero) is None
    ok = tmp_path / "ok.pid"
    ok.write_text(" 4321 \n", encoding="utf-8")
    assert desk.read_pid(ok) == 4321


def test_command_is_runner_requires_the_runner_module_token(desk):
    assert desk.command_is_runner("/x/python -m stockbot.app.runner --env-file /e/trade.env")
    assert not desk.command_is_runner("/x/python -m stockbot.surface.dashboard.app")
    assert not desk.command_is_runner(None)
    assert not desk.command_is_runner("")


def test_runner_alive_accepts_live_pidfile_without_pgrep(desk, tmp_path):
    pidfile = tmp_path / "trade_runner.pid"
    pidfile.write_text("1234", encoding="utf-8")
    pgrep_calls = []
    alive = desk.runner_alive(
        pidfile, tmp_path / "trade.env",
        ps_lookup=lambda pid: f"python -m {desk._RUNNER_MODULE} --env-file /e" if pid == 1234 else None,
        pgrep_lookup=lambda env: pgrep_calls.append(env) or True,
    )
    assert alive is True
    assert pgrep_calls == []  # pidfile 로 확정되면 2차 조회를 하지 않는다


def test_runner_alive_rejects_reused_pid_then_falls_back_to_pgrep(desk, tmp_path):
    pidfile = tmp_path / "trade_runner.pid"
    pidfile.write_text("1234", encoding="utf-8")
    # PID 는 살아있지만 다른 프로그램(PID 재사용) → 러너 아님 → pgrep 2차 확인
    assert desk.runner_alive(
        pidfile, tmp_path / "trade.env",
        ps_lookup=lambda pid: "/usr/bin/vim notes.txt",
        pgrep_lookup=lambda env: False,
    ) is False
    assert desk.runner_alive(
        pidfile, tmp_path / "trade.env",
        ps_lookup=lambda pid: "/usr/bin/vim notes.txt",
        pgrep_lookup=lambda env: True,
    ) is True


def test_runner_alive_without_pidfile_still_detects_a_running_runner(desk, tmp_path):
    """PID 원장이 유실돼도 프로세스가 살아있으면 no-op — 이중 기동은 어떤 경우에도 금지."""
    seen = []
    assert desk.runner_alive(
        tmp_path / "absent.pid", tmp_path / "trade.env",
        ps_lookup=lambda pid: pytest.fail("dead pidfile must not be probed"),
        pgrep_lookup=lambda env: seen.append(env) or True,
    ) is True
    assert seen == [tmp_path / "trade.env"]


# ── entry_pause 기본 OFF(최초 생성만·기존 보존) ──────────────────────────────────
def test_entry_pause_default_is_created_locked_when_absent(desk, tmp_path):
    path = tmp_path / "state" / "entry_pause.json"
    assert desk.ensure_entry_pause_default(path, now_iso="2026-08-01T00:00:00+00:00") == "created"
    payload = json.loads(path.read_text(encoding="utf-8"))
    assert payload == {
        "active": True,  # 신규 진입 잠금 = 자동매매 OFF
        "reason": "auto: app-start default OFF",
        "at": "2026-08-01T00:00:00+00:00",
    }
    assert not list(path.parent.glob("*.tmp"))  # 임시파일 잔여 0


def test_entry_pause_existing_operator_choice_is_never_touched(desk, tmp_path):
    """운영자가 켜둔 ON(active=false)을 앱 재실행이 끄면 안 된다 — 마지막 선택 보존."""
    path = tmp_path / "entry_pause.json"
    original = '{\n  "active": false,\n  "reason": "operator:dashboard",\n  "at": "x"\n}\n'
    path.write_text(original, encoding="utf-8")
    assert desk.ensure_entry_pause_default(path) == "preserved"
    assert path.read_text(encoding="utf-8") == original


def test_entry_pause_corrupt_file_is_preserved_not_overwritten(desk, tmp_path):
    """손상 파일도 '존재'다. 리더가 보수적으로 정지로 읽고 화면에 드러내는 게 계약이라 덮지 않는다."""
    path = tmp_path / "entry_pause.json"
    path.write_text("{not json", encoding="utf-8")
    assert desk.ensure_entry_pause_default(path) == "preserved"
    assert path.read_text(encoding="utf-8") == "{not json"


def test_entry_pause_creation_is_race_free_even_if_the_existence_check_misses(
    desk, tmp_path, monkeypatch,
):
    """경합 시나리오: 존재 확인 직후 대시보드 토글이 파일을 만든 경우(=확인이 False 로 보이는 경우)
    에도 배타 생성이 기존 파일을 덮지 않는다 — 빠른 확인이 아니라 생성 방식이 진짜 보호막이다."""
    path = tmp_path / "entry_pause.json"
    path.write_text('{"active": false}', encoding="utf-8")
    monkeypatch.setattr(Path, "exists", lambda self: False)
    assert desk.ensure_entry_pause_default(path) == "preserved"
    assert path.read_text(encoding="utf-8") == '{"active": false}'
    assert not list(tmp_path.glob("*.tmp"))


def test_entry_pause_default_is_idempotent(desk, tmp_path):
    path = tmp_path / "entry_pause.json"
    assert desk.ensure_entry_pause_default(path, now_iso="2026-08-01T00:00:00+00:00") == "created"
    first = path.read_text(encoding="utf-8")
    assert desk.ensure_entry_pause_default(path, now_iso="2026-08-01T09:99:99+00:00") == "preserved"
    assert path.read_text(encoding="utf-8") == first


# ── 보장 기동 흐름(부작용 주입 — 프로세스 0) ──────────────────────────────────────
@pytest.fixture
def runner_harness(monkeypatch, desk, tmp_path):
    """`_ensure_runner` 를 tmp 저장소 위에서 돌리기 위한 배선(생사 조회·기동 위임 주입)."""
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "_RUNNER_PIDFILE", tmp_path / ".run" / "trade_runner.pid")
    monkeypatch.setattr(desk, "_RUNNER_ENSURE_LOG", tmp_path / "runner_ensure.log")  # 저장소 미접촉
    trade_env = tmp_path / "env" / "trade.env"
    monkeypatch.setattr(desk, "_trade_env", lambda: trade_env)
    delegated: list[Path] = []
    monkeypatch.setattr(desk, "delegate_runner_start", lambda env: delegated.append(env))
    state = {"alive": False}
    monkeypatch.setattr(desk, "runner_alive", lambda pidfile, env, **kw: state["alive"])
    return {
        "trade_env": trade_env,
        "delegated": delegated,
        "state": state,
        "pause": tmp_path / "data" / "state" / "entry_pause.json",
    }


def _write_trade_env(path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("# fixture — 값 없음\n", encoding="utf-8")


def test_ensure_runner_starts_the_runner_and_locks_entries_first(desk, runner_harness):
    _write_trade_env(runner_harness["trade_env"])
    decision = desk._ensure_runner(enabled=True)
    assert decision.action == desk._RUNNER_START
    assert runner_harness["delegated"] == [runner_harness["trade_env"]]
    payload = json.loads(runner_harness["pause"].read_text(encoding="utf-8"))
    assert payload["active"] is True and payload["reason"] == "auto: app-start default OFF"


def test_ensure_runner_is_a_noop_when_the_runner_is_already_running(desk, runner_harness):
    _write_trade_env(runner_harness["trade_env"])
    runner_harness["state"]["alive"] = True
    decision = desk._ensure_runner(enabled=True)
    assert decision.action == desk._RUNNER_ALIVE
    assert runner_harness["delegated"] == []


def test_ensure_runner_skips_gracefully_without_trade_env(desk, runner_harness, capsys):
    decision = desk._ensure_runner(enabled=True)
    assert decision.action == desk._RUNNER_SKIP_NO_ENV
    assert runner_harness["delegated"] == []
    assert "trade env" in capsys.readouterr().err  # 조용히 넘어가지 않는다
    # 앱(.app)에서는 stdout/stderr 가 보이지 않으므로 사유가 durable 로그에도 남아야 한다.
    assert desk._RUNNER_SKIP_NO_ENV in desk._RUNNER_ENSURE_LOG.read_text(encoding="utf-8")


def test_ensure_runner_does_not_start_when_the_entry_lock_cannot_be_written(
    desk, runner_harness, monkeypatch,
):
    _write_trade_env(runner_harness["trade_env"])
    monkeypatch.setattr(desk, "ensure_entry_pause_default", lambda *a, **k: (_ for _ in ()).throw(
        OSError("read-only state dir")))
    decision = desk._ensure_runner(enabled=True)
    assert decision.action == desk._RUNNER_SKIP_NO_PAUSE_LOCK
    assert runner_harness["delegated"] == []


def test_default_run_touches_neither_the_runner_nor_the_pause_file(desk, runner_harness):
    """기본 경로(러너 비활성)는 봇을 띄우지도, 진입 스위치를 만지지도 않는다 — 앱 기동은 순수하게
    데스크만 올린다(owner 2026-08-03). 진입 스위치의 소유자는 화면 토글 하나뿐이다."""
    _write_trade_env(runner_harness["trade_env"])
    decision = desk._ensure_runner(enabled=False)
    assert decision.action == desk._RUNNER_SKIP_DISABLED
    assert runner_harness["delegated"] == []
    assert not runner_harness["pause"].exists()


def test_ensure_runner_preserves_an_existing_pause_state_on_app_restart(desk, runner_harness):
    """앱 재실행이 운영자의 ON 을 끄지 않는다(진입 잠금은 최초 부재일 때만 생성)."""
    _write_trade_env(runner_harness["trade_env"])
    runner_harness["pause"].parent.mkdir(parents=True, exist_ok=True)
    runner_harness["pause"].write_text('{"active": false, "reason": "operator"}', encoding="utf-8")
    assert desk._ensure_runner(enabled=True).action == desk._RUNNER_START
    assert json.loads(runner_harness["pause"].read_text(encoding="utf-8"))["active"] is False


# ── 위임 형태(공식 런처 1곳·표면 미기동·주문 env 무접촉) ────────────────────────────
def test_delegation_calls_the_official_launcher_without_touching_order_env(
    desk, monkeypatch, tmp_path,
):
    monkeypatch.setattr(desk, "_RUNNER_ENSURE_LOG", tmp_path / "runner_ensure.log")
    captured = {}

    def _fake_spawn(argv, **kwargs):
        captured["argv"] = argv
        captured["kwargs"] = kwargs
        return object()

    monkeypatch.setattr(desk, "spawn_detached", _fake_spawn)
    desk.delegate_runner_start(tmp_path / "env" / "trade.env")

    # cross-platform: python + scripts/restart_bot.py start (venv interpreter resolved at runtime)
    assert len(captured["argv"]) == 3
    assert captured["argv"][1].endswith("restart_bot.py") or "restart_bot.py" in captured["argv"][1]
    assert captured["argv"][2] == "start"
    # 위임이 손대는 env 는 정확히 2개(경로 지정 + 표면 미기동)다. 주문 개방·모드·계좌 키는
    # operator 소유(env/trade.env)이며 이 경로가 만들지도 바꾸지도 않는다.
    env = captured["kwargs"]["env"]
    mutated = {k: v for k, v in env.items() if os.environ.get(k) != v}
    assert mutated == {
        "TRADE_ENV": str(tmp_path / "env" / "trade.env"),
        "DISCORD_ENV": os.devnull,
    }


def test_app_entry_path_does_not_start_the_runner_by_default(desk, monkeypatch):
    """앱이 부르는 `--ensure` 기본 경로는 러너 기동을 **비활성**으로 배선한다(owner 2026-08-03).

    데스크 서버·분석 워커는 그대로 보장하고, 러너 스위치만 꺼진 채로 전달되는지 고정한다 —
    이 인자가 True 로 되돌아가면 앱 실행이 다시 봇을 띄운다(지시 위반)."""
    monkeypatch.setattr(desk, "_is_listening", lambda port, timeout=0.4: True)
    worker_calls = []
    monkeypatch.setattr(desk, "_ensure_worker", lambda force=False: worker_calls.append(True) or True)
    monkeypatch.setattr(desk, "_ensure_toss_poller", lambda: True)
    monkeypatch.setattr(desk, "_ensure_toss_consumer", lambda: True)
    seen = []
    monkeypatch.setattr(desk, "_ensure_runner", lambda *, enabled: seen.append(enabled))
    assert desk.ensure(9101) == 0
    assert desk.ensure(9101, with_runner=True) == 0
    assert seen == [False, True]
    assert worker_calls == [True, True]  # 분석 워커는 두 경로 모두에서 계속 보장된다


def test_ensure_restarts_only_a_self_reported_stale_dashboard(desk, monkeypatch):
    listening = iter((True, False))
    monkeypatch.setattr(desk, "_is_listening", lambda *a, **k: next(listening, True))
    status = desk.DashboardRuntimeStatus(321, True, True, "기동 후 소스 변경")
    monkeypatch.setattr(desk, "_dashboard_runtime_status", lambda _port: status)
    stopped = []
    monkeypatch.setattr(
        desk, "_stop_stale_dashboard", lambda value, port, force=False: stopped.append((value, port)) or True,
    )
    started = []
    monkeypatch.setattr(desk, "_start_detached", lambda port: started.append(port))
    monkeypatch.setattr(desk, "_wait_ready", lambda port: True)
    monkeypatch.setattr(desk, "_ensure_worker", lambda force=False: True)
    monkeypatch.setattr(desk, "_ensure_toss_poller", lambda: True)
    monkeypatch.setattr(desk, "_ensure_toss_consumer", lambda: True)
    monkeypatch.setattr(desk, "_ensure_runner", lambda *, enabled: None)

    assert desk.ensure(9101) == 0
    assert stopped == [(status, 9101)]
    assert started == [9101]


def test_restart_flag_replaces_a_fresh_dashboard_and_worker_but_never_a_foreign_one(
    desk, monkeypatch,
):
    """R1(SB-4 후속): ``--restart`` 는 staleness 무관 강제 교체다 — env/설정 변경은 소스 mtime 에
    안 잡혀 ``--ensure`` 가 no-op 이 되기 때문. 단 신원 게이트(owned_root)는 그대로라, 소유권
    미확인 프로세스는 force 로도 신호를 받지 않는다."""
    listening = iter((True, False))
    monkeypatch.setattr(desk, "_is_listening", lambda *a, **k: next(listening, True))
    fresh = desk.DashboardRuntimeStatus(321, False, True, None)  # stale=False — 코드는 최신
    monkeypatch.setattr(desk, "_dashboard_runtime_status", lambda _port: fresh)
    stopped = []
    monkeypatch.setattr(
        desk, "_stop_stale_dashboard",
        lambda value, port, force=False: stopped.append((value, port, force)) or True,
    )
    started = []
    monkeypatch.setattr(desk, "_start_detached", lambda port: started.append(port))
    monkeypatch.setattr(desk, "_wait_ready", lambda port: True)
    worker_forces = []
    monkeypatch.setattr(desk, "_ensure_worker",
                        lambda force=False: worker_forces.append(force) or True)
    monkeypatch.setattr(desk, "_ensure_toss_poller", lambda: True)
    monkeypatch.setattr(desk, "_ensure_toss_consumer", lambda: True)
    runner_seen = []
    monkeypatch.setattr(desk, "_ensure_runner", lambda *, enabled: runner_seen.append(enabled))

    assert desk.ensure(9101, force_restart=True) == 0
    assert stopped == [(fresh, 9101, True)]   # stale=False 인데도 force 로 교체
    assert started == [9101]
    assert worker_forces == [True]            # 분석 워커도 강제 교체 경로
    assert runner_seen == [False]             # 러너 무접촉(--restart 가 러너를 켜지 않는다)


def test_force_stop_never_signals_a_foreign_or_unowned_process(desk):
    """신원 게이트는 force 로도 안 풀린다 — 소유권 미확인이면 stop 후보 자체가 아니다."""
    foreign = desk.DashboardRuntimeStatus(None, None, False, "소유권 미확인")
    assert desk._stop_stale_dashboard(foreign, 9101, force=True) is False
    foreign_worker = desk.WorkerRuntimeStatus(True, (99,), None, False, "소유권 미확인")
    assert desk._stop_stale_worker(foreign_worker, force=True) is False


def test_dashboard_runtime_status_does_not_depend_on_slow_ops_endpoint(
    desk, monkeypatch, tmp_path,
):
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    calls = []

    def local_json(_port, path):
        calls.append(path)
        if path == "/api/dev/status":
            return {"root": str(tmp_path)}
        raise AssertionError("slow /api/ops must not gate restart")

    monkeypatch.setattr(desk, "_local_json", local_json)
    monkeypatch.setattr(desk, "_dashboard_listener_pids", lambda _port: (4321,))
    monkeypatch.setattr(
        desk, "process_started_at_utc", lambda _pid: "2026-08-13T01:00:00+00:00",
    )
    monkeypatch.setattr(
        desk,
        "_newest_dashboard_source",
        lambda: (2_000_000_000.0, "stockbot/analysis/company_decision_packet.py"),
    )

    status = desk._dashboard_runtime_status_impl(9101)

    assert calls == ["/api/dev/status"]
    assert status.pid == 4321 and status.owned_root is True and status.stale is True
    assert "company_decision_packet.py" in status.reason


def test_dashboard_listener_pid_requires_exact_port_command_and_checkout(
    desk, monkeypatch, tmp_path,
):
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "pids_with_token", lambda _token: [11, 22, 33, 44])
    monkeypatch.setattr(
        desk, "_process_cwd",
        lambda pid: tmp_path.resolve() if pid != 44 else (tmp_path / "foreign").resolve(),
    )
    monkeypatch.setattr(
        desk,
        "process_cmdline",
        lambda pid: "python -m stockbot.surface.dashboard.app" if pid != 33 else "python other.py",
    )
    monkeypatch.setattr(
        desk, "_process_listen_ports", lambda pid: (9101,) if pid in {11, 33, 44} else (9200,),
    )

    assert desk._dashboard_listener_pids(9101) == (11,)


def test_unknown_or_foreign_dashboard_is_never_signalled(desk, monkeypatch):
    foreign = desk.DashboardRuntimeStatus(None, None, False, "소유권 미확인")
    monkeypatch.setattr(desk, "_dashboard_runtime_status", lambda _port: foreign)
    monkeypatch.setattr(desk, "_is_listening", lambda *a, **k: True)
    monkeypatch.setattr(
        desk, "_stop_stale_dashboard",
        lambda *a, **k: (_ for _ in ()).throw(AssertionError("foreign process signalled")),
    )
    monkeypatch.setattr(desk, "_ensure_worker", lambda force=False: True)
    monkeypatch.setattr(desk, "_ensure_toss_poller", lambda: True)
    monkeypatch.setattr(desk, "_ensure_toss_consumer", lambda: True)
    monkeypatch.setattr(desk, "_ensure_runner", lambda *, enabled: None)

    assert desk.ensure(9101) == 0


def test_worker_immediate_death_is_reported_as_ensure_failure(desk, monkeypatch, tmp_path, capsys):
    # 로그 소유가 워커로 넘어간 뒤(회전 핸들러), 기동 직후 죽은 흔적이 남는 자리는 spawn 로그다.
    spawn_log = tmp_path / "worker.spawn.log"
    spawn_log.write_text("Traceback: startup failed — probe\n", encoding="utf-8")
    monkeypatch.setattr(desk, "_worker_running", lambda: False)
    monkeypatch.setattr(desk, "_WORKER_SPAWN_LOG", spawn_log)
    monkeypatch.setattr(desk, "_WORKER_LOG", tmp_path / "worker.log")
    monkeypatch.setattr(desk, "_TRADE_ENV", tmp_path / "missing.env")
    monkeypatch.setattr(desk, "_WORKER_HEALTH_WAIT_S", 0.0)
    monkeypatch.setattr(desk.time, "sleep", lambda _seconds: None)
    dead = type("DeadProcess", (), {"returncode": 1, "poll": lambda self: 1})()
    monkeypatch.setattr(desk, "spawn_detached", lambda *args, **kwargs: dead)

    assert desk._ensure_worker() is False
    error = capsys.readouterr().err
    assert "exited during startup" in error
    assert "startup failed — probe" in error


def test_worker_runtime_status_marks_code_changed_after_boot_as_stale(
    desk, monkeypatch, tmp_path,
):
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "pids_with_token", lambda _token: [4321])
    monkeypatch.setattr(desk, "_process_cwd", lambda _pid: tmp_path.resolve())
    monkeypatch.setattr(
        desk, "process_started_at_utc", lambda _pid: "2026-08-13T01:00:00+00:00",
    )
    monkeypatch.setattr(
        desk, "_newest_worker_source", lambda: (2_000_000_000.0, "stockbot/analysis/quote_poll.py"),
    )

    status = desk._worker_runtime_status()

    assert status.running is True and status.owned_root is True
    assert status.pids == (4321,) and status.stale is True
    assert "quote_poll.py" in status.reason


def test_worker_detection_accepts_windows_native_path_separators(desk, monkeypatch):
    seen = []

    def contains(token):
        seen.append(token)
        return token == r"scripts\ops\stock_analysis_worker.py"

    monkeypatch.setattr(desk, "any_cmdline_contains", contains)

    assert desk._worker_running() is True
    assert "scripts/ops/stock_analysis_worker.py" in seen
    assert r"scripts\ops\stock_analysis_worker.py" in seen


def test_worker_from_another_checkout_is_never_signalled(desk, monkeypatch, tmp_path):
    foreign = desk.WorkerRuntimeStatus(
        True, (4321,), True, False, "다른 저장소이거나 소유권 미확인",
    )
    monkeypatch.setattr(
        desk, "terminate_pid",
        lambda *a, **k: pytest.fail("foreign worker must not be signalled"),
    )

    assert desk._stop_stale_worker(foreign) is False


def test_ensure_worker_replaces_only_a_proven_stale_worker(
    desk, monkeypatch, tmp_path,
):
    worker_log = tmp_path / "worker.log"
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "_WORKER_LOG", worker_log)
    monkeypatch.setattr(desk, "_WORKER_SPAWN_LOG", tmp_path / "worker.spawn.log")
    monkeypatch.setattr(desk, "_TRADE_ENV", tmp_path / "missing.env")
    monkeypatch.setattr(desk, "_WORKER_HEALTH_WAIT_S", 0.0)
    monkeypatch.setattr(desk.time, "sleep", lambda _seconds: None)
    monkeypatch.setattr(desk, "_worker_running", lambda: True)
    stale = desk.WorkerRuntimeStatus(True, (4321,), True, True, "source changed")
    monkeypatch.setattr(desk, "_worker_runtime_status", lambda: stale)
    stopped = []
    monkeypatch.setattr(
        desk, "_stop_stale_worker", lambda value, force=False: stopped.append(value) or True,
    )
    captured = {}
    alive = type("AliveProcess", (), {"returncode": None, "poll": lambda self: None})()

    def _spawn(argv, **kwargs):
        captured["argv"] = argv
        captured["kwargs"] = kwargs
        return alive

    monkeypatch.setattr(desk, "spawn_detached", _spawn)

    assert desk._ensure_worker() is True
    assert stopped == [stale]
    assert Path(captured["argv"][1]).is_absolute()
    assert captured["argv"][1].replace("\\", "/").endswith(
        "scripts/ops/stock_analysis_worker.py"
    )


def test_toss_poller_runtime_status_marks_sync_producer_change_as_stale(
    desk, monkeypatch, tmp_path,
):
    """폴러의 신선도 기준 = **폴러가 실제로 import 하는 것**(동기화 producer·마커 계약).

    표면 writer 는 2026-09-23 분리로 폴러 프로세스에서 빠졌다 — 그쪽 변경은 아래 소비자 가드가
    잡는다. 기준이 어긋나면 "코드는 바뀌었는데 프로세스는 옛 코드"가 조용히 유지된다.
    """
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "pids_with_token", lambda _token: [9876])
    monkeypatch.setattr(desk, "_process_cwd", lambda _pid: tmp_path.resolve())
    monkeypatch.setattr(
        desk, "process_started_at_utc", lambda _pid: "2026-08-20T01:00:00+00:00",
    )
    monkeypatch.setattr(
        desk,
        "_newest_toss_poller_source",
        lambda: (2_000_000_000.0, "scripts/sync_toss_positions.py"),
    )

    status = desk._toss_poller_runtime_status()

    assert status.running is True and status.owned_root is True
    assert status.pids == (9876,) and status.stale is True
    assert "sync_toss_positions.py" in status.reason
    assert "scripts/refresh_stock_desk.py" not in desk._TOSS_POLLER_CODE_ROOTS


def test_toss_consumer_runtime_status_marks_surface_writer_change_as_stale(
    desk, monkeypatch, tmp_path,
):
    """표면 writer 를 소유하는 쪽은 소비자다 — 그 소스 변경이 소비자를 stale 로 만든다."""
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "pids_with_token", lambda _token: [4321])
    monkeypatch.setattr(desk, "_process_cwd", lambda _pid: tmp_path.resolve())
    monkeypatch.setattr(
        desk, "process_started_at_utc", lambda _pid: "2026-08-20T01:00:00+00:00",
    )
    monkeypatch.setattr(
        desk,
        "_newest_toss_consumer_source",
        lambda: (2_000_000_000.0, "stockbot/surface/surface_export.py"),
    )

    status = desk._toss_consumer_runtime_status()

    assert status.running is True and status.owned_root is True
    assert status.pids == (4321,) and status.stale is True
    assert "surface_export.py" in status.reason


def test_ensure_toss_consumer_boots_the_keyless_follow_up_without_credential_arguments(
    desk, monkeypatch, tmp_path,
):
    """소비자는 폴러와 같은 게이트(키 파일 존재)로 뜨지만 **키 인자를 받지 않는다**."""
    toss_env = tmp_path / "toss.env"
    toss_salt = tmp_path / "toss.salt"
    toss_env.write_text("present", encoding="utf-8")
    toss_salt.write_text("present", encoding="utf-8")
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "_TOSS_CONSUMER_LOG", tmp_path / "toss-consumer.log")
    monkeypatch.setattr(desk, "_DEFAULT_TOSS_ENV", toss_env)
    monkeypatch.setattr(desk, "_DEFAULT_TOSS_SALT", toss_salt)
    monkeypatch.setattr(desk.time, "sleep", lambda _seconds: None)
    monkeypatch.setattr(desk, "_toss_consumer_running", lambda: False)
    captured = {}
    alive = type("AliveProcess", (), {"returncode": None, "poll": lambda self: None})()

    def _spawn(argv, **kwargs):
        captured["argv"] = argv
        return alive

    monkeypatch.setattr(desk, "spawn_detached", _spawn)

    assert desk._ensure_toss_consumer() is True
    assert captured["argv"][1].replace("\\", "/").endswith(
        "scripts/ops/toss_snapshot_consumer.py"
    )
    assert len(captured["argv"]) == 2, f"소비자에 자격증명 인자가 붙었다: {captured['argv']}"


def test_ensure_toss_consumer_is_a_no_op_without_toss_key_files(desk, monkeypatch, tmp_path):
    """키가 없으면 스냅샷 자체가 없다 → 소비자도 띄우지 않는다(빈 프로세스 상주 금지)."""
    monkeypatch.setattr(desk, "_DEFAULT_TOSS_ENV", tmp_path / "absent.env")
    monkeypatch.setattr(desk, "_DEFAULT_TOSS_SALT", tmp_path / "absent.salt")
    monkeypatch.setattr(
        desk, "spawn_detached", lambda *a, **k: pytest.fail("키 없이 소비자를 띄웠다"),
    )

    assert desk._ensure_toss_consumer() is True


def test_ensure_toss_poller_replaces_only_a_proven_stale_poller(
    desk, monkeypatch, tmp_path,
):
    poller_log = tmp_path / "toss-poller.log"
    toss_env = tmp_path / "toss.env"
    toss_salt = tmp_path / "toss.salt"
    toss_env.write_text("present", encoding="utf-8")
    toss_salt.write_text("present", encoding="utf-8")
    monkeypatch.setattr(desk, "_REPO", tmp_path)
    monkeypatch.setattr(desk, "_TOSS_POLLER_LOG", poller_log)
    monkeypatch.setattr(desk, "_DEFAULT_TOSS_ENV", toss_env)
    monkeypatch.setattr(desk, "_DEFAULT_TOSS_SALT", toss_salt)
    monkeypatch.setattr(desk.time, "sleep", lambda _seconds: None)
    monkeypatch.setattr(desk, "_toss_poller_running", lambda: True)
    stale = desk.TossPollerRuntimeStatus(True, (9876,), True, True, "source changed")
    monkeypatch.setattr(desk, "_toss_poller_runtime_status", lambda: stale)
    stopped = []
    monkeypatch.setattr(
        desk, "_stop_stale_toss_poller", lambda value: stopped.append(value) or True,
    )
    captured = {}
    alive = type("AliveProcess", (), {"returncode": None, "poll": lambda self: None})()

    def _spawn(argv, **kwargs):
        captured["argv"] = argv
        captured["kwargs"] = kwargs
        return alive

    monkeypatch.setattr(desk, "spawn_detached", _spawn)

    assert desk._ensure_toss_poller() is True
    assert stopped == [stale]
    assert Path(captured["argv"][1]).is_absolute()
    assert captured["argv"][1].replace("\\", "/").endswith(
        "scripts/ops/toss_position_poller.py"
    )


def test_cli_flags_map_to_the_runner_switch(desk, monkeypatch):
    """`--ensure` = 러너 없음(기본) · `--with-runner` = opt-in · `--no-runner` = 하위호환 no-op ·
    `--restart` = --ensure 함의 + force_restart(러너 스위치는 계속 꺼짐)."""
    seen = []
    monkeypatch.setattr(
        desk, "ensure",
        lambda port, *, with_runner=False, force_restart=False:
            seen.append((with_runner, force_restart)) or 0,
    )
    assert desk.main(["--ensure"]) == 0
    assert desk.main(["--ensure", "--with-runner"]) == 0
    assert desk.main(["--ensure", "--no-runner"]) == 0
    # 의도 상충(둘 다 지정)은 안전 방향(미기동)이 이긴다.
    assert desk.main(["--ensure", "--with-runner", "--no-runner"]) == 0
    assert desk.main(["--restart"]) == 0   # --ensure 없이도 ensure 경로(함의)
    assert seen == [(False, False), (True, False), (False, False), (False, False), (False, True)]


# ── 런처 소유 로그의 기동 시 크기 회전(3.99GB 무한 성장 재발 방지) ──────────────

def test_oversize_launcher_log_is_rotated_not_deleted(desk, tmp_path):
    log = tmp_path / "stock_desk_server.log"
    log.write_bytes(b"x" * 2048)

    desk._rotate_oversize_log(log, max_bytes=1024)

    assert not log.exists()                       # 새 세대는 다음 open 이 만든다
    assert (tmp_path / "stock_desk_server.log.1").read_bytes() == b"x" * 2048


def test_small_launcher_log_is_left_alone(desk, tmp_path):
    """뮤테이션: 임계 이하이면 회전하지 않는다(기동마다 로그가 끊기면 흔적이 사라진다)."""
    log = tmp_path / "toss_position_poller.log"
    log.write_bytes(b"y" * 512)

    desk._rotate_oversize_log(log, max_bytes=1024)

    assert log.read_bytes() == b"y" * 512
    assert not (tmp_path / "toss_position_poller.log.1").exists()


def test_rotation_failure_does_not_block_startup(desk, tmp_path, monkeypatch, capsys):
    log = tmp_path / "worker.spawn.log"
    log.write_bytes(b"z" * 2048)

    def _boom(*_args, **_kwargs):
        raise PermissionError("held by another handle")

    monkeypatch.setattr(desk.os, "replace", _boom)
    desk._rotate_oversize_log(log, max_bytes=1024)

    assert log.exists()
    assert "log rotate skipped" in capsys.readouterr().err


def test_launcher_does_not_attach_stdout_to_the_worker_owned_log(desk):
    """워커 로그의 회전 소유자는 워커다 — 런처가 같은 파일에 fd 를 붙이면 rename 이 막힌다."""
    source = _LAUNCHER.read_text(encoding="utf-8")

    assert 'open(_WORKER_SPAWN_LOG, "ab"' in source
    assert 'open(_WORKER_LOG, "ab"' not in source
    assert desk._WORKER_SPAWN_LOG != desk._WORKER_LOG


# ── 로그온 자동 기동(--boot): 러너는 운영자의 마지막 토글이 ON 이었을 때만 ───────────────────
def _boot_harness(monkeypatch, desk, runner_harness):
    monkeypatch.setattr(desk, "ensure", lambda port, **kw: 0)  # 데스크 보장은 항상(주입)
    _write_trade_env(runner_harness["trade_env"])


def test_after_cutover_boot_leaves_the_legacy_runner_down_even_if_the_last_toggle_was_on(
    monkeypatch, desk, runner_harness,
):
    """컷오버 뒤(Rust 권한 선택) 로그온 부팅은 legacy 러너를 되살리지 않는다(PLATFORM-100 95)."""
    _boot_harness(monkeypatch, desk, runner_harness)
    monkeypatch.setattr(desk, "_legacy_retired", lambda: (True, "rust authority selected"))
    pause = runner_harness["pause"]
    pause.parent.mkdir(parents=True, exist_ok=True)
    pause.write_text(json.dumps({"active": False, "reason": "operator:dashboard — 자동매매 ON"}), encoding="utf-8")
    assert desk.boot(9101) == 0
    assert runner_harness["delegated"] == []


def test_after_cutover_ensure_keeps_the_desk_but_not_the_worker_or_runner(desk, monkeypatch):
    """분석 워커는 legacy marker(`stockctl start` 가 legacy_daemon_detected 로 거부) — 컷오버 뒤엔
    대시보드·토스 조회만 보장한다."""
    monkeypatch.setattr(desk, "_legacy_retired", lambda: (True, "rust authority selected"))
    monkeypatch.setattr(desk, "_is_listening", lambda port, timeout=0.4: True)
    monkeypatch.setattr(desk, "_append_ensure_log", lambda text: None)
    calls = []
    monkeypatch.setattr(desk, "_ensure_worker", lambda force=False: calls.append("worker") or True)
    monkeypatch.setattr(desk, "_ensure_toss_poller", lambda: calls.append("poller") or True)
    monkeypatch.setattr(desk, "_ensure_toss_consumer", lambda: calls.append("consumer") or True)
    monkeypatch.setattr(desk, "_ensure_runner", lambda *, enabled: calls.append("runner"))
    assert desk.ensure(9101, with_runner=True) == 0
    assert calls == ["poller", "consumer"]


def test_after_cutover_children_run_on_the_launchers_own_interpreter(desk, monkeypatch):
    """저장소 .venv 인터프리터는 컷오버 인벤토리가 legacy 로 센다 — 은퇴 뒤엔 바깥 인터프리터."""
    monkeypatch.setattr(desk, "_legacy_retired", lambda: (True, "rust authority selected"))
    assert desk._python() == desk.sys.executable
    monkeypatch.setattr(desk, "_legacy_retired", lambda: (False, ""))
    assert desk._python() == desk.repo_python(desk._REPO, fallback=desk.sys.executable)


def test_an_unreadable_authority_root_counts_as_retired(monkeypatch):
    fresh = _load_launcher()  # 자동 픽스처가 덮지 않은 실제 판정 함수

    def _raise():
        raise fresh.AuthorityProbeError("unreadable")

    monkeypatch.setattr(fresh, "rust_selected", _raise)
    retired, why = fresh._legacy_retired()
    assert retired is True and "AuthorityProbeError" in why


def test_boot_starts_the_runner_only_when_the_last_toggle_left_entries_open(monkeypatch, desk, runner_harness):
    _boot_harness(monkeypatch, desk, runner_harness)
    pause = runner_harness["pause"]
    pause.parent.mkdir(parents=True, exist_ok=True)
    pause.write_text(json.dumps({"active": False, "reason": "operator:dashboard — 자동매매 ON"}), encoding="utf-8")
    assert desk.boot(9101) == 0
    assert runner_harness["delegated"] == [runner_harness["trade_env"]]
    # 운영자의 마지막 선택(진입 개방)은 보존된다 — 기동이 잠금으로 되돌리지 않는다.
    assert json.loads(pause.read_text(encoding="utf-8"))["active"] is False


def test_boot_leaves_the_runner_down_when_the_last_toggle_was_off_or_absent(monkeypatch, desk, runner_harness):
    _boot_harness(monkeypatch, desk, runner_harness)
    assert desk.boot(9101) == 0            # 토글 기록 없음 = 안전 방향
    assert runner_harness["delegated"] == []
    pause = runner_harness["pause"]
    pause.parent.mkdir(parents=True, exist_ok=True)
    pause.write_text(json.dumps({"active": True, "reason": "operator:dashboard — 자동매매 OFF"}), encoding="utf-8")
    assert desk.boot(9101) == 0            # 마지막 토글 OFF
    assert runner_harness["delegated"] == []
    pause.write_bytes(bytes([0, 0, 0]))      # 손상 = 잠김으로 읽는다(fail-safe)
    assert desk.boot(9101) == 0
    assert runner_harness["delegated"] == []
