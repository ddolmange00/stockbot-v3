"""Atomic JSON read/write utilities.

Write strategy: write to a .tmp sibling, then os.replace() — which is
atomic on POSIX. Readers never see a partial file.

Append-only JSONL logging is also provided for audit trails.

Every read/write here also passes through ONE bounded Windows-contention retry
(:func:`retry_transient_access`): on Windows a file another process is holding is refused with
EACCES / ERROR_SHARING_VIOLATION, which is a TRANSIENT access denial, not a damaged file. Keeping
that retry (and its distinct :class:`TransientAccessError` reason) at this single choke point is
what stops "the file is busy" from being reported as "the file is corrupt" upstream (S10-c).
"""
from __future__ import annotations

import json
import math
import os
import tempfile
import time
from collections.abc import Callable
from contextlib import suppress
from datetime import UTC, datetime
from enum import Enum
from pathlib import Path
from typing import Any, TypeVar

from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_IS_WINDOWS = os.name == "nt"
_T = TypeVar("_T")


def _env_number(name: str, default: float) -> float:
    """Env override with a fail-soft default — a malformed value must never break a state read."""
    raw = os.environ.get(name)
    if raw is None or not raw.strip():
        return default
    try:
        return float(raw)
    except ValueError:
        return default


# S10-c: Windows refuses ``open()``/``os.replace()`` on a path ANOTHER process is holding —
# ERROR_ACCESS_DENIED (5) while the destination is delete-pending mid-``os.replace``, or
# ERROR_SHARING_VIOLATION (32) while a reader/antivirus/indexer holds it without full sharing.
# CPython maps both to EACCES → ``PermissionError``.  That is CONTENTION, not damage: the bytes on
# disk are intact and the next attempt normally succeeds.  Retrying at this single choke point (the
# only read/write path every JSON state file goes through) keeps the DAMAGED vocabulary
# (corrupt / ``JsonStateRead.UNREADABLE``) reserved for genuinely unparseable content — the 9/4
# runner log shows the two classes fused: a transient EACCES on ``data/state/scenario_queue.json``
# surfaced as ``scenario_queue file corrupt`` and crashed the supervised observe loop.
# Budget (UNMEASURED_PRIOR — no contention-duration sample exists; carried over from the write-path
# fix that this generalises): 6 attempts, 0.01·2^n backoff → <0.32s worst case, env-tunable.
_ACCESS_RETRY_ATTEMPTS = max(1, int(_env_number("ATOMIC_JSON_ACCESS_RETRY_ATTEMPTS", 6)))
_ACCESS_RETRY_BASE_SEC = max(0.0, _env_number("ATOMIC_JSON_ACCESS_RETRY_BASE_SEC", 0.01))
# ERROR_ACCESS_DENIED / ERROR_SHARING_VIOLATION / ERROR_LOCK_VIOLATION.
_TRANSIENT_WINERRORS = frozenset({5, 32, 33})


class TransientAccessError(PermissionError):
    """Windows sharing/permission denial that OUTLIVED the bounded retry — contention, not damage.

    Subclasses ``PermissionError`` (⊂ ``OSError``) so every existing ``except OSError`` caller keeps
    working unchanged; a caller that must separate "file is busy" from "file is damaged" catches
    this type FIRST (see :class:`trade.entry.scenario_queue.ScenarioStoreUnavailableError`).
    """


def _is_transient_access(exc: OSError) -> bool:
    """Windows-only: is *exc* the sharing/permission-denied contention class (never on POSIX)?

    On POSIX an EACCES on a state file is a real permission problem (no sharing-violation concept),
    so behaviour there stays byte-identical to before this retry existed.  ``FileNotFoundError`` and
    every other OSError subclass are deliberately NOT transient — they must stay fail-loud/MISSING.
    """
    if not _IS_WINDOWS:
        return False
    if isinstance(exc, PermissionError):
        return True
    return getattr(exc, "winerror", None) in _TRANSIENT_WINERRORS


def retry_transient_access(op: Callable[[], _T], *, what: str, path: Any) -> _T:
    """Run *op*, retrying the Windows contention class with bounded exponential backoff.

    Raises :class:`TransientAccessError` once the budget is exhausted (a DISTINCT reason —
    ``TRANSIENT_ACCESS_DENIED`` — so the caller never has to call a busy file corrupt); any other
    ``OSError`` propagates unchanged and immediately.
    """
    attempts = _ACCESS_RETRY_ATTEMPTS
    for attempt in range(attempts):
        try:
            return op()
        except OSError as exc:
            if not _is_transient_access(exc):
                raise
            if attempt == attempts - 1:
                raise TransientAccessError(
                    exc.errno,
                    f"TRANSIENT_ACCESS_DENIED: {what} {path} still denied after {attempts} "
                    f"attempts ({exc})",
                ) from exc
            time.sleep(_ACCESS_RETRY_BASE_SEC * (2 ** attempt))
    raise AssertionError("unreachable")  # pragma: no cover - loop always returns or raises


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

    # S10-c: a Windows contention denial that outlives the bounded retry ALSO maps to UNREADABLE,
    # on purpose. It is reported with its own reason (a ``json_state_read_transient_denied`` WARNING
    # naming TRANSIENT_ACCESS_DENIED) rather than a third member, because ~45 branch sites read this
    # enum as an exactly-two-member vocabulary and would mis-handle a new one — e.g.
    # ``stockbot/analysis/analyze_symbol_jobs.py:337-343`` falls through to ``from_dict(raw)`` for
    # anything that is neither MISSING nor UNREADABLE, and the fail-safe gates
    # (``stockbot/risk/kill_switch.py:70-79``, ``stockbot/risk/trading_arm.py:62-69``) branch the same way.
    # Collapsing to UNREADABLE is also the CONSERVATIVE direction for those gates (kill switch →
    # ACTIVE, arm → disarmed), so an exhausted retry can never fail open. Callers that need the
    # distinction as CONTROL FLOW use the raising readers, which raise
    # :class:`TransientAccessError`.


def read_json_state(path: str | Path) -> Any | JsonStateRead:
    """Fail-safe read of a small JSON state file. NEVER raises.

    Returns the parsed JSON value (ANY type — the caller validates the shape and maps the result to
    its own safe direction), or ``JsonStateRead.MISSING`` (file absent) / ``JsonStateRead.UNREADABLE``
    (present but a read/parse failure in :data:`JSON_STATE_READ_ERRORS`). ``exists()`` + ``read`` +
    ``json.loads`` are wrapped in ONE guard so an ``exists()`` OSError (e.g. PermissionError) also
    fails safe rather than propagating. UTF-8 is explicit (matches :func:`write_json`'s encoding).
    ``Path(path)`` is inside the guard too, so even a non-pathlike caller input fails safe to
    UNREADABLE (TypeError) rather than crashing the order-loop tick — honouring the never-raise
    contract (Codex /codex-safety 2026-06-13).

    S10-c: ``exists()`` and the read are each wrapped in the shared Windows contention retry, so a
    transient sharing violation no longer degrades a healthy file to UNREADABLE on the first try.
    An EXHAUSTED retry still returns UNREADABLE (the conservative direction for the fail-safe gates)
    but is logged with its own ``TRANSIENT_ACCESS_DENIED`` reason so it is never read as damage."""
    try:
        dest = Path(path)
        if not retry_transient_access(dest.exists, what="stat", path=dest):
            return JsonStateRead.MISSING
        return json.loads(
            retry_transient_access(
                lambda: dest.read_text(encoding="utf-8"), what="read", path=dest
            )
        )
    except TransientAccessError as exc:
        log.warning(
            "json_state_read_transient_denied",
            extra={"path": str(path), "reason": "TRANSIENT_ACCESS_DENIED",
                   "result": "unreadable", "error": str(exc)[:200]},
        )
        return JsonStateRead.UNREADABLE
    except JSON_STATE_READ_ERRORS:
        return JsonStateRead.UNREADABLE


def json_document_text(data: Any, *, indent: int = 2) -> str:
    """The text :func:`write_json` writes for *data* — NaN/Inf → null, UTF-8 kept, trailing
    newline — with LF line ends (``write_json`` writes in text mode, so its file carries the
    platform's). For stores that keep the document text somewhere other than a file."""
    return json.dumps(_drop_non_finite(data), ensure_ascii=False, indent=indent, allow_nan=False) + "\n"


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
                # Durability (2026-09-06 실사고): rename 은 원자적이지만 데이터 블록이 디스크에 닿기
                # 전에 전원이 끊기면 NTFS 는 크기·이름만 남기고 내용을 0x00 으로 채운다 — 22MB 스냅샷
                # 2개·US shadow book 3개·heartbeat 가 그렇게 전량 NUL 이 됐다. temp 파일을 fsync 한
                # 뒤에 replace 해야 "옛 파일 또는 완전한 새 파일" 계약이 정전에도 성립한다.
                fh.flush()
                os.fsync(fh.fileno())
        except Exception:
            os.unlink(tmp_path)
            raise
        # Windows readers, antivirus and indexers can briefly hold the destination without delete
        # sharing.  A one-shot replace then leaves the Desk on an old snapshot even though the
        # complete temp file is ready.  Retry only the transient contention class (S10-c: the same
        # bounded budget now used by the readers); other I/O failures remain fail-loud, and an
        # exhausted budget still fails loud as AtomicWriteError whose message and ``__cause__``
        # carry the TRANSIENT_ACCESS_DENIED reason.
        source = tmp_path
        retry_transient_access(
            lambda: os.replace(source, dest), what="replace onto", path=dest
        )
        tmp_path = None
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
    Raises :class:`TransientAccessError` if a Windows sharing/permission denial outlives the bounded
    retry (S10-c) — a DISTINCT reason from unparseable content, so no caller has to call a merely
    busy file corrupt.
    """
    dest = Path(path)

    def _load() -> dict[str, Any]:
        with dest.open("r", encoding="utf-8") as fh:
            return json.load(fh)

    # Only the OSError class is retried: a JSONDecodeError (ValueError) is real damage and is
    # re-raised on the first attempt, unchanged.
    return retry_transient_access(_load, what="read", path=dest)


def read_json_or_none(path: str | Path) -> dict[str, Any] | None:
    """Return parsed JSON dict, or None if the file does not exist.

    Only ABSENCE is folded into ``None``. A damaged file (JSONDecodeError) and an exhausted
    contention retry (:class:`TransientAccessError`) both still raise — collapsing either into
    "no data" would report a busy or broken state file as an empty one.
    """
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
    line = json.dumps(_drop_non_finite(record), ensure_ascii=False, allow_nan=False) + "\n"

    # S10-c: only the OPEN is retried (the Windows contention class is raised there, at CreateFile).
    # Retrying the write itself could append the line twice, so the handle is taken first and the
    # single write happens outside the retry.
    # O-2: write_json 과 동일 정규화·백스톱(JSONL 도 JS/strict 파서 소비 가능).
    handle = retry_transient_access(
        lambda: dest.open("a", encoding="utf-8"), what="append to", path=dest
    )
    with handle as fh:
        fh.write(line)


def read_jsonl(path: str | Path) -> list:
    """Read all records from a JSONL file. Returns empty list if missing.

    S10-c: the open is retried for the Windows contention class (a busy ledger must not read as an
    empty one); malformed lines stay fail-loud.
    """
    dest = Path(path)
    if not retry_transient_access(dest.exists, what="stat", path=dest):
        return []
    records = []
    handle = retry_transient_access(
        lambda: dest.open("r", encoding="utf-8"), what="read", path=dest
    )
    with handle as fh:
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
