"""KIS client-side call rate limiter + rolling call counter (P2-4 / P2-7).

A per-process throttle shared by EVERY KIS call a process makes. KIS rate-limits a
single app key process-wide (EGW00201), so the limiter is constructed ONCE per
process and injected into every :class:`~engine.shared.kis.transport.KisTransport`. In the
trader the read-only client (snapshots) and the order client (submissions) share
ONE instance via :class:`~engine.orchestration.runtime.live_boot.LiveRuntime`, so the process
budget is honoured rather than double-counted; the scanner builds its own.

Two INDEPENDENT behaviours:

  1. REACTIVE cooldown (active whenever a limiter is injected, default ON):
     when the transport receives a KIS rate-limit code it calls
     :meth:`note_rate_limited`; the next :meth:`acquire` calls in this process then
     wait out a short, bounded cooldown. This turns the existing blind per-call
     retry — which re-issues calls while already over the limit and AMPLIFIES the
     storm (transport.py backoff) — into a process-wide brake. note_rate_limited
     only ever DELAYS the next call; it never itself re-sends a request, so it adds
     no double-submit risk. (The transport's own retry loop is what re-issues a
     request on an rt_cd rate-limit/token-expiry code; for the ORDER POST path that
     retry's correctness is the order client's concern — it reconciles against
     broker truth and never relies on "still flat" — and is independent of this
     limiter. See transport.py for the retry; that order re-POST behaviour is a
     pre-existing transport property, not introduced here.)

  2. PROACTIVE cap (opt-in via ``max_calls_per_sec``; default ``None`` = disabled):
     a min-interval spacer that caps outgoing calls at N/sec. Default OFF on purpose
     — the order loop currently fans ~121 calls/tick (P2-1/P2-2 reduce that); a low
     cap before that reduction would serialise the loop (121 / 4 ≈ 30 s on a 5 s
     tick). The operator enables it (env ``KIS_CALLS_PER_SEC``, per-process share)
     AFTER call-count reduction lands. Until then the reactive cooldown is the brake.

The rolling counter (:meth:`calls_in_window`) is the measurement substrate (P2-7):
the denominator for "calls/min vs limit". It counts transport calls; token
issuance (auth.py) is rare (≈once/24 h with the disk cache) and has its own
issuance cooldown, so it is out of scope here (honest scope, principle A).

Pure of hidden clocks: the caller injects a monotonic clock + sleep so tests drive
timing deterministically. NOT thread-safe — one process makes its KIS calls
sequentially (single-threaded tick loops); add a lock here if that ever changes.
"""
from __future__ import annotations

import logging
import time
from collections import deque
from collections.abc import Callable

logger = logging.getLogger(__name__)

# Bounded retention for the call-timestamp ring; the counter queries a sub-window
# of this (default 60 s). Two minutes is enough for "calls/min" with headroom and
# keeps the deque O(calls in 120 s) — trivial for a few-hundred-calls/min process.
_COUNTER_WINDOW_SEC = 120.0
_DEFAULT_COOLDOWN_SEC = 2.0
# Safety floor for the OPT-IN proactive cap. The min-interval spacer is process-wide
# and content-blind, so a fat-finger like KIS_CALLS_PER_SEC=0.01 would space calls
# ~100 s apart and FREEZE a protective-stop / managed-position price read (Codex
# /codex-safety MAJOR). Below this floor we DISABLE the cap (fall back to reactive
# cooldown only) and warn, rather than honour a value that could stall live protection
# — the safe direction (the loop keeps running; the operator sees the warning).
_MIN_CALLS_PER_SEC = 0.5


def parse_calls_per_sec(raw: str | None) -> float | None:
    """Parse the ``KIS_CALLS_PER_SEC`` env value to a safe positive float, else ``None``.

    ``None`` (unset / blank / non-numeric / <= 0 / below the safety floor) disables the
    proactive cap — the safe default that leaves the loop's call cadence unchanged (only
    the reactive cooldown + counter remain active). Never raises: a malformed or unsafe
    value degrades to "no cap" rather than failing boot (the cap is an optimisation, not
    a gate). A value below ``_MIN_CALLS_PER_SEC`` is treated as a misconfiguration and
    disabled with a warning, so it can never stall a managed-position protective read.
    """
    if raw is None:
        return None
    raw = raw.strip()
    if not raw:
        return None
    try:
        value = float(raw)
    except (TypeError, ValueError):
        return None
    if value != value or value == float("inf") or value <= 0.0:  # NaN / inf / non-positive
        return None
    if value < _MIN_CALLS_PER_SEC:
        logger.warning(
            "KIS_CALLS_PER_SEC=%s is below the %.2f/s safety floor — proactive cap "
            "DISABLED (would stall protective reads); reactive cooldown stays active.",
            raw, _MIN_CALLS_PER_SEC,
        )
        return None
    return value


class KisRateLimiter:
    """Per-process KIS call throttle (reactive cooldown + opt-in proactive cap) + counter.

    One instance per process, shared by every transport in that process. See the
    module docstring for the two behaviours and why the cap defaults off.
    """

    def __init__(
        self,
        *,
        max_calls_per_sec: float | None = None,
        cooldown_sec: float = _DEFAULT_COOLDOWN_SEC,
        mono_fn: Callable[[], float] = time.monotonic,
        sleep_fn: Callable[[float], None] = time.sleep,
    ) -> None:
        self._min_interval = (
            1.0 / max_calls_per_sec
            if max_calls_per_sec is not None and max_calls_per_sec > 0.0
            else 0.0
        )
        self._cooldown = cooldown_sec if cooldown_sec > 0.0 else 0.0
        self._mono = mono_fn
        self._sleep = sleep_fn
        # mono time before which NO call may go out (advanced by the cap spacer and
        # by a rate-limit cooldown). -inf = nothing pending.
        self._next_allowed: float = float("-inf")
        self._calls: deque[float] = deque()  # mono timestamps of recent calls (counter)

    @property
    def proactive_cap_enabled(self) -> bool:
        """True when a positive ``max_calls_per_sec`` was configured."""
        return self._min_interval > 0.0

    def acquire(self) -> None:
        """Wait until a call may go out (cooldown + optional spacing), then record it.

        Called by the transport immediately before each HTTP attempt. With no cap
        and no pending cooldown this is O(1) and never sleeps — just records the
        call for the counter, so the no-op cost on the hot path is negligible.
        """
        now = self._mono()
        if now < self._next_allowed:
            wait = self._next_allowed - now
            if wait > 0.0:
                self._sleep(wait)
            now = self._mono()
        self._calls.append(now)
        self._trim(now)
        if self._min_interval > 0.0:
            # Space the NEXT call. max(now, _next_allowed) so a just-served cooldown
            # is not shortened by the spacer (the later of the two always wins).
            self._next_allowed = max(now, self._next_allowed) + self._min_interval

    def note_rate_limited(self) -> None:
        """KIS returned a rate-limit code: brake the whole process for a bounded cooldown.

        Idempotent-ish under a storm: each call pushes the gate to ``now + cooldown``
        (via max), so sustained rate-limits keep the brake engaged while they last
        without unbounded growth.
        """
        if self._cooldown <= 0.0:
            return
        now = self._mono()
        self._next_allowed = max(self._next_allowed, now + self._cooldown)

    def calls_in_window(self, window_sec: float = 60.0) -> int:
        """Number of calls recorded in the last ``window_sec`` seconds (P2-7 counter).

        ``window_sec`` is clamped to the retention window (``_COUNTER_WINDOW_SEC``):
        timestamps older than retention are already trimmed, so a larger window would
        silently UNDER-count. Callers wanting calls/min use the 60 s default, well
        within retention.
        """
        now = self._mono()
        self._trim(now)
        if window_sec <= 0.0:
            return 0
        window_sec = min(window_sec, _COUNTER_WINDOW_SEC)
        cutoff = now - window_sec
        return sum(1 for t in self._calls if t >= cutoff)

    def _trim(self, now: float) -> None:
        cutoff = now - _COUNTER_WINDOW_SEC
        while self._calls and self._calls[0] < cutoff:
            self._calls.popleft()
