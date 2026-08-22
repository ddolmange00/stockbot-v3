"""Deterministic interpretation of macro surprises and observed market reactions."""

from __future__ import annotations

import math
from collections.abc import Mapping
from typing import Any

INTERPRETATION_POLICY_VERSION = "macro-interpretation.v1"
POLICY: dict[str, dict[str, Any]] = {
    "CPI": {"label": "소비자물가", "lower_is_policy_easing": True},
    "CORE_CPI": {"label": "근원 소비자물가", "lower_is_policy_easing": True},
    "CORE_CPI_MOM": {"label": "근원 소비자물가", "lower_is_policy_easing": True},
    "PPI": {"label": "생산자물가", "lower_is_policy_easing": True},
    "PCE": {"label": "개인소비지출 물가", "lower_is_policy_easing": True},
    "NFP": {"label": "고용", "lower_is_policy_easing": True, "nonlinear": True},
    "UNEMPLOYMENT": {"label": "실업률", "nonlinear": True},
    "AVERAGE_HOURLY_EARNINGS_MOM": {"label": "시간당 임금", "lower_is_policy_easing": True},
}


def _number(value: object) -> float | None:
    try:
        result = float(value)
    except (TypeError, ValueError):
        return None
    return result if math.isfinite(result) else None


def _reaction_confirmation(reactions: Mapping[str, object]) -> str:
    observed = {key: _number(reactions.get(key)) for key in ("US2Y", "DXY", "NQ", "BTC")}
    observed = {key: value for key, value in observed.items() if value is not None}
    if not observed:
        return "UNOBSERVED"
    expected_positive = {"NQ", "BTC"}
    supportive = 0
    opposing = 0
    for key, value in observed.items():
        matches = value > 0 if key in expected_positive else value < 0
        if matches:
            supportive += 1
        elif value != 0:
            opposing += 1
    if supportive >= 2 and opposing == 0:
        return "CONFIRMED_RISK_ON"
    if opposing >= 2 and supportive == 0:
        return "CONFIRMED_RISK_OFF"
    return "MIXED_REACTION"


def interpret_macro_release(
    event: Mapping[str, Any],
    reactions: Mapping[str, object],
) -> dict[str, Any]:
    kind = str(event.get("kind") or "UNKNOWN").upper()
    spec = POLICY.get(kind, {"label": kind})
    actual = _number(event.get("actual"))
    consensus = _number(event.get("survey_consensus"))
    previous_initial = _number(event.get("previous_initial"))
    previous_revised = _number(event.get("previous_revised"))
    surprise = round(actual - consensus, 10) if actual is not None and consensus is not None else None
    revision = (
        round(previous_revised - previous_initial, 10)
        if previous_initial is not None and previous_revised is not None
        else None
    )
    confirmation = _reaction_confirmation(reactions)
    label = str(spec["label"])
    if actual is None:
        summary = f"{label} 실제값이 아직 확인되지 않았습니다."
        what_changed = "ACTUAL_UNAVAILABLE"
    elif surprise is None:
        summary = f"{label} 실제값 {actual:g}; 발표 전 비교 기준이 없어 상대 판단은 보류합니다."
        what_changed = "ACTUAL_WITHOUT_CONSENSUS"
    elif surprise < 0:
        summary = f"{label}가 설문예상보다 {abs(surprise):g} 낮았습니다."
        what_changed = "BELOW_CONSENSUS"
    elif surprise > 0:
        summary = f"{label}가 설문예상보다 {surprise:g} 높았습니다."
        what_changed = "ABOVE_CONSENSUS"
    else:
        summary = f"{label}가 설문예상과 같았습니다."
        what_changed = "MATCHED_CONSENSUS"
    return {
        "schema": "macro_release_analysis.v1",
        "event_id": event.get("event_id"),
        "kind": kind,
        "what_changed": what_changed,
        "surprise": surprise,
        "revision": revision,
        "components": dict(event.get("components") or {}),
        "transmission": dict(reactions),
        "confirmation": confirmation,
        "summary": summary,
        "counter_case": (
            "미 2년물·달러와 위험자산 반응이 현재 해석에 반대로 정렬되면 확인되지 않은 해석입니다."
        ),
        "invalidates_at": event.get("next_revision_at_utc"),
        "reaction_quality": event.get("reaction_quality") or (
            "OBSERVED" if reactions else "UNOBSERVED"
        ),
        "policy_version": INTERPRETATION_POLICY_VERSION,
    }


__all__ = ["INTERPRETATION_POLICY_VERSION", "POLICY", "interpret_macro_release"]
