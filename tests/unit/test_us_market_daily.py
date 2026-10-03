"""us_market_daily — the market data the retired US display scan wrote as side effects (STR-25 S4).

Injected providers, offline. The rules pinned here are the scan's own (its write-through and
breadth tests moved with the code): an outage pass persists nothing, a degraded pass writes only
the latest session, the breadth row is the session's first and never rewritten, and a screener
failure does not stop the ledgers.
"""
from __future__ import annotations

from datetime import UTC, date, datetime

from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.markets.us.sources.nasdaq_universe import NasdaqUniverse, UsSymbol
from stockbot.markets.us.sources.us_breadth_provider import UsBreadthDailyLedger
from stockbot.markets.us.sources.us_market_daily import collect_us_market_daily
from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore
from stockbot.markets.us.sources.us_sector_provider import UsSectorScreenerError
from stockbot.markets.us.sources.yf_bar_provider import BulkBarsResult
from stockbot.shared.contracts.daily_bar import DailyBar
from stockbot.shared.paths import us_market_ohlcv_cache_dir

# Friday 2026-07-10 18:00 ET — the latest completed session is the same day.
_NOW = datetime(2026, 7, 10, 22, 0, tzinfo=UTC)
_CAL = UsTradingCalendar()
_LATEST = date(2026, 7, 10)
_SESSIONS = 300


def _dates(n: int, end: date = _LATEST) -> list[str]:
    days = _CAL.trading_days_between(date(2025, 1, 2), end)
    return [d.strftime("%Y%m%d") for d in days[-n:]]


def _bars(closes: dict[str, float]) -> tuple[DailyBar, ...]:
    return tuple(
        DailyBar(date=d, open=c * 0.99, high=c * 1.01, low=c * 0.98, close=c, volume=1_500_000.0)
        for d, c in sorted(closes.items())
    )


def _trend(start: float, step: float, end: date = _LATEST) -> dict[str, float]:
    return {d: start * (step ** i) for i, d in enumerate(_dates(_SESSIONS, end))}


def _universe(symbols: list[str]) -> NasdaqUniverse:
    rows = tuple(
        UsSymbol(symbol=s, yf_symbol=s, exchange="NASDAQ", is_etf=False, security_name=s)
        for s in symbols
    )
    return NasdaqUniverse(symbols=rows, counts={"raw": len(rows), "kept": len(rows)})


def _bulk(closes_by_symbol: dict[str, dict[str, float]], *, failed_batches: int = 0) -> BulkBarsResult:
    bars = {s: _bars(c) for s, c in closes_by_symbol.items()}
    return BulkBarsResult(
        bars=bars, requested=len(bars), returned=len(bars), empty_symbols=(),
        failed_batches=failed_batches,
    )


def _panel() -> dict[str, dict[str, float]]:
    """13 symbols up and 12 down on the last session."""
    up = {f"U{i}": _trend(10.0 + i, 1.01) for i in range(13)}
    down = {f"D{i}": _trend(500.0 + i, 0.995) for i in range(12)}
    return {**up, **down}


def _run(tmp_path, closes_by_symbol, *, failed_batches=0, load_sectors=None):
    store = UsMarketOhlcvStore(us_market_ohlcv_cache_dir(tmp_path / "state"), calendar=_CAL)
    ledger = UsBreadthDailyLedger(tmp_path / "state" / "us_breadth_daily.json")
    summary = collect_us_market_daily(
        now=_NOW,
        load_universe=lambda: _universe(sorted(closes_by_symbol)),
        fetch_bars=lambda _symbols: _bulk(closes_by_symbol, failed_batches=failed_batches),
        history_store=store,
        breadth_ledger=ledger,
        load_sectors=load_sectors,
        calendar=_CAL,
    )
    return summary, store, ledger


def test_a_clean_pass_backfills_the_ledger_and_records_the_breadth_once(tmp_path):
    summary, store, ledger = _run(tmp_path, _panel())
    assert summary.session == _LATEST and summary.quality_passed == 25
    assert summary.history_counts["dates_written"] == _SESSIONS
    assert store.load_cached_trading_days(limit=1) == ["20260710"]
    rows = ledger.load()
    assert list(rows) == ["20260710"]
    assert (rows["20260710"]["advances"], rows["20260710"]["declines"]) == (13, 12)
    assert summary.breadth_recorded is True
    first = ledger.path.read_text("utf-8")

    again, _store, _ledger = _run(tmp_path, _panel())
    assert again.breadth_recorded is False            # the session's first row stays
    assert ledger.path.read_text("utf-8") == first
    assert again.history_counts["dates_written"] == 0


def test_an_outage_pass_persists_nothing(tmp_path):
    """2026-08-18: zero failed batches, yet the bars were stale — coverage below half is an
    outage, and the immutable ledger must not freeze it."""
    stale = dict.fromkeys(_dates(_SESSIONS, end=date(2026, 6, 1)), 15.0)
    closes = {"U0": _trend(10.0, 1.01), "S1": stale, "S2": stale, "S3": stale, "S4": stale}
    summary, store, ledger = _run(tmp_path, closes)
    assert summary.quality_passed == 1
    assert summary.drop_reasons["low_quality_coverage_abort"] == 1
    assert store.load_cached_trading_days() == []
    assert ledger.load() == {}


def test_a_degraded_pass_writes_only_the_latest_session(tmp_path):
    summary, store, _ledger = _run(tmp_path, _panel(), failed_batches=1)
    assert summary.degraded is True
    assert store.load_cached_trading_days() == ["20260710"]


def test_a_screener_failure_does_not_stop_the_ledgers(tmp_path):
    def broken():
        raise UsSectorScreenerError("HTTP 503")

    summary, store, ledger = _run(tmp_path, _panel(), load_sectors=broken)
    assert summary.drop_reasons["sector_screener_unavailable"] == 1
    assert summary.sectors is None
    assert store.load_cached_trading_days(limit=1) == ["20260710"]
    assert list(ledger.load()) == ["20260710"]
