"""Unit tests for the Phase 5B OrderStateMachine.

Covers: happy-path full lifecycle, partial-fill accumulation + VWAP, every terminal path
(reject/cancel/expire/fail-safe), the replace round-trip and its rejection, the UNKNOWN
mismatch path + resolve, the new-entry blocking query, illegal-transition REJECTS (no raise)
vs wiring-bug RAISES (unknown id / overfill / illegal resolve), per-symbol lock serialization,
and the persistence sink.
"""
from __future__ import annotations

import threading

import pytest

from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.execution.order_state_machine import (
    BLOCKING_STATES,
    TERMINAL_STATES,
    OrderEvent,
    OrderState,
    OrderStateError,
    OrderStateMachine,
)

_RUN = "run-5b-test"
_SYM = "005930"


def _osm(sink=None) -> OrderStateMachine:
    return OrderStateMachine(transition_sink=sink)


def _register(osm: OrderStateMachine, *, order_id="O1", qty=100, order_type=OrderType.MARKET,
              limit_price=None, symbol=_SYM):
    return osm.register(
        order_id=order_id, run_id=_RUN, symbol=symbol, side=Side.BUY,
        order_type=order_type, order_qty=qty, limit_price=limit_price,
    )


# ----------------------------- registration -----------------------------

def test_register_starts_in_created() -> None:
    osm = _osm()
    rec = _register(osm)
    assert rec.state is OrderState.CREATED
    assert rec.cum_filled_qty == 0
    assert rec.avg_fill_price is None
    assert rec.open_qty == 100
    assert osm.get("O1") is rec


def test_duplicate_register_raises() -> None:
    osm = _osm()
    _register(osm)
    with pytest.raises(OrderStateError):
        _register(osm)


def test_register_rejects_bad_qty_and_missing_limit() -> None:
    osm = _osm()
    with pytest.raises(OrderStateError):
        _register(osm, qty=0)
    with pytest.raises(OrderStateError):
        _register(osm, order_id="O2", order_type=OrderType.LIMIT, limit_price=None)


# ----------------------------- happy path -----------------------------

def test_full_lifecycle_submit_ack_fill() -> None:
    osm = _osm()
    _register(osm)
    assert osm.submit("O1").record.state is OrderState.PENDING_SUBMIT
    assert osm.acknowledge("O1").record.state is OrderState.ACKNOWLEDGED
    r = osm.record_fill("O1", fill_qty=100, fill_price=101.0)
    assert r.ok
    assert r.record.state is OrderState.FILLED
    assert r.record.cum_filled_qty == 100
    assert r.record.avg_fill_price == 101.0
    assert r.record.is_terminal
    # history is the full audit trail.
    events = [t.event for t in r.record.history]
    assert events == [OrderEvent.SUBMIT, OrderEvent.ACK, OrderEvent.FILL]


def test_kis_mock_instant_fill_from_pending_submit() -> None:
    # KIS mock market orders can fill before an explicit ACK -> FILL legal from PENDING_SUBMIT.
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    r = osm.record_fill("O1", fill_qty=100, fill_price=50.0)
    assert r.ok and r.record.state is OrderState.FILLED


# ----------------------------- partial fills -----------------------------

def test_partial_fills_accumulate_with_vwap_then_complete() -> None:
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.acknowledge("O1")

    r1 = osm.record_fill("O1", fill_qty=40, fill_price=100.0)
    assert r1.record.state is OrderState.PARTIALLY_FILLED
    assert r1.record.cum_filled_qty == 40
    assert r1.record.avg_fill_price == 100.0
    assert r1.record.open_qty == 60

    r2 = osm.record_fill("O1", fill_qty=60, fill_price=110.0)
    assert r2.record.state is OrderState.FILLED
    assert r2.record.cum_filled_qty == 100
    # VWAP = (100*40 + 110*60) / 100 = 106.0
    assert r2.record.avg_fill_price == pytest.approx(106.0)


def test_overfill_raises_wiring_bug() -> None:
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.record_fill("O1", fill_qty=60, fill_price=100.0)
    with pytest.raises(OrderStateError):
        osm.record_fill("O1", fill_qty=50, fill_price=100.0)  # 60+50 > 100


def test_record_fill_rejects_nonpositive_args() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    with pytest.raises(OrderStateError):
        osm.record_fill("O1", fill_qty=0, fill_price=100.0)
    with pytest.raises(OrderStateError):
        osm.record_fill("O1", fill_qty=10, fill_price=0.0)


# ----------------------------- terminal paths -----------------------------

def test_reject_from_pending_submit_is_terminal() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    r = osm.reject("O1", detail="broker said no")
    assert r.record.state is OrderState.REJECTED
    assert r.record.is_terminal
    # no event is legal after a terminal state.
    assert not osm.acknowledge("O1").ok


def test_cancel_round_trip() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    osm.acknowledge("O1")
    assert osm.request_cancel("O1").record.state is OrderState.PENDING_CANCEL
    assert osm.confirm_cancel("O1").record.state is OrderState.CANCELLED


def test_cancel_rejected_resumes_acknowledged_or_partial() -> None:
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.acknowledge("O1")
    osm.request_cancel("O1")
    # nothing filled -> resume ACKNOWLEDGED
    assert osm.cancel_rejected("O1").record.state is OrderState.ACKNOWLEDGED

    _register(osm, order_id="O2", qty=100)
    osm.submit("O2")
    osm.acknowledge("O2")
    osm.record_fill("O2", fill_qty=30, fill_price=100.0)
    osm.request_cancel("O2")
    # had a partial -> resume PARTIALLY_FILLED
    assert osm.cancel_rejected("O2").record.state is OrderState.PARTIALLY_FILLED


def test_fill_can_race_a_pending_cancel() -> None:
    # broker fills while our cancel is in flight -> FILL is legal from PENDING_CANCEL.
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.acknowledge("O1")
    osm.request_cancel("O1")
    r = osm.record_fill("O1", fill_qty=100, fill_price=99.0)
    assert r.ok and r.record.state is OrderState.FILLED


def test_partial_fill_during_pending_cancel_keeps_pending_so_confirm_stays_legal() -> None:
    # MAJOR-1 regression: a *partial* fill while a cancel is in flight must NOT drop to
    # PARTIALLY_FILLED (which would discard the pending-cancel context and make the broker's
    # eventual confirmation an illegal, silently-rejected event = fail-open). It must stay
    # PENDING_CANCEL so the later CONFIRM_CANCEL / CANCEL_REJECTED remains legal.
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.acknowledge("O1")
    osm.request_cancel("O1")
    r = osm.record_fill("O1", fill_qty=40, fill_price=99.0)
    assert r.ok and r.record.state is OrderState.PENDING_CANCEL
    assert r.record.cum_filled_qty == 40
    # broker confirms the cancel of the unfilled remainder -> CANCELLED with the partial booked.
    c = osm.confirm_cancel("O1")
    assert c.ok and c.record.state is OrderState.CANCELLED
    assert c.record.cum_filled_qty == 40

    # And the cancel-rejected branch must also remain reachable (order resumes resting).
    _register(osm, order_id="O2", qty=100)
    osm.submit("O2")
    osm.acknowledge("O2")
    osm.request_cancel("O2")
    osm.record_fill("O2", fill_qty=40, fill_price=99.0)
    assert osm.get("O2").state is OrderState.PENDING_CANCEL
    cr = osm.cancel_rejected("O2")
    assert cr.ok and cr.record.state is OrderState.PARTIALLY_FILLED


def test_partial_fill_during_pending_replace_keeps_pending_so_confirm_stays_legal() -> None:
    # Same MAJOR-1 guarantee for the replace path.
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.acknowledge("O1")
    osm.request_replace("O1")
    r = osm.record_fill("O1", fill_qty=40, fill_price=99.0)
    assert r.ok and r.record.state is OrderState.PENDING_REPLACE
    assert r.record.cum_filled_qty == 40
    cr = osm.confirm_replace("O1")
    assert cr.ok and cr.record.state is OrderState.REPLACED
    assert cr.record.cum_filled_qty == 40


def test_full_fill_during_pending_cancel_still_terminates_filled() -> None:
    # The partial-fill carve-out must not regress the full-fill race: a complete fill while a
    # cancel is in flight is terminal FILLED (the cancel is moot).
    osm = _osm()
    _register(osm, qty=100)
    osm.submit("O1")
    osm.acknowledge("O1")
    osm.record_fill("O1", fill_qty=40, fill_price=100.0)
    osm.request_cancel("O1")
    r = osm.record_fill("O1", fill_qty=60, fill_price=100.0)
    assert r.ok and r.record.state is OrderState.FILLED
    assert r.record.cum_filled_qty == 100


def test_replace_round_trip_and_rejection() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    osm.acknowledge("O1")
    assert osm.request_replace("O1").record.state is OrderState.PENDING_REPLACE
    assert osm.confirm_replace("O1").record.state is OrderState.REPLACED
    # a REPLACED order is still working -> can fill.
    assert osm.record_fill("O1", fill_qty=100, fill_price=100.0).record.state is OrderState.FILLED

    _register(osm, order_id="O2")
    osm.submit("O2")
    osm.acknowledge("O2")
    osm.request_replace("O2")
    assert osm.replace_rejected("O2").record.state is OrderState.ACKNOWLEDGED


def test_expire_path() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    osm.acknowledge("O1")
    r = osm.expire("O1")
    assert r.record.state is OrderState.EXPIRED
    assert r.record.is_terminal


# ----------------------------- UNKNOWN + fail-safe -----------------------------

def test_mark_unknown_then_resolve() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    osm.acknowledge("O1")
    r = osm.mark_unknown("O1", detail="reconciler: broker has no record")
    assert r.record.state is OrderState.UNKNOWN
    assert not r.record.is_terminal               # UNKNOWN is recoverable
    # reconciler learns the broker truth -> resolve to FILLED.
    res = osm.resolve_unknown("O1", resolve_to=OrderState.FILLED)
    assert res.ok and res.record.state is OrderState.FILLED


def test_resolve_to_illegal_target_raises() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    osm.mark_unknown("O1")
    for bad in (OrderState.UNKNOWN, OrderState.PENDING_SUBMIT, OrderState.CREATED,
                OrderState.FAILED_SAFE_MODE):
        with pytest.raises(OrderStateError):
            osm.resolve_unknown("O1", resolve_to=bad)


def test_fail_safe_reachable_from_any_live_state() -> None:
    osm = _osm()
    _register(osm)
    osm.submit("O1")
    r = osm.fail_safe("O1", detail="protective order missing")
    assert r.record.state is OrderState.FAILED_SAFE_MODE
    assert r.record.is_terminal


def test_symbols_blocking_new_orders() -> None:
    osm = _osm()
    _register(osm, order_id="O1", symbol="005930")
    _register(osm, order_id="O2", symbol="000660")
    osm.submit("O1")
    osm.acknowledge("O1")
    assert osm.symbols_blocking_new_orders() == frozenset()
    osm.mark_unknown("O1")
    assert osm.symbols_blocking_new_orders() == frozenset({"005930"})
    osm.submit("O2")
    osm.fail_safe("O2")
    assert osm.symbols_blocking_new_orders() == frozenset({"005930", "000660"})


# ----------------------------- illegal transitions REJECT (no raise) -----------------------------

def test_illegal_event_returns_rejected_result_unchanged() -> None:
    osm = _osm()
    rec0 = _register(osm)
    # cannot ACK before SUBMIT
    r = osm.acknowledge("O1")
    assert r.ok is False
    assert "illegal event" in r.reason
    assert osm.get("O1").state is OrderState.CREATED   # unchanged
    assert osm.get("O1") == rec0


def test_fill_illegal_from_created() -> None:
    osm = _osm()
    _register(osm)
    r = osm.record_fill("O1", fill_qty=10, fill_price=100.0)
    assert r.ok is False
    assert osm.get("O1").cum_filled_qty == 0           # no partial leaked through


def test_unknown_order_id_raises() -> None:
    osm = _osm()
    with pytest.raises(OrderStateError):
        osm.submit("does-not-exist")


def test_no_event_legal_from_terminal_states() -> None:
    # Every terminal state must reject every named transition.
    for state in TERMINAL_STATES:
        osm = _osm()
        _register(osm)
        osm.submit("O1")
        # drive to the target terminal state
        if state is OrderState.REJECTED:
            osm.reject("O1")
        elif state is OrderState.CANCELLED:
            osm.acknowledge("O1")
            osm.request_cancel("O1")
            osm.confirm_cancel("O1")
        elif state is OrderState.EXPIRED:
            osm.expire("O1")
        elif state is OrderState.FAILED_SAFE_MODE:
            osm.fail_safe("O1")
        elif state is OrderState.FILLED:
            osm.record_fill("O1", fill_qty=100, fill_price=100.0)
        assert osm.get("O1").state is state
        assert not osm.submit("O1").ok
        assert not osm.record_fill("O1", fill_qty=1, fill_price=1.0).ok
        assert not osm.mark_unknown("O1").ok


# ----------------------------- persistence sink -----------------------------

def test_sink_receives_each_committed_transition() -> None:
    seen: list[dict] = []
    osm = _osm(sink=seen.append)
    _register(osm)              # register does NOT emit a transition
    osm.submit("O1")
    osm.acknowledge("O1")
    osm.record_fill("O1", fill_qty=100, fill_price=100.0)
    assert [d["event"] for d in seen] == ["submit", "ack", "fill"]
    assert seen[-1]["to_state"] == "filled"
    assert seen[-1]["cum_filled_qty"] == 100


def test_sink_not_called_on_rejected_transition() -> None:
    seen: list[dict] = []
    osm = _osm(sink=seen.append)
    _register(osm)
    osm.acknowledge("O1")       # illegal from CREATED
    assert seen == []


# ----------------------------- locking -----------------------------

def test_concurrent_partial_fills_same_symbol_never_lose_an_update() -> None:
    # 200 concurrent 1-share fills on one order must accumulate to exactly 200 with no lost
    # read-modify-write (the per-symbol lock serializes them).
    osm = _osm()
    _register(osm, qty=200)
    osm.submit("O1")
    osm.acknowledge("O1")

    barrier = threading.Barrier(20)

    def worker() -> None:
        barrier.wait()
        for _ in range(10):
            osm.record_fill("O1", fill_qty=1, fill_price=100.0)

    threads = [threading.Thread(target=worker) for _ in range(20)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()

    rec = osm.get("O1")
    assert rec.cum_filled_qty == 200
    assert rec.state is OrderState.FILLED
    assert len(rec.history) == 2 + 200   # submit + ack + 200 fills


def test_blocking_states_constant_matches_states() -> None:
    assert frozenset({OrderState.UNKNOWN, OrderState.FAILED_SAFE_MODE}) == BLOCKING_STATES
