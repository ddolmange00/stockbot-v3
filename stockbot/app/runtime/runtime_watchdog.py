"""Manifest-aware, durable and bounded hard-death recovery decisions."""
from __future__ import annotations

import argparse
import signal
import subprocess
import sys
import time
from collections.abc import Callable
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path

from stockbot.app.runtime.control_requests import (
    consume_runtime_control_requests,
    validate_arm_against_evaluations,
)
from stockbot.app.runtime.heartbeat import read_heartbeat
from stockbot.app.runtime.runtime_manifest import (
    DESIRED_MANAGE_ONLY,
    DESIRED_RUNNING,
    RuntimeManifest,
    read_runtime_manifest,
)
from stockbot.shared.paths import resolve_state_dir
from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none, write_json
from stockbot.shared.utils.env_loader import load_env
from stockbot.shared.utils.file_lock import try_lock_exclusive
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.process_probe import (
    process_alive,
    process_cmdline,
    repo_python,
    terminate_pid,
)
from stockbot.shared.utils.time_utils import utc_now
from stockbot.surface.delivery_receipt import record_delivery_receipt

log = get_logger(__name__)

_STATE_SCHEMA = "runtime_watchdog.v1"
_ALERT_STATE_SCHEMA = "runtime_watchdog_alert.v1"


@dataclass(frozen=True)
class WatchdogResult:
    status: str
    detail: str
    attempts_in_window: int = 0


def watchdog_state_path(state_root: str | Path) -> Path:
    return Path(state_root).resolve() / "runtime_watchdog.json"


def watchdog_alert_state_path(state_root: str | Path) -> Path:
    return Path(state_root).resolve() / "runtime_watchdog_alert.json"


def runtime_control_health_path(state_root: str | Path) -> Path:
    return Path(state_root).resolve() / "runtime_control_health.json"


def _consume_runtime_controls_safely(
    state_root: str | Path,
    **kwargs: object,
) -> tuple[int, str | None]:
    """Keep supervision alive while a damaged control ledger remains fail-closed."""
    try:
        handled = consume_runtime_control_requests(state_root, **kwargs)
    except (*JSON_STATE_READ_ERRORS, KeyError) as exc:
        detail = f"runtime control ledger unreadable: {type(exc).__name__}"
        write_json(runtime_control_health_path(state_root), {
            "schema": "runtime_control_health.v1",
            "status": "ERROR",
            "detail": detail,
            "at_utc": utc_now().isoformat(),
        })
        log.error("runtime_control_consume_failed", extra={"error": type(exc).__name__})
        return 0, detail
    write_json(runtime_control_health_path(state_root), {
        "schema": "runtime_control_health.v1",
        "status": "HEALTHY",
        "handled": handled,
        "at_utc": utc_now().isoformat(),
    })
    return handled, None


def _alert_already_sent(state_root: str | Path, incident: str) -> bool:
    try:
        raw = read_json_or_none(watchdog_alert_state_path(state_root))
    except (*JSON_STATE_READ_ERRORS, TypeError, ValueError):
        return False
    return bool(
        isinstance(raw, dict)
        and raw.get("schema") == _ALERT_STATE_SCHEMA
        and raw.get("last_sent_incident") == incident
    )


def _mark_alert_sent(state_root: str | Path, incident: str | None) -> None:
    write_json(
        watchdog_alert_state_path(state_root),
        {"schema": _ALERT_STATE_SCHEMA, "last_sent_incident": incident},
    )


def _parse_time(value: object) -> datetime | None:
    if not isinstance(value, str):
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except (TypeError, ValueError):
        return None
    return parsed.replace(tzinfo=UTC) if parsed.tzinfo is None else parsed.astimezone(UTC)


def _read_attempts(state_root: str | Path) -> list[datetime]:
    try:
        raw = read_json_or_none(watchdog_state_path(state_root))
    except JSON_STATE_READ_ERRORS:
        return []
    if not isinstance(raw, dict) or raw.get("schema") != _STATE_SCHEMA:
        return []
    attempts = []
    for value in raw.get("attempts", []):
        parsed = _parse_time(value)
        if parsed is not None:
            attempts.append(parsed)
    return attempts


def _write_state(
    state_root: str | Path,
    attempts: list[datetime],
    *,
    halted: bool,
    last_result: str,
    updated_at: datetime,
) -> None:
    write_json(
        watchdog_state_path(state_root),
        {
            "schema": _STATE_SCHEMA,
            "attempts": [value.isoformat() for value in attempts],
            "halted": halted,
            "last_result": last_result,
            "updated_at_utc": updated_at.astimezone(UTC).isoformat(),
        },
    )


def _heartbeat_status(
    manifest: RuntimeManifest,
    heartbeat_reader: Callable[[str], dict | None],
    *,
    now: datetime,
    stale_after_sec: float,
) -> WatchdogResult:
    halted = sorted(name for name, status in manifest.components.items() if status == "halted")
    if halted:
        return WatchdogResult("component_halted", f"critical components halted: {','.join(halted)}")
    loop = manifest.expected_loops[0]
    heartbeat = heartbeat_reader(loop)
    if heartbeat is None:
        return WatchdogResult("heartbeat_absent", f"current {loop} heartbeat absent")
    stamped = _parse_time(heartbeat.get("at_utc"))
    started = _parse_time(manifest.started_at_utc)
    if (
        heartbeat.get("pid") != manifest.pid
        or stamped is None
        or started is None
        or stamped < started
    ):
        return WatchdogResult("heartbeat_mismatch", "heartbeat does not belong to active runtime")
    age = (now.astimezone(UTC) - stamped).total_seconds()
    if heartbeat.get("status") != "running":
        return WatchdogResult("heartbeat_mismatch", f"unexpected heartbeat status={heartbeat.get('status')!r}")
    if age > stale_after_sec:
        return WatchdogResult("stale_alive", f"process alive but heartbeat stale for {age:.0f}s")
    return WatchdogResult("healthy", f"current runtime heartbeat fresh ({age:.0f}s)")


def run_watchdog_once(
    state_root: str | Path,
    *,
    now: datetime,
    identity_alive: Callable[[RuntimeManifest], bool],
    heartbeat_reader: Callable[[str], dict | None],
    restart: Callable[[], bool],
    stale_after_sec: float = 180.0,
    max_restarts: int = 5,
    restart_window_sec: float = 300.0,
) -> WatchdogResult:
    """Evaluate the active runtime and restart only a proven-dead expected process."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    manifest = read_runtime_manifest(state_root)
    if manifest is None:
        return WatchdogResult("manifest_unknown", "active runtime manifest missing or corrupt")
    cutoff = now.astimezone(UTC).timestamp() - restart_window_sec
    attempts = [value for value in _read_attempts(state_root) if value.timestamp() >= cutoff]
    if manifest.desired_state not in (DESIRED_RUNNING, DESIRED_MANAGE_ONLY):
        result = WatchdogResult("stopped", "operator requested stopped state")
        _write_state(
            state_root, attempts, halted=False, last_result=result.status, updated_at=now,
        )
        return result
    if identity_alive(manifest):
        result = _heartbeat_status(
            manifest,
            heartbeat_reader,
            now=now,
            stale_after_sec=stale_after_sec,
        )
        _write_state(
            state_root, attempts, halted=False, last_result=result.status, updated_at=now,
        )
        return result

    if len(attempts) >= max_restarts:
        _write_state(
            state_root, attempts, halted=True, last_result="breaker_open", updated_at=now,
        )
        return WatchdogResult(
            "halted",
            f"restart breaker open ({len(attempts)}/{max_restarts} in window)",
            len(attempts),
        )
    # 시도 사실을 재기동보다 먼저 atomic 기록한다. watchdog 자체가 죽어도 breaker 회계가 뒤로 가지 않는다.
    attempts.append(now.astimezone(UTC))
    _write_state(
        state_root, attempts, halted=False, last_result="attempt_recorded", updated_at=now,
    )
    succeeded = bool(restart())
    status = "restarted" if succeeded else "restart_failed"
    _write_state(state_root, attempts, halted=False, last_result=status, updated_at=now)
    return WatchdogResult(status, "dead runtime restart attempted", len(attempts))


def _process_identity_alive(manifest: RuntimeManifest) -> bool:
    from stockbot.app.runtime.runtime_manifest import process_started_at_utc

    if not process_alive(manifest.pid):
        return False
    command = process_cmdline(manifest.pid) or ""
    if "stockbot.app.runner" not in command:
        return False
    observed_start = process_started_at_utc(manifest.pid)
    try:
        expected = datetime.fromisoformat(
            manifest.process_started_at_utc.replace("Z", "+00:00")
        ).astimezone(UTC)
        observed = datetime.fromisoformat(
            (observed_start or "").replace("Z", "+00:00")
        ).astimezone(UTC)
    except ValueError:
        return False
    return abs((observed - expected).total_seconds()) <= 1.0


def _restart_runtime_and_verify(
    root: str | Path,
    state_root: str | Path,
    *,
    command_runner: Callable[..., subprocess.CompletedProcess] = subprocess.run,
    manifest_reader: Callable[[str | Path], RuntimeManifest | None] = read_runtime_manifest,
    identity_alive: Callable[[RuntimeManifest], bool] = _process_identity_alive,
    sleep_fn: Callable[[float], None] = time.sleep,
    verify_attempts: int = 120,
    verify_interval_sec: float = 0.25,
) -> bool:
    """Start the runner and prove that a new OS process survives before reporting success."""
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    root_path = Path(root).resolve()
    previous = manifest_reader(state_root)
    previous_boot_id = previous.boot_id if previous is not None else None
    completed = command_runner(
        [repo_python(root_path), str(root_path / "scripts/restart_bot.py"), "start"],
        cwd=root_path,
        check=False,
        timeout=30.0,
    )
    if completed.returncode != 0:
        return False
    for _ in range(max(1, verify_attempts)):
        current = manifest_reader(state_root)
        if (
            current is not None
            and current.boot_id != previous_boot_id
            and identity_alive(current)
        ):
            return True
        sleep_fn(max(0.0, verify_interval_sec))
    return False


def _graceful_terminate(pid: int, _signal_number: int) -> None:
    terminate_pid(pid, force=False)


def _stop_runtime_and_verify(
    manifest: RuntimeManifest,
    *,
    identity_alive: Callable[[RuntimeManifest], bool] = _process_identity_alive,
    signal_sender: Callable[[int, int], None] = _graceful_terminate,
    sleep_fn: Callable[[float], None] = time.sleep,
    verify_attempts: int = 40,
    verify_interval_sec: float = 0.25,
) -> tuple[bool, str]:
    """Gracefully stop only the exact manifest process; never escalate to SIGKILL."""
    if not identity_alive(manifest):
        return True, "runtime identity already absent"
    try:
        signal_sender(manifest.pid, signal.SIGINT)
    except OSError as exc:
        return False, f"SIGINT failed: {type(exc).__name__}"
    for _ in range(max(1, verify_attempts)):
        if not identity_alive(manifest):
            return True, "runtime identity stopped after SIGINT"
        sleep_fn(max(0.0, verify_interval_sec))
    return False, "runtime identity still alive after graceful SIGINT window"


def _durable_exposure_counts(
    state_root: str | Path,
    manifest: RuntimeManifest | None,
    *,
    log_root: str | Path | None = None,
) -> tuple[int | None, int | None]:
    """Return only exposure counts proven by the active mode's durable state."""
    if manifest is None:
        return None, None
    root = Path(state_root).resolve()
    if manifest.mode == "shadow":
        if log_root is None:
            book_path = root / "shadow_book.json"
        else:
            from stockbot.app.runtime.run_mode import RunMode, resolve_partition

            book_path = resolve_partition(
                RunMode.COUNTERFACTUAL, state_root=root, log_root=log_root,
            ).log_dir / "shadow_book.json"
        try:
            raw = read_json_or_none(book_path)
        except JSON_STATE_READ_ERRORS:
            return None, None
        if not isinstance(raw, dict):
            return None, None
        positions = raw.get("positions")
        pending_limits = raw.get("pending_limits")
        plans = raw.get("plans")
        if not all(isinstance(value, dict) for value in (positions, pending_limits, plans)):
            return None, None
        return len(positions), len(pending_limits) + len(plans)
    # live runtime_state does not prove broker-side working SELL orders. Refuse STOP rather than
    # treating a local empty map as flat; a broker-backed exposure probe remains required.
    return None, None


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="bounded STOCKBOT runtime hard-death watchdog")
    parser.add_argument("--env-file", required=True)
    parser.add_argument("--threshold-sec", type=float, default=180.0)
    parser.add_argument("--max-restarts", type=int, default=5)
    parser.add_argument("--restart-window-sec", type=float, default=300.0)
    parser.add_argument("--log-json", action="store_true")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    from stockbot.shared.legacy_retirement import require_legacy_authority
    require_legacy_authority()
    args = _parse_args(argv)
    settings = load_env(args.env_file)
    configure_logging(
        level=settings.get("LOG_LEVEL", "INFO") or "INFO",
        json_output=args.log_json or settings.get_bool("LOG_JSON", True),
    )
    state_root = resolve_state_dir(settings)
    from stockbot.surface.telegram.notifier import TelegramNotifier

    notifier = TelegramNotifier.from_settings(settings, timeout=8.0)
    lock_path = Path(state_root).resolve() / "runtime_watchdog.lock"
    lock_path.parent.mkdir(parents=True, exist_ok=True)
    root = Path(__file__).resolve().parents[3]
    with lock_path.open("a+", encoding="utf-8") as lock:
        if not try_lock_exclusive(lock, nonblocking=True):
            log.info("runtime_watchdog_already_running")
            return

        def _restart() -> bool:
            return _restart_runtime_and_verify(root, state_root)

        active_before_control = read_runtime_manifest(state_root)
        from stockbot.shared.paths import DATA_LEDGER_DIR

        open_positions, working_orders = _durable_exposure_counts(
            state_root,
            active_before_control,
            log_root=settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR,
        )
        _consume_runtime_controls_safely(
            state_root,
            now_utc=utc_now().isoformat(),
            open_position_count=open_positions,
            working_order_count=working_orders,
            validate_arm=lambda request: validate_arm_against_evaluations(
                state_root, request, now_utc=utc_now().isoformat(),
            ),
            cohort_gate_wired=True,
            start_runtime=lambda: (
                (ok := _restart()),
                "new runtime observed" if ok else "new runtime not observed",
            ),
            stop_runtime=lambda manifest: _stop_runtime_and_verify(manifest),
        )

        result = run_watchdog_once(
            state_root,
            now=utc_now(),
            identity_alive=_process_identity_alive,
            heartbeat_reader=lambda loop: read_heartbeat(state_root, loop),
            restart=_restart,
            stale_after_sec=args.threshold_sec,
            max_restarts=args.max_restarts,
            restart_window_sec=args.restart_window_sec,
        )
    log.info(
        "runtime_watchdog",
        extra={
            "status": result.status,
            "detail": result.detail,
            "attempts_in_window": result.attempts_in_window,
        },
    )
    manifest = read_runtime_manifest(state_root)
    incident = f"{manifest.boot_id if manifest is not None else 'unknown'}:{result.status}"
    receipt_path = Path(state_root).resolve() / "watchdog_delivery_receipts.jsonl"
    if result.status in {"healthy", "stopped"}:
        _mark_alert_sent(state_root, None)
    elif not _alert_already_sent(state_root, incident):
        message_id = f"runtime-watchdog:{incident}"
        record_delivery_receipt(
            receipt_path, message_id=message_id, status="ENQUEUED", attempt=0
        )
        try:
            sent = notifier.send(
                f"⚠️ STOCKBOT runtime watchdog: {result.status} — {result.detail} "
                f"(restart attempts={result.attempts_in_window})"
            )
        except Exception as exc:
            log.error("runtime_watchdog_notify_failed", extra={"error": type(exc).__name__})
            sent = False
        record_delivery_receipt(
            receipt_path,
            message_id=message_id,
            status="SENT" if sent else "FAILED",
            attempt=1,
        )
        if sent:
            _mark_alert_sent(state_root, incident)
    sys.exit(
        1
        if result.status in {"halted", "restart_failed", "stale_alive", "component_halted"}
        else 0
    )


if __name__ == "__main__":  # pragma: no cover
    main()
