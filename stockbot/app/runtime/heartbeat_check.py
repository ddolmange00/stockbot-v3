"""External liveness checker for the trader loops (P1-2).

Reads the per-loop heartbeats written by :func:`trade.infra.runtime.heartbeat.make_heartbeat_writer`
and alerts the operator via Telegram when a loop that is supposedly ``running`` has gone STALE (no
tick within the staleness threshold) — i.e. it hung, or crashed without writing a clean ``stopped``.
A loop that cleanly stopped (``status='stopped'``) or whose heartbeat is absent (never booted today)
is NOT alerted — so a 24/7 schedule never false-alerts outside market hours.

WHY an external process: a hung/crashed loop cannot announce its own death. Nothing else watches the
trader's liveness today (alerts only fire from INSIDE the loop). This is that missing watcher.

Episode-dedup: alert ONCE per hang episode, keyed on the FROZEN heartbeat ``at_utc`` (a hung loop's
stamp stops advancing), so a launchd job polling every few minutes does not spam while the loop stays
down. The marker clears when the loop recovers (a fresh stamp) or stops cleanly, re-arming the alert.

Submits no orders — reads state + sends Telegram only. Run by launchd on an interval.
"""
from __future__ import annotations

import argparse
import sys
from dataclasses import dataclass
from datetime import datetime
from pathlib import Path

from stockbot.app.runtime.heartbeat import (
    HEARTBEAT_LOOPS,
    RUNNING,
    STOPPED,
    heartbeat_age_seconds,
    read_heartbeat,
)
from stockbot.shared.paths import resolve_state_dir
from stockbot.shared.utils.atomic_json import AtomicWriteError, read_json_or_none, write_json
from stockbot.shared.utils.env_loader import load_env
from stockbot.shared.utils.logging import configure_logging, get_logger
from stockbot.shared.utils.time_utils import utc_now
from stockbot.surface.telegram.notifier import TelegramNotifier

log = get_logger(__name__)

# F-6: 틱은 순차 KIS 폴 때문에 수십 초~수 분까지 늘어날 수 있으나, 진행 심장(make_progress_pulse·
# 30s 스로틀)이 틱 **안에서도** 스탬프하므로 건강한 루프의 스탬프 간격 상한 ≈ 30s + 1 KIS 콜
# 최악(~48.5s) < 이 임계. 3 min stale = 진짜 hung/dead (구 "ticks every 2-5s" 전제는 폐기).
_DEFAULT_THRESHOLD_SEC = 180.0
_MARKER_PREFIX = "heartbeat_alert_"


@dataclass(frozen=True)
class CheckResult:
    loop: str
    status: str  # 'ok' | 'stale' | 'stopped' | 'absent' | 'unknown'
    age_sec: float | None
    alerted: bool
    detail: str


def _marker_path(state_root: str | Path, loop: str) -> Path:
    return (Path(state_root) / f"{_MARKER_PREFIX}{loop}.json").resolve()


def _read_marker(path: Path) -> dict | None:
    try:
        data = read_json_or_none(path)
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) else None


def _clear_marker(path: Path) -> None:
    try:
        path.unlink(missing_ok=True)
    except OSError as exc:
        log.error("heartbeat_marker_clear_failed", extra={"error": repr(exc)})


def check_loop(
    state_root: str | Path,
    loop: str,
    *,
    threshold_sec: float,
    now: datetime,
    notify: TelegramNotifier | None,
) -> CheckResult:
    """Judge one loop's heartbeat and alert (once per episode) if it is ``running`` but stale.

    ``notify`` is a :class:`TelegramNotifier` (or any object with ``send(str) -> bool``) or ``None``.
    """
    hb = read_heartbeat(state_root, loop)
    marker = _marker_path(state_root, loop)
    if hb is None:
        return CheckResult(loop, "absent", None, False, "no heartbeat (not booted)")
    status = hb.get("status")
    if status == STOPPED:
        _clear_marker(marker)  # intentional stop → no alert, re-arm for next session
        return CheckResult(loop, "stopped", None, False, "clean stop")
    age = heartbeat_age_seconds(hb, now=now)
    if status != RUNNING or age is None:
        return CheckResult(loop, "unknown", age, False, f"status={status!r} age={age}")
    if age <= threshold_sec:
        _clear_marker(marker)  # fresh → healthy (or recovered) → re-arm
        return CheckResult(loop, "ok", age, False, f"fresh ({age:.0f}s)")
    # STALE while still "running" → hung/crashed. Episode-dedup on the frozen at_utc.
    frozen = hb.get("at_utc")
    prior = _read_marker(marker)
    # dedup 은 **전송에 성공한** 에피소드에만 건다(2026-07-20 Codex 재검수 BLOCKER-4). 구 코드는
    # sent 를 무시해 첫 전송이 텔레그램 일시장애로 실패해도 마커가 남았고, 죽은 봇은 heartbeat 가
    # 갱신되지 않아 frozen 이 그대로라 **영원히 재알림이 안 갔다**(= 봇 사망 알림 영구 0건).
    # 전송 실패분은 다음 run 에서 재시도한다 — 스팸(성공 후 반복)은 여전히 막히고, 미전송만 뚫린다.
    if (
        prior is not None
        and prior.get("alerted_at_utc") == frozen
        and prior.get("sent") is True
    ):
        return CheckResult(loop, "stale", age, False, "already alerted this episode")
    msg = (
        f"⚠️ 봇 응답 없음: {loop} 루프가 {age:.0f}s 무응답 (마지막 틱 #{hb.get('tick')} @ {frozen}, "
        f"pid {hb.get('pid')}). 'running' 상태로 정지 = 행(hang)/크래시 의심 — 프로세스·로그 확인."
    )
    sent = False
    if notify is not None:
        try:
            sent = bool(notify.send(msg))
        except Exception as exc:  # the checker must finish (write the dedup marker) even if send fails
            log.error("heartbeat_alert_send_failed", extra={"loop": loop, "error": type(exc).__name__})
    # 마커는 전송 실패 시에도 쓴다(시도 사실·sent=False 를 남겨 다음 run 이 **재시도**하게 한다 —
    # dedup 은 위에서 sent is True 일 때만 걸리므로 실패분이 억제되지 않는다).
    # Guarded: a marker-write failure is logged, never raised (the checker is read-only ops, must not
    # crash the launchd run / abort the other loops). RESIDUAL (Codex, accepted as fail-safe): if the
    # marker write KEEPS failing — only possible when DATA_STATE_DIR itself is unwritable, the same
    # dir the loop writes its heartbeat to — the checker re-alerts this frozen heartbeat each run. That
    # is the SAFE direction: a hung bot whose state dir is also broken is two serious problems, and
    # over-alerting beats suppressing a real hang we cannot dedup. (A writable dir dedups normally.)
    try:
        write_json(marker, {"alerted_at_utc": frozen, "sent": sent})
    except (OSError, AtomicWriteError) as exc:
        log.error("heartbeat_marker_write_failed", extra={"loop": loop, "error": repr(exc)})
    return CheckResult(loop, "stale", age, True, f"alerted (sent={sent})")


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    p = argparse.ArgumentParser(description="v3_trader liveness heartbeat checker (P1-2, read-only)")
    p.add_argument("--env-file", required=True, help="Trader env file (Telegram creds + DATA_STATE_DIR)")
    p.add_argument(
        "--threshold-sec", type=float, default=_DEFAULT_THRESHOLD_SEC,
        help=f"Stale threshold: alert if a 'running' loop has not ticked in this long (default {_DEFAULT_THRESHOLD_SEC:.0f}s)",
    )
    p.add_argument(
        "--loops", default=",".join(HEARTBEAT_LOOPS),
        help=f"Comma-separated loops to check (default: {','.join(HEARTBEAT_LOOPS)})",
    )
    p.add_argument("--log-json", action="store_true", help="Force JSON log lines")
    return p.parse_args(argv)


def main(argv: list[str] | None = None) -> None:
    """Check each loop once and alert on a hung/crashed loop. Read-only; never submits orders."""
    args = _parse_args(argv)
    settings = load_env(args.env_file)
    configure_logging(
        level=settings.get("LOG_LEVEL", "INFO") or "INFO",
        json_output=args.log_json or settings.get_bool("LOG_JSON", True),
    )
    state_root = resolve_state_dir(settings)
    notifier = TelegramNotifier.from_settings(settings, timeout=8.0)
    now = utc_now()
    loops = [s.strip() for s in args.loops.split(",") if s.strip()]
    any_stale = False
    for loop in loops:
        res = check_loop(
            state_root, loop, threshold_sec=args.threshold_sec, now=now, notify=notifier,
        )
        log.info(
            "heartbeat_check",
            extra={"loop": res.loop, "status": res.status, "age_sec": res.age_sec,
                   "alerted": res.alerted, "detail": res.detail},
        )
        if res.status == "stale":
            any_stale = True
    # Exit non-zero when a loop is hung so a supervising scheduler/log surfaces it too (Telegram is
    # the primary channel; the exit code is a secondary signal for `launchctl`/log scraping).
    sys.exit(1 if any_stale else 0)


if __name__ == "__main__":  # pragma: no cover
    main()
