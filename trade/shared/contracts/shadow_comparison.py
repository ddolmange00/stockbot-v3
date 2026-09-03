"""LLM selection experiment arm identities shared by runtime and measurement."""

from __future__ import annotations

from enum import StrEnum


class ShadowComparisonArm(StrEnum):
    """Exact counterfactual selection arms that run beside the LLM-selected book."""

    DETERMINISTIC_BASELINE = "DETERMINISTIC_BASELINE"
    ELIGIBLE_NOT_SELECTED = "ELIGIBLE_NOT_SELECTED"


LLM_SELECTED_COHORT = "LLM_SELECTED"
SHADOW_COMPARISON_ARMS: tuple[ShadowComparisonArm, ...] = tuple(ShadowComparisonArm)

# DK-18 S5-③④: 운영 book 의 선택 출처. LLM 은 "선택을 더 잘하는 층"이지 진입 여부의 단일
# 실패점이 아니다 — LLM 이 선택을 내지 못하면 같은 적격 모수에서 결정론 baseline 규칙으로 뽑은
# 선택이 운영 선택이 된다. 두 출처는 성과 측정에서 절대 섞이지 않으며, 이 어휘가 KR/US 공통
# SSOT 다(승인 manifest·claim 계보·거래 원장이 같은 문자열을 쓴다).
SELECTION_SOURCE_LLM = LLM_SELECTED_COHORT
SELECTION_SOURCE_DETERMINISTIC = "DETERMINISTIC_FALLBACK"
SELECTION_SOURCES: frozenset[str] = frozenset(
    {SELECTION_SOURCE_LLM, SELECTION_SOURCE_DETERMINISTIC}
)

# 그 manifest 에 대해 LLM 이 실제로 무엇을 했는가(표시·측정용 정직 축).
LLM_STATUS_SELECTED = "SELECTED"  # 호출됐고 exact 선택을 냈다
LLM_STATUS_WAIT = "WAIT"  # 호출됐고 응답했으나 진입 선택 0(WAIT/RISK_OFF/MANAGE_ONLY)
LLM_STATUS_NOT_CALLED = "NOT_CALLED"  # 심사 대상이 없어 호출 자체가 없었다
LLM_STATUS_FAILED = "FAILED"  # 생성/검증 실패로 제안이 없다

_ARM_SLUGS: dict[ShadowComparisonArm, str] = {
    ShadowComparisonArm.DETERMINISTIC_BASELINE: "deterministic_baseline",
    ShadowComparisonArm.ELIGIBLE_NOT_SELECTED: "eligible_not_selected",
}


def shadow_comparison_arm(value: str | ShadowComparisonArm) -> ShadowComparisonArm:
    """Normalize an arm identifier and reject unknown path/manifest components."""
    try:
        return ShadowComparisonArm(value)
    except ValueError as exc:
        raise ValueError(f"unsupported shadow comparison arm: {value!r}") from exc


def shadow_comparison_arm_slug(value: str | ShadowComparisonArm) -> str:
    return _ARM_SLUGS[shadow_comparison_arm(value)]


__all__ = [
    "LLM_SELECTED_COHORT",
    "LLM_STATUS_FAILED",
    "LLM_STATUS_NOT_CALLED",
    "LLM_STATUS_SELECTED",
    "LLM_STATUS_WAIT",
    "SELECTION_SOURCES",
    "SELECTION_SOURCE_DETERMINISTIC",
    "SELECTION_SOURCE_LLM",
    "SHADOW_COMPARISON_ARMS",
    "ShadowComparisonArm",
    "shadow_comparison_arm",
    "shadow_comparison_arm_slug",
]
