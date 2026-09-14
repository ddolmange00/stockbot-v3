"""US KIS overseas order client (U5) — 게이트·계약 body·limit-only·fail-closed (네트워크 0·MockTransport)."""
from __future__ import annotations

import json

import httpx
import pytest

from stockbot.execution.us_kis_order_client import (
    US_ORDER_PATH,
    US_ORDER_RVSECNCL_PATH,
    US_TR_ORDER_BUY,
    US_TR_ORDER_RVSECNCL,
    US_TR_ORDER_SELL,
    UsKisOrderClient,
    UsOrderGateError,
    UsOrderType,
    order_excd,
)
from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.config import PAPER_TR_IDS, KisConfig
from stockbot.shared.kis.transport import KisApiError

BASE = "https://openapi.koreainvestment.com:9443"


def _config(*, env="prod", enable_trading=True, confirm_live=True):
    # 게이트는 tr_ids 를 안 본다(US 클라이언트는 자체 US TR 상수 사용) — PAPER_TR_IDS 유지 무해.
    return KisConfig(
        env=env, base_url=BASE, app_key="K", app_secret="S",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS,
        enable_trading=enable_trading, confirm_live=confirm_live,
    )


_ACK = {"rt_cd": "0", "msg_cd": "APBK", "output": {
    "ODNO": "0030770100", "KRX_FWDG_ORD_ORGNO": "0081", "ORD_TMD": "091052"}}


def _recorder(response_body, status=200):
    seen = []

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        body = json.loads(request.content) if request.content else None
        seen.append({"method": request.method, "path": request.url.path,
                     "tr_id": request.headers.get("tr_id"), "body": body})
        return httpx.Response(status, json=response_body)

    return httpx.MockTransport(handler), seen


def _client(transport, cfg=None):
    cfg = cfg or _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    return UsKisOrderClient(cfg, tokens, http, sleep_fn=lambda _s: None), http


# ── 게이트(4중 방어 — 구성조차 못 함) ──────────────────────────────────────────


class TestGate:
    def test_refuses_paper_env(self):
        transport, _ = _recorder(_ACK)
        http = httpx.Client(transport=transport)
        with pytest.raises(UsOrderGateError):
            UsKisOrderClient(_config(env="paper"), KisTokenManager(_config(env="paper"), http), http)

    def test_refuses_trading_disabled(self):
        transport, _ = _recorder(_ACK)
        http = httpx.Client(transport=transport)
        cfg = _config(enable_trading=False)
        with pytest.raises(UsOrderGateError):
            UsKisOrderClient(cfg, KisTokenManager(cfg, http), http)

    def test_refuses_confirm_missing(self):
        transport, _ = _recorder(_ACK)
        http = httpx.Client(transport=transport)
        cfg = _config(confirm_live=False)
        with pytest.raises(UsOrderGateError):
            UsKisOrderClient(cfg, KisTokenManager(cfg, http), http)


# ── 매수 발주 계약(§2-A verbatim) ──────────────────────────────────────────────


class TestSubmitBuy:
    def test_buy_body_and_tr(self):
        transport, seen = _recorder(_ACK)
        client, _ = _client(transport)
        ack = client.submit_buy("aapl", 3, excd="NAS", limit_price=145.007)
        assert ack.order_id == "0030770100" and ack.org_no == "0081"
        req = seen[-1]
        assert req["tr_id"] == US_TR_ORDER_BUY and req["path"] == US_ORDER_PATH
        b = req["body"]
        assert b["OVRS_EXCG_CD"] == "NASD"       # 시세계 NAS → 주문계 NASD
        assert b["PDNO"] == "AAPL" and b["ORD_QTY"] == "3"
        assert b["ORD_DVSN"] == "00" and b["SLL_TYPE"] == ""
        assert b["OVRS_ORD_UNPR"] == "145.00"    # us_tick 내림(145.007→145.00·2자리 str)
        assert b["ORD_SVR_DVSN_CD"] == "0"

    def test_buy_loc_order_type(self):
        transport, seen = _recorder(_ACK)
        client, _ = _client(transport)
        client.submit_buy("NVDA", 1, excd="NASD", limit_price=200.0, order_type=UsOrderType.LOC)
        assert seen[-1]["body"]["ORD_DVSN"] == "34"  # LOC 종가배팅

    def test_buy_rejects_zero_qty(self):
        transport, _ = _recorder(_ACK)
        client, _ = _client(transport)
        with pytest.raises(ValueError, match="qty"):
            client.submit_buy("AAPL", 0, excd="NAS", limit_price=100.0)

    def test_buy_rejects_nonpositive_price(self):
        transport, _ = _recorder(_ACK)
        client, _ = _client(transport)
        with pytest.raises(ValueError):
            client.submit_buy("AAPL", 1, excd="NAS", limit_price=0.0)


class TestSubmitSell:
    def test_sell_body_and_tr(self):
        transport, seen = _recorder(_ACK)
        client, _ = _client(transport)
        client.submit_sell("KO", 5, excd="NYS", limit_price=60.001)
        b = seen[-1]["body"]
        assert seen[-1]["tr_id"] == US_TR_ORDER_SELL
        assert b["OVRS_EXCG_CD"] == "NYSE" and b["SLL_TYPE"] == "00"
        # 매도 = us_tick 올림(60.001 → 60.01)
        assert float(b["OVRS_ORD_UNPR"]) >= 60.001


class TestCancel:
    def test_cancel_body(self):
        transport, seen = _recorder(_ACK)
        client, _ = _client(transport)
        client.cancel("0030770100", symbol="AAPL", excd="NAS")
        req = seen[-1]
        assert req["tr_id"] == US_TR_ORDER_RVSECNCL and req["path"] == US_ORDER_RVSECNCL_PATH
        b = req["body"]
        assert b["ORGN_ODNO"] == "0030770100" and b["RVSE_CNCL_DVSN_CD"] == "02"
        assert b["OVRS_ORD_UNPR"] == "0" and b["OVRS_EXCG_CD"] == "NASD"

    def test_cancel_requires_order_id(self):
        transport, _ = _recorder(_ACK)
        client, _ = _client(transport)
        with pytest.raises(ValueError):
            client.cancel("", symbol="AAPL", excd="NAS")


class TestSubPennyPrice:
    def test_sub_dollar_preserves_subpenny(self):
        # 검수 F1: <$1 은 $0.0001 격자 — 2소수 포맷이면 매도가 미달/매수가 초과 유발
        transport, seen = _recorder(_ACK)
        client, _ = _client(transport)
        client.submit_sell("PENNY", 100, excd="NAS", limit_price=0.5024)
        unpr = seen[-1]["body"]["OVRS_ORD_UNPR"]
        # 4소수로 보존(매도 올림) — 0.50 으로 잘리지 않음
        assert float(unpr) >= 0.5024 and len(unpr.split(".")[1]) == 4

    def test_above_dollar_two_decimals(self):
        transport, seen = _recorder(_ACK)
        client, _ = _client(transport)
        client.submit_buy("AAPL", 1, excd="NAS", limit_price=145.007)
        assert seen[-1]["body"]["OVRS_ORD_UNPR"] == "145.00"


# ── fail-closed / 계약 ──────────────────────────────────────────────────────


class TestAckParsing:
    def test_missing_odno_fails_closed(self):
        transport, _ = _recorder({"rt_cd": "0", "output": {"KRX_FWDG_ORD_ORGNO": "0081"}})
        client, _ = _client(transport)
        with pytest.raises(KisApiError, match="ODNO"):
            client.submit_buy("AAPL", 1, excd="NAS", limit_price=100.0)

    def test_missing_output_fails_closed(self):
        transport, _ = _recorder({"rt_cd": "0"})
        client, _ = _client(transport)
        with pytest.raises(KisApiError):
            client.submit_buy("AAPL", 1, excd="NAS", limit_price=100.0)


def test_order_excd_normalization():
    assert order_excd("NAS") == "NASD" and order_excd("NYS") == "NYSE"
    assert order_excd("AMS") == "AMEX" and order_excd("NASD") == "NASD"
    with pytest.raises(ValueError):
        order_excd("XXX")
