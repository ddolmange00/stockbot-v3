"""STR-17 플레이북별 채점기 — 7 플레이북 전수 · absent 산술 · 랭킹 정렬 · 후보 파일 왕복.

기대값은 전부 **수작업 계산**이다(코드 출력 박제 금지). 각 축의 산식과 상수는 1차 출처에서
가져온다: scout 정규화(``cheap_scout_runner.RVOL_NORMALIZE_CAP``=10 ·
``LEVEL_PROXIMITY_ATR_SPAN``=2) · confluence 인정 임계(``ConfluenceParams.
min_count_for_confluence``=2) · Connors band(5~15 half-open) · pullback band(0.90~0.95 closed) ·
촉매 윈도우(23,400s).
"""
from __future__ import annotations

import math
from pathlib import Path

import pytest

from stockbot.shared.quant.candidate_grade import (
    GRADE_AXES,
    GRADE_AXIS_PLAYBOOK_SCORE,
    compute_candidate_grade,
    playbook_score_cut,
)
from stockbot.strategies.ranking.playbook_score import (
    AXIS_LEVEL_DISTANCE,
    AXIS_LEVEL_STRENGTH,
    AXIS_NAMES,
    AXIS_PREMARKET_RANGE,
    AXIS_RVOL,
    AXIS_STATE_ABSENT_DATA,
    AXIS_STATE_ABSENT_PRODUCER,
    AXIS_STATE_SCORED,
    BASE_STRUCTURE_TAGS,
    CATALYST_MAX_AGE_SEC,
    PlaybookScoreInput,
    ScoreAxis,
    score_playbook,
)
from stockbot.strategies.strategy_spec import STRATEGY_REGISTRY, resolve_strategy

_SPECS = {spec.playbooks[0]: spec for spec in STRATEGY_REGISTRY}



def _adapter_detected_tags(*stems: str) -> set[str]:
    """``*_DETECTED`` tags the specialist adapters emit, re-derived from their source (the
    ``_breakout_vote`` prefix convention + quoted literals) — the producer side a literal is pinned to.
    It replaces the deleted measurement registry (``reject_tracker.signal_unit_registry``, STR-25
    2026-10-04), whose tuples were themselves checked against this parse."""
    import ast
    import re

    adir = Path(__file__).resolve().parents[2] / "stockbot" / "strategies" / "signals" / "specialists" / "adapters"
    tags: set[str] = set()
    for stem in stems:
        src = (adir / f"{stem}.py").read_text(encoding="utf-8")
        for node in ast.walk(ast.parse(src)):
            if isinstance(node, ast.Call) and getattr(node.func, "id", None) == "_breakout_vote":
                if len(node.args) >= 2 and isinstance(node.args[1], ast.Constant):
                    tags.add(f"{node.args[1].value}_DETECTED")
                for kw in node.keywords:
                    if kw.arg == "tag" and isinstance(kw.value, ast.Constant):
                        tags.add(f"{kw.value.value}_DETECTED")
        tags.update(re.findall(r'["\']([A-Z][A-Z_0-9]*_DETECTED)["\']', src))
    return tags

def _inp(playbook: str, **kw) -> PlaybookScoreInput:
    spec = resolve_strategy(playbook)
    assert spec is not None
    kw.setdefault("price", 100.0)
    kw.setdefault("atr", 10.0)
    return PlaybookScoreInput(
        playbook=playbook, archetype=spec.archetype, trigger_chain=spec.trigger_chain, **kw
    )


def _scored(result) -> dict[str, float]:
    return {a.axis: a.score for a in result.axes if a.state == AXIS_STATE_SCORED}


def _states(result) -> dict[str, str]:
    return {a.axis: a.state for a in result.axes}


# ── 스펙 선언 무결 ─────────────────────────────────────────────────────────────────────────
def test_every_shipped_setup_declares_score_axes():
    """출하 레지스트리 7 셋업 전부가 채점 축을 선언한다(import-time 가드의 테스트 면)."""
    assert len(STRATEGY_REGISTRY) == 7
    for spec in STRATEGY_REGISTRY:
        assert spec.score_axes, spec.strategy_id
        assert all(a.name in AXIS_NAMES for a in spec.score_axes), spec.strategy_id
        assert not all(a.absent for a in spec.score_axes), spec.strategy_id


def test_score_axis_rejects_unknown_axis_and_bad_weight():
    with pytest.raises(ValueError):
        ScoreAxis("no_such_axis")
    with pytest.raises(ValueError):
        ScoreAxis(AXIS_RVOL, weight=0.0)
    with pytest.raises(ValueError):
        ScoreAxis(AXIS_RVOL, weight=float("nan"))


def test_duplicate_axis_declaration_is_rejected():
    """같은 축 2회 선언 = 선언되지 않은 2배 가중 → fail-loud."""
    from stockbot.strategies.strategy_spec import StrategySpec

    with pytest.raises(ValueError, match="duplicate score_axes"):
        StrategySpec(
            "X_dup",
            ("SWING_BREAKOUT",),
            "BREAKOUT",
            thesis_type="breakout_momentum_long",
            situation="breakout_retest",
            invalidation=("rvol_collapse",),
            score_axes=(ScoreAxis(AXIS_RVOL), ScoreAxis(AXIS_RVOL)),
        )


def test_detector_tag_literals_are_pinned_to_producer_registry():
    """리터럴 태그 drift-guard — 생산자 어댑터 태그 튜플 멤버십으로 핀."""
    known = _adapter_detected_tags("chart_patterns", "breakout_volume")
    for tag in BASE_STRUCTURE_TAGS:
        assert tag in known, tag
    for tag in ("VOLUME_DRYUP_PULLBACK_DETECTED", "VOLUME_MONEY_SURGE_DETECTED",
                "GAPDOWN_RECLAIM_DETECTED"):
        assert tag in known, tag


# ── 7 플레이북 전수 채점(수작업 기대값) ───────────────────────────────────────────────────
def test_swing_breakout_scoring_handworked():
    """S04: 8축 중 6축 입력 제공. 기대 = 수작업 산술.

    base_structure(VCP 태그)=100 · level_strength(저항 zone count 2 → min(2/2,1)=100) ·
    level_distance(trigger ``resistance``=105, price 100, ATR 10 → d=0.5ATR → (2-0.5)/2=75) ·
    rvol(4.0 → min(4/10,1)=40) · trend_template(NEAR = 3단 중 index1 → 50) ·
    overhead_room(CLEAR = index2 → 100) · sector_rs(percentile 없음 + SECTOR_LEADING 태그 없음 —
    votes 가 **제공됐으므로** 검출 층은 돌았다 → 측정된 0). leadership 은 rating raw_factor 자체가
    없어 absent_data. 평균 = (100+100+75+40+50+100+0)/7 = 66.43
    """
    r = score_playbook(
        _SPECS["SWING_BREAKOUT"].score_axes,
        _inp(
            "SWING_BREAKOUT",
            rvol=4.0,
            votes=frozenset({"VCP_DETECTED", "TREND_TEMPLATE_NEAR", "OVERHEAD_SUPPLY_CLEAR"}),
            key_levels={"resistance": 105.0},
            resistance_zone_count=2,
        ),
    )
    assert _scored(r) == {
        "base_structure": 100.0,
        "level_strength": 100.0,
        "level_distance": 75.0,
        "rvol": 40.0,
        "trend_template": 50.0,
        "overhead_room": 100.0,
        "sector_rs": 0.0,
    }
    assert _states(r)["leadership"] == AXIS_STATE_ABSENT_DATA
    assert r.score == round((100 + 100 + 75 + 40 + 50 + 100 + 0) / 7, 2) == 66.43


def test_swing_pullback_buy_scoring_handworked():
    """S03s: support_state(HOLD = index1 of 3 → 50) · level_strength(지지 zone 1 → 50) ·
    level_distance(trigger ``support``=96, ATR 10 → d=0.4 → (2-0.4)/2=80) ·
    pullback_depth(0.93 ∈ [0.90,0.95] closed → 100) · volume_dryup(태그 → 100) ·
    trend(UPTREND ord=2 of 3 → 100) · leadership(rs_rating 50 → (50-1)/98*100 = 50.0).
    평균 = (50+50+80+100+100+100+50)/7 = 75.71 (round 2)
    """
    r = score_playbook(
        _SPECS["SWING_PULLBACK_BUY"].score_axes,
        _inp(
            "SWING_PULLBACK_BUY",
            votes=frozenset({"SUPPORT_ZONE_HOLD", "VOLUME_DRYUP_PULLBACK_DETECTED"}),
            key_levels={"support": 96.0},
            support_zone_count=1,
            raw_factors={"pullback_ratio": 0.93, "trend_state_ord": 2.0, "rs_rating": 50.0},
        ),
    )
    assert _scored(r) == {
        "support_state": 50.0,
        "level_strength": 50.0,
        "level_distance": 80.0,
        "pullback_depth": 100.0,
        "volume_dryup": 100.0,
        "trend": 100.0,
        "leadership": 50.0,
    }
    assert r.score == round((50 + 50 + 80 + 100 + 100 + 100 + 50) / 7, 2) == 75.71


def test_swing_trend_follow_scoring_handworked():
    """S06: money_surge(태그 100) · rvol(10 이상 → cap 100) · level_strength(지지 2 → 100) ·
    level_distance(support=100 → d=0 → 100) · trend(SIDEWAYS ord=1 → 50) · sector_rs(태그 부재 =
    측정된 0). leadership 만 absent_data(rating raw_factor 부재).
    평균 = (100+100+100+100+50+0)/6 = 75.0
    """
    r = score_playbook(
        _SPECS["SWING_TREND_FOLLOW"].score_axes,
        _inp(
            "SWING_TREND_FOLLOW",
            rvol=12.0,
            votes=frozenset({"VOLUME_MONEY_SURGE_DETECTED"}),
            key_levels={"support": 100.0},
            support_zone_count=2,
            raw_factors={"trend_state_ord": 1.0},
        ),
    )
    assert r.score == 75.0
    assert _states(r)["leadership"] == AXIS_STATE_ABSENT_DATA
    assert _scored(r)["sector_rs"] == 0.0


def test_value_pullback_buy_scoring_handworked():
    """S09: oversold_reversion(connors 10 ∈ [5,15) half-open → 100) ·
    reversal_confirm(REVERSAL_CANDLE_CONFIRMED → 100) · support_state(RECLAIM ord=2 → 100) ·
    level_strength(지지 2 → 100) · level_distance(support=80 → d=2.0ATR → 0) · rvol(2.0 → 20).
    평균 = (100+100+100+100+0+20)/6 = 70.0
    """
    r = score_playbook(
        _SPECS["VALUE_PULLBACK_BUY"].score_axes,
        _inp(
            "VALUE_PULLBACK_BUY",
            rvol=2.0,
            votes=frozenset({"REVERSAL_CANDLE_CONFIRMED", "SUPPORT_ZONE_RECLAIM"}),
            key_levels={"support": 80.0},
            support_zone_count=2,
            raw_factors={"connors_rsi": 10.0},
        ),
    )
    assert _scored(r)["level_distance"] == 0.0
    assert r.score == 70.0


def test_wyckoff_spring_scoring_handworked():
    """S10: spring_shape 100 · support_state(BROKEN ord=0 → 0) · level_strength(3 → cap 100) ·
    level_distance(support=105 → |100-105|/10 = 0.5ATR → 75) · reversal_confirm(태그 부재 =
    **측정된 0** — votes 가 제공됐다) · rvol 1.0 → 10.
    평균 = (100+0+100+75+0+10)/6 = 47.5
    """
    r = score_playbook(
        _SPECS["WYCKOFF_SPRING"].score_axes,
        _inp(
            "WYCKOFF_SPRING",
            rvol=1.0,
            votes=frozenset({"WYCKOFF_SPRING_DETECTED", "SUPPORT_ZONE_BROKEN"}),
            key_levels={"support": 105.0},
            support_zone_count=3,
        ),
    )
    assert _scored(r)["support_state"] == 0.0  # 측정된 0 — 결측이 아니다
    assert _scored(r)["reversal_confirm"] == 0.0
    assert r.score == 47.5


def test_event_gap_fill_declares_absent_producer_axis():
    """S07: premarket_range 는 **생산자 부재 선언** → 상태 absent_producer, 분모에서 제외.

    gap_reclaim 100 · level_strength(2 → 100) · level_distance(support=100 → 100) · rvol 5 → 50.
    평균 = (100+100+100+50)/4 = 87.5 (premarket_range 는 분모에 없다)
    """
    r = score_playbook(
        _SPECS["EVENT_GAP_FILL"].score_axes,
        _inp(
            "EVENT_GAP_FILL",
            rvol=5.0,
            votes=frozenset({"GAPDOWN_RECLAIM_DETECTED"}),
            key_levels={"support": 100.0},
            support_zone_count=2,
        ),
    )
    assert _states(r)[AXIS_PREMARKET_RANGE] == AXIS_STATE_ABSENT_PRODUCER
    assert r.score == 87.5


def test_event_continuation_catalyst_freshness_handworked():
    """S08: catalyst_age 5,850s → (23400-5850)/23400 = 0.75 → 75.0.

    news_velocity 100 · level_strength(저항 2 → 100) · level_distance(resistance=100 → 100) ·
    rvol 3 → 30 · overhead_room(LIGHT ord=1 → 50). 평균 = (75+100+100+100+30+50)/6 = 75.83
    """
    r = score_playbook(
        _SPECS["EVENT_CONTINUATION"].score_axes,
        _inp(
            "EVENT_CONTINUATION",
            rvol=3.0,
            votes=frozenset({"NEWS_VELOCITY_SURGE", "OVERHEAD_SUPPLY_LIGHT"}),
            key_levels={"resistance": 100.0, "catalyst_age_sec": CATALYST_MAX_AGE_SEC * 0.25},
            resistance_zone_count=2,
        ),
    )
    assert _scored(r)["catalyst_freshness"] == 75.0
    assert r.score == round((75 + 100 + 100 + 100 + 30 + 50) / 6, 2) == 75.83


# ── absent 산술 ───────────────────────────────────────────────────────────────────────────
def test_absent_axes_are_excluded_from_denominator_not_zeroed():
    """결측 축은 분모에서 빠진다 — 0 으로 채우면 60 이 나오지만 available-weight 는 100 이다."""
    axes = (ScoreAxis(AXIS_RVOL), ScoreAxis(AXIS_LEVEL_STRENGTH), ScoreAxis(AXIS_LEVEL_DISTANCE),
            ScoreAxis(AXIS_PREMARKET_RANGE, absent=True))
    r = score_playbook(
        axes,
        _inp("SWING_BREAKOUT", rvol=20.0, resistance_zone_count=2, key_levels={"resistance": 100.0}),
    )
    assert r.score == 100.0          # (100+100+100)/3 — 0 으로 채웠다면 (100+100+100+0)/4 = 75
    assert r.scored_axes == 3


def test_no_scorable_axis_returns_none_not_zero():
    r = score_playbook((ScoreAxis(AXIS_RVOL),), _inp("SWING_BREAKOUT", rvol=None))
    assert r.score is None
    assert _states(r)[AXIS_RVOL] == AXIS_STATE_ABSENT_DATA


def test_weight_is_applied_to_available_mean():
    axes = (ScoreAxis(AXIS_RVOL, weight=3.0), ScoreAxis(AXIS_LEVEL_STRENGTH, weight=1.0),
            ScoreAxis(AXIS_LEVEL_DISTANCE, weight=1.0))
    r = score_playbook(
        axes,
        _inp("SWING_BREAKOUT", rvol=2.0, resistance_zone_count=2,
             key_levels={"resistance": 100.0}),
    )
    # (3*20 + 1*100 + 1*100) / 5 = 52.0
    assert r.score == 52.0


def test_a_thin_scored_sample_is_not_a_score():
    """채점된 축이 MIN_SCORED_AXES 미만이면 점수가 아니다 — 축 2 개 평균을 7 축 평균과 같은
    자로 쓰면 결측이 프리미엄이 된다(available-weight 의 사각지대)."""
    from stockbot.strategies.ranking.playbook_score import MIN_SCORED_AXES

    axes = (ScoreAxis(AXIS_RVOL), ScoreAxis(AXIS_LEVEL_STRENGTH))
    r = score_playbook(axes, _inp("SWING_BREAKOUT", rvol=10.0, resistance_zone_count=2))
    assert r.scored_axes == 2 < MIN_SCORED_AXES
    assert r.score is None                       # 두 축이 만점이어도 점수를 내지 않는다


def test_tag_axis_separates_detector_absence_from_tag_absence():
    """``votes=None``(검출 층 미가동) = absent_data · ``votes=frozenset()``(돌았는데 없음) = 0 점."""
    axes = (ScoreAxis("base_structure"), ScoreAxis(AXIS_RVOL), ScoreAxis(AXIS_LEVEL_STRENGTH))
    common = {"rvol": 10.0, "resistance_zone_count": 2}
    not_run = score_playbook(axes, _inp("SWING_BREAKOUT", votes=None, **common))
    ran_empty = score_playbook(axes, _inp("SWING_BREAKOUT", votes=frozenset(), **common))
    assert _states(not_run)["base_structure"] == AXIS_STATE_ABSENT_DATA
    assert not_run.score is None                 # 채점 축 2 개 < MIN_SCORED_AXES
    assert _scored(ran_empty)["base_structure"] == 0.0
    assert ran_empty.score == round((0 + 100 + 100) / 3, 2) == 66.67


def test_negative_catalyst_age_is_absent_not_full_freshness():
    """음수 나이 = look-ahead 의심 → 신선도 만점으로 날조하지 않는다."""
    r = score_playbook(
        (ScoreAxis("catalyst_freshness"),),
        _inp("EVENT_CONTINUATION", key_levels={"catalyst_age_sec": -1.0}),
    )
    assert r.score is None


# ── 등급 5축 ──────────────────────────────────────────────────────────────────────────────
def test_grade_gains_playbook_axis():
    assert GRADE_AXIS_PLAYBOOK_SCORE in GRADE_AXES
    assert len(GRADE_AXES) == 5


def test_grade_playbook_axis_hit_missing_and_miss():
    cut = playbook_score_cut()
    common = {
        "support_zone_count": None,
        "leadership_measured": False,
        "screener_tags": None,
        "leader_tags": (),
    }
    hit = compute_candidate_grade([], [], playbook_score=cut, **common)
    assert GRADE_AXIS_PLAYBOOK_SCORE in hit.axes_hit

    miss = compute_candidate_grade([], [], playbook_score=cut - 0.01, **common)
    assert GRADE_AXIS_PLAYBOOK_SCORE not in miss.axes_hit
    assert GRADE_AXIS_PLAYBOOK_SCORE not in miss.axes_missing  # 측정됐는데 미달 = 결측 아님

    absent = compute_candidate_grade([], [], playbook_score=None, **common)
    assert GRADE_AXIS_PLAYBOOK_SCORE in absent.axes_missing

    nan = compute_candidate_grade([], [], playbook_score=math.nan, **common)
    assert GRADE_AXIS_PLAYBOOK_SCORE in nan.axes_missing


# ── 랭킹 정렬 · 후보 파일 왕복 ─────────────────────────────────────────────────────────────
def _ranked_batch(n_strong: int = 20, n_weak: int = 20):
    """scout_score 가 **전부 같은** 후보 배치 — 정렬 차이는 플레이북 점수에서만 나온다.

    ``normalize_batch`` 의 최소 표본(30)을 넘기려 40 종목을 만든다. 강한 쪽은 VCP(베이스 형상)
    태그를 달아 base_structure 축이 채워지고, 약한 쪽은 그 축이 absent 라 점수가 낮아진다.
    양쪽 다 같은 grant-trigger 태그 계열로 SWING_BREAKOUT 진입권한을 얻는다.
    """
    from stockbot.shared.contracts.scanner_models import (
        BarData,
        ClassifiedCandidate,
        ScoredCandidate,
        ScoutResult,
        SpecialistVote,
    )
    from stockbot.strategies.ranking.candidate_ranker import rank

    def _one(symbol: str, tags: list[str]) -> ScoredCandidate:
        bar = BarData(
            symbol=symbol, trading_date="2026-06-01", open=100.0, high=101.0, low=99.0,
            close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
            atr_14=2.0, rvol=3.0,
        )
        scout = ScoutResult(symbol=symbol, bar=bar, scout_score=50.0,
                            rvol_score=50.0, level_proximity_score=50.0)
        classified = ClassifiedCandidate(scout=scout, candidate_types=["SWING_BREAKOUT"])
        vote = SpecialistVote(
            engine_name="t", family_scores={}, votes=tags, key_levels={"resistance": 100.0},
            activation_conditions=[], risk_flags=[], allowed_playbooks=[],
        )
        return ScoredCandidate(classified=classified, specialist_votes=[vote])

    strong = [_one(f"S{i:03d}", ["VCP_DETECTED"]) for i in range(n_strong)]
    weak = [_one(f"W{i:03d}", ["RECTANGLE_DETECTED"]) for i in range(n_weak)]
    return rank([*weak, *strong])


def test_ranking_sorts_by_playbook_score_when_context_is_tied():
    ranked = _ranked_batch()
    assert len(ranked) == 40
    # 진입권한·채점이 실제로 붙었는지 먼저 확인(가드가 침묵 통과하지 않게).
    assert all(r.playbook_score is not None for r in ranked)
    strong_scores = {r.playbook_score for r in ranked
                     if r.scored.classified.scout.symbol.startswith("S")}
    weak_scores = {r.playbook_score for r in ranked
                   if r.scored.classified.scout.symbol.startswith("W")}
    assert min(strong_scores) > max(weak_scores)
    # 상위 20 이 전부 강한 쪽(공통 context_score 는 동률이라 정렬을 못 가른다).
    head = [r.scored.classified.scout.symbol for r in ranked[:20]]
    assert all(sym.startswith("S") for sym in head), head
    assert [r.rank for r in ranked[:3]] == [1, 2, 3]
    assert len({r.context_score for r in ranked}) == 1   # context 는 전원 동률


def test_score_breakdown_round_trips_through_the_candidate_file():
    """후보 파일 왕복 — playbook_score·score_breakdown 이 그대로 돌아온다."""
    from stockbot.shared.contracts.candidate_schema import (
        SCHEMA_VERSION,
        CandidateItem,
        KeyLevels,
        parse_candidate_file,
    )

    spec = _SPECS["SWING_BREAKOUT"]
    result = score_playbook(
        spec.score_axes,
        _inp("SWING_BREAKOUT", rvol=5.0, resistance_zone_count=2,
             key_levels={"resistance": 100.0}, votes=frozenset({"VCP_DETECTED"})),
    )
    item = CandidateItem(
        symbol="005930", rank=1, context_score=50.0, intraday_potential_score=50.0,
        swing_context_score=50.0, candidate_types=("SWING_BREAKOUT",), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
        playbook_score=result.score, score_breakdown=result.to_dict(),
    )
    payload = {
        "schema_version": SCHEMA_VERSION,
        "trading_date": "2026-09-15",
        "market": "KR",
        "scan_mode": "CLOSE",
        "created_at_utc": "2026-09-15T06:00:00+00:00",
        "expires_at": "2026-09-16T06:00:00+00:00",
        "data_quality": {"status": "OK", "provider": "krx", "stale_symbols": []},
        "candidates": [item.to_dict()],
    }
    parsed = parse_candidate_file(payload)
    back = parsed.candidates[0]
    assert back.playbook_score == result.score
    assert back.score_breakdown == result.to_dict()
    # family 8 축은 미산출이라 키 자체가 없다(빈 방출 0).
    assert "engine_family_scores" not in item.to_dict()


def test_candidate_file_rejects_out_of_range_playbook_score():
    from stockbot.shared.contracts.candidate_schema import CandidateSchemaError
    from stockbot.shared.contracts.candidate_schema import _parse_playbook_score as parse_ps

    assert parse_ps(None, 0) is None
    assert parse_ps(42, 0) == 42.0
    for bad in (-0.1, 100.1, float("nan"), "50", True):
        with pytest.raises(CandidateSchemaError):
            parse_ps(bad, 0)
