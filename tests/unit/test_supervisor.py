"""Tests for the crash-restart supervisor (trade/infra/runtime/supervisor.py, S0c).

The supervisor is the in-process layer that makes the synthetic software stop tolerable:
a transient crash self-heals (restart + boot-rehydrate re-arms stops), but a crash STORM
trips a circuit breaker instead of hammering the broker forever.
"""
from __future__ import annotations

import pytest

from stockbot.app.runtime.supervisor import SupervisorParams, supervise


def _target(behaviors):
    """A target that does behaviors[i] on call i ('crash' raises, 'return' returns), then
    returns cleanly once the list is exhausted. Returns (run_fn, calls_counter)."""
    calls = {"n": 0}

    def run() -> None:
        i = calls["n"]
        calls["n"] += 1
        action = behaviors[i] if i < len(behaviors) else "return"
        if action == "crash":
            raise RuntimeError(f"boom{i}")
        if action == "ki":
            raise KeyboardInterrupt
        # else: clean return

    return run, calls


def _clock(step: float = 1.0, start: float = 1000.0):
    t = {"v": start}

    def now() -> float:
        v = t["v"]
        t["v"] += step
        return v

    return now


def test_clean_return_does_not_restart():
    run, calls = _target(["return"])
    sleeps: list[float] = []
    report = supervise(run, now_fn=_clock(), sleep_fn=sleeps.append)
    assert report.runs == 1
    assert report.crashes == 0
    assert report.halted is False
    assert sleeps == []
    assert calls["n"] == 1


def test_crash_then_clean_restarts_once():
    run, _ = _target(["crash", "return"])
    sleeps: list[float] = []
    report = supervise(
        run, params=SupervisorParams(backoff_base_sec=2.0), now_fn=_clock(), sleep_fn=sleeps.append
    )
    assert report.runs == 2
    assert report.crashes == 1
    assert report.halted is False
    assert sleeps == [2.0]  # one backoff before the successful restart


def test_crash_loop_trips_circuit_breaker():
    run, _ = _target(["crash"] * 10)  # always crashes
    alerts: list[str] = []
    report = supervise(
        run,
        params=SupervisorParams(max_restarts=3, backoff_base_sec=1.0),
        now_fn=_clock(),
        sleep_fn=lambda _s: None,
        alert=alerts.append,
    )
    assert report.halted is True
    assert report.runs == 3
    assert report.crashes == 3
    assert any("HALTED" in a for a in alerts)
    assert report.halt_reason is not None


def test_keyboard_interrupt_propagates_not_restarted():
    run, calls = _target(["ki"])
    with pytest.raises(KeyboardInterrupt):
        supervise(run, now_fn=_clock(), sleep_fn=lambda _s: None)
    assert calls["n"] == 1  # not restarted


def test_backoff_is_exponential_and_capped():
    run, _ = _target(["crash"] * 10)
    sleeps: list[float] = []
    supervise(
        run,
        params=SupervisorParams(max_restarts=5, backoff_base_sec=2.0, backoff_max_sec=10.0),
        now_fn=_clock(step=1.0),  # all crashes within the window
        sleep_fn=sleeps.append,
    )
    # crashes 1..4 sleep (2,4,8,16->capped 10); crash 5 trips the breaker (no sleep)
    assert sleeps == [2.0, 4.0, 8.0, 10.0]


def test_isolated_crashes_outside_window_never_trip_breaker():
    # crashes spaced far apart (1000s) with a 300s window -> each prunes the prior,
    # in_window stays 1, the breaker never trips even with max_restarts=2
    run, _ = _target(["crash", "crash", "return"])
    sleeps: list[float] = []
    report = supervise(
        run,
        params=SupervisorParams(max_restarts=2, window_sec=300.0, backoff_base_sec=2.0),
        now_fn=_clock(step=1000.0),
        sleep_fn=sleeps.append,
    )
    assert report.halted is False
    assert report.runs == 3
    assert report.crashes == 2
    assert sleeps == [2.0, 2.0]  # each crash isolated -> in_window=1 -> base backoff each time


def test_bad_params_rejected():
    with pytest.raises(ValueError):
        SupervisorParams(max_restarts=0)
    with pytest.raises(ValueError):
        SupervisorParams(window_sec=0)


# ---------------------------------------------------------------------------
# S10-c 회귀: 감독 대상이 파일 경합으로 크래시하지 않는다.
# 9/4 03:34:49Z 실가동 재현 — 관찰 패스가 시나리오 큐를 읽다 [Errno 13] 을 받고
# ScenarioStoreError("... file corrupt") 로 크래시 → supervisor 재기동까지 갔다.
# 근본 수리는 atomic_json 의 경합 재시도이므로, 여기선 "그 경로가 이제 크래시를
# 만들지 않는다"와 "그럼에도 브레이커 계약은 그대로다"를 함께 잠근다.
# ---------------------------------------------------------------------------

def test_transient_file_contention_no_longer_crashes_the_supervised_target(
    tmp_path, monkeypatch,
):
    from stockbot.scenario.scenario_queue import ScenarioQueueStore
    from stockbot.shared.utils import atomic_json

    path = tmp_path / "scenario_queue.json"
    path.write_text('{"version": 1, "records": [], "cooldowns": {}}', encoding="utf-8")
    real_open = atomic_json.Path.open
    denials = {"n": 0}

    def flaky_open(self, *args, **kwargs):
        if self == path and denials["n"] < 2:      # 다른 writer 가 잠깐 쥔 구간
            denials["n"] += 1
            raise PermissionError(13, "Permission denied")
        return real_open(self, *args, **kwargs)

    monkeypatch.setattr(atomic_json, "_IS_WINDOWS", True)
    monkeypatch.setattr(atomic_json.Path, "open", flaky_open)
    monkeypatch.setattr(atomic_json.time, "sleep", lambda _s: None)

    def observe_pass() -> None:
        ScenarioQueueStore(path, lock_path=tmp_path / "q.lock").active_records()

    report = supervise(observe_pass, now_fn=_clock(), sleep_fn=lambda _s: None)

    assert report.crashes == 0 and report.runs == 1 and not report.halted
    assert denials["n"] == 2      # 경합은 실제로 발생했고 재시도가 흡수했다


def test_persistently_locked_state_file_still_counts_toward_the_breaker():
    """경합 재시도를 소진한 실패는 여전히 크래시다 — 브레이커를 우회시키지 않는다(S10-c 판정).

    영구 잠금은 운영자가 봐야 하는 정지 조건이지, 무한 재기동으로 감출 대상이 아니다.
    """
    from stockbot.scenario.scenario_queue import ScenarioStoreUnavailableError

    def always_contended() -> None:
        raise ScenarioStoreUnavailableError("TRANSIENT_ACCESS_DENIED: still denied")

    report = supervise(
        always_contended,
        params=SupervisorParams(max_restarts=2, window_sec=300.0, backoff_base_sec=0.0),
        now_fn=_clock(step=1.0),
        sleep_fn=lambda _s: None,
    )
    assert report.halted and report.crashes == 2
