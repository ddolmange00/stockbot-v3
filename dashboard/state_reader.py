"""Reads the dashboard's loop snapshot off disk -- and never crashes the dashboard.

  - shared/state/dashboard.json : the loop's latest snapshot (DashboardState contract).
    Absent -> the loop is not running -> DashboardState.empty(). Corrupt/old schema ->
    same offline fallback (a stale half-written file must not take the dashboard down).

The Gen1 event-log readers (orders / merged-events, from paper_order_log etc.) were retired
in D6 (2026-06-29 — now flow/10_exit_attribution/plan.md): the Gen1 ``EventLogWriter`` was live-dead so those
panels were permanently empty, and the dashboard's real-trade (counterfactual) performance now
comes from Gen2 ``trade_events`` via ``dashboard.shadow_perf_reader.ShadowPerfReader``. This is a
one-way consumer dependency (dashboard -> engine), not the forbidden v3_discord <-> v3_trader coupling.
"""
from __future__ import annotations

import json
from pathlib import Path

from engine.shared.contracts.dashboard_state import DashboardState, DashboardStateError
from engine.shared.utils.atomic_json import read_json_or_none

DASHBOARD_STATE_FILE = "dashboard.json"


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
