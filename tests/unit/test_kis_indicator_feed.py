"""Tests for KisIndicatorFeed (rvol/atr over KIS daily bars + live volume).

Drives the real KisReadOnlyClient.query path via httpx.MockTransport so field names,
TR_IDs and the rt_cd/normalization layer are exercised end-to-end (not stubbed).
"""
from __future__ import annotations

from datetime import UTC, datetime

import httpx

from stockbot.markets.kr.feed.kis_indicator_feed import KisIndicatorFeed
from stockbot.shared.kis.auth import KisTokenManager
from stockbot.shared.kis.client import KisReadOnlyClient
from stockbot.shared.kis.config import PAPER_TR_IDS, KisConfig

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


def test_get_rvol_passes_the_injected_calendar_so_a_holiday_is_not_normalized():
    """DK-7 잔여: ``calendar`` 인자는 있었지만 유일 호출부(get_rvol)가 미주입 = dead 게이트였다.

    휴장 평일 장중 시각에는 "세션 경과분"이라는 개념이 없는데도 그 분수로 나눠 RVOL 을 최대
    1/floor(=20배)까지 부풀렸다. 확정 휴장이면 정규화를 끄고 raw 비율을 낸다(주말과 동일 취급).
    """
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)  # KST 12:15 = 세션 절반(정규화 시 2.0)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    cal = _StubCalendar(False)
    feed, http = _feed(transport, now=now, calendar=cal)
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 1.0  # raw (정규화 없음)
        assert cal.seen == ["20260529"]
    finally:
        http.close()


def test_get_rvol_normalizes_on_a_confirmed_open_day():
    """개장 확정일은 기존 정규화 그대로 — 게이트가 과차단이 아님을 같은 자리에서 고정."""
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport, now=now, calendar=_StubCalendar(True))
    try:
        assert feed.get_rvol("005930", today_volume=2000.0) == 2.0  # 1.0 / 0.5
    finally:
        http.close()


def test_get_rvol_keeps_normalizing_when_the_calendar_is_unknown_or_broken():
    """모름(None)·미주입·조회예외는 기존 요일-only 동작(날조 0 · 캘린더 결함이 지표를 죽이지 않음)."""
    now = datetime(2026, 5, 29, 3, 15, tzinfo=UTC)

    class _RaisingCalendar:
        def is_open_day(self, yyyymmdd: str):
            raise RuntimeError("date out of calendar bounds")

    for calendar in (None, _StubCalendar(None), _RaisingCalendar()):
        transport, _ = _router(daily=_daily_payload(_COMPLETED))
        feed, http = _feed(transport, now=now, calendar=calendar)
        try:
            assert feed.get_rvol("005930", today_volume=2000.0) == 2.0
        finally:
            http.close()


def test_live_runtimes_wire_a_trading_day_calendar_into_the_indicator_feed():
    """소비자 배선 회귀 락: 러너 두 조립 지점이 합성 캘린더를 피드에 실제로 넘긴다.

    생산자(파라미터)만 만들고 호출부를 배선하지 않은 것이 이 결함의 정체였으므로, 배선 자체를
    정적으로 고정한다(라이브 KIS 조립을 테스트에서 돌릴 수 없어 AST 로 확인).
    """
    import ast
    from pathlib import Path

    root = Path(__file__).resolve().parents[2] / "stockbot" / "app" / "runtime"
    for name in ("observe_loop.py", "order_loop.py"):
        tree = ast.parse((root / name).read_text(encoding="utf-8"), filename=name)
        calls = [
            node for node in ast.walk(tree)
            if isinstance(node, ast.Call)
            and isinstance(node.func, ast.Name)
            and node.func.id == "KisIndicatorFeed"
        ]
        assert calls, f"{name}: KisIndicatorFeed 조립 지점이 사라졌다(가드 드리프트)"
        for call in calls:
            keywords = {kw.arg: kw.value for kw in call.keywords}
            assert "calendar" in keywords, f"{name}: 지표 피드에 거래일 캘린더 미주입"
            assert isinstance(keywords["calendar"], ast.Name)
            assert keywords["calendar"].id == "trading_calendar", (
                f"{name}: 새 캘린더를 만들지 말고 프로세스가 이미 구성한 것을 넘긴다"
            )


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


# ── W1-C6: 확정 분봉 버퍼 (get_intraday_confirmed_bars) ─────────────────────────────
def _mbar(hhmm: str, o: float, h: float, low: float, c: float):
    """KST 2026-05-29 분봉 stub (MinuteBar)."""
    from stockbot.markets.kr.calendar.market_session import KST
    from stockbot.markets.kr.feed.kis_minute_records import MinuteBar

    hh, mm = int(hhmm[:2]), int(hhmm[2:])
    return MinuteBar(
        timestamp=datetime(2026, 5, 29, hh, mm, tzinfo=KST),
        open=o, high=h, low=low, close=c, volume=1000.0,
    )


def _ms(*bars, **kw):
    """MinuteSeries stub — fetch_intraday_minute_series 의 실제 반환 계약(W3-T5).

    기본값 = 완결(요청 floor 도달). 절단 케이스는 ``truncation_reason``/``truncated_at`` 를 넘긴다.
    """
    from stockbot.markets.kr.feed.kis_minute_records import MinuteSeries

    return MinuteSeries(bars=tuple(bars), **kw)


def test_confirmed_bars_drops_forming_current_minute():
    # fetch 시점 = KST 15:00(_NOW) → 15:00 봉은 forming(미완성) = drop, 14:58/14:59 는 확정.
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    try:
        feed._intraday_bars = lambda _sym: (_NOW, (  # type: ignore[assignment]
            _mbar("1458", 100, 101, 99.5, 100.5),
            _mbar("1459", 100.5, 101, 100, 100.8),
            _mbar("1500", 100.8, 200, 100, 199.0),  # 현재 분(미완성) — lookahead 방지 drop
        ))
        bars = feed.get_intraday_confirmed_bars("005930")
        assert bars is not None
        assert [b.timestamp.strftime("%H%M") for b in bars] == ["1458", "1459"]
    finally:
        http.close()


def test_confirmed_bars_none_when_all_forming():
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    try:
        feed._intraday_bars = (  # type: ignore[assignment]
            lambda _sym: (_NOW, (_mbar("1500", 100, 101, 99, 100.5),))
        )
        assert feed.get_intraday_confirmed_bars("005930") is None  # 확정봉 0 → None
    finally:
        http.close()


def test_confirmed_bars_capped_to_buffer_bound():
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    try:
        many = tuple(_mbar(f"09{m:02d}", 100, 101, 99, 100.5) for m in range(0, 50))  # 50 확정봉
        feed._intraday_bars = lambda _sym: (_NOW, many)  # type: ignore[assignment]
        bars = feed.get_intraday_confirmed_bars("005930")
        assert bars is not None and len(bars) == feed._bars_buffer_cap  # 상한(메모리 bound)
    finally:
        http.close()


def test_confirmed_bars_no_forming_promotion_across_minute_boundary(monkeypatch):
    """S3 lock: TTL 캐시 재사용 중 분 경계를 넘어도 fetch 시점 forming 봉이 확정으로 승격되지 않는다.

    14:59:30 fetch → 14:59 봉 = forming(drop). 15:00:10(TTL 창 내·분 경계 이후) 재호출 시에도 14:59 봉은
    여전히 제외(fetch-시점 기준 고정) — stale-partial close 소비 차단. TTL 만료 후 재fetch 하면 그때의
    fresh 확정 close 로 포함."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST
    from stockbot.shared.kis.auth import KisTokenManager as _TM
    from stockbot.shared.kis.client import KisReadOnlyClient as _RC

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 59, 30, tzinfo=KST)}
    cfg = _config()
    http = httpx.Client(transport=transport)
    client = _RC(cfg, _TM(cfg, http), http, sleep_fn=lambda _s: None)
    feed = KisIndicatorFeed(
        client, now_fn=lambda: clock["now"], atr_period=2, vol_window=3
    )
    calls = {"n": 0}

    def _fake_fetch(_client, _symbol, **_kw):
        calls["n"] += 1
        if calls["n"] == 1:  # 14:59:30 시점 — 14:59 봉 = partial close(100.1)
            return _ms(_mbar("1458", 100, 101, 99.5, 100.5), _mbar("1459", 100.5, 101, 100, 100.1))
        # TTL 후 재fetch — 14:59 봉 확정 close(100.9)
        return _ms(_mbar("1458", 100, 101, 99.5, 100.5), _mbar("1459", 100.5, 101, 100, 100.9))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        bars1 = feed.get_intraday_confirmed_bars("005930")
        assert bars1 is not None
        assert [b.timestamp.strftime("%H%M") for b in bars1] == ["1458"]  # 14:59 = forming
        # 분 경계 넘어 TTL 창 내 재사용: 14:59 승격 금지(fetch-시점 고정)
        clock["now"] = clock["now"] + timedelta(seconds=40)  # 15:00:10, TTL(90s) 내
        bars2 = feed.get_intraday_confirmed_bars("005930")
        assert bars2 is not None
        assert [b.timestamp.strftime("%H%M") for b in bars2] == ["1458"]  # 승격 없음
        assert calls["n"] == 1  # 캐시 재사용(추가 fetch 0)
        # TTL 만료 → 재fetch → fresh 확정 close 로 14:59 포함
        clock["now"] = clock["now"] + timedelta(seconds=120)  # 15:02:10, TTL 밖
        bars3 = feed.get_intraday_confirmed_bars("005930")
        assert bars3 is not None
        assert [b.timestamp.strftime("%H%M") for b in bars3] == ["1458", "1459"]
        assert bars3[-1].close == 100.9  # stale-partial(100.1) 아닌 fresh 확정 close
        assert calls["n"] == 2
    finally:
        http.close()


def test_confirmed_bars_and_swing_low_share_one_fetch(monkeypatch):
    # rate-limit: swing_low + confirmed_bars 가 동일 TTL 캐시(_intraday_bars) 공유 = fetch 1콜.
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    calls = {"n": 0}

    def _fake_fetch(_client, _symbol, **_kw):
        calls["n"] += 1
        return _ms(_mbar("1455", 100, 101, 99.5, 100.5), _mbar("1456", 100.5, 101, 100, 100.8))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        feed.get_intraday_swing_low("005930")
        feed.get_intraday_confirmed_bars("005930")
        assert calls["n"] == 1  # 두 소비자·단일 fetch(TTL 창 내)
    finally:
        http.close()


def test_confirmed_bars_fail_soft_none(monkeypatch):
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)

    def _boom(*_a, **_k):
        raise RuntimeError("kis down")

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _boom
    )
    try:
        assert feed.get_intraday_confirmed_bars("005930") is None  # fail-soft(세션 스칼라 degrade)
        assert feed.get_intraday_swing_low("005930") is None
    finally:
        http.close()


# ════════════ F-4(PLAN §6-1): TTL 만료 = 풀 재페이지네이션 → 증분 fetch (자기무력화 루프 해소) ════════════
#
# 자기무력화: 틱 길이 > TTL(90s) 이면 매 틱 전 포지션이 TTL 미스 → 09:00 소급 ~13콜을 매 틱 지불
# (상각 0) → 틱이 더 길어짐(양성 피드백·N>=2 에서 상시 미스). 근본 수정 = TTL 미스여도 **당일 캐시가
# 있으면 마지막 캐시 봉 시각을 stop_at 으로 증분 fetch**(대개 1콜=30봉) 후 병합 — 풀 페이지백은
# 첫 fetch·날짜 넘김에만. 콜 수가 틱 길이와 무관해져 루프가 끊긴다.


def test_f4_ttl_expiry_fetches_incrementally_from_last_cached_bar(monkeypatch):
    """TTL 만료 + 당일 캐시 → stop_at = 마지막 캐시 봉 시각(풀 090000 아님) + 병합(신규 우선)."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 59, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    stops: list = []

    def _fake_fetch(_client, _symbol, **kw):
        stops.append(kw.get("stop_at_hhmmss"))
        if len(stops) == 1:  # 첫 fetch = 풀
            return _ms(_mbar("1457", 100, 101, 99.5, 100.2), _mbar("1458", 100.2, 101, 100, 100.5))
        # 증분 — stop_at 이전 봉(1458 재전송·확정 close 로 갱신) + 신규 봉
        return _ms(_mbar("1458", 100.2, 101, 100, 100.7), _mbar("1459", 100.7, 102, 100.5, 101.0))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        _ts, bars1 = feed._intraday_bars("005930")
        assert stops == ["090000"], "첫 fetch 는 풀 페이지백"
        assert bars1 is not None and len(bars1) == 2

        clock["now"] = clock["now"] + timedelta(seconds=120)  # TTL(90s) 만료
        _ts2, bars2 = feed._intraday_bars("005930")
        assert stops[1] == "145800", f"증분 anchor 가 마지막 캐시 봉 시각이어야: {stops}"
        assert bars2 is not None
        assert [b.timestamp.strftime("%H%M") for b in bars2] == ["1457", "1458", "1459"]
        assert bars2[1].close == 100.7, "겹친 봉은 신규 fetch 우선(fetch 당시 forming 정정)"
    finally:
        http.close()


def test_f4_incremental_empty_keeps_cache(monkeypatch):
    """증분 결과 빈 리스트(새 확정봉 없음) → 캐시 봉 유지(None 으로 지우지 않는다)."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 59, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    calls = {"n": 0}

    def _fake_fetch(_client, _symbol, **_kw):
        calls["n"] += 1
        if calls["n"] == 1:
            return _ms(_mbar("1458", 100, 101, 99.5, 100.5))
        return _ms()  # 증분: 새 봉 없음

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        feed._intraday_bars("005930")
        clock["now"] = clock["now"] + timedelta(seconds=120)
        _ts, bars = feed._intraday_bars("005930")
        assert bars is not None and len(bars) == 1, "빈 증분이 캐시를 지우면 안 된다"
        assert calls["n"] == 2
    finally:
        http.close()


def test_f4_cross_date_cache_full_refetch(monkeypatch):
    """캐시 마지막 봉이 다른 거래일 → 증분 금지·풀 페이지백(어제 봉을 오늘 시리즈에 병합 금지)."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 15, 20, 0, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    stops: list = []

    def _fake_fetch(_client, _symbol, **kw):
        stops.append(kw.get("stop_at_hhmmss"))
        return _ms(_mbar("1519", 100, 101, 99.5, 100.5))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        feed._intraday_bars("005930")
        clock["now"] = clock["now"] + timedelta(days=1)  # 다음 날
        feed._intraday_bars("005930")
        assert stops == ["090000", "090000"], f"날짜 넘김은 풀 재fetch 여야: {stops}"
    finally:
        http.close()


def test_f4_empty_incremental_does_not_promote_forming_bar(monkeypatch):
    """검수 MAJOR #4 잠금: 빈 증분이 fetched_at 을 전진시켜 forming 봉을 승격하면 안 된다.

    T1=14:58:30 풀 fetch — 14:58 봉 = forming(partial close 100.1) → confirmed 제외.
    T2=15:00:10 TTL 만료·증분이 transient 로 **빈 리스트** 반환. 마지막 캐시 봉(14:58)이
    재전송·정정되지 않았으므로 확정 기준 시각은 전진하면 안 되고, 14:58@100.1(stale partial)이
    confirmed 로 새어 들어가면 C1c 리테스트 확증이 거짓 트리거를 소비한다.
    """
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 58, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    calls = {"n": 0}

    def _fake_fetch(_client, _symbol, **_kw):
        calls["n"] += 1
        if calls["n"] == 1:  # 14:58 봉 = fetch 당시 forming(partial close)
            return _ms(_mbar("1457", 100, 101, 99.5, 100.4), _mbar("1458", 100.4, 101, 100, 100.1))
        return _ms()  # 증분 transient: 빈 output2

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        bars1 = feed.get_intraday_confirmed_bars("005930")
        assert [b.timestamp.strftime("%H%M") for b in (bars1 or ())] == ["1457"]

        clock["now"] = clock["now"] + timedelta(seconds=100)  # 15:00:10 — TTL 만료·분 경계 넘음
        bars2 = feed.get_intraday_confirmed_bars("005930")
        assert calls["n"] == 2
        assert [b.timestamp.strftime("%H%M") for b in (bars2 or ())] == ["1457"], (
            "빈 증분 후 14:58 stale-partial(100.1) 이 confirmed 로 승격됐다 — fetched_at 전진 결함"
        )
    finally:
        http.close()


def test_f4_empty_incremental_retries_next_call(monkeypatch):
    """빈 증분 = 확정 기준 미전진 → TTL 관점에서 여전히 만료 → 다음 호출이 재시도(1콜·저렴)."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 58, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    calls = {"n": 0}

    def _fake_fetch(_client, _symbol, **_kw):
        calls["n"] += 1
        if calls["n"] == 1:
            return _ms(_mbar("1458", 100.4, 101, 100, 100.1))
        if calls["n"] == 2:
            return _ms()  # transient
        return _ms(_mbar("1458", 100.4, 101, 100, 100.9), _mbar("1459", 100.9, 102, 100.5, 101.0))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake_fetch
    )
    try:
        feed._intraday_bars("005930")
        clock["now"] = clock["now"] + timedelta(seconds=100)
        feed._intraday_bars("005930")            # 빈 증분(2콜째)
        _ts, bars = feed._intraday_bars("005930")  # 즉시 재호출 — TTL 미전진이라 재시도돼야
        assert calls["n"] == 3, "빈 증분이 TTL 을 전진시켜 재시도가 억제됐다"
        assert bars is not None and bars[-1].close == 101.0
    finally:
        http.close()


# ════════════ W3-T5: 분봉 버퍼 무결성(실패·절단·이음매 구멍을 None 으로 뭉개지 않는다) ════════════
#
# 구 거동: fetch 예외 → bars=None → 소비자(observe_loop._retest_bars / _rescue_*)가 다시
# `except: return None` → 주문 경로가 "세션 스칼라 근사"로 조용히 강등. 실패와 "분봉 미지원 feed"가
# 호출부에서 구분 불가였다. 이제 같은 fetch 를 설명하는 사유 레코드가 남는다(버퍼 반환 계약은 불변).


def test_integrity_none_before_any_fetch():
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    try:
        assert feed.get_intraday_bar_integrity("005930") is None
    finally:
        http.close()


def test_integrity_ok_on_complete_series(monkeypatch):
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series",
        lambda *_a, **_k: _ms(_mbar("1455", 100, 101, 99.5, 100.5)),
    )
    try:
        feed.get_intraday_confirmed_bars("005930")
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None and integ.ok is True
        assert integ.reasons == ()
        assert integ.last_bar_at == "145500"
        assert integ.error is None
    finally:
        http.close()


def test_integrity_fetch_failure_is_named_not_a_bare_none(monkeypatch):
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)

    def _boom(*_a, **_k):
        raise RuntimeError("kis down")

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _boom
    )
    try:
        assert feed.get_intraday_confirmed_bars("005930") is None   # 반환 계약 불변(fail-soft)
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None
        assert "FETCH_FAILED" in integ.reasons
        assert integ.ok is False                    # 근사 폴백으로 조용히 내려가면 안 되는 상태
        assert "kis down" in (integ.error or "")
    finally:
        http.close()


def test_integrity_truncated_series_blocks_ok(monkeypatch):
    from stockbot.markets.kr.feed.kis_minute_records import TRUNCATION_EMPTY_PAGE

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series",
        lambda *_a, **_k: _ms(
            _mbar("1455", 100, 101, 99.5, 100.5),
            truncation_reason=TRUNCATION_EMPTY_PAGE,
            truncated_at="145500",
            pages_fetched=3,
        ),
    )
    try:
        bars = feed.get_intraday_confirmed_bars("005930")
        assert bars is not None                     # 버퍼 자체는 그대로 준다(정책은 소비자 소유)
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None
        assert "SERIES_TRUNCATED" in integ.reasons
        assert integ.ok is False
        assert integ.truncation_reason == TRUNCATION_EMPTY_PAGE
        assert integ.truncated_at == "145500"
        assert integ.pages_fetched == 3
    finally:
        http.close()


def test_integrity_empty_series_is_recorded_but_not_blocking(monkeypatch):
    # 봉 0 = 무거래와 구분 불가(실측: KR 1m 세션 119/125 가 내부 결손·중앙값 10분) → 과차단 금지.
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series",
        lambda *_a, **_k: _ms(),
    )
    try:
        assert feed.get_intraday_confirmed_bars("005930") is None
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None
        assert integ.reasons == ("EMPTY_SERIES",)
        assert integ.ok is True
        assert integ.last_bar_at is None
    finally:
        http.close()


def test_integrity_merge_gap_is_stamped(monkeypatch):
    """증분 병합 이음매 구멍(캐시 끝 - 새 fetch 시작)이 표시 없이 이어붙지 않는다."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 30, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    calls = {"n": 0}

    def _fake(*_a, **_k):
        calls["n"] += 1
        if calls["n"] == 1:
            return _ms(_mbar("1429", 100, 101, 99.5, 100.5))
        # 증분: 마지막 캐시 봉(14:29)을 재전송하지 않고 14:40 부터 시작 -> 14:30~14:39 결손
        return _ms(_mbar("1440", 101, 102, 100.5, 101.5), _mbar("1441", 101.5, 102, 101, 101.8))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake
    )
    try:
        feed._intraday_bars("005930")
        clock["now"] = clock["now"] + timedelta(seconds=120)   # TTL 만료 -> 증분
        _ts, bars = feed._intraday_bars("005930")
        assert [b.timestamp.strftime("%H%M") for b in (bars or ())] == ["1429", "1440", "1441"]
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None
        assert "MERGE_GAP" in integ.reasons
        assert integ.merge_gap_bars == 10                       # 14:30~14:39
        assert integ.gap_from == "143000" and integ.gap_to == "143900"
        # 구멍은 무거래로도 생기므로 자체로는 차단 사유가 아니다(정직 기록·과차단 금지).
        assert integ.ok is True
    finally:
        http.close()


def test_integrity_no_merge_gap_on_normal_increment(monkeypatch):
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 30, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    calls = {"n": 0}

    def _fake(*_a, **_k):
        calls["n"] += 1
        if calls["n"] == 1:
            return _ms(_mbar("1429", 100, 101, 99.5, 100.5))
        return _ms(_mbar("1429", 100, 101, 99.5, 100.6), _mbar("1430", 100.6, 101, 100, 100.8))

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake
    )
    try:
        feed._intraday_bars("005930")
        clock["now"] = clock["now"] + timedelta(seconds=120)
        feed._intraday_bars("005930")
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None and integ.merge_gap_bars == 0
        assert "MERGE_GAP" not in integ.reasons
    finally:
        http.close()


def test_integrity_stale_minutes_measured_from_fetch_attempt(monkeypatch):
    """빈 증분(transient)으로 캐시가 유지될 때 최신 봉이 얼마나 낡았는지가 기록된다."""
    from datetime import timedelta

    from stockbot.markets.kr.calendar.market_session import KST

    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    clock = {"now": datetime(2026, 5, 29, 14, 30, 30, tzinfo=KST)}
    feed, http = _feed(transport, now=None)
    feed._now_fn = lambda: clock["now"]  # type: ignore[assignment]
    calls = {"n": 0}

    def _fake(*_a, **_k):
        calls["n"] += 1
        if calls["n"] == 1:
            return _ms(_mbar("1429", 100, 101, 99.5, 100.5))
        return _ms()   # transient 빈 응답 - 캐시 유지(fetched_at 미전진)

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake
    )
    try:
        feed._intraday_bars("005930")
        assert feed.get_intraday_bar_integrity("005930").stale_minutes == 0
        clock["now"] = clock["now"] + timedelta(minutes=12)
        feed._intraday_bars("005930")
        integ = feed.get_intraday_bar_integrity("005930")
        assert integ is not None
        assert integ.last_bar_at == "142900"
        assert integ.stale_minutes == 12          # 14:29 봉 vs 14:42 시도 시각
    finally:
        http.close()


def test_integrity_survives_ttl_reuse(monkeypatch):
    """TTL 창 내 재사용은 같은 버퍼를 설명하는 같은 레코드를 유지한다(재계산·추가 fetch 0)."""
    transport, _ = _router(daily=_daily_payload(_COMPLETED))
    feed, http = _feed(transport)
    calls = {"n": 0}

    def _fake(*_a, **_k):
        calls["n"] += 1
        raise RuntimeError("kis down")

    monkeypatch.setattr(
        "stockbot.markets.kr.sources.kis_quote_feed.fetch_intraday_minute_series", _fake
    )
    try:
        feed.get_intraday_swing_low("005930")
        first = feed.get_intraday_bar_integrity("005930")
        feed.get_intraday_confirmed_bars("005930")
        assert calls["n"] == 1                      # TTL 재사용
        assert feed.get_intraday_bar_integrity("005930") is first
        assert first is not None and first.ok is False
    finally:
        http.close()
