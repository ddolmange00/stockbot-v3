"""Crash-restart supervisor (Phase 5D-2b-3, S0c).

Loop-agnostic, in-process. Runs a target entrypoint and RESTARTS it on crash with
exponential backoff, guarded by a crash-loop circuit breaker: more than ``max_restarts``
crashes within ``window_sec`` trips the breaker — the supervisor stops restarting,
fires a CRITICAL alert, and returns. This is the in-process layer that makes the
SYNTHETIC software stop tolerable (memory project-b3-3-design-blockers): a transient
crash self-heals (the loop re-boots and boot-rehydrate re-arms each position's stop),
but a deterministically-crashing loop is NOT hammered into the broker forever (which
would burn the token quota, spam orders, or thrash).

Contract for the target:
  * a CLEAN RETURN = an intentional stop (operator shutdown / max passes reached) →
    the supervisor does NOT restart;
  * an ``Exception`` = a crash → restart with backoff (until the breaker trips);
  * ``KeyboardInterrupt`` / ``SystemExit`` propagate unchanged (operator stop) — never
    swallowed, never restarted.

S10-c judgement (2026-09-05): the supervisor stays exception-AGNOSTIC. A 9/4 crash was a
transient Windows file-contention denial (EACCES on ``data/state/scenario_queue.json``) that the
store mislabelled as corruption; the fix is upstream — the bounded contention retry at the single
JSON read/write choke point (``trade/shared/utils/atomic_json.retry_transient_access``), which
absorbs the class BEFORE it becomes an exception. No transient-exception allowlist is added here:
teaching this loop-agnostic breaker about domain exception types would both break its contract and
exempt a PERSISTENTLY locked state file from the breaker — and a file that stays denied for the
whole retry budget IS a halt-worthy condition an operator must see, not something to restart
around forever.

Pure of hidden clocks: ``now_fn`` (monotonic), ``sleep_fn`` and ``alert`` are injected
so the backoff/window/breaker logic is deterministically testable. The OS-level layer
(launchd KeepAlive, for restart-after-hard-death) is deferred to b3-④ when there is a
real loop entrypoint to point it at — adding it now would be dangling config.
"""
from __future__ import annotations

import time
from collections.abc import Callable
from dataclasses import dataclass

from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

__all__ = ["SupervisorParams", "SupervisorReport", "supervise"]


@dataclass(frozen=True)
class SupervisorParams:
    """Crash-loop guard tuning. Defaults are conservative for an attended shakeout."""

    max_restarts: int = 5          # crashes within the window before the breaker trips
    window_sec: float = 300.0      # rolling crash-count window
    backoff_base_sec: float = 2.0  # backoff = base * 2**(crashes_in_window - 1), capped
    backoff_max_sec: float = 60.0

    def __post_init__(self) -> None:
        if self.max_restarts < 1:
            raise ValueError(f"max_restarts must be >= 1, got {self.max_restarts}")
        if self.window_sec <= 0 or self.backoff_base_sec < 0 or self.backoff_max_sec < 0:
            raise ValueError("window/backoff seconds must be non-negative (window > 0)")


@dataclass(frozen=True)
class SupervisorReport:
    """Outcome of a supervise() run. Pure observability."""

    runs: int            # how many times the target was started
    crashes: int         # total crashes (exceptions) observed
    halted: bool         # True iff the crash-loop circuit breaker tripped
    halt_reason: str | None


def supervise(
    target: Callable[[], None],
    *,
    params: SupervisorParams | None = None,
    now_fn: Callable[[], float] = time.monotonic,
    sleep_fn: Callable[[float], None] = time.sleep,
    alert: Callable[[str], None] | None = None,
) -> SupervisorReport:
    """Run ``target`` under crash-restart supervision. See module docstring for the contract."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    p = params or SupervisorParams()
    crash_times: list[float] = []
    runs = 0
    crashes = 0

    while True:
        runs += 1
        try:
            target()
        except (KeyboardInterrupt, SystemExit):
            raise  # operator stop — propagate, never restart
        except Exception as exc:  # a crash of any kind must be caught + restarted
            crashes += 1
            now = now_fn()
            crash_times.append(now)
            # keep only crashes within the rolling window (so isolated crashes over a long
            # uptime never trip the breaker — only a genuine crash STORM does)
            crash_times[:] = [t for t in crash_times if now - t <= p.window_sec]
            in_window = len(crash_times)
            log.error(
                "supervisor_target_crashed",
                extra={"crashes_in_window": in_window, "error": repr(exc)},
            )
            if in_window >= p.max_restarts:
                reason = (
                    f"{in_window} crashes within {p.window_sec:.0f}s "
                    f"(>= max_restarts {p.max_restarts}) — circuit breaker tripped"
                )
                log.critical("supervisor_halted", extra={"reason": reason})
                if alert is not None:
                    alert(
                        f"SUPERVISOR HALTED: {reason}. Loop NOT restarted — "
                        f"manual intervention required (positions are software-stopped only)."
                    )
                return SupervisorReport(
                    runs=runs, crashes=crashes, halted=True, halt_reason=reason
                )
            backoff = min(p.backoff_max_sec, p.backoff_base_sec * (2 ** (in_window - 1)))
            if alert is not None:
                alert(
                    f"loop crashed ({exc!r}); restarting in {backoff:.0f}s "
                    f"(crash {in_window}/{p.max_restarts} in window)"
                )
            sleep_fn(backoff)
            continue
        else:
            return SupervisorReport(runs=runs, crashes=crashes, halted=False, halt_reason=None)
