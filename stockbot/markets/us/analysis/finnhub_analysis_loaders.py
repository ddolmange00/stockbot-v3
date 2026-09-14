"""Pure PIT-safe adapters from Finnhub free-tier facts into CompanyAnalysis sections (SU-2).

이 모듈은 **파싱된** Finnhub 값(:mod:`us_trade.observe.providers.finnhub_client` 의 dataclass)을
받아 시장 중립 CompanyAnalysis 계약으로 옮기는 순수 함수만 담는다 — 네트워크·조회는 하지 않아
network-free 로 테스트된다(``news_analysis_loaders``/``dart_analysis_loaders`` 와 동형).

무료 티어 실측(2026-08-05 probe · scripts 로 확정):
  · ``/stock/metric?metric=all``  → PER/PBR/EPS/시총 + series.annual 비율(절대 금액 부재)
  · ``/stock/profile2``            → 회사 메타(산업·거래소·IPO·웹)
  · ``/company-news``              → 종목 뉴스(시장 뉴스와 같은 형상)
  · ``/stock/recommendation``      → 의견 집계 카운트(증권사별·목표가 부재 — price-target 403)

통화 규율: 미장 재무 축은 **통화 중립 비율만**(EPS·ROA%·매출총이익률%) 담는다. 절대 금액(매출·
이익)을 넣으면 재무 탭이 원화 포맷터로 렌더해 자릿수가 통째로 틀린다(전면 통화 게이트 = SU-4).
밸류에이션은 Finnhub 사전계산 비율을 그대로 스탬프한다(자체 BPS 재계산의 단위 재조정 landmine 회피).
"""
from __future__ import annotations

import hashlib
from datetime import UTC, datetime

from stockbot.analysis.produce_company_analysis import (
    CompanyAnalysisRequest,
    SectionLoad,
    SectionUnavailable,
)
from stockbot.markets.us.sources.finnhub_client import (
    UsBasicFinancials,
    UsCompanyProfile,
    UsNewsItem,
    UsRecommendation,
)
from stockbot.shared.contracts.company_analysis import (
    FINANCIAL_METRIC_FIELDS,
    PERIOD_BASIS_ANNUAL,
    AnalysisFact,
    ConsensusSnapshot,
    FinancialPeriod,
    NewsFact,
    RecommendationTrend,
    StatementScope,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth, SourceEvidence

_MAX_NEWS_FACTS = 12


def _digest(*parts: object) -> str:
    return hashlib.sha256("\x1f".join(str(p) for p in parts).encode()).hexdigest()[:24]


def build_finnhub_news_load(
    request: CompanyAnalysisRequest,
    *,
    items: tuple[UsNewsItem, ...],
) -> SectionLoad[tuple[NewsFact, ...]]:
    """Finnhub company-news → NewsFact. PIT 커토프 이후·빈 제목·비 HTTP(S) URL 은 버린다.

    빈 결과도 LIVE 로 두되 사유를 남긴다("조회했으나 없음" ≠ "미배선") — 화면이 그 차이를 말한다.
    """
    cutoff = datetime.fromisoformat(request.pit_cutoff.replace("Z", "+00:00"))
    facts: list[NewsFact] = []
    for item in items:
        if not isinstance(item, UsNewsItem) or item.ts_epoch <= 0:
            continue
        published = datetime.fromtimestamp(item.ts_epoch, tz=UTC)
        if published > cutoff:
            continue
        title = item.headline.strip()
        url = item.url.strip()
        if not title or not url.startswith(("https://", "http://")):
            continue
        published_at = published.isoformat()
        facts.append(NewsFact(
            title=title,
            published_at=published_at,
            source=item.source.strip() or "finnhub",
            url=url,
            source_revision=f"finnhub_news_{_digest(request.symbol, published_at, title, url)}",
        ))
        if len(facts) >= _MAX_NEWS_FACTS:
            break
    members = tuple(item.source_revision for item in facts)
    manifest = _digest(*members) if members else _digest(request.symbol, "empty")
    return SectionLoad(
        evidence=SourceEvidence(
            source="finnhub_company_news",
            section="news",
            revision=f"finnhub_news_manifest_{manifest}",
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
            blank_reason=None if facts else "Finnhub company-news 조회 창에 종목 뉴스 없음",
        ),
        payload=tuple(facts),
    )


def build_finnhub_business_load(
    request: CompanyAnalysisRequest,
    *,
    profile: UsCompanyProfile,
) -> SectionLoad[tuple[AnalysisFact, ...]]:
    """Finnhub profile2 → 최소 사업 개요 1건(산업·거래소·IPO·웹). 10-K 본문은 SEC(SU-3b)."""
    bits: list[str] = []
    if profile.industry:
        bits.append(f"산업 {profile.industry}")
    if profile.exchange:
        bits.append(f"거래소 {profile.exchange}")
    if profile.country:
        bits.append(f"국가 {profile.country}")
    if profile.ipo:
        bits.append(f"상장 {profile.ipo}")
    if profile.weburl:
        bits.append(profile.weburl)
    if not bits:
        raise SectionUnavailable("Finnhub 회사 프로필에 사업 메타가 없음")
    text = f"{profile.name} — " + " · ".join(bits)
    revision = f"finnhub_profile_{_digest(request.symbol, text)}"
    fact = AnalysisFact(text=text, source_revision=revision)
    return SectionLoad(
        evidence=SourceEvidence(
            source="finnhub_company_profile",
            section="business",
            revision=revision,
            member_revisions=(revision,),
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
            blank_reason="Finnhub 프로필 메타 요약 · 10-K Item 1 사업 본문은 SEC(SU-3b) 예정",
        ),
        payload=(fact,),
    )


def _pct(fraction: float | None) -> float | None:
    """분수(0.31) → 퍼센트(31.0). Finnhub 비율은 분수로 온다(실측)."""
    return None if fraction is None else fraction * 100.0


def build_finnhub_fundamentals_load(
    request: CompanyAnalysisRequest,
    *,
    financials: UsBasicFinancials,
) -> SectionLoad[tuple[FinancialPeriod, ...]]:
    """Finnhub series.annual → 연간 재무 스냅샷(통화 중립 비율만). 연간 행 부재 → SectionUnavailable.

    담는 축 = EPS·ROA%·매출총이익률%(전부 통화 중립 → 재무 탭 원화 포맷과 무해). 매출·이익 절대액과
    분기 시계열은 SEC EDGAR companyfacts(SU-3) 가 정본으로 덮는다. 이 스냅샷은 밸류에이션의
    ``fundamentals_revision`` pin 근거이자 EPS 추세 표시용이다.
    """
    if not financials.annual:
        raise SectionUnavailable(
            "Finnhub Basic Financials 에 연간 재무 시계열이 없음 (SEC 정본 SU-3)"
        )
    periods: list[FinancialPeriod] = []
    for row in financials.annual:
        roa_pct = _pct(row.roa)
        gross_margin_pct = _pct(row.gross_margin)
        present = sum(
            1 for name in FINANCIAL_METRIC_FIELDS
            if {"eps": row.eps, "roa_pct": roa_pct, "gross_margin_pct": gross_margin_pct}.get(name)
            is not None
        )
        revision = f"finnhub_fin_{_digest(request.symbol, row.period_end, row.eps)}"
        periods.append(FinancialPeriod(
            period=str(row.fiscal_year),
            period_type="ANNUAL",
            fiscal_year=row.fiscal_year,
            fiscal_quarter=None,
            statement_scope=StatementScope.CONSOLIDATED,
            currency="USD",
            unit=1,
            source_revision=revision,
            coverage=present / len(FINANCIAL_METRIC_FIELDS),
            proxy_fields=(),
            eps=row.eps,
            roa_pct=roa_pct,
            gross_margin_pct=gross_margin_pct,
            income_basis=PERIOD_BASIS_ANNUAL,
        ))
    members = tuple(period.source_revision for period in periods)
    manifest = f"finnhub_fin_manifest_{_digest(*members)}"
    return SectionLoad(
        evidence=SourceEvidence(
            source="finnhub_basic_financials",
            section="fundamentals",
            revision=manifest,
            member_revisions=members,
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
            blank_reason=(
                "Finnhub 연간 비율 스냅샷(EPS·ROA·매출총이익률) · 매출/이익 절대액과 분기 시계열은 "
                "SEC EDGAR(SU-3) 정본 예정"
            ),
        ),
        payload=tuple(periods),
    )


def build_finnhub_consensus_load(
    request: CompanyAnalysisRequest,
    *,
    trends: tuple[UsRecommendation, ...],
    window_start: str,
    window_end: str,
) -> SectionLoad[ConsensusSnapshot]:
    """Finnhub recommendation 집계 → ConsensusSnapshot(opinions 없이 집계만). 행 부재 → SectionUnavailable.

    국장 증권사별 목표가 원장(opinions)과 **별 축**이라 opinions=() 로 둔다. 무료 정본 부재(목표가
    403)를 숨기지 않고, 소비 표면이 "Finnhub 집계·국장 컨센서스 밀도 미만" 라벨로 정직 표기한다.
    """
    rows = tuple(
        RecommendationTrend(
            period=item.period,
            strong_buy=item.strong_buy, buy=item.buy, hold=item.hold,
            sell=item.sell, strong_sell=item.strong_sell,
        )
        for item in trends
    )
    if not rows:
        raise SectionUnavailable("Finnhub recommendation 집계가 없음 (목표가 API 는 무료 부재)")
    ordered = tuple(sorted(rows, key=lambda r: r.period, reverse=True))
    revision = f"finnhub_rec_{_digest(request.symbol, ordered[0].period, len(ordered))}"
    return SectionLoad(
        evidence=SourceEvidence(
            source="finnhub_recommendation_trends",
            section="consensus",
            revision=revision,
            member_revisions=(revision,),
            as_of=request.pit_cutoff,
            health=EvidenceHealth.LIVE,
            coverage=1.0,
            blank_reason=(
                "Finnhub 애널리스트 의견 집계(매수/보유/매도 카운트) · 증권사별 목표가는 무료 티어 "
                "부재 — 국장 컨센서스보다 밀도 낮음"
            ),
        ),
        payload=ConsensusSnapshot(
            as_of=request.pit_cutoff,
            source_revision=revision,
            window_start=window_start,
            window_end=window_end,
            opinions=(),
            sources=("finnhub_recommendation_trends",),
            latest_date=ordered[0].period,
            recommendations=ordered,
        ),
    )


__all__ = [
    "build_finnhub_business_load",
    "build_finnhub_consensus_load",
    "build_finnhub_fundamentals_load",
    "build_finnhub_news_load",
]
