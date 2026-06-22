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

from engine.activation.watch.models import Archetype, WatchResult
from engine.entry.entry_decider import TriggerIntent
from engine.shared.contracts.candidate_schema import CandidateItem, KeyLevels
from engine.shared.contracts.feed_models import PriceSnapshot

_BREAKOUT = Archetype.BREAKOUT
_RECLAIM = Archetype.RECLAIM
_PULLBACK = Archetype.PULLBACK

# primary playbook -> (archetype, ordered source chain). First source that
# resolves to a finite positive level wins. No fabricated fallbacks.
_PLAYBOOK_SPEC: dict[str, tuple[Archetype, tuple[str, ...]]] = {
    "INTRADAY_ORB": (_BREAKOUT, ("orb_high",)),
    "SWING_BREAKOUT": (_BREAKOUT, ("resistance", "prior_high")),
    "EVENT_CONTINUATION": (_BREAKOUT, ("resistance", "prior_high")),
    "INTRADAY_MOMENTUM_CHASE": (_BREAKOUT, ("prior_high",)),
    "INTRADAY_VWAP_RECLAIM": (_RECLAIM, ("snapshot.vwap", "key_levels.vwap")),
    "INTRADAY_PULLBACK_RETEST": (_PULLBACK, ("support",)),
    "SWING_PULLBACK_BUY": (_PULLBACK, ("support",)),
    "SWING_TREND_FOLLOW": (_PULLBACK, ("support",)),
    "EVENT_GAP_FILL": (_PULLBACK, ("premarket_low", "support")),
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

    def __post_init__(self) -> None:
        # deep-review 2026-06-10 NIT(실행 실증): _pullback이 band를 chase보다 먼저 검사하므로
        # pullback_band_pct > chase_cap_pct 오설정이 resting-limit 존을 조용히 확장한다(체결
        # 거리가 멀어진 가격에 LIMIT 제출). 생성 시점 fail-loud — 주문경로 설정 footgun 차단.
        for name in ("chase_cap_pct", "wait_buffer_pct", "reclaim_chase_cap_pct", "pullback_band_pct"):
            v = getattr(self, name)
            if not (isinstance(v, (int, float)) and math.isfinite(v) and v > 0):
                raise ValueError(f"WatcherParams.{name} must be positive finite, got {v!r}")
        if self.pullback_band_pct > self.chase_cap_pct:
            raise ValueError(
                f"WatcherParams.pullback_band_pct ({self.pullback_band_pct}) must not exceed "
                f"chase_cap_pct ({self.chase_cap_pct}) — a wider band silently widens the "
                "resting-limit zone past the chase cap"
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

    def evaluate(self, candidate: CandidateItem, snapshot: PriceSnapshot) -> WatchResult:
        if not snapshot.has_finite_price():
            return _WATCH_NONE
        if not candidate.allowed_playbooks:
            return _WATCH_NONE

        primary = candidate.allowed_playbooks[0]
        spec = _PLAYBOOK_SPEC.get(primary)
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
        return self._breakout(price, trigger, cap, archetype, ref_source)

    def _breakout(
        self, price: float, trigger: float, cap_pct: float,
        archetype: Archetype, ref_source: str,
    ) -> WatchResult:
        entry_high = trigger * (1.0 + cap_pct / 100.0)
        wait_trip = entry_high * (1.0 + self._p.wait_buffer_pct / 100.0)
        if price < trigger:
            intent, limit = TriggerIntent.WATCH, None
        elif price <= wait_trip:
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
