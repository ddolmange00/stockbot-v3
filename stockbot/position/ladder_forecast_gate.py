"""M-U7 — 계획 사다리(2차 leg) · VOLUME_GONE 의 exit-forecast 게이트 (순수).

설계 SSOT = ``flow_V2/manage/plan.md`` §3·§7 M-U7 · §11-4 #12.
문제:
  1) VOLUME_GONE = rvol < floor 단독 reap → 저거래 흔들기 회복 기회 삭제
  2) leg2 체결 = 가격-only → 약세 중 물타기(의사 martingale)

해법(prior-first·demote-only on 위험 측):
  · VOLUME_GONE: rvol 건조 **AND** (EXIT lean **OR** 축 부족) 일 때만 reap.
    HOLD/ADD + 다축 관측 → 대기 leg 유지(흔들기 생존).
  · leg2/early fill: EXIT lean 이면 **체결 보류**(취소 아님·가격 재평가).
    소프트 전량청산 금지 유지(-0.062R prior).

발주 0. shared/quant.limit_reaper 와 분리(manage 의존 방향 보존).
"""
from __future__ import annotations

import math

from stockbot.position.exit_forecast import (
    ExitForecast,
    ExitForecastParams,
    ForecastLean,
    compute_exit_forecast,
)
from stockbot.position.models import ManageContext, Position, PositionState
from stockbot.shared.quant.limit_reaper import ReapDecision, decide_volume_gone

__all__ = [
    "evaluate_ladder_forecast",
    "scratch_position_for_forecast",
    "should_allow_ladder_leg_add",
    "should_reap_volume_gone_forecast",
]

_NO_REAP = ReapDecision(should_reap=False, trigger=None, detail="")


def scratch_position_for_forecast(
    *,
    price: float,
    entry_price: float | None,
    stop: float | None,
    structure_lo: float | None,
) -> Position | None:
    """포지션 부재(leg1 전 pending) 시 forecast 용 최소 Position. 계약 위반 시 None."""
    if not (math.isfinite(price) and price > 0):
        return None
    e = entry_price if entry_price is not None and math.isfinite(entry_price) and entry_price > 0 else price
    s: float | None = None
    if stop is not None and math.isfinite(stop) and 0 < stop < e:
        s = float(stop)
    elif structure_lo is not None and math.isfinite(structure_lo) and 0 < structure_lo < e:
        s = float(structure_lo) * 0.99  # 구조 아래 버퍼 근사
    else:
        s = e * 0.95
    if s >= e:
        s = e * 0.99
    psr = e - s
    if psr <= 0:
        return None
    slo = structure_lo if structure_lo is not None and math.isfinite(structure_lo) and structure_lo > 0 else None
    try:
        return Position(
            run_id="_ladder_fc",
            symbol="_",
            entry_price=e,
            initial_stop=s,
            per_share_risk=psr,
            qty_initial=1,
            qty_open=1,
            current_stop=s,
            high_water_price=max(e, price),
            state=PositionState.INITIAL_RISK,
            structure_lo=slo,
        )
    except Exception:
        return None


def evaluate_ladder_forecast(
    *,
    price: float,
    rvol: float | None = None,
    rsi: float | None = None,
    vwap: float | None = None,
    day_high: float | None = None,
    day_low: float | None = None,
    regime_state: str | None = None,
    position: Position | None = None,
    entry_price: float | None = None,
    stop: float | None = None,
    structure_lo: float | None = None,
    params: ExitForecastParams | None = None,
) -> ExitForecast | None:
    """축+좌표 → ExitForecast. 좌표 부재/비유한 → None(게이트 fail-open 쪽)."""
    pos = position
    if pos is None:
        pos = scratch_position_for_forecast(
            price=price, entry_price=entry_price, stop=stop, structure_lo=structure_lo,
        )
    if pos is None:
        return None
    if not (math.isfinite(price) and price > 0):
        return None
    ctx = ManageContext(
        last_price=price,
        data_ok=True,
        rvol=rvol,
        rsi=rsi,
        vwap=vwap,
        day_high=day_high,
        day_low=day_low,
        regime_state=regime_state,
    )
    return compute_exit_forecast(pos, ctx, params)


def should_reap_volume_gone_forecast(
    *,
    rvol: float | None,
    rvol_floor: float,
    lean: ForecastLean | None,
    n_axes: int,
    forecast_gated: bool = True,
    min_axes_for_override: int = 2,
) -> ReapDecision:
    """VOLUME_GONE + forecast 오버라이드.

    forecast_gated=False → 구거동(rvol 단독).
    lean None(forecast 산출 실패) → 구거동(fail-closed on cancel? 구거동 reap = 보수 취소).
    """
    base = decide_volume_gone(rvol=rvol, rvol_floor=rvol_floor)
    if not base.should_reap:
        return base
    if not forecast_gated:
        return base
    if lean is None:
        return base  # 좌표/축 불능 → 단독 volume 판정 유지
    if lean is ForecastLean.EXIT:
        return base
    if lean is ForecastLean.ADD:
        return _NO_REAP
    # HOLD: 다축 관측이 있으면 "흔들기 가능" → 유지; 축 부족이면 구 volume_gone
    if n_axes >= min_axes_for_override:
        return _NO_REAP
    return base


def should_allow_ladder_leg_add(
    *,
    lean: ForecastLean | None,
    forecast_gated: bool = True,
) -> bool:
    """leg2 / early advance 체결 허용. EXIT lean 만 차단(demote-only).

    lean None → 허용(fail-open to prior 가격-only — 축 부재로 사다리 전멸 방지).
    """
    if not forecast_gated:
        return True
    if lean is None:
        return True
    return lean is not ForecastLean.EXIT
