"""The desk section store: one small SQLite file the Rust desk reads (``desk_sections.v1``).

Replaces the legacy whole-file ``surface_snapshot.json`` rewrite (143 MB every two minutes) with
one row per section, rewritten only when its content changed:

* ``section(name, payload, content_hash, revision, written_at_utc, origin)`` — ``payload`` is the
  section's JSON exactly as the legacy export carried it under the same top-level key, so the Rust
  digest (``legacy_import::surface``) reduces it with the same per-section rules. ``origin`` says
  who wrote it: ``DESK_JOB`` (recomputed every run) or ``LEGACY_FROZEN`` (seeded once from the
  last legacy export because its producer is retired — see ``seed.py``).
* ``axis_fetch(name, fetched_at_utc)`` — when a network axis was last fetched, so a one-shot run
  honours the axis TTL across runs (``build.py``).
* ``meta`` — ``schema`` (``desk_sections.v1``), ``surface_schema`` (``surface_snapshot.v1``, the
  section contract), ``store_id`` (fixed at creation), ``revision`` (bumped once per run that
  changed any row) and ``generated_at_utc`` (the last run's cutoff — the export-age heartbeat).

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

STORE_SCHEMA = "desk_sections.v1"
STORE_FILENAME = "desk_sections.sqlite"
ORIGIN_DESK_JOB = "DESK_JOB"
ORIGIN_LEGACY_FROZEN = "LEGACY_FROZEN"
_ORIGINS = frozenset({ORIGIN_DESK_JOB, ORIGIN_LEGACY_FROZEN})

_DDL = (
    "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS section ("
    " name TEXT PRIMARY KEY,"
    " payload TEXT NOT NULL,"
    " content_hash TEXT NOT NULL,"
    " revision INTEGER NOT NULL,"
    " written_at_utc TEXT NOT NULL,"
    " origin TEXT NOT NULL)",
    "CREATE TABLE IF NOT EXISTS axis_fetch (name TEXT PRIMARY KEY, fetched_at_utc TEXT NOT NULL)",
)


def desk_sections_path(observe_dir: str | Path) -> Path:
    return Path(observe_dir) / STORE_FILENAME


def encode_section(section: object) -> str:
    """The stored JSON text of one section (non-finite floats refused, as the Rust parser does)."""
    return json.dumps(section, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


@dataclass(frozen=True)
class PublishReceipt:
    revision: int
    changed: tuple[str, ...]
    removed: tuple[str, ...]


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

    def read_sections(self, names: Iterable[str] | None = None) -> dict[str, Any]:
        """Stored payloads (parsed), all or the named ones. Missing store = ``{}``."""
        if not self.path.exists():
            return {}
        conn = self._connect()
        try:
            rows = conn.execute("SELECT name, payload FROM section").fetchall()
        finally:
            conn.close()
        wanted = None if names is None else set(names)
        return {
            name: json.loads(payload)
            for name, payload in rows
            if wanted is None or name in wanted
        }

    def origins(self) -> dict[str, str]:
        if not self.path.exists():
            return {}
        conn = self._connect()
        try:
            return dict(conn.execute("SELECT name, origin FROM section").fetchall())
        finally:
            conn.close()

    def axis_fetched_at(self) -> dict[str, str]:
        if not self.path.exists():
            return {}
        conn = self._connect()
        try:
            return dict(conn.execute("SELECT name, fetched_at_utc FROM axis_fetch").fetchall())
        finally:
            conn.close()

    def publish(
        self,
        sections: Mapping[str, object],
        *,
        generated_at_utc: str,
        surface_schema: str,
        origin: str = ORIGIN_DESK_JOB,
        fetched_axes: Mapping[str, str] | None = None,
        remove: Iterable[str] = (),
        heartbeat: bool = True,
    ) -> PublishReceipt:
        """Upsert the sections whose stored text differs, in one transaction.

        ``heartbeat`` moves ``meta.generated_at_utc`` to this run's cutoff even when nothing
        changed (the reader's export-age clock). A seed run passes ``heartbeat=False`` so frozen
        rows never make the store look freshly produced.
        """
        if origin not in _ORIGINS:
            raise ValueError(f"unknown section origin {origin!r}")
        encoded = {name: encode_section(value) for name, value in sections.items()}
        conn = self._connect()
        try:
            conn.execute("BEGIN IMMEDIATE")
            meta = dict(conn.execute("SELECT key, value FROM meta").fetchall())
            if meta.get("schema") not in (None, STORE_SCHEMA):
                raise ValueError(f"desk section store schema {meta.get('schema')!r} is not {STORE_SCHEMA}")
            if "store_id" not in meta:
                conn.execute(
                    "INSERT INTO meta(key, value) VALUES ('store_id', ?)", (uuid.uuid4().hex,)
                )
                conn.execute("INSERT INTO meta(key, value) VALUES ('schema', ?)", (STORE_SCHEMA,))
            revision = int(meta.get("revision") or 0)
            stored = dict(conn.execute("SELECT name, content_hash FROM section").fetchall())
            changed: list[str] = []
            pending: list[tuple[str, str, str]] = []
            for name, text in encoded.items():
                digest = hashlib.sha256(text.encode("utf-8")).hexdigest()
                if stored.get(name) != digest:
                    changed.append(name)
                    pending.append((name, text, digest))
            removed = sorted(set(remove) & stored.keys())
            if pending or removed:
                revision += 1
                for name, text, digest in pending:
                    conn.execute(
                        "INSERT INTO section(name, payload, content_hash, revision, written_at_utc, origin)"
                        " VALUES (?, ?, ?, ?, ?, ?)"
                        " ON CONFLICT(name) DO UPDATE SET payload=excluded.payload,"
                        " content_hash=excluded.content_hash, revision=excluded.revision,"
                        " written_at_utc=excluded.written_at_utc, origin=excluded.origin",
                        (name, text, digest, revision, generated_at_utc, origin),
                    )
                for name in removed:
                    conn.execute("DELETE FROM section WHERE name = ?", (name,))
                _put(conn, "revision", str(revision))
            for name, at in (fetched_axes or {}).items():
                conn.execute(
                    "INSERT INTO axis_fetch(name, fetched_at_utc) VALUES (?, ?)"
                    " ON CONFLICT(name) DO UPDATE SET fetched_at_utc=excluded.fetched_at_utc",
                    (name, at),
                )
            _put(conn, "surface_schema", surface_schema)
            if heartbeat:
                _put(conn, "generated_at_utc", generated_at_utc)
            conn.execute("COMMIT")
        except BaseException:
            if conn.in_transaction:
                conn.execute("ROLLBACK")
            raise
        finally:
            conn.close()
        return PublishReceipt(revision=revision, changed=tuple(changed), removed=tuple(removed))


def _put(conn: sqlite3.Connection, key: str, value: str) -> None:
    conn.execute(
        "INSERT INTO meta(key, value) VALUES (?, ?)"
        " ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        (key, value),
    )
