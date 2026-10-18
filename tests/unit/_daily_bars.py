"""Test helper: a KR daily chart series long enough for the technicals (RSI14, the 20-day band) —
moved from the retired ``scripts/analyze_stock.py`` tests (T4.1-KR), as the technicals refill and
the company analysis job tests build on it."""
from __future__ import annotations

from datetime import date, timedelta

from stockbot.analysis.build_chart_series import build_chart_series
from stockbot.shared.contracts.daily_bar import DailyBar


def _long_series(*, symbol: str = "005930", sessions: int = 40, as_of: str = "2026-07-29T06:30:00+00:00"):
    """Weekday daily bars ending 2026-07-29 — long enough for RSI14 and the 20-day Bollinger band."""
    days: list[date] = []
    day = date(2026, 7, 29)
    while len(days) < sessions:
        if day.weekday() < 5:
            days.append(day)
        day -= timedelta(days=1)
    bars = []
    for index, session in enumerate(reversed(days)):
        close = 70000 + (index % 7) * 300 - (index % 3) * 200 + index * 20
        bars.append(DailyBar(
            session.strftime("%Y%m%d"), close - 100, close + 400, close - 500, close,
            1_000_000 + index * 1000,
        ))
    return build_chart_series(
        symbol=symbol, market="KR", interval="1d", adjusted=False, timezone="Asia/Seoul",
        session="KRX_REGULAR", source="kis_daily_history", as_of=as_of, gap_count=0,
        bars=tuple(bars),
    )
