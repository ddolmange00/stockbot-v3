"""Live KIS quote feed for the v3_discord scanner (SCAN-6).

v3_discord cannot import v3_trader, so it builds its OWN read-only KIS quote stack
from the shared `engine/shared/kis` primitives + an account-less `KisQuoteOnlyConfig`
(the account-less `KisQuoteOnlyConfig` has no account field → balance/order is
structurally impossible here; only `query()` is exercised, never the balance methods).

`fetch_intraday_minute_bars` binds the SAME common paginator the trader uses
(`trade.observe.market_data.kis_minute_records.fetch_minute_bars`) to this quote client,
defaulting to **market_div='UN'** — the unified KRX+NXT quote confirmed live on
2026-06-04 (docs/kis_nxt_probe_20260604.md): UN acml_vol == KRX + NXT, all three
TRs accept UN, existing parsers unchanged. The trader order path stays on 'J'.

LIVE gate: `build_quote_client` fails loud (KisConfigError) when the discord env
has no KIS credentials — it never returns a half-built client (원칙 D, no dangling).
"""
from __future__ import annotations

import logging

import httpx

from trade.observe.market_data.kis_minute_records import (
    MINUTE_CHART_PATH,
    MinuteBar,
    build_minute_chart_params,
    fetch_minute_bars,
)
from trade.shared.kis.auth import KisTokenManager, token_cache_path
from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.kis.config import from_quote_settings, from_trader_quote_settings
from trade.shared.kis.rate_limiter import KisRateLimiter, parse_calls_per_sec
from trade.shared.paths import DATA_STATE_DIR
from trade.shared.utils.env_loader import Settings

logger = logging.getLogger(__name__)

# Unified KRX+NXT quote (SCAN-5 probe 2026-06-04). 'J'=KRX-only, 'NX'=NXT-only.
_DEFAULT_MARKET_DIV = "UN"
_HTTP_TIMEOUT_SEC = 15.0


def build_quote_client(
    settings: Settings, *, http: httpx.Client | None = None, probe_auth: bool = False
) -> KisReadOnlyClient:
    """Build an account-less read-only KIS quote client. Fail-closed.

    Credential resolution (S7-W3 — the scan runs in the TRADE runner process whose env carries
    the account-bearing main key, which ``from_quote_settings`` structurally refuses):
    1. ``KIS_QUOTE_*`` namespace first (``from_trader_quote_settings`` — the SAME account-less
       quote-split credential the trade tick uses, P2-6). Configured → scans and the tick share
       ONE quote credential source; half-configured → fail-loud (builder contract).
    2. Fallback ``from_quote_settings`` (paper-only main key, refuses KIS_ACCOUNT_NO) — only
       account-less envs reach a working client here; an account-bearing env without the
       ``KIS_QUOTE_*`` split raises KisConfigError loudly (operator adds the quote key).

    The token manager shares an on-disk cache (P2-3) keyed by env+key with the trader's
    observe/order processes: the same app key reuses ONE issuance (cuts EGW00133 issuance
    contention); a different key degrades safely to per-process issuance. The client
    also carries the per-process KIS call throttle/counter (P2-4, cap opt-in via
    KIS_CALLS_PER_SEC).

    ``probe_auth``: when True, eagerly issue the access token HERE (at assembly) so a
    TOTAL auth failure — keys present but token issuance fails (expired/invalid app key,
    KIS auth outage) — raises KisAuthError loudly instead of letting every later per-symbol
    fetch fail-soft into an empty, misleadingly "scanned" file. The issued token is cached
    in-memory on the SAME token_manager held by the returned client, so the scan reuses it;
    a transient failure AFTER a successful probe still fail-softs per symbol. Default False
    keeps the client lazy (no network at assembly) for callers that don't need the gate.
    """
    config = from_trader_quote_settings(settings)  # KIS_QUOTE_* split first (account-less)
    if config is None:
        config = from_quote_settings(settings)  # fallback: paper-only main key, no account
    client = http if http is not None else httpx.Client(timeout=_HTTP_TIMEOUT_SEC)
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, client, cache_path=token_cache)
    if probe_auth:
        token_manager.token()  # raises KisAuthError on total auth failure (캡처 금지)
    rate_limiter = KisRateLimiter(
        max_calls_per_sec=parse_calls_per_sec(settings.get("KIS_CALLS_PER_SEC"))
    )
    return KisReadOnlyClient(config, token_manager, client, rate_limiter=rate_limiter)


def fetch_intraday_minute_bars(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    anchor_hhmmss: str,
    stop_at_hhmmss: str | None = None,
    max_pages: int = 14,
    market_div: str = _DEFAULT_MARKET_DIV,
    market: str = "KR",
) -> list[MinuteBar]:
    """Fetch chronological, deduped 1-minute bars for ``symbol`` (default UN = KRX+NXT).

    Pages FID_INPUT_HOUR_1 back 30 bars/call from ``anchor_hhmmss`` until
    ``stop_at_hhmmss`` (HHMMSS floor), an empty page, or ``max_pages``. A hard KIS
    error propagates (no silently-truncated series — a recent-end gap would corrupt
    intraday window maxima). ``market`` selects the parse calendar/tz (KR=KST);
    ``market_div`` is the KIS venue code (UN unified / J KRX / NX NXT), orthogonal.
    """
    tr_id = client.config.tr_ids.minute_chart

    def _fetch_page(anchor: str) -> dict:
        return client.query(
            tr_id=tr_id,
            path=MINUTE_CHART_PATH,
            params=build_minute_chart_params(symbol, anchor, market_div=market_div),
        )

    return fetch_minute_bars(
        _fetch_page,
        anchor_hhmmss=anchor_hhmmss,
        stop_at_hhmmss=stop_at_hhmmss,
        max_pages=max_pages,
        market=market,
    )


__all__ = ["build_quote_client", "fetch_intraday_minute_bars"]
