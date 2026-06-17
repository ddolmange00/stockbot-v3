"""DASH-4b: read-only view of the accumulated daily observation history.

Reads <state_dir>/observation_history/<date>.json (written by the observe loop, DASH-4a) and
projects it for the dashboard: per candidate, the day's no-entry summary (왜 못 샀나) — how many
passes saw it, its latest decision, whether it ever reached READY_ENTER, the dominant blocking
reason, and the observed price range. Tolerant by design (the dashboard is a read-only view): an
absent or unreadable day yields an honest empty result, never a crash or fabricated data.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from common.utils.atomic_json import read_json_or_none
from common.utils.time_utils import market_trading_date

_DIRNAME = "observation_history"


def _dominant_reason(rec: dict[str, Any]) -> str:
    """The most-frequent blocking reason this day, or a ready/none note. Answers '왜 못 샀나'."""
    if rec.get("ever_ready"):
        # It DID reach all precursors at least once — observe never enters (read-only), so the
        # honest reason it wasn't bought is "observe mode", not a block.
        return "준비도달(관찰모드)"
    counts = rec.get("reason_counts") or {}
    if not isinstance(counts, dict) or not counts:
        return "—"
    # Highest count wins; ties broken by reason name for determinism.
    top = max(counts.items(), key=lambda kv: (kv[1], kv[0]))
    return top[0]


def _project(rec: dict[str, Any]) -> dict[str, Any]:
    return {
        "symbol": rec.get("symbol", ""),
        "passes": rec.get("passes", 0),
        "last_decision": rec.get("last_decision", ""),
        "ever_ready": bool(rec.get("ever_ready", False)),
        "last_candidate_state": rec.get("last_candidate_state"),
        "ever_entry_eligible": bool(rec.get("ever_entry_eligible", False)),
        "state_counts": rec.get("state_counts") if isinstance(rec.get("state_counts"), dict) else {},
        "reason": _dominant_reason(rec),
        "last_price": rec.get("last_price"),
        "low_price": rec.get("low_price"),
        "high_price": rec.get("high_price"),
        "last_seen_utc": rec.get("last_seen_utc", ""),
    }


def _aggregate_state_counts(rows: list[dict[str, Any]]) -> dict[str, int]:
    counts: dict[str, int] = {}
    for row in rows:
        state_counts = row.get("state_counts")
        if not isinstance(state_counts, dict):
            continue
        for state, count in state_counts.items():
            try:
                n = int(count)
            except (TypeError, ValueError):
                continue
            if n > 0:
                counts[str(state)] = counts.get(str(state), 0) + n
    return counts


class ObservationReader:
    """Reads the accumulated daily observation history (read-only, offline-tolerant)."""

    def __init__(self, state_dir: str | Path, market: str = "KR") -> None:
        self._dir = Path(state_dir) / _DIRNAME
        self._market = market

    def _available_dates(self) -> list[str]:
        if not self._dir.exists():
            return []
        return sorted((p.stem for p in self._dir.glob("*.json")), reverse=True)

    def state(self, date: str | None = None) -> dict[str, Any]:
        """The day's observation rows + the list of days available. ``date`` defaults to today's
        KR trading date. An absent/unreadable file yields an empty (but honest) result."""
        trading_date = date or market_trading_date(self._market)
        path = self._dir / f"{trading_date}.json"
        try:
            data = read_json_or_none(path)
        except Exception:
            data = None  # corrupt file -> show empty for the day rather than crash the dashboard
        records: dict[str, Any] = {}
        if isinstance(data, dict) and isinstance(data.get("records"), dict):
            records = data["records"]
        rows = [_project(r) for r in records.values() if isinstance(r, dict)]
        # Sort: not-yet-ready first (the ones still blocked = what to look at), then most-observed.
        rows.sort(key=lambda r: (r["ever_ready"], -r["passes"], r["symbol"]))
        return {
            "trading_date": trading_date,
            "rows": rows,
            "state_counts": _aggregate_state_counts(rows),
            "available_dates": self._available_dates(),
            "count": len(rows),
        }
