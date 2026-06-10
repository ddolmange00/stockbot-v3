"""KOSPI market-regime feed over KIS index daily bars (slice 2 — kospi_trend_ok data).

Fetches the KOSPI index daily chart (inquire-daily-indexchartprice / FHKUP03500100) once per
KR trading date, drops today's partial bar, and computes the KospiRegime (price / ma20 /
20-day return) that the kospi_trend_ok activation condition consumes.

Mirrors KisIndicatorFeed's discipline:
  * once-per-trading-date cache (one index fetch per day, not per tick / per candidate),
  * today's partial bar EXCLUDED (regime math uses completed bars only),
  * staleness guard (newest completed bar older than N calendar days -> None + one-shot alert),
  * honest-None on KIS error / short history / non-finite (never a fabricated regime).

Unlike KisIndicatorFeed this is MARKET-WIDE: a single regime for the whole market, so there is
no per-symbol key — the loop computes one regime per tick and injects it into every candidate's
signals (kospi_price / kospi_ma20 / kospi_return_20d_pct).
"""
from __future__ import annotations

import logging
from collections.abc import Callable
from datetime import datetime, timedelta

from common.utils.time_utils import market_trading_date, utc_now
from v3_trader.activation.kospi_regime import KospiRegime, compute_kospi_regime
from v3_trader.execution.kis_client import KisApiError, KisReadOnlyClient
from v3_trader.execution.kis_index_records import parse_index_daily_bars

logger = logging.getLogger(__name__)

_INDEX_PATH = "/uapi/domestic-stock/v1/quotations/inquire-daily-indexchartprice"
_KOSPI_ISCD = "0001"          # KOSPI composite index (FID_INPUT_ISCD)
_FETCH_CALENDAR_DAYS = 80     # ~55 trading days >> the 21 needed; covers holidays/weekends
_MA_WINDOW = 20
_RETRY_COOLDOWN_S = 60.0      # failed-fetch retry cadence (bounded KIS load, not per-tick)
_RETRY_COOLDOWN_MAX_S = 600.0  # exponential-backoff ceiling (deep-review MAJOR: a timeout-mode
#                                outage costs ~46s of BLOCKING tick time per attempt — fixed 60s
#                                retries would stall the stop-check cadence all session; backoff
#                                bounds the steady-state stall to ~1 attempt / 10 min)
_FAIL_ALERT_THRESHOLD = 3     # consecutive failures before the one-shot per-date escalation


class KospiRegimeFeed:
    """Live KOSPI regime (price / ma20 / 20d return), cached once per KR trading date.

    Only a COMPUTED regime is day-cached. A failed fetch (KIS transient, short/empty payload,
    stale history) is NEVER cached for the trading date — it returns honest-None now and retries
    after ``retry_cooldown_s`` (audit 2026-06-10 M3: a single 09:00 ConnectTimeout used to pin
    regime=None for the whole session -> kospi_trend_ok NA -> zero entries all day, silently).
    After ``fail_alert_threshold`` consecutive failures a one-shot per-date alert escalates so
    the operator can tell "feed is down" apart from "regime genuinely FAIL".
    """

    def __init__(
        self,
        client: KisReadOnlyClient,
        *,
        index_iscd: str = _KOSPI_ISCD,
        ma_window: int = _MA_WINDOW,
        max_bar_staleness_days: int = 11,
        retry_cooldown_s: float = _RETRY_COOLDOWN_S,
        fail_alert_threshold: int = _FAIL_ALERT_THRESHOLD,
        now_fn: Callable[[], datetime] = utc_now,
        alert: Callable[[str], None] | None = None,
    ) -> None:
        self._client = client
        self._iscd = index_iscd
        self._window = ma_window
        self._max_staleness = max_bar_staleness_days
        self._retry_cooldown_s = retry_cooldown_s
        self._fail_alert_threshold = fail_alert_threshold
        self._now_fn = now_fn
        self._alert = alert
        self._tr = client.config.tr_ids.index_chart
        self._cache: dict[str, KospiRegime] = {}  # successes ONLY (failures retry, never pinned)
        self._stale_alerted: set[str] = set()  # one-shot per trading date
        self._fail_alerted: set[str] = set()   # one-shot per trading date (transient escalation)
        self._fail_date: str | None = None
        self._fail_count = 0
        self._retry_at: datetime | None = None

    def get_regime(self) -> KospiRegime | None:
        """The current KOSPI regime, or None if uncomputable (success cached per trading date)."""
        td = self._trading_date()  # YYYY-MM-DD
        cached = self._cache.get(td)
        if cached is not None:
            return cached
        if self._fail_date is not None and self._fail_date != td:
            # Trading-date rollover: yesterday's failure streak must not gate or alert today.
            self._fail_date = None
            self._fail_count = 0
            self._retry_at = None
        now = self._now_fn()
        if self._retry_at is not None and now < self._retry_at:
            return None  # cooling down after a failed fetch — honest-None, retried soon
        regime = self._fetch_regime(td)
        if regime is None:
            self._fail_date = td
            self._fail_count += 1
            # Exponential backoff: 60s, 120s, 240s, ... capped at 600s. A failed fetch BLOCKS the
            # single-threaded order tick (timeout-mode ~46s) — a fixed cadence would re-stall the
            # synthetic-stop checks every minute for the outage's whole duration.
            cooldown = min(
                self._retry_cooldown_s * (2.0 ** (self._fail_count - 1)), _RETRY_COOLDOWN_MAX_S
            )
            self._retry_at = now + timedelta(seconds=cooldown)
            if self._fail_count >= self._fail_alert_threshold:
                self._emit_unavailable_alert(td)
            return None
        self._fail_date = None
        self._fail_count = 0
        self._retry_at = None
        self._cache[td] = regime
        return regime

    def _trading_date(self) -> str:
        return market_trading_date("KR", self._now_fn())  # YYYY-MM-DD

    def _fetch_regime(self, trading_date: str) -> KospiRegime | None:
        td = trading_date.replace("-", "")  # YYYY-MM-DD -> YYYYMMDD (KIS param format)
        try:
            start = datetime.strptime(td, "%Y%m%d") - timedelta(days=_FETCH_CALENDAR_DAYS)
        except ValueError:
            return None
        params = {
            "FID_COND_MRKT_DIV_CODE": "U",   # U = 업종/지수
            "FID_INPUT_ISCD": self._iscd,
            "FID_INPUT_DATE_1": start.strftime("%Y%m%d"),
            "FID_INPUT_DATE_2": td,
            "FID_PERIOD_DIV_CODE": "D",
        }
        try:
            payload = self._client.query(tr_id=self._tr, path=_INDEX_PATH, params=params)
        except KisApiError as exc:
            logger.warning("kis index chart query failed: %s", exc)
            return None

        bars = parse_index_daily_bars(payload)
        # Exclude today's partial bar: on a trading day the latest row is intraday and must not
        # enter the completed-bar regime window. On a holiday no today-row exists -> nothing dropped.
        completed = [b for b in bars if b.date != td]
        if len(completed) < self._window + 1:
            return None

        last_date = completed[-1].date
        if self._is_stale(last_date, td):
            # Do not gate entries off a stale regime; surface it rather than fabricate.
            self._emit_stale_alert(td, last_date)
            return None

        closes = [b.close for b in completed]
        return compute_kospi_regime(closes, window=self._window)

    def _is_stale(self, last_completed_date: str, trading_date_yyyymmdd: str) -> bool:
        # ⚠️ CALENDAR-DAY approximation, not trading-day. The default (11) covers KR long-holiday
        # clusters (Chuseok/Seollal + adjacent weekend + temp holiday ran ~8-10 cal days in 2025)
        # so the first session back isn't falsely starved of a regime. The proper fix is a KR
        # trading-day calendar (the discord side uses a KOSPI-1001 by_date calendar; the trader has
        # no such infra yet). Tracked in PHASES (kospi_trend_ok follow-up). Beyond the window we
        # still fail to None (stale -> kospi_trend_ok NA -> conservative no-entry), so a too-large
        # window risks entering on a dead-feed stale regime — hence not set arbitrarily high.
        try:
            last = datetime.strptime(last_completed_date, "%Y%m%d")
            ref = datetime.strptime(trading_date_yyyymmdd, "%Y%m%d")
        except ValueError:
            return False
        return (ref - last).days > self._max_staleness

    def _emit_unavailable_alert(self, trading_date: str) -> None:
        if trading_date in self._fail_alerted:
            return
        self._fail_alerted.add(trading_date)
        msg = (
            f"KOSPI regime feed FAILING: {self._fail_count} consecutive failed fetches on "
            f"{trading_date} — kospi_trend_ok stays NA (no new entries) until the feed recovers. "
            f"Retrying every {self._retry_cooldown_s:.0f}s; operator: check KIS connectivity."
        )
        logger.critical(msg)
        if self._alert is not None:
            self._alert(msg)

    def _emit_stale_alert(self, trading_date_yyyymmdd: str, last_date: str) -> None:
        if trading_date_yyyymmdd in self._stale_alerted:
            return
        self._stale_alerted.add(trading_date_yyyymmdd)
        msg = (
            f"KOSPI regime stale: newest completed index bar {last_date} is more than "
            f"{self._max_staleness} calendar days before {trading_date_yyyymmdd}"
        )
        logger.warning(msg)
        if self._alert is not None:
            self._alert(msg)
