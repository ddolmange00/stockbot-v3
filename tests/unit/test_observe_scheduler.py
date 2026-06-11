"""적응형 관찰 cadence 스케줄러 테스트 — proximity 공식·tier·family·스케줄러 예산/공정성."""
from __future__ import annotations

from common.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from v3_trader.entry.entry_decider import TriggerIntent
from v3_trader.runtime.observe_scheduler import (
    INTRADAY,
    SWING,
    ObserveScheduler,
    SchedulerParams,
    Tier,
    cadence_for,
    candidate_family,
    classify_tier,
    compute_proximity,
)
from v3_trader.watch.models import Archetype, WatchResult
from v3_trader.watch.watcher import WatcherParams

_P = WatcherParams()  # chase_cap 3.0, wait_buffer 0.5, reclaim 1.5, pullback_band 1.0


def _watch(archetype, trigger, *, intent=TriggerIntent.WATCH, limit=None) -> WatchResult:
    return WatchResult(
        intent=intent, limit_price=limit, archetype=archetype,
        trigger_ref=trigger, ref_source="support" if archetype is Archetype.PULLBACK else "orb_high",
    )


def _cand(symbol, *, ctype="INTRADAY_ORB") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=(ctype,),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(ctype,), key_levels=KeyLevels(support=1000.0),
        activation_required=(), risk_flags=(), engine_votes=(),
    )


# --------------------------- family ---------------------------

def test_candidate_family():
    assert candidate_family(_cand("A", ctype="INTRADAY_ORB")) == INTRADAY
    assert candidate_family(_cand("A", ctype="INTRADAY_MOMENTUM")) == INTRADAY
    assert candidate_family(_cand("A", ctype="SWING_BREAKOUT")) == SWING
    assert candidate_family(_cand("A", ctype="SWING_PULLBACK")) == SWING
    # unknown / empty -> conservative SWING (fewer calls)
    assert candidate_family(_cand("A", ctype="WEIRD")) == SWING


# --------------------------- proximity: pullback (FIX 핵심) ---------------------------

def test_pullback_in_band_is_max():
    assert compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 1005.0, _P) == 1.0


def test_pullback_descending_from_above_is_graded_not_zero():
    # FIX: 위에서 하락 접근하는 풀백 후보가 prox=0(COLD)에 묶이지 않고 등급화 → 지지선 다가올수록 ↑.
    far = compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 1050.0, _P)   # 5% 위
    mid = compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 1035.0, _P)   # 3.5% 위
    near = compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 1015.0, _P)  # 1.5% 위(QUEUE chase)
    assert far < mid < near                 # 하락할수록 근접도 단조 증가
    assert mid >= 0.33                       # 3.5% 위 = 최소 WARM(놓침 방지)
    assert near >= 0.66                      # 1.5% 위 = HOT


def test_pullback_far_above_is_cold():
    assert compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 1070.0, _P) == 0.0  # >6% 위


def test_pullback_just_below_support_watches_bounce():
    p = compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 985.0, _P)  # 1.5% 아래
    assert 0.0 < p < 1.0
    assert compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 960.0, _P) == 0.0  # 4% 아래=깨짐


# --------------------------- proximity: breakout ---------------------------

def test_breakout_in_zone_is_max():
    assert compute_proximity(_watch(Archetype.BREAKOUT, 1000.0), 1020.0, _P) == 1.0


def test_breakout_approaching_from_below_graded():
    below_near = compute_proximity(_watch(Archetype.BREAKOUT, 1000.0), 985.0, _P)  # 1.5% 아래
    below_far = compute_proximity(_watch(Archetype.BREAKOUT, 1000.0), 955.0, _P)   # 4.5% 아래
    assert below_far < below_near
    assert below_far < 0.33  # 멀면 COLD


def test_proximity_none_on_unresolvable_trigger():
    assert compute_proximity(_watch(Archetype.BREAKOUT, None), 1000.0, _P) is None
    assert compute_proximity(_watch(Archetype.PULLBACK, 1000.0), float("nan"), _P) is None
    assert compute_proximity(_watch(Archetype.PULLBACK, 1000.0), 0.0, _P) is None


# --------------------------- tier classification ---------------------------

def test_actionable_intent_is_hot_regardless_of_proximity():
    assert classify_tier(0.0, TriggerIntent.IMMEDIATE, False) is Tier.HOT
    assert classify_tier(0.0, TriggerIntent.PULLBACK_LIMIT, False) is Tier.HOT
    assert classify_tier(0.0, TriggerIntent.QUEUE, False) is Tier.HOT


def test_activated_is_hot():
    assert classify_tier(0.0, TriggerIntent.WATCH, True) is Tier.HOT


def test_tier_by_proximity_bands():
    assert classify_tier(0.8, TriggerIntent.WATCH, False) is Tier.HOT
    assert classify_tier(0.5, TriggerIntent.WATCH, False) is Tier.WARM
    assert classify_tier(0.1, TriggerIntent.WATCH, False) is Tier.COLD
    assert classify_tier(None, TriggerIntent.WATCH, False) is Tier.COLD


def test_cadence_table_intraday_tighter_than_swing():
    assert cadence_for(Tier.HOT, INTRADAY) < cadence_for(Tier.HOT, SWING)
    assert cadence_for(Tier.HOT, INTRADAY) < cadence_for(Tier.WARM, INTRADAY)
    assert cadence_for(Tier.COLD, SWING) == 90.0


# --------------------------- scheduler ---------------------------

def _sched(calls=8):
    return ObserveScheduler(SchedulerParams(calls_per_tick=calls))


def test_held_always_polled():
    s = _sched()
    due = s.select_due(0.0, ["A", "B"], held=["HELD1"])
    assert "HELD1" in due


def test_new_candidates_are_due_and_budget_bounded():
    s = _sched(calls=3)
    due = s.select_due(0.0, [f"C{i}" for i in range(10)], held=[])
    assert len(due) == 3  # budget bound (only 3 of 10 new candidates this tick)


def test_record_sets_next_check_and_not_due_until_cadence():
    s = _sched()
    s.record("A", tier=Tier.COLD, family=SWING, proximity=0.1, now=100.0)  # COLD SWING = 90s
    assert "A" not in s.select_due(120.0, ["A"], held=[])   # 20s later: not due
    assert "A" in s.select_due(200.0, ["A"], held=[])        # 100s later: due
    assert s.entry("A").tier is Tier.COLD
    assert s.entry("A").next_check_at == 100.0 + 90.0


def test_hot_prioritized_but_non_hot_reserved():
    # 8 HOT + 8 COLD all due; budget 8. HOT 우선이되 non-HOT도 일부(공정성, 굶김 방지).
    s = _sched(calls=8)
    for i in range(8):
        s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)   # next=2.0
        s.record(f"C{i}", tier=Tier.COLD, family=SWING, proximity=0.1, now=0.0)     # next=90.0
    # at t=100: all due. HOT next_check=2 (older relative), COLD next_check=90.
    due = s.select_due(100.0, [f"H{i}" for i in range(8)] + [f"C{i}" for i in range(8)], held=[])
    assert len(due) == 8
    hot_polled = sum(1 for d in due if d.startswith("H"))
    cold_polled = sum(1 for d in due if d.startswith("C"))
    assert hot_polled >= 6        # HOT 우선
    assert cold_polled >= 1       # non-HOT 예약(굶김 방지, FIX #3)


def test_fetch_failure_backs_off():
    s = _sched()
    s.record("A", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0, fetch_ok=True)
    assert s.entry("A").next_check_at == 2.0
    s.record("A", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=2.0, fetch_ok=False)
    assert s.entry("A").next_check_at > 2.0 + 2.0  # cadence * backoff(>1)


def test_prune_drops_stale_symbols():
    s = _sched()
    s.record("A", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)
    s.record("B", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)
    s.prune(["A"])
    assert s.entry("A") is not None and s.entry("B") is None
