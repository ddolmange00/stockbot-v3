"""EB-2: Band 상태기계 분기표 TDD (IN_BAND / FORCE / ABORT) · shadow store 배선."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest
from trade.entry.band_advance import (
    BandAction,
    decide_band_advance,
    mark_at_or_beyond_edge,
    mark_in_entry_zone,
)
from trade.entry.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
    is_legal_transition,
)
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_NOW = datetime(2026, 7, 15, 1, 0, 0, tzinfo=UTC)
S = ScenarioState


def _view(symbol: str = "005930") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _rec(**over) -> ScenarioRecord:
    base = {
        "symbol": "005930",
        "playbook": "INTRADAY_PULLBACK_RETEST",
        "archetype": Archetype.PULLBACK,
        "entry1": 100.0,  # worst
        "entry1_best": 95.0,
        "stop": 90.0,
        "candidate_view": _view(),
        "style": "DAY",
    }
    base.update(over)
    return ScenarioRecord(**base)


# ── 순수 predicate ────────────────────────────────────────────────────────────
@pytest.mark.parametrize(
    "mark,best,worst,stop,expect",
    [
        (97.0, 95.0, 100.0, 90.0, True),   # mid band
        (95.0, 95.0, 100.0, 90.0, True),   # best
        (100.0, 95.0, 100.0, 90.0, True),  # worst inclusive
        (94.0, 95.0, 100.0, 90.0, True),   # below best still favorable
        (90.0, 95.0, 100.0, 90.0, False),  # at stop
        (89.0, 95.0, 100.0, 90.0, False),  # through stop
        (101.0, 95.0, 100.0, 90.0, False), # beyond worst
        (None, 95.0, 100.0, 90.0, False),
    ],
)
def test_mark_in_entry_zone_branch_table(mark, best, worst, stop, expect):
    assert mark_in_entry_zone(mark, band_best=best, band_worst=worst, plan_stop=stop) is expect


@pytest.mark.parametrize(
    "mark,worst,force,expect",
    [
        (100.0, 100.0, True, True),
        (101.0, 100.0, True, True),
        (99.0, 100.0, True, False),
        (100.0, 100.0, False, False),  # force_at_edge off
        (None, 100.0, True, False),
    ],
)
def test_mark_at_edge_branch_table(mark, worst, force, expect):
    assert mark_at_or_beyond_edge(mark, band_worst=worst, force_at_edge=force) is expect


# ── decide_band_advance 분기표 ────────────────────────────────────────────────
def test_watch_enter_band_mid():
    a, r = decide_band_advance(
        current_state="WATCH", mark=97.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.ENTER_BAND and r == "enter_band"


def test_watch_force_at_edge_priority_over_enter():
    """점 구간·edge 첫 터치 = FORCE (ENTER 거치지 않음)."""
    a, r = decide_band_advance(
        current_state="WATCH", mark=100.0,
        band_best=100.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.FORCE and r == "force_at_edge"


def test_in_band_force_at_edge():
    a, r = decide_band_advance(
        current_state="IN_BAND", mark=100.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.FORCE and r == "force_at_edge"


def test_in_band_stay_when_not_edge():
    a, _r = decide_band_advance(
        current_state="IN_BAND", mark=97.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.NONE


def test_invalidation_beats_force():
    a, r = decide_band_advance(
        current_state="IN_BAND", mark=100.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
        invalidation_hit=True,
    )
    assert a is BandAction.ABORT and r == "invalidation"


def test_price_stop_abort():
    a, r = decide_band_advance(
        current_state="IN_BAND", mark=90.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.ABORT and r == "price_stop"


def test_force_at_edge_false_no_force():
    a, _ = decide_band_advance(
        current_state="WATCH", mark=100.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
        force_at_edge=False,
    )
    # edge off → enter (in zone) not force
    assert a is BandAction.ENTER_BAND


def test_gap_through_worst_from_watch_forces():
    """마지노선 위로 gap = FORCE (구간 밖 무한 WAIT 금지)."""
    a, r = decide_band_advance(
        current_state="WATCH", mark=105.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.FORCE and r == "force_at_edge"


def test_mark_none_stays():
    a, _ = decide_band_advance(
        current_state="WATCH", mark=None,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.NONE


# ── 전이표 합법성 ─────────────────────────────────────────────────────────────
def test_in_band_legal_transitions():
    assert is_legal_transition(S.WATCH, S.IN_BAND)
    assert is_legal_transition(S.APPROACH, S.IN_BAND)
    assert is_legal_transition(S.IN_BAND, S.TRIGGERED)
    assert is_legal_transition(S.IN_BAND, S.ABORTED)
    assert is_legal_transition(S.IN_BAND, S.EXPIRED)
    assert not is_legal_transition(S.IN_BAND, S.ENTERED_LEG1)  # fire via TRIGGERED
    assert not is_legal_transition(S.IN_BAND, S.WATCH)


# ── store.advance_band (shadow) ───────────────────────────────────────────────
def _store(tmp_path) -> ScenarioQueueStore:
    return ScenarioQueueStore(
        tmp_path / "scenario_queue.json",
        ttl_hours_by_style={"DAY": 24.0, "SWING": 120.0},
        default_ttl_hours=24.0,
        cooldown_hours=24.0,
        approach_pct=0.01,
    )


def test_advance_band_watch_to_in_band(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_rec(entry1=100.0, entry1_best=95.0, stop=90.0), now=_NOW)
    trs = store.advance_band(lambda _s: 97.0, now=_NOW)
    assert len(trs) == 1
    assert trs[0].to_state is S.IN_BAND
    assert trs[0].reason == "enter_band"
    assert store.active_records()[0].state is S.IN_BAND


def test_advance_band_in_band_force_to_triggered(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_rec(entry1=100.0, entry1_best=95.0, stop=90.0), now=_NOW)
    store.advance_band(lambda _s: 97.0, now=_NOW)
    trs = store.advance_band(lambda _s: 100.0, now=_NOW + timedelta(seconds=1))
    assert len(trs) == 1
    assert trs[0].from_state is S.IN_BAND
    assert trs[0].to_state is S.TRIGGERED
    assert trs[0].reason == "force_at_edge"
    assert store.active_records()[0].state is S.TRIGGERED


def test_advance_band_point_band_immediate_force(tmp_path):
    """점 구간(best=worst): 마지노선 터치 = WATCH→TRIGGERED 즉시 FORCE."""
    store = _store(tmp_path)
    store.enqueue(
        _rec(entry1=100.0, entry1_best=100.0, stop=90.0), now=_NOW,
    )
    trs = store.advance_band(lambda _s: 100.0, now=_NOW)
    assert len(trs) == 1
    assert trs[0].to_state is S.TRIGGERED
    assert trs[0].reason == "force_at_edge"


def test_advance_band_abort_on_invalidation(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_rec(), now=_NOW)
    store.advance_band(lambda _s: 97.0, now=_NOW)
    trs = store.advance_band(
        lambda _s: 97.0,
        now=_NOW + timedelta(seconds=1),
        invalidation_fn=lambda _r: True,
    )
    assert len(trs) == 1
    assert trs[0].to_state is S.ABORTED
    assert trs[0].reason == "invalidation"
    assert store.active_records() == []  # terminal evict


def test_advance_band_abort_on_price_stop(tmp_path):
    store = _store(tmp_path)
    store.enqueue(_rec(entry1=100.0, entry1_best=95.0, stop=90.0), now=_NOW)
    store.advance_band(lambda _s: 97.0, now=_NOW)
    trs = store.advance_band(lambda _s: 90.0, now=_NOW + timedelta(seconds=1))
    assert len(trs) == 1
    assert trs[0].to_state is S.ABORTED
    assert trs[0].reason == "price_stop"


def test_advance_band_does_not_touch_entered(tmp_path):
    """포지션 有 상태 무접촉(order-path 안전)."""
    store = _store(tmp_path)
    enq = store.enqueue(_rec(), now=_NOW)
    assert enq is not None
    # force to triggered then fire
    store.advance_band(lambda _s: 100.0, now=_NOW)
    store.record_fire(enq.scenario_id or store.active_records()[0].scenario_id, "leg1", now=_NOW)
    before = store.active_records()[0].state
    assert before is S.ENTERED_LEG1
    trs = store.advance_band(lambda _s: 50.0, now=_NOW + timedelta(seconds=1))
    assert trs == []
    assert store.active_records()[0].state is S.ENTERED_LEG1
