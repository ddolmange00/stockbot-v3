"""Re-export shim — KisTokenManager promoted to engine/shared/kis/auth.py (SCAN-4).

Implementation moved to ``trade.shared.kis.auth`` for the shared read-only KIS stack.
This shim preserves existing ``v3_trader.execution.kis_auth`` imports unchanged.
NOTE: the logger muting (httpx/httpcore) runs at trade.shared.kis.auth import time, so
importing this shim still triggers it — order preserved for live_boot.
"""
from __future__ import annotations

from trade.shared.kis.auth import KisAuthError, KisTokenManager, _fingerprint

__all__ = ["KisAuthError", "KisTokenManager", "_fingerprint"]
