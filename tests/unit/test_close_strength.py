"""종가 강도 soft 신호 + always-run 엔진 테스트 (SCAN-9 일부).

불변식: ①종가 레인지 위치 정확 ②강/약/확장 임계 ③레인지/ATR 없으면 None(honest, 날조 금지)
④엔진은 family_scores 비움(측정후가중)·engine_votes 태그만 ⑤NA는 "약함" 아님. 순수.
"""
from __future__ import annotations

from stockbot.shared.contracts.scanner_models import BarData, ClassifiedCandidate, ScoutResult
from stockbot.strategies.signals.flow_signals.close_strength import (
    CloseStrengthParams,
    compute_close_strength,
)
from stockbot.strategies.signals.route.specialist_runner import run_specialist


def _bar(open_=100.0, high=110.0, low=100.0, close=109.0, atr=5.0) -> BarData:
    return BarData(
        symbol="X", trading_date="2026-06-04", open=open_, high=high, low=low,
        close=close, volume=100000, market_cap_krw=1e12, avg_volume_20=80000.0,
        atr_14=atr, rvol=1.25,
    )


# --------------------------------------------------------------------------- #
# 순수 신호
# --------------------------------------------------------------------------- #

def test_close_at_high_is_strong():
    sig = compute_close_strength(_bar(low=100.0, high=110.0, close=110.0))
    assert sig is not None
    assert sig.close_range_position == 1.0
    assert sig.is_strong_close is True
    assert sig.is_weak_close is False


def test_close_at_low_is_weak():
    sig = compute_close_strength(_bar(low=100.0, high=110.0, close=100.0))
    assert sig is not None
    assert sig.close_range_position == 0.0
    assert sig.is_weak_close is True
    assert sig.is_strong_close is False


def test_range_position_midpoint():
    sig = compute_close_strength(_bar(low=100.0, high=110.0, close=105.0))
    assert sig is not None
    assert sig.close_range_position == 0.5
    assert not sig.is_strong_close and not sig.is_weak_close


def test_range_expansion_flag():
    # 레인지 10, ATR 5 → expansion 2.0 ≥ 1.5 → 확장.
    sig = compute_close_strength(_bar(low=100.0, high=110.0, close=108.0, atr=5.0))
    assert sig is not None and sig.range_expansion_atr == 2.0
    assert sig.is_range_expansion is True
    # 레인지 4, ATR 5 → expansion 0.8 < 1.5 → 비확장.
    sig2 = compute_close_strength(_bar(low=100.0, high=104.0, close=103.0, atr=5.0))
    assert sig2 is not None and sig2.is_range_expansion is False


def test_no_range_returns_none():
    # high==low(무거래/상한가 단일가) → 레인지 0 → None(날조 금지).
    assert compute_close_strength(_bar(low=100.0, high=100.0, close=100.0)) is None


def test_nonpositive_atr_returns_none():
    assert compute_close_strength(_bar(atr=0.0)) is None


def test_custom_threshold():
    p = CloseStrengthParams(strong_close_pos=0.95)
    # pos 0.9 < 0.95 → 강함 아님.
    sig = compute_close_strength(_bar(low=100.0, high=110.0, close=109.0), p)
    assert sig is not None and sig.is_strong_close is False


def test_close_outside_range_returns_none():
    # 완료봉 불변식 위반(close>high) → clamp로 강한마감 날조 안 함, None(honest).
    assert compute_close_strength(_bar(low=100.0, high=110.0, close=115.0)) is None
    assert compute_close_strength(_bar(low=100.0, high=110.0, close=95.0)) is None


def test_non_finite_and_bool_inputs_return_none():
    assert compute_close_strength(_bar(high=float("nan"))) is None
    assert compute_close_strength(_bar(high=float("inf"))) is None
    # bool은 int 하위타입이라 가격 오인 위험 → 거부.
    assert compute_close_strength(_bar(close=True)) is None


# --------------------------------------------------------------------------- #
# always-run 엔진 (측정후가중: family_scores 비움)
# --------------------------------------------------------------------------- #

def _classified(bar: BarData) -> ClassifiedCandidate:
    scout = ScoutResult(symbol=bar.symbol, bar=bar, scout_score=50.0,
                        rvol_score=50.0, level_proximity_score=50.0)
    return ClassifiedCandidate(scout=scout, candidate_types=["INTRADAY_MOMENTUM"])


def test_engine_strong_close_tags_no_score():
    vote = run_specialist("close_strength_engine", _classified(_bar(low=100, high=110, close=110)))
    assert vote.family_scores == {}            # 측정후가중 — 점수 날조 안 함
    assert "CLOSE_STRONG" in vote.votes
    assert vote.activation_conditions == []    # activation은 다른 정책 소관
    assert vote.allowed_playbooks == []


def test_engine_na_is_not_weak():
    # 레인지 없음 → CLOSE_STRENGTH_NA(평가불가), CLOSE_WEAK로 둔갑 금지.
    vote = run_specialist("close_strength_engine", _classified(_bar(low=100, high=100, close=100)))
    assert vote.votes == ["CLOSE_STRENGTH_NA"]
    assert "CLOSE_WEAK" not in vote.votes
    assert vote.family_scores == {}
