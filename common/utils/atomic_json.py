"""Atomic JSON read/write utilities.

Write strategy: write to a .tmp sibling, then os.replace() — which is
atomic on POSIX. Readers never see a partial file.

Append-only JSONL logging is also provided for audit trails.
"""
from __future__ import annotations

import json
import os
import tempfile
from datetime import UTC, datetime
from pathlib import Path
from typing import Any


class AtomicWriteError(OSError):
    pass


def write_json(path: str | Path, data: dict[str, Any], *, indent: int = 2) -> None:
    """Write *data* to *path* atomically.

    A temporary file is written in the same directory, then renamed over the
    destination. This guarantees that readers always see either the old file
    or the complete new file — never a partial write.

    Raises AtomicWriteError if the write or rename fails.
    """
    dest = Path(path)
    dest.parent.mkdir(parents=True, exist_ok=True)

    try:
        fd, tmp_path = tempfile.mkstemp(dir=dest.parent, suffix=".tmp")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump(data, fh, ensure_ascii=False, indent=indent)
                fh.write("\n")
        except Exception:
            os.unlink(tmp_path)
            raise
        os.replace(tmp_path, dest)
    except OSError as exc:
        raise AtomicWriteError(f"atomic write failed for {dest}: {exc}") from exc


def read_json(path: str | Path) -> dict[str, Any]:
    """Read and parse a JSON file.

    Raises FileNotFoundError if the file does not exist.
    Raises json.JSONDecodeError if the content is not valid JSON.
    """
    dest = Path(path)
    with dest.open("r", encoding="utf-8") as fh:
        return json.load(fh)


def read_json_or_none(path: str | Path) -> dict[str, Any] | None:
    """Return parsed JSON dict, or None if the file does not exist."""
    try:
        return read_json(path)
    except FileNotFoundError:
        return None


def append_jsonl(path: str | Path, record: dict[str, Any]) -> None:
    """Append *record* as a single JSON line to an append-only log file.

    The file is created if it does not exist. Each line is a complete JSON
    object followed by a newline — standard JSONL format.

    This is NOT atomic per-record because appends to a single file cannot
    be made atomic without a lock. Use a dedicated writer process or accept
    that concurrent writers may interleave lines.
    """
    dest = Path(path)
    dest.parent.mkdir(parents=True, exist_ok=True)
    with dest.open("a", encoding="utf-8") as fh:
        fh.write(json.dumps(record, ensure_ascii=False))
        fh.write("\n")


def read_jsonl(path: str | Path) -> list:
    """Read all records from a JSONL file. Returns empty list if missing."""
    dest = Path(path)
    if not dest.exists():
        return []
    records = []
    with dest.open("r", encoding="utf-8") as fh:
        for lineno, line in enumerate(fh, 1):
            line = line.strip()
            if not line:
                continue
            try:
                records.append(json.loads(line))
            except json.JSONDecodeError as exc:
                raise json.JSONDecodeError(
                    f"{dest}:{lineno}: {exc.msg}", exc.doc, exc.pos
                ) from None
    return records


def utc_now_iso() -> str:
    return datetime.now(UTC).isoformat()
