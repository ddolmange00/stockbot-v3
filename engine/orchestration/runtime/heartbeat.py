"""Liveness heartbeat for the trader loops (P1-2 operational survivability).

Each long-running loop (order, observe) stamps ``<SHARED_STATE_DIR>/heartbeat_<loop>.json`` on
every tick with ``status='running'``; on a CLEAN exit it stamps ``status='stopped'``. An external
checker (:mod:`engine.orchestration.runtime.heartbeat_check`, launchd-scheduled) reads these and alerts the
operator via Telegram when a loop that is supposedly 'running' has gone STALE (hung, or crashed
without writing a clean 'stopped') — because a dead bot otherwise has no one to announce its death
(a loop cannot alert about its own hang).

Design:
  - The heartbeat lives at the SHARED state root (like ``kill_switch.json``), NOT the mode partition,
    so a single checker covers every loop regardless of mode.
  - Writes are atomic + FAIL-SOFT: a heartbeat write failure is logged and swallowed — a liveness
    side-channel must never crash the trading loop it monitors.
  - A clean ``stopped`` is only written on a NORMAL loop return (``max_ticks`` / ``max_runtime``
    reached). A crash leaves the last ``running`` stamp untouched so it goes stale and the checker
    alerts — writing ``stopped`` in a ``finally`` would mask a genuine crash.
"""
from __future__ import annotations

import os
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path

from engine.shared.utils.atomic_json import AtomicWriteError, read_json_or_none, write_json
from engine.shared.utils.logging import get_logger
from engine.shared.utils.time_utils import utc_now, utc_now_iso

log = get_logger(__name__)

_PREFIX = "heartbeat_"
HEARTBEAT_LOOPS = ("order", "observe")
RUNNING = "running"
STOPPED = "stopped"


def safe_fire(cb: Callable[..., object] | None, *args: object, logger: object = None) -> None:
    """Call a fail-soft side-channel callback (heartbeat / transition notify), swallowing ANY
    ``Exception`` — a side-channel outage must NEVER crash or alter the trading loop (defense-in-depth
    at the call site; the production callables are already internally fail-soft, but the loop must not
    DEPEND on that — Codex MAJOR). ``BaseException`` (KeyboardInterrupt / SystemExit) still propagates
    so a real stop is honoured. ``logger`` (a module logger) attributes the error to the caller.
    """
    if cb is None:
        return
    try:
        cb(*args)
    except Exception as exc:
        (logger or log).error("side_channel_failed", extra={"error": type(exc).__name__})


def heartbeat_path(state_root: str | Path, loop: str) -> Path:
    """Resolve the heartbeat file for *loop* under the shared state root (absolute path).

    ``.resolve()`` mirrors the kill-switch path resolution so the writer (loop) and reader (checker)
    agree on one file regardless of each process's cwd.
    """
    return (Path(state_root) / f"{_PREFIX}{loop}.json").resolve()


def make_heartbeat_writer(
    state_root: str | Path, loop: str, *, env: str | None = None
) -> Callable[[int, str], None]:
    """Build a FAIL-SOFT per-tick heartbeat writer closure for *loop*.

    The closure ``(tick, status) -> None`` stamps the heartbeat atomically with the tick count, pid,
    env label and a fresh UTC timestamp. Any write failure is logged and swallowed — a liveness
    side-channel must never crash the loop it monitors.
    """
    path = heartbeat_path(state_root, loop)
    pid = os.getpid()
    # Parity with _resolve_kill_switch_path: a RELATIVE state root resolves against each process's cwd,
    # so the writer (loop) and reader (heartbeat_check) would split if launched from different cwds and
    # the checker would read a different (absent) file → silently blind. The launchd jobs pin an
    # absolute WorkingDirectory so they agree; warn so a manual run from elsewhere is noticed (Codex MAJOR).
    if not Path(state_root).is_absolute():
        log.warning(
            "heartbeat_relative_state_root",
            extra={"loop": loop, "state_root": str(state_root), "resolved": str(path),
                   "detail": "SHARED_STATE_DIR is relative — resolved against cwd; set an absolute path "
                   "so the loop's heartbeat writer and the checker agree regardless of cwd"},
        )

    def _write(tick: int, status: str) -> None:
        try:
            write_json(
                path,
                {
                    "loop": loop,
                    "status": status,
                    "tick": tick,
                    "pid": pid,
                    "env": env,
                    "at_utc": utc_now_iso(),
                },
            )
        except (OSError, AtomicWriteError) as exc:
            log.error("heartbeat_write_failed", extra={"loop": loop, "error": repr(exc)})

    return _write


def read_heartbeat(state_root: str | Path, loop: str) -> dict | None:
    """Return the parsed heartbeat for *loop*, or ``None`` if missing / unreadable / malformed.

    Robust against every failure an external file can present (absent, partial, permission, garbage)
    so the checker never crashes on a bad heartbeat — an unreadable heartbeat is simply 'unknown',
    not an error.
    """
    try:
        data = read_json_or_none(heartbeat_path(state_root, loop))
    except (OSError, ValueError):  # JSONDecodeError is a ValueError subclass; OSError = permission/IO
        return None
    return data if isinstance(data, dict) else None


def heartbeat_age_seconds(hb: dict, *, now: datetime | None = None) -> float | None:
    """Seconds elapsed since the heartbeat's ``at_utc``; ``None`` if the timestamp is unusable.

    Naive timestamps are interpreted as UTC (mirrors :func:`engine.shared.utils.time_utils.is_expired`) so
    an aware-vs-naive comparison never raises. A negative age (clock skew / future stamp) is returned
    as-is; the caller's threshold check (``age > threshold``) treats it as fresh, the safe direction.
    """
    at = hb.get("at_utc")
    if not isinstance(at, str):
        return None
    try:
        stamped = datetime.fromisoformat(at.replace("Z", "+00:00"))
    except (ValueError, TypeError):
        return None
    if stamped.tzinfo is None:
        stamped = stamped.replace(tzinfo=UTC)
    ref = now if now is not None else utc_now()
    if ref.tzinfo is None:
        ref = ref.replace(tzinfo=UTC)
    return (ref - stamped).total_seconds()
