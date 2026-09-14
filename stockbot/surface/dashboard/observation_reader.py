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

from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.time_utils import market_trading_date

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
        "reason": _dominant_reason(rec),
        "last_price": rec.get("last_price"),
        "low_price": rec.get("low_price"),
        "high_price": rec.get("high_price"),
        "last_seen_utc": rec.get("last_seen_utc", ""),
    }


class ObservationReader:
    """Reads the accumulated daily observation history (read-only, offline-tolerant)."""

    def __init__(
        self, state_dir: str | Path, market: str = "KR", name_resolver: Any = None
    ) -> None:
        self._dir = Path(state_dir) / _DIRNAME
        self._market = market
        # name_resolver: 코드→한글명(TickerNameResolver). None 이면 코드 그대로(fail-soft·테스트=네트워크 회피).
        self._names = name_resolver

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
        # 코드→한글명(surface 패널과 동일 규율): resolver 있으면 name 부착(미해결·부재 → 코드 그대로 fail-soft).
        if self._names is not None and rows:
            nm = self._names.name_map(sorted({r["symbol"] for r in rows if r["symbol"]}))
            for r in rows:
                r["name"] = nm.get(r["symbol"], r["symbol"])
        # Sort: not-yet-ready first (the ones still blocked = what to look at), then most-observed.
        rows.sort(key=lambda r: (r["ever_ready"], -r["passes"], r["symbol"]))
        return {
            "trading_date": trading_date,
            "rows": rows,
            "available_dates": self._available_dates(),
            "count": len(rows),
        }
