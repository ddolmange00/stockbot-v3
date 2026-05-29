"""Tests for paper broker-view inference (balance -> per-order BrokerOrderView).

Includes integration with the real reconciler classify() to prove the inferred
views drive the correct reconcile outcome (catch-up fill, in-sync, diverge).
"""
from __future__ import annotations

import pytest

from v3_trader.execution.broker_order_view import BrokerOrderStatus
from v3_trader.execution.kis_order_records import Holding
from v3_trader.execution.kis_paper_broker_view import (
    PaperBrokerViewError,
    build_paper_broker_views,
    build_paper_entry_view,
)
from v3_trader.execution.order_reconciler import (
    MismatchCause,
    ReconcileOutcome,
    classify,
)
from v3_trader.execution.order_state_machine import OrderStateMachine
from v3_trader.execution.paper_broker import OrderType, Side

RID = "paper-20260529T0600Z-ab12"


def _osm():
    return OrderStateMachine()


def _buy(osm, oid, symbol="005930", qty=10, *, state="ack", side=Side.BUY):
    osm.register(order_id=oid, run_id=RID, symbol=symbol, side=side,
                 order_type=OrderType.MARKET, order_qty=qty)
    if state in ("submit", "ack", "fill"):
        osm.submit(oid)
    if state in ("ack", "fill"):
        osm.acknowledge(oid)
    if state == "fill":
        osm.record_fill(oid, fill_qty=qty, fill_price=100.0)
    return osm.get(oid)


def _h(symbol, qty, avg=70000.0):
    return Holding(symbol=symbol, qty=qty, avg_price=avg, current_price=avg)


# -- build_paper_entry_view --------------------------------------------------

def test_no_holding_is_live():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    v = build_paper_entry_view(order=o, holding_qty=0, avg_price=None)
    assert v.status is BrokerOrderStatus.LIVE
    assert v.filled_qty == 0
    assert v.avg_fill_price is None


def test_full_holding_is_filled():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    v = build_paper_entry_view(order=o, holding_qty=10, avg_price=70000.0)
    assert v.status is BrokerOrderStatus.FILLED
    assert v.filled_qty == 10
    assert v.avg_fill_price == 70000.0


def test_partial_holding():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    v = build_paper_entry_view(order=o, holding_qty=4, avg_price=70000.0)
    assert v.status is BrokerOrderStatus.PARTIALLY_FILLED
    assert v.filled_qty == 4


def test_external_fully_subtracted_is_live():
    # holding is entirely external (e.g. a manual buy) -> nothing attributed to the bot.
    osm = _osm()
    o = _buy(osm, "O1", symbol="005180", qty=10)
    v = build_paper_entry_view(order=o, holding_qty=5, avg_price=72600.0, external_qty=5)
    assert v.status is BrokerOrderStatus.LIVE
    assert v.filled_qty == 0


def test_external_partially_subtracted():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    v = build_paper_entry_view(order=o, holding_qty=3, avg_price=70000.0, external_qty=1)
    assert v.filled_qty == 2


def test_over_attribution_passed_through_not_clamped():
    # holding > order_qty must NOT be clamped; classify() will flag QTY_OVER_ORDER.
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    v = build_paper_entry_view(order=o, holding_qty=12, avg_price=70000.0)
    assert v.filled_qty == 12
    assert v.status is BrokerOrderStatus.FILLED


def test_filled_with_unusable_price_is_none():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    for bad in (None, 0.0, -5.0, float("nan")):
        v = build_paper_entry_view(order=o, holding_qty=10, avg_price=bad)
        assert v.avg_fill_price is None  # classify() will diverge PRICE_UNAVAILABLE


def test_sell_raises_b3():
    osm = _osm()
    o = _buy(osm, "O1", qty=10, side=Side.SELL)
    with pytest.raises(PaperBrokerViewError):
        build_paper_entry_view(order=o, holding_qty=0, avg_price=None)


def test_negative_qty_raises():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    with pytest.raises(PaperBrokerViewError):
        build_paper_entry_view(order=o, holding_qty=-1, avg_price=None)


# -- build_paper_broker_views ------------------------------------------------

def test_views_skip_terminal_and_created():
    osm = _osm()
    _buy(osm, "WORK", symbol="005930", qty=10, state="ack")
    _buy(osm, "DONE", symbol="000660", qty=5, state="fill")    # FILLED (terminal)
    _buy(osm, "NEW", symbol="035720", qty=5, state="created")  # CREATED
    holdings = [_h("005930", 10)]
    views = build_paper_broker_views(osm.all_orders(), holdings, external_symbols=())
    assert set(views) == {"WORK"}  # terminal + created skipped


def test_views_raise_on_working_sell():
    osm = _osm()
    _buy(osm, "S1", symbol="005930", qty=10, state="ack", side=Side.SELL)
    with pytest.raises(PaperBrokerViewError):
        build_paper_broker_views(osm.all_orders(), [], external_symbols=())


def test_views_subtract_external_symbol():
    osm = _osm()
    _buy(osm, "O1", symbol="005180", qty=10, state="ack")  # bot order on a symbol...
    holdings = [_h("005180", 5, avg=72600.0)]
    # ...also flagged external -> the 5 shares are NOT attributed to the bot order
    views = build_paper_broker_views(osm.all_orders(), holdings, external_symbols={"005180"})
    assert views["O1"].filled_qty == 0
    assert views["O1"].status is BrokerOrderStatus.LIVE


# -- integration with the real reconciler classify() -------------------------

def test_classify_catches_up_fill_from_balance():
    osm = _osm()
    o = _buy(osm, "O1", qty=10, state="ack")  # ACKNOWLEDGED, cum 0
    view = build_paper_entry_view(order=o, holding_qty=10, avg_price=70000.0)
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.CAUGHT_UP
    assert finding.cause is MismatchCause.BROKER_FILLED


def test_classify_in_sync_when_unfilled():
    osm = _osm()
    o = _buy(osm, "O1", qty=10, state="ack")
    view = build_paper_entry_view(order=o, holding_qty=0, avg_price=None)
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.IN_SYNC


def test_classify_diverges_on_over_attribution():
    osm = _osm()
    o = _buy(osm, "O1", qty=10, state="ack")
    view = build_paper_entry_view(order=o, holding_qty=12, avg_price=70000.0)
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.DIVERGED
    assert finding.cause is MismatchCause.QTY_OVER_ORDER


def test_classify_diverges_on_unpriced_fill():
    osm = _osm()
    o = _buy(osm, "O1", qty=10, state="ack")
    view = build_paper_entry_view(order=o, holding_qty=10, avg_price=None)
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.DIVERGED
    assert finding.cause is MismatchCause.PRICE_UNAVAILABLE
