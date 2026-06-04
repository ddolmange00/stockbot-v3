"""Re-export shim — KisTokenManager promoted to common/kis/auth.py (SCAN-4).

Implementation moved to ``common.kis.auth`` for the shared read-only KIS stack.
This shim preserves existing ``v3_trader.execution.kis_auth`` imports unchanged.
NOTE: the logger muting (httpx/httpcore) runs at common.kis.auth import time, so
importing this shim still triggers it — order preserved for live_boot.
"""
from __future__ import annotations

from common.kis.auth import KisAuthError, KisTokenManager, _fingerprint

__all__ = ["KisAuthError", "KisTokenManager", "_fingerprint"]
