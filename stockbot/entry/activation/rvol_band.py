"""RVOL multi-band classifier for the rvol_confirm activation condition.

Replaces a single hard RVOL cutoff with three regime-aware bands (Q3 decision):

    CONFIRMED  norm_rvol >= high_threshold (p65 of recent normalized RVOL)
               -> rvol_confirm condition is satisfied outright.
    SOFT_ZONE  low_threshold <= norm_rvol < high_threshold (p45..p65)
               -> a real signal may live here; do not discard.  rvol_confirm is granted
                  only if ONE extra activation_required condition also holds.
    WEAK       0 < norm_rvol < low_threshold (below p45)
               -> rvol_confirm cannot be satisfied via volume alone.
    UNKNOWN    raw RVOL is missing / non-finite / <= 0
               -> NOT measurable.  "unknown" is not "weak" and must never be scored as
                  if it were a low reading.

DK-18 S3 -- why raw_rvol <= 0 is UNKNOWN and not WEAK
----------------------------------------------------
RVOL is a ratio whose numerator is today's traded volume.  Before the session opens that
numerator is 0 for every symbol, so the ratio is not "low volume", it is *not yet defined*.
Measured on the 2026-09-03 runner log: raw_rvol == 0 in 100% of classify calls at 07:xx KST
and 90% at 08:xx KST, then ~0% from 09:xx onward -- the zeros are the pre-open window, not a
market condition.  Two harms followed and both are closed here:

1. The recorded percentile pool for 2026-09-03 was 125/157 (79.6%) zeros, so p45 and p65
   both evaluated to 0.0 and every threshold clamped to its absolute floor (high 1.2 in
   8,065 of 8,084 classify calls).  The adaptive p65/p45 design was dead.  record() now
   refuses non-measurable readings so the pool holds only real in-session observations.
2. A pre-open 0.0 classified as WEAK, which made rvol_confirm FAIL and kept the candidate
   in ACTIVATION_PENDING on a fact nobody had measured.  UNKNOWN is now surfaced separately
   and the engine resolves it as "unavailable", not "failed".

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

import math
from dataclasses import dataclass, field
from enum import StrEnum
from pathlib import Path

from stockbot.learning.measurement.dynamic_threshold import (
    DynamicThresholdTracker,
    ThresholdDirection,
)
from stockbot.shared.contracts.candidate_schema import CANDIDATE_TYPES
from stockbot.shared.utils.logging import get_logger

log = get_logger(__name__)

_METRIC = "rvol_normalized"

#: DK-18 S3 — 분류기가 **어떤 규칙에도 걸리지 않은** 후보의 명시 라벨.
#:
#: ``CandidateTypeClassifier`` 는 rvol/gap/vwap/level 규칙 중 하나도 안 맞으면 빈 리스트를 낸다(정직한
#: 결과다 — 없는 타입을 지어내면 안 된다). 그러면 소비부가 ``candidate_types[0] if ... else ""`` 로
#: **빈 문자열**을 흘려보내는데, 빈 문자열은 dict 조회에서 조용히 미스가 나고 로그에서도 결측처럼
#: 보인다. 2026-09-03 후보 파일 실측 = 173건 중 2건(013700·039860).
#:
#: ``CANDIDATE_TYPES`` 에 새 멤버를 넣지 **않는** 이유: 그 frozenset 은 후보 파일 스키마의 검증
#: 어휘(``candidate_schema`` 가 파싱 시 멤버십을 강제)이고, 미분류는 파일에 적히는 타입이 아니라
#: **소비 시점의 부재 표현**이다. 그래서 라벨은 활성화 계층에만 존재하고 계수는 identity(1.0)다.
UNCLASSIFIED_TYPE = "UNCLASSIFIED"


def normalize_candidate_type(candidate_type: str | None) -> str:
    """빈/공백 candidate_type 을 :data:`UNCLASSIFIED_TYPE` 으로 명시화(활성화 계층 단일 진입점)."""
    ct = "" if candidate_type is None else str(candidate_type).strip()
    return ct or UNCLASSIFIED_TYPE


class RvolBand(StrEnum):
    CONFIRMED = "rvol_confirmed"
    SOFT_ZONE = "rvol_soft_zone"
    WEAK = "rvol_weak"
    UNKNOWN = "rvol_unknown"  # DK-18 S3: 측정 불가(생산자 부재 · 개장 전 거래량 0) — WEAK 아님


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
    #: RAW reading. None = 측정 불가(생산자 부재 또는 거래량 0) — 가짜 비율로 채우지 않는다.
    raw_rvol: float | None
    normalized_rvol: float | None
    high_threshold: float
    low_threshold: float
    candidate_type: str
    coefficient: float

    @property
    def requires_extra_condition(self) -> bool:
        """SOFT_ZONE needs one additional activation_required condition to grant rvol_confirm."""
        return self.band is RvolBand.SOFT_ZONE

    @property
    def measurable(self) -> bool:
        """False = 이 관측으로는 RVOL 을 판정할 수 없다(UNKNOWN)."""
        return self.band is not RvolBand.UNKNOWN


class RvolBandClassifier:
    """Classifies a candidate's RVOL into CONFIRMED / SOFT_ZONE / WEAK against dynamic thresholds."""

    def __init__(self, log_path: Path, params: RvolBandParams | None = None) -> None:
        self._params = params or RvolBandParams()
        self._tracker = DynamicThresholdTracker(
            _METRIC, log_path, direction=ThresholdDirection.ABOVE
        )

    @staticmethod
    def _measurable(raw_rvol: float | None) -> float | None:
        """측정 가능한 RVOL 이면 그 값, 아니면 None.

        None/비유한 = 생산자 부재. ``<= 0`` = 거래량 0(개장 전 등) — 둘 다 '약하다'가 아니라
        '아직 측정되지 않았다'이므로 같은 등급으로 다룬다(모듈 docstring DK-18 S3).
        """
        if raw_rvol is None or isinstance(raw_rvol, bool):
            return None
        try:
            v = float(raw_rvol)
        except (TypeError, ValueError):
            return None
        return v if (math.isfinite(v) and v > 0.0) else None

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

    def record(
        self, raw_rvol: float | None, candidate_type: str, symbol: str, trading_date: str
    ) -> bool:
        """Append the normalized RVOL to the rolling window.  Returns whether it was recorded.

        DK-18 S3: 측정 불가 관측(None·비유한·<=0)은 **적재하지 않는다**. 개장 전 0 을 적재하면 그것이
        그날 그 종목의 유일한 표본이 되고((거래일,심볼) dedup), 분포가 0 으로 눌려 p45/p65 가 전부
        floor 로 붙는다(2026-09-03: 157표본 중 125개가 0 → p45=p65=0.0). 표본은 실측만 담는다.
        """
        candidate_type = normalize_candidate_type(candidate_type)
        if candidate_type not in CANDIDATE_TYPES:
            # DK-18 S3: 미등재 타입은 identity 계수로 정직 처리되는 **정상 폴백**이지 오류가 아니다
            # (분류기가 어떤 규칙에도 안 걸리면 UNCLASSIFIED 가 온다). ERROR 로 두면 정상 상황이
            # 알람으로 올라온다 → WARN.
            log.warning(
                "rvol_band_unknown_candidate_type",
                extra={"candidate_type": candidate_type, "symbol": symbol, "action": "recorded_as_identity"},
            )
        measured = self._measurable(raw_rvol)
        if measured is None:
            log.debug(
                "rvol_band_record_skipped_unmeasurable",
                extra={"symbol": symbol, "raw_rvol": raw_rvol, "trading_date": trading_date},
            )
            return False
        norm, _ = self._normalize(measured, candidate_type)
        self._tracker.record(
            norm,
            partition_date=trading_date,  # D4 날짜파티션(닫힌 날짜 immutable·threshold span read 불변)
            symbol=symbol,
            trading_date=trading_date,
            candidate_type=candidate_type,
            raw_rvol=measured,
        )
        return True

    def classify(self, raw_rvol: float | None, candidate_type: str) -> RvolBandResult:
        """Classify an observed RVOL into a band using the current dynamic thresholds."""
        p = self._params
        candidate_type = normalize_candidate_type(candidate_type)
        measured = self._measurable(raw_rvol)
        coeff = self._coefficient(candidate_type)
        norm = None if measured is None else measured / coeff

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

        if norm is None:
            band = RvolBand.UNKNOWN
        elif norm >= high:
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
            raw_rvol=measured,
            normalized_rvol=norm,
            high_threshold=high,
            low_threshold=low,
            candidate_type=candidate_type,
            coefficient=coeff,
        )

    def sample_count(self) -> int:
        return self._tracker.sample_count()
