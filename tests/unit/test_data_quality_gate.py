"""Tests for v3_discord/scanner/data_quality_gate.py."""

from stockbot.market_data.gates.data_quality_gate import check_quality
from stockbot.shared.contracts.scanner_models import BarData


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
        assert "005930" in dq.corrupt_symbols
        assert dq.stale_symbols == ()

    def test_corrupt_when_close_negative(self):
        bad = _bar(close=-1.0)
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"

    def test_corrupt_when_volume_negative(self):
        bad = _bar(volume=-100)
        dq = check_quality({"005930": bad}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"

    def test_corrupt_takes_priority_over_stale(self):
        # Scan-level VERDICT stays CORRUPT (priority), but stale is NO LONGER MASKED (P11):
        # both lists are collected in parallel.
        corrupt_bar = _bar(symbol="A", close=-1.0, trading_date="2026-05-29")
        stale_bar = _bar(symbol="B", trading_date="2026-05-27")
        dq = check_quality({"A": corrupt_bar, "B": stale_bar}, trading_date="2026-05-29")
        assert dq.status == "CORRUPT"          # verdict unchanged (corrupt priority)
        assert dq.corrupt_symbols == ("A",)    # corrupt reported
        assert dq.stale_symbols == ("B",)      # stale NO LONGER masked (was dropped pre-P11)
        assert dq.dirty_symbols == ("A", "B")  # union = every symbol excluded from scouting

    def test_to_data_quality_stamp_byte_identical_single_defect(self):
        # File-stamp DataQuality reproduces the legacy single-status stamp for single-defect inputs.
        corrupt_only = check_quality({"A": _bar(symbol="A", close=-1.0)}, trading_date="2026-05-29")
        dq_corrupt = corrupt_only.to_data_quality()
        assert dq_corrupt.status == "CORRUPT"
        assert dq_corrupt.stale_symbols == ("A",)   # winning-status list = corrupt (legacy behaviour)

        stale_only = check_quality(
            {"B": _bar(symbol="B", trading_date="2026-05-27")}, trading_date="2026-05-29"
        )
        dq_stale = stale_only.to_data_quality()
        assert dq_stale.status == "STALE"
        assert dq_stale.stale_symbols == ("B",)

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


class TestExpectedBarDate:
    """expected_bar_date(최신 완료 세션) 기준 staleness — premarket 주말 갭 안전."""

    def test_weekend_gap_not_stale_with_expected_bar_date(self):
        """월요일 장전(scan=06-01) + 금요일 완료봉(05-29) → expected_bar_date=05-29면 OK.
        (레거시 캘린더 규칙이면 3일차로 STALE이 됐을 상황)."""
        friday_bar = _bar(trading_date="2026-05-29")
        dq = check_quality(
            {"005930": friday_bar}, trading_date="2026-06-01",
            expected_bar_date="2026-05-29",
        )
        assert dq.status == "OK"
        assert dq.stale_symbols == ()

    def test_legacy_would_be_stale_without_expected_bar_date(self):
        """대조군: expected_bar_date 미주입 시 레거시 규칙으로 STALE(가드 회귀 방지)."""
        friday_bar = _bar(trading_date="2026-05-29")
        dq = check_quality({"005930": friday_bar}, trading_date="2026-06-01")
        assert dq.status == "STALE"

    def test_older_than_expected_is_stale(self):
        old_bar = _bar(trading_date="2026-05-28")
        dq = check_quality(
            {"005930": old_bar}, trading_date="2026-06-01",
            expected_bar_date="2026-05-29",
        )
        assert dq.status == "STALE"
        assert "005930" in dq.stale_symbols

    def test_equal_to_expected_is_fresh(self):
        dq = check_quality(
            {"005930": _bar(trading_date="2026-05-29")}, trading_date="2026-06-01",
            expected_bar_date="2026-05-29",
        )
        assert dq.status == "OK"

    def test_mixed_only_older_flagged(self):
        fresh = _bar("FRESH", trading_date="2026-05-29")
        halted = _bar("HALTED", trading_date="2026-05-20")  # 거래정지로 오래된 봉
        dq = check_quality(
            {"FRESH": fresh, "HALTED": halted}, trading_date="2026-06-01",
            expected_bar_date="2026-05-29",
        )
        assert dq.status == "STALE"
        assert dq.stale_symbols == ("HALTED",)
