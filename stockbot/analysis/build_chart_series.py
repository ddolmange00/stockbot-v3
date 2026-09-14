"""Build a content-addressed ChartSeries from already-completed bars (daily or intraday)."""
from __future__ import annotations

import hashlib
import json
from collections.abc import Sequence
from typing import Any, Protocol

from stockbot.shared.contracts.chart_series import ChartBar, ChartSeries
from stockbot.shared.contracts.daily_bar import DailyBar


class _IntradayBar(Protocol):
    """봉 시작 시각(거래소 로컬 tz-aware)과 OHLCV 를 갖는 장중 봉."""

    @property
    def timestamp(self) -> Any: ...
    @property
    def open(self) -> float: ...
    @property
    def high(self) -> float: ...
    @property
    def low(self) -> float: ...
    @property
    def close(self) -> float: ...
    @property
    def volume(self) -> float: ...


def _assemble(
    *, symbol: str, market: str, interval: str, adjusted: bool, timezone: str,
    session: str, source: str, as_of: str, gap_count: int | None,
    chart_bars: tuple[ChartBar, ...],
) -> ChartSeries:
    """봉 라벨이 이미 정규화된 뒤의 공통 조립부 — bar_set_id 산식의 단일 출처."""
    content = {
        "symbol": symbol, "market": market, "interval": interval,
        "adjusted": adjusted, "timezone": timezone, "session": session,
        "source": source, "as_of": as_of, "gap_count": gap_count,
        "bars": [item.to_dict() for item in chart_bars],
    }
    digest = hashlib.sha256(json.dumps(
        content, sort_keys=True, ensure_ascii=False, separators=(",", ":")
    ).encode("utf-8")).hexdigest()[:24]
    return ChartSeries(bar_set_id=f"bars_{digest}", bars=chart_bars, **{
        key: value for key, value in content.items() if key != "bars"
    })


def build_chart_series(
    *, symbol: str, market: str, interval: str, adjusted: bool, timezone: str,
    session: str, source: str, as_of: str, gap_count: int | None,
    bars: Sequence[DailyBar],
) -> ChartSeries:
    chart_bars = tuple(
        ChartBar(
            date=f"{item.date[:4]}-{item.date[4:6]}-{item.date[6:8]}",
            open=item.open, high=item.high, low=item.low, close=item.close,
            volume=item.volume,
        )
        for item in bars
    )
    return _assemble(
        symbol=symbol, market=market, interval=interval, adjusted=adjusted,
        timezone=timezone, session=session, source=source, as_of=as_of,
        gap_count=gap_count, chart_bars=chart_bars,
    )


def build_intraday_chart_series(
    *, symbol: str, market: str, interval: str, adjusted: bool, timezone: str,
    session: str, source: str, as_of: str, gap_count: int | None,
    bars: Sequence[_IntradayBar],
) -> ChartSeries:
    """장중 봉(tz-aware 시작시각) → ``YYYY-MM-DD HH:MM`` 라벨 ChartSeries.

    라벨은 봉의 **시작** 시각을 거래소 로컬 tz 로 찍은 것이다(``timestamp`` 는 이미 거래소
    로컬 tz-aware — KIS 분봉 파서 계약). ``timezone`` 필드가 그 tz 를 선언하므로 라벨에
    오프셋을 중복 기록하지 않는다. bar_set_id 산식은 일봉과 **같은** 조립부를 쓴다(이원화 0).
    """
    chart_bars = tuple(
        ChartBar(
            date=item.timestamp.strftime("%Y-%m-%d %H:%M"),
            open=item.open, high=item.high, low=item.low, close=item.close,
            volume=item.volume,
        )
        for item in bars
    )
    return _assemble(
        symbol=symbol, market=market, interval=interval, adjusted=adjusted,
        timezone=timezone, session=session, source=source, as_of=as_of,
        gap_count=gap_count, chart_bars=chart_bars,
    )


__all__ = ["build_chart_series", "build_intraday_chart_series"]
