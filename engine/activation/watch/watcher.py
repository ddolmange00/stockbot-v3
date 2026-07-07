"""Watcher — pure (candidate + PriceSnapshot) -> WatchResult mapper.

Derives a TriggerIntent from the candidate's primary playbook and the live
price relative to a playbook-specific trigger level. Three archetypes:

  BREAKOUT  price must clear a level; enter within a chase band, queue a
            pullback to the level if extended beyond it.
  RECLAIM   same shape as BREAKOUT but a tighter chase band — a vwap reclaim
            that has already run far past vwap is a chase, not a reclaim.
  PULLBACK  buy a dip toward a support/gap-fill target via a resting limit;
            queue if price sits above the band but within the chase cap.

Design grounded in V2 (entry band current*0.97..1.03, wait-zone trip at
entry_high*1.005) and a Quant review (2026-05-29): MOMENTUM_CHASE must NOT
fall back to `resistance` (would enter at the uncleared wall); VWAP_RECLAIM
gets its own tighter cap. The 1% pullback band and 1.5% reclaim cap have no
direct V2 source — flagged for paper verification (see PHASES.md). Safe
failure is always WATCH: a missing/non-finite reference level never fabricates
a trigger.
"""
from __future__ import annotations

import math
from dataclasses import dataclass
from datetime import datetime
from datetime import time as dtime

from engine.activation.watch.entry_confirm import candidate_is_breakout
from engine.activation.watch.models import Archetype, WatchResult
from engine.entry.entry_decider import TriggerIntent
from engine.shared.contracts.candidate_schema import CandidateItem, KeyLevels
from engine.shared.contracts.feed_models import PriceSnapshot
from engine.shared.market_data.market_session import (
    KR_LUNCH_SUPPRESS_END,
    KR_LUNCH_SUPPRESS_START,
    is_in_kr_window,
)
from engine.strategy.strategy_spec import derive_watcher_spec, select_primary_playbook

_RECLAIM = Archetype.RECLAIM
_PULLBACK = Archetype.PULLBACK

# primary playbook -> (archetype, ordered source chain). First source that
# resolves to a finite positive level wins. No fabricated fallbacks.
# R2(2026-07-03): StrategySpec 레지스트리 파생(단일 소스) — 값은 이전 리터럴 verbatim(byte-identical).
# archetype str→enum 변환은 여기서(strategy_spec 이 watcher 를 import 하면 순환이라 소비자 쪽에서 변환).
_PLAYBOOK_SPEC: dict[str, tuple[Archetype, tuple[str, ...]]] = {
    pb: (Archetype[arch], chain) for pb, (arch, chain) in derive_watcher_spec().items()
}

_WATCH_NONE = WatchResult(
    intent=TriggerIntent.WATCH,
    limit_price=None,
    archetype=None,
    trigger_ref=None,
    ref_source="none",
)


@dataclass(frozen=True)
class WatcherParams:
    """Trigger-zone constants. Not env-bound in Phase 3 (no reader yet);
    env-binding is Phase 5 alongside ActivationParams to avoid dead config.
    """

    chase_cap_pct: float = 3.0       # V2 entry_high = trigger * 1.03
    wait_buffer_pct: float = 0.5     # V2 wait-zone trips above entry_high * 1.005
    reclaim_chase_cap_pct: float = 1.5  # tighter for vwap reclaim (defer-to-paper)
    pullback_band_pct: float = 1.0   # resting-limit band around target (defer-to-paper)
    # S0D X-2 (chase-cap R:R 정규화, research/03 E3 §3): breakout-family IMMEDIATE 발화 틱에, 현재가로
    # 진입한다면의 R:R = (scenario_target - price)/(price - scenario_stop) 이 이 값 미만이면 IMMEDIATE
    # 금지 → 기존 QUEUE(리테스트) 강등. % chase cap 과 병존(둘 중 더 보수적인 쪽 우선). prior 2.0 =
    # E3 최소 R:R 합의(DAY). ⚠️ T-3 MIN_RR_DAY 와 같은 prior 이나 별개 축: chase 는 발화-틱 즉시진입
    # 판정(강등, 소프트), T-3 은 제출 게이트(hard block). target/stop None = R:R 판정 면제(% cap 만·
    # 트레일 모드 후보 허용·fail-open). shadow forward 로 조정(prior-first).
    chase_min_rr: float = 2.0
    # S0D X-2 (KR 상한가 결합, E3 §3 KR): 현재가가 오늘 상한가(limit_up_price)에서 이 % 이내면 남은
    # 상방이 없어 chase 위험 극대 → breakout IMMEDIATE 강등. prior 5% = limit_up.py NEAR 임계 정합
    # (project-marketmap-supply-zone). limit_up_price None = 판정 면제(fail-open).
    limit_up_near_pct: float = 5.0
    # S0D X-5 (점심 시간대 소프트 억제, research/03 E3 §4-2 강 합의): 점심 구간(11:30-13:00 KST) 은
    # 모멘텀 소진·저유동이라 **breakout-family**(X-A 파티션 candidate_is_breakout 재사용) IMMEDIATE
    # 신규진입을 QUEUE(리테스트)로 강등한다(chase 축과 동일 강등 메커니즘·별개 사유). **하드 차단
    # 아님** — 리테스트 resting 은 여전히 허용(소프트게이트 철학). 눌림(PULLBACK 경로 무접촉)·리클레임
    # (비 breakout-family 후보 = family 게이트로 면제)은 무영향. now 미제공(None) = 판정 면제(fail-open·
    # 기존 호출/테스트 byte-identical). env LUNCH_SUPPRESS_*·prior true·11:30/13:00 = market_session SSOT.
    lunch_suppress_enabled: bool = True
    lunch_start: dtime = KR_LUNCH_SUPPRESS_START
    lunch_end: dtime = KR_LUNCH_SUPPRESS_END

    def __post_init__(self) -> None:
        # deep-review 2026-06-10 NIT(실행 실증): _pullback이 band를 chase보다 먼저 검사하므로
        # pullback_band_pct > chase_cap_pct 오설정이 resting-limit 존을 조용히 확장한다(체결
        # 거리가 멀어진 가격에 LIMIT 제출). 생성 시점 fail-loud — 주문경로 설정 footgun 차단.
        for name in (
            "chase_cap_pct", "wait_buffer_pct", "reclaim_chase_cap_pct", "pullback_band_pct",
            "chase_min_rr", "limit_up_near_pct",
        ):
            v = getattr(self, name)
            if not (isinstance(v, (int, float)) and math.isfinite(v) and v > 0):
                raise ValueError(f"WatcherParams.{name} must be positive finite, got {v!r}")
        if self.pullback_band_pct > self.chase_cap_pct:
            raise ValueError(
                f"WatcherParams.pullback_band_pct ({self.pullback_band_pct}) must not exceed "
                f"chase_cap_pct ({self.chase_cap_pct}) — a wider band silently widens the "
                "resting-limit zone past the chase cap"
            )
        # S0D X-5: 점심 창은 반개구간 [start, end) — start >= end 오설정이면 억제가 조용히
        # 무력화된다(빈 구간 = 항상 False). 억제가 켜져 있는데 창이 비면 fail-loud(footgun 차단).
        if self.lunch_suppress_enabled and self.lunch_start >= self.lunch_end:
            raise ValueError(
                f"WatcherParams.lunch_start ({self.lunch_start}) must be earlier than "
                f"lunch_end ({self.lunch_end}) when lunch_suppress_enabled — an empty window "
                "silently disables the suppression"
            )


def _finite_pos(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def _read_source(source: str, kl: KeyLevels, snap: PriceSnapshot) -> float | None:
    if source == "snapshot.vwap":
        return _finite_pos(snap.vwap)
    if source == "key_levels.vwap":
        return _finite_pos(kl.vwap)
    return _finite_pos(getattr(kl, source, None))


def _support_zone_override(
    kl: KeyLevels, ref_source: str, trigger: float
) -> tuple[float | None, float | None]:
    """지지 confluence zone(flat)을 PULLBACK 진입 기하로 쓸지 결정 — 둘 다 충족 시만(thesis-safe):

    ① ``ref_source == "support"`` — FLAT 지지 앵커일 때만. paired thesis(playbook_levels[primary])는
       자체 정밀 단일 레벨을 유지한다(flat 집계 zone과 mismatch 금지 — M1 audit 2026-06-10).
    ② ``zone_lo <= trigger <= zone_hi`` — 앵커가 zone 안에 있을 때만. zone이 이 앵커의 지지 영역을
       실제로 대표함을 보장(zone_hi로의 점프가 무관한 다른 클러스터로 튀지 않음 — nearest_support_zone
       이 .support와 다른 클러스터일 수 있다=실측).

    충족 → (zone_lo, zone_hi): _pullback이 target=zone_hi(지지 구간 첫 터치)·stop floor=zone_lo로 전환.
    미충족 → (None, None): 단일선 verbatim 폴백(behavior 무변경).
    """
    if ref_source != "support":
        return None, None
    lo = _finite_pos(kl.support_zone_lo)
    hi = _finite_pos(kl.support_zone_hi)
    if lo is None or hi is None:
        return None, None
    if not (lo <= trigger <= hi):
        return None, None
    return lo, hi


def _resolve_trigger(
    sources: tuple[str, ...],
    paired: KeyLevels | None,
    kl: KeyLevels,
    snap: PriceSnapshot,
) -> tuple[float | None, str]:
    """Resolve the trigger level: for each source, the PAIRED levels (the engine thesis that
    emitted the candidate's primary playbook — ``playbook_levels[primary]``) win over the flat
    cross-engine merge (audit 2026-06-10 M1: the flat field is a conservative merge across ALL
    engines, so an entry priced off it can belong to a different thesis than the playbook's).
    ``ref_source`` is prefixed ``paired.`` when the paired thesis supplied the level, so reports
    show which source actually priced the trigger.

    Precedence is PER-SOURCE (stated contract, not an accident): source order is the semantic
    priority (e.g. resistance before prior_high), and within each source paired beats flat —
    so a flat level for a HIGHER-priority source outranks a paired level for a lower one.

    ``snapshot.*`` sources read the LIVE feed, not the candidate file — they can never be
    "paired" (deep-review 2026-06-10: labeling a snapshot read ``paired.snapshot.vwap`` falsely
    attributed live-feed data to the file thesis, poisoning the paired-vs-flat measurement axis).
    """
    for source in sources:
        if paired is not None and not source.startswith("snapshot."):
            level = _read_source(source, paired, snap)
            if level is not None:
                return level, f"paired.{source}"
        level = _read_source(source, kl, snap)
        if level is not None:
            return level, source
    return None, "none"


class Watcher:
    def __init__(self, params: WatcherParams | None = None) -> None:
        self._p = params or WatcherParams()

    def evaluate(
        self,
        candidate: CandidateItem,
        snapshot: PriceSnapshot,
        *,
        vi_recent: bool = False,
        now: datetime | None = None,
        primary_override: str | None = None,
    ) -> WatchResult:
        """Map (candidate, live snapshot) → WatchResult.

        ``vi_recent`` (S0D X-3 2부): the caller (order_loop / observe) passes True when the
        ViResumeTracker records a VI event within the resume-hold window for this symbol — an
        upside VI already ran the price up (E3 §4-3 rule 3), so a breakout IMMEDIATE is a chase
        and is demoted to QUEUE (retest only). The tracker is process-local state owned by the
        loop; this pure mapper only consumes the boolean so shadow==live share one function.
        Default False keeps every existing caller/test byte-identical.

        ``now`` (S0D X-5): tz-aware wall clock the caller (order_loop / observe) already computed
        for the VI tracker. Used ONLY for the lunch-window soft suppression of breakout-family
        IMMEDIATE (→ QUEUE/retest). None = suppression SKIPPED (fail-open) — keeps every existing
        caller/test byte-identical. This pure mapper reads the clock as a value (shadow==live).

        ``primary_override`` (F2 ③-b shadow 복수 setup): 지정 시 ``select_primary_playbook`` 대신 이
        playbook 으로 archetype/trigger 를 해석한다 — 한 후보의 **특정 setup(day/swing)**을 평가하기 위한
        additive 파라미터. None(기본)이면 sleeve-aware primary(order_loop 등 기존 소비자 byte-identical).
        이 순수 mapper 는 값으로만 읽어 shadow==live 를 유지한다(order_loop 소비 경로는 override 를 안 넘김)."""
        if not snapshot.has_finite_price():
            return _WATCH_NONE
        if not candidate.allowed_playbooks:
            return _WATCH_NONE

        primary = (
            primary_override if primary_override is not None
            else select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        )
        spec = _PLAYBOOK_SPEC.get(primary) if primary is not None else None
        if spec is None:
            return _WATCH_NONE

        archetype, sources = spec
        paired = candidate.playbook_levels.get(primary)
        trigger, ref_source = _resolve_trigger(sources, paired, candidate.key_levels, snapshot)
        if trigger is None:
            return _WATCH_NONE

        price = snapshot.price
        if archetype is _PULLBACK:
            zone_lo, zone_hi = _support_zone_override(candidate.key_levels, ref_source, trigger)
            return self._pullback(price, trigger, ref_source, zone_lo, zone_hi)
        cap = (
            self._p.reclaim_chase_cap_pct
            if archetype is _RECLAIM
            else self._p.chase_cap_pct
        )
        return self._breakout(
            price, trigger, cap, archetype, ref_source, candidate, vi_recent, now
        )

    def _lunch_suppressed(self, now: datetime | None, candidate: CandidateItem) -> bool:
        """S0D X-5: lunch-window soft suppression — breakout-family momentum only.

        Separate axis from the chase checks (time-of-day, not price geometry) but shares the
        QUEUE-demotion outcome. Applies ONLY to breakout-family candidates (X-A partition SSOT
        ``candidate_is_breakout`` — same set X-1/M-5 use, never a second definition): the E3 §4-2
        finding is momentum fade over lunch, so a candidate whose types are **purely non-breakout**
        is NOT suppressed. NOTE(검수 MINOR 정밀화): family 게이트는 candidate_types 기반이라
        breakout 타입을 겸유한 멀티타입 후보는 reclaim 으로 라우팅돼도 억제된다(의도 — 파티션
        SSOT 유지, archetype 축 아님).

        now None / disabled → False (fail-open). Uses ``is_in_kr_window`` (market_session KST
        SSOT) so no tz code is duplicated here — the caller supplies a tz-aware instant.
        """
        if now is None or not self._p.lunch_suppress_enabled:
            return False
        if not candidate_is_breakout(candidate):
            return False
        return is_in_kr_window(now, self._p.lunch_start, self._p.lunch_end)

    def _chase_demoted(
        self, price: float, candidate: CandidateItem, vi_recent: bool,
        now: datetime | None = None,
    ) -> bool:
        """S0D X-2/X-3/X-5: would an IMMEDIATE breakout be demoted to QUEUE/retest?

        Independent, more-conservative-wins checks (any True → demote):
          1. R:R 정규화: entering at ``price`` gives rr = (target-price)/(price-stop); if that is
             below ``chase_min_rr`` the reward/risk is dead at the current extension. target/stop
             None or non-finite/degenerate → check SKIPPED (fail-open, trail-mode candidate).
          2. 상한가 NEAR: price within ``limit_up_near_pct`` of today's limit_up_price → no upside
             room left. limit_up_price None → SKIPPED (fail-open).
          3. 상방 VI: ``vi_recent`` (tracker recorded a VI within the resume-hold window) → already
             ran up (E3 §4-3 rule 3).
          4. 점심 시간대 (X-5): breakout-family candidate AND ``now`` inside the lunch window
             (11:30-13:00 KST) → momentum-fade soft suppression. now None/disabled/non-breakout
             family → SKIPPED (fail-open). Distinct REASON (time, not price) but the SAME
             QUEUE(=retest) demotion outcome — retest resting stays allowed.
        The existing % chase cap in ``_breakout`` still applies independently (dual safety).
        """
        if vi_recent:
            return True
        if self._lunch_suppressed(now, candidate):
            return True
        target = _finite_pos(candidate.scenario_target)
        stop = _finite_pos(candidate.scenario_stop)
        if target is not None and stop is not None and price > stop and target > price:
            rr_now = (target - price) / (price - stop)
            if rr_now < self._p.chase_min_rr:
                return True
        limit_up = _finite_pos(candidate.key_levels.limit_up_price)
        if limit_up is not None and limit_up >= price:
            # ``>=``: 상한가 정타(price==limit_up, 남은 상방 0)도 chase 강등 (검수 NIT-2).
            dist_pct = (limit_up - price) / price * 100.0
            if dist_pct <= self._p.limit_up_near_pct:
                return True
        return False

    def _breakout(
        self, price: float, trigger: float, cap_pct: float,
        archetype: Archetype, ref_source: str,
        candidate: CandidateItem, vi_recent: bool,
        now: datetime | None = None,
    ) -> WatchResult:
        entry_high = trigger * (1.0 + cap_pct / 100.0)
        wait_trip = entry_high * (1.0 + self._p.wait_buffer_pct / 100.0)
        if price < trigger:
            intent, limit = TriggerIntent.WATCH, None
        elif price <= wait_trip and not self._chase_demoted(price, candidate, vi_recent, now):
            # IMMEDIATE only if within the % chase band AND not a R:R / limit-up / VI / lunch chase
            # (S0D X-2/X-3/X-5). Demotion reuses the SAME QUEUE(=retest) path the % cap uses below.
            intent, limit = TriggerIntent.IMMEDIATE, None
        else:
            intent, limit = TriggerIntent.QUEUE, trigger
        return WatchResult(
            intent=intent, limit_price=limit, archetype=archetype,
            trigger_ref=trigger, ref_source=ref_source,
        )

    def _pullback(
        self, price: float, target: float, ref_source: str,
        zone_lo: float | None = None, zone_hi: float | None = None,
    ) -> WatchResult:
        # 지지 zone이 있으면 진입 기하를 zone 상단(zone_hi = 지지 구간 첫 터치, "풀백을 지지에 매수")으로
        # 옮기고 stop floor=zone_lo를 운반한다. band/chase 메커니즘은 동일 pct로 새 anchor에 적용 →
        # observe_scheduler proximity가 trigger_ref(=anchor)+pullback_band_pct로 자동 lockstep(발산 없음).
        # zone 없으면 단일선 target verbatim(support_floor=None → sizer ATR-only stop, byte-동일).
        if zone_lo is not None and zone_hi is not None:
            anchor: float = zone_hi
            support_floor: float | None = zone_lo
            ref = f"{ref_source}.zone"
        else:
            anchor = target
            support_floor = None
            ref = ref_source
        band_high = anchor * (1.0 + self._p.pullback_band_pct / 100.0)
        chase_high = anchor * (1.0 + self._p.chase_cap_pct / 100.0)
        if price < anchor:
            intent, limit = TriggerIntent.WATCH, None
        elif price <= band_high:
            intent, limit = TriggerIntent.PULLBACK_LIMIT, anchor
        elif price <= chase_high:
            intent, limit = TriggerIntent.QUEUE, anchor
        else:
            intent, limit = TriggerIntent.WATCH, None
        return WatchResult(
            intent=intent, limit_price=limit, archetype=Archetype.PULLBACK,
            trigger_ref=anchor, ref_source=ref, support_floor=support_floor,
        )
