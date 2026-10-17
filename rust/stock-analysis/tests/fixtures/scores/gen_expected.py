#!/usr/bin/env python3
"""Expected outputs of the company-analysis score formulas, for ``tests/scores_parity.rs``.

    C:\\stock\\venv-dev\\Scripts\\python.exe -X utf8 rust/stock-analysis/tests/fixtures/scores/gen_expected.py [--refresh-real]

Run from the worktree root (the script puts the root on ``sys.path``; no env file, no network).

**Frozen since the port (2026-10-18).** ``investment_sleeves.py``, ``metric_evaluations.py``,
``analysis_scores.py`` and ``tests/unit/test_investment_sleeves.py`` (the ``_rich_analysis`` builder
this script imports) are deleted after commit ``2014631f7``; ``horizon_scoring.py`` and
``financial_comparison.py`` stay. To regenerate, run this script in a worktree checked out at
``2014631f7`` (with a ``stockcore`` that has ``analysis_merged`` on ``PYTHONPATH`` for
``--refresh-real``) and copy the fixtures back.
Each case is one ``company_analysis.v1`` document; the script parses it the way
``scripts/ops/data_jobs/analysis_scores.py`` ``score_document`` does (``parse_company_analysis``) and
calls the three unchanged Python functions with that function's arguments — the decision cutoff is
the analysis's own ``pit_cutoff`` unless the case names another one (``FUTURE_DATA_BLOCKED`` is only
reachable that way; ``None`` is ``toss_account_ledger``'s call):

* ``build_horizon_decision_scores(analysis, decision_cutoff=cutoff)``
* ``[item.to_dict() for item in classify_investment_sleeves(analysis, decision_cutoff=cutoff)]``
  (a ``ValueError`` is recorded as ``investment_sleeves_error``)
* ``build_financial_comparison(analysis)``

and writes ``<case>.json`` = ``{name, about, decision_cutoff, input, expected}`` next to this file
(the JSON a ``json.dumps`` of the result gives — ints stay ints). ``expected`` holds the blocks the
case varies (``blocks_of``; all three for the base, sleeve, decision-cutoff and real cases) so the
fixtures stay under 2 MB. Inputs are the documents as stored:
a builder's ``CompanyAnalysis.to_dict()`` round-tripped through JSON, some with optional keys removed
to exercise ``from_dict`` defaults.

Sources: the Python unit tests' builders (``test_company_analysis``, ``test_investment_sleeves``,
``test_horizon_scoring``, ``test_financial_comparison``, ``test_sec_financial_flow``, the DART cash
receipt) and synthetic variants for every status and branch. ``real_*.json`` are stored analyses
(public company data) read once from the analysis lake through the installed ``stockcore``
(``analysis_deep_get`` — deep documents as stored; ``analysis_merged`` is used when the binding
has it), trimmed of sections the formulas do not read; later runs reuse their inputs and only
recompute the expectations, unless ``--refresh-real``.
"""
from __future__ import annotations

import argparse
import copy
import json
import sys
from collections.abc import Callable
from dataclasses import replace
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3].parent
sys.path.insert(0, str(ROOT))

from stockbot.analysis.filing_intelligence import (  # noqa: E402
    FILING_DIGEST_PROMPT_REVISION,
    build_filing_findings,
)
from stockbot.analysis.financial_comparison import build_financial_comparison  # noqa: E402
from stockbot.analysis.horizon_scoring import build_horizon_decision_scores  # noqa: E402
from stockbot.shared.contracts.company_analysis import (  # noqa: E402
    AnalysisReprocessingReceipt,
    CompanyAnalysis,
    DilutionEvent,
    DilutionProxy,
    DisclosureFact,
    FilingDigest,
    FilingFinding,
    FinancialPeriod,
    GovernanceEvents,
    InvestorFlowRow,
    InvestorFlowSeries,
    RepurchasePeriod,
    StatementScope,
    parse_company_analysis,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence  # noqa: E402
from stockbot.strategies.ranking.investment_sleeves import classify_investment_sleeves  # noqa: E402

REAL_LAKE = Path(r"C:\Users\ddolm\orca\stockbot-v3\data\lake\analysis")
REAL_SYMBOLS = (("KR", "005930"), ("US", "AAPL"))
#: Sections the formulas never read; a real document drops them to stay small.
REAL_DROP = ("consensus", "short_flow", "credit_balance", "institutional_ownership", "short_interest",
             "supply_snapshot", "upcoming_earnings")
#: How many of a real document's newest disclosures it keeps (in their stored order).
REAL_DISCLOSURES = 12
PIT = "pit"
HORIZON, SLEEVES, FINANCIAL = "horizon_decision_scores", "investment_sleeves", "financial_comparison"
ALL = (HORIZON, SLEEVES, FINANCIAL)


class Case:
    def __init__(self, name: str, about: str, analysis: CompanyAnalysis | dict[str, Any], *,
                 decision: str | None = PIT, mutate: Callable[[dict[str, Any]], None] | None = None,
                 blocks: tuple[str, ...] = ALL) -> None:
        self.name, self.about, self.analysis, self.decision, self.mutate = name, about, analysis, decision, mutate
        self.blocks = blocks

    def document(self) -> dict[str, Any]:
        raw = self.analysis.to_dict() if isinstance(self.analysis, CompanyAnalysis) else self.analysis
        doc = json.loads(json.dumps(raw, ensure_ascii=False))
        if self.mutate is not None:
            self.mutate(doc)
        return doc


# ── builders ─────────────────────────────────────────────────────────────────────────────────

def _base() -> CompanyAnalysis:
    from tests.unit.test_company_analysis import _analysis
    return _analysis()


def _rich() -> CompanyAnalysis:
    from tests.unit.test_investment_sleeves import _rich_analysis
    return _rich_analysis()


def with_section(analysis: CompanyAnalysis, section: str, revision: str, *members: str) -> CompanyAnalysis:
    """``analysis`` whose evidence pins ``revision`` (and ``members``) in ``section``."""
    sections = list(analysis.evidence.sections)
    for i, item in enumerate(sections):
        if item.section == section:
            pins = tuple(dict.fromkeys((*item.member_revisions, revision, *members)))
            sections[i] = replace(item, member_revisions=tuple(p for p in pins if p != item.revision))
            break
    else:
        sections.append(SourceEvidence(section=section, source="fixture", revision=revision,
                                       member_revisions=tuple(m for m in members if m != revision),
                                       as_of=analysis.pit_cutoff, health=EvidenceHealth.LIVE))
    return replace(analysis, evidence=replace(analysis.evidence, sections=tuple(sections)))


def with_periods(analysis: CompanyAnalysis, rows: tuple[FinancialPeriod, ...] | list[FinancialPeriod]) -> CompanyAnalysis:
    rows = tuple(rows)
    fundamentals = next(s for s in analysis.evidence.sections if s.section == "fundamentals")
    pinned = with_section(analysis, "fundamentals", fundamentals.revision,
                          *[row.source_revision for row in rows])
    return replace(pinned, financial_periods=rows)


def fc_period(year: int, quarter: int | None, revenue: Any, **kwargs: Any) -> FinancialPeriod:
    from tests.unit.test_financial_comparison import period
    return period(year, quarter, revenue, **kwargs)


def fc_history() -> tuple[FinancialPeriod, ...]:
    from tests.unit.test_financial_comparison import history
    return history()


def finding(fid: str, category: str, text: str, *, importance: str = "HIGH", basis: str | None = "BODY",
            **semantics: Any) -> FilingFinding:
    return FilingFinding(finding_id=fid, category=category, importance=importance, text=text,
                         evidence_basis=basis, source_locator=f"block:{fid[2:]}", **semantics)


def disclosure(analysis: CompanyAnalysis, receipt: str, findings: tuple[FilingFinding, ...] = (), *,
               filed_at: str = "2026-07-29T01:00:00+00:00", risk_level: str = "INFO", **extra: Any) -> DisclosureFact:
    return DisclosureFact(receipt_no=receipt, title=f"공시 {receipt}", filed_at=filed_at, risk_level=risk_level,
                          source_revision=analysis.disclosures[0].source_revision, document_status="PARSED",
                          findings=findings, **extra)


def digest(prompt_revision: str, *cited: str, created_at: str = "2026-07-30T00:00:00+00:00") -> FilingDigest:
    return FilingDigest(summary="원문 요약", keywords=("요약", "공시"), model="fixture",
                        prompt_revision=prompt_revision, source_doc_fingerprint="fp-0001",
                        created_at=created_at, cited_finding_ids=tuple(cited))


LEGACY_FINDINGS = (
    ("going_concern", "Management identified substantial doubt about the company's ability to continue as a going concern."),
    ("going_concern", "There is no substantial doubt about our ability to continue as a going concern."),
    ("going_concern", "These actions have alleviated substantial doubt about the Company's ability to continue."),
    ("going_concern", "If we cannot raise capital, there could be substantial doubt about our ability to continue as a going concern."),
    ("going_concern", "계속기업 존속능력에 대한 중요한 불확실성이 존재합니다."),
    ("going_concern", "계속기업 관련 불확실성은 없습니다."),
    ("going_concern", "Management\u00a0 identified\nsubstantial\x1cdoubt that exists today."),
    ("going_concern", "Going concern ......... 45"),
    ("going_concern", "사업연도 | 구분 | 감사인 | 감사의견 | 의견변형사유 | 계속기업 관련중요한 불확실성 | 강조사항 | 핵심감사사항"),
    ("going_concern_resolved", "Previously disclosed doubt was resolved."),
    ("listing", "On May 1, the Company received a deficiency notice from Nasdaq regarding the minimum bid price."),
    ("listing", "The Company regained compliance with the Nasdaq minimum bid price requirement."),
    ("listing", "Nasdaq notified the Company that it no longer meets the listing rule."),
    ("trading_status", "Trading was halted on the exchange pending news."),
    ("financial_restatement", "The audit committee concluded that the previously issued financial statements should no longer be relied upon."),
    ("financial_restatement", "Management identified a material weakness in internal control over financial reporting."),
    ("financial_restatement", "Amended and Restated Certificate of Incorporation"),
    ("financial_restatement", "The adoption will not require a restatement of prior periods."),
    ("financial_restatement", "If a material weakness exists we would restate our financial statements."),
    ("financial_restatement", "회사는 재무제표를 재작성하기로 결정하였습니다."),
    ("internal_control", "The material weakness previously reported has been remediated."),
    ("internal_control", "We have no material weaknesses."),
    ("internal_control", "We may identify a material weakness in the future."),
    ("internal_control", "내부통제의 중요한 취약점이 발견되었습니다."),
    ("dilution", "The Company issued 1,000,000 shares of common stock in a registered direct offering."),
    ("dilution", "유상증자 신주 발행 결정"),
    ("dilution", "①issued shares under the plan"),
    ("dilution", "Shares issued\u0301 today under the plan."),
    ("liquidity", "The Company has a working capital deficit of $3 million."),
    ("liquidity", "If revenue falls, we could face a working capital deficit."),
    ("debt", "The Company breached a financial covenant under its credit facility."),
    ("regulatory", "The FDA placed a clinical hold on the Phase 2 trial."),
    ("clinical", "The trial did not meet its primary endpoint."),
    ("clinical", "임상 3상 시험을 중단하기로 결정"),
    ("contract", "The Company entered into a supply agreement with a contract value of $3 million."),
    ("customer_concentration", "Our largest customer accounted for 40% of revenue."),
)


def legacy_findings(prefix: str) -> tuple[FilingFinding, ...]:
    rows = [finding(f"F-{prefix}{i:02d}", category, text, importance="CRITICAL" if i % 3 == 0 else "HIGH")
            for i, (category, text) in enumerate(LEGACY_FINDINGS)]
    rows.append(finding(f"F-{prefix}meta", "listing", "Item 3.01 Notice of Delisting", basis="METADATA"))
    rows.append(finding(f"F-{prefix}nobasis", "liquidity", "Cash and cash equivalents were $10 million.", basis=None))
    return tuple(rows)


def explicit_findings(prefix: str) -> tuple[FilingFinding, ...]:
    return (
        finding(f"F-{prefix}e1", "dilution", "Registered offering of 2,000,000 shares.", risk_level="RISK",
                confirmation_status="CONFIRMED", impact_direction="ADVERSE", extraction_revision="filing_semantics.v1"),
        finding(f"F-{prefix}e2", "contract", "Milestone payable to the company, partly offset by fees.",
                risk_level="CAUTION", confirmation_status="CONFIRMED", impact_direction="MIXED"),
        finding(f"F-{prefix}e3", "going_concern_resolved", "Doubt alleviated.", risk_level="INFO",
                confirmation_status="RESOLVED", impact_direction="FAVORABLE"),
        finding(f"F-{prefix}e4", "contract", "Customer shall pay $2 million.", confirmation_status="CONFIRMED",
                impact_direction="FAVORABLE"),
        finding(f"F-{prefix}e5", "inventory", "Inventory rose.", confirmation_status="CONFIRMED"),
        finding(f"F-{prefix}e6", "liquidity", "Liquidity unclear.", confirmation_status="UNKNOWN",
                impact_direction="UNKNOWN", risk_level="UNKNOWN"),
    )


def with_disclosures(analysis: CompanyAnalysis, *rows: DisclosureFact) -> CompanyAnalysis:
    return replace(analysis, disclosures=tuple(rows))


def flow_series(analysis: CompanyAnalysis, rows: list[tuple[str, Any, Any]], *, as_of: str | None = None,
                revision: str = "flow:r1") -> CompanyAnalysis:
    series = InvestorFlowSeries(as_of=as_of or analysis.pit_cutoff, source_revision=revision, source="fixture",
                                rows=tuple(InvestorFlowRow(date=d, foreign_net_qty=f, institution_net_qty=i)
                                           for d, f, i in rows))
    return replace(with_section(analysis, "investor_flow", revision), investor_flow=series)


FLOW_DATES = ("2026-07-22", "2026-07-23", "2026-07-24", "2026-07-27", "2026-07-28", "2026-07-29", "2026-07-30")


def full_technicals(analysis: CompanyAnalysis, **changes: Any) -> CompanyAnalysis:
    tech = replace(analysis.technicals, sma5=98.0, sma20=95.0, sma60=90.0, sma120=85.0, sma240=80.0,
                   rsi14=55.0, atr14=4.0, high_252=120.0, low_252=70.0, realized_vol_annual_pct=30.0)
    return replace(analysis, technicals=replace(tech, **changes))


def governance(analysis: CompanyAnalysis, *, events: tuple = (), proxies: tuple = (), repurchases: tuple = ()) -> CompanyAnalysis:
    blank = [("insider_trades", "none_in_window"), ("major_holders", "none_in_window"),
             ("treasury_events", "none_in_window")]
    if not events:
        blank.append(("dilution_events", "none_in_window"))
    gov = GovernanceEvents(as_of=analysis.pit_cutoff, source_revision="gov:r1", dilution_events=events,
                           repurchase_periods=repurchases, dilution_proxies=proxies, blank_reasons=tuple(blank))
    return replace(with_section(analysis, "governance", "gov:r1"), governance=gov)


def dilution_event(filed: str, *, pct: float | None, refix: bool = False) -> DilutionEvent:
    return DilutionEvent(kind="CONVERTIBLE_BOND", filed_date=filed, receipt_no=f"rcp-{filed}", new_shares=1000.0,
                         shares_vs_total_pct=pct, refix=refix, refix_floor_price=900.0 if refix else None)


def dilution_proxy(filed: str, pct: float) -> DilutionProxy:
    return DilutionProxy(period_start="2026-01-01", period_end="2026-03-31", filed_date=filed,
                         accession_number=f"acc-{filed}", basic_weighted_average_shares=100.0,
                         diluted_weighted_average_shares=100.0 + pct, incremental_dilutive_shares=pct,
                         dilution_pct=pct)


def repurchase(filed: str) -> RepurchasePeriod:
    return RepurchasePeriod(period_start="2026-01-01", period_end="2026-03-31", filed_date=filed,
                            accession_number=f"acc-r-{filed}", amount=1_000_000_000, shares=5_000.0)


def annual(year: int, revenue: Any, *, unit: int = 1_000_000, **values: Any) -> FinancialPeriod:
    return FinancialPeriod(period=f"{year}FY", period_type="ANNUAL", fiscal_year=year, fiscal_quarter=None,
                           statement_scope=StatementScope.CONSOLIDATED, currency="KRW", unit=unit,
                           source_revision=f"annual:{year}:{unit}", coverage=0.75, proxy_fields=(),
                           income_basis="ANNUAL", cash_flow_basis="ANNUAL", revenue=revenue, **values)


def drop(*path: str | int) -> Callable[[dict[str, Any]], None]:
    """A mutation removing the key at ``path`` (the last element) from the input document."""
    def run(doc: dict[str, Any]) -> None:
        node: Any = doc
        for key in path[:-1]:
            node = node[key]
        node.pop(path[-1], None)
    return run


def chain(*steps: Callable[[dict[str, Any]], None]) -> Callable[[dict[str, Any]], None]:
    def run(doc: dict[str, Any]) -> None:
        for step in steps:
            step(doc)
    return run


def drop_period_bases(doc: dict[str, Any]) -> None:
    for row in doc["financial_periods"]:
        row.pop("income_basis", None)
        row.pop("cash_flow_basis", None)


# ── cases ────────────────────────────────────────────────────────────────────────────────────

def cases() -> list[Case]:
    base, rich = _base(), _rich()
    out: list[Case] = [
        Case("kr_base", "test_company_analysis._analysis: no technicals, one disclosure without findings", base),
        Case("kr_rich", "test_investment_sleeves._rich_analysis: every sleeve RESEARCH_WATCH", rich),
        Case("kr_rich_decision_none", "toss_account_ledger's call: no decision cutoff", rich, decision=None),
        Case("kr_rich_decision_later", "a decision cutoff after the analysis", rich, decision="2026-08-01T09:00:00+09:00"),
        Case("kr_rich_decision_same_instant", "the pit cutoff's instant written in KST", rich,
             decision="2026-07-30T09:00:00+09:00"),
        Case("kr_rich_future", "decision cutoff before pit_cutoff: FUTURE_DATA_BLOCKED", rich,
             decision="2026-07-29T23:59:59+00:00"),
        Case("kr_rich_future_z", "decision cutoff with Z before pit_cutoff", rich, decision="2026-07-29T00:00:00Z"),
        Case("kr_rich_decision_unparseable", "unparseable decision cutoff: horizon blocked, sleeves ValueError",
             rich, decision="not-a-time"),
        Case("kr_rich_decision_naive", "naive decision cutoff: horizon blocked, sleeves ValueError", rich,
             decision="2026-07-31T00:00:00"),
        Case("kr_negative_multiples", "test_horizon_scoring: negative PER/PBR are not cheap",
             replace(rich, valuation=replace(rich.valuation, per=-5.0, pbr=-1.0))),
        Case("kr_no_snapshot", "no market snapshot: empty price receipt, no gap",
             replace(base, market_snapshot=None)),
    ]
    annual_row = rich.financial_periods[0]
    out.append(Case("kr_low_coverage_piotroski", "test_horizon_scoring: piotroski 1/1 is missing evidence",
                    replace(rich, financial_periods=(replace(annual_row, free_cash_flow=None, roa_pct=None,
                                                             operating_cash_flow=None),),
                            piotroski=replace(rich.piotroski, f_score=1, coverage=1,
                                              components=(("positive_roa", True),),
                                              missing_components=("remaining_eight",)))))
    out.append(Case("kr_piotroski_partial", "piotroski 5/7: Buffett lacks full coverage, Burry survives",
                    replace(rich, piotroski=replace(rich.piotroski, f_score=5, coverage=7),
                            valuation=replace(rich.valuation, per=30.0, pbr=1.0))))

    # Sleeves (test_investment_sleeves) and capital risk.
    weak_annual = replace(annual_row, revenue_yoy_pct=-10.0, free_cash_flow=-1.0, roa_pct=-2.0,
                          debt_ratio_pct=250.0, gross_margin_pct=10.0)
    out.append(Case("sleeves_weak", "test_investment_sleeves: weak facts are NO_MATCH", replace(
        rich, financial_periods=(weak_annual,), valuation=replace(rich.valuation, per=60.0, pbr=8.0),
        technicals=replace(rich.technicals, price=50.0, sma60=80.0),
        derived_metrics=replace(rich.derived_metrics, drawdown=replace(
            rich.derived_metrics.drawdown, drawdown_from_high_pct=-5.0)),
        piotroski=replace(rich.piotroski, f_score=2))))
    out.append(Case("sleeves_sparse", "test_investment_sleeves: missing axes are INSUFFICIENT_DATA", replace(
        base, financial_periods=(), valuation=None, technicals=None, derived_metrics=None, piotroski=None)))
    out.append(Case("sleeves_capital_risk", "a CRITICAL disclosure is counter evidence for every sleeve",
                    with_disclosures(rich, disclosure(rich, "20260729000999", risk_level="CRITICAL"))))

    # Filing findings (test_horizon_scoring) and legacy re-assessment.
    def with_findings(findings: tuple[FilingFinding, ...], *, blocks: tuple[str, ...] = (), **extra: Any) -> CompanyAnalysis:
        return with_disclosures(rich, disclosure(rich, "20260814003665", findings,
                                                 deterministic_block_reasons=blocks, **extra))

    header = finding("F-legacy-header", "going_concern",
                     "사업연도 | 구분 | 감사인 | 감사의견 | 의견변형사유 | 계속기업 관련중요한 불확실성 | 강조사항 | 핵심감사사항",
                     importance="CRITICAL")
    out.append(Case("filing_audit_header", "test_horizon_scoring: legacy audit header is a REFERENCE",
                    with_findings((header,))))
    charter = finding("F-charter", "financial_restatement", "Amended and Restated Certificate of Incorporation",
                      importance="CRITICAL")
    stale = digest("filing_digest.v1", "F-charter")
    stale_case = with_disclosures(rich, disclosure(rich, "20260814003665", (charter,), risk_level="CRITICAL",
                                                   llm_digest=stale))
    out.append(Case("filing_charter_stale_digest", "corporate restatement; digest of an old prompt is withheld",
                    stale_case))
    out.append(Case("filing_charter_current_digest", "current digest citing its findings is kept",
                    with_disclosures(rich, disclosure(rich, "20260814003665", (charter,), risk_level="CRITICAL",
                                                      llm_digest=digest(FILING_DIGEST_PROMPT_REVISION, "F-charter")))))
    out.append(Case("filing_digest_obsolete_cite", "current prompt citing an unknown finding is stale",
                    with_disclosures(rich, disclosure(rich, "20260814003665", (charter,),
                                                      llm_digest=digest(FILING_DIGEST_PROMPT_REVISION, "F-other")))))
    out.append(Case("filing_digest_no_cites", "current digest without citations",
                    with_disclosures(rich, disclosure(rich, "20260814003665", (charter,),
                                                      llm_digest=digest(FILING_DIGEST_PROMPT_REVISION)))))
    benign = build_filing_findings("The Company entered into an agreement with a contract value of $3 million.",
                                   receipt_no="contract")
    dangerous = build_filing_findings(
        "Management identified substantial doubt about the company's ability to continue as a going concern.",
        receipt_no="actual")
    out.append(Case("filing_contract_benign", "extracted contract finding: risk UNKNOWN", with_findings(benign)))
    out.append(Case("filing_going_concern", "extracted going-concern finding: rank 4 caps",
                    with_findings(dangerous)))
    out.append(Case("filing_blocked", "a current deterministic block blocks every horizon",
                    with_findings(benign, blocks=("SEC_8K_ITEM_4.02",))))
    out.append(Case("filing_legacy_mix", "legacy findings of every category re-assessed (more than eight rank>=3)",
                    with_disclosures(rich, disclosure(rich, "20260720000001", legacy_findings("L")))))
    old_block = disclosure(rich, "20260101000002", (
        finding("F-unk1", "sec_8k_unknown_item", "Item 9.99 unknown", filing_item="9.99"),
        finding("F-unk2", "sec_8k_unknown_item", "Item 9.99 repeated", filing_item="9.99"),
    ), filed_at="2026-01-01T00:00:00+00:00", risk_level="RISK",
        filing_items=("deterministic_block:SEC_8K_ITEM_3.01", "2.02"))
    old_reasons = disclosure(rich, "20260102000003", (), filed_at="2026-01-02T00:00:00Z", risk_level="CAUTION",
                             deterministic_block_reasons=("KRX_DESIGNATION",))
    explicit = disclosure(rich, "20260725000004", explicit_findings("X"),
                          llm_digest=digest(FILING_DIGEST_PROMPT_REVISION, "F-Xe1", "F-Xe3"))
    out.append(Case("filing_explicit_and_stale_blocks", "explicit semantics, current digest, stale block reasons",
                    with_disclosures(rich, explicit, old_block, old_reasons)))
    out.append(Case("filing_resolved_only", "only a resolved fact: rank 1",
                    with_findings((finding("F-res", "going_concern", "These steps have alleviated substantial doubt.",
                                           importance="CRITICAL"),))))
    out.append(Case("filing_after_cutoff_same_day", "a filing after the cutoff instant on the same UTC day still "
                    "blocks (the gate's age is in UTC dates)",
                    with_disclosures(rich, disclosure(rich, "20260801000005", (), filed_at="2026-07-31T00:00:00+09:00",
                                                      deterministic_block_reasons=("SAME_DAY",)))))
    out.append(Case("filing_next_day", "a filing on the next UTC day is not current (stale reason)",
                    with_disclosures(rich, disclosure(rich, "20260801000006", (), filed_at="2026-07-31T01:00:00+00:00",
                                                      deterministic_block_reasons=("NEXT_DAY",)))))

    # Technicals, gaps and grades.
    full = full_technicals(rich)
    out.append(Case("tech_full_ordered", "five stacked moving averages, 252-day range, volatility", full))
    out.append(Case("tech_extreme_atr", "ATR >= 12% of the price caps intraday",
                    full_technicals(rich, atr14=10_000.0)))
    gap8 = replace(full, market_snapshot=replace(full.market_snapshot, regular_close=80_000.0))
    out.append(Case("gap_down_8pct", "regular close 80,000 against 70,100: >= 8% gap caps", gap8))
    gap4 = replace(full, market_snapshot=replace(full.market_snapshot, regular_close=74_000))
    out.append(Case("gap_down_4pct", "integer regular close 74,000: 4-8% gap caps", gap4))
    out.append(Case("gap_up", "regular close below the price: warning only",
                    replace(full, market_snapshot=replace(full.market_snapshot, regular_close=65_000.0,
                                                          price_session="AFTER_HOURS", expected_session="REGULAR",
                                                          price_source="kis_quote", price_status="CLOSE"))))
    out.append(Case("tech_two_averages", "two moving averages only", replace(
        rich, technicals=replace(rich.technicals, sma20=85.0, rsi14=72.0))))
    out.append(Case("tech_rsi_extreme", "RSI outside 30-75, high volatility, int prices", replace(
        rich, technicals=replace(rich.technicals, rsi14=85, realized_vol_annual_pct=70, sma5=101, sma20=99,
                                 high_252=70_100, low_252=50_000))))

    # Investor flow.
    def settled(values: list[tuple[Any, Any]], **kwargs: Any) -> CompanyAnalysis:
        rows = [(d, f, i) for d, (f, i) in zip(FLOW_DATES, values, strict=False)]
        return flow_series(full, rows, **kwargs)

    out.append(Case("flow_neutral", "test_horizon_scoring: five settled observations net zero, forming day excluded",
                    settled([(100.0, -100.0)] * 6 + [(1_000_000.0, 1_000_000.0)])))
    out.append(Case("flow_positive_int", "integer quantities, net buying",
                    settled([(1200, 300), (-100, 50), (400, 0), (7000, -20), (300, 300), (5, 5)])))
    out.append(Case("flow_mixed_types", "int and float quantities mixed in the sum",
                    settled([(100, 0.5), (200, 1), (-3_000_000_000, 1.25), (5_000_000_000, 2), (3, 4), (2.5, 7)])))
    out.append(Case("flow_negative", "net selling",
                    settled([(-100.0, -50.0), (-1.0, 0.0), (2.0, -3.0), (-5.0, 1.0), (-7.0, -7.0), (0.0, 0.0)])))
    out.append(Case("flow_unknown_actor", "test_horizon_scoring: a missing actor is not zero",
                    settled([(100.0, -100.0)] * 4 + [(100.0, None), (1.0, 1.0)])))
    out.append(Case("flow_short", "fewer than five settled days", settled([(1.0, 1.0)] * 3)))
    out.append(Case("flow_after_cutoff", "a flow series observed after the analysis cutoff is invisible",
                    settled([(1.0, 1.0)] * 6, as_of="2026-07-30T01:00:00+00:00")))
    out.append(Case("flow_early_as_of", "a flow observed the evening before: its Seoul day bounds the window",
                    settled([(1.0, 2.0)] * 6, as_of="2026-07-29T14:00:00Z")))
    out.append(Case("flow_us_market", "a US analysis never reads KR settled flow", replace(
        settled([(1.0, 1.0)] * 6), identity=replace(rich.identity, market="US"),
        evidence=replace(settled([(1.0, 1.0)] * 6).evidence, market="US"))))

    # Governance and capital allocation.
    gov_base = full_technicals(rich)
    out.append(Case("gov_material_refix", "recent refixable convertible: material dilution",
                    governance(gov_base, events=(dilution_event("2026-03-02", pct=2.0, refix=True),),
                               proxies=(dilution_proxy("2026-05-01", 1.0),),
                               repurchases=(repurchase("2026-04-30"),))))
    out.append(Case("gov_present", "recent small dilution: present, not material",
                    governance(gov_base, events=(dilution_event("2026-06-01", pct=2.0),
                                                 dilution_event("2025-01-01", pct=None)))))
    out.append(Case("gov_proxy_material", "EPS denominator dilution >= 5%",
                    governance(gov_base, proxies=(dilution_proxy("2026-05-01", 6.0),))))
    out.append(Case("gov_repurchase_only", "repurchases without dilution",
                    governance(gov_base, repurchases=(repurchase("2026-04-30"),)),
                    mutate=drop("governance", "dilution_proxies")))
    out.append(Case("gov_old_and_future", "events older than 730 days or after the cutoff are not recent",
                    governance(gov_base, events=(dilution_event("2026-08-15", pct=9.0),
                                                 dilution_event("2023-01-01", pct=9.0, refix=True)),
                               repurchases=(repurchase("2020-01-01"),)),
                    mutate=drop("governance", "dilution_events", 0, "refix")))
    out.append(Case("gov_empty", "governance with every axis blank", governance(gov_base),
                    mutate=chain(drop("governance", "repurchase_periods"), drop("governance", "dilution_proxies"))))

    # Sectors and long-term balance sheet.
    fin_identity = replace(rich.identity, sector="금융업", industry="은행")
    out.append(Case("finance_sector", "FINANCE sector: equity to assets", replace(rich, identity=fin_identity)))
    out.append(Case("finance_sector_low_equity", "FINANCE sector: thin equity", replace(
        rich, identity=replace(rich.identity, sector="Financial Services", industry=None),
        financial_periods=(replace(annual_row, total_equity=30_000_000.0),))))
    out.append(Case("balance_net_debt", "net debt and weak ratios", replace(
        rich, financial_periods=(replace(annual_row, debt_ratio_pct=120, current_ratio_pct=90.5, net_debt=5_000),))))
    history_rows = (
        annual(2025, 300_000_000.0, revenue_yoy_pct=25.0, operating_profit_yoy_pct=-40.0, net_income_yoy_pct=12.5,
               free_cash_flow=-1.0, roa_pct=12.0, operating_cash_flow=10.0, net_income=-20.0, debt_ratio_pct=160.0),
        annual(2024, 240_000_000.0),
        annual(2023, 250_000_000.0),
        annual(2022, 1_000, unit=1),
        annual(2021, 200_000_000),
        annual(2020, 150_000_000.0),
    )
    out.append(Case("annual_history", "five comparable years: CAGR and non-declining steps",
                    with_periods(rich, history_rows)))
    out.append(Case("annual_history_short", "two comparable years: no CAGR", with_periods(rich, history_rows[:2])))
    long_partial = replace(with_periods(base, (replace(base.financial_periods[0], revenue_yoy_pct=8.0),)),
                           business_facts=(), disclosures=(), news=())
    out.append(Case("long_term_partial_coverage", "coverage under 0.75 caps grade A",
                    replace(long_partial, missing_capabilities=())))

    # Reprocessing and the completed daily basis.
    from tests.unit.test_company_analysis import _completed, _pinning
    market = _completed(base.market_snapshot)
    basis = market.daily_basis
    market = replace(market, daily_basis=replace(basis, exclusions=(("2026-07-30", "FORMING"),)))
    basis = market.daily_basis
    reprocessed = replace(base, evidence=_pinning(base.evidence, market), market_snapshot=market,
                          reprocessing=AnalysisReprocessingReceipt(
                              parent_analysis_id="analysis-005930-0", reprocessed_at="2026-08-02T00:00:00+00:00",
                              policy_revision="fixture-policy", basis_revision=basis.revision))
    out.append(Case("daily_basis_reprocessing", "completed daily basis and a reprocessing receipt (defaults dropped)",
                    reprocessed, mutate=chain(drop("market_snapshot", "daily_basis", "blank_reason"),
                                              drop("market_snapshot", "daily_basis", "schema_version"))))

    # Financial comparison (test_financial_comparison rows inside a contract-valid analysis).
    hist = fc_history()
    fc = [
        ("fin_history", "quarters, YTD differences, Q4 from annual", hist, None),
        ("fin_history_reversed", "input order does not move the anchor", tuple(reversed(hist)), None),
        ("fin_annual_ytd_only", "annual and YTD values never stand in for quarters", (
            fc_period(2025, None, 1000),
            fc_period(2025, 2, 300, cash=30, income_basis="YTD_CUMULATIVE", cash_basis="YTD_CUMULATIVE"),
            fc_period(2026, 2, 900, cash=90, income_basis="YTD_CUMULATIVE", cash_basis="YTD_CUMULATIVE")), None),
        ("fin_four_quarters", "four reported quarters without an annual", (
            fc_period(2025, 3, 300), fc_period(2025, 4, 400), fc_period(2026, 1, 400), fc_period(2026, 2, 500)), None),
        ("fin_incomplete", "a new quarter never falls back to an old annual",
         (fc_period(2025, None, 1000), fc_period(2026, 2, 500)), None),
        ("fin_units", "declared units scaled, Q4 = annual - three quarters", (
            fc_period(2025, None, 1, unit=1000), fc_period(2025, 1, 100), fc_period(2025, 2, 200),
            fc_period(2025, 3, 300), fc_period(2026, 1, 400)), None),
        ("fin_scope_separate", "scopes are never combined",
         (fc_period(2025, None, 1000), fc_period(2026, 1, 400, scope=StatementScope.SEPARATE)), None),
        ("fin_currency_usd", "currencies are never combined",
         (fc_period(2025, None, 1000), fc_period(2026, 1, 400, currency="USD")), None),
        ("fin_duplicate_quarter", "a duplicate fiscal quarter is not chosen by order",
         (*hist, replace(hist[-1], period="2026Q2-correction", revenue=900,
                         source_revision="correction-without-adoption")), None),
        ("fin_cash_conversion_zero", "zero TTM profit: non-positive denominator",
         tuple(replace(fc_period(2025, q, 250), net_income=0 / 4) for q in (1, 2, 3, 4)), None),
        ("fin_cash_conversion_negative", "negative TTM profit",
         tuple(replace(fc_period(2025, q, 250), net_income=-10 / 4) for q in (1, 2, 3, 4)), None),
        ("fin_unlabelled_income", "unlabelled income basis is not assumed",
         (fc_period(2025, None, 1000, income_basis=""),), None),
        ("fin_unlabelled_cash", "unlabelled cash basis is not assumed",
         (fc_period(2025, None, 1000, cash_basis=""),), None),
        ("fin_unlabelled_quarter", "an unlabelled quarter is unverified",
         (fc_period(2025, 1, 100, cash_basis=""), fc_period(2025, 2, 100, income_basis="")), None),
        ("fin_proxy", "a proxy input is PROXY_INPUT, status PARTIAL", (
            fc_period(2025, 1, 250), fc_period(2025, 2, 250), fc_period(2025, 3, 250),
            replace(fc_period(2025, 4, 250), proxy_fields=("operating_cash_flow",))), None),
        ("fin_unknown_scope", "unknown scope is never ready",
         (fc_period(2025, None, 1000, scope=StatementScope.UNKNOWN),), None),
        ("fin_nonfinite", "overflowing sums stay missing",
         tuple(fc_period(2025, q, 1e308) for q in (1, 2, 3, 4)), None),
        ("fin_empty", "no financial periods", (), None),
        ("fin_ytd_without_predecessor", "a YTD quarter without its predecessor", (
            fc_period(2025, 2, 300, cash=30, income_basis="YTD_CUMULATIVE", cash_basis="YTD_CUMULATIVE"),
            fc_period(2025, 3, 450, cash=40, income_basis="YTD_CUMULATIVE", cash_basis="YTD_CUMULATIVE")), None),
        ("fin_annual_ytd_basis", "an annual with a YTD cash basis is not a declared annual", (
            fc_period(2025, None, 1000, cash_basis="YTD_CUMULATIVE"), fc_period(2025, 1, 100),
            fc_period(2025, 2, 200), fc_period(2025, 3, 300)), None),
        ("fin_int_amounts", "integer amounts beyond 2^53 and units: exact int products, fsum in floats", (
            FinancialPeriod(period="2025Q1", period_type="QUARTERLY", fiscal_year=2025, fiscal_quarter=1,
                            statement_scope=StatementScope.CONSOLIDATED, currency="KRW", unit=1000,
                            source_revision="int:2025Q1", coverage=1, proxy_fields=(),
                            income_basis="QUARTER_3M", cash_flow_basis="QUARTER_3M",
                            revenue=12_345_678_901_234_567, operating_profit=3, net_income=-7,
                            operating_cash_flow=9_007_199_254_740_993, free_cash_flow=0, interest_paid=1),
            *(FinancialPeriod(period=f"2025Q{q}", period_type="QUARTERLY", fiscal_year=2025, fiscal_quarter=q,
                              statement_scope=StatementScope.CONSOLIDATED, currency="KRW", unit=1,
                              source_revision=f"int:2025Q{q}", coverage=1, proxy_fields=(),
                              income_basis="QUARTER_3M", cash_flow_basis="QUARTER_3M",
                              revenue=1_000 * q, operating_profit=10 * q, net_income=5 * q,
                              operating_cash_flow=7 * q, free_cash_flow=3 * q, interest_paid=q)
              for q in (2, 3, 4))), None),
        ("fin_dropped_bases", "stored periods without basis keys read as unlabelled", hist, drop_period_bases),
    ]
    for name, about, rows, mutate in fc:
        out.append(Case(name, about, with_periods(base, rows), mutate=mutate))

    # DART cash-flow derivation receipt (test_financial_comparison's round trip).
    from stockbot.markets.kr.analysis.dart_analysis_loaders import build_dart_fundamentals_load
    from tests.unit.test_company_analysis import _analysis_with_contract_finding
    from tests.unit.test_dart_analysis_loaders import _request
    from tests.unit.test_dart_company_fundamentals import _quarterly_report
    dart_base = _analysis_with_contract_finding()
    load = build_dart_fundamentals_load(replace(_request(), pit_cutoff=dart_base.pit_cutoff), reports=(
        _quarterly_report("11012", cumulative_cfo=3600), _quarterly_report("11013", cumulative_cfo=1500)), unit=1)
    sections = tuple(replace(load.evidence, member_revisions=tuple(dict.fromkeys(
        (*load.evidence.member_revisions, source.revision, *source.member_revisions))))
        if source.section == "fundamentals" else source for source in dart_base.evidence.sections)
    out.append(Case("dart_cash_derivation", "DART quarterly cash-flow derivation receipt", replace(
        dart_base, analysis_id="analysis-dart-cash-receipt", financial_periods=load.payload,
        evidence=replace(dart_base.evidence, sections=sections))))

    # SEC flow receipts (test_sec_financial_flow.flow_case), US documents.
    from tests.unit.test_sec_financial_flow import flow_case
    for name in US_FLOW_CASES:
        out.append(Case(f"us_flow_{name.replace('-', '_')}", f"test_sec_financial_flow.flow_case({name!r})",
                        flow_case(name)))
    for case in out:
        case.blocks = blocks_of(case.name)
    return out


#: The ``flow_case`` shapes whose receipts reach a different branch of the comparison: direct
#: quarters, a capex/OCF duration mismatch (free cash flow's derived reason), an unresolved income
#: YTD (the field's own reason), a YTD start mismatch, an annual whose interest duration differs.
US_FLOW_CASES = ("matching", "capex-ytd", "income-ytd", "different-ytd-start", "annual-duration-mismatch")


def blocks_of(name: str) -> tuple[str, ...]:
    """The blocks a case's expectations keep (the 2 MB fixture budget): the ones its inputs vary."""
    if name.startswith(("fin_", "dart_")) or (name.startswith("us_flow_") and name != "us_flow_matching"):
        return (FINANCIAL,)
    if name.startswith(("filing_", "gov_", "gap_", "tech_", "annual_", "long_term_", "finance_", "balance_")):
        return (HORIZON, SLEEVES)
    if name.startswith("flow_"):
        return (HORIZON,)
    return ALL


# ── real documents ───────────────────────────────────────────────────────────────────────────

def trim_real(doc: dict[str, Any]) -> dict[str, Any]:
    for key in REAL_DROP:
        if key in doc:
            doc[key] = None
    reprocessing = doc.get("reprocessing") or {}
    if doc.get("us_research") is not None and reprocessing.get("schema_version") != "analysis_reprocessing.v2":
        doc["us_research"] = None
    doc["news"] = (doc.get("news") or [])[:3]
    rows = doc.get("disclosures") or []
    newest = set(sorted(range(len(rows)), key=lambda i: str(rows[i].get("filed_at") or ""), reverse=True)[:REAL_DISCLOSURES])
    doc["disclosures"] = [row for i, row in enumerate(rows) if i in newest]
    doc["business_facts"] = (doc.get("business_facts") or [])[:2]
    flow = doc.get("investor_flow")
    if isinstance(flow, dict) and isinstance(flow.get("rows"), list):
        flow["rows"] = flow["rows"][-10:]
    gov = doc.get("governance")
    if isinstance(gov, dict):
        for axis in ("insider_trades", "major_holders", "treasury_events"):
            if isinstance(gov.get(axis), list) and gov[axis]:
                gov[axis] = gov[axis][:3]
    return doc


def read_real() -> list[Case]:
    try:
        import stockcore
    except ImportError:
        print("stockcore not installed — no real documents", file=sys.stderr)
        return []
    if not hasattr(stockcore, "analysis_deep_get") or not REAL_LAKE.is_dir():
        print("analysis_deep_get / lake missing — no real documents", file=sys.stderr)
        return []
    out = []
    for market, symbol in REAL_SYMBOLS:
        text = stockcore.analysis_deep_get(str(REAL_LAKE), market, symbol, analysis_id=None)
        if text is None:
            continue
        merged = "deep only"
        if hasattr(stockcore, "analysis_merged"):
            _key, rows = stockcore.analysis_merged(str(REAL_LAKE), market, [(symbol, text)])
            if rows and rows[0][1] is not None:
                text, merged = rows[0][1], "merged over stage 1"
        doc = trim_real(json.loads(text))
        try:
            parse_company_analysis(copy.deepcopy(doc))
        except Exception as exc:  # a trimmed document must still be contract-valid
            print(f"real {market}/{symbol} skipped: {type(exc).__name__}: {exc}", file=sys.stderr)
            continue
        out.append(Case(f"real_{market.lower()}_{symbol.lower()}",
                        f"stored analysis {market}/{symbol} ({merged}), unread sections dropped", doc))
    return out


def stored_real() -> list[Case]:
    out = []
    for path in sorted(HERE.glob("real_*.json")):
        fixture = json.loads(path.read_text(encoding="utf-8"))
        out.append(Case(fixture["name"], fixture["about"], fixture["input"]))
    return out


# ── output ───────────────────────────────────────────────────────────────────────────────────

def expected(doc: dict[str, Any], cutoff: str | None, blocks: tuple[str, ...]) -> dict[str, Any]:
    analysis = parse_company_analysis(copy.deepcopy(doc))
    result: dict[str, Any] = {}
    if HORIZON in blocks:
        result[HORIZON] = build_horizon_decision_scores(analysis, decision_cutoff=cutoff)
    if FINANCIAL in blocks:
        result[FINANCIAL] = build_financial_comparison(analysis)
    if SLEEVES in blocks:
        try:
            result[SLEEVES] = [
                item.to_dict() for item in classify_investment_sleeves(analysis, decision_cutoff=cutoff)
            ]
        except ValueError as exc:
            result["investment_sleeves_error"] = f"{type(exc).__name__}: {exc}"
    return json.loads(json.dumps(result, ensure_ascii=False, allow_nan=False))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--refresh-real", action="store_true", help="read the real documents from the lake again")
    args = parser.parse_args()
    real = read_real() if args.refresh_real or not list(HERE.glob("real_*.json")) else stored_real()
    written: set[str] = set()
    total = 0
    for case in [*cases(), *real]:
        doc = case.document()
        cutoff = doc["pit_cutoff"] if case.decision == PIT else case.decision
        fixture = {"name": case.name, "about": case.about, "decision_cutoff": cutoff, "input": doc,
                   "expected": expected(doc, cutoff, case.blocks)}
        text = json.dumps(fixture, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)
        path = HERE / f"{case.name}.json"
        if path.name in written:
            raise SystemExit(f"duplicate case name {case.name}")
        path.write_text(text + "\n", encoding="utf-8", newline="\n")
        written.add(path.name)
        total += len(text.encode("utf-8")) + 1
    for stale in HERE.glob("*.json"):
        if stale.name not in written:
            stale.unlink()
    print(f"{len(written)} fixtures, {total / 1024:.0f} KiB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
