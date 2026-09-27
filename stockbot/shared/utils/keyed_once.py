"""Thread-safe compute-once memo for providers whose loaders now run at the same time.

A provider client that memoizes a response in a plain ``dict`` (``if key not in cache: fetch``)
fetches it twice when two threads ask at once. :class:`KeyedOnce` keeps that memo's meaning — one
value per key for the object's life, a failure is **not** remembered (the next caller tries again,
as the plain dict did) — and makes a concurrent caller wait for the first one's value instead of
repeating the request.
"""
from __future__ import annotations

import threading
from collections.abc import Callable, Hashable
from typing import Generic, TypeVar

K = TypeVar("K", bound=Hashable)
V = TypeVar("V")


class KeyedOnce(Generic[K, V]):
    def __init__(self) -> None:
        self._values: dict[K, V] = {}
        self._locks: dict[K, threading.Lock] = {}
        self._guard = threading.Lock()

    def get(self, key: K, compute: Callable[[], V]) -> V:
        if key in self._values:
            return self._values[key]
        with self._guard:
            lock = self._locks.setdefault(key, threading.Lock())
        with lock:
            if key in self._values:
                return self._values[key]
            value = compute()
            self._values[key] = value
            return value

    def __contains__(self, key: object) -> bool:
        return key in self._values


__all__ = ["KeyedOnce"]
