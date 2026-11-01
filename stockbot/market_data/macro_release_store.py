"""Append-only point-in-time store for official macro release observations."""

from __future__ import annotations

import json
import sqlite3
import time
from collections.abc import Iterable, Mapping
from contextlib import closing, contextmanager
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.macro_actual import ACTUAL_RECEIPT_FIELDS
from stockbot.shared.contracts.macro_release_scope import (
    add_exclusion,
    empty_exclusions,
    release_scope_exclusion,
)
from stockbot.shared.utils.file_lock import try_lock_exclusive, unlock

#: 이 원장의 파일명(state 계층).  구 호출부들이 리터럴을 각자 들고 있었다 — 소유는 store 자신이다.
MACRO_RELEASE_STORE_FILENAME = "macro_releases.sqlite3"
MACRO_FOLD_POLICY_VERSION = "macro-fold.v2.same_capture_measurements"

# The value and its basis/clock travel together. Missing companions in a new
# observation must not inherit proof from a different capture.
_ACTUAL_CAPTURE_FIELDS = (*(key for key in ACTUAL_RECEIPT_FIELDS
                           if key not in {"event_id", "kind", "country"}), "actual_labor_components")
_EXPECTATION_CAPTURE_BUNDLES = {
    "survey_consensus": ("survey_consensus", "survey_consensus_raw", "consensus_captured_at_utc", "consensus_source"),
    "model_nowcast": ("model_nowcast", "model_nowcast_as_of", "model_nowcast_source",
                      "model_nowcast_captured_at_utc", "model_nowcast_raw_sha256"),
}
_EXPECTATION_CAPTURE_FIELDS = frozenset(key for fields in _EXPECTATION_CAPTURE_BUNDLES.values() for key in fields)


class MacroSourceOwnershipUnavailable(RuntimeError):
    """The shared creator/writer/publication source ownership cannot be acquired."""


@contextmanager
def macro_source_guard(path: Path):
    """OS-owned lock shared by creators and publishers, even before the DB exists.

    One persistent metadata byte, not source data. Read-only latest never takes it.
    Never unlink this coordinator: deleting a held lock file would split ownership.
    """
    source = path.resolve()
    source.parent.mkdir(parents=True, exist_ok=True)
    with source.with_suffix(source.suffix + ".source.lock").open("a+b") as handle:
        deadline = time.monotonic() + 5.0
        while not try_lock_exclusive(handle):
            if time.monotonic() >= deadline:
                raise MacroSourceOwnershipUnavailable("macro source creator/writer/publication ownership unavailable")
            time.sleep(.02)
        try:
            yield
        finally:
            unlock(handle)


def _instant(value: str) -> datetime:
    """Compare instants, not timestamp spellings; preserve original receipt text on disk."""
    parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    if parsed.tzinfo is None:
        raise ValueError("macro timestamp must include a timezone")
    return parsed.astimezone(UTC)


class MacroReleaseStore:
    """Persist immutable source snapshots and project one accumulated row per event.

    A release can legitimately gain fields over time (schedule -> consensus -> actual).  Each
    observation therefore has its own capture timestamp.  Reusing the exact primary key with a
    different payload is rejected instead of silently rewriting history.  Reads fold the
    snapshots of an event in capture order (see :meth:`latest`) so a later schedule-only
    capture cannot erase an ``actual`` that was already observed.
    """

    def __init__(self, path: str | Path, *, read_only: bool = False) -> None:
        self.path = Path(path)
        self.read_only = read_only
        if read_only:
            return
        with macro_source_guard(self.path), closing(self._connect()) as connection, connection:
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

    def _connect(self, *, read_only: bool | None = None) -> sqlite3.Connection:
        readonly = self.read_only if read_only is None else read_only
        if readonly:
            connection = sqlite3.connect(f"{self.path.resolve().as_uri()}?mode=ro", uri=True, timeout=10.0)
        else:
            connection = sqlite3.connect(self.path, timeout=10.0)
        try:
            # Keep committed WAL/SHM owned by the writer, while closing its handle now.
            # Close-time checkpoint/deletion otherwise moves to GC or makes a later
            # read-only consumer create the sidecars. Normal WAL auto-checkpoint stays on.
            connection.setconfig(sqlite3.SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, True)
            if not readonly:
                connection.execute("PRAGMA journal_mode=WAL")
                connection.execute("PRAGMA busy_timeout=10000")
        except BaseException:
            connection.close()
            raise
        return connection

    def capture(
        self,
        rows: Iterable[Mapping[str, Any]],
        raw_receipts: Iterable[Mapping[str, Any]],
    ) -> None:
        if self.read_only:
            raise sqlite3.OperationalError("attempt to write a readonly database")
        receipts = list(raw_receipts)
        receipt_by_event = {
            str(receipt.get("event_id") or ""): receipt for receipt in receipts
        }
        with macro_source_guard(self.path), closing(self._connect()) as connection, connection:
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
        therefore folded oldest-first. Schedule-only captures retain observations. A new
        measurement replaces its entire basis, including missing companions, so a prior
        capture cannot supply the clock or comparison value of a newer observation.

        ``as_of_utc`` stops the fold at a capture timestamp, giving a point-in-time read of
        what was known then.  ``None`` (default) folds every capture.

        Folded rows that are not release events (``macro_release_scope.release_scope_exclusion``:
        a US row scheduled by the retired FairEconomy export, a BLS row that is another release
        than its kind) are left out; :meth:`latest_with_exclusions` says which and why.
        """
        return self.latest_with_exclusions(window_start, window_end, as_of_utc=as_of_utc)[0]

    def latest_with_exclusions(
        self,
        window_start: str | None,
        window_end: str | None,
        *,
        as_of_utc: str | None = None,
    ) -> tuple[list[dict[str, Any]], dict[str, Any]]:
        """:meth:`latest` plus the rows it left out — ``{policy_version, counts, event_ids}`` by reason."""
        with closing(self._connect(read_only=True)) as connection:
            return self._scoped_on_connection(connection, window_start, window_end, as_of_utc=as_of_utc)

    @contextmanager
    def publication_read(self, window_start: str, window_end: str, *, as_of_utc: str):
        with macro_source_guard(self.path), self._publication_read(window_start, window_end, as_of_utc=as_of_utc) as events:
            yield events

    @contextmanager
    def _publication_read(self, window_start: str, window_end: str, *, as_of_utc: str):
        """Hold existing SQLite writers only over a bounded derived-cache publication.

        mode=rw never creates a missing ledger; no DDL, WAL configuration or payload updates.
        A read transaction alone would not exclude WAL commits, so reserve the writer slot
        before reading the exact PIT input. Always roll back this zero-update transaction.
        """
        with closing(sqlite3.connect(f"{self.path.resolve().as_uri()}?mode=rw", uri=True, timeout=5.0)) as connection:
            connection.setconfig(sqlite3.SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, True)
            connection.execute("BEGIN IMMEDIATE")
            try:
                yield self._scoped_on_connection(connection, window_start, window_end, as_of_utc=as_of_utc)[0]
            finally:
                connection.rollback()

    @classmethod
    def _scoped_on_connection(
        cls,
        connection: sqlite3.Connection,
        window_start: str | None,
        window_end: str | None,
        *,
        as_of_utc: str | None,
    ) -> tuple[list[dict[str, Any]], dict[str, Any]]:
        """The folded, windowed rows split into release events and the excluded rest.

        A selection after the fold (like the window): each event's accumulation is unchanged
        (``MACRO_FOLD_POLICY_VERSION``); only which folded rows are release events is decided here.
        """
        kept: list[dict[str, Any]] = []
        exclusions = empty_exclusions()
        for row in cls._latest_on_connection(connection, window_start, window_end, as_of_utc=as_of_utc):
            reason = release_scope_exclusion(row)
            if reason is None:
                kept.append(row)
            else:
                add_exclusion(exclusions, reason, str(row.get("event_id") or ""))
        return kept, exclusions

    @staticmethod
    def _latest_on_connection(connection, window_start, window_end, *, as_of_utc):
        records = connection.execute(
            """
            SELECT event_id, captured_at_utc, payload_json, source_type, raw_sha256
            FROM macro_release_snapshots
            ORDER BY event_id, captured_at_utc, source_type
            """
        ).fetchall()
        accumulated: dict[str, dict[str, Any]] = {}
        arrivals: dict[str, dict[str, str]] = {}
        cutoff = _instant(as_of_utc) if as_of_utc else None
        start = _instant(window_start) if window_start else None
        end = _instant(window_end) if window_end else None
        # Different offsets and Z/+00:00 represent the same clock. String ordering can
        # fold a later revision first or exclude a capture exactly at the requested cutoff.
        timed_records = sorted(
            ((_instant(str(captured)), event_id, str(captured), payload, source, raw_sha256)
             for event_id, captured, payload, source, raw_sha256 in records),
            key=lambda record: (record[1], record[0], record[2], record[4]),
        )
        current_actuals: dict[str, dict[str, Any]] = {}
        unapplied_inputs: dict[str, dict[str, Any]] = {}
        for instant, event_id, captured_at, payload, source, raw_sha256 in timed_records:
            if cutoff is not None and instant > cutoff:
                continue
            target = accumulated.setdefault(event_id, {})
            decoded = json.loads(payload)
            if not isinstance(decoded, dict):
                raise ValueError("macro snapshot payload is not an object")
            # 도착시각 파생(감사 A5): 수집기가 매 사이클 행을 새로 만들며 ``received_at_utc`` 를
            # 갱신해 "언제 알게 됐나"가 매일 전진하던 결함의 원장측 정본.  스냅샷 자체는 불변이고,
            # 여기서 **처음 관측된 시각**을 ledger 순서로 파생해 함께 낸다.
            stamps = arrivals.setdefault(event_id, {})
            stamps.setdefault("first_captured_at_utc", str(captured_at))
            if decoded.get("actual") is not None:
                stamps.setdefault("actual_first_captured_at_utc", str(captured_at))
                current_actuals[event_id] = {
                    "schema": "macro_actual_receipt.v1", "captured_at_utc": captured_at,
                    "source_type": source, "raw_sha256": raw_sha256,
                    "hash_basis": "STORED_CAPTURE_RECEIPT",
                    "values": {key: decoded.get(key) for key in ACTUAL_RECEIPT_FIELDS},
                    **({"labor_components": decoded["actual_labor_components"]}
                       if "actual_labor_components" in decoded else {}),
                }
            for key, value in decoded.items():
                if key in _EXPECTATION_CAPTURE_FIELDS:
                    continue
                if value is not None or key not in target:
                    target[key] = value
            if decoded.get("actual") is not None:
                for key in _ACTUAL_CAPTURE_FIELDS:
                    if key in decoded:
                        target[key] = decoded[key]
                    else:
                        target.pop(key, None)
            for anchor, fields in _EXPECTATION_CAPTURE_BUNDLES.items():
                if decoded.get(anchor) is not None:
                    for key in fields:
                        if key in decoded:
                            target[key] = decoded[key]
                        else:
                            target.pop(key, None)
                elif any(key in decoded for key in fields):
                    # Keep the last unobserved input separately, never restamp the last
                    # accepted value. All earlier raw snapshots remain immutable in SQL.
                    unapplied_inputs.setdefault(event_id, {})[anchor] = {
                        "reason": "NO_NEW_OBSERVATION", "captured_at_utc": captured_at,
                        "source_type": source, "raw_sha256": raw_sha256,
                        "fields": {key: decoded[key] for key in fields if key in decoded},
                    }
                    if target.get(anchor) is None:
                        for key in fields:
                            if key in decoded:
                                target[key] = decoded[key]
                            else:
                                target.pop(key, None)
        for event_id, target in accumulated.items():
            target["fold_policy_version"] = MACRO_FOLD_POLICY_VERSION
            target.update(arrivals.get(event_id, {}))
            if event_id in current_actuals:
                target["actual_receipt"] = current_actuals[event_id]
            if event_id in unapplied_inputs:
                target["unapplied_capture_inputs"] = unapplied_inputs[event_id]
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
            elif start is not None or end is not None:
                event_instant = _instant(event_time)
                if ((start is not None and event_instant < start)
                        or (end is not None and event_instant > end)):
                    continue
            selected.append(row)
        return sorted(
            selected,
            key=lambda row: (str(row.get("scheduled_at_utc") or ""), str(row["event_id"])),
        )


__all__ = ["MACRO_FOLD_POLICY_VERSION", "MACRO_RELEASE_STORE_FILENAME", "MacroReleaseStore"]
