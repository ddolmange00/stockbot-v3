"""Shadow selection sources and comparison arm identities shared by runtime and measurement."""

from __future__ import annotations

from enum import StrEnum


class ShadowComparisonArm(StrEnum):
    """Exact counterfactual selection arms that run beside the operational selected book."""

    DETERMINISTIC_BASELINE = "DETERMINISTIC_BASELINE"
    ELIGIBLE_NOT_SELECTED = "ELIGIBLE_NOT_SELECTED"


LLM_SELECTED_COHORT = "LLM_SELECTED"
SHADOW_COMPARISON_ARMS: tuple[ShadowComparisonArm, ...] = tuple(ShadowComparisonArm)

# 운영 book 의 선택 출처. 이 어휘가 KR/US 공통 SSOT 다(승인 manifest·claim 계보·거래 원장이 같은
# 문자열을 쓰고, 출처가 다른 거래는 성과 측정에서 절대 섞이지 않는다).
#
# * ``LLM_SELECTED`` — 모델이 exact 선택을 냈다(KR 은 2026-09-14 장전 LLM 선정 제거로 과거 기록만).
# * ``DETERMINISTIC_FALLBACK`` — DK-18 S5-③④: LLM 이 선택을 못 냈을 때 결정론 baseline 이 대신 뽑은
#   선택(KR 은 상한 5·종목당 1 규칙의 과거 기록, US 는 현행 어휘).
# * ``DETERMINISTIC_RULE`` — KR 정식 경로: 장전 LLM 없이 스캔 후보의 자체 순위(candidate rank)로 적격
#   시나리오 **전부**를 선정한다. fallback 이 아니므로 별도 어휘로 구분하고, 규칙 revision 은 manifest 의
#   ``selection_rule`` 이 소유한다(같은 출처라도 규칙이 바뀌면 코호트가 갈린다).
SELECTION_SOURCE_LLM = LLM_SELECTED_COHORT
SELECTION_SOURCE_DETERMINISTIC = "DETERMINISTIC_FALLBACK"
SELECTION_SOURCE_DETERMINISTIC_RULE = "DETERMINISTIC_RULE"
SELECTION_SOURCES: frozenset[str] = frozenset(
    {SELECTION_SOURCE_LLM, SELECTION_SOURCE_DETERMINISTIC, SELECTION_SOURCE_DETERMINISTIC_RULE}
)

# 그 manifest 에 대해 LLM 이 실제로 무엇을 했는가(표시·측정용 정직 축).
LLM_STATUS_SELECTED = "SELECTED"  # 호출됐고 exact 선택을 냈다
LLM_STATUS_WAIT = "WAIT"  # 호출됐고 응답했으나 진입 선택 0(WAIT/RISK_OFF/MANAGE_ONLY)
LLM_STATUS_NOT_CALLED = "NOT_CALLED"  # 호출 자체가 없었다(심사 대상 0 또는 결정론 정식 경로)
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
    "SELECTION_SOURCE_DETERMINISTIC_RULE",
    "SELECTION_SOURCE_LLM",
    "SHADOW_COMPARISON_ARMS",
    "ShadowComparisonArm",
    "shadow_comparison_arm",
    "shadow_comparison_arm_slug",
]
