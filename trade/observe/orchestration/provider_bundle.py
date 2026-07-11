"""ScannerProviderBundle — typed home for the enrichment provider objects (skeleton §6 U1).

WHY (coupling_map T1/T3): ``run_scan`` takes 19 provider/sink kwargs, ``run_scan_once`` threads 16,
and ``execute_live_scan`` repeats the provider list in TWO call blocks (capture / non-capture). A new
provider means editing all of those sites. This bundle is the single typed container an assembler
fills once; ``as_run_scan_kwargs()`` expands it to the exact keyword arguments ``run_scan`` /
``run_scan_once`` already accept, so the call sites stop repeating the provider list.

BEHAVIOR-INVARIANT BY CONSTRUCTION: ``as_run_scan_kwargs()`` returns the SAME ``*_provider`` kwargs
(by name and value) the call sites pass today — an unset provider stays ``None``, exactly as the
current defaulted kwargs resolve. ``run_scan`` / ``run_scan_once`` are NOT changed; only the call
sites swap their repeated provider kwargs for ``**bundle.as_run_scan_kwargs()``.

SCOPE: the 17 providers ``run_scan_once`` accepts (the set ``execute_live_scan`` threads). It
intentionally OMITS ``foreign_member_provider`` (run_scan_once has no such param; it is never wired
in the live path) so the same bundle splats cleanly into BOTH the run_scan_once and the direct
run_scan call. ``daily_history`` is included (the live path passes the BarProvider as the daily-
history provider).
"""
from __future__ import annotations

from dataclasses import dataclass
from typing import Any

from trade.observe.market_context.board_context import BoardContextProvider

# DailyHistoryProvider / StockStatusProvider are Protocols defined in scan_orchestrator. Importing
# the names here is safe (scan_orchestrator does NOT import this module — no cycle).
from trade.observe.orchestration.scan_orchestrator import (
    DailyHistoryProvider,
    StockStatusProvider,
)
from trade.strategy.signals.enrich import (
    BrokerFlowProvider,
    CreditBalanceProvider,
    DisclosureProvider,
    DynamicMomentumProvider,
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
    residual_momentum: ResidualMomentumProvider | None = None
    dynamic_momentum: DynamicMomentumProvider | None = None
    market_breadth: MarketBreadthProvider | None = None
    board_context: BoardContextProvider | None = None

    def as_run_scan_kwargs(self) -> dict[str, Any]:
        """The exact ``*_provider`` keyword arguments ``run_scan`` / ``run_scan_once`` accept.

        Field name → ``<name>_provider`` kwarg. Returns ALL 17 (None for unset) so the result is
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
            "residual_momentum_provider": self.residual_momentum,
            "dynamic_momentum_provider": self.dynamic_momentum,
            "market_breadth_provider": self.market_breadth,
            "board_context_provider": self.board_context,
        }
