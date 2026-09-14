"""Tests for KisDataFeed.get_snapshot (PriceSnapshot from KIS quote endpoints)."""
from __future__ import annotations

import httpx

from stockbot.markets.kr.feed.kis_feed import KisDataFeed
from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import PAPER_TR_IDS, KisConfig

BASE = "https://openapivts.koreainvestment.com:29443"


def _config():
    return KisConfig(
        env="paper", base_url=BASE, app_key="K", app_secret="S",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS, enable_trading=False,
    )


def _router(price=None, book=None):
    state = {"price": 0, "book": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-price" in path:
            state["price"] += 1
            return httpx.Response(200, json=price)
        if "inquire-asking-price" in path:
            state["book"] += 1
            return httpx.Response(200, json=book)
        return httpx.Response(404, json={"rt_cd": "404"})

    return httpx.MockTransport(handler), state


def _feed(transport, **kw):
    cfg = _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None)
    return KisDataFeed(client, **kw), http


_PRICE_OK = {"rt_cd": "0", "output": {
    "stck_prpr": "71000", "wghn_avrg_stck_prc": "70500",
    "stck_hgpr": "72000", "stck_lwpr": "69500", "acml_vol": "1234567",
    "stck_mxpr": "92000", "stck_llam": "50000", "stck_sdpr": "71000",
}}
_BOOK_OK = {"rt_cd": "0", "output1": [{
    "bidp1": "70900", "askp1": "71100",
    "bidp_rsqn1": "125911", "askp_rsqn1": "1672",
}]}


def test_snapshot_full():
    transport, state = _router(price=_PRICE_OK, book=_BOOK_OK)
    feed, http = _feed(transport)
    with http:
        snap = feed.get_snapshot("005930")
    assert snap is not None
    assert snap.symbol == "005930"
    assert snap.price == 71000.0
    assert snap.vwap == 70500.0
    assert snap.day_high == 72000.0
    assert snap.day_low == 69500.0
    assert snap.volume == 1234567.0
    assert snap.bid == 70900.0
    assert snap.ask == 71100.0
    assert snap.best_bid_qty == 125911.0
    assert snap.best_ask_qty == 1672.0
    assert snap.session_upper_limit == 92000.0
    assert snap.session_lower_limit == 50000.0
    assert snap.session_reference_price == 71000.0
    assert state["book"] == 1


def test_snapshot_no_depth_skips_orderbook():
    transport, state = _router(price=_PRICE_OK, book=_BOOK_OK)
    feed, http = _feed(transport, with_depth=False)
    with http:
        snap = feed.get_snapshot("005930")
    assert snap is not None
    assert snap.bid is None and snap.ask is None
    assert snap.best_bid_qty is None and snap.best_ask_qty is None
    assert snap.session_upper_limit == 92000.0
    assert snap.session_lower_limit == 50000.0
    assert snap.session_reference_price == 71000.0
    assert state["book"] == 0


def test_snapshot_orderbook_failure_keeps_price():
    transport, _ = _router(price=_PRICE_OK, book={"rt_cd": "1", "msg_cd": "EGW00999"})
    feed, http = _feed(transport)
    with http:
        snap = feed.get_snapshot("005930")
    assert snap is not None
    assert snap.price == 71000.0
    assert snap.bid is None and snap.ask is None  # depth failed -> honest None
    assert snap.best_bid_qty is None and snap.best_ask_qty is None


def test_snapshot_preserves_zero_depth_quantity_for_limit_lock_detection():
    book = {"rt_cd": "0", "output1": [{
        "bidp1": "50000", "askp1": "0", "bidp_rsqn1": "0", "askp_rsqn1": "",
    }]}
    transport, _ = _router(price=_PRICE_OK, book=book)
    feed, http = _feed(transport)
    with http:
        snap = feed.get_snapshot("005930")
    assert snap is not None
    assert snap.best_bid_qty == 0.0
    assert snap.best_ask_qty is None


def test_snapshot_missing_price_returns_none():
    transport, _ = _router(price={"rt_cd": "0", "output": {"stck_prpr": ""}}, book=_BOOK_OK)
    feed, http = _feed(transport)
    with http:
        assert feed.get_snapshot("005930") is None


def test_snapshot_zero_price_returns_none():
    transport, _ = _router(price={"rt_cd": "0", "output": {"stck_prpr": "0"}}, book=_BOOK_OK)
    feed, http = _feed(transport)
    with http:
        assert feed.get_snapshot("005930") is None


def test_snapshot_price_query_error_returns_none():
    transport, _ = _router(price={"rt_cd": "1", "msg_cd": "APBK0013"}, book=_BOOK_OK)
    feed, http = _feed(transport)
    with http:
        assert feed.get_snapshot("005930") is None
