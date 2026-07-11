"""Watcher: maps (candidate key_levels + live PriceSnapshot) -> TriggerIntent.

Pure, deterministic, feed-agnostic. Consumed by EntryDecider. The live watch
loop (Phase 5) drives a DataFeedProtocol into Watcher.evaluate and routes
QUEUE/PULLBACK_LIMIT results through WatchQueue.
"""
from __future__ import annotations

from trade.entry.watch.models import Archetype, WatchResult
from trade.entry.watch.watch_queue import WatchQueue
from trade.entry.watch.watcher import Watcher, WatcherParams

__all__ = [
    "Archetype",
    "WatchQueue",
    "WatchResult",
    "Watcher",
    "WatcherParams",
]
