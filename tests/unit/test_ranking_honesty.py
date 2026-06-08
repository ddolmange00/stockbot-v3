"""Stage-1 정직 측정 모드 regression 가드 (#5 stub-engine 랭킹 오염 근본수정).

핵심 불변식:
1. 미등록 type-routed 엔진은 점수를 날조하지 않고 NOT_IMPLEMENTED + empty family_scores.
2. regime은 NOT_EVALUATED + empty(중립 50 날조 금지).
3. 랭킹은 scout_score(측정 실신호)로만 — family_scores를 바꿔도 순서 불변.
4. risk 미측정 → 가짜 안전성 100 금지(aggregator).
"""
from __future__ import annotations

from v3_discord.scanner.candidate_ranker import SELECTION_POLICY, rank
from v3_discord.scanner.models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from v3_discord.scanner.specialist_runner import run_specialist


def _bar(symbol: str) -> BarData:
    return BarData(
        symbol=symbol, trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
        close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
        atr_14=2.0, rvol=8.0,
    )


def _classified(symbol: str) -> ClassifiedCandidate:
    scout = ScoutResult(symbol=symbol, bar=_bar(symbol), scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    return ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"])


def _scored(symbol: str, scout_score: float, votes: list[SpecialistVote]) -> ScoredCandidate:
    bar = _bar(symbol)
    scout = ScoutResult(symbol=symbol, bar=bar, scout_score=scout_score,
                        rvol_score=scout_score, level_proximity_score=scout_score)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"])
    return ScoredCandidate(classified=classified, specialist_votes=votes)


# --------------------------------------------------------------------------- #
# 1·2. 엔진 honest 출력 (날조 없음)
# --------------------------------------------------------------------------- #

def test_unregistered_engine_not_implemented_no_fabrication():
    vote = run_specialist("swing_breakout_engine", _classified("X"))
    assert vote.family_scores == {}  # 점수 날조 안 함
    assert vote.votes == ["NOT_IMPLEMENTED:swing_breakout_engine"]
    assert vote.allowed_playbooks == []


def test_all_type_routed_phase2_engines_are_not_implemented():
    for name in ["momentum_engine", "orb_engine", "vwap_engine", "gap_engine",
                 "swing_breakout_engine", "swing_pullback_engine", "swing_trend_engine",
                 "event_engine"]:
        vote = run_specialist(name, _classified("X"))
        assert vote.family_scores == {}, f"{name} must not fabricate scores"
        assert vote.votes == [f"NOT_IMPLEMENTED:{name}"]


def test_regime_engine_attaches_kospi_trend_gate_no_score():
    vote = run_specialist("regime_engine", _classified("X"))
    assert vote.family_scores == {}  # regime은 hard gate, ranking 점수 날조 안 함
    assert vote.votes == ["KOSPI_TREND_GATE_ATTACHED"]
    # 게이트는 trader activation에서 라이브 KOSPI 지수로 평가(kospi_trend_ok).
    assert vote.activation_conditions == ["kospi_trend_ok"]


def test_liquidity_engine_emits_no_fabricated_score():
    vote = run_specialist("liquidity_engine", _classified("X"))
    assert vote.family_scores == {}  # 0-100 변환 magic 제거(universe_filter가 hard gate)
    assert "LIQUIDITY_ASSESSED" in vote.votes


def test_rank_applies_scan7_baseline_activation_for_momentum_with_no_pattern():
    # 패턴 미검출(votes=[]) INTRADAY_MOMENTUM 후보도 ranker가 baseline activation을 붙여
    # rvol_confirm + universal(spread_ok/kospi_trend_ok)을 갖는다(SCAN-7 갭 해소, no-op 아님).
    [r] = rank([_scored("M", 70.0, [])])
    assert "rvol_confirm" in r.activation_conditions
    assert "spread_ok" in r.activation_conditions
    assert "kospi_trend_ok" in r.activation_conditions


# --------------------------------------------------------------------------- #
# 3. 랭킹 = scout_score only (family_scores 무관)
# --------------------------------------------------------------------------- #

def _vote(**family) -> SpecialistVote:
    return SpecialistVote(engine_name="t", family_scores=family, votes=[], key_levels={},
                          activation_conditions=[], risk_flags=[], allowed_playbooks=[])


def test_rank_follows_scout_score_not_family_scores():
    # A: 높은 scout(80) + 낮은 family. B: 낮은 scout(60) + 높은 family.
    a = _scored("A", 80.0, [_vote(volume=10.0, trend=10.0)])
    b = _scored("B", 60.0, [_vote(volume=99.0, trend=99.0, level=99.0, event=99.0)])
    ranked = rank([b, a])  # 입력 순서 무관
    assert [r.scored.classified.scout.symbol for r in ranked] == ["A", "B"]
    assert ranked[0].context_score == 80.0  # context_score = scout_score
    assert ranked[0].rank == 1


def test_changing_family_scores_does_not_reorder():
    """family_scores를 크게 바꿔도 scout_score 순서가 유지(랭킹 오염 차단 회귀가드)."""
    a_lowfam = _scored("A", 70.0, [_vote(volume=1.0)])
    b = _scored("B", 65.0, [_vote(volume=1.0)])
    order1 = [r.scored.classified.scout.symbol for r in rank([a_lowfam, b])]
    # A의 family를 폭증시켜도 scout(70>65)이라 순서 동일해야 함
    a_highfam = _scored("A", 70.0, [_vote(volume=100.0, trend=100.0, level=100.0)])
    order2 = [r.scored.classified.scout.symbol for r in rank([a_highfam, b])]
    assert order1 == order2 == ["A", "B"]


def test_score_fields_all_equal_scout_score():
    r = rank([_scored("A", 55.0, [_vote(volume=99.0)])])[0]
    assert r.context_score == 55.0
    assert r.intraday_potential_score == 55.0
    assert r.swing_context_score == 55.0


def test_selection_policy_identifier_is_scout_v0():
    assert SELECTION_POLICY == "scout_score_v0"


def test_route_does_not_emit_stub_type_engines():
    # A4: type-routed Stage-2 엔진(_STAGE2_TYPE_TO_ENGINES)은 전부 미등록 stub이라 route()가
    # 호출하지 않는다 → candidate engine_votes에 NOT_IMPLEMENTED:* 노이즈가 안 실린다(후보 품질).
    # candidate_type 자체는 classifier가 유지(trader activation은 activation_policy 경유).
    from v3_discord.scanner.engine_router import route

    engines = route(_classified("X"))  # candidate_types=["INTRADAY_MOMENTUM"]
    for stub in ("momentum_engine", "orb_engine", "vwap_engine", "gap_engine",
                 "swing_breakout_engine", "swing_pullback_engine", "swing_trend_engine",
                 "event_engine"):
        assert stub not in engines
    assert "liquidity_engine" in engines and "regime_engine" in engines  # always-run 유지
