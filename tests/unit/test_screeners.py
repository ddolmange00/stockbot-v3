"""A-발굴 명명 검색식(screeners.py) — 순수 판정 + drift-guard + 실배선(engine_votes 관통).

SWING_QUALITY 검색식 = 6개 기존 이진 태그 AND. 매칭 시 SCREENER_SWING_QUALITY cohort 태그 부착
(family={}·측정축·랭킹/진입 무영향). measure-then-weight(원칙 G): 부착만·봇은 이것만으론 진입 안 함.
"""
from __future__ import annotations

from pathlib import Path

import stockbot.learning.measurement.reject_tracker.signal_unit_registry as reg
from stockbot.market_data.market_context.theme_cluster import (
    THEME_CLUSTER_MEMBER,
    THEME_LEADER_CANDIDATE,
)
from stockbot.markets.kr.signals.limit_up import LIMIT_UP_FAR, LIMIT_UP_MID, LIMIT_UP_NEAR
from stockbot.shared.contracts.scanner_models import (
    BarData,
    ClassifiedCandidate,
    ScoredCandidate,
    ScoutResult,
    SpecialistVote,
)
from stockbot.strategies.ranking import screeners
from stockbot.strategies.ranking.candidate_ranker import rank
from stockbot.strategies.ranking.screeners import (
    SCREENER_CLOSE_BET_WHIPLASH,
    SCREENER_DAY_SCALP_VOLATILITY,
    SCREENER_LIMIT_UP_IMMINENT,
    SCREENER_MEGA_MULTIDAY,
    SCREENER_MEGA_MULTIDAY_NEAR,
    SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR,
    SCREENER_PULLBACK_MOMENTUM_LEADER,
    SCREENER_SEPA_STAGE2,
    SCREENER_SWING_QUALITY,
    SCREENER_TAGS,
    SCREENER_THEME_LEADER,
    ScreenerContext,
    ScreenerThresholds,
    compute_screener_cohorts,
    matches_close_bet_whiplash,
    matches_day_scalp_volatility,
    matches_limit_up_imminent,
    matches_mega_multiday,
    matches_mega_multiday_near,
    matches_mega_multiday_template_near,
    matches_pullback_momentum_leader,
    matches_sepa_stage2,
    matches_swing_quality,
    matches_theme_leader,
)
from stockbot.strategies.signals.enrich.fundamentals import TAG_FUND_QUALITY_STRONG
from stockbot.strategies.signals.enrich.momentum import TAG_RS_LEADER
from stockbot.strategies.signals.specialists.momentum_pullback import (
    MPL_T1_DETECTED,
    MPL_T2_DETECTED,
    MPL_T3_DETECTED,
)
from stockbot.strategies.signals.specialists.reversal_confirmation import TAG_REVERSAL_CONFIRMED
from stockbot.strategies.signals.specialists.trend_state import TrendState
from stockbot.strategies.signals.specialists.trend_template import (
    TREND_TEMPLATE_NEAR,
    TREND_TEMPLATE_PASS,
)
from stockbot.structure.producers.overhead_supply import (
    OVERHEAD_SUPPLY_CLEAR,
    OVERHEAD_SUPPLY_LIGHT,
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
    import stockbot.strategies.signals.specialists.adapters.cohort as cohort_src

    src = Path(cohort_src.__file__).read_text(encoding="utf-8")
    assert 'f"STOCK_TREND_{' in src, "cohort.py의 STOCK_TREND_ producer f-string이 사라짐(drift)"
    assert f"STOCK_TREND_{TrendState.UPTREND.value.upper()}" == screeners._TREND_UPTREND


def test_volume_dryup_literal_matches_registered_producer():
    # VOLUME_DRYUP는 signal_unit_registry.BREAKOUT_VOLUME_TAGS에 등재·adapter 소스 drift-guard됨 →
    # 그 튜플 멤버십으로 transitive 핀(rename 시 registry 테스트가 먼저 깨져 여기까지 stale 불가).
    assert screeners._VOLUME_DRYUP in reg.BREAKOUT_VOLUME_TAGS


def test_confluence_prefix_matches_producer_source():
    # producer = candidate_ranker._tag_confluence_cohorts: f"LEVEL_CONFLUENCE_{zone.count}".
    import stockbot.strategies.ranking.candidate_ranker as cr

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


# --------------------------------------------------------------------------- #
# A1-3: PULLBACK_MOMENTUM_LEADER 대장주 게이트 확장 (RS_LEADER OR THEME_LEADER_CANDIDATE)
# --------------------------------------------------------------------------- #
def test_mpl_theme_leader_satisfies_leader_gate_without_rs():
    # 테마 대장주(THEME_LEADER_CANDIDATE)만으로도 대장주 게이트 충족(RS 없이도 매칭 = 확장 방향).
    assert matches_pullback_momentum_leader([MPL_T1_DETECTED, THEME_LEADER_CANDIDATE]) is True
    assert compute_screener_cohorts([MPL_T2_DETECTED, THEME_LEADER_CANDIDATE]) == [
        SCREENER_PULLBACK_MOMENTUM_LEADER
    ]


def test_mpl_expansion_preserves_old_rs_only_matches():
    # 확장(RS ⊂ RSORtheme)이라 종전 RS-only 매칭 집합은 부분집합으로 보존(축소 0).
    for tier in (MPL_T1_DETECTED, MPL_T2_DETECTED, MPL_T3_DETECTED):
        assert matches_pullback_momentum_leader([tier, TAG_RS_LEADER]) is True


def test_mpl_neither_leader_axis_fails():
    # tier 만 있고 RS·theme 둘 다 없으면 불매칭(대장주 게이트).
    assert matches_pullback_momentum_leader([MPL_T1_DETECTED]) is False
    assert matches_pullback_momentum_leader([THEME_CLUSTER_MEMBER]) is False  # 멤버(비리더)는 대장주 아님


# --------------------------------------------------------------------------- #
# A1~A3: 숫자 게이트 검색식 (ScreenerContext) — 순수 판정
# --------------------------------------------------------------------------- #
_THR = ScreenerThresholds()


def _ctx(*, turnover=None, market_cap=1e12, rvol=8.0, atr_pct=0.05, thr=_THR,
         day_open=None, day_high=None, day_low=None, day_close=None, prev_low=None):
    return ScreenerContext(
        turnover_krw=turnover, market_cap_krw=market_cap, rvol=rvol, atr_pct=atr_pct,
        day_open=day_open, day_high=day_high, day_low=day_low, day_close=day_close,
        prev_low=prev_low, thresholds=thr,
    )


# ---- A1: SCREENER_THEME_LEADER ----
def test_theme_leader_full_match():
    ctx = _ctx(turnover=6e9)  # ≥ 50억
    assert matches_theme_leader([THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE], ctx) is True


def test_theme_leader_turnover_below_floor_fails():
    ctx = _ctx(turnover=1e9)  # < 50억
    assert matches_theme_leader([THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE], ctx) is False


def test_theme_leader_none_turnover_fails():
    ctx = _ctx(turnover=None)  # 산출 불가 = 불매칭(honest·날조 금지)
    assert matches_theme_leader([THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE], ctx) is False


def test_theme_leader_requires_member_and_leader():
    ctx = _ctx(turnover=6e9)
    assert matches_theme_leader([THEME_LEADER_CANDIDATE], ctx) is False       # 멤버 태그 없음
    assert matches_theme_leader([THEME_CLUSTER_MEMBER], ctx) is False         # 리더 아님(멤버만)


def test_theme_leader_excludes_limit_up_near():
    # 상한가 임박(NEAR)은 과열 추격이라 분리 측정 → 테마 대장주에서 제외.
    ctx = _ctx(turnover=6e9)
    votes = [THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE, LIMIT_UP_NEAR]
    assert matches_theme_leader(votes, ctx) is False


# ---- A2: SCREENER_DAY_SCALP_VOLATILITY ----
_DAY_SCALP_VOTES = ["CLOSE_STRONG"]


def test_day_scalp_full_match():
    ctx = _ctx(turnover=4e10, rvol=2.5, atr_pct=0.05)  # ≥300억·rvol≥2·atr%≥3%
    assert matches_day_scalp_volatility(_DAY_SCALP_VOTES, ctx) is True


def test_day_scalp_each_condition_fails():
    assert matches_day_scalp_volatility(_DAY_SCALP_VOTES, _ctx(turnover=4e10, rvol=1.9, atr_pct=0.05)) is False  # rvol<2
    assert matches_day_scalp_volatility(_DAY_SCALP_VOTES, _ctx(turnover=1e10, rvol=2.5, atr_pct=0.05)) is False  # turnover<300억
    assert matches_day_scalp_volatility(_DAY_SCALP_VOTES, _ctx(turnover=4e10, rvol=2.5, atr_pct=0.02)) is False  # atr%<3%
    assert matches_day_scalp_volatility(_DAY_SCALP_VOTES, _ctx(turnover=4e10, rvol=2.5, atr_pct=None)) is False  # atr% 산출불가
    assert matches_day_scalp_volatility([], _ctx(turnover=4e10, rvol=2.5, atr_pct=0.05)) is False               # CLOSE_STRONG 없음


# ---- A3: SCREENER_LIMIT_UP_IMMINENT ----
_LIMIT_UP_VOTES = ["VOLUME_MONEY_SURGE_DETECTED", "CLOSE_STRONG", OVERHEAD_SUPPLY_CLEAR, LIMIT_UP_NEAR]


def test_limit_up_imminent_full_match():
    ctx = _ctx(market_cap=1e12)  # ≤ 2조
    assert matches_limit_up_imminent(_LIMIT_UP_VOTES, ctx) is True


def test_limit_up_imminent_alt_tags_match():
    # OVERHEAD_LIGHT ↔ CLEAR, LIMIT_UP_MID ↔ NEAR (OR 게이트 대체 태그).
    alt = ["VOLUME_MONEY_SURGE_DETECTED", "CLOSE_STRONG", OVERHEAD_SUPPLY_LIGHT, LIMIT_UP_MID]
    assert matches_limit_up_imminent(alt, _ctx(market_cap=1e12)) is True


def test_limit_up_imminent_mcap_cap_fails():
    assert matches_limit_up_imminent(_LIMIT_UP_VOTES, _ctx(market_cap=3e12)) is False  # 시총 > 2조


def test_limit_up_imminent_each_gate_fails():
    # 각 태그 게이트 제거 시 불매칭.
    for drop in ("VOLUME_MONEY_SURGE_DETECTED", "CLOSE_STRONG"):
        assert matches_limit_up_imminent(
            [v for v in _LIMIT_UP_VOTES if v != drop], _ctx(market_cap=1e12)
        ) is False
    # 천장 비혼잡(CLEAR/LIGHT 둘 다 없음) / 상한 근접(NEAR/MID 둘 다 없음) 불충족.
    no_overhead = ["VOLUME_MONEY_SURGE_DETECTED", "CLOSE_STRONG", LIMIT_UP_NEAR]
    assert matches_limit_up_imminent(no_overhead, _ctx(market_cap=1e12)) is False
    no_limit = ["VOLUME_MONEY_SURGE_DETECTED", "CLOSE_STRONG", OVERHEAD_SUPPLY_CLEAR, LIMIT_UP_FAR]
    assert matches_limit_up_imminent(no_limit, _ctx(market_cap=1e12)) is False


# ---- B3: SCREENER_CLOSE_BET_WHIPLASH ----
def _whip_ctx(**over):
    # base(4조건 전부 충족): 갭다운 시가 95<전일저 100·중심선 100=(110+90)/2 아래 종가 105 회복·양봉 105>95·
    # 거래대금 6e9(≥50억 floor). over 로 한 조건씩 깨서 격리 검증.
    base = {
        "turnover": 6e9, "day_open": 95.0, "day_high": 110.0, "day_low": 90.0,
        "day_close": 105.0, "prev_low": 100.0,
    }
    base.update(over)
    return _ctx(**base)


def test_close_bet_whiplash_full_match():
    assert matches_close_bet_whiplash([], _whip_ctx()) is True


def test_close_bet_whiplash_ignores_votes():
    # 순수 OHLC 검색식 — 태그 조합과 무관(임의 votes 여도 판정 동일).
    assert matches_close_bet_whiplash(["ANYTHING", "CLOSE_STRONG"], _whip_ctx()) is True


def test_close_bet_whiplash_each_condition_fails():
    # ① 갭다운 아님(시가 ≥ 전일저) — 100 < 100 = False.
    assert matches_close_bet_whiplash([], _whip_ctx(day_open=100.0)) is False
    # ② 중심선 회복 아님(종가 ≤ 중심선 100) — 99 > 100 = False.
    assert matches_close_bet_whiplash([], _whip_ctx(day_close=99.0)) is False
    # ③ 양봉 아님(종가 ≤ 시가). 중심선(=91) 위 종가 93 유지하되 시가 95 아래 = 음봉.
    assert matches_close_bet_whiplash(
        [], _whip_ctx(day_open=95.0, day_high=96.0, day_low=88.0, day_close=93.0)
    ) is False
    # ④ 거래대금 floor 미달(<50억).
    assert matches_close_bet_whiplash([], _whip_ctx(turnover=1e9)) is False


def test_close_bet_whiplash_missing_fields_honest_skip():
    # 전일저가/당일 OHLC 결측(None) = 산출 불가 → 불매칭(honest·날조 금지).
    assert matches_close_bet_whiplash([], _whip_ctx(prev_low=None)) is False
    assert matches_close_bet_whiplash([], _whip_ctx(day_open=None)) is False
    assert matches_close_bet_whiplash([], _whip_ctx(day_close=None)) is False


def test_close_bet_whiplash_non_finite_or_nonpositive_skip():
    # 비유한/비양수 = 산출 불가 → 불매칭(A3 mcap 가드와 동형 방어).
    assert matches_close_bet_whiplash([], _whip_ctx(day_high=float("inf"))) is False
    assert matches_close_bet_whiplash([], _whip_ctx(day_low=float("nan"))) is False
    assert matches_close_bet_whiplash([], _whip_ctx(prev_low=0.0)) is False


def test_close_bet_whiplash_env_floor_applies():
    # env 로 turnover floor 를 100억으로 올리면 6e9(60억) 후보는 불매칭(floor 실반영).
    thr = ScreenerThresholds(close_bet_turnover_floor_krw=1e10)
    assert matches_close_bet_whiplash([], _whip_ctx(thr=thr)) is False
    # 기본(50억) prior 에선 매칭.
    assert matches_close_bet_whiplash([], _whip_ctx()) is True


# --------------------------------------------------------------------------- #
# compute_screener_cohorts — context 게이팅 (미주입 = 숫자 검색식 skip)
# --------------------------------------------------------------------------- #
def test_compute_context_none_skips_numeric_screeners():
    # 순수 태그만 있고 context 미주입 → 숫자 검색식(A1~A3)은 평가 안 함(기존 출력 무변경).
    votes = [THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE]
    assert compute_screener_cohorts(votes) == []  # context=None → THEME_LEADER 미평가


def test_compute_context_emits_numeric_screeners():
    votes = [THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE]
    cohorts = compute_screener_cohorts(votes, context=_ctx(turnover=6e9))
    assert cohorts == [SCREENER_THEME_LEADER]


def test_numeric_screeners_registered_per_stock():
    for tag in (SCREENER_THEME_LEADER, SCREENER_DAY_SCALP_VOLATILITY, SCREENER_LIMIT_UP_IMMINENT,
                SCREENER_CLOSE_BET_WHIPLASH):
        assert tag in SCREENER_TAGS
        assert tag in reg.PER_STOCK_TAGS
        assert reg.family_of(tag) == "screener"


def test_theme_membership_tags_registered_theme_family():
    for tag in (THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE):
        assert tag in reg.PER_STOCK_TAGS
        assert reg.family_of(tag) == "theme"


# --------------------------------------------------------------------------- #
# CLOSE_STRONG 리터럴 drift-guard (import 상수 없음 → producer 소스 핀)
# --------------------------------------------------------------------------- #
def test_close_strong_literal_matches_producer_source():
    import stockbot.strategies.signals.route.specialist_runner as sr

    src = Path(sr.__file__).read_text(encoding="utf-8")
    assert 'votes.append("CLOSE_STRONG")' in src, "close_strength_engine의 CLOSE_STRONG producer가 사라짐(drift)"
    assert screeners._CLOSE_STRONG == "CLOSE_STRONG"
    assert screeners._CLOSE_STRONG in screeners.LITERAL_GUARDED_TAGS


# --------------------------------------------------------------------------- #
# 실배선 — rank 가 bar 에서 ScreenerContext 를 구성해 숫자 검색식 태그를 실제로 붙이는가
# --------------------------------------------------------------------------- #
def _scored_bar(symbol, votes, *, turnover_krw=None, market_cap_krw=2e11, rvol=8.0, atr_14=2.0,
                open=100.0, high=101.0, low=99.0, close=100.0, prior_low=None):
    bar = BarData(
        symbol=symbol, trading_date="2026-06-01", open=open, high=high, low=low,
        close=close, volume=1000, market_cap_krw=market_cap_krw, avg_volume_20=1000.0,
        atr_14=atr_14, rvol=rvol, turnover_krw=turnover_krw, prior_low=prior_low,
    )
    scout = ScoutResult(symbol=symbol, bar=bar, scout_score=70.0, rvol_score=70.0,
                        level_proximity_score=70.0)
    classified = ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"])
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=list(votes), key_levels={},
        activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    return ScoredCandidate(classified=classified, specialist_votes=[vote])


def test_day_scalp_wiring_end_to_end():
    # turnover 4e10(≥300억)·rvol 8·atr14 4/close 100=4%(≥3%)·CLOSE_STRONG → SCREENER_DAY_SCALP_VOLATILITY.
    sc = _scored_bar("X", ["CLOSE_STRONG"], turnover_krw=4e10, rvol=8.0, atr_14=4.0)
    [r] = rank([sc])
    assert SCREENER_DAY_SCALP_VOLATILITY in r.engine_votes


def test_theme_leader_wiring_end_to_end():
    sc = _scored_bar("X", [THEME_CLUSTER_MEMBER, THEME_LEADER_CANDIDATE], turnover_krw=6e9)
    [r] = rank([sc])
    assert SCREENER_THEME_LEADER in r.engine_votes


def test_day_scalp_wiring_below_turnover_no_tag():
    # turnover 1e5(close*volume proxy)면 floor 미달 → 태그 없음(숫자 게이트 실작동 증명).
    sc = _scored_bar("X", ["CLOSE_STRONG"], turnover_krw=None, rvol=8.0, atr_14=4.0)
    [r] = rank([sc])
    assert SCREENER_DAY_SCALP_VOLATILITY not in r.engine_votes


def test_close_bet_whiplash_wiring_end_to_end():
    # 갭다운 시가 95<전일저 100·중심선 100 위 종가 105·양봉·turnover 6e9(≥50억) → 랭커가 bar OHLC/prev_low
    # 로 ScreenerContext 구성해 SCREENER_CLOSE_BET_WHIPLASH cohort 태그 부착(실배선 관통).
    sc = _scored_bar("X", [], open=95.0, high=110.0, low=90.0, close=105.0, prior_low=100.0,
                     turnover_krw=6e9)
    [r] = rank([sc])
    assert SCREENER_CLOSE_BET_WHIPLASH in r.engine_votes


def test_close_bet_whiplash_wiring_no_prior_low_no_tag():
    # 전일저가 미부착(prior_low=None)이면 산출 불가 → 태그 없음(honest-skip 실작동 증명).
    sc = _scored_bar("X", [], open=95.0, high=110.0, low=90.0, close=105.0, prior_low=None,
                     turnover_krw=6e9)
    [r] = rank([sc])
    assert SCREENER_CLOSE_BET_WHIPLASH not in r.engine_votes


# --------------------------------------------------------------------------- #
# 배치2(2026-07-12) — 수급·숏스퀴즈·PEAD·52주 신고가·섹터로테이션 (순수 태그 5종)
# --------------------------------------------------------------------------- #
from stockbot.strategies.ranking.screeners import (  # noqa: E402
    SCREENER_52W_HIGH_LEADER,
    SCREENER_EARNINGS_SURPRISE_DRIFT,
    SCREENER_SECTOR_ROTATION_LEADER,
    SCREENER_SHORT_SQUEEZE_SETUP,
    SCREENER_SUPPLY_LEADER,
    matches_52w_high_leader,
    matches_earnings_surprise_drift,
    matches_sector_rotation_leader,
    matches_short_squeeze_setup,
    matches_supply_leader,
)
from stockbot.strategies.signals.enrich.flow import (  # noqa: E402
    TAG_SHORT_COVER,
    TAG_SUPPLY_ACCEL,
    TAG_SUPPLY_STREAK,
)
from stockbot.strategies.signals.enrich.fundamentals import TAG_SUE_PREMIUM  # noqa: E402
from stockbot.strategies.signals.enrich.momentum import TAG_SECTOR_LEADING  # noqa: E402

_B2_52W = "MOMENTUM_52W_BREAKOUT_DETECTED"
_B2_UPTREND = "STOCK_TREND_UPTREND"
_B2_CLOSE_STRONG = "CLOSE_STRONG"
_B2_MONEY_SURGE = "VOLUME_MONEY_SURGE_DETECTED"


def test_supply_leader_streak_and_rs_matches():
    assert matches_supply_leader([TAG_SUPPLY_STREAK, TAG_RS_LEADER]) is True


def test_supply_leader_streak_and_accel_matches():
    # OR 대안: RS 리더 아니어도 수급 가속이면 매칭.
    assert matches_supply_leader([TAG_SUPPLY_STREAK, TAG_SUPPLY_ACCEL]) is True


def test_supply_leader_each_missing_fails():
    assert matches_supply_leader([TAG_SUPPLY_STREAK]) is False           # 리더/가속 없음
    assert matches_supply_leader([TAG_RS_LEADER, TAG_SUPPLY_ACCEL]) is False  # streak 없음(가속 단독 불충분)
    assert matches_supply_leader([]) is False


def test_short_squeeze_cover_and_strength_matches():
    assert matches_short_squeeze_setup([TAG_SHORT_COVER, _B2_CLOSE_STRONG]) is True
    assert matches_short_squeeze_setup([TAG_SHORT_COVER, _B2_MONEY_SURGE]) is True  # OR 대안


def test_short_squeeze_each_missing_fails():
    assert matches_short_squeeze_setup([TAG_SHORT_COVER]) is False        # 강세 확인 없음(연료만)
    assert matches_short_squeeze_setup([_B2_CLOSE_STRONG, _B2_MONEY_SURGE]) is False  # 연료 없음
    assert matches_short_squeeze_setup([]) is False


def test_earnings_drift_sue_and_direction_matches():
    assert matches_earnings_surprise_drift([TAG_SUE_PREMIUM, _B2_UPTREND]) is True
    assert matches_earnings_surprise_drift([TAG_SUE_PREMIUM, TAG_RS_LEADER]) is True  # OR 대안


def test_earnings_drift_each_missing_fails():
    assert matches_earnings_surprise_drift([TAG_SUE_PREMIUM]) is False    # 방향 확인 없음
    assert matches_earnings_surprise_drift([_B2_UPTREND, TAG_RS_LEADER]) is False  # SUE 없음
    # drift-down(음의 서프라이즈)은 프리미엄이 아님 → 불매칭.
    assert matches_earnings_surprise_drift(["SUE_EARNINGS_DRIFT_DOWN", _B2_UPTREND]) is False


def test_52w_high_leader_full_matches_and_overhead_or():
    assert matches_52w_high_leader([_B2_52W, TAG_RS_LEADER, OVERHEAD_SUPPLY_CLEAR]) is True
    assert matches_52w_high_leader([_B2_52W, TAG_RS_LEADER, OVERHEAD_SUPPLY_LIGHT]) is True  # OR 대안


def test_52w_high_leader_each_missing_fails():
    assert matches_52w_high_leader([_B2_52W, TAG_RS_LEADER]) is False      # 천장 태그 없음
    assert matches_52w_high_leader([_B2_52W, OVERHEAD_SUPPLY_CLEAR]) is False  # RS 없음
    assert matches_52w_high_leader([TAG_RS_LEADER, OVERHEAD_SUPPLY_CLEAR]) is False  # 신고가 없음
    # HEAVY(매물벽 혼잡)는 CLEAR/LIGHT 아님 → 불매칭.
    assert matches_52w_high_leader([_B2_52W, TAG_RS_LEADER, "OVERHEAD_SUPPLY_HEAVY"]) is False


def test_sector_rotation_leader_both_and():
    assert matches_sector_rotation_leader([TAG_SECTOR_LEADING, TAG_RS_LEADER]) is True
    assert matches_sector_rotation_leader([TAG_SECTOR_LEADING]) is False
    assert matches_sector_rotation_leader([TAG_RS_LEADER]) is False


def test_batch2_wiring_end_to_end():
    """랭커 경유 시 배치2 cohort 태그가 engine_votes 에 부착된다(순수 태그 경로 — context 불요)."""
    vote = SpecialistVote(
        engine_name="t", family_scores={},
        votes=[TAG_SUPPLY_STREAK, TAG_RS_LEADER, TAG_SECTOR_LEADING, TAG_SUE_PREMIUM, _B2_UPTREND],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    assert SCREENER_SUPPLY_LEADER in r.engine_votes
    assert SCREENER_SECTOR_ROTATION_LEADER in r.engine_votes
    assert SCREENER_EARNINGS_SURPRISE_DRIFT in r.engine_votes
    # 조건 불충족 검색식은 미부착(스퀴즈 연료·52W 신고가 태그 부재).
    assert SCREENER_SHORT_SQUEEZE_SETUP not in r.engine_votes
    assert SCREENER_52W_HIGH_LEADER not in r.engine_votes


def test_batch2_tags_registered_per_stock():
    for tag in (
        SCREENER_SUPPLY_LEADER, SCREENER_SHORT_SQUEEZE_SETUP, SCREENER_EARNINGS_SURPRISE_DRIFT,
        SCREENER_52W_HIGH_LEADER, SCREENER_SECTOR_ROTATION_LEADER,
    ):
        assert tag in SCREENER_TAGS
        assert tag in reg.PER_STOCK_TAGS
        assert reg.family_of(tag) == "screener"


# ─────────────────────────── 부정 영수증(DK-18 S7(b)) — 첫 사망 게이트 1개


def _receipts(votes, ctx=None) -> dict[str, str]:
    """{검색식 태그: 사망 게이트 이름} — 영수증 태그를 되풀어 읽기 쉽게 만든다."""
    out: dict[str, str] = {}
    for tag in screeners.compute_screener_cohorts(votes, context=ctx, death_receipts=True):
        if screeners.SCREENER_DEATH_INFIX in tag:
            scr, gate = tag.split(screeners.SCREENER_DEATH_INFIX, 1)
            out[scr] = gate
    return out


def test_gate_table_and_matches_functions_cannot_diverge():
    """``matches_*`` 는 게이트 테이블 파생이다 — 두 경로가 어긋나면 영수증이 거짓말이 된다.

    전 검색식 x 무작위 태그 부분집합에서 "전 게이트 통과 == matches_*()" 를 실제로 대조한다.
    """
    import itertools
    import random

    matcher = {
        screeners.SCREENER_SWING_QUALITY: matches_swing_quality,
        screeners.SCREENER_SEPA_STAGE2: matches_sepa_stage2,
        screeners.SCREENER_MEGA_MULTIDAY: matches_mega_multiday,
        screeners.SCREENER_MEGA_MULTIDAY_NEAR: matches_mega_multiday_near,
        screeners.SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR: matches_mega_multiday_template_near,
        screeners.SCREENER_PULLBACK_MOMENTUM_LEADER: matches_pullback_momentum_leader,
        SCREENER_SUPPLY_LEADER: matches_supply_leader,
        SCREENER_SHORT_SQUEEZE_SETUP: matches_short_squeeze_setup,
        SCREENER_EARNINGS_SURPRISE_DRIFT: matches_earnings_surprise_drift,
        SCREENER_52W_HIGH_LEADER: matches_52w_high_leader,
        SCREENER_SECTOR_ROTATION_LEADER: matches_sector_rotation_leader,
    }
    numeric = {
        SCREENER_THEME_LEADER: matches_theme_leader,
        SCREENER_DAY_SCALP_VOLATILITY: matches_day_scalp_volatility,
        SCREENER_LIMIT_UP_IMMINENT: matches_limit_up_imminent,
        SCREENER_CLOSE_BET_WHIPLASH: matches_close_bet_whiplash,
    }
    assert set(matcher) | set(numeric) == set(SCREENER_TAGS)   # 전수 커버(신규 검색식 누락 가드)

    pool = sorted({
        screeners._TREND_UPTREND, "LEVEL_CONFLUENCE_3", screeners._VOLUME_DRYUP,
        screeners._FUND_STRONG, screeners._REVERSAL_CONFIRMED, TAG_RS_LEADER,
        screeners._VCP, screeners._MOMENTUM_52W, screeners._VOLUME_MONEY_SURGE,
        screeners._CLOSE_STRONG, TREND_TEMPLATE_PASS, TREND_TEMPLATE_NEAR,
        LIMIT_UP_FAR, LIMIT_UP_MID, LIMIT_UP_NEAR, OVERHEAD_SUPPLY_CLEAR,
        OVERHEAD_SUPPLY_LIGHT, MPL_T1_DETECTED, MPL_T3_DETECTED, THEME_CLUSTER_MEMBER,
        THEME_LEADER_CANDIDATE, TAG_SUPPLY_STREAK, TAG_SUE_PREMIUM, TAG_SECTOR_LEADING,
    })
    rng = random.Random(7)
    ctx = _ctx(turnover=6e10, day_open=90.0, day_high=105.0, day_low=88.0,
               day_close=100.0, prev_low=95.0)
    cases = [frozenset(rng.sample(pool, k=rng.randint(0, len(pool)))) for _ in range(400)]
    cases += [frozenset(c) for c in itertools.combinations(pool, 2)][:200]
    for votes in cases:
        for spec in screeners._SPECS:
            fn = matcher.get(spec.tag) or numeric[spec.tag]
            expected = fn(votes) if spec.tag in matcher else fn(votes, ctx)
            failed = screeners._first_failed_gate(spec, votes, ctx)
            assert (failed is None) is expected, (spec.tag, sorted(votes), failed)


def test_death_receipt_names_the_first_failing_gate():
    """SWING_QUALITY 를 앞에서부터 하나씩 채우며 사망 지점이 앞으로 전진하는지 확인."""
    assert _receipts([])[SCREENER_SWING_QUALITY] == "TREND_UPTREND"
    v = [screeners._TREND_UPTREND]
    assert _receipts(v)[SCREENER_SWING_QUALITY] == "SUPPORT_CONFLUENCE"
    v.append("LEVEL_CONFLUENCE_2")
    assert _receipts(v)[SCREENER_SWING_QUALITY] == "VOLUME_DRYUP_PULLBACK"
    v.append(screeners._VOLUME_DRYUP)
    assert _receipts(v)[SCREENER_SWING_QUALITY] == "FUND_QUALITY_STRONG"
    v.append(TAG_FUND_QUALITY_STRONG)
    assert _receipts(v)[SCREENER_SWING_QUALITY] == "REVERSAL_CONFIRMED"
    v.append(TAG_REVERSAL_CONFIRMED)
    assert _receipts(v)[SCREENER_SWING_QUALITY] == "RS_LEADER"
    v.append(TAG_RS_LEADER)
    # 전 게이트 통과 → 영수증 없음, 매칭 태그가 대신 나온다.
    assert SCREENER_SWING_QUALITY not in _receipts(v)
    assert SCREENER_SWING_QUALITY in compute_screener_cohorts(v)


def test_death_receipt_reproduces_the_measured_rs_bottleneck():
    """RS 맵이 비면 RS 필수 검색식 4종이 전부 RS_LEADER 에서 죽는다(2026-09-03 실측 병목)."""
    votes = [
        TREND_TEMPLATE_PASS, screeners._VCP, screeners._VOLUME_DRYUP,
        OVERHEAD_SUPPLY_CLEAR, LIMIT_UP_FAR, screeners._MOMENTUM_52W,
    ]
    r = _receipts(votes)
    for tag in (
        SCREENER_SEPA_STAGE2, SCREENER_MEGA_MULTIDAY, SCREENER_MEGA_MULTIDAY_NEAR,
        SCREENER_MEGA_MULTIDAY_TEMPLATE_NEAR, SCREENER_52W_HIGH_LEADER,
    ):
        assert r[tag] == "RS_LEADER", tag
    # RS 만 켜지면 5종이 동시에 살아난다 = 병목이 하나였음을 영수증이 증명.
    assert not ({
        SCREENER_SEPA_STAGE2, SCREENER_MEGA_MULTIDAY, SCREENER_52W_HIGH_LEADER,
    } - set(compute_screener_cohorts([*votes, TAG_RS_LEADER])))


def test_death_receipts_are_capped_at_one_per_screener():
    """votes 폭증 방지: 영수증은 검색식당 최대 1개(= 상한 len(SCREENER_TAGS))."""
    ctx = _ctx(turnover=None)
    tags = screeners.compute_screener_cohorts([], context=ctx, death_receipts=True)
    receipts = [t for t in tags if screeners.SCREENER_DEATH_INFIX in t]
    assert len(receipts) == len(SCREENER_TAGS) == 15   # 전 검색식 미매칭 = 각 1개
    assert len(receipts) == len(set(receipts))
    assert all(t in screeners.SCREENER_DEATH_TAGS for t in receipts)


def test_death_receipts_are_opt_in_and_never_reorder_match_tags():
    """기본 호출(구 계약)은 매칭 태그만. 영수증 모드에서도 매칭 태그 목록·순서는 동일."""
    votes = [TAG_SUPPLY_STREAK, TAG_RS_LEADER, TAG_SECTOR_LEADING]
    base = compute_screener_cohorts(votes)
    assert all(screeners.SCREENER_DEATH_INFIX not in t for t in base)
    withr = compute_screener_cohorts(votes, death_receipts=True)
    assert withr[:len(base)] == base
    assert all(screeners.SCREENER_DEATH_INFIX in t for t in withr[len(base):])


def test_context_free_call_emits_no_receipt_for_numeric_screeners():
    """숫자 게이트 검색식은 context 없으면 **평가 자체가 불가** → 영수증도 없다(측정 불가 != 사망)."""
    r = _receipts([])
    assert SCREENER_THEME_LEADER not in r
    assert SCREENER_DAY_SCALP_VOLATILITY not in r
    assert SCREENER_LIMIT_UP_IMMINENT not in r
    assert SCREENER_CLOSE_BET_WHIPLASH not in r
    r2 = _receipts([], _ctx(turnover=1.0))
    assert r2[SCREENER_THEME_LEADER] == "THEME_CLUSTER_MEMBER"
    assert r2[SCREENER_DAY_SCALP_VOLATILITY] == "TURNOVER_FLOOR"   # rvol 8.0 은 통과·대금이 바닥
    assert _receipts([], _ctx(turnover=1e12, rvol=0.5))[SCREENER_DAY_SCALP_VOLATILITY] == "RVOL_MIN"
    assert r2[SCREENER_CLOSE_BET_WHIPLASH] == "OHLC_USABLE"   # OHLC 결측 = 산출 불가 게이트


def test_death_tag_vocabulary_is_finite_and_disjoint_from_screener_tags():
    """영수증 태그는 유한 고정 vocabulary 이고 SCREENER_TAGS 와 겹치지 않는다.

    겹치면 derive_scan_strategy 가 영수증을 1차 스캔 전략으로 뽑고 matrix/scenario_template
    드리프트 가드가 깨진다(미래 결합 차단·원칙 J).
    """
    assert len(screeners.SCREENER_DEATH_TAGS) == sum(
        len(spec.gates) for spec in screeners._SPECS
    )
    assert len(set(screeners.SCREENER_DEATH_TAGS)) == len(screeners.SCREENER_DEATH_TAGS)
    assert not set(screeners.SCREENER_DEATH_TAGS) & set(SCREENER_TAGS)
    for tag in screeners.SCREENER_DEATH_TAGS:
        assert tag.startswith("SCREENER_") and screeners.SCREENER_DEATH_INFIX in tag


def test_ranker_attaches_death_receipts_to_engine_votes():
    """실배선: 랭커 경유 후보의 engine_votes 에 영수증이 실제로 실린다."""
    vote = SpecialistVote(
        engine_name="t", family_scores={}, votes=[TAG_SUPPLY_STREAK],
        key_levels={}, activation_conditions=[], risk_flags=[], allowed_playbooks=[],
    )
    [r] = rank([_scored("X", 70.0, [vote])])
    receipts = [t for t in r.engine_votes if screeners.SCREENER_DEATH_INFIX in t]
    assert len(receipts) == len(SCREENER_TAGS)
    assert screeners.screener_death_tag(SCREENER_SUPPLY_LEADER, "RS_LEADER_OR_SUPPLY_ACCEL") in (
        r.engine_votes
    )
    # 영수증은 1차 스캔 전략 라벨을 오염시키지 않는다.
    assert all(screeners.SCREENER_DEATH_INFIX not in (s or "") for s in r.scan_strategies)
    assert screeners.SCREENER_DEATH_INFIX not in (r.scan_strategy or "")
