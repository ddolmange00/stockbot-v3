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

from common.kis.auth import KisTokenManager
from common.kis.config import KisConfig
from common.kis.rate_limiter import KisRateLimiter

# KIS msg_cd families (from KIS docs / V2 broker error handling).
_TOKEN_EXPIRED_CODES = frozenset({"EGW00121", "EGW00123"})
# EGW00201 = "초당 거래건수 초과" (per-second request throttle) — a pre-acceptance
# gateway reject. The V2 broker adapter treated ONLY this code as a retryable
# data-path rate-limit (data/brokers/kis.py:_is_rate_limit_response). EGW00133 is
# the TOKEN-ISSUANCE 1/min limit (auth.py:6) returned by /oauth2/tokenP, NOT by a
# data/order call, so it does not belong in this data-path set — it was a dead
# match here and is removed for semantic correctness (the token-issuance cooldown
# in auth.py is what actually handles EGW00133).
_RATE_LIMIT_CODES = frozenset({"EGW00201"})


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
        rate_limiter: KisRateLimiter | None = None,
    ) -> None:
        self._config = config
        self._tokens = token_manager
        self._http = http
        self._sleep = sleep_fn
        self._max_retries = max_retries
        self._backoff = backoff_base_sec
        # Per-process KIS call throttle (P2-4). None = no throttle/counter (legacy
        # callers + tests). Shared across this process's read + order transports so
        # the single-app-key budget is honoured. acquire() before every HTTP attempt;
        # note_rate_limited() on a KIS rate-limit code to brake the whole process.
        self._rate_limiter = rate_limiter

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
        retry_on_rate_limit: bool = True,
    ) -> dict:
        """Execute one authenticated KIS call, returning the envelope on rt_cd==0.

        retry_on_transport_error: safe to retry for idempotent reads, but MUST be
        False for state-changing orders. A transport error (timeout/reset) on an
        order POST is AMBIGUOUS — the order may have reached the broker — so
        retrying could double-submit. State-changing callers pass False; the
        error is raised immediately and the caller reconciles against broker truth
        rather than blindly re-sending.

        retry_on_rate_limit: whether an rt_cd rate-limit rejection (EGW00201) is
        retried in-place. True (default) for idempotent reads. State-changing ORDER
        callers pass False: EGW00201 is "초당 거래건수 초과" — almost certainly a
        pre-acceptance throttle, but KIS gives NO documented guarantee it can never
        be returned AFTER an order was accepted at the broker, and the order body
        carries no client idempotency key, so a re-POST that crossed that line would
        be a silent double-submit. The order path therefore raises on the FIRST
        rate-limit (the caller marks the order UNKNOWN + BLOCKING and lets reconcile
        resolve it against broker truth) instead of re-sending. The process-wide
        rate-limiter brake (note_rate_limited) still fires regardless, and
        token-expiry refresh+retry stays ON for orders — an auth-time reject is
        structurally pre-acceptance, so a re-POST after refresh is safe.
        """
        url = f"{self._config.base_url}{path}"
        last_err: KisApiError | None = None

        for attempt in range(self._max_retries + 1):
            force_token = False
            # Build headers (which issues/refreshes the token via auth.py's own POST)
            # BEFORE the throttle: the token call is NOT routed through the limiter, so
            # the cooldown must not delay it, and a token-issuance failure must not be
            # counted as a data call. acquire() then throttles + counts only the actual
            # data/order request, on EVERY attempt (a retry honours the brake set below).
            headers = self._headers(tr_id)
            if self._rate_limiter is not None:
                self._rate_limiter.acquire()
            try:
                resp = self._http.request(
                    method, url, headers=headers,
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
                if msg_cd in _RATE_LIMIT_CODES and self._rate_limiter is not None:
                    self._rate_limiter.note_rate_limited()  # brake the whole process
                if msg_cd in _TOKEN_EXPIRED_CODES and attempt < self._max_retries:
                    force_token = True
                elif (
                    msg_cd in _RATE_LIMIT_CODES
                    and retry_on_rate_limit
                    and attempt < self._max_retries
                ):
                    pass  # fall through to backoff (reads only; orders pass False -> raise)
                else:
                    raise KisApiError(
                        f"KIS rt_cd={rt_cd} msg_cd={msg_cd}", rt_cd=rt_cd, msg_cd=msg_cd
                    )
                last_err = KisApiError(
                    f"KIS rt_cd={rt_cd} msg_cd={msg_cd}", rt_cd=rt_cd, msg_cd=msg_cd
                )
            else:
                rt_cd, msg_cd = _safe_codes(resp)
                if msg_cd in _RATE_LIMIT_CODES and self._rate_limiter is not None:
                    self._rate_limiter.note_rate_limited()  # brake the whole process
                retryable = (
                    (msg_cd in _RATE_LIMIT_CODES and retry_on_rate_limit)
                    or msg_cd in _TOKEN_EXPIRED_CODES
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
