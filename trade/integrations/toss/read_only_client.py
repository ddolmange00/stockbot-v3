"""Strictly allowlisted Toss Securities account/holdings GET client.

Token acquisition is deliberately injected.  This module neither reads process
environment variables nor exposes any order endpoint.
"""
from __future__ import annotations

import time
from collections.abc import Callable
from threading import Lock
from typing import Any

import httpx

from trade.shared.contracts.external_broker_snapshot import (
    TossAccount,
    TossHoldingsOverview,
)

_BASE_URL = "https://openapi.tossinvest.com"
_ACCOUNTS_PATH = "/api/v1/accounts"
_HOLDINGS_PATH = "/api/v1/holdings"
_ALLOWED_PATHS = frozenset({_ACCOUNTS_PATH, _HOLDINGS_PATH})
_DOCUMENTED_INTERVAL_SECONDS = {_ACCOUNTS_PATH: 1.0, _HOLDINGS_PATH: 0.2}


class TossAuthError(Exception):
    """Redacted OAuth failure; description and credentials are never retained."""

    def __init__(self, *, http_status: int, error: str | None) -> None:
        super().__init__(
            f"Toss OAuth failed: http={http_status} error={error or 'UNKNOWN'}"
        )
        self.http_status = http_status
        self.error = error


class TossClientCredentialsTokenProvider:
    """In-memory OAuth2 client-credentials cache for the isolated sync process."""

    def __init__(
        self,
        *,
        http: httpx.Client,
        client_id: str,
        client_secret: str,
        base_url: str = _BASE_URL,
        clock: Callable[[], float] = time.monotonic,
        sleep_fn: Callable[[float], None] = time.sleep,
        max_retries: int = 2,
        expiry_skew_seconds: float = 30.0,
        request_observer: Callable[[str, str], None] | None = None,
    ) -> None:
        if not client_id or not client_secret:
            raise ValueError("Toss client credentials must be non-empty")
        self._http = http
        self._client_id = client_id
        self._client_secret = client_secret
        self._base_url = base_url.rstrip("/")
        self._clock = clock
        self._sleep = sleep_fn
        self._max_retries = max_retries
        self._expiry_skew = expiry_skew_seconds
        self._token: str | None = None
        self._expires_at = 0.0
        self._lock = Lock()
        self._request_observer = request_observer

    def __call__(self, force_refresh: bool = False) -> str:
        with self._lock:
            now = self._clock()
            if not force_refresh and self._token is not None and now < self._expires_at:
                return self._token
            for attempt in range(self._max_retries + 1):
                if self._request_observer is not None:
                    self._request_observer("POST", "/oauth2/token")
                response = self._http.post(
                    f"{self._base_url}/oauth2/token",
                    data={
                        "grant_type": "client_credentials",
                        "client_id": self._client_id,
                        "client_secret": self._client_secret,
                    },
                )
                if response.status_code == 200:
                    try:
                        payload = response.json()
                    except ValueError as exc:
                        raise TossAuthError(
                            http_status=200, error="malformed-response"
                        ) from exc
                    token = payload.get("access_token") if isinstance(payload, dict) else None
                    token_type = payload.get("token_type") if isinstance(payload, dict) else None
                    expires_in = payload.get("expires_in") if isinstance(payload, dict) else None
                    if (
                        not isinstance(token, str)
                        or not token
                        or token_type != "Bearer"
                        or isinstance(expires_in, bool)
                        or not isinstance(expires_in, int)
                        or expires_in <= 0
                    ):
                        raise TossAuthError(http_status=200, error="malformed-response")
                    self._token = token
                    self._expires_at = self._clock() + max(
                        0.0, float(expires_in) - self._expiry_skew
                    )
                    return token
                if response.status_code == 429 and attempt < self._max_retries:
                    try:
                        retry_after = max(
                            0.0, float(response.headers.get("Retry-After", ""))
                        )
                    except ValueError:
                        retry_after = float(2**attempt)
                    self._sleep(min(retry_after, 30.0))
                    continue
                error = None
                try:
                    payload = response.json()
                    if isinstance(payload, dict) and isinstance(payload.get("error"), str):
                        error = payload["error"]
                except ValueError:
                    pass
                raise TossAuthError(http_status=response.status_code, error=error)
        raise RuntimeError("unreachable Toss OAuth retry state")


class TossApiError(Exception):
    """Redacted Toss diagnostic; response bodies and credentials are never retained."""

    def __init__(
        self,
        *,
        http_status: int,
        code: str | None,
        request_id: str | None,
    ) -> None:
        super().__init__(
            f"Toss API failed: http={http_status} code={code or 'UNKNOWN'} "
            f"request_id={request_id or 'UNKNOWN'}"
        )
        self.http_status = http_status
        self.code = code
        self.request_id = request_id


def _error_fields(response: httpx.Response) -> tuple[str | None, str | None]:
    try:
        payload = response.json()
    except ValueError:
        return None, response.headers.get("X-Request-Id")
    if not isinstance(payload, dict) or not isinstance(payload.get("error"), dict):
        return None, response.headers.get("X-Request-Id")
    error = payload["error"]
    code = error.get("code") if isinstance(error.get("code"), str) else None
    request_id = (
        error.get("requestId") if isinstance(error.get("requestId"), str) else None
    )
    return code, request_id or response.headers.get("X-Request-Id")


class TossReadOnlyTransport:
    """HTTP boundary that rejects mutations and non-account paths before I/O."""

    def __init__(
        self,
        *,
        http: httpx.Client,
        token_provider: Callable[[bool], str],
        base_url: str = _BASE_URL,
        sleep_fn: Callable[[float], None] = time.sleep,
        clock: Callable[[], float] = time.monotonic,
        max_retries: int = 2,
        max_retry_after_seconds: float = 30.0,
        request_observer: Callable[[str, str], None] | None = None,
        rate_limit_observer: Callable[[str, dict[str, str]], None] | None = None,
    ) -> None:
        self._http = http
        self._token_provider = token_provider
        self._base_url = base_url.rstrip("/")
        self._sleep = sleep_fn
        self._clock = clock
        self._max_retries = max_retries
        self._max_retry_after = max_retry_after_seconds
        self._next_allowed_at: dict[str, float] = {}
        self._request_observer = request_observer
        self._rate_limit_observer = rate_limit_observer

    def _throttle(self, path: str) -> None:
        wait = self._next_allowed_at.get(path, 0.0) - self._clock()
        if wait > 0:
            self._sleep(wait)

    def _note_attempt(self, path: str) -> None:
        self._next_allowed_at[path] = self._clock() + _DOCUMENTED_INTERVAL_SECONDS[path]

    def _note_rate_headers(self, path: str, response: httpx.Response) -> None:
        rate_headers = {
            name: response.headers[name]
            for name in (
                "X-RateLimit-Limit", "X-RateLimit-Remaining", "X-RateLimit-Reset",
                "Retry-After",
            )
            if name in response.headers
        }
        if self._rate_limit_observer is not None and rate_headers:
            self._rate_limit_observer(path, rate_headers)
        try:
            limit = float(response.headers.get("X-RateLimit-Limit", ""))
        except ValueError:
            limit = 0.0
        interval = 1.0 / limit if limit > 0 else _DOCUMENTED_INTERVAL_SECONDS[path]
        delay = interval
        try:
            remaining = int(response.headers.get("X-RateLimit-Remaining", ""))
            reset = float(response.headers.get("X-RateLimit-Reset", ""))
        except ValueError:
            remaining = -1
            reset = 0.0
        if remaining == 0 and reset >= 0:
            delay = max(delay, reset)
        self._next_allowed_at[path] = self._clock() + min(delay, self._max_retry_after)

    def request(
        self,
        method: str,
        path: str,
        *,
        account_seq: int | None = None,
        params: dict[str, str] | None = None,
    ) -> dict[str, Any]:
        normalized_method = method.upper()
        if normalized_method != "GET":
            raise ValueError("Toss read-only transport is GET only")
        if path not in _ALLOWED_PATHS:
            raise ValueError(f"Toss path is not allowlisted: {path}")
        if path == _HOLDINGS_PATH and (
            isinstance(account_seq, bool) or not isinstance(account_seq, int)
        ):
            raise ValueError("holdings requires integer account_seq")
        if path == _ACCOUNTS_PATH and account_seq is not None:
            raise ValueError("accounts must not send X-Tossinvest-Account")

        self._throttle(path)
        force_refresh = False
        for attempt in range(self._max_retries + 1):
            token = self._token_provider(force_refresh)
            if not isinstance(token, str) or not token:
                raise ValueError("token_provider returned an empty token")
            headers = {"Authorization": f"Bearer {token}"}
            if account_seq is not None:
                headers["X-Tossinvest-Account"] = str(account_seq)
            try:
                self._note_attempt(path)
                if self._request_observer is not None:
                    self._request_observer("GET", path)
                response = self._http.get(
                    f"{self._base_url}{path}", headers=headers, params=params
                )
            except (httpx.TimeoutException, httpx.NetworkError):
                if attempt >= self._max_retries:
                    raise
                self._sleep(min(2**attempt, self._max_retry_after))
                force_refresh = False
                continue

            self._note_rate_headers(path, response)

            if response.status_code == 200:
                payload = response.json()
                if not isinstance(payload, dict):
                    raise TossApiError(http_status=200, code="malformed-response", request_id=None)
                return payload

            code, request_id = _error_fields(response)
            if response.status_code == 401 and code == "expired-token" and not force_refresh:
                force_refresh = True
                continue
            if response.status_code == 429 and attempt < self._max_retries:
                try:
                    retry_after = float(response.headers.get("Retry-After", ""))
                except ValueError:
                    retry_after = float(2**attempt)
                if retry_after < 0:
                    retry_after = 0.0
                self._sleep(min(retry_after, self._max_retry_after))
                force_refresh = False
                continue
            raise TossApiError(
                http_status=response.status_code, code=code, request_id=request_id
            )

        raise RuntimeError("unreachable Toss retry state")


class TossReadOnlyClient:
    """Typed public interface for the only two authorized account reads."""

    def __init__(
        self,
        *,
        http: httpx.Client,
        token_provider: Callable[[bool], str],
        sleep_fn: Callable[[float], None] = time.sleep,
        max_retries: int = 2,
        request_observer: Callable[[str, str], None] | None = None,
        rate_limit_observer: Callable[[str, dict[str, str]], None] | None = None,
    ) -> None:
        self._transport = TossReadOnlyTransport(
            http=http,
            token_provider=token_provider,
            sleep_fn=sleep_fn,
            max_retries=max_retries,
            request_observer=request_observer,
            rate_limit_observer=rate_limit_observer,
        )

    def accounts(self) -> tuple[TossAccount, ...]:
        return TossAccount.parse_many(self._transport.request("GET", _ACCOUNTS_PATH))

    def holdings(self, account_seq: int) -> TossHoldingsOverview:
        payload = self._transport.request(
            "GET", _HOLDINGS_PATH, account_seq=account_seq
        )
        return TossHoldingsOverview.from_api_response(payload)
