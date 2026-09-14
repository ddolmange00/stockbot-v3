"""급등일-되돌림 눌림 디텍터(momentum_pullback) + 어댑터 테스트 (S3-SL5·donsan 3-tier).

디텍터 분기표: honest-None(봉 부족·손상) · 급등일 앵커 탐색(등락률/거래대금/거래량 게이트) · 3-tier
버킷 경계(T1 8~15%·T2 15~30%·T3 33~55%·갭/범위밖=0) · 첫 투매 v0(T1 전용·2차 조정 무효화) ·
look-ahead(완료봉·결정론) · param 검증. 어댑터: NOT_EVALUATED/EVALUATED_FALSE 정직상태 + tier 태그 +
key_levels(mpl_surge_low·지지 이평) + family={}·어댑터 stamp 폐기(allowed_playbooks=[]·SL1b).
진입권한(SL5 후속): T1/T2 tier 태그는 랭커가 catalog grant-trigger 로 SWING_PULLBACK_BUY 를 재구성
부여(표준 grant 경로·entry_strategy=SUPPORT_WAIT) · T3 은 grant 제외(CRR 반전확인 게이트 경유).
"""
from __future__ import annotations

import types

import pytest

from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.route.specialist_runner import _ENGINES, run_specialist
from stockbot.strategies.signals.specialists.momentum_pullback import (
    MPL_SURGE_DAY,
    MPL_T1_DETECTED,
    MPL_T2_DETECTED,
    MPL_T3_DETECTED,
    MomentumPullbackParams,
    detect_momentum_pullback,
)

_SURGE = 120.0     # 급등봉 종가/고가(+20% from 100)
_PRIOR = 100.0     # 급등 직전 종가


def _bar(close, *, high=None, low=None, open_=None, volume=1000.0):
    o = open_ if open_ is not None else close
    h = high if high is not None else max(o, close) * 1.002
    lo = low if low is not None else min(o, close) * 0.998
    return types.SimpleNamespace(date="d", open=o, high=h, low=lo, close=close, volume=volume)


def _seq(start, end, n):
    """start(제외) → end(포함) 선형 종가 경로 n봉(하강/상승 공용)."""
    step = (end - start) / n
    return [_bar(start + step * (i + 1)) for i in range(n)]


def _scenario(final_close, *, base_n=45, decline_n=5, bounce=False):
    """base 평탄 → 급등봉(+20%·거래대금/거래량 게이트 충족) → 되돌림(clean 또는 bounce=2차 조정)."""
    bars = [_bar(_PRIOR) for _ in range(base_n)]
    bars.append(_bar(_SURGE, open_=_PRIOR, high=_SURGE, low=_PRIOR, volume=1.0e8))
    if bounce:
        bars += _seq(_SURGE, _SURGE * 0.87, 4)          # 1차 dip → ~104
        bars += _seq(_SURGE * 0.87, _SURGE * 0.97, 4)   # 반등 → ~116(급등고점 미달·swing-H 형성)
        bars += _seq(_SURGE * 0.97, final_close, 4)     # 2차 dip → final
    else:
        bars += _seq(_SURGE, final_close, decline_n)
    return bars


# --------------------------------------------------------------------------- #
# honest-None
# --------------------------------------------------------------------------- #
def test_too_few_bars_none():
    assert detect_momentum_pullback([_bar(100.0) for _ in range(39)]) is None   # < min_bars 40


def test_corrupt_bar_none():
    bars = _scenario(108.0)
    bars[-1] = types.SimpleNamespace(date="x", open=1, high=1, low=9, close=1, volume=1)  # high<low
    assert detect_momentum_pullback(bars) is None


# --------------------------------------------------------------------------- #
# 급등일 앵커 탐색 (등락률/거래대금/거래량 게이트)
# --------------------------------------------------------------------------- #
def test_no_surge_day_tier0():
    r = detect_momentum_pullback([_bar(100.0) for _ in range(50)])   # 평탄·급등 없음
    assert r is not None
    assert r.surge_idx == -1 and r.tier == 0 and r.is_pullback is False
    assert "no_surge_day" in r.reasons


def test_surge_requires_money_floor():
    # +20% 급등이나 거래대금 미달(volume 낮음) → 앵커 아님.
    bars = [_bar(_PRIOR) for _ in range(45)]
    bars.append(_bar(_SURGE, open_=_PRIOR, high=_SURGE, low=_PRIOR, volume=1000.0))  # money=120*1000≪1e10
    bars += _seq(_SURGE, 108.0, 5)
    r = detect_momentum_pullback(bars)
    assert r is not None and r.surge_idx == -1 and r.tier == 0


def test_surge_requires_volume_mult():
    # 거래대금은 충족하나 volume/avg 배수 미달(baseline 이 이미 높음) → 앵커 아님.
    bars = [_bar(_PRIOR, volume=1.0e8) for _ in range(45)]        # baseline volume 높음
    bars.append(_bar(_SURGE, open_=_PRIOR, high=_SURGE, low=_PRIOR, volume=1.0e8))  # mult=1.0<5
    bars += _seq(_SURGE, 108.0, 5)
    r = detect_momentum_pullback(bars)
    assert r is not None and r.surge_idx == -1


def test_anchor_facts_surge_high_low():
    r = detect_momentum_pullback(_scenario(108.0))
    assert r is not None and r.surge_idx >= 0
    assert r.surge_high == pytest.approx(_SURGE)         # 앵커~현재 최고가 = 급등봉 고가
    assert r.surge_low == pytest.approx(_PRIOR)          # 급등봉 저가 = stop 후보


# --------------------------------------------------------------------------- #
# 3-tier 버킷 경계 (drawdown = (surge_high - close)/surge_high)
# --------------------------------------------------------------------------- #
def test_tier1_shallow_pullback():
    r = detect_momentum_pullback(_scenario(108.0))       # dd=10% → T1
    assert r.tier == 1 and r.is_pullback is True
    assert r.drawdown_pct == pytest.approx(10.0)


def test_tier2_medium_pullback():
    r = detect_momentum_pullback(_scenario(100.0))       # dd=16.7% → T2
    assert r.tier == 2 and r.is_pullback is True


def test_tier3_deep_pullback():
    r = detect_momentum_pullback(_scenario(72.0))        # dd=40% → T3
    assert r.tier == 3 and r.is_pullback is True


def test_below_t1_floor_is_tier0():
    r = detect_momentum_pullback(_scenario(113.0))       # dd=5.8% < 8% → 미해당
    assert r.tier == 0 and r.is_pullback is False and "not_in_tier_bucket" in r.reasons


def test_gap_between_t2_and_t3_is_tier0():
    r = detect_momentum_pullback(_scenario(82.8))        # dd=31% (30~33% 갭) → 미해당
    assert r.tier == 0 and r.is_pullback is False


def test_beyond_t3_ceiling_is_tier0():
    r = detect_momentum_pullback(_scenario(50.0))        # dd=58.3% > 55% → 미해당
    assert r.tier == 0 and r.is_pullback is False


def test_t1_t2_boundary_15pct_is_t2():
    # 정확히 15% 되돌림 = half-open [8%,15%) 경계 밖·[15%,30%) 포함 → T2(이중배정 방지).
    r = detect_momentum_pullback(_scenario(_SURGE * 0.85))   # dd=15.0%
    assert r.drawdown_pct == pytest.approx(15.0)
    assert r.tier == 2


# --------------------------------------------------------------------------- #
# 첫 투매 v0 (T1 전용) — 고점 재갱신(2차 조정)이면 T1 무효, T2/T3 는 유효
# --------------------------------------------------------------------------- #
def test_t1_first_capitulation_true_on_clean_decline():
    r = detect_momentum_pullback(_scenario(108.0))       # clean 단일 하강 → 첫 투매
    assert r.tier == 1 and r.first_capitulation is True and r.is_pullback is True


def test_t1_invalid_when_second_correction():
    # 급등고점 뒤 반등(확정 swing-H) 후 2차 조정 → 첫 투매 아님 → T1 무효(발화 0).
    r = detect_momentum_pullback(_scenario(108.0, bounce=True))   # dd=10% bucket 은 T1
    assert r.tier == 1 and r.first_capitulation is False
    assert r.is_pullback is False and "t1_not_first_capitulation" in r.reasons


def test_t2_valid_despite_second_correction():
    # 같은 2차-조정 구조라도 되돌림이 T2 버킷이면 유효(첫 투매 조건은 T1 전용).
    r = detect_momentum_pullback(_scenario(95.0, bounce=True))    # dd=20.8% → T2
    assert r.tier == 2 and r.is_pullback is True


# --------------------------------------------------------------------------- #
# look-ahead / 결정론
# --------------------------------------------------------------------------- #
def test_deterministic():
    assert detect_momentum_pullback(_scenario(108.0)) == detect_momentum_pullback(_scenario(108.0))


def test_only_completed_bars_no_forward_dependence():
    # 완료봉 판정은 미래봉과 무관: bars 로 얻은 tier 는 그 뒤에 새 봉을 붙여도 재계산 시 과거를 바꾸지 않는다
    # (디텍터는 항상 '현재 마지막 완료봉' 기준·caller 가 당일 미완봉 배제). tier 는 마지막 봉이 결정.
    base = _scenario(108.0)
    r1 = detect_momentum_pullback(base)
    assert r1.tier == 1
    # 새 완료봉(추가 하락)을 붙이면 마지막 봉이 바뀌어 tier 가 갱신되는 게 정상(과거 소급 아님).
    extended = base + _seq(108.0, 100.0, 3)
    r2 = detect_momentum_pullback(extended)
    assert r2.tier == 2   # dd 16.7% — 새 마지막 봉 기준(look-ahead 아님·인과적)


def test_param_validation():
    with pytest.raises(ValueError):
        MomentumPullbackParams(surge_pct=0.0)
    with pytest.raises(ValueError):
        MomentumPullbackParams(surge_lookback=0)
    with pytest.raises(ValueError):
        MomentumPullbackParams(t1_lo=0.2, t1_hi=0.1)         # lo>=hi
    with pytest.raises(ValueError):
        MomentumPullbackParams(t1_hi=0.20, t2_lo=0.15)       # overlap(t1_hi>t2_lo)
    MomentumPullbackParams(surge_pct=0.10)                    # 유효


# --------------------------------------------------------------------------- #
# 어댑터 — detector → adapter → SpecialistVote (real detector, no mock)
# --------------------------------------------------------------------------- #
def _classified(history):
    bar = BarData(symbol="X", trading_date="20240614", open=100.0, high=101.0, low=99.0,
                  close=100.0, volume=1000, market_cap_krw=2e11, avg_volume_20=1000.0,
                  atr_14=2.0, rvol=8.0)
    scout = ScoutResult(symbol="X", bar=bar, scout_score=50.0, rvol_score=50.0,
                        level_proximity_score=50.0)
    return ClassifiedCandidate(scout=scout, candidate_types=["SWING_PULLBACK"],
                               completed_daily_history=history)


def test_adapter_registered():
    assert "momentum_pullback_engine" in _ENGINES


def test_adapter_no_history_not_evaluated():
    v = run_specialist("momentum_pullback_engine", _classified(None))
    assert v.votes == ["MPL_NOT_EVALUATED:NO_DAILY_HISTORY"]
    assert v.family_scores == {}


def test_adapter_short_history_not_evaluated():
    v = run_specialist("momentum_pullback_engine", _classified([_bar(100.0) for _ in range(20)]))
    assert v.votes == ["MPL_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY"]


def test_adapter_no_surge_evaluated_false():
    v = run_specialist("momentum_pullback_engine", _classified([_bar(100.0) for _ in range(50)]))
    assert v.votes == ["MPL_EVALUATED_FALSE"]
    assert v.family_scores == {} and v.allowed_playbooks == []


def test_adapter_tier1_emits_tag_and_levels():
    v = run_specialist("momentum_pullback_engine", _classified(_scenario(108.0)))
    assert MPL_T1_DETECTED in v.votes
    assert MPL_SURGE_DAY in v.votes                       # 참고 provenance 동반
    assert v.key_levels["mpl_surge_low"] == pytest.approx(_PRIOR)   # stop 후보
    assert "support" in v.key_levels                      # tier 지지 이평(SMA5)
    assert v.family_scores == {} and v.allowed_playbooks == []   # trade-inert·부여 0


def test_adapter_tier3_no_ma_support_only_surge_low():
    v = run_specialist("momentum_pullback_engine", _classified(_scenario(72.0)))
    assert MPL_T3_DETECTED in v.votes
    assert "mpl_surge_low" in v.key_levels
    assert "support" not in v.key_levels                  # T3 깊음 → MA 무앵커


def test_adapter_surge_but_no_tier_emits_surge_day_only():
    # 급등일은 있으나 되돌림 미해당(<8%) → tier 태그 없이 MPL_SURGE_DAY 만(EVALUATED_FALSE 아님).
    v = run_specialist("momentum_pullback_engine", _classified(_scenario(113.0)))
    assert v.votes == [MPL_SURGE_DAY]
    assert not any(t in v.votes for t in (MPL_T1_DETECTED, MPL_T2_DETECTED, MPL_T3_DETECTED))


# --------------------------------------------------------------------------- #
# 진입권한 부여 end-to-end (SL5 후속): T1/T2 = SWING_PULLBACK_BUY 표준 grant 경로 · T3 = grant 0
# 랭커 실경로 primitive 조합 (candidate_ranker._merge_specialist_votes:487 matrix_granted_playbooks
# · :606-609 derive_scan_strategy/resolve_entry_strategy) — 어댑터 stamp 폐기(SL1b) 후의 실 부여 경로.
# --------------------------------------------------------------------------- #
@pytest.mark.parametrize("tag", [MPL_T1_DETECTED, MPL_T2_DETECTED])
def test_mpl_t1_t2_grant_swing_pullback_buy_and_support_wait_entry(tag):
    """MPL_T1/T2_DETECTED 태그 후보는 랭커 재구성으로 SWING_PULLBACK_BUY 진입권한을 부여받고(스캔→진입
    매트릭스 identity 행), 2차 라벨 entry_strategy=SUPPORT_WAIT(눌림 지지 대기)이다. 표준 grant 경로
    (prior-first·shadow 가동)."""
    from stockbot.strategies.labels import derive_scan_strategy
    from stockbot.strategies.matrix import granted_playbooks, resolve_entry_strategy
    from stockbot.strategies.ranking.candidate_ranker import _reconstruct_vote_grants

    grants = _reconstruct_vote_grants([tag])
    assert grants == ["SWING_PULLBACK_BUY"]
    # 랭커가 재구성 playbook 을 매트릭스 identity 로 라우팅 → allowed_playbooks(부여 유일 지점)
    allowed = [g for p in grants for g in granted_playbooks(p)]
    assert allowed == ["SWING_PULLBACK_BUY"]
    # 1차 스캔 전략 = SWING_PULLBACK_BUY(specialist DETECTED 대표) → 2차 진입 라벨 = SUPPORT_WAIT
    scan_strategy, _ = derive_scan_strategy([tag], [])
    assert scan_strategy == "SWING_PULLBACK_BUY"
    assert resolve_entry_strategy(scan_strategy) == "SUPPORT_WAIT"


def test_mpl_t3_alone_grants_nothing_via_crr_gate():
    """MPL_T3_DETECTED(33~55% 통발) 단독으로는 진입권한 부여 0 — falling-knife 방어. 진입권한은 별도 grant
    가 아니라 기존 CRR 반전확인 게이트(crr_engine 형상 ∧ 질 필터 → 랭커 cross-vote _tag_value_pullback_buy
    → VALUE_PULLBACK_BUY) 경유(문서화·D3-7). T3 태그는 grant-trigger 아님 → 스캔 전략도 미도출."""
    from stockbot.strategies.labels import derive_scan_strategy
    from stockbot.strategies.ranking.candidate_ranker import _reconstruct_vote_grants

    assert _reconstruct_vote_grants([MPL_T3_DETECTED]) == []
    # T3 는 _TAG_TO_PLAYBOOK 역인덱스에 없고 candidate_type 부재 → scan_strategy None(조용한 차단 아님)
    scan_strategy, strategies = derive_scan_strategy([MPL_T3_DETECTED], [])
    assert scan_strategy is None and strategies == ()
