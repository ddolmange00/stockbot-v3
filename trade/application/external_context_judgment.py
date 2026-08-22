"""Evidence-bound LLM judgment for a decision feature bundle."""

from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Any

from trade.application.decision_feature_bundle import (
    DecisionEligibility,
    DecisionFeatureBundle,
    evaluate_eligibility,
)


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


@dataclass(frozen=True)
class AppliedExternalContext:
    bundle_id: str
    score_without_llm: float | None
    score_with_llm: float | None
    judgment: ExternalContextJudgment
    decision_eligibility: DecisionEligibility


def _abstain(reason: str) -> ExternalContextJudgment:
    return ExternalContextJudgment("", 0.0, 0.0, (), "", (), True, reason)


def validate_external_context_judgment(
    raw: Mapping[str, Any],
    *,
    allowed_evidence: set[str],
    max_abs_delta: float,
) -> ExternalContextJudgment:
    evidence_raw = raw.get("evidence_ids")
    invalidations_raw = raw.get("invalidations")
    if not isinstance(evidence_raw, (list, tuple)) or not isinstance(
        invalidations_raw, (list, tuple)
    ):
        return _abstain("INVALID_ARRAY_FIELD")
    evidence = tuple(str(value).strip() for value in evidence_raw if str(value).strip())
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
    limit = max(0.0, float(max_abs_delta))
    score_delta = max(-limit, min(limit, score_delta))
    return ExternalContextJudgment(
        thesis=str(raw.get("thesis") or "").strip(),
        score_delta=score_delta,
        confidence=confidence,
        evidence_ids=evidence,
        counter_case=counter_case,
        invalidations=tuple(str(value).strip() for value in invalidations_raw if str(value).strip()),
        abstain=bool(raw.get("abstain")),
        reason="MODEL_ABSTAIN" if raw.get("abstain") else None,
    )


def apply_llm_judgment(
    bundle: DecisionFeatureBundle,
    judgment: ExternalContextJudgment,
) -> AppliedExternalContext:
    before = bundle.aggregate_score
    after = before
    if before is not None and not judgment.abstain:
        after = max(0.0, min(100.0, before + judgment.score_delta))
    # The LLM may adjust an already usable descriptive score but never bundle quality or authority.
    return AppliedExternalContext(
        bundle_id=bundle.bundle_id,
        score_without_llm=before,
        score_with_llm=after,
        judgment=judgment,
        decision_eligibility=evaluate_eligibility(bundle),
    )


__all__ = [
    "AppliedExternalContext",
    "ExternalContextJudgment",
    "apply_llm_judgment",
    "validate_external_context_judgment",
]
