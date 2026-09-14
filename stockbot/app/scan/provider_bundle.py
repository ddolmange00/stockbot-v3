"""ScannerProviderBundle — typed home for the enrichment provider objects (skeleton §6 U1).

WHY (coupling_map T1/T3): ``run_scan`` and ``run_scan_once`` take the same provider surface,
and ``execute_live_scan`` repeats the provider list in TWO call blocks (capture / non-capture). A new
provider means editing all of those sites. This bundle is the single typed container an assembler
fills once; ``as_run_scan_kwargs()`` expands it to the exact keyword arguments ``run_scan`` /
``run_scan_once`` already accept, so the call sites stop repeating the provider list.

BEHAVIOR-INVARIANT BY CONSTRUCTION: ``as_run_scan_kwargs()`` returns the SAME ``*_provider`` kwargs
(by name and value) the call sites pass today — an unset provider stays ``None``, exactly as the
current defaulted kwargs resolve. The call sites pass the same provider bundle to both scan paths.

SCOPE: the 18 providers both scan entry points accept (the set ``execute_live_scan`` threads).
``daily_history`` is included (the live path passes the BarProvider as the daily-history provider).
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

# DailyHistoryProvider / StockStatusProvider are Protocols defined in scan_orchestrator. Importing
# the names here is safe (scan_orchestrator does NOT import this module — no cycle).
from stockbot.app.scan.scan_orchestrator import (
    DailyHistoryProvider,
    StockStatusProvider,
)
from stockbot.market_data.market_context.board_context import BoardContextProvider
from stockbot.strategies.signals.enrich import (
    BrokerFlowProvider,
    CreditBalanceProvider,
    DisclosureProvider,
    DynamicMomentumProvider,
    ForeignMemberProvider,
    FundamentalsProvider,
    IntradayBarsProvider,
    MarketBreadthProvider,
    NewsVelocityProvider,
    OrderBookProvider,
    ResidualMomentumProvider,
    RsRatingProvider,
    SectorRsProvider,
    ShortInterestProvider,
    SupplyFlowProvider,
)


@dataclass(frozen=True)
class ScannerProviderBundle:
    """The enrichment providers threaded into one scan. All optional (unset = None = not wired)."""

    supply: SupplyFlowProvider | None = None
    short: ShortInterestProvider | None = None
    daily_history: DailyHistoryProvider | None = None
    status: StockStatusProvider | None = None
    news: NewsVelocityProvider | None = None
    intraday: IntradayBarsProvider | None = None
    order_book: OrderBookProvider | None = None
    sector_rs: SectorRsProvider | None = None
    rs_rating: RsRatingProvider | None = None
    fundamentals: FundamentalsProvider | None = None
    disclosure: DisclosureProvider | None = None
    credit: CreditBalanceProvider | None = None
    broker: BrokerFlowProvider | None = None
    foreign_member: ForeignMemberProvider | None = None
    residual_momentum: ResidualMomentumProvider | None = None
    dynamic_momentum: DynamicMomentumProvider | None = None
    market_breadth: MarketBreadthProvider | None = None
    board_context: BoardContextProvider | None = None

    def as_run_scan_kwargs(self) -> dict[str, Any]:
        """The exact ``*_provider`` keyword arguments ``run_scan`` / ``run_scan_once`` accept.

        Field name → ``<name>_provider`` kwarg. Returns ALL 18 (None for unset) so the result is
        identical to today's explicit per-provider passing (where an omitted kwarg defaults None).
        """
        return {
            "supply_provider": self.supply,
            "short_provider": self.short,
            "daily_history_provider": self.daily_history,
            "status_provider": self.status,
            "news_provider": self.news,
            "intraday_provider": self.intraday,
            "order_book_provider": self.order_book,
            "sector_rs_provider": self.sector_rs,
            "rs_rating_provider": self.rs_rating,
            "fundamentals_provider": self.fundamentals,
            "disclosure_provider": self.disclosure,
            "credit_provider": self.credit,
            "broker_provider": self.broker,
            "foreign_member_provider": self.foreign_member,
            "residual_momentum_provider": self.residual_momentum,
            "dynamic_momentum_provider": self.dynamic_momentum,
            "market_breadth_provider": self.market_breadth,
            "board_context_provider": self.board_context,
        }
