"""DK-17 국면 포트폴리오 플랜 리더 — ``/api/regime_plan`` (read-only·재계산 0).

``data/learning/regime_plan/regime_plan_<date>.json``(분석 워커 `desk-regime-plan` 슬롯 산출)의
최신 1개를 그대로 투영한다. 부재 = ``MISSING``·손상 = ``UNREADABLE`` 정직 반환(빈 정상 위장 금지).
플랜 자체가 ADVISORY_ONLY 계약을 갖고 오며 이 리더는 필드를 만들지도 지우지도 않는다.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import read_json_or_none

REGIME_PLAN_API_SCHEMA = "regime_plan_api.v1"


class RegimePlanReader:
    def __init__(self, plan_dir: str | Path) -> None:
        self._dir = Path(plan_dir)

    def state(self) -> dict[str, Any]:
        try:
            files = sorted(self._dir.glob("regime_plan_*.json"), reverse=True)
        except OSError:
            files = []
        if not files:
            return {
                "schema_version": REGIME_PLAN_API_SCHEMA, "available": False,
                "status": "MISSING", "plan": None,
                "blank_reason": (
                    "국면 플랜 미산출 — 분석 워커 desk-regime-plan 슬롯이 아직 산출하지 않았습니다"
                ),
            }
        latest = files[0]
        # 손상 파일은 ``read_json`` 이 JSONDecodeError 를 던진다(``read_json_or_none`` 은 부재만
        # 흡수한다) — 잡지 않으면 docstring 이 약속한 UNREADABLE 대신 화면이 500 이 된다.
        try:
            plan = read_json_or_none(latest)
        except (OSError, ValueError):
            plan = None
        if not isinstance(plan, dict):
            return {
                "schema_version": REGIME_PLAN_API_SCHEMA, "available": False,
                "status": "UNREADABLE", "plan": None,
                "blank_reason": f"플랜 파일 판독 불가: {latest.name}",
            }
        return {
            "schema_version": REGIME_PLAN_API_SCHEMA, "available": True,
            "status": "OK", "source_file": latest.name, "plan": plan,
            "blank_reason": None,
        }
