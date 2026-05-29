"""KIS authenticated request transport (Phase 5D-2 refactor).

The shared HTTP core used by BOTH the read-only client and the order client:
  - attach Bearer token (force-refresh on KIS token-expiry codes) + appkey/appsecret/tr_id
  - normalize the KIS envelope: success is rt_cd == "0"; anything else raises
    KisApiError carrying only the diagnostic codes (rt_cd/msg_cd/http), never secrets
  - bounded retry on KIS rate-limit / token-expiry with exponential backoff (sleep injected)

Extracted from kis_client so the order path reuses the exact same battle-tested
retry/normalization without the read-only client growing an order method. The
transport itself is method-agnostic (GET with params, POST with a json body); it
does NOT know "read" vs "order" — the gating that decides whether an order may be
sent lives in KisOrderClient, above this layer.
"""
from __future__ import annotations

import time
from collections.abc import Callable

import httpx

from v3_trader.execution.kis_auth import KisTokenManager
from v3_trader.execution.kis_config import KisConfig

# KIS msg_cd families (from KIS docs / V2 broker error handling).
_TOKEN_EXPIRED_CODES = frozenset({"EGW00121", "EGW00123"})
_RATE_LIMIT_CODES = frozenset({"EGW00201", "EGW00133"})


class KisApiError(Exception):
    """A KIS call failed. Carries only rt_cd/msg_cd/http — never token or secret."""

    def __init__(self, message: str, *, rt_cd: str | None = None,
                 msg_cd: str | None = None, http_status: int | None = None) -> None:
        super().__init__(message)
        self.rt_cd = rt_cd
        self.msg_cd = msg_cd
        self.http_status = http_status


def _safe_codes(resp: httpx.Response) -> tuple[str | None, str | None]:
    try:
        data = resp.json()
    except ValueError:
        return None, None
    if not isinstance(data, dict):
        return None, None
    return data.get("rt_cd"), data.get("msg_cd")


class KisTransport:
    """Authenticated KIS request executor (GET/POST) with bounded retry."""

    def __init__(
        self,
        config: KisConfig,
        token_manager: KisTokenManager,
        http: httpx.Client,
        *,
        sleep_fn: Callable[[float], None] = time.sleep,
        max_retries: int = 2,
        backoff_base_sec: float = 0.5,
    ) -> None:
        self._config = config
        self._tokens = token_manager
        self._http = http
        self._sleep = sleep_fn
        self._max_retries = max_retries
        self._backoff = backoff_base_sec

    @property
    def config(self) -> KisConfig:
        return self._config

    def _headers(self, tr_id: str) -> dict[str, str]:
        return {
            "authorization": f"Bearer {self._tokens.token()}",
            "appkey": self._config.app_key,
            "appsecret": self._config.app_secret,
            "tr_id": tr_id,
            "custtype": "P",
            "content-type": "application/json; charset=utf-8",
        }

    def request(
        self,
        method: str,
        path: str,
        *,
        tr_id: str,
        params: dict[str, str] | None = None,
        json_body: dict[str, str] | None = None,
        retry_on_transport_error: bool = True,
    ) -> dict:
        """Execute one authenticated KIS call, returning the envelope on rt_cd==0.

        retry_on_transport_error: safe to retry for idempotent reads, but MUST be
        False for state-changing orders. A transport error (timeout/reset) on an
        order POST is AMBIGUOUS — the order may have reached the broker — so
        retrying could double-submit. State-changing callers pass False; the
        error is raised immediately and the caller reconciles against broker truth
        rather than blindly re-sending. (rt_cd rejections like rate-limit/token-
        expiry are explicit non-executions and are still retried safely.)
        """
        url = f"{self._config.base_url}{path}"
        last_err: KisApiError | None = None

        for attempt in range(self._max_retries + 1):
            force_token = False
            try:
                resp = self._http.request(
                    method, url, headers=self._headers(tr_id),
                    params=params, json=json_body,
                )
            except httpx.HTTPError as exc:
                err = KisApiError(f"transport error: {type(exc).__name__}")
                if not retry_on_transport_error:
                    raise err from exc  # ambiguous for orders -> reconcile, never retry
                last_err = err
                self._maybe_backoff(attempt)
                continue

            if resp.status_code == 200:
                try:
                    payload = resp.json()
                except ValueError as exc:
                    raise KisApiError("response was not JSON", http_status=200) from exc
                rt_cd = payload.get("rt_cd")
                if rt_cd == "0":
                    return payload
                msg_cd = payload.get("msg_cd")
                if msg_cd in _TOKEN_EXPIRED_CODES and attempt < self._max_retries:
                    force_token = True
                elif msg_cd in _RATE_LIMIT_CODES and attempt < self._max_retries:
                    pass  # fall through to backoff
                else:
                    raise KisApiError(
                        f"KIS rt_cd={rt_cd} msg_cd={msg_cd}", rt_cd=rt_cd, msg_cd=msg_cd
                    )
                last_err = KisApiError(
                    f"KIS rt_cd={rt_cd} msg_cd={msg_cd}", rt_cd=rt_cd, msg_cd=msg_cd
                )
            else:
                rt_cd, msg_cd = _safe_codes(resp)
                retryable = (
                    msg_cd in _RATE_LIMIT_CODES or msg_cd in _TOKEN_EXPIRED_CODES
                )
                if not (retryable and attempt < self._max_retries):
                    raise KisApiError(
                        f"KIS http {resp.status_code} msg_cd={msg_cd}",
                        rt_cd=rt_cd, msg_cd=msg_cd, http_status=resp.status_code,
                    )
                force_token = msg_cd in _TOKEN_EXPIRED_CODES
                last_err = KisApiError(
                    f"KIS http {resp.status_code} msg_cd={msg_cd}",
                    rt_cd=rt_cd, msg_cd=msg_cd, http_status=resp.status_code,
                )

            if force_token:
                self._tokens.token(force=True)
            self._maybe_backoff(attempt)

        raise last_err or KisApiError("request failed after retries")

    def _maybe_backoff(self, attempt: int) -> None:
        self._sleep(self._backoff * (2 ** attempt))
