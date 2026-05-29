"""PriceSnapshot + DataFeedProtocol (seam ③).

A snapshot is one observation of a symbol's live price state. The watcher
consumes it to derive a TriggerIntent. Fields beyond `price` are optional
(`None`) because not every feed/market exposes every field; the watcher guards
each field it reads and falls back to the safe WATCH state when a needed field
is absent or non-finite. This keeps the KR (KIS) and future US (Polygon)
adapters free to populate only what they have.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Protocol, runtime_checkable


@dataclass(frozen=True)
class PriceSnapshot:
    symbol: str
    ts_iso: str  # UTC ISO-8601, provenance of the observation
    price: float
    bid: float | None = None
    ask: float | None = None
    vwap: float | None = None
    day_high: float | None = None
    day_low: float | None = None
    volume: float | None = None

    def has_finite_price(self) -> bool:
        return math.isfinite(self.price) and self.price > 0.0


@runtime_checkable
class DataFeedProtocol(Protocol):
    """Pull a current snapshot for a symbol, or None if unavailable.

    Implemented by the Phase 5 KIS adapter (KR) and a future Polygon adapter
    (US). Returning None (rather than raising) lets the watch loop treat a
    transient gap as "no trigger this tick" instead of crashing.
    """

    def get_snapshot(self, symbol: str) -> PriceSnapshot | None: ...
