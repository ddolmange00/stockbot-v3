"""Re-export shim — KisReadOnlyClient promoted to engine/shared/kis/client.py (SCAN-4).

Implementation moved to ``engine.shared.kis.client`` so v3_discord can share the
read-only KIS client (it cannot import v3_trader). KisReadOnlyClient has no order
methods — order submission stays in engine.entry.execution.kis_order_client. This
shim preserves existing ``v3_trader.execution.kis_client`` imports unchanged
(Holding + KisApiError are re-exported there for back-compat).
"""
from __future__ import annotations

from engine.shared.kis.client import Holding, KisApiError, KisReadOnlyClient

__all__ = ["Holding", "KisApiError", "KisReadOnlyClient"]
