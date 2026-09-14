"""주봉 스윙 지지/저항 레벨 (멀티TF 레벨 맵 L-1).

설계 = flow/13 S0D §2 L-1 · research/03 E1 §1(스윙)·§2(멀티TF). 현재가 기준 **아래 최근접 주봉
swing-low = support**, **위 최근접 주봉 swing-high = resistance** 를 방출한다. htf_support 는 주봉
swing-low 를 confluence *지지* 한 축에만 병합할 뿐 **주봉 저항은 코드상 부재**(research/04 I1 §3)라,
이 엔진이 주봉 저항선을 처음으로 산출한다.

look-ahead-safe:
  - aggregate_weekly 가 진행중 주를 무조건 드롭(weekly_bars.py, wall-clock 미참조).
  - detect_swings 는 trailing active leg 를 스윙으로 방출하지 않음(확정 스윙만) — 최근접 주봉 스윙은
    항상 과거 확정봉.

honest-None: 주봉 부족(<min_weeks)·스윙 미확정·현재가 유효성 실패면 해당 방향 레벨 None(날조 금지).
현재가 아래 주봉 swing-low 가 없으면 support=None, 위 swing-high 가 없으면 resistance=None(부분 방출 허용).

scanner-side·trade-inert·family={}. 레벨은 어댑터가 **네임스페이스 키**(weekly_support/
weekly_resistance)로 방출 — L-6 멀티TF 병합기(후속 슬라이스)가 의도적으로 소비할 원료이며, plain
S/R·activation·무효화 veto 무접촉(검수 F1: plain 키 방출은 병합 kl.support/resistance 를 움직여
level_respect arming·support_break veto 임계를 바꿈 = trade-inert 위반).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.strategies.signals.specialists.weekly_bars import aggregate_weekly
from stockbot.structure.producers._swings import SwingParams, detect_swings

# engine_votes 태그(import 가능 상수 — cohort 측정축, 랭킹 inert).
WEEKLY_LEVEL_PRESENT = "WEEKLY_LEVEL_PRESENT"      # 주봉 지지/저항 중 하나 이상 산출
WEEKLY_LEVEL_ABSENT = "WEEKLY_LEVEL_ABSENT"        # 주봉 데이터/스윙 있으나 현재가 근방 레벨 없음
WEEKLY_LEVEL_TAGS: tuple[str, ...] = (WEEKLY_LEVEL_PRESENT, WEEKLY_LEVEL_ABSENT)


@dataclass(frozen=True)
class WeeklyLevelParams:
    """주봉 레벨 임계 — 문헌 prior 초기값(research/03 E1 §1, shadow 성과로 조정·prior-first)."""

    swing_n: int = 3           # 주봉 스윙 확정 min_leg_bars(research/03 E1 §1: 주봉 N=3, 강한 스윙)
    min_weeks: int = 20        # 주봉 봉수 부족(<이 수) → honest-None (설계 L-1: <20주 None)

    def __post_init__(self) -> None:
        for name in ("swing_n", "min_weeks"):
            v = getattr(self, name)
            if isinstance(v, bool) or not isinstance(v, int) or v < 1:
                raise ValueError(f"WeeklyLevelParams.{name} must be int >= 1, got {v!r}")


@dataclass(frozen=True)
class WeeklyLevelResult:
    """현재가 기준 최근접 주봉 지지/저항(원). 없으면 해당 필드 None."""

    support: float | None       # 현재가 아래 최근접 주봉 swing-low
    resistance: float | None     # 현재가 위 최근접 주봉 swing-high
    n_weeks: int                 # 집계된 확정 주봉 수(진단)


class _WeeklyAsDaily:
    """WeeklyBar → DailyBarLike 어댑터(detect_swings 용, htf_support._WeeklyAsDaily 동형).

    detect_swings/reversal_threshold 는 OHLC 만 읽으므로 date 는 정렬·식별 placeholder.
    """

    __slots__ = ("close", "date", "high", "low", "open", "volume")

    def __init__(
        self, date: str, open: float, high: float, low: float, close: float, volume: float
    ) -> None:
        self.date = date
        self.open = open
        self.high = high
        self.low = low
        self.close = close
        self.volume = volume


def compute_weekly_levels(
    daily_bars: Sequence[DailyBarLike],
    *,
    price: float,
    params: WeeklyLevelParams | None = None,
) -> WeeklyLevelResult | None:
    """완료 일봉(oldest first)을 주봉 집계 → 현재가 근방 최근접 주봉 지지/저항 산출.

    None(전체) 조건: 유효하지 않은 price·손상 일봉·주봉 <min_weeks·주봉 스윙 전무.
    부분(한쪽만 None): 현재가 아래 swing-low 없음 → support=None, 위 swing-high 없음 → resistance=None.
    look-ahead: aggregate_weekly 진행중 주 드롭 + detect_swings 확정 스윙만.
    """
    p = params or WeeklyLevelParams()
    if not (isinstance(price, (int, float)) and not isinstance(price, bool)
            and math.isfinite(price) and price > 0):
        return None
    if not bars_finite_valid(daily_bars):
        return None

    weekly = aggregate_weekly(daily_bars)
    if not weekly or len(weekly) < p.min_weeks:  # 주봉 부족 → 긴 TF 레벨 정의 불가
        return None

    wrapped = [
        _WeeklyAsDaily(
            date=f"{w.iso_year}-W{w.iso_week:02d}",
            open=w.open,
            high=w.high,
            low=w.low,
            close=w.close,
            volume=w.volume,
        )
        for w in weekly
    ]
    swings = detect_swings(wrapped, SwingParams(min_leg_bars=p.swing_n))
    lows = [s.price for s in swings if s.kind == "L"]
    highs = [s.price for s in swings if s.kind == "H"]
    if not lows and not highs:  # 확정 주봉 스윙 전무 → honest-None
        return None

    below = [lo for lo in lows if lo < price]
    above = [hi for hi in highs if hi > price]
    support = max(below) if below else None       # 현재가 아래 최근접 = 가장 높은 저점
    resistance = min(above) if above else None      # 현재가 위 최근접 = 가장 낮은 고점
    return WeeklyLevelResult(support=support, resistance=resistance, n_weeks=len(weekly))
