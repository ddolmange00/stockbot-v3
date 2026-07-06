"""Classify a ScoutResult into one or more CANDIDATE_TYPES.

These rules are heuristic STARTING POINTS (Quant Researcher review pending). The thresholds were
hardcoded magic numbers; they are now a config dataclass (ClassifierParams) so they can be tuned
via env WITHOUT code changes and measured against forward outcomes later. The candidate_type this
assigns drives the trader's activation policy (activation_policy.py), so the thresholds matter —
but tuning them is a measurement decision (원칙 G): config-ize + keep defaults, do NOT auto-tune.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from engine.shared.contracts.candidate_schema import CANDIDATE_TYPE_ORDER
from engine.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from engine.shared.utils.env_loader import Settings

_TYPE_RANK = {t: i for i, t in enumerate(CANDIDATE_TYPE_ORDER)}


@dataclass(frozen=True)
class ClassifierParams:
    """Candidate-type classification thresholds. Defaults preserve the legacy hardcoded behavior."""

    rvol_momentum_min: float = 2.0     # RVOL >= 2x → momentum candidate
    rvol_orb_min: float = 1.5          # RVOL >= 1.5x → ORB candidate
    gap_pct_threshold: float = 0.01    # 1% gap from prior range midpoint
    rvol_event_min: float = 5.0        # RVOL >= 5x → likely event/news
    level_proximity_min: float = 50.0  # scout level_proximity_score for SWING_PULLBACK
    vwap_tolerance_pct: float = 0.005  # close within this of VWAP → INTRADAY_VWAP
    near_level_atr_mult: float = 0.5   # |close - prior_high| <= atr*this → SWING_BREAKOUT

    def __post_init__(self) -> None:
        for name in (
            "rvol_momentum_min", "rvol_orb_min", "gap_pct_threshold", "rvol_event_min",
            "level_proximity_min", "vwap_tolerance_pct", "near_level_atr_mult",
        ):
            val = getattr(self, name)
            if not (isinstance(val, (int, float)) and math.isfinite(val) and val > 0):
                raise ValueError(f"ClassifierParams.{name} must be a finite number > 0, got {val!r}")

    @classmethod
    def from_settings(cls, settings: Settings) -> ClassifierParams:
        """Build from env (SCAN_CLASSIFY_* keys). Unset → defaults (behavior unchanged)."""
        def _f(key: str, default: float) -> float:
            raw = settings.get(key)
            if not raw:
                return default
            try:
                return float(raw)
            except ValueError:
                return default
        return cls(
            rvol_momentum_min=_f("SCAN_CLASSIFY_RVOL_MOMENTUM_MIN", 2.0),
            rvol_orb_min=_f("SCAN_CLASSIFY_RVOL_ORB_MIN", 1.5),
            gap_pct_threshold=_f("SCAN_CLASSIFY_GAP_PCT_THRESHOLD", 0.01),
            rvol_event_min=_f("SCAN_CLASSIFY_RVOL_EVENT_MIN", 5.0),
            level_proximity_min=_f("SCAN_CLASSIFY_LEVEL_PROXIMITY_MIN", 50.0),
            vwap_tolerance_pct=_f("SCAN_CLASSIFY_VWAP_TOLERANCE_PCT", 0.005),
            near_level_atr_mult=_f("SCAN_CLASSIFY_NEAR_LEVEL_ATR_MULT", 0.5),
        )


def classify(scout: ScoutResult, params: ClassifierParams | None = None) -> ClassifiedCandidate:
    """Assign candidate types based on bar data and scout signals."""
    p = params or ClassifierParams()
    bar = scout.bar
    types: list[str] = []

    gap_pct = _estimate_gap_pct(bar)
    is_near_level = scout.level_proximity_score >= p.level_proximity_min

    # EVENT_DRIVEN on very high RVOL. Classification is additive: a bar can also pick up
    # momentum/orb/etc. labels below (no override / early-return) — a candidate is multi-type.
    if bar.rvol >= p.rvol_event_min:
        types.append("EVENT_DRIVEN")

    if abs(gap_pct) >= p.gap_pct_threshold:
        types.append("GAP_FOLLOW")

    if bar.rvol >= p.rvol_momentum_min and abs(gap_pct) < p.gap_pct_threshold:
        types.append("INTRADAY_MOMENTUM")

    if bar.rvol >= p.rvol_orb_min:
        types.append("INTRADAY_ORB")

    if bar.vwap is not None and bar.vwap > 0 and _near_vwap(bar.close, bar.vwap, p.vwap_tolerance_pct):
        types.append("INTRADAY_VWAP")

    if (bar.prior_high is not None and bar.atr_14 > 0
            and _near_level_check(bar.close, bar.prior_high, bar.atr_14, p.near_level_atr_mult)):
        types.append("SWING_BREAKOUT")

    if is_near_level and bar.prior_low is not None:
        types.append("SWING_PULLBACK")

    if not types:
        types.append("INTRADAY_MOMENTUM")

    # Dedup, then order by the DECLARED priority (candidate_types[0] = primary type for downstream
    # activation/scheduling/label). Was incidental CODE order; CANDIDATE_TYPE_ORDER makes [0] a
    # declared, vote-order-independent choice (F 등록부 항목 'F13-c'). Unknown types (shouldn't occur —
    # all appended labels are CANDIDATE_TYPES) sort to the end deterministically.
    deduped = list(dict.fromkeys(types))
    deduped.sort(key=lambda t: (_TYPE_RANK.get(t, len(_TYPE_RANK)), t))
    return ClassifiedCandidate(scout=scout, candidate_types=deduped)


def _estimate_gap_pct(bar: BarData) -> float:
    if bar.prior_high is None or bar.prior_low is None:
        return 0.0
    prior_mid = (bar.prior_high + bar.prior_low) / 2.0
    if prior_mid <= 0:
        return 0.0
    return (bar.open - prior_mid) / prior_mid


def _near_vwap(close: float, vwap: float, tolerance_pct: float) -> bool:
    return abs(close - vwap) / vwap < tolerance_pct


def _near_level_check(price: float, level: float, atr: float, atr_mult: float) -> bool:
    return abs(price - level) <= atr * atr_mult
