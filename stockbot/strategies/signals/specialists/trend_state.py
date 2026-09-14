"""Per-stock trend state (uptrend / downtrend / sideways) over daily bars — S1 cohort 분류축.

cohort 측정축: 모든 daily-history 후보에 그 종목 *자체*의 추세 상태를 태깅해, "per-stock
추세 x archetype"의 forward edge를 측정하기 위한 분류축이다 — 상승추세 종목의 얕은 눌림 진입
(TREND_PULLBACK)이 하락추세 종목의 저점매수보다 KR에서 net-of-cost edge가 큰가를 데이터로 판정
(대표님 우려: "저점매수만 고집하면 추세 상승 우량주를 놓친다"를 측정으로 검증). 랭킹 가중 아님
(family_scores 무접촉) — 가중/게이트 배선은 prior-first(이론 prior→shadow 조정)로 진행.

판정(Minervini Stage-2 동형, pullback.py:80 ``in_stage2``를 3-state로 확장):
  - UPTREND   : close > MA_fast ∧ close > MA_slow ∧ MA_fast > MA_slow (정배열 = Stage-2)
  - DOWNTREND : close < MA_fast ∧ close < MA_slow ∧ MA_fast < MA_slow (역배열)
  - SIDEWAYS  : 그 외(혼조)

look-ahead-safe: MA·close 전부 최신 완료봉 기준(causal, 미래봉 미참조). 불충분/손상 → None(honest).
순수: stdlib + _util(sma/bars_finite_valid)만, no I/O, 매직넘버 0(전부 TrendStateParams).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma


class TrendState(StrEnum):
    UPTREND = "uptrend"        # 정배열(Stage-2)
    DOWNTREND = "downtrend"    # 역배열
    SIDEWAYS = "sideways"      # 혼조


@dataclass(frozen=True)
class TrendStateParams:
    # MA_slow(200)에 충분한 봉이 필요. pullback.py와 동일 MA(50/200)로 Stage-2 정합.
    ma_fast: int = 50
    ma_slow: int = 200
    min_bars: int = 200        # = ma_slow (MA200 산출 최소)


@dataclass(frozen=True)
class TrendStateResult:
    state: TrendState
    close: float
    ma_fast_value: float
    ma_slow_value: float


def compute_trend_state(
    bars: Sequence[DailyBarLike], params: TrendStateParams | None = None
) -> TrendStateResult | None:
    """완료 일봉(oldest first)에서 종목 자체의 추세 상태(3-state). 불충분/손상 → None."""
    p = params or TrendStateParams()
    if len(bars) < p.min_bars:
        return None
    # WINDOWED validity(deep-review 2026-06-11 MINOR): 소비 윈도우(최근 min_bars봉)만 검증한다.
    # 전체 history를 검증하면 MA50/MA200/close에 안 들어가는 옛날 손상봉 1개가 분류 가능한 종목을
    # cohort에서 탈락시켜 history 길이 상관 선택편향(M1 forward-edge 오염). 윈도우 밖 glitch는 무해.
    window = bars[-p.min_bars :]
    if not bars_finite_valid(window):
        return None
    closes = [b.close for b in window]
    ma_fast = sma(closes, p.ma_fast)
    ma_slow = sma(closes, p.ma_slow)
    if ma_fast is None or ma_slow is None:
        return None
    close = closes[-1]
    if close > ma_fast and close > ma_slow and ma_fast > ma_slow:
        state = TrendState.UPTREND
    elif close < ma_fast and close < ma_slow and ma_fast < ma_slow:
        state = TrendState.DOWNTREND
    else:
        state = TrendState.SIDEWAYS
    return TrendStateResult(
        state=state, close=close, ma_fast_value=ma_fast, ma_slow_value=ma_slow
    )
