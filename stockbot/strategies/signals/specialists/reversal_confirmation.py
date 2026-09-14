"""Falling-knife / reversal confirmation over daily bars — S4 cohort 분류축.

대표님 우려("지지선이 그냥 뚫리는지 vs 지지하는지") 직답을 측정 가능하게 하는 분류축이다.
하락/지지 맥락에서 매수가 'falling knife(떨어지는 칼)'인지 '반전 시작'인지를 판별하는 두 신호:
  - reversal_candle : 최신 완료봉이 양봉(close>open) ∧ close>직전 종가 — 떨어지다 되돌린 확정봉
    (oversold.py:102 동형, 단 oversold 아키타입에만 묶이지 않게 독립 — rising-trend 얕은 풀백에도 적용).
  - capitulation_volume : 최근 윈도우 최대 거래량 / 직전 평균 ≥ 배수 — 항복 매도(패닉 바닥) 동반.

cohort 측정축: "반전 확정 후 진입이 미확정 진입보다 net-of-cost edge가 큰가"를 S1(추세)·
S3(confluence)와 교차한 cohort로 측정 — 즉 "DOWNTREND ∧ 지지 confluence ∧ reversal 확정 → 바운스
hit?" vs "reversal 미확정 → 뚫림". 랭킹 가중 아님(family 무접촉). RSI divergence는 트리거로 쓰지
않는다(필터/측정 보조로만 — 후속). in_uptrend(MA200)는 S1 trend_state가 이미 커버하므로 제외.

look-ahead-safe: 전 값이 최신 완료봉 기준(causal). windowed validity(소비 윈도우만 검증, S1 동형 —
윈도우 밖 옛날 손상봉이 cohort 탈락시키는 history-길이 편향 차단). 순수·매직넘버0(Params).
"""
from __future__ import annotations

from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.market_data.indicators.daily_indicators import avg_volume
from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid

# engine_vote 태그 문자열 단일 출처(adapters·cohort 컴포지트가 공유 — drift 방지, 원칙 A).
TAG_REVERSAL_CONFIRMED = "REVERSAL_CANDLE_CONFIRMED"
TAG_NO_REVERSAL = "NO_REVERSAL_CANDLE"
TAG_CAPITULATION_VOLUME = "CAPITULATION_VOLUME"


@dataclass(frozen=True)
class ReversalSignalParams:
    capitulation_lookback: int = 5     # 항복 거래량 윈도우(oversold.py와 동일)
    avg_vol_window: int = 20           # baseline 평균 거래량 윈도우
    capitulation_vrat_min: float = 2.0  # cohort 태그 기준(측정 후 재보정, §G)

    @property
    def min_bars(self) -> int:
        # baseline(avg_vol_window) + capitulation(lookback) + reversal(전일 1봉) 소비.
        return self.avg_vol_window + self.capitulation_lookback + 1


@dataclass(frozen=True)
class ReversalSignal:
    is_reversal_candle: bool       # 최신 완료봉 양봉 ∧ close>직전 종가
    capitulation_vrat: float       # 최근 cap 윈도우 최대 거래량 / 직전 평균
    has_capitulation: bool         # capitulation_vrat ≥ min


def compute_reversal_signal(
    bars: Sequence[DailyBarLike], params: ReversalSignalParams | None = None
) -> ReversalSignal | None:
    """완료 일봉(oldest first)에서 반전 확정 신호(반등봉 + 항복거래량). 불충분/손상 → None."""
    p = params or ReversalSignalParams()
    if len(bars) < p.min_bars:
        return None
    # WINDOWED validity(S1 동형): 소비 윈도우만 검증 — 윈도우 밖 옛날 손상봉이 분류 가능 종목을
    # cohort서 탈락시키는 history-길이 상관 편향 차단(M1 측정 무결성).
    window = bars[-p.min_bars :]
    if not bars_finite_valid(window):
        return None

    latest, prior = window[-1], window[-2]
    is_reversal_candle = latest.close > latest.open and latest.close > prior.close

    # baseline = capitulation 윈도우 직전 avg_vol_window 평균(oversold.py:95 동형 — 항복일 자체를
    # 분모서 제외해 vrat이 항복으로 부풀려지게).
    vol_baseline = avg_volume(window[: -p.capitulation_lookback], p.avg_vol_window)
    if vol_baseline is None or vol_baseline <= 0:
        return None
    cap_window = window[-p.capitulation_lookback :]
    capitulation_vrat = max(b.volume for b in cap_window) / vol_baseline
    return ReversalSignal(
        is_reversal_candle=is_reversal_candle,
        capitulation_vrat=capitulation_vrat,
        has_capitulation=capitulation_vrat >= p.capitulation_vrat_min,
    )
