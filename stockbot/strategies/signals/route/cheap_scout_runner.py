"""Cheap scout runner — RVOL + level proximity scan.

Filters symbols to only those worth specialist analysis.
Phase 1 defaults (Quant Researcher review pending):
  min_rvol=1.5, min_scout_score=40.0
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import BarData, ScoutResult

DEFAULT_SCOUT_RVOL_MIN = 1.5    # P3-3: env SCOUT_RVOL_MIN의 기본값(단일 소스)
DEFAULT_SCOUT_SCORE_MIN = 40.0  # P3-3: env SCOUT_SCORE_MIN의 기본값(단일 소스)
# A-scout(prior-first 2026-07-14): 구조 근접(피벗 근처) 후보를 위한 **완화된 RVOL floor**. 볼륨은
# 돌파에서 터진다(O'Neil/Minervini 베이스빌딩 prior — pre-breakout 베이스는 진입 前 정상 볼륨) → 하드
# RVOL floor(1.5)가 이런 고품질 셋업을 관측 前 drop 하던 RVOL-first 편향을 완화. 구조 근접이 강하면
# (level_score >= RESCUE_LEVEL_MIN) 낮은 RVOL(>= RESCUE_RVOL_MIN)로도 스코어링 통과 — recall만↑
# (scout_score 게이트가 여전히 품질 강제·하류 activation rvol_confirm 이 진입 시 볼륨 확인 = 나쁜 진입 0).
DEFAULT_SCOUT_RESCUE_LEVEL_MIN = 70.0  # 피벗 근접 강도 임계(0-100·~0.6ATR 이내)
DEFAULT_SCOUT_RESCUE_RVOL_MIN = 1.0    # 구조 후보의 완화된 하한(유동성 최소선은 유지)
_RVOL_WEIGHT = 0.50
_LEVEL_WEIGHT = 0.50
_RVOL_NORMALIZE_CAP = 10.0  # 10x RVOL maps to 100 score


def run_scout(
    bars: dict[str, BarData],
    min_rvol: float = DEFAULT_SCOUT_RVOL_MIN,
    min_scout_score: float = DEFAULT_SCOUT_SCORE_MIN,
    rescue_level_min: float = DEFAULT_SCOUT_RESCUE_LEVEL_MIN,
    rescue_rvol_min: float = DEFAULT_SCOUT_RESCUE_RVOL_MIN,
) -> list[ScoutResult]:
    """Return sorted ScoutResults for bars that exceed thresholds.

    A-scout(prior-first): 비구조 후보는 ``min_rvol``(1.5) floor, 구조 근접 후보(level_score >=
    ``rescue_level_min``)는 완화된 ``rescue_rvol_min``(1.0) floor. 둘 다 ``min_scout_score`` 게이트를
    통과해야 한다(품질 강제 SSOT). rescue_rvol_min >= min_rvol 이면 rescue 는 비활성(무완화)."""
    results = []
    for bar in bars.values():
        level_score = _level_proximity_score(bar)
        structural_rescue = level_score >= rescue_level_min and bar.rvol >= rescue_rvol_min
        if bar.rvol < min_rvol and not structural_rescue:
            continue
        rvol_score = min(bar.rvol / _RVOL_NORMALIZE_CAP, 1.0) * 100.0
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
