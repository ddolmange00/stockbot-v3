"""Live market data seam (seam ③).

The watcher reads prices through DataFeedProtocol only. No live implementation
exists in Phase 3 (no broker feed yet); the KIS/Polygon adapters plug in at
Phase 5. Until then, PriceSnapshot is constructed directly in tests.
"""
from __future__ import annotations

from engine.shared.contracts.feed_models import DataFeedProtocol, PriceSnapshot

__all__ = ["DataFeedProtocol", "PriceSnapshot"]
