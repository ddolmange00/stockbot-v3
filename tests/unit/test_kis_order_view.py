"""Tests for KIS order-record -> BrokerOrderView derivation (pure logic)."""
from __future__ import annotations

import pytest

from engine.entry.execution.broker_order_view import BrokerOrderStatus
from engine.entry.execution.kis_order_view import build_broker_view, derive_broker_status
from engine.entry.execution.paper_broker import Side

S = BrokerOrderStatus


def test_live_when_no_fill():
    assert derive_broker_status(order_qty=10, filled_qty=0) is S.LIVE


def test_partial_fill():
    assert derive_broker_status(order_qty=10, filled_qty=3) is S.PARTIALLY_FILLED


def test_full_fill():
    assert derive_broker_status(order_qty=10, filled_qty=10) is S.FILLED


def test_full_fill_outranks_cancel_flag():
    # A complete fill is terminal-good; a late cancel flag must not demote it.
    assert derive_broker_status(order_qty=10, filled_qty=10, is_cancelled=True) is S.FILLED


def test_rejected_precedence_over_cancelled():
    assert derive_broker_status(
        order_qty=10, filled_qty=0, is_rejected=True, is_cancelled=True
    ) is S.REJECTED


def test_cancelled_precedence_over_expired():
    assert derive_broker_status(
        order_qty=10, filled_qty=0, is_cancelled=True, is_expired=True
    ) is S.CANCELLED


def test_expired():
    assert derive_broker_status(order_qty=10, filled_qty=0, is_expired=True) is S.EXPIRED


def test_partial_then_cancelled_is_cancelled():
    # Truthful: cancelled with filled_qty>0; reconciler records fills + confirms cancel.
    assert derive_broker_status(order_qty=10, filled_qty=3, is_cancelled=True) is S.CANCELLED


def test_zero_order_qty_is_live():
    assert derive_broker_status(order_qty=0, filled_qty=0) is S.LIVE


@pytest.mark.parametrize("oq,fq", [(-1, 0), (10, -1)])
def test_negative_qty_raises(oq, fq):
    with pytest.raises(ValueError):
        derive_broker_status(order_qty=oq, filled_qty=fq)


def test_overfill_raises():
    with pytest.raises(ValueError):
        derive_broker_status(order_qty=10, filled_qty=11)


# -- build_broker_view -------------------------------------------------------

def test_build_view_filled():
    v = build_broker_view(
        order_id="O1", symbol="005930", side=Side.SELL,
        order_qty=10, filled_qty=10, avg_fill_price=71000.0,
    )
    assert v.status is S.FILLED
    assert v.filled_qty == 10
    assert v.avg_fill_price == 71000.0


def test_build_view_live_no_price():
    v = build_broker_view(
        order_id="O2", symbol="005930", side=Side.BUY,
        order_qty=5, filled_qty=0, avg_fill_price=None,
    )
    assert v.status is S.LIVE
    assert v.avg_fill_price is None


def test_build_view_partial_price_passthrough_none():
    # A reported fill with no usable price stays None (reconciler flags it; no fabrication).
    v = build_broker_view(
        order_id="O3", symbol="005930", side=Side.SELL,
        order_qty=10, filled_qty=4, avg_fill_price=None,
    )
    assert v.status is S.PARTIALLY_FILLED
    assert v.has_fills
    assert v.avg_fill_price is None
