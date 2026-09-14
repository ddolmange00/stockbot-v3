"""BoardContextProvider seam — per-board index bars + market investor flow for MarketContext.

``build_market_context`` accepts optional board (KOSPI/KOSDAQ) index OHLCV and market-level
investor-flow series to fill the trend / volatility / kr_flow board sub-states. Those sub-states are
SOFT cohort axes (provenance/measurement), NOT gates and NOT ranking weight — trade-inert (flow/03
§0). This Protocol is the SCAN-LEVEL seam the live adapter implements; ``scan_orchestrator`` reads it
ONCE per scan (one fetch per board, mirroring ``MarketBreadthProvider``) and passes the series to the
builder. A ``None`` return = that input is not measurable / not wired, so the builder leaves the
corresponding sub-state ``None`` (honest — never a fabricated regime).
"""
from __future__ import annotations

from typing import TYPE_CHECKING, Protocol, runtime_checkable

if TYPE_CHECKING:
    from collections.abc import Sequence

    from stockbot.shared.contracts.daily_bar import DailyBar
    from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay


@runtime_checkable
class BoardContextProvider(Protocol):
    """Per-board (``"KOSPI"``/``"KOSDAQ"``) index bars + market investor flow, SCAN-LEVEL.

    Both methods return completed-session series in chronological (oldest-first) order, or ``None``
    when unavailable. The live adapter fetches once per board and caches for the scan's lifetime.
    """

    def get_index_bars(self, board: str) -> Sequence[DailyBar] | None:
        ...

    def get_investor_flow(self, board: str) -> Sequence[InvestorFlowDay] | None:
        ...
