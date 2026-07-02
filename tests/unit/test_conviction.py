"""flow/13 S00 P2-1 — graded conviction 결정론 5축 점수 분기표 (원칙 H).

축: confluence / rvol / trend / extension / regime. 부재=0점(honest-absent)·등급 경계
(A>=3 / B 1~2 / C<=0)·배수 단조(A>=B>=C)·전략별 오버라이드·params 검증.
"""
from __future__ import annotations

import pytest

from engine.entry.conviction import ConvictionParams, grade_entry
from engine.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)


def _cand(
    *,
    playbook: str = "INTRADAY_ORB",
    support_zone_count: int | None = None,
    engine_votes: tuple = (),
) -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(
            orb_high=72000.0, support=70000.0, resistance=80000.0,
            support_zone_lo=69500.0 if support_zone_count else None,
            support_zone_hi=70000.0 if support_zone_count else None,
            support_zone_count=support_zone_count,
        ),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=engine_votes,
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def _grade(cand=None, **kw):
    defaults = {
        "entry_price": 72000.0,
        "trigger_level": None,
        "rvol_band": None,
        "kospi_regime_state": None,
    }
    defaults.update(kw)
    return grade_entry(cand or _cand(), **defaults)


# ----------------------------------------------------------------- 부재 = 0점 (honest-absent)
def test_all_signals_absent_scores_zero_grade_c():
    g = _grade()
    assert g.score == 0 and g.grade == "C" and g.risk_multiplier == 0.5
    assert g.inputs == {"confluence": 0, "rvol": 0, "trend": 0, "extension": 0, "regime": 0}


# ----------------------------------------------------------------- 축별 분기
def test_confluence_axis():
    assert _grade(_cand(support_zone_count=2)).inputs["confluence"] == 1
    assert _grade(_cand(support_zone_count=1)).inputs["confluence"] == 0
    assert _grade(_cand(support_zone_count=None)).inputs["confluence"] == 0


def test_rvol_axis():
    assert _grade(rvol_band="rvol_confirmed").inputs["rvol"] == 1
    assert _grade(rvol_band="rvol_soft_zone").inputs["rvol"] == 0
    assert _grade(rvol_band=None).inputs["rvol"] == 0


def test_trend_axis():
    assert _grade(_cand(engine_votes=("STOCK_TREND_UPTREND",))).inputs["trend"] == 1
    assert _grade(_cand(engine_votes=("STOCK_TREND_DOWNTREND",))).inputs["trend"] == -1
    assert _grade(_cand(engine_votes=("STOCK_TREND_SIDEWAYS",))).inputs["trend"] == 0
    assert _grade(_cand(engine_votes=())).inputs["trend"] == 0


def test_extension_axis():
    # 트리거 72000: 진입 72500 = +0.69% <= 1% → +1 · 74500 = +3.47% > 2.5% → -1 · 중간 = 0
    assert _grade(entry_price=72500.0, trigger_level=72000.0).inputs["extension"] == 1
    assert _grade(entry_price=74500.0, trigger_level=72000.0).inputs["extension"] == -1
    assert _grade(entry_price=73200.0, trigger_level=72000.0).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=None).inputs["extension"] == 0
    assert _grade(entry_price=72500.0, trigger_level=0.0).inputs["extension"] == 0


def test_regime_axis_breakout_and_pullback():
    # BREAKOUT(S01 ORB): bull +1 / bear -1 / sideways 0
    assert _grade(kospi_regime_state="bull").inputs["regime"] == 1
    assert _grade(kospi_regime_state="bear").inputs["regime"] == -1
    assert _grade(kospi_regime_state="sideways").inputs["regime"] == 0
    # PULLBACK(S03): bear +1 (research 04 — BEAR에서 평균회귀 상대 가산)
    pull = _cand(playbook="SWING_PULLBACK_BUY")
    assert _grade(pull, kospi_regime_state="bear").inputs["regime"] == 1
    assert _grade(pull, kospi_regime_state="bull").inputs["regime"] == 0
    # RECLAIM(S02): 문헌 근거 부재 → 항상 0 (정직)
    rec = _cand(playbook="INTRADAY_VWAP_RECLAIM")
    assert _grade(rec, kospi_regime_state="bull").inputs["regime"] == 0
    assert _grade(rec, kospi_regime_state="bear").inputs["regime"] == 0


# ----------------------------------------------------------------- 등급 경계·배수
def test_grade_boundaries_and_multipliers():
    # 5축 만점 시나리오: confluence+rvol+trend+extension+regime(bull x BREAKOUT) = 5 → A
    full = grade_entry(
        _cand(support_zone_count=3, engine_votes=("STOCK_TREND_UPTREND",)),
        entry_price=72100.0, trigger_level=72000.0,
        rvol_band="rvol_confirmed", kospi_regime_state="bull",
    )
    assert full.score == 5 and full.grade == "A" and full.risk_multiplier == 1.5
    # 정확히 3점 = A 경계
    three = grade_entry(
        _cand(support_zone_count=2, engine_votes=("STOCK_TREND_UPTREND",)),
        entry_price=72100.0, trigger_level=72000.0,
        rvol_band=None, kospi_regime_state=None,
    )
    assert three.score == 3 and three.grade == "A"
    # 1점 = B 경계
    one = _grade(rvol_band="rvol_confirmed")
    assert one.score == 1 and one.grade == "B" and one.risk_multiplier == 1.0
    # 음수 = C (downtrend + 추격)
    neg = grade_entry(
        _cand(engine_votes=("STOCK_TREND_DOWNTREND",)),
        entry_price=74500.0, trigger_level=72000.0,
        rvol_band=None, kospi_regime_state="bear",
    )
    assert neg.score == -3 and neg.grade == "C" and neg.risk_multiplier == 0.5


def test_params_validation():
    with pytest.raises(ValueError):
        ConvictionParams(grade_a_min=1, grade_b_min=1)  # a <= b
    with pytest.raises(ValueError):
        ConvictionParams(risk_mult_a=0.5, risk_mult_b=1.0)  # 단조 역전
    with pytest.raises(ValueError):
        ConvictionParams(risk_mult_c=0.0)  # 0 배수 = 사실상 차단(등급=사이즈 tier 원칙 위반)
    with pytest.raises(ValueError):
        ConvictionParams(extension_bonus_max_pct=3.0, extension_penalty_min_pct=2.0)


def test_env_tunable_thresholds():
    p = ConvictionParams(grade_a_min=2, grade_b_min=1, risk_mult_a=2.0)
    g = grade_entry(
        _cand(support_zone_count=2, engine_votes=("STOCK_TREND_UPTREND",)),
        entry_price=72000.0, trigger_level=None,
        rvol_band=None, kospi_regime_state=None, params=p,
    )
    assert g.score == 2 and g.grade == "A" and g.risk_multiplier == 2.0
