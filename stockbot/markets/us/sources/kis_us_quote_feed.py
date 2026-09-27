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

Pagination is PROBE-MEASURED (``scripts/probe_kis_us_pagination.py`` 2026-07-12, recorded in
``us_flow/observe/research.md §C``) and implemented by the two history helpers below:

  - daily   BYMD is itself the cursor. page1(BYMD="")=100 rows; page2(BYMD=oldest date of the
            previous page) returns the preceding 100 rows and REPEATS that boundary row
            (exactly 1 duplicate) → merge de-dupes by date.
  - minute  ``NEXT="1"`` + ``PINC="1"`` + ``KEYB`` = previous page's oldest bar (ET xymd+xhms)
            MINUS ``nmin`` minutes → the preceding 120 rows with 0 duplicates. Measured
            counter-examples: KEYB at the exact oldest bar repeats it, ``NEXT=""`` ignores the
            cursor and re-serves the newest page, and a KST-axis cursor mis-pages.
"""
from __future__ import annotations

import logging
import math
from dataclasses import dataclass
from datetime import datetime, timedelta

import httpx

from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values, ohlcv_issue_values
from stockbot.shared.kis.auth import KisTokenManager, token_cache_path
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import from_quote_settings, from_trader_quote_settings
from stockbot.shared.kis.rate_limiter import parse_calls_per_sec, shared_limiter
from stockbot.shared.kis.transport import KisApiError
from stockbot.shared.paths import DATA_STATE_DIR
from stockbot.shared.utils.env_loader import Settings

logger = logging.getLogger(__name__)

US_PRICE_TR_ID = "HHDFS00000300"
US_PRICE_PATH = "/uapi/overseas-price/v1/quotations/price"
US_TRADES_TR_ID = "HHDFS76200300"
US_TRADES_PATH = "/uapi/overseas-price/v1/quotations/inquire-ccnl"
US_DAILY_TR_ID = "HHDFS76240000"
US_DAILY_PATH = "/uapi/overseas-price/v1/quotations/dailyprice"
US_MINUTE_TR_ID = "HHDFS76950200"
US_MINUTE_PATH = "/uapi/overseas-price/v1/quotations/inquire-time-itemchartprice"

# Quotations-side exchange codes, tried in V2's observed liquidity order (NASD→NYSE→AMEX
# there — same priority, canonical codes here).
US_EXCHANGE_CODES: tuple[str, ...] = ("NAS", "NYS", "AMS")
US_DAY_EXCHANGE_BY_REGULAR: dict[str, str] = {
    "NAS": "BAQ",
    "NYS": "BAY",
    "AMS": "BAA",
}

_HTTP_TIMEOUT_SEC = 15.0

# 1콜 최대 레코드 — probe 실측(research §C). 페이징 콜 예산의 근거 상수이지 응답 검증용이 아니다.
US_DAILY_PAGE_MAX_ROWS = 100
US_MINUTE_PAGE_MAX_ROWS = 120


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
    cap_env = "KIS_QUOTE_CALLS_PER_SEC"
    if config is None:
        config = from_quote_settings(settings)  # fallback: paper-only main key, no account
        cap_env = "KIS_CALLS_PER_SEC"
    client = http if http is not None else httpx.Client(timeout=_HTTP_TIMEOUT_SEC)
    state_root = settings.get("DATA_STATE_DIR", DATA_STATE_DIR) or DATA_STATE_DIR
    token_cache = token_cache_path(state_root, config.env, config.app_key, config.app_secret)
    token_manager = KisTokenManager(config, client, cache_path=token_cache)
    if probe_auth:
        token_manager.token()  # raises KisAuthError on total auth failure
    rate_limiter = shared_limiter(
        config.app_key,
        max_calls_per_sec=parse_calls_per_sec(settings.get(cap_env)),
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


@dataclass(frozen=True)
class UsSessionTrade:
    """Latest KIS trade with the provider-owned session identity.

    ``mtyp`` is the authority: 1=regular, 2=pre-market, 3=after-hours.  Wall-clock
    inference is deliberately not used because holidays and exceptional sessions exist.
    """

    symbol: str
    excd: str
    last: float
    diff: float | None
    rate: float | None
    volume: float
    cumulative_volume: float
    session: str
    clock: str
    session_prices: dict[str, float] | None = None
    regular_close: float | None = None


@dataclass(frozen=True)
class UsDisplayQuote:
    """Desk/analysis quote with explicit session and fallback provenance."""

    symbol: str
    excd: str
    last: float
    diff: float | None
    rate: float | None
    session: str
    session_prices: dict[str, float] | None = None
    regular_close: float | None = None
    status: str = "LIVE"
    expected_session: str | None = None
    failure_code: str | None = None
    failure_reason: str | None = None
    provider_asof: str | None = None
    source: str = "kis_overseas_session_trade"


@dataclass(frozen=True)
class UsQuoteUnavailable:
    """Provider failure sentinel consumed by the quote-poll receipt layer."""

    symbol: str
    expected_session: str
    failure_code: str
    failure_reason: str
    source: str = "kis_overseas_quote"
    status: str = "UNAVAILABLE"


def _f(raw: object) -> float | None:
    try:
        value = float(str(raw))
    except (TypeError, ValueError):
        return None
    return value if math.isfinite(value) else None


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


_MTYP_SESSION = {"1": "REGULAR", "2": "PRE", "3": "AFTER"}


def _parse_us_session_trade(
    symbol: str, excd: str, output2: list[object],
) -> UsSessionTrade | None:
    if not output2 or not isinstance(output2[0], dict):
        return None
    row = output2[0]
    session = _MTYP_SESSION.get(str(row.get("mtyp") or "").strip())
    last = _f(row.get("last"))
    clock = str(row.get("khms") or "").strip()
    if session is None or last is None or last <= 0:
        return None
    if len(clock) != 6 or not clock.isdigit():
        return None
    return UsSessionTrade(
        symbol=symbol,
        excd=excd,
        last=last,
        diff=_f(row.get("diff")) or 0.0,
        rate=_f(row.get("rate")) or 0.0,
        volume=_f(row.get("evol")) or 0.0,
        cumulative_volume=_f(row.get("tvol")) or 0.0,
        session=session,
        clock=clock,
    )


def fetch_us_session_trade(
    client: KisReadOnlyClient, symbol: str, *, excd: str | None = None,
) -> UsSessionTrade | None:
    """Return the latest current-day trade and its official ``mtyp`` session.

    This read-only quotations TR is separate from execution/order history despite its
    Korean name (체결).  Wrong venues and unusable payloads are tried in the canonical
    NAS→NYS→AMS order, matching :func:`fetch_us_quote`.
    """
    code = str(symbol).strip().upper()
    for venue in (excd,) if excd else US_EXCHANGE_CODES:
        try:
            envelope = client.query(
                tr_id=US_TRADES_TR_ID,
                path=US_TRADES_PATH,
                params={
                    "AUTH": "", "EXCD": venue, "TDAY": "1", "SYMB": code, "KEYB": "",
                },
            )
        except KisApiError as exc:
            logger.debug("us session trade %s@%s KIS error: %s", code, venue, exc)
            continue
        rows = envelope.get("output2")
        if isinstance(rows, list):
            parsed = _parse_us_session_trade(code, venue, rows)
            if parsed is not None:
                return parsed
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
        volume = v or 0.0
        issue = daily_bar_issue_values(o, h, lo, c, volume)
        if issue is not None:
            logger.warning("us daily bar %s rejected: %s", xymd, issue)
            continue
        bars.append(DailyBar(date=xymd, open=o, high=h, low=lo, close=c, volume=volume))
    bars.sort(key=lambda b: b.date)
    return bars


def _fetch_us_daily_page(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    end_yyyymmdd: str,
    excd: str | None,
    adjusted: bool,
) -> tuple[list[DailyBar], str | None]:
    """One daily page + the venue it resolved on (None when no venue answered).

    The venue is returned so a multi-page walk can PIN it after page 1 instead of re-probing
    NAS→NYS→AMS on every page (wasted calls + risk of stitching two venues into one series).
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
                return bars, code
    return [], None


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
    return _fetch_us_daily_page(
        client, symbol, end_yyyymmdd=end_yyyymmdd, excd=excd, adjusted=adjusted
    )[0]


def fetch_us_daily_history(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    target_bars: int,
    end_yyyymmdd: str = "",
    excd: str | None = None,
    adjusted: bool = True,
    max_pages: int = 10,
) -> list[DailyBar]:
    """Page ``HHDFS76240000`` backwards into up to ``target_bars`` chronological daily bars.

    One call caps at ~100 rows (probe), so N bars need ceil(N/100) calls. The cursor is BYMD:
    after each page it becomes that page's OLDEST date, which the probe measured to return the
    preceding rows plus that one boundary row again — the duplicate is dropped on merge (dates
    are unique keys), so no bar is double counted.

    Stops at the first of: ``target_bars`` reached · an empty page (listing history exhausted) ·
    a cursor that did not advance (defensive) · ``max_pages`` (hard call budget).

    Failure policy mirrors the KR paginator (``trade.observe.feed.kis_daily_records``): on the
    FIRST page an exception propagates (no data at all is a real failure the caller must see),
    a later page stops paging with a warning and keeps the contiguous RECENT slice already
    collected — history gets shallower, never holed at the decision-relevant end. ⚠️ A
    ``KisApiError`` never reaches that policy: the per-venue fallback inside the page fetch
    absorbs it and, once NAS/NYS/AMS are exhausted, yields an empty page — so a rate-limited
    first page returns ``[]`` (honest-empty) and the CALLER decides whether zero bars is a
    failure (``produce_us_company_analysis`` raises on it).

    Exchange resolution happens ONCE: the venue that answered page 1 is pinned for the rest of
    the walk (a symbol lives on exactly one venue; re-probing NAS→NYS→AMS per page would burn
    the call budget and could stitch two venues' bars into one series).
    """
    if target_bars < 1:
        raise ValueError(f"target_bars must be >= 1, got {target_bars}")
    if max_pages < 1:
        raise ValueError(f"max_pages must be >= 1, got {max_pages}")

    by_date: dict[str, DailyBar] = {}
    cursor = end_yyyymmdd
    pinned_excd = excd
    seen_cursors: set[str] = set()
    for page_index in range(max_pages):
        if cursor in seen_cursors:
            break
        seen_cursors.add(cursor)
        try:
            page, venue = _fetch_us_daily_page(
                client, symbol, end_yyyymmdd=cursor, excd=pinned_excd, adjusted=adjusted
            )
        except Exception as exc:
            if page_index == 0:
                raise
            logger.warning(
                "us daily history page %d (BYMD=%s) failed: %r; keeping %d bars already "
                "fetched (history shortened, recent end intact)",
                page_index, cursor, exc, len(by_date),
            )
            break
        if not page:
            break
        pinned_excd = pinned_excd or venue
        for bar in page:
            by_date.setdefault(bar.date, bar)
        if len(by_date) >= target_bars:
            break
        cursor = page[0].date  # ascending — page[0] is the oldest row of this page
    bars = [by_date[date] for date in sorted(by_date)]
    return bars[-target_bars:]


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
    amount: float | None = None  # 'eamt' field (executed notional; exact VWAP numerator)


def _parse_us_minute_rows(output2: list) -> list[UsMinuteBar]:
    bars: list[UsMinuteBar] = []
    for item in output2:
        if not isinstance(item, dict):
            continue
        xymd, xhms = item.get("xymd"), item.get("xhms")
        o, h, lo, c, v, amount = (
            _f(item.get(k)) for k in ("open", "high", "low", "last", "evol", "eamt")
        )
        if not (isinstance(xymd, str) and len(xymd) == 8 and xymd.isdigit()):
            continue
        if not (isinstance(xhms, str) and len(xhms) == 6 and xhms.isdigit()):
            continue
        if None in (o, h, lo, c) or c <= 0:
            continue
        volume = v or 0.0
        issue = ohlcv_issue_values(o, h, lo, c, volume)
        if issue is not None:
            logger.warning("us minute bar %s %s rejected: %s", xymd, xhms, issue)
            continue
        bars.append(
            UsMinuteBar(
                date=xymd,
                time=xhms,
                open=o,
                high=h,
                low=lo,
                close=c,
                volume=volume,
                amount=amount if amount is not None and amount >= 0 else None,
            )
        )
    bars.sort(key=lambda b: (b.date, b.time))
    return bars


def _fetch_us_minute_page(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    nmin: int,
    excd: str | None,
    include_prev_day: bool,
    keyb: str,
    next_flag: str,
) -> tuple[list[UsMinuteBar], str | None]:
    """One minute page + the venue it resolved on (see ``_fetch_us_daily_page`` rationale)."""
    params = {
        "AUTH": "",
        "SYMB": symbol.upper(),
        "NMIN": str(nmin),
        "PINC": "1" if include_prev_day else "0",
        "NEXT": next_flag,
        "NREC": str(US_MINUTE_PAGE_MAX_ROWS),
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
                return bars, code
    return [], None


def fetch_us_minute_bars(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    nmin: int = 1,
    excd: str | None = None,
    include_prev_day: bool = True,
    keyb: str = "",
    next_flag: str = "",
) -> list[UsMinuteBar]:
    """One page (≤120) of ``nmin``-minute bars, ascending by (date, time), ET axis.

    ``include_prev_day`` maps to PINC (official meaning: 0=today only, 1=include previous
    day — V2's "include current price" comment misread it). ``keyb`` (YYYYMMDDHHMMSS) is the
    measured backward cursor and ``next_flag`` is the ``NEXT`` continuation flag it needs
    (``"1"``); with ``NEXT=""`` the server IGNORES the cursor and re-serves the newest page
    (probe, research §C). ``fetch_us_minute_history`` drives both — call this directly only for
    a single page or a probe. Empty list = honest-empty (see daily docstring).
    """
    return _fetch_us_minute_page(
        client, symbol, nmin=nmin, excd=excd, include_prev_day=include_prev_day,
        keyb=keyb, next_flag=next_flag,
    )[0]


def fetch_us_day_trade(
    client: KisReadOnlyClient, symbol: str, *, excd: str | None = None,
) -> UsSessionTrade | None:
    """Return the latest verified KIS daytime-market minute as a ``DAY`` quote.

    KIS daytime quotations use ``BAQ/BAY/BAA`` rather than the normal
    ``NAS/NYS/AMS`` family.  The returned ``excd`` is normalized back to the regular
    venue so the caller can resolve the latest completed regular-session close from the
    normal minute-history endpoint.  No unverified diff/rate is invented for this feed;
    the display layer computes a percentage only after a regular close is present.
    """
    code = str(symbol).strip().upper()
    venues = (str(excd).upper(),) if excd else US_EXCHANGE_CODES
    for regular_venue in venues:
        day_venue = US_DAY_EXCHANGE_BY_REGULAR.get(regular_venue)
        if day_venue is None:
            continue
        bars = fetch_us_minute_bars(
            client, code, nmin=1, excd=day_venue, include_prev_day=False,
        )
        if not bars:
            continue
        latest = bars[-1]
        return UsSessionTrade(
            symbol=code,
            excd=regular_venue,
            last=latest.close,
            diff=None,
            rate=None,
            volume=latest.volume,
            cumulative_volume=0.0,
            session="DAY",
            clock=latest.time,
        )
    return None


def fetch_us_minute_history(
    client: KisReadOnlyClient,
    symbol: str,
    *,
    nmin: int = 1,
    target_bars: int = 120,
    excd: str | None = None,
    include_prev_day: bool = True,
    max_pages: int = 10,
    stop_at: tuple[str, str] | None = None,
) -> list[UsMinuteBar]:
    """Page ``HHDFS76950200`` backwards into up to ``target_bars`` chronological minute bars.

    Cursor contract is the probe-measured one (research §C): the next page asks for
    ``KEYB = oldest bar of the previous page minus nmin minutes`` with ``NEXT="1"`` and returns the
    preceding ≤120 rows with NO duplicate. The (date, time) merge key still de-dupes so a
    server-side boundary change degrades into a shorter series, never a double-counted minute.

    Stops at: ``target_bars`` reached · an empty page · a cursor that did not advance ·
    ``max_pages`` · with ``stop_at`` = ``(YYYYMMDD, HHMMSS)``, the first page reaching back to that
    bar (the caller already holds the older bars). Failure policy = the daily walker's (first page
    raises, later page keeps the contiguous recent slice).
    """
    if target_bars < 1:
        raise ValueError(f"target_bars must be >= 1, got {target_bars}")
    if max_pages < 1:
        raise ValueError(f"max_pages must be >= 1, got {max_pages}")

    by_key: dict[tuple[str, str], UsMinuteBar] = {}
    cursor = ""
    next_flag = ""
    pinned_excd = excd
    seen_cursors: set[str] = set()
    for page_index in range(max_pages):
        if cursor in seen_cursors:
            break
        seen_cursors.add(cursor)
        try:
            page, venue = _fetch_us_minute_page(
                client, symbol, nmin=nmin, excd=pinned_excd,
                include_prev_day=include_prev_day, keyb=cursor, next_flag=next_flag,
            )
        except Exception as exc:
            if page_index == 0:
                raise
            logger.warning(
                "us minute history page %d (KEYB=%s) failed: %r; keeping %d bars already "
                "fetched (history shortened, recent end intact)",
                page_index, cursor, exc, len(by_key),
            )
            break
        if not page:
            break
        pinned_excd = pinned_excd or venue
        for bar in page:
            by_key.setdefault((bar.date, bar.time), bar)
        if len(by_key) >= target_bars:
            break
        oldest = page[0]  # ascending — page[0] is the oldest bar of this page
        if stop_at is not None and (oldest.date, oldest.time) <= stop_at:
            break
        try:
            anchor = datetime.strptime(oldest.date + oldest.time, "%Y%m%d%H%M%S")
        except ValueError:
            logger.warning(
                "us minute page had an unparseable oldest label %s%s; stopping",
                oldest.date, oldest.time,
            )
            break
        cursor = (anchor - timedelta(minutes=nmin)).strftime("%Y%m%d%H%M%S")
        next_flag = "1"
    bars = [by_key[key] for key in sorted(by_key)]
    return bars[-target_bars:]
