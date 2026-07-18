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
from enum import Enum
from pathlib import Path
from typing import Any


class AtomicWriteError(OSError):
    pass


# The full set of read/parse failures a small JSON state file can raise when DAMAGED/corrupt
# (Python 3.11): OSError (IO/permission — incl. Path.exists()), ValueError (json.JSONDecodeError +
# UnicodeDecodeError on non-UTF-8 bytes + the int-string digit-limit on a huge integer), TypeError,
# and RecursionError (deeply nested JSON). Named ONCE here so the fail-safe state readers — the kill
# switch (fail-SAFE ACTIVE) and the trading arm (fail-CLOSED disarmed), both read EACH order-loop
# tick BEFORE the protective-exit section — can never drift apart again: the kill switch once had a
# narrow ``(JSONDecodeError, OSError)`` catch that let several of these ESCAPE and crash the loop.
# Note: OverflowError is intentionally NOT here — it arises only in caller-specific coercion AFTER
# this read (e.g. the arm's datetime ``astimezone``), which the caller guards itself.
JSON_STATE_READ_ERRORS = (OSError, ValueError, TypeError, RecursionError)


class JsonStateRead(Enum):
    """Non-value outcomes of :func:`read_json_state` — kept DISTINCT from any ``json.loads`` result
    (json never returns an enum) and from each other, because fail-safe callers map MISSING and
    UNREADABLE to OPPOSITE safe directions (the kill switch: missing→inactive, damaged→ACTIVE)."""

    MISSING = "missing"        # file does not exist — the normal "no state yet"
    UNREADABLE = "unreadable"  # present but unreadable / unparseable — a DAMAGED file


def read_json_state(path: str | Path) -> Any | JsonStateRead:
    """Fail-safe read of a small JSON state file. NEVER raises.

    Returns the parsed JSON value (ANY type — the caller validates the shape and maps the result to
    its own safe direction), or ``JsonStateRead.MISSING`` (file absent) / ``JsonStateRead.UNREADABLE``
    (present but a read/parse failure in :data:`JSON_STATE_READ_ERRORS`). ``exists()`` + ``read`` +
    ``json.loads`` are wrapped in ONE guard so an ``exists()`` OSError (e.g. PermissionError) also
    fails safe rather than propagating. UTF-8 is explicit (matches :func:`write_json`'s encoding).
    ``Path(path)`` is inside the guard too, so even a non-pathlike caller input fails safe to
    UNREADABLE (TypeError) rather than crashing the order-loop tick — honouring the never-raise
    contract (Codex /codex-safety 2026-06-13)."""
    try:
        dest = Path(path)
        if not dest.exists():
            return JsonStateRead.MISSING
        return json.loads(dest.read_text(encoding="utf-8"))
    except JSON_STATE_READ_ERRORS:
        return JsonStateRead.UNREADABLE


def write_json(path: str | Path, data: dict[str, Any], *, indent: int = 2) -> None:
    """Write *data* to *path* atomically.

    A temporary file is written in the same directory, then renamed over the
    destination. This guarantees that readers always see either the old file
    or the complete new file — never a partial write.

    Non-finite floats (NaN/Infinity) are REJECTED (``allow_nan=False``): they would
    serialize as non-standard tokens that break strict parsers — the dashboard's
    browser ``JSON.parse`` foremost. Rejection surfaces the corrupt payload at write
    time while the previous good file stays in place (the rename never happens).

    Raises AtomicWriteError (⊂ OSError) if the write or rename fails — including a
    non-finite float in *data* — so every caller's existing OSError degradation path
    (log + alert + continue) covers payload corruption too.
    """
    dest = Path(path)
    dest.parent.mkdir(parents=True, exist_ok=True)

    try:
        fd, tmp_path = tempfile.mkstemp(dir=dest.parent, suffix=".tmp")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                json.dump(data, fh, ensure_ascii=False, indent=indent, allow_nan=False)
                fh.write("\n")
        except Exception:
            os.unlink(tmp_path)
            raise
        os.replace(tmp_path, dest)
    except (OSError, ValueError) as exc:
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
