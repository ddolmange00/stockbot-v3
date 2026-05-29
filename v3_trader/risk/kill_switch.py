"""KillSwitch — persistent binary gate that blocks all new entries when active.

Activation: RiskEngine triggers when daily loss limit is reached, or manually.
Deactivation: manual only — intentionally cumbersome to prevent accidental re-enabling.
State survives restarts via a JSON state file (shared/state/kill_switch.json).

Fail-safe: if the state file is unreadable, the switch is treated as ACTIVE.
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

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
        self._path.parent.mkdir(parents=True, exist_ok=True)
        self._path.write_text(json.dumps(payload, ensure_ascii=False))
        log.warning("kill_switch_activated", extra={"reason": reason})

    def deactivate(self) -> None:
        """Manual reset. Prior activation reason is logged for audit."""
        prior_reason = self._read_reason()
        self._active = False
        self._path.write_text(json.dumps({"active": False}))
        log.warning(
            "kill_switch_deactivated", extra={"prior_reason": prior_reason}
        )

    def _load(self) -> bool:
        if not self._path.exists():
            return False
        try:
            data = json.loads(self._path.read_text())
            return bool(data.get("active", False))
        except (json.JSONDecodeError, OSError):
            log.error(
                "kill_switch_state_unreadable",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True  # fail-safe: unreadable state → treat as active

    def _read_reason(self) -> str | None:
        if not self._path.exists():
            return None
        try:
            return json.loads(self._path.read_text()).get("reason")
        except (json.JSONDecodeError, OSError):
            return None


def read_active(state_path: Path) -> bool:
    """Re-read the kill-switch state from disk (fail-safe ACTIVE on unreadable).

    The live loop calls this EACH tick so an externally-flipped switch (an operator file
    edit, the dashboard, or another component) is observed mid-run. ``KillSwitch`` caches
    its state at construction and never re-reads it, so a long-lived loop instance would
    miss an external trip (b3-③ design critique, MAJOR). Constructing a fresh reader each
    call reuses ``KillSwitch``'s own fail-safe load — an unreadable/corrupt state file is
    treated as ACTIVE, so a damaged kill switch freezes new entries rather than failing open.
    """
    return KillSwitch(state_path).is_active()
