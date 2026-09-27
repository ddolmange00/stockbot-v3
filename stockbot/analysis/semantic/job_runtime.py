"""Shared one-shot job plumbing for the semantic data jobs (``scripts/ops/data_jobs/semantic_*.py``).

* one run at a time per job (an exclusive lock file under ``<state>/locks``; a lock older than
  :data:`LOCK_STALE_S` is a dead run's and is removed — only this job's own lock file);
* a log line per event under ``<state>/logs/<job>/<job>-<UTC date>.log`` (UTC stamps, also on
  stdout);
* credentials only by *name* from an explicitly given env file (never ``load_dotenv``'s implicit
  search, never printed);
* exit codes shared by the three jobs: ``0`` done · ``1`` usage/lock/config · ``2`` no input
  (every input feed missing or unreadable — nothing to explain) · ``4`` partial (the output was
  written, but the LLM was unavailable or some documents could not be fetched this run).
"""
from __future__ import annotations

import contextlib
import json
import os
from collections.abc import Callable, Iterator, Sequence
from datetime import UTC, datetime
from pathlib import Path

EXIT_OK = 0
EXIT_USAGE = 1
EXIT_NO_INPUT = 2
EXIT_PARTIAL = 4
LOCK_STALE_S = 2 * 3600


class JobLog:
    """Append-only UTC-stamped log (and the same line on stdout)."""

    def __init__(self, state_dir: Path, job: str, now: Callable[[], datetime]) -> None:
        self._now = now
        stamp = now().astimezone(UTC).strftime("%Y-%m-%d")
        self.path = state_dir / "logs" / job / f"{job}-{stamp}.log"
        self.path.parent.mkdir(parents=True, exist_ok=True)

    def __call__(self, message: str) -> None:
        stamp = self._now().astimezone(UTC).strftime("%Y-%m-%dT%H:%M:%SZ")
        lines = [f"{stamp} {part}" for part in message.rstrip("\n").splitlines() or [""]]
        with open(self.path, "a", encoding="utf-8") as handle:
            handle.write("\n".join(lines) + "\n")
        print("\n".join(lines))


@contextlib.contextmanager
def run_lock(path: Path, now_s: Callable[[], float]) -> Iterator[None]:
    path.parent.mkdir(parents=True, exist_ok=True)
    for _ in range(2):
        try:
            fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
        except FileExistsError:
            try:
                age = now_s() - path.stat().st_mtime
            except OSError:
                continue
            if age < LOCK_STALE_S:
                raise RuntimeError(f"다른 실행이 잠금을 쥐고 있다({path.name}, {int(age)}초 전)") from None
            with contextlib.suppress(OSError):
                path.unlink()
            continue
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            handle.write(json.dumps({"pid": os.getpid(), "at": now_s()}))
        try:
            yield
        finally:
            with contextlib.suppress(OSError):
                path.unlink()
        return
    raise RuntimeError(f"잠금을 잡지 못했다({path.name})")


def read_env_names(path: Path, names: Sequence[str]) -> dict[str, str]:
    """``KEY=VALUE`` lines of ``path`` whose key is in ``names`` (values returned, never logged)."""
    wanted = set(names)
    found: dict[str, str] = {}
    for line in path.read_text(encoding="utf-8-sig").splitlines():
        text = line.strip()
        if not text or text.startswith("#") or "=" not in text:
            continue
        if text.startswith("export "):
            text = text[len("export "):].lstrip()
        key, _, value = text.partition("=")
        key = key.strip()
        if key not in wanted:
            continue
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
            value = value[1:-1]
        found[key] = value
    return found


__all__ = [
    "EXIT_NO_INPUT",
    "EXIT_OK",
    "EXIT_PARTIAL",
    "EXIT_USAGE",
    "LOCK_STALE_S",
    "JobLog",
    "read_env_names",
    "run_lock",
]
