"""One-shot CompanyAnalysis producer with isolated, injected read-only sources."""
from __future__ import annotations

import hashlib
import json
import time
from collections.abc import Callable
from concurrent.futures import Future, ThreadPoolExecutor
from contextvars import ContextVar
from dataclasses import dataclass
from datetime import datetime
from typing import Generic, TypeVar

from stockbot.analysis.build_company_analysis import build_company_analysis
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.shared.contracts.chart_series import ChartSeries
from stockbot.shared.contracts.company_analysis import (
    AnalysisFact,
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
    ShortFlowSeries,
    ShortInterestSnapshot,
    SupplySnapshot,
    UpcomingEarningsEvent,
    ValuationSnapshot,
)
from stockbot.shared.contracts.instrument_evidence import (
    EvidenceHealth,
    InstrumentEvidence,
    SourceEvidence,
)
from stockbot.shared.contracts.us_research import UsResearchSnapshot

T = TypeVar("T")
_USABLE = frozenset({EvidenceHealth.LIVE, EvidenceHealth.STALE})


class SectionUnavailable(RuntimeError):
    """Official source verified that one optional analysis section is unavailable."""


class SectionNoData(RuntimeError):
    """Configured official source responded successfully but had no usable rows."""


@dataclass(frozen=True)
class CompanyAnalysisRequest:
    symbol: str
    market: str
    fallback_name: str
    pit_cutoff: str
    generator_revision: str

    def __post_init__(self) -> None:
        for name in ("symbol", "fallback_name", "generator_revision"):
            value = getattr(self, name)
            if not isinstance(value, str) or not value.strip():
                raise ValueError(f"{name} must be a non-empty string")
        if self.market not in {"KR", "US", "CRYPTO"}:
            raise ValueError("market is unsupported")
        try:
            parsed = datetime.fromisoformat(self.pit_cutoff.replace("Z", "+00:00"))
        except (AttributeError, ValueError) as exc:
            raise ValueError("pit_cutoff must be ISO-8601") from exc
        if parsed.tzinfo is None or parsed.utcoffset() is None:
            raise ValueError("pit_cutoff must include timezone")


@dataclass(frozen=True)
class SectionLoad(Generic[T]):
    evidence: SourceEvidence
    payload: T
    # price_bars 섹션만 실어 보내는 파생-지표 계산용 봉 시계열(다른 섹션은 None). build 단계가
    # 이 시계열로 technicals 를 파생하며, 봉 자체는 저장하지 않고 bar_revision 만 pin 한다.
    chart_series: ChartSeries | None = None


IdentityLoader = Callable[[CompanyAnalysisRequest], SectionLoad[CompanyIdentity]]
FundamentalsLoader = Callable[
    [CompanyAnalysisRequest], SectionLoad[tuple[FinancialPeriod, ...]]
]
MarketLoader = Callable[[CompanyAnalysisRequest], SectionLoad[MarketSnapshot]]
BusinessLoader = Callable[[CompanyAnalysisRequest], SectionLoad[tuple[AnalysisFact, ...]]]
DisclosureLoader = Callable[
    [CompanyAnalysisRequest], SectionLoad[tuple[DisclosureFact, ...]]
]
NewsLoader = Callable[[CompanyAnalysisRequest], SectionLoad[tuple[NewsFact, ...]]]
SupplyLoader = Callable[[CompanyAnalysisRequest], SectionLoad[SupplySnapshot]]
ShortLoader = Callable[[CompanyAnalysisRequest], SectionLoad[ShortInterestSnapshot]]
ConsensusLoader = Callable[[CompanyAnalysisRequest], SectionLoad[ConsensusSnapshot]]
InvestorFlowLoader = Callable[[CompanyAnalysisRequest], SectionLoad[InvestorFlowSeries]]
ShortFlowLoader = Callable[[CompanyAnalysisRequest], SectionLoad[ShortFlowSeries]]
DerivedMetricsLoader = Callable[[CompanyAnalysisRequest], SectionLoad[DerivedMetrics]]
GovernanceLoader = Callable[[CompanyAnalysisRequest], SectionLoad[GovernanceEvents]]
CreditBalanceLoader = Callable[[CompanyAnalysisRequest], SectionLoad[CreditBalanceSeries]]
InstitutionalOwnershipLoader = Callable[
    [CompanyAnalysisRequest], SectionLoad[InstitutionalOwnershipSnapshot]
]
UpcomingEarningsLoader = Callable[
    [CompanyAnalysisRequest], SectionLoad[UpcomingEarningsEvent]
]
UsResearchLoader = Callable[[CompanyAnalysisRequest], SectionLoad[UsResearchSnapshot]]


def _unsupported(section: str, reason: str | None = None) -> SourceEvidence:
    return SourceEvidence(
        source=f"{section}_provider",
        section=section,
        revision=None,
        as_of=None,
        health=EvidenceHealth.UNSUPPORTED,
        blank_reason=reason or f"{section} provider not configured",
    )


def _empty(section: str, reason: str) -> SourceEvidence:
    return SourceEvidence(
        source=f"{section}_provider",
        section=section,
        revision=None,
        as_of=None,
        health=EvidenceHealth.EMPTY,
        blank_reason=reason,
    )


def _broken(section: str, source: str, exc: BaseException | None = None) -> SourceEvidence:
    """A provider exception as a BROKEN receipt. The exception class is kept (never its message —
    it can carry a URL or a key): 9 US governance sections were stored as a bare "provider failed"
    by 2026-10-04 and nothing left said which failure it was."""
    return SourceEvidence(
        source=source,
        section=section,
        revision=None,
        as_of=None,
        health=EvidenceHealth.BROKEN,
        blank_reason=f"{section} provider failed" + (f" ({type(exc).__name__})" if exc is not None else ""),
        error_code="PROVIDER_ERROR",
    )


def _validate_load(load: SectionLoad[T], section: str) -> SectionLoad[T]:
    if not isinstance(load, SectionLoad):
        raise ValueError(f"{section} loader must return SectionLoad")
    if load.evidence.section != section:
        raise ValueError(f"{section} loader returned evidence for another section")
    if load.evidence.health not in _USABLE:
        raise ValueError(f"{section} payload requires LIVE or STALE evidence")
    return load


def _evidence_id(request: CompanyAnalysisRequest, sections: tuple[SourceEvidence, ...]) -> str:
    encoded = json.dumps(
        {
            "symbol": request.symbol,
            "market": request.market,
            "pit_cutoff": request.pit_cutoff,
            "sections": [item.to_dict() for item in sections],
        },
        sort_keys=True,
        ensure_ascii=False,
        separators=(",", ":"),
    ).encode("utf-8")
    return f"evidence_{hashlib.sha256(encoded).hexdigest()[:24]}"


def _load_tuple_section(
    loader: Callable[[CompanyAnalysisRequest], SectionLoad[tuple[T, ...]]] | None,
    request: CompanyAnalysisRequest,
    *,
    section: str,
    item_type: type[T],
) -> tuple[tuple[T, ...], SourceEvidence]:
    if loader is None:
        return (), _unsupported(section)
    try:
        raw_load = loader(request)
    except SectionNoData as exc:
        return (), _empty(section, str(exc))
    except SectionUnavailable as exc:
        return (), _unsupported(section, str(exc))
    except Exception as exc:
        return (), _broken(section, f"{section}_provider", exc)
    load = _validate_load(raw_load, section)
    payload = load.payload
    if not isinstance(payload, tuple) or any(not isinstance(item, item_type) for item in payload):
        raise ValueError(f"{section} payload must be {item_type.__name__} tuple")
    pinned = {load.evidence.revision, *load.evidence.member_revisions}
    if any(getattr(item, "source_revision", None) not in pinned for item in payload):
        raise ValueError(f"{section} payload revision is not pinned by source evidence")
    return payload, load.evidence


def _load_payload_section(
    loader: Callable[[CompanyAnalysisRequest], SectionLoad[T]] | None,
    request: CompanyAnalysisRequest,
    *,
    section: str,
    payload_type: type[T],
) -> tuple[T | None, SourceEvidence]:
    """단일 payload 섹션 1개를 로드한다(설정 오류는 fail-loud · 운영 실패는 BROKEN 영수증).

    market/ownership/short 블록이 각자 펼쳐 쓰던 것과 같은 규약을 한 곳으로 모은 것이다 —
    심화 3축을 같은 모양으로 세 번 더 복사하면 pin 검사 한 줄이 빠져도 아무도 모른다(원칙 3).
    """
    if loader is None:
        return None, _unsupported(section)
    try:
        raw_load = loader(request)
    except SectionNoData as exc:
        return None, _empty(section, str(exc))
    except SectionUnavailable as exc:
        return None, _unsupported(section, str(exc))
    except Exception as exc:
        return None, _broken(section, f"{section}_provider", exc)
    load = _validate_load(raw_load, section)
    payload = load.payload
    if not isinstance(payload, payload_type):
        raise ValueError(f"{section} payload must be {payload_type.__name__}")
    pinned = {load.evidence.revision, *load.evidence.member_revisions}
    if getattr(payload, "source_revision", None) not in pinned:
        raise ValueError(f"{section} revision is not pinned by source evidence")
    return payload, load.evidence


#: Wall seconds of each section loader of the analysis being produced (the concurrent path — the
#: one the KR and US producers run), for a caller that logs where a request's time went
#: (``scripts/ops/data_jobs/analysis_requests.py``). ``None`` (the default) records nothing; the
#: analysis is the same either way.
SECTION_TIMINGS: ContextVar[dict[str, float] | None] = ContextVar("section_timings", default=None)


def _prefetch_concurrently(
    request: CompanyAnalysisRequest,
    loaders: dict[str, Callable[[CompanyAnalysisRequest], object] | None],
) -> dict[str, Callable[[CompanyAnalysisRequest], object] | None]:
    """Run every configured loader at once and hand back loaders that replay each outcome.

    The loaders are I/O-bound calls to independent providers, so one thread each is the point:
    the request's wall time becomes the slowest provider instead of their sum. A producer whose
    loader reads what another loader leaves behind makes that read wait for the value (its own
    lock or event) — this function imposes no order. The returned loaders give back the exact
    value or re-raise the exact exception of the one call, so the assembly below runs unchanged
    and the stored analysis is the same bytes as the sequential path. Every loader finishes
    before assembly (one failing never cancels the others; the sequential path ran each once).
    """
    active = {name: loader for name, loader in loaders.items() if loader is not None}
    if len(active) <= 1:
        return loaders
    # One worker per loader: a loader waiting on another's value holds its worker, so a smaller
    # pool could park every worker on a value whose loader has no worker left to run on.
    # Read here, in the caller's context: the pool's threads do not inherit it.
    sink = SECTION_TIMINGS.get()

    def timed(name: str, loader: Callable[[CompanyAnalysisRequest], object]):
        if sink is None:
            return loader

        def run(req: CompanyAnalysisRequest) -> object:
            started = time.perf_counter()
            try:
                return loader(req)
            finally:
                sink[name] = time.perf_counter() - started

        return run

    with ThreadPoolExecutor(
        max_workers=len(active), thread_name_prefix="analysis-section"
    ) as executor:
        futures = {
            name: executor.submit(timed(name, loader), request) for name, loader in active.items()
        }

    def replay(future: Future[object]) -> Callable[[CompanyAnalysisRequest], object]:
        def load(_request: CompanyAnalysisRequest) -> object:
            return future.result()

        return load

    return {name: (replay(futures[name]) if name in futures else None) for name in loaders}


def produce_company_analysis(
    request: CompanyAnalysisRequest,
    *,
    store: CompanyAnalysisStore,
    identity_loader: IdentityLoader,
    fundamentals_loader: FundamentalsLoader | None = None,
    market_loader: MarketLoader | None = None,
    business_loader: BusinessLoader | None = None,
    disclosure_loader: DisclosureLoader | None = None,
    news_loader: NewsLoader | None = None,
    supply_loader: SupplyLoader | None = None,
    short_loader: ShortLoader | None = None,
    consensus_loader: ConsensusLoader | None = None,
    investor_flow_loader: InvestorFlowLoader | None = None,
    short_flow_loader: ShortFlowLoader | None = None,
    derived_metrics_loader: DerivedMetricsLoader | None = None,
    governance_loader: GovernanceLoader | None = None,
    credit_balance_loader: CreditBalanceLoader | None = None,
    institutional_ownership_loader: InstitutionalOwnershipLoader | None = None,
    upcoming_earnings_loader: UpcomingEarningsLoader | None = None,
    us_research_loader: UsResearchLoader | None = None,
    benchmark_label: str | None = None,
    benchmark_closes: dict[str, float] | None = None,
    valuation_builder: (
        Callable[
            [MarketSnapshot | None, tuple[FinancialPeriod, ...]], ValuationSnapshot | None
        ]
        | None
    ) = None,
    concurrent_sections: bool = False,
) -> CompanyAnalysis:
    """Fetch configured sections once, isolate operational failures, and atomically save.

    Loader contract/configuration errors fail before the store write. Runtime provider exceptions
    become a redacted BROKEN receipt and never manufacture a payload.

    ``concurrent_sections`` runs the loaders at the same time (:func:`_prefetch_concurrently`).
    Off by default: a caller turns it on once its loaders are safe to run together.
    """
    if concurrent_sections:
        fetched = _prefetch_concurrently(
            request,
            {
                "identity": identity_loader,
                "fundamentals": fundamentals_loader,
                "price_bars": market_loader,
                "business": business_loader,
                "disclosures": disclosure_loader,
                "news": news_loader,
                "ownership": supply_loader,
                "short": short_loader,
                "consensus": consensus_loader,
                "investor_flow": investor_flow_loader,
                "short_flow": short_flow_loader,
                "derived_metrics": derived_metrics_loader,
                "governance": governance_loader,
                "credit_balance": credit_balance_loader,
                "institutional_ownership": institutional_ownership_loader,
                "earnings_event": upcoming_earnings_loader,
                "us_research": us_research_loader,
            },
        )
        identity_loader = fetched["identity"]  # type: ignore[assignment]
        fundamentals_loader = fetched["fundamentals"]  # type: ignore[assignment]
        market_loader = fetched["price_bars"]  # type: ignore[assignment]
        business_loader = fetched["business"]  # type: ignore[assignment]
        disclosure_loader = fetched["disclosures"]  # type: ignore[assignment]
        news_loader = fetched["news"]  # type: ignore[assignment]
        supply_loader = fetched["ownership"]  # type: ignore[assignment]
        short_loader = fetched["short"]  # type: ignore[assignment]
        consensus_loader = fetched["consensus"]  # type: ignore[assignment]
        investor_flow_loader = fetched["investor_flow"]  # type: ignore[assignment]
        short_flow_loader = fetched["short_flow"]  # type: ignore[assignment]
        derived_metrics_loader = fetched["derived_metrics"]  # type: ignore[assignment]
        governance_loader = fetched["governance"]  # type: ignore[assignment]
        credit_balance_loader = fetched["credit_balance"]  # type: ignore[assignment]
        institutional_ownership_loader = fetched["institutional_ownership"]  # type: ignore[assignment]
        upcoming_earnings_loader = fetched["earnings_event"]  # type: ignore[assignment]
        us_research_loader = fetched["us_research"]  # type: ignore[assignment]
    try:
        raw_identity_load = identity_loader(request)
    except SectionNoData as exc:
        identity = CompanyIdentity(
            symbol=request.symbol, market=request.market, name=request.fallback_name
        )
        identity_evidence = _empty("identity", str(exc))
    except SectionUnavailable as exc:
        identity = CompanyIdentity(
            symbol=request.symbol, market=request.market, name=request.fallback_name
        )
        identity_evidence = _unsupported("identity", str(exc))
    except Exception as exc:
        identity = CompanyIdentity(
            symbol=request.symbol, market=request.market, name=request.fallback_name
        )
        identity_evidence = _broken("identity", "identity_provider", exc)
    else:
        identity_load = _validate_load(raw_identity_load, "identity")
        identity = identity_load.payload
        identity_evidence = identity_load.evidence
        if identity.symbol != request.symbol or identity.market != request.market:
            raise ValueError("identity loader returned another instrument")

    periods: tuple[FinancialPeriod, ...] = ()
    if fundamentals_loader is None:
        fundamentals_evidence = _unsupported("fundamentals")
    else:
        try:
            raw_fundamentals_load = fundamentals_loader(request)
        except SectionNoData as exc:
            fundamentals_evidence = _empty("fundamentals", str(exc))
        except SectionUnavailable as exc:
            fundamentals_evidence = _unsupported("fundamentals", str(exc))
        except Exception as exc:
            fundamentals_evidence = _broken("fundamentals", "fundamentals_provider", exc)
        else:
            fundamentals_load = _validate_load(raw_fundamentals_load, "fundamentals")
            periods = fundamentals_load.payload
            if not isinstance(periods, tuple) or any(
                not isinstance(item, FinancialPeriod) for item in periods
            ):
                raise ValueError("fundamentals payload must be FinancialPeriod tuple")
            pinned = {
                fundamentals_load.evidence.revision,
                *fundamentals_load.evidence.member_revisions,
            }
            if any(item.source_revision not in pinned for item in periods):
                raise ValueError("financial period revision is not pinned by source evidence")
            fundamentals_evidence = fundamentals_load.evidence

    market_snapshot: MarketSnapshot | None = None
    chart_series: ChartSeries | None = None
    if market_loader is None:
        market_evidence = _unsupported("price_bars")
    else:
        try:
            raw_market_load = market_loader(request)
        except SectionNoData as exc:
            market_evidence = _empty("price_bars", str(exc))
        except SectionUnavailable as exc:
            market_evidence = _unsupported("price_bars", str(exc))
        except Exception as exc:
            market_evidence = _broken("price_bars", "market_provider", exc)
        else:
            market_load = _validate_load(raw_market_load, "price_bars")
            market_snapshot = market_load.payload
            if not isinstance(market_snapshot, MarketSnapshot):
                raise ValueError("market payload must be MarketSnapshot")
            pinned = {
                market_load.evidence.revision,
                *market_load.evidence.member_revisions,
            }
            if market_snapshot.bar_revision not in pinned:
                raise ValueError("market snapshot revision is not pinned by source evidence")
            if market_load.chart_series is not None:
                if not isinstance(market_load.chart_series, ChartSeries):
                    raise ValueError("market chart_series must be a ChartSeries")
                if market_load.chart_series.bar_set_id not in pinned:
                    raise ValueError("market chart_series revision is not pinned by source evidence")
                chart_series = market_load.chart_series
            market_evidence = market_load.evidence

    business_facts, business_evidence = _load_tuple_section(
        business_loader, request, section="business", item_type=AnalysisFact
    )
    disclosures, disclosures_evidence = _load_tuple_section(
        disclosure_loader, request, section="disclosures", item_type=DisclosureFact
    )
    news, news_evidence = _load_tuple_section(
        news_loader, request, section="news", item_type=NewsFact
    )
    supply_snapshot: SupplySnapshot | None = None
    if supply_loader is None:
        supply_evidence = _unsupported("ownership")
    else:
        try:
            raw_supply_load = supply_loader(request)
        except SectionNoData as exc:
            supply_evidence = _empty("ownership", str(exc))
        except SectionUnavailable as exc:
            supply_evidence = _unsupported("ownership", str(exc))
        except Exception as exc:
            supply_evidence = _broken("ownership", "ownership_provider", exc)
        else:
            supply_load = _validate_load(raw_supply_load, "ownership")
            if not isinstance(supply_load.payload, SupplySnapshot):
                raise ValueError("ownership payload must be SupplySnapshot")
            pinned = {
                supply_load.evidence.revision,
                *supply_load.evidence.member_revisions,
            }
            if supply_load.payload.source_revision not in pinned:
                raise ValueError("supply revision is not pinned by source evidence")
            supply_snapshot = supply_load.payload
            supply_evidence = supply_load.evidence

    short_interest: ShortInterestSnapshot | None = None
    if short_loader is None:
        short_evidence = _unsupported("short")
    else:
        try:
            raw_short_load = short_loader(request)
        except SectionNoData as exc:
            short_evidence = _empty("short", str(exc))
        except SectionUnavailable as exc:
            short_evidence = _unsupported("short", str(exc))
        except Exception as exc:
            short_evidence = _broken("short", "short_provider", exc)
        else:
            short_load = _validate_load(raw_short_load, "short")
            if not isinstance(short_load.payload, ShortInterestSnapshot):
                raise ValueError("short payload must be ShortInterestSnapshot")
            pinned = {
                short_load.evidence.revision,
                *short_load.evidence.member_revisions,
            }
            if short_load.payload.source_revision not in pinned:
                raise ValueError("short revision is not pinned by source evidence")
            short_interest = short_load.payload
            short_evidence = short_load.evidence

    consensus, consensus_evidence = _load_payload_section(
        consensus_loader, request, section="consensus", payload_type=ConsensusSnapshot
    )
    investor_flow, investor_flow_evidence = _load_payload_section(
        investor_flow_loader, request, section="investor_flow", payload_type=InvestorFlowSeries
    )
    short_flow, short_flow_evidence = _load_payload_section(
        short_flow_loader, request, section="short_flow", payload_type=ShortFlowSeries
    )
    derived_metrics, derived_metrics_evidence = _load_payload_section(
        derived_metrics_loader, request, section="derived_metrics", payload_type=DerivedMetrics
    )
    governance, governance_evidence = _load_payload_section(
        governance_loader, request, section="governance", payload_type=GovernanceEvents
    )
    credit_balance, credit_balance_evidence = _load_payload_section(
        credit_balance_loader, request, section="credit_balance",
        payload_type=CreditBalanceSeries,
    )
    institutional_ownership = None
    institutional_ownership_evidence = None
    if institutional_ownership_loader is not None:
        institutional_ownership, institutional_ownership_evidence = _load_payload_section(
            institutional_ownership_loader, request, section="institutional_ownership",
            payload_type=InstitutionalOwnershipSnapshot,
        )
    upcoming_earnings = None
    upcoming_earnings_evidence = None
    if upcoming_earnings_loader is not None:
        upcoming_earnings, upcoming_earnings_evidence = _load_payload_section(
            upcoming_earnings_loader, request, section="earnings_event",
            payload_type=UpcomingEarningsEvent,
        )
    us_research = None
    us_research_evidence = None
    if us_research_loader is not None:
        us_research, us_research_evidence = _load_payload_section(
            us_research_loader, request, section="us_research",
            payload_type=UsResearchSnapshot,
        )

    sections = (
        identity_evidence,
        business_evidence,
        fundamentals_evidence,
        disclosures_evidence,
        market_evidence,
        news_evidence,
        supply_evidence,
        short_evidence,
        consensus_evidence,
        investor_flow_evidence,
        short_flow_evidence,
        derived_metrics_evidence,
        governance_evidence,
        credit_balance_evidence,
        *((institutional_ownership_evidence,) if institutional_ownership_evidence else ()),
        *((upcoming_earnings_evidence,) if upcoming_earnings_evidence else ()),
        *((us_research_evidence,) if us_research_evidence else ()),
    )
    evidence = InstrumentEvidence(
        evidence_set_id=_evidence_id(request, sections),
        symbol=request.symbol,
        market=request.market,
        pit_cutoff=request.pit_cutoff,
        sections=sections,
    )
    analysis = build_company_analysis(
        revision=f"company_analysis:{request.generator_revision}",
        evidence=evidence,
        identity=identity,
        business_facts=business_facts,
        financial_periods=periods,
        disclosures=disclosures,
        market_snapshot=market_snapshot,
        supply_snapshot=supply_snapshot,
        short_interest=short_interest,
        news=news,
        chart_series=chart_series,
        consensus=consensus,
        investor_flow=investor_flow,
        short_flow=short_flow,
        derived_metrics=derived_metrics,
        governance=governance,
        credit_balance=credit_balance,
        institutional_ownership=institutional_ownership,
        upcoming_earnings=upcoming_earnings,
        us_research=us_research,
        benchmark_label=benchmark_label,
        benchmark_closes=benchmark_closes,
        valuation_builder=valuation_builder,
    )
    store.save(analysis)
    return analysis


__all__ = [
    "CompanyAnalysisRequest", "SectionLoad", "SectionNoData", "SectionUnavailable",
    "produce_company_analysis",
]
