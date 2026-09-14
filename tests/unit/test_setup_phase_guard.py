"""DK-18 S3: 셋업 국면 가드 분기표 — 셀별 1케이스 + 소비자 3경로 파리티.

분기표(원칙 H) = archetype × 국면(pre-touch / post-touch) × 조건(스톱 하회 · 트리거 이탈 토큰).
표의 SSOT 는 :func:`trade.entry.band_advance.evaluate_setup_phase_guard` 하나이고, 이 파일은
①표 자체 ②그 표를 소비하는 3경로(band / pre-entry reeval / retest 래치)가 **같은 답**을 내는지를
잠근다. 2026-09-03 프리마켓 실사고(적재 154건 중 103건 첫 마크 ABORT)의 회귀 락.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta

import pytest

from stockbot.entry.band_advance import (
    BandAction,
    decide_band_advance,
    evaluate_setup_phase_guard,
    is_post_touch,
    touch_states_for,
)
from stockbot.entry.watch.models import Archetype
from stockbot.scenario.invalidation import (
    REASON_SETUP_PHASE,
    InvalidationStatus,
    evaluate_scenario_invalidation,
)
from stockbot.scenario.preentry_rescenario import (
    PreEntryAction,
    decide_preentry_rescenario,
)
from stockbot.scenario.scenario_queue import (
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
    scenario_phase_guard,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)

_NOW = datetime(2026, 9, 3, 0, 0, tzinfo=UTC)

_PRE_STATES = ("WATCH", "APPROACH")
_TRIGGER_TOKENS = ("trigger_level_break_intraday", "trigger_level_break_close")
_VWAP_TOKENS = ("vwap_loss_intraday", "vwap_loss_close")
_SUPPORT_TOKENS = ("support_break_intraday", "support_break_close", "zone_break_close")


# ── 분기표 셀 ──────────────────────────────────────────────────────────────────
# (archetype, state, first_touch_at) -> (stop_breach_aborts, 억제 토큰 집합)
# 근거는 각 행 주석 1줄. 미상 archetype 은 기존 거동(전부 적용) 폴백.
_TABLE = [
    # 돌파 pre-touch: 트리거 아래 대기가 정상 상태 → 스톱 하회·트리거 이탈 둘 다 비적용
    ("breakout", "WATCH", None, False, set(_TRIGGER_TOKENS)),
    ("breakout", "APPROACH", None, False, set(_TRIGGER_TOKENS)),
    # 돌파 IN_BAND: 밴드는 stop<mark<=entry1 라 "트리거 아래 무장" — 아직 경유 아님
    ("breakout", "IN_BAND", None, False, set(_TRIGGER_TOKENS)),
    # 돌파 post-touch: 트리거를 실제로 넘음 → 계획 손절·failed breakout 전부 유효
    ("breakout", "TRIGGERED", None, True, set()),
    ("breakout", "RETEST_ARMED", None, True, set()),
    ("breakout", "WATCH", "2026-09-03T00:00:00+00:00", True, set()),
    # 되찾기: 돌파와 같은 상방 트리거 기하(watcher._breakout 위임) + vwap 이 곧 트리거라 vwap_loss 도 억제
    ("reclaim", "WATCH", None, False, set(_TRIGGER_TOKENS) | set(_VWAP_TOKENS)),
    ("reclaim", "IN_BAND", None, False, set(_TRIGGER_TOKENS) | set(_VWAP_TOKENS)),
    ("reclaim", "TRIGGERED", None, True, set()),
    # 눌림: 위에서 지지로 내려오는 셋업 → pre-entry 스톱 하회 = 지지 붕괴(011070 교정 보존)
    ("pullback", "WATCH", None, True, set()),
    ("pullback", "APPROACH", None, True, set()),
    ("pullback", "IN_BAND", None, True, set()),
    ("pullback", "TRIGGERED", None, True, set()),
    # 미상 archetype = 보수 폴백(기존 거동)
    (None, "WATCH", None, True, set()),
    ("some_future_archetype", "WATCH", None, True, set()),
]


@pytest.mark.parametrize(
    ("archetype", "state", "touch_at", "stop_aborts", "suppressed"), _TABLE
)
def test_branch_table_cell(archetype, state, touch_at, stop_aborts, suppressed):
    g = evaluate_setup_phase_guard(
        archetype=archetype, current_state=state, first_touch_at=touch_at
    )
    assert g.stop_breach_aborts is stop_aborts
    assert set(g.suppressed_conditions) == suppressed
    # support_break 은 어느 셀에서도 억제되지 않는다(셋업 기반 구조 축이라 pre-touch 에도 유효).
    assert not (set(_SUPPORT_TOKENS) & set(g.suppressed_conditions))


def test_touch_states_are_archetype_specific():
    assert touch_states_for("breakout") == {"TRIGGERED", "RETEST_ARMED"}
    assert touch_states_for("reclaim") == {"TRIGGERED", "RETEST_ARMED"}
    assert touch_states_for("pullback") == {"IN_BAND", "TRIGGERED", "RETEST_ARMED"}
    assert touch_states_for(None) == {"IN_BAND", "TRIGGERED", "RETEST_ARMED"}


def test_first_touch_stamp_wins_over_state():
    assert is_post_touch("WATCH", "2026-09-03T00:00:00+00:00", "breakout") is True
    assert is_post_touch("WATCH", None, "breakout") is False
    assert is_post_touch("WATCH", "   ", "breakout") is False  # 공백은 각인 아님


# ── 소비자 1: band 판정 ────────────────────────────────────────────────────────
@pytest.mark.parametrize("state", _PRE_STATES)
def test_band_breakout_pre_touch_below_stop_is_not_abort(state):
    """000370 실좌표: mark 8,580 / entry 8,980 / stop 8,790 — 돌파 대기의 정상 상태."""
    g = evaluate_setup_phase_guard(archetype="breakout", current_state=state)
    action, _ = decide_band_advance(
        current_state=state, mark=8580.0, band_best=8980.0, band_worst=8980.0,
        plan_stop=8790.0, phase_guard=g,
    )
    assert action is BandAction.NONE


@pytest.mark.parametrize("state", _PRE_STATES)
def test_band_pullback_pre_touch_below_stop_still_aborts(state):
    g = evaluate_setup_phase_guard(archetype="pullback", current_state=state)
    action, reason = decide_band_advance(
        current_state=state, mark=8580.0, band_best=8980.0, band_worst=8980.0,
        plan_stop=8790.0, phase_guard=g,
    )
    assert (action, reason) == (BandAction.ABORT, "price_stop")


def test_band_breakout_post_touch_below_stop_aborts():
    g = evaluate_setup_phase_guard(
        archetype="breakout", current_state="TRIGGERED", first_touch_at="2026-09-03T00:00:00+00:00"
    )
    action, reason = decide_band_advance(
        current_state="TRIGGERED", mark=8580.0, band_best=8980.0, band_worst=8980.0,
        plan_stop=8790.0, phase_guard=g,
    )
    assert (action, reason) == (BandAction.ABORT, "price_stop")


def test_band_no_guard_keeps_legacy_behaviour():
    """가드 미주입 호출부는 거동 불변(스톱 하회 항상 ABORT)."""
    action, reason = decide_band_advance(
        current_state="WATCH", mark=8580.0, band_best=8980.0, band_worst=8980.0,
        plan_stop=8790.0,
    )
    assert (action, reason) == (BandAction.ABORT, "price_stop")


# ── 소비자 2: pre-entry 재판정 ─────────────────────────────────────────────────
@pytest.mark.parametrize(
    ("archetype", "expected"),
    [
        ("breakout", PreEntryAction.HOLD),
        ("reclaim", PreEntryAction.HOLD),
        ("pullback", PreEntryAction.ABORT),
        (None, PreEntryAction.ABORT),  # 미상 = 기존 거동
    ],
)
def test_preentry_pre_touch_stop_breach_matches_table(archetype, expected):
    d = decide_preentry_rescenario(
        entry1=8980.0, stop=8790.0, target=None, last_price=8580.0, snapshot=None,
        archetype=archetype, current_state="WATCH",
    )
    assert d.action is expected


def test_preentry_post_touch_breakout_still_aborts():
    d = decide_preentry_rescenario(
        entry1=8980.0, stop=8790.0, target=None, last_price=8580.0, snapshot=None,
        archetype="breakout", current_state="TRIGGERED",
    )
    assert (d.action, d.reason) == (PreEntryAction.ABORT, "price_below_scenario_stop")


# ── 소비자 3: 무효화 토큰 억제(침묵 드롭 아님) ─────────────────────────────────
def _candidate(symbol: str = "000370") -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=50.0, intraday_potential_score=50.0,
        swing_context_score=50.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=("SWING_BREAKOUT",),
        key_levels=KeyLevels(support=8000.0), activation_required=(),
        risk_flags=(), engine_votes=(),
    )


def _record(archetype: Archetype, invalidation: tuple[str, ...], **kw) -> ScenarioRecord:
    return ScenarioRecord(
        symbol="000370", playbook="SWING_BREAKOUT", archetype=archetype,
        entry1=8980.0, stop=8790.0, candidate_view=_candidate(),
        style="SWING", invalidation=invalidation, **kw,
    )


def test_suppressed_token_is_skipped_with_reason_not_dropped():
    rec = _record(Archetype.BREAKOUT, ("trigger_level_break_intraday",))
    g = scenario_phase_guard(rec)
    report = evaluate_scenario_invalidation(
        rec, price=8580.0, suppressed_conditions=g.suppressed_conditions
    )
    assert report.invalidated is False
    (v,) = report.verdicts
    assert v.status is InvalidationStatus.SKIPPED
    assert v.reason == REASON_SETUP_PHASE          # 사유가 남는다(침묵 드롭 금지)
    assert "trigger_level_break_intraday" in report.skipped


def test_support_break_still_fires_for_pre_touch_breakout():
    """구조 축(support)은 국면과 무관하게 유효 — 억제 범위가 과하지 않음을 잠근다."""
    rec = _record(Archetype.BREAKOUT, ("support_break_intraday",))
    g = scenario_phase_guard(rec)
    report = evaluate_scenario_invalidation(
        rec, price=7000.0, suppressed_conditions=g.suppressed_conditions
    )
    assert report.invalidated is True
    assert "support_break_intraday" in report.fired


def test_post_touch_breakout_trigger_break_fires_again():
    rec = _record(
        Archetype.BREAKOUT, ("trigger_level_break_intraday",),
        state=ScenarioState.TRIGGERED, first_touch_at="2026-09-03T00:00:00+00:00",
    )
    g = scenario_phase_guard(rec)
    report = evaluate_scenario_invalidation(
        rec, price=8580.0, suppressed_conditions=g.suppressed_conditions
    )
    assert report.invalidated is True


# ── 큐 통합: 첫 경유 각인 + 오발화 봉쇄 ────────────────────────────────────────
def test_advance_band_breakout_below_stop_survives_and_is_not_cooled_down(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_record(Archetype.BREAKOUT, ("trigger_level_break_intraday",)), now=_NOW)
    trs = store.advance_band(
        lambda _s: 8580.0, now=_NOW + timedelta(seconds=1), use_scenario_invalidation=True
    )
    assert trs == []
    (rec,) = store.active_records()
    assert rec.state is ScenarioState.WATCH
    assert rec.first_touch_at is None
    assert store.cooldowns(now=_NOW + timedelta(seconds=1)) == {}


def test_advance_band_breakout_stamps_first_touch_only_at_trigger(tmp_path):
    """S10-a 이후: 트리거(8,980) **아래**는 IN_BAND 도 아니다 — 각인은 트리거 상회 후에만."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_record(Archetype.BREAKOUT, ()), now=_NOW)
    # 트리거 아래(8,900) = 정상 대기 → 상태 전진 0 · 각인 없음
    assert store.advance_band(lambda _s: 8900.0, now=_NOW + timedelta(seconds=1)) == []
    (rec,) = store.active_records()
    assert rec.state is ScenarioState.WATCH
    assert rec.first_touch_at is None
    # 트리거 도달(mark >= entry1) → 진입 구간 안 → ENTER_BAND. 아직 각인 아님(TRIGGERED 에서 각인).
    store.advance_band(lambda _s: 9000.0, now=_NOW + timedelta(seconds=2))
    (rec,) = store.active_records()
    assert rec.state is ScenarioState.IN_BAND
    assert rec.first_touch_at is None
    # chase cap(3%) 밖 = 구간 이탈 edge → FORCE → TRIGGERED → 각인
    store.advance_band(lambda _s: 9300.0, now=_NOW + timedelta(seconds=3))
    (rec,) = store.active_records()
    assert rec.state is ScenarioState.TRIGGERED
    assert rec.first_touch_at == (_NOW + timedelta(seconds=3)).isoformat()


def test_first_touch_at_round_trips_through_disk(tmp_path):
    store = ScenarioQueueStore(tmp_path / "q.json")
    store.enqueue(_record(Archetype.BREAKOUT, ()), now=_NOW)
    # FORCE 는 IN_BAND 경유 후에만(011070 교정) → 밴드 진입 1패스 + edge 1패스.
    # S10-a: 돌파의 밴드 진입은 트리거 상회부터, edge 는 chase cap(8,980x1.03 = 9,249.4) 위.
    store.advance_band(lambda _s: 9000.0, now=_NOW + timedelta(seconds=1))
    store.advance_band(lambda _s: 9300.0, now=_NOW + timedelta(seconds=2))
    reopened = ScenarioQueueStore(tmp_path / "q.json")
    (rec,) = reopened.active_records()
    assert rec.state is ScenarioState.TRIGGERED
    assert rec.first_touch_at == (_NOW + timedelta(seconds=2)).isoformat()


def test_pullback_below_stop_still_aborts_in_queue(tmp_path):
    """011070 교정 보존: 눌림은 pre-entry 스톱 하회에서 여전히 ABORT + 쿨다운."""
    store = ScenarioQueueStore(tmp_path / "q.json")
    rec = ScenarioRecord(
        symbol="011070", playbook="SWING_PULLBACK_BUY", archetype=Archetype.PULLBACK,
        entry1=8980.0, stop=8790.0, candidate_view=_candidate("011070"), style="SWING",
    )
    store.enqueue(rec, now=_NOW)
    at = _NOW + timedelta(seconds=1)
    trs = store.advance_band(lambda _s: 8580.0, now=at)
    assert [(t.to_state, t.reason) for t in trs] == [(ScenarioState.ABORTED, "price_stop")]
    assert store.active_records() == []
    assert "011070|SWING_PULLBACK_BUY" in store.cooldowns(now=at)
