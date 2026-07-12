"""C1b conviction intent 게이트 (owner 승인 2026-07-12 · flow_V2/10_alpha_loop/design_C1.md §C1b).

분기표 전수(원칙 H): grade{A,B,C} x intent{IMMEDIATE,PULLBACK_LIMIT,QUEUE,WATCH} + 앵커 부재 폴백.
불변식: 강등-only(격상 금지) — 게이트는 어떤 입력에서도 진입 intent 를 만들지 않는다(IMMEDIATE→QUEUE/
WATCH 만). 지정가/사다리(PULLBACK_LIMIT·QUEUE)는 등급 무관 무변경(byte-identity). C 사이징 0.5x는 이
게이트가 아니라 기존 grade risk_multiplier(ctx_mults 체인)가 담당 — 여기선 intent 만 검증한다.
"""
from __future__ import annotations

import math
from typing import ClassVar

import pytest
from trade.entry.entry_decider import TriggerIntent
from trade.entry.watch.models import Archetype, WatchResult
from trade.entry.watch.watcher import demote_immediate_for_conviction

_REF = 72000.0


def _watch(intent: TriggerIntent, *, ref: float | None = _REF,
           limit: float | None = None) -> WatchResult:
    return WatchResult(
        intent=intent, limit_price=limit, archetype=Archetype.BREAKOUT,
        trigger_ref=ref, ref_source="orb_high",
    )


class TestDemoteBranchTable:
    """분기표: IMMEDIATE x {B,C} 만 강등, 나머지 10칸은 identity(무변경)."""

    @pytest.mark.parametrize("grade", ["B", "C"])
    def test_immediate_b_c_demotes_to_queue_at_trigger_ref(self, grade):
        src = _watch(TriggerIntent.IMMEDIATE)
        out = demote_immediate_for_conviction(src, grade)
        assert out is not src  # identity 비교 = 강등 판정 계약(provenance)
        assert out.intent is TriggerIntent.QUEUE
        assert out.limit_price == _REF  # QUEUE limit = trigger 레벨(chase-demote 동형)
        # 강등은 intent/limit 만 — 나머지 필드 보존(replace 계약)
        assert out.trigger_ref == src.trigger_ref
        assert out.archetype is src.archetype
        assert out.ref_source == src.ref_source

    def test_immediate_a_is_untouched(self):
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_conviction(src, "A") is src

    @pytest.mark.parametrize("grade", ["A", "B", "C"])
    @pytest.mark.parametrize("intent", [
        TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE, TriggerIntent.WATCH,
    ])
    def test_non_immediate_intents_never_touched(self, grade, intent):
        """지정가/사다리/관망 = 등급 무관 byte-identity(승인안: IMMEDIATE 만 금지)."""
        limit = 71000.0 if intent in (TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE) else None
        src = _watch(intent, limit=limit)
        assert demote_immediate_for_conviction(src, grade) is src


class TestAnchorMissingFallback:
    """앵커 부재(방어적): QUEUE(limit 필수) 불가 → WATCH. 어느 폴백도 진입을 만들지 않는다."""

    @pytest.mark.parametrize("ref", [None, float("nan"), float("inf"), 0.0, -1.0])
    def test_bad_anchor_demotes_to_watch(self, ref):
        out = demote_immediate_for_conviction(_watch(TriggerIntent.IMMEDIATE, ref=ref), "B")
        assert out.intent is TriggerIntent.WATCH
        assert out.limit_price is None


class TestDemoteOnlyInvariant:
    """강등-only 불변식: 전 (grade x intent x 앵커) 조합에서 출력 intent 는 입력보다 공격적일 수 없다.

    공격성 순서: WATCH < QUEUE < PULLBACK_LIMIT < IMMEDIATE (진입 즉시성 기준).
    """

    _RANK: ClassVar[dict[TriggerIntent, int]] = {
        TriggerIntent.WATCH: 0, TriggerIntent.QUEUE: 1,
        TriggerIntent.PULLBACK_LIMIT: 2, TriggerIntent.IMMEDIATE: 3,
    }

    @pytest.mark.parametrize("grade", ["A", "B", "C"])
    @pytest.mark.parametrize("intent", list(TriggerIntent))
    @pytest.mark.parametrize("ref", [_REF, None])
    def test_never_escalates(self, grade, intent, ref):
        limit = 71000.0 if intent in (TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE) else None
        out = demote_immediate_for_conviction(_watch(intent, ref=ref, limit=limit), grade)
        assert self._RANK[out.intent] <= self._RANK[intent]
        # QUEUE 산출이면 limit 계약(decide QUEUE = limit 필수) 충족
        if out.intent is TriggerIntent.QUEUE and out is not None and limit is None and ref is not None:
            assert out.limit_price is not None and math.isfinite(out.limit_price)
