"""Liveness heartbeat for the trader loops (P1-2 operational survivability).

Each long-running loop (order, observe) stamps ``<DATA_STATE_DIR>/heartbeat_<loop>.json`` on
every tick with ``status='running'``; on a CLEAN exit it stamps ``status='stopped'``. An external
checker (:mod:`trade.infra.runtime.heartbeat_check`, launchd-scheduled) reads these and alerts the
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
import time
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path

from stockbot.shared.utils.atomic_json import AtomicWriteError, read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now, utc_now_iso

log = get_logger(__name__)

_PREFIX = "heartbeat_"
HEARTBEAT_LOOPS = ("order", "observe")
RUNNING = "running"
STOPPED = "stopped"


def make_progress_pulse(
    heartbeat: Callable[[int, str], None] | None,
    *,
    min_interval_sec: float = 30.0,
    mono_fn: Callable[[], float] = time.monotonic,
) -> Callable[[int], None]:
    """F-6(PLAN §6-1): 틱 **진행 중**에도 심장이 뛰게 하는 스로틀 pulse.

    heartbeat 는 원래 틱 완료 후에만 스탬프됐다 — 실측 틱이 수십 초~수 분(순차 KIS 폴이 N·C 에
    선형)이라 정상 틱이 checker 임계(180s)를 넘겨 "봇 응답 없음" **오탐**을 냈고, 진짜 hang 이
    그 오탐에 묻혔다. 임계 상향은 진짜 hang 감지를 늦추는 미탐 트레이드라 기각; 별도 데몬 스레드
    심장은 메인 루프가 hang 이어도 뛰므로(hang 감지 목적 자체 훼손) 기각. 정답 = **루프 진행
    자체가 심장** — 틱 내부의 폴/manage 루프가 pulse(n) 을 호출하면, 마지막 스탬프 후
    ``min_interval_sec`` 지났을 때만 실제 heartbeat 를 발화한다(파일 write 비용 bound).
    hang granularity ≈ 1 KIS 콜 최악(~48.5s) + 30s < 180s → 임계 유지·오탐 0.

    ``heartbeat`` None(미배선 경로) → no-op. 발화는 heartbeat 콜백 자체가 fail-soft(safe_fire
    로 감싸 호출하는 것은 caller 몫이 아니라 여기서 직접 — 진행 심장이 루프를 죽이면 본말전도).
    """
    last = {"t": float("-inf")}

    def pulse(n: int) -> None:
        if heartbeat is None:
            return
        now = mono_fn()
        if now - last["t"] < min_interval_sec:
            return
        last["t"] = now
        safe_fire(heartbeat, n, RUNNING, logger=log)

    return pulse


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
    state_root: str | Path,
    loop: str,
    *,
    env: str | None = None,
    availability_root: str | Path | None = None,
) -> Callable[[int, str], None]:
    """Build a FAIL-SOFT per-tick heartbeat writer closure for *loop*.

    The closure ``(tick, status) -> None`` stamps the heartbeat atomically with the tick count, pid,
    env label and a fresh UTC timestamp. Any write failure is logged and swallowed — a liveness
    side-channel must never crash the loop it monitors.
    """
    path = heartbeat_path(state_root, loop)
    quality_root = Path(availability_root or state_root).resolve()
    pid = os.getpid()
    availability_seq = 0
    # Parity with _resolve_kill_switch_path: a RELATIVE state root resolves against each process's cwd,
    # so the writer (loop) and reader (heartbeat_check) would split if launched from different cwds and
    # the checker would read a different (absent) file → silently blind. The launchd jobs pin an
    # absolute WorkingDirectory so they agree; warn so a manual run from elsewhere is noticed (Codex MAJOR).
    if not Path(state_root).is_absolute():
        log.warning(
            "heartbeat_relative_state_root",
            extra={"loop": loop, "state_root": str(state_root), "resolved": str(path),
                   "detail": "DATA_STATE_DIR is relative — resolved against cwd; set an absolute path "
                   "so the loop's heartbeat writer and the checker agree regardless of cwd"},
        )

    def _write(tick: int, status: str) -> None:
        nonlocal availability_seq
        stamped = utc_now_iso()
        try:
            write_json(
                path,
                {
                    "loop": loop,
                    "status": status,
                    "tick": tick,
                    "pid": pid,
                    "env": env,
                    "at_utc": stamped,
                },
            )
        except (OSError, AtomicWriteError) as exc:
            log.error("heartbeat_write_failed", extra={"loop": loop, "error": repr(exc)})
            return
        try:
            from stockbot.app.runtime.availability import (
                UNKNOWN,
                AvailabilityCheckpoint,
                append_availability_checkpoint,
                derive_availability_state,
                read_availability_inputs,
            )
            from stockbot.app.runtime.runtime_manifest import (
                DESIRED_RUNNING,
                read_runtime_manifest,
            )

            manifest = read_runtime_manifest(state_root)
            current = (
                manifest is not None
                and manifest.pid == pid
                and manifest.desired_state == DESIRED_RUNNING
                and loop in manifest.expected_loops
                and status == RUNNING
            )
            inputs = read_availability_inputs(
                quality_root,
                loop,
                boot_id=(manifest.boot_id if current and manifest is not None else ""),
            )
            checkpoint_now = datetime.fromisoformat(stamped.replace("Z", "+00:00"))
            overall, stale_state, reconcile_state, order_rtt_state = (
                derive_availability_state(inputs, now=checkpoint_now)
                if current
                else (UNKNOWN, UNKNOWN, UNKNOWN, UNKNOWN)
            )
            availability_seq += 1
            append_availability_checkpoint(
                quality_root,
                AvailabilityCheckpoint(
                    at_utc=stamped,
                    boot_id=(manifest.boot_id if manifest is not None else "unknown"),
                    seq=availability_seq,
                    state=overall,
                    loop=loop,
                    pid=pid,
                    monotonic_ns=time.monotonic_ns(),
                    inputs=inputs.to_dict() if inputs is not None else {},
                    stale_state=stale_state,
                    reconcile_state=reconcile_state,
                    order_rtt_state=order_rtt_state,
                ),
            )
        except Exception as exc:
            log.error("availability_checkpoint_failed", extra={"loop": loop, "error": repr(exc)})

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

    Naive timestamps are interpreted as UTC (mirrors :func:`trade.shared.utils.time_utils.is_expired`) so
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
