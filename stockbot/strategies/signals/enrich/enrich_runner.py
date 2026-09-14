"""ENRICH runner table (skeleton §6 U2) — the provider-gated soft enrichers as DATA, not an if-chain.

WHY (coupling_map T2/T5): the orchestrator's per-symbol enrichment was 12 hand-written
``if <provider present> and _enrich_on(toggle, "<name>"): votes.extend(enrich_X(...))`` branches.
Adding an enricher meant editing that chain. Here each enricher is ONE table row
(name, expensive_fetch_capped, run) and ``run_enrichers`` iterates the table applying uniform gates.

BEHAVIOR-INVARIANT: ``run_enrichers`` extends the caller's ``votes`` list IN PLACE, in table order,
applying exactly the gates the if-chain did:
  - ``_enrich_on(toggle, name)`` (toggle gate — same helper, moved here),
  - if ``expensive_fetch_capped``: also the shared top-N eligibility
    (``ctx.intraday_eligible``; includes per-symbol KRX supply/short calls),
  - the per-enricher provider-presence gate lives in each row's ``run`` (so an absent provider
    yields ``[]``, identical to the branch being skipped).
Extending in place preserves the original partial-failure semantics: the caller wraps the loop in
its soft-enrichment try/except, so if one enricher raises, the votes accumulated before it are kept.
"""
from __future__ import annotations

from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime

from stockbot.shared.contracts.scanner_models import SpecialistVote
from stockbot.strategies.engine_registry import EngineToggleConfig
from stockbot.strategies.signals.enrich import (
    BrokerFlowProvider,
    CreditBalanceProvider,
    DisclosureProvider,
    DynamicMomentumProvider,
    ForeignMemberProvider,
    FundamentalsProvider,
    IntradayBarsProvider,
    NewsVelocityProvider,
    OrderBookProvider,
    ResidualMomentumProvider,
    RsRatingProvider,
    SectorRsProvider,
    ShortInterestProvider,
    SupplyFlowProvider,
    enrich_broker_flow,
    enrich_credit_balance,
    enrich_disclosure,
    enrich_factor_momentum,
    enrich_foreign_member,
    enrich_fundamentals,
    enrich_intraday,
    enrich_news,
    enrich_obi,
    enrich_rs_rating,
    enrich_sector,
    enrich_supply_short,
)


def _enrich_on(toggle: EngineToggleConfig | None, name: str) -> bool:
    """ENRICH 엔진 토글 게이트. None(미설정)이면 on(동작 불변), 아니면 registry is_enabled.

    대표님 비전: ORB/VWAP(intraday_signals)·수급·뉴스 등 provider-게이팅 엔진도 SCAN_DISABLED_ENGINES로
    함수 꼬임 없이 끌 수 있게. 끄면 그 enrich 호출만 skip — vote/태그 생성 안 함(랭킹·가중 무변경, 원칙 G).
    """
    return toggle is None or toggle.is_enabled(name)


@dataclass(frozen=True)
class EnrichContext:
    """Everything one symbol's enrichers need. ``intraday_eligible`` = the per-symbol top-N cap
    membership ``(intraday_symbols is None or symbol in intraday_symbols)`` computed once upstream."""

    symbol: str
    trading_date: str
    news_now: datetime | None
    intraday_eligible: bool
    supply: SupplyFlowProvider | None = None
    short: ShortInterestProvider | None = None
    news: NewsVelocityProvider | None = None
    intraday: IntradayBarsProvider | None = None
    order_book: OrderBookProvider | None = None
    broker: BrokerFlowProvider | None = None
    foreign_member: ForeignMemberProvider | None = None
    sector_rs: SectorRsProvider | None = None
    rs_rating: RsRatingProvider | None = None
    residual_momentum: ResidualMomentumProvider | None = None
    dynamic_momentum: DynamicMomentumProvider | None = None
    fundamentals: FundamentalsProvider | None = None
    disclosure: DisclosureProvider | None = None
    credit: CreditBalanceProvider | None = None


# (toggle_name, expensive_fetch_capped, run) — ORDER == original if-chain order (vote order kept).
# Each ``run`` replicates its branch's provider-presence gate exactly (absent provider → []).
ENRICH_RUNNERS: tuple[tuple[str, bool, Callable[[EnrichContext], list[SpecialistVote]]], ...] = (
    # supply_short: the only branch with NO provider-present gate (enrich_supply_short handles None).
    ("supply_short", True, lambda c: enrich_supply_short(
        c.symbol, c.trading_date, supply_provider=c.supply, short_provider=c.short)),
    ("news_velocity", False, lambda c: (
        enrich_news(c.symbol, c.news_now, news_provider=c.news)
        if (c.news is not None and c.news_now is not None) else [])),
    ("intraday_signals", True, lambda c: (
        enrich_intraday(c.symbol, intraday_provider=c.intraday) if c.intraday is not None else [])),
    ("order_book_imbalance", True, lambda c: (
        enrich_obi(c.symbol, order_book_provider=c.order_book)
        if c.order_book is not None else [])),
    ("broker_flow", True, lambda c: (
        enrich_broker_flow(c.symbol, broker_provider=c.broker) if c.broker is not None else [])),
    ("foreign_member", True, lambda c: (
        enrich_foreign_member(c.symbol, foreign_member_provider=c.foreign_member)
        if c.foreign_member is not None else [])),
    ("sector_rs", False, lambda c: (
        enrich_sector(c.symbol, sector_rs_provider=c.sector_rs)
        if c.sector_rs is not None else [])),
    ("rs_rating", False, lambda c: (
        enrich_rs_rating(c.symbol, rs_rating_provider=c.rs_rating)
        if c.rs_rating is not None else [])),
    ("factor_momentum", False, lambda c: (
        enrich_factor_momentum(
            c.symbol,
            residual_momentum_provider=c.residual_momentum,
            dynamic_momentum_provider=c.dynamic_momentum,
        )
        if (c.residual_momentum is not None or c.dynamic_momentum is not None) else [])),
    ("fundamentals", False, lambda c: (
        enrich_fundamentals(c.symbol, fundamentals_provider=c.fundamentals)
        if c.fundamentals is not None else [])),
    ("dart_disclosure", False, lambda c: (
        enrich_disclosure(c.symbol, disclosure_provider=c.disclosure)
        if c.disclosure is not None else [])),
    ("credit_balance", False, lambda c: (
        enrich_credit_balance(c.symbol, c.trading_date, credit_provider=c.credit)
        if c.credit is not None else [])),
)


class EnricherError(RuntimeError):
    """Names the optional enricher that failed while retaining the original cause."""

    def __init__(self, enricher_name: str, cause: Exception) -> None:
        self.enricher_name = enricher_name
        self.cause_type = type(cause).__name__
        super().__init__(str(cause))


def run_enrichers(
    votes: list[SpecialistVote],
    ctx: EnrichContext,
    toggle: EngineToggleConfig | None,
    *,
    errors: list[EnricherError] | None = None,
) -> None:
    """Apply every enabled enricher to ``ctx``, extending ``votes`` IN PLACE (table order).

    기본(``errors=None``)은 첫 실패를 raise 하는 기존 계약을 유지한다. 생산 스캔은 ``errors``를
    넘겨 실패를 기록하면서 다음 독립 enricher까지 계속 실행한다. 한 선택 데이터 소스의 장애가
    뒤쪽 fundamentals/disclosure 같은 무관한 사실까지 누락시키면 안 된다.
    """
    for name, intraday_capped, run in ENRICH_RUNNERS:
        if not _enrich_on(toggle, name):
            continue
        if intraday_capped and not ctx.intraday_eligible:
            continue
        try:
            votes.extend(run(ctx))
        except Exception as exc:
            error = EnricherError(name, exc)
            if errors is None:
                raise error from exc
            errors.append(error)
