"""Re-export shim — KIS config promoted to engine/shared/kis/config.py (SCAN-4).

The implementation moved to ``engine.shared.kis.config`` so the v3_discord scanner can
share the read-only KIS stack (v3_discord cannot import v3_trader). This shim
preserves every existing ``v3_trader.execution.kis_config`` import unchanged
(order path + tests), per architecture.md "v3_trader는 common 재export로 무동작 보장".
"""
from __future__ import annotations

from engine.shared.kis.config import (
    PAPER_TR_IDS,
    KisConfig,
    KisConfigError,
    TrIds,
    from_settings,
)

__all__ = ["PAPER_TR_IDS", "KisConfig", "KisConfigError", "TrIds", "from_settings"]
