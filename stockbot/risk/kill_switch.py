"""KillSwitch — persistent binary gate that blocks all new entries when active.

Activation: RiskEngine triggers when daily loss limit is reached, or manually.
Deactivation: manual only — intentionally cumbersome to prevent accidental re-enabling.
State survives restarts via a JSON state file under the shared state root (path SSOT =
trade/shared/paths.py — the old repo-root ``shared/`` directory no longer exists).

Fail-safe: if the state file is unreadable, unparseable, or malformed (incl. a non-bool
"active" value), the switch is treated as ACTIVE — a damaged switch freezes new entries
rather than failing open. Exits/protective stops are never gated by the kill switch.
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path

from stockbot.shared.paths import DATA_STATE_DIR
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

# The kill switch is a GLOBAL operator control (one red button), not a per-mode run artifact —
# so it lives at the SHARED state root, not the mode partition. The dashboard / RiskEngine /
# operator all read+flip the same file; the loop re-reads it each tick (read_active, fail-safe
# active). Overridable via KILL_SWITCH_PATH for non-default layouts.
KILL_SWITCH_FILE = "kill_switch.json"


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
        # Fail-SAFE ACTIVE on any damaged state. read_json_state() runs at the construction of every
        # read_active() — called EACH tick BEFORE order_tick (the protective-exit / synthetic-stop
        # SELL section); it NEVER raises (the broad read/parse guard + exists()-inside-try now live
        # ONCE in read_json_state, so the kill switch and the trading arm cannot drift apart again —
        # the kill switch once had a narrow (JSONDecodeError, OSError) catch that let UnicodeDecodeError
        # / huge-int ValueError / RecursionError / exists() OSError ESCAPE and crash the loop). A
        # corrupt file can therefore no longer skip the protective SELL (which, repeated, would HALT
        # the loop via the supervisor). MISSING is the normal "not tripped" → inactive; UNREADABLE /
        # non-dict / non-bool "active" are all a DAMAGED switch → ACTIVE (block NEW entries) rather
        # than fail OPEN. Exits are NEVER gated by the kill switch (entry_gate EXIT is unconditionally
        # allowed), so ACTIVE only freezes entries — never the protective SELL.
        state = read_json_state(self._path)
        if state is JsonStateRead.MISSING:
            return False
        if state is JsonStateRead.UNREADABLE:
            log.error(
                "kill_switch_state_unreadable",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True
        if not isinstance(state, dict):
            # valid JSON but not an object (e.g. [], "active", 42, true) → treat like unreadable.
            log.error(
                "kill_switch_state_not_dict",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True
        active = state.get("active")
        if not isinstance(active, bool):
            # The bot only ever writes a real bool here (activate→True, deactivate→False). A missing
            # or non-bool "active" (null / 0 / [] / "true") is a DAMAGED kill state, not a clean
            # "inactive" — fail-safe ACTIVE rather than fail OPEN (Codex /codex-safety 2026-06-13;
            # honours this module's "a damaged kill switch freezes new entries rather than failing
            # open" contract). A clean deactivate writes {"active": false} → real bool → inactive.
            log.error(
                "kill_switch_state_malformed_active",
                extra={"path": str(self._path), "action": "failing_safe_active"},
            )
            return True
        return active

    def _read_reason(self) -> str | None:
        # Best-effort audit lookup during deactivate(); never raises (read_json_state is total). Any
        # missing / unreadable / non-dict state → None, so a corrupt file cannot block the operator's
        # manual reset — the prior reason is only for the audit log.
        state = read_json_state(self._path)
        return state.get("reason") if isinstance(state, dict) else None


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



def resolve_kill_switch_path(settings: Settings) -> Path:
    """The GLOBAL kill switch file the operator / dashboard / RiskEngine all share. A run artifact
    it is NOT — it is one operator control — so it lives at the shared state root, not the mode
    partition. ``KILL_SWITCH_PATH`` overrides; else DATA_STATE_DIR/kill_switch.json (the
    convention KillSwitch documents)."""
    override = settings.get("KILL_SWITCH_PATH")
    if override:
        return Path(override).resolve()
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    path = (Path(state_root) / KILL_SWITCH_FILE).resolve()
    # 절대경로 강제(audit 2026-06-10): 상대 base면 cwd마다 다른 파일을 가리킨다 — order_loop(read)와
    # dashboard(write)가 다른 cwd에서 돌면 서로 다른 kill 파일을 보고, *존재하는* ACTIVE 스위치를
    # 못 봐 fail-OPEN(진입 허용)이 된다. .resolve()로 부팅 cwd 기준 절대화하고, base가 상대면 운영자가
    # 인지하도록 경고(launchd는 WorkingDirectory 고정이라 일관되나, 수동 실행/다중 프로세스 대비).
    if not Path(state_root).is_absolute():
        log.warning(
            "kill_switch_relative_state_root",
            extra={
                "state_root": state_root,
                "resolved": str(path),
                "detail": "DATA_STATE_DIR is relative — resolved against cwd; set an absolute "
                "path so the order loop and dashboard share one kill-switch file regardless of cwd",
            },
        )
    return path


# ── 운영자 진입 일시정지(entry_pause.json) — 조작 레이어 B-2 (2026-07-19) ──────────────
# kill 과 형제인 GLOBAL 운영자 컨트롤(공유 state root·대시보드가 write·러너가 read). 의미는
# "신규 진입만 동결"(EXIT/관리 무접촉 — evaluate_gate 의 entry_paused 축·사유 operator_entry_pause).
# kill 과의 차이: 보호청산·auto-trip 의무가 없는 소프트 편의 컨트롤이고, 사유가 측정에서 분리된다.
# 파일 계약: {"active": bool, "reason": str, "at": iso} — active 가 bool 아닐 시 손상으로 간주.
ENTRY_PAUSE_FILE = "entry_pause.json"


def read_pause_active(state_path: Path) -> bool:
    """진입 일시정지 상태 재읽기 — kill 의 read_active 동형(fail-safe: 손상 = paused 간주).

    MISSING = 정상(pause 아님 → False). UNREADABLE / non-dict / non-bool "active" = 손상된
    컨트롤 → **True(진입 동결·보수)** — 열림(fail-open)으로 무시하면 운영자가 걸어둔 정지가
    조용히 풀리는 방향이라 잠김이 안전하다. 손상 상태는 대시보드 표면(entry_paused)에 드러난다.
    """
    try:
        state = read_json_state(state_path)
        if state is JsonStateRead.MISSING:
            return False
        if state is JsonStateRead.UNREADABLE or not isinstance(state, dict):
            log.warning("entry_pause_unreadable", extra={"path": str(state_path)})
            return True
        active = state.get("active")
        if not isinstance(active, bool):
            log.warning("entry_pause_active_not_bool", extra={"path": str(state_path)})
            return True
        return active
    except Exception:  # backstop — pause read 는 절대 루프를 죽이지 않는다(kill read_active 동형)
        log.error(
            "entry_pause_read_unexpected",
            extra={"path": str(state_path), "action": "failing_safe_paused"},
        )
        return True
