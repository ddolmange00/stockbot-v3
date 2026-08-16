from __future__ import annotations

from dataclasses import replace

from trade.application.horizon_scoring import (
    STATUS_INSUFFICIENT_DATA,
    STATUS_SCORED,
    build_horizon_decision_scores,
)

from tests.unit.test_investment_sleeves import _rich_analysis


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
