"""KillSwitch — persistent binary gate that blocks all new entries when active.

Activation: the order loop trips it on a daily-loss breach, or an operator does it manually.
Deactivation: manual (:meth:`KillSwitch.deactivate`) — intentionally cumbersome — **except** for
an auto-trip that carries ``auto_release_at`` (STR-5): a daily-loss trip is a "stop for TODAY"
circuit (`STRATEGY.md` §8 대표님 "그날만 멈추고 경고음"), so the tripping loop stamps the **instant**
the freeze expires (the next trading day's regular open, in UTC) into the state file and the switch
reports INACTIVE from that instant onward. A manual trip never carries that stamp and therefore
holds indefinitely. Wiping the stamp is not a silent release: the state file keeps the activation
reason and the release is logged.

시각(instant) 계약인 이유: 구 계약은 KR **달력일**(``auto_release_on``)이라 다음 KR 날짜가 시작되는
00:00 KST = 전날 11:00 ET 에 해제됐다 — 같은 kill 파일을 교차 판독하는 US 레인이 **미국 정규장
한가운데**에서 진입 동결이 풀렸다(safety-audit S3-6). 개장 시각을 각인하면 두 시장 모두 "다음 장이
열릴 때 풀린다"로 같은 의미가 된다.

State survives restarts via a JSON state file under the shared state root (path SSOT =
stockbot/shared/paths.py).

Fail-safe: if the state file is unreadable, unparseable, or malformed (incl. a non-bool
"active" value or an unparseable ``auto_release_at``), the switch is treated as ACTIVE — a damaged
switch freezes new entries rather than failing open. Exits/protective stops are never gated by
the kill switch.
"""
from __future__ import annotations

from datetime import UTC, date, datetime
from pathlib import Path
from zoneinfo import ZoneInfo

from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_OPEN
from stockbot.markets.us.calendar.us_session import US_REGULAR_OPEN
from stockbot.shared.contracts.operator_control import (
    AUTO_RELEASE_KEY,
    auto_release_reached,
)
from stockbot.shared.paths import DATA_STATE_DIR
from stockbot.shared.utils.atomic_json import JsonStateRead, read_json_state, write_json
from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import MARKET_TIMEZONES, parse_iso_or_none, utc_now

log = get_logger(__name__)

#: ``AUTO_RELEASE_KEY``("auto_release_at")·자동 해제 비교식의 SSOT = shared 계약
#: :mod:`stockbot.shared.contracts.operator_control` — 무키 표면(대시보드 배지)이 ``stockbot.risk``
#: 를 import 할 수 없어 판정을 복제하던 드리프트를 그 계약이 종결한다(safety-audit S2-1).

#: 시장별 정규장 개장 시각(현지). 자동 해제 시각을 조립할 때만 쓰는 판독 — 세션 판정 SSOT 는
#: ``market_session``/``us_session`` 이고 여기서 시각을 새로 발명하지 않는다.
_MARKET_OPEN_LOCAL = {"KR": KR_CONTINUOUS_OPEN, "US": US_REGULAR_OPEN}

# The kill switch is a GLOBAL operator control (one red button), not a per-mode run artifact —
# so it lives at the SHARED state root, not the mode partition. The dashboard / RiskEngine /
# operator all read+flip the same file; the loop re-reads it each tick (read_active, fail-safe
# active). Overridable via KILL_SWITCH_PATH for non-default layouts.
KILL_SWITCH_FILE = "kill_switch.json"


class KillSwitch:
    """``now`` = 자동 해제 판정 기준 **시각**(aware datetime). None = 지금(UTC)."""

    def __init__(self, state_path: Path, *, now: datetime | None = None) -> None:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        self._path = state_path
        self._now = now if now is not None else utc_now()
        self._active = self._load()

    def is_active(self) -> bool:
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority()
        return self._active

    def activate(self, reason: str, *, auto_release_at: str | None = None) -> None:
        """``auto_release_at`` = 이 **시각**(ISO-8601 aware)부터 자동 해제. None = 무기한(수동 해제만).

        STR-5: 일손실 auto-trip 만 시각을 싣는다(다음 거래일 **개장** 자동 해제 —
        :func:`release_at_market_open` 이 생산). 수동·기타 사유는 None 이라 구 계약(해제 수동 전용)
        그대로다. 시각이 **미상**이면(캘린더 판정 불가) 호출부가 None 을 넘겨 무기한으로 잠근다 —
        모르는 시각을 날조해 조기 해제하지 않는다.
        """
        from stockbot.shared.legacy_retirement import (
            require_legacy_authority_for_protective_write,
        )
        require_legacy_authority_for_protective_write()
        if self._active:
            return
        self._active = True
        payload = {
            "active": True,
            "reason": reason,
            "activated_at": datetime.now(UTC).isoformat(),
        }
        if auto_release_at is not None:
            if parse_iso_or_none(auto_release_at) is None:
                raise ValueError(
                    f"auto_release_at must be an ISO-8601 instant, got {auto_release_at!r}"
                )
            payload[AUTO_RELEASE_KEY] = auto_release_at
        # atomic write(tempfile+os.replace, parent mkdir 포함) — 비-atomic write_text는 쓰기 중
        # 크래시 시 truncated 파일을 남기고, 동시 read_active(매 틱)가 부분 파일을 읽을 수 있었다
        # (audit 2026-06-10). write_json은 reader가 항상 old 또는 complete new만 보게 보장한다.
        write_json(self._path, payload)
        log.warning("kill_switch_activated", extra={"reason": reason})

    def deactivate(self) -> None:
        """Manual reset. Prior activation reason is logged for audit."""
        from stockbot.shared.legacy_retirement import (
            require_legacy_authority_for_protective_write,
        )
        require_legacy_authority_for_protective_write()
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
        if not active:
            return False
        return not self._auto_released(state)

    def _auto_released(self, state: dict) -> bool:
        """STR-5: ACTIVE 상태가 ``auto_release_at`` **시각**에 도달했나(= 자동 해제).

        키 부재 = 수동/무기한 트립 → False(계약 불변). 키가 있으나 ISO-8601 로 읽히지 않으면
        **손상**으로 보고 ACTIVE 를 유지한다(False 반환) — 파싱 실패를 해제로 해석하면 오타 한 글자가
        킬스위치를 푼다. 기준 시각 ``self._now`` 가 aware datetime 이 아니어도 해제하지 않는다.
        """
        raw = state.get(AUTO_RELEASE_KEY)
        if raw is None:
            return False
        release_at = parse_iso_or_none(raw)
        now = self._now if isinstance(self._now, datetime) and self._now.tzinfo else None
        if release_at is None or now is None:
            log.error(
                "kill_switch_auto_release_malformed",
                extra={
                    "path": str(self._path), "auto_release_at": repr(raw),
                    "now": repr(self._now), "action": "failing_safe_active",
                },
            )
            return False
        if not auto_release_reached(raw, now):
            return False
        log.warning(
            "kill_switch_auto_released",
            extra={
                "path": str(self._path), "auto_release_at": release_at.isoformat(),
                "now": now.isoformat(), "prior_reason": state.get("reason"),
            },
        )
        return True

    def _read_reason(self) -> str | None:
        # Best-effort audit lookup during deactivate(); never raises (read_json_state is total). Any
        # missing / unreadable / non-dict state → None, so a corrupt file cannot block the operator's
        # manual reset — the prior reason is only for the audit log.
        state = read_json_state(self._path)
        return state.get("reason") if isinstance(state, dict) else None


def release_at_market_open(market: str, trading_date: str) -> str | None:
    """``trading_date`` 정규장 **개장 시각**의 UTC ISO 문자열(= STR-5 자동 해제 스탬프).

    KR 09:00 KST · US 09:30 ET — 개장 시각의 권위는 각 시장 세션 모듈이고 여기서는 읽기만 한다.
    시장 미지원·날짜 오포맷 = ``None``(호출부가 무기한 잠금으로 처리 — 모르는 시각을 날조하지 않는다).
    """
    open_local = _MARKET_OPEN_LOCAL.get(market)
    tz_name = MARKET_TIMEZONES.get(market)
    if open_local is None or tz_name is None or not isinstance(trading_date, str):
        return None
    try:
        day = date.fromisoformat(trading_date.strip())
    except ValueError:
        return None
    local = datetime.combine(day, open_local, tzinfo=ZoneInfo(tz_name))
    return local.astimezone(UTC).isoformat()


def read_active(state_path: Path, *, now: datetime | None = None) -> bool:
    """Re-read the kill-switch state from disk (fail-safe ACTIVE on unreadable).

    ``now`` = STR-5 자동 해제 판정 기준 **시각**(aware datetime). None = 지금(UTC).

    The live loop calls this EACH tick so an externally-flipped switch (an operator file
    edit, the dashboard, or another component) is observed mid-run. ``KillSwitch`` caches
    its state at construction and never re-reads it, so a long-lived loop instance would
    miss an external trip (b3-③ design critique, MAJOR). Constructing a fresh reader each
    call reuses ``KillSwitch``'s own fail-safe load — an unreadable/corrupt state file is
    treated as ACTIVE, so a damaged kill switch freezes new entries rather than failing open.

    ``_load`` now catches every read/parse failure (OSError/ValueError/TypeError/RecursionError)
    and never propagates. The outer guard is a pure backstop: this is THE per-tick call gating
    the protective-exit section of order_tick, so ANY unforeseen error in KillSwitch
    construction must still fail SAFE (ACTIVE = block entries, log, never crash the loop)
    rather than skip the protective/synthetic-stop SELL. The one deliberate exception is the
    S8-H authority gate placed *before* the backstop: after a durable Rust cutover this call
    raises ``LegacyAuthorityRetired`` instead of answering ACTIVE, because a retired runner
    must not mistake the cutover for an operator stop and keep managing positions.
    """
    # 권위 게이트는 backstop **밖**이다: 컷오버 뒤 이 판독은 "kill ACTIVE" 가 아니라 **거부**여야
    # 하고(tests/unit/test_legacy_retirement.py::test_cached_kill_and_position_writer_refuse_before_io),
    # ACTIVE 로 강등하면 구 러너가 Rust 컷오버를 "운영자가 걸어둔 정지"로 오인한다.
    from stockbot.shared.legacy_retirement import (
        AuthorityProbeError,
        require_legacy_authority_for_protective_write,
    )
    try:
        require_legacy_authority_for_protective_write()
    except AuthorityProbeError:
        # An unverifiable authority root is not a cutover: the protective tick keeps
        # running on the fail-safe answer (ACTIVE) instead of dying on a transient lstat.
        log.error("kill_switch_authority_probe_failed", extra={"action": "failing_safe_active"})
        return True
    try:
        return KillSwitch(state_path, now=now).is_active()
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
    # kill 의 read_active 와 동형 — 권위 게이트는 backstop 밖(컷오버는 pause 가 아니라 거부다).
    from stockbot.shared.legacy_retirement import (
        AuthorityProbeError,
        require_legacy_authority_for_protective_write,
    )
    try:
        require_legacy_authority_for_protective_write()
    except AuthorityProbeError:
        log.error("entry_pause_authority_probe_failed", extra={"action": "failing_safe_paused"})
        return True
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
