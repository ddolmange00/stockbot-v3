"""Pure quick/full read projections for one authoritative CompanyAnalysis."""
from __future__ import annotations

from dataclasses import dataclass, field

from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.financial_comparison import build_financial_comparison
from stockbot.analysis.horizon_scoring import build_horizon_decision_scores
from stockbot.shared.contracts.company_analysis import (
    AnalysisFact,
    AnalysisReprocessingReceipt,
    CompanyAnalysis,
    CompanyIdentity,
    ConsensusSnapshot,
    CreditBalanceSeries,
    DerivedMetrics,
    DisclosureFact,
    FinancialPeriod,
    GovernanceEvents,
    InstitutionalOwnershipSnapshot,
    InvestorFlowSeries,
    MarketSnapshot,
    NewsFact,
    PiotroskiSnapshot,
    ShortFlowSeries,
    ShortInterestSnapshot,
    SupplySnapshot,
    TechnicalSnapshot,
    UpcomingEarningsEvent,
    ValuationSnapshot,
)
from stockbot.shared.contracts.us_research import UsResearchSnapshot
from stockbot.strategies.ranking.investment_sleeves import (
    InvestmentSleeveAssessment,
    classify_investment_sleeves,
)


@dataclass(frozen=True)
class QuickAnalysisView:
    analysis_id: str
    revision: str
    evidence_set_id: str
    pit_cutoff: str
    identity: CompanyIdentity
    business_summary: str | None
    latest_financial: FinancialPeriod | None
    market_snapshot: MarketSnapshot | None
    valuation: ValuationSnapshot | None
    section_health: tuple[tuple[str, str], ...]
    missing_capabilities: tuple[str, ...]
    reprocessing: AnalysisReprocessingReceipt | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "analysis_id": self.analysis_id,
            "revision": self.revision,
            "evidence_set_id": self.evidence_set_id,
            "pit_cutoff": self.pit_cutoff,
            "identity": self.identity.to_dict(),
            "business_summary": self.business_summary,
            "latest_financial": (
                self.latest_financial.to_dict() if self.latest_financial else None
            ),
            "market_snapshot": (
                self.market_snapshot.to_dict() if self.market_snapshot else None
            ),
            "valuation": self.valuation.to_dict() if self.valuation else None,
            "section_health": [list(item) for item in self.section_health],
            "missing_capabilities": list(self.missing_capabilities),
            **({"reprocessing": self.reprocessing.to_dict()} if self.reprocessing is not None else {}),
        }


@dataclass(frozen=True)
class FullAnalysisView:
    analysis_id: str
    revision: str
    evidence_set_id: str
    pit_cutoff: str
    identity: CompanyIdentity
    business_facts: tuple[AnalysisFact, ...]
    financial_periods: tuple[FinancialPeriod, ...]
    disclosures: tuple[DisclosureFact, ...]
    market_snapshot: MarketSnapshot | None
    supply_snapshot: SupplySnapshot | None
    short_interest: ShortInterestSnapshot | None
    news: tuple[NewsFact, ...]
    valuation: ValuationSnapshot | None
    technicals: TechnicalSnapshot | None
    section_health: tuple[tuple[str, str], ...]
    missing_capabilities: tuple[str, ...]
    financial_comparison: dict[str, object] = field(default_factory=dict)
    # 리포트 심화 3축. 구 저장본에는 없으므로 기본값 None 으로 두어 옛 revision 도 그대로 투영된다.
    consensus: ConsensusSnapshot | None = None
    investor_flow: InvestorFlowSeries | None = None
    short_flow: ShortFlowSeries | None = None
    # 파생 비교 지표(전고 낙폭·우선주 괴리·시총) — 같은 이유로 additive optional.
    derived_metrics: DerivedMetrics | None = None
    # 심화 3축(회계품질 F-Score · 지배구조/자본거래 이벤트 · 신용잔고) — 역시 additive optional.
    piotroski: PiotroskiSnapshot | None = None
    governance: GovernanceEvents | None = None
    credit_balance: CreditBalanceSeries | None = None
    institutional_ownership: InstitutionalOwnershipSnapshot | None = None
    upcoming_earnings: UpcomingEarningsEvent | None = None
    us_research: UsResearchSnapshot | None = None
    # 유명 투자자 이름을 매매권한으로 쓰지 않는 연구용 분류. 분석 PIT/revision에 고정되고
    # WATCH_ONLY라 scenario/playbook/context score 어느 것도 만들지 않는다.
    investment_sleeves: tuple[InvestmentSleeveAssessment, ...] = field(default_factory=tuple)
    # 분석 정본만으로 산출하는 기간별 연구 점수. 장중 신선 시세가 없는 이 투영에서는 INTRADAY가
    # INSUFFICIENT_DATA일 수 있으며, LLM/화면이 이를 임의의 중립 점수로 바꾸면 안 된다.
    horizon_decision_scores: dict[str, object] = field(default_factory=dict)
    # (구획, 사유) — 값이 없는 구획이 **왜** 비었는지. section_health 는 등급만 주므로 화면이
    # "표가 왜 사라졌나"를 말하려면 이 축이 필요하다(additive: 옛 저장본은 빈 튜플로 그대로 투영).
    section_blank_reasons: tuple[tuple[str, str], ...] = field(default_factory=tuple)
    reprocessing: AnalysisReprocessingReceipt | None = None

    def to_dict(self) -> dict[str, object]:
        return {
            "analysis_id": self.analysis_id,
            "revision": self.revision,
            "evidence_set_id": self.evidence_set_id,
            "pit_cutoff": self.pit_cutoff,
            "identity": self.identity.to_dict(),
            "business_facts": [item.to_dict() for item in self.business_facts],
            "financial_periods": [item.to_dict() for item in self.financial_periods],
            "financial_comparison": self.financial_comparison,
            "disclosures": [item.to_dict() for item in self.disclosures],
            "market_snapshot": (
                self.market_snapshot.to_dict() if self.market_snapshot else None
            ),
            "supply_snapshot": (
                self.supply_snapshot.to_dict() if self.supply_snapshot else None
            ),
            "short_interest": (
                self.short_interest.to_dict() if self.short_interest else None
            ),
            "news": [item.to_dict() for item in self.news],
            "valuation": self.valuation.to_dict() if self.valuation else None,
            "technicals": self.technicals.to_dict() if self.technicals else None,
            "consensus": self.consensus.to_dict() if self.consensus else None,
            "investor_flow": (
                self.investor_flow.to_dict() if self.investor_flow else None
            ),
            "short_flow": self.short_flow.to_dict() if self.short_flow else None,
            "derived_metrics": (
                self.derived_metrics.to_dict() if self.derived_metrics else None
            ),
            "piotroski": self.piotroski.to_dict() if self.piotroski else None,
            "governance": self.governance.to_dict() if self.governance else None,
            "credit_balance": (
                self.credit_balance.to_dict() if self.credit_balance else None
            ),
            "institutional_ownership": (
                self.institutional_ownership.to_dict()
                if self.institutional_ownership else None
            ),
            "upcoming_earnings": (
                self.upcoming_earnings.to_dict() if self.upcoming_earnings else None
            ),
            "us_research": self.us_research.to_dict() if self.us_research else None,
            "investment_sleeves": [item.to_dict() for item in self.investment_sleeves],
            "horizon_decision_scores": self.horizon_decision_scores,
            "section_health": [list(item) for item in self.section_health],
            "section_blank_reasons": [list(item) for item in self.section_blank_reasons],
            "missing_capabilities": list(self.missing_capabilities),
            **({"reprocessing": self.reprocessing.to_dict()} if self.reprocessing is not None else {}),
        }


@dataclass(frozen=True)
class AnalyzeSymbol:
    """Read result for one durable CompanyAnalysis; never derives trading intent."""

    quick: QuickAnalysisView
    full: FullAnalysisView


def load_analyze_symbol(
    store: CompanyAnalysisStore,
    *,
    symbol: str,
    market: str,
) -> AnalyzeSymbol | None:
    """Load one supported instrument and project both views from the same revision."""
    analysis = store.load(market.strip().upper(), symbol.strip())
    if analysis is None:
        return None
    return AnalyzeSymbol(
        quick=build_quick_analysis_view(analysis),
        full=build_full_analysis_view(analysis),
    )


def _section_health(analysis: CompanyAnalysis) -> tuple[tuple[str, str], ...]:
    return tuple(
        (item.section or item.source, item.health.value)
        for item in analysis.evidence.sections
    )


def _section_blank_reasons(analysis: CompanyAnalysis) -> tuple[tuple[str, str], ...]:
    """(구획, 왜 비었나) — producer 가 이미 evidence 에 적어 둔 사유의 투영(새 판정 0).

    ``_section_health`` 는 등급(LIVE/STALE/EMPTY/UNSUPPORTED/BROKEN)만 내보내서, 화면이 "이 표가 왜
    비었나"를 말할 수 없었다 — 그래서 리포트의 수급·공매도·신용잔고 블록이 rows=0 이면 **사유 없이
    통째로 사라졌다**(KP-4.5① 변종). 등급만으로는 "provider 미배선"과 "조회 실패"와 "정상인데
    데이터가 없음"이 구분되지 않는다. 사유 문자열은 이미 SourceEvidence.blank_reason 에 있으므로
    여기서는 옮기기만 한다(없는 사유를 만들지 않는다 — 없으면 그 구획은 목록에 없다).
    """
    return tuple(
        (item.section or item.source, item.blank_reason)
        for item in analysis.evidence.sections
        if item.blank_reason
    )


def build_quick_analysis_view(analysis: CompanyAnalysis) -> QuickAnalysisView:
    """Project list/detail-summary facts without provider calls or new calculations."""
    return QuickAnalysisView(
        analysis_id=analysis.analysis_id,
        revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        pit_cutoff=analysis.pit_cutoff,
        identity=analysis.identity,
        business_summary=analysis.business_facts[0].text if analysis.business_facts else None,
        latest_financial=analysis.financial_periods[0] if analysis.financial_periods else None,
        market_snapshot=analysis.market_snapshot,
        valuation=analysis.valuation,
        section_health=_section_health(analysis),
        missing_capabilities=analysis.missing_capabilities,
        reprocessing=analysis.reprocessing,
    )


def build_full_analysis_view(analysis: CompanyAnalysis) -> FullAnalysisView:
    """Project the six-tab workspace from the same immutable analysis revision."""
    return FullAnalysisView(
        analysis_id=analysis.analysis_id,
        revision=analysis.revision,
        evidence_set_id=analysis.evidence.evidence_set_id,
        pit_cutoff=analysis.pit_cutoff,
        identity=analysis.identity,
        business_facts=analysis.business_facts,
        financial_periods=analysis.financial_periods,
        financial_comparison=build_financial_comparison(analysis),
        disclosures=analysis.disclosures,
        market_snapshot=analysis.market_snapshot,
        supply_snapshot=analysis.supply_snapshot,
        short_interest=analysis.short_interest,
        news=analysis.news,
        valuation=analysis.valuation,
        technicals=analysis.technicals,
        section_health=_section_health(analysis),
        missing_capabilities=analysis.missing_capabilities,
        consensus=analysis.consensus,
        investor_flow=analysis.investor_flow,
        short_flow=analysis.short_flow,
        derived_metrics=analysis.derived_metrics,
        piotroski=analysis.piotroski,
        governance=analysis.governance,
        credit_balance=analysis.credit_balance,
        institutional_ownership=analysis.institutional_ownership,
        upcoming_earnings=analysis.upcoming_earnings,
        us_research=analysis.us_research,
        investment_sleeves=classify_investment_sleeves(
            analysis, decision_cutoff=analysis.pit_cutoff,
        ),
        horizon_decision_scores=build_horizon_decision_scores(
            analysis, decision_cutoff=analysis.pit_cutoff,
        ),
        section_blank_reasons=_section_blank_reasons(analysis),
        reprocessing=analysis.reprocessing,
    )
