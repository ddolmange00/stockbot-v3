"""Reads the dashboard's data sources off disk -- and never crashes the dashboard.

Two source kinds:
  - shared/state/dashboard.json : the loop's latest snapshot (DashboardState contract).
    Absent -> the loop is not running -> DashboardState.empty(). Corrupt/old schema ->
    same offline fallback (a stale half-written file must not take the dashboard down).
  - shared/logs/*.jsonl         : append-only event streams. Orders come from the paper
    order log; the Recent-Events feed merges all four logs newest-first.

The log file NAMES are imported from engine.measurement.event_logs (the producer) so the
two stay on one definition (no duplicated string constants). This is a one-way consumer
dependency (dashboard -> v3_trader), not the forbidden v3_discord <-> v3_trader coupling.
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from engine.measurement.event_logs import (
    ENTRY_DECISION_LOG,
    MISSED_WINNER_LOG,
    PAPER_ORDER_LOG,
    POSITION_ACTION_LOG,
)
from engine.shared.contracts.dashboard_state import DashboardState, DashboardStateError
from engine.shared.utils.atomic_json import read_json_or_none, read_jsonl

DASHBOARD_STATE_FILE = "dashboard.json"
DEFAULT_EVENT_LIMIT = 50

# Each log uses its own timestamp field name; map log file -> (event_type, ts_field) so the
# merged feed can be tagged and sorted on one axis.
_EVENT_SOURCES: tuple[tuple[str, str, str], ...] = (
    (ENTRY_DECISION_LOG, "entry_decision", "decided_at_utc"),
    (POSITION_ACTION_LOG, "position_action", "evaluated_at_utc"),
    (PAPER_ORDER_LOG, "paper_order", "filled_at_utc"),
    (MISSED_WINNER_LOG, "missed_winner", "logged_at_utc"),
)


class DashboardReader:
    def __init__(self, state_dir: str | Path, log_dir: str | Path) -> None:
        self._state_dir = Path(state_dir)
        self._log_dir = Path(log_dir)

    def state(self) -> DashboardState:
        """The loop's latest snapshot, or an offline empty state if absent/unreadable."""
        try:
            raw = read_json_or_none(self._state_dir / DASHBOARD_STATE_FILE)
        except (json.JSONDecodeError, OSError):
            return DashboardState.empty()  # half-written / corrupt -> offline, never raise
        if raw is None:
            return DashboardState.empty()
        try:
            return DashboardState.parse(raw)
        except DashboardStateError:
            return DashboardState.empty()  # wrong/old schema -> offline

    def orders(self, limit: int = DEFAULT_EVENT_LIMIT) -> list[dict[str, Any]]:
        """Most-recent fills from the paper order log (newest last in the file)."""
        return self._tail(self._log_dir / PAPER_ORDER_LOG, limit)

    def events(self, limit: int = DEFAULT_EVENT_LIMIT) -> list[dict[str, Any]]:
        """Merge of all four event logs, newest-first, capped at `limit`."""
        merged: list[dict[str, Any]] = []
        for filename, event_type, ts_field in _EVENT_SOURCES:
            for row in self._tail(self._log_dir / filename, limit):
                merged.append({"event_type": event_type, "ts": row.get(ts_field, ""), "record": row})
        merged.sort(key=lambda e: e["ts"] or "", reverse=True)
        return merged[:limit]

    def _tail(self, path: Path, limit: int) -> list[dict[str, Any]]:
        """Last `limit` records from a JSONL file; [] if missing or corrupt (never raises)."""
        try:
            rows = read_jsonl(path)
        except (json.JSONDecodeError, OSError):
            return []
        if limit <= 0:
            return rows
        return rows[-limit:]
