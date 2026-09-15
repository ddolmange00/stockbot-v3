"""Runner (single trade-process entry point) — offline boot dispatch + scan scheduler.

No network: the trade loop is exercised only via --dry-dispatch (boot + mode resolve,
no loop run) and the scan scheduler's _run_scan is monkeypatched (marker/window/catch-up
logic only).
"""
from __future__ import annotations

import inspect
import os
import threading
from datetime import UTC, datetime
from types import SimpleNamespace
from zoneinfo import ZoneInfo

import pytest

from stockbot.app import runner
from stockbot.app.runtime.runtime_manifest import DESIRED_RUNNING, read_runtime_manifest
from stockbot.app.runtime.supervisor import SupervisorReport
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.env_loader import Settings

_KST = ZoneInfo("Asia/Seoul")
PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"


def _env_file(tmp_path, *, mode="shadow", kis_env="paper", base=PAPER_URL, enable="false"):
    p = tmp_path / "trade.env"
    p.write_text(
        f"KIS_ENV={kis_env}\n"
        f"KIS_BASE_URL={base}\n"
        "KIS_APP_KEY=" + "k" * 36 + "\n"
        "KIS_APP_SECRET=" + "s" * 180 + "\n"
        "KIS_ACCOUNT_NO=12345678\n"
        f"ENABLE_TRADING={enable}\n"
        f"TRADE_MODE={mode}\n"
        f"DATA_STATE_DIR={tmp_path / 'state'}\n"
        f"DATA_LEDGER_DIR={tmp_path / 'logs'}\n"
        # ⚠️ observe/learning 루트도 반드시 격리 — 빠뜨리면 runner.main(--dry-dispatch)이
        # 리포의 실제 data/observe/surface_snapshot.json 을 덮어쓴다(2026-08-04 실사고:
        # 전수 pytest 가 실 스냅샷을 pytest tmp state 루트로 오염 → 데스크 관심종목 0건 표시.
        # SC-0 producer_roots 각인이 범인을 특정했다).
        f"DATA_OBSERVE_DIR={tmp_path / 'observe'}\n"
        f"DATA_LEARNING_DIR={tmp_path / 'learning'}\n"
    )
    return str(p)


# --------------------------- boot dispatch ---------------------------

def test_dry_dispatch_shadow_boots_and_returns(tmp_path):
    runner.main(["--env-file", _env_file(tmp_path, mode="shadow"), "--no-scan", "--dry-dispatch"])


def test_scan_dependencies_are_prepared_before_any_worker_thread(tmp_path, monkeypatch):
    events: list[str] = []
    monkeypatch.setattr(
        runner, "_prepare_scan_dependencies", lambda _settings: events.append("prepared")
    )
    monkeypatch.setattr(
        runner.threading.Thread, "start", lambda _thread: events.append("thread-started")
    )

    runner.main(["--env-file", _env_file(tmp_path, mode="shadow"), "--dry-dispatch"])

    assert events[0] == "prepared"
    assert "thread-started" in events


def test_dry_dispatch_live_prod_boots_without_order_client(tmp_path):
    # live + prod + ENABLE_TRADING=false: guard passes (confirm only required when enabled),
    # dry-dispatch returns before order_loop.main -> no KisOrderClient is ever built.
    runner.main([
        "--env-file", _env_file(tmp_path, mode="live", kis_env="prod", base=PROD_URL),
        "--no-scan", "--dry-dispatch",
    ])


def test_bad_trade_mode_exits_nonzero(tmp_path):
    p = tmp_path / "trade.env"
    p.write_text(
        f"KIS_ENV=paper\nKIS_BASE_URL={PAPER_URL}\nKIS_APP_KEY={'k' * 36}\n"
        f"KIS_APP_SECRET={'s' * 180}\nKIS_ACCOUNT_NO=12345678\nENABLE_TRADING=false\n"
        f"TRADE_MODE=bogus\nDATA_STATE_DIR={tmp_path / 'state'}\nDATA_LEDGER_DIR={tmp_path / 'logs'}\n"
    )
    with pytest.raises(SystemExit) as exc:
        runner.main(["--env-file", str(p), "--no-scan", "--dry-dispatch"])
    assert exc.value.code == 1


def test_boot_guard_failure_exits_nonzero(tmp_path):
    p = tmp_path / "bad.env"
    p.write_text("KIS_ENV=bogus\nKIS_BASE_URL=https://example.com\n")
    with pytest.raises(SystemExit) as exc:
        runner.main(["--env-file", str(p), "--no-scan", "--dry-dispatch"])
    assert exc.value.code == 1


@pytest.mark.parametrize(
    ("mode", "kis_env", "base", "partition_name"),
    [
        ("shadow", "paper", PAPER_URL, "counterfactual"),
        ("live", "prod", PROD_URL, "live"),
    ],
)
def test_supervisor_halt_reaches_partition_alert_and_flushes_notifier(
    tmp_path, monkeypatch, caplog, mode, kis_env, base, partition_name
):
    alerts: list[str] = []
    captured: dict[str, object] = {}

    class FakeTelegramNotifier:
        @classmethod
        def from_settings(cls, settings, *, timeout):
            captured["telegram_timeout"] = timeout
            return cls()

    class FakeBackgroundNotifier:
        def __init__(self, notifier, **kwargs):
            captured["telegram_notifier"] = notifier
            captured["telegram_receipt"] = kwargs.get("receipt")

        def send(self, message):
            captured["notified"] = message
            return True

        def flush(self, timeout):
            captured["flush_timeout"] = timeout

    def fake_make_alert_sink(*, durable_log, notify, logger):
        captured["durable_log"] = durable_log
        captured["notify"] = notify
        captured["logger"] = logger
        captured["alert_sink"] = alerts.append
        return captured["alert_sink"]

    class FakeScanScheduler:
        def __init__(self, _settings, *, stop, alert=None, env_file=None, notify=None):
            captured["scan_alert"] = alert
            captured["scan_env_file"] = env_file
            captured["scan_notify"] = notify

        def run(self):
            return None

    def fake_supervise(target, *, alert):
        alert("SUPERVISOR HALTED: test crash storm")
        return SupervisorReport(
            runs=5,
            crashes=5,
            halted=True,
            halt_reason="test crash storm",
        )

    monkeypatch.setattr(
        runner.threading.Thread,
        "start",
        lambda self: captured.setdefault("threads", []).append(self.name),
    )
    monkeypatch.setattr(runner, "_ScanScheduler", FakeScanScheduler)
    monkeypatch.setattr(runner, "_prepare_scan_dependencies", lambda _settings: None)
    monkeypatch.setattr(
        "stockbot.surface.telegram.notifier.TelegramNotifier", FakeTelegramNotifier
    )
    monkeypatch.setattr(
        "stockbot.surface.telegram.notifier.BackgroundNotifier", FakeBackgroundNotifier
    )
    monkeypatch.setattr("stockbot.surface.notify.make_alert_sink", fake_make_alert_sink)
    monkeypatch.setattr("stockbot.app.runtime.supervisor.supervise", fake_supervise)

    env_file = _env_file(tmp_path, mode=mode, kis_env=kis_env, base=base)
    runner.main(["--env-file", env_file])

    assert alerts == ["SUPERVISOR HALTED: test crash storm"]
    assert captured["durable_log"] == tmp_path / "logs" / partition_name / "alerts.jsonl"
    assert captured["telegram_timeout"] == 4.0
    assert captured["flush_timeout"] == 10.0
    assert captured["scan_alert"] is captured["alert_sink"]
    # US 슬롯의 자식 스캔이 러너와 같은 env 파일을 로드해야 한다(cwd 상대 기본 해소 금지).
    assert captured["scan_env_file"] == env_file
    if mode == "shadow":
        assert captured["threads"].count("us-shadow-plan") == 1
        assert captured["threads"].count("us-shadow") == 1
    else:
        assert "us-shadow-plan" not in captured["threads"]
        assert "us-shadow" not in captured["threads"]
    manifest = read_runtime_manifest(tmp_path / "state")
    assert manifest is not None and manifest.desired_state == DESIRED_RUNNING
    exit_record = next(record for record in caplog.records if record.msg == "runner_supervisor_exit")
    assert (
        exit_record.mode,
        exit_record.runs,
        exit_record.crashes,
        exit_record.halted,
        exit_record.halt_reason,
    ) == (mode, 5, 5, True, "test crash storm")


# --------------------------- scan scheduler ---------------------------

def test_scan_scheduler_accepts_operator_alert_sink():
    assert "alert" in inspect.signature(runner._ScanScheduler).parameters


def test_scan_scheduler_accepts_the_runner_env_file():
    """실배선은 위 supervisor 테스트(captured["scan_env_file"])가 잠근다 — 여기선 계약만."""
    assert "env_file" in inspect.signature(runner._ScanScheduler).parameters

def _scheduler(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._ScanScheduler(settings, stop=threading.Event())
    calls: list[str] = []
    sched._run_scan = lambda mode: calls.append(mode)  # type: ignore[method-assign]
    return sched, calls


def _at(h, m):
    return datetime(2026, 6, 1, h, m, tzinfo=_KST)  # 2026-06-01 = Monday


def test_slot_triggers_in_window_and_marks_done(tmp_path):
    sched, calls = _scheduler(tmp_path)
    # 명시 윈도우(슬롯 기구 검증 — 운영 표는 _SCAN_SLOTS 전용 테스트가 본다); 09:00 is inside.
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert calls == ["PREMARKET"]
    # second call same day -> done marker present -> no re-run
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 5)) is False
    assert calls == ["PREMARKET"]


def test_successful_premarket_scan_runs_proposal_callback_after_done_marker(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    callback_observations = []
    sched = runner._ScanScheduler(
        settings,
        stop=threading.Event(),
        post_premarket=lambda: callback_observations.append(
            sched._done_marker("premarket", "20260601").exists()
        ),
    )
    sched._run_scan = lambda _mode: None  # type: ignore[method-assign]

    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert callback_observations == [True]


def test_premarket_plan_failure_does_not_erase_successful_scan(tmp_path, caplog):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._ScanScheduler(
        settings,
        stop=threading.Event(),
        post_premarket=lambda: (_ for _ in ()).throw(RuntimeError("ledger unreadable")),
    )
    sched._run_scan = lambda _mode: None  # type: ignore[method-assign]

    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert sched._done_marker("premarket", "20260601").exists()
    assert any(
        record.msg == "premarket_shadow_manifest_request_failed" for record in caplog.records
    )


def _publish_clock(monkeypatch, *readings):
    """``runner.datetime.now`` 를 순서대로 읽히는 고정 시각열로 바꾼다(발행 시각 측정 지점 검증용)."""
    from datetime import datetime as _real_datetime

    queue = list(readings)
    seen: list[_real_datetime] = []

    class _Clock(_real_datetime):
        @classmethod
        def now(cls, tz=None):
            value = queue.pop(0) if len(queue) > 1 else queue[0]
            seen.append(value)
            return value

    monkeypatch.setattr(runner, "datetime", _Clock)
    return seen


def _stub_preparation(monkeypatch, *, on_prepare=None):
    from stockbot.analysis import prepare_shadow_evaluations

    prepared = []

    def _prepare(state_dir, observe_dir, **kwargs):
        prepared.append((state_dir, observe_dir, kwargs))
        if on_prepare is not None:
            on_prepare()
        return type("Report", (), {
            "retryable_candidates": 0,
            "to_dict": lambda self: {"candidates_considered": 1},
        })()

    monkeypatch.setattr(prepare_shadow_evaluations, "prepare_shadow_evaluations", _prepare)
    return prepared


def test_premarket_publish_never_calls_an_llm_and_selects_every_eligible_scenario(
    tmp_path, monkeypatch,
):
    """장전 선정은 로컬 LLM 을 부르지 않는다 — 적격 시나리오 전부가 결정론 규칙으로 승인된다."""
    from datetime import UTC as _UTC
    from datetime import datetime as _real_datetime

    from stockbot.analysis import desk_trader_advisor
    from stockbot.surface import operator_commands
    from tests.unit.test_shadow_approval import _seed_real_stores

    state = tmp_path / "state"
    _seed_real_stores(state)
    _publish_clock(monkeypatch, _real_datetime(2026, 6, 26, 1, 0, tzinfo=_UTC))
    prepared = _stub_preparation(monkeypatch)

    def _llm_forbidden(*_a, **_k):
        raise AssertionError("premarket selection must not call the LLM")

    monkeypatch.setattr(desk_trader_advisor, "generate_trader_advice", _llm_forbidden)
    monkeypatch.setattr(desk_trader_advisor, "_default_generate", _llm_forbidden)

    report = runner._publish_premarket_shadow_manifest(Settings({
        "DATA_STATE_DIR": str(state),
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
    }, "test"))

    manifest = read_json_or_none(state / "approved_shadow_scenario_manifest.json")
    assert report.retryable_candidates == 0
    assert prepared[0][0] == state and prepared[0][2]["completed_at"]
    assert manifest["active"] is True
    assert manifest["selection_source"] == "DETERMINISTIC_RULE"
    assert manifest["llm_status"] == "NOT_CALLED"
    assert [row["scenario_id"] for row in manifest["scenarios"]] == ["scenario-1"]
    # LLM 전용 생산자·배관은 남아 있지 않다(관심종목 제안 호출 포함).
    assert not hasattr(desk_trader_advisor, "generate_premarket_trader_plan")
    assert not hasattr(desk_trader_advisor, "build_premarket_trader_plan")
    assert not hasattr(runner, "_prompt_projection_budget")
    assert not hasattr(operator_commands, "submit_llm_watchlist_proposals")


def test_premarket_publish_stamps_the_clock_read_after_preparation(tmp_path, monkeypatch):
    """2026-09-14 실사고: 준비 전에 잡은 시각으로 검증해 5분 넘는 준비가 매번 '미래 생성'으로 거절됐다.

    발행 시각은 준비가 끝난 뒤 한 번 재고, 생성 스탬프와 만료 판정이 같은 값을 쓴다.
    """
    from datetime import UTC as _UTC
    from datetime import datetime as _real_datetime
    from datetime import timedelta as _timedelta

    from tests.unit.test_shadow_approval import _seed_real_stores

    state = tmp_path / "state"
    _seed_real_stores(state)
    started = _real_datetime(2026, 6, 26, 1, 0, tzinfo=_UTC)
    after_slow_preparation = started + _timedelta(minutes=47)
    seen = _publish_clock(monkeypatch, started, after_slow_preparation)
    _stub_preparation(monkeypatch)

    runner._publish_premarket_shadow_manifest(Settings({
        "DATA_STATE_DIR": str(state),
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
    }, "test"))

    manifest = read_json_or_none(state / "approved_shadow_scenario_manifest.json")
    assert manifest["active"] is True
    assert manifest["deactivation_reason"] is None
    assert manifest["generated_at_utc"] == after_slow_preparation.isoformat()
    assert seen == [started, after_slow_preparation]


def test_premarket_retry_publisher_reissues_after_late_analysis_without_blocking_scan(
    tmp_path,
) -> None:
    stop = threading.Event()
    calls: list[bool] = []

    class Report:
        def __init__(self, pending: int):
            self.retryable_candidates = pending

    def publish(_settings):
        calls.append(len(calls) + 1)
        if len(calls) == 2:
            stop.set()
            return Report(0)
        return Report(1)

    publisher = runner._PremarketPlanPublisher(
        Settings({}, "test"),
        stop=stop,
        publish=publish,
        retry_seconds=0.01,
        max_wait_seconds=5.0,
    )

    publisher.request()
    publisher.run()

    assert calls == [1, 2]  # 늦게 도착한 분석이 두 번째 패스에서 승인에 들어간다


def test_premarket_retry_publisher_does_not_settle_when_every_submit_failed(
    tmp_path, monkeypatch,
) -> None:
    """A pass whose analysis submissions all failed is not a finished closure.

    The publisher treats ``retryable_candidates == 0`` as "nothing left to wait for".  This builds
    the real report from a preparation pass where every submit raises, so the completion signal is
    exercised through the actual producer instead of a hand-written stub.
    """
    from dataclasses import replace as _replace

    from stockbot.analysis import prepare_shadow_evaluations as preparer
    from stockbot.analysis.prepare_shadow_evaluations import prepare_shadow_evaluations
    from tests.unit.test_prepare_shadow_evaluations import _enqueue, _one_playbook_candidate

    # 평가행 모수는 후보 파일이 아니라 시나리오 큐다(DK-18 S5-⑤) — 실제 적재 경로로 seeding 한다.
    observe_dir = tmp_path / "observe"
    _enqueue(tmp_path / "state", _one_playbook_candidate())

    def _boom(*_args, **_kwargs):
        raise OSError("analysis job store is unwritable")

    monkeypatch.setattr(preparer, "submit_analyze_symbol", _boom)
    report = prepare_shadow_evaluations(
        tmp_path / "state", observe_dir, completed_at="2026-07-30T01:00:00+00:00"
    )
    assert report.reason_counts["analysis_job_submit_failed"] == 1

    stop = threading.Event()
    calls = 0

    def publish(_settings):
        nonlocal calls
        calls += 1
        if calls == 3:
            stop.set()
            return _replace(report, retryable_candidates=0)
        return report

    publisher = runner._PremarketPlanPublisher(
        Settings({}, "test"), stop=stop, publish=publish,
        retry_seconds=0.01, max_wait_seconds=5.0,
    )
    publisher.request()
    publisher.run()

    assert calls == 3


def test_premarket_retry_publisher_retries_transient_publication_failure(tmp_path) -> None:
    stop = threading.Event()
    calls = 0

    class Report:
        retryable_candidates = 0

    def publish(_settings):
        nonlocal calls
        calls += 1
        if calls == 1:
            raise RuntimeError("surface race")
        stop.set()
        return Report()

    publisher = runner._PremarketPlanPublisher(
        Settings({}, "test"),
        stop=stop,
        publish=publish,
        retry_seconds=0.01,
        max_wait_seconds=5.0,
    )

    publisher.request()
    publisher.run()

    assert calls == 2


def test_us_shadow_plan_scheduler_retries_and_uses_explicit_shared_and_us_roots(
    tmp_path, monkeypatch,
) -> None:
    from stockbot.analysis import us_trader_advisor

    stop = threading.Event()
    calls: list[dict[str, object]] = []

    def produce(**kwargs):
        calls.append(kwargs)
        if len(calls) == 2:
            stop.set()
        return type("Report", (), {
            "cached": len(calls) > 1,
            "candidates_considered": 1,
            "eligible_candidates": 1,
            "pending_analysis_candidates": 0,
            "manifest": {"scenarios": []},
        })()

    monkeypatch.setattr(us_trader_advisor, "produce_us_shadow_plan", produce)
    scheduler = runner._UsShadowPlanScheduler(Settings({
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "US_DATA_STATE_DIR": str(tmp_path / "us-state"),
        "US_DATA_OBSERVE_DIR": str(tmp_path / "us-observe"),
        "US_SHADOW_PLAN_RETRY_SEC": "0.001",
    }, "test"), stop=stop)

    scheduler.run()

    assert len(calls) == 2
    assert calls[0]["shared_state_dir"] == tmp_path / "state"
    assert calls[0]["shared_observe_dir"] == tmp_path / "observe"
    assert calls[0]["us_state_dir"] == tmp_path / "us-state"
    assert calls[0]["us_observe_dir"] == tmp_path / "us-observe"


def _us_shadow_scheduler(tmp_path, stop):
    from stockbot.app import runner

    return runner._UsShadowRuntimeScheduler(
        Settings({
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "US_DATA_STATE_DIR": str(tmp_path / "us-state"),
        }, "test"),
        stop=stop,
    )


def test_us_shadow_runtime_import_failure_stays_inside_the_crash_restart_loop(
    tmp_path, monkeypatch,
) -> None:
    """S3-1 재현: 러너 import 3줄이 try 밖이라 ImportError 가 스케줄러 스레드를 조용히 죽였다
    (US shadow 가 통째로 사라지고 fail-soft 로그도 없음). 이제 루프 안에서 잡혀 백오프한다."""
    import sys

    from stockbot.app import runner

    stop = threading.Event()
    seen: list[tuple[str, str]] = []

    def _log(fail_count, *, warn_key, debug_key, error):
        seen.append((warn_key, repr(error)))
        stop.set()          # 1회 관측 후 종료(백오프 wait 가 즉시 True)

    monkeypatch.setattr(runner, "_log_failsoft_failure", _log)
    monkeypatch.setitem(sys.modules, "stockbot.app.us_shadow_runner", None)

    _us_shadow_scheduler(tmp_path, stop).run()   # 예외가 스레드로 새지 않는다

    assert [key for key, _err in seen] == ["us_shadow_runtime_failed"]
    assert "stockbot.app.us_shadow_runner" in seen[0][1]


def test_us_shadow_runtime_runs_without_the_stamp_when_its_assembly_breaks(
    tmp_path, monkeypatch,
) -> None:
    """스탬프는 관측물이다 — 조립 실패가 매매 루프를 못 띄우게 만들지 않는다(주입 없이 가동)."""
    import sys
    import types

    stop = threading.Event()
    seen: list[dict] = []
    fake = types.ModuleType("stockbot.app.us_shadow_runner")

    def _run_loop(settings, *, stop, external_context_stamp=None):
        seen.append({"stamp": external_context_stamp})
        return 0

    fake.run_loop = _run_loop
    monkeypatch.setitem(sys.modules, "stockbot.app.us_shadow_runner", fake)
    monkeypatch.setitem(sys.modules, "stockbot.app.runtime.external_context_stamp", None)

    _us_shadow_scheduler(tmp_path, stop).run()

    assert seen == [{"stamp": None}]


def test_us_shadow_runtime_injects_the_us_market_axis_into_the_stamp(
    tmp_path, monkeypatch,
) -> None:
    """S3-3: 합성 루트가 넘기는 축은 US 다(번들 문서는 KR·US 평면 dict 라 축이 없으면 충돌)."""
    import sys
    import types

    from stockbot.app.runtime import external_context_stamp as ecs

    stop = threading.Event()
    captured: list[dict] = []
    stamps: list[dict | None] = []
    fake = types.ModuleType("stockbot.app.us_shadow_runner")

    def _run_loop(settings, *, stop, external_context_stamp=None):
        stamps.append(external_context_stamp("NVDA"))
        return 0

    fake.run_loop = _run_loop
    monkeypatch.setitem(sys.modules, "stockbot.app.us_shadow_runner", fake)
    monkeypatch.setattr(
        ecs, "external_context_entry_stamp",
        lambda state_root, **kwargs: captured.append(
            {"state_root": state_root, **kwargs},
        ) or {"market": kwargs["market"]},
    )

    _us_shadow_scheduler(tmp_path, stop).run()

    assert stamps == [{"market": "US"}]
    assert captured[0]["market"] == "US" and captured[0]["mode"] == "counterfactual"
    assert captured[0]["symbol"] == "NVDA"


def test_premarket_publisher_revokes_old_shadow_approval_when_preparation_fails(
    tmp_path, monkeypatch,
):
    from stockbot.analysis import prepare_shadow_evaluations
    from stockbot.app.runtime import shadow_approval

    revoked = []
    monkeypatch.setattr(
        prepare_shadow_evaluations,
        "prepare_shadow_evaluations",
        lambda *_a, **_k: (_ for _ in ()).throw(RuntimeError("evaluation store broken")),
    )
    monkeypatch.setattr(
        shadow_approval,
        "deactivate_shadow_manifest",
        lambda *args, **kwargs: revoked.append((args, kwargs)),
    )

    with pytest.raises(RuntimeError, match="evaluation store broken"):
        runner._publish_premarket_shadow_manifest(Settings({
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        }, "test"))

    assert revoked
    assert "evaluation store broken" in revoked[0][1]["reason"]


def test_slot_not_yet_due_before_start(tmp_path):
    sched, calls = _scheduler(tmp_path)
    assert sched._maybe_scan("orb0906", "INTRADAY", 906, 1000, _at(9, 0)) is False
    assert calls == []


def test_slot_window_elapsed_marks_done_no_backlog(tmp_path):
    sched, calls = _scheduler(tmp_path)
    # intraday1 window 1000-1130; 12:00 is past expiry -> mark done, do NOT run a backlog scan
    assert sched._maybe_scan("intraday1", "INTRADAY", 1000, 1130, _at(12, 0)) is False
    assert calls == []
    assert sched._done_marker("intraday1", "20260601").exists()


def test_catch_up_fires_when_late_but_still_in_window(tmp_path):
    sched, calls = _scheduler(tmp_path)
    # intraday2 1130-1520: booting late at 14:00 (still in window, not done) -> catch-up fires once
    assert sched._maybe_scan("intraday2", "INTRADAY", 1130, 1520, _at(14, 0)) is True
    assert calls == ["INTRADAY"]


def test_three_failures_gives_up_this_run_no_marker(tmp_path):
    sched, _ = _scheduler(tmp_path)
    n_calls = [0]

    def boom(mode):
        n_calls[0] += 1
        raise RuntimeError("scan blew up")

    sched._run_scan = boom  # type: ignore[method-assign]
    for _ in range(3):
        # each failing attempt returns True (triggered); no done-marker is written on give-up
        assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert n_calls[0] == 3
    # gave up: NO done-marker (a restart must be able to re-try once the cause is fixed) ...
    assert not sched._done_marker("premarket", "20260601").exists()
    # ... and this process stops re-triggering (in-memory try gate) — never spins every minute.
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 10)) is False
    assert n_calls[0] == 3


def test_scan_give_up_sends_one_operator_alert(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    alerts: list[str] = []
    sched = runner._ScanScheduler(
        settings, stop=threading.Event(), alert=alerts.append
    )
    sched._run_scan = lambda _mode: (_ for _ in ()).throw(KeyError("지수명"))  # type: ignore[method-assign]

    for _ in range(3):
        sched._maybe_scan("measurement", "MEASUREMENT", 1610, 2359, _at(16, 10))

    assert len(alerts) == 1
    assert "measurement" in alerts[0]
    assert "3회" in alerts[0]


def test_restart_retries_after_giveup(tmp_path):
    # give-up leaves no marker, so a fresh scheduler (= process restart) re-tries the slot and,
    # once the cause is fixed (creds set), succeeds. This is the recovery path that a .done-on-
    # give-up marker used to block (missing KRX creds skipped the whole day even after a fix).
    sched, _ = _scheduler(tmp_path)

    def boom(mode):
        raise RuntimeError("scan blew up")

    sched._run_scan = boom  # type: ignore[method-assign]
    for _ in range(3):
        sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0))
    assert not sched._done_marker("premarket", "20260601").exists()
    status = read_json_or_none(sched._slot_status_path("premarket", "20260601"))
    assert status["status"] == "gave_up"
    assert status["marker_status"] == "missing_marker"

    sched2, calls2 = _scheduler(tmp_path)  # restart: fresh _tries, working scan
    assert sched2._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 15)) is True
    assert calls2 == ["PREMARKET"]
    assert sched2._done_marker("premarket", "20260601").exists()  # success -> marker
    status = read_json_or_none(sched2._slot_status_path("premarket", "20260601"))
    assert status["status"] == "completed"
    assert status["marker_status"] == "completed"


def test_scanner_top_level_failure_restarts_and_recovers(tmp_path, monkeypatch):
    sched, _ = _scheduler(tmp_path)
    calls = [0]
    sched._wait = lambda _seconds: False

    def cycle():
        calls[0] += 1
        if calls[0] < 3:
            raise RuntimeError("scanner thread escaped")
        sched._stop.set()

    monkeypatch.setattr(sched, "_run_cycle", cycle)
    sched.run()
    assert calls[0] == 3


def test_scanner_top_level_breaker_halts_after_bounded_restarts(tmp_path, monkeypatch):
    sched, _ = _scheduler(tmp_path)
    sched._wait = lambda _seconds: False
    monkeypatch.setattr(
        sched, "_run_cycle", lambda: (_ for _ in ()).throw(RuntimeError("scanner dead"))
    )
    sched.run()
    assert sched._critical_halted is True


def test_run_scan_installs_net_timeout(tmp_path, monkeypatch):
    # The in-process scan path must install the same per-request net timeout as the CLI main(),
    # else pykrx KRX calls (timeout=None) can hang the scan thread (2026-06-08 73-min RS hang).
    import socket

    from stockbot.app.scan import scan_runner

    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._ScanScheduler(settings, stop=threading.Event())
    monkeypatch.setattr(scan_runner, "execute_live_scan", lambda *a, **k: None)
    monkeypatch.setattr(scan_runner, "resolve_runnable_scan_profile", lambda mode: mode)
    orig = socket.getdefaulttimeout()
    try:
        socket.setdefaulttimeout(None)
        sched._run_scan("PREMARKET")
        assert socket.getdefaulttimeout() == scan_runner._SCAN_NET_TIMEOUT_S
    finally:
        socket.setdefaulttimeout(orig)


def test_measurement_slot_routes_measurement_mode(tmp_path):
    sched, calls = _scheduler(tmp_path)
    assert sched._maybe_scan("measurement", "MEASUREMENT", 1610, 2359, _at(17, 0)) is True
    assert calls == ["MEASUREMENT"]


def test_old_markers_cleaned_today_kept(tmp_path):
    sched, _ = _scheduler(tmp_path)
    old = sched._marker_dir / "scan.premarket.20250101.done"
    today = sched._marker_dir / "scan.premarket.20260601.done"
    old.touch()
    today.touch()
    sched._cleanup_old_markers("20260601")
    assert not old.exists()
    assert today.exists()


# --------------------- W7 item4: re-intake 실패 관측성 ---------------------
def test_reintake_thread_passes_shadow_sizing_context(tmp_path, monkeypatch):
    settings = Settings(
        {
            "DATA_STATE_DIR": str(tmp_path / "state"),
            "SHADOW_RISK_BUDGET_KRW": "75000",
            "SIZING_RISK_PER_TRADE_PCT": "0.75",
        },
        "test",
    )
    sched = runner._ReintakeThread(settings, stop=threading.Event())
    captured = {}

    def _capture(*_args, **kwargs):
        captured.update(kwargs)
        return {"attempted": 0, "enqueued_new": 0}

    monkeypatch.setattr(
        "stockbot.scenario.scenario_intake.reintake_latest_candidate_file", _capture
    )
    sched._run_once()

    assert captured["risk_budget_krw"] == 75_000.0
    assert captured["account_equity"] == 10_000_000.0


def test_reintake_failure_rewarns_every_n(tmp_path, monkeypatch, caplog):
    """지속 실패가 최초 1회 warning 후 영영 소실되지 않는다 — 최초 + 매 _FAILURE_REWARN_EVERY 회마다
    warning(연속 카운트 포함), 그 사이는 debug. 성공 시 카운트 리셋."""
    import logging

    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._ReintakeThread(settings, stop=threading.Event())

    def _boom(*_a, **_k):
        raise RuntimeError("disk gone")

    monkeypatch.setattr(
        "stockbot.scenario.scenario_intake.reintake_latest_candidate_file", _boom
    )
    n = runner._FAILURE_REWARN_EVERY
    levels: list[str] = []
    with caplog.at_level(logging.DEBUG, logger="stockbot.app.runner"):
        for _ in range(n + 1):  # n+1 회 연속 실패
            caplog.clear()
            sched._run_once()
            rec = [
                r for r in caplog.records
                if r.msg in ("reintake_failed", "reintake_failed_again")
            ][-1]
            levels.append(rec.levelname)
            assert rec.consecutive_failures == len(levels)
    assert levels[0] == "WARNING"        # 1회차 = warning
    assert levels[1] == "DEBUG"          # 2회차 = debug
    assert levels[n - 1] == "WARNING"    # n회차(= _FAILURE_REWARN_EVERY 배수) = 재승격 warning
    assert levels[n] == "DEBUG"          # n+1회차 = 다시 debug
    # 성공 시 카운트 리셋 → 다음 실패는 다시 warning(최초 취급).
    monkeypatch.setattr(
        "stockbot.scenario.scenario_intake.reintake_latest_candidate_file",
        lambda *_a, **_k: {"attempted": 0, "enqueued_new": 0},
    )
    sched._run_once()
    assert sched._fail_count == 0


# --------------------- 세션 인지 절전 (owner 2026-08-01) ---------------------

def _idle_plan(*, kst: tuple[int, int, int, int, int]):
    """주어진 KST 시각의 절전 판정(순수 — 네트워크·시계 0)."""
    from stockbot.app.runtime.idle_policy import resolve_idle_plan

    y, mo, d, hh, mm = kst
    return resolve_idle_plan(datetime(y, mo, d, hh, mm, tzinfo=_KST))


# 2026-07-29(수) 12:00 = KR 장중 · 23:30 = 미장 개장(KR 닫힘) · 2026-08-01(토) 23:00 = 전부 닫힘
_PLAN_KR_ACTIVE = (2026, 7, 29, 12, 0)
_PLAN_US_ONLY = (2026, 7, 29, 23, 30)
_PLAN_ALL_CLOSED = (2026, 8, 1, 23, 0)


class _CountingStop(threading.Event):
    """N 번째 wait 에서 스스로 set 하는 stop 이벤트 — 데몬 run() 루프를 결정적으로 끝낸다."""

    def __init__(self, stop_after: int) -> None:
        super().__init__()
        self.waits: list[float | None] = []
        self._stop_after = stop_after

    def wait(self, timeout=None):  # type: ignore[override]
        self.waits.append(timeout)
        if len(self.waits) >= self._stop_after:
            self.set()
        return super().wait(0)


def test_surface_export_period_extends_off_session_but_never_stops(tmp_path):
    """장이 닫히면 export 주기만 늘어난다 — export 를 끄지 않는다(대시보드 liveness 유지)."""
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    plans = {}
    sched = runner._SurfaceExportScheduler(
        settings, stop=threading.Event(), idle_plan_fn=lambda _now: plans["current"],
    )
    plans["current"] = _idle_plan(kst=_PLAN_KR_ACTIVE)
    assert sched._next_wait() == runner._DEFAULT_SURFACE_EXPORT_SEC  # 장중 = 현행 10s
    plans["current"] = _idle_plan(kst=_PLAN_ALL_CLOSED)
    assert sched._next_wait() == runner._IDLE_SURFACE_EXPORT_SEC     # 절전 = 60s
    plans["current"] = _idle_plan(kst=_PLAN_US_ONLY)
    assert sched._next_wait() == runner._IDLE_SURFACE_EXPORT_SEC     # KR 닫힘 = 절전
    # 절전 주기는 표면 liveness 임계(heartbeat 90s)보다 짧아야 '봇 죽음' 오판이 안 난다.
    assert runner._IDLE_SURFACE_EXPORT_SEC < 90.0


def test_surface_export_without_idle_policy_keeps_current_period(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._SurfaceExportScheduler(settings, stop=threading.Event())
    assert sched._next_wait() == runner._DEFAULT_SURFACE_EXPORT_SEC


# --------------------------- KP-2 자본곡선 훅 ---------------------------

def _shadow_settings(tmp_path) -> Settings:
    return Settings({
        "TRADE_MODE": "shadow",
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        "DATA_LEARNING_DIR": str(tmp_path / "learning"),
    }, "test")


def test_equity_curve_hook_writes_the_daily_row_from_the_live_shadow_book(tmp_path):
    """배선 lock: export 데몬 1틱 = ShadowBook 상태가 자본곡선 원장 1행이 된다(주문·리스크 무접촉)."""
    from stockbot.portfolio.equity_curve import load_equity_curve
    from stockbot.shared.utils.atomic_json import write_json

    settings = _shadow_settings(tmp_path)
    book_path, curve_path, mode = runner._resolve_equity_curve_paths(settings)
    assert mode == "counterfactual"
    assert book_path == tmp_path / "logs" / "counterfactual" / "shadow_book.json"
    assert curve_path == tmp_path / "learning" / "equity_curve" / "counterfactual.json"

    write_json(book_path, {
        "version": 2, "positions": {}, "pending_limits": {}, "plans": {},
        "equity": {"realized_net_total_krw": 500.0},
    })
    sched = runner._SurfaceExportScheduler(settings, stop=threading.Event())
    sched._equity_base_krw = 1_000.0        # 명목자본 = 사이징 SSOT 주입값(테스트 고정)
    sched._record_equity_once()

    rows = load_equity_curve(curve_path).rows
    assert len(rows) == 1 and rows[0].equity_krw == 1_500.0
    assert rows[0].basis == "MARK_TO_MARKET_EQUITY"


def test_equity_curve_hook_is_inert_in_live_mode(tmp_path):
    """live 회계 소스는 ShadowBook 이 아니다 — 이 훅은 아무것도 쓰지 않는다(빈 행 날조 금지)."""
    settings = Settings({
        "TRADE_MODE": "live",
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
        "DATA_LEARNING_DIR": str(tmp_path / "learning"),
    }, "test")

    assert runner._resolve_equity_curve_paths(settings) is None
    sched = runner._SurfaceExportScheduler(settings, stop=threading.Event())
    sched._record_equity_once()
    assert not (tmp_path / "learning").exists()


def test_equity_curve_hook_never_raises_into_the_export_loop(tmp_path, caplog):
    """기록 실패가 표면 export·트레이드 틱을 막지 않는다(fail-soft + 사유 로그)."""
    import logging

    from stockbot.shared.utils.atomic_json import write_json

    settings = _shadow_settings(tmp_path)
    book_path, _curve_path, mode = runner._resolve_equity_curve_paths(settings)
    write_json(book_path, {
        "version": 2, "positions": {}, "equity": {"realized_net_total_krw": 0.0},
    })
    blocked = tmp_path / "blocked"          # 파일 위에 디렉터리를 못 만든다 → 원장 write 가 raise
    blocked.write_text("not a directory", encoding="utf-8")

    sched = runner._SurfaceExportScheduler(settings, stop=threading.Event())
    sched._equity_base_krw = 1_000.0
    sched._equity_paths = (book_path, blocked / "curve.json", mode)
    with caplog.at_level(logging.DEBUG):
        sched._record_equity_once()      # AtomicWriteError 를 잡아 warn 후 계속(전파 0)
    assert sched._equity_fail_count == 1
    assert any("equity_curve_record_failed" in r.message for r in caplog.records)


def test_interpretation_skips_llm_regeneration_only_when_all_markets_closed(tmp_path):
    """전부 닫힘: 부팅 1회 뒤 재생성 보류(마지막 브리핑 유지) · 폴 주기는 절전값."""
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    stop = _CountingStop(3)
    sched = runner._InterpretationScheduler(
        settings, stop=stop, idle_plan_fn=lambda _now: _idle_plan(kst=_PLAN_ALL_CLOSED),
    )
    calls: list[int] = []
    sched._once = lambda: calls.append(1)  # 로컬 LLM 경로 차단(네트워크 0)
    sched.run()
    assert len(calls) == 1                                  # 부팅 직후 1회만
    assert stop.waits == [runner._IDLE_INTERPRETATION_SEC] * 3


def test_interpretation_keeps_running_while_us_session_is_open(tmp_path):
    """KR 닫힘·US 열림: 미장 사실이 움직이므로 해석 재생성을 유지한다(기능 제거 0)."""
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    stop = _CountingStop(3)
    sched = runner._InterpretationScheduler(
        settings, stop=stop, idle_plan_fn=lambda _now: _idle_plan(kst=_PLAN_US_ONLY),
    )
    calls: list[int] = []
    sched._once = lambda: calls.append(1)
    sched.run()
    assert len(calls) == 3
    # KR 이 닫혀 있으므로 폴 주기는 절전값 — 재생성은 유지하되 최대 빈도는 5분에 1회로 묶인다
    # (미장 지수 TTL 60s 가 지문을 분마다 바꿔도 LLM 호출이 분당 1회로 늘지 않게).
    assert stop.waits == [runner._IDLE_INTERPRETATION_SEC] * 3


def test_interpretation_active_session_is_unchanged(tmp_path):
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    stop = _CountingStop(2)
    sched = runner._InterpretationScheduler(
        settings, stop=stop, idle_plan_fn=lambda _now: _idle_plan(kst=_PLAN_KR_ACTIVE),
    )
    calls: list[int] = []
    sched._once = lambda: calls.append(1)
    sched.run()
    assert len(calls) == 2
    assert stop.waits == [60.0, 60.0]


def test_runner_wires_scan_slot_starts_as_idle_wake_points(tmp_path, monkeypatch):
    """절전 대기가 스캔 슬롯 시작을 건너뛰지 않도록 러너가 _SCAN_SLOTS 를 wake 시각으로 넘긴다."""
    captured: dict = {}

    def _capture(settings, **kwargs):
        captured.update(kwargs)
        return None

    monkeypatch.setattr(runner, "load_idle_policy", _capture)
    runner.main(["--env-file", _env_file(tmp_path), "--no-scan", "--dry-dispatch"])
    assert captured["wake_hhmm_kst"] == tuple(s for _k, _m, s, _e in runner._SCAN_SLOTS)


def test_runner_idle_policy_reaches_both_daemons(tmp_path, monkeypatch):
    """정책이 표면 export·해석 브리핑 데몬 양쪽에 실제로 주입된다(plumb 됐으나 inert 회귀 차단)."""
    seen: dict[str, object] = {}
    sentinel = object()
    monkeypatch.setattr(runner, "load_idle_policy", lambda _s, **_k: sentinel)
    real_export, real_interp = runner._SurfaceExportScheduler, runner._InterpretationScheduler

    def _export(settings, *, stop, idle_plan_fn=None):
        seen["export"] = idle_plan_fn
        return real_export(settings, stop=stop)

    def _interp(settings, *, stop, idle_plan_fn=None):
        seen["interpretation"] = idle_plan_fn
        return real_interp(settings, stop=stop)

    monkeypatch.setattr(runner, "_SurfaceExportScheduler", _export)
    monkeypatch.setattr(runner, "_InterpretationScheduler", _interp)
    runner.main(["--env-file", _env_file(tmp_path), "--no-scan", "--dry-dispatch"])
    assert seen == {"export": sentinel, "interpretation": sentinel}


def test_daemons_fall_back_to_active_period_when_idle_plan_raises(tmp_path, caplog):
    """절전 판정이 터져도 데몬은 죽지 않고 기존 주기로 계속 돈다(사유는 남긴다 — 조용한 폴백 금지)."""
    import logging

    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")

    def _boom(_now):
        raise RuntimeError("clock exploded")

    export = runner._SurfaceExportScheduler(
        settings, stop=threading.Event(), idle_plan_fn=_boom
    )
    with caplog.at_level(logging.WARNING, logger="stockbot.app.runner"):
        assert export._next_wait() == runner._DEFAULT_SURFACE_EXPORT_SEC

        stop = _CountingStop(2)
        interp = runner._InterpretationScheduler(settings, stop=stop, idle_plan_fn=_boom)
        calls: list[int] = []
        interp._once = lambda: calls.append(1)
        interp.run()
    assert calls == [1, 1]                       # 재생성 보류 없음(판정 불가 = 기존 거동)
    assert stop.waits == [60.0, 60.0]
    assert [r.msg for r in caplog.records].count("idle_plan_failed") == 3

# ---------- S10-e: PREMARKET 슬롯의 "개장 전 완료" 계약 (2026-09-05) ----------

def _premarket_slots():
    return [slot for slot in runner._SCAN_SLOTS if slot[1] == "PREMARKET"]


def test_premarket_latest_start_is_derived_from_session_open_minus_budget():
    """계약 상수는 리터럴이 아니라 market_session 개장(09:00)에서 실측 예산을 뺀 값이다."""
    from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN

    open_hhmm = KR_CONTINUOUS_OPEN.hour * 100 + KR_CONTINUOUS_OPEN.minute
    assert open_hhmm == runner._KR_OPEN_HHMM
    assert runner._hhmm_minus_minutes(900, 45) == 815
    assert runner._hhmm_minus_minutes(1000, 90) == 830
    derived = runner._hhmm_minus_minutes(
        runner._KR_OPEN_HHMM, runner._PREMARKET_SCAN_BUDGET_MIN
    )
    assert derived == runner._PREMARKET_LATEST_START_HHMM
    with pytest.raises(ValueError):
        runner._hhmm_minus_minutes(30, 45)


def test_every_premarket_slot_can_finish_before_the_open():
    """PREMARKET 라벨 슬롯은 최종 시작 + 소요 예산이 개장을 넘지 않아야 한다(look-ahead 근본).

    STR-13 이후 후보를 만드는 장전 슬롯은 07:00 하나다(08:30 catch-up 은 후보를 만들지 않으므로
    이 계약의 대상이 아니다). 9/4 실측 최장 소요 44m17s 가 예산 안이라는 것도 함께 잠근다.
    """
    slots = _premarket_slots()
    assert [key for key, *_ in slots] == ["premarket"]
    for _key, _mode, start, expiry in slots:
        assert start < expiry
        assert expiry <= runner._hhmm_minus_minutes(
            runner._KR_OPEN_HHMM, runner._PREMARKET_SCAN_BUDGET_MIN
        )
    assert runner._PREMARKET_SCAN_BUDGET_MIN >= 45   # 9/4 실측 최장 장전 스캔 44m17s + 마진
    # 예산이 60분을 넘으면 07:00 시작 + 08:30 catch-up 배치가 성립하지 않는다(계약 붕괴).
    assert runner._PREMARKET_LATEST_START_HHMM >= 800


def test_premarket_slots_do_not_trigger_after_the_latest_start(tmp_path):
    """늦은 부팅(08:20)은 PREMARKET 을 만들지 않고 done-마커만 남긴다 — 개장을 넘길 스캔 차단."""
    sched, calls = _scheduler(tmp_path)
    late = _at(8, 20)
    for key, mode, start, expiry in _premarket_slots():
        assert sched._maybe_scan(key, mode, start, expiry, late) is False
        assert sched._done_marker(key, "20260601").exists()
    assert calls == []
    status = read_json_or_none(sched._slot_status_path("premarket", "20260601"))
    assert status["marker_status"] == "window_elapsed_without_scan"


def test_premarket_slot_still_catches_up_inside_the_pre_open_window(tmp_path):
    """08:05 부팅은 여전히 장전 스캔을 잡는다(계약이 정상 경로를 막지 않는다)."""
    sched, calls = _scheduler(tmp_path)
    key, mode, start, expiry = _premarket_slots()[0]
    assert sched._maybe_scan(key, mode, start, expiry, _at(8, 5)) is True
    assert calls == ["PREMARKET"]


def test_after_open_boot_runs_intraday_only(tmp_path):
    """개장 후 부팅: 슬롯 표를 순서대로 훑어도 장전은 안 돌고 감시 슬롯이 그날을 소유한다."""
    sched, calls = _scheduler(tmp_path)
    now = _at(9, 30)
    for key, mode, start, expiry in runner._SCAN_SLOTS:
        if sched._maybe_scan(key, mode, start, expiry, now):
            break
    assert calls == ["INTRADAY_UPDATE"]
    assert sched._done_marker("premarket", "20260601").exists()  # 장전 슬롯은 스캔 없이 소진


# ---------- S10-d 잔여: 장전 LLM 계획 연속 실패 알림 + 예산 노브 (2026-09-05) ----------

def test_publisher_alerts_once_after_the_failure_threshold_and_rearms_on_success():
    stop = threading.Event()
    alerts: list[str] = []
    calls: list[int] = []

    class Report:
        retryable_candidates = 0

    def publish(_settings):
        calls.append(1)
        if len(calls) <= 4:
            raise RuntimeError("ollama down")
        stop.set()
        return Report()

    publisher = runner._PremarketPlanPublisher(
        Settings({}, "test"),
        stop=stop,
        publish=publish,
        retry_seconds=0.001,
        max_wait_seconds=60.0,
        alert=alerts.append,
        alert_after_failures=3,
    )
    publisher.request()
    publisher.run()

    assert len(calls) == 5
    # 3회차에 딱 1건(4회차는 재알림 없음), 성공 후 복구 통지로 재무장
    assert len(alerts) == 2
    assert "3회 연속 실패" in alerts[0] and "RuntimeError" in alerts[0]
    assert "ollama down" in alerts[0]        # 타입만이 아니라 사유 메시지까지 실린다
    assert "복구" in alerts[1]
    assert publisher._alerted is False


def test_publisher_alert_failure_never_kills_the_daemon():
    stop = threading.Event()
    calls: list[int] = []

    def publish(_settings):
        calls.append(1)
        if len(calls) >= 2:
            stop.set()
        raise RuntimeError("ollama down")

    def _bad_alert(_message):
        raise RuntimeError("telegram down")

    publisher = runner._PremarketPlanPublisher(
        Settings({}, "test"), stop=stop, publish=publish,
        retry_seconds=0.001, max_wait_seconds=60.0,
        alert=_bad_alert, alert_after_failures=2,
    )
    publisher.request()
    publisher.run()  # 알림 sink 가 터져도 데몬은 살아서 정상 종료한다

    assert len(calls) == 2
    assert publisher._alerted is True  # 알림 시도는 1회로 끝나고 재시도로 스팸하지 않는다


def test_publisher_alert_threshold_reads_settings_and_rejects_zero():
    publisher = runner._PremarketPlanPublisher(
        Settings({"SHADOW_LLM_PLAN_ALERT_AFTER_FAILURES": "3"}, "test"),
        stop=threading.Event(),
    )
    assert publisher._alert_after_failures == 3
    assert runner._PremarketPlanPublisher(
        Settings({}, "test"), stop=threading.Event()
    )._alert_after_failures == 10
    with pytest.raises(ValueError, match="ALERT_AFTER_FAILURES"):
        runner._PremarketPlanPublisher(
            Settings({"SHADOW_LLM_PLAN_ALERT_AFTER_FAILURES": "0"}, "test"),
            stop=threading.Event(),
        )


def test_us_scan_markers_older_than_retention_are_pruned(tmp_path, caplog):
    import logging

    settings = Settings({
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "US_DATA_STATE_DIR": str(tmp_path / "us_state"),
    }, "test")
    sched = runner._ScanScheduler(settings, stop=threading.Event())
    us_dir = tmp_path / "us_state" / "scan_markers"
    us_dir.mkdir(parents=True)
    keep = [
        "us_scan.CLOSE.2026-05-30.done",              # ET 거래일은 KST 오늘보다 뒤처진다
        "us_scan.INTRADAY.2026-06-01.1000.done",      # 슬롯 라벨 HHMM 을 날짜로 오독하면 안 된다
        "us_watchlist_policy.v2.CLOSE.2026-05-29.done",
    ]
    drop = [
        "us_scan.CLOSE.2026-04-01.done",
        "us_scan.INTRADAY.2026-04-01.1130.done",
        "us_watchlist_policy.v2.PREMARKET.2026-03-31.done",
    ]
    untouched = "us_scan.CLOSE.no-date.done"          # 날짜를 못 읽으면 건드리지 않는다
    for name in [*keep, *drop, untouched]:
        (us_dir / name).touch()

    with caplog.at_level(logging.INFO, logger="stockbot.app.runner"):
        sched._cleanup_old_markers("20260601")

    assert sorted(p.name for p in us_dir.iterdir()) == sorted([*keep, untouched])
    # 남의 프로세스 산출을 지운 사실은 영수증으로 남는다(조용한 삭제 금지)
    pruned = next(r for r in caplog.records if r.msg == "dated_marker_pruned")
    assert pruned.removed == len(drop) and pruned.cutoff == "2026-05-18"


def test_kr_slot_status_receipts_are_pruned_but_recent_days_survive(tmp_path):
    sched, _ = _scheduler(tmp_path)
    old = sched._marker_dir / "scan.premarket.20260401.status.json"
    recent = sched._marker_dir / "scan.premarket.20260530.status.json"
    today = sched._marker_dir / "scan.premarket.20260601.status.json"
    for path in (old, recent, today):
        path.touch()

    sched._cleanup_old_markers("20260601")

    assert not old.exists()
    # 부팅 직후 표면이 "마지막 관측 슬롯"을 계속 보여야 해서 최근 며칠은 남긴다
    assert recent.exists() and today.exists()


def test_us_marker_dir_follows_an_overridden_kr_state_root(tmp_path):
    """KR 루트만 임시로 돌린 프로세스가 실 운영 US 마커를 지우지 않는다(워커 파생 규칙 복제)."""
    from pathlib import Path

    from stockbot.shared.paths import DATA_STATE_DIR
    from stockbot.shared.us_paths import US_DATA_STATE_DIR

    sched, _ = _scheduler(tmp_path)                  # DATA_STATE_DIR 만 오버라이드
    assert sched._us_marker_dir() == tmp_path / "us" / "state" / "scan_markers"

    default = runner._ScanScheduler(
        Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test"),
        stop=threading.Event(),
    )
    default._state_root = Path(DATA_STATE_DIR)       # 오버라이드 없는 운영 프로세스와 동일
    assert default._us_marker_dir() == Path(US_DATA_STATE_DIR) / "scan_markers"


def test_marker_cleanup_is_noop_when_us_marker_dir_is_absent(tmp_path):
    settings = Settings({
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "US_DATA_STATE_DIR": str(tmp_path / "missing_us"),
    }, "test")
    sched = runner._ScanScheduler(settings, stop=threading.Event())
    sched._cleanup_old_markers("20260601")  # 디렉토리 부재는 조용한 no-op(청소는 매매 경로 아님)
    assert not (tmp_path / "missing_us").exists()


# ---------- S2-B ③: US 주 스캔의 러너 21:00 KST 슬롯 (2026-09-15) ----------

def _us_slot():
    rows = [slot for slot in runner._SCAN_SLOTS if slot[0] == "us_premarket"]
    assert len(rows) == 1
    return rows[0]


def _us_scheduler(tmp_path, *, env_file="env/trade.env"):
    settings = Settings({
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "US_DATA_OBSERVE_DIR": str(tmp_path / "us-observe"),
    }, "test")
    return runner._ScanScheduler(settings, stop=threading.Event(), env_file=env_file)


def _stub_us_child(monkeypatch, *, returncode=0, on_run=None):
    """자식 US 스캔 프로세스 대체(실행 금지). 반환 = (command, kwargs) 호출 로그."""
    calls: list[tuple[list[str], dict]] = []

    def _run(command, **kwargs):
        calls.append((list(command), kwargs))
        if on_run is not None:
            on_run()
        return SimpleNamespace(returncode=returncode, stdout="[us-scan] ok", stderr="")

    monkeypatch.setattr(runner, "run_without_console", _run)
    return calls


def test_us_premarket_slot_is_2100_and_ordered_before_measurement():
    """표 순서 = 우선순위. measurement(1610-2359) 뒤에 두면 그것이 21:00 tick 을 선점한다."""
    keys = [key for key, *_ in runner._SCAN_SLOTS]
    assert keys.index("us_premarket") < keys.index("measurement")
    assert _us_slot() == ("us_premarket", "US_PREMARKET", 2100, 2145)
    # US 모드 라벨은 KR 매니페스트 재발행 대상이 아니다(큐는 KR 시나리오 전용).
    assert "US_PREMARKET" not in runner._MANIFEST_REPUBLISH_SCAN_MODES


def test_us_slot_takes_the_2100_tick_even_with_measurement_still_pending(tmp_path):
    sched, calls = _scheduler(tmp_path)
    now = _at(21, 0)  # 2026-06-01(월) = NYSE 개장일
    for key, mode, start, expiry in runner._SCAN_SLOTS:
        if sched._maybe_scan(key, mode, start, expiry, now):
            break
    assert calls == ["US_PREMARKET"]
    assert sched._done_marker("us_premarket", "20260601").exists()
    assert not sched._done_marker("measurement", "20260601").exists()  # 다음 tick 이 가져간다


def test_us_slot_skips_a_nyse_holiday_and_leaves_a_reason_receipt(tmp_path):
    """휴장일에 돌리면 국면이 CLOSED 라 ``US_CLOSE_*`` 오라벨 산출이 생긴다 — 아예 열지 않는다."""
    sched, calls = _scheduler(tmp_path)
    key, mode, start, expiry = _us_slot()
    holiday = datetime(2026, 7, 3, 21, 0, tzinfo=_KST)  # 7/4(토) 독립기념일의 금요일 관측일

    assert sched._maybe_scan(key, mode, start, expiry, holiday) is False
    assert calls == []
    assert not sched._done_marker(key, "20260703").exists()
    status = read_json_or_none(sched._slot_status_path(key, "20260703"))
    assert (status["status"], status["marker_status"]) == ("skipped", "us_market_closed")


def test_us_slot_does_not_fabricate_an_open_day_when_the_verdict_is_unknown(tmp_path):
    sched, calls = _scheduler(tmp_path)
    sched._us_open_day = lambda _now: None  # type: ignore[method-assign]
    key, mode, start, expiry = _us_slot()

    assert sched._maybe_scan(key, mode, start, expiry, _at(21, 0)) is False
    assert calls == []
    status = read_json_or_none(sched._slot_status_path(key, "20260601"))
    assert status["marker_status"] == "us_open_day_unknown"


def test_us_slot_runs_an_isolated_child_with_the_runner_env_file(tmp_path, monkeypatch):
    """6천 종목 벌크를 매매 프로세스에 올리지 않는다 — 워커와 같은 명령행의 자식 프로세스."""
    _publish_clock(monkeypatch, datetime(2026, 6, 1, 12, 0, tzinfo=UTC))  # 21:00 KST = 08:00 ET
    sched = _us_scheduler(tmp_path)
    candidates_dir, _pattern = sched._us_candidate_glob("2026-06-01")
    artifact = candidates_dir / "US_PREMARKET_2026-06-01.json"

    def _write():
        artifact.parent.mkdir(parents=True, exist_ok=True)
        artifact.write_text('{"run": 1}', encoding="utf-8")

    calls = _stub_us_child(monkeypatch, on_run=_write)
    key, mode, start, expiry = _us_slot()

    assert sched._maybe_scan(key, mode, start, expiry, _at(21, 0)) is True
    assert sched._done_marker(key, "20260601").exists()
    command, kwargs = calls[0]
    assert command[1:] == ["-m", "stockbot.app.us_scan_runner", "--env-file", "env/trade.env"]
    assert kwargs["cwd"] == str(runner._REPO_ROOT)
    assert kwargs["timeout"] == runner._US_SCAN_SUBPROCESS_TIMEOUT_SEC == 2400.0


def test_a_child_that_exits_zero_without_writing_fails_the_slot(tmp_path, monkeypatch):
    """``.us_scan.lock`` 경합 시 자식은 무산출 exit 0 — done 마커를 찍으면 그날이 소진된다."""
    _publish_clock(monkeypatch, datetime(2026, 6, 1, 12, 0, tzinfo=UTC))
    sched = _us_scheduler(tmp_path)
    calls = _stub_us_child(monkeypatch)  # 아무것도 쓰지 않는 자식
    key, mode, start, expiry = _us_slot()

    assert sched._maybe_scan(key, mode, start, expiry, _at(21, 0)) is True  # 시도는 했고
    assert len(calls) == 1
    assert not sched._done_marker(key, "20260601").exists()
    status = read_json_or_none(sched._slot_status_path(key, "20260601"))
    assert (status["status"], status["error_type"]) == ("retrying", "RuntimeError")


def test_a_stale_artifact_does_not_satisfy_the_slot(tmp_path, monkeypatch):
    """옛 산출이 그 자리에 있어도 이번 패스가 다시 쓰지 않았으면 실패다(존재 ≠ 산출)."""
    _publish_clock(monkeypatch, datetime(2026, 6, 1, 12, 0, tzinfo=UTC))
    sched = _us_scheduler(tmp_path)
    candidates_dir, _pattern = sched._us_candidate_glob("2026-06-01")
    artifact = candidates_dir / "US_PREMARKET_2026-06-01.json"
    artifact.parent.mkdir(parents=True, exist_ok=True)
    artifact.write_text('{"run": 0}', encoding="utf-8")
    stale = artifact.stat().st_mtime - 3600
    os.utime(artifact, (stale, stale))
    _stub_us_child(monkeypatch)
    key, mode, start, expiry = _us_slot()

    assert sched._maybe_scan(key, mode, start, expiry, _at(21, 0)) is True
    assert not sched._done_marker(key, "20260601").exists()


def test_a_different_scan_mode_from_the_child_phase_still_satisfies_the_slot(tmp_path, monkeypatch):
    """자식은 mode 를 인자로 받지 않고 **실행 시점 국면**으로 파일명을 정한다.

    21:00 슬롯이 늦게 잡히거나 개장이 당겨지면 같은 패스가 ``US_INTRADAY_<date>.json`` 을 쓴다
    (``us_scan._PHASE_TO_SCAN_MODE``). 부모가 슬롯 라벨로 파일명을 재조립하면 그 패스는 실제로
    산출을 쓰고도 무산출로 읽혀 슬롯이 재시도로 소진된다 — 날짜만 고정하고 이름은 glob 한다.
    """
    _publish_clock(monkeypatch, datetime(2026, 6, 1, 12, 0, tzinfo=UTC))
    sched = _us_scheduler(tmp_path)
    candidates_dir, _pattern = sched._us_candidate_glob("2026-06-01")
    intraday = candidates_dir / "US_INTRADAY_2026-06-01.json"

    def _write():
        intraday.parent.mkdir(parents=True, exist_ok=True)
        intraday.write_text('{"run": 1}', encoding="utf-8")

    _stub_us_child(monkeypatch, on_run=_write)
    key, mode, start, expiry = _us_slot()

    assert sched._maybe_scan(key, mode, start, expiry, _at(21, 0)) is True
    assert sched._done_marker(key, "20260601").exists()


def test_a_yesterday_dated_artifact_never_satisfies_todays_slot(tmp_path, monkeypatch):
    """날짜는 여전히 고정 축이다 — 어제 자 파일을 이번 패스가 다시 써도 오늘 산출이 아니다."""
    _publish_clock(monkeypatch, datetime(2026, 6, 1, 12, 0, tzinfo=UTC))
    sched = _us_scheduler(tmp_path)
    candidates_dir, _pattern = sched._us_candidate_glob("2026-06-01")
    yesterday = candidates_dir / "US_PREMARKET_2026-05-29.json"

    def _write():
        yesterday.parent.mkdir(parents=True, exist_ok=True)
        yesterday.write_text('{"run": 1}', encoding="utf-8")

    _stub_us_child(monkeypatch, on_run=_write)
    key, mode, start, expiry = _us_slot()

    assert sched._maybe_scan(key, mode, start, expiry, _at(21, 0)) is True
    assert not sched._done_marker(key, "20260601").exists()


def test_a_child_failure_goes_through_the_existing_retry_and_give_up_path(tmp_path, monkeypatch):
    _publish_clock(monkeypatch, datetime(2026, 6, 1, 12, 0, tzinfo=UTC))
    sched = _us_scheduler(tmp_path)
    alerts: list[str] = []
    sched._alert = alerts.append
    _stub_us_child(monkeypatch, returncode=2)
    key, mode, start, expiry = _us_slot()

    for minute in range(runner._MAX_SCAN_TRIES):
        assert sched._maybe_scan(key, mode, start, expiry, _at(21, minute)) is True
    assert not sched._done_marker(key, "20260601").exists()  # give-up 은 마커를 남기지 않는다
    assert len(alerts) == 1
    status = read_json_or_none(sched._slot_status_path(key, "20260601"))
    assert status["status"] == "gave_up"


# ---------- STR-13 일과표 재배치 (STRATEGY.md §12, 2026-09-15) ----------

def _slot(key):
    rows = [row for row in runner._SCAN_SLOTS if row[0] == key]
    assert len(rows) == 1, f"{key} 슬롯이 표에 정확히 1개여야 한다: {rows}"
    return rows[0]


def test_the_kr_day_table_matches_strategy_section_12():
    """§12 일과표 = 07:00 주 스캔 · 08:30 catch-up · 장중 3슬롯 감시 · 21:00 US · 일요일 10:00 회고."""
    assert _slot("premarket")[1:] == ("PREMARKET", 700, runner._PREMARKET_LATEST_START_HHMM)
    # 창이 1분이면 그 분에 tick 이 다른 슬롯을 물었거나 폴 간격이 어긋난 날 catch-up 이 영영
    # 안 돈다(하루치 lease 소비자라 그날 공시 신선화 0). 시작 08:30 · 만료 08:50.
    assert _slot("premarket_catchup")[1:] == ("PREMARKET_CATCHUP", 830, 850)
    assert runner._hhmm_minus_minutes(
        runner._KR_OPEN_HHMM, runner._KR_CATCHUP_LEAD_MIN,
    ) == runner._CATCHUP_START_HHMM
    assert runner._CATCHUP_LATEST_START_HHMM > runner._CATCHUP_START_HHMM
    assert runner._CATCHUP_LATEST_START_HHMM < runner._KR_OPEN_HHMM   # 개장 전에 시작한다
    assert [row[0] for row in runner._SCAN_SLOTS if row[1] == "INTRADAY_UPDATE"] == [
        "orb0906", "intraday1", "intraday2",
    ]
    assert [row[2] for row in runner._SCAN_SLOTS if row[1] == "INTRADAY_UPDATE"] == [906, 1000, 1130]
    assert _slot("us_premarket")[1:] == ("US_PREMARKET", 2100, 2145)
    assert _slot("weekly_review")[1:] == ("WEEKLY_REVIEW", 1000, 1200)
    # 구 06:30/08:00 장전 2슬롯은 표에서 사라졌다(하나로 통합).
    assert "premarket_early" not in [row[0] for row in runner._SCAN_SLOTS]


def test_intraday_slots_are_update_only_and_premarket_is_not():
    """장중 감시 슬롯만 큐 신규 적재를 막는다(§12 "신규 후보 추가가 아니라 갱신·rescue")."""
    assert set(runner._UPDATE_ONLY_SCAN_MODES) == {"INTRADAY_UPDATE"}
    assert "PREMARKET" not in runner._UPDATE_ONLY_SCAN_MODES
    # 큐 레코드가 새 scenario_id 를 얻는 두 모드는 승인 매니페스트를 다시 발행해야 한다.
    assert set(runner._MANIFEST_REPUBLISH_SCAN_MODES) == {"PREMARKET", "INTRADAY_UPDATE"}


def test_update_only_flag_reaches_execute_live_scan(tmp_path, monkeypatch):
    """슬롯 모드 → execute_live_scan(enqueue_update_only) 실배선 + profile 은 INTRADAY 로 해소."""
    settings = Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test")
    sched = runner._ScanScheduler(settings, stop=threading.Event())
    seen: list[dict] = []
    import stockbot.app.scan.scan_runner as scan_runner

    monkeypatch.setattr(scan_runner, "_install_scan_net_timeout", lambda: None)
    monkeypatch.setattr(
        scan_runner, "execute_live_scan",
        lambda _settings, **kw: seen.append(kw) or SimpleNamespace(),
    )
    sched._run_scan("INTRADAY_UPDATE")
    sched._run_scan("PREMARKET")
    assert [kw["enqueue_update_only"] for kw in seen] == [True, False]
    assert seen[0]["profile"] is scan_runner.resolve_runnable_scan_profile("INTRADAY")
    assert seen[1]["profile"] is scan_runner.resolve_runnable_scan_profile("PREMARKET")


def test_sunday_opens_only_the_weekly_review_slot(tmp_path, monkeypatch):
    """일요일 tick 은 회고 슬롯만 연다(매매 슬롯 0) — 평일 tick 은 그 반대."""
    sched, calls = _scheduler(tmp_path)
    triggered: list[tuple] = []
    sched._maybe_scan = (  # type: ignore[method-assign]
        lambda key, mode, start, expiry, now: triggered.append((key, mode)) or True
    )
    sched._wait = lambda _s: None  # type: ignore[method-assign]
    sunday = datetime(2026, 6, 7, 10, 0, tzinfo=_KST)      # 2026-06-07 = Sunday
    monkeypatch.setattr(runner, "datetime", _FrozenDatetime(sunday))
    sched._run_cycle()
    assert triggered == [("weekly_review", "WEEKLY_REVIEW")]

    triggered.clear()
    monkeypatch.setattr(runner, "datetime", _FrozenDatetime(datetime(2026, 6, 1, 7, 0, tzinfo=_KST)))
    sched._run_cycle()
    assert triggered == [("premarket", "PREMARKET")]
    assert calls == []


def test_saturday_opens_nothing(tmp_path, monkeypatch):
    """토요일은 매매도 회고도 없다(회고 입력은 일요일에 확정된다)."""
    sched, _calls = _scheduler(tmp_path)
    triggered: list[tuple] = []
    sched._maybe_scan = (  # type: ignore[method-assign]
        lambda key, mode, start, expiry, now: triggered.append((key, mode)) or True
    )
    sched._wait = lambda _s: None  # type: ignore[method-assign]
    monkeypatch.setattr(runner, "datetime", _FrozenDatetime(datetime(2026, 6, 6, 10, 0, tzinfo=_KST)))
    sched._run_cycle()
    assert triggered == []


class _FrozenDatetime:
    """``runner.datetime`` 대역 — ``now`` 만 고정하고 나머지는 표준 datetime 에 위임한다.

    datetime 을 상속하지 않는 이유: ``strptime`` 이 ``cls(*args)`` 로 생성자를 부르므로
    서브클래스로 시각을 고정하면 마커 청소 경로가 TypeError 로 죽는다.
    """

    def __init__(self, frozen: datetime) -> None:
        self._frozen = frozen

    def now(self, tz=None):
        return self._frozen if tz is None else self._frozen.astimezone(tz)

    def __getattr__(self, name):
        return getattr(datetime, name)


def test_weekly_review_slot_writes_before_it_notifies(tmp_path, monkeypatch):
    """durable-before-notify: 회고 산출이 먼저, 텔레그램 요약이 뒤. 알림 실패는 삼킨다."""
    settings = Settings({
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "ledger"),
        "DATA_LEARNING_DIR": str(tmp_path / "learning"),
    }, "test")
    order: list[str] = []
    sched = runner._ScanScheduler(
        settings, stop=threading.Event(),
        notify=lambda _msg: order.append("notify") or (_ for _ in ()).throw(RuntimeError("boom")),
    )
    import stockbot.learning.measurement.weekly_review as wr

    monkeypatch.setattr(
        wr, "refresh_weekly_review",
        lambda **kw: order.append("write") or {"week": "2026-W23", "forced_agenda": []},
    )
    monkeypatch.setattr(wr, "format_weekly_review_message", lambda _review: "요약")
    sched._run_scan("WEEKLY_REVIEW")      # 알림 예외가 밖으로 나오지 않는다
    assert order == ["write", "notify"]
