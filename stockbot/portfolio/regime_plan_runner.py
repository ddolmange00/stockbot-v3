"""DK-17 국면 포트폴리오 플랜 글루 — 기존 산출물 조립 → 플랜 영속 + 판정 원장 append.

순수 빌더(:mod:`trade.strategy.regime_plan`)에 파일 입력을 조립해 주는 application 층이다.
네트워크 0 — 전 입력이 이미 영속된 봇 산출물이다(생산자 재사용·재계산 0):

  * 국면 판정 = surface_snapshot ``candidates.market_context``(스캔 provenance/지수 캐시 폴백 투영 · 최상위 키는 구 배치 폴백)
  * 지표 일정+예측시장 = 같은 스냅샷 ``macro_release_analysis.upcoming``
  * 공격 픽 = 최신 candidate.v1(``candidates_dir``) · 코어 픽 = SC-2 core_screen 최신 파일

산출 = ``data/learning/regime_plan/regime_plan_<KR_date>.json``(당일 1파일·장중 덮어쓰기, atomic)
+ 판정 변경 시 ``judgment_log.jsonl`` append(측정 사전 등록 — 같은 judgment_id 중복 등록 금지).
ADVISORY_ONLY — 주문·리스크·kill·runner 무접촉.
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.portfolio.regime_plan import build_regime_plan, judgment_row
from stockbot.shared.paths import (
    REGIME_PLAN_JUDGMENT_LOG_FILENAME,
    SURFACE_SNAPSHOT_FILENAME,
    candidates_dir,
    core_screen_dir,
    regime_plan_dir,
    resolve_learning_dir,
    resolve_observe_dir,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date

log = get_logger(__name__)


def _latest_json(directory: Path, pattern: str) -> dict[str, Any] | None:
    """디렉토리에서 pattern 최신(파일명 내림차순 — 파일명이 날짜를 포함) 1개 판독. 부재/손상 = None."""
    try:
        files = sorted(directory.glob(pattern), reverse=True)
    except OSError:
        return None
    for path in files[:3]:  # 최신이 손상이면 다음 후보까지만(무한 스캔 금지)
        doc = read_json_or_none(path)
        if isinstance(doc, dict):
            return doc
    return None


def _last_judgment_id(log_path: Path) -> str | None:
    """append-only 판정 원장의 마지막 judgment_id(중복 등록 방지). 부재/손상 꼬리 = None."""
    try:
        lines = log_path.read_text(encoding="utf-8").splitlines()
    except OSError:
        return None
    for line in reversed(lines):
        line = line.strip()
        if not line:
            continue
        try:
            import json
            row = json.loads(line)
        except ValueError:
            return None
        return row.get("judgment_id") if isinstance(row, dict) else None
    return None


# 표면 스냅샷에서 국면 판정이 사는 자리(1차 출처 = stockbot/surface/surface_export.py build_candidates_section —
# ``candidates.market_context``). 최상위 ``market_context`` 는 구 배치 호환 폴백. 2026-09-03 실사고: 최상위만
# 읽어 프로덕션에서 영구 DEGRADED(판정은 살아 있었는데 키 경로가 달랐다 — 픽스처가 최상위만 재현해 테스트가
# 못 잡음). 두 경로 다 없으면 탐색한 경로를 실명으로 각인해 조용한 DEGRADED 를 만들지 않는다.
_MARKET_CONTEXT_PATHS = (("candidates", "market_context"), ("market_context",))


def _resolve_market_context(surface: dict[str, Any]) -> dict[str, Any]:
    for path in _MARKET_CONTEXT_PATHS:
        node: Any = surface
        for key in path:
            node = node.get(key) if isinstance(node, dict) else None
        if isinstance(node, dict) and node:
            return node
    searched = ", ".join(".".join(p) for p in _MARKET_CONTEXT_PATHS)
    return {"blank_reason": f"surface 스냅샷에 국면 판정 없음 — 탐색 경로: {searched}"}


def run_regime_plan(settings, *, now: datetime | None = None) -> dict[str, Any]:
    """플랜 1회 산출·영속. 반환 = 산출 플랜(호출부 로그/stamp 용)."""
    now = now or datetime.now(tz=UTC)
    now_iso = now.astimezone(UTC).isoformat()
    trading_date = market_trading_date("KR", now)

    observe_root = resolve_observe_dir(settings)
    surface = read_json_or_none(Path(observe_root) / SURFACE_SNAPSHOT_FILENAME)
    surface = surface if isinstance(surface, dict) else {}
    upcoming = (
        (surface.get("macro_release_analysis") or {}).get("upcoming")
        if isinstance(surface.get("macro_release_analysis"), dict) else None
    )
    candidate_doc = _latest_json(candidates_dir(observe_root), "KR_*.json")
    # 당일/최근 파일이라도 trading_date 가 오늘이 아니면 공격 픽 asof 로 정직 표기된다(빌더가 각인).
    core_doc = _latest_json(core_screen_dir(observe_root), "KR_*.json")

    plan = build_regime_plan(
        market_context=_resolve_market_context(surface),
        candidate_doc=candidate_doc,
        core_doc=core_doc,
        upcoming_events=upcoming if isinstance(upcoming, list) else None,
        trading_date=trading_date,
        now_utc_iso=now_iso,
    )

    out_dir = regime_plan_dir(resolve_learning_dir(settings))
    out_dir.mkdir(parents=True, exist_ok=True)
    write_json(out_dir / f"regime_plan_{trading_date}.json", plan)

    # 판정 원장 — 판정 가능(OK)이고 직전 등록과 다른 judgment 일 때만 append(측정 사전 등록).
    if plan.get("status") == "OK":
        log_path = out_dir / REGIME_PLAN_JUDGMENT_LOG_FILENAME
        row = judgment_row(plan)
        if row.get("judgment_id") and row["judgment_id"] != _last_judgment_id(log_path):
            import json
            with log_path.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n")
            log.info("regime_plan: 판정 등록 %s (%s/%s)", row["judgment_id"],
                     row.get("trend_state"), row.get("volatility_state"))
    return plan
