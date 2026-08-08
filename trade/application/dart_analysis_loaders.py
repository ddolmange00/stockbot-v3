"""Pure adapters from official OpenDART records into CompanyAnalysis section loads."""
from __future__ import annotations

import hashlib
import json
from datetime import datetime

from trade.application.produce_company_analysis import CompanyAnalysisRequest, SectionLoad
from trade.observe.providers.dart_client import DartApiError
from trade.observe.providers.dart_company_fundamentals import (
    _QUARTERLY_REPORT_META,
    DartCompanyProfile,
    DartFinancialReport,
    normalize_dart_annual_report,
    normalize_dart_quarterly_report,
    resolve_quarterly_cash_flow_basis,
)
from trade.observe.providers.dart_document_metrics import (
    load_preliminary_earnings_cached,
    load_supply_contract_cached,
    title_wants_earnings_metrics,
    title_wants_supply_metrics,
)
from trade.shared.contracts.company_analysis import (
    AnalysisFact,
    CompanyIdentity,
    DisclosureFact,
    FinancialPeriod,
)
from trade.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence
from trade.strategy.signals.fundamentals.dart_disclosure import (
    DisclosureRecord,
    classify_disclosure,
)
from trade.strategy.signals.fundamentals.dart_disclosure_enrich import (
    dart_viewer_url,
    enrich_disclosure_title,
    sort_enriched_key,
)


def _digest(prefix: str, value: object) -> str:
    encoded = json.dumps(
        value, ensure_ascii=False, sort_keys=True, separators=(",", ":")
    ).encode("utf-8")
    return f"{prefix}_{hashlib.sha256(encoded).hexdigest()[:24]}"


def _url(value: str | None) -> str | None:
    if value is None or not value.strip():
        return None
    text = value.strip()
    return text if text.startswith(("https://", "http://")) else f"https://{text}"


def _date(value: str | None) -> str | None:
    if value is None:
        return None
    parsed = datetime.strptime(value, "%Y%m%d")
    return parsed.strftime("%Y-%m-%d")


def build_dart_identity_load(
    request: CompanyAnalysisRequest,
    *,
    profile: DartCompanyProfile,
    corp_code: str,
) -> SectionLoad[CompanyIdentity]:
    if profile.stock_code != request.symbol:
        raise ValueError("DART company profile is for another symbol")
    identity = CompanyIdentity(
        symbol=request.symbol,
        market=request.market,
        name=profile.stock_name,
        corp_code=corp_code,
        industry_code=profile.industry_code,
        ceo_name=profile.ceo_name,
        corp_class=profile.corp_class,
        address=profile.address,
        established_date=_date(profile.established_date),
        fiscal_month=profile.fiscal_month,
        homepage_url=_url(profile.homepage_url),
        ir_url=_url(profile.ir_url),
    )
    revision = _digest("dart_company", {"corp_code": corp_code, **identity.to_dict()})
    return SectionLoad(
        evidence=SourceEvidence(
            source="opendart_company",
            section="identity",
            revision=revision,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
        ),
        payload=identity,
    )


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


def build_dart_business_load(
    request: CompanyAnalysisRequest,
    *,
    receipt_no: str,
    sentences: tuple[str, ...],
) -> SectionLoad[tuple[AnalysisFact, ...]]:
    if len(receipt_no) != 14 or not receipt_no.isdigit():
        raise ValueError("DART business receipt_no must be fourteen digits")
    if not sentences or any(not isinstance(item, str) or not item.strip() for item in sentences):
        raise ValueError("DART business sentences must be a non-empty string tuple")
    facts = tuple(
        AnalysisFact(
            text=sentence,
            source_revision=_digest(
                "dart_business_sentence",
                {"receipt_no": receipt_no, "index": index, "text": sentence},
            ),
            receipt_no=receipt_no,
        )
        for index, sentence in enumerate(sentences)
    )
    members = tuple(fact.source_revision for fact in facts)
    revision = _digest(
        "dart_business_manifest",
        {"symbol": request.symbol, "receipt_no": receipt_no, "members": members},
    )
    return SectionLoad(
        evidence=SourceEvidence(
            source="opendart_document",
            section="business",
            revision=revision,
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
        ),
        payload=facts,
    )
def build_dart_disclosures_load(
    request: CompanyAnalysisRequest,
    *,
    records: tuple[DisclosureRecord, ...],
    sector: str | None = None,
    dart_get_bytes=None,
    dart_api_key: str | None = None,
    document_cache_dir: str | None = None,
    max_document_fetches: int = 12,
) -> SectionLoad[tuple[DisclosureFact, ...]]:
    """공시 목록 → DisclosureFact.

    ``sector`` 가 있으면 KIS 업종 포커스로 정렬·why 태그를 붙인다(요약 탭 주목 큐용).
    공급계약·잠정실적은 OpenDART **document.xml** 원문에서 숫자를 붙인다
    (전용 JSON typed endpoint 부재 — 2026-08-07 probe). ``dart_get_bytes`` 없으면 표제만.
    """
    facts: list[DisclosureFact] = []
    doc_budget = max(0, int(max_document_fetches))
    can_fetch_docs = (
        dart_get_bytes is not None
        and isinstance(dart_api_key, str)
        and bool(dart_api_key.strip())
        and document_cache_dir is not None
        and doc_budget > 0
    )
    for record in records:
        if (
            len(record.rcept_no) != 14
            or not record.rcept_no.isdigit()
            or len(record.rcept_dt) != 8
            or not record.rcept_dt.isdigit()
        ):
            continue
        classification = classify_disclosure(record.report_nm)
        enriched = enrich_disclosure_title(
            record.report_nm,
            sector=sector,
            classification=classification,
        )
        summary_line = enriched.summary_line
        filing_items = list(enriched.filing_items)
        # 원문 숫자(공급계약·잠정실적) — 예산 내에서만 document.xml 호출
        if can_fetch_docs and doc_budget > 0:
            try:
                if title_wants_supply_metrics(record.report_nm):
                    supply = load_supply_contract_cached(
                        dart_get_bytes,
                        dart_api_key,
                        record.rcept_no,
                        document_cache_dir,
                    )
                    doc_budget -= 1
                    if supply is not None:
                        summary_line = supply.summary_line()
                        for tag in supply.filing_tags():
                            if tag not in filing_items:
                                filing_items.append(tag)
                elif title_wants_earnings_metrics(record.report_nm):
                    earnings = load_preliminary_earnings_cached(
                        dart_get_bytes,
                        dart_api_key,
                        record.rcept_no,
                        document_cache_dir,
                    )
                    doc_budget -= 1
                    if earnings is not None:
                        summary_line = earnings.summary_line()
                        for tag in earnings.filing_tags():
                            if tag not in filing_items:
                                filing_items.append(tag)
            except (DartApiError, OSError, ValueError, TypeError, KeyError, UnicodeError):
                # 문서 실패는 표제 분류를 죽이지 않는다(정직: 숫자 없이 표제만).
                filing_items.append("metric:document_fetch_failed")
        source_revision = f"dart:disclosure:{record.rcept_no}"
        filed_at = (
            f"{record.rcept_dt[:4]}-{record.rcept_dt[4:6]}-"
            f"{record.rcept_dt[6:8]}T00:00:00+09:00"
        )
        facts.append(DisclosureFact(
            receipt_no=record.rcept_no,
            title=record.report_nm,
            filed_at=filed_at,
            risk_level=enriched.risk_level,
            source_revision=source_revision,
            form_type=enriched.kind,
            filing_items=tuple(filing_items),
            source_url=dart_viewer_url(record.rcept_no),
            summary_line=summary_line,
        ))
    # 섹터 가중 정렬 — 같은 창 안에서는 위험·섹터 핵심이 앞에 온다.
    facts.sort(
        key=lambda fact: sort_enriched_key(
            kind=fact.form_type or "OTHER",
            filed_at=fact.filed_at,
            sector=sector,
            action=next(
                (
                    item.split(":", 1)[1]
                    for item in fact.filing_items
                    if item.startswith("action:")
                ),
                None,
            ),
            category=next(
                (
                    item.split(":", 1)[1]
                    for item in fact.filing_items
                    if item.startswith("cat:")
                ),
                "neutral",
            ),
            receipt_no=fact.receipt_no,
        )
    )
    members = tuple(fact.source_revision for fact in facts)
    revision = _digest(
        "dart_disclosure_manifest",
        {
            "symbol": request.symbol,
            "pit_cutoff": request.pit_cutoff,
            "sector": sector or "",
            "members": members,
        },
    )
    return SectionLoad(
        evidence=SourceEvidence(
            source="opendart_disclosure_list",
            section="disclosures",
            revision=revision,
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
        ),
        payload=tuple(facts),
    )


__all__ = [
    "build_dart_business_load",
    "build_dart_disclosures_load",
    "build_dart_fundamentals_load",
    "build_dart_identity_load",
]
