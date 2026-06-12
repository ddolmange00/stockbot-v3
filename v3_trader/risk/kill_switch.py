"""KillSwitch — persistent binary gate that blocks all new entries when active.

Activation: RiskEngine triggers when daily loss limit is reached, or manually.
Deactivation: manual only — intentionally cumbersome to prevent accidental re-enabling.
State survives restarts via a JSON state file (shared/state/kill_switch.json).

Fail-safe: if the state file is unreadable, unparseable, or malformed (incl. a non-bool
"active" value), the switch is treated as ACTIVE — a damaged switch freezes new entries
rather than failing open. Exits/protective stops are never gated by the kill switch.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

from common.utils.atomic_json import write_json
from common.utils.logging import get_logger

log = get_logger(__name__)


class KillSwitch:
    def __init__(self, state_path: Path) -> None:
        self._path = state_path
        self._active = self._load()

    def is_active(self) -> bool:
        return self._active

    def activate(self, reason: str) -> None:
        if self._active:
            return
        self._active = True
        payload = {
            "active": True,
            "reason": reason,
            "activated_at": datetime.now(UTC).isoformat(),
        }
        # atomic write(tempfile+os.replace, parent mkdir 포함) — 비-atomic write_text는 쓰기 중
        # 크래시 시 truncated 파일을 남기고, 동시 read_active(매 틱)가 부분 파일을 읽을 수 있었다
        # (audit 2026-06-10). write_json은 reader가 항상 old 또는 complete new만 보게 보장한다.
        write_json(self._path, payload)
        log.warning("kill_switch_activated", extra={"reason": reason})

    def deactivate(self) -> None:
        """Manual reset. Prior activation reason is logged for audit."""
        prior_reason = self._read_reason()
        self._active = False
        # atomic + parent mkdir(write_json) — 기존 write_text는 mkdir이 없어 부모 디렉토리 부재 시
        # FileNotFoundError로 deactivate가 깨질 수 있었다(audit 2026-06-10). 또 atomic이라 deactivate
        # 중 크래시해도 old(=active) 상태가 보존된다(안전 방향).
        write_json(self._path, {"active": False})
        log.warning(
            "kill_switch_deactivated", extra={"prior_reason": prior_reason}
        )

    def _load(self) -> bool:
        # ANY failure to read/parse the state → fail-SAFE ACTIVE (block new entries). This load runs
        # at the construction of every read_active() — called EACH tick BEFORE order_tick (the
        # protective-exit / synthetic-stop SELL section). An exception escaping here would propagate
        # out of read_active and skip that tick's protective SELL; repeated, the supervisor circuit
        # breaker HALTs the loop and stops the software stop on held positions — strictly worse than a
        # fail-safe entry-block. So the whole exists+read+parse is wrapped in ONE broad guard (mirrors
        # trading_arm.read_trading_arm, the inverse gate, fail-CLOSED). The old narrow
        # ``(JSONDecodeError, OSError)`` let through: ``read_text`` UnicodeDecodeError on non-UTF-8
        # bytes, ``json.loads`` ValueError (3.11 int-string digit limit) / RecursionError (deep
        # nesting), and an ``exists()`` OSError (PermissionError; exists() was outside the old try).
        # ValueError subsumes JSONDecodeError + UnicodeDecodeError + the int-digit error; OSError
        # covers IO; RecursionError/TypeError the rest. A MISSING file is the normal "not tripped"
        # state → False (inside the try so an exists() OSError still fails SAFE).
        try:
            if not self._path.exists():
                return False
            data = json.loads(self._path.read_text())
        except (OSError, ValueError, TypeError, RecursionError):
            log.error(
                "kill_switch_state_unreadable",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True  # fail-safe: unreadable state → treat as active
        if not isinstance(data, dict):
            # valid JSON but not an object (e.g. [], "active", 42, true). data.get would
            # raise AttributeError and ESCAPE the decode-error guard above, crashing
            # read_active every tick (and with it the EXIT/trailing-stop path). Treat a
            # non-dict state like an unreadable one → fail-safe ACTIVE.
            log.error(
                "kill_switch_state_not_dict",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True
        active = data.get("active")
        if not isinstance(active, bool):
            # The bot only ever writes a real bool here (activate→True, deactivate→False). A missing
            # or non-bool "active" (null / 0 / [] / "true") is a DAMAGED kill state, not a clean
            # "inactive" — fail-safe ACTIVE rather than fail OPEN on a corrupt switch (Codex
            # /codex-safety 2026-06-13; honours this module's own "a damaged kill switch freezes new
            # entries rather than failing open" contract). A clean deactivate writes {"active": false}
            # → real bool False → correctly inactive, so legitimate flows are unaffected.
            log.error(
                "kill_switch_state_malformed_active",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True
        return active

    def _read_reason(self) -> str | None:
        # Best-effort audit lookup during deactivate(). Same broad guard as _load (exists+read+parse
        # in one try): a corrupt/unreadable state file must not raise out of deactivate() and block
        # the operator's manual reset — the prior reason is just for the audit log. Any failure → None.
        try:
            if not self._path.exists():
                return None
            data = json.loads(self._path.read_text())
        except (OSError, ValueError, TypeError, RecursionError):
            return None
        return data.get("reason") if isinstance(data, dict) else None


def read_active(state_path: Path) -> bool:
    """Re-read the kill-switch state from disk (fail-safe ACTIVE on unreadable).

    The live loop calls this EACH tick so an externally-flipped switch (an operator file
    edit, the dashboard, or another component) is observed mid-run. ``KillSwitch`` caches
    its state at construction and never re-reads it, so a long-lived loop instance would
    miss an external trip (b3-③ design critique, MAJOR). Constructing a fresh reader each
    call reuses ``KillSwitch``'s own fail-safe load — an unreadable/corrupt state file is
    treated as ACTIVE, so a damaged kill switch freezes new entries rather than failing open.

    ``_load`` now catches every read/parse failure (OSError/ValueError/TypeError/RecursionError)
    and never propagates, so this call is total by construction. The outer guard is a pure
    backstop: this is THE per-tick call gating the protective-exit section of order_tick, so ANY
    unforeseen error in KillSwitch construction must still fail SAFE (ACTIVE = block entries, log,
    never crash the loop) rather than skip the protective/synthetic-stop SELL.
    """
    try:
        return KillSwitch(state_path).is_active()
    except Exception:  # backstop: a kill-switch read must NEVER crash the protective-exit tick
        log.error(
            "kill_switch_read_active_unexpected",
            extra={"path": str(state_path), "action": "failing_safe_active"},
        )
        return True
