"""Same original account evidence through scanner/report and native staging consumers."""
from __future__ import annotations

import math
from dataclasses import replace

import pytest

from stockbot.analysis.build_company_analysis import compute_piotroski_snapshot
from stockbot.markets.us.sources.sec_edgar_client import (
    normalize_sec_financials,
    parse_company_facts,
)
from stockbot.shared.contracts.company_analysis import (
    CompanyAnalysisContractError,
    PiotroskiSnapshot,
    StatementScope,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from stockbot.strategies.signals.enrich.fundamentals import dart_piotroski_inputs
from stockbot.strategies.signals.fundamentals.piotroski import (
    ReportedFlow,
    compute_piotroski_f_score,
)
from tests.unit.test_piotroski import _perfect_current, _weaker_prior
from tests.unit.test_sec_edgar_client import _concept, _dur, _facts_payload, _inst
from tests.unit.test_sec_financial_flow import flow_case

CASES = ("aligned", "cfo-start", "income-start", "prior-income-start", "gross-start", "revenue-start", "cfo-quarter", "zero-cfo", "unknown-scope", "partial-legacy", "legacy")


def source_periods(case):
    payload = _facts_payload()
    facts = payload["facts"]["us-gaap"]
    facts["GrossProfit"]["units"]["USD"].append(_dur("2024-01-01", "2024-12-31", 184e9, "2025-02-15"))
    facts["AssetsCurrent"]["units"]["USD"].append(_inst("2024-12-31", 280e9, "2025-02-15"))
    facts["LiabilitiesCurrent"]["units"]["USD"].append(_inst("2024-12-31", 200e9, "2025-02-15"))
    facts["CommonStockValue"] = _concept("USD", [_inst(f"{year}-12-31", 100e9, f"{year+1}-02-15") for year in (2024, 2025)])
    changes = {"cfo-start": ("NetCashProvidedByUsedInOperatingActivities", "2025", "2024-12-30"),
               "income-start": ("NetIncomeLoss", "2025", "2024-12-30"),
               "prior-income-start": ("NetIncomeLoss", "2024", "2023-12-30"),
               "gross-start": ("GrossProfit", "2025", "2024-12-30"),
               "revenue-start": ("RevenueFromContractWithCustomerExcludingAssessedTax", "2025", "2024-12-30"),
               "cfo-quarter": ("NetCashProvidedByUsedInOperatingActivities", "2025", "2025-10-01")}
    if case in changes:
        concept, year, start = changes[case]
        next(row for row in facts[concept]["units"]["USD"] if row["end"] == year + "-12-31")["start"] = start
    if case == "zero-cfo":
        next(row for row in facts["NetCashProvidedByUsedInOperatingActivities"]["units"]["USD"] if row["end"] == "2025-12-31")["val"] = 0
    periods = tuple(p for p in normalize_sec_financials(parse_company_facts(payload)) if p.period_type == "ANNUAL")
    if case == "unknown-scope":
        periods = tuple(replace(p, statement_scope=StatementScope.UNKNOWN, flow_receipt=None, cash_flow_derivation=None) for p in periods)
    if case in {"partial-legacy", "legacy"}:
        periods = tuple(replace(p, flow_receipt=None, cash_flow_derivation=None) if case == "legacy" or p.fiscal_year == 2024 else p for p in periods)
    return periods


@pytest.mark.parametrize(("case", "missing"), [
    ("aligned", set()), ("cfo-start", {"cfo_gt_ni"}),
    ("income-start", {"roa_increase", "cfo_gt_ni"}), ("prior-income-start", {"roa_increase"}),
    ("gross-start", {"gross_margin_increase"}), ("revenue-start", {"gross_margin_increase", "asset_turnover_increase"}),
    # The normalizer does not select a 3M fact into the annual CFO slot. The
    # existing annual operating-profit proxy is allowed and must remain labelled.
    ("cfo-quarter", set()),
    ("partial-legacy", {"roa_increase", "gross_margin_increase", "asset_turnover_increase"}),
    ("legacy", set()), ("zero-cfo", set()),
])
def test_original_duration_guards_only_dependent_components(case, missing):
    periods = source_periods(case)
    before = [p.to_dict() for p in periods]
    snapshot, reason = compute_piotroski_snapshot(periods)
    current, prior = dart_piotroski_inputs(periods)
    pure = compute_piotroski_f_score(current, prior)
    assert reason is None and snapshot is not None and pure is not None
    assert set(snapshot.missing_components) == missing
    assert snapshot.coverage == 9 - len(missing)
    assert dict(snapshot.components) == pure.criteria
    assert snapshot.f_score == pure.f_score
    assert snapshot.f_score == (7 if case == "zero-cfo" else snapshot.coverage)
    assert set(dict(snapshot.component_reasons)) == missing
    assert snapshot.cfo_proxy_used is (case == "cfo-quarter")
    if case == "cfo-quarter":
        assert next(p for p in periods if p.fiscal_year == 2025).operating_cash_flow is None
    assert snapshot.prior_fundamentals_revision == next(p.source_revision for p in periods if p.fiscal_year == 2024)
    assert PiotroskiSnapshot.from_dict(snapshot.to_dict()) == snapshot
    assert before == [p.to_dict() for p in periods]


def test_equal_unknown_scopes_are_not_a_verified_comparable_pair():
    assert compute_piotroski_snapshot(source_periods("unknown-scope")) == (None, "piotroski_requires_same_scope_currency_unit")


@pytest.mark.parametrize("change", ["valid", "prior-missing", "wrong-period", "basis"])
def test_company_document_pins_the_preserved_pair_not_just_any_evidence_member(change):
    base = flow_case("matching")
    periods = source_periods("cfo-start")
    snapshot, _ = compute_piotroski_snapshot(periods)
    # Keep both evidence pins even for a deliberately missing original period.
    source = SourceEvidence(source="synthetic SEC", section="fundamentals", revision="pair-fixture", member_revisions=tuple(p.source_revision for p in periods), as_of=base.pit_cutoff, health=EvidenceHealth.LIVE)
    evidence = replace(base.evidence, sections=(*tuple(s for s in base.evidence.sections if s.section != "fundamentals"), source))
    if change == "prior-missing":
        periods = tuple(p for p in periods if p.fiscal_year == 2025)
    if change == "wrong-period":
        snapshot = replace(snapshot, prior_period="2023FY")
    if change == "basis":
        snapshot = replace(snapshot, period_basis="LEGACY_UNVERIFIED_ACCOUNT_PERIODS")
    if change == "valid":
        document = replace(base, financial_periods=periods, piotroski=snapshot, evidence=evidence)
        assert document.piotroski.prior_fundamentals_revision == snapshot.prior_fundamentals_revision
    else:
        with pytest.raises(CompanyAnalysisContractError, match="piotroski"):
            replace(base, financial_periods=periods, piotroski=snapshot, evidence=evidence)


@pytest.mark.parametrize("value", [math.nan, math.inf, -math.inf, True])
def test_invalid_direct_cfo_never_becomes_operating_profit_proxy(value):
    score = compute_piotroski_f_score(replace(_perfect_current(), cfo=value), _weaker_prior())
    assert score.components_available == 7 and score.proxies_used == []
    assert {"cfo_positive", "cfo_gt_ni"} <= set(score.missing_criteria)


def test_overflow_turnover_is_unavailable_instead_of_a_passing_infinite_score():
    score = compute_piotroski_f_score(replace(_perfect_current(), sales=1e308, total_assets=1e-308), _weaker_prior())
    assert score.components_available == 8 and "asset_turnover_increase" in score.missing_criteria


@pytest.mark.parametrize(("start", "end"), [("2025-12-31", "2025-01-01"), ("2025-02-30", "2025-12-31"), ("20250101", "2025-12-31")])
def test_malformed_source_boundaries_cannot_pass_annual_positivity(start, end):
    score = compute_piotroski_f_score(replace(_perfect_current(), reported_flows=(ReportedFlow("net_income", "ANNUAL", start, end, 100),)), _weaker_prior())
    assert "ni_positive" in score.missing_criteria


@pytest.mark.parametrize("change", ["coverage", "reason", "boolean", "pin"])
def test_new_snapshot_cannot_hide_exclusion_or_coerce_a_boolean(change):
    snapshot, _ = compute_piotroski_snapshot(source_periods("cfo-start"))
    raw = snapshot.to_dict()
    if change == "coverage":
        raw["coverage"] = 9
    if change == "reason":
        raw["component_reasons"] = []
    if change == "boolean":
        raw["components"][0][1] = "false"
    if change == "pin":
        raw["prior_fundamentals_revision"] = None
    with pytest.raises(CompanyAnalysisContractError):
        PiotroskiSnapshot.from_dict(raw)
