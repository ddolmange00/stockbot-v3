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

from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.config import KisConfig
from stockbot.shared.kis.rate_limiter import KisRateLimiter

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
# V2 (data/brokers/kis.py:_is_rate_limit_response) matched the per-second throttle by the
# human-readable msg1/msg TEXT as well as the code — KIS has surfaced it both ways. Mirrored
# so a text-signalled throttle whose msg_cd is absent/other still trips the process-wide BRAKE
# (note_rate_limited). The documented EGW00201 message is "초당 거래건수 초과"; we use the
# specific phrase "거래건수 초과" rather than V2's bare "거래건수" (Codex review) so an unrelated
# reject that merely mentions a transaction count cannot false-trip the brake — the real throttle
# is still fully covered (초당 / EGW00201 / HTTP 429). English phrases are stored lowercase
# (matched against a .lower()ed message); Korean is unaffected by lowercasing. Detection only
# WIDENS the brake — never the retry/raise control flow.
_RATE_LIMIT_MSG_SUBSTRINGS = ("초당", "거래건수 초과", "rate limit", "too many requests")


class KisApiError(Exception):
    """A KIS call failed. Carries only rt_cd/msg_cd/http — never token or secret."""

    def __init__(self, message: str, *, rt_cd: str | None = None,
                 msg_cd: str | None = None, http_status: int | None = None) -> None:
        super().__init__(message)
        self.rt_cd = rt_cd
        self.msg_cd = msg_cd
        self.http_status = http_status


def _safe_json(resp: httpx.Response) -> dict | None:
    """Parse the response body as a JSON object, or None (non-JSON / non-dict).

    Never raises and never logs the body (may echo secrets) — a malformed body is
    just "no parseable envelope", not a crash.
    """
    try:
        data = resp.json()
    except ValueError:
        return None
    return data if isinstance(data, dict) else None


def _is_rate_limited(http_status: int, payload: dict | None) -> bool:
    """True when a KIS response signals the per-second request throttle.

    Mirrors V2's detection (data/brokers/kis.py:_is_rate_limit_response): the EGW00201
    code OR a throttle phrase in the msg1/msg text. ALSO treats a raw HTTP 429 as a
    throttle so a NON-envelope body (an intermediary proxy/CDN 429 with no parseable
    rt_cd/msg_cd — _safe_json -> None) still trips the BRAKE instead of a no-op
    (deep-review #1). This widens ONLY the process-wide cooldown (note_rate_limited),
    never the retry/raise control flow: orders still raise on the first throttle and
    never re-POST. A false positive (some unrelated 429) is harmless — it only adds a
    brief process cooldown; the call still raises its KisApiError.
    """
    if http_status == 429:
        return True
    if not isinstance(payload, dict):
        return False
    if payload.get("msg_cd") in _RATE_LIMIT_CODES:
        return True
    msg_l = str(payload.get("msg1") or payload.get("msg") or "").lower()
    return any(sub in msg_l for sub in _RATE_LIMIT_MSG_SUBSTRINGS)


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
                # No per-request timeout override: the injected httpx.Client already carries the
                # request timeout (live_boot builds it with timeout=15.0s; the quote feed with its
                # own _HTTP_TIMEOUT_SEC), so every attempt here inherits a bounded connect/read/write
                # deadline. A hang therefore raises httpx.TimeoutException -> KisApiError on the order
                # path (retry_on_transport_error=False -> reconcile, never re-POST).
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
                if not isinstance(payload, dict):
                    # A 200 whose body is a JSON array/scalar (not the KIS envelope object) would
                    # otherwise AttributeError on payload.get below — NOT a KisApiError, so it would
                    # ESCAPE the order submit wrappers' (KisApiError, KisAuthError) guard AFTER durable
                    # state is written and crash the loop (Codex order-path #5-adjacent). Convert it to
                    # a KisApiError so the malformed-200 case converges on the SAME graceful UNKNOWN +
                    # reconcile contract as a non-JSON body (symmetric with the non-200 _safe_json path).
                    raise KisApiError("response JSON was not an object", http_status=200)
                rt_cd = payload.get("rt_cd")
                if rt_cd == "0":
                    return payload
                msg_cd = payload.get("msg_cd")
                if self._rate_limiter is not None and _is_rate_limited(200, payload):
                    self._rate_limiter.note_rate_limited()  # brake the whole process (code OR text)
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
                payload = _safe_json(resp)
                rt_cd = payload.get("rt_cd") if payload is not None else None
                msg_cd = payload.get("msg_cd") if payload is not None else None
                if self._rate_limiter is not None and _is_rate_limited(resp.status_code, payload):
                    # brake the whole process (code OR text OR raw 429 with no envelope, #1)
                    self._rate_limiter.note_rate_limited()
                retryable = (
                    (msg_cd in _RATE_LIMIT_CODES and retry_on_rate_limit)
                    or msg_cd in _TOKEN_EXPIRED_CODES
                    # KIS 게이트웨이 간헐 5xx(실측 2026-07-20: http 500 msg_cd=EGW00215 가 장중
                    # 분당 1~4회 산발 → 재시도 없이 즉시 raise 되어 관찰 패스 전체가 죽고 3연속
                    # 시 운영자 경보까지 발화). 서버측 일시 장애는 backoff 후 재시도가 정답 —
                    # 단 **읽기 전용**(retry_on_transport_error 게이트): 주문은 5xx 도 완료 여부가
                    # 모호하므로(transport error 와 동급) 즉시 raise → UNKNOWN + reconcile 계약 유지
                    # (kis_order_client 3경로 전부 False 전달 확인).
                    or (resp.status_code >= 500 and retry_on_transport_error)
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
