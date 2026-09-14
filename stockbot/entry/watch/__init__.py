"""Watcher: maps (candidate key_levels + live PriceSnapshot) -> TriggerIntent.

Pure, deterministic, feed-agnostic. Consumed by EntryDecider. 진입 前 워치 상태의 영속은
시나리오 큐(``trade/entry/scenario_queue``)가 소유한다(사문 WatchQueue 는 S4-6b 에서 폐기).
"""
from __future__ import annotations

from stockbot.entry.watch.models import Archetype, WatchResult
from stockbot.entry.watch.watcher import Watcher, WatcherParams

__all__ = [
    "Archetype",
    "WatchResult",
    "Watcher",
    "WatcherParams",
]
