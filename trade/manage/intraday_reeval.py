"""P-RS 당일 구조 재판정 (단타/당일 축 · pure · trade-inert).

완료 일봉 차트패턴(``pattern_reeval``)과 **분리**:
- 이 모듈 = 장중 가용 구조(day_low/high · VWAP · ORB · 분봉 swing_low)
- ``pattern_reeval`` = 스윙 홀딩용 완료 일봉 패턴

설계 SSOT = ``flow_V2/manage/plan_rescenario_pattern.md`` (이중축).
발주/IO 0. 입력은 caller 가 이미 손에 쥔 스칼라(틱 스냅샷·진입 동결 ORB·분봉 산출물).
"""
from __future__ import annotations

import math

from trade.manage.pattern_reeval import (
    PatternHit,
    PatternHitStatus,
    PatternReevalSnapshot,
)

__all__ = [
    "is_day_style",
    "reeval_intraday_structure",
]


def is_day_style(style_at_entry: str | None) -> bool:
    """단타/당일 축 여부. None/미상 = False(스윙·일봉 축 우선 라우팅)."""
    st = (style_at_entry or "").strip().upper()
    return st in ("DAY", "INTRADAY")


def _pos(v: float | None) -> float | None:
    if v is None:
        return None
    if math.isfinite(v) and v > 0:
        return float(v)
    return None


def _best_support_below_entry(
    candidates: list[tuple[str, float | None]],
    *,
    entry: float,
) -> tuple[str | None, float | None]:
    """entry 미만 유효 지지 중 가장 높은 값(타이트한 구조 floor)."""
    best_tag: str | None = None
    best: float | None = None
    for tag, raw in candidates:
        s = _pos(raw)
        if s is None or s >= entry:
            continue
        if best is None or s > best:
            best = s
            best_tag = tag
    return best_tag, best


def _best_target_above(
    candidates: list[tuple[str, float | None]],
    *,
    entry: float,
    last_price: float,
) -> tuple[str | None, float | None]:
    """entry·last_price 위 목표 중 가장 높은 값(승자 연장 후보)."""
    best_tag: str | None = None
    best: float | None = None
    for tag, raw in candidates:
        t = _pos(raw)
        if t is None or t <= entry or t <= last_price:
            continue
        if best is None or t > best:
            best = t
            best_tag = tag
    return best_tag, best


def reeval_intraday_structure(
    *,
    last_price: float,
    entry: float,
    day_low: float | None = None,
    day_high: float | None = None,
    vwap: float | None = None,
    orb_low: float | None = None,
    orb_high: float | None = None,
    live_swing_low: float | None = None,
    vwap_break_frac: float = 0.0,
) -> PatternReevalSnapshot:
    """틱·당일 구조 스칼라 → PatternReevalSnapshot (decide_rescenario 동일 계약).

    support 후보(entry 미만 max): day_low · orb_low · live_swing_low · (가격>vwap 일 때) vwap
    target 후보(price·entry 위 max): day_high · orb_high
    failed: price 가 day_low 또는 orb_low 아래로 확정 이탈(당일 구조 붕괴 관측)

    전부 부재 → 빈 스냅샷(decide 측 HOLD · honest).
    """
    if not (
        math.isfinite(last_price)
        and last_price > 0
        and math.isfinite(entry)
        and entry > 0
    ):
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

    # VWAP 을 지지 후보에 넣는 조건: 가격이 VWAP 위(홀드 중)일 때만 — 이탈 후 상향 금지
    vwap_s = _pos(vwap)
    vwap_as_support = (
        vwap_s
        if vwap_s is not None and last_price >= vwap_s * (1.0 + max(0.0, vwap_break_frac))
        else None
    )

    sup_tag, support = _best_support_below_entry(
        [
            ("DAY_LOW", day_low),
            ("ORB_LOW", orb_low),
            ("SWING_LOW", live_swing_low),
            ("VWAP", vwap_as_support),
        ],
        entry=entry,
    )
    tgt_tag, target = _best_target_above(
        [
            ("DAY_HIGH", day_high),
            ("ORB_HIGH", orb_high),
        ],
        entry=entry,
        last_price=last_price,
    )

    # 구조 붕괴: 당일/ORB 지지 아래로 종가가 아니라 **틱 가격** 이탈(manage 틱 해상도)
    broken = False
    fail_tag: str | None = None
    for tag, lvl in (("DAY_LOW", day_low), ("ORB_LOW", orb_low), ("SWING_LOW", live_swing_low)):
        s = _pos(lvl)
        if s is not None and last_price < s:
            broken = True
            fail_tag = tag
            break

    hits: list[PatternHit] = []
    primary: PatternHit | None = None
    if support is not None or target is not None:
        tag = tgt_tag or sup_tag or "INTRADAY"
        primary = PatternHit(
            engine="intraday_structure",
            tag=tag,
            status=PatternHitStatus.DETECTED,
            support=support,
            resistance=_pos(day_high) or _pos(orb_high),
            pattern_target=target,
            bullish=True,
        )
        hits.append(primary)
    if broken:
        hits.append(
            PatternHit(
                engine="intraday_structure",
                tag=fail_tag or "STRUCTURE_BREAK",
                status=PatternHitStatus.DETECTED,
                bullish=False,
            )
        )

    n_alive = 1 if primary is not None else 0
    return PatternReevalSnapshot(
        hits=tuple(hits),
        primary=primary,
        bearish_risk=broken,
        primary_support=support,
        primary_resistance=primary.resistance if primary is not None else None,
        primary_target=target,
        n_bullish_evaluated=n_alive,
        n_bullish_alive=n_alive,
    )
