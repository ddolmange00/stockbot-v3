"""LLM selection experiment arm identities shared by runtime and measurement."""

from __future__ import annotations

from enum import StrEnum


class ShadowComparisonArm(StrEnum):
    """Exact counterfactual selection arms that run beside the LLM-selected book."""

    DETERMINISTIC_BASELINE = "DETERMINISTIC_BASELINE"
    ELIGIBLE_NOT_SELECTED = "ELIGIBLE_NOT_SELECTED"


LLM_SELECTED_COHORT = "LLM_SELECTED"
SHADOW_COMPARISON_ARMS: tuple[ShadowComparisonArm, ...] = tuple(ShadowComparisonArm)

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
    "SHADOW_COMPARISON_ARMS",
    "ShadowComparisonArm",
    "shadow_comparison_arm",
    "shadow_comparison_arm_slug",
]
