"""Append-only point-in-time store for official macro release observations."""

from __future__ import annotations

import json
import sqlite3
from collections.abc import Iterable, Mapping
from pathlib import Path
from typing import Any

#: 이 원장의 파일명(state 계층).  구 호출부들이 리터럴을 각자 들고 있었다 — 소유는 store 자신이다.
MACRO_RELEASE_STORE_FILENAME = "macro_releases.sqlite3"


class MacroReleaseStore:
    """Persist immutable source snapshots and project one accumulated row per event.

    A release can legitimately gain fields over time (schedule -> consensus -> actual).  Each
    observation therefore has its own capture timestamp.  Reusing the exact primary key with a
    different payload is rejected instead of silently rewriting history.  Reads fold the
    snapshots of an event in capture order (see :meth:`latest`) so a later schedule-only
    capture cannot erase an ``actual`` that was already observed.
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
        *,
        as_of_utc: str | None = None,
    ) -> list[dict[str, Any]]:
        """Return one accumulated row per event.  Snapshots on disk stay immutable.

        Returning only the newest capture per event erased an already published ``actual``
        as soon as a later schedule-only capture arrived, which is the opposite of the
        schedule -> consensus -> actual accumulation this store promises.  Snapshots are
        therefore folded oldest-first and a later ``None`` never overwrites an earlier
        observed value, so an observed measurement can no longer disappear from a read.

        ``as_of_utc`` stops the fold at a capture timestamp, giving a point-in-time read of
        what was known then.  ``None`` (default) folds every capture.
        """
        with self._connect() as connection:
            records = connection.execute(
                """
                SELECT event_id, captured_at_utc, payload_json
                FROM macro_release_snapshots
                ORDER BY event_id, captured_at_utc, source_type
                """
            ).fetchall()
        accumulated: dict[str, dict[str, Any]] = {}
        arrivals: dict[str, dict[str, str]] = {}
        for event_id, captured_at, payload in records:
            if as_of_utc and str(captured_at) > as_of_utc:
                continue
            target = accumulated.setdefault(event_id, {})
            decoded = json.loads(payload)
            # 도착시각 파생(감사 A5): 수집기가 매 사이클 행을 새로 만들며 ``received_at_utc`` 를
            # 갱신해 "언제 알게 됐나"가 매일 전진하던 결함의 원장측 정본.  스냅샷 자체는 불변이고,
            # 여기서 **처음 관측된 시각**을 ledger 순서로 파생해 함께 낸다.
            stamps = arrivals.setdefault(event_id, {})
            stamps.setdefault("first_captured_at_utc", str(captured_at))
            if decoded.get("actual") is not None:
                stamps.setdefault("actual_first_captured_at_utc", str(captured_at))
            for key, value in decoded.items():
                if value is not None or key not in target:
                    target[key] = value
        for event_id, target in accumulated.items():
            target.update(arrivals.get(event_id, {}))
        selected: list[dict[str, Any]] = []
        for row in accumulated.values():
            event_time = str(
                row.get("scheduled_at_utc")
                or row.get("released_at_utc")
                or row.get("received_at_utc")
                or ""
            )
            if not event_time:
                # No schedule, release or receive timestamp at all.  A windowed read cannot
                # honestly place such a row inside the window, so it is kept only for
                # unwindowed reads instead of passing every window by accident.
                if window_start or window_end:
                    continue
            elif (window_start and event_time < window_start) or (
                window_end and event_time > window_end
            ):
                continue
            selected.append(row)
        return sorted(
            selected,
            key=lambda row: (str(row.get("scheduled_at_utc") or ""), str(row["event_id"])),
        )


__all__ = ["MACRO_RELEASE_STORE_FILENAME", "MacroReleaseStore"]
