"""Tests for engine.activation.watch.WatchQueue state transitions."""
from __future__ import annotations

import pytest

from engine.activation.watch.models import Archetype, WatchResult
from engine.activation.watch.watch_queue import QueueTransition, WatchQueue
from v3_trader.entry.entry_decider import TriggerIntent

_TS = "2026-05-29T01:00:00+00:00"


def _res(intent: TriggerIntent, limit: float | None = None) -> WatchResult:
    return WatchResult(
        intent=intent, limit_price=limit, archetype=Archetype.PULLBACK,
        trigger_ref=limit, ref_source="support",
    )


def test_queueable_adds_then_updates():
    q = WatchQueue()
    assert q.update("A", _res(TriggerIntent.QUEUE, 100.0), _TS) is QueueTransition.ADDED
    assert "A" in q
    assert len(q) == 1
    t = q.update("A", _res(TriggerIntent.PULLBACK_LIMIT, 99.0), _TS)
    assert t is QueueTransition.UPDATED
    assert q.get("A").limit_price == 99.0
    assert q.get("A").intent is TriggerIntent.PULLBACK_LIMIT


def test_immediate_while_queued_promotes_and_removes():
    q = WatchQueue()
    q.update("A", _res(TriggerIntent.QUEUE, 100.0), _TS)
    t = q.update("A", _res(TriggerIntent.IMMEDIATE), _TS)
    assert t is QueueTransition.PROMOTED
    assert "A" not in q
    assert len(q) == 0


def test_watch_while_queued_drops_and_removes():
    q = WatchQueue()
    q.update("A", _res(TriggerIntent.PULLBACK_LIMIT, 100.0), _TS)
    t = q.update("A", _res(TriggerIntent.WATCH), _TS)
    assert t is QueueTransition.DROPPED
    assert "A" not in q


def test_non_queued_immediate_is_ignored():
    q = WatchQueue()
    assert q.update("A", _res(TriggerIntent.IMMEDIATE), _TS) is QueueTransition.IGNORED
    assert len(q) == 0


def test_non_queued_watch_is_ignored():
    q = WatchQueue()
    assert q.update("A", _res(TriggerIntent.WATCH), _TS) is QueueTransition.IGNORED


def test_queueable_without_limit_price_raises():
    q = WatchQueue()
    with pytest.raises(ValueError, match="requires a limit_price"):
        q.update("A", _res(TriggerIntent.QUEUE, None), _TS)


def test_pending_returns_all_entries():
    q = WatchQueue()
    q.update("A", _res(TriggerIntent.QUEUE, 100.0), _TS)
    q.update("B", _res(TriggerIntent.PULLBACK_LIMIT, 50.0), _TS)
    symbols = {e.symbol for e in q.pending()}
    assert symbols == {"A", "B"}


def test_queue_is_non_blocking_multiple_symbols_coexist():
    q = WatchQueue()
    for sym in ("A", "B", "C"):
        q.update(sym, _res(TriggerIntent.QUEUE, 100.0), _TS)
    assert len(q) == 3
    # promoting one leaves the others intact (no global block)
    q.update("B", _res(TriggerIntent.IMMEDIATE), _TS)
    assert {e.symbol for e in q.pending()} == {"A", "C"}
