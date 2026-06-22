"""Tests for paper broker-view inference (balance -> per-order BrokerOrderView).

Includes integration with the real reconciler classify() to prove the inferred
views drive the correct reconcile outcome (catch-up fill, in-sync, diverge).
"""
from __future__ import annotations

import pytest

from engine.entry.execution.broker_order_view import BrokerOrderStatus
from engine.entry.execution.kis_paper_broker_view import (
    ExitContext,
    PaperBrokerViewError,
    build_paper_broker_views,
    build_paper_entry_view,
    build_paper_exit_view,
)
from engine.entry.execution.order_reconciler import (
    MismatchCause,
    ReconcileOutcome,
    classify,
)
from engine.entry.execution.order_state_machine import OrderStateMachine
from engine.entry.execution.paper_broker import OrderType, Side
from v3_trader.execution.kis_order_records import Holding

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


def test_entry_view_rejects_sell():
    # build_paper_entry_view is BUY-only; a SELL must go through build_paper_exit_view.
    osm = _osm()
    o = _buy(osm, "O1", qty=10, side=Side.SELL)
    with pytest.raises(PaperBrokerViewError):
        build_paper_entry_view(order=o, holding_qty=0, avg_price=None)


def test_negative_qty_raises():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)
    with pytest.raises(PaperBrokerViewError):
        build_paper_entry_view(order=o, holding_qty=-1, avg_price=None)


# -- build_paper_exit_view (SELL, reduction-based) ---------------------------

def _sell(osm, oid, symbol="005930", qty=10, *, state="ack"):
    return _buy(osm, oid, symbol=symbol, qty=qty, state=state, side=Side.SELL)


def test_exit_no_reduction_is_live():
    # holding unchanged since submit -> sell not executed yet.
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    v = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=10, fill_price=73000.0
    )
    assert v.side is Side.SELL
    assert v.status is BrokerOrderStatus.LIVE
    assert v.filled_qty == 0
    assert v.avg_fill_price is None  # no fill -> no price even if one was supplied


def test_exit_partial_reduction():
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    v = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=6, fill_price=73000.0
    )
    assert v.status is BrokerOrderStatus.PARTIALLY_FILLED
    assert v.filled_qty == 4
    assert v.avg_fill_price == 73000.0


def test_exit_full_reduction_to_zero_holding():
    # the CRITICAL #2 normal path: a full exit deletes the balance row (holding 0);
    # the sell price comes from fill_price, never the (gone) row.
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    v = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=0, fill_price=73000.0
    )
    assert v.status is BrokerOrderStatus.FILLED
    assert v.filled_qty == 10
    assert v.avg_fill_price == 73000.0


def test_exit_over_reduction_passed_through_not_clamped():
    # holding dropped MORE than we tried to sell -> classify() must see QTY_OVER_ORDER.
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    v = build_paper_exit_view(
        order=o, qty_at_submit=12, current_holding_qty=0, fill_price=73000.0
    )
    assert v.filled_qty == 12
    assert v.status is BrokerOrderStatus.FILLED


def test_exit_external_subtracted_from_current():
    # external shares on the symbol are not counted as part of the bot reduction.
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    # at submit bot held 10; now total holding is 8 of which 3 are external -> bot 5,
    # so the bot reduction is 10 - 5 = 5.
    v = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=8, fill_price=73000.0,
        external_qty=3,
    )
    assert v.filled_qty == 5
    assert v.status is BrokerOrderStatus.PARTIALLY_FILLED


def test_exit_reduction_with_no_price_is_none():
    # a detected reduction the caller could not price -> None (classify diverges
    # PRICE_UNAVAILABLE rather than fabricating a sell price).
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    for bad in (None, 0.0, -5.0, float("nan")):
        v = build_paper_exit_view(
            order=o, qty_at_submit=10, current_holding_qty=0, fill_price=bad
        )
        assert v.filled_qty == 10
        assert v.avg_fill_price is None


def test_exit_holding_grew_raises():
    # holding INCREASED while the sell was working -> anomaly, refuse to guess.
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    with pytest.raises(PaperBrokerViewError):
        build_paper_exit_view(
            order=o, qty_at_submit=10, current_holding_qty=12, fill_price=73000.0
        )


def test_exit_view_rejects_buy():
    osm = _osm()
    o = _buy(osm, "O1", qty=10)  # BUY
    with pytest.raises(PaperBrokerViewError):
        build_paper_exit_view(
            order=o, qty_at_submit=10, current_holding_qty=0, fill_price=73000.0
        )


def test_exit_negative_qty_raises():
    osm = _osm()
    o = _sell(osm, "S1", qty=10)
    with pytest.raises(PaperBrokerViewError):
        build_paper_exit_view(
            order=o, qty_at_submit=-1, current_holding_qty=0, fill_price=73000.0
        )


# -- build_paper_broker_views ------------------------------------------------

def test_views_skip_terminal_and_created():
    osm = _osm()
    _buy(osm, "WORK", symbol="005930", qty=10, state="ack")
    _buy(osm, "DONE", symbol="000660", qty=5, state="fill")    # FILLED (terminal)
    _buy(osm, "NEW", symbol="035720", qty=5, state="created")  # CREATED
    holdings = [_h("005930", 10)]
    views = build_paper_broker_views(osm.all_orders(), holdings, external_symbols=())
    assert set(views) == {"WORK"}  # terminal + created skipped


def test_views_raise_on_working_sell_without_context():
    # a working SELL cannot be attributed from the balance without its baseline.
    osm = _osm()
    _buy(osm, "S1", symbol="005930", qty=10, state="ack", side=Side.SELL)
    with pytest.raises(PaperBrokerViewError):
        build_paper_broker_views(osm.all_orders(), [], external_symbols=())


def test_views_route_sell_through_exit_context():
    osm = _osm()
    _buy(osm, "B1", symbol="005930", qty=10, state="ack")                    # BUY
    _buy(osm, "S1", symbol="000660", qty=8, state="ack", side=Side.SELL)     # SELL
    holdings = [_h("005930", 10), _h("000660", 3)]  # 000660 dropped 8 -> 5? -> 3 left
    ctx = {"S1": ExitContext(qty_at_submit=8, fill_price=73000.0)}
    views = build_paper_broker_views(
        osm.all_orders(), holdings, external_symbols=(), exit_context=ctx
    )
    assert views["B1"].side is Side.BUY and views["B1"].status is BrokerOrderStatus.FILLED
    # SELL: qty_at_submit 8, holding now 3 -> reduction 5
    assert views["S1"].side is Side.SELL
    assert views["S1"].filled_qty == 5
    assert views["S1"].avg_fill_price == 73000.0


def test_views_sell_full_exit_zero_holding():
    # full exit -> balance row gone (no holding entry); reduction from qty_at_submit.
    osm = _osm()
    _buy(osm, "S1", symbol="000660", qty=8, state="ack", side=Side.SELL)
    ctx = {"S1": ExitContext(qty_at_submit=8, fill_price=73000.0)}
    views = build_paper_broker_views(
        osm.all_orders(), [], external_symbols=(), exit_context=ctx
    )
    assert views["S1"].status is BrokerOrderStatus.FILLED
    assert views["S1"].filled_qty == 8
    assert views["S1"].avg_fill_price == 73000.0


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


# -- integration: SELL exit views drive the reconciler (CRITICAL #2 path) -----

def test_classify_catches_up_sell_full_exit():
    # full exit, holding row gone, sell price sourced from output2/snapshot ->
    # the reconciler catches the local SELL up to FILLED instead of stalling UNKNOWN.
    osm = _osm()
    o = _sell(osm, "S1", qty=10, state="ack")  # ACKNOWLEDGED, cum 0
    view = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=0, fill_price=73000.0
    )
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.CAUGHT_UP
    assert finding.cause is MismatchCause.BROKER_FILLED


def test_classify_sell_in_sync_when_not_executed():
    osm = _osm()
    o = _sell(osm, "S1", qty=10, state="ack")
    view = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=10, fill_price=None
    )
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.IN_SYNC


def test_classify_sell_diverges_on_unpriced_exit():
    # CRITICAL #2: a real exit the caller failed to price must HALT (not fabricate).
    osm = _osm()
    o = _sell(osm, "S1", qty=10, state="ack")
    view = build_paper_exit_view(
        order=o, qty_at_submit=10, current_holding_qty=0, fill_price=None
    )
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.DIVERGED
    assert finding.cause is MismatchCause.PRICE_UNAVAILABLE


def test_classify_sell_diverges_on_over_reduction():
    osm = _osm()
    o = _sell(osm, "S1", qty=10, state="ack")
    view = build_paper_exit_view(
        order=o, qty_at_submit=12, current_holding_qty=0, fill_price=73000.0
    )
    finding = classify(o, view)
    assert finding.outcome is ReconcileOutcome.DIVERGED
    assert finding.cause is MismatchCause.QTY_OVER_ORDER
