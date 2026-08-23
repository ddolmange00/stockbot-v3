from __future__ import annotations

from trade.application.decision_feature_bundle import build_decision_feature_bundle
from trade.application.external_context_judgment import (
    apply_llm_judgment,
    validate_external_context_judgment,
)

_EVIDENCE_ID = "KIS:005930:20260820"


def _policy(authority: str = "SHADOW_DECISION") -> dict:
    return {
        "schema": "external_context_policy.v1",
        "version": "test.v1",
        "authority": authority,
        "groups": {"flow": {"weight": 1.0, "mandatory_for_entry": True}},
        "min_entry_coverage": 1.0,
        "llm_max_abs_delta": 10.0,
    }


def _bundle(*, with_flow: bool = True, authority: str = "SHADOW_DECISION"):
    sources = {
        "flow": [{
            "evidence_id": _EVIDENCE_ID,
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
        policy=_policy(authority),
    )


def _raw(**overrides) -> dict:
    payload = {
        "thesis": "수급 우호",
        "score_delta": 5.0,
        "confidence": 0.7,
        "evidence_ids": [_EVIDENCE_ID],
        "counter_case": "외인 수급 반전",
        "invalidations": ["5일 누적 음전"],
        "abstain": False,
    }
    payload.update(overrides)
    return payload


def test_unknown_evidence_forces_abstain_instead_of_clamping_into_score() -> None:
    out = validate_external_context_judgment(
        _raw(thesis="강한 매수", score_delta=99, confidence=0.9, evidence_ids=["invented-id"]),
        allowed_evidence={_EVIDENCE_ID},
        policy=_policy(),
    )
    assert out.abstain is True
    assert out.score_delta == 0.0
    assert out.reason == "UNKNOWN_EVIDENCE_ID"


def test_judgment_without_evidence_abstains() -> None:
    out = validate_external_context_judgment(
        _raw(evidence_ids=[]),
        allowed_evidence={_EVIDENCE_ID},
        policy=_policy(),
    )
    assert out.abstain is True
    assert out.reason == "EVIDENCE_REQUIRED"
    assert out.score_delta == 0.0


def test_evidence_free_judgment_cannot_move_the_score() -> None:
    bundle = _bundle()
    out = apply_llm_judgment(
        bundle,
        validate_external_context_judgment(
            _raw(score_delta=10, evidence_ids=[]),
            allowed_evidence={_EVIDENCE_ID},
            policy=_policy(),
        ),
        policy=_policy(),
    )
    assert out.applied_score_delta == 0.0
    assert out.score_with_llm == out.score_without_llm == bundle.aggregate_score


def test_clamped_delta_is_reported_not_silently_absorbed() -> None:
    out = validate_external_context_judgment(
        _raw(score_delta=99), allowed_evidence={_EVIDENCE_ID}, policy=_policy()
    )
    assert out.score_delta == 10.0
    assert out.clamped is True

    within_limit = validate_external_context_judgment(
        _raw(score_delta=-4.0), allowed_evidence={_EVIDENCE_ID}, policy=_policy()
    )
    assert within_limit.score_delta == -4.0
    assert within_limit.clamped is False


def test_delta_limit_is_bound_to_the_policy_not_the_caller() -> None:
    strict = _policy()
    strict["llm_max_abs_delta"] = 2.0
    judgment = validate_external_context_judgment(
        _raw(score_delta=9.0), allowed_evidence={_EVIDENCE_ID}, policy=strict
    )
    assert judgment.score_delta == 2.0

    # A judgment built under a loose limit is still re-clamped by the applying policy.
    loose = validate_external_context_judgment(
        _raw(score_delta=9.0), allowed_evidence={_EVIDENCE_ID}, policy=_policy()
    )
    assert loose.score_delta == 9.0
    out = apply_llm_judgment(_bundle(), loose, policy=strict)
    assert out.applied_score_delta == 2.0
    assert out.score_with_llm == out.score_without_llm + 2.0


def test_llm_delta_moves_the_score_but_never_the_entry_authority() -> None:
    """Mutation check: entry eligibility tracks bundle authority only, while the same judgments
    do move the descriptive score. Asserting ``entry is False`` alone would pass even if the LLM
    could grant entry, because a SHADOW bundle is never entry-eligible for any input."""
    deltas = {}
    entries = {}
    for authority in ("SHADOW_DECISION", "PAPER_DECISION"):
        bundle = _bundle(authority=authority)
        for label, raw in (
            ("up", _raw(score_delta=10)),
            ("down", _raw(score_delta=-10)),
            ("abstain", _raw(score_delta=10, abstain=True)),
        ):
            out = apply_llm_judgment(
                bundle,
                validate_external_context_judgment(
                    raw, allowed_evidence={_EVIDENCE_ID}, policy=_policy(authority)
                ),
                policy=_policy(authority),
            )
            deltas[(authority, label)] = out.score_with_llm - out.score_without_llm
            entries[(authority, label)] = out.decision_eligibility.entry

    assert deltas[("SHADOW_DECISION", "up")] == 10.0
    assert deltas[("SHADOW_DECISION", "down")] == -10.0
    assert deltas[("SHADOW_DECISION", "abstain")] == 0.0
    # Entry flag is invariant to every judgment mutation and flips only with authority.
    assert {entries[("SHADOW_DECISION", label)] for label in ("up", "down", "abstain")} == {False}
    assert {entries[("PAPER_DECISION", label)] for label in ("up", "down", "abstain")} == {True}


def test_llm_cannot_raise_missing_bundle_into_entry_eligibility() -> None:
    """An unusable PAPER bundle stays entry-ineligible even though the same authority with usable
    evidence is eligible (see the mutation test above)."""
    judgment = validate_external_context_judgment(
        _raw(score_delta=10, evidence_ids=[_EVIDENCE_ID]),
        allowed_evidence={_EVIDENCE_ID},
        policy=_policy("PAPER_DECISION"),
    )
    out = apply_llm_judgment(
        _bundle(with_flow=False, authority="PAPER_DECISION"),
        judgment,
        policy=_policy("PAPER_DECISION"),
    )
    assert out.decision_eligibility.entry is False
    assert "INSUFFICIENT_COVERAGE" in out.decision_eligibility.reason_codes
    assert out.score_without_llm is None
    assert out.score_with_llm is None
    assert out.applied_score_delta == 0.0
