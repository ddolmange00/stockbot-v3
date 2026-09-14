"""#6 역신호 · #16/#17 동적 TP · #20 스타일 승격 — 순수 판정 (trade-inert).

설계 SSOT = ``flow_V2/manage/plan.md`` §11-4·§11-7.
- #6: EXIT lean 이어도 **패자(dead money)만** 전량 청산 — 승자 soft-exit 금지(-0.062R prior).
- #16/#17: conviction lean 으로 TP 거리·부분비율 변조(arm_r < tp1_r 유지).
- #20: 수익 단타만 DAY→SWING 승격 제안(손실 전환 금지·red line).

발주 0. 하드 SL·raise-only·1R 무접촉.
"""
from __future__ import annotations

import math
from dataclasses import dataclass

from stockbot.position.exit_forecast import ForecastLean

__all__ = [
    "DynamicTpLadder",
    "modulate_tp_ladder",
    "should_promote_to_swing",
    "should_reverse_signal_exit",
]


def should_reverse_signal_exit(
    *,
    lean: ForecastLean,
    mfe_r: float,
    structure_broken: bool,
    n_axes: int,
    min_mfe_r: float = 0.5,
    min_axes: int = 2,
    enabled: bool = True,
) -> bool:
    """#6 역신호 전량 청산 게이트.

    EXIT lean ∧ structure 붕괴 ∧ MFE < min(패자) ∧ 다축 관측.
    승자(mfe >= min) 는 절대 이 경로로 안 나감(비대칭).
    """
    if not enabled:
        return False
    if lean is not ForecastLean.EXIT:
        return False
    if not structure_broken:
        return False
    if not (math.isfinite(mfe_r) and mfe_r < min_mfe_r):
        return False
    return n_axes >= min_axes


@dataclass(frozen=True)
class DynamicTpLadder:
    tp1_r: float
    tp1_fraction: float
    tp2_r: float
    tp2_fraction: float


def modulate_tp_ladder(
    *,
    lean: ForecastLean,
    tp1_r: float,
    tp1_fraction: float,
    tp2_r: float,
    tp2_fraction: float,
    arm_r: float,
    # prior scales
    add_tp1_r_scale: float = 1.15,
    exit_tp1_r_scale: float = 0.85,
    add_frac_scale: float = 0.85,
    exit_frac_scale: float = 1.15,
    add_tp2_r_scale: float = 1.10,
    exit_tp2_r_scale: float = 0.90,
    frac_lo: float = 0.15,
    frac_hi: float = 1.0,
) -> DynamicTpLadder:
    """#16/#17 lean → effective TP 거리·부분비율. arm_r < tp1_r 불변 강제."""
    t1 = float(tp1_r)
    f1 = float(tp1_fraction)
    t2 = float(tp2_r)
    f2 = float(tp2_fraction)
    ar = float(arm_r)

    if lean is ForecastLean.ADD:
        t1 = t1 * add_tp1_r_scale
        f1 = f1 * add_frac_scale
        t2 = t2 * add_tp2_r_scale
        f2 = f2 * add_frac_scale
    elif lean is ForecastLean.EXIT:
        t1 = t1 * exit_tp1_r_scale
        f1 = f1 * exit_frac_scale
        t2 = t2 * exit_tp2_r_scale
        f2 = f2 * exit_frac_scale

    # clamp fractions (1.0 허용 = TP1 전량 청산 의도 prior 보존)
    f1 = max(frac_lo, min(frac_hi, f1))
    f2 = max(frac_lo, min(frac_hi, f2))
    # tp1 > arm (상태머신)
    t1 = max(t1, ar + 1e-6)
    # tp2 > tp1
    t2 = max(t2, t1 + 1e-6)
    if not (math.isfinite(t1) and t1 > 0):
        t1 = float(tp1_r)
    if not (math.isfinite(t2) and t2 > 0):
        t2 = float(tp2_r)
    return DynamicTpLadder(tp1_r=t1, tp1_fraction=f1, tp2_r=t2, tp2_fraction=f2)


def should_promote_to_swing(
    *,
    style_at_entry: str | None,
    mfe_r: float,
    lean: ForecastLean,
    bars_held: int | None,
    min_mfe_r: float = 1.0,
    min_bars_held: int = 0,
    require_add_lean: bool = True,
    enabled: bool = True,
) -> bool:
    """#20 단타→스윙 승격 게이트.

    style DAY(or intraday) ∧ MFE >= thr ∧ (ADD lean if required) ∧ bars_held >= min.
    손실(mfe < thr)·SWING 이미·style 미상·bars_held None(미배선) → False.

    ``min_bars_held`` 기본 0: 진입일(``bars_held=0``) 당일 승격 허용 — 단타는 EOD 컷이라
    min>=1 이면 승격이 EOD에 가로채져 불발한다. bars_held 자체는 여전히 필수(None 거부).
    """
    if not enabled:
        return False
    st = (style_at_entry or "").strip().upper()
    if st not in ("DAY", "INTRADAY"):
        return False
    if not (math.isfinite(mfe_r) and mfe_r >= min_mfe_r):
        return False
    if require_add_lean and lean is not ForecastLean.ADD:
        return False
    return bars_held is not None and bars_held >= min_bars_held
