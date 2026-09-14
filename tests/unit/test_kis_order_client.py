"""Tests for the gated KisOrderClient (submit/cancel/replace + gating)."""
from __future__ import annotations

import json

import httpx
import pytest

from stockbot.execution.brokers.kis_order_client import KisOrderClient, OrderGateError
from stockbot.execution.brokers.shadow_broker import OrderType
from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.config import PAPER_TR_IDS, KisConfig
from stockbot.shared.kis.rate_limiter import KisRateLimiter
from stockbot.shared.kis.transport import KisApiError

BASE = "https://openapivts.koreainvestment.com:29443"


def _config(*, env="prod", enable_trading=True, confirm_live=True):
    # S4 E2: the order client is LIVE-only (env=="prod" AND enable_trading AND
    # confirm_live). tr_ids carried here stays PAPER_TR_IDS so the submit tests can
    # assert against the same table (the gate never inspects tr_ids); MockTransport
    # ignores the base_url host.
    return KisConfig(
        env=env, base_url=BASE, app_key="K", app_secret="S",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS,
        enable_trading=enable_trading, confirm_live=confirm_live,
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


def test_gate_refuses_non_prod_env():
    # A paper/shadow config can never build an order client (env!="prod" fails closed).
    transport, _ = _recorder(_ACK)
    http = httpx.Client(transport=transport)
    cfg = _config(env="paper", enable_trading=True, confirm_live=True)
    tokens = KisTokenManager(cfg, http)
    with pytest.raises(OrderGateError):
        KisOrderClient(cfg, tokens, http)
    http.close()


def test_gate_refuses_without_confirm_live():
    # The second live gate: prod + enable_trading but no CONFIRM_LIVE_TRADING -> refused.
    transport, _ = _recorder(_ACK)
    http = httpx.Client(transport=transport)
    cfg = _config(env="prod", enable_trading=True, confirm_live=False)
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


def test_submit_buy_limit_rounds_price_down_to_kr_tick():
    # 매수 LIMIT raw 70,005원(tick 100, 격자 밖) → 내림 70,000 정렬 송신(KIS 거부 방지·초과매수 금지).
    transport, seen = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        client.submit_buy("005930", 5, order_type=OrderType.LIMIT, limit_price=70_005.0)
    assert seen[-1]["body"]["ORD_UNPR"] == "70000"


def test_submit_sell_limit_rounds_price_up_to_kr_tick():
    # 매도 LIMIT raw 70,005원 → 올림 70,100(매도가 미만 금지 — 기존 int() 절삭 70,000 불리 버그 수정).
    transport, seen = _recorder(_ACK)
    client, http = _client(transport)
    with http:
        client.submit_sell("005930", 5, order_type=OrderType.LIMIT, limit_price=70_005.0)
    assert seen[-1]["body"]["ORD_UNPR"] == "70100"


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


# -- rate limiter on the ORDER path (P2-4 wiring + re-POST regression locks) --------


class _OrderSpyLimiter:
    """Records the order transport's limiter calls (wiring assertions)."""

    def __init__(self) -> None:
        self.acquires = 0
        self.rate_limited = 0

    def acquire(self) -> None:
        self.acquires += 1

    def note_rate_limited(self) -> None:
        self.rate_limited += 1


def _seq_recorder(responses):
    """Mock transport serving the token endpoint + a SEQUENCE of order-cash responses.

    responses: list of (status, json_body); the last entry repeats once exhausted.
    Returns (transport, seen) where seen records each non-token POST body.
    """
    seen = []
    state = {"i": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        seen.append(json.loads(request.content) if request.content else None)
        i = min(state["i"], len(responses) - 1)
        state["i"] += 1
        status, payload = responses[i]
        return httpx.Response(status, json=payload)

    return httpx.MockTransport(handler), seen


def _client_with_limiter(transport, limiter, cfg=None):
    cfg = cfg or _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    client = KisOrderClient(
        cfg, tokens, http, sleep_fn=lambda _s: None, rate_limiter=limiter
    )
    return client, http


def test_order_post_goes_through_limiter_acquire():
    """The order POST is throttled/counted by the SAME limiter the read client uses."""
    spy = _OrderSpyLimiter()
    transport, seen = _seq_recorder([(200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http:
        ack = client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert ack.order_id == "0000117057"
    assert len(seen) == 1        # one order POST reached KIS
    assert spy.acquires == 1     # acquire() ran before that POST
    assert spy.rate_limited == 0


def test_order_rate_limit_raises_immediately_not_reposted():
    """REGRESSION LOCK (owner decision 2026-06-12, option b+c): an ORDER POST is NOT
    re-POSTed on an rt_cd rate-limit (EGW00201). retry_on_rate_limit=False makes the
    transport raise on the FIRST rate-limit, so a re-POST can never become a silent
    double-submit — the order body carries no broker idempotency key and KIS gives no
    documented post-acceptance guarantee for EGW00201. The process-wide brake
    (note_rate_limited) STILL fires; the caller marks the order UNKNOWN + BLOCKING and
    reconciles against broker truth. The second (ACK) response must NEVER be reached."""
    spy = _OrderSpyLimiter()
    rl = {"rt_cd": "1", "msg_cd": "EGW00201", "msg1": "초당 거래건수 초과"}
    transport, seen = _seq_recorder([(200, rl), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError) as exc:
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert exc.value.msg_cd == "EGW00201"
    assert len(seen) == 1          # ONE POST — never re-sent (no double-submit window)
    assert spy.rate_limited == 1   # brake still fired on the code


def test_order_persistent_rate_limit_single_post_then_raise():
    """REGRESSION LOCK: persistent EGW00201 → exactly 1 order POST then KisApiError
    (no max_retries re-POSTs for state-changing orders). Locks the no-retry policy so a
    future frozenset / retry-flag change is caught and decided deliberately."""
    spy = _OrderSpyLimiter()
    rl = {"rt_cd": "1", "msg_cd": "EGW00201"}
    transport, seen = _seq_recorder([(200, rl)])  # always rate-limited
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert len(seen) == 1          # 1 attempt, no re-POST
    assert spy.rate_limited == 1


def test_order_raw_429_non_json_still_brakes():
    """deep-review #1: a raw HTTP 429 with a NON-envelope body (an intermediary proxy/CDN
    page — _safe_json -> None -> no rt_cd/msg_cd) used to NO-OP the brake (the gate was
    `msg_cd in _RATE_LIMIT_CODES`, and msg_cd was None). It now trips the process-wide brake
    on the 429 status so a throttle storm still slows the SHARED limiter (protective reads).
    The order still RAISES (1 POST, no re-send) — widening the brake never touches retry."""
    spy = _OrderSpyLimiter()

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        return httpx.Response(429, text="<html>429 Too Many Requests</html>")

    client, http = _client_with_limiter(httpx.MockTransport(handler), spy)
    with http, pytest.raises(KisApiError) as exc:
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert exc.value.http_status == 429
    assert spy.rate_limited == 1   # brake fired despite no parseable envelope


def test_order_text_signalled_rate_limit_brakes_without_code():
    """deep-review #1 (V2-grounded): KIS has surfaced the per-second throttle in the msg1 TEXT,
    not only via EGW00201 (V2 data/brokers/kis.py:_is_rate_limit_response matched both). A
    reject whose msg_cd is NOT EGW00201 but whose msg1 says "초당 거래건수 초과" now trips the
    brake — before the fix the code-only gate let it slip. The order still raises (1 POST)."""
    spy = _OrderSpyLimiter()
    rl = {"rt_cd": "1", "msg_cd": "OTHER", "msg1": "초당 거래건수 초과"}
    transport, seen = _seq_recorder([(200, rl), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert len(seen) == 1          # raised, never re-POSTed
    assert spy.rate_limited == 1   # text match tripped the brake even with msg_cd != EGW00201


def test_order_non_rate_limit_error_does_not_brake():
    """The widened detection must NOT over-fire: an ordinary reject (insufficient funds) is not
    a throttle, so the brake stays silent (no false-positive process cooldown). The order
    still raises its KisApiError as before."""
    spy = _OrderSpyLimiter()
    rej = {"rt_cd": "1", "msg_cd": "40570000", "msg1": "주문가능금액 부족"}
    transport, seen = _seq_recorder([(200, rej)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert len(seen) == 1
    assert spy.rate_limited == 0   # not a throttle -> no false-positive brake


def test_order_non_object_200_body_raises_kisapierror():
    """Codex order-path #5-adjacent: a 200 order response whose body is a JSON array (not the KIS
    envelope object) must raise KisApiError — NOT AttributeError on payload.get — so the order
    submit wrappers' (KisApiError, KisAuthError) guard catches it (graceful UNKNOWN + reconcile)
    instead of an AttributeError escaping and crashing the loop AFTER durable state is written."""
    spy = _OrderSpyLimiter()
    transport, seen = _seq_recorder([(200, ["not", "an", "object"])])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError) as exc:
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert exc.value.http_status == 200
    assert len(seen) == 1          # one POST, no retry on a malformed body


def test_order_count_mention_without_excess_does_not_brake():
    """The tightened text pattern ("거래건수 초과", not bare "거래건수" — Codex review) must NOT
    brake on an ordinary reject that merely mentions a transaction count without the throttle
    phrase, so an unrelated rejection cannot false-trip a process-wide cooldown."""
    spy = _OrderSpyLimiter()
    rej = {"rt_cd": "1", "msg_cd": "OTHER", "msg1": "주문가능 거래건수 조건 미충족"}
    transport, seen = _seq_recorder([(200, rej)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert len(seen) == 1
    assert spy.rate_limited == 0   # bare "거래건수" no longer false-trips the brake


def test_order_token_expiry_still_retried_after_refresh():
    """Option b keeps token-expiry retry ON for orders: an auth-time reject (EGW00123)
    is structurally pre-acceptance — the broker never processed the order — so the
    transport force-refreshes the token and re-POSTs once, which is safe. EGW00123-
    then-ACK → 2 order POSTs, success. Contrast the rate-limit path, which never
    retries an order."""
    spy = _OrderSpyLimiter()
    expired = {"rt_cd": "1", "msg_cd": "EGW00123", "msg1": "token expired"}
    transport, seen = _seq_recorder([(200, expired), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http:
        ack = client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert ack.order_id == "0000117057"
    assert len(seen) == 2          # token refreshed -> ONE re-POST (pre-acceptance safe)
    assert spy.rate_limited == 0   # token-expiry is not a rate-limit code


def test_cancel_rate_limit_not_reposted():
    """cancel and replace are SEPARATE call sites that both POST to order-rvsecncl and
    both pass retry_on_rate_limit=False (same policy, distinct methods): a rate-limit on
    a cancel raises immediately rather than re-POSTing."""
    spy = _OrderSpyLimiter()
    rl = {"rt_cd": "1", "msg_cd": "EGW00201"}
    transport, seen = _seq_recorder([(200, rl), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.cancel("0000117057", "91252")
    assert len(seen) == 1
    assert spy.rate_limited == 1


def test_replace_rate_limit_not_reposted():
    """replace() is a DISTINCT call site from cancel() (Codex review) but carries the
    same retry_on_rate_limit=False policy: a rate-limit on a replace raises immediately
    rather than re-POSTing the (state-changing) amend."""
    spy = _OrderSpyLimiter()
    rl = {"rt_cd": "1", "msg_cd": "EGW00201"}
    transport, seen = _seq_recorder([(200, rl), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.replace("0000117057", "91252", order_type=OrderType.LIMIT,
                       new_qty=5, new_price=70000)
    assert len(seen) == 1
    assert spy.rate_limited == 1


def test_order_non200_rate_limit_not_reposted():
    """The NON-200 branch of transport.request() must honour retry_on_rate_limit=False
    for orders identically to the 200/rt_cd!=0 branch (Codex review: orders only tested
    the 200 branch). An HTTP 429 carrying EGW00201 on an order POST does exactly ONE
    POST then raises (no re-POST window), and the process brake still fires."""
    spy = _OrderSpyLimiter()
    rl = {"rt_cd": "1", "msg_cd": "EGW00201"}
    transport, seen = _seq_recorder([(429, rl), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError) as exc:
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert exc.value.http_status == 429
    assert exc.value.msg_cd == "EGW00201"
    assert len(seen) == 1          # ONE POST — non-200 branch also blocks the re-POST
    assert spy.rate_limited == 1


def test_order_token_expiry_forces_real_reauth_then_reposts():
    """Strengthens the token-expiry order path (Codex review: POST count alone does not
    prove a real re-auth). Assert the token endpoint is hit TWICE (initial issue + one
    FORCED refresh) and the second order POST carries the NEW Bearer token — option b's
    order token retry does a genuine re-authentication, not a blind re-POST of a stale
    token."""
    auth_calls = {"n": 0}
    order_auths: list[str | None] = []

    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            auth_calls["n"] += 1
            return httpx.Response(200, json={
                "access_token": f"tok{auth_calls['n']}", "expires_in": 86400})
        order_auths.append(request.headers.get("authorization"))
        if len(order_auths) == 1:
            return httpx.Response(200, json={
                "rt_cd": "1", "msg_cd": "EGW00123", "msg1": "token expired"})
        return httpx.Response(200, json=_ACK)

    spy = _OrderSpyLimiter()
    client, http = _client_with_limiter(httpx.MockTransport(handler), spy)
    with http:
        ack = client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert ack.order_id == "0000117057"
    assert auth_calls["n"] == 2                              # issue + ONE forced refresh
    assert order_auths == ["Bearer tok1", "Bearer tok2"]    # re-POST used the NEW token
    assert spy.rate_limited == 0                             # token-expiry is not rate-limit


def test_egw00133_is_terminal_not_rate_limited_on_data_path():
    """REGRESSION LOCK (deep-review, option c): EGW00133 is the token-ISSUANCE 1/min code
    (auth.py), NOT a data/order rate-limit — it was removed from _RATE_LIMIT_CODES. A
    data/order response carrying it must raise TERMINALLY (no rate-limit treatment) and
    must NOT engage the process rate-limit brake. Re-adding EGW00133 to the set would flip
    spy.rate_limited to 1 and fail this test (the negative lock the removal lacked)."""
    spy = _OrderSpyLimiter()
    iss = {"rt_cd": "1", "msg_cd": "EGW00133", "msg1": "1분당 1회"}
    transport, seen = _seq_recorder([(200, iss), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError) as exc:
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert exc.value.msg_cd == "EGW00133"
    assert len(seen) == 1          # terminal — not retried
    assert spy.rate_limited == 0   # NOT braked — EGW00133 is not a data-path rate-limit


def test_order_non200_token_expiry_forces_refresh_and_retries():
    """The NON-200 token-expiry order branch (deep-review coverage gap) + EGW00121 coverage
    (every other token test uses EGW00123). An HTTP 401 carrying EGW00121 on an order POST
    force-refreshes the token and re-POSTs once (pre-acceptance safe), then succeeds —
    locking transport's non-200 force_token path for orders."""
    spy = _OrderSpyLimiter()
    expired = {"rt_cd": "1", "msg_cd": "EGW00121", "msg1": "token expired"}
    transport, seen = _seq_recorder([(401, expired), (200, _ACK)])
    client, http = _client_with_limiter(transport, spy)
    with http:
        ack = client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert ack.order_id == "0000117057"
    assert len(seen) == 2          # non-200 token-expiry -> force-refresh -> ONE re-POST
    assert spy.rate_limited == 0


def test_order_persistent_token_expiry_bounded_repost_count():
    """REGRESSION LOCK (deep-review): option b keeps token-expiry retry ON for orders, so a
    PERSISTENT EGW00123 re-POSTs the SAME order up to max_retries+1 = 3 times then raises.
    This is the pre-acceptance retry policy (an auth-time reject means the broker never
    processed the order). The test PINS the bound so any change to the order token-retry
    count is a deliberate decision, mirroring the EGW00201 persistent lock. (Note: the
    safety of this re-POST rests on token-expiry being a gateway pre-routing reject; the
    rate-limit path was hardened to raise-on-first precisely because EGW00201 has no such
    guarantee — the asymmetry is the owner's option b+c decision.)"""
    spy = _OrderSpyLimiter()
    expired = {"rt_cd": "1", "msg_cd": "EGW00123", "msg1": "token expired"}
    transport, seen = _seq_recorder([(200, expired)])  # always token-expired
    client, http = _client_with_limiter(transport, spy)
    with http, pytest.raises(KisApiError):
        client.submit_buy("005930", 10, order_type=OrderType.MARKET)
    assert len(seen) == 3          # bounded: max_retries(2) + 1 = 3 POSTs
    assert spy.rate_limited == 0   # token-expiry is not a rate-limit


def test_order_and_read_share_one_limiter_instance():
    """The single-shared-instance contract: in the trader, the read client and the
    order client must receive the SAME limiter object (one per-process budget)."""
    from stockbot.shared.kis.client import KisReadOnlyClient

    limiter = KisRateLimiter()
    cfg = _config()
    transport, _ = _seq_recorder([(200, _ACK)])
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    read = KisReadOnlyClient(cfg, tokens, http, rate_limiter=limiter)
    order = KisOrderClient(cfg, tokens, http, rate_limiter=limiter)
    # both transports hold the identical limiter object (not a copy)
    assert read._transport._rate_limiter is order._transport._rate_limiter is limiter
    http.close()
