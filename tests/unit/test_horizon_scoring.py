from __future__ import annotations

from dataclasses import replace

from stockbot.analysis.filing_intelligence import (
    FILING_DIGEST_PROMPT_REVISION,
    build_filing_findings,
)
from stockbot.analysis.horizon_scoring import (
    STATUS_INSUFFICIENT_DATA,
    STATUS_SCORED,
    build_horizon_decision_scores,
)
from stockbot.shared.contracts.company_analysis import (
    DerivedMetrics,
    DisclosureFact,
    DrawdownFromHigh,
    FilingDigest,
    FilingFinding,
    InvestorFlowRow,
    InvestorFlowSeries,
    PiotroskiSnapshot,
    TechnicalSnapshot,
    ValuationSnapshot,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from tests.unit.test_company_analysis import _analysis


# The rich analysis the retired investment-sleeve tests built (their module is gone with
# `investment_sleeves.py`; the sleeves are Rust `score_formulas::sleeves` now).
def _rich_analysis():
    base = _analysis()
    annual = replace(
        base.financial_periods[0], revenue_yoy_pct=25.0, gross_margin_pct=40.0,
    )
    tech = TechnicalSnapshot(
        as_of=base.pit_cutoff, price=100.0,
        bar_revision=base.market_snapshot.bar_revision, bar_count=260,
        sma60=80.0, rsi14=40.0,
    )
    valuation = ValuationSnapshot(
        as_of=base.pit_cutoff, price=100.0,
        price_revision=base.market_snapshot.bar_revision,
        fundamentals_revision=annual.source_revision,
        eps=10.0, per=10.0, pbr=1.2, pbr_source="self",
    )
    derived_revision = "derived:sleeve:test"
    derived = DerivedMetrics(
        as_of=base.pit_cutoff, source_revision=derived_revision,
        bar_revision=base.market_snapshot.bar_revision,
        drawdown=DrawdownFromHigh(
            lookback_bars=750, window_start_date="2023-07-01",
            window_end_date="2026-07-29", price=100.0, peak_close=140.0,
            peak_close_date="2025-01-02", peak_high=150.0,
            peak_high_date="2025-01-02", drawdown_from_close_pct=-28.57,
            drawdown_from_high_pct=-33.33,
        ),
        preferred_spread=None, market_cap=None,
        blank_reasons=(("preferred_spread", "not_available"), ("market_cap", "not_available")),
    )
    evidence = replace(
        base.evidence,
        sections=(*base.evidence.sections, SourceEvidence(
            section="derived_metrics", source="test", revision=derived_revision,
            member_revisions=(derived_revision, base.market_snapshot.bar_revision),
            as_of=base.pit_cutoff, health=EvidenceHealth.LIVE,
        )),
    )
    return replace(
        base, evidence=evidence, financial_periods=(annual,), technicals=tech,
        valuation=valuation, derived_metrics=derived,
        piotroski=PiotroskiSnapshot(
            f_score=8, coverage=9, source="test",
            fundamentals_revision=annual.source_revision,
            current_period="2025FY", prior_period="2024FY",
        ),
    )


def _context(*, price: float, trade_value: float = 30_000_000_000.0) -> dict:
    return {
        "price_receipt": {
            "value": price,
            "as_of": "2026-07-30T09:00:00+00:00",
            "source": "quote_poll",
            "status": "VERIFIED",
            "session": "NXT_CLOSE",
            "expected_session": "NXT_CLOSE",
            "stale": False,
        },
        "candidate_context": {
            "trade_value": trade_value,
            "volume": 1_000_000,
            "context_score": 80.0,
        },
    }


def test_three_horizons_are_independent_and_never_roll_up() -> None:
    result = build_horizon_decision_scores(_rich_analysis(), context=_context(price=70_100.0))

    assert set(result["scores"]) == {"INTRADAY", "SWING", "LONG_TERM"}
    assert result["aggregation_rule"] == "NO_CROSS_HORIZON_OVERALL_SCORE"
    assert "overall_score" not in result
    assert result["scores"]["INTRADAY"]["status"] == STATUS_SCORED
    assert result["scores"]["LONG_TERM"]["status"] == STATUS_SCORED


def test_intraday_requires_fresh_quote_liquidity_and_timing() -> None:
    result = build_horizon_decision_scores(_rich_analysis())
    intraday = result["scores"]["INTRADAY"]

    assert intraday["status"] == STATUS_INSUFFICIENT_DATA
    assert intraday["score"] is None and intraday["grade"] is None
    assert "FRESH_SESSION_PRICE_REQUIRED" in intraday["eligibility_gates"]
    assert "INTRADAY_LIQUIDITY_EVIDENCE_REQUIRED" in intraday["eligibility_gates"]


def test_verified_extended_session_crash_caps_short_horizons() -> None:
    analysis = _rich_analysis()
    analysis = replace(
        analysis,
        technicals=replace(analysis.technicals, sma5=68_000.0, sma20=66_000.0),
    )
    result = build_horizon_decision_scores(analysis, context=_context(price=60_000.0))
    intraday = result["scores"]["INTRADAY"]
    swing = result["scores"]["SWING"]

    assert intraday["status"] == STATUS_SCORED
    assert intraday["score"] <= 39.9
    assert swing["status"] == STATUS_SCORED
    assert swing["score"] <= 59.9
    assert any(
        row["reason"] == "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT"
        for row in intraday["caps"]
    )


def test_quote_regular_close_is_the_gap_reference_even_if_analysis_price_matches_tick() -> None:
    analysis = _rich_analysis()
    analysis = replace(
        analysis,
        technicals=replace(analysis.technicals, sma5=68_000.0, sma20=66_000.0),
    )
    context = _context(price=70_100.0)
    context["price_receipt"]["regular_close"] = 80_000.0

    result = build_horizon_decision_scores(analysis, context=context)

    assert result["scores"]["INTRADAY"]["score"] <= 39.9
    assert result["scores"]["SWING"]["score"] <= 59.9


def test_string_prices_from_json_receipt_are_validated_without_losing_gap_guard() -> None:
    analysis = _rich_analysis()
    context = _context(price=70_100.0)
    context["price_receipt"]["value"] = "60,000"
    context["price_receipt"]["regular_close"] = "80,000"

    result = build_horizon_decision_scores(analysis, context=context)

    assert result["scores"]["INTRADAY"]["status"] == STATUS_SCORED
    assert result["scores"]["INTRADAY"]["score"] <= 39.9
    assert any(
        row["reason"] == "VERIFIED_EXTENDED_SESSION_GAP_DOWN_GTE_8PCT"
        for row in result["scores"]["SWING"]["caps"]
    )


def test_non_positive_live_price_never_satisfies_intraday_price_gate() -> None:
    result = build_horizon_decision_scores(_rich_analysis(), context=_context(price=-1.0))

    intraday = result["scores"]["INTRADAY"]
    assert intraday["status"] == STATUS_INSUFFICIENT_DATA
    assert "FRESH_SESSION_PRICE_REQUIRED" in intraday["eligibility_gates"]


def test_negative_per_and_pbr_are_not_rewarded_as_cheap_valuation() -> None:
    analysis = _rich_analysis()
    analysis = replace(analysis, valuation=replace(analysis.valuation, per=-5.0, pbr=-1.0))

    result = build_horizon_decision_scores(analysis)

    valuation = result["scores"]["LONG_TERM"]["axes"]["valuation"]
    assert valuation["score"] == 10.0


def test_low_coverage_piotroski_is_missing_evidence_not_a_perfect_score() -> None:
    analysis = _rich_analysis()
    annual = replace(
        analysis.financial_periods[0], free_cash_flow=None, roa_pct=None,
        operating_cash_flow=None,
    )
    piotroski = replace(
        analysis.piotroski, f_score=1, coverage=1,
        components=(("positive_roa", True),),
        missing_components=("remaining_eight",),
    )
    analysis = replace(analysis, financial_periods=(annual,), piotroski=piotroski)

    result = build_horizon_decision_scores(analysis)

    quality = result["scores"]["LONG_TERM"]["axes"]["financial_quality"]
    assert quality["score"] is None
    assert "piotroski_coverage_below_6_of_9" in quality["missing"]


def _with_findings(findings, *, blocks=()):
    base = _rich_analysis()
    return replace(base, disclosures=(DisclosureFact(
        receipt_no="20260814003665", title="원문 근거 검수", filed_at="2026-07-29T01:00:00+00:00",
        risk_level="INFO", source_revision=base.disclosures[0].source_revision, document_status="PARSED",
        findings=tuple(findings), deterministic_block_reasons=blocks,
    ),))


def test_legacy_audit_header_is_reassessed_without_mutating_original_decision_inputs() -> None:
    legacy = FilingFinding(
        finding_id="F-legacy-header", category="going_concern", importance="CRITICAL",
        text="사업연도 | 구분 | 감사인 | 감사의견 | 의견변형사유 | 계속기업 관련중요한 불확실성 | 강조사항 | 핵심감사사항",
        evidence_basis="BODY", source_locator="block:4056",
    )
    analysis = _with_findings((legacy,))
    before = analysis.to_dict()
    result = build_horizon_decision_scores(analysis)
    assert result["schema_version"] == "horizon_decision_scores.v2"
    assert result["filing_risk_status"] == "UNKNOWN"
    assert result["filing_assessments"][0]["confirmation_status"] == "REFERENCE"
    assert result["scores"]["SWING"]["axes"]["filing_risk_resilience"]["score"] is None
    assert all(not any(cap["reason"] == "CRITICAL_EXTRACTIVE_FILING_FINDING"
                       for cap in score["caps"]) for score in result["scores"].values())
    assert analysis.to_dict() == before and legacy.confirmation_status is None


def test_corrected_surface_preserves_original_alert_and_withholds_old_summary() -> None:
    finding = FilingFinding(
        finding_id="F-charter", category="financial_restatement", importance="CRITICAL",
        text="Amended and Restated Certificate of Incorporation", evidence_basis="BODY",
        source_locator="block:425|part:3",
    )
    analysis = _with_findings((finding,))
    digest = FilingDigest(
        summary="과거 잘못된 재무 재작성 경고", keywords=("restatement",), model="fixture",
        prompt_revision="filing_digest.v1", source_doc_fingerprint="original-fingerprint",
        created_at=analysis.pit_cutoff, cited_finding_ids=(finding.finding_id,),
    )
    disclosure = replace(analysis.disclosures[0], risk_level="CRITICAL", llm_digest=digest)
    analysis = replace(analysis, disclosures=(disclosure,))
    original = analysis.to_dict()
    item = build_horizon_decision_scores(analysis)["filing_surface"]["items"][0]
    assert item["risk_level"] is None and item["original_risk_level"] == "CRITICAL"
    assert item["findings"][0]["category"] == "corporate_document_restatement"
    assert item["findings"][0]["original_category"] == "financial_restatement"
    assert item["summary_status"] == "STALE_FACTS_OR_POLICY" and item["summary"] is None
    assert analysis.to_dict() == original
    current = replace(disclosure, llm_digest=replace(
        digest, summary="정관 개정·재작성 문서입니다.", prompt_revision=FILING_DIGEST_PROMPT_REVISION,
    ))
    surface = build_horizon_decision_scores(replace(analysis, disclosures=(current,)))["filing_surface"]["items"][0]
    assert surface["summary_status"] == "CURRENT" and surface["summary"]["cited_finding_ids"] == ["F-charter"]
    obsolete = replace(current, llm_digest=replace(current.llm_digest, cited_finding_ids=("F-other",)))
    assert build_horizon_decision_scores(replace(analysis, disclosures=(obsolete,)))["filing_surface"]["items"][0]["summary"] is None


def test_high_importance_contract_does_not_change_risk_axes_but_real_risk_does() -> None:
    reference = build_filing_findings(
        "The Company entered into an agreement with a contract value of $3 million.",
        receipt_no="contract",
    )
    benign = build_horizon_decision_scores(_with_findings(reference))
    dangerous = build_horizon_decision_scores(_with_findings(build_filing_findings(
        "Management identified substantial doubt about the company's ability to continue as a going concern.",
        receipt_no="actual",
    )))
    assert benign["filing_risk_status"] == "UNKNOWN"
    assert dangerous["filing_risk_status"] == "ASSESSED"
    assert dangerous["scores"]["SWING"]["axes"]["filing_risk_resilience"]["score"] == 25.0
    assert any(cap["reason"] == "CRITICAL_EXTRACTIVE_FILING_FINDING"
               for cap in dangerous["scores"]["SWING"]["caps"])
    blocked = build_horizon_decision_scores(_with_findings(reference, blocks=("SEC_8K_ITEM_4.02",)))
    assert all("SEC_8K_ITEM_4.02" in score["hard_gates"] for score in blocked["scores"].values())
    assert dangerous["filing_surface"]["items"][0]["risk_level"] == "CRITICAL"
    assert blocked["filing_surface"]["items"][0]["deterministic_block_reasons"] == ["SEC_8K_ITEM_4.02"]


def test_flow_unknown_actor_is_not_zero_and_forming_day_cannot_flip_settled_sign() -> None:
    base = _rich_analysis()
    rows = tuple(InvestorFlowRow(date=date, foreign_net_qty=100.0, institution_net_qty=-100.0)
                 for date in ("2026-07-23", "2026-07-24", "2026-07-27", "2026-07-28", "2026-07-29"))
    forming = InvestorFlowRow(date="2026-07-30", foreign_net_qty=1_000_000.0, institution_net_qty=1_000_000.0)
    flow = InvestorFlowSeries(as_of=base.pit_cutoff, source_revision="flow:r1", source="test-settled", rows=(*rows, forming))
    evidence = replace(base.evidence, sections=(*base.evidence.sections, SourceEvidence(
        section="investor_flow", source="test-settled", revision="flow:r1", as_of=base.pit_cutoff,
        health=EvidenceHealth.LIVE,
    )))
    analysis = replace(base, investor_flow=flow, evidence=evidence)
    key = "participation_and_relative_strength"
    settled = build_horizon_decision_scores(analysis)["scores"]["SWING"]["axes"][key]
    assert settled["score"] == 50.0
    assert "sector_relative_strength" in settled["missing"]
    assert "flow_window=2026-07-23/2026-07-29" in settled["evidence"]
    unknown_rows = (*rows[:-1], replace(rows[-1], institution_net_qty=None), forming)
    unknown = build_horizon_decision_scores(replace(analysis, investor_flow=replace(flow, rows=unknown_rows)))
    axis = unknown["scores"]["SWING"]["axes"][key]
    assert axis["score"] is None
    assert "five_complete_foreign_and_institution_observations" in axis["missing"]
    assert analysis.investor_flow.rows[-1] == forming
