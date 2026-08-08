"""Atomic JSON read/write utilities.

Write strategy: write to a .tmp sibling, then os.replace() — which is
atomic on POSIX. Readers never see a partial file.

Append-only JSONL logging is also provided for audit trails.
"""
from __future__ import annotations

import json
import math
import os
import tempfile
import time
from contextlib import suppress
from datetime import UTC, datetime
from enum import Enum
from pathlib import Path
from typing import Any

_IS_WINDOWS = os.name == "nt"


def _drop_non_finite(obj: Any) -> Any:
    """비유한 float(NaN/±Infinity) → None 치환(재귀 정규화·O-2 2026-07-19).

    JSON 표준엔 이 리터럴이 없어 ``json.dump`` 기본(``allow_nan=True``)은 무효 JSON(``NaN``)을 쓰고,
    JS ``JSON.parse``(대시보드가 스냅샷을 직독)가 그 파일 전체를 throw 로 거부한다. 쓰기 경계 이
    한 곳에서 정규화하므로 소비처 상류 수정이 불요하며, ``null`` 은 모든 reader 의 기존 fail-soft
    (Optional) 경로다. tuple 은 ``json.dump`` 와 동일하게 list 로 직렬화되므로 산출 바이트 동일.
    컨테이너만 복사하고 리프는 공유 — 비용은 직렬화와 같은 O(n). 걸러지지 않는 경로가 남았다면
    ``allow_nan=False`` 백스톱이 무효 JSON 을 쓰는 대신 fail-loud 로 막는다.
    """
    if isinstance(obj, float):
        return obj if math.isfinite(obj) else None
    if isinstance(obj, dict):
        return {k: _drop_non_finite(v) for k, v in obj.items()}
    if isinstance(obj, (list, tuple)):
        return [_drop_non_finite(v) for v in obj]
    return obj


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

    Raises AtomicWriteError if the write or rename fails.
    """
    dest = Path(path)
    dest.parent.mkdir(parents=True, exist_ok=True)

    tmp_path: str | None = None
    try:
        fd, tmp_path = tempfile.mkstemp(dir=dest.parent, suffix=".tmp")
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as fh:
                # O-2: NaN/Inf → null 정규화 + allow_nan=False 백스톱(무효 JSON 쓰기 원천 차단).
                json.dump(_drop_non_finite(data), fh, ensure_ascii=False, indent=indent,
                          allow_nan=False)
                fh.write("\n")
        except Exception:
            os.unlink(tmp_path)
            raise
        # Windows readers, antivirus and indexers can briefly hold the destination without delete
        # sharing.  A one-shot replace then leaves the Desk on an old snapshot even though the
        # complete temp file is ready.  Retry only this transient permission class, for <0.4s total;
        # other I/O failures remain fail-loud.
        for attempt in range(6):
            try:
                os.replace(tmp_path, dest)
                tmp_path = None
                break
            except PermissionError:
                if not _IS_WINDOWS or attempt == 5:
                    raise
                time.sleep(0.01 * (2 ** attempt))
    except OSError as exc:
        raise AtomicWriteError(f"atomic write failed for {dest}: {exc}") from exc
    finally:
        if tmp_path is not None:
            with suppress(OSError):
                os.unlink(tmp_path)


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
        # O-2: write_json 과 동일 정규화·백스톱(JSONL 도 JS/strict 파서 소비 가능).
        fh.write(json.dumps(_drop_non_finite(record), ensure_ascii=False, allow_nan=False))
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
