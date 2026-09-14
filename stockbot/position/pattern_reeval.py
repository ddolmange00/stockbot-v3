"""보유 중 차트패턴 실시간 재판정 (pure · trade-inert).

스캔 슬롯 전용 어댑터(``chart_patterns.py``)를 보유 경로에서 재사용하기 위한 순수 레이어.
완료 일봉만 입력(오늘 partial 제외 = caller 책임 · look-ahead 금지). IO/발주 0.

현재 설계 계약 = ``flow_V2/manage/plan.md``의 Rescenario 절.
measured-move 공식 = 어댑터 ``_measured_move_target`` 과 동일 SSOT.
"""
from __future__ import annotations

import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from enum import StrEnum

from stockbot.strategies.signals.specialists._util import DailyBarLike
from stockbot.strategies.signals.specialists.adapters._helpers import _measured_move_target
from stockbot.strategies.signals.specialists.ascending_triangle import detect_ascending_triangle
from stockbot.strategies.signals.specialists.bull_flag import detect_bull_flag
from stockbot.strategies.signals.specialists.double_bottom import detect_double_bottom
from stockbot.strategies.signals.specialists.double_top import detect_double_top
from stockbot.strategies.signals.specialists.head_shoulders_top import detect_head_shoulders_top
from stockbot.strategies.signals.specialists.rectangle_breakout import detect_rectangle_breakout
from stockbot.strategies.signals.specialists.vcp import detect_vcp

__all__ = [
    "PatternHit",
    "PatternHitStatus",
    "PatternReevalSnapshot",
    "reeval_patterns",
]


class PatternHitStatus(StrEnum):
    DETECTED = "detected"
    NEAR = "near"
    FALSE = "false"
    NOT_EVALUATED = "not_evaluated"


@dataclass(frozen=True)
class PatternHit:
    """단일 엔진 재판정 결과."""

    engine: str
    tag: str
    status: PatternHitStatus
    support: float | None = None
    resistance: float | None = None
    pattern_target: float | None = None
    bullish: bool = True  # False = bearish risk / topping


@dataclass(frozen=True)
class PatternReevalSnapshot:
    """보유 종목 1회 패턴 재판정 스냅샷(manage ctx 주입용)."""

    hits: tuple[PatternHit, ...]
    primary: PatternHit | None  # 최우선 bullish DETECTED 또는 NEAR
    bearish_risk: bool
    primary_support: float | None
    primary_resistance: float | None
    primary_target: float | None
    n_bullish_evaluated: int  # DETECTED+NEAR+FALSE (NOT_EVAL 제외)
    n_bullish_alive: int  # DETECTED+NEAR


def _pos(v: float | None) -> float | None:
    if v is None:
        return None
    if math.isfinite(v) and v > 0:
        return float(v)
    return None


def _hit_bull(
    engine: str,
    tag: str,
    *,
    detected: bool,
    near: bool,
    support: float,
    resistance: float,
    pattern_target: float | None,
) -> PatternHit:
    if detected:
        status = PatternHitStatus.DETECTED
    elif near:
        status = PatternHitStatus.NEAR
    else:
        status = PatternHitStatus.FALSE
    return PatternHit(
        engine=engine,
        tag=tag,
        status=status,
        support=_pos(support),
        resistance=_pos(resistance),
        pattern_target=_pos(pattern_target),
        bullish=True,
    )


def _eval_vcp(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_vcp(bars)
    if r is None:
        return PatternHit("vcp_engine", "VCP", PatternHitStatus.NOT_EVALUATED)
    # 어댑터 정합: is_vcp → DETECTED(+ levels), near_pivot 은 부가 태그(상태 세분은 후속).
    return _hit_bull(
        "vcp_engine", "VCP",
        detected=bool(r.is_vcp), near=False,
        support=r.base_low, resistance=r.pivot_price, pattern_target=None,
    )


def _eval_rectangle(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_rectangle_breakout(bars)
    if r is None:
        return PatternHit("rectangle_breakout_engine", "RECTANGLE", PatternHitStatus.NOT_EVALUATED)
    target = _measured_move_target(r.box_top, r.box_top - r.box_bottom)
    return _hit_bull(
        "rectangle_breakout_engine", "RECTANGLE",
        detected=r.is_rectangle_breakout, near=r.near_breakout,
        support=r.box_bottom, resistance=r.box_top, pattern_target=target,
    )


def _eval_bull_flag(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_bull_flag(bars)
    if r is None:
        return PatternHit("bull_flag_engine", "BULL_FLAG", PatternHitStatus.NOT_EVALUATED)
    target = _measured_move_target(r.flag_upper, r.pole_move)
    return _hit_bull(
        "bull_flag_engine", "BULL_FLAG",
        detected=r.is_bull_flag, near=r.near_breakout,
        support=r.flag_lower, resistance=r.flag_upper, pattern_target=target,
    )


def _eval_asc_triangle(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_ascending_triangle(bars)
    if r is None:
        return PatternHit("ascending_triangle_engine", "ASC_TRIANGLE", PatternHitStatus.NOT_EVALUATED)
    target = _measured_move_target(r.resistance, r.early_range_pct * r.resistance)
    return _hit_bull(
        "ascending_triangle_engine", "ASC_TRIANGLE",
        detected=r.is_ascending_triangle, near=r.near_resistance,
        support=r.support, resistance=r.resistance, pattern_target=target,
    )


def _eval_double_bottom(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_double_bottom(bars)
    if r is None:
        return PatternHit("double_bottom_engine", "DOUBLE_BOTTOM", PatternHitStatus.NOT_EVALUATED)
    target = _measured_move_target(
        r.neckline_price, r.neckline_price - r.support_price,
    )
    return _hit_bull(
        "double_bottom_engine", "DOUBLE_BOTTOM",
        detected=r.is_double_bottom, near=r.near_neckline,
        support=r.support_price, resistance=r.neckline_price, pattern_target=target,
    )


def _eval_double_top(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_double_top(bars)
    if r is None:
        return PatternHit(
            "double_top_engine", "DOUBLE_TOP", PatternHitStatus.NOT_EVALUATED, bullish=False,
        )
    if r.is_double_top:
        status = PatternHitStatus.DETECTED
    elif r.near_neckline:
        status = PatternHitStatus.NEAR
    else:
        status = PatternHitStatus.FALSE
    return PatternHit(
        engine="double_top_engine",
        tag="DOUBLE_TOP",
        status=status,
        support=_pos(r.neckline_price),
        resistance=_pos(r.resistance_price),
        pattern_target=None,
        bullish=False,
    )


def _eval_hs_top(bars: Sequence[DailyBarLike]) -> PatternHit:
    r = detect_head_shoulders_top(bars)
    if r is None:
        return PatternHit(
            "head_shoulders_top_engine", "HS_TOP", PatternHitStatus.NOT_EVALUATED, bullish=False,
        )
    if r.is_hs_top:
        status = PatternHitStatus.DETECTED
    elif r.near_neckline:
        status = PatternHitStatus.NEAR
    else:
        status = PatternHitStatus.FALSE
    return PatternHit(
        engine="head_shoulders_top_engine",
        tag="HS_TOP",
        status=status,
        support=_pos(r.neckline_price),
        resistance=_pos(r.resistance_price),
        pattern_target=None,
        bullish=False,
    )


# v1 코어 세트(비용·결정론). 확장 = 동일 시그니처로 추가.
_BULLISH_EVALS: tuple[Callable[[Sequence[DailyBarLike]], PatternHit], ...] = (
    _eval_rectangle,
    _eval_bull_flag,
    _eval_asc_triangle,
    _eval_double_bottom,
    _eval_vcp,
)
_BEARISH_EVALS: tuple[Callable[[Sequence[DailyBarLike]], PatternHit], ...] = (
    _eval_double_top,
    _eval_hs_top,
)


def _pick_primary(hits: Sequence[PatternHit]) -> PatternHit | None:
    """bullish DETECTED 우선, 없으면 NEAR. 동급이면 pattern_target 큰 쪽·없으면 resistance."""
    alive = [
        h for h in hits
        if h.bullish and h.status in (PatternHitStatus.DETECTED, PatternHitStatus.NEAR)
    ]
    if not alive:
        return None

    def _key(h: PatternHit) -> tuple[int, float, float]:
        rank = 0 if h.status is PatternHitStatus.DETECTED else 1
        tgt = h.pattern_target if h.pattern_target is not None else -1.0
        res = h.resistance if h.resistance is not None else -1.0
        return (rank, -tgt, -res)

    return min(alive, key=_key)


def reeval_patterns(bars: Sequence[DailyBarLike] | None) -> PatternReevalSnapshot:
    """완료 일봉으로 차트패턴 재판정. bars None/빈 → 전부 NOT_EVAL 빈 스냅샷(honest)."""
    if not bars:
        return PatternReevalSnapshot(
            hits=(),
            primary=None,
            bearish_risk=False,
            primary_support=None,
            primary_resistance=None,
            primary_target=None,
            n_bullish_evaluated=0,
            n_bullish_alive=0,
        )

    hits: list[PatternHit] = []
    for fn in _BULLISH_EVALS:
        hits.append(fn(bars))
    for fn in _BEARISH_EVALS:
        hits.append(fn(bars))

    bullish = [h for h in hits if h.bullish]
    evaluated = [
        h for h in bullish
        if h.status is not PatternHitStatus.NOT_EVALUATED
    ]
    alive = [
        h for h in evaluated
        if h.status in (PatternHitStatus.DETECTED, PatternHitStatus.NEAR)
    ]
    bearish_risk = any(
        (not h.bullish) and h.status is PatternHitStatus.DETECTED
        for h in hits
    )
    primary = _pick_primary(hits)
    return PatternReevalSnapshot(
        hits=tuple(hits),
        primary=primary,
        bearish_risk=bearish_risk,
        primary_support=primary.support if primary is not None else None,
        primary_resistance=primary.resistance if primary is not None else None,
        primary_target=primary.pattern_target if primary is not None else None,
        n_bullish_evaluated=len(evaluated),
        n_bullish_alive=len(alive),
    )
