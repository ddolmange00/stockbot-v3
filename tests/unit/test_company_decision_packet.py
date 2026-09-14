from __future__ import annotations

import json
from decimal import Decimal

from stockbot.analysis.analyze_symbol import build_full_analysis_view
from stockbot.analysis.company_decision_packet import build_company_decision_packet
from stockbot.analysis.llm_prompt_budget import prompt_budget_receipt
from stockbot.analysis.position_advisor import (
    SYSTEM_PROMPT,
    _with_decision_packet,
    build_position_fact_sheet,
)
from stockbot.analysis.review_external_position import review_manual_position
from stockbot.portfolio.manual_positions import ManualPosition
from tests.unit.test_company_research_advisor import _analysis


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
    prompt = json.dumps(projected.facts, ensure_ascii=False)
    budget = prompt_budget_receipt(
        [{"content": SYSTEM_PROMPT}, {"content": prompt}],
        num_ctx=8192,
        reserved_output_tokens=1800,
    )
    assert budget["estimated_prompt_tokens"] <= budget["available_prompt_tokens"]
