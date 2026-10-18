"""The fundamentals section load (``build_dart_fundamentals_load``) — the KR analysis is the Rust
assembler now; this load stays for the financial comparison and the score fixtures."""
from __future__ import annotations

from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest
from stockbot.markets.kr.analysis.dart_analysis_loaders import build_dart_fundamentals_load
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    DartFinancialAccount,
    DartFinancialReport,
)
from stockbot.shared.contracts.company_analysis import StatementScope
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth


def _request() -> CompanyAnalysisRequest:
    return CompanyAnalysisRequest(
        symbol="005930",
        market="KR",
        fallback_name="삼성전자",
        pit_cutoff="2026-07-30T01:00:00+00:00",
        generator_revision="git:test",
    )


def _account(account_id: str, amount: float, prior: float | None = None):
    return DartFinancialAccount(
        statement_division="IS",
        statement_name="손익계산서",
        account_id=account_id,
        account_name=account_id,
        account_detail="-",
        current_name="제57기",
        current_amount=amount,
        current_accumulated_amount=None,
        prior_name="제56기",
        prior_amount=prior,
        prior_quarter_name=None,
        prior_quarter_amount=None,
        prior_accumulated_amount=None,
        before_prior_name=None,
        before_prior_amount=None,
        order=1,
    )


def _report() -> DartFinancialReport:
    return DartFinancialReport(
        receipt_no="20260331000123",
        report_code="11011",
        business_year=2025,
        corp_code="00126380",
        statement_scope=StatementScope.CONSOLIDATED,
        currency="KRW",
        accounts=(
            _account("ifrs-full_Revenue", 300_000_000, 280_000_000),
            _account("dart_OperatingIncomeLoss", 30_000_000, 20_000_000),
            _account("ifrs-full_ProfitLoss", 25_000_000, 18_000_000),
        ),
    )


def test_dart_fundamentals_loader_pins_each_report_revision() -> None:
    load = build_dart_fundamentals_load(
        _request(), reports=(_report(),), unit=1
    )

    assert load.evidence.section == "fundamentals"
    assert load.evidence.health is EvidenceHealth.LIVE
    assert load.payload[0].revenue == 300_000_000
    assert load.payload[0].source_revision in load.evidence.member_revisions
    assert load.evidence.coverage == load.payload[0].coverage


def _quarterly_report() -> DartFinancialReport:
    return DartFinancialReport(
        receipt_no="20251114000456",
        report_code="11014",  # 3Q (9개월 누적)
        business_year=2025,
        corp_code="00126380",
        statement_scope=StatementScope.CONSOLIDATED,
        currency="KRW",
        accounts=(
            _account("ifrs-full_Revenue", 225_000_000, 210_000_000),
            _account("dart_OperatingIncomeLoss", 22_000_000, 15_000_000),
            _account("ifrs-full_ProfitLoss", 18_000_000, 13_000_000),
        ),
    )


def test_dart_fundamentals_loader_dispatches_annual_and_quarterly_into_one_section() -> None:
    load = build_dart_fundamentals_load(
        _request(), reports=(_report(), _quarterly_report()), unit=1
    )

    by_type = {p.period_type: p for p in load.payload}
    assert by_type["ANNUAL"].period == "2025FY" and by_type["ANNUAL"].fiscal_quarter is None
    assert by_type["QUARTERLY"].period == "2025 3Q"
    assert by_type["QUARTERLY"].fiscal_quarter == 3
    assert by_type["QUARTERLY"].revenue == 225_000_000
    # 두 리포트 모두 evidence 로 pin 된다(provenance 무손실).
    for period in load.payload:
        assert period.source_revision in load.evidence.member_revisions
