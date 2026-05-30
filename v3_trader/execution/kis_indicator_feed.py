"""KisIndicatorFeed — IndicatorFeed (rvol/atr) over KIS daily bars (5D-2b-3 indicator slice).

The live entry gate needs two derived indicators a single price snapshot cannot carry:

  - ATR(14)  -> the risk sizer's initial stop distance.
  - RVOL     -> the activation engine's RVOL band.

Both are computed from COMPLETED daily bars (KIS inquire-daily-itemchartprice / FHKST03010100,
output2). Per the design decision (대표님, indicator slice):

  * The daily baseline (ATR14 + the 20-day average volume) is a once-per-day value, so it is
    fetched ONCE per (symbol, KR trading date) and cached. Ticks reuse the cache — no per-tick
    daily refetch, which keeps the call count inside KIS rate limits.
  * Today's volume (the RVOL numerator) is the LIVE inquire-price ``acml_vol`` — the same
    already-live-confirmed field KisDataFeed reads — NOT the daily endpoint's last (today) row,
    whose intraday inclusion in paper is unverified. The loop already pulls a PriceSnapshot each
    tick, so it injects ``today_volume`` and the feed makes no extra quote call; when None is
    passed (e.g. an isolated caller), the feed sources it itself.

Today's partial bar is EXCLUDED from the baseline window: if the daily endpoint returns a row
dated today, it is dropped before ATR/avg-volume so the baseline is strictly prior-day. This is
robust whether or not paper includes the partial bar.

Session-elapsed RVOL normalization (``session_normalize``, default on): today's volume is a
partial accumulation while the baseline is a full prior-day average, so within the KR session the
RVOL is divided by the fraction of the session elapsed — converting partial volume to a full-day
pace so the band is not biased low early / high late. Outside the session (pre-open, post-close,
weekend) the raw ratio is used. See the _SESSION_* constants (V2 surge_monitor parity).

DATA_STALE (entry-side freshness): if the newest COMPLETED bar is older than
``max_bar_staleness_days`` calendar days (a halted/delisted symbol or a stale feed), the baseline
is treated as unusable (atr/rvol -> None = no entry) and a one-shot alert fires. A stale-but-present
baseline must never silently size a live entry.

Honest-None throughout: any gap (KIS error, empty/short history, non-finite math, staleness)
yields None, which the loop maps to the no-entry path — never a fabricated indicator.
"""
from __future__ import annotations

import logging
import math
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime, time, timedelta
from zoneinfo import ZoneInfo

from common.utils.time_utils import MARKET_TIMEZONES, market_trading_date, utc_now
from v3_trader.execution.kis_client import KisApiError, KisReadOnlyClient
from v3_trader.execution.kis_daily_records import DailyBar, parse_daily_bars
from v3_trader.execution.kis_feed import _PRICE_PATH
from v3_trader.execution.kis_order_records import _finite_or_none, _to_float
from v3_trader.indicators import avg_volume, wilder_atr

logger = logging.getLogger(__name__)

_DAILY_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-itemchartprice"

# Calendar days of history to request. The baseline needs ~20 (avg vol) + 14 (ATR seed) + 1
# completed trading days ~= 35 sessions; at ~5 sessions/week that is ~50 calendar days. 80 gives
# a holiday/suspension safety margin without pulling an unbounded history.
_FETCH_CALENDAR_DAYS = 80

# Session-elapsed RVOL normalization (KR). Today's acml_vol is a PARTIAL accumulation, but the
# baseline is a FULL prior-day average — comparing them un-normalized makes RVOL read low early in
# the session and high late. Dividing by the fraction of the session elapsed converts the partial
# volume to a full-day PACE ("is today's volume running hot vs a normal day at this hour"). V2
# surge_monitor.py:1111-1114. The KR regular session (09:00-15:30 KST, acml_vol's final cutoff
# includes the closing call auction) is 390 minutes — the same length as the US session V2 used.
_KST = ZoneInfo(MARKET_TIMEZONES["KR"])
_SESSION_OPEN = time(9, 0)
_SESSION_CLOSE = time(15, 30)  # acml_vol's final daily cutoff (closing auction included)
_SESSION_MINUTES = 390.0
# Floor on the elapsed fraction: just after the open elapsed/390 is tiny, so without a floor a
# trickle of volume would explode to a huge RVOL. V2's 0.05 caps the early-session amplification.
_ELAPSED_FRAC_FLOOR = 0.05


@dataclass(frozen=True)
class _Baseline:
    """A symbol's once-per-day indicator baseline (cached per trading date)."""

    atr: float | None
    avg_volume: float | None
    last_completed_date: str | None  # YYYYMMDD of newest completed bar, or None if empty
    stale: bool                      # newest completed bar older than the staleness window


class KisIndicatorFeed:
    """IndicatorFeed over KIS daily bars + live inquire-price volume.

    Shares the read-only client (and thus its token manager / http) with KisDataFeed.
    ``now_fn`` and the cache make this deterministic under test.
    """

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        now_fn: Callable[[], datetime] = utc_now,
        atr_period: int = 14,
        vol_window: int = 20,
        max_bar_staleness_days: int = 6,
        session_normalize: bool = True,
        alert: Callable[[str], None] | None = None,
    ) -> None:
        self._client = client
        self._now_fn = now_fn
        self._atr_period = atr_period
        self._vol_window = vol_window
        self._max_staleness = max_bar_staleness_days
        self._session_normalize = session_normalize
        self._alert = alert
        self._tr_daily = client.config.tr_ids.daily_chart
        self._tr_price = client.config.tr_ids.price
        self._cache: dict[tuple[str, str], _Baseline] = {}
        self._stale_alerted: set[tuple[str, str]] = set()  # one-shot per (symbol, date)

    # -- public IndicatorFeed seam -------------------------------------------------

    def get_atr(self, symbol: str) -> float | None:
        return self._baseline(symbol).atr

    def get_rvol(self, symbol: str, today_volume: float | None = None) -> float | None:
        baseline = self._baseline(symbol)
        if baseline.avg_volume is None or baseline.avg_volume <= 0.0:
            return None
        vol = today_volume
        if vol is None:
            vol = self._fetch_today_volume(symbol)
        if vol is None or not math.isfinite(vol) or vol < 0.0:
            return None
        rvol = vol / baseline.avg_volume
        if self._session_normalize:
            frac = self._session_elapsed_frac()
            if frac is not None:  # in-session: convert partial volume to a full-day pace
                rvol = rvol / max(_ELAPSED_FRAC_FLOOR, frac)
        return rvol if math.isfinite(rvol) else None

    def _session_elapsed_frac(self) -> float | None:
        """Fraction of the KR regular session elapsed now, or None outside it (raw RVOL).

        None on weekends and before the open / at-or-after the close means "do not normalize"
        — outside continuous trading the partial-vs-full mismatch the normalization corrects
        does not apply (and entries are session-gated anyway). Within the session the fraction is
        ``min(1.0, elapsed_minutes / 390)``; the divide-side floor (_ELAPSED_FRAC_FLOOR) caps the
        early-session amplification.
        """
        now_kst = self._now_fn().astimezone(_KST)
        if now_kst.weekday() >= 5:  # weekend
            return None
        if not (_SESSION_OPEN <= now_kst.time() < _SESSION_CLOSE):
            return None
        elapsed_min = max(1.0, (now_kst.hour - 9) * 60 + now_kst.minute)
        return min(1.0, elapsed_min / _SESSION_MINUTES)

    # -- baseline cache ------------------------------------------------------------

    def _trading_date(self) -> str:
        return market_trading_date("KR", self._now_fn())  # YYYY-MM-DD

    def _baseline(self, symbol: str) -> _Baseline:
        key = (symbol, self._trading_date())
        cached = self._cache.get(key)
        if cached is not None:
            return cached
        baseline = self._fetch_baseline(symbol, key[1])
        self._cache[key] = baseline
        if baseline.stale:
            self._emit_stale_alert(key, baseline.last_completed_date)
        return baseline

    def _fetch_baseline(self, symbol: str, trading_date: str) -> _Baseline:
        td = trading_date.replace("-", "")  # YYYY-MM-DD -> YYYYMMDD (KIS param format)
        try:
            start = datetime.strptime(td, "%Y%m%d") - timedelta(days=_FETCH_CALENDAR_DAYS)
        except ValueError:
            return _Baseline(None, None, None, stale=False)
        params = {
            "FID_COND_MRKT_DIV_CODE": "J",
            "FID_INPUT_ISCD": symbol,
            "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
            "FID_INPUT_DATE_2": td,
            "FID_PERIOD_DIV_CODE": "D",
            "FID_ORG_ADJ_PRC": "0",
        }
        try:
            payload = self._client.query(tr_id=self._tr_daily, path=_DAILY_PATH, params=params)
        except KisApiError as exc:
            logger.warning("kis daily chart query failed for %s: %s", symbol, exc)
            return _Baseline(None, None, None, stale=False)

        bars = parse_daily_bars(payload)
        completed = _drop_todays_bar(bars, td)
        if not completed:
            return _Baseline(None, None, None, stale=False)

        last_date = completed[-1].date
        stale = self._is_stale(last_date, td)
        if stale:
            # Do not size an entry off a stale baseline; surface it rather than fabricate.
            return _Baseline(None, None, last_date, stale=True)

        return _Baseline(
            atr=wilder_atr(completed, self._atr_period),
            avg_volume=avg_volume(completed, self._vol_window),
            last_completed_date=last_date,
            stale=False,
        )

    def _is_stale(self, last_completed_date: str, trading_date_yyyymmdd: str) -> bool:
        try:
            last = datetime.strptime(last_completed_date, "%Y%m%d")
            today = datetime.strptime(trading_date_yyyymmdd, "%Y%m%d")
        except ValueError:
            return True  # unparseable date -> treat as stale (fail closed)
        return (today - last).days > self._max_staleness

    def _emit_stale_alert(self, key: tuple[str, str], last_date: str | None) -> None:
        if key in self._stale_alerted:
            return
        self._stale_alerted.add(key)
        msg = (
            f"DATA_STALE indicator baseline for {key[0]}: newest completed daily bar "
            f"{last_date or 'NONE'} older than {self._max_staleness}d as of {key[1]} — "
            f"entry indicators suppressed (no entry)"
        )
        logger.warning(msg)
        if self._alert is not None:
            self._alert(msg)

    # -- today's volume (RVOL numerator) ------------------------------------------

    def _fetch_today_volume(self, symbol: str) -> float | None:
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol}
        try:
            payload = self._client.query(tr_id=self._tr_price, path=_PRICE_PATH, params=params)
        except KisApiError as exc:
            logger.warning("kis price query (rvol volume) failed for %s: %s", symbol, exc)
            return None
        out = payload.get("output")
        if not isinstance(out, dict):
            return None
        return _finite_or_none(_to_float(out.get("acml_vol")))


def _drop_todays_bar(bars: list[DailyBar], trading_date_yyyymmdd: str) -> list[DailyBar]:
    """Exclude a bar dated today so the baseline is strictly completed (prior-day) bars.

    Robust to whether or not the paper daily endpoint includes today's partial bar: present ->
    dropped; absent -> no-op. ``bars`` is chronological (parse_daily_bars sorts ascending).
    """
    if bars and bars[-1].date == trading_date_yyyymmdd:
        return bars[:-1]
    return bars
