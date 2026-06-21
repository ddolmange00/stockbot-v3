"""Market regime sub-state — index(KOSPI/KOSDAQ) OHLCV 기반 trend/volatility 분류 (flow/03 2단계, pure).

자료조사 SSOT = flow/03/research/market_regime_substate.md. measure-then-weight(원칙 G): 이 모듈은 시장
국면을 *분류*만 한다 — composite_regime 가중·hard gate는 forward 측정 후(family={} 정합). completed daily
bars only(look-ahead-safe — 미완료봉 미포함은 호출자 보장). 신규 pure 지표(SMA·Wilder ADX·Donchian) +
trend 분류. dwell(2일 연속)·composite·board별 종합은 provider(slice ③); 이 함수는 단일 완료봉 raw state.

순수: stdlib(math)만. 상위 레이어 비의존(common/ 단방향). DailyBar(공통 입력 모델) 재사용.
"""

from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from common.market_data.daily_bar import DailyBar

# SMA200 + ret63(close[-64]) + slope20(SMA200 20봉 전) → 최소 264 완료봉 필요.
_MIN_TREND_BARS = 264

# 초기 vote 임계 (research §1, 측정 후 튜닝 — 하드코딩 아님: 모듈 상수 + provenance raw로 재튜닝).
_MA200_DIST_TH = 1.0       # %
_MA50_200_TH = 0.5         # %
_SLOPE_TH = 0.5            # %
_RET63_TH = 3.0           # %
_DONCH_HI = 0.66
_DONCH_LO = 0.34
_ADX_TREND_MIN = 20.0     # ADX < 20 = 추세 약함 → sideways


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


@dataclass(frozen=True)
class TrendMetrics:
    """trend 분류의 raw 입력 (provenance 동결 — state별 forward verdict 측정용). None = 산출 불가."""

    ma200_dist_pct: float | None
    ma50_200_spread_pct: float | None
    ma200_slope_20d_pct: float | None
    ret_63d_pct: float | None
    donchian_60_pos: float | None
    adx_14: float | None
    vote: int

    def to_dict(self) -> dict:
        return {
            "ma200_dist_pct": self.ma200_dist_pct,
            "ma50_200_spread_pct": self.ma50_200_spread_pct,
            "ma200_slope_20d_pct": self.ma200_slope_20d_pct,
            "ret_63d_pct": self.ret_63d_pct,
            "donchian_60_pos": self.donchian_60_pos,
            "adx_14": self.adx_14,
            "vote": self.vote,
        }


def _sma(closes: Sequence[float], n: int) -> float | None:
    if len(closes) < n:
        return None
    return sum(closes[-n:]) / n


def _donchian_pos(bars: Sequence[DailyBar], n: int) -> float | None:
    """(close - low_n) / (high_n - low_n) over last n bars. degenerate range → None."""
    if len(bars) < n:
        return None
    window = bars[-n:]
    hi = max(b.high for b in window)
    lo = min(b.low for b in window)
    rng = hi - lo
    if not (_finite(hi) and _finite(lo)) or rng <= 0:
        return None
    pos = (bars[-1].close - lo) / rng
    return pos if _finite(pos) else None


def _wilder_smooth(vals: Sequence[float], period: int) -> list[float]:
    """Wilder RMA: 첫 값 = first `period` 합, 이후 prior - prior/period + current. (ADX 내부용.)"""
    if len(vals) < period:
        return []
    smoothed = [sum(vals[:period])]
    for v in vals[period:]:
        smoothed.append(smoothed[-1] - smoothed[-1] / period + v)
    return smoothed


def _adx(bars: Sequence[DailyBar], period: int = 14) -> float | None:
    """Wilder ADX (trend STRENGTH, not direction). Needs >= ~2*period+1 bars. honest None otherwise.

    TR / +DM / -DM per bar → Wilder-smoothed → +DI/-DI → DX = 100|+DI - -DI|/(+DI + -DI) →
    ADX = Wilder-smoothed DX. 표준 Wilder(1978).
    """
    if period < 1 or len(bars) < 2 * period + 1:
        return None
    trs: list[float] = []
    plus_dms: list[float] = []
    minus_dms: list[float] = []
    for i in range(1, len(bars)):
        h, lo, c_prev = bars[i].high, bars[i].low, bars[i - 1].close
        h_prev, lo_prev = bars[i - 1].high, bars[i - 1].low
        if not _all_finite(h, lo, c_prev, h_prev, lo_prev):
            return None
        tr = max(h - lo, abs(h - c_prev), abs(lo - c_prev))
        up = h - h_prev
        down = lo_prev - lo
        plus_dms.append(up if (up > down and up > 0) else 0.0)
        minus_dms.append(down if (down > up and down > 0) else 0.0)
        trs.append(tr)

    atr_s = _wilder_smooth(trs, period)
    plus_s = _wilder_smooth(plus_dms, period)
    minus_s = _wilder_smooth(minus_dms, period)
    if not atr_s:
        return None

    dxs: list[float] = []
    for a, p, m in zip(atr_s, plus_s, minus_s, strict=True):
        if a <= 0:
            continue  # 무변동 구간 — DX 미정의(skip, 날조 금지)
        plus_di = 100.0 * p / a
        minus_di = 100.0 * m / a
        denom = plus_di + minus_di
        dxs.append(0.0 if denom <= 0 else 100.0 * abs(plus_di - minus_di) / denom)
    if len(dxs) < period:
        return None

    adx = sum(dxs[:period]) / period  # 첫 ADX = first `period` DX 평균
    for dx in dxs[period:]:
        adx = (adx * (period - 1) + dx) / period  # Wilder RMA
    return adx if _finite(adx) else None


def _all_finite(*values: float) -> bool:
    return all(_finite(v) for v in values)


def _bar_ok(b: DailyBar) -> bool:
    """OHLC coherence (data-honest 게이트): finite ∧ 양수 ∧ low<=open/close<=high. 손상 → 분류 None."""
    return (
        _all_finite(b.open, b.high, b.low, b.close)
        and b.low > 0.0
        and b.low <= b.open <= b.high
        and b.low <= b.close <= b.high
    )


def _vote_one(value: float | None, hi: float, lo: float) -> int:
    """+1 if value > hi, -1 if value < lo, 0 otherwise (None → 0 기여)."""
    if value is None:
        return 0
    if value > hi:
        return 1
    if value < lo:
        return -1
    return 0


def compute_trend_state(bars: Sequence[DailyBar]) -> tuple[str, TrendMetrics] | None:
    """index 완료봉 → (trend_state, TrendMetrics). bars 부족/손상 → None(honest).

    state ∈ {bull, sideways, bear}. bull = vote >= +3 ∧ ADX14 >= 20; bear = vote <= -3 ∧ ADX14 >= 20;
    그 외 sideways(ADX<20 = 추세 약함 포함). raw metrics 전부 보존(forward 측정·원칙 G).
    """
    if len(bars) < _MIN_TREND_BARS:
        return None
    # data-honest: 손상 OHLC(non-finite·high<low·close가 [low,high] 밖)는 분류 None — corrupt 입력을
    # 'sideways'로 조용히 변환 금지(Codex MAJOR). 소비하는 모든 완료봉을 검증(close-only 검증은 high/low
    # NaN·high<low가 bogus ADX/donchian으로 새는 걸 못 막았다).
    if not all(_bar_ok(b) for b in bars):
        return None
    closes = [b.close for b in bars]

    sma200 = _sma(closes, 200)
    sma50 = _sma(closes, 50)
    sma200_prev = _sma(closes[:-20], 200)  # 20 완료봉 전 SMA200 (slope)
    close = closes[-1]
    prev63 = closes[-64]  # 63 완료봉 전

    ma200_dist = (close / sma200 - 1.0) * 100.0 if sma200 else None
    ma50_200 = (sma50 / sma200 - 1.0) * 100.0 if (sma50 and sma200) else None
    slope = (sma200 / sma200_prev - 1.0) * 100.0 if (sma200 and sma200_prev) else None
    ret63 = (close / prev63 - 1.0) * 100.0 if prev63 > 0 else None
    donch = _donchian_pos(bars, 60)
    adx = _adx(bars, 14)

    vote = (
        _vote_one(ma200_dist, _MA200_DIST_TH, -_MA200_DIST_TH)
        + _vote_one(ma50_200, _MA50_200_TH, -_MA50_200_TH)
        + _vote_one(slope, _SLOPE_TH, -_SLOPE_TH)
        + _vote_one(ret63, _RET63_TH, -_RET63_TH)
        + _vote_one(donch, _DONCH_HI, _DONCH_LO)
    )

    adx_strong = adx is not None and adx >= _ADX_TREND_MIN
    if vote >= 3 and adx_strong:
        state = "bull"
    elif vote <= -3 and adx_strong:
        state = "bear"
    else:
        state = "sideways"

    metrics = TrendMetrics(
        ma200_dist_pct=ma200_dist,
        ma50_200_spread_pct=ma50_200,
        ma200_slope_20d_pct=slope,
        ret_63d_pct=ret63,
        donchian_60_pos=donch,
        adx_14=adx,
        vote=vote,
    )
    return state, metrics


__all__ = ["TrendMetrics", "compute_trend_state"]
