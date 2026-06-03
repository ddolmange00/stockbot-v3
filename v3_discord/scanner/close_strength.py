"""종가 강도 soft 신호 (SCAN-9 일부 — "그날 잘나갔던 종목").

대표님 목표 "장마감: 그날 잘나갔던 종목 / 다음날 주목할 종목"의 핵심 1차 신호. 강하게 마감한
종목(종가가 당일 레인지 상단 + 레인지 확장)은 익일 follow-through 경향(close-strength /
intraday range expansion). CLOSE_REVIEW profile의 1차 재료지만 PREMARKET_DAILY(어제 강한
마감=금일 모멘텀)에도 의미 → universal always-run.

**측정후가중 불변(skill ⑤)**: 신규 신호다. **soft 태그만**(engine_votes) emit하고 family_scores는
비운다 → 랭킹 무영향. reject_tracker forward verdict가 "강한 마감이 실제 익일 효용을 냈나"를
측정한 뒤에야 가중치를 도입한다(매직넘버 curve-fit 금지, signal_enrichment 선례 동형).

책임경계 A: 스캐너는 태그만, 진입 정밀도는 trader. data-honest: 레인지/ATR 없으면 None(날조
금지). 매직넘버0(전부 CloseStrengthParams). 외부의존 0(BarData 덕타이핑).
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from typing import Protocol


class _BarLike(Protocol):
    open: float
    high: float
    low: float
    close: float
    atr_14: float


@dataclass(frozen=True)
class CloseStrengthParams:
    """종가 강도 임계값(config — 측정 전 출발점, calibration 대상)."""

    strong_close_pos: float = 0.70   # 종가가 당일 레인지 상위 30% → 강한 마감
    weak_close_pos: float = 0.30     # 종가가 당일 레인지 하위 30% → 약한 마감
    range_expansion_atr: float = 1.5  # 당일 레인지가 ATR의 1.5배↑ → 변동성 확장(관심 증가)


@dataclass(frozen=True)
class CloseStrengthSignal:
    """종가 강도 신호(soft). 랭킹 점수 아님 — 태그/측정용."""

    close_range_position: float  # 0(저가 마감)~1(고가 마감)
    range_expansion_atr: float   # 당일 레인지 / ATR14
    is_strong_close: bool
    is_weak_close: bool
    is_range_expansion: bool


def compute_close_strength(
    bar: _BarLike, params: CloseStrengthParams | None = None
) -> CloseStrengthSignal | None:
    """완료 일봉의 종가 강도. 레인지 없음(high<=low)·ATR≤0·비유한 → None(honest, 날조 금지).

    close_range_position = (close-low)/(high-low) — 고가 근처 마감일수록 1에 가깝다(매수세
    당일 우위). range_expansion = (high-low)/ATR14 — 평소보다 큰 레인지 = 관심/변동성 확장.

    입력 finite 검증을 산술보다 선행(비숫자/bool/inf/nan → 예외 대신 None, 순수함수 정직성).
    완료봉 불변식 low≤close≤high 위반(corrupt) → clamp로 강/약 날조하지 않고 None(실경로는
    data_quality_gate가 이미 corrupt 제외, 순수함수 경계 정직성).
    """
    if not all(_finite(v) for v in (bar.high, bar.low, bar.close, bar.atr_14)):
        return None
    high, low, close, atr = float(bar.high), float(bar.low), float(bar.close), float(bar.atr_14)
    rng = high - low
    if rng <= 0 or atr <= 0:
        return None
    if close < low or close > high:
        return None  # completed-bar 불변식 위반(corrupt) → honest None(clamp 날조 금지)
    p = params or CloseStrengthParams()
    pos = (close - low) / rng       # [0,1] 보장(위 가드)
    expansion = rng / atr
    if not (math.isfinite(pos) and math.isfinite(expansion)):
        return None                 # overflow(초대형 입력) 방어
    return CloseStrengthSignal(
        close_range_position=round(pos, 4),
        range_expansion_atr=round(expansion, 4),
        is_strong_close=pos >= p.strong_close_pos,
        is_weak_close=pos <= p.weak_close_pos,
        is_range_expansion=expansion >= p.range_expansion_atr,
    )


def _finite(x: object) -> bool:
    """유한 실수만 True. bool(int 하위타입이라 가격 오인 위험)·비숫자·nan·inf → False."""
    if isinstance(x, bool) or not isinstance(x, (int, float)):
        return False
    return math.isfinite(x)
