"""Watcher: maps (candidate key_levels + live PriceSnapshot) -> TriggerIntent.

Pure, deterministic, feed-agnostic. Consumed by EntryDecider. The live watch
loop (Phase 5) drives a DataFeedProtocol into Watcher.evaluate and routes
QUEUE/PULLBACK_LIMIT results through WatchQueue.
"""
from __future__ import annotations

from v3_trader.watch.models import Archetype, WatchResult
from v3_trader.watch.watch_queue import WatchQueue
from v3_trader.watch.watcher import Watcher, WatcherParams

__all__ = [
    "Archetype",
    "WatchQueue",
    "WatchResult",
    "Watcher",
    "WatcherParams",
]
