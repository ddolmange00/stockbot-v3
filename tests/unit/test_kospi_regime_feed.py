"""KospiRegimeFeed (live KIS index regime) tests.

Fake client (query injected) -> no network. Covers: regime compute, today-partial exclusion,
per-date cache, short-history/KIS-error/stale -> None. The feed now produces the
KospiRegimeState cohort LABEL only (2026-06-15: regime is NOT a gate).
"""
from __future__ import annotations

from datetime import datetime, timezone
from types import SimpleNamespace

from stockbot.markets.kr.market_context.kospi_regime_feed import KospiRegimeFeed
from stockbot.shared.kis.client import KisApiError

UTC = timezone.utc  # noqa: UP017
# 2026-06-03 05:00 UTC = 14:00 KST -> KR trading date 2026-06-03
NOW = datetime(2026, 6, 3, 5, 0, tzinfo=UTC)


def _now() -> datetime:
    return NOW


def _idx_row(date: str, close: float):
    return {
        "stck_bsop_date": date,
        "bstp_nmix_oprc": str(close),
        "bstp_nmix_hgpr": str(close + 10),
        "bstp_nmix_lwpr": str(close - 10),
        "bstp_nmix_prpr": str(close),  # close = prpr
        "acml_vol": "1000",
    }


def _payload(dates_closes):
    # newest-first (as KIS returns)
    return {"output2": [_idx_row(d, c) for d, c in dates_closes]}


class _FakeClient:
    def __init__(self, payload=None, *, raise_exc=None):
        self._payload = payload
        self._raise = raise_exc
        self.calls = 0
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(index_chart="FHKUP03500100"))

    def query(self, *, tr_id, path, params):
        self.calls += 1
        if self._raise is not None:
            raise self._raise
        return self._payload


def _completed_25():
    # 25 completed bars ending at 20260602 (1 day before td 20260603 -> NOT stale).
    base_dates = [f"202605{d:02d}" for d in range(9, 32)] + ["20260601", "20260602"]  # 23+2=25
    closes = [100.0 + i for i in range(25)]  # 100..124, ascending in time
    pairs = list(zip(base_dates, closes, strict=True))
    pairs_newest_first = list(reversed(pairs))
    return pairs_newest_first


# --------------------------------------------------------------------------- #
# KospiRegimeFeed
# --------------------------------------------------------------------------- #

def test_feed_computes_regime():
    client = _FakeClient(_payload(_completed_25()))
    feed = KospiRegimeFeed(client, now_fn=_now)
    reg = feed.get_regime()
    assert reg is not None
    assert reg.price == 124.0           # latest completed close
    assert reg.above_ma20 is True       # uptrend


def test_feed_drops_today_partial():
    # add a today (20260603) partial row with a wild value; it must NOT enter the window
    rows = [("20260603", 9999.0), *_completed_25()]
    client = _FakeClient(_payload(rows))
    feed = KospiRegimeFeed(client, now_fn=_now)
    reg = feed.get_regime()
    assert reg is not None
    assert reg.price == 124.0  # today's 9999 partial excluded -> latest completed is 124


def test_feed_caches_per_trading_date():
    client = _FakeClient(_payload(_completed_25()))
    feed = KospiRegimeFeed(client, now_fn=_now)
    feed.get_regime()
    feed.get_regime()
    feed.get_regime()
    assert client.calls == 1  # one fetch per trading date


def test_feed_short_history_none():
    client = _FakeClient(_payload(_completed_25()[:10]))  # only 10 bars < 21
    feed = KospiRegimeFeed(client, now_fn=_now)
    assert feed.get_regime() is None


def test_feed_kis_error_none():
    client = _FakeClient(raise_exc=KisApiError("boom"))
    feed = KospiRegimeFeed(client, now_fn=_now)
    assert feed.get_regime() is None


def test_feed_stale_none_with_alert():
    # newest completed bar is far in the past (20260401) -> stale relative to 20260603
    old = [(f"202604{d:02d}", 100.0 + i) for i, d in enumerate(range(1, 26))]
    old_newest_first = list(reversed(old))
    alerts: list[str] = []
    client = _FakeClient(_payload(old_newest_first))
    feed = KospiRegimeFeed(client, now_fn=_now, alert=alerts.append)
    assert feed.get_regime() is None
    assert len(alerts) == 1
    # cached None should NOT re-alert
    feed.get_regime()
    assert len(alerts) == 1


def test_feed_empty_payload_none():
    client = _FakeClient({"output2": []})
    feed = KospiRegimeFeed(client, now_fn=_now)
    assert feed.get_regime() is None




# --------------------------------------------------------------------------- #
# M3 (audit 2026-06-10): transient failure must NOT be day-cached
# --------------------------------------------------------------------------- #

def test_feed_transient_failure_not_day_cached_and_recovers():
    """A KIS error on the first fetch must not pin regime=None for the whole trading date:
    within the retry cooldown no refetch happens (bounded load), past it the fetch retries
    and a recovered feed yields the regime the SAME day. Success is then day-cached again."""
    from datetime import timedelta

    client = _FakeClient(_payload(_completed_25()), raise_exc=KisApiError("timeout"))
    clock = {"now": NOW}
    feed = KospiRegimeFeed(client, now_fn=lambda: clock["now"], retry_cooldown_s=60.0)

    assert feed.get_regime() is None
    assert client.calls == 1
    clock["now"] = NOW + timedelta(seconds=30)   # within cooldown -> no refetch
    assert feed.get_regime() is None
    assert client.calls == 1

    client._raise = None                          # KIS recovers
    clock["now"] = NOW + timedelta(seconds=61)    # past cooldown -> refetch
    reg = feed.get_regime()
    assert reg is not None and reg.price == 124.0
    assert client.calls == 2
    feed.get_regime()                             # success day-cached: no third call
    assert client.calls == 2


def test_feed_consecutive_failures_escalate_once_per_date():
    """After fail_alert_threshold consecutive failed fetches the feed fires ONE per-date
    operator alert (feed-down is distinguishable from a genuine regime FAIL)."""
    from datetime import timedelta

    alerts: list[str] = []
    client = _FakeClient(raise_exc=KisApiError("down"))
    clock = {"now": NOW}
    feed = KospiRegimeFeed(
        client, now_fn=lambda: clock["now"], retry_cooldown_s=1.0,
        fail_alert_threshold=3, alert=alerts.append,
    )
    for _ in range(6):
        assert feed.get_regime() is None
        clock["now"] = clock["now"] + timedelta(seconds=2)
    # exponential backoff (1s, 2s, 4s, ...) -> not every loop refetches, but >=3 attempts land
    assert client.calls >= 3
    assert len(alerts) == 1
    assert "FAILING" in alerts[0]


# --------------------------------------------------------------------------- #
# B-1-6① 거래일-인지 stale 판정 (KrTradingCalendar 주입)
# --------------------------------------------------------------------------- #

def _bars_ending(last_date_str: str, n: int = 25):
    """n개 완료봉이 last_date_str에서 끝나도록(newest-first). 날짜는 단순 감소(달력 연속)."""
    from datetime import timedelta as _td
    last = datetime.strptime(last_date_str, "%Y%m%d")
    pairs = []
    for i in range(n):
        d = (last - _td(days=i)).strftime("%Y%m%d")
        pairs.append((d, 124.0 - i))
    return pairs  # newest-first


class _StubCalendar:
    """open_days_between이 고정값을 돌려주는 캘린더(주입 검증용)."""

    def __init__(self, missed):
        self._missed = missed
        self.calls = []

    def open_days_between(self, a, b):
        self.calls.append((a, b))
        return self._missed


def test_feed_calendar_missed_open_days_stale_within_11d_window():
    """TIGHTENING 핀: 마지막 봉이 7캘린더일 전(=기존 11일 근사로는 fresh)이어도 캘린더가
    '개장일 5일 비었다'고 하면 stale → None + alert. dead-feed regime이 최대 11일간 침묵
    통과하던 갭을 거래일-인지로 닫는다."""
    client = _FakeClient(_payload(_bars_ending("20260527")))  # td 20260603 - 7일
    alerts: list[str] = []
    feed = KospiRegimeFeed(
        client, now_fn=_now, alert=alerts.append, calendar=_StubCalendar(5)
    )
    assert feed.get_regime() is None
    assert len(alerts) == 1
    assert _StubCalendar  # (가독용 no-op)


def test_feed_calendar_zero_missed_is_fresh():
    """주말/연휴만 끼면 missed=0 → fresh (마지막 봉이 어제가 아니어도 거래일 기준 무결)."""
    client = _FakeClient(_payload(_bars_ending("20260602")))
    cal = _StubCalendar(0)
    feed = KospiRegimeFeed(client, now_fn=_now, calendar=cal)
    assert feed.get_regime() is not None
    assert cal.calls == [("20260602", "20260603")]  # (마지막봉, 오늘) 구간으로 질의


def test_feed_calendar_one_missed_within_tolerance():
    """tolerance(기본 1) 이내 missed=1 → fresh (아침 발행 지연 허용)."""
    client = _FakeClient(_payload(_bars_ending("20260601")))
    feed = KospiRegimeFeed(client, now_fn=_now, calendar=_StubCalendar(1))
    assert feed.get_regime() is not None


def test_feed_calendar_unavailable_falls_back_to_11d():
    """캘린더 None(모름 — paper 키 미지원/장애) → 기존 11캘린더일 근사로 honest fallback:
    7일 전 봉은 fresh(11 이내)."""
    client = _FakeClient(_payload(_bars_ending("20260527")))
    feed = KospiRegimeFeed(client, now_fn=_now, calendar=_StubCalendar(None))
    assert feed.get_regime() is not None  # fallback: 7 ≤ 11 → fresh (기존 동작 보존)


# --------------------------------------------------------------------------- #
# P5-1 (RG-M3): get_regime() carries the CANONICAL 3-state label (D3-4 — compute_trend_state)
# --------------------------------------------------------------------------- #
# The canonical LABEL needs >= 264 completed OHLC bars (SMA200 + 63-bar return + slope anchor);
# below that the label is honest-None while the NUMBERS (window+1 bars) still come through.

_CANON_MIN = 264  # compute_trend_state _MIN_TREND_BARS


def _trend_bars(n: int, *, rising: bool):
    """n completed OHLC bars (newest-first) ending 20260602 (< td 20260603 → fresh), monotonic in
    time. rising=True → steady uptrend (bull); rising=False → steady downtrend (bear). Closes stay
    well above 0 so low=close-10 is coherent."""
    from datetime import date, timedelta
    end = date(2026, 6, 2)
    pairs = []
    for i in range(n):              # i=0 → newest date
        d = (end - timedelta(days=i)).strftime("%Y%m%d")
        t = n - 1 - i               # time index (0=oldest, n-1=newest)
        close = 1000.0 + (t if rising else (n - 1 - t))  # rising up, falling down, min 1000
        pairs.append((d, close))
    return pairs                    # newest-first (as KIS returns)


def test_feed_attaches_bull_state():
    # 300 steadily-rising completed bars (>= 264) → canonical vote>=3 ∧ ADX>=20 → BULL.
    from stockbot.markets.kr.market_context.kospi_regime import KospiRegimeState
    feed = KospiRegimeFeed(_FakeClient(_payload(_trend_bars(300, rising=True))), now_fn=_now)
    reg = feed.get_regime()
    assert reg is not None
    assert reg.state is KospiRegimeState.BULL


def test_feed_attaches_bear_state():
    # 300 steadily-falling completed bars → canonical vote<=-3 ∧ ADX>=20 → BEAR.
    from stockbot.markets.kr.market_context.kospi_regime import KospiRegimeState
    feed = KospiRegimeFeed(_FakeClient(_payload(_trend_bars(300, rising=False))), now_fn=_now)
    reg = feed.get_regime()
    assert reg is not None
    assert reg.state is KospiRegimeState.BEAR


def test_feed_short_warmup_state_none_numbers_present():
    # measurement-integrity (deep-review): a SHORT payload (25 bars << 264 canonical floor)
    # → honest-None state, but the regime NUMBERS (need only window+1=21) still come through.
    feed = KospiRegimeFeed(_FakeClient(_payload(_completed_25())), now_fn=_now)
    reg = feed.get_regime()
    assert reg is not None       # numbers present
    assert reg.state is None     # label honest-None below the 264-bar warmup floor
    assert reg.price == 124.0    # numbers intact


def test_feed_just_below_canonical_floor_state_none_numbers_present():
    # exactly 263 completed bars (< 264) → canonical label honest-None; numbers still computed.
    feed = KospiRegimeFeed(
        _FakeClient(_payload(_trend_bars(_CANON_MIN - 1, rising=True))), now_fn=_now
    )
    reg = feed.get_regime()
    assert reg is not None
    assert reg.state is None      # one bar short of the trend-history floor → no label
    # 264 bars → label present (floor is exact)
    feed_ok = KospiRegimeFeed(
        _FakeClient(_payload(_trend_bars(_CANON_MIN, rising=True))), now_fn=_now
    )
    assert feed_ok.get_regime().state is not None


def test_feed_today_partial_does_not_change_state():
    # look-ahead at the feed boundary: today's PARTIAL bar (20260603) is excluded from the state
    # path just like the regime numbers — a wild intraday value must not alter the label.
    completed = _trend_bars(300, rising=True)  # real BULL state to compare (not trivially None)
    feed_clean = KospiRegimeFeed(_FakeClient(_payload(completed)), now_fn=_now)
    feed_partial = KospiRegimeFeed(
        _FakeClient(_payload([("20260603", 999999.0), *completed])), now_fn=_now
    )
    a = feed_clean.get_regime()
    b = feed_partial.get_regime()
    assert a is not None and b is not None
    assert a.state is not None and a.state is b.state  # today's partial excluded from state too
    assert b.price == a.price  # (and from the numbers)


# --------------------------------------------------------------------------- #
# I4b-2 bar_source seam (KRX 백필 등 주입)
# --------------------------------------------------------------------------- #

def _bar(date, close):
    return SimpleNamespace(date=date, open=close, high=close + 10, low=close - 10, close=close)


def _completed_25_bars():
    # oldest-first(chronological) — bar_source 계약(compute_kospi_regime MA 는 시간순).
    dates = [f"202605{d:02d}" for d in range(9, 32)] + ["20260601", "20260602"]
    return [_bar(d, 100.0 + i) for i, d in enumerate(dates)]


def test_feed_bar_source_seam_computes():
    bars = _completed_25_bars()
    feed = KospiRegimeFeed(bar_source=lambda td: bars, now_fn=_now)   # client 없이 주입 소스만
    reg = feed.get_regime()
    assert reg is not None and reg.price == 124.0 and reg.above_ma20 is True   # KIS 경로와 동일 결과


def test_feed_requires_exactly_one_source():
    import pytest
    with pytest.raises(ValueError, match="exactly one"):
        KospiRegimeFeed()                                      # 둘 다 None
    with pytest.raises(ValueError, match="exactly one"):
        KospiRegimeFeed(_FakeClient(), bar_source=lambda td: [])  # 둘 다 지정


def test_feed_bar_source_failsoft():
    def _boom(td):
        raise RuntimeError("source down")
    feed = KospiRegimeFeed(bar_source=_boom, now_fn=_now)
    assert feed.get_regime() is None   # 주입 소스 예외 → honest-None(regime 안전)
