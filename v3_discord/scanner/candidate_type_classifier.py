"""Classify a ScoutResult into one or more CANDIDATE_TYPES.

Phase 1 classification rules are heuristic. Quant Researcher review pending.
"""
from __future__ import annotations

from v3_discord.scanner.models import BarData, ClassifiedCandidate, ScoutResult

_RVOL_MOMENTUM_MIN = 2.0  # RVOL >= 2x → momentum candidate
_RVOL_ORB_MIN = 1.5        # RVOL >= 1.5x → ORB candidate
_GAP_PCT_THRESHOLD = 0.01  # 1% gap from prior range midpoint
_RVOL_EVENT_MIN = 5.0      # RVOL >= 5x → likely event/news
_LEVEL_PROXIMITY_MIN = 50.0


def classify(scout: ScoutResult) -> ClassifiedCandidate:
    """Assign candidate types based on bar data and scout signals."""
    bar = scout.bar
    types: list[str] = []

    gap_pct = _estimate_gap_pct(bar)
    is_near_level = scout.level_proximity_score >= _LEVEL_PROXIMITY_MIN

    # EVENT_DRIVEN first — very high RVOL overrides other classifications
    if bar.rvol >= _RVOL_EVENT_MIN:
        types.append("EVENT_DRIVEN")

    if abs(gap_pct) >= _GAP_PCT_THRESHOLD:
        types.append("GAP_FOLLOW")

    if bar.rvol >= _RVOL_MOMENTUM_MIN and abs(gap_pct) < _GAP_PCT_THRESHOLD:
        types.append("INTRADAY_MOMENTUM")

    if bar.rvol >= _RVOL_ORB_MIN:
        types.append("INTRADAY_ORB")

    if bar.vwap is not None and _near_vwap(bar.close, bar.vwap):
        types.append("INTRADAY_VWAP")

    if bar.prior_high is not None and bar.atr_14 > 0 and _near_level_check(bar.close, bar.prior_high, bar.atr_14):
        types.append("SWING_BREAKOUT")

    if is_near_level and bar.prior_low is not None:
        types.append("SWING_PULLBACK")

    if not types:
        types.append("INTRADAY_MOMENTUM")

    return ClassifiedCandidate(scout=scout, candidate_types=list(dict.fromkeys(types)))


def _estimate_gap_pct(bar: BarData) -> float:
    if bar.prior_high is None or bar.prior_low is None:
        return 0.0
    prior_mid = (bar.prior_high + bar.prior_low) / 2.0
    if prior_mid <= 0:
        return 0.0
    return (bar.open - prior_mid) / prior_mid


def _near_vwap(close: float, vwap: float, tolerance_pct: float = 0.005) -> bool:
    return abs(close - vwap) / vwap < tolerance_pct


def _near_level_check(price: float, level: float, atr: float, atr_mult: float = 0.5) -> bool:
    return abs(price - level) <= atr * atr_mult
