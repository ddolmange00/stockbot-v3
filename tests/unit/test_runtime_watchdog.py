from __future__ import annotations

from datetime import UTC, datetime, timedelta

from trade.infra.runtime.runtime_manifest import (
    DESIRED_MANAGE_ONLY,
    RuntimeIdentity,
    mark_runtime_stopped,
    update_runtime_component,
    update_runtime_desired_state,
    write_runtime_running,
)
from trade.infra.runtime.runtime_watchdog import run_watchdog_once
from trade.shared.utils.atomic_json import read_json_or_none

_NOW = datetime(2026, 7, 21, 3, 0, tzinfo=UTC)
_IDENTITY = RuntimeIdentity(
    code_digest="code-a", config_digest="config-a", schema_digest="schema-a",
    dependency_digest="deps-a", strategy_roster_digest="roster-a",
)


def _running(tmp_path):
    return write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-a",
        pid=123,
        process_started_at_utc="2026-07-21T02:00:00+00:00",
        expected_loops=("observe",),
        expected_threads=("scan",),
        now_utc="2026-07-21T02:00:00+00:00",
        identity=_IDENTITY,
    )


def test_dead_expected_runtime_records_attempt_before_restart(tmp_path):
    _running(tmp_path)
    observed_attempts: list[int] = []

    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: False,
        heartbeat_reader=lambda _loop: None,
        restart=lambda: observed_attempts.append(1) or True,
    )

    assert result.status == "restarted"
    assert observed_attempts == [1]
    assert result.attempts_in_window == 1


def test_desired_stopped_never_restarts(tmp_path):
    _running(tmp_path)
    mark_runtime_stopped(tmp_path, boot_id="boot-a", now_utc=_NOW.isoformat())
    calls: list[int] = []

    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: False,
        heartbeat_reader=lambda _loop: None,
        restart=lambda: calls.append(1) or True,
    )

    assert result.status == "stopped"
    assert calls == []


def test_manage_only_runtime_is_still_supervised_and_restarted_if_dead(tmp_path):
    _running(tmp_path)
    update_runtime_desired_state(tmp_path, desired_state=DESIRED_MANAGE_ONLY)
    calls: list[int] = []

    result = run_watchdog_once(
        tmp_path, now=_NOW, identity_alive=lambda _m: False,
        heartbeat_reader=lambda _loop: None,
        restart=lambda: calls.append(1) or True,
    )

    assert result.status == "restarted"
    assert calls == [1]


def test_damaged_control_request_is_fail_closed_without_killing_watchdog(tmp_path):
    from trade.infra.runtime import runtime_watchdog as mod

    request_dir = tmp_path / "runtime_control" / "requests"
    request_dir.mkdir(parents=True)
    (request_dir / "poison.json").write_text("{damaged", encoding="utf-8")

    handled, error = mod._consume_runtime_controls_safely(tmp_path)

    assert handled == 0
    assert error == "runtime control ledger unreadable: JSONDecodeError"
    health = read_json_or_none(tmp_path / "runtime_control_health.json")
    assert health["status"] == "ERROR"
    assert read_json_or_none(tmp_path / "entry_pause.json") is None

    _running(tmp_path)
    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: True,
        heartbeat_reader=lambda _loop: {
            "pid": 123, "status": "running", "at_utc": _NOW.isoformat(),
        },
        restart=lambda: False,
    )
    assert result.status == "healthy"


def test_live_process_with_stale_heartbeat_alerts_but_does_not_force_restart(tmp_path):
    _running(tmp_path)
    calls: list[int] = []

    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: True,
        heartbeat_reader=lambda _loop: {
            "pid": 123,
            "status": "running",
            "at_utc": (_NOW - timedelta(minutes=10)).isoformat(),
        },
        restart=lambda: calls.append(1) or True,
        stale_after_sec=180.0,
    )

    assert result.status == "stale_alive"
    assert calls == []


def test_healthy_runtime_replaces_stale_restart_result_in_durable_state(tmp_path):
    _running(tmp_path)
    run_watchdog_once(
        tmp_path,
        now=_NOW - timedelta(seconds=1),
        identity_alive=lambda _m: False,
        heartbeat_reader=lambda _loop: None,
        restart=lambda: False,
    )

    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: True,
        heartbeat_reader=lambda _loop: {
            "pid": 123,
            "status": "running",
            "at_utc": _NOW.isoformat(),
        },
        restart=lambda: True,
    )

    assert result.status == "healthy"
    state = read_json_or_none(tmp_path / "runtime_watchdog.json")
    assert state["last_result"] == "healthy"
    assert state["updated_at_utc"] == _NOW.isoformat()


def test_old_boot_heartbeat_is_not_accepted_as_current_health(tmp_path):
    _running(tmp_path)
    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: True,
        heartbeat_reader=lambda _loop: {
            "pid": 122,
            "status": "running",
            "at_utc": (_NOW - timedelta(seconds=1)).isoformat(),
        },
        restart=lambda: True,
    )
    assert result.status == "heartbeat_mismatch"


def test_breaker_halts_after_bounded_dead_process_restarts(tmp_path):
    _running(tmp_path)
    calls: list[int] = []
    for i in range(5):
        result = run_watchdog_once(
            tmp_path,
            now=_NOW + timedelta(seconds=i),
            identity_alive=lambda _m: False,
            heartbeat_reader=lambda _loop: None,
            restart=lambda: calls.append(1) or False,
            max_restarts=3,
            restart_window_sec=300.0,
        )

    assert result.status == "halted"
    assert len(calls) == 3
    assert result.attempts_in_window == 3


def test_manifest_halted_scanner_is_surfaced_while_process_is_alive(tmp_path):
    _running(tmp_path)
    update_runtime_component(tmp_path, pid=123, component="scan", status="halted")
    result = run_watchdog_once(
        tmp_path,
        now=_NOW,
        identity_alive=lambda _m: True,
        heartbeat_reader=lambda _loop: {
            "pid": 123,
            "status": "running",
            "at_utc": _NOW.isoformat(),
        },
        restart=lambda: True,
    )
    assert result.status == "component_halted"


def test_os_pid_reuse_with_different_start_time_is_not_alive(tmp_path, monkeypatch):
    from subprocess import CompletedProcess

    from trade.infra.runtime import runtime_watchdog as mod

    manifest = _running(tmp_path)
    monkeypatch.setattr(mod.os, "kill", lambda _pid, _sig: None)

    def fake_run(args, **_kwargs):
        if "command=" in args:
            return CompletedProcess(args, 0, stdout=".venv/bin/python -m trade.infra.runner\n")
        return CompletedProcess(args, 0, stdout="Tue Jul 21 12:00:00 2026\n")

    monkeypatch.setattr(mod.subprocess, "run", fake_run)
    assert mod._process_identity_alive(manifest) is False


def test_restart_command_requires_new_live_manifest(tmp_path):
    from subprocess import CompletedProcess

    from trade.infra.runtime import runtime_watchdog as mod

    old = _running(tmp_path)
    new = write_runtime_running(
        tmp_path,
        mode="shadow",
        boot_id="boot-b",
        pid=456,
        process_started_at_utc="2026-07-21T03:00:00+00:00",
        expected_loops=("observe",),
        expected_threads=("scan",),
        identity=_IDENTITY,
        now_utc="2026-07-21T03:00:00+00:00",
    )
    manifests = iter((old, new))

    assert mod._restart_runtime_and_verify(
        tmp_path,
        tmp_path,
        command_runner=lambda *_a, **_k: CompletedProcess([], 0),
        manifest_reader=lambda _p: next(manifests),
        identity_alive=lambda manifest: manifest.boot_id == "boot-b",
        sleep_fn=lambda _s: None,
        verify_attempts=2,
    ) is True


def test_controlled_stop_signals_exact_pid_and_requires_observed_death(tmp_path):
    from trade.infra.runtime import runtime_watchdog as mod

    manifest = _running(tmp_path)
    alive = iter((True, False))
    signals = []

    stopped, detail = mod._stop_runtime_and_verify(
        manifest, identity_alive=lambda _m: next(alive),
        signal_sender=lambda pid, sig: signals.append((pid, sig)),
        sleep_fn=lambda _seconds: None,
    )

    assert stopped is True
    assert signals and signals[0][0] == manifest.pid
    assert "stopped" in detail


def test_shadow_exposure_counts_are_read_from_partitioned_durable_book(tmp_path):
    from trade.infra.runtime import runtime_watchdog as mod
    from trade.shared.utils.atomic_json import write_json

    manifest = _running(tmp_path)
    log_root = tmp_path / "ledger"
    write_json(log_root / "counterfactual" / "shadow_book.json", {
        "positions": {"p1": {}, "p2": {}},
        "pending_limits": {"l1": {}}, "plans": {"plan1": {}},
    })

    assert mod._durable_exposure_counts(
        tmp_path, manifest, log_root=log_root,
    ) == (2, 2)


def test_restart_command_exit_zero_is_failure_when_process_does_not_persist(tmp_path):
    from subprocess import CompletedProcess

    from trade.infra.runtime import runtime_watchdog as mod

    old = _running(tmp_path)
    assert mod._restart_runtime_and_verify(
        tmp_path,
        tmp_path,
        command_runner=lambda *_a, **_k: CompletedProcess([], 0),
        manifest_reader=lambda _p: old,
        identity_alive=lambda _manifest: False,
        sleep_fn=lambda _s: None,
        verify_attempts=2,
    ) is False


def test_watchdog_alert_episode_is_deduplicated_until_health_recovers(tmp_path):
    from trade.infra.runtime import runtime_watchdog as mod

    incident = "boot-a:stale_alive"
    assert mod._alert_already_sent(tmp_path, incident) is False
    mod._mark_alert_sent(tmp_path, incident)
    assert mod._alert_already_sent(tmp_path, incident) is True
    mod._mark_alert_sent(tmp_path, None)
    assert mod._alert_already_sent(tmp_path, incident) is False
