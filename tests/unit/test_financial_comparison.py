from __future__ import annotations

from dataclasses import replace
from types import SimpleNamespace

import pytest

from stockbot.analysis.financial_comparison import build_financial_comparison
from stockbot.shared.contracts.company_analysis import FinancialPeriod, StatementScope


def period(year, quarter, revenue, *, cash=None, income_basis=None, cash_basis=None, unit=1, scope=StatementScope.CONSOLIDATED, currency="KRW"):
    cash = revenue / 10 if cash is None else cash
    default_basis = "ANNUAL" if quarter is None else "QUARTER_3M"
    return FinancialPeriod(period=f"{year}FY" if quarter is None else f"{year}Q{quarter}",
        period_type="ANNUAL" if quarter is None else "QUARTERLY", fiscal_year=year, fiscal_quarter=quarter,
        statement_scope=scope, currency=currency, unit=unit, source_revision=f"{scope}-{currency}-{year}-{quarter}",
        coverage=1, proxy_fields=(), income_basis=default_basis if income_basis is None else income_basis,
        cash_flow_basis=default_basis if cash_basis is None else cash_basis,
        revenue=revenue, operating_profit=revenue / 10, net_income=revenue / 20,
        operating_cash_flow=cash, free_cash_flow=cash / 2, interest_paid=cash / 10)


def reading(*rows):
    # Pure arithmetic fixture; real CompanyAnalysis/Parquet consumers have separate integration tests.
    analysis = SimpleNamespace(financial_periods=tuple(rows), analysis_id="analysis-fixture",
        evidence=SimpleNamespace(evidence_set_id="evidence-fixture", sections=()), pit_cutoff="2026-10-01T00:00:00Z")
    return build_financial_comparison(analysis)


def history():
    return (period(2025, None, 1000),
        period(2025, 1, 100, cash=10, cash_basis="YTD_CUMULATIVE"),
        period(2025, 2, 200, cash=30, cash_basis="YTD_CUMULATIVE"),
        period(2025, 3, 300, cash=60, cash_basis="YTD_CUMULATIVE"),
        period(2026, 1, 400, cash=40, cash_basis="YTD_CUMULATIVE"),
        period(2026, 2, 500, cash=90, cash_basis="YTD_CUMULATIVE"))


@pytest.mark.parametrize("quarter", [True, 1.0, "1"])
def test_fiscal_quarter_requires_an_integer(quarter):
    from stockbot.shared.contracts.company_analysis import CompanyAnalysisContractError

    with pytest.raises(CompanyAnalysisContractError, match="fiscal_quarter"):
        replace(period(2026, 1, 100), fiscal_quarter=quarter)


def test_complete_bundle_survives_lake_and_prompt_selection_without_changing_old_revision(tmp_path):
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.analysis.company_decision_packet import build_company_decision_packet
    from stockbot.analysis.company_research_advisor import build_company_research_facts
    from tests.unit.test_company_research_advisor import _analysis

    base = _analysis()
    rows = history()
    sections = tuple(replace(source, member_revisions=tuple(dict.fromkeys(
        (*source.member_revisions, *(row.source_revision for row in rows)))))
        if source.section == "fundamentals" else source for source in base.evidence.sections)
    analysis = replace(base, analysis_id="analysis-financial-integration",
        financial_periods=rows, evidence=replace(base.evidence, sections=sections))
    store = CompanyAnalysisStore(tmp_path / "data" / "observe")
    store.save(base)
    original_text = store.load_text("KR", "005930", analysis_id=base.analysis_id)
    store.save(analysis)
    restored = store.load("KR", "005930", analysis_id=analysis.analysis_id)
    assert restored == analysis
    facts = build_company_research_facts(restored)
    assert len(facts["financial_periods"]) == 5  # Annual + latest four quarters, not all six inputs.
    assert len(facts["financial_comparison"]["input_receipts"]) == 6
    assert facts["financial_periods"][1]["fiscal_quarter"] == 2
    packet = build_company_decision_packet(restored, company_facts=facts)
    comparison = packet["position_llm_view"]["facts"]["financial_comparison"]
    assert comparison["groups"][0]["ttm"]["revenue"]["value"] == 1600
    assert comparison["status_basis"] == "TTM_ARITHMETIC_COMPLETENESS_ONLY"
    assert facts["financial_comparison"]["source_evidence"][0]["health"] == "LIVE"
    selected = packet["position_llm_view"]["facts"]["financial_periods"]
    assert [row["period_type"] for row in selected] == ["ANNUAL", "QUARTERLY"]
    assert selected[1]["fiscal_year"] == 2026 and selected[1]["fiscal_quarter"] == 2
    assert selected[1]["cash_flow_basis"] == "YTD_CUMULATIVE"
    assert store.load_text("KR", "005930", analysis_id=base.analysis_id) == original_text


def test_dart_producer_cash_receipt_round_trips_through_analysis_lake(tmp_path):
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from stockbot.markets.kr.analysis.dart_analysis_loaders import build_dart_fundamentals_load
    from tests.unit.test_company_research_advisor import _analysis
    from tests.unit.test_dart_analysis_loaders import _request
    from tests.unit.test_dart_company_fundamentals import _quarterly_report

    base = _analysis()
    load = build_dart_fundamentals_load(replace(_request(), pit_cutoff=base.pit_cutoff), reports=(
        _quarterly_report("11012", cumulative_cfo=3600),
        _quarterly_report("11013", cumulative_cfo=1500)), unit=1)
    result = load.payload[0]
    assert result.operating_cash_flow == 2100 and result.source_revision in load.evidence.member_revisions
    sections = tuple(replace(load.evidence, member_revisions=tuple(dict.fromkeys(
        (*load.evidence.member_revisions, source.revision, *source.member_revisions))))
        if source.section == "fundamentals" else source for source in base.evidence.sections)
    analysis = replace(base, analysis_id="analysis-dart-cash-receipt", financial_periods=load.payload,
        evidence=replace(base.evidence, sections=sections))
    store = CompanyAnalysisStore(tmp_path / "observe")
    store.save(analysis)
    restored = store.load("KR", "005930")
    assert restored == analysis
    receipt = build_financial_comparison(restored)["input_receipts"][0]["cash_flow_derivation"]
    assert [row["operating_cash_flow"] for row in receipt["inputs"]] == [3600, 1500]
    assert receipt["input_publication_clocks"] == "NOT_RECONSTRUCTED_FROM_ANALYSIS_CUTOFF"


def test_quarter_ttm_and_cash_conversion_use_matching_periods_and_original_amounts():
    rows = history()
    before = [row.to_dict() for row in rows]
    result = reading(*rows)
    group = result["groups"][0]
    assert group["anchor"] == {"fiscal_year": 2026, "fiscal_quarter": 2}
    assert [row["metrics"]["revenue"]["value"] for row in group["quarters"]] == [300, 400, 400, 500]
    assert [row["metrics"]["operating_cash_flow"]["value"] for row in group["quarters"]] == [30, 40, 40, 50]
    assert group["ttm"]["revenue"]["value"] == 1600
    assert group["ttm"]["operating_cash_flow"]["value"] == 160
    assert group["ratios"]["cash_conversion"]["value"] == 2
    assert group["ratios"]["free_cash_flow_margin_pct"]["value"] == 5
    assert group["ttm"]["revenue"]["method"] == "FOUR_CONSECUTIVE_FISCAL_QUARTERS"
    assert group["ttm_input_basis"] == "SAME_NAMED_METRIC_IN_ALL_FOUR_QUARTERS"
    for field, ttm in group["ttm"].items():
        original_terms = [term for quarter in group["quarters"] for term in quarter["metrics"][field]["inputs"]]
        assert sum(getattr(rows[term["period_index"]], field) * rows[term["period_index"]].unit * term["coefficient"]
                   for term in original_terms) == ttm["value"]
    assert result["input_receipts"][2]["values"]["operating_cash_flow"] == 30
    assert [row.to_dict() for row in rows] == before


def test_annual_and_ytd_values_do_not_replace_four_comparable_quarter_receipts():
    result = reading(period(2025, None, 1000),
        period(2025, 2, 300, cash=30, income_basis="YTD_CUMULATIVE", cash_basis="YTD_CUMULATIVE"),
        period(2026, 2, 900, cash=90, income_basis="YTD_CUMULATIVE", cash_basis="YTD_CUMULATIVE"))
    group = result["groups"][0]
    assert group["ttm"]["revenue"]["value"] is None
    assert group["ttm"]["revenue"]["reason"] == "FOUR_CONSECUTIVE_FISCAL_QUARTERS_REQUIRED"
    assert group["ttm"]["operating_cash_flow"]["value"] is None
    assert group["quarters"][-1]["metrics"]["revenue"]["value"] is None


def test_four_reported_quarters_without_annual_are_sufficient():
    result = reading(period(2025, 3, 300), period(2025, 4, 400), period(2026, 1, 400), period(2026, 2, 500))
    metric = result["groups"][0]["ttm"]["revenue"]
    assert metric["value"] == 1600 and metric["method"] == "FOUR_CONSECUTIVE_FISCAL_QUARTERS"


def test_incomplete_new_quarter_never_falls_back_to_an_old_annual_ttm():
    result = reading(period(2025, None, 1000), period(2026, 2, 500))
    metric = result["groups"][0]["ttm"]["revenue"]
    assert metric["value"] is None and metric["status"] == "NOT_READY"
    assert result["status"] == "NOT_READY"


def test_declared_units_are_scaled_without_fx_conversion():
    result = reading(period(2025, None, 1, unit=1000), period(2025, 1, 100),
        period(2025, 2, 200), period(2025, 3, 300), period(2026, 1, 400))
    group = result["groups"][0]
    assert group["ttm"]["revenue"]["value"] == 1300 and group["output_unit"] == 1


@pytest.mark.parametrize("different", ["scope", "currency"])
def test_scopes_and_currencies_are_never_combined(different):
    changes = {"scope": {"scope": StatementScope.SEPARATE}, "currency": {"currency": "USD"}}
    result = reading(period(2025, None, 1000), period(2026, 1, 400, **changes[different]))
    assert len(result["groups"]) == 2
    recent = next(group for group in result["groups"] if group["anchor"]["fiscal_year"] == 2026)
    assert recent["ttm"]["revenue"]["value"] is None


def test_duplicate_fiscal_quarter_is_not_chosen_by_input_order():
    rows = history()
    result = reading(*rows, replace(rows[-1], revenue=900, source_revision="correction-without-adoption"))
    assert result["groups"][0]["ttm"]["revenue"]["value"] is None


@pytest.mark.parametrize("denominator", [0, -10])
def test_cash_conversion_requires_positive_comparable_profit(denominator):
    result = reading(*(replace(period(2025, q, 250), net_income=denominator / 4) for q in (1, 2, 3, 4)))
    group = result["groups"][0]
    assert group["ttm"]["net_income"]["value"] == denominator
    assert group["ratios"]["cash_conversion"]["value"] is None
    assert group["ratios"]["cash_conversion"]["reason"] == "NON_POSITIVE_DENOMINATOR"


@pytest.mark.parametrize("missing_basis", ["income", "cash"])
def test_unlabelled_basis_is_not_assumed_annual_or_quarterly(missing_basis):
    row = period(2025, None, 1000, **({"income_basis": ""} if missing_basis == "income" else {"cash_basis": ""}))
    result = reading(row)
    field = "revenue" if missing_basis == "income" else "operating_cash_flow"
    assert result["groups"][0]["ttm"][field]["value"] is None
    assert result["input_receipts"][0]["values"][field] is not None


def test_proxy_and_unknown_scope_never_become_ready():
    proxy = reading(period(2025, 1, 250), period(2025, 2, 250), period(2025, 3, 250),
        replace(period(2025, 4, 250), proxy_fields=("operating_cash_flow",)))
    assert proxy["groups"][0]["ttm"]["operating_cash_flow"]["status"] == "PROXY_INPUT"
    assert proxy["status"] == "PARTIAL"
    unknown = reading(period(2025, None, 1000, scope=StatementScope.UNKNOWN))
    assert unknown["status"] == "NOT_READY"


def test_nonfinite_derived_values_and_empty_inputs_stay_missing():
    result = reading(*(period(2025, q, 1e308) for q in (1, 2, 3, 4)))
    assert result["groups"][0]["ttm"]["revenue"]["reason"] == "NONFINITE_ARITHMETIC"
    assert reading()["status"] == "NOT_READY"


def test_input_order_does_not_change_fiscal_anchor_or_amounts():
    forward, reversed_ = reading(*history()), reading(*reversed(history()))
    assert forward["groups"][0]["anchor"] == reversed_["groups"][0]["anchor"]
    assert forward["groups"][0]["ttm"]["revenue"]["value"] == reversed_["groups"][0]["ttm"]["revenue"]["value"]
