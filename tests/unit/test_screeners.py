"""A-발굴 명명 검색식(screeners.py) — 순수 판정 + drift-guard + 실배선(engine_votes 관통).

SWING_QUALITY 검색식 = 6개 기존 이진 태그 AND. 매칭 시 SCREENER_SWING_QUALITY cohort 태그 부착
(family={}·측정축·랭킹/진입 무영향). measure-then-weight(원칙 G): 부착만·봇은 이것만으론 진입 안 함.
"""
from __future__ import annotations

from pathlib import Path

import trade.learn.measurement.reject_tracker.signal_unit_registry as reg
from trade.levels.producers.overhead_supply import (
    OVERHEAD_SUPPLY_CLEAR,
    OVERHEAD_SUPPLY_LIGHT,
)
from trade.shared.contracts.scanner_models import SpecialistVote
from trade.strategy.ranking import screeners
from trade.strategy.ranking.candidate_ranker import rank
from trade.strategy.ranking.screeners import (
    SCREENER_MEGA_MULTIDAY,
    SCREENER_MEGA_MULTIDAY_NEAR,
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR,
    SCREENER_PULLBACK_MOMENTUM_LEADER,
    SCREENER_SEPA_STAGE2,
    SCREENER_SWING_QUALITY,
    SCREENER_TAGS,
    compute_screener_cohorts,
    matches_mega_multiday,
    matches_mega_multiday_near,
    matches_mega_multiday_template_near,
    matches_pullback_momentum_leader,
    matches_sepa_stage2,
    matches_swing_quality,
)
from trade.strategy.signals.enrich.fundamentals import TAG_FUND_QUALITY_STRONG
from trade.strategy.signals.enrich.momentum import TAG_RS_LEADER
from trade.strategy.signals.specialists.limit_up import LIMIT_UP_FAR, LIMIT_UP_MID, LIMIT_UP_NEAR
from trade.strategy.signals.specialists.momentum_pullback import (
    MPL_T1_DETECTED,
    MPL_T2_DETECTED,
    MPL_T3_DETECTED,
)
from trade.strategy.signals.specialists.reversal_confirmation import TAG_REVERSAL_CONFIRMED
from trade.strategy.signals.specialists.trend_state import TrendState
from trade.strategy.signals.specialists.trend_template import (
    TREND_TEMPLATE_NEAR,
    TREND_TEMPLATE_PASS,
)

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
    import trade.strategy.signals.specialists.adapters.cohort as cohort_src

    src = Path(cohort_src.__file__).read_text(encoding="utf-8")
    assert 'f"STOCK_TREND_{' in src, "cohort.py의 STOCK_TREND_ producer f-string이 사라짐(drift)"
    assert f"STOCK_TREND_{TrendState.UPTREND.value.upper()}" == screeners._TREND_UPTREND


def test_volume_dryup_literal_matches_registered_producer():
    # VOLUME_DRYUP는 signal_unit_registry.BREAKOUT_VOLUME_TAGS에 등재·adapter 소스 drift-guard됨 →
    # 그 튜플 멤버십으로 transitive 핀(rename 시 registry 테스트가 먼저 깨져 여기까지 stale 불가).
    assert screeners._VOLUME_DRYUP in reg.BREAKOUT_VOLUME_TAGS


def test_confluence_prefix_matches_producer_source():
    # producer = candidate_ranker._tag_confluence_cohorts: f"LEVEL_CONFLUENCE_{zone.count}".
    import trade.strategy.ranking.candidate_ranker as cr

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


# --------------------------------------------------------------------------- #
# SEPA_STAGE2 검색식 = 완전 SEPA-8(TREND_TEMPLATE_PASS ∧ RS_LEADER)
# --------------------------------------------------------------------------- #
_SEPA8 = [TREND_TEMPLATE_PASS, TAG_RS_LEADER]


def test_sepa8_both_present_matches():
    assert matches_sepa_stage2(_SEPA8) is True
    assert compute_screener_cohorts(_SEPA8) == [SCREENER_SEPA_STAGE2]


def test_sepa8_each_missing_fails_and():
    assert matches_sepa_stage2([TREND_TEMPLATE_PASS]) is False    # RS 리더 없음
    assert matches_sepa_stage2([TAG_RS_LEADER]) is False           # trend template pass 없음
    assert matches_sepa_stage2([]) is False
    assert compute_screener_cohorts([TREND_TEMPLATE_PASS]) == []


def test_sepa8_near_or_fail_grade_does_not_match():
    # TREND_TEMPLATE_NEAR/FAIL 은 PASS(7/7)가 아니므로 8기준 자격 불충족 → 불매칭.
    assert matches_sepa_stage2(["TREND_TEMPLATE_NEAR", TAG_RS_LEADER]) is False
    assert matches_sepa_stage2(["TREND_TEMPLATE_FAIL", TAG_RS_LEADER]) is False


def test_sepa8_wiring_end_to_end():
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=list(_SEPA8), key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    assert SCREENER_SEPA_STAGE2 in r.engine_votes


def test_sepa8_tag_registered_per_stock():
    assert SCREENER_SEPA_STAGE2 in SCREENER_TAGS
    assert SCREENER_SEPA_STAGE2 in reg.PER_STOCK_TAGS
    assert reg.family_of(SCREENER_SEPA_STAGE2) == "screener"


# --------------------------------------------------------------------------- #
# MEGA_MULTIDAY 검색식 = 며칠 크게 갈 강세(6-게이트 AND, 내부 OR)
# --------------------------------------------------------------------------- #
_MEGA_FULL = [
    TREND_TEMPLATE_PASS, "VCP_DETECTED", "VOLUME_DRYUP_PULLBACK_DETECTED",
    TAG_RS_LEADER, LIMIT_UP_FAR, OVERHEAD_SUPPLY_CLEAR,
]


def test_mega_full_matches():
    assert matches_mega_multiday(_MEGA_FULL) is True
    cohorts = compute_screener_cohorts(_MEGA_FULL)
    assert SCREENER_MEGA_MULTIDAY in cohorts
    # MEGA ⊃ SEPA_STAGE2 (둘 다 TREND_TEMPLATE_PASS∧RS_LEADER 포함) → SEPA도 동반 매칭(측정 축 겹침 정상·
    # 두 cohort는 독립 forward edge 측정축이라 겹침 무해). SWING_QUALITY는 6조건 미충족이라 미포함.
    assert SCREENER_SEPA_STAGE2 in cohorts
    assert SCREENER_SWING_QUALITY not in cohorts


def test_mega_inner_or_alternatives_match():
    # 각 OR 게이트의 대체 태그로도 매칭(VCP↔MOMENTUM_52W, DRYUP↔MONEY_SURGE, FAR↔MID, CLEAR↔LIGHT).
    alt = [
        TREND_TEMPLATE_PASS, "MOMENTUM_52W_BREAKOUT_DETECTED", "VOLUME_MONEY_SURGE_DETECTED",
        TAG_RS_LEADER, LIMIT_UP_MID, OVERHEAD_SUPPLY_LIGHT,
    ]
    assert matches_mega_multiday(alt) is True


def test_mega_each_gate_missing_fails():
    # 6게이트 각각: 그 게이트를 채우는 태그(OR면 전부) 제거 시 불매칭.
    gates = [
        [TREND_TEMPLATE_PASS],
        ["VCP_DETECTED", "MOMENTUM_52W_BREAKOUT_DETECTED"],
        ["VOLUME_DRYUP_PULLBACK_DETECTED", "VOLUME_MONEY_SURGE_DETECTED"],
        [TAG_RS_LEADER],
        [LIMIT_UP_FAR, LIMIT_UP_MID],
        [OVERHEAD_SUPPLY_CLEAR, OVERHEAD_SUPPLY_LIGHT],
    ]
    for gate_tags in gates:
        subset = [v for v in _MEGA_FULL if v not in gate_tags]
        assert matches_mega_multiday(subset) is False, f"{gate_tags} 게이트 없이 매칭되면 안 됨"


def test_mega_limit_up_near_excluded():
    # 상한가 임박(NEAR)은 상방 여유 게이트 불충족 → 불매칭(FAR/MID만 허용).
    near = [v for v in _MEGA_FULL if v != LIMIT_UP_FAR] + ["LIMIT_UP_NEAR"]
    assert matches_mega_multiday(near) is False


def test_mega_overhead_heavy_excluded():
    # 매물벽 HEAVY는 천장 비혼잡 게이트 불충족 → 불매칭(CLEAR/LIGHT만 허용).
    heavy = [v for v in _MEGA_FULL if v != OVERHEAD_SUPPLY_CLEAR] + ["OVERHEAD_SUPPLY_HEAVY"]
    assert matches_mega_multiday(heavy) is False


def test_mega_template_near_not_pass_fails():
    # TREND_TEMPLATE_NEAR(7/7 미달)는 PASS 아님 → 불매칭(추세 완성 요구).
    near = [v for v in _MEGA_FULL if v != TREND_TEMPLATE_PASS] + ["TREND_TEMPLATE_NEAR"]
    assert matches_mega_multiday(near) is False


def test_mega_literal_tags_drift_guarded_via_registry():
    # VCP/MOMENTUM_52W/VOLUME_MONEY_SURGE 리터럴 = registry 튜플 멤버십으로 transitive 핀
    # (그 튜플은 test_signal_unit_registry가 adapter 소스 re-parse로 가드 → producer rename 시 먼저 깨짐).
    assert screeners._VCP in reg.CHART_PATTERN_TAGS
    assert screeners._MOMENTUM_52W in reg.BREAKOUT_VOLUME_TAGS
    assert screeners._VOLUME_MONEY_SURGE in reg.BREAKOUT_VOLUME_TAGS


def test_mega_wiring_end_to_end():
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=list(_MEGA_FULL), key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    assert SCREENER_MEGA_MULTIDAY in r.engine_votes


def test_mega_tag_registered_per_stock():
    assert SCREENER_MEGA_MULTIDAY in SCREENER_TAGS
    assert SCREENER_MEGA_MULTIDAY in reg.PER_STOCK_TAGS
    assert reg.family_of(SCREENER_MEGA_MULTIDAY) == "screener"


# --------------------------------------------------------------------------- #
# MEGA_MULTIDAY 완화 변종 (측정축) — _NEAR(상방 완화)·_TEMPLATE_NEAR(추세 완화)
# --------------------------------------------------------------------------- #
_MEGA_NEAR_ONLY = [
    TREND_TEMPLATE_PASS, "VCP_DETECTED", "VOLUME_DRYUP_PULLBACK_DETECTED",
    TAG_RS_LEADER, LIMIT_UP_NEAR, OVERHEAD_SUPPLY_CLEAR,   # 상방=NEAR only(FAR/MID 없음)
]
_MEGA_TEMPLATE_NEAR_ONLY = [
    TREND_TEMPLATE_NEAR, "VCP_DETECTED", "VOLUME_DRYUP_PULLBACK_DETECTED",
    TAG_RS_LEADER, LIMIT_UP_FAR, OVERHEAD_SUPPLY_CLEAR,    # 추세=NEAR only(PASS 없음)
]


def test_mega_full_matches_all_variants():
    # 엄격 MEGA 매칭 후보는 두 완화 변종의 부분집합 → 셋 다 동반 매칭(포함관계·측정 축 겹침 정상).
    cohorts = compute_screener_cohorts(_MEGA_FULL)
    assert SCREENER_MEGA_MULTIDAY in cohorts
    assert SCREENER_MEGA_MULTIDAY_NEAR in cohorts
    assert SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR in cohorts


def test_mega_near_relaxes_upside_gate_only():
    # LIMIT_UP_NEAR만 있고 FAR/MID 없는 후보: 엄격 MEGA 불매칭 · _NEAR 변종만 매칭(상방 게이트 완화 효과).
    assert matches_mega_multiday(_MEGA_NEAR_ONLY) is False
    assert matches_mega_multiday_near(_MEGA_NEAR_ONLY) is True
    cohorts = compute_screener_cohorts(_MEGA_NEAR_ONLY)
    assert SCREENER_MEGA_MULTIDAY not in cohorts
    assert SCREENER_MEGA_MULTIDAY_NEAR in cohorts
    # 추세 완화 변종은 상방 FAR/MID를 여전히 요구 → NEAR-only는 불매칭(변종 간 직교 완화).
    assert SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR not in cohorts


def test_mega_template_near_relaxes_trend_gate_only():
    # TREND_TEMPLATE_NEAR만(PASS 없음): 엄격 MEGA 불매칭 · _TEMPLATE_NEAR 변종만 매칭(추세 게이트 완화 효과).
    assert matches_mega_multiday(_MEGA_TEMPLATE_NEAR_ONLY) is False
    assert matches_mega_multiday_template_near(_MEGA_TEMPLATE_NEAR_ONLY) is True
    cohorts = compute_screener_cohorts(_MEGA_TEMPLATE_NEAR_ONLY)
    assert SCREENER_MEGA_MULTIDAY not in cohorts
    assert SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR in cohorts
    # 상방 완화 변종은 추세 PASS를 여전히 요구 → TEMPLATE_NEAR-only는 불매칭.
    assert SCREENER_MEGA_MULTIDAY_NEAR not in cohorts


def test_mega_variants_still_require_shared_gates():
    # 완화 변종도 공통 4게이트(베이스돌파·거래량·RS·천장)는 여전히 요구 — 하나 빠지면 불매칭.
    for drop in ("VCP_DETECTED", TAG_RS_LEADER):
        assert matches_mega_multiday_near([v for v in _MEGA_NEAR_ONLY if v != drop]) is False
        assert matches_mega_multiday_template_near(
            [v for v in _MEGA_TEMPLATE_NEAR_ONLY if v != drop]
        ) is False


def test_mega_variants_registered_per_stock():
    for tag in (SCREENER_MEGA_MULTIDAY_NEAR, SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR):
        assert tag in SCREENER_TAGS
        assert tag in reg.PER_STOCK_TAGS
        assert reg.family_of(tag) == "screener"


# --------------------------------------------------------------------------- #
# PULLBACK_MOMENTUM_LEADER 검색식 = 급등일-되돌림 눌림 대장주((T1/T2/T3) ∧ RS_LEADER)
# --------------------------------------------------------------------------- #
def test_pullback_momentum_leader_each_tier_matches_with_rs():
    # 어느 tier(T1/T2/T3)든 대장주(RS_LEADER)와 함께면 매칭.
    for tier in (MPL_T1_DETECTED, MPL_T2_DETECTED, MPL_T3_DETECTED):
        assert matches_pullback_momentum_leader([tier, TAG_RS_LEADER]) is True
        assert compute_screener_cohorts([tier, TAG_RS_LEADER]) == [SCREENER_PULLBACK_MOMENTUM_LEADER]


def test_pullback_momentum_leader_requires_rs_leader():
    # tier 만 있고 RS_LEADER 없으면 불매칭(대장주 게이트).
    assert matches_pullback_momentum_leader([MPL_T1_DETECTED]) is False
    assert matches_pullback_momentum_leader([MPL_T2_DETECTED]) is False
    assert compute_screener_cohorts([MPL_T3_DETECTED]) == []


def test_pullback_momentum_leader_requires_a_tier():
    # RS_LEADER 만 있고 tier 없으면 불매칭(눌림 setup 게이트).
    assert matches_pullback_momentum_leader([TAG_RS_LEADER]) is False
    assert matches_pullback_momentum_leader([]) is False


def test_pullback_momentum_leader_wiring_end_to_end():
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=[MPL_T2_DETECTED, TAG_RS_LEADER], key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    assert SCREENER_PULLBACK_MOMENTUM_LEADER in r.engine_votes


def test_pullback_momentum_leader_registered_per_stock():
    assert SCREENER_PULLBACK_MOMENTUM_LEADER in SCREENER_TAGS
    assert SCREENER_PULLBACK_MOMENTUM_LEADER in reg.PER_STOCK_TAGS
    assert reg.family_of(SCREENER_PULLBACK_MOMENTUM_LEADER) == "screener"
