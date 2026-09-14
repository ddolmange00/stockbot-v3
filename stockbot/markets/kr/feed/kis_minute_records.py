"""KIS minute-bar response parser (inquire-time-itemchartprice, FHKST03010200).

Parses the ``output2`` 1-minute OHLCV block into chronological ``MinuteBar`` rows.
The first consumer is the discord scanner's reject_tracker forward verdict (2차 분봉
정밀 판정), which needs tz-aware bars; this parser therefore lives in ``engine/shared/`` so
**both** processes can import it (v3_discord cannot import v3_trader). This is the
documented "read-only KIS 1차요소(records) → common 승격" path (architecture.md).

Field names are LIVE-confirmed (2026-06-01 KST paper probe, principle A — not guessed):

  output2[].stck_bsop_date  -> date  (YYYYMMDD)
           .stck_cntg_hour  -> time  (HHMMSS, KST)
           .stck_oprc       -> open
           .stck_hgpr       -> high
           .stck_lwpr       -> low
           .stck_prpr       -> close (minute close = 현재가 at that minute; NO stck_clpr key)
           .cntg_vol        -> volume (PER-MINUTE, not cumulative)

Probe facts: output2 is a list of 30 bars/call, **NEWEST-FIRST**; this parser builds a
tz-aware KST ``timestamp`` from date+time and sorts ascending so ``bars[-1]`` is the most
recent (forward.compute_forward_windows expects chronological + tz-aware). Full-day
09:00-15:30 (390 bars) requires ~13 paginated calls (step FID_INPUT_HOUR_1 back); this
parser handles one page; the caller concatenates pages then parses (or parses each).

Robustness contract (mirrors kis_daily_records): a minute bar is BASELINE data, not
cost-basis — a malformed/unparseable row is SKIPPED (logged), an empty/garbage payload
yields ``[]``. No fabricated bar enters the window. A zero-volume minute (no trades) is
KEPT (volume>=0) since it is a legitimate illiquid minute, not corruption.

``MinuteBar`` satisfies the ``MinuteBarLike`` protocol in
v3_discord/scanner/reject_tracker/forward.py (timestamp / high / low).
"""
from __future__ import annotations

import logging
import math
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo

from stockbot.shared.contracts.daily_bar import ohlcv_issue_values
from stockbot.shared.utils.time_utils import MARKET_TIMEZONES

logger = logging.getLogger(__name__)

# Endpoint facts (LIVE-confirmed 2026-06-01 paper probe, principle A — recorded once here so
# every caller binds the same path/params instead of re-deriving them). The TR_ID itself is an
# env-specific fact and lives in the broker config (TrIds.minute_chart), not here.
MINUTE_CHART_PATH = "/uapi/domestic-stock/v1/quotations/inquire-time-itemchartprice"

# A full KR regular session (09:00-15:30 KST = 390 minutes) at 30 bars/page needs ceil(390/30)=13
# paginated calls; one extra page is margin against an off-by-one at the session edge.
_FULL_SESSION_PAGES = 14


@dataclass(frozen=True)
class MinuteBar:
    """One 1-minute OHLCV bar from KIS output2, with a tz-aware KST timestamp."""

    timestamp: datetime  # tz-aware (exchange-local), bar's minute
    open: float          # stck_oprc
    high: float          # stck_hgpr
    low: float           # stck_lwpr
    close: float         # stck_prpr
    volume: float        # cntg_vol (per-minute)


# Truncation reasons carried by :class:`MinuteSeries` (plain strings, no enum: the shared
# bar-integrity kernel owns the vocabulary and maps these — a local enum would fork it).
#   EMPTY_PAGE     — an empty/absent output2 page arrived BEFORE the requested stop_at floor.
#   PARSE_FAILED   — a page whose rows carry no parseable timestamp (no safe next anchor).
#   MAX_PAGES      — the page-count budget ran out before the floor (coverage below is unknown).
#   ANCHOR_STALLED — the endpoint ignored the anchor (next anchor repeated) — stop, not loop.
TRUNCATION_EMPTY_PAGE = "EMPTY_PAGE"
TRUNCATION_PARSE_FAILED = "PARSE_FAILED"
TRUNCATION_MAX_PAGES = "MAX_PAGES"
TRUNCATION_ANCHOR_STALLED = "ANCHOR_STALLED"


@dataclass(frozen=True)
class MinuteSeries:
    """A paginated minute series PLUS whether it covers what the caller asked for.

    Why this exists (W3-T5): the paginator stops on an empty page / an unparseable page /
    the page budget, and used to return the SHORT list with no marker. A truncated intraday
    series is then indistinguishable from a complete one at the call site, so the order path
    (retest confirmation, rescue stop/price) consumed partial coverage as if it were whole.
    The stop condition is now part of the RETURN VALUE, not just a log line.

    ``truncated_at`` = HHMMSS where coverage ends when truncated: the oldest bar actually
    returned, or — when no bar parsed at all — the anchor at which pagination stopped.
    Data OLDER than this is missing. ``None`` when the series is not truncated.

    ``truncation_reason`` = one of the ``TRUNCATION_*`` strings above (``None`` = complete:
    the stop_at floor was reached, or no floor was requested and history ran out).

    Honesty limit (measured, not assumed): a KIS page can be empty because the symbol has no
    prints there OR because the endpoint stopped serving. Those are indistinguishable here, so
    ``EMPTY_PAGE`` means "coverage ends, cause unknown" — with ``bars=()`` it usually means the
    symbol simply has no intraday prints. Consumers that gate on integrity should require
    ``bars`` to be non-empty before treating a truncation as data loss.
    """

    bars: tuple[MinuteBar, ...]
    truncated_at: str | None = None
    truncation_reason: str | None = None
    pages_fetched: int = 0
    requested_stop_at: str | None = None

    @property
    def truncated(self) -> bool:
        return self.truncation_reason is not None


def confirmed_minute_bars(
    bars: Sequence[MinuteBar],
    *,
    fetched_at: datetime,
    market: str = "KR",
) -> tuple[MinuteBar, ...]:
    """Return bars that were already closed at the immutable fetch timestamp.

    KIS includes the currently forming minute.  Using fetch time, rather than a later read
    time, also prevents a cached partial candle from becoming "confirmed" without a refetch.
    """
    tz_name = MARKET_TIMEZONES.get(market)
    if tz_name is None:
        raise ValueError(f"unknown market {market!r} (no timezone)")
    if fetched_at.tzinfo is None or fetched_at.utcoffset() is None:
        raise ValueError("fetched_at must be timezone-aware")
    tz = ZoneInfo(tz_name)
    current_minute = fetched_at.astimezone(tz).replace(second=0, microsecond=0)
    return tuple(
        bar
        for bar in bars
        if bar.timestamp.astimezone(tz).replace(second=0, microsecond=0) < current_minute
    )


def _to_float(value: object) -> float | None:
    if value is None:
        return None
    s = str(value).replace(",", "").strip()
    if not s:
        return None
    try:
        return float(s)
    except ValueError:
        return None


def _require_hhmmss(label: str, value: str) -> None:
    """Reject a non-6-digit anchor/floor — the pagination floor compare assumes zero-padded HHMMSS."""
    if not (isinstance(value, str) and len(value) == 6 and value.isdigit()):
        raise ValueError(f"{label} must be a 6-digit HHMMSS string, got {value!r}")


def _finite_positive(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def _parse_timestamp(date: str, hhmmss: str, tz: ZoneInfo) -> datetime | None:
    """Build a tz-aware datetime from YYYYMMDD + HHMMSS, or None if either is malformed."""
    if len(date) != 8 or not date.isdigit():
        return None
    if len(hhmmss) != 6 or not hhmmss.isdigit():
        return None
    try:
        return datetime(
            int(date[0:4]), int(date[4:6]), int(date[6:8]),
            int(hhmmss[0:2]), int(hhmmss[2:4]), int(hhmmss[4:6]),
            tzinfo=tz,
        )
    except ValueError:
        return None  # e.g. hour 24, month 13 — skip rather than fabricate


# output2 OHLC field names (LIVE-confirmed). Used to tell a present-but-unusable value (no-trade)
# from an absent key (schema drift) when a row yields no bar — see parse_minute_bars.
_OHLC_KEYS = ("stck_oprc", "stck_hgpr", "stck_lwpr", "stck_prpr")


def parse_minute_bars(payload: dict, *, market: str = "KR") -> list[MinuteBar]:
    """Parse output2 minute bars, chronological (oldest first). Skips malformed rows.

    A row is kept only when its timestamp (date+time) parses, all OHLC prices are finite
    and positive, and volume is finite and non-negative (0 = legitimate no-trade minute).
    Anything else is skipped with a log line.
    """
    tz_name = MARKET_TIMEZONES.get(market)
    if tz_name is None:
        raise ValueError(f"unknown market {market!r} (no timezone)")
    tz = ZoneInfo(tz_name)

    rows = payload.get("output2") or []
    if not isinstance(rows, list):
        return []

    bars: list[MinuteBar] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        hhmmss = str(row.get("stck_cntg_hour", "")).strip()
        ts = _parse_timestamp(date, hhmmss, tz)
        if ts is None:
            logger.warning("kis minute bar %s %s has unparseable timestamp, skipping",
                           date, hhmmss)
            continue
        o = _finite_positive(_to_float(row.get("stck_oprc")))
        h = _finite_positive(_to_float(row.get("stck_hgpr")))
        low = _finite_positive(_to_float(row.get("stck_lwpr")))
        c = _finite_positive(_to_float(row.get("stck_prpr")))
        vol = _to_float(row.get("cntg_vol"))
        if o is None or h is None or low is None or c is None:
            # Distinguish a benign live-edge unusable bar from a SCHEMA DRIFT, because a renamed
            # OHLC field is otherwise silent (timestamps still parse, so the paginator pages on and
            # every bar just drops here). KIS field names are LIVE-confirmed but could change.
            #   - all OHLC keys PRESENT but value <=0 / non-finite (e.g. a 0-price illiquid bar,
            #     presumed no-trade): expected and frequent -> DEBUG, else an illiquid symbol floods
            #     the log with hundreds of lines/run.
            #   - an OHLC key ABSENT: KIS likely renamed a field -> would empty every symbol's
            #     series; must stay loud -> WARNING (the schema-drift sentinel this branch exists for).
            if all(k in row for k in _OHLC_KEYS):
                logger.debug("kis minute bar %s %s has unusable OHLC, skipping", date, hhmmss)
            else:
                logger.warning(
                    "kis minute bar %s %s missing OHLC key(s) %s — possible KIS schema drift, "
                    "skipping", date, hhmmss, [k for k in _OHLC_KEYS if k not in row],
                )
            continue
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            logger.debug("kis minute bar %s %s has unusable volume, skipping", date, hhmmss)
            continue
        issue = ohlcv_issue_values(o, h, low, c, vol)
        if issue is not None:
            logger.warning("kis minute bar %s %s rejected: %s", date, hhmmss, issue)
            continue
        bars.append(MinuteBar(timestamp=ts, open=o, high=h, low=low, close=c, volume=vol))

    bars.sort(key=lambda b: b.timestamp)  # KIS returns newest-first -> chronological

    # Dedupe by timestamp. A single page has no dupes, but a caller that concatenates
    # the 13 paginated output2 lists (FID_INPUT_HOUR_1 stepping) can repeat a boundary
    # minute; the same (date,time) is the same bar, so keep the first and drop repeats —
    # otherwise downstream bar_count (forward window degraded check) would inflate.
    deduped: list[MinuteBar] = []
    seen: set[datetime] = set()
    for bar in bars:
        if bar.timestamp in seen:
            continue
        seen.add(bar.timestamp)
        deduped.append(bar)
    return deduped


def build_minute_chart_params(
    symbol: str, anchor_hhmmss: str, *, market_div: str = "J", include_past: str = "Y"
) -> dict[str, str]:
    """KIS inquire-time-itemchartprice request params (probe-confirmed key set, 2026-06-01).

    ``anchor_hhmmss`` (FID_INPUT_HOUR_1) is the anchor time-of-day: the endpoint returns up to
    30 one-minute bars at-or-below it, NEWEST-FIRST. ``include_past='Y'`` (FID_PW_DATA_INCU_YN)
    keeps the intraday history; ``market_div='J'`` is the KR equities division. The endpoint has
    NO date param — it serves the current/most-recent trading day's intraday bars only.
    """
    return {
        "FID_ETC_CLS_CODE": "",
        "FID_COND_MRKT_DIV_CODE": market_div,
        "FID_INPUT_ISCD": symbol,
        "FID_INPUT_HOUR_1": anchor_hhmmss,
        "FID_PW_DATA_INCU_YN": include_past,
    }


def _oldest_row_timestamp(rows: list, *, market: str) -> datetime | None:
    """Oldest parseable bar timestamp in a raw output2 page, or None if NO row has one.

    The paginator derives its next anchor from this — independent of OHLC validity. A live-edge
    page can be entirely unusable-OHLC (0-price rows, presumed no-trade — the placeholder meaning
    is not byte-verified, but the fix is safe either way) while every row still carries a valid
    timestamp; the anchor only needs the time, so such a page must be STEPPED PAST, not treated as
    end-of-data. A page where not one row yields a timestamp is genuine corruption (no safe
    anchor) — the caller stops there.
    """
    tz_name = MARKET_TIMEZONES.get(market)
    if tz_name is None:
        raise ValueError(f"unknown market {market!r} (no timezone)")
    tz = ZoneInfo(tz_name)
    oldest: datetime | None = None
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        hhmmss = str(row.get("stck_cntg_hour", "")).strip()
        ts = _parse_timestamp(date, hhmmss, tz)
        if ts is None:
            continue
        if oldest is None or ts < oldest:
            oldest = ts
    return oldest


def fetch_minute_series(
    fetch_page: Callable[[str], dict],
    *,
    anchor_hhmmss: str,
    stop_at_hhmmss: str | None = None,
    max_pages: int = _FULL_SESSION_PAGES,
    market: str = "KR",
) -> MinuteSeries:
    """Paginate the KIS time-chart back from ``anchor_hhmmss`` into a :class:`MinuteSeries`.

    ``fetch_page(anchor_hhmmss) -> raw envelope`` is injected (network lives in the caller's
    binding; this stays pure and unit-testable). The endpoint returns <=30 bars/page NEWEST-FIRST;
    we step the anchor to (oldest bar minus 1 minute) and refetch until one of:

      * ``stop_at_hhmmss`` reached  — the oldest bar of a page is at-or-below this HHMMSS floor
        (e.g. "090000" to stop at the session open). Both bounds are 6-digit zero-padded HHMMSS,
        so the lexicographic compare equals the numeric one. **This is the only COMPLETE stop
        when a floor was requested.**
      * an empty/absent ``output2`` page — no more history to page into. Complete when no floor
        was requested; ``EMPTY_PAGE`` truncation when a floor was requested and never reached.
      * a page whose rows are all malformed — no safe next anchor -> ``PARSE_FAILED``.
      * ``max_pages`` calls made (hard bound on the call count / rate-limit budget)
        -> ``MAX_PAGES``.
      * the endpoint ignoring the anchor (computed next anchor repeats) -> ``ANCHOR_STALLED``.

    Every early stop is reported in the returned ``truncation_reason``/``truncated_at`` — the
    caller can no longer mistake a short series for a complete one (W3-T5). A log line alone was
    not enough: the order path reads the return value, not the log.

    All pages' raw ``output2`` rows are concatenated and parsed ONCE at the end, so the parser's
    chronological sort + timestamp-dedup (which exists precisely for concatenated pages) is the
    single source of truth for the result — no dedup/sort logic is duplicated here.

    A ``fetch_page`` exception (a hard KIS error after the transport's own retries) propagates:
    the caller decides whether/how to retry rather than receiving a partial series.
    """
    if max_pages < 1:
        raise ValueError(f"max_pages must be >= 1, got {max_pages}")
    _require_hhmmss("anchor_hhmmss", anchor_hhmmss)
    if stop_at_hhmmss is not None:
        # The floor compare is lexicographic, which only equals the numeric compare when both
        # bounds are 6-digit zero-padded. A non-padded "90000" would silently terminate early
        # and return a short series that looks complete — reject it loudly instead.
        _require_hhmmss("stop_at_hhmmss", stop_at_hhmmss)

    all_rows: list = []
    anchor = anchor_hhmmss
    seen_anchors: set[str] = set()
    pages_fetched = 0
    stopped_anchor = anchor_hhmmss
    reason: str | None = None

    for _ in range(max_pages):
        if anchor in seen_anchors:
            # anchor did not advance — the endpoint is ignoring it. Stop (defensive; stepping
            # always decrements) and say so: coverage below this anchor was never served.
            stopped_anchor = anchor
            reason = TRUNCATION_ANCHOR_STALLED
            logger.warning(
                "kis minute pagination stalled at anchor %s (endpoint ignored the anchor); "
                "series truncated before stop_at=%s", anchor, stop_at_hhmmss,
            )
            break
        seen_anchors.add(anchor)
        stopped_anchor = anchor

        payload = fetch_page(anchor)
        pages_fetched += 1
        rows = payload.get("output2") if isinstance(payload, dict) else None
        if not isinstance(rows, list) or not rows:
            # Empty/absent page. With no requested floor this is simply end-of-history (complete);
            # with a floor it means the floor was never reached -> truncated (cause unknown: no
            # prints vs endpoint stopped serving — see MinuteSeries docstring).
            if stop_at_hhmmss is not None:
                reason = TRUNCATION_EMPTY_PAGE
            break

        all_rows.extend(rows)

        # Next anchor comes from the oldest PARSEABLE-TIMESTAMP row, NOT from a parsed OHLC bar.
        # A live-edge page can be entirely unusable-OHLC (0-price rows, presumed no-trade) yet
        # still carry valid timestamps. Such a page yields zero MinuteBars but is NOT end-of-data:
        # stepping the anchor past it recovers the older real bars below (a symbol quiet in the
        # last N minutes would otherwise lose its whole earlier session — the bug this guards
        # against). Only a page where NOT ONE row has a parseable timestamp is genuine corruption
        # with no safe next anchor.
        oldest = _oldest_row_timestamp(rows, market=market)
        if oldest is None:
            logger.warning(
                "kis minute page at anchor %s had %d rows but none had a parseable timestamp; "
                "stopping pagination early (series truncated before stop_at=%s)",
                anchor, len(rows), stop_at_hhmmss,
            )
            reason = TRUNCATION_PARSE_FAILED
            break

        oldest_hhmmss = oldest.strftime("%H%M%S")
        if stop_at_hhmmss is not None and oldest_hhmmss <= stop_at_hhmmss:
            break  # covered down to the requested floor — the one COMPLETE stop

        anchor = (oldest - timedelta(minutes=1)).strftime("%H%M%S")
    else:
        # Ran out of pages without reaching a floor / end of history — coverage below is unknown.
        reason = TRUNCATION_MAX_PAGES
        logger.warning(
            "kis minute pagination hit the %d-page budget at anchor %s; series truncated "
            "before stop_at=%s", max_pages, anchor, stop_at_hhmmss,
        )

    bars = tuple(parse_minute_bars({"output2": all_rows}, market=market))
    truncated_at: str | None = None
    if reason is not None:
        # Coverage floor = oldest bar we actually got; with no parsed bar the anchor we stopped
        # at is the only honest boundary we can name.
        truncated_at = bars[0].timestamp.strftime("%H%M%S") if bars else stopped_anchor
    return MinuteSeries(
        bars=bars,
        truncated_at=truncated_at,
        truncation_reason=reason,
        pages_fetched=pages_fetched,
        requested_stop_at=stop_at_hhmmss,
    )


def fetch_minute_bars(
    fetch_page: Callable[[str], dict],
    *,
    anchor_hhmmss: str,
    stop_at_hhmmss: str | None = None,
    max_pages: int = _FULL_SESSION_PAGES,
    market: str = "KR",
) -> list[MinuteBar]:
    """Bars-only adapter over :func:`fetch_minute_series` (same pagination, one implementation).

    **Drops the truncation metadata.** Only for callers that cannot act on integrity (operator
    probes, ad-hoc tooling). Anything feeding a trading decision must call ``fetch_minute_series``
    and read ``truncation_reason``/``truncated_at`` — that is the whole point of W3-T5.
    """
    return list(
        fetch_minute_series(
            fetch_page,
            anchor_hhmmss=anchor_hhmmss,
            stop_at_hhmmss=stop_at_hhmmss,
            max_pages=max_pages,
            market=market,
        ).bars
    )


__all__ = [
    "MINUTE_CHART_PATH",
    "TRUNCATION_ANCHOR_STALLED",
    "TRUNCATION_EMPTY_PAGE",
    "TRUNCATION_MAX_PAGES",
    "TRUNCATION_PARSE_FAILED",
    "MinuteBar",
    "MinuteSeries",
    "build_minute_chart_params",
    "fetch_minute_bars",
    "fetch_minute_series",
    "parse_minute_bars",
]
