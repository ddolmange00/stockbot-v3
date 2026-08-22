from __future__ import annotations

from trade.application.decision_feature_bundle import build_decision_feature_bundle
from trade.entry.entry_decider import (
    decide_external_context_entry,
    evaluate_exit_with_external_context,
)


def _bundle(authority: str = "SHADOW_DECISION"):
    return build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={
            "flow": [{
                "evidence_id": "flow-1",
                "received_at_utc": "2026-08-20T06:30:00Z",
                "score": 0.4,
                "confidence": 1.0,
            }],
        },
        policy={
            "schema": "external_context_policy.v1",
            "version": "test.v1",
            "authority": authority,
            "groups": {"flow": {"weight": 1.0, "mandatory_for_entry": True}},
            "min_entry_coverage": 1.0,
            "llm_max_abs_delta": 10.0,
        },
    )


def test_shadow_bundle_records_counterfactual_but_does_not_change_live_entry() -> None:
    out = decide_external_context_entry(_bundle(), mode="live")
    assert out.applied_to_entry is False
    assert out.counterfactual_allowed is True
    assert out.allowed is True


def test_live_bundle_with_failed_invalidation_blocks_new_entry_only() -> None:
    out = decide_external_context_entry(
        _bundle("LIVE_DECISION"), mode="live", invalidated=True
    )
    assert out.allowed is False
    assert "EXTERNAL_CONTEXT_INVALIDATED" in out.reason_codes
    assert evaluate_exit_with_external_context(out, protective_exit=True).allowed is True


def test_bundle_identity_mismatch_fails_closed_only_when_authority_applies() -> None:
    out = decide_external_context_entry(
        _bundle("PAPER_DECISION"),
        mode="paper",
        expected_bundle_id="different",
    )
    assert out.applied_to_entry is True
    assert out.allowed is False
    assert "BUNDLE_IDENTITY_MISMATCH" in out.reason_codes
