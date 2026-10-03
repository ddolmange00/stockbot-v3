"""Persistent cache of immutable SEC EDGAR filing documents (SQLite, compressed bytes).

What is cached: a file inside one filing's folder, ``https://www.sec.gov/Archives/edgar/data/<cik>/
<accession, 18 digits>/<file>`` — the primary document, its exhibits, the filing index page, Form 4 /
Schedule 13D/G XML. EDGAR never edits a disseminated filing (a correction is a new accession with
its own folder), so one such URL is the same bytes forever and can be answered from disk by every
later analysis of any instrument, in any process. Nothing else is cached: ``data.sec.gov``
submissions/companyfacts, EDGAR indexes and folder listings change.

Only a complete ``200`` body reaches :meth:`SecDocumentCache.put` (the transport raises on an error
status); a failure is never stored. Every row carries the SHA-256 of the raw bytes and is checked on
read — a row that does not decompress to its digest is dropped and the document is fetched again.

Storage: one SQLite file (WAL — the analysis job, the batch analysis and the disclosure semantics
job share it), a row per URL, the body ``zlib``-compressed (level 6; SEC HTML/XML shrinks ~5-10x).
zstd would compress better, but the deployed interpreters (CPython 3.12, no ``zstandard``) have no
zstd codec and this adds no dependency; ``codec`` is stored per row so a later codec can coexist.
An error of the cache itself (locked, disk full, corrupt file) is logged and the document is
fetched from SEC as without the cache — the cache never fails an analysis.
"""
from __future__ import annotations

import hashlib
import logging
import re
import sqlite3
import threading
import zlib
from contextlib import closing
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

logger = logging.getLogger(__name__)

SCHEMA = "sec_document_cache.v1"
#: The file under ``<observe>`` every opted-in process shares.
CACHE_FILENAME = "sec_documents.sqlite3"
_CODEC = "zlib"
_LEVEL = 6
_IMMUTABLE = re.compile(r"^https://www\.sec\.gov/Archives/edgar/data/\d+/\d{18}/[^/?#]+$")
_DDL = """\
CREATE TABLE IF NOT EXISTS meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
) STRICT;
CREATE TABLE IF NOT EXISTS documents (
  url TEXT PRIMARY KEY,
  codec TEXT NOT NULL,
  body BLOB NOT NULL,
  raw_bytes INTEGER NOT NULL,
  sha256 TEXT NOT NULL,
  stored_at_utc TEXT NOT NULL
) STRICT;
INSERT OR IGNORE INTO meta (key, value) VALUES ('schema', 'sec_document_cache.v1');
"""


def is_immutable_document(url: str) -> bool:
    """A file inside one filing's accession folder (the only URLs this cache keeps)."""
    return bool(_IMMUTABLE.match(url))


def read_pinned_document(path: str | Path, url: str, expected_sha256: str) -> bytes:
    """Read retained bytes without DDL, cache eviction or network fallback.

    This is deliberately separate from the operational cache's refetch-on-error policy:
    retrospective restoration must refuse a missing/corrupt/different document.
    """
    target = Path(path)
    if not is_immutable_document(url) or re.fullmatch(r"[0-9a-f]{64}", expected_sha256) is None:
        raise ValueError("pinned SEC document requires an immutable URL and SHA256")
    if not target.is_file():
        raise FileNotFoundError("retained SEC document database is absent")
    with closing(sqlite3.connect(f"{target.resolve().as_uri()}?mode=ro", uri=True, timeout=5.0)) as connection:
        row = connection.execute("SELECT codec, body, raw_bytes, sha256 FROM documents WHERE url = ?", (url,)).fetchone()
    if row is None:
        raise ValueError("pinned SEC document is not retained")
    codec, body, raw_bytes, digest = row
    if codec != _CODEC or digest != expected_sha256:
        raise ValueError("pinned SEC document codec/digest differs")
    try:
        decoded = zlib.decompress(body)
    except zlib.error as exc:
        raise ValueError("pinned SEC document compression is corrupt") from exc
    if len(decoded) != raw_bytes or hashlib.sha256(decoded).hexdigest() != expected_sha256:
        raise ValueError("pinned SEC document bytes/length/hash differ")
    return decoded


@dataclass
class CacheStats:
    hits: int = 0
    misses: int = 0
    stored: int = 0
    errors: int = 0


class SecDocumentCache:
    """URL → raw bytes, persisted. Thread-safe (one connection behind a lock)."""

    def __init__(self, path: str | Path) -> None:
        self.path = Path(path)
        self.stats = CacheStats()
        self._lock = threading.Lock()
        self.path.parent.mkdir(parents=True, exist_ok=True)
        conn = sqlite3.connect(
            self.path, timeout=5.0, isolation_level=None, check_same_thread=False,
        )
        try:
            conn.execute("PRAGMA busy_timeout = 5000")
            mode = conn.execute("PRAGMA journal_mode = WAL").fetchone()[0]
            if str(mode).lower() != "wal":
                raise sqlite3.OperationalError(f"journal_mode is {mode!r}, expected 'wal'")
            conn.executescript(_DDL)
            schema = conn.execute("SELECT value FROM meta WHERE key = 'schema'").fetchone()
            if schema is None or schema[0] != SCHEMA:
                raise sqlite3.OperationalError(f"schema {schema and schema[0]!r}, expected {SCHEMA!r}")
        except BaseException:
            conn.close()
            raise
        self._conn = conn
        self._stats_lock = threading.Lock()

    def _count(self, name: str) -> None:
        with self._stats_lock:
            setattr(self.stats, name, getattr(self.stats, name) + 1)

    def get(self, url: str) -> bytes | None:
        try:
            with self._lock:
                row = self._conn.execute(
                    "SELECT codec, body, sha256 FROM documents WHERE url = ?", (url,)
                ).fetchone()
        except sqlite3.Error as exc:
            self._count("errors")
            logger.warning("sec document cache read failed (%r); fetching from SEC", exc)
            return None
        if row is None:
            self._count("misses")
            return None
        codec, body, digest = row
        try:
            raw = zlib.decompress(body) if codec == _CODEC else None
        except zlib.error:
            raw = None
        if raw is None or hashlib.sha256(raw).hexdigest() != digest:
            logger.warning("sec document cache row for %s failed its digest; fetching again", url)
            self._delete(url)
            self._count("misses")
            return None
        self._count("hits")
        return raw

    def put(self, url: str, raw: bytes) -> None:
        if not is_immutable_document(url):
            raise ValueError(f"not an immutable EDGAR filing document: {url}")
        try:
            body = zlib.compress(raw, _LEVEL)
            with self._lock:
                self._conn.execute(
                    "INSERT OR IGNORE INTO documents (url, codec, body, raw_bytes, sha256, "
                    "stored_at_utc) VALUES (?, ?, ?, ?, ?, ?)",
                    (url, _CODEC, body, len(raw), hashlib.sha256(raw).hexdigest(),
                     datetime.now(UTC).isoformat()),
                )
            self._count("stored")
        except sqlite3.Error as exc:
            self._count("errors")
            logger.warning("sec document cache write failed (%r); not cached", exc)

    def _delete(self, url: str) -> None:
        try:
            with self._lock:
                self._conn.execute("DELETE FROM documents WHERE url = ?", (url,))
        except sqlite3.Error as exc:
            logger.warning("sec document cache delete failed (%r)", exc)

    def summary(self) -> dict[str, int]:
        """Rows, raw bytes and stored (compressed) bytes of the whole file."""
        with self._lock:
            rows, raw, stored = self._conn.execute(
                "SELECT COUNT(*), COALESCE(SUM(raw_bytes), 0), COALESCE(SUM(LENGTH(body)), 0) "
                "FROM documents"
            ).fetchone()
        return {"rows": int(rows), "raw_bytes": int(raw), "stored_bytes": int(stored)}

    def close(self) -> None:
        with self._lock:
            self._conn.close()


__all__ = ["CACHE_FILENAME", "SCHEMA", "CacheStats", "SecDocumentCache", "is_immutable_document", "read_pinned_document"]
