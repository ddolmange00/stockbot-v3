"""KIS overseas (US) read-only quote feed — U2 data layer.

Mirrors the KR ``trade/observe/providers/kis_quote_feed.build_quote_client`` assembly using
ONLY ``trade.shared`` primitives — ``us_trade`` must not import KR core layers
(``tests/unit/test_us_layer_boundary.py``), so the builder is re-assembled here, not imported.

TR ids, paths, request params and response field names are VERBATIM from the official
``koreainvestment/open-trading-api`` samples (``us_flow/observe/research.md §2``):

  - price   HHDFS00000300  output: rsym zdiv base pvol last sign diff rate tvol tamt ordy
  - daily   HHDFS76240000  output2 (NEWEST-FIRST): xymd open high low clos tvol tamt ...
  - minute  HHDFS76950200  output2: xymd xhms (exchange-local=ET) kymd khms open high low
                           last evol eamt — this module adopts xymd/xhms (the US system is
                           ET-anchored; V2 used kymd/khms because its clock was KST)

EXCD uses the QUOTATIONS-side exchange codes ``NAS/NYS/AMS`` — the ``NASD/NYSE/AMEX`` family
is the ORDER-side convention (V2 mixed them; worked, but non-canonical — do not copy).

Multi-day minute-bar pagination via the KEYB cursor is deliberately NOT implemented: the
official samples demonstrate single-call usage only and the cursor semantics (which time
axis, boundary inclusivity) are unprobed — research §4 P-U2-1, owned by U3. ``keyb`` is
exposed as a pass-through so the probe can drive it without an API change.
"""
from __future__ import annotations

import logging
from dataclasses import dataclass

import httpx
from trade.shared.contracts.daily_bar import DailyBar
from trade.shared.kis.auth import KisTokenManager, token_cache_path
from trade.shared.kis.client import KisReadOnlyClient
from trade.shared.kis.config import from_quote_settings, from_trader_quote_settings
from trade.shared.kis.rate_limiter import KisRateLimiter, parse_calls_per_sec
from trade.shared.kis.transport import KisApiError
from trade.shared.paths import DATA_STATE_DIR
from trade.shared.utils.env_loader import Settings

logger = logging.getLogger(__name__)

US_PRICE_TR_ID = "HHDFS00000300"
US_PRICE_PATH = "/uapi/overseas-price/v1/quotations/price"
US_DAILY_TR_ID = "HHDFS76240000"
US_DAILY_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
US_MINUTE_TR_ID = "HHDFS76950200"
US_MINUTE_PATH = "/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice"

# Quotations-side exchange codes, tried in V2's observed liquidity order (NASD→NYSE→AMEX
# there — same priority, canonical codes here).
US_EXCHANGE_CODES: tuple[str, ...] = ("NAS", "NYS", "AMS")

_HTTP_TIMEOUT_SEC = 15.0


def build_us_quote_client(
    settings: Settings, *, http: httpx.Client | None = None, probe_auth: bool = False
) -> KisReadOnlyClient:
    """Build an account-less read-only KIS client for overseas quotes. Fail-closed.

    Same credential resolution as the KR builder (KIS_QUOTE_* split first, paper-only main
    key fallback) — KIS overseas quotes ride the SAME appkey as domestic (probe ③,
    us_flow/research.md §7-1), so there is no US-specific credential namespace. The token
    cache stays under the KR ``DATA_STATE_DIR`` root ON PURPOSE: the cache is keyed by
    env+appkey and one shared file means the KR and US processes reuse ONE token issuance
    (splitting the cache per market would re-introduce EGW00133 issuance contention).
    """
    config = from_trader_quote_settings(settings)  # KIS_QUOTE_* split first (account-less)
    if config is None:
        config = from_quote_settings(settings)  # fallback: paper-only main key, no account
    client = http if http is not None else httpx.Client(timeout=_HTTP_TIMEOUT_SEC)
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, client, cache_path=token_cache)
    if probe_auth:
        token_manager.token()  # raises KisAuthError on total auth failure
    rate_limiter = KisRateLimiter(
        max_calls_per_sec=parse_calls_per_sec(settings.get("KIS_CALLS_PER_SEC"))
    )
    return KisReadOnlyClient(config, token_manager, client, rate_limiter=rate_limiter)


# ── current price (HHDFS00000300) ────────────────────────────────────────────────────────


@dataclass(frozen=True)
class UsQuote:
    """One HHDFS00000300 snapshot. ``last`` is the current (or last-close, off-session) price."""

    symbol: str
    excd: str        # quotations exchange code the quote resolved on (NAS/NYS/AMS)
    last: float
    base: float      # previous close
    diff: float
    rate: float      # change %
    tvol: float
    tamt: float
    zdiv: int | None  # decimal places (display hint)
    ordy: str        # 매수가능여부 flag, verbatim


def _f(raw: object) -> float | None:
    try:
        return float(str(raw))
    except (TypeError, ValueError):
        return None


def parse_us_quote(symbol: str, excd: str, output: dict) -> UsQuote | None:
    """Parse the price envelope's ``output``. None when there is no usable ``last`` (≤0 or
    missing) — the honest "no data on this exchange" verdict, never a fabricated quote."""
    last = _f(output.get("last"))
    if last is None or last <= 0:
        return None
    zdiv = _f(output.get("zdiv"))
    return UsQuote(
        symbol=symbol,
        excd=excd,
        last=last,
        base=_f(output.get("base")) or 0.0,
        diff=_f(output.get("diff")) or 0.0,
        rate=_f(output.get("rate")) or 0.0,
        tvol=_f(output.get("tvol")) or 0.0,
        tamt=_f(output.get("tamt")) or 0.0,
        zdiv=int(zdiv) if zdiv is not None else None,
        ordy=str(output.get("ordy") or ""),
    )


def fetch_us_quote(
    client: KisReadOnlyClient, symbol: str, *, excd: str | None = None
) -> UsQuote | None:
    """Current-price snapshot, trying NAS→NYS→AMS unless ``excd`` pins one exchange.

    A KIS error or an empty/unusable payload on one exchange moves on to the next (a symbol
    lives on exactly one venue — wrong-venue lookups fail per-exchange, V2-observed). All
    exchanges exhausted → None (caller decides fallback; nothing is fabricated).
    """
    for code in (excd,) if excd else US_EXCHANGE_CODES:
        try:
            envelope = client.query(
                tr_id=US_PRICE_TR_ID,
                path=US_PRICE_PATH,
                params={"AUTH": "", "EXCD": code, "SYMB": symbol.upper()},
            )
        except KisApiError as exc:
            logger.debug("us_quote %s@%s KIS error: %s", symbol, code, exc)
            continue
        output = envelope.get("output")
        if isinstance(output, dict):
            quote = parse_us_quote(symbol.upper(), code, output)
            if quote is not None:
                return quote
    return None


# ── daily bars (HHDFS76240000) ───────────────────────────────────────────────────────────


def _parse_us_daily_rows(output2: list) -> list[DailyBar]:
    bars: list[DailyBar] = []
    for item in output2:
        if not isinstance(item, dict):
            continue
        xymd = item.get("xymd")
        o, h, lo, c, v = (_f(item.get(k)) for k in ("open", "high", "low", "clos", "tvol"))
        if not (isinstance(xymd, str) and len(xymd) == 8 and xymd.isdigit()):
            continue
        if None in (o, h, lo, c) or c <= 0:  # holiday/zero rows (V2-observed) are not bars
            continue
        bars.append(DailyBar(date=xymd, open=o, high=h, low=lo, close=c, volume=v or 0.0))
    bars.sort(key=lambda b: b.date)
    return bars


def fetch_us_daily_bars(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    end_yyyymmdd: str,
    excd: str | None = None,
    adjusted: bool = True,
) -> list[DailyBar]:
    """Daily OHLCV bars up to ``end_yyyymmdd`` (~100/call), ascending by date.

    Returns the shared ``DailyBar`` contract — its completeness caveat carries over: when
    called DURING a US session the newest bar can be today's PARTIAL bar (same KIS behavior
    as KR). Consumers needing completed bars must cut at
    ``us_market_clock.latest_completed_session`` (look-ahead hazard otherwise).
    Empty list = no data on any tried exchange (honest-empty, no fabrication).
    """
    params = {
        "AUTH": "",
        "SYMB": symbol.upper(),
        "GUBN": "0",                        # daily (1=weekly 2=monthly)
        "BYMD": end_yyyymmdd,
        "MODP": "1" if adjusted else "0",   # adjusted-price flag
        "KEYB": "",
    }
    for code in (excd,) if excd else US_EXCHANGE_CODES:
        try:
            envelope = client.query(
                tr_id=US_DAILY_TR_ID, path=US_DAILY_PATH, params={**params, "EXCD": code}
            )
        except KisApiError as exc:
            logger.debug("us_daily %s@%s KIS error: %s", symbol, code, exc)
            continue
        output2 = envelope.get("output2")
        if isinstance(output2, list):
            bars = _parse_us_daily_rows(output2)
            if bars:
                return bars
    return []


def fetch_us_daily_bars_paged(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    end_yyyymmdd: str,
    min_bars: int,
    max_pages: int = 6,
    excd: str | None = None,
) -> list[DailyBar]:
    """Multi-page daily history via the BYMD cursor, ascending, date-deduped.

    Probe-measured semantics (P-U2-1, scripts/probe_kis_us_pagination.py 2026-07-12): the
    official sample has NO working KEYB for this TR — ``BYMD`` itself is the cursor. A page
    requested at the previous page's OLDEST date is boundary-INCLUSIVE (exactly that one row
    overlaps), so merging dedupes by date (research §4 L4, daily side).

    Stops when ``min_bars`` are collected, a page is empty, or a page makes no backward
    progress (server has no older history — honest partial result, no retry loop). The
    exchange is pinned after the first page that answers (a symbol lives on one venue).
    """
    merged: dict[str, DailyBar] = {}
    cursor = end_yyyymmdd
    pinned_excd = excd
    for _ in range(max_pages):
        page = fetch_us_daily_bars(
            client, symbol, end_yyyymmdd=cursor, excd=pinned_excd
        )
        if not page:
            break
        if pinned_excd is None:
            # fetch_us_daily_bars tried NAS→NYS→AMS; re-resolve the venue once so later
            # pages do not re-scan exchanges (probe: wrong-venue lookups just fail).
            pinned_excd = _resolve_excd(client, symbol)
        before = len(merged)
        for bar in page:
            merged[bar.date] = bar
        oldest = page[0].date
        no_progress = len(merged) == before or oldest >= (cursor or "99999999")
        if len(merged) >= min_bars or no_progress:
            break
        cursor = oldest  # boundary-inclusive: the cursor row itself dedupes on merge
    return sorted(merged.values(), key=lambda b: b.date)


def _resolve_excd(client: KisReadOnlyClient, symbol: str) -> str | None:
    """Venue of ``symbol`` via one current-price probe (None = unresolved, caller keeps
    the per-page NAS→NYS→AMS scan — slower but correct)."""
    quote = fetch_us_quote(client, symbol)
    return quote.excd if quote is not None else None


# ── minute bars (HHDFS76950200) ──────────────────────────────────────────────────────────


@dataclass(frozen=True)
class UsMinuteBar:
    """One minute bar on the EXCHANGE-LOCAL (ET) axis (xymd/xhms — not kymd/khms).

    ⚠️ Completeness is NOT guaranteed (same caveat as ``DailyBar``): fetched DURING a session,
    the newest bar can be the still-forming PARTIAL minute — consumers needing completed bars
    must drop it themselves (look-ahead hazard otherwise).
    """

    date: str    # YYYYMMDD (ET trading date)
    time: str    # HHMMSS (ET bar time)
    open: float
    high: float
    low: float
    close: float   # 'last' field
    volume: float  # 'evol' field (executed volume)


def _parse_us_minute_rows(output2: list) -> list[UsMinuteBar]:
    bars: list[UsMinuteBar] = []
    for item in output2:
        if not isinstance(item, dict):
            continue
        xymd, xhms = item.get("xymd"), item.get("xhms")
        o, h, lo, c, v = (_f(item.get(k)) for k in ("open", "high", "low", "last", "evol"))
        if not (isinstance(xymd, str) and len(xymd) == 8 and xymd.isdigit()):
            continue
        if not (isinstance(xhms, str) and len(xhms) == 6 and xhms.isdigit()):
            continue
        if None in (o, h, lo, c) or c <= 0:
            continue
        bars.append(
            UsMinuteBar(date=xymd, time=xhms, open=o, high=h, low=lo, close=c, volume=v or 0.0)
        )
    bars.sort(key=lambda b: (b.date, b.time))
    return bars


def fetch_us_minute_bars(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    nmin: int = 1,
    excd: str | None = None,
    include_prev_day: bool = True,
    keyb: str = "",
) -> list[UsMinuteBar]:
    """One page (≤120) of ``nmin``-minute bars, ascending by (date, time), ET axis.

    ``include_prev_day`` maps to PINC (official meaning: 0=today only, 1=include previous
    day — V2's "include current price" comment misread it). ``keyb`` (YYYYMMDDHHMMSS) is a
    raw cursor pass-through for the U3 pagination probe (P-U2-1) — no multi-page loop here
    until its semantics are measured. Empty list = honest-empty (see daily docstring).
    """
    params = {
        "AUTH": "",
        "SYMB": symbol.upper(),
        "NMIN": str(nmin),
        "PINC": "1" if include_prev_day else "0",
        "NEXT": "",
        "NREC": "120",
        "FILL": "",
        "KEYB": keyb,
    }
    for code in (excd,) if excd else US_EXCHANGE_CODES:
        try:
            envelope = client.query(
                tr_id=US_MINUTE_TR_ID, path=US_MINUTE_PATH, params={**params, "EXCD": code}
            )
        except KisApiError as exc:
            logger.debug("us_minute %s@%s KIS error: %s", symbol, code, exc)
            continue
        output2 = envelope.get("output2")
        if isinstance(output2, list):
            bars = _parse_us_minute_rows(output2)
            if bars:
                return bars
    return []
