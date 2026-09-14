from __future__ import annotations

import pytest

from stockbot.learning.improvement_governance import build_improvement_decision


def _record(*, selection_mode: str = "held_out", caveat: bool = False) -> dict:
    return {
        "label": "KR-improvement",
        "generated_at_utc": "2026-07-21T08:00:00+00:00",
        "selection_mode": selection_mode,
        "f2_caveat_applies": caveat,
        "insufficient_evidence": False,
        "promoted": [{"config_name": "tag:VCP_DETECTED", "promoted": True}],
        "aibrain_trial_contract_hint": [{
            "trial_id": "improve-tag-VCP_DETECTED",
            "start": "2026-07-21T08:00:00+00:00",
            "sample_floor": 30,
            "success_metric": "net lift remains positive",
            "rollback_trigger": "net lift drops below zero",
            "_note": "evidence",
        }],
    }


def test_approve_freezes_bounded_trial_without_applying_strategy_change():
    decision = build_improvement_decision(
        _record(),
        source_file="KR_improvement_2026-07-21.json",
        config_name="tag:VCP_DETECTED",
        action="APPROVE",
        reason="30건 추가 검증 승인",
        edits={},
        decided_at="2026-07-21T09:00:00+00:00",
    )

    assert decision["status"] == "APPROVED_FOR_TRIAL"
    assert decision["applies_strategy_change"] is False
    assert decision["trial_contract"]["sample_floor"] == 30
    assert len(decision["source_sha256"]) == 64


def test_pooled_or_bias_caveated_candidate_cannot_be_approved():
    with pytest.raises(ValueError, match="held_out"):
        build_improvement_decision(
            _record(selection_mode="pooled", caveat=True),
            source_file="KR_improvement_2026-07-21.json",
            config_name="tag:VCP_DETECTED",
            action="APPROVE",
            reason="승인",
            edits={},
            decided_at="2026-07-21T09:00:00+00:00",
        )


def test_edit_cannot_lower_sample_floor_or_add_unknown_fields():
    with pytest.raises(ValueError, match="sample_floor"):
        build_improvement_decision(
            _record(), source_file="x.json", config_name="tag:VCP_DETECTED",
            action="EDIT", reason="표본 축소", edits={"sample_floor": 29},
            decided_at="2026-07-21T09:00:00+00:00",
        )
    with pytest.raises(ValueError, match="unsupported edit"):
        build_improvement_decision(
            _record(), source_file="x.json", config_name="tag:VCP_DETECTED",
            action="EDIT", reason="코드 변경", edits={"strategy_weight": 2.0},
            decided_at="2026-07-21T09:00:00+00:00",
        )


def test_reject_requires_reason_and_never_creates_trial_contract():
    with pytest.raises(ValueError, match="reason"):
        build_improvement_decision(
            _record(), source_file="x.json", config_name="tag:VCP_DETECTED",
            action="REJECT", reason="", edits={},
            decided_at="2026-07-21T09:00:00+00:00",
        )
    decision = build_improvement_decision(
        _record(selection_mode="pooled", caveat=True), source_file="x.json",
        config_name="tag:VCP_DETECTED", action="REJECT", reason="편향 미통제",
        edits={}, decided_at="2026-07-21T09:00:00+00:00",
    )
    assert decision["status"] == "REJECTED"
    assert decision["trial_contract"] is None
