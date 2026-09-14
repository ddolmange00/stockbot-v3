"""Offline contract tests for the isolated Toss GET-only adapter."""
from __future__ import annotations

import inspect
import json
from decimal import Decimal
from pathlib import Path

import httpx
import pytest

from stockbot.integrations.toss.read_only_client import (
    TossApiError,
    TossAuthError,
    TossClientCredentialsTokenProvider,
    TossReadOnlyClient,
    TossReadOnlyTransport,
)
from stockbot.shared.contracts.external_broker_snapshot import (
    TossAccount,
    TossHoldingsOverview,
)

BASE_URL = "https://openapi.tossinvest.com"
FIXTURE = (
    Path(__file__).parents[1]
    / "fixtures"
    / "toss_openapi_1.2.5_accounts_holdings.json"
)


def _fixture() -> dict:
    return json.loads(FIXTURE.read_text(encoding="utf-8"))


def _client(handler, *, sleeps: list[float] | None = None):
    http = httpx.Client(transport=httpx.MockTransport(handler))
    refreshes: list[bool] = []

    def token_provider(force_refresh: bool = False) -> str:
        refreshes.append(force_refresh)
        return "refreshed-token" if force_refresh else "access-token"

    client = TossReadOnlyClient(
        http=http,
        token_provider=token_provider,
        sleep_fn=(sleeps.append if sleeps is not None else lambda _seconds: None),
    )
    return client, http, refreshes


def test_official_schema_fixture_is_pinned_to_verified_revision() -> None:
    fixture = _fixture()

    assert fixture["pin"] == {
        "source": "https://openapi.tossinvest.com/openapi-docs/latest/openapi.json",
        "version": "1.2.5",
        "sha256": "0f2cb7ef938fe1c50b7d69348705632ad488ea68d63fc762847f6c9485a3a111",
        "retrieved_at": "2026-07-30",
    }
    assert set(fixture["paths"]) == {"/api/v1/accounts", "/api/v1/holdings"}
    assert fixture["paths"]["/api/v1/accounts"]["method"] == "GET"
    assert fixture["paths"]["/api/v1/holdings"]["required_header"] == (
        "X-Tossinvest-Account"
    )


def test_accounts_preserve_unknown_enum_without_coercion() -> None:
    fixture = _fixture()
    accounts = TossAccount.parse_many(fixture["examples"]["accounts_success"])

    assert accounts == (
        TossAccount(account_no="12345678901", account_seq=1, account_type="BROKERAGE"),
        TossAccount(account_no="98765432109", account_seq=2, account_type="FUTURE_TYPE"),
    )


def test_holdings_parse_every_decimal_string_losslessly_and_preserve_enums() -> None:
    overview = TossHoldingsOverview.from_api_response(
        _fixture()["examples"]["holdings_success"]
    )

    item = overview.items[0]
    assert item.quantity == Decimal("0.12345678901234567890123456789")
    assert item.last_price == Decimal("72000.000000000000000000000001")
    assert item.average_purchase_price == Decimal("65000.10")
    assert item.market_country == "FUTURE_MARKET"
    assert item.currency == "FUTURE_CURRENCY"
    assert item.market_value.amount_after_cost == Decimal("7050.00000000000000000001")
    assert item.profit_loss.rate_after_cost == Decimal("0.08460000000000000001")
    assert item.cost.commission == Decimal("14.40000000000000000001")
    assert item.cost.tax is None
    assert overview.total_purchase_amount.krw == Decimal("6500.01")
    assert overview.total_purchase_amount.usd is None
    assert overview.profit_loss.rate == Decimal("0.15160000000000000001")


def test_list_orders_is_get_only_and_requires_status() -> None:
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={
            "result": {"orders": [], "nextCursor": None, "hasNext": False},
        })

    client, http, _ = _client(handler)
    with http:
        page = client.list_orders(1, status="CLOSED")
        with pytest.raises(ValueError, match="OPEN or CLOSED"):
            client.list_orders(1, status="ALL")
    assert seen[0].method == "GET"
    assert seen[0].url.path == "/api/v1/orders"
    assert "status=CLOSED" in str(seen[0].url)
    assert seen[0].headers["X-Tossinvest-Account"] == "1"
    assert page["result"]["hasNext"] is False


def test_client_sends_only_required_headers_for_accounts_and_holdings() -> None:
    seen: list[httpx.Request] = []
    fixture = _fixture()["examples"]

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        payload = (
            fixture["accounts_success"]
            if request.url.path.endswith("/accounts")
            else fixture["holdings_success"]
        )
        return httpx.Response(200, json=payload)

    client, http, _ = _client(handler)
    with http:
        client.accounts()
        client.holdings(7)

    assert [request.method for request in seen] == ["GET", "GET"]
    assert seen[0].headers["Authorization"] == "Bearer access-token"
    assert "X-Tossinvest-Account" not in seen[0].headers
    assert seen[1].headers["X-Tossinvest-Account"] == "7"


def test_transport_rejects_non_get_and_unknown_path_before_network() -> None:
    calls = 0

    def handler(_request: httpx.Request) -> httpx.Response:
        nonlocal calls
        calls += 1
        return httpx.Response(200, json={"result": []})

    http = httpx.Client(transport=httpx.MockTransport(handler))
    transport = TossReadOnlyTransport(http=http, token_provider=lambda _force=False: "token")
    with http:
        with pytest.raises(ValueError, match="GET only"):
            transport.request("POST", "/api/v1/accounts")
        with pytest.raises(ValueError, match="not allowlisted"):
            transport.request("GET", "/api/v1/orders/abc/cancel")
        with pytest.raises(ValueError, match="GET only"):
            transport.request("POST", "/api/v1/orders")
    assert calls == 0


def test_client_public_surface_is_get_only_history() -> None:
    public_methods = {
        name
        for name, member in inspect.getmembers(TossReadOnlyClient, inspect.isfunction)
        if not name.startswith("_")
    }
    assert public_methods == {"accounts", "holdings", "buying_power", "list_orders"}
    assert "create" not in public_methods
    assert "cancel" not in public_methods
    assert "modify" not in public_methods


def test_429_uses_retry_after_then_succeeds() -> None:
    attempts = 0
    sleeps: list[float] = []

    def handler(_request: httpx.Request) -> httpx.Response:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            return httpx.Response(
                429,
                headers={
                    "Retry-After": "0.25",
                    "X-RateLimit-Limit": "1",
                    "X-RateLimit-Remaining": "0",
                    "X-RateLimit-Reset": "0.25",
                },
                json={"error": {"requestId": "req-1", "code": "rate-limit-exceeded", "message": ""}},
            )
        return httpx.Response(200, json={"result": []})

    client, http, _ = _client(handler, sleeps=sleeps)
    with http:
        assert client.accounts() == ()
    assert attempts == 2
    assert sleeps == [0.25]


def test_401_refreshes_token_once_and_403_is_never_retried() -> None:
    attempts = 0

    def token_expiry_then_success(_request: httpx.Request) -> httpx.Response:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            return httpx.Response(
                401,
                json={"error": {"requestId": "req-2", "code": "expired-token", "message": ""}},
            )
        return httpx.Response(200, json={"result": []})

    client, http, refreshes = _client(token_expiry_then_success)
    with http:
        assert client.accounts() == ()
    assert attempts == 2
    assert refreshes == [False, True]

    forbidden_attempts = 0

    def forbidden(_request: httpx.Request) -> httpx.Response:
        nonlocal forbidden_attempts
        forbidden_attempts += 1
        return httpx.Response(
            403,
            json={"error": {"requestId": "req-3", "code": "edge-blocked", "message": ""}},
        )

    client, http, _ = _client(forbidden)
    with http, pytest.raises(TossApiError) as raised:
        client.accounts()
    assert raised.value.http_status == 403
    assert raised.value.code == "edge-blocked"
    assert forbidden_attempts == 1
    assert "access-token" not in str(raised.value)


def test_token_provider_uses_official_form_contract_caches_and_redacts_secrets() -> None:
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json={
            "access_token": "issued-access-token",
            "token_type": "Bearer",
            "expires_in": 86400,
        })

    http = httpx.Client(transport=httpx.MockTransport(handler))
    provider = TossClientCredentialsTokenProvider(
        http=http, client_id="client-id-secret", client_secret="client-secret-value"
    )
    with http:
        assert provider() == "issued-access-token"
        assert provider() == "issued-access-token"
        assert provider(True) == "issued-access-token"

    assert len(seen) == 2
    assert seen[0].method == "POST" and seen[0].url.path == "/oauth2/token"
    assert seen[0].headers["Content-Type"].startswith("application/x-www-form-urlencoded")
    assert seen[0].content == (
        b"grant_type=client_credentials&client_id=client-id-secret&"
        b"client_secret=client-secret-value"
    )


def test_token_provider_auth_error_contains_no_client_credentials() -> None:
    def handler(_request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            401,
            json={"error": "invalid_client", "error_description": "client-secret-value"},
        )

    http = httpx.Client(transport=httpx.MockTransport(handler))
    provider = TossClientCredentialsTokenProvider(
        http=http, client_id="client-id-secret", client_secret="client-secret-value"
    )
    with http, pytest.raises(TossAuthError) as raised:
        provider()
    message = str(raised.value)
    assert raised.value.error == "invalid_client"
    assert "client-id-secret" not in message
    assert "client-secret-value" not in message


def test_dynamic_rate_limit_headers_override_documented_group_default() -> None:
    now = 100.0
    sleeps: list[float] = []

    def clock() -> float:
        return now

    def sleep(seconds: float) -> None:
        nonlocal now
        sleeps.append(seconds)
        now += seconds

    def handler(_request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, headers={
            "X-RateLimit-Limit": "4",
            "X-RateLimit-Remaining": "0",
            "X-RateLimit-Reset": "0.75",
        }, json={"result": []})

    http = httpx.Client(transport=httpx.MockTransport(handler))
    transport = TossReadOnlyTransport(
        http=http, token_provider=lambda _force=False: "token",
        clock=clock, sleep_fn=sleep,
    )
    with http:
        transport.request("GET", "/api/v1/accounts")
        transport.request("GET", "/api/v1/accounts")
    assert sleeps == [0.75]


def test_network_timeout_is_bounded_and_retried_for_get() -> None:
    attempts = 0
    sleeps: list[float] = []

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal attempts
        attempts += 1
        if attempts == 1:
            raise httpx.ReadTimeout("timeout", request=request)
        return httpx.Response(200, json={"result": []})

    client, http, _ = _client(handler, sleeps=sleeps)
    with http:
        assert client.accounts() == ()
    assert attempts == 2
    assert sleeps == [1]
