"""RVOL multi-band classifier for the rvol_confirm activation condition.

Replaces a single hard RVOL cutoff with three regime-aware bands (Q3 decision):

    CONFIRMED  norm_rvol >= high_threshold (p65 of recent normalized RVOL)
               -> rvol_confirm condition is satisfied outright.
    SOFT_ZONE  low_threshold <= norm_rvol < high_threshold (p45..p65)
               -> a real signal may live here; do not discard.  rvol_confirm is granted
                  only if ONE extra activation_required condition also holds.
    WEAK       norm_rvol < low_threshold (below p45)
               -> rvol_confirm cannot be satisfied via volume alone.

Why a band instead of a point (Q3 opportunity-cost concern): freezing the bar at a single
percentile throws away good setups that sit just under it in a quiet regime.  The SOFT_ZONE
keeps them alive but demands corroboration, instead of a binary pass/fail at p65.

candidate_type normalization (Q1): RVOL is structurally uneven across setup types -- an
EVENT_DRIVEN / GAP_FOLLOW name arrives with naturally high RVOL, while a SWING_PULLBACK
accumulates quietly.  Pooling raw RVOL into one cross-symbol percentile would systematically
favor event/gap types and reject swing types.  We divide observed RVOL by a per-type baseline
coefficient so all types are compared on a level field.  Coefficients default to 1.0 (identity):
they MUST be calibrated from real recorded RVOL distributions (deferred -- see PHASES.md), and
are never fabricated here.  True per-symbol history is a separate Phase 4 item.

Both record() and classify() operate on the *normalized* value so the percentile pool and the
comparison are consistent.
"""
from __future__ import annotations

from dataclasses import dataclass, field
from enum import StrEnum
from pathlib import Path

from trade.learn.measurement.dynamic_threshold import DynamicThresholdTracker, ThresholdDirection
from trade.shared.contracts.candidate_schema import CANDIDATE_TYPES
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

_METRIC = "rvol_normalized"


class RvolBand(StrEnum):
    CONFIRMED = "rvol_confirmed"
    SOFT_ZONE = "rvol_soft_zone"
    WEAK = "rvol_weak"


@dataclass(frozen=True)
class RvolBandParams:
    """Per-metric parameters for the RVOL bands.  Not unified with other metrics (Q2)."""

    high_percentile: float = 65.0
    low_percentile: float = 45.0
    window: int = 200
    min_samples: int = 20
    # Cold-start fallbacks: V2-validated RVOL floor was 1.5 (cheap_scout _RVOL_MIN).
    high_fallback: float = 1.5
    low_fallback: float = 1.2
    # Absolute floors so a dead-calm regime can only make the bar harder, never trivial.
    high_floor: float = 1.2
    low_floor: float = 1.0
    # candidate_type -> divisor.  Absent type => 1.0 (identity).  Calibration deferred.
    type_coefficients: dict[str, float] = field(default_factory=dict)


@dataclass(frozen=True)
class RvolBandResult:
    band: RvolBand
    raw_rvol: float
    normalized_rvol: float
    high_threshold: float
    low_threshold: float
    candidate_type: str
    coefficient: float

    @property
    def requires_extra_condition(self) -> bool:
        """SOFT_ZONE needs one additional activation_required condition to grant rvol_confirm."""
        return self.band is RvolBand.SOFT_ZONE


class RvolBandClassifier:
    """Classifies a candidate's RVOL into CONFIRMED / SOFT_ZONE / WEAK against dynamic thresholds."""

    def __init__(self, log_path: Path, params: RvolBandParams | None = None) -> None:
        self._params = params or RvolBandParams()
        self._tracker = DynamicThresholdTracker(
            _METRIC, log_path, direction=ThresholdDirection.ABOVE
        )

    def _coefficient(self, candidate_type: str) -> float:
        coeff = self._params.type_coefficients.get(candidate_type, 1.0)
        if coeff <= 0.0:
            log.error(
                "rvol_band_invalid_coefficient",
                extra={"candidate_type": candidate_type, "coefficient": coeff, "action": "using_1.0"},
            )
            return 1.0
        return coeff

    def _normalize(self, raw_rvol: float, candidate_type: str) -> tuple[float, float]:
        coeff = self._coefficient(candidate_type)
        return raw_rvol / coeff, coeff

    def record(self, raw_rvol: float, candidate_type: str, symbol: str, trading_date: str) -> None:
        """Append the normalized RVOL for this observation to the rolling window."""
        if candidate_type not in CANDIDATE_TYPES:
            log.error(
                "rvol_band_unknown_candidate_type",
                extra={"candidate_type": candidate_type, "symbol": symbol, "action": "recorded_as_identity"},
            )
        norm, _ = self._normalize(raw_rvol, candidate_type)
        self._tracker.record(
            norm,
            partition_date=trading_date,  # D4 날짜파티션(닫힌 날짜 immutable·threshold span read 불변)
            symbol=symbol,
            trading_date=trading_date,
            candidate_type=candidate_type,
            raw_rvol=float(raw_rvol),
        )

    def classify(self, raw_rvol: float, candidate_type: str) -> RvolBandResult:
        """Classify an observed RVOL into a band using the current dynamic thresholds."""
        p = self._params
        norm, coeff = self._normalize(raw_rvol, candidate_type)

        high = self._tracker.get_threshold(
            percentile=p.high_percentile,
            window=p.window,
            min_samples=p.min_samples,
            fallback=p.high_fallback,
            floor=p.high_floor,
        )
        low = self._tracker.get_threshold(
            percentile=p.low_percentile,
            window=p.window,
            min_samples=p.min_samples,
            fallback=p.low_fallback,
            floor=p.low_floor,
        )
        # Guard the degenerate case where a clamp inverts the ordering.
        if low > high:
            low = high

        if norm >= high:
            band = RvolBand.CONFIRMED
        elif norm >= low:
            band = RvolBand.SOFT_ZONE
        else:
            band = RvolBand.WEAK

        log.info(
            "rvol_band_classified",
            extra={
                "candidate_type": candidate_type,
                "raw_rvol": raw_rvol,
                "normalized_rvol": norm,
                "high_threshold": high,
                "low_threshold": low,
                "band": band.value,
            },
        )
        return RvolBandResult(
            band=band,
            raw_rvol=float(raw_rvol),
            normalized_rvol=norm,
            high_threshold=high,
            low_threshold=low,
            candidate_type=candidate_type,
            coefficient=coeff,
        )

    def sample_count(self) -> int:
        return self._tracker.sample_count()
