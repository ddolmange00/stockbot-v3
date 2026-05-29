"""Live market data seam (seam ③).

The watcher reads prices through DataFeedProtocol only. No live implementation
exists in Phase 3 (no broker feed yet); the KIS/Polygon adapters plug in at
Phase 5. Until then, PriceSnapshot is constructed directly in tests.
"""
from __future__ import annotations

from v3_trader.feed.models import DataFeedProtocol, PriceSnapshot

__all__ = ["DataFeedProtocol", "PriceSnapshot"]
