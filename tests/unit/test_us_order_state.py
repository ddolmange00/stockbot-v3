"""US OSM (U5) — PENDING 합법·rt_cd=0≠FILLED·전이 불변식 분기 전수 (순수·네트워크 0)."""
from __future__ import annotations

import pytest

from stockbot.execution.us_order_state import (
    BLOCKING_STATES,
    TERMINAL_STATES,
    UsOrderEvent,
    UsOrderState,
    UsOrderStateError,
    UsOrderStateMachine,
    allowed_events,
)

_TS = "2026-07-13T14:30:00+00:00"


def _sm(qty=10):
    sm = UsOrderStateMachine()
    sm.create("o1", "NVDA", qty)
    return sm


class TestPostmortemInvariant:
    def test_rt_cd0_ack_is_not_fill(self):
        # ★ 핵심: 발주 접수(ACK)는 ACKNOWLEDGED 이지 FILLED 가 아니다(V2 -15.9% 사고 방지)
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        assert t.accepted and t.to_state is UsOrderState.ACKNOWLEDGED
        assert sm.state_of("o1") is not UsOrderState.FILLED

    def test_fill_direct_from_pending_submit_is_illegal(self):
        # PENDING_SUBMIT 에서 FILL 직행 = 불법(접수를 체결로 오인하는 경로 구조적 차단)
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=10)
        assert not t.accepted and sm.state_of("o1") is UsOrderState.PENDING_SUBMIT

    def test_fill_only_after_ack(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=10)
        assert t.accepted and t.to_state is UsOrderState.FILLED


class TestFillAccounting:
    def test_partial_then_full(self):
        sm = _sm(10)
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        t1 = sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=4)
        assert t1.to_state is UsOrderState.PARTIALLY_FILLED and t1.cum_filled_qty == 4
        t2 = sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=6)
        assert t2.to_state is UsOrderState.FILLED and t2.cum_filled_qty == 10

    def test_overfill_fails_loud(self):
        sm = _sm(10)
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        with pytest.raises(UsOrderStateError):
            sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=11)

    def test_fill_without_qty_fails_loud(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        with pytest.raises(UsOrderStateError):
            sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS)


class TestCancelReplace:
    def test_cancel_flow(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.REQUEST_CANCEL, at_utc=_TS)
        assert sm.state_of("o1") is UsOrderState.PENDING_CANCEL
        t = sm.apply("o1", UsOrderEvent.CONFIRM_CANCEL, at_utc=_TS)
        assert t.to_state is UsOrderState.CANCELLED

    def test_cancel_rejected_returns_to_working(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=3)
        sm.apply("o1", UsOrderEvent.REQUEST_CANCEL, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.CANCEL_REJECTED, at_utc=_TS)
        assert t.to_state is UsOrderState.PARTIALLY_FILLED  # 부분체결 있었으니

    def test_fill_during_pending_cancel(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.REQUEST_CANCEL, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.FILL, at_utc=_TS, fill_qty=10)  # 취소 in-flight 중 체결
        assert t.accepted and t.to_state is UsOrderState.FILLED


class TestTerminalAndBlocking:
    def test_terminal_accepts_nothing(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.REJECT, at_utc=_TS)
        assert sm.state_of("o1") in TERMINAL_STATES
        assert allowed_events(UsOrderState.REJECTED) == frozenset()
        t = sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        assert not t.accepted

    def test_expire_from_acknowledged(self):
        # LOC 미체결 세션 만료
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.EXPIRE, at_utc=_TS)
        assert t.to_state is UsOrderState.EXPIRED

    def test_unknown_blocks_new_entries_and_resolves(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.MARK_UNKNOWN, at_utc=_TS)
        assert sm.state_of("o1") in BLOCKING_STATES and sm.blocks_new_entries()
        # RESOLVE 는 구체 브로커 운명으로만
        with pytest.raises(UsOrderStateError):
            sm.apply("o1", UsOrderEvent.RESOLVE, at_utc=_TS, resolve_to=UsOrderState.UNKNOWN)
        t = sm.apply("o1", UsOrderEvent.RESOLVE, at_utc=_TS, resolve_to=UsOrderState.FILLED)
        assert t.to_state is UsOrderState.FILLED and not sm.blocks_new_entries()

    def test_fail_safe_from_any_nonterminal(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        t = sm.apply("o1", UsOrderEvent.FAIL_SAFE, at_utc=_TS)
        assert t.to_state is UsOrderState.FAILED_SAFE_MODE and sm.blocks_new_entries()


class TestWiringGuards:
    def test_duplicate_order_id(self):
        sm = _sm()
        with pytest.raises(UsOrderStateError):
            sm.create("o1", "NVDA", 5)

    def test_unknown_order_id(self):
        sm = UsOrderStateMachine()
        with pytest.raises(UsOrderStateError):
            sm.apply("ghost", UsOrderEvent.SUBMIT, at_utc=_TS)

    def test_zero_qty_rejected(self):
        sm = UsOrderStateMachine()
        with pytest.raises(UsOrderStateError):
            sm.create("x", "NVDA", 0)

    def test_transition_to_dict_roundtrip_shape(self):
        sm = _sm()
        t = sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        d = t.to_dict()
        assert d["from_state"] == "created" and d["to_state"] == "pending_submit"
        assert d["accepted"] is True and d["event"] == "submit"


def _to_unknown(sm, oid="o1", cum=0):
    """oid 를 UNKNOWN 으로 몰기(+선택 부분체결 cum). ACK→(FILL)→MARK_UNKNOWN."""
    sm.apply(oid, UsOrderEvent.SUBMIT, at_utc=_TS)
    sm.apply(oid, UsOrderEvent.ACK, at_utc=_TS)
    if cum > 0:
        sm.apply(oid, UsOrderEvent.FILL, at_utc=_TS, fill_qty=cum)
    sm.apply(oid, UsOrderEvent.MARK_UNKNOWN, at_utc=_TS)


class TestF4ResolveFromBroker:
    def test_resolve_sets_cum_to_broker_truth_and_fills(self):
        sm = _sm(qty=10)
        _to_unknown(sm)  # cum 0
        t = sm.resolve_from_broker("o1", broker_ccld_qty=10, at_utc=_TS,
                                   resolve_to=UsOrderState.FILLED)
        assert t.accepted and t.to_state is UsOrderState.FILLED
        assert sm.cum_filled("o1") == 10       # ★ cum 이 브로커 진실로 정합(F4)
        assert t.fill_qty == 10                # 새로 반영된 델타

    def test_resolve_partial_then_cancelled_preserves_filled_cum(self):
        sm = _sm(qty=10)
        _to_unknown(sm, cum=3)                 # 이미 3 체결 후 UNKNOWN
        t = sm.resolve_from_broker("o1", broker_ccld_qty=3, at_utc=_TS,
                                   resolve_to=UsOrderState.CANCELLED)
        assert t.to_state is UsOrderState.CANCELLED
        assert sm.cum_filled("o1") == 3        # 체결분 보존·나머지 취소
        assert t.fill_qty is None              # 신규 델타 없음(3→3)

    def test_resolve_late_delta_reconciles_cum(self):
        sm = _sm(qty=10)
        _to_unknown(sm, cum=3)                 # OSM 은 3 인데
        t = sm.resolve_from_broker("o1", broker_ccld_qty=7, at_utc=_TS,
                                   resolve_to=UsOrderState.CANCELLED)  # 브로커는 7 체결 후 소멸
        assert sm.cum_filled("o1") == 7        # 정합
        assert t.fill_qty == 4                 # 3→7 델타

    def test_resolve_requires_unknown_state(self):
        sm = _sm()
        sm.apply("o1", UsOrderEvent.SUBMIT, at_utc=_TS)
        sm.apply("o1", UsOrderEvent.ACK, at_utc=_TS)  # ACKNOWLEDGED, not UNKNOWN
        with pytest.raises(UsOrderStateError, match="UNKNOWN"):
            sm.resolve_from_broker("o1", broker_ccld_qty=0, at_utc=_TS,
                                   resolve_to=UsOrderState.CANCELLED)

    def test_resolve_overfill_fail_loud(self):
        sm = _sm(qty=10)
        _to_unknown(sm)
        with pytest.raises(UsOrderStateError, match="out of range"):
            sm.resolve_from_broker("o1", broker_ccld_qty=11, at_utc=_TS,
                                   resolve_to=UsOrderState.FILLED)

    def test_resolve_illegal_target_fail_loud(self):
        sm = _sm(qty=10)
        _to_unknown(sm)
        with pytest.raises(UsOrderStateError, match="concrete broker fate"):
            sm.resolve_from_broker("o1", broker_ccld_qty=0, at_utc=_TS,
                                   resolve_to=UsOrderState.PENDING_SUBMIT)
