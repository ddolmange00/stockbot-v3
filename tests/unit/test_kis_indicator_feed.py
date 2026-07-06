"""Tests for KisIndicatorFeed (rvol/atr over KIS daily bars + live volume).

Drives the real KisReadOnlyClient.query path via httpx.MockTransport so field names,
TR_IDs and the rt_cd/normalization layer are exercised end-to-end (not stubbed).
"""
from __future__ import annotations

from datetime import UTC, datetime

import httpx

from engine.signals.indicator_feed.kis_indicator_feed import KisIndicatorFeed
from v3_trader.execution.kis_auth import KisTokenManager
from v3_trader.execution.kis_client import KisReadOnlyClient
from v3_trader.execution.kis_config import PAPER_TR_IDS, KisConfig

BASE = "https://openapivts.koreainvestment.com:29443"

# now -> KST 2026-05-29 (15:00) -> trading date 20260529.
_NOW = datetime(2026, 5, 29, 6, 0, tzinfo=UTC)


def _now():
    return _NOW


def _config():
    return KisConfig(
        env="paper", base_url=BASE, app_key="K", app_secret="S",
        account_no="12345678", account_pd="01", tr_ids=PAPER_TR_IDS, enable_trading=False,
    )


def _dbar(date, o, h, low, c, vol):
    return {
        "stck_bsop_date": date, "stck_oprc": str(o), "stck_hgpr": str(h),
        "stck_lwpr": str(low), "stck_clpr": str(c), "acml_vol": str(vol),
    }


# Four completed bars (chronological 25->28); ATR(period=2)=12.5, avg vol(window=3)=2000.
_COMPLETED = [
    _dbar("20260525", 100, 100, 100, 100, 500),
    _dbar("20260526", 105, 110, 90, 105, 1000),
    _dbar("20260527", 104, 108, 98, 104, 2000),
    _dbar("20260528", 110, 112, 102, 110, 3000),
]


def _daily_payload(bars_chrono):
    # KIS returns newest-first.
    return {"rt_cd": "0", "output2": list(reversed(bars_chrono))}


def _price_payload(acml_vol):
    return {"rt_cd": "0", "output": {"stck_prpr": "111", "acml_vol": str(acml_vol)}}


def _router(daily=None, price=None, daily_status=200):
    state = {"daily": 0, "price": 0}

    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-daily-itemchartprice" in path:
            state["daily"] += 1
            return httpx.Response(daily_status, json=daily)
        if "inquire-price" in path:
            state["price"] += 1
            return httpx.Response(200, json=price)
        return httpx.Response(404, json={"rt_cd": "404"})

    return httpx.MockTransport(handler), state


def _feed(transport, *, alert=None, **kw):
    cfg = _config()
    http = httpx.Client(transport=transport)
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None)
    now_fn = (lambda: now) if (now := kw.pop("now", None)) is not None else _now
    feed = KisIndicatorFeed(
        client, now_fn=now_fn, atr_period=2, vol_window=3, alert=alert, **kw
    )
    return feed, http


def test_get_atr_known_value():
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    try:
        assert feed.get_atr("005930") == 12.5
    finally:
        http.close()


def test_get_rvol_injected_volume_makes_no_price_call():
    transport, state = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, session_normalize=False)  # raw rvol
    try:
        assert feed.get_rvol("005930", today_volume=4000.0) == 2.0  # 4000 / 2000
        assert state["price"] == 0  # injected volume -> no duplicate quote
    finally:
        http.close()


def test_get_rvol_self_sources_volume_when_none():
    transport, state = _router(
        daily=_daily_payload(_COMPLETED), price=_price_payload(6000)
    )
    feed, http = _feed(transport, session_normalize=False)  # raw rvol
    try:
        assert feed.get_rvol("005930", today_volume=None) == 3.0  # 6000 / 2000
        assert state["price"] == 1
    finally:
        http.close()


def test_baseline_cached_single_daily_fetch():
    transport, state = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    try:
        feed.get_atr("005930")
        feed.get_atr("005930")
        feed.get_rvol("005930", today_volume=4000.0)
        assert state["daily"] == 1  # once per (symbol, trading date)
    finally:
        http.close()


def test_excludes_todays_partial_bar():
    # A today-dated bar (20260529) with absurd values must not enter the baseline.
    today_bar = _dbar("20260529", 999, 9999, 1, 999, 99999999)
    transport, _ = _router(daily=_daily_payload([*_COMPLETED, today_bar]))
    feed, http = _feed(transport, session_normalize=False)  # raw rvol
    try:
        assert feed.get_atr("005930") == 12.5  # unchanged: today's bar dropped
        assert feed.get_rvol("005930", today_volume=4000.0) == 2.0
    finally:
        http.close()


def test_stale_baseline_suppressed_and_alerts():
    stale_bars = [
        _dbar("20260427", 100, 100, 100, 100, 500),
        _dbar("20260428", 105, 110, 90, 105, 1000),
        _dbar("20260429", 104, 108, 98, 104, 2000),
        _dbar("20260430", 110, 112, 102, 110, 3000),  # newest = ~29d before 20260529
    ]
    alerts: list[str] = []
    transport, _ = _router(daily=_daily_payload(stale_bars))
    feed, http = _feed(transport, alert=alerts.append)
    try:
        assert feed.get_atr("005930") is None
        assert feed.get_rvol("005930", today_volume=4000.0) is None
        assert len(alerts) == 1 and "DATA_STALE" in alerts[0]
        # one-shot: a second read does not re-alert
        feed.get_atr("005930")
        assert len(alerts) == 1
    finally:
        http.close()


def test_kis_error_returns_none():
    transport, _ = _router(daily={"rt_cd": "1", "msg1": "boom"})
    feed, http = _feed(transport)
    try:
        assert feed.get_atr("005930") is None
        assert feed.get_rvol("005930", today_volume=4000.0) is None
    finally:
        http.close()


def test_short_history_yields_none():
    short = _COMPLETED[:2]  # 2 completed bars: too few for ATR(2) and avg-vol(3)
    transport, _ = _router(daily=_daily_payload(short))
    feed, http = _feed(transport)
    try:
        assert feed.get_atr("005930") is None
        assert feed.get_rvol("005930", today_volume=4000.0) is None  # avg None -> None
    finally:
        http.close()


def test_empty_daily_yields_none():
    transport, _ = _router(daily={"rt_cd": "0", "output2": []})
    feed, http = _feed(transport)
    try:
        assert feed.get_atr("005930") is None
        assert feed.get_rvol("005930", today_volume=4000.0) is None
    finally:
        http.close()


# -- session-elapsed RVOL normalization (avg vol baseline = 2000; raw rvol of vol 2000 = 1.0) ----

def test_session_normalize_midsession_half():
    # 12:15 KST = 195 min elapsed -> frac 0.5 -> rvol 1.0 / 0.5 = 2.0
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 2.0
    finally:
        http.close()


def test_session_normalize_early_session_floor():
    # 09:01 KST = 1 min elapsed -> frac ~0.0026, floored to 0.05 -> rvol 1.0 / 0.05 = 20.0
    now = datetime(2026, 5, 29, 0, 1, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 20.0
    finally:
        http.close()


def test_session_normalize_premarket_is_raw():
    # 08:00 KST (before open) -> no normalization -> raw 1.0
    now = datetime(2026, 5, 28, 23, 0, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 1.0
    finally:
        http.close()


def test_session_normalize_after_close_is_raw():
    # 16:00 KST (>= 15:30 close) -> no normalization -> raw 1.0
    now = datetime(2026, 5, 29, 7, 0, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 1.0
    finally:
        http.close()


# -- R6-C: optional holiday-calendar injection into _session_elapsed_frac (default None) --


class _StubCalendar:
    def __init__(self, verdict):  # bool | None
        self._verdict = verdict
        self.seen: list[str] = []

    def is_open_day(self, yyyymmdd: str):
        self.seen.append(yyyymmdd)
        return self._verdict


def test_session_elapsed_frac_calendar_none_byte_identical():
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)  # mid-session
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed._session_elapsed_frac(calendar=None) == feed._session_elapsed_frac()
        assert feed._session_elapsed_frac() == 0.5  # 195 min / 390 (byte-identical compute)
    finally:
        http.close()


def test_session_elapsed_frac_confirmed_holiday_none():
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)  # Fri in-window (KST 12:15)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        cal = _StubCalendar(False)
        assert feed._session_elapsed_frac(calendar=cal) is None
        assert cal.seen == ["20260529"]
    finally:
        http.close()


def test_session_elapsed_frac_unknown_calendar_falls_back():
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed._session_elapsed_frac(calendar=_StubCalendar(None)) == 0.5
    finally:
        http.close()


def test_session_normalize_weekend_is_raw():
    # Saturday 12:00 KST -> no normalization -> raw 1.0
    now = datetime(2026, 5, 30, 3, 0, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 1.0
    finally:
        http.close()


def test_session_normalize_disabled_is_raw():
    # Mid-session but the flag is off -> raw 1.0
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now, session_normalize=False)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 1.0
    finally:
        http.close()


# --------------------------------------------------------------------------- #
# M3 (audit 2026-06-10): a failed baseline fetch must NOT be day-cached
# --------------------------------------------------------------------------- #

def _flip_router(box):
    """Router whose daily-chart body is read from a mutable box (simulate KIS down -> recovered)."""
    def handler(request: httpx.Request) -> httpx.Response:
        path = request.url.path
        if path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-daily-itemchartprice" in path:
            box["calls"] = box.get("calls", 0) + 1
            return httpx.Response(200, json=box["daily"])
        if "inquire-price" in path:
            return httpx.Response(200, json=_price_payload(4000))
        return httpx.Response(404, json={"rt_cd": "404"})

    return httpx.MockTransport(handler)


def test_baseline_transient_failure_not_day_cached_and_recovers():
    """A KIS error on the symbol's first baseline fetch must not suppress atr/rvol for the whole
    trading date: within the cooldown no refetch, past it the fetch retries, and a recovered feed
    yields the real ATR the SAME day (then day-caches the success)."""
    from datetime import timedelta

    box = {"daily": {"rt_cd": "1", "msg1": "boom"}}
    clock = {"now": _NOW}
    cfg = _config()
    http = httpx.Client(transport=_flip_router(box))
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None)
    feed = KisIndicatorFeed(
        client, now_fn=lambda: clock["now"], atr_period=2, vol_window=3, retry_cooldown_s=60.0,
    )
    try:
        assert feed.get_atr("005930") is None
        assert box["calls"] == 1
        clock["now"] = _NOW + timedelta(seconds=30)   # within cooldown -> no refetch
        assert feed.get_atr("005930") is None
        assert box["calls"] == 1

        box["daily"] = _daily_payload(_COMPLETED)      # KIS recovers
        clock["now"] = _NOW + timedelta(seconds=61)    # past cooldown -> refetch
        assert feed.get_atr("005930") == 12.5
        assert box["calls"] == 2
        feed.get_atr("005930")                         # success day-cached: no third call
        assert box["calls"] == 2
    finally:
        http.close()


def test_baseline_consecutive_failures_escalate_once_per_key():
    """After fail_alert_threshold consecutive failed fetches for a symbol the feed fires ONE
    per-(symbol, date) operator alert."""
    from datetime import timedelta

    alerts: list[str] = []
    box = {"daily": {"rt_cd": "1", "msg1": "down"}}
    clock = {"now": _NOW}
    cfg = _config()
    http = httpx.Client(transport=_flip_router(box))
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None)
    feed = KisIndicatorFeed(
        client, now_fn=lambda: clock["now"], atr_period=2, vol_window=3,
        retry_cooldown_s=1.0, fail_alert_threshold=3, fail_global_gate_s=0.0,
        alert=alerts.append,
    )
    try:
        for _ in range(6):
            assert feed.get_atr("005930") is None
            clock["now"] = clock["now"] + timedelta(seconds=2)
        # exponential backoff (1s, 2s, 4s, ...) -> not every loop refetches, but >=3 attempts land
        assert box["calls"] >= 3
        assert len(alerts) == 1
        assert "FAILING" in alerts[0]
    finally:
        http.close()


def test_feed_wide_failure_gate_bounds_blocking_attempts():
    """deep-review MAJOR (tick stall): after ANY failed fetch, other symbols' uncached baselines
    must NOT each fire their own blocking attempt in the same window — at most one failed fetch
    per gate window across the whole feed (a timeout-mode attempt blocks the order tick ~46s)."""
    from datetime import timedelta

    box = {"daily": {"rt_cd": "1", "msg1": "down"}}
    clock = {"now": _NOW}
    cfg = _config()
    http = httpx.Client(transport=_flip_router(box))
    tokens = KisTokenManager(cfg, http)
    client = KisReadOnlyClient(cfg, tokens, http, sleep_fn=lambda _s: None)
    feed = KisIndicatorFeed(
        client, now_fn=lambda: clock["now"], atr_period=2, vol_window=3,
        retry_cooldown_s=60.0, fail_global_gate_s=20.0,
    )
    try:
        assert feed.get_atr("005930") is None
        assert box["calls"] == 1
        # same tick window: a DIFFERENT symbol is gated (no second blocking attempt)
        assert feed.get_atr("000660") is None
        assert feed.get_atr("035720") is None
        assert box["calls"] == 1
        # past the gate: the next symbol may attempt (and the gate re-arms on failure)
        clock["now"] = _NOW + timedelta(seconds=21)
        assert feed.get_atr("000660") is None
        assert box["calls"] == 2
        # recovery lifts the gate: a success clears it and is day-cached
        box["daily"] = _daily_payload(_COMPLETED)
        clock["now"] = _NOW + timedelta(seconds=42)
        assert feed.get_atr("035720") == 12.5
        assert feed._fail_gate_until is None
    finally:
        http.close()
