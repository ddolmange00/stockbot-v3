"""US kill switch (U5) — 활성 시 신규 진입 전면 차단하는 durable binary gate.

KR ``trade/risk/kill_switch.py``(시장중립이나 boundary 상 us_trade 는 trade.shared 커널만 import 가능)의
**충실한 미러** — 다른 execute 모듈(OSM·client…)이 KR 라이브 코어를 미러한 것과 동형. 승격(KR+US 통합
shared 이관)은 KR import 를 건드리므로 별도 슬라이스(§6 일괄)에 귀속.

Fail-safe: 상태파일이 unreadable/malformed(비-bool "active" 포함)면 **ACTIVE 로 취급** — 손상된 스위치는
fail-open(방치)이 아니라 신규 진입을 freeze 한다. 청산/보호매도는 kill 로 게이트하지 않는다(호출자 규약).
MISSING = 정상 미발동(inactive). read_active 는 매 틱 재읽기용(외부 flip 관측)이며 절대 raise 하지 않는다.
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)


class UsKillSwitch:
    def __init__(self, state_path: Path) -> None:
        self._path = state_path
        self._active = self._load()

    def is_active(self) -> bool:
        return self._active

    def activate(self, reason: str) -> None:
        if self._active:
            return
        self._active = True
        write_json(self._path, {  # atomic(reader 는 항상 old 또는 complete new 만 관측)
            "active": True, "reason": reason,
            "activated_at": datetime.now(UTC).isoformat(),
        })
        log.warning("us_kill_switch_activated", extra={"reason": reason})

    def deactivate(self) -> None:
        prior = self._read_reason()
        self._active = False
        write_json(self._path, {"active": False})
        log.warning("us_kill_switch_deactivated", extra={"prior_reason": prior})

    def _load(self) -> bool:
        state = read_json_state(self._path)
        if state is JsonStateRead.MISSING:
            return False                      # 정상 미발동
        if state is JsonStateRead.UNREADABLE or not isinstance(state, dict):
            log.error("us_kill_switch_unreadable", extra={"path": str(self._path),
                                                          "action": "failing_safe_active"})
            return True                       # 손상 = fail-safe ACTIVE
        active = state.get("active")
        if not isinstance(active, bool):
            log.error("us_kill_switch_malformed_active", extra={"path": str(self._path),
                                                                "action": "failing_safe_active"})
            return True                       # 비-bool active = 손상 → ACTIVE
        return active

    def _read_reason(self) -> str | None:
        state = read_json_state(self._path)
        return state.get("reason") if isinstance(state, dict) else None


def read_active(state_path: Path) -> bool:
    """디스크에서 kill 상태 재읽기(unreadable=ACTIVE·total by construction). 매 틱 호출용."""
    try:
        return UsKillSwitch(state_path).is_active()
    except Exception:
        log.error("us_kill_switch_read_unexpected", extra={"path": str(state_path),
                                                           "action": "failing_safe_active"})
        return True
