"""Triple-barrier first-touch labeling (T3/AB-0001 측정 프리미티브, López de Prado).

V3의 forward 측정(reject_tracker `compute_forward_windows`, tag_verdict)은 윈도우 내 **최대 상승**
(window-max)을 잡는다 — 이는 낙관 편향이다: "고점에서 팔았다면"을 가정해, 그 전에 스톱이 먼저 깨졌을
경우를 무시한다. 진짜 "이 진입이 통했나"는 **세 배리어 중 무엇이 먼저 닿았나**로 라벨해야 한다:
  - 상단(profit target, +%)  ← 먼저 닿으면 익절 성공
  - 하단(stop, -%)           ← 먼저 닿으면 손절(고점은 무의미)
  - 수직(time/max bars)      ← 둘 다 안 닿으면 시간 만료(마지막 종가 수익률)

같은 봉이 상·하단을 모두 관통하면(intrabar 모호) **보수적으로 하단(adverse) 먼저**로 라벨한다 —
롱 기준 최악 가정. first-touch는 봉의 **순서**가 필요하므로 일봉 high/low만으로는 불가(순서 모름);
분봉/체결 경로 또는 backtest 리플레이가 소비처(다음 슬라이스). 비용 차감은 호출자 책임(cost_model,
`is_missed`와 동일한 관심사 분리).

순수: stdlib only, no upward imports (engine/shared/ dependency rule). lookahead 0(봉 순서대로만 본다).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass
from enum import StrEnum


class TouchLabel(StrEnum):
    UPPER = "upper"        # 상단(익절) 먼저 닿음
    LOWER = "lower"        # 하단(손절) 먼저 닿음
    VERTICAL = "vertical"  # 둘 다 안 닿고 시간 만료
    NONE = "none"          # 평가할 봉 없음(데이터 부재)


@dataclass(frozen=True)
class Barriers:
    """롱 진입 기준 세 배리어. 비율은 % (entry 대비). 적어도 하나의 horizontal + 수직 필요."""

    upper_pct: float | None   # +% 익절(예: 5.0). None = 상단 없음
    lower_pct: float | None    # -% 손절(예: -3.0, 음수). None = 하단 없음
    max_bars: int              # 수직 배리어 = 최대 봉 수(>=1)

    def __post_init__(self) -> None:
        if self.upper_pct is not None and not (math.isfinite(self.upper_pct) and self.upper_pct > 0):
            raise ValueError(f"upper_pct must be a positive %, got {self.upper_pct!r}")
        if self.lower_pct is not None and not (math.isfinite(self.lower_pct) and -100.0 < self.lower_pct < 0.0):
            # -100% 이하면 lower_level<=0 = KR 주가가 절대 못 닿음 = 스톱 silent 비활성(Codex LOW).
            raise ValueError(f"lower_pct must be in (-100, 0) %, got {self.lower_pct!r}")
        if self.upper_pct is None and self.lower_pct is None:
            raise ValueError("at least one of upper_pct / lower_pct must be set")
        if not isinstance(self.max_bars, int) or self.max_bars < 1:
            raise ValueError(f"max_bars must be int >= 1, got {self.max_bars!r}")


@dataclass(frozen=True)
class BarrierOutcome:
    label: TouchLabel
    return_pct: float    # signed % at the touch (GROSS — caller subtracts round-trip cost)
    touch_index: int     # 0-based bar index of the TIME the outcome resolved; -1 if NONE.
    #                      UPPER/LOWER = the bar that touched; VERTICAL = horizon-1 (time barrier),
    #                      priced at the last valid close <= horizon-1 (Codex: t1 = vertical time).


def _finite(x: float) -> bool:
    return isinstance(x, (int, float)) and not isinstance(x, bool) and math.isfinite(x)


def first_touch(
    entry_price: float,
    highs: Sequence[float],
    lows: Sequence[float],
    closes: Sequence[float],
    barriers: Barriers,
    *,
    opens: Sequence[float] | None = None,
) -> BarrierOutcome:
    """진입 후 봉 경로(순서대로) → 어느 배리어가 먼저 닿았나 + 그 시점 수익률(%).

    highs/lows/closes 는 진입 **이후** 봉의 동일 길이 병렬 수열(시간 오름차순). entry_price 기준.

    보수성(롱, Codex 검수 반영):
    - **알려진 손절은 항상 존중**: low가 유한하고 lower_level 이하면, high가 깨졌어도 LOWER(낙관 금지).
    - intrabar 상·하단 동시 관통 = LOWER(adverse) 우선.
    - **UPPER는 손절을 배제할 수 있을 때만**: high 유한 and (하단 없음 or low 유한[해당 봉서 미접촉]).
      lower_level 있는데 low가 깨져 stop을 배제 못 하면, high가 상단 닿아도 UPPER 라벨 보류(continue).
    - close가 유한하면 high/low 깨짐과 무관하게 terminal close로 추적(vertical 가격 출처).
    - 어떤 horizontal도 horizon 내 미접촉 → VERTICAL: touch_index=horizon-1(시간 배리어),
      수익률=마지막 유효 close. 유효 close 전무 → NONE. 봉 0개 → NONE.

    ``opens`` (optional, deep-review 2026-06-10 MAJOR — 갭스루 체결가 정직화): LOWER 터치 봉의
    시가가 이미 lower_level 이하면(갭다운 스루) 실체결가는 스톱가가 아니라 **그 시가**(또는 그 이하)
    — 수익률을 lower_pct가 아닌 시가 기준으로 기재한다(항상 ≤ lower_pct = 보수 방향만). UPPER의
    갭업 스루는 target보다 *좋게* 체결되므로 target 기재가 이미 보수적 → 변경 없음(비대칭 의도).
    opens 미제공 = 기존 동작(스톱 레벨 기재; 일봉 OHLC의 봉-단위 한계 명시). 길이는 동일해야 한다.
    """
    if not (_finite(entry_price) and entry_price > 0):
        raise ValueError(f"entry_price must be finite > 0, got {entry_price!r}")
    n = len(highs)
    if not (len(lows) == n and len(closes) == n):
        raise ValueError("highs/lows/closes must be equal length")
    if opens is not None and len(opens) != n:
        raise ValueError("opens must match highs/lows/closes length when provided")
    if n == 0:
        return BarrierOutcome(TouchLabel.NONE, 0.0, -1)

    upper_level = entry_price * (1 + barriers.upper_pct / 100.0) if barriers.upper_pct is not None else None
    lower_level = entry_price * (1 + barriers.lower_pct / 100.0) if barriers.lower_pct is not None else None

    horizon = min(n, barriers.max_bars)
    last_valid_close: float | None = None
    for i in range(horizon):
        h, low, c = highs[i], lows[i], closes[i]
        # terminal close 추적은 high/low 유효성과 독립(Codex MEDIUM #2)
        if _finite(c):
            last_valid_close = c
        # 알려진 손절(adverse) 우선 — high 깨졌어도 존중(Codex HIGH #1)
        if lower_level is not None and _finite(low) and low <= lower_level:
            # 갭스루 정직화: 시가가 이미 스톱 이하면 실체결 ≈ 시가(스톱가 체결 불가) — 더 나쁜
            # 쪽만 반영(min), 낙관 방향 변경 없음. opens 미제공/비유한 → 기존 스톱 레벨 기재.
            ret = float(barriers.lower_pct)
            if opens is not None:
                o = opens[i]
                if _finite(o) and o <= lower_level:
                    ret = min(ret, (o - entry_price) / entry_price * 100.0)
            return BarrierOutcome(TouchLabel.LOWER, ret, i)
        # UPPER는 손절 배제 가능할 때만(low 깨져 stop 불확실하면 보류)
        if (
            upper_level is not None and _finite(h) and h >= upper_level
            and (lower_level is None or _finite(low))
        ):
            return BarrierOutcome(TouchLabel.UPPER, float(barriers.upper_pct), i)

    # 수직 배리어: 시간은 horizon-1에 만료, 가격은 마지막 유효 close(Codex MEDIUM #3)
    if last_valid_close is None:
        return BarrierOutcome(TouchLabel.NONE, 0.0, -1)
    ret = (last_valid_close - entry_price) / entry_price * 100.0
    return BarrierOutcome(TouchLabel.VERTICAL, ret, horizon - 1)
