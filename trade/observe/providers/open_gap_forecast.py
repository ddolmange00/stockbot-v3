"""Deterministic next-KOSPI-open forecast contract with explicit exclusions."""

from __future__ import annotations

import math
from collections.abc import Mapping
from dataclasses import dataclass
from typing import Any

_GROUPS = {
    "KORU": "LEVERAGED_KR_ETF",
    "NQ": "US_INDEX",
    "SPX": "US_INDEX",
    "USD_KRW": "FX",
    "SMSN": "KR_STOCK_PROXY",
    "HYNX": "KR_STOCK_PROXY",
}
_ACCEPTED_QUALITY = frozenset({"OK", "LIVE_OK", "OBSERVED"})


@dataclass(frozen=True)
class OpenGapModel:
    weights: Mapping[str, float]
    intercept: float
    residual_q20: float
    residual_q80: float
    training_end_session: str
    n_train: int
    walk_forward_mae: float | None = None
    direction_hit_rate: float | None = None
    model_version: str = "open-gap-ridge.v1"


def _finite(value: object) -> float | None:
    try:
        result = float(value)
    except (TypeError, ValueError):
        return None
    return result if math.isfinite(result) else None


def forecast_next_open(
    inputs: Mapping[str, Mapping[str, Any]], model: OpenGapModel
) -> dict[str, Any]:
    used: dict[str, dict[str, Any]] = {}
    excluded: dict[str, str] = {}
    groups: set[str] = set()
    weighted = float(model.intercept)
    for name, weight in sorted(model.weights.items()):
        row = inputs.get(name)
        if not isinstance(row, Mapping):
            excluded[name] = "MISSING"
            continue
        value = _finite(row.get("return_pct"))
        age_s = _finite(row.get("age_s"))
        quality = str(row.get("quality") or "").upper()
        if value is None:
            excluded[name] = "INVALID_RETURN"
        elif age_s is None or age_s > 300:
            excluded[name] = "STALE"
        elif quality not in _ACCEPTED_QUALITY:
            excluded[name] = f"QUALITY_{quality or 'UNKNOWN'}"
        elif abs(value) > 25:
            excluded[name] = "EXTREME_RETURN"
        else:
            weighted += float(weight) * value
            groups.add(_GROUPS.get(name, name))
            used[name] = {
                "return_pct": value,
                "age_s": age_s,
                "quality": quality,
                "weight": float(weight),
                "feature_value": value,
                "normalization": "RAW_MODEL_FEATURE",
            }
    if model.n_train < 60:
        status = "INSUFFICIENT_SAMPLE"
    elif len(groups) < 2:
        status = "UNAVAILABLE_INSUFFICIENT_INPUTS"
    else:
        status = "OBSERVED"
    forecast = round(weighted, 6) if status == "OBSERVED" else None
    spread = max(0.01, abs(model.residual_q80 - model.residual_q20))
    probability = (
        round(1.0 / (1.0 + math.exp(-forecast / spread)), 6)
        if forecast is not None
        else None
    )
    return {
        "schema": "open_gap_forecast.v1",
        "status": status,
        "forecast_pct": forecast,
        "interval_low": round(weighted + model.residual_q20, 6) if forecast is not None else None,
        "interval_high": round(weighted + model.residual_q80, 6) if forecast is not None else None,
        "prob_gap_up": probability,
        "inputs_used": used,
        "excluded_inputs": excluded,
        "training_end_session": model.training_end_session,
        "n_train": model.n_train,
        "walk_forward_mae": model.walk_forward_mae,
        "direction_hit_rate": model.direction_hit_rate,
        "model_version": model.model_version,
        "authority": "OBSERVE_ONLY",
    }


__all__ = ["OpenGapModel", "forecast_next_open"]
