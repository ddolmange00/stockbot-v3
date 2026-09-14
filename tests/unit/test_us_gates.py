"""us_gates (U3) — quality (look-ahead cut·L3 integrity·freshness·holes) + liquidity."""
from __future__ import annotations

from datetime import date

from stockbot.market_data.us_gates import (
    check_us_bars_quality,
    check_us_liquidity,
)
from stockbot.shared.contracts.daily_bar import DailyBar

_LATEST = date(2026, 7, 10)  # Friday — a completed session


def _bar(d: str, *, o=10.0, h=11.0, lo=9.0, c=10.5, v=1_000_000.0) -> DailyBar:
    return DailyBar(date=d, open=o, high=h, low=lo, close=c, volume=v)


def _weekday_series(n: int, end: date = _LATEST) -> list[str]:
    """n consecutive weekdays ending at ``end`` (gate cares about gap size, not holidays)."""
    out: list[str] = []
    d = end
    while len(out) < n:
        if d.weekday() < 5:
            out.append(d.strftime("%Y%m%d"))
        d = d.fromordinal(d.toordinal() - 1)
    return list(reversed(out))


class TestBarsQuality:
    def test_ok_series_passes_and_keeps_bars(self):
        bars = [_bar(d) for d in _weekday_series(30)]
        v = check_us_bars_quality(bars, latest_completed=_LATEST, min_bars=21)
        assert v.ok and len(v.bars) == 30 and v.reason is None

    def test_partial_today_bar_is_cut_look_ahead(self):
        dates = _weekday_series(30)
        bars = [_bar(d) for d in dates] + [_bar("20260713")]  # next Monday = "today" partial
        v = check_us_bars_quality(bars, latest_completed=_LATEST, min_bars=21)
        assert v.ok
        assert v.bars[-1].date == "20260710"  # partial bar never reaches signal math

    def test_corrupt_partial_zero_row_fails_symbol(self):
        dates = _weekday_series(30)
        bars = [_bar(d) for d in dates]
        bars[10] = _bar(dates[10], lo=0.0)  # L3: close>0 but low==0 (pathological)
        v = check_us_bars_quality(bars, latest_completed=_LATEST, min_bars=21)
        assert not v.ok and v.reason.startswith("corrupt_bar")

    def test_high_below_low_fails(self):
        dates = _weekday_series(25)
        bars = [_bar(d) for d in dates]
        bars[5] = _bar(dates[5], h=8.0, lo=9.0)
        v = check_us_bars_quality(bars, latest_completed=_LATEST, min_bars=21)
        assert not v.ok and v.reason.startswith("corrupt_bar")

    def test_stale_tail_fails(self):
        bars = [_bar(d) for d in _weekday_series(30, end=date(2026, 6, 12))]
        v = check_us_bars_quality(bars, latest_completed=_LATEST, min_bars=21)
        assert not v.ok and v.reason.startswith("stale_tail")

    def test_short_history_fails_with_reason(self):
        bars = [_bar(d) for d in _weekday_series(10)]
        v = check_us_bars_quality(bars, latest_completed=_LATEST, min_bars=21)
        assert not v.ok and v.reason == "short_history:10"

    def test_mid_series_hole_fails(self):
        head = [_bar(d) for d in _weekday_series(10, end=date(2026, 5, 1))]
        tail = [_bar(d) for d in _weekday_series(15, end=_LATEST)]  # ~5주 구멍
        v = check_us_bars_quality(head + tail, latest_completed=_LATEST, min_bars=21)
        assert not v.ok and v.reason.startswith("history_hole")

    def test_empty_input(self):
        v = check_us_bars_quality([], latest_completed=_LATEST, min_bars=21)
        assert not v.ok and v.reason == "no_completed_bars"


class TestLiquidity:
    def _bars(self, close=20.0, vol=1_000_000.0, n=25):
        return tuple(_bar(d, c=close, v=vol) for d in _weekday_series(n))

    def test_ok_computes_adv(self):
        v = check_us_liquidity(self._bars(), min_price_usd=1.0, min_adv_usd=10e6)
        assert v.ok and v.adv20_usd == 20.0 * 1_000_000.0

    def test_price_floor(self):
        v = check_us_liquidity(self._bars(close=0.5), min_price_usd=1.0, min_adv_usd=0.0)
        assert not v.ok and v.reason.startswith("price_below_min")

    def test_adv_floor(self):
        v = check_us_liquidity(
            self._bars(close=2.0, vol=1000.0), min_price_usd=1.0, min_adv_usd=10e6
        )
        assert not v.ok and v.reason.startswith("adv_below_min")

    def test_no_bars(self):
        v = check_us_liquidity((), min_price_usd=1.0, min_adv_usd=1.0)
        assert not v.ok and v.reason == "no_bars"
