"""피보나치 되돌림/확장 지지·저항 레벨 (멀티TF 레벨 맵 L-3).

설계 = flow/13 S0D §2 L-3 · research/03 E1 §5(피보나치). 최근 확정 상승 임펄스(마지막 확정
swing-low → 그 뒤 확정 swing-high)에서 되돌림 38.2/50/61.8%(현재가 아래 = support 후보)와 확장
127.2/161.8%(현재가 위 = resistance/target 후보)를 산출한다. 코드상 완전 부재(research/04 I1 §4 grep 0).

임펄스 선택(자의성 축소 — research/03 E1 §5 실패모드 "스윙 선택 자의성"):
  - 마지막 확정 swing-low(시작) → 그 **뒤**의 마지막 확정 swing-high(끝). low 뒤에 high 가 없으면 임펄스
    미형성 → None.
  - 진폭(high-low) >= min_impulse_atr x ATR14 여야 유효(사소 스윙 배제). 미달 → None.

방출: 현재가 아래 최근접 되돌림 1개 = support, 위 최근접(되돌림 중 위가 없으면 확장) 1개 = resistance.
[합의] research/03 E1 §5: **단독 사용 금지 — 반드시 다른 소스와 confluence 확인**. CONTEXT role
(playbook 미방출) — 진입 트리거 주장 안 함.

honest-None: 임펄스 부재·진폭 미달·현재가/atr 유효성 실패면 None(날조 금지).
look-ahead-safe: detect_swings 확정 스윙만(trailing active leg 제외) + ATR/현재가 완료봉 파생.

scanner-side·trade-inert·family={}. 레벨은 어댑터가 **네임스페이스 키**(fib_support/fib_resistance)로
방출 — L-6 멀티TF 병합기(후속 슬라이스)가 의도적으로 소비할 원료이며, plain S/R·activation·무효화
veto 무접촉(검수 F1).
"""
from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass, field

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.structure.producers._swings import detect_swings

# engine_votes 태그(import 가능 상수 — cohort 측정축, 랭킹 inert).
FIB_LEVEL_PRESENT = "FIB_LEVEL_PRESENT"      # 되돌림/확장 지지·저항 중 하나 이상 산출
FIB_LEVEL_ABSENT = "FIB_LEVEL_ABSENT"        # 임펄스 있으나 현재가 근방 레벨 없음
FIB_LEVEL_TAGS: tuple[str, ...] = (FIB_LEVEL_PRESENT, FIB_LEVEL_ABSENT)

# 신뢰 3레벨(research/03 E1 §5: 38.2/50/61.8, 50은 관행). 확장(목표) 127.2/161.8.
_RETRACEMENTS: tuple[float, ...] = (0.382, 0.5, 0.618)
_EXTENSIONS: tuple[float, ...] = (1.272, 1.618)


@dataclass(frozen=True)
class FibLevelParams:
    """피보나치 임계 — 문헌 prior 초기값(research/03 E1 §5, shadow 성과로 조정·prior-first)."""

    retracements: tuple[float, ...] = _RETRACEMENTS   # 되돌림 비율(현재가 아래=support 후보)
    extensions: tuple[float, ...] = _EXTENSIONS        # 확장 비율(현재가 위=resistance 후보)
    min_impulse_atr: float = 3.0                       # 임펄스 진폭 >= 이 x ATR14(사소 스윙 배제)

    def __post_init__(self) -> None:
        for name in ("retracements", "extensions"):
            ratios = getattr(self, name)
            if not ratios:
                raise ValueError(f"FibLevelParams.{name} must be non-empty")
            for r in ratios:
                if isinstance(r, bool) or not isinstance(r, (int, float)):
                    raise ValueError(f"FibLevelParams.{name} must be numbers, got {r!r}")
                if not math.isfinite(float(r)) or float(r) <= 0.0:
                    raise ValueError(f"FibLevelParams.{name} must be finite > 0, got {r!r}")
        v = self.min_impulse_atr
        if isinstance(v, bool) or not isinstance(v, (int, float)):
            raise ValueError(f"FibLevelParams.min_impulse_atr must be a number, got {v!r}")
        if not math.isfinite(float(v)) or float(v) <= 0.0:
            raise ValueError(f"FibLevelParams.min_impulse_atr must be finite > 0, got {v!r}")


@dataclass(frozen=True)
class FibLevelResult:
    """최근 임펄스 기준 현재가 근방 피보나치 지지/저항(원). 없으면 해당 필드 None."""

    support: float | None                  # 현재가 아래 최근접 되돌림 레벨
    resistance: float | None                # 현재가 위 최근접 되돌림/확장 레벨
    swing_low: float                        # 임펄스 시작(진단)
    swing_high: float                       # 임펄스 끝(진단)
    all_levels: list[float] = field(default_factory=list)  # 산출된 전 되돌림+확장(진단)


def compute_fibonacci_levels(
    daily_bars: Sequence[DailyBarLike],
    *,
    price: float,
    atr: float,
    params: FibLevelParams | None = None,
) -> FibLevelResult | None:
    """완료 일봉(oldest first)에서 최근 확정 상승 임펄스 → 피보나치 되돌림/확장 산출.

    None(전체): 유효하지 않은 price/atr·손상 일봉·임펄스 미형성·진폭 미달.
    부분(한쪽만 None): 현재가 아래 되돌림 없음 → support=None, 위 되돌림/확장 없음 → resistance=None.
    """
    p = params or FibLevelParams()
    if not (isinstance(price, (int, float)) and not isinstance(price, bool)
            and math.isfinite(price) and price > 0):
        return None
    if not (isinstance(atr, (int, float)) and not isinstance(atr, bool)
            and math.isfinite(atr) and atr > 0):
        return None
    if not bars_finite_valid(daily_bars):
        return None

    swings = detect_swings(daily_bars)
    # 최근 상승 임펄스: 마지막 확정 swing-low → 그 뒤 마지막 확정 swing-high.
    last_low_idx = _last_index(swings, "L")
    if last_low_idx is None:
        return None
    swing_low = swings[last_low_idx].price
    highs_after = [s.price for s in swings[last_low_idx + 1 :] if s.kind == "H"]
    if not highs_after:  # low 뒤에 확정 high 없음 → 임펄스 미형성
        return None
    swing_high = highs_after[-1]

    span = swing_high - swing_low
    if span <= 0 or span < p.min_impulse_atr * atr:  # 진폭 미달/퇴화 → honest-None
        return None

    # 되돌림: high 아래로 span x ratio 만큼 내려온 지지 후보(상승추세 되돌림, research/03 E1 §5).
    retr = [swing_high - span * r for r in p.retracements]
    # 확장: high 위로 span x (ratio-1) 만큼 투영한 목표 후보.
    ext = [swing_low + span * r for r in p.extensions]
    all_levels = [lv for lv in (retr + ext) if math.isfinite(lv) and lv > 0]
    if not all_levels:
        return None

    below = [lv for lv in retr if math.isfinite(lv) and 0 < lv < price]
    above = [lv for lv in (retr + ext) if math.isfinite(lv) and lv > price]
    support = max(below) if below else None       # 아래 최근접 되돌림
    resistance = min(above) if above else None      # 위 최근접 되돌림/확장
    return FibLevelResult(
        support=support,
        resistance=resistance,
        swing_low=swing_low,
        swing_high=swing_high,
        all_levels=all_levels,
    )


def _last_index(swings: Sequence, kind: str) -> int | None:
    for i in range(len(swings) - 1, -1, -1):
        if swings[i].kind == kind:
            return i
    return None
