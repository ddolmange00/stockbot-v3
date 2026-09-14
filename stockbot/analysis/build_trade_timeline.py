"""Pure trade-movie projection from durable event and closed-trade ledgers.

This module never parses log text and never reconstructs a missing decision from
the current position.  Missing source events remain explicit in the result.
"""

from __future__ import annotations

from collections.abc import Iterable, Mapping
from typing import Any

from stockbot.shared.contracts.trade_journal import (
    ClosedTrade,
    TradeEvent,
    TradeEventType,
    TradeStatus,
)


def build_trade_timeline(
    trade_id: str,
    trade_events: Iterable[TradeEvent],
    *,
    closed_trades: Iterable[ClosedTrade] = (),
    scenario_events: Iterable[Mapping[str, object]] = (),
    originating_scenario_id: str | None = None,
    originating_scenario_revision: str | None = None,
) -> dict[str, Any]:
    """Build one selectable trade movie from exact durable identities.

    ``ENTRY_SNAPSHOT`` is the minimum provenance event for both open and closed
    trades.  Fill events may be absent for legacy journals, so they are shown as
    an integrity warning rather than invented from ``Position.entry_price``.
    """
    if not isinstance(trade_id, str) or not trade_id:
        raise ValueError("trade_id is required")

    selected: dict[str, TradeEvent] = {}
    conflicting = 0
    for event in trade_events:
        if event.trade_id != trade_id:
            continue
        prior = selected.get(event.event_id)
        if prior is None:
            selected[event.event_id] = event
        elif prior != event:
            conflicting += 1

    superseded = {
        event.correction_of for event in selected.values() if event.correction_of is not None
    }
    durable = [event for event in selected.values() if event.event_id not in superseded]
    durable.sort(key=lambda event: (event.ts, event.event_id))

    rows: list[dict[str, Any]] = [
        {
            "event_id": event.event_id,
            "event_type": event.event_type.value,
            "ts": event.ts,
            "source": "TRADE_EVENT",
            "payload": dict(event.payload),
            "correction_of": event.correction_of,
        }
        for event in durable
    ]

    for index, event in enumerate(scenario_events):
        if originating_scenario_id is None or originating_scenario_revision is None:
            break
        if (
            event.get("scenario_id") != originating_scenario_id
            or event.get("scenario_revision") != originating_scenario_revision
        ):
            continue
        rows.append({
            "event_id": str(event.get("event_id") or f"scenario-{index}"),
            "event_type": str(event.get("event_type") or "SCENARIO_EVENT"),
            "ts": str(event.get("at") or event.get("ts") or ""),
            "source": "SCENARIO_EVENT",
            "payload": dict(event),
            "correction_of": None,
        })

    closed_match = next(
        (trade for trade in closed_trades if trade.entry.trade_id == trade_id), None
    )
    has_closed_event = any(
        event.event_type is TradeEventType.TRADE_CLOSED for event in durable
    )
    if closed_match is not None and closed_match.outcome is not None and not has_closed_event:
        rows.append({
            "event_id": f"closed-ledger:{trade_id}",
            "event_type": "CLOSED_OUTCOME",
            "ts": closed_match.outcome.exit_decision_ts or "",
            "source": "CLOSED_LEDGER",
            "payload": closed_match.outcome.to_dict(),
            "correction_of": None,
        })
    rows.sort(key=lambda row: (str(row.get("ts") or ""), str(row.get("event_id") or "")))

    present = {event.event_type for event in durable}
    missing = []
    if TradeEventType.ENTRY_SNAPSHOT not in present:
        missing.append(TradeEventType.ENTRY_SNAPSHOT.value)
    warnings = []
    if not present.intersection({TradeEventType.FILL, TradeEventType.PARTIAL_FILL}):
        warnings.append("FILL_OR_PARTIAL_FILL")

    closed = has_closed_event or (
        closed_match is not None and closed_match.status is TradeStatus.CLOSED
    )
    return {
        "trade_id": trade_id,
        "status": "MISSING" if missing else ("CLOSED" if closed else "OPEN"),
        "missing_event_types": missing,
        "integrity_warnings": warnings,
        "events": rows,
        "integrity": {
            "conflicting_event_id_total": conflicting,
            "event_total": len(rows),
        },
    }


__all__ = ["build_trade_timeline"]
