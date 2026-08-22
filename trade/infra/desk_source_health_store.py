"""Cross-process refresh leases and durable desk source health."""

from __future__ import annotations

import sqlite3
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any


def _utc_iso(value: datetime) -> str:
    if value.tzinfo is None:
        value = value.replace(tzinfo=UTC)
    return value.astimezone(UTC).isoformat()


def _age_seconds(then: str | None, now: datetime) -> float | None:
    if not then:
        return None
    try:
        parsed = datetime.fromisoformat(then.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return max(0.0, round((now.astimezone(UTC) - parsed.astimezone(UTC)).total_seconds(), 3))


class DeskSourceHealthStore:
    """Serialize source refreshes across runner and analysis-worker processes."""

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.path.parent.mkdir(parents=True, exist_ok=True)
        with self._connect() as connection:
            connection.executescript(
                """
                CREATE TABLE IF NOT EXISTS desk_source_health (
                  source TEXT PRIMARY KEY,
                  status TEXT NOT NULL,
                  last_attempt_at TEXT,
                  last_success_at TEXT,
                  row_count INTEGER,
                  error_code TEXT,
                  error TEXT,
                  next_retry_at TEXT,
                  lease_until TEXT,
                  updated_at_utc TEXT NOT NULL
                );
                """
            )

    def _connect(self) -> sqlite3.Connection:
        connection = sqlite3.connect(self.path, timeout=10.0, isolation_level=None)
        connection.row_factory = sqlite3.Row
        connection.execute("PRAGMA journal_mode=WAL")
        connection.execute("PRAGMA busy_timeout=10000")
        return connection

    def claim(self, source: str, *, now: datetime, lease_seconds: int = 300) -> bool:
        """Atomically claim a due source without disturbing its last successful state."""
        now_iso = _utc_iso(now)
        lease_until = _utc_iso(now + timedelta(seconds=max(1, lease_seconds)))
        with self._connect() as connection:
            connection.execute("BEGIN IMMEDIATE")
            row = connection.execute(
                "SELECT next_retry_at, lease_until FROM desk_source_health WHERE source=?",
                (source,),
            ).fetchone()
            if row is not None and (
                (row["lease_until"] and row["lease_until"] > now_iso)
                or (row["next_retry_at"] and row["next_retry_at"] > now_iso)
            ):
                connection.execute("COMMIT")
                return False
            connection.execute(
                """
                INSERT INTO desk_source_health (
                  source, status, last_attempt_at, lease_until, updated_at_utc
                ) VALUES (?, 'RUNNING', ?, ?, ?)
                ON CONFLICT(source) DO UPDATE SET
                  status='RUNNING', last_attempt_at=excluded.last_attempt_at,
                  lease_until=excluded.lease_until, updated_at_utc=excluded.updated_at_utc
                """,
                (source, now_iso, lease_until, now_iso),
            )
            connection.execute("COMMIT")
        return True

    def succeed(
        self,
        source: str,
        *,
        now: datetime,
        cadence_seconds: int,
        row_count: int | None = None,
        status: str = "OK",
    ) -> None:
        now_iso = _utc_iso(now)
        next_retry = _utc_iso(now + timedelta(seconds=max(1, cadence_seconds)))
        with self._connect() as connection:
            connection.execute(
                """
                UPDATE desk_source_health SET
                  status=?, last_success_at=?, row_count=?, error_code=NULL, error=NULL,
                  next_retry_at=?, lease_until=NULL, updated_at_utc=?
                WHERE source=?
                """,
                (status, now_iso, row_count, next_retry, now_iso, source),
            )

    def fail(
        self,
        source: str,
        *,
        now: datetime,
        error: str,
        retry_seconds: int = 60,
        error_code: str = "SOURCE_REFRESH_ERROR",
    ) -> None:
        now_iso = _utc_iso(now)
        next_retry = _utc_iso(now + timedelta(seconds=max(1, retry_seconds)))
        with self._connect() as connection:
            connection.execute(
                """
                UPDATE desk_source_health SET
                  status='ERROR', error_code=?, error=?, next_retry_at=?, lease_until=NULL,
                  updated_at_utc=? WHERE source=?
                """,
                (error_code, error, next_retry, now_iso, source),
            )

    def snapshot(self, *, now: datetime) -> dict[str, Any]:
        with self._connect() as connection:
            rows = connection.execute(
                "SELECT * FROM desk_source_health ORDER BY source"
            ).fetchall()
        sources: dict[str, dict[str, Any]] = {}
        for row in rows:
            values = dict(row)
            values.pop("lease_until", None)
            values.pop("updated_at_utc", None)
            values["age_s"] = _age_seconds(values.get("last_success_at"), now)
            sources[str(values["source"])] = values
        return {
            "schema": "desk_source_health.v1",
            "updated_at_utc": _utc_iso(now),
            "sources": sources,
        }


__all__ = ["DeskSourceHealthStore"]
