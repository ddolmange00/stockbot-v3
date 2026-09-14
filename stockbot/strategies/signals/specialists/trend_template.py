"""Minervini Trend Template (SEPA Stage-2 정통 7기준) — 종목 추세 성숙도 측정 cohort 축.

trend_state(close>MA50>MA200 3-state 정배열)의 *상위 집합*: Mark Minervini "Trade Like a Stock
Market Wizard"의 Trend Template 8기준 중 가격/MA/52주 구조 7개를 평가한다(8번 RS Rating은 별도
rs_rating 엔진 축 — 여기서 중복 산출 안 함). 통과 = SEPA Stage-2 후보 자격(추세 성숙).

7기준(완료봉 causal·look-ahead-safe):
  1. close > MA150 ∧ close > MA200
  2. MA150 > MA200
  3. MA200 상승추세(~1개월 전 MA200보다 큼)
  4. MA50 > MA150 ∧ MA50 > MA200 (MA50이 둘 다 위 — Minervini 원문 #4, #2와 독립)
  5. close > MA50
  6. close ≥ 52주 저점 +30% 이상
  7. close ≤ 52주 고점 -25% 이내(고점의 75%+ 위치)

규율: 순수·stdlib·look-ahead-safe(MA/52w 전부 최근 완료봉 윈도우·미래봉 미참조)·honest-None(불충분/
손상/degenerate → None)·measure-first(adapter가 family={}로 상태 태그만 emit, 가중은 forward 측정
후=원칙 G·랭킹/진입 무영향). 임계(30%/25%/near 경계)는 보수 초기값(섀도우 forward 튜닝, 0.49 함정 회피).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma

# engine_votes 태그 — import 가능 상수(signal_unit_registry 직접 import = drift-guard, 원칙 A).
TREND_TEMPLATE_PASS = "TREND_TEMPLATE_PASS"   # 7/7 = SEPA Stage-2 자격(추세 성숙)
TREND_TEMPLATE_NEAR = "TREND_TEMPLATE_NEAR"   # 셋업 근접(near_min 이상 충족, 미완)
TREND_TEMPLATE_FAIL = "TREND_TEMPLATE_FAIL"   # 추세 미성숙(near_min 미만)
TREND_TEMPLATE_TAGS: tuple[str, ...] = (
    TREND_TEMPLATE_PASS,
    TREND_TEMPLATE_NEAR,
    TREND_TEMPLATE_FAIL,
)


class TrendTemplateGrade(StrEnum):
    PASS = "pass"
    NEAR = "near"
    FAIL = "fail"


_GRADE_TAG: dict[TrendTemplateGrade, str] = {
    TrendTemplateGrade.PASS: TREND_TEMPLATE_PASS,
    TrendTemplateGrade.NEAR: TREND_TEMPLATE_NEAR,
    TrendTemplateGrade.FAIL: TREND_TEMPLATE_FAIL,
}


@dataclass(frozen=True)
class TrendTemplateParams:
    ma_fast: int = 50
    ma_mid: int = 150
    ma_slow: int = 200
    high_lookback: int = 252           # 52주(거래일)
    ma_slow_trend_window: int = 22     # MA200 상승추세 판정 = ~1개월 전 대비
    low_above_pct: float = 30.0        # 52주 저점 대비 +이 % 이상
    high_within_pct: float = 25.0      # 52주 고점 대비 -이 % 이내
    near_min: int = 5                  # 7기준 중 이 수 이상 충족 → NEAR(미만 FAIL)
    min_bars: int = 252                # 52주 = MA200(200) + trend window(22) 모두 산출 가능

    def __post_init__(self) -> None:
        if not (0 < self.near_min < 7):
            raise ValueError(f"TrendTemplateParams.near_min must be in (0,7), got {self.near_min}")
        for name in ("ma_fast", "ma_mid", "ma_slow", "high_lookback", "ma_slow_trend_window", "min_bars"):
            if not isinstance(getattr(self, name), int) or getattr(self, name) < 1:
                raise ValueError(f"TrendTemplateParams.{name} must be int >= 1")
        if self.high_lookback > self.min_bars:
            raise ValueError(
                f"high_lookback({self.high_lookback}) must be <= min_bars({self.min_bars})"
            )
        # MA200 상승추세는 ma_slow_trend_window 전 MA200을 요구 → 윈도우에 둘 다 산출 가능해야 함.
        if self.ma_slow + self.ma_slow_trend_window > self.min_bars:
            raise ValueError(
                f"ma_slow({self.ma_slow})+ma_slow_trend_window({self.ma_slow_trend_window}) "
                f"must be <= min_bars({self.min_bars})"
            )
        for name in ("low_above_pct", "high_within_pct"):
            v = getattr(self, name)
            if not (math.isfinite(v) and v > 0):
                raise ValueError(f"TrendTemplateParams.{name} must be finite > 0, got {v!r}")


@dataclass(frozen=True)
class TrendTemplateResult:
    grade: TrendTemplateGrade
    criteria_met: int                  # 7기준 중 충족 수
    close: float
    ma_fast_value: float
    ma_mid_value: float
    ma_slow_value: float
    pct_above_52w_low: float
    pct_below_52w_high: float

    @property
    def tag(self) -> str:
        return _GRADE_TAG[self.grade]


def compute_trend_template(
    bars: Sequence[DailyBarLike], params: TrendTemplateParams | None = None
) -> TrendTemplateResult | None:
    """완료 일봉(oldest first)에서 Minervini Trend Template 7기준 평가. 불충분/손상/degenerate → None.

    look-ahead-safe: 최근 ``min_bars`` 윈도우만 사용(trend_state 동형 windowed validity — 윈도우 밖 옛
    glitch가 분류가능 종목을 cohort서 탈락시키는 선택편향 차단). MA200 상승추세는 ~1개월 전 MA200과 비교
    (둘 다 과거 완료봉 산출). 52주 고/저는 ``high_lookback`` 윈도우(window 끝 high_lookback봉·현재봉 포함).
    """
    p = params or TrendTemplateParams()
    if len(bars) < p.min_bars:
        return None
    window = bars[-p.min_bars :]
    if not bars_finite_valid(window):
        return None
    closes = [b.close for b in window]
    close = closes[-1]

    ma_fast = sma(closes, p.ma_fast)
    ma_mid = sma(closes, p.ma_mid)
    ma_slow = sma(closes, p.ma_slow)
    # MA200 상승추세 = ~1개월(ma_slow_trend_window) 전 MA200. closes에서 최근 window봉 잘라 sma.
    ma_slow_prev = sma(closes[: -p.ma_slow_trend_window], p.ma_slow)
    if ma_fast is None or ma_mid is None or ma_slow is None or ma_slow_prev is None:
        return None

    # 52주 고/저 = high_lookback 윈도우(window 끝에서 high_lookback봉). high_lookback==min_bars면 동일.
    high_window = window[-p.high_lookback :]
    high_52w = max(b.high for b in high_window)
    low_52w = min(b.low for b in high_window)
    if not (low_52w > 0.0 and high_52w > low_52w):
        return None  # degenerate(무범위·비양수)

    pct_above_low = (close - low_52w) / low_52w * 100.0
    pct_below_high = (high_52w - close) / high_52w * 100.0

    criteria = (
        close > ma_mid and close > ma_slow,              # 1
        ma_mid > ma_slow,                                # 2
        ma_slow > ma_slow_prev,                          # 3 MA200 상승추세
        ma_fast > ma_mid and ma_fast > ma_slow,          # 4 MA50이 MA150·MA200 둘 다 위(원문 #4)
        close > ma_fast,                                 # 5
        pct_above_low >= p.low_above_pct,                # 6 52주 저점 +30%↑
        pct_below_high <= p.high_within_pct,             # 7 52주 고점 -25% 이내
    )
    met = sum(criteria)
    if met == len(criteria):
        grade = TrendTemplateGrade.PASS
    elif met >= p.near_min:
        grade = TrendTemplateGrade.NEAR
    else:
        grade = TrendTemplateGrade.FAIL

    return TrendTemplateResult(
        grade=grade,
        criteria_met=met,
        close=close,
        ma_fast_value=ma_fast,
        ma_mid_value=ma_mid,
        ma_slow_value=ma_slow,
        pct_above_52w_low=pct_above_low,
        pct_below_52w_high=pct_below_high,
    )
