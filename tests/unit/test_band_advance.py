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


def test_watch_edge_touch_enters_band_not_force():
    """점 구간·위에서 내려온 첫 터치 = ENTER_BAND (FORCE 는 IN_BAND 경유 후에만 — 방향성 교정)."""
    a, r = decide_band_advance(
        current_state="WATCH", mark=100.0,
        band_best=100.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.ENTER_BAND and r == "enter_band"


def test_watch_mark_far_above_band_no_force():
    """011070 실사고 재현: 눌림 대기(밴드 340k)·가격 592k(밴드 위 +74%) → 격발 없음(미도달=NONE).

    구 거동은 mark >= worst 를 WATCH 에서도 FORCE 로 격발해, 마크가 흐르는 첫 틱에 모든 눌림
    시나리오가 즉시 TRIGGERED 됐다(2026-07-20 눌림 5건 전건)."""
    a, r = decide_band_advance(
        current_state="WATCH", mark=592000.0,
        band_best=340000.0, band_worst=340000.0, plan_stop=301000.0,
    )
    assert a is BandAction.NONE and r is None
    # APPROACH 도 동일(근접 라벨은 관측일 뿐 격발 아님)
    a2, _ = decide_band_advance(
        current_state="APPROACH", mark=592000.0,
        band_best=340000.0, band_worst=340000.0, plan_stop=301000.0,
    )
    assert a2 is BandAction.NONE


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


def test_gap_through_worst_from_watch_no_chase():
    """WATCH 에서 마지노선 위 gap = 추격 금지(NONE). worst 는 최대 허용 진입가(마지노선)라 그 위
    진입은 계획 위반이다 — 밴드를 경유하지 않은 위 가격은 FORCE 사유가 아니다(011070 실사고와 동일
    기하). '구간 밖 무한 WAIT' 우려는 TTL 만료(ttl_expired)가 담당한다."""
    a, r = decide_band_advance(
        current_state="WATCH", mark=105.0,
        band_best=95.0, band_worst=100.0, plan_stop=90.0,
    )
    assert a is BandAction.NONE and r is None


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


def test_advance_band_point_band_touch_then_force(tmp_path):
    """점 구간(best=worst): 첫 터치 = IN_BAND 진입, 밴드 유지·이탈 틱에서 FORCE(방향성 교정 2-tick)."""
    store = _store(tmp_path)
    store.enqueue(
        _rec(entry1=100.0, entry1_best=100.0, stop=90.0), now=_NOW,
    )
    trs = store.advance_band(lambda _s: 100.0, now=_NOW)
    assert len(trs) == 1
    assert trs[0].to_state is S.IN_BAND
    assert trs[0].reason == "enter_band"
    trs2 = store.advance_band(lambda _s: 100.0, now=_NOW + timedelta(seconds=1))
    assert len(trs2) == 1
    assert trs2[0].to_state is S.TRIGGERED
    assert trs2[0].reason == "force_at_edge"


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
    # touch → IN_BAND, edge 유지 틱 → FORCE(TRIGGERED), then fire
    store.advance_band(lambda _s: 100.0, now=_NOW)
    store.advance_band(lambda _s: 100.0, now=_NOW + timedelta(milliseconds=1))
    store.record_fire(enq.scenario_id or store.active_records()[0].scenario_id, "leg1", now=_NOW)
    before = store.active_records()[0].state
    assert before is S.SUBMITTED_LEG1
    trs = store.advance_band(lambda _s: 50.0, now=_NOW + timedelta(seconds=1))
    assert trs == []
    assert store.active_records()[0].state is S.SUBMITTED_LEG1
