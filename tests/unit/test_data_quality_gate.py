"""Tests for v3_discord/scanner/data_quality_gate.py."""

from v3_discord.scanner.data_quality_gate import check_quality
from v3_discord.scanner.models import BarData


def _bar(symbol: str = "005930", trading_date: str = "2026-05-29", **overrides) -> BarData:
    defaults: dict = {
        "symbol": symbol,
        "trading_date": trading_date,
        "open": 75000.0,
        "high": 76000.0,
        "low": 74000.0,
        "close": 75500.0,
        "volume": 1_000_000,
        "market_cap_krw": 500_000_000_000_000,
        "avg_volume_20": 800_000.0,
        "atr_14": 1200.0,
        "rvol": 1.25,
    }
    defaults.update(overrides)
    return BarData(**defaults)


class TestCheckQuality:
    def test_ok_when_all_valid(self):
        bars = {"005930": _bar()}
        dq = check_quality(bars, trading_date="2026-05-29")
        assert dq.status == "OK"
        assert dq.stale_symbols == ()

    def test_stale_when_empty(self):
        dq = check_quality({}, trading_date="2026-05-29")
        assert dq.status == "STALE"

    def test_stale_when_bar_date_old(self):
        old_bar = _bar(trading_date="2026-05-27")  # 2 days behind
        dq = check_quality({"005930": old_bar}, trading_date="2026-05-29")
        assert dq.status == "STALE"
        assert "005930" in dq.stale_symbols

    def test_not_stale_when_1_day_behind(self):
        # 1 day behind = tolerated (weekend/holiday buffer)
        bar = _bar(trading_date="2026-05-28")
        dq = check_quality({"005930": bar}, trading_date="2026-05-29")
        assert dq.status == "OK"

    def test_corrupt_when_high_below_low(self):
        bad = _bar(high=74000.0, low=76000.0)  # inverted
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"
        assert "005930" in dq.stale_symbols

    def test_corrupt_when_close_negative(self):
        bad = _bar(close=-1.0)
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"

    def test_corrupt_when_volume_negative(self):
        bad = _bar(volume=-100)
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"

    def test_corrupt_takes_priority_over_stale(self):
        corrupt_bar = _bar(symbol="A", close=-1.0, trading_date="2026-05-29")
        stale_bar = _bar(symbol="B", trading_date="2026-05-27")
        dq = check_quality({"A": corrupt_bar, "B": stale_bar}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"
        assert "A" in dq.stale_symbols

    def test_stale_symbols_sorted(self):
        bars = {
            "Z": _bar(symbol="Z", trading_date="2026-05-27"),
            "A": _bar(symbol="A", trading_date="2026-05-27"),
        }
        dq = check_quality(bars, trading_date="2026-05-29")
        assert dq.stale_symbols == ("A", "Z")

    def test_unparseable_date_is_stale(self):
        bad = _bar(trading_date="not-a-date")
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "STALE"

    def test_atr_negative_is_corrupt(self):
        bad = _bar(atr_14=-1.0)
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"

    def test_provider_preserved(self):
        dq = check_quality({}, trading_date="2026-05-29", provider="test_provider")
        assert dq.provider == "test_provider"
