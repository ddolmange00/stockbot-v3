from __future__ import annotations

from trade.application.decision_feature_bundle import build_decision_feature_bundle
from trade.application.external_context_judgment import (
    apply_llm_judgment,
    validate_external_context_judgment,
)


def _bundle(*, with_flow: bool = True):
    groups = {"flow": {"weight": 1.0, "mandatory_for_entry": True}}
    sources = {
        "flow": [{
            "evidence_id": "KIS:005930:20260820",
            "received_at_utc": "2026-08-20T06:30:00Z",
            "score": 0.4,
            "confidence": 0.8,
        }]
    } if with_flow else {}
    return build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources=sources,
        policy={
            "schema": "external_context_policy.v1",
            "version": "test.v1",
            "authority": "SHADOW_DECISION",
            "groups": groups,
            "min_entry_coverage": 1.0,
            "llm_max_abs_delta": 10.0,
        },
    )


def test_unknown_evidence_forces_abstain_instead_of_clamping_into_score() -> None:
    out = validate_external_context_judgment(
        {
            "thesis": "강한 매수",
            "score_delta": 99,
            "confidence": 0.9,
            "evidence_ids": ["invented-id"],
            "counter_case": "없음",
            "invalidations": [],
            "abstain": False,
        },
        allowed_evidence={"KIS:005930:20260820"},
        max_abs_delta=10.0,
    )
    assert out.abstain is True
    assert out.score_delta == 0.0
    assert out.reason == "UNKNOWN_EVIDENCE_ID"


def test_llm_cannot_raise_missing_bundle_into_entry_eligibility() -> None:
    judgment = validate_external_context_judgment(
        {
            "thesis": "관찰",
            "score_delta": 10,
            "confidence": 0.7,
            "evidence_ids": [],
            "counter_case": "수급 반전",
            "invalidations": ["다음 세션"],
            "abstain": False,
        },
        allowed_evidence=set(),
        max_abs_delta=10,
    )
    out = apply_llm_judgment(_bundle(with_flow=False), judgment)
    assert out.decision_eligibility.entry is False
    assert out.score_without_llm is None
    assert out.score_with_llm is None


def test_valid_delta_is_clamped_but_shadow_authority_remains() -> None:
    bundle = _bundle()
    judgment = validate_external_context_judgment(
        {
            "thesis": "수급 우호",
            "score_delta": 99,
            "confidence": 0.7,
            "evidence_ids": ["KIS:005930:20260820"],
            "counter_case": "외인 수급 반전",
            "invalidations": ["5일 누적 음전"],
            "abstain": False,
        },
        allowed_evidence={"KIS:005930:20260820"},
        max_abs_delta=10,
    )
    out = apply_llm_judgment(bundle, judgment)
    assert judgment.score_delta == 10
    assert out.score_with_llm == 80.0
    assert out.decision_eligibility.entry is False
