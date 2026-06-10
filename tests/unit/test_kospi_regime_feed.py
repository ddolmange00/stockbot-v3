"""KospiRegimeFeed (live KIS index regime) + kospi_regime_signals helper tests.

Fake client (query injected) -> no network. Covers: regime compute, today-partial exclusion,
per-date cache, short-history/KIS-error/stale -> None, and the signals overlay helper.
"""
from __future__ import annotations

from datetime import datetime, timezone
from types import SimpleNamespace

from v3_trader.activation.kospi_regime import KospiRegime
from v3_trader.execution.kis_client import KisApiError
from v3_trader.execution.kospi_regime_feed import KospiRegimeFeed
from v3_trader.loop.signals_assembler import kospi_regime_signals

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
# kospi_regime_signals helper
# --------------------------------------------------------------------------- #

def test_helper_maps_regime_to_signals():
    reg = KospiRegime(price=8800.0, ma20=8000.0, return_20d_pct=10.0)
    sig = kospi_regime_signals(reg)
    assert sig == {
        "kospi_price": 8800.0,
        "kospi_ma20": 8000.0,
        "kospi_return_20d_pct": 10.0,
    }


def test_helper_none_omits_all():
    assert kospi_regime_signals(None) == {}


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
