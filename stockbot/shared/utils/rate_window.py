"""Process-wide sliding-window request limiter shared by every thread that calls one provider.

A provider's published limit ("60 calls / minute and 30 / second") is a count of request starts
in a window. :class:`SlidingWindowLimiter` admits a request only when, for each ``(limit,
window)`` pair, fewer than ``limit`` requests started in the last ``window`` seconds — so parallel
loaders share the provider's allowance instead of each assuming it has all of it, and nothing
sleeps while the allowance is unused (a fixed pause per call does). :func:`shared_window` returns
the one limiter of a provider name for the whole process.
"""
from __future__ import annotations

import threading
import time
from collections import deque
from collections.abc import Callable, Sequence


class SlidingWindowLimiter:
    def __init__(
        self,
        windows: Sequence[tuple[int, float]],
        *,
        clock: Callable[[], float] = time.monotonic,
        sleep: Callable[[float], None] = time.sleep,
    ) -> None:
        if not windows:
            raise ValueError("at least one (limit, window_sec) pair is required")
        for limit, window in windows:
            if limit < 1 or not window > 0:
                raise ValueError("limit must be >= 1 and window_sec > 0")
        self._windows = tuple((int(limit), float(window)) for limit, window in windows)
        self._starts: tuple[deque[float], ...] = tuple(deque() for _ in self._windows)
        self._clock = clock
        self._sleep = sleep
        self._lock = threading.Lock()

    @property
    def windows(self) -> tuple[tuple[int, float], ...]:
        return self._windows

    def acquire(self) -> None:
        """Block until one more request may start, then count it. Sleeps outside the lock."""
        while True:
            with self._lock:
                now = self._clock()
                wait = 0.0
                for (limit, window), starts in zip(self._windows, self._starts, strict=True):
                    while starts and starts[0] <= now - window:
                        starts.popleft()
                    if len(starts) >= limit:
                        wait = max(wait, starts[0] + window - now)
                if wait <= 0.0:
                    for starts in self._starts:
                        starts.append(now)
                    return
            self._sleep(wait)


_REGISTRY: dict[str, SlidingWindowLimiter] = {}
_REGISTRY_LOCK = threading.Lock()


def shared_window(name: str, windows: Sequence[tuple[int, float]]) -> SlidingWindowLimiter:
    """The process's one limiter for ``name`` (created on first use with ``windows``)."""
    with _REGISTRY_LOCK:
        limiter = _REGISTRY.get(name)
        if limiter is None:
            limiter = _REGISTRY[name] = SlidingWindowLimiter(windows)
        elif limiter.windows != tuple((int(limit), float(window)) for limit, window in windows):
            raise ValueError(f"limiter {name!r} already exists with other windows")
        return limiter


__all__ = ["SlidingWindowLimiter", "shared_window"]
