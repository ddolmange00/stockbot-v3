"""KR 분봉 매수강도 (directional-volume buy strength) — soft 신호 (T4/AB-0002).

V2 `engine/kr_execution_strength.compute_exec_strength`의 **산식**을 포팅: 양봉(close>open) 거래량 합 /
전체(양+음) 거래량 = 매수강도(%). doji(c==o)·거래량 0봉은 미반영. raw % 기준 ≥strong_buy_pct=매수
우위 / ≤strong_sell_pct=매도 우위(round는 저장용, 비교는 raw — Codex 경계 정합).

⚠️ **정직성 caveat(Codex)**: 이건 진짜 체결강도(bid/ask aggressor 체결량)가 **아니라** 1분봉 색상 기반
**directional-volume proxy**다(봉 거래량은 매수+매도 총량, close>open은 net-up만 의미). "공격적 매수"의
근사일 뿐. KIS 체결강도 필드와 다름.

⚠️ **창(window)**: V2는 최근 N봉(lookback)만 봤다. V3 기본은 **정규장 누적 전체**(lookback_bars=None,
매직 N 회피·세션 매수압력) — V2의 recent-N은 `lookback_bars`로 주입. 그래서 "산식 포팅 + V3 누적 변형".

⚠️ **look-ahead**: 순수함수 자체엔 now-cutoff 없음. 라이브는 KisIntradayProvider가 현재 KST anchor로
페이지백(≤anchor만 반환=미래봉 차단, Codex 확인)에 의존. intraday_signals(ORB/VWAP)와 동일 계약.

`close_strength`(일봉 종가 레인지 위치)와 DISTINCT — 직교 축. NXT 프리/애프터봉은 intraday_signals와
동일 세션필터로 제외(UN 통합시세 일관성). 순수·외부의존0. family_scores 무관(측정후가중, V3 ⑤).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.strategies.signals.specialists.intraday_signals import (
    IntradayParams,
    MinuteBarLike,
    _regular_session_bars,
)


@dataclass(frozen=True)
class ExecutionStrengthParams:
    """임계값(매직넘버 금지 — config 주입). V2 기준 70/30 출발점."""

    strong_buy_pct: float = 70.0
    strong_sell_pct: float = 30.0
    min_bars: int = 5                 # 최소 평가 봉 수(과소표본 → None)
    lookback_bars: int | None = None  # None=정규장 누적 전체(기본); int=최근 N봉(V2 recent-N)

    def __post_init__(self) -> None:
        if not (0.0 <= self.strong_sell_pct < self.strong_buy_pct <= 100.0):
            raise ValueError("require 0 <= strong_sell_pct < strong_buy_pct <= 100")
        if not isinstance(self.min_bars, int) or self.min_bars < 1:
            raise ValueError("min_bars must be int >= 1")
        if self.lookback_bars is not None and (
            not isinstance(self.lookback_bars, int) or self.lookback_bars < 1
        ):
            raise ValueError("lookback_bars must be None or int >= 1")


@dataclass(frozen=True)
class ExecutionStrengthSignal:
    buy_strength_pct: float   # up_volume / total_volume * 100 (round 1)
    up_volume: float          # Σ 양봉(close>open) 거래량
    down_volume: float        # Σ 음봉(close<open) 거래량
    total_volume: float       # up + down (doji/0봉 제외)
    bars_analyzed: int        # 사용된 정규장 봉 수
    is_strong_buy: bool
    is_strong_sell: bool


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def compute_execution_strength(
    bars: Sequence[MinuteBarLike],
    params: ExecutionStrengthParams | None = None,
) -> ExecutionStrengthSignal | None:
    """정규장 분봉 → 체결강도(매수강도 %). 불충분/전량 doji/비유한 → None(honest)."""
    p = params or ExecutionStrengthParams()
    # NXT 프리/애프터봉 제외(intraday_signals와 동일 세션필터, IntradayParams 세션경계는 고정 KR 장).
    session = _regular_session_bars(bars, IntradayParams())
    # V2 recent-N(lookback) 옵션: 설정 시 최근 N봉만(세션 시간순 정렬 보장됨), 기본은 누적 전체.
    window = session[-p.lookback_bars:] if p.lookback_bars is not None else session
    if len(window) < p.min_bars:
        return None

    up_vol = 0.0
    down_vol = 0.0
    for b in window:
        o, c, v = b.open, b.close, b.volume
        if not (_finite(o) and _finite(c) and _finite(v)) or v <= 0:
            continue  # 거래량 0봉(무거래분)·비유한봉은 미반영(V2 v<=0 skip 동형)
        if c > o:
            up_vol += float(v)
        elif c < o:
            down_vol += float(v)
        # doji(c == o)는 어느 쪽에도 미반영(V2 동형)

    total = up_vol + down_vol
    if total <= 0:
        return None  # 전량 doji/무거래 → 판정 불가(honest)

    # threshold 비교는 RAW(V2 동형) — round는 저장 표시용만(경계 69.96%↔70.0 뒤집힘 방지, Codex)
    raw_pct = up_vol / total * 100.0
    return ExecutionStrengthSignal(
        buy_strength_pct=round(raw_pct, 1),
        up_volume=up_vol,
        down_volume=down_vol,
        total_volume=total,
        bars_analyzed=len(window),
        is_strong_buy=raw_pct >= p.strong_buy_pct,
        is_strong_sell=raw_pct <= p.strong_sell_pct,
    )
