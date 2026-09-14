"""swing_measurement_vote 단위테스트 — S3b-1 (swing 신호 raw measurement·flow/04)."""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.specialists.swing_measurement import swing_measurement_vote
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


def test_swing_measurement_emits_pullback_ratio_unconditional():
    """S3b-3: ≥253봉이면 pullback_ratio(close/52w-high) raw를 zone/is_pullback_buy **무관**하게 emit
    (uptrend → ratio가 zone[0.90,0.95] 밖이어도 raw는 항상 — selection-bias fix)."""
    cls = _classified([100.0 + i * 0.3 for i in range(260)])  # monotonic up → ratio≈0.995(zone 밖)
    v = swing_measurement_vote(cls)
    assert v is not None
    assert "pullback_ratio" in v.raw_factors
    assert v.raw_factors["pullback_ratio"] > 0.0
    assert v.votes == [] and v.family_scores == {}  # 측정 전용·byte-identity


def test_swing_measurement_short_history_no_pullback():
    """S3b-3: 일봉 < 253(52w 미만)이면 pullback_ratio 미emit(detect None)·connors는 충분 시 emit."""
    cls = _classified([100.0 - i * 0.3 for i in range(120)])  # 120봉 < 253 → pullback None
    v = swing_measurement_vote(cls)
    assert v is not None                       # connors는 120봉으로 산출 → vote 존재
    assert "pullback_ratio" not in v.raw_factors
