from __future__ import annotations

from datetime import UTC, datetime, timedelta

from stockbot.market_data.bars.live_chart_bars import LiveChartBook, TradeTick


def _tick(
    market: str,
    symbol: str,
    at: datetime,
    price: float,
    *,
    size: float | None = None,
    cumulative: float | None = None,
    event_id: str | None = None,
    session: str = "REGULAR",
) -> TradeTick:
    return TradeTick(
        market=market,
        symbol=symbol,
        occurred_at=at,
        price=price,
        size=size,
        cumulative_volume=cumulative,
        source="kis_ws",
        event_id=event_id,
        session=session,
    )


def test_kr_and_us_ticks_are_bucketed_on_their_market_clock() -> None:
    book = LiveChartBook()
    kr = datetime(2026, 8, 6, 0, 31, 42, tzinfo=UTC)  # 09:31 KST
    us = datetime(2026, 8, 5, 13, 31, 42, tzinfo=UTC)  # 09:31 EDT

    assert book.ingest(_tick("KR", "005930", kr, 70100, size=3)).accepted
    assert book.ingest(_tick("US", "AAPL", us, 201.25, size=4)).accepted

    rows = {(row["market"], row["symbol"]): row for row in book.snapshot(now=us)["series"]}
    assert rows[("KR", "005930")]["bars"][0]["time"] == "2026-08-06T09:31:00+09:00"
    assert rows[("US", "AAPL")]["bars"][0]["time"] == "2026-08-05T09:31:00-04:00"


def test_duplicate_and_out_of_order_ticks_are_rejected_without_mutating_bar() -> None:
    book = LiveChartBook()
    at = datetime(2026, 8, 5, 13, 31, 10, tzinfo=UTC)
    first = _tick("US", "AAPL", at, 200, size=5, event_id="one")
    assert book.ingest(first).accepted
    assert book.ingest(first).reason == "DUPLICATE"
    assert book.ingest(_tick("US", "AAPL", at - timedelta(seconds=1), 999, size=9)).reason == "OUT_OF_ORDER"

    bar = book.snapshot(now=at)["series"][0]["bars"][0]
    assert (bar["open"], bar["high"], bar["low"], bar["close"], bar["volume"]) == (200, 200, 200, 200, 5)


def test_ohlcv_uses_positive_cumulative_volume_delta_and_closes_prior_minute() -> None:
    book = LiveChartBook()
    base = datetime(2026, 8, 5, 13, 31, 2, tzinfo=UTC)
    book.ingest(_tick("US", "AAPL", base, 200, cumulative=100))
    book.ingest(_tick("US", "AAPL", base + timedelta(seconds=20), 202, cumulative=107))
    book.ingest(_tick("US", "AAPL", base + timedelta(seconds=35), 199, cumulative=110))
    book.ingest(_tick("US", "AAPL", base + timedelta(minutes=1), 201, cumulative=112))

    bars = book.snapshot(now=base + timedelta(minutes=1))["series"][0]["bars"]
    assert (bars[0]["open"], bars[0]["high"], bars[0]["low"], bars[0]["close"]) == (200, 202, 199, 199)
    assert bars[0]["volume"] == 10
    assert bars[0]["complete"] is True
    assert bars[1]["volume"] == 2
    assert bars[1]["complete"] is False


def test_ticks_outside_regular_session_are_rejected() -> None:
    book = LiveChartBook()
    before_kr_open = datetime(2026, 8, 5, 23, 59, 59, tzinfo=UTC)  # 08:59:59 KST
    after_us_close = datetime(2026, 8, 5, 20, 0, 1, tzinfo=UTC)
    assert book.ingest(_tick("KR", "005930", before_kr_open, 70000, size=1)).reason == "OUTSIDE_SESSION"
    assert book.ingest(_tick("US", "AAPL", after_us_close, 200, size=1)).reason == "OUTSIDE_SESSION"
    assert book.snapshot(now=after_us_close)["series"] == []


def test_verified_us_after_and_day_ticks_are_not_discarded_by_regular_hours_gate() -> None:
    book = LiveChartBook()
    after = datetime(2026, 8, 5, 22, 0, 1, tzinfo=UTC)  # 18:00:01 ET
    day = datetime(2026, 8, 5, 6, 0, 1, tzinfo=UTC)     # 02:00:01 ET
    assert book.ingest(_tick("US", "AAPL", after, 312.92, size=1, session="AFTER")).accepted
    assert book.ingest(_tick("US", "MSFT", day, 530.0, size=1, session="DAY")).accepted
    rows = {(row["symbol"]): row for row in book.snapshot(now=after)["series"]}
    assert rows["AAPL"]["bars"][0]["session"] == "AFTER"
    assert rows["MSFT"]["bars"][0]["session"] == "DAY"


def test_snapshot_exposes_source_age_and_stale_state() -> None:
    book = LiveChartBook(stale_after_seconds=15)
    at = datetime(2026, 8, 5, 13, 31, tzinfo=UTC)
    book.ingest(_tick("US", "AAPL", at, 200, size=1))
    fresh = book.snapshot(now=at + timedelta(seconds=14))["series"][0]
    stale = book.snapshot(now=at + timedelta(seconds=16))["series"][0]
    assert fresh["freshness"] == "LIVE" and fresh["age_sec"] == 14
    assert stale["freshness"] == "STALE" and stale["age_sec"] == 16
    assert stale["source"] == "kis_ws"


def test_restart_restores_session_bars_and_default_depth_exceeds_old_480_cap(tmp_path) -> None:
    book = LiveChartBook()
    start = datetime(2026, 8, 5, 0, 0, tzinfo=UTC)  # 09:00 KST
    for index in range(600):
        # Two regular sessions exercise retention beyond the old one-session 480-bar cap.
        day, minute = divmod(index, 300)
        at = start + timedelta(days=day, minutes=minute)
        assert book.ingest(_tick(
            "KR", "005930", at, 70_000 + index, size=1, session="REGULAR",
            event_id=f"regular-{index}",
        )).accepted
    end = start + timedelta(days=1, minutes=300)
    book.save(tmp_path, now=end)

    restored = LiveChartBook.restore(tmp_path)
    bars = restored.snapshot(now=end)["series"][0]["bars"]
    assert len(bars) == 600
    assert bars[0]["close"] == 70_000 and bars[-1]["close"] == 70_599
