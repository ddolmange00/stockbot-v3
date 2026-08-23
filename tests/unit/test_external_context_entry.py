from __future__ import annotations

import json
from pathlib import Path

from trade.application.decision_feature_bundle import build_decision_feature_bundle
from trade.application.external_context_policy import load_external_context_policy
from trade.entry.entry_decider import (
    decide_external_context_entry,
    evaluate_exit_with_external_context,
)
from trade.observe.providers.linked_ideas import build_linked_ideas

_PROJECT_ROOT = Path(__file__).resolve().parents[2]
_POLICY_PATH = _PROJECT_ROOT / "config" / "external_context_policy.json"
_REGISTRY_PATH = _PROJECT_ROOT / "config" / "linked_asset_registry.json"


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


def test_deployed_policy_file_stays_shadow_only_until_owner_approval() -> None:
    """배포된 config 1줄 편집으로 권한이 승격되면 이 락이 반드시 빨간불이 된다.

    ``authority`` 를 PAPER/LIVE 로 올리거나 LLM 델타 상한·최소 커버리지를 느슨하게 바꾸는 것은
    주문 경계를 바꾸는 정책 변경이라 대표님 승인 사안이다 — 코드 리뷰 없이 통과시키지 않는다.
    """
    policy = load_external_context_policy(_POLICY_PATH)

    assert policy["authority"] == "SHADOW_DECISION"
    assert policy["llm_max_abs_delta"] <= 10.0
    assert policy["min_entry_coverage"] >= 0.75
    assert "not approved" in str(policy.get("note") or "").lower()


def test_deployed_linked_asset_registry_never_activates_without_primary_evidence() -> None:
    registry = json.loads(_REGISTRY_PATH.read_text(encoding="utf-8"))

    assert registry["schema"] == "linked_asset_registry.v1"
    assert registry["relations"]
    for relation in registry["relations"]:
        evidence_url = str(relation.get("evidence_url") or "")
        verified_at = str(relation.get("verified_at") or "")
        if not evidence_url.startswith("https://") or not verified_at:
            assert relation.get("status") != "ACTIVE", relation.get("relation_id")
    for row in build_linked_ideas(registry, series={})["rows"]:
        assert str(row["evidence_url"]).startswith("https://")
        assert row["verified_at"]
