"""SHA-256 of a large write-once file, remembered across processes for a bounded time.

A reader that verifies a big immutable file against a recorded digest before trusting it
(``sec_nport``: the ~1.3 GB N-PORT generation index, on every lookup) pays a full read of the file
in every new process — per request for the short-lived data jobs. A generation file is written
once and then only read, so the same ``(resolved path, size, mtime_ns)`` is the same bytes; the
digest computed by one process answers the next ones. To keep catching damage that leaves size and
mtime alone (bit rot, an in-place overwrite that restored the mtime), a remembered digest is
trusted for ``max_age_s`` (default one day) and then the file is hashed again.

The memo is a derived fact (always recomputable), kept per user in the temp directory like the SEC
request throttle, one SQLite row per file. Any error of the memo itself = hash the file (as without
the memo). Nothing here decides whether a digest matches — the caller compares, as before.
"""
from __future__ import annotations

import hashlib
import logging
import os
import sqlite3
import tempfile
import time
from collections.abc import Callable
from pathlib import Path

logger = logging.getLogger(__name__)

_SCOPE = str(os.getuid()) if hasattr(os, "getuid") else "user"
DEFAULT_MEMO_PATH = Path(tempfile.gettempdir()) / f"stockbot-digests-{_SCOPE}" / "file_sha256.sqlite3"
DEFAULT_MAX_AGE_S = 24 * 3600.0


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        while chunk := source.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def remembered_sha256(
    path: str | Path,
    *,
    memo_path: Path = DEFAULT_MEMO_PATH,
    max_age_s: float = DEFAULT_MAX_AGE_S,
    compute: Callable[[Path], str] = sha256_file,
    clock: Callable[[], float] = time.time,
) -> str:
    """The file's SHA-256 — from the memo when the same file was hashed within ``max_age_s``."""
    target = Path(path).resolve()
    stat = target.stat()
    key = (str(target), int(stat.st_size), int(stat.st_mtime_ns))
    try:
        conn = sqlite3.connect(f"file:{memo_path.as_posix()}?mode=ro", uri=True, timeout=2.0)
        try:
            row = conn.execute(
                "SELECT sha256, hashed_at FROM digests WHERE path = ? AND size = ? AND mtime_ns = ?",
                key,
            ).fetchone()
        finally:
            conn.close()
    except sqlite3.Error:
        row = None
    if row is not None and 0 <= clock() - float(row[1]) <= max_age_s:
        return str(row[0])
    digest = compute(target)
    try:
        memo_path.parent.mkdir(parents=True, exist_ok=True)
        conn = sqlite3.connect(memo_path, timeout=2.0, isolation_level=None)
        try:
            conn.execute(
                "CREATE TABLE IF NOT EXISTS digests (path TEXT PRIMARY KEY, size INTEGER NOT NULL, "
                "mtime_ns INTEGER NOT NULL, sha256 TEXT NOT NULL, hashed_at REAL NOT NULL) STRICT"
            )
            conn.execute(
                "INSERT OR REPLACE INTO digests VALUES (?, ?, ?, ?, ?)", (*key, digest, clock()),
            )
        finally:
            conn.close()
    except (OSError, sqlite3.Error) as exc:
        logger.info("file digest memo not stored for %s: %r", target, exc)
    return digest


__all__ = ["DEFAULT_MAX_AGE_S", "DEFAULT_MEMO_PATH", "remembered_sha256", "sha256_file"]
