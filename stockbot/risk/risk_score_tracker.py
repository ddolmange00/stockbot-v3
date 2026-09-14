"""RiskScoreTracker -- rolling risk_score 기록(측정·대시보드 입력).

P2(flow/13 S00): (구) get_dynamic_threshold 기반 ENTER_NOW/ENTER_SMALL 이진 반감 소비는 폐기 —
사이즈 차등은 graded conviction(engine/entry/conviction.py)이 담당. 이 tracker 는 risk_score
로그 기록만 남긴다(soft-penalty 분포 관찰·retention 파티션·조정 근거 데이터). 동적 percentile
임계가 다시 필요하면 generic DynamicThresholdTracker(direction=BELOW)를 그대로 재사용.
"""
from __future__ import annotations

from pathlib import Path

from stockbot.learning.measurement.dynamic_threshold import (
    DynamicThresholdTracker,
    ThresholdDirection,
)

_METRIC = "risk_score"
_DEFAULT_PERCENTILE = 50.0   # median of recent window
_DEFAULT_WINDOW = 200        # last 200 allowed evaluations (~1-2 trading weeks)
_DEFAULT_MIN_SAMPLES = 20    # cold-start guard
_DEFAULT_FALLBACK = 30.0     # fixed threshold when window is too small


class RiskScoreTracker:
    """Append-only log of allowed-entry risk_scores with percentile query."""

    def __init__(self, log_path: Path) -> None:
        self._tracker = DynamicThresholdTracker(
            _METRIC, log_path, direction=ThresholdDirection.BELOW
        )

    def record(self, symbol: str, risk_score: float, trading_date: str) -> None:
        """Append one risk_score to the log. Call only for allowed (not blocked) results."""
        self._tracker.record(
            risk_score, partition_date=trading_date, symbol=symbol, trading_date=trading_date
        )

    def sample_count(self) -> int:
        """Return total number of records in the log (0 if missing or unreadable)."""
        return self._tracker.sample_count()
