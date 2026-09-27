"""Fetch several independent documents at once, then consume them in the original order.

A provider loop that fetches one document per iteration spends its time waiting on the network
one request at a time. :func:`prefetch_in_order` starts those requests together (the provider's
own rate limiter still spaces them) and hands back, per item and in the same order, a thunk that
returns the value or re-raises the exact exception of that one call — so the loop body that
consumes them keeps its meaning (which failure it skips, which it lets through) unchanged.
"""
from __future__ import annotations

from collections.abc import Callable, Sequence
from concurrent.futures import Future, ThreadPoolExecutor
from typing import TypeVar

T = TypeVar("T")
R = TypeVar("R")

#: Enough to keep a 10 req/s provider busy across ~0.3-0.5 s round trips; the provider's limiter,
#: not this pool, decides the request rate.
DEFAULT_WORKERS = 6


def prefetch_in_order(
    fetch: Callable[[T], R],
    items: Sequence[T],
    *,
    max_workers: int = DEFAULT_WORKERS,
) -> list[Callable[[], R]]:
    """Run ``fetch`` for every item at once; return one outcome thunk per item, in order.

    Every call finishes before this returns (none is abandoned mid-request). ``max_workers <= 1``
    or a single item runs inline in order — the same calls as the sequential loop.
    """
    if max_workers <= 1 or len(items) <= 1:
        outcomes: list[Callable[[], R]] = []
        for item in items:
            try:
                value = fetch(item)
            except Exception as exc:  # replayed to the consumer, which decides
                outcomes.append(_raiser(exc))
            else:
                outcomes.append(_value(value))
        return outcomes
    with ThreadPoolExecutor(
        max_workers=min(max_workers, len(items)), thread_name_prefix="prefetch"
    ) as executor:
        futures: list[Future[R]] = [executor.submit(fetch, item) for item in items]
    return [_future(future) for future in futures]


def start_in_background(fetch: Callable[[], R]) -> Callable[[], R]:
    """Start ``fetch`` on its own thread now; the returned thunk waits for it and returns its
    value or re-raises its exception. For a request whose arguments are known before the input
    that gates its use — the caller still decides, later and in its own order, whether to use it."""
    executor = ThreadPoolExecutor(max_workers=1, thread_name_prefix="background-fetch")
    future = executor.submit(fetch)
    executor.shutdown(wait=False)
    return future.result


def _value(value: R) -> Callable[[], R]:
    return lambda: value


def _raiser(exc: Exception) -> Callable[[], R]:
    def raise_it() -> R:
        raise exc

    return raise_it


def _future(future: Future[R]) -> Callable[[], R]:
    return future.result


__all__ = ["DEFAULT_WORKERS", "prefetch_in_order", "start_in_background"]
