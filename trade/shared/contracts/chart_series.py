"""Immutable OHLCV chart series shared by decision and human surfaces."""
from __future__ import annotations

import math
import re
from dataclasses import dataclass
from datetime import datetime
from typing import Any

CHART_SERIES_SCHEMA_VERSION = "chart_series.v1"
_MARKETS = frozenset({"KR", "US", "CRYPTO"})

# 봉 라벨 2형식. 일봉 이상은 달력일(``YYYY-MM-DD``), 분/시간봉은 **거래소 로컬 분**
# (``YYYY-MM-DD HH:MM`` — 타임존은 시계열의 ``timezone`` 필드가 소유한다). 한 시계열은 반드시
# 한 형식만 쓰며(아래 granularity 불변식), 두 형식 모두 사전식 정렬 = 시간순 정렬이라
# 기존 chronological 검사가 그대로 유효하다.
_BAR_DATE_FORMAT = "%Y-%m-%d"
_BAR_MINUTE_FORMAT = "%Y-%m-%d %H:%M"
# 분/시간 단위 interval(예: 1m·15m·4h). 이 패턴이면 봉 라벨이 분 타임스탬프여야 하고,
# 아니면(1d·1w·1M) 달력일이어야 한다 — interval 과 라벨 입도의 불일치를 계약에서 막는다
# (라벨만 보고 "일봉"이라 믿는 소비자가 분봉을 받는 사고 차단).
_INTRADAY_INTERVAL = re.compile(r"\d+[mh]")


def is_intraday_interval(interval: object) -> bool:
    """``15m``·``4h`` 같은 장중 단위면 True, ``1d``·``1w``·``1M`` 이면 False."""
    return isinstance(interval, str) and _INTRADAY_INTERVAL.fullmatch(interval.strip()) is not None


class ChartSeriesContractError(ValueError):
    """Chart metadata or bar data is ambiguous or internally inconsistent."""


def _text(value: object, field_name: str) -> str:
    if not isinstance(value, str) or not value.strip():
        raise ChartSeriesContractError(f"{field_name} must be a non-empty string")
    return value


def _finite(value: object, field_name: str, *, positive: bool = False) -> float:
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        raise ChartSeriesContractError(f"{field_name} must be finite")
    number = float(value)
    if positive and number <= 0:
        raise ChartSeriesContractError(f"{field_name} must be positive")
    return number


@dataclass(frozen=True)
class ChartBar:
    """OHLCV 한 봉. ``date`` = 봉 **시작** 라벨(``YYYY-MM-DD`` 또는 ``YYYY-MM-DD HH:MM``)."""

    date: str
    open: float
    high: float
    low: float
    close: float
    volume: float

    def __post_init__(self) -> None:
        label = _text(self.date, "bar date")
        fmt = _BAR_MINUTE_FORMAT if len(label) == len("YYYY-MM-DD HH:MM") else _BAR_DATE_FORMAT
        try:
            parsed = datetime.strptime(label, fmt)
        except ValueError as exc:
            raise ChartSeriesContractError(
                "bar date must be YYYY-MM-DD or YYYY-MM-DD HH:MM"
            ) from exc
        if parsed.strftime(fmt) != self.date:
            raise ChartSeriesContractError("bar date must be a canonical label")
        open_ = _finite(self.open, "open", positive=True)
        high = _finite(self.high, "high", positive=True)
        low = _finite(self.low, "low", positive=True)
        close = _finite(self.close, "close", positive=True)
        volume = _finite(self.volume, "volume")
        if volume < 0:
            raise ChartSeriesContractError("volume cannot be negative")
        if high < max(open_, close) or low > min(open_, close) or high < low:
            raise ChartSeriesContractError("OHLC range is impossible")

    def to_dict(self) -> dict[str, float | str]:
        return {
            "date": self.date,
            "open": float(self.open),
            "high": float(self.high),
            "low": float(self.low),
            "close": float(self.close),
            "volume": float(self.volume),
        }

    @classmethod
    def from_dict(cls, raw: object) -> ChartBar:
        if not isinstance(raw, dict):
            raise ChartSeriesContractError("chart bar must be an object")
        return cls(
            date=raw.get("date"), open=raw.get("open"), high=raw.get("high"),
            low=raw.get("low"), close=raw.get("close"), volume=raw.get("volume"),
        )


@dataclass(frozen=True)
class ChartSeries:
    bar_set_id: str
    symbol: str
    market: str
    interval: str
    adjusted: bool
    timezone: str
    session: str
    source: str
    as_of: str
    gap_count: int | None
    bars: tuple[ChartBar, ...]
    schema_version: str = CHART_SERIES_SCHEMA_VERSION

    def __post_init__(self) -> None:
        for field_name in (
            "bar_set_id", "symbol", "interval", "timezone", "session", "source"
        ):
            _text(getattr(self, field_name), field_name)
        if self.market not in _MARKETS:
            raise ChartSeriesContractError(f"unsupported market: {self.market!r}")
        if not isinstance(self.adjusted, bool):
            raise ChartSeriesContractError("adjusted must be boolean")
        as_of = _text(self.as_of, "as_of")
        try:
            parsed = datetime.fromisoformat(as_of.replace("Z", "+00:00"))
        except ValueError as exc:
            raise ChartSeriesContractError("as_of must be ISO-8601") from exc
        if parsed.tzinfo is None or parsed.utcoffset() is None:
            raise ChartSeriesContractError("as_of must include timezone")
        if self.gap_count is not None and (
            isinstance(self.gap_count, bool)
            or not isinstance(self.gap_count, int)
            or self.gap_count < 0
        ):
            raise ChartSeriesContractError("gap_count must be non-negative or null")
        if not self.bars or any(not isinstance(item, ChartBar) for item in self.bars):
            raise ChartSeriesContractError("bars must contain ChartBar records")
        dates = [item.date for item in self.bars]
        if dates != sorted(dates) or len(dates) != len(set(dates)):
            raise ChartSeriesContractError("bars must be strictly chronological")
        # 입도 불변식: 한 시계열은 전부 달력일이거나 전부 분 라벨이며, 그 입도는 interval 과
        # 일치해야 한다. 섞이면 사전식 정렬이 여전히 통과하면서 소비자만 조용히 오해한다.
        minute_labels = [len(value) == len("YYYY-MM-DD HH:MM") for value in dates]
        if any(minute_labels) and not all(minute_labels):
            raise ChartSeriesContractError("bars must not mix date and minute labels")
        if all(minute_labels) != is_intraday_interval(self.interval):
            raise ChartSeriesContractError(
                f"interval {self.interval!r} does not match the bar label granularity"
            )
        if self.schema_version != CHART_SERIES_SCHEMA_VERSION:
            raise ChartSeriesContractError("unsupported chart series schema")

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": self.schema_version,
            "bar_set_id": self.bar_set_id,
            "symbol": self.symbol,
            "market": self.market,
            "interval": self.interval,
            "adjusted": self.adjusted,
            "timezone": self.timezone,
            "session": self.session,
            "source": self.source,
            "as_of": self.as_of,
            "gap_count": self.gap_count,
            "bars": [item.to_dict() for item in self.bars],
        }


def parse_chart_series(raw: object) -> ChartSeries:
    if not isinstance(raw, dict):
        raise ChartSeriesContractError("chart series must be an object")
    raw_bars = raw.get("bars")
    if not isinstance(raw_bars, list):
        raise ChartSeriesContractError("bars must be an array")
    return ChartSeries(
        schema_version=raw.get("schema_version"),
        bar_set_id=raw.get("bar_set_id"), symbol=raw.get("symbol"),
        market=raw.get("market"), interval=raw.get("interval"),
        adjusted=raw.get("adjusted"), timezone=raw.get("timezone"),
        session=raw.get("session"), source=raw.get("source"), as_of=raw.get("as_of"),
        gap_count=raw.get("gap_count"),
        bars=tuple(ChartBar.from_dict(item) for item in raw_bars),
    )


__all__ = [
    "CHART_SERIES_SCHEMA_VERSION", "ChartBar", "ChartSeries",
    "ChartSeriesContractError", "is_intraday_interval", "parse_chart_series",
]
