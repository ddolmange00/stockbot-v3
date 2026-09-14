from __future__ import annotations

import pytest

from stockbot.analysis.decision_feature_bundle import (
    build_decision_feature_bundle,
    evaluate_eligibility,
)
from stockbot.analysis.external_context_policy import validate_external_context_policy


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


def test_bundle_id_golden_value_locks_identity_against_silent_schema_drift() -> None:
    """Identity is a canonical hash: any field added to or renamed in the canonical payload moves
    this value. Update it only together with an intentional bundle identity change."""
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"flow": [_row("f1", 0.4)], "macro": [_row("m1", 0.2)]},
        policy=_policy(),
    )
    assert bundle.bundle_id == "dfb_c018fbb103fb0927628dc6ba"


def test_event_time_alone_cannot_satisfy_the_pit_cutoff() -> None:
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={
            "flow": [{
                "evidence_id": "as-of-only",
                "as_of_utc": "2026-08-20T23:00:00Z",
                "score": 0.8,
                "confidence": 1.0,
            }],
        },
        policy=_policy(),
    )

    assert bundle.features["flow"].score is None
    assert bundle.features["flow"].reason_codes == ("RECEIVED_AT_MISSING",)


def test_status_family_and_case_variants_are_rejected() -> None:
    rows = [
        {**_row("s1", 0.8), "status": "UNAVAILABLE_NO_MODEL"},
        {**_row("s2", 0.8), "status": "stale_cache"},
        {**_row("s3", 0.8), "status": "ERROR-TIMEOUT"},
    ]
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"flow": rows},
        policy=_policy(),
    )

    assert bundle.features["flow"].score is None
    assert bundle.features["flow"].reason_codes == ("EVIDENCE_UNUSABLE",)


def test_status_absent_row_is_accepted_by_contract() -> None:
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"flow": [_row("f1", 0.4)]},
        policy=_policy(),
    )

    assert bundle.features["flow"].status == "OBSERVED"
    assert bundle.features["flow"].reason_codes == ()


def test_zero_confidence_row_cannot_fill_coverage() -> None:
    row = {**_row("z1", 0.9), "confidence": 0.0}
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"macro": [_row("m1", 0.2)], "flow": [row]},
        policy=_policy(),
    )

    assert bundle.features["flow"].score is None
    assert bundle.features["flow"].reason_codes == ("CONFIDENCE_ZERO",)
    assert bundle.coverage == 0.5
    assert bundle.quality_status == "INSUFFICIENT_COVERAGE"


def test_as_of_is_normalized_utc_and_ordered_by_instant_not_text() -> None:
    rows = [
        # 2026-08-20T23:30:00+09:00 == 14:30Z is the later instant, but sorts first as text.
        _row("kst", 0.4, at="2026-08-20T23:30:00+09:00"),
        _row("utc", 0.4, at="2026-08-20T09:00:00Z"),
    ]
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"flow": rows},
        policy=_policy(),
    )

    assert bundle.features["flow"].as_of_utc == "2026-08-20T14:30:00+00:00"


def test_extreme_calibration_slope_saturates_instead_of_overflowing() -> None:
    policy = _policy()
    policy["calibration"] = {"intercept": 0.0, "slope": -1e6}
    bundle = build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"macro": [_row("m1", 0.2)], "flow": [_row("f1", 0.4)]},
        policy=policy,
    )

    assert bundle.calibrated_probability == 0.0

    policy["calibration"] = {"intercept": 0.0, "slope": 1e6}
    assert build_decision_feature_bundle(
        symbol="005930",
        market="KR",
        pit_cutoff="2026-08-21T00:00:00Z",
        sources={"macro": [_row("m1", 0.2)], "flow": [_row("f1", 0.4)]},
        policy=policy,
    ).calibrated_probability == 1.0


@pytest.mark.parametrize("version", [None, "", "   ", 1])
def test_policy_version_is_required(version: object) -> None:
    policy = _policy()
    if version is None:
        policy.pop("version")
    else:
        policy["version"] = version
    with pytest.raises(ValueError, match="version"):
        validate_external_context_policy(policy)
