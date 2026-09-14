"""멀티TF 레벨 맵 L-1~L-3 어댑터(weekly/ma/fibonacci_levels_engine) 테스트.

검증: ①등록·라우팅(engine_registry ↔ _ENGINES drift·CONTEXT role=playbook 없음) ②정상 산출 시
**네임스페이스 키**({weekly,ma,fib}_{support,resistance})로만 방출 + PRESENT 태그 ③history 부재 →
NOT_EVALUATED(honest) ④**trade-inert 강제(검수 F1 재발 방지)**: plain "support"/"resistance" 방출 0 +
병합 후 kl.support/resistance 가 3종 엔진 유무와 무관하게 동일 + 네임스페이스 키는 plain 방향/confluence
집합과 절대 혼합 금지 ⑤네임스페이스 키 자체의 병합 방향(support류=min·resistance류=max).
"""
from __future__ import annotations

from datetime import date, timedelta

from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.engine_registry import (
    EngineRole,
    get_engine_spec,
)
from stockbot.strategies.ranking.candidate_ranker import (
    _LEVEL_MAX_KEYS,
    _LEVEL_MIN_KEYS,
    _MTF_LEVEL_MAX_KEYS,
    _MTF_LEVEL_MIN_KEYS,
    _RESISTANCE_CONFLUENCE_KEYS,
    _merge_level,
)
from stockbot.strategies.signals.route.specialist_runner import run_specialist

_LEVEL_ENGINES = ("weekly_levels_engine", "ma_levels_engine", "fibonacci_levels_engine")
_NAMESPACED_KEYS = frozenset({
    "weekly_support", "weekly_resistance",
    "ma_support", "ma_resistance",
    "fib_support", "fib_resistance",
})
_PLAIN_KEYS = ("support", "resistance")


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
# emission (dated history → namespaced level + PRESENT tag)
# --------------------------------------------------------------------------- #
def test_emits_only_namespaced_levels():
    classified = _classified(_dated_history())
    for name in _LEVEL_ENGINES:
        vote = run_specialist(name, classified)
        assert vote.engine_name == name
        assert vote.family_scores == {}                 # trade-inert
        assert vote.allowed_playbooks == []             # 진입 주장 없음
        assert vote.activation_conditions == []
        for k in vote.key_levels:
            assert k in _NAMESPACED_KEYS, f"{name} emitted non-namespaced key {k!r}"
            assert vote.key_levels[k] > 0
        # 레벨을 냈으면 PRESENT, 못 냈으면 ABSENT/NOT_EVALUATED — 어느 쪽이든 vote 1개.
        assert len(vote.votes) == 1


def test_at_least_one_engine_emits_namespaced_support():
    classified = _classified(_dated_history())
    emitted = {}
    for name in _LEVEL_ENGINES:
        emitted[name] = run_specialist(name, classified).key_levels
    # 임펄스+되돌림 fixture 에서 최소 한 엔진은 *_support 를 방출(생산 실증).
    assert any(any(k.endswith("_support") for k in kl) for kl in emitted.values()), emitted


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
# 검수 F1 재발 방지 가드 — trade-inert 강제
# --------------------------------------------------------------------------- #
def test_no_plain_support_resistance_ever_emitted():
    """3종 엔진 출력에 plain "support"/"resistance" 키가 절대 없다(F1 재발 방지 핀).

    plain 키 방출 = ranker min/max 병합이 kl.support/resistance 를 움직여 level_respect
    activation arming·support_break 무효화 veto 임계가 침묵 변경(안전 역방향).
    """
    classified = _classified(_dated_history())
    for name in _LEVEL_ENGINES:
        vote = run_specialist(name, classified)
        for plain in _PLAIN_KEYS:
            assert plain not in vote.key_levels, (
                f"{name} emitted plain {plain!r} — F1 regression (trade-inert 위반)"
            )


def test_merged_plain_levels_unchanged_by_mtf_engines():
    """병합 후 kl.support/resistance 가 3종 엔진의 실 방출 유무와 무관하게 동일(before/after)."""
    classified = _classified(_dated_history())
    mtf_levels: dict[str, float] = {}
    for name in _LEVEL_ENGINES:
        mtf_levels.update(run_specialist(name, classified).key_levels)
    assert mtf_levels  # fixture 에서 실 방출이 있어야 이 테스트가 공허하지 않다

    # 다른 specialist 가 이미 낸 plain 레벨(예: 차트패턴 resistance/support)로 시작
    without_mtf = {}
    _merge_level(without_mtf, "support", 11000.0)
    _merge_level(without_mtf, "resistance", 12000.0)
    with_mtf = dict(without_mtf)
    for k, v in mtf_levels.items():        # 3종 엔진 실 방출을 그 위에 병합
        _merge_level(with_mtf, k, v)

    assert with_mtf["support"] == without_mtf["support"]
    assert with_mtf["resistance"] == without_mtf["resistance"]
    # 네임스페이스 키는 병합 dict 에 별도로 실린다(소실 아님 — L-6 원료)
    for k in mtf_levels:
        assert k in with_mtf


def test_namespaced_keys_isolated_from_plain_sets():
    """네임스페이스 키는 plain 방향 집합·confluence 집합과 절대 혼합 금지(F1 격리 핀).

    _LEVEL_MIN_KEYS 는 병합 방향 겸 support confluence zone 입력, _RESISTANCE_CONFLUENCE_KEYS 는
    resistance zone 입력 — 여기 합류하면 support_zone_*/resistance_zone_* 가 변해 trade-inert 위반.
    """
    for k in _NAMESPACED_KEYS:
        assert k not in _LEVEL_MIN_KEYS
        assert k not in _LEVEL_MAX_KEYS
        assert k not in _RESISTANCE_CONFLUENCE_KEYS
    # 방향 등재는 전용 집합에서만 (trendline L-8 B1 편입)
    assert frozenset(
        {"weekly_support", "ma_support", "fib_support", "trendline_support"}) == _MTF_LEVEL_MIN_KEYS
    assert frozenset(
        {"weekly_resistance", "ma_resistance", "fib_resistance", "trendline_resistance"}
    ) == _MTF_LEVEL_MAX_KEYS


def test_namespaced_merge_direction():
    """네임스페이스 키 자체의 결정론-보수 병합: support류=min·resistance류=max."""
    levels: dict[str, float] = {}
    _merge_level(levels, "weekly_support", 10000.0)
    _merge_level(levels, "weekly_support", 9500.0)      # min
    _merge_level(levels, "weekly_resistance", 12000.0)
    _merge_level(levels, "weekly_resistance", 12500.0)  # max
    assert levels["weekly_support"] == 9500.0
    assert levels["weekly_resistance"] == 12500.0
