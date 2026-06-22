"""Cheap scout runner — RVOL + level proximity scan.

Filters symbols to only those worth specialist analysis.
Phase 1 defaults (Quant Researcher review pending):
  min_rvol=1.5, min_scout_score=40.0
"""
from __future__ import annotations

from engine.shared.contracts.scanner_models import BarData, ScoutResult

DEFAULT_SCOUT_RVOL_MIN = 1.5    # P3-3: env SCOUT_RVOL_MIN의 기본값(단일 소스)
DEFAULT_SCOUT_SCORE_MIN = 40.0  # P3-3: env SCOUT_SCORE_MIN의 기본값(단일 소스)
_RVOL_WEIGHT = 0.50
_LEVEL_WEIGHT = 0.50
_RVOL_NORMALIZE_CAP = 10.0  # 10x RVOL maps to 100 score


def run_scout(
    bars: dict[str, BarData],
    min_rvol: float = DEFAULT_SCOUT_RVOL_MIN,
    min_scout_score: float = DEFAULT_SCOUT_SCORE_MIN,
) -> list[ScoutResult]:
    """Return sorted ScoutResults for bars that exceed thresholds."""
    results = []
    for bar in bars.values():
        if bar.rvol < min_rvol:
            continue
        rvol_score = min(bar.rvol / _RVOL_NORMALIZE_CAP, 1.0) * 100.0
        level_score = _level_proximity_score(bar)
        scout_score = _RVOL_WEIGHT * rvol_score + _LEVEL_WEIGHT * level_score
        if scout_score >= min_scout_score:
            results.append(ScoutResult(
                symbol=bar.symbol,
                bar=bar,
                scout_score=round(scout_score, 2),
                rvol_score=round(rvol_score, 2),
                level_proximity_score=round(level_score, 2),
            ))
    results.sort(key=lambda r: r.scout_score, reverse=True)
    return results


def _level_proximity_score(bar: BarData) -> float:
    """Score 0-100: within 0.5 ATR of a level = 100, at 2 ATR = 0."""
    if bar.atr_14 <= 0:
        return 0.0

    candidates = [bar.prior_high, bar.prior_low, bar.vwap, bar.premarket_high, bar.premarket_low]
    scores = []
    for level in candidates:
        if level is None or level <= 0:
            continue
        dist_atr = abs(bar.close - level) / bar.atr_14
        proximity = max(0.0, (2.0 - dist_atr) / 2.0) * 100.0
        scores.append(proximity)

    return max(scores) if scores else 0.0
