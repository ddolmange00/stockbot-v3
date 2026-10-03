from __future__ import annotations

import json
from copy import deepcopy
from dataclasses import replace
from datetime import datetime

import pytest

from stockbot.analysis.company_candidate_review import (
    _hash,
    build_company_candidate_review,
    valid_company_candidate_review,
)
from stockbot.analysis.company_decision_packet import build_company_decision_packet
from stockbot.analysis.company_research_advisor import (
    build_company_research_facts,
    cached_company_macro_review,
    generate_company_research_advice,
)
from stockbot.scenario.scenario_matcher import build_scenario_match_set
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.shared.contracts.company_analysis import MarketSnapshot, parse_company_analysis
from stockbot.surface.dashboard.app import _company_research_context
from stockbot.surface.surface_export import build_candidates_section
from tests.unit.test_company_research_advisor import _analysis, _valid_output
from tests.unit.test_instrument_workspace import _completed_input_fixture
from tests.unit.test_scenario_matcher import _candidate


def retained_candidate_case():
    fixture, _, raw, _, _ = _completed_input_fixture()
    base = _analysis()
    snapshot = MarketSnapshot.from_dict(fixture["quick"]["market_snapshot"])
    # Build a minimal, valid original company document using the real completed-bar
    # receipt. Unrelated old technical/evidence pins must not survive this fixture.
    pins = (snapshot.bar_revision, snapshot.daily_basis.source_bar_revision,
        snapshot.daily_basis.revision, snapshot.daily_basis.calendar_revision,
        snapshot.candidate_source.input_revision, snapshot.candidate_source.candidate_id,
        snapshot.candidate_source.scan_run_id)
    evidence = replace(base.evidence, pit_cutoff=raw.as_of,
        sections=tuple(replace(section, member_revisions=tuple(dict.fromkeys((*section.member_revisions, *pins))))
            if section.section in {"price_bars", "price_supply"} else section for section in base.evidence.sections))
    analysis = replace(base, pit_cutoff=raw.as_of, evidence=evidence,
        market_snapshot=snapshot, technicals=None, reprocessing=None)
    analysis = parse_company_analysis(analysis.to_dict())
    item = _candidate(key_levels=KeyLevels(support=90., support_zone_lo=88.,
        support_zone_hi=92., support_zone_count=2, resistance=110., prior_high=120., prior_low=80.),
        playbooks=("SWING_BREAKOUT", "SWING_PULLBACK_BUY"))
    item = replace(item, candidate_evidence=replace(item.candidate_evidence,
        pit_cutoff=raw.as_of, bar_revision=raw.bar_set_id))
    match = build_scenario_match_set(item, expires_at="2026-07-31T00:00:00Z", strategy_revision="git:test")
    item = replace(item, scenario_match_set=match)
    section = build_candidates_section({"created_at_utc": raw.as_of,
        "expires_at": "2026-07-31T00:00:00Z", "candidates": [item.to_dict()]},
        "candidate-original.json", now=datetime.fromisoformat(raw.as_of))
    context = _company_research_context({"candidates": section}, "005930", "KR")
    context["macro_inputs"] = {"schema": "company_macro_inputs.v1", "pit_cutoff": raw.as_of,
        "status": "NOT_READY", "reason": "MACRO_LEDGER_MISSING", "events": []}
    return analysis, context, match


def candidate_research_output(_model, _facts):
    return _valid_output()


def test_actual_matcher_surface_and_original_company_receipt_preserve_all_conditions():
    analysis, context, match = retained_candidate_case()
    assert context["candidate_context"] is None
    before = deepcopy(context)
    out = build_company_candidate_review(analysis, context["candidate_inputs"])
    assert out["status"] == "RECORDED_SCENARIO_CONDITIONS", out
    assert out["coverage"] == {"supplied_rows": 1, "exact_rows": 1, "shown_outcomes": 2}
    assert [row["scenario"] for row in out["outcomes"]] == [row.to_dict() for row in match.outcomes]
    assert out["outcomes"][0]["price_distance_pct"] == pytest.approx(10.)
    assert out["authority"] == "OBSERVATION_ONLY_NOT_SELECTION_OR_ENTRY" and out["trade_weight"] == 0
    assert all(row["confirmation_evaluation"] == "NOT_EVALUATED_RUNTIME_OWNED" for row in out["outcomes"])
    assert context == before
    assert valid_company_candidate_review(out, analysis_sha256=_hash(analysis.to_dict()), market="KR", symbol="005930")
    changed = deepcopy(out)
    changed["outcomes"][0]["price_distance_pct"] = 0.
    assert not valid_company_candidate_review(changed, analysis_sha256=_hash(analysis.to_dict()), market="KR", symbol="005930")


@pytest.mark.parametrize(("fault", "reason"), [
    ("different_candidate", "EXACT_CANDIDATE_NOT_IN_CAPTURED_SNAPSHOT"),
    ("duplicate", "EXACT_CANDIDATE_AMBIGUOUS"),
    ("bar", "CANDIDATE_ORIGINAL_BAR_INPUT_MISMATCH"),
    ("pit", "CANDIDATE_ORIGINAL_CUTOFF_MISMATCH"),
    ("price", "CANDIDATE_ORIGINAL_PRICE_MISMATCH"),
    ("unknown_clock", "CANDIDATE_SOURCE_CLOCK_UNKNOWN"),
    ("future", "CANDIDATE_SOURCE_AFTER_ANALYSIS_CUTOFF"),
    ("before", "CANDIDATE_SOURCE_BEFORE_CANDIDATE_CUTOFF"),
    ("broken", "SCENARIO_MATCH_NOT_VALID"),
    ("unavailable", "CANDIDATE_SOURCE_NOT_CAPTURED"),
])
def test_source_mismatch_is_held_without_other_scan_or_current_price_fallback(fault, reason):
    analysis, context, _ = retained_candidate_case()
    source = context["candidate_inputs"]
    row = source["rows"][0]
    if fault == "different_candidate":
        row["candidate_id"] = "new-scan:005930"
    elif fault == "duplicate":
        source["rows"].append(deepcopy(row))
    elif fault == "bar":
        row["bar_revision"] = "other-bars"
    elif fault == "pit":
        row["scan_price_as_of"] = "2026-07-30T00:59:00Z"
    elif fault == "price":
        row["scan_price"] = 999.
    elif fault == "unknown_clock":
        source["created_at_utc"] = None
    elif fault == "future":
        source["created_at_utc"] = "2026-07-30T01:00:01Z"
    elif fault == "before":
        source["created_at_utc"] = "2026-07-30T00:59:59Z"
    elif fault == "broken":
        row["scenario_match_status"] = "BROKEN"
    elif fault == "unavailable":
        source.update(status="NOT_CAPTURED", reason=None)
    out = build_company_candidate_review(analysis, source)
    assert (out["status"], out["reason"], out["outcomes"]) == ("HELD", reason, [])


def test_packet_and_saved_research_keep_raw_originals_while_prompt_uses_hashed_reference(tmp_path):
    analysis, context, _ = retained_candidate_case()
    facts = build_company_research_facts(analysis, context=context)
    prompt = facts["company_macro_context"]["candidate_review"]
    assert "source_inputs" not in prompt
    packet = build_company_decision_packet(analysis, context=context, company_facts=facts)
    original = packet["macro_review"]["candidate_review"]
    assert prompt["source_input_reference"]["source_input_sha256"] == original["source_input_sha256"]
    advice, _ = generate_company_research_advice(analysis, context=context,
        state_dir=tmp_path / "state", knowledge_root=tmp_path / "knowledge", generate_fn=candidate_research_output)
    assert advice["macro_review"]["candidate_review"] == original
    assert cached_company_macro_review(advice)[1] == "CAPTURED_RESEARCH_INPUT"
    # Re-signing the container cannot make a wrong candidate calculation valid.
    corrupt = deepcopy(advice)
    corrupt["macro_review"]["candidate_review"]["outcomes"][0]["price_distance_pct"] = 0.
    corrupt["research_basis_receipt"]["macro_review_sha256"] = _hash(corrupt["macro_review"])
    corrupt["research_basis_fingerprint"] = _hash(corrupt["research_basis_receipt"])
    assert cached_company_macro_review(corrupt)[1] == "NOT_READY_CANDIDATE_REVIEW_MISMATCH"
    assert json.dumps(original, allow_nan=False)


def test_expired_and_original_rejected_hypotheses_keep_predicates_and_no_price_distance():
    analysis, context, match = retained_candidate_case()
    later = "2026-07-31T00:00:00Z"
    expired = replace(analysis, pit_cutoff=later, evidence=replace(analysis.evidence, pit_cutoff=later))
    review = build_company_candidate_review(expired, context["candidate_inputs"])
    assert all(row["reason"] == "SCENARIO_EXPIRED_AT_ANALYSIS_CUTOFF" and row["price_distance_pct"] is None
        for row in review["outcomes"])
    assert [row["scenario"] for row in review["outcomes"]] == [row.to_dict() for row in match.outcomes]
    inputs = deepcopy(context["candidate_inputs"])
    outcome = inputs["rows"][0]["scenario_match_set"]["outcomes"][0]
    outcome.update(status="REJECTED", rejection_reason="SOURCE_REQUIRED_CAPABILITY_MISSING")
    held = build_company_candidate_review(analysis, inputs)["outcomes"][0]
    assert (held["status"], held["reason"], held["price_distance_pct"]) == (
        "HELD", "SCENARIO_REJECTED_BY_PRODUCER", None)
    assert held["scenario"]["rejection_reason"] == "SOURCE_REQUIRED_CAPABILITY_MISSING"


def test_old_identity_only_pin_never_invents_the_original_candidate_input():
    analysis, context, _ = retained_candidate_case()
    old_pin = replace(analysis.market_snapshot.candidate_source,
        schema_version="candidate_analysis_source.v1", input_document=None)
    old = replace(analysis, market_snapshot=replace(analysis.market_snapshot, candidate_source=old_pin))
    review = build_company_candidate_review(old, context["candidate_inputs"])
    assert review["status"] == "HELD"
    assert review["reason"] == "ORIGINAL_CANDIDATE_INPUT_DOCUMENT_NOT_PRESERVED"
    assert review["outcomes"] == []
    assert "input_document" not in review["source_inputs"]["company_document"]["market_snapshot"]["candidate_source"]
