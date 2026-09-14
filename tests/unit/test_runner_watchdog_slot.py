"""W9 러너 워치독 슬롯(분석 워커) 계약.

2026-09-04 진입 0 의 직접 원인 = 러너가 개장 4시간 전 외부 종료된 뒤 **되살리는 스케줄러가
없었다**. 판정기(``trade/infra/runtime/runtime_watchdog.run_watchdog_once``)는 이미 있었고 구
스케줄은 macOS LaunchAgent 였다(Windows 에서 영원히 안 돎). 이 테스트가 잠그는 것:

  ① **가동 요구 창** — KR 평일 06:00~16:30 KST · US 개장일 16:30~익일 06:00 KST(그 순간의 ET
     날짜가 개장일일 때만). 둘 다 휴장이면 러너 부재가 정상이라 재기동도 경보도 없다.
  ② **죽음의 판정 = heartbeat stale ∧ 프로세스 부재**(둘 다여야 한다). 심장이 신선하면 막
     죽었거나 기동 중이므로 한 주기 기다리고, 프로세스가 살아 있는데 심장만 멈췄으면(hung)
     **경보만** 낸다 — 이 슬롯에는 종료 능력이 없다.
  ③ **안전 불변식** — kill 활성이면 미기동 · 운영자 자동매매 OFF(진입 스위치 잠금/파일 부재)면
     미기동 · 진입 스위치 파일은 **읽기만**(운영자의 마지막 선택 바이트 보존) · 기동은 공식
     런처 위임 1곳(argv = ``[.venv python, scripts/restart_bot.py, start]``)뿐.
  ④ **무한 재기동 금지** — durable breaker(창 안 시도 3회)가 열리면 위임을 멈추고 경보만.

프로세스는 하나도 띄우지 않는다 — 생사 조회·기동 위임·런처 spawn 은 전부 대역이다.
"""
from __future__ import annotations

import importlib.util
import json
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.app.runtime.runtime_manifest import RuntimeIdentity, write_runtime_running
from stockbot.shared.utils.env_loader import Settings

_REPO = Path(__file__).resolve().parents[2]
_WORKER = _REPO / "scripts/ops/stock_analysis_worker.py"
_DESK = _REPO / "scripts/ops/stock_desk.py"

# 2026-09-04 = 금요일(KR/US 모두 개장) · 2026-09-07 = 미국 Labor Day(휴장) · 09-05 = 토요일.
_KR_SESSION = datetime(2026, 9, 4, 1, 0, tzinfo=UTC)     # 10:00 KST 금
_KR_EARLY = datetime(2026, 9, 3, 21, 30, tzinfo=UTC)     # 09-04 06:30 KST
_KR_BEFORE_OPEN = datetime(2026, 9, 3, 20, 30, tzinfo=UTC)  # 09-04 05:30 KST → US 창
_US_EVENING = datetime(2026, 9, 4, 13, 0, tzinfo=UTC)    # 22:00 KST 금 = 09-04 09:00 ET
_SATURDAY_KR = datetime(2026, 9, 5, 1, 0, tzinfo=UTC)    # 토 10:00 KST
_SATURDAY_NIGHT = datetime(2026, 9, 5, 13, 0, tzinfo=UTC)  # 토 22:00 KST = 토 09:00 ET
_US_HOLIDAY_NIGHT = datetime(2026, 9, 7, 13, 0, tzinfo=UTC)  # 월 22:00 KST = Labor Day 09:00 ET

_IDENTITY = RuntimeIdentity(
    code_digest="code-a", config_digest="config-a", schema_digest="schema-a",
    dependency_digest="deps-a", strategy_roster_digest="roster-a",
)


def _load(path: Path, name: str):
    spec = importlib.util.spec_from_file_location(name, path)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    # dataclass 데코레이터가 실행 중 ``sys.modules[cls.__module__]`` 를 되찾으므로 먼저 등록한다.
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


@pytest.fixture(scope="module")
def worker():
    return _load(_WORKER, "runner_watchdog_slot_worker_under_test")


@pytest.fixture
def desk():
    return _load(_DESK, "runner_watchdog_slot_desk_under_test")


@pytest.fixture
def harness(worker, desk, monkeypatch, tmp_path):
    """워치독 1회 실행 배선 — 저장소 파일·프로세스 미접촉(전부 tmp + 대역)."""
    state = tmp_path / "state"
    observe = tmp_path / "observe"
    ledger = tmp_path / "ledger"
    for path in (state, observe, ledger):
        path.mkdir(parents=True, exist_ok=True)
    trade_env = tmp_path / "env" / "trade.env"
    trade_env.parent.mkdir(parents=True, exist_ok=True)
    trade_env.write_text("KIS_ENV=paper\n", encoding="utf-8")
    pause_file = state / "entry_pause.json"
    pause_file.write_text(
        json.dumps({"active": False, "reason": "operator:dashboard — 자동매매 ON"}),
        encoding="utf-8",
    )
    write_runtime_running(
        state, mode="shadow", boot_id="boot-old", pid=4321,
        process_started_at_utc="2026-09-04T00:00:00+00:00",
        expected_loops=("observe",), expected_threads=("scan",),
        identity=_IDENTITY, now_utc="2026-09-04T00:00:00+00:00",
    )
    state_dir_setting = Settings(
        {"DATA_STATE_DIR": str(state)}, source="<runner-watchdog-test>",
    )
    spawned: list[dict[str, object]] = []
    alive = {"value": False}

    def _fake_spawn(argv, *, cwd, env=None, stdout=None, stderr=None):
        spawned.append({"argv": list(argv), "cwd": str(cwd), "env": dict(env or {})})
        alive["value"] = True                      # 런처가 러너를 띄웠다고 가정
        _bump_boot_id(state)
        return None

    monkeypatch.setattr(desk, "spawn_detached", _fake_spawn)
    monkeypatch.setattr(desk, "_RUNNER_ENSURE_LOG", tmp_path / "runner_ensure.log")
    monkeypatch.setattr(desk, "_RUNNER_PIDFILE", tmp_path / ".run" / "trade_runner.pid")
    monkeypatch.setattr(desk, "_trade_env", lambda: trade_env)
    monkeypatch.setattr(desk, "runner_alive", lambda pidfile, env, **kw: alive["value"])
    monkeypatch.setattr(worker, "_desk_launcher_module", desk)
    monkeypatch.setattr(worker, "worker_dirs", lambda: (state, observe, ledger))
    monkeypatch.setattr(worker, "_surface_settings", lambda: state_dir_setting)
    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: None)
    monkeypatch.setattr(worker, "_RUNNER_WATCHDOG_VERIFY_INTERVAL_SEC", 0.0)
    monkeypatch.setattr(worker, "_RUNNER_WATCHDOG_VERIFY_SEC", 0.05)
    monkeypatch.setattr(worker, "_runner_watchdog_last_action", None, raising=False)
    return {
        "state": state, "observe": observe, "trade_env": trade_env,
        "pause_file": pause_file, "spawned": spawned, "alive": alive,
    }


def _bump_boot_id(state: Path) -> None:
    """런처가 새 러너를 띄우면 manifest 의 boot_id 가 바뀐다(검증 축 재현)."""
    path = state / "active_runtime.json"
    raw = json.loads(path.read_text(encoding="utf-8"))
    raw["boot_id"] = "boot-new"
    path.write_text(json.dumps(raw), encoding="utf-8")


def _heartbeat(state: Path, *, age_sec: float, now: datetime, pid: int = 4321) -> None:
    (state / "heartbeat_observe.json").write_text(
        json.dumps({
            "loop": "observe", "status": "running", "tick": 7, "pid": pid, "env": "paper",
            "at_utc": (now - timedelta(seconds=age_sec)).isoformat(),
        }),
        encoding="utf-8",
    )


def _ledger(observe: Path) -> list[dict]:
    path = observe / "runner_watchdog.jsonl"
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line]


# ── ① 가동 요구 창 ────────────────────────────────────────────────────────────────
@pytest.mark.parametrize(
    ("moment", "expected"),
    [
        (_KR_SESSION, "KR"),          # 평일 장중
        (_KR_EARLY, "KR"),            # 06:30 KST — 장전 스캔 슬롯
        (_KR_BEFORE_OPEN, "US"),      # 05:30 KST — 아직 미장 애프터 구간
        (_US_EVENING, "US"),          # 22:00 KST = 정규장 개장 ET
        (_SATURDAY_KR, None),         # 토요일 KR 창 = 요구 없음
        (_SATURDAY_NIGHT, None),      # 토요일 밤 = US 도 휴장
        (_US_HOLIDAY_NIGHT, None),    # Labor Day = US 휴장(KR 은 창 밖 시간)
    ],
)
def test_required_window(worker, monkeypatch, moment, expected):
    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: None)
    assert worker._runner_required_window(moment) == expected


def test_kr_confirmed_holiday_closes_the_window(worker, monkeypatch):
    """확정 휴장(``is False``)만 닫는다 — 캘린더 미가용(None)이면 요일 폴백을 유지한다."""
    class _Closed:
        @staticmethod
        def is_open_day(_yyyymmdd):
            return False

    class _Unknown:
        @staticmethod
        def is_open_day(_yyyymmdd):
            return None

    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: _Closed())
    assert worker._runner_required_window(_KR_SESSION) is None
    monkeypatch.setattr(worker, "_kr_holiday_calendar_or_none", lambda: _Unknown())
    assert worker._runner_required_window(_KR_SESSION) == "KR"


# ── ② 판정 테이블(순수) ──────────────────────────────────────────────────────────
def _decide(worker, **overrides):
    kwargs = {
        "enabled": True, "window": "KR", "alive": False, "heartbeat_age_sec": 4000.0,
        "stale_after_sec": 900.0, "kill_active": False, "entry_open": True,
        "trade_env_exists": True,
    }
    kwargs.update(overrides)
    return worker.decide_runner_watchdog_action(**kwargs)[0]


@pytest.mark.parametrize(
    ("overrides", "expected_attr"),
    [
        ({}, "_WATCHDOG_START"),
        ({"enabled": False}, "_WATCHDOG_SKIP_DISABLED"),
        ({"window": None}, "_WATCHDOG_SKIP_NO_WINDOW"),
        ({"alive": None}, "_WATCHDOG_SKIP_LIVENESS_UNKNOWN"),
        ({"alive": True, "heartbeat_age_sec": 30.0}, "_WATCHDOG_HEALTHY"),
        ({"alive": True, "heartbeat_age_sec": 4000.0}, "_WATCHDOG_HUNG"),
        ({"alive": True, "heartbeat_age_sec": None}, "_WATCHDOG_HUNG"),
        ({"heartbeat_age_sec": 60.0}, "_WATCHDOG_SKIP_HEARTBEAT_FRESH"),
        ({"heartbeat_age_sec": None}, "_WATCHDOG_START"),  # 심장 기록 자체가 없다 = 신선 아님
        ({"kill_active": True}, "_WATCHDOG_SKIP_KILL_ACTIVE"),
        ({"entry_open": False}, "_WATCHDOG_SKIP_OPERATOR_OFF"),
        ({"trade_env_exists": False}, "_WATCHDOG_SKIP_NO_TRADE_ENV"),
        # 우선순위: 살아 있으면 kill·운영자 스위치보다 앞서 "띄우지 않는다"가 확정된다.
        ({"alive": True, "heartbeat_age_sec": 30.0, "kill_active": True}, "_WATCHDOG_HEALTHY"),
        # 창 밖이면 죽어 있어도 경보·재기동 없음(꺼져 있는 것이 정상).
        ({"window": None, "heartbeat_age_sec": 99999.0}, "_WATCHDOG_SKIP_NO_WINDOW"),
    ],
)
def test_decision_table(worker, overrides, expected_attr):
    assert _decide(worker, **overrides) == getattr(worker, expected_attr)


# ── ③ 실행 경로: 재기동 위임·안전 게이트 ────────────────────────────────────────────
def test_dead_runner_in_window_is_restarted_via_the_official_launcher(worker, harness):
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)

    assert event["action"] == "restarted", event
    assert event["verified"] == "new_boot_id"
    assert len(harness["spawned"]) == 1
    call = harness["spawned"][0]
    argv = call["argv"]
    assert Path(argv[0]).name.lower().startswith("python")      # .venv 인터프리터 절대경로
    assert Path(argv[0]).is_absolute()
    assert argv[1:] == ["scripts/restart_bot.py", "start"]      # 공식 런처 · start 만
    assert call["env"]["TRADE_ENV"] == str(harness["trade_env"])
    assert "ENABLE_TRADING" not in call["env"] or call["env"]["ENABLE_TRADING"] != "true"
    ledger = _ledger(harness["observe"])
    assert ledger and ledger[-1]["action"] == "restarted"
    stamp = json.loads(
        (harness["observe"] / "runner_watchdog_refresh.json").read_text(encoding="utf-8")
    )
    assert stamp["schema_version"] == "runner_watchdog_refresh.v1"
    assert stamp["action"] == "restarted" and stamp["window"] == "KR"


def test_kill_switch_blocks_the_restart(worker, harness):
    (harness["state"] / "kill_switch.json").write_text(
        json.dumps({"active": True, "reason": "daily loss limit"}), encoding="utf-8",
    )
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["action"] == worker._WATCHDOG_SKIP_KILL_ACTIVE
    assert harness["spawned"] == []


def test_corrupt_kill_switch_fails_safe_to_no_start(worker, harness):
    (harness["state"] / "kill_switch.json").write_text("{not json", encoding="utf-8")
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["kill_active"] is True
    assert event["action"] == worker._WATCHDOG_SKIP_KILL_ACTIVE
    assert harness["spawned"] == []


def test_operator_off_is_preserved_and_never_rewritten(worker, harness):
    """자동매매 OFF(진입 잠금)면 되살리지 않고, 진입 스위치 파일을 **바이트 그대로** 둔다."""
    payload = json.dumps({"active": True, "reason": "operator:dashboard — 자동매매 OFF"})
    harness["pause_file"].write_text(payload, encoding="utf-8")
    before = harness["pause_file"].read_bytes()
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)

    event = worker._run_runner_watchdog_once(_KR_SESSION)

    assert event["action"] == worker._WATCHDOG_SKIP_OPERATOR_OFF
    assert harness["spawned"] == []
    assert harness["pause_file"].read_bytes() == before


def test_missing_pause_file_is_intent_unknown_and_stays_missing(worker, harness):
    """스위치 파일이 없으면 '운영자가 켰다'는 근거가 없다 — 띄우지 않고 만들지도 않는다."""
    harness["pause_file"].unlink()
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["action"] == worker._WATCHDOG_SKIP_OPERATOR_OFF
    assert harness["spawned"] == []
    assert not harness["pause_file"].exists()


def test_fresh_heartbeat_without_a_process_waits_one_cycle(worker, harness):
    _heartbeat(harness["state"], age_sec=60.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["action"] == worker._WATCHDOG_SKIP_HEARTBEAT_FRESH
    assert harness["spawned"] == []


def test_hung_runner_alerts_without_starting_or_stopping_anything(worker, harness):
    harness["alive"]["value"] = True
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["action"] == worker._WATCHDOG_HUNG
    assert harness["spawned"] == []
    assert _ledger(harness["observe"])[-1]["action"] == worker._WATCHDOG_HUNG


def test_healthy_runner_is_silent_after_the_first_transition(worker, harness):
    harness["alive"]["value"] = True
    _heartbeat(harness["state"], age_sec=30.0, now=_KR_SESSION)
    first = worker._run_runner_watchdog_once(_KR_SESSION)
    second = worker._run_runner_watchdog_once(_KR_SESSION)
    assert first["action"] == second["action"] == worker._WATCHDOG_HEALTHY
    assert len(_ledger(harness["observe"])) == 1          # 상태 유지 = 전이 1행만
    assert harness["spawned"] == []


def test_outside_the_window_a_dead_runner_is_not_restarted(worker, harness):
    _heartbeat(harness["state"], age_sec=99999.0, now=_SATURDAY_KR)
    event = worker._run_runner_watchdog_once(_SATURDAY_KR)
    assert event["action"] == worker._WATCHDOG_SKIP_NO_WINDOW
    assert harness["spawned"] == []


def test_breaker_stops_restarting_after_three_attempts(worker, harness, monkeypatch):
    """무한 재기동 금지 — 창 안 시도 3회 뒤에는 위임을 멈추고 경보만 남긴다."""
    def _dead_launcher(argv, *, cwd, env=None, stdout=None, stderr=None):
        harness["spawned"].append({"argv": list(argv), "cwd": str(cwd), "env": dict(env or {})})
        return None                                   # 띄웠지만 살아나지 않는다

    monkeypatch.setattr(worker._desk_launcher(), "spawn_detached", _dead_launcher)
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)

    actions = []
    for minute in range(5):
        actions.append(
            worker._run_runner_watchdog_once(_KR_SESSION + timedelta(minutes=5 * minute))["action"]
        )

    assert actions[:3] == ["restart_failed"] * 3
    assert actions[3:] == ["halted"] * 2
    assert len(harness["spawned"]) == 3                # breaker 이후 위임 0
    assert _ledger(harness["observe"])[-1]["action"] == "halted"


def test_env_can_disable_the_slot(worker, harness, monkeypatch):
    monkeypatch.setattr(
        worker, "_surface_settings",
        lambda: Settings(
            {"DATA_STATE_DIR": str(harness["state"]), "RUNNER_WATCHDOG_ENABLED": "false"},
            source="<test>",
        ),
    )
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["action"] == worker._WATCHDOG_SKIP_DISABLED
    assert harness["spawned"] == []


def test_stale_threshold_is_env_overridable(worker, harness, monkeypatch):
    monkeypatch.setattr(
        worker, "_surface_settings",
        lambda: Settings(
            {"DATA_STATE_DIR": str(harness["state"]), "RUNNER_WATCHDOG_STALE_SEC": "60"},
            source="<test>",
        ),
    )
    _heartbeat(harness["state"], age_sec=120.0, now=_KR_SESSION)   # prior(900s)면 '신선'
    event = worker._run_runner_watchdog_once(_KR_SESSION)
    assert event["stale_after_sec"] == 60.0
    assert event["action"] == "restarted"


def test_clean_stopped_manifest_is_surfaced_instead_of_restarted(worker, harness):
    """러너가 **정상 종료**를 각인했으면(clean exit) 되살리지 않는다 — 다만 요구 창 안이므로 조용히
    넘기지 않고 원장·경보로 남긴다(Windows 런처 stop 은 강제 종료라 이 상태를 만들지 않는다)."""
    from stockbot.app.runtime.runtime_manifest import mark_runtime_stopped

    mark_runtime_stopped(harness["state"], boot_id="boot-old")
    _heartbeat(harness["state"], age_sec=6000.0, now=_KR_SESSION)

    event = worker._run_runner_watchdog_once(_KR_SESSION)

    assert event["action"] == "stopped"
    assert harness["spawned"] == []
    assert _ledger(harness["observe"])[-1]["action"] == "stopped"
    assert worker._runner_watchdog_is_alert("stopped") is True
