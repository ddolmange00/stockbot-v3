"""KIS daily-bar parser + history paginator (inquire-daily-itemchartprice, FHKST03010100).

Parses the ``output2`` daily-OHLCV block into chronological ``DailyBar`` rows for the
indicator feed (ATR / RVOL baseline) and the analysis chart series. Field names are the
V2-confirmed KIS keys:

  output2[].stck_bsop_date  -> date (YYYYMMDD, trading day)
           .stck_oprc       -> open
           .stck_hgpr       -> high
           .stck_lwpr       -> low
           .stck_clpr       -> close
           .acml_vol        -> volume (full-day cumulative)

KIS returns output2 newest-first; this parser sorts ascending so ``bars[-1]`` is the
most recent bar (the indicator math expects chronological order) and drops duplicate
trading days (one bar per date) so concatenated pages stay contract-valid.

Probe-measured TR behaviour (scripts/probe_kis_daily_paging.py, 2026-08-02, 005930):
  - ONE call returns at most 100 output2 rows regardless of the requested span
    (3000-day request -> 100 rows), newest-first.
  - Moving FID_INPUT_DATE_2 back pages into older history: end=oldest returns that
    boundary row again (1 duplicate), end=oldest-1D returns 0 duplicates.
That measurement is what ``fetch_daily_history`` below is built on.

Robustness contract: a daily bar is BASELINE data, not cost-basis — a malformed or
incomplete row is SKIPPED (logged) rather than raised, and an empty/garbage payload
yields ``[]``. The indicator feed then returns None for that symbol (the honest
no-entry path) instead of crashing the loop. This differs from the holdings parser,
where a bad row corrupts real P&L and must fail loud (BalanceParseError).
"""
from __future__ import annotations

import logging
import math
from collections.abc import Callable
from datetime import datetime, timedelta

from stockbot.shared.contracts.daily_bar import DailyBar, daily_bar_issue_values
from stockbot.shared.kis.order_records import _to_float

logger = logging.getLogger(__name__)

DAILY_CHART_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"
# 1콜 최대 레코드 — 2026-08-02 실측(위 probe). 페이징 계획의 근거 상수이지 응답 검증용이 아니다.
DAILY_PAGE_MAX_ROWS = 100
_DEFAULT_MAX_PAGES = 10


def _finite_positive(value: float | None) -> float | None:
    if value is None or not math.isfinite(value) or value <= 0.0:
        return None
    return value


def parse_daily_bars(payload: dict) -> list[DailyBar]:
    """Parse output2 daily bars, chronological (oldest first). Skips malformed rows.

    A row is kept only when its date and all OHLC prices are finite and positive and
    its volume is finite and non-negative. Anything else is skipped with a log line —
    no fabricated bar enters the indicator window.

    Duplicate trading days are collapsed to the FIRST occurrence (a trading day has
    exactly one daily bar). Single-page payloads have none, so this is a no-op there;
    it exists because ``fetch_daily_history`` concatenates pages, and a duplicated
    boundary row would otherwise break the strictly-chronological ChartSeries contract.
    """
    rows = payload.get("output2") or []
    if not isinstance(rows, list):
        return []

    bars: list[DailyBar] = []
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        if len(date) != 8 or not date.isdigit():
            continue
        o = _finite_positive(_to_float(row.get("stck_oprc")))
        h = _finite_positive(_to_float(row.get("stck_hgpr")))
        low = _finite_positive(_to_float(row.get("stck_lwpr")))
        c = _finite_positive(_to_float(row.get("stck_clpr")))
        vol = _to_float(row.get("acml_vol"))
        if o is None or h is None or low is None or c is None:
            logger.warning("kis daily bar %s has unusable OHLC, skipping", date)
            continue
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            logger.warning("kis daily bar %s has unusable volume, skipping", date)
            continue
        issue = daily_bar_issue_values(o, h, low, c, vol)
        if issue is not None:
            logger.warning("kis daily bar %s rejected: %s", date, issue)
            continue
        bars.append(DailyBar(date=date, open=o, high=h, low=low, close=c, volume=vol))

    bars.sort(key=lambda b: b.date)  # KIS returns newest-first -> chronological
    deduped: list[DailyBar] = []
    seen: set[str] = set()
    for bar in bars:
        if bar.date in seen:
            continue
        seen.add(bar.date)
        deduped.append(bar)
    return deduped


def _require_yyyymmdd(label: str, value: str) -> None:
    if not isinstance(value, str) or len(value) != 8 or not value.isdigit():
        raise ValueError(f"{label} must be YYYYMMDD, got {value!r}")
    try:
        datetime.strptime(value, "%Y%m%d")
    except ValueError as exc:
        raise ValueError(f"{label} is not a real date: {value!r}") from exc


def build_daily_chart_params(
    symbol: str,
    *,
    start_yyyymmdd: str,
    end_yyyymmdd: str,
    market_div: str = "J",
    period_div: str = "D",
    adjusted_price: str = "0",
) -> dict[str, str]:
    """KIS inquire-daily-itemchartprice request params (the key set already live in V3).

    ``period_div`` D/W/M/Y selects daily/weekly/monthly/yearly aggregation server-side;
    V3 fetches D and resamples locally so every timeframe shares one bar provenance.

    ``adjusted_price``(FID_ORG_ADJ_PRC): 이 TR(FHKST03010100)은 **"0:수정주가 1:원주가"**다
    (KIS 공식 open-trading-api examples_llm/inquire_daily_itemchartprice 명세). 일자별시세
    FHKST01010400 의 "0:수정주가미반영 1:반영"과 **반대**이니 혼동 금지 — 기본 "0" = 수정주가.
    """
    return {
        "FID_COND_MRKT_DIV_CODE": market_div,
        "FID_INPUT_ISCD": symbol,
        "FID_INPUT_DATE_1": start_yyyymmdd,
        "FID_INPUT_DATE_2": end_yyyymmdd,
        "FID_PERIOD_DIV_CODE": period_div,
        "FID_ORG_ADJ_PRC": adjusted_price,
    }


def _oldest_row_date(rows: list) -> str | None:
    """Oldest YYYYMMDD in a raw output2 page, or None if no row carries a usable date.

    Derived from the RAW rows, not from parsed bars: a page whose OHLC is unusable still
    carries dates, and the cursor only needs the date to step past it.
    """
    oldest: str | None = None
    for row in rows:
        if not isinstance(row, dict):
            continue
        date = str(row.get("stck_bsop_date", "")).strip()
        if len(date) != 8 or not date.isdigit():
            continue
        if oldest is None or date < oldest:
            oldest = date
    return oldest


def _distinct_dates(rows: list) -> int:
    return len({
        str(row.get("stck_bsop_date", "")).strip()
        for row in rows
        if isinstance(row, dict)
        and len(str(row.get("stck_bsop_date", "")).strip()) == 8
        and str(row.get("stck_bsop_date", "")).strip().isdigit()
    })


def fetch_daily_history(
    fetch_page: Callable[[str, str], dict],
    *,
    start_yyyymmdd: str,
    end_yyyymmdd: str,
    target_bars: int,
    max_pages: int = _DEFAULT_MAX_PAGES,
) -> list[DailyBar]:
    """Page the KIS daily chart backwards into up to ``target_bars`` chronological bars.

    ``fetch_page(start, end) -> raw envelope`` is injected (network lives in the caller's
    binding; this stays pure and unit-testable). One call is capped at 100 rows
    (2026-08-02 probe), so N bars need ceil(N/100) calls. The cursor is the END date:
    after each page it steps to (oldest returned date - 1 calendar day), which the probe
    measured to be the exclusive boundary (0 duplicate rows). Paging stops at the first of:

      * ``target_bars`` distinct trading days accumulated (counted on RAW dates, so a page
        holding unusable-OHLC rows can leave the parsed series a few bars short of target),
      * an empty/absent ``output2`` page (no more listed history),
      * the page's oldest date at-or-below ``start_yyyymmdd`` (requested floor reached),
      * a page whose rows carry no parseable date (no safe cursor — stop, don't loop),
      * a cursor that failed to advance (defensive),
      * ``max_pages`` calls (hard bound on the call/rate-limit budget).

    Failure policy — the RECENT end is never silently truncated: an exception on the FIRST
    page propagates (no data at all is a real failure the caller must see), while a failure
    on a later page stops paging with a warning and returns the contiguous newest-first
    slice already collected. Older-page loss shortens history depth; it cannot punch a hole
    at the decision-relevant end, and dropping the whole series over it would be worse.

    The result is trimmed to the most recent ``target_bars`` days so the series length is a
    stated contract rather than a page-boundary artifact.
    """
    if target_bars < 1:
        raise ValueError(f"target_bars must be >= 1, got {target_bars}")
    if max_pages < 1:
        raise ValueError(f"max_pages must be >= 1, got {max_pages}")
    _require_yyyymmdd("start_yyyymmdd", start_yyyymmdd)
    _require_yyyymmdd("end_yyyymmdd", end_yyyymmdd)
    if start_yyyymmdd > end_yyyymmdd:
        raise ValueError("start_yyyymmdd must not be after end_yyyymmdd")

    all_rows: list = []
    cursor_end = end_yyyymmdd
    seen_cursors: set[str] = set()

    for page_index in range(max_pages):
        if cursor_end < start_yyyymmdd or cursor_end in seen_cursors:
            break
        seen_cursors.add(cursor_end)
        try:
            payload = fetch_page(start_yyyymmdd, cursor_end)
        except Exception as exc:
            if page_index == 0:
                raise
            logger.warning(
                "kis daily history page %d (end=%s) failed: %r; keeping %d rows already "
                "fetched (history shortened, recent end intact)",
                page_index, cursor_end, exc, len(all_rows),
            )
            break
        rows = payload.get("output2") if isinstance(payload, dict) else None
        if not isinstance(rows, list) or not rows:
            break
        all_rows.extend(rows)
        oldest = _oldest_row_date(rows)
        if oldest is None:
            logger.warning(
                "kis daily page (end=%s) had %d rows but no parseable date; stopping",
                cursor_end, len(rows),
            )
            break
        if _distinct_dates(all_rows) >= target_bars or oldest <= start_yyyymmdd:
            break
        cursor_end = (
            datetime.strptime(oldest, "%Y%m%d") - timedelta(days=1)
        ).strftime("%Y%m%d")

    bars = parse_daily_bars({"output2": all_rows})
    return bars[-target_bars:]
