"""Tests for KisReadOnlyClient (rt_cd normalization, retry, balance parse)."""
from __future__ import annotations

import httpx
import pytest

from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.client import Holding, KisApiError, KisReadOnlyClient
from stockbot.shared.kis.config import PAPER_TR_IDS, KisConfig

BASE = "https://openapivts.koreainvestment.com:29443"


def _config():
    return KisConfig(
        env="paper", base_url=BASE, app_key="SECRETKEY", app_secret="SECRETSEC",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS, enable_trading=False,
    )


def _router(routes: dict[str, list]):
    """routes: path-substring -> list of responses (dict=200 json, or (status, dict))."""
    state = dict.fromkeys(routes, 0)

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86400})
        for key, seq in routes.items():
            if key in path:
                i = min(state[key], len(seq) - 1)
                state[key] += 1
                item = seq[i]
                status, body = item if isinstance(item, tuple) else (200, item)
                return httpx.Response(status, json=body)
        return httpx.Response(404, json={"rt_cd": "404", "msg_cd": "NOPATH"})

    return httpx.MockTransport(handler), state


def _client(transport, **kw):
    cfg = _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    return KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None, **kw), http


def _balance_body(rows):
    return {"rt_cd": "0", "msg_cd": "MCA00000", "output1": rows, "output2": [{}]}


def test_get_balance_parses_and_filters():
    rows = [
        {"pdno": "005930", "hldg_qty": "10", "pchs_avg_pric": "70000", "prpr": "71000"},
        {"pdno": "000660", "hldg_qty": "0", "pchs_avg_pric": "0", "prpr": "0"},  # skip
        {"pdno": "", "hldg_qty": "5", "pchs_avg_pric": "1", "prpr": "1"},  # skip blank
    ]
    transport, _ = _router({"inquire-balance": [_balance_body(rows)]})
    client, http = _client(transport)
    with http:
        holdings = client.get_balance()
    assert holdings == [Holding("005930", 10, 70000.0, 71000.0)]


def test_query_error_raises_with_codes_no_secret():
    transport, _ = _router({"inquire-balance": [{"rt_cd": "1", "msg_cd": "APBK0013", "msg1": "no"}]})
    client, http = _client(transport)
    with http, pytest.raises(KisApiError) as ei:
        client.get_balance()
    err = ei.value
    assert err.rt_cd == "1" and err.msg_cd == "APBK0013"
    assert "SECRETKEY" not in str(err) and "SECRETSEC" not in str(err)


def test_rate_limit_then_success_retries():
    transport, state = _router({"inquire-balance": [
        {"rt_cd": "1", "msg_cd": "EGW00201", "msg1": "초당 거래건수 초과"},
        _balance_body([{"pdno": "005930", "hldg_qty": "1", "pchs_avg_pric": "1", "prpr": "1"}]),
    ]})
    client, http = _client(transport)
    with http:
        holdings = client.get_balance()
    assert len(holdings) == 1
    assert state["inquire-balance"] == 2  # retried once


def test_token_expiry_triggers_refresh_then_success():
    transport, state = _router({"inquire-balance": [
        {"rt_cd": "1", "msg_cd": "EGW00123", "msg1": "token expired"},
        _balance_body([]),
    ]})
    client, http = _client(transport)
    with http:
        holdings = client.get_balance()
    assert holdings == []
    assert state["inquire-balance"] == 2


def test_non200_non_retryable_raises():
    # 4xx(비-rate-limit·비-토큰) = 진짜 non-retryable — 1회 호출 후 즉시 raise.
    # (구: 500 으로 잠갔으나 2026-07-20 부터 5xx 는 읽기 재시도 대상 — 아래 신규 락 참조.)
    transport, state = _router({"inquire-balance": [(403, {"rt_cd": "1", "msg_cd": "EGW00999"})]})
    client, http = _client(transport)
    with http, pytest.raises(KisApiError) as ei:
        client.get_balance()
    assert ei.value.http_status == 403
    assert state["inquire-balance"] == 1  # 재시도 없음


def test_transient_5xx_then_success_retries():
    """KIS 게이트웨이 간헐 500(실측 EGW00215, 2026-07-20 장중 분당 1~4회)은 읽기에서 backoff 후
    재시도한다 — 구 코드는 즉시 raise 라 호출 하나가 관찰 패스 전체를 죽였다."""
    transport, state = _router({"inquire-balance": [
        (500, {"rt_cd": "1", "msg_cd": "EGW00215"}),
        _balance_body([{"pdno": "005930", "hldg_qty": "1", "pchs_avg_pric": "1", "prpr": "1"}]),
    ]})
    client, http = _client(transport)
    with http:
        holdings = client.get_balance()
    assert len(holdings) == 1
    assert state["inquire-balance"] == 2  # 500 → 재시도 1회 → 성공


def test_5xx_persistent_exhausts_then_raises():
    """5xx 가 지속되면 재시도 소진 후 raise(무한 재시도 아님)."""
    transport, state = _router({"inquire-balance": [(500, {"rt_cd": "1", "msg_cd": "EGW00215"})]})
    client, http = _client(transport, max_retries=2)
    with http, pytest.raises(KisApiError) as ei:
        client.get_balance()
    assert ei.value.http_status == 500
    assert state["inquire-balance"] == 3  # 1 + 재시도 2


def test_5xx_not_retried_when_transport_retry_disabled():
    """주문 계약 락: retry_on_transport_error=False(주문 3경로 전부)는 5xx 도 즉시 raise —
    완료 여부가 모호한 재-POST 를 절대 하지 않는다(UNKNOWN + reconcile 소관)."""
    import httpx as _hx

    from stockbot.shared.kis.auth import KisTokenManager as _TM
    from stockbot.shared.kis.transport import KisTransport

    transport, state = _router({"any-path": [(500, {"rt_cd": "1", "msg_cd": "EGW00215"})]})
    http = _hx.Client(transport=transport)
    cfg = _config()
    tr = KisTransport(cfg, _TM(cfg, http), http, sleep_fn=lambda _s: None, max_retries=2)
    with http, pytest.raises(KisApiError):
        tr.request("POST", "/any-path", tr_id="TTTC0802U",
                   retry_on_transport_error=False, retry_on_rate_limit=False)
    assert state["any-path"] == 1  # 재시도 0


def test_retries_exhausted_raises():
    transport, state = _router({"inquire-balance": [
        {"rt_cd": "1", "msg_cd": "EGW00201", "msg1": "rate"},
    ]})
    client, http = _client(transport, max_retries=2)
    with http, pytest.raises(KisApiError):
        client.get_balance()
    assert state["inquire-balance"] == 3  # initial + 2 retries
