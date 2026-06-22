"""Tests for external/orphan position classification."""
from __future__ import annotations

from engine.entry.execution.position_ownership import (
    OwnershipStatus,
    classify_holdings,
)
from v3_trader.execution.kis_order_records import Holding


def _h(symbol, qty=1, avg=1000.0):
    return Holding(symbol=symbol, qty=qty, avg_price=avg, current_price=avg)


def test_bot_owned_vs_external():
    holdings = [_h("005930"), _h("005180")]  # 005180 = 빙그레, manual
    report = classify_holdings(holdings, bot_owned_symbols={"005930"})
    assert report.bot_owned_symbols == frozenset({"005930"})
    assert report.external_symbols == frozenset({"005180"})


def test_bingrae_is_external():
    # The 부적: bought manually -> must be quarantined, never auto-managed/exited.
    report = classify_holdings([_h("005180", qty=1, avg=72600.0)], bot_owned_symbols=set())
    assert report.external_symbols == frozenset({"005180"})
    statuses = {c.symbol: c.status for c in report.classifications}
    assert statuses["005180"] is OwnershipStatus.EXTERNAL


def test_all_bot_owned():
    holdings = [_h("005930"), _h("000660")]
    report = classify_holdings(holdings, bot_owned_symbols={"005930", "000660"})
    assert report.external_symbols == frozenset()
    assert report.bot_owned_symbols == frozenset({"005930", "000660"})


def test_empty_holdings():
    report = classify_holdings([], bot_owned_symbols={"005930"})
    assert report.classifications == ()
    assert report.external_symbols == frozenset()


def test_blank_owned_symbols_ignored():
    # Defensive: blank/whitespace entries in the owned set must not match anything.
    report = classify_holdings([_h("005180")], bot_owned_symbols={"", "  "})
    assert report.external_symbols == frozenset({"005180"})


def test_to_dict_sorted():
    holdings = [_h("005180"), _h("005930"), _h("000660")]
    report = classify_holdings(holdings, bot_owned_symbols={"005930"})
    d = report.to_dict()
    assert d["bot_owned"] == ["005930"]
    assert d["external"] == ["000660", "005180"]


def test_qty_preserved():
    report = classify_holdings([_h("005180", qty=7)], bot_owned_symbols=set())
    assert report.classifications[0].qty == 7
