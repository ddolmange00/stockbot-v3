"""P-DYN-1 — conviction(lean) 기반 **승자측 레버 변조** (순수·trade-inert).

설계 SSOT = ``flow_V2/manage/plan.md`` §11-2·§11-4·§7 M-U8/U9.
- 소프트 청산(forecast EXIT → FULL_EXIT) **금지** (2571-trade -0.062R prior).
- lean 은 **임계 변조만**: trail 폭 · BE arm · giveback · time-stop patience · structure_lo raise.
- 하드 불변식 무접촉: raise-only · 1R · anti-martingale · stop_hit 선점.

부호 규약(승자/패자 비대칭):
  ADD  lean → 승자 여유(트레일 넓힘·arm 늦춤·giveback 여유·time 인내)
  EXIT lean → 보호 조임(트레일 타이트·arm 앞당김·giveback 타이트·time 단축) — 전량 soft-exit 아님
  HOLD      → prior 임계 그대로
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from trade.manage.exit_forecast import ForecastLean

__all__ = [
    "ModulatedLevers",
    "modulate_levers",
    "structure_lo_raise_candidate",
]


@dataclass(frozen=True)
class ModulatedLevers:
    """한 틱의 변조 결과(원 prior 대비 effective 임계)."""

    trail_r: float
    chandelier_mult: float | None
    arm_r: float
    giveback_frac: float
    time_stop_stall_bars: int
    lean: ForecastLean


def _finite_pos(x: float | None) -> float | None:
    if x is None or isinstance(x, bool):
        return None
    try:
        v = float(x)
    except (TypeError, ValueError):
        return None
    if not math.isfinite(v) or v <= 0.0:
        return None
    return v


def modulate_levers(
    *,
    lean: ForecastLean,
    trail_r: float,
    chandelier_mult: float | None,
    arm_r: float,
    tp1_r: float,
    giveback_frac: float,
    time_stop_stall_bars: int,
    # prior scales (hand-crafted · shadow-tune)
    add_trail_scale: float = 1.25,
    exit_trail_scale: float = 0.75,
    add_ch_scale: float = 1.15,
    exit_ch_scale: float = 0.85,
    add_arm_scale: float = 1.20,
    exit_arm_scale: float = 0.70,
    arm_floor: float = 0.25,
    add_gb_scale: float = 1.15,
    exit_gb_scale: float = 0.85,
    gb_lo: float = 0.15,
    gb_hi: float = 0.90,
    add_stall_extra: int = 2,
    exit_stall_delta: int = 1,
    stall_floor: int = 2,
) -> ModulatedLevers:
    """lean → effective trail/arm/giveback/time-stop. 입력 prior 검증은 ManageParams 몫."""
    tr = float(trail_r)
    ar = float(arm_r)
    gb = float(giveback_frac)
    stall = int(time_stop_stall_bars)
    ch = chandelier_mult

    if lean is ForecastLean.ADD:
        tr = tr * add_trail_scale
        if ch is not None and math.isfinite(ch) and ch > 0:
            ch = ch * add_ch_scale
        # arm later but always < tp1_r (상태머신 불변식)
        ar = min(ar * add_arm_scale, float(tp1_r) - 1e-9)
        gb = min(gb * add_gb_scale, gb_hi)
        stall = stall + max(0, int(add_stall_extra))
    elif lean is ForecastLean.EXIT:
        tr = tr * exit_trail_scale
        if ch is not None and math.isfinite(ch) and ch > 0:
            ch = ch * exit_ch_scale
        ar = max(ar * exit_arm_scale, arm_floor)
        # still < tp1
        ar = min(ar, float(tp1_r) - 1e-9)
        gb = max(gb * exit_gb_scale, gb_lo)
        stall = max(stall - max(0, int(exit_stall_delta)), stall_floor)
    # HOLD: unchanged

    if not (math.isfinite(tr) and tr > 0):
        tr = float(trail_r)
    if not (math.isfinite(ar) and ar > 0):
        ar = float(arm_r)
    ar = min(ar, float(tp1_r) - 1e-9)
    if not (math.isfinite(gb) and 0.0 < gb < 1.0):
        gb = float(giveback_frac)
    if stall < 1:
        stall = int(time_stop_stall_bars)

    return ModulatedLevers(
        trail_r=tr,
        chandelier_mult=ch,
        arm_r=ar,
        giveback_frac=gb,
        time_stop_stall_bars=stall,
        lean=lean,
    )


def structure_lo_raise_candidate(
    *,
    current_stop: float,
    structure_lo: float | None,
    price: float,
    hold_buffer_frac: float = 0.0,
    stop_below_frac: float = 0.001,
) -> float | None:
    """M-U8: 가격이 structure_lo 위 홀드 중이면 stop 을 structure **아래**로 raise-only.

    반환 = 후보 stop(current 보다 높을 때만) · 아니면 None.
    ``hold_buffer_frac``: price >= structure_lo * (1+buf) 요구(0=터치 허용).
    ``stop_below_frac``: 후보 = structure_lo * (1 - frac) — **structure_lo 자체까지
    올리면 사다리 leg2(=structure_lo) 와 stop 이 충돌**해 stop_ratchet 로 leg2 가
    즉시 해체된다(P-DYN-1 x ladder 상호작용). prior 0.1% 아래 고정.
    """
    slo = _finite_pos(structure_lo)
    px = _finite_pos(price)
    cur = _finite_pos(current_stop)
    if slo is None or px is None or cur is None:
        return None
    if hold_buffer_frac < 0 or not math.isfinite(hold_buffer_frac):
        raise ValueError(f"hold_buffer_frac must be finite >= 0, got {hold_buffer_frac!r}")
    if not (math.isfinite(stop_below_frac) and 0.0 < stop_below_frac < 1.0):
        raise ValueError(
            f"stop_below_frac must be in (0, 1), got {stop_below_frac!r}"
        )
    thr = slo * (1.0 + hold_buffer_frac)
    if px < thr:
        return None
    target = slo * (1.0 - stop_below_frac)
    if target <= cur:
        return None
    return target
