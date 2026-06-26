"""Tests for the crash-restart supervisor (v3_trader/runtime/supervisor.py, S0c).

The supervisor is the in-process layer that makes the synthetic software stop tolerable:
a transient crash self-heals (restart + boot-rehydrate re-arms stops), but a crash STORM
trips a circuit breaker instead of hammering the broker forever.
"""
from __future__ import annotations

import pytest

from engine.orchestration.runtime.supervisor import SupervisorParams, supervise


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
