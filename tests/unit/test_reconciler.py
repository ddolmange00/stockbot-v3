"""Tests for the order reconciler (broker truth -> local OSM cache), Phase 5C-1.

Coverage map (per the classify() transition table):
  * missing-at-broker (live vs terminal/created), orphan-at-broker
  * broker LIVE / PARTIALLY_FILLED: in-sync, caught-up fill, unpriced-fill diverge, contradiction
  * broker FILLED: caught up, in-sync, qty!=order diverge, terminal contradiction
  * broker CANCELLED: confirm catch-up, fill+confirm catch-up, surprise-cancel diverge,
                      fully-filled-but-cancelled contradiction
  * broker REJECTED / EXPIRED catch-up + contradictions
  * phantom guards: local-ahead-of-broker, qty-over-order
  * broker UNKNOWN, local-already-UNKNOWN awaiting resolution
  * Reconciler apply: symbols_blocked union incl. terminal contradictions OSM cannot represent,
    blocked-set clearing on re-sync, reconcile_all sweep + orphan, finding_sink, action drift.
"""

from __future__ import annotations

from stockbot.execution.brokers.broker_order_view import BrokerOrderStatus, BrokerOrderView
from stockbot.execution.brokers.shadow_broker import OrderType, Side
from stockbot.execution.order_reconciler import (
    MismatchCause,
    ReconcileOutcome,
    Reconciler,
    classify,
)
from stockbot.execution.order_state_machine import OrderState, OrderStateMachine

_SYM = "005930"
_RUN = "run-recon"


def _osm(sink=None) -> OrderStateMachine:
    return OrderStateMachine(transition_sink=sink)


def _register(osm: OrderStateMachine, *, order_id="O1", qty=100, symbol=_SYM):
    return osm.register(
        order_id=order_id, run_id=_RUN, symbol=symbol, side=Side.BUY,
        order_type=OrderType.MARKET, order_qty=qty, limit_price=None,
    )


def _bv(status, *, order_id="O1", symbol=_SYM, filled=0, price=None) -> BrokerOrderView:
    return BrokerOrderView(
        order_id=order_id, symbol=symbol, side=Side.BUY,
        status=status, filled_qty=filled, avg_fill_price=price,
    )


def _drive(osm, state: OrderState, *, order_id="O1", qty=100, filled=0, price=100.0):
    """Register and drive an order to a target local state for classify() tests."""
    _register(osm, order_id=order_id, qty=qty)
    if state is OrderState.CREATED:
        return
    osm.submit(order_id)
    if state is OrderState.PENDING_SUBMIT:
        return
    if state is OrderState.REJECTED:
        osm.reject(order_id)
        return
    osm.acknowledge(order_id)
    if state is OrderState.ACKNOWLEDGED:
        return
    if state is OrderState.EXPIRED:
        osm.expire(order_id)
        return
    if filled:
        osm.record_fill(order_id, fill_qty=filled, fill_price=price)
    if state is OrderState.PARTIALLY_FILLED:
        return
    if state is OrderState.FILLED:
        if osm.get(order_id).cum_filled_qty < qty:
            osm.record_fill(order_id, fill_qty=qty - osm.get(order_id).cum_filled_qty,
                            fill_price=price)
        return
    if state is OrderState.PENDING_CANCEL:
        osm.request_cancel(order_id)
        return
    if state is OrderState.CANCELLED:
        osm.request_cancel(order_id)
        osm.confirm_cancel(order_id)
        return
    if state is OrderState.PENDING_REPLACE:
        osm.request_replace(order_id)
        return
    if state is OrderState.UNKNOWN:
        osm.mark_unknown(order_id)
        return
    raise AssertionError(f"unhandled drive target {state}")


# ----------------------------- classify: missing / orphan -----------------------------

def test_missing_at_broker_when_local_live_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), None)
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.MISSING_AT_BROKER


def test_missing_at_broker_benign_when_local_terminal_or_created() -> None:
    osm = _osm()
    _drive(osm, OrderState.FILLED, filled=100)
    assert classify(osm.get("O1"), None).outcome is ReconcileOutcome.IN_SYNC
    osm2 = _osm()
    _drive(osm2, OrderState.CREATED)
    assert classify(osm2.get("O1"), None).outcome is ReconcileOutcome.IN_SYNC


def test_orphan_at_broker_diverges_with_no_local() -> None:
    f = classify(None, _bv(BrokerOrderStatus.LIVE, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.ORPHAN_AT_BROKER
    assert f.local_state is None
    assert f.actions == ()


# ----------------------------- classify: working (LIVE / PARTIALLY) -----------------------------

def test_live_in_sync_no_fills() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.LIVE, filled=0))
    assert f.outcome is ReconcileOutcome.IN_SYNC


def test_broker_ahead_partial_fill_is_caught_up() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.PARTIALLY_FILLED, filled=40, price=99.5))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert f.cause is MismatchCause.BROKER_AHEAD_FILL
    assert [a.kind.value for a in f.actions] == ["record_fill"]
    assert f.actions[0].fill_qty == 40


def test_unpriced_fill_refuses_to_fabricate_and_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.PARTIALLY_FILLED, filled=40, price=None))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.PRICE_UNAVAILABLE


def test_live_but_local_created_is_contradiction() -> None:
    osm = _osm()
    _drive(osm, OrderState.CREATED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.LIVE, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.STATUS_CONTRADICTION


# ----------------------------- classify: phantom guards -----------------------------

def test_local_ahead_of_broker_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.PARTIALLY_FILLED, filled=60)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.PARTIALLY_FILLED, filled=30, price=100.0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.LOCAL_AHEAD_OF_BROKER


def test_qty_over_order_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED, qty=100)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.PARTIALLY_FILLED, filled=120, price=100.0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.QTY_OVER_ORDER


# ----------------------------- classify: FILLED -----------------------------

def test_broker_filled_catches_local_up_to_filled() -> None:
    osm = _osm()
    _drive(osm, OrderState.PARTIALLY_FILLED, filled=40)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.FILLED, filled=100, price=100.0))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert f.cause is MismatchCause.BROKER_FILLED
    assert f.actions[0].fill_qty == 60


def test_broker_filled_qty_mismatch_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED, qty=100)
    # FILLED but only 80 filled (< ordered) -> contradiction
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.FILLED, filled=80, price=100.0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.STATUS_CONTRADICTION


def test_local_terminal_cancelled_but_broker_filled_is_terminal_contradiction() -> None:
    osm = _osm()
    _drive(osm, OrderState.CANCELLED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.FILLED, filled=100, price=100.0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.TERMINAL_CONTRADICTION
    assert f.actions == ()  # terminal local is sealed -- cannot mutate


# ----------------------------- classify: CANCELLED -----------------------------

def test_pending_cancel_confirmed_is_caught_up() -> None:
    osm = _osm()
    _drive(osm, OrderState.PENDING_CANCEL)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.CANCELLED, filled=0))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert [a.kind.value for a in f.actions] == ["confirm_cancel"]


def test_pending_cancel_with_late_partial_fill_records_then_confirms() -> None:
    osm = _osm()
    _drive(osm, OrderState.PENDING_CANCEL)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.CANCELLED, filled=40, price=99.0))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert [a.kind.value for a in f.actions] == ["record_fill", "confirm_cancel"]


def test_surprise_cancel_without_request_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.CANCELLED, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.STATUS_CONTRADICTION


def test_cancelled_but_fully_filled_is_contradiction() -> None:
    osm = _osm()
    _drive(osm, OrderState.PENDING_CANCEL, qty=100)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.CANCELLED, filled=100, price=100.0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.STATUS_CONTRADICTION


# ----------------------------- classify: REJECTED / EXPIRED -----------------------------

def test_pending_submit_rejected_is_caught_up() -> None:
    osm = _osm()
    _drive(osm, OrderState.PENDING_SUBMIT)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.REJECTED, filled=0))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert [a.kind.value for a in f.actions] == ["reject"]


def test_rejected_from_acknowledged_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.REJECTED, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.STATUS_CONTRADICTION


def test_expired_catch_up_with_partial() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED, qty=100)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.EXPIRED, filled=30, price=100.0))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert [a.kind.value for a in f.actions] == ["record_fill", "expire"]


# ----------------------------- classify: UNKNOWN -----------------------------

def test_broker_unknown_diverges() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.UNKNOWN, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.BROKER_UNKNOWN


def test_local_unknown_awaits_manual_resolution() -> None:
    osm = _osm()
    _drive(osm, OrderState.UNKNOWN)
    f = classify(osm.get("O1"), _bv(BrokerOrderStatus.LIVE, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert f.cause is MismatchCause.AWAITING_RESOLUTION
    assert f.actions == ()  # never auto-resolve UNKNOWN


def test_classify_requires_at_least_one_input() -> None:
    import pytest
    with pytest.raises(ValueError):
        classify(None, None)


# ----------------------------- Reconciler apply -----------------------------

def test_reconciler_applies_catch_up_to_osm() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    rec = Reconciler(osm)
    f = rec.reconcile_order("O1", _bv(BrokerOrderStatus.FILLED, filled=100, price=101.0))
    assert f.outcome is ReconcileOutcome.CAUGHT_UP
    assert osm.get("O1").state is OrderState.FILLED
    assert osm.get("O1").cum_filled_qty == 100
    assert rec.symbols_blocked() == frozenset()


def test_reconciler_marks_unknown_and_blocks_on_non_terminal_divergence() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    rec = Reconciler(osm)
    f = rec.reconcile_order("O1", _bv(BrokerOrderStatus.CANCELLED, filled=0))
    assert f.outcome is ReconcileOutcome.DIVERGED
    assert osm.get("O1").state is OrderState.UNKNOWN
    assert _SYM in rec.symbols_blocked()


def test_reconciler_blocks_terminal_contradiction_osm_cannot_represent() -> None:
    osm = _osm()
    _drive(osm, OrderState.CANCELLED)  # local terminal (sealed)
    rec = Reconciler(osm)
    f = rec.reconcile_order("O1", _bv(BrokerOrderStatus.FILLED, filled=100, price=100.0))
    assert f.cause is MismatchCause.TERMINAL_CONTRADICTION
    # OSM stays CANCELLED (sealed), but the reconciler's own blocked set carries the halt.
    assert osm.get("O1").state is OrderState.CANCELLED
    assert _SYM in rec.symbols_blocked()
    assert osm.symbols_blocking_new_orders() == frozenset()  # OSM alone would miss it


def test_blocked_clears_when_order_resyncs() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    rec = Reconciler(osm)
    rec.reconcile_order("O1", _bv(BrokerOrderStatus.UNKNOWN, filled=0))
    assert _SYM in rec.symbols_blocked()
    # OSM moved to UNKNOWN; operator resolves it back to ACKNOWLEDGED, then broker agrees LIVE.
    osm.resolve_unknown("O1", resolve_to=OrderState.ACKNOWLEDGED)
    f = rec.reconcile_order("O1", _bv(BrokerOrderStatus.LIVE, filled=0))
    assert f.outcome is ReconcileOutcome.IN_SYNC
    assert rec.symbols_blocked() == frozenset()


def test_reconcile_all_sweeps_locals_and_surfaces_orphan() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED, order_id="O1")
    _drive(osm, OrderState.PENDING_CANCEL, order_id="O2")
    rec = Reconciler(osm)
    views = {
        "O1": _bv(BrokerOrderStatus.FILLED, order_id="O1", filled=100, price=100.0),
        "O2": _bv(BrokerOrderStatus.CANCELLED, order_id="O2", filled=0),
        "ORPHAN": _bv(BrokerOrderStatus.LIVE, order_id="ORPHAN", symbol="000660", filled=0),
    }
    findings = rec.reconcile_all(views)
    by_id = {f.order_id: f for f in findings}
    assert by_id["O1"].outcome is ReconcileOutcome.CAUGHT_UP
    assert by_id["O2"].outcome is ReconcileOutcome.CAUGHT_UP
    assert by_id["ORPHAN"].cause is MismatchCause.ORPHAN_AT_BROKER
    assert osm.get("O1").state is OrderState.FILLED
    assert osm.get("O2").state is OrderState.CANCELLED
    assert "000660" in rec.symbols_blocked()


def test_reconcile_all_marks_missing_live_order_unknown() -> None:
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED, order_id="O1")
    rec = Reconciler(osm)
    findings = rec.reconcile_all({})  # broker reports nothing
    assert findings[0].cause is MismatchCause.MISSING_AT_BROKER
    assert osm.get("O1").state is OrderState.UNKNOWN


def test_finding_sink_receives_serializable_records() -> None:
    seen: list[dict] = []
    osm = _osm()
    _drive(osm, OrderState.ACKNOWLEDGED)
    rec = Reconciler(osm, finding_sink=seen.append)
    rec.reconcile_order("O1", _bv(BrokerOrderStatus.FILLED, filled=100, price=100.0))
    assert len(seen) == 1
    rec_dict = seen[0]
    assert rec_dict["order_id"] == "O1"
    assert rec_dict["outcome"] == "caught_up"
    assert rec_dict["actions"] == ["record_fill"]


def test_reconcile_order_unknown_id_and_no_view_raises() -> None:
    import pytest
    rec = Reconciler(_osm())
    with pytest.raises(ValueError):
        rec.reconcile_order("NOPE", None)


def test_broker_order_view_rejects_filled_with_zero_qty() -> None:
    import pytest
    with pytest.raises(ValueError):
        _bv(BrokerOrderStatus.FILLED, filled=0)
