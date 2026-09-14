"""이동평균(MA) 동적 지지/저항 레벨 (멀티TF 레벨 맵 L-2).

설계 = flow/13 S0D §2 L-2 · research/03 E1 §4(이평선). 한국 HTS 표준 이평선 {5,20,60,120,224}일 종가
SMA 를 동적 S/R 로 방출한다. 현재가 기준 **아래(strict <) 최근접 MA = support, 위(strict >) 최근접
MA = resistance** — 정확 일치(ma == price)는 방향 미정의라 양쪽 제외(fibonacci_levels strict 경계와
정합, 검수 F2). 현재 코드에서는 breakout_volume 어댑터가 ma20/ma_fast 를 산발적으로 support 로 낼
뿐(research/04 I1 §4) 전용 MA-레벨 소스가 없어, 이 엔진이 표준 MA 셋을 한 곳에서 방출한다.

근접 게이트(노이즈 차단): |price - MA| <= max_dist_atr x ATR14 인 MA 만 레벨화한다. 원거리 MA 는 지금
가격과 무관한 선이라 confluence 노이즈만 늘림 → 제외(research/03 E1 §4 실패모드 whipsaw 완화).

[상충] research/03 E1 §4: 이평선은 "현혹적, 실이 많다"는 실전 이견 존재 → **단독 트리거 금지, confluence
가점 소스**로만. 그래서 이 엔진은 CONTEXT role(playbook 미방출).

honest-None: 데이터 부족(<기간)한 MA 는 스킵(날조 금지). 유효 MA 가 하나도 없으면 None.
look-ahead-safe: 완료 일봉 종가 trailing SMA(_util.sma) + ATR(wilder, 완료봉)만 사용.

scanner-side·trade-inert·family={}. 레벨은 어댑터가 **네임스페이스 키**(ma_support/ma_resistance)로
방출 — L-6 멀티TF 병합기(후속 슬라이스)가 의도적으로 소비할 원료이며, plain S/R·activation·무효화
veto 무접촉(검수 F1).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid, sma

# engine_votes 태그(import 가능 상수 — cohort 측정축, 랭킹 inert).
MA_LEVEL_PRESENT = "MA_LEVEL_PRESENT"      # 근접 MA 지지/저항 중 하나 이상 산출
MA_LEVEL_ABSENT = "MA_LEVEL_ABSENT"        # 유효 MA 있으나 근접 게이트 통과 레벨 없음
MA_LEVEL_TAGS: tuple[str, ...] = (MA_LEVEL_PRESENT, MA_LEVEL_ABSENT)

# 한국 HTS 표준 이평선(research/03 E1 §4: 전 증권사 공통 default 5/20/60/120 + 224≈1년 장기).
_DEFAULT_MA_PERIODS: tuple[int, ...] = (5, 20, 60, 120, 224)


@dataclass(frozen=True)
class MaLevelParams:
    """MA 레벨 임계 — 문헌 prior 초기값(research/03 E1 §4, shadow 성과로 조정·prior-first)."""

    # 한국 HTS 표준 이평 기간(research/03 E1 §4). tuple 이라 frozen dataclass 기본값 안전.
    periods: tuple[int, ...] = _DEFAULT_MA_PERIODS
    max_dist_atr: float = 2.0        # |price-MA| <= 이 x ATR14 인 MA 만 레벨화(원거리 노이즈 차단)

    def __post_init__(self) -> None:
        if not self.periods:
            raise ValueError("MaLevelParams.periods must be non-empty")
        for w in self.periods:
            if isinstance(w, bool) or not isinstance(w, int) or w < 1:
                raise ValueError(f"MaLevelParams.periods must be ints >= 1, got {w!r}")
        v = self.max_dist_atr
        if isinstance(v, bool) or not isinstance(v, (int, float)):
            raise ValueError(f"MaLevelParams.max_dist_atr must be a number, got {v!r}")
        if not math.isfinite(float(v)) or float(v) <= 0.0:
            raise ValueError(f"MaLevelParams.max_dist_atr must be finite > 0, got {v!r}")


@dataclass(frozen=True)
class MaLevelResult:
    """현재가 기준 최근접(근접 게이트 통과) MA 지지/저항(원). 없으면 해당 필드 None."""

    support: float | None            # 현재가 아래 최근접 근접-MA
    resistance: float | None          # 현재가 위 최근접 근접-MA
    near_periods: list[int] = field(default_factory=list)  # 근접 게이트 통과 MA 기간(진단)


def compute_ma_levels(
    daily_bars: Sequence[DailyBarLike],
    *,
    price: float,
    atr: float,
    params: MaLevelParams | None = None,
) -> MaLevelResult | None:
    """완료 일봉(oldest first)에서 표준 MA 셋 중 현재가 근접 MA 를 동적 S/R 로 산출.

    None(전체): 유효하지 않은 price/atr·손상 일봉·근접 게이트 통과 MA 전무.
    부분(한쪽만 None): 현재가 아래 근접-MA 없음 → support=None, 위 없음 → resistance=None.
    """
    p = params or MaLevelParams()
    if not (isinstance(price, (int, float)) and not isinstance(price, bool)
            and math.isfinite(price) and price > 0):
        return None
    if not (isinstance(atr, (int, float)) and not isinstance(atr, bool)
            and math.isfinite(atr) and atr > 0):
        return None
    if not bars_finite_valid(daily_bars):
        return None

    closes = [b.close for b in daily_bars]
    max_dist = p.max_dist_atr * atr

    below: list[tuple[float, int]] = []   # (ma_value, period) with ma < price(strict), 근접
    above: list[tuple[float, int]] = []   # (ma_value, period) with ma > price(strict), 근접
    near_periods: list[int] = []
    for w in p.periods:
        ma = sma(closes, w)               # 데이터 부족 MA 는 None → 스킵(honest)
        if ma is None:
            continue
        if abs(price - ma) > max_dist:    # 근접 게이트: 원거리 MA 제외(노이즈 차단)
            continue
        # strict 경계(검수 F2): ma == price 정확 일치는 지지도 저항도 아님(방향 미정의) → 양쪽 제외
        # (fibonacci_levels 의 strict <,> 경계와 정합). near_periods 도 방출 레벨과 정합되게 미포함.
        if ma < price:
            near_periods.append(w)
            below.append((ma, w))
        elif ma > price:
            near_periods.append(w)
            above.append((ma, w))

    if not below and not above:           # 근접 MA 전무 → honest-None
        return None

    support = max(below)[0] if below else None       # 아래 최근접 = 가장 높은 MA
    resistance = min(above)[0] if above else None      # 위 최근접 = 가장 낮은 MA
    return MaLevelResult(support=support, resistance=resistance, near_periods=near_periods)
