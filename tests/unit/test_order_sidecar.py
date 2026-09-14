"""Tests for the per-order sidecar registry (S2).

Covers the three consumers: cancel/replace ids (ODNO+org_no), SELL exit attribution
(ExitContext qty_at_submit baseline), and build-position-on-fill (EntryDecision), plus
the fail-loud invariants.
"""
from __future__ import annotations

import pytest

from stockbot.execution.brokers.kis_holding_view import ExitContext
from stockbot.execution.brokers.shadow_broker import Side
from stockbot.execution.order_sidecar import (
    OrderSidecar,
    OrderSidecarError,
    OrderSidecarRegistry,
)
from stockbot.shared.contracts.entry_decision_schema import (
    SCHEMA_VERSION,
    EntryAction,
    EntryDecision,
)

RID = "paper-20260530T0600Z-ab12"


def _decision(symbol="005930", action=EntryAction.ENTER_NOW, qty=10):
    return EntryDecision(
        schema_version=SCHEMA_VERSION,
        run_id=RID,
        decided_at_utc="2026-05-30T06:00:00Z",
        trading_date="2026-05-30",
        symbol=symbol,
        action=action,
        reason="test",
        qty=qty,
        entry_price=70000.0,
        stop_loss=69000.0,
        limit_price=None,
        per_share_risk=1000.0,
        risk_amount_krw=10000.0,
        risk_score=0.8,
        rr_checked=True,
        hard_block=None,
    )


def _reg():
    return OrderSidecarRegistry()


# -- OrderSidecar invariants -------------------------------------------------

def test_buy_sidecar_requires_decision():
    with pytest.raises(OrderSidecarError):
        OrderSidecar(
            osm_order_id="O1", symbol="005930", side=Side.BUY,
            qty_at_submit=0, decision=None, created_at_utc="t",
        )


def test_sell_sidecar_rejects_decision():
    with pytest.raises(OrderSidecarError):
        OrderSidecar(
            osm_order_id="O1", symbol="005930", side=Side.SELL,
            qty_at_submit=10, decision=_decision(), created_at_utc="t",
        )


def test_buy_sidecar_decision_symbol_must_match():
    with pytest.raises(OrderSidecarError):
        OrderSidecar(
            osm_order_id="O1", symbol="005930", side=Side.BUY,
            qty_at_submit=0, decision=_decision(symbol="000660"), created_at_utc="t",
        )


def test_negative_qty_at_submit_raises():
    with pytest.raises(OrderSidecarError):
        OrderSidecar(
            osm_order_id="O1", symbol="005930", side=Side.SELL,
            qty_at_submit=-1, decision=None, created_at_utc="t",
        )


def test_blank_order_id_raises():
    with pytest.raises(OrderSidecarError):
        OrderSidecar(
            osm_order_id="  ", symbol="005930", side=Side.SELL,
            qty_at_submit=10, decision=None, created_at_utc="t",
        )


def test_sidecar_not_acked_until_ack():
    s = OrderSidecar(
        osm_order_id="O1", symbol="005930", side=Side.BUY,
        qty_at_submit=0, decision=_decision(), created_at_utc="t",
    )
    assert s.is_acked is False


# -- register_intent ---------------------------------------------------------

def test_register_buy_intent():
    reg = _reg()
    s = reg.register_intent(
        order_id="O1", symbol="005930", side=Side.BUY,
        qty_at_submit=0, created_at_utc="t", decision=_decision(),
    )
    assert s.side is Side.BUY
    assert reg.get("O1") is s
    assert s.is_acked is False


def test_register_sell_intent_no_decision():
    reg = _reg()
    s = reg.register_intent(
        order_id="S1", symbol="000660", side=Side.SELL,
        qty_at_submit=8, created_at_utc="t",
    )
    assert s.side is Side.SELL
    assert s.qty_at_submit == 8


def test_duplicate_order_id_raises():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=5, created_at_utc="t",
    )
    with pytest.raises(OrderSidecarError):
        reg.register_intent(
            order_id="O1", symbol="005930", side=Side.SELL,
            qty_at_submit=5, created_at_utc="t",
        )


def test_get_unknown_returns_none():
    assert _reg().get("nope") is None


# -- attach_ack + reverse map ------------------------------------------------

def test_attach_ack_fills_broker_ids():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.BUY,
        qty_at_submit=0, created_at_utc="t", decision=_decision(),
    )
    s = reg.attach_ack("O1", broker_order_no="0000117057", org_no="91252", ord_time="091230")
    assert s.broker_order_no == "0000117057"
    assert s.org_no == "91252"
    assert s.broker_ord_time == "091230"
    assert s.is_acked is True


def test_reverse_lookup_by_odno():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=10, created_at_utc="t",
    )
    reg.attach_ack("O1", broker_order_no="ODNO9", org_no="ORG1", ord_time="0912")
    found = reg.by_broker_order_no("ODNO9")
    assert found is not None and found.osm_order_id == "O1"
    assert reg.by_broker_order_no("missing") is None


def test_attach_ack_unknown_order_raises():
    reg = _reg()
    with pytest.raises(OrderSidecarError):
        reg.attach_ack("nope", broker_order_no="X", org_no="Y", ord_time="Z")


def test_attach_ack_blank_ids_raise():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=10, created_at_utc="t",
    )
    with pytest.raises(OrderSidecarError):
        reg.attach_ack("O1", broker_order_no="  ", org_no="ORG", ord_time="t")


def test_attach_ack_odno_collision_raises():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=10, created_at_utc="t",
    )
    reg.register_intent(
        order_id="O2", symbol="000660", side=Side.SELL,
        qty_at_submit=5, created_at_utc="t",
    )
    reg.attach_ack("O1", broker_order_no="DUP", org_no="ORG1", ord_time="t")
    with pytest.raises(OrderSidecarError):
        reg.attach_ack("O2", broker_order_no="DUP", org_no="ORG2", ord_time="t")


def test_reattach_same_odno_to_same_order_ok():
    # idempotent re-ack of the SAME order with the SAME ODNO is allowed.
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=10, created_at_utc="t",
    )
    reg.attach_ack("O1", broker_order_no="ODNO9", org_no="ORG1", ord_time="t")
    reg.attach_ack("O1", broker_order_no="ODNO9", org_no="ORG1", ord_time="t2")
    assert reg.get("O1").broker_ord_time == "t2"


# -- broker_ids (cancel/replace) ---------------------------------------------

def test_broker_ids_returns_pair():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=10, created_at_utc="t",
    )
    reg.attach_ack("O1", broker_order_no="ODNO9", org_no="ORG1", ord_time="t")
    assert reg.broker_ids("O1") == ("ODNO9", "ORG1")


def test_broker_ids_unacked_raises():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.SELL,
        qty_at_submit=10, created_at_utc="t",
    )
    with pytest.raises(OrderSidecarError):
        reg.broker_ids("O1")  # no ack yet -> cannot cancel/replace


def test_broker_ids_unknown_raises():
    with pytest.raises(OrderSidecarError):
        _reg().broker_ids("nope")


# -- exit_context (S1 ExitContext derivation) --------------------------------

def test_exit_context_for_sell():
    reg = _reg()
    reg.register_intent(
        order_id="S1", symbol="000660", side=Side.SELL,
        qty_at_submit=8, created_at_utc="t",
    )
    ctx = reg.exit_context("S1", fill_price=73000.0)
    assert isinstance(ctx, ExitContext)
    assert ctx.qty_at_submit == 8
    assert ctx.fill_price == 73000.0


def test_exit_context_passes_none_price():
    # caller could not source a price -> None flows through (classify diverges later).
    reg = _reg()
    reg.register_intent(
        order_id="S1", symbol="000660", side=Side.SELL,
        qty_at_submit=8, created_at_utc="t",
    )
    assert reg.exit_context("S1", fill_price=None).fill_price is None


def test_exit_context_rejects_buy():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.BUY,
        qty_at_submit=0, created_at_utc="t", decision=_decision(),
    )
    with pytest.raises(OrderSidecarError):
        reg.exit_context("O1", fill_price=73000.0)


def test_exit_context_unknown_raises():
    with pytest.raises(OrderSidecarError):
        _reg().exit_context("nope", fill_price=1.0)


# -- snapshot / provenance ---------------------------------------------------

def test_all_sidecars_snapshot_and_to_dict():
    reg = _reg()
    reg.register_intent(
        order_id="O1", symbol="005930", side=Side.BUY,
        qty_at_submit=0, created_at_utc="t", decision=_decision(),
    )
    reg.register_intent(
        order_id="S1", symbol="000660", side=Side.SELL,
        qty_at_submit=8, created_at_utc="t",
    )
    snap = reg.all_sidecars()
    assert {s.osm_order_id for s in snap} == {"O1", "S1"}
    d = reg.get("O1").to_dict()
    assert d["side"] == "buy"
    assert d["decision"]["symbol"] == "005930"  # embedded EntryDecision provenance
    assert reg.get("S1").to_dict()["decision"] is None


# -- integration: registry ExitContext drives build_paper_broker_views (S1) --

def test_registry_exit_context_drives_exit_view():
    from stockbot.execution.brokers.broker_order_view import BrokerOrderStatus
    from stockbot.execution.brokers.kis_holding_view import build_paper_broker_views
    from stockbot.execution.order_state_machine import OrderStateMachine, OrderType

    osm = OrderStateMachine()
    osm.register(order_id="S1", run_id=RID, symbol="000660", side=Side.SELL,
                 order_type=OrderType.MARKET, order_qty=8)
    osm.submit("S1")
    osm.acknowledge("S1")

    reg = _reg()
    reg.register_intent(
        order_id="S1", symbol="000660", side=Side.SELL,
        qty_at_submit=8, created_at_utc="t",
    )
    # full exit: holding row gone; sell price sourced live (output2/snapshot).
    ctx = {"S1": reg.exit_context("S1", fill_price=73000.0)}
    views = build_paper_broker_views(
        osm.all_orders(), [], external_symbols=(), exit_context=ctx
    )
    assert views["S1"].status is BrokerOrderStatus.FILLED
    assert views["S1"].filled_qty == 8
    assert views["S1"].avg_fill_price == 73000.0
