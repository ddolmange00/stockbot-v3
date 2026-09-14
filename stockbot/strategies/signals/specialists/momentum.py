"""Momentum daily-structure detectors (SCAN-8, V2 momentum.py 포팅).

  A2 52w breakout  (Minervini 2008)  — V2 _evaluate_52w_breakout (momentum.py:356-413)
  A3 pocket pivot  (O'Neil 1988)     — V2 _evaluate_pocket_pivot, KR=3M 모멘텀 proxy

high-recall 셋업 탐지 — 확정 트리거(돌파 순간 진입)는 trader activation의 몫. 일봉 history만
쓰고 분봉은 무관(intraday는 SCAN-6). VCP/oversold/gapdown 디텍터와 동형 규율:
매직넘버0(전부 MomentumParams)·honest-None(불충분/손상 → None)·look-ahead 금지(52주 고가·
base·거래량 평균을 전부 "오늘 제외" 윈도우로 잡아 오늘 봉이 자기 기준에 새지 않게 한다).

V2 식 1:1: 52주 고가 = High[-252:-1].max()(오늘 제외), 종가 ≥ 고가 * 0.99, 양봉(close > open;
V2 momentum.py:373-375 `if cur <= last_open: return None` — 대량 음봉 distribution 바 차단), 직전
30일 close의 std/mean < 0.06(타이트 base), vrat = Vol[-1] / mean(Vol[-21:-1]) ≥ 2.0. pocket = 양봉 ∧
오늘 거래량 > 직전 10일 음봉 최대 거래량 ∧ 3M(63일) 수익률 ≥ 10%.
"""
from __future__ import annotations

import statistics
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid


@dataclass(frozen=True)
class MomentumParams:
    """V2-confirmed thresholds (momentum.py). All overridable; defaults are the V2 values."""

    # A2 52w breakout
    breakout_min_bars: int = 252        # 52주 데이터 요구
    high_window: int = 252              # 52주 고가 윈도우(오늘 제외 → [-252:-1])
    breakout_proximity: float = 0.99    # 종가 ≥ 52주고가 * 0.99
    base_window: int = 30               # 타이트 base 윈도우(오늘 제외)
    base_max_cv: float = 0.06           # base close std/mean < 6%
    vrat_window: int = 20               # 거래량 평균 윈도우(오늘 제외)
    breakout_min_vrat: float = 2.0
    # A3 pocket pivot
    pocket_min_bars: int = 63           # 3M proxy 위해 최소 63봉
    downvol_window: int = 10            # 직전 10일 음봉 거래량 비교
    mom_window: int = 63                # 3M ≈ 63 거래일
    min_3m_return_pct: float = 10.0


@dataclass(frozen=True)
class Breakout52wResult:
    is_breakout: bool
    close: float
    high_52w: float
    base_cv: float
    vrat: float
    reasons: tuple[str, ...]   # is_breakout=False일 때 미충족 사유(분석 가능했음을 표시)


@dataclass(frozen=True)
class PocketPivotResult:
    is_pocket_pivot: bool
    close: float
    cur_vol: float
    max_down_vol: float
    return_3m_pct: float
    reasons: tuple[str, ...]


def _vrat_today_excluded(bars: Sequence[DailyBarLike], window: int) -> float | None:
    """오늘 거래량 / 직전 window 평균(오늘 제외). V2 _vol_ratio(momentum.py:109) 동형.

    avg = mean(Vol[-window-1:-1]) — 오늘 봉을 분모에서 빼 look-ahead 방지. avg<=0 → None.
    """
    if len(bars) < window + 1:
        return None
    prev = bars[-(window + 1):-1]
    avg = statistics.fmean(b.volume for b in prev)
    if avg <= 0:
        return None
    return bars[-1].volume / avg


def detect_52w_breakout(
    bars: Sequence[DailyBarLike], params: MomentumParams | None = None
) -> Breakout52wResult | None:
    """52주 신고가 돌파 + 양봉 + 타이트 base + 거래량 확인(Minervini). 불충분/손상 → None."""
    p = params or MomentumParams()
    if len(bars) < p.breakout_min_bars or not bars_finite_valid(bars):
        return None
    close = bars[-1].close
    high_52w = max(b.high for b in bars[-p.high_window:-1])  # 오늘 제외
    if high_52w <= 0:
        return None
    base_closes = [b.close for b in bars[-(p.base_window + 1):-1]]  # 직전 30일(오늘 제외)
    if len(base_closes) < 2:
        return None  # degenerate base window(override) → stdev 예외 대신 honest-None
    base_mean = statistics.fmean(base_closes)
    if base_mean <= 0:
        return None
    base_cv = statistics.stdev(base_closes) / base_mean  # sample std (pandas .std() ddof=1)
    vrat = _vrat_today_excluded(bars, p.vrat_window)
    if vrat is None:
        return None
    near_high = close >= high_52w * p.breakout_proximity
    bullish = close > bars[-1].open  # V2 momentum.py:373-375 양봉 의무 — 음봉 distribution 바 차단
    tight_base = base_cv < p.base_max_cv
    vol_ok = vrat >= p.breakout_min_vrat
    reasons: list[str] = []
    if not near_high:
        reasons.append("below_52w_proximity")
    if not bullish:
        reasons.append("not_bullish_close")
    if not tight_base:
        reasons.append("base_too_wide")
    if not vol_ok:
        reasons.append("volume_insufficient")
    return Breakout52wResult(
        is_breakout=near_high and bullish and tight_base and vol_ok,
        close=close, high_52w=high_52w, base_cv=base_cv, vrat=vrat,
        reasons=tuple(reasons),
    )


def detect_pocket_pivot(
    bars: Sequence[DailyBarLike], params: MomentumParams | None = None
) -> PocketPivotResult | None:
    """포켓 피벗: 양봉 + 오늘 거래량 > 직전 10일 음봉 최대 + 3M 수익률≥10%. 불충분 → None."""
    p = params or MomentumParams()
    if len(bars) < p.pocket_min_bars or not bars_finite_valid(bars):
        return None
    today = bars[-1]
    bullish = today.close > today.open
    last_n = bars[-(p.downvol_window + 1):-1]  # 직전 10일(오늘 제외)
    down_vols = [b.volume for b in last_n if b.close < b.open]
    if not down_vols:
        return None  # 비교할 음봉 없음 → 판정 불가(honest, 날조 금지)
    max_down_vol = max(down_vols)
    anchor = bars[-p.mom_window].close  # 63 거래일 전
    if anchor <= 0:
        return None
    return_3m = (today.close / anchor - 1.0) * 100.0
    vol_pivot = today.volume > max_down_vol
    mom_ok = return_3m >= p.min_3m_return_pct
    reasons: list[str] = []
    if not bullish:
        reasons.append("not_bullish_close")
    if not vol_pivot:
        reasons.append("volume_not_above_down_max")
    if not mom_ok:
        reasons.append("3m_momentum_weak")
    return PocketPivotResult(
        is_pocket_pivot=bullish and vol_pivot and mom_ok,
        close=today.close, cur_vol=today.volume, max_down_vol=max_down_vol,
        return_3m_pct=return_3m, reasons=tuple(reasons),
    )
