"""OpenDART financial reports → the ``fundamentals`` section load (pure).

The KR company analysis itself is the Rust assembler ``stock-analysis company-kr`` (T4.1-KR,
2026-10-18), which reads the lakes; the retired Python producer's other loaders (identity,
business, disclosures) went with it. :func:`build_dart_fundamentals_load` stays: the financial
comparison's tests and the score fixtures' generator (``rust/stock-analysis/tests/fixtures/scores/
gen_expected.py``) build KR periods with it.
"""
from __future__ import annotations

import hashlib
import json

from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest, SectionLoad
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    _QUARTERLY_REPORT_META,
    DartFinancialReport,
    normalize_dart_annual_report,
    normalize_dart_quarterly_report,
    resolve_quarterly_cash_flow_basis,
)
from stockbot.shared.contracts.company_analysis import FinancialPeriod
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence


def _digest(prefix: str, value: object) -> str:
    encoded = json.dumps(
        value, ensure_ascii=False, sort_keys=True, separators=(",", ":")
    ).encode("utf-8")
    return f"{prefix}_{hashlib.sha256(encoded).hexdigest()[:24]}"


def build_dart_fundamentals_load(
    request: CompanyAnalysisRequest,
    *,
    reports: tuple[DartFinancialReport, ...],
    unit: int,
) -> SectionLoad[tuple[FinancialPeriod, ...]]:
    if not reports:
        raise ValueError("DART financial reports must not be empty")
    corp_codes = {report.corp_code for report in reports}
    if len(corp_codes) != 1:
        raise ValueError("DART financial reports contain mixed corp_code")
    # 연간(11011)과 분기/반기(11013/11012/11014)를 report_code 로 명시 디스패치해 하나의 fundamentals
    # 섹션에 함께 담는다. 정규화 구현은 공용 코어(_normalize_dart_period)를 재사용해 이원화가 없다.
    # 알 수 없는 코드는 else 로 흘려 재무 전체를 죽이지 않고 그 자리서 명시적으로 거부한다(§3-J).
    def _to_period(report: DartFinancialReport) -> FinancialPeriod:
        if report.report_code == "11011":
            return normalize_dart_annual_report(report, unit=unit)
        if report.report_code in _QUARTERLY_REPORT_META:
            return normalize_dart_quarterly_report(report, unit=unit)
        raise ValueError(f"unsupported DART report_code for analysis: {report.report_code}")

    # 분기 현금흐름은 DART 가 **연초 누적**으로만 준다 — 같은 사업연도 형제 분기가 이 묶음에
    # 있으면 차분해 3개월로 정정하고, 없으면 누적인 채로 라벨을 남긴다(SC-4).
    periods = resolve_quarterly_cash_flow_basis(
        tuple(_to_period(report) for report in reports)
    )
    period_names = [period.period for period in periods]
    if len(period_names) != len(set(period_names)):
        raise ValueError("DART financial reports contain duplicate periods")
    members = tuple(period.source_revision for period in periods)
    revision = _digest(
        "dart_financial_manifest",
        {"symbol": request.symbol, "members": members},
    )
    return SectionLoad(
        evidence=SourceEvidence(
            source="opendart_full_financial",
            section="fundamentals",
            revision=revision,
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=sum(period.coverage for period in periods) / len(periods),
        ),
        payload=periods,
    )


__all__ = ["build_dart_fundamentals_load"]
