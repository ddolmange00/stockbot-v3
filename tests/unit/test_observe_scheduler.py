"""적응형 관찰 cadence 스케줄러 테스트 — proximity 공식·tier·family·스케줄러 예산/공정성."""
from __future__ import annotations

from stockbot.app.runtime.observe_scheduler import (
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
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.watch.models import Archetype, WatchResult
from stockbot.entry.watch.watcher import WatcherParams
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_P = WatcherParams()  # chase_cap 3.0, wait_buffer 0.5, reclaim 1.5, pullback_band 1.0


def _watch(archetype, trigger, *, intent=TriggerIntent.WATCH, limit=None) -> WatchResult:
    return WatchResult(
        intent=intent, limit_price=limit, archetype=archetype,
        trigger_ref=trigger, ref_source="support" if archetype is Archetype.PULLBACK else "orb_high",
    )


def _cand(symbol, *, ctype="SWING_BREAKOUT") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=(ctype,),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(ctype,), key_levels=KeyLevels(support=1000.0),
        activation_required=(), risk_flags=(), engine_votes=(),
    )


# --------------------------- family ---------------------------

def test_candidate_family():
    # STR-3(2026-09-15): INTRADAY_* 유형 폐기 → 장중 cadence family 는 GAP/EVENT 접두만 남는다.
    assert candidate_family(_cand("A", ctype="GAP_FOLLOW")) == INTRADAY
    assert candidate_family(_cand("A", ctype="EVENT_DRIVEN")) == INTRADAY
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


def test_new_not_starved_by_saturated_hot():
    # P2-2 invariant #2: when >= budget candidates stay HOT and due every tick (a saturated near-entry
    # set), a NEVER-polled NEW candidate (sorts AFTER the overdue HOT rows) must STILL win a slot — a
    # first poll can never be permanently starved. budget 4, 8 HOT all due, 3 new → NEW reserve = 1.
    s = _sched(calls=4)
    for i in range(8):
        s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)  # next=2.0 (due @100)
    due = s.select_due(100.0, [f"H{i}" for i in range(8)] + ["N0", "N1", "N2"], held=[])
    assert len(due) == 4
    assert sum(1 for d in due if d.startswith("N")) >= 1  # NEW reserved → not starved (the FIX)
    assert sum(1 for d in due if d.startswith("H")) >= 1  # HOT still takes the majority


def test_hot_takes_full_budget_when_no_new_or_relaxed():
    # P2-2: a reserve only applies when that bucket has waiters; with NO new and NO relaxed, the whole
    # budget goes to HOT — an unused reserve must never waste a slot. 8 HOT due, budget 8 → all 8 HOT.
    s = _sched(calls=8)
    for i in range(8):
        s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)
    due = s.select_due(100.0, [f"H{i}" for i in range(8)], held=[])
    assert len(due) == 8
    assert all(d.startswith("H") for d in due)


def test_select_due_dedups_duplicate_input_symbols():
    # Codex MINOR: callers pre-dedup, but a duplicate input must never produce a duplicate poll
    # (double snapshot / over-budget). Defensive dict.fromkeys at the bucket loop.
    s = _sched(calls=3)
    due = s.select_due(0.0, ["N0", "N0", "N1"], held=[])
    assert due == ["N0", "N1"]  # deduped, order preserved, never ["N0","N0","N1"]


def test_scheduler_params_reject_bad_budget():
    # Codex + deep-review MAJOR: a misconfigured env must fail LOUD at boot, not silently freeze entries
    # (calls_per_tick 0 → budget 0 → no candidate ever polled) or drop held (negative slice).
    import pytest
    with pytest.raises(ValueError):
        SchedulerParams(calls_per_tick=0)
    with pytest.raises(ValueError):
        SchedulerParams(calls_per_tick=-1)
    with pytest.raises(ValueError):
        SchedulerParams(base_tick_sec=0.0)
    with pytest.raises(ValueError):
        SchedulerParams(stale_cap_sec=float("inf"))
    SchedulerParams(calls_per_tick=1)  # the tight throttle is valid (and now budget-safe)


def test_new_drains_over_ticks_under_hot_saturation():
    # The first-poll reserve BOUNDS the wait (not just >=1 once): a fresh batch of N new candidates
    # under permanent HOT saturation drains across ticks rather than never. budget 4, 4 HOT (always
    # due), 4 new → 1 new/tick reserve → all 4 new polled within 4 ticks.
    s = _sched(calls=4)
    for i in range(4):
        s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)
    new_syms = {"N0", "N1", "N2", "N3"}
    polled_new: set[str] = set()
    for tick in range(4):
        t = 100.0 + tick
        for i in range(4):  # keep HOT permanently due (re-arm each tick at the prior tier)
            s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=t - 0.5)
        due = s.select_due(t, [f"H{i}" for i in range(4)] + sorted(new_syms - polled_new), held=[])
        for d in due:
            if d in new_syms:
                polled_new.add(d)
                s.record(d, tier=Tier.COLD, family=SWING, proximity=0.1, now=t)  # polled → no longer new
    assert polled_new == new_syms  # every new candidate got a first poll within N ticks (not starved)


def test_select_due_never_exceeds_budget_even_tiny():
    # Codex CRITICAL: with NEW and non-HOT reserves both forced to >=1 at a tiny budget, a naive
    # ``budget - new_reserve - relaxed_reserve`` went NEGATIVE and a negative Python slice
    # ``hot_due[:-1]`` silently OVER-selected (e.g. budget=1 returned 6). The hard invariant across
    # every bucket mix: |select_due| <= calls_per_tick, no duplicates, only input symbols.
    for calls in (1, 2, 3, 4, 8):
        s = ObserveScheduler(SchedulerParams(calls_per_tick=calls))
        for i in range(5):
            s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)   # HOT due
            s.record(f"C{i}", tier=Tier.COLD, family=SWING, proximity=0.1, now=0.0)      # WARM/COLD due
        syms = [f"H{i}" for i in range(5)] + [f"C{i}" for i in range(5)] + [f"N{i}" for i in range(5)]
        due = s.select_due(100.0, syms, held=[])
        assert len(due) <= calls            # never exceeds budget (the CRITICAL fix)
        assert len(set(due)) == len(due)    # no duplicates
        assert set(due) <= set(syms)        # only input symbols, never a fabricated one


def test_non_hot_reserved_even_with_new_present():
    # Codex MAJOR: NEW grabbing all the leftover budget starved WARM/COLD even though a reserve was
    # computed — the reserve must be a REAL guarantee. budget 12; 20 HOT + 20 COLD + 20 NEW all due.
    s = _sched(calls=12)
    for i in range(20):
        s.record(f"H{i}", tier=Tier.HOT, family=INTRADAY, proximity=0.9, now=0.0)
        s.record(f"C{i}", tier=Tier.COLD, family=SWING, proximity=0.1, now=0.0)
    syms = [f"H{i}" for i in range(20)] + [f"C{i}" for i in range(20)] + [f"N{i}" for i in range(20)]
    due = s.select_due(100.0, syms, held=[])
    assert len(due) == 12
    assert sum(1 for d in due if d.startswith("C")) >= 1  # non-HOT reserved despite NEW present (FIX)
    assert sum(1 for d in due if d.startswith("N")) >= 1  # NEW still reserved
    assert sum(1 for d in due if d.startswith("H")) >= 1  # HOT still gets a share
