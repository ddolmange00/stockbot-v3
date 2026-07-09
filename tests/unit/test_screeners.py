"""A-발굴 명명 검색식(screeners.py) — 순수 판정 + drift-guard + 실배선(engine_votes 관통).

SWING_QUALITY 검색식 = 6개 기존 이진 태그 AND. 매칭 시 SCREENER_SWING_QUALITY cohort 태그 부착
(family={}·측정축·랭킹/진입 무영향). measure-then-weight(원칙 G): 부착만·봇은 이것만으론 진입 안 함.
"""
from __future__ import annotations

from pathlib import Path

import engine.measurement.reject_tracker.signal_unit_registry as reg
from engine.ranking import screeners
from engine.ranking.candidate_ranker import rank
from engine.ranking.screeners import (
    SCREENER_SWING_QUALITY,
    SCREENER_TAGS,
    compute_screener_cohorts,
    matches_swing_quality,
)
from engine.shared.contracts.scanner_models import SpecialistVote
from engine.signals.enrich.fundamentals import TAG_FUND_QUALITY_STRONG
from engine.signals.enrich.momentum import TAG_RS_LEADER
from engine.signals.specialists.reversal_confirmation import TAG_REVERSAL_CONFIRMED
from engine.signals.specialists.trend_state import TrendState
from tests.unit.test_ranking_honesty import _scored

# SWING_QUALITY 6 조건 태그(전부 present = 매칭).
_TREND = "STOCK_TREND_UPTREND"
_CONFL = "LEVEL_CONFLUENCE_2"
_DRYUP = "VOLUME_DRYUP_PULLBACK_DETECTED"
_ALL6 = [_TREND, _CONFL, _DRYUP, TAG_FUND_QUALITY_STRONG, TAG_REVERSAL_CONFIRMED, TAG_RS_LEADER]


# --------------------------------------------------------------------------- #
# 순수 판정
# --------------------------------------------------------------------------- #
def test_all_six_present_matches():
    assert matches_swing_quality(_ALL6) is True


def test_compute_returns_cohort_tag_when_matched():
    assert compute_screener_cohorts(_ALL6) == [SCREENER_SWING_QUALITY]


def test_empty_votes_no_match():
    assert matches_swing_quality([]) is False
    assert compute_screener_cohorts([]) == []


def test_each_missing_condition_fails_and():
    # 6개 중 하나라도 빠지면 AND 불성립(false-positive 방지).
    for drop in _ALL6:
        subset = [v for v in _ALL6 if v != drop]
        assert matches_swing_quality(subset) is False, f"{drop} 없이 매칭되면 안 됨"
        assert compute_screener_cohorts(subset) == []


def test_confluence_is_prefix_any_count():
    # LEVEL_CONFLUENCE_는 접두 — count 무관(2/3/…) 매칭, 접두 아닌 유사문자열은 불충족.
    base = [_TREND, _DRYUP, TAG_FUND_QUALITY_STRONG, TAG_REVERSAL_CONFIRMED, TAG_RS_LEADER]
    assert matches_swing_quality([*base, "LEVEL_CONFLUENCE_5"]) is True
    assert matches_swing_quality([*base, "LEVEL_CONFLUENCE"]) is False  # 접미 _n 없음
    assert matches_swing_quality([*base, "OTHER_CONFLUENCE_2"]) is False


def test_extra_unrelated_votes_do_not_break_match():
    assert matches_swing_quality([*_ALL6, "NOISE_TAG", "POCKET_PIVOT_DETECTED"]) is True


# --------------------------------------------------------------------------- #
# drift-guard — import 상수 없는 3개 리터럴이 producer와 일치하는지 핀(원칙 A)
# --------------------------------------------------------------------------- #
def test_trend_uptrend_literal_matches_producer():
    # producer = adapters/cohort.py: votes=[f"STOCK_TREND_{state.value.upper()}"], state=UPTREND.
    # suffix는 enum(TrendState.UPTREND)으로, prefix는 producer 소스 read로 핀 → prefix/suffix 양쪽
    # drift가 이 로컬 가드에서 잡힘(CONFLUENCE 가드와 동형·docstring "producer 소스 핀" 주장 충족).
    import engine.signals.specialists.adapters.cohort as cohort_src

    src = Path(cohort_src.__file__).read_text(encoding="utf-8")
    assert 'f"STOCK_TREND_{' in src, "cohort.py의 STOCK_TREND_ producer f-string이 사라짐(drift)"
    assert f"STOCK_TREND_{TrendState.UPTREND.value.upper()}" == screeners._TREND_UPTREND


def test_volume_dryup_literal_matches_registered_producer():
    # VOLUME_DRYUP는 signal_unit_registry.BREAKOUT_VOLUME_TAGS에 등재·adapter 소스 drift-guard됨 →
    # 그 튜플 멤버십으로 transitive 핀(rename 시 registry 테스트가 먼저 깨져 여기까지 stale 불가).
    assert screeners._VOLUME_DRYUP in reg.BREAKOUT_VOLUME_TAGS


def test_confluence_prefix_matches_producer_source():
    # producer = candidate_ranker._tag_confluence_cohorts: f"LEVEL_CONFLUENCE_{zone.count}".
    import engine.ranking.candidate_ranker as cr

    src = Path(cr.__file__).read_text(encoding="utf-8")
    assert 'f"LEVEL_CONFLUENCE_' in src, "candidate_ranker의 LEVEL_CONFLUENCE_ producer가 사라짐(drift)"
    assert screeners._CONFLUENCE_PREFIX == "LEVEL_CONFLUENCE_"


# --------------------------------------------------------------------------- #
# 실배선 — _build_ranked가 통합 engine_votes에 screener cohort 태그를 실제로 붙이는가
# --------------------------------------------------------------------------- #
def test_wiring_attaches_screener_tag_end_to_end():
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=list(_ALL6), key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    assert SCREENER_SWING_QUALITY in r.engine_votes


def test_wiring_no_tag_when_one_condition_missing():
    votes5 = [v for v in _ALL6 if v != TAG_RS_LEADER]
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=votes5, key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    assert SCREENER_SWING_QUALITY not in r.engine_votes


# --------------------------------------------------------------------------- #
# 측정 등록 — forward edge 측정 family에 PER_STOCK으로 등재
# --------------------------------------------------------------------------- #
def test_screener_tag_registered_per_stock():
    assert SCREENER_SWING_QUALITY in SCREENER_TAGS
    assert SCREENER_SWING_QUALITY in reg.PER_STOCK_TAGS
    assert reg.family_of(SCREENER_SWING_QUALITY) == "screener"
