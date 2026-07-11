"""적응형 관찰 cadence — 티어드 폴 스케줄러 (observe 전용·read-only).

후보를 균일 폴링하지 않고 (종목 타입 * 진입 근접도)로 cadence를 차등한다:
  - 단타(INTRADAY)는 타이트, 스윙(SWING)은 널널 (대표님 spec).
  - 지지선/트리거 **근접 = HOT(초단위)**, 거리 멂 = COLD(널널). 근접도가 바뀌면 매 폴마다 tier 재평가
    → 멀던 게 지지선 다가오면 즉시 HOT 승격(좋은 진입자리 놓침 방지).
  - 제한된 KIS 폴 대역폭(순차 1콜≈수초)을 **우선순위로 배분** — cadence 목표값은 상대 우선순위이고,
    실제 폴 빈도는 후보 수·KIS 레이턴시에 따라 emergent. HOT가 대역폭을 먼저 받되 non-HOT을 굶기지
    않게 일부 예약(공정성).

순수 상태 + 주입 clock/jitter(테스트). 주문·측정 가중에 일절 관여 안 함(원칙 G: observe는 주문 클라이언트
부재, 이 모듈은 '얼마나 자주 스냅샷을 볼지'만 정함 — IF/WHAT to trade 아님).
"""
from __future__ import annotations

import math
import random
from collections.abc import Callable, Iterable, Sequence
from dataclasses import dataclass
from enum import StrEnum

from trade.shared.contracts.candidate_schema import CandidateItem

from engine.activation.watch.models import Archetype, WatchResult
from engine.activation.watch.watcher import WatcherParams
from engine.entry.entry_decider import TriggerIntent


class Tier(StrEnum):
    HOT = "hot"     # 트리거존 도달/근접 — 초단위 집중
    WARM = "warm"   # 접근중 — 수십초
    COLD = "cold"   # 거리 멂 / 트리거 미해결 — 수분


INTRADAY = "intraday"
SWING = "swing"

# (tier, family) -> cadence seconds. 단타 타이트 / 스윙 널널.
_CADENCE_SEC: dict[tuple[Tier, str], float] = {
    (Tier.HOT, INTRADAY): 2.0, (Tier.HOT, SWING): 5.0,
    (Tier.WARM, INTRADAY): 10.0, (Tier.WARM, SWING): 30.0,
    (Tier.COLD, INTRADAY): 30.0, (Tier.COLD, SWING): 90.0,
}

_HOT_PROX = 0.66   # proximity[0,1] tier 경계
_WARM_PROX = 0.33
# 진입 임박 intent — proximity와 무관하게 HOT(트리거가 실제로 떨어졌거나 큐잉 중).
_ACTIONABLE_INTENTS = frozenset({
    TriggerIntent.IMMEDIATE, TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE,
})


def candidate_family(candidate: CandidateItem) -> str:
    """단타(INTRADAY/GAP/EVENT 접두) vs 스윙(SWING). 불명/혼합 -> 보수적 SWING(콜 절약)."""
    primary = candidate.candidate_types[0] if candidate.candidate_types else ""
    return INTRADAY if primary.startswith(("INTRADAY", "GAP", "EVENT")) else SWING


def _clamp01(x: float) -> float:
    return 0.0 if x < 0.0 else (1.0 if x > 1.0 else x)


def compute_proximity(
    watch: WatchResult, price: float, params: WatcherParams
) -> float | None:
    """진입존까지 근접도 [0,1] (1.0=존 안, 0.0=멂/해결불가). watcher의 존 폭(%)으로 정규화 — observe엔
    ATR 피드가 없으므로 ATR 정규화 안 함(날조 금지). crash-proof: trigger_ref None / 비유한 price -> None
    (=COLD). 풀백은 **위에서 하락 접근**도 등급화(지지선 다가올수록 ↑) — COLD에 묶여 분할매수 자리를
    놓치던 결함 수정(설계 적대검증 FIX). pure: 미래 봉/정보 미사용(원칙 G·look-ahead 없음)."""
    t = watch.trigger_ref
    if (
        t is None or not math.isfinite(t) or t <= 0.0
        or not math.isfinite(price) or price <= 0.0
    ):
        return None
    if watch.archetype is Archetype.PULLBACK:
        return _pullback_prox(price, t, params)
    cap = (
        params.reclaim_chase_cap_pct
        if watch.archetype is Archetype.RECLAIM
        else params.chase_cap_pct
    )
    return _breakout_prox(price, t, cap, params.wait_buffer_pct)


def _breakout_prox(price: float, t: float, cap_pct: float, wait_buffer_pct: float) -> float:
    """돌파/리클레임: 트리거 t 위로 클리어해야 진입. 아래서 상승 접근 / 존 안 / 과상승을 등급화."""
    entry_high = t * (1.0 + cap_pct / 100.0)
    wait_trip = entry_high * (1.0 + wait_buffer_pct / 100.0)
    if t <= price <= wait_trip:
        return 1.0  # IMMEDIATE 진입존
    if price > wait_trip:  # 과상승(QUEUE) — 한 cap-width에 걸쳐 감쇠
        return _clamp01(1.0 - (price - wait_trip) / (t * cap_pct / 100.0))
    # price < t: 아래서 트리거로 상승 접근 — 2 cap-width에 걸쳐 등급(다가올수록 ↑)
    return _clamp01(1.0 - (t - price) / (t * 2.0 * cap_pct / 100.0))


def _pullback_prox(price: float, t: float, params: WatcherParams) -> float:
    """풀백: 지지/타겟 t로 눌림목 진입. 위에서 하락 접근을 등급화(FIX) — 지지선 다가올수록 WARM→HOT."""
    band_high = t * (1.0 + params.pullback_band_pct / 100.0)
    chase_high = t * (1.0 + params.chase_cap_pct / 100.0)
    approach_high = t * (1.0 + 2.0 * params.chase_cap_pct / 100.0)  # 하락 접근 윈도우(FIX)
    below_low = t * (1.0 - params.chase_cap_pct / 100.0)            # 지지 살짝 아래(바운스 관찰)
    if t <= price <= band_high:
        return 1.0  # PULLBACK_LIMIT 진입존
    if band_high < price <= chase_high:  # QUEUE chase 존: 1.0 -> 0.5
        return _clamp01(1.0 - 0.5 * (price - band_high) / (chase_high - band_high))
    if chase_high < price <= approach_high:  # 하락 접근(FIX): 0.5 -> 0.0 (다가올수록 ↑)
        return _clamp01(0.5 * (approach_high - price) / (approach_high - chase_high))
    if below_low <= price < t:  # 지지 살짝 아래 — 바운스 관찰: 0.0(below_low) -> 1.0(t)
        return _clamp01((price - below_low) / (t - below_low))
    return 0.0  # 너무 위(>approach_high) 또는 지지 깨고 깊이 아래 -> COLD


def classify_tier(
    proximity: float | None, intent: TriggerIntent, activated: bool
) -> Tier:
    """HOT = 진입 임박(actionable intent OR activation 활성 OR prox>=0.66). WARM 0.33~0.66. else COLD.
    proximity None(트리거 해결불가) -> COLD. (설계 FIX: 존재하지 않는 ARMED 대신 activation.activated)."""
    if intent in _ACTIONABLE_INTENTS or activated:
        return Tier.HOT
    if proximity is None:
        return Tier.COLD
    if proximity >= _HOT_PROX:
        return Tier.HOT
    if proximity >= _WARM_PROX:
        return Tier.WARM
    return Tier.COLD


def cadence_for(tier: Tier, family: str) -> float:
    return _CADENCE_SEC[(tier, family)]


@dataclass(frozen=True)
class ScheduleEntry:
    """한 후보의 폴 스케줄 상태."""

    symbol: str
    tier: Tier
    family: str
    cadence_sec: float
    next_check_at: float       # monotonic seconds (다음 폴 예정)
    last_proximity: float | None
    stale_mult: float = 1.0    # fetch 실패 시 cadence 배수(지수 backoff, cap)


@dataclass(frozen=True)
class SchedulerParams:
    base_tick_sec: float = 2.0     # 루프 사이클 간격(스케줄 granularity, 종목당 폴 주기 아님)
    calls_per_tick: int = 8        # 사이클당 최대 스냅샷 콜(KIS ~5/s·순차 레이턴시 — env로 튜닝)
    stale_cap_sec: float = 60.0    # fetch 실패 backoff 상한

    def __post_init__(self) -> None:
        # Boot-time range check (was the ONE order-path param dataclass without one — Codex + deep-review
        # MAJOR). calls_per_tick flows straight from env (ORDER_CANDIDATE_SNAPSHOTS_PER_TICK /
        # OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK; legacy OBSERVE_CALLS_PER_TICK fallback) via int(); a
        # misconfigured 0 would silently freeze ALL entries forever
        # (budget 0 → select_due returns []) and a NEGATIVE value would slice `held_list[:neg]` and drop
        # held — both must fail LOUD at boot, not degrade silently. Mirrors the order_loop dataclasses'
        # fail-closed __post_init__.
        if self.calls_per_tick < 1:
            raise ValueError(f"calls_per_tick must be >= 1 (got {self.calls_per_tick})")
        if not math.isfinite(self.base_tick_sec) or self.base_tick_sec <= 0:
            raise ValueError(f"base_tick_sec must be a finite > 0 (got {self.base_tick_sec})")
        if not math.isfinite(self.stale_cap_sec) or self.stale_cap_sec <= 0:
            raise ValueError(f"stale_cap_sec must be a finite > 0 (got {self.stale_cap_sec})")


class ObserveScheduler:
    """후보별 next_check_at 기반 적응형 폴 스케줄러.

    ``select_due``: 이번 사이클에 폴할 종목을 예산·우선순위·공정성으로 선택(held 최우선·항상,
    HOT/신규 우선, non-HOT 일부 예약으로 굶김 방지). ``record``: 폴 후 tier 재평가 + 다음 폴 예약.
    held(관리 포지션)는 매 사이클 폴(합성스톱 감시). 순수 상태 + 주입 clock/jitter.
    """

    def __init__(
        self,
        params: SchedulerParams | None = None,
        *,
        jitter: Callable[[], float] = lambda: 1.0,
    ) -> None:
        self._p = params or SchedulerParams()
        self._jitter = jitter  # next_check_at 분산용 배수(~[0.9,1.1]); 기본 1.0=결정론(테스트)
        self._entries: dict[str, ScheduleEntry] = {}

    def select_due(
        self, now: float, candidate_symbols: Sequence[str], held: Iterable[str]
    ) -> list[str]:
        """이번 사이클에 스냅샷을 폴할 종목 리스트(예산 bound). held는 무조건, 나머지는 due 중 우선순위."""
        held_list = list(dict.fromkeys(held))
        selected = held_list[: self._p.calls_per_tick]  # held 최우선(관리 포지션 감시)
        held_set = set(selected)
        budget = self._p.calls_per_tick - len(selected)
        if budget <= 0:
            return selected
        # Three buckets: never-polled NEW (no entry yet), HOT-tier due, and WARM/COLD due. NEW is
        # split OUT of the old shared "urgent" bucket: when >= budget candidates stay HOT and due
        # every tick (a saturated near-entry set), a NEW candidate — which sorted AFTER the overdue
        # HOT rows (key=now vs their key<now) — would NEVER win a slot, so a first poll could be
        # starved INDEFINITELY (deep-review/Codex MAJOR). Giving NEW its own reserved slice (like the
        # existing non-HOT reserve) bounds the wait so every candidate gets a first snapshot even
        # under HOT saturation.
        new: list[str] = []                       # e is None -> never polled (first-poll prompt)
        hot_due: list[tuple[float, str]] = []     # HOT-tier, due (near-entry — top priority)
        relaxed: list[tuple[float, str]] = []     # WARM/COLD-tier, due
        # Dedup the candidate symbols defensively: both production callers already pass a
        # ``dict.fromkeys``-deduped list, but a duplicate here would bucket a symbol twice and emit a
        # duplicate poll (wasted budget / a same-symbol over-select). dict.fromkeys preserves order.
        for s in dict.fromkeys(candidate_symbols):
            if s in held_set:
                continue
            e = self._entries.get(s)
            if e is None:
                new.append(s)
            elif e.next_check_at <= now:
                key = e.next_check_at             # 오래 기다린 것 우선(공정성)
                (hot_due if e.tier is Tier.HOT else relaxed).append((key, s))
        hot_due.sort()
        relaxed.sort()
        # Reserve a slice for NEW and for non-HOT so a HOT-saturated set cannot STARVE either, then give
        # HOT (near-entry) PRIORITY for the rest, then spill any leftover. Allocated as a strict running
        # ``remaining`` (never negative) so the total can NEVER exceed the budget — a naive
        # ``budget - new_reserve - relaxed_reserve`` goes NEGATIVE at tiny budgets and a negative Python
        # slice ``hot_due[:-1]`` would silently OVER-select (Codex CRITICAL). The two-pass shape also
        # makes the non-HOT reserve a REAL guarantee: NEW grabbing all the leftover before non-HOT was
        # taken would starve WARM/COLD even with a reserve (Codex MAJOR) — here each reserve is taken
        # BEFORE the HOT-priority fill.
        new_reserve = min(len(new), max(1, budget // 4)) if new else 0
        relaxed_reserve = min(len(relaxed), max(1, budget // 4)) if relaxed else 0
        remaining = budget
        take_new = min(len(new), new_reserve, remaining)        # NEW reserve first (first-poll matters most)
        remaining -= take_new
        take_relaxed = min(len(relaxed), relaxed_reserve, remaining)  # then the non-HOT reserve
        remaining -= take_relaxed
        take_hot = min(len(hot_due), remaining)                 # HOT priority for the rest (near-entry)
        remaining -= take_hot
        spill = min(len(new) - take_new, remaining)             # leftover (small/empty bucket): NEW then non-HOT
        take_new += spill
        remaining -= spill
        spill = min(len(relaxed) - take_relaxed, remaining)
        take_relaxed += spill
        remaining -= spill
        selected += [s for _, s in hot_due[:take_hot]]
        selected += new[:take_new]
        selected += [s for _, s in relaxed[:take_relaxed]]
        return selected

    def record(
        self,
        symbol: str,
        *,
        tier: Tier,
        family: str,
        proximity: float | None,
        now: float,
        fetch_ok: bool = True,
    ) -> None:
        """폴 결과로 tier 갱신 + 다음 폴 예약. fetch 실패면 cadence를 지수 backoff(상한)로 늘려 budget 절약."""
        cadence = cadence_for(tier, family)
        prev = self._entries.get(symbol)
        if fetch_ok:
            stale = 1.0
        else:
            prev_mult = prev.stale_mult if prev is not None else 1.0
            stale = min(prev_mult * 2.0, max(1.0, self._p.stale_cap_sec / cadence))
        interval = cadence * stale * self._jitter()
        self._entries[symbol] = ScheduleEntry(
            symbol=symbol, tier=tier, family=family, cadence_sec=cadence,
            next_check_at=now + interval, last_proximity=proximity, stale_mult=stale,
        )

    def prune(self, live_symbols: Iterable[str]) -> None:
        """더는 후보가 아닌 종목의 스케줄 제거(메모리·재진입 시 stale tier 방지)."""
        live = set(live_symbols)
        self._entries = {s: e for s, e in self._entries.items() if s in live}

    def entry(self, symbol: str) -> ScheduleEntry | None:
        return self._entries.get(symbol)


def default_jitter() -> float:
    """±10% 분산(thundering-herd 정렬 회피). 프로덕션 기본; 테스트는 1.0 주입."""
    return random.uniform(0.9, 1.1)  # 비암호 난수(폴 타이밍 분산용)
