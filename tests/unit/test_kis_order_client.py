"""Tests for the gated KisOrderClient (submit/cancel/replace + gating)."""
from __future__ import annotations

import json

import httpx
import pytest

from v3_trader.execution.kis_auth import KisTokenManager
from v3_trader.execution.kis_config import PAPER_TR_IDS, KisConfig
from v3_trader.execution.kis_order_client import KisOrderClient, OrderGateError
from v3_trader.execution.kis_transport import KisApiError
from v3_trader.execution.paper_broker import OrderType

BASE = "https://openapivts.koreainvestment.com:29443"


def _config(*, env="paper", enable_trading=True):
    return KisConfig(
        env=env, base_url=BASE, app_key="K", app_secret="S",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS,
        enable_trading=enable_trading,
    )


def _recorder(response_body, status=200):
    """Mock transport that records each non-token request (method, path, tr_id, body)."""
    seen = []

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        body = json.loads(request.content) if request.content else None
        seen.append({
            "method": request.method,
            "path": request.url.path,
            "tr_id": request.headers.get("tr_id"),
            "body": body,
        })
        return httpx.Response(status, json=response_body)

    return httpx.MockTransport(handler), seen


def _client(transport, cfg=None):
    cfg = cfg or _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    return KisOrderClient(cfg, tokens, http, sleep_fn=lambda _s: None), http


_ACK = {"rt_cd": "0", "msg_cd": "APBK", "output": {
    "ODNO": "0000117057", "KRX_FWDG_ORD_ORGNO": "91252", "ORD_TMD": "121052"}}


# -- gating ------------------------------------------------------------------

def test_gate_refuses_when_trading_disabled():
    transport, _ = _recorder(_ACK)
    http = httpx.Client(transport=transport)
    cfg = _config(enable_trading=False)
    tokens = KisTokenManager(cfg, http)
    with pytest.raises(OrderGateError):
        KisOrderClient(cfg, tokens, http)
    http.close()


def test_gate_refuses_non_paper_env():
    transport, _ = _recorder(_ACK)
    http = httpx.Client(transport=transport)
    cfg = _config(env="prod", enable_trading=True)
    tokens = KisTokenManager(cfg, http)
    with pytest.raises(OrderGateError):
        KisOrderClient(cfg, tokens, http)
    http.close()


# -- submit ------------------------------------------------------------------

def test_submit_buy_market_ack_and_body():
    transport, seen = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        ack = client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert ack.order_id == "0000117057"
    assert ack.org_no == "91252"
    assert ack.ord_time == "121052"
    req = seen[-1]
    assert req["path"].endswith("/order-cash")
    assert req["tr_id"] == PAPER_TR_IDS.order_buy
    assert req["body"]["PDNO"] == "005930"
    assert req["body"]["ORD_DVSN"] == "01"  # market
    assert req["body"]["ORD_QTY"] == "10"
    assert req["body"]["ORD_UNPR"] == "0"


def test_submit_sell_limit_body():
    transport, seen = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        client.submit_sell("005930", 5, order_type=OrderType.LIMIT, limit_price=71000.0)
    req = seen[-1]
    assert req["tr_id"] == PAPER_TR_IDS.order_sell
    assert req["body"]["ORD_DVSN"] == "00"  # limit
    assert req["body"]["ORD_UNPR"] == "71000"


def test_submit_limit_requires_price():
    transport, _ = _recorder(_ACK)
    client, http = _client(transport)
    with http, pytest.raises(ValueError):
        client.submit_buy("005930", 10, order_type=OrderType.LIMIT)


def test_submit_qty_must_be_positive():
    transport, _ = _recorder(_ACK)
    client, http = _client(transport)
    with http, pytest.raises(ValueError):
        client.submit_buy("005930", 0, order_type=OrderType.MARKET)


def test_submit_missing_odno_fails_closed():
    transport, _ = _recorder({"rt_cd": "0", "output": {"KRX_FWDG_ORD_ORGNO": "9"}})
    client, http = _client(transport)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)


def test_submit_missing_org_no_fails_closed():
    # MINOR-3: an order with no KRX_FWDG_ORD_ORGNO is uncancellable -> fail closed.
    transport, _ = _recorder({"rt_cd": "0", "output": {"ODNO": "0000117057"}})
    client, http = _client(transport)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)


def test_submit_transport_error_not_retried():
    # Duplicate-order guard: an ambiguous transport error on an order POST must
    # raise immediately (reconcile), NOT retry (which could double-submit).
    calls = {"n": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        calls["n"] += 1
        raise httpx.ConnectError("boom")

    client, http = _client(httpx.MockTransport(handler))
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert calls["n"] == 1  # exactly one attempt, no retry


def test_submit_rt_cd_error_propagates():
    transport, _ = _recorder({"rt_cd": "1", "msg_cd": "APBK0919", "msg1": "거부"})
    client, http = _client(transport)
    with http, pytest.raises(KisApiError) as ei:
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert ei.value.msg_cd == "APBK0919"


# -- cancel / replace --------------------------------------------------------

def test_cancel_body():
    transport, seen = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        client.cancel("0000117057", "91252")
    req = seen[-1]
    assert req["path"].endswith("/order-rvsecncl")
    assert req["tr_id"] == PAPER_TR_IDS.order_rvsecncl
    assert req["body"]["ORGN_ODNO"] == "0000117057"
    assert req["body"]["KRX_FWDG_ORD_ORGNO"] == "91252"
    assert req["body"]["RVSE_CNCL_DVSN_CD"] == "02"  # cancel
    assert req["body"]["ORD_QTY"] == "0"
    assert req["body"]["QTY_ALL_ORD_YN"] == "Y"


def test_replace_body():
    transport, seen = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        client.replace("0000117057", "91252", order_type=OrderType.LIMIT,
                       new_qty=7, new_price=70500.0)
    req = seen[-1]
    assert req["body"]["RVSE_CNCL_DVSN_CD"] == "01"  # replace
    assert req["body"]["ORD_DVSN"] == "00"  # limit preserved
    assert req["body"]["ORD_QTY"] == "7"
    assert req["body"]["ORD_UNPR"] == "70500"
    assert req["body"]["QTY_ALL_ORD_YN"] == "N"


def test_replace_rejects_market_order():
    # MAJOR-1: replace must not silently re-type a market order to limit.
    transport, _ = _recorder(_ACK)
    client, http = _client(transport)
    with http, pytest.raises(ValueError):
        client.replace("O", "G", order_type=OrderType.MARKET, new_qty=5, new_price=100.0)


def test_cancel_requires_ids():
    transport, _ = _recorder(_ACK)
    client, http = _client(transport)
    with http, pytest.raises(ValueError):
        client.cancel("", "91252")


def test_replace_rejects_bad_qty_price():
    transport, _ = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        with pytest.raises(ValueError):
            client.replace("O", "G", order_type=OrderType.LIMIT, new_qty=0, new_price=100.0)
        with pytest.raises(ValueError):
            client.replace("O", "G", order_type=OrderType.LIMIT, new_qty=1, new_price=0.0)
