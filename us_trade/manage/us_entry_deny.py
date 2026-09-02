"""US shadow armed-but-denied entry ledger.

The US execution layer cannot import ``trade.learn.deny_ledger``.  This writer therefore mirrors
only its durable sink boundary while emitting the same ``entry_deny.v1`` record and
``entry_deny_health.v1`` sidecar shapes.  Records are trade-inert and fail-soft: a ledger failure
never changes fill, management, or exit behavior, but the health sidecar is marked ``BROKEN``.
"""
from __future__ import annotations

import hashlib
import json
import logging
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path
from threading import RLock
from typing import Any

from trade.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from trade.shared.utils.file_lock import try_lock_exclusive
from trade.shared.utils.log_partition import append_dated_jsonl, dated_log_partition_paths

logger = logging.getLogger(__name__)

ENTRY_DENY_SCHEMA = "entry_deny.v1"
ENTRY_DENY_HEALTH_SCHEMA = "entry_deny_health.v1"
ENTRY_DENY_STEM = "entry_deny"
_HEALTH_FILENAME = "entry_deny_health.json"
_RECENT_FAILURE_LIMIT = 200


@dataclass(frozen=True)
class UsEntryDenyRecord:
    """One US pending limit that touched while an entry hold was active."""

    at_utc: str
    trading_date: str
    symbol: str
    reason: str
    playbook: str | None
    plan_id: str
    strategy_id: str
    leg_index: int
    limit_price: float
    observed_price: float
    gate_holds: tuple[str, ...]
    comparison_arm: str

    @property
    def event_id(self) -> str:
        identity = "|".join((
            self.trading_date,
            self.comparison_arm,
            self.plan_id,
            str(self.leg_index),
            self.reason,
        ))
        return f"us-entry-deny:{hashlib.sha256(identity.encode('utf-8')).hexdigest()[:24]}"

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": ENTRY_DENY_SCHEMA,
            "event_id": self.event_id,
            "at_utc": self.at_utc,
            "trading_date": self.trading_date,
            "symbol": self.symbol,
            "source": "shadow",
            "action": "BLOCK",
            "reason": self.reason,
            "hard_block": None,
            "playbook": self.playbook,
            "situation": None,
            "would_trigger": True,
            "features": {
                "market": "US",
                "stage": "TOUCH_FILL",
                "plan_id": self.plan_id,
                "strategy_id": self.strategy_id,
                "leg_index": self.leg_index,
                "limit_price": self.limit_price,
                "observed_price": self.observed_price,
                "gate_holds": list(self.gate_holds),
                "comparison_arm": self.comparison_arm,
            },
        }


def _health_path(base_dir: Path) -> Path:
    return base_dir / _HEALTH_FILENAME


def _health_lock_path(base_dir: Path) -> Path:
    return base_dir / f"{_HEALTH_FILENAME}.lock"


def _read_health(base_dir: Path) -> tuple[str, int, list[dict[str, Any]]]:
    raw = read_json_state(_health_path(base_dir))
    if raw in (JsonStateRead.MISSING, JsonStateRead.UNREADABLE) or not isinstance(raw, dict):
        return "UNKNOWN", 0, []
    status = raw.get("tracking_status")
    total = raw.get("write_failure_total")
    recent = raw.get("recent_failures")
    if (
        raw.get("schema_version") != ENTRY_DENY_HEALTH_SCHEMA
        or status not in {"TRACKED", "BROKEN"}
        or not isinstance(total, int)
        or isinstance(total, bool)
        or total < 0
        or not isinstance(recent, list)
        or any(not isinstance(row, dict) for row in recent)
    ):
        return "UNKNOWN", 0, []
    effective_total = max(total, len(recent))
    return (
        "BROKEN" if effective_total else status,
        effective_total,
        [dict(row) for row in recent[-_RECENT_FAILURE_LIMIT:]],
    )


def _health_doc(
    status: str, total: int, recent: Iterable[dict[str, Any]],
) -> dict[str, Any]:
    return {
        "schema_version": ENTRY_DENY_HEALTH_SCHEMA,
        "tracking_status": status,
        "write_failure_total": total,
        "recent_failures": [dict(row) for row in recent],
    }


class UsEntryDenyLedger:
    """Fail-soft, restart-idempotent writer for US ``entry_deny-*.jsonl`` partitions."""

    def __init__(self, base_dir: str | Path) -> None:
        self._base_dir = Path(base_dir)
        self._base_log = self._base_dir / f"{ENTRY_DENY_STEM}.jsonl"
        self._mutex = RLock()
        self._seen = self._load_seen()
        self._initialize_health()

    def _load_seen(self) -> set[str]:
        seen: set[str] = set()
        for path in dated_log_partition_paths(self._base_dir, ENTRY_DENY_STEM):
            try:
                lines = path.read_text(encoding="utf-8").splitlines()
            except OSError:
                continue
            for line in lines:
                try:
                    raw = json.loads(line)
                except (TypeError, json.JSONDecodeError):
                    continue
                event_id = raw.get("event_id") if isinstance(raw, dict) else None
                if isinstance(event_id, str) and event_id:
                    seen.add(event_id)
        return seen

    def _initialize_health(self) -> None:
        status, _total, _recent = _read_health(self._base_dir)
        if status != "UNKNOWN":
            return
        try:
            path = _health_path(self._base_dir)
            if path.exists():
                return  # corrupt sidecar is evidence; never overwrite it as healthy
            path.parent.mkdir(parents=True, exist_ok=True)
            write_json(path, _health_doc("TRACKED", 0, ()))
        except Exception as exc:
            logger.critical(
                "us_entry_deny_health_initialize_failed error_type=%s",
                type(exc).__name__,
            )

    def _record_failure(self, record: UsEntryDenyRecord, exc: Exception) -> None:
        sample = {
            "at_utc": record.at_utc,
            "symbol": record.symbol,
            "source": "shadow",
            "action": "BLOCK",
            "reason": record.reason,
            "error_type": type(exc).__name__,
            "error": repr(exc)[:300],
        }
        try:
            lock_path = _health_lock_path(self._base_dir)
            lock_path.parent.mkdir(parents=True, exist_ok=True)
            with lock_path.open("a", encoding="utf-8") as lock_file:
                try_lock_exclusive(lock_file, nonblocking=False)
                status, total, recent = _read_health(self._base_dir)
                if status == "UNKNOWN" and _health_path(self._base_dir).exists():
                    return  # preserve corrupt evidence; do not launder it with a fresh baseline
                merged = [*recent, sample][-_RECENT_FAILURE_LIMIT:]
                write_json(
                    _health_path(self._base_dir),
                    _health_doc("BROKEN", total + 1, merged),
                )
        except Exception as health_exc:
            logger.critical(
                "us_entry_deny_health_write_failed error_type=%s",
                type(health_exc).__name__,
            )

    def record(self, record: UsEntryDenyRecord) -> bool | None:
        """Append once per identity: True=new, False=duplicate, None=write failure."""
        with self._mutex:
            if record.event_id in self._seen:
                return False
            try:
                append_dated_jsonl(self._base_log, record.to_dict())
            except Exception as exc:
                self._record_failure(record, exc)
                logger.warning(
                    "us_entry_deny_write_failed symbol=%s error_type=%s",
                    record.symbol,
                    type(exc).__name__,
                )
                return None
            self._seen.add(record.event_id)
            return True


__all__ = [
    "ENTRY_DENY_HEALTH_SCHEMA",
    "ENTRY_DENY_SCHEMA",
    "ENTRY_DENY_STEM",
    "UsEntryDenyLedger",
    "UsEntryDenyRecord",
]
