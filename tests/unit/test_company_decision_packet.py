from __future__ import annotations

import json
from copy import deepcopy
from decimal import Decimal

import pytest

from stockbot.analysis.analyze_symbol import build_full_analysis_view
from stockbot.analysis.company_decision_packet import (
    build_company_decision_packet,
    validate_company_decision_packet,
)
from stockbot.analysis.company_research_advisor import build_company_research_facts
from stockbot.analysis.llm_prompt_budget import (
    TABULAR_JSON_READER_INSTRUCTION,
    compact_llm_json,
    expand_tabular_json,
    prompt_budget_receipt,
)
from stockbot.analysis.position_advisor import (
    SYSTEM_PROMPT,
    _with_decision_packet,
    build_position_fact_sheet,
)
from stockbot.analysis.review_external_position import review_manual_position
from stockbot.portfolio.manual_positions import ManualPosition
from tests.unit.test_company_research_advisor import _analysis
from tests.unit.test_sec_research import _dimension_analysis


def test_packet_pins_exact_analysis_and_accounts_for_bounded_rows() -> None:
    analysis = _analysis()
    packet = build_company_decision_packet(analysis)

    assert packet["packet_id"].startswith("CDP-")
    assert packet["analysis_lineage"]["analysis_id"] == analysis.analysis_id
    assert packet["company_facts"]["horizon_decision_scores"]["analysis_id"] == analysis.analysis_id
    assert packet["authority"]["cross_horizon_total_score"] is False
    assert packet["coverage_receipt"]["silent_omission_allowed"] is False
    sections = {row["section"]: row for row in packet["coverage_receipt"]["sections"]}
    assert sections["financial_periods"]["source_count"] == len(analysis.financial_periods)
    assert sections["filing_intelligence"]["source_count"] == sum(
        len(row.findings) for row in analysis.disclosures
    )
    assert packet["prompt_budget"]["company_facts_bytes"] == len(json.dumps(
        packet["company_facts"], ensure_ascii=False, sort_keys=True, separators=(",", ":"),
    ).encode("utf-8"))


def test_packet_id_changes_with_live_price_overlay() -> None:
    analysis = _analysis()
    first = build_company_decision_packet(analysis, context={
        "price_receipt": {"value": 100.0, "stale": False, "session": "REGULAR"},
    })
    second = build_company_decision_packet(analysis, context={
        "price_receipt": {"value": 80.0, "stale": False, "session": "NXT_CLOSE"},
    })

    assert first["packet_id"] != second["packet_id"]


@pytest.mark.parametrize("tamper", [None, "source", "fact", "authority", "id", "context"])
def test_packet_consumer_rebuilds_exact_source_and_context_before_use(tamper):
    analysis = _analysis()
    context = {"price_receipt": {"value": 70_000, "as_of": analysis.pit_cutoff}}
    packet = build_company_decision_packet(analysis, context=context)
    if tamper == "source":
        packet["analysis_lineage"]["revision"] = "another-version"
    elif tamper == "fact":
        packet["company_facts"]["identity"]["name"] = "another-company"
    elif tamper == "authority":
        packet["authority"]["may_place_order"] = True
    elif tamper == "id":
        packet["packet_id"] = "CDP-different"
    elif tamper == "context":
        context["price_receipt"]["value"] = 70_001
    if tamper is None:
        assert validate_company_decision_packet(packet, analysis, context=context) == packet
    else:
        with pytest.raises(ValueError, match="exact analysis/context"):
            validate_company_decision_packet(packet, analysis, context=context)


@pytest.mark.parametrize("tamper", ["analysis_id", "input", "ttm"])
def test_packet_rejects_a_comparison_from_other_or_modified_inputs(tamper):
    analysis = _analysis()
    facts = deepcopy(build_company_research_facts(analysis))
    comparison = facts["financial_comparison"]
    if tamper == "analysis_id":
        comparison["analysis_id"] = "different-analysis"
    elif tamper == "input":
        comparison["input_receipts"][0]["values"]["revenue"] = 0
    else:
        comparison["groups"][0]["ttm"]["revenue"]["value"] = 0
    with pytest.raises(ValueError, match="complete immutable"):
        build_company_decision_packet(analysis, company_facts=facts)


def test_packet_does_not_claim_comparison_input_coverage_when_old_facts_lack_it():
    analysis = _analysis()
    facts = build_company_research_facts(analysis)
    del facts["financial_comparison"]
    packet = build_company_decision_packet(analysis, company_facts=facts)
    section = next(row for row in packet["coverage_receipt"]["sections"]
                   if row["section"] == "financial_comparison")
    assert section["included_count"] == 0 and section["omitted_count"] == len(analysis.financial_periods)


@pytest.mark.parametrize("tamper", [None, "value", "hash", "period", "source", "record", "revision", "missing_proof", "title"])
def test_packet_checks_dimension_source_evidence_against_the_pinned_analysis(tamper):
    analysis = _dimension_analysis()
    facts = build_company_research_facts(analysis)
    component = facts["official_us_research"]["components"][0]
    record = component["records"][0]
    if tamper == "value":
        next(metric for metric in record["metrics"] if metric["key"] == "value")["value"] += 1
    elif tamper == "hash":
        record["xbrl_evidence"]["document_sha256"] = "a" * 64
    elif tamper == "period":
        record["xbrl_evidence"]["period_start"] = "2025-01-01"
    elif tamper == "source":
        record["source_url"] = "https://www.sec.gov/wrong"
    elif tamper == "record":
        record["record_id"] = "foreign-record"
    elif tamper == "revision":
        component["revision"] = "foreign-revision"
    elif tamper == "missing_proof":
        record.pop("xbrl_evidence")
    elif tamper == "title":
        record["title"] = "unverified currency exposure"
    if tamper is None:
        packet = build_company_decision_packet(analysis, company_facts=facts)
        assert packet["company_facts"]["official_us_research"]["components"][0]["records"][0] == record
    else:
        with pytest.raises(ValueError, match="immutable analysis inputs"):
            build_company_decision_packet(analysis, company_facts=facts)


def test_position_llm_uses_packet_projection_without_duplicate_company_sections() -> None:
    analysis = _analysis()
    context = {"price_receipt": {
        "value": 70_100.0, "stale": False, "session": "REGULAR",
        "as_of": "2026-08-13T00:00:00+00:00",
    }}
    packet = build_company_decision_packet(analysis, context=context)
    position = ManualPosition(
        symbol="005930", market="KR", avg_entry=Decimal("75000"),
        quantity=Decimal("10"), stop=None, target=None, note=None,
        updated_at="2026-08-13T09:00:00+09:00",
        capital_base=Decimal("2000000"), available_cash=Decimal("500000"),
    )
    review = review_manual_position(
        position, current_price=Decimal("70100"),
        price_as_of="2026-08-13T00:00:00+00:00", price_source="test",
    )
    original = build_position_fact_sheet(
        position, review, analysis=build_full_analysis_view(analysis).to_dict(),
        context=context,
    )
    projected = _with_decision_packet(original, packet)

    assert "최근_실적" not in projected.facts
    shared = projected.facts["공통_기업판단_패킷"]
    assert shared["packet_id"] == packet["packet_id"]
    assert shared["company_facts"]["filing_intelligence"]
    assert shared["company_facts"]["horizon_decision_scores"]["aggregation_rule"] == (
        "NO_CROSS_HORIZON_OVERALL_SCORE"
    )
    # The actual adviser uses lossless column packing; verbose JSON is not its transport.
    prompt = compact_llm_json(projected.facts)
    assert expand_tabular_json(json.loads(prompt)) == projected.facts
    budget = prompt_budget_receipt(
        [{"content": SYSTEM_PROMPT}, {"content": prompt + TABULAR_JSON_READER_INSTRUCTION}],
        num_ctx=8192,
        reserved_output_tokens=1800,
    )
    assert budget["estimated_prompt_tokens"] <= budget["available_prompt_tokens"]
