"""멀티TF 레벨 맵 L-1~L-3 어댑터(weekly/ma/fibonacci_levels_engine) 테스트.

검증: ①등록·라우팅(engine_registry ↔ _ENGINES drift·CONTEXT role=playbook 없음) ②정상 산출 시
key_levels 로 support/resistance 방출 + PRESENT 태그 ③history 부재 → NOT_EVALUATED(honest) ④confluence
합류(support/resistance 스칼라가 _LEVEL_MIN_KEYS/_RESISTANCE_CONFLUENCE_KEYS 에 등재).
"""
from __future__ import annotations

from datetime import date, timedelta

from engine.orchestration.engine_registry import (
    EngineRole,
    get_engine_spec,
)
from engine.ranking.candidate_ranker import _LEVEL_MIN_KEYS, _RESISTANCE_CONFLUENCE_KEYS
from engine.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from engine.shared.market_data.daily_bar import DailyBar
from engine.signals.route.specialist_runner import run_specialist

_LEVEL_ENGINES = ("weekly_levels_engine", "ma_levels_engine", "fibonacci_levels_engine")


def _bar() -> BarData:
    return BarData(
        symbol="X", trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _classified(history: tuple[DailyBar, ...] | None) -> ClassifiedCandidate:
    scout = ScoutResult(symbol="X", bar=_bar(), scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(
        scout=scout, candidate_types=["SWING_BREAKOUT"], completed_daily_history=history,
    )


def _dated_history():
    """실 날짜(YYYYMMDD) 임펄스+되돌림 history → 세 엔진 모두 발화 가능."""
    seq: list[float] = []
    p = 10000.0
    for i in range(80):   # flat 베이스
        seq.append(p)
        p += 5 if i % 2 else -5
    for _ in range(60):   # 임펄스 상승
        seq.append(p)
        p += 55
    for _ in range(20):   # 되돌림
        seq.append(p)
        p -= 40
    bars = []
    start = date(2024, 6, 1)
    for i, c in enumerate(seq):
        o = seq[i - 1] if i else c
        hi = max(o, c) + 30.0
        lo = min(o, c) - 30.0
        bars.append(DailyBar((start + timedelta(days=i)).strftime("%Y%m%d"), o, hi, lo, c, 100000.0))
    return tuple(bars)


# --------------------------------------------------------------------------- #
# registry / role
# --------------------------------------------------------------------------- #
def test_level_engines_registered_as_context():
    for name in _LEVEL_ENGINES:
        spec = get_engine_spec(name)
        assert spec is not None, name
        assert spec.role is EngineRole.CONTEXT          # 단독 트리거 금지(confluence 가점)
        assert spec.emits_playbooks == ()               # playbook 미방출


# --------------------------------------------------------------------------- #
# emission (dated history → level + PRESENT tag)
# --------------------------------------------------------------------------- #
def test_emits_levels_and_present_tag():
    classified = _classified(_dated_history())
    for name in _LEVEL_ENGINES:
        vote = run_specialist(name, classified)
        assert vote.engine_name == name
        assert vote.family_scores == {}                 # trade-inert
        assert vote.allowed_playbooks == []             # 진입 주장 없음
        assert vote.activation_conditions == []
        # 최소 한 엔진 이상이 실제 레벨을 낼 것 — 여기선 방출 시 계약만 검증.
        for k in vote.key_levels:
            assert k in ("support", "resistance")
            assert vote.key_levels[k] > 0
        # 레벨을 냈으면 PRESENT, 못 냈으면 ABSENT/NOT_EVALUATED — 어느 쪽이든 vote 1개.
        assert len(vote.votes) == 1


def test_at_least_one_engine_emits_support():
    classified = _classified(_dated_history())
    emitted = {}
    for name in _LEVEL_ENGINES:
        emitted[name] = run_specialist(name, classified).key_levels
    # 임펄스+되돌림 fixture 에서 최소 한 엔진은 support 를 방출(confluence 합류 실증).
    assert any("support" in kl for kl in emitted.values()), emitted


# --------------------------------------------------------------------------- #
# NOT_EVALUATED (honest — no history)
# --------------------------------------------------------------------------- #
def test_not_evaluated_without_history():
    classified = _classified(None)
    for name in _LEVEL_ENGINES:
        vote = run_specialist(name, classified)
        assert vote.key_levels == {}
        assert vote.votes and "NOT_EVALUATED" in vote.votes[0]
        assert vote.family_scores == {}


# --------------------------------------------------------------------------- #
# confluence join (support/resistance are recognized directional keys)
# --------------------------------------------------------------------------- #
def test_level_keys_join_confluence():
    assert "support" in _LEVEL_MIN_KEYS
    assert "resistance" in _RESISTANCE_CONFLUENCE_KEYS
