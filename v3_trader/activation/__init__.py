"""ActivationEngine package: promotes watch candidates to ACTIVATED."""
from __future__ import annotations

from v3_trader.activation.activation_engine import ActivationEngine
from v3_trader.activation.conditions import (
    ActivationParams,
    CatalystConfirm,
    LevelRespect,
    MarketRegimeOk,
    OrbHold,
    PreRangeHold,
    SectorAlignment,
    SpreadOk,
    VwapControl,
    build_default_conditions,
)
from v3_trader.activation.defaults import DEFAULT_CORROBORATION_MAP
from v3_trader.activation.models import (
    ActivationCondition,
    ActivationContext,
    ActivationResult,
    ActivationState,
    ConditionOutcome,
)
from v3_trader.activation.rvol_band import (
    RvolBand,
    RvolBandClassifier,
    RvolBandParams,
    RvolBandResult,
)

__all__ = [
    "DEFAULT_CORROBORATION_MAP",
    "ActivationCondition",
    "ActivationContext",
    "ActivationEngine",
    "ActivationParams",
    "ActivationResult",
    "ActivationState",
    "CatalystConfirm",
    "ConditionOutcome",
    "LevelRespect",
    "MarketRegimeOk",
    "OrbHold",
    "PreRangeHold",
    "RvolBand",
    "RvolBandClassifier",
    "RvolBandParams",
    "RvolBandResult",
    "SectorAlignment",
    "SpreadOk",
    "VwapControl",
    "build_default_conditions",
]
