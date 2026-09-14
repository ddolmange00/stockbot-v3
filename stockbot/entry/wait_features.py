"""EB-7 WaitBetter 틱 피처 producer (순수 조립 · trade-inert).

현재 설계 계약 = ``flow_V2/strategy/plan.md``과 ``flow_V2/entry/plan.md``.
v1 활성: LEVEL-GAP · ATR-EXT · RVOL-DECAY · SPREAD · TIME-MIN.
v1 보류(결측=0): HOLD-N · RETEST-TOUCH (완료봉 버스 부재).

발주 0. 상태(rvol_peak·band_entered_at)는 호출부가 보관(reloader in-memory).
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import datetime
from typing import Any

from stockbot.entry.wait_better import (
    WB_ATR_EXT,
    WB_LEVEL_GAP,
    WB_RVOL_DECAY,
    WB_SPREAD,
    WB_TIME_MIN,
    score_atr_ext,
    score_level_gap,
    score_rvol_decay,
    score_time_min,
)

__all__ = [
    "WaitFeatureState",
    "WaitTickContext",
    "build_wait_features",
    "ideal_entry_level",
    "score_spread_bps",
]


@dataclass(frozen=True)
class WaitFeatureState:
    """시나리오 1건의 WaitBetter 세션 상태(재시작 리셋 = 정직 fail-open)."""

    rvol_peak: float | None = None
    band_entered_at: datetime | None = None


@dataclass(frozen=True)
class WaitTickContext:
    """틱 관측 묶음(루프가 이미 가진 값만 — 추가 API 콜 금지)."""

    mark: float | None
    rvol: float | None = None
    atr: float | None = None
    bid: float | None = None
    ask: float | None = None
    vwap: float | None = None
    day_high: float | None = None
    day_low: float | None = None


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


def ideal_entry_level(rec: object) -> float | None:
    """롱 ideal 진입 앵커: band best 우선 · RECLAIM 계열은 vwap 우선 시도.

    entry1_best 부재(구 레코드) → entry1. key_levels.vwap / rec 스냅샷 vwap 은 호출 측
    context.vwap 로 별도 병합 가능 — 여기선 레코드 좌표만.
    """
    # playbook/archetype 힌트: reclaim → candidate_view.key_levels.vwap
    arch = getattr(rec, "archetype", None)
    arch_val = getattr(arch, "value", arch)
    cv = getattr(rec, "candidate_view", None)
    if arch_val == "reclaim" and cv is not None:
        kl = getattr(cv, "key_levels", None)
        v = _finite_pos(getattr(kl, "vwap", None) if kl is not None else None)
        if v is not None:
            return v
    if hasattr(rec, "leg1_band"):
        try:
            band = rec.leg1_band()
            return _finite_pos(band.best)
        except (TypeError, ValueError):  # O-6: EntryBandError(ValueError) + 산술/타입 결손만 — 광역 pass 금지
            pass
    e1b = _finite_pos(getattr(rec, "entry1_best", None))
    if e1b is not None:
        return e1b
    return _finite_pos(getattr(rec, "entry1", None))


def score_spread_bps(
    bid: float | None,
    ask: float | None,
    *,
    max_spread_bps: float = 30.0,
) -> float | None:
    """스프레드 좁을수록 WAIT 기여↑(체결 품질). max 이상이면 0. 부재 → None."""
    b = _finite_pos(bid)
    a = _finite_pos(ask)
    if b is None or a is None or a < b:
        return None
    if not (math.isfinite(max_spread_bps) and max_spread_bps > 0):
        raise ValueError(f"max_spread_bps must be > 0, got {max_spread_bps!r}")
    mid = 0.5 * (a + b)
    if mid <= 0:
        return None
    spread_bps = (a - b) / mid * 10_000.0
    if spread_bps >= max_spread_bps:
        return 0.0
    return max(0.0, min(1.0, 1.0 - spread_bps / max_spread_bps))


def build_wait_features(
    rec: object,
    ctx: WaitTickContext,
    *,
    now: datetime,
    state: WaitFeatureState | None = None,
    rvol_decay_k: float = 0.7,
    time_t0_sec: float = 30.0,
    max_spread_bps: float = 30.0,
    in_entry_zone: bool = False,
) -> tuple[dict[str, float | None], WaitFeatureState]:
    """틱 1회 피처 조립 + 상태 갱신.

    ``in_entry_zone``: 호출부가 band 안 여부를 알면 True 로 넘겨 TIME_MIN entered_at 스탬프.
    (미지 = False → TIME 결측 유지 until first true).
    반환 features 값은 이미 [0,1] 스케일 또는 None(evaluate_wait_better 가 0 기여).
    """
    st = state or WaitFeatureState()
    mark = _finite_pos(ctx.mark)
    rvol = ctx.rvol if ctx.rvol is not None and math.isfinite(float(ctx.rvol)) else None
    if rvol is not None and rvol < 0:
        rvol = None

    # rvol peak (세션 내 최고)
    peak = st.rvol_peak
    if rvol is not None and (peak is None or rvol > peak):
        peak = float(rvol)

    # band 진입 시각
    entered = st.band_entered_at
    if in_entry_zone and entered is None:
        entered = now

    new_state = WaitFeatureState(rvol_peak=peak, band_entered_at=entered)

    ideal = ideal_entry_level(rec)
    # reclaim: context vwap 가 있으면 ideal 보강
    if ideal is None and ctx.vwap is not None:
        ideal = _finite_pos(ctx.vwap)
    level_for_atr = _finite_pos(getattr(rec, "entry1", None)) or ideal

    level_gap = score_level_gap(mark, ideal)
    atr_ext = score_atr_ext(mark, level_for_atr, ctx.atr)
    rvol_decay = score_rvol_decay(rvol, peak, k=rvol_decay_k)
    spread = score_spread_bps(ctx.bid, ctx.ask, max_spread_bps=max_spread_bps)

    t_in: float | None = None
    if entered is not None:
        t_in = max(0.0, (now - entered).total_seconds())
    time_s = score_time_min(t_in, t0_sec=time_t0_sec)

    features: dict[str, float | None] = {
        WB_LEVEL_GAP: level_gap,
        WB_ATR_EXT: atr_ext,
        WB_RVOL_DECAY: rvol_decay,
        WB_SPREAD: spread,
        WB_TIME_MIN: time_s,
        # v1 보류 축: 명시 부재(evaluate 시 0 기여)
    }
    return features, new_state


def features_for_evaluate(features: dict[str, float | None]) -> dict[str, Any]:
    """evaluate_wait_better 입력: None 키는 그대로 두어 결측=0 경로 사용."""
    return dict(features)
