"""EB-2: Band 상태기계 분기표 TDD (IN_BAND / FORCE / ABORT) · shadow store 배선."""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.entry.band_advance import (
    BandAction,
    decide_band_advance,
    mark_at_or_beyond_edge,
    mark_in_entry_zone,
    resolve_entry_zone,
)
from stockbot.entry.wait_better import WaitBetterPolicy
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
    is_legal_transition,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_NOW = datetime(2026, 7, 15, 1, 0, 0, tzinfo=UTC)
S = ScenarioState
#: 지표 전무(전 축 결측 = score 0) → thr 0.5 미만 → 항상 loose_fill (EB-3 규약).
_LOOSE_ALWAYS = WaitBetterPolicy(family="X", signal_ids=(), weights=(), thr=0.5)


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


# ── DK-18 S10-a: 상방 트리거 진입 구간 기하 ────────────────────────────────────
# 2026-09-04 실가동 원장(``band_transitions-2026-09-04.jsonl``) 재현.
#   scn_552aec2bc91569bc24f7183e / 396470 / SWING_BREAKOUT / BREAKOUT_WAIT
#   entry1 = entry1_best = band_best = band_worst = 6530 · stop 6347.63
#   WATCH →(mark 6410, enter_band) IN_BAND →(mark 6360, loose_fill) TRIGGERED
#   →(mark 6370, invalidation[trigger_level_break_intraday]) ABORTED · 익일 쿨다운
# 세 마크 전부 트리거 6530 **아래**이고, 무효화 술어(버퍼 0.5% → 6497.35 미만 발동)와 정면 모순.
_S10A_ENTRY1 = 6530.0
_S10A_STOP = 6347.63
_S10A_MARKS = (6410.0, 6360.0, 6370.0)


def _s10a_rec(archetype: Archetype = Archetype.BREAKOUT, **over) -> ScenarioRecord:
    base = {
        "symbol": "396470",
        "playbook": "SWING_BREAKOUT",
        "archetype": archetype,
        "entry1": _S10A_ENTRY1,
        "entry1_best": _S10A_ENTRY1,  # 실 원장: 전건 점 구간
        "stop": _S10A_STOP,
        "candidate_view": _view("396470"),
        "style": "SWING",
        "scan_strategy": "SWING_BREAKOUT",
        "entry_strategy": "BREAKOUT_WAIT",
        "invalidation": ("trigger_level_break_intraday",),
    }
    base.update(over)
    return ScenarioRecord(**base)


def _s10a_store(tmp_path) -> ScenarioQueueStore:
    return ScenarioQueueStore(
        tmp_path / "scenario_queue.json",
        ttl_hours_by_style={"DAY": 24.0, "SWING": 120.0},
        default_ttl_hours=24.0,
        cooldown_hours=24.0,
        approach_pct=0.01,
    )


def test_s10a_breakout_never_triggers_below_its_trigger_level(tmp_path):
    """재현 락: 9/4 실 마크 시퀀스를 그대로 돌려도 트리거 아래 격발·자기모순 ABORT 가 0."""
    store = _s10a_store(tmp_path)
    store.enqueue(_s10a_rec(), now=_NOW)
    transitions = []
    for i, mark in enumerate(_S10A_MARKS):
        transitions += store.advance_band(
            lambda _s, m=mark: m,
            now=_NOW + timedelta(seconds=i + 1),
            use_scenario_invalidation=True,
            wait_enabled=True,
            use_entry_gate_profile=True,
        )
    # 구 기하에서는 [enter_band, loose_fill, invalidation] 3전이가 났다.
    assert transitions == []
    (rec,) = store.active_records()
    assert rec.state is S.WATCH
    assert rec.first_touch_at is None
    # 쿨다운 각인 0 — 감시 행이 익일까지 잠기지 않는다.
    assert store.cooldowns(now=_NOW + timedelta(seconds=4)) == {}


def test_s10a_breakout_enters_band_only_at_or_above_trigger(tmp_path):
    """트리거 상회 = 진입 구간 도달. chase cap(3%) 안에서 loose_fill 로 TRIGGERED."""
    store = _s10a_store(tmp_path)
    store.enqueue(_s10a_rec(), now=_NOW)
    trs = store.advance_band(
        lambda _s: _S10A_ENTRY1, now=_NOW + timedelta(seconds=1),
        use_scenario_invalidation=True, wait_enabled=True, use_entry_gate_profile=True,
    )
    assert [(t.to_state, t.reason) for t in trs] == [(S.IN_BAND, "enter_band")]
    trs2 = store.advance_band(
        lambda _s: _S10A_ENTRY1 * 1.01, now=_NOW + timedelta(seconds=2),
        use_scenario_invalidation=True, wait_enabled=True, use_entry_gate_profile=True,
    )
    assert [(t.to_state, t.reason) for t in trs2] == [(S.TRIGGERED, "loose_fill")]
    (rec,) = store.active_records()
    assert rec.first_touch_at == (_NOW + timedelta(seconds=2)).isoformat()


def test_s10a_loose_fill_below_trigger_is_impossible_for_upward_setups(tmp_path):
    """EB-3 증명: 기하가 고쳐지면 레벨 아래 ``loose_fill`` 발화가 구조적으로 0."""
    for archetype in (Archetype.BREAKOUT, Archetype.RECLAIM):
        store = _s10a_store(tmp_path / archetype.value)
        store.enqueue(_s10a_rec(archetype), now=_NOW)
        fired = []
        # 스톱 바로 위 ~ 트리거 바로 아래를 촘촘히 훑는다(구 기하에선 전 구간이 "진입 구간").
        for i in range(40):
            mark = _S10A_STOP + (i + 1) * (_S10A_ENTRY1 - _S10A_STOP) / 41.0
            fired += store.advance_band(
                lambda _s, m=mark: m, now=_NOW + timedelta(seconds=i + 1),
                wait_enabled=True, use_entry_gate_profile=True,
            )
        assert fired == [], f"{archetype.value}: {fired}"


def test_s10a_upward_force_is_capped_at_the_chase_band(tmp_path):
    """edge(FORCE) 기준 = chase cap 상단. 구 기하에선 트리거 자체가 edge 라 캡이 없었다."""
    store = _s10a_store(tmp_path)
    store.enqueue(_s10a_rec(), now=_NOW)
    store.advance_band(lambda _s: _S10A_ENTRY1, now=_NOW + timedelta(seconds=1))
    # cap 안(+1%)에서는 FORCE 가 아니다(wait_policy 미주입 → NONE 유지).
    assert store.advance_band(
        lambda _s: _S10A_ENTRY1 * 1.01, now=_NOW + timedelta(seconds=2)
    ) == []
    # cap(3%) 밖 → FORCE.
    trs = store.advance_band(
        lambda _s: _S10A_ENTRY1 * 1.05, now=_NOW + timedelta(seconds=3)
    )
    assert [(t.to_state, t.reason) for t in trs] == [(S.TRIGGERED, "force_at_edge")]


def test_s10a_gap_above_chase_cap_does_not_chase_from_watch(tmp_path):
    """WATCH 에서 캡 위로 갭업 = 구간 밖 = 진입 없음(watcher QUEUE/리테스트 시맨틱과 정합)."""
    store = _s10a_store(tmp_path)
    store.enqueue(_s10a_rec(), now=_NOW)
    assert store.advance_band(
        lambda _s: _S10A_ENTRY1 * 1.10, now=_NOW + timedelta(seconds=1)
    ) == []
    assert store.active_records()[0].state is S.WATCH


def test_s10a_reclaim_uses_the_tighter_reclaim_chase_cap(tmp_path):
    """되찾기 캡(1.5%)이 돌파 캡(3%)보다 좁다 — WatcherParams SSOT 를 그대로 읽는다."""
    from stockbot.scenario.scenario_queue import scenario_entry_zone

    bo = scenario_entry_zone(_s10a_rec(Archetype.BREAKOUT))
    rc = scenario_entry_zone(
        _s10a_rec(Archetype.RECLAIM, playbook="INTRADAY_VWAP_RECLAIM",
                  entry_strategy="VWAP_RECLAIM_WAIT", scan_strategy=None),
    )
    assert bo is not None and rc is not None
    assert bo.lo == rc.lo == _S10A_ENTRY1          # 하한 = 트리거(점 구간이어도 동일)
    assert bo.hi == pytest.approx(_S10A_ENTRY1 * 1.03)
    assert rc.hi == pytest.approx(_S10A_ENTRY1 * 1.015)


def test_s10a_pullback_zone_is_byte_identical_to_the_legacy_geometry():
    """하방 터치 뮤테이션 락: 눌림 구간은 구 ``mark_in_entry_zone`` 과 전 격자에서 동일."""
    from stockbot.scenario.scenario_queue import scenario_entry_zone

    rec = _s10a_rec(Archetype.PULLBACK, playbook="INTRADAY_PULLBACK_RETEST",
                    entry_strategy="SUPPORT_WAIT", entry1_best=6400.0)
    zone = scenario_entry_zone(rec)
    assert zone is not None
    for i in range(0, 4001):
        mark = _S10A_STOP - 100.0 + i * 0.1
        legacy = mark_in_entry_zone(
            mark, band_best=6400.0, band_worst=_S10A_ENTRY1, plan_stop=_S10A_STOP,
        )
        assert zone.contains(mark) is legacy, mark


def test_s10a_band_advance_always_injects_the_archetype_zone(tmp_path, monkeypatch):
    """뮤테이션 락: ``_band_advance`` 가 구간 주입을 멈추면(=구 기하 폴백) 이 테스트가 깨진다."""
    import stockbot.scenario.scenario_queue as sq

    seen: list[object] = []
    real = sq.decide_band_advance

    def _spy(**kw):
        seen.append(kw.get("entry_zone"))
        return real(**kw)

    monkeypatch.setattr(sq, "decide_band_advance", _spy)
    store = _s10a_store(tmp_path)
    store.enqueue(_s10a_rec(), now=_NOW)
    store.advance_band(lambda _s: 6400.0, now=_NOW + timedelta(seconds=1))
    assert seen and all(z is not None for z in seen)
    assert seen[0].kind == "upward_trigger"
    assert seen[0].lo == _S10A_ENTRY1


def test_s10a_zone_respects_env_tuned_watcher_params(tmp_path):
    """캡은 watcher 와 같은 env 소스여야 한다 — 주입한 WatcherParams 가 구간 폭을 바꾼다."""
    from stockbot.entry.watch.watcher import WatcherParams
    from stockbot.scenario.scenario_queue import scenario_entry_zone

    tuned = WatcherParams(chase_cap_pct=1.0)
    zone = scenario_entry_zone(_s10a_rec(), watcher_params=tuned)
    assert zone is not None
    assert zone.hi == pytest.approx(_S10A_ENTRY1 * 1.01)


def test_s10a_legacy_geometry_still_reproduces_the_self_contradiction():
    """결함 자체의 재현·각인(회귀 방지의 반대편 락).

    구 기하(``entry_zone`` 미주입 = 하방 터치 식)를 9/4 실 마크에 그대로 돌리면 ①트리거 6,530 보다
    2.6% **아래**인 6,360 에서 TRIGGERED 가 되고 ②그 순간 국면이 post-touch 로 바뀌어 같은 좌표의
    ``trigger_level_break_intraday``(6,530x0.995 = 6,497.35 미만 발동)가 **곧바로** 발화한다 —
    진입과 무효화가 같은 가격대에서 서로를 부정하는 상태. 새 기하는 위 테스트들이 잠근다.
    """
    from stockbot.entry.band_advance import evaluate_setup_phase_guard
    from stockbot.scenario.invalidation import evaluate_invalidation

    coords = {
        "band_best": _S10A_ENTRY1, "band_worst": _S10A_ENTRY1, "plan_stop": _S10A_STOP,
    }
    pre = evaluate_setup_phase_guard(archetype="breakout", current_state="WATCH")
    a1, r1 = decide_band_advance(
        current_state="WATCH", mark=_S10A_MARKS[0], phase_guard=pre, **coords,
    )
    assert (a1, r1) == (BandAction.ENTER_BAND, "enter_band")  # 6,410 = 트리거 아래인데 밴드 진입
    in_band = evaluate_setup_phase_guard(archetype="breakout", current_state="IN_BAND")
    a2, r2 = decide_band_advance(
        current_state="IN_BAND", mark=_S10A_MARKS[1], phase_guard=in_band,
        wait_policy=_LOOSE_ALWAYS, **coords,
    )
    assert (a2, r2) == (BandAction.LOOSE_FILL, "loose_fill")  # 6,360 = 2.6% 아래에서 격발
    # 같은 마크가 TRIGGERED(post-touch) 에서는 즉시 무효 — 진입 조건과 무효 조건이 겹친다.
    post = evaluate_setup_phase_guard(archetype="breakout", current_state="TRIGGERED")
    report = evaluate_invalidation(
        ("trigger_level_break_intraday",),
        price=_S10A_MARKS[2], key_levels=KeyLevels(), trigger_ref=_S10A_ENTRY1,
        suppressed_conditions=post.suppressed_conditions,
    )
    assert report.invalidated is True
    assert report.fired == ("trigger_level_break_intraday",)
    # 새 기하에서는 같은 마크가 애초에 구간 밖이라 ①②가 성립하지 않는다.
    zone = resolve_entry_zone(archetype="breakout", chase_cap_pct=3.0, **coords)
    assert zone is not None
    assert not any(zone.contains(m) for m in _S10A_MARKS)
