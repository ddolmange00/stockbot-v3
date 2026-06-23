"""swing_measurement_vote 단위테스트 — S3b-1 (swing 신호 raw measurement·flow/04)."""
from __future__ import annotations

from engine.shared.contracts.scanner_models import ClassifiedCandidate, ScoutResult
from engine.signals.specialists.swing_measurement import swing_measurement_vote
from tests.unit.test_connors_rsi import _series
from tests.unit.test_ranking_honesty import _bar


def _classified(closes: list[float]) -> ClassifiedCandidate:
    scout = ScoutResult(symbol="X", bar=_bar("X"), scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    return ClassifiedCandidate(scout=scout, candidate_types=["SWING_PULLBACK"],
                               completed_daily_history=tuple(_series(closes)))


def test_swing_measurement_emits_connors_rsi():
    """S3b-1: 충분 일봉 → connors_rsi raw·votes=[](측정 전용·랭킹 무기여·unconditional)."""
    cls = _classified([100.0 - i * 0.3 for i in range(120)])  # downtrend → oversold(충분 lookback)
    v = swing_measurement_vote(cls)
    assert v is not None
    assert "connors_rsi" in v.raw_factors
    assert 0.0 <= v.raw_factors["connors_rsi"] <= 100.0
    assert v.votes == [] and v.family_scores == {}  # byte-identity·_merge/aggregate 무기여
    assert v.engine_name == "swing_measurement"


def test_swing_measurement_no_history_none():
    """S3b-1: completed_daily_history 없으면 None(data-honest)."""
    scout = ScoutResult(symbol="X", bar=_bar("X"), scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    cls = ClassifiedCandidate(scout=scout, candidate_types=[], completed_daily_history=None)
    assert swing_measurement_vote(cls) is None
