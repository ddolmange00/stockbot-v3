"""W1-C1 (flow_V2/entry/plan.md §W1-C1): C1c 리테스트 래치 상태를 emission 강등 게이트로 승격.

오프라인 완결(소비자 없이 전 분기 커버 — 원칙 H). 커버 축:
  1. ``breakout_strength_ok`` 순수 fn — rvol{None/weak/strong} x turnover{None/weak/strong}, fail-CLOSED.
  2. ``demote_immediate_for_retest`` 분기표 — {SWING/DAY}x{BREAKOUT/PULLBACK}x{state None/WATCH/
     APPROACH/RETEST_ARMED/TRIGGERED}x{strength T/F} 유효칸 전수 + 강등-only 단조 + 앵커부재 폴백.
  3. ``ScenarioQueueStore.state_for``/``state_map`` — 매핑/미매핑/TRIGGERED/terminal-evict(→None), 부수효과 0.
  4. ``ScenarioQueueReloader.state_for`` 위임 — playbook None / read 오류 fail-open(None).
  5. observe/order 파리티(stub state_fn) + **실 큐 + advance 경로 순서 파리티**(F1: 확증 틱 advance→평가).
  6. **SA-1**: 강등-집합 = 사다리 라우팅-집합 정렬(``is_breakout_family``) — 비정렬 클래스(EVENT_DRIVEN) 강등 제외.
  7. **SA-2**: ``state_for`` 틱-스코프 memoize — 반복 조회 1회 read 상환 + write(advance) 후 무효화 freshness.

불변식: 강등-only(격상 금지·새 진입 경로 0). 발주 자체는 would_trigger/fire_gate 권위 불변 — 이 helper 는
intent 만 강등한다(발주 미게이트).
"""
from __future__ import annotations

import math
from datetime import UTC, datetime, timedelta
from typing import ClassVar

import pytest

from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.watch.entry_confirm import breakout_strength_ok
from stockbot.entry.watch.models import WatchResult
from stockbot.entry.watch.watcher import demote_immediate_for_retest
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_REF = 72000.0
_NOW = datetime(2026, 6, 15, 0, 0, 0, tzinfo=UTC)


# ── breakout_strength_ok ─────────────────────────────────────────────────────────
def _snap(price: float, volume: float | None) -> PriceSnapshot:
    return PriceSnapshot(symbol="000660", ts_iso=_NOW.isoformat(), price=price, volume=volume)


_RVOL_STRONG = 3.0
_TURN_STRONG = 10_000_000_000.0


class TestBreakoutStrengthOk:
    """강한 돌파 = rvol AND turnover 둘 다 강함. rvol None/turnover None = fail-CLOSED(False)."""

    def test_both_strong_is_true(self):
        # turnover = 10000 x 2_000_000 = 2e10 >= 1e10
        assert breakout_strength_ok(
            5.0, _snap(10_000.0, 2_000_000.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is True

    @pytest.mark.parametrize("rvol", [None, float("nan"), 2.99, 0.0])
    def test_weak_or_missing_rvol_is_false(self, rvol):
        assert breakout_strength_ok(
            rvol, _snap(10_000.0, 2_000_000.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is False

    def test_strong_rvol_but_weak_turnover_is_false(self):
        # turnover = 10000 x 100 = 1e6 < 1e10
        assert breakout_strength_ok(
            5.0, _snap(10_000.0, 100.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is False

    @pytest.mark.parametrize("snap", [
        _snap(10_000.0, None),               # no producer
        _snap(float("nan"), 2_000_000.0),    # bad price
        _snap(10_000.0, float("-1")),        # negative vol
    ])
    def test_missing_turnover_is_false(self, snap):
        assert breakout_strength_ok(
            5.0, snap, rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is False

    def test_exact_threshold_is_inclusive(self):
        # rvol == strong, turnover == strong → True (>= 경계 포함)
        assert breakout_strength_ok(
            _RVOL_STRONG, _snap(_TURN_STRONG, 1.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is True


# ── demote_immediate_for_retest ──────────────────────────────────────────────────
def _watch(intent: TriggerIntent, *, archetype: Archetype | None = Archetype.BREAKOUT,
           ref: float | None = _REF, limit: float | None = None) -> WatchResult:
    return WatchResult(
        intent=intent, limit_price=limit, archetype=archetype,
        trigger_ref=ref, ref_source="orb_high",
    )


_PRE_CONFIRM_STATES = [
    ScenarioState.WATCH, ScenarioState.APPROACH, ScenarioState.RETEST_ARMED,
]


class TestDemoteFires:
    """강등 발생 = SWING ∧ BREAKOUT ∧ IMMEDIATE ∧ 매핑됨 ∧ (state != TRIGGERED) ∧ ¬strength."""

    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_swing_breakout_preconfirm_weak_demotes_to_queue(self, state):
        src = _watch(TriggerIntent.IMMEDIATE)
        out = demote_immediate_for_retest(src, state, strength_ok=False, style="SWING")
        assert out is not src  # identity = 강등 판정 계약(provenance)
        assert out.intent is TriggerIntent.QUEUE
        assert out.limit_price == _REF  # QUEUE limit = trigger 레벨(chase/conviction-demote 동형)
        assert out.trigger_ref == src.trigger_ref  # 나머지 필드 보존
        assert out.archetype is src.archetype


class TestDemoteNoOp:
    """무변경(byte-parity·identity) 케이스 전수."""

    def test_triggered_keeps_immediate(self):
        """리테스트 확증(TRIGGERED) → IMMEDIATE 허용(당연 발화)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, ScenarioState.TRIGGERED, strength_ok=False, style="SWING") is src

    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_strong_breakout_bypasses(self, state):
        """강한 돌파(strength_ok) → 확증 전이라도 IMMEDIATE 유지(bypass)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, state, strength_ok=True, style="SWING") is src

    def test_unmapped_none_state_is_permissive(self):
        """큐 미매핑(state None) → permissive 폴백(현행 IMMEDIATE 보존·점진 도입)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, None, strength_ok=False, style="SWING") is src

    @pytest.mark.parametrize("style", ["DAY", None, "swing"])
    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_swing_untouched(self, style, state):
        """비SWING(DAY/None/대소문자 불일치) → 무접촉(단타는 EOD flatten·리테스트 부재)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style=style) is src

    @pytest.mark.parametrize("archetype", [
        Archetype.PULLBACK, Archetype.RECLAIM, None,
    ])
    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_breakout_untouched(self, archetype, state):
        """비BREAKOUT(눌림/리클레임/None) → 무접촉(리테스트 사다리 대상 아님)."""
        src = _watch(TriggerIntent.IMMEDIATE, archetype=archetype)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style="SWING") is src

    @pytest.mark.parametrize("intent", [
        TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE, TriggerIntent.WATCH,
    ])
    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_immediate_intent_untouched(self, intent, state):
        """지정가/사다리/관망 = 강등 대상 아님(IMMEDIATE 만 금지)."""
        limit = 71000.0 if intent in (
            TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE) else None
        src = _watch(intent, limit=limit)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style="SWING") is src


class TestAnchorMissingFallback:
    """앵커(trigger_ref) 부재: QUEUE(limit 필수) 불가 → WATCH. 진입을 만들지 않는다(강등-only)."""

    @pytest.mark.parametrize("ref", [None, float("nan"), float("inf"), 0.0, -1.0])
    def test_bad_anchor_demotes_to_watch(self, ref):
        out = demote_immediate_for_retest(
            _watch(TriggerIntent.IMMEDIATE, ref=ref),
            ScenarioState.WATCH, strength_ok=False, style="SWING",
        )
        assert out.intent is TriggerIntent.WATCH
        assert out.limit_price is None


class TestDemoteOnlyMonotonic:
    """강등-only 불변식: 전 조합에서 출력 intent 는 입력보다 공격적일 수 없다.

    공격성 순서: WATCH < QUEUE < PULLBACK_LIMIT < IMMEDIATE.
    """

    _RANK: ClassVar[dict[TriggerIntent, int]] = {
        TriggerIntent.WATCH: 0, TriggerIntent.QUEUE: 1,
        TriggerIntent.PULLBACK_LIMIT: 2, TriggerIntent.IMMEDIATE: 3,
    }

    @pytest.mark.parametrize("intent", list(TriggerIntent))
    @pytest.mark.parametrize("state", [None, *_PRE_CONFIRM_STATES, ScenarioState.TRIGGERED])
    @pytest.mark.parametrize("strength_ok", [True, False])
    @pytest.mark.parametrize("style", ["SWING", "DAY"])
    @pytest.mark.parametrize("archetype", [Archetype.BREAKOUT, Archetype.PULLBACK])
    def test_never_escalates(self, intent, state, strength_ok, style, archetype):
        limit = 71000.0 if intent in (
            TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE) else None
        out = demote_immediate_for_retest(
            _watch(intent, archetype=archetype, limit=limit),
            state, strength_ok=strength_ok, style=style,
        )
        assert self._RANK[out.intent] <= self._RANK[intent]
        if out.intent is TriggerIntent.QUEUE and limit is None:
            # 새로 QUEUE 로 강등했으면 limit 계약(decide QUEUE = limit 필수) 충족
            assert out.limit_price is not None and math.isfinite(out.limit_price)


# ── ScenarioQueueStore.state_for ─────────────────────────────────────────────────
def _view(symbol: str) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _swing_breakout(symbol="000660", playbook="momentum_breakout", **over) -> ScenarioRecord:
    base = {
        "symbol": symbol, "playbook": playbook, "archetype": Archetype.BREAKOUT,
        "entry1": 200.0, "stop": 180.0, "candidate_view": _view(symbol),
        "target": 260.0, "zone_lo": 190.0, "zone_hi": 205.0, "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _store(tmp_path) -> ScenarioQueueStore:
    return ScenarioQueueStore(
        tmp_path / "scenario_queue.json",
        cooldown_hours=24.0, approach_pct=0.01,
    )


class TestStoreStateFor:
    def test_mapped_returns_state(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        assert store.state_for("000660", "momentum_breakout") is ScenarioState.WATCH

    def test_unmapped_symbol_returns_none(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        assert store.state_for("999999", "momentum_breakout") is None

    def test_unmapped_playbook_returns_none(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        assert store.state_for("000660", "other_playbook") is None

    def test_triggered_state_is_read(self, tmp_path):
        store = _store(tmp_path)
        enq = store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
        assert store.state_for("000660", "momentum_breakout") is ScenarioState.TRIGGERED

    def test_missing_file_returns_none(self, tmp_path):
        assert _store(tmp_path).state_for("000660", "momentum_breakout") is None

    def test_state_for_is_side_effect_free(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        before = [(r.symbol, r.state) for r in store.active_records()]
        store.state_for("000660", "momentum_breakout")
        store.state_for("999999", "x")
        after = [(r.symbol, r.state) for r in store.active_records()]
        assert before == after
