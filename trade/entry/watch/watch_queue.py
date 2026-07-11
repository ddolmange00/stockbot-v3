"""WatchQueue — a LIVE (non-blocking) pullback queue.

Per architecture.md, QUEUE_PULLBACK is not a block: a candidate sitting in the
queue does not stop other entries. The queue simply tracks symbols awaiting a
pullback (QUEUE) or holding a resting limit (PULLBACK_LIMIT) and is re-driven
each tick by the watcher's latest WatchResult. State transitions:

  intent QUEUE / PULLBACK_LIMIT  -> upsert  (ADDED first time, else UPDATED)
  intent IMMEDIATE  while queued -> PROMOTED (pull it out; the loop enters now)
  intent WATCH      while queued -> DROPPED  (no longer actionable; stop tracking)
  IMMEDIATE / WATCH not queued   -> IGNORED  (queue never tracked it)

The queue is deterministic and holds no clock of its own; the caller stamps the
observation time (`ts_iso`).
"""
# NOTE(S4-4): 사문화 예정 — 파일경계 폐기 후 in-process 시나리오 큐로 대체·폐기(삭제는 S4-4 슬라이스).
from __future__ import annotations

from dataclasses import dataclass
from enum import StrEnum

from trade.entry.entry_decider import TriggerIntent
from trade.entry.watch.models import Archetype, WatchResult

_QUEUEABLE = (TriggerIntent.QUEUE, TriggerIntent.PULLBACK_LIMIT)


class QueueTransition(StrEnum):
    ADDED = "added"
    UPDATED = "updated"
    PROMOTED = "promoted"   # was queued, now triggers immediately
    DROPPED = "dropped"     # was queued, no longer actionable
    IGNORED = "ignored"     # not queued and not queueable


@dataclass(frozen=True)
class QueueEntry:
    symbol: str
    intent: TriggerIntent
    limit_price: float
    archetype: Archetype | None
    ref_source: str
    updated_ts_iso: str


class WatchQueue:
    def __init__(self) -> None:
        self._entries: dict[str, QueueEntry] = {}

    def update(self, symbol: str, result: WatchResult, ts_iso: str) -> QueueTransition:
        was_present = symbol in self._entries
        if result.intent in _QUEUEABLE:
            if result.limit_price is None:
                raise ValueError(
                    f"{result.intent} for {symbol} requires a limit_price (pullback target)"
                )
            self._entries[symbol] = QueueEntry(
                symbol=symbol,
                intent=result.intent,
                limit_price=result.limit_price,
                archetype=result.archetype,
                ref_source=result.ref_source,
                updated_ts_iso=ts_iso,
            )
            return QueueTransition.UPDATED if was_present else QueueTransition.ADDED

        if not was_present:
            return QueueTransition.IGNORED
        del self._entries[symbol]
        return (
            QueueTransition.PROMOTED
            if result.intent == TriggerIntent.IMMEDIATE
            else QueueTransition.DROPPED
        )

    def get(self, symbol: str) -> QueueEntry | None:
        return self._entries.get(symbol)

    def pending(self) -> list[QueueEntry]:
        return list(self._entries.values())

    def __contains__(self, symbol: object) -> bool:
        return symbol in self._entries

    def __len__(self) -> int:
        return len(self._entries)
