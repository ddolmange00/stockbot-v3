"""Observed SEC shapes: exact flow duration, non-additive EPS, immutable source consumers."""
from __future__ import annotations

from copy import deepcopy
from dataclasses import replace

import pytest

from stockbot.analysis.financial_comparison import build_financial_comparison
from stockbot.markets.us.sources.sec_edgar_client import (
    normalize_sec_financials,
    parse_company_facts,
)
from stockbot.shared.contracts.company_analysis import (
    PRIOR_YEAR_FISCAL_CALENDAR,
    PRIOR_YEAR_SAME_DURATION,
    CompanyAnalysisContractError,
    FinancialFlowReceipt,
    FinancialPeriod,
    prior_year_match,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from tests.unit.test_sec_edgar_client import _concept, _dur, _facts_payload
from tests.unit.test_sec_research import _dimension_analysis

CASES = ("matching", "capex-ytd", "interest-ytd", "income-ytd", "gross-ytd",
         "different-ytd-start", "eps-ytd", "genuine-zero", "nonfinite-difference", "annual-duration-mismatch",
         "fiscal-week")


def flow_case(name: str):
    payload = _facts_payload()
    facts = payload["facts"]["us-gaap"]
    facts["PaymentsToAcquirePropertyPlantAndEquipment"] = _concept("USD", [
        _dur("2025-04-01", "2025-06-30", 5e9, "2025-07-30"),
        _dur("2025-01-01", "2025-12-31", 20e9, "2026-02-15"),
    ])
    facts["InterestPaid"] = _concept("USD", [
        _dur("2025-04-01", "2025-06-30", 2e9, "2025-07-30"),
        _dur("2025-01-01", "2025-12-31", 8e9, "2026-02-15"),
    ])
    if name == "capex-ytd":
        facts["PaymentsToAcquirePropertyPlantAndEquipment"]["units"]["USD"][0]["start"] = "2025-01-01"
    elif name == "interest-ytd":
        facts["InterestPaid"]["units"]["USD"][0]["start"] = "2025-01-01"
    elif name == "income-ytd":
        facts["NetIncomeLoss"]["units"]["USD"] = [
            _dur("2024-04-01", "2024-06-30", 22e9, "2024-07-30"),
            _dur("2025-01-01", "2025-06-30", 50e9, "2025-07-30"),
        ]
    elif name == "gross-ytd":
        facts["GrossProfit"]["units"]["USD"] = [_dur("2025-01-01", "2025-06-30", 70e9, "2025-07-30")]
    elif name == "different-ytd-start":
        facts["NetCashProvidedByUsedInOperatingActivities"]["units"]["USD"][0]["start"] = "2025-01-02"
    elif name == "eps-ytd":
        facts["EarningsPerShareDiluted"]["units"]["USD/shares"].append(_dur("2025-01-01", "2025-06-30", 4., "2025-07-30"))
    elif name == "genuine-zero":
        facts["NetCashProvidedByUsedInOperatingActivities"]["units"]["USD"][1]["val"] = 30e9
        facts["PaymentsToAcquirePropertyPlantAndEquipment"]["units"]["USD"][0]["val"] = 0.
        facts["InterestPaid"]["units"]["USD"][0]["val"] = 0.
    elif name == "nonfinite-difference":
        facts["NetCashProvidedByUsedInOperatingActivities"]["units"]["USD"][0]["val"] = -1e308
        facts["NetCashProvidedByUsedInOperatingActivities"]["units"]["USD"][1]["val"] = 1e308
    elif name == "annual-duration-mismatch":
        facts["InterestPaid"]["units"]["USD"][1]["start"] = "2024-12-30"
    elif name == "fiscal-week":
        # A 52/53-week fiscal calendar: FY2024 ends on its last Saturday, not on Dec 31 (G9).
        facts["Revenues"]["units"]["USD"][3] = _dur("2023-12-31", "2024-12-28", 460e9, "2025-02-15")
    normalized = normalize_sec_financials(parse_company_facts(payload))
    base = _dimension_analysis()
    source = SourceEvidence(source="SEC synthetic companyfacts", section="fundamentals", revision="sec-source-" + name,
        member_revisions=tuple(row.source_revision for row in normalized), as_of=base.pit_cutoff, health=EvidenceHealth.LIVE)
    return replace(base, analysis_id="sec-flow-" + name, financial_periods=normalized,
                   evidence=replace(base.evidence, sections=(*base.evidence.sections, source)))


def fy2025(analysis):
    return next(row for row in analysis.financial_periods if (row.fiscal_year, row.fiscal_quarter) == (2025, None))


def q2(analysis):
    return next(row for row in analysis.financial_periods if (row.fiscal_year, row.fiscal_quarter) == (2025, 2))


def test_matching_duration_has_hand_calculated_cash_and_preserves_original_ytd():
    analysis = flow_case("matching")
    row = q2(analysis)
    assert row.operating_cash_flow == 35e9 and row.free_cash_flow == 30e9
    assert row.interest_coverage == 16
    assert row.flow_receipt.field("operating_cash_flow")["start"] == "2025-04-01"
    assert [fact["val"] for fact in row.flow_receipt.field("operating_cash_flow")["inputs"]] == [65e9, 30e9]
    assert {fact["concept"] for fact in row.flow_receipt.field("operating_cash_flow")["inputs"]} == {"NetCashProvidedByUsedInOperatingActivities"}
    assert row.flow_receipt.to_dict()["derived_fields"]["interest_coverage"]["method"] == "OPERATING_PROFIT_OVER_CASH_INTEREST_PAID_PROXY"


@pytest.mark.parametrize(("name", "field", "retained", "reason"), [
    ("capex-ytd", "free_cash_flow", ("capital_expenditure", 5e9), "FLOW_DURATION_MISMATCH"),
    ("interest-ytd", "interest_coverage", ("interest_paid", 2e9), "FLOW_DURATION_MISMATCH"),
    ("income-ytd", "net_income_yoy_pct", ("net_income", 50e9), "FLOW_BASIS_MISMATCH"),
    ("gross-ytd", "gross_margin_pct", ("gross_profit", 70e9), "FLOW_DURATION_MISMATCH"),
])
def test_mixed_duration_is_retained_but_derived_number_is_excluded(name, field, retained, reason):
    row = q2(flow_case(name))
    assert getattr(row, field) is None
    assert row.flow_receipt.field(retained[0])["value"] == retained[1]
    assert row.flow_receipt.to_dict()["derived_fields"][field]["reason"] == reason
    assert FinancialPeriod.from_dict(row.to_dict()) == row


def test_other_cash_member_does_not_mislabel_ocf_and_income_basis_is_per_field():
    for name in ("capex-ytd", "interest-ytd", "income-ytd"):
        analysis = flow_case(name)
        row = q2(analysis)
        assert (row.income_basis if name == "income-ytd" else row.cash_flow_basis) == ""
        comparison = build_financial_comparison(analysis)
        quarter = next(q for q in comparison["groups"][0]["quarters"] if q["fiscal_quarter"] == 2)
        assert quarter["metrics"]["revenue"]["value"] == 140e9
        assert quarter["metrics"]["operating_cash_flow"]["value"] == 35e9
        assert comparison["rule_version"] == "financial-comparison.v2.exact_flow_duration"


def test_different_ytd_start_is_not_a_quarter_even_when_fiscal_slots_are_consecutive():
    analysis = flow_case("different-ytd-start")
    row = q2(analysis)
    assert row.operating_cash_flow == 65e9 and row.flow_receipt.basis("operating_cash_flow") == "YTD_CUMULATIVE"
    assert row.flow_receipt.field("operating_cash_flow")["reason"] == "YTD_START_MISMATCH"
    assert row.flow_receipt.field("operating_cash_flow")["excluded_predecessor"]["start"] == "2025-01-02"
    quarter = next(q for q in build_financial_comparison(analysis)["groups"][0]["quarters"] if q["fiscal_quarter"] == 2)
    assert quarter["metrics"]["operating_cash_flow"]["value"] is None
    assert quarter["metrics"]["operating_cash_flow"]["reason"] == "YTD_START_MISMATCH"


def test_ytd_eps_is_not_subtracted_and_original_eps_is_still_auditable():
    row = q2(flow_case("eps-ytd"))
    assert row.eps is None
    proof = row.flow_receipt.field("eps")
    assert proof["basis"] == "YTD_CUMULATIVE" and proof["inputs"][0]["val"] == 4
    assert proof["method"] == "NON_ADDITIVE_EPS" and proof["reason"] == "EPS_DENOMINATOR_NOT_ADDITIVE"


def test_real_zero_is_not_missing_and_overflow_is_not_a_finite_quarter():
    zero = q2(flow_case("genuine-zero"))
    assert zero.operating_cash_flow == zero.free_cash_flow == zero.interest_paid == 0
    assert zero.interest_coverage is None
    assert zero.flow_receipt.to_dict()["derived_fields"]["interest_coverage"]["reason"] == "ZERO_DENOMINATOR"
    extreme = q2(flow_case("nonfinite-difference"))
    assert extreme.operating_cash_flow == 1e308
    assert extreme.flow_receipt.basis("operating_cash_flow") == "YTD_CUMULATIVE"
    assert extreme.free_cash_flow is None
    assert extreme.flow_receipt.field("operating_cash_flow")["reason"] == "NONFINITE_ARITHMETIC"
    assert extreme.flow_receipt.field("operating_cash_flow")["excluded_predecessor"]["val"] == -1e308


@pytest.mark.parametrize("change", ["value", "start", "basis", "original", "derived", "clock", "identity"])
def test_mutated_source_or_derived_receipts_are_rejected(change):
    row = q2(flow_case("matching"))
    proof = row.flow_receipt.to_dict()
    if change == "value":
        proof["fields"]["operating_cash_flow"]["value"] = 999.
    elif change == "start":
        proof["fields"]["operating_cash_flow"]["start"] = "2025-01-01"
    elif change == "basis":
        proof["fields"]["operating_cash_flow"]["basis"] = "YTD_CUMULATIVE"
    elif change == "original":
        proof["fields"]["operating_cash_flow"]["inputs"][1]["start"] = "2025-01-02"
    elif change == "derived":
        proof["derived_fields"]["free_cash_flow"]["value"] = 999.
    elif change == "clock":
        proof["publication_clock"] = "SYSTEM_AVAILABILITY_CONFIRMED"
    else:
        proof["fiscal_quarter"] = None
    with pytest.raises(CompanyAnalysisContractError):
        FinancialFlowReceipt.from_dict(proof)


def test_a_rejected_annual_cash_interest_ratio_stays_out_of_the_period():
    """The producer's exact-duration guard leaves the ratio out; stage 1's valuation keeps a SEC
    period's own value only and does not rebuild it from operating profit over interest paid
    (Rust read::document — the Python valuation producer is gone, lead 6e 2026-10-14)."""
    analysis = flow_case("annual-duration-mismatch")
    annual = next(row for row in analysis.financial_periods if row.fiscal_year == 2025 and row.period_type == "ANNUAL")
    assert annual.operating_profit == 135e9 and annual.interest_paid == 8e9
    assert annual.interest_coverage is None
    assert annual.flow_receipt is not None


def test_new_receipt_preserves_legacy_financial_comparison_bytes():
    from tests.unit.test_financial_comparison import history, reading

    original = reading(*history())
    assert original["rule_version"] == "financial-comparison.v1.fiscal_flow_receipts"
    assert all("flow_receipt_source" not in row for row in original["input_receipts"])
    legacy = history()[0]
    assert "flow_receipt" not in FinancialPeriod.from_dict(legacy.to_dict()).to_dict()
    proof = q2(flow_case("matching")).flow_receipt
    copy = deepcopy(proof.to_dict())
    copy["fields"]["revenue"]["value"] = 1
    assert proof.field("revenue")["value"] == 140e9


def test_compact_ttm_consumer_does_not_sum_an_unresolved_ytd_as_a_quarter():
    from tests.unit.test_us_sec_facts_store import _build, _facts_payload

    payload = _facts_payload(with_q2_2026=True)
    income = payload["facts"]["us-gaap"]["NetIncomeLoss"]["units"]["USD"]
    income[:] = [row for row in income if row["end"] != "2026-03-31"]
    income[-1]["start"], income[-1]["val"] = "2026-01-01", 27.
    compact = _build(payload)
    assert compact.ttm_revenue == 525
    assert compact.ttm_operating_cash_flow == 98
    assert compact.ttm_net_income is None
    assert "ttm_net_income_flow_basis_unverified:2026 2Q" in compact.blank_reasons


def test_compact_ttm_arithmetic_keeps_overflow_unknown():
    from stockbot.markets.us.sources.sec_facts_store import _sum_or_none, _ttm_delta

    assert _sum_or_none((1e308, 1e308)) is None
    assert _ttm_delta(1e308, 1e308, -1e308) is None


def test_large_finite_balance_average_does_not_make_roa_zero_or_infinite_ratios_normal():
    from stockbot.markets.us.sources.sec_edgar_client import _ratio

    payload = _facts_payload()
    for row in payload["facts"]["us-gaap"]["Assets"]["units"]["USD"]:
        if row["end"] in ("2024-12-31", "2025-12-31"):
            row["val"] = 1e308
    normalized = normalize_sec_financials(parse_company_facts(payload))
    annual = next(row for row in normalized if row.fiscal_year == 2025 and row.period_type == "ANNUAL")
    assert annual.roa_pct == pytest.approx(1.2e-295, rel=1e-12, abs=0)
    assert annual.roa_pct != 0
    assert _ratio(1e308, 1e-308) is None
    assert _ratio(1., float("inf")) is None


V2_RULE = "sec-financial-flow.v2.exact_duration"


@pytest.mark.parametrize(("current", "prior", "rule", "expected"), [
    # Calendar years: the exact shift, under either rule.
    (("2025-01-01", "2025-12-31"), ("2024-01-01", "2024-12-31"), FinancialFlowReceipt.RULE, PRIOR_YEAR_SAME_DURATION),
    (("2025-01-01", "2025-12-31"), ("2024-01-01", "2024-12-31"), V2_RULE, PRIOR_YEAR_SAME_DURATION),
    # NVDA FY2026 against FY2025: both 52 weeks, each boundary a day off.
    (("2025-01-27", "2026-01-25"), ("2024-01-29", "2025-01-26"), FinancialFlowReceipt.RULE, PRIOR_YEAR_FISCAL_CALENDAR),
    # AAPL FY2023 (53 weeks, 370 days) against FY2022 (363 days): the widest the calendar moves.
    (("2022-09-25", "2023-09-30"), ("2021-09-26", "2022-09-24"), FinancialFlowReceipt.RULE, PRIOR_YEAR_FISCAL_CALENDAR),
    # v2 receipts keep their exact rule.
    (("2025-01-27", "2026-01-25"), ("2024-01-29", "2025-01-26"), V2_RULE, None),
    # A month off is another period, not a fiscal calendar.
    (("2025-01-01", "2025-12-31"), ("2023-12-01", "2024-11-30"), FinancialFlowReceipt.RULE, None),
    # Lengths a fortnight apart are not the same span.
    (("2025-01-01", "2025-12-31"), ("2024-01-01", "2024-12-17"), FinancialFlowReceipt.RULE, None),
])
def test_prior_year_match_reads_a_52_53_week_calendar_only_under_v3(current, prior, rule, expected):
    side = lambda span: {"start": span[0], "end": span[1]}  # noqa: E731
    assert prior_year_match(side(current), side(prior), rule) == expected


def test_a_52_53_week_fiscal_year_is_compared_and_names_its_basis():
    annual = fy2025(flow_case("fiscal-week"))
    derived = annual.flow_receipt.to_dict()["derived_fields"]
    assert derived["revenue_yoy_pct"]["method"] == PRIOR_YEAR_FISCAL_CALENDAR
    assert derived["revenue_yoy_pct"]["reason"] is None
    assert annual.revenue_yoy_pct == pytest.approx((600e9 - 460e9) / 460e9 * 100)
    assert derived["net_income_yoy_pct"]["method"] == PRIOR_YEAR_SAME_DURATION
    assert FinancialPeriod.from_dict(annual.to_dict()) == annual


def test_a_stored_v2_receipt_is_verified_by_its_own_exact_rule():
    raw = fy2025(flow_case("fiscal-week")).flow_receipt.to_dict()
    raw["rule_version"] = V2_RULE
    with pytest.raises(CompanyAnalysisContractError):
        FinancialFlowReceipt.from_dict(raw)  # v2 never compared a fiscal-week year
    raw["derived_fields"]["revenue_yoy_pct"] = {
        "value": None, "reason": "PRIOR_YEAR_DURATION_MISMATCH", "method": PRIOR_YEAR_SAME_DURATION,
        "input_fields": ["revenue", "prior_year_fields/revenue"]}
    assert FinancialFlowReceipt.from_dict(raw).to_dict()["rule_version"] == V2_RULE
