from __future__ import annotations

from trade.application.decision_feature_bundle import (
    build_decision_feature_bundle,
    evaluate_eligibility,
)


def _policy(authority: str = "SHADOW_DECISION") -> dict:
    return {
        "schema": "external_context_policy.v1",
        "version": "test.v1",
        "authority": authority,
        "groups": {
            "macro": {"weight": 0.5, "mandatory_for_entry": True},
            "flow": {"weight": 0.5, "mandatory_for_entry": True},
        },
        "min_entry_coverage": 1.0,
        "llm_max_abs_delta": 10.0,
        "calibration": {"intercept": -5.0, "slope": 0.1},
    }


def _row(evidence_id: str, score: float, *, at: str = "2026-08-20T23:59:00Z") -> dict:
    return {
        "evidence_id": evidence_id,
        "received_at_utc": at,
        "score": score,
        "confidence": 1.0,
    }


def test_bundle_rejects_evidence_received_after_cutoff() -> None:
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"flow": [_row("future", 0.8, at="2026-08-21T00:00:01Z")]},
        policy=_policy(),
    )

    assert bundle.features["flow"].score is None
    assert bundle.quality_status == "INSUFFICIENT_COVERAGE"
    assert "EVIDENCE_AFTER_CUTOFF" in bundle.features["flow"].reason_codes


def test_shadow_bundle_is_usable_but_cannot_enter() -> None:
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"macro": [_row("m1", 0.2)], "flow": [_row("f1", 0.4)]},
        policy=_policy(),
    )
    eligibility = evaluate_eligibility(bundle)
    assert eligibility.scan is True
    assert eligibility.rank is True
    assert eligibility.entry is False
    assert "AUTHORITY_SHADOW_DECISION" in eligibility.reason_codes


def test_bundle_id_and_score_are_deterministic() -> None:
    kwargs = {
        "symbol": "005930",
        "market": "KR",
        "pit_cutoff": "2026-08-21T00:00:00Z",
        "sources": {"flow": [_row("f1", 0.4)], "macro": [_row("m1", 0.2)]},
        "policy": _policy(),
    }
    first = build_decision_feature_bundle(**kwargs)
    second = build_decision_feature_bundle(**kwargs)
    assert first.bundle_id == second.bundle_id
    assert first.to_dict() == second.to_dict()
    assert first.aggregate_score == 65.0
