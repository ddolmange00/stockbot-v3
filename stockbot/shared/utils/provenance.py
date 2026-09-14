"""Provenance primitives for traceability.

Every cross-process artifact (candidate file, etc.) should carry a run_id so
that a file can be traced back to the exact run that produced it. Threading the
same run_id through producer logs, the file itself, and consumer logs makes
"why is this file wrong?" answerable with a single grep.

V2 lesson: file alerts had no provenance, so a bad file could not be traced to
its origin — the only recovery was to delete and rewrite everything. V3 avoids
this by stamping origin metadata on every artifact.

These are low-level primitives only (no contract types) to keep dependencies
one-directional: utils → (nothing in contracts).
"""
from __future__ import annotations

import socket
import subprocess
import uuid

from stockbot.shared.utils.process_probe import run_without_console


class _Unset:
    """Sentinel — git sha not yet looked up (distinct from 'looked up, None')."""


_git_sha_cache: str | _Unset | None = _Unset()


def new_run_id() -> str:
    """Return a short unique id for one producer run."""
    return uuid.uuid4().hex[:12]


def current_git_sha() -> str | None:
    """Return the short git SHA of HEAD, or None if unavailable.

    Cached after the first call (the code version does not change mid-process).
    """
    global _git_sha_cache
    if not isinstance(_git_sha_cache, _Unset):
        return _git_sha_cache

    try:
        result = run_without_console(
            ["git", "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            timeout=2.0,
        )
        sha = result.stdout.strip() if result.returncode == 0 else None
    except (OSError, subprocess.SubprocessError):
        sha = None

    _git_sha_cache = sha or None
    return _git_sha_cache


def hostname() -> str:
    """Return the local hostname (best-effort, for multi-host trace)."""
    try:
        return socket.gethostname()
    except OSError:
        return "unknown"
