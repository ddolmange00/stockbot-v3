"""The desk section store: one small SQLite file the Rust desk reads (``desk_sections.v2``).

Since v2 the Python job only *collects*; the Rust desk (``stock-host``
``legacy_import::desk_projection``) projects the screen sections itself from the durable sources
the market-data axes write and from what this store carries:

* ``section(name, payload, content_hash, revision, written_at_utc, origin)`` — the sections whose
  producer is retired, seeded once from the last legacy export (``origin = LEGACY_FROZEN``,
  ``seed.py``). ``payload`` is the section's JSON exactly as the legacy export carried it.
* ``observation(name, payload, content_hash, revision, fetched_at_utc)`` — what the collector
  observed that is not a durable file: the network axes (written by the Rust collector
  ``stock-surface desk-collect``, each fetched only when its TTL is due), the job's own facts
  (trading mode, order-gate verdict, resolved roots) and the XKRX holiday table (this Python job). ``fetched_at_utc`` is when the axis was last fetched (the TTL clock),
  moved even when the content is unchanged; ``revision`` moves only when the content changes.
* ``meta`` — ``schema`` (``desk_sections.v2``), ``surface_schema`` (``surface_snapshot.v1``, the
  section contract), ``store_id`` (fixed at creation), ``revision`` (bumped once per publish that
  changed any row) and ``generated_at_utc`` (the last collector run of either writer — the
  export-age heartbeat), with each writer's own: ``generated_at_utc.python`` (this job) and
  ``generated_at_utc.rust`` (``stock-surface desk-collect``, which owns the network axes' rows).

A v1 store (``desk_sections.v1``: the Python job also wrote the projected sections) is upgraded in
place on the first v2 publish: its ``DESK_JOB`` rows and ``axis_fetch`` table are dropped (a
derived cache; the frozen rows are kept) and every network axis is due again.

Rollback journal (``journal_mode=DELETE``), not WAL: a WAL reader needs the ``-shm`` file and may
create it, and the Rust reader opens the file read-only and creates nothing. A commit holds the
write lock for milliseconds; a reader that meets it retries on its next poll.
"""
from __future__ import annotations

import hashlib
import json
import sqlite3
import uuid
from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from pathlib import Path
from typing import Any

STORE_SCHEMA = "desk_sections.v2"
_V1_SCHEMA = "desk_sections.v1"
STORE_FILENAME = "desk_sections.sqlite"
ORIGIN_LEGACY_FROZEN = "LEGACY_FROZEN"
_ORIGINS = frozenset({ORIGIN_LEGACY_FROZEN})

_DDL = (
    "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS section ("
    " name TEXT PRIMARY KEY,"
    " payload TEXT NOT NULL,"
    " content_hash TEXT NOT NULL,"
    " revision INTEGER NOT NULL,"
    " written_at_utc TEXT NOT NULL,"
    " origin TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS observation ("
    " name TEXT PRIMARY KEY,"
    " payload TEXT NOT NULL,"
    " content_hash TEXT NOT NULL,"
    " revision INTEGER NOT NULL,"
    " fetched_at_utc TEXT NOT NULL)",
)


def desk_sections_path(observe_dir: str | Path) -> Path:
    return Path(observe_dir) / STORE_FILENAME


def encode_section(section: object) -> str:
    """The stored JSON text of one row (non-finite floats refused, as the Rust parser does)."""
    return json.dumps(section, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def _digest(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


@dataclass(frozen=True)
class PublishReceipt:
    revision: int
    changed: tuple[str, ...]
    removed: tuple[str, ...]


@dataclass(frozen=True)
class Observation:
    """One collected value and when it was fetched."""

    payload: object
    fetched_at_utc: str


class DeskSectionStore:
    """Writer side. Every method opens, commits and closes its own connection."""

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)

    def _connect(self) -> sqlite3.Connection:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        conn = sqlite3.connect(self.path, timeout=10.0, isolation_level=None)
        conn.execute("PRAGMA journal_mode=DELETE")
        conn.execute("PRAGMA busy_timeout=10000")
        for statement in _DDL:
            conn.execute(statement)
        return conn

    def _rows(self, sql: str) -> list[tuple[Any, ...]]:
        if not self.path.exists():
            return []
        conn = self._connect()
        try:
            return conn.execute(sql).fetchall()
        finally:
            conn.close()

    def read_sections(self, names: Iterable[str] | None = None) -> dict[str, Any]:
        """Stored frozen payloads (parsed), all or the named ones. Missing store = ``{}``."""
        wanted = None if names is None else set(names)
        return {
            name: json.loads(payload)
            for name, payload in self._rows("SELECT name, payload FROM section")
            if wanted is None or name in wanted
        }

    def origins(self) -> dict[str, str]:
        return dict(self._rows("SELECT name, origin FROM section"))

    def read_observations(self) -> dict[str, Any]:
        """Stored observations (parsed). Missing store = ``{}``."""
        return {
            name: json.loads(payload)
            for name, payload in self._rows("SELECT name, payload FROM observation")
        }

    def axis_fetched_at(self) -> dict[str, str]:
        return dict(self._rows("SELECT name, fetched_at_utc FROM observation"))

    def publish(
        self,
        *,
        generated_at_utc: str,
        surface_schema: str,
        sections: Mapping[str, object] | None = None,
        origin: str = ORIGIN_LEGACY_FROZEN,
        observations: Mapping[str, Observation] | None = None,
        remove: Iterable[str] = (),
        heartbeat: bool = True,
    ) -> PublishReceipt:
        """Upsert the rows whose stored text differs, in one transaction.

        ``heartbeat`` moves ``meta.generated_at_utc`` to this run's cutoff even when nothing
        changed (the reader's export-age clock). A seed run passes ``heartbeat=False`` so frozen
        rows never make the store look freshly produced.
        """
        if origin not in _ORIGINS:
            raise ValueError(f"unknown section origin {origin!r}")
        encoded_sections = {name: encode_section(v) for name, v in (sections or {}).items()}
        encoded_observations = {
            name: (encode_section(o.payload), o.fetched_at_utc)
            for name, o in (observations or {}).items()
        }
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            meta = dict(conn.execute("SELECT key, value FROM meta").fetchall())
            schema = meta.get("schema")
            if schema == _V1_SCHEMA:
                _upgrade_v1(conn)
                meta = dict(conn.execute("SELECT key, value FROM meta").fetchall())
            elif schema not in (None, STORE_SCHEMA):
                raise ValueError(f"desk section store schema {schema!r} is not {STORE_SCHEMA}")
            if "store_id" not in meta:
                _put(conn, "store_id", uuid.uuid4().hex)
            _put(conn, "schema", STORE_SCHEMA)
            revision = int(meta.get("revision") or 0)
            stored_sections = dict(conn.execute("SELECT name, content_hash FROM section").fetchall())
            stored_observations = dict(
                conn.execute("SELECT name, content_hash FROM observation").fetchall()
            )
            changed: list[str] = []
            pending_sections = []
            for name, text in encoded_sections.items():
                digest = _digest(text)
                if stored_sections.get(name) != digest:
                    changed.append(name)
                    pending_sections.append((name, text, digest))
            pending_observations = []
            for name, (text, fetched_at) in encoded_observations.items():
                digest = _digest(text)
                if stored_observations.get(name) != digest:
                    changed.append(name)
                    pending_observations.append((name, text, digest, fetched_at))
            removed = sorted(set(remove) & stored_sections.keys())
            if pending_sections or pending_observations or removed:
                revision += 1
                for name, text, digest in pending_sections:
                    conn.execute(
                        "INSERT INTO section(name, payload, content_hash, revision, written_at_utc, origin)"
                        " VALUES (?, ?, ?, ?, ?, ?)"
                        " ON CONFLICT(name) DO UPDATE SET payload=excluded.payload,"
                        " content_hash=excluded.content_hash, revision=excluded.revision,"
                        " written_at_utc=excluded.written_at_utc, origin=excluded.origin",
                        (name, text, digest, revision, generated_at_utc, origin),
                    )
                for name, text, digest, fetched_at in pending_observations:
                    conn.execute(
                        "INSERT INTO observation(name, payload, content_hash, revision, fetched_at_utc)"
                        " VALUES (?, ?, ?, ?, ?)"
                        " ON CONFLICT(name) DO UPDATE SET payload=excluded.payload,"
                        " content_hash=excluded.content_hash, revision=excluded.revision,"
                        " fetched_at_utc=excluded.fetched_at_utc",
                        (name, text, digest, revision, fetched_at),
                    )
                for name in removed:
                    conn.execute("DELETE FROM section WHERE name = ?", (name,))
                _put(conn, "revision", str(revision))
            # An unchanged observation still moves its TTL clock (no revision: nothing to re-read).
            for name, (_text, fetched_at) in encoded_observations.items():
                conn.execute(
                    "UPDATE observation SET fetched_at_utc = ? WHERE name = ?", (fetched_at, name)
                )
            _put(conn, "surface_schema", surface_schema)
            if heartbeat:
                _put(conn, "generated_at_utc", generated_at_utc)
                # This writer's own heartbeat: the Rust collector (``stock-surface desk-collect``)
                # moves ``generated_at_utc`` too, so a stopped Python job shows only here.
                _put(conn, "generated_at_utc.python", generated_at_utc)
            conn.execute("COMMIT")
        except BaseException:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        return PublishReceipt(revision=revision, changed=tuple(changed), removed=tuple(removed))


def _upgrade_v1(conn: sqlite3.Connection) -> None:
    """v1 → v2 in the open transaction: the projected rows are the Rust desk's now."""
    conn.execute("DELETE FROM section WHERE origin != ?", (ORIGIN_LEGACY_FROZEN,))
    conn.execute("DROP TABLE IF EXISTS axis_fetch")
    # Every row the reader imported is gone or kept: a revision bump makes it re-read the store.
    revision = conn.execute("SELECT value FROM meta WHERE key = 'revision'").fetchone()
    _put(conn, "revision", str(int(revision[0] if revision else 0) + 1))


def _put(conn: sqlite3.Connection, key: str, value: str) -> None:
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?, ?)"
        " ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        (key, value),
    )
