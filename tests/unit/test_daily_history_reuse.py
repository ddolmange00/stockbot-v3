"""The newest daily page is extended with the stored series only when the two provably agree."""
from __future__ import annotations

from datetime import date, timedelta

from stockbot.analysis.build_chart_series import build_chart_series
from stockbot.analysis.daily_history_reuse import extend_with_stored_daily
from stockbot.shared.contracts.daily_bar import DailyBar

SOURCE = "kis_daily_history"


def _bars(count: int, *, end: date = date(2026, 9, 25), factor: float = 1.0) -> list[DailyBar]:
    days: list[date] = []
    day = end
    while len(days) < count:
        if day.weekday() < 5:
            days.append(day)
        day -= timedelta(days=1)
    return [
        DailyBar(
            date=d.strftime("%Y%m%d"), open=(1000 + i) * factor, high=(1010 + i) * factor,
            low=(990 + i) * factor, close=(1005 + i) * factor, volume=100.0 + i,
        )
        for i, d in enumerate(sorted(days))
    ]


def _series(bars, *, source=SOURCE, adjusted=True):
    return build_chart_series(
        symbol="005930", market="KR", interval="1d", adjusted=adjusted, timezone="Asia/Seoul",
        session="KRX_AS_OF", source=source, as_of="2026-09-24T09:00:00+00:00", gap_count=0,
        bars=bars,
    )


def test_page_plus_older_stored_bars_equals_the_full_history() -> None:
    full = _bars(760)                        # what a full fetch returns today (trim → last 750)
    stored = _series(full[:-1][-750:])       # yesterday's analysis: one bar behind
    page = full[-100:]                       # today's newest page
    merged = extend_with_stored_daily(page, stored, source=SOURCE, target_bars=750)
    assert merged == tuple(full[-750:])


def test_stored_newest_bar_may_have_been_the_in_progress_day() -> None:
    full = _bars(760)
    partial = full[-2]
    stored_bars = full[:-1][-750:]
    stored_bars[-1] = DailyBar(
        date=partial.date, open=partial.open, high=partial.open, low=partial.open,
        close=partial.open, volume=1.0,
    )
    merged = extend_with_stored_daily(full[-100:], _series(stored_bars), source=SOURCE, target_bars=750)
    assert merged == tuple(full[-750:])      # the page's final bar replaces the stored partial one


def test_a_re_based_history_is_paged_in_full() -> None:
    stored = _series(_bars(750))
    page = _bars(100, factor=0.5)            # a 2:1 split re-based every adjusted bar
    assert extend_with_stored_daily(page, stored, source=SOURCE, target_bars=750) is None


def test_nothing_is_reused_without_a_same_source_full_depth_series_or_enough_overlap() -> None:
    full = _bars(760)
    page = full[-100:]
    assert extend_with_stored_daily(page, None, source=SOURCE, target_bars=750) is None
    assert extend_with_stored_daily(page, _series(full[-300:]), source=SOURCE, target_bars=750) is None
    assert extend_with_stored_daily(
        page, _series(full[-751:-1], source="krx_daily_history"), source=SOURCE, target_bars=750,
    ) is None
    assert extend_with_stored_daily(
        page, _series(full[-751:-1], adjusted=False), source=SOURCE, target_bars=750,
    ) is None
    longer = _bars(840)
    stale = _series(longer[:750])            # stored long ago: shares only 10 bars with the page
    assert extend_with_stored_daily(longer[-100:], stale, source=SOURCE, target_bars=750) is None
    # a stored trading day the page no longer has (a removed session) = not the same history
    stored_bars = full[-751:-1]
    missing = [bar for bar in full[-100:] if bar.date != full[-50].date]
    assert extend_with_stored_daily(missing, _series(stored_bars), source=SOURCE, target_bars=750) is None
