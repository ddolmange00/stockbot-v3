"""Append-only point-in-time store for official macro release observations."""

from __future__ import annotations

import json
import sqlite3
from collections.abc import Iterable, Mapping
from pathlib import Path
from typing import Any


class MacroReleaseStore:
    """Persist immutable source snapshots and return the latest row per event.

    A release can legitimately gain fields over time (schedule -> consensus -> actual).  Each
    observation therefore has its own capture timestamp.  Reusing the exact primary key with a
    different payload is rejected instead of silently rewriting history.
    """

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with self._connect() as connection:
            connection.executescript(
                """
                CREATE TABLE IF NOT EXISTS macro_release_snapshots (
                  event_id TEXT NOT NULL,
                  captured_at_utc TEXT NOT NULL,
                  source_type TEXT NOT NULL,
                  payload_json TEXT NOT NULL,
                  raw_sha256 TEXT NOT NULL,
                  PRIMARY KEY (event_id, captured_at_utc, source_type)
                );
                CREATE INDEX IF NOT EXISTS macro_release_event_time
                ON macro_release_snapshots(event_id, captured_at_utc DESC);
                """
            )

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(self.path, timeout=10.0)
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    def capture(
        self,
        rows: Iterable[Mapping[str, Any]],
        raw_receipts: Iterable[Mapping[str, Any]],
    ) -> None:
        receipts = list(raw_receipts)
        receipt_by_event = {
            str(receipt.get("event_id") or ""): receipt for receipt in receipts
        }
        with self._connect() as connection:
            for source_row in rows:
                row = dict(source_row)
                event_id = str(row.get("event_id") or "").strip()
                if not event_id:
                    raise ValueError("macro release event_id is required")
                receipt = receipt_by_event.get(event_id, {})
                captured_at = str(
                    receipt.get("captured_at_utc")
                    or row.get("received_at_utc")
                    or row.get("captured_at_utc")
                    or ""
                ).strip()
                if not captured_at:
                    raise ValueError(f"captured_at_utc is required for {event_id}")
                source_type = str(
                    receipt.get("source_type") or row.get("source_type") or "FACT"
                ).strip().upper()
                raw_sha256 = str(receipt.get("raw_sha256") or "").strip().lower()
                if len(raw_sha256) != 64 or any(ch not in "0123456789abcdef" for ch in raw_sha256):
                    raise ValueError(f"valid raw_sha256 is required for {event_id}")
                payload = json.dumps(
                    row, ensure_ascii=False, sort_keys=True, separators=(",", ":")
                )
                existing = connection.execute(
                    """
                    SELECT payload_json, raw_sha256
                    FROM macro_release_snapshots
                    WHERE event_id=? AND captured_at_utc=? AND source_type=?
                    """,
                    (event_id, captured_at, source_type),
                ).fetchone()
                if existing is not None:
                    if existing != (payload, raw_sha256):
                        raise ValueError(
                            f"immutable snapshot conflict for {event_id} at {captured_at}"
                        )
                    continue
                connection.execute(
                    """
                    INSERT INTO macro_release_snapshots (
                      event_id, captured_at_utc, source_type, payload_json, raw_sha256
                    ) VALUES (?, ?, ?, ?, ?)
                    """,
                    (event_id, captured_at, source_type, payload, raw_sha256),
                )

    def latest(
        self,
        window_start: str | None,
        window_end: str | None,
    ) -> list[dict[str, Any]]:
        with self._connect() as connection:
            records = connection.execute(
                """
                SELECT event_id, captured_at_utc, payload_json
                FROM macro_release_snapshots
                ORDER BY event_id, captured_at_utc DESC, source_type
                """
            ).fetchall()
        newest: dict[str, dict[str, Any]] = {}
        for event_id, _captured_at, payload in records:
            if event_id in newest:
                continue
            row = json.loads(payload)
            event_time = str(
                row.get("scheduled_at_utc")
                or row.get("released_at_utc")
                or row.get("received_at_utc")
                or ""
            )
            if window_start and event_time and event_time < window_start:
                continue
            if window_end and event_time and event_time > window_end:
                continue
            newest[event_id] = row
        return sorted(
            newest.values(),
            key=lambda row: (str(row.get("scheduled_at_utc") or ""), str(row["event_id"])),
        )


__all__ = ["MacroReleaseStore"]
