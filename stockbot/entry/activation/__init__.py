"""ActivationEngine package: promotes watch candidates to ACTIVATED."""
from __future__ import annotations

from stockbot.entry.activation.activation_engine import ActivationEngine
from stockbot.entry.activation.conditions import (
    ActivationParams,
    CatalystConfirm,
    LevelRespect,
    OrbHold,
    PreRangeHold,
    SectorAlignment,
    SpreadOk,
    VwapControl,
    build_default_conditions,
)
from stockbot.entry.activation.defaults import DEFAULT_CORROBORATION_MAP
from stockbot.entry.activation.models import (
    ActivationCondition,
    ActivationContext,
    ActivationResult,
    ActivationState,
    ConditionOutcome,
)
from stockbot.entry.activation.rvol_band import (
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
