"""Process-wide sliding-window limiter: a provider's published request-start limits hold across
the threads that share it, and nothing waits while the allowance is unused."""
from __future__ import annotations

import pytest

from stockbot.shared.utils.rate_window import SlidingWindowLimiter


class _Clock:
    def __init__(self) -> None:
        self.now = 100.0
        self.slept: list[float] = []

    def __call__(self) -> float:
        return self.now

    def sleep(self, seconds: float) -> None:
        self.slept.append(seconds)
        self.now += seconds


def test_limiter_admits_up_to_each_window_then_waits_for_the_oldest_start() -> None:
    clock = _Clock()
    limiter = SlidingWindowLimiter(((2, 1.0), (3, 60.0)), clock=clock, sleep=clock.sleep)

    limiter.acquire()
    limiter.acquire()
    assert clock.slept == []  # within both windows: no pause at all
    limiter.acquire()  # third start in the same second: waits until the first leaves the 1 s window
    assert clock.slept == [pytest.approx(1.0)]
    limiter.acquire()  # fourth start: the 60 s window (3) is full until the first start ages out
    assert clock.now == pytest.approx(160.0)


def test_limiter_rejects_an_empty_or_non_positive_window() -> None:
    with pytest.raises(ValueError):
        SlidingWindowLimiter(())
    with pytest.raises(ValueError):
        SlidingWindowLimiter(((0, 1.0),))
