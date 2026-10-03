"""Shared helpers of the desk section producers (moved out of ``surface_export``)."""
from __future__ import annotations

from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import (
    read_json_or_none,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import (
    parse_iso_or_none as _parse_iso,
)

log = get_logger(__name__)


SURFACE_SNAPSHOT_SCHEMA = "surface_snapshot.v1"
SURFACE_PRODUCER = "stockbot.surface.surface_export"


def _section_health(section: dict[str, Any]) -> tuple[str, str | None]:
    """Map heterogeneous producer status to the small operator health vocabulary."""
    status = str(section.get("status") or "").strip().upper()
    freshness = str(section.get("freshness") or "").strip().upper()
    error = section.get("error")
    errors = section.get("errors")
    has_errors = bool(error) or (isinstance(errors, list) and bool(errors))
    has_rows = any(
        isinstance(section.get(key), list) and bool(section.get(key))
        for key in ("rows", "items", "top", "watching", "entered")
    )
    if has_errors:
        return "BROKEN", "SECTION_PARTIAL_ERROR" if has_rows else "SECTION_ERROR"
    if status in {"BROKEN", "ERROR", "FAILED", "PERMISSION_DENIED"}:
        code = "PERMISSION_DENIED" if status == "PERMISSION_DENIED" else "SECTION_ERROR"
        return "BROKEN", code
    if status in {"PARTIAL", "DEGRADED"}:
        # DEGRADED = 축 일부만 관측된 상태(market_sentiment: 두 소스 중 하나 부재). 데이터가
        # 반쪽이라는 사실이므로 PARTIAL 계열이며, 여기 없으면 LIVE 로 떨어져 화면이 "정상 관측
        # 중"이라 거짓말한다.
        return "PARTIAL", None
    # SOURCE_DATE_MISMATCH = 가격일 ≠ 수급일이라 producer 가 결합을 거부한 상태
    # (market_flow_analysis).  데이터는 있는데 같은 세션으로 읽으면 안 되는 것이므로 PARTIAL 계열이며,
    # 이 목록에 없으면 LIVE 로 떨어져 화면이 "정상 관측 중"이라 거짓말한다.
    if status == "SOURCE_DATE_MISMATCH":
        return "PARTIAL", "SECTION_SOURCE_DATE_MISMATCH"
    if status in {"PENDING", "EMPTY"}:
        return status, None
    # MISSING = 생산자 산출물이 아직/전혀 없다(수집 슬롯 미가동·키 부재·약관 OFF). 오류가 아니라
    # "아직 켤 수 없는 축"이라 UNSUPPORTED 로 읽고 사유는 섹션 blank_reason 이 소유한다.
    if status == "MISSING":
        return "UNSUPPORTED", "SECTION_UNSUPPORTED"
    if status == "INSUFFICIENT_SAMPLE":
        return "PENDING", "SECTION_INSUFFICIENT_SAMPLE"
    if freshness == "STALE" or status == "STALE":
        return "STALE", None
    # NOT_CONFIGURED = 자격증명 미배선(예: macro_kr 의 BOK_API_KEY 미설정). 데이터 오류가 아니라
    # "아직 켤 수 없는 축"이므로 UNSUPPORTED 로 읽는다 — 이 목록에 없으면 LIVE 로 떨어져 화면이
    # "정상 관측 중"이라 거짓말한다.
    # `UNAVAILABLE` 은 사유 접미사가 계속 늘어나는 계열이라(NO_APPROVED_MODEL·NO_CREDENTIALS·
    # INSUFFICIENT_INPUTS …) 열거가 아니라 접두 판정으로 잠근다 — 열거를 놓친 새 사유가 LIVE 로
    # 떨어지는 것이 이 함수의 반복 결함이다.
    if status.startswith("UNAVAILABLE") or status in {
        "UNSUPPORTED", "NOT_SUPPORTED", "NOT_WIRED", "NOT_REQUESTED", "NOT_CONFIGURED",
    }:
        return "UNSUPPORTED", "SECTION_UNSUPPORTED"
    return "LIVE", None


def _section_as_of(section: dict[str, Any], snapshot_cutoff: str) -> str:
    for key in (
        "as_of", "asof", "fetched_at_utc", "created_at_utc", "updated_at_utc",
        "data_cutoff", "pit_cutoff",
    ):
        value = section.get(key)
        if isinstance(value, str) and value.strip():
            return value
    # This is the durable-read cutoff, not a claim that every upstream fact was refreshed then.
    return snapshot_cutoff


_SCAN_FRESH_MAX_MIN = 26 * 60   # pipeline-fresh = 당일~익일 세션 범위
_SCAN_RECENT_MAX_MIN = 90 * 60  # recent = 주말 갭(금→월 ~72h) 허용, 그 이상 = stale


def _resolve_trade_mode(settings: Any) -> str:
    return (settings.get("TRADE_MODE", "shadow") or "shadow").strip().lower()


def _project_order_capability(
    settings: Any, *, mode: str, env: str
) -> dict[str, str]:
    """Project only the redacted order-gate verdict; never expose credentials or account data."""
    if mode != "live":
        return {"status": "DISABLED", "reason": "SHADOW_READ_ONLY"}
    if env != "prod":
        return {"status": "DENIED", "reason": "KIS_ENV_NOT_PROD"}
    try:
        enabled = settings.get_bool("ENABLE_TRADING")
    except (TypeError, ValueError):
        return {"status": "DENIED", "reason": "ENABLE_TRADING_INVALID"}
    if not enabled:
        return {"status": "DISABLED", "reason": "ENABLE_TRADING_FALSE"}
    if settings.get("CONFIRM_LIVE_TRADING", "") != "YES_I_UNDERSTAND":
        return {"status": "DENIED", "reason": "LIVE_CONFIRMATION_MISSING"}
    return {"status": "ENABLED", "reason": "LIVE_GATES_ENABLED"}


def _finite(v: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(NaN/inf/비수치 → 스냅샷에 새어 JSON 을 깨지 않게)."""
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if f == f and f not in (float("inf"), float("-inf")) else None


def _age_minutes(created_iso: Any, now: datetime) -> float | None:
    dt = _parse_iso(created_iso)
    if dt is None:
        return None
    return round((now - dt).total_seconds() / 60.0, 1)


def scan_freshness(age_minutes: float | None) -> str:
    """스캐너 age(분) → fresh/recent/stale/unknown 색 힌트(하드 '정지' 단언 회피)."""
    if age_minutes is None:
        return "unknown"
    if age_minutes <= _SCAN_FRESH_MAX_MIN:
        return "fresh"
    if age_minutes <= _SCAN_RECENT_MAX_MIN:
        return "recent"
    return "stale"


# ── 순수 섹션 빌더(로드된 데이터 → contract 조각·단위테스트 가능) ─────────────────────────


def _pause_reason(pause_path: Path) -> str | None:
    """entry_pause.json 의 reason(표시용·best-effort — 손상은 active 판정이 이미 보수 처리)."""
    try:
        raw = read_json_or_none(pause_path)
    except (OSError, ValueError):
        return None
    # OFF 전환 후 과거 reason을 남겨두는 파일 계약이므로, active=False인 상태에서
    # 사유를 표면에 노출하면 "진입 허용 + 일시정지 사유 표시"라는 모순이 된다.
    if (
        isinstance(raw, dict)
        and raw.get("active") is True
        and raw.get("reason") is not None
    ):
        return str(raw.get("reason"))
    return None
