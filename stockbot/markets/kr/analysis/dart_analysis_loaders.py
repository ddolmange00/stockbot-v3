"""Pure adapters from official OpenDART records into CompanyAnalysis section loads."""
from __future__ import annotations

import hashlib
import json
from dataclasses import replace
from datetime import datetime
from pathlib import Path

from stockbot.analysis.filing_digest import (
    document_fingerprint,  # source_revision 꼬리와 같은 원문 지문 산식(SSOT)
    load_filing_digest,
)
from stockbot.analysis.filing_intelligence import (
    build_filing_findings,
    filing_analysis_lenses,
    findings_summary,
)
from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest, SectionLoad
from stockbot.markets.kr.signals.dart_disclosure import (
    DisclosureRecord,
    classify_disclosure,
)
from stockbot.markets.kr.signals.dart_disclosure_enrich import (
    EnrichedDisclosure,
    dart_viewer_url,
    enrich_disclosure_title,
    sort_enriched_key,
)
from stockbot.markets.kr.sources.dart_client import DartApiError
from stockbot.markets.kr.sources.dart_company_fundamentals import (
    _QUARTERLY_REPORT_META,
    DartCompanyProfile,
    DartFinancialReport,
    normalize_dart_annual_report,
    normalize_dart_quarterly_report,
    resolve_quarterly_cash_flow_basis,
)
from stockbot.markets.kr.sources.dart_document_metrics import (
    load_document_html_cached,
    parse_preliminary_earnings_html,
    parse_supply_contract_html,
    title_wants_earnings_metrics,
    title_wants_supply_metrics,
)
from stockbot.markets.kr.sources.dart_structured_risk import DartStructuredRiskLoad
from stockbot.shared.contracts.company_analysis import (
    AnalysisFact,
    CompanyIdentity,
    DisclosureFact,
    FilingFinding,
    FinancialPeriod,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence

# 공시 위험도 순위 — 원문 fetch 예산 배분과 구조화 사실 병합이 함께 쓰는 파일 내 SSOT.
# 같은 표가 ``filing_intelligence.build_filing_capsule`` 의 프롬프트 투영 정렬에도 있다(모듈
# 지역 변수라 import 할 수 없다). 값이 갈리면 예산·화면·프롬프트가 서로 다른 위험도를 보게
# 되므로 한쪽을 고치면 다른 쪽도 함께 고친다.
_RISK_RANK = {"CRITICAL": 4, "RISK": 3, "CAUTION": 2, "INFO": 1}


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
    structured: DartStructuredRiskLoad | None = None,
) -> SectionLoad[tuple[DisclosureFact, ...]]:
    """공시 목록 → DisclosureFact.

    ``sector`` 가 있으면 KIS 업종 포커스로 정렬·why 태그를 붙인다(요약 탭 주목 큐용).
    OpenDART **document.xml** 원문을 bounded finding으로 읽고, 공급계약·잠정실적은 같은
    문서에서 typed 숫자도 붙인다. ``dart_get_bytes`` 없으면 metadata-only receipt를 남긴다.

    DK-3②: ``max_document_fetches`` 예산은 **위험도 우선**으로 배분한다. 사전 패스가 전
    레코드의 표제 위험도(``classify_disclosure`` → ``enrich_disclosure_title`` — fetch 전에
    이미 확정된 값)를 보고 ``(위험도 rank, rcept_dt, rcept_no)`` 내림차순 상위
    ``max_document_fetches`` 건의 receipt 집합을 정하고, 본 루프는 **원래 순서 그대로** 돌되
    그 집합에 든 receipt만 원문을 읽는다. 선별에서 빠진 레코드는 ``NOT_REQUESTED`` 다.
    구 구현은 레코드 순회 순서(최신순)대로 예산을 소진해 공시가 많은 종목(005930 실측 —
    100건 중 PARSED 12건이 전부 최근 6일치)에서 더 오래됐지만 위험한 CRITICAL/RISK 공시의
    원문이 영구히 안 읽혔다. 콜 계약(레코드당 최대 1 doc fetch·총 ``max_document_fetches``)은
    그대로다.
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
    # 사전 패스 ①: 유효 레코드를 표제 분류까지 정규화한다(순서 보존).
    prepared: list[tuple[DisclosureRecord, EnrichedDisclosure]] = []
    for record in records:
        if (
            len(record.rcept_no) != 14
            or not record.rcept_no.isdigit()
            or len(record.rcept_dt) != 8
            or not record.rcept_dt.isdigit()
        ):
            continue
        prepared.append((
            record,
            enrich_disclosure_title(
                record.report_nm,
                sector=sector,
                classification=classify_disclosure(record.report_nm),
            ),
        ))
    # 사전 패스 ②: 원문 예산을 위험도 우선으로 배분한다(같은 급이면 최신 접수일 우선).
    fetch_receipts: set[str] = set()
    if can_fetch_docs:
        fetch_receipts = {
            item[0].rcept_no
            for item in sorted(
                prepared,
                key=lambda item: (
                    _RISK_RANK.get(item[1].risk_level, 0),
                    item[0].rcept_dt,
                    item[0].rcept_no,
                ),
                reverse=True,
            )[:doc_budget]
        }
    for record, enriched in prepared:
        summary_line = enriched.summary_line
        filing_items = list(enriched.filing_items)
        document_status = "NOT_REQUESTED"
        document_html = ""
        findings = ()
        lenses = filing_analysis_lenses(sector, None)
        # 원문·숫자(공급계약·잠정실적) — 한 receipt당 한 번만 document.xml을 캐시 조회한다.
        if record.rcept_no in fetch_receipts:
            # 같은 receipt 가 목록에 두 번 들어와도 원문 요청은 한 번뿐이다(콜 예산 상한 보존).
            fetch_receipts.discard(record.rcept_no)
            try:
                document_html = load_document_html_cached(
                    dart_get_bytes, dart_api_key, record.rcept_no,
                    Path(document_cache_dir) / f"doc_html_{record.rcept_no}.json",
                )
                document_status = "PARSED" if document_html else "FETCH_FAILED"
                findings = build_filing_findings(
                    # Keep the cached XHTML structure.  The shared extractor preserves section
                    # headings and table rows before selecting bounded evidence; stripping tags
                    # here used to fuse labels, values and negations into one untraceable line.
                    document_html, receipt_no=record.rcept_no, sector=sector,
                )
                finding_summary = findings_summary(findings)
                if finding_summary:
                    summary_line = finding_summary
                if title_wants_supply_metrics(record.report_nm):
                    supply = parse_supply_contract_html(document_html)
                    if supply is not None:
                        summary_line = supply.summary_line()
                        for tag in supply.filing_tags():
                            if tag not in filing_items:
                                filing_items.append(tag)
                elif title_wants_earnings_metrics(record.report_nm):
                    earnings = parse_preliminary_earnings_html(document_html)
                    if earnings is not None:
                        summary_line = earnings.summary_line()
                        for tag in earnings.filing_tags():
                            if tag not in filing_items:
                                filing_items.append(tag)
            except (DartApiError, OSError, ValueError, TypeError, KeyError, UnicodeError):
                # 문서 실패는 표제 분류를 죽이지 않는다(정직: 숫자 없이 표제만).
                filing_items.append("metric:document_fetch_failed")
                document_status = "FETCH_FAILED"
        source_revision = f"dart:disclosure:{record.rcept_no}"
        doc_fingerprint = document_fingerprint(document_html) if document_html else None
        if doc_fingerprint is not None:
            source_revision += ":" + doc_fingerprint
        # DK-3: 원문 다이제스트는 **캐시 조회만** 한다 — 분석 경로에서 로컬 LLM 을 부르면 종목
        # 하나에 공시 수만큼 수십 초가 붙는다. 생산은 별도 워커 슬롯 소관이고, 여기서는 같은
        # 원문 지문·모델·프롬프트로 이미 만들어진 것만 붙인다(없으면 None 인 채 정상 진행).
        llm_digest = (
            load_filing_digest(
                document_cache_dir, record.rcept_no,
                source_doc_fingerprint=doc_fingerprint,
            )
            if doc_fingerprint is not None and document_cache_dir is not None
            else None
        )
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
            document_status=document_status,
            analysis_lenses=lenses,
            findings=findings,
            llm_digest=llm_digest,
        ))
    if structured is not None:
        by_receipt = {fact.receipt_no: index for index, fact in enumerate(facts)}
        for structured_fact in structured.facts:
            digest = hashlib.sha256(
                (
                    f"{structured_fact.receipt_no}|{structured_fact.endpoint}|"
                    f"{structured_fact.summary}"
                ).encode()
            ).hexdigest()[:10]
            finding = FilingFinding(
                finding_id=f"F-{structured_fact.receipt_no[-6:]}-{digest}",
                category=structured_fact.category,
                importance="CRITICAL" if structured_fact.block_entry else (
                    "HIGH" if structured_fact.risk_level == "CAUTION" else "INFO"
                ),
                text=structured_fact.summary,
                filing_item=structured_fact.endpoint,
                evidence_basis="STRUCTURED",
                risk_level=structured_fact.risk_level,
                confirmation_status="CONFIRMED",
                impact_direction="ADVERSE" if structured_fact.risk_level != "INFO" else "UNKNOWN",
                extraction_revision="dart_structured_risk.v1",
                source_fingerprint=digest,
            )
            revision = (
                f"dart:structured:{structured_fact.endpoint}:"
                f"{structured_fact.receipt_no}:{digest}"
            )
            existing_index = by_receipt.get(structured_fact.receipt_no)
            if existing_index is None:
                filed_at = (
                    f"{structured_fact.filed_date[:4]}-{structured_fact.filed_date[4:6]}-"
                    f"{structured_fact.filed_date[6:8]}T00:00:00+09:00"
                )
                # 구조화(API) 사실만 있는 receipt 다 — document.xml 원문이 없으므로 DK-3
                # 다이제스트를 붙이지 않는다(읽은 원문이 없는 요약은 만들지 않는다).
                facts.append(DisclosureFact(
                    receipt_no=structured_fact.receipt_no,
                    title=structured_fact.title,
                    filed_at=filed_at,
                    risk_level=structured_fact.risk_level,
                    source_revision=revision,
                    form_type="STRUCTURED",
                    filing_items=structured_fact.filing_items,
                    source_url=dart_viewer_url(structured_fact.receipt_no),
                    summary_line=structured_fact.summary,
                    document_status="STRUCTURED",
                    analysis_lenses=filing_analysis_lenses(sector, None),
                    findings=(finding,),
                    deterministic_block_reasons=(
                        (structured_fact.category,) if structured_fact.block_entry else ()
                    ),
                ))
                by_receipt[structured_fact.receipt_no] = len(facts) - 1
                continue
            current = facts[existing_index]
            merged_risk = max(
                (current.risk_level, structured_fact.risk_level),
                key=lambda value: _RISK_RANK[value],
            )
            facts[existing_index] = replace(
                current,
                risk_level=merged_risk,
                source_revision=f"{current.source_revision}+{revision}",
                filing_items=tuple(dict.fromkeys((
                    *current.filing_items, *structured_fact.filing_items,
                ))),
                summary_line=(
                    structured_fact.summary
                    if structured_fact.block_entry or not current.summary_line
                    else f"{current.summary_line} | {structured_fact.summary}"
                )[:1200],
                document_status=(
                    current.document_status
                    if current.document_status == "PARSED" else "STRUCTURED"
                ),
                findings=tuple(dict.fromkeys((*current.findings, finding))),
                deterministic_block_reasons=tuple(dict.fromkeys((
                    *current.deterministic_block_reasons,
                    *((structured_fact.category,) if structured_fact.block_entry else ()),
                ))),
            )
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
    structured_receipt = (
        {
            "statuses": structured.source_statuses,
            "errors": structured.errors,
            "evaluation_status": structured.evaluation_status,
        }
        if structured is not None else None
    )
    revision = _digest(
        "dart_disclosure_manifest",
        {
            "symbol": request.symbol,
            "pit_cutoff": request.pit_cutoff,
            "sector": sector or "",
            "members": members,
            "structured": structured_receipt,
        },
    )
    structured_count = len(structured.source_statuses) if structured is not None else 0
    coverage = (
        (1.0 + structured.coverage * structured_count) / (1 + structured_count)
        if structured is not None else 1.0
    )
    structured_blank = None
    if structured is not None and structured.evaluation_status == "PARTIAL":
        status_text = ", ".join(
            f"{endpoint}={status}" for endpoint, status in structured.source_statuses
            if status not in {"OK", "NO_DATA"}
        )
        structured_blank = (
            "구조화 공시 일부 미확인: " + (status_text or "unknown")
        )[:700]
    return SectionLoad(
        evidence=SourceEvidence(
            source=(
                "opendart_disclosure_list+structured_endpoints"
                if structured is not None else "opendart_disclosure_list"
            ),
            section="disclosures",
            revision=revision,
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=coverage,
            blank_reason=structured_blank,
        ),
        payload=tuple(facts),
    )


__all__ = [
    "build_dart_business_load",
    "build_dart_disclosures_load",
    "build_dart_fundamentals_load",
    "build_dart_identity_load",
]
