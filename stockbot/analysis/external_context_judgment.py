"""Evidence-bound LLM judgment for a decision feature bundle."""

from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Any

from stockbot.analysis.decision_feature_bundle import (
    DecisionEligibility,
    DecisionFeatureBundle,
    evaluate_eligibility,
)
from stockbot.analysis.external_context_policy import validate_external_context_policy


@dataclass(frozen=True)
class ExternalContextJudgment:
    thesis: str
    score_delta: float
    confidence: float
    evidence_ids: tuple[str, ...]
    counter_case: str
    invalidations: tuple[str, ...]
    abstain: bool
    reason: str | None = None
    # True when the model returned a delta outside the policy limit and it was clamped. Exposed so
    # consumers can measure how often the model breaks the contract instead of silently absorbing it.
    clamped: bool = False


@dataclass(frozen=True)
class AppliedExternalContext:
    bundle_id: str
    score_without_llm: float | None
    score_with_llm: float | None
    judgment: ExternalContextJudgment
    decision_eligibility: DecisionEligibility
    # Delta actually applied after the policy limit was re-enforced at application time (0.0 when
    # the judgment abstains or the bundle has no score).
    applied_score_delta: float = 0.0


def _abstain(reason: str) -> ExternalContextJudgment:
    return ExternalContextJudgment("", 0.0, 0.0, (), "", (), True, reason)


def validate_external_context_judgment(
    raw: Mapping[str, Any],
    *,
    allowed_evidence: set[str],
    policy: Mapping[str, Any],
) -> ExternalContextJudgment:
    """Validate a raw model judgment against the bundle evidence and the versioned policy.

    The delta limit is read from ``policy["llm_max_abs_delta"]`` so it can never drift from the
    policy that produced the bundle; passing a caller-chosen limit is not supported.
    """
    limit = max(0.0, float(validate_external_context_policy(policy)["llm_max_abs_delta"]))
    evidence_raw = raw.get("evidence_ids")
    invalidations_raw = raw.get("invalidations")
    if not isinstance(evidence_raw, (list, tuple)) or not isinstance(
        invalidations_raw, (list, tuple)
    ):
        return _abstain("INVALID_ARRAY_FIELD")
    evidence = tuple(str(value).strip() for value in evidence_raw if str(value).strip())
    if not evidence:
        # Evidence-bound contract: a judgment with no cited evidence has nothing to be bound to.
        return _abstain("EVIDENCE_REQUIRED")
    if any(value not in allowed_evidence for value in evidence):
        return _abstain("UNKNOWN_EVIDENCE_ID")
    counter_case = str(raw.get("counter_case") or "").strip()
    if not counter_case:
        return _abstain("COUNTER_CASE_REQUIRED")
    try:
        score_delta = float(raw.get("score_delta"))
        confidence = float(raw.get("confidence"))
    except (TypeError, ValueError):
        return _abstain("INVALID_NUMERIC_FIELD")
    if not math.isfinite(score_delta) or not math.isfinite(confidence) or not 0 <= confidence <= 1:
        return _abstain("INVALID_NUMERIC_FIELD")
    clamped_delta = max(-limit, min(limit, score_delta))
    return ExternalContextJudgment(
        thesis=str(raw.get("thesis") or "").strip(),
        score_delta=clamped_delta,
        confidence=confidence,
        evidence_ids=evidence,
        counter_case=counter_case,
        invalidations=tuple(str(value).strip() for value in invalidations_raw if str(value).strip()),
        abstain=bool(raw.get("abstain")),
        reason="MODEL_ABSTAIN" if raw.get("abstain") else None,
        clamped=clamped_delta != score_delta,
    )


def apply_llm_judgment(
    bundle: DecisionFeatureBundle,
    judgment: ExternalContextJudgment,
    *,
    policy: Mapping[str, Any],
) -> AppliedExternalContext:
    """Apply a judgment to the bundle score under the policy delta limit.

    The limit is re-enforced here so a judgment built outside ``validate_external_context_judgment``
    still cannot exceed the policy bound.
    """
    limit = max(0.0, float(validate_external_context_policy(policy)["llm_max_abs_delta"]))
    before = bundle.aggregate_score
    after = before
    delta = 0.0
    if before is not None and not judgment.abstain:
        delta = max(-limit, min(limit, judgment.score_delta))
        after = max(0.0, min(100.0, before + delta))
    # The LLM may adjust an already usable descriptive score but never bundle quality or authority.
    return AppliedExternalContext(
        bundle_id=bundle.bundle_id,
        score_without_llm=before,
        score_with_llm=after,
        judgment=judgment,
        decision_eligibility=evaluate_eligibility(bundle),
        applied_score_delta=delta,
    )


__all__ = [
    "AppliedExternalContext",
    "ExternalContextJudgment",
    "apply_llm_judgment",
    "validate_external_context_judgment",
]
