"""htf_support — 긴 TF(일봉+주봉) 지지 zone (flow/03 하락장 playbook 1단계-1·1단계-3).

설계 = flow/03/plan/01 §3.1. 상위 TF(주/일)가 zone 을 정의, 현재가가 그 zone 에 근접/내부면 진입 대기.
look-ahead-safe: aggregate_weekly(진행중 주 드롭)·detect_swings(trailing leg 제외). 4H/1H 는 분봉
멀티데이 저장층이 없어 별 트랙(데이터-게이트) — 1차는 일봉/주봉. scanner-side·trade-inert·family={}.

대표님 Q3: "하락장 = 장기 지지선에서 우량주 담을 기회". 짧은 TF 대신 긴 TF 지지구간.
"""

from __future__ import annotations

import math
from collections.abc import Sequence
from dataclasses import dataclass

from stockbot.strategies.signals.specialists._util import DailyBarLike, bars_finite_valid
from stockbot.strategies.signals.specialists.weekly_bars import aggregate_weekly
from stockbot.structure.producers._swings import detect_swings
from stockbot.structure.producers.level_confluence import ConfluenceZone, compute_level_confluence

_NEAR_SUPPORT_PCT = 0.05  # 현재가가 지지 zone 위 이 비율 이내(또는 내부) = 진입 대기 근접

# flow/03 1단계-3 배선: 지지 zone 상태(hold/broken/reclaim) cohort 태그. family={}·랭킹 inert.
TAG_SUPPORT_ZONE_HOLD = "SUPPORT_ZONE_HOLD"        # zone 사수 (현 종가가 지지 위·상단 마감)
TAG_SUPPORT_ZONE_BROKEN = "SUPPORT_ZONE_BROKEN"    # N봉 연속 지지 이탈 = 무효화(회피 cohort)
TAG_SUPPORT_ZONE_RECLAIM = "SUPPORT_ZONE_RECLAIM"  # 이탈 후 거래량 동반 회복(반전 진입 트리거 cohort)


@dataclass(frozen=True)
class _WeeklyAsDaily:
    """WeeklyBar → DailyBarLike 어댑터(detect_swings 용). detect_swings/reversal_threshold 는 OHLC 만
    읽으므로(Codex 확인) date 는 정렬·식별용 placeholder."""

    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float


def compute_htf_support_zone(
    daily_bars: Sequence[DailyBarLike], *, price: float, atr: float
) -> ConfluenceZone | None:
    """현재가 근접/내부 ∧ 주봉 swing-low 포함(긴 TF 정의) 지지 confluence zone (없으면 None).

    ★ Codex MAJOR 반영:
    - daily-only 반복 저점은 "긴 TF" 아님 → zone 에 주봉 swing-low 1개 이상 필수(MAJOR-1, cohort 오염 차단).
    - price 가 zone 내부([lo,hi])여도 포함 — `nearest_support_zone` 은 zone 가로지름(z.hi<=price)을 제외해
      핵심 진입(zone 안) 케이스를 놓침 → `zones` 에서 근접/내부 zone 직접 선택(MAJOR-2).
    - corrupt(OHLC incoherent) bar → None(MINOR-2, honest).
    """
    if not (isinstance(price, (int, float)) and not isinstance(price, bool) and math.isfinite(price) and price > 0):
        return None
    if not bars_finite_valid(daily_bars):
        return None
    daily_lows = [s.price for s in detect_swings(daily_bars) if s.kind == "L"]

    weekly = aggregate_weekly(daily_bars)
    if not weekly:  # 긴 TF(주봉) 데이터 없음 → HTF zone 아님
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
    weekly_lows = [s.price for s in detect_swings(wrapped) if s.kind == "L"]
    if not weekly_lows:  # 주봉 swing-low 없음 → 긴 TF zone 정의 불가
        return None

    confl = compute_level_confluence(daily_lows + weekly_lows, price=price, atr=atr)
    # count 내림차순 zones 중, 현재가 근접/내부 ∧ 주봉 swing-low 포함 첫 zone(긴 TF 정의).
    for z in confl.zones:
        near = z.lo <= price <= z.hi * (1.0 + _NEAR_SUPPORT_PCT)
        has_weekly = any(z.lo <= wl <= z.hi for wl in weekly_lows)
        if near and has_weekly:
            return z
    return None


@dataclass(frozen=True)
class SupportZoneStateParams:
    """hold/broken/reclaim 임계 (flow/03 §3.2, 측정 후 재보정·원칙 G)."""

    n_break: int = 2  # 연속 종가 이탈 봉수(일봉 기준)
    break_buffer_pct: float = 0.005  # zone_lo 아래 0.5% = broken
    reclaim_vol_mult: float = 1.2  # reclaim 봉 거래량 >= 직전 평균 x 이 배수
    close_position_min: float = 0.45  # 봉내 종가 위치(상단 마감) >= 이 값 = hold
    hold_buffer_pct: float = 0.0  # zone_lo 아래 이 비율까지 hold 허용(설계 hold_buffer, MINOR-1)
    avg_vol_window: int = 20  # reclaim 거래량 비교 기준 윈도우


def compute_support_zone_state(
    bars: Sequence[DailyBarLike],
    zone: ConfluenceZone | None,
    params: SupportZoneStateParams | None = None,
) -> str | None:
    """완료 일봉 + 긴 TF 지지 zone → "hold" | "broken" | "reclaim" (없으면 None).

    ★ 완료 일봉 종가 기반(스캐너 측). 트레이더 측은 종가 부재 → 장중 근사(invalidation.py
    SEM_INTRADAY_APPROX) — 둘의 semantics 를 섞지 않는다. precedence: reclaim > broken > hold.
    """
    p = params or SupportZoneStateParams()
    if zone is None or len(bars) < max(p.n_break + 1, 2):
        return None
    last = bars[-1]
    prev = bars[-2]
    zone_mid = (zone.lo + zone.hi) / 2.0

    # reclaim: 직전 종가 < zone_lo, 현 종가 > zone_mid, vol >= mult x 직전 평균 = 이탈 후 회복(진입 트리거).
    # ★ avg_vol_window 만큼 history 가 있을 때만 — 짧은 평균은 "거래량 회복" 의미가 깨짐(Codex MAJOR-3).
    if len(bars) >= p.avg_vol_window + 1:
        window = [b.volume for b in bars[-(p.avg_vol_window + 1) : -1]]
        avg_vol = math.fsum(window) / len(window)
        if (
            prev.close < zone.lo
            and last.close > zone_mid
            and avg_vol > 0
            and last.volume >= p.reclaim_vol_mult * avg_vol
        ):
            return "reclaim"

    # broken: N_break 연속 종가 < zone_lo x (1 - break_buffer) = 지지 무효화(reap)
    break_level = zone.lo * (1.0 - p.break_buffer_pct)
    if all(b.close < break_level for b in bars[-p.n_break :]):
        return "broken"

    # hold: 현 종가 >= zone_lo x (1 - hold_buffer), 봉내 종가 위치 >= min(상단 마감) = zone 사수
    hold_level = zone.lo * (1.0 - p.hold_buffer_pct)
    cp = _close_position(last)
    if last.close >= hold_level and cp is not None and cp >= p.close_position_min:
        return "hold"

    return None


def _close_position(bar: DailyBarLike) -> float | None:
    rng = bar.high - bar.low
    if rng <= 0:
        return None
    return (bar.close - bar.low) / rng


_ZONE_STATE_TAGS = {
    "hold": TAG_SUPPORT_ZONE_HOLD,
    "broken": TAG_SUPPORT_ZONE_BROKEN,
    "reclaim": TAG_SUPPORT_ZONE_RECLAIM,
}


def compute_support_zone_state_tags(
    bars: Sequence[DailyBarLike],
    zone: ConfluenceZone | None,
    params: SupportZoneStateParams | None = None,
) -> list[str]:
    """Consumer that wires compute_support_zone_state into the scan (flow/03 1단계-3 배선): map the HTF
    support-zone state to a cohort tag (family={}, ranking-inert). The zone STATE
    stratifies the BEAR_ACCUMULATE cohort -- reclaim = bullish reversal off support (entry trigger),
    broken = invalidated support (avoid), hold = defended -- so forward edge can measure which state
    actually pays before any weighting (principle G). None state (no zone / insufficient bars) -> [].
    """
    tag = _ZONE_STATE_TAGS.get(compute_support_zone_state(bars, zone, params))
    return [tag] if tag is not None else []
