"""Runner (single trade-process entry point) — offline boot dispatch + scan scheduler.

No network: the trade loop is exercised only via --dry-dispatch (boot + mode resolve,
no loop run) and the scan scheduler's _run_scan is monkeypatched (marker/window/catch-up
logic only).
"""
from __future__ import annotations

import inspect
import threading
from datetime import datetime
from zoneinfo import ZoneInfo

import pytest
from trade.infra import runner
from trade.infra.runtime.runtime_manifest import DESIRED_RUNNING, read_runtime_manifest
from trade.infra.runtime.supervisor import SupervisorReport
from trade.shared.utils.env_loader import Settings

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
        def __init__(self, _settings, *, stop, alert=None):
            captured["scan_alert"] = alert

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

    monkeypatch.setattr(runner.threading.Thread, "start", lambda self: None)
    monkeypatch.setattr(runner, "_ScanScheduler", FakeScanScheduler)
    monkeypatch.setattr(runner, "_prepare_scan_dependencies", lambda _settings: None)
    monkeypatch.setattr(
        "surface.telegram.notifier.TelegramNotifier", FakeTelegramNotifier
    )
    monkeypatch.setattr(
        "surface.telegram.notifier.BackgroundNotifier", FakeBackgroundNotifier
    )
    monkeypatch.setattr("trade.infra.notify.make_alert_sink", fake_make_alert_sink)
    monkeypatch.setattr("trade.infra.runtime.supervisor.supervise", fake_supervise)

    runner.main([
        "--env-file",
        _env_file(tmp_path, mode=mode, kis_env=kis_env, base=base),
    ])

    assert alerts == ["SUPERVISOR HALTED: test crash storm"]
    assert captured["durable_log"] == tmp_path / "logs" / partition_name / "alerts.jsonl"
    assert captured["telegram_timeout"] == 4.0
    assert captured["flush_timeout"] == 10.0
    assert captured["scan_alert"] is captured["alert_sink"]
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
    # premarket window 0830-1520; 09:00 is inside.
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 0)) is True
    assert calls == ["PREMARKET"]
    # second call same day -> done marker present -> no re-run
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 5)) is False
    assert calls == ["PREMARKET"]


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
    # premarket 0830-1520: booting late at 14:00 (still in window, not done) -> catch-up fires once
    assert sched._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(14, 0)) is True
    assert calls == ["PREMARKET"]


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

    sched2, calls2 = _scheduler(tmp_path)  # restart: fresh _tries, working scan
    assert sched2._maybe_scan("premarket", "PREMARKET", 830, 1520, _at(9, 15)) is True
    assert calls2 == ["PREMARKET"]
    assert sched2._done_marker("premarket", "20260601").exists()  # success -> marker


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

    from trade.infra import scan_runner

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
        "trade.entry.scenario_intake.reintake_latest_candidate_file", _capture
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
        "trade.entry.scenario_intake.reintake_latest_candidate_file", _boom
    )
    n = runner._FAILURE_REWARN_EVERY
    levels: list[str] = []
    with caplog.at_level(logging.DEBUG, logger="trade.infra.runner"):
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
        "trade.entry.scenario_intake.reintake_latest_candidate_file",
        lambda *_a, **_k: {"attempted": 0, "enqueued_new": 0},
    )
    sched._run_once()
    assert sched._fail_count == 0
