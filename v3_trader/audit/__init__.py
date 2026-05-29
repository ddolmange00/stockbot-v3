"""Append-only JSONL audit logs for the paper loop (shared/logs/).

The live loop (Phase 5) constructs one EventLogWriter(log_dir) and records each
decision/action/fill/miss as a compact, secret-free JSON line. Three of the
four records are the existing artifacts' own to_dict(); MissedWinner is a new
contract for the Phase 4 over-blocking feedback loop.
"""
from __future__ import annotations

from v3_trader.audit.event_logs import (
    ENTRY_DECISION_LOG,
    MISSED_WINNER_LOG,
    PAPER_ORDER_LOG,
    POSITION_ACTION_LOG,
    EventLogWriter,
    MissedWinner,
    MissReason,
)

__all__ = [
    "ENTRY_DECISION_LOG",
    "MISSED_WINNER_LOG",
    "PAPER_ORDER_LOG",
    "POSITION_ACTION_LOG",
    "EventLogWriter",
    "MissReason",
    "MissedWinner",
]
