"""Re-export shim — KisTransport promoted to engine/shared/kis/transport.py (SCAN-4).

Implementation moved to ``engine.shared.kis.transport`` for the shared read-only KIS
stack (the order path reuses the exact same request core). This shim preserves
existing ``v3_trader.execution.kis_transport`` imports unchanged.
"""
from __future__ import annotations

from engine.shared.kis.transport import KisApiError, KisTransport

__all__ = ["KisApiError", "KisTransport"]
